# 0010 – Recipes are archived, never deleted; ingredients keep their text with an optional food match

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

A recipe is a template: a name, servings, ingredients and steps. Cooking never changes it. Later features will point at recipes: batches (one actual cook), the meal plan and the daily log. A logged day must still show what was eaten years later, as with foods (ADR 0006).

Recipes will mostly be imported from Swedish recipe sites or pasted text, where an LLM maps each ingredient line to a food. Many lines don't matter for nutrition ("salt efter smak", "peppar"), some can't be matched, and the quantity is often in a unit without a known weight ("1 burk", "2 krm"). The recipe database in https://github.com/klambycom/recipes/pull/12 had to decide how recipes leave the app and what an ingredient must contain before anything points at them.

## Decision

We store recipes in `recipe`, `recipe_ingredient` and `recipe_step` (`crates/db/migrations/0004_recipe.sql`):

- Recipes are never deleted. Archiving sets `archived_at` (a UTC instant), and restoring clears it. An archived recipe keeps its row, its ingredients and its steps, and can still be read and updated. Lists of recipes to choose from leave out archived recipes; lookups of a recipe by id don't.
- The child tables have no `ON DELETE CASCADE`. Replacing a recipe's ingredients and steps deletes and re-inserts its own child rows.
- Each ingredient has a required `text`, the line as written, with the quantity and unit inside it ("1 burk krossade tomater"). The match to a food is optional: `food_id` and `grams` are either both set or both `NULL`, enforced by a `CHECK`. Unmatched ingredients don't count towards the recipe's nutrition, and the nutrition totals report how many there are.
- Ingredients point at a food's internal `id` (ADR 0006), and the food is resolved even if it is removed.

## Alternatives considered

- **Hard delete**: breaks references from batches, plans and logs, or forces cascading deletes that lose history.
- **A strict model where every ingredient has a food and grams**: import and the user would have to match every line, including lines that don't matter for nutrition, and lines that can't be matched would be lost or block saving the recipe.

## Consequences

- History is kept forever: batches, plans and logs can keep pointing at a recipe after it is archived. The tables only grow, which stays small for a personal app.
- Queries that offer recipes to choose from must filter out archived recipes; queries that resolve existing references must not.
- A recipe's nutrition can be incomplete. Features that show it must show the number of unmatched ingredients.
- Quantities and units are text only. Structured quantities need a schema change later, when foods get units with weights.
- The original line is always kept, so an ingredient can be matched again later without losing what the recipe said.
