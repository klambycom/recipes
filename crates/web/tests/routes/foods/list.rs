//! The foods list, its live search and the food panel.

use axum::http::StatusCode;
use recipe_db::SqlitePool;
use recipe_domain::food::FoodId;
use recipe_domain::recipe::RecipeId;

use crate::foods::units::add_unit;
use crate::recipes::RECIPE_SCRIPT;
use crate::support::{
    TestResponse, app, assert_contains, assert_fragment, assert_full_page, assert_in_order,
    assert_lacks, create, database, draft, get, htmx_request, ingredient, insert_food, send,
};

/// A row of the foods list: its link to the page with the food picked,
/// which htmx pushes, its panel request, `aria-current` on the picked food,
/// its values per 100 g and its recipe badge. `&` is escaped as in the
/// HTML.
pub(crate) fn food_row(
    href: &str,
    current: bool,
    id: FoodId,
    name: &str,
    kcal: &str,
    protein: &str,
    recipes: u32,
) -> String {
    let href = href.replace('&', "&#38;");
    let current = if current {
        r#" aria-current="true""#
    } else {
        ""
    };
    let badge = match recipes {
        0 => String::new(),
        1 => r#" <span class="badge">1 recipe</span>"#.to_owned(),
        n => format!(r#" <span class="badge">{n} recipes</span>"#),
    };
    format!(
        r##"<li><a href="{href}" hx-get="/foods/{}/panel" hx-target="#food-panel" hx-push-url="{href}" hx-status:4xx="push:false"{current}><span>{name}{badge}</span><span class="num">{kcal}</span><span class="num">{protein} g</span></a></li>"##,
        id.get()
    )
}

/// The link of a food's row on the page with `shown` foods and the query
/// `q`, with the food picked. `q` is URL-encoded as in the app.
pub(crate) fn food_href(q: &str, id: FoodId, shown: usize) -> String {
    let q = if q.is_empty() {
        String::new()
    } else {
        format!("{}&", serde_urlencoded::to_string([("q", q)]).unwrap())
    };
    format!("/foods?{q}food={}&shown={shown}", id.get())
}

/// The header above the foods list.
pub(crate) fn foods_list_head(label: &str) -> String {
    format!(
        r#"<div class="pick-head"><span>{label} · per 100 g</span><span class="num">kcal</span><span class="num">protein</span></div>"#
    )
}

/// The "Show more" item, with its link and the URL of the next rows. `&` is
/// escaped as in the HTML.
pub(crate) fn more_item(href: &str, fragment: &str, count: usize, total: &str) -> String {
    format!(
        r#"<li class="more"><a href="{}" role="button" class="secondary outline more-button" hx-get="{}" hx-target="closest li" hx-swap="outerHTML">Show {count} more of {total}</a></li>"#,
        href.replace('&', "&#38;"),
        fragment.replace('&', "&#38;")
    )
}

pub(crate) fn food_rows(response: &TestResponse) -> usize {
    response.body.matches(r#"<li><a href="/foods?"#).count()
}

pub(crate) async fn remove_food(db: &SqlitePool, food: FoodId) {
    sqlx::query("UPDATE food SET removed_at = '2026-01-01T00:00:00Z' WHERE id = ?")
        .bind(food.get())
        .execute(db)
        .await
        .unwrap();
}

/// Inserts `count` foods named "Mat 001", "Mat 002" and on, in that order
/// A–Ö, and returns their ids.
pub(crate) async fn insert_numbered_foods(db: &SqlitePool, count: usize) -> Vec<FoodId> {
    let mut ids = Vec::new();
    for n in 1..=count {
        ids.push(insert_food(db, &format!("Mat {n:03}"), [100.0, 1.0, 1.0, 1.0]).await);
    }
    ids
}

#[tokio::test]
async fn foods_page_lists_every_food_a_to_o_without_removed_ones() {
    let db = database().await;
    let orts = insert_food(&db, "Örtsalt", [0.0, 0.0, 0.0, 0.0]).await;
    let agg = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;
    let al = insert_food(&db, "Ål rökt", [300.0, 18.25, 0.0, 25.0]).await;
    let banan = insert_food(&db, "Banan", [95.0, 1.1, 21.0, 0.3]).await;
    let apelsin = insert_food(&db, "apelsin", [47.0, 0.9, 9.0, 0.1]).await;
    let removed = insert_food(&db, "Borttagen", [10.0, 1.0, 1.0, 1.0]).await;
    remove_food(&db, removed).await;

    let response = get(app(&db), "/foods").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<title>Foods – Recipe app</title>");
    assert_contains(&response, "<h1>Foods</h1>\n  <p>5 foods</p>");
    assert_contains(
        &response,
        r#"<form class="foods-search" method="get" action="/foods">"#,
    );
    assert_contains(
        &response,
        r##"<input id="food-q" type="search" name="q" value="" placeholder="Search foods, in Swedish or English" aria-label="Search foods" autocomplete="off" hx-get="/foods/list" hx-trigger="input changed delay:300ms, search" hx-target="#food-list" hx-include="closest form">"##,
    );
    assert_contains(
        &response,
        &format!(
            r#"<input type="hidden" name="food" value="{}">"#,
            apelsin.get()
        ),
    );
    assert_in_order(
        &response,
        &[
            r#"<div id="food-list">"#,
            &foods_list_head("All 5 foods, A–Ö"),
            r#"<ul class="pick-list">"#,
            &food_row(
                &food_href("", apelsin, 100),
                true,
                apelsin,
                "apelsin",
                "47",
                "0.9",
                0,
            ),
            &food_row(
                &food_href("", banan, 100),
                false,
                banan,
                "Banan",
                "95",
                "1.1",
                0,
            ),
            &food_row(
                &food_href("", al, 100),
                false,
                al,
                "Ål rökt",
                "300",
                "18.2",
                0,
            ),
            &food_row(
                &food_href("", agg, 100),
                false,
                agg,
                "Ägg",
                "140",
                "12.0",
                0,
            ),
            &food_row(
                &food_href("", orts, 100),
                false,
                orts,
                "Örtsalt",
                "0",
                "0.0",
                0,
            ),
            "</ul>",
        ],
    );
    assert_lacks(&response, "Borttagen");
    assert_lacks(&response, "more-button");
    assert_eq!(food_rows(&response), 5);
}

#[tokio::test]
async fn foods_list_badges_count_the_recipes_that_use_a_food() {
    let db = database().await;
    let agg = insert_food(&db, "Ägg", [140.0, 12.0, 0.3, 10.0]).await;
    let mjolk = insert_food(&db, "Mjölk", [60.0, 3.5, 4.8, 3.0]).await;
    let smor = insert_food(&db, "Smör", [740.0, 0.6, 0.6, 82.0]).await;
    let salt = insert_food(&db, "Salt", [0.0, 0.0, 0.0, 0.0]).await;
    let recipe = |name: &str, foods: &[FoodId]| {
        let mut draft = draft(name, 4);
        draft.ingredients = foods
            .iter()
            .map(|&food| ingredient(None, "1 st", Some((food, 50.0))))
            .collect();
        draft
    };
    create(&db, &recipe("Pannkakor", &[agg, mjolk, agg])).await;
    create(&db, &recipe("Omelett", &[agg])).await;
    let archived = create(&db, &recipe("Kaka", &[smor, mjolk])).await;
    recipe_db::archive_recipe(&db, RecipeId::new(archived))
        .await
        .unwrap();

    let response = get(app(&db), "/foods").await;

    assert_contains(
        &response,
        &food_row(
            &food_href("", agg, 100),
            false,
            agg,
            "Ägg",
            "140",
            "12.0",
            2,
        ),
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("", mjolk, 100),
            true,
            mjolk,
            "Mjölk",
            "60",
            "3.5",
            1,
        ),
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("", smor, 100),
            false,
            smor,
            "Smör",
            "740",
            "0.6",
            0,
        ),
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("", salt, 100),
            false,
            salt,
            "Salt",
            "0",
            "0.0",
            0,
        ),
    );
}

