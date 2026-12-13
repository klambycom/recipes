//! The conversion from API responses to snapshot rows, with trimmed real
//! responses recorded from the API as fixtures: three foods (1, 10 and 672)
//! in both food lists, and their nutrient values cut down to energy, protein,
//! carbohydrates, fat, fibre and water.

use recipe_db::{SnapshotError, SnapshotRow};
use recipe_livsmedelsverket::{FetchError, Food, Language, Values, foods, nutrients, snapshot};
use serde_json::Value;

const LIST_SV: &str = include_str!("fixtures/livsmedel_sv.json");
const LIST_EN: &str = include_str!("fixtures/livsmedel_en.json");
const NUTRIENTS_1: &str = include_str!("fixtures/naringsvarden_1.json");
const NUTRIENTS_10: &str = include_str!("fixtures/naringsvarden_10.json");
const NUTRIENTS_672: &str = include_str!("fixtures/naringsvarden_672.json");

/// Changes a fixture as JSON and returns the new text.
fn edit(json: &str, change: impl FnOnce(&mut Value)) -> String {
    let mut value: Value = serde_json::from_str(json).unwrap();
    change(&mut value);
    value.to_string()
}

/// Removes the food `number` from a food list and lowers its total to match.
fn without_food(list: &str, number: u64) -> String {
    edit(list, |list| {
        list["livsmedel"]
            .as_array_mut()
            .unwrap()
            .retain(|food| food["nummer"] != number);
        let total = list["_meta"]["totalRecords"].as_u64().unwrap();
        list["_meta"]["totalRecords"] = (total - 1).into();
    })
}

fn all_foods() -> Vec<(Food, Values)> {
    foods(LIST_SV, LIST_EN)
        .unwrap()
        .into_iter()
        .map(|food| {
            let json = match food.number {
                1 => NUTRIENTS_1,
                10 => NUTRIENTS_10,
                672 => NUTRIENTS_672,
                other => panic!("no fixture for food {other}"),
            };
            let values = nutrients(food.number, json).unwrap();
            (food, values)
        })
        .collect()
}

#[test]
fn builds_rows_from_the_responses() {
    let snapshot = snapshot(all_foods()).unwrap();

    assert_eq!(snapshot.version(), "2026-06-29");
    assert_eq!(
        snapshot.rows(),
        [
            SnapshotRow {
                number: 1,
                name: "Nöt talg".to_owned(),
                name_en: "Beef tallow".to_owned(),
                kcal: 884.0,
                protein_g: 0.0,
                carbs_g: 0.0,
                fat_g: 100.0,
                version: "2026-06-29T00:18:24.893".to_owned(),
            },
            SnapshotRow {
                number: 10,
                name: "Flytande margarin fett 82% berikad typ Milda culinesse".to_owned(),
                name_en: "Liquid margarine 82% fat fortified e.g. Milda culinesse".to_owned(),
                kcal: 725.0,
                protein_g: 0.0,
                carbs_g: 0.0,
                fat_g: 82.0,
                version: "2026-06-29T00:18:43.6".to_owned(),
            },
            SnapshotRow {
                number: 672,
                name: "Havredryck choklad fett 1,5% berikad".to_owned(),
                name_en: "Oat drink chocolate 1.5% fat fortified".to_owned(),
                kcal: 71.0,
                protein_g: 1.2,
                carbs_g: 12.3,
                fat_g: 1.6,
                version: "2026-06-29T00:36:28.12".to_owned(),
            },
        ]
    );
}

#[test]
fn picks_kcal_not_kj() {
    // Food 1 lists energy as 3700 kJ before 884 kcal.
    let values = nutrients(1, NUTRIENTS_1).unwrap();
    assert_eq!(
        values,
        Values {
            kcal: 884.0,
            protein_g: 0.0,
            carbs_g: 0.0,
            fat_g: 100.0,
        }
    );
}

#[test]
fn trims_and_collapses_spaces_in_names() {
    let fetched = foods(LIST_SV, LIST_EN).unwrap();

    // "Havredryck choklad fett 1,5%  berikad" in the Swedish list.
    assert_eq!(fetched[2].name, "Havredryck choklad fett 1,5% berikad");
    // "Liquid margarine … Milda culinesse " in the English list.
    assert_eq!(
        fetched[1].name_en,
        "Liquid margarine 82% fat fortified e.g. Milda culinesse"
    );

    let padded = edit(LIST_SV, |list| {
        list["livsmedel"][0]["namn"] = "  Nöt   talg \t".into();
    });
    assert_eq!(foods(&padded, LIST_EN).unwrap()[0].name, "Nöt talg");
}

