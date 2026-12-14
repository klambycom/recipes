//! Searching foods by name, through the FTS5 trigram index `food_search`.

use recipe_domain::food::{
    Food, FoodId, FoodSource, InvalidNutrients, Nutrients, UnknownFoodSource, rank, search_words,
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

    let rows = sqlx::query!(
        r#"SELECT f.id, f.source, f.name, f.name_en, f.kcal, f.protein_g, f.carbs_g, f.fat_g
           FROM food_search s JOIN food f ON f.id = s.rowid
           WHERE food_search MATCH ? AND f.removed_at IS NULL"#,
        fts
    )
    .fetch_all(pool)
    .await?;

    let foods = rows
        .into_iter()
        .map(|row| {
            let id = FoodId::new(row.id);
            let invalid = |reason: InvalidFood| Error::InvalidFood { id, reason };
            Ok(Food {
                id,
                source: row
                    .source
                    .parse::<FoodSource>()
                    .map_err(|err| invalid(err.into()))?,
                name: row.name,
                name_en: row.name_en,
                nutrients: Nutrients::new(row.kcal, row.protein_g, row.carbs_g, row.fat_g)
                    .map_err(|err| invalid(err.into()))?,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;

    Ok(rank(foods, &words, limit))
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
