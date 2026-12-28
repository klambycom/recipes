//! Editing and deleting log entries: the edit page of both kinds, its
//! preview, saving, deleting, and another user's entries.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use recipe_db::{EntryKind, LogEntry, SqlitePool};
use recipe_domain::food::FoodId;
use recipe_domain::log::Slot;
use recipe_domain::recipe::Grams;
use recipe_domain::unit::{FoodUnitId, UnitName};

use super::adding::{
    BUILT_IN, FLOUR, assert_amount, assert_slot_selected, preview, slot_options, stored,
};
use super::{MONDAY, assert_redirects_to, entry_row, log_estimate};
use crate::foods::units::add_unit;
use crate::support::{
    TestResponse, app, assert_contains, assert_current_section, assert_fragment, assert_full_page,
    assert_in_order, assert_lacks, database, forward_app, get, htmx_request, insert_food,
    post_form, post_form_with, request_as, send,
};

fn edit_uri(id: i64) -> String {
    format!("/log/entries/{id}/edit")
}

fn save_uri(id: i64) -> String {
    format!("/log/entries/{id}")
}

fn delete_uri(id: i64) -> String {
    format!("/log/entries/{id}/delete")
}

fn preview_uri(id: i64, amount: &str, unit: &str) -> String {
    let query = serde_urlencoded::to_string([("amount", amount), ("unit", unit)]).unwrap();
    format!("/log/entries/{id}/preview?{query}")
}

/// Vetemjöl with a `dl` of 60 g, and 2 dl of it logged for lunch on
/// [`MONDAY`] through the add page: 120 g, 409.2 kcal and 12.36 g protein.
/// Returns the food, the unit's id and the entry.
async fn log_flour(db: &SqlitePool) -> (FoodId, i64, LogEntry) {
    let flour = insert_food(db, "Vetemjöl", FLOUR).await;
    let dl = add_unit(db, flour, "dl", 60.0).await;
    let response = post_form(
        app(db),
        &format!("/log/{MONDAY}/foods"),
        &[
            ("slot", "lunch"),
            ("food_id", &flour.get().to_string()),
            ("amount", "2"),
            ("unit", &format!("u{dl}")),
        ],
    )
    .await;
    assert_redirects_to(&response, &format!("/log/{MONDAY}#lunch"));
    let entry = only_entry(db, "local").await;
    (flour, dl, entry)
}

/// The user's only entry on [`MONDAY`].
async fn only_entry(db: &SqlitePool, username: &str) -> LogEntry {
    let mut entries = stored(db, username, MONDAY).await;
    assert_eq!(entries.len(), 1, "{entries:?}");
    entries.remove(0)
}

/// A quick estimate logged as a snack on [`MONDAY`].
async fn log_sandwich(db: &SqlitePool, username: &str) -> LogEntry {
    log_estimate(
        db,
        username,
        MONDAY,
        Slot::Snack,
        "Café sandwich",
        450.3,
        20.0,
    )
    .await;
    only_entry(db, username).await
}

/// The amount, unit name and grams of a food entry.
fn food_amount(entry: &LogEntry) -> (f64, &str, f64) {
    match &entry.kind {
        EntryKind::Food {
            amount,
            unit,
            grams,
            ..
        } => (*amount, unit.as_str(), grams.get()),
        EntryKind::Estimate => panic!("not a food entry: {entry:?}"),
    }
}

#[track_caller]
fn assert_close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
}

/// Makes the food's current values different from the logged ones.
async fn change_food_values(db: &SqlitePool, food: FoodId) {
    sqlx::query("UPDATE food SET kcal = 100, protein_g = 1 WHERE id = ?")
        .bind(food.get())
        .execute(db)
        .await
        .unwrap();
}

const NOT_SAVED: &str = r#"<p class="form-errors" role="alert">The entry wasn't saved. Fix the fields marked below.</p>"#;

