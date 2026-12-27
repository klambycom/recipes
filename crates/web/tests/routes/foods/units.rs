//! The food page and its units: adding, changing and deleting them.

use axum::http::{StatusCode, header};
use recipe_db::SqlitePool;
use recipe_domain::food::FoodId;
use recipe_domain::recipe::Grams;
use recipe_domain::unit::UnitName;

use crate::support::{
    TestResponse, app, assert_contains, assert_full_page, assert_in_order, assert_lacks, database,
    get, header, insert_food, post_form,
};

/// Adds a unit to a food and returns its id.
pub(crate) async fn add_unit(db: &SqlitePool, food: FoodId, name: &str, grams: f64) -> i64 {
    recipe_db::add_food_unit(
        db,
        food,
        &UnitName::new(name).unwrap(),
        Grams::new(grams).unwrap(),
    )
    .await
    .unwrap()
    .get()
}

/// The food's units as name and grams, in list order.
pub(crate) async fn units(db: &SqlitePool, food: FoodId) -> Vec<(String, f64)> {
    recipe_db::list_food_units(db, food)
        .await
        .unwrap()
        .into_iter()
        .map(|unit| (unit.name.as_str().to_owned(), unit.grams.get()))
        .collect()
}

/// A field of a unit form on the food page, up to its `required`, so a test
/// can check the value. `key` is the unit's id, or `new` for "Add unit".
fn unit_input(key: &str, field: &str, value: &str) -> String {
    let inputmode = if field == "grams" {
        r#" inputmode="decimal""#
    } else {
        ""
    };
    format!(
        r#"<input id="unit-{key}-{field}" name="{field}" type="text"{inputmode} autocomplete="off" value="{value}" required"#
    )
}

