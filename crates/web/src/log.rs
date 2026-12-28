//! The daily log: the signed-in user's day page, with what they ate in each
//! meal slot and the day's kcal and protein.

use askama::Template;
use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Form, Router};
use jiff::civil::Date;
use recipe_db::{EntryKind, LogEntry, NewFoodEntry};
use recipe_domain::food::{FoodId, search_words};
use recipe_domain::log::{
    KCAL, LABEL_MAX_CHARS, LabelError, LogEntryId, PROTEIN_G, QuickEstimate, QuickEstimateErrors,
    Slot, Totals, day_totals, food_values, scale_values,
};
use recipe_domain::measurement::ValueError;
use recipe_domain::recipe::{Grams, NutrientTotals};
use serde::Deserialize;

use crate::amounts::{
    Amount, CHOOSE_A_FOOD, CHOOSE_A_UNIT, ChosenFood, FoodOption, INVALID_AMOUNT, Invalid, Preview,
    checked_grams, format_amount,
};
use crate::auth::{CurrentUser, Layout};
use crate::dates::{parse_past_date, today};
use crate::error::{self, AppError};
use crate::foods::parse_food_id;
use crate::ids::parse_url_id;
use crate::numbers::{format_grams, format_kcal, format_weight, parse_decimal, parse_grams};
use crate::routes::AppState;

/// The log's routes, behind the same layers as the rest of the app (see
/// [`crate::routes::router`]).
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/log", get(today_page))
        .route("/log/{date}", get(day))
        .route("/log/{date}/add", get(add))
        .route("/log/{date}/add/foods", get(foods))
        .route("/log/{date}/add/amount", get(amount))
        .route("/log/{date}/add/preview", get(preview))
        .route("/log/{date}/foods", post(add_food))
        .route("/log/{date}/estimates", post(add_estimate))
        .route("/log/entries/{id}", post(update))
        .route("/log/entries/{id}/edit", get(edit))
        .route("/log/entries/{id}/preview", get(edit_preview))
        .route("/log/entries/{id}/delete", post(delete))
}

/// Parses the date in a log URL: a past date or today, written exactly as
/// [`Date`] writes it, so each day has one URL. Anything else is a 404.
fn parse_day(segment: &str, today: Date) -> Result<Date, AppError> {
    match parse_past_date(segment, today) {
        Ok(date) if date.to_string() == segment => Ok(date),
        _ => Err(AppError::NotFound),
    }
}

/// The day page's heading: "Today", "Yesterday", or the weekday and date,
/// such as "Monday 2026-12-21".
fn heading(date: Date, today: Date) -> String {
    if date == today {
        "Today".to_owned()
    } else if today.yesterday().is_ok_and(|yesterday| date == yesterday) {
        "Yesterday".to_owned()
    } else {
        date.strftime("%A %Y-%m-%d").to_string()
    }
}

/// The day before `date`.
fn previous_day(date: Date) -> Option<Date> {
    date.yesterday().ok()
}

/// The day after `date`, or `None` from today on: future days have no page.
fn next_day(date: Date, today: Date) -> Option<Date> {
    if date >= today {
        return None;
    }
    date.tomorrow().ok()
}

/// kcal and protein, formatted: "450" and "20.0".
struct TotalsText {
    kcal: String,
    protein: String,
}

impl TotalsText {
    fn new(kcal: f64, protein_g: f64) -> Self {
        Self {
            kcal: format_kcal(kcal),
            protein: format_grams(protein_g),
        }
    }

    fn of(totals: Totals) -> Self {
        Self::new(totals.kcal, totals.protein_g)
    }
}

/// An entry on the day page.
struct EntryRow {
    /// For the Edit and Delete links.
    id: i64,
    /// The food's name or the quick estimate's label.
    name: String,
    /// For a food, the amount, unit and grams: "2 dl (120 g)".
    amount: Option<String>,
    totals: TotalsText,
}

impl EntryRow {
    fn new(entry: &LogEntry) -> Self {
        let amount = match &entry.kind {
            EntryKind::Food {
                amount,
                unit,
                grams,
                ..
            } => Some(format!(
                "{} {unit} ({} g)",
                format_amount(*amount),
                format_weight(*grams)
            )),
            EntryKind::Estimate => None,
        };
        Self {
            id: entry.id.get(),
            name: entry.name.clone(),
            amount,
            totals: TotalsText::new(entry.kcal, entry.protein_g),
        }
    }
}

/// A meal slot on the day page, with its entries in the order they were
/// added.
struct SlotSection {
    /// The stored value, for the anchor and the Add link.
    slot: &'static str,
    label: &'static str,
    totals: TotalsText,
    rows: Vec<EntryRow>,
}

/// The sections of each slot, in the order of a day, for the day's
/// entries, which [`recipe_db::list_day`] gives in the order they were added.
fn slot_sections(entries: &[LogEntry]) -> (Vec<SlotSection>, TotalsText) {
    let totals = day_totals(entries.iter().map(|e| (e.slot, e.kcal, e.protein_g)));
    let sections = Slot::ALL
        .into_iter()
        .map(|slot| SlotSection {
            slot: slot.as_str(),
            label: slot.label(),
            totals: TotalsText::of(totals.slot(slot)),
            rows: entries
                .iter()
                .filter(|entry| entry.slot == slot)
                .map(EntryRow::new)
                .collect(),
        })
        .collect();
    (sections, TotalsText::of(totals.day))
}