#[tokio::test]
async fn day_page_rows_have_edit_and_delete() {
    let db = database().await;
    let (_, _, entry) = log_flour(&db).await;
    let id = entry.id.get();

    let response = get(app(&db), &format!("/log/{MONDAY}")).await;

    assert_contains(
        &response,
        &format!(
            r#"{}<a href="/log/entries/{id}/edit">Edit<span class="visually-hidden"> Vetemjöl</span></a><form method="post" action="/log/entries/{id}/delete"><button type="submit" class="secondary outline">Delete<span class="visually-hidden"> Vetemjöl</span></button></form></span></li>"#,
            entry_row("Vetemjöl · 2 dl (120 g)", "409", "12.4")
        ),
    );
}

#[tokio::test]
async fn edit_page_of_a_food_has_its_amount_in_its_unit_and_its_slot() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    let id = entry.id.get();
    // The page shows what was logged, not the food's current values.
    change_food_values(&db, flour).await;

    let response = get(app(&db), &edit_uri(id)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_current_section(&response, "/log");
    assert_contains(&response, "<title>Edit entry – Log – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            &format!(r#"<a href="/log/{MONDAY}" class="log-back">‹ Monday 2025-03-03</a>"#),
            "<h1>Edit entry</h1>",
            &format!(r#"<form method="post" action="/log/entries/{id}">"#),
            r#"<p class="log-edit-food"><strong>Vetemjöl</strong></p>"#,
            r#"<div id="food-amount-0">"#,
            &format!(r#"hx-get="/log/entries/{id}/preview""#),
            r#"<select id="slot" name="slot""#,
            "<button type=\"submit\">Save</button>",
            &format!(
                r#"<a href="/log/{MONDAY}" role="button" class="secondary outline">Cancel</a>"#
            ),
            "</form>",
        ],
    );
    let dl = format!("u{dl}");
    let units = [BUILT_IN[0], BUILT_IN[1], BUILT_IN[2], (dl.as_str(), "dl")];
    assert_amount(&response, "2", &units, &dl, Some(flour));
    assert_contains(
        &response,
        &preview(
            "= <strong>120 g</strong> · 409 kcal · 12.4 g protein",
            Some(flour),
        ),
    );
    assert_slot_selected(&response, "lunch");
    assert_lacks(&response, r#"role="alert""#);
    assert_lacks(&response, "estimate-label");
}

#[tokio::test]
async fn edit_page_of_a_food_in_a_built_in_unit_selects_it() {
    let db = database().await;
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let response = post_form(
        app(&db),
        &format!("/log/{MONDAY}/foods"),
        &[
            ("slot", "dinner"),
            ("food_id", &flour.get().to_string()),
            ("amount", "1,2"),
            ("unit", "hg"),
        ],
    )
    .await;
    assert_redirects_to(&response, &format!("/log/{MONDAY}#dinner"));
    let id = only_entry(&db, "local").await.id.get();

    let response = get(app(&db), &edit_uri(id)).await;

    assert_amount(&response, "1.2", &BUILT_IN, "hg", Some(flour));
    assert_slot_selected(&response, "dinner");
}

#[tokio::test]
async fn edit_preview_scales_the_stored_values_not_the_foods_current_ones() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    let id = entry.id.get();
    change_food_values(&db, flour).await;

    for (amount, unit, figures) in [
        (
            "3",
            format!("u{dl}"),
            "= <strong>180 g</strong> · 614 kcal · 18.5 g protein",
        ),
        (
            "60",
            "g".to_owned(),
            "= <strong>60 g</strong> · 205 kcal · 6.2 g protein",
        ),
        ("0", "g".to_owned(), ""),
        ("abc", "g".to_owned(), ""),
        ("2", "u999".to_owned(), ""),
    ] {
        let uri = preview_uri(id, amount, &unit);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_fragment(&response);
        assert_eq!(response.body.trim(), preview(figures, Some(flour)), "{uri}");
    }
}

#[tokio::test]
async fn edit_preview_leaves_out_the_figures_above_10000_g() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    let dl = format!("u{dl}");
    let id = entry.id.get();
    let at_most = "= <strong>10000 g</strong> · 34100 kcal · 1030.0 g protein";

    for (amount, unit, figures) in [
        ("10000", "g", at_most),
        ("10", "kg", at_most),
        ("10000.001", "g", ""),
        ("1e308", "g", ""),
        ("166,667", &dl, ""),
    ] {
        let uri = preview_uri(id, amount, unit);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_fragment(&response);
        assert_eq!(response.body.trim(), preview(figures, Some(flour)), "{uri}");
    }
}

