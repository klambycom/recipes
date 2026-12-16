//! Tests of the recipe functions. Foods are inserted, and rows are changed
//! and read back, with the unchecked query functions: `just prepare`
//! doesn't cover test code.

use jiff::Timestamp;
use recipe_db::{
    Error, InvalidFood, InvalidRecipe, SqlitePool, StoredRecipe, archive_recipe, create_recipe,
    get_recipe, list_archived_recipes, list_recipes, normalize_ingredient_text, restore_recipe,
    set_ingredient_food, update_recipe,
};
use recipe_domain::food::{Food, FoodId, FoodSource, Nutrients};
use recipe_domain::recipe::{
    Description, Grams, IngredientDraft, RecipeDraft, RecipeError, RecipeId, RecipeName, Servings,
    SourceUrl, Step, Times, nutrition,
};

/// A fixed old instant. Tests set it with a raw `UPDATE`, then check
/// whether a call changed it.
const OLD: &str = "2020-01-01T00:00:00Z";

async fn pool() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

/// Inserts a Livsmedelsverket food with the given values per 100 g and
/// returns it.
async fn insert_food(pool: &SqlitePool, name: &str, nutrients: [f64; 4]) -> Food {
    let [kcal, protein_g, carbs_g, fat_g] = nutrients;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO food (source, source_id, name, kcal, protein_g, carbs_g, fat_g)
         VALUES ('livsmedelsverket', ?, ?, ?, ?, ?, ?)
         RETURNING id",
    )
    .bind(name)
    .bind(name)
    .bind(kcal)
    .bind(protein_g)
    .bind(carbs_g)
    .bind(fat_g)
    .fetch_one(pool)
    .await
    .unwrap();
    Food {
        id: FoodId::new(id),
        source: FoodSource::Livsmedelsverket,
        name: name.to_owned(),
        name_en: None,
        nutrients: Nutrients::new(kcal, protein_g, carbs_g, fat_g).unwrap(),
    }
}

fn ingredient(section: Option<&str>, text: &str, food: Option<(&Food, f64)>) -> IngredientDraft {
    IngredientDraft::new(
        section,
        text,
        food.map(|(food, grams)| (food.id, Grams::new(grams).unwrap())),
    )
    .unwrap()
}

fn step(section: Option<&str>, text: &str) -> Step {
    Step::new(section, text).unwrap()
}

/// A draft with 4 servings and no description, source URL or times.
fn draft(name: &str, ingredients: Vec<IngredientDraft>, steps: Vec<Step>) -> RecipeDraft {
    RecipeDraft {
        name: RecipeName::new(name).unwrap(),
        description: None,
        servings: Servings::new(4).unwrap(),
        source_url: None,
        times: Times::default(),
        ingredients,
        steps,
    }
}

async fn get(pool: &SqlitePool, id: RecipeId) -> StoredRecipe {
    get_recipe(pool, id).await.unwrap().unwrap()
}

async fn listed(pool: &SqlitePool) -> Vec<(String, i64)> {
    list_recipes(pool)
        .await
        .unwrap()
        .into_iter()
        .map(|summary| (summary.name.as_str().to_owned(), summary.id.get()))
        .collect()
}

async fn listed_archived(pool: &SqlitePool) -> Vec<(String, i64)> {
    list_archived_recipes(pool)
        .await
        .unwrap()
        .into_iter()
        .map(|summary| (summary.name.as_str().to_owned(), summary.id.get()))
        .collect()
}

async fn execute(pool: &SqlitePool, sql: &'static str, id: RecipeId) {
    sqlx::query(sql).bind(id.get()).execute(pool).await.unwrap();
}

/// Sets `created_at`, `updated_at` and, if the recipe is archived,
/// `archived_at` to [`OLD`].
async fn make_old(pool: &SqlitePool, id: RecipeId) {
    sqlx::query(
        "UPDATE recipe
         SET created_at = ?1, updated_at = ?1,
             archived_at = CASE WHEN archived_at IS NULL THEN NULL ELSE ?1 END
         WHERE id = ?2",
    )
    .bind(OLD)
    .bind(id.get())
    .execute(pool)
    .await
    .unwrap();
}

fn old() -> Timestamp {
    OLD.parse().unwrap()
}

