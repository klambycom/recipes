//! The page that matches a recipe's ingredient lines to foods, and its htmx
//! fragments. Each line is addressed by its position in the recipe.

use askama::Template;
use axum::Form;
use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use recipe_domain::food::{Food, FoodId, search_words};
use recipe_domain::quantity::parse_quantity;
use recipe_domain::recipe::{Grams, Ingredient, Recipe, RecipeId};
use recipe_domain::unit::{BUILT_IN_UNITS, FoodUnit, KnownUnit, resolve_unit};
use serde::Deserialize;

use crate::auth::Layout;
use crate::error::AppError;
use crate::foods::parse_food_id;
use crate::ingredient_match::search_guess;
use crate::numbers::{format_weight, parse_grams};
use crate::recipe_form::{format_grams, format_kcal};
use crate::recipes::{Group, Nutrition, food_label, groups, parse_id};
use crate::routes::AppState;

/// How many foods a search in the editor shows, besides the stored match.
const SEARCH_LIMIT: usize = 20;

/// Parses the position in an ingredient URL, like [`parse_id`]: a malformed
/// or non-canonical position (`abc`, `-1`, `+1`, `01`) is a 404.
fn parse_position(position: &str) -> Result<u32, AppError> {
    match position.parse::<u32>() {
        Ok(parsed) if parsed.to_string() == position => Ok(parsed),
        _ => Err(AppError::NotFound),
    }
}

/// One ingredient line in the list, with its match.
struct Line {
    position: u32,
    text: String,
    /// The matched food and weight, see [`food_label`].
    food: Option<String>,
}

impl Line {
    fn new(position: u32, ingredient: &Ingredient) -> Self {
        Self {
            position,
            text: ingredient.text().to_owned(),
            food: food_label(ingredient),
        }
    }
}

/// The page head's facts: how many lines are matched, and the nutrition
/// per serving.
struct Head {
    matched: usize,
    lines: usize,
    /// The matched share of the lines, in whole percent, for the progress
    /// bar.
    percent: usize,
    /// `None` when no ingredient is matched to a food.
    nutrition: Option<Nutrition>,
    /// Whether some lines aren't matched, so the values are shown with "≈".
    approximate: bool,
}

impl Head {
    fn new(recipe: &Recipe) -> Self {
        let lines = recipe.ingredients.len();
        let matched = recipe
            .ingredients
            .iter()
            .filter(|ingredient| ingredient.food().is_some())
            .count();
        Self {
            matched,
            lines,
            percent: (matched * 100).checked_div(lines).unwrap_or(0),
            nutrition: Nutrition::new(recipe),
            approximate: matched < lines,
        }
    }
}

#[derive(Template)]
#[template(path = "ingredients/page.html")]
struct Page {
    id: i64,
    name: String,
    head: Head,
    lines: Vec<Group<Line>>,
    /// The line shown in the panel, marked in the list.
    selected: u32,
    /// Whether the page was opened with a valid `?line`, so the panel is
    /// open on phones too.
    open: bool,
    /// `None` when the recipe has no ingredients.
    panel: Option<Panel>,
    layout: Layout,
}

/// The panel for one line: the food search, the found foods to choose from,
/// the amount and unit, and the buttons.
#[derive(Template)]
#[template(path = "ingredients/panel.html")]
struct Panel {
    id: i64,
    position: u32,
    /// The number of lines in the recipe.
    count: usize,
    /// The position of the next line, for Next ›. `None` on the last line.
    next: Option<u32>,
    /// The line as stored, sent back so a save can tell if it changed.
    text: String,
    q: String,
    results: Results,
    amount: Amount,
    matched: bool,
    food_error: Option<&'static str>,
    /// "Saved" or "Removed", after a save or a remove.
    note: Option<&'static str>,
}

/// The line after `position`, if the recipe has one.
fn next_line(recipe: &Recipe, position: u32) -> Option<u32> {
    position
        .checked_add(1)
        .filter(|&next| line(recipe, next).is_some())
}

