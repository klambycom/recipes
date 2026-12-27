mod auth;
mod csrf;
mod foods;
mod images;
mod import;
mod ingredients;
mod recipe_form;
mod recipes;
mod shell;
mod support;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use recipe_db::SqlitePool;
use recipe_domain::measurement::{Measurement, MeasurementId};
use recipe_domain::recipe::{RecipeId, Servings};
use recipes::{RECIPE_MENU, RECIPE_MENU_BUTTON, SERVINGS_CHANGER, scalable_recipe};
use support::{
    CURRENT_PAGE, TestResponse, app, assert_contains, assert_current_section, assert_fragment,
    assert_full_page, assert_in_order, assert_lacks, assert_unauthorized_message, create, database,
    draft, forward_app, get, header, ingredient, insert_food, post_form, post_form_with,
    request_as, send, today,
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

/// Stores a measurement for `username`, as the weight page would.
async fn measure(
    db: &SqlitePool,
    username: &str,
    measured_on: &str,
    weight_kg: Option<f64>,
    waist_cm: Option<f64>,
) -> i64 {
    let measurement = Measurement::new(weight_kg, waist_cm).unwrap();
    recipe_db::create_measurement(db, username, measured_on.parse().unwrap(), &measurement)
        .await
        .unwrap()
        .get()
}

/// The user's stored entries, newest first, as (date, weight, waist).
async fn measurements(db: &SqlitePool, username: &str) -> Vec<(String, Option<f64>, Option<f64>)> {
    recipe_db::list_measurements(db, username)
        .await
        .unwrap()
        .into_iter()
        .map(|stored| {
            (
                stored.measured_on.to_string(),
                stored.measurement.weight_kg(),
                stored.measurement.waist_cm(),
            )
        })
        .collect()
}

async fn assert_no_measurements(db: &SqlitePool, username: &str) {
    let measurements = measurements(db, username).await;
    assert_eq!(measurements.len(), 0, "{measurements:?}");
}

/// The weight form's date field with `value`, and today as its `max`.
fn measured_on_field(value: &str, invalid: bool) -> String {
    let invalid = if invalid {
        r#" aria-invalid="true" aria-describedby="measured_on-error""#
    } else {
        ""
    };
    format!(
        r#"<input id="measured_on" name="measured_on" type="date" max="{}" value="{value}" required{invalid}>"#,
        today()
    )
}

/// A value field of the weight form. `described_by` is the id of the
/// message it points to when it is marked invalid.
fn measure_field(name: &str, value: &str, described_by: Option<&str>) -> String {
    let invalid = described_by
        .map_or_default(|id| format!(r#" aria-invalid="true" aria-describedby="{id}-error""#));
    format!(
        r#"<input id="{name}" name="{name}" type="text" inputmode="decimal" autocomplete="off" value="{value}"{invalid}>"#
    )
}

const WEIGHT_FORM_INVALID: &str = r#"<p class="form-errors" role="alert">The entry wasn't saved. Fix the fields marked below.</p>"#;
const NO_ENTRIES: &str = r#"<p class="weight-empty">No entries yet.</p>"#;

/// A row of the weight history, with the cells of weight and waist, up to
/// its actions, which follow right after.
fn history_row(date: &str, weight: &str, waist: &str) -> String {
    format!(
        "<tr>\n        <td><time datetime=\"{date}\">{date}</time></td>\n        <td>{weight}</td>\n        <td>{waist}</td>\n        "
    )
}

/// The actions of a history row: the entry's Edit link and Delete button.
fn history_actions(id: i64) -> String {
    format!(
        "<td class=\"weight-actions\">\n          <a href=\"/weight/{id}/edit\">Edit</a>\n          <form method=\"post\" action=\"/weight/{id}/delete\">\n            <button type=\"submit\" class=\"secondary outline\">Delete</button>\n          </form>\n        </td>"
    )
}

fn with_change(value: &str, change: &str) -> String {
    format!(r#"{value} <small class="weight-change">{change}</small>"#)
}

#[tokio::test]
async fn weight_page_has_the_form_with_today_and_no_entries() {
    let db = database().await;

    let response = get(app(&db), "/weight").await;

    assert_current_section(&response, "/weight");
    assert_contains(&response, "<title>Weight – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            "<h1>Weight</h1>",
            r#"<form method="post" action="/weight" class="weight-form">"#,
            r#"<label for="measured_on">Date</label>"#,
            &measured_on_field(&today().to_string(), false),
            r#"<label for="weight">Weight (kg)</label>"#,
            &measure_field("weight", "", None),
            r#"<label for="waist">Waist (cm)</label>"#,
            &measure_field("waist", "", None),
            r#"<button type="submit">Log</button>"#,
            "</form>",
            "<h2>History</h2>",
            NO_ENTRIES,
        ],
    );
    assert_lacks(&response, WEIGHT_FORM_INVALID);
    assert_lacks(&response, "<table>");
    assert_lacks(&response, "<small id=");
}

#[tokio::test]
async fn weight_history_lists_entries_newest_first_with_their_changes() {
    let db = database().await;
    let first = measure(&db, "local", "2025-03-01", Some(82.3), Some(91.0)).await;
    let fourth = measure(&db, "local", "2025-03-04", Some(81.9), None).await;
    let second = measure(&db, "local", "2025-03-02", None, Some(91.5)).await;
    let third = measure(&db, "local", "2025-03-03", Some(82.3), Some(91.5)).await;

    let response = get(app(&db), "/weight").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_lacks(&response, NO_ENTRIES);
    assert_in_order(
        &response,
        &[
            r#"<th scope="col">Date</th>"#,
            r#"<th scope="col">Weight</th>"#,
            r#"<th scope="col">Waist</th>"#,
            r#"<th scope="col"><span class="visually-hidden">Actions</span></th>"#,
            &history_row("2025-03-04", &with_change("81.9 kg", "−0.4"), "–"),
            &history_actions(fourth),
            &history_row(
                "2025-03-03",
                &with_change("82.3 kg", "±0.0"),
                &with_change("91.5 cm", "±0.0"),
            ),
            &history_actions(third),
            &history_row("2025-03-02", "–", &with_change("91.5 cm", "+0.5")),
            &history_actions(second),
            &history_row("2025-03-01", "82.3 kg", "91.0 cm"),
            &history_actions(first),
        ],
    );
}

#[tokio::test]
async fn logging_stores_the_entry_and_redirects_to_the_weight_page() {
    let db = database().await;
    let today = today().to_string();

    let response = post_form(
        app(&db),
        "/weight",
        &[
            ("measured_on", &today),
            ("weight", " 82,46 "),
            ("waist", ""),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), "/weight");
    assert_eq!(
        measurements(&db, "local").await,
        [(today.clone(), Some(82.5), None)]
    );
    let page = get(app(&db), "/weight").await;
    assert_contains(&page, &history_row(&today, "82.5 kg", "–"));
}

#[tokio::test]
async fn logging_only_a_waist_on_a_past_date_is_allowed() {
    let db = database().await;

    let response = post_form(
        app(&db),
        "/weight",
        &[
            ("measured_on", "2025-06-01"),
            ("weight", ""),
            ("waist", "91.5"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-06-01".to_owned(), None, Some(91.5))]
    );
}

#[tokio::test]
async fn logging_invalid_fields_shows_the_page_again_with_a_message() {
    let db = database().await;
    measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let today = today().to_string();
    let tomorrow = self::today().tomorrow().unwrap().to_string();

    for (measured_on, weight, waist, field, message) in [
        ("", "82", "", "measured_on", "Enter the day you measured."),
        (
            "24/12/2026",
            "82",
            "",
            "measured_on",
            "Enter a date such as 2026-12-24.",
        ),
        (
            tomorrow.as_str(),
            "82",
            "",
            "measured_on",
            "The date can't be in the future.",
        ),
        (&today, "abc", "", "weight", "Enter a number, such as 82.5."),
        (&today, "inf", "", "weight", "Enter a number, such as 82.5."),
        (
            &today,
            "19.94",
            "",
            "weight",
            "Enter a weight from 20 to 400 kg.",
        ),
        (
            &today,
            "400.05",
            "",
            "weight",
            "Enter a weight from 20 to 400 kg.",
        ),
        (&today, "", "9l", "waist", "Enter a number, such as 91.5."),
        (
            &today,
            "",
            "29,9",
            "waist",
            "Enter a waist measurement from 30 to 300 cm.",
        ),
        (
            &today,
            "",
            "301",
            "waist",
            "Enter a waist measurement from 30 to 300 cm.",
        ),
        (
            &today,
            " ",
            "",
            "values",
            "Enter a weight or a waist measurement.",
        ),
    ] {
        let response = post_form(
            app(&db),
            "/weight",
            &[
                ("measured_on", measured_on),
                ("weight", weight),
                ("waist", waist),
            ],
        )
        .await;

        let case = format!("{measured_on:?} {weight:?} {waist:?}");
        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{case}");
        assert_current_section_of_invalid(&response);
        assert_contains(&response, WEIGHT_FORM_INVALID);
        // Everything typed is kept, the invalid field is marked, and the
        // history is still shown.
        let described_by = |name: &'static str| match field {
            "values" => Some("values"),
            _ => (field == name).then_some(name),
        };
        assert_in_order(
            &response,
            &[
                &measured_on_field(measured_on, field == "measured_on"),
                &measure_field("weight", weight, described_by("weight")),
                &measure_field("waist", waist, described_by("waist")),
                &history_row("2025-03-01", "82.0 kg", "–"),
            ],
        );
        let message = message.replace('\'', "&#39;");
        assert_contains(
            &response,
            &format!(r#"<small id="{field}-error">{message}</small>"#),
        );
        assert_eq!(response.body.matches("<small id=").count(), 1, "{case}");
    }

    assert_eq!(measurements(&db, "local").await.len(), 1);
}

/// Asserts that a 422 page is the full page with the Weight tab current.
#[track_caller]
fn assert_current_section_of_invalid(response: &TestResponse) {
    assert_full_page(response);
    assert_eq!(response.body.matches(CURRENT_PAGE).count(), 1);
    assert_contains(response, &format!(r#"<a href="/weight" {CURRENT_PAGE}>"#));
}

#[tokio::test]
async fn logging_a_bad_weight_never_saves_the_waist_alone() {
    let db = database().await;
    let today = today().to_string();

    let response = post_form(
        app(&db),
        "/weight",
        &[
            ("measured_on", &today),
            ("weight", "abc"),
            ("waist", "91.5"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(
        &response,
        r#"<small id="weight-error">Enter a number, such as 82.5.</small>"#,
    );
    assert_contains(&response, &measure_field("waist", "91.5", None));
    assert_no_measurements(&db, "local").await;
}

#[tokio::test]
async fn logging_several_invalid_fields_shows_a_message_for_each() {
    let db = database().await;

    let response = post_form(
        app(&db),
        "/weight",
        &[("measured_on", ""), ("weight", "500"), ("waist", "x")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            r#"<small id="measured_on-error">Enter the day you measured.</small>"#,
            r#"<small id="weight-error">Enter a weight from 20 to 400 kg.</small>"#,
            r#"<small id="waist-error">Enter a number, such as 91.5.</small>"#,
        ],
    );
    assert_lacks(&response, "values-error");
}

#[tokio::test]
async fn logging_on_a_date_with_an_entry_links_to_it_and_changes_nothing() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), None).await;

    let response = post_form(
        app(&db),
        "/weight",
        &[
            ("measured_on", " 2025-03-01 "),
            ("weight", ""),
            ("waist", "91.5"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, WEIGHT_FORM_INVALID);
    assert_in_order(
        &response,
        &[
            &measured_on_field(" 2025-03-01 ", true),
            &format!(
                r#"<small id="measured_on-error">You already logged on 2025-03-01. <a href="/weight/{id}/edit">Edit that entry</a></small>"#
            ),
            &measure_field("weight", "", None),
            &measure_field("waist", "91.5", None),
        ],
    );
    assert_eq!(response.body.matches("<small id=").count(), 1);
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), None)]
    );
}

#[tokio::test]
async fn weight_post_that_isnt_a_form_returns_the_rejection_and_saves_nothing() {
    let db = database().await;
    let request = Request::post("/weight")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"weight":"82"}"#))
        .unwrap();

    let response = send(app(&db), request).await;

    assert_eq!(response.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_no_measurements(&db, "local").await;
}

#[tokio::test]
async fn weight_entries_belong_to_the_signed_in_user() {
    let db = database().await;
    let alice = [("Remote-User", "alice")];
    let bob = [("Remote-User", "bob")];
    measure(&db, "bob", "2025-03-01", Some(95.0), None).await;

    // Another user's entry on the same date doesn't block alice.
    let response = post_form_with(
        forward_app(&db, None),
        "/weight",
        &alice,
        &[
            ("measured_on", "2025-03-01"),
            ("weight", "60"),
            ("waist", ""),
        ],
    )
    .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);

    let page = send(forward_app(&db, None), request_as("/weight", &alice)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_contains(&page, &history_row("2025-03-01", "60.0 kg", "–"));
    assert_lacks(&page, "95.0 kg");

    let page = send(forward_app(&db, None), request_as("/weight", &bob)).await;
    assert_contains(&page, &history_row("2025-03-01", "95.0 kg", "–"));
    assert_lacks(&page, "60.0 kg");

    assert_eq!(
        measurements(&db, "alice").await,
        [("2025-03-01".to_owned(), Some(60.0), None)]
    );
    assert_no_measurements(&db, "local").await;
}

#[tokio::test]
async fn weight_page_needs_a_user_in_forward_auth() {
    let db = database().await;

    let page = get(forward_app(&db, None), "/weight").await;
    let log = post_form(
        forward_app(&db, None),
        "/weight",
        &[("measured_on", "2025-03-01"), ("weight", "82")],
    )
    .await;

    assert_unauthorized_message(&page);
    assert_eq!(log.status, StatusCode::UNAUTHORIZED);
    assert_no_measurements(&db, "").await;
}

#[tokio::test]
async fn weight_edit_page_has_the_entry_prefilled() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), None).await;

    let response = get(app(&db), &format!("/weight/{id}/edit")).await;

    assert_current_section(&response, "/weight");
    assert_contains(&response, "<title>Edit entry – Recipe app</title>");
    assert_in_order(
        &response,
        &[
            "<h1>Edit entry</h1>",
            &format!(r#"<form method="post" action="/weight/{id}" class="weight-form">"#),
            r#"<label for="measured_on">Date</label>"#,
            &measured_on_field("2025-03-01", false),
            r#"<label for="weight">Weight (kg)</label>"#,
            &measure_field("weight", "82.0", None),
            r#"<label for="waist">Waist (cm)</label>"#,
            &measure_field("waist", "", None),
            r#"<button type="submit">Save</button>"#,
            r#"<a href="/weight" role="button" class="secondary outline">Cancel</a>"#,
            "</form>",
        ],
    );
    assert_lacks(&response, WEIGHT_FORM_INVALID);
    assert_lacks(&response, "<small id=");
    assert_lacks(&response, "<h2>History</h2>");
}

#[tokio::test]
async fn saving_an_entry_keeps_or_clears_each_value() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), Some(91.5)).await;

    // The prefilled values saved as they are keep the entry as it was.
    let response = post_form(
        app(&db),
        &format!("/weight/{id}"),
        &[
            ("measured_on", "2025-03-01"),
            ("weight", "82.0"),
            ("waist", "91.5"),
        ],
    )
    .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), "/weight");
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), Some(91.5))]
    );

    // An emptied value is removed, and the date can move.
    let response = post_form(
        app(&db),
        &format!("/weight/{id}"),
        &[
            ("measured_on", "2025-03-02"),
            ("weight", "81,46"),
            ("waist", " "),
        ],
    )
    .await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-02".to_owned(), Some(81.5), None)]
    );
    let page = get(app(&db), "/weight").await;
    assert_in_order(
        &page,
        &[
            &history_row("2025-03-02", "81.5 kg", "–"),
            &history_actions(id),
        ],
    );
}

