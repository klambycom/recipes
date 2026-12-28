//! The router and its handlers.

use std::net::IpAddr;
use std::sync::Arc;

use askama::Template;
use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::handler::Handler;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use recipe_db::SqlitePool;
use tokio::sync::Semaphore;
use tower_http::csrf::{CsrfLayer, ProtectionError};
use tower_http::trace::{DefaultMakeSpan, DefaultOnFailure, DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::assets;
use crate::auth::{self, Auth, Layout};
use crate::error::{self, AppError};
use crate::{batches, foods, images, ingredients, log, recipes, weight};

#[derive(Debug, Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub auth: Arc<Auth>,
    /// One permit, shared by uploads and thumbnails, so that only one image
    /// is processed at a time: decoding an upload can take a few hundred MB,
    /// and image work never uses more than one core.
    pub image_permits: Arc<Semaphore>,
    /// The non-public addresses that URL import may fetch from anyway.
    /// Empty, except in tests, which allow their local server.
    pub import_allowed: Arc<[IpAddr]>,
}

impl AppState {
    #[must_use]
    pub fn new(db: SqlitePool, auth: Auth) -> Self {
        Self {
            db,
            auth: Arc::new(auth),
            image_permits: Arc::new(Semaphore::new(1)),
            import_allowed: Arc::from([]),
        }
    }

    /// Lets URL import fetch from exactly these non-public addresses, for
    /// tests against a local server.
    #[must_use]
    pub fn with_import_allowed(self, allowed: impl Into<Arc<[IpAddr]>>) -> Self {
        Self {
            import_allowed: allowed.into(),
            ..self
        }
    }
}

/// Builds the app's router with all routes and middleware.
///
/// Every route, and the fallback, needs a signed-in user, except the open
/// routes: `/healthz` for the probes, which reach the pod directly, the
/// static files, which the 401 page needs for its CSS, and `/favicon.ico`,
/// which browsers fetch on their own.
pub fn router(state: AppState) -> Router {
    let open = Router::new()
        .route("/static/{*path}", get(assets::serve))
        .route("/favicon.ico", get(assets::favicon));

    Router::new()
        .route("/", get(home))
        .route("/fragments/db-status", get(db_status))
        .route("/recipes", get(recipes::list).post(recipes::create))
        .route("/recipes/new", get(recipes::new))
        .route("/recipes/archived", get(recipes::archived))
        .route(
            "/recipes/import",
            get(recipes::import_form).post(recipes::import),
        )
        .route("/recipes/{id}", get(recipes::show).post(recipes::update))
        .route("/recipes/{id}/edit", get(recipes::edit))
        .route("/recipes/{id}/archive", post(recipes::archive))
        .route("/recipes/{id}/restore", post(recipes::restore))
        .route("/recipes/{id}/cook", get(batches::form).post(batches::cook))
        .route("/recipes/{id}/cook/preview", get(batches::preview))
        .route(
            "/recipes/{id}/image",
            get(images::serve)
                .post(images::upload.layer(DefaultBodyLimit::max(images::UPLOAD_LIMIT))),
        )
        .route("/recipes/{id}/image/edit", get(images::edit))
        .route("/recipes/{id}/image/remove", post(images::remove))
        .route("/recipes/{id}/thumbnail", get(images::thumbnail))
        .route("/recipes/{id}/ingredients", get(ingredients::page))
        .route(
            "/recipes/{id}/ingredients/{position}",
            post(ingredients::save),
        )
        .route(
            "/recipes/{id}/ingredients/{position}/remove",
            post(ingredients::remove),
        )
        .route(
            "/recipes/{id}/ingredients/{position}/edit",
            get(ingredients::editor),
        )
        .route(
            "/recipes/{id}/ingredients/{position}/foods",
            get(ingredients::foods),
        )
        .route(
            "/recipes/{id}/ingredients/{position}/amount",
            get(ingredients::amount),
        )
        .route(
            "/recipes/{id}/ingredients/{position}/preview",
            get(ingredients::preview),
        )
        .route("/batches/{id}/delete", post(batches::delete))
        .route("/foods", get(foods::index).post(foods::create))
        .route("/foods/new", get(foods::new))
        .route("/foods/list", get(foods::list))
        .route("/foods/{id}", get(foods::show).post(foods::update))
        .route("/foods/{id}/edit", get(foods::edit))
        .route("/foods/{id}/remove", post(foods::remove))
        .route("/foods/{id}/restore", post(foods::restore))
        .route("/foods/{id}/panel", get(foods::panel))
        .route("/foods/{id}/units", post(foods::add_unit))
        .route("/foods/{id}/units/{unit_id}", post(foods::update_unit))
        .route(
            "/foods/{id}/units/{unit_id}/delete",
            post(foods::delete_unit),
        )
        .route("/log", get(log::today_page))
        .route("/log/{date}", get(log::day))
        .route("/weight", get(weight::index).post(weight::log))
        .route("/weight/{id}", post(weight::update))
        .route("/weight/{id}/edit", get(weight::edit))
        .route("/weight/{id}/delete", post(weight::delete))
        .fallback(not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_user,
        ))
        .merge(open)
        .layer(
            CsrfLayer::new().with_rejection_response(|error: ProtectionError| {
                tracing::warn!(kind = ?error.kind(), "cross-origin request rejected");
                AppError::Forbidden.into_response()
            }),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            error::render_errors,
        ))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(DefaultMakeSpan::new().level(Level::INFO))
                .on_response(DefaultOnResponse::new().level(Level::INFO))
                // AppError already logs server errors with their full chain.
                .on_failure(DefaultOnFailure::new().level(Level::DEBUG)),
        )
        // Added after the layers, so it isn't traced: k3s probes it every few
        // seconds. The handler logs failed health checks itself.
        .route("/healthz", get(healthz))
        .with_state(state)
}

async fn not_found() -> AppError {
    AppError::NotFound
}

#[derive(Template)]
#[template(path = "home.html")]
struct Home {
    layout: Layout,
}

async fn home(layout: Layout) -> Result<Html<String>, AppError> {
    Ok(Html(Home { layout }.render()?))
}

#[derive(Template)]
#[template(path = "fragments/db_status.html")]
struct DbStatus {
    sqlite_version: String,
    applied_migrations: i64,
}

async fn db_status(State(state): State<AppState>) -> Result<Html<String>, AppError> {
    let status = DbStatus {
        sqlite_version: recipe_db::sqlite_version(&state.db).await?,
        applied_migrations: recipe_db::applied_migrations(&state.db).await?,
    };
    Ok(Html(status.render()?))
}

async fn healthz(State(state): State<AppState>) -> (StatusCode, &'static str) {
    match recipe_db::ping(&state.db).await {
        Ok(()) => (StatusCode::OK, "ok"),
        Err(err) => {
            tracing::warn!(error = %error::chain(&err), "health check failed");
            (StatusCode::SERVICE_UNAVAILABLE, "database unavailable")
        }
    }
}
