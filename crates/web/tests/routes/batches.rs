//! Batches: the cook form and its preview, cooking a recipe, the recipe
//! menu's Cook item, the cooked section, and deleting a batch.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use recipe_db::SqlitePool;
use recipe_domain::recipe::{RecipeId, Servings};

use crate::recipes::{RECIPE_MENU, RECIPE_MENU_BUTTON, SERVINGS_CHANGER, scalable_recipe};
use crate::support::{
    TestResponse, app, assert_contains, assert_current_section, assert_fragment, assert_full_page,
    assert_in_order, assert_lacks, create, database, draft, get, header, ingredient, insert_food,
    post_form, send, today,
};

async fn assert_no_batches(db: &SqlitePool, id: i64) {
    let batches = recipe_db::list_batches(db, RecipeId::new(id))
        .await
        .unwrap();
    assert_eq!(batches.len(), 0, "{batches:?}");
}

/// The ⋯ menu's Cook item, to the cook form with `query`.
fn cook_menu_item(id: i64, query: &str) -> String {
    format!(r#"<li><a id="recipe-cook" href="/recipes/{id}/cook{query}">Cook</a></li>"#)
}

/// A count field of the cook form with `value`, its id and name `name`.
fn cook_count_field(id: i64, name: &str, value: &str, invalid: bool) -> String {
    let invalid = if invalid {
        format!(r#" aria-invalid="true" aria-describedby="{name}-error""#)
    } else {
        String::new()
    };
    format!(
        r##"<input id="{name}" name="{name}" type="number" min="1" max="999" step="1" value="{value}" required{invalid} hx-get="/recipes/{id}/cook/preview" hx-trigger="input changed delay:300ms" hx-include="#cook-counts" hx-sync="#cook-counts:replace" hx-target="#cook-preview" hx-swap="outerHTML">"##
    )
}

/// The cook form's date field with `value`, and today as its `max`.
fn cooked_on_field(value: &str, invalid: bool) -> String {
    let invalid = if invalid {
        r#" aria-invalid="true" aria-describedby="cooked_on-error""#
    } else {
        ""
    };
    format!(
        r#"<input id="cooked_on" name="cooked_on" type="date" max="{}" value="{value}" required{invalid}>"#,
        today()
    )
}

/// Checks the cook form for recipe `id`: its fields with `made`, `portions`
/// and the date, and the action and Cancel with `query`.
#[track_caller]
fn assert_cook_form(response: &TestResponse, id: i64, query: &str, made: &str, portions: &str) {
    assert_in_order(
        response,
        &[
            &format!(
                r#"<form method="post" action="/recipes/{id}/cook{query}" class="cook-form">"#
            ),
            r#"<fieldset id="cook-counts" class="grid">"#,
            r#"<label for="made">Made (servings)</label>"#,
            &cook_count_field(id, "made", made, false),
            r#"<label for="portions">Portions</label>"#,
            &cook_count_field(id, "portions", portions, false),
            "</fieldset>",
            r#"<div id="cook-preview" class="cook-preview">"#,
            r#"<label for="cooked_on">Cooked on</label>"#,
            &cooked_on_field(&today().to_string(), false),
            r#"<button type="submit">Cook</button>"#,
            &format!(
                r#"<a href="/recipes/{id}{query}" role="button" class="secondary outline">Cancel</a>"#
            ),
            "</form>",
        ],
    );
}

#[tokio::test]
async fn cook_form_is_prefilled_with_the_recipe_servings_and_today() {
    let db = database().await;
    let id = create(&db, &draft("Gryta", 4)).await;

    let response = get(app(&db), &format!("/recipes/{id}/cook")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_current_section(&response, "/recipes");
    assert_contains(&response, "<title>Cook Gryta – Recipe app</title>");
    assert_contains(&response, "<h1>Cook Gryta</h1>");
    assert_cook_form(&response, id, "", "4", "4");
    assert_lacks(&response, "form-errors");
}

#[tokio::test]
async fn cook_form_takes_made_from_a_valid_servings_and_keeps_it_on_cancel() {
    let db = database().await;
    let id = create(&db, &draft("Gryta", 4)).await;

    for (query, made) in [
        ("?servings=6", "6"),
        ("?servings=1", "1"),
        ("?servings=4", "4"),
    ] {
        let response = get(app(&db), &format!("/recipes/{id}/cook{query}")).await;

        assert_eq!(response.status, StatusCode::OK, "{query}");
        assert_cook_form(&response, id, query, made, made);
    }
}

#[tokio::test]
async fn cook_form_with_an_invalid_servings_falls_back_to_the_recipe() {
    let db = database().await;
    let id = create(&db, &draft("Gryta", 4)).await;

    for query in [
        "?servings=",
        "?servings=0",
        "?servings=abc",
        "?servings=1000",
        "?servings=4&servings=5",
    ] {
        let response = get(app(&db), &format!("/recipes/{id}/cook{query}")).await;

        assert_eq!(response.status, StatusCode::OK, "{query}");
        assert_cook_form(&response, id, "", "4", "4");
        assert_lacks(&response, "?servings");
    }
}

#[tokio::test]
async fn cook_form_caps_made_at_999() {
    let db = database().await;
    let id = create(&db, &draft("Bankett", 1500)).await;

    let response = get(app(&db), &format!("/recipes/{id}/cook")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_cook_form(&response, id, "", "999", "999");
}

#[tokio::test]
async fn cook_routes_return_404_for_an_unknown_or_non_canonical_recipe() {
    let db = database().await;
    let id = create(&db, &draft("Gryta", 4)).await;
    let today = today().to_string();
    let fields = [
        ("made", "4"),
        ("portions", "4"),
        ("cooked_on", today.as_str()),
    ];

    for path in [
        "999".to_owned(),
        format!("0{id}"),
        format!("+{id}"),
        "abc".to_owned(),
    ] {
        let response = get(app(&db), &format!("/recipes/{path}/cook")).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");

        let response = get(
            app(&db),
            &format!("/recipes/{path}/cook/preview?made=4&portions=4"),
        )
        .await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");

        let response = post_form(app(&db), &format!("/recipes/{path}/cook"), &fields).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");

        // Even an invalid form.
        let response = post_form(app(&db), &format!("/recipes/{path}/cook"), &[]).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    }
    assert_no_batches(&db, id).await;
}

/// A recipe for 2 with all its ingredients matched: 400 g of a food with
/// 100 kcal and 10 g protein per 100 g, so 400 kcal and 40 g in total.
async fn matched_recipe(db: &SqlitePool) -> i64 {
    let food = insert_food(db, "Nötfärs", [100.0, 10.0, 20.0, 5.0]).await;
    let mut draft = draft("Köttbullar", 2);
    draft.ingredients = vec![ingredient(None, "400 g nötfärs", Some((food, 400.0)))];
    create(db, &draft).await
}

const PREVIEW_START: &str = r#"<div id="cook-preview" class="cook-preview">"#;

fn exact_preview(kcal: &str, protein: &str, total_kcal: &str, total_protein: &str) -> String {
    format!(
        r#"{PREVIEW_START}
  <p class="cook-preview-portion"><strong>{kcal} kcal</strong> · <strong>{protein} g</strong> protein per portion</p>
  <p class="cook-preview-total">Whole batch: {total_kcal} kcal · {total_protein} g protein</p>
</div>"#
    )
}

#[tokio::test]
async fn cook_form_shows_the_preview_for_its_starting_values() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    let response = get(app(&db), &format!("/recipes/{id}/cook?servings=3")).await;

    assert_eq!(response.status, StatusCode::OK);
    // 3 servings of a recipe for 2 is 600 kcal, in 3 portions.
    assert_contains(&response, &exact_preview("200", "20.0", "600", "60.0"));
}

#[tokio::test]
async fn cook_form_previews_share_one_sync_queue_so_the_last_edit_wins() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    let response = get(app(&db), &format!("/recipes/{id}/cook")).await;

    assert_eq!(response.status, StatusCode::OK);
    let sync = r##"hx-sync="#cook-counts:replace""##;
    assert_eq!(response.body.matches("hx-sync=").count(), 2);
    assert_eq!(response.body.matches(sync).count(), 2);
    assert_in_order(
        &response,
        &[r#"<input id="made""#, sync, r#"<input id="portions""#, sync],
    );
}

#[tokio::test]
async fn cook_preview_divides_the_scaled_batch_into_portions() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    for (query, expected) in [
        (
            "made=2&portions=2",
            exact_preview("200", "20.0", "400", "40.0"),
        ),
        (
            "made=3&portions=4",
            exact_preview("150", "15.0", "600", "60.0"),
        ),
        (
            "made=1&portions=8",
            exact_preview("25", "2.5", "200", "20.0"),
        ),
    ] {
        let response = get(app(&db), &format!("/recipes/{id}/cook/preview?{query}")).await;

        assert_eq!(response.status, StatusCode::OK, "{query}");
        assert_fragment(&response);
        assert_eq!(response.body.trim_end(), expected, "{query}");
    }
}

#[tokio::test]
async fn cook_preview_is_approximate_with_unmatched_ingredients() {
    let db = database().await;
    let (id, _) = scalable_recipe(&db).await;

    let response = get(
        app(&db),
        &format!("/recipes/{id}/cook/preview?made=2&portions=4"),
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.body.trim_end(),
        format!(
            r#"{PREVIEW_START}
  <p class="cook-preview-portion"><strong>≈ 100 kcal</strong> · <strong>≈ 10.0 g</strong> protein per portion</p>
  <p class="cook-preview-total">Whole batch: ≈ 400 kcal · ≈ 40.0 g protein</p>
  <p class="cook-preview-note">1 of 2 ingredients aren't matched to a food, so the values are incomplete.</p>
</div>"#
        )
    );
}

const NO_NUTRITION_PREVIEW: &str = r#"<div id="cook-preview" class="cook-preview">
  <p class="cook-preview-portion"><strong>–</strong> kcal · <strong>–</strong> protein per portion</p>
  <p class="cook-preview-note">No ingredients are matched to foods.</p>
</div>"#;

#[tokio::test]
async fn cook_preview_shows_dashes_without_a_matched_ingredient() {
    let db = database().await;
    let empty = create(&db, &draft("Tom", 2)).await;
    let mut unmatched = draft("Sallad", 2);
    unmatched.ingredients = vec![ingredient(None, "1 sallad", None)];
    let unmatched = create(&db, &unmatched).await;

    for id in [empty, unmatched] {
        let response = get(
            app(&db),
            &format!("/recipes/{id}/cook/preview?made=2&portions=2"),
        )
        .await;

        assert_eq!(response.status, StatusCode::OK, "{id}");
        assert_eq!(response.body.trim_end(), NO_NUTRITION_PREVIEW, "{id}");

        let response = get(app(&db), &format!("/recipes/{id}/cook")).await;
        assert_contains(&response, NO_NUTRITION_PREVIEW);
    }
}

#[tokio::test]
async fn cook_preview_without_valid_values_has_no_numbers() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    for query in [
        "",
        "made=2",
        "portions=2",
        "made=&portions=2",
        "made=0&portions=2",
        "made=2&portions=1000",
        "made=1.5&portions=2",
        "made=abc&portions=2",
        "made=2&made=3&portions=2",
    ] {
        let response = get(app(&db), &format!("/recipes/{id}/cook/preview?{query}")).await;

        assert_eq!(response.status, StatusCode::OK, "{query}");
        assert_fragment(&response);
        assert_eq!(
            response.body.trim_end(),
            format!("{PREVIEW_START}\n</div>"),
            "{query}"
        );
    }
}

#[tokio::test]
async fn cooking_records_a_batch_and_redirects_to_the_cooked_section() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let cooked_on = today().yesterday().unwrap();

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}/cook?servings=3"),
        &[
            ("made", "3"),
            ("portions", "6"),
            ("cooked_on", &cooked_on.to_string()),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    // The servings the form was opened with are kept, like on Cancel.
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{id}?servings=3#cooked")
    );
    let batches = recipe_db::list_batches(&db, RecipeId::new(id))
        .await
        .unwrap();
    let [batch] = batches.as_slice() else {
        panic!("{batches:?}");
    };
    assert_eq!(batch.cooked_on, cooked_on);
    assert_eq!(batch.made_servings.get(), 3);
    assert_eq!(batch.portions.get(), 6);
    assert_eq!(batch.nutrition.total.kcal, 600.0);
    assert_eq!(batch.nutrition.per_serving.kcal, 100.0);
}

