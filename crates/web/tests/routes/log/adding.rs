//! Adding a food to the log: the add page, its search, amount and preview
//! fragments, and saving.

use axum::http::StatusCode;
use jiff::civil::Date;
use recipe_db::{EntryKind, LogEntry, SqlitePool};
use recipe_domain::food::FoodId;
use recipe_domain::log::Slot;
use recipe_domain::recipe::Grams;
use recipe_domain::unit::{FoodUnitId, UnitName};

use super::{MONDAY, assert_redirects_to, entry_row};
use crate::foods::units::add_unit;
use crate::support::{
    TestResponse, app, assert_contains, assert_current_section, assert_fragment, assert_full_page,
    assert_in_order, assert_lacks, database, forward_app, get, htmx_request, insert_food,
    post_form, post_form_with, send, today,
};

pub(crate) const BUILT_IN: [(&str, &str); 3] = [("g", "g"), ("hg", "hg"), ("kg", "kg")];

pub(crate) const FLOUR: [f64; 4] = [341.0, 10.3, 68.6, 1.8];

fn add_uri(date: Date, slot: &str) -> String {
    format!("/log/{date}/add?slot={slot}")
}

fn foods_uri(date: Date, q: &str) -> String {
    let query = serde_urlencoded::to_string([("q", q)]).unwrap();
    format!("/log/{date}/add/foods?{query}")
}

fn amount_uri(date: Date, food_id: &str) -> String {
    format!("/log/{date}/add/amount?food_id={food_id}")
}

fn preview_uri(date: Date, food_id: &str, amount: &str, unit: &str) -> String {
    let query =
        serde_urlencoded::to_string([("food_id", food_id), ("amount", amount), ("unit", unit)])
            .unwrap();
    format!("/log/{date}/add/preview?{query}")
}

