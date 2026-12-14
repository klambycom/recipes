# Loads `.env` (see `.env.example`), so `just run` picks up the app's settings.
set dotenv-load

# Every recipe checks queries against the committed `.sqlx/` data, like CI, so
# switching recipes doesn't rebuild with a different setting. `cargo sqlx
# prepare` turns this off for its own build.
export SQLX_OFFLINE := "true"

# Scratch database for `cargo sqlx prepare`, recreated on every use. It is not
# the dev database in `./data/`. The paths are relative to the workspace root,
# where just runs recipes and cargo runs the query macros.
scratch_dir := "target/sqlx-scratch"
scratch_url := "sqlite:" + scratch_dir / "scratch.db"

sqlx_cli_install := "cargo install sqlx-cli --version ^0.9 --no-default-features --features sqlite"

default:
    @just --list

# Run the app (defaults: http://127.0.0.1:8080, database in ./data/)
run:
    cargo run -p recipe-web --bin recipe-app

# Watch with bacon; pass a job name, e.g. `just watch clippy-all`
watch *args:
    bacon {{ args }}

# Run all tests
test:
    cargo test --workspace

# Run the CI checks: formatting, Clippy and the `.sqlx/` offline data
lint: _scratch-db
    cargo fmt --check
    cargo clippy --workspace --all-targets -- -D warnings
    DATABASE_URL='{{ scratch_url }}' cargo sqlx prepare --workspace --check

# Format the code
fmt:
    cargo fmt

# Regenerate the `.sqlx/` offline query data (commit the result)
prepare: _scratch-db
    DATABASE_URL='{{ scratch_url }}' cargo sqlx prepare --workspace

# Fetch Livsmedelsverket's food database into the committed snapshot (takes about 10 minutes)
fetch-foods:
    cargo run -p recipe-livsmedelsverket -- crates/db/data/livsmedelsverket.csv

# Build the container image as recipe-app:dev
image:
    docker build -t recipe-app:dev .

# Create a fresh scratch database and apply the migrations.
_scratch-db: _sqlx-cli
    #!/usr/bin/env bash
    set -euo pipefail
    export DATABASE_URL='{{ scratch_url }}'
    rm -rf '{{ scratch_dir }}'
    mkdir -p '{{ scratch_dir }}'
    if ! cargo sqlx database create; then
        echo "error: could not create the scratch database ${DATABASE_URL}." >&2
        echo "If sqlx-cli was installed without the sqlite feature, reinstall it with: {{ sqlx_cli_install }}" >&2
        exit 1
    fi
    cargo sqlx migrate run --source crates/db/migrations

# sqlx-cli must match the sqlx version in Cargo.toml (0.9).
_sqlx-cli:
    #!/usr/bin/env bash
    set -euo pipefail
    if ! version=$(cargo sqlx --version 2>/dev/null); then
        echo "error: sqlx-cli is not installed (\`cargo sqlx\` not found)." >&2
        echo "Install it with: {{ sqlx_cli_install }}" >&2
        exit 1
    fi
    case "$version" in
        *" 0.9."*) ;;
        *)
            echo "error: found ${version}, but this project needs sqlx-cli 0.9.x to match sqlx 0.9." >&2
            echo "Install it with: {{ sqlx_cli_install }}" >&2
            exit 1
            ;;
    esac
