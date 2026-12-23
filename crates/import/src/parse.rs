//! Reads the schema.org `Recipe` from a page's JSON-LD and cleans up its
//! text. Each field has its own small function, tested on its own.

use jiff::{Span, SpanRelativeTo};
use scraper::{Html, Selector};
use serde_json::Value;

/// A recipe read from a web page. Every field may be missing: the user
/// reviews and completes it in the recipe form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportedRecipe {
    pub name: Option<String>,
    pub description: Option<String>,
    pub servings: Option<u32>,
    pub prep_minutes: Option<u32>,
    pub cook_minutes: Option<u32>,
    pub total_minutes: Option<u32>,
    pub ingredients: Vec<String>,
    pub steps: Vec<ImportedStep>,
}

/// A step of an imported recipe, in the section it belongs to, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedStep {
    pub section: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("no recipe found")]
    NoRecipe,
    #[error("the page lists recipes but has no recipe")]
    RecipeList,
}

/// Reads the first schema.org `Recipe` in the page's JSON-LD scripts.
/// Scripts that aren't valid JSON or hold no recipe are skipped.
///
/// # Errors
///
/// [`ParseError::RecipeList`] if no script holds a `Recipe` but one holds an
/// `ItemList`, and [`ParseError::NoRecipe`] if no script holds either.
pub fn parse_recipe(html: &str) -> Result<ImportedRecipe, ParseError> {
    let values = json_ld_values(html);
    if let Some(recipe) = values.iter().find_map(find_recipe) {
        return Ok(recipe_from_json(recipe));
    }
    if values.iter().any(has_item_list) {
        Err(ParseError::RecipeList)
    } else {
        Err(ParseError::NoRecipe)
    }
}

/// The contents of every `<script type="application/ld+json">` that is
/// valid JSON.
fn json_ld_values(html: &str) -> Vec<Value> {
    let document = Html::parse_document(html);
    let selector =
        Selector::parse(r#"script[type="application/ld+json" i]"#).expect("the selector is valid");
    document
        .select(&selector)
        .filter_map(|script| serde_json::from_str(&script.text().collect::<String>()).ok())
        .collect()
}

/// The first `Recipe` in a JSON-LD value: the value itself, an item of a
/// top-level array, or an item of `@graph`.
fn find_recipe(value: &Value) -> Option<&Value> {
    match value {
        Value::Array(items) => items.iter().find_map(find_recipe),
        Value::Object(_) if has_type(value, "Recipe") => Some(value),
        Value::Object(object) => object.get("@graph").and_then(find_recipe),
        _ => None,
    }
}

/// Whether a JSON-LD value holds an `ItemList` in the same places as
/// [`find_recipe`] looks: the value itself, an item of a top-level array, or
/// an item of `@graph`.
fn has_item_list(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(has_item_list),
        Value::Object(_) if has_type(value, "ItemList") => true,
        Value::Object(object) => object.get("@graph").is_some_and(has_item_list),
        _ => false,
    }
}

/// Whether `@type` is `name`, or an array that contains it.
fn has_type(value: &Value, name: &str) -> bool {
    match value.get("@type") {
        Some(Value::String(kind)) => kind == name,
        Some(Value::Array(kinds)) => kinds.iter().any(|kind| kind.as_str() == Some(name)),
        _ => false,
    }
}

fn recipe_from_json(recipe: &Value) -> ImportedRecipe {
    let minutes = |key| {
        recipe
            .get(key)
            .and_then(Value::as_str)
            .and_then(duration_minutes)
    };
    ImportedRecipe {
        name: text_field(recipe, "name"),
        description: text_field(recipe, "description"),
        servings: recipe.get("recipeYield").and_then(servings),
        prep_minutes: minutes("prepTime"),
        cook_minutes: minutes("cookTime"),
        total_minutes: minutes("totalTime"),
        ingredients: recipe
            .get("recipeIngredient")
            .map_or_else(Vec::new, ingredient_lines),
        steps: recipe
            .get("recipeInstructions")
            .map_or_else(Vec::new, instruction_steps),
    }
}

/// A string field, cleaned up, or `None` if it is missing or empty.
fn text_field(value: &Value, key: &str) -> Option<String> {
    let text = clean_text(value.get(key)?.as_str()?);
    (!text.is_empty()).then_some(text)
}

