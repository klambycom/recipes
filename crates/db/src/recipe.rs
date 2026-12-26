//! Storing recipes: create, read, list, update, match an ingredient to a
//! food, archive and restore.
//!
//! Recipes are archived, never deleted (ADR 0010). The timestamps are UTC
//! instants stored as text (ADR 0004).

use std::collections::{BTreeSet, HashMap};

use jiff::Timestamp;
use recipe_domain::food::{FoodId, Nutrients};
use recipe_domain::recipe::{
    Description, Grams, Ingredient, Recipe, RecipeDraft, RecipeError, RecipeId, RecipeName,
    RecipeSummary, Servings, SourceUrl, Step, Times, nutrition_of,
};
use sqlx::{SqliteConnection, SqlitePool};

use crate::Error;
use crate::food::FoodRow;
use crate::image::{ImageInfo, read_image_info, size};

/// A recipe with the times it was created, last updated and archived.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredRecipe {
    /// The recipe, with its matched foods resolved.
    pub recipe: Recipe,
    /// When the recipe was created.
    pub created_at: Timestamp,
    /// When the recipe's content was last replaced. Archiving and restoring
    /// don't change it.
    pub updated_at: Timestamp,
    /// When the recipe was archived, if it is archived.
    pub archived_at: Option<Timestamp>,
    /// The size and hash of the recipe's image, if it has one.
    pub image: Option<ImageInfo>,
}

