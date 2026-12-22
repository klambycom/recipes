//! Storing foods added by hand: create, update, remove and restore.
//!
//! A manual food is a row in `food` with the source `manual` (ADR 0006). Its
//! `source_id` is its own `id` as text, since it has no id in an outside
//! source. Manual foods that aren't removed have unique names, compared with
//! Rust's lowercasing (å/ä/ö too), checked in a `BEGIN IMMEDIATE`
//! transaction. A removed manual food frees its name, and a manual food may
//! have the same name as a food from another source.

use jiff::Timestamp;
use recipe_domain::food::{FoodId, FoodSource, ManualFood};
use recipe_domain::recipe::Grams;
use recipe_domain::unit::UnitName;
use sqlx::{SqliteConnection, SqlitePool};

use crate::Error;
use crate::unit::insert_unit;

/// The `source_id` of a new manual food until its id is known, within the
/// insert transaction.
const PENDING_SOURCE_ID: &str = "";

/// Adds a manual food, and the unit if one is given, in one transaction,
/// and returns the food's id.
///
/// # Errors
///
/// Returns [`Error::DuplicateFoodName`] if a manual food that isn't removed
/// has the same name without case, and [`Error::Query`] if a query fails.
/// Nothing is written in any of these cases.
pub async fn create_manual_food(
    pool: &SqlitePool,
    food: &ManualFood,
    unit: Option<(&UnitName, Grams)>,
) -> Result<FoodId, Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    check_name(&mut tx, None, food.name()).await?;

    let source = FoodSource::Manual.as_str();
    let name = food.name();
    let nutrients = food.nutrients();
    let (kcal, protein_g, carbs_g, fat_g) = (
        nutrients.kcal(),
        nutrients.protein_g(),
        nutrients.carbs_g(),
        nutrients.fat_g(),
    );
    let id = sqlx::query_scalar!(
        r#"INSERT INTO food (source, source_id, name, kcal, protein_g, carbs_g, fat_g)
           VALUES (?, ?, ?, ?, ?, ?, ?)
           RETURNING id AS "id!""#,
        source,
        PENDING_SOURCE_ID,
        name,
        kcal,
        protein_g,
        carbs_g,
        fat_g,
    )
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE food SET source_id = CAST(id AS TEXT) WHERE id = ?",
        id
    )
    .execute(&mut *tx)
    .await?;

    let id = FoodId::new(id);
    if let Some((unit_name, grams)) = unit {
        insert_unit(&mut tx, id, unit_name, grams).await?;
    }

    tx.commit().await?;
    Ok(id)
}

/// Changes a manual food's name and values, removed or not. The food can
/// keep its name, or change only its case. A removed food stays removed,
/// and its name is only checked when it is restored.
///
/// # Errors
///
/// Returns [`Error::UnknownFood`] if no food has the id,
/// [`Error::NotManualFood`] if the food is from another source,
/// [`Error::DuplicateFoodName`] if the food isn't removed and another manual
/// food that isn't removed has the same name without case, and
/// [`Error::Query`] if a query fails. Nothing is written in any of these
/// cases.
pub async fn update_manual_food(
    pool: &SqlitePool,
    id: FoodId,
    food: &ManualFood,
) -> Result<(), Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let removed = check_manual(&mut tx, id).await?;
    if !removed {
        check_name(&mut tx, Some(id), food.name()).await?;
    }

    let food_id = id.get();
    let name = food.name();
    let nutrients = food.nutrients();
    let (kcal, protein_g, carbs_g, fat_g) = (
        nutrients.kcal(),
        nutrients.protein_g(),
        nutrients.carbs_g(),
        nutrients.fat_g(),
    );
    sqlx::query!(
        "UPDATE food SET name = ?, kcal = ?, protein_g = ?, carbs_g = ?, fat_g = ?
         WHERE id = ?",
        name,
        kcal,
        protein_g,
        carbs_g,
        fat_g,
        food_id,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

/// Removes a manual food: it is left out of search and lists, but keeps its
/// row, its units and its references. Removing a removed food keeps its
/// first `removed_at`.
///
/// # Errors
///
/// Returns [`Error::UnknownFood`] if no food has the id,
/// [`Error::NotManualFood`] if the food is from another source, and
/// [`Error::Query`] if a query fails. Nothing is written in any of these
/// cases.
pub async fn remove_manual_food(pool: &SqlitePool, id: FoodId) -> Result<(), Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let removed = check_manual(&mut tx, id).await?;
    if !removed {
        let now = Timestamp::now().to_string();
        let food_id = id.get();
        sqlx::query!("UPDATE food SET removed_at = ? WHERE id = ?", now, food_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Restores a removed manual food. Restoring a food that isn't removed does
/// nothing.
///
/// # Errors
///
/// Returns [`Error::UnknownFood`] if no food has the id,
/// [`Error::NotManualFood`] if the food is from another source,
/// [`Error::DuplicateFoodName`] if another manual food that isn't removed
/// has its name without case, and [`Error::Query`] if a query fails.
/// Nothing is written in any of these cases.
pub async fn restore_manual_food(pool: &SqlitePool, id: FoodId) -> Result<(), Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let removed = check_manual(&mut tx, id).await?;
    if removed {
        let food_id = id.get();
        let name = sqlx::query_scalar!("SELECT name FROM food WHERE id = ?", food_id)
            .fetch_one(&mut *tx)
            .await?;
        check_name(&mut tx, Some(id), &name).await?;
        sqlx::query!("UPDATE food SET removed_at = NULL WHERE id = ?", food_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Returns whether the manual food is removed, [`Error::UnknownFood`] if no
/// food has the id, and [`Error::NotManualFood`] if the food is from another
/// source.
async fn check_manual(conn: &mut SqliteConnection, id: FoodId) -> Result<bool, Error> {
    let food_id = id.get();
    let Some(row) = sqlx::query!(
        r#"SELECT source, removed_at IS NOT NULL AS "removed!: bool" FROM food WHERE id = ?"#,
        food_id
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Err(Error::UnknownFood(id));
    };
    if row.source != FoodSource::Manual.as_str() {
        return Err(Error::NotManualFood(id));
    }
    Ok(row.removed)
}

/// Returns [`Error::DuplicateFoodName`] if a manual food that isn't removed,
/// other than `except`, has the name without case.
async fn check_name(
    conn: &mut SqliteConnection,
    except: Option<FoodId>,
    name: &str,
) -> Result<(), Error> {
    let source = FoodSource::Manual.as_str();
    let except_id = except.map(FoodId::get);
    let names = sqlx::query_scalar!(
        "SELECT name FROM food WHERE source = ? AND removed_at IS NULL AND id IS NOT ?",
        source,
        except_id
    )
    .fetch_all(&mut *conn)
    .await?;
    let lowercase = name.to_lowercase();
    if names.iter().any(|other| other.to_lowercase() == lowercase) {
        return Err(Error::DuplicateFoodName {
            name: name.to_owned(),
        });
    }
    Ok(())
}
