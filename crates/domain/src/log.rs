//! The daily log: what a user ate, per day and meal slot. An entry is a food
//! by amount, or a [`QuickEstimate`], and keeps a copy of its values.

use std::fmt;
use std::ops::RangeInclusive;

use crate::food::Nutrients;
use crate::measurement::ValueError;
use crate::recipe::{Grams, NutrientTotals};

/// The most characters a [`QuickEstimate`]'s label can have, after
/// trimming.
pub const LABEL_MAX_CHARS: usize = 100;

/// The energy a [`QuickEstimate`] can have, in kcal, after rounding.
pub const KCAL: RangeInclusive<f64> = 0.0..=5000.0;

/// The protein a [`QuickEstimate`] can have, in grams, after rounding.
pub const PROTEIN_G: RangeInclusive<f64> = 0.0..=500.0;

/// A log entry's internal id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LogEntryId(i64);

impl LogEntryId {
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

/// The meal slot of a log entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    Breakfast,
    Lunch,
    Dinner,
    Snack,
}

impl Slot {
    /// Every slot, in the order of a day.
    pub const ALL: [Self; 4] = [Self::Breakfast, Self::Lunch, Self::Dinner, Self::Snack];

    /// The slot with the stored value, or `None` for anything else.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|slot| slot.as_str() == value)
    }

    /// The stored value, for example `breakfast`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Breakfast => "breakfast",
            Self::Lunch => "lunch",
            Self::Dinner => "dinner",
            Self::Snack => "snack",
        }
    }

    /// The label shown to the user, for example "Snacks".
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Breakfast => "Breakfast",
            Self::Lunch => "Lunch",
            Self::Dinner => "Dinner",
            Self::Snack => "Snacks",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Breakfast => 0,
            Self::Lunch => 1,
            Self::Dinner => 2,
            Self::Snack => 3,
        }
    }
}

/// A one-off entry with a label, energy and protein, validated by
/// [`QuickEstimate::new`].
#[derive(Debug, Clone, PartialEq)]
pub struct QuickEstimate {
    label: String,
    kcal: f64,
    protein_g: f64,
}

impl QuickEstimate {
    /// Trims the label and checks its length against [`LABEL_MAX_CHARS`],
    /// and rounds kcal and protein to one decimal and checks them against
    /// [`KCAL`] and [`PROTEIN_G`].
    ///
    /// # Errors
    ///
    /// Returns [`QuickEstimateErrors`] with every invalid value.
    pub fn new(label: &str, kcal: f64, protein_g: f64) -> Result<Self, QuickEstimateErrors> {
        let label = label.trim();
        let label_error = match label.chars().count() {
            0 => Some(LabelError::Empty),
            n if n > LABEL_MAX_CHARS => Some(LabelError::TooLong),
            _ => None,
        };
        let kcal = ValueError::check(kcal, &KCAL);
        let protein = ValueError::check(protein_g, &PROTEIN_G);
        let errors = QuickEstimateErrors {
            label: label_error,
            kcal: kcal.err(),
            protein: protein.err(),
        };
        match (kcal, protein) {
            (Ok(kcal), Ok(protein_g)) if errors.is_empty() => Ok(Self {
                label: label.to_owned(),
                // Adding 0 turns -0.0, from rounding a tiny negative value,
                // into 0.0.
                kcal: kcal + 0.0,
                protein_g: protein_g + 0.0,
            }),
            _ => Err(errors),
        }
    }

    /// The label, trimmed, for example "Café sandwich".
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The energy in kcal, rounded to one decimal.
    #[must_use]
    pub const fn kcal(&self) -> f64 {
        self.kcal
    }

    /// The protein in grams, rounded to one decimal.
    #[must_use]
    pub const fn protein_g(&self) -> f64 {
        self.protein_g
    }
}

/// Every problem of a [`QuickEstimate`]. `None` for what is valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QuickEstimateErrors {
    /// Why the label is invalid.
    pub label: Option<LabelError>,
    /// Why the energy is invalid.
    pub kcal: Option<ValueError>,
    /// Why the protein is invalid.
    pub protein: Option<ValueError>,
}

impl QuickEstimateErrors {
    /// Whether there is no problem.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl fmt::Display for QuickEstimateErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut problems = Vec::new();
        if let Some(error) = self.label {
            problems.push(format!("label {error}"));
        }
        if let Some(error) = self.kcal {
            problems.push(format!("kcal {error}"));
        }
        if let Some(error) = self.protein {
            problems.push(format!("protein {error}"));
        }
        write!(f, "invalid quick estimate: {}", problems.join(", "))
    }
}

impl std::error::Error for QuickEstimateErrors {}

/// Why the label of a [`QuickEstimate`] is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelError {
    /// Empty after trimming.
    Empty,
    /// More than [`LABEL_MAX_CHARS`] characters after trimming.
    TooLong,
}

impl fmt::Display for LabelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "is empty",
            Self::TooLong => "is too long",
        })
    }
}

