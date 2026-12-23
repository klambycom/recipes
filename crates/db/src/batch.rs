//! Storing batches, one per cook of a recipe: cook, list and delete.
//!
//! A batch keeps its own copy of the nutrition totals and counts, so later
//! changes to the recipe or its foods never change it. The name and lines
//! are read from the recipe. `cooked_on` is a calendar date and `created_at`
//! a UTC instant, both stored as text (ADR 0004).

use jiff::Timestamp;
use jiff::civil::Date;
use recipe_domain::recipe::{
    BatchId, NutrientTotals, RecipeId, RecipeNutrition, Servings, nutrition, scale,
};
use sqlx::SqlitePool;

use crate::Error;
use crate::recipe::{read_ingredients, read_recipe_row, read_steps};

/// One cook of a recipe.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    /// The batch's internal id.
    pub id: BatchId,
    /// The recipe that was cooked.
    pub recipe_id: RecipeId,
    /// The day it was cooked.
    pub cooked_on: Date,
    /// How many servings of the recipe were cooked.
    pub made_servings: Servings,
    /// How many portions the batch is split into.
    pub portions: Servings,
    /// The batch's nutrition when it was cooked: `total` for the whole batch
    /// and `per_serving` for one portion.
    pub nutrition: RecipeNutrition,
    /// How many ingredients the recipe had when it was cooked.
    pub ingredients: usize,
    /// When the batch was stored.
    pub created_at: Timestamp,
}

/// Why a stored batch can't be read.
#[derive(Debug, thiserror::Error)]
pub enum InvalidBatch {
    #[error("invalid {field}: {value} is out of range")]
    OutOfRange { field: &'static str, value: i64 },

    #[error("invalid {field}: {value:?} is not a date")]
    Date {
        field: &'static str,
        value: String,
        #[source]
        source: jiff::Error,
    },

    #[error("invalid {field}: {value:?} is not a timestamp")]
    Timestamp {
        field: &'static str,
        value: String,
        #[source]
        source: jiff::Error,
    },
}

/// Cooks `made` servings of a recipe, archived or not, split into
/// `portions`, and returns the new batch's id. The nutrition totals are
/// those of the recipe scaled to `made`, from its foods' current values.
///
/// # Errors
///
/// Returns [`Error::RecipeNotFound`] if no recipe has the id,
/// [`Error::InvalidRecipe`] or [`Error::InvalidFood`] if the stored recipe
/// can't be read, and [`Error::Query`] if a query fails. Nothing is written
/// in any of these cases. An archived recipe is not an error: it is cooked
/// like any other.
pub async fn cook_recipe(
    pool: &SqlitePool,
    recipe_id: RecipeId,
    made: Servings,
    portions: Servings,
    cooked_on: Date,
) -> Result<BatchId, Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let Some(row) = read_recipe_row(&mut tx, recipe_id).await? else {
        return Err(Error::RecipeNotFound(recipe_id));
    };
    let ingredients = read_ingredients(&mut tx, recipe_id).await?;
    let steps = read_steps(&mut tx, recipe_id).await?;
    let recipe = row.into_recipe(ingredients, steps);
    let totals = nutrition(&scale(&recipe, made));

    let stored_recipe_id = recipe_id.get();
    let cooked_on = cooked_on.to_string();
    let made_servings = i64::from(made.get());
    let stored_portions = i64::from(portions.get());
    let ingredients = count(recipe.ingredients.len());
    let unmatched = count(totals.unmatched);
    let now = Timestamp::now().to_string();
    let id = sqlx::query_scalar!(
        r#"INSERT INTO batch (recipe_id, cooked_on, made_servings, portions,
                            kcal, protein_g, carbs_g, fat_g,
                            ingredients, unmatched, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         RETURNING id AS "id!""#,
        stored_recipe_id,
        cooked_on,
        made_servings,
        stored_portions,
        totals.total.kcal,
        totals.total.protein_g,
        totals.total.carbs_g,
        totals.total.fat_g,
        ingredients,
        unmatched,
        now,
    )
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(BatchId::new(id))
}

