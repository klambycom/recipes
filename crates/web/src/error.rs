//! Errors returned by handlers, and how they are shown to the user.
//!
//! A handler returns `Result<_, AppError>`. [`AppError`]'s `IntoResponse`
//! logs the full error chain and returns the status code with a
//! [`RenderError`] marker instead of a body. The [`render_errors`] middleware
//! then renders the marker as the full error page, or as an error fragment
//! when the request came from htmx (`HX-Request`), so htmx never swaps a
//! whole page into a fragment.

use std::error::Error as StdError;
use std::fmt::Write as _;

use askama::Template;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(transparent)]
    Db(#[from] recipe_db::Error),

    #[error("cannot render template")]
    Render(#[from] askama::Error),
}

impl AppError {
    fn status(&self) -> StatusCode {
        match self {
            Self::Db(_) | Self::Render(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();
        tracing::error!(status = status.as_u16(), error = %chain(&self), "request failed");

        let mut response = status.into_response();
        response.extensions_mut().insert(RenderError { status });
        response
    }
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
}

/// Middleware that turns [`RenderError`] responses into the error page, or
/// into an error fragment for htmx requests.
pub async fn render_errors(request: Request, next: Next) -> Response {
    let htmx = request.headers().contains_key("hx-request");
    let response = next.run(request).await;

    let Some(&RenderError { status }) = response.extensions().get::<RenderError>() else {
        return response;
    };
    let message = status.canonical_reason().unwrap_or("Error");

    let page = ErrorPage {
        status: status.as_u16(),
        message,
    };
    let body = if htmx {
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
