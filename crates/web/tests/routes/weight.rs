//! Weight log: logging, the history, editing and deleting entries, and
//! entries per user.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use recipe_db::SqlitePool;
use recipe_domain::measurement::{Measurement, MeasurementId};

use crate::support::{
    CURRENT_PAGE, TestResponse, app, assert_contains, assert_current_section, assert_full_page,
    assert_in_order, assert_lacks, assert_unauthorized_message, database, forward_app, get, header,
    post_form, post_form_with, request_as, send, today,
};

/// Stores a measurement for `username`, as the weight page would.
async fn measure(
    db: &SqlitePool,
    username: &str,
    measured_on: &str,
    weight_kg: Option<f64>,
    waist_cm: Option<f64>,
) -> i64 {
    let measurement = Measurement::new(weight_kg, waist_cm).unwrap();
    recipe_db::create_measurement(db, username, measured_on.parse().unwrap(), &measurement)
        .await
        .unwrap()
        .get()
}

/// The user's stored entries, newest first, as (date, weight, waist).
async fn measurements(db: &SqlitePool, username: &str) -> Vec<(String, Option<f64>, Option<f64>)> {
    recipe_db::list_measurements(db, username)
        .await
        .unwrap()
        .into_iter()
        .map(|stored| {
            (
                stored.measured_on.to_string(),
                stored.measurement.weight_kg(),
                stored.measurement.waist_cm(),
            )
        })
        .collect()
}

async fn assert_no_measurements(db: &SqlitePool, username: &str) {
    let measurements = measurements(db, username).await;
    assert_eq!(measurements.len(), 0, "{measurements:?}");
}

/// The weight form's date field with `value`, and today as its `max`.
fn measured_on_field(value: &str, invalid: bool) -> String {
    let invalid = if invalid {
        r#" aria-invalid="true" aria-describedby="measured_on-error""#
    } else {
        ""
    };
    format!(
        r#"<input id="measured_on" name="measured_on" type="date" max="{}" value="{value}" required{invalid}>"#,
        today()
    )
}

