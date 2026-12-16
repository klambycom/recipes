//! The food page: a food's names and nutrients, and its units with forms to
//! add, change and delete them (ADR 0011). Plain forms, so the page works
//! without JavaScript.

use askama::Template;
use axum::Form;
use axum::extract::rejection::FormRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use recipe_db::StoredFood;
use recipe_domain::food::FoodId;
use recipe_domain::recipe::Grams;
use recipe_domain::unit::{FoodUnit, FoodUnitId, UnitName, UnitNameError};
use serde::Deserialize;

use crate::error::AppError;
use crate::ingredient_match::parse_grams;
use crate::recipe_form::{format_grams, format_kcal};
use crate::routes::AppState;

/// Parses an id in a food URL, like [`crate::recipes::parse_id`]: a
/// malformed, out-of-range or non-canonical id (`abc`, `+5`, `007`) is a
/// 404.
fn parse_i64(id: &str) -> Result<i64, AppError> {
    match id.parse::<i64>() {
        Ok(parsed) if parsed.to_string() == id => Ok(parsed),
        _ => Err(AppError::NotFound),
    }
}

/// Parses the food id in a food URL, see [`parse_i64`].
pub(crate) fn parse_food_id(id: &str) -> Result<FoodId, AppError> {
    parse_i64(id).map(FoodId::new)
}

/// Parses the unit id in a unit URL, see [`parse_i64`].
fn parse_unit_id(id: &str) -> Result<FoodUnitId, AppError> {
    parse_i64(id).map(FoodUnitId::new)
}

#[derive(Template)]
#[template(path = "foods/show.html")]
struct Show {
    id: i64,
    name: String,
    name_en: Option<String>,
    removed: bool,
    kcal: String,
    protein: String,
    carbs: String,
    fat: String,
    units: Vec<UnitRow>,
    /// The "Add unit" form.
    add: UnitFields,
}

/// A stored unit with its form.
struct UnitRow {
    id: i64,
    fields: UnitFields,
}

/// The fields of a unit form, as typed or as stored, with their messages.
#[derive(Default)]
struct UnitFields {
    name: String,
    grams: String,
    name_error: Option<&'static str>,
    grams_error: Option<&'static str>,
}

impl UnitFields {
    /// A stored unit, with its full weight so saving it unchanged keeps it.
    fn stored(unit: &FoodUnit) -> Self {
        Self {
            name: unit.name.as_str().to_owned(),
            grams: unit.grams.get().to_string(),
            ..Self::default()
        }
    }

    /// The typed values, without messages.
    fn typed(form: &UnitForm) -> Self {
        Self {
            name: form.name.clone(),
            grams: form.grams.clone(),
            ..Self::default()
        }
    }

    /// The typed values with the message for a name another unit has.
    fn duplicate(form: &UnitForm) -> Self {
        Self {
            name_error: Some(DUPLICATE_NAME),
            ..Self::typed(form)
        }
    }
}

impl Show {
    fn new(stored: &StoredFood, units: &[FoodUnit]) -> Self {
        let food = &stored.food;
        let nutrients = &food.nutrients;
        Self {
            id: food.id.get(),
            name: food.name.clone(),
            name_en: food.name_en.clone(),
            removed: stored.removed,
            kcal: format_kcal(nutrients.kcal()),
            protein: format_grams(nutrients.protein_g()),
            carbs: format_grams(nutrients.carbs_g()),
            fat: format_grams(nutrients.fat_g()),
            units: units
                .iter()
                .map(|unit| UnitRow {
                    id: unit.id.get(),
                    fields: UnitFields::stored(unit),
                })
                .collect(),
            add: UnitFields::default(),
        }
    }
}

/// A posted unit form. A missing field is empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct UnitForm {
    name: String,
    grams: String,
}

const INVALID_GRAMS: &str = "Grams must be a number greater than 0.";
const DUPLICATE_NAME: &str = "This food already has a unit with that name.";

const fn name_message(error: UnitNameError) -> &'static str {
    match error {
        UnitNameError::Empty => "Enter a name.",
        UnitNameError::TooLong => "The name can be at most 30 characters.",
        UnitNameError::BuiltIn => "g, hg and kg are built in. Choose another name.",
    }
}

