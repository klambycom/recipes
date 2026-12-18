//! Tests of the `recipe_image` table's layout: `jpeg` is its last column
//! (migration 0007), so reading an image's size and hash doesn't read its
//! bytes. Rows are read back with the unchecked query functions: `just
//! prepare` doesn't cover test code.

use std::path::{Path, PathBuf};

use libsqlite3_sys::{SQLITE_DBSTATUS_CACHE_MISS, SQLITE_OK, sqlite3_db_status};
use recipe_db::{
    ImageInfo, SqlitePool, StoredImage, archive_recipe, create_recipe, get_recipe,
    get_recipe_image, list_archived_recipes, list_recipes, set_recipe_image,
};
use recipe_domain::recipe::{RecipeDraft, RecipeId, RecipeName, Servings, Times};
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

/// The crate's migrations, so a test can stop before 0007.
static MIGRATIONS: Migrator = sqlx::migrate!();

/// The last migration that stores `jpeg` before `width`, `height` and
/// `hash`.
const BYTES_FIRST: i64 = 6;

/// Images per database in the page-count test, half of them archived.
const IMAGES: usize = 10;

/// About the size of a stored 1200 px JPEG; with 4 KiB pages it fills about
/// 50 overflow pages.
const JPEG_SIZE: usize = 200_000;

fn draft(name: &str) -> RecipeDraft {
    RecipeDraft {
        name: RecipeName::new(name).unwrap(),
        description: None,
        servings: Servings::new(4).unwrap(),
        source_url: None,
        times: Times::default(),
        ingredients: Vec::new(),
        steps: Vec::new(),
    }
}

#[sqlx::test]
async fn jpeg_is_the_last_column() {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();

    let columns: Vec<(String, String, bool, i64)> = sqlx::query_as(
        "SELECT name, type, \"notnull\", pk FROM pragma_table_info('recipe_image') ORDER BY cid",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let expected = [
        ("recipe_id", "INTEGER", false, 1),
        ("width", "INTEGER", true, 0),
        ("height", "INTEGER", true, 0),
        ("hash", "TEXT", true, 0),
        ("jpeg", "BLOB", true, 0),
    ]
    .map(|(name, kind, not_null, pk)| (name.to_owned(), kind.to_owned(), not_null, pk));
    assert_eq!(columns, expected);

    let foreign_keys: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT \"from\", \"table\", \"to\" FROM pragma_foreign_key_list('recipe_image')",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        foreign_keys,
        [("recipe_id".to_owned(), "recipe".to_owned(), "id".to_owned())]
    );
    let unknown_recipe = sqlx::query(
        "INSERT INTO recipe_image (recipe_id, width, height, hash, jpeg)
         VALUES (999, 1200, 800, '0123456789abcdef', x'00')",
    )
    .execute(&pool)
    .await;
    assert!(unknown_recipe.is_err(), "{unknown_recipe:?}");
}

#[sqlx::test]
async fn images_stored_before_the_rebuild_survive_it() {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    MIGRATIONS.run_to(BYTES_FIRST, &pool).await.unwrap();

    let with_image = create_recipe(&pool, &draft("Pannkakor")).await.unwrap();
    let without_image = create_recipe(&pool, &draft("Ärtsoppa")).await.unwrap();
    let jpeg: Vec<u8> = (0..JPEG_SIZE)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    set_recipe_image(&pool, with_image, &jpeg, 1200, 900, "0123456789abcdef")
        .await
        .unwrap();

    recipe_db::migrate(&pool).await.unwrap();

    assert_eq!(
        get_recipe_image(&pool, with_image).await.unwrap(),
        Some(StoredImage {
            jpeg,
            width: 1200,
            height: 900,
            hash: "0123456789abcdef".to_owned(),
        })
    );
    assert_eq!(
        get_recipe(&pool, with_image).await.unwrap().unwrap().image,
        Some(ImageInfo {
            width: 1200,
            height: 900,
            hash: "0123456789abcdef".to_owned(),
        })
    );
    assert_eq!(get_recipe_image(&pool, without_image).await.unwrap(), None);
}

