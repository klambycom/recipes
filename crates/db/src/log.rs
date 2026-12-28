//! Storing the daily log: create, list, get, update and delete entries.
//!
//! An entry is a food by amount or a quick estimate, in one slot on one day.
//! It keeps a copy of its name and values, so later changes to a food never
//! change it (ADR 0006). Every entry belongs to one user, by their Authelia
//! username (ADR 0014), and every function is scoped to that user: another
//! user's entry is treated as if it didn't exist. `eaten_on` is a calendar
//! date and the timestamps UTC instants, all stored as text (ADR 0004).

use jiff::Timestamp;
use jiff::civil::Date;
use recipe_domain::food::FoodId;
use recipe_domain::log::{LogEntryId, QuickEstimate, Slot, scale_values};
use recipe_domain::recipe::{Grams, NutrientTotals};
use sqlx::SqlitePool;

use crate::Error;
use crate::recipe::check_food;

/// A stored log entry.
#[derive(Debug, Clone, PartialEq)]
pub struct LogEntry {
    /// The entry's internal id.
    pub id: LogEntryId,
    /// The day it was eaten.
    pub eaten_on: Date,
    /// The meal slot.
    pub slot: Slot,
    /// The food's name when the entry was saved, or the quick estimate's
    /// label.
    pub name: String,
    /// Whether it is a food or a quick estimate, with what only a food has.
    pub kind: EntryKind,
    /// Energy in kcal, for the whole entry.
    pub kcal: f64,
    /// Protein in grams, for the whole entry.
    pub protein_g: f64,
    /// When it was stored.
    pub created_at: Timestamp,
    /// When it was last changed, or stored.
    pub updated_at: Timestamp,
}

/// The kind of a [`LogEntry`].
#[derive(Debug, Clone, PartialEq)]
pub enum EntryKind {
    /// A food by amount.
    Food {
        /// The food, which may have been removed since.
        food_id: FoodId,
        /// The amount as typed, in `unit`.
        amount: f64,
        /// The unit's name, for example `dl` or `g`.
        unit: String,
        /// The amount's weight.
        grams: Grams,
        /// Available carbohydrates in grams, for the whole entry.
        carbs_g: f64,
        /// Total fat in grams, for the whole entry.
        fat_g: f64,
    },
    /// A quick estimate: only a label, kcal and protein.
    Estimate,
}

/// A food entry to create.
#[derive(Debug, Clone, PartialEq)]
pub struct NewFoodEntry {
    /// The food.
    pub food_id: FoodId,
    /// The food's name, copied into the entry.
    pub name: String,
    /// The amount as typed, in `unit`.
    pub amount: f64,
    /// The unit's name, for example `dl` or `g`.
    pub unit: String,
    /// The amount's weight.
    pub grams: Grams,
    /// The values of `grams` of the food, copied into the entry.
    pub values: NutrientTotals,
}

/// Why a stored log entry can't be read.
#[derive(Debug, thiserror::Error)]
pub enum InvalidLogEntry {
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

    #[error("invalid slot: {value:?} is not a slot")]
    Slot { value: String },

    #[error("invalid {field}: {value} is out of range")]
    Value { field: &'static str, value: f64 },

    /// Some of the food columns are set and others aren't.
    #[error("the food columns are only partly set")]
    Kind,
}

/// Stores a food entry in a user's log and returns its id.
///
/// # Errors
///
/// Returns [`Error::LogValueNotFinite`] if a value isn't finite,
/// [`Error::UnknownFood`] if the food doesn't exist, and [`Error::Query`]
/// if a query fails. Nothing is written in any of these cases. A removed
/// food exists.
pub async fn create_food_entry(
    pool: &SqlitePool,
    username: &str,
    eaten_on: Date,
    slot: Slot,
    entry: &NewFoodEntry,
) -> Result<LogEntryId, Error> {
    check_finite(&entry.values)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let food_id = entry.food_id.get();
    check_food(&mut tx, food_id).await?;

    let eaten_on = eaten_on.to_string();
    let slot = slot.as_str();
    let grams = entry.grams.get();
    let now = Timestamp::now().to_string();
    let id = sqlx::query_scalar!(
        r#"INSERT INTO log_entry (username, eaten_on, slot, name, food_id, amount, unit,
                                  grams, kcal, protein_g, carbs_g, fat_g,
                                  created_at, updated_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
           RETURNING id AS "id!""#,
        username,
        eaten_on,
        slot,
        entry.name,
        food_id,
        entry.amount,
        entry.unit,
        grams,
        entry.values.kcal,
        entry.values.protein_g,
        entry.values.carbs_g,
        entry.values.fat_g,
        now,
        now,
    )
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(LogEntryId::new(id))
}

/// Stores a quick estimate in a user's log and returns its id.
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails.
pub async fn create_estimate(
    pool: &SqlitePool,
    username: &str,
    eaten_on: Date,
    slot: Slot,
    estimate: &QuickEstimate,
) -> Result<LogEntryId, Error> {
    let eaten_on = eaten_on.to_string();
    let slot = slot.as_str();
    let label = estimate.label();
    let kcal = estimate.kcal();
    let protein_g = estimate.protein_g();
    let now = Timestamp::now().to_string();
    let id = sqlx::query_scalar!(
        r#"INSERT INTO log_entry (username, eaten_on, slot, name, kcal, protein_g,
                                  created_at, updated_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?)
           RETURNING id AS "id!""#,
        username,
        eaten_on,
        slot,
        label,
        kcal,
        protein_g,
        now,
        now,
    )
    .fetch_one(pool)
    .await?;
    Ok(LogEntryId::new(id))
}

