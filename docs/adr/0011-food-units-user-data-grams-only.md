# 0011 – Food units are user data in their own table; matched lines store only grams

- **Status:** Accepted
- **Date:** 2026-12-15

## Context

Recipe lines give quantities in units without a fixed weight: "2 burk krossade tomater", "3 st ägg", "1 dl vetemjöl". The weight of such a unit depends on the food, so the user wants to define it once per food ("1 burk krossade tomater = 400 g") and use it when matching a line. Livsmedelsverket's data has no such units, and the snapshot sync (ADR 0007) rewrites the `food` table's names and nutrients and marks missing foods as removed.

ADR 0010 stores a matched ingredient as its text plus a food and grams, and expected "a schema change later, when foods get units with weights". The units per food in https://github.com/klambycom/recipes/pull/16 had to decide where units are stored and what a matched line keeps.

## Decision

We store units in their own table, `food_unit (id, food_id → food, name, grams > 0)` (`crates/db/migrations/0005_food_unit.sql`):

- A food has any number of units. A unit's name is unique per food, ignoring case. The database's `COLLATE NOCASE` index only folds ASCII, so `recipe-db` checks uniqueness with Rust's lowercasing before writing (å/ä/ö), and the index is a backstop.
- Units are user data. The Livsmedelsverket sync never touches `food_unit`, so units survive every reload, and a removed food keeps its units.
- `g`, `hg` and `kg` are built in for every food and are not stored; a unit can't take those names.
- A matched ingredient line still stores only its food and grams. The amount and unit are a helper for entering grams: grams = amount × the unit's weight, computed when the user saves. The schema change ADR 0010 expected is not made, and ADR 0010's decision stands.

## Alternatives considered

- **Unit columns on `food`**: can hold only one unit per food, and the sync would have to avoid overwriting them.
- **Storing quantity and unit on `recipe_ingredient` and computing grams when reading**: needs a schema change to `recipe_ingredient`, and stored recipes would change when a unit's weight is changed or a unit deleted.
- **A density model (ml → g) with shared volume units**: needs a density per food, which the data doesn't have. A volume such as `dl` is a per-food unit like any other.

## Consequences

- Changing or deleting a unit never changes an existing recipe. To use a new weight, the user matches the line again.
- The recipe doesn't remember which unit was used: reopening a matched line shows its grams.
- Import can produce grams the same way, from an amount and a unit's weight.
- Units must be added per food, also for common volumes like `dl` and `msk`.
