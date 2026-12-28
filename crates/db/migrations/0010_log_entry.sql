-- What a user ate: a food by amount, or a quick estimate, in one meal slot
-- on one calendar day. The name and values are copied when the entry is
-- saved, so past days don't change when a food does (ADR 0006). Keyed by
-- the Authelia username (ADR 0014).
CREATE TABLE log_entry (
    id INTEGER PRIMARY KEY,
    username TEXT NOT NULL,
    eaten_on TEXT NOT NULL,
    slot TEXT NOT NULL CHECK (slot IN ('breakfast', 'lunch', 'dinner', 'snack')),
    name TEXT NOT NULL,
    food_id INTEGER REFERENCES food (id),
    amount REAL CHECK (amount IS NULL OR amount > 0),
    unit TEXT,
    grams REAL CHECK (grams IS NULL OR grams > 0),
    kcal REAL NOT NULL CHECK (kcal >= 0),
    protein_g REAL NOT NULL CHECK (protein_g >= 0),
    carbs_g REAL CHECK (carbs_g IS NULL OR carbs_g >= 0),
    fat_g REAL CHECK (fat_g IS NULL OR fat_g >= 0),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (
        (food_id IS NOT NULL AND amount IS NOT NULL AND unit IS NOT NULL
            AND grams IS NOT NULL AND carbs_g IS NOT NULL AND fat_g IS NOT NULL)
        OR (food_id IS NULL AND amount IS NULL AND unit IS NULL
            AND grams IS NULL AND carbs_g IS NULL AND fat_g IS NULL)
    )
);

CREATE INDEX log_entry_user_day ON log_entry (username, eaten_on);
