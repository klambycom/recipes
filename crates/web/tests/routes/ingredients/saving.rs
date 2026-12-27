//! The amount fragment, the preview, saving and removing a match, and the
//! 409 responses.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use recipe_db::SqlitePool;
use recipe_domain::food::FoodId;
use recipe_domain::recipe::RecipeId;
use recipe_domain::unit::FoodUnitId;

use crate::foods::units::add_unit;
use crate::ingredients::editor::{
    NEXT_DISABLED, assert_head, assert_line, food_radio, foods_uri, head_facts, line_link,
    line_text, next_button, panel_root,
};
use crate::support::{
    TestResponse, app, assert_contains, assert_fragment, assert_in_order, assert_lacks, create,
    database, draft, get, header, htmx_request, ingredient, insert_food, post_form, send,
};

/// The URI of a line's amount fragment for the food `food_id`.
fn amount_uri(id: i64, position: u32, food_id: &str) -> String {
    format!("/recipes/{id}/ingredients/{position}/amount?food_id={food_id}")
}

/// Checks the amount fragment's amount, its unit list, which unit is
/// selected, and the link to the food page.
#[track_caller]
pub(crate) fn assert_amount_fields(
    response: &TestResponse,
    position: u32,
    amount: &str,
    units: &[(&str, &str)],
    selected: &str,
    food: Option<FoodId>,
) {
    let mut needles = vec![format!(
        r#"<input id="amount-{position}" name="amount" type="text" inputmode="decimal" autocomplete="off" value="{amount}" hx-get="#
    )];
    needles.push(format!(
        r#"<select id="unit-{position}" name="unit" hx-get="#
    ));
    for (value, name) in units {
        let attribute = if *value == selected { " selected" } else { "" };
        needles.push(format!(
            r#"<option value="{value}"{attribute}>{name}</option>"#
        ));
    }
    needles.push("</select>".to_owned());
    if let Some(food) = food {
        needles.push(format!(
            r#"<a href="/foods/{}">Units for this food</a>"#,
            food.get()
        ));
    } else {
        assert_lacks(response, "Units for this food");
    }
    let needles: Vec<&str> = needles.iter().map(String::as_str).collect();
    assert_in_order(response, &needles);
    assert_eq!(
        response.body.matches("<option").count(),
        units.len(),
        "{}",
        response.body
    );
    assert_eq!(response.body.matches(" selected").count(), 1);
}

pub(crate) const BUILT_IN: [(&str, &str); 3] = [("g", "g"), ("hg", "hg"), ("kg", "kg")];

#[tokio::test]
async fn amount_fragment_prefills_a_unit_of_the_food() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    let dl = add_unit(&db, tomatoes, "dl", 102.5).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![
        ingredient(None, "2 burk krossade tomater", None),
        ingredient(None, "1,5 Dl. krossade tomater", None),
        // At most 3 decimals, not 0.3333333333333333.
        ingredient(None, "1/3 dl krossade tomater", None),
    ];
    let id = create(&db, &draft).await;
    let food_id = tomatoes.get().to_string();
    let (burk, dl) = (format!("u{burk}"), format!("u{dl}"));
    let units = [
        BUILT_IN[0],
        BUILT_IN[1],
        BUILT_IN[2],
        (burk.as_str(), "burk"),
        (dl.as_str(), "dl"),
    ];

    for (position, amount, selected) in [(0, "2", &burk), (1, "1.5", &dl), (2, "0.333", &dl)] {
        let uri = amount_uri(id, position, &food_id);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
        assert_fragment(&response);
        assert!(
            response
                .body
                .starts_with(r#"<div class="ingredient-amount">"#),
            "{}",
            response.body
        );
        assert_amount_fields(
            &response,
            position,
            amount,
            &units,
            selected,
            Some(tomatoes),
        );
        assert_lacks(&response, "<form");
        assert_lacks(&response, "<li");
    }
}

#[tokio::test]
async fn amount_fragment_prefills_built_in_units_for_any_food() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "500 g nötfärs", None),
        ingredient(None, "ca 1,5 KG nötfärs", None),
        ingredient(None, "½ hg nötfärs", None),
    ];
    let id = create(&db, &draft).await;
    let food_id = beef.get().to_string();

    for (position, amount, selected) in [(0, "500", "g"), (1, "1.5", "kg"), (2, "0.5", "hg")] {
        let response = send(
            app(&db),
            htmx_request(&amount_uri(id, position, &food_id), None),
        )
        .await;

        assert_eq!(response.status, StatusCode::OK);
        assert_amount_fields(&response, position, amount, &BUILT_IN, selected, Some(beef));
    }
}

#[tokio::test]
async fn amount_fragment_without_a_known_unit_leaves_the_amount_empty() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![
        ingredient(None, "2 burkar krossade tomater", None),
        ingredient(None, "krossade tomater", None),
        ingredient(None, "2", None),
        // Amounts that would show as 0 with 3 decimals.
        ingredient(None, "1/10000 g krossade tomater", None),
        ingredient(None, "0,0004 kg krossade tomater", None),
        ingredient(None, "0,0004 burk krossade tomater", None),
    ];
    let id = create(&db, &draft).await;
    let food_id = tomatoes.get().to_string();
    let burk = format!("u{burk}");
    let units = [
        BUILT_IN[0],
        BUILT_IN[1],
        BUILT_IN[2],
        (burk.as_str(), "burk"),
    ];

    for position in 0..6 {
        let response = send(
            app(&db),
            htmx_request(&amount_uri(id, position, &food_id), None),
        )
        .await;

        assert_eq!(response.status, StatusCode::OK);
        assert_amount_fields(&response, position, "", &units, "g", Some(tomatoes));
    }
}