/// Lists a recipe's batches, newest first: by `cooked_on`, then by id, both
/// descending. An unknown recipe gives an empty list.
///
/// # Errors
///
/// Returns [`Error::InvalidBatch`] if a stored batch is invalid, and
/// [`Error::Query`] if the query fails.
pub async fn list_batches(pool: &SqlitePool, recipe_id: RecipeId) -> Result<Vec<Batch>, Error> {
    let stored_recipe_id = recipe_id.get();
    let rows = sqlx::query_as!(
        BatchRow,
        "SELECT id, cooked_on, made_servings, portions,
                kcal, protein_g, carbs_g, fat_g,
                ingredients, unmatched, created_at
         FROM batch WHERE recipe_id = ?
         ORDER BY cooked_on DESC, id DESC",
        stored_recipe_id
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| row.into_batch(recipe_id))
        .collect()
}

/// Deletes a batch and returns the recipe it was cooked from.
///
/// # Errors
///
/// Returns [`Error::BatchNotFound`] if no batch has the id, and
/// [`Error::Query`] if the query fails.
pub async fn delete_batch(pool: &SqlitePool, id: BatchId) -> Result<RecipeId, Error> {
    let batch_id = id.get();
    let recipe_id = sqlx::query_scalar!(
        "DELETE FROM batch WHERE id = ? RETURNING recipe_id",
        batch_id
    )
    .fetch_optional(pool)
    .await?;
    recipe_id.map(RecipeId::new).ok_or(Error::BatchNotFound(id))
}

/// A `batch` row as [`list_batches`] reads it.
struct BatchRow {
    id: i64,
    cooked_on: String,
    made_servings: i64,
    portions: i64,
    kcal: f64,
    protein_g: f64,
    carbs_g: f64,
    fat_g: f64,
    ingredients: i64,
    unmatched: i64,
    created_at: String,
}

impl BatchRow {
    /// Validates the row and rebuilds its nutrition: the stored totals,
    /// divided by the portions for one portion.
    fn into_batch(self, recipe_id: RecipeId) -> Result<Batch, Error> {
        let id = BatchId::new(self.id);
        let invalid = |reason: InvalidBatch| Error::InvalidBatch { id, reason };

        let cooked_on = match self.cooked_on.parse() {
            Ok(date) => date,
            Err(source) => {
                return Err(invalid(InvalidBatch::Date {
                    field: "cooked_on",
                    value: self.cooked_on,
                    source,
                }));
            }
        };
        let created_at = match self.created_at.parse() {
            Ok(timestamp) => timestamp,
            Err(source) => {
                return Err(invalid(InvalidBatch::Timestamp {
                    field: "created_at",
                    value: self.created_at,
                    source,
                }));
            }
        };
        let made_servings = servings("made_servings", self.made_servings).map_err(invalid)?;
        let portions = servings("portions", self.portions).map_err(invalid)?;
        let ingredients = usize::try_from(self.ingredients).map_err(|_| {
            invalid(InvalidBatch::OutOfRange {
                field: "ingredients",
                value: self.ingredients,
            })
        })?;
        let unmatched = usize::try_from(self.unmatched)
            .ok()
            .filter(|unmatched| *unmatched <= ingredients)
            .ok_or_else(|| {
                invalid(InvalidBatch::OutOfRange {
                    field: "unmatched",
                    value: self.unmatched,
                })
            })?;

        let total = NutrientTotals {
            kcal: self.kcal,
            protein_g: self.protein_g,
            carbs_g: self.carbs_g,
            fat_g: self.fat_g,
        };
        let divisor = f64::from(portions.get());
        let per_serving = NutrientTotals {
            kcal: total.kcal / divisor,
            protein_g: total.protein_g / divisor,
            carbs_g: total.carbs_g / divisor,
            fat_g: total.fat_g / divisor,
        };

        Ok(Batch {
            id,
            recipe_id,
            cooked_on,
            made_servings,
            portions,
            nutrition: RecipeNutrition {
                total,
                per_serving,
                unmatched,
            },
            ingredients,
            created_at,
        })
    }
}

fn servings(field: &'static str, value: i64) -> Result<Servings, InvalidBatch> {
    u32::try_from(value)
        .ok()
        .and_then(|servings| Servings::new(servings).ok())
        .ok_or(InvalidBatch::OutOfRange { field, value })
}

/// A count as SQLite stores it. A recipe never has more than `i64::MAX`
/// ingredients.
fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
