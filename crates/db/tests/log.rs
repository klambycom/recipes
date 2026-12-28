//! Tests of the daily log functions. Foods are inserted, and rows are
//! changed with the unchecked query functions: `just prepare` doesn't cover
//! test code.

use jiff::civil::{Date, date};
use recipe_db::{
    EntryKind, Error, InvalidLogEntry, LogEntry, NewFoodEntry, SqlitePool, create_estimate,
    create_food_entry, delete_log_entry, get_log_entry, list_day, update_estimate,
    update_food_entry,
};
use recipe_domain::food::FoodId;
use recipe_domain::log::{LogEntryId, QuickEstimate, Slot};
use recipe_domain::recipe::{Grams, NutrientTotals};

const ANNA: &str = "anna";
const BERTIL: &str = "bertil";

async fn pool() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

fn day(day: i8) -> Date {
    date(2026, 12, day)
}

/// Inserts a Livsmedelsverket food and returns its id.
async fn insert_food(pool: &SqlitePool, name: &str) -> FoodId {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO food (source, source_id, name, kcal, protein_g, carbs_g, fat_g)
         VALUES ('livsmedelsverket', ?, ?, 350, 12, 70, 2)
         RETURNING id",
    )
    .bind(name)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    FoodId::new(id)
}

fn grams(value: f64) -> Grams {
    Grams::new(value).unwrap()
}

/// 2 dl (120 g) of the food, with 420 kcal, 14.4 g protein, 84 g carbs and
/// 2.4 g fat.
fn flour(food_id: FoodId) -> NewFoodEntry {
    NewFoodEntry {
        food_id,
        name: "Vetemjöl".to_owned(),
        amount: 2.0,
        unit: "dl".to_owned(),
        grams: grams(120.0),
        values: NutrientTotals {
            kcal: 420.0,
            protein_g: 14.4,
            carbs_g: 84.0,
            fat_g: 2.4,
        },
    }
}

fn estimate(label: &str, kcal: f64, protein_g: f64) -> QuickEstimate {
    QuickEstimate::new(label, kcal, protein_g).unwrap()
}

async fn add_estimate(
    pool: &SqlitePool,
    username: &str,
    on: Date,
    slot: Slot,
    label: &str,
) -> LogEntryId {
    create_estimate(pool, username, on, slot, &estimate(label, 450.0, 20.0))
        .await
        .unwrap()
}

async fn ids(pool: &SqlitePool, username: &str, on: Date) -> Vec<LogEntryId> {
    list_day(pool, username, on)
        .await
        .unwrap()
        .into_iter()
        .map(|entry| entry.id)
        .collect()
}

async fn rows(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM log_entry")
        .fetch_one(pool)
        .await
        .unwrap()
}

fn assert_not_found(result: Result<impl std::fmt::Debug, Error>, expected: LogEntryId) {
    let err = result.unwrap_err();
    assert!(
        matches!(err, Error::LogEntryNotFound(id) if id == expected),
        "{err:?}"
    );
}

fn assert_close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
}

#[sqlx::test]
async fn create_and_get_a_food_entry() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;

    let id = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &flour(food))
        .await
        .unwrap();

    let entry = get_log_entry(&pool, ANNA, id).await.unwrap();
    assert_eq!(entry.id, id);
    assert_eq!(entry.eaten_on, day(20));
    assert_eq!(entry.slot, Slot::Lunch);
    assert_eq!(entry.name, "Vetemjöl");
    assert_eq!(
        entry.kind,
        EntryKind::Food {
            food_id: food,
            amount: 2.0,
            unit: "dl".to_owned(),
            grams: grams(120.0),
            carbs_g: 84.0,
            fat_g: 2.4,
        }
    );
    assert_eq!(entry.kcal, 420.0);
    assert_eq!(entry.protein_g, 14.4);
    assert_eq!(entry.created_at, entry.updated_at);
    let age = jiff::Timestamp::now().duration_since(entry.created_at);
    assert!(age.as_secs() < 60, "{age:?}");
}

