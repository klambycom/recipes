//! Recipes: templates with a name, servings, ingredients and steps.
//!
//! The constructors trim and validate their input, so every value in a
//! [`RecipeDraft`] or a [`Recipe`] is valid.

use std::fmt;

use crate::food::{Food, FoodId, Nutrients};

/// A recipe's internal id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RecipeId(i64);

impl RecipeId {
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

/// A batch's internal id: one cook of a recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BatchId(i64);

impl BatchId {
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

/// A recipe's name: trimmed and not empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeName(String);

impl RecipeName {
    /// Trims the name.
    ///
    /// # Errors
    ///
    /// Returns [`RecipeError::EmptyName`] if the name is empty after
    /// trimming.
    pub fn new(name: &str) -> Result<Self, RecipeError> {
        non_empty(name).map(Self).ok_or(RecipeError::EmptyName)
    }

    /// The trimmed name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A recipe's free-text description: trimmed and not empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Description(String);

impl Description {
    /// Trims the description. An empty description gives `None`.
    #[must_use]
    pub fn new(description: &str) -> Option<Self> {
        non_empty(description).map(Self)
    }

    /// The trimmed description.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How many servings a recipe makes: at least 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Servings(u32);

impl Servings {
    /// Validates the number of servings.
    ///
    /// # Errors
    ///
    /// Returns [`RecipeError::ZeroServings`] if `servings` is 0.
    pub const fn new(servings: u32) -> Result<Self, RecipeError> {
        if servings == 0 {
            Err(RecipeError::ZeroServings)
        } else {
            Ok(Self(servings))
        }
    }

    /// The number of servings, at least 1.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// The URL a recipe comes from: trimmed, and starting with `http://` or
/// `https://`. It isn't parsed further.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceUrl(String);

impl SourceUrl {
    /// Trims the URL and checks its scheme. The scheme is compared without
    /// ASCII case, so `HTTPS://` is accepted too.
    ///
    /// # Errors
    ///
    /// Returns [`RecipeError::InvalidSourceUrl`] if the trimmed URL doesn't
    /// start with `http://` or `https://`.
    pub fn new(url: &str) -> Result<Self, RecipeError> {
        let url = url.trim();
        let has_prefix = |prefix: &str| {
            url.get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        };
        if has_prefix("http://") || has_prefix("https://") {
            Ok(Self(url.to_owned()))
        } else {
            Err(RecipeError::InvalidSourceUrl(url.to_owned()))
        }
    }

    /// The trimmed URL.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A key for telling whether two source URLs point to the same page.
    ///
    /// The scheme, any `user@` part, a leading `www.`, one trailing `/` in the
    /// path and `utm_*` query parameters are dropped, and the host is
    /// lowercased. The path keeps its case, and other query parameters are
    /// kept in order. The fragment is dropped too, unless it starts with `#/`
    /// or `#!`: some sites route through the fragment, so such a fragment is
    /// kept as written. Works on loose URLs too, as plain text.
    #[must_use]
    pub fn comparison_key(&self) -> String {
        let url = self.0.as_str();
        let rest = url.find("://").map_or(url, |i| &url[i + 3..]);
        let (rest, fragment) = rest.find('#').map_or((rest, ""), |i| rest.split_at(i));
        let fragment = if fragment.starts_with("#/") || fragment.starts_with("#!") {
            fragment
        } else {
            ""
        };
        let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, path) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));

        let authority = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host)
            .to_lowercase();
        let authority = authority.strip_prefix("www.").unwrap_or(&authority);
        let path = path.strip_suffix('/').unwrap_or(path);

        let query = query
            .split('&')
            .filter(|param| !param.is_empty())
            .filter(|param| {
                let name = param.split_once('=').map_or(*param, |(name, _)| name);
                !name.to_lowercase().starts_with("utm_")
            })
            .collect::<Vec<_>>()
            .join("&");

        let mut key = format!("{authority}{path}");
        if !query.is_empty() {
            key.push('?');
            key.push_str(&query);
        }
        key.push_str(fragment);
        key
    }
}

/// One of the times in [`Times`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeField {
    /// Preparation time.
    Prep,
    /// Cooking time.
    Cook,
    /// Total time.
    Total,
}

impl TimeField {
    /// The field name, as stored.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prep => "prep_minutes",
            Self::Cook => "cook_minutes",
            Self::Total => "total_minutes",
        }
    }
}

/// A recipe's preparation, cooking and total times in minutes. Each is
/// optional, and greater than 0 when set. The total is stored, not
/// calculated, because recipes often give only a total.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Times {
    prep: Option<u32>,
    cook: Option<u32>,
    total: Option<u32>,
}

impl Times {
    /// Validates the times.
    ///
    /// # Errors
    ///
    /// Returns [`RecipeError::ZeroMinutes`] for the first time that is set
    /// to 0.
    pub fn new(
        prep_minutes: Option<u32>,
        cook_minutes: Option<u32>,
        total_minutes: Option<u32>,
    ) -> Result<Self, RecipeError> {
        for (field, minutes) in [
            (TimeField::Prep, prep_minutes),
            (TimeField::Cook, cook_minutes),
            (TimeField::Total, total_minutes),
        ] {
            if minutes == Some(0) {
                return Err(RecipeError::ZeroMinutes(field));
            }
        }
        Ok(Self {
            prep: prep_minutes,
            cook: cook_minutes,
            total: total_minutes,
        })
    }