#[tokio::test]
async fn amount_fragment_without_a_known_food_has_only_built_in_units() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    add_unit(&db, tomatoes, "burk", 400.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![
        ingredient(None, "2 burk krossade tomater", None),
        ingredient(None, "500 g krossade tomater", None),
    ];
    let id = create(&db, &draft).await;
    let unknown = (tomatoes.get() + 1).to_string();
    let padded = format!("0{}", tomatoes.get());

    for query in ["", "?food_id=", "?food_id=abc", "?food_id=-1"]
        .into_iter()
        .map(str::to_owned)
        .chain([format!("?food_id={unknown}"), format!("?food_id={padded}")])
    {
        for (position, amount, selected) in [(0, "", "g"), (1, "500", "g")] {
            let uri = format!("/recipes/{id}/ingredients/{position}/amount{query}");
            let response = send(app(&db), htmx_request(&uri, None)).await;

            assert_eq!(response.status, StatusCode::OK, "{uri}");
            assert_amount_fields(&response, position, amount, &BUILT_IN, selected, None);
        }
    }

    // Without htmx, the fragment is returned too.
    let response = get(app(&db), &amount_uri(id, 1, "")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_amount_fields(&response, 1, "500", &BUILT_IN, "g", None);
}

#[tokio::test]
async fn amount_fragment_returns_404_for_unknown_recipe_or_position() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", None)];
    let id = create(&db, &draft).await;
    let food_id = salt.get().to_string();

    for uri in [
        amount_uri(999, 0, &food_id),
        amount_uri(id, 1, &food_id),
        format!("/recipes/0{id}/ingredients/0/amount?food_id={food_id}"),
        format!("/recipes/{id}/ingredients/abc/amount?food_id={food_id}"),
        format!("/recipes/{id}/ingredients/01/amount?food_id={food_id}"),
    ] {
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
}

/// The grams preview of line `position`, with the figures (an empty string
/// for none) and the link to the units of `food`.
fn preview(position: u32, figures: &str, food: Option<FoodId>) -> String {
    let link = food.map_or(String::new(), |food| {
        format!(
            r#" <a href="/foods/{}">Units for this food</a>"#,
            food.get()
        )
    });
    format!(r#"<p id="amount-preview-{position}" class="amount-preview">{figures}{link}</p>"#)
}

#[tokio::test]
async fn amount_fragment_has_the_preview_and_its_triggers() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let paket = add_unit(&db, beef, "paket", 500.0).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "500 g nötfärs", None),
        ingredient(None, "nötfärs", None),
        ingredient(None, "1 paket nötfärs", None),
    ];
    let id = create(&db, &draft).await;
    let food_id = beef.get().to_string();
    let triggers = |position: u32, trigger: &str| {
        format!(
            r##"hx-get="/recipes/{id}/ingredients/{position}/preview" hx-trigger="{trigger}" hx-include="#food-results-{position}, #food-amount-{position}" hx-target="#amount-preview-{position}" hx-swap="outerHTML">"##
        )
    };

    let response = send(app(&db), htmx_request(&amount_uri(id, 0, &food_id), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            &format!(
                r#"<input id="amount-0" name="amount" type="text" inputmode="decimal" autocomplete="off" value="500" {}"#,
                triggers(0, "input changed delay:300ms")
            ),
            &format!(
                r#"<select id="unit-0" name="unit" {}"#,
                triggers(0, "change")
            ),
            "</select>",
            &preview(
                0,
                "= <strong>500 g</strong> · 1000 kcal · 100.0 g protein",
                Some(beef),
            ),
        ],
    );
    assert_eq!(
        response.body.matches(r#"<p id="amount-preview-"#).count(),
        1
    );

    // A food unit, prefilled from the line.
    let response = send(app(&db), htmx_request(&amount_uri(id, 2, &food_id), None)).await;
    assert_contains(&response, &format!(r#"<option value="u{paket}" selected>"#));
    assert_contains(
        &response,
        &preview(
            2,
            "= <strong>500 g</strong> · 1000 kcal · 100.0 g protein",
            Some(beef),
        ),
    );

    // Without an amount, only the link.
    let response = send(app(&db), htmx_request(&amount_uri(id, 1, &food_id), None)).await;
    assert_contains(&response, &preview(1, "", Some(beef)));

    // Without a food, an empty preview.
    let response = send(app(&db), htmx_request(&amount_uri(id, 0, ""), None)).await;
    assert_contains(&response, &preview(0, "", None));
}

#[tokio::test]
async fn panel_and_search_have_the_preview_for_the_stored_food() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "500 g nötfärs", Some((beef, 12.5))),
        ingredient(None, "500 g nötfärs", None),
    ];
    let id = create(&db, &draft).await;

    let response = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/0/edit"), None),
    )
    .await;
    assert_in_order(
        &response,
        &[
            r#"<div id="food-amount-0">"#,
            &preview(
                0,
                "= <strong>12.5 g</strong> · 25 kcal · 2.5 g protein",
                Some(beef),
            ),
            r#"<button type="submit">Save</button>"#,
        ],
    );

    // An unmatched line has no food yet, so the preview is empty.
    let response = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/1/edit"), None),
    )
    .await;
    assert_contains(&response, &preview(1, "", None));

    // A new search resets the preview with the amount.
    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "nötfärs"), None)).await;
    assert_in_order(
        &response,
        &[
            r#"<div id="food-amount-0" hx-swap-oob="true">"#,
            &preview(
                0,
                "= <strong>500 g</strong> · 1000 kcal · 100.0 g protein",
                Some(beef),
            ),
        ],
    );
}

