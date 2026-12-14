//! Foods and their nutrient values.

use std::fmt;
use std::str::FromStr;

/// Where a food comes from. Stored as text, see [`FoodSource::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FoodSource {
    /// Livsmedelsverket's food composition database (Livsmedelsdatabasen).
    Livsmedelsverket,
}

impl FoodSource {
    /// The text stored in the database for this source.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Livsmedelsverket => "livsmedelsverket",
        }
    }
}

impl fmt::Display for FoodSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for FoodSource {
    type Err = UnknownFoodSource;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "livsmedelsverket" => Ok(Self::Livsmedelsverket),
            _ => Err(UnknownFoodSource(s.to_owned())),
        }
    }
}

/// A text that isn't the stored name of any [`FoodSource`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownFoodSource(pub String);

impl fmt::Display for UnknownFoodSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown food source {:?}", self.0)
    }
}

impl std::error::Error for UnknownFoodSource {}

/// Energy and macronutrients per 100 g. Every value is finite and not
/// negative.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nutrients {
    kcal: f64,
    protein_g: f64,
    carbs_g: f64,
    fat_g: f64,
}

impl Nutrients {
    /// Validates the values, all per 100 g.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidNutrients`] for the first value that is negative,
    /// NaN or infinite.
    pub fn new(
        kcal: f64,
        protein_g: f64,
        carbs_g: f64,
        fat_g: f64,
    ) -> Result<Self, InvalidNutrients> {
        for (field, value) in [
            (Nutrient::Kcal, kcal),
            (Nutrient::Protein, protein_g),
            (Nutrient::Carbs, carbs_g),
            (Nutrient::Fat, fat_g),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(InvalidNutrients { field, value });
            }
        }
        Ok(Self {
            kcal,
            protein_g,
            carbs_g,
            fat_g,
        })
    }

    /// Energy in kcal per 100 g.
    #[must_use]
    pub const fn kcal(&self) -> f64 {
        self.kcal
    }

    /// Protein in grams per 100 g.
    #[must_use]
    pub const fn protein_g(&self) -> f64 {
        self.protein_g
    }

    /// Available carbohydrates in grams per 100 g.
    #[must_use]
    pub const fn carbs_g(&self) -> f64 {
        self.carbs_g
    }

    /// Total fat in grams per 100 g.
    #[must_use]
    pub const fn fat_g(&self) -> f64 {
        self.fat_g
    }
}

/// One of the values in [`Nutrients`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nutrient {
    /// Energy in kcal.
    Kcal,
    /// Protein in grams.
    Protein,
    /// Available carbohydrates in grams.
    Carbs,
    /// Total fat in grams.
    Fat,
}

impl Nutrient {
    /// The field name, as in [`Nutrients::new`].
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Kcal => "kcal",
            Self::Protein => "protein_g",
            Self::Carbs => "carbs_g",
            Self::Fat => "fat_g",
        }
    }
}

/// A nutrient value that is negative, NaN or infinite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InvalidNutrients {
    /// The field of the first invalid value.
    pub field: Nutrient,
    /// The invalid value itself.
    pub value: f64,
}

impl fmt::Display for InvalidNutrients {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid {}: {} (must be finite and not negative)",
            self.field.as_str(),
            self.value
        )
    }
}

impl std::error::Error for InvalidNutrients {}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(field: Nutrient, value: f64) -> Result<Nutrients, InvalidNutrients> {
        let mut values = [1.0, 2.0, 3.0, 4.0];
        let index = match field {
            Nutrient::Kcal => 0,
            Nutrient::Protein => 1,
            Nutrient::Carbs => 2,
            Nutrient::Fat => 3,
        };
        values[index] = value;
        Nutrients::new(values[0], values[1], values[2], values[3])
    }

    const FIELDS: [Nutrient; 4] = [
        Nutrient::Kcal,
        Nutrient::Protein,
        Nutrient::Carbs,
        Nutrient::Fat,
    ];

    #[test]
    fn nutrients_accept_positive_values() {
        let n = Nutrients::new(52.0, 0.3, 11.4, 0.2).unwrap();
        assert_eq!(n.kcal(), 52.0);
        assert_eq!(n.protein_g(), 0.3);
        assert_eq!(n.carbs_g(), 11.4);
        assert_eq!(n.fat_g(), 0.2);
    }

    #[test]
    fn nutrients_accept_zero() {
        let n = Nutrients::new(0.0, 0.0, 0.0, 0.0).unwrap();
        assert_eq!(n.kcal(), 0.0);
        for field in FIELDS {
            assert!(with(field, 0.0).is_ok(), "{field:?}");
        }
    }

    #[test]
    fn nutrients_accept_negative_zero() {
        for field in FIELDS {
            assert!(with(field, -0.0).is_ok(), "{field:?}");
        }
    }

    #[test]
    fn nutrients_reject_negative_values() {
        for field in FIELDS {
            assert_eq!(
                with(field, -0.1),
                Err(InvalidNutrients { field, value: -0.1 })
            );
        }
    }

    #[test]
    fn nutrients_reject_nan() {
        for field in FIELDS {
            let err = with(field, f64::NAN).unwrap_err();
            assert_eq!(err.field, field);
            assert!(err.value.is_nan());
        }
    }

    #[test]
    fn nutrients_reject_infinite_values() {
        for field in FIELDS {
            for value in [f64::INFINITY, f64::NEG_INFINITY] {
                assert_eq!(with(field, value), Err(InvalidNutrients { field, value }));
            }
        }
    }

    #[test]
    fn invalid_nutrients_names_the_field() {
        let err = with(Nutrient::Carbs, -1.5).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid carbs_g: -1.5 (must be finite and not negative)"
        );
    }

    #[test]
    fn food_source_round_trips_through_text() {
        let source = FoodSource::Livsmedelsverket;
        assert_eq!(source.as_str(), "livsmedelsverket");
        assert_eq!(source.as_str().parse::<FoodSource>(), Ok(source));
        assert_eq!(source.to_string(), "livsmedelsverket");
    }

    #[test]
    fn food_source_rejects_unknown_text() {
        for text in ["", "Livsmedelsverket", "open_food_facts"] {
            assert_eq!(
                text.parse::<FoodSource>(),
                Err(UnknownFoodSource(text.to_owned()))
            );
        }
    }
}
