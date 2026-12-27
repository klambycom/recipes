//! The foods page, which lists and searches every food, and the food page:
//! a food's names and nutrients, and its units with forms to add, change
//! and delete them (ADR 0011), and the forms to add and edit a food by
//! hand. Plain links and forms, so the pages work without JavaScript.

mod list;

pub use list::{index, list};

use askama::Template;
use axum::Form;
use axum::extract::rejection::FormRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use recipe_db::{RecipeRef, StoredFood};
use recipe_domain::food::{
    Food, FoodId, FoodSource, ManualFood, ManualFoodErrors, ManualFoodNameError,
    ManualFoodValueError,
};
use recipe_domain::recipe::Grams;
use recipe_domain::unit::{FoodUnit, FoodUnitId, UnitName, UnitNameError};
use serde::Deserialize;

use crate::auth::Layout;
use crate::error::AppError;
use crate::ids::parse_url_id;
use crate::numbers::{format_grams, format_kcal, format_weight, parse_decimal, parse_grams};
use crate::routes::AppState;

/// Parses the food id in a food URL, see [`parse_url_id`].
pub(crate) fn parse_food_id(id: &str) -> Result<FoodId, AppError> {
    parse_url_id(id).map(FoodId::new)
}

/// Parses the unit id in a unit URL, see [`parse_url_id`].
fn parse_unit_id(id: &str) -> Result<FoodUnitId, AppError> {
    parse_url_id(id).map(FoodUnitId::new)
}

/// The panel: everything the app has on a food.
#[derive(Template)]
#[template(path = "foods/panel.html")]
struct Panel {
    id: i64,
    name: String,
    name_en: Option<String>,
    kcal: String,
    protein: String,
    /// Grams of protein per 100 kcal, `None` for a food without energy.
    protein_per_100_kcal: Option<String>,
    split: Option<Split>,
    units: Vec<PanelUnit>,
    /// The nutrients per 100 g and per unit.
    nutrients: Vec<NutrientRow>,
    recipes: Vec<RecipeLink>,
    credit: Option<Credit>,
    /// Whether the food was added by hand, so it can be edited.
    manual: bool,
}

/// The share of energy from protein, carbs and fat, as widths in percent
/// for the bar and as rounded percentages.
struct Split {
    label: String,
    protein: Share,
    carbs: Share,
    fat: Share,
}

struct Share {
    width: String,
    percent: String,
}

impl Share {
    fn new(share: f64) -> Self {
        let percent = share * 100.0;
        Self {
            width: format!("{percent:.1}"),
            percent: format!("{percent:.0}"),
        }
    }
}

struct PanelUnit {
    name: String,
    grams: String,
}

/// A nutrient's values: per 100 g first, then per unit.
struct NutrientRow {
    label: &'static str,
    unit: &'static str,
    values: Vec<String>,
}

struct RecipeLink {
    id: i64,
    name: String,
}

/// The credit a food's source asks for.
struct Credit {
    source: &'static str,
    source_url: &'static str,
    /// The food's id in the source, as "food no. 123".
    number: String,
    /// The source's loaded version, if known.
    version: Option<String>,
    licence: &'static str,
    licence_url: &'static str,
}

impl Credit {
    /// The credit for a food from `source`, or `None` for a source that
    /// asks for none.
    fn new(source: FoodSource, source_id: &str, version: Option<String>) -> Option<Self> {
        match source {
            FoodSource::Livsmedelsverket => Some(Self {
                source: "Livsmedelsverket",
                source_url: "https://www.livsmedelsverket.se/",
                number: source_id.to_owned(),
                version,
                licence: "CC BY 4.0",
                licence_url: "https://creativecommons.org/licenses/by/4.0/",
            }),
            FoodSource::Manual => None,
        }
    }
}

impl Panel {
    /// The panel for a stored food, with its units, the recipes that use
    /// it and its source's credit.
    async fn load(state: &AppState, stored: &StoredFood) -> Result<Self, AppError> {
        let food = &stored.food;
        let units = recipe_db::list_food_units(&state.db, food.id).await?;
        let recipes = recipe_db::list_recipes_using_food(&state.db, food.id).await?;
        let version = recipe_db::get_food_source_version(&state.db, food.source).await?;
        Ok(Self::new(stored, &units, &recipes, version))
    }

