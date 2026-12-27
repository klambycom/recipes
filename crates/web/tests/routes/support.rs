//! Generic helpers for the route tests: the app and its database, requests
//! and responses, assertions, log capture and fixtures.

use std::cell::RefCell;
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Once;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use recipe_db::SqlitePool;
use recipe_domain::food::FoodId;
use recipe_domain::recipe::{
    Grams, IngredientDraft, RecipeDraft, RecipeName, Servings, Step, Times,
};
use recipe_web::auth::Auth;
use recipe_web::{AppState, VERSION, router};
use tower::ServiceExt;

/// A migrated in-memory database with a single connection, so every request
/// sees the same database.
pub(crate) async fn database() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

/// The app's state, with URL import allowed to fetch from the tests' local
/// servers on `127.0.0.1`.
pub(crate) fn state(db: &SqlitePool, auth: Auth) -> AppState {
    AppState::new(db.clone(), auth).with_import_allowed([IpAddr::V4(Ipv4Addr::LOCALHOST)])
}

pub(crate) fn app(db: &SqlitePool) -> Router {
    router(state(db, Auth::Disabled))
}

/// The router with forward auth, as behind Authelia.
pub(crate) fn forward_app(db: &SqlitePool, logout_url: Option<&str>) -> Router {
    let auth = Auth::Forward {
        logout_url: logout_url.map(str::to_owned),
    };
    router(state(db, auth))
}

pub(crate) struct TestResponse {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) body: String,
}

pub(crate) async fn send(app: Router, request: Request<Body>) -> TestResponse {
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

pub(crate) async fn get(app: Router, uri: &str) -> TestResponse {
    send(app, Request::get(uri).body(Body::empty()).unwrap()).await
}

/// Posts the fields as a URL-encoded form, like a browser.
pub(crate) async fn post_form(app: Router, uri: &str, fields: &[(&str, &str)]) -> TestResponse {
    let request = Request::post(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(serde_urlencoded::to_string(fields).unwrap()))
        .unwrap();
    send(app, request).await
}

pub(crate) fn header<'a>(response: &'a TestResponse, name: &header::HeaderName) -> &'a str {
    response
        .headers
        .get(name)
        .unwrap_or_else(|| panic!("missing {name} header"))
        .to_str()
        .unwrap()
}

pub(crate) fn assert_full_page(response: &TestResponse) {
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

pub(crate) fn assert_fragment(response: &TestResponse) {
    assert!(!response.body.contains("<html"), "{}", response.body);
    assert!(!response.body.contains("<nav>"), "{}", response.body);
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
pub(crate) fn capture_logs() {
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
pub(crate) fn take_logs() -> String {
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

pub(crate) const CURRENT_PAGE: &str = r#"aria-current="page""#;

/// Asserts that the page marks one nav link as the current page: the link
/// to `href`.
pub(crate) fn assert_current_section(response: &TestResponse, href: &str) {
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

pub(crate) fn htmx_request(uri: &str, request_type: Option<&str>) -> Request<Body> {
    let mut request = Request::get(uri).header("HX-Request", "true");
    if let Some(request_type) = request_type {
        request = request.header("HX-Request-Type", request_type);
    }
    request.body(Body::empty()).unwrap()
}

pub(crate) fn request_as(uri: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut request = Request::get(uri);
    for &(name, value) in headers {
        request = request.header(name, value);
    }
    request.body(Body::empty()).unwrap()
}

pub(crate) fn assert_unauthorized_message(response: &TestResponse) {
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

/// Posts the fields as a URL-encoded form, with extra headers.
pub(crate) async fn post_form_with(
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

/// Inserts a Livsmedelsverket food with the given values per 100 g and
/// returns its id. Unchecked, like the db tests: `just prepare` doesn't cover
/// test code.
pub(crate) async fn insert_food(db: &SqlitePool, name: &str, nutrients: [f64; 4]) -> FoodId {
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
pub(crate) fn draft(name: &str, servings: u32) -> RecipeDraft {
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

pub(crate) fn ingredient(
    section: Option<&str>,
    text: &str,
    food: Option<(FoodId, f64)>,
) -> IngredientDraft {
    IngredientDraft::new(
        section,
        text,
        food.map(|(id, grams)| (id, Grams::new(grams).unwrap())),
    )
    .unwrap()
}

pub(crate) fn step(section: Option<&str>, text: &str) -> Step {
    Step::new(section, text).unwrap()
}

pub(crate) async fn create(db: &SqlitePool, draft: &RecipeDraft) -> i64 {
    recipe_db::create_recipe(db, draft).await.unwrap().get()
}

#[track_caller]
pub(crate) fn assert_contains(response: &TestResponse, needle: &str) {
    assert!(
        response.body.contains(needle),
        "missing {needle:?} in:\n{}",
        response.body
    );
}

#[track_caller]
pub(crate) fn assert_lacks(response: &TestResponse, needle: &str) {
    assert!(
        !response.body.contains(needle),
        "unexpected {needle:?} in:\n{}",
        response.body
    );
}

/// Checks that the body contains the needles in this order, each after the
/// end of the one before.
#[track_caller]
pub(crate) fn assert_in_order(response: &TestResponse, needles: &[&str]) {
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

pub(crate) struct BytesResponse {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Vec<u8>,
}

impl BytesResponse {
    #[track_caller]
    pub(crate) fn header(&self, name: &header::HeaderName) -> &str {
        self.headers
            .get(name)
            .unwrap_or_else(|| panic!("missing {name} header"))
            .to_str()
            .unwrap()
    }
}

/// Sends the request and keeps the body as bytes, for responses that
/// aren't text.
pub(crate) async fn send_bytes(app: Router, request: Request<Body>) -> BytesResponse {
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

pub(crate) async fn get_image(
    app: Router,
    uri: &str,
    if_none_match: Option<&str>,
) -> BytesResponse {
    let mut request = Request::get(uri);
    if let Some(etag) = if_none_match {
        request = request.header(header::IF_NONE_MATCH, etag);
    }
    send_bytes(app, request.body(Body::empty()).unwrap()).await
}

/// Today in Stockholm, as the cook form computes it.
pub(crate) fn today() -> jiff::civil::Date {
    let zone = jiff::tz::TimeZone::get("Europe/Stockholm").unwrap();
    jiff::Timestamp::now().to_zoned_datetime(zone).date()
}
