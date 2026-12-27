//! Manual foods: creating, editing, removing and restoring them, and the
//! "My foods" filter.

use axum::http::{StatusCode, header};
use recipe_db::SqlitePool;
use recipe_domain::food::{FoodId, FoodSource};

use crate::foods::list::{
    assert_food_panel, food_href, food_row, food_rows, foods_list_head, hidden_food_input,
    insert_numbered_foods, more_item, remove_food, replace_url,
};
use crate::foods::units::{GRAMS_INVALID, NAME_BUILT_IN, NAME_EMPTY, units};
use crate::support::{
    TestResponse, app, assert_contains, assert_fragment, assert_full_page, assert_in_order,
    assert_lacks, create, database, draft, get, header, ingredient, insert_food, post_form,
};

/// A value field of the food form, up to its `required`.
fn food_value_input(field: &str, value: &str) -> String {
    format!(
        r#"<input id="{field}" name="{field}" type="text" inputmode="decimal" autocomplete="off" value="{value}" required"#
    )
}

/// The name field of the food form, up to its `required`.
fn food_name_input(value: &str) -> String {
    format!(
        r#"<input id="name" name="name" type="text" autocomplete="off" value="{value}" required"#
    )
}

/// A field of the unit row on the new-food form, up to its value.
fn food_unit_input(field: &str, value: &str) -> String {
    let inputmode = if field == "unit_grams" {
        r#" inputmode="decimal""#
    } else {
        ""
    };
    format!(
        r#"<input id="{field}" name="{field}" type="text"{inputmode} autocomplete="off" value="{value}""#
    )
}

/// Checks that a food form field shows `input` as typed, and the message if
/// any, pointed to by `aria-describedby`.
#[track_caller]
fn assert_food_field(response: &TestResponse, input: &str, field: &str, message: Option<&str>) {
    match message {
        Some(message) => {
            assert_contains(
                response,
                &format!(r#"{input} aria-invalid="true" aria-describedby="{field}-error">"#),
            );
            assert_contains(
                response,
                &format!(r#"<small id="{field}-error">{message}</small>"#),
            );
        }
        None => assert_contains(response, &format!("{input}>")),
    }
}

const FOOD_FORM_INVALID: &str = r#"<p class="form-errors" role="alert">The food wasn't saved. Fix the fields marked below.</p>"#;
const FOOD_NAME_EMPTY: &str = "Enter a name.";
const FOOD_NAME_TOO_LONG: &str = "The name can be at most 100 characters.";
const FOOD_NAME_DUPLICATE: &str = "One of your foods already has this name.";
const NOT_A_NUMBER: &str = "Enter a number, such as 12.5.";
const NEGATIVE_VALUE: &str = "Enter 0 or more.";
const KCAL_OVER_LIMIT: &str = "Energy can be at most 900 kcal.";
const MACRO_OVER_LIMIT: &str = "The value can be at most 100 g.";
const MACROS_OVER_LIMIT: &str = "Protein, carbs and fat can be at most 100 g together.";

/// A valid new-food form with an empty unit row, with `changes` applied.
fn food_form<'a>(changes: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut fields = vec![
        ("name", "Proteinbar"),
        ("kcal", "350"),
        ("protein", "30"),
        ("carbs", "40"),
        ("fat", "12"),
        ("unit_name", ""),
        ("unit_grams", ""),
    ];
    for &(key, value) in changes {
        let field = fields.iter_mut().find(|(k, _)| *k == key).unwrap();
        field.1 = value;
    }
    fields
}

/// The value posted for a field of [`food_form`].
fn food_field<'a>(fields: &[(&'a str, &'a str)], key: &str) -> &'a str {
    fields.iter().find(|(k, _)| *k == key).unwrap().1
}

/// The id of the food picked by a redirect to `/foods?food=N`.
fn picked_food(response: &TestResponse) -> FoodId {
    assert_eq!(response.status, StatusCode::SEE_OTHER, "{}", response.body);
    let location = header(response, &header::LOCATION);
    let id = location
        .strip_prefix("/foods?food=")
        .unwrap_or_else(|| panic!("unexpected redirect to {location}"));
    FoodId::new(id.parse().unwrap())
}

/// The manual foods that aren't removed, by name.
async fn manual_food_names(db: &SqlitePool) -> Vec<String> {
    recipe_db::list_foods(db)
        .await
        .unwrap()
        .into_iter()
        .filter(|food| food.source == FoodSource::Manual)
        .map(|food| food.name)
        .collect()
}

#[tokio::test]
async fn foods_page_has_a_new_food_button() {
    let db = database().await;

    let response = get(app(&db), "/foods").await;

    assert_in_order(
        &response,
        &[
            "<h1>Foods</h1>",
            "<p>0 foods</p>",
            r#"<a href="/foods/new" role="button">New food</a>"#,
            r#"<form class="foods-search""#,
        ],
    );
}

