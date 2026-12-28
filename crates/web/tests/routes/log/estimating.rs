//! Adding a quick estimate to the log: its form on the add page, and saving.

use axum::http::StatusCode;
use recipe_db::{EntryKind, SqlitePool};
use recipe_domain::log::Slot;

use super::adding::{assert_nothing_stored, slot_options, stored};
use super::{MONDAY, assert_redirects_to, entry_row};
use crate::support::{
    TestResponse, app, assert_contains, assert_full_page, assert_in_order, assert_lacks, database,
    forward_app, get, post_form, post_form_with, today,
};

fn estimates_uri() -> String {
    format!("/log/{MONDAY}/estimates")
}

/// The estimate form's slot list, with the slot `selected` selected.
#[track_caller]
fn assert_estimate_slot_selected(response: &TestResponse, selected: &str) {
    let options = slot_options(selected);
    let mut needles = vec![r#"<select id="estimate-slot" name="slot""#];
    needles.extend(options.iter().map(String::as_str));
    assert_in_order(response, &needles);
}

/// An estimate field, with its typed value, and whether it is marked
/// invalid.
fn field(id: &str, name: &str, value: &str, invalid: bool) -> String {
    let invalid = if invalid {
        format!(r#" aria-invalid="true" aria-describedby="{id}-error""#)
    } else {
        String::new()
    };
    let mode = if name == "label" {
        ""
    } else {
        r#" inputmode="decimal""#
    };
    format!(
        r#"<input id="{id}" name="{name}" type="text"{mode} autocomplete="off" value="{value}" required{invalid}>"#
    )
}

const NOT_ADDED: &str = r#"<p class="form-errors" role="alert">The estimate wasn't added. Fix the fields marked below.</p>"#;

#[tokio::test]
async fn add_page_has_the_estimate_form_with_the_slot_from_the_query() {
    let db = database().await;

    let response = get(app(&db), &format!("/log/{MONDAY}/add?slot=dinner")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            r#"<form method="post" action="/log/2025-03-03/foods">"#,
            r#"<select id="slot" name="slot">"#,
            "</form>",
            r#"<article class="log-add-estimate" id="estimate">"#,
            "<h2>Quick estimate</h2>",
            r#"<form method="post" action="/log/2025-03-03/estimates">"#,
            r#"<label for="estimate-label">Label</label>"#,
            &field("estimate-label", "label", "", false),
            r#"<label for="estimate-kcal">kcal</label>"#,
            &field("estimate-kcal", "kcal", "", false),
            r#"<label for="estimate-protein">Protein (g)</label>"#,
            &field("estimate-protein", "protein", "", false),
            r#"<label for="estimate-slot">Meal</label>"#,
            r#"<select id="estimate-slot" name="slot">"#,
            r#"<button type="submit">Add estimate</button>"#,
            "</form>",
        ],
    );
    assert_estimate_slot_selected(&response, "dinner");
    assert_lacks(&response, r#"role="alert""#);

    let response = get(app(&db), &format!("/log/{MONDAY}/add?slot=brunch")).await;

    assert_estimate_slot_selected(&response, "breakfast");
}

#[tokio::test]
async fn adding_an_estimate_stores_it_rounded_and_shows_it_on_the_day() {
    let db = database().await;

    for (slot, label, kcal, protein) in [
        ("snack", " Café sandwich ", "450,26", "20"),
        ("snack", "Kaffe", "2.4", "0"),
    ] {
        let response = post_form(
            app(&db),
            &estimates_uri(),
            &[
                ("slot", slot),
                ("label", label),
                ("kcal", kcal),
                ("protein", protein),
            ],
        )
        .await;

        assert_redirects_to(&response, &format!("/log/{MONDAY}#{slot}"));
    }

    let entries: Vec<_> = stored(&db, "local", MONDAY)
        .await
        .into_iter()
        .map(|entry| {
            assert!(matches!(entry.kind, EntryKind::Estimate), "{entry:?}");
            (entry.slot, entry.name, entry.kcal, entry.protein_g)
        })
        .collect();
    assert_eq!(
        entries,
        [
            (Slot::Snack, "Café sandwich".to_owned(), 450.3, 20.0),
            (Slot::Snack, "Kaffe".to_owned(), 2.4, 0.0),
        ]
    );
    let response = get(app(&db), &format!("/log/{MONDAY}")).await;

    assert_in_order(
        &response,
        &[
            r#"<article class="log-slot" id="snack">"#,
            "453 kcal · 20.0 g protein",
            &entry_row("Café sandwich", "450", "20.0"),
            &entry_row("Kaffe", "2", "0.0"),
        ],
    );
}

/// Posts the estimate to lunch and checks the 422: the typed values kept,
/// only the field `invalid` marked, with `message`, and nothing stored.
async fn assert_bad_field(
    db: &SqlitePool,
    (label, kcal, protein): (&str, &str, &str),
    invalid: &str,
    message: &str,
) {
    let response = post_form(
        app(db),
        &estimates_uri(),
        &[
            ("slot", "lunch"),
            ("label", label),
            ("kcal", kcal),
            ("protein", protein),
        ],
    )
    .await;

    let case = format!("{label:?} {kcal:?} {protein:?}");
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{case}");
    assert_full_page(&response);
    assert_contains(&response, r#"<a href="/log" aria-current="page">"#);
    let marked = |id: &str| id == invalid;
    assert_in_order(
        &response,
        &[
            NOT_ADDED,
            &field("estimate-label", "label", label, marked("estimate-label")),
            &field("estimate-kcal", "kcal", kcal, marked("estimate-kcal")),
            &field(
                "estimate-protein",
                "protein",
                protein,
                marked("estimate-protein"),
            ),
        ],
    );
    assert_contains(
        &response,
        &format!(r#"<small id="{invalid}-error">{message}</small>"#),
    );
    assert_eq!(
        response.body.matches(r#"aria-invalid="true""#).count(),
        1,
        "{case}"
    );
    assert_estimate_slot_selected(&response, "lunch");
    assert_lacks(&response, "The food wasn't added.");
    assert_nothing_stored(db, "local").await;
}

#[tokio::test]
async fn adding_an_estimate_with_a_bad_label_says_why() {
    let db = database().await;
    let empty = "Enter a label, such as Café sandwich.";

    for label in ["", "   "] {
        assert_bad_field(&db, (label, "450", "20"), "estimate-label", empty).await;
    }
    assert_bad_field(
        &db,
        (&"a".repeat(101), "450", "20"),
        "estimate-label",
        "Enter a label of at most 100 characters.",
    )
    .await;
}

#[tokio::test]
async fn adding_an_estimate_with_bad_kcal_says_why() {
    let db = database().await;

    for (kcal, message) in [
        ("", "Enter the kcal as a number, such as 450."),
        ("abc", "Enter the kcal as a number, such as 450."),
        ("inf", "Enter the kcal as a number, such as 450."),
        ("-0.1", "Enter kcal from 0 to 5000."),
        ("5000,06", "Enter kcal from 0 to 5000."),
    ] {
        assert_bad_field(&db, ("Mackan", kcal, "20"), "estimate-kcal", message).await;
    }
}

#[tokio::test]
async fn adding_an_estimate_with_bad_protein_says_why() {
    let db = database().await;

    for (protein, message) in [
        ("", "Enter the protein as a number, such as 20."),
        ("20 g", "Enter the protein as a number, such as 20."),
        ("-0.1", "Enter protein from 0 to 500 g."),
        ("500.1", "Enter protein from 0 to 500 g."),
    ] {
        assert_bad_field(&db, ("Mackan", "450", protein), "estimate-protein", message).await;
    }
}

#[tokio::test]
async fn adding_an_estimate_with_every_field_bad_marks_each_and_escapes_the_label() {
    let db = database().await;

    let response = post_form(
        app(&db),
        &estimates_uri(),
        &[
            ("slot", "brunch"),
            ("label", &format!("<b>{}</b>", "a".repeat(100))),
            ("kcal", "9999"),
            ("protein", "x"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    let label = format!("&#60;b&#62;{}&#60;/b&#62;", "a".repeat(100));
    assert_in_order(
        &response,
        &[
            NOT_ADDED,
            &field("estimate-label", "label", &label, true),
            r#"<small id="estimate-label-error">Enter a label of at most 100 characters.</small>"#,
            &field("estimate-kcal", "kcal", "9999", true),
            r#"<small id="estimate-kcal-error">Enter kcal from 0 to 5000.</small>"#,
            &field("estimate-protein", "protein", "x", true),
            r#"<small id="estimate-protein-error">Enter the protein as a number, such as 20.</small>"#,
            r#"<select id="estimate-slot" name="slot" aria-invalid="true" aria-describedby="estimate-slot-error">"#,
            r#"<small id="estimate-slot-error">Choose a meal.</small>"#,
        ],
    );
    assert_lacks(&response, "<b>");
    assert_nothing_stored(&db, "local").await;
}

#[tokio::test]
async fn adding_an_estimate_to_an_unknown_slot_marks_only_the_estimates_slot() {
    let db = database().await;

    for slot in ["", "brunch", "Snack"] {
        let response = post_form(
            app(&db),
            &estimates_uri(),
            &[
                ("slot", slot),
                ("label", "Mackan"),
                ("kcal", "300"),
                ("protein", "10"),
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
                r#"<select id="slot" name="slot">"#,
                NOT_ADDED,
                &field("estimate-label", "label", "Mackan", false),
                r#"<select id="estimate-slot" name="slot" aria-invalid="true" aria-describedby="estimate-slot-error">"#,
                r#"<small id="estimate-slot-error">Choose a meal.</small>"#,
            ],
        );
        assert_estimate_slot_selected(&response, "breakfast");
        assert_lacks(&response, r#"id="slot-error""#);
    }
    assert_nothing_stored(&db, "local").await;
}

#[tokio::test]
async fn adding_an_estimate_refuses_future_invalid_and_non_canonical_dates() {
    let db = database().await;

    for date in [
        "%202025-03-03".to_owned(),
        "20250303".to_owned(),
        "2026-02-30".to_owned(),
        today().tomorrow().unwrap().to_string(),
    ] {
        let uri = format!("/log/{date}/estimates");
        let response = post_form(
            app(&db),
            &uri,
            &[
                ("slot", "lunch"),
                ("label", "Mackan"),
                ("kcal", "300"),
                ("protein", "10"),
            ],
        )
        .await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
    }
    assert_nothing_stored(&db, "local").await;
}

#[tokio::test]
async fn adding_an_estimate_stores_it_for_the_signed_in_user() {
    let db = database().await;

    let response = post_form_with(
        forward_app(&db, None),
        &estimates_uri(),
        &[("Remote-User", "alice")],
        &[
            ("slot", "dinner"),
            ("label", "Pizza"),
            ("kcal", "800"),
            ("protein", "30"),
        ],
    )
    .await;

    assert_redirects_to(&response, &format!("/log/{MONDAY}#dinner"));
    assert_eq!(stored(&db, "alice", MONDAY).await.len(), 1);
    assert_nothing_stored(&db, "bob").await;
    assert_nothing_stored(&db, "local").await;
}
