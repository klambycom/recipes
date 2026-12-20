//! A recipe's image (ADR 0012): serving the stored JPEG and its thumbnail,
//! and the image page to upload, replace and remove it.
//!
//! The image URL carries the image's hash as `v`, so the same URL always
//! means the same bytes. A URL with the current hash is cached for a year;
//! any other URL is revalidated, so an old link still gets the current image.
//! The thumbnail URL works the same way, with the hash and
//! [`recipe_image::THUMBNAIL_VERSION`] as `v`. Thumbnails are resized from
//! the stored JPEG on each request, not stored (ADR 0013).

use std::sync::Arc;

use askama::Template;
use axum::body::{Body, Bytes};
use axum::extract::multipart::MultipartError;
use axum::extract::rejection::QueryRejection;
use axum::extract::{FromRequest, Multipart, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use http_body_util::BodyExt;
use recipe_db::StoredRecipe;
use recipe_domain::recipe::RecipeId;
use recipe_image::ImageError;
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::assets::{fnv1a, if_none_match};
use crate::auth::Layout;
use crate::error::AppError;
use crate::recipes::{ImageView, parse_id};
use crate::routes::AppState;

/// The largest request body the upload route accepts, so that a phone photo
/// fits. Other routes keep axum's default of 2 MB.
pub(crate) const UPLOAD_LIMIT: usize = 15_000_000;

/// The most of a body over [`UPLOAD_LIMIT`] that is read and dropped before
/// the 413 page is sent. A client still sending when the server closes the
/// connection may show a connection error instead of the page.
const DRAIN_LIMIT: usize = 30_000_000;

/// The URL of a recipe's image with the given hash.
pub(crate) fn image_url(id: i64, hash: &str) -> String {
    format!("/recipes/{id}/image?v={hash}")
}

/// The URL of a recipe's thumbnail for the image with the given hash.
pub(crate) fn thumbnail_url(id: i64, hash: &str) -> String {
    format!("/recipes/{id}/thumbnail?v={}", thumbnail_version(hash))
}

/// The `v` of the current thumbnail of the image with the given hash.
fn thumbnail_version(hash: &str) -> String {
    format!("{hash}-{}", recipe_image::THUMBNAIL_VERSION)
}

/// The query of the image and thumbnail URLs. `v` is kept as text, so that
/// any value is accepted and only compared with the current one.
#[derive(Debug, Default, Deserialize)]
pub struct ImageQuery {
    v: Option<String>,
}

/// Whether the query's `v` is `current`. A query that doesn't parse, such as
/// one with two `v`s, isn't.
fn is_current(query: Result<Query<ImageQuery>, QueryRejection>, current: &str) -> bool {
    query
        .ok()
        .and_then(|Query(query)| query.v)
        .is_some_and(|v| v == current)
}

/// The caching headers of an image response, or the whole 304 response when
/// the request's `If-None-Match` matches `etag`.
///
/// A response for the current `v` is cached for a year; any other one is
/// revalidated. The web layer stores hex digits as hashes; an `etag` that
/// isn't a valid header value only loses the `ETag`, and so never gives a
/// 304.
fn cache_headers(request: &HeaderMap, current: bool, etag: &str) -> Result<HeaderMap, Response> {
    let cache_control = HeaderValue::from_static(if current {
        "private, max-age=31536000, immutable"
    } else {
        "no-cache"
    });
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, cache_control);
    if let Ok(value) = HeaderValue::try_from(etag) {
        headers.insert(header::ETAG, value);
        if if_none_match(request, etag) {
            return Err((StatusCode::NOT_MODIFIED, headers).into_response());
        }
    }
    Ok(headers)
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

    let current = is_current(query, &image.hash);
    let etag = format!("\"{}\"", image.hash);
    let mut response_headers = match cache_headers(&headers, current, &etag) {
        Ok(response_headers) => response_headers,
        Err(not_modified) => return Ok(not_modified),
    };

    response_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    Ok((response_headers, image.jpeg).into_response())
}

