//! The foods page, which lists and searches every food, and the food page:
//! a food's names and nutrients, and its units with forms to add, change
//! and delete them (ADR 0011). Plain links and forms, so both pages work
//! without JavaScript.

use std::collections::HashMap;

use askama::Template;
use axum::Form;
use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use recipe_db::StoredFood;
use recipe_domain::food::{Food, FoodId, search_words};
use recipe_domain::recipe::Grams;
use recipe_domain::unit::{FoodUnit, FoodUnitId, UnitName, UnitNameError};
use serde::Deserialize;

use crate::error::AppError;
use crate::ingredient_match::parse_grams;
use crate::recipe_form::{format_grams, format_kcal};
use crate::recipes::parse_url_id;
use crate::routes::AppState;

/// Parses the food id in a food URL, see [`parse_url_id`].
pub(crate) fn parse_food_id(id: &str) -> Result<FoodId, AppError> {
    parse_url_id(id).map(FoodId::new)
}

/// Parses the unit id in a unit URL, see [`parse_url_id`].
fn parse_unit_id(id: &str) -> Result<FoodUnitId, AppError> {
    parse_url_id(id).map(FoodUnitId::new)
}

/// How many foods the foods page shows at a time.
const PAGE_SIZE: usize = 100;

/// The query of `/foods` and `/foods/list`. The fields are strings, so that
/// a malformed number falls back to its default instead of rejecting the
/// request.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListQuery {
    q: String,
    shown: String,
    offset: String,
}

impl ListQuery {
    /// The query, or an empty query if it can't be read, such as one with a
    /// repeated field.
    fn read(query: Result<Query<Self>, QueryRejection>) -> Self {
        query.map_or_default(|Query(query)| query)
    }

    /// How many foods to show from the start of the list: `shown`, or 100
    /// when it is missing, not a number or 0.
    fn shown(&self) -> usize {
        match self.shown.parse() {
            Ok(shown) if shown > 0 => shown,
            _ => PAGE_SIZE,
        }
    }

    /// Where the next foods for "Show more" start, if `offset` is a number.
    fn offset(&self) -> Option<usize> {
        self.offset.parse().ok()
    }
}

/// Every food that matches a query, before the shown slice is taken.
struct Matches {
    foods: Vec<Food>,
    /// Whether the query has a word to search for. Without one, every food
    /// is listed A–Ö.
    searched: bool,
}

impl Matches {
    /// The ranked matches of `q`, or every food A–Ö when `q` has no word of
    /// at least 3 characters (see [`search_words`]). Removed foods are left
    /// out.
    async fn find(state: &AppState, q: &str) -> Result<Self, AppError> {
        if search_words(q).is_empty() {
            Ok(Self {
                foods: recipe_db::list_foods(&state.db).await?,
                searched: false,
            })
        } else {
            Ok(Self {
                foods: recipe_db::search_foods(&state.db, q, usize::MAX).await?,
                searched: true,
            })
        }
    }
}

#[derive(Template)]
#[template(path = "foods/index.html")]
struct Index {
    q: String,
    /// The number of foods, as "2,606 foods".
    all: String,
    list: List,
}

/// The list: the count and column labels, the shown rows and "Show more",
/// or a message when nothing matches.
#[derive(Template)]
#[template(path = "foods/list.html")]
struct List {
    q: String,
    searched: bool,
    /// The count above the rows, as "All 2,606 foods, A–Ö" or "48 foods".
    label: String,
    rows: Rows,
}

impl List {
    fn new(query: &ListQuery, matches: &Matches, recipes: &HashMap<FoodId, u32>) -> Self {
        let count = foods_text(matches.foods.len());
        Self {
            q: query.q.clone(),
            searched: matches.searched,
            label: if matches.searched {
                count
            } else {
                format!("All {count}, A–Ö")
            },
            rows: Rows::new(&matches.foods, 0, query.shown(), &query.q, recipes),
        }
    }
}

/// Some rows of the list, and "Show more" if more foods follow them.
#[derive(Template)]
#[template(path = "foods/rows.html")]
struct Rows {
    rows: Vec<Row>,
    more: Option<More>,
}

