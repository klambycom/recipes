-- Units with a weight per food ("1 burk = 400 g"), entered by the user
-- (ADR 0011). The food sync never touches this table, so units survive
-- every reload and stay on removed foods. `g`, `hg` and `kg` are built in
-- and not stored. Names are unique per food without case: `COLLATE NOCASE`
-- only folds ASCII, so `recipe-db` also checks å/ä/ö before writing.
CREATE TABLE food_unit (
    id INTEGER PRIMARY KEY,
    food_id INTEGER NOT NULL REFERENCES food (id),
    name TEXT NOT NULL,
    grams REAL NOT NULL CHECK (grams > 0)
);
CREATE UNIQUE INDEX food_unit_name ON food_unit (food_id, name COLLATE NOCASE);