/// The URI of a line's grams preview.
fn preview_uri(id: i64, position: u32, food_id: &str, amount: &str, unit: &str) -> String {
    let query =
        serde_urlencoded::to_string([("food_id", food_id), ("amount", amount), ("unit", unit)])
            .unwrap();
    format!("/recipes/{id}/ingredients/{position}/preview?{query}")
}

#[tokio::test]
async fn preview_shows_the_grams_kcal_and_protein_like_a_save() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let paket = add_unit(&db, beef, "paket", 500.0).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "salt", None),
        ingredient(None, "nötfärs", None),
    ];
    let id = create(&db, &draft).await;
    let food_id = beef.get().to_string();
    let paket = format!("u{paket}");

    for (amount, unit, figures) in [
        (
            "200",
            "g",
            "= <strong>200 g</strong> · 400 kcal · 40.0 g protein",
        ),
        (
            " 1,5 ",
            "hg",
            "= <strong>150 g</strong> · 300 kcal · 30.0 g protein",
        ),
        (
            "0.07",
            "hg",
            "= <strong>7 g</strong> · 14 kcal · 1.4 g protein",
        ),
        (
            "2",
            "kg",
            "= <strong>2000 g</strong> · 4000 kcal · 400.0 g protein",
        ),
        ("1/2", "g", ""),
        (
            "2",
            paket.as_str(),
            "= <strong>1000 g</strong> · 2000 kcal · 200.0 g protein",
        ),
    ] {
        let uri = preview_uri(id, 1, &food_id, amount, unit);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
        assert_fragment(&response);
        assert_eq!(
            response.body.trim(),
            preview(1, figures, Some(beef)),
            "{uri}"
        );
    }

    // Without htmx, the fragment is returned too.
    let response = get(app(&db), &preview_uri(id, 0, &food_id, "100", "g")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.body.trim(),
        preview(
            0,
            "= <strong>100 g</strong> · 200 kcal · 20.0 g protein",
            Some(beef)
        )
    );
}

#[tokio::test]
async fn preview_without_a_valid_amount_or_unit_has_only_the_link() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let pork = insert_food(&db, "Fläskfärs", [250.0, 17.0, 0.0, 20.0]).await;
    let other = add_unit(&db, pork, "paket", 500.0).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![ingredient(None, "nötfärs", None)];
    let id = create(&db, &draft).await;
    let food_id = beef.get().to_string();
    let other = format!("u{other}");

    for (amount, unit) in [
        ("", "g"),
        ("   ", "g"),
        ("abc", "g"),
        ("0", "g"),
        ("-1", "g"),
        ("NaN", "g"),
        ("1,5,3", "g"),
        // The grams aren't finite.
        ("1e308", "kg"),
        ("200", ""),
        ("200", "dl"),
        ("200", "u"),
        ("200", "uabc"),
        // A unit of another food, like a save.
        ("200", other.as_str()),
    ] {
        let uri = preview_uri(id, 0, &food_id, amount, unit);
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_eq!(response.body.trim(), preview(0, "", Some(beef)), "{uri}");
    }

    // Without any query, no food either.
    let uri = format!("/recipes/{id}/ingredients/0/preview");
    let response = send(app(&db), htmx_request(&uri, None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.trim(), preview(0, "", None));
}

#[tokio::test]
async fn preview_without_a_known_food_is_empty() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![ingredient(None, "nötfärs", None)];
    let id = create(&db, &draft).await;
    let unknown = (beef.get() + 1).to_string();

    for food_id in ["", "abc", "-1", unknown.as_str()] {
        let uri = preview_uri(id, 0, food_id, "200", "g");
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_eq!(response.body.trim(), preview(0, "", None), "{uri}");
    }
}

#[tokio::test]
async fn preview_returns_404_for_unknown_recipe_or_position() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", None)];
    let id = create(&db, &draft).await;
    let food_id = salt.get().to_string();
    let query = format!("food_id={food_id}&amount=5&unit=g");

    for uri in [
        preview_uri(999, 0, &food_id, "5", "g"),
        preview_uri(id, 1, &food_id, "5", "g"),
        format!("/recipes/0{id}/ingredients/0/preview?{query}"),
        format!("/recipes/abc/ingredients/0/preview?{query}"),
        format!("/recipes/{id}/ingredients/abc/preview?{query}"),
        format!("/recipes/{id}/ingredients/01/preview?{query}"),
        format!("/recipes/{id}/ingredients/-1/preview?{query}"),
    ] {
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
}

