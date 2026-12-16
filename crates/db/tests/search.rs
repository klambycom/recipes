//! Tests of `search_foods`. Foods are inserted with the unchecked query
//! functions: `just prepare` doesn't cover test code.

use recipe_db::{
    Error, InvalidFood, LIVSMEDELSVERKET_SNAPSHOT, SqlitePool, search_foods, sync_livsmedelsverket,
};
use recipe_domain::food::{Food, FoodSource};

const HEADER: &str = "number,name,name_en,kcal,protein_g,carbs_g,fat_g,version\n";

async fn pool() -> SqlitePool {
    let pool = recipe_db::connect_in_memory().await.unwrap();
    recipe_db::migrate(&pool).await.unwrap();
    pool
}

/// Inserts a Livsmedelsverket food and returns its id.
async fn insert(pool: &SqlitePool, name: &str, name_en: Option<&str>) -> i64 {
    insert_row(pool, "livsmedelsverket", name, name_en, 100.0).await
}

async fn insert_row(
    pool: &SqlitePool,
    source: &str,
    name: &str,
    name_en: Option<&str>,
    kcal: f64,
) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO food (source, source_id, name, name_en, kcal, protein_g, carbs_g, fat_g)
         VALUES (?, ?, ?, ?, ?, 1, 2, 3)
         RETURNING id",
    )
    .bind(source)
    .bind(name)
    .bind(name)
    .bind(name_en)
    .bind(kcal)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// A pool with a few foods.
async fn pool_with_foods() -> SqlitePool {
    let pool = pool().await;
    for (name, name_en) in [
        ("Mellanfil 1,5%", Some("Cultured milk 1.5% fat")),
        ("Mjölk fett 3% berikad", Some("Milk 3% fat fortified")),
        ("Mjölkchoklad", Some("Milk chocolate")),
        ("Ägg kokt", Some("Egg boiled")),
        ("Åkerbär", Some("Arctic raspberry")),
        ("Nötfärs", Some("Minced beef")),
        ("Havregryn", None),
    ] {
        insert(&pool, name, name_en).await;
    }
    pool
}

async fn search(pool: &SqlitePool, query: &str) -> Vec<String> {
    names(&search_foods(pool, query, 100).await.unwrap())
}

fn names(foods: &[Food]) -> Vec<String> {
    foods.iter().map(|food| food.name.clone()).collect()
}

fn csv(rows: &[&str]) -> String {
    let mut text = HEADER.to_owned();
    for row in rows {
        text.push_str(row);
        text.push('\n');
    }
    text
}

#[sqlx::test]
async fn returns_the_whole_food() {
    let pool = pool().await;
    let id = insert(&pool, "Nötfärs", Some("Minced beef")).await;

    let foods = search_foods(&pool, "nötfärs", 10).await.unwrap();

    assert_eq!(foods.len(), 1);
    let food = &foods[0];
    assert_eq!(food.id.get(), id);
    assert_eq!(food.source, FoodSource::Livsmedelsverket);
    assert_eq!(food.name, "Nötfärs");
    assert_eq!(food.name_en.as_deref(), Some("Minced beef"));
    assert_eq!(
        (
            food.nutrients.kcal(),
            food.nutrients.protein_g(),
            food.nutrients.carbs_g(),
            food.nutrients.fat_g()
        ),
        (100.0, 1.0, 2.0, 3.0)
    );

    pool.close().await;
}

#[sqlx::test]
async fn matches_in_the_middle_of_a_word() {
    let pool = pool_with_foods().await;

    assert_eq!(search(&pool, "fil").await, ["Mellanfil 1,5%"]);
    assert_eq!(search(&pool, "färs").await, ["Nötfärs"]);

    pool.close().await;
}

#[sqlx::test]
async fn matches_non_ascii_letters_without_case() {
    let pool = pool_with_foods().await;

    assert_eq!(search(&pool, "ÄGG").await, ["Ägg kokt"]);
    assert_eq!(search(&pool, "ägg").await, ["Ägg kokt"]);
    assert_eq!(search(&pool, "åkerbär").await, ["Åkerbär"]);
    assert_eq!(search(&pool, "ÅKERBÄR").await, ["Åkerbär"]);

    pool.close().await;
}

#[sqlx::test]
async fn keeps_diacritics_distinct() {
    let pool = pool_with_foods().await;

    assert_eq!(search(&pool, "akerbar").await, Vec::<String>::new());
    assert_eq!(search(&pool, "agg").await, Vec::<String>::new());
    assert_eq!(search(&pool, "mjolk").await, Vec::<String>::new());

    pool.close().await;
}

