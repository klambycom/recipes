-- A trigram index over the food names, for search anywhere in a word.
-- External content: the names are stored only in `food`, and the triggers
-- below keep the index in step with it, so no writer of `food` has to.
-- Case is folded (also for `Å/å`), but diacritics are kept: in Swedish
-- `å ä ö` are letters of their own.
CREATE VIRTUAL TABLE food_search USING fts5(
    name, name_en,
    content='food', content_rowid='id',
    tokenize='trigram case_sensitive 0 remove_diacritics 0'
);

CREATE TRIGGER food_search_insert AFTER INSERT ON food BEGIN
    INSERT INTO food_search(rowid, name, name_en)
    VALUES (new.id, new.name, new.name_en);
END;

CREATE TRIGGER food_search_delete AFTER DELETE ON food BEGIN
    INSERT INTO food_search(food_search, rowid, name, name_en)
    VALUES ('delete', old.id, old.name, old.name_en);
END;

-- Updates set both names even when they are unchanged, so the WHEN clause
-- limits index writes to real name changes. `IS NOT` because `name_en` can
-- be NULL.
CREATE TRIGGER food_search_update AFTER UPDATE OF name, name_en ON food
WHEN old.name IS NOT new.name OR old.name_en IS NOT new.name_en
BEGIN
    INSERT INTO food_search(food_search, rowid, name, name_en)
    VALUES ('delete', old.id, old.name, old.name_en);
    INSERT INTO food_search(rowid, name, name_en)
    VALUES (new.id, new.name, new.name_en);
END;

INSERT INTO food_search(food_search) VALUES ('rebuild');
