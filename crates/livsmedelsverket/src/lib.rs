//! Builds the Livsmedelsverket snapshot (see `recipe_db::Snapshot`) from the
//! JSON responses of Livsmedelsverket's API. The HTTP calls and file writing
//! are in `main.rs`; everything here is pure, so it is tested with recorded
//! responses.

use std::collections::BTreeMap;

use recipe_db::{Snapshot, SnapshotError, SnapshotRow};
use serde::Deserialize;

/// The base URL of Livsmedelsverket's API.
pub const API_URL: &str = "https://dataportal.livsmedelsverket.se/livsmedel/api/v1";

/// The URL of the list of all foods, with names in Swedish (`sprak=1`) or
/// English (`sprak=2`). The limit is far above the number of foods; the
/// list's total is checked against the foods it returns.
#[must_use]
pub fn list_url(language: Language) -> String {
    format!(
        "{API_URL}/livsmedel?offset=0&limit=5000&sprak={}",
        language.code()
    )
}

/// The URL of a food's nutrient values. The values are the same in both
/// languages, so only the Swedish list is fetched.
#[must_use]
pub fn nutrients_url(number: u32) -> String {
    format!("{API_URL}/livsmedel/{number}/naringsvarden?sprak=1")
}

/// The language of the names in a food list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Swedish,
    English,
}

impl Language {
    fn code(self) -> u8 {
        match self {
            Self::Swedish => 1,
            Self::English => 2,
        }
    }
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Swedish => "Swedish",
            Self::English => "English",
        })
    }
}

/// A food from the food lists, with both names cleaned up and its version,
/// which is the same in both lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Food {
    pub number: u32,
    pub name: String,
    pub name_en: String,
    pub version: String,
}

/// The four nutrient values per 100 g, exactly as the API returns them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Values {
    pub kcal: f64,
    pub protein_g: f64,
    pub carbs_g: f64,
    pub fat_g: f64,
}

/// A response that can't be turned into snapshot rows.
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("cannot read the {language} food list")]
    List {
        language: Language,
        #[source]
        source: serde_json::Error,
    },

    #[error("the {language} food list has {returned} foods, but says there are {total}")]
    IncompleteList {
        language: Language,
        total: usize,
        returned: usize,
    },

    #[error("food {number} appears more than once in the {language} food list")]
    DuplicateFood { language: Language, number: u32 },

    #[error("food {number} is in the {found} food list, but not in the {missing} one")]
    ListsDiffer {
        number: u32,
        found: Language,
        missing: Language,
    },

    #[error(
        "food {number} has the version {swedish:?} in the Swedish food list, but {english:?} in the English one"
    )]
    VersionsDiffer {
        number: u32,
        swedish: String,
        english: String,
    },

    #[error("cannot read the nutrients of food {number}")]
    Nutrients {
        number: u32,
        #[source]
        source: serde_json::Error,
    },

    #[error("food {number} has no {code} value in {unit}")]
    MissingNutrient {
        number: u32,
        code: &'static str,
        unit: &'static str,
    },

    #[error("food {number} has more than one {code} value in {unit}")]
    DuplicateNutrient {
        number: u32,
        code: &'static str,
        unit: &'static str,
    },

    #[error("food {number} has the {code} value {value}, which isn't a number")]
    NotANumber {
        number: u32,
        code: &'static str,
        value: serde_json::Value,
    },

    #[error("the fetched foods are not a valid snapshot")]
    Invalid(#[from] SnapshotError),
}

#[derive(Deserialize)]
struct FoodList {
    #[serde(rename = "_meta")]
    meta: Meta,
    livsmedel: Vec<ListedFood>,
}

#[derive(Deserialize)]
struct Meta {
    #[serde(rename = "totalRecords")]
    total_records: usize,
}

#[derive(Deserialize)]
struct ListedFood {
    nummer: u32,
    namn: String,
    version: String,
}

#[derive(Deserialize)]
struct NutrientValue {
    #[serde(rename = "euroFIRkod")]
    code: String,
    #[serde(rename = "enhet")]
    unit: String,
    // Read as any JSON value, so a value that isn't a number only fails if
    // it is one of the four nutrients.
    #[serde(rename = "varde")]
    value: serde_json::Value,
}

