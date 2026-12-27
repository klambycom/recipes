//! URL import: the import form, parsing pages from a local test server,
//! and the notice for a page that was already imported.

use axum::Router;
use axum::http::{HeaderMap, StatusCode, header};
use recipe_db::SqlitePool;
use recipe_domain::recipe::{RecipeId, SourceUrl, Times};

use crate::support::{
    TestResponse, app, assert_contains, assert_full_page, assert_in_order, assert_lacks,
    capture_logs, create, database, draft, get, header, post_form, take_logs,
};

/// A hand-written page shaped like a recipe site: a `@graph` with a
/// `Recipe` whose texts look like the form format.
const RECIPE_PAGE: &str = r#"<!DOCTYPE html>
<html lang="sv"><head><title>Testgryta</title>
<script type="application/ld+json">{
  "@context": "https://schema.org",
  "@graph": [
    {"@type": "WebSite", "name": "Exempelköket"},
    {
      "@type": "Recipe",
      "name": "Testgryta med r&ouml;dbetor",
      "description": "En enkel gryta.",
      "recipeYield": "4 portioner",
      "prepTime": "PT15M",
      "cookTime": "PT1H",
      "totalTime": "PT1H15M",
      "recipeIngredient": ["- 2 st rödbetor", "1 dl grädde &amp; salt"],
      "recipeInstructions": [
        {"@type": "HowToStep", "text": "1. Skala rödbetorna."},
        {"@type": "HowToSection", "name": "Grytan", "itemListElement": [
          {"@type": "HowToStep", "text": "2. Koka i 20 min."},
          {"@type": "HowToStep", "text": "• Smaka av."}
        ]},
        {"@type": "HowToSection", "name": "Servering", "itemListElement": ["Toppa med grädde."]},
        {"@type": "HowToStep", "text": "Servera."}
      ]
    }
  ]
}</script>
</head><body><h1>Testgryta</h1></body></html>"#;

const NO_YIELD_PAGE: &str = r#"<html><head>
<script type="application/ld+json">{"@type": "Recipe", "name": "Utan portioner"}</script>
</head><body></body></html>"#;

const NO_RECIPE_PAGE: &str = r#"<html><head>
<script type="application/ld+json">{"@type": "WebSite", "name": "Exempelköket"}</script>
</head><body><p>Ingen recept här.</p></body></html>"#;

/// A page shaped like a recipe site's category page: an `ItemList` of
/// recipe links and no `Recipe`.
const RECIPE_LIST_PAGE: &str = r#"<html><head>
<script type="application/ld+json">[
  {"@type": "Corporation", "name": "Exempelköket"},
  {"@type": "ItemList", "itemListElement": [
    {"@type": "ListItem", "position": 1, "url": "https://example.com/recept/kottbullar"},
    {"@type": "ListItem", "position": 2, "url": "https://example.com/recept/pannkakor"}
  ]},
  {"@type": "Article", "headline": "Köttbullar"}
]</script>
</head><body><p>Många recept här.</p></body></html>"#;

/// A recipe page named after the `User-Agent` the request came with.
async fn user_agent_page(headers: HeaderMap) -> impl axum::response::IntoResponse {
    let user_agent = headers
        .get(header::USER_AGENT)
        .map_or_else(String::new, |value| {
            String::from_utf8_lossy(value.as_bytes()).into_owned()
        });
    let recipe = serde_json::json!({ "@type": "Recipe", "name": user_agent }).to_string();
    (
        [(header::CONTENT_TYPE, "text/html")],
        format!(r#"<script type="application/ld+json">{recipe}</script>"#),
    )
}

/// Serves the fixture pages on a free port of `127.0.0.1` until the test
/// ends, and returns the base URL. Any other path is a 404. The import runs
/// `fetch` in `spawn_blocking`, so the test runtime is free to serve it.
async fn serve_pages() -> String {
    let html = |page: &'static str| {
        axum::routing::get(move || async move { ([(header::CONTENT_TYPE, "text/html")], page) })
    };
    let pages = Router::new()
        .route("/recipe", html(RECIPE_PAGE))
        .route("/no-yield", html(NO_YIELD_PAGE))
        .route("/no-recipe", html(NO_RECIPE_PAGE))
        .route("/recipe-list", html(RECIPE_LIST_PAGE))
        .route(
            "/forbidden",
            axum::routing::get(|| async { StatusCode::FORBIDDEN }),
        )
        .route("/user-agent", axum::routing::get(user_agent_page));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, pages).await.unwrap() });
    format!("http://{address}")
}