    fn new(
        stored: &StoredFood,
        units: &[FoodUnit],
        recipes: &[RecipeRef],
        version: Option<String>,
    ) -> Self {
        let food = &stored.food;
        let nutrients = &food.nutrients;
        let row = |label, unit, value: f64, format: fn(f64) -> String| NutrientRow {
            label,
            unit,
            values: std::iter::once(format(value))
                .chain(units.iter().map(|u| format(value * u.grams.get() / 100.0)))
                .collect(),
        };
        Self {
            id: food.id.get(),
            name: food.name.clone(),
            name_en: food.name_en.clone(),
            kcal: format_kcal(nutrients.kcal()),
            protein: format_grams(nutrients.protein_g()),
            protein_per_100_kcal: nutrients.protein_per_100_kcal().map(format_grams),
            split: nutrients.energy_split().map(|split| {
                let (protein, carbs, fat) = (
                    Share::new(split.protein),
                    Share::new(split.carbs),
                    Share::new(split.fat),
                );
                Split {
                    label: format!(
                        "Energy: {} % protein, {} % carbs, {} % fat",
                        protein.percent, carbs.percent, fat.percent
                    ),
                    protein,
                    carbs,
                    fat,
                }
            }),
            units: units
                .iter()
                .map(|unit| PanelUnit {
                    name: unit.name.as_str().to_owned(),
                    grams: format_weight(unit.grams),
                })
                .collect(),
            nutrients: vec![
                row("Energy", "kcal", nutrients.kcal(), format_kcal),
                row("Protein", "g", nutrients.protein_g(), format_grams),
                row("Carbs", "g", nutrients.carbs_g(), format_grams),
                row("Fat", "g", nutrients.fat_g(), format_grams),
            ],
            recipes: recipes
                .iter()
                .map(|recipe| RecipeLink {
                    id: recipe.id.get(),
                    name: recipe.name.as_str().to_owned(),
                })
                .collect(),
            credit: Credit::new(food.source, &stored.source_id, version),
            manual: food.source == FoodSource::Manual,
        }
    }
}

/// `GET /foods/{id}/panel`: the panel for the foods page. An unknown or a
/// removed food is a 404, since the page never lists removed foods.
pub async fn panel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Html<String>, AppError> {
    let id = parse_food_id(&id)?;
    let stored = recipe_db::get_food(&state.db, id)
        .await?
        .filter(|stored| !stored.removed)
        .ok_or(AppError::NotFound)?;
    Ok(Html(Panel::load(&state, &stored).await?.render()?))
}