#[tokio::test]
async fn new_food_form_is_empty_with_an_optional_unit_row() {
    let db = database().await;

    let response = get(app(&db), "/foods/new").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>New food – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            "<h1>New food</h1>",
            r#"<form method="post" action="/foods" class="food-form">"#,
            &format!("{}>", food_name_input("")),
            "<h2>Per 100 g</h2>",
            &format!("{}>", food_value_input("kcal", "")),
            &format!("{}>", food_value_input("protein", "")),
            &format!("{}>", food_value_input("carbs", "")),
            &format!("{}>", food_value_input("fat", "")),
            "<h2>Unit</h2>",
            &format!("{}>", food_unit_input("unit_name", "")),
            &format!("{}>", food_unit_input("unit_grams", "")),
            r#"<button type="submit">Save</button>"#,
            r#"<a href="/foods" role="button" class="secondary outline">Cancel</a>"#,
        ],
    );
    assert_lacks(&response, "aria-invalid");
    assert_lacks(&response, "form-errors");
}

#[tokio::test]
async fn creating_a_food_stores_it_and_redirects_to_the_foods_page() {
    let db = database().await;
    // A Livsmedelsverket food may have the same name.
    insert_food(&db, "Proteinbar", [380.0, 20.0, 45.0, 14.0]).await;

    let fields = food_form(&[
        ("name", "  Proteinbar  "),
        ("kcal", " 0 "),
        ("protein", "30,5"),
        ("carbs", "40.25"),
        ("fat", "0"),
        ("unit_name", "  "),
        ("unit_grams", " "),
    ]);
    let response = post_form(app(&db), "/foods", &fields).await;

    let id = picked_food(&response);
    let stored = recipe_db::get_food(&db, id).await.unwrap().unwrap();
    assert_eq!(stored.food.source, FoodSource::Manual);
    assert_eq!(stored.food.name, "Proteinbar");
    assert_eq!(stored.source_id, id.get().to_string());
    assert!(!stored.removed);
    let nutrients = &stored.food.nutrients;
    assert_eq!(
        [
            nutrients.kcal(),
            nutrients.protein_g(),
            nutrients.carbs_g(),
            nutrients.fat_g()
        ],
        [0.0, 30.5, 40.25, 0.0]
    );
    assert_eq!(units(&db, id).await, []);

    let page = get(app(&db), &format!("/foods?food={}", id.get())).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_contains(&page, "<p>2 foods</p>");
}

#[tokio::test]
async fn creating_a_food_with_a_unit_stores_both() {
    let db = database().await;

    let fields = food_form(&[("unit_name", "  bar. "), ("unit_grams", "45,5")]);
    let response = post_form(app(&db), "/foods", &fields).await;

    let id = picked_food(&response);
    assert_eq!(units(&db, id).await, [("bar".to_owned(), 45.5)]);
}

#[tokio::test]
async fn creating_an_invalid_food_shows_the_form_again_with_a_message_per_field() {
    let db = database().await;
    let long = "a".repeat(101);
    let cases = [
        (vec![("name", "")], vec![("name", FOOD_NAME_EMPTY)]),
        (vec![("name", "   ")], vec![("name", FOOD_NAME_EMPTY)]),
        (
            vec![("name", long.as_str())],
            vec![("name", FOOD_NAME_TOO_LONG)],
        ),
        (vec![("kcal", "")], vec![("kcal", NOT_A_NUMBER)]),
        (vec![("kcal", "abc")], vec![("kcal", NOT_A_NUMBER)]),
        (vec![("kcal", "inf")], vec![("kcal", NOT_A_NUMBER)]),
        (vec![("kcal", "NaN")], vec![("kcal", NOT_A_NUMBER)]),
        (vec![("kcal", "-1")], vec![("kcal", NEGATIVE_VALUE)]),
        (vec![("kcal", "900,1")], vec![("kcal", KCAL_OVER_LIMIT)]),
        (vec![("protein", "12 g")], vec![("protein", NOT_A_NUMBER)]),
        (vec![("carbs", "-0.5")], vec![("carbs", NEGATIVE_VALUE)]),
        (vec![("fat", "100.5")], vec![("fat", MACRO_OVER_LIMIT)]),
        (
            vec![("name", ""), ("kcal", "x"), ("fat", "-1")],
            vec![
                ("name", FOOD_NAME_EMPTY),
                ("kcal", NOT_A_NUMBER),
                ("fat", NEGATIVE_VALUE),
            ],
        ),
        // A value that isn't a number leaves out the sum.
        (
            vec![("protein", "60"), ("carbs", "60"), ("fat", "x")],
            vec![("fat", NOT_A_NUMBER)],
        ),
    ];

    for (changes, messages) in cases {
        let fields = food_form(&changes);
        let response = post_form(app(&db), "/foods", &fields).await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{changes:?}"
        );
        assert_full_page(&response);
        assert_contains(&response, "<h1>New food</h1>");
        assert_contains(&response, FOOD_FORM_INVALID);
        let message = |field| {
            messages
                .iter()
                .find(|(f, _)| *f == field)
                .map(|(_, message)| *message)
        };
        assert_food_field(
            &response,
            &food_name_input(food_field(&fields, "name")),
            "name",
            message("name"),
        );
        for field in ["kcal", "protein", "carbs", "fat"] {
            let input = food_value_input(field, food_field(&fields, field));
            assert_food_field(&response, &input, field, message(field));
        }
        assert_lacks(&response, "macros-error");
        assert_eq!(manual_food_names(&db).await, Vec::<String>::new());
    }
}