#[tokio::test]
async fn foods_page_searches_and_lists_the_ranked_matches() {
    let db = database().await;
    let krossade = insert_food(&db, "Tomater krossade", [24.0, 1.2, 3.5, 0.2]).await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;
    let removed = insert_food(&db, "Tomat gammal", [18.0, 0.9, 2.6, 0.2]).await;
    remove_food(&db, removed).await;

    let response = get(app(&db), "/foods?q=tomat").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<p>3 foods</p>");
    assert_contains(&response, r#"name="q" value="tomat""#);
    assert_in_order(
        &response,
        &[
            &foods_list_head("2 foods"),
            &food_row(
                &food_href("tomat", tomat, 100),
                true,
                tomat,
                "Tomat",
                "18",
                "0.9",
                0,
            ),
            &food_row(
                &food_href("tomat", krossade, 100),
                false,
                krossade,
                "Tomater krossade",
                "24",
                "1.2",
                0,
            ),
        ],
    );
    assert_lacks(&response, "Gurka");
    assert_lacks(&response, "gammal");
    assert_eq!(food_rows(&response), 2);
}

#[tokio::test]
async fn foods_search_with_only_short_words_lists_every_food() {
    let db = database().await;
    insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    for uri in ["/foods?q=", "/foods?q=to+ma", "/foods?q=++"] {
        let response = get(app(&db), uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_contains(&response, &foods_list_head("All 2 foods, A–Ö"));
        assert_eq!(food_rows(&response), 2, "{uri}");
    }
}

#[tokio::test]
async fn foods_search_without_matches_says_so() {
    let db = database().await;
    insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;

    let response = get(app(&db), "/foods?q=%3Cb%3Ezzz").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        r#"<p class="empty-results">No foods match “&#60;b&#62;zzz”.</p>"#,
    );
    assert_lacks(&response, "<b>");
    assert_lacks(&response, "pick-list");
}

#[tokio::test]
async fn foods_page_without_foods_says_so() {
    let db = database().await;

    let response = get(app(&db), "/foods").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<p>0 foods</p>");
    assert_contains(
        &response,
        r#"<p class="empty-results">There are no foods yet.</p>"#,
    );
}

#[tokio::test]
async fn foods_page_shows_100_foods_and_a_link_to_more() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 250).await;

    let first = ids[0].get();
    let response = get(app(&db), "/foods").await;

    assert_eq!(food_rows(&response), 100);
    assert_contains(&response, &foods_list_head("All 250 foods, A–Ö"));
    assert_in_order(
        &response,
        &[
            &food_row(
                &food_href("", ids[0], 100),
                true,
                ids[0],
                "Mat 001",
                "100",
                "1.0",
                0,
            ),
            &food_row(
                &food_href("", ids[99], 100),
                false,
                ids[99],
                "Mat 100",
                "100",
                "1.0",
                0,
            ),
            &more_item(
                &format!("/foods?food={first}&shown=200"),
                &format!("/foods/list?food={first}&offset=100"),
                100,
                "250 foods",
            ),
            "</ul>",
        ],
    );
    assert_lacks(&response, "Mat 101");

    let response = get(app(&db), "/foods?shown=200").await;

    assert_eq!(food_rows(&response), 200);
    assert_in_order(
        &response,
        &[
            &food_row(
                &food_href("", ids[199], 200),
                false,
                ids[199],
                "Mat 200",
                "100",
                "1.0",
                0,
            ),
            &more_item(
                &format!("/foods?food={first}&shown=300"),
                &format!("/foods/list?food={first}&offset=200"),
                50,
                "250 foods",
            ),
        ],
    );
    assert_lacks(&response, "Mat 201");

    // A `shown` past the end shows every food.
    for shown in ["250", "1000"] {
        let response = get(app(&db), &format!("/foods?shown={shown}")).await;

        assert_eq!(food_rows(&response), 250, "{shown}");
        assert_lacks(&response, "more-button");
    }
}

