-- Foods from every source, per 100 g. Recipes and logs point at `id`.
-- Foods are never deleted: a food that disappears from its source gets
-- `removed_at` (a UTC instant), so references and history stay intact.
-- `source` has no CHECK: adding a source would need a table rebuild in
-- SQLite, so the domain's `FoodSource` guards it instead.
CREATE TABLE food (
    id INTEGER PRIMARY KEY,
    source TEXT NOT NULL,
    source_id TEXT NOT NULL,
    name TEXT NOT NULL,
    name_en TEXT,
    kcal REAL NOT NULL,
    protein_g REAL NOT NULL,
    carbs_g REAL NOT NULL,
    fat_g REAL NOT NULL,
    removed_at TEXT,
    UNIQUE (source, source_id)
);

-- The loaded version of each bulk source, with a hash of its content so a
-- changed snapshot with the same version is loaded again.
CREATE TABLE food_source (
    source TEXT PRIMARY KEY,
    version TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    loaded_at TEXT NOT NULL
);
