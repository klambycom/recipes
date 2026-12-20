//! `fetch` against a local server on `127.0.0.1`, which the tests allow.
//! `fetch` blocks, so the tests call it through `spawn_blocking`, which
//! leaves the test runtime free to serve the request.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, Request};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect};
use axum::routing::get;
use recipe_import::{FetchError, Limits, fetch};
use tokio::net::TcpListener;

const PAGE: &str = "<html><head><title>Testsida</title></head><body>Hej</body></html>";
const USER_AGENT: &str = "recipe-app/test";
/// The test server's address, the only non-public address the tests allow.
const ALLOWED: &[IpAddr] = &[IpAddr::V4(Ipv4Addr::LOCALHOST)];

/// A server for the tests, with the number of requests it has received.
struct Server {
    base: String,
    hits: Arc<AtomicUsize>,
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

/// Serves `app` on a free port of `127.0.0.1` until the test ends.
async fn serve(app: Router) -> Server {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    let app = app.layer(middleware::from_fn(move |request: Request, next: Next| {
        counter.fetch_add(1, Ordering::SeqCst);
        next.run(request)
    }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server {
        base: format!("http://{address}"),
        hits,
    }
}

fn pages() -> Router {
    Router::new()
        .route(
            "/recipe",
            get(|| async { ([(header::CONTENT_TYPE, "text/html")], PAGE) }),
        )
        .route("/redirect", get(|| async { Redirect::to("/recipe") }))
        .route("/loop", get(|| async { Redirect::to("/loop") }))
        .route(
            "/to-user-agent",
            get(|| async { Redirect::to("/user-agent") }),
        )
        .route(
            "/to-ftp",
            get(|| async { Redirect::to("ftp://example.com/recept") }),
        )
        .route(
            "/chain/{n}",
            get(|Path(n): Path<u32>| async move {
                if n == 0 {
                    Redirect::to("/recipe")
                } else {
                    Redirect::to(&format!("/chain/{}", n - 1))
                }
            }),
        )
        .route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                PAGE
            }),
        )
        .route(
            "/bytes/{n}",
            get(|Path(n): Path<usize>| async move { "a".repeat(n) }),
        )
        .route(
            "/latin1",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/html; charset=iso-8859-1")],
                    b"r\xF6dbetor".to_vec(),
                )
            }),
        )
        .route(
            "/user-agent",
            get(|headers: HeaderMap| async move {
                headers[header::USER_AGENT].to_str().unwrap().to_owned()
            }),
        )
        .route(
            "/error",
            get(|| async { (StatusCode::INTERNAL_SERVER_ERROR, PAGE).into_response() }),
        )
        .route(
            "/to-private",
            get(|| async { Redirect::to("http://10.0.0.1/") }),
        )
        .route(
            "/to-ipv6-loopback",
            get(|headers: HeaderMap| async move {
                // The same port on `[::1]`, taken from `Host: 127.0.0.1:<port>`.
                let host = headers[header::HOST].to_str().unwrap();
                let port = host.rsplit_once(':').unwrap().1;
                Redirect::to(&format!("http://[::1]:{port}/recipe"))
            }),
        )
}

/// Runs `fetch` on a blocking thread, allowing only [`ALLOWED`].
async fn fetch_with(url: String, limits: Limits) -> Result<String, FetchError> {
    fetch_allowing(url, limits, ALLOWED).await
}

/// Runs `fetch` on a blocking thread, allowing only `allowed`.
async fn fetch_allowing(
    url: String,
    limits: Limits,
    allowed: &'static [IpAddr],
) -> Result<String, FetchError> {
    tokio::task::spawn_blocking(move || fetch(&url, USER_AGENT, &limits, allowed))
        .await
        .unwrap()
}

async fn fetch_default(url: String) -> Result<String, FetchError> {
    fetch_with(url, Limits::default()).await
}