/// The values of `grams` of a food: `grams / 100 ×` each value per 100 g.
#[must_use]
pub fn food_values(nutrients: &Nutrients, grams: Grams) -> NutrientTotals {
    let factor = grams.get() / 100.0;
    NutrientTotals {
        kcal: factor * nutrients.kcal(),
        protein_g: factor * nutrients.protein_g(),
        carbs_g: factor * nutrients.carbs_g(),
        fat_g: factor * nutrients.fat_g(),
    }
}

/// Each of the values multiplied by `factor`, for example new grams ÷ old
/// grams when a food entry's amount changes.
#[must_use]
pub fn scale_values(values: &NutrientTotals, factor: f64) -> NutrientTotals {
    NutrientTotals {
        kcal: values.kcal * factor,
        protein_g: values.protein_g * factor,
        carbs_g: values.carbs_g * factor,
        fat_g: values.fat_g * factor,
    }
}

/// Energy and protein, summed over some log entries.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Totals {
    /// Energy in kcal.
    pub kcal: f64,
    /// Protein in grams.
    pub protein_g: f64,
}

/// A day's [`Totals`], for each slot and for the whole day.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DayTotals {
    /// The sum over every slot.
    pub day: Totals,
    slots: [Totals; 4],
}

impl DayTotals {
    /// The sum over the slot's entries, 0 for an empty slot.
    #[must_use]
    pub const fn slot(&self, slot: Slot) -> Totals {
        self.slots[slot.index()]
    }
}