/// The line selected when the page has no valid `?line`: the first
/// unmatched line, or the first line if every line is matched.
fn default_line(ingredients: &[Ingredient]) -> u32 {
    ingredients
        .iter()
        .position(|ingredient| ingredient.food().is_none())
        .and_then(|index| u32::try_from(index).ok())
        .unwrap_or(0)
}

/// The line selected by `?line`, and whether it came from a valid `?line`.
/// A `line` that is malformed (like [`parse_position`]) or past the end
/// gives the [`default_line`].
fn selected_line(ingredients: &[Ingredient], line: Option<&str>) -> (u32, bool) {
    let exists = |position: u32| usize::try_from(position).is_ok_and(|i| i < ingredients.len());
    match line.map(parse_position) {
        Some(Ok(position)) if exists(position) => (position, true),
        _ => (default_line(ingredients), false),
    }
}

/// A known food with its units, chosen in the editor.
struct ChosenFood {
    food: Food,
    units: Vec<FoodUnit>,
}

impl ChosenFood {
    /// The food `id` with its units, or `None` for no food or an unknown
    /// food. Removed foods count, since a line can still be matched to one.
    async fn load(state: &AppState, id: Option<FoodId>) -> Result<Option<Self>, AppError> {
        let Some(id) = id else {
            return Ok(None);
        };
        let Some(recipe_db::StoredFood { food, .. }) = recipe_db::get_food(&state.db, id).await?
        else {
            return Ok(None);
        };
        let units = recipe_db::list_food_units(&state.db, id).await?;
        Ok(Some(Self { food, units }))
    }

    /// The weight in grams of the unit chosen as `value` in the editor: a
    /// built-in unit by name, or one of this food's units as `u<id>`.
    /// `None` for anything else, such as a unit of another food or one
    /// deleted meanwhile.
    fn unit_grams(&self, value: &str) -> Option<f64> {
        if let Some(&(_, grams)) = BUILT_IN_UNITS.iter().find(|(name, _)| *name == value) {
            return Some(grams);
        }
        let id = value.strip_prefix('u')?.parse::<i64>().ok()?;
        self.units
            .iter()
            .find(|unit| unit.id.get() == id)
            .map(|unit| unit.grams.get())
    }
}

/// The editor's amount and unit fields, and the grams preview. They are
/// swapped when another food is chosen and after a new search.
struct Amount {
    value: String,
    units: Vec<UnitOption>,
    value_error: Option<&'static str>,
    unit_error: Option<&'static str>,
    preview: Preview,
}

/// The grams of the amount in the chosen unit, with their kcal and protein,
/// and the link to the chosen food's units.
struct Preview {
    /// The chosen food, for the link to its page.
    food_id: Option<i64>,
    /// The grams, kcal and protein, see [`preview_figures`]. `None` without
    /// a food, a valid amount or a unit of the food.
    figures: Option<(String, String, String)>,
}

impl Preview {
    /// The preview of `amount` in `unit` of `food`, with the same checks
    /// as a save, see [`checked_grams`].
    fn new(food: Option<&ChosenFood>, amount: &str, unit: &str) -> Self {
        Self {
            food_id: food.map(|food| food.food.id.get()),
            figures: food.and_then(|food| {
                let grams = checked_grams(amount, unit, food).ok()?;
                Some(preview_figures(&food.food, grams))
            }),
        }
    }
}

/// The weight, kcal and protein of `grams` of `food`, formatted like the
/// rest of the app: "200", "320" and "6.0".
fn preview_figures(food: &Food, grams: Grams) -> (String, String, String) {
    let factor = grams.get() / 100.0;
    (
        format_weight(grams),
        format_kcal(factor * food.nutrients.kcal()),
        format_grams(factor * food.nutrients.protein_g()),
    )
}

