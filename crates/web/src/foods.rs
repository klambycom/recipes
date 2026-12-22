//! The foods page, which lists and searches every food, and the food page:
//! a food's names and nutrients, and its units with forms to add, change
//! and delete them (ADR 0011), and the forms to add and edit a food by
//! hand. Plain links and forms, so the pages work without JavaScript.

use std::collections::HashMap;

use askama::Template;
use axum::Form;
use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use recipe_db::{RecipeRef, StoredFood};
use recipe_domain::food::{
    Food, FoodId, FoodSource, ManualFood, ManualFoodErrors, ManualFoodNameError,
    ManualFoodValueError, search_words,
};
use recipe_domain::recipe::Grams;
use recipe_domain::unit::{FoodUnit, FoodUnitId, UnitName, UnitNameError};
use serde::Deserialize;

use crate::auth::Layout;
use crate::error::AppError;
use crate::ingredient_match::{format_weight, parse_grams};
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

/// The header that has htmx replace the URL in the address bar.
const HX_REPLACE_URL: HeaderName = HeaderName::from_static("hx-replace-url");

/// The query of `/foods` and `/foods/list`. The fields are strings, so that
/// a malformed number falls back to its default instead of rejecting the
/// request.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListQuery {
    q: String,
    food: String,
    shown: String,
    offset: String,
    mine: String,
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

    /// The picked food, if `food` is a number. It may not be in the list.
    fn food(&self) -> Option<FoodId> {
        self.food.parse().ok().map(FoodId::new)
    }

    /// Whether only manual foods are listed: `mine=1`. Any other value is
    /// off.
    fn mine(&self) -> bool {
        self.mine == "1"
    }
}

/// What the links in the list keep: the query, the "My foods" filter and
/// the picked food.
#[derive(Clone, Copy)]
struct ListState<'a> {
    q: &'a str,
    mine: bool,
    food: Option<FoodId>,
}

/// Every food that matches a query, before the shown slice is taken.
struct Matches {
    foods: Vec<Food>,
    /// Whether the query has a word to search for. Without one, every food
    /// is listed A–Ö.
    searched: bool,
    /// Whether only manual foods are listed.
    mine: bool,
}

impl Matches {
    /// The ranked matches of `q`, or every food A–Ö when `q` has no word of
    /// at least 3 characters (see [`search_words`]), only the manual ones
    /// when `mine` is set. Removed foods are left out.
    async fn find(state: &AppState, q: &str, mine: bool) -> Result<Self, AppError> {
        let searched = !search_words(q).is_empty();
        let mut foods = if searched {
            recipe_db::search_foods(&state.db, q, usize::MAX).await?
        } else {
            recipe_db::list_foods(&state.db).await?
        };
        if mine {
            foods.retain(|food| food.source == FoodSource::Manual);
        }
        Ok(Self {
            foods,
            searched,
            mine,
        })
    }

    /// Whether the list leaves out some foods, so its length isn't the
    /// number of foods.
    const fn filtered(&self) -> bool {
        self.searched || self.mine
    }
}

#[derive(Template)]
#[template(path = "foods/index.html")]
struct Index {
    q: String,
    /// Whether the "My foods" box is ticked.
    mine: bool,
    /// The number of foods, as "2,606 foods".
    all: String,
    list: List,
    /// The food in the panel, for the search form to keep.
    food: Option<i64>,
    /// The panel, or `None` when nothing matches.
    panel: Option<Panel>,
    /// Whether the phone sheet starts open: only when `food` named a food
    /// in the list.
    open: bool,
    layout: Layout,
}

/// The list: the count and column labels, the shown rows and "Show more",
/// or a message when nothing matches.
#[derive(Template)]
#[template(path = "foods/list.html")]
struct List {
    q: String,
    searched: bool,
    mine: bool,
    /// The count above the rows, as "All 2,606 foods, A–Ö", "48 foods" or
    /// "3 foods of your own, A–Ö".
    label: String,
    rows: Rows,
}