#[derive(Template)]
#[template(path = "log/day.html")]
struct DayPage {
    /// `YYYY-MM-DD`.
    date: String,
    heading: String,
    previous: Option<String>,
    next: Option<String>,
    /// Today, the latest date the picker allows.
    today: String,
    totals: TotalsText,
    slots: Vec<SlotSection>,
    layout: Layout,
}

async fn day_page(
    state: &AppState,
    user: &CurrentUser,
    date: Date,
    today: Date,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let entries = recipe_db::list_day(&state.db, &user.username, date).await?;
    let (slots, totals) = slot_sections(&entries);
    let page = DayPage {
        date: date.to_string(),
        heading: heading(date, today),
        previous: previous_day(date).map(|day| day.to_string()),
        next: next_day(date, today).map(|day| day.to_string()),
        today: today.to_string(),
        totals,
        slots,
        layout,
    };
    Ok(Html(page.render()?))
}

/// The date picker's query. Without `date`, the page is today's.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct DayQuery {
    date: Option<String>,
}

/// `GET /log`: today's page. With `?date=` from the date picker, a redirect
/// to that day's page, built from the parsed date and never from the typed
/// text. An empty, invalid or future date is a 404.
pub async fn today_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    layout: Layout,
    query: Result<Query<DayQuery>, QueryRejection>,
) -> Result<Response, AppError> {
    let Ok(Query(query)) = query else {
        return Err(AppError::NotFound);
    };
    let today = today();
    match query.date {
        Some(date) => {
            let date = parse_past_date(&date, today).map_err(|_| AppError::NotFound)?;
            Ok(Redirect::to(&format!("/log/{date}")).into_response())
        }
        None => Ok(day_page(&state, &user, today, today, layout)
            .await?
            .into_response()),
    }
}

/// `GET /log/{date}`: the day's page. A future, invalid or non-canonical
/// date is a 404.
pub async fn day(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(date): Path<String>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let today = today();
    let date = parse_day(&date, today)?;
    day_page(&state, &user, date, today, layout).await
}

/// How many foods the add page's search shows, besides the chosen food.
const SEARCH_LIMIT: usize = 20;

/// The suffix of the ids in the shared amount and preview templates. The
/// add page has one food form.
const POSITION: u32 = 0;

/// The amount a food starts with, in `g`.
const DEFAULT_GRAMS: &str = "100";

const CHOOSE_A_SLOT: &str = "Choose a meal.";

/// The URL of the add page's grams preview for `date`.
fn preview_url(date: Date) -> String {
    format!("/log/{date}/add/preview")
}

/// A slot in the slot list.
struct SlotOption {
    value: &'static str,
    label: &'static str,
    selected: bool,
}

/// Every slot, with `selected` selected.
fn slot_options(selected: Slot) -> Vec<SlotOption> {
    Slot::ALL
        .into_iter()
        .map(|slot| SlotOption {
            value: slot.as_str(),
            label: slot.label(),
            selected: slot == selected,
        })
        .collect()
}

/// The foods to choose from on the add page.
struct Results {
    foods: Vec<FoodOption>,
    /// Whether a search ran, because the query kept a word (see
    /// [`search_words`]), so an empty list says "No foods found".
    searched: bool,
    /// The id of the food error that describes the choices, after a save
    /// without a valid food.
    described_by: Option<&'static str>,
}

impl Results {
    /// Searches for `q`, with the `chosen` food first and checked, even if
    /// the search doesn't find it. It isn't listed twice.
    async fn search(
        state: &AppState,
        q: &str,
        chosen: Option<&ChosenFood>,
    ) -> Result<Self, AppError> {
        let found = recipe_db::search_foods(&state.db, q, SEARCH_LIMIT).await?;
        let chosen = chosen.map(|chosen| &chosen.food);
        let others = found
            .iter()
            .filter(|food| chosen.is_none_or(|chosen| chosen.id != food.id))
            .map(|food| FoodOption::new(food, false));
        Ok(Self {
            foods: chosen
                .map(|food| FoodOption::new(food, true))
                .into_iter()
                .chain(others)
                .collect(),
            searched: !search_words(q).is_empty(),
            described_by: None,
        })
    }
}

/// The messages of the add page's food form. Only the first invalid of the
/// food, the amount and the unit gets one, as in the matching editor; the
/// slot is checked on its own.
#[derive(Default)]
struct FoodErrors {
    slot: Option<&'static str>,
    food: Option<&'static str>,
}

#[derive(Template)]
#[template(path = "log/add.html")]
struct AddPage {
    /// `YYYY-MM-DD`.
    date: String,
    heading: String,
    /// The slot list of both forms.
    slots: Vec<SlotOption>,
    q: String,
    position: u32,
    preview_url: String,
    results: Results,
    amount: Amount,
    food_errors: FoodErrors,
    food_invalid: bool,
    estimate: EstimateForm,
    estimate_errors: EstimateErrors,
    estimate_invalid: bool,
    layout: Layout,
}

