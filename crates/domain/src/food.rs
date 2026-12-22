//! Foods and their nutrient values.

use std::fmt;
use std::str::FromStr;

/// Where a food comes from. Stored as text, see [`FoodSource::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FoodSource {
    /// Livsmedelsverket's food composition database (Livsmedelsdatabasen).
    Livsmedelsverket,
    /// Added by hand in the app, see [`ManualFood`].
    Manual,
}

impl FoodSource {
    /// The text stored in the database for this source.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Livsmedelsverket => "livsmedelsverket",
            Self::Manual => "manual",
        }
    }
}

impl fmt::Display for FoodSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for FoodSource {
    type Err = UnknownFoodSource;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "livsmedelsverket" => Ok(Self::Livsmedelsverket),
            "manual" => Ok(Self::Manual),
            _ => Err(UnknownFoodSource(s.to_owned())),
        }
    }
}

/// A text that isn't the stored name of any [`FoodSource`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownFoodSource(pub String);

impl fmt::Display for UnknownFoodSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown food source {:?}", self.0)
    }
}

impl std::error::Error for UnknownFoodSource {}

/// Energy and macronutrients per 100 g. Every value is finite and not
/// negative.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nutrients {
    kcal: f64,
    protein_g: f64,
    carbs_g: f64,
    fat_g: f64,
}

impl Nutrients {
    /// Validates the values, all per 100 g.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidNutrients`] for the first value that is negative,
    /// NaN or infinite.
    pub fn new(
        kcal: f64,
        protein_g: f64,
        carbs_g: f64,
        fat_g: f64,
    ) -> Result<Self, InvalidNutrients> {
        for (field, value) in [
            (Nutrient::Kcal, kcal),
            (Nutrient::Protein, protein_g),
            (Nutrient::Carbs, carbs_g),
            (Nutrient::Fat, fat_g),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(InvalidNutrients { field, value });
            }
        }
        Ok(Self {
            kcal,
            protein_g,
            carbs_g,
            fat_g,
        })
    }

    /// Energy in kcal per 100 g.
    #[must_use]
    pub const fn kcal(&self) -> f64 {
        self.kcal
    }

    /// Protein in grams per 100 g.
    #[must_use]
    pub const fn protein_g(&self) -> f64 {
        self.protein_g
    }

    /// Available carbohydrates in grams per 100 g.
    #[must_use]
    pub const fn carbs_g(&self) -> f64 {
        self.carbs_g
    }

    /// Total fat in grams per 100 g.
    #[must_use]
    pub const fn fat_g(&self) -> f64 {
        self.fat_g
    }

    /// How the energy from protein, carbs and fat is split, counting 4 kcal
    /// per gram of protein and carbs and 9 per gram of fat. Each share is
    /// of the sum of the three, not of [`Self::kcal`], so the shares add up
    /// to 1. `None` when the sum is 0.
    #[must_use]
    pub fn energy_split(&self) -> Option<EnergySplit> {
        let protein = self.protein_g * KCAL_PER_G_PROTEIN;
        let carbs = self.carbs_g * KCAL_PER_G_CARBS;
        let fat = self.fat_g * KCAL_PER_G_FAT;
        let total = protein + carbs + fat;
        if total == 0.0 {
            return None;
        }
        Some(EnergySplit {
            protein: protein / total,
            carbs: carbs / total,
            fat: fat / total,
        })
    }

    /// Grams of protein per 100 kcal. `None` when [`Self::kcal`] is 0.
    #[must_use]
    pub fn protein_per_100_kcal(&self) -> Option<f64> {
        if self.kcal == 0.0 {
            return None;
        }
        Some(self.protein_g / self.kcal * 100.0)
    }
}

/// Energy per gram of protein, in kcal.
const KCAL_PER_G_PROTEIN: f64 = 4.0;

/// Energy per gram of carbohydrates, in kcal.
const KCAL_PER_G_CARBS: f64 = 4.0;

/// Energy per gram of fat, in kcal.
const KCAL_PER_G_FAT: f64 = 9.0;

/// The shares of energy from protein, carbs and fat, each from 0 to 1, that
/// add up to 1. See [`Nutrients::energy_split`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnergySplit {
    /// The share from protein.
    pub protein: f64,
    /// The share from carbohydrates.
    pub carbs: f64,
    /// The share from fat.
    pub fat: f64,
}

/// One of the values in [`Nutrients`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nutrient {
    /// Energy in kcal.
    Kcal,
    /// Protein in grams.
    Protein,
    /// Available carbohydrates in grams.
    Carbs,
    /// Total fat in grams.
    Fat,
}

impl Nutrient {
    /// The field name, as in [`Nutrients::new`].
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Kcal => "kcal",
            Self::Protein => "protein_g",
            Self::Carbs => "carbs_g",
            Self::Fat => "fat_g",
        }
    }
}

/// A nutrient value that is negative, NaN or infinite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InvalidNutrients {
    /// The field of the first invalid value.
    pub field: Nutrient,
    /// The invalid value itself.
    pub value: f64,
}

impl fmt::Display for InvalidNutrients {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid {}: {} (must be finite and not negative)",
            self.field.as_str(),
            self.value
        )
    }
}

impl std::error::Error for InvalidNutrients {}

/// A food's internal id. Recipes and logs point at foods by this id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FoodId(i64);

impl FoodId {
    /// Wraps a stored id.
    #[must_use]
    pub const fn new(id: i64) -> Self {
        Self(id)
    }

