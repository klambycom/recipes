-- At most one image per recipe, as a processed JPEG (ADR 0012). A separate
-- table, so queries on `recipe` never read the bytes. `hash` is the 64-bit
-- FNV-1a hash of `jpeg` as 16 lowercase hex digits, computed by the web
-- layer; it versions the image URL. Recipes are never deleted, so there is
-- no ON DELETE CASCADE; removing an image deletes its row.
CREATE TABLE recipe_image (
    recipe_id INTEGER PRIMARY KEY REFERENCES recipe (id),
    jpeg BLOB NOT NULL,
    width INTEGER NOT NULL CHECK (width > 0),
    height INTEGER NOT NULL CHECK (height > 0),
    hash TEXT NOT NULL
);