#[derive(Template)]
#[template(path = "foods/show.html")]
struct Show {
    id: i64,
    name: String,
    name_en: Option<String>,
    /// Whether the food was added by hand, so it can be edited.
    manual: bool,
    removed: bool,
    kcal: String,
    protein: String,
    carbs: String,
    fat: String,
    units: Vec<UnitRow>,
    /// The "Add unit" form.
    add: UnitFields,
    /// The food's name, when Restore was refused because another manual
    /// food has it now.
    taken_name: Option<String>,
    layout: Layout,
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
    fn new(stored: &StoredFood, units: &[FoodUnit], layout: Layout) -> Self {
        let food = &stored.food;
        let nutrients = &food.nutrients;
        Self {
            id: food.id.get(),
            name: food.name.clone(),
            name_en: food.name_en.clone(),
            manual: food.source == FoodSource::Manual,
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
            taken_name: None,
            layout,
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

/// A food that is gone by the time of a write is a 404, like an unknown id,
/// and so is a write only manual foods take on a food from another source.
fn not_found_if_unknown(error: recipe_db::Error) -> AppError {
    match error {
        recipe_db::Error::UnknownFood(_) | recipe_db::Error::NotManualFood(_) => AppError::NotFound,
        error => error.into(),
    }
}

/// `GET /foods/{id}`: the food, its nutrients and its units. Removed foods
/// are shown too, with a note.
pub async fn show(
    State(state): State<AppState>,
    Path(id): Path<String>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let id = parse_food_id(&id)?;
    let (stored, units) = food(&state, id).await?;
    Ok(Html(Show::new(&stored, &units, layout).render()?))
}

/// `POST /foods/{id}/units`: adds a unit and redirects to the food page, or
/// shows the page again with 422 and the typed values. An unknown food is a
/// 404, even for an invalid form.
pub async fn add_unit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    layout: Layout,
    form: Result<Form<UnitForm>, FormRejection>,
) -> Result<Response, AppError> {
    let id = parse_food_id(&id)?;
    let (stored, units) = food(&state, id).await?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let invalid = |fields: UnitFields| {
        let mut page = Show::new(&stored, &units, layout);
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
    layout: Layout,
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
        let mut page = Show::new(&stored, &units, layout);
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

/// The form for a food added by hand, shared by `/foods/new` and the edit
/// page. Only the new-food form has the unit row.
#[derive(Template)]
#[template(path = "foods/form.html")]
struct FormPage {
    title: &'static str,
    action: String,
    cancel: String,
    fields: FoodFields,
    /// The optional first unit, `None` on the edit form.
    unit: Option<UnitFields>,
    invalid: bool,
    layout: Layout,
}

impl FormPage {
    fn new_food(fields: FoodFields, unit: UnitFields, layout: Layout) -> Self {
        Self {
            title: "New food",
            action: "/foods".to_owned(),
            cancel: "/foods".to_owned(),
            invalid: fields.is_invalid() || unit.is_invalid(),
            fields,
            unit: Some(unit),
            layout,
        }
    }

    /// The edit form of the manual food `stored`, without the unit row.
    /// Cancel goes back to where saving goes: the foods page, or the food's
    /// page for a removed food, which the list doesn't show.
    fn edit_food(stored: &StoredFood, fields: FoodFields, layout: Layout) -> Self {
        let id = stored.food.id;
        Self {
            title: "Edit food",
            action: format!("/foods/{}", id.get()),
            cancel: saved_url(stored),
            invalid: fields.is_invalid(),
            fields,
            unit: None,
            layout,
        }
    }
}

/// A posted food form. A missing field is empty. The edit form has no
/// unit row, so its unit fields stay empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct FoodForm {
    name: String,
    kcal: String,
    protein: String,
    carbs: String,
    fat: String,
    unit_name: String,
    unit_grams: String,
}

/// The name and values of the food form, as typed or as stored, with their
/// messages.
#[derive(Default)]
struct FoodFields {
    name: String,
    kcal: String,
    protein: String,
    carbs: String,
    fat: String,
    name_error: Option<&'static str>,
    kcal_error: Option<&'static str>,
    protein_error: Option<&'static str>,
    carbs_error: Option<&'static str>,
    fat_error: Option<&'static str>,
    /// The message for protein, carbs and fat together over 100 g.
    macros_error: Option<&'static str>,
}

impl FoodFields {
    /// The typed values, without messages.
    fn typed(form: &FoodForm) -> Self {
        Self {
            name: form.name.clone(),
            kcal: form.kcal.clone(),
            protein: form.protein.clone(),
            carbs: form.carbs.clone(),
            fat: form.fat.clone(),
            ..Self::default()
        }
    }

    /// A stored food's name and values, in full so saving them unchanged
    /// keeps them.
    fn stored(food: &Food) -> Self {
        let nutrients = &food.nutrients;
        Self {
            name: food.name.clone(),
            kcal: nutrients.kcal().to_string(),
            protein: nutrients.protein_g().to_string(),
            carbs: nutrients.carbs_g().to_string(),
            fat: nutrients.fat_g().to_string(),
            ..Self::default()
        }
    }

    /// The typed values with a message for each invalid field.
    fn invalid(form: &FoodForm, errors: ManualFoodErrors) -> Self {
        Self {
            name_error: errors.name.map(food_name_message),
            kcal_error: errors.kcal.map(kcal_message),
            protein_error: errors.protein_g.map(macro_message),
            carbs_error: errors.carbs_g.map(macro_message),
            fat_error: errors.fat_g.map(macro_message),
            macros_error: errors.macros_over_limit.then_some(MACROS_OVER_LIMIT),
            ..Self::typed(form)
        }
    }

    /// The typed values with the message for a name another manual food
    /// has.
    fn duplicate(form: &FoodForm) -> Self {
        Self {
            name_error: Some(DUPLICATE_FOOD_NAME),
            ..Self::typed(form)
        }
    }

    const fn is_invalid(&self) -> bool {
        self.name_error.is_some()
            || self.kcal_error.is_some()
            || self.protein_error.is_some()
            || self.carbs_error.is_some()
            || self.fat_error.is_some()
            || self.macros_error.is_some()
    }
}

impl UnitFields {
    const fn is_invalid(&self) -> bool {
        self.name_error.is_some() || self.grams_error.is_some()
    }
}

const DUPLICATE_FOOD_NAME: &str = "One of your foods already has this name.";
const NOT_A_NUMBER: &str = "Enter a number, such as 12.5.";
const NEGATIVE_VALUE: &str = "Enter 0 or more.";
const MACROS_OVER_LIMIT: &str = "Protein, carbs and fat can be at most 100 g together.";

const fn food_name_message(error: ManualFoodNameError) -> &'static str {
    match error {
        ManualFoodNameError::Empty => "Enter a name.",
        ManualFoodNameError::TooLong => "The name can be at most 100 characters.",
    }
}

const fn kcal_message(error: ManualFoodValueError) -> &'static str {
    match error {
        ManualFoodValueError::NotFinite => NOT_A_NUMBER,
        ManualFoodValueError::Negative => NEGATIVE_VALUE,
        ManualFoodValueError::OverLimit => "Energy can be at most 900 kcal.",
    }
}

const fn macro_message(error: ManualFoodValueError) -> &'static str {
    match error {
        ManualFoodValueError::NotFinite => NOT_A_NUMBER,
        ManualFoodValueError::Negative => NEGATIVE_VALUE,
        ManualFoodValueError::OverLimit => "The value can be at most 100 g.",
    }
}

