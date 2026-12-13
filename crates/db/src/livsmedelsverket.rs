//! Livsmedelsverket's food composition database (Livsmedelsdatabasen), shipped
//! with the app as a CSV snapshot with one row per food.

use std::collections::{HashMap, HashSet};
use std::io;

use recipe_domain::food::{FoodSource, InvalidNutrients, Nutrients};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};

use crate::Error;

/// The committed snapshot, `crates/db/data/livsmedelsverket.csv`, embedded in
/// the binary. `just fetch-foods` updates it; `data/README.md` describes it.
pub const LIVSMEDELSVERKET_SNAPSHOT: &str = include_str!("../data/livsmedelsverket.csv");

/// The header row of a snapshot. Serde follows the field order of
/// [`SnapshotRow`], so the two must match.
const COLUMNS: [&str; 8] = [
    "number",
    "name",
    "name_en",
    "kcal",
    "protein_g",
    "carbs_g",
    "fat_g",
    "version",
];

/// One food in a snapshot, as written to and read from the CSV file. The
/// columns follow the field order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotRow {
    /// Livsmedelsverket's food number, stored as the food's `source_id`.
    pub number: u32,
    /// The Swedish name.
    pub name: String,
    /// The English name.
    pub name_en: String,
    /// Energy in kcal per 100 g.
    pub kcal: f64,
    /// Protein in grams per 100 g.
    pub protein_g: f64,
    /// Available carbohydrates in grams per 100 g.
    pub carbs_g: f64,
    /// Total fat in grams per 100 g.
    pub fat_g: f64,
    /// The food's version timestamp from the API, for example
    /// `2026-07-01T00:00:00`. It starts with a `YYYY-MM-DD` date.
    pub version: String,
}

/// A validated snapshot: its foods, the dataset version, its CSV text and the
/// content hash of that text.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    rows: Vec<SnapshotRow>,
    version: String,
    csv: String,
    content_hash: String,
}

impl Snapshot {
    /// Reads and validates a snapshot in CSV format.
    ///
    /// # Errors
    ///
    /// Returns [`SnapshotError`] if the file is empty, its header row isn't
    /// exactly the expected columns, a row can't be read (a missing or extra
    /// field, a value that isn't a number), or a row fails the checks of
    /// [`Snapshot::from_rows`].
    pub fn parse(csv: &str) -> Result<Self, SnapshotError> {
        let mut reader = csv::Reader::from_reader(csv.as_bytes());

        // Serde ignores columns it doesn't know, so compare the header row
        // itself.
        let header = reader.headers()?;
        if header.is_empty() {
            return Err(SnapshotError::Empty);
        }
        if !header.iter().eq(COLUMNS) {
            return Err(SnapshotError::Columns {
                found: header.iter().map(str::to_owned).collect(),
            });
        }

        let rows = reader
            .deserialize()
            .collect::<Result<Vec<SnapshotRow>, _>>()?;
        let version = validate(&rows)?;
        Ok(Self {
            rows,
            version,
            content_hash: content_hash(csv),
            csv: csv.to_owned(),
        })
    }

    /// Validates rows that are already read, with the same checks as
    /// [`Snapshot::parse`], and writes them as CSV text (see
    /// [`Snapshot::csv`]). The content hash is the hash of that text, so it
    /// matches the hash that [`Snapshot::parse`] gives for it.
    ///
    /// # Errors
    ///
    /// Returns [`SnapshotError`] if there are no rows, or for the first row
    /// with an empty name, invalid nutrients, a version that doesn't start
    /// with a `YYYY-MM-DD` date, or a number that an earlier row already has.
    pub fn from_rows(rows: Vec<SnapshotRow>) -> Result<Self, SnapshotError> {
        let version = validate(&rows)?;
        let mut writer = csv::Writer::from_writer(Vec::new());
        for row in &rows {
            writer.serialize(row)?;
        }
        let bytes = writer
            .into_inner()
            .map_err(|err| csv::Error::from(err.into_error()))?;
        // The rows hold only `String`s and numbers, so the text is UTF-8.
        let csv = String::from_utf8(bytes)
            .map_err(|err| csv::Error::from(io::Error::new(io::ErrorKind::InvalidData, err)))?;
        Ok(Self {
            rows,
            version,
            content_hash: content_hash(&csv),
            csv,
        })
    }