    /// Preparation time in minutes, greater than 0 when set.
    #[must_use]
    pub const fn prep_minutes(&self) -> Option<u32> {
        self.prep
    }

    /// Cooking time in minutes, greater than 0 when set.
    #[must_use]
    pub const fn cook_minutes(&self) -> Option<u32> {
        self.cook
    }

    /// Total time in minutes, greater than 0 when set.
    #[must_use]
    pub const fn total_minutes(&self) -> Option<u32> {
        self.total
    }
}

/// An ingredient's weight in grams: finite and greater than 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grams(f64);

impl Grams {
    /// Validates the weight.
    ///
    /// # Errors
    ///
    /// Returns [`RecipeError::InvalidGrams`] if `grams` is NaN, infinite,
    /// zero or negative.
    pub fn new(grams: f64) -> Result<Self, RecipeError> {
        if grams.is_finite() && grams > 0.0 {
            Ok(Self(grams))
        } else {
            Err(RecipeError::InvalidGrams(grams))
        }
    }

    /// The weight in grams.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// An ingredient line as input to a recipe, with an optional food match.
#[derive(Debug, Clone, PartialEq)]
pub struct IngredientDraft {
    section: Option<String>,
    text: String,
    food: Option<(FoodId, Grams)>,
}

impl IngredientDraft {
    /// Trims the section and the text. An empty section gives `None`.
    ///
    /// # Errors
    ///
    /// Returns [`RecipeError::EmptyIngredientText`] if the text is empty
    /// after trimming.
    pub fn new(
        section: Option<&str>,
        text: &str,
        food: Option<(FoodId, Grams)>,
    ) -> Result<Self, RecipeError> {
        Ok(Self {
            section: section.and_then(non_empty),
            text: non_empty(text).ok_or(RecipeError::EmptyIngredientText)?,
            food,
        })
    }

    /// The section heading, for example "Sås".
    #[must_use]
    pub fn section(&self) -> Option<&str> {
        self.section.as_deref()
    }

    /// The line as written, for example "1 burk krossade tomater".
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The matched food and its weight, if the line is matched.
    #[must_use]
    pub const fn food(&self) -> Option<(FoodId, Grams)> {
        self.food
    }
}

/// A stored ingredient line, with its matched food resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct Ingredient {
    section: Option<String>,
    text: String,
    food: Option<(Food, Grams)>,
}

impl Ingredient {
    /// Trims the section and the text. An empty section gives `None`.
    ///
    /// # Errors
    ///
    /// Returns [`RecipeError::EmptyIngredientText`] if the text is empty
    /// after trimming.
    pub fn new(
        section: Option<&str>,
        text: &str,
        food: Option<(Food, Grams)>,
    ) -> Result<Self, RecipeError> {
        Ok(Self {
            section: section.and_then(non_empty),
            text: non_empty(text).ok_or(RecipeError::EmptyIngredientText)?,
            food,
        })
    }

    /// The section heading, for example "Sås".
    #[must_use]
    pub fn section(&self) -> Option<&str> {
        self.section.as_deref()
    }

    /// The line as written, for example "1 burk krossade tomater".
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The matched food with its latest values, and the weight, if the line
    /// is matched.
    #[must_use]
    pub fn food(&self) -> Option<(&Food, Grams)> {
        self.food.as_ref().map(|(food, grams)| (food, *grams))
    }
}

/// A step in a recipe's instructions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    section: Option<String>,
    text: String,
}

impl Step {
    /// Trims the section and the text. An empty section gives `None`.
    ///
    /// # Errors
    ///
    /// Returns [`RecipeError::EmptyStepText`] if the text is empty after
    /// trimming.
    pub fn new(section: Option<&str>, text: &str) -> Result<Self, RecipeError> {
        Ok(Self {
            section: section.and_then(non_empty),
            text: non_empty(text).ok_or(RecipeError::EmptyStepText)?,
        })
    }

    /// The section heading, for example "Potatismos".
    #[must_use]
    pub fn section(&self) -> Option<&str> {
        self.section.as_deref()
    }

    /// The instruction text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The input to create or update a recipe. The ingredients and steps are in
/// order, and either list may be empty.
#[derive(Debug, Clone, PartialEq)]
pub struct RecipeDraft {
    /// The name.
    pub name: RecipeName,
    /// The free-text description.
    pub description: Option<Description>,
    /// How many servings the recipe makes.
    pub servings: Servings,
    /// The URL the recipe comes from.
    pub source_url: Option<SourceUrl>,
    /// The preparation, cooking and total times.
    pub times: Times,
    /// The ingredient lines, in order.
    pub ingredients: Vec<IngredientDraft>,
    /// The steps, in order.
    pub steps: Vec<Step>,
}

/// A stored recipe, with its matched foods resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    /// The internal id.
    pub id: RecipeId,
    /// The name.
    pub name: RecipeName,
    /// The free-text description.
    pub description: Option<Description>,
    /// How many servings the recipe makes.
    pub servings: Servings,
    /// The URL the recipe comes from.
    pub source_url: Option<SourceUrl>,
    /// The preparation, cooking and total times.
    pub times: Times,
    /// The ingredient lines, in order.
    pub ingredients: Vec<Ingredient>,
    /// The steps, in order.
    pub steps: Vec<Step>,
}