#[tokio::test]
async fn fetches_a_page() {
    let server = serve(pages()).await;

    assert_eq!(fetch_default(server.url("/recipe")).await.unwrap(), PAGE);
}

#[tokio::test]
async fn trims_the_url() {
    let server = serve(pages()).await;

    let url = format!("  {}\n", server.url("/recipe"));
    assert_eq!(fetch_default(url).await.unwrap(), PAGE);
}

#[tokio::test]
async fn sends_the_user_agent() {
    let server = serve(pages()).await;

    assert_eq!(
        fetch_default(server.url("/user-agent")).await.unwrap(),
        USER_AGENT
    );
}

#[tokio::test]
async fn sends_the_user_agent_after_a_redirect() {
    let server = serve(pages()).await;

    assert_eq!(
        fetch_default(server.url("/to-user-agent")).await.unwrap(),
        USER_AGENT
    );
}

#[tokio::test]
async fn an_invalid_user_agent_is_a_transport_error() {
    let server = serve(pages()).await;
    let url = server.url("/recipe");

    let error = tokio::task::spawn_blocking(move || {
        fetch(&url, "recipe\napp", &Limits::default(), ALLOWED)
    })
    .await
    .unwrap()
    .unwrap_err();
    assert!(
        matches!(error, FetchError::Transport(ureq::Error::Http(_))),
        "{error:?}"
    );
    assert_eq!(server.hits(), 0);
}

#[tokio::test]
async fn a_404_is_an_error() {
    let server = serve(pages()).await;

    let error = fetch_default(server.url("/missing")).await.unwrap_err();
    assert!(matches!(error, FetchError::Status(404)), "{error:?}");
}

#[tokio::test]
async fn a_500_is_an_error() {
    let server = serve(pages()).await;

    let error = fetch_default(server.url("/error")).await.unwrap_err();
    assert!(matches!(error, FetchError::Status(500)), "{error:?}");
}

#[tokio::test]
async fn follows_a_redirect() {
    let server = serve(pages()).await;

    assert_eq!(fetch_default(server.url("/redirect")).await.unwrap(), PAGE);
}

