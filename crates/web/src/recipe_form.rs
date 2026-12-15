//! The recipe form: the posted fields, their validation messages, and the
//! text format for ingredients and steps. Pure logic, no IO.
//!
//! Ingredients and steps are entered one per line. A line `# Sås` starts a
//! section, a lone `#` ends it, blank lines are ignored, and leading list
//! markers (`- `, `* `, `• `) are removed. Steps also lose a leading step
//! number (`1. `, `2) `), because the page numbers them itself.
//!
//! The edit form renders stored text into this format without escaping it.
//! A stored text that looks like the format (`# Sås`, a lone `#`, a step
//! `1. Mix`) changes meaning when the edit form is saved: it becomes a
//! heading, or loses its marker or number. An imported recipe is rendered
//! into the format the same way, without escaping: the user reviews the
//! pre-filled form before saving, so what they see is what gets saved.

use std::collections::{HashMap, VecDeque};

use recipe_domain::food::FoodId;
use recipe_domain::recipe::{
    Description, Grams, Ingredient, IngredientDraft, RecipeDraft, RecipeError, RecipeName,
    Servings, SourceUrl, Step, TimeField, Times,
};
use recipe_import::ImportedRecipe;
use serde::Deserialize;

/// A parsed line: its section and its text.
pub type Line = (Option<String>, String);

const LIST_MARKERS: [char; 3] = ['-', '*', '•'];

/// Parses the ingredients textarea into section and text pairs.
#[must_use]
pub fn parse_ingredients(text: &str) -> Vec<Line> {
    parse_lines(text, false)
}

/// Parses the steps textarea into section and text pairs. Leading step
/// numbers are removed.
#[must_use]
pub fn parse_steps(text: &str) -> Vec<Line> {
    parse_lines(text, true)
}

fn parse_lines(text: &str, strip_step_numbers: bool) -> Vec<Line> {
    let mut section: Option<String> = None;
    let mut lines = Vec::new();
    for line in text.lines() {
        let line = strip_prefixes(line.trim(), strip_step_numbers);
        if line == "#" {
            section = None;
        } else if let Some(heading) = line.strip_prefix("# ") {
            section = Some(heading.trim().to_owned());
        } else if !line.is_empty() {
            lines.push((section.clone(), line.to_owned()));
        }
    }
    lines
}

/// Removes list markers, and step numbers if asked, until none are left.
fn strip_prefixes(mut line: &str, strip_step_numbers: bool) -> &str {
    loop {
        let rest = strip_list_marker(line).or_else(|| {
            strip_step_numbers
                .then(|| strip_step_number(line))
                .flatten()
        });
        match rest {
            Some(rest) => line = rest,
            None => return line,
        }
    }
}

/// `- x` gives `x`, and a lone `-` gives an empty line.
fn strip_list_marker(line: &str) -> Option<&str> {
    let rest = line.strip_prefix(LIST_MARKERS)?;
    after_separator(rest)
}

/// `1. x` and `2) x` give `x`. `1.5 dl` is not a step number.
fn strip_step_number(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() == line.len() {
        return None;
    }
    after_separator(rest.strip_prefix(['.', ')'])?)
}

/// The rest of the line after a marker: it must be empty or start with
/// whitespace.
fn after_separator(rest: &str) -> Option<&str> {
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

/// Renders ingredients into the text format.
#[must_use]
pub fn ingredients_text(ingredients: &[Ingredient]) -> String {
    render_lines(ingredients.iter().map(|i| (i.section(), i.text())))
}

/// Renders steps into the text format.
#[must_use]
pub fn steps_text(steps: &[Step]) -> String {
    render_lines(steps.iter().map(|s| (s.section(), s.text())))
}

/// Renders section and text pairs into the text format: `# section` when
/// the section changes, a lone `#` when it changes back to none, and line
/// breaks in a text replaced with spaces.
#[must_use]
pub fn render_lines<'a>(lines: impl Iterator<Item = (Option<&'a str>, &'a str)>) -> String {
    let mut current: Option<&str> = None;
    let mut out = Vec::new();
    for (section, text) in lines {
        if section != current {
            out.push(match section {
                Some(section) => format!("# {}", one_line(section)),
                None => "#".to_owned(),
            });
            current = section;
        }
        out.push(one_line(text));
    }
    out.join("\n")
}