/// Why a stored recipe, ingredient or step can't be read.
#[derive(Debug, thiserror::Error)]
pub enum InvalidRecipe {
    #[error(transparent)]
    Value(#[from] RecipeError),

    #[error("invalid {field}: {value} is out of range")]
    OutOfRange { field: &'static str, value: i64 },

    #[error("invalid {field}: {value:?} is not a timestamp")]
    Timestamp {
        field: &'static str,
        value: String,
        #[source]
        source: jiff::Error,
    },

    #[error("ingredient {position} has only one of food_id and grams")]
    PartialFoodMatch { position: i64 },

    #[error("ingredient {position} points at missing food {food_id}")]
    MissingFood { position: i64, food_id: i64 },
}

/// Stores a new recipe and returns its id.
///
/// # Errors
///
/// Returns [`Error::UnknownFood`] if an ingredient points at a food that
/// doesn't exist, and [`Error::Query`] if a query fails. Nothing is written
/// in either case.
pub async fn create_recipe(pool: &SqlitePool, draft: &RecipeDraft) -> Result<RecipeId, Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    check_foods(&mut tx, draft).await?;

    let now = Timestamp::now().to_string();
    let name = draft.name.as_str();
    let description = draft.description.as_ref().map(Description::as_str);
    let servings = i64::from(draft.servings.get());
    let source_url = draft.source_url.as_ref().map(SourceUrl::as_str);
    let prep = draft.times.prep_minutes().map(i64::from);
    let cook = draft.times.cook_minutes().map(i64::from);
    let total = draft.times.total_minutes().map(i64::from);
    let id = sqlx::query_scalar!(
        "INSERT INTO recipe (name, description, servings, source_url,
                             prep_minutes, cook_minutes, total_minutes,
                             created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         RETURNING id",
        name,
        description,
        servings,
        source_url,
        prep,
        cook,
        total,
        now,
        now,
    )
    .fetch_one(&mut *tx)
    .await?;
    let id = RecipeId::new(id);

    insert_children(&mut tx, id, draft).await?;
    tx.commit().await?;
    Ok(id)
}

/// Reads a recipe, archived or not. Each matched ingredient comes with its
/// food's latest values, even if the food is removed. The image comes
/// without its bytes. Returns `None` if no recipe has the id.
///
/// # Errors
///
/// Returns [`Error::InvalidRecipe`] if the stored recipe, one of its
/// ingredients or steps, its image size, or a timestamp is invalid, [`Error::InvalidFood`]
/// if a matched food is invalid, and [`Error::Query`] if a query fails.
pub async fn get_recipe(pool: &SqlitePool, id: RecipeId) -> Result<Option<StoredRecipe>, Error> {
    // One read transaction, so the recipe and its rows are from the same
    // moment.
    let mut tx = pool.begin().await?;
    let Some(row) = read_recipe_row(&mut tx, id).await? else {
        return Ok(None);
    };
    let ingredients = read_ingredients(&mut tx, id).await?;
    let steps = read_steps(&mut tx, id).await?;
    let image = read_image_info(&mut tx, id).await?;
    tx.commit().await?;

    let (created_at, updated_at, archived_at) = (row.created_at, row.updated_at, row.archived_at);
    Ok(Some(StoredRecipe {
        recipe: row.into_recipe(ingredients, steps),
        created_at,
        updated_at,
        archived_at,
        image,
    }))
}

/// A validated `recipe` row: everything of a recipe except its ingredients,
/// steps and image.
pub(crate) struct RecipeRow {
    id: RecipeId,
    name: RecipeName,
    description: Option<Description>,
    servings: Servings,
    source_url: Option<SourceUrl>,
    times: Times,
    created_at: Timestamp,
    updated_at: Timestamp,
    archived_at: Option<Timestamp>,
}

impl RecipeRow {
    /// The recipe with these ingredients and steps.
    pub(crate) fn into_recipe(self, ingredients: Vec<Ingredient>, steps: Vec<Step>) -> Recipe {
        Recipe {
            id: self.id,
            name: self.name,
            description: self.description,
            servings: self.servings,
            source_url: self.source_url,
            times: self.times,
            ingredients,
            steps,
        }
    }
}

/// Reads and validates a `recipe` row, archived or not, on the caller's
/// connection. Returns `None` if no recipe has the id.
///
/// # Errors
///
/// Returns [`Error::InvalidRecipe`] if a stored field or timestamp is
/// invalid, and [`Error::Query`] if the query fails.
pub(crate) async fn read_recipe_row(
    conn: &mut SqliteConnection,
    id: RecipeId,
) -> Result<Option<RecipeRow>, Error> {
    let recipe_id = id.get();
    let Some(row) = sqlx::query!(
        "SELECT name, description, servings, source_url,
                prep_minutes, cook_minutes, total_minutes,
                created_at, updated_at, archived_at
         FROM recipe WHERE id = ?",
        recipe_id
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };

    let invalid = |reason: InvalidRecipe| Error::InvalidRecipe { id, reason };
    let value = |err: RecipeError| invalid(err.into());

    Ok(Some(RecipeRow {
        id,
        name: RecipeName::new(&row.name).map_err(value)?,
        description: row.description.as_deref().and_then(Description::new),
        servings: servings(row.servings).map_err(invalid)?,
        source_url: row
            .source_url
            .as_deref()
            .map(SourceUrl::new)
            .transpose()
            .map_err(value)?,
        times: times(row.prep_minutes, row.cook_minutes, row.total_minutes).map_err(invalid)?,
        created_at: timestamp("created_at", row.created_at).map_err(invalid)?,
        updated_at: timestamp("updated_at", row.updated_at).map_err(invalid)?,
        archived_at: row
            .archived_at
            .map(|value| timestamp("archived_at", value))
            .transpose()
            .map_err(invalid)?,
    }))
}

/// A recipe in a list: its summary and its image without the bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedRecipe {
    /// The fields the list shows, with the nutrition from the foods'
    /// current values.
    pub summary: RecipeSummary,
    /// The size and hash of the recipe's image, if it has one.
    pub image: Option<ImageInfo>,
}

/// Lists the recipes that aren't archived, sorted by name without case
/// (Rust's lowercasing, so non-ASCII letters too), then by id. Each recipe
/// comes with its nutrition and its image without the bytes.
///
/// # Errors
///
/// Returns [`Error::InvalidRecipe`] if a listed recipe, one of its
/// ingredients' food matches or its image size is invalid,
/// [`Error::InvalidFood`] if a matched food's nutrients are invalid, and
/// [`Error::Query`] if a query fails.
pub async fn list_recipes(pool: &SqlitePool) -> Result<Vec<ListedRecipe>, Error> {
    list(pool, false).await
}

/// Lists the archived recipes, sorted and with the same data as
/// [`list_recipes`].
///
/// # Errors
///
/// As [`list_recipes`].
pub async fn list_archived_recipes(pool: &SqlitePool) -> Result<Vec<ListedRecipe>, Error> {
    list(pool, true).await
}

