# 0020 – Step text is a Markdown inline subset, rendered by an allow-list writer; raw HTML is never passed through

- **Status:** Accepted
- **Date:** 2026-12-28

## Context

A recipe step was shown as escaped plain text, so there was no way to stress a warning ("**don't** let it boil") or link to a sub-recipe or a source. Each step is one line in the recipe form (`crates/web/src/recipe_form.rs`), and a line starting with `# ` already means a section. Steps are stored as typed, apart from trimming and removing leading list markers and step numbers, and imported steps arrive as text with their HTML tags removed (`crates/import/src/parse.rs`). Whatever format the stored text uses, every existing and future step is read in it, so changing the format later means converting data. Markdown in steps was added in https://github.com/klambycom/recipes/pull/43.

## Decision

We read step text as a subset of inline Markdown and render it on the recipe page with `step_html` in `crates/web/src/markdown.rs`:

- **The subset.** Bold, italic (`*` and `_`), inline code and links (`[text](url)` and `<https://…>`). A step that parses to anything else — a block (heading, quote, rule, list), an image, or no paragraph at all — is shown as the escaped original text, so a step never disappears.
- **Parser and writer.** `pulldown-cmark` (no default features, no extensions) parses the step, and our own writer emits only `<strong>`, `<em>`, `<code>` and `<a>`, escaping all text with the same numeric entities as askama. The template shows the result with `|safe`.
- **No raw HTML.** Inline and block HTML in a step is shown escaped, as written. It is never passed through.
- **Link targets.** Only `http://`, `https://` and app paths that start with a single `/` (not `//` or `/\`) become links, and never a target with a control character. The check runs on the decoded URL. Other targets show only the link text. External links get `target="_blank" rel="noopener noreferrer"`; app links open in the same tab.
- **Steps only.** Ingredients, the description and section names stay plain text.
- **No migration.** Existing and imported text is read as Markdown as is.

## Alternatives considered

- **HTML in steps (sanitised)**: an HTML sanitiser is a larger attack surface than an allow-list writer, and typing tags in a one-line field is awkward. Imported steps already have their tags removed.
- **A rich-text editor**: needs a JavaScript editor vendored next to htmx (ADR 0002) and a stored format such as HTML or JSON, for three kinds of formatting.
- **Full Markdown**: a step is one line, `#` already means a section, and blocks such as lists and headings make no sense inside a numbered step.
- **A hand-written parser**: CommonMark's emphasis rules (`2*3*4`, `snake_case`, nesting) are subtle, and a parser of our own would get them wrong.

## Consequences

- Stored step text is Markdown. Leaving the format means converting every step, and so does widening the subset where it changes how existing text reads.
- Adding a construct (strikethrough, images, bare-URL autolinks) means adding it to the writer and its tests; anything not added keeps falling back to plain text.
- Entity references and backslash escapes are decoded: `&amp;` shows as `&`, and `\*` is the way to write a literal asterisk. A stray `*` or `_` in an existing step may now format text.
- Ingredient text stays plain, so `**` never reaches the food search in the matching editor.
- The edit form shows the raw Markdown; there is no preview.
