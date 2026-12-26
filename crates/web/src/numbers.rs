//! Parsing numbers typed in forms and formatting numbers for display. Pure
//! logic, no IO.

use recipe_domain::recipe::Grams;

/// Parses a decimal number typed in a form. Accepts `,` or `.` as the
/// decimal point and surrounding spaces. `inf` and `NaN` parse too, so the
/// domain types that take the value must reject them.
pub(crate) fn parse_decimal(text: &str) -> Option<f64> {
    text.trim().replacen(',', ".", 1).parse().ok()
}

/// Parses a weight in grams, or the amount in the matching editor. Accepts
/// `,` or `.` as the decimal point and surrounding spaces. Gives `None`
/// unless the value is finite and greater than 0.
#[must_use]
pub(crate) fn parse_grams(text: &str) -> Option<Grams> {
    parse_decimal(text).and_then(|grams| Grams::new(grams).ok())
}

/// A weight with up to one decimal and no trailing `.0`: "500", "12.5".
#[must_use]
pub(crate) fn format_weight(grams: Grams) -> String {
    let text = format!("{:.1}", grams.get());
    match text.strip_suffix(".0") {
        Some(whole) => whole.to_owned(),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grams(value: f64) -> Grams {
        Grams::new(value).unwrap()
    }

    #[test]
    fn parse_decimal_parses_inf_and_nan() {
        assert_eq!(parse_decimal("inf"), Some(f64::INFINITY));
        assert!(parse_decimal("NaN").is_some_and(f64::is_nan));
    }

    #[test]
    fn parse_grams_accepts_numbers() {
        assert_eq!(parse_grams("500"), Some(grams(500.0)));
        assert_eq!(parse_grams("1,5"), Some(grams(1.5)));
        assert_eq!(parse_grams(" 12.5 "), Some(grams(12.5)));
        assert_eq!(parse_grams("0.04"), Some(grams(0.04)));
    }

    #[test]
    fn parse_grams_rejects_invalid_values() {
        for text in [
            "0", "0,0", "-1", "abc", "NaN", "inf", "-inf", "", "   ", "1,5,3",
        ] {
            assert_eq!(parse_grams(text), None, "{text:?}");
        }
    }

    #[test]
    fn format_weight_shows_up_to_one_decimal() {
        assert_eq!(format_weight(grams(500.0)), "500");
        assert_eq!(format_weight(grams(12.5)), "12.5");
        assert_eq!(format_weight(grams(12.04)), "12");
        assert_eq!(format_weight(grams(12.96)), "13");
        assert_eq!(format_weight(grams(0.34)), "0.3");
    }
}