/// The fields of a recipe that a list shows.
#[derive(Debug, Clone, PartialEq)]
pub struct RecipeSummary {
    /// The internal id.
    pub id: RecipeId,
    /// The name.
    pub name: RecipeName,
    /// The description.
    pub description: Option<Description>,
    /// How many servings the recipe makes.
    pub servings: Servings,
    /// The preparation, cooking and total times.
    pub times: Times,
    /// The nutrition from the matched ingredients, as [`nutrition`] computes
    /// it for the whole recipe.
    pub nutrition: RecipeNutrition,
    /// The number of ingredient lines, matched or not.
    pub ingredients: usize,
}

/// Energy and macronutrients for an amount of food, such as a whole recipe
/// or one serving. Unlike [`Nutrients`](crate::food::Nutrients), these are
/// not per 100 g.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NutrientTotals {
    /// Energy in kcal.
    pub kcal: f64,
    /// Protein in grams.
    pub protein_g: f64,
    /// Available carbohydrates in grams.
    pub carbs_g: f64,
    /// Total fat in grams.
    pub fat_g: f64,
}

/// A recipe's nutrition, from its matched ingredients.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecipeNutrition {
    /// The sum over the whole recipe.
    pub total: NutrientTotals,
    /// The total divided by the recipe's servings.
    pub per_serving: NutrientTotals,
    /// How many ingredients have no food match and so aren't counted. If it
    /// is more than 0, the totals are incomplete.
    pub unmatched: usize,
}

/// A recipe's nutrition from its foods' current values: for each matched
/// ingredient, `grams / 100 ×` the food's value per 100 g.
#[must_use]
pub fn nutrition(recipe: &Recipe) -> RecipeNutrition {
    nutrition_of(
        recipe.servings,
        recipe.ingredients.iter().map(|ingredient| {
            ingredient
                .food()
                .map(|(food, grams)| (&food.nutrients, grams))
        }),
    )
}

/// The nutrition of a recipe with `servings` servings and these ingredient
/// lines: each line is its food's nutrients per 100 g and its grams, or
/// `None` if it has no food match. For each matched line, `grams / 100 ×`
/// the value per 100 g.
#[must_use]
pub fn nutrition_of<'a>(
    servings: Servings,
    lines: impl IntoIterator<Item = Option<(&'a Nutrients, Grams)>>,
) -> RecipeNutrition {
    let mut total = NutrientTotals::default();
    let mut unmatched = 0;
    for line in lines {
        if let Some((nutrients, grams)) = line {
            let factor = grams.get() / 100.0;
            total.kcal += factor * nutrients.kcal();
            total.protein_g += factor * nutrients.protein_g();
            total.carbs_g += factor * nutrients.carbs_g();
            total.fat_g += factor * nutrients.fat_g();
        } else {
            unmatched += 1;
        }
    }
    let servings = f64::from(servings.get());
    RecipeNutrition {
        total,
        per_serving: NutrientTotals {
            kcal: total.kcal / servings,
            protein_g: total.protein_g / servings,
            carbs_g: total.carbs_g / servings,
            fat_g: total.fat_g / servings,
        },
        unmatched,
    }
}

/// The nutrition of a batch with these totals split into `portions`:
/// `total` as given, and `per_serving` for one portion, the totals divided
/// by `portions`.
#[must_use]
pub fn per_portion(total: NutrientTotals, unmatched: usize, portions: Servings) -> RecipeNutrition {
    let portions = f64::from(portions.get());
    RecipeNutrition {
        total,
        per_serving: NutrientTotals {
            kcal: total.kcal / portions,
            protein_g: total.protein_g / portions,
            carbs_g: total.carbs_g / portions,
            fat_g: total.fat_g / portions,
        },
        unmatched,
    }
}

/// A copy of the recipe for `servings` servings. Each matched ingredient's
/// grams are multiplied by `servings / recipe.servings`, and everything else,
/// including the ingredient text, stays the same. If the scaled grams aren't
/// valid [`Grams`], the line keeps its original grams.
#[must_use]
pub fn scale(recipe: &Recipe, servings: Servings) -> Recipe {
    let factor = f64::from(servings.get()) / f64::from(recipe.servings.get());
    let mut scaled = recipe.clone();
    scaled.servings = servings;
    for ingredient in &mut scaled.ingredients {
        if let Some((_, grams)) = &mut ingredient.food
            && let Ok(new_grams) = Grams::new(grams.get() * factor)
        {
            *grams = new_grams;
        }
    }
    scaled
}

/// An invalid value for a recipe, an ingredient or a step.
#[derive(Debug, Clone, PartialEq)]
pub enum RecipeError {
    /// The name is empty after trimming.
    EmptyName,
    /// Servings is 0.
    ZeroServings,
    /// A time is set to 0.
    ZeroMinutes(TimeField),
    /// The source URL doesn't start with `http://` or `https://`.
    InvalidSourceUrl(String),
    /// An ingredient's text is empty after trimming.
    EmptyIngredientText,
    /// An ingredient's grams are NaN, infinite, zero or negative.
    InvalidGrams(f64),
    /// A step's text is empty after trimming.
    EmptyStepText,
}