impl AddPage {
    /// The page with empty forms, no food chosen, 100 g, `results` to
    /// choose from, and `slot` selected.
    fn new(date: Date, today: Date, slot: Slot, results: Results, layout: Layout) -> Self {
        Self {
            date: date.to_string(),
            heading: heading(date, today),
            slots: slot_options(slot),
            q: String::new(),
            position: POSITION,
            preview_url: preview_url(date),
            results,
            amount: Amount::new(None, DEFAULT_GRAMS.to_owned(), "g"),
            food_errors: FoodErrors::default(),
            food_invalid: false,
            estimate: EstimateForm::default(),
            estimate_errors: EstimateErrors::default(),
            estimate_invalid: false,
            layout,
        }
    }
}

/// The add page's query. A missing or unknown slot selects Breakfast.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct AddQuery {
    slot: String,
}

/// `GET /log/{date}/add?slot=…`: the page that adds a food or a quick
/// estimate to the day, with the slot `slot` selected in both forms, or
/// Breakfast for a missing or unknown one. A future, invalid or
/// non-canonical date is a 404.
pub async fn add(
    State(state): State<AppState>,
    Path(date): Path<String>,
    layout: Layout,
    query: Result<Query<AddQuery>, QueryRejection>,
) -> Result<Html<String>, AppError> {
    let today = today();
    let date = parse_day(&date, today)?;
    let slot = query
        .ok()
        .and_then(|Query(query)| Slot::parse(&query.slot))
        .unwrap_or(Slot::Breakfast);
    let results = Results::search(&state, "", None).await?;
    let page = AddPage::new(date, today, slot, results, layout);
    Ok(Html(page.render()?))
}

