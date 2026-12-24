//! Storing body measurements: create, list, get, update and delete.
//!
//! Every measurement belongs to one user, by their Authelia username (ADR
//! 0014), and every function is scoped to that user: another user's entry is
//! treated as if it didn't exist. A user has at most one entry per day,
//! checked in a `BEGIN IMMEDIATE` transaction so the existing entry's id is
//! known. `measured_on` is a calendar date and the timestamps UTC instants,
//! all stored as text (ADR 0004).

use jiff::Timestamp;
use jiff::civil::Date;
use recipe_domain::measurement::{Measurement, MeasurementErrors, MeasurementId};
use sqlx::{SqliteConnection, SqlitePool};

use crate::Error;

/// A stored measurement.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredMeasurement {
    /// The measurement's internal id.
    pub id: MeasurementId,
    /// The day it was measured.
    pub measured_on: Date,
    /// The weight and waist measurement.
    pub measurement: Measurement,
    /// When it was stored.
    pub created_at: Timestamp,
    /// When it was last changed, or stored.
    pub updated_at: Timestamp,
}

/// Why a stored measurement can't be read.
#[derive(Debug, thiserror::Error)]
pub enum InvalidMeasurement {
    #[error(transparent)]
    Value(#[from] MeasurementErrors),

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

/// Stores a user's measurement for a day and returns its id.
///
/// # Errors
///
/// Returns [`Error::DuplicateMeasurementDate`] with the existing entry's id
/// if the user already has an entry on the day, and [`Error::Query`] if a
/// query fails. Nothing is written in either case.
pub async fn create_measurement(
    pool: &SqlitePool,
    username: &str,
    measured_on: Date,
    measurement: &Measurement,
) -> Result<MeasurementId, Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    check_date(&mut tx, username, measured_on, None).await?;

    let measured_on = measured_on.to_string();
    let weight_kg = measurement.weight_kg();
    let waist_cm = measurement.waist_cm();
    let now = Timestamp::now().to_string();
    let id = sqlx::query_scalar!(
        r#"INSERT INTO measurement (username, measured_on, weight_kg, waist_cm,
                                    created_at, updated_at)
           VALUES (?, ?, ?, ?, ?, ?)
           RETURNING id AS "id!""#,
        username,
        measured_on,
        weight_kg,
        waist_cm,
        now,
        now,
    )
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(MeasurementId::new(id))
}

