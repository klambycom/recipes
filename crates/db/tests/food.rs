//! Tests of `list_foods`, `count_foods` and `get_food_source_version`.
//! Foods are inserted and changed with the unchecked query functions:
//! `just prepare` doesn't cover test code.

use recipe_db::{
    SqlitePool, count_foods, get_food, get_food_source_version, list_foods, sync_livsmedelsverket,
};
use recipe_domain::food::{Food, FoodId, FoodSource};

const HEADER: &str = "number,name,name_en,kcal,protein_g,carbs_g,fat_g,version\n";

async fn pool() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

/// Inserts a Livsmedelsverket food and returns its id.
async fn insert(pool: &SqlitePool, name: &str) -> FoodId {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO food (source, source_id, name, kcal, protein_g, carbs_g, fat_g)
         VALUES ('livsmedelsverket', ?, ?, 100, 1, 2, 3)
         RETURNING id",
    )
    .bind(name)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    FoodId::new(id)
}

async fn remove(pool: &SqlitePool, id: FoodId) {
    sqlx::query("UPDATE food SET removed_at = '2026-08-01T00:00:00Z' WHERE id = ?")
        .bind(id.get())
        .execute(pool)
        .await
        .unwrap();
}

fn csv(rows: &[&str]) -> String {
    let mut text = HEADER.to_owned();
    for row in rows {
        text.push_str(row);
        text.push('\n');
    }
    text
}

#[sqlx::test]
async fn list_foods_sorts_in_swedish_order() {
    let pool = pool().await;
    for name in [
        "Öl",
        "Ägg kokt",
        "Zucchini",
        "Åkerbär",
        "friszé",
        "Friséesallat",
        "ananas",
        "Ost",
    ] {
        insert(&pool, name).await;
    }

    let names: Vec<String> = list_foods(&pool)
        .await
        .unwrap()
        .into_iter()
        .map(|food| food.name)
        .collect();

    assert_eq!(
        names,
        [
            "ananas",
            "Friséesallat",
            "friszé",
            "Ost",
            "Zucchini",
            "Åkerbär",
            "Ägg kokt",
            "Öl",
        ]
    );

    pool.close().await;
}

#[sqlx::test]
async fn list_foods_leaves_out_removed_foods() {
    let pool = pool().await;
    let kept = insert(&pool, "Mjölk").await;
    let removed = insert(&pool, "Vatten").await;
    remove(&pool, removed).await;

    let ids: Vec<FoodId> = list_foods(&pool)
        .await
        .unwrap()
        .into_iter()
        .map(|food| food.id)
        .collect();

    assert_eq!(ids, [kept]);

    pool.close().await;
}

#[sqlx::test]
async fn list_foods_is_empty_without_foods() {
    let pool = pool().await;

    assert_eq!(list_foods(&pool).await.unwrap(), Vec::<Food>::new());

    pool.close().await;
}

#[sqlx::test]
async fn count_foods_leaves_out_removed_foods() {
    let pool = pool().await;
    assert_eq!(count_foods(&pool).await.unwrap(), 0);

    insert(&pool, "Mjölk").await;
    insert(&pool, "Ost").await;
    let removed = insert(&pool, "Vatten").await;
    remove(&pool, removed).await;

    assert_eq!(count_foods(&pool).await.unwrap(), 2);

    pool.close().await;
}

#[sqlx::test]
async fn get_food_reads_the_source_id() {
    let pool = pool().await;
    sync_livsmedelsverket(
        &pool,
        &csv(&["4021,Krossade tomater,Crushed tomatoes,24,1.2,3.5,0.2,2026-07-01T00:00:00"]),
    )
    .await
    .unwrap();
    let food = list_foods(&pool).await.unwrap().remove(0);

    let stored = get_food(&pool, food.id).await.unwrap().unwrap();

    assert_eq!(stored.source_id, "4021");

    pool.close().await;
}

#[sqlx::test]
async fn source_version_is_none_before_the_source_is_loaded() {
    let pool = pool().await;

    assert_eq!(
        get_food_source_version(&pool, FoodSource::Livsmedelsverket)
            .await
            .unwrap(),
        None
    );

    pool.close().await;
}

#[sqlx::test]
async fn source_version_is_the_loaded_version() {
    let pool = pool().await;
    sync_livsmedelsverket(&pool, &csv(&["1,Vatten,Water,0,0,0,0,2026-07-01T00:00:00"]))
        .await
        .unwrap();
    sync_livsmedelsverket(&pool, &csv(&["1,Vatten,Water,0,0,0,0,2026-09-15T00:00:00"]))
        .await
        .unwrap();

    assert_eq!(
        get_food_source_version(&pool, FoodSource::Livsmedelsverket)
            .await
            .unwrap()
            .as_deref(),
        Some("2026-09-15")
    );

    pool.close().await;
}