/// A unit in the editor's list. Its value is the name of a built-in unit,
/// or `u<id>` for a food unit.
struct UnitOption {
    value: String,
    name: String,
    selected: bool,
}

/// An amount read from a line, with at most 3 decimals and no trailing
/// zeros: "1/3" gives "0.333", "1,5" gives "1.5".
fn format_amount(amount: f64) -> String {
    let text = format!("{amount:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// How a food unit is chosen in the editor's list.
fn unit_value(unit: &FoodUnit) -> String {
    format!("u{}", unit.id.get())
}

impl Amount {
    /// The fields with `g`, `hg`, `kg` and the units of `food`, the amount
    /// `value`, and the unit `selected` selected, or `g` if the list doesn't
    /// have it.
    fn new(food: Option<&ChosenFood>, value: String, selected: &str) -> Self {
        let units = food.map_or(&[][..], |food| food.units.as_slice());
        let options: Vec<(String, String)> = BUILT_IN_UNITS
            .iter()
            .map(|&(name, _)| (name.to_owned(), name.to_owned()))
            .chain(
                units
                    .iter()
                    .map(|unit| (unit_value(unit), unit.name.as_str().to_owned())),
            )
            .collect();
        let selected = if options.iter().any(|(value, _)| value == selected) {
            selected
        } else {
            "g"
        };
        Self {
            preview: Preview::new(food, &value, selected),
            value,
            units: options
                .into_iter()
                .map(|(value, name)| UnitOption {
                    selected: value == selected,
                    value,
                    name,
                })
                .collect(),
            value_error: None,
            unit_error: None,
        }
    }

    /// The fields prefilled from the line: its amount and unit if the unit
    /// is `g`, `hg`, `kg` or one of the food's units and the amount doesn't
    /// round to 0, otherwise no amount and `g`.
    fn prefilled(food: Option<&ChosenFood>, text: &str) -> Self {
        let units = food.map_or(&[][..], |food| food.units.as_slice());
        let guess = parse_quantity(text).and_then(|quantity| {
            let unit = match resolve_unit(quantity.unit.as_deref()?, units)? {
                KnownUnit::BuiltIn { name, .. } => name.to_owned(),
                KnownUnit::Food(unit) => unit_value(unit),
            };
            let amount = format_amount(quantity.amount);
            // Below 0.0005 the amount shows as 0, which a save rejects.
            (amount != "0").then_some((amount, unit))
        });
        let (value, unit) = guess.unwrap_or_else(|| (String::new(), "g".to_owned()));
        Self::new(food, value, &unit)
    }
}

#[derive(Template)]
#[template(path = "ingredients/amount.html")]
struct AmountFragment {
    /// The recipe id and position, for the URL of the preview.
    id: i64,
    position: u32,
    amount: Amount,
}

#[derive(Template)]
#[template(path = "ingredients/preview.html")]
struct PreviewFragment {
    position: u32,
    preview: Preview,
}

/// The foods to choose from in the editor.
struct Results {
    foods: Vec<FoodOption>,
    /// Whether a search ran, because the query kept a word (see
    /// [`search_words`]), so an empty list says "No foods found".
    searched: bool,
    /// The id of the food error that describes the choices, after a save
    /// without a valid food.
    described_by: Option<String>,
}

impl Results {
    /// Searches for `q`, and puts the line's stored food first, even if the
    /// search doesn't find it. It isn't listed twice. The food `checked` is
    /// checked if it is listed.
    async fn search(
        state: &AppState,
        q: &str,
        ingredient: &Ingredient,
        checked: Option<FoodId>,
    ) -> Result<Self, AppError> {
        let found = recipe_db::search_foods(&state.db, q, SEARCH_LIMIT).await?;
        let stored = ingredient.food().map(|(food, _)| food);
        let option = |food: &Food| FoodOption::new(food, checked == Some(food.id));
        let others = found
            .iter()
            .filter(|food| stored.is_none_or(|stored| stored.id != food.id))
            .map(option);
        Ok(Self {
            foods: stored.map(option).into_iter().chain(others).collect(),
            searched: !search_words(q).is_empty(),
            described_by: None,
        })
    }
}

/// A food as a radio button, with its values per 100 g.
struct FoodOption {
    id: i64,
    name: String,
    kcal: String,
    protein: String,
    checked: bool,
}

impl FoodOption {
    fn new(food: &Food, checked: bool) -> Self {
        Self {
            id: food.id.get(),
            name: food.name.clone(),
            kcal: format_kcal(food.nutrients.kcal()),
            protein: format_grams(food.nutrients.protein_g()),
            checked,
        }
    }
}

/// The response to a new search: the results, and the amount fields for the
/// food they check, swapped out of band.
#[derive(Template)]
#[template(path = "ingredients/search.html")]
struct SearchFragment {
    /// The recipe id and position, for the URL of the amount fields.
    id: i64,
    position: u32,
    results: Results,
    amount: Amount,
}

#[derive(Deserialize)]
pub struct Search {
    #[serde(default)]
    q: String,
}

#[derive(Deserialize)]
pub struct AmountQuery {
    #[serde(default)]
    food_id: String,
}

#[derive(Deserialize)]
pub struct PreviewQuery {
    #[serde(default)]
    food_id: String,
    #[serde(default)]
    amount: String,
    #[serde(default)]
    unit: String,
}

async fn recipe(state: &AppState, id: &str) -> Result<Recipe, AppError> {
    let id = parse_id(id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(stored.recipe)
}

fn line(recipe: &Recipe, position: u32) -> Option<&Ingredient> {
    usize::try_from(position)
        .ok()
        .and_then(|index| recipe.ingredients.get(index))
}

/// The line at `position`. A position past the end is a 404.
fn ingredient_at(recipe: &Recipe, position: u32) -> Result<&Ingredient, AppError> {
    line(recipe, position).ok_or(AppError::NotFound)
}

/// The line at `position`, if its text is still `text` after
/// [`recipe_db::normalize_ingredient_text`] on both sides, the same check
/// [`recipe_db::set_ingredient_food`] makes.
fn unchanged_line<'a>(recipe: &'a Recipe, position: u32, text: &str) -> Option<&'a Ingredient> {
    line(recipe, position).filter(|ingredient| {
        recipe_db::normalize_ingredient_text(ingredient.text())
            == recipe_db::normalize_ingredient_text(text)
    })
}

#[derive(Deserialize)]
pub struct PageQuery {
    line: Option<String>,
}

/// `GET /recipes/{id}/ingredients[?line=N]`: the head with the matched
/// count and the nutrition per serving, every ingredient line with its
/// match grouped by section, and the panel for the selected line (see
/// [`selected_line`]). Archived recipes can be matched too.
pub async fn page(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<PageQuery>, QueryRejection>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let recipe = recipe(&state, &id).await?;
    let line = query.ok().and_then(|Query(query)| query.line);
    let (selected, open) = selected_line(&recipe.ingredients, line.as_deref());
    let panel = if recipe.ingredients.is_empty() {
        None
    } else {
        Some(panel(&state, &recipe, selected, None, None).await?)
    };
    let lines = (0..)
        .zip(&recipe.ingredients)
        .map(|(position, ingredient)| (ingredient.section(), Line::new(position, ingredient)));
    let page = Page {
        id: recipe.id.get(),
        name: recipe.name.as_str().to_owned(),
        head: Head::new(&recipe),
        lines: groups(lines),
        selected,
        open,
        panel,
        layout,
    };
    Ok(Html(page.render()?))
}

/// The panel for the line at `position`, with the query `q`, or the query
/// guessed from the line, and its results. A matched line starts with its
/// food checked and its full stored grams in `g`. Saving them unchanged
/// rounds them to 3 decimals like every save, so `33.33333` is stored as
/// `33.333`. An unmatched line starts with no food, and the amount and unit
/// prefilled from the line. A position past the end is a 404.
async fn panel(
    state: &AppState,
    recipe: &Recipe,
    position: u32,
    q: Option<String>,
    note: Option<&'static str>,
) -> Result<Panel, AppError> {
    let ingredient = ingredient_at(recipe, position)?;
    let q = q.unwrap_or_else(|| search_guess(ingredient.text()));
    let stored = ingredient.food();
    let chosen = ChosenFood::load(state, stored.map(|(food, _)| food.id)).await?;
    let amount = match stored {
        Some((_, grams)) => Amount::new(chosen.as_ref(), grams.get().to_string(), "g"),
        None => Amount::prefilled(None, ingredient.text()),
    };
    Ok(Panel {
        id: recipe.id.get(),
        position,
        count: recipe.ingredients.len(),
        next: next_line(recipe, position),
        text: ingredient.text().to_owned(),
        results: Results::search(state, &q, ingredient, stored.map(|(food, _)| food.id)).await?,
        q,
        matched: stored.is_some(),
        amount,
        food_error: None,
        note,
    })
}

/// `GET /recipes/{id}/ingredients/{position}/edit`: the panel for the line,
/// see [`panel`]. A position past the end is a 404.
pub async fn editor(
    State(state): State<AppState>,
    Path((id, position)): Path<(String, String)>,
) -> Result<Html<String>, AppError> {
    let position = parse_position(&position)?;
    let recipe = recipe(&state, &id).await?;
    let panel = panel(&state, &recipe, position, None, None).await?;
    Ok(Html(panel.render()?))
}

/// `GET /recipes/{id}/ingredients/{position}/foods?q=…`: the editor's
/// results for a new query, with the line's stored food kept first and
/// checked. The amount fields for that food, or for no food on an unmatched
/// line, are swapped out of band and prefilled from the line like
/// [`amount`], so they never belong to a food that is no longer checked. A
/// position past the end is a 404.
pub async fn foods(
    State(state): State<AppState>,
    Path((id, position)): Path<(String, String)>,
    Query(search): Query<Search>,
) -> Result<Html<String>, AppError> {
    let position = parse_position(&position)?;
    let recipe = recipe(&state, &id).await?;
    let ingredient = ingredient_at(&recipe, position)?;
    let stored = ingredient.food().map(|(food, _)| food.id);
    let chosen = ChosenFood::load(&state, stored).await?;
    let fragment = SearchFragment {
        id: recipe.id.get(),
        position,
        results: Results::search(&state, &search.q, ingredient, stored).await?,
        amount: Amount::prefilled(chosen.as_ref(), ingredient.text()),
    };
    Ok(Html(fragment.render()?))
}

/// `GET /recipes/{id}/ingredients/{position}/amount?food_id=…`: the
/// editor's amount and unit fields for the chosen food, prefilled from the
/// line, and their grams preview with the link to the food's units (see
/// [`preview`]). A missing, malformed or unknown food gives only `g`, `hg`
/// and `kg` and an empty preview. A position past the end is a 404.
pub async fn amount(
    State(state): State<AppState>,
    Path((id, position)): Path<(String, String)>,
    Query(query): Query<AmountQuery>,
) -> Result<Html<String>, AppError> {
    let position = parse_position(&position)?;
    let recipe = recipe(&state, &id).await?;
    let ingredient = ingredient_at(&recipe, position)?;
    let food = parse_food_id(&query.food_id).ok();
    let chosen = ChosenFood::load(&state, food).await?;
    let fragment = AmountFragment {
        id: recipe.id.get(),
        position,
        amount: Amount::prefilled(chosen.as_ref(), ingredient.text()),
    };
    Ok(Html(fragment.render()?))
}

/// `GET /recipes/{id}/ingredients/{position}/preview?food_id=…&amount=…&unit=…`:
/// the grams of the amount in the unit of the food, with their kcal and
/// protein, parsed like a [`save`]. Without a known food, a valid amount
/// or a unit of the food, the figures are left out, with no message. The
/// link to the food's units is there whenever the food is known. A position
/// past the end is a 404.
pub async fn preview(
    State(state): State<AppState>,
    Path((id, position)): Path<(String, String)>,
    Query(query): Query<PreviewQuery>,
) -> Result<Html<String>, AppError> {
    let position = parse_position(&position)?;
    let recipe = recipe(&state, &id).await?;
    ingredient_at(&recipe, position)?;
    let food = query.food_id.parse().ok().map(FoodId::new);
    let chosen = ChosenFood::load(&state, food).await?;
    let fragment = PreviewFragment {
        position,
        preview: Preview::new(chosen.as_ref(), &query.amount, &query.unit),
    };
    Ok(Html(fragment.render()?))
}

/// The Save request. The fields are strings, so that a missing or malformed
/// field is shown as a message instead of rejecting the request.
#[derive(Deserialize)]
pub struct SaveForm {
    #[serde(default)]
    text: String,
    #[serde(default)]
    food_id: String,
    #[serde(default)]
    amount: String,
    #[serde(default)]
    unit: String,
    #[serde(default)]
    q: String,
}

/// The Remove request. Remove posts the whole editor form, so the other
/// fields are sent too and ignored. The query is sent like for Save, and
/// is missing when the request doesn't come from the panel.
#[derive(Deserialize)]
pub struct RemoveForm {
    #[serde(default)]
    text: String,
    q: Option<String>,
}

const CHOOSE_A_FOOD: &str = "Choose a food.";
const INVALID_AMOUNT: &str = "Amount must be a number greater than 0.";
const CHOOSE_A_UNIT: &str = "Choose a unit.";

/// The first field of a save that is invalid.
#[derive(Clone, Copy)]
enum Invalid {
    Food,
    Amount,
    Unit,
}

/// `amount` × `weight` rounded to 3 decimals, so 0,07 hg gives 7 and not
/// 7.000000000000001. A product too large to round is kept as it is.
fn grams(amount: Grams, weight: f64) -> Option<Grams> {
    let product = amount.get() * weight;
    let rounded = (product * 1000.0).round() / 1000.0;
    let grams = if rounded.is_finite() {
        rounded
    } else {
        product
    };
    Grams::new(grams).ok()
}

/// The grams of the typed `amount` in the chosen `unit` of `food`, or the
/// first invalid field: the amount, then the unit, then the amount again if
/// the grams aren't finite and greater than 0.
fn checked_grams(amount: &str, unit: &str, food: &ChosenFood) -> Result<Grams, Invalid> {
    let amount = parse_grams(amount).ok_or(Invalid::Amount)?;
    let weight = food.unit_grams(unit).ok_or(Invalid::Unit)?;
    grams(amount, weight).ok_or(Invalid::Amount)
}

/// The panel after a save or a remove, with its note, and the line and the
/// head swapped out of band.
#[derive(Template)]
#[template(path = "ingredients/saved.html")]
struct Saved {
    id: i64,
    name: String,
    panel: Panel,
    line: Line,
    head: Head,
    /// The saved line, which stays selected.
    selected: u32,
}

/// The 409 response: the line changed since the page was loaded.
#[derive(Template)]
#[template(path = "ingredients/changed.html")]
struct Changed {
    id: i64,
}

fn changed(id: RecipeId) -> Result<Response, AppError> {
    let fragment = Changed { id: id.get() };
    Ok((StatusCode::CONFLICT, Html(fragment.render()?)).into_response())
}

/// The panel for the line at `position` as now stored, with the query `q`
/// (or the guess) and the `note`, and its line and the head out of band.
async fn saved(
    state: &AppState,
    id: RecipeId,
    position: u32,
    q: Option<String>,
    note: &'static str,
) -> Result<Response, AppError> {
    let recipe = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?
        .recipe;
    let fragment = Saved {
        id: id.get(),
        name: recipe.name.as_str().to_owned(),
        panel: panel(state, &recipe, position, q, Some(note)).await?,
        line: Line::new(position, ingredient_at(&recipe, position)?),
        head: Head::new(&recipe),
        selected: position,
    };
    Ok(Html(fragment.render()?).into_response())
}

/// The panel again with 422 and the message for the invalid `field`: the
/// query and its results with the chosen food checked, and the typed amount
/// and unit in the list of the chosen food's units.
async fn invalid(
    state: &AppState,
    recipe: &Recipe,
    position: u32,
    ingredient: &Ingredient,
    form: SaveForm,
    food: Option<&ChosenFood>,
    field: Invalid,
) -> Result<Response, AppError> {
    let checked = food.map(|food| food.food.id);
    let mut results = Results::search(state, &form.q, ingredient, checked).await?;
    let food_error = matches!(field, Invalid::Food).then_some(CHOOSE_A_FOOD);
    if food_error.is_some() {
        results.described_by = Some(format!("food-error-{position}"));
    }
    let mut amount = Amount::new(food, form.amount, &form.unit);
    amount.value_error = matches!(field, Invalid::Amount).then_some(INVALID_AMOUNT);
    amount.unit_error = matches!(field, Invalid::Unit).then_some(CHOOSE_A_UNIT);
    let panel = Panel {
        id: recipe.id.get(),
        position,
        count: recipe.ingredients.len(),
        next: next_line(recipe, position),
        text: ingredient.text().to_owned(),
        results,
        q: form.q,
        amount,
        matched: ingredient.food().is_some(),
        food_error,
        note: None,
    };
    Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(panel.render()?)).into_response())
}