#[tokio::test]
async fn follows_up_to_the_redirect_limit() {
    let server = serve(pages()).await;
    let limits = Limits {
        max_redirects: 3,
        ..Limits::default()
    };

    // `/chain/2` redirects three times: to `/chain/1`, `/chain/0` and `/recipe`.
    assert_eq!(
        fetch_with(server.url("/chain/2"), limits.clone())
            .await
            .unwrap(),
        PAGE
    );
    let error = fetch_with(server.url("/chain/3"), limits)
        .await
        .unwrap_err();
    assert!(
        matches!(error, FetchError::Transport(ureq::Error::TooManyRedirects)),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_redirect_loop_is_an_error() {
    let server = serve(pages()).await;

    let error = fetch_default(server.url("/loop")).await.unwrap_err();
    assert!(
        matches!(error, FetchError::Transport(ureq::Error::TooManyRedirects)),
        "{error:?}"
    );
    // The first request and the five redirects it follows.
    assert_eq!(server.hits(), 6);
}

#[tokio::test]
async fn a_redirect_to_an_unsupported_scheme_is_a_transport_error() {
    let server = serve(pages()).await;

    let error = fetch_default(server.url("/to-ftp")).await.unwrap_err();
    assert!(
        matches!(error, FetchError::Transport(ureq::Error::BadUri(_))),
        "{error:?}"
    );
    assert_eq!(server.hits(), 1);
}

#[tokio::test]
async fn a_slow_response_times_out() {
    let server = serve(pages()).await;
    let limits = Limits {
        timeout: Duration::from_millis(200),
        ..Limits::default()
    };

    let error = fetch_with(server.url("/slow"), limits).await.unwrap_err();
    assert!(
        matches!(error, FetchError::Transport(ureq::Error::Timeout(_))),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_body_over_the_limit_is_an_error() {
    let server = serve(pages()).await;
    let limits = Limits {
        max_body_bytes: 1000,
        ..Limits::default()
    };

    assert_eq!(
        fetch_with(server.url("/bytes/1000"), limits.clone())
            .await
            .unwrap()
            .len(),
        1000
    );
    let error = fetch_with(server.url("/bytes/1001"), limits)
        .await
        .unwrap_err();
    assert!(matches!(error, FetchError::TooLarge(1000)), "{error:?}");
}

#[tokio::test]
async fn bytes_that_are_not_utf8_become_question_marks() {
    let server = serve(pages()).await;

    assert_eq!(
        fetch_default(server.url("/latin1")).await.unwrap(),
        "r?dbetor"
    );
}

#[tokio::test]
async fn an_ftp_url_never_reaches_the_network() {
    let server = serve(pages()).await;
    let url = server.url("/recipe").replacen("http://", "ftp://", 1);

    let error = fetch_default(url.clone()).await.unwrap_err();
    assert!(
        matches!(&error, FetchError::InvalidUrl(invalid) if *invalid == url),
        "{error:?}"
    );
    assert_eq!(server.hits(), 0);
}

#[tokio::test]
async fn text_that_is_not_a_url_is_invalid() {
    for url in ["", "example.com/recept", "http://", "http://exa mple.com/"] {
        let error = fetch_default(url.to_owned()).await.unwrap_err();
        assert!(
            matches!(error, FetchError::InvalidUrl(_)),
            "{url:?}: {error:?}"
        );
    }
}

#[tokio::test]
async fn a_refused_connection_is_an_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);

    let error = fetch_default(format!("http://{address}/"))
        .await
        .unwrap_err();
    assert!(matches!(error, FetchError::Transport(_)), "{error:?}");
}

#[tokio::test]
async fn a_loopback_address_that_is_not_allowed_is_blocked() {
    let server = serve(pages()).await;

    let error = fetch_allowing(server.url("/recipe"), Limits::default(), &[])
        .await
        .unwrap_err();
    assert!(
        matches!(error, FetchError::Blocked(IpAddr::V4(Ipv4Addr::LOCALHOST))),
        "{error:?}"
    );
    assert_eq!(server.hits(), 0);
}

#[tokio::test]
async fn a_name_that_resolves_to_loopback_is_blocked() {
    let server = serve(pages()).await;
    let url = server.url("/recipe").replacen("127.0.0.1", "localhost", 1);

    let error = fetch_allowing(url, Limits::default(), &[])
        .await
        .unwrap_err();
    assert!(
        matches!(error, FetchError::Blocked(ip) if ip.is_loopback()),
        "{error:?}"
    );
    assert_eq!(server.hits(), 0);
}

#[tokio::test]
async fn a_redirect_to_a_private_address_is_blocked() {
    let server = serve(pages()).await;

    let error = fetch_default(server.url("/to-private")).await.unwrap_err();
    assert!(
        matches!(error, FetchError::Blocked(ip) if ip == IpAddr::from([10, 0, 0, 1])),
        "{error:?}"
    );
    assert_eq!(server.hits(), 1);
}

#[tokio::test]
async fn a_redirect_to_ipv6_loopback_is_blocked() {
    let server = serve(pages()).await;

    let error = fetch_default(server.url("/to-ipv6-loopback"))
        .await
        .unwrap_err();
    assert!(
        matches!(error, FetchError::Blocked(IpAddr::V6(Ipv6Addr::LOCALHOST))),
        "{error:?}"
    );
    assert_eq!(server.hits(), 1);
}

#[tokio::test]
async fn the_cloud_metadata_address_is_blocked() {
    let error = fetch_default("http://169.254.169.254/".to_owned())
        .await
        .unwrap_err();
    assert!(
        matches!(error, FetchError::Blocked(ip) if ip == IpAddr::from([169, 254, 169, 254])),
        "{error:?}"
    );
}
