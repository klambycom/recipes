//! Tests of the committed Livsmedelsverket snapshot. Rows are read back with
//! the unchecked query functions: `just prepare` doesn't cover test code.

use recipe_db::{LIVSMEDELSVERKET_SNAPSHOT, Snapshot, SyncOutcome, sync_livsmedelsverket};

#[test]
fn the_committed_snapshot_parses() {
    let snapshot = Snapshot::parse(LIVSMEDELSVERKET_SNAPSHOT).unwrap();

    assert!(
        snapshot.rows().len() > 2000,
        "{} foods",
        snapshot.rows().len()
    );
}

#[sqlx::test]
async fn the_committed_snapshot_loads_into_an_empty_database() {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    let snapshot = Snapshot::parse(LIVSMEDELSVERKET_SNAPSHOT).unwrap();

    let outcome = sync_livsmedelsverket(&pool, LIVSMEDELSVERKET_SNAPSHOT)
        .await
        .unwrap();

    assert_eq!(
        outcome,
        SyncOutcome::Loaded {
            version: snapshot.version().to_owned(),
            added: snapshot.rows().len(),
            updated: 0,
            removed: 0,
        }
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM food")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(usize::try_from(count).unwrap(), snapshot.rows().len());

    pool.close().await;
}