#[tokio::test]
async fn food_page_shows_the_food_its_nutrients_and_units() {
    let db = database().await;
    let food = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    sqlx::query("UPDATE food SET name_en = 'Crushed tomatoes' WHERE id = ?")
        .bind(food.get())
        .execute(&db)
        .await
        .unwrap();
    let paket = add_unit(&db, food, "paket", 500.0).await;
    let burk = add_unit(&db, food, "burk", 400.0).await;
    let dl = add_unit(&db, food, "dl", 102.5).await;
    let id = food.get();

    let response = get(app(&db), &format!("/foods/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Krossade tomater – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            "<h1>Krossade tomater</h1>",
            r#"<p class="food-name-en" lang="en">Crushed tomatoes</p>"#,
            "<h2>Nutrients per 100 g</h2>",
            r#"<tr><th scope="row">Energy</th><td>24 kcal</td></tr>"#,
            r#"<tr><th scope="row">Protein</th><td>1.2 g</td></tr>"#,
            r#"<tr><th scope="row">Carbs</th><td>3.5 g</td></tr>"#,
            r#"<tr><th scope="row">Fat</th><td>0.2 g</td></tr>"#,
            "<h2>Units</h2>",
            &format!(r#"<form method="post" action="/foods/{id}/units/{burk}">"#),
            &unit_input(&burk.to_string(), "name", "burk"),
            &unit_input(&burk.to_string(), "grams", "400"),
            &format!(
                r#"formaction="/foods/{id}/units/{burk}/delete" formnovalidate>Delete</button>"#
            ),
            &format!(r#"<form method="post" action="/foods/{id}/units/{dl}">"#),
            &unit_input(&dl.to_string(), "name", "dl"),
            &unit_input(&dl.to_string(), "grams", "102.5"),
            &format!(r#"<form method="post" action="/foods/{id}/units/{paket}">"#),
            &unit_input(&paket.to_string(), "name", "paket"),
            &unit_input(&paket.to_string(), "grams", "500"),
            "<h2>Add unit</h2>",
            &format!(r#"<form method="post" action="/foods/{id}/units">"#),
            &unit_input("new", "name", ""),
            &unit_input("new", "grams", ""),
            r#"<button type="submit">Add unit</button>"#,
        ],
    );
    assert_lacks(&response, "Removed from Livsmedelsverket");
    assert_lacks(&response, "No units yet.");
    assert_lacks(&response, "aria-invalid");
}

#[tokio::test]
async fn food_page_without_units_or_english_name_says_so() {
    let db = database().await;
    let food = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;

    let response = get(app(&db), &format!("/foods/{}", food.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "No units yet.");
    assert_lacks(&response, "food-name-en");
    assert_lacks(&response, "food-units");
    assert_contains(&response, &unit_input("new", "name", ""));
}

#[tokio::test]
async fn food_page_of_a_removed_food_has_a_note_and_editable_units() {
    let db = database().await;
    let food = insert_food(&db, "Gammal ost", [350.0, 25.0, 0.0, 28.0]).await;
    let bit = add_unit(&db, food, "bit", 20.0).await;
    sqlx::query("UPDATE food SET removed_at = '2026-01-01T00:00:00Z' WHERE id = ?")
        .bind(food.get())
        .execute(&db)
        .await
        .unwrap();
    let id = food.get();

    let response = get(app(&db), &format!("/foods/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>Gammal ost</h1>",
            r#"<p class="food-removed">Removed from Livsmedelsverket."#,
            "<h2>Units</h2>",
            &unit_input(&bit.to_string(), "name", "bit"),
        ],
    );

    let uri = format!("/foods/{id}/units/{bit}");
    let response = post_form(app(&db), &uri, &[("name", "bit"), ("grams", "25")]).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let uri = format!("/foods/{id}/units");
    let response = post_form(app(&db), &uri, &[("name", "skiva"), ("grams", "10")]).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        units(&db, food).await,
        [("bit".to_owned(), 25.0), ("skiva".to_owned(), 10.0)]
    );

    let uri = format!("/foods/{id}/units/{bit}/delete");
    let response = post_form(app(&db), &uri, &[]).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(units(&db, food).await, [("skiva".to_owned(), 10.0)]);
}

#[tokio::test]
async fn adding_a_unit_stores_it_and_redirects_to_the_food_page() {
    let db = database().await;
    let food = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.2]).await;
    let id = food.get();

    let response = post_form(
        app(&db),
        &format!("/foods/{id}/units"),
        &[("name", "  stor   burk. "), ("grams", "1,5")],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert_eq!(units(&db, food).await, [("stor burk".to_owned(), 1.5)]);

    let page = get(app(&db), &format!("/foods/{id}")).await;
    let unit = recipe_db::list_food_units(&db, food).await.unwrap()[0]
        .id
        .get()
        .to_string();
    assert_contains(&page, &unit_input(&unit, "name", "stor burk"));
    assert_contains(&page, &unit_input(&unit, "grams", "1.5"));
}

pub(crate) const NAME_EMPTY: &str = "Enter a name.";
const NAME_TOO_LONG: &str = "The name can be at most 30 characters.";
pub(crate) const NAME_BUILT_IN: &str = "g, hg and kg are built in. Choose another name.";
const NAME_DUPLICATE: &str = "This food already has a unit with that name.";
pub(crate) const GRAMS_INVALID: &str = "Grams must be a number greater than 0.";

/// Checks that a unit field shows the typed value, and the message if any.
#[track_caller]
fn assert_unit_field(
    response: &TestResponse,
    key: &str,
    field: &str,
    value: &str,
    message: Option<&str>,
) {
    let input = unit_input(key, field, value);
    match message {
        Some(message) => {
            assert_contains(
                response,
                &format!(
                    r#"{input} aria-invalid="true" aria-describedby="unit-{key}-{field}-error">"#
                ),
            );
            assert_contains(
                response,
                &format!(r#"<small id="unit-{key}-{field}-error">{message}</small>"#),
            );
        }
        None => assert_contains(response, &format!("{input}>")),
    }
}

#[tokio::test]
async fn adding_an_invalid_unit_shows_the_page_again_with_the_typed_values() {
    let db = database().await;
    let food = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;
    add_unit(&db, food, "Burk", 400.0).await;
    add_unit(&db, food, "ägg", 55.0).await;
    let before = units(&db, food).await;
    let long = "a".repeat(31);
    let cases = [
        ("", "55", Some(NAME_EMPTY), None),
        ("   ", "55", Some(NAME_EMPTY), None),
        ("..", "55", Some(NAME_EMPTY), None),
        (long.as_str(), "55", Some(NAME_TOO_LONG), None),
        ("G", "55", Some(NAME_BUILT_IN), None),
        ("kg.", "55", Some(NAME_BUILT_IN), None),
        ("burk", "55", Some(NAME_DUPLICATE), None),
        ("Ägg", "55", Some(NAME_DUPLICATE), None),
        ("st", "0", None, Some(GRAMS_INVALID)),
        ("st", "-1", None, Some(GRAMS_INVALID)),
        ("st", "abc", None, Some(GRAMS_INVALID)),
        ("st", "NaN", None, Some(GRAMS_INVALID)),
        ("st", "inf", None, Some(GRAMS_INVALID)),
        ("st", "", None, Some(GRAMS_INVALID)),
        ("", "abc", Some(NAME_EMPTY), Some(GRAMS_INVALID)),
    ];

    for (name, grams, name_error, grams_error) in cases {
        let response = post_form(
            app(&db),
            &format!("/foods/{}/units", food.get()),
            &[("name", name), ("grams", grams)],
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name:?} {grams:?}"
        );
        assert_full_page(&response);
        assert_contains(&response, "<h1>Ägg</h1>");
        assert_unit_field(&response, "new", "name", name, name_error);
        assert_unit_field(&response, "new", "grams", grams, grams_error);
        assert_eq!(units(&db, food).await, before, "{name:?} {grams:?}");
    }
}

#[tokio::test]
async fn adding_a_unit_with_a_missing_field_shows_messages() {
    let db = database().await;
    let food = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;

    let response = post_form(app(&db), &format!("/foods/{}/units", food.get()), &[]).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_unit_field(&response, "new", "name", "", Some(NAME_EMPTY));
    assert_unit_field(&response, "new", "grams", "", Some(GRAMS_INVALID));
    assert_eq!(units(&db, food).await, []);
}

#[tokio::test]
async fn changing_a_unit_stores_it_and_redirects_to_the_food_page() {
    let db = database().await;
    let food = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.2]).await;
    let burk = add_unit(&db, food, "burk", 400.0).await;
    add_unit(&db, food, "paket", 500.0).await;
    let id = food.get();

    // Its own name in another case is allowed.
    let response = post_form(
        app(&db),
        &format!("/foods/{id}/units/{burk}"),
        &[("name", "Burk."), ("grams", "390,5")],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert_eq!(
        units(&db, food).await,
        [("Burk".to_owned(), 390.5), ("paket".to_owned(), 500.0)]
    );
}

#[tokio::test]
async fn changing_a_unit_to_invalid_values_shows_them_in_its_form() {
    let db = database().await;
    let food = insert_food(&db, "Vetemjöl", [340.0, 10.0, 70.0, 1.5]).await;
    let burk = add_unit(&db, food, "burk", 400.0).await;
    let dl = add_unit(&db, food, "dl", 60.0).await;
    let before = units(&db, food).await;
    let cases = [
        ("BURK", "70", Some(NAME_DUPLICATE), None),
        ("", "70", Some(NAME_EMPTY), None),
        ("hg", "70", Some(NAME_BUILT_IN), None),
        ("dl", "0", None, Some(GRAMS_INVALID)),
        ("dl", "1,5,3", None, Some(GRAMS_INVALID)),
    ];

    for (name, grams, name_error, grams_error) in cases {
        let response = post_form(
            app(&db),
            &format!("/foods/{}/units/{dl}", food.get()),
            &[("name", name), ("grams", grams)],
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name:?} {grams:?}"
        );
        assert_full_page(&response);
        let dl = dl.to_string();
        assert_unit_field(&response, &dl, "name", name, name_error);
        assert_unit_field(&response, &dl, "grams", grams, grams_error);
        // The other forms keep their stored or empty values.
        let burk = burk.to_string();
        assert_unit_field(&response, &burk, "name", "burk", None);
        assert_unit_field(&response, &burk, "grams", "400", None);
        assert_unit_field(&response, "new", "name", "", None);
        assert_eq!(units(&db, food).await, before, "{name:?} {grams:?}");
    }
}

#[tokio::test]
async fn deleting_a_unit_removes_it_and_redirects_to_the_food_page() {
    let db = database().await;
    let food = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.2]).await;
    let burk = add_unit(&db, food, "burk", 400.0).await;
    add_unit(&db, food, "paket", 500.0).await;
    let id = food.get();

    // The Delete button posts the unit's form fields too; they are ignored.
    let response = post_form(
        app(&db),
        &format!("/foods/{id}/units/{burk}/delete"),
        &[("name", ""), ("grams", "abc")],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert_eq!(units(&db, food).await, [("paket".to_owned(), 500.0)]);
}

