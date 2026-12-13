# 0002 – Server-rendered UI with Axum, askama and htmx

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

The app has one user, runs on a home network, and is used from a laptop and a phone. Its pages are forms, lists and small interactive parts, such as logging food or checking the database. A separate frontend would mean a second language, a Node build and an API to keep in step with the server. The project setup in https://github.com/klambycom/recipes/pull/3 had to choose how pages are built and served.

## Decision

We render HTML on the server with Axum and [askama](https://github.com/askama-rs/askama) templates, which are compiled into the binary, so template errors are build errors. Interactivity comes from htmx: elements request HTML fragments from the server and swap them into the page.

htmx and Pico CSS are vendored into `crates/web/static/` (versions and checksums in `crates/web/static/VENDORED.md`) and embedded in the binary. There is no CDN and no Node build step; custom CSS is hand-written in `app.css`.

## Alternatives considered

- **A SPA with a JavaScript framework**: needs a Node build, a JSON API and client-side state, which is a lot of moving parts for one user and simple pages.
- **Loading htmx and Pico CSS from a CDN**: the app would depend on an outside service at runtime, and on the network the phone happens to be on. Embedding keeps the image self-contained and the versions pinned.

## Consequences

- Fragments are HTML served by their own routes, such as `GET /fragments/db-status`, rendered with askama like full pages.
- Errors must fit the request: an htmx request (`HX-Request`) gets an error fragment, so a whole page is never swapped into part of one. The exception is `HX-Request-Type: full` (htmx 4, for example with `hx-boost` or `hx-select`), which gets the full error page. This is done by the `render_errors` middleware in `crates/web/src/error.rs`.
- Updating htmx or Pico CSS means replacing the file and updating `VENDORED.md`.