/// A file database with [`IMAGES`] recipes with images, every other one
/// archived, migrated up to `target` (all migrations if `None`). Returns the
/// path and the id of an active recipe.
async fn database(name: &str, target: Option<i64>) -> (PathBuf, RecipeId) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("recipe-db-layout-{name}.db"));
    for suffix in ["", "-wal", "-shm"] {
        let file = PathBuf::from(format!("{}{suffix}", path.display()));
        if file.exists() {
            std::fs::remove_file(file).unwrap();
        }
    }

    let pool = recipe_db::connect(&path).await.unwrap();
    match target {
        Some(target) => MIGRATIONS.run_to(target, &pool).await.unwrap(),
        None => recipe_db::migrate(&pool).await.unwrap(),
    }
    let jpeg = vec![0xab; JPEG_SIZE];
    let mut active = None;
    for n in 0..IMAGES {
        let id = create_recipe(&pool, &draft(&format!("Recept {n}")))
            .await
            .unwrap();
        set_recipe_image(&pool, id, &jpeg, 1200, 900, &format!("{n:016x}"))
            .await
            .unwrap();
        if n % 2 == 0 {
            active.get_or_insert(id);
        } else {
            archive_recipe(&pool, id).await.unwrap();
        }
    }
    pool.close().await;
    (path, active.unwrap())
}

/// A read whose pages are counted.
#[derive(Debug, Clone, Copy)]
enum Read {
    List,
    Archived,
    Recipe(RecipeId),
}

/// Runs `read` on a new connection, so its page cache starts empty, and
/// returns the pages it read from the file (SQLite's cache misses).
async fn pages_read(path: &Path, read: Read) -> i32 {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::new().filename(path))
        .await
        .unwrap();

    cache_misses(&pool, true).await;
    match read {
        Read::List => assert_eq!(list_recipes(&pool).await.unwrap().len(), IMAGES / 2),
        Read::Archived => {
            assert_eq!(
                list_archived_recipes(&pool).await.unwrap().len(),
                IMAGES / 2
            );
        }
        Read::Recipe(id) => assert!(
            get_recipe(&pool, id)
                .await
                .unwrap()
                .unwrap()
                .image
                .is_some()
        ),
    }
    let pages = cache_misses(&pool, false).await;
    pool.close().await;
    pages
}

/// The pool's one connection's cache misses so far; `reset` sets them to 0
/// after reading them.
async fn cache_misses(pool: &SqlitePool, reset: bool) -> i32 {
    let mut conn = pool.acquire().await.unwrap();
    let mut handle = conn.lock_handle().await.unwrap();
    let (mut current, mut highwater) = (0, 0);
    // SAFETY: the handle is an open connection, locked so that nothing else
    // uses it during the call, and the out-pointers are valid locals.
    let rc = unsafe {
        sqlite3_db_status(
            handle.as_raw_handle().as_ptr(),
            SQLITE_DBSTATUS_CACHE_MISS,
            &raw mut current,
            &raw mut highwater,
            i32::from(reset),
        )
    };
    assert_eq!(rc, SQLITE_OK);
    current
}

// Each image's bytes fill about 50 pages. With `jpeg` last, a list or a
// recipe page reads only a few pages per image; before 0007 it read them
// all. The old layout is measured too, so the test fails if the counter
// stops counting.
#[sqlx::test]
async fn image_info_is_read_without_the_bytes() {
    let (bytes_first, bytes_first_id) = database("bytes-first", Some(BYTES_FIRST)).await;
    let (bytes_last, bytes_last_id) = database("bytes-last", None).await;

    // (read, most pages with `jpeg` last)
    let reads = [
        (Read::List, IMAGES / 2 * 5),
        (Read::Archived, IMAGES / 2 * 5),
        (Read::Recipe(bytes_last_id), 20),
    ];
    for (read, limit) in reads {
        let limit = i32::try_from(limit).unwrap();
        let pages = pages_read(&bytes_last, read).await;
        let old_read = match read {
            Read::Recipe(_) => Read::Recipe(bytes_first_id),
            other => other,
        };
        let old_pages = pages_read(&bytes_first, old_read).await;
        eprintln!("{read:?}: {pages} pages, {old_pages} before 0007");
        assert!(pages <= limit, "{read:?}: {pages} pages, limit {limit}");
        assert!(
            old_pages > limit,
            "{read:?}: {old_pages} pages before 0007, limit {limit}"
        );
    }
}
