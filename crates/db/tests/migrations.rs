use std::path::Path;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

async fn pragma(pool: &SqlitePool, sql: &'static str) -> String {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

fn migration_files() -> i64 {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let count = std::fs::read_dir(dir)
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext == "sql")
        })
        .count();
    i64::try_from(count).unwrap()
}

// `migrations = false` because the test applies them itself, through the
// crate's own `connect` and `migrate`, to a fresh database file.
#[sqlx::test(migrations = false)]
async fn applies_all_migrations_with_pragmas(
    _pool_opts: SqlitePoolOptions,
    connect_opts: SqliteConnectOptions,
) {
    let pool = recipe_db::connect(connect_opts.get_filename())
        .await
        .unwrap();

    recipe_db::migrate(&pool).await.unwrap();
    // Running them again is a no-op.
    recipe_db::migrate(&pool).await.unwrap();

    assert_eq!(
        recipe_db::applied_migrations(&pool).await.unwrap(),
        migration_files()
    );
    recipe_db::ping(&pool).await.unwrap();
    let version = recipe_db::sqlite_version(&pool).await.unwrap();
    assert!(version.starts_with("3."), "{version}");

    assert_eq!(
        pragma(
            &pool,
            "SELECT CAST(foreign_keys AS TEXT) FROM pragma_foreign_keys"
        )
        .await,
        "1"
    );
    assert_eq!(
        pragma(
            &pool,
            "SELECT CAST(journal_mode AS TEXT) FROM pragma_journal_mode"
        )
        .await,
        "wal"
    );
    assert_eq!(
        pragma(
            &pool,
            "SELECT CAST(timeout AS TEXT) FROM pragma_busy_timeout"
        )
        .await,
        "5000"
    );
    // NORMAL
    assert_eq!(
        pragma(
            &pool,
            "SELECT CAST(synchronous AS TEXT) FROM pragma_synchronous"
        )
        .await,
        "1"
    );

    pool.close().await;
}

// No database argument: `#[sqlx::test]` is only used for its async runtime.
#[sqlx::test]
async fn creates_missing_parent_directories() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("recipe-db-nested");
    if root.exists() {
        std::fs::remove_dir_all(&root).unwrap();
    }
    let path = root.join("nested/dir/recipe.db");

    let pool = recipe_db::connect(&path).await.unwrap();
    pool.close().await;

    assert!(path.is_file(), "{} was not created", path.display());

    std::fs::remove_dir_all(&root).unwrap();
}

// No database argument: `#[sqlx::test]` is only used for its async runtime.
#[cfg(unix)]
#[sqlx::test]
async fn unwritable_data_dir_reports_path_and_os_error() {
    use std::error::Error as _;
    use std::os::unix::fs::PermissionsExt;

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("recipe-db-unwritable");
    if dir.exists() {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

    // Root ignores directory permissions, so there's nothing to test.
    let probe = dir.join("probe");
    if std::fs::write(&probe, b"").is_ok() {
        std::fs::remove_file(&probe).unwrap();
        eprintln!("skipping: running as root ignores permissions");
    } else {
        let path = dir.join("recipe.db");
        let err = recipe_db::connect(&path).await.unwrap_err();

        assert!(matches!(err, recipe_db::Error::File { .. }), "{err:?}");
        assert!(
            err.to_string().contains(&path.display().to_string()),
            "{err}"
        );
        let source = err
            .source()
            .unwrap()
            .downcast_ref::<std::io::Error>()
            .unwrap();
        assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);
    }

    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

// No database argument: `#[sqlx::test]` is only used for its async runtime.
#[sqlx::test]
async fn in_memory_pool_keeps_one_database_with_pragmas() {
    let pool = recipe_db::connect_in_memory().await.unwrap();

    // Exactly one connection, opened up front and never closed by the pool:
    // the database disappears with it.
    let options = pool.options();
    assert_eq!(options.get_max_connections(), 1);
    assert_eq!(options.get_min_connections(), 1);
    assert_eq!(options.get_idle_timeout(), None);
    assert_eq!(options.get_max_lifetime(), None);
    assert_eq!(pool.size(), 1);
    let conn = pool.try_acquire().unwrap();
    assert!(
        pool.try_acquire().is_none(),
        "pool opened a second connection"
    );
    drop(conn);

    recipe_db::migrate(&pool).await.unwrap();

    // Every query sees the same database, even after the connection was
    // returned to the pool.
    for _ in 0..3 {
        assert_eq!(
            recipe_db::applied_migrations(&pool).await.unwrap(),
            migration_files()
        );
    }
    // A second, separate in-memory pool starts empty.
    let other = recipe_db::connect_in_memory().await.unwrap();
    assert!(recipe_db::applied_migrations(&other).await.is_err());
    other.close().await;

    assert_eq!(
        pragma(
            &pool,
            "SELECT CAST(foreign_keys AS TEXT) FROM pragma_foreign_keys"
        )
        .await,
        "1"
    );
    // SQLite doesn't use WAL for in-memory databases.
    assert_eq!(
        pragma(
            &pool,
            "SELECT CAST(journal_mode AS TEXT) FROM pragma_journal_mode"
        )
        .await,
        "memory"
    );
    assert_eq!(
        pragma(
            &pool,
            "SELECT CAST(timeout AS TEXT) FROM pragma_busy_timeout"
        )
        .await,
        "5000"
    );
    assert_eq!(
        pragma(
            &pool,
            "SELECT CAST(synchronous AS TEXT) FROM pragma_synchronous"
        )
        .await,
        "1"
    );

    pool.close().await;
}