/// Replaces line breaks with spaces.
fn one_line(text: &str) -> String {
    text.split(['\r', '\n'])
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The food match for each new ingredient line: the old match of an old
/// line with the same text, paired in order and each used at most once.
/// Sections are ignored. An old line is compared by its text as the edit
/// form shows it and parses it back, so a stored line break or list marker
/// doesn't drop the match. An old text that doesn't parse back to exactly
/// one line (such as `# Sås`) can't pair.
#[must_use]
pub fn keep_matches(old: &[Ingredient], new: &[Line]) -> Vec<Option<(FoodId, Grams)>> {
    let mut matches: HashMap<String, VecDeque<(FoodId, Grams)>> = HashMap::new();
    for ingredient in old {
        if let Some((food, grams)) = ingredient.food()
            && let [(_, text)] = parse_ingredients(&one_line(ingredient.text())).as_slice()
        {
            matches
                .entry(text.trim().to_owned())
                .or_default()
                .push_back((food.id, grams));
        }
    }
    new.iter()
        .map(|(_, text)| matches.get_mut(text.trim()).and_then(VecDeque::pop_front))
        .collect()
}

/// The posted recipe form. Every field is text, so invalid numbers become
/// messages, and a missing field is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct RecipeForm {
    pub name: String,
    pub description: String,
    pub servings: String,
    pub source_url: String,
    pub prep_minutes: String,
    pub cook_minutes: String,
    pub total_minutes: String,
    pub ingredients: String,
    pub steps: String,
}

/// The form fields for an imported recipe, to review before saving.
/// Numbers become text and missing fields stay empty; ingredients and steps
/// are rendered into the text format.
#[must_use]
pub fn form_from_import(recipe: &ImportedRecipe, source_url: &str) -> RecipeForm {
    let text = |text: &Option<String>| text.clone().unwrap_or_default();
    let number = |number: Option<u32>| number.map_or_default(|n| n.to_string());
    RecipeForm {
        name: text(&recipe.name),
        description: text(&recipe.description),
        servings: number(recipe.servings),
        source_url: source_url.to_owned(),
        prep_minutes: number(recipe.prep_minutes),
        cook_minutes: number(recipe.cook_minutes),
        total_minutes: number(recipe.total_minutes),
        ingredients: render_lines(recipe.ingredients.iter().map(|line| (None, line.as_str()))),
        steps: render_lines(
            recipe
                .steps
                .iter()
                .map(|step| (step.section.as_deref(), step.text.as_str())),
        ),
    }
}

/// A message for each field that failed validation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldErrors {
    pub name: Option<&'static str>,
    pub servings: Option<&'static str>,
    pub source_url: Option<&'static str>,
    pub prep_minutes: Option<&'static str>,
    pub cook_minutes: Option<&'static str>,
    pub total_minutes: Option<&'static str>,
    pub ingredients: Option<&'static str>,
    pub steps: Option<&'static str>,
}

impl FieldErrors {
    /// The value, or `None` after adding the error's message.
    fn check<T>(&mut self, result: Result<T, RecipeError>) -> Option<T> {
        result.map_err(|error| self.add(&error)).ok()
    }

    /// Sets the message for the field that `error` is about.
    fn add(&mut self, error: &RecipeError) {
        let (field, message) = match error {
            RecipeError::EmptyName => (&mut self.name, "Name is required."),
            RecipeError::ZeroServings => (
                &mut self.servings,
                "Servings must be a whole number of at least 1.",
            ),
            RecipeError::ZeroMinutes(TimeField::Prep) => (
                &mut self.prep_minutes,
                "Prep time must be a whole number of minutes, at least 1.",
            ),
            RecipeError::ZeroMinutes(TimeField::Cook) => (
                &mut self.cook_minutes,
                "Cook time must be a whole number of minutes, at least 1.",
            ),
            RecipeError::ZeroMinutes(TimeField::Total) => (
                &mut self.total_minutes,
                "Total time must be a whole number of minutes, at least 1.",
            ),
            RecipeError::InvalidSourceUrl(_) => (
                &mut self.source_url,
                "The source URL must start with http:// or https://.",
            ),
            RecipeError::EmptyIngredientText => {
                (&mut self.ingredients, "Ingredient lines must not be empty.")
            }
            RecipeError::InvalidGrams(_) => (
                &mut self.ingredients,
                "An ingredient's weight must be greater than 0.",
            ),
            RecipeError::EmptyStepText => (&mut self.steps, "Steps must not be empty."),
        };
        field.get_or_insert(message);
    }
}