#[tokio::test]
async fn foods_page_with_an_invalid_shown_shows_100_foods() {
    let db = database().await;
    let first = insert_numbered_foods(&db, 150).await[0].get();

    for shown in ["", "abc", "-1", "0", "1.5", "99999999999999999999999"] {
        let response = get(app(&db), &format!("/foods?shown={shown}")).await;

        assert_eq!(response.status, StatusCode::OK, "{shown}");
        assert_eq!(food_rows(&response), 100, "{shown}");
        assert_contains(
            &response,
            &more_item(
                &format!("/foods?food={first}&shown=200"),
                &format!("/foods/list?food={first}&offset=100"),
                50,
                "150 foods",
            ),
        );
    }
}

#[tokio::test]
async fn foods_list_offset_gives_the_next_rows_and_more_link() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 250).await;

    let response = get(app(&db), "/foods/list?offset=100").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_lacks(&response, "pick-head");
    assert_lacks(&response, "<ul");
    assert_eq!(food_rows(&response), 100);
    assert!(
        response.body.trim_start().starts_with(&food_row(
            &food_href("", ids[100], 200),
            false,
            ids[100],
            "Mat 101",
            "100",
            "1.0",
            0
        )),
        "{}",
        response.body
    );
    assert_in_order(
        &response,
        &[
            &food_row(
                &food_href("", ids[199], 200),
                false,
                ids[199],
                "Mat 200",
                "100",
                "1.0",
                0,
            ),
            &more_item(
                "/foods?shown=300",
                "/foods/list?offset=200",
                50,
                "250 foods",
            ),
        ],
    );

    let response = get(app(&db), "/foods/list?offset=200").await;

    assert_eq!(food_rows(&response), 50);
    assert_contains(
        &response,
        &food_row(
            &food_href("", ids[249], 300),
            false,
            ids[249],
            "Mat 250",
            "100",
            "1.0",
            0,
        ),
    );
    assert_lacks(&response, "more-button");

    for offset in ["250", "999"] {
        let response = get(app(&db), &format!("/foods/list?offset={offset}")).await;

        assert_eq!(response.status, StatusCode::OK, "{offset}");
        assert_eq!(response.body.trim(), "", "{offset}");
    }
}

