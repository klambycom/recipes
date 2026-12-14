//! Tests of `sync_livsmedelsverket`. Rows are read back with the unchecked
//! query functions: `just prepare` doesn't cover test code.

use recipe_db::{Error, Snapshot, SnapshotError, SqlitePool, SyncOutcome, sync_livsmedelsverket};

const HEADER: &str = "number,name,name_en,kcal,protein_g,carbs_g,fat_g,version\n";

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
struct Food {
    id: i64,
    source: String,
    source_id: String,
    name: String,
    name_en: Option<String>,
    kcal: f64,
    protein_g: f64,
    carbs_g: f64,
    fat_g: f64,
    removed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
struct Source {
    version: String,
    content_hash: String,
    loaded_at: String,
}

async fn pool() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

fn csv(rows: &[&str]) -> String {
    let mut text = HEADER.to_owned();
    for row in rows {
        text.push_str(row);
        text.push('\n');
    }
    text
}

async fn foods(pool: &SqlitePool) -> Vec<Food> {
    sqlx::query_as(
        "SELECT id, source, source_id, name, name_en, kcal, protein_g, carbs_g, fat_g, removed_at
         FROM food ORDER BY CAST(source_id AS INTEGER)",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

fn food<'a>(foods: &'a [Food], source_id: &str) -> &'a Food {
    foods
        .iter()
        .find(|food| food.source_id == source_id)
        .unwrap_or_else(|| panic!("no food {source_id}"))
}

async fn source(pool: &SqlitePool) -> Option<Source> {
    sqlx::query_as(
        "SELECT version, content_hash, loaded_at FROM food_source
         WHERE source = 'livsmedelsverket'",
    )
    .fetch_optional(pool)
    .await
    .unwrap()
}

/// The number of rows written on the pool's only connection so far.
async fn total_changes(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT total_changes()")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Logs every row written to `food` and `food_source` from now on, in the
/// temporary table `write_log`. Unlike `total_changes()`, this leaves out
/// the search index's writes. Temporary tables and triggers exist only on
/// the connection that creates them, so this relies on the pool having one
/// connection.
async fn log_writes(pool: &SqlitePool) {
    sqlx::raw_sql(
        "CREATE TEMP TABLE write_log (tbl TEXT NOT NULL, op TEXT NOT NULL);
         CREATE TEMP TRIGGER log_food_insert AFTER INSERT ON main.food
         BEGIN INSERT INTO write_log VALUES ('food', 'insert'); END;
         CREATE TEMP TRIGGER log_food_update AFTER UPDATE ON main.food
         BEGIN INSERT INTO write_log VALUES ('food', 'update'); END;
         CREATE TEMP TRIGGER log_food_delete AFTER DELETE ON main.food
         BEGIN INSERT INTO write_log VALUES ('food', 'delete'); END;
         CREATE TEMP TRIGGER log_food_source_insert AFTER INSERT ON main.food_source
         BEGIN INSERT INTO write_log VALUES ('food_source', 'insert'); END;
         CREATE TEMP TRIGGER log_food_source_update AFTER UPDATE ON main.food_source
         BEGIN INSERT INTO write_log VALUES ('food_source', 'update'); END;
         CREATE TEMP TRIGGER log_food_source_delete AFTER DELETE ON main.food_source
         BEGIN INSERT INTO write_log VALUES ('food_source', 'delete'); END;",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// The number of rows written since `log_writes`.
async fn logged_writes(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM write_log")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn sync(pool: &SqlitePool, text: &str) -> SyncOutcome {
    sync_livsmedelsverket(pool, text).await.unwrap()
}

fn loaded(version: &str, added: usize, updated: usize, removed: usize) -> SyncOutcome {
    SyncOutcome::Loaded {
        version: version.to_owned(),
        added,
        updated,
        removed,
    }
}

fn first_snapshot() -> String {
    csv(&[
        "1,Nötfärs,Minced beef,224,18.5,0,16.8,2026-07-01T00:00:00",
        "2,Äpple,Apple,52,0.3,11.4,0.2,2026-07-01T00:00:00",
        "3,Vatten,Water,0,0,0,0,2025-03-04T08:00:00.123",
        "4,Havregryn,Rolled oats,370,13,59,6.5,2026-07-01T00:00:00",
    ])
}

#[sqlx::test]
async fn first_load_inserts_every_food_and_stores_the_version() {
    let pool = pool().await;
    let text = first_snapshot();

    assert_eq!(sync(&pool, &text).await, loaded("2026-07-01", 4, 0, 0));

    let foods = foods(&pool).await;
    assert_eq!(foods.len(), 4);
    assert!(foods.iter().all(|food| food.source == "livsmedelsverket"));
    assert!(foods.iter().all(|food| food.removed_at.is_none()));
    let beef = food(&foods, "1");
    assert_eq!(beef.name, "Nötfärs");
    assert_eq!(beef.name_en.as_deref(), Some("Minced beef"));
    assert_eq!(
        (beef.kcal, beef.protein_g, beef.carbs_g, beef.fat_g),
        (224.0, 18.5, 0.0, 16.8)
    );

    let source = source(&pool).await.unwrap();
    assert_eq!(source.version, "2026-07-01");
    assert_eq!(
        source.content_hash,
        Snapshot::parse(&text).unwrap().content_hash()
    );
    source.loaded_at.parse::<jiff::Timestamp>().unwrap();
    assert!(source.loaded_at.ends_with('Z'), "{}", source.loaded_at);

    pool.close().await;
}

#[sqlx::test]
async fn the_same_snapshot_again_is_current_and_writes_nothing() {
    let pool = pool().await;
    let text = first_snapshot();
    sync(&pool, &text).await;
    let foods_before = foods(&pool).await;
    let source_before = source(&pool).await;
    let changes = total_changes(&pool).await;

    assert_eq!(
        sync(&pool, &text).await,
        SyncOutcome::Current {
            version: "2026-07-01".to_owned()
        }
    );

    assert_eq!(total_changes(&pool).await, changes);
    assert_eq!(foods(&pool).await, foods_before);
    assert_eq!(source(&pool).await, source_before);

    pool.close().await;
}

#[sqlx::test]
async fn the_same_version_with_changed_content_is_reloaded() {
    let pool = pool().await;
    sync(&pool, &first_snapshot()).await;
    let before = source(&pool).await.unwrap();

    let text = first_snapshot().replace("Äpple,Apple,52,", "Äpple,Apple,53,");
    assert_eq!(sync(&pool, &text).await, loaded("2026-07-01", 0, 1, 0));

    assert_eq!(food(&foods(&pool).await, "2").kcal, 53.0);
    let after = source(&pool).await.unwrap();
    assert_eq!(after.version, "2026-07-01");
    assert_ne!(after.content_hash, before.content_hash);
    assert_eq!(
        after.content_hash,
        Snapshot::parse(&text).unwrap().content_hash()
    );

    pool.close().await;
}

#[sqlx::test]
async fn a_newer_snapshot_writes_only_what_changed() {
    let pool = pool().await;
    sync(&pool, &first_snapshot()).await;
    let before = foods(&pool).await;
    log_writes(&pool).await;

    // 1 is unchanged, 2 has new names, 3 is gone, 4 has a new value and 5
    // is new.
    let text = csv(&[
        "1,Nötfärs,Minced beef,224,18.5,0,16.8,2026-07-01T00:00:00",
        "2,Äpple röd,Apple red,52,0.3,11.4,0.2,2027-01-15T00:00:00",
        "4,Havregryn,Rolled oats,371,13,59,6.5,2027-01-15T00:00:00",
        "5,Råg,Rye,330,9,62,1.7,2027-01-15T00:00:00",
    ]);
    assert_eq!(sync(&pool, &text).await, loaded("2027-01-15", 1, 2, 1));

    // Three foods, one removal and the `food_source` row: nothing else was
    // written.
    assert_eq!(logged_writes(&pool).await, 5);

    let after = foods(&pool).await;
    assert_eq!(food(&after, "1"), food(&before, "1"));

    let apple = food(&after, "2");
    assert_eq!(apple.id, food(&before, "2").id);
    assert_eq!(apple.name, "Äpple röd");
    assert_eq!(apple.name_en.as_deref(), Some("Apple red"));

    let oats = food(&after, "4");
    assert_eq!(oats.id, food(&before, "4").id);
    assert_eq!(oats.kcal, 371.0);

    let rye = food(&after, "5");
    assert_eq!(rye.name, "Råg");
    assert_eq!(rye.removed_at, None);

    // The missing food keeps its row and gets `removed_at`.
    let water = food(&after, "3");
    let loaded_at = source(&pool).await.unwrap().loaded_at;
    assert_eq!(
        Food {
            removed_at: None,
            ..water.clone()
        },
        *food(&before, "3")
    );
    assert_eq!(water.removed_at.as_deref(), Some(loaded_at.as_str()));

    pool.close().await;
}

#[sqlx::test]
async fn a_removed_food_that_comes_back_is_unmarked() {
    let pool = pool().await;
    sync(&pool, &first_snapshot()).await;
    let before = foods(&pool).await;

    let without_water = csv(&[
        "1,Nötfärs,Minced beef,224,18.5,0,16.8,2026-07-01T00:00:00",
        "2,Äpple,Apple,52,0.3,11.4,0.2,2026-08-01T00:00:00",
        "4,Havregryn,Rolled oats,370,13,59,6.5,2026-07-01T00:00:00",
    ]);
    assert_eq!(
        sync(&pool, &without_water).await,
        loaded("2026-08-01", 0, 0, 1)
    );
    let removed_at = food(&foods(&pool).await, "3").removed_at.clone();
    assert!(removed_at.is_some());

    // Still missing from a newer snapshot: not counted or written again.
    let still_without_water = without_water.replace("2026-08-01", "2026-09-01");
    assert_eq!(
        sync(&pool, &still_without_water).await,
        loaded("2026-09-01", 0, 0, 0)
    );
    assert_eq!(food(&foods(&pool).await, "3").removed_at, removed_at);

    // Back with the same values as before: updated in place.
    let back = first_snapshot().replace("2026-07-01T00:00:00", "2026-10-01T00:00:00");
    assert_eq!(sync(&pool, &back).await, loaded("2026-10-01", 0, 1, 0));
    assert_eq!(foods(&pool).await, before);

    pool.close().await;
}

#[sqlx::test]
async fn an_older_snapshot_is_older_and_writes_nothing() {
    let pool = pool().await;
    sync(&pool, &first_snapshot()).await;
    let foods_before = foods(&pool).await;
    let source_before = source(&pool).await;
    let changes = total_changes(&pool).await;

    let older = csv(&["1,Nötfärs,Minced beef,200,18,0,15,2025-07-01T00:00:00"]);
    assert_eq!(
        sync(&pool, &older).await,
        SyncOutcome::Older {
            snapshot: "2025-07-01".to_owned(),
            stored: "2026-07-01".to_owned(),
        }
    );

    assert_eq!(total_changes(&pool).await, changes);
    assert_eq!(foods(&pool).await, foods_before);
    assert_eq!(source(&pool).await, source_before);

    pool.close().await;
}

#[sqlx::test]
async fn a_failure_partway_leaves_the_database_unchanged() {
    let pool = pool().await;
    sync(&pool, &first_snapshot()).await;
    let foods_before = foods(&pool).await;
    let source_before = source(&pool).await;

    // No row that passes the parser violates a constraint, so a trigger
    // makes the last write of the sync fail, after the foods are written.
    sqlx::query(
        "CREATE TRIGGER fail_source_update BEFORE UPDATE ON food_source
         BEGIN SELECT RAISE(ABORT, 'test failure'); END",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Updates 1, adds 5, and removes 3 and 4.
    let text = csv(&[
        "1,Nötfärs,Minced beef,230,18.5,0,16.8,2027-01-15T00:00:00",
        "2,Äpple,Apple,52,0.3,11.4,0.2,2026-07-01T00:00:00",
        "5,Råg,Rye,330,9,62,1.7,2027-01-15T00:00:00",
    ]);
    let err = sync_livsmedelsverket(&pool, &text).await.unwrap_err();
    assert!(matches!(err, Error::Query(_)), "{err:?}");

    assert_eq!(foods(&pool).await, foods_before);
    assert_eq!(source(&pool).await, source_before);

    pool.close().await;
}

#[sqlx::test]
async fn an_invalid_snapshot_fails_before_writing() {
    let pool = pool().await;
    let changes = total_changes(&pool).await;

    let err = sync_livsmedelsverket(&pool, &csv(&["1,A,A,-1,0,0,0,2026-07-01"]))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::Snapshot(SnapshotError::Nutrients { number: 1, .. })
        ),
        "{err:?}"
    );

    assert_eq!(total_changes(&pool).await, changes);
    assert_eq!(foods(&pool).await, []);
    assert_eq!(source(&pool).await, None);

    pool.close().await;
}