#[tokio::test]
async fn edit_preview_of_a_quick_estimate_is_not_found() {
    let db = database().await;
    let entry = log_sandwich(&db, "local").await;

    let response = get(app(&db), &preview_uri(entry.id.get(), "100", "g")).await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn saving_a_food_entry_scales_its_stored_values_to_the_new_grams() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    let id = entry.id.get();
    change_food_values(&db, flour).await;

    let response = post_form(
        app(&db),
        &save_uri(id),
        &[
            ("slot", "dinner"),
            ("amount", "3"),
            ("unit", &format!("u{dl}")),
        ],
    )
    .await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#dinner"));
    let saved = only_entry(&db, "local").await;
    assert_eq!(saved.id, entry.id);
    assert_eq!(saved.slot, Slot::Dinner);
    assert_eq!(saved.name, "Vetemjöl");
    assert_eq!(food_amount(&saved), (3.0, "dl", 180.0));
    assert_close(saved.kcal, 613.8);
    assert_close(saved.protein_g, 18.54);
    let EntryKind::Food { carbs_g, fat_g, .. } = saved.kind else {
        unreachable!()
    };
    assert_close(carbs_g, 123.48);
    assert_close(fat_g, 3.24);

    let response = get(app(&db), &format!("/log/{MONDAY}")).await;

    assert_contains(
        &response,
        &entry_row("Vetemjöl · 3 dl (180 g)", "614", "18.5"),
    );
}

#[tokio::test]
async fn saving_a_food_entry_with_the_same_grams_keeps_its_values() {
    let db = database().await;
    let (_, _, entry) = log_flour(&db).await;

    // 1.2 hg weighs the same as 2 dl.
    let response = post_form(
        app(&db),
        &save_uri(entry.id.get()),
        &[("slot", "lunch"), ("amount", "1.2"), ("unit", "hg")],
    )
    .await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#lunch"));
    let saved = only_entry(&db, "local").await;
    assert_eq!(food_amount(&saved), (1.2, "hg", 120.0));
    assert_eq!(saved.kcal.to_bits(), entry.kcal.to_bits());
    assert_eq!(saved.protein_g.to_bits(), entry.protein_g.to_bits());
}

/// Checks that the edit page of `entry` shows its 120 g in `g`, and that
/// saving it with only a new slot keeps its grams and values.
async fn assert_falls_back_to_grams(
    db: &SqlitePool,
    flour: FoodId,
    units: &[(&str, &str)],
    entry: &LogEntry,
) {
    let id = entry.id.get();

    let response = get(app(db), &edit_uri(id)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_amount(&response, "120", units, "g", Some(flour));
    assert_contains(
        &response,
        &preview(
            "= <strong>120 g</strong> · 409 kcal · 12.4 g protein",
            Some(flour),
        ),
    );

    let response = post_form(
        app(db),
        &save_uri(id),
        &[("slot", "snack"), ("amount", "120"), ("unit", "g")],
    )
    .await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#snack"));
    let saved = only_entry(db, "local").await;
    assert_eq!(saved.slot, Slot::Snack);
    assert_eq!(food_amount(&saved), (120.0, "g", 120.0));
    assert_eq!(saved.kcal.to_bits(), entry.kcal.to_bits());
    assert_eq!(saved.protein_g.to_bits(), entry.protein_g.to_bits());
}

#[tokio::test]
async fn editing_after_the_unit_was_deleted_shows_the_grams() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    recipe_db::delete_food_unit(&db, flour, FoodUnitId::new(dl))
        .await
        .unwrap();

    assert_falls_back_to_grams(&db, flour, &BUILT_IN, &entry).await;
}

