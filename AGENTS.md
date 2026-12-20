# AGENTS.md

Guidelines for AI agents and humans working in this repository.

## Commits & PRs

`main` is protected: every change goes through a pull request, and PRs are squash merged. The **PR title becomes the commit message on `main`**, so the title is what matters.

### PR titles

PR titles must follow [Conventional Commits](https://www.conventionalcommits.org/). CI checks this (`.github/workflows/pr-title.yml`).

```
<type>(<optional scope>): <subject>
```

| Type       | Use for                                  |
| ---------- | ---------------------------------------- |
| `feat`     | New user-facing behavior                 |
| `fix`      | A bug fix                                |
| `refactor` | A code change with no behavior change    |
| `perf`     | A performance improvement                |
| `test`     | Adding or changing tests only            |
| `docs`     | Documentation only                       |
| `build`    | Dependencies and build setup             |
| `ci`       | CI workflows                             |
| `chore`    | Everything else (config, cleanup)        |

- Write the subject in the imperative mood and in lowercase, without a trailing period: `feat(import): parse recipes from URL`.
- The scope is optional. Use it when the change belongs to a clear area of the app.
- Mark breaking changes with `!`: `feat(api)!: rename recipe endpoints`.

PR titles also decide the release notes and the next version (see "Releasing" in the [README](README.md#releasing)).

### Scope of a PR

- One logical change per PR. Choose the type that describes **why** the PR exists.
- A PR may include the tests, docs and small refactors that its main change needs.
- If the title needs "and" to describe two unrelated things, split the PR.
- Use `fix` for any bug fix, no matter which PR introduced the bug.

### Commits on branches

- Commits on a branch also follow Conventional Commits, the same as PR titles. They are squashed when the PR is merged, but one consistent style makes the PR easier to review.
- The PR description becomes the body of the squash commit. Explain what changed and why.

### Branch names

Name branches `<type>/<short-description>`, for example `feat/recipe-import` or `fix/empty-ingredient-list`.

## Architecture decisions

Decisions that outlive a single change are recorded as ADRs in [`docs/adr/`](docs/adr/README.md).

- Read the ADRs that cover the area you change. Don't contradict an accepted ADR. To reverse one, write a new ADR that supersedes it, and in the same PR set the old one's status to `Superseded by [NNNN](…)`.
- Write an ADR only when a decision is hard or costly to reverse, constrains future work, or rejects an alternative that someone would plausibly propose again. Names, formats, config values and the like don't need one.
- An accepted ADR is never edited, except for its status line.
- Write the ADR in the same PR as the change it records. Link PRs and issues, never local plans.

## The brainstorm document

`docs/recipe-app.md` is the brainstorm from the first planning session, kept as it was written. It doesn't describe the app and isn't a source of truth. Don't plan changes to it, and don't edit it unless the user asks.
