//! Tests of the batch functions. Foods are inserted, and rows are changed
//! with the unchecked query functions: `just prepare` doesn't cover test
//! code.

use jiff::civil::{Date, date};
use recipe_db::{
    Batch, Error, InvalidBatch, SqlitePool, archive_recipe, cook_recipe, create_recipe,
    delete_batch, list_batches, set_ingredient_food, update_recipe,
};
use recipe_domain::food::FoodId;
use recipe_domain::recipe::{
    BatchId, Grams, IngredientDraft, RecipeDraft, RecipeId, RecipeName, Servings, Times,
};

async fn pool() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

/// Inserts a Livsmedelsverket food with the given values per 100 g and
/// returns its id.
async fn insert_food(pool: &SqlitePool, name: &str, nutrients: [f64; 4]) -> FoodId {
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
    FoodId::new(id)
}

fn servings(value: u32) -> Servings {
    Servings::new(value).unwrap()
}

fn ingredient(text: &str, food: Option<(FoodId, f64)>) -> IngredientDraft {
    IngredientDraft::new(
        None,
        text,
        food.map(|(food, grams)| (food, Grams::new(grams).unwrap())),
    )
    .unwrap()
}

/// A draft with 4 servings and no description, source URL, times or steps.
fn draft(name: &str, ingredients: Vec<IngredientDraft>) -> RecipeDraft {
    RecipeDraft {
        name: RecipeName::new(name).unwrap(),
        description: None,
        servings: servings(4),
        source_url: None,
        times: Times::default(),
        ingredients,
        steps: Vec::new(),
    }
}

/// A recipe for 4 servings with 200 g of a food (100 kcal, 10 g protein,
/// 20 g carbs and 5 g fat per 100 g) and one unmatched line.
async fn soup(pool: &SqlitePool) -> (RecipeId, FoodId) {
    let food = insert_food(pool, "Ärtor", [100.0, 10.0, 20.0, 5.0]).await;
    let id = create_recipe(
        pool,
        &draft(
            "Ärtsoppa",
            vec![
                ingredient("200 g ärtor", Some((food, 200.0))),
                ingredient("salt", None),
            ],
        ),
    )
    .await
    .unwrap();
    (id, food)
}

fn day(day: i8) -> Date {
    date(2026, 12, day)
}

async fn cook(pool: &SqlitePool, recipe: RecipeId, made: u32, portions: u32, on: Date) -> BatchId {
    cook_recipe(pool, recipe, servings(made), servings(portions), on)
        .await
        .unwrap()
}

async fn batches(pool: &SqlitePool, recipe: RecipeId) -> Vec<Batch> {
    list_batches(pool, recipe).await.unwrap()
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{actual} is not {expected}"
    );
}

/// Checks a batch's totals and per-portion values, as kcal, protein, carbs
/// and fat.
fn assert_nutrition(batch: &Batch, total: [f64; 4], per_portion: [f64; 4]) {
    let nutrition = &batch.nutrition;
    for (actual, expected) in [
        (nutrition.total.kcal, total[0]),
        (nutrition.total.protein_g, total[1]),
        (nutrition.total.carbs_g, total[2]),
        (nutrition.total.fat_g, total[3]),
        (nutrition.per_serving.kcal, per_portion[0]),
        (nutrition.per_serving.protein_g, per_portion[1]),
        (nutrition.per_serving.carbs_g, per_portion[2]),
        (nutrition.per_serving.fat_g, per_portion[3]),
    ] {
        assert_close(actual, expected);
    }
}

#[sqlx::test]
async fn cooking_stores_the_scaled_totals_and_counts() {
    let pool = pool().await;
    let (recipe, _) = soup(&pool).await;

    let id = cook(&pool, recipe, 6, 5, day(20)).await;

    let list = batches(&pool, recipe).await;
    assert_eq!(list.len(), 1);
    let batch = &list[0];
    assert_eq!(batch.id, id);
    assert_eq!(batch.recipe_id, recipe);
    assert_eq!(batch.cooked_on, day(20));
    assert_eq!(batch.made_servings, servings(6));
    assert_eq!(batch.portions, servings(5));
    // 6 of 4 servings: 300 g of the food.
    assert_nutrition(batch, [300.0, 30.0, 60.0, 15.0], [60.0, 6.0, 12.0, 3.0]);
    assert_eq!(batch.ingredients, 2);
    assert_eq!(batch.nutrition.unmatched, 1);
    let age = jiff::Timestamp::now().duration_since(batch.created_at);
    assert!(age.as_secs() < 60, "{age:?}");
}