/// A value field of the weight form. `described_by` is the id of the
/// message it points to when it is marked invalid.
fn measure_field(name: &str, value: &str, described_by: Option<&str>) -> String {
    let invalid = described_by
        .map_or_default(|id| format!(r#" aria-invalid="true" aria-describedby="{id}-error""#));
    format!(
        r#"<input id="{name}" name="{name}" type="text" inputmode="decimal" autocomplete="off" value="{value}"{invalid}>"#
    )
}

const WEIGHT_FORM_INVALID: &str = r#"<p class="form-errors" role="alert">The entry wasn't saved. Fix the fields marked below.</p>"#;
const NO_ENTRIES: &str = r#"<p class="weight-empty">No entries yet.</p>"#;

/// A row of the weight history, with the cells of weight and waist, up to
/// its actions, which follow right after.
fn history_row(date: &str, weight: &str, waist: &str) -> String {
    format!(
        "<tr>\n        <td><time datetime=\"{date}\">{date}</time></td>\n        <td>{weight}</td>\n        <td>{waist}</td>\n        "
    )
}

/// The actions of a history row: the entry's Edit link and Delete button.
fn history_actions(id: i64) -> String {
    format!(
        "<td class=\"weight-actions\">\n          <a href=\"/weight/{id}/edit\">Edit</a>\n          <form method=\"post\" action=\"/weight/{id}/delete\">\n            <button type=\"submit\" class=\"secondary outline\">Delete</button>\n          </form>\n        </td>"
    )
}

fn with_change(value: &str, change: &str) -> String {
    format!(r#"{value} <small class="weight-change">{change}</small>"#)
}

#[tokio::test]
async fn weight_page_has_the_form_with_today_and_no_entries() {
    let db = database().await;

    let response = get(app(&db), "/weight").await;

    assert_current_section(&response, "/weight");
    assert_contains(&response, "<title>Weight – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            "<h1>Weight</h1>",
            r#"<form method="post" action="/weight" class="weight-form">"#,
            r#"<label for="measured_on">Date</label>"#,
            &measured_on_field(&today().to_string(), false),
            r#"<label for="weight">Weight (kg)</label>"#,
            &measure_field("weight", "", None),
            r#"<label for="waist">Waist (cm)</label>"#,
            &measure_field("waist", "", None),
            r#"<button type="submit">Log</button>"#,
            "</form>",
            "<h2>History</h2>",
            NO_ENTRIES,
        ],
    );
    assert_lacks(&response, WEIGHT_FORM_INVALID);
    assert_lacks(&response, "<table>");
    assert_lacks(&response, "<small id=");
}

#[tokio::test]
async fn weight_history_lists_entries_newest_first_with_their_changes() {
    let db = database().await;
    let first = measure(&db, "local", "2025-03-01", Some(82.3), Some(91.0)).await;
    let fourth = measure(&db, "local", "2025-03-04", Some(81.9), None).await;
    let second = measure(&db, "local", "2025-03-02", None, Some(91.5)).await;
    let third = measure(&db, "local", "2025-03-03", Some(82.3), Some(91.5)).await;

    let response = get(app(&db), "/weight").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_lacks(&response, NO_ENTRIES);
    assert_in_order(
        &response,
        &[
            r#"<th scope="col">Date</th>"#,
            r#"<th scope="col">Weight</th>"#,
            r#"<th scope="col">Waist</th>"#,
            r#"<th scope="col"><span class="visually-hidden">Actions</span></th>"#,
            &history_row("2025-03-04", &with_change("81.9 kg", "−0.4"), "–"),
            &history_actions(fourth),
            &history_row(
                "2025-03-03",
                &with_change("82.3 kg", "±0.0"),
                &with_change("91.5 cm", "±0.0"),
            ),
            &history_actions(third),
            &history_row("2025-03-02", "–", &with_change("91.5 cm", "+0.5")),
            &history_actions(second),
            &history_row("2025-03-01", "82.3 kg", "91.0 cm"),
            &history_actions(first),
        ],
    );
}

#[tokio::test]
async fn logging_stores_the_entry_and_redirects_to_the_weight_page() {
    let db = database().await;
    let today = today().to_string();

    let response = post_form(
        app(&db),
        "/weight",
        &[
            ("measured_on", &today),
            ("weight", " 82,46 "),
            ("waist", ""),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), "/weight");
    assert_eq!(
        measurements(&db, "local").await,
        [(today.clone(), Some(82.5), None)]
    );
    let page = get(app(&db), "/weight").await;
    assert_contains(&page, &history_row(&today, "82.5 kg", "–"));
}

#[tokio::test]
async fn logging_only_a_waist_on_a_past_date_is_allowed() {
    let db = database().await;

    let response = post_form(
        app(&db),
        "/weight",
        &[
            ("measured_on", "2025-06-01"),
            ("weight", ""),
            ("waist", "91.5"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-06-01".to_owned(), None, Some(91.5))]
    );
}

#[tokio::test]
async fn logging_invalid_fields_shows_the_page_again_with_a_message() {
    let db = database().await;
    measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let today = today().to_string();
    let tomorrow = self::today().tomorrow().unwrap().to_string();

    for (measured_on, weight, waist, field, message) in [
        ("", "82", "", "measured_on", "Enter the day you measured."),
        (
            "24/12/2026",
            "82",
            "",
            "measured_on",
            "Enter a date such as 2026-12-24.",
        ),
        (
            tomorrow.as_str(),
            "82",
            "",
            "measured_on",
            "The date can't be in the future.",
        ),
        (&today, "abc", "", "weight", "Enter a number, such as 82.5."),
        (&today, "inf", "", "weight", "Enter a number, such as 82.5."),
        (
            &today,
            "19.94",
            "",
            "weight",
            "Enter a weight from 20 to 400 kg.",
        ),
        (
            &today,
            "400.05",
            "",
            "weight",
            "Enter a weight from 20 to 400 kg.",
        ),
        (&today, "", "9l", "waist", "Enter a number, such as 91.5."),
        (
            &today,
            "",
            "29,9",
            "waist",
            "Enter a waist measurement from 30 to 300 cm.",
        ),
        (
            &today,
            "",
            "301",
            "waist",
            "Enter a waist measurement from 30 to 300 cm.",
        ),
        (
            &today,
            " ",
            "",
            "values",
            "Enter a weight or a waist measurement.",
        ),
    ] {
        let response = post_form(
            app(&db),
            "/weight",
            &[
                ("measured_on", measured_on),
                ("weight", weight),
                ("waist", waist),
            ],
        )
        .await;

        let case = format!("{measured_on:?} {weight:?} {waist:?}");
        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{case}");
        assert_current_section_of_invalid(&response);
        assert_contains(&response, WEIGHT_FORM_INVALID);
        // Everything typed is kept, the invalid field is marked, and the
        // history is still shown.
        let described_by = |name: &'static str| match field {
            "values" => Some("values"),
            _ => (field == name).then_some(name),
        };
        assert_in_order(
            &response,
            &[
                &measured_on_field(measured_on, field == "measured_on"),
                &measure_field("weight", weight, described_by("weight")),
                &measure_field("waist", waist, described_by("waist")),
                &history_row("2025-03-01", "82.0 kg", "–"),
            ],
        );
        let message = message.replace('\'', "&#39;");
        assert_contains(
            &response,
            &format!(r#"<small id="{field}-error">{message}</small>"#),
        );
        assert_eq!(response.body.matches("<small id=").count(), 1, "{case}");
    }

    assert_eq!(measurements(&db, "local").await.len(), 1);
}

/// Asserts that a 422 page is the full page with the Weight tab current.
#[track_caller]
fn assert_current_section_of_invalid(response: &TestResponse) {
    assert_full_page(response);
    assert_eq!(response.body.matches(CURRENT_PAGE).count(), 1);
    assert_contains(response, &format!(r#"<a href="/weight" {CURRENT_PAGE}>"#));
}

#[tokio::test]
async fn logging_a_bad_weight_never_saves_the_waist_alone() {
    let db = database().await;
    let today = today().to_string();

    let response = post_form(
        app(&db),
        "/weight",
        &[
            ("measured_on", &today),
            ("weight", "abc"),
            ("waist", "91.5"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(
        &response,
        r#"<small id="weight-error">Enter a number, such as 82.5.</small>"#,
    );
    assert_contains(&response, &measure_field("waist", "91.5", None));
    assert_no_measurements(&db, "local").await;
}

#[tokio::test]
async fn logging_several_invalid_fields_shows_a_message_for_each() {
    let db = database().await;

    let response = post_form(
        app(&db),
        "/weight",
        &[("measured_on", ""), ("weight", "500"), ("waist", "x")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            r#"<small id="measured_on-error">Enter the day you measured.</small>"#,
            r#"<small id="weight-error">Enter a weight from 20 to 400 kg.</small>"#,
            r#"<small id="waist-error">Enter a number, such as 91.5.</small>"#,
        ],
    );
    assert_lacks(&response, "values-error");
}

#[tokio::test]
async fn logging_on_a_date_with_an_entry_links_to_it_and_changes_nothing() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), None).await;

    let response = post_form(
        app(&db),
        "/weight",
        &[
            ("measured_on", " 2025-03-01 "),
            ("weight", ""),
            ("waist", "91.5"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, WEIGHT_FORM_INVALID);
    assert_in_order(
        &response,
        &[
            &measured_on_field(" 2025-03-01 ", true),
            &format!(
                r#"<small id="measured_on-error">You already logged on 2025-03-01. <a href="/weight/{id}/edit">Edit that entry</a></small>"#
            ),
            &measure_field("weight", "", None),
            &measure_field("waist", "91.5", None),
        ],
    );
    assert_eq!(response.body.matches("<small id=").count(), 1);
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), None)]
    );
}

#[tokio::test]
async fn weight_post_that_isnt_a_form_returns_the_rejection_and_saves_nothing() {
    let db = database().await;
    let request = Request::post("/weight")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"weight":"82"}"#))
        .unwrap();

    let response = send(app(&db), request).await;

    assert_eq!(response.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_no_measurements(&db, "local").await;
}

#[tokio::test]
async fn weight_entries_belong_to_the_signed_in_user() {
    let db = database().await;
    let alice = [("Remote-User", "alice")];
    let bob = [("Remote-User", "bob")];
    measure(&db, "bob", "2025-03-01", Some(95.0), None).await;

    // Another user's entry on the same date doesn't block alice.
    let response = post_form_with(
        forward_app(&db, None),
        "/weight",
        &alice,
        &[
            ("measured_on", "2025-03-01"),
            ("weight", "60"),
            ("waist", ""),
        ],
    )
    .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);

    let page = send(forward_app(&db, None), request_as("/weight", &alice)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_contains(&page, &history_row("2025-03-01", "60.0 kg", "–"));
    assert_lacks(&page, "95.0 kg");

    let page = send(forward_app(&db, None), request_as("/weight", &bob)).await;
    assert_contains(&page, &history_row("2025-03-01", "95.0 kg", "–"));
    assert_lacks(&page, "60.0 kg");

    assert_eq!(
        measurements(&db, "alice").await,
        [("2025-03-01".to_owned(), Some(60.0), None)]
    );
    assert_no_measurements(&db, "local").await;
}

#[tokio::test]
async fn weight_page_needs_a_user_in_forward_auth() {
    let db = database().await;

    let page = get(forward_app(&db, None), "/weight").await;
    let log = post_form(
        forward_app(&db, None),
        "/weight",
        &[("measured_on", "2025-03-01"), ("weight", "82")],
    )
    .await;

    assert_unauthorized_message(&page);
    assert_eq!(log.status, StatusCode::UNAUTHORIZED);
    assert_no_measurements(&db, "").await;
}

#[tokio::test]
async fn weight_edit_page_has_the_entry_prefilled() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), None).await;

    let response = get(app(&db), &format!("/weight/{id}/edit")).await;

    assert_current_section(&response, "/weight");
    assert_contains(&response, "<title>Edit entry – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            "<h1>Edit entry</h1>",
            &format!(r#"<form method="post" action="/weight/{id}" class="weight-form">"#),
            r#"<label for="measured_on">Date</label>"#,
            &measured_on_field("2025-03-01", false),
            r#"<label for="weight">Weight (kg)</label>"#,
            &measure_field("weight", "82.0", None),
            r#"<label for="waist">Waist (cm)</label>"#,
            &measure_field("waist", "", None),
            r#"<button type="submit">Save</button>"#,
            r#"<a href="/weight" role="button" class="secondary outline">Cancel</a>"#,
            "</form>",
        ],
    );
    assert_lacks(&response, WEIGHT_FORM_INVALID);
    assert_lacks(&response, "<small id=");
    assert_lacks(&response, "<h2>History</h2>");
}

#[tokio::test]
async fn saving_an_entry_keeps_or_clears_each_value() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), Some(91.5)).await;

    // The prefilled values saved as they are keep the entry as it was.
    let response = post_form(
        app(&db),
        &format!("/weight/{id}"),
        &[
            ("measured_on", "2025-03-01"),
            ("weight", "82.0"),
            ("waist", "91.5"),
        ],
    )
    .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), "/weight");
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), Some(91.5))]
    );

    // An emptied value is removed, and the date can move.
    let response = post_form(
        app(&db),
        &format!("/weight/{id}"),
        &[
            ("measured_on", "2025-03-02"),
            ("weight", "81,46"),
            ("waist", " "),
        ],
    )
    .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-02".to_owned(), Some(81.5), None)]
    );
    let page = get(app(&db), "/weight").await;
    assert_in_order(
        &page,
        &[
            &history_row("2025-03-02", "81.5 kg", "–"),
            &history_actions(id),
        ],
    );
}