#[tokio::test]
async fn saving_an_entry_without_values_asks_for_one_and_changes_nothing() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), Some(91.5)).await;

    let response = post_form(
        app(&db),
        &format!("/weight/{id}"),
        &[("measured_on", "2025-03-01"), ("weight", ""), ("waist", "")],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_current_section_of_invalid(&response);
    assert_in_order(
        &response,
        &[
            "<h1>Edit entry</h1>",
            WEIGHT_FORM_INVALID,
            &format!(r#"<form method="post" action="/weight/{id}" class="weight-form">"#),
            &measured_on_field("2025-03-01", false),
            &measure_field("weight", "", Some("values")),
            &measure_field("waist", "", Some("values")),
            r#"<small id="values-error">Enter a weight or a waist measurement.</small>"#,
            r#"<button type="submit">Save</button>"#,
        ],
    );
    assert_eq!(response.body.matches("<small id=").count(), 1);
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), Some(91.5))]
    );
}

#[tokio::test]
async fn saving_an_entry_with_invalid_fields_shows_a_message_for_each() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let tomorrow = today().tomorrow().unwrap().to_string();

    let response = post_form(
        app(&db),
        &format!("/weight/{id}"),
        &[
            ("measured_on", &tomorrow),
            ("weight", "abc"),
            ("waist", "301"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            &measured_on_field(&tomorrow, true),
            "<small id=\"measured_on-error\">The date can&#39;t be in the future.</small>",
            &measure_field("weight", "abc", Some("weight")),
            r#"<small id="weight-error">Enter a number, such as 82.5.</small>"#,
            &measure_field("waist", "301", Some("waist")),
            r#"<small id="waist-error">Enter a waist measurement from 30 to 300 cm.</small>"#,
        ],
    );
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), None)]
    );
}