    /// The foods, in the order of the file.
    #[must_use]
    pub fn rows(&self) -> &[SnapshotRow] {
        &self.rows
    }

    /// The dataset version: the date (`YYYY-MM-DD`) of the newest food
    /// version.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// A hash of the CSV text, as 16 lowercase hex digits. A snapshot whose
    /// content changes without a newer version is loaded again because of
    /// it.
    #[must_use]
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    /// The CSV text the content hash was computed from: the text that was
    /// parsed, or the text the rows were written as. Writing this text gives
    /// a snapshot file that parses back to the same snapshot.
    #[must_use]
    pub fn csv(&self) -> &str {
        &self.csv
    }
}

/// Checks every row and returns the dataset version.
fn validate(rows: &[SnapshotRow]) -> Result<String, SnapshotError> {
    let mut numbers = HashSet::with_capacity(rows.len());
    let mut version: Option<&str> = None;

    for row in rows {
        let number = row.number;
        for (column, name) in [("name", &row.name), ("name_en", &row.name_en)] {
            if name.trim().is_empty() {
                return Err(SnapshotError::EmptyName { number, column });
            }
        }
        Nutrients::new(row.kcal, row.protein_g, row.carbs_g, row.fat_g)
            .map_err(|source| SnapshotError::Nutrients { number, source })?;
        let date = date_part(&row.version).ok_or_else(|| SnapshotError::Version {
            number,
            version: row.version.clone(),
        })?;
        if !numbers.insert(number) {
            return Err(SnapshotError::DuplicateNumber(number));
        }
        version = version.max(Some(date));
    }

    Ok(version.ok_or(SnapshotError::Empty)?.to_owned())
}

/// The FNV-1a hash (64 bits) of `text`, as 16 lowercase hex digits.
fn content_hash(text: &str) -> String {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;

    let hash = text.as_bytes().iter().fold(OFFSET_BASIS, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(PRIME)
    });
    format!("{hash:016x}")
}

/// Returns the first 10 characters of `version` if they are a `YYYY-MM-DD`
/// date. The rest varies: the API's timestamps have a varying number of
/// fraction digits.
fn date_part(version: &str) -> Option<&str> {
    let date = version.get(..10)?;
    let bytes = date.as_bytes();
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    if !(digits(0..4) && bytes[4] == b'-' && digits(5..7) && bytes[7] == b'-' && digits(8..10)) {
        return None;
    }
    let month: u8 = date[5..7].parse().ok()?;
    let day: u8 = date[8..10].parse().ok()?;
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some(date)
}

/// A snapshot that can't be read or fails validation.
#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("snapshot has no foods")]
    Empty,

    #[error("snapshot has the columns {found:?}, expected {COLUMNS:?}")]
    Columns { found: Vec<String> },

    /// A row can't be read. The CSV error names the line.
    #[error("cannot read snapshot")]
    Csv(#[from] csv::Error),

    #[error("food {number} has an empty {column}")]
    EmptyName { number: u32, column: &'static str },

    #[error("food {number} has invalid nutrients")]
    Nutrients {
        number: u32,
        #[source]
        source: InvalidNutrients,
    },

    #[error(
        "food {number} has the version {version:?}, which doesn't start with a YYYY-MM-DD date"
    )]
    Version { number: u32, version: String },

    #[error("food {0} appears more than once")]
    DuplicateNumber(u32),
}

/// What [`sync_livsmedelsverket`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    /// The snapshot was loaded: `added` new foods, `updated` foods whose
    /// names or values changed or that came back after being removed, and
    /// `removed` foods that are missing from the snapshot.
    Loaded {
        version: String,
        added: usize,
        updated: usize,
        removed: usize,
    },
    /// The same version and content was already loaded. Nothing was written.
    Current { version: String },
    /// The stored version is newer than the snapshot, for example because an
    /// older image runs against a newer database. Nothing was written.
    Older { snapshot: String, stored: String },
}

/// A Livsmedelsverket food as stored in the `food` table.
struct StoredFood {
    name: String,
    name_en: Option<String>,
    kcal: f64,
    protein_g: f64,
    carbs_g: f64,
    fat_g: f64,
    removed_at: Option<String>,
}