    /// The stored id.
    #[must_use]
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// A food with its names and nutrient values.
#[derive(Debug, Clone, PartialEq)]
pub struct Food {
    /// The internal id.
    pub id: FoodId,
    /// Where the food comes from.
    pub source: FoodSource,
    /// The Swedish name.
    pub name: String,
    /// The English name, if the source has one.
    pub name_en: Option<String>,
    /// Energy and macronutrients per 100 g.
    pub nutrients: Nutrients,
}

/// The longest name of a [`ManualFood`], in characters.
pub const MAX_MANUAL_FOOD_NAME_CHARS: usize = 100;

/// The most kcal per 100 g that a [`ManualFood`] can have.
pub const MAX_MANUAL_FOOD_KCAL: f64 = 900.0;

/// The most grams per 100 g of protein, carbs or fat, alone or together,
/// that a [`ManualFood`] can have.
pub const MAX_MANUAL_FOOD_MACROS_G: f64 = 100.0;

/// How far over [`MAX_MANUAL_FOOD_MACROS_G`] the sum of protein, carbs and
/// fat may be, for rounding in `f64`: `99.4 + 0.2 + 0.4` is
/// `100.00000000000001`.
pub const MANUAL_FOOD_MACROS_TOLERANCE_G: f64 = 1e-6;

/// A food added by hand, with its name and values per 100 g, validated by
/// [`ManualFood::new`].
#[derive(Debug, Clone, PartialEq)]
pub struct ManualFood {
    name: String,
    nutrients: Nutrients,
}

impl ManualFood {
    /// Trims the name and validates it and the values, all per 100 g.
    ///
    /// The name must be 1 to 100 characters after trimming. Kcal must be
    /// from 0 to 900, and protein, carbs and fat each from 0 to 100 g and
    /// together at most 100 g, allowing
    /// [`MANUAL_FOOD_MACROS_TOLERANCE_G`]. Whether kcal agrees with the
    /// macros isn't checked.
    ///
    /// # Errors
    ///
    /// Returns [`ManualFoodErrors`] with every invalid field. The sum is
    /// only checked when protein, carbs and fat are each valid.
    pub fn new(
        name: &str,
        kcal: f64,
        protein_g: f64,
        carbs_g: f64,
        fat_g: f64,
    ) -> Result<Self, ManualFoodErrors> {
        let name = name.trim();
        let name_error = if name.is_empty() {
            Some(ManualFoodNameError::Empty)
        } else if name.chars().count() > MAX_MANUAL_FOOD_NAME_CHARS {
            Some(ManualFoodNameError::TooLong)
        } else {
            None
        };
        let protein_error = ManualFoodValueError::check(protein_g, MAX_MANUAL_FOOD_MACROS_G);
        let carbs_error = ManualFoodValueError::check(carbs_g, MAX_MANUAL_FOOD_MACROS_G);
        let fat_error = ManualFoodValueError::check(fat_g, MAX_MANUAL_FOOD_MACROS_G);
        let macros_valid = protein_error.is_none() && carbs_error.is_none() && fat_error.is_none();
        let errors = ManualFoodErrors {
            name: name_error,
            kcal: ManualFoodValueError::check(kcal, MAX_MANUAL_FOOD_KCAL),
            protein_g: protein_error,
            carbs_g: carbs_error,
            fat_g: fat_error,
            macros_over_limit: macros_valid
                && protein_g + carbs_g + fat_g
                    > MAX_MANUAL_FOOD_MACROS_G + MANUAL_FOOD_MACROS_TOLERANCE_G,
        };
        if errors.is_empty() {
            Ok(Self {
                name: name.to_owned(),
                // `+ 0.0` turns `-0.0` into `0.0`, so it isn't shown as "-0".
                nutrients: Nutrients {
                    kcal: kcal + 0.0,
                    protein_g: protein_g + 0.0,
                    carbs_g: carbs_g + 0.0,
                    fat_g: fat_g + 0.0,
                },
            })
        } else {
            Err(errors)
        }
    }

    /// The trimmed name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The values per 100 g.
    #[must_use]
    pub const fn nutrients(&self) -> &Nutrients {
        &self.nutrients
    }
}

/// Every invalid field of a [`ManualFood`]. `None` or `false` for a field
/// that is valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ManualFoodErrors {
    /// Why the name is invalid.
    pub name: Option<ManualFoodNameError>,
    /// Why kcal is invalid.
    pub kcal: Option<ManualFoodValueError>,
    /// Why protein is invalid.
    pub protein_g: Option<ManualFoodValueError>,
    /// Why carbs are invalid.
    pub carbs_g: Option<ManualFoodValueError>,
    /// Why fat is invalid.
    pub fat_g: Option<ManualFoodValueError>,
    /// Whether protein, carbs and fat together are over
    /// [`MAX_MANUAL_FOOD_MACROS_G`].
    pub macros_over_limit: bool,
}

impl ManualFoodErrors {
    /// Whether no field is invalid.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl fmt::Display for ManualFoodErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut problems = Vec::new();
        match self.name {
            Some(ManualFoodNameError::Empty) => problems.push("name is empty".to_owned()),
            Some(ManualFoodNameError::TooLong) => problems.push(format!(
                "name is over {MAX_MANUAL_FOOD_NAME_CHARS} characters"
            )),
            None => {}
        }
        for (field, error) in [
            (Nutrient::Kcal, self.kcal),
            (Nutrient::Protein, self.protein_g),
            (Nutrient::Carbs, self.carbs_g),
            (Nutrient::Fat, self.fat_g),
        ] {
            if let Some(error) = error {
                problems.push(format!("{} {error}", field.as_str()));
            }
        }
        if self.macros_over_limit {
            problems.push(format!(
                "protein, carbs and fat are over {MAX_MANUAL_FOOD_MACROS_G} g together"
            ));
        }
        write!(f, "invalid manual food: {}", problems.join(", "))
    }
}

