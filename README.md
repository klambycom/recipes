# Recipe App

A web app for recipes, meal planning and food logging, with a calorie target that adapts to the real weight trend. It has one user and no login, and runs on the home network in k3s. It is built with Rust (Axum), server-rendered pages with htmx, and SQLite. See [`docs/recipe-app.md`](docs/recipe-app.md) for the full plan.

For commit, branch and pull request conventions, see [`AGENTS.md`](AGENTS.md).

## Local development

### Tools

- Rust: the toolchain is pinned in [`rust-toolchain.toml`](rust-toolchain.toml), and rustup installs it on first use.
- [`just`](https://github.com/casey/just): `cargo install just` or `brew install just`.
- [`bacon`](https://github.com/Canop/bacon), for `just watch`: `cargo install --locked bacon`.
- sqlx-cli 0.9.x, for `just prepare` and `just lint`. It must match sqlx 0.9 and needs the `sqlite` feature:

  ```sh
  cargo install sqlx-cli --version ^0.9 --no-default-features --features sqlite
  ```

### Running

```sh
just run
```

This serves the app on <http://127.0.0.1:8080> and keeps the database in `./data/recipe.db`, creating it if it's missing. To reach the app from a phone on the same network, set `LISTEN_ADDR=0.0.0.0:8080` in `.env`.

### Recipes

| Recipe | What it does |
| --- | --- |
| `just run` | Run the app |
| `just watch [job]` | Watch with bacon, for example `just watch clippy-all` |
| `just test` | Run all tests |
| `just lint` | The CI checks: `cargo fmt --check`, Clippy with `-D warnings`, and `cargo sqlx prepare --check` |
| `just fmt` | Format the code |
| `just prepare` | Regenerate the `.sqlx/` offline query data |
| `just image` | Build the container image locally as `recipe-app:dev` |

Run `just` on its own to list them.

### Queries and `.sqlx/`

Queries are checked at compile time against the offline data in `.sqlx/`, which is committed. Every `just` recipe sets `SQLX_OFFLINE=true`, so it builds against `.sqlx/` like CI and the Docker build do. Only `lint` and `prepare` need a database, which they create themselves.

- After changing a query or a migration, run `just prepare` and commit the changes in `.sqlx/`. CI fails if you forget.
- `just prepare` and `just lint` create a scratch database under `target/sqlx-scratch/`, apply the migrations and pass its URL to `cargo sqlx` themselves. They never touch the dev database in `./data/`.
- Don't set `DATABASE_URL` in `.env`. When it's set, plain `cargo` and editor tooling check queries against that database instead of `.sqlx/`, and fail if it's missing or its migrations are out of date.

Set `SQLX_OFFLINE=true` for rust-analyzer as well. Otherwise the editor and `just` build with different settings and rebuild each other's `recipe-db`. In VS Code:

```json
{
  "rust-analyzer.cargo.extraEnv": { "SQLX_OFFLINE": "true" }
}
```

### Migrations

Migrations live in [`crates/db/migrations/`](crates/db/migrations/), are embedded in the binary, and run at startup. If one fails, the app exits without serving. They only go forward: there are no down migrations, and a rollback means restoring from backup.

### Configuration

The app is configured with environment variables only. Copy [`.env.example`](.env.example) to `.env` for local overrides; `just` loads it.

| Variable | Local default | Image default |
| --- | --- | --- |
| `LISTEN_ADDR` | `127.0.0.1:8080` | `0.0.0.0:8080` |
| `DATABASE_PATH` | `./data/recipe.db` | `/data/recipe.db` |
| `LOG_FORMAT` (`text` or `json`) | `text` | `json` |

An invalid value stops startup with a message naming the variable. The database file and its directory are created if they're missing; if that fails (for example because `/data` isn't writable), the app exits with the path and the OS error.

### Vendored assets

htmx and Pico CSS are vendored into [`crates/web/static/`](crates/web/static/) and embedded in the binary; there is no CDN or Node build. Their versions, sources and checksums are recorded in [`crates/web/static/VENDORED.md`](crates/web/static/VENDORED.md).

## CI

[`ci.yml`](.github/workflows/ci.yml) runs `just lint` and `just test` on every pull request and every push to `main`. [`pr-title.yml`](.github/workflows/pr-title.yml) checks that pull request titles follow Conventional Commits; see [`AGENTS.md`](AGENTS.md).

## Container image

[`image.yml`](.github/workflows/image.yml) builds a development image for `linux/amd64` and pushes it to `ghcr.io/<owner>/recipe-app` (the owner lowercased). It only runs when started by hand with "Run workflow".

- It can only be dispatched from GitHub once the workflow file is on `main`.
- Every run is tagged `sha-<short sha>`. Only runs on `main` also get the `main` tag. This is enforced by the workflow file, not by GitHub: a branch that edits `image.yml` could still push `main`.
- The image is pushed with the workflow's `GITHUB_TOKEN`. If a `recipe-app` package was ever pushed by hand before being linked to the repo, `GITHUB_TOKEN` can't push to it until the repository is added under "Manage Actions access" in the package settings, with the **Write** role.
- The package starts private and stays private until you change its visibility in the package settings, even if the repo is made public. A public package can't be made private again.

There are no releases, version tags or `latest` tag yet.

### Image contract

What the homelab Helm chart can rely on:

| | |
| --- | --- |
| Port | `8080` (`LISTEN_ADDR=0.0.0.0:8080`) |
| Data | `DATABASE_PATH=/data/recipe.db`; mount a Longhorn PVC at `/data`, writable by UID 65532 (`fsGroup: 65532`) |
| User | Runs as UID/GID 65532 (distroless `nonroot`, no shell), so `runAsNonRoot` works |
| Probes | `GET /healthz` returns 200 when the database is reachable, 503 otherwise |
| Logs | JSON to stdout (`LOG_FORMAT=json` is the image default) |
| Replicas | Exactly 1, with strategy `Recreate` (SQLite on a single volume) |
| Shutdown | Graceful on SIGTERM: in-flight requests finish |
| Pull | Private GHCR package: needs an `imagePullSecret` with a GitHub token that has `read:packages` |
| Tags | Pin a `sha-` tag in the Helm values, never `main` |
