//! A recipe's image (ADR 0012): serving the stored JPEG, and the image page
//! to upload, replace and remove it.
//!
//! The image URL carries the image's hash as `v`, so the same URL always
//! means the same bytes. A URL with the current hash is cached for a year;
//! any other URL is revalidated, so an old link still gets the current image.

use askama::Template;
use axum::body::Bytes;
use axum::extract::multipart::{MultipartError, MultipartRejection};
use axum::extract::rejection::QueryRejection;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use recipe_db::StoredRecipe;
use recipe_domain::recipe::RecipeId;
use recipe_image::ImageError;
use serde::Deserialize;

use crate::assets::{fnv1a, if_none_match};
use crate::error::AppError;
use crate::recipes::{ImageView, parse_id};
use crate::routes::AppState;

/// The largest request body the upload route accepts, so that a phone photo
/// fits. Other routes keep axum's default of 2 MB.
pub(crate) const UPLOAD_LIMIT: usize = 15 * 1024 * 1024;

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
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CACHE_CONTROL, cache_control);
    // The web layer stores hex digits; a hash that isn't a valid header value
    // only loses the `ETag`, and so never gives a 304.
    let etag = format!("\"{}\"", image.hash);
    if let Ok(value) = HeaderValue::try_from(etag.as_str()) {
        response_headers.insert(header::ETAG, value);
        if if_none_match(&headers, &etag) {
            return Ok((StatusCode::NOT_MODIFIED, response_headers).into_response());
        }
    }

    response_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    Ok((response_headers, image.jpeg).into_response())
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
}

impl ImagePage {
    fn new(id: RecipeId, stored: &StoredRecipe, error: Option<&'static str>) -> Self {
        Self {
            id: id.get(),
            name: stored.recipe.name.as_str().to_owned(),
            image: stored.image.as_ref().map(|image| ImageView::new(id, image)),
            error,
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
) -> Result<Response, AppError> {
    let page = ImagePage::new(id, stored, Some(message));
    Ok((status, Html(page.render()?)).into_response())
}

/// `GET /recipes/{id}/image/edit`: the image page.
pub async fn edit(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Html<String>, AppError> {
    let id = parse_id(&id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Html(ImagePage::new(id, &stored, None).render()?))
}

/// `POST /recipes/{id}/image`: stores the uploaded image and redirects to the
/// recipe, or shows the image page again with a message: 413 for a body over
/// [`UPLOAD_LIMIT`], 422 for anything else. A missing recipe is a 404, even
/// for a body that isn't multipart, and a body that isn't multipart is a 400.
pub async fn upload(
    State(state): State<AppState>,
    Path(id): Path<String>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Response, AppError> {
    let id = parse_id(&id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let mut multipart = match multipart {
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
            );
        }
        Err(err) if err.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return invalid(StatusCode::PAYLOAD_TOO_LARGE, id, &stored, TOO_LARGE);
        }
        Err(err) => return Ok((StatusCode::BAD_REQUEST, err.body_text()).into_response()),
    };

    let processed = tokio::task::spawn_blocking(move || recipe_image::process(&upload))
        .await
        .map_err(|err| AppError::Image(err.into()))?;
    let jpeg = match processed {
        Ok(jpeg) => jpeg,
        Err(ImageError::Unsupported) => {
            return invalid(StatusCode::UNPROCESSABLE_ENTITY, id, &stored, UNSUPPORTED);
        }
        Err(ImageError::TooManyPixels) => {
            return invalid(
                StatusCode::UNPROCESSABLE_ENTITY,
                id,
                &stored,
                TOO_MANY_PIXELS,
            );
        }
        Err(err @ ImageError::Encode(_)) => return Err(AppError::Image(err.into())),
    };

    let hash = format!("{:016x}", fnv1a(&jpeg.bytes));
    recipe_db::set_recipe_image(&state.db, id, &jpeg.bytes, jpeg.width, jpeg.height, &hash).await?;
    Ok(Redirect::to(&format!("/recipes/{}", id.get())).into_response())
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