/// `POST /recipes/{id}/ingredients/{position}`: matches the line to the
/// chosen food with grams = amount × the unit's weight, and returns the panel
/// with "Saved" and the posted query, with its line and the head out of
/// band.
///
/// The checks come in this order: a malformed id or position, or an unknown
/// recipe, is a 404. A line that is gone or has another text is a 409, so a
/// stale page never matches the wrong line. Then the first invalid field
/// gives the panel again with 422: no food or an unknown food, then an
/// invalid amount, then a unit that isn't `g`, `hg`, `kg` or one of the
/// food's units, then an amount whose grams aren't finite and greater than 0.
pub async fn save(
    State(state): State<AppState>,
    Path((id, position)): Path<(String, String)>,
    form: Result<Form<SaveForm>, FormRejection>,
) -> Result<Response, AppError> {
    let position = parse_position(&position)?;
    let recipe = recipe(&state, &id).await?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let Some(ingredient) = unchanged_line(&recipe, position, &form.text) else {
        return changed(recipe.id);
    };

    let food = form.food_id.parse().ok().map(FoodId::new);
    let Some(chosen) = ChosenFood::load(&state, food).await? else {
        return invalid(
            &state,
            &recipe,
            position,
            ingredient,
            form,
            None,
            Invalid::Food,
        )
        .await;
    };
    let grams = match checked_grams(&form.amount, &form.unit, &chosen) {
        Ok(grams) => grams,
        Err(field) => {
            return invalid(
                &state,
                &recipe,
                position,
                ingredient,
                form,
                Some(&chosen),
                field,
            )
            .await;
        }
    };

    match recipe_db::set_ingredient_food(
        &state.db,
        recipe.id,
        position,
        &form.text,
        Some((chosen.food.id, grams)),
    )
    .await
    {
        Ok(()) => saved(&state, recipe.id, position, Some(form.q), "Saved").await,
        Err(recipe_db::Error::IngredientChanged { .. }) => changed(recipe.id),
        Err(recipe_db::Error::UnknownFood(_)) => {
            invalid(
                &state,
                &recipe,
                position,
                ingredient,
                form,
                None,
                Invalid::Food,
            )
            .await
        }
        Err(error) => Err(error.into()),
    }
}

