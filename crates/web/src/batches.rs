//! Cooking a recipe: the cook form, which records a batch, and its preview
//! of the nutrition per portion; the recipe page's Cooked rows, and
//! deleting a batch.

use askama::Template;
use axum::Form;
use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use recipe_db::Batch;
use recipe_domain::recipe::{
    BatchId, Recipe, RecipeId, RecipeNutrition, Servings, nutrition, per_portion, scale,
};
use serde::Deserialize;

use crate::auth::Layout;
use crate::error::AppError;
use crate::recipe_form::{format_grams, format_kcal};
use crate::recipes::{
    ListNutrition, MAX_REQUESTED_SERVINGS, ShowQuery, parse_id, parse_url_id, requested_servings,
};
use crate::routes::AppState;

/// Today in `Europe/Stockholm` (ADR 0004), never in the system zone.
pub(crate) fn today() -> Date {
    let zone =
        TimeZone::get("Europe/Stockholm").expect("the bundled time-zone data has Europe/Stockholm");
    Timestamp::now().to_zoned_datetime(zone).date()
}

/// Why a "Cooked on" date was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CookedOnError {
    Empty,
    /// Not a date written `YYYY-MM-DD`.
    Malformed,
    /// After today: planned cooks belong to the weekly plan.
    Future,
}

impl CookedOnError {
    fn message(self) -> &'static str {
        match self {
            Self::Empty => "Enter the day you cooked it.",
            Self::Malformed => "Enter a date such as 2026-12-24.",
            Self::Future => "The date can't be in the future.",
        }
    }
}

/// Parses the "Cooked on" field: a date written `YYYY-MM-DD`, after
/// trimming, and not after `today`.
pub(crate) fn parse_cooked_on(input: &str, today: Date) -> Result<Date, CookedOnError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(CookedOnError::Empty);
    }
    // jiff also reads forms such as `20261224` or a date with a time, so the
    // shape is checked first.
    let shaped = input.len() == 10
        && input.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        return Err(CookedOnError::Malformed);
    }
    let date: Date = input.parse().map_err(|_| CookedOnError::Malformed)?;
    if date > today {
        return Err(CookedOnError::Future);
    }
    Ok(date)
}

/// Why a "Made" or "Portions" value was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CountError {
    Empty,
    /// Not a whole number from 1 to [`MAX_REQUESTED_SERVINGS`].
    Invalid,
}

/// Parses "Made" or "Portions" with the same rule as the recipe page's
/// `?servings=`, see [`requested_servings`].
fn parse_count(input: &str) -> Result<Servings, CountError> {
    if input.trim().is_empty() {
        return Err(CountError::Empty);
    }
    requested_servings(Some(input)).ok_or(CountError::Invalid)
}

const COUNT_INVALID: &str = "Enter a whole number from 1 to 999.";

fn made_message(error: CountError) -> &'static str {
    match error {
        CountError::Empty => "Enter how many servings you made.",
        CountError::Invalid => COUNT_INVALID,
    }
}

fn portions_message(error: CountError) -> &'static str {
    match error {
        CountError::Empty => "Enter how many portions you split it into.",
        CountError::Invalid => COUNT_INVALID,
    }
}

/// The preview under "Made" and "Portions": kcal and protein per portion,
/// and for the whole batch.
pub(crate) struct CookPreview {
    /// `None` when Made or Portions isn't valid: the preview is empty.
    figures: Option<CookFigures>,
}

struct CookFigures {
    /// `None` when no ingredient is matched to a food: "–" is shown.
    per_portion: Option<ListNutrition>,
    total_kcal: String,
    total_protein: String,
}

impl CookFigures {
    fn new(batch: &RecipeNutrition, ingredients: usize) -> Self {
        Self {
            per_portion: ListNutrition::new(batch, ingredients),
            total_kcal: format_kcal(batch.total.kcal),
            total_protein: format_grams(batch.total.protein_g),
        }
    }
}

impl CookPreview {
    /// The preview for `made` servings of the recipe split into `portions`,
    /// as [`recipe_db::cook_recipe`] would store it.
    fn new(recipe: &Recipe, made: &str, portions: &str) -> Self {
        let figures = match (parse_count(made), parse_count(portions)) {
            (Ok(made), Ok(portions)) => {
                let totals = nutrition(&scale(recipe, made));
                let batch = per_portion(totals.total, totals.unmatched, portions);
                Some(CookFigures::new(&batch, recipe.ingredients.len()))
            }
            _ => None,
        };
        Self { figures }
    }
}

#[derive(Template)]
#[template(path = "recipes/cook_preview.html")]
struct PreviewFragment {
    preview: CookPreview,
}

/// The messages next to the cook form's fields.
#[derive(Debug, Default, PartialEq, Eq)]
struct CookErrors {
    made: Option<&'static str>,
    portions: Option<&'static str>,
    cooked_on: Option<&'static str>,
}

/// The posted cook form. A missing field is empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct CookForm {
    made: String,
    portions: String,
    cooked_on: String,
}

