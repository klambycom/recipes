# 0014 – Authentication through Authelia forward auth; recipes and foods are shared

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

The app runs in a home k3s cluster behind Traefik, and until now had no login. The homelab already runs Authelia, and other apps there use it both through Traefik's `forwardAuth` middleware and through OIDC. With `forwardAuth`, Traefik asks Authelia about every request, redirects to Authelia's login when there is no session, and passes the signed-in user to the app in the `Remote-User` and `Remote-Name` headers. The app has a few users and keeps all data in one SQLite database (ADR 0003), with no notion of a user. ADR 0008 makes the image public, so nothing secret may go into it. The login was added in https://github.com/klambycom/recipes/pull/26.

## Decision

We authenticate through Authelia forward auth, and the app reads the user from the headers.

- **Two modes**, picked at startup in `crates/web/src/config.rs`: forward auth (`Auth::Forward`, the default) and disabled (`AUTH_DISABLED=true`, `Auth::Disabled`), where every request runs as the single user `local`. Any value of `AUTH_DISABLED` other than `true` or `false` stops startup.
- **Fail closed:** forward auth is the default, so a missing env var gives 401s, not an open app. In forward mode, `require_user` (`crates/web/src/auth.rs`) rejects every request without a usable `Remote-User` (missing, not UTF-8, or empty after trimming) with a 401. Only `/healthz`, `/static/*` and `/favicon.ico` skip the check: the probes reach the pod directly, the 401 page needs its CSS, and the assets are public files from the repository.
- **Header trust:** the header names are fixed to Authelia's defaults and the app trusts them as they are, with no shared secret or trusted-proxy check. Traefik overwrites them with Authelia's answer, so a client can't spoof them through the ingress. The pod must be reachable only through the forward-auth proxy, for example with a NetworkPolicy in the homelab chart.
- **Shared data:** every signed-in user shares all recipes, foods and food units. There is no `user` table. Future per-user data, such as a food log or weight, is keyed by the Authelia username (`CurrentUser::username`), and the plan that adds it adds the table.

## Alternatives considered

- **OIDC in the app**: the app would need a client secret, a session cookie, a callback route and an OIDC crate, and would have to keep the secret out of the public image (ADR 0008). Forward auth gives the same login with none of that, and Authelia and Traefik already handle sessions and logout.
- **A shared secret or trusted-proxy IPs to check the headers**: more config for the same guarantee that a network rule in the chart already gives.
- **Auth disabled by default**: easier to run locally, but a forgotten env var in the chart would leave the app open. `.env.example` sets `AUTH_DISABLED=true` for local use instead.
- **A `user` table now**: no data is per-user yet, so the table would hold nothing that any feature reads. It comes with the first per-user data.

## Consequences

- The app needs no secrets, sessions or cookies for login, and logout is a link to Authelia (`AUTH_LOGOUT_URL`).
- The app is only safe behind the forward-auth proxy. Exposing the pod in another way, such as another ingress or a `NodePort`, lets anyone send `Remote-User` and act as any user. Deployment docs must say so.
- Every new route is behind `require_user` unless it is added to the open routes on purpose. Open routes must not expose user data.
- Code always has a `CurrentUser`, `local` in disabled mode, so features don't need a "no user" case.
- Per-user data must be keyed by the username from `Remote-User`. Renaming a user in Authelia would detach their data.
- Roles and groups (`Remote-Groups`) are not used. Any permission model later is a new decision.
- Moving to OIDC, or to per-user recipes and foods, needs a new ADR that supersedes this one.