#[tokio::test]
async fn cooking_without_a_valid_servings_redirects_to_the_unscaled_recipe() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let today = today().to_string();

    for query in [
        "",
        "?servings=",
        "?servings=0",
        "?servings=abc",
        "?servings=1000",
        "?servings=3&servings=4",
    ] {
        let response = post_form(
            app(&db),
            &format!("/recipes/{id}/cook{query}"),
            &[("made", "2"), ("portions", "2"), ("cooked_on", &today)],
        )
        .await;

        assert_eq!(response.status, StatusCode::SEE_OTHER, "{query}");
        assert_eq!(
            header(&response, &header::LOCATION),
            format!("/recipes/{id}#cooked"),
            "{query}"
        );
    }
}

#[tokio::test]
async fn cooking_accepts_today_and_an_archived_recipe() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}/cook"),
        &[
            ("made", "2"),
            ("portions", "2"),
            ("cooked_on", &today().to_string()),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let batches = recipe_db::list_batches(&db, RecipeId::new(id))
        .await
        .unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].cooked_on, today());

    let response = get(app(&db), &format!("/recipes/{id}/cook")).await;
    assert_eq!(response.status, StatusCode::OK);
}

#[tokio::test]
async fn cooking_with_invalid_fields_shows_the_form_again_with_messages() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let today = today().to_string();
    let tomorrow = self::today().tomorrow().unwrap().to_string();

    for (made, portions, cooked_on, field, message) in [
        (
            "",
            "2",
            today.as_str(),
            "made",
            "Enter how many servings you made.",
        ),
        (
            "0",
            "2",
            &today,
            "made",
            "Enter a whole number from 1 to 999.",
        ),
        (
            "abc",
            "2",
            &today,
            "made",
            "Enter a whole number from 1 to 999.",
        ),
        (
            "2",
            "",
            &today,
            "portions",
            "Enter how many portions you split it into.",
        ),
        (
            "2",
            "1000",
            &today,
            "portions",
            "Enter a whole number from 1 to 999.",
        ),
        ("2", "2", "", "cooked_on", "Enter the day you cooked it."),
        (
            "2",
            "2",
            "24/12/2026",
            "cooked_on",
            "Enter a date such as 2026-12-24.",
        ),
        (
            "2",
            "2",
            &tomorrow,
            "cooked_on",
            "The date can't be in the future.",
        ),
    ] {
        let response = post_form(
            app(&db),
            &format!("/recipes/{id}/cook?servings=3"),
            &[
                ("made", made),
                ("portions", portions),
                ("cooked_on", cooked_on),
            ],
        )
        .await;

        let case = format!("{made:?} {portions:?} {cooked_on:?}");
        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{case}");
        assert_full_page(&response);
        assert_contains(
            &response,
            r#"<p class="form-errors" role="alert">The cook wasn't saved. Fix the fields marked below.</p>"#,
        );
        // Everything typed is kept, the invalid field is marked, and the
        // action and Cancel keep the servings.
        let made_field = cook_count_field(id, "made", made, field == "made");
        let portions_field = cook_count_field(id, "portions", portions, field == "portions");
        let date_field = cooked_on_field(cooked_on, field == "cooked_on");
        assert_in_order(
            &response,
            &[
                &format!(
                    r#"<form method="post" action="/recipes/{id}/cook?servings=3" class="cook-form">"#
                ),
                &made_field,
                &portions_field,
                PREVIEW_START,
                &date_field,
                &format!(
                    r#"<a href="/recipes/{id}?servings=3" role="button" class="secondary outline">Cancel</a>"#
                ),
            ],
        );
        let message = message.replace('\'', "&#39;");
        assert_contains(
            &response,
            &format!(r#"<small id="{field}-error">{message}</small>"#),
        );
        assert_eq!(response.body.matches("<small id=").count(), 1, "{case}");
    }

    assert_no_batches(&db, id).await;
}