async fn count(pool: &SqlitePool, table: &str) -> i64 {
    let sql = match table {
        "recipe" => "SELECT COUNT(*) FROM recipe",
        "recipe_ingredient" => "SELECT COUNT(*) FROM recipe_ingredient",
        "recipe_step" => "SELECT COUNT(*) FROM recipe_step",
        _ => panic!("unknown table {table}"),
    };
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

/// Köttbullar with potatismos: every field set, two sections, an unmatched
/// ingredient, and the ingredients and steps in an order that isn't
/// alphabetical.
async fn full_draft(pool: &SqlitePool) -> (RecipeDraft, Food, Food) {
    let beef = insert_food(pool, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let potato = insert_food(pool, "Potatis", [80.0, 2.0, 17.0, 0.1]).await;
    let draft = RecipeDraft {
        name: RecipeName::new("Köttbullar med potatismos").unwrap(),
        description: Description::new("Klassiskt."),
        servings: Servings::new(4).unwrap(),
        source_url: Some(SourceUrl::new("https://www.ica.se/recept/kottbullar").unwrap()),
        times: Times::new(Some(20), Some(25), Some(45)).unwrap(),
        ingredients: vec![
            ingredient(Some("Köttbullar"), "500 g nötfärs", Some((&beef, 500.0))),
            ingredient(Some("Köttbullar"), "salt efter smak", None),
            ingredient(Some("Potatismos"), "1 kg potatis", Some((&potato, 1000.0))),
            ingredient(None, "lingonsylt", None),
        ],
        steps: vec![
            step(Some("Köttbullar"), "Rulla bullarna."),
            step(Some("Köttbullar"), "Stek dem."),
            step(Some("Potatismos"), "Koka potatisen."),
            step(None, "Servera."),
        ],
    };
    (draft, beef, potato)
}

#[sqlx::test]
async fn create_and_get_round_trip_every_field() {
    let pool = pool().await;
    let (draft, beef, potato) = full_draft(&pool).await;
    let before = Timestamp::now();

    let id = create_recipe(&pool, &draft).await.unwrap();
    let stored = get(&pool, id).await;
    let recipe = &stored.recipe;

    assert_eq!(recipe.id, id);
    assert_eq!(recipe.name, draft.name);
    assert_eq!(recipe.description, draft.description);
    assert_eq!(recipe.servings, draft.servings);
    assert_eq!(recipe.source_url, draft.source_url);
    assert_eq!(recipe.times, draft.times);
    assert_eq!(recipe.steps, draft.steps);

    let ingredients: Vec<_> = recipe
        .ingredients
        .iter()
        .map(|i| {
            (
                i.section(),
                i.text(),
                i.food().map(|(food, grams)| (food.clone(), grams.get())),
            )
        })
        .collect();
    assert_eq!(
        ingredients,
        [
            (Some("Köttbullar"), "500 g nötfärs", Some((beef, 500.0))),
            (Some("Köttbullar"), "salt efter smak", None),
            (Some("Potatismos"), "1 kg potatis", Some((potato, 1000.0))),
            (None, "lingonsylt", None),
        ]
    );

    assert!(stored.created_at >= before);
    assert_eq!(stored.updated_at, stored.created_at);
    assert_eq!(stored.archived_at, None);
}

#[sqlx::test]
async fn create_stores_positions_from_zero() {
    let pool = pool().await;
    let (draft, _, _) = full_draft(&pool).await;
    let id = create_recipe(&pool, &draft).await.unwrap();

    for sql in [
        "SELECT position FROM recipe_ingredient WHERE recipe_id = ? ORDER BY position",
        "SELECT position FROM recipe_step WHERE recipe_id = ? ORDER BY position",
    ] {
        let positions: Vec<i64> = sqlx::query_scalar(sql)
            .bind(id.get())
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(positions, [0, 1, 2, 3], "{sql}");
    }
}

#[sqlx::test]
async fn recipe_without_ingredients_or_steps_round_trips() {
    let pool = pool().await;
    let draft = draft("Utkast", Vec::new(), Vec::new());

    let id = create_recipe(&pool, &draft).await.unwrap();
    let recipe = get(&pool, id).await.recipe;

    assert_eq!(recipe.name.as_str(), "Utkast");
    assert_eq!(recipe.description, None);
    assert_eq!(recipe.source_url, None);
    assert_eq!(recipe.times, Times::default());
    assert_eq!(recipe.ingredients, []);
    assert_eq!(recipe.steps, []);
    assert_eq!(nutrition(&recipe).unmatched, 0);
}

#[sqlx::test]
async fn nutrition_of_a_stored_recipe() {
    let pool = pool().await;
    let (draft, _, _) = full_draft(&pool).await;
    let id = create_recipe(&pool, &draft).await.unwrap();

    let nutrition = nutrition(&get(&pool, id).await.recipe);

    // 500 g at 200 kcal and 1000 g at 80 kcal per 100 g.
    assert!((nutrition.total.kcal - 1800.0).abs() < 1e-9);
    assert!((nutrition.per_serving.kcal - 450.0).abs() < 1e-9);
    assert_eq!(nutrition.unmatched, 2);
}

#[sqlx::test]
async fn removed_food_still_resolves_and_counts_in_nutrition() {
    let pool = pool().await;
    let milk = insert_food(&pool, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let id = create_recipe(
        &pool,
        &draft(
            "Pannkakor",
            vec![ingredient(None, "6 dl mjölk", Some((&milk, 600.0)))],
            Vec::new(),
        ),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE food SET removed_at = ? WHERE id = ?")
        .bind(OLD)
        .bind(milk.id.get())
        .execute(&pool)
        .await
        .unwrap();

    let recipe = get(&pool, id).await.recipe;

    let (food, grams) = recipe.ingredients[0].food().unwrap();
    assert_eq!(food, &milk);
    assert_eq!(grams.get(), 600.0);
    let nutrition = nutrition(&recipe);
    assert!((nutrition.total.kcal - 360.0).abs() < 1e-9);
    assert_eq!(nutrition.unmatched, 0);
}

#[sqlx::test]
async fn removed_food_can_be_used_in_a_new_recipe() {
    let pool = pool().await;
    let milk = insert_food(&pool, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    sqlx::query("UPDATE food SET removed_at = ? WHERE id = ?")
        .bind(OLD)
        .bind(milk.id.get())
        .execute(&pool)
        .await
        .unwrap();

    let id = create_recipe(
        &pool,
        &draft(
            "Pannkakor",
            vec![ingredient(None, "6 dl mjölk", Some((&milk, 600.0)))],
            Vec::new(),
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        get(&pool, id).await.recipe.ingredients[0].food().unwrap().0,
        &milk
    );
}

#[sqlx::test]
async fn get_returns_none_for_a_missing_id() {
    let pool = pool().await;
    assert_eq!(get_recipe(&pool, RecipeId::new(42)).await.unwrap(), None);
}

#[sqlx::test]
async fn update_replaces_the_fields_and_lists() {
    let pool = pool().await;
    let (full, beef, _) = full_draft(&pool).await;
    let id = create_recipe(&pool, &draft("Gammalt namn", Vec::new(), Vec::new()))
        .await
        .unwrap();
    make_old(&pool, id).await;

    // More rows than before.
    update_recipe(&pool, id, &full).await.unwrap();
    let stored = get(&pool, id).await;
    assert_eq!(stored.recipe.name, full.name);
    assert_eq!(stored.recipe.description, full.description);
    assert_eq!(stored.recipe.source_url, full.source_url);
    assert_eq!(stored.recipe.times, full.times);
    assert_eq!(stored.recipe.ingredients.len(), 4);
    assert_eq!(stored.recipe.steps, full.steps);
    assert_eq!(stored.created_at, old());
    assert!(stored.updated_at > old());
    make_old(&pool, id).await;

    // Fewer rows than before, and the optional fields cleared.
    let smaller = RecipeDraft {
        servings: Servings::new(2).unwrap(),
        ..draft(
            "Köttbullar",
            vec![ingredient(Some("Sås"), "2 dl grädde", Some((&beef, 50.0)))],
            vec![step(None, "Stek.")],
        )
    };
    update_recipe(&pool, id, &smaller).await.unwrap();
    let stored = get(&pool, id).await;
    assert_eq!(stored.recipe.name.as_str(), "Köttbullar");
    assert_eq!(stored.recipe.description, None);
    assert_eq!(stored.recipe.servings.get(), 2);
    assert_eq!(stored.recipe.source_url, None);
    assert_eq!(stored.recipe.times, Times::default());
    let ingredients = &stored.recipe.ingredients;
    assert_eq!(ingredients.len(), 1);
    assert_eq!(ingredients[0].section(), Some("Sås"));
    assert_eq!(ingredients[0].text(), "2 dl grädde");
    assert_eq!(ingredients[0].food().unwrap().0, &beef);
    assert_eq!(ingredients[0].food().unwrap().1.get(), 50.0);
    assert_eq!(stored.recipe.steps, smaller.steps);
    assert_eq!(stored.created_at, old());
    assert!(stored.updated_at > old());

    assert_eq!(count(&pool, "recipe_ingredient").await, 1);
    assert_eq!(count(&pool, "recipe_step").await, 1);
}

#[sqlx::test]
async fn update_leaves_other_recipes_alone() {
    let pool = pool().await;
    let (full, _, _) = full_draft(&pool).await;
    let first = create_recipe(&pool, &full).await.unwrap();
    let second = create_recipe(&pool, &full).await.unwrap();

    update_recipe(&pool, second, &draft("Tom", Vec::new(), Vec::new()))
        .await
        .unwrap();

    assert_eq!(get(&pool, first).await.recipe.ingredients.len(), 4);
    assert_eq!(get(&pool, first).await.recipe.steps.len(), 4);
    assert_eq!(get(&pool, second).await.recipe.ingredients, []);
}

#[sqlx::test]
async fn create_with_an_unknown_food_writes_nothing() {
    let pool = pool().await;
    let (mut draft, _, _) = full_draft(&pool).await;
    draft.ingredients.push(
        IngredientDraft::new(
            None,
            "1 okänd",
            Some((FoodId::new(999), Grams::new(10.0).unwrap())),
        )
        .unwrap(),
    );

    let err = create_recipe(&pool, &draft).await.unwrap_err();

    assert!(
        matches!(err, Error::UnknownFood(id) if id == FoodId::new(999)),
        "{err:?}"
    );
    for table in ["recipe", "recipe_ingredient", "recipe_step"] {
        assert_eq!(count(&pool, table).await, 0, "{table}");
    }
}

#[sqlx::test]
async fn update_with_an_unknown_food_writes_nothing() {
    let pool = pool().await;
    let (full, _, _) = full_draft(&pool).await;
    let id = create_recipe(&pool, &full).await.unwrap();
    make_old(&pool, id).await;
    let before = get(&pool, id).await;

    let bad = draft(
        "Nytt namn",
        vec![
            IngredientDraft::new(
                None,
                "1 okänd",
                Some((FoodId::new(999), Grams::new(10.0).unwrap())),
            )
            .unwrap(),
        ],
        Vec::new(),
    );
    let err = update_recipe(&pool, id, &bad).await.unwrap_err();

    assert!(
        matches!(err, Error::UnknownFood(food) if food == FoodId::new(999)),
        "{err:?}"
    );
    assert_eq!(get(&pool, id).await, before);
}

#[sqlx::test]
async fn missing_id_is_not_found() {
    let pool = pool().await;
    let missing = RecipeId::new(42);
    let draft = draft("Ingen", Vec::new(), Vec::new());

    for err in [
        update_recipe(&pool, missing, &draft).await.unwrap_err(),
        archive_recipe(&pool, missing).await.unwrap_err(),
        restore_recipe(&pool, missing).await.unwrap_err(),
    ] {
        assert!(
            matches!(err, Error::RecipeNotFound(id) if id == missing),
            "{err:?}"
        );
    }
    assert_eq!(count(&pool, "recipe").await, 0);
}

#[sqlx::test]
async fn archive_hides_from_the_list_but_not_from_get() {
    let pool = pool().await;
    let kept = create_recipe(&pool, &draft("Bullar", Vec::new(), Vec::new()))
        .await
        .unwrap();
    let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();
    make_old(&pool, id).await;

    archive_recipe(&pool, id).await.unwrap();

    assert_eq!(listed(&pool).await, [("Bullar".to_owned(), kept.get())]);
    let stored = get(&pool, id).await;
    assert_eq!(stored.recipe.name.as_str(), "Ärtsoppa");
    assert!(stored.archived_at.unwrap() > old());
    assert_eq!(stored.updated_at, old());
    assert_eq!(stored.created_at, old());
}

#[sqlx::test]
async fn archiving_twice_keeps_the_first_archived_at() {
    let pool = pool().await;
    let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();
    archive_recipe(&pool, id).await.unwrap();
    make_old(&pool, id).await;

    archive_recipe(&pool, id).await.unwrap();

    let stored = get(&pool, id).await;
    assert_eq!(stored.archived_at, Some(old()));
    assert_eq!(stored.updated_at, old());
}

#[sqlx::test]
async fn restore_brings_the_recipe_back() {
    let pool = pool().await;
    let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();
    archive_recipe(&pool, id).await.unwrap();
    make_old(&pool, id).await;

    restore_recipe(&pool, id).await.unwrap();

    assert_eq!(listed(&pool).await, [("Ärtsoppa".to_owned(), id.get())]);
    let stored = get(&pool, id).await;
    assert_eq!(stored.archived_at, None);
    assert_eq!(stored.updated_at, old());
}

#[sqlx::test]
async fn restoring_an_active_recipe_changes_nothing() {
    let pool = pool().await;
    let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();
    make_old(&pool, id).await;
    let before = get(&pool, id).await;

    restore_recipe(&pool, id).await.unwrap();

    assert_eq!(get(&pool, id).await, before);
}

#[sqlx::test]
async fn archived_recipe_can_be_updated_and_stays_archived() {
    let pool = pool().await;
    let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();
    archive_recipe(&pool, id).await.unwrap();
    make_old(&pool, id).await;

    update_recipe(
        &pool,
        id,
        &draft("Ärtsoppa med fläsk", Vec::new(), vec![step(None, "Koka.")]),
    )
    .await
    .unwrap();

    let stored = get(&pool, id).await;
    assert_eq!(stored.recipe.name.as_str(), "Ärtsoppa med fläsk");
    assert_eq!(stored.recipe.steps.len(), 1);
    assert_eq!(stored.archived_at, Some(old()));
    assert!(stored.updated_at > old());
    assert_eq!(listed(&pool).await, []);
}

#[sqlx::test]
async fn same_source_url_twice_is_allowed() {
    let pool = pool().await;
    let draft = RecipeDraft {
        source_url: Some(SourceUrl::new("https://www.ica.se/recept/1").unwrap()),
        ..draft("Ärtsoppa", Vec::new(), Vec::new())
    };

    let first = create_recipe(&pool, &draft).await.unwrap();
    let second = create_recipe(&pool, &draft).await.unwrap();

    assert_ne!(first, second);
    assert_eq!(listed(&pool).await.len(), 2);
}

#[sqlx::test]
async fn list_sorts_by_name_without_case_then_by_id() {
    let pool = pool().await;
    let mut ids = Vec::new();
    for name in ["ärtsoppa", "Ärtsoppa", "äppelkaka", "Bullar", "ärtsoppa"] {
        ids.push(
            create_recipe(&pool, &draft(name, Vec::new(), Vec::new()))
                .await
                .unwrap()
                .get(),
        );
    }

    // SQLite's `lower()` would put "Ärtsoppa" before "äppelkaka".
    assert_eq!(
        listed(&pool).await,
        [
            ("Bullar".to_owned(), ids[3]),
            ("äppelkaka".to_owned(), ids[2]),
            ("ärtsoppa".to_owned(), ids[0]),
            ("Ärtsoppa".to_owned(), ids[1]),
            ("ärtsoppa".to_owned(), ids[4]),
        ]
    );
}

#[sqlx::test]
async fn list_archived_has_only_archived_recipes() {
    let pool = pool().await;
    let active = create_recipe(&pool, &draft("Bullar", Vec::new(), Vec::new()))
        .await
        .unwrap();
    let archived = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();
    archive_recipe(&pool, archived).await.unwrap();

    assert_eq!(
        listed_archived(&pool).await,
        [("Ärtsoppa".to_owned(), archived.get())]
    );
    assert_eq!(listed(&pool).await, [("Bullar".to_owned(), active.get())]);
}

#[sqlx::test]
async fn list_archived_sorts_by_name_without_case_then_by_id() {
    let pool = pool().await;
    let mut ids = Vec::new();
    for name in ["ärtsoppa", "Ärtsoppa", "äppelkaka", "Bullar", "ärtsoppa"] {
        let id = create_recipe(&pool, &draft(name, Vec::new(), Vec::new()))
            .await
            .unwrap();
        archive_recipe(&pool, id).await.unwrap();
        ids.push(id.get());
    }

    assert_eq!(
        listed_archived(&pool).await,
        [
            ("Bullar".to_owned(), ids[3]),
            ("äppelkaka".to_owned(), ids[2]),
            ("ärtsoppa".to_owned(), ids[0]),
            ("Ärtsoppa".to_owned(), ids[1]),
            ("ärtsoppa".to_owned(), ids[4]),
        ]
    );
}

#[sqlx::test]
async fn list_archived_is_empty_when_nothing_is_archived() {
    let pool = pool().await;
    assert_eq!(listed_archived(&pool).await, []);

    let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();
    archive_recipe(&pool, id).await.unwrap();
    restore_recipe(&pool, id).await.unwrap();

    assert_eq!(listed_archived(&pool).await, []);
}

#[sqlx::test]
async fn list_has_servings_and_times() {
    let pool = pool().await;
    let draft = RecipeDraft {
        servings: Servings::new(6).unwrap(),
        times: Times::new(None, Some(40), Some(50)).unwrap(),
        ..draft("Ärtsoppa", Vec::new(), Vec::new())
    };
    create_recipe(&pool, &draft).await.unwrap();

    let summaries = list_recipes(&pool).await.unwrap();

    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].servings.get(), 6);
    assert_eq!(summaries[0].times, draft.times);
}

#[sqlx::test]
async fn check_constraints_require_food_and_grams_together() {
    let pool = pool().await;
    let food = insert_food(&pool, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();

    for (food_id, grams) in [(Some(food.id.get()), None), (None, Some(100.0))] {
        let result = sqlx::query(
            "INSERT INTO recipe_ingredient (recipe_id, position, text, food_id, grams)
             VALUES (?, 0, 'mjölk', ?, ?)",
        )
        .bind(id.get())
        .bind(food_id)
        .bind(grams)
        .execute(&pool)
        .await;
        assert!(result.is_err(), "{food_id:?} {grams:?}");
    }
}

#[sqlx::test]
async fn corrupt_name_is_an_error_in_get_and_list() {
    let pool = pool().await;
    let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();
    execute(&pool, "UPDATE recipe SET name = '' WHERE id = ?", id).await;

    let err = get_recipe(&pool, id).await.unwrap_err();
    assert!(
        matches!(
            err,
            Error::InvalidRecipe {
                id: bad,
                reason: InvalidRecipe::Value(RecipeError::EmptyName),
            } if bad == id
        ),
        "{err:?}"
    );

    let err = list_recipes(&pool).await.unwrap_err();
    assert!(
        matches!(err, Error::InvalidRecipe { id: bad, .. } if bad == id),
        "{err:?}"
    );
}

#[sqlx::test]
async fn corrupt_timestamp_is_an_error_in_get() {
    let pool = pool().await;
    let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();
    execute(&pool, "UPDATE recipe SET created_at = 'x' WHERE id = ?", id).await;

    let err = get_recipe(&pool, id).await.unwrap_err();

    assert!(
        matches!(
            &err,
            Error::InvalidRecipe {
                id: bad,
                reason: InvalidRecipe::Timestamp { field: "created_at", value, .. },
            } if *bad == id && value == "x"
        ),
        "{err:?}"
    );
}

#[sqlx::test]
async fn corrupt_ingredient_or_step_is_an_error_in_get() {
    for sql in [
        "UPDATE recipe_ingredient SET text = ' ' WHERE recipe_id = ?",
        "UPDATE recipe_step SET text = '' WHERE recipe_id = ?",
    ] {
        let pool = pool().await;
        let (full, _, _) = full_draft(&pool).await;
        let id = create_recipe(&pool, &full).await.unwrap();
        execute(&pool, sql, id).await;

        let err = get_recipe(&pool, id).await.unwrap_err();

        assert!(
            matches!(err, Error::InvalidRecipe { id: bad, reason: InvalidRecipe::Value(_) } if bad == id),
            "{sql}: {err:?}"
        );
    }
}

#[sqlx::test]
async fn update_of_a_missing_id_with_an_unknown_food_is_not_found() {
    let pool = pool().await;
    let missing = RecipeId::new(42);
    let bad = draft(
        "Ingen",
        vec![
            IngredientDraft::new(
                None,
                "1 okänd",
                Some((FoodId::new(999), Grams::new(10.0).unwrap())),
            )
            .unwrap(),
        ],
        Vec::new(),
    );

    let err = update_recipe(&pool, missing, &bad).await.unwrap_err();

    assert!(
        matches!(err, Error::RecipeNotFound(id) if id == missing),
        "{err:?}"
    );
}

#[sqlx::test]
async fn invalid_matched_food_is_an_invalid_food_error_in_get() {
    let pool = pool().await;
    let (full, beef, _) = full_draft(&pool).await;
    let id = create_recipe(&pool, &full).await.unwrap();
    sqlx::query("UPDATE food SET source = 'x' WHERE id = ?")
        .bind(beef.id.get())
        .execute(&pool)
        .await
        .unwrap();

    let err = get_recipe(&pool, id).await.unwrap_err();

    assert!(
        matches!(
            err,
            Error::InvalidFood { id: food, reason: InvalidFood::Source(_) } if food == beef.id
        ),
        "{err:?}"
    );
}

#[sqlx::test]
async fn out_of_range_number_is_an_error_in_get_and_list() {
    for (sql, field) in [
        (
            "UPDATE recipe SET servings = 5000000000 WHERE id = ?",
            "servings",
        ),
        (
            "UPDATE recipe SET cook_minutes = -1 WHERE id = ?",
            "cook_minutes",
        ),
    ] {
        let pool = pool().await;
        let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
            .await
            .unwrap();
        // The CHECK on cook_minutes would reject -1.
        sqlx::query("PRAGMA ignore_check_constraints = ON")
            .execute(&pool)
            .await
            .unwrap();
        execute(&pool, sql, id).await;

        for err in [
            get_recipe(&pool, id).await.unwrap_err(),
            list_recipes(&pool).await.unwrap_err(),
        ] {
            assert!(
                matches!(
                    err,
                    Error::InvalidRecipe {
                        id: bad,
                        reason: InvalidRecipe::OutOfRange { field: f, .. },
                    } if bad == id && f == field
                ),
                "{sql}: {err:?}"
            );
        }
    }
}

/// Rows that the `CHECK` and the foreign key prevent, but that a connection
/// with them turned off (such as the `sqlite3` CLI, where foreign keys are
/// off by default) can write.
#[sqlx::test]
async fn ingredient_with_a_broken_food_match_is_an_error_in_get() {
    let pool = pool().await;
    let id = create_recipe(&pool, &draft("Ärtsoppa", Vec::new(), Vec::new()))
        .await
        .unwrap();
    for pragma in [
        "PRAGMA ignore_check_constraints = ON",
        "PRAGMA foreign_keys = OFF",
    ] {
        sqlx::query(pragma).execute(&pool).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO recipe_ingredient (recipe_id, position, text, food_id, grams)
         VALUES (?, 0, 'okänd', 999, 10)",
    )
    .bind(id.get())
    .execute(&pool)
    .await
    .unwrap();

    let err = get_recipe(&pool, id).await.unwrap_err();
    assert!(
        matches!(
            err,
            Error::InvalidRecipe {
                id: bad,
                reason: InvalidRecipe::MissingFood { position: 0, food_id: 999 },
            } if bad == id
        ),
        "{err:?}"
    );

    execute(
        &pool,
        "UPDATE recipe_ingredient SET food_id = NULL WHERE recipe_id = ?",
        id,
    )
    .await;
    let err = get_recipe(&pool, id).await.unwrap_err();
    assert!(
        matches!(
            err,
            Error::InvalidRecipe {
                id: bad,
                reason: InvalidRecipe::PartialFoodMatch { position: 0 },
            } if bad == id
        ),
        "{err:?}"
    );
}

/// An ingredient as `(section, text, food id, grams)`.
type IngredientRow<'a> = (Option<&'a str>, &'a str, Option<i64>, Option<f64>);

fn ingredient_rows(stored: &StoredRecipe) -> Vec<IngredientRow<'_>> {
    stored
        .recipe
        .ingredients
        .iter()
        .map(|i| {
            (
                i.section(),
                i.text(),
                i.food().map(|(food, _)| food.id.get()),
                i.food().map(|(_, grams)| grams.get()),
            )
        })
        .collect()
}

#[sqlx::test]
async fn set_ingredient_food_sets_and_removes_one_match() {
    let pool = pool().await;
    let (full, beef, potato) = full_draft(&pool).await;
    let other = create_recipe(&pool, &full).await.unwrap();
    let id = create_recipe(&pool, &full).await.unwrap();
    make_old(&pool, id).await;
    let other_before = get(&pool, other).await;

    set_ingredient_food(
        &pool,
        id,
        3,
        "lingonsylt",
        Some((potato.id, Grams::new(12.04).unwrap())),
    )
    .await
    .unwrap();

    let stored = get(&pool, id).await;
    assert_eq!(
        ingredient_rows(&stored),
        [
            (
                Some("Köttbullar"),
                "500 g nötfärs",
                Some(beef.id.get()),
                Some(500.0)
            ),
            (Some("Köttbullar"), "salt efter smak", None, None),
            (
                Some("Potatismos"),
                "1 kg potatis",
                Some(potato.id.get()),
                Some(1000.0)
            ),
            (None, "lingonsylt", Some(potato.id.get()), Some(12.04)),
        ]
    );
    assert_eq!(stored.created_at, old());
    assert!(stored.updated_at > old());
    make_old(&pool, id).await;

    set_ingredient_food(&pool, id, 0, "500 g nötfärs", None)
        .await
        .unwrap();

    let stored = get(&pool, id).await;
    assert_eq!(
        ingredient_rows(&stored),
        [
            (Some("Köttbullar"), "500 g nötfärs", None, None),
            (Some("Köttbullar"), "salt efter smak", None, None),
            (
                Some("Potatismos"),
                "1 kg potatis",
                Some(potato.id.get()),
                Some(1000.0)
            ),
            (None, "lingonsylt", Some(potato.id.get()), Some(12.04)),
        ]
    );
    assert_eq!(stored.created_at, old());
    assert!(stored.updated_at > old());

    assert_eq!(get(&pool, other).await, other_before);
}

#[sqlx::test]
async fn set_ingredient_food_changes_only_the_line_at_the_position() {
    let pool = pool().await;
    let salt = insert_food(&pool, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let id = create_recipe(
        &pool,
        &draft(
            "Ärtsoppa",
            vec![
                ingredient(None, "1 tsk salt", None),
                ingredient(None, "1 tsk salt", None),
            ],
            Vec::new(),
        ),
    )
    .await
    .unwrap();

    set_ingredient_food(
        &pool,
        id,
        1,
        "1 tsk salt",
        Some((salt.id, Grams::new(5.0).unwrap())),
    )
    .await
    .unwrap();

    assert_eq!(
        ingredient_rows(&get(&pool, id).await),
        [
            (None, "1 tsk salt", None, None),
            (None, "1 tsk salt", Some(salt.id.get()), Some(5.0)),
        ]
    );
}

#[sqlx::test]
async fn set_ingredient_food_of_a_missing_recipe_is_not_found() {
    let pool = pool().await;
    let (full, beef, _) = full_draft(&pool).await;
    let other = create_recipe(&pool, &full).await.unwrap();
    make_old(&pool, other).await;
    let before = get(&pool, other).await;
    let missing = RecipeId::new(other.get() + 1);

    let err = set_ingredient_food(
        &pool,
        missing,
        0,
        "500 g nötfärs",
        Some((beef.id, Grams::new(500.0).unwrap())),
    )
    .await
    .unwrap_err();

    assert!(
        matches!(err, Error::RecipeNotFound(id) if id == missing),
        "{err:?}"
    );
    assert_eq!(get(&pool, other).await, before);
    assert_eq!(count(&pool, "recipe").await, 1);
}

#[sqlx::test]
async fn set_ingredient_food_with_a_changed_ingredient_writes_nothing() {
    let pool = pool().await;
    let (full, beef, _) = full_draft(&pool).await;
    let id = create_recipe(&pool, &full).await.unwrap();
    make_old(&pool, id).await;
    let before = get(&pool, id).await;

    for (position, text) in [
        // A different text at the position.
        (1, "500 g nötfärs"),
        // A position past the end.
        (4, "lingonsylt"),
        (u32::MAX, "lingonsylt"),
    ] {
        let err = set_ingredient_food(
            &pool,
            id,
            position,
            text,
            Some((beef.id, Grams::new(100.0).unwrap())),
        )
        .await
        .unwrap_err();

        assert!(
            matches!(
                err,
                Error::IngredientChanged { recipe, position: p } if recipe == id && p == position
            ),
            "{position} {text:?}: {err:?}"
        );
        assert_eq!(get(&pool, id).await, before, "{position} {text:?}");
    }

    let err = set_ingredient_food(&pool, id, 0, "400 g nötfärs", None)
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::IngredientChanged { position: 0, .. }),
        "{err:?}"
    );
    assert_eq!(get(&pool, id).await, before);
}

#[sqlx::test]
async fn set_ingredient_food_compares_normalized_texts() {
    let pool = pool().await;
    let cream = insert_food(&pool, "Grädde", [340.0, 2.0, 3.0, 36.0]).await;
    let id = create_recipe(
        &pool,
        &draft(
            "Sås",
            vec![ingredient(None, "2 dl grädde", None)],
            Vec::new(),
        ),
    )
    .await
    .unwrap();
    execute(
        &pool,
        "UPDATE recipe_ingredient SET text = '2 dl' || char(13, 10) || 'grädde ' WHERE recipe_id = ?",
        id,
    )
    .await;

    set_ingredient_food(
        &pool,
        id,
        0,
        "2 dl\ngrädde",
        Some((cream.id, Grams::new(200.0).unwrap())),
    )
    .await
    .unwrap();

    let stored: (String, Option<i64>) =
        sqlx::query_as("SELECT text, food_id FROM recipe_ingredient WHERE recipe_id = ?")
            .bind(id.get())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, ("2 dl\r\ngrädde ".to_owned(), Some(cream.id.get())));
}

#[test]
fn normalize_ingredient_text_trims_and_normalizes_line_breaks() {
    assert_eq!(normalize_ingredient_text(" 2 dl grädde\t"), "2 dl grädde");
    assert_eq!(normalize_ingredient_text("2 dl\r\ngrädde "), "2 dl\ngrädde");
    assert_eq!(normalize_ingredient_text("a\rb\r\n\nc"), "a\nb\n\nc");
    assert_eq!(normalize_ingredient_text("\r\n"), "");
}

#[sqlx::test]
async fn set_ingredient_food_with_an_unknown_food_writes_nothing() {
    let pool = pool().await;
    let (full, _, _) = full_draft(&pool).await;
    let id = create_recipe(&pool, &full).await.unwrap();
    make_old(&pool, id).await;
    let before = get(&pool, id).await;

    let err = set_ingredient_food(
        &pool,
        id,
        1,
        "salt efter smak",
        Some((FoodId::new(999), Grams::new(5.0).unwrap())),
    )
    .await
    .unwrap_err();

    assert!(
        matches!(err, Error::UnknownFood(food) if food == FoodId::new(999)),
        "{err:?}"
    );
    assert_eq!(get(&pool, id).await, before);
}

#[sqlx::test]
async fn archived_recipe_can_be_matched_and_stays_archived() {
    let pool = pool().await;
    let (full, _, potato) = full_draft(&pool).await;
    let id = create_recipe(&pool, &full).await.unwrap();
    archive_recipe(&pool, id).await.unwrap();
    make_old(&pool, id).await;

    set_ingredient_food(
        &pool,
        id,
        3,
        "lingonsylt",
        Some((potato.id, Grams::new(50.0).unwrap())),
    )
    .await
    .unwrap();

    let stored = get(&pool, id).await;
    assert_eq!(
        ingredient_rows(&stored)[3],
        (None, "lingonsylt", Some(potato.id.get()), Some(50.0))
    );
    assert_eq!(stored.archived_at, Some(old()));
    assert!(stored.updated_at > old());
    assert_eq!(listed(&pool).await, []);
}
