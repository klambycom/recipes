//! An amount of a food in one of its units, as typed in a form: the chosen
//! food, the amount and unit fields, the grams preview, and the checks a
//! save makes. Shared by the forms that weigh a food.

use recipe_domain::food::{Food, FoodId};
use recipe_domain::quantity::parse_quantity;
use recipe_domain::recipe::Grams;
use recipe_domain::unit::{BUILT_IN_UNITS, FoodUnit, KnownUnit, resolve_unit};

use crate::error::AppError;
use crate::numbers::{format_grams, format_kcal, format_weight, parse_grams};
use crate::routes::AppState;

/// A known food with its units, chosen in a form.
pub(crate) struct ChosenFood {
    pub(crate) food: Food,
    units: Vec<FoodUnit>,
}

impl ChosenFood {
    /// The food `id` with its units, or `None` for no food or an unknown
    /// food. Removed foods count, since stored data can still refer to one.
    pub(crate) async fn load(
        state: &AppState,
        id: Option<FoodId>,
    ) -> Result<Option<Self>, AppError> {
        let Some(id) = id else {
            return Ok(None);
        };
        let Some(recipe_db::StoredFood { food, .. }) = recipe_db::get_food(&state.db, id).await?
        else {
            return Ok(None);
        };
        let units = recipe_db::list_food_units(&state.db, id).await?;
        Ok(Some(Self { food, units }))
    }

    /// The name and the weight in grams of the unit chosen as `value` in a
    /// form: a built-in unit by name, or one of this food's units as
    /// `u<id>`. `None` for anything else, such as a unit of another food or
    /// one deleted meanwhile.
    fn chosen_unit(&self, value: &str) -> Option<(&str, f64)> {
        if let Some(&(name, grams)) = BUILT_IN_UNITS.iter().find(|(name, _)| *name == value) {
            return Some((name, grams));
        }
        let id = value.strip_prefix('u')?.parse::<i64>().ok()?;
        self.units
            .iter()
            .find(|unit| unit.id.get() == id)
            .map(|unit| (unit.name.as_str(), unit.grams.get()))
    }

    /// The weight in grams of the unit chosen as `value`, see
    /// [`Self::chosen_unit`].
    fn unit_grams(&self, value: &str) -> Option<f64> {
        self.chosen_unit(value).map(|(_, grams)| grams)
    }

    /// The name to store for the unit chosen as `value`: `g`, `hg` or `kg`
    /// as is, and a food unit `u<id>` by its name, so a later rename or
    /// delete of the unit doesn't change what was stored. `None` like
    /// [`Self::chosen_unit`].
    pub(crate) fn unit_name(&self, value: &str) -> Option<&str> {
        self.chosen_unit(value).map(|(name, _)| name)
    }

    /// The reverse of [`Self::unit_name`], for editing an entry stored as
    /// `amount` in the unit named `unit` and weighing `grams`: the value in
    /// the unit list of the unit with that name, ignoring case, if the
    /// amount as the form shows it ([`format_amount`]) still weighs `grams`
    /// in it. `None` if the unit has been deleted, renamed or given another
    /// weight since, so the form shows the grams in `g` instead and a save
    /// that keeps them doesn't change the entry.
    pub(crate) fn stored_unit(&self, amount: f64, unit: &str, grams: Grams) -> Option<String> {
        let unit_lower = unit.to_lowercase();
        let value = BUILT_IN_UNITS
            .iter()
            .find(|(name, _)| *name == unit_lower)
            .map(|&(name, _)| name.to_owned())
            .or_else(|| {
                self.units
                    .iter()
                    .find(|food_unit| food_unit.name.same_as(unit))
                    .map(unit_value)
            })?;
        let shown = checked_grams(&format_amount(amount), &value, self).ok()?;
        (shown == grams).then_some(value)
    }
}

/// A form's amount and unit fields, and the grams preview. They are
/// swapped when another food is chosen and after a new search.
pub(crate) struct Amount {
    pub(crate) value: String,
    pub(crate) units: Vec<UnitOption>,
    pub(crate) value_error: Option<&'static str>,
    pub(crate) unit_error: Option<&'static str>,
    pub(crate) preview: Preview,
}

/// The grams of the amount in the chosen unit, with their kcal and protein,
/// and the link to the chosen food's units.
pub(crate) struct Preview {
    /// The chosen food, for the link to its page.
    pub(crate) food_id: Option<i64>,
    /// The grams, kcal and protein, see [`preview_figures`]. `None` without
    /// a food, a valid amount or a unit of the food.
    pub(crate) figures: Option<(String, String, String)>,
}