/// Lists the archived recipes or the ones that aren't, with two queries:
/// the recipes, then all their ingredient lines.
async fn list(pool: &SqlitePool, archived: bool) -> Result<Vec<ListedRecipe>, Error> {
    // One read transaction, so the recipes and their ingredients are from
    // the same moment.
    let mut tx = pool.begin().await?;

    let rows = sqlx::query_as!(
        ListRow,
        r#"SELECT r.id, r.name, r.description, r.servings,
                  r.prep_minutes, r.cook_minutes, r.total_minutes,
                  i.width AS "image_width?", i.height AS "image_height?",
                  i.hash AS "image_hash?"
           FROM recipe r LEFT JOIN recipe_image i ON i.recipe_id = r.id
           WHERE (r.archived_at IS NOT NULL) = ?"#,
        archived
    )
    .fetch_all(&mut *tx)
    .await?;

    let lines = sqlx::query_as!(
        ListLine,
        r#"SELECT i.recipe_id, i.position, i.food_id, i.grams,
                  f.kcal AS "kcal?", f.protein_g AS "protein_g?",
                  f.carbs_g AS "carbs_g?", f.fat_g AS "fat_g?"
           FROM recipe_ingredient i
           JOIN recipe r ON r.id = i.recipe_id
           LEFT JOIN food f ON f.id = i.food_id
           WHERE (r.archived_at IS NOT NULL) = ?
           ORDER BY i.recipe_id, i.position"#,
        archived
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut lines_by_recipe: HashMap<i64, Vec<ListLine>> = HashMap::new();
    for line in lines {
        lines_by_recipe
            .entry(line.recipe_id)
            .or_default()
            .push(line);
    }

    let mut listed = rows
        .into_iter()
        .map(|row| {
            let lines = lines_by_recipe.remove(&row.id).unwrap_or_default();
            listed_recipe(row, lines)
        })
        .collect::<Result<Vec<_>, Error>>()?;

    listed.sort_by_cached_key(|listed| {
        (
            listed.summary.name.as_str().to_lowercase(),
            listed.summary.id.get(),
        )
    });
    Ok(listed)
}

/// A `recipe` row with its image's size and hash, as [`list`] reads it.
struct ListRow {
    id: i64,
    name: String,
    description: Option<String>,
    servings: i64,
    prep_minutes: Option<i64>,
    cook_minutes: Option<i64>,
    total_minutes: Option<i64>,
    image_width: Option<i64>,
    image_height: Option<i64>,
    image_hash: Option<String>,
}

/// An ingredient line with its food's nutrients, as [`list`] reads it. The
/// food's source and names aren't read.
struct ListLine {
    recipe_id: i64,
    position: i64,
    food_id: Option<i64>,
    grams: Option<f64>,
    kcal: Option<f64>,
    protein_g: Option<f64>,
    carbs_g: Option<f64>,
    fat_g: Option<f64>,
}

/// Validates a listed recipe and computes its nutrition from its lines.
fn listed_recipe(row: ListRow, lines: Vec<ListLine>) -> Result<ListedRecipe, Error> {
    let id = RecipeId::new(row.id);
    let invalid = |reason: InvalidRecipe| Error::InvalidRecipe { id, reason };

    let name = RecipeName::new(&row.name).map_err(|err| invalid(err.into()))?;
    let description = row.description.as_deref().and_then(Description::new);
    let servings = servings(row.servings).map_err(invalid)?;
    let times = times(row.prep_minutes, row.cook_minutes, row.total_minutes).map_err(invalid)?;
    let image = match (row.image_width, row.image_height, row.image_hash) {
        (Some(width), Some(height), Some(hash)) => Some(ImageInfo {
            width: size("width", width).map_err(invalid)?,
            height: size("height", height).map_err(invalid)?,
            hash,
        }),
        _ => None,
    };

    let foods = lines
        .into_iter()
        .map(|line| {
            let position = line.position;
            match (line.food_id, line.grams) {
                (None, None) => Ok(None),
                (Some(food_id), Some(grams)) => {
                    let (Some(kcal), Some(protein_g), Some(carbs_g), Some(fat_g)) =
                        (line.kcal, line.protein_g, line.carbs_g, line.fat_g)
                    else {
                        return Err(invalid(InvalidRecipe::MissingFood { position, food_id }));
                    };
                    let nutrients =
                        Nutrients::new(kcal, protein_g, carbs_g, fat_g).map_err(|reason| {
                            Error::InvalidFood {
                                id: FoodId::new(food_id),
                                reason: reason.into(),
                            }
                        })?;
                    let grams = Grams::new(grams).map_err(|err| invalid(err.into()))?;
                    Ok(Some((nutrients, grams)))
                }
                _ => Err(invalid(InvalidRecipe::PartialFoodMatch { position })),
            }
        })
        .collect::<Result<Vec<_>, Error>>()?;

    let nutrition = nutrition_of(
        servings,
        foods
            .iter()
            .map(|food| food.as_ref().map(|(nutrients, grams)| (nutrients, *grams))),
    );

    Ok(ListedRecipe {
        summary: RecipeSummary {
            id,
            name,
            description,
            servings,
            times,
            nutrition,
            ingredients: foods.len(),
        },
        image,
    })
}

/// A recipe's id and name, for linking to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeRef {
    /// The recipe's internal id.
    pub id: RecipeId,
    /// The recipe's name.
    pub name: RecipeName,
}

