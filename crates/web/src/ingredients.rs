//! The page that matches a recipe's ingredient lines to foods, and its htmx
//! fragments. Each line is addressed by its position in the recipe.

use askama::Template;
use axum::extract::{Path, Query, State};
use axum::response::Html;
use recipe_domain::food::Food;
use recipe_domain::recipe::{Ingredient, Recipe};
use serde::Deserialize;

use crate::error::AppError;
use crate::ingredient_match::search_guess;
use crate::recipe_form::{format_grams, format_kcal};
use crate::recipes::{Group, Nutrition, food_label, groups, parse_id};
use crate::routes::AppState;

/// How many foods a search in the editor shows, besides the stored match.
const SEARCH_LIMIT: usize = 10;

/// Parses the position in an ingredient URL, like [`parse_id`]: a malformed
/// or non-canonical position (`abc`, `-1`, `+1`, `01`) is a 404.
fn parse_position(position: &str) -> Result<u32, AppError> {
    match position.parse::<u32>() {
        Ok(parsed) if parsed.to_string() == position => Ok(parsed),
        _ => Err(AppError::NotFound),
    }
}

/// One ingredient line with its match.
struct Row {
    position: u32,
    text: String,
    /// The matched food and weight, see [`food_label`].
    food: Option<String>,
}

impl Row {
    fn new(position: u32, ingredient: &Ingredient) -> Self {
        Self {
            position,
            text: ingredient.text().to_owned(),
            food: food_label(ingredient),
        }
    }
}

#[derive(Template)]
#[template(path = "ingredients/page.html")]
struct Page {
    id: i64,
    name: String,
    rows: Vec<Group<Row>>,
    /// `None` when no ingredient is matched to a food.
    nutrition: Option<Nutrition>,
}

#[derive(Template)]
#[template(path = "ingredients/row.html")]
struct RowFragment {
    id: i64,
    row: Row,
}

/// The editor for one line: the food search, the found foods to choose from,
/// and the grams.
#[derive(Template)]
#[template(path = "ingredients/editor.html")]
struct Editor {
    id: i64,
    position: u32,
    /// The line as stored, sent back so a save can tell if it changed.
    text: String,
    q: String,
    results: Results,
    grams: String,
    matched: bool,
}

/// The foods to choose from in the editor.
struct Results {
    foods: Vec<FoodOption>,
    /// Whether a query was given, so an empty list says "No foods found".
    searched: bool,
}

impl Results {
    /// Searches for `q`, and puts the line's stored food first and checked,
    /// even if the search doesn't find it. It isn't listed twice.
    async fn search(state: &AppState, q: &str, ingredient: &Ingredient) -> Result<Self, AppError> {
        let found = recipe_db::search_foods(&state.db, q, SEARCH_LIMIT).await?;
        let stored = ingredient.food().map(|(food, _)| food);
        let others = found
            .iter()
            .filter(|food| stored.is_none_or(|stored| stored.id != food.id))
            .map(|food| FoodOption::new(food, false));
        Ok(Self {
            foods: stored
                .map(|food| FoodOption::new(food, true))
                .into_iter()
                .chain(others)
                .collect(),
            searched: !q.trim().is_empty(),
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

#[derive(Template)]
#[template(path = "ingredients/results.html")]
struct ResultsFragment {
    results: Results,
}

#[derive(Deserialize)]
pub struct Search {
    #[serde(default)]
    q: String,
}

async fn recipe(state: &AppState, id: &str) -> Result<Recipe, AppError> {
    let id = parse_id(id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(stored.recipe)
}

/// The line at `position`. A position past the end is a 404.
fn ingredient_at(recipe: &Recipe, position: u32) -> Result<&Ingredient, AppError> {
    usize::try_from(position)
        .ok()
        .and_then(|index| recipe.ingredients.get(index))
        .ok_or(AppError::NotFound)
}

/// `GET /recipes/{id}/ingredients`: every ingredient line with its match,
/// grouped by section, and the nutrition summary. Archived recipes can be
/// matched too.
pub async fn page(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Html<String>, AppError> {
    let recipe = recipe(&state, &id).await?;
    let rows = (0..)
        .zip(&recipe.ingredients)
        .map(|(position, ingredient)| (ingredient.section(), Row::new(position, ingredient)));
    let page = Page {
        id: recipe.id.get(),
        name: recipe.name.as_str().to_owned(),
        rows: groups(rows),
        nutrition: Nutrition::new(&recipe),
    };
    Ok(Html(page.render()?))
}

/// `GET /recipes/{id}/ingredients/{position}`: one row, for Cancel in the
/// editor. A position past the end is a 404.
pub async fn row(
    State(state): State<AppState>,
    Path((id, position)): Path<(String, String)>,
) -> Result<Html<String>, AppError> {
    let position = parse_position(&position)?;
    let recipe = recipe(&state, &id).await?;
    let ingredient = ingredient_at(&recipe, position)?;
    let fragment = RowFragment {
        id: recipe.id.get(),
        row: Row::new(position, ingredient),
    };
    Ok(Html(fragment.render()?))
}

/// `GET /recipes/{id}/ingredients/{position}/edit`: the editor, with the
/// query guessed from the line and its results. A matched line starts with
/// its food checked and its full stored grams, so saving it unchanged keeps
/// them. A position past the end is a 404.
pub async fn editor(
    State(state): State<AppState>,
    Path((id, position)): Path<(String, String)>,
) -> Result<Html<String>, AppError> {
    let position = parse_position(&position)?;
    let recipe = recipe(&state, &id).await?;
    let ingredient = ingredient_at(&recipe, position)?;
    let q = search_guess(ingredient.text());
    let grams = ingredient.food().map(|(_, grams)| grams.get().to_string());
    let editor = Editor {
        id: recipe.id.get(),
        position,
        text: ingredient.text().to_owned(),
        results: Results::search(&state, &q, ingredient).await?,
        q,
        matched: grams.is_some(),
        grams: grams.unwrap_or_default(),
    };
    Ok(Html(editor.render()?))
}

/// `GET /recipes/{id}/ingredients/{position}/foods?q=…`: the editor's
/// results for a new query, with the line's stored food kept first. A
/// position past the end is a 404.
pub async fn foods(
    State(state): State<AppState>,
    Path((id, position)): Path<(String, String)>,
    Query(search): Query<Search>,
) -> Result<Html<String>, AppError> {
    let position = parse_position(&position)?;
    let recipe = recipe(&state, &id).await?;
    let ingredient = ingredient_at(&recipe, position)?;
    let fragment = ResultsFragment {
        results: Results::search(&state, &search.q, ingredient).await?,
    };
    Ok(Html(fragment.render()?))
}
