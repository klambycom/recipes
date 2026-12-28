//! Body measurements: a weight, a waist measurement, or both, as logged for
//! one day.

use std::fmt;
use std::ops::RangeInclusive;

/// The weights a [`Measurement`] can have, in kg, after rounding.
pub const WEIGHT_KG: RangeInclusive<f64> = 20.0..=400.0;

/// The waist measurements a [`Measurement`] can have, in cm, after rounding.
pub const WAIST_CM: RangeInclusive<f64> = 30.0..=300.0;

/// A measurement's internal id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MeasurementId(i64);

impl MeasurementId {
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

/// A weight, a waist measurement, or both, validated by
/// [`Measurement::new`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measurement {
    weight_kg: Option<f64>,
    waist_cm: Option<f64>,
}

impl Measurement {
    /// Rounds each given value to one decimal and checks it against its
    /// range: [`WEIGHT_KG`] for the weight and [`WAIST_CM`] for the waist.
    ///
    /// # Errors
    ///
    /// Returns [`MeasurementErrors`] with every invalid value, or with
    /// `missing` set when neither value is given.
    pub fn new(weight_kg: Option<f64>, waist_cm: Option<f64>) -> Result<Self, MeasurementErrors> {
        let weight = weight_kg.map(|value| ValueError::check(value, &WEIGHT_KG));
        let waist = waist_cm.map(|value| ValueError::check(value, &WAIST_CM));
        let errors = MeasurementErrors {
            weight: weight.and_then(Result::err),
            waist: waist.and_then(Result::err),
            missing: weight_kg.is_none() && waist_cm.is_none(),
        };
        if errors.is_empty() {
            Ok(Self {
                weight_kg: weight.and_then(Result::ok),
                waist_cm: waist.and_then(Result::ok),
            })
        } else {
            Err(errors)
        }
    }

    /// The weight in kg, rounded to one decimal.
    #[must_use]
    pub const fn weight_kg(&self) -> Option<f64> {
        self.weight_kg
    }

    /// The waist measurement in cm, rounded to one decimal.
    #[must_use]
    pub const fn waist_cm(&self) -> Option<f64> {
        self.waist_cm
    }
}

/// Every problem of a [`Measurement`]. `None` or `false` for what is valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MeasurementErrors {
    /// Why the weight is invalid.
    pub weight: Option<ValueError>,
    /// Why the waist measurement is invalid.
    pub waist: Option<ValueError>,
    /// Whether neither a weight nor a waist measurement is given.
    pub missing: bool,
}

impl MeasurementErrors {
    /// Whether there is no problem.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl fmt::Display for MeasurementErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut problems = Vec::new();
        if let Some(error) = self.weight {
            problems.push(format!("weight {error}"));
        }
        if let Some(error) = self.waist {
            problems.push(format!("waist {error}"));
        }
        if self.missing {
            problems.push("neither weight nor waist is given".to_owned());
        }
        write!(f, "invalid measurement: {}", problems.join(", "))
    }
}

impl std::error::Error for MeasurementErrors {}

/// Why a value of a [`Measurement`] or a
/// [`QuickEstimate`](crate::log::QuickEstimate) is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueError {
    /// NaN or infinite.
    NotFinite,
    /// Below the range after rounding.
    BelowMin,
    /// Above the range after rounding.
    AboveMax,
}

impl ValueError {
    /// Rounds `value` to one decimal and returns it if it is in `range`.
    pub(crate) fn check(value: f64, range: &RangeInclusive<f64>) -> Result<f64, Self> {
        if !value.is_finite() {
            return Err(Self::NotFinite);
        }
        let rounded = (value * 10.0).round() / 10.0;
        if rounded < *range.start() {
            Err(Self::BelowMin)
        } else if rounded > *range.end() {
            Err(Self::AboveMax)
        } else {
            Ok(rounded)
        }
    }
}