impl Rows {
    /// The rows from `start` up to `end` of `foods`, which may be past the
    /// end. A `start` past the end gives no rows.
    fn new(
        foods: &[Food],
        start: usize,
        end: usize,
        q: &str,
        recipes: &HashMap<FoodId, u32>,
    ) -> Self {
        let total = foods.len();
        let end = end.min(total);
        let rows = foods
            .get(start..end)
            .unwrap_or_default()
            .iter()
            .map(|food| Row::new(food, recipes))
            .collect();
        let more = (end < total).then(|| More {
            count: PAGE_SIZE.min(total - end),
            total: foods_text(total),
            href: list_url("/foods", q, ("shown", end + PAGE_SIZE)),
            fragment: list_url("/foods/list", q, ("offset", end)),
        });
        Self { rows, more }
    }
}

/// A food in the list, with its values per 100 g.
struct Row {
    id: i64,
    name: String,
    /// The number of recipes that use the food, 0 for none.
    recipes: u32,
    kcal: String,
    protein: String,
}

impl Row {
    fn new(food: &Food, recipes: &HashMap<FoodId, u32>) -> Self {
        Self {
            id: food.id.get(),
            name: food.name.clone(),
            recipes: recipes.get(&food.id).copied().unwrap_or(0),
            kcal: format_kcal(food.nutrients.kcal()),
            protein: format_grams(food.nutrients.protein_g()),
        }
    }
}

/// "Show N more of M foods": a link to the page with more foods shown, and
/// the URL of the next rows for htmx.
struct More {
    count: usize,
    total: String,
    href: String,
    fragment: String,
}

/// `path` with the query `q`, left out when empty, and one more parameter.
fn list_url(path: &str, q: &str, (key, value): (&str, usize)) -> String {
    let value = value.to_string();
    let mut params = Vec::new();
    if !q.is_empty() {
        params.push(("q", q));
    }
    params.push((key, &value));
    let query = serde_urlencoded::to_string(params).expect("string pairs always encode");
    format!("{path}?{query}")
}

/// A number of foods, with thousands separated by commas: "1 food",
/// "2,606 foods".
fn foods_text(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    let noun = if count == 1 { "food" } else { "foods" };
    format!("{text} {noun}")
}

/// `GET /foods?q=…&shown=…`: the search field and the list, the first
/// `shown` foods (100 by default) of the matches of `q`, or of every food
/// A–Ö when `q` has nothing to search for.
pub async fn index(
    State(state): State<AppState>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Html<String>, AppError> {
    let query = ListQuery::read(query);
    let matches = Matches::find(&state, &query.q).await?;
    let all = if matches.searched {
        recipe_db::list_foods(&state.db).await?.len()
    } else {
        matches.foods.len()
    };
    let recipes = recipe_db::count_recipes_by_food(&state.db).await?;
    let page = Index {
        q: query.q.clone(),
        all: foods_text(all),
        list: List::new(&query, &matches, &recipes),
    };
    Ok(Html(page.render()?))
}

/// `GET /foods/list?q=…&shown=…`: the list for the live search, as on
/// [`index`]. With `offset=N` it is only the 100 rows from `N` and the next
/// "Show more", for "Show more" to replace itself with; an offset past the
/// end gives nothing.
pub async fn list(
    State(state): State<AppState>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Html<String>, AppError> {
    let query = ListQuery::read(query);
    let matches = Matches::find(&state, &query.q).await?;
    let recipes = recipe_db::count_recipes_by_food(&state.db).await?;
    let html = match query.offset() {
        Some(offset) => Rows::new(
            &matches.foods,
            offset,
            offset.saturating_add(PAGE_SIZE),
            &query.q,
            &recipes,
        )
        .render()?,
        None => List::new(&query, &matches, &recipes).render()?,
    };
    Ok(Html(html))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foods_text_separates_thousands_with_commas() {
        assert_eq!(foods_text(0), "0 foods");
        assert_eq!(foods_text(1), "1 food");
        assert_eq!(foods_text(999), "999 foods");
        assert_eq!(foods_text(2_606), "2,606 foods");
        assert_eq!(foods_text(1_234_567), "1,234,567 foods");
    }

    #[test]
    fn list_url_leaves_out_an_empty_query_and_encodes_it() {
        assert_eq!(list_url("/foods", "", ("shown", 200)), "/foods?shown=200");
        assert_eq!(
            list_url("/foods/list", "röd lök&", ("offset", 100)),
            "/foods/list?q=r%C3%B6d+l%C3%B6k%26&offset=100"
        );
    }
}
