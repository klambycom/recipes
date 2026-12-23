-- One actual cook of a recipe. A batch keeps its own copy of the nutrition
-- totals, so later changes to the recipe or its foods never change it. The
-- name and lines are read from the recipe. Totals are for the whole batch;
-- per portion is computed when read.
CREATE TABLE batch (
    id INTEGER PRIMARY KEY,
    recipe_id INTEGER NOT NULL REFERENCES recipe (id),
    cooked_on TEXT NOT NULL,
    made_servings INTEGER NOT NULL CHECK (made_servings >= 1),
    portions INTEGER NOT NULL CHECK (portions >= 1),
    kcal REAL NOT NULL CHECK (kcal >= 0),
    protein_g REAL NOT NULL CHECK (protein_g >= 0),
    carbs_g REAL NOT NULL CHECK (carbs_g >= 0),
    fat_g REAL NOT NULL CHECK (fat_g >= 0),
    ingredients INTEGER NOT NULL CHECK (ingredients >= 0),
    unmatched INTEGER NOT NULL CHECK (unmatched >= 0 AND unmatched <= ingredients),
    created_at TEXT NOT NULL
);
CREATE INDEX batch_recipe ON batch (recipe_id);
