//! The amount and unit word at the start of an ingredient line, such as
//! "2 burk" in "2 burk krossade tomater".

/// An amount read from the start of an ingredient line, with the word after
/// it as a candidate unit. Whether the word is a known unit is up to the
/// caller (see [`crate::unit::resolve_unit`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Quantity {
    /// The amount: finite and greater than 0.
    pub amount: f64,
    /// The word after the amount, without one trailing `.`; `None` if the
    /// line ends after the amount.
    pub unit: Option<String>,
}

/// Reads the amount at the start of `line` and the word after it.
///
/// The amount can be a whole or decimal number (`2`, `1,5`, `1.5`), a
/// fraction (`½`, `¼`, `¾`, `1/2`), a whole number with a fraction (`1 ½`,
/// `1½`, `1 1/2`), or a range (`2-3`, `2–3`, `2 - 3`), which gives its first
/// number. A leading `ca` or `ca.` is skipped. A number glued to a word is
/// split: `500g` gives 500 and "g".
///
/// Returns `None` if the line doesn't start with an amount, or if the amount
/// isn't finite and greater than 0 (`0 g`, `-1 dl`, `1/0 dl`).
#[must_use]
pub fn parse_quantity(line: &str) -> Option<Quantity> {
    let (amount, rest) = amount(skip_about(line.trim_start()))?;
    if !(amount.is_finite() && amount > 0.0) {
        return None;
    }
    let unit = skip_range(rest)
        .split_whitespace()
        .next()
        .map(|word| word.strip_suffix('.').unwrap_or(word))
        .filter(|word| !word.is_empty())
        .map(str::to_owned);
    Some(Quantity { amount, unit })
}

/// Skips a leading "ca" or "ca." word, in any case.
fn skip_about(text: &str) -> &str {
    match text.split_once(char::is_whitespace) {
        Some((word, rest))
            if word.eq_ignore_ascii_case("ca") || word.eq_ignore_ascii_case("ca.") =>
        {
            rest.trim_start()
        }
        _ => text,
    }
}

/// Skips the rest of a range, such as " - 3" in "2 - 3 msk", if the dash is
/// followed by an amount.
fn skip_range(text: &str) -> &str {
    text.trim_start()
        .strip_prefix(['-', '–'])
        .and_then(|after| amount(after.trim_start()))
        .map_or(text, |(_, rest)| rest)
}

/// Reads an amount at the very start of `text` and returns it with the text
/// after it. A zero denominator gives an infinite or NaN amount, which
/// [`parse_quantity`] rejects.
fn amount(text: &str) -> Option<(f64, &str)> {
    if let Some(found) = vulgar_fraction(text) {
        return Some(found);
    }
    let (whole, rest) = digits(text)?;
    if let Some(after) = rest.strip_prefix([',', '.'])
        && let Some((decimals, rest)) = digits(after)
    {
        return Some((format!("{whole}.{decimals}").parse().ok()?, rest));
    }
    let whole = whole.parse::<f64>().ok()?;
    if let Some(found) = fraction_tail(whole, rest) {
        return Some(found);
    }
    if let Some((fraction, rest)) = vulgar_fraction(rest) {
        return Some((whole + fraction, rest));
    }
    let spaced = rest.trim_start();
    if spaced.len() < rest.len() {
        if let Some((fraction, rest)) = vulgar_fraction(spaced) {
            return Some((whole + fraction, rest));
        }
        if let Some((numerator, after)) = digits(spaced)
            && let Some((fraction, rest)) = fraction_tail(numerator.parse().ok()?, after)
        {
            return Some((whole + fraction, rest));
        }
    }
    // A lone `.` after the number, as in "1. msk", isn't part of the unit.
    let rest = rest
        .strip_prefix('.')
        .filter(|after| after.starts_with(char::is_whitespace))
        .unwrap_or(rest);
    Some((whole, rest))
}

/// Reads "/b" after a numerator and returns the fraction.
fn fraction_tail(numerator: f64, text: &str) -> Option<(f64, &str)> {
    let (denominator, rest) = digits(text.strip_prefix('/')?)?;
    Some((numerator / denominator.parse::<f64>().ok()?, rest))
}

/// Reads `½`, `¼` or `¾`.
fn vulgar_fraction(text: &str) -> Option<(f64, &str)> {
    let mut chars = text.chars();
    let value = match chars.next()? {
        '½' => 0.5,
        '¼' => 0.25,
        '¾' => 0.75,
        _ => return None,
    };
    Some((value, chars.as_str()))
}

