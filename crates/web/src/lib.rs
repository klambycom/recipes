//! The recipe app's web server: config, routes, templates and static files.
//!
//! The `recipe-app` binary (`main.rs`) wires these together. They live in a
//! library so the router tests can build the same router.

mod amounts;
mod assets;
pub mod auth;
mod batches;
pub mod config;
mod dates;
pub mod error;
mod foods;
mod ids;
mod images;
pub mod ingredient_match;
mod ingredients;
mod log;
mod markdown;
mod numbers;
pub mod recipe_form;
mod recipes;
pub mod routes;
mod weight;

pub use routes::{AppState, router};

/// The app version, shown in the page footer and logged at startup.
///
/// Set at compile time through `APP_VERSION`: `0.2.0` for release images,
/// `sha-<short-sha>` for dev images. Unset or empty gives `dev`.
pub const VERSION: &str = resolve_version(option_env!("APP_VERSION"));

const fn resolve_version(app_version: Option<&'static str>) -> &'static str {
    match app_version {
        Some(v) if !v.is_empty() => v,
        _ => "dev",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_version_uses_value_or_dev() {
        assert_eq!(resolve_version(None), "dev");
        assert_eq!(resolve_version(Some("")), "dev");
        assert_eq!(resolve_version(Some("1.2.3")), "1.2.3");
    }
}