impl CookForm {
    /// The validated fields, or a message for each invalid one.
    fn validate(&self, today: Date) -> Result<(Servings, Servings, Date), CookErrors> {
        match (
            parse_count(&self.made),
            parse_count(&self.portions),
            parse_cooked_on(&self.cooked_on, today),
        ) {
            (Ok(made), Ok(portions), Ok(cooked_on)) => Ok((made, portions, cooked_on)),
            (made, portions, cooked_on) => Err(CookErrors {
                made: made.err().map(made_message),
                portions: portions.err().map(portions_message),
                cooked_on: cooked_on.err().map(CookedOnError::message),
            }),
        }
    }
}

#[derive(Template)]
#[template(path = "recipes/cook.html")]
struct CookPage {
    id: i64,
    name: String,
    /// `?servings=N` when the form was opened with a valid one, else empty.
    /// Kept in the form's action and on Cancel.
    query: String,
    form: CookForm,
    /// Today, the latest date allowed.
    today: String,
    errors: CookErrors,
    invalid: bool,
    preview: CookPreview,
    layout: Layout,
}

impl CookPage {
    fn new(
        recipe: &Recipe,
        requested: Option<Servings>,
        form: CookForm,
        errors: CookErrors,
        today: Date,
        layout: Layout,
    ) -> Self {
        Self {
            id: recipe.id.get(),
            name: recipe.name.as_str().to_owned(),
            query: servings_query(requested),
            preview: CookPreview::new(recipe, &form.made, &form.portions),
            form,
            today: today.to_string(),
            invalid: errors != CookErrors::default(),
            errors,
            layout,
        }
    }
}

/// The servings in a valid `?servings=`, see [`requested_servings`].
fn requested(query: Result<Query<ShowQuery>, QueryRejection>) -> Option<Servings> {
    query
        .ok()
        .and_then(|Query(query)| requested_servings(query.servings.as_deref()))
}

/// `?servings=N` for `requested`, or empty without one.
fn servings_query(requested: Option<Servings>) -> String {
    requested.map_or_default(|servings| format!("?servings={}", servings.get()))
}

async fn recipe(state: &AppState, id: &str) -> Result<Recipe, AppError> {
    let id: RecipeId = parse_id(id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(stored.recipe)
}

/// `GET /recipes/{id}/cook[?servings=N]`: the cook form. Made is the valid
/// `servings`, or the recipe's servings, at most
/// [`MAX_REQUESTED_SERVINGS`]; Portions is the same number, and the date
/// is today. Archived recipes can be cooked too.
pub async fn form(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<ShowQuery>, QueryRejection>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let recipe = recipe(&state, &id).await?;
    let requested = requested(query);
    let made = requested
        .map_or_else(
            || recipe.servings.get().min(MAX_REQUESTED_SERVINGS),
            Servings::get,
        )
        .to_string();
    let today = today();
    let form = CookForm {
        portions: made.clone(),
        made,
        cooked_on: today.to_string(),
    };
    let page = CookPage::new(
        &recipe,
        requested,
        form,
        CookErrors::default(),
        today,
        layout,
    );
    Ok(Html(page.render()?))
}

/// `POST /recipes/{id}/cook[?servings=N]`: records the batch and redirects
/// to the recipe's Cooked section, keeping a valid `servings` like Cancel,
/// or shows the form again with 422 and everything typed. A missing recipe
/// is a 404, even for an invalid form.
pub async fn cook(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<ShowQuery>, QueryRejection>,
    layout: Layout,
    form: Result<Form<CookForm>, FormRejection>,
) -> Result<Response, AppError> {
    let recipe = recipe(&state, &id).await?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let requested = requested(query);
    let today = today();
    match form.validate(today) {
        Ok((made, portions, cooked_on)) => {
            recipe_db::cook_recipe(&state.db, recipe.id, made, portions, cooked_on).await?;
            let query = servings_query(requested);
            Ok(
                Redirect::to(&format!("/recipes/{}{query}#cooked", recipe.id.get()))
                    .into_response(),
            )
        }
        Err(errors) => {
            let page = CookPage::new(&recipe, requested, form, errors, today, layout);
            Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
        }
    }
}

/// The query of the preview. Kept as text, so that an invalid value gives
/// an empty preview instead of an error.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PreviewQuery {
    made: String,
    portions: String,
}

/// `GET /recipes/{id}/cook/preview?made=N&portions=M`: the preview for
/// these values, see [`CookPreview`]. Invalid values give the preview
/// without numbers.
pub async fn preview(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<PreviewQuery>, QueryRejection>,
) -> Result<Html<String>, AppError> {
    let recipe = recipe(&state, &id).await?;
    let Query(query) = query.unwrap_or_default();
    let fragment = PreviewFragment {
        preview: CookPreview::new(&recipe, &query.made, &query.portions),
    };
    Ok(Html(fragment.render()?))
}

