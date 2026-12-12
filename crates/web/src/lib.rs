//! The recipe app's web server: config, routes, templates and static files.
//!
//! The `recipe-app` binary (`main.rs`) wires these together. They live in a
//! library so the router tests can build the same router.

mod assets;
pub mod config;
pub mod error;
pub mod routes;

pub use routes::{AppState, router};

/// The app version from `[workspace.package]`, shown in the page footer and
/// logged at startup.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