impl RecipeForm {
    /// Validates every field on its own and builds the draft. Ingredient
    /// lines keep the food matches of `old_ingredients` (see
    /// [`keep_matches`]); a new recipe passes an empty slice.
    ///
    /// # Errors
    ///
    /// Returns a message for each field that is invalid.
    pub fn to_draft(
        &self,
        old_ingredients: &[Ingredient],
    ) -> Result<RecipeDraft, Box<FieldErrors>> {
        let mut errors = FieldErrors::default();

        let name = errors.check(RecipeName::new(&self.name));
        let servings = errors.check(
            parse_number(&self.servings)
                .ok_or(RecipeError::ZeroServings)
                .and_then(Servings::new),
        );
        let source_url = errors.check(
            Some(self.source_url.trim())
                .filter(|url| !url.is_empty())
                .map(SourceUrl::new)
                .transpose(),
        );
        let prep = errors.check(parse_minutes(&self.prep_minutes, TimeField::Prep));
        let cook = errors.check(parse_minutes(&self.cook_minutes, TimeField::Cook));
        let total = errors.check(parse_minutes(&self.total_minutes, TimeField::Total));
        let times = match (prep, cook, total) {
            (Some(prep), Some(cook), Some(total)) => errors.check(Times::new(prep, cook, total)),
            _ => None,
        };

        let ingredient_lines = parse_ingredients(&self.ingredients);
        let matches = keep_matches(old_ingredients, &ingredient_lines);
        let ingredients = errors.check(
            ingredient_lines
                .iter()
                .zip(matches)
                .map(|((section, text), food)| IngredientDraft::new(section.as_deref(), text, food))
                .collect::<Result<Vec<_>, _>>(),
        );
        let steps = errors.check(
            parse_steps(&self.steps)
                .iter()
                .map(|(section, text)| Step::new(section.as_deref(), text))
                .collect::<Result<Vec<_>, _>>(),
        );

        match (name, servings, source_url, times, ingredients, steps) {
            (
                Some(name),
                Some(servings),
                Some(source_url),
                Some(times),
                Some(ingredients),
                Some(steps),
            ) => Ok(RecipeDraft {
                name,
                description: Description::new(&self.description),
                servings,
                source_url,
                times,
                ingredients,
                steps,
            }),
            _ => Err(Box::new(errors)),
        }
    }
}

/// A whole number from trimmed text, or `None` if it isn't one or is over
/// `u32::MAX`.
fn parse_number(text: &str) -> Option<u32> {
    text.trim().parse().ok()
}

/// An optional time: empty gives `None`, anything other than a positive
/// whole number gives the field's error.
fn parse_minutes(text: &str, field: TimeField) -> Result<Option<u32>, RecipeError> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    match parse_number(text) {
        Some(minutes) if minutes > 0 => Ok(Some(minutes)),
        _ => Err(RecipeError::ZeroMinutes(field)),
    }
}