#[sqlx::test]
async fn create_and_get_a_quick_estimate() {
    let pool = pool().await;

    let id = create_estimate(
        &pool,
        ANNA,
        day(20),
        Slot::Snack,
        &estimate(" Café sandwich ", 450.04, 20.0),
    )
    .await
    .unwrap();

    let entry = get_log_entry(&pool, ANNA, id).await.unwrap();
    assert_eq!(entry.id, id);
    assert_eq!(entry.eaten_on, day(20));
    assert_eq!(entry.slot, Slot::Snack);
    assert_eq!(entry.name, "Café sandwich");
    assert_eq!(entry.kind, EntryKind::Estimate);
    assert_eq!(entry.kcal, 450.0);
    assert_eq!(entry.protein_g, 20.0);
    assert_eq!(entry.created_at, entry.updated_at);
}

#[sqlx::test]
async fn a_food_entry_for_an_unknown_food_is_refused() {
    let pool = pool().await;
    let missing = FoodId::new(42);

    let err = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &flour(missing))
        .await
        .unwrap_err();

    assert!(
        matches!(err, Error::UnknownFood(id) if id == missing),
        "{err:?}"
    );
    assert_eq!(rows(&pool).await, 0);
}

#[sqlx::test]
async fn list_day_is_in_the_order_added_and_only_the_users_day() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;
    let first = add_estimate(&pool, ANNA, day(20), Slot::Dinner, "Pizza").await;
    let second = create_food_entry(&pool, ANNA, day(20), Slot::Breakfast, &flour(food))
        .await
        .unwrap();
    let third = add_estimate(&pool, ANNA, day(20), Slot::Breakfast, "Kaffe").await;
    add_estimate(&pool, ANNA, day(19), Slot::Lunch, "Yesterday").await;
    add_estimate(&pool, BERTIL, day(20), Slot::Lunch, "Bertil's").await;

    assert_eq!(ids(&pool, ANNA, day(20)).await, [first, second, third]);
    assert_eq!(list_day(&pool, "nobody", day(20)).await.unwrap(), []);
    assert_eq!(list_day(&pool, ANNA, day(21)).await.unwrap(), []);
}

#[sqlx::test]
async fn list_day_orders_by_id() {
    let pool = pool().await;
    let a = add_estimate(&pool, ANNA, day(20), Slot::Lunch, "a").await;
    let b = add_estimate(&pool, ANNA, day(20), Slot::Lunch, "b").await;
    let c = add_estimate(&pool, ANNA, day(20), Slot::Lunch, "c").await;
    // Changing an entry doesn't move it.
    update_estimate(&pool, ANNA, a, Slot::Lunch, &estimate("a2", 1.0, 1.0))
        .await
        .unwrap();

    let listed = ids(&pool, ANNA, day(20)).await;

    assert_eq!(listed, [a, b, c]);
}

#[sqlx::test]
async fn update_food_entry_scales_the_stored_values() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;
    let id = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &flour(food))
        .await
        .unwrap();
    let before = get_log_entry(&pool, ANNA, id).await.unwrap();
    // The food's current values are never read.
    sqlx::query("UPDATE food SET kcal = 1, protein_g = 1, carbs_g = 1, fat_g = 1")
        .execute(&pool)
        .await
        .unwrap();

    update_food_entry(&pool, ANNA, id, Slot::Dinner, 1.0, "dl", grams(60.0))
        .await
        .unwrap();

    let entry = get_log_entry(&pool, ANNA, id).await.unwrap();
    assert_eq!(entry.slot, Slot::Dinner);
    assert_eq!(entry.eaten_on, day(20));
    assert_eq!(entry.name, "Vetemjöl");
    let EntryKind::Food {
        food_id,
        amount,
        unit,
        grams: stored_grams,
        carbs_g,
        fat_g,
    } = &entry.kind
    else {
        panic!("{:?}", entry.kind);
    };
    assert_eq!(*food_id, food);
    assert_eq!(*amount, 1.0);
    assert_eq!(unit, "dl");
    assert_eq!(*stored_grams, grams(60.0));
    assert_close(entry.kcal, 210.0);
    assert_close(entry.protein_g, 7.2);
    assert_close(*carbs_g, 42.0);
    assert_close(*fat_g, 1.2);
    assert_eq!(entry.created_at, before.created_at);
    assert!(entry.updated_at >= before.updated_at);
}