#[sqlx::test]
async fn matches_the_english_name() {
    let pool = pool_with_foods().await;

    assert_eq!(search(&pool, "raspberry").await, ["Åkerbär"]);
    assert_eq!(search(&pool, "beef").await, ["Nötfärs"]);

    pool.close().await;
}

#[sqlx::test]
async fn a_food_without_an_english_name_matches_its_swedish_name() {
    let pool = pool_with_foods().await;

    assert_eq!(search(&pool, "havre").await, ["Havregryn"]);

    pool.close().await;
}

#[sqlx::test]
async fn every_word_must_match_in_any_order() {
    let pool = pool_with_foods().await;

    assert_eq!(
        search(&pool, "berikad mjölk").await,
        ["Mjölk fett 3% berikad"]
    );
    assert_eq!(
        search(&pool, "mjölk berikad").await,
        ["Mjölk fett 3% berikad"]
    );
    // One word in the Swedish name, the other only in the English name.
    assert_eq!(search(&pool, "mjölk chocolate").await, ["Mjölkchoklad"]);
    assert_eq!(search(&pool, "mjölk nothing").await, Vec::<String>::new());

    pool.close().await;
}

#[sqlx::test]
async fn ranks_the_results() {
    let pool = pool_with_foods().await;

    assert_eq!(
        search(&pool, "mjölk").await,
        ["Mjölk fett 3% berikad", "Mjölkchoklad"]
    );
    // "Milk" is only in the English names.
    assert_eq!(
        search(&pool, "milk").await,
        ["Mjölkchoklad", "Mellanfil 1,5%", "Mjölk fett 3% berikad"]
    );

    pool.close().await;
}

#[sqlx::test]
async fn ranks_a_compound_ending_first() {
    let pool = pool().await;
    for name in ["Mjölkchoklad", "Mjölblandning rågsikt", "Vetemjöl"] {
        insert(&pool, name, None).await;
    }

    // A first word ending with "mjöl" (group 2) comes before names
    // starting with it (group 3).
    assert_eq!(
        search(&pool, "mjöl").await,
        ["Vetemjöl", "Mjölkchoklad", "Mjölblandning rågsikt"]
    );

    pool.close().await;
}

#[sqlx::test]
async fn leaves_out_removed_foods() {
    let pool = pool_with_foods().await;
    sqlx::query("UPDATE food SET removed_at = '2026-12-14T00:00:00Z' WHERE name = 'Mjölkchoklad'")
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(search(&pool, "mjölk").await, ["Mjölk fett 3% berikad"]);

    pool.close().await;
}

#[sqlx::test]
async fn drops_short_words() {
    let pool = pool_with_foods().await;

    assert_eq!(search(&pool, "ål fil").await, ["Mellanfil 1,5%"]);
    assert_eq!(search(&pool, "fil 3").await, ["Mellanfil 1,5%"]);
    for query in ["", "   ", "te", "ål", "te ål\tä"] {
        assert_eq!(
            search(&pool, query).await,
            Vec::<String>::new(),
            "{query:?}"
        );
    }

    pool.close().await;
}

