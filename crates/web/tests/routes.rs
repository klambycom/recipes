use std::cell::RefCell;
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Once;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use recipe_db::SqlitePool;
use recipe_domain::food::{FoodId, FoodSource};
use recipe_domain::measurement::{Measurement, MeasurementId};
use recipe_domain::recipe::{
    Description, Grams, IngredientDraft, RecipeDraft, RecipeId, RecipeName, Servings, SourceUrl,
    Step, Times,
};
use recipe_domain::unit::{FoodUnitId, UnitName};
use recipe_web::auth::Auth;
use recipe_web::{AppState, VERSION, router};
use tower::ServiceExt;

/// A migrated in-memory database with a single connection, so every request
/// sees the same database.
async fn database() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

/// The app's state, with URL import allowed to fetch from the tests' local
/// servers on `127.0.0.1`.
fn state(db: &SqlitePool, auth: Auth) -> AppState {
    AppState::new(db.clone(), auth).with_import_allowed([IpAddr::V4(Ipv4Addr::LOCALHOST)])
}

fn app(db: &SqlitePool) -> Router {
    router(state(db, Auth::Disabled))
}

/// The router with forward auth, as behind Authelia.
fn forward_app(db: &SqlitePool, logout_url: Option<&str>) -> Router {
    let auth = Auth::Forward {
        logout_url: logout_url.map(str::to_owned),
    };
    router(state(db, auth))
}

struct TestResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

async fn send(app: Router, request: Request<Body>) -> TestResponse {
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    TestResponse {
        status,
        headers,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

async fn get(app: Router, uri: &str) -> TestResponse {
    send(app, Request::get(uri).body(Body::empty()).unwrap()).await
}

/// Posts the fields as a URL-encoded form, like a browser.
async fn post_form(app: Router, uri: &str, fields: &[(&str, &str)]) -> TestResponse {
    let request = Request::post(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(serde_urlencoded::to_string(fields).unwrap()))
        .unwrap();
    send(app, request).await
}

fn header<'a>(response: &'a TestResponse, name: &header::HeaderName) -> &'a str {
    response
        .headers
        .get(name)
        .unwrap_or_else(|| panic!("missing {name} header"))
        .to_str()
        .unwrap()
}

fn assert_full_page(response: &TestResponse) {
    assert!(
        response.body.starts_with("<!doctype html>"),
        "{}",
        response.body
    );
    assert!(response.body.contains("<nav>"), "{}", response.body);
    assert!(
        response
            .body
            .contains(r#"<link rel="icon" href="/static/favicon.svg" type="image/svg+xml">"#),
        "{}",
        response.body
    );
    assert!(
        response
            .body
            .contains(r#"<link rel="apple-touch-icon" href="/static/apple-touch-icon.png">"#),
        "{}",
        response.body
    );
    assert!(
        response
            .body
            .contains(&format!("recipe-app {VERSION}</small>")),
        "{}",
        response.body
    );
}

fn assert_fragment(response: &TestResponse) {
    assert!(!response.body.contains("<html"), "{}", response.body);
    assert!(!response.body.contains("<nav>"), "{}", response.body);
}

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

thread_local! {
    static LOGS: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Starts collecting the current thread's log lines at INFO and above, and
/// drops any collected so far.
///
/// One global subscriber writes into a buffer per thread. A subscriber per
/// test (`set_default`) is flaky: tracing caches across threads whether a log
/// call is enabled, so a parallel test without a subscriber can switch it off
/// for the test that captures. `#[tokio::test]` runs each test on its own
/// thread, so a test only sees its own logs.
fn capture_logs() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_ansi(false)
            .with_writer(|| ThreadLogs)
            .finish();
        tracing::subscriber::set_global_default(subscriber).unwrap();
    });
    take_logs();
}

/// Returns and clears the log lines collected on the current thread.
fn take_logs() -> String {
    LOGS.with_borrow_mut(|logs| String::from_utf8(std::mem::take(logs)).unwrap())
}

struct ThreadLogs;

impl io::Write for ThreadLogs {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        LOGS.with_borrow_mut(|logs| logs.extend_from_slice(buf));
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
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

const CURRENT_PAGE: &str = r#"aria-current="page""#;

/// Asserts that the page marks one nav link as the current page: the link
/// to `href`.
fn assert_current_section(response: &TestResponse, href: &str) {
    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert_full_page(response);
    assert_eq!(
        response.body.matches(CURRENT_PAGE).count(),
        1,
        "{}",
        response.body
    );
    assert_contains(response, &format!(r#"<a href="{href}" {CURRENT_PAGE}>"#));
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
        response.body == include_str!("../static/htmx.min.js"),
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
        response.body == include_str!("../static/recipe.js"),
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
        response.body == include_str!("../static/favicon.svg"),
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
    assert!(response.body == include_bytes!("../static/apple-touch-icon.png"));
}

#[tokio::test]
async fn favicon_ico_is_served_at_the_root_with_an_etag() {
    let db = database().await;

    let response = get_image(app(&db), "/favicon.ico", None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CONTENT_TYPE), "image/x-icon");
    assert_eq!(response.header(&header::CACHE_CONTROL), "no-cache");
    assert!(response.body == include_bytes!("../static/favicon.ico"));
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

fn htmx_request(uri: &str, request_type: Option<&str>) -> Request<Body> {
    let mut request = Request::get(uri).header("HX-Request", "true");
    if let Some(request_type) = request_type {
        request = request.header("HX-Request-Type", request_type);
    }
    request.body(Body::empty()).unwrap()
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

fn request_as(uri: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut request = Request::get(uri);
    for &(name, value) in headers {
        request = request.header(name, value);
    }
    request.body(Body::empty()).unwrap()
}

fn assert_unauthorized_message(response: &TestResponse) {
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    assert!(header(response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert!(
        response.body.contains("<h2>401 Unauthorized</h2>"),
        "{}",
        response.body
    );
    assert!(
        response
            .body
            .contains("You&#39;re not signed in. This app expects to run behind Authelia."),
        "{}",
        response.body
    );
}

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

/// Posts the fields as a URL-encoded form, with extra headers.
async fn post_form_with(
    app: Router,
    uri: &str,
    headers: &[(&str, &str)],
    fields: &[(&str, &str)],
) -> TestResponse {
    let mut request =
        Request::post(uri).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    for &(name, value) in headers {
        request = request.header(name, value);
    }
    let body = Body::from(serde_urlencoded::to_string(fields).unwrap());
    send(app, request.body(body).unwrap()).await
}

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

/// Inserts a Livsmedelsverket food with the given values per 100 g and
/// returns its id. Unchecked, like the db tests: `just prepare` doesn't cover
/// test code.
async fn insert_food(db: &SqlitePool, name: &str, nutrients: [f64; 4]) -> FoodId {
    let [kcal, protein_g, carbs_g, fat_g] = nutrients;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO food (source, source_id, name, kcal, protein_g, carbs_g, fat_g)
         VALUES ('livsmedelsverket', ?, ?, ?, ?, ?, ?)
         RETURNING id",
    )
    .bind(name)
    .bind(name)
    .bind(kcal)
    .bind(protein_g)
    .bind(carbs_g)
    .bind(fat_g)
    .fetch_one(db)
    .await
    .unwrap();
    FoodId::new(id)
}

/// A draft with the given servings and no description, source URL, times,
/// ingredients or steps.
fn draft(name: &str, servings: u32) -> RecipeDraft {
    RecipeDraft {
        name: RecipeName::new(name).unwrap(),
        description: None,
        servings: Servings::new(servings).unwrap(),
        source_url: None,
        times: Times::default(),
        ingredients: Vec::new(),
        steps: Vec::new(),
    }
}

fn ingredient(section: Option<&str>, text: &str, food: Option<(FoodId, f64)>) -> IngredientDraft {
    IngredientDraft::new(
        section,
        text,
        food.map(|(id, grams)| (id, Grams::new(grams).unwrap())),
    )
    .unwrap()
}

fn step(section: Option<&str>, text: &str) -> Step {
    Step::new(section, text).unwrap()
}

async fn create(db: &SqlitePool, draft: &RecipeDraft) -> i64 {
    recipe_db::create_recipe(db, draft).await.unwrap().get()
}

#[track_caller]
fn assert_contains(response: &TestResponse, needle: &str) {
    assert!(
        response.body.contains(needle),
        "missing {needle:?} in:\n{}",
        response.body
    );
}

#[track_caller]
fn assert_lacks(response: &TestResponse, needle: &str) {
    assert!(
        !response.body.contains(needle),
        "unexpected {needle:?} in:\n{}",
        response.body
    );
}

/// Checks that the body contains the needles in this order, each after the
/// end of the one before.
#[track_caller]
fn assert_in_order(response: &TestResponse, needles: &[&str]) {
    let mut rest = response.body.as_str();
    for needle in needles {
        let Some(at) = rest.find(needle) else {
            panic!(
                "missing {needle:?} in order {needles:?} in:\n{}",
                response.body
            );
        };
        rest = &rest[at + needle.len()..];
    }
}

#[tokio::test]
async fn recipe_list_without_recipes_shows_empty_state() {
    let db = database().await;

    let response = get(app(&db), "/recipes").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "There are no recipes yet.");
    assert_contains(
        &response,
        r#"<a href="/recipes/new" role="button">New recipe</a>"#,
    );
}

#[tokio::test]
async fn recipe_list_links_recipes_in_list_order() {
    let db = database().await;
    let soup = create(&db, &draft("Ärtsoppa", 4)).await;
    let mut chili_draft = draft("chili", 6);
    chili_draft.times = Times::new(None, None, Some(75)).unwrap();
    let chili = create(&db, &chili_draft).await;
    let salad = create(&db, &draft("Bönsallad", 1)).await;
    let archived = create(&db, &draft("Arkiverad", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(archived))
        .await
        .unwrap();

    let response = get(app(&db), "/recipes").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_lacks(&response, "There are no recipes yet.");
    assert_lacks(&response, "Arkiverad");
    assert_contains(
        &response,
        r#"<a href="/recipes/new" role="button">New recipe</a>"#,
    );
    assert_in_order(
        &response,
        &[
            &format!(r#"<a href="/recipes/{salad}">"#),
            "<h2>Bönsallad</h2>",
            &format!(r#"<a href="/recipes/{chili}">"#),
            "<h2>chili</h2>",
            &format!(r#"<a href="/recipes/{soup}">"#),
            "<h2>Ärtsoppa</h2>",
        ],
    );
    assert_plain_rows(&response, salad, chili, soup);
}

/// Checks the rows of the recipes created by the list order tests: each
/// has the fallback tile with its first letter, its servings, and no
/// description, nutrition or time.
#[track_caller]
fn assert_plain_rows(response: &TestResponse, salad: i64, chili: i64, soup: i64) {
    for (id, initial, servings) in [
        (salad, "B", "<li><strong>1</strong> serving</li>"),
        (chili, "C", "<li><strong>6</strong> servings</li>"),
        (soup, "Ä", "<li><strong>4</strong> servings</li>"),
    ] {
        let row = list_row(response, id);
        assert!(row.contains(&fallback_tile(initial)), "{row}");
        assert!(row.contains(servings), "{row}");
        for absent in ["<img", "<p>", "kcal", "protein", "1 h 15 min"] {
            assert!(!row.contains(absent), "unexpected {absent:?} in:\n{row}");
        }
    }
}

/// The row of the recipe in a recipe list, from its link to the link's end.
#[track_caller]
fn list_row(response: &TestResponse, id: i64) -> &str {
    let start = format!(r#"<a href="/recipes/{id}">"#);
    let Some(at) = response.body.find(&start) else {
        panic!("missing row of recipe {id} in:\n{}", response.body);
    };
    let row = &response.body[at..];
    &row[..row.find("</a>").map_or(row.len(), |end| end + "</a>".len())]
}

/// The tile shown in a list row instead of a thumbnail.
fn fallback_tile(initial: &str) -> String {
    format!(r#"<span class="recipe-thumb recipe-thumb-empty" aria-hidden="true">{initial}</span>"#)
}

/// The thumbnail in a list row.
fn list_thumbnail(id: i64) -> String {
    format!(
        r#"<img class="recipe-thumb" src="{}" alt="" width="360" height="270" loading="lazy">"#,
        thumbnail_src(id, THUMBNAIL_V)
    )
}

/// A fact in a list row with a value per serving.
fn per_serving_fact(value: &str, label: &str) -> String {
    format!(
        r#"<strong>{value}</strong> {label}<span class="visually-hidden"> per serving</span></li>"#
    )
}

const UNMATCHED_TITLE: &str = r#"<li title="1 of 2 ingredients aren't matched to a food">"#;

/// Creates, in `db`, a recipe with an image, a description over several
/// lines and both ingredients matched; a recipe with one of two ingredients
/// matched; and one with no ingredient matched. Returns their ids.
async fn create_listed_recipes(db: &SqlitePool) -> (i64, i64, i64) {
    // Per 100 g: 200 kcal and 12.5 g protein.
    let food = insert_food(db, "Nötfärs", [200.0, 12.5, 0.0, 10.0]).await;

    let mut full = draft("Köttbullar", 4);
    full.description =
        Description::new("Klassiska köttbullar.\n\n  Med <b>gräddsås</b>\r\noch lingon.");
    full.ingredients = vec![
        ingredient(None, "500 g nötfärs", Some((food, 500.0))),
        ingredient(None, "300 g nötfärs", Some((food, 300.0))),
    ];
    let full = create(db, &full).await;
    set_image(db, full, JPEG, (1200, 900), HASH).await;

    let mut partial = draft("Lasagne", 2);
    partial.ingredients = vec![
        ingredient(None, "300 g nötfärs", Some((food, 300.0))),
        ingredient(None, "1 burk krossade tomater", None),
    ];
    let partial = create(db, &partial).await;

    let mut unmatched = draft("Pannkakor", 1);
    unmatched.ingredients = vec![ingredient(None, "3 dl mjölk", None)];
    let unmatched = create(db, &unmatched).await;

    (full, partial, unmatched)
}

/// Checks the rows of the recipes from [`create_listed_recipes`].
#[track_caller]
fn assert_listed_rows(response: &TestResponse, (full, partial, unmatched): (i64, i64, i64)) {
    // 800 g at 200 kcal and 12.5 g protein per 100 g, over 4 servings.
    let row = list_row(response, full);
    for needle in [
        list_thumbnail(full),
        "<h2>Köttbullar</h2>".to_owned(),
        "<p>Klassiska köttbullar. Med &#60;b&#62;gräddsås&#60;/b&#62; och lingon.</p>".to_owned(),
        "<li><strong>4</strong> servings</li>".to_owned(),
        format!("<li>{}", per_serving_fact("400", "kcal")),
        format!("<li>{}", per_serving_fact("25.0 g", "protein")),
    ] {
        assert!(row.contains(&needle), "missing {needle:?} in:\n{row}");
    }
    for absent in ["recipe-thumb-empty", "≈", "title="] {
        assert!(!row.contains(absent), "unexpected {absent:?} in:\n{row}");
    }

    // 300 g over 2 servings, with one of two ingredients unmatched.
    let row = list_row(response, partial);
    for needle in [
        fallback_tile("L"),
        "<li><strong>2</strong> servings</li>".to_owned(),
        format!("{UNMATCHED_TITLE}{}", per_serving_fact("≈ 300", "kcal")),
        format!(
            "{UNMATCHED_TITLE}{}",
            per_serving_fact("≈ 18.8 g", "protein")
        ),
    ] {
        assert!(row.contains(&needle), "missing {needle:?} in:\n{row}");
    }
    assert!(!row.contains("<img"), "{row}");

    let row = list_row(response, unmatched);
    assert!(row.contains("<li><strong>1</strong> serving</li>"), "{row}");
    for absent in ["kcal", "protein", "≈"] {
        assert!(!row.contains(absent), "unexpected {absent:?} in:\n{row}");
    }
}

#[tokio::test]
async fn recipe_list_rows_show_thumbnail_description_and_nutrition() {
    let db = database().await;
    let ids = create_listed_recipes(&db).await;

    let response = get(app(&db), "/recipes").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_listed_rows(&response, ids);
}

#[tokio::test]
async fn recipe_list_has_the_heading_and_buttons_in_one_row() {
    let db = database().await;

    let response = get(app(&db), "/recipes").await;

    assert_in_order(
        &response,
        &[
            r#"<div class="list-head">"#,
            "<h1>Recipes</h1>",
            r#"<div class="actions">"#,
            r#"<a href="/recipes/new" role="button">New recipe</a>"#,
            r#"<a href="/recipes/import" role="button" class="secondary">Import from URL</a>"#,
        ],
    );
}

#[tokio::test]
async fn recipe_list_links_to_archived_recipes() {
    let db = database().await;
    let without_recipes = get(app(&db), "/recipes").await;
    create(&db, &draft("Chili", 4)).await;

    let with_recipes = get(app(&db), "/recipes").await;

    for response in [without_recipes, with_recipes] {
        assert_eq!(response.status, StatusCode::OK);
        assert_contains(
            &response,
            r#"<a href="/recipes/archived">Archived recipes</a>"#,
        );
    }
}

#[tokio::test]
async fn archived_list_without_archived_recipes_shows_empty_state() {
    let db = database().await;
    create(&db, &draft("Aktiv", 4)).await;

    let response = get(app(&db), "/recipes/archived").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Archived recipes – Recipe app</title>");
    assert_contains(&response, "<h1>Archived recipes</h1>");
    assert_contains(&response, r#"<p><a href="/recipes">Recipes</a></p>"#);
    assert_contains(&response, "No archived recipes.");
    assert_lacks(&response, "Aktiv");
}

#[tokio::test]
async fn archived_list_links_archived_recipes_in_name_order() {
    let db = database().await;
    let soup = create(&db, &draft("Ärtsoppa", 4)).await;
    let mut chili_draft = draft("chili", 6);
    chili_draft.times = Times::new(None, None, Some(75)).unwrap();
    let chili = create(&db, &chili_draft).await;
    let salad = create(&db, &draft("Bönsallad", 1)).await;
    create(&db, &draft("Aktiv", 2)).await;
    for id in [soup, chili, salad] {
        recipe_db::archive_recipe(&db, RecipeId::new(id))
            .await
            .unwrap();
    }

    let response = get(app(&db), "/recipes/archived").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_lacks(&response, "No archived recipes.");
    assert_lacks(&response, "Aktiv");
    assert_in_order(
        &response,
        &[
            &format!(r#"<a href="/recipes/{salad}">"#),
            "<h2>Bönsallad</h2>",
            &format!(r#"<a href="/recipes/{chili}">"#),
            "<h2>chili</h2>",
            &format!(r#"<a href="/recipes/{soup}">"#),
            "<h2>Ärtsoppa</h2>",
        ],
    );
    assert_plain_rows(&response, salad, chili, soup);
}

#[tokio::test]
async fn archived_list_rows_show_thumbnail_description_and_nutrition() {
    let db = database().await;
    let ids = create_listed_recipes(&db).await;
    let (full, partial, unmatched) = ids;
    for id in [full, partial, unmatched] {
        recipe_db::archive_recipe(&db, RecipeId::new(id))
            .await
            .unwrap();
    }

    let response = get(app(&db), "/recipes/archived").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_listed_rows(&response, ids);
}

#[tokio::test]
async fn recipe_page_shows_fields_sections_and_steps() {
    let db = database().await;
    let mut draft = draft("Köttbullar", 4);
    draft.description = Description::new("Klassiskt.\n<b>Gott</b>");
    draft.source_url = Some(SourceUrl::new("https://example.com/kottbullar").unwrap());
    draft.times = Times::new(Some(20), None, Some(60)).unwrap();
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", None),
        ingredient(Some("Sås"), "2 dl grädde", None),
        ingredient(Some("Sås"), "1 msk <b>soja</b> & vatten", None),
    ];
    draft.steps = vec![
        step(None, "Blanda färsen."),
        step(None, "Rulla bullar."),
        step(Some("Sås"), "Koka upp grädden."),
        step(Some("Sås"), "Smaka av."),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Köttbullar – Recipe app</title>");
    assert_contains(&response, "<h1>Köttbullar</h1>");
    assert_contains(
        &response,
        r#"<p class="recipe-lede">Klassiskt.
&#60;b&#62;Gott&#60;/b&#62;</p>"#,
    );
    assert_lacks(&response, "<b>Gott</b>");
    assert_contains(
        &response,
        r#"<li><a href="https://example.com/kottbullar" rel="noopener noreferrer">Source ↗</a></li>"#,
    );
    assert_servings_changer(&response, id, 4, Some(3), Some(5));
    assert_in_order(
        &response,
        &[
            r#"<ul class="recipe-facts">"#,
            "<li>Prep <strong>20 min</strong></li>",
            "<li>Total <strong>1 h</strong></li>",
            "</ul>",
        ],
    );
    assert_lacks(&response, "<li>Cook ");
    assert_contains(
        &response,
        &format!(r#"<a href="/recipes/{id}/edit">Edit</a>"#),
    );

    assert_in_order(
        &response,
        &[
            // The head comes first, so screen readers and the Tab key reach
            // the name and the menu before the ingredients.
            r#"<header class="recipe-head">"#,
            "<h1>Köttbullar</h1>",
            "</header>",
            r#"<section id="recipe-ingredients" class="recipe-ingredients">"#,
            "<h2>Ingredients <small>(3)</small></h2>",
            &unmatched_line(0, "1 tsk salt", false),
            "<h3>Sås</h3>",
            &unmatched_line(1, "2 dl grädde", false),
            // The text exactly as written, escaped.
            &unmatched_line(2, "1 msk &#60;b&#62;soja&#60;/b&#62; &#38; vatten", false),
            "</section>",
            r#"<section class="recipe-steps">"#,
            "<h2>Steps</h2>",
            r#"<ol class="recipe-step-list">"#,
            &step_item(1, "Blanda färsen."),
            &step_item(2, "Rulla bullar."),
            "</ol>",
            "<h3>Sås</h3>",
            r#"<ol class="recipe-step-list">"#,
            &step_item(3, "Koka upp grädden."),
            &step_item(4, "Smaka av."),
            "</ol>",
            r#"<article id="recipe-nutrition" class="recipe-nutrition">"#,
            "<h2>Nutrition</h2>",
            "</article>",
            "</section>",
        ],
    );
    assert_eq!(response.body.matches(r#"class="step-check""#).count(), 4);
    assert_eq!(
        response.body.matches(r#"class="ingredient-check""#).count(),
        3
    );
    assert_labelled_by_existing_ids(&response);
    assert_lacks(&response, "<b>soja</b>");
    // Not scaled: no note, and nothing says the lines aren't scaled.
    for absent in ["Scaled from", "servings-scaled", "Not scaled"] {
        assert_lacks(&response, absent);
    }
}

/// A step on the recipe page: its numbered ring, which marks it done, and
/// its text.
fn step_item(number: usize, text: &str) -> String {
    format!(
        r#"<li><label class="step-check"><input type="checkbox" aria-label="Step {number} done"><span aria-hidden="true">{number}</span></label><p>{text}</p></li>"#
    )
}

/// The ring in front of the ingredient line at `position`, labelled by the
/// line's text.
fn ingredient_ring(position: usize) -> String {
    format!(
        r#"<li class="recipe-ingredient"><label class="ingredient-check"><input type="checkbox" aria-labelledby="ingredient-{position}"><span aria-hidden="true"></span></label>"#
    )
}

/// A matched ingredient line on the recipe page: its text and a › that
/// open to the food and its grams. Open when the page is scaled.
fn matched_line(
    position: usize,
    text: &str,
    open: bool,
    food: FoodId,
    name: &str,
    grams: &str,
) -> String {
    let ring = ingredient_ring(position);
    let open = if open { " open" } else { "" };
    let food = food.get();
    format!(
        r#"{ring}<details{open}><summary class="recipe-ingredient-line"><span id="ingredient-{position}">{text}</span><span class="recipe-ingredient-mark recipe-ingredient-chevron" aria-hidden="true"></span></summary><p class="recipe-ingredient-detail"><a href="/foods/{food}">{name}</a> · {grams} g</p></details></li>"#
    )
}

/// The faint "?" on an unmatched ingredient line, with text for screen
/// readers.
const UNMATCHED_MARK: &str = r#"<span class="recipe-ingredient-mark"><svg class="unmatched-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><circle cx="8" cy="8" r="6.5" fill="none" stroke="currentColor" stroke-width="1.1" stroke-dasharray="2.2 1.8"/><path d="M6.3 6.4a1.8 1.8 0 1 1 2.5 1.6c-.5.2-.8.6-.8 1.1v.3" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/><circle cx="8" cy="11.4" r=".8" fill="currentColor"/></svg><span class="visually-hidden">Not matched</span></span>"#;

/// An unmatched ingredient line on the recipe page: its text and the "?",
/// and "Not scaled" under the text when the page is scaled.
fn unmatched_line(position: usize, text: &str, scaled: bool) -> String {
    let ring = ingredient_ring(position);
    let note = if scaled {
        r#"<p class="recipe-ingredient-detail">Not scaled</p>"#
    } else {
        ""
    };
    format!(
        r#"{ring}<div><div class="recipe-ingredient-line"><span id="ingredient-{position}">{text}</span>{UNMATCHED_MARK}</div>{note}</div></li>"#
    )
}

/// The servings changer's wrapper: the − and + links and Reset swap the
/// ingredients card, the nutrition card and the Cook link, replace the URL
/// instead of pushing it, and on an error neither swap nor change the URL.
const SERVINGS_CHANGER: &str = r##"<div class="recipe-servings" hx-select:inherited="#recipe-ingredients" hx-target:inherited="#recipe-ingredients" hx-swap:inherited="outerHTML" hx-select-oob:inherited="#recipe-nutrition,#recipe-cook" hx-replace-url:inherited="true" hx-status:4xx:inherited="swap:none replace:false" hx-status:5xx:inherited="swap:none replace:false">"##;

/// The − link of the servings changer, to `servings`, or disabled.
fn fewer_link(id: i64, servings: Option<u32>) -> String {
    servings_link(id, servings, "servings-fewer", "Fewer servings", "−")
}

/// The + link of the servings changer, to `servings`, or disabled.
fn more_link(id: i64, servings: Option<u32>) -> String {
    servings_link(id, servings, "servings-more", "More servings", "+")
}

fn servings_link(
    id: i64,
    servings: Option<u32>,
    element_id: &str,
    label: &str,
    text: &str,
) -> String {
    match servings {
        Some(servings) => format!(
            r#"<a id="{element_id}" href="/recipes/{id}?servings={servings}" hx-get="/recipes/{id}?servings={servings}" role="button" class="secondary outline" aria-label="{label}">{text}</a>"#
        ),
        // Focusable but not a Tab stop, so htmx can keep the focus on it
        // after the swap that disabled it.
        None => format!(
            r#"<a id="{element_id}" role="button" class="secondary outline" aria-label="{label}" aria-disabled="true" tabindex="-1">{text}</a>"#
        ),
    }
}

/// The servings changer showing `servings` with its − and + targets.
#[track_caller]
fn assert_servings_changer(
    response: &TestResponse,
    id: i64,
    servings: u32,
    fewer: Option<u32>,
    more: Option<u32>,
) {
    let word = if servings == 1 { "serving" } else { "servings" };
    assert_in_order(
        response,
        &[
            r#"<section id="recipe-ingredients" class="recipe-ingredients">"#,
            SERVINGS_CHANGER,
            r#"<div class="servings-stepper">"#,
            &fewer_link(id, fewer),
            &format!(r#"<output aria-live="polite">{servings}</output>"#),
            &more_link(id, more),
            &format!("<span>{word}</span>"),
            "</div>",
        ],
    );
    assert_lacks(response, "hx-push-url");
}

/// The note under the servings changer on a scaled page.
fn scaled_note(id: i64, from: &str) -> String {
    format!(
        r#"<p class="servings-scaled">Scaled from {from} · <a href="/recipes/{id}" hx-get="/recipes/{id}">Reset</a></p>"#
    )
}

/// Checks that every `aria-labelledby` on the page points at exactly one
/// element.
#[track_caller]
fn assert_labelled_by_existing_ids(response: &TestResponse) {
    let mut count = 0;
    for part in response.body.split(r#"aria-labelledby=""#).skip(1) {
        let id = &part[..part.find('"').unwrap()];
        assert_eq!(
            response.body.matches(&format!(r#"id="{id}""#)).count(),
            1,
            "id {id:?}"
        );
        count += 1;
    }
    assert!(count > 0, "no aria-labelledby in:\n{}", response.body);
}

#[tokio::test]
async fn recipe_page_sets_lines_without_a_section_after_a_section_apart() {
    let db = database().await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "500 g färs", None),
        ingredient(Some("Sås"), "2 dl grädde", None),
        ingredient(None, "salt", None),
    ];
    draft.steps = vec![
        step(None, "Blanda färsen."),
        step(Some("Sås"), "Koka upp grädden."),
        step(Some("Sås"), "Smaka av."),
        step(None, "Servera."),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    let group = r#"<div class="recipe-group">"#;
    let after_section = r#"<div class="recipe-group recipe-group-after-section">"#;
    assert_in_order(
        &response,
        &[
            "<h2>Ingredients <small>(3)</small></h2>",
            group,
            &unmatched_line(0, "500 g färs", false),
            "</ul>",
            "</div>",
            group,
            "<h3>Sås</h3>",
            &unmatched_line(1, "2 dl grädde", false),
            "</ul>",
            "</div>",
            after_section,
            &unmatched_line(2, "salt", false),
            "</ul>",
            "</div>",
            "<h2>Steps</h2>",
            group,
            &step_item(1, "Blanda färsen."),
            "</ol>",
            "</div>",
            group,
            "<h3>Sås</h3>",
            &step_item(2, "Koka upp grädden."),
            &step_item(3, "Smaka av."),
            "</ol>",
            "</div>",
            after_section,
            &step_item(4, "Servera."),
            "</ol>",
            "</div>",
            "<h2>Nutrition</h2>",
        ],
    );
    assert_eq!(response.body.matches(after_section).count(), 2);
}

#[tokio::test]
async fn recipe_page_without_optional_fields_leaves_them_out() {
    let db = database().await;
    let id = create(&db, &draft("Tom", 1)).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_servings_changer(&response, id, 1, None, Some(2));
    for absent in [
        "recipe-facts",
        "Prep <strong>",
        "Cook <strong>",
        "Total <strong>",
        "per serving</li>",
        ">Source ↗</a>",
        "recipe-lede",
        "recipe-step-list",
        "step-check",
        "recipe-ingredient-list",
        "ingredient-check",
        "Scaled from",
    ] {
        assert_lacks(&response, absent);
    }
    assert_in_order(
        &response,
        &[
            "<h2>Ingredients <small>(0)</small></h2>",
            r#"<div class="servings-stepper">"#,
            "<p>No ingredients yet.</p>",
            r#"<div class="steps-head">"#,
            "<h2>Steps</h2>",
            WAKE_LOCK_SWITCH,
            "</div>",
            "<p>No steps yet.</p>",
            r#"<article id="recipe-nutrition" class="recipe-nutrition">"#,
            &format!(
                r#"<p class="nutrition-note">No ingredients are matched to foods yet. <a href="/recipes/{id}/ingredients">Match ingredients</a></p>"#
            ),
            "</article>",
        ],
    );
    assert_lacks(&response, "<table");
}

#[tokio::test]
async fn recipe_page_facts_row_shows_times_and_values_per_serving() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [123.0, 4.5, 6.7, 8.9]).await;
    let mut both = draft("Båda", 3);
    both.times = Times::new(Some(15), Some(45), Some(60)).unwrap();
    both.ingredients = vec![ingredient(None, "200 g testmat", Some((food, 200.0)))];
    let both = create(&db, &both).await;
    let mut times_only = draft("Tider", 3);
    times_only.times = Times::new(None, Some(30), None).unwrap();
    times_only.ingredients = vec![ingredient(None, "salt", None)];
    let times_only = create(&db, &times_only).await;
    let mut nutrition_only = draft("Näring", 3);
    nutrition_only.ingredients = vec![
        ingredient(None, "200 g testmat", Some((food, 200.0))),
        ingredient(None, "salt", None),
    ];
    let nutrition_only = create(&db, &nutrition_only).await;
    let per_serving =
        "<li><strong>82 kcal</strong> · <strong>3.0 g</strong> protein per serving</li>";

    let response = get(app(&db), &format!("/recipes/{both}")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>Båda</h1>",
            r#"<ul class="recipe-facts">"#,
            "<li>Prep <strong>15 min</strong></li>",
            "<li>Cook <strong>45 min</strong></li>",
            "<li>Total <strong>1 h</strong></li>",
            per_serving,
            "</ul>",
            "</header>",
        ],
    );

    let response = get(app(&db), &format!("/recipes/{times_only}")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            r#"<ul class="recipe-facts">"#,
            "<li>Cook <strong>30 min</strong></li>",
            "</ul>",
        ],
    );
    assert_lacks(&response, "per serving</li>");

    // No marker for incomplete totals: the nutrition card explains them.
    let response = get(app(&db), &format!("/recipes/{nutrition_only}")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[r#"<ul class="recipe-facts">"#, per_serving, "</ul>"],
    );
    assert_lacks(&response, "Prep <strong>");
}

#[tokio::test]
async fn recipe_page_shows_nutrition_and_unmatched_note() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [123.0, 4.5, 6.7, 8.9]).await;
    let mut draft = draft("Gryta", 3);
    draft.ingredients = vec![
        ingredient(None, "200 g testmat", Some((food, 200.0))),
        ingredient(None, "salt", None),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    for row in [
        "<td>82 kcal</td><td>246 kcal</td>",
        "<td>3.0 g</td><td>9.0 g</td>",
        "<td>4.5 g</td><td>13.4 g</td>",
        "<td>5.9 g</td><td>17.8 g</td>",
    ] {
        assert_contains(&response, row);
    }
    assert_in_order(
        &response,
        &[
            r#"<article id="recipe-nutrition" class="recipe-nutrition">"#,
            "<h2>Nutrition</h2>",
            r#"<table class="nutrition">"#,
            "</table>",
            &format!(
                r#"<p class="nutrition-note">1 of 2 ingredients aren't matched to a food, so the totals are incomplete. <a href="/recipes/{id}/ingredients">Match ingredients</a></p>"#
            ),
            "</article>",
        ],
    );
    assert_lacks(&response, "No ingredients are matched");
}

#[tokio::test]
async fn recipe_page_with_all_ingredients_matched_has_no_note() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [100.0, 1.0, 1.0, 1.0]).await;
    let mut draft = draft("Gryta", 1);
    draft.ingredients = vec![ingredient(None, "100 g testmat", Some((food, 100.0)))];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<td>100 kcal</td><td>100 kcal</td>");
    assert_lacks(&response, "aren't matched");
    assert_lacks(&response, "nutrition-note");
}

#[tokio::test]
async fn recipe_page_with_no_matched_ingredients_says_so() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "No ingredients are matched to foods yet.");
    assert_lacks(&response, "<table");
    assert_lacks(&response, "aren't matched");
}

#[tokio::test]
async fn archived_recipe_page_is_shown() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<h1>Gammal</h1>");
}

fn archive_form(id: i64) -> String {
    format!(r#"<form method="post" action="/recipes/{id}/archive">"#)
}

fn restore_form(id: i64) -> String {
    format!(r#"<form method="post" action="/recipes/{id}/restore">"#)
}

const ARCHIVED_NOTICE: &str = "This recipe is archived.";

#[tokio::test]
async fn active_recipe_page_has_the_archive_button_and_no_notice() {
    let db = database().await;
    let id = create(&db, &draft("Aktiv", 2)).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>Aktiv</h1>",
            RECIPE_MENU,
            RECIPE_MENU_BUTTON,
            &format!(r#"<li><a href="/recipes/{id}/edit">Edit</a></li>"#),
            &format!(r#"<li><a href="/recipes/{id}/ingredients">Match ingredients</a></li>"#),
            &image_menu_item(id, "Add image"),
            &archive_form(id),
            r#"<button class="menu-item">Archive</button>"#,
            "</ul>",
            "</details>",
        ],
    );
    // No source URL, no Source item.
    assert_lacks(&response, "Source ↗");
    assert_lacks(&response, ARCHIVED_NOTICE);
    assert_lacks(&response, &restore_form(id));
}

const RECIPE_MENU: &str = r#"<details class="dropdown recipe-menu">"#;

const RECIPE_SCRIPT: &str = r#"<script src="/static/recipe.js" defer></script>"#;

const WAKE_LOCK_SWITCH: &str = r#"<label class="wake-lock" hidden><input type="checkbox" role="switch"> Keep the screen on</label>"#;

#[tokio::test]
async fn recipe_page_loads_the_script_and_has_the_hidden_wake_lock_switch() {
    let db = database().await;
    let mut draft = draft("Pasta", 2);
    draft.steps = vec![step(None, "Koka.")];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<head>",
            r#"<script src="/static/htmx.min.js" defer></script>"#,
            RECIPE_SCRIPT,
            "</head>",
        ],
    );
    assert_in_order(
        &response,
        &[
            r#"<section class="recipe-steps">"#,
            r#"<div class="steps-head">"#,
            "<h2>Steps</h2>",
            WAKE_LOCK_SWITCH,
            "</div>",
            r#"<ol class="recipe-step-list">"#,
        ],
    );
    assert_eq!(response.body.matches(r#"role="switch""#).count(), 1);
}

#[tokio::test]
async fn other_pages_dont_load_the_recipe_script() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 2)).await;

    for uri in [
        "/".to_owned(),
        "/recipes".to_owned(),
        "/recipes/new".to_owned(),
        format!("/recipes/{id}/edit"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_lacks(&response, "recipe.js");
        assert_lacks(&response, "wake-lock");
    }
}

#[tokio::test]
async fn ingredients_page_loads_the_script_with_the_sheet_controls() {
    let db = database().await;
    let mut recipe = draft("Gryta", 2);
    recipe.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &recipe).await;

    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<head>",
            r#"<script src="/static/htmx.min.js" defer></script>"#,
            RECIPE_SCRIPT,
            "</head>",
            r#"<article id="match-panel" class="match-panel sheet">"#,
            r#"<div class="match-panel-top">"#,
            r#"<div class="sheet-handle" aria-hidden="true"></div>"#,
            r#"<button type="button" class="sheet-close" aria-label="Close">×</button>"#,
            r#"<p class="match-panel-eyebrow">Line 1 of 1</p>"#,
            "</article>",
            r#"<div class="sheet-backdrop"></div>"#,
        ],
    );
    assert_lacks(&response, "wake-lock");

    // The script exits on a page without the layout.
    let empty = create(&db, &draft("Tom", 1)).await;
    let response = get(app(&db), &format!("/recipes/{empty}/ingredients")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, RECIPE_SCRIPT);
    assert_lacks(&response, "sheet-backdrop");
}

#[tokio::test]
async fn foods_page_loads_the_script_with_the_panel_and_sheet_controls() {
    let db = database().await;
    let food = insert_food(&db, "Banan", [95.0, 1.1, 21.0, 0.3]).await;

    let response = get(app(&db), "/foods").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<head>",
            r#"<script src="/static/htmx.min.js" defer></script>"#,
            RECIPE_SCRIPT,
            "</head>",
            r#"<article id="food-panel" class="food-panel sheet">"#,
            &format!(
                r#"<div class="food-panel-body" data-food="{}">"#,
                food.get()
            ),
            r#"<div class="food-panel-top">"#,
            r#"<div class="sheet-handle" aria-hidden="true"></div>"#,
            r#"<button type="button" class="sheet-close" aria-label="Close">×</button>"#,
            "</article>",
            r#"<div class="sheet-backdrop"></div>"#,
        ],
    );
    assert_lacks(&response, "wake-lock");

    // Without foods the panel is still there, without a food, so the
    // script finds the page but has no row to mark.
    let db = database().await;
    let response = get(app(&db), "/foods").await;
    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, RECIPE_SCRIPT);
    assert_contains(
        &response,
        r#"<article id="food-panel" class="food-panel sheet">"#,
    );
    assert_lacks(&response, "data-food");
}

const RECIPE_MENU_BUTTON: &str =
    r#"<summary role="button" class="secondary outline" aria-label="Recipe actions">⋯</summary>"#;

#[tokio::test]
async fn archived_recipe_page_has_the_notice_with_restore_and_no_archive_button() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    for uri in [
        format!("/recipes/{id}"),
        format!("/recipes/{id}?servings=4"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_in_order(
            &response,
            &[
                ARCHIVED_NOTICE,
                &restore_form(id),
                "<button>Restore</button>",
                r#"<div class="recipe-layout">"#,
                "<h1>Gammal</h1>",
                RECIPE_MENU,
                RECIPE_MENU_BUTTON,
                &format!(r#"<li><a href="/recipes/{id}/edit">Edit</a></li>"#),
                &format!(r#"<li><a href="/recipes/{id}/ingredients">Match ingredients</a></li>"#),
                &image_menu_item(id, "Add image"),
                "</ul>",
                "</details>",
            ],
        );
        assert_lacks(&response, &archive_form(id));
        assert_lacks(&response, ">Archive</button>");
    }
}

fn image_menu_item(id: i64, label: &str) -> String {
    format!(r#"<li><a href="/recipes/{id}/image/edit">{label}</a></li>"#)
}

/// A recipe's image URL with the given hash.
fn image_src(id: i64, hash: &str) -> String {
    format!("/recipes/{id}/image?v={hash}")
}

fn image_figure(id: i64, hash: &str, width: u32, height: u32) -> String {
    format!(
        r#"<figure class="recipe-image">
      <img src="{}" alt="" width="{width}" height="{height}">
    </figure>"#,
        image_src(id, hash)
    )
}

const IMAGE_LAYOUT: &str = r#"<div class="recipe-layout has-image">"#;
const PLAIN_LAYOUT: &str = r#"<div class="recipe-layout">"#;

/// Bytes that stand in for a JPEG; the image route serves whatever is
/// stored. Not valid UTF-8, like a real JPEG.
const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0 not really a jpeg \xFF\xD9";
const HASH: &str = "0123456789abcdef";

async fn set_image(db: &SqlitePool, id: i64, jpeg: &[u8], size: (u32, u32), hash: &str) {
    recipe_db::set_recipe_image(db, RecipeId::new(id), jpeg, size.0, size.1, hash)
        .await
        .unwrap();
}

struct BytesResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl BytesResponse {
    #[track_caller]
    fn header(&self, name: &header::HeaderName) -> &str {
        self.headers
            .get(name)
            .unwrap_or_else(|| panic!("missing {name} header"))
            .to_str()
            .unwrap()
    }
}

/// Sends the request and keeps the body as bytes, for responses that
/// aren't text.
async fn send_bytes(app: Router, request: Request<Body>) -> BytesResponse {
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    BytesResponse {
        status,
        headers,
        body: body.to_vec(),
    }
}

async fn get_image(app: Router, uri: &str, if_none_match: Option<&str>) -> BytesResponse {
    let mut request = Request::get(uri);
    if let Some(etag) = if_none_match {
        request = request.header(header::IF_NONE_MATCH, etag);
    }
    send_bytes(app, request.body(Body::empty()).unwrap()).await
}

const IMMUTABLE: &str = "private, max-age=31536000, immutable";

#[tokio::test]
async fn recipe_page_with_an_image_uses_the_image_layout() {
    let db = database().await;
    let mut draft = draft("Pasta", 4);
    draft.ingredients = vec![ingredient(None, "400 g pasta", None)];
    let id = create(&db, &draft).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    for uri in [
        format!("/recipes/{id}"),
        format!("/recipes/{id}?servings=2"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_in_order(
            &response,
            &[
                IMAGE_LAYOUT,
                // The head stays first, so screen readers and the Tab key
                // reach the name and the menu before the image.
                r#"<header class="recipe-head">"#,
                "<h1>Pasta</h1>",
                &image_menu_item(id, "Change image"),
                "</header>",
                r#"<div class="recipe-col recipe-col-left">"#,
                &image_figure(id, HASH, 1200, 900),
                r#"<section id="recipe-ingredients" class="recipe-ingredients">"#,
                r#"<section class="recipe-steps">"#,
            ],
        );
        assert_lacks(&response, PLAIN_LAYOUT);
        assert_lacks(&response, "Add image");
        assert_eq!(response.body.matches("<img ").count(), 1, "{uri}");
    }
}

#[tokio::test]
async fn recipe_page_without_an_image_uses_the_plain_layout() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, PLAIN_LAYOUT);
    assert_contains(&response, &image_menu_item(id, "Add image"));
    for absent in [
        "has-image",
        "recipe-image",
        "<img ",
        "/image?v=",
        "Change image",
    ] {
        assert_lacks(&response, absent);
    }
}

#[tokio::test]
async fn archived_recipe_page_shows_its_image_and_change_image() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();
    set_image(&db, id, JPEG, (800, 600), HASH).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            ARCHIVED_NOTICE,
            IMAGE_LAYOUT,
            &image_menu_item(id, "Change image"),
            &image_figure(id, HASH, 800, 600),
        ],
    );
    let image = get_image(app(&db), &image_src(id, HASH), None).await;
    assert_eq!(image.status, StatusCode::OK);
    assert_eq!(image.body, JPEG);
}

#[tokio::test]
async fn recipe_page_follows_a_new_or_removed_image() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;
    let replaced = "fedcba9876543210";
    set_image(&db, id, b"\xFF\xD8 other", (900, 1200), replaced).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&response, &image_figure(id, replaced, 900, 1200));
    assert_lacks(&response, &image_src(id, HASH));

    recipe_db::remove_recipe_image(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&response, PLAIN_LAYOUT);
    assert_contains(&response, &image_menu_item(id, "Add image"));
    assert_lacks(&response, "<img ");
    let image = get_image(app(&db), &image_src(id, replaced), None).await;
    assert_eq!(image.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn image_with_the_current_hash_is_cached_for_a_year() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    let response = get_image(app(&db), &image_src(id, HASH), None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CONTENT_TYPE), "image/jpeg");
    assert_eq!(response.header(&header::CACHE_CONTROL), IMMUTABLE);
    assert_eq!(response.header(&header::ETAG), format!("\"{HASH}\""));
    assert_eq!(response.body, JPEG);
}

#[tokio::test]
async fn image_without_or_with_another_hash_is_revalidated() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    for uri in [
        format!("/recipes/{id}/image"),
        image_src(id, "fedcba9876543210"),
        image_src(id, ""),
        image_src(id, "0123456789ABCDEF"),
        format!("/recipes/{id}/image?v={HASH}&v={HASH}"),
        format!("/recipes/{id}/image?w={HASH}"),
    ] {
        let response = get_image(app(&db), &uri, None).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_eq!(response.header(&header::CONTENT_TYPE), "image/jpeg");
        assert_eq!(response.header(&header::CACHE_CONTROL), "no-cache", "{uri}");
        assert_eq!(response.header(&header::ETAG), format!("\"{HASH}\""));
        assert_eq!(response.body, JPEG, "{uri}");
    }
}

#[tokio::test]
async fn image_matching_if_none_match_is_not_modified() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;
    let etag = format!("\"{HASH}\"");