#[sqlx::test]
async fn update_food_entry_with_the_same_grams_keeps_the_values() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;
    let id = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &flour(food))
        .await
        .unwrap();
    let before = get_log_entry(&pool, ANNA, id).await.unwrap();

    update_food_entry(&pool, ANNA, id, Slot::Snack, 120.0, "g", grams(120.0))
        .await
        .unwrap();

    let entry = get_log_entry(&pool, ANNA, id).await.unwrap();
    assert_eq!(entry.slot, Slot::Snack);
    assert_eq!(entry.kcal, before.kcal);
    assert_eq!(entry.protein_g, before.protein_g);
    let EntryKind::Food {
        amount,
        unit,
        carbs_g,
        fat_g,
        ..
    } = &entry.kind
    else {
        panic!("{:?}", entry.kind);
    };
    assert_eq!((*amount, unit.as_str()), (120.0, "g"));
    assert_eq!((*carbs_g, *fat_g), (84.0, 2.4));
}

fn assert_not_finite(result: Result<impl std::fmt::Debug, Error>, expected: &str) {
    let err = result.unwrap_err();
    assert!(
        matches!(err, Error::LogValueNotFinite { field, value }
            if field == expected && !value.is_finite()),
        "{err:?}"
    );
}

#[sqlx::test]
async fn create_food_entry_refuses_values_that_are_not_finite() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;
    for field in ["kcal", "protein_g", "carbs_g", "fat_g"] {
        for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            let mut entry = flour(food);
            let values = &mut entry.values;
            *match field {
                "kcal" => &mut values.kcal,
                "protein_g" => &mut values.protein_g,
                "carbs_g" => &mut values.carbs_g,
                _ => &mut values.fat_g,
            } = value;

            let result = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &entry).await;

            assert_not_finite(result, field);
        }
    }
    assert_eq!(rows(&pool).await, 0);
}

#[sqlx::test]
async fn update_food_entry_refuses_values_that_overflow() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;
    let entry = NewFoodEntry {
        amount: 1.0,
        unit: "g".to_owned(),
        grams: grams(1.0),
        values: NutrientTotals {
            kcal: f64::MAX,
            protein_g: 1.0,
            carbs_g: 1.0,
            fat_g: 1.0,
        },
        ..flour(food)
    };
    let id = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &entry)
        .await
        .unwrap();
    let before = get_log_entry(&pool, ANNA, id).await.unwrap();

    let result = update_food_entry(&pool, ANNA, id, Slot::Dinner, 10.0, "g", grams(10.0)).await;

    assert_not_finite(result, "kcal");
    assert_eq!(get_log_entry(&pool, ANNA, id).await.unwrap(), before);
}

#[sqlx::test]
async fn update_estimate_replaces_its_values() {
    let pool = pool().await;
    let id = add_estimate(&pool, ANNA, day(20), Slot::Lunch, "Café sandwich").await;
    let before = get_log_entry(&pool, ANNA, id).await.unwrap();

    update_estimate(
        &pool,
        ANNA,
        id,
        Slot::Snack,
        &estimate("Kanelbulle", 300.0, 0.0),
    )
    .await
    .unwrap();

    let entry = get_log_entry(&pool, ANNA, id).await.unwrap();
    assert_eq!(entry.slot, Slot::Snack);
    assert_eq!(entry.eaten_on, day(20));
    assert_eq!(entry.name, "Kanelbulle");
    assert_eq!(entry.kind, EntryKind::Estimate);
    assert_eq!(entry.kcal, 300.0);
    assert_eq!(entry.protein_g, 0.0);
    assert_eq!(entry.created_at, before.created_at);
    assert!(entry.updated_at >= before.updated_at);
}