/// The first whole number in `recipeYield`: a number, a string such as
/// "4 portioner" or "4–6", or the first array item that has one. A negative
/// number gives `None`.
fn servings(value: &Value) -> Option<u32> {
    match value {
        Value::Number(number) if number.as_f64().is_some_and(|n| n >= 0.0) => {
            first_whole_number(&number.to_string())
        }
        Value::String(text) => first_whole_number(text),
        Value::Array(items) => items.iter().find_map(servings),
        _ => None,
    }
}

fn first_whole_number(text: &str) -> Option<u32> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let digits = &text[start..];
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse().ok()
}

/// An ISO 8601 duration such as `PT1H30M` in whole minutes, rounded up,
/// with a day counted as 24 hours. Durations with months or years, zero,
/// negative or unparseable durations give `None`.
fn duration_minutes(text: &str) -> Option<u32> {
    let span: Span = text.trim().parse().ok()?;
    if span.is_zero() || span.is_negative() {
        return None;
    }
    let duration = span.to_duration(SpanRelativeTo::days_are_24_hours()).ok()?;
    let seconds = duration.as_secs() + i64::from(duration.subsec_nanos() > 0);
    u32::try_from((seconds + 59) / 60).ok()
}

/// The ingredient lines of `recipeIngredient`, cleaned up, without empty
/// lines.
fn ingredient_lines(value: &Value) -> Vec<String> {
    let lines: Vec<&str> = match value {
        Value::String(line) => vec![line],
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    lines
        .into_iter()
        .map(clean_text)
        .filter(|line| !line.is_empty())
        .collect()
}

/// The steps of `recipeInstructions`: a string, `HowToStep`s,
/// `HowToSection`s, other lists with an `itemListElement` (such as an
/// `ItemList`), or arrays of any of them. A `HowToStep` is always one step,
/// even if it has an `itemListElement`.
fn instruction_steps(value: &Value) -> Vec<ImportedStep> {
    let mut steps = Vec::new();
    push_steps(value, None, &mut steps);
    steps
}

fn push_steps(value: &Value, section: Option<&str>, steps: &mut Vec<ImportedStep>) {
    let step = |text| ImportedStep {
        section: section.map(str::to_owned),
        text,
    };
    match value {
        Value::String(text) => steps.extend(split_steps(text).into_iter().map(step)),
        Value::Array(items) => {
            for item in items {
                push_steps(item, section, steps);
            }
        }
        Value::Object(_) if has_type(value, "HowToSection") => {
            let name = text_field(value, "name");
            if let Some(items) = value.get("itemListElement") {
                push_steps(items, name.as_deref(), steps);
            }
        }
        Value::Object(object)
            if object.contains_key("itemListElement") && !has_type(value, "HowToStep") =>
        {
            push_steps(&object["itemListElement"], section, steps);
        }
        Value::Object(_) => {
            if let Some(text) = text_field(value, "text").or_else(|| text_field(value, "name")) {
                steps.push(step(text));
            }
        }
        _ => {}
    }
}

/// Splits a string instruction into steps: `</p>`, `<br>`, `</li>` and
/// `</div>` count as line breaks, each line is cleaned up, and empty lines
/// are dropped.
fn split_steps(text: &str) -> Vec<String> {
    break_tags_to_newlines(text)
        .split(['\n', '\r'])
        .map(clean_text)
        .filter(|step| !step.is_empty())
        .collect()
}

fn break_tags_to_newlines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let tag = &rest[start..];
        let starts_tag = tag[1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '/' || c == '!');
        if !starts_tag {
            out.push('<');
            rest = &tag[1..];
            continue;
        }
        let Some(end) = tag.find('>') else {
            out.push_str(tag);
            return out;
        };
        if is_break_tag(&tag[1..end]) {
            out.push('\n');
        } else {
            out.push_str(&tag[..=end]);
        }
        rest = &tag[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Whether a tag (without `<` and `>`) is `<br>` or ends a paragraph, list
/// item or `div`.
fn is_break_tag(tag: &str) -> bool {
    let tag = tag.trim();
    let (closing, tag) = match tag.strip_prefix('/') {
        Some(tag) => (true, tag.trim_start()),
        None => (false, tag),
    };
    let name_end = tag
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(tag.len());
    let name = &tag[..name_end];
    name.eq_ignore_ascii_case("br")
        || (closing
            && ["p", "li", "div"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n)))
}

/// Replaces each HTML tag with a space, decodes entities, and collapses
/// whitespace to single spaces.
fn clean_text(text: &str) -> String {
    let fragment = Html::parse_fragment(text);
    let spaced = fragment.root_element().text().collect::<Vec<_>>().join(" ");
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn page(scripts: &[&str]) -> String {
        let scripts: String = scripts
            .iter()
            .flat_map(|json| ["<script type=\"application/ld+json\">", json, "</script>\n"])
            .collect();
        format!(
            "<!DOCTYPE html>\n<html lang=\"sv\"><head><title>Testsida</title>\n{scripts}</head>\
             <body><h1>Testsida</h1></body></html>"
        )
    }

    fn step(section: Option<&str>, text: &str) -> ImportedStep {
        ImportedStep {
            section: section.map(str::to_owned),
            text: text.to_owned(),
        }
    }

    // parse_recipe

    #[test]
    fn parses_a_page_shaped_like_a_recipe_site() {
        let html = page(&[
            r#"{"@context": "https://schema.org", "@type": "Organization", "name": "Exempelköket"}"#,
            r#"{ "@context": "https://schema.org", "broken": "#,
            r#"{
              "@context": "https://schema.org",
              "@graph": [
                {"@type": "WebSite", "name": "Exempelköket"},
                {"@type": "BreadcrumbList", "itemListElement": []},
                {
                  "@type": ["Recipe", "NewsArticle"],
                  "name": "Testgryta med r&ouml;dbetor",
                  "description": "En <b>enkel</b> gryta\nför   vardagen.",
                  "recipeYield": ["4", "4 portioner"],
                  "prepTime": "PT15M",
                  "cookTime": "PT1H",
                  "totalTime": "PT1H15M",
                  "recipeIngredient": ["2 st r&ouml;dbetor", "1 dl gr&auml;dde", " "],
                  "recipeInstructions": [
                    {"@type": "HowToSection", "name": "Grytan", "itemListElement": [
                      {"@type": "HowToStep", "text": "Skala rödbetorna."},
                      {"@type": "HowToStep", "text": "Koka i 20 min."}
                    ]},
                    {"@type": "HowToSection", "name": "Servering", "itemListElement": [
                      {"@type": "HowToStep", "text": "Toppa med gr&auml;dde."}
                    ]}
                  ]
                }
              ]
            }"#,
        ]);

        let recipe = parse_recipe(&html).unwrap();

        assert_eq!(
            recipe,
            ImportedRecipe {
                name: Some("Testgryta med rödbetor".to_owned()),
                description: Some("En enkel gryta för vardagen.".to_owned()),
                servings: Some(4),
                prep_minutes: Some(15),
                cook_minutes: Some(60),
                total_minutes: Some(75),
                ingredients: vec!["2 st rödbetor".to_owned(), "1 dl grädde".to_owned()],
                steps: vec![
                    step(Some("Grytan"), "Skala rödbetorna."),
                    step(Some("Grytan"), "Koka i 20 min."),
                    step(Some("Servering"), "Toppa med grädde."),
                ],
            }
        );
    }

    #[test]
    fn takes_the_first_recipe_of_a_top_level_array() {
        let html = page(&[r#"[
            {"@type": "WebPage", "name": "Sida"},
            {"@type": "Recipe", "name": "Första", "recipeInstructions": "Blanda."},
            {"@type": "Recipe", "name": "Andra"}
        ]"#]);

        let recipe = parse_recipe(&html).unwrap();

        assert_eq!(recipe.name.as_deref(), Some("Första"));
        assert_eq!(recipe.steps, vec![step(None, "Blanda.")]);
    }

    #[test]
    fn takes_the_first_recipe_across_scripts() {
        let html = page(&[
            "not json at all",
            r#"{"@type": "Recipe", "name": "Första"}"#,
            r#"{"@type": "Recipe", "name": "Andra"}"#,
        ]);

        assert_eq!(parse_recipe(&html).unwrap().name.as_deref(), Some("Första"));
    }

    #[test]
    fn finds_scripts_with_any_type_case_and_quoting() {
        let html = "<html><head>\
            <!-- <script type=\"application/ld+json\">{\"@type\": \"Recipe\", \"name\": \"Kommentar\"}</script> -->\
            <SCRIPT TYPE='Application/LD+JSON'>{\"@type\": \"Recipe\", \"name\": \"Versaler\"}</SCRIPT>\
            </head><body></body></html>";

        assert_eq!(
            parse_recipe(html).unwrap().name.as_deref(),
            Some("Versaler")
        );
    }

    #[test]
    fn ignores_other_script_types() {
        let html = "<script type=\"application/json\">{\"@type\": \"Recipe\", \"name\": \"X\"}</script>\
            <script>var x = {\"@type\": \"Recipe\"};</script>";

        assert_eq!(parse_recipe(html), Err(ParseError::NoRecipe));
    }

    #[test]
    fn a_page_without_a_recipe_is_an_error() {
        let html = page(&[
            r#"{"@type": "WebSite", "name": "Exempelköket"}"#,
            r#"{"@graph": [{"@type": "Article", "name": "Nyhet"}]}"#,
            "{ broken",
        ]);

        assert_eq!(parse_recipe(&html), Err(ParseError::NoRecipe));
    }

    #[test]
    fn a_page_without_json_ld_is_an_error() {
        assert_eq!(
            parse_recipe("<html><body><p>Ingen data</p></body></html>"),
            Err(ParseError::NoRecipe)
        );
        assert_eq!(parse_recipe(""), Err(ParseError::NoRecipe));
        assert_eq!(
            parse_recipe(r#"{"@type": "Recipe", "name": "Ren JSON"}"#),
            Err(ParseError::NoRecipe)
        );
    }

    #[test]
    fn a_page_shaped_like_a_recipe_category_page_is_a_recipe_list() {
        let html = page(&[r#"[
            {"@context": "https://schema.org", "@type": "Corporation", "name": "Exempelköket"},
            {
              "@context": "https://schema.org",
              "@type": "ItemList",
              "itemListElement": [
                {"@type": "ListItem", "position": 1, "url": "https://example.com/recept/kottbullar"},
                {"@type": "ListItem", "position": 2, "url": "https://example.com/recept/pannbiff"}
              ]
            },
            {"@context": "https://schema.org", "@type": "Article", "headline": "Köttbullar"}
        ]"#]);

        assert_eq!(parse_recipe(&html), Err(ParseError::RecipeList));
    }

    #[test]
    fn an_item_list_in_graph_is_a_recipe_list() {
        let html = page(&[r#"{"@graph": [
            {"@type": "WebSite", "name": "Exempelköket"},
            {"@type": "ItemList", "itemListElement": []}
        ]}"#]);

        assert_eq!(parse_recipe(&html), Err(ParseError::RecipeList));
    }

    #[test]
    fn an_item_list_with_several_types_is_a_recipe_list() {
        let html = page(&[r#"{"@type": ["CollectionPage", "ItemList"], "itemListElement": []}"#]);

        assert_eq!(parse_recipe(&html), Err(ParseError::RecipeList));
    }

    #[test]
    fn a_recipe_wins_over_an_item_list_in_another_script() {
        let list = r#"{"@type": "ItemList", "itemListElement": []}"#;
        let recipe = r#"{"@type": "Recipe", "name": "Gryta"}"#;

        for scripts in [[list, recipe], [recipe, list]] {
            assert_eq!(
                parse_recipe(&page(&scripts)).unwrap().name.as_deref(),
                Some("Gryta")
            );
        }
    }

    #[test]
    fn a_recipe_wins_over_an_item_list_in_the_same_array_or_graph() {
        let list = r#"{"@type": "ItemList", "name": "Fler recept", "itemListElement": []}"#;
        let recipe = r#"{"@type": "Recipe", "name": "Gryta"}"#;

        for json in [
            format!("[{list}, {recipe}]"),
            format!("[{recipe}, {list}]"),
            format!(r#"{{"@graph": [{list}, {recipe}]}}"#),
            format!(r#"{{"@graph": [{recipe}, {list}]}}"#),
        ] {
            assert_eq!(
                parse_recipe(&page(&[&json])).unwrap().name.as_deref(),
                Some("Gryta"),
                "{json}"
            );
        }
    }

    #[test]
    fn a_recipe_with_an_item_list_as_instructions_is_a_recipe() {
        let html = page(&[r#"{
            "@type": "Recipe",
            "name": "Gryta",
            "recipeInstructions": {"@type": "ItemList", "itemListElement": ["Blanda."]}
        }"#]);

        let recipe = parse_recipe(&html).unwrap();

        assert_eq!(recipe.name.as_deref(), Some("Gryta"));
        assert_eq!(recipe.steps, vec![step(None, "Blanda.")]);
    }

    #[test]
    fn a_page_with_only_a_breadcrumb_list_has_no_recipe() {
        let html = page(&[r#"{"@type": "BreadcrumbList", "itemListElement": [
            {"@type": "ListItem", "position": 1, "name": "Recept"}
        ]}"#]);

        assert_eq!(parse_recipe(&html), Err(ParseError::NoRecipe));
    }

    #[test]
    fn an_item_list_in_invalid_json_has_no_recipe() {
        let html = page(&[r#"{"@type": "ItemList", "itemListElement": [ "#]);

        assert_eq!(parse_recipe(&html), Err(ParseError::NoRecipe));
    }

    #[test]
    fn a_partial_recipe_is_filled_with_what_was_found() {
        let html = page(&[r#"{"@type": "Recipe", "description": "Bara en beskrivning."}"#]);

        assert_eq!(
            parse_recipe(&html).unwrap(),
            ImportedRecipe {
                description: Some("Bara en beskrivning.".to_owned()),
                ..ImportedRecipe::default()
            }
        );
    }

    #[test]
    fn fields_of_the_wrong_type_are_left_empty() {
        let html = page(&[r#"{
            "@type": "Recipe",
            "name": {"text": "Objekt"},
            "description": "   ",
            "recipeYield": {"value": 4},
            "prepTime": 15,
            "recipeIngredient": [1, null, "1 ägg"],
            "recipeInstructions": 42
        }"#]);

        assert_eq!(
            parse_recipe(&html).unwrap(),
            ImportedRecipe {
                ingredients: vec!["1 ägg".to_owned()],
                ..ImportedRecipe::default()
            }
        );
    }

    // find_recipe

    #[test]
    fn finds_a_top_level_recipe() {
        let value = json!({"@type": "Recipe", "name": "A"});
        assert_eq!(find_recipe(&value), Some(&value));
    }

    #[test]
    fn finds_a_recipe_with_several_types() {
        let value = json!({"@type": ["NewsArticle", "Recipe"], "name": "A"});
        assert_eq!(find_recipe(&value), Some(&value));
    }

    #[test]
    fn finds_a_recipe_in_an_array() {
        let value = json!([{"@type": "Person"}, {"@type": "Recipe", "name": "A"}]);
        assert_eq!(find_recipe(&value), Some(&value[1]));
    }

    #[test]
    fn finds_a_recipe_in_graph() {
        let value = json!({"@graph": [{"@type": "WebSite"}, {"@type": "Recipe", "name": "A"}]});
        assert_eq!(find_recipe(&value), Some(&value["@graph"][1]));
    }

    #[test]
    fn finds_a_recipe_in_graph_inside_an_array() {
        let value = json!([{"@graph": [{"@type": "Recipe", "name": "A"}]}]);
        assert_eq!(find_recipe(&value), Some(&value[0]["@graph"][0]));
    }

    #[test]
    fn finds_no_recipe_in_other_values() {
        for value in [
            json!({"@type": "WebSite"}),
            json!({"@type": ["WebPage", "Article"]}),
            json!({"@type": "recipe"}),
            json!({"name": "Ingen typ"}),
            json!({"@graph": []}),
            json!([]),
            json!("Recipe"),
            json!(null),
        ] {
            assert_eq!(find_recipe(&value), None, "{value}");
        }
    }

    // has_item_list

    #[test]
    fn finds_item_lists_where_recipes_are_looked_for() {
        for value in [
            json!({"@type": "ItemList", "itemListElement": []}),
            json!({"@type": ["CollectionPage", "ItemList"]}),
            json!([{"@type": "Person"}, {"@type": "ItemList"}]),
            json!({"@graph": [{"@type": "WebSite"}, {"@type": "ItemList"}]}),
            json!([{"@graph": [{"@type": "ItemList"}]}]),
        ] {
            assert!(has_item_list(&value), "{value}");
        }
    }

    #[test]
    fn finds_no_item_list_in_other_values() {
        for value in [
            json!({"@type": "BreadcrumbList", "itemListElement": []}),
            json!({"@type": "itemlist"}),
            json!({"@type": "Recipe", "recipeInstructions": {"@type": "ItemList"}}),
            json!({"name": "Ingen typ", "itemListElement": []}),
            json!({"@graph": []}),
            json!([]),
            json!("ItemList"),
            json!(null),
        ] {
            assert!(!has_item_list(&value), "{value}");
        }
    }

    // servings

    #[test]
    fn servings_from_yield() {
        for (value, expected) in [
            (json!(4), Some(4)),
            (json!("4"), Some(4)),
            (json!("4 portioner"), Some(4)),
            (json!("4-6 port"), Some(4)),
            (json!("4–6"), Some(4)),
            (json!("Ca 12 st"), Some(12)),
            (json!(["4", "4 portioner"]), Some(4)),
            (json!(["en sats", "6 bitar"]), Some(6)),
            (json!("en stor sats"), None),
            (json!(""), None),
            (json!([]), None),
            (json!(null), None),
            (json!({"value": 4}), None),
            (json!(4.0), Some(4)),
            (json!(0), Some(0)),
            (json!("0 portioner"), Some(0)),
            (json!(-4), None),
            (json!(-4.5), None),
        ] {
            assert_eq!(servings(&value), expected, "{value}");
        }
    }

    // duration_minutes

    #[test]
    fn minutes_from_durations() {
        for (text, expected) in [
            ("PT1H30M", Some(90)),
            ("PT90M", Some(90)),
            ("P0DT0H45M", Some(45)),
            ("P1DT2H", Some(1560)),
            ("PT30S", Some(1)),
            ("PT1M1S", Some(2)),
            (" PT20M ", Some(20)),
            ("P1M", None),
            ("P1Y", None),
            ("PT0M", None),
            ("-PT10M", None),
            ("xyz", None),
            ("PT", None),
            ("", None),
        ] {
            assert_eq!(duration_minutes(text), expected, "{text}");
        }
    }

    // ingredient_lines

    #[test]
    fn ingredient_lines_are_cleaned_up() {
        let value = json!([
            "2 dl  mj&ouml;lk",
            "1 <b>stort</b> &auml;gg",
            "  ",
            "Salt &amp; peppar\n",
        ]);

        assert_eq!(
            ingredient_lines(&value),
            vec!["2 dl mjölk", "1 stort ägg", "Salt & peppar"]
        );
    }

    #[test]
    fn a_single_ingredient_string_is_one_line() {
        assert_eq!(ingredient_lines(&json!("1 ägg")), vec!["1 ägg"]);
        assert_eq!(ingredient_lines(&json!(null)), Vec::<String>::new());
    }

    // instruction_steps

    #[test]
    fn a_string_with_line_breaks_is_split_into_steps() {
        assert_eq!(
            instruction_steps(&json!("Värm ugnen.\nBlanda.")),
            vec![step(None, "Värm ugnen."), step(None, "Blanda.")]
        );
    }

    #[test]
    fn a_string_with_paragraphs_is_split_into_steps() {
        assert_eq!(
            instruction_steps(&json!("<p>Värm ugnen.</p><p>Blanda.</p>")),
            vec![step(None, "Värm ugnen."), step(None, "Blanda.")]
        );
    }

    #[test]
    fn a_string_with_br_is_split_into_steps() {
        assert_eq!(
            instruction_steps(&json!("Värm<br>ugnen")),
            vec![step(None, "Värm"), step(None, "ugnen")]
        );
        assert_eq!(
            instruction_steps(&json!("Värm<BR/>ugnen<br />nu")),
            vec![step(None, "Värm"), step(None, "ugnen"), step(None, "nu")]
        );
        assert_eq!(
            instruction_steps(&json!("Värm till < 200 grader<br>Blanda.")),
            vec![step(None, "Värm till < 200 grader"), step(None, "Blanda.")]
        );
        assert_eq!(
            instruction_steps(&json!("Mindre än <3 min<br>Servera <")),
            vec![step(None, "Mindre än <3 min"), step(None, "Servera <")]
        );
    }

    #[test]
    fn inline_tags_in_a_string_become_spaces() {
        assert_eq!(
            instruction_steps(&json!("Värm <b>ugnen</b> nu")),
            vec![step(None, "Värm ugnen nu")]
        );
    }

    #[test]
    fn a_string_with_a_list_is_split_into_steps() {
        assert_eq!(
            instruction_steps(&json!("<ol><li>A</li><li>B</li></ol>")),
            vec![step(None, "A"), step(None, "B")]
        );
    }

    #[test]
    fn a_string_with_divs_is_split_into_steps() {
        assert_eq!(
            instruction_steps(&json!("<div>A</div>\r\n<div class=\"x\">B</DIV >")),
            vec![step(None, "A"), step(None, "B")]
        );
    }

    #[test]
    fn an_array_of_strings_is_split_into_steps() {
        assert_eq!(
            instruction_steps(&json!(["Värm ugnen.\nSkala.", "", "<p>Blanda.</p>"])),
            vec![
                step(None, "Värm ugnen."),
                step(None, "Skala."),
                step(None, "Blanda."),
            ]
        );
    }

    #[test]
    fn a_how_to_step_stays_one_step() {
        assert_eq!(
            instruction_steps(&json!([
                {"@type": "HowToStep", "text": "A\nB"},
                {"@type": "HowToStep", "text": "A<br>B"},
                {"@type": "HowToStep", "text": "<p>A</p><p>B</p>"},
            ])),
            vec![step(None, "A B"), step(None, "A B"), step(None, "A B")]
        );
    }

    #[test]
    fn a_how_to_step_falls_back_to_its_name() {
        assert_eq!(
            instruction_steps(&json!([
                {"@type": "HowToStep", "name": "Bara namn"},
                {"@type": "HowToStep", "name": "Namn", "text": "Text"},
                {"@type": "HowToStep", "name": "Namn", "text": " <br> "},
                {"@type": "HowToStep"},
            ])),
            vec![
                step(None, "Bara namn"),
                step(None, "Text"),
                step(None, "Namn"),
            ]
        );
    }

    #[test]
    fn how_to_sections_name_their_steps() {
        assert_eq!(
            instruction_steps(&json!([
                {"@type": "HowToStep", "text": "Förbered."},
                {"@type": "HowToSection", "name": "Deg", "itemListElement": [
                    {"@type": "HowToStep", "text": "Knåda."},
                    "Låt jäsa.\nForma."
                ]},
                {"@type": "HowToSection", "name": "Fyllning", "itemListElement": [
                    {"@type": "HowToStep", "text": "Blanda."}
                ]},
                {"@type": "HowToStep", "text": "Grädda."},
            ])),
            vec![
                step(None, "Förbered."),
                step(Some("Deg"), "Knåda."),
                step(Some("Deg"), "Låt jäsa."),
                step(Some("Deg"), "Forma."),
                step(Some("Fyllning"), "Blanda."),
                step(None, "Grädda."),
            ]
        );
    }

    #[test]
    fn a_section_with_an_empty_name_has_no_section() {
        assert_eq!(
            instruction_steps(&json!([
                {"@type": "HowToSection", "name": " <b></b> ", "itemListElement": [
                    {"@type": "HowToStep", "text": "A"}
                ]},
                {"@type": "HowToSection", "itemListElement": [
                    {"@type": "HowToStep", "text": "B"}
                ]},
                {"@type": "HowToSection", "name": "Tom"},
            ])),
            vec![step(None, "A"), step(None, "B")]
        );
    }

    #[test]
    fn an_item_list_gives_its_items_as_steps_without_a_section() {
        assert_eq!(
            instruction_steps(&json!({
                "@type": "ItemList",
                "name": "Gör så här",
                "itemListElement": [
                    {"@type": "HowToStep", "text": "Värm ugnen."},
                    "Blanda.\nGrädda."
                ]
            })),
            vec![
                step(None, "Värm ugnen."),
                step(None, "Blanda."),
                step(None, "Grädda."),
            ]
        );
    }

    #[test]
    fn any_other_object_with_items_gives_its_items_as_steps() {
        assert_eq!(
            instruction_steps(&json!([
                {"@type": "HowToStep", "text": "A"},
                {"@type": "HowToDirection", "name": "Lista", "itemListElement": [
                    {"@type": "HowToDirection", "text": "B"}
                ]},
                {"name": "Utan typ", "itemListElement": "C"},
                {"@type": "ItemList", "name": "Tom", "itemListElement": []},
            ])),
            vec![step(None, "A"), step(None, "B"), step(None, "C")]
        );
    }

    #[test]
    fn a_how_to_step_ignores_its_items() {
        assert_eq!(
            instruction_steps(&json!([
                {"@type": "HowToStep", "text": "Värm ugnen.", "itemListElement": [
                    {"@type": "HowToDirection", "text": "Ignoreras"}
                ]},
                {"@type": "HowToStep", "name": "Bara namn", "itemListElement": ["Ignoreras"]},
                {"@type": "HowToStep", "text": "Med tom lista", "itemListElement": []},
                {"@type": ["HowToStep", "Thing"], "text": "Flera typer", "itemListElement": ["X"]},
                {"@type": "HowToStep", "itemListElement": ["Ignoreras"]},
            ])),
            vec![
                step(None, "Värm ugnen."),
                step(None, "Bara namn"),
                step(None, "Med tom lista"),
                step(None, "Flera typer"),
            ]
        );
    }

    #[test]
    fn a_how_to_step_with_items_in_a_section_keeps_the_section() {
        assert_eq!(
            instruction_steps(
                &json!({"@type": "HowToSection", "name": "Deg", "itemListElement": [
                    {"@type": "HowToStep", "text": "Knåda.", "itemListElement": []}
                ]})
            ),
            vec![step(Some("Deg"), "Knåda.")]
        );
    }

    #[test]
    fn an_item_list_in_a_section_keeps_the_section() {
        assert_eq!(
            instruction_steps(
                &json!({"@type": "HowToSection", "name": "Deg", "itemListElement": {
                    "@type": "ItemList", "name": "Steg", "itemListElement": [
                        {"@type": "HowToStep", "text": "Knåda."}
                    ]
                }})
            ),
            vec![step(Some("Deg"), "Knåda.")]
        );
    }

    #[test]
    fn other_objects_are_one_step() {
        assert_eq!(
            instruction_steps(&json!([
                {"@type": "HowToDirection", "text": "A\nB"},
                {"@type": "ItemList", "name": "Bara namn"},
                {"text": "Utan typ"},
            ])),
            vec![
                step(None, "A B"),
                step(None, "Bara namn"),
                step(None, "Utan typ"),
            ]
        );
    }

    #[test]
    fn nested_arrays_are_flattened() {
        assert_eq!(
            instruction_steps(&json!([["A", [{"@type": "HowToStep", "text": "B"}]], "C"])),
            vec![step(None, "A"), step(None, "B"), step(None, "C")]
        );
    }

    #[test]
    fn other_instruction_values_give_no_steps() {
        for value in [json!(null), json!(3), json!(true), json!([]), json!("")] {
            assert!(instruction_steps(&value).is_empty(), "{value}");
        }
    }

    // clean_text

    #[test]
    fn clean_text_decodes_entities() {
        assert_eq!(
            clean_text("R&ouml;dbetor &amp; gr&#228;dde &aring;&#x00E5; a&nbsp;b"),
            "Rödbetor & grädde åå a b"
        );
    }

    #[test]
    fn clean_text_replaces_tags_with_spaces() {
        assert_eq!(clean_text("a<br>b"), "a b");
        assert_eq!(clean_text("Värm <b>ugnen</b> nu"), "Värm ugnen nu");
        assert_eq!(clean_text("<p>A</p><p>B</p>"), "A B");
        assert_eq!(clean_text("a<!-- kommentar -->b"), "a b");
    }

    #[test]
    fn clean_text_collapses_whitespace() {
        assert_eq!(clean_text("  a \n\t b  \r\n c  "), "a b c");
        assert_eq!(clean_text(" \n "), "");
    }

    #[test]
    fn clean_text_keeps_plain_text() {
        assert_eq!(
            clean_text("1. Värm ugnen till 200 °C"),
            "1. Värm ugnen till 200 °C"
        );
        assert_eq!(clean_text("Salt & peppar, 1 < 2"), "Salt & peppar, 1 < 2");
        assert_eq!(clean_text("# Sås"), "# Sås");
    }
}
