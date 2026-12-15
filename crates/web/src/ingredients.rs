//! The page that matches a recipe's ingredient lines to foods, and its htmx
//! fragments. Each line is addressed by its position in the recipe.

use askama::Template;
use axum::Form;
use axum::extract::rejection::FormRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use recipe_domain::food::{Food, FoodId, search_words};
use recipe_domain::recipe::{Ingredient, Recipe, RecipeId};
use serde::Deserialize;

use crate::error::AppError;
use crate::ingredient_match::{parse_grams, search_guess};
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
    food_error: Option<&'static str>,
    grams_error: Option<&'static str>,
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
    let stored = ingredient.food();
    let editor = Editor {
        id: recipe.id.get(),
        position,
        text: ingredient.text().to_owned(),
        results: Results::search(&state, &q, ingredient, stored.map(|(food, _)| food.id)).await?,
        q,
        matched: stored.is_some(),
        grams: stored.map_or_default(|(_, grams)| grams.get().to_string()),
        food_error: None,
        grams_error: None,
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
    let stored = ingredient.food().map(|(food, _)| food.id);
    let fragment = ResultsFragment {
        results: Results::search(&state, &search.q, ingredient, stored).await?,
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
    grams: String,
    #[serde(default)]
    q: String,
}

/// The Remove request. Remove posts the whole editor form, so the other
/// fields are sent too and ignored.
#[derive(Deserialize)]
pub struct RemoveForm {
    #[serde(default)]
    text: String,
}

const CHOOSE_A_FOOD: &str = "Choose a food.";
const INVALID_GRAMS: &str = "Grams must be a number greater than 0.";

/// The row after a save or a remove, and the summary swapped out of band.
#[derive(Template)]
#[template(path = "ingredients/saved.html")]
struct Saved {
    id: i64,
    row: Row,
    nutrition: Option<Nutrition>,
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

/// The row at `position` as now stored, with the new summary.
async fn saved(state: &AppState, id: RecipeId, position: u32) -> Result<Response, AppError> {
    let recipe = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?
        .recipe;
    let fragment = Saved {
        id: id.get(),
        row: Row::new(position, ingredient_at(&recipe, position)?),
        nutrition: Nutrition::new(&recipe),
    };
    Ok(Html(fragment.render()?).into_response())
}

/// The editor again with 422, the query, its results and the typed grams.
async fn invalid(
    state: &AppState,
    recipe: &Recipe,
    position: u32,
    ingredient: &Ingredient,
    form: SaveForm,
    food: Option<FoodId>,
    errors: (Option<&'static str>, Option<&'static str>),
) -> Result<Response, AppError> {
    let (food_error, grams_error) = errors;
    let mut results = Results::search(state, &form.q, ingredient, food).await?;
    if food_error.is_some() {
        results.described_by = Some(format!("food-error-{position}"));
    }
    let editor = Editor {
        id: recipe.id.get(),
        position,
        text: ingredient.text().to_owned(),
        results,
        q: form.q,
        grams: form.grams,
        matched: ingredient.food().is_some(),
        food_error,
        grams_error,
    };
    Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(editor.render()?)).into_response())
}

/// `POST /recipes/{id}/ingredients/{position}`: matches the line to the
/// chosen food and grams, and returns its row and the new summary.
///
/// The checks come in this order: a malformed id or position, or an unknown
/// recipe, is a 404. A line that is gone or has another text is a 409, so a
/// stale page never matches the wrong line. No food, an unknown food or
/// invalid grams give the editor again with 422.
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
    let grams = parse_grams(&form.grams);
    let (Some(food), Some(grams)) = (food, grams) else {
        let errors = (
            food.is_none().then_some(CHOOSE_A_FOOD),
            grams.is_none().then_some(INVALID_GRAMS),
        );
        return invalid(&state, &recipe, position, ingredient, form, food, errors).await;
    };

    match recipe_db::set_ingredient_food(
        &state.db,
        recipe.id,
        position,
        &form.text,
        Some((food, grams)),
    )
    .await
    {
        Ok(()) => saved(&state, recipe.id, position).await,
        Err(recipe_db::Error::IngredientChanged { .. }) => changed(recipe.id),
        Err(recipe_db::Error::UnknownFood(_)) => {
            let errors = (Some(CHOOSE_A_FOOD), None);
            invalid(
                &state,
                &recipe,
                position,
                ingredient,
                form,
                Some(food),
                errors,
            )
            .await
        }
        Err(error) => Err(error.into()),
    }
}

/// `POST /recipes/{id}/ingredients/{position}/remove`: removes the line's
/// match, and returns its row and the new summary. The checks are the same
/// as for [`save`], without the food and grams.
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
        Ok(()) => saved(&state, recipe.id, position).await,
        Err(recipe_db::Error::IngredientChanged { .. }) => changed(recipe.id),
        Err(error) => Err(error.into()),
    }
}