/// Unescapes askama's HTML escaping.
fn unescape(text: &str) -> String {
    text.replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&#60;", "<")
        .replace("&#62;", ">")
        .replace("&#38;", "&")
}

/// The value of the form input `name`, as a browser would post it.
#[track_caller]
fn input_value(response: &TestResponse, name: &str) -> String {
    let start = response
        .body
        .find(&format!(r#"name="{name}""#))
        .unwrap_or_else(|| panic!("missing input {name}"));
    let rest = &response.body[start..];
    let rest = &rest[rest.find(r#"value=""#).unwrap() + r#"value=""#.len()..];
    unescape(&rest[..rest.find('"').unwrap()])
}

/// The text of the textarea `name`, without the newline after the opening
/// tag, as a browser would post it.
#[track_caller]
fn textarea_value(response: &TestResponse, name: &str) -> String {
    let start = response
        .body
        .find(&format!(r#"<textarea id="{name}""#))
        .unwrap_or_else(|| panic!("missing textarea {name}"));
    let rest = &response.body[start..];
    let rest = &rest[rest.find(">\n").unwrap() + 2..];
    unescape(&rest[..rest.find("</textarea>").unwrap()])
}

#[tokio::test]
async fn recipe_list_links_to_the_import() {
    let db = database().await;

    let response = get(app(&db), "/recipes").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(
        &response,
        r#"<a href="/recipes/import" role="button" class="secondary">Import from URL</a>"#,
    );
}

#[tokio::test]
async fn import_form_has_a_url_field() {
    let db = database().await;

    let response = get(app(&db), "/recipes/import").await;

    assert_eq!(response.status, StatusCode::OK);
    assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
    assert_full_page(&response);
    assert_contains(&response, "<title>Import recipe – Recipe app</title>");
    assert_contains(
        &response,
        r#"<form method="post" action="/recipes/import">"#,
    );
    assert_contains(
        &response,
        r#"<input id="url" name="url" type="url" value="" required>"#,
    );
    assert_contains(&response, r#"<button type="submit">Import</button>"#);
    assert_lacks(&response, "role=\"alert\"");
}

#[tokio::test]
async fn importing_a_page_fills_in_the_new_recipe_form() {
    let db = database().await;
    let url = format!("{}/recipe", serve_pages().await);

    let response = post_form(
        app(&db),
        "/recipes/import",
        &[("url", &format!("  {url} "))],
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_contains(&response, "<h1>New recipe</h1>");
    assert_contains(&response, r#"<form method="post" action="/recipes">"#);
    assert_lacks(&response, "aria-invalid");
    assert_lacks(&response, "wasn't saved");
    assert_eq!(input_value(&response, "name"), "Testgryta med rödbetor");
    assert_eq!(textarea_value(&response, "description"), "En enkel gryta.");
    assert_eq!(input_value(&response, "servings"), "4");
    assert_eq!(input_value(&response, "source_url"), url);
    assert_eq!(input_value(&response, "prep_minutes"), "15");
    assert_eq!(input_value(&response, "cook_minutes"), "60");
    assert_eq!(input_value(&response, "total_minutes"), "75");
    assert_contains(
        &response,
        "- 2 st rödbetor\n1 dl grädde &#38; salt</textarea>",
    );
    assert_eq!(
        textarea_value(&response, "steps"),
        "1. Skala rödbetorna.\n# Grytan\n2. Koka i 20 min.\n• Smaka av.\n\
         # Servering\nToppa med grädde.\n#\nServera."
    );
    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 0);
}

#[tokio::test]
async fn an_imported_recipe_without_a_yield_leaves_servings_empty() {
    let db = database().await;
    let url = format!("{}/no-yield", serve_pages().await);

    let response = post_form(app(&db), "/recipes/import", &[("url", &url)]).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(input_value(&response, "name"), "Utan portioner");
    assert_eq!(input_value(&response, "servings"), "");
    assert_eq!(input_value(&response, "prep_minutes"), "");
    assert_eq!(textarea_value(&response, "ingredients"), "");
    assert_eq!(textarea_value(&response, "steps"), "");
}

#[tokio::test]
async fn the_import_fetches_the_page_as_curl() {
    let db = database().await;
    let url = format!("{}/user-agent", serve_pages().await);

    let response = post_form(app(&db), "/recipes/import", &[("url", &url)]).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(input_value(&response, "name"), "curl/8.7.1");
}

#[tokio::test]
async fn a_saved_import_has_the_steps_and_sections_of_the_page() {
    let db = database().await;
    let url = format!("{}/recipe", serve_pages().await);
    let imported = post_form(app(&db), "/recipes/import", &[("url", &url)]).await;
    assert_eq!(imported.status, StatusCode::OK);

    let fields: Vec<(&str, String)> = [
        "name",
        "servings",
        "source_url",
        "prep_minutes",
        "cook_minutes",
        "total_minutes",
    ]
    .into_iter()
    .map(|name| (name, input_value(&imported, name)))
    .chain(
        ["description", "ingredients", "steps"]
            .into_iter()
            .map(|name| (name, textarea_value(&imported, name))),
    )
    .collect();
    let fields: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let response = post_form(app(&db), "/recipes", &fields).await;

    assert_eq!(response.status, StatusCode::SEE_OTHER, "{}", response.body);
    let recipes = recipe_db::list_recipes(&db).await.unwrap();
    assert_eq!(recipes.len(), 1);
    let recipe = recipe_db::get_recipe(&db, recipes[0].summary.id)
        .await
        .unwrap()
        .unwrap()
        .recipe;
    assert_eq!(recipe.name.as_str(), "Testgryta med rödbetor");
    assert_eq!(recipe.description.unwrap().as_str(), "En enkel gryta.");
    assert_eq!(recipe.servings.get(), 4);
    assert_eq!(recipe.source_url.unwrap().as_str(), url);
    assert_eq!(
        recipe.times,
        Times::new(Some(15), Some(60), Some(75)).unwrap()
    );
    let ingredients: Vec<_> = recipe
        .ingredients
        .iter()
        .map(|i| (i.section(), i.text()))
        .collect();
    assert_eq!(
        ingredients,
        [(None, "2 st rödbetor"), (None, "1 dl grädde & salt")]
    );
    let steps: Vec<_> = recipe
        .steps
        .iter()
        .map(|s| (s.section(), s.text()))
        .collect();
    assert_eq!(
        steps,
        [
            (None, "Skala rödbetorna."),
            (Some("Grytan"), "Koka i 20 min."),
            (Some("Grytan"), "Smaka av."),
            (Some("Servering"), "Toppa med grädde."),
            (None, "Servera."),
        ]
    );
}

#[tokio::test]
async fn a_failed_import_shows_the_form_again_with_the_url_and_a_message() {
    let db = database().await;
    let base = serve_pages().await;
    // A port that nothing listens on.
    let closed = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}/recipe", listener.local_addr().unwrap())
    };
    let cases = [
        (
            "inte en url".to_owned(),
            "Enter a valid http:// or https:// URL.",
        ),
        (
            "ftp://example.com/recept".to_owned(),
            "Enter a valid http:// or https:// URL.",
        ),
        (String::new(), "Enter a valid http:// or https:// URL."),
        (
            "http://".to_owned(),
            "Enter a valid http:// or https:// URL.",
        ),
        (
            format!("{base}/missing"),
            "The page couldn't be fetched: the site answered with status 404.",
        ),
        (
            closed,
            "The page couldn't be fetched. Check the URL and try again.",
        ),
        (
            format!("{base}/forbidden"),
            "The site blocks automatic import. Enter the recipe by hand instead.",
        ),
        (
            format!("{base}/no-recipe"),
            "No recipe found on that page. Some sites add their recipes with JavaScript, \
             which the import can't read.",
        ),
        (
            format!("{base}/recipe-list"),
            "That page lists several recipes. Open one of them and import its address.",
        ),
        (
            "http://10.0.0.1/recipe".to_owned(),
            "That address is on a private network and can't be imported from.",
        ),
    ];

    for (url, message) in cases {
        capture_logs();

        let response = post_form(app(&db), "/recipes/import", &[("url", &url)]).await;

        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{url}");
        assert!(header(&response, &header::CONTENT_TYPE).starts_with("text/html"));
        assert_full_page(&response);
        assert_contains(&response, "<h1>Import recipe</h1>");
        assert_contains(
            &response,
            &format!(
                r#"name="url" type="url" value="{url}" required aria-invalid="true" aria-describedby="url-error">"#
            ),
        );
        assert_contains(
            &response,
            &format!(
                r#"<small id="url-error" role="alert">{}</small>"#,
                message.replace('\'', "&#39;")
            ),
        );
        let logs = take_logs();
        assert!(logs.contains("WARN"), "{url}: {logs}");
        assert!(logs.contains("recipe import failed"), "{url}: {logs}");
        assert!(logs.contains(&format!("url={url:?}")), "{url}: {logs}");
        if url.starts_with("http://10.0.0.1/") {
            // The address from the error, not just the one in the URL.
            assert!(
                logs.contains("the address 10.0.0.1 is not a public address"),
                "{url}: {logs}"
            );
        }
    }
    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 0);
}

/// Stores a recipe named `name` with the source URL `url` and returns its id.
async fn create_with_source(db: &SqlitePool, name: &str, url: &str) -> i64 {
    let mut draft = draft(name, 2);
    draft.source_url = Some(SourceUrl::new(url).unwrap());
    create(db, &draft).await
}

/// The source URL of the fixture recipe page, written differently but with
/// the same comparison key.
fn variant_of_recipe_url(base: &str) -> String {
    let address = base.strip_prefix("http://").unwrap();
    format!("HTTP://{address}/recipe/?utm_source=x#top")
}

#[tokio::test]
async fn importing_a_page_already_imported_shows_a_notice_with_links() {
    let db = database().await;
    let base = serve_pages().await;
    let id = create_with_source(&db, "Rödbetsgryta", &variant_of_recipe_url(&base)).await;

    let response = post_form(
        app(&db),
        "/recipes/import",
        &[("url", &format!("{base}/recipe"))],
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>New recipe</h1>",
            r#"<div class="duplicate-notice" role="status">"#,
            "<p>You've already imported this page:</p>",
            &format!(r#"<li><a href="/recipes/{id}">Rödbetsgryta</a></li>"#),
            r#"<form method="post" action="/recipes">"#,
        ],
    );
    assert_lacks(&response, "(archived)");
    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_duplicate_notice_marks_archived_recipes() {
    let db = database().await;
    let base = serve_pages().await;
    let active = create_with_source(&db, "Rödbetsgryta", &variant_of_recipe_url(&base)).await;
    let archived = create_with_source(&db, "Gammal gryta", &format!("{base}/recipe")).await;
    recipe_db::archive_recipe(&db, RecipeId::new(archived))
        .await
        .unwrap();

    let response = post_form(
        app(&db),
        "/recipes/import",
        &[("url", &format!("{base}/recipe"))],
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            r#"<div class="duplicate-notice" role="status">"#,
            &format!(r#"<li><a href="/recipes/{archived}">Gammal gryta</a> (archived)</li>"#),
            &format!(r#"<li><a href="/recipes/{active}">Rödbetsgryta</a></li>"#),
        ],
    );
}

#[tokio::test]
async fn importing_a_new_page_shows_no_duplicate_notice() {
    let db = database().await;
    let base = serve_pages().await;
    create_with_source(&db, "Annan gryta", &format!("{base}/no-yield")).await;
    create(&db, &draft("Utan källa", 2)).await;

    let response = post_form(
        app(&db),
        "/recipes/import",
        &[("url", &format!("{base}/recipe"))],
    )
    .await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<h1>New recipe</h1>");
    assert_lacks(&response, "duplicate-notice");
}

#[tokio::test]
async fn new_recipe_form_shows_no_duplicate_notice() {
    let db = database().await;
    let base = serve_pages().await;
    create_with_source(&db, "Rödbetsgryta", &format!("{base}/recipe")).await;

    let response = get(app(&db), "/recipes/new").await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, "<h1>New recipe</h1>");
    assert_lacks(&response, "duplicate-notice");
}

#[tokio::test]
async fn a_failed_save_of_an_imported_url_shows_no_duplicate_notice() {
    let db = database().await;
    let base = serve_pages().await;
    let url = format!("{base}/recipe");
    create_with_source(&db, "Rödbetsgryta", &url).await;

    let response = post_form(
        app(&db),
        "/recipes",
        &[
            ("name", ""),
            ("description", ""),
            ("servings", "4"),
            ("source_url", &url),
            ("prep_minutes", ""),
            ("cook_minutes", ""),
            ("total_minutes", ""),
            ("ingredients", ""),
            ("steps", ""),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_contains(&response, "wasn't saved");
    assert_eq!(input_value(&response, "source_url"), url);
    assert_lacks(&response, "duplicate-notice");
    assert_eq!(recipe_db::list_recipes(&db).await.unwrap().len(), 1);
}
