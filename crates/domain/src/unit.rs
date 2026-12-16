//! Units with a weight per food, such as "1 burk = 400 g" (ADR 0011).

use std::fmt;

use crate::recipe::Grams;

/// The mass units that every food has, with their weight in grams. They are
/// not stored, and no food unit can take their names.
pub const BUILT_IN_UNITS: [(&str, f64); 3] = [("g", 1.0), ("hg", 100.0), ("kg", 1000.0)];

/// The longest unit name, in characters.
const MAX_UNIT_NAME_CHARS: usize = 30;

/// A food unit's internal id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FoodUnitId(i64);

impl FoodUnitId {
    /// Wraps a stored id.
    #[must_use]
    pub const fn new(id: i64) -> Self {
        Self(id)
    }

    /// The stored id.
    #[must_use]
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// A food unit's name, such as "burk" or "stor burk": trimmed, inner
/// whitespace collapsed to single spaces, without trailing `.`, 1 to 30
/// characters, and not `g`, `hg` or `kg` in any case. Normalizing a valid
/// name again gives the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitName(String);

impl UnitName {
    /// Normalizes and validates the name. Trailing `.` and whitespace are
    /// removed until none is left, so "msk." gives "msk" and "st.." gives
    /// "st".
    ///
    /// # Errors
    ///
    /// Returns [`UnitNameError::Empty`] if nothing is left after
    /// normalizing, [`UnitNameError::TooLong`] if more than 30 characters
    /// are, and [`UnitNameError::BuiltIn`] for `g`, `hg` or `kg`.
    pub fn new(name: &str) -> Result<Self, UnitNameError> {
        let collapsed = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = collapsed.trim_end_matches(['.', ' ']);
        if name.is_empty() {
            return Err(UnitNameError::Empty);
        }
        if name.chars().count() > MAX_UNIT_NAME_CHARS {
            return Err(UnitNameError::TooLong);
        }
        if BUILT_IN_UNITS
            .iter()
            .any(|(unit, _)| unit.eq_ignore_ascii_case(name))
        {
            return Err(UnitNameError::BuiltIn);
        }
        Ok(Self(name.to_owned()))
    }

    /// The normalized name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether two names are the same without case, for non-ASCII letters
    /// too ("Ägg" and "ägg").
    #[must_use]
    pub fn same_as(&self, other: &str) -> bool {
        self.0.to_lowercase() == other.to_lowercase()
    }
}

/// Why a unit name is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitNameError {
    /// The name is empty after normalizing.
    Empty,
    /// The name is longer than 30 characters after normalizing.
    TooLong,
    /// The name is `g`, `hg` or `kg`, which every food has.
    BuiltIn,
}

impl fmt::Display for UnitNameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "invalid unit name: must not be empty",
            Self::TooLong => "invalid unit name: must be at most 30 characters",
            Self::BuiltIn => "invalid unit name: g, hg and kg are built in",
        })
    }
}

impl std::error::Error for UnitNameError {}

/// A unit of one food with its weight, such as "burk" = 400 g.
#[derive(Debug, Clone, PartialEq)]
pub struct FoodUnit {
    /// The internal id.
    pub id: FoodUnitId,
    /// The name.
    pub name: UnitName,
    /// The weight of one unit.
    pub grams: Grams,
}

/// A unit word resolved to a built-in unit or one of a food's units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KnownUnit<'a> {
    /// `g`, `hg` or `kg`.
    BuiltIn {
        /// The lowercase name.
        name: &'static str,
        /// The weight of one unit in grams.
        grams: f64,
    },
    /// One of the food's units.
    Food(&'a FoodUnit),
}

impl KnownUnit<'_> {
    /// The weight of one unit in grams.
    #[must_use]
    pub const fn grams(self) -> f64 {
        match self {
            Self::BuiltIn { grams, .. } => grams,
            Self::Food(unit) => unit.grams.get(),
        }
    }
}

