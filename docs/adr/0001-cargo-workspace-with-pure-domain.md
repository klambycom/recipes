# 0001 – Cargo workspace with a pure domain crate

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

The app needs pure domain logic (recipes, nutrition, the adaptive calorie target) next to code that does IO: SQLite access, the web server, and later an LLM client and a recipe importer. If they share one crate, nothing stops domain code from reaching into the database or HTTP, and every change rebuilds everything. The project setup in https://github.com/klambycom/recipes/pull/3 had to pick a structure before any features existed.

## Decision

We use a virtual Cargo workspace (`Cargo.toml` at the root, no root package) with the crates under `crates/`:

- `recipe-domain` (`crates/domain/`): pure types and calculations, with no IO and no dependencies.
- `recipe-db` (`crates/db/`): SQLite access and migrations.
- `recipe-web` (`crates/web/`): the Axum server, templates and static files, built as the `recipe-app` binary.

`recipe-db` and `recipe-web` are meant to depend on `recipe-domain`, never the reverse. No crate depends on it yet: it only holds a placeholder until the first feature adds domain types.

Dependency versions live in `[workspace.dependencies]`, lints in `[workspace.lints]`, and the package metadata (version, edition, `rust-version`, `publish`) in `[workspace.package]`. Every crate inherits them.

## Alternatives considered

- **A single crate with modules**: simpler to start, but module boundaries aren't enforced by the compiler, so IO could leak into the domain logic unnoticed, and any change rebuilds the whole app.

## Consequences

- The compiler enforces that `recipe-domain` stays free of IO: it can only use what its own `Cargo.toml` allows.
- New IO-bound code goes in its own crate, never in `recipe-domain`. For example, the planned LLM client and recipe importer each get a crate when a plan needs them.
- Dependencies, lints and metadata are changed once at the workspace root, not per crate.
- Adding a crate costs a `Cargo.toml` that inherits the workspace settings.