impl std::error::Error for ManualFoodErrors {}

/// Why the name of a [`ManualFood`] is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualFoodNameError {
    /// The name is empty after trimming.
    Empty,
    /// The name is longer than [`MAX_MANUAL_FOOD_NAME_CHARS`] after
    /// trimming.
    TooLong,
}

/// Why a value of a [`ManualFood`] is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualFoodValueError {
    /// NaN or infinite.
    NotFinite,
    /// Below 0.
    Negative,
    /// Over the field's limit.
    OverLimit,
}

impl ManualFoodValueError {
    /// Why `value` is invalid for a field from 0 to `max`, if it is.
    fn check(value: f64, max: f64) -> Option<Self> {
        if !value.is_finite() {
            Some(Self::NotFinite)
        } else if value < 0.0 {
            Some(Self::Negative)
        } else if value > max {
            Some(Self::OverLimit)
        } else {
            None
        }
    }
}

impl fmt::Display for ManualFoodValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFinite => "is not finite",
            Self::Negative => "is negative",
            Self::OverLimit => "is over its limit",
        })
    }
}

/// Sorts foods by their Swedish name in Swedish alphabetical order.
///
/// Names are compared without case. `å`, `ä` and `ö` are letters of their
/// own after `z`, in that order. Other accented letters sort as their base
/// letter: `é` and `è` as `e`, so "Friséesallat" sorts with "Frisee…", not
/// after "Frisz…". Names that are equal this way are ordered by their
/// lowercased name, then by id.
pub fn sort_by_name(foods: &mut [Food]) {
    foods.sort_by_cached_key(|food| {
        let name = food.name.to_lowercase();
        (
            name.chars().map(swedish_order).collect::<Vec<u32>>(),
            name,
            food.id.get(),
        )
    });
}

/// The sort key of a lowercase character in Swedish order.
///
/// Characters up to `z` keep their code point, `å`, `ä` and `ö` follow `z`,
/// and other characters after `z` are moved up to make room for them.
fn swedish_order(c: char) -> u32 {
    const AFTER_Z: u32 = 'z' as u32 + 1;
    let c = match c {
        'å' => return AFTER_Z,
        'ä' => return AFTER_Z + 1,
        'ö' => return AFTER_Z + 2,
        'à' | 'á' | 'â' | 'ã' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    };
    let code = u32::from(c);
    if code < AFTER_Z { code } else { code + 3 }
}

/// The shortest word, in characters, that a search uses.
const MIN_SEARCH_WORD_CHARS: usize = 3;

/// The fewest characters, in a word of a food name, that must come before the
/// first search word for the word to end with it as a compound.
const MIN_COMPOUND_PREFIX_CHARS: usize = 2;

/// The most distinct words that a search uses.
const MAX_SEARCH_WORDS: usize = 10;

/// Splits a search query into its words, on any whitespace.
///
/// NUL characters are removed first, so "mjö\0lk" gives "mjölk". Words
/// shorter than 3 characters are dropped, and so are repeated words,
/// compared without case: the first spelling is kept. At most the first 10
/// distinct words are returned.
#[must_use]
pub fn search_words(query: &str) -> Vec<String> {
    let query = query.replace('\0', "");
    let mut words: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for word in query
        .split_whitespace()
        .filter(|word| word.chars().count() >= MIN_SEARCH_WORD_CHARS)
    {
        if words.len() == MAX_SEARCH_WORDS {
            break;
        }
        let lower = word.to_lowercase();
        if !seen.contains(&lower) {
            seen.push(lower);
            words.push(word.to_owned());
        }
    }
    words
}

/// Sorts the foods that matched a search for `words` by how well their names
/// match, and keeps the first `limit`.
///
/// The groups, best first, compared without case:
///
/// 1. The first word of the Swedish name is the first search word: "Mjölk
///    fett 3%" for "mjölk".
/// 2. The first word of the Swedish name ends with the first search word:
///    "Lättmjölk" for "mjölk".
/// 3. The Swedish name starts with the first search word: "Mjölkchoklad" for
///    "mjölk".
/// 4. A later word of the Swedish name starts or ends with the first search
///    word: "Choklad mjölkfri" or "Färskost m. filmjölk" for "mjölk".
/// 5. The Swedish name contains all the search words: "Kokosmjölkdryck" for
///    "mjölk".
/// 6. The rest, such as foods that match only in their English name.
///
/// In a Swedish compound the last part names the food ("vetemjöl" is a mjöl,
/// "mjölkchoklad" is a choklad), so group 2 comes before group 3. A word
/// ends with the search word only if at least `MIN_COMPOUND_PREFIX_CHARS`
/// (2) characters come before it: "Råris" ends with "ris", but "Gris"
/// doesn't.
///
/// Within a group, shorter Swedish names come first, then alphabetical
/// order, then lower ids. Words in a name are separated by whitespace or
/// punctuation.
///
/// "Alphabetical" compares the lowercased names by Unicode code point, not
/// in Swedish order: `ä` sorts before `å`, where the Swedish alphabet has
/// `å ä ö`. It is only the last tie-breaker before the id.
///
/// With no search words every food falls in group 5, so only length, name
/// and id decide the order. Callers are expected to pass the non-empty
/// result of [`search_words`].
#[must_use]
pub fn rank(mut foods: Vec<Food>, words: &[String], limit: usize) -> Vec<Food> {
    if limit == 0 {
        return Vec::new();
    }
    let words: Vec<String> = words.iter().map(|word| word.to_lowercase()).collect();
    foods.sort_by_cached_key(|food| {
        let name = food.name.to_lowercase();
        (
            match_group(&name, &words),
            name.chars().count(),
            name,
            food.id.get(),
        )
    });
    foods.truncate(limit);
    foods
}

