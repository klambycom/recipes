# Deployment

The app runs in the homelab k3s cluster from the public image `ghcr.io/<owner>/recipe-app`, deployed by a Helm chart that lives outside this repository. How the image is built and tagged is described under "Container image" in the [README](../README.md#container-image).

## Image contract

What the homelab Helm chart can rely on:

| | |
| --- | --- |
| Port | `8080` (`LISTEN_ADDR=0.0.0.0:8080`) |
| Data | `DATABASE_PATH=/data/recipe.db`; mount a Longhorn PVC at `/data`, writable by UID 65532 (`fsGroup: 65532`) |
| User | Runs as UID/GID 65532 (distroless `nonroot`, no shell), so `runAsNonRoot` works |
| Probes | `GET /healthz` returns 200 when the database is reachable, 503 otherwise |
| Logs | JSON to stdout (`LOG_FORMAT=json` is the image default) |
| Replicas | Exactly 1, with strategy `Recreate` (SQLite on a single volume) |
| Shutdown | Graceful on SIGTERM: in-flight requests finish |
| Pull | Public GHCR package: no `imagePullSecret` needed |
| Tags | Pin a version tag (`0.2.0`) in the Helm values, never `main` or `latest` |
| Auth | Forward auth by default (`AUTH_DISABLED` unset). Set `AUTH_LOGOUT_URL` for the logout link |

## Authentication

The app expects to run behind Traefik's `forwardAuth` middleware with Authelia, and trusts the `Remote-User` and `Remote-Name` headers that the middleware sets. See [Authentication](authentication.md) for the headers, the Traefik example and the env vars, and [ADR 0014](adr/0014-authelia-forward-auth-shared-data.md) for the decision.

- **The pod must be reachable only through the forward-auth proxy.** The app doesn't check where the headers come from. Exposing the pod in another way, such as a second ingress without the middleware, a `NodePort` or a `LoadBalancer` service, lets anyone send `Remote-User` and act as any user. Use a NetworkPolicy that only lets Traefik reach the pod on port 8080. The probes keep working: with most CNIs, including k3s's built-in NetworkPolicy controller, traffic from the pod's own node is still allowed, and the kubelet probes from there.
- **`/healthz` is for the probes.** It is an open route that needs no headers, so the kubelet can probe the pod directly. `/static/*` and `/favicon.ico` are open too; every other route needs a user.
- **Don't set `AUTH_DISABLED=true` in the cluster.** It turns login off, and every request runs as the single user `local`.

## Cross-origin protection

The app rejects state-changing requests that a browser sends from another origin, including a sibling subdomain, with a 403 error page, or a fragment for htmx requests: "This request came from another site and was blocked." Authelia's session cookie is shared across the subdomains of its domain, so without this check a page on a sibling subdomain could post to the app as the signed-in user. A page on any other site could too if the cookie's `SameSite` is `None`; with `Lax`, Authelia's default, the browser keeps the cookie off cross-site POSTs. The check covers both cases, using the `Sec-Fetch-Site` header and falling back to comparing `Origin` with the request's host. It has no settings and applies in both auth modes. Each rejection is logged at `warn` with the reason. See [ADR 0015](adr/0015-csrf-fetch-metadata-no-tokens.md) for the decision.

- **The proxy must pass `Host` and `Origin` through unchanged.** For browsers that don't send `Sec-Fetch-Site`, the app compares the `Origin` authority with the `Host` header, so a proxy that rewrites `Host` makes their form posts fail with 403, and one that strips `Origin` turns the check off for them. Traefik passes both through by default (`passHostHeader: true`); keep it that way. The fallback also applies to all browsers when the app is served over plain HTTP on a name other than localhost.

## URL import

URL import refuses to fetch from loopback, private, link-local and other non-public addresses, such as `127.0.0.1`, the cluster's private ranges and the cloud metadata address `169.254.169.254`. Redirect targets are checked too, and so is every address a name resolves to: if any of them is non-public, the fetch stops before connecting to the host. The import form shows "That address is on a private network and can't be imported from." with 422, and the app logs the refused address at `warn`. There is no setting to allow private addresses, so importing from a recipe site on the LAN doesn't work. See [ADR 0016](adr/0016-outbound-fetches-refuse-non-public-addresses.md) for the decision.

- **Outbound proxies are ignored.** URL import connects directly and ignores `ALL_PROXY`, `HTTPS_PROXY` and `HTTP_PROXY` (and their lowercase forms), so the pod needs direct egress to the recipe sites it imports from.