/// The response to a new search: the results, the amount fields for no
/// food, and the query for the form, swapped out of band.
#[derive(Template)]
#[template(path = "log/search.html")]
struct SearchFragment {
    date: String,
    q: String,
    position: u32,
    preview_url: String,
    results: Results,
    amount: Amount,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Search {
    q: String,
}

/// `GET /log/{date}/add/foods?q=…`: the add page's results for a new query,
/// with no food checked. The amount fields are reset to 100 g of no food,
/// so they never belong to a food that is no longer checked. A future,
/// invalid or non-canonical date is a 404.
pub async fn foods(
    State(state): State<AppState>,
    Path(date): Path<String>,
    Query(search): Query<Search>,
) -> Result<Html<String>, AppError> {
    let date = parse_day(&date, today())?;
    let fragment = SearchFragment {
        date: date.to_string(),
        position: POSITION,
        preview_url: preview_url(date),
        results: Results::search(&state, &search.q, None).await?,
        q: search.q,
        amount: Amount::new(None, DEFAULT_GRAMS.to_owned(), "g"),
    };
    Ok(Html(fragment.render()?))
}

#[derive(Template)]
#[template(path = "amounts/amount.html")]
struct AmountFragment {
    position: u32,
    preview_url: String,
    amount: Amount,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct AmountQuery {
    food_id: String,
}

/// `GET /log/{date}/add/amount?food_id=…`: the amount and unit fields for
/// the chosen food, 100 g, and their preview with the link to the food's
/// units. A missing, malformed or unknown food gives only `g`, `hg` and
/// `kg` and an empty preview. A future, invalid or non-canonical date is a
/// 404.
pub async fn amount(
    State(state): State<AppState>,
    Path(date): Path<String>,
    Query(query): Query<AmountQuery>,
) -> Result<Html<String>, AppError> {
    let date = parse_day(&date, today())?;
    let food = parse_food_id(&query.food_id).ok();
    let chosen = ChosenFood::load(&state, food).await?;
    let fragment = AmountFragment {
        position: POSITION,
        preview_url: preview_url(date),
        amount: Amount::new(chosen.as_ref(), DEFAULT_GRAMS.to_owned(), "g"),
    };
    Ok(Html(fragment.render()?))
}

#[derive(Template)]
#[template(path = "amounts/preview.html")]
struct PreviewFragment {
    position: u32,
    preview: Preview,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PreviewQuery {
    food_id: String,
    amount: String,
    unit: String,
}

/// `GET /log/{date}/add/preview?food_id=…&amount=…&unit=…`: the grams of
/// the amount in the unit of the food, with their kcal and protein, parsed
/// like [`add_food`] parses them. Without a known food, a valid amount of
/// at most [`MAX_GRAMS`] or a unit of the food, the figures are left out,
/// with no message. A future, invalid or non-canonical date is a 404.
pub async fn preview(
    State(state): State<AppState>,
    Path(date): Path<String>,
    Query(query): Query<PreviewQuery>,
) -> Result<Html<String>, AppError> {
    parse_day(&date, today())?;
    let food = query.food_id.parse().ok().map(FoodId::new);
    let chosen = ChosenFood::load(&state, food).await?;
    let fragment = PreviewFragment {
        position: POSITION,
        preview: logged_preview(chosen.as_ref(), &query.amount, &query.unit),
    };
    Ok(Html(fragment.render()?))
}

/// The preview of [`Preview::new`], but without figures if a save would
/// refuse the amount, see [`logged_grams`].
fn logged_preview(food: Option<&ChosenFood>, amount: &str, unit: &str) -> Preview {
    let mut preview = Preview::new(food, amount, unit);
    if food.is_some_and(|food| logged_grams(amount, unit, food).is_err()) {
        preview.figures = None;
    }
    preview
}

/// The posted food form. A missing field is empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct FoodForm {
    slot: String,
    food_id: String,
    amount: String,
    unit: String,
    q: String,
}

/// A valid food form, as it is stored.
struct ValidFood {
    slot: Slot,
    entry: NewFoodEntry,
}

/// The most one food entry can weigh, in grams, so that its values stay
/// finite and the entry can be read back.
const MAX_GRAMS: f64 = 10_000.0;
const TOO_MUCH: &str = "Amount must be at most 10000 g.";

/// The first invalid field of a food form: one that the matching editor
/// also refuses, or an amount over [`MAX_GRAMS`].
#[derive(Clone, Copy)]
enum FoodInvalid {
    Field(Invalid),
    TooMuch,
}

impl From<Invalid> for FoodInvalid {
    fn from(field: Invalid) -> Self {
        Self::Field(field)
    }
}

/// The grams of the typed `amount` in `unit` of `food`, with the checks of
/// [`checked_grams`] and at most [`MAX_GRAMS`].
fn logged_grams(amount: &str, unit: &str, food: &ChosenFood) -> Result<Grams, FoodInvalid> {
    let grams = checked_grams(amount, unit, food)?;
    if grams.get() > MAX_GRAMS {
        return Err(FoodInvalid::TooMuch);
    }
    Ok(grams)
}

/// Sets the messages of the amount fields for the invalid `field`.
fn set_amount_errors(amount: &mut Amount, field: Option<FoodInvalid>) {
    amount.value_error = match field {
        Some(FoodInvalid::Field(Invalid::Amount)) => Some(INVALID_AMOUNT),
        Some(FoodInvalid::TooMuch) => Some(TOO_MUCH),
        _ => None,
    };
    amount.unit_error =
        matches!(field, Some(FoodInvalid::Field(Invalid::Unit))).then_some(CHOOSE_A_UNIT);
}

impl FoodForm {
    /// The slot and the entry, or the first invalid of the food, the amount
    /// and the unit, and whether the slot is invalid. `chosen` is the food
    /// loaded for `food_id`.
    fn validate(
        &self,
        chosen: Option<&ChosenFood>,
    ) -> Result<ValidFood, (Option<FoodInvalid>, bool)> {
        let slot = Slot::parse(&self.slot);
        let entry = match chosen {
            None => Err(FoodInvalid::Field(Invalid::Food)),
            Some(chosen) => logged_grams(&self.amount, &self.unit, chosen).and_then(|grams| {
                // Both are valid, since `checked_grams` accepted them.
                let amount = parse_grams(&self.amount).ok_or(Invalid::Amount)?;
                let unit = chosen.unit_name(&self.unit).ok_or(Invalid::Unit)?;
                Ok(NewFoodEntry {
                    food_id: chosen.food.id,
                    name: chosen.food.name.clone(),
                    amount: amount.get(),
                    unit: unit.to_owned(),
                    grams,
                    values: food_values(&chosen.food.nutrients, grams),
                })
            }),
        };
        match (slot, entry) {
            (Some(slot), Ok(entry)) => Ok(ValidFood { slot, entry }),
            (slot, entry) => Err((entry.err(), slot.is_none())),
        }
    }
}

/// The add page again with 422 and the messages: the posted query and its
/// results with the chosen food checked, and the typed amount and unit in
/// the list of the chosen food's units.
async fn invalid_food(
    state: &AppState,
    date: Date,
    layout: Layout,
    form: FoodForm,
    chosen: Option<&ChosenFood>,
    field: Option<FoodInvalid>,
    bad_slot: bool,
) -> Result<Response, AppError> {
    let mut results = Results::search(state, &form.q, chosen).await?;
    let food = matches!(field, Some(FoodInvalid::Field(Invalid::Food))).then_some(CHOOSE_A_FOOD);
    if food.is_some() {
        results.described_by = Some("food-error");
    }
    let mut amount = Amount::new(chosen, form.amount, &form.unit);
    let selected = amount
        .units
        .iter()
        .find(|unit| unit.selected)
        .map_or("g", |unit| unit.value.as_str());
    let preview = logged_preview(chosen, &amount.value, selected);
    amount.preview = preview;
    set_amount_errors(&mut amount, field);
    let slot = Slot::parse(&form.slot).unwrap_or(Slot::Breakfast);
    let page = AddPage {
        q: form.q,
        amount,
        food_errors: FoodErrors {
            slot: bad_slot.then_some(CHOOSE_A_SLOT),
            food,
        },
        food_invalid: true,
        ..AddPage::new(date, today(), slot, results, layout)
    };
    error::unprocessable(&page)
}

/// `POST /log/{date}/foods`: logs the amount of the chosen food in the slot,
/// with the food's name and the values of the grams copied, and the unit
/// stored by its name (ADR 0019). Redirects to the day's slot, or shows the
/// add page again with 422 and a message for the slot and for the first
/// invalid of the food, the amount and the unit, with the same checks as
/// the matching editor. A future, invalid or non-canonical date is a 404.
pub async fn add_food(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(date): Path<String>,
    layout: Layout,
    form: Result<Form<FoodForm>, FormRejection>,
) -> Result<Response, AppError> {
    let date = parse_day(&date, today())?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let food = form.food_id.parse().ok().map(FoodId::new);
    let chosen = ChosenFood::load(&state, food).await?;
    let ValidFood { slot, entry } = match form.validate(chosen.as_ref()) {
        Ok(valid) => valid,
        Err((field, bad_slot)) => {
            return invalid_food(&state, date, layout, form, chosen.as_ref(), field, bad_slot)
                .await;
        }
    };
    match recipe_db::create_food_entry(&state.db, &user.username, date, slot, &entry).await {
        Ok(_) => Ok(Redirect::to(&format!("/log/{date}#{}", slot.as_str())).into_response()),
        Err(recipe_db::Error::UnknownFood(_)) => {
            let field = Some(FoodInvalid::Field(Invalid::Food));
            invalid_food(&state, date, layout, form, None, field, false).await
        }
        Err(error) => Err(error.into()),
    }
}

fn label_message(error: LabelError) -> String {
    match error {
        LabelError::Empty => "Enter a label, such as Café sandwich.".to_owned(),
        LabelError::TooLong => format!("Enter a label of at most {LABEL_MAX_CHARS} characters."),
    }
}

fn kcal_message(error: ValueError) -> String {
    match error {
        ValueError::NotFinite => "Enter the kcal as a number, such as 450.".to_owned(),
        ValueError::BelowMin | ValueError::AboveMax => {
            format!("Enter kcal from {} to {}.", KCAL.start(), KCAL.end())
        }
    }
}

fn protein_message(error: ValueError) -> String {
    match error {
        ValueError::NotFinite => "Enter the protein as a number, such as 20.".to_owned(),
        ValueError::BelowMin | ValueError::AboveMax => format!(
            "Enter protein from {} to {} g.",
            PROTEIN_G.start(),
            PROTEIN_G.end()
        ),
    }
}

/// The messages of the add page's quick-estimate form, one per invalid
/// field.
#[derive(Debug, Default, PartialEq, Eq)]
struct EstimateErrors {
    slot: Option<&'static str>,
    label: Option<String>,
    kcal: Option<String>,
    protein: Option<String>,
}

/// The posted quick-estimate form. A missing field is empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct EstimateForm {
    slot: String,
    label: String,
    kcal: String,
    protein: String,
}

impl EstimateForm {
    /// The slot and the estimate, or a message for each invalid field.
    fn validate(&self) -> Result<(Slot, QuickEstimate), EstimateErrors> {
        // A value that is empty or isn't a number is passed as NaN, which
        // the domain rejects as not finite.
        let value = |text: &str| parse_decimal(text).unwrap_or(f64::NAN);
        match (
            Slot::parse(&self.slot),
            QuickEstimate::new(&self.label, value(&self.kcal), value(&self.protein)),
        ) {
            (Some(slot), Ok(estimate)) => Ok((slot, estimate)),
            (slot, estimate) => {
                let QuickEstimateErrors {
                    label,
                    kcal,
                    protein,
                } = estimate.err().unwrap_or_default();
                Err(EstimateErrors {
                    slot: slot.is_none().then_some(CHOOSE_A_SLOT),
                    label: label.map(label_message),
                    kcal: kcal.map(kcal_message),
                    protein: protein.map(protein_message),
                })
            }
        }
    }
}

/// `POST /log/{date}/estimates`: logs the quick estimate in the slot and
/// redirects to the day's slot, or shows the add page again with 422, the
/// typed values and a message per invalid field. A future, invalid or
/// non-canonical date is a 404.
pub async fn add_estimate(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(date): Path<String>,
    layout: Layout,
    form: Result<Form<EstimateForm>, FormRejection>,
) -> Result<Response, AppError> {
    let today = today();
    let date = parse_day(&date, today)?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    match form.validate() {
        Ok((slot, estimate)) => {
            recipe_db::create_estimate(&state.db, &user.username, date, slot, &estimate).await?;
            Ok(Redirect::to(&format!("/log/{date}#{}", slot.as_str())).into_response())
        }
        Err(errors) => {
            let slot = Slot::parse(&form.slot).unwrap_or(Slot::Breakfast);
            let results = Results::search(&state, "", None).await?;
            let page = AddPage {
                estimate: form,
                estimate_errors: errors,
                estimate_invalid: true,
                ..AddPage::new(date, today, slot, results, layout)
            };
            error::unprocessable(&page)
        }
    }
}

fn parse_entry_id(id: &str) -> Result<LogEntryId, AppError> {
    parse_url_id(id).map(LogEntryId::new)
}

/// A food entry with what editing it needs: the food with its current
/// units, which turn a new amount into grams, and the stored values and
/// grams, which those grams scale. The food's current values are never
/// used (see [`recipe_db::update_food_entry`]).
struct StoredFood {
    chosen: ChosenFood,
    amount: f64,
    unit: String,
    grams: Grams,
    values: NutrientTotals,
}

impl StoredFood {
    /// The food and values of `entry`, or `None` for a quick estimate.
    async fn load(state: &AppState, entry: &LogEntry) -> Result<Option<Self>, AppError> {
        let EntryKind::Food {
            food_id,
            amount,
            unit,
            grams,
            carbs_g,
            fat_g,
        } = &entry.kind
        else {
            return Ok(None);
        };
        // Foods are only ever removed, never deleted, and the entry's
        // foreign key keeps its food, so a missing food means a corrupt
        // database: a 500, like other corrupt stored values.
        let chosen = ChosenFood::load(state, Some(*food_id))
            .await?
            .ok_or(AppError::Db(recipe_db::Error::UnknownFood(*food_id)))?;
        Ok(Some(Self {
            chosen,
            amount: *amount,
            unit: unit.clone(),
            grams: *grams,
            values: NutrientTotals {
                kcal: entry.kcal,
                protein_g: entry.protein_g,
                carbs_g: *carbs_g,
                fat_g: *fat_g,
            },
        }))
    }

