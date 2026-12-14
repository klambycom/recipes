# 0009 – Food search with an FTS5 trigram index

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

Several features need to find foods by name: a Foods page, food pickers in the daily log and recipes, and recipe import. The `food` table (ADR 0006) holds about 2,600 foods from Livsmedelsverket, with a Swedish `name` and an optional English `name_en`, and more sources will follow. The names are Swedish and often compound words ("Mellanfil", "Mjölkchoklad"), so a search has to match anywhere in a word, not just at its start. They contain `å ä ö`, which are separate letters in Swedish and are on the user's keyboard. SQLite's `LIKE` and `lower()` fold case for ASCII letters only.

## Decision

We search foods with an SQLite FTS5 index that uses the trigram tokenizer:

- `food_search` (`crates/db/migrations/0003_food_search.sql`) is an external-content table (`content='food'`, `content_rowid='id'`) over `name` and `name_en`, so the names are stored only in `food`.
- Triggers on `food` keep the index in step: after insert, after delete, and after an update of `name` or `name_en` that changes either of them. Writers of `food`, such as `sync_livsmedelsverket` and later sources, don't touch the index.
- The tokenizer folds case, also for non-ASCII letters (`case_sensitive 0`), and keeps diacritics, which is the trigram tokenizer's default: "ägg" finds "Ägg", but "mjol" doesn't find "Mjölk". The migration doesn't set `remove_diacritics`, because that option needs SQLite 3.45 or later.
- The index covers every food. Queries filter out removed foods (`removed_at IS NULL`), as ADR 0006 requires.
- SQL only finds the matches. Ranking is done in Rust (`recipe_domain::food::rank`), because it compares names case-insensitively, which SQLite can't do outside ASCII. FTS5's `bm25` ranks trigram matches poorly.

## Alternatives considered

- **`LIKE '%q%'` on `food`**: matches anywhere, but folds only ASCII case, so "ägg" wouldn't find "Ägg". It also scans the whole table.
- **FTS5 with the `unicode61` tokenizer and prefix queries**: matches only from the start of a word, so "fil" wouldn't find "Mellanfil".
- **Folding `å ä ö` to `a a o`**: gives false matches ("mjol" would find "Mjölk") for letters the user can type anyway.

## Consequences

- Searches match anywhere in a name, in any case, without a table scan, and new food sources are searchable without extra code.
- A search word must be at least 3 characters: trigrams can't match shorter words. Callers drop shorter words.
- The tokenizer folds all diacritics or none, so diacritics other than `å ä ö` also stay distinct: "creme" doesn't find "Crème fraiche". Only the same letter matches, in any case.
- Every insert and name change in `food` also writes the index, and `total_changes()` counts those writes too.
- The `sqlite3` CLI that ships with macOS refuses inserts, deletes and updates that set `name` or `name_en` in `food` with "unsafe use of virtual table", even when the names don't change, until `PRAGMA trusted_schema=ON` is run in the session. The app is not affected.
- Changing the tokenizer or its options means a migration that drops and recreates `food_search` and rebuilds it.
