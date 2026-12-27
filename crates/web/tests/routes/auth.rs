//! Forward auth: the 401 for requests without a user, open routes, and the
//! account line in the footer.

use axum::http::StatusCode;

use crate::support::{
    TestResponse, app, assert_fragment, assert_full_page, assert_unauthorized_message, database,
    forward_app, get, get_image, htmx_request, post_form, request_as, send,
};

#[tokio::test]
async fn forward_auth_without_a_user_returns_401_page() {
    let db = database().await;

    for uri in ["/", "/recipes", "/foods", "/no/such/page"] {
        let response = get(forward_app(&db, None), uri).await;

        assert_unauthorized_message(&response);
        assert_full_page(&response);
    }
}

#[tokio::test]
async fn forward_auth_without_a_user_returns_401_fragment_for_htmx() {
    let db = database().await;

    let response = send(
        forward_app(&db, None),
        htmx_request("/fragments/db-status", None),
    )
    .await;

    assert_unauthorized_message(&response);
    assert_fragment(&response);
}

#[tokio::test]
async fn forward_auth_rejects_posts_without_a_user() {
    let db = database().await;

    let response = post_form(forward_app(&db, None), "/recipes", &[("name", "Soup")]).await;

    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    let list = get(app(&db), "/recipes").await;
    assert!(!list.body.contains("Soup"), "{}", list.body);
}

#[tokio::test]
async fn forward_auth_with_an_empty_user_returns_401() {
    let db = database().await;

    for value in ["", "   "] {
        let request = request_as("/recipes", &[("Remote-User", value)]);
        let response = send(forward_app(&db, None), request).await;

        assert_unauthorized_message(&response);
    }
}

#[tokio::test]
async fn forward_auth_with_a_user_returns_the_page() {
    let db = database().await;

    let request = request_as(
        "/recipes",
        &[("Remote-User", "alice"), ("Remote-Name", "Alice")],
    );
    let response = send(forward_app(&db, None), request).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
}

#[tokio::test]
async fn forward_auth_with_a_user_still_returns_404_for_unknown_paths() {
    let db = database().await;

    let request = request_as("/no/such/page", &[("Remote-User", "alice")]);
    let response = send(forward_app(&db, None), request).await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert!(
        response.body.contains("<h2>404 Not Found</h2>"),
        "{}",
        response.body
    );
}

#[tokio::test]
async fn open_routes_need_no_user_in_forward_auth() {
    let db = database().await;

    for uri in ["/healthz", "/static/app.css", "/favicon.ico"] {
        let response = get_image(forward_app(&db, None), uri, None).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
    }
}

const LOGOUT_URL: &str = "https://auth.example.com/logout";

/// The page's `<footer>`, to check the account line in.
fn footer(response: &TestResponse) -> &str {
    let start = response
        .body
        .find("<footer")
        .unwrap_or_else(|| panic!("no footer: {}", response.body));
    &response.body[start..]
}

#[tokio::test]
async fn forward_auth_footer_shows_the_signed_in_user() {
    let db = database().await;

    for uri in [
        "/",
        "/recipes",
        "/recipes/archived",
        "/recipes/new",
        "/recipes/import",
        "/foods",
    ] {
        let request = request_as(uri, &[("Remote-User", "alice"), ("Remote-Name", "Alice")]);
        let response = send(forward_app(&db, None), request).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        let footer = footer(&response);
        assert!(footer.contains("Signed in as Alice"), "{uri}: {footer}");
        assert!(!footer.contains("Log out"), "{uri}: {footer}");
    }
}

#[tokio::test]
async fn forward_auth_footer_links_to_the_logout_url_when_set() {
    let db = database().await;

    let request = request_as("/recipes", &[("Remote-User", "alice")]);
    let response = send(forward_app(&db, Some(LOGOUT_URL)), request).await;

    let footer = footer(&response);
    assert!(
        footer.contains(r#"<a href="https://auth.example.com/logout">Log out</a>"#),
        "{footer}"
    );
}

#[tokio::test]
async fn forward_auth_footer_falls_back_to_the_username() {
    let db = database().await;

    let request = request_as("/recipes", &[("Remote-User", "alice")]);
    let response = send(forward_app(&db, None), request).await;

    assert!(
        footer(&response).contains("Signed in as alice"),
        "{}",
        response.body
    );
}

#[tokio::test]
async fn forward_auth_footer_escapes_the_name() {
    let db = database().await;

    let request = request_as(
        "/recipes",
        &[("Remote-User", "alice"), ("Remote-Name", "<b>Alice</b>")],
    );
    let response = send(forward_app(&db, None), request).await;

    let footer = footer(&response);
    assert!(
        footer.contains("Signed in as &#60;b&#62;Alice&#60;/b&#62;"),
        "{footer}"
    );
    assert!(!footer.contains("<b>"), "{footer}");
}

#[tokio::test]
async fn disabled_auth_footer_shows_no_account() {
    let db = database().await;

    let request = request_as("/recipes", &[("Remote-User", "alice")]);
    let response = send(app(&db), request).await;

    assert_eq!(response.status, StatusCode::OK);
    assert!(!response.body.contains("Signed in as"), "{}", response.body);
}

#[tokio::test]
async fn forward_auth_error_page_footer_shows_the_signed_in_user() {
    let db = database().await;

    let request = request_as("/no/such/page", &[("Remote-User", "alice")]);
    let response = send(forward_app(&db, Some(LOGOUT_URL)), request).await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_full_page(&response);
    let footer = footer(&response);
    assert!(footer.contains("Signed in as alice"), "{footer}");
    assert!(footer.contains("Log out"), "{footer}");
}

#[tokio::test]
async fn forward_auth_error_fragment_has_no_footer() {
    let db = database().await;

    let request = request_as(
        "/no/such/page",
        &[("Remote-User", "alice"), ("HX-Request", "true")],
    );
    let response = send(forward_app(&db, Some(LOGOUT_URL)), request).await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_fragment(&response);
    assert!(
        response.body.contains("<h2>404 Not Found</h2>"),
        "{}",
        response.body
    );
    assert!(!response.body.contains("<footer"), "{}", response.body);
    assert!(!response.body.contains("Signed in as"), "{}", response.body);
}

#[tokio::test]
async fn forward_auth_401_page_footer_shows_no_account() {
    let db = database().await;

    let response = get(forward_app(&db, Some(LOGOUT_URL)), "/recipes").await;

    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    let footer = footer(&response);
    assert!(!footer.contains("Signed in as"), "{footer}");
    assert!(!footer.contains("Log out"), "{footer}");
}

#[tokio::test]
async fn unknown_static_asset_returns_404_without_a_user_in_forward_auth() {
    let db = database().await;

    let response = get(forward_app(&db, None), "/static/missing.js").await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}