    /// The preview of `amount` in `unit`: its grams, with the stored values
    /// scaled to them. Without figures if a save would refuse the amount,
    /// see [`logged_grams`].
    fn preview(&self, amount: &str, unit: &str) -> Preview {
        Preview {
            food_id: Some(self.chosen.food.id.get()),
            figures: logged_grams(amount, unit, &self.chosen).ok().map(|grams| {
                let values = scale_values(&self.values, grams.get() / self.grams.get());
                (
                    format_weight(grams),
                    format_kcal(values.kcal),
                    format_grams(values.protein_g),
                )
            }),
        }
    }

    /// The amount fields with `value` and the unit `selected`, as
    /// [`Amount::new`] makes them, and the preview of [`Self::preview`].
    fn amount(&self, value: String, selected: &str) -> Amount {
        let mut amount = Amount::new(Some(&self.chosen), value, selected);
        let selected = amount
            .units
            .iter()
            .find(|unit| unit.selected)
            .map_or_else(|| "g".to_owned(), |unit| unit.value.clone());
        amount.preview = self.preview(&amount.value, &selected);
        amount
    }

    /// The amount fields as stored: the amount in its unit, or the grams in
    /// `g` if the unit has changed since (see [`ChosenFood::stored_unit`]).
    fn stored_amount(&self) -> Amount {
        match self.chosen.stored_unit(self.amount, &self.unit, self.grams) {
            Some(unit) => self.amount(format_amount(self.amount), &unit),
            None => self.amount(format_amount(self.grams.get()), "g"),
        }
    }