#[sqlx::test]
async fn each_update_refuses_the_other_kind() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;
    let food_entry = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &flour(food))
        .await
        .unwrap();
    let quick = add_estimate(&pool, ANNA, day(20), Slot::Lunch, "Café sandwich").await;
    let before = list_day(&pool, ANNA, day(20)).await.unwrap();

    assert_not_found(
        update_food_entry(&pool, ANNA, quick, Slot::Dinner, 1.0, "g", grams(1.0)).await,
        quick,
    );
    assert_not_found(
        update_estimate(
            &pool,
            ANNA,
            food_entry,
            Slot::Dinner,
            &estimate("x", 1.0, 1.0),
        )
        .await,
        food_entry,
    );

    assert_eq!(list_day(&pool, ANNA, day(20)).await.unwrap(), before);
}

#[sqlx::test]
async fn another_users_entry_is_not_found() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;
    let food_entry = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &flour(food))
        .await
        .unwrap();
    let quick = add_estimate(&pool, ANNA, day(20), Slot::Lunch, "Café sandwich").await;
    let before = list_day(&pool, ANNA, day(20)).await.unwrap();

    for id in [food_entry, quick] {
        assert_not_found(get_log_entry(&pool, BERTIL, id).await, id);
        assert_not_found(delete_log_entry(&pool, BERTIL, id).await, id);
    }
    assert_not_found(
        update_food_entry(
            &pool,
            BERTIL,
            food_entry,
            Slot::Dinner,
            1.0,
            "g",
            grams(1.0),
        )
        .await,
        food_entry,
    );
    assert_not_found(
        update_estimate(&pool, BERTIL, quick, Slot::Dinner, &estimate("x", 1.0, 1.0)).await,
        quick,
    );

    assert_eq!(list_day(&pool, ANNA, day(20)).await.unwrap(), before);
}

#[sqlx::test]
async fn an_unknown_id_is_not_found() {
    let pool = pool().await;
    let missing = LogEntryId::new(42);

    assert_not_found(get_log_entry(&pool, ANNA, missing).await, missing);
    assert_not_found(
        update_food_entry(&pool, ANNA, missing, Slot::Lunch, 1.0, "g", grams(1.0)).await,
        missing,
    );
    assert_not_found(
        update_estimate(&pool, ANNA, missing, Slot::Lunch, &estimate("x", 1.0, 1.0)).await,
        missing,
    );
    assert_not_found(delete_log_entry(&pool, ANNA, missing).await, missing);
    assert_eq!(rows(&pool).await, 0);
}

#[sqlx::test]
async fn delete_removes_the_row() {
    let pool = pool().await;
    let deleted = add_estimate(&pool, ANNA, day(20), Slot::Lunch, "a").await;
    let kept = add_estimate(&pool, ANNA, day(20), Slot::Lunch, "b").await;

    delete_log_entry(&pool, ANNA, deleted).await.unwrap();

    assert_eq!(ids(&pool, ANNA, day(20)).await, [kept]);
    assert_eq!(rows(&pool).await, 1);
    assert_not_found(get_log_entry(&pool, ANNA, deleted).await, deleted);
    assert_not_found(delete_log_entry(&pool, ANNA, deleted).await, deleted);
}

/// The slot, food id, amount, unit, grams, kcal, carbs and fat of a raw
/// `log_entry` insert.
type Row = (
    &'static str,
    Option<i64>,
    Option<f64>,
    Option<&'static str>,
    Option<f64>,
    f64,
    Option<f64>,
    Option<f64>,
);