/// Splits off the ASCII digits at the start of `text`, if there are any.
fn digits(text: &str) -> Option<(&str, &str)> {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    (end > 0).then(|| text.split_at(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quantity(amount: f64, unit: Option<&str>) -> Quantity {
        Quantity {
            amount,
            unit: unit.map(str::to_owned),
        }
    }

    #[test]
    fn reads_whole_and_decimal_numbers() {
        assert_eq!(
            parse_quantity("2 burk krossade tomater"),
            Some(quantity(2.0, Some("burk")))
        );
        assert_eq!(
            parse_quantity("1,5 kg potatis"),
            Some(quantity(1.5, Some("kg")))
        );
        assert_eq!(
            parse_quantity("1.5 kg potatis"),
            Some(quantity(1.5, Some("kg")))
        );
        assert_eq!(
            parse_quantity("  12 st ägg"),
            Some(quantity(12.0, Some("st")))
        );
    }

    #[test]
    fn reads_fractions() {
        assert_eq!(
            parse_quantity("½ tsk salt"),
            Some(quantity(0.5, Some("tsk")))
        );
        assert_eq!(
            parse_quantity("¼ tsk peppar"),
            Some(quantity(0.25, Some("tsk")))
        );
        assert_eq!(
            parse_quantity("¾ dl mjölk"),
            Some(quantity(0.75, Some("dl")))
        );
        assert_eq!(parse_quantity("1/2 dl"), Some(quantity(0.5, Some("dl"))));
    }

    #[test]
    fn reads_whole_numbers_with_fractions() {
        assert_eq!(parse_quantity("1 ½ dl"), Some(quantity(1.5, Some("dl"))));
        assert_eq!(parse_quantity("1½ dl"), Some(quantity(1.5, Some("dl"))));
        assert_eq!(parse_quantity("1 1/2 dl"), Some(quantity(1.5, Some("dl"))));
    }

    #[test]
    fn reads_the_first_number_of_a_range() {
        for line in ["2-3 msk", "2–3 msk", "2 - 3 msk", "2 – 3 msk"] {
            assert_eq!(
                parse_quantity(line),
                Some(quantity(2.0, Some("msk"))),
                "{line:?}"
            );
        }
        assert_eq!(parse_quantity("1-1 ½ dl"), Some(quantity(1.0, Some("dl"))));
    }

    #[test]
    fn a_dash_without_an_amount_after_it_is_not_a_range() {
        assert_eq!(parse_quantity("2 - burk"), Some(quantity(2.0, Some("-"))));
        assert_eq!(parse_quantity("2-pack"), Some(quantity(2.0, Some("-pack"))));
    }

    #[test]
    fn skips_a_lone_dot_after_a_whole_number() {
        assert_eq!(parse_quantity("1. msk"), Some(quantity(1.0, Some("msk"))));
        assert_eq!(parse_quantity("2. st."), Some(quantity(2.0, Some("st"))));
        assert_eq!(parse_quantity("1.5 msk"), Some(quantity(1.5, Some("msk"))));
        assert_eq!(parse_quantity("1.msk"), Some(quantity(1.0, Some(".msk"))));
    }

    #[test]
    fn skips_about() {
        assert_eq!(parse_quantity("ca 1 kg"), Some(quantity(1.0, Some("kg"))));
        assert_eq!(parse_quantity("Ca. 1 kg"), Some(quantity(1.0, Some("kg"))));
        assert_eq!(parse_quantity("CA 2 dl"), Some(quantity(2.0, Some("dl"))));
    }

    #[test]
    fn removes_one_trailing_dot_from_the_unit() {
        assert_eq!(parse_quantity("2 st."), Some(quantity(2.0, Some("st"))));
        assert_eq!(
            parse_quantity("1 msk. olja"),
            Some(quantity(1.0, Some("msk")))
        );
    }

    #[test]
    fn splits_a_number_glued_to_a_word() {
        assert_eq!(
            parse_quantity("500g köttfärs"),
            Some(quantity(500.0, Some("g")))
        );
        assert_eq!(
            parse_quantity("2dl grädde"),
            Some(quantity(2.0, Some("dl")))
        );
        assert_eq!(parse_quantity("1½dl"), Some(quantity(1.5, Some("dl"))));
        assert_eq!(parse_quantity("1,5kg"), Some(quantity(1.5, Some("kg"))));
    }

    #[test]
    fn an_amount_without_a_unit() {
        assert_eq!(parse_quantity("4"), Some(quantity(4.0, None)));
        assert_eq!(parse_quantity("4  "), Some(quantity(4.0, None)));
        assert_eq!(parse_quantity("2-3"), Some(quantity(2.0, None)));
    }

    #[test]
    fn keeps_the_case_of_the_unit() {
        assert_eq!(parse_quantity("2 Dl"), Some(quantity(2.0, Some("Dl"))));
    }

    #[test]
    fn no_amount_gives_none() {
        for line in ["salt", "", "   ", "ca", "ca. salt", "/2 dl", ",5 dl"] {
            assert_eq!(parse_quantity(line), None, "{line:?}");
        }
    }

    #[test]
    fn invalid_amounts_give_none() {
        for line in [
            "1/0 dl", "0/0 dl", "1 1/0 dl", "-1 dl", "0 g", "0,0 g", "0/2 dl",
        ] {
            assert_eq!(parse_quantity(line), None, "{line:?}");
        }
        let huge = format!("1{} g", "0".repeat(400));
        assert_eq!(parse_quantity(&huge), None);
    }
}
