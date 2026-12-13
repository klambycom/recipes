//! The recipe app's web server: config, routes, templates and static files.
//!
//! The `recipe-app` binary (`main.rs`) wires these together. They live in a
//! library so the router tests can build the same router.

mod assets;
pub mod config;
pub mod error;
pub mod routes;

pub use routes::{AppState, router};

/// The app version, shown in the page footer and logged at startup.
///
/// Set at compile time through `APP_VERSION`: `0.2.0` for release images,
/// `sha-<short-sha>` for dev images. Unset or empty gives `dev`.
pub const VERSION: &str = match option_env!("APP_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => "dev",
};
