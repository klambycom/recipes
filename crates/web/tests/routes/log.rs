//! The daily log's day page: slots, totals and entries, the heading, the
//! previous and next days, the date picker, dates in URLs, the Log tab, and
//! entries per user.

mod adding;
mod editing;
mod estimating;

use axum::http::{StatusCode, header};
use jiff::civil::Date;
use recipe_db::{NewFoodEntry, SqlitePool};
use recipe_domain::food::FoodId;
use recipe_domain::log::{QuickEstimate, Slot};
use recipe_domain::recipe::{Grams, NutrientTotals};

use crate::support::{
    TestResponse, app, assert_contains, assert_current_section, assert_in_order, assert_lacks,
    database, forward_app, get, header, insert_food, request_as, send, today,
};

/// Stores a food entry for `username`, with the values given for the whole
/// entry, as the add page will.
async fn log_food(
    db: &SqlitePool,
    username: &str,
    eaten_on: Date,
    slot: Slot,
    food: (FoodId, &str),
    amount: (f64, &str, f64),
    kcal_protein: (f64, f64),
) {
    let (food_id, name) = food;
    let (amount, unit, grams) = amount;
    let (kcal, protein_g) = kcal_protein;
    let entry = NewFoodEntry {
        food_id,
        name: name.to_owned(),
        amount,
        unit: unit.to_owned(),
        grams: Grams::new(grams).unwrap(),
        values: NutrientTotals {
            kcal,
            protein_g,
            carbs_g: 1.0,
            fat_g: 1.0,
        },
    };
    recipe_db::create_food_entry(db, username, eaten_on, slot, &entry)
        .await
        .unwrap();
}

/// Stores a quick estimate for `username`.
async fn log_estimate(
    db: &SqlitePool,
    username: &str,
    eaten_on: Date,
    slot: Slot,
    label: &str,
    kcal: f64,
    protein_g: f64,
) {
    let estimate = QuickEstimate::new(label, kcal, protein_g).unwrap();
    recipe_db::create_estimate(db, username, eaten_on, slot, &estimate)
        .await
        .unwrap();
}

const NOTHING_LOGGED: &str = r#"<p class="log-empty">Nothing logged</p>"#;

fn day_totals(kcal: &str, protein: &str) -> String {
    format!(
        r#"<p class="log-day-totals"><strong>{kcal} kcal</strong> · <strong>{protein} g</strong> protein</p>"#
    )
}

/// The start of a slot's card, up to its totals.
fn slot_head(slot: &str, label: &str, kcal: &str, protein: &str) -> String {
    format!(
        "<article class=\"log-slot\" id=\"{slot}\">\n  <header>\n    <h2>{label}</h2>\n    <p class=\"log-slot-totals\">{kcal} kcal · {protein} g protein</p>"
    )
}

/// An entry's row on the day page, up to its Edit and Delete.
pub(crate) fn entry_row(text: &str, kcal: &str, protein: &str) -> String {
    format!(
        r#"<li><span class="name">{text}</span><span class="num">{kcal} kcal</span><span class="num">{protein} g protein</span><span class="log-entry-actions">"#
    )
}

fn add_link(date: Date, slot: &str, label: &str) -> String {
    format!(
        r#"<a href="/log/{date}/add?slot={slot}" class="log-add">Add<span class="visually-hidden"> to {label}</span></a>"#
    )
}