/// `POST /recipes/{id}/ingredients/{position}/remove`: removes the line's
/// match, and returns the panel with "Removed" and the posted query (or the
/// query guessed from the line without one), with its line and the head out
/// of band. The checks are the same as for [`save`], without the food and
/// grams.
pub async fn remove(
    State(state): State<AppState>,
    Path((id, position)): Path<(String, String)>,
    form: Result<Form<RemoveForm>, FormRejection>,
) -> Result<Response, AppError> {
    let position = parse_position(&position)?;
    let recipe = recipe(&state, &id).await?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    if unchanged_line(&recipe, position, &form.text).is_none() {
        return changed(recipe.id);
    }

    match recipe_db::set_ingredient_food(&state.db, recipe.id, position, &form.text, None).await {
        Ok(()) => saved(&state, recipe.id, position, form.q, "Removed").await,
        Err(recipe_db::Error::IngredientChanged { .. }) => changed(recipe.id),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use recipe_domain::food::{FoodSource, Nutrients};

    use super::*;

    fn unmatched(text: &str) -> Ingredient {
        Ingredient::new(None, text, None).unwrap()
    }

    fn matched(text: &str) -> Ingredient {
        let food = Food {
            id: FoodId::new(1),
            source: FoodSource::Livsmedelsverket,
            name: "Salt".to_owned(),
            name_en: None,
            nutrients: Nutrients::new(0.0, 0.0, 0.0, 0.0).unwrap(),
        };
        Ingredient::new(None, text, Some((food, Grams::new(5.0).unwrap()))).unwrap()
    }

    #[test]
    fn preview_figures_scale_the_values_per_100_g_to_the_grams() {
        let food = Food {
            id: FoodId::new(1),
            source: FoodSource::Livsmedelsverket,
            name: "Mjöl".to_owned(),
            name_en: None,
            nutrients: Nutrients::new(160.0, 3.0, 0.0, 0.0).unwrap(),
        };
        let figures = |grams: f64| preview_figures(&food, Grams::new(grams).unwrap());

        assert_eq!(
            figures(200.0),
            ("200".to_owned(), "320".to_owned(), "6.0".to_owned())
        );
        assert_eq!(
            figures(12.5),
            ("12.5".to_owned(), "20".to_owned(), "0.4".to_owned())
        );
    }

    #[test]
    fn default_line_is_the_first_unmatched_line() {
        let ingredients = [matched("a"), matched("b"), unmatched("c"), unmatched("d")];
        assert_eq!(default_line(&ingredients), 2);
    }

    #[test]
    fn default_line_is_the_first_line_when_it_is_unmatched_or_all_are_matched() {
        assert_eq!(default_line(&[unmatched("a"), unmatched("b")]), 0);
        assert_eq!(default_line(&[unmatched("a"), matched("b")]), 0);
        assert_eq!(default_line(&[matched("a"), matched("b")]), 0);
        assert_eq!(default_line(&[]), 0);
    }

    #[test]
    fn selected_line_is_a_valid_line_query() {
        let ingredients = [unmatched("a"), matched("b"), matched("c")];
        for (line, expected) in [("0", 0), ("1", 1), ("2", 2)] {
            assert_eq!(
                selected_line(&ingredients, Some(line)),
                (expected, true),
                "{line:?}"
            );
        }
    }

    #[test]
    fn selected_line_falls_back_to_the_default_line() {
        let ingredients = [matched("a"), unmatched("b"), matched("c")];
        assert_eq!(selected_line(&ingredients, None), (1, false));
        for line in ["3", "4294967295", "4294967296", "abc", "01", "-1", "+1", ""] {
            assert_eq!(
                selected_line(&ingredients, Some(line)),
                (1, false),
                "{line:?}"
            );
        }
    }
}