    for (uri, cache_control) in [
        (image_src(id, HASH), IMMUTABLE),
        (format!("/recipes/{id}/image"), "no-cache"),
    ] {
        for if_none_match in [etag.clone(), format!("W/{etag}"), format!("\"x\", {etag}")] {
            let response = get_image(app(&db), &uri, Some(&if_none_match)).await;

            assert_eq!(response.status, StatusCode::NOT_MODIFIED, "{if_none_match}");
            assert_eq!(response.header(&header::ETAG), etag);
            assert_eq!(response.header(&header::CACHE_CONTROL), cache_control);
            assert_eq!(response.body, b"");
        }
    }

    let response = get_image(app(&db), &image_src(id, HASH), Some("\"fedcba9876543210\"")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body, JPEG);
}

#[tokio::test]
async fn image_with_a_hash_that_isnt_a_header_value_has_no_etag() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), "0123\nabcd").await;

    for if_none_match in [None, Some("*")] {
        let response = get_image(app(&db), &format!("/recipes/{id}/image"), if_none_match).await;

        assert_eq!(response.status, StatusCode::OK, "{if_none_match:?}");
        assert!(
            !response.headers.contains_key(header::ETAG),
            "{if_none_match:?}"
        );
        assert_eq!(response.header(&header::CACHE_CONTROL), "no-cache");
        assert_eq!(response.body, JPEG);
    }
}

#[tokio::test]
async fn image_of_a_missing_recipe_or_image_is_404() {
    let db = database().await;
    let without = create(&db, &draft("Utan bild", 4)).await;
    let with = create(&db, &draft("Med bild", 4)).await;
    set_image(&db, with, JPEG, (1200, 900), HASH).await;

    for uri in [
        format!("/recipes/{without}/image"),
        image_src(without, HASH),
        image_src(999, HASH),
        format!("/recipes/0{with}/image"),
        format!("/recipes/+{with}/image"),
        "/recipes/abc/image".to_owned(),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
    }
}

/// A recipe's thumbnail URL with the given `v`.
fn thumbnail_src(id: i64, v: &str) -> String {
    format!("/recipes/{id}/thumbnail?v={v}")
}

/// The `v` of the current thumbnail of an image with [`HASH`].
const THUMBNAIL_V: &str = "0123456789abcdef-1";
const THUMBNAIL_ETAG: &str = "\"0123456789abcdef-thumb1\"";

/// Checks that the body is a JPEG of the given size.
#[track_caller]
fn assert_jpeg_of_size(body: &[u8], width: u32, height: u32) {
    assert_eq!(image::guess_format(body).unwrap(), image::ImageFormat::Jpeg);
    let decoded = image::load_from_memory(body).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (width, height));
}

#[tokio::test]
async fn thumbnail_with_the_current_version_is_cached_for_a_year() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(
        &db,
        id,
        &test_jpeg(1200, 600, [200, 40, 40]),
        (1200, 600),
        HASH,
    )
    .await;

    let response = get_image(app(&db), &thumbnail_src(id, THUMBNAIL_V), None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CONTENT_TYPE), "image/jpeg");
    assert_eq!(response.header(&header::CACHE_CONTROL), IMMUTABLE);
    assert_eq!(response.header(&header::ETAG), THUMBNAIL_ETAG);
    assert_jpeg_of_size(&response.body, 360, 270);
}

#[tokio::test]
async fn thumbnail_without_or_with_another_version_is_revalidated() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(
        &db,
        id,
        &test_jpeg(900, 1200, [40, 40, 200]),
        (900, 1200),
        HASH,
    )
    .await;

    for uri in [
        format!("/recipes/{id}/thumbnail"),
        // The full image's `v`, without the thumbnail version.
        thumbnail_src(id, HASH),
        thumbnail_src(id, "0123456789abcdef-2"),
        thumbnail_src(id, "fedcba9876543210-1"),
        thumbnail_src(id, ""),
        format!("/recipes/{id}/thumbnail?v={THUMBNAIL_V}&v={THUMBNAIL_V}"),
        format!("/recipes/{id}/thumbnail?w={THUMBNAIL_V}"),
    ] {
        let response = get_image(app(&db), &uri, None).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_eq!(response.header(&header::CONTENT_TYPE), "image/jpeg");
        assert_eq!(response.header(&header::CACHE_CONTROL), "no-cache", "{uri}");
        assert_eq!(response.header(&header::ETAG), THUMBNAIL_ETAG);
        assert_jpeg_of_size(&response.body, 360, 270);
    }
}

#[tokio::test]
async fn thumbnail_matching_if_none_match_is_not_modified_without_resizing() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    // Bytes that can't be resized: a resize before the check would give a
    // 500 instead of the 304.
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    for (uri, cache_control) in [
        (thumbnail_src(id, THUMBNAIL_V), IMMUTABLE),
        (format!("/recipes/{id}/thumbnail"), "no-cache"),
    ] {
        for if_none_match in [
            THUMBNAIL_ETAG.to_owned(),
            format!("W/{THUMBNAIL_ETAG}"),
            format!("\"x\", {THUMBNAIL_ETAG}"),
        ] {
            let response = get_image(app(&db), &uri, Some(&if_none_match)).await;

            assert_eq!(response.status, StatusCode::NOT_MODIFIED, "{if_none_match}");
            assert_eq!(response.header(&header::ETAG), THUMBNAIL_ETAG);
            assert_eq!(response.header(&header::CACHE_CONTROL), cache_control);
            assert_eq!(response.body, b"");
        }
    }
}

#[tokio::test]
async fn thumbnail_and_image_etags_differ() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(
        &db,
        id,
        &test_jpeg(800, 600, [40, 200, 40]),
        (800, 600),
        HASH,
    )
    .await;

    let response = get_image(
        app(&db),
        &thumbnail_src(id, THUMBNAIL_V),
        Some(&format!("\"{HASH}\"")),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_jpeg_of_size(&response.body, 360, 270);

    let response = get_image(app(&db), &image_src(id, HASH), Some(THUMBNAIL_ETAG)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::ETAG), format!("\"{HASH}\""));
}

#[tokio::test]
async fn thumbnail_of_an_archived_recipe_is_served() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();
    set_image(
        &db,
        id,
        &test_jpeg(800, 600, [40, 200, 40]),
        (800, 600),
        HASH,
    )
    .await;

    let response = get_image(app(&db), &thumbnail_src(id, THUMBNAIL_V), None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CACHE_CONTROL), IMMUTABLE);
    assert_jpeg_of_size(&response.body, 360, 270);
}

#[tokio::test]
async fn thumbnail_follows_a_new_or_removed_image() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(
        &db,
        id,
        &test_jpeg(800, 600, [40, 200, 40]),
        (800, 600),
        HASH,
    )
    .await;
    let replaced = "fedcba9876543210";
    set_image(
        &db,
        id,
        &test_jpeg(200, 100, [200, 40, 40]),
        (200, 100),
        replaced,
    )
    .await;

    // An old `v` gets the current thumbnail, revalidated.
    let response = get_image(app(&db), &thumbnail_src(id, THUMBNAIL_V), None).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CACHE_CONTROL), "no-cache");
    assert_eq!(
        response.header(&header::ETAG),
        format!("\"{replaced}-thumb1\"")
    );
    // A crop smaller than the thumbnail isn't enlarged.
    assert_jpeg_of_size(&response.body, 133, 100);

    recipe_db::remove_recipe_image(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = get(app(&db), &thumbnail_src(id, &format!("{replaced}-1"))).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn thumbnail_of_a_missing_recipe_or_image_is_404() {
    let db = database().await;
    let without = create(&db, &draft("Utan bild", 4)).await;
    let with = create(&db, &draft("Med bild", 4)).await;
    set_image(
        &db,
        with,
        &test_jpeg(800, 600, [40, 200, 40]),
        (800, 600),
        HASH,
    )
    .await;

    for uri in [
        format!("/recipes/{without}/thumbnail"),
        thumbnail_src(without, THUMBNAIL_V),
        thumbnail_src(999, THUMBNAIL_V),
        format!("/recipes/0{with}/thumbnail"),
        format!("/recipes/+{with}/thumbnail"),
        "/recipes/abc/thumbnail".to_owned(),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
    }
}

#[tokio::test]
async fn thumbnail_of_bytes_that_dont_decode_is_500() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    let response = get(app(&db), &thumbnail_src(id, THUMBNAIL_V)).await;

    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_full_page(&response);
}

const BOUNDARY: &str = "----recipe-app-test-boundary";

/// One part of a `multipart/form-data` body: the field name, the file name
/// (`None` for a plain field) and the content.
type Part<'a> = (&'a str, Option<&'a str>, &'a [u8]);

/// Builds a `multipart/form-data` body by hand, like a browser sends it.
fn multipart_body(parts: &[Part<'_>]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, file_name, content) in parts {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        match file_name {
            Some(file_name) => body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file_name}\"\r\n\
                     Content-Type: application/octet-stream\r\n\r\n"
                )
                .as_bytes(),
            ),
            None => body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
            ),
        }
        body.extend_from_slice(content);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    body
}

async fn post_multipart(app: Router, uri: &str, parts: &[Part<'_>]) -> TestResponse {
    let request = Request::post(uri)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(multipart_body(parts)))
        .unwrap();
    send(app, request).await
}

/// Uploads the bytes as the image of recipe `id`, as `photo.jpg`.
async fn upload_image(db: &SqlitePool, id: i64, bytes: &[u8]) -> TestResponse {
    post_multipart(
        app(db),
        &format!("/recipes/{id}/image"),
        &[("image", Some("photo.jpg"), bytes)],
    )
    .await
}

/// A one-colour JPEG made in the test.
fn test_jpeg(width: u32, height: u32, colour: [u8; 3]) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb(colour));
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode_image(&image)
        .unwrap();
    bytes
}

/// The hash in the image URL on the recipe page, checked to be 16 lowercase
/// hex digits.
#[track_caller]
fn shown_hash(response: &TestResponse, id: i64) -> String {
    let prefix = format!(r#"<img src="/recipes/{id}/image?v="#);
    let Some(at) = response.body.find(&prefix) else {
        panic!("missing {prefix:?} in:\n{}", response.body);
    };
    let rest = &response.body[at + prefix.len()..];
    let hash = &rest[..rest.find('"').unwrap()];
    assert_eq!(hash.len(), 16, "{hash}");
    assert!(
        hash.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{hash}"
    );
    hash.to_owned()
}

#[track_caller]
fn assert_redirects_to_recipe(response: &TestResponse, id: i64) {
    assert_eq!(response.status, StatusCode::SEE_OTHER, "{}", response.body);
    assert_eq!(
        header(response, &header::LOCATION),
        format!("/recipes/{id}")
    );
}

#[tokio::test]
async fn uploading_an_image_shows_it_on_the_recipe_page() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;

    let response = upload_image(&db, id, &test_jpeg(40, 30, [200, 40, 40])).await;
    assert_redirects_to_recipe(&response, id);

    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, IMAGE_LAYOUT);
    assert_contains(&page, &image_menu_item(id, "Change image"));
    let first = shown_hash(&page, id);
    assert_contains(&page, &image_figure(id, &first, 40, 30));
    let image = get_image(app(&db), &image_src(id, &first), None).await;
    assert_eq!(image.status, StatusCode::OK);
    assert_eq!(image.header(&header::CACHE_CONTROL), IMMUTABLE);
    assert!(image.body.starts_with(&[0xFF, 0xD8]));

    // A different image replaces it, with a new URL.
    let response = upload_image(&db, id, &test_jpeg(30, 40, [40, 40, 200])).await;
    assert_redirects_to_recipe(&response, id);

    let page = get(app(&db), &format!("/recipes/{id}")).await;
    let second = shown_hash(&page, id);
    assert_ne!(second, first);
    assert_contains(&page, &image_figure(id, &second, 30, 40));
}

#[tokio::test]
async fn uploading_after_removing_gives_a_new_image_url() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;

    upload_image(&db, id, &test_jpeg(40, 30, [200, 40, 40])).await;
    let first = shown_hash(&get(app(&db), &format!("/recipes/{id}")).await, id);
    let response = post_form(app(&db), &format!("/recipes/{id}/image/remove"), &[]).await;
    assert_redirects_to_recipe(&response, id);
    upload_image(&db, id, &test_jpeg(40, 30, [40, 200, 40])).await;
    let second = shown_hash(&get(app(&db), &format!("/recipes/{id}")).await, id);

    assert_ne!(second, first);
}

#[tokio::test]
async fn removing_the_image_brings_back_the_plain_layout() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    upload_image(&db, id, &test_jpeg(40, 30, [200, 40, 40])).await;
    let hash = shown_hash(&get(app(&db), &format!("/recipes/{id}")).await, id);

    let response = post_form(app(&db), &format!("/recipes/{id}/image/remove"), &[]).await;

    assert_redirects_to_recipe(&response, id);
    let image = get_image(app(&db), &image_src(id, &hash), None).await;
    assert_eq!(image.status, StatusCode::NOT_FOUND);
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);
    assert_contains(&page, &image_menu_item(id, "Add image"));
    assert_lacks(&page, "<img ");

    // Removing again, without an image, changes nothing.
    let response = post_form(app(&db), &format!("/recipes/{id}/image/remove"), &[]).await;
    assert_redirects_to_recipe(&response, id);
}

#[tokio::test]
async fn image_routes_of_a_missing_recipe_are_404() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let jpeg = test_jpeg(40, 30, [200, 40, 40]);

    for path in [
        "999".to_owned(),
        format!("0{id}"),
        format!("+{id}"),
        "abc".to_owned(),
    ] {
        let uri = format!("/recipes/{path}/image");
        let responses = [
            get(app(&db), &format!("{uri}/edit")).await,
            post_multipart(app(&db), &uri, &[("image", Some("photo.jpg"), &jpeg)]).await,
            // Not multipart: still 404, not the multipart rejection.
            post_form(app(&db), &uri, &[("image", "photo.jpg")]).await,
            send(app(&db), Request::post(&uri).body(Body::empty()).unwrap()).await,
            post_form(app(&db), &format!("{uri}/remove"), &[]).await,
        ];
        for response in responses {
            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
            assert_full_page(&response);
        }
    }
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);
}

#[tokio::test]
async fn uploading_without_multipart_is_400() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let uri = format!("/recipes/{id}/image");

    for response in [
        post_form(app(&db), &uri, &[("image", "photo.jpg")]).await,
        send(app(&db), Request::post(&uri).body(Body::empty()).unwrap()).await,
    ] {
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{}",
            response.body
        );
    }
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);
}

const IMAGE_FIELD: &str = r#"<input id="image" name="image" type="file" accept="image/jpeg,image/png,image/webp" required>"#;
const INVALID_IMAGE_FIELD: &str = r#"<input id="image" name="image" type="file" accept="image/jpeg,image/png,image/webp" required aria-invalid="true" aria-describedby="image-error">"#;

fn image_error(message: &str) -> String {
    format!(r#"<small id="image-error" role="alert">{message}</small>"#)
}

fn upload_form(id: i64) -> String {
    format!(r#"<form method="post" action="/recipes/{id}/image" enctype="multipart/form-data">"#)
}

fn remove_image_form(id: i64) -> String {
    format!(r#"<form method="post" action="/recipes/{id}/image/remove">"#)
}

/// A PNG that claims to be `width` × `height` pixels: a signature, an 8-bit
/// greyscale IHDR chunk and an IDAT chunk with only a zlib header. The `png`
/// decoder reads up to the first IDAT before it reports the size.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    png_chunk(&mut bytes, *b"IHDR", &ihdr);
    png_chunk(&mut bytes, *b"IDAT", &[0x78, 0x01]);
    bytes
}

fn png_chunk(bytes: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    bytes.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
    let start = bytes.len();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    let crc = crc32(&bytes[start..]);
    bytes.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[tokio::test]
async fn invalid_uploads_show_the_image_page_with_a_message() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let uri = format!("/recipes/{id}/image");
    let gif = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".as_slice();
    let too_many_pixels = png_header(10_000, 5_000);

    let cases: [(&[Part<'_>], &str); 7] = [
        (&[], "Choose an image."),
        (&[("note", None, b"hello")], "Choose an image."),
        // A browser sends an empty part when no file is chosen.
        (&[("image", Some(""), b"")], "Choose an image."),
        (
            &[("image", Some("photo.gif"), gif)],
            "Use a JPEG, PNG or WebP image.",
        ),
        (
            &[("image", Some("photo.png"), b"not an image at all")],
            "Use a JPEG, PNG or WebP image.",
        ),
        (
            &[("image", Some("photo.jpg"), b"\xFF\xD8\xFF\xE0\x00\x10JF")],
            "Use a JPEG, PNG or WebP image.",
        ),
        (
            &[("image", Some("huge.png"), &too_many_pixels)],
            "The image has too many pixels.",
        ),
    ];
    for (parts, message) in cases {
        let response = post_multipart(app(&db), &uri, parts).await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{message}"
        );
        assert_full_page(&response);
        assert_in_order(
            &response,
            &[&upload_form(id), INVALID_IMAGE_FIELD, &image_error(message)],
        );
    }
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);
}

#[tokio::test]
async fn upload_over_15_mb_is_413_with_a_message() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let jpeg = test_jpeg(40, 30, [200, 40, 40]);
    upload_image(&db, id, &jpeg).await;
    let hash = shown_hash(&get(app(&db), &format!("/recipes/{id}")).await, id);
    let padding = vec![b'x'; 15 * 1024 * 1024];

    let cases: [&[Part<'_>]; 2] = [
        &[("image", Some("photo.jpg"), &padding)],
        // Over the limit in a field after the image.
        &[
            ("image", Some("photo.jpg"), &jpeg),
            ("note", None, &padding),
        ],
    ];
    for parts in cases {
        let response = post_multipart(app(&db), &format!("/recipes/{id}/image"), parts).await;

        assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_full_page(&response);
        assert_in_order(
            &response,
            &[
                &upload_form(id),
                INVALID_IMAGE_FIELD,
                &image_error("The image is too large. Use one under 15 MB."),
            ],
        );
    }
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_eq!(shown_hash(&page, id), hash);
}

/// A multipart POST that declares `content_length`, whatever the body's
/// real length.
async fn post_multipart_declaring(
    app: Router,
    uri: &str,
    content_length: usize,
    body: Vec<u8>,
) -> TestResponse {
    let request = Request::post(uri)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header(header::CONTENT_LENGTH, content_length)
        .body(Body::from(body))
        .unwrap();
    send(app, request).await
}

#[tokio::test]
async fn upload_declaring_a_length_over_the_limit_is_413_before_reading() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let body = multipart_body(&[(
        "image",
        Some("photo.jpg"),
        &test_jpeg(40, 30, [200, 40, 40]),
    )]);

    let response = post_multipart_declaring(
        app(&db),
        &format!("/recipes/{id}/image"),
        15_000_001,
        body.clone(),
    )
    .await;

    assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_full_page(&response);
    assert_in_order(
        &response,
        &[
            &upload_form(id),
            INVALID_IMAGE_FIELD,
            &image_error("The image is too large. Use one under 15 MB."),
        ],
    );
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);

    // An unknown recipe is still a 404.
    let response =
        post_multipart_declaring(app(&db), "/recipes/999/image", 15_000_001, body.clone()).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_full_page(&response);

    // A declared length at the limit is read as usual.
    let response =
        post_multipart_declaring(app(&db), &format!("/recipes/{id}/image"), 15_000_000, body).await;
    assert_redirects_to_recipe(&response, id);
}

#[tokio::test]
async fn upload_with_a_broken_multipart_body_is_400() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let jpeg = test_jpeg(40, 30, [200, 40, 40]);
    let mut no_closing_boundary = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"photo.jpg\"\r\n\r\n"
    )
    .into_bytes();
    no_closing_boundary.extend_from_slice(&jpeg);
    let no_headers = format!("--{BOUNDARY}\r\n\r\nhello\r\n--{BOUNDARY}--\r\n").into_bytes();

    for body in [no_closing_boundary, no_headers] {
        let request = Request::post(format!("/recipes/{id}/image"))
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .body(Body::from(body))
            .unwrap();
        let response = send(app(&db), request).await;

        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{}",
            response.body
        );
    }
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);
}

#[tokio::test]
async fn upload_route_accepts_a_body_over_the_default_limit() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let padding = vec![b'x'; 3 * 1024 * 1024];
    let jpeg = test_jpeg(40, 30, [200, 40, 40]);

    let response = post_multipart(
        app(&db),
        &format!("/recipes/{id}/image"),
        &[
            ("note", None, &padding),
            ("image", Some("photo.jpg"), &jpeg),
        ],
    )
    .await;

    assert_redirects_to_recipe(&response, id);
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, IMAGE_LAYOUT);
}

#[tokio::test]
async fn other_routes_keep_the_default_body_limit() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let description = "x".repeat(3 * 1024 * 1024);

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}"),
        &[
            ("name", "Pasta"),
            ("servings", "4"),
            ("description", &description),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn archived_recipes_can_upload_an_image() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = upload_image(&db, id, &test_jpeg(40, 30, [200, 40, 40])).await;

    assert_redirects_to_recipe(&response, id);
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_in_order(&page, &[ARCHIVED_NOTICE, IMAGE_LAYOUT]);
    shown_hash(&page, id);
}

#[tokio::test]
async fn image_page_without_an_image_has_no_remove_button() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;

    let response = get(app(&db), &format!("/recipes/{id}/image/edit")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_in_order(
        &response,
        &[
            "<title>Image – Pasta – Recipe app</title>",
            "<h1>Add image</h1>",
            &upload_form(id),
            IMAGE_FIELD,
            r#"<button type="submit">Upload</button>"#,
            &format!(
                r#"<a href="/recipes/{id}" role="button" class="secondary outline">Cancel</a>"#
            ),
        ],
    );
    for absent in [
        "<img ",
        &remove_image_form(id),
        "Remove image",
        "aria-invalid",
    ] {
        assert_lacks(&response, absent);
    }
}

#[tokio::test]
async fn image_page_with_an_image_shows_it_and_a_remove_button() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    let response = get(app(&db), &format!("/recipes/{id}/image/edit")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>Change image</h1>",
            &format!(
                r#"<img src="{}" alt="The current image" width="1200" height="900">"#,
                image_src(id, HASH)
            ),
            &upload_form(id),
            IMAGE_FIELD,
            &remove_image_form(id),
            r#"<button type="submit" class="secondary">Remove image</button>"#,
        ],
    );

    // A failed upload shows the page again with the current image.
    let response = post_multipart(
        app(&db),
        &format!("/recipes/{id}/image"),
        &[("image", Some("photo.jpg"), b"not an image")],
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            &image_src(id, HASH),
            INVALID_IMAGE_FIELD,
            &remove_image_form(id),
        ],
    );
}