#[test]
fn fails_on_a_missing_nutrient() {
    for (code, unit) in [("ENERC", "kcal"), ("PROT", "g"), ("CHO", "g"), ("FAT", "g")] {
        let json = edit(NUTRIENTS_672, |values| {
            values
                .as_array_mut()
                .unwrap()
                .retain(|value| !(value["euroFIRkod"] == code && value["enhet"] == unit));
        });

        let err = nutrients(672, &json).unwrap_err();
        assert!(
            matches!(
                err,
                FetchError::MissingNutrient { number: 672, code: c, unit: u } if c == code && u == unit
            ),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!("food 672 has no {code} value in {unit}")
        );
    }
}

#[test]
fn fails_on_an_unknown_food() {
    // The API answers `200 []` for a number it doesn't know.
    let err = nutrients(9999, "[]").unwrap_err();
    assert!(
        matches!(err, FetchError::MissingNutrient { number: 9999, .. }),
        "{err:?}"
    );
}

#[test]
fn fails_on_a_duplicate_nutrient() {
    let json = edit(NUTRIENTS_672, |values| {
        let values = values.as_array_mut().unwrap();
        let protein = values
            .iter()
            .find(|value| value["euroFIRkod"] == "PROT")
            .unwrap()
            .clone();
        values.push(protein);
    });

    let err = nutrients(672, &json).unwrap_err();
    assert!(
        matches!(
            err,
            FetchError::DuplicateNutrient {
                number: 672,
                code: "PROT",
                unit: "g"
            }
        ),
        "{err:?}"
    );
}

#[test]
fn fails_on_a_value_that_is_not_a_number() {
    let json = edit(NUTRIENTS_672, |values| {
        for value in values.as_array_mut().unwrap() {
            if value["euroFIRkod"] == "FAT" {
                value["varde"] = Value::Null;
            }
        }
    });

    let err = nutrients(672, &json).unwrap_err();
    assert!(
        matches!(
            err,
            FetchError::NotANumber {
                number: 672,
                code: "FAT",
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn fails_on_lists_that_differ() {
    let err = foods(&without_food(LIST_SV, 10), LIST_EN).unwrap_err();
    assert!(
        matches!(
            err,
            FetchError::ListsDiffer {
                number: 10,
                found: Language::English,
                missing: Language::Swedish
            }
        ),
        "{err:?}"
    );

    let err = foods(LIST_SV, &without_food(LIST_EN, 672)).unwrap_err();
    assert!(
        matches!(
            err,
            FetchError::ListsDiffer {
                number: 672,
                found: Language::Swedish,
                missing: Language::English
            }
        ),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "food 672 is in the Swedish food list, but not in the English one"
    );
}

#[test]
fn fails_on_versions_that_differ() {
    let json = edit(LIST_EN, |list| {
        list["livsmedel"][1]["version"] = "2026-12-01T08:00:00.5".into();
    });

    let err = foods(LIST_SV, &json).unwrap_err();
    assert!(
        matches!(
            &err,
            FetchError::VersionsDiffer { number: 10, swedish, english }
                if swedish == "2026-06-29T00:18:43.6" && english == "2026-12-01T08:00:00.5"
        ),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "food 10 has the version \"2026-06-29T00:18:43.6\" in the Swedish food list, \
         but \"2026-12-01T08:00:00.5\" in the English one"
    );
}

#[test]
fn fails_on_an_incomplete_list() {
    let json = edit(LIST_EN, |list| {
        list["_meta"]["totalRecords"] = 2606.into();
    });

    let err = foods(LIST_SV, &json).unwrap_err();
    assert!(
        matches!(
            err,
            FetchError::IncompleteList {
                language: Language::English,
                total: 2606,
                returned: 3
            }
        ),
        "{err:?}"
    );
}

#[test]
fn fails_on_a_duplicate_food() {
    let json = edit(LIST_SV, |list| {
        let entries = list["livsmedel"].as_array_mut().unwrap();
        entries.push(entries[0].clone());
        list["_meta"]["totalRecords"] = 4.into();
    });

    let err = foods(&json, LIST_EN).unwrap_err();
    assert!(
        matches!(
            err,
            FetchError::DuplicateFood {
                language: Language::Swedish,
                number: 1
            }
        ),
        "{err:?}"
    );
}

#[test]
fn validation_fails_on_a_negative_value() {
    let mut fetched = all_foods();
    fetched[2].1.carbs_g = -0.4;

    let err = snapshot(fetched).unwrap_err();
    assert!(
        matches!(
            err,
            FetchError::Invalid(SnapshotError::Nutrients { number: 672, .. })
        ),
        "{err:?}"
    );
}

#[test]
fn rows_are_sorted_by_number() {
    let mut fetched = all_foods();
    fetched.reverse();

    let snapshot = snapshot(fetched).unwrap();
    let numbers: Vec<u32> = snapshot.rows().iter().map(|row| row.number).collect();
    assert_eq!(numbers, [1, 10, 672]);
}