/// Posts the fields as a URL-encoded form with the `HX-Request` header, like
/// htmx.
fn htmx_post(uri: &str, fields: &[(&str, &str)]) -> Request<Body> {
    Request::post(uri)
        .header("HX-Request", "true")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(serde_urlencoded::to_string(fields).unwrap()))
        .unwrap()
}

/// The food and grams stored for the line at `position`.
async fn stored_match(db: &SqlitePool, id: i64, position: usize) -> Option<(FoodId, f64)> {
    let stored = recipe_db::get_recipe(db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    stored.recipe.ingredients[position]
        .food()
        .map(|(food, grams)| (food.id, grams.get()))
}

const CHANGED: &str = "This recipe has changed since the page was loaded.";

#[track_caller]
fn assert_changed(response: &TestResponse, id: i64) {
    assert_eq!(response.status, StatusCode::CONFLICT, "{}", response.body);
    assert_fragment(response);
    assert!(
        response
            .body
            .starts_with(r#"<div class="match-changed" role="alert">"#),
        "{}",
        response.body
    );
    assert_in_order(
        response,
        &[
            CHANGED,
            &format!(r#"<a href="/recipes/{id}/ingredients">Reload the page.</a>"#),
            "</div>",
        ],
    );
    assert_lacks(response, "<li");
    assert_lacks(response, "hx-swap-oob");
    assert_lacks(response, "match-panel-body");
}

/// The line in the list after a save or a remove, swapped out of band. It
/// stays selected.
fn line_out_of_band(id: i64, position: u32) -> String {
    format!(
        r#"<li id="match-line-{position}" hx-swap-oob="true">
  {}"#,
        line_link(id, position, true)
    )
}

/// Checks the response to a successful save or remove: the panel for line
/// `position` with the `note`, then the line and the head out of band.
#[track_caller]
fn assert_saved(response: &TestResponse, id: i64, position: u32, note: &str) {
    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    assert!(header(response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_fragment(response);
    assert!(
        response.body.starts_with(&panel_root(position, true)),
        "{}",
        response.body
    );
    assert_in_order(
        response,
        &[
            &format!(r#"<p class="match-note" role="status">{note}</p>"#),
            r#"<button type="submit">Save</button>"#,
            "</form>",
            &line_out_of_band(id, position),
            "</li>",
            r#"<header id="match-head" class="match-head" hx-swap-oob="true">"#,
            "</header>",
        ],
    );
    assert_eq!(response.body.matches("hx-swap-oob").count(), 2);
    assert_eq!(response.body.matches("<li id=").count(), 1);
}

#[tokio::test]
async fn saving_a_match_returns_the_panel_the_line_and_the_head() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Köttbullar", 2);
    draft.ingredients = vec![
        ingredient(None, "500 g nötfärs", None),
        ingredient(None, "1 tsk salt", None),
    ];
    let id = create(&db, &draft).await;
    let beef_id = beef.get().to_string();

    let response = send(
        app(&db),
        htmx_post(
            &format!("/recipes/{id}/ingredients/0"),
            &[
                ("text", "500 g nötfärs"),
                ("food_id", &beef_id),
                ("amount", "500"),
                ("unit", "g"),
                ("q", "nötfärs"),
            ],
        ),
    )
    .await;

    assert_saved(&response, id, 0, "Saved");
    // The panel stays on the line, with the posted query and the food
    // checked, and now has Remove match.
    assert_in_order(
        &response,
        &[
            r#"<p class="match-panel-eyebrow">Line 1 of 2</p>"#,
            r#"name="q" value="nötfärs" "#,
            &food_radio(beef, true),
            r#"autocomplete="off" value="500" hx-get="#,
            r#"<button type="submit">Save</button>"#,
            &next_button(id, 1),
            r#"<button type="button" class="match-remove" hx-post="#,
            ">Remove match</button>",
        ],
    );
    assert_line(
        &response,
        id,
        0,
        true,
        "500 g nötfärs",
        Some("Nötfärs · 500 g"),
    );
    assert_head(
        &response,
        id,
        "Köttbullar",
        true,
        Some(head_facts(
            1,
            2,
            Some("<strong>≈ 500 kcal</strong> · <strong>50.0 g</strong>"),
            50,
        )),
    );
    assert_eq!(stored_match(&db, id, 0).await, Some((beef, 500.0)));
    assert_eq!(stored_match(&db, id, 1).await, None);

    // The full page shows the match, and its head isn't out of band.
    let page = get(app(&db), &format!("/recipes/{id}/ingredients")).await;
    assert_contains(&page, "Nötfärs · 500 g");
    assert_lacks(&page, "hx-swap-oob");
    assert_lacks(&page, "data-saved");
    assert_lacks(&page, "match-note");
}

#[tokio::test]
async fn saving_changes_only_the_line_at_its_position() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let flakes = insert_food(&db, "Flingsalt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
        ingredient(Some("Sås"), "1 tsk salt", Some((salt, 5.0))),
    ];
    let id = create(&db, &draft).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();
    let flakes_id = flakes.get().to_string();

    // The text may differ in surrounding spaces and line breaks.
    let response = send(
        app(&db),
        htmx_post(
            &format!("/recipes/{id}/ingredients/1"),
            &[
                ("text", " 1 tsk salt\r\n"),
                ("food_id", &flakes_id),
                ("amount", " 4,5 "),
                ("unit", "g"),
                ("q", "salt"),
            ],
        ),
    )
    .await;

    assert_saved(&response, id, 1, "Saved");
    assert_line(
        &response,
        id,
        1,
        true,
        "1 tsk salt",
        Some("Flingsalt · 4.5 g"),
    );
    assert_contains(&response, NEXT_DISABLED);
    assert_eq!(stored_match(&db, id, 0).await, Some((salt, 5.0)));
    assert_eq!(stored_match(&db, id, 1).await, Some((flakes, 4.5)));
}

#[tokio::test]
async fn removing_a_match_returns_the_panel_the_unmatched_line_and_the_head() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let flakes = insert_food(&db, "Flingsalt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
        ingredient(None, "2 tsk salt", Some((salt, 10.0))),
    ];
    let id = create(&db, &draft).await;
    let salt_id = salt.get().to_string();
    let uri = format!("/recipes/{id}/ingredients/0/remove");
    // htmx sends the whole form and the query.
    let fields = [
        ("text", "1 tsk salt"),
        ("food_id", salt_id.as_str()),
        ("amount", "5"),
        ("unit", "g"),
        ("q", "flingsalt"),
    ];

    let response = send(app(&db), htmx_post(&uri, &fields)).await;

    assert_saved(&response, id, 0, "Removed");
    // The panel keeps the posted query and its results, with no food
    // checked and no Remove match.
    assert_in_order(
        &response,
        &[
            r#"name="q" value="flingsalt" "#,
            &food_radio(flakes, false),
            r#"autocomplete="off" value="" hx-get="#,
        ],
    );
    assert_lacks(&response, &food_radio(salt, false));
    assert_lacks(&response, " checked");
    assert_lacks(&response, "Remove match");
    assert_line(&response, id, 0, true, "1 tsk salt", None);
    assert_head(
        &response,
        id,
        "Gryta",
        true,
        Some(head_facts(
            1,
            2,
            Some("<strong>≈ 0 kcal</strong> · <strong>0.0 g</strong>"),
            50,
        )),
    );
    assert_eq!(stored_match(&db, id, 0).await, None);
    assert_eq!(stored_match(&db, id, 1).await, Some((salt, 10.0)));

    // Without htmx, the last match is removed and the fragment returned.
    // Without a query, the panel has the one guessed from the line.
    let uri = format!("/recipes/{id}/ingredients/1/remove");
    let response = post_form(app(&db), &uri, &[("text", "2 tsk salt")]).await;

    assert_saved(&response, id, 1, "Removed");
    assert_in_order(
        &response,
        &[r#"name="q" value="salt" "#, &food_radio(salt, false)],
    );
    assert_line(&response, id, 1, true, "2 tsk salt", None);
    assert_head(
        &response,
        id,
        "Gryta",
        true,
        Some(head_facts(0, 2, None, 0)),
    );
    assert_eq!(stored_match(&db, id, 1).await, None);
}

#[tokio::test]
async fn editor_buttons_post_to_save_and_remove() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", Some((salt, 5.0)))];
    let id = create(&db, &draft).await;
    let editor = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/0/edit"), None),
    )
    .await;
    let posts: Vec<&str> = editor
        .body
        .split(r#"hx-post=""#)
        .skip(1)
        .map(|rest| rest.split_once('"').unwrap().0)
        .collect();
    let [save_uri, remove_uri] = posts[..] else {
        panic!("expected two hx-post attributes in:\n{}", editor.body);
    };
    let salt_id = salt.get().to_string();

    let response = send(
        app(&db),
        htmx_post(
            save_uri,
            &[
                ("text", "1 tsk salt"),
                ("food_id", &salt_id),
                ("amount", "6"),
                ("unit", "g"),
            ],
        ),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{save_uri}");
    assert_eq!(stored_match(&db, id, 0).await, Some((salt, 6.0)));

    let response = send(app(&db), htmx_post(remove_uri, &[("text", "1 tsk salt")])).await;
    assert_eq!(response.status, StatusCode::OK, "{remove_uri}");
    assert_eq!(stored_match(&db, id, 0).await, None);
}

#[tokio::test]
async fn saving_without_a_food_shows_the_editor_again() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let organic = insert_food(&db, "Nötfärs ekologisk", [210.0, 19.5, 0.0, 14.0]).await;
    let mut draft = draft("Köttbullar", 2);
    draft.ingredients = vec![ingredient(None, "500 g nötfärs", None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");

    for fields in [
        vec![
            ("text", "500 g nötfärs"),
            ("amount", "500,5"),
            ("unit", "g"),
            ("q", "nötfärs"),
        ],
        vec![
            ("text", "500 g nötfärs"),
            ("food_id", ""),
            ("amount", "500,5"),
            ("unit", "g"),
            ("q", "nötfärs"),
        ],
        vec![
            ("text", "500 g nötfärs"),
            ("food_id", "abc"),
            ("amount", "500,5"),
            ("unit", "g"),
            ("q", "nötfärs"),
        ],
    ] {
        let response = send(app(&db), htmx_post(&uri, &fields)).await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{fields:?}"
        );
        assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
        assert_fragment(&response);
        assert!(
            response.body.starts_with(&panel_root(0, false)),
            "{}",
            response.body
        );
        assert_in_order(
            &response,
            &[
                r#"<input id="food-search-0" type="search" name="q" value="nötfärs" "#,
                r##"<fieldset hx-target:inherited="#food-amount-0" aria-describedby="food-error-0">"##,
                &food_radio(beef, false),
                &food_radio(organic, false),
                "</fieldset>",
                r#"<input type="hidden" name="text" value="500 g nötfärs">"#,
                r#"<input id="amount-0" name="amount" type="text" inputmode="decimal" autocomplete="off" value="500,5" hx-get="#,
                r#"<select id="unit-0" name="unit" hx-get="#,
                r#"<option value="g" selected>g</option>"#,
                "</select>",
                r#"<small id="food-error-0" class="form-errors food-error">Choose a food.</small>"#,
                r#"<button type="submit">Save</button>"#,
            ],
        );
        assert_lacks(&response, " checked");
        assert_lacks(&response, "Amount must be");
        assert_lacks(&response, "Units for this food");
        assert_eq!(stored_match(&db, id, 0).await, None);
    }
}

#[tokio::test]
async fn saving_an_invalid_amount_shows_the_editor_again() {
    let db = database().await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let whipping = insert_food(&db, "Vispgrädde", [340.0, 2.1, 3.0, 36.0]).await;
    let mut draft = draft("Sås", 2);
    draft.ingredients = vec![ingredient(None, "2 dl grädde", Some((cream, 200.0)))];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");
    let whipping_id = whipping.get().to_string();

    let dl = add_unit(&db, whipping, "dl", 100.0).await;
    let dl_value = format!("u{dl}");

    for amount in ["", "0", "-1", "abc", "NaN", "inf", "0,000001"] {
        let response = send(
            app(&db),
            htmx_post(
                &uri,
                &[
                    ("text", "2 dl grädde"),
                    ("food_id", &whipping_id),
                    ("amount", amount),
                    ("unit", &dl_value),
                    ("q", "grädde"),
                ],
            ),
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{amount}"
        );
        // The stored food stays first, and the posted food stays checked.
        assert_in_order(
            &response,
            &[
                r#"name="q" value="grädde" "#,
                r##"<fieldset hx-target:inherited="#food-amount-0">"##,
                &food_radio(cream, false),
                &food_radio(whipping, true),
                &format!(
                    r#"<input id="amount-0" name="amount" type="text" inputmode="decimal" autocomplete="off" value="{amount}" aria-invalid="true" aria-describedby="amount-error-0" hx-get="#
                ),
                r#"<small id="amount-error-0">Amount must be a number greater than 0.</small>"#,
                r#"<select id="unit-0" name="unit" hx-get="#,
                &format!(r#"<option value="{dl_value}" selected>dl</option>"#),
                &format!(r#"<a href="/foods/{whipping_id}">Units for this food</a>"#),
                ">Remove match</button>",
            ],
        );
        assert_lacks(&response, "Choose a food.");
        assert_lacks(&response, "Choose a unit.");
        assert_eq!(stored_match(&db, id, 0).await, Some((cream, 200.0)));
    }

    // An amount whose grams overflow is invalid too.
    let response = send(
        app(&db),
        htmx_post(
            &uri,
            &[
                ("text", "2 dl grädde"),
                ("food_id", &whipping_id),
                ("amount", "1e306"),
                ("unit", "kg"),
                ("q", "grädde"),
            ],
        ),
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            r#"value="1e306" aria-invalid="true""#,
            "Amount must be a number greater than 0.",
            r#"<option value="kg" selected>kg</option>"#,
        ],
    );
    assert_eq!(stored_match(&db, id, 0).await, Some((cream, 200.0)));

    // No food and an invalid amount: the first check wins.
    let response = send(
        app(&db),
        htmx_post(
            &uri,
            &[
                ("text", "2 dl grädde"),
                ("amount", "x"),
                ("unit", "g"),
                ("q", ""),
            ],
        ),
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            r##"<fieldset hx-target:inherited="#food-amount-0" aria-describedby="food-error-0">"##,
            &food_radio(cream, false),
            r#"autocomplete="off" value="x" hx-get="#,
            "Choose a food.",
        ],
    );
    assert_lacks(&response, "Amount must be");
}

#[tokio::test]
async fn saving_an_unknown_food_shows_the_editor_again() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Köttbullar", 2);
    draft.ingredients = vec![ingredient(None, "500 g nötfärs", None)];
    let id = create(&db, &draft).await;
    let unknown = (beef.get() + 1).to_string();

    let response = send(
        app(&db),
        htmx_post(
            &format!("/recipes/{id}/ingredients/0"),
            &[
                ("text", "500 g nötfärs"),
                ("food_id", &unknown),
                ("amount", "500"),
                ("unit", "g"),
                ("q", "nötfärs"),
            ],
        ),
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_fragment(&response);
    assert_in_order(
        &response,
        &[
            &panel_root(0, false),
            r#"name="q" value="nötfärs" "#,
            r##"<fieldset hx-target:inherited="#food-amount-0" aria-describedby="food-error-0">"##,
            &food_radio(beef, false),
            r#"autocomplete="off" value="500" hx-get="#,
            "Choose a food.",
        ],
    );
    assert_lacks(&response, " checked");
    assert_eq!(stored_match(&db, id, 0).await, None);
}

#[tokio::test]
async fn saving_with_a_unit_stores_amount_times_its_weight() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "2 burk krossade tomater", None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");
    let food_id = tomatoes.get().to_string();
    let burk = format!("u{burk}");

    for (amount, unit, grams, shown) in [
        ("2", burk.as_str(), 800.0, "800"),
        ("1,5", burk.as_str(), 600.0, "600"),
        ("0.5", "kg", 500.0, "500"),
        // Rounded to 3 decimals: 0.07 × 100 is 7.000000000000001.
        ("0,07", "hg", 7.0, "7"),
        ("12,5", "g", 12.5, "12.5"),
    ] {
        let response = send(
            app(&db),
            htmx_post(
                &uri,
                &[
                    ("text", "2 burk krossade tomater"),
                    ("food_id", &food_id),
                    ("amount", amount),
                    ("unit", unit),
                    ("q", "krossade tomater"),
                ],
            ),
        )
        .await;

        assert_eq!(response.status, StatusCode::OK, "{amount} {unit}");
        assert_contains(
            &response,
            &line_text(
                "2 burk krossade tomater",
                Some(&format!("Krossade tomater · {shown} g")),
            ),
        );
        assert_eq!(
            stored_match(&db, id, 0).await,
            Some((tomatoes, grams)),
            "{amount} {unit}"
        );
    }
}

#[tokio::test]
async fn saving_change_unchanged_rounds_the_stored_grams() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 33.333_33))),
        ingredient(None, "1 nypa salt", Some((salt, 0.0004))),
    ];
    let id = create(&db, &draft).await;
    let food_id = salt.get().to_string();

    for (position, text, shown) in [(0, "1 tsk salt", "33.33333"), (1, "1 nypa salt", "0.0004")] {
        let editor = send(
            app(&db),
            htmx_request(&format!("/recipes/{id}/ingredients/{position}/edit"), None),
        )
        .await;
        assert_in_order(
            &editor,
            &[
                &format!(
                    r#"<input id="amount-{position}" name="amount" type="text" inputmode="decimal" autocomplete="off" value="{shown}" hx-get="#
                ),
                r#"<option value="g" selected>g</option>"#,
            ],
        );

        let response = send(
            app(&db),
            htmx_post(
                &format!("/recipes/{id}/ingredients/{position}"),
                &[
                    ("text", text),
                    ("food_id", &food_id),
                    ("amount", shown),
                    ("unit", "g"),
                    ("q", "salt"),
                ],
            ),
        )
        .await;

        if position == 0 {
            assert_eq!(response.status, StatusCode::OK, "{}", response.body);
            assert_eq!(stored_match(&db, id, 0).await, Some((salt, 33.333)));
        } else {
            // Below 0.0005 g the rounded grams are 0.
            assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_contains(&response, "Amount must be a number greater than 0.");
            assert_eq!(stored_match(&db, id, 1).await, Some((salt, 0.0004)));
        }
    }
}

