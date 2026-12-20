//! Imports a recipe from a web page: fetches the page and reads the
//! schema.org `Recipe` in its JSON-LD. Parsing is pure and works on the
//! page's HTML; fetching is separate.

mod address;
mod fetch;
mod parse;

pub use address::is_public;
pub use fetch::{FetchError, Limits, fetch};
pub use parse::{ImportedRecipe, ImportedStep, ParseError, parse_recipe};
