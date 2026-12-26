//! The weight page: logging the signed-in user's weight and waist
//! measurement for a day, their history with the change since the previous
//! value, and editing and deleting an entry.

use askama::Template;
use axum::extract::rejection::FormRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Extension, Form};
use jiff::civil::Date;
use recipe_db::StoredMeasurement;
use recipe_domain::measurement::{Measurement, MeasurementId, ValueError, WAIST_CM, WEIGHT_KG};
use serde::Deserialize;

use crate::auth::{CurrentUser, Layout};
use crate::dates::{PastDateError, parse_past_date, today};
use crate::error::AppError;
use crate::numbers::{format_one_decimal, parse_decimal};
use crate::recipes::parse_url_id;
use crate::routes::AppState;

/// Parses a weight or waist field with [`parse_decimal`], so `,` or `.` is
/// the decimal point and surrounding spaces are allowed. Gives `None` when
/// the field is empty or only spaces, and an error for text that isn't a
/// number. `inf` and `NaN` parse, and [`Measurement::new`] rejects them as
/// not finite.
fn parse_measure(text: &str) -> Result<Option<f64>, ()> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    parse_decimal(text).map(Some).ok_or(())
}

/// The change of each value since the previous, older, entry that has it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Changes {
    /// `None` without a weight on the entry or on an older one.
    weight_kg: Option<f64>,
    /// `None` without a waist on the entry or on an older one.
    waist_cm: Option<f64>,
}

/// The changes for each of `entries`, which are newest first, as
/// [`recipe_db::list_measurements`] lists them.
fn changes(entries: &[StoredMeasurement]) -> Vec<Changes> {
    let mut changes = vec![Changes::default(); entries.len()];
    let mut weight_kg = None;
    let mut waist_cm = None;
    for (entry, change) in entries.iter().zip(&mut changes).rev() {
        if let Some(value) = entry.measurement.weight_kg() {
            change.weight_kg = weight_kg.map(|previous| value - previous);
            weight_kg = Some(value);
        }
        if let Some(value) = entry.measurement.waist_cm() {
            change.waist_cm = waist_cm.map(|previous| value - previous);
            waist_cm = Some(value);
        }
    }
    changes
}

/// A weight with one decimal, such as "82.0 kg".
fn format_kg(kg: f64) -> String {
    format!("{} kg", format_one_decimal(kg))
}

/// A waist measurement with one decimal, such as "91.5 cm".
fn format_cm(cm: f64) -> String {
    format!("{} cm", format_one_decimal(cm))
}

/// A change with one decimal and its sign: "+0.3", "−0.4" with a real
/// minus sign, or "±0.0". The difference is rounded before the sign is
/// picked, so a difference that rounds to 0 is never "−0.0".
fn format_change(change: f64) -> String {
    let rounded = (change * 10.0).round() / 10.0;
    if rounded > 0.0 {
        format!("+{}", format_one_decimal(rounded))
    } else if rounded < 0.0 {
        format!("\u{2212}{}", format_one_decimal(-rounded))
    } else {
        "±0.0".to_owned()
    }
}

/// A row of the history.
#[derive(Debug, PartialEq)]
struct HistoryRow {
    id: i64,
    /// `YYYY-MM-DD`.
    measured_on: String,
    /// `None` when the entry has no weight: "–" is shown.
    weight: Option<HistoryValue>,
    /// `None` when the entry has no waist: "–" is shown.
    waist: Option<HistoryValue>,
}

#[derive(Debug, PartialEq)]
struct HistoryValue {
    text: String,
    /// `None` without an older value.
    change: Option<String>,
}

impl HistoryValue {
    fn new(value: Option<f64>, change: Option<f64>, format: fn(f64) -> String) -> Option<Self> {
        value.map(|value| Self {
            text: format(value),
            change: change.map(format_change),
        })
    }
}