#[tokio::test]
async fn saving_a_unit_the_food_doesnt_have_shows_the_editor_again() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let passata = insert_food(&db, "Passerade tomater", [30.0, 1.4, 5.0, 0.2]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    let paket = add_unit(&db, passata, "paket", 500.0).await;
    let deleted = add_unit(&db, passata, "dl", 100.0).await;
    recipe_db::delete_food_unit(&db, passata, FoodUnitId::new(deleted))
        .await
        .unwrap();
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "2 burk tomater", Some((tomatoes, 800.0)))];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");
    let passata_id = passata.get().to_string();
    let (burk, paket, deleted) = (
        format!("u{burk}"),
        format!("u{paket}"),
        format!("u{deleted}"),
    );

    // A unit of another food, posted for example from an old page.
    for unit in [
        burk.as_str(),
        &deleted,
        "",
        "u",
        "uabc",
        "burk",
        "G",
        "gram",
    ] {
        let response = send(
            app(&db),
            htmx_post(
                &uri,
                &[
                    ("text", "2 burk tomater"),
                    ("food_id", &passata_id),
                    ("amount", "2"),
                    ("unit", unit),
                    ("q", "tomater"),
                ],
            ),
        )
        .await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{unit:?}"
        );
        assert_fragment(&response);
        // The editor comes back with the checked food's units.
        assert_in_order(
            &response,
            &[
                &food_radio(tomatoes, false),
                &food_radio(passata, true),
                r#"<input id="amount-0" name="amount" type="text" inputmode="decimal" autocomplete="off" value="2" hx-get="#,
                r#"<select id="unit-0" name="unit" aria-invalid="true" aria-describedby="unit-error-0" hx-get="#,
                r#"<option value="g" selected>g</option>"#,
                r#"<option value="hg">hg</option>"#,
                r#"<option value="kg">kg</option>"#,
                &format!(r#"<option value="{paket}">paket</option>"#),
                "</select>",
                r#"<small id="unit-error-0">Choose a unit.</small>"#,
                // The figures are for the `g` the select falls back to,
                // which a second Save would send.
                &preview(
                    0,
                    "= <strong>2 g</strong> · 1 kcal · 0.0 g protein",
                    Some(passata),
                ),
            ],
        );
        assert_lacks(&response, ">burk</option>");
        assert_lacks(&response, "Choose a food.");
        assert_lacks(&response, "Amount must be");
        assert_eq!(stored_match(&db, id, 0).await, Some((tomatoes, 800.0)));
    }
}