#[tokio::test]
async fn archiving_a_recipe_moves_it_to_the_archived_list() {
    let db = database().await;
    let id = create(&db, &draft("Chili", 4)).await;
    let link = format!(r#"<a href="/recipes/{id}">"#);

    let response = post_form(app(&db), &format!("/recipes/{id}/archive"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{id}")
    );
    let stored = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    assert!(stored.archived_at.is_some());

    let list = get(app(&db), "/recipes").await;
    assert_full_page(&list);
    assert_lacks(&list, &link);
    let archived = get(app(&db), "/recipes/archived").await;
    assert_full_page(&archived);
    assert_contains(&archived, &link);

    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, ARCHIVED_NOTICE);
}

#[tokio::test]
async fn restoring_a_recipe_moves_it_back_to_the_recipe_list() {
    let db = database().await;
    let id = create(&db, &draft("Chili", 4)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();
    let link = format!(r#"<a href="/recipes/{id}">"#);

    let response = post_form(app(&db), &format!("/recipes/{id}/restore"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{id}")
    );
    let stored = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    assert!(stored.archived_at.is_none());

    let list = get(app(&db), "/recipes").await;
    assert_full_page(&list);
    assert_contains(&list, &link);
    let archived = get(app(&db), "/recipes/archived").await;
    assert_full_page(&archived);
    assert_lacks(&archived, &link);
    assert_contains(&archived, "No archived recipes.");

    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_lacks(&page, ARCHIVED_NOTICE);
    assert_contains(&page, &archive_form(id));
}

#[tokio::test]
async fn archiving_an_archived_or_restoring_an_active_recipe_redirects() {
    let db = database().await;
    let id = create(&db, &draft("Chili", 4)).await;
    let location = format!("/recipes/{id}");

    let restored = post_form(app(&db), &format!("/recipes/{id}/restore"), &[]).await;
    assert_eq!(restored.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&restored, &header::LOCATION), location);
    let stored = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    assert!(stored.archived_at.is_none());

    post_form(app(&db), &format!("/recipes/{id}/archive"), &[]).await;
    let first = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .archived_at;
    assert!(first.is_some());

    let archived = post_form(app(&db), &format!("/recipes/{id}/archive"), &[]).await;
    assert_eq!(archived.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&archived, &header::LOCATION), location);
    let again = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .archived_at;
    assert_eq!(again, first);
}

#[tokio::test]
async fn archiving_or_restoring_an_unknown_or_malformed_recipe_returns_404_page() {
    let db = database().await;
    let id = create(&db, &draft("Finns", 2)).await;

    for action in ["archive", "restore"] {
        for uri in [
            format!("/recipes/999/{action}"),
            format!("/recipes/abc/{action}"),
            format!("/recipes/+{id}/{action}"),
            format!("/recipes/00{id}/{action}"),
        ] {
            let response = post_form(app(&db), &uri, &[]).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
            assert_full_page(&response);
            assert_contains(&response, "<h2>404 Not Found</h2>");
        }
    }
    let stored = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    assert!(stored.archived_at.is_none());
}

#[tokio::test]
async fn unknown_or_malformed_recipe_id_returns_404_page() {
    let db = database().await;
    let id = create(&db, &draft("Finns", 2)).await;
    assert_eq!(
        get(app(&db), &format!("/recipes/{id}")).await.status,
        StatusCode::OK
    );

    for uri in [
        "/recipes/999".to_owned(),
        "/recipes/abc".to_owned(),
        "/recipes/1.5".to_owned(),
        "/recipes/99999999999999999999".to_owned(),
        // Another spelling of an existing id: each recipe has one URL.
        format!("/recipes/+{id}"),
        format!("/recipes/00{id}"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
}

#[tokio::test]
async fn recipe_page_shows_matched_foods_and_match_links() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "500 g nötfärs", Some((beef, 500.0))),
        ingredient(Some("Sås"), "2 dl grädde", Some((cream, 12.04))),
        ingredient(Some("Sås"), "salt", None),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    // At the recipe's own servings the matched lines start closed.
    assert_in_order(
        &response,
        &[
            "<h2>Ingredients <small>(3)</small></h2>",
            &matched_line(0, "500 g nötfärs", false, beef, "Nötfärs", "500"),
            "<h3>Sås</h3>",
            &matched_line(1, "2 dl grädde", false, cream, "Grädde", "12"),
            &unmatched_line(2, "salt", false),
        ],
    );
    assert_labelled_by_existing_ids(&response);
    let link = format!(r#"<a href="/recipes/{id}/ingredients">Match ingredients</a>"#);
    assert_in_order(
        &response,
        &[
            &format!(r#"<a href="/recipes/{id}/edit">Edit</a>"#),
            &link,
            "<h2>Nutrition</h2>",
            &link,
        ],
    );
    assert_eq!(response.body.matches(&link).count(), 2);
}

/// A recipe for 2 with 400 g of a food with 100 kcal, 10 g protein, 20 g
/// carbs and 5 g fat per 100 g, and an unmatched line. Returns its id and
/// the food.
async fn scalable_recipe(db: &SqlitePool) -> (i64, FoodId) {
    let food = insert_food(db, "Nötfärs", [100.0, 10.0, 20.0, 5.0]).await;
    let mut draft = draft("Köttbullar", 2);
    draft.ingredients = vec![
        ingredient(None, "400 g nötfärs", Some((food, 400.0))),
        ingredient(None, "1 tsk salt", None),
    ];
    (create(db, &draft).await, food)
}

#[tokio::test]
async fn recipe_page_scales_grams_and_total_to_the_requested_servings() {
    let db = database().await;
    let (id, food) = scalable_recipe(&db).await;

    let response = get(app(&db), &format!("/recipes/{id}?servings=3")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_servings_changer(&response, id, 3, Some(2), Some(4));
    // Scaled: the note with Reset under the changer, the matched lines open
    // with the scaled grams, and "Not scaled" on the unmatched ones, which
    // keep their "?".
    assert_in_order(
        &response,
        &[
            "<h2>Ingredients <small>(2)</small></h2>",
            SERVINGS_CHANGER,
            r#"<div class="servings-stepper">"#,
            &scaled_note(id, "2 servings"),
            "</div>",
            &matched_line(0, "400 g nötfärs", true, food, "Nötfärs", "600"),
            &unmatched_line(1, "1 tsk salt", true),
            "</section>",
        ],
    );
    assert_eq!(response.body.matches("Not scaled").count(), 1);
    for row in [
        "<td>200 kcal</td><td>600 kcal</td>",
        "<td>20.0 g</td><td>60.0 g</td>",
        "<td>40.0 g</td><td>120.0 g</td>",
        "<td>10.0 g</td><td>30.0 g</td>",
    ] {
        assert_contains(&response, row);
    }
    // The edit and match links don't keep the scale.
    assert_contains(
        &response,
        &format!(r#"<a href="/recipes/{id}/edit">Edit</a>"#),
    );
    assert_lacks(&response, "/edit?servings");
    assert_lacks(&response, "/ingredients?servings");
}

#[tokio::test]
async fn scaled_note_says_serving_for_1() {
    let db = database().await;
    let six = create(&db, &draft("Sex", 6)).await;
    let one = create(&db, &draft("En", 1)).await;

    for (id, servings, from, fewer, more) in [
        (six, 1, "6 servings", None, Some(2)),
        (one, 4, "1 serving", Some(3), Some(5)),
        (six, 4, "6 servings", Some(3), Some(5)),
    ] {
        let uri = format!("/recipes/{id}?servings={servings}");
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_contains(&response, &scaled_note(id, from));
        assert_servings_changer(&response, id, servings, fewer, more);
    }
}

#[tokio::test]
async fn servings_changer_stops_at_1_and_999() {
    let db = database().await;
    let id = create(&db, &draft("Fest", 2)).await;
    // More than the page can be scaled to: − still works and goes to 999.
    let large = create(&db, &draft("Bankett", 1500)).await;

    for (id, query, servings, fewer, more) in [
        (id, "?servings=1", 1, None, Some(2)),
        (id, "?servings=998", 998, Some(997), Some(999)),
        (id, "?servings=999", 999, Some(998), None),
        (large, "", 1500, Some(999), None),
    ] {
        let uri = format!("/recipes/{id}{query}");
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_servings_changer(&response, id, servings, fewer, more);
        // The ids stay, so htmx keeps the focus on − and + after a swap.
        assert_contains(&response, r#"id="servings-fewer""#);
        assert_contains(&response, r#"id="servings-more""#);
        // A disabled end can take that focus, but isn't a Tab stop.
        let disabled = usize::from(fewer.is_none()) + usize::from(more.is_none());
        assert_eq!(
            response
                .body
                .matches(r#"aria-disabled="true" tabindex="-1""#)
                .count(),
            disabled,
            "{uri}"
        );
    }
}

#[tokio::test]
async fn recipe_page_with_its_own_or_an_invalid_servings_is_unscaled() {
    let db = database().await;
    let (id, food) = scalable_recipe(&db).await;

    for query in [
        "",
        "?servings=2",
        "?servings=0",
        "?servings=abc",
        "?servings=1.5",
        "?servings=1000",
        "?servings=4&servings=5",
    ] {
        let uri = format!("/recipes/{id}{query}");
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_servings_changer(&response, id, 2, Some(1), Some(3));
        for absent in ["servings-scaled", "Scaled from", ">Reset</a>", "Not scaled"] {
            assert_lacks(&response, absent);
        }
        assert_contains(
            &response,
            &matched_line(0, "400 g nötfärs", false, food, "Nötfärs", "400"),
        );
        assert_contains(&response, &unmatched_line(1, "1 tsk salt", false));
        assert_lacks(&response, "<details open");
        assert_contains(&response, "<td>200 kcal</td><td>400 kcal</td>");
    }
}

#[tokio::test]
async fn unknown_recipe_with_servings_returns_404() {
    let db = database().await;

    let response = get(app(&db), "/recipes/999?servings=4").await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

/// The link of line `position` in the matching page's list, which opens it
/// in the panel.
fn line_link(id: i64, position: u32, current: bool) -> String {
    let current = if current {
        r#" aria-current="true""#
    } else {
        ""
    };
    format!(
        r##"<a href="/recipes/{id}/ingredients?line={position}" hx-get="/recipes/{id}/ingredients/{position}/edit" hx-target="#match-panel" hx-push-url="/recipes/{id}/ingredients?line={position}" hx-status:4xx="push:false"{current}>"##
    )
}

const MATCHED_STATUS: &str = r#"<span class="match-status"><svg class="matched-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><circle cx="8" cy="8" r="7" fill="currentColor"/><path d="M4.8 8.2l2.1 2.1 4.3-4.5" fill="none" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg><span class="visually-hidden">Matched</span></span>"#;

const UNMATCHED_STATUS: &str = r#"<span class="match-status"><svg class="unmatched-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><circle cx="8" cy="8" r="6.5" fill="none" stroke="currentColor" stroke-width="1.1" stroke-dasharray="2.2 1.8"/><path d="M6.3 6.4a1.8 1.8 0 1 1 2.5 1.6c-.5.2-.8.6-.8 1.1v.3" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/><circle cx="8" cy="11.4" r=".8" fill="currentColor"/></svg><span class="visually-hidden">Not matched</span></span>"#;

/// The text of a line in the list, with its food and grams or "Not
/// matched" below.
fn line_text(text: &str, food: Option<&str>) -> String {
    let food = food.unwrap_or("Not matched");
    format!(r#"<span class="match-line-text">{text}<small>{food}</small></span>"#)
}

/// Checks the line at `position` in the list: its link, its status icon and
/// its text.
#[track_caller]
fn assert_line(
    response: &TestResponse,
    id: i64,
    position: u32,
    current: bool,
    text: &str,
    food: Option<&str>,
) {
    let status = if food.is_some() {
        MATCHED_STATUS
    } else {
        UNMATCHED_STATUS
    };
    assert_in_order(
        response,
        &[
            &format!(r#"<li id="match-line-{position}""#),
            &line_link(id, position, current),
            status,
            &line_text(text, food),
            "</a>",
            "</li>",
        ],
    );
}

/// The facts row and the progress bar in the page head.
fn head_facts(matched: usize, lines: usize, per_serving: Option<&str>, percent: usize) -> String {
    let per_serving = per_serving.map_or_else(String::new, |fact| {
        format!("\n    <li>{fact} protein per serving</li>")
    });
    format!(
        r#"<ul class="recipe-facts">
    <li><strong>{matched} of {lines}</strong> matched</li>{per_serving}
  </ul>
  <div class="match-progress" role="presentation"><span style="width: {percent}%"></span></div>"#
    )
}

/// Removes the blank lines that the templates' tags leave, so markup over
/// several lines can be compared.
fn without_blank_lines(body: &str) -> String {
    body.lines()
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[track_caller]
fn assert_head(response: &TestResponse, id: i64, name: &str, oob: bool, facts: Option<String>) {
    let oob = if oob { r#" hx-swap-oob="true""# } else { "" };
    let facts = facts.map_or_else(String::new, |facts| format!("\n  {facts}"));
    let expected = format!(
        r#"<header id="match-head" class="match-head"{oob}>
  <a href="/recipes/{id}" class="match-back">‹ {name}</a>
  <h1>Match ingredients</h1>{facts}
</header>"#
    );
    let body = without_blank_lines(&response.body);
    assert!(body.contains(&expected), "{expected}\nnot in\n{body}");
}

#[tokio::test]
async fn ingredients_page_shows_the_head_and_the_lines_under_sections() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [123.0, 4.5, 6.7, 8.9]).await;
    let mut draft = draft("Gryta", 3);
    draft.ingredients = vec![
        ingredient(None, "200 g testmat", Some((food, 200.0))),
        ingredient(Some("Sås"), "1 tsk salt", None),
        ingredient(Some("Sås"), "1 tsk salt", None),
        ingredient(None, "<b>peppar</b>", None),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(
        &response,
        "<title>Match ingredients – Gryta – Recipe app</title>",
    );
    assert_head(
        &response,
        id,
        "Gryta",
        false,
        Some(head_facts(
            1,
            4,
            Some("<strong>≈ 82 kcal</strong> · <strong>3.0 g</strong>"),
            25,
        )),
    );
    assert_in_order(
        &response,
        &[
            r#"<div class="match-layout">"#,
            r#"<div class="match-col">"#,
            r#"<header id="match-head" class="match-head">"#,
            r#"<section class="recipe-ingredients match-lines">"#,
            "<h2>Ingredients <small>(4)</small></h2>",
            r#"<div class="recipe-group">"#,
            r#"<ul class="match-line-list">"#,
            r#"<li id="match-line-0">"#,
            &line_text("200 g testmat", Some("Testmat · 200 g")),
            r#"<div class="recipe-group">"#,
            "<h3>Sås</h3>",
            r#"<li id="match-line-1">"#,
            r#"<li id="match-line-2">"#,
            r#"<div class="recipe-group recipe-group-after-section">"#,
            r#"<li id="match-line-3">"#,
            "</section>",
            r#"<article id="match-panel" class="match-panel sheet">"#,
            r#"<div class="match-panel-body" data-line="1">"#,
            "</article>",
        ],
    );
    assert_line(
        &response,
        id,
        0,
        false,
        "200 g testmat",
        Some("Testmat · 200 g"),
    );
    // The first unmatched line is selected.
    assert_line(&response, id, 1, true, "1 tsk salt", None);
    assert_line(&response, id, 2, false, "1 tsk salt", None);
    assert_line(
        &response,
        id,
        3,
        false,
        "&#60;b&#62;peppar&#60;/b&#62;",
        None,
    );
    assert_eq!(response.body.matches(r#"aria-current="true""#).count(), 1);
    assert_eq!(response.body.matches("<li id=\"match-line-").count(), 4);
    assert_lacks(&response, "<b>peppar</b>");
    assert_lacks(&response, "hx-swap-oob");
    assert_lacks(&response, "<h2>Sås</h2>");
}

#[tokio::test]
async fn ingredients_page_head_shows_exact_values_or_leaves_them_out() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [123.0, 4.5, 6.7, 8.9]).await;

    // Every line matched: no "≈".
    let mut matched = draft("Gryta", 3);
    matched.ingredients = vec![ingredient(None, "200 g testmat", Some((food, 200.0)))];
    let id = create(&db, &matched).await;
    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;
    assert_head(
        &response,
        id,
        "Gryta",
        false,
        Some(head_facts(
            1,
            1,
            Some("<strong>82 kcal</strong> · <strong>3.0 g</strong>"),
            100,
        )),
    );
    assert_lacks(&response, "≈");

    // Nothing matched: only the count.
    let mut unmatched = draft("Soppa", 2);
    unmatched.ingredients = vec![
        ingredient(None, "salt", None),
        ingredient(None, "peppar", None),
        ingredient(None, "vatten", None),
    ];
    let id = create(&db, &unmatched).await;
    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_head(
        &response,
        id,
        "Soppa",
        false,
        Some(head_facts(0, 3, None, 0)),
    );
    assert_lacks(&response, "per serving");
}

#[tokio::test]
async fn ingredients_page_without_ingredients_links_to_the_edit_form() {
    let db = database().await;
    let id = create(&db, &draft("Tom", 1)).await;

    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    // The head has only the back link and the title.
    assert_head(&response, id, "Tom", false, None);
    assert_contains(&response, "This recipe has no ingredients yet.");
    assert_contains(
        &response,
        &format!(r#"<a href="/recipes/{id}/edit">Edit</a>"#),
    );
    assert_lacks(&response, "recipe-facts");
    assert_lacks(&response, "match-progress");
    assert_lacks(&response, "match-layout");
    assert_lacks(&response, "match-panel");
    assert_lacks(&response, "match-line");
}

#[tokio::test]
async fn ingredients_page_of_an_archived_recipe_is_shown() {
    let db = database().await;
    let mut draft = draft("Gammal", 2);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_line(&response, id, 0, true, "salt", None);
}

/// The panel's root for line `position`, with `data-saved` after a save or
/// a remove.
fn panel_root(position: u32, saved: bool) -> String {
    let saved = if saved { " data-saved" } else { "" };
    format!(r#"<div class="match-panel-body" data-line="{position}"{saved}>"#)
}

#[tokio::test]
async fn ingredients_page_selects_the_first_unmatched_line_or_the_first_line() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut some = draft("Gryta", 2);
    some.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
        ingredient(None, "2 tsk salt", Some((salt, 10.0))),
        ingredient(None, "peppar", None),
        ingredient(None, "vatten", None),
    ];
    let mut all = draft("Soppa", 2);
    all.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
        ingredient(None, "2 tsk salt", Some((salt, 10.0))),
    ];

    for (draft, selected) in [(some, 2), (all, 0)] {
        let id = create(&db, &draft).await;
        let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

        assert_eq!(response.status, StatusCode::OK);
        assert_in_order(
            &response,
            &[
                &line_link(id, selected, true),
                r#"<article id="match-panel" class="match-panel sheet">"#,
                &panel_root(selected, false),
            ],
        );
        assert_eq!(response.body.matches(r#"aria-current="true""#).count(), 1);
    }
}

#[tokio::test]
async fn ingredients_page_with_a_line_query_selects_it_and_opens_the_panel() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "salt", None),
        ingredient(None, "peppar", None),
        ingredient(None, "vatten", None),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}/ingredients?line=2")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_line(&response, id, 0, false, "salt", None);
    assert_line(&response, id, 2, true, "vatten", None);
    assert_in_order(
        &response,
        &[
            r#"<article id="match-panel" class="match-panel sheet open">"#,
            &panel_root(2, false),
            "<h2>vatten</h2>",
        ],
    );
    assert_eq!(response.body.matches(r#"aria-current="true""#).count(), 1);
}

#[tokio::test]
async fn ingredients_page_with_a_bad_line_query_selects_the_default_line() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
        ingredient(None, "peppar", None),
    ];
    let id = create(&db, &draft).await;

    for query in [
        "?line=2",
        "?line=abc",
        "?line=01",
        "?line=-1",
        "?line=",
        "?line=0&line=1",
    ] {
        let uri = format!("/recipes/{id}/ingredients{query}");
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_line(&response, id, 1, true, "peppar", None);
        assert_in_order(
            &response,
            &[
                r#"<article id="match-panel" class="match-panel sheet">"#,
                &panel_root(1, false),
            ],
        );
    }
}

#[tokio::test]
async fn ingredients_routes_return_404_for_unknown_recipe_or_malformed_position() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;
    assert_eq!(
        get(app(&db), &format!("/recipes/{id}/ingredients/0/edit"))
            .await
            .status,
        StatusCode::OK
    );

    for uri in [
        "/recipes/999/ingredients".to_owned(),
        "/recipes/999/ingredients?line=0".to_owned(),
        "/recipes/abc/ingredients".to_owned(),
        format!("/recipes/0{id}/ingredients"),
        "/recipes/999/ingredients/0/edit".to_owned(),
        format!("/recipes/0{id}/ingredients/0/edit"),
        format!("/recipes/{id}/ingredients/abc/edit"),
        format!("/recipes/{id}/ingredients/01/edit"),
        format!("/recipes/{id}/ingredients/-1/edit"),
        format!("/recipes/{id}/ingredients/+0/edit"),
        format!("/recipes/{id}/ingredients/4294967296/edit"),
        "/recipes/999/ingredients/0/foods?q=salt".to_owned(),
        format!("/recipes/0{id}/ingredients/0/foods?q=salt"),
        format!("/recipes/{id}/ingredients/abc/foods?q=salt"),
        format!("/recipes/{id}/ingredients/01/foods?q=salt"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
}

#[tokio::test]
async fn ingredient_row_route_is_gone() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");

    for request in [
        get(app(&db), &uri).await,
        send(app(&db), htmx_request(&uri, None)).await,
    ] {
        // Only Save posts to this path.
        assert_eq!(request.status, StatusCode::METHOD_NOT_ALLOWED);
        assert_lacks(&request, "salt");
        assert_lacks(&request, "<li");
    }
}

/// The radio button of a food in the panel's results, after its `hx-get`.
fn food_radio(food: FoodId, checked: bool) -> String {
    let checked = if checked { " checked" } else { "" };
    format!(r#"name="food_id" value="{}"{checked}>"#, food.get())
}

/// The URI of a line's results fragment for the query `q`.
fn foods_uri(id: i64, position: u32, q: &str) -> String {
    let query = serde_urlencoded::to_string([("q", q)]).unwrap();
    format!("/recipes/{id}/ingredients/{position}/foods?{query}")
}

/// The Next › button of the panel for a line before the last.
fn next_button(id: i64, next: u32) -> String {
    format!(
        r##"<button type="button" class="secondary outline" hx-get="/recipes/{id}/ingredients/{next}/edit" hx-target="#match-panel" hx-push-url="/recipes/{id}/ingredients?line={next}" hx-status:4xx="push:false">Next ›</button>"##
    )
}

const NEXT_DISABLED: &str =
    r#"<button type="button" class="secondary outline" disabled>Next ›</button>"#;

#[tokio::test]
async fn ingredient_links_and_next_open_the_panel() {
    let db = database().await;
    let food = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", None),
        ingredient(None, "2 tsk salt", Some((food, 10.0))),
    ];
    let id = create(&db, &draft).await;
    let page = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

    for (position, text) in [(0, "1 tsk salt"), (1, "2 tsk salt")] {
        // The line's link gets the panel from `/edit`.
        let link = line_link(id, position, position == 0);
        assert_contains(&page, &link);
        let editor_uri = format!("/recipes/{id}/ingredients/{position}/edit");
        assert!(link.contains(&format!(r#"hx-get="{editor_uri}""#)));

        let response = send(app(&db), htmx_request(&editor_uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{editor_uri}");
        assert!(
            response.body.starts_with(&panel_root(position, false)),
            "{}",
            response.body
        );
        assert_contains(
            &response,
            &format!(r#"<input type="hidden" name="text" value="{text}">"#),
        );
    }

    // Next › on the first line opens the second, which is the last.
    let first = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/0/edit"), None),
    )
    .await;
    assert_contains(&first, &next_button(id, 1));
    assert_lacks(&first, " disabled");
    let last = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/1/edit"), None),
    )
    .await;
    assert_contains(&last, NEXT_DISABLED);
    assert_eq!(last.body.matches("Next ›").count(), 1);
}

#[tokio::test]
async fn ingredient_editor_prefills_the_guess_and_its_results() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let organic = insert_food(&db, "Nötfärs ekologisk", [210.0, 19.5, 0.0, 14.0]).await;
    insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "salt", None),
        ingredient(None, "500 g nötfärs", None),
    ];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/1/edit");

    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_fragment(&response);
    assert!(
        response.body.starts_with(&panel_root(1, false)),
        "{}",
        response.body
    );
    assert_in_order(
        &response,
        &[
            r#"<div class="match-panel-top">"#,
            r#"<p class="match-panel-eyebrow">Line 2 of 2</p>"#,
            "<h2>500 g nötfärs</h2>",
            r#"<label for="food-search-1" class="visually-hidden">Search foods</label>"#,
            &format!(
                r##"<input id="food-search-1" type="search" name="q" value="nötfärs" autocomplete="off" hx-get="/recipes/{id}/ingredients/1/foods" hx-trigger="input changed delay:300ms, search" hx-target="#food-results-1" hx-swap="innerHTML swapEmpty:true">"##
            ),
            "</div>",
            r#"<div id="food-results-1" class="match-results">"#,
            r#"<legend class="visually-hidden">Food</legend>"#,
            r#"<div class="match-results-head" aria-hidden="true"><span></span><span>2 foods · per 100 g</span><span class="num">kcal</span><span class="num">protein</span></div>"#,
            &food_radio(beef, false),
            r#"<span class="name">Nötfärs</span><span class="num">200</span><span class="num">20.0 g</span></label>"#,
            &food_radio(organic, false),
            r#"<span class="name">Nötfärs ekologisk</span><span class="num">210</span><span class="num">19.5 g</span></label>"#,
            "</div>",
            r#"<div class="match-panel-foot">"#,
            &format!(
                r##"<form id="match-form-1" hx-post="/recipes/{id}/ingredients/1" hx-target="#match-panel" hx-swap="innerHTML" hx-include="#food-search-1">"##
            ),
            r#"<input type="hidden" name="text" value="500 g nötfärs">"#,
            r#"<div id="food-amount-1">"#,
            r#"<input id="amount-1" name="amount" type="text" inputmode="decimal" autocomplete="off" value="500" hx-get="#,
            r#"<select id="unit-1" name="unit" hx-get="#,
            r#"<option value="g" selected>g</option>"#,
            r#"<option value="hg">hg</option>"#,
            r#"<option value="kg">kg</option>"#,
            "</select>",
            r#"<div class="form-actions">"#,
            r#"<button type="submit">Save</button>"#,
            NEXT_DISABLED,
            "</form>",
        ],
    );
    assert_eq!(response.body.matches("<form").count(), 1);
    assert_eq!(
        response.body.matches(r#"form="match-form-1""#).count(),
        2,
        "{}",
        response.body
    );
    assert_lacks(&response, "Grädde");
    assert_lacks(&response, " checked");
    assert_lacks(&response, "Remove match");
    assert_lacks(&response, "Units for this food");
    assert_lacks(&response, "data-saved");
    assert_lacks(&response, "<li");
}

#[tokio::test]
async fn ingredient_editor_puts_the_current_food_first_and_checked() {
    let db = database().await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let whipping = insert_food(&db, "Vispgrädde", [340.0, 2.1, 3.0, 36.0]).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![
        // The guess "vispgrädde" doesn't find the stored "Grädde".
        ingredient(None, "2 dl vispgrädde", Some((cream, 12.04))),
        // The guess "grädde" finds the stored "Grädde" too.
        ingredient(None, "1 dl grädde", Some((cream, 100.0))),
    ];
    let id = create(&db, &draft).await;
    // The line's unit isn't guessed: the stored grams are shown in `g`.
    let dl = add_unit(&db, cream, "dl", 100.0).await;

    for (position, grams) in [(0, "12.04"), (1, "100")] {
        let uri = format!("/recipes/{id}/ingredients/{position}/edit");
        let response = send(app(&db), htmx_request(&uri, None)).await;
        let next = if position == 0 {
            next_button(id, 1)
        } else {
            NEXT_DISABLED.to_owned()
        };

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_in_order(
            &response,
            &[
                &food_radio(cream, true),
                r#"<span class="name">Grädde</span><span class="num">300</span><span class="num">2.0 g</span></label>"#,
                &food_radio(whipping, false),
                &format!(
                    r#"name="amount" type="text" inputmode="decimal" autocomplete="off" value="{grams}" hx-get="#
                ),
                r#"<option value="g" selected>g</option>"#,
                r#"<option value="hg">hg</option>"#,
                r#"<option value="kg">kg</option>"#,
                &format!(r#"<option value="u{dl}">dl</option>"#),
                "</select>",
                &format!(
                    r#"<a href="/foods/{}">Units for this food</a>"#,
                    cream.get()
                ),
                r#"<button type="submit">Save</button>"#,
                &next,
                &format!(
                    r##"<button type="button" class="match-remove" hx-post="/recipes/{id}/ingredients/{position}/remove" hx-target="#match-panel" hx-swap="innerHTML" hx-include="#food-search-{position}">Remove match</button>"##
                ),
                "</div>",
            ],
        );
        assert_eq!(
            response
                .body
                .matches(&format!(r#"value="{}""#, cream.get()))
                .count(),
            1,
            "{}",
            response.body
        );
        assert_eq!(response.body.matches(" checked").count(), 1);
    }
}

#[tokio::test]
async fn ingredient_editor_with_an_empty_guess_has_no_results() {
    let db = database().await;
    insert_food(&db, "Stjärnanis", [300.0, 18.0, 35.0, 16.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "2 st", None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0/edit");

    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        r#"<input id="food-search-0" type="search" name="q" value="" "#,
    );
    assert_lacks(&response, r#"type="radio""#);
    assert_lacks(&response, "<fieldset");
    assert_lacks(&response, "No foods found.");
}

#[tokio::test]
async fn ingredient_editor_with_a_short_guess_shows_no_results() {
    let db = database().await;
    insert_food(&db, "Öl, ljus", [40.0, 0.3, 3.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "2 dl öl", None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0/edit");

    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        r#"<input id="food-search-0" type="search" name="q" value="öl" "#,
    );
    assert_lacks(&response, r#"type="radio""#);
    assert_lacks(&response, "No foods found.");
}

#[tokio::test]
async fn ingredient_editor_escapes_the_line_in_the_heading_and_the_hidden_field() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, r#""<b>peppar</b>" & salt"#, None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0/edit");

    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        "<h2>&#34;&#60;b&#62;peppar&#60;/b&#62;&#34; &#38; salt</h2>",
    );
    assert_contains(
        &response,
        r#"<input type="hidden" name="text" value="&#34;&#60;b&#62;peppar&#60;/b&#62;&#34; &#38; salt">"#,
    );
    assert_lacks(&response, "<b>");
}

#[tokio::test]
async fn food_results_fragment_shows_the_foods_for_a_query() {
    let db = database().await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let whipping = insert_food(&db, "Vispgrädde", [340.0, 2.1, 3.0, 36.0]).await;
    insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "2 dl grädde", None)];
    let id = create(&db, &draft).await;
    let uri = foods_uri(id, 0, "grädde");

    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_fragment(&response);
    assert_in_order(
        &response,
        &[
            r##"<fieldset hx-target:inherited="#food-amount-0">"##,
            r#"<legend class="visually-hidden">Food</legend>"#,
            r#"<div class="match-results-head" aria-hidden="true"><span></span><span>2 foods · per 100 g</span><span class="num">kcal</span><span class="num">protein</span></div>"#,
            &food_radio(cream, false),
            r#"<span class="name">Grädde</span><span class="num">300</span><span class="num">2.0 g</span></label>"#,
            &food_radio(whipping, false),
            r#"<span class="name">Vispgrädde</span><span class="num">340</span><span class="num">2.1 g</span></label>"#,
            "</fieldset>",
        ],
    );
    assert_lacks(&response, "Nötfärs");
    assert_lacks(&response, "<li");
    assert_lacks(&response, "<form");
    assert_lacks(&response, r#"name="q""#);
}

#[tokio::test]
async fn food_results_fragment_keeps_the_stored_food_first() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let whipping = insert_food(&db, "Vispgrädde", [340.0, 2.1, 3.0, 36.0]).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "2 dl grädde", Some((cream, 200.0)))];
    let id = create(&db, &draft).await;

    // A search that doesn't find the stored food.
    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "nötfärs"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[&food_radio(cream, true), &food_radio(beef, false)],
    );
    assert_lacks(&response, "Vispgrädde");

    // A search that finds it lists it once.
    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "grädde"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[&food_radio(cream, true), &food_radio(whipping, false)],
    );
    assert_eq!(
        response
            .body
            .matches(r#"<span class="name">Grädde</span>"#)
            .count(),
        1
    );

    // An empty search keeps only the stored food.
    let response = send(app(&db), htmx_request(&foods_uri(id, 0, ""), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, &food_radio(cream, true));
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 1);
    assert_contains(&response, "<span>1 food · per 100 g</span>");
}

#[tokio::test]
async fn food_results_list_at_most_20_foods_besides_the_stored_food() {
    let db = database().await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    for n in 0..25 {
        insert_food(&db, &format!("Mjölk {n:02}"), [60.0, 3.4, 4.8, 3.0]).await;
    }
    // The search ranks it first.
    let milk = insert_food(&db, "Mjölk", [62.0, 3.5, 4.8, 3.0]).await;
    let mut draft = draft("Gröt", 2);
    draft.ingredients = vec![
        ingredient(None, "3 dl mjölk", None),
        ingredient(None, "1 dl mjölk", Some((cream, 100.0))),
        ingredient(None, "2 dl mjölk", Some((milk, 200.0))),
    ];
    let id = create(&db, &draft).await;

    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "mjölk"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 20);
    assert_contains(&response, "<span>20 foods · per 100 g</span>");

    // The stored food comes on top of the 20.
    let response = send(app(&db), htmx_request(&foods_uri(id, 1, "mjölk"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 21);
    assert_eq!(
        response
            .body
            .matches(r#"form="match-form-1" hx-get="#)
            .count(),
        21
    );
    assert_contains(&response, "<span>21 foods · per 100 g</span>");
    assert_in_order(
        &response,
        &[
            r#"<div class="match-results-head" aria-hidden="true">"#,
            &food_radio(cream, true),
            r#"<span class="name">Grädde</span><span class="num">300</span><span class="num">2.0 g</span></label>"#,
            r#"<span class="name">Mjölk "#,
        ],
    );

    // A stored food the search finds is one of the 20, listed once.
    let response = send(app(&db), htmx_request(&foods_uri(id, 2, "mjölk"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 20);
    assert_eq!(response.body.matches(&food_radio(milk, true)).count(), 1);
    assert_eq!(
        response
            .body
            .matches(&format!(r#"value="{}""#, milk.get()))
            .count(),
        1
    );
    assert_contains(&response, "<span>20 foods · per 100 g</span>");
    assert_in_order(
        &response,
        &[
            &food_radio(milk, true),
            r#"<span class="name">Mjölk</span><span class="num">62</span><span class="num">3.5 g</span></label>"#,
            r#"<span class="name">Mjölk 00</span>"#,
        ],
    );

    // The editor uses the same limit.
    let uri = format!("/recipes/{id}/ingredients/0/edit");
    let response = send(app(&db), htmx_request(&uri, None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 20);
}

#[tokio::test]
async fn food_results_fragment_without_matches_says_so_only_after_a_search() {
    let db = database().await;
    insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;

    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "xyzzy"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        r#"<p class="food-results-empty">No foods found.</p>"#,
    );
    assert_lacks(&response, "<fieldset");

    // No search runs when every word is shorter than 3 characters.
    for uri in [
        foods_uri(id, 0, " "),
        format!("/recipes/{id}/ingredients/0/foods"),
        foods_uri(id, 0, "öl"),
        foods_uri(id, 0, "öl te"),
    ] {
        let response = send(app(&db), htmx_request(&uri, None)).await;
        assert_eq!(response.status, StatusCode::OK, "{uri}");
        // Only the amount fields, swapped out of band, follow the empty
        // results.
        let (results, _) = response
            .body
            .split_once(r#"<div id="food-amount-0" hx-swap-oob="true">"#)
            .unwrap();
        assert_eq!(results.trim(), "", "{uri}");
    }
}

/// Checks that the search response has the results first, and then the
/// amount fields of line `position`, swapped out of band. The results must
/// list foods, since the check looks for their `</fieldset>`.
#[track_caller]
fn assert_amount_out_of_band(response: &TestResponse, position: u32) {
    assert_in_order(
        response,
        &[
            "</fieldset>",
            &format!(r#"<div id="food-amount-{position}" hx-swap-oob="true">"#),
            r#"<div class="ingredient-amount">"#,
        ],
    );
    assert_eq!(response.body.matches("hx-swap-oob").count(), 1);
}

#[tokio::test]
async fn food_results_fragment_on_a_matched_line_resets_the_amount_to_the_stored_food() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let passata = insert_food(&db, "Passerade tomater", [30.0, 1.4, 5.0, 0.2]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    add_unit(&db, passata, "paket", 500.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(
        None,
        "2 burk krossade tomater",
        Some((tomatoes, 800.0)),
    )];
    let id = create(&db, &draft).await;
    let burk = format!("u{burk}");
    let units = [
        BUILT_IN[0],
        BUILT_IN[1],
        BUILT_IN[2],
        (burk.as_str(), "burk"),
    ];

    // A search that finds another food, after the user may have checked it.
    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "passerade"), None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_in_order(
        &response,
        &[&food_radio(tomatoes, true), &food_radio(passata, false)],
    );
    assert_amount_out_of_band(&response, 0);
    // The stored food's units, prefilled from the line like the amount
    // route.
    assert_amount_fields(&response, 0, "2", &units, &burk, Some(tomatoes));
    assert_lacks(&response, "paket");
}

#[tokio::test]
async fn food_results_fragment_on_an_unmatched_line_resets_the_amount_to_no_food() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    add_unit(&db, tomatoes, "burk", 400.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![
        ingredient(None, "2 burk krossade tomater", None),
        ingredient(None, "500 g krossade tomater", None),
    ];
    let id = create(&db, &draft).await;

    for (position, amount) in [(0, ""), (1, "500")] {
        let uri = foods_uri(id, position, "tomater");
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_contains(&response, &food_radio(tomatoes, false));
        assert_amount_out_of_band(&response, position);
        assert_amount_fields(&response, position, amount, &BUILT_IN, "g", None);
        assert_lacks(&response, "burk</option>");
    }
}

#[tokio::test]
async fn editor_and_results_fragments_without_htmx_return_the_fragment() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", None)];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}/ingredients/0/edit")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert!(
        response.body.starts_with(&panel_root(0, false)),
        "{}",
        response.body
    );
    assert_contains(&response, &food_radio(salt, false));

    let response = get(app(&db), &foods_uri(id, 0, "salt")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_contains(&response, &food_radio(salt, false));
}

#[tokio::test]
async fn editor_and_results_past_the_end_return_404() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;

    for uri in [
        format!("/recipes/{id}/ingredients/1/edit"),
        foods_uri(id, 1, "salt"),
    ] {
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
}

#[tokio::test]
async fn food_radios_get_the_amount_fields_for_their_food() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let flakes = insert_food(&db, "Flingsalt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk peppar", None),
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
    ];
    let id = create(&db, &draft).await;
    let radio = |food: FoodId, checked: &str| {
        let food = food.get();
        format!(
            r#"<input type="radio" form="match-form-1" hx-get="/recipes/{id}/ingredients/1/amount?food_id={food}" name="food_id" value="{food}"{checked}>"#
        )
    };

    for uri in [
        format!("/recipes/{id}/ingredients/1/edit"),
        foods_uri(id, 1, "salt"),
    ] {
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_in_order(
            &response,
            &[
                r##"<fieldset hx-target:inherited="#food-amount-1">"##,
                &radio(salt, " checked"),
                &radio(flakes, ""),
                "</fieldset>",
            ],
        );
    }

    // The panel has the element the radios target, and the form they
    // belong to.
    let editor = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/1/edit"), None),
    )
    .await;
    assert_in_order(
        &editor,
        &[
            "</fieldset>",
            r#"<form id="match-form-1" "#,
            r#"<div id="food-amount-1">"#,
            r#"<div class="ingredient-amount">"#,
            r#"<button type="submit">Save</button>"#,
        ],
    );
}

/// The URI of a line's amount fragment for the food `food_id`.
fn amount_uri(id: i64, position: u32, food_id: &str) -> String {
    format!("/recipes/{id}/ingredients/{position}/amount?food_id={food_id}")
}

/// Checks the amount fragment's amount, its unit list, which unit is
/// selected, and the link to the food page.
#[track_caller]
fn assert_amount_fields(
    response: &TestResponse,
    position: u32,
    amount: &str,
    units: &[(&str, &str)],
    selected: &str,
    food: Option<FoodId>,
) {
    let mut needles = vec![format!(
        r#"<input id="amount-{position}" name="amount" type="text" inputmode="decimal" autocomplete="off" value="{amount}" hx-get="#
    )];
    needles.push(format!(
        r#"<select id="unit-{position}" name="unit" hx-get="#
    ));
    for (value, name) in units {
        let attribute = if *value == selected { " selected" } else { "" };
        needles.push(format!(
            r#"<option value="{value}"{attribute}>{name}</option>"#
        ));
    }
    needles.push("</select>".to_owned());
    if let Some(food) = food {
        needles.push(format!(
            r#"<a href="/foods/{}">Units for this food</a>"#,
            food.get()
        ));
    } else {
        assert_lacks(response, "Units for this food");
    }
    let needles: Vec<&str> = needles.iter().map(String::as_str).collect();
    assert_in_order(response, &needles);
    assert_eq!(
        response.body.matches("<option").count(),
        units.len(),
        "{}",
        response.body
    );
    assert_eq!(response.body.matches(" selected").count(), 1);
}

const BUILT_IN: [(&str, &str); 3] = [("g", "g"), ("hg", "hg"), ("kg", "kg")];

#[tokio::test]
async fn amount_fragment_prefills_a_unit_of_the_food() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    let dl = add_unit(&db, tomatoes, "dl", 102.5).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![
        ingredient(None, "2 burk krossade tomater", None),
        ingredient(None, "1,5 Dl. krossade tomater", None),
        // At most 3 decimals, not 0.3333333333333333.
        ingredient(None, "1/3 dl krossade tomater", None),
    ];
    let id = create(&db, &draft).await;
    let food_id = tomatoes.get().to_string();
    let (burk, dl) = (format!("u{burk}"), format!("u{dl}"));
    let units = [
        BUILT_IN[0],
        BUILT_IN[1],
        BUILT_IN[2],
        (burk.as_str(), "burk"),
        (dl.as_str(), "dl"),
    ];

    for (position, amount, selected) in [(0, "2", &burk), (1, "1.5", &dl), (2, "0.333", &dl)] {
        let uri = amount_uri(id, position, &food_id);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
        assert_fragment(&response);
        assert!(
            response
                .body
                .starts_with(r#"<div class="ingredient-amount">"#),
            "{}",
            response.body
        );
        assert_amount_fields(
            &response,
            position,
            amount,
            &units,
            selected,
            Some(tomatoes),
        );
        assert_lacks(&response, "<form");
        assert_lacks(&response, "<li");
    }
}

#[tokio::test]
async fn amount_fragment_prefills_built_in_units_for_any_food() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "500 g nötfärs", None),
        ingredient(None, "ca 1,5 KG nötfärs", None),
        ingredient(None, "½ hg nötfärs", None),
    ];
    let id = create(&db, &draft).await;
    let food_id = beef.get().to_string();

    for (position, amount, selected) in [(0, "500", "g"), (1, "1.5", "kg"), (2, "0.5", "hg")] {
        let response = send(
            app(&db),
            htmx_request(&amount_uri(id, position, &food_id), None),
        )
        .await;

        assert_eq!(response.status, StatusCode::OK);
        assert_amount_fields(&response, position, amount, &BUILT_IN, selected, Some(beef));
    }
}

#[tokio::test]
async fn amount_fragment_without_a_known_unit_leaves_the_amount_empty() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![
        ingredient(None, "2 burkar krossade tomater", None),
        ingredient(None, "krossade tomater", None),
        ingredient(None, "2", None),
        // Amounts that would show as 0 with 3 decimals.
        ingredient(None, "1/10000 g krossade tomater", None),
        ingredient(None, "0,0004 kg krossade tomater", None),
        ingredient(None, "0,0004 burk krossade tomater", None),
    ];
    let id = create(&db, &draft).await;
    let food_id = tomatoes.get().to_string();
    let burk = format!("u{burk}");
    let units = [
        BUILT_IN[0],
        BUILT_IN[1],
        BUILT_IN[2],
        (burk.as_str(), "burk"),
    ];

    for position in 0..6 {
        let response = send(
            app(&db),
            htmx_request(&amount_uri(id, position, &food_id), None),
        )
        .await;

        assert_eq!(response.status, StatusCode::OK);
        assert_amount_fields(&response, position, "", &units, "g", Some(tomatoes));
    }
}

#[tokio::test]
async fn amount_fragment_without_a_known_food_has_only_built_in_units() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    add_unit(&db, tomatoes, "burk", 400.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![
        ingredient(None, "2 burk krossade tomater", None),
        ingredient(None, "500 g krossade tomater", None),
    ];
    let id = create(&db, &draft).await;
    let unknown = (tomatoes.get() + 1).to_string();
    let padded = format!("0{}", tomatoes.get());

    for query in ["", "?food_id=", "?food_id=abc", "?food_id=-1"]
        .into_iter()
        .map(str::to_owned)
        .chain([format!("?food_id={unknown}"), format!("?food_id={padded}")])
    {
        for (position, amount, selected) in [(0, "", "g"), (1, "500", "g")] {
            let uri = format!("/recipes/{id}/ingredients/{position}/amount{query}");
            let response = send(app(&db), htmx_request(&uri, None)).await;

            assert_eq!(response.status, StatusCode::OK, "{uri}");
            assert_amount_fields(&response, position, amount, &BUILT_IN, selected, None);
        }
    }

    // Without htmx, the fragment is returned too.
    let response = get(app(&db), &amount_uri(id, 1, "")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_amount_fields(&response, 1, "500", &BUILT_IN, "g", None);
}

#[tokio::test]
async fn amount_fragment_returns_404_for_unknown_recipe_or_position() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", None)];
    let id = create(&db, &draft).await;
    let food_id = salt.get().to_string();

    for uri in [
        amount_uri(999, 0, &food_id),
        amount_uri(id, 1, &food_id),
        format!("/recipes/0{id}/ingredients/0/amount?food_id={food_id}"),
        format!("/recipes/{id}/ingredients/abc/amount?food_id={food_id}"),
        format!("/recipes/{id}/ingredients/01/amount?food_id={food_id}"),
    ] {
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
}

/// The grams preview of line `position`, with the figures (an empty string
/// for none) and the link to the units of `food`.
fn preview(position: u32, figures: &str, food: Option<FoodId>) -> String {
    let link = food.map_or(String::new(), |food| {
        format!(
            r#" <a href="/foods/{}">Units for this food</a>"#,
            food.get()
        )
    });
    format!(r#"<p id="amount-preview-{position}" class="amount-preview">{figures}{link}</p>"#)
}

#[tokio::test]
async fn amount_fragment_has_the_preview_and_its_triggers() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let paket = add_unit(&db, beef, "paket", 500.0).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "500 g nötfärs", None),
        ingredient(None, "nötfärs", None),
        ingredient(None, "1 paket nötfärs", None),
    ];
    let id = create(&db, &draft).await;
    let food_id = beef.get().to_string();
    let triggers = |position: u32, trigger: &str| {
        format!(
            r##"hx-get="/recipes/{id}/ingredients/{position}/preview" hx-trigger="{trigger}" hx-include="#food-results-{position}, #food-amount-{position}" hx-target="#amount-preview-{position}" hx-swap="outerHTML">"##
        )
    };

    let response = send(app(&db), htmx_request(&amount_uri(id, 0, &food_id), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            &format!(
                r#"<input id="amount-0" name="amount" type="text" inputmode="decimal" autocomplete="off" value="500" {}"#,
                triggers(0, "input changed delay:300ms")
            ),
            &format!(
                r#"<select id="unit-0" name="unit" {}"#,
                triggers(0, "change")
            ),
            "</select>",
            &preview(
                0,
                "= <strong>500 g</strong> · 1000 kcal · 100.0 g protein",
                Some(beef),
            ),
        ],
    );
    assert_eq!(
        response.body.matches(r#"<p id="amount-preview-"#).count(),
        1
    );

    // A food unit, prefilled from the line.
    let response = send(app(&db), htmx_request(&amount_uri(id, 2, &food_id), None)).await;
    assert_contains(&response, &format!(r#"<option value="u{paket}" selected>"#));
    assert_contains(
        &response,
        &preview(
            2,
            "= <strong>500 g</strong> · 1000 kcal · 100.0 g protein",
            Some(beef),
        ),
    );

    // Without an amount, only the link.
    let response = send(app(&db), htmx_request(&amount_uri(id, 1, &food_id), None)).await;
    assert_contains(&response, &preview(1, "", Some(beef)));

    // Without a food, an empty preview.
    let response = send(app(&db), htmx_request(&amount_uri(id, 0, ""), None)).await;
    assert_contains(&response, &preview(0, "", None));
}

#[tokio::test]
async fn panel_and_search_have_the_preview_for_the_stored_food() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "500 g nötfärs", Some((beef, 12.5))),
        ingredient(None, "500 g nötfärs", None),
    ];
    let id = create(&db, &draft).await;

    let response = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/0/edit"), None),
    )
    .await;
    assert_in_order(
        &response,
        &[
            r#"<div id="food-amount-0">"#,
            &preview(
                0,
                "= <strong>12.5 g</strong> · 25 kcal · 2.5 g protein",
                Some(beef),
            ),
            r#"<button type="submit">Save</button>"#,
        ],
    );

    // An unmatched line has no food yet, so the preview is empty.
    let response = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/1/edit"), None),
    )
    .await;
    assert_contains(&response, &preview(1, "", None));

    // A new search resets the preview with the amount.
    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "nötfärs"), None)).await;
    assert_in_order(
        &response,
        &[
            r#"<div id="food-amount-0" hx-swap-oob="true">"#,
            &preview(
                0,
                "= <strong>500 g</strong> · 1000 kcal · 100.0 g protein",
                Some(beef),
            ),
        ],
    );
}

/// The URI of a line's grams preview.
fn preview_uri(id: i64, position: u32, food_id: &str, amount: &str, unit: &str) -> String {
    let query =
        serde_urlencoded::to_string([("food_id", food_id), ("amount", amount), ("unit", unit)])
            .unwrap();
    format!("/recipes/{id}/ingredients/{position}/preview?{query}")
}

#[tokio::test]
async fn preview_shows_the_grams_kcal_and_protein_like_a_save() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let paket = add_unit(&db, beef, "paket", 500.0).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "salt", None),
        ingredient(None, "nötfärs", None),
    ];
    let id = create(&db, &draft).await;
    let food_id = beef.get().to_string();
    let paket = format!("u{paket}");

    for (amount, unit, figures) in [
        (
            "200",
            "g",
            "= <strong>200 g</strong> · 400 kcal · 40.0 g protein",
        ),
        (
            " 1,5 ",
            "hg",
            "= <strong>150 g</strong> · 300 kcal · 30.0 g protein",
        ),
        (
            "0.07",
            "hg",
            "= <strong>7 g</strong> · 14 kcal · 1.4 g protein",
        ),
        (
            "2",
            "kg",
            "= <strong>2000 g</strong> · 4000 kcal · 400.0 g protein",
        ),
        ("1/2", "g", ""),
        (
            "2",
            paket.as_str(),
            "= <strong>1000 g</strong> · 2000 kcal · 200.0 g protein",
        ),
    ] {
        let uri = preview_uri(id, 1, &food_id, amount, unit);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
        assert_fragment(&response);
        assert_eq!(
            response.body.trim(),
            preview(1, figures, Some(beef)),
            "{uri}"
        );
    }

    // Without htmx, the fragment is returned too.
    let response = get(app(&db), &preview_uri(id, 0, &food_id, "100", "g")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.body.trim(),
        preview(
            0,
            "= <strong>100 g</strong> · 200 kcal · 20.0 g protein",
            Some(beef)
        )
    );
}

#[tokio::test]
async fn preview_without_a_valid_amount_or_unit_has_only_the_link() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let pork = insert_food(&db, "Fläskfärs", [250.0, 17.0, 0.0, 20.0]).await;
    let other = add_unit(&db, pork, "paket", 500.0).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![ingredient(None, "nötfärs", None)];
    let id = create(&db, &draft).await;
    let food_id = beef.get().to_string();
    let other = format!("u{other}");

    for (amount, unit) in [
        ("", "g"),
        ("   ", "g"),
        ("abc", "g"),
        ("0", "g"),
        ("-1", "g"),
        ("NaN", "g"),
        ("1,5,3", "g"),
        // The grams aren't finite.
        ("1e308", "kg"),
        ("200", ""),
        ("200", "dl"),
        ("200", "u"),
        ("200", "uabc"),
        // A unit of another food, like a save.
        ("200", other.as_str()),
    ] {
        let uri = preview_uri(id, 0, &food_id, amount, unit);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_eq!(response.body.trim(), preview(0, "", Some(beef)), "{uri}");
    }

    // Without any query, no food either.
    let uri = format!("/recipes/{id}/ingredients/0/preview");
    let response = send(app(&db), htmx_request(&uri, None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.trim(), preview(0, "", None));
}

#[tokio::test]
async fn preview_without_a_known_food_is_empty() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![ingredient(None, "nötfärs", None)];
    let id = create(&db, &draft).await;
    let unknown = (beef.get() + 1).to_string();

    for food_id in ["", "abc", "-1", unknown.as_str()] {
        let uri = preview_uri(id, 0, food_id, "200", "g");
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_eq!(response.body.trim(), preview(0, "", None), "{uri}");
    }
}

#[tokio::test]
async fn preview_returns_404_for_unknown_recipe_or_position() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", None)];
    let id = create(&db, &draft).await;
    let food_id = salt.get().to_string();
    let query = format!("food_id={food_id}&amount=5&unit=g");

    for uri in [
        preview_uri(999, 0, &food_id, "5", "g"),
        preview_uri(id, 1, &food_id, "5", "g"),
        format!("/recipes/0{id}/ingredients/0/preview?{query}"),
        format!("/recipes/abc/ingredients/0/preview?{query}"),
        format!("/recipes/{id}/ingredients/abc/preview?{query}"),
        format!("/recipes/{id}/ingredients/01/preview?{query}"),
        format!("/recipes/{id}/ingredients/-1/preview?{query}"),
    ] {
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
}

/// Posts the fields as a URL-encoded form with the `HX-Request` header, like
/// htmx.
fn htmx_post(uri: &str, fields: &[(&str, &str)]) -> Request<Body> {
    Request::post(uri)
        .header("HX-Request", "true")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(serde_urlencoded::to_string(fields).unwrap()))
        .unwrap()
}

/// The food and grams stored for the line at `position`.
async fn stored_match(db: &SqlitePool, id: i64, position: usize) -> Option<(FoodId, f64)> {
    let stored = recipe_db::get_recipe(db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    stored.recipe.ingredients[position]
        .food()
        .map(|(food, grams)| (food.id, grams.get()))
}

const CHANGED: &str = "This recipe has changed since the page was loaded.";

#[track_caller]
fn assert_changed(response: &TestResponse, id: i64) {
    assert_eq!(response.status, StatusCode::CONFLICT, "{}", response.body);
    assert_fragment(response);
    assert!(
        response
            .body
            .starts_with(r#"<div class="match-changed" role="alert">"#),
        "{}",
        response.body
    );
    assert_in_order(
        response,
        &[
            CHANGED,
            &format!(r#"<a href="/recipes/{id}/ingredients">Reload the page.</a>"#),
            "</div>",
        ],
    );
    assert_lacks(response, "<li");
    assert_lacks(response, "hx-swap-oob");
    assert_lacks(response, "match-panel-body");
}

/// The line in the list after a save or a remove, swapped out of band. It
/// stays selected.
fn line_out_of_band(id: i64, position: u32) -> String {
    format!(
        r#"<li id="match-line-{position}" hx-swap-oob="true">
  {}"#,
        line_link(id, position, true)
    )
}

/// Checks the response to a successful save or remove: the panel for line
/// `position` with the `note`, then the line and the head out of band.
#[track_caller]
fn assert_saved(response: &TestResponse, id: i64, position: u32, note: &str) {
    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert!(header(response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_fragment(response);
    assert!(
        response.body.starts_with(&panel_root(position, true)),
        "{}",
        response.body
    );
    assert_in_order(
        response,
        &[
            &format!(r#"<p class="match-note" role="status">{note}</p>"#),
            r#"<button type="submit">Save</button>"#,
            "</form>",
            &line_out_of_band(id, position),
            "</li>",
            r#"<header id="match-head" class="match-head" hx-swap-oob="true">"#,
            "</header>",
        ],
    );
    assert_eq!(response.body.matches("hx-swap-oob").count(), 2);
    assert_eq!(response.body.matches("<li id=").count(), 1);
}

#[tokio::test]
async fn saving_a_match_returns_the_panel_the_line_and_the_head() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Köttbullar", 2);
    draft.ingredients = vec![
        ingredient(None, "500 g nötfärs", None),
        ingredient(None, "1 tsk salt", None),
    ];
    let id = create(&db, &draft).await;
    let beef_id = beef.get().to_string();

    let response = send(
        app(&db),
        htmx_post(
            &format!("/recipes/{id}/ingredients/0"),
            &[
                ("text", "500 g nötfärs"),
                ("food_id", &beef_id),
                ("amount", "500"),
                ("unit", "g"),
                ("q", "nötfärs"),
            ],
        ),
    )
    .await;

    assert_saved(&response, id, 0, "Saved");
    // The panel stays on the line, with the posted query and the food
    // checked, and now has Remove match.
    assert_in_order(
        &response,
        &[
            r#"<p class="match-panel-eyebrow">Line 1 of 2</p>"#,
            r#"name="q" value="nötfärs" "#,
            &food_radio(beef, true),
            r#"autocomplete="off" value="500" hx-get="#,
            r#"<button type="submit">Save</button>"#,
            &next_button(id, 1),
            r#"<button type="button" class="match-remove" hx-post="#,
            ">Remove match</button>",
        ],
    );
    assert_line(
        &response,
        id,
        0,
        true,
        "500 g nötfärs",
        Some("Nötfärs · 500 g"),
    );
    assert_head(
        &response,
        id,
        "Köttbullar",
        true,
        Some(head_facts(
            1,
            2,
            Some("<strong>≈ 500 kcal</strong> · <strong>50.0 g</strong>"),
            50,
        )),
    );
    assert_eq!(stored_match(&db, id, 0).await, Some((beef, 500.0)));
    assert_eq!(stored_match(&db, id, 1).await, None);

    // The full page shows the match, and its head isn't out of band.
    let page = get(app(&db), &format!("/recipes/{id}/ingredients")).await;
    assert_contains(&page, "Nötfärs · 500 g");
    assert_lacks(&page, "hx-swap-oob");
    assert_lacks(&page, "data-saved");
    assert_lacks(&page, "match-note");
}

#[tokio::test]
async fn saving_changes_only_the_line_at_its_position() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let flakes = insert_food(&db, "Flingsalt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
        ingredient(Some("Sås"), "1 tsk salt", Some((salt, 5.0))),
    ];
    let id = create(&db, &draft).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();
    let flakes_id = flakes.get().to_string();

    // The text may differ in surrounding spaces and line breaks.
    let response = send(
        app(&db),
        htmx_post(
            &format!("/recipes/{id}/ingredients/1"),
            &[
                ("text", " 1 tsk salt\r\n"),
                ("food_id", &flakes_id),
                ("amount", " 4,5 "),
                ("unit", "g"),
                ("q", "salt"),
            ],
        ),
    )
    .await;

    assert_saved(&response, id, 1, "Saved");
    assert_line(
        &response,
        id,
        1,
        true,
        "1 tsk salt",
        Some("Flingsalt · 4.5 g"),
    );
    assert_contains(&response, NEXT_DISABLED);
    assert_eq!(stored_match(&db, id, 0).await, Some((salt, 5.0)));
    assert_eq!(stored_match(&db, id, 1).await, Some((flakes, 4.5)));
}

#[tokio::test]
async fn removing_a_match_returns_the_panel_the_unmatched_line_and_the_head() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let flakes = insert_food(&db, "Flingsalt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
        ingredient(None, "2 tsk salt", Some((salt, 10.0))),
    ];
    let id = create(&db, &draft).await;
    let salt_id = salt.get().to_string();
    let uri = format!("/recipes/{id}/ingredients/0/remove");
    // htmx sends the whole form and the query.
    let fields = [
        ("text", "1 tsk salt"),
        ("food_id", salt_id.as_str()),
        ("amount", "5"),
        ("unit", "g"),
        ("q", "flingsalt"),
    ];

    let response = send(app(&db), htmx_post(&uri, &fields)).await;

    assert_saved(&response, id, 0, "Removed");
    // The panel keeps the posted query and its results, with no food
    // checked and no Remove match.
    assert_in_order(
        &response,
        &[
            r#"name="q" value="flingsalt" "#,
            &food_radio(flakes, false),
            r#"autocomplete="off" value="" hx-get="#,
        ],
    );
    assert_lacks(&response, &food_radio(salt, false));
    assert_lacks(&response, " checked");
    assert_lacks(&response, "Remove match");
    assert_line(&response, id, 0, true, "1 tsk salt", None);
    assert_head(
        &response,
        id,
        "Gryta",
        true,
        Some(head_facts(
            1,
            2,
            Some("<strong>≈ 0 kcal</strong> · <strong>0.0 g</strong>"),
            50,
        )),
    );
    assert_eq!(stored_match(&db, id, 0).await, None);
    assert_eq!(stored_match(&db, id, 1).await, Some((salt, 10.0)));

    // Without htmx, the last match is removed and the fragment returned.
    // Without a query, the panel has the one guessed from the line.
    let uri = format!("/recipes/{id}/ingredients/1/remove");
    let response = post_form(app(&db), &uri, &[("text", "2 tsk salt")]).await;

    assert_saved(&response, id, 1, "Removed");
    assert_in_order(
        &response,
        &[r#"name="q" value="salt" "#, &food_radio(salt, false)],
    );
    assert_line(&response, id, 1, true, "2 tsk salt", None);
    assert_head(
        &response,
        id,
        "Gryta",
        true,
        Some(head_facts(0, 2, None, 0)),
    );
    assert_eq!(stored_match(&db, id, 1).await, None);
}

#[tokio::test]
async fn editor_buttons_post_to_save_and_remove() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", Some((salt, 5.0)))];
    let id = create(&db, &draft).await;
    let editor = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/0/edit"), None),
    )
    .await;
    let posts: Vec<&str> = editor
        .body
        .split(r#"hx-post=""#)
        .skip(1)
        .map(|rest| rest.split_once('"').unwrap().0)
        .collect();
    let [save_uri, remove_uri] = posts[..] else {
        panic!("expected two hx-post attributes in:\n{}", editor.body);
    };
    let salt_id = salt.get().to_string();

    let response = send(
        app(&db),
        htmx_post(
            save_uri,
            &[
                ("text", "1 tsk salt"),
                ("food_id", &salt_id),
                ("amount", "6"),
                ("unit", "g"),
            ],
        ),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{save_uri}");
    assert_eq!(stored_match(&db, id, 0).await, Some((salt, 6.0)));

    let response = send(app(&db), htmx_post(remove_uri, &[("text", "1 tsk salt")])).await;
    assert_eq!(response.status, StatusCode::OK, "{remove_uri}");
    assert_eq!(stored_match(&db, id, 0).await, None);
}

#[tokio::test]
async fn saving_without_a_food_shows_the_editor_again() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let organic = insert_food(&db, "Nötfärs ekologisk", [210.0, 19.5, 0.0, 14.0]).await;
    let mut draft = draft("Köttbullar", 2);
    draft.ingredients = vec![ingredient(None, "500 g nötfärs", None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");

    for fields in [
        vec![
            ("text", "500 g nötfärs"),
            ("amount", "500,5"),
            ("unit", "g"),
            ("q", "nötfärs"),
        ],
        vec![
            ("text", "500 g nötfärs"),
            ("food_id", ""),
            ("amount", "500,5"),
            ("unit", "g"),
            ("q", "nötfärs"),
        ],
        vec![
            ("text", "500 g nötfärs"),
            ("food_id", "abc"),
            ("amount", "500,5"),
            ("unit", "g"),
            ("q", "nötfärs"),
        ],
    ] {
        let response = send(app(&db), htmx_post(&uri, &fields)).await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{fields:?}"
        );
        assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
        assert_fragment(&response);
        assert!(
            response.body.starts_with(&panel_root(0, false)),
            "{}",
            response.body
        );
        assert_in_order(
            &response,
            &[
                r#"<input id="food-search-0" type="search" name="q" value="nötfärs" "#,
                r##"<fieldset hx-target:inherited="#food-amount-0" aria-describedby="food-error-0">"##,
                &food_radio(beef, false),
                &food_radio(organic, false),
                "</fieldset>",
                r#"<input type="hidden" name="text" value="500 g nötfärs">"#,
                r#"<input id="amount-0" name="amount" type="text" inputmode="decimal" autocomplete="off" value="500,5" hx-get="#,
                r#"<select id="unit-0" name="unit" hx-get="#,
                r#"<option value="g" selected>g</option>"#,
                "</select>",
                r#"<small id="food-error-0" class="form-errors food-error">Choose a food.</small>"#,
                r#"<button type="submit">Save</button>"#,
            ],
        );
        assert_lacks(&response, " checked");
        assert_lacks(&response, "Amount must be");
        assert_lacks(&response, "Units for this food");
        assert_eq!(stored_match(&db, id, 0).await, None);
    }
}

#[tokio::test]
async fn saving_an_invalid_amount_shows_the_editor_again() {
    let db = database().await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let whipping = insert_food(&db, "Vispgrädde", [340.0, 2.1, 3.0, 36.0]).await;
    let mut draft = draft("Sås", 2);
    draft.ingredients = vec![ingredient(None, "2 dl grädde", Some((cream, 200.0)))];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");
    let whipping_id = whipping.get().to_string();

    let dl = add_unit(&db, whipping, "dl", 100.0).await;
    let dl_value = format!("u{dl}");

    for amount in ["", "0", "-1", "abc", "NaN", "inf", "0,000001"] {
        let response = send(
            app(&db),
            htmx_post(
                &uri,
                &[
                    ("text", "2 dl grädde"),
                    ("food_id", &whipping_id),
                    ("amount", amount),
                    ("unit", &dl_value),
                    ("q", "grädde"),
                ],
            ),
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{amount}"
        );
        // The stored food stays first, and the posted food stays checked.
        assert_in_order(
            &response,
            &[
                r#"name="q" value="grädde" "#,
                r##"<fieldset hx-target:inherited="#food-amount-0">"##,
                &food_radio(cream, false),
                &food_radio(whipping, true),
                &format!(
                    r#"<input id="amount-0" name="amount" type="text" inputmode="decimal" autocomplete="off" value="{amount}" aria-invalid="true" aria-describedby="amount-error-0" hx-get="#
                ),
                r#"<small id="amount-error-0">Amount must be a number greater than 0.</small>"#,
                r#"<select id="unit-0" name="unit" hx-get="#,
                &format!(r#"<option value="{dl_value}" selected>dl</option>"#),
                &format!(r#"<a href="/foods/{whipping_id}">Units for this food</a>"#),
                ">Remove match</button>",
            ],
        );
        assert_lacks(&response, "Choose a food.");
        assert_lacks(&response, "Choose a unit.");
        assert_eq!(stored_match(&db, id, 0).await, Some((cream, 200.0)));
    }

    // An amount whose grams overflow is invalid too.
    let response = send(
        app(&db),
        htmx_post(
            &uri,
            &[
                ("text", "2 dl grädde"),
                ("food_id", &whipping_id),
                ("amount", "1e306"),
                ("unit", "kg"),
                ("q", "grädde"),
            ],
        ),
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            r#"value="1e306" aria-invalid="true""#,
            "Amount must be a number greater than 0.",
            r#"<option value="kg" selected>kg</option>"#,
        ],
    );
    assert_eq!(stored_match(&db, id, 0).await, Some((cream, 200.0)));

    // No food and an invalid amount: the first check wins.
    let response = send(
        app(&db),
        htmx_post(
            &uri,
            &[
                ("text", "2 dl grädde"),
                ("amount", "x"),
                ("unit", "g"),
                ("q", ""),
            ],
        ),
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            r##"<fieldset hx-target:inherited="#food-amount-0" aria-describedby="food-error-0">"##,
            &food_radio(cream, false),
            r#"autocomplete="off" value="x" hx-get="#,
            "Choose a food.",
        ],
    );
    assert_lacks(&response, "Amount must be");
}

#[tokio::test]
async fn saving_an_unknown_food_shows_the_editor_again() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Köttbullar", 2);
    draft.ingredients = vec![ingredient(None, "500 g nötfärs", None)];
    let id = create(&db, &draft).await;
    let unknown = (beef.get() + 1).to_string();

    let response = send(
        app(&db),
        htmx_post(
            &format!("/recipes/{id}/ingredients/0"),
            &[
                ("text", "500 g nötfärs"),
                ("food_id", &unknown),
                ("amount", "500"),
                ("unit", "g"),
                ("q", "nötfärs"),
            ],
        ),
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_fragment(&response);
    assert_in_order(
        &response,
        &[
            &panel_root(0, false),
            r#"name="q" value="nötfärs" "#,
            r##"<fieldset hx-target:inherited="#food-amount-0" aria-describedby="food-error-0">"##,
            &food_radio(beef, false),
            r#"autocomplete="off" value="500" hx-get="#,
            "Choose a food.",
        ],
    );
    assert_lacks(&response, " checked");
    assert_eq!(stored_match(&db, id, 0).await, None);
}

#[tokio::test]
async fn saving_with_a_unit_stores_amount_times_its_weight() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "2 burk krossade tomater", None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");
    let food_id = tomatoes.get().to_string();
    let burk = format!("u{burk}");

    for (amount, unit, grams, shown) in [
        ("2", burk.as_str(), 800.0, "800"),
        ("1,5", burk.as_str(), 600.0, "600"),
        ("0.5", "kg", 500.0, "500"),
        // Rounded to 3 decimals: 0.07 × 100 is 7.000000000000001.
        ("0,07", "hg", 7.0, "7"),
        ("12,5", "g", 12.5, "12.5"),
    ] {
        let response = send(
            app(&db),
            htmx_post(
                &uri,
                &[
                    ("text", "2 burk krossade tomater"),
                    ("food_id", &food_id),
                    ("amount", amount),
                    ("unit", unit),
                    ("q", "krossade tomater"),
                ],
            ),
        )
        .await;

        assert_eq!(response.status, StatusCode::OK, "{amount} {unit}");
        assert_contains(
            &response,
            &line_text(
                "2 burk krossade tomater",
                Some(&format!("Krossade tomater · {shown} g")),
            ),
        );
        assert_eq!(
            stored_match(&db, id, 0).await,
            Some((tomatoes, grams)),
            "{amount} {unit}"
        );
    }
}

#[tokio::test]
async fn saving_change_unchanged_rounds_the_stored_grams() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 33.333_33))),
        ingredient(None, "1 nypa salt", Some((salt, 0.0004))),
    ];
    let id = create(&db, &draft).await;
    let food_id = salt.get().to_string();

    for (position, text, shown) in [(0, "1 tsk salt", "33.33333"), (1, "1 nypa salt", "0.0004")] {
        let editor = send(
            app(&db),
            htmx_request(&format!("/recipes/{id}/ingredients/{position}/edit"), None),
        )
        .await;
        assert_in_order(
            &editor,
            &[
                &format!(
                    r#"<input id="amount-{position}" name="amount" type="text" inputmode="decimal" autocomplete="off" value="{shown}" hx-get="#
                ),
                r#"<option value="g" selected>g</option>"#,
            ],
        );

        let response = send(
            app(&db),
            htmx_post(
                &format!("/recipes/{id}/ingredients/{position}"),
                &[
                    ("text", text),
                    ("food_id", &food_id),
                    ("amount", shown),
                    ("unit", "g"),
                    ("q", "salt"),
                ],
            ),
        )
        .await;

        if position == 0 {
            assert_eq!(response.status, StatusCode::OK, "{}", response.body);
            assert_eq!(stored_match(&db, id, 0).await, Some((salt, 33.333)));
        } else {
            // Below 0.0005 g the rounded grams are 0.
            assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_contains(&response, "Amount must be a number greater than 0.");
            assert_eq!(stored_match(&db, id, 1).await, Some((salt, 0.0004)));
        }
    }
}