impl fmt::Display for RecipeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => f.write_str("invalid name: must not be empty"),
            Self::ZeroServings => f.write_str("invalid servings: must be at least 1"),
            Self::ZeroMinutes(field) => {
                write!(f, "invalid {}: must be greater than 0", field.as_str())
            }
            Self::InvalidSourceUrl(url) => write!(
                f,
                "invalid source_url: {url:?} (must start with http:// or https://)"
            ),
            Self::EmptyIngredientText => f.write_str("invalid ingredient text: must not be empty"),
            Self::InvalidGrams(grams) => write!(
                f,
                "invalid grams: {grams} (must be finite and greater than 0)"
            ),
            Self::EmptyStepText => f.write_str("invalid step text: must not be empty"),
        }
    }
}

impl std::error::Error for RecipeError {}

/// The trimmed text, or `None` if it is empty after trimming.
fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::food::FoodSource;

    fn food(id: i64) -> Food {
        Food {
            id: FoodId::new(id),
            source: FoodSource::Livsmedelsverket,
            name: "Tomater krossade".to_owned(),
            name_en: None,
            nutrients: Nutrients::new(24.0, 1.2, 3.5, 0.2).unwrap(),
        }
    }

    #[test]
    fn recipe_id_round_trips() {
        assert_eq!(RecipeId::new(7).get(), 7);
    }

    #[test]
    fn name_is_trimmed() {
        assert_eq!(
            RecipeName::new("  Ärtsoppa \n").unwrap().as_str(),
            "Ärtsoppa"
        );
    }

    #[test]
    fn name_rejects_empty_text() {
        for name in ["", "   ", "\t\n"] {
            assert_eq!(
                RecipeName::new(name),
                Err(RecipeError::EmptyName),
                "{name:?}"
            );
        }
    }

    #[test]
    fn description_is_trimmed() {
        assert_eq!(
            Description::new(" Gott och enkelt. ").unwrap().as_str(),
            "Gott och enkelt."
        );
    }

    #[test]
    fn empty_description_is_none() {
        for description in ["", "  ", "\n\t"] {
            assert_eq!(Description::new(description), None, "{description:?}");
        }
    }

    #[test]
    fn servings_accept_one_and_more() {
        assert_eq!(Servings::new(1).unwrap().get(), 1);
        assert_eq!(Servings::new(4).unwrap().get(), 4);
        assert_eq!(Servings::new(u32::MAX).unwrap().get(), u32::MAX);
    }

    #[test]
    fn servings_reject_zero() {
        assert_eq!(Servings::new(0), Err(RecipeError::ZeroServings));
    }

    #[test]
    fn source_url_accepts_http_and_https_and_is_trimmed() {
        for (url, expected) in [
            ("https://www.ica.se/recept/1", "https://www.ica.se/recept/1"),
            ("http://example.com", "http://example.com"),
            ("  https://koket.se/x \n", "https://koket.se/x"),
            ("HTTPS://KOKET.SE", "HTTPS://KOKET.SE"),
        ] {
            assert_eq!(SourceUrl::new(url).unwrap().as_str(), expected, "{url:?}");
        }
    }

    #[test]
    fn source_url_ignores_case_in_the_scheme() {
        for url in ["HtTpS://x", "hTTp://x"] {
            assert_eq!(SourceUrl::new(url).unwrap().as_str(), url);
        }
    }

    #[test]
    fn source_url_is_not_parsed_after_the_scheme() {
        for url in ["https://", "http://", "https://inte en url"] {
            assert_eq!(SourceUrl::new(url).unwrap().as_str(), url);
        }
    }

    #[test]
    fn source_url_rejects_other_text() {
        for (url, trimmed) in [
            ("", ""),
            ("   ", ""),
            ("www.ica.se", "www.ica.se"),
            ("ftp://example.com", "ftp://example.com"),
            ("https:/example.com", "https:/example.com"),
            (" https//x ", "https//x"),
            ("httpå://x", "httpå://x"),
        ] {
            assert_eq!(
                SourceUrl::new(url),
                Err(RecipeError::InvalidSourceUrl(trimmed.to_owned())),
                "{url:?}"
            );
        }
    }

    fn key(url: &str) -> String {
        SourceUrl::new(url).unwrap().comparison_key()
    }

    #[test]
    fn comparison_key_ignores_the_scheme() {
        for url in [
            "https://koket.se/x",
            "http://koket.se/x",
            "HtTpS://koket.se/x",
        ] {
            assert_eq!(key(url), "koket.se/x", "{url:?}");
        }
    }

    #[test]
    fn comparison_key_lowercases_the_host() {
        assert_eq!(key("https://KOKET.Se/x"), "koket.se/x");
        assert_eq!(key("https://Kökö.SE/x"), "kökö.se/x");
    }

    #[test]
    fn comparison_key_drops_a_leading_www() {
        assert_eq!(key("https://www.koket.se/x"), "koket.se/x");
        assert_eq!(key("https://WWW.koket.se/x"), "koket.se/x");
        assert_eq!(key("https://wwwkoket.se/x"), "wwwkoket.se/x");
        assert_eq!(key("https://sub.www.koket.se/x"), "sub.www.koket.se/x");
    }

    #[test]
    fn comparison_key_drops_the_user_part() {
        assert_eq!(key("https://anna@koket.se/x"), "koket.se/x");
        assert_eq!(key("https://anna:hemligt@www.koket.se/x"), "koket.se/x");
    }

    #[test]
    fn comparison_key_keeps_the_port() {
        assert_eq!(key("http://127.0.0.1:8080/recipe"), "127.0.0.1:8080/recipe");
        assert_ne!(key("http://koket.se:8080/x"), key("http://koket.se/x"));
    }

    #[test]
    fn comparison_key_keeps_the_case_of_the_path() {
        assert_eq!(key("https://koket.se/Kladdkaka"), "koket.se/Kladdkaka");
        assert_ne!(
            key("https://koket.se/Kladdkaka"),
            key("https://koket.se/kladdkaka")
        );
    }

    #[test]
    fn comparison_key_drops_one_trailing_slash() {
        assert_eq!(key("https://koket.se/x/"), "koket.se/x");
        assert_eq!(key("https://koket.se/"), "koket.se");
        assert_eq!(key("https://koket.se"), "koket.se");
        assert_eq!(key("https://koket.se/x//"), "koket.se/x/");
        assert_eq!(key("https://koket.se/x/?id=1"), "koket.se/x?id=1");
    }

    #[test]
    fn comparison_key_drops_the_fragment() {
        assert_eq!(key("https://koket.se/x#steg"), "koket.se/x");
        assert_eq!(key("https://koket.se/x?id=1#steg?a=b"), "koket.se/x?id=1");
        assert_eq!(key("https://koket.se#top"), "koket.se");
    }

    #[test]
    fn comparison_key_keeps_a_routing_fragment_as_written() {
        assert_eq!(key("https://site.se/#/recept/123"), "site.se#/recept/123");
        assert_eq!(
            key("https://site.se/#!/Recept/123/"),
            "site.se#!/Recept/123/"
        );
        assert_eq!(
            key("https://www.site.se/app?utm_source=x&id=1#/recept/1"),
            "site.se/app?id=1#/recept/1"
        );
        assert_eq!(
            key("https://site.se/#/r?utm_source=x"),
            "site.se#/r?utm_source=x"
        );
        assert_ne!(
            key("https://site.se/#/recept/123"),
            key("https://site.se/#/recept/456")
        );
        assert_ne!(key("https://site.se/#!123"), key("https://site.se/#!456"));
        assert_ne!(key("https://site.se/#/recept/123"), key("https://site.se/"));
    }

    #[test]
    fn comparison_key_removes_utm_parameters_and_keeps_others_in_order() {
        assert_eq!(
            key("https://koket.se/x?b=2&utm_source=x&a=1&UTM_Medium=y&Utm_campaign"),
            "koket.se/x?b=2&a=1"
        );
        assert_eq!(key("https://koket.se/x?utmost=1"), "koket.se/x?utmost=1");
        assert_eq!(
            key("https://koket.se/x?a=utm_source"),
            "koket.se/x?a=utm_source"
        );
    }

    #[test]
    fn comparison_key_drops_an_empty_query() {
        for url in [
            "https://koket.se/x?",
            "https://koket.se/x?utm_source=a&utm_medium=b",
            "https://koket.se/x?&&",
        ] {
            assert_eq!(key(url), "koket.se/x", "{url:?}");
        }
    }

    #[test]
    fn comparison_key_drops_empty_parameters() {
        assert_eq!(key("https://koket.se/x?a=1&&b=2&"), "koket.se/x?a=1&b=2");
        assert_eq!(key("https://koket.se/x?&a=1"), "koket.se/x?a=1");
    }

    #[test]
    fn comparison_key_handles_a_parameter_without_a_value() {
        assert_eq!(key("https://koket.se/x?print"), "koket.se/x?print");
        assert_eq!(key("https://koket.se/x?print&utm_x"), "koket.se/x?print");
        assert_eq!(key("https://koket.se/x?a=1=2"), "koket.se/x?a=1=2");
    }

    #[test]
    fn comparison_key_matches_variants_of_the_same_page() {
        assert_eq!(
            key("HTTPS://www.Koket.se/kladdkaka/?utm_source=x#steg"),
            key("http://koket.se/kladdkaka")
        );
    }

    #[test]
    fn comparison_key_tells_different_ids_apart() {
        assert_ne!(key("https://site.se/r?id=1"), key("https://site.se/r?id=2"));
        assert_ne!(key("https://site.se/r?id=1"), key("https://site.se/r"));
    }

    #[test]
    fn comparison_key_handles_loose_urls() {
        for (url, expected) in [
            ("https://", ""),
            ("http://", ""),
            ("https://inte en url", "inte en url"),
            ("https://Inte En/Url", "inte en/Url"),
            ("https://?utm_source=x", ""),
            ("https:///", ""),
            ("https://@", ""),
            ("https://www.", ""),
            ("https://koket.se?id=1", "koket.se?id=1"),
        ] {
            assert_eq!(key(url), expected, "{url:?}");
        }
    }

    #[test]
    fn times_accept_unset_and_positive_values() {
        let times = Times::new(Some(10), None, Some(30)).unwrap();
        assert_eq!(times.prep_minutes(), Some(10));
        assert_eq!(times.cook_minutes(), None);
        assert_eq!(times.total_minutes(), Some(30));
        assert_eq!(Times::new(None, None, None).unwrap(), Times::default());
        assert_eq!(
            Times::new(Some(1), Some(1), Some(1))
                .unwrap()
                .cook_minutes(),
            Some(1)
        );
    }

    #[test]
    fn times_reject_zero() {
        assert_eq!(
            Times::new(Some(0), Some(5), None),
            Err(RecipeError::ZeroMinutes(TimeField::Prep))
        );
        assert_eq!(
            Times::new(None, Some(0), Some(5)),
            Err(RecipeError::ZeroMinutes(TimeField::Cook))
        );
        assert_eq!(
            Times::new(Some(5), None, Some(0)),
            Err(RecipeError::ZeroMinutes(TimeField::Total))
        );
    }

    #[test]
    fn grams_accept_positive_values() {
        assert_eq!(Grams::new(400.0).unwrap().get(), 400.0);
        assert_eq!(Grams::new(0.5).unwrap().get(), 0.5);
    }

    #[test]
    fn grams_reject_zero_and_negative_values() {
        for grams in [0.0, -0.0, -1.0] {
            assert_eq!(
                Grams::new(grams),
                Err(RecipeError::InvalidGrams(grams)),
                "{grams}"
            );
        }
    }

    #[test]
    fn grams_reject_nan_and_infinite_values() {
        assert!(matches!(Grams::new(f64::NAN), Err(RecipeError::InvalidGrams(g)) if g.is_nan()));
        for grams in [f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(Grams::new(grams), Err(RecipeError::InvalidGrams(grams)));
        }
    }

    #[test]
    fn ingredient_draft_trims_section_and_text() {
        let grams = Grams::new(400.0).unwrap();
        let draft = IngredientDraft::new(
            Some("  Sås "),
            " 1 burk krossade tomater\n",
            Some((FoodId::new(3), grams)),
        )
        .unwrap();
        assert_eq!(draft.section(), Some("Sås"));
        assert_eq!(draft.text(), "1 burk krossade tomater");
        assert_eq!(draft.food(), Some((FoodId::new(3), grams)));
    }

    #[test]
    fn ingredient_draft_without_food_or_section() {
        let draft = IngredientDraft::new(None, "salt efter smak", None).unwrap();
        assert_eq!(draft.section(), None);
        assert_eq!(draft.food(), None);
    }

    #[test]
    fn ingredient_draft_empty_section_is_none() {
        for section in ["", "  ", "\t"] {
            let draft = IngredientDraft::new(Some(section), "salt", None).unwrap();
            assert_eq!(draft.section(), None, "{section:?}");
        }
    }

    #[test]
    fn ingredient_draft_rejects_empty_text() {
        for text in ["", "  ", "\n"] {
            assert_eq!(
                IngredientDraft::new(Some("Sås"), text, None),
                Err(RecipeError::EmptyIngredientText),
                "{text:?}"
            );
        }
    }

    #[test]
    fn ingredient_trims_section_and_text_and_keeps_the_food() {
        let grams = Grams::new(400.0).unwrap();
        let ingredient =
            Ingredient::new(Some(" Sås "), " 1 burk tomater ", Some((food(3), grams))).unwrap();
        assert_eq!(ingredient.section(), Some("Sås"));
        assert_eq!(ingredient.text(), "1 burk tomater");
        assert_eq!(ingredient.food(), Some((&food(3), grams)));
    }

    #[test]
    fn ingredient_empty_section_is_none() {
        let ingredient = Ingredient::new(Some("  "), "salt", None).unwrap();
        assert_eq!(ingredient.section(), None);
        assert_eq!(ingredient.food(), None);
    }

    #[test]
    fn ingredient_rejects_empty_text() {
        for text in ["", "  "] {
            assert_eq!(
                Ingredient::new(None, text, Some((food(1), Grams::new(1.0).unwrap()))),
                Err(RecipeError::EmptyIngredientText),
                "{text:?}"
            );
        }
    }

    #[test]
    fn step_trims_section_and_text() {
        let step = Step::new(Some(" Potatismos\n"), "  Koka potatisen. ").unwrap();
        assert_eq!(step.section(), Some("Potatismos"));
        assert_eq!(step.text(), "Koka potatisen.");
    }

    #[test]
    fn step_empty_section_is_none() {
        for section in [None, Some(""), Some("   ")] {
            assert_eq!(
                Step::new(section, "Rör.").unwrap().section(),
                None,
                "{section:?}"
            );
        }
    }

    #[test]
    fn step_rejects_empty_text() {
        for text in ["", " \t "] {
            assert_eq!(
                Step::new(None, text),
                Err(RecipeError::EmptyStepText),
                "{text:?}"
            );
        }
    }

    fn food_with(id: i64, kcal: f64, protein_g: f64, carbs_g: f64, fat_g: f64) -> Food {
        Food {
            nutrients: Nutrients::new(kcal, protein_g, carbs_g, fat_g).unwrap(),
            ..food(id)
        }
    }

    fn matched(food: Food, grams: f64) -> Ingredient {
        Ingredient::new(None, "ingrediens", Some((food, Grams::new(grams).unwrap()))).unwrap()
    }

    fn recipe(servings: u32, ingredients: Vec<Ingredient>) -> Recipe {
        Recipe {
            id: RecipeId::new(1),
            name: RecipeName::new("Köttfärssås").unwrap(),
            description: None,
            servings: Servings::new(servings).unwrap(),
            source_url: None,
            times: Times::default(),
            ingredients,
            steps: vec![Step::new(None, "Koka.").unwrap()],
        }
    }

    fn assert_totals(actual: NutrientTotals, expected: [f64; 4]) {
        let actual = [actual.kcal, actual.protein_g, actual.carbs_g, actual.fat_g];
        for (a, e) in actual.iter().zip(expected) {
            assert!((a - e).abs() < 1e-9, "{actual:?} != {expected:?}");
        }
    }

    /// Four servings of 250 g of one food and 400 g of another.
    fn two_food_recipe() -> Recipe {
        recipe(
            4,
            vec![
                matched(food_with(1, 200.0, 10.0, 20.0, 5.0), 250.0),
                matched(food_with(2, 24.0, 1.2, 3.5, 0.2), 400.0),
            ],
        )
    }

    #[test]
    fn nutrition_sums_matched_ingredients_by_weight() {
        let nutrition = nutrition(&two_food_recipe());
        assert_totals(nutrition.total, [596.0, 29.8, 64.0, 13.3]);
        assert_eq!(nutrition.unmatched, 0);
    }

    #[test]
    fn nutrition_divides_the_total_by_servings() {
        assert_totals(
            nutrition(&two_food_recipe()).per_serving,
            [149.0, 7.45, 16.0, 3.325],
        );
    }

    #[test]
    fn nutrition_per_serving_equals_total_for_one_serving() {
        let nutrition = nutrition(&recipe(
            1,
            vec![matched(food_with(1, 100.0, 2.0, 3.0, 4.0), 50.0)],
        ));
        assert_totals(nutrition.total, [50.0, 1.0, 1.5, 2.0]);
        assert_eq!(nutrition.per_serving, nutrition.total);
    }

    #[test]
    fn nutrition_counts_unmatched_ingredients_without_adding_them() {
        let recipe = recipe(
            2,
            vec![
                Ingredient::new(None, "salt efter smak", None).unwrap(),
                matched(food_with(1, 200.0, 10.0, 20.0, 5.0), 100.0),
                Ingredient::new(Some("Servering"), "färska örter", None).unwrap(),
            ],
        );
        let nutrition = nutrition(&recipe);
        assert_totals(nutrition.total, [200.0, 10.0, 20.0, 5.0]);
        assert_totals(nutrition.per_serving, [100.0, 5.0, 10.0, 2.5]);
        assert_eq!(nutrition.unmatched, 2);
    }

    #[test]
    fn nutrition_of_an_empty_recipe_is_zero() {
        let nutrition = nutrition(&recipe(4, Vec::new()));
        assert_eq!(nutrition.total, NutrientTotals::default());
        assert_eq!(nutrition.per_serving, NutrientTotals::default());
        assert_eq!(nutrition.unmatched, 0);
    }

    #[test]
    fn nutrition_of_only_unmatched_ingredients_is_zero() {
        let nutrition = nutrition(&recipe(
            3,
            vec![Ingredient::new(None, "salt", None).unwrap()],
        ));
        assert_eq!(nutrition.total, NutrientTotals::default());
        assert_eq!(nutrition.per_serving, NutrientTotals::default());
        assert_eq!(nutrition.unmatched, 1);
    }

    fn nutrients(kcal: f64, protein_g: f64, carbs_g: f64, fat_g: f64) -> Nutrients {
        Nutrients::new(kcal, protein_g, carbs_g, fat_g).unwrap()
    }

    fn grams(grams: f64) -> Grams {
        Grams::new(grams).unwrap()
    }

    #[test]
    fn nutrition_of_sums_all_matched_lines() {
        let (a, b) = (
            nutrients(200.0, 10.0, 20.0, 5.0),
            nutrients(24.0, 1.2, 3.5, 0.2),
        );
        let nutrition = nutrition_of(
            servings(4),
            [Some((&a, grams(250.0))), Some((&b, grams(400.0)))],
        );
        assert_totals(nutrition.total, [596.0, 29.8, 64.0, 13.3]);
        assert_totals(nutrition.per_serving, [149.0, 7.45, 16.0, 3.325]);
        assert_eq!(nutrition.unmatched, 0);
    }

    #[test]
    fn nutrition_of_counts_unmatched_lines_without_adding_them() {
        let a = nutrients(200.0, 10.0, 20.0, 5.0);
        let nutrition = nutrition_of(servings(2), [None, Some((&a, grams(100.0))), None]);
        assert_totals(nutrition.total, [200.0, 10.0, 20.0, 5.0]);
        assert_totals(nutrition.per_serving, [100.0, 5.0, 10.0, 2.5]);
        assert_eq!(nutrition.unmatched, 2);
    }

    #[test]
    fn nutrition_of_no_matched_lines_is_zero() {
        for lines in [vec![], vec![None, None, None]] {
            let unmatched = lines.len();
            let nutrition = nutrition_of(servings(3), lines);
            assert_eq!(nutrition.total, NutrientTotals::default());
            assert_eq!(nutrition.per_serving, NutrientTotals::default());
            assert_eq!(nutrition.unmatched, unmatched);
        }
    }

    #[test]
    fn nutrition_of_divides_the_total_by_servings() {
        let a = nutrients(100.0, 2.0, 3.0, 4.0);
        for (count, expected) in [
            (1, [50.0, 1.0, 1.5, 2.0]),
            (2, [25.0, 0.5, 0.75, 1.0]),
            (5, [10.0, 0.2, 0.3, 0.4]),
        ] {
            let nutrition = nutrition_of(servings(count), [Some((&a, grams(50.0)))]);
            assert_totals(nutrition.total, [50.0, 1.0, 1.5, 2.0]);
            assert_totals(nutrition.per_serving, expected);
        }
    }

    #[test]
    fn per_portion_divides_the_totals_by_the_portions() {
        let total = NutrientTotals {
            kcal: 1200.0,
            protein_g: 90.0,
            carbs_g: 40.0,
            fat_g: 20.0,
        };
        for (count, expected) in [
            (1, [1200.0, 90.0, 40.0, 20.0]),
            (4, [300.0, 22.5, 10.0, 5.0]),
            (5, [240.0, 18.0, 8.0, 4.0]),
        ] {
            let nutrition = per_portion(total, 1, servings(count));
            assert_eq!(nutrition.total, total);
            assert_totals(nutrition.per_serving, expected);
            assert_eq!(nutrition.unmatched, 1);
        }
    }

    fn servings(servings: u32) -> Servings {
        Servings::new(servings).unwrap()
    }

    fn grams_of(recipe: &Recipe) -> Vec<Option<f64>> {
        recipe
            .ingredients
            .iter()
            .map(|ingredient| ingredient.food().map(|(_, grams)| grams.get()))
            .collect()
    }

    #[test]
    fn scale_multiplies_matched_grams_and_keeps_everything_else() {
        let original = Recipe {
            steps: vec![
                Step::new(Some("Sås"), "Fräs löken.").unwrap(),
                Step::new(None, "Koka.").unwrap(),
            ],
            ..recipe(
                6,
                vec![
                    Ingredient::new(
                        Some("Sås"),
                        "500 g nötfärs",
                        Some((
                            food_with(1, 200.0, 10.0, 20.0, 5.0),
                            Grams::new(500.0).unwrap(),
                        )),
                    )
                    .unwrap(),
                    Ingredient::new(Some("Sås"), "salt efter smak", None).unwrap(),
                    Ingredient::new(
                        None,
                        "1 burk krossade tomater",
                        Some((food(2), Grams::new(400.0).unwrap())),
                    )
                    .unwrap(),
                ],
            )
        };
        let scaled = scale(&original, servings(4));

        assert_eq!(scaled.servings, servings(4));
        let grams = grams_of(&scaled);
        assert!(
            (grams[0].unwrap() - 500.0 * 4.0 / 6.0).abs() < 1e-9,
            "{grams:?}"
        );
        assert_eq!(grams[1], None);
        assert!(
            (grams[2].unwrap() - 400.0 * 4.0 / 6.0).abs() < 1e-9,
            "{grams:?}"
        );
        for (scaled, original) in scaled.ingredients.iter().zip(&original.ingredients) {
            assert_eq!(scaled.section(), original.section());
            assert_eq!(scaled.text(), original.text());
            assert_eq!(
                scaled.food().map(|(food, _)| food),
                original.food().map(|(food, _)| food)
            );
        }
        assert_eq!(
            Recipe {
                servings: original.servings,
                ingredients: original.ingredients.clone(),
                ..scaled
            },
            original
        );
    }

    #[test]
    fn scale_to_the_same_servings_returns_an_equal_recipe() {
        let original = two_food_recipe();
        assert_eq!(scale(&original, original.servings), original);
    }

    #[test]
    fn scale_keeps_per_serving_nutrition_and_scales_the_total() {
        let original = two_food_recipe();
        let before = nutrition(&original);
        let after = nutrition(&scale(&original, servings(6)));
        let t = before.total;
        assert_totals(
            after.total,
            [
                t.kcal * 1.5,
                t.protein_g * 1.5,
                t.carbs_g * 1.5,
                t.fat_g * 1.5,
            ],
        );
        let p = before.per_serving;
        assert_totals(after.per_serving, [p.kcal, p.protein_g, p.carbs_g, p.fat_g]);
        assert_eq!(after.unmatched, before.unmatched);
    }

    #[test]
    fn scale_keeps_the_original_grams_when_the_scaled_grams_are_invalid() {
        let overflow = scale(&recipe(1, vec![matched(food(1), f64::MAX)]), servings(2));
        assert_eq!(overflow.servings, servings(2));
        assert_eq!(grams_of(&overflow), vec![Some(f64::MAX)]);

        let tiny = 5e-324;
        let underflow = scale(&recipe(4, vec![matched(food(1), tiny)]), servings(1));
        assert_eq!(underflow.servings, servings(1));
        assert_eq!(grams_of(&underflow), vec![Some(tiny)]);
    }

    #[test]
    fn errors_name_the_field() {
        let cases = [
            (RecipeError::EmptyName, "invalid name: must not be empty"),
            (
                RecipeError::ZeroServings,
                "invalid servings: must be at least 1",
            ),
            (
                RecipeError::ZeroMinutes(TimeField::Prep),
                "invalid prep_minutes: must be greater than 0",
            ),
            (
                RecipeError::ZeroMinutes(TimeField::Cook),
                "invalid cook_minutes: must be greater than 0",
            ),
            (
                RecipeError::ZeroMinutes(TimeField::Total),
                "invalid total_minutes: must be greater than 0",
            ),
            (
                RecipeError::InvalidSourceUrl("www.ica.se".to_owned()),
                "invalid source_url: \"www.ica.se\" (must start with http:// or https://)",
            ),
            (
                RecipeError::EmptyIngredientText,
                "invalid ingredient text: must not be empty",
            ),
            (
                RecipeError::InvalidGrams(-2.5),
                "invalid grams: -2.5 (must be finite and greater than 0)",
            ),
            (
                RecipeError::EmptyStepText,
                "invalid step text: must not be empty",
            ),
        ];
        for (err, message) in cases {
            assert_eq!(err.to_string(), message);
        }
    }
}