#[tokio::test]
async fn saving_an_entry_on_a_date_with_another_entry_links_to_it() {
    let db = database().await;
    let other = measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let id = measure(&db, "local", "2025-03-02", None, Some(91.5)).await;

    let response = post_form(
        app(&db),
        &format!("/weight/{id}"),
        &[
            ("measured_on", "2025-03-01"),
            ("weight", ""),
            ("waist", "91.0"),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_current_section_of_invalid(&response);
    assert_in_order(
        &response,
        &[
            WEIGHT_FORM_INVALID,
            &format!(r#"<form method="post" action="/weight/{id}" class="weight-form">"#),
            &measured_on_field("2025-03-01", true),
            &format!(
                r#"<small id="measured_on-error">You already logged on 2025-03-01. <a href="/weight/{other}/edit">Edit that entry</a></small>"#
            ),
            &measure_field("weight", "", None),
            &measure_field("waist", "91.0", None),
        ],
    );
    assert_eq!(response.body.matches("<small id=").count(), 1);
    assert_eq!(
        measurements(&db, "local").await,
        [
            ("2025-03-02".to_owned(), None, Some(91.5)),
            ("2025-03-01".to_owned(), Some(82.0), None),
        ]
    );
}

#[tokio::test]
async fn weight_post_to_an_entry_that_isnt_a_form_returns_the_rejection() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let request = Request::post(format!("/weight/{id}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"weight":"83"}"#))
        .unwrap();

    let response = send(app(&db), request).await;

    assert_eq!(response.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), None)]
    );
}

#[tokio::test]
async fn deleting_an_entry_removes_it_and_redirects_to_the_weight_page() {
    let db = database().await;
    let kept = measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let id = measure(&db, "local", "2025-03-02", Some(81.5), None).await;

    let response = post_form(app(&db), &format!("/weight/{id}/delete"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&response, &header::LOCATION), "/weight");
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), None)]
    );
    let page = get(app(&db), "/weight").await;
    assert_contains(&page, &history_actions(kept));
    assert_lacks(&page, &format!("/weight/{id}/"));
    assert_lacks(&page, "2025-03-02");
}