impl fmt::Display for ValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFinite => "is not finite",
            Self::BelowMin => "is below its range",
            Self::AboveMax => "is above its range",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weight(value: f64) -> Result<Option<f64>, Option<ValueError>> {
        Measurement::new(Some(value), None)
            .map(|measurement| measurement.weight_kg())
            .map_err(|errors| errors.weight)
    }

    fn waist(value: f64) -> Result<Option<f64>, Option<ValueError>> {
        Measurement::new(None, Some(value))
            .map(|measurement| measurement.waist_cm())
            .map_err(|errors| errors.waist)
    }

    #[test]
    fn id_wraps_the_stored_id() {
        assert_eq!(MeasurementId::new(7).get(), 7);
    }

    #[test]
    fn weight_accepts_both_ends_of_its_range() {
        assert_eq!(weight(20.0), Ok(Some(20.0)));
        assert_eq!(weight(400.0), Ok(Some(400.0)));
    }

    #[test]
    fn weight_rejects_values_past_its_range() {
        assert_eq!(weight(19.9), Err(Some(ValueError::BelowMin)));
        assert_eq!(weight(400.1), Err(Some(ValueError::AboveMax)));
        assert_eq!(weight(0.0), Err(Some(ValueError::BelowMin)));
        assert_eq!(weight(-80.0), Err(Some(ValueError::BelowMin)));
    }

    #[test]
    fn waist_accepts_both_ends_of_its_range() {
        assert_eq!(waist(30.0), Ok(Some(30.0)));
        assert_eq!(waist(300.0), Ok(Some(300.0)));
    }

    #[test]
    fn waist_rejects_values_past_its_range() {
        assert_eq!(waist(29.9), Err(Some(ValueError::BelowMin)));
        assert_eq!(waist(300.1), Err(Some(ValueError::AboveMax)));
    }

    #[test]
    fn values_are_rounded_to_one_decimal() {
        assert_eq!(weight(82.46), Ok(Some(82.5)));
        assert_eq!(weight(82.44), Ok(Some(82.4)));
        assert_eq!(waist(91.25), Ok(Some(91.3)));
    }

    #[test]
    fn the_range_is_checked_after_rounding() {
        // Rounds into the range.
        assert_eq!(weight(19.96), Ok(Some(20.0)));
        assert_eq!(weight(400.04), Ok(Some(400.0)));
        assert_eq!(waist(29.96), Ok(Some(30.0)));
        // Rounds out of the range.
        assert_eq!(weight(400.06), Err(Some(ValueError::AboveMax)));
        assert_eq!(weight(19.94), Err(Some(ValueError::BelowMin)));
        assert_eq!(waist(29.94), Err(Some(ValueError::BelowMin)));
    }

    #[test]
    fn non_finite_values_are_rejected() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(weight(value), Err(Some(ValueError::NotFinite)), "{value}");
            assert_eq!(waist(value), Err(Some(ValueError::NotFinite)), "{value}");
        }
    }

    #[test]
    fn only_a_weight_or_only_a_waist_is_a_measurement() {
        let measurement = Measurement::new(Some(82.0), None).unwrap();
        assert_eq!(measurement.weight_kg(), Some(82.0));
        assert_eq!(measurement.waist_cm(), None);

        let measurement = Measurement::new(None, Some(91.5)).unwrap();
        assert_eq!(measurement.weight_kg(), None);
        assert_eq!(measurement.waist_cm(), Some(91.5));
    }

    #[test]
    fn both_values_are_kept() {
        let measurement = Measurement::new(Some(82.0), Some(91.5)).unwrap();
        assert_eq!(measurement.weight_kg(), Some(82.0));
        assert_eq!(measurement.waist_cm(), Some(91.5));
    }

    #[test]
    fn neither_value_is_missing() {
        assert_eq!(
            Measurement::new(None, None),
            Err(MeasurementErrors {
                missing: true,
                ..MeasurementErrors::default()
            })
        );
    }

    #[test]
    fn every_invalid_value_is_reported() {
        assert_eq!(
            Measurement::new(Some(f64::NAN), Some(500.0)),
            Err(MeasurementErrors {
                weight: Some(ValueError::NotFinite),
                waist: Some(ValueError::AboveMax),
                missing: false,
            })
        );
    }

    #[test]
    fn an_invalid_value_is_not_dropped_for_a_valid_one() {
        assert_eq!(
            Measurement::new(Some(f64::NAN), Some(91.5)),
            Err(MeasurementErrors {
                weight: Some(ValueError::NotFinite),
                ..MeasurementErrors::default()
            })
        );
    }

    #[test]
    fn errors_display_every_problem() {
        let errors = MeasurementErrors {
            weight: Some(ValueError::BelowMin),
            waist: Some(ValueError::NotFinite),
            missing: false,
        };
        assert_eq!(
            errors.to_string(),
            "invalid measurement: weight is below its range, waist is not finite"
        );
        let errors = MeasurementErrors {
            missing: true,
            ..MeasurementErrors::default()
        };
        assert_eq!(
            errors.to_string(),
            "invalid measurement: neither weight nor waist is given"
        );
    }
}
