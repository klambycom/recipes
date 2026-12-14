# 0006 – Food identity: internal id, unique source id, never deleted

- **Status:** Accepted
- **Date:** 2026-12-13

## Context

The app gets foods from several sources: Livsmedelsverket's food composition database first, and later foods the user enters by hand and products from Open Food Facts. Recipes and the daily log will point at foods, and a logged day must still show what was eaten years later. Sources change over time: a release can change a food's name or values, drop a food, or bring back one that was dropped before. Each source has its own identifier (a food number, a barcode), and identifiers from different sources can collide. The food database in https://github.com/klambycom/recipes/pull/8 had to decide how foods are identified before anything points at them.

## Decision

We keep every food in one `food` table (`crates/db/migrations/0002_food.sql`), whatever its source:

- Each food has an internal `id` (`INTEGER PRIMARY KEY`). Recipes, logs and everything else point at this `id`, never at a source's identifier.
- The pair (`source`, `source_id`) is unique. `source` is the stored text of the domain's `FoodSource` (for example `livsmedelsverket`), and `source_id` is the source's own identifier as text. Loading a source matches existing foods on this pair and updates them in place, so their `id` never changes.
- Foods are never deleted. A food that is missing from a newer version of its source gets `removed_at` (a UTC instant), and keeps its row and its references. A removed food that comes back has `removed_at` cleared.
- `source` has no `CHECK` constraint; the domain enum guards its values.

## Alternatives considered

- **The source's identifier as the primary key**: identifiers from different sources collide, and a composite key would have to be repeated in every table that points at a food.
- **One table per source**: every recipe and log row would need to know which table to join, and search across sources would need a union.
- **Deleting foods that leave the source**: breaks references from recipes and logs, or forces cascading deletes that lose history.
- **A `CHECK` on `source`**: adding a source would need a table rebuild in SQLite.

## Consequences

- History is kept forever: old logs and recipes still resolve to their food, with its latest name and values.
- Queries that offer foods to choose from (search, pickers) must filter out foods with `removed_at` set; queries that resolve existing references must not.
- A new source adds a `FoodSource` variant and its own `source_id` format, but no schema change.
- The table only grows. Bulk sources add a few thousand foods each, and foods looked up one at a time (such as Open Food Facts products) grow with use; for a personal app this stays small.
- Nutrient values of a food are updated in place when its source changes them. A feature that needs the values as they were when something was logged must store its own copy.
