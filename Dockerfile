# syntax=docker/dockerfile:1

# Builds the `recipe-app` image. CI builds it for linux/amd64 only.
#
# cargo-chef splits the build so the dependencies are compiled in their own
# layer, which is reused until Cargo.toml or Cargo.lock change. Queries are
# checked against the committed `.sqlx/` data, so no database is needed.

# Keep the Rust version in sync with rust-toolchain.toml. Bookworm matches the
# Debian 12 runtime image, so the binary links against the same glibc.
FROM rust:1.100.1-slim-bookworm AS chef
WORKDIR /app
# Installs the toolchain from rust-toolchain.toml, so a version mismatch with
# the base image still builds with the pinned toolchain.
COPY rust-toolchain.toml ./
RUN rustup toolchain install
RUN cargo install cargo-chef --locked --version 0.1.78

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
ENV SQLX_OFFLINE=true
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --locked --recipe-path recipe.json \
    --package recipe-web --bin recipe-app
COPY . .
# The version shown in the footer and startup log. Declared after the cook
# step, so a new version doesn't rebuild the dependencies. Unset gives `dev`.
ARG APP_VERSION
RUN cargo build --release --locked --package recipe-web --bin recipe-app \
    && mkdir /data

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=builder /app/target/release/recipe-app /usr/local/bin/recipe-app
# An empty /data owned by nonroot, so the app also runs without a mounted
# volume, and a new named volume mounted there is writable.
COPY --from=builder --chown=65532:65532 /data /data
ENV LISTEN_ADDR=0.0.0.0:8080 \
    DATABASE_PATH=/data/recipe.db \
    LOG_FORMAT=json
EXPOSE 8080
# Numeric, so Kubernetes can verify `runAsNonRoot`.
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/recipe-app"]