/// Counts, for every food, the recipes that aren't archived and have at
/// least one ingredient matched to it. A recipe that uses a food on several
/// lines counts once. Foods in no such recipe are left out.
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails.
pub async fn count_recipes_by_food(pool: &SqlitePool) -> Result<HashMap<FoodId, u32>, Error> {
    let rows = sqlx::query!(
        r#"SELECT i.food_id AS "food_id!", COUNT(DISTINCT i.recipe_id) AS "recipes!: i64"
           FROM recipe_ingredient i JOIN recipe r ON r.id = i.recipe_id
           WHERE r.archived_at IS NULL AND i.food_id IS NOT NULL
           GROUP BY i.food_id"#
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| {
            let recipes = u32::try_from(row.recipes).unwrap_or(u32::MAX);
            (FoodId::new(row.food_id), recipes)
        })
        .collect())
}

/// Lists the recipes that aren't archived and have at least one ingredient
/// matched to `food`, each once, sorted by name without case, then by id, as
/// [`list_recipes`] sorts.
///
/// # Errors
///
/// Returns [`Error::InvalidRecipe`] if a recipe's name is invalid, and
/// [`Error::Query`] if the query fails.
pub async fn list_recipes_using_food(
    pool: &SqlitePool,
    food: FoodId,
) -> Result<Vec<RecipeRef>, Error> {
    let food_id = food.get();
    let rows = sqlx::query!(
        r#"SELECT r.id, r.name
           FROM recipe r
           WHERE r.archived_at IS NULL
             AND EXISTS (SELECT 1 FROM recipe_ingredient i
                         WHERE i.recipe_id = r.id AND i.food_id = ?)"#,
        food_id
    )
    .fetch_all(pool)
    .await?;

    let mut recipes = rows
        .into_iter()
        .map(|row| {
            let id = RecipeId::new(row.id);
            let name = RecipeName::new(&row.name).map_err(|err| Error::InvalidRecipe {
                id,
                reason: err.into(),
            })?;
            Ok(RecipeRef { id, name })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    recipes.sort_by_cached_key(|recipe| (recipe.name.as_str().to_lowercase(), recipe.id.get()));
    Ok(recipes)
}

/// A recipe with the same source URL as another, for warning about a
/// duplicate import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameSourceRecipe {
    /// The recipe's internal id.
    pub id: RecipeId,
    /// The recipe's name.
    pub name: String,
    /// Whether the recipe is archived.
    pub archived: bool,
}

/// Lists the recipes, archived or not, whose source URL has the same
/// [`SourceUrl::comparison_key`] as `url`, sorted by name without case, then
/// by id, as [`list_recipes`] sorts. A stored source URL that isn't a valid
/// [`SourceUrl`] is skipped.
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails.
pub async fn recipes_with_source_url(
    pool: &SqlitePool,
    url: &SourceUrl,
) -> Result<Vec<SameSourceRecipe>, Error> {
    let rows = sqlx::query!(
        r#"SELECT id, name, source_url AS "source_url!", archived_at
           FROM recipe
           WHERE source_url IS NOT NULL"#
    )
    .fetch_all(pool)
    .await?;

    let key = url.comparison_key();
    let mut recipes: Vec<SameSourceRecipe> = rows
        .into_iter()
        .filter(|row| {
            SourceUrl::new(&row.source_url).is_ok_and(|stored| stored.comparison_key() == key)
        })
        .map(|row| SameSourceRecipe {
            id: RecipeId::new(row.id),
            name: row.name,
            archived: row.archived_at.is_some(),
        })
        .collect();
    recipes.sort_by_cached_key(|recipe| (recipe.name.to_lowercase(), recipe.id.get()));
    Ok(recipes)
}

/// Replaces a recipe's fields and its whole ingredient and step lists, and
/// sets `updated_at`. An archived recipe can be updated and stays archived.
///
/// # Errors
///
/// Returns [`Error::RecipeNotFound`] if no recipe has the id,
/// [`Error::UnknownFood`] if an ingredient points at a food that doesn't
/// exist, and [`Error::Query`] if a query fails. Nothing is written in any
/// of these cases.
pub async fn update_recipe(
    pool: &SqlitePool,
    id: RecipeId,
    draft: &RecipeDraft,
) -> Result<(), Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let now = Timestamp::now().to_string();
    let recipe_id = id.get();
    let name = draft.name.as_str();
    let description = draft.description.as_ref().map(Description::as_str);
    let servings = i64::from(draft.servings.get());
    let source_url = draft.source_url.as_ref().map(SourceUrl::as_str);
    let prep = draft.times.prep_minutes().map(i64::from);
    let cook = draft.times.cook_minutes().map(i64::from);
    let total = draft.times.total_minutes().map(i64::from);
    let updated = sqlx::query!(
        "UPDATE recipe
         SET name = ?, description = ?, servings = ?, source_url = ?,
             prep_minutes = ?, cook_minutes = ?, total_minutes = ?,
             updated_at = ?
         WHERE id = ?",
        name,
        description,
        servings,
        source_url,
        prep,
        cook,
        total,
        now,
        recipe_id,
    )
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(Error::RecipeNotFound(id));
    }
    // After the update, so a missing recipe is reported first. An error
    // drops `tx`, which rolls the update back.
    check_foods(&mut tx, draft).await?;

    sqlx::query!(
        "DELETE FROM recipe_ingredient WHERE recipe_id = ?",
        recipe_id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!("DELETE FROM recipe_step WHERE recipe_id = ?", recipe_id)
        .execute(&mut *tx)
        .await?;
    insert_children(&mut tx, id, draft).await?;

    tx.commit().await?;
    Ok(())
}

