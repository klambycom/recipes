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