    /// The amount, the unit's name and the grams to store, or the first
    /// invalid of the amount and the unit, with the checks of [`add_food`].
    fn validate(&self, amount: &str, unit: &str) -> Result<(f64, &str, Grams), FoodInvalid> {
        let grams = logged_grams(amount, unit, &self.chosen)?;
        // Both are valid, since `checked_grams` accepted them.
        let amount = parse_grams(amount).ok_or(Invalid::Amount)?;
        let unit = self.chosen.unit_name(unit).ok_or(Invalid::Unit)?;
        Ok((amount.get(), unit, grams))
    }
}

/// The fields of the edit page, by the entry's kind.
enum EditFields {
    /// A food: its stored name and the amount fields.
    Food { name: String, amount: Amount },
    Estimate {
        form: EstimateForm,
        errors: EstimateErrors,
    },
}

#[derive(Template)]
#[template(path = "log/edit.html")]
struct EditPage {
    id: i64,
    /// The entry's day, `YYYY-MM-DD`.
    date: String,
    heading: String,
    slots: Vec<SlotOption>,
    slot_error: Option<&'static str>,
    position: u32,
    preview_url: String,
    entry: EditFields,
    invalid: bool,
    layout: Layout,
}

impl EditPage {
    /// The page for `entry` with `slot` selected and `fields`, without
    /// messages.
    fn new(entry: &LogEntry, slot: Slot, fields: EditFields, layout: Layout) -> Self {
        let id = entry.id.get();
        Self {
            id,
            date: entry.eaten_on.to_string(),
            heading: heading(entry.eaten_on, today()),
            slots: slot_options(slot),
            slot_error: None,
            position: POSITION,
            preview_url: format!("/log/entries/{id}/preview"),
            entry: fields,
            invalid: false,
            layout,
        }
    }
}

/// `GET /log/entries/{id}/edit`: the form for one of the user's entries.
/// A food entry shows its amount in its unit, or its grams in `g` if the
/// unit has been deleted, renamed or given another weight since; a quick
/// estimate shows its label, kcal and protein. An unknown id, or another
/// user's, is a 404.
pub async fn edit(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let id = parse_entry_id(&id)?;
    let entry = recipe_db::get_log_entry(&state.db, &user.username, id).await?;
    let fields = match StoredFood::load(&state, &entry).await? {
        Some(food) => EditFields::Food {
            name: entry.name.clone(),
            amount: food.stored_amount(),
        },
        None => EditFields::Estimate {
            form: EstimateForm {
                slot: entry.slot.as_str().to_owned(),
                label: entry.name.clone(),
                kcal: format_amount(entry.kcal),
                protein: format_amount(entry.protein_g),
            },
            errors: EstimateErrors::default(),
        },
    };
    let page = EditPage::new(&entry, entry.slot, fields, layout);
    Ok(Html(page.render()?))
}

/// `GET /log/entries/{id}/preview?amount=…&unit=…`: the grams of the amount
/// in the unit of the food entry's food, with the entry's stored values
/// scaled to them. Without a valid amount of at most [`MAX_GRAMS`] or a
/// unit of the food, the figures are left out. An unknown id, another
/// user's or a quick estimate's is a 404.
pub async fn edit_preview(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    Query(query): Query<PreviewQuery>,
) -> Result<Html<String>, AppError> {
    let id = parse_entry_id(&id)?;
    let entry = recipe_db::get_log_entry(&state.db, &user.username, id).await?;
    let food = StoredFood::load(&state, &entry)
        .await?
        .ok_or(AppError::NotFound)?;
    let fragment = PreviewFragment {
        position: POSITION,
        preview: food.preview(&query.amount, &query.unit),
    };
    Ok(Html(fragment.render()?))
}

/// The posted edit form, with the fields of both kinds. A missing field is
/// empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct EditForm {
    slot: String,
    amount: String,
    unit: String,
    label: String,
    kcal: String,
    protein: String,
}

