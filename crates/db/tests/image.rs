//! Tests of the recipe image functions. Rows are changed and read back with
//! the unchecked query functions: `just prepare` doesn't cover test code.

use recipe_db::{
    Error, ImageInfo, InvalidRecipe, SqlitePool, StoredImage, archive_recipe, create_recipe,
    get_recipe, get_recipe_image, remove_recipe_image, set_recipe_image, update_recipe,
};
use recipe_domain::recipe::{RecipeDraft, RecipeId, RecipeName, Servings, Times};

/// A fixed old instant. Tests set `updated_at` to it with a raw `UPDATE`,
/// then check whether a call changed it.
const OLD: &str = "2020-01-01T00:00:00Z";

const HASH_A: &str = "0123456789abcdef";
const HASH_B: &str = "fedcba9876543210";

async fn pool() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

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

async fn recipe(pool: &SqlitePool, name: &str) -> RecipeId {
    create_recipe(pool, &draft(name)).await.unwrap()
}

async fn image(pool: &SqlitePool, id: RecipeId) -> Option<StoredImage> {
    get_recipe_image(pool, id).await.unwrap()
}

async fn info(pool: &SqlitePool, id: RecipeId) -> Option<ImageInfo> {
    get_recipe(pool, id).await.unwrap().unwrap().image
}

async fn count_images(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM recipe_image")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn make_old(pool: &SqlitePool, id: RecipeId) {
    sqlx::query("UPDATE recipe SET updated_at = ? WHERE id = ?")
        .bind(OLD)
        .bind(id.get())
        .execute(pool)
        .await
        .unwrap();
}

async fn updated_at(pool: &SqlitePool, id: RecipeId) -> String {
    sqlx::query_scalar("SELECT updated_at FROM recipe WHERE id = ?")
        .bind(id.get())
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test]
async fn set_then_get_returns_the_bytes_size_and_hash() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;

    set_recipe_image(&pool, id, b"jpeg a", 1200, 800, HASH_A)
        .await
        .unwrap();

    assert_eq!(
        image(&pool, id).await,
        Some(StoredImage {
            jpeg: b"jpeg a".to_vec(),
            width: 1200,
            height: 800,
            hash: HASH_A.to_owned(),
        })
    );
}

#[sqlx::test]
async fn set_again_replaces_the_image() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;

    set_recipe_image(&pool, id, b"jpeg a", 1200, 800, HASH_A)
        .await
        .unwrap();
    set_recipe_image(&pool, id, b"jpeg b", 400, 1200, HASH_B)
        .await
        .unwrap();

    assert_eq!(
        image(&pool, id).await,
        Some(StoredImage {
            jpeg: b"jpeg b".to_vec(),
            width: 400,
            height: 1200,
            hash: HASH_B.to_owned(),
        })
    );
    assert_eq!(count_images(&pool).await, 1);
}

#[sqlx::test]
async fn images_belong_to_their_own_recipe() {
    let pool = pool().await;
    let first = recipe(&pool, "Pannkakor").await;
    let second = recipe(&pool, "Våfflor").await;

    set_recipe_image(&pool, first, b"jpeg a", 1200, 800, HASH_A)
        .await
        .unwrap();

    assert_eq!(image(&pool, second).await, None);
    assert_eq!(info(&pool, second).await, None);
}

#[sqlx::test]
async fn remove_deletes_the_row() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;
    set_recipe_image(&pool, id, b"jpeg a", 1200, 800, HASH_A)
        .await
        .unwrap();

    remove_recipe_image(&pool, id).await.unwrap();

    assert_eq!(image(&pool, id).await, None);
    assert_eq!(info(&pool, id).await, None);
    assert_eq!(count_images(&pool).await, 0);
}

#[sqlx::test]
async fn remove_without_an_image_does_nothing() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;

    remove_recipe_image(&pool, id).await.unwrap();
    remove_recipe_image(&pool, RecipeId::new(id.get() + 1))
        .await
        .unwrap();

    assert_eq!(image(&pool, id).await, None);
}

