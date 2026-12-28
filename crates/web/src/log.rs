//! The daily log: the signed-in user's day page, with what they ate in each
//! meal slot and the day's kcal and protein.

use askama::Template;
use axum::Extension;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::response::{Html, IntoResponse, Redirect, Response};
use jiff::civil::Date;
use recipe_db::{EntryKind, LogEntry};
use recipe_domain::log::{Slot, Totals, day_totals};
use serde::Deserialize;

use crate::amounts::format_amount;
use crate::auth::{CurrentUser, Layout};
use crate::dates::{parse_past_date, today};
use crate::error::AppError;
use crate::numbers::{format_grams, format_kcal, format_weight};
use crate::routes::AppState;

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