#[sqlx::test]
async fn fts_syntax_is_plain_text() {
    let pool = pool_with_foods().await;
    let quoted = insert(&pool, r#"Ost "Präst" AND fil*"#, None).await;

    for query in [
        r#"""#, r#""""#, r#"fil""#, "fil*", "AND", "OR fil", "NEAR(fil", "-fil", "fil)", "^fil",
        "name:fil", "{name}", "ab\0", "mjö\0lk", "fil\0*",
    ] {
        search_foods(&pool, query, 10)
            .await
            .unwrap_or_else(|err| panic!("{query:?}: {err:?}"));
    }
    let found = search_foods(&pool, r#""Präst""#, 10).await.unwrap();
    assert_eq!(
        found.iter().map(|food| food.id.get()).collect::<Vec<_>>(),
        [quoted]
    );
    assert_eq!(search(&pool, "AND fil*").await, [r#"Ost "Präst" AND fil*"#]);
    assert_ne!(search(&pool, "mjölk").await, Vec::<String>::new());
    assert_eq!(search(&pool, "mjö\0lk").await, search(&pool, "mjölk").await);

    pool.close().await;
}

#[sqlx::test]
async fn respects_the_limit() {
    let pool = pool_with_foods().await;

    assert_eq!(
        names(&search_foods(&pool, "mjölk", 1).await.unwrap()),
        ["Mjölk fett 3% berikad"]
    );
    assert_eq!(
        search_foods(&pool, "mjölk", 0).await.unwrap(),
        Vec::<Food>::new()
    );

    pool.close().await;
}

#[sqlx::test]
async fn a_corrupt_food_is_an_error_naming_it() {
    let pool = pool().await;
    let unknown = insert_row(&pool, "elsewhere", "Mjölk", None, 1.0).await;

    let err = search_foods(&pool, "mjölk", 10).await.unwrap_err();
    assert!(
        matches!(&err, Error::InvalidFood { id, reason: InvalidFood::Source(_) } if id.get() == unknown),
        "{err:?}"
    );
    assert_eq!(err.to_string(), format!("stored food {unknown} is invalid"));

    pool.close().await;

    let pool = self::pool().await;
    let negative = insert_row(&pool, "livsmedelsverket", "Mjölk", None, -1.0).await;

    let err = search_foods(&pool, "mjölk", 10).await.unwrap_err();
    assert!(
        matches!(&err, Error::InvalidFood { id, reason: InvalidFood::Nutrients(_) } if id.get() == negative),
        "{err:?}"
    );

    pool.close().await;
}

#[sqlx::test]
async fn the_index_follows_sync() {
    let pool = pool().await;
    sync_livsmedelsverket(
        &pool,
        &csv(&[
            "1,Nötfärs,Minced beef,224,18.5,0,16.8,2026-07-01T00:00:00",
            "2,Äpple,Apple,52,0.3,11.4,0.2,2026-07-01T00:00:00",
            "3,Vatten,Water,0,0,0,0,2026-07-01T00:00:00",
        ]),
    )
    .await
    .unwrap();
    assert_eq!(search(&pool, "äpple").await, ["Äpple"]);
    assert_eq!(search(&pool, "vatten").await, ["Vatten"]);

    // 2 is renamed and 3 is removed.
    sync_livsmedelsverket(
        &pool,
        &csv(&[
            "1,Nötfärs,Minced beef,224,18.5,0,16.8,2026-07-01T00:00:00",
            "2,Päron,Pear,52,0.3,11.4,0.2,2026-08-01T00:00:00",
        ]),
    )
    .await
    .unwrap();
    assert_eq!(search(&pool, "päron").await, ["Päron"]);
    assert_eq!(search(&pool, "pear").await, ["Päron"]);
    assert_eq!(search(&pool, "äpple").await, Vec::<String>::new());
    assert_eq!(search(&pool, "apple").await, Vec::<String>::new());
    assert_eq!(search(&pool, "vatten").await, Vec::<String>::new());

    // 3 comes back.
    sync_livsmedelsverket(
        &pool,
        &csv(&[
            "1,Nötfärs,Minced beef,224,18.5,0,16.8,2026-07-01T00:00:00",
            "2,Päron,Pear,52,0.3,11.4,0.2,2026-08-01T00:00:00",
            "3,Vatten,Water,0,0,0,0,2026-09-01T00:00:00",
        ]),
    )
    .await
    .unwrap();
    assert_eq!(search(&pool, "vatten").await, ["Vatten"]);

    pool.close().await;
}

#[sqlx::test]
async fn the_committed_snapshot_ranks_mjolk_first() {
    let pool = pool().await;
    sync_livsmedelsverket(&pool, LIVSMEDELSVERKET_SNAPSHOT)
        .await
        .unwrap();

    let foods = search_foods(&pool, "mjölk", 20).await.unwrap();

    let first = foods.first().expect("no foods found for \"mjölk\"");
    let first_word = first.name.split_whitespace().next().unwrap();
    assert_eq!(first_word, "Mjölk", "{:?}", names(&foods));

    pool.close().await;
}

#[sqlx::test]
async fn the_committed_snapshot_ranks_compound_endings() {
    let pool = pool().await;
    sync_livsmedelsverket(&pool, LIVSMEDELSVERKET_SNAPSHOT)
        .await
        .unwrap();

    let flours = names(&search_foods(&pool, "mjöl", 10).await.unwrap());
    assert!(flours.iter().any(|name| name == "Vetemjöl"), "{flours:?}");

    // "Gris" has fewer than 2 characters before "ris", so it isn't a
    // compound ending.
    let rice = names(&search_foods(&pool, "ris", 1000).await.unwrap());
    let havreris = rice
        .iter()
        .position(|name| name == "Havreris kokt m. salt")
        .unwrap_or_else(|| panic!("no \"Havreris kokt m. salt\" in {rice:?}"));
    let first_gris = rice
        .iter()
        .position(|name| name.starts_with("Gris"))
        .unwrap_or_else(|| panic!("no \"Gris …\" in {rice:?}"));
    assert!(havreris < first_gris, "{rice:?}");

    pool.close().await;
}