#[sqlx::test]
async fn check_constraints_reject_mixed_kinds_and_bad_values() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;
    let insert = "INSERT INTO log_entry (username, eaten_on, slot, name, food_id, amount, unit,
                                         grams, kcal, protein_g, carbs_g, fat_g,
                                         created_at, updated_at)
                  VALUES ('anna', '2026-12-20', ?, 'x', ?, ?, ?, ?, ?, 0, ?, ?,
                          '2026-12-20T08:00:00Z', '2026-12-20T08:00:00Z')";

    // A complete food entry and a complete quick estimate are accepted.
    let accepted: [Row; 2] = [
        (
            "lunch",
            Some(food.get()),
            Some(1.0),
            Some("g"),
            Some(1.0),
            1.0,
            Some(0.0),
            Some(0.0),
        ),
        ("lunch", None, None, None, None, 1.0, None, None),
    ];
    let rejected: [Row; 11] = [
        // Mixed kinds.
        ("lunch", Some(food.get()), None, None, None, 1.0, None, None),
        (
            "lunch",
            None,
            Some(1.0),
            Some("g"),
            Some(1.0),
            1.0,
            Some(0.0),
            Some(0.0),
        ),
        (
            "lunch",
            Some(food.get()),
            Some(1.0),
            Some("g"),
            Some(1.0),
            1.0,
            None,
            Some(0.0),
        ),
        ("lunch", None, None, None, None, 1.0, Some(0.0), None),
        (
            "lunch",
            Some(food.get()),
            Some(1.0),
            None,
            Some(1.0),
            1.0,
            Some(0.0),
            Some(0.0),
        ),
        // Bad values.
        ("brunch", None, None, None, None, 1.0, None, None),
        ("lunch", None, None, None, None, -1.0, None, None),
        (
            "lunch",
            Some(food.get()),
            Some(0.0),
            Some("g"),
            Some(1.0),
            1.0,
            Some(0.0),
            Some(0.0),
        ),
        (
            "lunch",
            Some(food.get()),
            Some(1.0),
            Some("g"),
            Some(0.0),
            1.0,
            Some(0.0),
            Some(0.0),
        ),
        (
            "lunch",
            Some(food.get()),
            Some(1.0),
            Some("g"),
            Some(1.0),
            1.0,
            Some(-1.0),
            Some(0.0),
        ),
        // An unknown food.
        (
            "lunch",
            Some(food.get() + 1),
            Some(1.0),
            Some("g"),
            Some(1.0),
            1.0,
            Some(0.0),
            Some(0.0),
        ),
    ];

    for (accept, rows) in [(true, &accepted[..]), (false, &rejected[..])] {
        for row in rows {
            let (slot, food_id, amount, unit, grams, kcal, carbs_g, fat_g) = *row;
            let result = sqlx::query(insert)
                .bind(slot)
                .bind(food_id)
                .bind(amount)
                .bind(unit)
                .bind(grams)
                .bind(kcal)
                .bind(carbs_g)
                .bind(fat_g)
                .execute(&pool)
                .await;
            assert_eq!(result.is_ok(), accept, "{row:?}: {result:?}");
        }
    }
}

