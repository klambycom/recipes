//! Errors returned by handlers, and how they are shown to the user.
//!
//! A handler returns `Result<_, AppError>`. [`AppError`]'s `IntoResponse`
//! logs the full error chain and returns the status code with a
//! [`RenderError`] marker instead of a body. The [`render_errors`] middleware
//! then renders the marker as the full error page, or as an error fragment
//! when htmx asked for part of a page, so htmx never swaps a whole page into
//! a fragment.

use std::error::Error as StdError;
use std::fmt::Write as _;

use askama::Template;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};

use crate::auth::{Layout, current_user};
use crate::routes::AppState;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not found")]
    NotFound,

    /// Forward auth is on, and the request has no usable `Remote-User`.
    #[error("no signed-in user in the Remote-User header")]
    Unauthorized,

    /// A browser sent a state-changing request from another origin.
    #[error("cross-origin request rejected")]
    Forbidden,

    #[error(transparent)]
    Db(recipe_db::Error),

    #[error("cannot render template")]
    Render(#[from] askama::Error),

    /// Processing an uploaded image failed in a way that isn't the upload's
    /// fault: its task panicked, or encoding the JPEG failed.
    #[error("cannot process the image")]
    Image(#[source] Box<dyn StdError + Send + Sync>),
}

impl From<recipe_db::Error> for AppError {
    fn from(error: recipe_db::Error) -> Self {
        match error {
            recipe_db::Error::RecipeNotFound(_)
            | recipe_db::Error::BatchNotFound(_)
            | recipe_db::Error::FoodUnitNotFound { .. }
            | recipe_db::Error::MeasurementNotFound(_)
            | recipe_db::Error::LogEntryNotFound(_) => Self::NotFound,
            error => Self::Db(error),
        }
    }
}

impl AppError {
    fn status(&self) -> StatusCode {
        match self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::Db(_) | Self::Render(_) | Self::Image(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();
        if status.is_server_error() {
            tracing::error!(status = status.as_u16(), error = %chain(&self), "request failed");
        } else if matches!(self, Self::Unauthorized) {
            // A real user never gets here, because the proxy sends them to
            // Authelia first, so this points to a misconfigured proxy.
            tracing::warn!(status = status.as_u16(), error = %chain(&self), "request failed");
        } else if !matches!(self, Self::Forbidden) {
            // `Forbidden` is logged by the CSRF rejection closure, with the
            // reason, so it isn't logged again here.
            tracing::debug!(status = status.as_u16(), error = %chain(&self), "request failed");
        }

        let mut response = status.into_response();
        response.extensions_mut().insert(RenderError { status });
        response
    }
}

/// Renders `page` as a 422 response, for a form sent back with errors.
pub(crate) fn unprocessable(page: &impl Template) -> Result<Response, AppError> {
    Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
}

/// Formats an error and all its sources as `outer: inner: innermost`, like
/// anyhow's `{:#}`.
///
/// A source is skipped when the message so far already ends with it: some
/// errors, such as `sqlx::Error::Database`, include their source's message
/// in their own.
#[must_use]
pub fn chain(error: &dyn StdError) -> String {
    let mut out = error.to_string();
    let mut source = error.source();
    while let Some(error) = source {
        let message = error.to_string();
        if !out.ends_with(&message) {
            let _ = write!(out, ": {message}");
        }
        source = error.source();
    }
    out
}

/// Marks a response as an error that [`render_errors`] should render.
#[derive(Debug, Clone, Copy)]
pub struct RenderError {
    status: StatusCode,
}

/// The error page. Its `content` block on its own is the error fragment.
#[derive(Template)]
#[template(path = "error.html", blocks = ["content"])]
struct ErrorPage {
    status: u16,
    message: &'static str,
    detail: &'static str,
    layout: Layout,
}

/// Middleware that turns [`RenderError`] responses into the error page, or
/// into an error fragment for htmx requests that replace part of a page.
///
/// It runs outside [`require_user`](crate::auth::require_user), so the
/// [`CurrentUser`](crate::auth::CurrentUser) extension isn't set here. The
/// page's layout is built from the headers instead, and has no account for
/// a 401.
pub async fn render_errors(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let fragment = wants_fragment(request.headers());
    let layout = Layout::new(
        &state.auth,
        current_user(&state.auth, request.headers()).as_ref(),
    );
    let response = next.run(request).await;

    let Some(&RenderError { status }) = response.extensions().get::<RenderError>() else {
        return response;
    };
    let message = status.canonical_reason().unwrap_or("Error");

    let page = ErrorPage {
        status: status.as_u16(),
        message,
        detail: match status {
            StatusCode::NOT_FOUND => "There is nothing at this address.",
            StatusCode::UNAUTHORIZED => {
                "You're not signed in. This app expects to run behind Authelia."
            }
            StatusCode::FORBIDDEN => "This request came from another site and was blocked.",
            _ => "Something went wrong. Please try again.",
        },
        layout,
    };
    let body = if fragment {
        page.as_content().render()
    } else {
        page.render()
    };

    match body {
        Ok(body) => (status, Html(body)).into_response(),
        Err(error) => {
            tracing::error!(error = %chain(&error), "cannot render error page");
            (status, message).into_response()
        }
    }
}

/// Whether an htmx request swaps the response into part of the page.
///
/// htmx 4 sends `HX-Request-Type: full` instead of `partial` when it swaps
/// the whole `<body>` or picks part of the response with `hx-select` (for
/// example with `hx-boost`). Those requests need the full page, because a
/// bare fragment would replace the whole page or contain nothing to select.
fn wants_fragment(headers: &HeaderMap) -> bool {
    headers.contains_key("hx-request")
        && headers
            .get("hx-request-type")
            .is_none_or(|value| value.as_bytes() != b"full")
}

#[cfg(test)]
mod tests {
    use std::fmt;

    use super::*;

    #[derive(Debug)]
    struct Message {
        text: &'static str,
        source: Option<Box<Message>>,
    }

    impl fmt::Display for Message {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.text)
        }
    }

    impl StdError for Message {
        fn source(&self) -> Option<&(dyn StdError + 'static)> {
            self.source.as_deref().map(|source| source as _)
        }
    }

    fn error(text: &'static str, source: Option<Message>) -> Message {
        Message {
            text,
            source: source.map(Box::new),
        }
    }

    #[test]
    fn chain_joins_sources() {
        let err = error("outer", Some(error("inner", None)));
        assert_eq!(chain(&err), "outer: inner");
    }

    #[test]
    fn chain_skips_source_the_message_already_ends_with() {
        let err = error(
            "query failed: no such table",
            Some(error("no such table", Some(error("os error", None)))),
        );
        assert_eq!(chain(&err), "query failed: no such table: os error");
    }

    #[test]
    fn recipe_not_found_is_not_found() {
        let id = recipe_domain::recipe::RecipeId::new(1);
        let err = AppError::from(recipe_db::Error::RecipeNotFound(id));
        assert!(matches!(err, AppError::NotFound), "{err:?}");
        assert_eq!(err.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn batch_not_found_is_not_found() {
        let id = recipe_domain::recipe::BatchId::new(1);
        let err = AppError::from(recipe_db::Error::BatchNotFound(id));
        assert!(matches!(err, AppError::NotFound), "{err:?}");
        assert_eq!(err.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn food_unit_not_found_is_not_found() {
        let err = AppError::from(recipe_db::Error::FoodUnitNotFound {
            food: recipe_domain::food::FoodId::new(1),
            unit: recipe_domain::unit::FoodUnitId::new(2),
        });
        assert!(matches!(err, AppError::NotFound), "{err:?}");
        assert_eq!(err.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn measurement_not_found_is_not_found() {
        let id = recipe_domain::measurement::MeasurementId::new(1);
        let err = AppError::from(recipe_db::Error::MeasurementNotFound(id));
        assert!(matches!(err, AppError::NotFound), "{err:?}");
        assert_eq!(err.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn log_entry_not_found_is_not_found() {
        let id = recipe_domain::log::LogEntryId::new(1);
        let err = AppError::from(recipe_db::Error::LogEntryNotFound(id));
        assert!(matches!(err, AppError::NotFound), "{err:?}");
        assert_eq!(err.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn unauthorized_is_401() {
        assert_eq!(AppError::Unauthorized.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn other_db_errors_are_server_errors() {
        let id = recipe_domain::food::FoodId::new(1);
        let err = AppError::from(recipe_db::Error::UnknownFood(id));
        assert!(matches!(err, AppError::Db(_)), "{err:?}");
        assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn failed_image_processing_is_a_server_error() {
        let err = AppError::Image(error("task panicked", None).into());
        assert_eq!(chain(&err), "cannot process the image: task panicked");
        assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