#[sqlx::test]
async fn set_on_an_unknown_recipe_is_not_found() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;
    let missing = RecipeId::new(id.get() + 1);

    let err = set_recipe_image(&pool, missing, b"jpeg a", 1200, 800, HASH_A)
        .await
        .unwrap_err();

    assert!(matches!(err, Error::RecipeNotFound(found) if found == missing));
    assert_eq!(count_images(&pool).await, 0);
}

#[sqlx::test]
async fn get_on_an_unknown_recipe_is_none() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;

    assert_eq!(image(&pool, RecipeId::new(id.get() + 1)).await, None);
}

#[sqlx::test]
async fn get_recipe_reports_the_hash_and_size() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;
    assert_eq!(info(&pool, id).await, None);

    set_recipe_image(&pool, id, b"jpeg a", 1200, 800, HASH_A)
        .await
        .unwrap();

    assert_eq!(
        info(&pool, id).await,
        Some(ImageInfo {
            width: 1200,
            height: 800,
            hash: HASH_A.to_owned(),
        })
    );
}

#[sqlx::test]
async fn update_recipe_leaves_the_image_alone() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;
    set_recipe_image(&pool, id, b"jpeg a", 1200, 800, HASH_A)
        .await
        .unwrap();

    update_recipe(&pool, id, &draft("Tunnpannkakor"))
        .await
        .unwrap();

    assert_eq!(
        image(&pool, id).await.map(|image| (image.jpeg, image.hash)),
        Some((b"jpeg a".to_vec(), HASH_A.to_owned()))
    );
}

#[sqlx::test]
async fn set_and_remove_leave_updated_at_alone() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;
    make_old(&pool, id).await;

    set_recipe_image(&pool, id, b"jpeg a", 1200, 800, HASH_A)
        .await
        .unwrap();
    assert_eq!(updated_at(&pool, id).await, OLD);

    remove_recipe_image(&pool, id).await.unwrap();
    assert_eq!(updated_at(&pool, id).await, OLD);
}

#[sqlx::test]
async fn archived_recipe_can_have_its_image_set() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;
    archive_recipe(&pool, id).await.unwrap();

    set_recipe_image(&pool, id, b"jpeg a", 1200, 800, HASH_A)
        .await
        .unwrap();

    assert_eq!(
        info(&pool, id).await.map(|info| info.hash),
        Some(HASH_A.to_owned())
    );
}

#[sqlx::test]
async fn out_of_range_size_is_an_error_in_get() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;
    sqlx::query(
        "INSERT INTO recipe_image (recipe_id, jpeg, width, height, hash)
         VALUES (?, x'00', 4294967296, 800, ?)",
    )
    .bind(id.get())
    .bind(HASH_A)
    .execute(&pool)
    .await
    .unwrap();

    let is_out_of_range = |err: &Error| {
        matches!(
            err,
            Error::InvalidRecipe {
                id: found,
                reason: InvalidRecipe::OutOfRange { field: "width", value: 4_294_967_296 },
            } if *found == id
        )
    };
    let err = get_recipe_image(&pool, id).await.unwrap_err();
    assert!(is_out_of_range(&err), "get_recipe_image: {err:?}");
    let err = get_recipe(&pool, id).await.unwrap_err();
    assert!(is_out_of_range(&err), "get_recipe: {err:?}");
}

#[sqlx::test]
async fn zero_size_is_rejected() {
    let pool = pool().await;
    let id = recipe(&pool, "Pannkakor").await;

    for (width, height) in [(0, 800), (1200, 0)] {
        let err = set_recipe_image(&pool, id, b"jpeg a", width, height, HASH_A)
            .await
            .unwrap_err();
        assert!(
            matches!(err, Error::Query(_)),
            "{width} × {height}: {err:?}"
        );
    }
    assert_eq!(count_images(&pool).await, 0);
}
