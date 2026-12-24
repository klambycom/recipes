# 0018 – Body measurements: one entry per user and day, weight and waist in one row

- **Status:** Accepted
- **Date:** 2026-12-22

## Context

The weight log lets each signed-in user record their body weight and waist measurement and see their own history. It is the first per-user data in the app: ADR 0014 keys such data by the Authelia username, with no `user` table. The later weight trend and adaptive calorie target are computed from these values and count local calendar days (ADR 0004). Weight and waist are often measured on different days, so either one has to be loggable and editable on its own. The weight log was added in https://github.com/klambycom/recipes/pull/33.

## Decision

We store body measurements in one `measurement` table (`crates/db/migrations/0009_measurement.sql`):

- **One entry per user and day.** `measured_on` is a calendar date stored as `YYYY-MM-DD` (ADR 0004), with `UNIQUE (username, measured_on)`. Logging on a day that already has an entry is refused with the existing entry's id (`check_date` in `crates/db/src/measurement.rs` returns `Error::DuplicateMeasurementDate`), so the user edits that entry instead. Nothing is merged or overwritten.
- **Weight and waist in one row.** `weight_kg` and `waist_cm` are each nullable, and a `CHECK` requires at least one. `Measurement::new` in `crates/domain/src/measurement.rs` enforces the same rule, rounds both to one decimal, and checks the ranges (20–400 kg, 30–300 cm).
- **Keyed by username.** A `username TEXT NOT NULL` column holds `CurrentUser::username`. Every query in `crates/db/src/measurement.rs` filters on it, and another user's entry is reported as not found, the same as an unknown id.
- **Hard delete.** Nothing references a measurement, so an entry is deleted outright.
- **The source for later features.** The weight trend and the calorie target read this table rather than keeping their own copy of the values.

## Alternatives considered

- **Entries with a timestamp, several a day**: the trend and target work per calendar day, so several weigh-ins a day would have to be reduced to one anyway, and the rule for which one counts (first, last, mean) would live in every reader.
- **Separate `weigh_in` and `waist_measurement` tables**: two tables with the same date, user and uniqueness rules, two sets of queries, and two forms or a form that writes to both. One row with two nullable values keeps one entry per day for the user to see and edit.

## Consequences

- A day has at most one weight and one waist per user. A reader never has to pick between entries on the same day.
- Either value can be missing on any day. The history, the trend and the target must skip days without the value they need rather than treat them as zero.
- Adding another body measurement (such as hip or body fat) is a new nullable column, and the at-least-one `CHECK` and `Measurement::new` must include it.
- Renaming a user in Authelia detaches their measurements (ADR 0014).
- Times of day, or more than one entry a day, need a schema change and a new ADR that supersedes this one.
