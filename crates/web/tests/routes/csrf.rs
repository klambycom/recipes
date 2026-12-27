//! Cross-site request protection (ADR 0015): the 403 for cross-origin posts.

use axum::http::{StatusCode, header};
use recipe_db::SqlitePool;

use crate::support::{
    TestResponse, app, assert_fragment, assert_full_page, capture_logs, database, forward_app,
    header, post_form_with, request_as, send, take_logs,
};

fn assert_forbidden_message(response: &TestResponse) {
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert!(header(response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert!(
        response.body.contains("<h2>403 Forbidden</h2>"),
        "{}",
        response.body
    );
    assert!(
        response
            .body
            .contains("This request came from another site and was blocked."),
        "{}",
        response.body
    );
}

/// A valid new recipe.
const SOUP: &[(&str, &str)] = &[
    ("name", "Soup"),
    ("description", ""),
    ("servings", "4"),
    ("source_url", ""),
    ("prep_minutes", ""),
    ("cook_minutes", ""),
    ("total_minutes", ""),
    ("ingredients", "1 l water"),
    ("steps", "1. Boil."),
];

async fn assert_no_recipes(db: &SqlitePool) {
    let recipes = recipe_db::list_recipes(db).await.unwrap();
    assert_eq!(recipes.len(), 0, "{recipes:?}");
}

#[tokio::test]
async fn cross_site_post_returns_403_page() {
    let db = database().await;

    let response = post_form_with(
        app(&db),
        "/recipes",
        &[("Sec-Fetch-Site", "cross-site")],
        SOUP,
    )
    .await;

    assert_forbidden_message(&response);
    assert_full_page(&response);
    assert_no_recipes(&db).await;
}

#[tokio::test]
async fn cross_site_post_is_logged_once_at_warn_with_the_reason() {
    let db = database().await;
    capture_logs();

    let response = post_form_with(
        app(&db),
        "/recipes",
        &[("Sec-Fetch-Site", "cross-site")],
        SOUP,
    )
    .await;

    assert_eq!(response.status, StatusCode::FORBIDDEN);
    let logs = take_logs();
    let warnings: Vec<&str> = logs.lines().filter(|line| line.contains("WARN")).collect();
    assert_eq!(warnings.len(), 1, "{logs}");
    assert!(
        warnings[0].contains("cross-origin request rejected"),
        "{logs}"
    );
    assert!(warnings[0].contains("CrossOriginRequest"), "{logs}");
}

#[tokio::test]
async fn same_site_post_returns_403() {
    let db = database().await;

    let response = post_form_with(
        app(&db),
        "/recipes",
        &[("Sec-Fetch-Site", "same-site")],
        SOUP,
    )
    .await;

    assert_forbidden_message(&response);
    assert_no_recipes(&db).await;
}

#[tokio::test]
async fn cross_site_htmx_post_returns_403_fragment() {
    let db = database().await;

    let response = post_form_with(
        app(&db),
        "/recipes",
        &[("Sec-Fetch-Site", "cross-site"), ("HX-Request", "true")],
        SOUP,
    )
    .await;

    assert_forbidden_message(&response);
    assert_fragment(&response);
}

#[tokio::test]
async fn same_origin_and_direct_posts_pass() {
    let db = database().await;

    for value in ["same-origin", "none"] {
        let response =
            post_form_with(app(&db), "/recipes", &[("Sec-Fetch-Site", value)], SOUP).await;

        assert_eq!(response.status, StatusCode::SEE_OTHER, "{value}");
    }

    let recipes = recipe_db::list_recipes(&db).await.unwrap();
    assert_eq!(recipes.len(), 2, "{recipes:?}");
}

#[tokio::test]
async fn post_from_another_origin_without_fetch_metadata_returns_403() {
    let db = database().await;

    let response = post_form_with(
        app(&db),
        "/recipes",
        &[("Origin", "http://evil.example"), ("Host", "localhost")],
        SOUP,
    )
    .await;

    assert_forbidden_message(&response);
    assert_no_recipes(&db).await;
}

#[tokio::test]
async fn post_with_a_null_origin_without_fetch_metadata_returns_403() {
    let db = database().await;

    let response = post_form_with(
        app(&db),
        "/recipes",
        &[("Origin", "null"), ("Host", "localhost")],
        SOUP,
    )
    .await;

    assert_forbidden_message(&response);
    assert_no_recipes(&db).await;
}

#[tokio::test]
async fn post_from_the_same_origin_without_fetch_metadata_passes() {
    let db = database().await;

    let response = post_form_with(
        app(&db),
        "/recipes",
        &[("Origin", "http://localhost"), ("Host", "localhost")],
        SOUP,
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn cross_site_get_passes() {
    let db = database().await;

    let request = request_as("/recipes", &[("Sec-Fetch-Site", "cross-site")]);
    let response = send(app(&db), request).await;

    assert_eq!(response.status, StatusCode::OK);
}

#[tokio::test]
async fn cross_site_post_without_a_user_in_forward_auth_returns_403() {
    let db = database().await;

    let response = post_form_with(
        forward_app(&db, None),
        "/recipes",
        &[("Sec-Fetch-Site", "cross-site")],
        SOUP,
    )
    .await;

    assert_forbidden_message(&response);
}

#[tokio::test]
async fn cross_site_post_to_an_unknown_path_returns_403() {
    let db = database().await;

    let response = post_form_with(
        app(&db),
        "/no/such/page",
        &[("Sec-Fetch-Site", "cross-site")],
        SOUP,
    )
    .await;

    assert_forbidden_message(&response);
}