#[tokio::test]
async fn saving_a_unit_the_food_doesnt_have_shows_the_editor_again() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let passata = insert_food(&db, "Passerade tomater", [30.0, 1.4, 5.0, 0.2]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    let paket = add_unit(&db, passata, "paket", 500.0).await;
    let deleted = add_unit(&db, passata, "dl", 100.0).await;
    recipe_db::delete_food_unit(&db, passata, FoodUnitId::new(deleted))
        .await
        .unwrap();
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "2 burk tomater", Some((tomatoes, 800.0)))];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");
    let passata_id = passata.get().to_string();
    let (burk, paket, deleted) = (
        format!("u{burk}"),
        format!("u{paket}"),
        format!("u{deleted}"),
    );

    // A unit of another food, posted for example from an old page.
    for unit in [
        burk.as_str(),
        &deleted,
        "",
        "u",
        "uabc",
        "burk",
        "G",
        "gram",
    ] {
        let response = send(
            app(&db),
            htmx_post(
                &uri,
                &[
                    ("text", "2 burk tomater"),
                    ("food_id", &passata_id),
                    ("amount", "2"),
                    ("unit", unit),
                    ("q", "tomater"),
                ],
            ),
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{unit:?}"
        );
        assert_fragment(&response);
        // The editor comes back with the checked food's units.
        assert_in_order(
            &response,
            &[
                &food_radio(tomatoes, false),
                &food_radio(passata, true),
                r#"<input id="amount-0" name="amount" type="text" inputmode="decimal" autocomplete="off" value="2" hx-get="#,
                r#"<select id="unit-0" name="unit" aria-invalid="true" aria-describedby="unit-error-0" hx-get="#,
                r#"<option value="g" selected>g</option>"#,
                r#"<option value="hg">hg</option>"#,
                r#"<option value="kg">kg</option>"#,
                &format!(r#"<option value="{paket}">paket</option>"#),
                "</select>",
                r#"<small id="unit-error-0">Choose a unit.</small>"#,
                // The figures are for the `g` the select falls back to,
                // which a second Save would send.
                &preview(
                    0,
                    "= <strong>2 g</strong> · 1 kcal · 0.0 g protein",
                    Some(passata),
                ),
            ],
        );
        assert_lacks(&response, ">burk</option>");
        assert_lacks(&response, "Choose a food.");
        assert_lacks(&response, "Amount must be");
        assert_eq!(stored_match(&db, id, 0).await, Some((tomatoes, 800.0)));
    }
}

