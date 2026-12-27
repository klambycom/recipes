//! The ingredients page, line selection, the editor panel and its food
//! search results.

use axum::http::{StatusCode, header};
use recipe_domain::food::FoodId;
use recipe_domain::recipe::RecipeId;

use crate::foods::units::add_unit;
use crate::ingredients::saving::{BUILT_IN, assert_amount_fields};
use crate::recipes::RECIPE_SCRIPT;
use crate::support::{
    TestResponse, app, assert_contains, assert_fragment, assert_full_page, assert_in_order,
    assert_lacks, create, database, draft, get, header, htmx_request, ingredient, insert_food,
    send,
};

/// The link of line `position` in the matching page's list, which opens it
/// in the panel.
pub(crate) fn line_link(id: i64, position: u32, current: bool) -> String {
    let current = if current {
        r#" aria-current="true""#
    } else {
        ""
    };
    format!(
        r##"<a href="/recipes/{id}/ingredients?line={position}" hx-get="/recipes/{id}/ingredients/{position}/edit" hx-target="#match-panel" hx-push-url="/recipes/{id}/ingredients?line={position}" hx-status:4xx="push:false"{current}>"##
    )
}

const MATCHED_STATUS: &str = r#"<span class="match-status"><svg class="matched-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><circle cx="8" cy="8" r="7" fill="currentColor"/><path d="M4.8 8.2l2.1 2.1 4.3-4.5" fill="none" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg><span class="visually-hidden">Matched</span></span>"#;

const UNMATCHED_STATUS: &str = r#"<span class="match-status"><svg class="unmatched-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><circle cx="8" cy="8" r="6.5" fill="none" stroke="currentColor" stroke-width="1.1" stroke-dasharray="2.2 1.8"/><path d="M6.3 6.4a1.8 1.8 0 1 1 2.5 1.6c-.5.2-.8.6-.8 1.1v.3" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/><circle cx="8" cy="11.4" r=".8" fill="currentColor"/></svg><span class="visually-hidden">Not matched</span></span>"#;