/// Reads the Swedish and English food lists and pairs them by number,
/// sorted by number. Names are trimmed and repeated spaces are collapsed.
///
/// # Errors
///
/// Returns [`FetchError`] if a list can't be read, has fewer foods than its
/// total says, lists a food twice, has a food the other list doesn't, or has
/// a food with another version than in the other list.
pub fn foods(swedish: &str, english: &str) -> Result<Vec<Food>, FetchError> {
    let swedish = read_list(Language::Swedish, swedish)?;
    let mut english = read_list(Language::English, english)?;

    let mut foods = Vec::with_capacity(swedish.len());
    for (number, food) in swedish {
        let food_en = english.remove(&number).ok_or(FetchError::ListsDiffer {
            number,
            found: Language::Swedish,
            missing: Language::English,
        })?;
        // A food that changed between the two requests would get names from
        // different versions.
        if food.version != food_en.version {
            return Err(FetchError::VersionsDiffer {
                number,
                swedish: food.version,
                english: food_en.version,
            });
        }
        foods.push(Food {
            number,
            name: clean_name(&food.namn),
            name_en: clean_name(&food_en.namn),
            version: food.version,
        });
    }
    if let Some(&number) = english.keys().next() {
        return Err(FetchError::ListsDiffer {
            number,
            found: Language::English,
            missing: Language::Swedish,
        });
    }
    Ok(foods)
}

fn read_list(language: Language, json: &str) -> Result<BTreeMap<u32, ListedFood>, FetchError> {
    let list: FoodList =
        serde_json::from_str(json).map_err(|source| FetchError::List { language, source })?;
    if list.meta.total_records != list.livsmedel.len() {
        return Err(FetchError::IncompleteList {
            language,
            total: list.meta.total_records,
            returned: list.livsmedel.len(),
        });
    }

    let mut foods = BTreeMap::new();
    for food in list.livsmedel {
        let number = food.nummer;
        if foods.insert(number, food).is_some() {
            return Err(FetchError::DuplicateFood { language, number });
        }
    }
    Ok(foods)
}

/// Trims surrounding whitespace and collapses repeated spaces.
fn clean_name(name: &str) -> String {
    name.trim()
        .split(' ')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Picks kcal, protein, carbohydrates and fat from a food's nutrient values.
/// They are matched by `EuroFIR` code and unit, since energy is listed both in
/// kJ and in kcal.
///
/// # Errors
///
/// Returns [`FetchError`] naming the food if the response can't be read, or
/// one of the four values is missing, appears more than once or isn't a
/// number.
pub fn nutrients(number: u32, json: &str) -> Result<Values, FetchError> {
    let values: Vec<NutrientValue> =
        serde_json::from_str(json).map_err(|source| FetchError::Nutrients { number, source })?;

    let pick = |code: &'static str, unit: &'static str| {
        let mut matches = values
            .iter()
            .filter(|value| value.code == code && value.unit == unit);
        let value = matches
            .next()
            .ok_or(FetchError::MissingNutrient { number, code, unit })?;
        if matches.next().is_some() {
            return Err(FetchError::DuplicateNutrient { number, code, unit });
        }
        value.value.as_f64().ok_or_else(|| FetchError::NotANumber {
            number,
            code,
            value: value.value.clone(),
        })
    };

    Ok(Values {
        kcal: pick("ENERC", "kcal")?,
        protein_g: pick("PROT", "g")?,
        carbs_g: pick("CHO", "g")?,
        fat_g: pick("FAT", "g")?,
    })
}

/// Builds the snapshot rows, sorted by number, and validates them with the
/// same checks as `Snapshot::parse`, so a bad value fails before anything is
/// written.
///
/// # Errors
///
/// Returns [`FetchError::Invalid`] with the [`SnapshotError`] that names the
/// food.
pub fn snapshot(foods: Vec<(Food, Values)>) -> Result<Snapshot, FetchError> {
    let mut rows: Vec<SnapshotRow> = foods
        .into_iter()
        .map(|(food, values)| SnapshotRow {
            number: food.number,
            name: food.name,
            name_en: food.name_en,
            kcal: values.kcal,
            protein_g: values.protein_g,
            carbs_g: values.carbs_g,
            fat_g: values.fat_g,
            version: food.version,
        })
        .collect();
    rows.sort_by_key(|row| row.number);
    Ok(Snapshot::from_rows(rows)?)
}
