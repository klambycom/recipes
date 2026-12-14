//! Foods and their nutrient values.

use std::fmt;
use std::str::FromStr;

/// Where a food comes from. Stored as text, see [`FoodSource::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FoodSource {
    /// Livsmedelsverket's food composition database (Livsmedelsdatabasen).
    Livsmedelsverket,
}

impl FoodSource {
    /// The text stored in the database for this source.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Livsmedelsverket => "livsmedelsverket",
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

/// The shortest word, in characters, that a search uses.
const MIN_SEARCH_WORD_CHARS: usize = 3;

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
/// 1. The first word of the Swedish name is the first search word.
/// 2. The Swedish name starts with the first search word.
/// 3. A word in the Swedish name starts with the first search word.
/// 4. The Swedish name contains all the search words.
/// 5. The rest.
///
/// Within a group, shorter Swedish names come first, then alphabetical
/// order, then lower ids. Words in a name are separated by whitespace or
/// punctuation.
///
/// "Alphabetical" compares the lowercased names by Unicode code point, not
/// in Swedish order: `ä` sorts before `å`, where the Swedish alphabet has
/// `å ä ö`. It is only the last tie-breaker before the id.
///
/// With no search words every food falls in group 4, so only length, name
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
        if let Some(rest) = name.strip_prefix(first.as_str()) {
            return if rest.chars().next().is_none_or(is_word_separator) {
                1
            } else {
                2
            };
        }
        let mut previous = None;
        for (index, c) in name.char_indices() {
            if previous.is_some_and(is_word_separator) && name[index..].starts_with(first.as_str())
            {
                return 3;
            }
            previous = Some(c);
        }
    }
    if words.iter().all(|word| name.contains(word.as_str())) {
        4
    } else {
        5
    }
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
    fn food_source_rejects_unknown_text() {
        for text in ["", "Livsmedelsverket", "open_food_facts"] {
            assert_eq!(
                text.parse::<FoodSource>(),
                Err(UnknownFoodSource(text.to_owned()))
            );
        }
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

    #[test]
    fn rank_orders_the_five_groups() {
        let foods = vec![
            food(1, "Kakao pulver", Some("Cocoa powder milk")),
            food(2, "Choklad mjölk", None),
            food(3, "Choklad mjölkfri", None),
            food(4, "Lättmjölk", None),
            food(5, "Mjölkchoklad", None),
            food(6, "Mjölk fett 3% berikad", None),
        ];
        // "Lättmjölk" and the English-only match have no word starting with
        // "mjölk", so they fall to groups 4 and 5.
        assert_eq!(
            ranked_names(foods, "mjölk", 10),
            [
                "Mjölk fett 3% berikad",
                "Mjölkchoklad",
                "Choklad mjölk",
                "Choklad mjölkfri",
                "Lättmjölk",
                "Kakao pulver",
            ]
        );
    }

    #[test]
    fn rank_puts_a_word_found_only_in_the_english_name_last() {
        let foods = vec![
            food(1, "Lättmjölk", Some("Milk low fat vitamin")),
            food(2, "Lättmjölk vitamin", None),
        ];
        // Neither Swedish name has a word starting with "mjölk". Food 2 has
        // both words in its Swedish name; food 1 has "vitamin" only in its
        // English name, so it comes last although its Swedish name is
        // shorter.
        assert_eq!(
            ranked_names(foods, "mjölk vitamin", 10),
            ["Lättmjölk vitamin", "Lättmjölk"]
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
        // Groups 3 for the first four (ordered by length, then name), group 4
        // for "Halvfullkorn".
        assert_eq!(
            ranked_names(foods, "fullkorn", 10),
            [
                "Råg/fullkorn",
                "Vete-fullkorn",
                "Bröd, fullkorn",
                "Gröt (fullkorn)",
                "Halvfullkorn",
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
}
