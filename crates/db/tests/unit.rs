//! Tests of the food unit functions and `get_food`. Foods are inserted, and
//! rows are changed and read back, with the unchecked query functions:
//! `just prepare` doesn't cover test code.

use recipe_db::{
    Error, InvalidFoodUnit, SqlitePool, StoredFood, add_food_unit, delete_food_unit, get_food,
    list_food_units, sync_livsmedelsverket, update_food_unit,
};
use recipe_domain::food::{Food, FoodId, FoodSource, Nutrients};
use recipe_domain::recipe::Grams;
use recipe_domain::unit::{FoodUnitId, UnitName, UnitNameError};

const HEADER: &str = "number,name,name_en,kcal,protein_g,carbs_g,fat_g,version\n";

async fn pool() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

/// Inserts a Livsmedelsverket food and returns its id.
async fn insert_food(pool: &SqlitePool, name: &str) -> FoodId {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO food (source, source_id, name, kcal, protein_g, carbs_g, fat_g)
         VALUES ('livsmedelsverket', ?, ?, 20, 1, 3, 0.2)
         RETURNING id",
    )
    .bind(name)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    FoodId::new(id)
}

fn name(name: &str) -> UnitName {
    UnitName::new(name).unwrap()
}

fn grams(grams: f64) -> Grams {
    Grams::new(grams).unwrap()
}

async fn add(pool: &SqlitePool, food: FoodId, unit: &str, weight: f64) -> FoodUnitId {
    add_food_unit(pool, food, &name(unit), grams(weight))
        .await
        .unwrap()
}

/// The food's units as (name, grams), in list order.
async fn units(pool: &SqlitePool, food: FoodId) -> Vec<(String, f64)> {
    list_food_units(pool, food)
        .await
        .unwrap()
        .into_iter()
        .map(|unit| (unit.name.as_str().to_owned(), unit.grams.get()))
        .collect()
}

fn owned(units: &[(&str, f64)]) -> Vec<(String, f64)> {
    units
        .iter()
        .map(|(name, grams)| ((*name).to_owned(), *grams))
        .collect()
}

#[sqlx::test]
async fn adds_and_lists_units_sorted_by_name_without_case() {
    let pool = pool().await;
    let tomatoes = insert_food(&pool, "Krossade tomater").await;
    let other = insert_food(&pool, "Ägg").await;

    let burk = add(&pool, tomatoes, "burk", 400.0).await;
    add(&pool, tomatoes, "Dl", 100.0).await;
    add(&pool, tomatoes, "ärtburk", 300.0).await;
    add(&pool, tomatoes, "Stor burk", 800.0).await;
    add(&pool, other, "st", 55.0).await;

    assert_eq!(
        units(&pool, tomatoes).await,
        owned(&[
            ("burk", 400.0),
            ("Dl", 100.0),
            ("Stor burk", 800.0),
            ("ärtburk", 300.0),
        ])
    );
    let listed = list_food_units(&pool, tomatoes).await.unwrap();
    assert_eq!(listed[0].id, burk);
    assert_eq!(units(&pool, other).await, owned(&[("st", 55.0)]));

    pool.close().await;
}

#[sqlx::test]
async fn lists_nothing_for_a_food_without_units_or_an_unknown_food() {
    let pool = pool().await;
    let food = insert_food(&pool, "Salt").await;

    assert_eq!(units(&pool, food).await, []);
    assert_eq!(units(&pool, FoodId::new(999)).await, []);

    pool.close().await;
}

#[sqlx::test]
async fn adding_a_duplicate_name_without_case_fails() {
    let pool = pool().await;
    let food = insert_food(&pool, "Ägg").await;
    add(&pool, food, "burk", 400.0).await;
    add(&pool, food, "ägg", 55.0).await;

    for duplicate in ["Burk", "BURK", "burk", "Ägg", "ÄGG"] {
        let err = add_food_unit(&pool, food, &name(duplicate), grams(1.0))
            .await
            .unwrap_err();
        assert!(
            matches!(
                &err,
                Error::DuplicateUnitName { food: f, name: n } if *f == food && n.as_str() == duplicate
            ),
            "{duplicate}: {err:?}"
        );
    }
    assert_eq!(
        units(&pool, food).await,
        owned(&[("burk", 400.0), ("ägg", 55.0)])
    );

    pool.close().await;
}

