//! Tests of the measurement functions. Rows are changed with the unchecked
//! query functions: `just prepare` doesn't cover test code.

use jiff::civil::{Date, date};
use recipe_db::{
    Error, InvalidMeasurement, SqlitePool, StoredMeasurement, create_measurement,
    delete_measurement, get_measurement, list_measurements, update_measurement,
};
use recipe_domain::measurement::{Measurement, MeasurementId};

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

fn measurement(weight_kg: Option<f64>, waist_cm: Option<f64>) -> Measurement {
    Measurement::new(weight_kg, waist_cm).unwrap()
}

async fn create(
    pool: &SqlitePool,
    username: &str,
    on: Date,
    weight_kg: Option<f64>,
    waist_cm: Option<f64>,
) -> MeasurementId {
    create_measurement(pool, username, on, &measurement(weight_kg, waist_cm))
        .await
        .unwrap()
}

async fn ids(pool: &SqlitePool, username: &str) -> Vec<MeasurementId> {
    list_measurements(pool, username)
        .await
        .unwrap()
        .into_iter()
        .map(|stored| stored.id)
        .collect()
}

async fn rows(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM measurement")
        .fetch_one(pool)
        .await
        .unwrap()
}

fn assert_not_found(result: Result<impl std::fmt::Debug, Error>, expected: MeasurementId) {
    let err = result.unwrap_err();
    assert!(
        matches!(err, Error::MeasurementNotFound(id) if id == expected),
        "{err:?}"
    );
}

#[sqlx::test]
async fn create_and_get() {
    let pool = pool().await;

    let id = create(&pool, ANNA, day(20), Some(82.46), Some(91.5)).await;

    let stored = get_measurement(&pool, ANNA, id).await.unwrap();
    assert_eq!(stored.id, id);
    assert_eq!(stored.measured_on, day(20));
    assert_eq!(stored.measurement.weight_kg(), Some(82.5));
    assert_eq!(stored.measurement.waist_cm(), Some(91.5));
    assert_eq!(stored.created_at, stored.updated_at);
    let age = jiff::Timestamp::now().duration_since(stored.created_at);
    assert!(age.as_secs() < 60, "{age:?}");
}

#[sqlx::test]
async fn only_a_weight_or_only_a_waist_is_stored() {
    let pool = pool().await;

    let weight = create(&pool, ANNA, day(20), Some(82.0), None).await;
    let waist = create(&pool, ANNA, day(21), None, Some(91.5)).await;

    let stored = get_measurement(&pool, ANNA, weight).await.unwrap();
    assert_eq!(stored.measurement, measurement(Some(82.0), None));
    let stored = get_measurement(&pool, ANNA, waist).await.unwrap();
    assert_eq!(stored.measurement, measurement(None, Some(91.5)));
}

#[sqlx::test]
async fn a_second_entry_on_the_same_date_is_a_duplicate() {
    let pool = pool().await;
    let existing = create(&pool, ANNA, day(20), Some(82.0), None).await;

    let err = create_measurement(&pool, ANNA, day(20), &measurement(None, Some(91.5)))
        .await
        .unwrap_err();

    assert!(
        matches!(err, Error::DuplicateMeasurementDate { existing: id } if id == existing),
        "{err:?}"
    );
    assert_eq!(rows(&pool).await, 1);
    let stored = get_measurement(&pool, ANNA, existing).await.unwrap();
    assert_eq!(stored.measurement, measurement(Some(82.0), None));
}

#[sqlx::test]
async fn another_user_can_log_on_the_same_date() {
    let pool = pool().await;
    let anna = create(&pool, ANNA, day(20), Some(82.0), None).await;

    let bertil = create(&pool, BERTIL, day(20), Some(95.0), None).await;

    assert_ne!(anna, bertil);
    assert_eq!(ids(&pool, ANNA).await, [anna]);
    assert_eq!(ids(&pool, BERTIL).await, [bertil]);
}