#[tokio::test]
async fn foods_list_is_the_list_fragment_for_the_live_search() {
    let db = database().await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    let response = get(app(&db), "/foods/list?q=tomat").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_lacks(&response, "food-q");
    assert_in_order(
        &response,
        &[
            &foods_list_head("1 food"),
            r#"<ul class="pick-list">"#,
            &food_row(
                &food_href("tomat", tomat, 100),
                false,
                tomat,
                "Tomat",
                "18",
                "0.9",
                0,
            ),
            "</ul>",
        ],
    );
    assert_lacks(&response, "Gurka");

    for uri in [
        "/foods/list",
        "/foods/list?offset=abc",
        "/foods/list?offset=-1",
        "/foods/list?offset=99999999999999999999",
    ] {
        let response = get(app(&db), uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, &foods_list_head("All 2 foods, A–Ö"));
    }

    let response = get(app(&db), "/foods/list?q=zzz").await;

    assert_contains(
        &response,
        r#"<p class="empty-results">No foods match “zzz”.</p>"#,
    );
}

#[tokio::test]
async fn foods_list_without_an_offset_shows_the_first_shown_foods() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 250).await;

    let response = get(app(&db), "/foods/list?shown=200").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_eq!(food_rows(&response), 200);
    assert_in_order(
        &response,
        &[
            &foods_list_head("All 250 foods, A–Ö"),
            r#"<ul class="pick-list">"#,
            &food_row(
                &food_href("", ids[0], 200),
                false,
                ids[0],
                "Mat 001",
                "100",
                "1.0",
                0,
            ),
            &food_row(
                &food_href("", ids[199], 200),
                false,
                ids[199],
                "Mat 200",
                "100",
                "1.0",
                0,
            ),
            &more_item(
                "/foods?shown=300",
                "/foods/list?offset=200",
                50,
                "250 foods",
            ),
            "</ul>",
        ],
    );
    assert_lacks(&response, "Mat 201");
}

#[tokio::test]
async fn foods_search_counts_and_more_links_use_all_matches() {
    let db = database().await;
    let first = insert_numbered_foods(&db, 230).await[0].get();
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    let response = get(app(&db), "/foods?q=mat+00").await;

    // "00" is too short to search for, so every "Mat" food matches.
    assert_eq!(food_rows(&response), 100);
    assert_contains(&response, &foods_list_head("230 foods"));
    assert_contains(&response, "<p>231 foods</p>");
    assert_contains(
        &response,
        &more_item(
            &format!("/foods?q=mat+00&food={first}&shown=200"),
            &format!("/foods/list?q=mat+00&food={first}&offset=100"),
            100,
            "230 foods",
        ),
    );

    let response = get(app(&db), "/foods/list?q=mat+00&offset=200").await;

    assert_eq!(food_rows(&response), 30);
    assert_lacks(&response, "more-button");

    let response = get(app(&db), "/foods?q=mat&shown=200").await;

    assert_eq!(food_rows(&response), 200);
    assert_contains(
        &response,
        &more_item(
            &format!("/foods?q=mat&food={first}&shown=300"),
            &format!("/foods/list?q=mat&food={first}&offset=200"),
            30,
            "230 foods",
        ),
    );
}

