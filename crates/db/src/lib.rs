//! SQLite access for the recipe app: the connection pool, migrations, the
//! food snapshot, foods and their units, manual foods, food search, recipes,
//! their images and their batches, and users' body measurements and daily
//! logs.

mod batch;
mod food;
mod image;
mod livsmedelsverket;
mod log;
mod manual_food;
mod measurement;
mod recipe;
mod unit;

use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use recipe_domain::food::FoodId;
use recipe_domain::log::LogEntryId;
use recipe_domain::measurement::MeasurementId;
use recipe_domain::recipe::{BatchId, RecipeId};
use recipe_domain::unit::{FoodUnitId, UnitName};
use sqlx::migrate::{MigrateError, Migrator};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

pub use batch::{Batch, InvalidBatch, cook_recipe, delete_batch, list_batches};
pub use food::{
    InvalidFood, StoredFood, count_foods, get_food, get_food_source_version, list_foods,
    search_foods,
};
pub use image::{ImageInfo, StoredImage, get_recipe_image, remove_recipe_image, set_recipe_image};
pub use livsmedelsverket::{
    LIVSMEDELSVERKET_SNAPSHOT, Snapshot, SnapshotError, SnapshotRow, SyncOutcome,
    sync_livsmedelsverket,
};
pub use log::{
    EntryKind, InvalidLogEntry, LogEntry, NewFoodEntry, create_estimate, create_food_entry,
    delete_log_entry, get_log_entry, list_day, update_estimate, update_food_entry,
};
pub use manual_food::{
    create_manual_food, remove_manual_food, restore_manual_food, update_manual_food,
};
pub use measurement::{
    InvalidMeasurement, StoredMeasurement, create_measurement, delete_measurement, get_measurement,
    list_measurements, update_measurement,
};
pub use recipe::{
    InvalidRecipe, ListedRecipe, RecipeRef, SameSourceRecipe, StoredRecipe, archive_recipe,
    count_recipes_by_food, create_recipe, get_recipe, list_archived_recipes, list_recipes,
    list_recipes_using_food, normalize_ingredient_text, recipes_with_source_url, restore_recipe,
    set_ingredient_food, update_recipe,
};
pub use sqlx::SqlitePool;
pub use unit::{
    InvalidFoodUnit, add_food_unit, delete_food_unit, list_food_units, update_food_unit,
};