/// Lists a user's entries on a day, in the order they were added: by id.
///
/// # Errors
///
/// Returns [`Error::InvalidLogEntry`] if a stored entry is invalid, and
/// [`Error::Query`] if the query fails.
pub async fn list_day(
    pool: &SqlitePool,
    username: &str,
    eaten_on: Date,
) -> Result<Vec<LogEntry>, Error> {
    let eaten_on = eaten_on.to_string();
    let rows = sqlx::query_as!(
        LogEntryRow,
        "SELECT id, eaten_on, slot, name, food_id, amount, unit, grams,
                kcal, protein_g, carbs_g, fat_g, created_at, updated_at
         FROM log_entry WHERE username = ? AND eaten_on = ?
         ORDER BY id",
        username,
        eaten_on
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter().map(LogEntryRow::into_entry).collect()
}

/// Returns one of a user's entries.
///
/// # Errors
///
/// Returns [`Error::LogEntryNotFound`] if the user has no entry with the
/// id, [`Error::InvalidLogEntry`] if it is invalid, and [`Error::Query`] if
/// the query fails.
pub async fn get_log_entry(
    pool: &SqlitePool,
    username: &str,
    id: LogEntryId,
) -> Result<LogEntry, Error> {
    let entry_id = id.get();
    let row = sqlx::query_as!(
        LogEntryRow,
        "SELECT id, eaten_on, slot, name, food_id, amount, unit, grams,
                kcal, protein_g, carbs_g, fat_g, created_at, updated_at
         FROM log_entry WHERE id = ? AND username = ?",
        entry_id,
        username
    )
    .fetch_optional(pool)
    .await?;

    row.ok_or(Error::LogEntryNotFound(id))?.into_entry()
}

/// Changes the slot, amount, unit and grams of one of a user's food entries.
/// The stored values are scaled by the new grams ÷ the stored grams, so the
/// food's current values are never read.
///
/// # Errors
///
/// Returns [`Error::LogEntryNotFound`] if the user has no food entry with
/// the id (a quick estimate isn't one), [`Error::InvalidLogEntry`] if the
/// stored values are invalid, [`Error::LogValueNotFinite`] if a scaled
/// value isn't finite, and [`Error::Query`] if a query fails. Nothing is
/// written in any of these cases.
pub async fn update_food_entry(
    pool: &SqlitePool,
    username: &str,
    id: LogEntryId,
    slot: Slot,
    amount: f64,
    unit: &str,
    grams: Grams,
) -> Result<(), Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let entry_id = id.get();
    let Some(stored) = sqlx::query!(
        "SELECT grams, kcal, protein_g, carbs_g, fat_g FROM log_entry
         WHERE id = ? AND username = ? AND food_id IS NOT NULL",
        entry_id,
        username
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Err(Error::LogEntryNotFound(id));
    };

    let invalid = |reason: InvalidLogEntry| Error::InvalidLogEntry { id, reason };
    let (Some(old_grams), Some(carbs_g), Some(fat_g)) =
        (stored.grams, stored.carbs_g, stored.fat_g)
    else {
        return Err(invalid(InvalidLogEntry::Kind));
    };
    let old_grams = stored_grams(old_grams).map_err(invalid)?;
    let values = NutrientTotals {
        kcal: stored.kcal,
        protein_g: stored.protein_g,
        carbs_g,
        fat_g,
    };
    let values = scale_values(&values, grams.get() / old_grams.get());
    check_finite(&values)?;

    let slot = slot.as_str();
    let grams = grams.get();
    let now = Timestamp::now().to_string();
    sqlx::query!(
        "UPDATE log_entry
         SET slot = ?, amount = ?, unit = ?, grams = ?,
             kcal = ?, protein_g = ?, carbs_g = ?, fat_g = ?, updated_at = ?
         WHERE id = ? AND username = ?",
        slot,
        amount,
        unit,
        grams,
        values.kcal,
        values.protein_g,
        values.carbs_g,
        values.fat_g,
        now,
        entry_id,
        username,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

/// Replaces the slot, label, kcal and protein of one of a user's quick
/// estimates.
///
/// # Errors
///
/// Returns [`Error::LogEntryNotFound`] if the user has no quick estimate
/// with the id (a food entry isn't one), and [`Error::Query`] if the query
/// fails.
pub async fn update_estimate(
    pool: &SqlitePool,
    username: &str,
    id: LogEntryId,
    slot: Slot,
    estimate: &QuickEstimate,
) -> Result<(), Error> {
    let entry_id = id.get();
    let slot = slot.as_str();
    let label = estimate.label();
    let kcal = estimate.kcal();
    let protein_g = estimate.protein_g();
    let now = Timestamp::now().to_string();
    let result = sqlx::query!(
        "UPDATE log_entry
         SET slot = ?, name = ?, kcal = ?, protein_g = ?, updated_at = ?
         WHERE id = ? AND username = ? AND food_id IS NULL",
        slot,
        label,
        kcal,
        protein_g,
        now,
        entry_id,
        username,
    )
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(Error::LogEntryNotFound(id));
    }
    Ok(())
}

/// Deletes one of a user's entries.
///
/// # Errors
///
/// Returns [`Error::LogEntryNotFound`] if the user has no entry with the
/// id, and [`Error::Query`] if the query fails.
pub async fn delete_log_entry(
    pool: &SqlitePool,
    username: &str,
    id: LogEntryId,
) -> Result<(), Error> {
    let entry_id = id.get();
    let result = sqlx::query!(
        "DELETE FROM log_entry WHERE id = ? AND username = ?",
        entry_id,
        username
    )
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(Error::LogEntryNotFound(id));
    }
    Ok(())
}