#[sqlx::test]
async fn corrupt_date_slot_or_timestamp_is_an_error() {
    for (sql, expected_field) in [
        (
            "UPDATE log_entry SET eaten_on = 'x' WHERE id = ?",
            "eaten_on",
        ),
        (
            "UPDATE log_entry SET created_at = 'x' WHERE id = ?",
            "created_at",
        ),
        (
            "UPDATE log_entry SET updated_at = 'x' WHERE id = ?",
            "updated_at",
        ),
        ("UPDATE log_entry SET slot = 'x' WHERE id = ?", "slot"),
    ] {
        let pool = pool().await;
        let id = add_estimate(&pool, ANNA, day(20), Slot::Lunch, "a").await;
        sqlx::query("PRAGMA ignore_check_constraints = ON")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(sql)
            .bind(id.get())
            .execute(&pool)
            .await
            .unwrap();

        let mut errors = vec![get_log_entry(&pool, ANNA, id).await.unwrap_err()];
        // A corrupt date is no longer on the listed day.
        if expected_field != "eaten_on" {
            errors.push(list_day(&pool, ANNA, day(20)).await.unwrap_err());
        }
        for err in errors {
            assert!(
                matches!(
                    &err,
                    Error::InvalidLogEntry {
                        id: bad,
                        reason: InvalidLogEntry::Date { field, value, .. }
                            | InvalidLogEntry::Timestamp { field, value, .. },
                    } if *bad == id && *field == expected_field && value == "x"
                ) || matches!(
                    &err,
                    Error::InvalidLogEntry {
                        id: bad,
                        reason: InvalidLogEntry::Slot { value },
                    } if *bad == id && expected_field == "slot" && value == "x"
                ),
                "{sql}: {err:?}"
            );
        }
    }
}

#[sqlx::test]
async fn corrupt_values_or_mixed_kinds_are_an_error() {
    for (sql, expect_kind) in [
        ("UPDATE log_entry SET kcal = -1 WHERE id = ?", false),
        ("UPDATE log_entry SET grams = 0 WHERE id = ?", false),
        ("UPDATE log_entry SET amount = -2 WHERE id = ?", false),
        ("UPDATE log_entry SET fat_g = -1 WHERE id = ?", false),
        ("UPDATE log_entry SET unit = NULL WHERE id = ?", true),
    ] {
        let pool = pool().await;
        let food = insert_food(&pool, "Vetemjöl").await;
        let id = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &flour(food))
            .await
            .unwrap();
        sqlx::query("PRAGMA ignore_check_constraints = ON")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(sql)
            .bind(id.get())
            .execute(&pool)
            .await
            .unwrap();

        let err = get_log_entry(&pool, ANNA, id).await.unwrap_err();

        let matched = match &err {
            Error::InvalidLogEntry {
                id: bad,
                reason: InvalidLogEntry::Kind,
            } => *bad == id && expect_kind,
            Error::InvalidLogEntry {
                id: bad,
                reason: InvalidLogEntry::Value { .. },
            } => *bad == id && !expect_kind,
            _ => false,
        };
        assert!(matched, "{sql}: {err:?}");
    }
}

#[sqlx::test]
async fn update_food_entry_refuses_corrupt_stored_grams() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;
    let id = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &flour(food))
        .await
        .unwrap();
    sqlx::query("PRAGMA ignore_check_constraints = ON")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE log_entry SET grams = 0 WHERE id = ?")
        .bind(id.get())
        .execute(&pool)
        .await
        .unwrap();

    let err = update_food_entry(&pool, ANNA, id, Slot::Lunch, 1.0, "g", grams(10.0))
        .await
        .unwrap_err();

    assert!(
        matches!(
            &err,
            Error::InvalidLogEntry {
                id: bad,
                reason: InvalidLogEntry::Value { field: "grams", .. },
            } if *bad == id
        ),
        "{err:?}"
    );
    let kcal: f64 = sqlx::query_scalar("SELECT kcal FROM log_entry WHERE id = ?")
        .bind(id.get())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(kcal, 420.0);
}

#[sqlx::test]
async fn list_and_get_read_the_same_entry() {
    let pool = pool().await;
    let food = insert_food(&pool, "Vetemjöl").await;
    let food_entry = create_food_entry(&pool, ANNA, day(20), Slot::Lunch, &flour(food))
        .await
        .unwrap();
    let quick = add_estimate(&pool, ANNA, day(20), Slot::Lunch, "a").await;

    let list: Vec<LogEntry> = list_day(&pool, ANNA, day(20)).await.unwrap();

    assert_eq!(
        list,
        [
            get_log_entry(&pool, ANNA, food_entry).await.unwrap(),
            get_log_entry(&pool, ANNA, quick).await.unwrap(),
        ]
    );
}