#[tokio::test]
async fn cooking_with_several_invalid_fields_shows_a_message_for_each() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}/cook"),
        &[("made", "0"), ("portions", "x"), ("cooked_on", "")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            r#"<small id="made-error">Enter a whole number from 1 to 999.</small>"#,
            r#"<small id="portions-error">Enter a whole number from 1 to 999.</small>"#,
            // Without valid counts, the preview has no numbers.
            &format!("{PREVIEW_START}\n</div>"),
            r#"<small id="cooked_on-error">Enter the day you cooked it.</small>"#,
        ],
    );
    assert_no_batches(&db, id).await;
}

#[tokio::test]
async fn cook_post_that_isnt_a_form_returns_the_rejection_and_records_nothing() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let request = Request::post(format!("/recipes/{id}/cook"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"made":"2","portions":"2"}"#))
        .unwrap();

    let response = send(app(&db), request).await;

    assert_eq!(response.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_no_batches(&db, id).await;
}

#[tokio::test]
async fn invalid_cook_form_keeps_the_preview_for_valid_counts() {
    let db = database().await;
    let id = matched_recipe(&db).await;

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}/cook"),
        &[("made", "3"), ("portions", "4"), ("cooked_on", "")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, &exact_preview("150", "15.0", "600", "60.0"));
}