/// `POST /log/entries/{id}`: saves one of the user's entries and redirects
/// to its day's slot. A food entry gets the slot, amount and unit, and its
/// stored values are scaled by the new grams; a quick estimate gets the
/// slot, label, kcal and protein. Shows the form again with 422 and the
/// messages of the add page. An unknown id, or another user's, is a 404.
pub async fn update(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    layout: Layout,
    form: Result<Form<EditForm>, FormRejection>,
) -> Result<Response, AppError> {
    let id = parse_entry_id(&id)?;
    // Before the form, so another user's id is a 404 whatever was posted.
    let entry = recipe_db::get_log_entry(&state.db, &user.username, id).await?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let slot = Slot::parse(&form.slot);
    let (fields, slot_error) = if let Some(food) = StoredFood::load(&state, &entry).await? {
        match (slot, food.validate(&form.amount, &form.unit)) {
            (Some(slot), Ok((amount, unit, grams))) => {
                recipe_db::update_food_entry(
                    &state.db,
                    &user.username,
                    id,
                    slot,
                    amount,
                    unit,
                    grams,
                )
                .await?;
                return Ok(saved(entry.eaten_on, slot));
            }
            (_, valid) => {
                let field = valid.err();
                let mut amount = food.amount(form.amount, &form.unit);
                set_amount_errors(&mut amount, field);
                let name = entry.name.clone();
                (
                    EditFields::Food { name, amount },
                    slot.is_none().then_some(CHOOSE_A_SLOT),
                )
            }
        }
    } else {
        let form = EstimateForm {
            slot: form.slot,
            label: form.label,
            kcal: form.kcal,
            protein: form.protein,
        };
        match form.validate() {
            Ok((slot, estimate)) => {
                recipe_db::update_estimate(&state.db, &user.username, id, slot, &estimate).await?;
                return Ok(saved(entry.eaten_on, slot));
            }
            Err(errors) => {
                let slot_error = errors.slot;
                (EditFields::Estimate { form, errors }, slot_error)
            }
        }
    };
    let page = EditPage {
        slot_error,
        invalid: true,
        ..EditPage::new(&entry, slot.unwrap_or(entry.slot), fields, layout)
    };
    error::unprocessable(&page)
}

/// The redirect after a save, to the slot on the entry's day.
fn saved(date: Date, slot: Slot) -> Response {
    Redirect::to(&format!("/log/{date}#{}", slot.as_str())).into_response()
}

