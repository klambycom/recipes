# 0008 – Public repository under MIT

- **Status:** Accepted
- **Date:** 2026-12-13

## Context

The repository is private, and the included Actions minutes of the account are used up. Actions on standard GitHub-hosted runners are free in public repositories, and all four workflows run on `ubuntu-latest`. Making the repository public needs three things first: a license, since code without one is "all rights reserved"; a choice for the GHCR package `ghcr.io/klambycom/recipe-app`, which the docs assumed was private; and a safe trigger for `.github/workflows/pr-title.yml`, which used `pull_request_target`. Since 2026-12-02, GitHub blocks `pull_request_target` by default in public repositories ([changelog](https://github.blog/changelog/2026-11-02-pull_request_target-blocked-by-default-december-2/)). These were settled in https://github.com/klambycom/recipes/pull/9, which is merged before the repository is switched to public, so it is never public without a license.

## Decision

- **License:** the code is licensed under MIT (`LICENSE`, `license = "MIT"` in `[workspace.package]` of `Cargo.toml`, inherited by every crate with `license.workspace = true`). The food data stays © Livsmedelsverket under CC BY 4.0 (`crates/db/data/README.md`), and the vendored assets keep their own licenses (Pico CSS: MIT, htmx: 0BSD; `crates/web/static/VENDORED.md`).
- **Package:** we make the GHCR package public together with the repository, as a manual step right after the merge. The image holds only the binary, with the static assets and the food data embedded in it, and an empty `/data`; everything in it becomes public with the repository anyway, and the cluster then pulls it without an `imagePullSecret`.
- **PR title check:** `pr-title.yml` runs on `pull_request` instead of `pull_request_target`, with the same event types and `pull-requests: read`. The lead reason is GitHub's default blocking: on `pull_request_target` the check would stop running once the repository is public. Second, `pull_request_target` runs fork PRs in the base repository's context with its token and secrets; the workflow was safe only because it checks out no code, and a later edit could change that. The action only reads the PR title, which the read-only token of `pull_request` allows.

## Alternatives considered

- **Apache-2.0 or a copyleft license**: a personal project needs neither a patent grant nor copyleft; MIT is shorter and as common.
- **Keeping the package private**: the cluster would keep needing an `imagePullSecret` for an image whose contents are public anyway.
- **Keeping `pull_request_target`** (and allowing it again in the settings): it opts back into a trigger that GitHub blocks for a reason, for a check that doesn't need write access or secrets.

## Consequences

- Anyone may use, copy and change the code under MIT. Contributions are not expected: issues are welcome, pull requests are not (`README.md`).
- A public package can't be made private again. Nothing secret may go into the image; build secrets and configuration stay out of it.
- Workflows must work for fork PRs without secrets and with a read-only token. Don't add `pull_request_target`, and don't check out untrusted code in a workflow that has write access or secrets.
- A fork PR can change `pr-title.yml` itself, so the title check is a helper, not a guarantee; the title of a PR is still reviewed before the squash merge.
- Going back to a private repository would bring back the cost of Actions minutes and the need for an `imagePullSecret`, but not make the package private.
