//! Static files embedded in the binary and served under `/static/`, plus
//! `/favicon.ico` at the root.
//!
//! The URLs don't change between versions, so responses use
//! `Cache-Control: no-cache` with an `ETag`: browsers keep their copy but
//! revalidate it, and get an empty `304 Not Modified` while it is current.

use axum::extract::Path;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

struct Asset {
    name: &'static str,
    content_type: &'static str,
    body: &'static [u8],
    hash: u64,
}

macro_rules! asset {
    ($name:literal, $content_type:literal) => {{
        let body = include_bytes!(concat!("../static/", $name));
        Asset {
            name: $name,
            content_type: $content_type,
            body,
            hash: fnv1a(body),
        }
    }};
}

static ASSETS: [Asset; 7] = [
    asset!("htmx.min.js", "text/javascript; charset=utf-8"),
    asset!("pico.min.css", "text/css; charset=utf-8"),
    asset!("app.css", "text/css; charset=utf-8"),
    asset!("recipe.js", "text/javascript; charset=utf-8"),
    asset!("favicon.svg", "image/svg+xml"),
    asset!("apple-touch-icon.png", "image/png"),
    asset!("favicon.ico", "image/x-icon"),
];

/// 64-bit FNV-1a, evaluated at compile time for the `ETag`s, and at run time
/// for the hash of a recipe image.
pub(crate) const fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    hash
}

/// Handler for `GET /static/{*path}`.
pub async fn serve(Path(path): Path<String>, headers: HeaderMap) -> Response {
    respond(&path, &headers)
}

/// Handler for `GET /favicon.ico`, which browsers request from the root.
pub async fn favicon(headers: HeaderMap) -> Response {
    respond("favicon.ico", &headers)
}

fn respond(name: &str, headers: &HeaderMap) -> Response {
    let Some(asset) = ASSETS.iter().find(|asset| asset.name == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let etag = format!("\"{:016x}\"", asset.hash);
    let not_modified = if_none_match(headers, &etag);
    let etag = HeaderValue::try_from(etag).expect("a hex string is a valid header value");
    let cache_control = HeaderValue::from_static("no-cache");

    if not_modified {
        return (
            StatusCode::NOT_MODIFIED,
            [(header::ETAG, etag), (header::CACHE_CONTROL, cache_control)],
        )
            .into_response();
    }

    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static(asset.content_type),
            ),
            (header::ETAG, etag),
            (header::CACHE_CONTROL, cache_control),
        ],
        asset.body,
    )
        .into_response()
}

/// Whether an `If-None-Match` header matches `etag`. The header can be a
/// comma-separated list or `*`, and uses weak comparison: a `W/` prefix is
/// ignored on both sides.
pub(crate) fn if_none_match(headers: &HeaderMap, etag: &str) -> bool {
    let etag = etag.trim_start_matches("W/");
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|tag| tag == "*" || tag.trim_start_matches("W/") == etag)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(values: &[&'static str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(header::IF_NONE_MATCH, HeaderValue::from_static(value));
        }
        headers
    }

    #[test]
    fn if_none_match_compares_weakly() {
        let etag = "\"abc\"";
        assert!(if_none_match(&headers(&["\"abc\""]), etag));
        assert!(if_none_match(&headers(&["W/\"abc\""]), etag));
        assert!(!if_none_match(&headers(&["\"abd\""]), etag));
        assert!(!if_none_match(&headers(&[]), etag));
    }

    #[test]
    fn if_none_match_accepts_lists_and_star() {
        let etag = "\"abc\"";
        assert!(if_none_match(&headers(&["\"x\", W/\"abc\""]), etag));
        assert!(if_none_match(&headers(&["\"x\"", "\"abc\""]), etag));
        assert!(if_none_match(&headers(&["*"]), etag));
    }
}
