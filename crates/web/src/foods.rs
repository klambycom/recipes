//! The foods pages. Plain links and forms, so the pages work without
//! JavaScript.
//!
//! - `list`: the foods page, which lists and searches every food.
//! - `panel`: the panel of the picked food on the foods page.
//! - `units`: the food page, with its units (ADR 0011).
//! - `manual`: the forms to add, edit, remove and restore a food by hand.

mod list;
mod manual;
mod panel;
mod units;

pub use list::{index, list};
pub use manual::{create, edit, new, remove, restore, update};
pub use panel::panel;
pub use units::{add_unit, delete_unit, show, update_unit};

use axum::response::{IntoResponse, Redirect, Response};
use recipe_db::StoredFood;
use recipe_domain::food::FoodId;
use recipe_domain::unit::FoodUnit;

use crate::error::AppError;
use crate::ids::parse_url_id;
use crate::routes::AppState;

/// Parses the food id in a food URL, see [`parse_url_id`].
pub(crate) fn parse_food_id(id: &str) -> Result<FoodId, AppError> {
    parse_url_id(id).map(FoodId::new)
}

/// The food and its units. An unknown food is a 404.
async fn food(state: &AppState, id: FoodId) -> Result<(StoredFood, Vec<FoodUnit>), AppError> {
    let stored = recipe_db::get_food(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let units = recipe_db::list_food_units(&state.db, id).await?;
    Ok((stored, units))
}

fn redirect(id: FoodId) -> Response {
    Redirect::to(&format!("/foods/{}", id.get())).into_response()
}

/// A food that is gone by the time of a write is a 404, like an unknown id,
/// and so is a write only manual foods take on a food from another source.
fn not_found_if_unknown(error: recipe_db::Error) -> AppError {
    match error {
        recipe_db::Error::UnknownFood(_) | recipe_db::Error::NotManualFood(_) => AppError::NotFound,
        error => error.into(),
    }
}