/// Minutes as "45 min", "1 h" or "1 h 15 min".
#[must_use]
pub fn format_minutes(minutes: u32) -> String {
    let (hours, minutes) = (minutes / 60, minutes % 60);
    match (hours, minutes) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// kcal as a whole number.
#[must_use]
pub fn format_kcal(kcal: f64) -> String {
    format!("{kcal:.0}")
}

/// Grams with one decimal.
#[must_use]
pub fn format_grams(grams: f64) -> String {
    format!("{grams:.1}")
}

#[cfg(test)]
mod tests {
    use recipe_domain::food::{Food, FoodSource, Nutrients};
    use recipe_import::ImportedStep;

    use super::*;

    fn line(section: Option<&str>, text: &str) -> Line {
        (section.map(str::to_owned), text.to_owned())
    }

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|(_, text)| text.as_str()).collect()
    }

    #[test]
    fn lines_before_any_heading_have_no_section() {
        assert_eq!(
            parse_ingredients("500 g köttfärs\n1 gul lök"),
            vec![line(None, "500 g köttfärs"), line(None, "1 gul lök")]
        );
    }

    #[test]
    fn a_heading_applies_until_the_next_heading() {
        assert_eq!(
            parse_ingredients("salt\n# Sås\n2 dl grädde\n1 msk soja\n# Servering\npersilja"),
            vec![
                line(None, "salt"),
                line(Some("Sås"), "2 dl grädde"),
                line(Some("Sås"), "1 msk soja"),
                line(Some("Servering"), "persilja"),
            ]
        );
    }

    #[test]
    fn a_lone_hash_ends_the_section() {
        assert_eq!(
            parse_ingredients("# Sås\ngrädde\n#\nsalt\n  #  \npeppar"),
            vec![
                line(Some("Sås"), "grädde"),
                line(None, "salt"),
                line(None, "peppar"),
            ]
        );
    }

    #[test]
    fn a_heading_without_lines_is_ignored() {
        assert_eq!(
            parse_ingredients("# Tom\n# Sås\ngrädde\n# Sist"),
            vec![line(Some("Sås"), "grädde")]
        );
    }

    #[test]
    fn a_hash_without_a_space_is_a_normal_line() {
        assert_eq!(
            parse_ingredients("#Sås\ngrädde"),
            vec![line(None, "#Sås"), line(None, "grädde")]
        );
    }

    #[test]
    fn blank_lines_are_ignored_and_lines_are_trimmed() {
        assert_eq!(
            parse_ingredients("\n  salt  \n\n \t \n#   Sås  \n  grädde\n"),
            vec![line(None, "salt"), line(Some("Sås"), "grädde")]
        );
    }

    #[test]
    fn windows_line_endings_are_handled() {
        assert_eq!(
            parse_ingredients("# Sås\r\ngrädde\r\n\r\n#\r\nsalt\r\n"),
            vec![line(Some("Sås"), "grädde"), line(None, "salt")]
        );
    }

    #[test]
    fn list_markers_are_removed() {
        assert_eq!(
            texts(&parse_ingredients(
                "- salt\n* peppar\n• dill\n-\n *  \n-salt"
            )),
            vec!["salt", "peppar", "dill", "-salt"]
        );
    }

    #[test]
    fn repeated_markers_and_markers_before_a_heading_are_removed() {
        assert_eq!(
            parse_ingredients("- # Sås\n- - salt\n* • peppar"),
            vec![line(Some("Sås"), "salt"), line(Some("Sås"), "peppar")]
        );
    }

    #[test]
    fn ingredients_keep_leading_numbers() {
        assert_eq!(
            texts(&parse_ingredients("1. salt\n2 dl grädde")),
            vec!["1. salt", "2 dl grädde"]
        );
    }

    #[test]
    fn step_numbers_are_removed() {
        assert_eq!(
            texts(&parse_steps("1. Koka.\n2) Rör.\n10. Servera.\n- 3. Vänta.")),
            vec!["Koka.", "Rör.", "Servera.", "Vänta."]
        );
    }

    #[test]
    fn decimals_are_not_step_numbers() {
        assert_eq!(
            texts(&parse_steps("1.5 dl vatten\n2)x\n3 ägg")),
            vec!["1.5 dl vatten", "2)x", "3 ägg"]
        );
    }

    #[test]
    fn repeated_step_numbers_are_removed() {
        assert_eq!(
            parse_steps("1. 2. Mix\n1. # Sås\n2. - Rör.\n3."),
            vec![line(None, "Mix"), line(Some("Sås"), "Rör.")]
        );
    }

    fn ingredient(section: Option<&str>, text: &str) -> Ingredient {
        Ingredient::new(section, text, None).unwrap()
    }

    fn step(section: Option<&str>, text: &str) -> Step {
        Step::new(section, text).unwrap()
    }

    #[test]
    fn ingredients_render_with_headings_when_the_section_changes() {
        let ingredients = [
            ingredient(None, "salt"),
            ingredient(Some("Sås"), "grädde"),
            ingredient(Some("Sås"), "soja"),
            ingredient(None, "peppar"),
            ingredient(Some("Servering"), "dill"),
        ];
        assert_eq!(
            ingredients_text(&ingredients),
            "salt\n# Sås\ngrädde\nsoja\n#\npeppar\n# Servering\ndill"
        );
    }

    #[test]
    fn rendering_nothing_gives_empty_text() {
        assert_eq!(ingredients_text(&[]), "");
        assert_eq!(steps_text(&[]), "");
    }

    #[test]
    fn newlines_in_stored_texts_render_as_spaces() {
        let ingredients = [ingredient(Some("Sås\noch topping"), "2 dl\r\ngrädde")];
        assert_eq!(
            ingredients_text(&ingredients),
            "# Sås och topping\n2 dl grädde"
        );
        assert_eq!(
            parse_ingredients(&ingredients_text(&ingredients)),
            vec![line(Some("Sås och topping"), "2 dl grädde")]
        );
    }

    #[test]
    fn lone_carriage_returns_and_blank_lines_render_as_one_space() {
        let steps = [step(Some("Sås\rtopping"), "Koka.\rRör.\n\nServera.")];
        assert_eq!(steps_text(&steps), "# Sås topping\nKoka. Rör. Servera.");
    }

    #[test]
    fn ingredients_round_trip() {
        let ingredients = [
            ingredient(None, "salt"),
            ingredient(Some("Sås"), "1.5 dl grädde"),
            ingredient(Some("Sås"), "#soja"),
            ingredient(None, "peppar"),
            ingredient(Some("Servering"), "dill"),
        ];
        let parsed = parse_ingredients(&ingredients_text(&ingredients));
        let expected: Vec<Line> = ingredients
            .iter()
            .map(|i| line(i.section(), i.text()))
            .collect();
        assert_eq!(parsed, expected);
    }

    #[test]
    fn steps_round_trip() {
        let steps = [
            step(Some("Potatismos"), "Koka potatisen."),
            step(Some("Potatismos"), "Mosa."),
            step(None, "Servera."),
            step(Some("Sås"), "Rör ner 1.5 dl grädde."),
        ];
        let text = steps_text(&steps);
        assert_eq!(
            text,
            "# Potatismos\nKoka potatisen.\nMosa.\n#\nServera.\n# Sås\nRör ner 1.5 dl grädde."
        );
        let expected: Vec<Line> = steps.iter().map(|s| line(s.section(), s.text())).collect();
        assert_eq!(parse_steps(&text), expected);
    }

    fn food(id: i64) -> Food {
        Food {
            id: FoodId::new(id),
            source: FoodSource::Livsmedelsverket,
            name: "Salt".to_owned(),
            name_en: None,
            nutrients: Nutrients::new(0.0, 0.0, 0.0, 0.0).unwrap(),
        }
    }

    fn grams(grams: f64) -> Grams {
        Grams::new(grams).unwrap()
    }

    fn matched(section: Option<&str>, text: &str, id: i64, g: f64) -> Ingredient {
        Ingredient::new(section, text, Some((food(id), grams(g)))).unwrap()
    }

    #[test]
    fn unchanged_lines_keep_their_match_and_changed_lines_lose_it() {
        let old = [
            matched(Some("Sås"), "2 dl grädde", 1, 200.0),
            matched(None, "1 gul lök", 2, 100.0),
            ingredient(None, "salt"),
        ];
        let new = parse_ingredients("2 dl grädde\n2 gula lökar\nsalt\npeppar");
        assert_eq!(
            keep_matches(&old, &new),
            vec![Some((FoodId::new(1), grams(200.0))), None, None, None]
        );
    }

    #[test]
    fn reordered_lines_keep_their_match() {
        let old = [
            matched(None, "grädde", 1, 200.0),
            matched(None, "lök", 2, 100.0),
        ];
        let new = parse_ingredients("lök\n# Sås\ngrädde");
        assert_eq!(
            keep_matches(&old, &new),
            vec![
                Some((FoodId::new(2), grams(100.0))),
                Some((FoodId::new(1), grams(200.0))),
            ]
        );
    }

    #[test]
    fn duplicate_lines_pair_in_order_and_use_each_match_once() {
        let old = [
            matched(None, "1 tsk salt", 1, 5.0),
            matched(Some("Sås"), "1 tsk salt", 2, 6.0),
        ];
        let new = parse_ingredients("1 tsk salt\n1 tsk salt\n1 tsk salt");
        assert_eq!(
            keep_matches(&old, &new),
            vec![
                Some((FoodId::new(1), grams(5.0))),
                Some((FoodId::new(2), grams(6.0))),
                None,
            ]
        );
    }

    #[test]
    fn a_stored_text_with_a_newline_keeps_its_match_when_unchanged() {
        let old = [matched(Some("Sås"), "2 dl\r\ngrädde", 1, 200.0)];
        let new = parse_ingredients(&ingredients_text(&old));
        assert_eq!(
            keep_matches(&old, &new),
            vec![Some((FoodId::new(1), grams(200.0)))]
        );
    }

    #[test]
    fn a_stored_text_with_a_list_marker_keeps_its_match_when_unchanged() {
        let old = [
            matched(None, "- salt", 1, 5.0),
            matched(None, "• - peppar", 2, 1.0),
        ];
        let new = parse_ingredients(&ingredients_text(&old));
        assert_eq!(
            keep_matches(&old, &new),
            vec![
                Some((FoodId::new(1), grams(5.0))),
                Some((FoodId::new(2), grams(1.0))),
            ]
        );
    }

    #[test]
    fn a_stored_text_that_parses_as_a_heading_cannot_pair() {
        let old = [matched(None, "# Sås", 1, 5.0)];
        let new = parse_ingredients("Sås\n# Sås\n# Sås");
        assert_eq!(keep_matches(&old, &new), vec![None]);
    }

    fn valid_form() -> RecipeForm {
        RecipeForm {
            name: " Köttfärssås ".to_owned(),
            description: "Gott.".to_owned(),
            servings: "4".to_owned(),
            source_url: "https://example.com/r".to_owned(),
            prep_minutes: "10".to_owned(),
            cook_minutes: String::new(),
            total_minutes: "40".to_owned(),
            ingredients: "500 g köttfärs\n# Sås\n- 2 dl grädde".to_owned(),
            steps: "1. Bryn.\n2. Rör.".to_owned(),
        }
    }

    #[test]
    fn a_valid_form_gives_a_draft() {
        let draft = valid_form().to_draft(&[]).unwrap();
        assert_eq!(draft.name.as_str(), "Köttfärssås");
        assert_eq!(draft.description.unwrap().as_str(), "Gott.");
        assert_eq!(draft.servings.get(), 4);
        assert_eq!(draft.source_url.unwrap().as_str(), "https://example.com/r");
        assert_eq!(draft.times, Times::new(Some(10), None, Some(40)).unwrap());
        assert_eq!(
            draft.ingredients,
            vec![
                IngredientDraft::new(None, "500 g köttfärs", None).unwrap(),
                IngredientDraft::new(Some("Sås"), "2 dl grädde", None).unwrap(),
            ]
        );
        assert_eq!(draft.steps, vec![step(None, "Bryn."), step(None, "Rör.")]);
    }

    #[test]
    fn empty_optional_fields_give_none_and_empty_lists() {
        let form = RecipeForm {
            name: "Te".to_owned(),
            servings: "1".to_owned(),
            source_url: "  ".to_owned(),
            prep_minutes: " ".to_owned(),
            ..RecipeForm::default()
        };
        let draft = form.to_draft(&[]).unwrap();
        assert_eq!(draft.description, None);
        assert_eq!(draft.source_url, None);
        assert_eq!(draft.times, Times::default());
        assert_eq!(draft.ingredients, []);
        assert_eq!(draft.steps, []);
    }

    #[test]
    fn numbers_with_surrounding_spaces_are_accepted() {
        let form = RecipeForm {
            servings: " 6 ".to_owned(),
            prep_minutes: "\t15 ".to_owned(),
            cook_minutes: " 20".to_owned(),
            total_minutes: "35 ".to_owned(),
            ..valid_form()
        };
        let draft = form.to_draft(&[]).unwrap();
        assert_eq!(draft.servings.get(), 6);
        assert_eq!(
            draft.times,
            Times::new(Some(15), Some(20), Some(35)).unwrap()
        );
    }

    #[test]
    fn the_draft_keeps_old_matches() {
        let old = [matched(None, "2 dl grädde", 1, 200.0)];
        let draft = valid_form().to_draft(&old).unwrap();
        assert_eq!(draft.ingredients[0].food(), None);
        assert_eq!(
            draft.ingredients[1].food(),
            Some((FoodId::new(1), grams(200.0)))
        );
    }

    #[test]
    fn each_invalid_field_gives_its_message() {
        let cases = [
            (
                RecipeForm {
                    name: "  ".to_owned(),
                    ..valid_form()
                },
                FieldErrors {
                    name: Some("Name is required."),
                    ..FieldErrors::default()
                },
            ),
            (
                RecipeForm {
                    servings: "0".to_owned(),
                    ..valid_form()
                },
                FieldErrors {
                    servings: Some("Servings must be a whole number of at least 1."),
                    ..FieldErrors::default()
                },
            ),
            (
                RecipeForm {
                    source_url: "www.example.com".to_owned(),
                    ..valid_form()
                },
                FieldErrors {
                    source_url: Some("The source URL must start with http:// or https://."),
                    ..FieldErrors::default()
                },
            ),
            (
                RecipeForm {
                    prep_minutes: "0".to_owned(),
                    ..valid_form()
                },
                FieldErrors {
                    prep_minutes: Some("Prep time must be a whole number of minutes, at least 1."),
                    ..FieldErrors::default()
                },
            ),
            (
                RecipeForm {
                    cook_minutes: "0".to_owned(),
                    ..valid_form()
                },
                FieldErrors {
                    cook_minutes: Some("Cook time must be a whole number of minutes, at least 1."),
                    ..FieldErrors::default()
                },
            ),
            (
                RecipeForm {
                    total_minutes: "0".to_owned(),
                    ..valid_form()
                },
                FieldErrors {
                    total_minutes: Some(
                        "Total time must be a whole number of minutes, at least 1.",
                    ),
                    ..FieldErrors::default()
                },
            ),
        ];
        for (form, expected) in cases {
            assert_eq!(form.to_draft(&[]), Err(Box::new(expected)), "{form:?}");
        }
    }

    #[test]
    fn non_numeric_and_too_large_numbers_give_the_same_messages() {
        for value in ["abc", "-1", "1.5", "4 st", "4294967296"] {
            let form = RecipeForm {
                servings: value.to_owned(),
                cook_minutes: value.to_owned(),
                ..valid_form()
            };
            assert_eq!(
                form.to_draft(&[]),
                Err(Box::new(FieldErrors {
                    servings: Some("Servings must be a whole number of at least 1."),
                    cook_minutes: Some("Cook time must be a whole number of minutes, at least 1."),
                    ..FieldErrors::default()
                })),
                "{value:?}"
            );
        }
    }

    #[test]
    fn several_errors_show_at_once_including_two_times() {
        let form = RecipeForm {
            name: String::new(),
            servings: String::new(),
            source_url: "ftp://x".to_owned(),
            prep_minutes: "0".to_owned(),
            cook_minutes: "10".to_owned(),
            total_minutes: "x".to_owned(),
            ..valid_form()
        };
        assert_eq!(
            form.to_draft(&[]),
            Err(Box::new(FieldErrors {
                name: Some("Name is required."),
                servings: Some("Servings must be a whole number of at least 1."),
                source_url: Some("The source URL must start with http:// or https://."),
                prep_minutes: Some("Prep time must be a whole number of minutes, at least 1."),
                total_minutes: Some("Total time must be a whole number of minutes, at least 1."),
                ..FieldErrors::default()
            }))
        );
    }

    #[test]
    fn a_missing_field_is_empty() {
        assert_eq!(
            RecipeForm::default().to_draft(&[]),
            Err(Box::new(FieldErrors {
                name: Some("Name is required."),
                servings: Some("Servings must be a whole number of at least 1."),
                ..FieldErrors::default()
            }))
        );
    }

    #[test]
    fn line_errors_map_to_messages() {
        let mut errors = FieldErrors::default();
        errors.add(&RecipeError::EmptyIngredientText);
        errors.add(&RecipeError::EmptyStepText);
        assert_eq!(
            errors,
            FieldErrors {
                ingredients: Some("Ingredient lines must not be empty."),
                steps: Some("Steps must not be empty."),
                ..FieldErrors::default()
            }
        );

        let mut errors = FieldErrors::default();
        errors.add(&RecipeError::InvalidGrams(0.0));
        assert_eq!(
            errors,
            FieldErrors {
                ingredients: Some("An ingredient's weight must be greater than 0."),
                ..FieldErrors::default()
            }
        );
    }

    fn imported_step(section: Option<&str>, text: &str) -> ImportedStep {
        ImportedStep {
            section: section.map(str::to_owned),
            text: text.to_owned(),
        }
    }

    #[test]
    fn an_imported_recipe_fills_every_field() {
        let recipe = ImportedRecipe {
            name: Some("Testgryta".to_owned()),
            description: Some("En gryta.".to_owned()),
            servings: Some(4),
            prep_minutes: Some(15),
            cook_minutes: Some(60),
            total_minutes: Some(75),
            ingredients: vec!["2 st rödbetor".to_owned(), "1 dl grädde".to_owned()],
            steps: vec![
                imported_step(None, "Skala."),
                imported_step(Some("Grytan"), "Koka."),
                imported_step(Some("Grytan"), "Smaka av."),
                imported_step(Some("Servering"), "Toppa."),
                imported_step(None, "Servera."),
            ],
        };

        assert_eq!(
            form_from_import(&recipe, "https://example.com/gryta"),
            RecipeForm {
                name: "Testgryta".to_owned(),
                description: "En gryta.".to_owned(),
                servings: "4".to_owned(),
                source_url: "https://example.com/gryta".to_owned(),
                prep_minutes: "15".to_owned(),
                cook_minutes: "60".to_owned(),
                total_minutes: "75".to_owned(),
                ingredients: "2 st rödbetor\n1 dl grädde".to_owned(),
                steps: "Skala.\n# Grytan\nKoka.\nSmaka av.\n# Servering\nToppa.\n#\nServera."
                    .to_owned(),
            }
        );
    }

    #[test]
    fn missing_imported_fields_stay_empty() {
        assert_eq!(
            form_from_import(&ImportedRecipe::default(), "https://example.com/r"),
            RecipeForm {
                source_url: "https://example.com/r".to_owned(),
                ..RecipeForm::default()
            }
        );
    }

    #[test]
    fn imported_text_is_not_escaped_and_parses_back_as_shown() {
        let recipe = ImportedRecipe {
            ingredients: vec!["- 2 ägg".to_owned(), "# Sås".to_owned(), "salt".to_owned()],
            steps: vec![
                imported_step(Some("Deg"), "1. Värm ugnen."),
                imported_step(Some("Deg"), "• Blanda."),
            ],
            ..ImportedRecipe::default()
        };

        let form = form_from_import(&recipe, "");

        assert_eq!(form.ingredients, "- 2 ägg\n# Sås\nsalt");
        assert_eq!(form.steps, "# Deg\n1. Värm ugnen.\n• Blanda.");
        assert_eq!(
            parse_ingredients(&form.ingredients),
            vec![line(None, "2 ägg"), line(Some("Sås"), "salt")]
        );
        assert_eq!(
            parse_steps(&form.steps),
            vec![
                line(Some("Deg"), "Värm ugnen."),
                line(Some("Deg"), "Blanda.")
            ]
        );
    }

    #[test]
    fn minutes_format_as_hours_and_minutes() {
        for (minutes, expected) in [
            (45, "45 min"),
            (60, "1 h"),
            (75, "1 h 15 min"),
            (120, "2 h"),
        ] {
            assert_eq!(format_minutes(minutes), expected, "{minutes}");
        }
    }

    #[test]
    fn kcal_round_to_whole_numbers() {
        assert_eq!(format_kcal(149.4), "149");
        assert_eq!(format_kcal(149.6), "150");
    }

    #[test]
    fn grams_round_to_one_decimal() {
        assert_eq!(format_grams(7.44), "7.4");
        assert_eq!(format_grams(7.46), "7.5");
    }
}
