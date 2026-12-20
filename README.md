# Recipe App

A self-hosted web app for recipes, meal planning and food logging, with a calorie target that adapts to the real weight trend. It is built with Rust (Axum), server-rendered pages with htmx, and SQLite. See [`docs/recipe-app.md`](docs/recipe-app.md) for the early brainstorm behind the app.

For commit, branch and pull request conventions, see [`AGENTS.md`](AGENTS.md).

Personal project; issues welcome, pull requests not expected.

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
cp .env.example .env
just run
```

Copy [`.env.example`](.env.example) to `.env` first: it sets `AUTH_DISABLED=true`, which turns login off for local use. Without it the app expects to run behind Authelia, and every page is a 401 (see [Authentication](#authentication)).

`just run` serves the app on <http://127.0.0.1:8080> and keeps the database in `./data/recipe.db`, creating it if it's missing. To reach the app from a phone on the same network, set `LISTEN_ADDR=0.0.0.0:8080` in `.env`.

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
| `just fetch-foods` | Fetch Livsmedelsverket's food database into `crates/db/data/livsmedelsverket.csv` (needs internet, about 10 minutes) |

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

The app is configured with environment variables only. `just` loads `.env`, which you copy from [`.env.example`](.env.example) (see [Running](#running)).

| Variable | Local default | Image default |
| --- | --- | --- |
| `LISTEN_ADDR` | `127.0.0.1:8080` | `0.0.0.0:8080` |
| `DATABASE_PATH` | `./data/recipe.db` | `/data/recipe.db` |
| `LOG_FORMAT` (`text` or `json`) | `text` | `json` |
| `AUTH_DISABLED` (`true` or `false`) | `false` (`.env.example` sets `true`) | `false` |
| `AUTH_LOGOUT_URL` (an `http://` or `https://` URL with a host) | Unset | Unset |

An invalid value stops startup with a message naming the variable. An empty value is invalid, not the same as unset. The database file and its directory are created if they're missing; if that fails (for example because `/data` isn't writable), the app exits with the path and the OS error.

### Vendored assets

htmx and Pico CSS are vendored into [`crates/web/static/`](crates/web/static/) and embedded in the binary; there is no CDN or Node build. Their versions, sources and checksums are recorded in [`crates/web/static/VENDORED.md`](crates/web/static/VENDORED.md).

Dependabot doesn't cover these files, so they're updated by hand as `VENDORED.md` describes.

## Authentication

The app has no login of its own. In the homelab it runs behind Traefik's `forwardAuth` middleware with Authelia, and reads the signed-in user from the `Remote-User` and `Remote-Name` headers. All signed-in users share the same recipes and foods. With `AUTH_DISABLED=true`, login is off and every request runs as the single user `local`. See [`docs/authentication.md`](docs/authentication.md).

## CI

[`ci.yml`](.github/workflows/ci.yml) runs `just lint` and `just test` on every pull request and every push to `main`. [`pr-title.yml`](.github/workflows/pr-title.yml) checks that pull request titles follow Conventional Commits; see [`AGENTS.md`](AGENTS.md).

## Container image

[`image.yml`](.github/workflows/image.yml) builds the image for `linux/amd64` and pushes it to `ghcr.io/<owner>/recipe-app` (the owner lowercased). It runs when started by hand with "Run workflow", which builds a development image, and when a release is published (see [Releasing](#releasing)).

- It can only be dispatched from GitHub once the workflow file is on `main`.
- Runs started by hand are tagged `sha-<short sha>`. Only runs on `main` also get the `main` tag. This is enforced by the workflow file, not by GitHub: a branch that edits `image.yml` could still push `main`.
- Release runs are tagged with the version (`0.2.0`) and `latest`. Runs started by hand never move `latest`.
- The page footer and the startup log show the version: `0.2.0` in a release image, `sha-<short sha>` in an image started by hand (the same as its tag), and `dev` in local builds, including `just image`.
- The image is pushed with the workflow's `GITHUB_TOKEN`. If a `recipe-app` package was ever pushed by hand before being linked to the repo, `GITHUB_TOKEN` can't push to it until the repository is added under "Manage Actions access" in the package settings, with the **Write** role.
- The package is public; it was made public in the package settings together with the repository. A public package can't be made private again.

What the homelab Helm chart can rely on (port, volume, probes and so on), and the requirement that the pod is reachable only through the forward-auth proxy, are in [`docs/deployment.md`](docs/deployment.md).

## Releasing

Releases are GitHub Releases, drafted by [release-drafter](https://github.com/release-drafter/release-drafter) from the PR titles. There are no version bump commits: `Cargo.toml` stays at `0.0.0`, and the version comes from the Git tag, which the image build passes in as `APP_VERSION`.

1. Merge PRs into `main`. On every push to `main`, [`release-drafter.yml`](.github/workflows/release-drafter.yml) updates a draft release with the merged PRs and the next version.
2. Open the draft under Releases on GitHub. Wait for the Release Drafter run of the last merge to finish first: publishing tags the tip of `main`, so a merge the draft hasn't picked up yet would be released without being in the notes or the version. Edit the notes or the tag if needed, just before publishing. The image version comes from the tag, not the release name.
3. Click **Publish release**. This creates the tag (`v0.2.0`) and starts [`image.yml`](.github/workflows/image.yml), which pushes the image tags `0.2.0` and `latest`.

### Versions and release notes

- The next version follows from the PR titles since the last release, and the highest bump wins: a breaking change (`!`) is a major bump, `feat` a minor bump, and everything else a patch bump.
- The Git tag and the release name have a `v` (`v0.2.0`). The image tags and the footer don't (`0.2.0`).
- The notes list every PR with its title and number, in sections by type: 🚀 Features (`feat`), 🐛 Bug fixes (`fix`), ⚡ Performance (`perf`) and 🧰 Maintenance (the other types, collapsed). A PR whose title matches no section is still listed, at the top without a heading.
- The config is in [`.github/release-drafter.yml`](.github/release-drafter.yml).

Only plain releases from `main` are built. The image workflow fails before building, and pushes nothing, when:

- the tagged commit isn't on `main`
- the release is marked as a prerelease
- the tag, without a leading `v`, isn't plain `X.Y.Z`, for example `release-1`, `v0.2.0-rc.1`, or `v01.2.0` (leading zeros)

### When a release build fails

- **The build failed for another reason than the code** (a flaky runner, a registry error): the release and its tag already exist. Re-run the failed run from the Actions tab.
- **The code is broken**: delete the release and its tag, fix the code in a PR, and publish again.

Re-running the image workflow for an older release, or republishing one, moves `latest` back to that release.

## License

The code is licensed under the MIT license; see [`LICENSE`](LICENSE).

- The food data is © Livsmedelsverket and licensed under CC BY 4.0; see [`crates/db/data/README.md`](crates/db/data/README.md).
- The vendored assets keep their own licenses (Pico CSS: MIT, htmx: 0BSD); see [`crates/web/static/VENDORED.md`](crates/web/static/VENDORED.md).