#[tokio::test]
async fn saving_an_entry_without_values_asks_for_one_and_changes_nothing() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), Some(91.5)).await;

    let response = post_form(
        app(&db),
        &format!("/weight/{id}"),
        &[("measured_on", "2025-03-01"), ("weight", ""), ("waist", "")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_current_section_of_invalid(&response);
    assert_in_order(
        &response,
        &[
            "<h1>Edit entry</h1>",
            WEIGHT_FORM_INVALID,
            &format!(r#"<form method="post" action="/weight/{id}" class="weight-form">"#),
            &measured_on_field("2025-03-01", false),
            &measure_field("weight", "", Some("values")),
            &measure_field("waist", "", Some("values")),
            r#"<small id="values-error">Enter a weight or a waist measurement.</small>"#,
            r#"<button type="submit">Save</button>"#,
        ],
    );
    assert_eq!(response.body.matches("<small id=").count(), 1);
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), Some(91.5))]
    );
}

#[tokio::test]
async fn saving_an_entry_with_invalid_fields_shows_a_message_for_each() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let tomorrow = today().tomorrow().unwrap().to_string();

    let response = post_form(
        app(&db),
        &format!("/weight/{id}"),
        &[
            ("measured_on", &tomorrow),
            ("weight", "abc"),
            ("waist", "301"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            &measured_on_field(&tomorrow, true),
            "<small id=\"measured_on-error\">The date can&#39;t be in the future.</small>",
            &measure_field("weight", "abc", Some("weight")),
            r#"<small id="weight-error">Enter a number, such as 82.5.</small>"#,
            &measure_field("waist", "301", Some("waist")),
            r#"<small id="waist-error">Enter a waist measurement from 30 to 300 cm.</small>"#,
        ],
    );
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), None)]
    );
}

