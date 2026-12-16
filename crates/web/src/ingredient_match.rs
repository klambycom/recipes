//! Matching ingredient lines to foods: the guessed search query, the grams
//! field and how a matched weight is shown. Pure logic, no IO.

use recipe_domain::recipe::Grams;

const UNITS: [&str; 15] = [
    "g", "kg", "hg", "dl", "cl", "ml", "l", "msk", "tsk", "krm", "st", "burk", "paket", "förp",
    "nypa",
];

const FRACTIONS: [char; 3] = ['½', '¼', '¾'];

/// Guesses a food search query from an ingredient line: "500 g köttfärs"
/// gives "köttfärs".
///
/// Trims characters that are not letters or digits from both ends of each
/// word ("lök," gives "lök"). Then drops empty words, words with a digit or
/// a fraction (`½ ¼ ¾`), units (with or without a trailing `.`, in any case)
/// and "ca". Gives an empty string when nothing is left.
#[must_use]
pub fn search_guess(text: &str) -> String {
    text.split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty() && !is_amount(word) && !is_unit(word))
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_amount(word: &str) -> bool {
    word.chars()
        .any(|c| c.is_ascii_digit() || FRACTIONS.contains(&c))
}

fn is_unit(word: &str) -> bool {
    let word = word.strip_suffix('.').unwrap_or(word).to_lowercase();
    word == "ca" || UNITS.contains(&word.as_str())
}

/// Parses a weight in grams, or the amount in the matching editor. Accepts
/// `,` or `.` as the decimal point and surrounding spaces. Gives `None`
/// unless the value is finite and greater than 0.
#[must_use]
pub fn parse_grams(text: &str) -> Option<Grams> {
    let grams = text.trim().replacen(',', ".", 1).parse::<f64>().ok()?;
    Grams::new(grams).ok()
}

/// A weight with up to one decimal and no trailing `.0`: "500", "12.5".
#[must_use]
pub fn format_weight(grams: Grams) -> String {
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
    fn search_guess_drops_amounts_and_units() {
        assert_eq!(search_guess("500 g köttfärs"), "köttfärs");
        assert_eq!(search_guess("2 dl grädde"), "grädde");
        assert_eq!(search_guess("1 burk krossade tomater"), "krossade tomater");
        assert_eq!(search_guess("3 st ägg"), "ägg");
        assert_eq!(search_guess("1 förp bacon"), "bacon");
        assert_eq!(search_guess("1 nypa salt"), "salt");
    }

    #[test]
    fn search_guess_drops_every_unit() {
        let units = "g kg hg dl cl ml l msk tsk krm st burk paket förp nypa";
        for unit in units.split(' ') {
            assert_eq!(search_guess(&format!("1 {unit} salt")), "salt", "{unit}");
        }
    }

    #[test]
    fn search_guess_drops_words_with_digits() {
        assert_eq!(search_guess("500g köttfärs"), "köttfärs");
        assert_eq!(search_guess("1-2 vitlöksklyftor"), "vitlöksklyftor");
    }

    #[test]
    fn search_guess_drops_fractions() {
        assert_eq!(search_guess("½ tsk salt"), "salt");
        assert_eq!(search_guess("1¾ dl mjölk"), "mjölk");
        assert_eq!(search_guess("¼ krm peppar"), "peppar");
    }

    #[test]
    fn search_guess_drops_ca() {
        assert_eq!(search_guess("ca 1 kg potatis"), "potatis");
        assert_eq!(search_guess("Ca. 1 kg potatis"), "potatis");
    }

    #[test]
    fn search_guess_drops_units_with_a_trailing_dot() {
        assert_eq!(search_guess("2 msk. olivolja"), "olivolja");
        assert_eq!(search_guess("1 förp. bacon"), "bacon");
    }

    #[test]
    fn search_guess_compares_units_in_any_case() {
        assert_eq!(search_guess("2 Dl grädde"), "grädde");
        assert_eq!(search_guess("1 MSK smör"), "smör");
        assert_eq!(search_guess("1 FÖRP bacon"), "bacon");
    }

    #[test]
    fn search_guess_keeps_words_that_only_start_like_units() {
        assert_eq!(search_guess("1 dl gräddfil"), "gräddfil");
        assert_eq!(search_guess("salt"), "salt");
    }

    #[test]
    fn search_guess_joins_with_single_spaces() {
        assert_eq!(search_guess("  2 dl   vispad\tgrädde \n"), "vispad grädde");
    }

    #[test]
    fn search_guess_trims_punctuation_around_words() {
        assert_eq!(search_guess("1 gul lök, hackad"), "gul lök hackad");
        assert_eq!(search_guess("potatis (ca 2 st)"), "potatis");
        assert_eq!(
            search_guess("\"smör\" - till stekning."),
            "smör till stekning"
        );
        assert_eq!(search_guess("1 st. ägg"), "ägg");
    }

    #[test]
    fn search_guess_keeps_punctuation_inside_words() {
        assert_eq!(search_guess("2 dl crème fraiche"), "crème fraiche");
        assert_eq!(search_guess("1 st salt-och-peppar"), "salt-och-peppar");
    }

    #[test]
    fn search_guess_is_empty_when_nothing_is_left() {
        assert_eq!(search_guess("2 st"), "");
        assert_eq!(search_guess("(2 st) -"), "");
        assert_eq!(search_guess(""), "");
        assert_eq!(search_guess("   "), "");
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
