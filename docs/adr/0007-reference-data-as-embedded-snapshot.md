# 0007 – Reference data as a committed snapshot, loaded at startup

- **Status:** Accepted
- **Date:** 2026-12-13

## Context

The app needs bulk reference data that it doesn't own: first Livsmedelsverket's food composition database (2,606 foods), and maybe others later, such as Fineli. Livsmedelsverket publishes it through a free API under CC BY 4.0, a few times a year at most. The app runs as a single container in a home k3s cluster and should work without internet access, and every release should have a known data version. The food database in https://github.com/klambycom/recipes/pull/8 had to decide how this data gets into the database.

## Decision

We commit each bulk dataset to the repository as a snapshot file, embed it in the binary, and load it into the database at startup:

- The snapshot is one CSV file per source under `crates/db/data/` (`livsmedelsverket.csv`), with one line per item, and an attribution README next to it. `recipe-db` owns the format (`SnapshotRow`), embeds the file with `include_str!` (`LIVSMEDELSVERKET_SNAPSHOT`) and validates it with `Snapshot::parse`.
- A separate tool that isn't part of the image (`crates/livsmedelsverket`, run by hand with `just fetch-foods`) fetches the source and writes the snapshot through `recipe-db`, after the same validation.
- At startup, after the migrations, the app syncs the snapshot (`sync_livsmedelsverket`, called from `crates/web/src/main.rs`) in one transaction. The `food_source` table stores the loaded version and a content hash. A snapshot is loaded when its version is newer, or the version is the same and the content differs; otherwise nothing is written. An older snapshot than the stored one is skipped with a warning. A failed load stops startup, like a failed migration (ADR 0003).

This covers bulk datasets that are loaded as a whole. Sources that are looked up one item at a time, such as Open Food Facts barcodes, save single items at runtime and are not covered by this decision.

## Alternatives considered

- **Fetching from the source at runtime**: needs internet access from the cluster, can fail at startup or while running, and tests would need a mocked API. The data version would depend on when the app happened to fetch.
- **SQL migrations with INSERTs**: every data update would be a new migration of deletes and inserts, thousands of lines that are hard to review, and data changes would be mixed with schema changes.
- **Livsmedelsverket's Excel download instead of the API**: undocumented, so it can change or disappear without notice.

## Consequences

- The app works offline, and the data version is part of each release: rolling back an image can't load older data over newer (it is skipped).
- Updating the data is a PR: run the fetch tool, review the CSV diff, and commit it. A release then loads it at the next startup.
- The binary and repository grow by the snapshot size (about 276 KB for Livsmedelsverket), and startup does one load after each data update (about 0.1 s for the current file), and a version check otherwise.
- A changed snapshot format or fetch tool reloads automatically through the content hash, without a migration.
- A new bulk source follows the same pattern: a snapshot file and its README in `crates/db/data/`, a parser and sync in `recipe-db`, a `FoodSource` variant, a fetch tool, and a call at startup.
- The snapshot must pass the same validation in the fetch tool and at startup; a broken file fails the test on the real file in CI before it can stop a deploy.