#[sqlx::test]
async fn later_recipe_changes_do_not_change_a_batch() {
    let pool = pool().await;
    let (recipe, food) = soup(&pool).await;
    cook(&pool, recipe, 4, 4, day(20)).await;
    let before = batches(&pool, recipe).await;

    // Match the unmatched line, change the food and replace the recipe.
    set_ingredient_food(
        &pool,
        recipe,
        1,
        "salt",
        Some((food, Grams::new(50.0).unwrap())),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE food SET kcal = 500 WHERE id = ?")
        .bind(food.get())
        .execute(&pool)
        .await
        .unwrap();
    update_recipe(
        &pool,
        recipe,
        &draft(
            "Ny soppa",
            vec![ingredient("1 kg ärtor", Some((food, 1000.0)))],
        ),
    )
    .await
    .unwrap();

    assert_eq!(batches(&pool, recipe).await, before);
    assert_nutrition(
        &before[0],
        [200.0, 20.0, 40.0, 10.0],
        [50.0, 5.0, 10.0, 2.5],
    );
}

#[sqlx::test]
async fn recipes_without_nutrition_give_zeros_and_counts() {
    let pool = pool().await;
    let unmatched = create_recipe(
        &pool,
        &draft(
            "Sallad",
            vec![ingredient("sallad", None), ingredient("olja", None)],
        ),
    )
    .await
    .unwrap();
    let empty = create_recipe(&pool, &draft("Tomt", Vec::new()))
        .await
        .unwrap();

    cook(&pool, unmatched, 2, 3, day(20)).await;
    cook(&pool, empty, 1, 1, day(20)).await;

    let batch = &batches(&pool, unmatched).await[0];
    assert_nutrition(batch, [0.0; 4], [0.0; 4]);
    assert_eq!(batch.ingredients, 2);
    assert_eq!(batch.nutrition.unmatched, 2);

    let batch = &batches(&pool, empty).await[0];
    assert_nutrition(batch, [0.0; 4], [0.0; 4]);
    assert_eq!(batch.ingredients, 0);
    assert_eq!(batch.nutrition.unmatched, 0);
}

#[sqlx::test]
async fn cooking_an_unknown_recipe_is_not_found() {
    let pool = pool().await;
    let missing = RecipeId::new(42);

    let err = cook_recipe(&pool, missing, servings(1), servings(1), day(20))
        .await
        .unwrap_err();

    assert!(
        matches!(err, Error::RecipeNotFound(id) if id == missing),
        "{err:?}"
    );
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM batch")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[sqlx::test]
async fn archived_recipe_can_be_cooked() {
    let pool = pool().await;
    let (recipe, _) = soup(&pool).await;
    archive_recipe(&pool, recipe).await.unwrap();

    let id = cook(&pool, recipe, 4, 2, day(20)).await;

    let list = batches(&pool, recipe).await;
    assert_eq!(list.iter().map(|batch| batch.id).collect::<Vec<_>>(), [id]);
}

#[sqlx::test]
async fn list_is_newest_first_and_only_the_recipes_batches() {
    let pool = pool().await;
    let (recipe, _) = soup(&pool).await;
    let other = create_recipe(&pool, &draft("Annat", Vec::new()))
        .await
        .unwrap();

    let older = cook(&pool, recipe, 4, 4, day(10)).await;
    let first_newest = cook(&pool, recipe, 4, 4, day(21)).await;
    cook(&pool, other, 1, 1, day(22)).await;
    let second_newest = cook(&pool, recipe, 4, 4, day(21)).await;
    let middle = cook(&pool, recipe, 4, 4, day(15)).await;

    let ids: Vec<BatchId> = batches(&pool, recipe)
        .await
        .into_iter()
        .map(|batch| batch.id)
        .collect();
    assert_eq!(ids, [second_newest, first_newest, middle, older]);
}

#[sqlx::test]
async fn list_of_an_unknown_recipe_is_empty() {
    let pool = pool().await;

    assert_eq!(batches(&pool, RecipeId::new(42)).await, []);
}

#[sqlx::test]
async fn delete_removes_the_batch_and_returns_its_recipe() {
    let pool = pool().await;
    let (recipe, _) = soup(&pool).await;
    let deleted = cook(&pool, recipe, 4, 4, day(20)).await;
    let kept = cook(&pool, recipe, 4, 4, day(21)).await;

    assert_eq!(delete_batch(&pool, deleted).await.unwrap(), recipe);

    let ids: Vec<BatchId> = batches(&pool, recipe)
        .await
        .into_iter()
        .map(|batch| batch.id)
        .collect();
    assert_eq!(ids, [kept]);
    let err = delete_batch(&pool, deleted).await.unwrap_err();
    assert!(
        matches!(err, Error::BatchNotFound(id) if id == deleted),
        "{err:?}"
    );
}

#[sqlx::test]
async fn deleting_an_unknown_batch_is_not_found() {
    let pool = pool().await;
    let missing = BatchId::new(42);

    let err = delete_batch(&pool, missing).await.unwrap_err();

    assert!(
        matches!(err, Error::BatchNotFound(id) if id == missing),
        "{err:?}"
    );
}

#[sqlx::test]
async fn corrupt_date_or_timestamp_is_an_error_in_list() {
    for (sql, expected_field) in [
        ("UPDATE batch SET cooked_on = 'x' WHERE id = ?", "cooked_on"),
        (
            "UPDATE batch SET created_at = 'x' WHERE id = ?",
            "created_at",
        ),
    ] {
        let pool = pool().await;
        let (recipe, _) = soup(&pool).await;
        let id = cook(&pool, recipe, 4, 4, day(20)).await;
        sqlx::query(sql)
            .bind(id.get())
            .execute(&pool)
            .await
            .unwrap();

        let err = list_batches(&pool, recipe).await.unwrap_err();

        assert!(
            matches!(
                &err,
                Error::InvalidBatch {
                    id: bad,
                    reason: InvalidBatch::Date { field, value, .. }
                        | InvalidBatch::Timestamp { field, value, .. },
                } if *bad == id && *field == expected_field && value == "x"
            ),
            "{sql}: {err:?}"
        );
    }
}

#[sqlx::test]
async fn out_of_range_counts_are_an_error_in_list() {
    for (sql, expected_field) in [
        ("UPDATE batch SET portions = 0 WHERE id = ?", "portions"),
        (
            "UPDATE batch SET made_servings = 5000000000 WHERE id = ?",
            "made_servings",
        ),
        (
            "UPDATE batch SET ingredients = -1 WHERE id = ?",
            "ingredients",
        ),
        ("UPDATE batch SET unmatched = 3 WHERE id = ?", "unmatched"),
    ] {
        let pool = pool().await;
        let (recipe, _) = soup(&pool).await;
        let id = cook(&pool, recipe, 4, 4, day(20)).await;
        sqlx::query("PRAGMA ignore_check_constraints = ON")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(sql)
            .bind(id.get())
            .execute(&pool)
            .await
            .unwrap();

        let err = list_batches(&pool, recipe).await.unwrap_err();

        assert!(
            matches!(
                &err,
                Error::InvalidBatch {
                    id: bad,
                    reason: InvalidBatch::OutOfRange { field, .. },
                } if *bad == id && *field == expected_field
            ),
            "{sql}: {err:?}"
        );
    }
}

#[sqlx::test]
async fn check_constraints_reject_invalid_batches() {
    let pool = pool().await;
    let (recipe, _) = soup(&pool).await;
    let id = cook(&pool, recipe, 4, 4, day(20)).await;

    for sql in [
        "UPDATE batch SET made_servings = 0 WHERE id = ?",
        "UPDATE batch SET portions = 0 WHERE id = ?",
        "UPDATE batch SET kcal = -1 WHERE id = ?",
        "UPDATE batch SET unmatched = ingredients + 1 WHERE id = ?",
        "UPDATE batch SET recipe_id = 42 WHERE id = ?",
    ] {
        let result = sqlx::query(sql).bind(id.get()).execute(&pool).await;
        assert!(result.is_err(), "{sql} was accepted");
    }
}