#[tokio::test]
async fn saving_an_invalid_amount_and_unit_shows_only_the_amount_message() {
    let db = database().await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let whipping = insert_food(&db, "Vispgrädde", [340.0, 2.1, 3.0, 36.0]).await;
    let mut draft = draft("Sås", 2);
    draft.ingredients = vec![ingredient(None, "2 dl grädde", Some((cream, 200.0)))];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");
    let whipping_id = whipping.get().to_string();

    // The amount is checked before the unit.
    let response = send(
        app(&db),
        htmx_post(
            &uri,
            &[
                ("text", "2 dl grädde"),
                ("food_id", &whipping_id),
                ("amount", "abc"),
                ("unit", "uabc"),
                ("q", "grädde"),
            ],
        ),
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            r#"value="abc" aria-invalid="true""#,
            "Amount must be a number greater than 0.",
            r#"<select id="unit-0" name="unit" hx-get="#,
        ],
    );
    assert_lacks(&response, "Choose a unit.");
    assert_eq!(stored_match(&db, id, 0).await, Some((cream, 200.0)));
}

#[tokio::test]
async fn saving_an_unknown_food_with_a_food_unit_asks_for_a_food() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "2 burk krossade tomater", None)];
    let id = create(&db, &draft).await;
    let unknown = (tomatoes.get() + 1).to_string();
    let burk = format!("u{burk}");

    let response = send(
        app(&db),
        htmx_post(
            &format!("/recipes/{id}/ingredients/0"),
            &[
                ("text", "2 burk krossade tomater"),
                ("food_id", &unknown),
                ("amount", "abc"),
                ("unit", &burk),
                ("q", "krossade tomater"),
            ],
        ),
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            &food_radio(tomatoes, false),
            r#"autocomplete="off" value="abc" hx-get="#,
            r#"<option value="g" selected>g</option>"#,
            "Choose a food.",
        ],
    );
    assert_lacks(&response, "Choose a unit.");
    assert_lacks(&response, "Amount must be");
    assert_lacks(&response, "Units for this food");
    assert_eq!(stored_match(&db, id, 0).await, None);
}

#[tokio::test]
async fn saving_or_removing_a_changed_line_returns_409() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", Some((salt, 5.0)))];
    let id = create(&db, &draft).await;
    let salt_id = salt.get().to_string();
    let save = format!("/recipes/{id}/ingredients/0");
    let remove = format!("/recipes/{id}/ingredients/0/remove");

    for (uri, fields) in [
        (
            &save,
            vec![
                ("text", "2 tsk salt"),
                ("food_id", &salt_id),
                ("amount", "6"),
                ("unit", "g"),
            ],
        ),
        // A stale line wins over invalid fields.
        (
            &save,
            vec![("text", "2 tsk salt"), ("amount", "abc"), ("unit", "g")],
        ),
        (
            &save,
            vec![("food_id", &salt_id), ("amount", "6"), ("unit", "g")],
        ),
        (&remove, vec![("text", "2 tsk salt")]),
        (&remove, vec![]),
    ] {
        let response = send(app(&db), htmx_post(uri, &fields)).await;

        assert_changed(&response, id);
        assert_eq!(
            stored_match(&db, id, 0).await,
            Some((salt, 5.0)),
            "{fields:?}"
        );
    }
}

#[tokio::test]
async fn saving_or_removing_past_the_end_returns_409() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", Some((salt, 5.0)))];
    let id = create(&db, &draft).await;
    let salt_id = salt.get().to_string();

    for (uri, fields) in [
        (
            format!("/recipes/{id}/ingredients/1"),
            vec![
                ("text", "1 tsk salt"),
                ("food_id", &salt_id),
                ("amount", "6"),
                ("unit", "g"),
            ],
        ),
        (
            format!("/recipes/{id}/ingredients/1/remove"),
            vec![("text", "1 tsk salt")],
        ),
    ] {
        let response = send(app(&db), htmx_post(&uri, &fields)).await;

        assert_changed(&response, id);
    }
    assert_eq!(stored_match(&db, id, 0).await, Some((salt, 5.0)));
}

