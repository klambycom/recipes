# 0017 – A batch stores its own nutrition totals, not the recipe's lines

- **Status:** Accepted
- **Date:** 2026-12-22

## Context

A recipe is a template (ADR 0010); a batch is one actual cook of it. The coming weekly plan, and later the daily log, will point at batches, so a batch must keep saying what was made and what it contained. Everything a recipe's nutrition is computed from can change after the cook: the recipe's lines and servings are edited, lines are matched again, Livsmedelsverket updates a food in place, and manual foods are edited (ADR 0006 leaves it to such features to store their own copy). A batch can also be cooked at another size than the recipe's servings and split into any number of portions. Cooking a recipe was added in https://github.com/klambycom/recipes/pull/32.

## Decision

We store each cook as a row in `batch` (`crates/db/migrations/0008_batch.sql`), frozen when it is created:

- **Totals and counts are copied.** `cook_recipe` (`crates/db/src/batch.rs`) reads the recipe in one `BEGIN IMMEDIATE` transaction, computes `nutrition(&scale(&recipe, made))` with the domain functions, and stores kcal, protein, carbs and fat for the whole batch, plus the `ingredients` and `unmatched` counts, so the partial-nutrition note stays true.
- **Name and lines come from the live recipe.** The batch points at it through `recipe_id` and copies neither its name nor its ingredient lines.
- **`made_servings` and `portions` are separate.** `made_servings` is how many servings of the recipe were cooked, and decides the totals. `portions` is what the batch is split into. Per portion is total ÷ `portions`, computed when read, never stored.
- **Hard delete while nothing points at a batch.** A batch can be deleted outright today. The first feature that points at batches (the weekly plan or the log) decides whether they are archived instead.
- Batches are shared like recipes, with no user column (ADR 0014).

## Alternatives considered

- **Copying the ingredient lines into a `batch_ingredient` table**: a second copy of the recipe's lines to keep in step with the recipe's schema, for lines that never change once cooked. Nothing needs them yet; per-cook line adjustments can add them later.
- **Computing nutrition from the live recipe when read**: editing the recipe, re-matching a line or a food update would silently change past batches and everything that points at them.
- **Storing values per portion**: changing the number of portions later would mean recomputing every value instead of one column.

## Consequences

- Past batches never change when recipes or foods change; no feature has to recompute or version them.
- A batch shows the recipe's current name and lines, which can differ from what was cooked if the recipe was edited afterwards. The nutrition values stay as cooked.
- Batches always resolve their recipe, which is never deleted (ADR 0010), archived or not.
- Per-portion values are computed from the stored totals and `portions` wherever they are shown.
- Before anything references a batch, that feature must decide on deleting versus archiving batches, and record it in a new ADR that supersedes this one if delete is no longer allowed.
- Adjusting individual lines for one cook, or a shopping list, needs a schema change; `made_servings` is kept so such features know what was cooked.