#[tokio::test]
async fn creating_a_food_with_macros_over_100_g_marks_all_three() {
    let db = database().await;

    let fields = food_form(&[("protein", "50"), ("carbs", "40,5"), ("fat", "10")]);
    let response = post_form(app(&db), "/foods", &fields).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, FOOD_FORM_INVALID);
    for (field, value) in [("protein", "50"), ("carbs", "40,5"), ("fat", "10")] {
        assert_contains(
            &response,
            &format!(
                r#"{} aria-invalid="true" aria-describedby="macros-error">"#,
                food_value_input(field, value)
            ),
        );
    }
    assert_in_order(
        &response,
        &[
            &food_value_input("fat", "10"),
            &format!(r#"<small id="macros-error">{MACROS_OVER_LIMIT}</small>"#),
            "<h2>Unit</h2>",
        ],
    );
    assert_contains(&response, &format!("{}>", food_value_input("kcal", "350")));
    assert_eq!(manual_food_names(&db).await, Vec::<String>::new());
}

#[tokio::test]
async fn creating_a_food_with_exactly_100_g_of_macros_is_allowed() {
    let db = database().await;

    let fields = food_form(&[("protein", "99,4"), ("carbs", "0,2"), ("fat", "0,4")]);
    let response = post_form(app(&db), "/foods", &fields).await;

    picked_food(&response);
}

#[tokio::test]
async fn creating_a_food_with_a_half_filled_or_invalid_unit_row_shows_the_messages() {
    let db = database().await;
    let cases = [
        ("bar", "", None, Some(GRAMS_INVALID)),
        ("", "45", Some(NAME_EMPTY), None),
        ("  ", "45", Some(NAME_EMPTY), None),
        ("G", "45", Some(NAME_BUILT_IN), None),
        ("kg", "1", Some(NAME_BUILT_IN), None),
        ("bar", "0", None, Some(GRAMS_INVALID)),
        ("bar", "abc", None, Some(GRAMS_INVALID)),
    ];

    for (name, grams, name_error, grams_error) in cases {
        let fields = food_form(&[("unit_name", name), ("unit_grams", grams)]);
        let response = post_form(app(&db), "/foods", &fields).await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name:?} {grams:?}"
        );
        assert_contains(&response, FOOD_FORM_INVALID);
        assert_food_field(
            &response,
            &food_unit_input("unit_name", name),
            "unit_name",
            name_error,
        );
        assert_food_field(
            &response,
            &food_unit_input("unit_grams", grams),
            "unit_grams",
            grams_error,
        );
        // The food's own fields are valid and kept.
        assert_contains(&response, &format!("{}>", food_name_input("Proteinbar")));
        assert_contains(&response, &format!("{}>", food_value_input("fat", "12")));
        assert_eq!(manual_food_names(&db).await, Vec::<String>::new());
    }
}

#[tokio::test]
async fn creating_a_food_shows_food_and_unit_messages_together() {
    let db = database().await;

    let fields = food_form(&[("kcal", "-5"), ("unit_name", "bar")]);
    let response = post_form(app(&db), "/foods", &fields).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_food_field(
        &response,
        &food_value_input("kcal", "-5"),
        "kcal",
        Some(NEGATIVE_VALUE),
    );
    assert_food_field(
        &response,
        &food_unit_input("unit_grams", ""),
        "unit_grams",
        Some(GRAMS_INVALID),
    );
}

#[tokio::test]
async fn creating_a_food_with_a_missing_field_shows_messages() {
    let db = database().await;

    let response = post_form(app(&db), "/foods", &[]).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_food_field(
        &response,
        &food_name_input(""),
        "name",
        Some(FOOD_NAME_EMPTY),
    );
    for field in ["kcal", "protein", "carbs", "fat"] {
        assert_food_field(
            &response,
            &food_value_input(field, ""),
            field,
            Some(NOT_A_NUMBER),
        );
    }
    assert_contains(&response, &format!("{}>", food_unit_input("unit_name", "")));
    assert_eq!(manual_food_names(&db).await, Vec::<String>::new());
}

#[tokio::test]
async fn creating_a_food_with_a_name_another_of_my_foods_has_shows_the_message() {
    let db = database().await;
    let first = post_form(app(&db), "/foods", &food_form(&[("name", "Äpple")])).await;
    picked_food(&first);

    let fields = food_form(&[
        ("name", " äpple "),
        ("unit_name", "st"),
        ("unit_grams", "150"),
    ]);
    let response = post_form(app(&db), "/foods", &fields).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, FOOD_FORM_INVALID);
    assert_food_field(
        &response,
        &food_name_input(" äpple "),
        "name",
        Some(FOOD_NAME_DUPLICATE),
    );
    assert_contains(
        &response,
        &format!("{}>", food_unit_input("unit_name", "st")),
    );
    assert_contains(
        &response,
        &format!("{}>", food_unit_input("unit_grams", "150")),
    );
    assert_eq!(manual_food_names(&db).await, ["Äpple"]);
}