/// `GET /recipes/{id}/thumbnail`: the recipe list's thumbnail of the
/// recipe's image, resized from the stored JPEG, or 404 when the recipe
/// doesn't exist or has no image. Cached like [`serve`], with the hash and
/// [`recipe_image::THUMBNAIL_VERSION`] as `v`, and an `ETag` that differs
/// from the full image's.
///
/// A matching `If-None-Match` gets its 304 before the resize. The resize
/// shares [`AppState::image_permits`] with uploads.
pub async fn thumbnail(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<ImageQuery>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let id = parse_id(&id)?;
    let image = recipe_db::get_recipe_image(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;

    let current = is_current(query, &thumbnail_version(&image.hash));
    let etag = format!(
        "\"{}-thumb{}\"",
        image.hash,
        recipe_image::THUMBNAIL_VERSION
    );
    let mut response_headers = match cache_headers(&headers, current, &etag) {
        Ok(response_headers) => response_headers,
        Err(not_modified) => return Ok(not_modified),
    };

    let jpeg = image.jpeg;
    let thumbnail = one_at_a_time(&state.image_permits, move || recipe_image::thumbnail(&jpeg))
        .await?
        .map_err(|err| AppError::Image(err.into()))?;

    response_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    Ok((response_headers, thumbnail.bytes).into_response())
}

/// The image page: the current image, a file field to upload a new one, and
/// a Remove button when there is an image.
#[derive(Template)]
#[template(path = "recipes/image.html")]
struct ImagePage {
    id: i64,
    name: String,
    image: Option<ImageView>,
    error: Option<&'static str>,
    layout: Layout,
}

impl ImagePage {
    fn new(
        id: RecipeId,
        stored: &StoredRecipe,
        error: Option<&'static str>,
        layout: Layout,
    ) -> Self {
        Self {
            id: id.get(),
            name: stored.recipe.name.as_str().to_owned(),
            image: stored.image.as_ref().map(|image| ImageView::new(id, image)),
            error,
            layout,
        }
    }
}

const CHOOSE_AN_IMAGE: &str = "Choose an image.";
const UNSUPPORTED: &str = "Use a JPEG, PNG or WebP image.";
const TOO_LARGE: &str = "The image is too large. Use one under 15 MB.";
const TOO_MANY_PIXELS: &str = "The image has too many pixels.";

/// The image page again with a message, and the status code.
fn invalid(
    status: StatusCode,
    id: RecipeId,
    stored: &StoredRecipe,
    message: &'static str,
    layout: Layout,
) -> Result<Response, AppError> {
    let page = ImagePage::new(id, stored, Some(message), layout);
    Ok((status, Html(page.render()?)).into_response())
}

/// `GET /recipes/{id}/image/edit`: the image page.
pub async fn edit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let id = parse_id(&id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Html(ImagePage::new(id, &stored, None, layout).render()?))
}

/// `POST /recipes/{id}/image`: stores the uploaded image and redirects to the
/// recipe, or shows the image page again with a message: 413 for a body over
/// [`UPLOAD_LIMIT`], 422 for anything else. A missing recipe is a 404, even
/// for a body that isn't multipart, and a body that isn't multipart is a 400.
///
/// A declared `Content-Length` over the limit gets the 413 page before the
/// body is parsed; a body without one meets the limit while it is read.
pub async fn upload(
    State(state): State<AppState>,
    Path(id): Path<String>,
    layout: Layout,
    request: Request,
) -> Result<Response, AppError> {
    let id = parse_id(&id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    if declared_length(request.headers()).is_some_and(|length| length > UPLOAD_LIMIT) {
        drain(request.into_body(), DRAIN_LIMIT).await;
        return invalid(
            StatusCode::PAYLOAD_TOO_LARGE,
            id,
            &stored,
            TOO_LARGE,
            layout,
        );
    }
    // Built here instead of taken as an extractor, so that the 404 and the
    // `Content-Length` check come first. It still applies the route's
    // `DefaultBodyLimit`.
    let mut multipart = match Multipart::from_request(request, &state).await {
        Ok(multipart) => multipart,
        Err(rejection) => return Ok(rejection.into_response()),
    };

    let upload = match image_field(&mut multipart).await {
        Ok(Some(upload)) if !upload.is_empty() => upload,
        // Browsers send an empty part when no file is chosen.
        Ok(_) => {
            return invalid(
                StatusCode::UNPROCESSABLE_ENTITY,
                id,
                &stored,
                CHOOSE_AN_IMAGE,
                layout,
            );
        }
        Err(err) if err.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return invalid(
                StatusCode::PAYLOAD_TOO_LARGE,
                id,
                &stored,
                TOO_LARGE,
                layout,
            );
        }
        Err(err) => return Ok((StatusCode::BAD_REQUEST, err.body_text()).into_response()),
    };

    let processed =
        one_at_a_time(&state.image_permits, move || recipe_image::process(&upload)).await?;
    let jpeg = match processed {
        Ok(jpeg) => jpeg,
        Err(ImageError::Unsupported) => {
            return invalid(
                StatusCode::UNPROCESSABLE_ENTITY,
                id,
                &stored,
                UNSUPPORTED,
                layout,
            );
        }
        Err(ImageError::TooManyPixels) => {
            return invalid(
                StatusCode::UNPROCESSABLE_ENTITY,
                id,
                &stored,
                TOO_MANY_PIXELS,
                layout,
            );
        }
        Err(err @ ImageError::Encode(_)) => return Err(AppError::Image(err.into())),
    };

    let hash = format!("{:016x}", fnv1a(&jpeg.bytes));
    recipe_db::set_recipe_image(&state.db, id, &jpeg.bytes, jpeg.width, jpeg.height, &hash).await?;
    Ok(Redirect::to(&format!("/recipes/{}", id.get())).into_response())
}

