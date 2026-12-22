//! Tests of `create_manual_food`, `update_manual_food`, `remove_manual_food`
//! and `restore_manual_food`. Rows are inserted and read back with the
//! unchecked query functions: `just prepare` doesn't cover test code.

use recipe_db::{
    Error, SqlitePool, SyncOutcome, create_manual_food, get_food, list_food_units, list_foods,
    remove_manual_food, restore_manual_food, search_foods, sync_livsmedelsverket,
    update_manual_food,
};
use recipe_domain::food::{Food, FoodId, FoodSource, ManualFood};
use recipe_domain::recipe::Grams;
use recipe_domain::unit::{FoodUnit, UnitName};

const HEADER: &str = "number,name,name_en,kcal,protein_g,carbs_g,fat_g,version\n";

async fn pool() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

fn manual(name: &str) -> ManualFood {
    ManualFood::new(name, 380.0, 20.0, 40.0, 15.0).unwrap()
}

async fn create(pool: &SqlitePool, name: &str) -> FoodId {
    create_manual_food(pool, &manual(name), None).await.unwrap()
}

/// Inserts a Livsmedelsverket food and returns its id.
async fn livsmedelsverket_food(pool: &SqlitePool, name: &str) -> FoodId {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO food (source, source_id, name, kcal, protein_g, carbs_g, fat_g)
         VALUES ('livsmedelsverket', ?, ?, 52, 0.3, 11.4, 0.2)
         RETURNING id",
    )
    .bind(name)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    FoodId::new(id)
}

async fn removed_at(pool: &SqlitePool, id: FoodId) -> Option<String> {
    sqlx::query_scalar("SELECT removed_at FROM food WHERE id = ?")
        .bind(id.get())
        .fetch_one(pool)
        .await
        .unwrap()
}

/// The ids of the foods that `list_foods` lists.
async fn listed(pool: &SqlitePool) -> Vec<FoodId> {
    list_foods(pool)
        .await
        .unwrap()
        .into_iter()
        .map(|food| food.id)
        .collect()
}

fn assert_duplicate(err: &Error, expected: &str) {
    assert!(
        matches!(err, Error::DuplicateFoodName { name } if name == expected),
        "{err:?}"
    );
}

#[sqlx::test]
async fn creates_a_manual_food_with_its_id_as_source_id() {
    let pool = pool().await;
    let food = ManualFood::new("  Proteinbar choklad ", 380.0, 33.0, 30.5, 14.0).unwrap();

    let id = create_manual_food(&pool, &food, None).await.unwrap();

    let stored = get_food(&pool, id).await.unwrap().unwrap();
    assert_eq!(stored.source_id, id.get().to_string());
    assert!(!stored.removed);
    assert_eq!(stored.food.id, id);
    assert_eq!(stored.food.source, FoodSource::Manual);
    assert_eq!(stored.food.name, "Proteinbar choklad");
    assert_eq!(stored.food.name_en, None);
    assert_eq!(stored.food.nutrients, *food.nutrients());
    assert_eq!(
        list_food_units(&pool, id).await.unwrap(),
        Vec::<FoodUnit>::new()
    );

    let second = create(&pool, "Havrebar").await;
    let stored = get_food(&pool, second).await.unwrap().unwrap();
    assert_eq!(stored.source_id, second.get().to_string());

    pool.close().await;
}

#[sqlx::test]
async fn creates_a_manual_food_with_a_unit() {
    let pool = pool().await;
    let unit = UnitName::new("st").unwrap();

    let id = create_manual_food(
        &pool,
        &manual("Proteinbar"),
        Some((&unit, Grams::new(55.0).unwrap())),
    )
    .await
    .unwrap();

    let units = list_food_units(&pool, id).await.unwrap();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].name.as_str(), "st");
    assert_eq!(units[0].grams.get(), 55.0);

    pool.close().await;
}

