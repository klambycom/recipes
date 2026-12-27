//! The panel on the foods page: everything the app has on the picked food,
//! its nutrients per 100 g and per unit, the recipes that use it and its
//! source's credit.

use askama::Template;
use axum::extract::{Path, State};
use axum::response::Html;
use recipe_db::{RecipeRef, StoredFood};
use recipe_domain::food::FoodSource;
use recipe_domain::unit::FoodUnit;

use super::parse_food_id;
use crate::error::AppError;
use crate::numbers::{format_grams, format_kcal, format_weight};
use crate::routes::AppState;

/// The panel: everything the app has on a food.
#[derive(Template)]
#[template(path = "foods/panel.html")]
pub(super) struct Panel {
    id: i64,
    name: String,
    name_en: Option<String>,
    kcal: String,
    protein: String,
    /// Grams of protein per 100 kcal, `None` for a food without energy.
    protein_per_100_kcal: Option<String>,
    split: Option<Split>,
    units: Vec<PanelUnit>,
    /// The nutrients per 100 g and per unit.
    nutrients: Vec<NutrientRow>,
    recipes: Vec<RecipeLink>,
    credit: Option<Credit>,
    /// Whether the food was added by hand, so it can be edited.
    manual: bool,
}

/// The share of energy from protein, carbs and fat, as widths in percent
/// for the bar and as rounded percentages.
struct Split {
    label: String,
    protein: Share,
    carbs: Share,
    fat: Share,
}

struct Share {
    width: String,
    percent: String,
}

impl Share {
    fn new(share: f64) -> Self {
        let percent = share * 100.0;
        Self {
            width: format!("{percent:.1}"),
            percent: format!("{percent:.0}"),
        }
    }
}

struct PanelUnit {
    name: String,
    grams: String,
}

/// A nutrient's values: per 100 g first, then per unit.
struct NutrientRow {
    label: &'static str,
    unit: &'static str,
    values: Vec<String>,
}

struct RecipeLink {
    id: i64,
    name: String,
}

/// The credit a food's source asks for.
struct Credit {
    source: &'static str,
    source_url: &'static str,
    /// The food's id in the source, as "food no. 123".
    number: String,
    /// The source's loaded version, if known.
    version: Option<String>,
    licence: &'static str,
    licence_url: &'static str,
}

impl Credit {
    /// The credit for a food from `source`, or `None` for a source that
    /// asks for none.
    fn new(source: FoodSource, source_id: &str, version: Option<String>) -> Option<Self> {
        match source {
            FoodSource::Livsmedelsverket => Some(Self {
                source: "Livsmedelsverket",
                source_url: "https://www.livsmedelsverket.se/",
                number: source_id.to_owned(),
                version,
                licence: "CC BY 4.0",
                licence_url: "https://creativecommons.org/licenses/by/4.0/",
            }),
            FoodSource::Manual => None,
        }
    }
}

impl Panel {
    /// The panel for a stored food, with its units, the recipes that use
    /// it and its source's credit.
    pub(super) async fn load(state: &AppState, stored: &StoredFood) -> Result<Self, AppError> {
        let food = &stored.food;
        let units = recipe_db::list_food_units(&state.db, food.id).await?;
        let recipes = recipe_db::list_recipes_using_food(&state.db, food.id).await?;
        let version = recipe_db::get_food_source_version(&state.db, food.source).await?;
        Ok(Self::new(stored, &units, &recipes, version))
    }

    fn new(
        stored: &StoredFood,
        units: &[FoodUnit],
        recipes: &[RecipeRef],
        version: Option<String>,
    ) -> Self {
        let food = &stored.food;
        let nutrients = &food.nutrients;
        let row = |label, unit, value: f64, format: fn(f64) -> String| NutrientRow {
            label,
            unit,
            values: std::iter::once(format(value))
                .chain(units.iter().map(|u| format(value * u.grams.get() / 100.0)))
                .collect(),
        };
        Self {
            id: food.id.get(),
            name: food.name.clone(),
            name_en: food.name_en.clone(),
            kcal: format_kcal(nutrients.kcal()),
            protein: format_grams(nutrients.protein_g()),
            protein_per_100_kcal: nutrients.protein_per_100_kcal().map(format_grams),
            split: nutrients.energy_split().map(|split| {
                let (protein, carbs, fat) = (
                    Share::new(split.protein),
                    Share::new(split.carbs),
                    Share::new(split.fat),
                );
                Split {
                    label: format!(
                        "Energy: {} % protein, {} % carbs, {} % fat",
                        protein.percent, carbs.percent, fat.percent
                    ),
                    protein,
                    carbs,
                    fat,
                }
            }),
            units: units
                .iter()
                .map(|unit| PanelUnit {
                    name: unit.name.as_str().to_owned(),
                    grams: format_weight(unit.grams),
                })
                .collect(),
            nutrients: vec![
                row("Energy", "kcal", nutrients.kcal(), format_kcal),
                row("Protein", "g", nutrients.protein_g(), format_grams),
                row("Carbs", "g", nutrients.carbs_g(), format_grams),
                row("Fat", "g", nutrients.fat_g(), format_grams),
            ],
            recipes: recipes
                .iter()
                .map(|recipe| RecipeLink {
                    id: recipe.id.get(),
                    name: recipe.name.as_str().to_owned(),
                })
                .collect(),
            credit: Credit::new(food.source, &stored.source_id, version),
            manual: food.source == FoodSource::Manual,
        }
    }
}

/// `GET /foods/{id}/panel`: the panel for the foods page. An unknown or a
/// removed food is a 404, since the page never lists removed foods.
pub async fn panel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Html<String>, AppError> {
    let id = parse_food_id(&id)?;
    let stored = recipe_db::get_food(&state.db, id)
        .await?
        .filter(|stored| !stored.removed)
        .ok_or(AppError::NotFound)?;
    Ok(Html(Panel::load(&state, &stored).await?.render()?))
}