/// Adds a manual food through the form, with [`food_form`]'s values and
/// `changes`, and returns its id.
async fn create_food(db: &SqlitePool, changes: &[(&str, &str)]) -> FoodId {
    let response = post_form(app(db), "/foods", &food_form(changes)).await;
    picked_food(&response)
}

#[tokio::test]
async fn edit_food_form_is_filled_in_without_a_unit_row() {
    let db = database().await;
    let id = create_food(
        &db,
        &[
            ("name", "Proteinbar"),
            ("kcal", "352,5"),
            ("protein", "30.25"),
            ("carbs", "0"),
            ("unit_name", "bar"),
            ("unit_grams", "45"),
        ],
    )
    .await
    .get();

    let response = get(app(&db), &format!("/foods/{id}/edit")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Edit food – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            "<h1>Edit food</h1>",
            &format!(r#"<form method="post" action="/foods/{id}" class="food-form">"#),
            &format!("{}>", food_name_input("Proteinbar")),
            &format!("{}>", food_value_input("kcal", "352.5")),
            &format!("{}>", food_value_input("protein", "30.25")),
            &format!("{}>", food_value_input("carbs", "0")),
            &format!("{}>", food_value_input("fat", "12")),
            r#"<button type="submit">Save</button>"#,
            &format!(
                r#"<a href="/foods?food={id}" role="button" class="secondary outline">Cancel</a>"#
            ),
        ],
    );
    assert_lacks(&response, "<h2>Unit</h2>");
    assert_lacks(&response, "unit_name");
    assert_lacks(&response, "aria-invalid");
    assert_lacks(&response, "form-errors");
}

#[tokio::test]
async fn updating_a_food_stores_it_and_redirects_to_the_foods_page() {
    let db = database().await;
    let id = create_food(&db, &[("unit_name", "bar"), ("unit_grams", "45")]).await;

    let fields = [
        ("name", "  Proteinbar choklad "),
        ("kcal", "360"),
        ("protein", "32,5"),
        ("carbs", "38"),
        ("fat", "0"),
    ];
    let response = post_form(app(&db), &format!("/foods/{}", id.get()), &fields).await;

    assert_eq!(picked_food(&response), id);
    let stored = recipe_db::get_food(&db, id).await.unwrap().unwrap();
    assert_eq!(stored.food.name, "Proteinbar choklad");
    let nutrients = &stored.food.nutrients;
    assert_eq!(
        [
            nutrients.kcal(),
            nutrients.protein_g(),
            nutrients.carbs_g(),
            nutrients.fat_g()
        ],
        [360.0, 32.5, 38.0, 0.0]
    );
    assert!(!stored.removed);
    // The units are kept.
    assert_eq!(units(&db, id).await, [("bar".to_owned(), 45.0)]);
}

#[tokio::test]
async fn updating_a_food_can_keep_its_name_or_change_its_case() {
    let db = database().await;
    let id = create_food(&db, &[("name", "Äpple")]).await;
    let uri = format!("/foods/{}", id.get());

    for name in ["Äpple", "äpple"] {
        let fields = food_form(&[("name", name), ("kcal", "52")]);
        let response = post_form(app(&db), &uri, &fields).await;

        assert_eq!(picked_food(&response), id, "{name}");
        assert_eq!(manual_food_names(&db).await, [name]);
    }
}