#[tokio::test]
async fn saving_or_removing_returns_404_for_unknown_recipe_or_malformed_position() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", None)];
    let id = create(&db, &draft).await;
    let salt_id = salt.get().to_string();
    let fields = [
        ("text", "1 tsk salt"),
        ("food_id", &salt_id),
        ("amount", "5"),
        ("unit", "g"),
    ];

    for uri in [
        "/recipes/999/ingredients/0".to_owned(),
        format!("/recipes/0{id}/ingredients/0"),
        format!("/recipes/{id}/ingredients/abc"),
        format!("/recipes/{id}/ingredients/01"),
        format!("/recipes/{id}/ingredients/-1"),
        "/recipes/999/ingredients/0/remove".to_owned(),
        format!("/recipes/0{id}/ingredients/0/remove"),
        format!("/recipes/{id}/ingredients/abc/remove"),
        format!("/recipes/{id}/ingredients/01/remove"),
    ] {
        let response = send(app(&db), htmx_post(&uri, &fields)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
    assert_eq!(stored_match(&db, id, 0).await, None);
}

#[tokio::test]
async fn new_recipe_form_is_empty_with_four_servings() {
    let db = database().await;

    let response = get(app(&db), "/recipes/new").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>New recipe – Recipe app</title>");
    assert_contains(&response, "<h1>New recipe</h1>");
    assert_contains(&response, r#"<form method="post" action="/recipes">"#);
    assert_contains(
        &response,
        r#"<input id="name" name="name" type="text" value="" required>"#,
    );
    assert_contains(
        &response,
        r#"name="servings" type="number" min="1" max="4294967295" step="1" value="4" required>"#,
    );
    for field in [
        "prep_minutes",
        "cook_minutes",
        "total_minutes",
        "source_url",
    ] {
        assert_contains(&response, &format!(r#"name="{field}""#));
    }
    for field in ["description", "ingredients", "steps"] {
        assert_contains(
            &response,
            &format!(r#"<textarea id="{field}" name="{field}""#),
        );
    }
    assert_contains(
        &response,
        r#"<a href="/recipes" role="button" class="secondary outline">Cancel</a>"#,
    );
    assert_lacks(&response, "aria-invalid");
    assert_lacks(&response, "wasn't saved");
}

#[tokio::test]
async fn creating_a_recipe_stores_it_and_redirects_to_it() {
    let db = database().await;

    let response = post_form(
        app(&db),
        "/recipes",
        &[
            ("name", " Köttbullar "),
            ("description", "Klassiskt."),
            ("servings", " 6 "),
            ("source_url", "https://example.com/kottbullar"),
            ("prep_minutes", "20"),
            ("cook_minutes", ""),
            ("total_minutes", "60"),
            (
                "ingredients",
                "- 500 g färs\r\n\r\n# Sås\r\n2 dl grädde\r\n#\r\nsalt",
            ),
            ("steps", "1. Blanda.\n2) Rulla.\n# Sås\n3. Koka upp."),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let recipes = recipe_db::list_recipes(&db).await.unwrap();
    assert_eq!(recipes.len(), 1);
    let id = recipes[0].summary.id;
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{}", id.get())
    );

    let recipe = recipe_db::get_recipe(&db, id)
        .await
        .unwrap()
        .unwrap()
        .recipe;
    assert_eq!(recipe.name.as_str(), "Köttbullar");
    assert_eq!(recipe.description.unwrap().as_str(), "Klassiskt.");
    assert_eq!(recipe.servings.get(), 6);
    assert_eq!(
        recipe.source_url.unwrap().as_str(),
        "https://example.com/kottbullar"
    );
    assert_eq!(recipe.times, Times::new(Some(20), None, Some(60)).unwrap());
    let ingredients: Vec<_> = recipe
        .ingredients
        .iter()
        .map(|i| (i.section(), i.text(), i.food().is_some()))
        .collect();
    assert_eq!(
        ingredients,
        [
            (None, "500 g färs", false),
            (Some("Sås"), "2 dl grädde", false),
            (None, "salt", false),
        ]
    );
    let steps: Vec<_> = recipe
        .steps
        .iter()
        .map(|s| (s.section(), s.text()))
        .collect();
    assert_eq!(
        steps,
        [
            (None, "Blanda."),
            (None, "Rulla."),
            (Some("Sås"), "Koka upp."),
        ]
    );

    let page = get(app(&db), header(&response, &header::LOCATION)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_contains(&page, "<h1>Köttbullar</h1>");
}

#[tokio::test]
async fn invalid_new_recipe_shows_the_form_again_with_messages() {
    let db = database().await;

    let response = post_form(
        app(&db),
        "/recipes",
        &[
            ("name", "  "),
            ("description", "Med \"citat\" & <b>"),
            ("servings", "4 st"),
            ("source_url", "www.example.com"),
            ("prep_minutes", "0"),
            ("cook_minutes", "15"),
            ("total_minutes", "x"),
            ("ingredients", "# Sås\n2 dl grädde"),
            ("steps", "1. Koka."),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_full_page(&response);
    assert_contains(&response, "The recipe wasn't saved.");
    assert_contains(&response, r#"<form method="post" action="/recipes">"#);
    for (field, message) in [
        ("name", "Name is required."),
        ("servings", "Servings must be a whole number of at least 1."),
        (
            "source_url",
            "The source URL must start with http:// or https://.",
        ),
        (
            "prep_minutes",
            "Prep time must be a whole number of minutes, at least 1.",
        ),
        (
            "total_minutes",
            "Total time must be a whole number of minutes, at least 1.",
        ),
    ] {
        assert_contains(
            &response,
            &format!(r#"aria-invalid="true" aria-describedby="{field}-error">"#),
        );
        assert_contains(
            &response,
            &format!(r#"<small id="{field}-error">{message}</small>"#),
        );
    }
    assert_lacks(&response, "cook_minutes-error");
    assert_lacks(&response, "Cook time must");

    // Everything typed is kept, escaped.
    assert_contains(&response, r#"name="name" type="text" value="  ""#);
    assert_contains(
        &response,
        "Med &#34;citat&#34; &#38; &#60;b&#62;</textarea>",
    );
    assert_contains(&response, r#"value="4 st""#);
    assert_contains(&response, r#"value="www.example.com""#);
    assert_contains(
        &response,
        r#"name="prep_minutes" type="number" min="1" max="4294967295" step="1" value="0""#,
    );
    assert_contains(
        &response,
        r#"name="cook_minutes" type="number" min="1" max="4294967295" step="1" value="15">"#,
    );
    assert_contains(&response, r#"value="x""#);
    assert_contains(&response, "# Sås\n2 dl grädde</textarea>");
    assert_contains(&response, "1. Koka.</textarea>");

    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 0);
}

#[tokio::test]
async fn new_recipe_post_with_missing_fields_shows_the_form() {
    let db = database().await;

    let response = post_form(app(&db), "/recipes", &[("description", "Bara text")]).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_full_page(&response);
    assert_contains(
        &response,
        r#"<small id="name-error">Name is required.</small>"#,
    );
    assert_contains(
        &response,
        r#"<small id="servings-error">Servings must be a whole number of at least 1.</small>"#,
    );
    assert_contains(&response, "Bara text</textarea>");
    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 0);
}

#[tokio::test]
async fn shown_again_description_keeps_its_leading_newline() {
    let db = database().await;

    let response = post_form(
        app(&db),
        "/recipes",
        &[("servings", "4"), ("description", "\nAndra raden")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Browsers drop one newline right after `<textarea>`, so the template
    // writes one before the text and the typed newline survives.
    assert_contains(&response, "rows=\"3\">\n\nAndra raden</textarea>");
}

#[tokio::test]
async fn edit_form_is_prefilled_in_the_text_format() {
    let db = database().await;
    let mut draft = draft("Köttbullar", 6);
    draft.description = Description::new("Klassiskt.\n<b>Gott</b>");
    draft.source_url = Some(SourceUrl::new("https://example.com/kottbullar").unwrap());
    draft.times = Times::new(Some(20), None, Some(75)).unwrap();
    draft.ingredients = vec![
        ingredient(None, "500 g färs", None),
        ingredient(Some("Sås"), "2 dl grädde", None),
        ingredient(None, "salt", None),
    ];
    draft.steps = vec![step(None, "Blanda."), step(Some("Sås"), "Koka\nupp.")];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}/edit")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Edit recipe – Recipe app</title>");
    assert_contains(&response, "<h1>Edit recipe</h1>");
    assert_contains(
        &response,
        &format!(r#"<form method="post" action="/recipes/{id}">"#),
    );
    assert_contains(
        &response,
        &format!(r#"<a href="/recipes/{id}" role="button" class="secondary outline">Cancel</a>"#),
    );
    assert_contains(
        &response,
        r#"<input id="name" name="name" type="text" value="Köttbullar" required>"#,
    );
    assert_contains(
        &response,
        "rows=\"3\">\nKlassiskt.\n&#60;b&#62;Gott&#60;/b&#62;</textarea>",
    );
    assert_contains(
        &response,
        r#"name="servings" type="number" min="1" max="4294967295" step="1" value="6" required>"#,
    );
    assert_contains(&response, r#"value="https://example.com/kottbullar""#);
    assert_contains(
        &response,
        r#"name="prep_minutes" type="number" min="1" max="4294967295" step="1" value="20">"#,
    );
    assert_contains(
        &response,
        r#"name="cook_minutes" type="number" min="1" max="4294967295" step="1" value="">"#,
    );
    assert_contains(
        &response,
        r#"name="total_minutes" type="number" min="1" max="4294967295" step="1" value="75">"#,
    );
    assert_contains(
        &response,
        "500 g färs\n# Sås\n2 dl grädde\n#\nsalt</textarea>",
    );
    assert_contains(&response, "Blanda.\n# Sås\nKoka upp.</textarea>");
    assert_lacks(&response, "aria-invalid");
    assert_lacks(&response, "wasn't saved");
}

#[tokio::test]
async fn editing_a_recipe_updates_it_and_keeps_unchanged_matches() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [100.0, 1.0, 1.0, 1.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.times = Times::new(Some(10), None, None).unwrap();
    draft.ingredients = vec![
        ingredient(None, "200 g testmat", Some((food, 200.0))),
        ingredient(None, "100 g mer testmat", Some((food, 100.0))),
    ];
    draft.steps = vec![step(None, "Koka.")];
    let id = create(&db, &draft).await;

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}"),
        &[
            ("name", "Ny gryta"),
            ("description", ""),
            ("servings", "4"),
            ("source_url", ""),
            ("prep_minutes", ""),
            ("cook_minutes", "30"),
            ("total_minutes", ""),
            ("ingredients", "# Bas\n- 200 g testmat\n150 g mer testmat"),
            ("steps", "1. Fräs.\n2. Koka."),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{id}")
    );

    let recipe = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .recipe;
    assert_eq!(recipe.name.as_str(), "Ny gryta");
    assert_eq!(recipe.description, None);
    assert_eq!(recipe.servings.get(), 4);
    assert_eq!(recipe.times, Times::new(None, Some(30), None).unwrap());
    let ingredients: Vec<_> = recipe
        .ingredients
        .iter()
        .map(|i| {
            (
                i.section(),
                i.text(),
                i.food().map(|(food, grams)| (food.id, grams.get())),
            )
        })
        .collect();
    assert_eq!(
        ingredients,
        [
            (Some("Bas"), "200 g testmat", Some((food, 200.0))),
            (Some("Bas"), "150 g mer testmat", None),
        ]
    );
    let steps: Vec<_> = recipe.steps.iter().map(Step::text).collect();
    assert_eq!(steps, ["Fräs.", "Koka."]);
}

#[tokio::test]
async fn saving_the_edit_form_unchanged_keeps_matches_of_text_it_rewrites() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [100.0, 1.0, 1.0, 1.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "- salt", Some((food, 5.0))),
        ingredient(None, "2 dl\ngrädde", Some((food, 200.0))),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}/edit")).await;
    assert_eq!(response.status, StatusCode::OK);
    let shown = "- salt\n2 dl grädde";
    assert_contains(&response, &format!("{shown}</textarea>"));

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}"),
        &[("name", "Gryta"), ("servings", "2"), ("ingredients", shown)],
    )
    .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);

    let recipe = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .recipe;
    let ingredients: Vec<_> = recipe
        .ingredients
        .iter()
        .map(|i| {
            (
                i.text(),
                i.food().map(|(food, grams)| (food.id, grams.get())),
            )
        })
        .collect();
    assert_eq!(
        ingredients,
        [
            ("salt", Some((food, 5.0))),
            ("2 dl grädde", Some((food, 200.0))),
        ]
    );
}

#[tokio::test]
async fn invalid_edit_shows_the_form_again_and_keeps_the_recipe() {
    let db = database().await;
    let id = create(&db, &draft("Gryta", 2)).await;

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}"),
        &[("name", ""), ("servings", "0"), ("steps", "Koka.")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_full_page(&response);
    assert_contains(&response, "<h1>Edit recipe</h1>");
    assert_contains(
        &response,
        &format!(r#"<form method="post" action="/recipes/{id}">"#),
    );
    assert_contains(
        &response,
        r#"<small id="name-error">Name is required.</small>"#,
    );
    assert_contains(
        &response,
        r#"<small id="servings-error">Servings must be a whole number of at least 1.</small>"#,
    );
    assert_contains(&response, r#"value="0""#);
    assert_contains(&response, "Koka.</textarea>");

    let recipe = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .recipe;
    assert_eq!(recipe.name.as_str(), "Gryta");
    assert_eq!(recipe.servings.get(), 2);
}

#[tokio::test]
async fn editing_an_unknown_or_malformed_recipe_returns_404_page() {
    let db = database().await;
    let id = create(&db, &draft("Finns", 2)).await;
    let valid = [("name", "Ny"), ("servings", "2")];
    let invalid = [("name", ""), ("servings", "0")];

    for uri in [
        "/recipes/999/edit".to_owned(),
        "/recipes/abc/edit".to_owned(),
        format!("/recipes/+{id}/edit"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }

    for (uri, fields) in [
        ("/recipes/999", &valid),
        ("/recipes/999", &invalid),
        ("/recipes/abc", &valid),
    ] {
        let response = post_form(app(&db), uri, fields).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri} {fields:?}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }

    let recipe = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .recipe;
    assert_eq!(recipe.name.as_str(), "Finns");
}

#[tokio::test]
async fn archived_recipe_can_be_edited_and_stays_archived() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let form = get(app(&db), &format!("/recipes/{id}/edit")).await;
    assert_eq!(form.status, StatusCode::OK);
    assert_contains(&form, r#"name="name" type="text" value="Gammal""#);

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}"),
        &[("name", "Ny"), ("servings", "3")],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let stored = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.recipe.name.as_str(), "Ny");
    assert_eq!(stored.recipe.servings.get(), 3);
    assert!(stored.archived_at.is_some());
}

#[tokio::test]
async fn edit_post_that_isnt_a_form_returns_404_for_unknown_recipe() {
    let db = database().await;
    let id = create(&db, &draft("Finns", 2)).await;
    let json_post = |uri: &str| {
        Request::post(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"name":"Ny"}"#))
            .unwrap()
    };

    for uri in ["/recipes/999", "/recipes/abc"] {
        let response = send(app(&db), json_post(uri)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }

    // An existing recipe still gets the extractor's rejection.
    let response = send(app(&db), json_post(&format!("/recipes/{id}"))).await;
    assert_eq!(response.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

/// A hand-written page shaped like a recipe site: a `@graph` with a
/// `Recipe` whose texts look like the form format.
const RECIPE_PAGE: &str = r#"<!DOCTYPE html>
<html lang="sv"><head><title>Testgryta</title>
<script type="application/ld+json">{
  "@context": "https://schema.org",
  "@graph": [
    {"@type": "WebSite", "name": "Exempelköket"},
    {
      "@type": "Recipe",
      "name": "Testgryta med r&ouml;dbetor",
      "description": "En enkel gryta.",
      "recipeYield": "4 portioner",
      "prepTime": "PT15M",
      "cookTime": "PT1H",
      "totalTime": "PT1H15M",
      "recipeIngredient": ["- 2 st rödbetor", "1 dl grädde &amp; salt"],
      "recipeInstructions": [
        {"@type": "HowToStep", "text": "1. Skala rödbetorna."},
        {"@type": "HowToSection", "name": "Grytan", "itemListElement": [
          {"@type": "HowToStep", "text": "2. Koka i 20 min."},
          {"@type": "HowToStep", "text": "• Smaka av."}
        ]},
        {"@type": "HowToSection", "name": "Servering", "itemListElement": ["Toppa med grädde."]},
        {"@type": "HowToStep", "text": "Servera."}
      ]
    }
  ]
}</script>
</head><body><h1>Testgryta</h1></body></html>"#;

const NO_YIELD_PAGE: &str = r#"<html><head>
<script type="application/ld+json">{"@type": "Recipe", "name": "Utan portioner"}</script>
</head><body></body></html>"#;

const NO_RECIPE_PAGE: &str = r#"<html><head>
<script type="application/ld+json">{"@type": "WebSite", "name": "Exempelköket"}</script>
</head><body><p>Ingen recept här.</p></body></html>"#;

/// A page shaped like a recipe site's category page: an `ItemList` of
/// recipe links and no `Recipe`.
const RECIPE_LIST_PAGE: &str = r#"<html><head>
<script type="application/ld+json">[
  {"@type": "Corporation", "name": "Exempelköket"},
  {"@type": "ItemList", "itemListElement": [
    {"@type": "ListItem", "position": 1, "url": "https://example.com/recept/kottbullar"},
    {"@type": "ListItem", "position": 2, "url": "https://example.com/recept/pannkakor"}
  ]},
  {"@type": "Article", "headline": "Köttbullar"}
]</script>
</head><body><p>Många recept här.</p></body></html>"#;

/// A recipe page named after the `User-Agent` the request came with.
async fn user_agent_page(headers: HeaderMap) -> impl axum::response::IntoResponse {
    let user_agent = headers
        .get(header::USER_AGENT)
        .map_or_else(String::new, |value| {
            String::from_utf8_lossy(value.as_bytes()).into_owned()
        });
    let recipe = serde_json::json!({ "@type": "Recipe", "name": user_agent }).to_string();
    (
        [(header::CONTENT_TYPE, "text/html")],
        format!(r#"<script type="application/ld+json">{recipe}</script>"#),
    )
}

/// Serves the fixture pages on a free port of `127.0.0.1` until the test
/// ends, and returns the base URL. Any other path is a 404. The import runs
/// `fetch` in `spawn_blocking`, so the test runtime is free to serve it.
async fn serve_pages() -> String {
    let html = |page: &'static str| {
        axum::routing::get(move || async move { ([(header::CONTENT_TYPE, "text/html")], page) })
    };
    let pages = Router::new()
        .route("/recipe", html(RECIPE_PAGE))
        .route("/no-yield", html(NO_YIELD_PAGE))
        .route("/no-recipe", html(NO_RECIPE_PAGE))
        .route("/recipe-list", html(RECIPE_LIST_PAGE))
        .route(
            "/forbidden",
            axum::routing::get(|| async { StatusCode::FORBIDDEN }),
        )
        .route("/user-agent", axum::routing::get(user_agent_page));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, pages).await.unwrap() });
    format!("http://{address}")
}

/// Unescapes askama's HTML escaping.
fn unescape(text: &str) -> String {
    text.replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&#60;", "<")
        .replace("&#62;", ">")
        .replace("&#38;", "&")
}

/// The value of the form input `name`, as a browser would post it.
#[track_caller]
fn input_value(response: &TestResponse, name: &str) -> String {
    let start = response
        .body
        .find(&format!(r#"name="{name}""#))
        .unwrap_or_else(|| panic!("missing input {name}"));
    let rest = &response.body[start..];
    let rest = &rest[rest.find(r#"value=""#).unwrap() + r#"value=""#.len()..];
    unescape(&rest[..rest.find('"').unwrap()])
}

/// The text of the textarea `name`, without the newline after the opening
/// tag, as a browser would post it.
#[track_caller]
fn textarea_value(response: &TestResponse, name: &str) -> String {
    let start = response
        .body
        .find(&format!(r#"<textarea id="{name}""#))
        .unwrap_or_else(|| panic!("missing textarea {name}"));
    let rest = &response.body[start..];
    let rest = &rest[rest.find(">\n").unwrap() + 2..];
    unescape(&rest[..rest.find("</textarea>").unwrap()])
}

#[tokio::test]
async fn recipe_list_links_to_the_import() {
    let db = database().await;

    let response = get(app(&db), "/recipes").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        r#"<a href="/recipes/import" role="button" class="secondary">Import from URL</a>"#,
    );
}

#[tokio::test]
async fn import_form_has_a_url_field() {
    let db = database().await;

    let response = get(app(&db), "/recipes/import").await;

    assert_eq!(response.status, StatusCode::OK);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_full_page(&response);
    assert_contains(&response, "<title>Import recipe – Recipe app</title>");
    assert_contains(
        &response,
        r#"<form method="post" action="/recipes/import">"#,
    );
    assert_contains(
        &response,
        r#"<input id="url" name="url" type="url" value="" required>"#,
    );
    assert_contains(&response, r#"<button type="submit">Import</button>"#);
    assert_lacks(&response, "role=\"alert\"");
}

#[tokio::test]
async fn importing_a_page_fills_in_the_new_recipe_form() {
    let db = database().await;
    let url = format!("{}/recipe", serve_pages().await);

    let response = post_form(
        app(&db),
        "/recipes/import",
        &[("url", &format!("  {url} "))],
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<h1>New recipe</h1>");
    assert_contains(&response, r#"<form method="post" action="/recipes">"#);
    assert_lacks(&response, "aria-invalid");
    assert_lacks(&response, "wasn't saved");
    assert_eq!(input_value(&response, "name"), "Testgryta med rödbetor");
    assert_eq!(textarea_value(&response, "description"), "En enkel gryta.");
    assert_eq!(input_value(&response, "servings"), "4");
    assert_eq!(input_value(&response, "source_url"), url);
    assert_eq!(input_value(&response, "prep_minutes"), "15");
    assert_eq!(input_value(&response, "cook_minutes"), "60");
    assert_eq!(input_value(&response, "total_minutes"), "75");
    assert_contains(
        &response,
        "- 2 st rödbetor\n1 dl grädde &#38; salt</textarea>",
    );
    assert_eq!(
        textarea_value(&response, "steps"),
        "1. Skala rödbetorna.\n# Grytan\n2. Koka i 20 min.\n• Smaka av.\n\
         # Servering\nToppa med grädde.\n#\nServera."
    );
    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 0);
}

#[tokio::test]
async fn an_imported_recipe_without_a_yield_leaves_servings_empty() {
    let db = database().await;
    let url = format!("{}/no-yield", serve_pages().await);

    let response = post_form(app(&db), "/recipes/import", &[("url", &url)]).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(input_value(&response, "name"), "Utan portioner");
    assert_eq!(input_value(&response, "servings"), "");
    assert_eq!(input_value(&response, "prep_minutes"), "");
    assert_eq!(textarea_value(&response, "ingredients"), "");
    assert_eq!(textarea_value(&response, "steps"), "");
}

#[tokio::test]
async fn the_import_fetches_the_page_as_curl() {
    let db = database().await;
    let url = format!("{}/user-agent", serve_pages().await);

    let response = post_form(app(&db), "/recipes/import", &[("url", &url)]).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(input_value(&response, "name"), "curl/8.7.1");
}

#[tokio::test]
async fn a_saved_import_has_the_steps_and_sections_of_the_page() {
    let db = database().await;
    let url = format!("{}/recipe", serve_pages().await);
    let imported = post_form(app(&db), "/recipes/import", &[("url", &url)]).await;
    assert_eq!(imported.status, StatusCode::OK);

    let fields: Vec<(&str, String)> = [
        "name",
        "servings",
        "source_url",
        "prep_minutes",
        "cook_minutes",
        "total_minutes",
    ]
    .into_iter()
    .map(|name| (name, input_value(&imported, name)))
    .chain(
        ["description", "ingredients", "steps"]
            .into_iter()
            .map(|name| (name, textarea_value(&imported, name))),
    )
    .collect();
    let fields: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let response = post_form(app(&db), "/recipes", &fields).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER, "{}", response.body);
    let recipes = recipe_db::list_recipes(&db).await.unwrap();
    assert_eq!(recipes.len(), 1);
    let recipe = recipe_db::get_recipe(&db, recipes[0].summary.id)
        .await
        .unwrap()
        .unwrap()
        .recipe;
    assert_eq!(recipe.name.as_str(), "Testgryta med rödbetor");
    assert_eq!(recipe.description.unwrap().as_str(), "En enkel gryta.");
    assert_eq!(recipe.servings.get(), 4);
    assert_eq!(recipe.source_url.unwrap().as_str(), url);
    assert_eq!(
        recipe.times,
        Times::new(Some(15), Some(60), Some(75)).unwrap()
    );
    let ingredients: Vec<_> = recipe
        .ingredients
        .iter()
        .map(|i| (i.section(), i.text()))
        .collect();
    assert_eq!(
        ingredients,
        [(None, "2 st rödbetor"), (None, "1 dl grädde & salt")]
    );
    let steps: Vec<_> = recipe
        .steps
        .iter()
        .map(|s| (s.section(), s.text()))
        .collect();
    assert_eq!(
        steps,
        [
            (None, "Skala rödbetorna."),
            (Some("Grytan"), "Koka i 20 min."),
            (Some("Grytan"), "Smaka av."),
            (Some("Servering"), "Toppa med grädde."),
            (None, "Servera."),
        ]
    );
}

#[tokio::test]
async fn a_failed_import_shows_the_form_again_with_the_url_and_a_message() {
    let db = database().await;
    let base = serve_pages().await;
    // A port that nothing listens on.
    let closed = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}/recipe", listener.local_addr().unwrap())
    };
    let cases = [
        (
            "inte en url".to_owned(),
            "Enter a valid http:// or https:// URL.",
        ),
        (
            "ftp://example.com/recept".to_owned(),
            "Enter a valid http:// or https:// URL.",
        ),
        (String::new(), "Enter a valid http:// or https:// URL."),
        (
            "http://".to_owned(),
            "Enter a valid http:// or https:// URL.",
        ),
        (
            format!("{base}/missing"),
            "The page couldn't be fetched: the site answered with status 404.",
        ),
        (
            closed,
            "The page couldn't be fetched. Check the URL and try again.",
        ),
        (
            format!("{base}/forbidden"),
            "The site blocks automatic import. Enter the recipe by hand instead.",
        ),
        (
            format!("{base}/no-recipe"),
            "No recipe found on that page. Some sites add their recipes with JavaScript, \
             which the import can't read.",
        ),
        (
            format!("{base}/recipe-list"),
            "That page lists several recipes. Open one of them and import its address.",
        ),
        (
            "http://10.0.0.1/recipe".to_owned(),
            "That address is on a private network and can't be imported from.",
        ),
    ];

    for (url, message) in cases {
        capture_logs();

        let response = post_form(app(&db), "/recipes/import", &[("url", &url)]).await;

        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{url}");
        assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
        assert_full_page(&response);
        assert_contains(&response, "<h1>Import recipe</h1>");
        assert_contains(
            &response,
            &format!(
                r#"name="url" type="url" value="{url}" required aria-invalid="true" aria-describedby="url-error">"#
            ),
        );
        assert_contains(
            &response,
            &format!(
                r#"<small id="url-error" role="alert">{}</small>"#,
                message.replace('\'', "&#39;")
            ),
        );
        let logs = take_logs();
        assert!(logs.contains("WARN"), "{url}: {logs}");
        assert!(logs.contains("recipe import failed"), "{url}: {logs}");
        assert!(logs.contains(&format!("url={url:?}")), "{url}: {logs}");
        if url.starts_with("http://10.0.0.1/") {
            // The address from the error, not just the one in the URL.
            assert!(
                logs.contains("the address 10.0.0.1 is not a public address"),
                "{url}: {logs}"
            );
        }
    }
    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 0);
}

/// Stores a recipe named `name` with the source URL `url` and returns its id.
async fn create_with_source(db: &SqlitePool, name: &str, url: &str) -> i64 {
    let mut draft = draft(name, 2);
    draft.source_url = Some(SourceUrl::new(url).unwrap());
    create(db, &draft).await
}

/// The source URL of the fixture recipe page, written differently but with
/// the same comparison key.
fn variant_of_recipe_url(base: &str) -> String {
    let address = base.strip_prefix("http://").unwrap();
    format!("HTTP://{address}/recipe/?utm_source=x#top")
}

#[tokio::test]
async fn importing_a_page_already_imported_shows_a_notice_with_links() {
    let db = database().await;
    let base = serve_pages().await;
    let id = create_with_source(&db, "Rödbetsgryta", &variant_of_recipe_url(&base)).await;

    let response = post_form(
        app(&db),
        "/recipes/import",
        &[("url", &format!("{base}/recipe"))],
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>New recipe</h1>",
            r#"<div class="duplicate-notice" role="status">"#,
            "<p>You've already imported this page:</p>",
            &format!(r#"<li><a href="/recipes/{id}">Rödbetsgryta</a></li>"#),
            r#"<form method="post" action="/recipes">"#,
        ],
    );
    assert_lacks(&response, "(archived)");
    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_duplicate_notice_marks_archived_recipes() {
    let db = database().await;
    let base = serve_pages().await;
    let active = create_with_source(&db, "Rödbetsgryta", &variant_of_recipe_url(&base)).await;
    let archived = create_with_source(&db, "Gammal gryta", &format!("{base}/recipe")).await;
    recipe_db::archive_recipe(&db, RecipeId::new(archived))
        .await
        .unwrap();

    let response = post_form(
        app(&db),
        "/recipes/import",
        &[("url", &format!("{base}/recipe"))],
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            r#"<div class="duplicate-notice" role="status">"#,
            &format!(r#"<li><a href="/recipes/{archived}">Gammal gryta</a> (archived)</li>"#),
            &format!(r#"<li><a href="/recipes/{active}">Rödbetsgryta</a></li>"#),
        ],
    );
}

#[tokio::test]
async fn importing_a_new_page_shows_no_duplicate_notice() {
    let db = database().await;
    let base = serve_pages().await;
    create_with_source(&db, "Annan gryta", &format!("{base}/no-yield")).await;
    create(&db, &draft("Utan källa", 2)).await;

    let response = post_form(
        app(&db),
        "/recipes/import",
        &[("url", &format!("{base}/recipe"))],
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<h1>New recipe</h1>");
    assert_lacks(&response, "duplicate-notice");
}

#[tokio::test]
async fn new_recipe_form_shows_no_duplicate_notice() {
    let db = database().await;
    let base = serve_pages().await;
    create_with_source(&db, "Rödbetsgryta", &format!("{base}/recipe")).await;

    let response = get(app(&db), "/recipes/new").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<h1>New recipe</h1>");
    assert_lacks(&response, "duplicate-notice");
}

#[tokio::test]
async fn a_failed_save_of_an_imported_url_shows_no_duplicate_notice() {
    let db = database().await;
    let base = serve_pages().await;
    let url = format!("{base}/recipe");
    create_with_source(&db, "Rödbetsgryta", &url).await;

    let response = post_form(
        app(&db),
        "/recipes",
        &[
            ("name", ""),
            ("description", ""),
            ("servings", "4"),
            ("source_url", &url),
            ("prep_minutes", ""),
            ("cook_minutes", ""),
            ("total_minutes", ""),
            ("ingredients", ""),
            ("steps", ""),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, "wasn't saved");
    assert_eq!(input_value(&response, "source_url"), url);
    assert_lacks(&response, "duplicate-notice");
    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 1);
}

/// Adds a unit to a food and returns its id.
async fn add_unit(db: &SqlitePool, food: FoodId, name: &str, grams: f64) -> i64 {
    recipe_db::add_food_unit(
        db,
        food,
        &UnitName::new(name).unwrap(),
        Grams::new(grams).unwrap(),
    )
    .await
    .unwrap()
    .get()
}

/// The food's units as name and grams, in list order.
async fn units(db: &SqlitePool, food: FoodId) -> Vec<(String, f64)> {
    recipe_db::list_food_units(db, food)
        .await
        .unwrap()
        .into_iter()
        .map(|unit| (unit.name.as_str().to_owned(), unit.grams.get()))
        .collect()
}

/// A field of a unit form on the food page, up to its `required`, so a test
/// can check the value. `key` is the unit's id, or `new` for "Add unit".
fn unit_input(key: &str, field: &str, value: &str) -> String {
    let inputmode = if field == "grams" {
        r#" inputmode="decimal""#
    } else {
        ""
    };
    format!(
        r#"<input id="unit-{key}-{field}" name="{field}" type="text"{inputmode} autocomplete="off" value="{value}" required"#
    )
}

#[tokio::test]
async fn food_page_shows_the_food_its_nutrients_and_units() {
    let db = database().await;
    let food = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    sqlx::query("UPDATE food SET name_en = 'Crushed tomatoes' WHERE id = ?")
        .bind(food.get())
        .execute(&db)
        .await
        .unwrap();
    let paket = add_unit(&db, food, "paket", 500.0).await;
    let burk = add_unit(&db, food, "burk", 400.0).await;
    let dl = add_unit(&db, food, "dl", 102.5).await;
    let id = food.get();

    let response = get(app(&db), &format!("/foods/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Krossade tomater – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            "<h1>Krossade tomater</h1>",
            r#"<p class="food-name-en" lang="en">Crushed tomatoes</p>"#,
            "<h2>Nutrients per 100 g</h2>",
            r#"<tr><th scope="row">Energy</th><td>24 kcal</td></tr>"#,
            r#"<tr><th scope="row">Protein</th><td>1.2 g</td></tr>"#,
            r#"<tr><th scope="row">Carbs</th><td>3.5 g</td></tr>"#,
            r#"<tr><th scope="row">Fat</th><td>0.2 g</td></tr>"#,
            "<h2>Units</h2>",
            &format!(r#"<form method="post" action="/foods/{id}/units/{burk}">"#),
            &unit_input(&burk.to_string(), "name", "burk"),
            &unit_input(&burk.to_string(), "grams", "400"),
            &format!(
                r#"formaction="/foods/{id}/units/{burk}/delete" formnovalidate>Delete</button>"#
            ),
            &format!(r#"<form method="post" action="/foods/{id}/units/{dl}">"#),
            &unit_input(&dl.to_string(), "name", "dl"),
            &unit_input(&dl.to_string(), "grams", "102.5"),
            &format!(r#"<form method="post" action="/foods/{id}/units/{paket}">"#),
            &unit_input(&paket.to_string(), "name", "paket"),
            &unit_input(&paket.to_string(), "grams", "500"),
            "<h2>Add unit</h2>",
            &format!(r#"<form method="post" action="/foods/{id}/units">"#),
            &unit_input("new", "name", ""),
            &unit_input("new", "grams", ""),
            r#"<button type="submit">Add unit</button>"#,
        ],
    );
    assert_lacks(&response, "Removed from Livsmedelsverket");
    assert_lacks(&response, "No units yet.");
    assert_lacks(&response, "aria-invalid");
}

#[tokio::test]
async fn food_page_without_units_or_english_name_says_so() {
    let db = database().await;
    let food = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;

    let response = get(app(&db), &format!("/foods/{}", food.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "No units yet.");
    assert_lacks(&response, "food-name-en");
    assert_lacks(&response, "food-units");
    assert_contains(&response, &unit_input("new", "name", ""));
}

#[tokio::test]
async fn food_page_of_a_removed_food_has_a_note_and_editable_units() {
    let db = database().await;
    let food = insert_food(&db, "Gammal ost", [350.0, 25.0, 0.0, 28.0]).await;
    let bit = add_unit(&db, food, "bit", 20.0).await;
    sqlx::query("UPDATE food SET removed_at = '2026-01-01T00:00:00Z' WHERE id = ?")
        .bind(food.get())
        .execute(&db)
        .await
        .unwrap();
    let id = food.get();

    let response = get(app(&db), &format!("/foods/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>Gammal ost</h1>",
            r#"<p class="food-removed">Removed from Livsmedelsverket."#,
            "<h2>Units</h2>",
            &unit_input(&bit.to_string(), "name", "bit"),
        ],
    );

    let uri = format!("/foods/{id}/units/{bit}");
    let response = post_form(app(&db), &uri, &[("name", "bit"), ("grams", "25")]).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let uri = format!("/foods/{id}/units");
    let response = post_form(app(&db), &uri, &[("name", "skiva"), ("grams", "10")]).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        units(&db, food).await,
        [("bit".to_owned(), 25.0), ("skiva".to_owned(), 10.0)]
    );

    let uri = format!("/foods/{id}/units/{bit}/delete");
    let response = post_form(app(&db), &uri, &[]).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(units(&db, food).await, [("skiva".to_owned(), 10.0)]);
}

#[tokio::test]
async fn adding_a_unit_stores_it_and_redirects_to_the_food_page() {
    let db = database().await;
    let food = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.2]).await;
    let id = food.get();

    let response = post_form(
        app(&db),
        &format!("/foods/{id}/units"),
        &[("name", "  stor   burk. "), ("grams", "1,5")],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert_eq!(units(&db, food).await, [("stor burk".to_owned(), 1.5)]);

    let page = get(app(&db), &format!("/foods/{id}")).await;
    let unit = recipe_db::list_food_units(&db, food).await.unwrap()[0]
        .id
        .get()
        .to_string();
    assert_contains(&page, &unit_input(&unit, "name", "stor burk"));
    assert_contains(&page, &unit_input(&unit, "grams", "1.5"));
}

const NAME_EMPTY: &str = "Enter a name.";
const NAME_TOO_LONG: &str = "The name can be at most 30 characters.";
const NAME_BUILT_IN: &str = "g, hg and kg are built in. Choose another name.";
const NAME_DUPLICATE: &str = "This food already has a unit with that name.";
const GRAMS_INVALID: &str = "Grams must be a number greater than 0.";

/// Checks that a unit field shows the typed value, and the message if any.
#[track_caller]
fn assert_unit_field(
    response: &TestResponse,
    key: &str,
    field: &str,
    value: &str,
    message: Option<&str>,
) {
    let input = unit_input(key, field, value);
    match message {
        Some(message) => {
            assert_contains(
                response,
                &format!(
                    r#"{input} aria-invalid="true" aria-describedby="unit-{key}-{field}-error">"#
                ),
            );
            assert_contains(
                response,
                &format!(r#"<small id="unit-{key}-{field}-error">{message}</small>"#),
            );
        }
        None => assert_contains(response, &format!("{input}>")),
    }
}

#[tokio::test]
async fn adding_an_invalid_unit_shows_the_page_again_with_the_typed_values() {
    let db = database().await;
    let food = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;
    add_unit(&db, food, "Burk", 400.0).await;
    add_unit(&db, food, "ägg", 55.0).await;
    let before = units(&db, food).await;
    let long = "a".repeat(31);
    let cases = [
        ("", "55", Some(NAME_EMPTY), None),
        ("   ", "55", Some(NAME_EMPTY), None),
        ("..", "55", Some(NAME_EMPTY), None),
        (long.as_str(), "55", Some(NAME_TOO_LONG), None),
        ("G", "55", Some(NAME_BUILT_IN), None),
        ("kg.", "55", Some(NAME_BUILT_IN), None),
        ("burk", "55", Some(NAME_DUPLICATE), None),
        ("Ägg", "55", Some(NAME_DUPLICATE), None),
        ("st", "0", None, Some(GRAMS_INVALID)),
        ("st", "-1", None, Some(GRAMS_INVALID)),
        ("st", "abc", None, Some(GRAMS_INVALID)),
        ("st", "NaN", None, Some(GRAMS_INVALID)),
        ("st", "inf", None, Some(GRAMS_INVALID)),
        ("st", "", None, Some(GRAMS_INVALID)),
        ("", "abc", Some(NAME_EMPTY), Some(GRAMS_INVALID)),
    ];

    for (name, grams, name_error, grams_error) in cases {
        let response = post_form(
            app(&db),
            &format!("/foods/{}/units", food.get()),
            &[("name", name), ("grams", grams)],
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name:?} {grams:?}"
        );
        assert_full_page(&response);
        assert_contains(&response, "<h1>Ägg</h1>");
        assert_unit_field(&response, "new", "name", name, name_error);
        assert_unit_field(&response, "new", "grams", grams, grams_error);
        assert_eq!(units(&db, food).await, before, "{name:?} {grams:?}");
    }
}

#[tokio::test]
async fn adding_a_unit_with_a_missing_field_shows_messages() {
    let db = database().await;
    let food = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;

    let response = post_form(app(&db), &format!("/foods/{}/units", food.get()), &[]).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_unit_field(&response, "new", "name", "", Some(NAME_EMPTY));
    assert_unit_field(&response, "new", "grams", "", Some(GRAMS_INVALID));
    assert_eq!(units(&db, food).await, []);
}

#[tokio::test]
async fn changing_a_unit_stores_it_and_redirects_to_the_food_page() {
    let db = database().await;
    let food = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.2]).await;
    let burk = add_unit(&db, food, "burk", 400.0).await;
    add_unit(&db, food, "paket", 500.0).await;
    let id = food.get();

    // Its own name in another case is allowed.
    let response = post_form(
        app(&db),
        &format!("/foods/{id}/units/{burk}"),
        &[("name", "Burk."), ("grams", "390,5")],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert_eq!(
        units(&db, food).await,
        [("Burk".to_owned(), 390.5), ("paket".to_owned(), 500.0)]
    );
}

#[tokio::test]
async fn changing_a_unit_to_invalid_values_shows_them_in_its_form() {
    let db = database().await;
    let food = insert_food(&db, "Vetemjöl", [340.0, 10.0, 70.0, 1.5]).await;
    let burk = add_unit(&db, food, "burk", 400.0).await;
    let dl = add_unit(&db, food, "dl", 60.0).await;
    let before = units(&db, food).await;
    let cases = [
        ("BURK", "70", Some(NAME_DUPLICATE), None),
        ("", "70", Some(NAME_EMPTY), None),
        ("hg", "70", Some(NAME_BUILT_IN), None),
        ("dl", "0", None, Some(GRAMS_INVALID)),
        ("dl", "1,5,3", None, Some(GRAMS_INVALID)),
    ];

    for (name, grams, name_error, grams_error) in cases {
        let response = post_form(
            app(&db),
            &format!("/foods/{}/units/{dl}", food.get()),
            &[("name", name), ("grams", grams)],
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name:?} {grams:?}"
        );
        assert_full_page(&response);
        let dl = dl.to_string();
        assert_unit_field(&response, &dl, "name", name, name_error);
        assert_unit_field(&response, &dl, "grams", grams, grams_error);
        // The other forms keep their stored or empty values.
        let burk = burk.to_string();
        assert_unit_field(&response, &burk, "name", "burk", None);
        assert_unit_field(&response, &burk, "grams", "400", None);
        assert_unit_field(&response, "new", "name", "", None);
        assert_eq!(units(&db, food).await, before, "{name:?} {grams:?}");
    }
}

#[tokio::test]
async fn deleting_a_unit_removes_it_and_redirects_to_the_food_page() {
    let db = database().await;
    let food = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.2]).await;
    let burk = add_unit(&db, food, "burk", 400.0).await;
    add_unit(&db, food, "paket", 500.0).await;
    let id = food.get();

    // The Delete button posts the unit's form fields too; they are ignored.
    let response = post_form(
        app(&db),
        &format!("/foods/{id}/units/{burk}/delete"),
        &[("name", ""), ("grams", "abc")],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert_eq!(units(&db, food).await, [("paket".to_owned(), 500.0)]);
}

#[tokio::test]
async fn food_routes_return_404_for_unknown_or_malformed_ids() {
    let db = database().await;
    let food = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;
    let other = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let st = add_unit(&db, food, "st", 55.0).await;
    let dl = add_unit(&db, other, "dl", 103.0).await;
    let id = food.get();
    assert_eq!(
        get(app(&db), &format!("/foods/{id}")).await.status,
        StatusCode::OK
    );

    for uri in [
        "/foods/999".to_owned(),
        "/foods/abc".to_owned(),
        "/foods/1.5".to_owned(),
        "/foods/99999999999999999999".to_owned(),
        format!("/foods/+{id}"),
        format!("/foods/00{id}"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }

    let valid = [("name", "bit"), ("grams", "10")];
    let invalid = [("name", ""), ("grams", "0")];
    let posts = [
        // An unknown or malformed food.
        "/foods/999/units".to_owned(),
        "/foods/abc/units".to_owned(),
        format!("/foods/+{id}/units"),
        format!("/foods/999/units/{st}"),
        format!("/foods/999/units/{st}/delete"),
        // A unit of another food.
        format!("/foods/{id}/units/{dl}"),
        format!("/foods/{id}/units/{dl}/delete"),
        // An unknown or malformed unit.
        format!("/foods/{id}/units/999"),
        format!("/foods/{id}/units/999/delete"),
        format!("/foods/{id}/units/abc"),
        format!("/foods/{id}/units/abc/delete"),
        format!("/foods/{id}/units/+{st}"),
        format!("/foods/{id}/units/0{st}/delete"),
    ];
    for uri in &posts {
        for fields in [&valid[..], &invalid[..]] {
            let response = post_form(app(&db), uri, fields).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri} {fields:?}");
            assert_full_page(&response);
        }
    }
    assert_eq!(units(&db, food).await, [("st".to_owned(), 55.0)]);
    assert_eq!(units(&db, other).await, [("dl".to_owned(), 103.0)]);
}

#[tokio::test]
async fn food_page_escapes_unit_names() {
    let db = database().await;
    let food = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;

    let response = post_form(
        app(&db),
        &format!("/foods/{}/units", food.get()),
        &[("name", r#""<b>st</b>" &"#), ("grams", "55")],
    )
    .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);

    let response = get(app(&db), &format!("/foods/{}", food.get())).await;

    assert_contains(
        &response,
        r#"value="&#34;&#60;b&#62;st&#60;/b&#62;&#34; &#38;" required>"#,
    );
    assert_lacks(&response, "<b>");
}

/// A row of the foods list: its link to the page with the food picked,
/// which htmx pushes, its panel request, `aria-current` on the picked food,
/// its values per 100 g and its recipe badge. `&` is escaped as in the
/// HTML.
fn food_row(
    href: &str,
    current: bool,
    id: FoodId,
    name: &str,
    kcal: &str,
    protein: &str,
    recipes: u32,
) -> String {
    let href = href.replace('&', "&#38;");
    let current = if current {
        r#" aria-current="true""#
    } else {
        ""
    };
    let badge = match recipes {
        0 => String::new(),
        1 => r#" <span class="badge">1 recipe</span>"#.to_owned(),
        n => format!(r#" <span class="badge">{n} recipes</span>"#),
    };
    format!(
        r##"<li><a href="{href}" hx-get="/foods/{}/panel" hx-target="#food-panel" hx-push-url="{href}" hx-status:4xx="push:false"{current}><span>{name}{badge}</span><span class="num">{kcal}</span><span class="num">{protein} g</span></a></li>"##,
        id.get()
    )
}

/// The link of a food's row on the page with `shown` foods and the query
/// `q`, with the food picked. `q` is URL-encoded as in the app.
fn food_href(q: &str, id: FoodId, shown: usize) -> String {
    let q = if q.is_empty() {
        String::new()
    } else {
        format!("{}&", serde_urlencoded::to_string([("q", q)]).unwrap())
    };
    format!("/foods?{q}food={}&shown={shown}", id.get())
}

/// The header above the foods list.
fn foods_list_head(label: &str) -> String {
    format!(
        r#"<div class="pick-head"><span>{label} · per 100 g</span><span class="num">kcal</span><span class="num">protein</span></div>"#
    )
}

/// The "Show more" item, with its link and the URL of the next rows. `&` is
/// escaped as in the HTML.
fn more_item(href: &str, fragment: &str, count: usize, total: &str) -> String {
    format!(
        r#"<li class="more"><a href="{}" role="button" class="secondary outline more-button" hx-get="{}" hx-target="closest li" hx-swap="outerHTML">Show {count} more of {total}</a></li>"#,
        href.replace('&', "&#38;"),
        fragment.replace('&', "&#38;")
    )
}

fn food_rows(response: &TestResponse) -> usize {
    response.body.matches(r#"<li><a href="/foods?"#).count()
}

async fn remove_food(db: &SqlitePool, food: FoodId) {
    sqlx::query("UPDATE food SET removed_at = '2026-01-01T00:00:00Z' WHERE id = ?")
        .bind(food.get())
        .execute(db)
        .await
        .unwrap();
}

/// Inserts `count` foods named "Mat 001", "Mat 002" and on, in that order
/// A–Ö, and returns their ids.
async fn insert_numbered_foods(db: &SqlitePool, count: usize) -> Vec<FoodId> {
    let mut ids = Vec::new();
    for n in 1..=count {
        ids.push(insert_food(db, &format!("Mat {n:03}"), [100.0, 1.0, 1.0, 1.0]).await);
    }
    ids
}

#[tokio::test]
async fn foods_page_lists_every_food_a_to_o_without_removed_ones() {
    let db = database().await;
    let orts = insert_food(&db, "Örtsalt", [0.0, 0.0, 0.0, 0.0]).await;
    let agg = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;
    let al = insert_food(&db, "Ål rökt", [300.0, 18.25, 0.0, 25.0]).await;
    let banan = insert_food(&db, "Banan", [95.0, 1.1, 21.0, 0.3]).await;
    let apelsin = insert_food(&db, "apelsin", [47.0, 0.9, 9.0, 0.1]).await;
    let removed = insert_food(&db, "Borttagen", [10.0, 1.0, 1.0, 1.0]).await;
    remove_food(&db, removed).await;

    let response = get(app(&db), "/foods").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Foods – Recipe app</title>");
    assert_contains(&response, "<h1>Foods</h1>\n  <p>5 foods</p>");
    assert_contains(
        &response,
        r#"<form class="foods-search" method="get" action="/foods">"#,
    );
    assert_contains(
        &response,
        r##"<input id="food-q" type="search" name="q" value="" placeholder="Search foods, in Swedish or English" aria-label="Search foods" autocomplete="off" hx-get="/foods/list" hx-trigger="input changed delay:300ms, search" hx-target="#food-list" hx-include="closest form">"##,
    );
    assert_contains(
        &response,
        &format!(
            r#"<input type="hidden" name="food" value="{}">"#,
            apelsin.get()
        ),
    );
    assert_in_order(
        &response,
        &[
            r#"<div id="food-list">"#,
            &foods_list_head("All 5 foods, A–Ö"),
            r#"<ul class="pick-list">"#,
            &food_row(
                &food_href("", apelsin, 100),
                true,
                apelsin,
                "apelsin",
                "47",
                "0.9",
                0,
            ),
            &food_row(
                &food_href("", banan, 100),
                false,
                banan,
                "Banan",
                "95",
                "1.1",
                0,
            ),
            &food_row(
                &food_href("", al, 100),
                false,
                al,
                "Ål rökt",
                "300",
                "18.2",
                0,
            ),
            &food_row(
                &food_href("", agg, 100),
                false,
                agg,
                "Ägg",
                "140",
                "12.0",
                0,
            ),
            &food_row(
                &food_href("", orts, 100),
                false,
                orts,
                "Örtsalt",
                "0",
                "0.0",
                0,
            ),
            "</ul>",
        ],
    );
    assert_lacks(&response, "Borttagen");
    assert_lacks(&response, "more-button");
    assert_eq!(food_rows(&response), 5);
}

#[tokio::test]
async fn foods_list_badges_count_the_recipes_that_use_a_food() {
    let db = database().await;
    let agg = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;
    let mjolk = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let smor = insert_food(&db, "Smör", [740.0, 0.6, 0.6, 82.0]).await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let recipe = |name: &str, foods: &[FoodId]| {
        let mut draft = draft(name, 4);
        draft.ingredients = foods
            .iter()
            .map(|&food| ingredient(None, "1 st", Some((food, 50.0))))
            .collect();
        draft
    };
    create(&db, &recipe("Pannkakor", &[agg, mjolk, agg])).await;
    create(&db, &recipe("Omelett", &[agg])).await;
    let archived = create(&db, &recipe("Kaka", &[smor, mjolk])).await;
    recipe_db::archive_recipe(&db, RecipeId::new(archived))
        .await
        .unwrap();

    let response = get(app(&db), "/foods").await;

    assert_contains(
        &response,
        &food_row(
            &food_href("", agg, 100),
            false,
            agg,
            "Ägg",
            "140",
            "12.0",
            2,
        ),
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("", mjolk, 100),
            true,
            mjolk,
            "Mjölk",
            "60",
            "3.5",
            1,
        ),
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("", smor, 100),
            false,
            smor,
            "Smör",
            "740",
            "0.6",
            0,
        ),
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("", salt, 100),
            false,
            salt,
            "Salt",
            "0",
            "0.0",
            0,
        ),
    );
}

#[tokio::test]
async fn foods_page_searches_and_lists_the_ranked_matches() {
    let db = database().await;
    let krossade = insert_food(&db, "Tomater krossade", [24.0, 1.2, 3.5, 0.2]).await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;
    let removed = insert_food(&db, "Tomat gammal", [18.0, 0.9, 2.6, 0.2]).await;
    remove_food(&db, removed).await;

    let response = get(app(&db), "/foods?q=tomat").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<p>3 foods</p>");
    assert_contains(&response, r#"name="q" value="tomat""#);
    assert_in_order(
        &response,
        &[
            &foods_list_head("2 foods"),
            &food_row(
                &food_href("tomat", tomat, 100),
                true,
                tomat,
                "Tomat",
                "18",
                "0.9",
                0,
            ),
            &food_row(
                &food_href("tomat", krossade, 100),
                false,
                krossade,
                "Tomater krossade",
                "24",
                "1.2",
                0,
            ),
        ],
    );
    assert_lacks(&response, "Gurka");
    assert_lacks(&response, "gammal");
    assert_eq!(food_rows(&response), 2);
}

#[tokio::test]
async fn foods_search_with_only_short_words_lists_every_food() {
    let db = database().await;
    insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    for uri in ["/foods?q=", "/foods?q=to+ma", "/foods?q=++"] {
        let response = get(app(&db), uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_contains(&response, &foods_list_head("All 2 foods, A–Ö"));
        assert_eq!(food_rows(&response), 2, "{uri}");
    }
}

#[tokio::test]
async fn foods_search_without_matches_says_so() {
    let db = database().await;
    insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;

    let response = get(app(&db), "/foods?q=%3Cb%3Ezzz").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        r#"<p class="empty-results">No foods match “&#60;b&#62;zzz”.</p>"#,
    );
    assert_lacks(&response, "<b>");
    assert_lacks(&response, "pick-list");
}

#[tokio::test]
async fn foods_page_without_foods_says_so() {
    let db = database().await;

    let response = get(app(&db), "/foods").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<p>0 foods</p>");
    assert_contains(
        &response,
        r#"<p class="empty-results">There are no foods yet.</p>"#,
    );
}

#[tokio::test]
async fn foods_page_shows_100_foods_and_a_link_to_more() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 250).await;

    let first = ids[0].get();
    let response = get(app(&db), "/foods").await;

    assert_eq!(food_rows(&response), 100);
    assert_contains(&response, &foods_list_head("All 250 foods, A–Ö"));
    assert_in_order(
        &response,
        &[
            &food_row(
                &food_href("", ids[0], 100),
                true,
                ids[0],
                "Mat 001",
                "100",
                "1.0",
                0,
            ),
            &food_row(
                &food_href("", ids[99], 100),
                false,
                ids[99],
                "Mat 100",
                "100",
                "1.0",
                0,
            ),
            &more_item(
                &format!("/foods?food={first}&shown=200"),
                &format!("/foods/list?food={first}&offset=100"),
                100,
                "250 foods",
            ),
            "</ul>",
        ],
    );
    assert_lacks(&response, "Mat 101");

    let response = get(app(&db), "/foods?shown=200").await;

    assert_eq!(food_rows(&response), 200);
    assert_in_order(
        &response,
        &[
            &food_row(
                &food_href("", ids[199], 200),
                false,
                ids[199],
                "Mat 200",
                "100",
                "1.0",
                0,
            ),
            &more_item(
                &format!("/foods?food={first}&shown=300"),
                &format!("/foods/list?food={first}&offset=200"),
                50,
                "250 foods",
            ),
        ],
    );
    assert_lacks(&response, "Mat 201");

    // A `shown` past the end shows every food.
    for shown in ["250", "1000"] {
        let response = get(app(&db), &format!("/foods?shown={shown}")).await;

        assert_eq!(food_rows(&response), 250, "{shown}");
        assert_lacks(&response, "more-button");
    }
}

#[tokio::test]
async fn foods_page_with_an_invalid_shown_shows_100_foods() {
    let db = database().await;
    let first = insert_numbered_foods(&db, 150).await[0].get();

    for shown in ["", "abc", "-1", "0", "1.5", "99999999999999999999999"] {
        let response = get(app(&db), &format!("/foods?shown={shown}")).await;

        assert_eq!(response.status, StatusCode::OK, "{shown}");
        assert_eq!(food_rows(&response), 100, "{shown}");
        assert_contains(
            &response,
            &more_item(
                &format!("/foods?food={first}&shown=200"),
                &format!("/foods/list?food={first}&offset=100"),
                50,
                "150 foods",
            ),
        );
    }
}

#[tokio::test]
async fn foods_list_offset_gives_the_next_rows_and_more_link() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 250).await;

    let response = get(app(&db), "/foods/list?offset=100").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_lacks(&response, "pick-head");
    assert_lacks(&response, "<ul");
    assert_eq!(food_rows(&response), 100);
    assert!(
        response.body.trim_start().starts_with(&food_row(
            &food_href("", ids[100], 200),
            false,
            ids[100],
            "Mat 101",
            "100",
            "1.0",
            0
        )),
        "{}",
        response.body
    );
    assert_in_order(
        &response,
        &[
            &food_row(
                &food_href("", ids[199], 200),
                false,
                ids[199],
                "Mat 200",
                "100",
                "1.0",
                0,
            ),
            &more_item(
                "/foods?shown=300",
                "/foods/list?offset=200",
                50,
                "250 foods",
            ),
        ],
    );

    let response = get(app(&db), "/foods/list?offset=200").await;

    assert_eq!(food_rows(&response), 50);
    assert_contains(
        &response,
        &food_row(
            &food_href("", ids[249], 300),
            false,
            ids[249],
            "Mat 250",
            "100",
            "1.0",
            0,
        ),
    );
    assert_lacks(&response, "more-button");

    for offset in ["250", "999"] {
        let response = get(app(&db), &format!("/foods/list?offset={offset}")).await;

        assert_eq!(response.status, StatusCode::OK, "{offset}");
        assert_eq!(response.body.trim(), "", "{offset}");
    }
}

#[tokio::test]
async fn foods_list_is_the_list_fragment_for_the_live_search() {
    let db = database().await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    let response = get(app(&db), "/foods/list?q=tomat").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_lacks(&response, "food-q");
    assert_in_order(
        &response,
        &[
            &foods_list_head("1 food"),
            r#"<ul class="pick-list">"#,
            &food_row(
                &food_href("tomat", tomat, 100),
                false,
                tomat,
                "Tomat",
                "18",
                "0.9",
                0,
            ),
            "</ul>",
        ],
    );
    assert_lacks(&response, "Gurka");

    for uri in [
        "/foods/list",
        "/foods/list?offset=abc",
        "/foods/list?offset=-1",
        "/foods/list?offset=99999999999999999999",
    ] {
        let response = get(app(&db), uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, &foods_list_head("All 2 foods, A–Ö"));
    }

    let response = get(app(&db), "/foods/list?q=zzz").await;

    assert_contains(
        &response,
        r#"<p class="empty-results">No foods match “zzz”.</p>"#,
    );
}

#[tokio::test]
async fn foods_list_without_an_offset_shows_the_first_shown_foods() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 250).await;

    let response = get(app(&db), "/foods/list?shown=200").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_eq!(food_rows(&response), 200);
    assert_in_order(
        &response,
        &[
            &foods_list_head("All 250 foods, A–Ö"),
            r#"<ul class="pick-list">"#,
            &food_row(
                &food_href("", ids[0], 200),
                false,
                ids[0],
                "Mat 001",
                "100",
                "1.0",
                0,
            ),
            &food_row(
                &food_href("", ids[199], 200),
                false,
                ids[199],
                "Mat 200",
                "100",
                "1.0",
                0,
            ),
            &more_item(
                "/foods?shown=300",
                "/foods/list?offset=200",
                50,
                "250 foods",
            ),
            "</ul>",
        ],
    );
    assert_lacks(&response, "Mat 201");
}

#[tokio::test]
async fn foods_search_counts_and_more_links_use_all_matches() {
    let db = database().await;
    let first = insert_numbered_foods(&db, 230).await[0].get();
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    let response = get(app(&db), "/foods?q=mat+00").await;

    // "00" is too short to search for, so every "Mat" food matches.
    assert_eq!(food_rows(&response), 100);
    assert_contains(&response, &foods_list_head("230 foods"));
    assert_contains(&response, "<p>231 foods</p>");
    assert_contains(
        &response,
        &more_item(
            &format!("/foods?q=mat+00&food={first}&shown=200"),
            &format!("/foods/list?q=mat+00&food={first}&offset=100"),
            100,
            "230 foods",
        ),
    );

    let response = get(app(&db), "/foods/list?q=mat+00&offset=200").await;

    assert_eq!(food_rows(&response), 30);
    assert_lacks(&response, "more-button");

    let response = get(app(&db), "/foods?q=mat&shown=200").await;

    assert_eq!(food_rows(&response), 200);
    assert_contains(
        &response,
        &more_item(
            &format!("/foods?q=mat&food={first}&shown=300"),
            &format!("/foods/list?q=mat&food={first}&offset=200"),
            30,
            "230 foods",
        ),
    );
}

#[tokio::test]
async fn foods_page_with_an_unreadable_query_lists_every_food() {
    let db = database().await;
    insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    for uri in ["/foods?q=tomat&q=gurka", "/foods/list?q=tomat&q=gurka"] {
        let response = get(app(&db), uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_contains(&response, &foods_list_head("All 2 foods, A–Ö"));
    }
}

/// Asserts that the foods page has the panel of `food`, open or closed on
/// phones.
#[track_caller]
fn assert_food_panel(response: &TestResponse, open: bool, food: FoodId) {
    let class = if open {
        "food-panel sheet open"
    } else {
        "food-panel sheet"
    };
    assert_in_order(
        response,
        &[
            &format!(r#"<article id="food-panel" class="{class}">"#),
            &format!(
                r#"<div class="food-panel-body" data-food="{}">"#,
                food.get()
            ),
            "</article>",
        ],
    );
    assert_eq!(response.body.matches("data-food=").count(), 1);
}

fn hidden_food_input(food: &str) -> String {
    format!(r#"<input type="hidden" name="food" value="{food}">"#)
}

fn replace_url(response: &TestResponse) -> Option<&str> {
    response
        .headers
        .get("hx-replace-url")
        .map(|value| value.to_str().unwrap())
}

#[tokio::test]
async fn foods_page_with_a_listed_food_shows_its_panel_open() {
    let db = database().await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    let gurka = insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    let response = get(app(&db), &format!("/foods?food={}", tomat.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_food_panel(&response, true, tomat);
    assert_contains(&response, "<h2>Tomat</h2>");
    assert_contains(&response, &hidden_food_input(&tomat.get().to_string()));
    assert_contains(
        &response,
        &food_row(
            &food_href("", tomat, 100),
            true,
            tomat,
            "Tomat",
            "18",
            "0.9",
            0,
        ),
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("", gurka, 100),
            false,
            gurka,
            "Gurka",
            "12",
            "0.6",
            0,
        ),
    );
    assert_eq!(response.body.matches(r#"aria-current="true""#).count(), 1);
    // The backdrop follows the sheet, for `.sheet.open ~ .sheet-backdrop`.
    assert_in_order(
        &response,
        &[
            r#"<article id="food-panel""#,
            r#"<div class="sheet-backdrop"></div>"#,
        ],
    );
}

#[tokio::test]
async fn foods_page_falls_back_to_the_first_food_with_the_sheet_closed() {
    let db = database().await;
    let gurka = insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    let removed = insert_food(&db, "Tomat gammal", [18.0, 0.9, 2.6, 0.2]).await;
    remove_food(&db, removed).await;

    for (uri, first) in [
        ("/foods".to_owned(), gurka),
        ("/foods?food=".to_owned(), gurka),
        ("/foods?food=abc".to_owned(), gurka),
        ("/foods?food=-1".to_owned(), gurka),
        ("/foods?food=99999".to_owned(), gurka),
        (format!("/foods?food={}", removed.get()), gurka),
        (format!("/foods?q=tomat&food={}", gurka.get()), tomat),
        (format!("/foods?q=tomat&food={}", removed.get()), tomat),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_food_panel(&response, false, first);
        assert_contains(&response, &hidden_food_input(&first.get().to_string()));
        assert_contains(&response, r#"aria-current="true""#);
        assert_eq!(
            response.body.matches(r#"aria-current="true""#).count(),
            1,
            "{uri}"
        );
        assert_lacks(&response, "sheet open");
    }
}

#[tokio::test]
async fn foods_page_panel_can_have_a_matching_food_past_the_shown_rows() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 150).await;

    let response = get(app(&db), &format!("/foods?food={}", ids[120].get())).await;

    assert_food_panel(&response, true, ids[120]);
    assert_eq!(food_rows(&response), 100);
    assert_lacks(&response, r#"aria-current="true""#);
    // "Show more" keeps the picked food, so its rows mark it.
    assert_contains(
        &response,
        &more_item(
            &format!("/foods?food={}&shown=200", ids[120].get()),
            &format!("/foods/list?food={}&offset=100", ids[120].get()),
            50,
            "150 foods",
        ),
    );
    let response = get(
        app(&db),
        &format!("/foods/list?food={}&offset=100", ids[120].get()),
    )
    .await;

    assert_contains(
        &response,
        &food_row(
            &food_href("", ids[120], 200),
            true,
            ids[120],
            "Mat 121",
            "100",
            "1.0",
            0,
        ),
    );
    assert_eq!(response.body.matches("aria-current").count(), 1);
    assert_eq!(replace_url(&response), None);
}

#[tokio::test]
async fn foods_page_without_results_asks_to_pick_a_food() {
    let db = database().await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;

    let response = get(app(&db), &format!("/foods?q=zzz&food={}", tomat.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        "<article id=\"food-panel\" class=\"food-panel sheet\">\n    \n    <p class=\"food-panel-empty\">Pick a food to see its values, units and recipes.</p>\n    \n  </article>",
    );
    assert_contains(&response, &hidden_food_input(""));
    assert_lacks(&response, "data-food");
    assert_lacks(&response, "sheet open");
}

#[tokio::test]
async fn foods_rows_link_to_the_page_with_the_query_food_and_shown() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 250).await;

    let response = get(
        app(&db),
        &format!("/foods?q=mat&food={}&shown=200", ids[5].get()),
    )
    .await;

    assert_contains(
        &response,
        &food_row(
            &food_href("mat", ids[0], 200),
            false,
            ids[0],
            "Mat 001",
            "100",
            "1.0",
            0,
        ),
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("mat", ids[5], 200),
            true,
            ids[5],
            "Mat 006",
            "100",
            "1.0",
            0,
        ),
    );
    assert_contains(
        &response,
        &more_item(
            &format!("/foods?q=mat&food={}&shown=300", ids[5].get()),
            &format!("/foods/list?q=mat&food={}&offset=200", ids[5].get()),
            50,
            "250 foods",
        ),
    );

    // Rows from "Show more" link to the page with those rows shown too.
    let response = get(
        app(&db),
        &format!("/foods/list?q=mat&food={}&offset=200", ids[5].get()),
    )
    .await;

    assert_contains(
        &response,
        &food_row(
            &food_href("mat", ids[200], 300),
            false,
            ids[200],
            "Mat 201",
            "100",
            "1.0",
            0,
        ),
    );
}

#[tokio::test]
async fn foods_list_replaces_the_url_and_marks_the_picked_food() {
    let db = database().await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    let gurka = insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    let response = get(
        app(&db),
        &format!("/foods/list?q=tomat&food={}", tomat.get()),
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        replace_url(&response),
        Some(format!("/foods?q=tomat&food={}", tomat.get()).as_str())
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("tomat", tomat, 100),
            true,
            tomat,
            "Tomat",
            "18",
            "0.9",
            0,
        ),
    );

    // The panel keeps a food that isn't in the list, so the URL keeps it
    // too, and no row is marked.
    let response = get(
        app(&db),
        &format!("/foods/list?q=tomat&food={}", gurka.get()),
    )
    .await;

    assert_eq!(
        replace_url(&response),
        Some(format!("/foods?q=tomat&food={}", gurka.get()).as_str())
    );
    assert_lacks(&response, "aria-current");
    assert_contains(
        &response,
        &food_row(
            &food_href("tomat", tomat, 100),
            false,
            tomat,
            "Tomat",
            "18",
            "0.9",
            0,
        ),
    );

    for (uri, url) in [
        ("/foods/list?q=tomat", "/foods?q=tomat"),
        ("/foods/list?q=tomat&food=", "/foods?q=tomat"),
        ("/foods/list?q=tomat&food=abc", "/foods?q=tomat"),
        ("/foods/list", "/foods"),
        (
            "/foods/list?q=r%C3%B6d+l%C3%B6k",
            "/foods?q=r%C3%B6d+l%C3%B6k",
        ),
    ] {
        let response = get(app(&db), uri).await;

        assert_eq!(replace_url(&response), Some(url), "{uri}");
        assert_lacks(&response, "aria-current");
    }
}

/// Adds a recipe with one ingredient matched to `food`.
async fn recipe_using(db: &SqlitePool, name: &str, food: FoodId) -> i64 {
    let mut draft = draft(name, 4);
    draft.ingredients = vec![ingredient(None, "1 st", Some((food, 50.0)))];
    create(db, &draft).await
}

#[tokio::test]
async fn food_panel_shows_values_units_recipes_and_credit() {
    let db = database().await;
    let food = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    sqlx::query("UPDATE food SET name_en = 'Crushed tomatoes', source_id = '1234' WHERE id = ?")
        .bind(food.get())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO food_source (source, version, content_hash, loaded_at)
         VALUES ('livsmedelsverket', '2026-09-15', 'hash', '2026-09-15T00:00:00Z')",
    )
    .execute(&db)
    .await
    .unwrap();
    add_unit(&db, food, "paket", 500.0).await;
    let pasta = recipe_using(&db, "Pasta", food).await;
    let arrabbiata = recipe_using(&db, "Arrabbiata", food).await;
    let archived = recipe_using(&db, "Gammal sås", food).await;
    recipe_db::archive_recipe(&db, RecipeId::new(archived))
        .await
        .unwrap();

    let response = get(app(&db), &format!("/foods/{}/panel", food.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_in_order(
        &response,
        &[
            &format!(
                r#"<div class="food-panel-body" data-food="{}">"#,
                food.get()
            ),
            r#"<div class="food-panel-top">"#,
            r#"<div class="sheet-handle" aria-hidden="true"></div>"#,
            r#"<button type="button" class="sheet-close" aria-label="Close">×</button>"#,
            "<h2>Krossade tomater</h2>",
            r#"<p class="name-en" lang="en">Crushed tomatoes</p>"#,
            "<li><strong>24</strong> kcal</li>",
            "<li><strong>1.2 g</strong> protein</li>",
            "<li><strong>5.0 g</strong> protein / 100 kcal</li>",
            r#"<span class="energy-bar" role="img" aria-label="Energy: 23 % protein, 67 % carbs, 10 % fat" title="Energy: 23 % protein, 67 % carbs, 10 % fat"><span class="e-protein" style="width: 22.9%"></span><span class="e-carbs" style="width: 66.8%"></span><span class="e-fat" style="width: 10.3%"></span></span>"#,
            r#"<span><i class="e-protein"></i>23 % protein</span>"#,
            r#"<span><i class="e-carbs"></i>67 % carbs</span>"#,
            r#"<span><i class="e-fat"></i>10 % fat</span>"#,
            "<thead><tr><th></th><th>100 g</th><th>1 paket (500 g)</th></tr></thead>",
            r#"<tr><th scope="row">Energy</th><td>24 kcal</td><td>120 kcal</td></tr>"#,
            r#"<tr><th scope="row">Protein</th><td>1.2 g</td><td>6.0 g</td></tr>"#,
            r#"<tr><th scope="row">Carbs</th><td>3.5 g</td><td>17.5 g</td></tr>"#,
            r#"<tr><th scope="row">Fat</th><td>0.2 g</td><td>1.2 g</td></tr>"#,
            "<li>1 paket <span>= 500 g</span></li>",
            &format!(r#"<a href="/foods/{}">Edit units</a>"#, food.get()),
            "<h3>In your recipes <small>(2)</small></h3>",
            &format!(r#"<li><a href="/recipes/{arrabbiata}">Arrabbiata</a></li>"#),
            &format!(r#"<li><a href="/recipes/{pasta}">Pasta</a></li>"#),
            r#"<p class="source">Source: <a href="https://www.livsmedelsverket.se/">Livsmedelsverket</a>, food no. 1234, version 2026-09-15 · <a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a></p>"#,
        ],
    );
    assert_lacks(&response, "Gammal sås");
    assert_lacks(&response, "Add a unit");

    // The page has the same panel.
    let page = get(app(&db), &format!("/foods?food={}", food.get())).await;

    assert_contains(&page, response.body.trim());
}

#[tokio::test]
async fn food_panel_leaves_out_what_the_food_doesnt_have() {
    let db = database().await;
    let food = insert_food(&db, "Vatten", [0.0, 0.0, 0.0, 0.0]).await;

    let response = get(app(&db), &format!("/foods/{}/panel", food.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<h2>Vatten</h2>");
    assert_lacks(&response, "name-en");
    assert_contains(&response, "<li><strong>0</strong> kcal</li>");
    assert_lacks(&response, "protein / 100 kcal");
    assert_lacks(&response, "energy-bar");
    assert_lacks(&response, "energy-split");
    assert_contains(&response, "<thead><tr><th></th><th>100 g</th></tr></thead>");
    assert_contains(
        &response,
        r#"<p class="food-panel-note">No units yet. g, hg and kg work for every food.</p>"#,
    );
    assert_contains(
        &response,
        &format!(r#"<a href="/foods/{}">Add a unit</a>"#, food.get()),
    );
    assert_lacks(&response, "unit-chips");
    assert_contains(&response, "<h3>In your recipes</h3>");
    assert_contains(
        &response,
        r#"<p class="food-panel-note">Not used in any recipe.</p>"#,
    );
    // Without a loaded version, the credit leaves the version out.
    assert_contains(
        &response,
        r#"<p class="source">Source: <a href="https://www.livsmedelsverket.se/">Livsmedelsverket</a>, food no. Vatten · <a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a></p>"#,
    );
}

#[tokio::test]
async fn food_panel_escapes_names() {
    let db = database().await;
    let food = insert_food(&db, "<b>Mat</b>", [10.0, 1.0, 1.0, 1.0]).await;
    sqlx::query("UPDATE food SET name_en = '<i>Food</i>' WHERE id = ?")
        .bind(food.get())
        .execute(&db)
        .await
        .unwrap();
    add_unit(&db, food, "<u>st</u>", 50.0).await;

    let response = get(app(&db), &format!("/foods/{}/panel", food.get())).await;

    assert_contains(&response, "<h2>&#60;b&#62;Mat&#60;/b&#62;</h2>");
    assert_lacks(&response, "<b>");
    assert_lacks(&response, "<i>Food");
    assert_lacks(&response, "<u>");
}

#[tokio::test]
async fn food_panel_is_404_for_unknown_removed_or_malformed_foods() {
    let db = database().await;
    let removed = insert_food(&db, "Borttagen", [10.0, 1.0, 1.0, 1.0]).await;
    remove_food(&db, removed).await;

    for uri in [
        "/foods/99999/panel".to_owned(),
        "/foods/abc/panel".to_owned(),
        format!("/foods/{}/panel", removed.get()),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);

        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, "There is nothing at this address.");
    }
}

/// A value field of the food form, up to its `required`.
fn food_value_input(field: &str, value: &str) -> String {
    format!(
        r#"<input id="{field}" name="{field}" type="text" inputmode="decimal" autocomplete="off" value="{value}" required"#
    )
}

/// The name field of the food form, up to its `required`.
fn food_name_input(value: &str) -> String {
    format!(
        r#"<input id="name" name="name" type="text" autocomplete="off" value="{value}" required"#
    )
}

/// A field of the unit row on the new-food form, up to its value.
fn food_unit_input(field: &str, value: &str) -> String {
    let inputmode = if field == "unit_grams" {
        r#" inputmode="decimal""#
    } else {
        ""
    };
    format!(
        r#"<input id="{field}" name="{field}" type="text"{inputmode} autocomplete="off" value="{value}""#
    )
}

/// Checks that a food form field shows `input` as typed, and the message if
/// any, pointed to by `aria-describedby`.
#[track_caller]
fn assert_food_field(response: &TestResponse, input: &str, field: &str, message: Option<&str>) {
    match message {
        Some(message) => {
            assert_contains(
                response,
                &format!(r#"{input} aria-invalid="true" aria-describedby="{field}-error">"#),
            );
            assert_contains(
                response,
                &format!(r#"<small id="{field}-error">{message}</small>"#),
            );
        }
        None => assert_contains(response, &format!("{input}>")),
    }
}

const FOOD_FORM_INVALID: &str = r#"<p class="form-errors" role="alert">The food wasn't saved. Fix the fields marked below.</p>"#;
const FOOD_NAME_EMPTY: &str = "Enter a name.";
const FOOD_NAME_TOO_LONG: &str = "The name can be at most 100 characters.";
const FOOD_NAME_DUPLICATE: &str = "One of your foods already has this name.";
const NOT_A_NUMBER: &str = "Enter a number, such as 12.5.";
const NEGATIVE_VALUE: &str = "Enter 0 or more.";
const KCAL_OVER_LIMIT: &str = "Energy can be at most 900 kcal.";
const MACRO_OVER_LIMIT: &str = "The value can be at most 100 g.";
const MACROS_OVER_LIMIT: &str = "Protein, carbs and fat can be at most 100 g together.";

/// A valid new-food form with an empty unit row, with `changes` applied.
fn food_form<'a>(changes: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut fields = vec![
        ("name", "Proteinbar"),
        ("kcal", "350"),
        ("protein", "30"),
        ("carbs", "40"),
        ("fat", "12"),
        ("unit_name", ""),
        ("unit_grams", ""),
    ];
    for &(key, value) in changes {
        let field = fields.iter_mut().find(|(k, _)| *k == key).unwrap();
        field.1 = value;
    }
    fields
}

/// The value posted for a field of [`food_form`].
fn food_field<'a>(fields: &[(&'a str, &'a str)], key: &str) -> &'a str {
    fields.iter().find(|(k, _)| *k == key).unwrap().1
}

/// The id of the food picked by a redirect to `/foods?food=N`.
fn picked_food(response: &TestResponse) -> FoodId {
    assert_eq!(response.status, StatusCode::SEE_OTHER, "{}", response.body);
    let location = header(response, &header::LOCATION);
    let id = location
        .strip_prefix("/foods?food=")
        .unwrap_or_else(|| panic!("unexpected redirect to {location}"));
    FoodId::new(id.parse().unwrap())
}

/// The manual foods that aren't removed, by name.
async fn manual_food_names(db: &SqlitePool) -> Vec<String> {
    recipe_db::list_foods(db)
        .await
        .unwrap()
        .into_iter()
        .filter(|food| food.source == FoodSource::Manual)
        .map(|food| food.name)
        .collect()
}

#[tokio::test]
async fn foods_page_has_a_new_food_button() {
    let db = database().await;

    let response = get(app(&db), "/foods").await;

    assert_in_order(
        &response,
        &[
            "<h1>Foods</h1>",
            "<p>0 foods</p>",
            r#"<a href="/foods/new" role="button">New food</a>"#,
            r#"<form class="foods-search""#,
        ],
    );
}

#[tokio::test]
async fn new_food_form_is_empty_with_an_optional_unit_row() {
    let db = database().await;

    let response = get(app(&db), "/foods/new").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>New food – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            "<h1>New food</h1>",
            r#"<form method="post" action="/foods" class="food-form">"#,
            &format!("{}>", food_name_input("")),
            "<h2>Per 100 g</h2>",
            &format!("{}>", food_value_input("kcal", "")),
            &format!("{}>", food_value_input("protein", "")),
            &format!("{}>", food_value_input("carbs", "")),
            &format!("{}>", food_value_input("fat", "")),
            "<h2>Unit</h2>",
            &format!("{}>", food_unit_input("unit_name", "")),
            &format!("{}>", food_unit_input("unit_grams", "")),
            r#"<button type="submit">Save</button>"#,
            r#"<a href="/foods" role="button" class="secondary outline">Cancel</a>"#,
        ],
    );
    assert_lacks(&response, "aria-invalid");
    assert_lacks(&response, "form-errors");
}

#[tokio::test]
async fn creating_a_food_stores_it_and_redirects_to_the_foods_page() {
    let db = database().await;
    // A Livsmedelsverket food may have the same name.
    insert_food(&db, "Proteinbar", [380.0, 20.0, 45.0, 14.0]).await;

    let fields = food_form(&[
        ("name", "  Proteinbar  "),
        ("kcal", " 0 "),
        ("protein", "30,5"),
        ("carbs", "40.25"),
        ("fat", "0"),
        ("unit_name", "  "),
        ("unit_grams", " "),
    ]);
    let response = post_form(app(&db), "/foods", &fields).await;

    let id = picked_food(&response);
    let stored = recipe_db::get_food(&db, id).await.unwrap().unwrap();
    assert_eq!(stored.food.source, FoodSource::Manual);
    assert_eq!(stored.food.name, "Proteinbar");
    assert_eq!(stored.source_id, id.get().to_string());
    assert!(!stored.removed);
    let nutrients = &stored.food.nutrients;
    assert_eq!(
        [
            nutrients.kcal(),
            nutrients.protein_g(),
            nutrients.carbs_g(),
            nutrients.fat_g()
        ],
        [0.0, 30.5, 40.25, 0.0]
    );
    assert_eq!(units(&db, id).await, []);

    let page = get(app(&db), &format!("/foods?food={}", id.get())).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_contains(&page, "<p>2 foods</p>");
}

#[tokio::test]
async fn creating_a_food_with_a_unit_stores_both() {
    let db = database().await;

    let fields = food_form(&[("unit_name", "  bar. "), ("unit_grams", "45,5")]);
    let response = post_form(app(&db), "/foods", &fields).await;

    let id = picked_food(&response);
    assert_eq!(units(&db, id).await, [("bar".to_owned(), 45.5)]);
}

#[tokio::test]
async fn creating_an_invalid_food_shows_the_form_again_with_a_message_per_field() {
    let db = database().await;
    let long = "a".repeat(101);
    let cases = [
        (vec![("name", "")], vec![("name", FOOD_NAME_EMPTY)]),
        (vec![("name", "   ")], vec![("name", FOOD_NAME_EMPTY)]),
        (
            vec![("name", long.as_str())],
            vec![("name", FOOD_NAME_TOO_LONG)],
        ),
        (vec![("kcal", "")], vec![("kcal", NOT_A_NUMBER)]),
        (vec![("kcal", "abc")], vec![("kcal", NOT_A_NUMBER)]),
        (vec![("kcal", "inf")], vec![("kcal", NOT_A_NUMBER)]),
        (vec![("kcal", "NaN")], vec![("kcal", NOT_A_NUMBER)]),
        (vec![("kcal", "-1")], vec![("kcal", NEGATIVE_VALUE)]),
        (vec![("kcal", "900,1")], vec![("kcal", KCAL_OVER_LIMIT)]),
        (vec![("protein", "12 g")], vec![("protein", NOT_A_NUMBER)]),
        (vec![("carbs", "-0.5")], vec![("carbs", NEGATIVE_VALUE)]),
        (vec![("fat", "100.5")], vec![("fat", MACRO_OVER_LIMIT)]),
        (
            vec![("name", ""), ("kcal", "x"), ("fat", "-1")],
            vec![
                ("name", FOOD_NAME_EMPTY),
                ("kcal", NOT_A_NUMBER),
                ("fat", NEGATIVE_VALUE),
            ],
        ),
        // A value that isn't a number leaves out the sum.
        (
            vec![("protein", "60"), ("carbs", "60"), ("fat", "x")],
            vec![("fat", NOT_A_NUMBER)],
        ),
    ];

    for (changes, messages) in cases {
        let fields = food_form(&changes);
        let response = post_form(app(&db), "/foods", &fields).await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{changes:?}"
        );
        assert_full_page(&response);
        assert_contains(&response, "<h1>New food</h1>");
        assert_contains(&response, FOOD_FORM_INVALID);
        let message = |field| {
            messages
                .iter()
                .find(|(f, _)| *f == field)
                .map(|(_, message)| *message)
        };
        assert_food_field(
            &response,
            &food_name_input(food_field(&fields, "name")),
            "name",
            message("name"),
        );
        for field in ["kcal", "protein", "carbs", "fat"] {
            let input = food_value_input(field, food_field(&fields, field));
            assert_food_field(&response, &input, field, message(field));
        }
        assert_lacks(&response, "macros-error");
        assert_eq!(manual_food_names(&db).await, Vec::<String>::new());
    }
}

#[tokio::test]
async fn creating_a_food_with_macros_over_100_g_marks_all_three() {
    let db = database().await;

    let fields = food_form(&[("protein", "50"), ("carbs", "40,5"), ("fat", "10")]);
    let response = post_form(app(&db), "/foods", &fields).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, FOOD_FORM_INVALID);
    for (field, value) in [("protein", "50"), ("carbs", "40,5"), ("fat", "10")] {
        assert_contains(
            &response,
            &format!(
                r#"{} aria-invalid="true" aria-describedby="macros-error">"#,
                food_value_input(field, value)
            ),
        );
    }
    assert_in_order(
        &response,
        &[
            &food_value_input("fat", "10"),
            &format!(r#"<small id="macros-error">{MACROS_OVER_LIMIT}</small>"#),
            "<h2>Unit</h2>",
        ],
    );
    assert_contains(&response, &format!("{}>", food_value_input("kcal", "350")));
    assert_eq!(manual_food_names(&db).await, Vec::<String>::new());
}

#[tokio::test]
async fn creating_a_food_with_exactly_100_g_of_macros_is_allowed() {
    let db = database().await;

    let fields = food_form(&[("protein", "99,4"), ("carbs", "0,2"), ("fat", "0,4")]);
    let response = post_form(app(&db), "/foods", &fields).await;

    picked_food(&response);
}

#[tokio::test]
async fn creating_a_food_with_a_half_filled_or_invalid_unit_row_shows_the_messages() {
    let db = database().await;
    let cases = [
        ("bar", "", None, Some(GRAMS_INVALID)),
        ("", "45", Some(NAME_EMPTY), None),
        ("  ", "45", Some(NAME_EMPTY), None),
        ("G", "45", Some(NAME_BUILT_IN), None),
        ("kg", "1", Some(NAME_BUILT_IN), None),
        ("bar", "0", None, Some(GRAMS_INVALID)),
        ("bar", "abc", None, Some(GRAMS_INVALID)),
    ];

    for (name, grams, name_error, grams_error) in cases {
        let fields = food_form(&[("unit_name", name), ("unit_grams", grams)]);
        let response = post_form(app(&db), "/foods", &fields).await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name:?} {grams:?}"
        );
        assert_contains(&response, FOOD_FORM_INVALID);
        assert_food_field(
            &response,
            &food_unit_input("unit_name", name),
            "unit_name",
            name_error,
        );
        assert_food_field(
            &response,
            &food_unit_input("unit_grams", grams),
            "unit_grams",
            grams_error,
        );
        // The food's own fields are valid and kept.
        assert_contains(&response, &format!("{}>", food_name_input("Proteinbar")));
        assert_contains(&response, &format!("{}>", food_value_input("fat", "12")));
        assert_eq!(manual_food_names(&db).await, Vec::<String>::new());
    }
}

#[tokio::test]
async fn creating_a_food_shows_food_and_unit_messages_together() {
    let db = database().await;

    let fields = food_form(&[("kcal", "-5"), ("unit_name", "bar")]);
    let response = post_form(app(&db), "/foods", &fields).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_food_field(
        &response,
        &food_value_input("kcal", "-5"),
        "kcal",
        Some(NEGATIVE_VALUE),
    );
    assert_food_field(
        &response,
        &food_unit_input("unit_grams", ""),
        "unit_grams",
        Some(GRAMS_INVALID),
    );
}

#[tokio::test]
async fn creating_a_food_with_a_missing_field_shows_messages() {
    let db = database().await;

    let response = post_form(app(&db), "/foods", &[]).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_food_field(
        &response,
        &food_name_input(""),
        "name",
        Some(FOOD_NAME_EMPTY),
    );
    for field in ["kcal", "protein", "carbs", "fat"] {
        assert_food_field(
            &response,
            &food_value_input(field, ""),
            field,
            Some(NOT_A_NUMBER),
        );
    }
    assert_contains(&response, &format!("{}>", food_unit_input("unit_name", "")));
    assert_eq!(manual_food_names(&db).await, Vec::<String>::new());
}

#[tokio::test]
async fn creating_a_food_with_a_name_another_of_my_foods_has_shows_the_message() {
    let db = database().await;
    let first = post_form(app(&db), "/foods", &food_form(&[("name", "Äpple")])).await;
    picked_food(&first);

    let fields = food_form(&[
        ("name", " äpple "),
        ("unit_name", "st"),
        ("unit_grams", "150"),
    ]);
    let response = post_form(app(&db), "/foods", &fields).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, FOOD_FORM_INVALID);
    assert_food_field(
        &response,
        &food_name_input(" äpple "),
        "name",
        Some(FOOD_NAME_DUPLICATE),
    );
    assert_contains(
        &response,
        &format!("{}>", food_unit_input("unit_name", "st")),
    );
    assert_contains(
        &response,
        &format!("{}>", food_unit_input("unit_grams", "150")),
    );
    assert_eq!(manual_food_names(&db).await, ["Äpple"]);
}

/// Adds a manual food through the form, with [`food_form`]'s values and
/// `changes`, and returns its id.
async fn create_food(db: &SqlitePool, changes: &[(&str, &str)]) -> FoodId {
    let response = post_form(app(db), "/foods", &food_form(changes)).await;
    picked_food(&response)
}

#[tokio::test]
async fn edit_food_form_is_filled_in_without_a_unit_row() {
    let db = database().await;
    let id = create_food(
        &db,
        &[
            ("name", "Proteinbar"),
            ("kcal", "352,5"),
            ("protein", "30.25"),
            ("carbs", "0"),
            ("unit_name", "bar"),
            ("unit_grams", "45"),
        ],
    )
    .await
    .get();

    let response = get(app(&db), &format!("/foods/{id}/edit")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Edit food – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            "<h1>Edit food</h1>",
            &format!(r#"<form method="post" action="/foods/{id}" class="food-form">"#),
            &format!("{}>", food_name_input("Proteinbar")),
            &format!("{}>", food_value_input("kcal", "352.5")),
            &format!("{}>", food_value_input("protein", "30.25")),
            &format!("{}>", food_value_input("carbs", "0")),
            &format!("{}>", food_value_input("fat", "12")),
            r#"<button type="submit">Save</button>"#,
            &format!(
                r#"<a href="/foods?food={id}" role="button" class="secondary outline">Cancel</a>"#
            ),
        ],
    );
    assert_lacks(&response, "<h2>Unit</h2>");
    assert_lacks(&response, "unit_name");
    assert_lacks(&response, "aria-invalid");
    assert_lacks(&response, "form-errors");
}

#[tokio::test]
async fn updating_a_food_stores_it_and_redirects_to_the_foods_page() {
    let db = database().await;
    let id = create_food(&db, &[("unit_name", "bar"), ("unit_grams", "45")]).await;

    let fields = [
        ("name", "  Proteinbar choklad "),
        ("kcal", "360"),
        ("protein", "32,5"),
        ("carbs", "38"),
        ("fat", "0"),
    ];
    let response = post_form(app(&db), &format!("/foods/{}", id.get()), &fields).await;

    assert_eq!(picked_food(&response), id);
    let stored = recipe_db::get_food(&db, id).await.unwrap().unwrap();
    assert_eq!(stored.food.name, "Proteinbar choklad");
    let nutrients = &stored.food.nutrients;
    assert_eq!(
        [
            nutrients.kcal(),
            nutrients.protein_g(),
            nutrients.carbs_g(),
            nutrients.fat_g()
        ],
        [360.0, 32.5, 38.0, 0.0]
    );
    assert!(!stored.removed);
    // The units are kept.
    assert_eq!(units(&db, id).await, [("bar".to_owned(), 45.0)]);
}

#[tokio::test]
async fn updating_a_food_can_keep_its_name_or_change_its_case() {
    let db = database().await;
    let id = create_food(&db, &[("name", "Äpple")]).await;
    let uri = format!("/foods/{}", id.get());

    for name in ["Äpple", "äpple"] {
        let fields = food_form(&[("name", name), ("kcal", "52")]);
        let response = post_form(app(&db), &uri, &fields).await;

        assert_eq!(picked_food(&response), id, "{name}");
        assert_eq!(manual_food_names(&db).await, [name]);
    }
}

#[tokio::test]
async fn updating_an_invalid_food_shows_the_edit_form_again_with_the_messages() {
    let db = database().await;
    let id = create_food(&db, &[]).await.get();

    let fields = [
        ("name", " "),
        ("kcal", "abc"),
        ("protein", "60"),
        ("carbs", "50"),
        ("fat", "0"),
    ];
    let response = post_form(app(&db), &format!("/foods/{id}"), &fields).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_full_page(&response);
    assert_contains(&response, "<h1>Edit food</h1>");
    assert_contains(
        &response,
        &format!(r#"<form method="post" action="/foods/{id}" class="food-form">"#),
    );
    assert_contains(&response, FOOD_FORM_INVALID);
    assert_food_field(
        &response,
        &food_name_input(" "),
        "name",
        Some(FOOD_NAME_EMPTY),
    );
    assert_food_field(
        &response,
        &food_value_input("kcal", "abc"),
        "kcal",
        Some(NOT_A_NUMBER),
    );
    assert_contains(
        &response,
        &format!(r#"<small id="macros-error">{MACROS_OVER_LIMIT}</small>"#),
    );
    assert_lacks(&response, "<h2>Unit</h2>");
    assert_eq!(manual_food_names(&db).await, ["Proteinbar"]);
}

#[tokio::test]
async fn updating_a_food_to_a_name_another_of_my_foods_has_shows_the_message() {
    let db = database().await;
    create_food(&db, &[("name", "Äpple")]).await;
    let id = create_food(&db, &[("name", "Päron")]).await;

    let fields = food_form(&[("name", "ÄPPLE")]);
    let response = post_form(app(&db), &format!("/foods/{}", id.get()), &fields).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, "<h1>Edit food</h1>");
    assert_contains(&response, FOOD_FORM_INVALID);
    assert_food_field(
        &response,
        &food_name_input("ÄPPLE"),
        "name",
        Some(FOOD_NAME_DUPLICATE),
    );
    assert_eq!(manual_food_names(&db).await, ["Päron", "Äpple"]);
}

#[tokio::test]
async fn editing_a_removed_food_keeps_it_removed_and_goes_to_its_page() {
    let db = database().await;
    // A food that isn't removed has the name; a removed food's name isn't
    // checked until it is restored.
    create_food(&db, &[("name", "Äpple")]).await;
    let id = create_food(&db, &[("name", "Päron")]).await;
    remove_food(&db, id).await;
    let uri = format!("/foods/{}", id.get());

    let form = get(app(&db), &format!("{uri}/edit")).await;

    assert_eq!(form.status, StatusCode::OK);
    assert_contains(
        &form,
        &format!(r#"<a href="{uri}" role="button" class="secondary outline">Cancel</a>"#),
    );

    let fields = food_form(&[("name", "äpple"), ("kcal", "50")]);
    let response = post_form(app(&db), &uri, &fields).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), uri);
    let stored = recipe_db::get_food(&db, id).await.unwrap().unwrap();
    assert!(stored.removed);
    assert_eq!(stored.food.name, "äpple");
    assert_eq!(stored.food.nutrients.kcal(), 50.0);
}

#[tokio::test]
async fn editing_a_livsmedelsverket_or_unknown_food_is_a_404() {
    let db = database().await;
    let food = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await.get();

    for id in [food.to_string(), "99999".to_owned(), "abc".to_owned()] {
        let uri = format!("/foods/{id}");

        let response = get(app(&db), &format!("{uri}/edit")).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);

        // Even an invalid form.
        for fields in [food_form(&[]), food_form(&[("name", "")])] {
            let response = post_form(app(&db), &uri, &fields).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        }
    }
    let stored = recipe_db::get_food(&db, FoodId::new(food))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.food.name, "Mjölk");
}

#[tokio::test]
async fn panel_of_a_manual_food_says_added_by_hand_with_an_edit_link() {
    let db = database().await;
    let id = create_food(&db, &[]).await.get();

    let response = get(app(&db), &format!("/foods/{id}/panel")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h2>Proteinbar</h2>",
            "<h3>In your recipes</h3>",
            r#"<div class="food-panel-actions">"#,
            &format!(
                r#"<a href="/foods/{id}/edit" role="button" class="secondary outline">Edit</a>"#
            ),
            r#"<p class="source">Added by hand</p>"#,
        ],
    );
    assert_lacks(&response, "Source:");
    assert_lacks(&response, "food no.");
}

#[tokio::test]
async fn food_page_of_a_manual_food_says_added_by_hand_with_an_edit_link() {
    let db = database().await;
    let id = create_food(&db, &[]).await.get();

    let response = get(app(&db), &format!("/foods/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>Proteinbar</h1>",
            r#"<p class="food-source">Added by hand</p>"#,
            r#"<div class="form-actions food-actions">"#,
            &format!(
                r#"<a href="/foods/{id}/edit" role="button" class="secondary outline">Edit</a>"#
            ),
            "<h2>Nutrients per 100 g</h2>",
        ],
    );
}

#[tokio::test]
async fn livsmedelsverket_food_has_no_edit_link() {
    let db = database().await;
    let id = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await.get();

    for uri in [format!("/foods/{id}"), format!("/foods/{id}/panel")] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_lacks(&response, "Added by hand");
        assert_lacks(&response, "/edit");
        assert_lacks(&response, "food-actions");
    }
}

const MANUAL_FOOD_REMOVED: &str = r#"<p class="food-removed">Removed. It isn't offered in search any more, but recipes keep it.</p>"#;

fn remove_button(id: i64) -> String {
    format!(
        r#"<form method="post" action="/foods/{id}/remove">
    <button type="submit" class="secondary outline">Remove</button>"#
    )
}

fn restore_button(id: i64) -> String {
    format!(
        r#"<form method="post" action="/foods/{id}/restore" class="food-restore">
  <button type="submit">Restore</button>"#
    )
}

#[tokio::test]
async fn panel_and_food_page_of_a_manual_food_have_a_remove_button() {
    let db = database().await;
    let id = create_food(&db, &[]).await.get();

    let panel = get(app(&db), &format!("/foods/{id}/panel")).await;

    assert_in_order(
        &panel,
        &[
            &format!(
                r#"<a href="/foods/{id}/edit" role="button" class="secondary outline">Edit</a>"#
            ),
            &format!(
                r#"<form method="post" action="/foods/{id}/remove">
      <button type="submit" class="secondary outline">Remove</button>"#
            ),
            r#"<p class="source">Added by hand</p>"#,
        ],
    );

    let page = get(app(&db), &format!("/foods/{id}")).await;

    assert_in_order(
        &page,
        &[
            &format!(
                r#"<a href="/foods/{id}/edit" role="button" class="secondary outline">Edit</a>"#
            ),
            &remove_button(id),
            "<h2>Nutrients per 100 g</h2>",
        ],
    );
    assert_lacks(&page, "food-removed");
    assert_lacks(&page, "/restore");
}

#[tokio::test]
async fn removing_a_food_hides_it_and_its_page_offers_restore() {
    let db = database().await;
    let food = create_food(&db, &[]).await;
    let id = food.get();

    let response = post_form(app(&db), &format!("/foods/{id}/remove"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert!(
        recipe_db::get_food(&db, food)
            .await
            .unwrap()
            .unwrap()
            .removed
    );
    assert_eq!(manual_food_names(&db).await, Vec::<String>::new());

    let page = get(app(&db), &format!("/foods/{id}")).await;

    assert_eq!(page.status, StatusCode::OK);
    assert_in_order(
        &page,
        &[
            "<h1>Proteinbar</h1>",
            r#"<p class="food-source">Added by hand</p>"#,
            MANUAL_FOOD_REMOVED,
            &restore_button(id),
            &format!(
                r#"<a href="/foods/{id}/edit" role="button" class="secondary outline">Edit</a>"#
            ),
            "<h2>Nutrients per 100 g</h2>",
        ],
    );
    assert_lacks(&page, "Removed from Livsmedelsverket");
    assert_lacks(&page, "/remove");
    assert_lacks(&page, "form-errors");

    // Removing it again changes nothing.
    let response = post_form(app(&db), &format!("/foods/{id}/remove"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert!(
        recipe_db::get_food(&db, food)
            .await
            .unwrap()
            .unwrap()
            .removed
    );
}

#[tokio::test]
async fn restoring_a_food_lists_it_again() {
    let db = database().await;
    let food = create_food(&db, &[]).await;
    let id = food.get();
    post_form(app(&db), &format!("/foods/{id}/remove"), &[]).await;

    let response = post_form(app(&db), &format!("/foods/{id}/restore"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert!(
        !recipe_db::get_food(&db, food)
            .await
            .unwrap()
            .unwrap()
            .removed
    );
    assert_eq!(manual_food_names(&db).await, ["Proteinbar"]);
    let page = get(app(&db), &format!("/foods/{id}")).await;
    assert_lacks(&page, "food-removed");
    assert_contains(&page, &remove_button(id));

    // Restoring it again changes nothing.
    let response = post_form(app(&db), &format!("/foods/{id}/restore"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert_eq!(manual_food_names(&db).await, ["Proteinbar"]);
}

#[tokio::test]
async fn restoring_a_food_whose_name_another_food_has_shows_the_message() {
    let db = database().await;
    // Taken while the food was removed.
    let taken = create_food(&db, &[("name", "Äpple")]).await;
    post_form(app(&db), &format!("/foods/{}/remove", taken.get()), &[]).await;
    create_food(&db, &[("name", "äpple")]).await;
    // Renamed by an edit while removed.
    let renamed = create_food(&db, &[("name", "Päron")]).await;
    post_form(app(&db), &format!("/foods/{}/remove", renamed.get()), &[]).await;
    let fields = food_form(&[("name", "ÄPPLE")]);
    post_form(app(&db), &format!("/foods/{}", renamed.get()), &fields).await;

    for (food, name) in [(taken, "Äpple"), (renamed, "ÄPPLE")] {
        let id = food.get();

        let response = post_form(app(&db), &format!("/foods/{id}/restore"), &[]).await;

        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{name}");
        assert_full_page(&response);
        assert_in_order(
            &response,
            &[
                &format!("<h1>{name}</h1>"),
                MANUAL_FOOD_REMOVED,
                &format!(
                    r#"<p class="form-errors" role="alert">Another of your foods is now named {name}. Change this food's name to restore it.</p>"#
                ),
                &restore_button(id),
            ],
        );
        assert!(
            recipe_db::get_food(&db, food)
                .await
                .unwrap()
                .unwrap()
                .removed
        );
    }
    assert_eq!(manual_food_names(&db).await, ["äpple"]);
}

#[tokio::test]
async fn removing_or_restoring_a_livsmedelsverket_or_unknown_food_is_a_404() {
    let db = database().await;
    let food = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let removed = insert_food(&db, "Gammal ost", [350.0, 25.0, 0.0, 28.0]).await;
    remove_food(&db, removed).await;

    for id in [
        food.get().to_string(),
        removed.get().to_string(),
        "99999".to_owned(),
        "abc".to_owned(),
    ] {
        for action in ["remove", "restore"] {
            let uri = format!("/foods/{id}/{action}");

            let response = post_form(app(&db), &uri, &[]).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
            assert_full_page(&response);
        }
    }
    assert!(
        !recipe_db::get_food(&db, food)
            .await
            .unwrap()
            .unwrap()
            .removed
    );
    assert!(
        recipe_db::get_food(&db, removed)
            .await
            .unwrap()
            .unwrap()
            .removed
    );
}

#[tokio::test]
async fn food_page_of_a_removed_livsmedelsverket_food_has_no_restore_button() {
    let db = database().await;
    let food = insert_food(&db, "Gammal ost", [350.0, 25.0, 0.0, 28.0]).await;
    remove_food(&db, food).await;

    let response = get(app(&db), &format!("/foods/{}", food.get())).await;

    assert_contains(
        &response,
        r#"<p class="food-removed">Removed from Livsmedelsverket. It isn't offered in search any more, but recipes keep it.</p>"#,
    );
    assert_lacks(&response, "/restore");
    assert_lacks(&response, "/remove");
    assert_lacks(&response, "Added by hand");
}

#[tokio::test]
async fn foods_list_badges_manual_foods_as_my_food() {
    let db = database().await;
    let mjolk = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let bar = create_food(&db, &[]).await;
    let mut draft = draft("Frukost", 1);
    draft.ingredients = vec![ingredient(None, "1 st", Some((bar, 50.0)))];
    create(&db, &draft).await;

    let response = get(app(&db), "/foods").await;

    assert_in_order(
        &response,
        &[
            &food_row(
                &food_href("", mjolk, 100),
                true,
                mjolk,
                "Mjölk",
                "60",
                "3.5",
                0,
            ),
            &food_row(
                &food_href("", bar, 100),
                false,
                bar,
                r#"Proteinbar <span class="badge my-food">My food</span>"#,
                "350",
                "30.0",
                1,
            ),
        ],
    );
    assert_eq!(response.body.matches("My food<").count(), 1);
}

/// [`food_row`] for a manual food, with its "My food" badge.
fn my_food_row(
    href: &str,
    current: bool,
    id: FoodId,
    name: &str,
    kcal: &str,
    protein: &str,
) -> String {
    food_row(href, current, id, name, kcal, protein, 0).replacen(
        &format!("<span>{name}"),
        &format!(r#"<span>{name} <span class="badge my-food">My food</span>"#),
        1,
    )
}

const MINE_CHECKBOX: &str = r##"<label class="foods-mine"><input type="checkbox" name="mine" value="1" hx-get="/foods/list" hx-trigger="change" hx-target="#food-list" hx-include="closest form"> My foods</label>"##;
const MINE_CHECKBOX_CHECKED: &str = r##"<label class="foods-mine"><input type="checkbox" name="mine" value="1" checked hx-get="/foods/list" hx-trigger="change" hx-target="#food-list" hx-include="closest form"> My foods</label>"##;

/// The link of a food's row with `mine=1`, as [`food_href`].
fn my_food_href(q: &str, id: FoodId, shown: usize) -> String {
    let q = if q.is_empty() {
        String::new()
    } else {
        format!("{}&", serde_urlencoded::to_string([("q", q)]).unwrap())
    };
    format!("/foods?{q}mine=1&food={}&shown={shown}", id.get())
}

#[tokio::test]
async fn foods_search_form_has_the_my_foods_box_reloading_the_list() {
    let db = database().await;

    let response = get(app(&db), "/foods").await;

    assert_in_order(
        &response,
        &[
            r#"<form class="foods-search" method="get" action="/foods">"#,
            r#"<input id="food-q""#,
            MINE_CHECKBOX,
            r#"<input type="hidden" name="food""#,
            "</form>",
        ],
    );
}

#[tokio::test]
async fn foods_page_with_mine_lists_only_my_foods_and_counts_every_food() {
    let db = database().await;
    insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let bar = create_food(&db, &[]).await;
    let agg = create_food(&db, &[("name", "Ägg från gården")]).await;
    insert_food(&db, "Banan", [95.0, 1.1, 21.0, 0.3]).await;

    let response = get(app(&db), "/foods?mine=1").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<p>4 foods</p>");
    assert_contains(&response, MINE_CHECKBOX_CHECKED);
    assert_contains(&response, &hidden_food_input(&bar.get().to_string()));
    assert_food_panel(&response, false, bar);
    assert_in_order(
        &response,
        &[
            &foods_list_head("2 foods of your own, A–Ö"),
            &my_food_row(
                &my_food_href("", bar, 100),
                true,
                bar,
                "Proteinbar",
                "350",
                "30.0",
            ),
            &my_food_row(
                &my_food_href("", agg, 100),
                false,
                agg,
                "Ägg från gården",
                "350",
                "30.0",
            ),
            "</ul>",
        ],
    );
    assert_eq!(food_rows(&response), 2);
    assert_lacks(&response, "Mjölk");
    assert_lacks(&response, "Banan");
}

#[tokio::test]
async fn foods_search_with_mine_lists_only_my_matches() {
    let db = database().await;
    insert_food(&db, "Proteinpulver", [380.0, 80.0, 5.0, 5.0]).await;
    let bar = create_food(&db, &[]).await;
    create_food(&db, &[("name", "Müsli")]).await;

    let response = get(app(&db), "/foods?q=protein&mine=1").await;

    assert_contains(&response, "<p>3 foods</p>");
    assert_contains(&response, r#"name="q" value="protein""#);
    assert_contains(&response, MINE_CHECKBOX_CHECKED);
    assert_contains(&response, &foods_list_head("1 food of your own"));
    assert_contains(
        &response,
        &my_food_row(
            &my_food_href("protein", bar, 100),
            true,
            bar,
            "Proteinbar",
            "350",
            "30.0",
        ),
    );
    assert_eq!(food_rows(&response), 1);
    assert_lacks(&response, "Proteinpulver");
}

#[tokio::test]
async fn foods_page_with_another_mine_value_lists_every_food() {
    let db = database().await;
    let mjolk = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    create_food(&db, &[]).await;

    for uri in ["/foods?mine=", "/foods?mine=0", "/foods?mine=yes"] {
        let response = get(app(&db), uri).await;

        assert_contains(&response, &foods_list_head("All 2 foods, A–Ö"));
        assert_contains(&response, MINE_CHECKBOX);
        assert_contains(
            &response,
            &food_row(
                &food_href("", mjolk, 100),
                true,
                mjolk,
                "Mjölk",
                "60",
                "3.5",
                0,
            ),
        );
        assert_lacks(&response, "mine=");
    }
}

#[tokio::test]
async fn foods_list_with_mine_keeps_it_in_the_rows_and_the_url() {
    let db = database().await;
    insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let bar = create_food(&db, &[]).await;

    let response = get(app(&db), "/foods/list?mine=1").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_eq!(replace_url(&response), Some("/foods?mine=1"));
    assert_in_order(
        &response,
        &[
            &foods_list_head("1 food of your own, A–Ö"),
            &my_food_row(
                &my_food_href("", bar, 100),
                false,
                bar,
                "Proteinbar",
                "350",
                "30.0",
            ),
        ],
    );
    assert_lacks(&response, "Mjölk");

    let response = get(
        app(&db),
        &format!("/foods/list?q=protein&mine=1&food={}", bar.get()),
    )
    .await;

    assert_eq!(
        replace_url(&response),
        Some(format!("/foods?q=protein&mine=1&food={}", bar.get()).as_str())
    );
    assert_contains(
        &response,
        &my_food_row(
            &my_food_href("protein", bar, 100),
            true,
            bar,
            "Proteinbar",
            "350",
            "30.0",
        ),
    );
}

#[tokio::test]
async fn foods_show_more_with_mine_keeps_it() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 150).await;
    sqlx::query("UPDATE food SET source = 'manual', source_id = CAST(id AS TEXT)")
        .execute(&db)
        .await
        .unwrap();
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;
    let first = ids[0].get();

    let response = get(app(&db), "/foods?mine=1").await;

    assert_eq!(food_rows(&response), 100);
    assert_contains(&response, "<p>151 foods</p>");
    assert_contains(&response, &foods_list_head("150 foods of your own, A–Ö"));
    assert_contains(
        &response,
        &more_item(
            &format!("/foods?mine=1&food={first}&shown=200"),
            &format!("/foods/list?mine=1&food={first}&offset=100"),
            50,
            "150 foods",
        ),
    );

    let response = get(
        app(&db),
        &format!("/foods/list?mine=1&food={first}&offset=100"),
    )
    .await;

    assert_eq!(food_rows(&response), 50);
    assert_contains(
        &response,
        &my_food_row(
            &my_food_href("", ids[100], 200),
            false,
            ids[100],
            "Mat 101",
            "100",
            "1.0",
        ),
    );
    assert_lacks(&response, "Gurka");
    assert_lacks(&response, "more-button");
}

#[tokio::test]
async fn foods_page_with_mine_and_no_foods_of_my_own_says_so() {
    let db = database().await;
    insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let removed = create_food(&db, &[]).await;
    remove_food(&db, removed).await;

    for uri in ["/foods?mine=1", "/foods/list?mine=1"] {
        let response = get(app(&db), uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_contains(
            &response,
            r#"<p class="empty-results">No foods of your own yet. <a href="/foods/new">New food</a></p>"#,
        );
        assert_lacks(&response, "pick-list");
        assert_lacks(&response, "Proteinbar");
    }
    let response = get(app(&db), "/foods?mine=1").await;
    assert_contains(&response, "<p>1 food</p>");

    create_food(&db, &[]).await;
    let response = get(app(&db), "/foods?q=zzz&mine=1").await;

    assert_contains(
        &response,
        r#"<p class="empty-results">None of your own foods match “zzz”.</p>"#,
    );
}

/// Today in Stockholm, as the cook form computes it.
fn today() -> jiff::civil::Date {
    let zone = jiff::tz::TimeZone::get("Europe/Stockholm").unwrap();
    jiff::Timestamp::now().to_zoned_datetime(zone).date()
}

async fn assert_no_batches(db: &SqlitePool, id: i64) {
    let batches = recipe_db::list_batches(db, RecipeId::new(id))
        .await
        .unwrap();
    assert_eq!(batches.len(), 0, "{batches:?}");
}

/// The ⋯ menu's Cook item, to the cook form with `query`.
fn cook_menu_item(id: i64, query: &str) -> String {
    format!(r#"<li><a id="recipe-cook" href="/recipes/{id}/cook{query}">Cook</a></li>"#)
}

/// A count field of the cook form with `value`, its id and name `name`.
fn cook_count_field(id: i64, name: &str, value: &str, invalid: bool) -> String {
    let invalid = if invalid {
        format!(r#" aria-invalid="true" aria-describedby="{name}-error""#)
    } else {
        String::new()
    };
    format!(
        r##"<input id="{name}" name="{name}" type="number" min="1" max="999" step="1" value="{value}" required{invalid} hx-get="/recipes/{id}/cook/preview" hx-trigger="input changed delay:300ms" hx-include="#cook-counts" hx-sync="#cook-counts:replace" hx-target="#cook-preview" hx-swap="outerHTML">"##
    )
}

/// The cook form's date field with `value`, and today as its `max`.
fn cooked_on_field(value: &str, invalid: bool) -> String {
    let invalid = if invalid {
        r#" aria-invalid="true" aria-describedby="cooked_on-error""#
    } else {
        ""
    };
    format!(
        r#"<input id="cooked_on" name="cooked_on" type="date" max="{}" value="{value}" required{invalid}>"#,
        today()
    )
}

/// Checks the cook form for recipe `id`: its fields with `made`, `portions`
/// and the date, and the action and Cancel with `query`.
#[track_caller]
fn assert_cook_form(response: &TestResponse, id: i64, query: &str, made: &str, portions: &str) {
    assert_in_order(
        response,
        &[
            &format!(
                r#"<form method="post" action="/recipes/{id}/cook{query}" class="cook-form">"#
            ),
            r#"<fieldset id="cook-counts" class="grid">"#,
            r#"<label for="made">Made (servings)</label>"#,
            &cook_count_field(id, "made", made, false),
            r#"<label for="portions">Portions</label>"#,
            &cook_count_field(id, "portions", portions, false),
            "</fieldset>",
            r#"<div id="cook-preview" class="cook-preview">"#,
            r#"<label for="cooked_on">Cooked on</label>"#,
            &cooked_on_field(&today().to_string(), false),
            r#"<button type="submit">Cook</button>"#,
            &format!(
                r#"<a href="/recipes/{id}{query}" role="button" class="secondary outline">Cancel</a>"#
            ),
            "</form>",
        ],
    );
}

#[tokio::test]
async fn cook_form_is_prefilled_with_the_recipe_servings_and_today() {
    let db = database().await;
    let id = create(&db, &draft("Gryta", 4)).await;

    let response = get(app(&db), &format!("/recipes/{id}/cook")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_current_section(&response, "/recipes");
    assert_contains(&response, "<title>Cook Gryta – Recipe app</title>");
    assert_contains(&response, "<h1>Cook Gryta</h1>");
    assert_cook_form(&response, id, "", "4", "4");
    assert_lacks(&response, "form-errors");
}

#[tokio::test]
async fn cook_form_takes_made_from_a_valid_servings_and_keeps_it_on_cancel() {
    let db = database().await;
    let id = create(&db, &draft("Gryta", 4)).await;

    for (query, made) in [
        ("?servings=6", "6"),
        ("?servings=1", "1"),
        ("?servings=4", "4"),
    ] {
        let response = get(app(&db), &format!("/recipes/{id}/cook{query}")).await;

        assert_eq!(response.status, StatusCode::OK, "{query}");
        assert_cook_form(&response, id, query, made, made);
    }
}

#[tokio::test]
async fn cook_form_with_an_invalid_servings_falls_back_to_the_recipe() {
    let db = database().await;
    let id = create(&db, &draft("Gryta", 4)).await;

    for query in [
        "?servings=",
        "?servings=0",
        "?servings=abc",
        "?servings=1000",
        "?servings=4&servings=5",
    ] {
        let response = get(app(&db), &format!("/recipes/{id}/cook{query}")).await;

        assert_eq!(response.status, StatusCode::OK, "{query}");
        assert_cook_form(&response, id, "", "4", "4");
        assert_lacks(&response, "?servings");
    }
}

#[tokio::test]
async fn cook_form_caps_made_at_999() {
    let db = database().await;
    let id = create(&db, &draft("Bankett", 1500)).await;

    let response = get(app(&db), &format!("/recipes/{id}/cook")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_cook_form(&response, id, "", "999", "999");
}

#[tokio::test]
async fn cook_routes_return_404_for_an_unknown_or_non_canonical_recipe() {
    let db = database().await;
    let id = create(&db, &draft("Gryta", 4)).await;
    let today = today().to_string();
    let fields = [
        ("made", "4"),
        ("portions", "4"),
        ("cooked_on", today.as_str()),
    ];

    for path in [
        "999".to_owned(),
        format!("0{id}"),
        format!("+{id}"),
        "abc".to_owned(),
    ] {
        let response = get(app(&db), &format!("/recipes/{path}/cook")).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");

        let response = get(
            app(&db),
            &format!("/recipes/{path}/cook/preview?made=4&portions=4"),
        )
        .await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");

        let response = post_form(app(&db), &format!("/recipes/{path}/cook"), &fields).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");

        // Even an invalid form.
        let response = post_form(app(&db), &format!("/recipes/{path}/cook"), &[]).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    }
    assert_no_batches(&db, id).await;
}

/// A recipe for 2 with all its ingredients matched: 400 g of a food with
/// 100 kcal and 10 g protein per 100 g, so 400 kcal and 40 g in total.
async fn matched_recipe(db: &SqlitePool) -> i64 {
    let food = insert_food(db, "Nötfärs", [100.0, 10.0, 20.0, 5.0]).await;
    let mut draft = draft("Köttbullar", 2);
    draft.ingredients = vec![ingredient(None, "400 g nötfärs", Some((food, 400.0)))];
    create(db, &draft).await
}

const PREVIEW_START: &str = r#"<div id="cook-preview" class="cook-preview">"#;

fn exact_preview(kcal: &str, protein: &str, total_kcal: &str, total_protein: &str) -> String {
    format!(
        r#"{PREVIEW_START}
  <p class="cook-preview-portion"><strong>{kcal} kcal</strong> · <strong>{protein} g</strong> protein per portion</p>
  <p class="cook-preview-total">Whole batch: {total_kcal} kcal · {total_protein} g protein</p>
</div>"#
    )
}

#[tokio::test]
async fn cook_form_shows_the_preview_for_its_starting_values() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    let response = get(app(&db), &format!("/recipes/{id}/cook?servings=3")).await;

    assert_eq!(response.status, StatusCode::OK);
    // 3 servings of a recipe for 2 is 600 kcal, in 3 portions.
    assert_contains(&response, &exact_preview("200", "20.0", "600", "60.0"));
}

#[tokio::test]
async fn cook_form_previews_share_one_sync_queue_so_the_last_edit_wins() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    let response = get(app(&db), &format!("/recipes/{id}/cook")).await;

    assert_eq!(response.status, StatusCode::OK);
    let sync = r##"hx-sync="#cook-counts:replace""##;
    assert_eq!(response.body.matches("hx-sync=").count(), 2);
    assert_eq!(response.body.matches(sync).count(), 2);
    assert_in_order(
        &response,
        &[r#"<input id="made""#, sync, r#"<input id="portions""#, sync],
    );
}

#[tokio::test]
async fn cook_preview_divides_the_scaled_batch_into_portions() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    for (query, expected) in [
        (
            "made=2&portions=2",
            exact_preview("200", "20.0", "400", "40.0"),
        ),
        (
            "made=3&portions=4",
            exact_preview("150", "15.0", "600", "60.0"),
        ),
        (
            "made=1&portions=8",
            exact_preview("25", "2.5", "200", "20.0"),
        ),
    ] {
        let response = get(app(&db), &format!("/recipes/{id}/cook/preview?{query}")).await;

        assert_eq!(response.status, StatusCode::OK, "{query}");
        assert_fragment(&response);
        assert_eq!(response.body.trim_end(), expected, "{query}");
    }
}

#[tokio::test]
async fn cook_preview_is_approximate_with_unmatched_ingredients() {
    let db = database().await;
    let (id, _) = scalable_recipe(&db).await;

    let response = get(
        app(&db),
        &format!("/recipes/{id}/cook/preview?made=2&portions=4"),
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.body.trim_end(),
        format!(
            r#"{PREVIEW_START}
  <p class="cook-preview-portion"><strong>≈ 100 kcal</strong> · <strong>≈ 10.0 g</strong> protein per portion</p>
  <p class="cook-preview-total">Whole batch: ≈ 400 kcal · ≈ 40.0 g protein</p>
  <p class="cook-preview-note">1 of 2 ingredients aren't matched to a food, so the values are incomplete.</p>
</div>"#
        )
    );
}

const NO_NUTRITION_PREVIEW: &str = r#"<div id="cook-preview" class="cook-preview">
  <p class="cook-preview-portion"><strong>–</strong> kcal · <strong>–</strong> protein per portion</p>
  <p class="cook-preview-note">No ingredients are matched to foods.</p>
</div>"#;

#[tokio::test]
async fn cook_preview_shows_dashes_without_a_matched_ingredient() {
    let db = database().await;
    let empty = create(&db, &draft("Tom", 2)).await;
    let mut unmatched = draft("Sallad", 2);
    unmatched.ingredients = vec![ingredient(None, "1 sallad", None)];
    let unmatched = create(&db, &unmatched).await;

    for id in [empty, unmatched] {
        let response = get(
            app(&db),
            &format!("/recipes/{id}/cook/preview?made=2&portions=2"),
        )
        .await;

        assert_eq!(response.status, StatusCode::OK, "{id}");
        assert_eq!(response.body.trim_end(), NO_NUTRITION_PREVIEW, "{id}");

        let response = get(app(&db), &format!("/recipes/{id}/cook")).await;
        assert_contains(&response, NO_NUTRITION_PREVIEW);
    }
}

#[tokio::test]
async fn cook_preview_without_valid_values_has_no_numbers() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    for query in [
        "",
        "made=2",
        "portions=2",
        "made=&portions=2",
        "made=0&portions=2",
        "made=2&portions=1000",
        "made=1.5&portions=2",
        "made=abc&portions=2",
        "made=2&made=3&portions=2",
    ] {
        let response = get(app(&db), &format!("/recipes/{id}/cook/preview?{query}")).await;

        assert_eq!(response.status, StatusCode::OK, "{query}");
        assert_fragment(&response);
        assert_eq!(
            response.body.trim_end(),
            format!("{PREVIEW_START}\n</div>"),
            "{query}"
        );
    }
}

#[tokio::test]
async fn cooking_records_a_batch_and_redirects_to_the_cooked_section() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let cooked_on = today().yesterday().unwrap();

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}/cook?servings=3"),
        &[
            ("made", "3"),
            ("portions", "6"),
            ("cooked_on", &cooked_on.to_string()),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    // The servings the form was opened with are kept, like on Cancel.
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{id}?servings=3#cooked")
    );
    let batches = recipe_db::list_batches(&db, RecipeId::new(id))
        .await
        .unwrap();
    let [batch] = batches.as_slice() else {
        panic!("{batches:?}");
    };
    assert_eq!(batch.cooked_on, cooked_on);
    assert_eq!(batch.made_servings.get(), 3);
    assert_eq!(batch.portions.get(), 6);
    assert_eq!(batch.nutrition.total.kcal, 600.0);
    assert_eq!(batch.nutrition.per_serving.kcal, 100.0);
}

#[tokio::test]
async fn cooking_without_a_valid_servings_redirects_to_the_unscaled_recipe() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let today = today().to_string();

    for query in [
        "",
        "?servings=",
        "?servings=0",
        "?servings=abc",
        "?servings=1000",
        "?servings=3&servings=4",
    ] {
        let response = post_form(
            app(&db),
            &format!("/recipes/{id}/cook{query}"),
            &[("made", "2"), ("portions", "2"), ("cooked_on", &today)],
        )
        .await;

        assert_eq!(response.status, StatusCode::SEE_OTHER, "{query}");
        assert_eq!(
            header(&response, &header::LOCATION),
            format!("/recipes/{id}#cooked"),
            "{query}"
        );
    }
}

#[tokio::test]
async fn cooking_accepts_today_and_an_archived_recipe() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}/cook"),
        &[
            ("made", "2"),
            ("portions", "2"),
            ("cooked_on", &today().to_string()),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let batches = recipe_db::list_batches(&db, RecipeId::new(id))
        .await
        .unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].cooked_on, today());

    let response = get(app(&db), &format!("/recipes/{id}/cook")).await;
    assert_eq!(response.status, StatusCode::OK);
}

#[tokio::test]
async fn cooking_with_invalid_fields_shows_the_form_again_with_messages() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let today = today().to_string();
    let tomorrow = self::today().tomorrow().unwrap().to_string();

    for (made, portions, cooked_on, field, message) in [
        (
            "",
            "2",
            today.as_str(),
            "made",
            "Enter how many servings you made.",
        ),
        (
            "0",
            "2",
            &today,
            "made",
            "Enter a whole number from 1 to 999.",
        ),
        (
            "abc",
            "2",
            &today,
            "made",
            "Enter a whole number from 1 to 999.",
        ),
        (
            "2",
            "",
            &today,
            "portions",
            "Enter how many portions you split it into.",
        ),
        (
            "2",
            "1000",
            &today,
            "portions",
            "Enter a whole number from 1 to 999.",
        ),
        ("2", "2", "", "cooked_on", "Enter the day you cooked it."),
        (
            "2",
            "2",
            "24/12/2026",
            "cooked_on",
            "Enter a date such as 2026-12-24.",
        ),
        (
            "2",
            "2",
            &tomorrow,
            "cooked_on",
            "The date can't be in the future.",
        ),
    ] {
        let response = post_form(
            app(&db),
            &format!("/recipes/{id}/cook?servings=3"),
            &[
                ("made", made),
                ("portions", portions),
                ("cooked_on", cooked_on),
            ],
        )
        .await;

        let case = format!("{made:?} {portions:?} {cooked_on:?}");
        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{case}");
        assert_full_page(&response);
        assert_contains(
            &response,
            r#"<p class="form-errors" role="alert">The cook wasn't saved. Fix the fields marked below.</p>"#,
        );
        // Everything typed is kept, the invalid field is marked, and the
        // action and Cancel keep the servings.
        let made_field = cook_count_field(id, "made", made, field == "made");
        let portions_field = cook_count_field(id, "portions", portions, field == "portions");
        let date_field = cooked_on_field(cooked_on, field == "cooked_on");
        assert_in_order(
            &response,
            &[
                &format!(
                    r#"<form method="post" action="/recipes/{id}/cook?servings=3" class="cook-form">"#
                ),
                &made_field,
                &portions_field,
                PREVIEW_START,
                &date_field,
                &format!(
                    r#"<a href="/recipes/{id}?servings=3" role="button" class="secondary outline">Cancel</a>"#
                ),
            ],
        );
        let message = message.replace('\'', "&#39;");
        assert_contains(
            &response,
            &format!(r#"<small id="{field}-error">{message}</small>"#),
        );
        assert_eq!(response.body.matches("<small id=").count(), 1, "{case}");
    }

    assert_no_batches(&db, id).await;
}

#[tokio::test]
async fn cooking_with_several_invalid_fields_shows_a_message_for_each() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}/cook"),
        &[("made", "0"), ("portions", "x"), ("cooked_on", "")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            r#"<small id="made-error">Enter a whole number from 1 to 999.</small>"#,
            r#"<small id="portions-error">Enter a whole number from 1 to 999.</small>"#,
            // Without valid counts, the preview has no numbers.
            &format!("{PREVIEW_START}\n</div>"),
            r#"<small id="cooked_on-error">Enter the day you cooked it.</small>"#,
        ],
    );
    assert_no_batches(&db, id).await;
}

#[tokio::test]
async fn cook_post_that_isnt_a_form_returns_the_rejection_and_records_nothing() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let request = Request::post(format!("/recipes/{id}/cook"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"made":"2","portions":"2"}"#))
        .unwrap();

    let response = send(app(&db), request).await;

    assert_eq!(response.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_no_batches(&db, id).await;
}

#[tokio::test]
async fn invalid_cook_form_keeps_the_preview_for_valid_counts() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}/cook"),
        &[("made", "3"), ("portions", "4"), ("cooked_on", "")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, &exact_preview("150", "15.0", "600", "60.0"));
}

#[tokio::test]
async fn recipe_menu_has_cook_with_the_servings_shown() {
    let db = database().await;
    let (id, _) = scalable_recipe(&db).await;

    for (query, cook_query) in [
        ("", ""),
        ("?servings=2", ""),
        ("?servings=abc", ""),
        ("?servings=3", "?servings=3"),
        ("?servings=999", "?servings=999"),
    ] {
        let response = get(app(&db), &format!("/recipes/{id}{query}")).await;

        assert_eq!(response.status, StatusCode::OK, "{query}");
        assert_in_order(
            &response,
            &[
                RECIPE_MENU,
                RECIPE_MENU_BUTTON,
                "<ul>",
                &cook_menu_item(id, cook_query),
                &format!(r#"<li><a href="/recipes/{id}/edit">Edit</a></li>"#),
                "</details>",
                // The servings changer swaps it out of band.
                SERVINGS_CHANGER,
            ],
        );
        assert_eq!(response.body.matches(r#"id="recipe-cook""#).count(), 1);
    }
}

#[tokio::test]
async fn archived_recipe_menu_has_no_cook() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    for uri in [
        format!("/recipes/{id}"),
        format!("/recipes/{id}?servings=4"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_lacks(&response, r#"id="recipe-cook""#);
        assert_lacks(&response, ">Cook</a>");
        assert_lacks(&response, "/cook");
    }
}

/// Cooks `made` servings of recipe `id` in `portions` on `cooked_on`, and
/// returns the batch's id.
async fn cook(
    db: &SqlitePool,
    id: i64,
    made: u32,
    portions: u32,
    cooked_on: jiff::civil::Date,
) -> i64 {
    recipe_db::cook_recipe(
        db,
        RecipeId::new(id),
        Servings::new(made).unwrap(),
        Servings::new(portions).unwrap(),
        cooked_on,
    )
    .await
    .unwrap()
    .get()
}

const COOKED_SECTION: &str = r#"<article id="cooked" class="recipe-cooked">"#;

/// A row of the Cooked section: its date and counts, its values per
/// portion, and its Delete button.
fn cooked_row(
    batch: i64,
    cooked_on: jiff::civil::Date,
    counts: &str,
    per_portion: &str,
) -> [String; 3] {
    [
        format!(
            r#"<p class="cooked-made"><time datetime="{cooked_on}">{cooked_on}</time> · {counts}</p>"#
        ),
        format!(r#"<p class="cooked-nutrition">{per_portion}</p>"#),
        format!(
            r#"<form method="post" action="/batches/{batch}/delete">
              <button type="submit" class="secondary outline">Delete</button>
            </form>"#
        ),
    ]
}

#[tokio::test]
async fn cooked_section_lists_batches_newest_first() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let today = today();
    let yesterday = today.yesterday().unwrap();
    let older = cook(&db, id, 2, 2, yesterday).await;
    let newer = cook(&db, id, 2, 1, yesterday).await;
    let newest = cook(&db, id, 3, 6, today).await;

    for uri in [
        format!("/recipes/{id}"),
        format!("/recipes/{id}?servings=3"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        let rows = [
            cooked_row(
                newest,
                today,
                "Made 3 · 6 portions",
                "100 kcal · 10.0 g protein per portion",
            ),
            cooked_row(
                newer,
                yesterday,
                "Made 2 · 1 portion",
                "400 kcal · 40.0 g protein per portion",
            ),
            cooked_row(
                older,
                yesterday,
                "Made 2 · 2 portions",
                "200 kcal · 20.0 g protein per portion",
            ),
        ];
        let mut needles = vec![
            r#"<article id="recipe-nutrition""#,
            COOKED_SECTION,
            "<h2>Cooked</h2>",
        ];
        needles.extend(rows.iter().flatten().map(String::as_str));
        needles.push("</article>");
        assert_in_order(&response, &needles);
        assert_eq!(response.body.matches("/delete\"").count(), 3, "{uri}");
    }
}

#[tokio::test]
async fn cooked_rows_are_approximate_or_dashes_like_the_preview() {
    let db = database().await;
    let today = today();
    let (partial, _) = scalable_recipe(&db).await;
    let mut unmatched = draft("Sallad", 2);
    unmatched.ingredients = vec![ingredient(None, "1 sallad", None)];
    let unmatched = create(&db, &unmatched).await;
    let empty = create(&db, &draft("Tom", 2)).await;

    let batch = cook(&db, partial, 2, 4, today).await;
    let response = get(app(&db), &format!("/recipes/{partial}")).await;
    assert_in_order(
        &response,
        &cooked_row(
            batch,
            today,
            "Made 2 · 4 portions",
            "≈ 100 kcal · ≈ 10.0 g protein per portion",
        )
        .each_ref()
        .map(String::as_str),
    );

    for id in [unmatched, empty] {
        let batch = cook(&db, id, 2, 2, today).await;
        let response = get(app(&db), &format!("/recipes/{id}")).await;
        assert_in_order(
            &response,
            &cooked_row(
                batch,
                today,
                "Made 2 · 2 portions",
                "– kcal · – protein per portion",
            )
            .each_ref()
            .map(String::as_str),
        );
    }
}

#[tokio::test]
async fn recipe_page_without_batches_has_no_cooked_section() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let other = create(&db, &draft("Gryta", 4)).await;
    cook(&db, other, 2, 2, today()).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_lacks(&response, r#"id="cooked""#);
    assert_lacks(&response, "<h2>Cooked</h2>");
    assert_lacks(&response, "/batches/");
}

#[tokio::test]
async fn archived_recipe_page_still_shows_its_cooked_section() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let batch = cook(&db, id, 2, 2, today()).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, COOKED_SECTION);
    assert_contains(
        &response,
        &cooked_row(
            batch,
            today(),
            "Made 2 · 2 portions",
            "200 kcal · 20.0 g protein per portion",
        )[2],
    );
}

#[tokio::test]
async fn deleting_a_batch_removes_it_and_redirects_to_the_cooked_section() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let kept = cook(&db, id, 2, 2, today()).await;
    let deleted = cook(&db, id, 3, 3, today()).await;

    let response = post_form(app(&db), &format!("/batches/{deleted}/delete"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{id}#cooked")
    );
    let batches = recipe_db::list_batches(&db, RecipeId::new(id))
        .await
        .unwrap();
    let ids: Vec<i64> = batches.iter().map(|batch| batch.id.get()).collect();
    assert_eq!(ids, [kept]);

    let response = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&response, &format!(r#"action="/batches/{kept}/delete""#));
    assert_lacks(&response, &format!(r#"action="/batches/{deleted}/delete""#));

    // Without batches left, the section is gone.
    let response = post_form(app(&db), &format!("/batches/{kept}/delete"), &[]).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_no_batches(&db, id).await;
    let response = get(app(&db), &format!("/recipes/{id}")).await;
    assert_lacks(&response, COOKED_SECTION);
}

#[tokio::test]
async fn deleting_an_unknown_or_malformed_batch_returns_404_page() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let batch = cook(&db, id, 2, 2, today()).await;
    let deleted = cook(&db, id, 2, 2, today()).await;
    post_form(app(&db), &format!("/batches/{deleted}/delete"), &[]).await;

    for path in [
        deleted.to_string(),
        "999".to_owned(),
        format!("0{batch}"),
        format!("+{batch}"),
        "abc".to_owned(),
    ] {
        let response = post_form(app(&db), &format!("/batches/{path}/delete"), &[]).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
        assert_full_page(&response);
    }
    let batches = recipe_db::list_batches(&db, RecipeId::new(id))
        .await
        .unwrap();
    assert_eq!(batches.len(), 1);
}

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