#[sqlx::test]
async fn a_cleaned_name_reads_back_unchanged() {
    let pool = pool().await;
    let food = insert_food(&pool, "Ägg").await;
    add(&pool, food, "st..", 55.0).await;
    add(&pool, food, "a . .", 10.0).await;

    assert_eq!(
        units(&pool, food).await,
        owned(&[("a", 10.0), ("st", 55.0)])
    );
    for cleaned in ["st", "a"] {
        let err = add_food_unit(&pool, food, &name(cleaned), grams(1.0))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, Error::DuplicateUnitName { .. }),
            "{cleaned}: {err:?}"
        );
    }

    pool.close().await;
}

#[sqlx::test]
async fn the_same_name_on_another_food_is_allowed() {
    let pool = pool().await;
    let tomatoes = insert_food(&pool, "Krossade tomater").await;
    let beans = insert_food(&pool, "Bönor").await;
    add(&pool, tomatoes, "burk", 400.0).await;

    add(&pool, beans, "Burk", 380.0).await;

    assert_eq!(units(&pool, beans).await, owned(&[("Burk", 380.0)]));

    pool.close().await;
}

#[sqlx::test]
async fn adding_to_an_unknown_food_fails() {
    let pool = pool().await;

    let err = add_food_unit(&pool, FoodId::new(999), &name("burk"), grams(400.0))
        .await
        .unwrap_err();

    assert!(
        matches!(err, Error::UnknownFood(id) if id == FoodId::new(999)),
        "{err:?}"
    );

    pool.close().await;
}

#[sqlx::test]
async fn changes_a_units_name_and_grams() {
    let pool = pool().await;
    let food = insert_food(&pool, "Krossade tomater").await;
    let burk = add(&pool, food, "burk", 400.0).await;
    add(&pool, food, "dl", 100.0).await;

    update_food_unit(&pool, food, burk, &name("liten burk"), grams(390.5))
        .await
        .unwrap();

    assert_eq!(
        units(&pool, food).await,
        owned(&[("dl", 100.0), ("liten burk", 390.5)])
    );
    let listed = list_food_units(&pool, food).await.unwrap();
    assert_eq!(listed[1].id, burk);

    pool.close().await;
}

#[sqlx::test]
async fn renaming_a_unit_to_its_own_name_in_another_case_is_allowed() {
    let pool = pool().await;
    let food = insert_food(&pool, "Ägg").await;
    let egg = add(&pool, food, "ägg", 55.0).await;
    let burk = add(&pool, food, "burk", 400.0).await;

    update_food_unit(&pool, food, egg, &name("ÄGG"), grams(60.0))
        .await
        .unwrap();
    update_food_unit(&pool, food, burk, &name("burk"), grams(410.0))
        .await
        .unwrap();

    assert_eq!(
        units(&pool, food).await,
        owned(&[("burk", 410.0), ("ÄGG", 60.0)])
    );

    pool.close().await;
}

#[sqlx::test]
async fn renaming_a_unit_to_another_units_name_fails() {
    let pool = pool().await;
    let food = insert_food(&pool, "Ägg").await;
    add(&pool, food, "ägg", 55.0).await;
    let burk = add(&pool, food, "burk", 400.0).await;

    for duplicate in ["Ägg", "ägg"] {
        let err = update_food_unit(&pool, food, burk, &name(duplicate), grams(1.0))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, Error::DuplicateUnitName { food: f, .. } if *f == food),
            "{duplicate}: {err:?}"
        );
    }
    assert_eq!(
        units(&pool, food).await,
        owned(&[("burk", 400.0), ("ägg", 55.0)])
    );

    pool.close().await;
}

#[sqlx::test]
async fn changing_a_unit_of_another_food_fails() {
    let pool = pool().await;
    let tomatoes = insert_food(&pool, "Krossade tomater").await;
    let egg = insert_food(&pool, "Ägg").await;
    let burk = add(&pool, tomatoes, "burk", 400.0).await;

    let err = update_food_unit(&pool, egg, burk, &name("st"), grams(55.0))
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::FoodUnitNotFound { food, unit } if food == egg && unit == burk),
        "{err:?}"
    );

    let err = update_food_unit(&pool, egg, FoodUnitId::new(999), &name("st"), grams(55.0))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::FoodUnitNotFound { .. }), "{err:?}");

    assert_eq!(units(&pool, tomatoes).await, owned(&[("burk", 400.0)]));
    assert_eq!(units(&pool, egg).await, []);

    pool.close().await;
}