#[tokio::test]
async fn updating_an_invalid_food_shows_the_edit_form_again_with_the_messages() {
    let db = database().await;
    let id = create_food(&db, &[]).await.get();

    let fields = [
        ("name", " "),
        ("kcal", "abc"),
        ("protein", "60"),
        ("carbs", "50"),
        ("fat", "0"),
    ];
    let response = post_form(app(&db), &format!("/foods/{id}"), &fields).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_full_page(&response);
    assert_contains(&response, "<h1>Edit food</h1>");
    assert_contains(
        &response,
        &format!(r#"<form method="post" action="/foods/{id}" class="food-form">"#),
    );
    assert_contains(&response, FOOD_FORM_INVALID);
    assert_food_field(
        &response,
        &food_name_input(" "),
        "name",
        Some(FOOD_NAME_EMPTY),
    );
    assert_food_field(
        &response,
        &food_value_input("kcal", "abc"),
        "kcal",
        Some(NOT_A_NUMBER),
    );
    assert_contains(
        &response,
        &format!(r#"<small id="macros-error">{MACROS_OVER_LIMIT}</small>"#),
    );
    assert_lacks(&response, "<h2>Unit</h2>");
    assert_eq!(manual_food_names(&db).await, ["Proteinbar"]);
}

#[tokio::test]
async fn updating_a_food_to_a_name_another_of_my_foods_has_shows_the_message() {
    let db = database().await;
    create_food(&db, &[("name", "Äpple")]).await;
    let id = create_food(&db, &[("name", "Päron")]).await;

    let fields = food_form(&[("name", "ÄPPLE")]);
    let response = post_form(app(&db), &format!("/foods/{}", id.get()), &fields).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, "<h1>Edit food</h1>");
    assert_contains(&response, FOOD_FORM_INVALID);
    assert_food_field(
        &response,
        &food_name_input("ÄPPLE"),
        "name",
        Some(FOOD_NAME_DUPLICATE),
    );
    assert_eq!(manual_food_names(&db).await, ["Päron", "Äpple"]);
}

#[tokio::test]
async fn editing_a_removed_food_keeps_it_removed_and_goes_to_its_page() {
    let db = database().await;
    // A food that isn't removed has the name; a removed food's name isn't
    // checked until it is restored.
    create_food(&db, &[("name", "Äpple")]).await;
    let id = create_food(&db, &[("name", "Päron")]).await;
    remove_food(&db, id).await;
    let uri = format!("/foods/{}", id.get());

    let form = get(app(&db), &format!("{uri}/edit")).await;

    assert_eq!(form.status, StatusCode::OK);
    assert_contains(
        &form,
        &format!(r#"<a href="{uri}" role="button" class="secondary outline">Cancel</a>"#),
    );

    let fields = food_form(&[("name", "äpple"), ("kcal", "50")]);
    let response = post_form(app(&db), &uri, &fields).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), uri);
    let stored = recipe_db::get_food(&db, id).await.unwrap().unwrap();
    assert!(stored.removed);
    assert_eq!(stored.food.name, "äpple");
    assert_eq!(stored.food.nutrients.kcal(), 50.0);
}

#[tokio::test]
async fn editing_a_livsmedelsverket_or_unknown_food_is_a_404() {
    let db = database().await;
    let food = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await.get();

    for id in [food.to_string(), "99999".to_owned(), "abc".to_owned()] {
        let uri = format!("/foods/{id}");

        let response = get(app(&db), &format!("{uri}/edit")).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);

        // Even an invalid form.
        for fields in [food_form(&[]), food_form(&[("name", "")])] {
            let response = post_form(app(&db), &uri, &fields).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        }
    }
    let stored = recipe_db::get_food(&db, FoodId::new(food))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.food.name, "Mjölk");
}

#[tokio::test]
async fn panel_of_a_manual_food_says_added_by_hand_with_an_edit_link() {
    let db = database().await;
    let id = create_food(&db, &[]).await.get();

    let response = get(app(&db), &format!("/foods/{id}/panel")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h2>Proteinbar</h2>",
            "<h3>In your recipes</h3>",
            r#"<div class="food-panel-actions">"#,
            &format!(
                r#"<a href="/foods/{id}/edit" role="button" class="secondary outline">Edit</a>"#
            ),
            r#"<p class="source">Added by hand</p>"#,
        ],
    );
    assert_lacks(&response, "Source:");
    assert_lacks(&response, "food no.");
}

#[tokio::test]
async fn food_page_of_a_manual_food_says_added_by_hand_with_an_edit_link() {
    let db = database().await;
    let id = create_food(&db, &[]).await.get();

    let response = get(app(&db), &format!("/foods/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>Proteinbar</h1>",
            r#"<p class="food-source">Added by hand</p>"#,
            r#"<div class="form-actions food-actions">"#,
            &format!(
                r#"<a href="/foods/{id}/edit" role="button" class="secondary outline">Edit</a>"#
            ),
            "<h2>Nutrients per 100 g</h2>",
        ],
    );
}

#[tokio::test]
async fn livsmedelsverket_food_has_no_edit_link() {
    let db = database().await;
    let id = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await.get();

    for uri in [format!("/foods/{id}"), format!("/foods/{id}/panel")] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_lacks(&response, "Added by hand");
        assert_lacks(&response, "/edit");
        assert_lacks(&response, "food-actions");
    }
}

const MANUAL_FOOD_REMOVED: &str = r#"<p class="food-removed">Removed. It isn't offered in search any more, but recipes keep it.</p>"#;

fn remove_button(id: i64) -> String {
    format!(
        r#"<form method="post" action="/foods/{id}/remove">
    <button type="submit" class="secondary outline">Remove</button>"#
    )
}

fn restore_button(id: i64) -> String {
    format!(
        r#"<form method="post" action="/foods/{id}/restore" class="food-restore">
  <button type="submit">Restore</button>"#
    )
}