static MIGRATOR: Migrator = sqlx::migrate!();

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The database file or its directory can't be created or opened for
    /// writing, for example because the data directory isn't writable.
    #[error("cannot create or open database file {}", path.display())]
    File {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("cannot connect to database {}", path.display())]
    Connect {
        path: PathBuf,
        #[source]
        source: sqlx::Error,
    },

    #[error("database migration failed")]
    Migrate(#[from] MigrateError),

    #[error("database query failed")]
    Query(#[from] sqlx::Error),

    #[error("invalid food snapshot")]
    Snapshot(#[from] SnapshotError),

    /// A stored food can't be read: its source is unknown or its nutrients
    /// are invalid. This means a corrupt database.
    #[error("stored food {} is invalid", id.get())]
    InvalidFood {
        id: FoodId,
        #[source]
        reason: InvalidFood,
    },

    /// No recipe has the id.
    #[error("recipe {} not found", .0.get())]
    RecipeNotFound(RecipeId),

    /// An ingredient points at a food that doesn't exist.
    #[error("food {} not found", .0.get())]
    UnknownFood(FoodId),

    /// The food isn't a manual food, so it can't be changed, removed or
    /// restored by hand.
    #[error("food {} is not a manual food", .0.get())]
    NotManualFood(FoodId),

    /// A manual food that isn't removed already has the name, compared
    /// without case.
    #[error("a manual food is already named {name:?}")]
    DuplicateFoodName { name: String },

    /// The recipe has no ingredient at the position, or its text differs
    /// from the expected text: the recipe changed since it was read.
    #[error("ingredient {position} of recipe {} has changed", recipe.get())]
    IngredientChanged { recipe: RecipeId, position: u32 },

    /// A stored recipe, ingredient or step can't be read: it fails the
    /// domain's validation, or a timestamp doesn't parse. This means a
    /// corrupt database.
    #[error("stored recipe {} is invalid", id.get())]
    InvalidRecipe {
        id: RecipeId,
        #[source]
        reason: InvalidRecipe,
    },

    /// No batch has the id.
    #[error("batch {} not found", .0.get())]
    BatchNotFound(BatchId),

    /// A stored batch can't be read: a count is out of range, or its date or
    /// timestamp doesn't parse. This means a corrupt database.
    #[error("stored batch {} is invalid", id.get())]
    InvalidBatch {
        id: BatchId,
        #[source]
        reason: InvalidBatch,
    },

    /// The food has no unit with the id: it doesn't exist, or belongs to
    /// another food.
    #[error("unit {} of food {} not found", unit.get(), food.get())]
    FoodUnitNotFound { food: FoodId, unit: FoodUnitId },

    /// The food already has a unit with the name, compared without case.
    #[error("food {} already has a unit named {:?}", food.get(), name.as_str())]
    DuplicateUnitName { food: FoodId, name: UnitName },

    /// A stored food unit can't be read: its name or weight fails the
    /// domain's validation. This means a corrupt database.
    #[error("stored food unit {} is invalid", id.get())]
    InvalidFoodUnit {
        id: FoodUnitId,
        #[source]
        reason: InvalidFoodUnit,
    },

    /// The user has no measurement with the id: it doesn't exist, or
    /// belongs to another user.
    #[error("measurement {} not found", .0.get())]
    MeasurementNotFound(MeasurementId),

    /// The user already has a measurement on the day.
    #[error("measurement {} is already on that date", existing.get())]
    DuplicateMeasurementDate { existing: MeasurementId },

    /// A stored measurement can't be read: its values fail the domain's
    /// validation, or its date or a timestamp doesn't parse. This means a
    /// corrupt database.
    #[error("stored measurement {} is invalid", id.get())]
    InvalidMeasurement {
        id: MeasurementId,
        #[source]
        reason: InvalidMeasurement,
    },

    /// The user has no log entry with the id: it doesn't exist, belongs to
    /// another user, or is of the other kind than the update expects.
    #[error("log entry {} not found", .0.get())]
    LogEntryNotFound(LogEntryId),

    /// A stored log entry can't be read: its date, slot, a timestamp or a
    /// value is invalid, or its food columns are only partly set. This means
    /// a corrupt database.
    #[error("stored log entry {} is invalid", id.get())]
    InvalidLogEntry {
        id: LogEntryId,
        #[source]
        reason: InvalidLogEntry,
    },

    /// A food entry to store has a value that isn't finite, for example
    /// because an amount was so large that its kcal overflowed. Nothing is
    /// stored, since the entry couldn't be read back.
    #[error("log entry {field} is {value}, which is not finite")]
    LogValueNotFinite { field: &'static str, value: f64 },
}

/// Opens a connection pool to the SQLite database at `path`.
///
/// The database file and its parent directory are created if they are
/// missing. Every connection uses WAL journaling, foreign keys, a 5 second
/// busy timeout and `synchronous=NORMAL`.
///
/// # Errors
///
/// Returns [`Error::File`] with the path and the OS error if the file or its
/// directory can't be created or written, and [`Error::Connect`] if SQLite
/// can't open the database.
pub async fn connect(path: impl AsRef<Path>) -> Result<SqlitePool, Error> {
    let path = path.as_ref();

    // Create the file ourselves first: SQLite only reports "unable to open
    // database file", without the OS error that explains why.
    ensure_file(path).map_err(|source| Error::File {
        path: path.to_owned(),
        source,
    })?;

    let options = with_settings(SqliteConnectOptions::new())
        .filename(path)
        .create_if_missing(true);

    SqlitePoolOptions::new()
        .connect_with(options)
        .await
        .map_err(|source| Error::Connect {
            path: path.to_owned(),
            source,
        })
}

/// Opens a pool with a single connection to a new, empty in-memory database,
/// with the same settings as [`connect`]. Meant for tests.
///
/// The pool never closes its connection on its own, because the database
/// disappears with it, and every query sees the same database. SQLite keeps
/// in-memory databases in `memory` journal mode instead of WAL.
///
/// # Errors
///
/// Returns [`Error::Connect`] if SQLite can't open the database.
pub async fn connect_in_memory() -> Result<SqlitePool, Error> {
    let error = |source| Error::Connect {
        path: PathBuf::from(":memory:"),
        source,
    };
    let options = with_settings("sqlite::memory:".parse().map_err(error)?);

    SqlitePoolOptions::new()
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await
        .map_err(error)
}

/// Applies the settings that every connection uses.
fn with_settings(options: SqliteConnectOptions) -> SqliteConnectOptions {
    options
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
        .synchronous(SqliteSynchronous::Normal)
}

fn ensure_file(path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    Ok(())
}

/// Applies all embedded migrations that haven't been applied yet.
///
/// # Errors
///
/// Returns [`Error::Migrate`] if a migration fails or doesn't match the one
/// that was applied before.
pub async fn migrate(pool: &SqlitePool) -> Result<(), Error> {
    MIGRATOR.run(pool).await?;
    Ok(())
}

/// Checks that the database answers a trivial query (`SELECT 1`).
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails.
pub async fn ping(pool: &SqlitePool) -> Result<(), Error> {
    sqlx::query_scalar!("SELECT 1 AS one")
        .fetch_one(pool)
        .await?;
    Ok(())
}

/// Returns the version of the SQLite library, for example `3.50.4`.
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails.
pub async fn sqlite_version(pool: &SqlitePool) -> Result<String, Error> {
    let version = sqlx::query_scalar!(r#"SELECT sqlite_version() AS "version!""#)
        .fetch_one(pool)
        .await?;
    Ok(version)
}

/// Returns the number of migrations that have been applied successfully.
///
/// # Errors
///
/// Returns [`Error::Query`] if the query fails, for example because the
/// migrations haven't been run yet.
pub async fn applied_migrations(pool: &SqlitePool) -> Result<i64, Error> {
    let count = sqlx::query_scalar!("SELECT COUNT(*) AS count FROM _sqlx_migrations WHERE success")
        .fetch_one(pool)
        .await?;
    Ok(count)
}
