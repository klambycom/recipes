//! Storing a recipe's image: set, read and remove (ADR 0012).
//!
//! The image is a processed JPEG in its own table, at most one per recipe.
//! This crate takes plain bytes, a size and a hash; processing the upload
//! and computing the hash are up to the caller. Setting or removing an image
//! doesn't change the recipe's `updated_at`.

use recipe_domain::recipe::RecipeId;
use sqlx::{SqliteConnection, SqlitePool};

use crate::Error;
use crate::recipe::InvalidRecipe;

/// A recipe's image without its bytes, as [`crate::get_recipe`] and the
/// recipe lists read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageInfo {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The hash of the JPEG bytes, as the caller stored it.
    pub hash: String,
}

/// A recipe's image with its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredImage {
    /// The JPEG bytes.
    pub jpeg: Vec<u8>,
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The hash of the JPEG bytes, as the caller stored it.
    pub hash: String,
}

/// Sets a recipe's image, replacing the one it has. An archived recipe can
/// have its image set.
///
/// It is one statement, so with two calls at once the last one wins, and the
/// bytes, size and hash always belong together.
///
/// # Errors
///
/// Returns [`Error::RecipeNotFound`] if no recipe has the id, and
/// [`Error::Query`] if the query fails, for example because the width or
/// height is 0. Nothing is written in either case.
pub async fn set_recipe_image(
    pool: &SqlitePool,
    id: RecipeId,
    jpeg: &[u8],
    width: u32,
    height: u32,
    hash: &str,
) -> Result<(), Error> {
    let recipe_id = id.get();
    let width = i64::from(width);
    let height = i64::from(height);
    // A plain upsert would fail on the foreign key for an unknown recipe;
    // `WHERE EXISTS` inserts nothing instead, so no row comes back.
    let set = sqlx::query_scalar!(
        "INSERT INTO recipe_image (recipe_id, jpeg, width, height, hash)
         SELECT ?1, ?2, ?3, ?4, ?5
         WHERE EXISTS (SELECT 1 FROM recipe WHERE id = ?1)
         ON CONFLICT (recipe_id) DO UPDATE
         SET jpeg = excluded.jpeg, width = excluded.width,
             height = excluded.height, hash = excluded.hash
         RETURNING recipe_id",
        recipe_id,
        jpeg,
        width,
        height,
        hash,
    )
    .fetch_optional(pool)
    .await?;
    match set {
        Some(_) => Ok(()),
        None => Err(Error::RecipeNotFound(id)),
    }
}

/// Reads a recipe's image with its bytes. Returns `None` if the recipe has
/// no image or no recipe has the id.
///
/// # Errors
///
/// Returns [`Error::InvalidRecipe`] if the stored size is out of range, and
/// [`Error::Query`] if the query fails.
pub async fn get_recipe_image(
    pool: &SqlitePool,
    id: RecipeId,
) -> Result<Option<StoredImage>, Error> {
    let recipe_id = id.get();
    let Some(row) = sqlx::query!(
        "SELECT jpeg, width, height, hash FROM recipe_image WHERE recipe_id = ?",
        recipe_id
    )
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };

    let invalid = |reason: InvalidRecipe| Error::InvalidRecipe { id, reason };
    Ok(Some(StoredImage {
        jpeg: row.jpeg,
        width: size("width", row.width).map_err(invalid)?,
        height: size("height", row.height).map_err(invalid)?,
        hash: row.hash,
    }))
}

/// Removes a recipe's image. Removing it from a recipe without an image, or
/// from an unknown recipe, does nothing.
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails.
pub async fn remove_recipe_image(pool: &SqlitePool, id: RecipeId) -> Result<(), Error> {
    let recipe_id = id.get();
    sqlx::query!("DELETE FROM recipe_image WHERE recipe_id = ?", recipe_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Reads a recipe's image size and hash, without the bytes.
pub(crate) async fn read_image_info(
    conn: &mut SqliteConnection,
    id: RecipeId,
) -> Result<Option<ImageInfo>, Error> {
    let recipe_id = id.get();
    let Some(row) = sqlx::query!(
        "SELECT width, height, hash FROM recipe_image WHERE recipe_id = ?",
        recipe_id
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };

    let invalid = |reason: InvalidRecipe| Error::InvalidRecipe { id, reason };
    Ok(Some(ImageInfo {
        width: size("width", row.width).map_err(invalid)?,
        height: size("height", row.height).map_err(invalid)?,
        hash: row.hash,
    }))
}

pub(crate) fn size(field: &'static str, value: i64) -> Result<u32, InvalidRecipe> {
    u32::try_from(value).map_err(|_| InvalidRecipe::OutOfRange { field, value })
}
