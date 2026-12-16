//! Units with a weight per food, such as "1 burk = 400 g" (ADR 0011).

use std::fmt;

use crate::recipe::Grams;

/// The mass units that every food has. They are not stored, and no food
/// unit can take their names.
const BUILT_IN_UNITS: [&str; 3] = ["g", "hg", "kg"];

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
            .any(|unit| unit.eq_ignore_ascii_case(name))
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

    #[test]
    fn unit_name_error_messages() {
        assert_eq!(
            UnitNameError::BuiltIn.to_string(),
            "invalid unit name: g, hg and kg are built in"
        );
    }
}
