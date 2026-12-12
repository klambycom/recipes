//! Static files embedded in the binary and served under `/static/`.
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

static ASSETS: [Asset; 3] = [
    asset!("htmx.min.js", "text/javascript; charset=utf-8"),
    asset!("pico.min.css", "text/css; charset=utf-8"),
    asset!("app.css", "text/css; charset=utf-8"),
];

/// 64-bit FNV-1a, evaluated at compile time for the `ETag`s.
const fn fnv1a(bytes: &[u8]) -> u64 {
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
    let Some(asset) = ASSETS.iter().find(|asset| asset.name == path) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let etag = HeaderValue::try_from(format!("\"{:016x}\"", asset.hash))
        .expect("a hex string is a valid header value");
    let cache_control = HeaderValue::from_static("no-cache");

    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|tag| tag.trim() == "*" || tag.trim().as_bytes() == etag.as_bytes())
        });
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
