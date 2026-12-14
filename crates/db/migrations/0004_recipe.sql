-- Recipes are templates: cooking never changes them. They are never deleted:
-- archiving sets `archived_at` (a UTC instant), so batches, plans and logs
-- can keep pointing at `id`. There is no ON DELETE CASCADE for the same
-- reason; updating a recipe deletes and re-inserts its child rows itself.
CREATE TABLE recipe (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT,
    servings INTEGER NOT NULL CHECK (servings >= 1),
    source_url TEXT,
    prep_minutes INTEGER CHECK (prep_minutes > 0),
    cook_minutes INTEGER CHECK (cook_minutes > 0),
    total_minutes INTEGER CHECK (total_minutes > 0),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    archived_at TEXT
);

-- Each ingredient keeps its line as written in `text`, quantity and unit
-- included ("1 burk krossade tomater"). The match to a food is optional:
-- `food_id` and `grams` are both set or both NULL, so lines such as "salt
-- efter smak" and lines import couldn't match can be stored. `position`
-- starts at 0. Rows with the same `section` in a row form a group.
CREATE TABLE recipe_ingredient (
    recipe_id INTEGER NOT NULL REFERENCES recipe (id),
    position INTEGER NOT NULL,
    section TEXT,
    text TEXT NOT NULL,
    food_id INTEGER REFERENCES food (id),
    grams REAL CHECK (grams > 0),
    CHECK ((food_id IS NULL) = (grams IS NULL)),
    PRIMARY KEY (recipe_id, position)
);
CREATE INDEX recipe_ingredient_food ON recipe_ingredient (food_id);

CREATE TABLE recipe_step (
    recipe_id INTEGER NOT NULL REFERENCES recipe (id),
    position INTEGER NOT NULL,
    section TEXT,
    text TEXT NOT NULL,
    PRIMARY KEY (recipe_id, position)
);