/// Lists a user's measurements, newest first by `measured_on`.
///
/// # Errors
///
/// Returns [`Error::InvalidMeasurement`] if a stored measurement is invalid,
/// and [`Error::Query`] if the query fails.
pub async fn list_measurements(
    pool: &SqlitePool,
    username: &str,
) -> Result<Vec<StoredMeasurement>, Error> {
    let rows = sqlx::query_as!(
        MeasurementRow,
        "SELECT id, measured_on, weight_kg, waist_cm, created_at, updated_at
         FROM measurement WHERE username = ?
         ORDER BY measured_on DESC",
        username
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter().map(MeasurementRow::into_stored).collect()
}

/// Returns one of a user's measurements.
///
/// # Errors
///
/// Returns [`Error::MeasurementNotFound`] if the user has no measurement
/// with the id, [`Error::InvalidMeasurement`] if it is invalid, and
/// [`Error::Query`] if the query fails.
pub async fn get_measurement(
    pool: &SqlitePool,
    username: &str,
    id: MeasurementId,
) -> Result<StoredMeasurement, Error> {
    let measurement_id = id.get();
    let row = sqlx::query_as!(
        MeasurementRow,
        "SELECT id, measured_on, weight_kg, waist_cm, created_at, updated_at
         FROM measurement WHERE id = ? AND username = ?",
        measurement_id,
        username
    )
    .fetch_optional(pool)
    .await?;

    row.ok_or(Error::MeasurementNotFound(id))?.into_stored()
}

/// Replaces the day and values of one of a user's measurements. A value
/// that is `None` in `measurement` is removed.
///
/// # Errors
///
/// Returns [`Error::MeasurementNotFound`] if the user has no measurement
/// with the id, [`Error::DuplicateMeasurementDate`] with the other entry's
/// id if the user has another entry on the day, and [`Error::Query`] if a
/// query fails. Nothing is written in any of these cases.
pub async fn update_measurement(
    pool: &SqlitePool,
    username: &str,
    id: MeasurementId,
    measured_on: Date,
    measurement: &Measurement,
) -> Result<(), Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let measurement_id = id.get();
    // Check that the entry is the user's before checking the date, so an
    // unknown id or another user's id always gives not found, never a
    // duplicate date.
    let exists = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM measurement WHERE id = ? AND username = ?)
           AS "exists!: bool""#,
        measurement_id,
        username
    )
    .fetch_one(&mut *tx)
    .await?;
    if !exists {
        return Err(Error::MeasurementNotFound(id));
    }
    check_date(&mut tx, username, measured_on, Some(id)).await?;

    let measured_on = measured_on.to_string();
    let weight_kg = measurement.weight_kg();
    let waist_cm = measurement.waist_cm();
    let now = Timestamp::now().to_string();
    sqlx::query!(
        "UPDATE measurement
         SET measured_on = ?, weight_kg = ?, waist_cm = ?, updated_at = ?
         WHERE id = ? AND username = ?",
        measured_on,
        weight_kg,
        waist_cm,
        now,
        measurement_id,
        username,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

/// Deletes one of a user's measurements.
///
/// # Errors
///
/// Returns [`Error::MeasurementNotFound`] if the user has no measurement
/// with the id, and [`Error::Query`] if the query fails.
pub async fn delete_measurement(
    pool: &SqlitePool,
    username: &str,
    id: MeasurementId,
) -> Result<(), Error> {
    let measurement_id = id.get();
    let result = sqlx::query!(
        "DELETE FROM measurement WHERE id = ? AND username = ?",
        measurement_id,
        username
    )
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(Error::MeasurementNotFound(id));
    }
    Ok(())
}

/// Returns [`Error::DuplicateMeasurementDate`] if the user has an entry on
/// the day other than `except`.
async fn check_date(
    conn: &mut SqliteConnection,
    username: &str,
    measured_on: Date,
    except: Option<MeasurementId>,
) -> Result<(), Error> {
    let measured_on = measured_on.to_string();
    let except_id = except.map(MeasurementId::get);
    let existing = sqlx::query_scalar!(
        "SELECT id FROM measurement WHERE username = ? AND measured_on = ? AND id IS NOT ?",
        username,
        measured_on,
        except_id
    )
    .fetch_optional(&mut *conn)
    .await?;
    match existing {
        Some(id) => Err(Error::DuplicateMeasurementDate {
            existing: MeasurementId::new(id),
        }),
        None => Ok(()),
    }
}

/// A `measurement` row as [`list_measurements`] and [`get_measurement`]
/// read it.
struct MeasurementRow {
    id: i64,
    measured_on: String,
    weight_kg: Option<f64>,
    waist_cm: Option<f64>,
    created_at: String,
    updated_at: String,
}

impl MeasurementRow {
    fn into_stored(self) -> Result<StoredMeasurement, Error> {
        let id = MeasurementId::new(self.id);
        let invalid = |reason: InvalidMeasurement| Error::InvalidMeasurement { id, reason };

        let measured_on = match self.measured_on.parse() {
            Ok(date) => date,
            Err(source) => {
                return Err(invalid(InvalidMeasurement::Date {
                    field: "measured_on",
                    value: self.measured_on,
                    source,
                }));
            }
        };
        let created_at = timestamp("created_at", self.created_at).map_err(invalid)?;
        let updated_at = timestamp("updated_at", self.updated_at).map_err(invalid)?;
        let measurement = Measurement::new(self.weight_kg, self.waist_cm)
            .map_err(|errors| invalid(errors.into()))?;

        Ok(StoredMeasurement {
            id,
            measured_on,
            measurement,
            created_at,
            updated_at,
        })
    }
}

fn timestamp(field: &'static str, value: String) -> Result<Timestamp, InvalidMeasurement> {
    match value.parse() {
        Ok(timestamp) => Ok(timestamp),
        Err(source) => Err(InvalidMeasurement::Timestamp {
            field,
            value,
            source,
        }),
    }
}