fn previous_link(date: Date) -> String {
    format!(r#"<a href="/log/{date}" rel="prev">Previous day</a>"#)
}

fn next_link(date: Date) -> String {
    format!(r#"<a href="/log/{date}" rel="next">Next day</a>"#)
}

fn heading(text: &str, date: Date) -> String {
    format!("<h1>{text}</h1>\n  <p><time datetime=\"{date}\">{date}</time></p>")
}

fn yesterday() -> Date {
    today().yesterday().unwrap()
}

fn tomorrow() -> Date {
    today().tomorrow().unwrap()
}

/// A Monday, long past.
pub(crate) const MONDAY: Date = jiff::civil::date(2025, 3, 3);

#[tokio::test]
async fn empty_day_shows_four_slots_with_nothing_logged_and_zero_totals() {
    let db = database().await;
    let today = today();

    for uri in ["/log".to_owned(), format!("/log/{today}")] {
        let response = get(app(&db), &uri).await;

        assert_current_section(&response, "/log");
        assert_contains(&response, "<title>Log – Recipe app</title>");
        assert_in_order(
            &response,
            &[
                &heading("Today", today),
                &day_totals("0", "0.0"),
                &slot_head("breakfast", "Breakfast", "0", "0.0"),
                NOTHING_LOGGED,
                &add_link(today, "breakfast", "Breakfast"),
                &slot_head("lunch", "Lunch", "0", "0.0"),
                NOTHING_LOGGED,
                &add_link(today, "lunch", "Lunch"),
                &slot_head("dinner", "Dinner", "0", "0.0"),
                NOTHING_LOGGED,
                &add_link(today, "dinner", "Dinner"),
                &slot_head("snack", "Snacks", "0", "0.0"),
                NOTHING_LOGGED,
                &add_link(today, "snack", "Snacks"),
            ],
        );
        assert_eq!(response.body.matches(NOTHING_LOGGED).count(), 4);
        assert_lacks(&response, r#"<ul class="log-entries">"#);
    }
}

#[tokio::test]
async fn day_with_entries_shows_totals_per_slot_and_day_and_rows_in_order() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", [341.0, 10.3, 68.6, 1.8]).await;
    let rice = insert_food(&db, "Ris", [130.0, 2.7, 28.0, 0.3]).await;
    let local = "local";
    log_food(
        &db,
        local,
        MONDAY,
        Slot::Dinner,
        (rice, "Ris"),
        (150.0, "g", 150.0),
        (195.0, 4.2),
    )
    .await;
    log_estimate(&db, local, MONDAY, Slot::Breakfast, "Gröt", 250.0, 8.0).await;
    log_food(
        &db,
        local,
        MONDAY,
        Slot::Dinner,
        (flour, "Vetemjöl"),
        (2.0, "dl", 120.0),
        (409.2, 12.36),
    )
    .await;
    log_estimate(
        &db,
        local,
        MONDAY,
        Slot::Dinner,
        "Café sandwich",
        450.0,
        20.0,
    )
    .await;
    // Another day's entry isn't counted.
    log_estimate(&db, local, yesterday(), Slot::Lunch, "Soppa", 300.0, 9.0).await;

    let response = get(app(&db), &format!("/log/{MONDAY}")).await;

    assert_current_section(&response, "/log");
    assert_in_order(
        &response,
        &[
            &heading("Monday 2025-03-03", MONDAY),
            &day_totals("1304", "44.6"),
            &slot_head("breakfast", "Breakfast", "250", "8.0"),
            &entry_row("Gröt", "250", "8.0"),
            &add_link(MONDAY, "breakfast", "Breakfast"),
            &slot_head("lunch", "Lunch", "0", "0.0"),
            NOTHING_LOGGED,
            &slot_head("dinner", "Dinner", "1054", "36.6"),
            &entry_row("Ris · 150 g (150 g)", "195", "4.2"),
            &entry_row("Vetemjöl · 2 dl (120 g)", "409", "12.4"),
            &entry_row("Café sandwich", "450", "20.0"),
            &add_link(MONDAY, "dinner", "Dinner"),
            &slot_head("snack", "Snacks", "0", "0.0"),
            NOTHING_LOGGED,
        ],
    );
    assert_eq!(response.body.matches(NOTHING_LOGGED).count(), 2);
    assert_lacks(&response, "Soppa");
}

#[tokio::test]
async fn today_links_to_yesterday_and_has_no_next_day() {
    let db = database().await;

    let response = get(app(&db), "/log").await;

    assert_contains(&response, &previous_link(yesterday()));
    assert_lacks(&response, r#"rel="next""#);
}

#[tokio::test]
async fn yesterday_is_named_and_links_to_both_days() {
    let db = database().await;
    let yesterday = yesterday();

    let response = get(app(&db), &format!("/log/{yesterday}")).await;

    assert_current_section(&response, "/log");
    assert_in_order(
        &response,
        &[
            &heading("Yesterday", yesterday),
            &previous_link(yesterday.yesterday().unwrap()),
            &next_link(today()),
        ],
    );
}

#[tokio::test]
async fn older_day_is_named_by_weekday_and_date() {
    let db = database().await;

    let response = get(app(&db), &format!("/log/{MONDAY}")).await;

    assert_in_order(
        &response,
        &[
            &heading("Monday 2025-03-03", MONDAY),
            &previous_link(jiff::civil::date(2025, 3, 2)),
            &next_link(jiff::civil::date(2025, 3, 4)),
        ],
    );
}

#[tokio::test]
async fn date_picker_goes_to_the_shown_date_up_to_today() {
    let db = database().await;

    let response = get(app(&db), &format!("/log/{MONDAY}")).await;

    assert_in_order(
        &response,
        &[
            r#"<form method="get" action="/log" class="log-date-picker">"#,
            &format!(
                r#"<input id="date" name="date" type="date" max="{}" value="{MONDAY}" required>"#,
                today()
            ),
            r#"<button type="submit" class="secondary">Go</button>"#,
        ],
    );
}

pub(crate) fn assert_redirects_to(response: &TestResponse, location: &str) {
    assert_eq!(response.status, StatusCode::SEE_OTHER, "{}", response.body);
    assert_eq!(header(response, &header::LOCATION), location);
}

#[tokio::test]
async fn date_picker_redirects_to_the_parsed_date() {
    let db = database().await;
    let today = today();

    for (uri, location) in [
        (
            "/log?date=2025-03-03".to_owned(),
            "/log/2025-03-03".to_owned(),
        ),
        (
            "/log?date=%202025-03-03%20".to_owned(),
            "/log/2025-03-03".to_owned(),
        ),
        (format!("/log?date={today}"), format!("/log/{today}")),
    ] {
        let response = get(app(&db), &uri).await;

        assert_redirects_to(&response, &location);
    }
}

#[tokio::test]
async fn date_picker_refuses_empty_invalid_and_future_dates() {
    let db = database().await;

    for uri in [
        "/log?date=".to_owned(),
        "/log?date=%20".to_owned(),
        "/log?date=2026-02-30".to_owned(),
        "/log?date=20250303".to_owned(),
        "/log?date=%C3%B6".to_owned(),
        "/log?date=%0A".to_owned(),
        "/log?date=..%2Ffoods".to_owned(),
        format!("/log?date={}", tomorrow()),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert!(response.headers.get(header::LOCATION).is_none(), "{uri}");
    }
}

#[tokio::test]
async fn day_page_refuses_future_invalid_and_non_canonical_dates() {
    let db = database().await;

    for uri in [
        "/log/%202025-03-03".to_owned(),
        "/log/2025-03-03%20".to_owned(),
        "/log/20250303".to_owned(),
        "/log/2026-02-30".to_owned(),
        "/log/2026-13-01".to_owned(),
        "/log/today".to_owned(),
        format!("/log/{}", tomorrow()),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn nav_links_to_the_log_first() {
    let db = database().await;

    let response = get(app(&db), "/").await;

    assert_in_order(
        &response,
        &[
            r#"<ul class="nav-links">"#,
            r#"<li><a href="/log"><svg class="nav-icon""#,
            "<span>Log</span></a>",
            r#"<a aria-disabled="true" title="Coming soon">"#,
            "<span>Plan</span></a>",
        ],
    );
}

#[tokio::test]
async fn each_user_sees_only_their_own_entries() {
    let db = database().await;
    let alice = [("Remote-User", "alice")];
    let bob = [("Remote-User", "bob")];
    log_estimate(
        &db,
        "alice",
        MONDAY,
        Slot::Lunch,
        "Alice's lunch",
        600.0,
        30.0,
    )
    .await;
    log_estimate(&db, "bob", MONDAY, Slot::Lunch, "Bob's lunch", 500.0, 25.0).await;
    let uri = format!("/log/{MONDAY}");

    let response = send(forward_app(&db, None), request_as(&uri, &alice)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "Alice&#39;s lunch");
    assert_contains(&response, &day_totals("600", "30.0"));
    assert_lacks(&response, "Bob&#39;s lunch");

    let response = send(forward_app(&db, None), request_as(&uri, &bob)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "Bob&#39;s lunch");
    assert_lacks(&response, "Alice&#39;s lunch");

    let response = send(
        forward_app(&db, None),
        request_as(&uri, &[("Remote-User", "carol")]),
    )
    .await;

    assert_eq!(response.body.matches(NOTHING_LOGGED).count(), 4);
    assert_contains(&response, &day_totals("0", "0.0"));
}