fn history(entries: &[StoredMeasurement]) -> Vec<HistoryRow> {
    entries
        .iter()
        .zip(changes(entries))
        .map(|(entry, change)| HistoryRow {
            id: entry.id.get(),
            measured_on: entry.measured_on.to_string(),
            weight: HistoryValue::new(entry.measurement.weight_kg(), change.weight_kg, format_kg),
            waist: HistoryValue::new(entry.measurement.waist_cm(), change.waist_cm, format_cm),
        })
        .collect()
}

const MISSING: &str = "Enter a weight or a waist measurement.";

const fn measured_on_message(error: PastDateError) -> &'static str {
    match error {
        PastDateError::Empty => "Enter the day you measured.",
        PastDateError::Malformed => "Enter a date such as 2026-12-24.",
        PastDateError::Future => "The date can't be in the future.",
    }
}

fn weight_message(error: ValueError) -> String {
    match error {
        ValueError::NotFinite => "Enter a number, such as 82.5.".to_owned(),
        ValueError::BelowMin | ValueError::AboveMax => format!(
            "Enter a weight from {} to {} kg.",
            WEIGHT_KG.start(),
            WEIGHT_KG.end()
        ),
    }
}

fn waist_message(error: ValueError) -> String {
    match error {
        ValueError::NotFinite => "Enter a number, such as 91.5.".to_owned(),
        ValueError::BelowMin | ValueError::AboveMax => format!(
            "Enter a waist measurement from {} to {} cm.",
            WAIST_CM.start(),
            WAIST_CM.end()
        ),
    }
}

/// The messages next to the fields of the log and edit forms.
#[derive(Debug, Default, PartialEq, Eq)]
struct WeightErrors {
    measured_on: Option<&'static str>,
    /// The entry the user already has on the date.
    duplicate: Option<Duplicate>,
    weight: Option<String>,
    waist: Option<String>,
    /// Under both values, when neither is given.
    missing: Option<&'static str>,
}

#[derive(Debug, PartialEq, Eq)]
struct Duplicate {
    id: i64,
    /// `YYYY-MM-DD`.
    date: String,
}

impl WeightErrors {
    fn duplicate(existing: MeasurementId, date: Date) -> Self {
        Self {
            duplicate: Some(Duplicate {
                id: existing.get(),
                date: date.to_string(),
            }),
            ..Self::default()
        }
    }
}

/// The posted log or edit form. A missing field is empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WeightForm {
    measured_on: String,
    weight: String,
    waist: String,
}

impl WeightForm {
    /// The edit form for a stored entry: its date, and each value with one
    /// decimal, or empty without it.
    fn stored(entry: &StoredMeasurement) -> Self {
        let value = |value: Option<f64>| value.map_or_else(String::new, format_one_decimal);
        Self {
            measured_on: entry.measured_on.to_string(),
            weight: value(entry.measurement.weight_kg()),
            waist: value(entry.measurement.waist_cm()),
        }
    }

    /// The validated date and values, or a message for each invalid field.
    fn validate(&self, today: Date) -> Result<(Date, Measurement), WeightErrors> {
        // A value that isn't a number is passed as NaN, which the domain
        // rejects as not finite, so the other value is never saved alone.
        let value = |text: &str| parse_measure(text).unwrap_or(Some(f64::NAN));
        match (
            parse_past_date(&self.measured_on, today),
            Measurement::new(value(&self.weight), value(&self.waist)),
        ) {
            (Ok(measured_on), Ok(measurement)) => Ok((measured_on, measurement)),
            (measured_on, measurement) => {
                let values = measurement.err().unwrap_or_default();
                Err(WeightErrors {
                    measured_on: measured_on.err().map(measured_on_message),
                    duplicate: None,
                    weight: values.weight.map(weight_message),
                    waist: values.waist.map(waist_message),
                    missing: values.missing.then_some(MISSING),
                })
            }
        }
    }
}

