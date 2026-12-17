# 0012 – Recipe images are stored as BLOBs in SQLite

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

Each recipe gets one optional photo, uploaded from a phone or a computer. The `recipe-image` crate turns an upload into one JPEG, at most 1200 px on the long side, of about 150–250 KB. With a few hundred recipes, all images together stay well under 100 MB. The app runs as one container with its SQLite database in one file on a volume (ADR 0003), and recipes are never deleted (ADR 0010). The recipe images in https://github.com/klambycom/recipes/pull/21 had to decide where the images are stored, and the choice decides what the volume holds and how an image's bytes stay in step with its row.

## Decision

We store each image as a BLOB in its own table in the same database file: `recipe_image (recipe_id → recipe, jpeg, width, height, hash)` (`crates/db/migrations/0006_recipe_image.sql`), at most one row per recipe.

- `hash` is a 64-bit FNV-1a hash of the stored JPEG bytes as 16 lowercase hex digits. The web layer computes it and uses it as the cache version in the image URL and as the ETag, so the same URL always means the same bytes.
- Setting an image is one upsert statement, so the bytes, size and hash always match, and a concurrent upload simply wins.
- Removing an image deletes its row. Recipe rows are never deleted, so no image is orphaned.
- The table is separate from `recipe`, so the recipe lists and `get_recipe` never read the bytes; `get_recipe` reads only the size and hash.

## Alternatives considered

- **Files on the volume, with a path in the database**: the files and rows can drift apart (a write that fails half-way, a restored database without its files), writes are no longer transactional with the rest of the data, and the volume's contents become part of the image contract. The size of the images doesn't need it.
- **A BLOB column on `recipe`**: every query on `recipe` would sit next to the bytes, and a recipe row would grow by hundreds of KB.
- **Object storage (S3 or similar)**: another service to run and secure for a personal app.

## Consequences

- The database file holds the images: it grows by about 200 KB per image, and copying or backing up the file includes them.
- Serving an image reads it from SQLite, which is fast enough at this size and traffic. Thumbnails or several sizes would mean more rows or columns in this table, not files.
- Later image features (for example thumbnails in the recipe list) must read from `recipe_image` and must not join the bytes into list queries.
- Moving to files later needs a migration that writes every BLOB out, and a change to the image contract.
