//! Domain types and calculations for the recipe app. Pure logic, no IO.

/// Placeholder so the crate has something to test until the first feature
/// adds real domain types.
#[must_use]
pub const fn placeholder() -> &'static str {
    "recipe-domain"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_returns_crate_name() {
        assert_eq!(placeholder(), "recipe-domain");
    }
}