impl Preview {
    /// The preview of `amount` in `unit` of `food`, with the same checks
    /// as a save, see [`checked_grams`].
    pub(crate) fn new(food: Option<&ChosenFood>, amount: &str, unit: &str) -> Self {
        Self {
            food_id: food.map(|food| food.food.id.get()),
            figures: food.and_then(|food| {
                let grams = checked_grams(amount, unit, food).ok()?;
                Some(preview_figures(&food.food, grams))
            }),
        }
    }
}

/// The weight, kcal and protein of `grams` of `food`, formatted like the
/// rest of the app: "200", "320" and "6.0".
fn preview_figures(food: &Food, grams: Grams) -> (String, String, String) {
    let factor = grams.get() / 100.0;
    (
        format_weight(grams),
        format_kcal(factor * food.nutrients.kcal()),
        format_grams(factor * food.nutrients.protein_g()),
    )
}

/// A unit in the unit list. Its value is the name of a built-in unit,
/// or `u<id>` for a food unit.
pub(crate) struct UnitOption {
    pub(crate) value: String,
    pub(crate) name: String,
    pub(crate) selected: bool,
}

/// An amount read from a line, with at most 3 decimals and no trailing
/// zeros: "1/3" gives "0.333", "1,5" gives "1.5".
pub(crate) fn format_amount(amount: f64) -> String {
    let text = format!("{amount:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// How a food unit is chosen in the unit list.
fn unit_value(unit: &FoodUnit) -> String {
    format!("u{}", unit.id.get())
}

impl Amount {
    /// The fields with `g`, `hg`, `kg` and the units of `food`, the amount
    /// `value`, and the unit `selected` selected, or `g` if the list doesn't
    /// have it.
    pub(crate) fn new(food: Option<&ChosenFood>, value: String, selected: &str) -> Self {
        let units = food.map_or(&[][..], |food| food.units.as_slice());
        let options: Vec<(String, String)> = BUILT_IN_UNITS
            .iter()
            .map(|&(name, _)| (name.to_owned(), name.to_owned()))
            .chain(
                units
                    .iter()
                    .map(|unit| (unit_value(unit), unit.name.as_str().to_owned())),
            )
            .collect();
        let selected = if options.iter().any(|(value, _)| value == selected) {
            selected
        } else {
            "g"
        };
        Self {
            preview: Preview::new(food, &value, selected),
            value,
            units: options
                .into_iter()
                .map(|(value, name)| UnitOption {
                    selected: value == selected,
                    value,
                    name,
                })
                .collect(),
            value_error: None,
            unit_error: None,
        }
    }

    /// The fields prefilled from the line: its amount and unit if the unit
    /// is `g`, `hg`, `kg` or one of the food's units and the amount doesn't
    /// round to 0, otherwise no amount and `g`.
    pub(crate) fn prefilled(food: Option<&ChosenFood>, text: &str) -> Self {
        let units = food.map_or(&[][..], |food| food.units.as_slice());
        let guess = parse_quantity(text).and_then(|quantity| {
            let unit = match resolve_unit(quantity.unit.as_deref()?, units)? {
                KnownUnit::BuiltIn { name, .. } => name.to_owned(),
                KnownUnit::Food(unit) => unit_value(unit),
            };
            let amount = format_amount(quantity.amount);
            // Below 0.0005 the amount shows as 0, which a save rejects.
            (amount != "0").then_some((amount, unit))
        });
        let (value, unit) = guess.unwrap_or_else(|| (String::new(), "g".to_owned()));
        Self::new(food, value, &unit)
    }
}

/// A food as a radio button, with its values per 100 g.
pub(crate) struct FoodOption {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) kcal: String,
    pub(crate) protein: String,
    pub(crate) checked: bool,
}

impl FoodOption {
    pub(crate) fn new(food: &Food, checked: bool) -> Self {
        Self {
            id: food.id.get(),
            name: food.name.clone(),
            kcal: format_kcal(food.nutrients.kcal()),
            protein: format_grams(food.nutrients.protein_g()),
            checked,
        }
    }
}

pub(crate) const CHOOSE_A_FOOD: &str = "Choose a food.";
pub(crate) const INVALID_AMOUNT: &str = "Amount must be a number greater than 0.";
pub(crate) const CHOOSE_A_UNIT: &str = "Choose a unit.";

/// The first field of a save that is invalid.
#[derive(Clone, Copy)]
pub(crate) enum Invalid {
    Food,
    Amount,
    Unit,
}

/// `amount` × `weight` rounded to 3 decimals, so 0,07 hg gives 7 and not
/// 7.000000000000001. A product too large to round is kept as it is.
fn grams(amount: Grams, weight: f64) -> Option<Grams> {
    let product = amount.get() * weight;
    let rounded = (product * 1000.0).round() / 1000.0;
    let grams = if rounded.is_finite() {
        rounded
    } else {
        product
    };
    Grams::new(grams).ok()
}

/// The grams of the typed `amount` in the chosen `unit` of `food`, or the
/// first invalid field: the amount, then the unit, then the amount again if
/// the grams aren't finite and greater than 0.
pub(crate) fn checked_grams(amount: &str, unit: &str, food: &ChosenFood) -> Result<Grams, Invalid> {
    let amount = parse_grams(amount).ok_or(Invalid::Amount)?;
    let weight = food.unit_grams(unit).ok_or(Invalid::Unit)?;
    grams(amount, weight).ok_or(Invalid::Amount)
}

#[cfg(test)]
mod tests {
    use recipe_domain::food::{FoodSource, Nutrients};
    use recipe_domain::unit::{FoodUnitId, UnitName};

    use super::*;

    fn flour() -> Food {
        Food {
            id: FoodId::new(1),
            source: FoodSource::Livsmedelsverket,
            name: "Mjöl".to_owned(),
            name_en: None,
            nutrients: Nutrients::new(160.0, 3.0, 0.0, 0.0).unwrap(),
        }
    }

    #[test]
    fn unit_name_is_a_built_in_unit_as_is_or_the_food_units_name() {
        let unit = |id: i64, name: &str, grams: f64| FoodUnit {
            id: FoodUnitId::new(id),
            name: UnitName::new(name).unwrap(),
            grams: Grams::new(grams).unwrap(),
        };
        let food = ChosenFood {
            food: flour(),
            units: vec![unit(7, "dl", 60.0), unit(9, "Påse", 2000.0)],
        };

        for (value, name) in [
            ("g", "g"),
            ("hg", "hg"),
            ("kg", "kg"),
            ("u7", "dl"),
            ("u9", "Påse"),
        ] {
            assert_eq!(food.unit_name(value), Some(name), "{value:?}");
        }
        for value in ["", "G", "dl", "u8", "u", "7", "u07x", " g"] {
            assert_eq!(food.unit_name(value), None, "{value:?}");
        }
    }

    #[test]
    fn stored_unit_is_the_unit_with_the_name_that_still_gives_the_grams() {
        let unit = |id: i64, name: &str, grams: f64| FoodUnit {
            id: FoodUnitId::new(id),
            name: UnitName::new(name).unwrap(),
            grams: Grams::new(grams).unwrap(),
        };
        let food = ChosenFood {
            food: flour(),
            units: vec![unit(7, "dl", 60.0), unit(9, "Påse", 2000.0)],
        };
        let stored = |amount: f64, name: &str, grams: f64| {
            food.stored_unit(amount, name, Grams::new(grams).unwrap())
        };

        assert_eq!(stored(2.0, "dl", 120.0).as_deref(), Some("u7"));
        assert_eq!(stored(2.0, "DL", 120.0).as_deref(), Some("u7"));
        assert_eq!(stored(0.5, "påse", 1000.0).as_deref(), Some("u9"));
        assert_eq!(stored(150.0, "g", 150.0).as_deref(), Some("g"));
        assert_eq!(stored(1.2, "hg", 120.0).as_deref(), Some("hg"));
        assert_eq!(stored(0.07, "hg", 7.0).as_deref(), Some("hg"));
        assert_eq!(stored(1.0, "KG", 1000.0).as_deref(), Some("kg"));
        // Renamed or deleted.
        assert_eq!(stored(2.0, "kopp", 120.0), None);
        // Given another weight.
        assert_eq!(stored(2.0, "dl", 110.0), None);
        // An amount the form can't show exactly.
        assert_eq!(stored(0.123_4, "dl", 7.404), None);
    }

    #[test]
    fn preview_figures_scale_the_values_per_100_g_to_the_grams() {
        let food = flour();
        let figures = |grams: f64| preview_figures(&food, Grams::new(grams).unwrap());

        assert_eq!(
            figures(200.0),
            ("200".to_owned(), "320".to_owned(), "6.0".to_owned())
        );
        assert_eq!(
            figures(12.5),
            ("12.5".to_owned(), "20".to_owned(), "0.4".to_owned())
        );
    }
}
