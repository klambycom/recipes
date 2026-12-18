-- Rebuilds `recipe_image` with `jpeg` as its last column. SQLite stores a
-- row's columns in order and moves what doesn't fit on the page to overflow
-- pages, so with `jpeg` before `width`, `height` and `hash`, reading those
-- three followed each image's overflow pages. With `jpeg` last they sit on
-- the row's first page, and the recipe lists and `get_recipe` read the size
-- and hash without the bytes. Same columns and constraints as in
-- 0006_recipe_image.sql; no table references `recipe_image`, so dropping and
-- renaming it is safe with foreign keys on.
CREATE TABLE recipe_image_new (
    recipe_id INTEGER PRIMARY KEY REFERENCES recipe (id),
    width INTEGER NOT NULL CHECK (width > 0),
    height INTEGER NOT NULL CHECK (height > 0),
    hash TEXT NOT NULL,
    jpeg BLOB NOT NULL
);

INSERT INTO recipe_image_new (recipe_id, width, height, hash, jpeg)
SELECT recipe_id, width, height, hash, jpeg FROM recipe_image;

DROP TABLE recipe_image;

ALTER TABLE recipe_image_new RENAME TO recipe_image;