/// A `log_entry` row as [`list_day`] and [`get_log_entry`] read it.
struct LogEntryRow {
    id: i64,
    eaten_on: String,
    slot: String,
    name: String,
    food_id: Option<i64>,
    amount: Option<f64>,
    unit: Option<String>,
    grams: Option<f64>,
    kcal: f64,
    protein_g: f64,
    carbs_g: Option<f64>,
    fat_g: Option<f64>,
    created_at: String,
    updated_at: String,
}

impl LogEntryRow {
    fn into_entry(self) -> Result<LogEntry, Error> {
        let id = LogEntryId::new(self.id);
        let invalid = |reason: InvalidLogEntry| Error::InvalidLogEntry { id, reason };

        let eaten_on = match self.eaten_on.parse() {
            Ok(date) => date,
            Err(source) => {
                return Err(invalid(InvalidLogEntry::Date {
                    field: "eaten_on",
                    value: self.eaten_on,
                    source,
                }));
            }
        };
        let Some(slot) = Slot::parse(&self.slot) else {
            return Err(invalid(InvalidLogEntry::Slot { value: self.slot }));
        };
        let created_at = timestamp("created_at", self.created_at).map_err(invalid)?;
        let updated_at = timestamp("updated_at", self.updated_at).map_err(invalid)?;
        let kcal = not_negative("kcal", self.kcal).map_err(invalid)?;
        let protein_g = not_negative("protein_g", self.protein_g).map_err(invalid)?;

        let kind = match (
            self.food_id,
            self.amount,
            self.unit,
            self.grams,
            self.carbs_g,
            self.fat_g,
        ) {
            (Some(food_id), Some(amount), Some(unit), Some(grams), Some(carbs_g), Some(fat_g)) => {
                if !(amount.is_finite() && amount > 0.0) {
                    return Err(invalid(InvalidLogEntry::Value {
                        field: "amount",
                        value: amount,
                    }));
                }
                EntryKind::Food {
                    food_id: FoodId::new(food_id),
                    amount,
                    unit,
                    grams: stored_grams(grams).map_err(invalid)?,
                    carbs_g: not_negative("carbs_g", carbs_g).map_err(invalid)?,
                    fat_g: not_negative("fat_g", fat_g).map_err(invalid)?,
                }
            }
            (None, None, None, None, None, None) => EntryKind::Estimate,
            _ => return Err(invalid(InvalidLogEntry::Kind)),
        };

        Ok(LogEntry {
            id,
            eaten_on,
            slot,
            name: self.name,
            kind,
            kcal,
            protein_g,
            created_at,
            updated_at,
        })
    }
}

fn timestamp(field: &'static str, value: String) -> Result<Timestamp, InvalidLogEntry> {
    match value.parse() {
        Ok(timestamp) => Ok(timestamp),
        Err(source) => Err(InvalidLogEntry::Timestamp {
            field,
            value,
            source,
        }),
    }
}

/// Refuses values that [`LogEntryRow::into_entry`] couldn't read back.
fn check_finite(values: &NutrientTotals) -> Result<(), Error> {
    let fields = [
        ("kcal", values.kcal),
        ("protein_g", values.protein_g),
        ("carbs_g", values.carbs_g),
        ("fat_g", values.fat_g),
    ];
    match fields.into_iter().find(|(_, value)| !value.is_finite()) {
        Some((field, value)) => Err(Error::LogValueNotFinite { field, value }),
        None => Ok(()),
    }
}

fn not_negative(field: &'static str, value: f64) -> Result<f64, InvalidLogEntry> {
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        Err(InvalidLogEntry::Value { field, value })
    }
}

fn stored_grams(value: f64) -> Result<Grams, InvalidLogEntry> {
    Grams::new(value).map_err(|_| InvalidLogEntry::Value {
        field: "grams",
        value,
    })
}
