-- A user's body measurements on one calendar day. Weight and waist are each
-- optional, but an entry has at least one. Keyed by the Authelia username
-- (ADR 0014); one entry per user and day.
CREATE TABLE measurement (
    id INTEGER PRIMARY KEY,
    username TEXT NOT NULL,
    measured_on TEXT NOT NULL,
    weight_kg REAL CHECK (weight_kg IS NULL OR weight_kg > 0),
    waist_cm REAL CHECK (waist_cm IS NULL OR waist_cm > 0),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (weight_kg IS NOT NULL OR waist_cm IS NOT NULL),
    UNIQUE (username, measured_on)
);
