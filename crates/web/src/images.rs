//! A recipe's image (ADR 0012): serving the stored JPEG.
//!
//! The image URL carries the image's hash as `v`, so the same URL always
//! means the same bytes. A URL with the current hash is cached for a year;
//! any other URL is revalidated, so an old link still gets the current image.

use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use crate::assets::if_none_match;
use crate::error::AppError;
use crate::recipes::parse_id;
use crate::routes::AppState;

/// The URL of a recipe's image with the given hash.
pub(crate) fn image_url(id: i64, hash: &str) -> String {
    format!("/recipes/{id}/image?v={hash}")
}

/// The query of the image URL. `v` is kept as text, so that any value is
/// accepted and only compared with the current hash.
#[derive(Debug, Default, Deserialize)]
pub struct ImageQuery {
    v: Option<String>,
}

/// `GET /recipes/{id}/image`: the recipe's JPEG, or 404 when the recipe
/// doesn't exist or has no image. Cached for a year when `v` is the current
/// hash, and revalidated through the `ETag` otherwise.
pub async fn serve(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<ImageQuery>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let id = parse_id(&id)?;
    let image = recipe_db::get_recipe_image(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;

    let current = query
        .ok()
        .and_then(|Query(query)| query.v)
        .is_some_and(|v| v == image.hash);
    let cache_control = HeaderValue::from_static(if current {
        "private, max-age=31536000, immutable"
    } else {
        "no-cache"
    });
    let etag = format!("\"{}\"", image.hash);
    let not_modified = if_none_match(&headers, &etag);
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CACHE_CONTROL, cache_control);
    // The web layer stores hex digits; a hash that isn't a valid header value
    // only loses the `ETag`.
    if let Ok(etag) = HeaderValue::try_from(etag) {
        response_headers.insert(header::ETAG, etag);
        if not_modified {
            return Ok((StatusCode::NOT_MODIFIED, response_headers).into_response());
        }
    }

    response_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    Ok((response_headers, image.jpeg).into_response())
}