#[tokio::test]
async fn saving_an_invalid_amount_and_unit_shows_only_the_amount_message() {
    let db = database().await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let whipping = insert_food(&db, "Vispgrädde", [340.0, 2.1, 3.0, 36.0]).await;
    let mut draft = draft("Sås", 2);
    draft.ingredients = vec![ingredient(None, "2 dl grädde", Some((cream, 200.0)))];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");
    let whipping_id = whipping.get().to_string();

    // The amount is checked before the unit.
    let response = send(
        app(&db),
        htmx_post(
            &uri,
            &[
                ("text", "2 dl grädde"),
                ("food_id", &whipping_id),
                ("amount", "abc"),
                ("unit", "uabc"),
                ("q", "grädde"),
            ],
        ),
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            r#"value="abc" aria-invalid="true""#,
            "Amount must be a number greater than 0.",
            r#"<select id="unit-0" name="unit" hx-get="#,
        ],
    );
    assert_lacks(&response, "Choose a unit.");
    assert_eq!(stored_match(&db, id, 0).await, Some((cream, 200.0)));
}

#[tokio::test]
async fn saving_an_unknown_food_with_a_food_unit_asks_for_a_food() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "2 burk krossade tomater", None)];
    let id = create(&db, &draft).await;
    let unknown = (tomatoes.get() + 1).to_string();
    let burk = format!("u{burk}");

    let response = send(
        app(&db),
        htmx_post(
            &format!("/recipes/{id}/ingredients/0"),
            &[
                ("text", "2 burk krossade tomater"),
                ("food_id", &unknown),
                ("amount", "abc"),
                ("unit", &burk),
                ("q", "krossade tomater"),
            ],
        ),
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            &food_radio(tomatoes, false),
            r#"autocomplete="off" value="abc" hx-get="#,
            r#"<option value="g" selected>g</option>"#,
            "Choose a food.",
        ],
    );
    assert_lacks(&response, "Choose a unit.");
    assert_lacks(&response, "Amount must be");
    assert_lacks(&response, "Units for this food");
    assert_eq!(stored_match(&db, id, 0).await, None);
}