impl StoredFood {
    /// Whether the stored names and values are exactly the row's. Values are
    /// stored as received, so they are compared exactly.
    #[allow(clippy::float_cmp)]
    fn matches(&self, row: &SnapshotRow) -> bool {
        self.name == row.name
            && self.name_en.as_deref() == Some(row.name_en.as_str())
            && self.kcal == row.kcal
            && self.protein_g == row.protein_g
            && self.carbs_g == row.carbs_g
            && self.fat_g == row.fat_g
    }
}

/// Loads a Livsmedelsverket snapshot in CSV format into the `food` table, in
/// one transaction.
///
/// The snapshot is loaded if its version is newer than the stored one, or
/// the same version with a different content hash. New foods are inserted,
/// changed foods and foods that come back are updated in place (with
/// `removed_at` cleared), and foods missing from the snapshot get
/// `removed_at`. Unchanged foods are not written.
///
/// # Errors
///
/// Returns [`Error::Snapshot`] if the CSV is invalid, before anything is
/// written, and [`Error::Query`] if a query fails, in which case the
/// transaction is rolled back.
pub async fn sync_livsmedelsverket(pool: &SqlitePool, csv: &str) -> Result<SyncOutcome, Error> {
    let snapshot = Snapshot::parse(csv)?;
    let source = FoodSource::Livsmedelsverket.as_str();

    // Take the write lock up front, so the reads and writes below see the
    // same data.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let stored = sqlx::query!(
        "SELECT version, content_hash FROM food_source WHERE source = ?",
        source
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(stored) = stored {
        if snapshot.version() < stored.version.as_str() {
            return Ok(SyncOutcome::Older {
                snapshot: snapshot.version().to_owned(),
                stored: stored.version,
            });
        }
        if snapshot.version() == stored.version && snapshot.content_hash() == stored.content_hash {
            return Ok(SyncOutcome::Current {
                version: stored.version,
            });
        }
    }

    let mut foods = stored_foods(&mut tx, source).await?;
    let now = jiff::Timestamp::now().to_string();
    let (mut added, mut updated, mut removed) = (0, 0, 0);

    for row in snapshot.rows() {
        let source_id = row.number.to_string();
        match foods.remove(&source_id) {
            None => {
                insert_food(&mut tx, source, &source_id, row).await?;
                added += 1;
            }
            Some(food) if food.matches(row) && food.removed_at.is_none() => {}
            Some(_) => {
                update_food(&mut tx, source, &source_id, row).await?;
                updated += 1;
            }
        }
    }

    // What is left is missing from the snapshot.
    for (source_id, _) in foods.iter().filter(|(_, food)| food.removed_at.is_none()) {
        sqlx::query!(
            "UPDATE food SET removed_at = ? WHERE source = ? AND source_id = ?",
            now,
            source,
            source_id,
        )
        .execute(&mut *tx)
        .await?;
        removed += 1;
    }

    let version = snapshot.version();
    let content_hash = snapshot.content_hash();
    sqlx::query!(
        "INSERT INTO food_source (source, version, content_hash, loaded_at)
         VALUES (?, ?, ?, ?)
         ON CONFLICT (source) DO UPDATE
         SET version = excluded.version,
             content_hash = excluded.content_hash,
             loaded_at = excluded.loaded_at",
        source,
        version,
        content_hash,
        now,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(SyncOutcome::Loaded {
        version: version.to_owned(),
        added,
        updated,
        removed,
    })
}

/// Reads every food of `source`, keyed by `source_id`.
async fn stored_foods(
    conn: &mut SqliteConnection,
    source: &str,
) -> Result<HashMap<String, StoredFood>, sqlx::Error> {
    let foods = sqlx::query!(
        "SELECT source_id, name, name_en, kcal, protein_g, carbs_g, fat_g, removed_at
         FROM food WHERE source = ?",
        source
    )
    .fetch_all(conn)
    .await?
    .into_iter()
    .map(|food| {
        let stored = StoredFood {
            name: food.name,
            name_en: food.name_en,
            kcal: food.kcal,
            protein_g: food.protein_g,
            carbs_g: food.carbs_g,
            fat_g: food.fat_g,
            removed_at: food.removed_at,
        };
        (food.source_id, stored)
    })
    .collect();
    Ok(foods)
}

async fn insert_food(
    conn: &mut SqliteConnection,
    source: &str,
    source_id: &str,
    row: &SnapshotRow,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO food (source, source_id, name, name_en, kcal, protein_g, carbs_g, fat_g)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        source,
        source_id,
        row.name,
        row.name_en,
        row.kcal,
        row.protein_g,
        row.carbs_g,
        row.fat_g,
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// Writes the row's names and values to the food and clears `removed_at`.
async fn update_food(
    conn: &mut SqliteConnection,
    source: &str,
    source_id: &str,
    row: &SnapshotRow,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE food
         SET name = ?, name_en = ?, kcal = ?, protein_g = ?, carbs_g = ?, fat_g = ?,
             removed_at = NULL
         WHERE source = ? AND source_id = ?",
        row.name,
        row.name_en,
        row.kcal,
        row.protein_g,
        row.carbs_g,
        row.fat_g,
        source,
        source_id,
    )
    .execute(conn)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use recipe_domain::food::Nutrient;

    use super::*;

    const HEADER: &str = "number,name,name_en,kcal,protein_g,carbs_g,fat_g,version\n";

    fn csv(rows: &[&str]) -> String {
        let mut text = HEADER.to_owned();
        for row in rows {
            text.push_str(row);
            text.push('\n');
        }
        text
    }

    fn parse_rows(rows: &[&str]) -> Result<Snapshot, SnapshotError> {
        Snapshot::parse(&csv(rows))
    }

    #[test]
    fn parses_a_valid_file() {
        let snapshot = parse_rows(&[
            "1,Nötfärs,Minced beef,224,18.5,0,16.8,2026-07-01T00:00:00",
            r#"7,"Äpple, ""Royal"" <röd>","Apple, red",52,0.3,11.4,0.2,2024-01-15T10:12:33.5"#,
            "12,Vatten,Water,0,0.0,0,0,2025-03-04T08:00:00.123456",
        ])
        .unwrap();

        assert_eq!(snapshot.version(), "2026-07-01");
        assert_eq!(snapshot.rows().len(), 3);
        assert_eq!(
            snapshot.rows()[1],
            SnapshotRow {
                number: 7,
                name: r#"Äpple, "Royal" <röd>"#.to_owned(),
                name_en: "Apple, red".to_owned(),
                kcal: 52.0,
                protein_g: 0.3,
                carbs_g: 11.4,
                fat_g: 0.2,
                version: "2024-01-15T10:12:33.5".to_owned(),
            }
        );
    }

    #[test]
    fn version_is_the_newest_date_in_any_row() {
        let snapshot = parse_rows(&[
            "1,A,A,1,1,1,1,2025-12-31T23:59:59",
            "2,B,B,1,1,1,1,2026-01-01T00:00:00",
            "3,C,C,1,1,1,1,2024-06-01T00:00:00",
        ])
        .unwrap();
        assert_eq!(snapshot.version(), "2026-01-01");
    }

    #[test]
    fn written_rows_parse_back() {
        let rows = vec![SnapshotRow {
            number: 3,
            name: "Gräddfil 12% \"Arla\"".to_owned(),
            name_en: "Sour cream, 12% fat ®".to_owned(),
            kcal: 133.0,
            protein_g: 2.9,
            carbs_g: 3.6,
            fat_g: 12.0,
            version: "2026-07-01T00:00:00".to_owned(),
        }];
        let mut writer = csv::Writer::from_writer(Vec::new());
        for row in &rows {
            writer.serialize(row).unwrap();
        }
        let text = String::from_utf8(writer.into_inner().unwrap()).unwrap();

        assert!(text.starts_with(HEADER), "{text}");
        assert_eq!(Snapshot::parse(&text).unwrap().rows(), rows);
    }

    #[test]
    fn rejects_a_missing_column() {
        let text = "number,name,name_en,kcal,protein_g,carbs_g,version\n\
                    1,A,A,1,1,1,2026-07-01\n";
        let err = Snapshot::parse(text).unwrap_err();
        assert!(
            matches!(&err, SnapshotError::Columns { found } if found.len() == 7),
            "{err:?}"
        );
    }

    #[test]
    fn rejects_an_extra_column() {
        let text = "number,name,name_en,kcal,protein_g,carbs_g,fat_g,version,fiber_g\n\
                    1,A,A,1,1,1,1,2026-07-01,2\n";
        let err = Snapshot::parse(text).unwrap_err();
        assert!(
            matches!(&err, SnapshotError::Columns { found } if found.len() == 9),
            "{err:?}"
        );
    }

    #[test]
    fn rejects_columns_in_another_order() {
        let text = "number,name_en,name,kcal,protein_g,carbs_g,fat_g,version\n\
                    1,A,A,1,1,1,1,2026-07-01\n";
        let err = Snapshot::parse(text).unwrap_err();
        assert!(matches!(err, SnapshotError::Columns { .. }), "{err:?}");
    }

    #[test]
    fn rejects_a_row_with_a_missing_or_extra_field() {
        for row in ["1,A,A,1,1,1,2026-07-01", "1,A,A,1,1,1,1,2026-07-01,9"] {
            let err = parse_rows(&["2,B,B,1,1,1,1,2026-07-01", row]).unwrap_err();
            assert!(matches!(err, SnapshotError::Csv(_)), "{row}: {err:?}");
        }
    }

    #[test]
    fn rejects_a_value_that_is_not_a_number() {
        for row in [
            "1,A,A,lots,1,1,1,2026-07-01",
            "1,A,A,1,1,1,,2026-07-01",
            "1,A,A,1,1,1,1.2.3,2026-07-01",
            "x,A,A,1,1,1,1,2026-07-01",
            "-1,A,A,1,1,1,1,2026-07-01",
        ] {
            let err = parse_rows(&[row]).unwrap_err();
            assert!(matches!(err, SnapshotError::Csv(_)), "{row}: {err:?}");
        }
    }

    #[test]
    fn csv_errors_name_the_line() {
        let err =
            parse_rows(&["1,A,A,1,1,1,1,2026-07-01", "2,B,B,1,oops,1,1,2026-07-01"]).unwrap_err();
        let source = err.source().unwrap().to_string();
        assert!(source.contains("line: 3"), "{source}");
    }

    #[test]
    fn rejects_a_negative_value() {
        let err = parse_rows(&["5,A,A,1,1,-0.5,1,2026-07-01"]).unwrap_err();
        match err {
            SnapshotError::Nutrients { number, source } => {
                assert_eq!(number, 5);
                assert_eq!(source.field, Nutrient::Carbs);
                assert_eq!(source.value, -0.5);
            }
            err => panic!("{err:?}"),
        }
    }

    #[test]
    fn rejects_values_that_are_not_finite() {
        for row in ["5,A,A,NaN,1,1,1,2026-07-01", "5,A,A,1,inf,1,1,2026-07-01"] {
            let err = parse_rows(&[row]).unwrap_err();
            assert!(
                matches!(err, SnapshotError::Nutrients { number: 5, .. }),
                "{row}: {err:?}"
            );
        }
    }

    #[test]
    fn rejects_an_empty_name() {
        for (row, expected) in [
            ("8,,Apple,1,1,1,1,2026-07-01", "name"),
            ("8,Äpple,,1,1,1,1,2026-07-01", "name_en"),
            ("8,\"  \",Apple,1,1,1,1,2026-07-01", "name"),
        ] {
            let err = parse_rows(&[row]).unwrap_err();
            assert!(
                matches!(err, SnapshotError::EmptyName { number: 8, column } if column == expected),
                "{row}: {err:?}"
            );
        }
    }

    #[test]
    fn rejects_duplicate_numbers() {
        let err = parse_rows(&[
            "4,A,A,1,1,1,1,2026-07-01",
            "6,B,B,1,1,1,1,2026-07-01",
            "4,C,C,1,1,1,1,2026-07-01",
        ])
        .unwrap_err();
        assert!(matches!(err, SnapshotError::DuplicateNumber(4)), "{err:?}");
    }

    #[test]
    fn rejects_an_empty_file() {
        for text in ["", "\n", HEADER] {
            let err = Snapshot::parse(text).unwrap_err();
            assert!(matches!(err, SnapshotError::Empty), "{text:?}: {err:?}");
        }
    }

    #[test]
    fn rejects_a_bad_version() {
        for version in [
            "",
            "2026-07-0",
            "2026-7-01T00:00:00",
            "2026/07/01",
            "01-07-2026",
            "2026-13-01",
            "2026-00-01",
            "2026-07-32",
            "2026-07-00",
            "２026-07-01",
        ] {
            let err = parse_rows(&[&format!("9,A,A,1,1,1,1,{version}")]).unwrap_err();
            assert!(
                matches!(&err, SnapshotError::Version { number: 9, version: v } if v == version),
                "{version:?}: {err:?}"
            );
        }
    }

    #[test]
    fn accepts_versions_with_any_fraction_digits() {
        for version in [
            "2026-07-01",
            "2026-07-01T00:00:00",
            "2026-07-01T10:12:33.1",
            "2026-07-01T10:12:33.1234567",
        ] {
            let snapshot = parse_rows(&[&format!("9,A,A,1,1,1,1,{version}")]).unwrap();
            assert_eq!(snapshot.version(), "2026-07-01", "{version}");
        }
    }

    #[test]
    fn content_hash_is_fnv_1a() {
        // Test vectors of the 64-bit FNV-1a hash.
        assert_eq!(content_hash(""), "cbf29ce484222325");
        assert_eq!(content_hash("a"), "af63dc4c8601ec8c");
        assert_eq!(content_hash("foobar"), "85944171f73967e8");
    }

    #[test]
    fn same_text_gives_the_same_hash() {
        let row = "1,Nötfärs,Minced beef,224,18.5,0,16.8,2026-07-01";
        let first = parse_rows(&[row]).unwrap();
        let second = parse_rows(&[row]).unwrap();
        assert_eq!(first.content_hash(), second.content_hash());
        assert_eq!(first.content_hash(), content_hash(&csv(&[row])));
    }

    #[test]
    fn one_changed_character_changes_the_hash() {
        let first = parse_rows(&["1,Nötfärs,Minced beef,224,18.5,0,16.8,2026-07-01"]).unwrap();
        let second = parse_rows(&["1,Nötfärs,Minced beef,224,18.6,0,16.8,2026-07-01"]).unwrap();
        assert_eq!(first.version(), second.version());
        assert_ne!(first.content_hash(), second.content_hash());
    }

    #[test]
    fn rows_hash_like_the_csv_they_are_written_as() {
        let text = csv(&[
            "1,Nötfärs,Minced beef,224.0,18.5,0.0,16.8,2026-07-01T00:00:00",
            r#"7,"Äpple, ""Royal""",Apple,52.0,0.3,11.4,0.2,2026-07-01T00:00:00"#,
        ]);
        let parsed = Snapshot::parse(&text).unwrap();
        let from_rows = Snapshot::from_rows(parsed.rows().to_vec()).unwrap();
        assert_eq!(from_rows, parsed);
    }

    #[test]
    fn written_text_parses_back_to_the_same_snapshot() {
        let rows = vec![
            SnapshotRow {
                number: 1,
                name: "Nötfärs".to_owned(),
                name_en: "Minced beef".to_owned(),
                kcal: 224.0,
                protein_g: 18.5,
                carbs_g: 0.0,
                fat_g: 16.8,
                version: "2026-07-01T12:37:49.903".to_owned(),
            },
            SnapshotRow {
                number: 3,
                name: "Gräddfil 12% \"Arla\" <röd>".to_owned(),
                name_en: "Sour cream, 12% fat ®".to_owned(),
                kcal: 133.0,
                protein_g: 2.9,
                carbs_g: 3.6,
                fat_g: 12.0,
                version: "2026-06-29T00:18:24.893".to_owned(),
            },
        ];
        let written = Snapshot::from_rows(rows.clone()).unwrap();
        assert!(written.csv().starts_with(HEADER), "{}", written.csv());

        let parsed = Snapshot::parse(written.csv()).unwrap();
        assert_eq!(parsed.rows(), rows);
        assert_eq!(parsed.version(), written.version());
        assert_eq!(parsed.content_hash(), written.content_hash());
        assert_eq!(parsed, written);
    }

    #[test]
    fn errors_name_the_food() {
        let err = parse_rows(&["42,A,A,1,-2,1,1,2026-07-01"]).unwrap_err();
        assert_eq!(err.to_string(), "food 42 has invalid nutrients");
        assert_eq!(
            err.source().unwrap().to_string(),
            "invalid protein_g: -2 (must be finite and not negative)"
        );
    }
}