/// Archives a recipe: it is left out of [`list_recipes`], but can still be
/// read and updated. Archiving an archived recipe keeps its first
/// `archived_at`. `updated_at` doesn't change.
///
/// # Errors
///
/// Returns [`Error::RecipeNotFound`] if no recipe has the id, and
/// [`Error::Query`] if the query fails.
pub async fn archive_recipe(pool: &SqlitePool, id: RecipeId) -> Result<(), Error> {
    let now = Timestamp::now().to_string();
    let recipe_id = id.get();
    let updated = sqlx::query!(
        "UPDATE recipe SET archived_at = COALESCE(archived_at, ?) WHERE id = ?",
        now,
        recipe_id
    )
    .execute(pool)
    .await?;
    found(updated.rows_affected(), id)
}

/// Restores an archived recipe. Restoring a recipe that isn't archived does
/// nothing. `updated_at` doesn't change.
///
/// # Errors
///
/// Returns [`Error::RecipeNotFound`] if no recipe has the id, and
/// [`Error::Query`] if the query fails.
pub async fn restore_recipe(pool: &SqlitePool, id: RecipeId) -> Result<(), Error> {
    let recipe_id = id.get();
    let updated = sqlx::query!(
        "UPDATE recipe SET archived_at = NULL WHERE id = ?",
        recipe_id
    )
    .execute(pool)
    .await?;
    found(updated.rows_affected(), id)
}

