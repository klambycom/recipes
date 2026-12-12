use std::io;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use recipe_db::SqlitePool;
use recipe_web::{AppState, VERSION, router};
use tower::ServiceExt;
use tracing_subscriber::fmt::MakeWriter;

/// A migrated in-memory database with a single connection, so every request
/// sees the same database.
async fn database() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

fn app(db: &SqlitePool) -> Router {
    router(AppState { db: db.clone() })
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
            .contains(&format!("recipe-app v{VERSION}</small>")),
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

/// Collects the log lines written at INFO and above while it is the current
/// thread's subscriber. `#[tokio::test]` runs the test on one thread.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl Logs {
    fn capture(&self) -> tracing::subscriber::DefaultGuard {
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_ansi(false)
            .with_writer(self.clone())
            .finish();
        tracing::subscriber::set_default(subscriber)
    }

    fn take(&self) -> String {
        String::from_utf8(std::mem::take(&mut *self.0.lock().unwrap())).unwrap()
    }
}

impl io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Logs {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn healthz_is_left_out_of_info_request_logs() {
    let db = database().await;
    let logs = Logs::default();
    let _guard = logs.capture();

    let response = get(app(&db), "/healthz").await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(logs.take(), "");

    let response = get(app(&db), "/").await;
    assert_eq!(response.status, StatusCode::OK);
    let output = logs.take();
    assert!(output.contains("finished processing request"), "{output}");
}

#[tokio::test]
async fn failed_health_check_is_still_logged() {
    let db = database().await;
    db.close().await;
    let logs = Logs::default();
    let _guard = logs.capture();

    let response = get(app(&db), "/healthz").await;

    assert_eq!(response.status, StatusCode::SERVICE_UNAVAILABLE);
    let output = logs.take();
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
async fn unknown_static_asset_returns_404() {
    let db = database().await;

    let response = get(app(&db), "/static/missing.js").await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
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
