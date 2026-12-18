# 0013 – Thumbnails are resized on request, not stored

- **Status:** Accepted
- **Date:** 2026-12-18

## Context

The recipe list redesign in https://github.com/klambycom/recipes/pull/22 shows a thumbnail of each recipe's image. ADR 0012 stores one JPEG per recipe in `recipe_image`, at most 1200 px on the long side, and the recipe images in https://github.com/klambycom/recipes/pull/21 left thumbnails out. The list needs a 360×270 thumbnail (twice its widest slot), and each image already has a hash that versions its URLs. The app has a few users and runs on one small server, an HP EliteDesk 800 G3 (x86_64, desktop Intel Core).

## Decision

We resize the thumbnail from the stored JPEG on each request to `GET /recipes/{id}/thumbnail`, with `recipe_image::thumbnail` (`crates/image/src/lib.rs`): crop 4:3 around the centre, shrink to exactly 360×270 with the `image` crate's fast thumbnail filter when larger (a smaller crop is kept at its size, never enlarged), encode at quality 80. Nothing is stored and there is no server cache.

- The URL's `v` is the image's hash and `recipe_image::THUMBNAIL_VERSION`, and the ETag is `"<hash>-thumb<version>"`. A URL with the current `v` is cached by the browser for a year, so the server resizes each image about once per device and image version. A matching `If-None-Match` gets its 304 before the resize.
- The resize shares the one permit of `AppState::image_permits` with uploads (`crates/web/src/routes.rs`), so image work never uses more than one core.

This adds to ADR 0012 and doesn't supersede it: nothing new is stored. The list reads each image's size and hash for the thumbnail URL, but not its bytes: migration `0007_recipe_image_bytes_last.sql` moved `jpeg` to the last column of `recipe_image`. SQLite stores a row's columns in order, so with `jpeg` before them, reading the size and hash went through all of the image's overflow pages.

## Alternatives considered

- **A stored second size** (a thumbnail column or row in `recipe_image`): every existing image would need a backfill, done in Rust at startup since SQL can't resize, and every change to the thumbnail's size or crop would need another backfill. It also adds about 20 KB per image to the database. The resize is fast enough not to need it.
- **An in-memory cache on the server**: browsers already cache each thumbnail for a year, so with a few users a server cache would save little and adds memory use and invalidation.

## Consequences

- Each thumbnail a browser doesn't have costs one decode, crop, shrink and encode. Measured on an Apple M2 in a release build: 8–17 ms per thumbnail (the first request per image 10–17 ms, then 8–11 ms), from stored 1200 px JPEGs of 167–194 KB made from generated images, not real photos. This is a lower bound for the production server, which is expected to be slower. A 304 costs no resize.
- A thumbnail can wait behind an upload, or behind other thumbnails, when a list with many uncached images loads.
- Any change to the thumbnail's size, crop, filter or quality must raise `THUMBNAIL_VERSION`, so that browsers don't keep the old one for a year.
- If thumbnails turn out to be slow in use, a cache or a stored size is decided then, in a new ADR that supersedes this one.