#[tokio::test]
async fn panel_and_food_page_of_a_manual_food_have_a_remove_button() {
    let db = database().await;
    let id = create_food(&db, &[]).await.get();

    let panel = get(app(&db), &format!("/foods/{id}/panel")).await;

    assert_in_order(
        &panel,
        &[
            &format!(
                r#"<a href="/foods/{id}/edit" role="button" class="secondary outline">Edit</a>"#
            ),
            &format!(
                r#"<form method="post" action="/foods/{id}/remove">
      <button type="submit" class="secondary outline">Remove</button>"#
            ),
            r#"<p class="source">Added by hand</p>"#,
        ],
    );

    let page = get(app(&db), &format!("/foods/{id}")).await;

    assert_in_order(
        &page,
        &[
            &format!(
                r#"<a href="/foods/{id}/edit" role="button" class="secondary outline">Edit</a>"#
            ),
            &remove_button(id),
            "<h2>Nutrients per 100 g</h2>",
        ],
    );
    assert_lacks(&page, "food-removed");
    assert_lacks(&page, "/restore");
}

#[tokio::test]
async fn removing_a_food_hides_it_and_its_page_offers_restore() {
    let db = database().await;
    let food = create_food(&db, &[]).await;
    let id = food.get();

    let response = post_form(app(&db), &format!("/foods/{id}/remove"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert!(
        recipe_db::get_food(&db, food)
            .await
            .unwrap()
            .unwrap()
            .removed
    );
    assert_eq!(manual_food_names(&db).await, Vec::<String>::new());

    let page = get(app(&db), &format!("/foods/{id}")).await;

    assert_eq!(page.status, StatusCode::OK);
    assert_in_order(
        &page,
        &[
            "<h1>Proteinbar</h1>",
            r#"<p class="food-source">Added by hand</p>"#,
            MANUAL_FOOD_REMOVED,
            &restore_button(id),
            &format!(
                r#"<a href="/foods/{id}/edit" role="button" class="secondary outline">Edit</a>"#
            ),
            "<h2>Nutrients per 100 g</h2>",
        ],
    );
    assert_lacks(&page, "Removed from Livsmedelsverket");
    assert_lacks(&page, "/remove");
    assert_lacks(&page, "form-errors");

    // Removing it again changes nothing.
    let response = post_form(app(&db), &format!("/foods/{id}/remove"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert!(
        recipe_db::get_food(&db, food)
            .await
            .unwrap()
            .unwrap()
            .removed
    );
}

#[tokio::test]
async fn restoring_a_food_lists_it_again() {
    let db = database().await;
    let food = create_food(&db, &[]).await;
    let id = food.get();
    post_form(app(&db), &format!("/foods/{id}/remove"), &[]).await;

    let response = post_form(app(&db), &format!("/foods/{id}/restore"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert!(
        !recipe_db::get_food(&db, food)
            .await
            .unwrap()
            .unwrap()
            .removed
    );
    assert_eq!(manual_food_names(&db).await, ["Proteinbar"]);
    let page = get(app(&db), &format!("/foods/{id}")).await;
    assert_lacks(&page, "food-removed");
    assert_contains(&page, &remove_button(id));

    // Restoring it again changes nothing.
    let response = post_form(app(&db), &format!("/foods/{id}/restore"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), format!("/foods/{id}"));
    assert_eq!(manual_food_names(&db).await, ["Proteinbar"]);
}

#[tokio::test]
async fn restoring_a_food_whose_name_another_food_has_shows_the_message() {
    let db = database().await;
    // Taken while the food was removed.
    let taken = create_food(&db, &[("name", "Äpple")]).await;
    post_form(app(&db), &format!("/foods/{}/remove", taken.get()), &[]).await;
    create_food(&db, &[("name", "äpple")]).await;
    // Renamed by an edit while removed.
    let renamed = create_food(&db, &[("name", "Päron")]).await;
    post_form(app(&db), &format!("/foods/{}/remove", renamed.get()), &[]).await;
    let fields = food_form(&[("name", "ÄPPLE")]);
    post_form(app(&db), &format!("/foods/{}", renamed.get()), &fields).await;

    for (food, name) in [(taken, "Äpple"), (renamed, "ÄPPLE")] {
        let id = food.get();

        let response = post_form(app(&db), &format!("/foods/{id}/restore"), &[]).await;

        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{name}");
        assert_full_page(&response);
        assert_in_order(
            &response,
            &[
                &format!("<h1>{name}</h1>"),
                MANUAL_FOOD_REMOVED,
                &format!(
                    r#"<p class="form-errors" role="alert">Another of your foods is now named {name}. Change this food's name to restore it.</p>"#
                ),
                &restore_button(id),
            ],
        );
        assert!(
            recipe_db::get_food(&db, food)
                .await
                .unwrap()
                .unwrap()
                .removed
        );
    }
    assert_eq!(manual_food_names(&db).await, ["äpple"]);
}

#[tokio::test]
async fn removing_or_restoring_a_livsmedelsverket_or_unknown_food_is_a_404() {
    let db = database().await;
    let food = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let removed = insert_food(&db, "Gammal ost", [350.0, 25.0, 0.0, 28.0]).await;
    remove_food(&db, removed).await;

    for id in [
        food.get().to_string(),
        removed.get().to_string(),
        "99999".to_owned(),
        "abc".to_owned(),
    ] {
        for action in ["remove", "restore"] {
            let uri = format!("/foods/{id}/{action}");

            let response = post_form(app(&db), &uri, &[]).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
            assert_full_page(&response);
        }
    }
    assert!(
        !recipe_db::get_food(&db, food)
            .await
            .unwrap()
            .unwrap()
            .removed
    );
    assert!(
        recipe_db::get_food(&db, removed)
            .await
            .unwrap()
            .unwrap()
            .removed
    );
}

#[tokio::test]
async fn food_page_of_a_removed_livsmedelsverket_food_has_no_restore_button() {
    let db = database().await;
    let food = insert_food(&db, "Gammal ost", [350.0, 25.0, 0.0, 28.0]).await;
    remove_food(&db, food).await;

    let response = get(app(&db), &format!("/foods/{}", food.get())).await;

    assert_contains(
        &response,
        r#"<p class="food-removed">Removed from Livsmedelsverket. It isn't offered in search any more, but recipes keep it.</p>"#,
    );
    assert_lacks(&response, "/restore");
    assert_lacks(&response, "/remove");
    assert_lacks(&response, "Added by hand");
}

#[tokio::test]
async fn foods_list_badges_manual_foods_as_my_food() {
    let db = database().await;
    let mjolk = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let bar = create_food(&db, &[]).await;
    let mut draft = draft("Frukost", 1);
    draft.ingredients = vec![ingredient(None, "1 st", Some((bar, 50.0)))];
    create(&db, &draft).await;

    let response = get(app(&db), "/foods").await;

    assert_in_order(
        &response,
        &[
            &food_row(
                &food_href("", mjolk, 100),
                true,
                mjolk,
                "Mjölk",
                "60",
                "3.5",
                0,
            ),
            &food_row(
                &food_href("", bar, 100),
                false,
                bar,
                r#"Proteinbar <span class="badge my-food">My food</span>"#,
                "350",
                "30.0",
                1,
            ),
        ],
    );
    assert_eq!(response.body.matches("My food<").count(), 1);
}

/// [`food_row`] for a manual food, with its "My food" badge.
fn my_food_row(
    href: &str,
    current: bool,
    id: FoodId,
    name: &str,
    kcal: &str,
    protein: &str,
) -> String {
    food_row(href, current, id, name, kcal, protein, 0).replacen(
        &format!("<span>{name}"),
        &format!(r#"<span>{name} <span class="badge my-food">My food</span>"#),
        1,
    )
}

const MINE_CHECKBOX: &str = r##"<label class="foods-mine"><input type="checkbox" name="mine" value="1" hx-get="/foods/list" hx-trigger="change" hx-target="#food-list" hx-include="closest form"> My foods</label>"##;
const MINE_CHECKBOX_CHECKED: &str = r##"<label class="foods-mine"><input type="checkbox" name="mine" value="1" checked hx-get="/foods/list" hx-trigger="change" hx-target="#food-list" hx-include="closest form"> My foods</label>"##;

/// The link of a food's row with `mine=1`, as [`food_href`].
fn my_food_href(q: &str, id: FoodId, shown: usize) -> String {
    let q = if q.is_empty() {
        String::new()
    } else {
        format!("{}&", serde_urlencoded::to_string([("q", q)]).unwrap())
    };
    format!("/foods?{q}mine=1&food={}&shown={shown}", id.get())
}

#[tokio::test]
async fn foods_search_form_has_the_my_foods_box_reloading_the_list() {
    let db = database().await;

    let response = get(app(&db), "/foods").await;

    assert_in_order(
        &response,
        &[
            r#"<form class="foods-search" method="get" action="/foods">"#,
            r#"<input id="food-q""#,
            MINE_CHECKBOX,
            r#"<input type="hidden" name="food""#,
            "</form>",
        ],
    );
}

#[tokio::test]
async fn foods_page_with_mine_lists_only_my_foods_and_counts_every_food() {
    let db = database().await;
    insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let bar = create_food(&db, &[]).await;
    let agg = create_food(&db, &[("name", "Ägg från gården")]).await;
    insert_food(&db, "Banan", [95.0, 1.1, 21.0, 0.3]).await;

    let response = get(app(&db), "/foods?mine=1").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<p>4 foods</p>");
    assert_contains(&response, MINE_CHECKBOX_CHECKED);
    assert_contains(&response, &hidden_food_input(&bar.get().to_string()));
    assert_food_panel(&response, false, bar);
    assert_in_order(
        &response,
        &[
            &foods_list_head("2 foods of your own, A–Ö"),
            &my_food_row(
                &my_food_href("", bar, 100),
                true,
                bar,
                "Proteinbar",
                "350",
                "30.0",
            ),
            &my_food_row(
                &my_food_href("", agg, 100),
                false,
                agg,
                "Ägg från gården",
                "350",
                "30.0",
            ),
            "</ul>",
        ],
    );
    assert_eq!(food_rows(&response), 2);
    assert_lacks(&response, "Mjölk");
    assert_lacks(&response, "Banan");
}

#[tokio::test]
async fn foods_search_with_mine_lists_only_my_matches() {
    let db = database().await;
    insert_food(&db, "Proteinpulver", [380.0, 80.0, 5.0, 5.0]).await;
    let bar = create_food(&db, &[]).await;
    create_food(&db, &[("name", "Müsli")]).await;

    let response = get(app(&db), "/foods?q=protein&mine=1").await;

    assert_contains(&response, "<p>3 foods</p>");
    assert_contains(&response, r#"name="q" value="protein""#);
    assert_contains(&response, MINE_CHECKBOX_CHECKED);
    assert_contains(&response, &foods_list_head("1 food of your own"));
    assert_contains(
        &response,
        &my_food_row(
            &my_food_href("protein", bar, 100),
            true,
            bar,
            "Proteinbar",
            "350",
            "30.0",
        ),
    );
    assert_eq!(food_rows(&response), 1);
    assert_lacks(&response, "Proteinpulver");
}

#[tokio::test]
async fn foods_page_with_another_mine_value_lists_every_food() {
    let db = database().await;
    let mjolk = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    create_food(&db, &[]).await;

    for uri in ["/foods?mine=", "/foods?mine=0", "/foods?mine=yes"] {
        let response = get(app(&db), uri).await;

        assert_contains(&response, &foods_list_head("All 2 foods, A–Ö"));
        assert_contains(&response, MINE_CHECKBOX);
        assert_contains(
            &response,
            &food_row(
                &food_href("", mjolk, 100),
                true,
                mjolk,
                "Mjölk",
                "60",
                "3.5",
                0,
            ),
        );
        assert_lacks(&response, "mine=");
    }
}

#[tokio::test]
async fn foods_list_with_mine_keeps_it_in_the_rows_and_the_url() {
    let db = database().await;
    insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let bar = create_food(&db, &[]).await;

    let response = get(app(&db), "/foods/list?mine=1").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_eq!(replace_url(&response), Some("/foods?mine=1"));
    assert_in_order(
        &response,
        &[
            &foods_list_head("1 food of your own, A–Ö"),
            &my_food_row(
                &my_food_href("", bar, 100),
                false,
                bar,
                "Proteinbar",
                "350",
                "30.0",
            ),
        ],
    );
    assert_lacks(&response, "Mjölk");

    let response = get(
        app(&db),
        &format!("/foods/list?q=protein&mine=1&food={}", bar.get()),
    )
    .await;

    assert_eq!(
        replace_url(&response),
        Some(format!("/foods?q=protein&mine=1&food={}", bar.get()).as_str())
    );
    assert_contains(
        &response,
        &my_food_row(
            &my_food_href("protein", bar, 100),
            true,
            bar,
            "Proteinbar",
            "350",
            "30.0",
        ),
    );
}

#[tokio::test]
async fn foods_show_more_with_mine_keeps_it() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 150).await;
    sqlx::query("UPDATE food SET source = 'manual', source_id = CAST(id AS TEXT)")
        .execute(&db)
        .await
        .unwrap();
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;
    let first = ids[0].get();

    let response = get(app(&db), "/foods?mine=1").await;

    assert_eq!(food_rows(&response), 100);
    assert_contains(&response, "<p>151 foods</p>");
    assert_contains(&response, &foods_list_head("150 foods of your own, A–Ö"));
    assert_contains(
        &response,
        &more_item(
            &format!("/foods?mine=1&food={first}&shown=200"),
            &format!("/foods/list?mine=1&food={first}&offset=100"),
            50,
            "150 foods",
        ),
    );

    let response = get(
        app(&db),
        &format!("/foods/list?mine=1&food={first}&offset=100"),
    )
    .await;

    assert_eq!(food_rows(&response), 50);
    assert_contains(
        &response,
        &my_food_row(
            &my_food_href("", ids[100], 200),
            false,
            ids[100],
            "Mat 101",
            "100",
            "1.0",
        ),
    );
    assert_lacks(&response, "Gurka");
    assert_lacks(&response, "more-button");
}

#[tokio::test]
async fn foods_page_with_mine_and_no_foods_of_my_own_says_so() {
    let db = database().await;
    insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let removed = create_food(&db, &[]).await;
    remove_food(&db, removed).await;

    for uri in ["/foods?mine=1", "/foods/list?mine=1"] {
        let response = get(app(&db), uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_contains(
            &response,
            r#"<p class="empty-results">No foods of your own yet. <a href="/foods/new">New food</a></p>"#,
        );
        assert_lacks(&response, "pick-list");
        assert_lacks(&response, "Proteinbar");
    }
    let response = get(app(&db), "/foods?mine=1").await;
    assert_contains(&response, "<p>1 food</p>");

    create_food(&db, &[]).await;
    let response = get(app(&db), "/foods?q=zzz&mine=1").await;

    assert_contains(
        &response,
        r#"<p class="empty-results">None of your own foods match “zzz”.</p>"#,
    );
}
