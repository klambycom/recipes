# 0015 – CSRF protection with Fetch Metadata and Origin checks, no tokens

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

The app authenticates through Authelia forward auth (ADR 0014). Authelia's session cookie is shared across the subdomains of its domain, so the browser sends it with a form post that a page on a sibling subdomain starts. Whether a page on any other site can do the same depends on the cookie's `SameSite` setting in each deployment's Authelia config: `Lax`, Authelia's default, keeps the cookie off cross-site POSTs, and `None` doesn't. Until now no form was protected, so such a page could create or change recipes and foods as the signed-in user. The app has no session or cookie of its own, and the cookie belongs to Authelia, so the app can't set its `SameSite` attribute. Every form and htmx request is same-origin. The protection was added in https://github.com/klambycom/recipes/pull/27.

## Decision

We reject cross-origin state-changing requests with Fetch Metadata and `Origin` checks, using tower-http's `CsrfLayer` (the `csrf` feature in the root `Cargo.toml`), a port of Go's `CrossOriginProtection`.

- **Rules:** GET, HEAD and OPTIONS pass. Other requests pass when `Sec-Fetch-Site` is `same-origin` or `none`, and any other value is rejected, including `same-site`, the sibling-subdomain case. Without `Sec-Fetch-Site`, the `Origin` authority must match the request's host. A request with neither header passes: CSRF needs a browser, and requests with neither header are assumed not to come from one.
- **Placement:** the layer wraps every route except `/healthz`, in both auth modes, in `router()` in `crates/web/src/routes.rs`. It sits outside `require_user` and inside `render_errors`, so a cross-origin request gets 403 before auth runs and is rendered as the usual error page, or as a fragment for htmx.
- **Response:** the rejection logs the reason at `warn` and returns `AppError::Forbidden` (`crates/web/src/error.rs`).
- **No configuration:** there are no trusted origins and no bypass, because nothing posts to the app from another origin.

## Alternatives considered

- **CSRF tokens (synchronizer or double-submit)**: they need a session or a cookie in the app, which ADR 0014 avoids, and a token in every form and htmx request. Fetch Metadata gives the same protection in modern browsers with no change to templates or handlers.
- **`SameSite` cookies**: the cookie is Authelia's, not the app's. `SameSite` also treats all subdomains of one site as the same site, so it wouldn't stop a sibling subdomain.
- **Our own middleware**: tower-http, already a dependency, ships the same rules, tested upstream.

## Consequences

- Forms, htmx and `recipe.js` need nothing extra, and new forms are protected without any work.
- State changes must never be GET (or HEAD or OPTIONS) requests, because the layer lets safe methods through.
- The `Origin` fallback, used by browsers without `Sec-Fetch-Site` and by all browsers over plain HTTP on a name other than localhost, needs the proxy to pass `Host` and `Origin` through unchanged. A proxy that rewrites `Host` breaks it.
- The `Origin` fallback compares only the authority and ignores the scheme, so `Origin: http://<host>` posting to `https://<host>` passes. It only matters for browsers without `Sec-Fetch-Site`, and needs an attacker who controls the plain-HTTP origin of the same host.
- Posting to the app from another origin, such as another homelab app, needs a trusted-origins setting, which is a new decision.
- Moving to tokens, or adding a session to the app, needs a new ADR that supersedes this one.