/// `POST /log/entries/{id}/delete`: deletes one of the user's entries and
/// redirects to its slot on its day. An unknown id, or another user's, is a
/// 404.
pub async fn delete(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let id = parse_entry_id(&id)?;
    let entry = recipe_db::get_log_entry(&state.db, &user.username, id).await?;
    recipe_db::delete_log_entry(&state.db, &user.username, id).await?;
    Ok(saved(entry.eaten_on, entry.slot))
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use jiff::civil::date;
    use recipe_domain::food::FoodId;
    use recipe_domain::log::LogEntryId;
    use recipe_domain::recipe::Grams;

    use super::*;

    const TODAY: Date = date(2026, 12, 23);

    #[test]
    fn day_in_a_url_is_a_canonical_past_date() {
        assert!(matches!(parse_day("2026-12-23", TODAY), Ok(day) if day == TODAY));
        assert!(matches!(
            parse_day("2024-02-29", TODAY),
            Ok(day) if day == date(2024, 2, 29)
        ));
        for segment in [
            "2026-12-24",
            "",
            " 2026-12-21",
            "2026-12-21 ",
            "2026-02-30",
            "20261221",
            "today",
        ] {
            assert!(
                matches!(parse_day(segment, TODAY), Err(AppError::NotFound)),
                "{segment:?}"
            );
        }
    }

    #[test]
    fn heading_names_today_and_yesterday_and_dates_otherwise() {
        assert_eq!(heading(TODAY, TODAY), "Today");
        assert_eq!(heading(date(2026, 12, 22), TODAY), "Yesterday");
        assert_eq!(heading(date(2026, 12, 21), TODAY), "Monday 2026-12-21");
        assert_eq!(heading(date(2025, 3, 1), TODAY), "Saturday 2025-03-01");
    }

    #[test]
    fn previous_day_is_the_day_before() {
        assert_eq!(previous_day(TODAY), Some(date(2026, 12, 22)));
        assert_eq!(previous_day(date(2026, 1, 1)), Some(date(2025, 12, 31)));
        assert_eq!(previous_day(Date::MIN), None);
    }

    #[test]
    fn next_day_stops_at_today() {
        assert_eq!(next_day(date(2026, 12, 22), TODAY), Some(TODAY));
        assert_eq!(next_day(date(2024, 2, 28), TODAY), Some(date(2024, 2, 29)));
        assert_eq!(next_day(TODAY, TODAY), None);
        assert_eq!(next_day(date(2026, 12, 24), TODAY), None);
    }

    fn entry(slot: Slot, name: &str, kind: EntryKind, kcal: f64, protein_g: f64) -> LogEntry {
        LogEntry {
            id: LogEntryId::new(1),
            eaten_on: TODAY,
            slot,
            name: name.to_owned(),
            kind,
            kcal,
            protein_g,
            created_at: Timestamp::UNIX_EPOCH,
            updated_at: Timestamp::UNIX_EPOCH,
        }
    }

    fn food(amount: f64, unit: &str, grams: f64) -> EntryKind {
        EntryKind::Food {
            food_id: FoodId::new(1),
            amount,
            unit: unit.to_owned(),
            grams: Grams::new(grams).unwrap(),
            carbs_g: 0.0,
            fat_g: 0.0,
        }
    }

    #[test]
    fn food_row_shows_the_amount_unit_and_grams() {
        let row = EntryRow::new(&entry(
            Slot::Lunch,
            "Vetemjöl",
            food(2.0, "dl", 120.0),
            409.2,
            12.36,
        ));
        assert_eq!(row.name, "Vetemjöl");
        assert_eq!(row.amount.as_deref(), Some("2 dl (120 g)"));
        assert_eq!(row.totals.kcal, "409");
        assert_eq!(row.totals.protein, "12.4");

        let row = EntryRow::new(&entry(
            Slot::Lunch,
            "Mjölk",
            food(1.5, "msk", 22.5),
            0.0,
            0.0,
        ));
        assert_eq!(row.amount.as_deref(), Some("1.5 msk (22.5 g)"));
    }

    #[test]
    fn estimate_row_shows_only_its_label() {
        let row = EntryRow::new(&entry(
            Slot::Snack,
            "Café sandwich",
            EntryKind::Estimate,
            450.0,
            20.0,
        ));
        assert_eq!(row.name, "Café sandwich");
        assert_eq!(row.amount, None);
        assert_eq!(row.totals.kcal, "450");
        assert_eq!(row.totals.protein, "20.0");
    }

    fn estimate_form(slot: &str, label: &str, kcal: &str, protein: &str) -> EstimateForm {
        EstimateForm {
            slot: slot.to_owned(),
            label: label.to_owned(),
            kcal: kcal.to_owned(),
            protein: protein.to_owned(),
        }
    }

    #[test]
    fn estimate_form_accepts_a_point_or_a_comma_and_protein_0() {
        let (slot, estimate) = estimate_form("snack", " Café sandwich ", "450,26", " 0 ")
            .validate()
            .unwrap();
        assert_eq!(slot, Slot::Snack);
        assert_eq!(
            estimate,
            QuickEstimate::new("Café sandwich", 450.3, 0.0).unwrap()
        );
        let (_, estimate) = estimate_form("lunch", "Soppa", "300", "12.5")
            .validate()
            .unwrap();
        assert_eq!(estimate.protein_g(), 12.5);
    }

    #[test]
    fn estimate_form_errors_name_each_invalid_field() {
        assert_eq!(
            estimate_form("brunch", " ", "abc", "").validate(),
            Err(EstimateErrors {
                slot: Some("Choose a meal."),
                label: Some("Enter a label, such as Café sandwich.".to_owned()),
                kcal: Some("Enter the kcal as a number, such as 450.".to_owned()),
                protein: Some("Enter the protein as a number, such as 20.".to_owned()),
            })
        );
        assert_eq!(
            estimate_form("lunch", &"a".repeat(101), "5000.1", "-1").validate(),
            Err(EstimateErrors {
                slot: None,
                label: Some("Enter a label of at most 100 characters.".to_owned()),
                kcal: Some("Enter kcal from 0 to 5000.".to_owned()),
                protein: Some("Enter protein from 0 to 500 g.".to_owned()),
            })
        );
        assert_eq!(
            estimate_form("", "Soppa", "300", "inf").validate(),
            Err(EstimateErrors {
                slot: Some("Choose a meal."),
                protein: Some("Enter the protein as a number, such as 20.".to_owned()),
                ..EstimateErrors::default()
            })
        );
    }

    #[test]
    fn sections_follow_the_day_and_keep_the_entry_order() {
        let entries = [
            entry(Slot::Dinner, "Lax", EntryKind::Estimate, 300.0, 30.0),
            entry(Slot::Breakfast, "Gröt", EntryKind::Estimate, 200.0, 6.0),
            entry(Slot::Dinner, "Ris", EntryKind::Estimate, 250.0, 5.0),
        ];
        let (sections, totals) = slot_sections(&entries);

        let slots: Vec<_> = sections.iter().map(|s| (s.slot, s.label)).collect();
        assert_eq!(
            slots,
            [
                ("breakfast", "Breakfast"),
                ("lunch", "Lunch"),
                ("dinner", "Dinner"),
                ("snack", "Snacks"),
            ]
        );
        let names: Vec<Vec<_>> = sections
            .iter()
            .map(|s| s.rows.iter().map(|row| row.name.as_str()).collect())
            .collect();
        assert_eq!(names, [vec!["Gröt"], vec![], vec!["Lax", "Ris"], vec![]]);
        let slot_totals: Vec<_> = sections
            .iter()
            .map(|s| (s.totals.kcal.as_str(), s.totals.protein.as_str()))
            .collect();
        assert_eq!(
            slot_totals,
            [("200", "6.0"), ("0", "0.0"), ("550", "35.0"), ("0", "0.0")]
        );
        assert_eq!(
            (totals.kcal.as_str(), totals.protein.as_str()),
            ("750", "41.0")
        );
    }
}
