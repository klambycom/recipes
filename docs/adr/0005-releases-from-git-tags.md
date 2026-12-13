# 0005 – Releases from Git tags with release-drafter

- **Status:** Accepted
- **Date:** 2026-12-13

## Context

A release should give a semver image tag on GHCR that a deployment can pin instead of a `sha-` tag, release notes listing the PRs that went into it, and the right version in the page footer and the startup log. `main` is protected and every change is a squash-merged PR with a Conventional Commit title (checked by `.github/workflows/pr-title.yml`), so a version bump can't be committed to `main` directly. Nothing is published to crates.io (`publish = false` in `Cargo.toml`). The release setup in https://github.com/klambycom/recipes/pull/5 had to choose where the version comes from and how a release is made.

## Decision

We release without version bump commits. The Git tag is the only source of the version.

- [release-drafter](https://github.com/release-drafter/release-drafter) v7.11.0 (`.github/workflows/release-drafter.yml`, on every push to `main`) keeps a draft GitHub Release up to date. It sorts the merged PRs into sections and resolves the next version from their Conventional Commit titles (`.github/release-drafter.yml`): a breaking change (`!`) is a major bump, `feat` a minor bump, and everything else a patch bump. No labels are needed.
- A human publishes the draft, which creates the tag `vX.Y.Z` and starts `.github/workflows/image.yml`.
- The image workflow builds only plain `X.Y.Z` releases of commits on `main`: it fails before building if the tagged commit isn't an ancestor of `origin/main`, if the release is a prerelease, or if the tag without its `v` isn't `X.Y.Z`. It pushes the image tags `X.Y.Z` and `latest`; `latest` moves only on releases.
- The version reaches the binary as the build argument `APP_VERSION` (`ARG APP_VERSION` in the `Dockerfile`), read at compile time with `option_env!` into `VERSION` in `crates/web/src/lib.rs`, which the footer and the startup log use. Release images get `X.Y.Z`, images built by hand get `sha-<7-character sha>`, and an unset or empty `APP_VERSION` gives `dev`.
- `[workspace.package].version` in `Cargo.toml` stays `0.0.0`, with a comment saying the released version comes from the tag.

## Alternatives considered

- **Manual bump PRs** (`chore(release): v0.2.0`, with a check that the tag matches `Cargo.toml`): one extra PR per release, and the typed version can drift from the one release-drafter resolves.
- **release-plz or release-please**: they open their release PRs with a token, and a PR opened with `GITHUB_TOKEN` doesn't trigger workflows, so the required checks never run on it. They would need a GitHub App or a personal access token.

## Consequences

- PR titles decide both the release notes and the next version. A wrong type in a title gives a wrong section or bump; fix it by editing the notes or the tag in the draft just before publishing; the next merge into `main` overwrites the draft.
- The version in `Cargo.toml` (and `Cargo.lock`) is meaningless. Don't read it for the app version, an image tag or a label; use `VERSION` in the code and the resolved version in workflows.
- Local builds, including `cargo run` and `just image`, report `dev`.
- The GitHub Releases are the changelog; there is no `CHANGELOG.md`.
- Changing the version source, for example to publish crates, means a new ADR that supersedes this one.