#[tokio::test]
async fn saving_or_removing_a_changed_line_returns_409() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", Some((salt, 5.0)))];
    let id = create(&db, &draft).await;
    let salt_id = salt.get().to_string();
    let save = format!("/recipes/{id}/ingredients/0");
    let remove = format!("/recipes/{id}/ingredients/0/remove");

    for (uri, fields) in [
        (
            &save,
            vec![
                ("text", "2 tsk salt"),
                ("food_id", &salt_id),
                ("amount", "6"),
                ("unit", "g"),
            ],
        ),
        // A stale line wins over invalid fields.
        (
            &save,
            vec![("text", "2 tsk salt"), ("amount", "abc"), ("unit", "g")],
        ),
        (
            &save,
            vec![("food_id", &salt_id), ("amount", "6"), ("unit", "g")],
        ),
        (&remove, vec![("text", "2 tsk salt")]),
        (&remove, vec![]),
    ] {
        let response = send(app(&db), htmx_post(uri, &fields)).await;

        assert_changed(&response, id);
        assert_eq!(
            stored_match(&db, id, 0).await,
            Some((salt, 5.0)),
            "{fields:?}"
        );
    }
}

#[tokio::test]
async fn saving_or_removing_past_the_end_returns_409() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", Some((salt, 5.0)))];
    let id = create(&db, &draft).await;
    let salt_id = salt.get().to_string();

    for (uri, fields) in [
        (
            format!("/recipes/{id}/ingredients/1"),
            vec![
                ("text", "1 tsk salt"),
                ("food_id", &salt_id),
                ("amount", "6"),
                ("unit", "g"),
            ],
        ),
        (
            format!("/recipes/{id}/ingredients/1/remove"),
            vec![("text", "1 tsk salt")],
        ),
    ] {
        let response = send(app(&db), htmx_post(&uri, &fields)).await;

        assert_changed(&response, id);
    }
    assert_eq!(stored_match(&db, id, 0).await, Some((salt, 5.0)));
}

#[tokio::test]
async fn saving_or_removing_returns_404_for_unknown_recipe_or_malformed_position() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", None)];
    let id = create(&db, &draft).await;
    let salt_id = salt.get().to_string();
    let fields = [
        ("text", "1 tsk salt"),
        ("food_id", &salt_id),
        ("amount", "5"),
        ("unit", "g"),
    ];

    for uri in [
        "/recipes/999/ingredients/0".to_owned(),
        format!("/recipes/0{id}/ingredients/0"),
        format!("/recipes/{id}/ingredients/abc"),
        format!("/recipes/{id}/ingredients/01"),
        format!("/recipes/{id}/ingredients/-1"),
        "/recipes/999/ingredients/0/remove".to_owned(),
        format!("/recipes/0{id}/ingredients/0/remove"),
        format!("/recipes/{id}/ingredients/abc/remove"),
        format!("/recipes/{id}/ingredients/01/remove"),
    ] {
        let response = send(app(&db), htmx_post(&uri, &fields)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
    assert_eq!(stored_match(&db, id, 0).await, None);
}