#[tokio::test]
async fn food_routes_return_404_for_unknown_or_malformed_ids() {
    let db = database().await;
    let food = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;
    let other = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let st = add_unit(&db, food, "st", 55.0).await;
    let dl = add_unit(&db, other, "dl", 103.0).await;
    let id = food.get();
    assert_eq!(
        get(app(&db), &format!("/foods/{id}")).await.status,
        StatusCode::OK
    );

    for uri in [
        "/foods/999".to_owned(),
        "/foods/abc".to_owned(),
        "/foods/1.5".to_owned(),
        "/foods/99999999999999999999".to_owned(),
        format!("/foods/+{id}"),
        format!("/foods/00{id}"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }

    let valid = [("name", "bit"), ("grams", "10")];
    let invalid = [("name", ""), ("grams", "0")];
    let posts = [
        // An unknown or malformed food.
        "/foods/999/units".to_owned(),
        "/foods/abc/units".to_owned(),
        format!("/foods/+{id}/units"),
        format!("/foods/999/units/{st}"),
        format!("/foods/999/units/{st}/delete"),
        // A unit of another food.
        format!("/foods/{id}/units/{dl}"),
        format!("/foods/{id}/units/{dl}/delete"),
        // An unknown or malformed unit.
        format!("/foods/{id}/units/999"),
        format!("/foods/{id}/units/999/delete"),
        format!("/foods/{id}/units/abc"),
        format!("/foods/{id}/units/abc/delete"),
        format!("/foods/{id}/units/+{st}"),
        format!("/foods/{id}/units/0{st}/delete"),
    ];
    for uri in &posts {
        for fields in [&valid[..], &invalid[..]] {
            let response = post_form(app(&db), uri, fields).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri} {fields:?}");
            assert_full_page(&response);
        }
    }
    assert_eq!(units(&db, food).await, [("st".to_owned(), 55.0)]);
    assert_eq!(units(&db, other).await, [("dl".to_owned(), 103.0)]);
}

#[tokio::test]
async fn food_page_escapes_unit_names() {
    let db = database().await;
    let food = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;

    let response = post_form(
        app(&db),
        &format!("/foods/{}/units", food.get()),
        &[("name", r#""<b>st</b>" &"#), ("grams", "55")],
    )
    .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);

    let response = get(app(&db), &format!("/foods/{}", food.get())).await;

    assert_contains(
        &response,
        r#"value="&#34;&#60;b&#62;st&#60;/b&#62;&#34; &#38;" required>"#,
    );
    assert_lacks(&response, "<b>");
}