#[sqlx::test]
async fn changing_a_unit_of_an_unknown_food_fails() {
    let pool = pool().await;
    let food = insert_food(&pool, "Krossade tomater").await;
    let burk = add(&pool, food, "burk", 400.0).await;

    let err = update_food_unit(&pool, FoodId::new(999), burk, &name("st"), grams(1.0))
        .await
        .unwrap_err();

    assert!(
        matches!(err, Error::UnknownFood(id) if id == FoodId::new(999)),
        "{err:?}"
    );
    assert_eq!(units(&pool, food).await, owned(&[("burk", 400.0)]));

    pool.close().await;
}

#[sqlx::test]
async fn deletes_a_unit() {
    let pool = pool().await;
    let food = insert_food(&pool, "Krossade tomater").await;
    let burk = add(&pool, food, "burk", 400.0).await;
    add(&pool, food, "dl", 100.0).await;

    delete_food_unit(&pool, food, burk).await.unwrap();

    assert_eq!(units(&pool, food).await, owned(&[("dl", 100.0)]));
    // The name is free again.
    add(&pool, food, "Burk", 410.0).await;

    pool.close().await;
}

#[sqlx::test]
async fn deleting_a_unit_of_another_food_or_twice_fails() {
    let pool = pool().await;
    let tomatoes = insert_food(&pool, "Krossade tomater").await;
    let egg = insert_food(&pool, "Ägg").await;
    let burk = add(&pool, tomatoes, "burk", 400.0).await;

    let err = delete_food_unit(&pool, egg, burk).await.unwrap_err();
    assert!(
        matches!(err, Error::FoodUnitNotFound { food, unit } if food == egg && unit == burk),
        "{err:?}"
    );
    assert_eq!(units(&pool, tomatoes).await, owned(&[("burk", 400.0)]));

    delete_food_unit(&pool, tomatoes, burk).await.unwrap();
    let err = delete_food_unit(&pool, tomatoes, burk).await.unwrap_err();
    assert!(matches!(err, Error::FoodUnitNotFound { .. }), "{err:?}");

    pool.close().await;
}

#[sqlx::test]
async fn deleting_a_unit_of_an_unknown_food_fails() {
    let pool = pool().await;
    let food = insert_food(&pool, "Krossade tomater").await;
    let burk = add(&pool, food, "burk", 400.0).await;

    let err = delete_food_unit(&pool, FoodId::new(999), burk)
        .await
        .unwrap_err();

    assert!(
        matches!(err, Error::UnknownFood(id) if id == FoodId::new(999)),
        "{err:?}"
    );
    assert_eq!(units(&pool, food).await, owned(&[("burk", 400.0)]));

    pool.close().await;
}

#[sqlx::test]
async fn an_invalid_stored_unit_is_reported() {
    let pool = pool().await;
    let food = insert_food(&pool, "Krossade tomater").await;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO food_unit (food_id, name, grams) VALUES (?, 'kg', 1000) RETURNING id",
    )
    .bind(food.get())
    .fetch_one(&pool)
    .await
    .unwrap();

    let err = list_food_units(&pool, food).await.unwrap_err();

    assert!(
        matches!(
            err,
            Error::InvalidFoodUnit {
                id: unit,
                reason: InvalidFoodUnit::Name(UnitNameError::BuiltIn),
            } if unit == FoodUnitId::new(id)
        ),
        "{err:?}"
    );

    pool.close().await;
}

#[sqlx::test]
async fn the_index_rejects_an_ascii_duplicate_written_directly() {
    let pool = pool().await;
    let food = insert_food(&pool, "Krossade tomater").await;
    add(&pool, food, "burk", 400.0).await;

    let result = sqlx::query("INSERT INTO food_unit (food_id, name, grams) VALUES (?, 'BURK', 1)")
        .bind(food.get())
        .execute(&pool)
        .await;

    assert!(result.is_err());

    pool.close().await;
}

fn csv(rows: &[&str]) -> String {
    let mut text = HEADER.to_owned();
    for row in rows {
        text.push_str(row);
        text.push('\n');
    }
    text
}

async fn food_id(pool: &SqlitePool, number: &str) -> FoodId {
    let id: i64 = sqlx::query_scalar(
        "SELECT id FROM food WHERE source = 'livsmedelsverket' AND source_id = ?",
    )
    .bind(number)
    .fetch_one(pool)
    .await
    .unwrap();
    FoodId::new(id)
}

