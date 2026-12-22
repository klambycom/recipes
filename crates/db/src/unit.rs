//! Storing units with a weight per food (ADR 0011): list, add, change and
//! delete.
//!
//! Names are unique per food without case. The index `food_unit_name` only
//! folds ASCII, so the writes compare names with Rust's lowercasing first,
//! in a `BEGIN IMMEDIATE` transaction.

use recipe_domain::food::FoodId;
use recipe_domain::recipe::{Grams, RecipeError};
use recipe_domain::unit::{FoodUnit, FoodUnitId, UnitName, UnitNameError};
use sqlx::{SqliteConnection, SqlitePool};

use crate::Error;
use crate::recipe::check_food;

/// Why a stored food unit can't be read.
#[derive(Debug, thiserror::Error)]
pub enum InvalidFoodUnit {
    #[error(transparent)]
    Name(#[from] UnitNameError),

    #[error(transparent)]
    Grams(#[from] RecipeError),
}

/// Lists a food's units, sorted by name without case (Rust's lowercasing,
/// so non-ASCII letters too), then by id. A food without units, or an
/// unknown food, gives an empty list.
///
/// # Errors
///
/// Returns [`Error::InvalidFoodUnit`] if a stored unit is invalid, and
/// [`Error::Query`] if the query fails.
pub async fn list_food_units(pool: &SqlitePool, food: FoodId) -> Result<Vec<FoodUnit>, Error> {
    let food_id = food.get();
    let rows = sqlx::query!(
        "SELECT id, name, grams FROM food_unit WHERE food_id = ?",
        food_id
    )
    .fetch_all(pool)
    .await?;

    let mut units = rows
        .into_iter()
        .map(|row| {
            let id = FoodUnitId::new(row.id);
            let invalid = |reason: InvalidFoodUnit| Error::InvalidFoodUnit { id, reason };
            Ok(FoodUnit {
                id,
                name: UnitName::new(&row.name).map_err(|err| invalid(err.into()))?,
                grams: Grams::new(row.grams).map_err(|err| invalid(err.into()))?,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;

    units.sort_by_cached_key(|unit| (unit.name.as_str().to_lowercase(), unit.id.get()));
    Ok(units)
}

/// Adds a unit to a food, removed or not, and returns its id.
///
/// # Errors
///
/// Returns [`Error::UnknownFood`] if the food doesn't exist,
/// [`Error::DuplicateUnitName`] if the food has a unit with the same name
/// without case, and [`Error::Query`] if a query fails. Nothing is written
/// in any of these cases.
pub async fn add_food_unit(
    pool: &SqlitePool,
    food: FoodId,
    name: &UnitName,
    grams: Grams,
) -> Result<FoodUnitId, Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    check_food(&mut tx, food.get()).await?;
    let id = insert_unit(&mut tx, food, name, grams).await?;
    tx.commit().await?;
    Ok(id)
}

/// Adds a unit to a food that exists, on the caller's transaction, and
/// returns its id.
///
/// # Errors
///
/// Returns [`Error::DuplicateUnitName`] if the food has a unit with the same
/// name without case, and [`Error::Query`] if a query fails.
pub(crate) async fn insert_unit(
    conn: &mut SqliteConnection,
    food: FoodId,
    name: &UnitName,
    grams: Grams,
) -> Result<FoodUnitId, Error> {
    check_unique(&mut *conn, food, None, name).await?;

    let food_id = food.get();
    let unit_name = name.as_str();
    let grams = grams.get();
    let id = sqlx::query_scalar!(
        r#"INSERT INTO food_unit (food_id, name, grams) VALUES (?, ?, ?) RETURNING id AS "id!""#,
        food_id,
        unit_name,
        grams,
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(FoodUnitId::new(id))
}

/// Changes a unit's name and weight. The unit can keep its name, or change
/// only its case.
///
/// # Errors
///
/// Returns [`Error::UnknownFood`] if the food doesn't exist,
/// [`Error::FoodUnitNotFound`] if the food has no unit with the id (also
/// when the unit belongs to another food), [`Error::DuplicateUnitName`] if
/// another unit of the food has the same name without case, and
/// [`Error::Query`] if a query fails. Nothing is written in any of these
/// cases.
pub async fn update_food_unit(
    pool: &SqlitePool,
    food: FoodId,
    unit: FoodUnitId,
    name: &UnitName,
    grams: Grams,
) -> Result<(), Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let food_id = food.get();
    check_food(&mut tx, food_id).await?;
    check_unit(&mut tx, food, unit).await?;
    check_unique(&mut tx, food, Some(unit), name).await?;

    let unit_id = unit.get();
    let unit_name = name.as_str();
    let grams = grams.get();
    sqlx::query!(
        "UPDATE food_unit SET name = ?, grams = ? WHERE id = ? AND food_id = ?",
        unit_name,
        grams,
        unit_id,
        food_id,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

/// Deletes a unit. Ingredient lines matched with it keep their grams.
///
/// # Errors
///
/// Returns [`Error::UnknownFood`] if the food doesn't exist,
/// [`Error::FoodUnitNotFound`] if the food has no unit with the id (also
/// when the unit belongs to another food), and [`Error::Query`] if a query
/// fails. Nothing is written in any of these cases.
pub async fn delete_food_unit(
    pool: &SqlitePool,
    food: FoodId,
    unit: FoodUnitId,
) -> Result<(), Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let food_id = food.get();
    check_food(&mut tx, food_id).await?;

    let unit_id = unit.get();
    let deleted = sqlx::query!(
        "DELETE FROM food_unit WHERE id = ? AND food_id = ?",
        unit_id,
        food_id
    )
    .execute(&mut *tx)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(Error::FoodUnitNotFound { food, unit });
    }

    tx.commit().await?;
    Ok(())
}

/// Returns [`Error::FoodUnitNotFound`] if the food has no unit with the id.
async fn check_unit(
    conn: &mut SqliteConnection,
    food: FoodId,
    unit: FoodUnitId,
) -> Result<(), Error> {
    let food_id = food.get();
    let unit_id = unit.get();
    let exists = sqlx::query_scalar!(
        r#"SELECT 1 AS "one!" FROM food_unit WHERE id = ? AND food_id = ?"#,
        unit_id,
        food_id
    )
    .fetch_optional(&mut *conn)
    .await?;
    if exists.is_none() {
        return Err(Error::FoodUnitNotFound { food, unit });
    }
    Ok(())
}

/// Returns [`Error::DuplicateUnitName`] if a unit of the food other than
/// `except` has the name without case.
async fn check_unique(
    conn: &mut SqliteConnection,
    food: FoodId,
    except: Option<FoodUnitId>,
    name: &UnitName,
) -> Result<(), Error> {
    let food_id = food.get();
    let except_id = except.map(FoodUnitId::get);
    let names = sqlx::query_scalar!(
        "SELECT name FROM food_unit WHERE food_id = ? AND id IS NOT ?",
        food_id,
        except_id
    )
    .fetch_all(&mut *conn)
    .await?;
    if names.iter().any(|other| name.same_as(other)) {
        return Err(Error::DuplicateUnitName {
            food,
            name: name.clone(),
        });
    }
    Ok(())
}