#[derive(Template)]
#[template(path = "weight/index.html")]
struct WeightPage {
    form: WeightForm,
    /// Today, the latest date allowed.
    today: String,
    errors: WeightErrors,
    invalid: bool,
    rows: Vec<HistoryRow>,
    layout: Layout,
}

impl WeightPage {
    /// The page with the user's history.
    async fn new(
        state: &AppState,
        user: &CurrentUser,
        form: WeightForm,
        errors: WeightErrors,
        today: Date,
        layout: Layout,
    ) -> Result<Self, AppError> {
        let entries = recipe_db::list_measurements(&state.db, &user.username).await?;
        Ok(Self {
            form,
            today: today.to_string(),
            invalid: errors != WeightErrors::default(),
            errors,
            rows: history(&entries),
            layout,
        })
    }
}

/// `GET /weight`: the log form, with today as the date, and the user's
/// history, newest first.
pub async fn index(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let today = today();
    let form = WeightForm {
        measured_on: today.to_string(),
        ..WeightForm::default()
    };
    let page = WeightPage::new(&state, &user, form, WeightErrors::default(), today, layout).await?;
    Ok(Html(page.render()?))
}

/// `POST /weight`: logs the entry and redirects to `/weight`, or shows the
/// page again with 422, everything typed and a message per field. A date
/// the user already has an entry on gets a link to edit that entry.
pub async fn log(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    layout: Layout,
    form: Result<Form<WeightForm>, FormRejection>,
) -> Result<Response, AppError> {
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let today = today();
    let errors = match form.validate(today) {
        Ok((measured_on, measurement)) => {
            match recipe_db::create_measurement(
                &state.db,
                &user.username,
                measured_on,
                &measurement,
            )
            .await
            {
                Ok(_) => return Ok(Redirect::to("/weight").into_response()),
                Err(recipe_db::Error::DuplicateMeasurementDate { existing }) => {
                    WeightErrors::duplicate(existing, measured_on)
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err(errors) => errors,
    };
    let page = WeightPage::new(&state, &user, form, errors, today, layout).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
}

/// Parses the id in a weight URL, see [`parse_url_id`].
fn parse_id(id: &str) -> Result<MeasurementId, AppError> {
    parse_url_id(id).map(MeasurementId::new)
}

#[derive(Template)]
#[template(path = "weight/edit.html")]
struct EditPage {
    id: i64,
    form: WeightForm,
    /// Today, the latest date allowed.
    today: String,
    errors: WeightErrors,
    invalid: bool,
    layout: Layout,
}

impl EditPage {
    fn new(
        id: MeasurementId,
        form: WeightForm,
        errors: WeightErrors,
        today: Date,
        layout: Layout,
    ) -> Self {
        Self {
            id: id.get(),
            form,
            today: today.to_string(),
            invalid: errors != WeightErrors::default(),
            errors,
            layout,
        }
    }
}

/// `GET /weight/{id}/edit`: the edit form, with the entry's date and
/// values. An unknown id, or another user's, is a 404.
pub async fn edit(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let id = parse_id(&id)?;
    let entry = recipe_db::get_measurement(&state.db, &user.username, id).await?;
    let form = WeightForm::stored(&entry);
    let page = EditPage::new(id, form, WeightErrors::default(), today(), layout);
    Ok(Html(page.render()?))
}

/// `POST /weight/{id}`: saves the entry's date and values, removing an
/// emptied value, and redirects to `/weight`. Shows the form again with
/// 422 like [`log`], also for a date that another entry has. An unknown
/// id, or another user's, is a 404.
pub async fn update(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    layout: Layout,
    form: Result<Form<WeightForm>, FormRejection>,
) -> Result<Response, AppError> {
    let id = parse_id(&id)?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let today = today();
    let errors = match form.validate(today) {
        Ok((measured_on, measurement)) => {
            match recipe_db::update_measurement(
                &state.db,
                &user.username,
                id,
                measured_on,
                &measurement,
            )
            .await
            {
                Ok(()) => return Ok(Redirect::to("/weight").into_response()),
                Err(recipe_db::Error::DuplicateMeasurementDate { existing }) => {
                    WeightErrors::duplicate(existing, measured_on)
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err(errors) => {
            // Only the user's own entry gets the form back.
            recipe_db::get_measurement(&state.db, &user.username, id).await?;
            errors
        }
    };
    let page = EditPage::new(id, form, errors, today, layout);
    Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
}

/// `POST /weight/{id}/delete`: deletes the entry and redirects to
/// `/weight`. An unknown id, or another user's, is a 404.
pub async fn delete(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Redirect, AppError> {
    let id = parse_id(&id)?;
    recipe_db::delete_measurement(&state.db, &user.username, id).await?;
    Ok(Redirect::to("/weight"))
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use jiff::civil::date;

    use super::*;

    #[test]
    fn measure_is_empty_or_a_number_with_a_point_or_a_comma() {
        for (input, expected) in [
            ("", None),
            ("   ", None),
            ("82", Some(82.0)),
            ("82.5", Some(82.5)),
            ("82,5", Some(82.5)),
            (" 82,46 ", Some(82.46)),
            ("-3", Some(-3.0)),
        ] {
            assert_eq!(parse_measure(input), Ok(expected), "{input:?}");
        }
    }

    #[test]
    fn measure_refuses_text_that_isnt_a_number() {
        for input in ["abc", "82 kg", "82,5,1", "82.5.1", "1,2.3"] {
            assert_eq!(parse_measure(input), Err(()), "{input:?}");
        }
    }

    #[test]
    fn measure_leaves_infinity_and_nan_to_the_domain() {
        assert_eq!(parse_measure("inf"), Ok(Some(f64::INFINITY)));
        assert!(parse_measure("NaN").unwrap().unwrap().is_nan());
    }

    fn entry(day: i8, weight_kg: Option<f64>, waist_cm: Option<f64>) -> StoredMeasurement {
        StoredMeasurement {
            id: MeasurementId::new(day.into()),
            measured_on: date(2026, 12, day),
            measurement: Measurement::new(weight_kg, waist_cm).unwrap(),
            created_at: Timestamp::UNIX_EPOCH,
            updated_at: Timestamp::UNIX_EPOCH,
        }
    }

    fn rounded(change: Changes) -> (Option<String>, Option<String>) {
        (
            change.weight_kg.map(format_change),
            change.waist_cm.map(format_change),
        )
    }

    #[test]
    fn a_single_entry_has_no_changes() {
        assert_eq!(
            changes(&[entry(20, Some(82.0), Some(91.0))]),
            [Changes::default()]
        );
        assert_eq!(changes(&[]), Vec::new());
    }

    #[test]
    fn changes_compare_with_the_previous_entry_that_has_the_value() {
        let entries = [
            entry(24, Some(81.6), None),
            entry(23, None, Some(90.5)),
            entry(22, Some(82.0), None),
            entry(21, Some(82.3), Some(91.0)),
            entry(20, None, Some(91.0)),
        ];
        let changes: Vec<_> = changes(&entries).into_iter().map(rounded).collect();
        let text = |text: &str| Some(text.to_owned());
        assert_eq!(
            changes,
            [
                (text("−0.4"), None),
                (None, text("−0.5")),
                (text("−0.3"), None),
                (None, text("±0.0")),
                (None, None),
            ]
        );
    }

    #[test]
    fn values_have_one_decimal_and_their_unit() {
        assert_eq!(format_kg(82.0), "82.0 kg");
        assert_eq!(format_kg(82.46), "82.5 kg");
        assert_eq!(format_cm(91.5), "91.5 cm");
        assert_eq!(format_cm(100.0), "100.0 cm");
    }

    #[test]
    fn changes_have_a_sign_and_one_decimal() {
        assert_eq!(format_change(0.3), "+0.3");
        assert_eq!(format_change(12.0), "+12.0");
        assert_eq!(format_change(-0.4), "\u{2212}0.4");
        assert_eq!(format_change(-1.25), "\u{2212}1.3");
        assert_eq!(format_change(0.0), "±0.0");
        assert_eq!(format_change(-0.0), "±0.0");
    }

    #[test]
    fn a_change_that_rounds_to_zero_is_never_negative() {
        let inexact: f64 = (0.1 + 0.2) - 0.3;
        assert!(inexact.abs() > 0.0, "{inexact}");
        assert_eq!(format_change(inexact), "±0.0");
        assert_eq!(format_change(-inexact), "±0.0");
        assert_eq!(format_change(-0.04), "±0.0");
    }

    #[test]
    fn a_change_between_stored_values_is_exact_to_one_decimal() {
        let inexact: f64 = 82.3 - 82.2;
        assert!((inexact - 0.1).abs() > 0.0, "{inexact}");
        assert_eq!(format_change(inexact), "+0.1");
        assert_eq!(format_change(82.2 - 82.3), "\u{2212}0.1");
    }

    #[test]
    fn history_rows_show_values_and_changes() {
        let rows = history(&[
            entry(21, Some(81.6), None),
            entry(20, Some(82.0), Some(91.5)),
        ]);
        assert_eq!(
            rows,
            [
                HistoryRow {
                    id: 21,
                    measured_on: "2026-12-21".to_owned(),
                    weight: Some(HistoryValue {
                        text: "81.6 kg".to_owned(),
                        change: Some("\u{2212}0.4".to_owned()),
                    }),
                    waist: None,
                },
                HistoryRow {
                    id: 20,
                    measured_on: "2026-12-20".to_owned(),
                    weight: Some(HistoryValue {
                        text: "82.0 kg".to_owned(),
                        change: None,
                    }),
                    waist: Some(HistoryValue {
                        text: "91.5 cm".to_owned(),
                        change: None,
                    }),
                },
            ]
        );
    }

    const TODAY: Date = date(2026, 12, 24);

    fn form(measured_on: &str, weight: &str, waist: &str) -> WeightForm {
        WeightForm {
            measured_on: measured_on.to_owned(),
            weight: weight.to_owned(),
            waist: waist.to_owned(),
        }
    }

    #[test]
    fn form_with_either_value_is_valid() {
        let (measured_on, measurement) = form("2026-12-24", "82,46", "").validate(TODAY).unwrap();
        assert_eq!(measured_on, TODAY);
        assert_eq!(measurement, Measurement::new(Some(82.5), None).unwrap());
        let (_, measurement) = form("2026-12-20", "", " 91.5 ").validate(TODAY).unwrap();
        assert_eq!(measurement, Measurement::new(None, Some(91.5)).unwrap());
    }

    #[test]
    fn form_errors_name_each_invalid_field() {
        let errors = form("2026-12-25", "abc", "301")
            .validate(TODAY)
            .unwrap_err();
        assert_eq!(
            errors,
            WeightErrors {
                measured_on: Some("The date can't be in the future."),
                duplicate: None,
                weight: Some("Enter a number, such as 82.5.".to_owned()),
                waist: Some("Enter a waist measurement from 30 to 300 cm.".to_owned()),
                missing: None,
            }
        );
        let errors = form("", "19.9", "inf").validate(TODAY).unwrap_err();
        assert_eq!(errors.measured_on, Some("Enter the day you measured."));
        assert_eq!(
            errors.weight.as_deref(),
            Some("Enter a weight from 20 to 400 kg.")
        );
        assert_eq!(
            errors.waist.as_deref(),
            Some("Enter a number, such as 91.5.")
        );
    }

    #[test]
    fn form_without_values_asks_for_one() {
        let errors = form("2026-12-24", " ", "").validate(TODAY).unwrap_err();
        assert_eq!(
            errors,
            WeightErrors {
                missing: Some(MISSING),
                ..WeightErrors::default()
            }
        );
    }
}
