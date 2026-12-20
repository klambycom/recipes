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

# Rebuild the touch icon and favicon.ico from crates/web/icons/ (commit the result; needs macOS, Google Chrome and python3)
icons:
    #!/usr/bin/env bash
    set -euo pipefail
    chrome="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
    icons=crates/web/icons
    static=crates/web/static
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT

    # Headless Chrome may lay out a page wider than its window, so each SVG
    # is drawn by an <img> of exactly 180×180 on a page with no margin.
    render() {
        cp "$1" "$tmp/source.svg"
        printf '%s\n' '<!doctype html><style>body { margin: 0 }</style><img src="source.svg" width="180" height="180" style="display: block">' > "$tmp/page.html"
        "$chrome" --headless --disable-gpu --hide-scrollbars --window-size=180,180 \
            "${@:3}" --screenshot="$2" "file://$tmp/page.html" 2>/dev/null
    }

    # Prints "WIDTHxHEIGHT ALPHA" for an image.
    describe() {
        sips -g pixelWidth -g pixelHeight -g hasAlpha "$1" \
            | awk '/pixelWidth/ { w = $2 } /pixelHeight/ { h = $2 } /hasAlpha/ { a = $2 } END { print w "x" h " " a }'
    }

    render "$icons/apple-touch-icon.svg" "$static/apple-touch-icon.png"
    render "$icons/favicon-ico.svg" "$tmp/favicon-180.png" --default-background-color=00000000
    sips -z 32 32 "$tmp/favicon-180.png" --out "$tmp/favicon-32.png" > /dev/null

    touch_icon=$(describe "$static/apple-touch-icon.png")
    case "$touch_icon" in
        "180x180 "*) ;;
        *) echo "error: apple-touch-icon.png is $touch_icon, expected 180x180" >&2; exit 1 ;;
    esac
    favicon=$(describe "$tmp/favicon-32.png")
    if [ "$favicon" != "32x32 yes" ]; then
        echo "error: the favicon PNG is $favicon, expected 32x32 with alpha" >&2
        exit 1
    fi

    # An ICO holding one PNG: ICONDIR (reserved 0, type 1, count 1), then one
    # ICONDIRENTRY (32×32, no palette, 1 plane, 32 bpp, size, offset 22).
    python3 - "$tmp/favicon-32.png" "$static/favicon.ico" <<'EOF'
    import struct, sys
    png = open(sys.argv[1], "rb").read()
    header = struct.pack("<HHH", 0, 1, 1)
    entry = struct.pack("<BBBBHHII", 32, 32, 0, 0, 1, 32, len(png), 22)
    open(sys.argv[2], "wb").write(header + entry + png)
    EOF
    echo "wrote $static/apple-touch-icon.png and $static/favicon.ico"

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
