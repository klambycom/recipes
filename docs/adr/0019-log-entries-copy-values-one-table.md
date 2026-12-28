# 0019 – Daily log entries copy their values; foods and quick estimates in one table, per user, day and slot

- **Status:** Accepted
- **Date:** 2026-12-27

## Context

The daily log lets each signed-in user record what they ate, per calendar day and meal slot, and see the day's calories and protein. Its entries are the intake data that the later goal, calorie target and trend read. An entry is either a food by amount and unit, or a quick estimate: a label with kcal and protein for something that isn't in the food database. Foods change after they are logged: Livsmedelsverket updates a food in place, manual foods are edited, foods are removed, and food units are renamed, re-weighed or deleted (ADR 0006, ADR 0011). A logged day must still show what was eaten. The daily log was added in https://github.com/klambycom/recipes/pull/42.

## Decision

We store every entry as a row in one `log_entry` table (`crates/db/migrations/0010_log_entry.sql`):

- **Values are copied when saved.** Each entry stores its name and its total `kcal` and `protein_g`. A food entry also stores `carbs_g` and `fat_g`, the `food_id`, the amount and unit name as typed, and the grams. Reading an entry never reads the food's current values.
- **Edits scale the copy.** `update_food_entry` (`crates/db/src/log.rs`) scales the stored values by new grams ÷ stored grams with `scale_values`, in one `BEGIN IMMEDIATE` transaction, rather than computing them again from the food.
- **The unit is stored by name.** A food unit is stored as its name, and `g`, `hg` and `kg` as is, so later changes to the food's units don't change the entry.
- **Both kinds in one table.** A food entry has `food_id`, `amount`, `unit`, `grams`, `carbs_g` and `fat_g`; a quick estimate has none of them. A table `CHECK` requires all or none.
- **Per user, day and slot.** A `username TEXT NOT NULL` column holds `CurrentUser::username` (ADR 0014), and every query in `crates/db/src/log.rs` filters on it; another user's entry is reported as not found, the same as an unknown id. `eaten_on` is a calendar date as `YYYY-MM-DD` (ADR 0004), and `slot` is one of `breakfast`, `lunch`, `dinner` and `snack`, enforced by a `CHECK`. A day can have any number of entries, listed in `id` order.
- **Hard delete.** Nothing references an entry, so it is deleted outright.

## Alternatives considered

- **Reading the live food values when an entry is shown**: a sync, an edit of a manual food or a changed unit weight would silently change past days and everything computed from them.
- **A table per kind (`food_log_entry` and `quick_estimate`)**: every day page and every later reader (target, trend) would have to query both and merge them in order, for kinds that share the user, date, slot, name, kcal and protein.
- **Storing the food unit by its id**: a renamed or deleted unit would change or break the entry.

## Consequences

- Past days never change when foods or their units change; no reader has to recompute or version them.
- The target and trend read kcal and protein from `log_entry` alone, without joining `food`. Carbs and fat exist only for food entries, so a reader of those must skip quick estimates rather than treat them as zero.
- An entry keeps the food's name as it was when logged; `food_id` is kept for editing and later features, and resolves forever because foods are never deleted (ADR 0006).
- A new entry kind (such as a batch portion) is a new set of nullable columns and an extended kind `CHECK`, or a new ADR that supersedes this one. Before entries point at batches, the delete-versus-archive question in ADR 0017 must be decided.
- Renaming a user in Authelia detaches their log (ADR 0014).