#[tokio::test]
async fn foods_page_with_an_unreadable_query_lists_every_food() {
    let db = database().await;
    insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    for uri in ["/foods?q=tomat&q=gurka", "/foods/list?q=tomat&q=gurka"] {
        let response = get(app(&db), uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_contains(&response, &foods_list_head("All 2 foods, A–Ö"));
    }
}

/// Asserts that the foods page has the panel of `food`, open or closed on
/// phones.
#[track_caller]
pub(crate) fn assert_food_panel(response: &TestResponse, open: bool, food: FoodId) {
    let class = if open {
        "food-panel sheet open"
    } else {
        "food-panel sheet"
    };
    assert_in_order(
        response,
        &[
            &format!(r#"<article id="food-panel" class="{class}">"#),
            &format!(
                r#"<div class="food-panel-body" data-food="{}">"#,
                food.get()
            ),
            "</article>",
        ],
    );
    assert_eq!(response.body.matches("data-food=").count(), 1);
}

pub(crate) fn hidden_food_input(food: &str) -> String {
    format!(r#"<input type="hidden" name="food" value="{food}">"#)
}

pub(crate) fn replace_url(response: &TestResponse) -> Option<&str> {
    response
        .headers
        .get("hx-replace-url")
        .map(|value| value.to_str().unwrap())
}

#[tokio::test]
async fn foods_page_with_a_listed_food_shows_its_panel_open() {
    let db = database().await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    let gurka = insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    let response = get(app(&db), &format!("/foods?food={}", tomat.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_food_panel(&response, true, tomat);
    assert_contains(&response, "<h2>Tomat</h2>");
    assert_contains(&response, &hidden_food_input(&tomat.get().to_string()));
    assert_contains(
        &response,
        &food_row(
            &food_href("", tomat, 100),
            true,
            tomat,
            "Tomat",
            "18",
            "0.9",
            0,
        ),
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("", gurka, 100),
            false,
            gurka,
            "Gurka",
            "12",
            "0.6",
            0,
        ),
    );
    assert_eq!(response.body.matches(r#"aria-current="true""#).count(), 1);
    // The backdrop follows the sheet, for `.sheet.open ~ .sheet-backdrop`.
    assert_in_order(
        &response,
        &[
            r#"<article id="food-panel""#,
            r#"<div class="sheet-backdrop"></div>"#,
        ],
    );
}

#[tokio::test]
async fn foods_page_falls_back_to_the_first_food_with_the_sheet_closed() {
    let db = database().await;
    let gurka = insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    let removed = insert_food(&db, "Tomat gammal", [18.0, 0.9, 2.6, 0.2]).await;
    remove_food(&db, removed).await;

    for (uri, first) in [
        ("/foods".to_owned(), gurka),
        ("/foods?food=".to_owned(), gurka),
        ("/foods?food=abc".to_owned(), gurka),
        ("/foods?food=-1".to_owned(), gurka),
        ("/foods?food=99999".to_owned(), gurka),
        (format!("/foods?food={}", removed.get()), gurka),
        (format!("/foods?q=tomat&food={}", gurka.get()), tomat),
        (format!("/foods?q=tomat&food={}", removed.get()), tomat),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_food_panel(&response, false, first);
        assert_contains(&response, &hidden_food_input(&first.get().to_string()));
        assert_contains(&response, r#"aria-current="true""#);
        assert_eq!(
            response.body.matches(r#"aria-current="true""#).count(),
            1,
            "{uri}"
        );
        assert_lacks(&response, "sheet open");
    }
}

#[tokio::test]
async fn foods_page_panel_can_have_a_matching_food_past_the_shown_rows() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 150).await;

    let response = get(app(&db), &format!("/foods?food={}", ids[120].get())).await;

    assert_food_panel(&response, true, ids[120]);
    assert_eq!(food_rows(&response), 100);
    assert_lacks(&response, r#"aria-current="true""#);
    // "Show more" keeps the picked food, so its rows mark it.
    assert_contains(
        &response,
        &more_item(
            &format!("/foods?food={}&shown=200", ids[120].get()),
            &format!("/foods/list?food={}&offset=100", ids[120].get()),
            50,
            "150 foods",
        ),
    );
    let response = get(
        app(&db),
        &format!("/foods/list?food={}&offset=100", ids[120].get()),
    )
    .await;

    assert_contains(
        &response,
        &food_row(
            &food_href("", ids[120], 200),
            true,
            ids[120],
            "Mat 121",
            "100",
            "1.0",
            0,
        ),
    );
    assert_eq!(response.body.matches("aria-current").count(), 1);
    assert_eq!(replace_url(&response), None);
}

#[tokio::test]
async fn foods_page_without_results_asks_to_pick_a_food() {
    let db = database().await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;

    let response = get(app(&db), &format!("/foods?q=zzz&food={}", tomat.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        "<article id=\"food-panel\" class=\"food-panel sheet\">\n    \n    <p class=\"food-panel-empty\">Pick a food to see its values, units and recipes.</p>\n    \n  </article>",
    );
    assert_contains(&response, &hidden_food_input(""));
    assert_lacks(&response, "data-food");
    assert_lacks(&response, "sheet open");
}

#[tokio::test]
async fn foods_rows_link_to_the_page_with_the_query_food_and_shown() {
    let db = database().await;
    let ids = insert_numbered_foods(&db, 250).await;

    let response = get(
        app(&db),
        &format!("/foods?q=mat&food={}&shown=200", ids[5].get()),
    )
    .await;

    assert_contains(
        &response,
        &food_row(
            &food_href("mat", ids[0], 200),
            false,
            ids[0],
            "Mat 001",
            "100",
            "1.0",
            0,
        ),
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("mat", ids[5], 200),
            true,
            ids[5],
            "Mat 006",
            "100",
            "1.0",
            0,
        ),
    );
    assert_contains(
        &response,
        &more_item(
            &format!("/foods?q=mat&food={}&shown=300", ids[5].get()),
            &format!("/foods/list?q=mat&food={}&offset=200", ids[5].get()),
            50,
            "250 foods",
        ),
    );

    // Rows from "Show more" link to the page with those rows shown too.
    let response = get(
        app(&db),
        &format!("/foods/list?q=mat&food={}&offset=200", ids[5].get()),
    )
    .await;

    assert_contains(
        &response,
        &food_row(
            &food_href("mat", ids[200], 300),
            false,
            ids[200],
            "Mat 201",
            "100",
            "1.0",
            0,
        ),
    );
}

#[tokio::test]
async fn foods_list_replaces_the_url_and_marks_the_picked_food() {
    let db = database().await;
    let tomat = insert_food(&db, "Tomat", [18.0, 0.9, 2.6, 0.2]).await;
    let gurka = insert_food(&db, "Gurka", [12.0, 0.6, 2.0, 0.1]).await;

    let response = get(
        app(&db),
        &format!("/foods/list?q=tomat&food={}", tomat.get()),
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        replace_url(&response),
        Some(format!("/foods?q=tomat&food={}", tomat.get()).as_str())
    );
    assert_contains(
        &response,
        &food_row(
            &food_href("tomat", tomat, 100),
            true,
            tomat,
            "Tomat",
            "18",
            "0.9",
            0,
        ),
    );

    // The panel keeps a food that isn't in the list, so the URL keeps it
    // too, and no row is marked.
    let response = get(
        app(&db),
        &format!("/foods/list?q=tomat&food={}", gurka.get()),
    )
    .await;

    assert_eq!(
        replace_url(&response),
        Some(format!("/foods?q=tomat&food={}", gurka.get()).as_str())
    );
    assert_lacks(&response, "aria-current");
    assert_contains(
        &response,
        &food_row(
            &food_href("tomat", tomat, 100),
            false,
            tomat,
            "Tomat",
            "18",
            "0.9",
            0,
        ),
    );

    for (uri, url) in [
        ("/foods/list?q=tomat", "/foods?q=tomat"),
        ("/foods/list?q=tomat&food=", "/foods?q=tomat"),
        ("/foods/list?q=tomat&food=abc", "/foods?q=tomat"),
        ("/foods/list", "/foods"),
        (
            "/foods/list?q=r%C3%B6d+l%C3%B6k",
            "/foods?q=r%C3%B6d+l%C3%B6k",
        ),
    ] {
        let response = get(app(&db), uri).await;

        assert_eq!(replace_url(&response), Some(url), "{uri}");
        assert_lacks(&response, "aria-current");
    }
}

/// Adds a recipe with one ingredient matched to `food`.
pub(crate) async fn recipe_using(db: &SqlitePool, name: &str, food: FoodId) -> i64 {
    let mut draft = draft(name, 4);
    draft.ingredients = vec![ingredient(None, "1 st", Some((food, 50.0)))];
    create(db, &draft).await
}

#[tokio::test]
async fn food_panel_shows_values_units_recipes_and_credit() {
    let db = database().await;
    let food = insert_food(&db, "Krossade tomater", [24.0, 1.2, 3.5, 0.24]).await;
    sqlx::query("UPDATE food SET name_en = 'Crushed tomatoes', source_id = '1234' WHERE id = ?")
        .bind(food.get())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO food_source (source, version, content_hash, loaded_at)
         VALUES ('livsmedelsverket', '2026-09-15', 'hash', '2026-09-15T00:00:00Z')",
    )
    .execute(&db)
    .await
    .unwrap();
    add_unit(&db, food, "paket", 500.0).await;
    let pasta = recipe_using(&db, "Pasta", food).await;
    let arrabbiata = recipe_using(&db, "Arrabbiata", food).await;
    let archived = recipe_using(&db, "Gammal sås", food).await;
    recipe_db::archive_recipe(&db, RecipeId::new(archived))
        .await
        .unwrap();

    let response = get(app(&db), &format!("/foods/{}/panel", food.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_fragment(&response);
    assert_in_order(
        &response,
        &[
            &format!(
                r#"<div class="food-panel-body" data-food="{}">"#,
                food.get()
            ),
            r#"<div class="food-panel-top">"#,
            r#"<div class="sheet-handle" aria-hidden="true"></div>"#,
            r#"<button type="button" class="sheet-close" aria-label="Close">×</button>"#,
            "<h2>Krossade tomater</h2>",
            r#"<p class="name-en" lang="en">Crushed tomatoes</p>"#,
            "<li><strong>24</strong> kcal</li>",
            "<li><strong>1.2 g</strong> protein</li>",
            "<li><strong>5.0 g</strong> protein / 100 kcal</li>",
            r#"<span class="energy-bar" role="img" aria-label="Energy: 23 % protein, 67 % carbs, 10 % fat" title="Energy: 23 % protein, 67 % carbs, 10 % fat"><span class="e-protein" style="width: 22.9%"></span><span class="e-carbs" style="width: 66.8%"></span><span class="e-fat" style="width: 10.3%"></span></span>"#,
            r#"<span><i class="e-protein"></i>23 % protein</span>"#,
            r#"<span><i class="e-carbs"></i>67 % carbs</span>"#,
            r#"<span><i class="e-fat"></i>10 % fat</span>"#,
            "<thead><tr><th></th><th>100 g</th><th>1 paket (500 g)</th></tr></thead>",
            r#"<tr><th scope="row">Energy</th><td>24 kcal</td><td>120 kcal</td></tr>"#,
            r#"<tr><th scope="row">Protein</th><td>1.2 g</td><td>6.0 g</td></tr>"#,
            r#"<tr><th scope="row">Carbs</th><td>3.5 g</td><td>17.5 g</td></tr>"#,
            r#"<tr><th scope="row">Fat</th><td>0.2 g</td><td>1.2 g</td></tr>"#,
            "<li>1 paket <span>= 500 g</span></li>",
            &format!(r#"<a href="/foods/{}">Edit units</a>"#, food.get()),
            "<h3>In your recipes <small>(2)</small></h3>",
            &format!(r#"<li><a href="/recipes/{arrabbiata}">Arrabbiata</a></li>"#),
            &format!(r#"<li><a href="/recipes/{pasta}">Pasta</a></li>"#),
            r#"<p class="source">Source: <a href="https://www.livsmedelsverket.se/">Livsmedelsverket</a>, food no. 1234, version 2026-09-15 · <a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a></p>"#,
        ],
    );
    assert_lacks(&response, "Gammal sås");
    assert_lacks(&response, "Add a unit");

    // The page has the same panel.
    let page = get(app(&db), &format!("/foods?food={}", food.get())).await;

    assert_contains(&page, response.body.trim());
}

#[tokio::test]
async fn food_panel_leaves_out_what_the_food_doesnt_have() {
    let db = database().await;
    let food = insert_food(&db, "Vatten", [0.0, 0.0, 0.0, 0.0]).await;

    let response = get(app(&db), &format!("/foods/{}/panel", food.get())).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<h2>Vatten</h2>");
    assert_lacks(&response, "name-en");
    assert_contains(&response, "<li><strong>0</strong> kcal</li>");
    assert_lacks(&response, "protein / 100 kcal");
    assert_lacks(&response, "energy-bar");
    assert_lacks(&response, "energy-split");
    assert_contains(&response, "<thead><tr><th></th><th>100 g</th></tr></thead>");
    assert_contains(
        &response,
        r#"<p class="food-panel-note">No units yet. g, hg and kg work for every food.</p>"#,
    );
    assert_contains(
        &response,
        &format!(r#"<a href="/foods/{}">Add a unit</a>"#, food.get()),
    );
    assert_lacks(&response, "unit-chips");
    assert_contains(&response, "<h3>In your recipes</h3>");
    assert_contains(
        &response,
        r#"<p class="food-panel-note">Not used in any recipe.</p>"#,
    );
    // Without a loaded version, the credit leaves the version out.
    assert_contains(
        &response,
        r#"<p class="source">Source: <a href="https://www.livsmedelsverket.se/">Livsmedelsverket</a>, food no. Vatten · <a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a></p>"#,
    );
}

#[tokio::test]
async fn food_panel_escapes_names() {
    let db = database().await;
    let food = insert_food(&db, "<b>Mat</b>", [10.0, 1.0, 1.0, 1.0]).await;
    sqlx::query("UPDATE food SET name_en = '<i>Food</i>' WHERE id = ?")
        .bind(food.get())
        .execute(&db)
        .await
        .unwrap();
    add_unit(&db, food, "<u>st</u>", 50.0).await;

    let response = get(app(&db), &format!("/foods/{}/panel", food.get())).await;

    assert_contains(&response, "<h2>&#60;b&#62;Mat&#60;/b&#62;</h2>");
    assert_lacks(&response, "<b>");
    assert_lacks(&response, "<i>Food");
    assert_lacks(&response, "<u>");
}

#[tokio::test]
async fn food_panel_is_404_for_unknown_removed_or_malformed_foods() {
    let db = database().await;
    let removed = insert_food(&db, "Borttagen", [10.0, 1.0, 1.0, 1.0]).await;
    remove_food(&db, removed).await;

    for uri in [
        "/foods/99999/panel".to_owned(),
        "/foods/abc/panel".to_owned(),
        format!("/foods/{}/panel", removed.get()),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);

        let response = send(app(&db), htmx_request(&uri, None)).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_fragment(&response);
        assert_contains(&response, "There is nothing at this address.");
    }
}

#[tokio::test]
async fn foods_page_loads_the_script_with_the_panel_and_sheet_controls() {
    let db = database().await;
    let food = insert_food(&db, "Banan", [95.0, 1.1, 21.0, 0.3]).await;

    let response = get(app(&db), "/foods").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<head>",
            r#"<script src="/static/htmx.min.js" defer></script>"#,
            RECIPE_SCRIPT,
            "</head>",
            r#"<article id="food-panel" class="food-panel sheet">"#,
            &format!(
                r#"<div class="food-panel-body" data-food="{}">"#,
                food.get()
            ),
            r#"<div class="food-panel-top">"#,
            r#"<div class="sheet-handle" aria-hidden="true"></div>"#,
            r#"<button type="button" class="sheet-close" aria-label="Close">×</button>"#,
            "</article>",
            r#"<div class="sheet-backdrop"></div>"#,
        ],
    );
    assert_lacks(&response, "wake-lock");

    // Without foods the panel is still there, without a food, so the
    // script finds the page but has no row to mark.
    let db = database().await;
    let response = get(app(&db), "/foods").await;
    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, RECIPE_SCRIPT);
    assert_contains(
        &response,
        r#"<article id="food-panel" class="food-panel sheet">"#,
    );
    assert_lacks(&response, "data-food");
}