/// The text of a line in the list, with its food and grams or "Not
/// matched" below.
pub(crate) fn line_text(text: &str, food: Option<&str>) -> String {
    let food = food.unwrap_or("Not matched");
    format!(r#"<span class="match-line-text">{text}<small>{food}</small></span>"#)
}

/// Checks the line at `position` in the list: its link, its status icon and
/// its text.
#[track_caller]
pub(crate) fn assert_line(
    response: &TestResponse,
    id: i64,
    position: u32,
    current: bool,
    text: &str,
    food: Option<&str>,
) {
    let status = if food.is_some() {
        MATCHED_STATUS
    } else {
        UNMATCHED_STATUS
    };
    assert_in_order(
        response,
        &[
            &format!(r#"<li id="match-line-{position}""#),
            &line_link(id, position, current),
            status,
            &line_text(text, food),
            "</a>",
            "</li>",
        ],
    );
}

/// The facts row and the progress bar in the page head.
pub(crate) fn head_facts(
    matched: usize,
    lines: usize,
    per_serving: Option<&str>,
    percent: usize,
) -> String {
    let per_serving = per_serving.map_or_else(String::new, |fact| {
        format!("\n    <li>{fact} protein per serving</li>")
    });
    format!(
        r#"<ul class="recipe-facts">
    <li><strong>{matched} of {lines}</strong> matched</li>{per_serving}
  </ul>
  <div class="match-progress" role="presentation"><span style="width: {percent}%"></span></div>"#
    )
}

/// Removes the blank lines that the templates' tags leave, so markup over
/// several lines can be compared.
fn without_blank_lines(body: &str) -> String {
    body.lines()
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[track_caller]
pub(crate) fn assert_head(
    response: &TestResponse,
    id: i64,
    name: &str,
    oob: bool,
    facts: Option<String>,
) {
    let oob = if oob { r#" hx-swap-oob="true""# } else { "" };
    let facts = facts.map_or_else(String::new, |facts| format!("\n  {facts}"));
    let expected = format!(
        r#"<header id="match-head" class="match-head"{oob}>
  <a href="/recipes/{id}" class="match-back">‹ {name}</a>
  <h1>Match ingredients</h1>{facts}
</header>"#
    );
    let body = without_blank_lines(&response.body);
    assert!(body.contains(&expected), "{expected}\nnot in\n{body}");
}

#[tokio::test]
async fn ingredients_page_shows_the_head_and_the_lines_under_sections() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [123.0, 4.5, 6.7, 8.9]).await;
    let mut draft = draft("Gryta", 3);
    draft.ingredients = vec![
        ingredient(None, "200 g testmat", Some((food, 200.0))),
        ingredient(Some("Sås"), "1 tsk salt", None),
        ingredient(Some("Sås"), "1 tsk salt", None),
        ingredient(None, "<b>peppar</b>", None),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(
        &response,
        "<title>Match ingredients – Gryta – Recipe app</title>",
    );
    assert_head(
        &response,
        id,
        "Gryta",
        false,
        Some(head_facts(
            1,
            4,
            Some("<strong>≈ 82 kcal</strong> · <strong>3.0 g</strong>"),
            25,
        )),
    );
    assert_in_order(
        &response,
        &[
            r#"<div class="match-layout">"#,
            r#"<div class="match-col">"#,
            r#"<header id="match-head" class="match-head">"#,
            r#"<section class="recipe-ingredients match-lines">"#,
            "<h2>Ingredients <small>(4)</small></h2>",
            r#"<div class="recipe-group">"#,
            r#"<ul class="match-line-list">"#,
            r#"<li id="match-line-0">"#,
            &line_text("200 g testmat", Some("Testmat · 200 g")),
            r#"<div class="recipe-group">"#,
            "<h3>Sås</h3>",
            r#"<li id="match-line-1">"#,
            r#"<li id="match-line-2">"#,
            r#"<div class="recipe-group recipe-group-after-section">"#,
            r#"<li id="match-line-3">"#,
            "</section>",
            r#"<article id="match-panel" class="match-panel sheet">"#,
            r#"<div class="match-panel-body" data-line="1">"#,
            "</article>",
        ],
    );
    assert_line(
        &response,
        id,
        0,
        false,
        "200 g testmat",
        Some("Testmat · 200 g"),
    );
    // The first unmatched line is selected.
    assert_line(&response, id, 1, true, "1 tsk salt", None);
    assert_line(&response, id, 2, false, "1 tsk salt", None);
    assert_line(
        &response,
        id,
        3,
        false,
        "&#60;b&#62;peppar&#60;/b&#62;",
        None,
    );
    assert_eq!(response.body.matches(r#"aria-current="true""#).count(), 1);
    assert_eq!(response.body.matches("<li id=\"match-line-").count(), 4);
    assert_lacks(&response, "<b>peppar</b>");
    assert_lacks(&response, "hx-swap-oob");
    assert_lacks(&response, "<h2>Sås</h2>");
}

#[tokio::test]
async fn ingredients_page_head_shows_exact_values_or_leaves_them_out() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [123.0, 4.5, 6.7, 8.9]).await;

    // Every line matched: no "≈".
    let mut matched = draft("Gryta", 3);
    matched.ingredients = vec![ingredient(None, "200 g testmat", Some((food, 200.0)))];
    let id = create(&db, &matched).await;
    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;
    assert_head(
        &response,
        id,
        "Gryta",
        false,
        Some(head_facts(
            1,
            1,
            Some("<strong>82 kcal</strong> · <strong>3.0 g</strong>"),
            100,
        )),
    );
    assert_lacks(&response, "≈");

    // Nothing matched: only the count.
    let mut unmatched = draft("Soppa", 2);
    unmatched.ingredients = vec![
        ingredient(None, "salt", None),
        ingredient(None, "peppar", None),
        ingredient(None, "vatten", None),
    ];
    let id = create(&db, &unmatched).await;
    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_head(
        &response,
        id,
        "Soppa",
        false,
        Some(head_facts(0, 3, None, 0)),
    );
    assert_lacks(&response, "per serving");
}

#[tokio::test]
async fn ingredients_page_without_ingredients_links_to_the_edit_form() {
    let db = database().await;
    let id = create(&db, &draft("Tom", 1)).await;

    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    // The head has only the back link and the title.
    assert_head(&response, id, "Tom", false, None);
    assert_contains(&response, "This recipe has no ingredients yet.");
    assert_contains(
        &response,
        &format!(r#"<a href="/recipes/{id}/edit">Edit</a>"#),
    );
    assert_lacks(&response, "recipe-facts");
    assert_lacks(&response, "match-progress");
    assert_lacks(&response, "match-layout");
    assert_lacks(&response, "match-panel");
    assert_lacks(&response, "match-line");
}

#[tokio::test]
async fn ingredients_page_of_an_archived_recipe_is_shown() {
    let db = database().await;
    let mut draft = draft("Gammal", 2);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_line(&response, id, 0, true, "salt", None);
}

#[tokio::test]
async fn ingredients_page_loads_the_script_with_the_sheet_controls() {
    let db = database().await;
    let mut recipe = draft("Gryta", 2);
    recipe.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &recipe).await;

    let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<head>",
            r#"<script src="/static/htmx.min.js" defer></script>"#,
            RECIPE_SCRIPT,
            "</head>",
            r#"<article id="match-panel" class="match-panel sheet">"#,
            r#"<div class="match-panel-top">"#,
            r#"<div class="sheet-handle" aria-hidden="true"></div>"#,
            r#"<button type="button" class="sheet-close" aria-label="Close">×</button>"#,
            r#"<p class="match-panel-eyebrow">Line 1 of 1</p>"#,
            "</article>",
            r#"<div class="sheet-backdrop"></div>"#,
        ],
    );
    assert_lacks(&response, "wake-lock");

    // The script exits on a page without the layout.
    let empty = create(&db, &draft("Tom", 1)).await;
    let response = get(app(&db), &format!("/recipes/{empty}/ingredients")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, RECIPE_SCRIPT);
    assert_lacks(&response, "sheet-backdrop");
}

/// The panel's root for line `position`, with `data-saved` after a save or
/// a remove.
pub(crate) fn panel_root(position: u32, saved: bool) -> String {
    let saved = if saved { " data-saved" } else { "" };
    format!(r#"<div class="match-panel-body" data-line="{position}"{saved}>"#)
}

#[tokio::test]
async fn ingredients_page_selects_the_first_unmatched_line_or_the_first_line() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut some = draft("Gryta", 2);
    some.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
        ingredient(None, "2 tsk salt", Some((salt, 10.0))),
        ingredient(None, "peppar", None),
        ingredient(None, "vatten", None),
    ];
    let mut all = draft("Soppa", 2);
    all.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
        ingredient(None, "2 tsk salt", Some((salt, 10.0))),
    ];

    for (draft, selected) in [(some, 2), (all, 0)] {
        let id = create(&db, &draft).await;
        let response = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

        assert_eq!(response.status, StatusCode::OK);
        assert_in_order(
            &response,
            &[
                &line_link(id, selected, true),
                r#"<article id="match-panel" class="match-panel sheet">"#,
                &panel_root(selected, false),
            ],
        );
        assert_eq!(response.body.matches(r#"aria-current="true""#).count(), 1);
    }
}

#[tokio::test]
async fn ingredients_page_with_a_line_query_selects_it_and_opens_the_panel() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "salt", None),
        ingredient(None, "peppar", None),
        ingredient(None, "vatten", None),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}/ingredients?line=2")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_line(&response, id, 0, false, "salt", None);
    assert_line(&response, id, 2, true, "vatten", None);
    assert_in_order(
        &response,
        &[
            r#"<article id="match-panel" class="match-panel sheet open">"#,
            &panel_root(2, false),
            "<h2>vatten</h2>",
        ],
    );
    assert_eq!(response.body.matches(r#"aria-current="true""#).count(), 1);
}

#[tokio::test]
async fn ingredients_page_with_a_bad_line_query_selects_the_default_line() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
        ingredient(None, "peppar", None),
    ];
    let id = create(&db, &draft).await;

    for query in [
        "?line=2",
        "?line=abc",
        "?line=01",
        "?line=-1",
        "?line=",
        "?line=0&line=1",
    ] {
        let uri = format!("/recipes/{id}/ingredients{query}");
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_line(&response, id, 1, true, "peppar", None);
        assert_in_order(
            &response,
            &[
                r#"<article id="match-panel" class="match-panel sheet">"#,
                &panel_root(1, false),
            ],
        );
    }
}