/// A row of the recipe page's Cooked section.
#[derive(Debug, PartialEq)]
pub(crate) struct CookedRow {
    pub(crate) id: i64,
    /// The day it was cooked, `YYYY-MM-DD`.
    pub(crate) cooked_on: String,
    pub(crate) made: u32,
    pub(crate) portions: u32,
    /// Per portion. `None` when no ingredient was matched to a food: "–" is
    /// shown.
    pub(crate) per_portion: Option<ListNutrition>,
}

impl From<&Batch> for CookedRow {
    fn from(batch: &Batch) -> Self {
        Self {
            id: batch.id.get(),
            cooked_on: batch.cooked_on.to_string(),
            made: batch.made_servings.get(),
            portions: batch.portions.get(),
            per_portion: ListNutrition::new(&batch.nutrition, batch.ingredients),
        }
    }
}

/// `POST /batches/{id}/delete`: deletes the batch and redirects to its
/// recipe's Cooked section. An unknown batch is a 404.
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Redirect, AppError> {
    let id = BatchId::new(parse_url_id(&id)?);
    let recipe_id = recipe_db::delete_batch(&state.db, id).await?;
    Ok(Redirect::to(&format!(
        "/recipes/{}#cooked",
        recipe_id.get()
    )))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use recipe_domain::recipe::NutrientTotals;

    use super::*;

    const TODAY: Date = date(2026, 12, 23);

    #[test]
    fn cooked_on_accepts_today_and_past_dates() {
        for (input, expected) in [
            ("2026-12-23", TODAY),
            (" 2026-12-23 ", TODAY),
            ("2026-12-22", date(2026, 12, 22)),
            ("2024-02-29", date(2024, 2, 29)),
        ] {
            assert_eq!(parse_cooked_on(input, TODAY), Ok(expected), "{input:?}");
        }
    }

    #[test]
    fn cooked_on_refuses_future_dates() {
        for input in ["2026-12-24", "2027-01-01"] {
            assert_eq!(
                parse_cooked_on(input, TODAY),
                Err(CookedOnError::Future),
                "{input:?}"
            );
        }
    }

    #[test]
    fn cooked_on_refuses_an_empty_value() {
        for input in ["", "  "] {
            assert_eq!(
                parse_cooked_on(input, TODAY),
                Err(CookedOnError::Empty),
                "{input:?}"
            );
        }
    }

    #[test]
    fn cooked_on_refuses_anything_but_yyyy_mm_dd() {
        for input in [
            "23/12/2026",
            "20261223",
            "2026-12-23T12:00",
            "2026-1-5",
            "2026-02-30",
            "2026-13-01",
            "+2026-12-2",
            "yesterday",
        ] {
            assert_eq!(
                parse_cooked_on(input, TODAY),
                Err(CookedOnError::Malformed),
                "{input:?}"
            );
        }
    }

    #[test]
    fn today_is_a_date_in_stockholm() {
        let zone = TimeZone::get("Europe/Stockholm").unwrap();
        let before = Timestamp::now().to_zoned_datetime(zone.clone()).date();
        let today = today();
        let after = Timestamp::now().to_zoned_datetime(zone).date();
        assert!(before <= today && today <= after, "{today}");
    }

    #[test]
    fn counts_are_whole_numbers_from_1_to_999() {
        for (input, expected) in [("1", 1), (" 4 ", 4), ("999", 999)] {
            assert_eq!(
                parse_count(input).map(Servings::get),
                Ok(expected),
                "{input:?}"
            );
        }
        for input in ["", " "] {
            assert_eq!(parse_count(input), Err(CountError::Empty), "{input:?}");
        }
        for input in ["0", "1000", "1.5", "-1", "+4", "abc"] {
            assert_eq!(parse_count(input), Err(CountError::Invalid), "{input:?}");
        }
    }

    fn totals(kcal: f64, protein_g: f64) -> NutrientTotals {
        NutrientTotals {
            kcal,
            protein_g,
            carbs_g: 40.0,
            fat_g: 20.0,
        }
    }

    fn figures(unmatched: usize, ingredients: usize) -> CookFigures {
        let batch = per_portion(totals(1200.0, 90.0), unmatched, Servings::new(3).unwrap());
        CookFigures::new(&batch, ingredients)
    }

    #[test]
    fn cook_figures_are_exact_with_all_ingredients_matched() {
        let figures = figures(0, 2);
        assert_eq!(
            figures.per_portion,
            Some(ListNutrition {
                kcal: "400".to_owned(),
                protein: "30.0".to_owned(),
                approximate: false,
                unmatched: 0,
                ingredients: 2,
            })
        );
        assert_eq!(figures.total_kcal, "1200");
        assert_eq!(figures.total_protein, "90.0");
    }

    #[test]
    fn cook_figures_are_approximate_with_unmatched_ingredients() {
        let per_portion = figures(1, 2).per_portion.unwrap();
        assert!(per_portion.approximate);
        assert_eq!(per_portion.unmatched, 1);
    }

    #[test]
    fn cook_figures_have_no_per_portion_values_without_a_matched_ingredient() {
        assert_eq!(figures(2, 2).per_portion, None);
        assert_eq!(figures(0, 0).per_portion, None);
    }
}