#[sqlx::test]
async fn list_is_newest_first_and_only_the_users_entries() {
    let pool = pool().await;
    let middle = create(&pool, ANNA, day(15), Some(82.0), None).await;
    let newest = create(&pool, ANNA, day(21), None, Some(91.0)).await;
    create(&pool, BERTIL, day(22), Some(95.0), None).await;
    let oldest = create(&pool, ANNA, day(1), Some(83.0), Some(92.0)).await;

    let list = list_measurements(&pool, ANNA).await.unwrap();

    assert_eq!(
        list.iter().map(|stored| stored.id).collect::<Vec<_>>(),
        [newest, middle, oldest]
    );
    assert_eq!(
        list.iter()
            .map(|stored| stored.measured_on)
            .collect::<Vec<_>>(),
        [day(21), day(15), day(1)]
    );
    assert_eq!(list_measurements(&pool, "nobody").await.unwrap(), []);
}

#[sqlx::test]
async fn update_keeps_or_clears_each_value() {
    let pool = pool().await;
    let id = create(&pool, ANNA, day(20), Some(82.0), Some(91.5)).await;
    let before = get_measurement(&pool, ANNA, id).await.unwrap();

    update_measurement(&pool, ANNA, id, day(20), &measurement(Some(81.6), None))
        .await
        .unwrap();
    let stored = get_measurement(&pool, ANNA, id).await.unwrap();
    assert_eq!(stored.measurement, measurement(Some(81.6), None));
    assert_eq!(stored.created_at, before.created_at);
    assert!(stored.updated_at >= before.updated_at);

    update_measurement(&pool, ANNA, id, day(20), &measurement(None, Some(90.0)))
        .await
        .unwrap();
    let stored = get_measurement(&pool, ANNA, id).await.unwrap();
    assert_eq!(stored.measurement, measurement(None, Some(90.0)));
}

#[sqlx::test]
async fn update_can_move_to_a_free_date_or_keep_its_own() {
    let pool = pool().await;
    let id = create(&pool, ANNA, day(20), Some(82.0), None).await;
    create(&pool, BERTIL, day(18), Some(95.0), None).await;

    update_measurement(&pool, ANNA, id, day(20), &measurement(Some(81.0), None))
        .await
        .unwrap();
    update_measurement(&pool, ANNA, id, day(18), &measurement(Some(81.0), None))
        .await
        .unwrap();

    let stored = get_measurement(&pool, ANNA, id).await.unwrap();
    assert_eq!(stored.measured_on, day(18));
}

#[sqlx::test]
async fn update_to_a_taken_date_is_a_duplicate() {
    let pool = pool().await;
    let taken = create(&pool, ANNA, day(19), Some(83.0), None).await;
    let id = create(&pool, ANNA, day(20), Some(82.0), None).await;

    let err = update_measurement(&pool, ANNA, id, day(19), &measurement(Some(81.0), None))
        .await
        .unwrap_err();

    assert!(
        matches!(err, Error::DuplicateMeasurementDate { existing } if existing == taken),
        "{err:?}"
    );
    let stored = get_measurement(&pool, ANNA, id).await.unwrap();
    assert_eq!(stored.measured_on, day(20));
    assert_eq!(stored.measurement, measurement(Some(82.0), None));
}

#[sqlx::test]
async fn another_users_entry_is_not_found() {
    let pool = pool().await;
    let id = create(&pool, ANNA, day(20), Some(82.0), None).await;

    assert_not_found(get_measurement(&pool, BERTIL, id).await, id);
    assert_not_found(
        update_measurement(&pool, BERTIL, id, day(20), &measurement(Some(100.0), None)).await,
        id,
    );
    assert_not_found(delete_measurement(&pool, BERTIL, id).await, id);

    let stored = get_measurement(&pool, ANNA, id).await.unwrap();
    assert_eq!(stored.measurement, measurement(Some(82.0), None));
}

#[sqlx::test]
async fn updating_another_users_entry_to_a_taken_date_is_not_found() {
    let pool = pool().await;
    let id = create(&pool, ANNA, day(20), Some(82.0), None).await;
    create(&pool, BERTIL, day(19), Some(95.0), None).await;

    assert_not_found(
        update_measurement(&pool, BERTIL, id, day(19), &measurement(Some(90.0), None)).await,
        id,
    );
}