/// The ranking group of a lowercased name for lowercased search words.
fn match_group(name: &str, words: &[String]) -> u8 {
    if let Some(first) = words.first() {
        let first = first.as_str();
        let rest = name.strip_prefix(first);
        if rest.is_some_and(|rest| rest.chars().next().is_none_or(is_word_separator)) {
            return 1;
        }
        let mut name_words = name.split(is_word_separator);
        if name_words
            .next()
            .is_some_and(|word| ends_compound(word, first))
        {
            return 2;
        }
        if rest.is_some() {
            return 3;
        }
        if name_words.any(|word| ends_compound(word, first)) {
            return 4;
        }
        let mut previous = None;
        for (index, c) in name.char_indices() {
            if previous.is_some_and(is_word_separator) && name[index..].starts_with(first) {
                return 4;
            }
            previous = Some(c);
        }
    }
    if words.iter().all(|word| name.contains(word.as_str())) {
        5
    } else {
        6
    }
}

/// Whether `word` ends with `query`, with at least
/// [`MIN_COMPOUND_PREFIX_CHARS`] characters before it.
fn ends_compound(word: &str, query: &str) -> bool {
    word.strip_suffix(query)
        .is_some_and(|before| before.chars().count() >= MIN_COMPOUND_PREFIX_CHARS)
}