/// Validates the name and values, or gives the typed values with a message
/// for each invalid field.
fn validate_food(form: &FoodForm) -> Result<ManualFood, Box<FoodFields>> {
    // Each value per 100 g accepts 0, unlike `parse_grams`. `inf` and `NaN`
    // parse, and `ManualFood::new` rejects them as not finite and checks the
    // range. A value that isn't a number is passed as NaN, which the domain
    // rejects as not finite, so it gets the same message and leaves out the
    // sum.
    let value = |text: &str| parse_decimal(text).unwrap_or(f64::NAN);
    ManualFood::new(
        &form.name,
        value(&form.kcal),
        value(&form.protein),
        value(&form.carbs),
        value(&form.fat),
    )
    .map_err(|errors| Box::new(FoodFields::invalid(form, errors)))
}

/// Validates the unit row: `None` when both fields are empty, or the typed
/// values with a message for each invalid field, as on the unit forms.
fn validate_unit_row(form: &FoodForm) -> Result<Option<(UnitName, Grams)>, UnitFields> {
    let unit = unit_row(form);
    if unit.name.trim().is_empty() && unit.grams.trim().is_empty() {
        return Ok(None);
    }
    validate(&unit).map(Some)
}

/// The unit row of the food form, as a unit form.
fn unit_row(form: &FoodForm) -> UnitForm {
    UnitForm {
        name: form.unit_name.clone(),
        grams: form.unit_grams.clone(),
    }
}

/// The page for a food, picked in the list.
fn redirect_to_list(id: FoodId) -> Response {
    Redirect::to(&format!("/foods?food={}", id.get())).into_response()
}

/// Where saving a manual food goes: the foods page with it picked, or its
/// own page when it is removed, since the list doesn't show removed foods.
fn saved_url(stored: &StoredFood) -> String {
    let id = stored.food.id.get();
    if stored.removed {
        format!("/foods/{id}")
    } else {
        format!("/foods?food={id}")
    }
}

/// The manual food, removed or not. An unknown food, or one from another
/// source, is a 404.
async fn manual_food(state: &AppState, id: FoodId) -> Result<StoredFood, AppError> {
    recipe_db::get_food(&state.db, id)
        .await?
        .filter(|stored| stored.food.source == FoodSource::Manual)
        .ok_or(AppError::NotFound)
}

fn unprocessable_form(page: &FormPage) -> Result<Response, AppError> {
    Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
}

/// `GET /foods/new`: the empty form for a food added by hand.
pub async fn new(layout: Layout) -> Result<Html<String>, AppError> {
    let page = FormPage::new_food(FoodFields::default(), UnitFields::default(), layout);
    Ok(Html(page.render()?))
}