#[tokio::test]
async fn unknown_weight_entries_are_not_found() {
    let db = database().await;
    let id = measure(&db, "local", "2025-03-01", Some(82.0), None).await;
    let deleted = measure(&db, "local", "2025-03-02", Some(81.5), None).await;
    recipe_db::delete_measurement(&db, "local", MeasurementId::new(deleted))
        .await
        .unwrap();

    for path in [
        deleted.to_string(),
        "999".to_owned(),
        format!("0{id}"),
        format!("+{id}"),
        "abc".to_owned(),
    ] {
        let edit = get(app(&db), &format!("/weight/{path}/edit")).await;
        let update = post_form(
            app(&db),
            &format!("/weight/{path}"),
            &[("measured_on", "2025-03-03"), ("weight", "80")],
        )
        .await;
        let invalid = post_form(
            app(&db),
            &format!("/weight/{path}"),
            &[("measured_on", "2025-03-03"), ("weight", "")],
        )
        .await;
        let delete = post_form(app(&db), &format!("/weight/{path}/delete"), &[]).await;

        for response in [edit, update, invalid, delete] {
            assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
            assert_full_page(&response);
        }
    }
    assert_eq!(
        measurements(&db, "local").await,
        [("2025-03-01".to_owned(), Some(82.0), None)]
    );
}

