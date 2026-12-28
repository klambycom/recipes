# Authentication

The app has no login of its own. In the homelab, Traefik's `forwardAuth` middleware asks Authelia about every request, sends anyone without a session to Authelia's login page, and passes the signed-in user to the app in request headers. The app trusts those headers. The decision and the alternatives are recorded in [ADR 0014](adr/0014-authelia-forward-auth-shared-data.md).

## Modes

The mode is picked at startup from environment variables.

| Variable | Values | Default |
| --- | --- | --- |
| `AUTH_DISABLED` | `true` or `false` | `false` (forward auth) |
| `AUTH_LOGOUT_URL` | An `http://` or `https://` URL with a host, for example `https://auth.example.com/logout` | Unset (no logout link) |

- **Forward auth** (`AUTH_DISABLED=false`, or unset) is the default, so the app fails closed: if the deployment forgets a variable, every page is a 401, not an open app.
- **Disabled** (`AUTH_DISABLED=true`): there is no login, and every request runs as the single user `local`. The app logs a warning at startup. The footer shows no account line. Use this for local development and tests, not in the homelab.

Both variables are checked at startup, and an invalid value stops the app with a message naming the variable:

- `AUTH_DISABLED` must be exactly `true` or `false`. Anything else, such as `yes`, `1` or `True`, is an error.
- `AUTH_LOGOUT_URL` must be an `http://` or `https://` URL with a host. It is checked in both modes, so a typo is caught before auth is switched on. When it is set while auth is disabled, it is ignored and a warning is logged.
- An empty value, such as `AUTH_DISABLED=` or `AUTH_LOGOUT_URL=`, is invalid. It does not count as unset. Leave the variable out instead.

## Headers

In forward mode, the app reads two headers, with Authelia's default names. The names are fixed and can't be configured.

| Header | Used as | When it is missing, empty or not UTF-8 |
| --- | --- | --- |
| `Remote-User` | The username. Per-user data, such as weight and waist entries, is keyed by it. | The request gets a 401 |
| `Remote-Name` | The display name in the footer | The username is shown instead |

- Both values are trimmed, so a `Remote-User` that is only whitespace counts as empty.
- Values are read as UTF-8, so names such as "Åsa Öberg" are kept.
- Other Authelia headers, such as `Remote-Groups` and `Remote-Email`, are not used.
- When auth is disabled, the headers are ignored and the user is `local`.

The footer of every full page, error pages included, shows "Signed in as <display name>", followed by a "Log out" link to `AUTH_LOGOUT_URL` when it is set. Logging out is handled by Authelia, not by the app.

## The 401 page

A request without a usable `Remote-User` gets a 401 with the message "You're not signed in. This app expects to run behind Authelia." It is a full error page, or an error fragment for an htmx request, like other errors. Paths that don't exist also get a 401 without a user, not a 404: the fallback is behind the same check.

A real user never sees this page, because Traefik sends them to Authelia's login first. A 401 therefore points to a misconfigured proxy, and the app logs it at `warn`.

## Open routes

These routes skip the check and work without headers in both modes:

- `/healthz`: the Kubernetes probes reach the pod directly, without Traefik.
- `/static/*`: the 401 page needs its CSS. The files are public files from the repository.
- `/favicon.ico`: browsers fetch it on their own.

Every other route, htmx fragments included, needs a user. A new route is checked unless it is added to the open routes on purpose, and an open route must not expose user data.

## Trusting the headers

The app doesn't check where the headers come from: there is no shared secret and no list of trusted proxy addresses. This is safe only because Traefik replaces the headers listed in `authResponseHeaders` with Authelia's answer, so a client can't send its own `Remote-User` through the ingress.

**The pod must be reachable only through the forward-auth proxy.** If it is exposed in another way, such as a second ingress without the middleware, a `NodePort` or a `LoadBalancer` service, anyone who reaches it can send `Remote-User` and act as any user. A NetworkPolicy that only lets Traefik reach the pod enforces this. See [Deployment](deployment.md).

Authelia's session cookie is shared across the subdomains of its domain, so the browser sends it with requests that pages on sibling subdomains start, and with cross-site POSTs too if the cookie's `SameSite` is `None` instead of Authelia's default `Lax`. That is why the app rejects cross-origin form posts; see [Cross-origin protection](deployment.md#cross-origin-protection).

## Traefik example

A `forwardAuth` middleware that asks Authelia and passes both headers on. Adjust the address to where Authelia runs in the cluster:

```yaml
apiVersion: traefik.io/v1alpha1
kind: Middleware
metadata:
  name: authelia
spec:
  forwardAuth:
    address: http://authelia.authelia.svc.cluster.local:9091/api/authz/forward-auth
    trustForwardHeader: true
    authResponseHeaders:
      - Remote-User
      - Remote-Name
```

The example follows Authelia's Traefik integration guide. `trustForwardHeader: true` passes the `X-Forwarded-*` headers on to Authelia as they are. This is safe only while the entrypoint's `forwardedHeaders.trustedIPs` lists only real proxies, so Traefik drops those headers when a client sends them.

Add the middleware to the app's ingress, for example with the annotation `traefik.ingress.kubernetes.io/router.middlewares: <namespace>-authelia@kubernetescrd`, and set `AUTH_LOGOUT_URL` to Authelia's logout page, such as `https://auth.example.com/logout`.

## What users share

Every signed-in user sees and changes the same recipes, foods, food units and batches. Weight and waist entries and food log entries belong to one user: they are keyed by the `Remote-User` username, and each user sees only their own ([ADR 0018](adr/0018-measurements-one-entry-per-user-and-day.md), [ADR 0019](adr/0019-log-entries-copy-values-one-table.md)). There is no user table. Renaming a user in Authelia detaches their entries: the new username starts with an empty history and log, and the old entries stay under the old one. Data added later that belongs to one user is keyed the same way.

## Local testing

`just run` fails closed like the image: without `AUTH_DISABLED=true`, every page is a 401. Copy [`.env.example`](../.env.example) to `.env`, which sets `AUTH_DISABLED=true`:

```sh
cp .env.example .env
just run
```

To try forward mode locally, set `AUTH_DISABLED=false` in `.env` (or remove the line) and send the headers yourself, the way Traefik would:

```sh
curl -H 'Remote-User: alice' -H 'Remote-Name: Alice' http://127.0.0.1:8080/recipes
```

The page shows "Signed in as Alice" in the footer. Without the headers, the same request gets the 401 page. A browser gets the 401 page too, since nothing adds the headers; a browser extension that sets request headers can stand in for Traefik.