#[tokio::test]
async fn ingredients_routes_return_404_for_unknown_recipe_or_malformed_position() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;
    assert_eq!(
        get(app(&db), &format!("/recipes/{id}/ingredients/0/edit"))
            .await
            .status,
        StatusCode::OK
    );

    for uri in [
        "/recipes/999/ingredients".to_owned(),
        "/recipes/999/ingredients?line=0".to_owned(),
        "/recipes/abc/ingredients".to_owned(),
        format!("/recipes/0{id}/ingredients"),
        "/recipes/999/ingredients/0/edit".to_owned(),
        format!("/recipes/0{id}/ingredients/0/edit"),
        format!("/recipes/{id}/ingredients/abc/edit"),
        format!("/recipes/{id}/ingredients/01/edit"),
        format!("/recipes/{id}/ingredients/-1/edit"),
        format!("/recipes/{id}/ingredients/+0/edit"),
        format!("/recipes/{id}/ingredients/4294967296/edit"),
        "/recipes/999/ingredients/0/foods?q=salt".to_owned(),
        format!("/recipes/0{id}/ingredients/0/foods?q=salt"),
        format!("/recipes/{id}/ingredients/abc/foods?q=salt"),
        format!("/recipes/{id}/ingredients/01/foods?q=salt"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
}

#[tokio::test]
async fn ingredient_row_route_is_gone() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0");

    for request in [
        get(app(&db), &uri).await,
        send(app(&db), htmx_request(&uri, None)).await,
    ] {
        // Only Save posts to this path.
        assert_eq!(request.status, StatusCode::METHOD_NOT_ALLOWED);
        assert_lacks(&request, "salt");
        assert_lacks(&request, "<li");
    }
}

