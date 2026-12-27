//! The app shell: health checks, request logs, the nav and layout, the current
//! section, the db-status fragment, static assets and favicons, and error pages.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use recipe_db::SqlitePool;

use crate::foods::list::recipe_using;
use crate::support::{
    CURRENT_PAGE, app, assert_current_section, assert_fragment, assert_full_page, assert_in_order,
    assert_lacks, capture_logs, database, get, get_image, header, htmx_request, insert_food, send,
    take_logs,
};

#[tokio::test]
async fn healthz_returns_ok_when_database_answers() {
    let db = database().await;

    let response = get(app(&db), "/healthz").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body, "ok");
}

#[tokio::test]
async fn healthz_returns_503_when_database_is_unavailable() {
    let db = database().await;
    db.close().await;

    let response = get(app(&db), "/healthz").await;

    assert_eq!(response.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.body, "database unavailable");
}

#[tokio::test]
async fn healthz_is_left_out_of_info_request_logs() {
    let db = database().await;
    capture_logs();

    let response = get(app(&db), "/healthz").await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(take_logs(), "");

    let response = get(app(&db), "/").await;
    assert_eq!(response.status, StatusCode::OK);
    let output = take_logs();
    assert!(output.contains("finished processing request"), "{output}");
}

#[tokio::test]
async fn failed_health_check_is_still_logged() {
    let db = database().await;
    db.close().await;
    capture_logs();

    let response = get(app(&db), "/healthz").await;

    assert_eq!(response.status, StatusCode::SERVICE_UNAVAILABLE);
    let output = take_logs();
    assert!(output.contains("WARN"), "{output}");
    assert!(output.contains("health check failed"), "{output}");
}

#[tokio::test]
async fn home_page_uses_layout_and_shows_version() {
    let db = database().await;

    let response = get(app(&db), "/").await;

    assert_eq!(response.status, StatusCode::OK);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_full_page(&response);
    assert!(
        response.body.contains(r#"hx-get="/fragments/db-status""#),
        "{}",
        response.body
    );
}

#[tokio::test]
async fn nav_links_to_recipes() {
    let db = database().await;

    let response = get(app(&db), "/").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            r#"<ul class="nav-links">"#,
            r#"<a href="/recipes"><svg class="nav-icon""#,
            "<span>Recipes</span></a>",
        ],
    );
}

#[tokio::test]
async fn nav_links_to_foods_after_recipes() {
    let db = database().await;

    let response = get(app(&db), "/").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            r#"<a href="/recipes"><svg class="nav-icon""#,
            r#"<a href="/foods"><svg class="nav-icon""#,
            "<span>Foods</span></a>",
        ],
    );
}

#[tokio::test]
async fn nav_links_to_weight_after_foods() {
    let db = database().await;

    let response = get(app(&db), "/").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            r#"<a href="/foods"><svg class="nav-icon""#,
            r#"<a href="/weight"><svg class="nav-icon""#,
            "<span>Weight</span></a>",
        ],
    );
    // Only Log and Plan are still to come.
    assert_eq!(
        response
            .body
            .matches(r#"aria-disabled="true" title="Coming soon""#)
            .count(),
        2
    );
}

#[tokio::test]
async fn brand_shows_the_bowl_and_the_name_linking_home() {
    let db = database().await;

    let response = get(app(&db), "/").await;

    assert_in_order(
        &response,
        &[
            r#"<a href="/" class="brand"><svg class="logo-mark""#,
            r#"<span class="brand-name">Recipe app</span></a>"#,
        ],
    );
}

#[tokio::test]
async fn recipe_pages_mark_recipes_as_the_current_section() {
    let db = database().await;
    let food = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    let id = recipe_using(&db, "Pasta", food).await;

    for uri in [
        "/recipes".to_owned(),
        format!("/recipes/{id}"),
        format!("/recipes/{id}/ingredients"),
        "/recipes/new".to_owned(),
        format!("/recipes/{id}/edit"),
        "/recipes/import".to_owned(),
        format!("/recipes/{id}/image/edit"),
        "/recipes/archived".to_owned(),
    ] {
        let response = get(app(&db), &uri).await;

        assert_current_section(&response, "/recipes");
    }
}

#[tokio::test]
async fn food_pages_mark_foods_as_the_current_section() {
    let db = database().await;
    let food = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;

    for uri in [
        "/foods".to_owned(),
        format!("/foods/{}", food.get()),
        "/foods/new".to_owned(),
    ] {
        let response = get(app(&db), &uri).await;

        assert_current_section(&response, "/foods");
    }
}

#[tokio::test]
async fn home_and_error_pages_mark_no_section() {
    let db = database().await;

    let home = get(app(&db), "/").await;
    let missing = get(app(&db), "/no-such-page").await;

    assert_eq!(home.status, StatusCode::OK);
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    for response in [home, missing] {
        assert_full_page(&response);
        assert_lacks(&response, CURRENT_PAGE);
    }
}