#[tokio::test]
async fn another_users_weight_entry_is_not_found() {
    let db = database().await;
    let alice = [("Remote-User", "alice")];
    let bobs = measure(&db, "bob", "2025-03-01", Some(95.0), None).await;
    measure(&db, "alice", "2025-03-02", Some(60.0), None).await;

    let edit = send(
        forward_app(&db, None),
        request_as(&format!("/weight/{bobs}/edit"), &alice),
    )
    .await;
    // Even to a date alice has logged on, the entry is not found, never a
    // duplicate.
    let update = post_form_with(
        forward_app(&db, None),
        &format!("/weight/{bobs}"),
        &alice,
        &[
            ("measured_on", "2025-03-02"),
            ("weight", "61"),
            ("waist", ""),
        ],
    )
    .await;
    let invalid = post_form_with(
        forward_app(&db, None),
        &format!("/weight/{bobs}"),
        &alice,
        &[("measured_on", "2025-03-01"), ("weight", ""), ("waist", "")],
    )
    .await;
    let delete = post_form_with(
        forward_app(&db, None),
        &format!("/weight/{bobs}/delete"),
        &alice,
        &[],
    )
    .await;

    for response in [edit, update, invalid, delete] {
        assert_eq!(response.status, StatusCode::NOT_FOUND);
        assert_full_page(&response);
        assert_lacks(&response, "95.0");
    }
    assert_eq!(
        measurements(&db, "bob").await,
        [("2025-03-01".to_owned(), Some(95.0), None)]
    );
    assert_eq!(
        measurements(&db, "alice").await,
        [("2025-03-02".to_owned(), Some(60.0), None)]
    );

    // Bob can still edit and delete his own entry.
    let bob = [("Remote-User", "bob")];
    let edit = send(
        forward_app(&db, None),
        request_as(&format!("/weight/{bobs}/edit"), &bob),
    )
    .await;
    assert_eq!(edit.status, StatusCode::OK);
    assert_contains(&edit, &measure_field("weight", "95.0", None));
    let delete = post_form_with(
        forward_app(&db, None),
        &format!("/weight/{bobs}/delete"),
        &bob,
        &[],
    )
    .await;
    assert_eq!(delete.status, StatusCode::SEE_OTHER);
    assert_no_measurements(&db, "bob").await;
}