/// The radio button of a food in the panel's results, after its `hx-get`.
pub(crate) fn food_radio(food: FoodId, checked: bool) -> String {
    let checked = if checked { " checked" } else { "" };
    format!(r#"name="food_id" value="{}"{checked}>"#, food.get())
}

/// The URI of a line's results fragment for the query `q`.
pub(crate) fn foods_uri(id: i64, position: u32, q: &str) -> String {
    let query = serde_urlencoded::to_string([("q", q)]).unwrap();
    format!("/recipes/{id}/ingredients/{position}/foods?{query}")
}

/// The Next › button of the panel for a line before the last.
pub(crate) fn next_button(id: i64, next: u32) -> String {
    format!(
        r##"<button type="button" class="secondary outline" hx-get="/recipes/{id}/ingredients/{next}/edit" hx-target="#match-panel" hx-push-url="/recipes/{id}/ingredients?line={next}" hx-status:4xx="push:false">Next ›</button>"##
    )
}

pub(crate) const NEXT_DISABLED: &str =
    r#"<button type="button" class="secondary outline" disabled>Next ›</button>"#;

#[tokio::test]
async fn ingredient_links_and_next_open_the_panel() {
    let db = database().await;
    let food = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", None),
        ingredient(None, "2 tsk salt", Some((food, 10.0))),
    ];
    let id = create(&db, &draft).await;
    let page = get(app(&db), &format!("/recipes/{id}/ingredients")).await;

    for (position, text) in [(0, "1 tsk salt"), (1, "2 tsk salt")] {
        // The line's link gets the panel from `/edit`.
        let link = line_link(id, position, position == 0);
        assert_contains(&page, &link);
        let editor_uri = format!("/recipes/{id}/ingredients/{position}/edit");
        assert!(link.contains(&format!(r#"hx-get="{editor_uri}""#)));

        let response = send(app(&db), htmx_request(&editor_uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{editor_uri}");
        assert!(
            response.body.starts_with(&panel_root(position, false)),
            "{}",
            response.body
        );
        assert_contains(
            &response,
            &format!(r#"<input type="hidden" name="text" value="{text}">"#),
        );
    }

    // Next › on the first line opens the second, which is the last.
    let first = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/0/edit"), None),
    )
    .await;
    assert_contains(&first, &next_button(id, 1));
    assert_lacks(&first, " disabled");
    let last = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/1/edit"), None),
    )
    .await;
    assert_contains(&last, NEXT_DISABLED);
    assert_eq!(last.body.matches("Next ›").count(), 1);
}

#[tokio::test]
async fn ingredient_editor_prefills_the_guess_and_its_results() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let organic = insert_food(&db, "Nötfärs ekologisk", [210.0, 19.5, 0.0, 14.0]).await;
    insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "salt", None),
        ingredient(None, "500 g nötfärs", None),
    ];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/1/edit");

    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_fragment(&response);
    assert!(
        response.body.starts_with(&panel_root(1, false)),
        "{}",
        response.body
    );
    assert_in_order(
        &response,
        &[
            r#"<div class="match-panel-top">"#,
            r#"<p class="match-panel-eyebrow">Line 2 of 2</p>"#,
            "<h2>500 g nötfärs</h2>",
            r#"<label for="food-search-1" class="visually-hidden">Search foods</label>"#,
            &format!(
                r##"<input id="food-search-1" type="search" name="q" value="nötfärs" autocomplete="off" hx-get="/recipes/{id}/ingredients/1/foods" hx-trigger="input changed delay:300ms, search" hx-target="#food-results-1" hx-swap="innerHTML swapEmpty:true">"##
            ),
            "</div>",
            r#"<div id="food-results-1" class="match-results">"#,
            r#"<legend class="visually-hidden">Food</legend>"#,
            r#"<div class="match-results-head" aria-hidden="true"><span></span><span>2 foods · per 100 g</span><span class="num">kcal</span><span class="num">protein</span></div>"#,
            &food_radio(beef, false),
            r#"<span class="name">Nötfärs</span><span class="num">200</span><span class="num">20.0 g</span></label>"#,
            &food_radio(organic, false),
            r#"<span class="name">Nötfärs ekologisk</span><span class="num">210</span><span class="num">19.5 g</span></label>"#,
            "</div>",
            r#"<div class="match-panel-foot">"#,
            &format!(
                r##"<form id="match-form-1" hx-post="/recipes/{id}/ingredients/1" hx-target="#match-panel" hx-swap="innerHTML" hx-include="#food-search-1">"##
            ),
            r#"<input type="hidden" name="text" value="500 g nötfärs">"#,
            r#"<div id="food-amount-1">"#,
            r#"<input id="amount-1" name="amount" type="text" inputmode="decimal" autocomplete="off" value="500" hx-get="#,
            r#"<select id="unit-1" name="unit" hx-get="#,
            r#"<option value="g" selected>g</option>"#,
            r#"<option value="hg">hg</option>"#,
            r#"<option value="kg">kg</option>"#,
            "</select>",
            r#"<div class="form-actions">"#,
            r#"<button type="submit">Save</button>"#,
            NEXT_DISABLED,
            "</form>",
        ],
    );
    assert_eq!(response.body.matches("<form").count(), 1);
    assert_eq!(
        response.body.matches(r#"form="match-form-1""#).count(),
        2,
        "{}",
        response.body
    );
    assert_lacks(&response, "Grädde");
    assert_lacks(&response, " checked");
    assert_lacks(&response, "Remove match");
    assert_lacks(&response, "Units for this food");
    assert_lacks(&response, "data-saved");
    assert_lacks(&response, "<li");
}

#[tokio::test]
async fn ingredient_editor_puts_the_current_food_first_and_checked() {
    let db = database().await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let whipping = insert_food(&db, "Vispgrädde", [340.0, 2.1, 3.0, 36.0]).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![
        // The guess "vispgrädde" doesn't find the stored "Grädde".
        ingredient(None, "2 dl vispgrädde", Some((cream, 12.04))),
        // The guess "grädde" finds the stored "Grädde" too.
        ingredient(None, "1 dl grädde", Some((cream, 100.0))),
    ];
    let id = create(&db, &draft).await;
    // The line's unit isn't guessed: the stored grams are shown in `g`.
    let dl = add_unit(&db, cream, "dl", 100.0).await;

    for (position, grams) in [(0, "12.04"), (1, "100")] {
        let uri = format!("/recipes/{id}/ingredients/{position}/edit");
        let response = send(app(&db), htmx_request(&uri, None)).await;
        let next = if position == 0 {
            next_button(id, 1)
        } else {
            NEXT_DISABLED.to_owned()
        };

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_in_order(
            &response,
            &[
                &food_radio(cream, true),
                r#"<span class="name">Grädde</span><span class="num">300</span><span class="num">2.0 g</span></label>"#,
                &food_radio(whipping, false),
                &format!(
                    r#"name="amount" type="text" inputmode="decimal" autocomplete="off" value="{grams}" hx-get="#
                ),
                r#"<option value="g" selected>g</option>"#,
                r#"<option value="hg">hg</option>"#,
                r#"<option value="kg">kg</option>"#,
                &format!(r#"<option value="u{dl}">dl</option>"#),
                "</select>",
                &format!(
                    r#"<a href="/foods/{}">Units for this food</a>"#,
                    cream.get()
                ),
                r#"<button type="submit">Save</button>"#,
                &next,
                &format!(
                    r##"<button type="button" class="match-remove" hx-post="/recipes/{id}/ingredients/{position}/remove" hx-target="#match-panel" hx-swap="innerHTML" hx-include="#food-search-{position}">Remove match</button>"##
                ),
                "</div>",
            ],
        );
        assert_eq!(
            response
                .body
                .matches(&format!(r#"value="{}""#, cream.get()))
                .count(),
            1,
            "{}",
            response.body
        );
        assert_eq!(response.body.matches(" checked").count(), 1);
    }
}

#[tokio::test]
async fn ingredient_editor_with_an_empty_guess_has_no_results() {
    let db = database().await;
    insert_food(&db, "Stjärnanis", [300.0, 18.0, 35.0, 16.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "2 st", None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0/edit");

    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        r#"<input id="food-search-0" type="search" name="q" value="" "#,
    );
    assert_lacks(&response, r#"type="radio""#);
    assert_lacks(&response, "<fieldset");
    assert_lacks(&response, "No foods found.");
}

#[tokio::test]
async fn ingredient_editor_with_a_short_guess_shows_no_results() {
    let db = database().await;
    insert_food(&db, "Öl, ljus", [40.0, 0.3, 3.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "2 dl öl", None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0/edit");

    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        r#"<input id="food-search-0" type="search" name="q" value="öl" "#,
    );
    assert_lacks(&response, r#"type="radio""#);
    assert_lacks(&response, "No foods found.");
}

#[tokio::test]
async fn ingredient_editor_escapes_the_line_in_the_heading_and_the_hidden_field() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, r#""<b>peppar</b>" & salt"#, None)];
    let id = create(&db, &draft).await;
    let uri = format!("/recipes/{id}/ingredients/0/edit");

    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        "<h2>&#34;&#60;b&#62;peppar&#60;/b&#62;&#34; &#38; salt</h2>",
    );
    assert_contains(
        &response,
        r#"<input type="hidden" name="text" value="&#34;&#60;b&#62;peppar&#60;/b&#62;&#34; &#38; salt">"#,
    );
    assert_lacks(&response, "<b>");
}

#[tokio::test]
async fn food_results_fragment_shows_the_foods_for_a_query() {
    let db = database().await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let whipping = insert_food(&db, "Vispgrädde", [340.0, 2.1, 3.0, 36.0]).await;
    insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "2 dl grädde", None)];
    let id = create(&db, &draft).await;
    let uri = foods_uri(id, 0, "grädde");

    let response = send(app(&db), htmx_request(&uri, None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_fragment(&response);
    assert_in_order(
        &response,
        &[
            r##"<fieldset hx-target:inherited="#food-amount-0">"##,
            r#"<legend class="visually-hidden">Food</legend>"#,
            r#"<div class="match-results-head" aria-hidden="true"><span></span><span>2 foods · per 100 g</span><span class="num">kcal</span><span class="num">protein</span></div>"#,
            &food_radio(cream, false),
            r#"<span class="name">Grädde</span><span class="num">300</span><span class="num">2.0 g</span></label>"#,
            &food_radio(whipping, false),
            r#"<span class="name">Vispgrädde</span><span class="num">340</span><span class="num">2.1 g</span></label>"#,
            "</fieldset>",
        ],
    );
    assert_lacks(&response, "Nötfärs");
    assert_lacks(&response, "<li");
    assert_lacks(&response, "<form");
    assert_lacks(&response, r#"name="q""#);
}

#[tokio::test]
async fn food_results_fragment_keeps_the_stored_food_first() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let whipping = insert_food(&db, "Vispgrädde", [340.0, 2.1, 3.0, 36.0]).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "2 dl grädde", Some((cream, 200.0)))];
    let id = create(&db, &draft).await;

    // A search that doesn't find the stored food.
    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "nötfärs"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[&food_radio(cream, true), &food_radio(beef, false)],
    );
    assert_lacks(&response, "Vispgrädde");

    // A search that finds it lists it once.
    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "grädde"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[&food_radio(cream, true), &food_radio(whipping, false)],
    );
    assert_eq!(
        response
            .body
            .matches(r#"<span class="name">Grädde</span>"#)
            .count(),
        1
    );

    // An empty search keeps only the stored food.
    let response = send(app(&db), htmx_request(&foods_uri(id, 0, ""), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, &food_radio(cream, true));
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 1);
    assert_contains(&response, "<span>1 food · per 100 g</span>");
}

#[tokio::test]
async fn food_results_list_at_most_20_foods_besides_the_stored_food() {
    let db = database().await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    for n in 0..25 {
        insert_food(&db, &format!("Mjölk {n:02}"), [60.0, 3.4, 4.8, 3.0]).await;
    }
    // The search ranks it first.
    let milk = insert_food(&db, "Mjölk", [62.0, 3.5, 4.8, 3.0]).await;
    let mut draft = draft("Gröt", 2);
    draft.ingredients = vec![
        ingredient(None, "3 dl mjölk", None),
        ingredient(None, "1 dl mjölk", Some((cream, 100.0))),
        ingredient(None, "2 dl mjölk", Some((milk, 200.0))),
    ];
    let id = create(&db, &draft).await;

    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "mjölk"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 20);
    assert_contains(&response, "<span>20 foods · per 100 g</span>");

    // The stored food comes on top of the 20.
    let response = send(app(&db), htmx_request(&foods_uri(id, 1, "mjölk"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 21);
    assert_eq!(
        response
            .body
            .matches(r#"form="match-form-1" hx-get="#)
            .count(),
        21
    );
    assert_contains(&response, "<span>21 foods · per 100 g</span>");
    assert_in_order(
        &response,
        &[
            r#"<div class="match-results-head" aria-hidden="true">"#,
            &food_radio(cream, true),
            r#"<span class="name">Grädde</span><span class="num">300</span><span class="num">2.0 g</span></label>"#,
            r#"<span class="name">Mjölk "#,
        ],
    );

    // A stored food the search finds is one of the 20, listed once.
    let response = send(app(&db), htmx_request(&foods_uri(id, 2, "mjölk"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 20);
    assert_eq!(response.body.matches(&food_radio(milk, true)).count(), 1);
    assert_eq!(
        response
            .body
            .matches(&format!(r#"value="{}""#, milk.get()))
            .count(),
        1
    );
    assert_contains(&response, "<span>20 foods · per 100 g</span>");
    assert_in_order(
        &response,
        &[
            &food_radio(milk, true),
            r#"<span class="name">Mjölk</span><span class="num">62</span><span class="num">3.5 g</span></label>"#,
            r#"<span class="name">Mjölk 00</span>"#,
        ],
    );

    // The editor uses the same limit.
    let uri = format!("/recipes/{id}/ingredients/0/edit");
    let response = send(app(&db), htmx_request(&uri, None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body.matches(r#"type="radio""#).count(), 20);
}

#[tokio::test]
async fn food_results_fragment_without_matches_says_so_only_after_a_search() {
    let db = database().await;
    insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;

    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "xyzzy"), None)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        r#"<p class="food-results-empty">No foods found.</p>"#,
    );
    assert_lacks(&response, "<fieldset");

    // No search runs when every word is shorter than 3 characters.
    for uri in [
        foods_uri(id, 0, " "),
        format!("/recipes/{id}/ingredients/0/foods"),
        foods_uri(id, 0, "öl"),
        foods_uri(id, 0, "öl te"),
    ] {
        let response = send(app(&db), htmx_request(&uri, None)).await;
        assert_eq!(response.status, StatusCode::OK, "{uri}");
        // Only the amount fields, swapped out of band, follow the empty
        // results.
        let (results, _) = response
            .body
            .split_once(r#"<div id="food-amount-0" hx-swap-oob="true">"#)
            .unwrap();
        assert_eq!(results.trim(), "", "{uri}");
    }
}

/// Checks that the search response has the results first, and then the
/// amount fields of line `position`, swapped out of band. The results must
/// list foods, since the check looks for their `</fieldset>`.
#[track_caller]
fn assert_amount_out_of_band(response: &TestResponse, position: u32) {
    assert_in_order(
        response,
        &[
            "</fieldset>",
            &format!(r#"<div id="food-amount-{position}" hx-swap-oob="true">"#),
            r#"<div class="ingredient-amount">"#,
        ],
    );
    assert_eq!(response.body.matches("hx-swap-oob").count(), 1);
}

#[tokio::test]
async fn food_results_fragment_on_a_matched_line_resets_the_amount_to_the_stored_food() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    let passata = insert_food(&db, "Passerade tomater", [30.0, 1.4, 5.0, 0.2]).await;
    let burk = add_unit(&db, tomatoes, "burk", 400.0).await;
    add_unit(&db, passata, "paket", 500.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![ingredient(
        None,
        "2 burk krossade tomater",
        Some((tomatoes, 800.0)),
    )];
    let id = create(&db, &draft).await;
    let burk = format!("u{burk}");
    let units = [
        BUILT_IN[0],
        BUILT_IN[1],
        BUILT_IN[2],
        (burk.as_str(), "burk"),
    ];

    // A search that finds another food, after the user may have checked it.
    let response = send(app(&db), htmx_request(&foods_uri(id, 0, "passerade"), None)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_in_order(
        &response,
        &[&food_radio(tomatoes, true), &food_radio(passata, false)],
    );
    assert_amount_out_of_band(&response, 0);
    // The stored food's units, prefilled from the line like the amount
    // route.
    assert_amount_fields(&response, 0, "2", &units, &burk, Some(tomatoes));
    assert_lacks(&response, "paket");
}

#[tokio::test]
async fn food_results_fragment_on_an_unmatched_line_resets_the_amount_to_no_food() {
    let db = database().await;
    let tomatoes = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    add_unit(&db, tomatoes, "burk", 400.0).await;
    let mut draft = draft("Sås", 4);
    draft.ingredients = vec![
        ingredient(None, "2 burk krossade tomater", None),
        ingredient(None, "500 g krossade tomater", None),
    ];
    let id = create(&db, &draft).await;

    for (position, amount) in [(0, ""), (1, "500")] {
        let uri = foods_uri(id, position, "tomater");
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_contains(&response, &food_radio(tomatoes, false));
        assert_amount_out_of_band(&response, position);
        assert_amount_fields(&response, position, amount, &BUILT_IN, "g", None);
        assert_lacks(&response, "burk</option>");
    }
}

#[tokio::test]
async fn editor_and_results_fragments_without_htmx_return_the_fragment() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "1 tsk salt", None)];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}/ingredients/0/edit")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert!(
        response.body.starts_with(&panel_root(0, false)),
        "{}",
        response.body
    );
    assert_contains(&response, &food_radio(salt, false));

    let response = get(app(&db), &foods_uri(id, 0, "salt")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_contains(&response, &food_radio(salt, false));
}

#[tokio::test]
async fn editor_and_results_past_the_end_return_404() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;

    for uri in [
        format!("/recipes/{id}/ingredients/1/edit"),
        foods_uri(id, 1, "salt"),
    ] {
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
}

#[tokio::test]
async fn food_radios_get_the_amount_fields_for_their_food() {
    let db = database().await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let flakes = insert_food(&db, "Flingsalt", [0.0, 0.0, 0.0, 0.0]).await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![
        ingredient(None, "1 tsk peppar", None),
        ingredient(None, "1 tsk salt", Some((salt, 5.0))),
    ];
    let id = create(&db, &draft).await;
    let radio = |food: FoodId, checked: &str| {
        let food = food.get();
        format!(
            r#"<input type="radio" form="match-form-1" hx-get="/recipes/{id}/ingredients/1/amount?food_id={food}" name="food_id" value="{food}"{checked}>"#
        )
    };

    for uri in [
        format!("/recipes/{id}/ingredients/1/edit"),
        foods_uri(id, 1, "salt"),
    ] {
        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_in_order(
            &response,
            &[
                r##"<fieldset hx-target:inherited="#food-amount-1">"##,
                &radio(salt, " checked"),
                &radio(flakes, ""),
                "</fieldset>",
            ],
        );
    }

    // The panel has the element the radios target, and the form they
    // belong to.
    let editor = send(
        app(&db),
        htmx_request(&format!("/recipes/{id}/ingredients/1/edit"), None),
    )
    .await;
    assert_in_order(
        &editor,
        &[
            "</fieldset>",
            r#"<form id="match-form-1" "#,
            r#"<div id="food-amount-1">"#,
            r#"<div class="ingredient-amount">"#,
            r#"<button type="submit">Save</button>"#,
        ],
    );
}