#[tokio::test]
async fn editing_after_the_unit_was_given_another_weight_shows_the_grams() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    recipe_db::update_food_unit(
        &db,
        flour,
        FoodUnitId::new(dl),
        &UnitName::new("dl").unwrap(),
        Grams::new(50.0).unwrap(),
    )
    .await
    .unwrap();
    let dl = format!("u{dl}");
    let units = [BUILT_IN[0], BUILT_IN[1], BUILT_IN[2], (dl.as_str(), "dl")];

    assert_falls_back_to_grams(&db, flour, &units, &entry).await;
}

#[tokio::test]
async fn editing_after_the_unit_was_renamed_shows_the_grams() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    recipe_db::update_food_unit(
        &db,
        flour,
        FoodUnitId::new(dl),
        &UnitName::new("kopp").unwrap(),
        Grams::new(60.0).unwrap(),
    )
    .await
    .unwrap();
    let dl = format!("u{dl}");
    let units = [BUILT_IN[0], BUILT_IN[1], BUILT_IN[2], (dl.as_str(), "kopp")];

    assert_falls_back_to_grams(&db, flour, &units, &entry).await;
}

#[tokio::test]
async fn editing_a_removed_food_is_allowed() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    sqlx::query("UPDATE food SET removed_at = '2026-01-01T00:00:00Z' WHERE id = ?")
        .bind(flour.get())
        .execute(&db)
        .await
        .unwrap();
    let dl = format!("u{dl}");

    let response = get(app(&db), &edit_uri(entry.id.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    let units = [BUILT_IN[0], BUILT_IN[1], BUILT_IN[2], (dl.as_str(), "dl")];
    assert_amount(&response, "2", &units, &dl, Some(flour));

    let response = post_form(
        app(&db),
        &save_uri(entry.id.get()),
        &[("slot", "lunch"), ("amount", "1"), ("unit", &dl)],
    )
    .await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#lunch"));
    assert_eq!(
        food_amount(&only_entry(&db, "local").await),
        (1.0, "dl", 60.0)
    );
}

#[tokio::test]
async fn editing_a_food_entry_whose_food_is_missing_is_a_server_error() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    let id = entry.id.get();
    // Only a corrupt database can lose the food: the app never deletes
    // one, and the foreign key keeps it.
    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&db)
        .await
        .unwrap();
    for statement in [
        "DELETE FROM food_unit WHERE food_id = ?",
        "DELETE FROM food WHERE id = ?",
    ] {
        sqlx::query(statement)
            .bind(flour.get())
            .execute(&db)
            .await
            .unwrap();
    }

    for uri in [edit_uri(id), preview_uri(id, "1", "g")] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR, "{uri}");
    }
    let response = post_form(
        app(&db),
        &save_uri(id),
        &[
            ("slot", "dinner"),
            ("amount", "1"),
            ("unit", &format!("u{dl}")),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_unchanged(&db, "local", &entry).await;
}

/// Checks that the entry is still as it was logged.
async fn assert_unchanged(db: &SqlitePool, username: &str, entry: &LogEntry) {
    assert_eq!(&only_entry(db, username).await, entry);
}

#[tokio::test]
async fn saving_a_food_entry_with_a_bad_amount_says_why() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    let dl = format!("u{dl}");

    for amount in ["", "0", "-1", "abc", "1e400"] {
        let response = post_form(
            app(&db),
            &save_uri(entry.id.get()),
            &[("slot", "dinner"), ("amount", amount), ("unit", &dl)],
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{amount:?}"
        );
        assert_full_page(&response);
        assert_contains(&response, r#"<a href="/log" aria-current="page">"#);
        assert_in_order(
            &response,
            &[
                NOT_SAVED,
                r#"<p class="log-edit-food"><strong>Vetemjöl</strong></p>"#,
                &format!(
                    r#"value="{amount}" aria-invalid="true" aria-describedby="amount-error-0""#
                ),
                r#"<small id="amount-error-0">Amount must be a number greater than 0.</small>"#,
                &format!(r#"<option value="{dl}" selected>dl</option>"#),
            ],
        );
        assert_contains(&response, &preview("", Some(flour)));
        assert_slot_selected(&response, "dinner");
        assert_lacks(&response, "Choose a unit.");
    }
    assert_unchanged(&db, "local", &entry).await;
}

#[tokio::test]
async fn saving_a_food_entry_of_more_than_10000_g_says_so() {
    let db = database().await;
    let (flour, dl, entry) = log_flour(&db).await;
    let dl = format!("u{dl}");

    // An amount like 1e308 g once scaled the stored values to `inf`.
    for (amount, unit) in [("10000.001", "g"), ("1e308", "g"), ("166,667", &dl)] {
        let response = post_form(
            app(&db),
            &save_uri(entry.id.get()),
            &[("slot", "dinner"), ("amount", amount), ("unit", unit)],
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
                NOT_SAVED,
                &format!(
                    r#"value="{amount}" aria-invalid="true" aria-describedby="amount-error-0""#
                ),
                r#"<small id="amount-error-0">Amount must be at most 10000 g.</small>"#,
                &format!(r#"<option value="{unit}" selected>"#),
            ],
        );
        assert_contains(&response, &preview("", Some(flour)));
        assert_slot_selected(&response, "dinner");
        assert_lacks(&response, "Amount must be a number");
        assert_lacks(&response, "Choose a unit.");
    }
    assert_unchanged(&db, "local", &entry).await;

    let response = post_form(
        app(&db),
        &save_uri(entry.id.get()),
        &[("slot", "dinner"), ("amount", "10"), ("unit", "kg")],
    )
    .await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#dinner"));
    assert_eq!(
        food_amount(&only_entry(&db, "local").await),
        (10.0, "kg", 10_000.0)
    );
}

#[tokio::test]
async fn saving_a_food_entry_with_a_unit_that_isnt_the_foods_asks_for_one() {
    let db = database().await;
    let (flour, _, entry) = log_flour(&db).await;
    let rye = insert_food(&db, "Rågmjöl", [330.0, 9.0, 60.0, 2.0]).await;
    let other = add_unit(&db, rye, "dl", 55.0).await;

    for unit in [format!("u{other}"), "dl".to_owned(), String::new()] {
        let response = post_form(
            app(&db),
            &save_uri(entry.id.get()),
            &[("slot", "lunch"), ("amount", "2"), ("unit", &unit)],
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
                NOT_SAVED,
                r#"<select id="unit-0" name="unit" aria-invalid="true" aria-describedby="unit-error-0""#,
                r#"<option value="g" selected>g</option>"#,
                r#"<small id="unit-error-0">Choose a unit.</small>"#,
            ],
        );
        assert_contains(
            &response,
            &format!(
                r#"<a href="/foods/{}">Units for this food</a>"#,
                flour.get()
            ),
        );
    }
    assert_unchanged(&db, "local", &entry).await;
}

#[tokio::test]
async fn saving_an_entry_in_an_unknown_slot_says_so() {
    let db = database().await;
    let (_, dl, food) = log_flour(&db).await;
    let estimate = log_estimate_beside(&db).await;
    let dl = format!("u{dl}");

    for slot in ["", "brunch", "Lunch"] {
        for (id, fields) in [
            (food.id.get(), vec![("amount", "3"), ("unit", dl.as_str())]),
            (
                estimate.id.get(),
                vec![("label", "Soppa"), ("kcal", "300"), ("protein", "9")],
            ),
        ] {
            let mut form = vec![("slot", slot)];
            form.extend(fields);
            let response = post_form(app(&db), &save_uri(id), &form).await;

            assert_eq!(
                response.status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{slot:?}"
            );
            assert_in_order(
                &response,
                &[
                    NOT_SAVED,
                    r#"<select id="slot" name="slot" aria-invalid="true" aria-describedby="slot-error">"#,
                    r#"<small id="slot-error">Choose a meal.</small>"#,
                ],
            );
            assert_lacks(&response, "Amount must be");
            assert_lacks(&response, "Enter ");
        }
    }
    let entries = stored(&db, "local", MONDAY).await;
    assert_eq!(entries, [food, estimate]);
}

/// A quick estimate on [`MONDAY`], logged after another entry.
async fn log_estimate_beside(db: &SqlitePool) -> LogEntry {
    log_estimate(db, "local", MONDAY, Slot::Snack, "Kaffe", 2.0, 0.0).await;
    stored(db, "local", MONDAY).await.pop().unwrap()
}

/// An estimate field on the edit page, with its value, and whether it is
/// marked invalid.
fn estimate_field(id: &str, name: &str, value: &str, invalid: bool) -> String {
    let invalid = if invalid {
        format!(r#" aria-invalid="true" aria-describedby="{id}-error""#)
    } else {
        String::new()
    };
    let kind = if name == "label" {
        r#"type="text""#
    } else {
        r#"type="text" inputmode="decimal""#
    };
    format!(
        r#"<input id="{id}" name="{name}" {kind} autocomplete="off" value="{value}" required{invalid}>"#
    )
}

#[track_caller]
fn assert_edit_slot_selected(response: &TestResponse, selected: &str) {
    let options = slot_options(selected);
    let mut needles = vec![r#"<select id="slot" name="slot""#];
    needles.extend(options.iter().map(String::as_str));
    assert_in_order(response, &needles);
}

#[tokio::test]
async fn edit_page_of_a_quick_estimate_has_its_label_values_and_slot() {
    let db = database().await;
    let entry = log_sandwich(&db, "local").await;
    let id = entry.id.get();

    let response = get(app(&db), &edit_uri(id)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_current_section(&response, "/log");
    assert_in_order(
        &response,
        &[
            "<h1>Edit entry</h1>",
            &format!(r#"<form method="post" action="/log/entries/{id}">"#),
            &estimate_field("estimate-label", "label", "Café sandwich", false),
            &estimate_field("estimate-kcal", "kcal", "450.3", false),
            &estimate_field("estimate-protein", "protein", "20", false),
            r#"<select id="slot" name="slot""#,
            "<button type=\"submit\">Save</button>",
        ],
    );
    assert_edit_slot_selected(&response, "snack");
    assert_lacks(&response, "food-amount");
    assert_lacks(&response, "log-edit-food");
}

#[tokio::test]
async fn saving_a_quick_estimate_replaces_its_label_and_values() {
    let db = database().await;
    let entry = log_sandwich(&db, "local").await;

    let response = post_form(
        app(&db),
        &save_uri(entry.id.get()),
        &[
            ("slot", "lunch"),
            ("label", " Soppa "),
            ("kcal", "300,26"),
            ("protein", "0"),
        ],
    )
    .await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#lunch"));
    let saved = only_entry(&db, "local").await;
    assert_eq!(saved.id, entry.id);
    assert_eq!(saved.slot, Slot::Lunch);
    assert_eq!(saved.name, "Soppa");
    assert_close(saved.kcal, 300.3);
    assert_close(saved.protein_g, 0.0);
    assert_eq!(saved.kind, EntryKind::Estimate);
}

#[tokio::test]
async fn saving_a_quick_estimate_with_bad_values_names_each_field() {
    let db = database().await;
    let entry = log_sandwich(&db, "local").await;

    let response = post_form(
        app(&db),
        &save_uri(entry.id.get()),
        &[
            ("slot", "brunch"),
            ("label", " "),
            ("kcal", "5000.1"),
            ("protein", "abc"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_full_page(&response);
    assert_in_order(
        &response,
        &[
            NOT_SAVED,
            &estimate_field("estimate-label", "label", " ", true),
            r#"<small id="estimate-label-error">Enter a label, such as Café sandwich.</small>"#,
            &estimate_field("estimate-kcal", "kcal", "5000.1", true),
            r#"<small id="estimate-kcal-error">Enter kcal from 0 to 5000.</small>"#,
            &estimate_field("estimate-protein", "protein", "abc", true),
            r#"<small id="estimate-protein-error">Enter the protein as a number, such as 20.</small>"#,
            r#"<small id="slot-error">Choose a meal.</small>"#,
        ],
    );
    // An unknown slot keeps the entry's slot selected.
    assert_edit_slot_selected(&response, "snack");
    assert_unchanged(&db, "local", &entry).await;
}

#[tokio::test]
async fn deleting_an_entry_removes_its_row() {
    let db = database().await;
    let (_, _, food) = log_flour(&db).await;
    let estimate = log_estimate_beside(&db).await;

    let response = post_form(app(&db), &delete_uri(food.id.get()), &[]).await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#lunch"));
    assert_eq!(
        stored(&db, "local", MONDAY).await,
        std::slice::from_ref(&estimate)
    );
    let response = get(app(&db), &format!("/log/{MONDAY}")).await;
    assert_lacks(&response, "Vetemjöl");
    assert_contains(&response, &entry_row("Kaffe", "2", "0.0"));

    let response = post_form(app(&db), &delete_uri(estimate.id.get()), &[]).await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#snack"));
    assert_eq!(stored(&db, "local", MONDAY).await, []);

    // Deleting it again finds nothing.
    let response = post_form(app(&db), &delete_uri(estimate.id.get()), &[]).await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn entry_routes_refuse_unknown_and_non_canonical_ids() {
    let db = database().await;
    let (_, _, entry) = log_flour(&db).await;
    let id = entry.id.get();

    for segment in [
        "999".to_owned(),
        format!("0{id}"),
        format!("+{id}"),
        format!("%20{id}"),
        "abc".to_owned(),
        String::new(),
    ] {
        for uri in [
            format!("/log/entries/{segment}/edit"),
            format!("/log/entries/{segment}/preview?amount=1&unit=g"),
        ] {
            let response = get(app(&db), &uri).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        }
        for uri in [
            format!("/log/entries/{segment}"),
            format!("/log/entries/{segment}/delete"),
        ] {
            let response = post_form(
                app(&db),
                &uri,
                &[("slot", "dinner"), ("amount", "1"), ("unit", "g")],
            )
            .await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        }
    }
    assert_unchanged(&db, "local", &entry).await;
}

#[tokio::test]
async fn another_users_entry_is_not_found() {
    let db = database().await;
    let alice = [("Remote-User", "alice")];
    let bob = [("Remote-User", "bob")];
    let flour = insert_food(&db, "Vetemjöl", FLOUR).await;
    let response = post_form_with(
        forward_app(&db, None),
        &format!("/log/{MONDAY}/foods"),
        &alice,
        &[
            ("slot", "lunch"),
            ("food_id", &flour.get().to_string()),
            ("amount", "100"),
            ("unit", "g"),
        ],
    )
    .await;
    assert_redirects_to(&response, &format!("/log/{MONDAY}#lunch"));
    let food = only_entry(&db, "alice").await;
    let estimate = log_sandwich(&db, "carol").await;

    for (owner, entry, fields) in [
        (
            "alice",
            &food,
            vec![("slot", "dinner"), ("amount", "200"), ("unit", "g")],
        ),
        (
            "carol",
            &estimate,
            vec![
                ("slot", "dinner"),
                ("label", "Soppa"),
                ("kcal", "300"),
                ("protein", "9"),
            ],
        ),
    ] {
        let id = entry.id.get();
        for uri in [edit_uri(id), preview_uri(id, "200", "g")] {
            let response = send(forward_app(&db, None), request_as(&uri, &bob)).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        }
        for (uri, fields) in [(save_uri(id), fields.as_slice()), (delete_uri(id), &[])] {
            let response = post_form_with(forward_app(&db, None), &uri, &bob, fields).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        }
        assert_unchanged(&db, owner, entry).await;
    }

    // A form the server can't parse is a 404 too, and the owner gets the
    // form error.
    let unparsable = |username: &str| {
        Request::post(save_uri(food.id.get()))
            .header(header::CONTENT_TYPE, "text/plain")
            .header("Remote-User", username)
            .body(Body::from("slot=dinner"))
            .unwrap()
    };

    let response = send(forward_app(&db, None), unparsable("bob")).await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);

    let response = send(forward_app(&db, None), unparsable("alice")).await;

    assert_eq!(response.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_unchanged(&db, "alice", &food).await;

    // The owner can still edit their own entry.
    let response = send(
        forward_app(&db, None),
        request_as(&edit_uri(food.id.get()), &alice),
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_amount(&response, "100", &BUILT_IN, "g", Some(flour));
}
