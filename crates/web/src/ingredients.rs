//! The page that matches a recipe's ingredient lines to foods, and its htmx
//! fragments. Each line is addressed by its position in the recipe.

use askama::Template;
use axum::extract::{Path, State};
use axum::response::Html;
use recipe_domain::recipe::{Ingredient, Recipe};

use crate::error::AppError;
use crate::recipes::{Group, Nutrition, food_label, groups, parse_id};
use crate::routes::AppState;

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

async fn recipe(state: &AppState, id: &str) -> Result<Recipe, AppError> {
    let id = parse_id(id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(stored.recipe)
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
    let ingredient = usize::try_from(position)
        .ok()
        .and_then(|index| recipe.ingredients.get(index))
        .ok_or(AppError::NotFound)?;
    let fragment = RowFragment {
        id: recipe.id.get(),
        row: Row::new(position, ingredient),
    };
    Ok(Html(fragment.render()?))
}
