//! The new recipe and edit recipe forms.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use recipe_domain::recipe::{Description, RecipeId, SourceUrl, Step, Times};

use crate::support::{
    app, assert_contains, assert_full_page, assert_lacks, create, database, draft, get, header,
    ingredient, insert_food, post_form, send, step,
};

#[tokio::test]
async fn new_recipe_form_is_empty_with_four_servings() {
    let db = database().await;

    let response = get(app(&db), "/recipes/new").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>New recipe – Recipe app</title>");
    assert_contains(&response, "<h1>New recipe</h1>");
    assert_contains(&response, r#"<form method="post" action="/recipes">"#);
    assert_contains(
        &response,
        r#"<input id="name" name="name" type="text" value="" required>"#,
    );
    assert_contains(
        &response,
        r#"name="servings" type="number" min="1" max="4294967295" step="1" value="4" required>"#,
    );
    for field in [
        "prep_minutes",
        "cook_minutes",
        "total_minutes",
        "source_url",
    ] {
        assert_contains(&response, &format!(r#"name="{field}""#));
    }
    for field in ["description", "ingredients", "steps"] {
        assert_contains(
            &response,
            &format!(r#"<textarea id="{field}" name="{field}""#),
        );
    }
    assert_contains(
        &response,
        r#"<a href="/recipes" role="button" class="secondary outline">Cancel</a>"#,
    );
    assert_lacks(&response, "aria-invalid");
    assert_lacks(&response, "wasn't saved");
}

#[tokio::test]
async fn creating_a_recipe_stores_it_and_redirects_to_it() {
    let db = database().await;

    let response = post_form(
        app(&db),
        "/recipes",
        &[
            ("name", " Köttbullar "),
            ("description", "Klassiskt."),
            ("servings", " 6 "),
            ("source_url", "https://example.com/kottbullar"),
            ("prep_minutes", "20"),
            ("cook_minutes", ""),
            ("total_minutes", "60"),
            (
                "ingredients",
                "- 500 g färs\r\n\r\n# Sås\r\n2 dl grädde\r\n#\r\nsalt",
            ),
            ("steps", "1. Blanda.\n2) Rulla.\n# Sås\n3. Koka upp."),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let recipes = recipe_db::list_recipes(&db).await.unwrap();
    assert_eq!(recipes.len(), 1);
    let id = recipes[0].summary.id;
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{}", id.get())
    );

    let recipe = recipe_db::get_recipe(&db, id)
        .await
        .unwrap()
        .unwrap()
        .recipe;
    assert_eq!(recipe.name.as_str(), "Köttbullar");
    assert_eq!(recipe.description.unwrap().as_str(), "Klassiskt.");
    assert_eq!(recipe.servings.get(), 6);
    assert_eq!(
        recipe.source_url.unwrap().as_str(),
        "https://example.com/kottbullar"
    );
    assert_eq!(recipe.times, Times::new(Some(20), None, Some(60)).unwrap());
    let ingredients: Vec<_> = recipe
        .ingredients
        .iter()
        .map(|i| (i.section(), i.text(), i.food().is_some()))
        .collect();
    assert_eq!(
        ingredients,
        [
            (None, "500 g färs", false),
            (Some("Sås"), "2 dl grädde", false),
            (None, "salt", false),
        ]
    );
    let steps: Vec<_> = recipe
        .steps
        .iter()
        .map(|s| (s.section(), s.text()))
        .collect();
    assert_eq!(
        steps,
        [
            (None, "Blanda."),
            (None, "Rulla."),
            (Some("Sås"), "Koka upp."),
        ]
    );

    let page = get(app(&db), header(&response, &header::LOCATION)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_contains(&page, "<h1>Köttbullar</h1>");
}

#[tokio::test]
async fn invalid_new_recipe_shows_the_form_again_with_messages() {
    let db = database().await;

    let response = post_form(
        app(&db),
        "/recipes",
        &[
            ("name", "  "),
            ("description", "Med \"citat\" & <b>"),
            ("servings", "4 st"),
            ("source_url", "www.example.com"),
            ("prep_minutes", "0"),
            ("cook_minutes", "15"),
            ("total_minutes", "x"),
            ("ingredients", "# Sås\n2 dl grädde"),
            ("steps", "1. Koka."),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_full_page(&response);
    assert_contains(&response, "The recipe wasn't saved.");
    assert_contains(&response, r#"<form method="post" action="/recipes">"#);
    for (field, message) in [
        ("name", "Name is required."),
        ("servings", "Servings must be a whole number of at least 1."),
        (
            "source_url",
            "The source URL must start with http:// or https://.",
        ),
        (
            "prep_minutes",
            "Prep time must be a whole number of minutes, at least 1.",
        ),
        (
            "total_minutes",
            "Total time must be a whole number of minutes, at least 1.",
        ),
    ] {
        assert_contains(
            &response,
            &format!(r#"aria-invalid="true" aria-describedby="{field}-error">"#),
        );
        assert_contains(
            &response,
            &format!(r#"<small id="{field}-error">{message}</small>"#),
        );
    }
    assert_lacks(&response, "cook_minutes-error");
    assert_lacks(&response, "Cook time must");

    // Everything typed is kept, escaped.
    assert_contains(&response, r#"name="name" type="text" value="  ""#);
    assert_contains(
        &response,
        "Med &#34;citat&#34; &#38; &#60;b&#62;</textarea>",
    );
    assert_contains(&response, r#"value="4 st""#);
    assert_contains(&response, r#"value="www.example.com""#);
    assert_contains(
        &response,
        r#"name="prep_minutes" type="number" min="1" max="4294967295" step="1" value="0""#,
    );
    assert_contains(
        &response,
        r#"name="cook_minutes" type="number" min="1" max="4294967295" step="1" value="15">"#,
    );
    assert_contains(&response, r#"value="x""#);
    assert_contains(&response, "# Sås\n2 dl grädde</textarea>");
    assert_contains(&response, "1. Koka.</textarea>");

    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 0);
}

#[tokio::test]
async fn new_recipe_post_with_missing_fields_shows_the_form() {
    let db = database().await;

    let response = post_form(app(&db), "/recipes", &[("description", "Bara text")]).await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_full_page(&response);
    assert_contains(
        &response,
        r#"<small id="name-error">Name is required.</small>"#,
    );
    assert_contains(
        &response,
        r#"<small id="servings-error">Servings must be a whole number of at least 1.</small>"#,
    );
    assert_contains(&response, "Bara text</textarea>");
    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 0);
}

#[tokio::test]
async fn shown_again_description_keeps_its_leading_newline() {
    let db = database().await;

    let response = post_form(
        app(&db),
        "/recipes",
        &[("servings", "4"), ("description", "\nAndra raden")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Browsers drop one newline right after `<textarea>`, so the template
    // writes one before the text and the typed newline survives.
    assert_contains(&response, "rows=\"3\">\n\nAndra raden</textarea>");
}

#[tokio::test]
async fn edit_form_is_prefilled_in_the_text_format() {
    let db = database().await;
    let mut draft = draft("Köttbullar", 6);
    draft.description = Description::new("Klassiskt.\n<b>Gott</b>");
    draft.source_url = Some(SourceUrl::new("https://example.com/kottbullar").unwrap());
    draft.times = Times::new(Some(20), None, Some(75)).unwrap();
    draft.ingredients = vec![
        ingredient(None, "500 g färs", None),
        ingredient(Some("Sås"), "2 dl grädde", None),
        ingredient(None, "salt", None),
    ];
    draft.steps = vec![step(None, "Blanda."), step(Some("Sås"), "Koka\nupp.")];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}/edit")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Edit recipe – Recipe app</title>");
    assert_contains(&response, "<h1>Edit recipe</h1>");
    assert_contains(
        &response,
        &format!(r#"<form method="post" action="/recipes/{id}">"#),
    );
    assert_contains(
        &response,
        &format!(r#"<a href="/recipes/{id}" role="button" class="secondary outline">Cancel</a>"#),
    );
    assert_contains(
        &response,
        r#"<input id="name" name="name" type="text" value="Köttbullar" required>"#,
    );
    assert_contains(
        &response,
        "rows=\"3\">\nKlassiskt.\n&#60;b&#62;Gott&#60;/b&#62;</textarea>",
    );
    assert_contains(
        &response,
        r#"name="servings" type="number" min="1" max="4294967295" step="1" value="6" required>"#,
    );
    assert_contains(&response, r#"value="https://example.com/kottbullar""#);
    assert_contains(
        &response,
        r#"name="prep_minutes" type="number" min="1" max="4294967295" step="1" value="20">"#,
    );
    assert_contains(
        &response,
        r#"name="cook_minutes" type="number" min="1" max="4294967295" step="1" value="">"#,
    );
    assert_contains(
        &response,
        r#"name="total_minutes" type="number" min="1" max="4294967295" step="1" value="75">"#,
    );
    assert_contains(
        &response,
        "500 g färs\n# Sås\n2 dl grädde\n#\nsalt</textarea>",
    );
    assert_contains(&response, "Blanda.\n# Sås\nKoka upp.</textarea>");
    assert_lacks(&response, "aria-invalid");
    assert_lacks(&response, "wasn't saved");
}

#[tokio::test]
async fn editing_a_recipe_updates_it_and_keeps_unchanged_matches() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [100.0, 1.0, 1.0, 1.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.times = Times::new(Some(10), None, None).unwrap();
    draft.ingredients = vec![
        ingredient(None, "200 g testmat", Some((food, 200.0))),
        ingredient(None, "100 g mer testmat", Some((food, 100.0))),
    ];
    draft.steps = vec![step(None, "Koka.")];
    let id = create(&db, &draft).await;

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}"),
        &[
            ("name", "Ny gryta"),
            ("description", ""),
            ("servings", "4"),
            ("source_url", ""),
            ("prep_minutes", ""),
            ("cook_minutes", "30"),
            ("total_minutes", ""),
            ("ingredients", "# Bas\n- 200 g testmat\n150 g mer testmat"),
            ("steps", "1. Fräs.\n2. Koka."),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{id}")
    );

    let recipe = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .recipe;
    assert_eq!(recipe.name.as_str(), "Ny gryta");
    assert_eq!(recipe.description, None);
    assert_eq!(recipe.servings.get(), 4);
    assert_eq!(recipe.times, Times::new(None, Some(30), None).unwrap());
    let ingredients: Vec<_> = recipe
        .ingredients
        .iter()
        .map(|i| {
            (
                i.section(),
                i.text(),
                i.food().map(|(food, grams)| (food.id, grams.get())),
            )
        })
        .collect();
    assert_eq!(
        ingredients,
        [
            (Some("Bas"), "200 g testmat", Some((food, 200.0))),
            (Some("Bas"), "150 g mer testmat", None),
        ]
    );
    let steps: Vec<_> = recipe.steps.iter().map(Step::text).collect();
    assert_eq!(steps, ["Fräs.", "Koka."]);
}

#[tokio::test]
async fn saving_the_edit_form_unchanged_keeps_matches_of_text_it_rewrites() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [100.0, 1.0, 1.0, 1.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "- salt", Some((food, 5.0))),
        ingredient(None, "2 dl\ngrädde", Some((food, 200.0))),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}/edit")).await;
    assert_eq!(response.status, StatusCode::OK);
    let shown = "- salt\n2 dl grädde";
    assert_contains(&response, &format!("{shown}</textarea>"));

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}"),
        &[("name", "Gryta"), ("servings", "2"), ("ingredients", shown)],
    )
    .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);

    let recipe = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .recipe;
    let ingredients: Vec<_> = recipe
        .ingredients
        .iter()
        .map(|i| {
            (
                i.text(),
                i.food().map(|(food, grams)| (food.id, grams.get())),
            )
        })
        .collect();
    assert_eq!(
        ingredients,
        [
            ("salt", Some((food, 5.0))),
            ("2 dl grädde", Some((food, 200.0))),
        ]
    );
}

#[tokio::test]
async fn invalid_edit_shows_the_form_again_and_keeps_the_recipe() {
    let db = database().await;
    let id = create(&db, &draft("Gryta", 2)).await;

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}"),
        &[("name", ""), ("servings", "0"), ("steps", "Koka.")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_full_page(&response);
    assert_contains(&response, "<h1>Edit recipe</h1>");
    assert_contains(
        &response,
        &format!(r#"<form method="post" action="/recipes/{id}">"#),
    );
    assert_contains(
        &response,
        r#"<small id="name-error">Name is required.</small>"#,
    );
    assert_contains(
        &response,
        r#"<small id="servings-error">Servings must be a whole number of at least 1.</small>"#,
    );
    assert_contains(&response, r#"value="0""#);
    assert_contains(&response, "Koka.</textarea>");

    let recipe = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .recipe;
    assert_eq!(recipe.name.as_str(), "Gryta");
    assert_eq!(recipe.servings.get(), 2);
}

#[tokio::test]
async fn editing_an_unknown_or_malformed_recipe_returns_404_page() {
    let db = database().await;
    let id = create(&db, &draft("Finns", 2)).await;
    let valid = [("name", "Ny"), ("servings", "2")];
    let invalid = [("name", ""), ("servings", "0")];

    for uri in [
        "/recipes/999/edit".to_owned(),
        "/recipes/abc/edit".to_owned(),
        format!("/recipes/+{id}/edit"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }

    for (uri, fields) in [
        ("/recipes/999", &valid),
        ("/recipes/999", &invalid),
        ("/recipes/abc", &valid),
    ] {
        let response = post_form(app(&db), uri, fields).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri} {fields:?}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }

    let recipe = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .recipe;
    assert_eq!(recipe.name.as_str(), "Finns");
}

#[tokio::test]
async fn archived_recipe_can_be_edited_and_stays_archived() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let form = get(app(&db), &format!("/recipes/{id}/edit")).await;
    assert_eq!(form.status, StatusCode::OK);
    assert_contains(&form, r#"name="name" type="text" value="Gammal""#);

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}"),
        &[("name", "Ny"), ("servings", "3")],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let stored = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.recipe.name.as_str(), "Ny");
    assert_eq!(stored.recipe.servings.get(), 3);
    assert!(stored.archived_at.is_some());
}

#[tokio::test]
async fn edit_post_that_isnt_a_form_returns_404_for_unknown_recipe() {
    let db = database().await;
    let id = create(&db, &draft("Finns", 2)).await;
    let json_post = |uri: &str| {
        Request::post(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"name":"Ny"}"#))
            .unwrap()
    };

    for uri in ["/recipes/999", "/recipes/abc"] {
        let response = send(app(&db), json_post(uri)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }

    // An existing recipe still gets the extractor's rejection.
    let response = send(app(&db), json_post(&format!("/recipes/{id}"))).await;
    assert_eq!(response.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
}
