# Architecture decision records

Decisions that are hard to reverse, constrain future work, or reject an alternative that is likely to come up again. See "Architecture decisions" in [AGENTS.md](../../AGENTS.md).

| #    | Decision | Status   | Date       |
| ---- | -------- | -------- | ---------- |
| 0001 | [Cargo workspace with a pure domain crate](0001-cargo-workspace-with-pure-domain.md) | Accepted | 2026-12-12 |
| 0002 | [Server-rendered UI with Axum, askama and htmx](0002-server-rendered-ui-with-htmx.md) | Accepted | 2026-12-12 |
| 0003 | [SQLite through sqlx](0003-sqlite-with-sqlx.md) | Accepted | 2026-12-12 |
| 0004 | [`jiff` with bundled time-zone data and `Europe/Stockholm`](0004-jiff-with-stockholm-time-zone.md) | Accepted | 2026-12-12 |
| 0005 | [Releases from Git tags with release-drafter](0005-releases-from-git-tags.md) | Accepted | 2026-12-13 |
| 0006 | [Food identity: internal id, unique source id, never deleted](0006-food-identity.md) | Accepted | 2026-12-13 |
| 0007 | [Reference data as an embedded snapshot, loaded at startup](0007-reference-data-as-embedded-snapshot.md) | Accepted | 2026-12-13 |
| 0008 | [Public repository under MIT](0008-public-repository-under-mit.md) | Accepted | 2026-12-13 |
| 0009 | [Food search with an FTS5 trigram index](0009-food-search-with-fts5-trigram.md) | Accepted | 2026-12-14 |
| 0010 | [Recipes are archived, never deleted; ingredients keep their text with an optional food match](0010-recipes-archived-ingredients-text-first.md) | Accepted | 2026-12-14 |
| 0011 | [Food units are user data in their own table; matched lines store only grams](0011-food-units-user-data-grams-only.md) | Accepted | 2026-12-15 |
| 0012 | [Recipe images are stored as BLOBs in SQLite](0012-recipe-images-in-sqlite.md) | Accepted | 2026-12-17 |
| 0013 | [Thumbnails are resized on request, not stored](0013-thumbnails-resized-on-request.md) | Accepted | 2026-12-18 |
| 0014 | [Authentication through Authelia forward auth; recipes and foods are shared](0014-authelia-forward-auth-shared-data.md) | Accepted | 2026-12-20 |
| 0015 | [CSRF protection with Fetch Metadata and Origin checks, no tokens](0015-csrf-fetch-metadata-no-tokens.md) | Accepted | 2026-12-20 |
| 0016 | [Outbound fetches refuse non-public addresses, checked in the resolver](0016-outbound-fetches-refuse-non-public-addresses.md) | Accepted | 2026-12-20 |
| 0017 | [A batch stores its own nutrition totals, not the recipe's lines](0017-batch-stores-its-own-nutrition-totals.md) | Accepted | 2026-12-22 |
| 0018 | [Body measurements: one entry per user and day, weight and waist in one row](0018-measurements-one-entry-per-user-and-day.md) | Accepted | 2026-12-22 |
| 0019 | [Daily log entries copy their values; foods and quick estimates in one table, per user, day and slot](0019-log-entries-copy-values-one-table.md) | Accepted | 2026-12-27 |
| 0020 | [Step text is a Markdown inline subset, rendered by an allow-list writer; raw HTML is never passed through](0020-step-text-markdown-inline-subset.md) | Accepted | 2026-12-28 |