impl List {
    fn new(
        query: &ListQuery,
        state: ListState<'_>,
        matches: &Matches,
        recipes: &HashMap<FoodId, u32>,
    ) -> Self {
        let count = foods_text(matches.foods.len());
        Self {
            q: query.q.clone(),
            searched: matches.searched,
            mine: matches.mine,
            label: match (matches.mine, matches.searched) {
                (true, true) => format!("{count} of your own"),
                (true, false) => format!("{count} of your own, A–Ö"),
                (false, true) => count,
                (false, false) => format!("All {count}, A–Ö"),
            },
            rows: Rows::new(&matches.foods, 0, query.shown(), state, recipes),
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
    /// The rows from `start` up to `shown` of `foods`, which may be past the
    /// end. A `start` past the end gives no rows. The rows link to the page
    /// with `shown` foods shown, as asked even past the end, and the picked
    /// food's row is marked.
    fn new(
        foods: &[Food],
        start: usize,
        shown: usize,
        state: ListState<'_>,
        recipes: &HashMap<FoodId, u32>,
    ) -> Self {
        let total = foods.len();
        let end = shown.min(total);
        let rows = foods
            .get(start..end)
            .unwrap_or_default()
            .iter()
            .map(|food| Row::new(food, state, shown, recipes))
            .collect();
        let more = (end < total).then(|| More {
            count: PAGE_SIZE.min(total - end),
            total: foods_text(total),
            href: list_url("/foods", state, Some(("shown", end + PAGE_SIZE))),
            fragment: list_url("/foods/list", state, Some(("offset", end))),
        });
        Self { rows, more }
    }
}

/// A food in the list, with its values per 100 g.
struct Row {
    id: i64,
    name: String,
    /// The page with this food picked.
    href: String,
    /// Whether this is the picked food.
    current: bool,
    /// The number of recipes that use the food, 0 for none.
    recipes: u32,
    /// Whether the food was added by hand, for the "My food" badge.
    manual: bool,
    kcal: String,
    protein: String,
}

impl Row {
    fn new(
        food: &Food,
        state: ListState<'_>,
        shown: usize,
        recipes: &HashMap<FoodId, u32>,
    ) -> Self {
        let picked = ListState {
            food: Some(food.id),
            ..state
        };
        Self {
            id: food.id.get(),
            name: food.name.clone(),
            href: list_url("/foods", picked, Some(("shown", shown))),
            current: state.food == Some(food.id),
            recipes: recipes.get(&food.id).copied().unwrap_or(0),
            manual: food.source == FoodSource::Manual,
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

/// `path` with the query `q`, `mine=1` and the picked food, each left out
/// when there is none, and maybe one more parameter.
fn list_url(path: &str, state: ListState<'_>, param: Option<(&str, usize)>) -> String {
    let food = state.food.map(|food| food.get().to_string());
    let param = param.map(|(key, value)| (key, value.to_string()));
    let mut params = Vec::new();
    if !state.q.is_empty() {
        params.push(("q", state.q));
    }
    if state.mine {
        params.push(("mine", "1"));
    }
    if let Some(food) = &food {
        params.push(("food", food));
    }
    if let Some((key, value)) = &param {
        params.push((key, value));
    }
    if params.is_empty() {
        return path.to_owned();
    }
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

/// `GET /foods?q=…&mine=1&food=…&shown=…`: the search field and the list,
/// the first `shown` foods (100 by default) of the matches of `q`, or of
/// every food A–Ö when `q` has nothing to search for, only the manual ones
/// with `mine=1`, and the panel of the food `food`. When `food` isn't in
/// the list, the panel has the list's first food, and the phone sheet
/// starts closed. The header always counts every food.
pub async fn index(
    State(state): State<AppState>,
    query: Result<Query<ListQuery>, QueryRejection>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let query = ListQuery::read(query);
    let matches = Matches::find(&state, &query.q, query.mine()).await?;
    let all = if matches.filtered() {
        recipe_db::count_foods(&state.db).await?
    } else {
        matches.foods.len()
    };
    let requested = query
        .food()
        .and_then(|id| matches.foods.iter().find(|food| food.id == id));
    let open = requested.is_some();
    let picked = requested
        .or_else(|| matches.foods.first())
        .map(|food| food.id);
    let panel = match picked {
        Some(id) => {
            let stored = recipe_db::get_food(&state.db, id)
                .await?
                .ok_or(AppError::NotFound)?;
            Some(Panel::load(&state, &stored).await?)
        }
        None => None,
    };
    let recipes = recipe_db::count_recipes_by_food(&state.db).await?;
    let list_state = ListState {
        q: &query.q,
        mine: matches.mine,
        food: picked,
    };
    let page = Index {
        q: query.q.clone(),
        mine: matches.mine,
        all: foods_text(all),
        list: List::new(&query, list_state, &matches, &recipes),
        food: picked.map(FoodId::get),
        panel,
        open,
        layout,
    };
    Ok(Html(page.render()?))
}

/// `GET /foods/list?q=…&mine=1&food=…&shown=…`: the list for the live
/// search and the "My foods" box, as on [`index`], with the row of `food`
/// marked if it is in the list. It replaces the URL with the page's,
/// `/foods?q=…&mine=1&food=…`. With `offset=N`
/// it is only the 100 rows from `N` and the next "Show more", for "Show
/// more" to replace itself with; an offset past the end gives nothing.
pub async fn list(
    State(state): State<AppState>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Response, AppError> {
    let query = ListQuery::read(query);
    let matches = Matches::find(&state, &query.q, query.mine()).await?;
    let recipes = recipe_db::count_recipes_by_food(&state.db).await?;
    let list_state = ListState {
        q: &query.q,
        mine: matches.mine,
        food: query.food(),
    };
    if let Some(offset) = query.offset() {
        let rows = Rows::new(
            &matches.foods,
            offset,
            offset.saturating_add(PAGE_SIZE),
            list_state,
            &recipes,
        );
        return Ok(Html(rows.render()?).into_response());
    }
    let url = HeaderValue::try_from(list_url("/foods", list_state, None))
        .expect("URL-encoded text is a valid header value");
    let list = List::new(&query, list_state, &matches, &recipes);
    Ok(([(HX_REPLACE_URL, url)], Html(list.render()?)).into_response())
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

/// Parses a value per 100 g of the food form. Accepts `,` or `.` as the
/// decimal point, surrounding spaces and 0, unlike [`parse_grams`]. Gives
/// `None` for text that isn't a number. `inf` and `NaN` parse, and
/// [`ManualFood::new`] rejects them as not finite. The range is checked by
/// [`ManualFood::new`] too.
fn parse_value(text: &str) -> Option<f64> {
    text.trim().replacen(',', ".", 1).parse().ok()
}

/// Validates the name and values, or gives the typed values with a message
/// for each invalid field.
fn validate_food(form: &FoodForm) -> Result<ManualFood, Box<FoodFields>> {
    // A value that isn't a number is passed as NaN, which the domain rejects
    // as not finite, so it gets the same message and leaves out the sum.
    let value = |text: &str| parse_value(text).unwrap_or(f64::NAN);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_value_accepts_0_and_either_decimal_point() {
        assert_eq!(parse_value("0"), Some(0.0));
        assert_eq!(parse_value("12,5"), Some(12.5));
        assert_eq!(parse_value("12.5"), Some(12.5));
        assert_eq!(parse_value("  7 "), Some(7.0));
        assert_eq!(parse_value(""), None);
        assert_eq!(parse_value("   "), None);
        assert_eq!(parse_value("abc"), None);
        assert_eq!(parse_value("12 g"), None);
        assert_eq!(parse_value("1,2,3"), None);
    }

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
        let empty = ListState {
            q: "",
            mine: false,
            food: None,
        };
        assert_eq!(list_url("/foods", empty, None), "/foods");
        assert_eq!(
            list_url("/foods", empty, Some(("shown", 200))),
            "/foods?shown=200"
        );
        let state = ListState {
            q: "röd lök&",
            mine: false,
            food: Some(FoodId::new(7)),
        };
        assert_eq!(
            list_url("/foods/list", state, Some(("offset", 100))),
            "/foods/list?q=r%C3%B6d+l%C3%B6k%26&food=7&offset=100"
        );
        assert_eq!(
            list_url("/foods", ListState { q: "", ..state }, None),
            "/foods?food=7"
        );
        assert_eq!(
            list_url(
                "/foods",
                ListState {
                    mine: true,
                    ..state
                },
                None
            ),
            "/foods?q=r%C3%B6d+l%C3%B6k%26&mine=1&food=7"
        );
        assert_eq!(
            list_url(
                "/foods",
                ListState {
                    mine: true,
                    ..empty
                },
                None
            ),
            "/foods?mine=1"
        );
    }
}
