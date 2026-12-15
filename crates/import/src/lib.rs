//! Imports a recipe from a web page: reads the schema.org `Recipe` in the
//! page's JSON-LD. Parsing is pure and works on the page's HTML.

mod parse;

pub use parse::{ImportedRecipe, ImportedStep, ParseError, parse_recipe};