#[sqlx::test]
async fn an_unknown_id_is_not_found() {
    let pool = pool().await;
    let missing = MeasurementId::new(42);

    assert_not_found(get_measurement(&pool, ANNA, missing).await, missing);
    assert_not_found(
        update_measurement(
            &pool,
            ANNA,
            missing,
            day(20),
            &measurement(Some(82.0), None),
        )
        .await,
        missing,
    );
    assert_not_found(delete_measurement(&pool, ANNA, missing).await, missing);
    assert_eq!(rows(&pool).await, 0);
}

#[sqlx::test]
async fn delete_removes_the_row() {
    let pool = pool().await;
    let deleted = create(&pool, ANNA, day(20), Some(82.0), None).await;
    let kept = create(&pool, ANNA, day(21), Some(81.0), None).await;

    delete_measurement(&pool, ANNA, deleted).await.unwrap();

    assert_eq!(ids(&pool, ANNA).await, [kept]);
    assert_not_found(get_measurement(&pool, ANNA, deleted).await, deleted);
    assert_not_found(delete_measurement(&pool, ANNA, deleted).await, deleted);
    // The date is free again.
    create(&pool, ANNA, day(20), Some(82.0), None).await;
}

#[sqlx::test]
async fn corrupt_date_or_timestamp_is_an_error() {
    for (sql, expected_field) in [
        (
            "UPDATE measurement SET measured_on = 'x' WHERE id = ?",
            "measured_on",
        ),
        (
            "UPDATE measurement SET created_at = 'x' WHERE id = ?",
            "created_at",
        ),
        (
            "UPDATE measurement SET updated_at = 'x' WHERE id = ?",
            "updated_at",
        ),
    ] {
        let pool = pool().await;
        let id = create(&pool, ANNA, day(20), Some(82.0), None).await;
        sqlx::query(sql)
            .bind(id.get())
            .execute(&pool)
            .await
            .unwrap();

        for err in [
            list_measurements(&pool, ANNA).await.unwrap_err(),
            get_measurement(&pool, ANNA, id).await.unwrap_err(),
        ] {
            assert!(
                matches!(
                    &err,
                    Error::InvalidMeasurement {
                        id: bad,
                        reason: InvalidMeasurement::Date { field, value, .. }
                            | InvalidMeasurement::Timestamp { field, value, .. },
                    } if *bad == id && *field == expected_field && value == "x"
                ),
                "{sql}: {err:?}"
            );
        }
    }
}

#[sqlx::test]
async fn out_of_range_values_are_an_error() {
    for sql in [
        "UPDATE measurement SET weight_kg = 1000 WHERE id = ?",
        "UPDATE measurement SET weight_kg = NULL, waist_cm = NULL WHERE id = ?",
    ] {
        let pool = pool().await;
        let id = create(&pool, ANNA, day(20), Some(82.0), None).await;
        sqlx::query("PRAGMA ignore_check_constraints = ON")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(sql)
            .bind(id.get())
            .execute(&pool)
            .await
            .unwrap();

        let err = get_measurement(&pool, ANNA, id).await.unwrap_err();

        assert!(
            matches!(
                &err,
                Error::InvalidMeasurement {
                    id: bad,
                    reason: InvalidMeasurement::Value(_),
                } if *bad == id
            ),
            "{sql}: {err:?}"
        );
    }
}

#[sqlx::test]
async fn check_constraints_reject_invalid_measurements() {
    let pool = pool().await;
    let id = create(&pool, ANNA, day(20), Some(82.0), Some(91.0)).await;
    create(&pool, ANNA, day(21), Some(82.0), None).await;

    for sql in [
        "UPDATE measurement SET weight_kg = 0 WHERE id = ?",
        "UPDATE measurement SET waist_cm = -1 WHERE id = ?",
        "UPDATE measurement SET weight_kg = NULL, waist_cm = NULL WHERE id = ?",
        "UPDATE measurement SET measured_on = '2026-12-21' WHERE id = ?",
    ] {
        let result = sqlx::query(sql).bind(id.get()).execute(&pool).await;
        assert!(result.is_err(), "{sql} was accepted");
    }
}

#[sqlx::test]
async fn list_and_get_read_the_same_entry() {
    let pool = pool().await;
    let id = create(&pool, ANNA, day(20), Some(82.0), None).await;

    let list: Vec<StoredMeasurement> = list_measurements(&pool, ANNA).await.unwrap();

    assert_eq!(list, [get_measurement(&pool, ANNA, id).await.unwrap()]);
}