#[sqlx::test]
async fn units_survive_a_reload_and_stay_on_a_removed_food_that_comes_back() {
    let pool = pool().await;
    let first = csv(&[
        "1,Krossade tomater,Crushed tomatoes,24,1.2,3.5,0.2,2026-07-01T00:00:00",
        "2,Ägg,Egg,140,12.5,0.3,9.7,2026-07-01T00:00:00",
    ]);
    sync_livsmedelsverket(&pool, &first).await.unwrap();
    let tomatoes = food_id(&pool, "1").await;
    let egg = food_id(&pool, "2").await;
    add(&pool, tomatoes, "burk", 400.0).await;
    add(&pool, egg, "st", 55.0).await;

    // A newer version changes the tomatoes and drops the egg.
    let without_egg =
        csv(&["1,Krossade tomater,Crushed tomatoes,25,1.2,3.5,0.2,2026-08-01T00:00:00"]);
    sync_livsmedelsverket(&pool, &without_egg).await.unwrap();
    assert_eq!(units(&pool, tomatoes).await, owned(&[("burk", 400.0)]));
    assert!(get_food(&pool, egg).await.unwrap().unwrap().removed);
    assert_eq!(units(&pool, egg).await, owned(&[("st", 55.0)]));

    // A removed food's units can still be changed.
    add(&pool, egg, "stort", 65.0).await;

    // The egg comes back with its units.
    let back = first.replace("2026-07-01T00:00:00", "2026-09-01T00:00:00");
    sync_livsmedelsverket(&pool, &back).await.unwrap();
    assert!(!get_food(&pool, egg).await.unwrap().unwrap().removed);
    assert_eq!(
        units(&pool, egg).await,
        owned(&[("st", 55.0), ("stort", 65.0)])
    );
    assert_eq!(units(&pool, tomatoes).await, owned(&[("burk", 400.0)]));

    pool.close().await;
}

#[sqlx::test]
async fn get_food_reads_an_active_food() {
    let pool = pool().await;
    sync_livsmedelsverket(
        &pool,
        &csv(&["1,Krossade tomater,Crushed tomatoes,24,1.2,3.5,0.2,2026-07-01T00:00:00"]),
    )
    .await
    .unwrap();
    let id = food_id(&pool, "1").await;

    assert_eq!(
        get_food(&pool, id).await.unwrap(),
        Some(StoredFood {
            food: Food {
                id,
                source: FoodSource::Livsmedelsverket,
                name: "Krossade tomater".to_owned(),
                name_en: Some("Crushed tomatoes".to_owned()),
                nutrients: Nutrients::new(24.0, 1.2, 3.5, 0.2).unwrap(),
            },
            source_id: "1".to_owned(),
            removed: false,
        })
    );

    pool.close().await;
}

#[sqlx::test]
async fn get_food_reads_a_removed_food() {
    let pool = pool().await;
    let id = insert_food(&pool, "Vatten").await;
    sqlx::query("UPDATE food SET removed_at = '2026-08-01T00:00:00Z' WHERE id = ?")
        .bind(id.get())
        .execute(&pool)
        .await
        .unwrap();

    let stored = get_food(&pool, id).await.unwrap().unwrap();

    assert!(stored.removed);
    assert_eq!(stored.food.id, id);
    assert_eq!(stored.food.name, "Vatten");
    assert_eq!(stored.food.name_en, None);

    pool.close().await;
}

#[sqlx::test]
async fn get_food_returns_none_for_an_unknown_food() {
    let pool = pool().await;
    insert_food(&pool, "Vatten").await;

    assert_eq!(get_food(&pool, FoodId::new(999)).await.unwrap(), None);

    pool.close().await;
}

#[sqlx::test]
async fn get_food_reports_an_invalid_stored_food() {
    let pool = pool().await;
    let id = insert_food(&pool, "Vatten").await;
    sqlx::query("UPDATE food SET source = 'unknown' WHERE id = ?")
        .bind(id.get())
        .execute(&pool)
        .await
        .unwrap();

    let err = get_food(&pool, id).await.unwrap_err();

    assert!(
        matches!(err, Error::InvalidFood { id: food, .. } if food == id),
        "{err:?}"
    );

    pool.close().await;
}
