# 0004 – `jiff` with bundled time-zone data and `Europe/Stockholm`

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

Food logs, meal plans and weigh-ins belong to a local calendar day in Sweden, and the adaptive calorie target depends on getting those days right, including across daylight saving changes. The app runs in a container whose time zone depends on how it is deployed. The project setup in https://github.com/klambycom/recipes/pull/3 chose the date library and the rules for local time before any feature uses dates.

## Decision

We use [`jiff`](https://github.com/BurntSushi/jiff) for dates and times. It is declared in `[workspace.dependencies]` without default features and with `std` and `tzdb-bundle-always`, so the time-zone database is built into the binary and `tz-system` is off.

No code uses `jiff` yet. The first feature that needs dates follows these rules:

- The local zone always comes from `TimeZone::get("Europe/Stockholm")`.
- Calendar dates are stored as `YYYY-MM-DD` text, and instants as UTC.

## Alternatives considered

- **`chrono`**: named time zones need a separate crate (`chrono-tz`) that the app adds and wires up itself, while `jiff` bundles the time-zone data through a feature (`tzdb-bundle-always`, which pulls in the jiff-maintained `jiff-tzdb` crate).
- **The system time zone**: `jiff` is built without `tz-system`, so `TimeZone::system()` behaves like UTC (`Etc/Unknown`). Even with it, the local day would depend on the container's `TZ` setting instead of on the app.

## Consequences

- Never use `TimeZone::system()` or `ZonedDateTime::now()` for local dates: both use the system zone, which behaves like UTC here (`Etc/Unknown`). Use `Timestamp::now()` and convert it with the Stockholm zone.
- Time-zone rules come from the bundled data, so they change with a dependency update, not with the container image.
- A different home time zone would need a code change, which is fine for an app used in one time zone.
