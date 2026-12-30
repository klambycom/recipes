//! Recipe pages: the list, the archived list, the show page with its script,
//! archive and restore, matched foods and servings.

use axum::http::{StatusCode, header};
use recipe_db::SqlitePool;
use recipe_domain::food::FoodId;
use recipe_domain::recipe::{Description, RecipeId, SourceUrl, Times};

use crate::images::{HASH, JPEG, THUMBNAIL_V, image_menu_item, set_image, thumbnail_src};
use crate::support::{
    TestResponse, app, assert_contains, assert_full_page, assert_in_order, assert_lacks, create,
    database, draft, get, header, ingredient, insert_food, post_form, step,
};

#[tokio::test]
async fn recipe_list_without_recipes_shows_empty_state() {
    let db = database().await;

    let response = get(app(&db), "/recipes").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "There are no recipes yet.");
    assert_contains(
        &response,
        r#"<a href="/recipes/new" role="button">New recipe</a>"#,
    );
}

#[tokio::test]
async fn recipe_list_links_recipes_in_list_order() {
    let db = database().await;
    let soup = create(&db, &draft("Ärtsoppa", 4)).await;
    let mut chili_draft = draft("chili", 6);
    chili_draft.times = Times::new(None, None, Some(75)).unwrap();
    let chili = create(&db, &chili_draft).await;
    let salad = create(&db, &draft("Bönsallad", 1)).await;
    let archived = create(&db, &draft("Arkiverad", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(archived))
        .await
        .unwrap();

    let response = get(app(&db), "/recipes").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_lacks(&response, "There are no recipes yet.");
    assert_lacks(&response, "Arkiverad");
    assert_contains(
        &response,
        r#"<a href="/recipes/new" role="button">New recipe</a>"#,
    );
    assert_in_order(
        &response,
        &[
            &format!(r#"<a href="/recipes/{salad}">"#),
            "<h2>Bönsallad</h2>",
            &format!(r#"<a href="/recipes/{chili}">"#),
            "<h2>chili</h2>",
            &format!(r#"<a href="/recipes/{soup}">"#),
            "<h2>Ärtsoppa</h2>",
        ],
    );
    assert_plain_rows(&response, salad, chili, soup);
}

/// Checks the rows of the recipes created by the list order tests: each
/// has the fallback tile with its first letter, its servings, and no
/// description, nutrition or time.
#[track_caller]
fn assert_plain_rows(response: &TestResponse, salad: i64, chili: i64, soup: i64) {
    for (id, initial, servings) in [
        (salad, "B", "<li><strong>1</strong> serving</li>"),
        (chili, "C", "<li><strong>6</strong> servings</li>"),
        (soup, "Ä", "<li><strong>4</strong> servings</li>"),
    ] {
        let row = list_row(response, id);
        assert!(row.contains(&fallback_tile(initial)), "{row}");
        assert!(row.contains(servings), "{row}");
        for absent in ["<img", "<p>", "kcal", "protein", "1 h 15 min"] {
            assert!(!row.contains(absent), "unexpected {absent:?} in:\n{row}");
        }
    }
}

/// The row of the recipe in a recipe list, from its link to the link's end.
#[track_caller]
fn list_row(response: &TestResponse, id: i64) -> &str {
    let start = format!(r#"<a href="/recipes/{id}">"#);
    let Some(at) = response.body.find(&start) else {
        panic!("missing row of recipe {id} in:\n{}", response.body);
    };
    let row = &response.body[at..];
    &row[..row.find("</a>").map_or(row.len(), |end| end + "</a>".len())]
}

/// The tile shown in a list row instead of a thumbnail.
fn fallback_tile(initial: &str) -> String {
    format!(r#"<span class="recipe-thumb recipe-thumb-empty" aria-hidden="true">{initial}</span>"#)
}

/// The thumbnail in a list row.
fn list_thumbnail(id: i64) -> String {
    format!(
        r#"<img class="recipe-thumb" src="{}" alt="" width="360" height="270" loading="lazy">"#,
        thumbnail_src(id, THUMBNAIL_V)
    )
}

/// A fact in a list row with a value per serving.
fn per_serving_fact(value: &str, label: &str) -> String {
    format!(
        r#"<strong>{value}</strong> {label}<span class="visually-hidden"> per serving</span></li>"#
    )
}

const UNMATCHED_TITLE: &str = r#"<li title="1 of 2 ingredients aren't matched to a food">"#;

/// Creates, in `db`, a recipe with an image, a description over several
/// lines and both ingredients matched; a recipe with one of two ingredients
/// matched; and one with no ingredient matched. Returns their ids.
async fn create_listed_recipes(db: &SqlitePool) -> (i64, i64, i64) {
    // Per 100 g: 200 kcal and 12.5 g protein.
    let food = insert_food(db, "Nötfärs", [200.0, 12.5, 0.0, 10.0]).await;

    let mut full = draft("Köttbullar", 4);
    full.description =
        Description::new("Klassiska köttbullar.\n\n  Med <b>gräddsås</b>\r\noch lingon.");
    full.ingredients = vec![
        ingredient(None, "500 g nötfärs", Some((food, 500.0))),
        ingredient(None, "300 g nötfärs", Some((food, 300.0))),
    ];
    let full = create(db, &full).await;
    set_image(db, full, JPEG, (1200, 900), HASH).await;

    let mut partial = draft("Lasagne", 2);
    partial.ingredients = vec![
        ingredient(None, "300 g nötfärs", Some((food, 300.0))),
        ingredient(None, "1 burk krossade tomater", None),
    ];
    let partial = create(db, &partial).await;

    let mut unmatched = draft("Pannkakor", 1);
    unmatched.ingredients = vec![ingredient(None, "3 dl mjölk", None)];
    let unmatched = create(db, &unmatched).await;

    (full, partial, unmatched)
}

/// Checks the rows of the recipes from [`create_listed_recipes`].
#[track_caller]
fn assert_listed_rows(response: &TestResponse, (full, partial, unmatched): (i64, i64, i64)) {
    // 800 g at 200 kcal and 12.5 g protein per 100 g, over 4 servings.
    let row = list_row(response, full);
    for needle in [
        list_thumbnail(full),
        "<h2>Köttbullar</h2>".to_owned(),
        "<p>Klassiska köttbullar. Med &#60;b&#62;gräddsås&#60;/b&#62; och lingon.</p>".to_owned(),
        "<li><strong>4</strong> servings</li>".to_owned(),
        format!("<li>{}", per_serving_fact("400", "kcal")),
        format!("<li>{}", per_serving_fact("25.0 g", "protein")),
    ] {
        assert!(row.contains(&needle), "missing {needle:?} in:\n{row}");
    }
    for absent in ["recipe-thumb-empty", "≈", "title="] {
        assert!(!row.contains(absent), "unexpected {absent:?} in:\n{row}");
    }

    // 300 g over 2 servings, with one of two ingredients unmatched.
    let row = list_row(response, partial);
    for needle in [
        fallback_tile("L"),
        "<li><strong>2</strong> servings</li>".to_owned(),
        format!("{UNMATCHED_TITLE}{}", per_serving_fact("≈ 300", "kcal")),
        format!(
            "{UNMATCHED_TITLE}{}",
            per_serving_fact("≈ 18.8 g", "protein")
        ),
    ] {
        assert!(row.contains(&needle), "missing {needle:?} in:\n{row}");
    }
    assert!(!row.contains("<img"), "{row}");

    let row = list_row(response, unmatched);
    assert!(row.contains("<li><strong>1</strong> serving</li>"), "{row}");
    for absent in ["kcal", "protein", "≈"] {
        assert!(!row.contains(absent), "unexpected {absent:?} in:\n{row}");
    }
}

#[tokio::test]
async fn recipe_list_rows_show_thumbnail_description_and_nutrition() {
    let db = database().await;
    let ids = create_listed_recipes(&db).await;

    let response = get(app(&db), "/recipes").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_listed_rows(&response, ids);
}

#[tokio::test]
async fn recipe_list_has_the_heading_and_buttons_in_one_row() {
    let db = database().await;

    let response = get(app(&db), "/recipes").await;

    assert_in_order(
        &response,
        &[
            r#"<div class="list-head">"#,
            "<h1>Recipes</h1>",
            r#"<div class="actions">"#,
            r#"<a href="/recipes/new" role="button">New recipe</a>"#,
            r#"<a href="/recipes/import" role="button" class="secondary">Import from URL</a>"#,
        ],
    );
}

#[tokio::test]
async fn recipe_list_links_to_archived_recipes() {
    let db = database().await;
    let without_recipes = get(app(&db), "/recipes").await;
    create(&db, &draft("Chili", 4)).await;

    let with_recipes = get(app(&db), "/recipes").await;

    for response in [without_recipes, with_recipes] {
        assert_eq!(response.status, StatusCode::OK);
        assert_contains(
            &response,
            r#"<a href="/recipes/archived">Archived recipes</a>"#,
        );
    }
}

#[tokio::test]
async fn archived_list_without_archived_recipes_shows_empty_state() {
    let db = database().await;
    create(&db, &draft("Aktiv", 4)).await;

    let response = get(app(&db), "/recipes/archived").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Archived recipes – Recipe app</title>");
    assert_contains(&response, "<h1>Archived recipes</h1>");
    assert_contains(&response, r#"<p><a href="/recipes">Recipes</a></p>"#);
    assert_contains(&response, "No archived recipes.");
    assert_lacks(&response, "Aktiv");
}

#[tokio::test]
async fn archived_list_links_archived_recipes_in_name_order() {
    let db = database().await;
    let soup = create(&db, &draft("Ärtsoppa", 4)).await;
    let mut chili_draft = draft("chili", 6);
    chili_draft.times = Times::new(None, None, Some(75)).unwrap();
    let chili = create(&db, &chili_draft).await;
    let salad = create(&db, &draft("Bönsallad", 1)).await;
    create(&db, &draft("Aktiv", 2)).await;
    for id in [soup, chili, salad] {
        recipe_db::archive_recipe(&db, RecipeId::new(id))
            .await
            .unwrap();
    }

    let response = get(app(&db), "/recipes/archived").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_lacks(&response, "No archived recipes.");
    assert_lacks(&response, "Aktiv");
    assert_in_order(
        &response,
        &[
            &format!(r#"<a href="/recipes/{salad}">"#),
            "<h2>Bönsallad</h2>",
            &format!(r#"<a href="/recipes/{chili}">"#),
            "<h2>chili</h2>",
            &format!(r#"<a href="/recipes/{soup}">"#),
            "<h2>Ärtsoppa</h2>",
        ],
    );
    assert_plain_rows(&response, salad, chili, soup);
}

#[tokio::test]
async fn archived_list_rows_show_thumbnail_description_and_nutrition() {
    let db = database().await;
    let ids = create_listed_recipes(&db).await;
    let (full, partial, unmatched) = ids;
    for id in [full, partial, unmatched] {
        recipe_db::archive_recipe(&db, RecipeId::new(id))
            .await
            .unwrap();
    }

    let response = get(app(&db), "/recipes/archived").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_listed_rows(&response, ids);
}

#[tokio::test]
async fn recipe_page_shows_fields_sections_and_steps() {
    let db = database().await;
    let mut draft = draft("Köttbullar", 4);
    draft.description = Description::new("Klassiskt.\n<b>Gott</b>");
    draft.source_url = Some(SourceUrl::new("https://example.com/kottbullar").unwrap());
    draft.times = Times::new(Some(20), None, Some(60)).unwrap();
    draft.ingredients = vec![
        ingredient(None, "1 tsk salt", None),
        ingredient(Some("Sås"), "2 dl grädde", None),
        ingredient(Some("Sås"), "1 msk <b>soja</b> & vatten", None),
    ];
    draft.steps = vec![
        step(None, "Blanda färsen."),
        step(None, "Rulla bullar."),
        step(Some("Sås"), "Koka upp grädden."),
        step(Some("Sås"), "Smaka av."),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Köttbullar – Recipe app</title>");
    assert_contains(&response, "<h1>Köttbullar</h1>");
    assert_contains(
        &response,
        r#"<p class="recipe-lede">Klassiskt.
&#60;b&#62;Gott&#60;/b&#62;</p>"#,
    );
    assert_lacks(&response, "<b>Gott</b>");
    assert_contains(
        &response,
        r#"<li><a href="https://example.com/kottbullar" rel="noopener noreferrer">Source ↗</a></li>"#,
    );
    assert_servings_changer(&response, id, 4, Some(3), Some(5));
    assert_in_order(
        &response,
        &[
            r#"<ul class="recipe-facts">"#,
            "<li>Prep <strong>20 min</strong></li>",
            "<li>Total <strong>1 h</strong></li>",
            "</ul>",
        ],
    );
    assert_lacks(&response, "<li>Cook ");
    assert_contains(
        &response,
        &format!(r#"<a href="/recipes/{id}/edit">Edit</a>"#),
    );

    assert_in_order(
        &response,
        &[
            // The head comes first, so screen readers and the Tab key reach
            // the name and the menu before the ingredients.
            r#"<header class="recipe-head">"#,
            "<h1>Köttbullar</h1>",
            "</header>",
            r#"<section id="recipe-ingredients" class="recipe-ingredients">"#,
            "<h2>Ingredients <small>(3)</small></h2>",
            &unmatched_line(0, "1 tsk salt", false),
            "<h3>Sås</h3>",
            &unmatched_line(1, "2 dl grädde", false),
            // The text exactly as written, escaped.
            &unmatched_line(2, "1 msk &#60;b&#62;soja&#60;/b&#62; &#38; vatten", false),
            "</section>",
            r#"<section class="recipe-steps">"#,
            "<h2>Steps</h2>",
            r#"<ol class="recipe-step-list">"#,
            &step_item(1, "Blanda färsen."),
            &step_item(2, "Rulla bullar."),
            "</ol>",
            "<h3>Sås</h3>",
            r#"<ol class="recipe-step-list">"#,
            &step_item(3, "Koka upp grädden."),
            &step_item(4, "Smaka av."),
            "</ol>",
            r#"<article id="recipe-nutrition" class="recipe-nutrition">"#,
            "<h2>Nutrition</h2>",
            "</article>",
            "</section>",
        ],
    );
    assert_eq!(response.body.matches(r#"class="step-check""#).count(), 4);
    assert_eq!(
        response.body.matches(r#"class="ingredient-check""#).count(),
        3
    );
    assert_labelled_by_existing_ids(&response);
    assert_lacks(&response, "<b>soja</b>");
    // Not scaled: no note, and nothing says the lines aren't scaled.
    for absent in ["Scaled from", "servings-scaled", "Not scaled"] {
        assert_lacks(&response, absent);
    }
}

#[tokio::test]
async fn recipe_page_renders_markdown_in_steps_and_the_form_keeps_it_raw() {
    let db = database().await;
    let mut draft = draft("Sås", 2);
    draft.steps = vec![
        step(None, "Rör **försiktigt**, låt _inte_ koka."),
        step(
            None,
            "Gör [grunden](/recipes/12) enligt [källan](https://example.com/sas).",
        ),
        step(None, "Inget <script>alert(1)</script> här."),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            r#"<ol class="recipe-step-list">"#,
            &step_item(
                1,
                "Rör <strong>försiktigt</strong>, låt <em>inte</em> koka.",
            ),
            &step_item(
                2,
                r#"Gör <a href="/recipes/12">grunden</a> enligt <a href="https://example.com/sas" target="_blank" rel="noopener noreferrer">källan</a>."#,
            ),
            &step_item(3, "Inget &#60;script&#62;alert(1)&#60;/script&#62; här."),
            "</ol>",
        ],
    );
    assert_lacks(&response, "<script>alert");
    assert_lacks(&response, "**");

    let form = get(app(&db), &format!("/recipes/{id}/edit")).await;

    assert_eq!(form.status, StatusCode::OK);
    assert_contains(
        &form,
        "Rör **försiktigt**, låt _inte_ koka.\n\
         Gör [grunden](/recipes/12) enligt [källan](https://example.com/sas).\n\
         Inget &#60;script&#62;alert(1)&#60;/script&#62; här.</textarea>",
    );
    assert_contains(
        &form,
        r#"<small id="steps-help" class="form-help">One step per line, without numbers. Sections work like for ingredients. Use <code>**bold**</code>, <code>*italic*</code> and <code>[links](https://…)</code>.</small>"#,
    );
    assert_lacks(&form, "<strong>");
}

/// A step on the recipe page: its numbered ring, which marks it done, and
/// its text.
fn step_item(number: usize, text: &str) -> String {
    format!(
        r#"<li><label class="step-check"><input type="checkbox" aria-label="Step {number} done"><span aria-hidden="true">{number}</span></label><p>{text}</p></li>"#
    )
}

/// The ring in front of the ingredient line at `position`, labelled by the
/// line's text.
fn ingredient_ring(position: usize) -> String {
    format!(
        r#"<li class="recipe-ingredient"><label class="ingredient-check"><input type="checkbox" aria-labelledby="ingredient-{position}"><span aria-hidden="true"></span></label>"#
    )
}

/// A matched ingredient line on the recipe page: its text and a › that
/// open to the food and its grams. Open when the page is scaled.
fn matched_line(
    position: usize,
    text: &str,
    open: bool,
    food: FoodId,
    name: &str,
    grams: &str,
) -> String {
    let ring = ingredient_ring(position);
    let open = if open { " open" } else { "" };
    let food = food.get();
    format!(
        r#"{ring}<details{open}><summary class="recipe-ingredient-line"><span id="ingredient-{position}">{text}</span><span class="recipe-ingredient-mark recipe-ingredient-chevron" aria-hidden="true"></span></summary><p class="recipe-ingredient-detail"><a href="/foods/{food}">{name}</a> · {grams} g</p></details></li>"#
    )
}

/// The faint "?" on an unmatched ingredient line, with text for screen
/// readers.
const UNMATCHED_MARK: &str = r#"<span class="recipe-ingredient-mark"><svg class="unmatched-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><circle cx="8" cy="8" r="6.5" fill="none" stroke="currentColor" stroke-width="1.1" stroke-dasharray="2.2 1.8"/><path d="M6.3 6.4a1.8 1.8 0 1 1 2.5 1.6c-.5.2-.8.6-.8 1.1v.3" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/><circle cx="8" cy="11.4" r=".8" fill="currentColor"/></svg><span class="visually-hidden">Not matched</span></span>"#;

/// An unmatched ingredient line on the recipe page: its text and the "?",
/// and "Not scaled" under the text when the page is scaled.
fn unmatched_line(position: usize, text: &str, scaled: bool) -> String {
    let ring = ingredient_ring(position);
    let note = if scaled {
        r#"<p class="recipe-ingredient-detail">Not scaled</p>"#
    } else {
        ""
    };
    format!(
        r#"{ring}<div><div class="recipe-ingredient-line"><span id="ingredient-{position}">{text}</span>{UNMATCHED_MARK}</div>{note}</div></li>"#
    )
}

/// The servings changer's wrapper: the − and + links and Reset swap the
/// ingredients card, the nutrition card and the Cook link, replace the URL
/// instead of pushing it, and on an error neither swap nor change the URL.
pub(crate) const SERVINGS_CHANGER: &str = r##"<div class="recipe-servings" hx-select:inherited="#recipe-ingredients" hx-target:inherited="#recipe-ingredients" hx-swap:inherited="outerHTML" hx-select-oob:inherited="#recipe-nutrition,#recipe-cook" hx-replace-url:inherited="true" hx-status:4xx:inherited="swap:none replace:false" hx-status:5xx:inherited="swap:none replace:false">"##;

/// The − link of the servings changer, to `servings`, or disabled.
fn fewer_link(id: i64, servings: Option<u32>) -> String {
    servings_link(id, servings, "servings-fewer", "Fewer servings", "−")
}

/// The + link of the servings changer, to `servings`, or disabled.
fn more_link(id: i64, servings: Option<u32>) -> String {
    servings_link(id, servings, "servings-more", "More servings", "+")
}

fn servings_link(
    id: i64,
    servings: Option<u32>,
    element_id: &str,
    label: &str,
    text: &str,
) -> String {
    match servings {
        Some(servings) => format!(
            r#"<a id="{element_id}" href="/recipes/{id}?servings={servings}" hx-get="/recipes/{id}?servings={servings}" role="button" class="secondary outline" aria-label="{label}">{text}</a>"#
        ),
        // Focusable but not a Tab stop, so htmx can keep the focus on it
        // after the swap that disabled it.
        None => format!(
            r#"<a id="{element_id}" role="button" class="secondary outline" aria-label="{label}" aria-disabled="true" tabindex="-1">{text}</a>"#
        ),
    }
}

/// The servings changer showing `servings` with its − and + targets.
#[track_caller]
fn assert_servings_changer(
    response: &TestResponse,
    id: i64,
    servings: u32,
    fewer: Option<u32>,
    more: Option<u32>,
) {
    let word = if servings == 1 { "serving" } else { "servings" };
    assert_in_order(
        response,
        &[
            r#"<section id="recipe-ingredients" class="recipe-ingredients">"#,
            SERVINGS_CHANGER,
            r#"<div class="servings-stepper">"#,
            &fewer_link(id, fewer),
            &format!(r#"<output aria-live="polite">{servings}</output>"#),
            &more_link(id, more),
            &format!("<span>{word}</span>"),
            "</div>",
        ],
    );
    assert_lacks(response, "hx-push-url");
}

/// The note under the servings changer on a scaled page.
fn scaled_note(id: i64, from: &str) -> String {
    format!(
        r#"<p class="servings-scaled">Scaled from {from} · <a href="/recipes/{id}" hx-get="/recipes/{id}">Reset</a></p>"#
    )
}

/// Checks that every `aria-labelledby` on the page points at exactly one
/// element.
#[track_caller]
fn assert_labelled_by_existing_ids(response: &TestResponse) {
    let mut count = 0;
    for part in response.body.split(r#"aria-labelledby=""#).skip(1) {
        let id = &part[..part.find('"').unwrap()];
        assert_eq!(
            response.body.matches(&format!(r#"id="{id}""#)).count(),
            1,
            "id {id:?}"
        );
        count += 1;
    }
    assert!(count > 0, "no aria-labelledby in:\n{}", response.body);
}

#[tokio::test]
async fn recipe_page_sets_lines_without_a_section_after_a_section_apart() {
    let db = database().await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "500 g färs", None),
        ingredient(Some("Sås"), "2 dl grädde", None),
        ingredient(None, "salt", None),
    ];
    draft.steps = vec![
        step(None, "Blanda färsen."),
        step(Some("Sås"), "Koka upp grädden."),
        step(Some("Sås"), "Smaka av."),
        step(None, "Servera."),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    let group = r#"<div class="recipe-group">"#;
    let after_section = r#"<div class="recipe-group recipe-group-after-section">"#;
    assert_in_order(
        &response,
        &[
            "<h2>Ingredients <small>(3)</small></h2>",
            group,
            &unmatched_line(0, "500 g färs", false),
            "</ul>",
            "</div>",
            group,
            "<h3>Sås</h3>",
            &unmatched_line(1, "2 dl grädde", false),
            "</ul>",
            "</div>",
            after_section,
            &unmatched_line(2, "salt", false),
            "</ul>",
            "</div>",
            "<h2>Steps</h2>",
            group,
            &step_item(1, "Blanda färsen."),
            "</ol>",
            "</div>",
            group,
            "<h3>Sås</h3>",
            &step_item(2, "Koka upp grädden."),
            &step_item(3, "Smaka av."),
            "</ol>",
            "</div>",
            after_section,
            &step_item(4, "Servera."),
            "</ol>",
            "</div>",
            "<h2>Nutrition</h2>",
        ],
    );
    assert_eq!(response.body.matches(after_section).count(), 2);
}

#[tokio::test]
async fn recipe_page_without_optional_fields_leaves_them_out() {
    let db = database().await;
    let id = create(&db, &draft("Tom", 1)).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_servings_changer(&response, id, 1, None, Some(2));
    for absent in [
        "recipe-facts",
        "Prep <strong>",
        "Cook <strong>",
        "Total <strong>",
        "per serving</li>",
        ">Source ↗</a>",
        "recipe-lede",
        "recipe-step-list",
        "step-check",
        "recipe-ingredient-list",
        "ingredient-check",
        "Scaled from",
    ] {
        assert_lacks(&response, absent);
    }
    assert_in_order(
        &response,
        &[
            "<h2>Ingredients <small>(0)</small></h2>",
            r#"<div class="servings-stepper">"#,
            "<p>No ingredients yet.</p>",
            r#"<div class="steps-head">"#,
            "<h2>Steps</h2>",
            WAKE_LOCK_SWITCH,
            "</div>",
            "<p>No steps yet.</p>",
            r#"<article id="recipe-nutrition" class="recipe-nutrition">"#,
            &format!(
                r#"<p class="nutrition-note">No ingredients are matched to foods yet. <a href="/recipes/{id}/ingredients">Match ingredients</a></p>"#
            ),
            "</article>",
        ],
    );
    assert_lacks(&response, "<table");
}

#[tokio::test]
async fn recipe_page_facts_row_shows_times_and_values_per_serving() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [123.0, 4.5, 6.7, 8.9]).await;
    let mut both = draft("Båda", 3);
    both.times = Times::new(Some(15), Some(45), Some(60)).unwrap();
    both.ingredients = vec![ingredient(None, "200 g testmat", Some((food, 200.0)))];
    let both = create(&db, &both).await;
    let mut times_only = draft("Tider", 3);
    times_only.times = Times::new(None, Some(30), None).unwrap();
    times_only.ingredients = vec![ingredient(None, "salt", None)];
    let times_only = create(&db, &times_only).await;
    let mut nutrition_only = draft("Näring", 3);
    nutrition_only.ingredients = vec![
        ingredient(None, "200 g testmat", Some((food, 200.0))),
        ingredient(None, "salt", None),
    ];
    let nutrition_only = create(&db, &nutrition_only).await;
    let per_serving =
        "<li><strong>82 kcal</strong> · <strong>3.0 g</strong> protein per serving</li>";

    let response = get(app(&db), &format!("/recipes/{both}")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>Båda</h1>",
            r#"<ul class="recipe-facts">"#,
            "<li>Prep <strong>15 min</strong></li>",
            "<li>Cook <strong>45 min</strong></li>",
            "<li>Total <strong>1 h</strong></li>",
            per_serving,
            "</ul>",
            "</header>",
        ],
    );

    let response = get(app(&db), &format!("/recipes/{times_only}")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            r#"<ul class="recipe-facts">"#,
            "<li>Cook <strong>30 min</strong></li>",
            "</ul>",
        ],
    );
    assert_lacks(&response, "per serving</li>");

    // No marker for incomplete totals: the nutrition card explains them.
    let response = get(app(&db), &format!("/recipes/{nutrition_only}")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[r#"<ul class="recipe-facts">"#, per_serving, "</ul>"],
    );
    assert_lacks(&response, "Prep <strong>");
}

#[tokio::test]
async fn recipe_page_shows_nutrition_and_unmatched_note() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [123.0, 4.5, 6.7, 8.9]).await;
    let mut draft = draft("Gryta", 3);
    draft.ingredients = vec![
        ingredient(None, "200 g testmat", Some((food, 200.0))),
        ingredient(None, "salt", None),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    for row in [
        "<td>82 kcal</td><td>246 kcal</td>",
        "<td>3.0 g</td><td>9.0 g</td>",
        "<td>4.5 g</td><td>13.4 g</td>",
        "<td>5.9 g</td><td>17.8 g</td>",
    ] {
        assert_contains(&response, row);
    }
    assert_in_order(
        &response,
        &[
            r#"<article id="recipe-nutrition" class="recipe-nutrition">"#,
            "<h2>Nutrition</h2>",
            r#"<table class="nutrition">"#,
            "</table>",
            &format!(
                r#"<p class="nutrition-note">1 of 2 ingredients aren't matched to a food, so the totals are incomplete. <a href="/recipes/{id}/ingredients">Match ingredients</a></p>"#
            ),
            "</article>",
        ],
    );
    assert_lacks(&response, "No ingredients are matched");
}

#[tokio::test]
async fn recipe_page_with_all_ingredients_matched_has_no_note() {
    let db = database().await;
    let food = insert_food(&db, "Testmat", [100.0, 1.0, 1.0, 1.0]).await;
    let mut draft = draft("Gryta", 1);
    draft.ingredients = vec![ingredient(None, "100 g testmat", Some((food, 100.0)))];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<td>100 kcal</td><td>100 kcal</td>");
    assert_lacks(&response, "aren't matched");
    assert_lacks(&response, "nutrition-note");
}

#[tokio::test]
async fn recipe_page_with_no_matched_ingredients_says_so() {
    let db = database().await;
    let mut draft = draft("Gryta", 2);
    draft.ingredients = vec![ingredient(None, "salt", None)];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "No ingredients are matched to foods yet.");
    assert_lacks(&response, "<table");
    assert_lacks(&response, "aren't matched");
}

#[tokio::test]
async fn archived_recipe_page_is_shown() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<h1>Gammal</h1>");
}

fn archive_form(id: i64) -> String {
    format!(r#"<form method="post" action="/recipes/{id}/archive">"#)
}

fn restore_form(id: i64) -> String {
    format!(r#"<form method="post" action="/recipes/{id}/restore">"#)
}

pub(crate) const ARCHIVED_NOTICE: &str = "This recipe is archived.";

#[tokio::test]
async fn active_recipe_page_has_the_archive_button_and_no_notice() {
    let db = database().await;
    let id = create(&db, &draft("Aktiv", 2)).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>Aktiv</h1>",
            RECIPE_MENU,
            RECIPE_MENU_BUTTON,
            &format!(r#"<li><a href="/recipes/{id}/edit">Edit</a></li>"#),
            &format!(r#"<li><a href="/recipes/{id}/ingredients">Match ingredients</a></li>"#),
            &image_menu_item(id, "Add image"),
            &archive_form(id),
            r#"<button class="menu-item">Archive</button>"#,
            "</ul>",
            "</details>",
        ],
    );
    // No source URL, no Source item.
    assert_lacks(&response, "Source ↗");
    assert_lacks(&response, ARCHIVED_NOTICE);
    assert_lacks(&response, &restore_form(id));
}

pub(crate) const RECIPE_MENU: &str = r#"<details class="dropdown recipe-menu">"#;

pub(crate) const RECIPE_SCRIPT: &str = r#"<script src="/static/recipe.js" defer></script>"#;

const WAKE_LOCK_SWITCH: &str = r#"<label class="wake-lock" hidden><input type="checkbox" role="switch"> Keep the screen on</label>"#;

#[tokio::test]
async fn recipe_page_loads_the_script_and_has_the_hidden_wake_lock_switch() {
    let db = database().await;
    let mut draft = draft("Pasta", 2);
    draft.steps = vec![step(None, "Koka.")];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<head>",
            r#"<script src="/static/htmx.min.js" defer></script>"#,
            RECIPE_SCRIPT,
            "</head>",
        ],
    );
    assert_in_order(
        &response,
        &[
            r#"<section class="recipe-steps">"#,
            r#"<div class="steps-head">"#,
            "<h2>Steps</h2>",
            WAKE_LOCK_SWITCH,
            "</div>",
            r#"<ol class="recipe-step-list">"#,
        ],
    );
    assert_eq!(response.body.matches(r#"role="switch""#).count(), 1);
}

#[tokio::test]
async fn other_pages_dont_load_the_recipe_script() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 2)).await;

    for uri in [
        "/".to_owned(),
        "/recipes".to_owned(),
        "/recipes/new".to_owned(),
        format!("/recipes/{id}/edit"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_lacks(&response, "recipe.js");
        assert_lacks(&response, "wake-lock");
    }
}

pub(crate) const RECIPE_MENU_BUTTON: &str =
    r#"<summary role="button" class="secondary outline" aria-label="Recipe actions">⋯</summary>"#;

#[tokio::test]
async fn archived_recipe_page_has_the_notice_with_restore_and_no_archive_button() {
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
        assert_in_order(
            &response,
            &[
                ARCHIVED_NOTICE,
                &restore_form(id),
                "<button>Restore</button>",
                r#"<div class="recipe-layout">"#,
                "<h1>Gammal</h1>",
                RECIPE_MENU,
                RECIPE_MENU_BUTTON,
                &format!(r#"<li><a href="/recipes/{id}/edit">Edit</a></li>"#),
                &format!(r#"<li><a href="/recipes/{id}/ingredients">Match ingredients</a></li>"#),
                &image_menu_item(id, "Add image"),
                "</ul>",
                "</details>",
            ],
        );
        assert_lacks(&response, &archive_form(id));
        assert_lacks(&response, ">Archive</button>");
    }
}

#[tokio::test]
async fn archiving_a_recipe_moves_it_to_the_archived_list() {
    let db = database().await;
    let id = create(&db, &draft("Chili", 4)).await;
    let link = format!(r#"<a href="/recipes/{id}">"#);

    let response = post_form(app(&db), &format!("/recipes/{id}/archive"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{id}")
    );
    let stored = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    assert!(stored.archived_at.is_some());

    let list = get(app(&db), "/recipes").await;
    assert_full_page(&list);
    assert_lacks(&list, &link);
    let archived = get(app(&db), "/recipes/archived").await;
    assert_full_page(&archived);
    assert_contains(&archived, &link);

    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, ARCHIVED_NOTICE);
}

#[tokio::test]
async fn restoring_a_recipe_moves_it_back_to_the_recipe_list() {
    let db = database().await;
    let id = create(&db, &draft("Chili", 4)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();
    let link = format!(r#"<a href="/recipes/{id}">"#);

    let response = post_form(app(&db), &format!("/recipes/{id}/restore"), &[]).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER);
    assert_eq!(
        header(&response, &header::LOCATION),
        format!("/recipes/{id}")
    );
    let stored = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    assert!(stored.archived_at.is_none());

    let list = get(app(&db), "/recipes").await;
    assert_full_page(&list);
    assert_contains(&list, &link);
    let archived = get(app(&db), "/recipes/archived").await;
    assert_full_page(&archived);
    assert_lacks(&archived, &link);
    assert_contains(&archived, "No archived recipes.");

    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_lacks(&page, ARCHIVED_NOTICE);
    assert_contains(&page, &archive_form(id));
}

#[tokio::test]
async fn archiving_an_archived_or_restoring_an_active_recipe_redirects() {
    let db = database().await;
    let id = create(&db, &draft("Chili", 4)).await;
    let location = format!("/recipes/{id}");

    let restored = post_form(app(&db), &format!("/recipes/{id}/restore"), &[]).await;
    assert_eq!(restored.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&restored, &header::LOCATION), location);
    let stored = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    assert!(stored.archived_at.is_none());

    post_form(app(&db), &format!("/recipes/{id}/archive"), &[]).await;
    let first = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .archived_at;
    assert!(first.is_some());

    let archived = post_form(app(&db), &format!("/recipes/{id}/archive"), &[]).await;
    assert_eq!(archived.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&archived, &header::LOCATION), location);
    let again = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap()
        .archived_at;
    assert_eq!(again, first);
}

#[tokio::test]
async fn archiving_or_restoring_an_unknown_or_malformed_recipe_returns_404_page() {
    let db = database().await;
    let id = create(&db, &draft("Finns", 2)).await;

    for action in ["archive", "restore"] {
        for uri in [
            format!("/recipes/999/{action}"),
            format!("/recipes/abc/{action}"),
            format!("/recipes/+{id}/{action}"),
            format!("/recipes/00{id}/{action}"),
        ] {
            let response = post_form(app(&db), &uri, &[]).await;

            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
            assert_full_page(&response);
            assert_contains(&response, "<h2>404 Not Found</h2>");
        }
    }
    let stored = recipe_db::get_recipe(&db, RecipeId::new(id))
        .await
        .unwrap()
        .unwrap();
    assert!(stored.archived_at.is_none());
}

#[tokio::test]
async fn unknown_or_malformed_recipe_id_returns_404_page() {
    let db = database().await;
    let id = create(&db, &draft("Finns", 2)).await;
    assert_eq!(
        get(app(&db), &format!("/recipes/{id}")).await.status,
        StatusCode::OK
    );

    for uri in [
        "/recipes/999".to_owned(),
        "/recipes/abc".to_owned(),
        "/recipes/1.5".to_owned(),
        "/recipes/99999999999999999999".to_owned(),
        // Another spelling of an existing id: each recipe has one URL.
        format!("/recipes/+{id}"),
        format!("/recipes/00{id}"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
        assert_contains(&response, "<h2>404 Not Found</h2>");
    }
}

#[tokio::test]
async fn recipe_page_shows_matched_foods_and_match_links() {
    let db = database().await;
    let beef = insert_food(&db, "Nötfärs", [200.0, 20.0, 0.0, 13.0]).await;
    let cream = insert_food(&db, "Grädde", [300.0, 2.0, 3.0, 36.0]).await;
    let mut draft = draft("Köttbullar", 4);
    draft.ingredients = vec![
        ingredient(None, "500 g nötfärs", Some((beef, 500.0))),
        ingredient(Some("Sås"), "2 dl grädde", Some((cream, 12.04))),
        ingredient(Some("Sås"), "salt", None),
    ];
    let id = create(&db, &draft).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    // At the recipe's own servings the matched lines start closed.
    assert_in_order(
        &response,
        &[
            "<h2>Ingredients <small>(3)</small></h2>",
            &matched_line(0, "500 g nötfärs", false, beef, "Nötfärs", "500"),
            "<h3>Sås</h3>",
            &matched_line(1, "2 dl grädde", false, cream, "Grädde", "12"),
            &unmatched_line(2, "salt", false),
        ],
    );
    assert_labelled_by_existing_ids(&response);
    let link = format!(r#"<a href="/recipes/{id}/ingredients">Match ingredients</a>"#);
    assert_in_order(
        &response,
        &[
            &format!(r#"<a href="/recipes/{id}/edit">Edit</a>"#),
            &link,
            "<h2>Nutrition</h2>",
            &link,
        ],
    );
    assert_eq!(response.body.matches(&link).count(), 2);
}

/// A recipe for 2 with 400 g of a food with 100 kcal, 10 g protein, 20 g
/// carbs and 5 g fat per 100 g, and an unmatched line. Returns its id and
/// the food.
pub(crate) async fn scalable_recipe(db: &SqlitePool) -> (i64, FoodId) {
    let food = insert_food(db, "Nötfärs", [100.0, 10.0, 20.0, 5.0]).await;
    let mut draft = draft("Köttbullar", 2);
    draft.ingredients = vec![
        ingredient(None, "400 g nötfärs", Some((food, 400.0))),
        ingredient(None, "1 tsk salt", None),
    ];
    (create(db, &draft).await, food)
}

#[tokio::test]
async fn recipe_page_scales_grams_and_total_to_the_requested_servings() {
    let db = database().await;
    let (id, food) = scalable_recipe(&db).await;

    let response = get(app(&db), &format!("/recipes/{id}?servings=3")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_servings_changer(&response, id, 3, Some(2), Some(4));
    // Scaled: the note with Reset under the changer, the matched lines open
    // with the scaled grams, and "Not scaled" on the unmatched ones, which
    // keep their "?".
    assert_in_order(
        &response,
        &[
            "<h2>Ingredients <small>(2)</small></h2>",
            SERVINGS_CHANGER,
            r#"<div class="servings-stepper">"#,
            &scaled_note(id, "2 servings"),
            "</div>",
            &matched_line(0, "400 g nötfärs", true, food, "Nötfärs", "600"),
            &unmatched_line(1, "1 tsk salt", true),
            "</section>",
        ],
    );
    assert_eq!(response.body.matches("Not scaled").count(), 1);
    for row in [
        "<td>200 kcal</td><td>600 kcal</td>",
        "<td>20.0 g</td><td>60.0 g</td>",
        "<td>40.0 g</td><td>120.0 g</td>",
        "<td>10.0 g</td><td>30.0 g</td>",
    ] {
        assert_contains(&response, row);
    }
    // The edit and match links don't keep the scale.
    assert_contains(
        &response,
        &format!(r#"<a href="/recipes/{id}/edit">Edit</a>"#),
    );
    assert_lacks(&response, "/edit?servings");
    assert_lacks(&response, "/ingredients?servings");
}

#[tokio::test]
async fn scaled_note_says_serving_for_1() {
    let db = database().await;
    let six = create(&db, &draft("Sex", 6)).await;
    let one = create(&db, &draft("En", 1)).await;

    for (id, servings, from, fewer, more) in [
        (six, 1, "6 servings", None, Some(2)),
        (one, 4, "1 serving", Some(3), Some(5)),
        (six, 4, "6 servings", Some(3), Some(5)),
    ] {
        let uri = format!("/recipes/{id}?servings={servings}");
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_contains(&response, &scaled_note(id, from));
        assert_servings_changer(&response, id, servings, fewer, more);
    }
}

#[tokio::test]
async fn servings_changer_stops_at_1_and_999() {
    let db = database().await;
    let id = create(&db, &draft("Fest", 2)).await;
    // More than the page can be scaled to: − still works and goes to 999.
    let large = create(&db, &draft("Bankett", 1500)).await;

    for (id, query, servings, fewer, more) in [
        (id, "?servings=1", 1, None, Some(2)),
        (id, "?servings=998", 998, Some(997), Some(999)),
        (id, "?servings=999", 999, Some(998), None),
        (large, "", 1500, Some(999), None),
    ] {
        let uri = format!("/recipes/{id}{query}");
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_servings_changer(&response, id, servings, fewer, more);
        // The ids stay, so htmx keeps the focus on − and + after a swap.
        assert_contains(&response, r#"id="servings-fewer""#);
        assert_contains(&response, r#"id="servings-more""#);
        // A disabled end can take that focus, but isn't a Tab stop.
        let disabled = usize::from(fewer.is_none()) + usize::from(more.is_none());
        assert_eq!(
            response
                .body
                .matches(r#"aria-disabled="true" tabindex="-1""#)
                .count(),
            disabled,
            "{uri}"
        );
    }
}

#[tokio::test]
async fn recipe_page_with_its_own_or_an_invalid_servings_is_unscaled() {
    let db = database().await;
    let (id, food) = scalable_recipe(&db).await;

    for query in [
        "",
        "?servings=2",
        "?servings=0",
        "?servings=abc",
        "?servings=1.5",
        "?servings=1000",
        "?servings=4&servings=5",
    ] {
        let uri = format!("/recipes/{id}{query}");
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_servings_changer(&response, id, 2, Some(1), Some(3));
        for absent in ["servings-scaled", "Scaled from", ">Reset</a>", "Not scaled"] {
            assert_lacks(&response, absent);
        }
        assert_contains(
            &response,
            &matched_line(0, "400 g nötfärs", false, food, "Nötfärs", "400"),
        );
        assert_contains(&response, &unmatched_line(1, "1 tsk salt", false));
        assert_lacks(&response, "<details open");
        assert_contains(&response, "<td>200 kcal</td><td>400 kcal</td>");
    }
}

#[tokio::test]
async fn unknown_recipe_with_servings_returns_404() {
    let db = database().await;

    let response = get(app(&db), "/recipes/999?servings=4").await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}