#[sqlx::test]
async fn a_duplicate_name_without_case_is_refused() {
    let pool = pool().await;
    create(&pool, "Äpple").await;

    for name in ["äpple", "ÄPPLE", " Äpple "] {
        let err = create_manual_food(&pool, &manual(name), None)
            .await
            .unwrap_err();
        assert_duplicate(&err, name.trim());
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM food")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);

    pool.close().await;
}

#[sqlx::test]
async fn a_removed_manual_food_frees_its_name() {
    let pool = pool().await;
    let old = create(&pool, "Proteinbar").await;
    remove_manual_food(&pool, old).await.unwrap();

    let new = create(&pool, "proteinbar").await;

    assert_ne!(old, new);
    assert_eq!(listed(&pool).await, vec![new]);

    pool.close().await;
}

#[sqlx::test]
async fn a_livsmedelsverket_food_with_the_same_name_is_allowed() {
    let pool = pool().await;
    let apple = livsmedelsverket_food(&pool, "Äpple").await;
    let apple_before = get_food(&pool, apple).await.unwrap();

    let id = create(&pool, "äpple").await;
    let pear = create(&pool, "Päron").await;
    livsmedelsverket_food(&pool, "Päronmust").await;
    update_manual_food(&pool, pear, &manual("Päronmust"))
        .await
        .unwrap();

    assert_eq!(get_food(&pool, apple).await.unwrap(), apple_before);
    let stored = get_food(&pool, id).await.unwrap().unwrap();
    assert_eq!(stored.food.name, "äpple");
    let stored = get_food(&pool, pear).await.unwrap().unwrap();
    assert_eq!(stored.food.name, "Päronmust");

    pool.close().await;
}

#[sqlx::test]
async fn updates_a_manual_food_in_place() {
    let pool = pool().await;
    let id = create(&pool, "Havrebar").await;
    let changed = ManualFood::new("Proteinbar jordgubb", 360.0, 30.0, 35.0, 12.5).unwrap();

    update_manual_food(&pool, id, &changed).await.unwrap();

    let stored = get_food(&pool, id).await.unwrap().unwrap();
    assert_eq!(stored.food.name, "Proteinbar jordgubb");
    assert_eq!(stored.food.nutrients, *changed.nutrients());
    assert_eq!(stored.source_id, id.get().to_string());
    assert_eq!(search_foods(&pool, "jordgubb", 10).await.unwrap().len(), 1);
    assert_eq!(
        search_foods(&pool, "havre", 10).await.unwrap(),
        Vec::<Food>::new()
    );

    pool.close().await;
}

#[sqlx::test]
async fn an_update_can_keep_the_name_or_change_its_case() {
    let pool = pool().await;
    let id = create(&pool, "Äpplebar").await;

    update_manual_food(&pool, id, &manual("Äpplebar"))
        .await
        .unwrap();
    update_manual_food(&pool, id, &manual("ÄPPLEBAR"))
        .await
        .unwrap();

    let stored = get_food(&pool, id).await.unwrap().unwrap();
    assert_eq!(stored.food.name, "ÄPPLEBAR");

    pool.close().await;
}

#[sqlx::test]
async fn an_update_to_another_manual_foods_name_is_refused() {
    let pool = pool().await;
    create(&pool, "Äpple").await;
    let id = create(&pool, "Päron").await;

    let err = update_manual_food(&pool, id, &manual("äpple"))
        .await
        .unwrap_err();

    assert_duplicate(&err, "äpple");
    let stored = get_food(&pool, id).await.unwrap().unwrap();
    assert_eq!(stored.food.name, "Päron");

    pool.close().await;
}

#[sqlx::test]
async fn a_removed_manual_food_can_be_updated_and_stays_removed() {
    let pool = pool().await;
    let id = create(&pool, "Proteinbar").await;
    remove_manual_food(&pool, id).await.unwrap();
    create(&pool, "Proteinbar").await;

    update_manual_food(&pool, id, &manual("Proteinbar"))
        .await
        .unwrap();

    let stored = get_food(&pool, id).await.unwrap().unwrap();
    assert!(stored.removed);
    assert_eq!(stored.food.name, "Proteinbar");

    pool.close().await;
}

#[sqlx::test]
async fn removes_and_restores_a_manual_food() {
    let pool = pool().await;
    let id = create(&pool, "Proteinbar").await;
    let unit = UnitName::new("st").unwrap();
    let with_unit = create_manual_food(
        &pool,
        &manual("Havrebar"),
        Some((&unit, Grams::new(40.0).unwrap())),
    )
    .await
    .unwrap();
    assert_eq!(listed(&pool).await, vec![with_unit, id]);
    assert_eq!(search_foods(&pool, "bar", 10).await.unwrap().len(), 2);

    remove_manual_food(&pool, id).await.unwrap();
    remove_manual_food(&pool, with_unit).await.unwrap();

    let stored = get_food(&pool, id).await.unwrap().unwrap();
    assert!(stored.removed);
    let at = removed_at(&pool, id).await.unwrap();
    at.parse::<jiff::Timestamp>().unwrap();
    assert!(at.ends_with('Z'), "{at}");
    assert_eq!(listed(&pool).await, Vec::<FoodId>::new());
    assert_eq!(
        search_foods(&pool, "bar", 10).await.unwrap(),
        Vec::<Food>::new()
    );
    assert_eq!(list_food_units(&pool, with_unit).await.unwrap().len(), 1);

    remove_manual_food(&pool, id).await.unwrap();
    assert_eq!(removed_at(&pool, id).await.as_ref(), Some(&at));

    restore_manual_food(&pool, id).await.unwrap();
    restore_manual_food(&pool, id).await.unwrap();

    assert!(!get_food(&pool, id).await.unwrap().unwrap().removed);
    assert_eq!(listed(&pool).await, vec![id]);
    assert_eq!(search_foods(&pool, "bar", 10).await.unwrap().len(), 1);

    pool.close().await;
}

#[sqlx::test]
async fn restore_is_refused_when_the_name_is_taken() {
    let pool = pool().await;
    let old = create(&pool, "Proteinbar").await;
    remove_manual_food(&pool, old).await.unwrap();
    create(&pool, "PROTEINBAR").await;

    let err = restore_manual_food(&pool, old).await.unwrap_err();

    assert_duplicate(&err, "Proteinbar");
    assert!(get_food(&pool, old).await.unwrap().unwrap().removed);

    pool.close().await;
}

#[sqlx::test]
async fn a_livsmedelsverket_food_is_not_a_manual_food() {
    let pool = pool().await;
    let apple = livsmedelsverket_food(&pool, "Äpple").await;
    let before = get_food(&pool, apple).await.unwrap();

    let errors = [
        update_manual_food(&pool, apple, &manual("Äpple"))
            .await
            .unwrap_err(),
        remove_manual_food(&pool, apple).await.unwrap_err(),
        restore_manual_food(&pool, apple).await.unwrap_err(),
    ];

    for err in &errors {
        assert!(
            matches!(err, Error::NotManualFood(id) if *id == apple),
            "{err:?}"
        );
    }
    assert_eq!(get_food(&pool, apple).await.unwrap(), before);

    pool.close().await;
}

#[sqlx::test]
async fn an_unknown_food_is_reported() {
    let pool = pool().await;
    let unknown = FoodId::new(42);

    let errors = [
        update_manual_food(&pool, unknown, &manual("Äpple"))
            .await
            .unwrap_err(),
        remove_manual_food(&pool, unknown).await.unwrap_err(),
        restore_manual_food(&pool, unknown).await.unwrap_err(),
    ];

    for err in &errors {
        assert!(
            matches!(err, Error::UnknownFood(id) if *id == unknown),
            "{err:?}"
        );
    }

    pool.close().await;
}

#[sqlx::test]
async fn a_livsmedelsverket_sync_leaves_manual_foods_alone() {
    let pool = pool().await;
    let csv = format!("{HEADER}1,Äpple,Apple,52,0.3,11.4,0.2,2026-07-01T00:00:00\n");
    sync_livsmedelsverket(&pool, &csv).await.unwrap();
    let kept = create(&pool, "Proteinbar").await;
    let removed = create(&pool, "Havrebar").await;
    remove_manual_food(&pool, removed).await.unwrap();
    let kept_before = get_food(&pool, kept).await.unwrap();
    let removed_before = get_food(&pool, removed).await.unwrap();
    let removed_at_before = removed_at(&pool, removed).await;

    // A newer snapshot without the manual foods, and without food 1.
    let csv = format!("{HEADER}2,Päron,Pear,57,0.4,12,0.1,2026-08-01T00:00:00\n");
    assert_eq!(
        sync_livsmedelsverket(&pool, &csv).await.unwrap(),
        SyncOutcome::Loaded {
            version: "2026-08-01".to_owned(),
            added: 1,
            updated: 0,
            removed: 1,
        }
    );

    assert_eq!(get_food(&pool, kept).await.unwrap(), kept_before);
    assert_eq!(get_food(&pool, removed).await.unwrap(), removed_before);
    assert_eq!(removed_at(&pool, removed).await, removed_at_before);

    pool.close().await;
}