/// Resolves a unit word, such as the one [`crate::quantity::parse_quantity`]
/// finds, against the built-in units and a food's `units`. The match ignores
/// case and one trailing `.`; plural forms don't match ("burkar" isn't
/// "burk").
#[must_use]
pub fn resolve_unit<'a>(word: &str, units: &'a [FoodUnit]) -> Option<KnownUnit<'a>> {
    // Only one `.`, so "burk.." doesn't match. `parse_quantity` has already
    // removed one, so the line "2 burk.." still finds "burk"; that's fine.
    let word = word.strip_suffix('.').unwrap_or(word);
    if let Some(&(name, grams)) = BUILT_IN_UNITS
        .iter()
        .find(|(unit, _)| unit.eq_ignore_ascii_case(word))
    {
        return Some(KnownUnit::BuiltIn { name, grams });
    }
    units
        .iter()
        .find(|unit| unit.name.same_as(word))
        .map(KnownUnit::Food)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> Result<String, UnitNameError> {
        UnitName::new(text).map(|name| name.as_str().to_owned())
    }

    #[test]
    fn food_unit_id_round_trips() {
        assert_eq!(FoodUnitId::new(7).get(), 7);
    }

    #[test]
    fn unit_name_keeps_a_plain_name() {
        assert_eq!(name("burk"), Ok("burk".to_owned()));
        assert_eq!(name("Ägg"), Ok("Ägg".to_owned()));
    }

    #[test]
    fn unit_name_trims_and_collapses_whitespace() {
        assert_eq!(name("  stor \t  burk\n"), Ok("stor burk".to_owned()));
    }

    #[test]
    fn unit_name_removes_trailing_dots_and_whitespace() {
        assert_eq!(name("msk."), Ok("msk".to_owned()));
        assert_eq!(name(" msk. "), Ok("msk".to_owned()));
        assert_eq!(name("msk ."), Ok("msk".to_owned()));
        assert_eq!(name("st.."), Ok("st".to_owned()));
        assert_eq!(name("a . ."), Ok("a".to_owned()));
        assert_eq!(name("st. . "), Ok("st".to_owned()));
        assert_eq!(name("ca. st"), Ok("ca. st".to_owned()));
    }

    #[test]
    fn unit_name_rejects_empty_names() {
        for text in ["", "   ", "\t\n", ".", " . ", "..", ". . ."] {
            assert_eq!(name(text), Err(UnitNameError::Empty), "{text:?}");
        }
    }

    #[test]
    fn unit_name_normalized_twice_is_the_same() {
        for text in [
            "st..",
            "a . .",
            " msk. ",
            "  stor \t  burk.\n",
            "ca. st",
            "1/2 dl.",
        ] {
            let once = UnitName::new(text).unwrap();
            assert_eq!(UnitName::new(once.as_str()), Ok(once.clone()), "{text:?}");
        }
    }

    #[test]
    fn unit_name_allows_30_characters() {
        let thirty = "å".repeat(30);
        assert_eq!(name(&thirty), Ok(thirty.clone()));
        // The trailing dot is removed before counting.
        assert_eq!(name(&format!("{thirty}.")), Ok(thirty));
    }

    #[test]
    fn unit_name_rejects_31_characters() {
        assert_eq!(name(&"å".repeat(31)), Err(UnitNameError::TooLong));
        assert_eq!(name(&"a".repeat(31)), Err(UnitNameError::TooLong));
    }

    #[test]
    fn unit_name_rejects_built_in_units_in_any_case() {
        for text in ["g", "G", "hg", "Hg", "HG", "kg", "KG", "kg.", " g. "] {
            assert_eq!(name(text), Err(UnitNameError::BuiltIn), "{text:?}");
        }
        assert_eq!(name("gram"), Ok("gram".to_owned()));
    }

    #[test]
    fn unit_name_compares_without_case() {
        let burk = UnitName::new("Burk").unwrap();
        assert!(burk.same_as("burk"));
        assert!(burk.same_as("BURK"));
        assert!(!burk.same_as("burkar"));
        assert!(UnitName::new("Ägg").unwrap().same_as("ägg"));
    }

    fn food_unit(id: i64, name: &str, grams: f64) -> FoodUnit {
        FoodUnit {
            id: FoodUnitId::new(id),
            name: UnitName::new(name).unwrap(),
            grams: Grams::new(grams).unwrap(),
        }
    }

    fn built_in(name: &'static str, grams: f64) -> KnownUnit<'static> {
        KnownUnit::BuiltIn { name, grams }
    }

    #[test]
    fn resolve_unit_finds_built_in_units() {
        assert_eq!(resolve_unit("g", &[]), Some(built_in("g", 1.0)));
        assert_eq!(resolve_unit("hg", &[]), Some(built_in("hg", 100.0)));
        assert_eq!(resolve_unit("kg", &[]), Some(built_in("kg", 1000.0)));
    }

    #[test]
    fn resolve_unit_finds_built_in_units_in_any_case_with_a_dot() {
        assert_eq!(resolve_unit("G", &[]), Some(built_in("g", 1.0)));
        assert_eq!(resolve_unit("Kg.", &[]), Some(built_in("kg", 1000.0)));
        assert_eq!(resolve_unit("HG", &[]), Some(built_in("hg", 100.0)));
    }

    #[test]
    fn resolve_unit_finds_food_units() {
        let units = [food_unit(1, "burk", 400.0), food_unit(2, "dl", 60.0)];
        assert_eq!(
            resolve_unit("burk", &units),
            Some(KnownUnit::Food(&units[0]))
        );
        assert_eq!(resolve_unit("dl", &units), Some(KnownUnit::Food(&units[1])));
    }

    #[test]
    fn resolve_unit_finds_food_units_in_any_case_with_a_dot() {
        let units = [food_unit(1, "dl", 60.0), food_unit(2, "Ägg", 55.0)];
        assert_eq!(resolve_unit("Dl", &units), Some(KnownUnit::Food(&units[0])));
        assert_eq!(
            resolve_unit("DL.", &units),
            Some(KnownUnit::Food(&units[0]))
        );
        assert_eq!(
            resolve_unit("ägg", &units),
            Some(KnownUnit::Food(&units[1]))
        );
    }

    #[test]
    fn resolve_unit_rejects_unknown_words() {
        let units = [food_unit(1, "burk", 400.0)];
        for word in ["burkar", "st", "", ".", "burk..", "gram"] {
            assert_eq!(resolve_unit(word, &units), None, "{word:?}");
        }
        assert_eq!(resolve_unit("burk", &[]), None);
    }

    #[test]
    fn known_unit_grams() {
        let units = [food_unit(1, "burk", 400.0)];
        let weight = |word| resolve_unit(word, &units).map(KnownUnit::grams);
        assert_eq!(weight("g"), Some(1.0));
        assert_eq!(weight("hg"), Some(100.0));
        assert_eq!(weight("kg"), Some(1000.0));
        assert_eq!(weight("burk"), Some(400.0));
    }

    #[test]
    fn unit_name_error_messages() {
        assert_eq!(
            UnitNameError::BuiltIn.to_string(),
            "invalid unit name: g, hg and kg are built in"
        );
    }
}
