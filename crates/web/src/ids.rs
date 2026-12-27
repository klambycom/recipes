//! Parsing ids and positions in URL paths.

use std::str::FromStr;

use crate::error::AppError;

/// Parses an id or position in a URL. A malformed or out-of-range value is a
/// 404, not axum's default 400: nothing lives at that address. So is a
/// non-canonical form such as `+5` or `007`, so each recipe, food or
/// ingredient position has one URL.
pub(crate) fn parse_url_id<T: FromStr + ToString>(id: &str) -> Result<T, AppError> {
    match id.parse::<T>() {
        Ok(parsed) if parsed.to_string() == id => Ok(parsed),
        _ => Err(AppError::NotFound),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i64_ids_accept_canonical_numbers() {
        assert!(matches!(parse_url_id::<i64>("0"), Ok(0)));
        assert!(matches!(parse_url_id::<i64>("5"), Ok(5)));
        assert!(matches!(parse_url_id::<i64>("-5"), Ok(-5)));
    }

    #[test]
    fn i64_ids_refuse_malformed_out_of_range_and_non_canonical_text() {
        for id in ["+5", "007", "", "abc", "1.5", "99999999999999999999"] {
            assert!(
                matches!(parse_url_id::<i64>(id), Err(AppError::NotFound)),
                "{id:?}"
            );
        }
    }

    #[test]
    fn u32_positions_accept_canonical_numbers() {
        assert!(matches!(parse_url_id::<u32>("0"), Ok(0)));
        assert!(matches!(parse_url_id::<u32>("3"), Ok(3)));
    }

    #[test]
    fn u32_positions_refuse_negative_out_of_range_and_non_canonical_text() {
        for position in ["-1", "01", "+0", "4294967296"] {
            assert!(
                matches!(parse_url_id::<u32>(position), Err(AppError::NotFound)),
                "{position:?}"
            );
        }
    }
}
