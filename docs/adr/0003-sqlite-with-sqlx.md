# 0003 – SQLite through sqlx

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

The app has a small number of users and low write load, and runs as a single container in a home k3s cluster, with its data on a Longhorn volume that is backed up. It needs a relational database with full-text search later, but no database server to run and upgrade. The project setup in https://github.com/klambycom/recipes/pull/3 had to choose the database, how queries are written, and how the schema changes.

## Decision

We use SQLite, compiled into the binary (sqlx's `sqlite-bundled` feature), with the database in one file on a volume (`DATABASE_PATH`, `/data/recipe.db` in the image).

We access it through [sqlx](https://github.com/launchbadge/sqlx) 0.9, with queries checked at compile time by its macros. The offline query data in `.sqlx/` is committed, so builds (including the Docker build, with `SQLX_OFFLINE=true`) need no database.

Every connection sets `journal_mode=WAL`, `foreign_keys=ON`, a 5 second busy timeout and `synchronous=NORMAL` (`crates/db/src/lib.rs`).

Migrations live in `crates/db/migrations/`, are embedded with `sqlx::migrate!`, and run at startup; if one fails, the app exits without serving. Migrations only go forward: there are no down migrations, and a rollback means restoring a backup.

## Alternatives considered

- **Postgres**: another service to run, upgrade and back up, for a small number of users and low write load.
- **An ORM, or only runtime-checked queries**: an ORM hides the SQL that SQLite features such as FTS5 need; runtime-only queries find mistakes in production instead of at build time.
- **Down migrations**: rarely tested, and they can't restore deleted data. Restoring the backup is the reliable rollback.

## Consequences

- The app runs as exactly one replica, with deployment strategy `Recreate`, because SQLite on a single volume can't be shared between pods. This is part of the image contract in the README.
- Changing a query or a migration means running `just prepare` and committing `.sqlx/`. CI checks it with `cargo sqlx prepare --check` (in `just lint`).
- sqlx-cli must match the sqlx version (0.9.x, with the `sqlite` feature); `just` checks this.
- A migration must be safe to run on startup against the live database, and a bad one is fixed with a new migration or a restored backup.