#[tokio::test]
async fn db_status_fragment_shows_sqlite_version_and_migrations() {
    let db = database().await;
    let version = recipe_db::sqlite_version(&db).await.unwrap();
    let migrations = recipe_db::applied_migrations(&db).await.unwrap();
    assert!(migrations > 0);

    let response = get(app(&db), "/fragments/db-status").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert!(
        response.body.contains(&format!("<dd>{version}</dd>")),
        "{}",
        response.body
    );
    assert!(
        response.body.contains(&format!("<dd>{migrations}</dd>")),
        "{}",
        response.body
    );
}

#[tokio::test]
async fn static_asset_has_content_type_and_etag() {
    let db = database().await;

    let response = get(app(&db), "/static/htmx.min.js").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        header(&response, &header::CONTENT_TYPE),
        "text/javascript; charset=utf-8"
    );
    assert_eq!(header(&response, &header::CACHE_CONTROL), "no-cache");
    assert!(
        response.body == include_str!("../../static/htmx.min.js"),
        "body differs from static/htmx.min.js"
    );
    let etag = header(&response, &header::ETAG).to_owned();

    let request = Request::get("/static/htmx.min.js")
        .header(header::IF_NONE_MATCH, &etag)
        .body(Body::empty())
        .unwrap();
    let response = send(app(&db), request).await;

    assert_eq!(response.status, StatusCode::NOT_MODIFIED);
    assert_eq!(header(&response, &header::ETAG), etag);
    assert_eq!(response.body, "");
}

#[tokio::test]
async fn recipe_script_is_served_as_javascript() {
    let db = database().await;

    let response = get(app(&db), "/static/recipe.js").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        header(&response, &header::CONTENT_TYPE),
        "text/javascript; charset=utf-8"
    );
    assert!(
        response.body == include_str!("../../static/recipe.js"),
        "body differs from static/recipe.js"
    );
}

#[tokio::test]
async fn unknown_static_asset_returns_404() {
    let db = database().await;

    let response = get(app(&db), "/static/missing.js").await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn favicon_svg_is_served_as_svg() {
    let db = database().await;

    let response = get(app(&db), "/static/favicon.svg").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(header(&response, &header::CONTENT_TYPE), "image/svg+xml");
    assert!(
        response.body == include_str!("../../static/favicon.svg"),
        "body differs from static/favicon.svg"
    );
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

#[tokio::test]
async fn touch_icon_is_served_as_png() {
    let db = database().await;

    let response = get_image(app(&db), "/static/apple-touch-icon.png", None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CONTENT_TYPE), "image/png");
    assert!(response.body.starts_with(PNG_SIGNATURE));
    assert!(response.body == include_bytes!("../../static/apple-touch-icon.png"));
}

#[tokio::test]
async fn favicon_ico_is_served_at_the_root_with_an_etag() {
    let db = database().await;

    let response = get_image(app(&db), "/favicon.ico", None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CONTENT_TYPE), "image/x-icon");
    assert_eq!(response.header(&header::CACHE_CONTROL), "no-cache");
    assert!(response.body == include_bytes!("../../static/favicon.ico"));
    // An ICONDIR with one image, which is a PNG starting at byte 22.
    assert!(response.body.starts_with(&[0, 0, 1, 0, 1, 0]));
    assert!(response.body[22..].starts_with(PNG_SIGNATURE));
    let etag = response.header(&header::ETAG).to_owned();

    let response = get_image(app(&db), "/favicon.ico", Some(&etag)).await;

    assert_eq!(response.status, StatusCode::NOT_MODIFIED);
    assert_eq!(response.header(&header::ETAG), etag);
    assert_eq!(response.body, Vec::<u8>::new());
}

#[tokio::test]
async fn unknown_path_returns_404_page() {
    let db = database().await;

    let response = get(app(&db), "/no/such/page").await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_full_page(&response);
    assert!(
        response.body.contains("<h2>404 Not Found</h2>"),
        "{}",
        response.body
    );
}

/// Makes `/fragments/db-status` fail with a server error: the query for the
/// number of applied migrations needs `_sqlx_migrations`.
async fn broken_database() -> SqlitePool {
    let db = database().await;
    sqlx::query("DROP TABLE _sqlx_migrations")
        .execute(&db)
        .await
        .unwrap();
    db
}

#[tokio::test]
async fn server_error_without_htmx_returns_error_page() {
    let db = broken_database().await;

    let response = get(app(&db), "/fragments/db-status").await;

    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_full_page(&response);
    assert!(
        response.body.contains("<h2>500 Internal Server Error</h2>"),
        "{}",
        response.body
    );
}

#[tokio::test]
async fn server_error_for_partial_htmx_request_returns_fragment() {
    let db = broken_database().await;

    for request_type in [None, Some("partial")] {
        let response = send(app(&db), htmx_request("/fragments/db-status", request_type)).await;

        assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
        assert_fragment(&response);
        assert!(
            response.body.contains(r#"role="alert""#),
            "{}",
            response.body
        );
        assert!(
            response.body.contains("<h2>500 Internal Server Error</h2>"),
            "{}",
            response.body
        );
    }
}

#[tokio::test]
async fn server_error_for_full_htmx_request_returns_error_page() {
    let db = broken_database().await;

    let response = send(app(&db), htmx_request("/fragments/db-status", Some("full"))).await;

    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_full_page(&response);
    assert!(
        response.body.contains("<h2>500 Internal Server Error</h2>"),
        "{}",
        response.body
    );
}