/// Sets or clears the food match of one ingredient, and sets the recipe's
/// `updated_at`. The ingredient's text, section and position don't change.
/// An archived recipe can be matched.
///
/// `expected_text` is the ingredient's text as the caller last read it. The
/// match is only written if the stored text at `position` is the same after
/// [`normalize_ingredient_text`] on both sides, so a stale page can't match
/// the wrong line.
///
/// # Errors
///
/// Returns [`Error::RecipeNotFound`] if no recipe has the id,
/// [`Error::IngredientChanged`] if the recipe has no ingredient at
/// `position` or its text differs, [`Error::UnknownFood`] if the food
/// doesn't exist, and [`Error::Query`] if a query fails. Nothing is written
/// in any of these cases.
pub async fn set_ingredient_food(
    pool: &SqlitePool,
    recipe: RecipeId,
    position: u32,
    expected_text: &str,
    food: Option<(FoodId, Grams)>,
) -> Result<(), Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let now = Timestamp::now().to_string();
    let recipe_id = recipe.get();
    let updated = sqlx::query!(
        "UPDATE recipe SET updated_at = ? WHERE id = ?",
        now,
        recipe_id
    )
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(Error::RecipeNotFound(recipe));
    }

    // An error from here on drops `tx`, which rolls the update back.
    let stored_position = i64::from(position);
    let text = sqlx::query_scalar!(
        "SELECT text FROM recipe_ingredient WHERE recipe_id = ? AND position = ?",
        recipe_id,
        stored_position
    )
    .fetch_optional(&mut *tx)
    .await?;
    let unchanged = text.is_some_and(|text| {
        normalize_ingredient_text(&text) == normalize_ingredient_text(expected_text)
    });
    if !unchanged {
        return Err(Error::IngredientChanged { recipe, position });
    }

    if let Some((food_id, _)) = food {
        check_food(&mut tx, food_id.get()).await?;
    }

    let food_id = food.map(|(food_id, _)| food_id.get());
    let grams = food.map(|(_, grams)| grams.get());
    sqlx::query!(
        "UPDATE recipe_ingredient SET food_id = ?, grams = ?
         WHERE recipe_id = ? AND position = ?",
        food_id,
        grams,
        recipe_id,
        stored_position,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

/// Normalizes an ingredient's text for comparison: trims it, and turns
/// `\r\n` and `\r` into `\n`. Stored texts can have surrounding spaces or
/// `\r\n` (import can write them), while a text that went through an HTML
/// form has `\n` and is often trimmed.
#[must_use]
pub fn normalize_ingredient_text(text: &str) -> String {
    text.trim().replace("\r\n", "\n").replace('\r', "\n")
}

/// SQLite counts every row the `WHERE` matches, changed or not, so 0 means
/// that no recipe has the id.
fn found(rows_affected: u64, id: RecipeId) -> Result<(), Error> {
    if rows_affected == 0 {
        Err(Error::RecipeNotFound(id))
    } else {
        Ok(())
    }
}

/// Returns [`Error::UnknownFood`] for the first ingredient food that doesn't
/// exist. Removed foods exist.
async fn check_foods(conn: &mut SqliteConnection, draft: &RecipeDraft) -> Result<(), Error> {
    let food_ids: BTreeSet<i64> = draft
        .ingredients
        .iter()
        .filter_map(|ingredient| ingredient.food().map(|(food_id, _)| food_id.get()))
        .collect();
    for food_id in food_ids {
        check_food(conn, food_id).await?;
    }
    Ok(())
}

/// Returns [`Error::UnknownFood`] if the food doesn't exist. Removed foods
/// exist.
pub(crate) async fn check_food(conn: &mut SqliteConnection, food_id: i64) -> Result<(), Error> {
    let exists = sqlx::query_scalar!(r#"SELECT 1 AS "one!" FROM food WHERE id = ?"#, food_id)
        .fetch_optional(&mut *conn)
        .await?;
    if exists.is_none() {
        return Err(Error::UnknownFood(FoodId::new(food_id)));
    }
    Ok(())
}

/// Inserts the draft's ingredients and steps, with positions from 0.
async fn insert_children(
    conn: &mut SqliteConnection,
    id: RecipeId,
    draft: &RecipeDraft,
) -> Result<(), Error> {
    let recipe_id = id.get();
    for (position, ingredient) in (0_i64..).zip(&draft.ingredients) {
        let section = ingredient.section();
        let text = ingredient.text();
        let food_id = ingredient.food().map(|(food_id, _)| food_id.get());
        let grams = ingredient.food().map(|(_, grams)| grams.get());
        sqlx::query!(
            "INSERT INTO recipe_ingredient (recipe_id, position, section, text, food_id, grams)
             VALUES (?, ?, ?, ?, ?, ?)",
            recipe_id,
            position,
            section,
            text,
            food_id,
            grams,
        )
        .execute(&mut *conn)
        .await?;
    }
    for (position, step) in (0_i64..).zip(&draft.steps) {
        let section = step.section();
        let text = step.text();
        sqlx::query!(
            "INSERT INTO recipe_step (recipe_id, position, section, text)
             VALUES (?, ?, ?, ?)",
            recipe_id,
            position,
            section,
            text,
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Reads a recipe's ingredients in order, with their foods, removed or not.
pub(crate) async fn read_ingredients(
    conn: &mut SqliteConnection,
    id: RecipeId,
) -> Result<Vec<Ingredient>, Error> {
    let recipe_id = id.get();
    let rows = sqlx::query!(
        r#"SELECT i.position, i.section, i.text, i.food_id, i.grams,
                  f.source AS "food_source?", f.name AS "food_name?", f.name_en AS "food_name_en?",
                  f.kcal AS "food_kcal?", f.protein_g AS "food_protein_g?",
                  f.carbs_g AS "food_carbs_g?", f.fat_g AS "food_fat_g?"
           FROM recipe_ingredient i LEFT JOIN food f ON f.id = i.food_id
           WHERE i.recipe_id = ?
           ORDER BY i.position"#,
        recipe_id
    )
    .fetch_all(&mut *conn)
    .await?;

    let invalid = |reason: InvalidRecipe| Error::InvalidRecipe { id, reason };
    rows.into_iter()
        .map(|row| {
            let position = row.position;
            let food = match (row.food_id, row.grams) {
                (None, None) => None,
                (Some(food_id), Some(grams)) => {
                    let (
                        Some(source),
                        Some(name),
                        Some(kcal),
                        Some(protein_g),
                        Some(carbs_g),
                        Some(fat_g),
                    ) = (
                        row.food_source,
                        row.food_name,
                        row.food_kcal,
                        row.food_protein_g,
                        row.food_carbs_g,
                        row.food_fat_g,
                    )
                    else {
                        return Err(invalid(InvalidRecipe::MissingFood { position, food_id }));
                    };
                    let food = FoodRow {
                        id: food_id,
                        source,
                        name,
                        name_en: row.food_name_en,
                        kcal,
                        protein_g,
                        carbs_g,
                        fat_g,
                    }
                    .into_food()?;
                    let grams = Grams::new(grams).map_err(|err| invalid(err.into()))?;
                    Some((food, grams))
                }
                _ => return Err(invalid(InvalidRecipe::PartialFoodMatch { position })),
            };
            Ingredient::new(row.section.as_deref(), &row.text, food)
                .map_err(|err| invalid(err.into()))
        })
        .collect()
}

/// Reads a recipe's steps in order.
pub(crate) async fn read_steps(
    conn: &mut SqliteConnection,
    id: RecipeId,
) -> Result<Vec<Step>, Error> {
    let recipe_id = id.get();
    let rows = sqlx::query!(
        "SELECT section, text FROM recipe_step WHERE recipe_id = ? ORDER BY position",
        recipe_id
    )
    .fetch_all(&mut *conn)
    .await?;

    rows.into_iter()
        .map(|row| {
            Step::new(row.section.as_deref(), &row.text).map_err(|err| Error::InvalidRecipe {
                id,
                reason: err.into(),
            })
        })
        .collect()
}

fn servings(servings: i64) -> Result<Servings, InvalidRecipe> {
    let value = u32::try_from(servings).map_err(|_| InvalidRecipe::OutOfRange {
        field: "servings",
        value: servings,
    })?;
    Ok(Servings::new(value)?)
}

fn times(prep: Option<i64>, cook: Option<i64>, total: Option<i64>) -> Result<Times, InvalidRecipe> {
    let minutes = |field: &'static str, value: Option<i64>| {
        value
            .map(|value| {
                u32::try_from(value).map_err(|_| InvalidRecipe::OutOfRange { field, value })
            })
            .transpose()
    };
    Ok(Times::new(
        minutes("prep_minutes", prep)?,
        minutes("cook_minutes", cook)?,
        minutes("total_minutes", total)?,
    )?)
}

fn timestamp(field: &'static str, value: String) -> Result<Timestamp, InvalidRecipe> {
    match value.parse() {
        Ok(timestamp) => Ok(timestamp),
        Err(source) => Err(InvalidRecipe::Timestamp {
            field,
            value,
            source,
        }),
    }
}