/// The totals of a day's entries, each given as its slot, kcal and protein
/// in grams.
#[must_use]
pub fn day_totals(entries: impl IntoIterator<Item = (Slot, f64, f64)>) -> DayTotals {
    let mut totals = DayTotals::default();
    for (slot, kcal, protein_g) in entries {
        let slot = &mut totals.slots[slot.index()];
        slot.kcal += kcal;
        slot.protein_g += protein_g;
        totals.day.kcal += kcal;
        totals.day.protein_g += protein_g;
    }
    totals
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kcal(value: f64) -> Result<f64, Option<ValueError>> {
        QuickEstimate::new("Mackan", value, 10.0)
            .map(|estimate| estimate.kcal())
            .map_err(|errors| errors.kcal)
    }

    fn protein(value: f64) -> Result<f64, Option<ValueError>> {
        QuickEstimate::new("Mackan", 300.0, value)
            .map(|estimate| estimate.protein_g())
            .map_err(|errors| errors.protein)
    }

    fn label(value: &str) -> Result<String, Option<LabelError>> {
        QuickEstimate::new(value, 300.0, 10.0)
            .map(|estimate| estimate.label().to_owned())
            .map_err(|errors| errors.label)
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    #[test]
    fn id_wraps_the_stored_id() {
        assert_eq!(LogEntryId::new(7).get(), 7);
    }

    #[test]
    fn slot_parses_each_stored_value() {
        assert_eq!(Slot::parse("breakfast"), Some(Slot::Breakfast));
        assert_eq!(Slot::parse("lunch"), Some(Slot::Lunch));
        assert_eq!(Slot::parse("dinner"), Some(Slot::Dinner));
        assert_eq!(Slot::parse("snack"), Some(Slot::Snack));
        for slot in Slot::ALL {
            assert_eq!(Slot::parse(slot.as_str()), Some(slot));
        }
    }

    #[test]
    fn slot_rejects_anything_else() {
        for value in ["", "Breakfast", "snacks", " lunch", "brunch"] {
            assert_eq!(Slot::parse(value), None, "{value:?}");
        }
    }

    #[test]
    fn slot_labels() {
        assert_eq!(
            Slot::ALL.map(Slot::label),
            ["Breakfast", "Lunch", "Dinner", "Snacks"]
        );
    }

    #[test]
    fn label_is_trimmed() {
        assert_eq!(label("  Café sandwich \n"), Ok("Café sandwich".to_owned()));
    }

    #[test]
    fn label_length_is_checked_after_trimming() {
        assert_eq!(label(""), Err(Some(LabelError::Empty)));
        assert_eq!(label("   "), Err(Some(LabelError::Empty)));
        assert_eq!(label("a"), Ok("a".to_owned()));
        let longest = "ö".repeat(100);
        assert_eq!(label(&format!(" {longest} ")), Ok(longest.clone()));
        assert_eq!(
            label(&format!("{longest}a")),
            Err(Some(LabelError::TooLong))
        );
    }

    #[test]
    fn kcal_accepts_both_ends_of_its_range() {
        assert_eq!(kcal(0.0), Ok(0.0));
        assert_eq!(kcal(5000.0), Ok(5000.0));
    }

    #[test]
    fn kcal_rejects_values_past_its_range() {
        assert_eq!(kcal(-0.1), Err(Some(ValueError::BelowMin)));
        assert_eq!(kcal(5000.1), Err(Some(ValueError::AboveMax)));
    }

    #[test]
    fn protein_accepts_both_ends_of_its_range() {
        assert_eq!(protein(0.0), Ok(0.0));
        assert_eq!(protein(500.0), Ok(500.0));
    }

    #[test]
    fn protein_rejects_values_past_its_range() {
        assert_eq!(protein(-0.1), Err(Some(ValueError::BelowMin)));
        assert_eq!(protein(500.1), Err(Some(ValueError::AboveMax)));
    }

    #[test]
    fn values_are_rounded_to_one_decimal() {
        assert_eq!(kcal(450.26), Ok(450.3));
        assert_eq!(protein(20.04), Ok(20.0));
    }

    #[test]
    fn the_range_is_checked_after_rounding() {
        // Rounds into the range.
        assert_eq!(kcal(5000.04), Ok(5000.0));
        assert_eq!(protein(500.04), Ok(500.0));
        assert_eq!(kcal(-0.04), Ok(0.0));
        assert!(kcal(-0.04).unwrap().is_sign_positive());
        assert!(protein(-0.04).unwrap().is_sign_positive());
        // Rounds out of the range.
        assert_eq!(kcal(5000.06), Err(Some(ValueError::AboveMax)));
        assert_eq!(protein(500.06), Err(Some(ValueError::AboveMax)));
        assert_eq!(kcal(-0.06), Err(Some(ValueError::BelowMin)));
        assert_eq!(protein(-0.06), Err(Some(ValueError::BelowMin)));
    }

    #[test]
    fn non_finite_values_are_rejected() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(kcal(value), Err(Some(ValueError::NotFinite)), "{value}");
            assert_eq!(protein(value), Err(Some(ValueError::NotFinite)), "{value}");
        }
    }

    #[test]
    fn every_problem_is_reported() {
        assert_eq!(
            QuickEstimate::new(" ", f64::NAN, 600.0),
            Err(QuickEstimateErrors {
                label: Some(LabelError::Empty),
                kcal: Some(ValueError::NotFinite),
                protein: Some(ValueError::AboveMax),
            })
        );
        assert_eq!(
            QuickEstimate::new("Mackan", 300.0, -1.0),
            Err(QuickEstimateErrors {
                protein: Some(ValueError::BelowMin),
                ..QuickEstimateErrors::default()
            })
        );
    }

    #[test]
    fn a_valid_estimate_keeps_its_values() {
        let estimate = QuickEstimate::new("Café sandwich", 450.0, 20.0).unwrap();
        assert_eq!(estimate.label(), "Café sandwich");
        assert_eq!(estimate.kcal(), 450.0);
        assert_eq!(estimate.protein_g(), 20.0);
    }

    #[test]
    fn errors_display_every_problem() {
        let errors = QuickEstimateErrors {
            label: Some(LabelError::TooLong),
            kcal: Some(ValueError::BelowMin),
            protein: Some(ValueError::NotFinite),
        };
        assert_eq!(
            errors.to_string(),
            "invalid quick estimate: label is too long, kcal is below its range, \
             protein is not finite"
        );
    }

    #[test]
    fn food_values_are_per_100_g_times_the_grams() {
        let nutrients = Nutrients::new(350.0, 12.0, 70.0, 2.0).unwrap();

        let values = food_values(&nutrients, Grams::new(120.0).unwrap());

        assert_close(values.kcal, 420.0);
        assert_close(values.protein_g, 14.4);
        assert_close(values.carbs_g, 84.0);
        assert_close(values.fat_g, 2.4);
    }

    #[test]
    fn scale_values_multiplies_each_value() {
        let values = NutrientTotals {
            kcal: 420.0,
            protein_g: 14.4,
            carbs_g: 84.0,
            fat_g: 2.4,
        };

        let scaled = scale_values(&values, 0.5);
        assert_close(scaled.kcal, 210.0);
        assert_close(scaled.protein_g, 7.2);
        assert_close(scaled.carbs_g, 42.0);
        assert_close(scaled.fat_g, 1.2);

        assert_eq!(scale_values(&values, 1.0), values);
    }

    #[test]
    fn day_totals_sum_each_slot_and_the_day() {
        let totals = day_totals([
            (Slot::Breakfast, 300.0, 10.0),
            (Slot::Dinner, 600.0, 40.0),
            (Slot::Breakfast, 150.5, 5.5),
        ]);

        assert_eq!(
            totals.slot(Slot::Breakfast),
            Totals {
                kcal: 450.5,
                protein_g: 15.5
            }
        );
        assert_eq!(totals.slot(Slot::Lunch), Totals::default());
        assert_eq!(
            totals.slot(Slot::Dinner),
            Totals {
                kcal: 600.0,
                protein_g: 40.0
            }
        );
        assert_eq!(totals.slot(Slot::Snack), Totals::default());
        assert_eq!(
            totals.day,
            Totals {
                kcal: 1050.5,
                protein_g: 55.5
            }
        );
    }

    #[test]
    fn day_totals_of_an_empty_day_are_zero() {
        let totals = day_totals([]);
        assert_eq!(totals, DayTotals::default());
        for slot in Slot::ALL {
            assert_eq!(totals.slot(slot), Totals::default());
        }
    }
}