#[tokio::test]
async fn saving_an_entry_on_a_date_with_another_entry_links_to_it() {
    let db = database().await;
    let other = measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let id = measure(&db, "local", "2025-03-02", None, Some(91.5)).await;

    let response = post_form(
        app(&db),
        &format!("/weight/{id}"),
        &[
            ("measured_on", "2025-03-01"),
            ("weight", ""),
            ("waist", "91.0"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_current_section_of_invalid(&response);
    assert_in_order(
        &response,
        &[
            WEIGHT_FORM_INVALID,
            &format!(r#"<form method="post" action="/weight/{id}" class="weight-form">"#),
            &measured_on_field("2025-03-01", true),
            &format!(
                r#"<small id="measured_on-error">You already logged on 2025-03-01. <a href="/weight/{other}/edit">Edit that entry</a></small>"#
            ),
            &measure_field("weight", "", None),
            &measure_field("waist", "91.0", None),
        ],
    );
    assert_eq!(response.body.matches("<small id=").count(), 1);
    assert_eq!(
        measurements(&db, "local").await,
        [
            ("2025-03-02".to_owned(), None, Some(91.5)),
            ("2025-03-01".to_owned(), Some(82.0), None),
        ]
    );
}

#[tokio::test]
async fn weight_post_to_an_entry_that_isnt_a_form_returns_the_rejection() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let request = Request::post(format!("/weight/{id}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"weight":"83"}"#))
        .unwrap();

    let response = send(app(&db), request).await;

    assert_eq!(response.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), None)]
    );
}

#[tokio::test]
async fn deleting_an_entry_removes_it_and_redirects_to_the_weight_page() {
    let db = database().await;
    let kept = measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let id = measure(&db, "local", "2025-03-02", Some(81.5), None).await;

    let response = post_form(app(&db), &format!("/weight/{id}/delete"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), "/weight");
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), None)]
    );
    let page = get(app(&db), "/weight").await;
    assert_contains(&page, &history_actions(kept));
    assert_lacks(&page, &format!("/weight/{id}/"));
    assert_lacks(&page, "2025-03-02");
}

