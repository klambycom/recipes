# 0016 – Outbound fetches refuse non-public addresses, checked in the resolver

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

URL import fetches any `http` or `https` URL that a signed-in user enters, with `recipe_import::fetch` in `crates/import/src/fetch.rs`, and follows up to five redirects. Until now it connected to any address, so the app could be used to probe or reach services on the pod's network: loopback, the cluster's private ranges and the cloud metadata address `169.254.169.254` (server-side request forgery, SSRF). A check has to cover the first request, every redirect target and DNS rebinding, where a name resolves to a public address when checked and to a private one when connected to. The fetch uses ureq 3, which resolves the host of every connection, redirect targets and IP literals included, through a pluggable resolver and connects only to the addresses that resolver returned. The guard was added in https://github.com/klambycom/recipes/pull/28.

## Decision

We refuse to fetch from any address that isn't globally routable unicast, and we check it in ureq's resolver.

- **Rule:** `recipe_import::is_public` (`crates/import/src/address.rs`) is a pure function over a table of blocked IPv4 and IPv6 ranges: loopback, private, shared, link-local, documentation, benchmarking, multicast, reserved, unique local and others. IPv4-mapped, NAT64 (`64:ff9b::/96`) and 6to4 addresses are judged by the IPv4 address they embed.
- **Check:** `fetch` builds its agent with `Agent::with_parts` and a `GuardedResolver` that wraps ureq's `DefaultResolver`. If any resolved address is neither public nor allowed, the whole host is refused and nothing is sent to it. The refusal becomes `FetchError::Blocked`, which the import form shows with 422 and logs at `warn`.
- **No proxy:** the import agent sets `.proxy(None)`, so `ALL_PROXY`, `HTTPS_PROXY` and `HTTP_PROXY` (and their lowercase forms) are ignored. Through a proxy, the proxy resolves the target, and the resolver would never see its addresses.
- **Allow-list for tests only:** `fetch` takes `allowed: &[IpAddr]`, an exact list of extra addresses. Production passes an empty list (`AppState::import_allowed`); tests allow `127.0.0.1` for their local server. No setting allows private addresses in production.
- **Scope:** the rule applies to fetches of user-supplied URLs. The Livsmedelsverket tool (`crates/livsmedelsverket`) fetches a fixed URL and is run by hand, so it is not guarded.

## Alternatives considered

- **Checking the URL's host before the fetch**: a redirect to a private address bypasses it, and so does DNS rebinding, because ureq resolves the name again when it connects.
- **An egress NetworkPolicy alone**: it lives outside the app, in the homelab chart, and doesn't protect local runs or other deployments. It can still be added on top of this check.

## Consequences

- Redirects, IP literals, names such as `localhost` and DNS rebinding are all covered by one check, because the addresses checked are the ones connected to.
- Importing from a recipe site on the LAN is impossible. Allowing it in production needs a new decision.
- The resolver hook (`ureq::unversioned::resolver::Resolver`, `DefaultConnector`, `Agent::with_parts`) is in ureq's `unversioned` API, which doesn't follow semver, while the root `Cargo.toml` allows any ureq 3.x from 3.6.0. A minor ureq update can break or change it. The integration tests in `crates/import/tests/fetch.rs` for IP literals, `localhost` and redirects to private addresses are the guard; run them on every ureq update.
- Ignoring the proxy has no automated test, because setting proxy variables in the test process can race with other tests. It was checked by hand when the guard was added.
- Any new code that fetches a user-supplied URL must go through `fetch`, or use the same resolver and no proxy.