#[tokio::test]
async fn recipe_menu_has_cook_with_the_servings_shown() {
    let db = database().await;
    let (id, _) = scalable_recipe(&db).await;

    for (query, cook_query) in [
        ("", ""),
        ("?servings=2", ""),
        ("?servings=abc", ""),
        ("?servings=3", "?servings=3"),
        ("?servings=999", "?servings=999"),
    ] {
        let response = get(app(&db), &format!("/recipes/{id}{query}")).await;

        assert_eq!(response.status, StatusCode::OK, "{query}");
        assert_in_order(
            &response,
            &[
                RECIPE_MENU,
                RECIPE_MENU_BUTTON,
                "<ul>",
                &cook_menu_item(id, cook_query),
                &format!(r#"<li><a href="/recipes/{id}/edit">Edit</a></li>"#),
                "</details>",
                // The servings changer swaps it out of band.
                SERVINGS_CHANGER,
            ],
        );
        assert_eq!(response.body.matches(r#"id="recipe-cook""#).count(), 1);
    }
}

#[tokio::test]
async fn archived_recipe_menu_has_no_cook() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    for uri in [
        format!("/recipes/{id}"),
        format!("/recipes/{id}?servings=4"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_lacks(&response, r#"id="recipe-cook""#);
        assert_lacks(&response, ">Cook</a>");
        assert_lacks(&response, "/cook");
    }
}

/// Cooks `made` servings of recipe `id` in `portions` on `cooked_on`, and
/// returns the batch's id.
async fn cook(
    db: &SqlitePool,
    id: i64,
    made: u32,
    portions: u32,
    cooked_on: jiff::civil::Date,
) -> i64 {
    recipe_db::cook_recipe(
        db,
        RecipeId::new(id),
        Servings::new(made).unwrap(),
        Servings::new(portions).unwrap(),
        cooked_on,
    )
    .await
    .unwrap()
    .get()
}

const COOKED_SECTION: &str = r#"<article id="cooked" class="recipe-cooked">"#;

/// A row of the Cooked section: its date and counts, its values per
/// portion, and its Delete button.
fn cooked_row(
    batch: i64,
    cooked_on: jiff::civil::Date,
    counts: &str,
    per_portion: &str,
) -> [String; 3] {
    [
        format!(
            r#"<p class="cooked-made"><time datetime="{cooked_on}">{cooked_on}</time> · {counts}</p>"#
        ),
        format!(r#"<p class="cooked-nutrition">{per_portion}</p>"#),
        format!(
            r#"<form method="post" action="/batches/{batch}/delete">
              <button type="submit" class="secondary outline">Delete</button>
            </form>"#
        ),
    ]
}

#[tokio::test]
async fn cooked_section_lists_batches_newest_first() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let today = today();
    let yesterday = today.yesterday().unwrap();
    let older = cook(&db, id, 2, 2, yesterday).await;
    let newer = cook(&db, id, 2, 1, yesterday).await;
    let newest = cook(&db, id, 3, 6, today).await;

    for uri in [
        format!("/recipes/{id}"),
        format!("/recipes/{id}?servings=3"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        let rows = [
            cooked_row(
                newest,
                today,
                "Made 3 · 6 portions",
                "100 kcal · 10.0 g protein per portion",
            ),
            cooked_row(
                newer,
                yesterday,
                "Made 2 · 1 portion",
                "400 kcal · 40.0 g protein per portion",
            ),
            cooked_row(
                older,
                yesterday,
                "Made 2 · 2 portions",
                "200 kcal · 20.0 g protein per portion",
            ),
        ];
        let mut needles = vec![
            r#"<article id="recipe-nutrition""#,
            COOKED_SECTION,
            "<h2>Cooked</h2>",
        ];
        needles.extend(rows.iter().flatten().map(String::as_str));
        needles.push("</article>");
        assert_in_order(&response, &needles);
        assert_eq!(response.body.matches("/delete\"").count(), 3, "{uri}");
    }
}

#[tokio::test]
async fn cooked_rows_are_approximate_or_dashes_like_the_preview() {
    let db = database().await;
    let today = today();
    let (partial, _) = scalable_recipe(&db).await;
    let mut unmatched = draft("Sallad", 2);
    unmatched.ingredients = vec![ingredient(None, "1 sallad", None)];
    let unmatched = create(&db, &unmatched).await;
    let empty = create(&db, &draft("Tom", 2)).await;

    let batch = cook(&db, partial, 2, 4, today).await;
    let response = get(app(&db), &format!("/recipes/{partial}")).await;
    assert_in_order(
        &response,
        &cooked_row(
            batch,
            today,
            "Made 2 · 4 portions",
            "≈ 100 kcal · ≈ 10.0 g protein per portion",
        )
        .each_ref()
        .map(String::as_str),
    );

    for id in [unmatched, empty] {
        let batch = cook(&db, id, 2, 2, today).await;
        let response = get(app(&db), &format!("/recipes/{id}")).await;
        assert_in_order(
            &response,
            &cooked_row(
                batch,
                today,
                "Made 2 · 2 portions",
                "– kcal · – protein per portion",
            )
            .each_ref()
            .map(String::as_str),
        );
    }
}

#[tokio::test]
async fn recipe_page_without_batches_has_no_cooked_section() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let other = create(&db, &draft("Gryta", 4)).await;
    cook(&db, other, 2, 2, today()).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_lacks(&response, r#"id="cooked""#);
    assert_lacks(&response, "<h2>Cooked</h2>");
    assert_lacks(&response, "/batches/");
}

#[tokio::test]
async fn archived_recipe_page_still_shows_its_cooked_section() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let batch = cook(&db, id, 2, 2, today()).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, COOKED_SECTION);
    assert_contains(
        &response,
        &cooked_row(
            batch,
            today(),
            "Made 2 · 2 portions",
            "200 kcal · 20.0 g protein per portion",
        )[2],
    );
}

#[tokio::test]
async fn deleting_a_batch_removes_it_and_redirects_to_the_cooked_section() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let kept = cook(&db, id, 2, 2, today()).await;
    let deleted = cook(&db, id, 3, 3, today()).await;

    let response = post_form(app(&db), &format!("/batches/{deleted}/delete"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{id}#cooked")
    );
    let batches = recipe_db::list_batches(&db, RecipeId::new(id))
        .await
        .unwrap();
    let ids: Vec<i64> = batches.iter().map(|batch| batch.id.get()).collect();
    assert_eq!(ids, [kept]);

    let response = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&response, &format!(r#"action="/batches/{kept}/delete""#));
    assert_lacks(&response, &format!(r#"action="/batches/{deleted}/delete""#));

    // Without batches left, the section is gone.
    let response = post_form(app(&db), &format!("/batches/{kept}/delete"), &[]).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_no_batches(&db, id).await;
    let response = get(app(&db), &format!("/recipes/{id}")).await;
    assert_lacks(&response, COOKED_SECTION);
}

#[tokio::test]
async fn deleting_an_unknown_or_malformed_batch_returns_404_page() {
    let db = database().await;
    let id = matched_recipe(&db).await;
    let batch = cook(&db, id, 2, 2, today()).await;
    let deleted = cook(&db, id, 2, 2, today()).await;
    post_form(app(&db), &format!("/batches/{deleted}/delete"), &[]).await;

    for path in [
        deleted.to_string(),
        "999".to_owned(),
        format!("0{batch}"),
        format!("+{batch}"),
        "abc".to_owned(),
    ] {
        let response = post_form(app(&db), &format!("/batches/{path}/delete"), &[]).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
        assert_full_page(&response);
    }
    let batches = recipe_db::list_batches(&db, RecipeId::new(id))
        .await
        .unwrap();
    assert_eq!(batches.len(), 1);
}