/// `POST /foods`: adds a food by hand, with its first unit if the unit row
/// is filled in, and redirects to the foods page with it picked. Shows the
/// form again with 422, the typed values and a message per field when a
/// field is invalid or another manual food has the name.
pub async fn create(
    State(state): State<AppState>,
    layout: Layout,
    Form(form): Form<FoodForm>,
) -> Result<Response, AppError> {
    let (food, unit) = match (validate_food(&form), validate_unit_row(&form)) {
        (Ok(food), Ok(unit)) => (food, unit),
        (food, unit) => {
            let fields = food.map_or_else(|fields| *fields, |_| FoodFields::typed(&form));
            let unit = unit
                .err()
                .unwrap_or_else(|| UnitFields::typed(&unit_row(&form)));
            return unprocessable_form(&FormPage::new_food(fields, unit, layout));
        }
    };
    let unit_ref = unit.as_ref().map(|(name, grams)| (name, *grams));
    match recipe_db::create_manual_food(&state.db, &food, unit_ref).await {
        Ok(id) => Ok(redirect_to_list(id)),
        Err(recipe_db::Error::DuplicateFoodName { .. }) => {
            let page = FormPage::new_food(
                FoodFields::duplicate(&form),
                UnitFields::typed(&unit_row(&form)),
                layout,
            );
            unprocessable_form(&page)
        }
        Err(error) => Err(error.into()),
    }
}

/// `GET /foods/{id}/edit`: the form to change a manual food's name and
/// values, filled in with them. A food from another source is a 404.
pub async fn edit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let id = parse_food_id(&id)?;
    let stored = manual_food(&state, id).await?;
    let page = FormPage::edit_food(&stored, FoodFields::stored(&stored.food), layout);
    Ok(Html(page.render()?))
}

/// `POST /foods/{id}`: changes a manual food's name and values and
/// redirects to the foods page with it picked, or to its own page when it
/// is removed. Shows the form again with 422, the typed values and a
/// message per field when a field is invalid or another manual food has the
/// name. A food from another source is a 404, even for an invalid form.
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    layout: Layout,
    form: Result<Form<FoodForm>, FormRejection>,
) -> Result<Response, AppError> {
    let id = parse_food_id(&id)?;
    let stored = manual_food(&state, id).await?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let food = match validate_food(&form) {
        Ok(food) => food,
        Err(fields) => {
            return unprocessable_form(&FormPage::edit_food(&stored, *fields, layout));
        }
    };
    match recipe_db::update_manual_food(&state.db, id, &food).await {
        Ok(()) => Ok(Redirect::to(&saved_url(&stored)).into_response()),
        Err(recipe_db::Error::DuplicateFoodName { .. }) => {
            let page = FormPage::edit_food(&stored, FoodFields::duplicate(&form), layout);
            unprocessable_form(&page)
        }
        Err(error) => Err(not_found_if_unknown(error)),
    }
}

/// `POST /foods/{id}/remove`: removes a manual food, so it is left out of
/// search and the list but recipes keep it, and redirects to its page.
/// Removing a removed food changes nothing. A food from another source is a
/// 404.
pub async fn remove(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let id = parse_food_id(&id)?;
    recipe_db::remove_manual_food(&state.db, id)
        .await
        .map_err(not_found_if_unknown)?;
    Ok(redirect(id))
}

/// `POST /foods/{id}/restore`: restores a removed manual food and redirects
/// to its page. Restoring a food that isn't removed changes nothing. When
/// another manual food has its name now, shows the page with 422 and a
/// message above Restore, and nothing is written. A food from another
/// source is a 404.
pub async fn restore(
    State(state): State<AppState>,
    Path(id): Path<String>,
    layout: Layout,
) -> Result<Response, AppError> {
    let id = parse_food_id(&id)?;
    match recipe_db::restore_manual_food(&state.db, id).await {
        Ok(()) => Ok(redirect(id)),
        Err(recipe_db::Error::DuplicateFoodName { name }) => {
            let (stored, units) = food(&state, id).await?;
            let mut page = Show::new(&stored, &units, layout);
            page.taken_name = Some(name);
            unprocessable(&page)
        }
        Err(error) => Err(not_found_if_unknown(error)),
    }
}