fn slot_option(value: &str, label: &str, selected: bool) -> String {
    let selected = if selected { " selected" } else { "" };
    format!(r#"<option value="{value}"{selected}>{label}</option>"#)
}

/// The slot list, with the slot `selected` selected.
pub(crate) fn slot_options(selected: &str) -> Vec<String> {
    [
        ("breakfast", "Breakfast"),
        ("lunch", "Lunch"),
        ("dinner", "Dinner"),
        ("snack", "Snacks"),
    ]
    .into_iter()
    .map(|(value, label)| slot_option(value, label, value == selected))
    .collect()
}

#[track_caller]
pub(crate) fn assert_slot_selected(response: &TestResponse, selected: &str) {
    let options = slot_options(selected);
    let mut needles = vec![r#"<select id="slot" name="slot""#];
    needles.extend(options.iter().map(String::as_str));
    assert_in_order(response, &needles);
}

/// A food's radio on the add page, which gets the amount fields for it.
fn food_radio(date: Date, food: FoodId, checked: bool) -> String {
    let checked = if checked { " checked" } else { "" };
    let food = food.get();
    format!(
        r#"<label><input type="radio" hx-get="/log/{date}/add/amount?food_id={food}" name="food_id" value="{food}"{checked}>"#
    )
}

/// The grams preview, with the figures (an empty string for none) and the
/// link to the units of `food`.
pub(crate) fn preview(figures: &str, food: Option<FoodId>) -> String {
    let link = food.map_or(String::new(), |food| {
        format!(
            r#" <a href="/foods/{}">Units for this food</a>"#,
            food.get()
        )
    });
    format!(r#"<p id="amount-preview-0" class="amount-preview">{figures}{link}</p>"#)
}

/// Checks the amount field and the unit list: exactly `units`, with
/// `selected` selected, and the link to the units of `food`. Unlike
/// [`crate::ingredients::saving::assert_amount_fields`], only the unit list's
/// options are counted, since the add page also has the slot list.
#[track_caller]
pub(crate) fn assert_amount(
    response: &TestResponse,
    amount: &str,
    units: &[(&str, &str)],
    selected: &str,
    food: Option<FoodId>,
) {
    assert_contains(
        response,
        &format!(
            r#"<input id="amount-0" name="amount" type="text" inputmode="decimal" autocomplete="off" value="{amount}""#
        ),
    );
    let start = response
        .body
        .find(r#"<select id="unit-0""#)
        .unwrap_or_else(|| panic!("no unit list in:\n{}", response.body));
    let list = &response.body[start..];
    let list = &list[..list.find("</select>").unwrap()];
    let options: Vec<String> = units
        .iter()
        .map(|(value, name)| {
            let attribute = if *value == selected { " selected" } else { "" };
            format!(r#"<option value="{value}"{attribute}>{name}</option>"#)
        })
        .collect();
    let found: Vec<&str> = list
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("<option"))
        .collect();
    assert_eq!(found, options, "{}", response.body);
    match food {
        Some(food) => assert_contains(
            response,
            &format!(r#"<a href="/foods/{}">Units for this food</a>"#, food.get()),
        ),
        None => assert_lacks(response, "Units for this food"),
    }
}

/// Checks that `username` has nothing logged on [`MONDAY`].
pub(crate) async fn assert_nothing_stored(db: &SqlitePool, username: &str) {
    let entries = stored(db, username, MONDAY).await;
    assert_eq!(entries.len(), 0, "{entries:?}");
}

pub(crate) async fn stored(db: &SqlitePool, username: &str, date: Date) -> Vec<LogEntry> {
    recipe_db::list_day(db, username, date).await.unwrap()
}

#[tokio::test]
async fn add_page_has_the_search_the_amount_and_the_slot_from_the_query() {
    let db = database().await;

    let response = get(app(&db), &add_uri(MONDAY, "lunch")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_current_section(&response, "/log");
    assert_contains(
        &response,
        "<title>Add to the log – Log – Recipe app</title>",
    );
    assert_in_order(
        &response,
        &[
            &format!(r#"<a href="/log/{MONDAY}" class="log-back">‹ Monday 2025-03-03</a>"#),
            "<h1>Add to the log</h1>",
            r#"<article class="log-add-food">"#,
            "<h2>Food</h2>",
            &format!(
                r##"<input id="food-search" type="search" name="q" value="" autocomplete="off" hx-get="/log/{MONDAY}/add/foods" hx-trigger="input changed delay:300ms, search" hx-target="#food-results-0" hx-swap="innerHTML swapEmpty:true">"##
            ),
            &format!(r#"<form method="post" action="/log/{MONDAY}/foods">"#),
            r#"<input type="hidden" id="food-q" name="q" value="">"#,
            r#"<div id="food-results-0" class="match-results log-food-results">"#,
            r#"<div id="food-amount-0">"#,
            &format!(r#"hx-get="/log/{MONDAY}/add/preview""#),
            "</form>",
        ],
    );
    assert_amount(&response, "100", &BUILT_IN, "g", None);
    assert_contains(&response, &preview("", None));
    assert_slot_selected(&response, "lunch");
    assert_lacks(&response, "<fieldset");
    assert_lacks(&response, "No foods found.");
    assert_lacks(&response, r#"role="alert""#);
}

#[tokio::test]
async fn add_page_selects_breakfast_for_a_missing_or_unknown_slot() {
    let db = database().await;

    for uri in [
        format!("/log/{MONDAY}/add"),
        add_uri(MONDAY, ""),
        add_uri(MONDAY, "brunch"),
        add_uri(MONDAY, "Lunch"),
        format!("/log/{MONDAY}/add?slot=lunch&slot=dinner"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_slot_selected(&response, "breakfast");
    }
}

#[tokio::test]
async fn add_page_of_today_goes_back_to_today() {
    let db = database().await;
    let today = today();

    let response = get(app(&db), &add_uri(today, "snack")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        &format!(r#"<a href="/log/{today}" class="log-back">‹ Today</a>"#),
    );
    assert_slot_selected(&response, "snack");
}

#[tokio::test]
async fn add_routes_refuse_future_invalid_and_non_canonical_dates() {
    let db = database().await;
    let food = insert_food(&db, "Vetemjöl", FLOUR).await;
    let food_id = food.get().to_string();

    for date in [
        "%202025-03-03".to_owned(),
        "20250303".to_owned(),
        "2026-02-30".to_owned(),
        today().tomorrow().unwrap().to_string(),
    ] {
        for uri in [
            format!("/log/{date}/add"),
            format!("/log/{date}/add/foods?q=mjöl"),
            format!("/log/{date}/add/amount?food_id={food_id}"),
            format!("/log/{date}/add/preview?food_id={food_id}&amount=1&unit=g"),
        ] {
            let response = get(app(&db), &uri).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        }
        let uri = format!("/log/{date}/foods");
        let response = post_form(
            app(&db),
            &uri,
            &[
                ("slot", "lunch"),
                ("food_id", &food_id),
                ("amount", "100"),
                ("unit", "g"),
            ],
        )
        .await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
    }
    assert_nothing_stored(&db, "local").await;
}

#[tokio::test]
async fn search_fragment_lists_the_foods_and_resets_the_amount_and_query() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let rye = insert_food(&db, "Rågmjöl", [330.0, 9.0, 60.0, 2.0]).await;
    insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let removed = insert_food(&db, "Gammalt mjöl", FLOUR).await;
    sqlx::query("UPDATE food SET removed_at = '2026-01-01T00:00:00Z' WHERE id = ?")
        .bind(removed.get())
        .execute(&db)
        .await
        .unwrap();

    let response = send(app(&db), htmx_request(&foods_uri(MONDAY, "mjöl"), None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_in_order(
        &response,
        &[
            r##"<fieldset hx-target:inherited="#food-amount-0">"##,
            "<span>2 foods · per 100 g</span>",
            "</fieldset>",
            r#"<div id="food-amount-0" hx-swap-oob="true">"#,
            &format!(r#"hx-get="/log/{MONDAY}/add/preview""#),
            r#"<input type="hidden" id="food-q" name="q" value="mjöl" hx-swap-oob="true">"#,
        ],
    );
    for (food, row) in [
        (
            rye,
            r#"<span class="name">Rågmjöl</span><span class="num">330</span><span class="num">9.0 g</span></label>"#,
        ),
        (
            flour,
            r#"<span class="name">Vetemjöl</span><span class="num">341</span><span class="num">10.3 g</span></label>"#,
        ),
    ] {
        assert_contains(
            &response,
            &format!("{}{row}", food_radio(MONDAY, food, false)),
        );
    }
    assert_amount(&response, "100", &BUILT_IN, "g", None);
    assert_lacks(&response, "Nötfärs");
    assert_lacks(&response, "Gammalt mjöl");
    assert_lacks(&response, "<form");
}

#[tokio::test]
async fn search_fragment_without_matches_says_so_only_after_a_search() {
    let db = database().await;
    insert_food(&db, "Vetemjöl", FLOUR).await;

    let response = send(app(&db), htmx_request(&foods_uri(MONDAY, "ost"), None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "No foods found.");
    assert_lacks(&response, "<fieldset");

    let response = send(app(&db), htmx_request(&foods_uri(MONDAY, " "), None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_lacks(&response, "No foods found.");
    assert_lacks(&response, "<fieldset");
}

#[tokio::test]
async fn search_fragment_lists_at_most_20_foods() {
    let db = database().await;
    for number in 0..25 {
        insert_food(&db, &format!("Ost {number:02}"), [350.0, 25.0, 0.0, 28.0]).await;
    }

    let response = send(app(&db), htmx_request(&foods_uri(MONDAY, "ost"), None)).await;

    assert_contains(&response, "<span>20 foods · per 100 g</span>");
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 20);
}

#[tokio::test]
async fn amount_fragment_has_the_units_of_the_food_and_100_g() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let dl = add_unit(&db, flour, "dl", 60.0).await;
    let dl = format!("u{dl}");

    let uri = amount_uri(MONDAY, &flour.get().to_string());
    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    let units = [BUILT_IN[0], BUILT_IN[1], BUILT_IN[2], (dl.as_str(), "dl")];
    assert_amount(&response, "100", &units, "g", Some(flour));
    assert_contains(&response, &format!(r#"hx-get="/log/{MONDAY}/add/preview""#));
    assert_contains(
        &response,
        &preview(
            "= <strong>100 g</strong> · 341 kcal · 10.3 g protein",
            Some(flour),
        ),
    );
}

#[tokio::test]
async fn amount_fragment_without_a_known_food_has_only_the_built_in_units() {
    let db = database().await;

    for food_id in ["", "abc", "999", "-1"] {
        let uri = amount_uri(MONDAY, food_id);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_amount(&response, "100", &BUILT_IN, "g", None);
        assert_contains(&response, &preview("", None));
    }
}

#[tokio::test]
async fn preview_fragment_shows_the_grams_kcal_and_protein() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let dl = add_unit(&db, flour, "dl", 60.0).await;
    let food_id = flour.get().to_string();

    for (amount, unit, figures) in [
        (
            "2",
            format!("u{dl}"),
            "= <strong>120 g</strong> · 409 kcal · 12.4 g protein",
        ),
        (
            "1,2",
            "hg".to_owned(),
            "= <strong>120 g</strong> · 409 kcal · 12.4 g protein",
        ),
        ("0", "g".to_owned(), ""),
        ("abc", "g".to_owned(), ""),
        ("2", "u999".to_owned(), ""),
    ] {
        let uri = preview_uri(MONDAY, &food_id, amount, &unit);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_fragment(&response);
        assert_eq!(response.body.trim(), preview(figures, Some(flour)), "{uri}");
    }

    let uri = preview_uri(MONDAY, "999", "100", "g");
    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.body.trim(), preview("", None));
}

#[tokio::test]
async fn preview_fragment_leaves_out_the_figures_above_10000_g() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let dl = add_unit(&db, flour, "dl", 60.0).await;
    let dl = format!("u{dl}");
    let food_id = flour.get().to_string();
    let at_most = "= <strong>10000 g</strong> · 34100 kcal · 1030.0 g protein";

    for (amount, unit, figures) in [
        ("10000", "g", at_most),
        ("10", "kg", at_most),
        ("10000.001", "g", ""),
        ("1e308", "g", ""),
        ("166,667", &dl, ""),
    ] {
        let uri = preview_uri(MONDAY, &food_id, amount, unit);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_fragment(&response);
        assert_eq!(response.body.trim(), preview(figures, Some(flour)), "{uri}");
    }
}

#[tokio::test]
async fn adding_a_food_in_a_food_unit_stores_the_units_name_and_copied_values() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let dl = add_unit(&db, flour, "dl", 60.0).await;

    let response = post_form(
        app(&db),
        &format!("/log/{MONDAY}/foods"),
        &[
            ("slot", "lunch"),
            ("food_id", &flour.get().to_string()),
            ("amount", "2"),
            ("unit", &format!("u{dl}")),
            ("q", "mjöl"),
        ],
    )
    .await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#lunch"));
    let entries = stored(&db, "local", MONDAY).await;
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.slot, Slot::Lunch);
    assert_eq!(entry.name, "Vetemjöl");
    assert!((entry.kcal - 409.2).abs() < 1e-9, "{}", entry.kcal);
    assert!(
        (entry.protein_g - 12.36).abs() < 1e-9,
        "{}",
        entry.protein_g
    );
    let EntryKind::Food {
        food_id,
        amount,
        unit,
        grams,
        carbs_g,
        fat_g,
    } = &entry.kind
    else {
        panic!("not a food entry: {entry:?}");
    };
    assert_eq!(*food_id, flour);
    assert!((amount - 2.0).abs() < 1e-9, "{amount}");
    // The unit's name, not its id (ADR 0019).
    assert_eq!(unit, "dl");
    assert!((grams.get() - 120.0).abs() < 1e-9, "{grams:?}");
    assert!((carbs_g - 82.32).abs() < 1e-9, "{carbs_g}");
    assert!((fat_g - 2.16).abs() < 1e-9, "{fat_g}");

    // The entry keeps its unit name after the unit is renamed, and after
    // it is deleted.
    let assert_row_keeps_dl = async || {
        let response = get(app(&db), &format!("/log/{MONDAY}")).await;

        assert_in_order(
            &response,
            &[
                r#"<article class="log-slot" id="lunch">"#,
                "409 kcal · 12.4 g protein",
                &entry_row("Vetemjöl · 2 dl (120 g)", "409", "12.4"),
            ],
        );
        assert_lacks(&response, "kopp");
    };
    recipe_db::update_food_unit(
        &db,
        flour,
        FoodUnitId::new(dl),
        &UnitName::new("kopp").unwrap(),
        Grams::new(60.0).unwrap(),
    )
    .await
    .unwrap();
    assert_row_keeps_dl().await;

    recipe_db::delete_food_unit(&db, flour, FoodUnitId::new(dl))
        .await
        .unwrap();
    assert_row_keeps_dl().await;
}

#[tokio::test]
async fn adding_a_food_in_a_built_in_unit_stores_the_unit_as_is() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let food_id = flour.get().to_string();

    for (slot, amount, unit) in [("breakfast", "100", "g"), ("snack", " 1,2 ", "hg")] {
        let response = post_form(
            app(&db),
            &format!("/log/{MONDAY}/foods"),
            &[
                ("slot", slot),
                ("food_id", &food_id),
                ("amount", amount),
                ("unit", unit),
            ],
        )
        .await;

        assert_redirects_to(&response, &format!("/log/{MONDAY}#{slot}"));
    }

    let units: Vec<_> = stored(&db, "local", MONDAY)
        .await
        .into_iter()
        .map(|entry| match entry.kind {
            EntryKind::Food {
                amount,
                unit,
                grams,
                ..
            } => (entry.slot, amount, unit, grams.get()),
            EntryKind::Estimate => panic!("not a food entry"),
        })
        .collect();
    assert_eq!(
        units,
        [
            (Slot::Breakfast, 100.0, "g".to_owned(), 100.0),
            (Slot::Snack, 1.2, "hg".to_owned(), 120.0),
        ]
    );
    let response = get(app(&db), &format!("/log/{MONDAY}")).await;

    assert_contains(
        &response,
        &entry_row("Vetemjöl · 100 g (100 g)", "341", "10.3"),
    );
    assert_contains(
        &response,
        &entry_row("Vetemjöl · 1.2 hg (120 g)", "409", "12.4"),
    );
}

#[tokio::test]
async fn adding_a_removed_food_by_id_is_allowed() {
    let db = database().await;
    let food = insert_food(&db, "Gammalt mjöl", FLOUR).await;
    sqlx::query("UPDATE food SET removed_at = '2026-01-01T00:00:00Z' WHERE id = ?")
        .bind(food.get())
        .execute(&db)
        .await
        .unwrap();

    let response = post_form(
        app(&db),
        &format!("/log/{MONDAY}/foods"),
        &[
            ("slot", "dinner"),
            ("food_id", &food.get().to_string()),
            ("amount", "50"),
            ("unit", "g"),
        ],
    )
    .await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#dinner"));
    assert_eq!(stored(&db, "local", MONDAY).await[0].name, "Gammalt mjöl");
}

const NOT_ADDED: &str = r#"<p class="form-errors" role="alert">The food wasn't added. Fix the fields marked below.</p>"#;

#[tokio::test]
async fn adding_without_a_known_food_asks_for_one() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;

    for food_id in ["", "abc", "999"] {
        let response = post_form(
            app(&db),
            &format!("/log/{MONDAY}/foods"),
            &[
                ("slot", "dinner"),
                ("food_id", food_id),
                ("amount", "250"),
                ("unit", "g"),
                ("q", "mjöl"),
            ],
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{food_id:?}"
        );
        assert_full_page(&response);
        assert_contains(&response, r#"<a href="/log" aria-current="page">"#);
        assert_in_order(
            &response,
            &[
                NOT_ADDED,
                r#"<input id="food-search" type="search" name="q" value="mjöl""#,
                r#"<input type="hidden" id="food-q" name="q" value="mjöl">"#,
                r##"<fieldset hx-target:inherited="#food-amount-0" aria-describedby="food-error">"##,
                &food_radio(MONDAY, flour, false),
                "</fieldset>",
                r#"<small id="food-error" class="form-errors food-error">Choose a food.</small>"#,
            ],
        );
        assert_amount(&response, "250", &BUILT_IN, "g", None);
        assert_slot_selected(&response, "dinner");
    }
    assert_nothing_stored(&db, "local").await;
}

#[tokio::test]
async fn adding_with_a_bad_amount_keeps_the_food_and_says_why() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let dl = add_unit(&db, flour, "dl", 60.0).await;
    let dl = format!("u{dl}");

    for amount in ["", "0", "-1", "abc", "1e400"] {
        let response = post_form(
            app(&db),
            &format!("/log/{MONDAY}/foods"),
            &[
                ("slot", "lunch"),
                ("food_id", &flour.get().to_string()),
                ("amount", amount),
                ("unit", &dl),
                // A search that doesn't find the chosen food.
                ("q", "ost"),
            ],
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{amount:?}"
        );
        assert_in_order(
            &response,
            &[
                NOT_ADDED,
                &food_radio(MONDAY, flour, true),
                &format!(
                    r#"value="{amount}" aria-invalid="true" aria-describedby="amount-error-0""#
                ),
                r#"<small id="amount-error-0">Amount must be a number greater than 0.</small>"#,
                &format!(r#"<option value="{dl}" selected>dl</option>"#),
            ],
        );
        assert_lacks(&response, "Choose a food.");
        assert_slot_selected(&response, "lunch");
    }
    assert_nothing_stored(&db, "local").await;
}

#[tokio::test]
async fn adding_more_than_10000_g_says_so() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let dl = add_unit(&db, flour, "dl", 60.0).await;
    let dl = format!("u{dl}");

    // 166.667 dl is 10000.02 g. An amount like 1e308 g once stored `inf`
    // kcal and broke the day page.
    for (amount, unit) in [
        ("10000.001", "g"),
        ("1e308", "g"),
        ("11", "kg"),
        ("166,667", &dl),
    ] {
        let response = post_form(
            app(&db),
            &format!("/log/{MONDAY}/foods"),
            &[
                ("slot", "lunch"),
                ("food_id", &flour.get().to_string()),
                ("amount", amount),
                ("unit", unit),
            ],
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{amount:?} {unit:?}"
        );
        assert_in_order(
            &response,
            &[
                NOT_ADDED,
                &food_radio(MONDAY, flour, true),
                &format!(
                    r#"value="{amount}" aria-invalid="true" aria-describedby="amount-error-0""#
                ),
                r#"<small id="amount-error-0">Amount must be at most 10000 g.</small>"#,
                &format!(r#"<option value="{unit}" selected>"#),
            ],
        );
        assert_contains(&response, &preview("", Some(flour)));
        assert_lacks(&response, "Amount must be a number");
        assert_lacks(&response, "Choose a unit.");
    }
    assert_nothing_stored(&db, "local").await;

    for (amount, unit) in [("10000", "g"), ("10", "kg")] {
        let response = post_form(
            app(&db),
            &format!("/log/{MONDAY}/foods"),
            &[
                ("slot", "lunch"),
                ("food_id", &flour.get().to_string()),
                ("amount", amount),
                ("unit", unit),
            ],
        )
        .await;

        assert_redirects_to(&response, &format!("/log/{MONDAY}#lunch"));
    }
    let grams: Vec<f64> = stored(&db, "local", MONDAY)
        .await
        .iter()
        .map(|entry| match &entry.kind {
            EntryKind::Food { grams, .. } => grams.get(),
            EntryKind::Estimate => panic!("{entry:?}"),
        })
        .collect();
    assert_eq!(grams, [10_000.0, 10_000.0]);
    assert_eq!(
        get(app(&db), &format!("/log/{MONDAY}")).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn adding_with_a_unit_that_isnt_the_foods_asks_for_one() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let rye = insert_food(&db, "Rågmjöl", [330.0, 9.0, 60.0, 2.0]).await;
    let other = add_unit(&db, rye, "dl", 55.0).await;
    let deleted = add_unit(&db, flour, "dl", 60.0).await;
    recipe_db::delete_food_unit(&db, flour, FoodUnitId::new(deleted))
        .await
        .unwrap();

    for unit in [
        format!("u{other}"),
        format!("u{deleted}"),
        "dl".to_owned(),
        String::new(),
    ] {
        let response = post_form(
            app(&db),
            &format!("/log/{MONDAY}/foods"),
            &[
                ("slot", "lunch"),
                ("food_id", &flour.get().to_string()),
                ("amount", "2"),
                ("unit", &unit),
            ],
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{unit:?}"
        );
        assert_in_order(
            &response,
            &[
                NOT_ADDED,
                &food_radio(MONDAY, flour, true),
                r#"<select id="unit-0" name="unit" aria-invalid="true" aria-describedby="unit-error-0""#,
                r#"<option value="g" selected>g</option>"#,
                r#"<small id="unit-error-0">Choose a unit.</small>"#,
            ],
        );
    }
    assert_nothing_stored(&db, "local").await;
}

#[tokio::test]
async fn adding_to_an_unknown_slot_says_so_with_the_other_errors() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;

    for (slot, food_id) in [
        ("", flour.get().to_string()),
        ("brunch", flour.get().to_string()),
        ("Lunch", flour.get().to_string()),
        ("brunch", String::new()),
    ] {
        let response = post_form(
            app(&db),
            &format!("/log/{MONDAY}/foods"),
            &[
                ("slot", slot),
                ("food_id", &food_id),
                ("amount", "100"),
                ("unit", "g"),
            ],
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{slot:?}"
        );
        assert_in_order(
            &response,
            &[
                NOT_ADDED,
                r#"<select id="slot" name="slot" aria-invalid="true" aria-describedby="slot-error">"#,
                r#"<small id="slot-error">Choose a meal.</small>"#,
            ],
        );
        assert_slot_selected(&response, "breakfast");
        if food_id.is_empty() {
            assert_contains(&response, "Choose a food.");
        } else {
            assert_lacks(&response, "Choose a food.");
        }
    }
    assert_nothing_stored(&db, "local").await;
}

#[tokio::test]
async fn adding_a_food_stores_it_for_the_signed_in_user() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;

    let response = post_form_with(
        forward_app(&db, None),
        &format!("/log/{MONDAY}/foods"),
        &[("Remote-User", "alice")],
        &[
            ("slot", "lunch"),
            ("food_id", &flour.get().to_string()),
            ("amount", "100"),
            ("unit", "g"),
        ],
    )
    .await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#lunch"));
    assert_eq!(stored(&db, "alice", MONDAY).await.len(), 1);
    assert_nothing_stored(&db, "bob").await;
    assert_nothing_stored(&db, "local").await;
}
