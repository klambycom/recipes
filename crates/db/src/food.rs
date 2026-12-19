//! Reading a food by id, listing foods, reading a source's version, and
//! searching foods by name through the FTS5 trigram index `food_search`.

use recipe_domain::food::{
    Food, FoodId, FoodSource, InvalidNutrients, Nutrients, UnknownFoodSource, rank, search_words,
    sort_by_name,
};
use sqlx::SqlitePool;

use crate::Error;

/// Why a stored food can't be read.
#[derive(Debug, thiserror::Error)]
pub enum InvalidFood {
    #[error(transparent)]
    Source(#[from] UnknownFoodSource),

    #[error(transparent)]
    Nutrients(#[from] InvalidNutrients),
}

/// Finds the foods whose Swedish or English name contains every word of
/// `query`, anywhere in a word and without case, and returns the best
/// `limit` of them.
///
/// The query is split on whitespace, and words shorter than 3 characters are
/// dropped, since the trigram index can't match them. If no words are left,
/// or `limit` is 0, the result is empty and nothing is queried. Removed foods
/// are left out. The order is that of [`rank`].
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails, and [`Error::InvalidFood`]
/// if a stored food has an unknown source or invalid nutrients.
pub async fn search_foods(
    pool: &SqlitePool,
    query: &str,
    limit: usize,
) -> Result<Vec<Food>, Error> {
    let words = search_words(query);
    if words.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let fts = fts_query(&words);

    let rows = sqlx::query_as!(
        FoodRow,
        r#"SELECT f.id, f.source, f.name, f.name_en, f.kcal, f.protein_g, f.carbs_g, f.fat_g
           FROM food_search s JOIN food f ON f.id = s.rowid
           WHERE food_search MATCH ? AND f.removed_at IS NULL"#,
        fts
    )
    .fetch_all(pool)
    .await?;

    let foods = rows
        .into_iter()
        .map(FoodRow::into_food)
        .collect::<Result<Vec<_>, Error>>()?;

    Ok(rank(foods, &words, limit))
}

/// Lists every food that isn't removed, sorted by name in Swedish order
/// with [`sort_by_name`].
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails, and [`Error::InvalidFood`]
/// if a stored food has an unknown source or invalid nutrients.
pub async fn list_foods(pool: &SqlitePool) -> Result<Vec<Food>, Error> {
    let rows = sqlx::query_as!(
        FoodRow,
        r#"SELECT id, source, name, name_en, kcal, protein_g, carbs_g, fat_g
           FROM food WHERE removed_at IS NULL"#
    )
    .fetch_all(pool)
    .await?;

    let mut foods = rows
        .into_iter()
        .map(FoodRow::into_food)
        .collect::<Result<Vec<_>, Error>>()?;
    sort_by_name(&mut foods);
    Ok(foods)
}

/// Counts the foods that aren't removed, the foods [`list_foods`] lists,
/// without reading them.
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails.
pub async fn count_foods(pool: &SqlitePool) -> Result<usize, Error> {
    let count = sqlx::query_scalar!("SELECT COUNT(*) AS count FROM food WHERE removed_at IS NULL")
        .fetch_one(pool)
        .await?;
    Ok(usize::try_from(count).unwrap_or(usize::MAX))
}

/// A food, its id in its source and whether it is removed from its source.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredFood {
    /// The food with its latest values.
    pub food: Food,
    /// The food's id in its source, for example Livsmedelsverket's food
    /// number.
    pub source_id: String,
    /// Whether the food is missing from its source's latest version, so it
    /// isn't offered in search any more.
    pub removed: bool,
}

/// Reads a food by its id, removed or not. Returns `None` if no food has
/// the id.
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails, and [`Error::InvalidFood`]
/// if the stored food has an unknown source or invalid nutrients.
pub async fn get_food(pool: &SqlitePool, id: FoodId) -> Result<Option<StoredFood>, Error> {
    let food_id = id.get();
    let Some(row) = sqlx::query!(
        r#"SELECT id, source, source_id, name, name_en, kcal, protein_g, carbs_g, fat_g,
                  removed_at IS NOT NULL AS "removed!: bool"
           FROM food WHERE id = ?"#,
        food_id
    )
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };

    let food = FoodRow {
        id: row.id,
        source: row.source,
        name: row.name,
        name_en: row.name_en,
        kcal: row.kcal,
        protein_g: row.protein_g,
        carbs_g: row.carbs_g,
        fat_g: row.fat_g,
    }
    .into_food()?;
    Ok(Some(StoredFood {
        food,
        source_id: row.source_id,
        removed: row.removed,
    }))
}

/// Reads the version of `source` that was last loaded, for example
/// Livsmedelsverket's dataset version. Returns `None` if the source was
/// never loaded.
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails.
pub async fn get_food_source_version(
    pool: &SqlitePool,
    source: FoodSource,
) -> Result<Option<String>, Error> {
    let source = source.as_str();
    let version = sqlx::query_scalar!("SELECT version FROM food_source WHERE source = ?", source)
        .fetch_optional(pool)
        .await?;
    Ok(version)
}

/// The columns of a stored food.
pub(crate) struct FoodRow {
    pub(crate) id: i64,
    pub(crate) source: String,
    pub(crate) name: String,
    pub(crate) name_en: Option<String>,
    pub(crate) kcal: f64,
    pub(crate) protein_g: f64,
    pub(crate) carbs_g: f64,
    pub(crate) fat_g: f64,
}

impl FoodRow {
    /// Builds the food, or returns [`Error::InvalidFood`] if its source is
    /// unknown or its nutrients are invalid.
    pub(crate) fn into_food(self) -> Result<Food, Error> {
        let id = FoodId::new(self.id);
        let invalid = |reason: InvalidFood| Error::InvalidFood { id, reason };
        Ok(Food {
            id,
            source: self
                .source
                .parse::<FoodSource>()
                .map_err(|err| invalid(err.into()))?,
            name: self.name,
            name_en: self.name_en,
            nutrients: Nutrients::new(self.kcal, self.protein_g, self.carbs_g, self.fat_g)
                .map_err(|err| invalid(err.into()))?,
        })
    }
}

/// Builds an FTS5 match string that requires every word: each word as a
/// quoted string, with `"` doubled, joined by spaces (FTS5's implicit AND).
/// Quoting makes operators such as `AND`, `*` and `-` plain text.
fn fts_query(words: &[String]) -> String {
    words
        .iter()
        .map(|word| format!("\"{}\"", word.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn fts_query_quotes_each_word() {
        assert_eq!(fts_query(&words(&["mjölk"])), r#""mjölk""#);
        assert_eq!(
            fts_query(&words(&["ägg", "AND", "fil*", "-ost"])),
            r#""ägg" "AND" "fil*" "-ost""#
        );
    }

    #[test]
    fn fts_query_doubles_quotes() {
        assert_eq!(fts_query(&words(&[r#"a"b"#])), r#""a""b""#);
        assert_eq!(fts_query(&words(&[r#""""#])), r#""""""""#);
    }
}