/// Validates the form, or gives the typed values with a message for each
/// invalid field.
fn validate(form: &UnitForm) -> Result<(UnitName, Grams), UnitFields> {
    let name = UnitName::new(&form.name);
    let grams = parse_grams(&form.grams);
    match (name, grams) {
        (Ok(name), Some(grams)) => Ok((name, grams)),
        (name, grams) => Err(UnitFields {
            name_error: name.err().map(name_message),
            grams_error: grams.is_none().then_some(INVALID_GRAMS),
            ..UnitFields::typed(form)
        }),
    }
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

fn unprocessable(page: &Show) -> Result<Response, AppError> {
    Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
}

/// A food that is gone by the time of a write is a 404, like an unknown id.
fn not_found_if_unknown(error: recipe_db::Error) -> AppError {
    match error {
        recipe_db::Error::UnknownFood(_) => AppError::NotFound,
        error => error.into(),
    }
}

/// `GET /foods/{id}`: the food, its nutrients and its units. Removed foods
/// are shown too, with a note.
pub async fn show(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Html<String>, AppError> {
    let id = parse_food_id(&id)?;
    let (stored, units) = food(&state, id).await?;
    Ok(Html(Show::new(&stored, &units).render()?))
}

/// `POST /foods/{id}/units`: adds a unit and redirects to the food page, or
/// shows the page again with 422 and the typed values. An unknown food is a
/// 404, even for an invalid form.
pub async fn add_unit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    form: Result<Form<UnitForm>, FormRejection>,
) -> Result<Response, AppError> {
    let id = parse_food_id(&id)?;
    let (stored, units) = food(&state, id).await?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let invalid = |fields: UnitFields| {
        let mut page = Show::new(&stored, &units);
        page.add = fields;
        unprocessable(&page)
    };

    let (name, grams) = match validate(&form) {
        Ok(valid) => valid,
        Err(fields) => return invalid(fields),
    };
    match recipe_db::add_food_unit(&state.db, id, &name, grams).await {
        Ok(_) => Ok(redirect(id)),
        Err(recipe_db::Error::DuplicateUnitName { .. }) => invalid(UnitFields::duplicate(&form)),
        Err(error) => Err(not_found_if_unknown(error)),
    }
}

/// `POST /foods/{id}/units/{unit_id}`: changes a unit's name and weight and
/// redirects to the food page, or shows the page again with 422 and the
/// typed values in the unit's form. An unknown food, or a unit the food
/// doesn't have, is a 404, even for an invalid form.
pub async fn update_unit(
    State(state): State<AppState>,
    Path((id, unit_id)): Path<(String, String)>,
    form: Result<Form<UnitForm>, FormRejection>,
) -> Result<Response, AppError> {
    let id = parse_food_id(&id)?;
    let unit_id = parse_unit_id(&unit_id)?;
    let (stored, units) = food(&state, id).await?;
    if !units.iter().any(|unit| unit.id == unit_id) {
        return Err(AppError::NotFound);
    }
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let invalid = |fields: UnitFields| {
        let mut page = Show::new(&stored, &units);
        if let Some(row) = page.units.iter_mut().find(|row| row.id == unit_id.get()) {
            row.fields = fields;
        }
        unprocessable(&page)
    };

    let (name, grams) = match validate(&form) {
        Ok(valid) => valid,
        Err(fields) => return invalid(fields),
    };
    match recipe_db::update_food_unit(&state.db, id, unit_id, &name, grams).await {
        Ok(()) => Ok(redirect(id)),
        Err(recipe_db::Error::DuplicateUnitName { .. }) => invalid(UnitFields::duplicate(&form)),
        Err(error) => Err(not_found_if_unknown(error)),
    }
}

/// `POST /foods/{id}/units/{unit_id}/delete`: deletes a unit and redirects
/// to the food page. Ingredient lines matched with it keep their grams. An
/// unknown food, or a unit the food doesn't have, is a 404.
pub async fn delete_unit(
    State(state): State<AppState>,
    Path((id, unit_id)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let id = parse_food_id(&id)?;
    let unit_id = parse_unit_id(&unit_id)?;
    recipe_db::delete_food_unit(&state.db, id, unit_id)
        .await
        .map_err(not_found_if_unknown)?;
    Ok(redirect(id))
}