#[tokio::test]
async fn unknown_weight_entries_are_not_found() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let deleted = measure(&db, "local", "2025-03-02", Some(81.5), None).await;
    recipe_db::delete_measurement(&db, "local", MeasurementId::new(deleted))
        .await
        .unwrap();

    for path in [
        deleted.to_string(),
        "999".to_owned(),
        format!("0{id}"),
        format!("+{id}"),
        "abc".to_owned(),
    ] {
        let edit = get(app(&db), &format!("/weight/{path}/edit")).await;
        let update = post_form(
            app(&db),
            &format!("/weight/{path}"),
            &[("measured_on", "2025-03-03"), ("weight", "80")],
        )
        .await;
        let invalid = post_form(
            app(&db),
            &format!("/weight/{path}"),
            &[("measured_on", "2025-03-03"), ("weight", "")],
        )
        .await;
        let delete = post_form(app(&db), &format!("/weight/{path}/delete"), &[]).await;

        for response in [edit, update, invalid, delete] {
            assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
            assert_full_page(&response);
        }
    }
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), None)]
    );
}

#[tokio::test]
async fn another_users_weight_entry_is_not_found() {
    let db = database().await;
    let alice = [("Remote-User", "alice")];
    let bobs = measure(&db, "bob", "2025-03-01", Some(95.0), None).await;
    measure(&db, "alice", "2025-03-02", Some(60.0), None).await;

    let edit = send(
        forward_app(&db, None),
        request_as(&format!("/weight/{bobs}/edit"), &alice),
    )
    .await;
    // Even to a date alice has logged on, the entry is not found, never a
    // duplicate.
    let update = post_form_with(
        forward_app(&db, None),
        &format!("/weight/{bobs}"),
        &alice,
        &[
            ("measured_on", "2025-03-02"),
            ("weight", "61"),
            ("waist", ""),
        ],
    )
    .await;
    let invalid = post_form_with(
        forward_app(&db, None),
        &format!("/weight/{bobs}"),
        &alice,
        &[("measured_on", "2025-03-01"), ("weight", ""), ("waist", "")],
    )
    .await;
    let delete = post_form_with(
        forward_app(&db, None),
        &format!("/weight/{bobs}/delete"),
        &alice,
        &[],
    )
    .await;

    for response in [edit, update, invalid, delete] {
        assert_eq!(response.status, StatusCode::NOT_FOUND);
        assert_full_page(&response);
        assert_lacks(&response, "95.0");
    }
    assert_eq!(
        measurements(&db, "bob").await,
        [("2025-03-01".to_owned(), Some(95.0), None)]
    );
    assert_eq!(
        measurements(&db, "alice").await,
        [("2025-03-02".to_owned(), Some(60.0), None)]
    );

    // Bob can still edit and delete his own entry.
    let bob = [("Remote-User", "bob")];
    let edit = send(
        forward_app(&db, None),
        request_as(&format!("/weight/{bobs}/edit"), &bob),
    )
    .await;
    assert_eq!(edit.status, StatusCode::OK);
    assert_contains(&edit, &measure_field("weight", "95.0", None));
    let delete = post_form_with(
        forward_app(&db, None),
        &format!("/weight/{bobs}/delete"),
        &bob,
        &[],
    )
    .await;
    assert_eq!(delete.status, StatusCode::SEE_OTHER);
    assert_no_measurements(&db, "bob").await;
}