/// Runs `task` in `spawn_blocking` once it has a permit from `permits`. The
/// task holds the permit until it ends, even when the request is dropped
/// first, so the permits bound how many tasks run at once.
async fn one_at_a_time<T: Send + 'static>(
    permits: &Arc<Semaphore>,
    task: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AppError> {
    let permit = Arc::clone(permits)
        .acquire_owned()
        .await
        .map_err(|err| AppError::Image(err.into()))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        task()
    })
    .await
    .map_err(|err| AppError::Image(err.into()))
}

/// The request's `Content-Length`, if it has a valid one.
fn declared_length(headers: &HeaderMap) -> Option<usize> {
    headers
        .get(header::CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

/// Reads and drops the body, up to about `max` bytes, so the client can
/// finish sending and read the response.
async fn drain(mut body: Body, max: usize) {
    let mut read = 0;
    while read < max {
        match body.frame().await {
            Some(Ok(frame)) => read += frame.data_ref().map_or(0, Bytes::len),
            _ => break,
        }
    }
}

/// The bytes of the first `image` field, or `None` without one. Reads the
/// whole body, ignoring the other fields.
async fn image_field(multipart: &mut Multipart) -> Result<Option<Bytes>, MultipartError> {
    let mut image = None;
    while let Some(field) = multipart.next_field().await? {
        if image.is_none() && field.name() == Some("image") {
            image = Some(field.bytes().await?);
        }
    }
    Ok(image)
}

/// `POST /recipes/{id}/image/remove`: removes the recipe's image, if it has
/// one, and redirects to the recipe.
pub async fn remove(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Redirect, AppError> {
    let id = parse_id(&id)?;
    // `remove_recipe_image` succeeds for a missing recipe, so look it up
    // first for the 404.
    recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    recipe_db::remove_recipe_image(&state.db, id).await?;
    Ok(Redirect::to(&format!("/recipes/{}", id.get())))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn thumbnail_url_has_the_hash_and_the_thumbnail_version() {
        assert_eq!(
            thumbnail_url(7, "0123456789abcdef"),
            "/recipes/7/thumbnail?v=0123456789abcdef-1"
        );
    }

    #[tokio::test]
    async fn a_task_waits_while_the_permit_is_held() {
        let permits = Arc::new(Semaphore::new(1));
        let ran = Arc::new(AtomicBool::new(false));
        let held = Arc::clone(&permits).acquire_owned().await.unwrap();

        let waiting = tokio::spawn({
            let permits = Arc::clone(&permits);
            let ran = Arc::clone(&ran);
            async move { one_at_a_time(&permits, move || ran.store(true, Ordering::SeqCst)).await }
        });
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        assert!(!ran.load(Ordering::SeqCst));
        assert!(!waiting.is_finished());

        drop(held);
        waiting.await.unwrap().unwrap();
        assert!(ran.load(Ordering::SeqCst));
        assert_eq!(permits.available_permits(), 1);
    }

    #[tokio::test]
    async fn the_task_holds_the_permit_while_it_runs() {
        let permits = Arc::new(Semaphore::new(1));
        let inside = Arc::clone(&permits);
        let available = one_at_a_time(&permits, move || inside.available_permits())
            .await
            .unwrap();
        assert_eq!(available, 0);
        assert_eq!(permits.available_permits(), 1);
    }

    #[tokio::test]
    async fn a_panicking_task_gives_the_permit_back() {
        let permits = Arc::new(Semaphore::new(1));
        let result = one_at_a_time(&permits, || panic!("processing failed")).await;
        assert!(matches!(result, Err(AppError::Image(_))));
        assert_eq!(permits.available_permits(), 1);
    }
}