/// Whether a character separates words in a food name.
fn is_word_separator(c: char) -> bool {
    !c.is_alphanumeric()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(field: Nutrient, value: f64) -> Result<Nutrients, InvalidNutrients> {
        let mut values = [1.0, 2.0, 3.0, 4.0];
        let index = match field {
            Nutrient::Kcal => 0,
            Nutrient::Protein => 1,
            Nutrient::Carbs => 2,
            Nutrient::Fat => 3,
        };
        values[index] = value;
        Nutrients::new(values[0], values[1], values[2], values[3])
    }

    const FIELDS: [Nutrient; 4] = [
        Nutrient::Kcal,
        Nutrient::Protein,
        Nutrient::Carbs,
        Nutrient::Fat,
    ];

    #[test]
    fn nutrients_accept_positive_values() {
        let n = Nutrients::new(52.0, 0.3, 11.4, 0.2).unwrap();
        assert_eq!(n.kcal(), 52.0);
        assert_eq!(n.protein_g(), 0.3);
        assert_eq!(n.carbs_g(), 11.4);
        assert_eq!(n.fat_g(), 0.2);
    }

    #[test]
    fn nutrients_accept_zero() {
        let n = Nutrients::new(0.0, 0.0, 0.0, 0.0).unwrap();
        assert_eq!(n.kcal(), 0.0);
        for field in FIELDS {
            assert!(with(field, 0.0).is_ok(), "{field:?}");
        }
    }

    #[test]
    fn nutrients_accept_negative_zero() {
        for field in FIELDS {
            assert!(with(field, -0.0).is_ok(), "{field:?}");
        }
    }

    #[test]
    fn nutrients_reject_negative_values() {
        for field in FIELDS {
            assert_eq!(
                with(field, -0.1),
                Err(InvalidNutrients { field, value: -0.1 })
            );
        }
    }

    #[test]
    fn nutrients_reject_nan() {
        for field in FIELDS {
            let err = with(field, f64::NAN).unwrap_err();
            assert_eq!(err.field, field);
            assert!(err.value.is_nan());
        }
    }

    #[test]
    fn nutrients_reject_infinite_values() {
        for field in FIELDS {
            for value in [f64::INFINITY, f64::NEG_INFINITY] {
                assert_eq!(with(field, value), Err(InvalidNutrients { field, value }));
            }
        }
    }

    #[test]
    fn invalid_nutrients_names_the_field() {
        let err = with(Nutrient::Carbs, -1.5).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid carbs_g: -1.5 (must be finite and not negative)"
        );
    }

    #[test]
    fn food_source_round_trips_through_text() {
        let source = FoodSource::Livsmedelsverket;
        assert_eq!(source.as_str(), "livsmedelsverket");
        assert_eq!(source.as_str().parse::<FoodSource>(), Ok(source));
        assert_eq!(source.to_string(), "livsmedelsverket");
    }

    #[test]
    fn manual_food_source_round_trips_through_text() {
        let source = FoodSource::Manual;
        assert_eq!(source.as_str(), "manual");
        assert_eq!(source.as_str().parse::<FoodSource>(), Ok(source));
        assert_eq!(source.to_string(), "manual");
    }

    #[test]
    fn food_source_rejects_unknown_text() {
        for text in ["", "Livsmedelsverket", "Manual", "open_food_facts"] {
            assert_eq!(
                text.parse::<FoodSource>(),
                Err(UnknownFoodSource(text.to_owned()))
            );
        }
    }

    fn manual(kcal: f64, protein_g: f64, carbs_g: f64, fat_g: f64) -> ManualFoodErrors {
        ManualFood::new("Proteinbar", kcal, protein_g, carbs_g, fat_g).unwrap_err()
    }

    #[test]
    fn manual_food_trims_the_name_and_keeps_the_values() {
        let food = ManualFood::new("  Proteinbar choklad \t", 350.0, 30.0, 40.0, 10.5).unwrap();
        assert_eq!(food.name(), "Proteinbar choklad");
        assert_eq!(
            *food.nutrients(),
            Nutrients::new(350.0, 30.0, 40.0, 10.5).unwrap()
        );
    }

    #[test]
    fn manual_food_rejects_an_empty_name() {
        for name in ["", "   ", "\t\n"] {
            let errors = ManualFood::new(name, 1.0, 1.0, 1.0, 1.0).unwrap_err();
            assert_eq!(
                errors,
                ManualFoodErrors {
                    name: Some(ManualFoodNameError::Empty),
                    ..ManualFoodErrors::default()
                },
                "{name:?}"
            );
        }
    }

    #[test]
    fn manual_food_counts_the_name_in_characters() {
        // 100 "ä" are 200 bytes but 100 characters.
        let name = "ä".repeat(100);
        assert_eq!(
            ManualFood::new(&format!(" {name} "), 1.0, 1.0, 1.0, 1.0)
                .unwrap()
                .name(),
            name
        );
        let errors = ManualFood::new(&"ä".repeat(101), 1.0, 1.0, 1.0, 1.0).unwrap_err();
        assert_eq!(errors.name, Some(ManualFoodNameError::TooLong));
    }

    #[test]
    fn manual_food_accepts_zero_and_the_limits() {
        assert!(ManualFood::new("Vatten", 0.0, 0.0, 0.0, 0.0).is_ok());
        assert!(ManualFood::new("Olja", 900.0, 0.0, 0.0, 100.0).is_ok());
        assert!(ManualFood::new("Socker", 400.0, 0.0, 100.0, 0.0).is_ok());
        assert!(ManualFood::new("Protein", 400.0, 100.0, 0.0, 0.0).is_ok());
        assert!(ManualFood::new("Mix", 500.0, 50.0, 25.0, 25.0).is_ok());
    }

    #[test]
    fn manual_food_accepts_a_sum_of_100_g_with_rounding() {
        let (protein_g, carbs_g, fat_g) = (99.4, 0.2, 0.4);
        assert!(protein_g + carbs_g + fat_g > MAX_MANUAL_FOOD_MACROS_G);
        assert!(ManualFood::new("Ost", 400.0, protein_g, carbs_g, fat_g).is_ok());
        assert!(ManualFood::new("Smör", 740.0, fat_g, carbs_g, protein_g).is_ok());
    }

    #[test]
    fn manual_food_rejects_values_over_their_limit() {
        assert_eq!(
            manual(900.1, 1.0, 1.0, 1.0).kcal,
            Some(ManualFoodValueError::OverLimit)
        );
        assert_eq!(
            manual(1.0, 100.1, 0.0, 0.0).protein_g,
            Some(ManualFoodValueError::OverLimit)
        );
        assert_eq!(
            manual(1.0, 0.0, 100.1, 0.0).carbs_g,
            Some(ManualFoodValueError::OverLimit)
        );
        assert_eq!(
            manual(1.0, 0.0, 0.0, 100.1).fat_g,
            Some(ManualFoodValueError::OverLimit)
        );
    }

    #[test]
    fn manual_food_rejects_macros_over_100_g_together() {
        assert_eq!(
            manual(500.0, 40.0, 40.0, 20.1),
            ManualFoodErrors {
                macros_over_limit: true,
                ..ManualFoodErrors::default()
            }
        );
        assert!(manual(500.0, 50.0, 50.0, 0.001).macros_over_limit);
    }

    #[test]
    fn manual_food_rejects_negative_values() {
        let errors = manual(-1.0, -0.1, -0.1, -0.1);
        assert_eq!(errors.kcal, Some(ManualFoodValueError::Negative));
        assert_eq!(errors.protein_g, Some(ManualFoodValueError::Negative));
        assert_eq!(errors.carbs_g, Some(ManualFoodValueError::Negative));
        assert_eq!(errors.fat_g, Some(ManualFoodValueError::Negative));
    }

    #[test]
    fn manual_food_stores_negative_zero_as_positive_zero() {
        let food = ManualFood::new("Noll", -0.0, -0.0, -0.0, -0.0).unwrap();
        let n = food.nutrients();
        for value in [n.kcal(), n.protein_g(), n.carbs_g(), n.fat_g()] {
            assert_eq!(value, 0.0);
            assert!(value.is_sign_positive());
        }
    }

    #[test]
    fn manual_food_rejects_non_finite_values() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let errors = manual(value, value, value, value);
            assert_eq!(
                errors.kcal,
                Some(ManualFoodValueError::NotFinite),
                "{value}"
            );
            assert_eq!(
                errors.protein_g,
                Some(ManualFoodValueError::NotFinite),
                "{value}"
            );
            assert_eq!(
                errors.carbs_g,
                Some(ManualFoodValueError::NotFinite),
                "{value}"
            );
            assert_eq!(
                errors.fat_g,
                Some(ManualFoodValueError::NotFinite),
                "{value}"
            );
            assert!(!errors.macros_over_limit, "{value}");
        }
    }

    #[test]
    fn manual_food_lists_every_invalid_field() {
        let errors = ManualFood::new(" ", 1000.0, -1.0, f64::NAN, 101.0).unwrap_err();
        assert_eq!(
            errors,
            ManualFoodErrors {
                name: Some(ManualFoodNameError::Empty),
                kcal: Some(ManualFoodValueError::OverLimit),
                protein_g: Some(ManualFoodValueError::Negative),
                carbs_g: Some(ManualFoodValueError::NotFinite),
                fat_g: Some(ManualFoodValueError::OverLimit),
                macros_over_limit: false,
            }
        );
        assert_eq!(
            errors.to_string(),
            "invalid manual food: name is empty, kcal is over its limit, \
             protein_g is negative, carbs_g is not finite, fat_g is over its limit"
        );

        let errors = ManualFood::new(&"x".repeat(101), 1000.0, 60.0, 60.0, 0.0).unwrap_err();
        assert_eq!(
            errors,
            ManualFoodErrors {
                name: Some(ManualFoodNameError::TooLong),
                kcal: Some(ManualFoodValueError::OverLimit),
                macros_over_limit: true,
                ..ManualFoodErrors::default()
            }
        );
    }

    #[test]
    fn food_id_round_trips() {
        assert_eq!(FoodId::new(42).get(), 42);
    }

    #[test]
    fn search_words_split_on_any_whitespace() {
        assert_eq!(
            search_words(" mjölk\tfett\n 3%berikad  "),
            ["mjölk", "fett", "3%berikad"]
        );
    }

    #[test]
    fn search_words_drop_words_under_three_characters() {
        assert_eq!(search_words("te ägg ål fil x"), ["ägg", "fil"]);
    }

    #[test]
    fn search_words_count_characters_not_bytes() {
        // "ål" is 3 bytes but 2 characters; "ägg" is 4 bytes and 3 characters.
        assert_eq!(search_words("ål"), Vec::<String>::new());
        assert_eq!(search_words("ägg"), ["ägg"]);
        assert_eq!(search_words("ÅÄÖ"), ["ÅÄÖ"]);
    }

    #[test]
    fn search_words_are_empty_for_empty_and_short_input() {
        for query in ["", "   ", "\t\n", "te", "ål ok a"] {
            assert!(search_words(query).is_empty(), "{query:?}");
        }
    }

    #[test]
    fn search_words_remove_nul() {
        assert_eq!(search_words("mjö\0lk"), ["mjölk"]);
        assert_eq!(search_words("ab\0"), Vec::<String>::new());
        assert_eq!(search_words("\0ägg\0 fil"), ["ägg", "fil"]);
    }

    #[test]
    fn search_words_drop_repeated_words_without_case() {
        assert_eq!(search_words("Mjölk mjölk MJÖLK"), ["Mjölk"]);
        assert_eq!(search_words("ägg fil ÄGG"), ["ägg", "fil"]);
    }

    #[test]
    fn search_words_keep_the_first_ten_distinct_words() {
        let query = "aaa bbb aaa ccc ddd eee fff ggg hhh iii jjj kkk lll";
        assert_eq!(
            search_words(query),
            [
                "aaa", "bbb", "ccc", "ddd", "eee", "fff", "ggg", "hhh", "iii", "jjj"
            ]
        );
        assert_eq!(search_words(&"mjölk ".repeat(3000)), ["mjölk"]);
    }

    fn food(id: i64, name: &str, name_en: Option<&str>) -> Food {
        Food {
            id: FoodId::new(id),
            source: FoodSource::Livsmedelsverket,
            name: name.to_owned(),
            name_en: name_en.map(str::to_owned),
            nutrients: Nutrients::new(0.0, 0.0, 0.0, 0.0).unwrap(),
        }
    }

    fn ranked_names(foods: Vec<Food>, query: &str, limit: usize) -> Vec<String> {
        rank(foods, &search_words(query), limit)
            .into_iter()
            .map(|food| food.name)
            .collect()
    }

    fn group(name: &str, query: &str) -> u8 {
        let words: Vec<String> = search_words(query)
            .iter()
            .map(|word| word.to_lowercase())
            .collect();
        match_group(&name.to_lowercase(), &words)
    }

    #[test]
    fn rank_orders_the_six_groups() {
        let foods = vec![
            food(1, "Kakao pulver", Some("Cocoa powder milk")),
            food(2, "Kokosmjölkdryck", None),
            food(3, "Färskost m. filmjölk", None),
            food(4, "Choklad mjölkfri", None),
            food(5, "Choklad mjölk", None),
            food(6, "Mjölkchoklad", None),
            food(7, "Standardmjölk", None),
            food(8, "Lättmjölk", None),
            food(9, "Mjölk fett 3% berikad", None),
        ];
        // Groups 1, 2, 2, 3, 4, 4, 4, 5 and 6. The group decides before the
        // length: "Standardmjölk" is longer than "Mjölkchoklad", and
        // "Färskost m. filmjölk" is longer than "Kokosmjölkdryck".
        assert_eq!(
            ranked_names(foods, "mjölk", 10),
            [
                "Mjölk fett 3% berikad",
                "Lättmjölk",
                "Standardmjölk",
                "Mjölkchoklad",
                "Choklad mjölk",
                "Choklad mjölkfri",
                "Färskost m. filmjölk",
                "Kokosmjölkdryck",
                "Kakao pulver",
            ]
        );
    }

    #[test]
    fn rank_needs_two_characters_before_a_compound_ending() {
        // "Råris" has exactly 2 characters before "ris"; "Åris" and "Gris"
        // have 1. "Å" is 2 bytes, so counting bytes would let "Åris" in.
        assert_eq!(group("Rågmjöl", "mjöl"), 2);
        assert_eq!(group("Råris", "ris"), 2);
        assert_eq!(group("Åris", "ris"), 5);
        assert_eq!(group("Gris bog rå", "ris"), 5);
        assert_eq!(group("Bröd gris", "ris"), 5);

        let foods = vec![
            food(1, "Gris bog rå", None),
            food(2, "Ris", None),
            food(3, "Havreris kokt", None),
            food(4, "Gris", None),
        ];
        assert_eq!(
            ranked_names(foods, "ris", 10),
            ["Ris", "Havreris kokt", "Gris", "Gris bog rå"]
        );
    }

    #[test]
    fn rank_puts_a_first_word_equal_to_the_search_word_before_a_compound() {
        assert_eq!(group("Mjöl", "mjöl"), 1);
        assert_eq!(group("Mjölmjöl", "mjöl"), 2);
        assert_eq!(group("Vetemjöl", "mjöl"), 2);
    }

    #[test]
    fn rank_puts_a_later_word_ending_with_the_search_word_with_one_starting_with_it() {
        assert_eq!(group("Bröd rågmjöl", "mjöl"), 4);
        assert_eq!(group("Bröd mjölig", "mjöl"), 4);
        assert_eq!(group("Bröd, vetemjöl", "mjöl"), 4);

        let foods = vec![
            food(1, "Kaka mjölad", None),
            food(2, "Kaka rismjöl", None),
            food(3, "Kakaomjölk", None),
        ];
        // Both later-word matches are in group 4, ordered by length; the
        // contains-only "Kakaomjölk" is in group 5.
        assert_eq!(
            ranked_names(foods, "mjöl", 10),
            ["Kaka mjölad", "Kaka rismjöl", "Kakaomjölk"]
        );
    }

    #[test]
    fn rank_ends_a_compound_first_word_at_punctuation() {
        assert_eq!(group("Vetemjöl, fullkorn", "mjöl"), 2);
        assert_eq!(group("Vetemjöl(fullkorn)", "mjöl"), 2);
        assert_eq!(group("Vetemjöl/rågmjöl", "mjöl"), 2);

        let foods = vec![
            food(1, "Mjölblandning", None),
            food(2, "Vetemjöl, fullkorn", None),
        ];
        assert_eq!(
            ranked_names(foods, "mjöl", 10),
            ["Vetemjöl, fullkorn", "Mjölblandning"]
        );
    }

    #[test]
    fn rank_puts_a_word_found_only_in_the_english_name_last() {
        let foods = vec![
            food(1, "Kokosmjölkdryck", Some("Coconut milk drink vitamin")),
            food(2, "Kokosmjölkdryck vitamin", None),
        ];
        // Both Swedish names contain "mjölk" only inside a word. Food 2 has
        // both words in its Swedish name; food 1 has "vitamin" only in its
        // English name, so it comes last although its Swedish name is
        // shorter.
        assert_eq!(
            ranked_names(foods, "mjölk vitamin", 10),
            ["Kokosmjölkdryck vitamin", "Kokosmjölkdryck"]
        );
    }

    #[test]
    fn rank_breaks_ties_by_length_then_name_then_id() {
        let foods = vec![
            food(4, "Mjölk b", None),
            food(3, "Mjölk a", None),
            food(5, "Mjölk", None),
            food(2, "Mjölk aa", None),
            food(1, "Mjölk a", None),
        ];
        assert_eq!(
            rank(foods, &search_words("mjölk"), 10)
                .into_iter()
                .map(|f| f.id.get())
                .collect::<Vec<_>>(),
            [5, 1, 3, 4, 2]
        );
    }

    #[test]
    fn rank_counts_length_in_characters() {
        // "Ååågräs" is 7 characters and 11 bytes; "Abcdegräs" is 9
        // characters and 10 bytes. Counted in bytes, or sorted by name,
        // "Abcdegräs" would come first.
        let foods = vec![food(1, "Abcdegräs", None), food(2, "Ååågräs", None)];
        assert_eq!(ranked_names(foods, "gräs", 10), ["Ååågräs", "Abcdegräs"]);
    }

    #[test]
    fn rank_ignores_case_for_non_ascii_letters() {
        let foods = vec![
            food(1, "Kokt åkerbär", None),
            food(2, "ÅKERBÄR", None),
            food(3, "Åkerbärssylt", None),
        ];
        assert_eq!(
            ranked_names(foods, "åKERbär", 10),
            ["ÅKERBÄR", "Åkerbärssylt", "Kokt åkerbär"]
        );
    }

    #[test]
    fn rank_starts_words_after_spaces_and_punctuation() {
        let foods = vec![
            food(1, "Bröd, fullkorn", None),
            food(2, "Gröt (fullkorn)", None),
            food(3, "Råg/fullkorn", None),
            food(4, "Vete-fullkorn", None),
            food(5, "Halvfullkorn", None),
        ];
        // Group 2 for "Halvfullkorn", whose first word ends with "fullkorn";
        // group 4 for the other four, ordered by length, then name.
        assert_eq!(
            ranked_names(foods, "fullkorn", 10),
            [
                "Halvfullkorn",
                "Råg/fullkorn",
                "Vete-fullkorn",
                "Bröd, fullkorn",
                "Gröt (fullkorn)",
            ]
        );
    }

    #[test]
    fn rank_treats_punctuation_after_the_first_word_as_a_word_end() {
        let foods = vec![
            food(1, "Mjölkchoklad", None),
            food(2, "Mjölk, mellan", None),
        ];
        assert_eq!(
            ranked_names(foods, "mjölk", 10),
            ["Mjölk, mellan", "Mjölkchoklad"]
        );
    }

    #[test]
    fn rank_cuts_the_list_to_the_limit() {
        let foods = vec![
            food(1, "Mjölk lång namn", None),
            food(2, "Mjölk", None),
            food(3, "Mjölk kort", None),
        ];
        assert_eq!(ranked_names(foods, "mjölk", 2), ["Mjölk", "Mjölk kort"]);
    }

    #[test]
    fn rank_with_limit_zero_is_empty() {
        let foods = vec![food(1, "Mjölk", None)];
        assert_eq!(rank(foods, &search_words("mjölk"), 0), Vec::new());
    }

    fn sorted_names(names: &[&str]) -> Vec<String> {
        let mut foods: Vec<Food> = names
            .iter()
            .zip(1..)
            .map(|(name, id)| food(id, name, None))
            .collect();
        sort_by_name(&mut foods);
        foods.into_iter().map(|food| food.name).collect()
    }

    #[test]
    fn sort_by_name_puts_a_ring_a_umlaut_o_umlaut_after_z_in_that_order() {
        assert_eq!(
            sorted_names(&["Ört", "Ägg", "Ål", "Zucchini", "Ost", "Aubergine"]),
            ["Aubergine", "Ost", "Zucchini", "Ål", "Ägg", "Ört"]
        );
        assert_eq!(
            sorted_names(&["Blöt", "Blät", "Blåt", "Blzt"]),
            ["Blzt", "Blåt", "Blät", "Blöt"]
        );
    }

    #[test]
    fn sort_by_name_ignores_case() {
        assert_eq!(
            sorted_names(&["ägg", "Banan", "ÅL", "apelsin", "Ört", "äpple"]),
            ["apelsin", "Banan", "ÅL", "ägg", "äpple", "Ört"]
        );
    }

    #[test]
    fn sort_by_name_sorts_other_accented_letters_as_their_base_letter() {
        assert_eq!(
            sorted_names(&["Frisz", "Friséesallat", "Frisea", "Friseg"]),
            ["Frisea", "Friséesallat", "Friseg", "Frisz"]
        );
        assert_eq!(
            sorted_names(&["Crème fraiche", "Crema", "Cremf"]),
            ["Crema", "Crème fraiche", "Cremf"]
        );
        assert_eq!(sorted_names(&["Müsli", "Mz", "Mt"]), ["Mt", "Müsli", "Mz"]);
    }

    #[test]
    fn sort_by_name_breaks_ties_by_lowercased_name_then_id() {
        let mut foods = vec![
            food(3, "Ost", None),
            food(4, "Ostë", None),
            food(1, "OST", None),
            food(2, "Oste", None),
        ];
        sort_by_name(&mut foods);
        // "Oste" and "Ostë" have the same key; "oste" comes before "ostë" by
        // code point. "Ost" and "OST" are equal without case, so the id
        // decides.
        assert_eq!(
            foods.iter().map(|f| f.id.get()).collect::<Vec<_>>(),
            [1, 3, 2, 4]
        );
    }

    #[test]
    fn sort_by_name_keeps_characters_after_z_after_o_umlaut() {
        assert_eq!(sorted_names(&["A{", "Aö", "Az"]), ["Az", "Aö", "A{"]);
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn energy_split_weighs_fat_at_nine_kcal_per_gram() {
        // 10 g protein = 40 kcal, 20 g carbs = 80 kcal, 4 g fat = 36 kcal;
        // 156 kcal in all. The stated kcal is not used.
        let split = Nutrients::new(999.0, 10.0, 20.0, 4.0)
            .unwrap()
            .energy_split()
            .unwrap();
        assert_close(split.protein, 40.0 / 156.0);
        assert_close(split.carbs, 80.0 / 156.0);
        assert_close(split.fat, 36.0 / 156.0);
        assert_close(split.protein + split.carbs + split.fat, 1.0);
    }

    #[test]
    fn energy_split_with_only_fat_is_all_fat() {
        let split = Nutrients::new(884.0, 0.0, 0.0, 100.0)
            .unwrap()
            .energy_split()
            .unwrap();
        assert_eq!(
            split,
            EnergySplit {
                protein: 0.0,
                carbs: 0.0,
                fat: 1.0
            }
        );
    }

    #[test]
    fn energy_split_is_none_when_the_sum_is_zero() {
        assert_eq!(
            Nutrients::new(0.0, 0.0, 0.0, 0.0).unwrap().energy_split(),
            None
        );
        assert_eq!(
            Nutrients::new(20.0, 0.0, 0.0, 0.0).unwrap().energy_split(),
            None
        );
        assert_eq!(
            Nutrients::new(0.0, -0.0, 0.0, -0.0).unwrap().energy_split(),
            None
        );
    }

    #[test]
    fn protein_per_100_kcal_divides_by_the_stated_kcal() {
        let n = Nutrients::new(200.0, 25.0, 0.0, 0.0).unwrap();
        assert_close(n.protein_per_100_kcal().unwrap(), 12.5);
        let n = Nutrients::new(50.0, 0.0, 12.0, 0.0).unwrap();
        assert_eq!(n.protein_per_100_kcal(), Some(0.0));
    }

    #[test]
    fn protein_per_100_kcal_is_none_when_kcal_is_zero() {
        assert_eq!(
            Nutrients::new(0.0, 5.0, 0.0, 0.0)
                .unwrap()
                .protein_per_100_kcal(),
            None
        );
        assert_eq!(
            Nutrients::new(-0.0, 0.0, 0.0, 0.0)
                .unwrap()
                .protein_per_100_kcal(),
            None
        );
    }
}
