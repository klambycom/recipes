//! Recipe images: the recipe page layout with an image, the image and
//! thumbnail routes, upload and remove, the image page and the body limits.

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use recipe_db::SqlitePool;
use recipe_domain::recipe::RecipeId;

use crate::recipes::ARCHIVED_NOTICE;
use crate::support::{
    TestResponse, app, assert_contains, assert_full_page, assert_in_order, assert_lacks, create,
    database, draft, get, get_image, header, ingredient, post_form, send,
};

pub(crate) fn image_menu_item(id: i64, label: &str) -> String {
    format!(r#"<li><a href="/recipes/{id}/image/edit">{label}</a></li>"#)
}

/// A recipe's image URL with the given hash.
fn image_src(id: i64, hash: &str) -> String {
    format!("/recipes/{id}/image?v={hash}")
}

fn image_figure(id: i64, hash: &str, width: u32, height: u32) -> String {
    format!(
        r#"<figure class="recipe-image">
      <img src="{}" alt="" width="{width}" height="{height}">
    </figure>"#,
        image_src(id, hash)
    )
}

const IMAGE_LAYOUT: &str = r#"<div class="recipe-layout has-image">"#;
const PLAIN_LAYOUT: &str = r#"<div class="recipe-layout">"#;

/// Bytes that stand in for a JPEG; the image route serves whatever is
/// stored. Not valid UTF-8, like a real JPEG.
pub(crate) const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0 not really a jpeg \xFF\xD9";
pub(crate) const HASH: &str = "0123456789abcdef";

pub(crate) async fn set_image(db: &SqlitePool, id: i64, jpeg: &[u8], size: (u32, u32), hash: &str) {
    recipe_db::set_recipe_image(db, RecipeId::new(id), jpeg, size.0, size.1, hash)
        .await
        .unwrap();
}

const IMMUTABLE: &str = "private, max-age=31536000, immutable";

#[tokio::test]
async fn recipe_page_with_an_image_uses_the_image_layout() {
    let db = database().await;
    let mut draft = draft("Pasta", 4);
    draft.ingredients = vec![ingredient(None, "400 g pasta", None)];
    let id = create(&db, &draft).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    for uri in [
        format!("/recipes/{id}"),
        format!("/recipes/{id}?servings=2"),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_in_order(
            &response,
            &[
                IMAGE_LAYOUT,
                // The head stays first, so screen readers and the Tab key
                // reach the name and the menu before the image.
                r#"<header class="recipe-head">"#,
                "<h1>Pasta</h1>",
                &image_menu_item(id, "Change image"),
                "</header>",
                r#"<div class="recipe-col recipe-col-left">"#,
                &image_figure(id, HASH, 1200, 900),
                r#"<section id="recipe-ingredients" class="recipe-ingredients">"#,
                r#"<section class="recipe-steps">"#,
            ],
        );
        assert_lacks(&response, PLAIN_LAYOUT);
        assert_lacks(&response, "Add image");
        assert_eq!(response.body.matches("<img ").count(), 1, "{uri}");
    }
}

#[tokio::test]
async fn recipe_page_without_an_image_uses_the_plain_layout() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_contains(&response, PLAIN_LAYOUT);
    assert_contains(&response, &image_menu_item(id, "Add image"));
    for absent in [
        "has-image",
        "recipe-image",
        "<img ",
        "/image?v=",
        "Change image",
    ] {
        assert_lacks(&response, absent);
    }
}

#[tokio::test]
async fn archived_recipe_page_shows_its_image_and_change_image() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();
    set_image(&db, id, JPEG, (800, 600), HASH).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            ARCHIVED_NOTICE,
            IMAGE_LAYOUT,
            &image_menu_item(id, "Change image"),
            &image_figure(id, HASH, 800, 600),
        ],
    );
    let image = get_image(app(&db), &image_src(id, HASH), None).await;
    assert_eq!(image.status, StatusCode::OK);
    assert_eq!(image.body, JPEG);
}

#[tokio::test]
async fn recipe_page_follows_a_new_or_removed_image() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;
    let replaced = "fedcba9876543210";
    set_image(&db, id, b"\xFF\xD8 other", (900, 1200), replaced).await;

    let response = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&response, &image_figure(id, replaced, 900, 1200));
    assert_lacks(&response, &image_src(id, HASH));

    recipe_db::remove_recipe_image(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&response, PLAIN_LAYOUT);
    assert_contains(&response, &image_menu_item(id, "Add image"));
    assert_lacks(&response, "<img ");
    let image = get_image(app(&db), &image_src(id, replaced), None).await;
    assert_eq!(image.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn image_with_the_current_hash_is_cached_for_a_year() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    let response = get_image(app(&db), &image_src(id, HASH), None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CONTENT_TYPE), "image/jpeg");
    assert_eq!(response.header(&header::CACHE_CONTROL), IMMUTABLE);
    assert_eq!(response.header(&header::ETAG), format!("\"{HASH}\""));
    assert_eq!(response.body, JPEG);
}

#[tokio::test]
async fn image_without_or_with_another_hash_is_revalidated() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    for uri in [
        format!("/recipes/{id}/image"),
        image_src(id, "fedcba9876543210"),
        image_src(id, ""),
        image_src(id, "0123456789ABCDEF"),
        format!("/recipes/{id}/image?v={HASH}&v={HASH}"),
        format!("/recipes/{id}/image?w={HASH}"),
    ] {
        let response = get_image(app(&db), &uri, None).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_eq!(response.header(&header::CONTENT_TYPE), "image/jpeg");
        assert_eq!(response.header(&header::CACHE_CONTROL), "no-cache", "{uri}");
        assert_eq!(response.header(&header::ETAG), format!("\"{HASH}\""));
        assert_eq!(response.body, JPEG, "{uri}");
    }
}

#[tokio::test]
async fn image_matching_if_none_match_is_not_modified() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;
    let etag = format!("\"{HASH}\"");

    for (uri, cache_control) in [
        (image_src(id, HASH), IMMUTABLE),
        (format!("/recipes/{id}/image"), "no-cache"),
    ] {
        for if_none_match in [etag.clone(), format!("W/{etag}"), format!("\"x\", {etag}")] {
            let response = get_image(app(&db), &uri, Some(&if_none_match)).await;

            assert_eq!(response.status, StatusCode::NOT_MODIFIED, "{if_none_match}");
            assert_eq!(response.header(&header::ETAG), etag);
            assert_eq!(response.header(&header::CACHE_CONTROL), cache_control);
            assert_eq!(response.body, b"");
        }
    }

    let response = get_image(app(&db), &image_src(id, HASH), Some("\"fedcba9876543210\"")).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body, JPEG);
}

#[tokio::test]
async fn image_with_a_hash_that_isnt_a_header_value_has_no_etag() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), "0123\nabcd").await;

    for if_none_match in [None, Some("*")] {
        let response = get_image(app(&db), &format!("/recipes/{id}/image"), if_none_match).await;

        assert_eq!(response.status, StatusCode::OK, "{if_none_match:?}");
        assert!(
            !response.headers.contains_key(header::ETAG),
            "{if_none_match:?}"
        );
        assert_eq!(response.header(&header::CACHE_CONTROL), "no-cache");
        assert_eq!(response.body, JPEG);
    }
}

#[tokio::test]
async fn image_of_a_missing_recipe_or_image_is_404() {
    let db = database().await;
    let without = create(&db, &draft("Utan bild", 4)).await;
    let with = create(&db, &draft("Med bild", 4)).await;
    set_image(&db, with, JPEG, (1200, 900), HASH).await;

    for uri in [
        format!("/recipes/{without}/image"),
        image_src(without, HASH),
        image_src(999, HASH),
        format!("/recipes/0{with}/image"),
        format!("/recipes/+{with}/image"),
        "/recipes/abc/image".to_owned(),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
    }
}

/// A recipe's thumbnail URL with the given `v`.
pub(crate) fn thumbnail_src(id: i64, v: &str) -> String {
    format!("/recipes/{id}/thumbnail?v={v}")
}

/// The `v` of the current thumbnail of an image with [`HASH`].
pub(crate) const THUMBNAIL_V: &str = "0123456789abcdef-1";
const THUMBNAIL_ETAG: &str = "\"0123456789abcdef-thumb1\"";

/// Checks that the body is a JPEG of the given size.
#[track_caller]
fn assert_jpeg_of_size(body: &[u8], width: u32, height: u32) {
    assert_eq!(image::guess_format(body).unwrap(), image::ImageFormat::Jpeg);
    let decoded = image::load_from_memory(body).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (width, height));
}

#[tokio::test]
async fn thumbnail_with_the_current_version_is_cached_for_a_year() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(
        &db,
        id,
        &test_jpeg(1200, 600, [200, 40, 40]),
        (1200, 600),
        HASH,
    )
    .await;

    let response = get_image(app(&db), &thumbnail_src(id, THUMBNAIL_V), None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CONTENT_TYPE), "image/jpeg");
    assert_eq!(response.header(&header::CACHE_CONTROL), IMMUTABLE);
    assert_eq!(response.header(&header::ETAG), THUMBNAIL_ETAG);
    assert_jpeg_of_size(&response.body, 360, 270);
}

#[tokio::test]
async fn thumbnail_without_or_with_another_version_is_revalidated() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(
        &db,
        id,
        &test_jpeg(900, 1200, [40, 40, 200]),
        (900, 1200),
        HASH,
    )
    .await;

    for uri in [
        format!("/recipes/{id}/thumbnail"),
        // The full image's `v`, without the thumbnail version.
        thumbnail_src(id, HASH),
        thumbnail_src(id, "0123456789abcdef-2"),
        thumbnail_src(id, "fedcba9876543210-1"),
        thumbnail_src(id, ""),
        format!("/recipes/{id}/thumbnail?v={THUMBNAIL_V}&v={THUMBNAIL_V}"),
        format!("/recipes/{id}/thumbnail?w={THUMBNAIL_V}"),
    ] {
        let response = get_image(app(&db), &uri, None).await;

        assert_eq!(response.status, StatusCode::OK, "{uri}");
        assert_eq!(response.header(&header::CONTENT_TYPE), "image/jpeg");
        assert_eq!(response.header(&header::CACHE_CONTROL), "no-cache", "{uri}");
        assert_eq!(response.header(&header::ETAG), THUMBNAIL_ETAG);
        assert_jpeg_of_size(&response.body, 360, 270);
    }
}

#[tokio::test]
async fn thumbnail_matching_if_none_match_is_not_modified_without_resizing() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    // Bytes that can't be resized: a resize before the check would give a
    // 500 instead of the 304.
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    for (uri, cache_control) in [
        (thumbnail_src(id, THUMBNAIL_V), IMMUTABLE),
        (format!("/recipes/{id}/thumbnail"), "no-cache"),
    ] {
        for if_none_match in [
            THUMBNAIL_ETAG.to_owned(),
            format!("W/{THUMBNAIL_ETAG}"),
            format!("\"x\", {THUMBNAIL_ETAG}"),
        ] {
            let response = get_image(app(&db), &uri, Some(&if_none_match)).await;

            assert_eq!(response.status, StatusCode::NOT_MODIFIED, "{if_none_match}");
            assert_eq!(response.header(&header::ETAG), THUMBNAIL_ETAG);
            assert_eq!(response.header(&header::CACHE_CONTROL), cache_control);
            assert_eq!(response.body, b"");
        }
    }
}

#[tokio::test]
async fn thumbnail_and_image_etags_differ() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(
        &db,
        id,
        &test_jpeg(800, 600, [40, 200, 40]),
        (800, 600),
        HASH,
    )
    .await;

    let response = get_image(
        app(&db),
        &thumbnail_src(id, THUMBNAIL_V),
        Some(&format!("\"{HASH}\"")),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_jpeg_of_size(&response.body, 360, 270);

    let response = get_image(app(&db), &image_src(id, HASH), Some(THUMBNAIL_ETAG)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::ETAG), format!("\"{HASH}\""));
}

#[tokio::test]
async fn thumbnail_of_an_archived_recipe_is_served() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();
    set_image(
        &db,
        id,
        &test_jpeg(800, 600, [40, 200, 40]),
        (800, 600),
        HASH,
    )
    .await;

    let response = get_image(app(&db), &thumbnail_src(id, THUMBNAIL_V), None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CACHE_CONTROL), IMMUTABLE);
    assert_jpeg_of_size(&response.body, 360, 270);
}

#[tokio::test]
async fn thumbnail_follows_a_new_or_removed_image() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(
        &db,
        id,
        &test_jpeg(800, 600, [40, 200, 40]),
        (800, 600),
        HASH,
    )
    .await;
    let replaced = "fedcba9876543210";
    set_image(
        &db,
        id,
        &test_jpeg(200, 100, [200, 40, 40]),
        (200, 100),
        replaced,
    )
    .await;

    // An old `v` gets the current thumbnail, revalidated.
    let response = get_image(app(&db), &thumbnail_src(id, THUMBNAIL_V), None).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.header(&header::CACHE_CONTROL), "no-cache");
    assert_eq!(
        response.header(&header::ETAG),
        format!("\"{replaced}-thumb1\"")
    );
    // A crop smaller than the thumbnail isn't enlarged.
    assert_jpeg_of_size(&response.body, 133, 100);

    recipe_db::remove_recipe_image(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = get(app(&db), &thumbnail_src(id, &format!("{replaced}-1"))).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn thumbnail_of_a_missing_recipe_or_image_is_404() {
    let db = database().await;
    let without = create(&db, &draft("Utan bild", 4)).await;
    let with = create(&db, &draft("Med bild", 4)).await;
    set_image(
        &db,
        with,
        &test_jpeg(800, 600, [40, 200, 40]),
        (800, 600),
        HASH,
    )
    .await;

    for uri in [
        format!("/recipes/{without}/thumbnail"),
        thumbnail_src(without, THUMBNAIL_V),
        thumbnail_src(999, THUMBNAIL_V),
        format!("/recipes/0{with}/thumbnail"),
        format!("/recipes/+{with}/thumbnail"),
        "/recipes/abc/thumbnail".to_owned(),
    ] {
        let response = get(app(&db), &uri).await;

        assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
        assert_full_page(&response);
    }
}

#[tokio::test]
async fn thumbnail_of_bytes_that_dont_decode_is_500() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    let response = get(app(&db), &thumbnail_src(id, THUMBNAIL_V)).await;

    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_full_page(&response);
}

const BOUNDARY: &str = "----recipe-app-test-boundary";

/// One part of a `multipart/form-data` body: the field name, the file name
/// (`None` for a plain field) and the content.
type Part<'a> = (&'a str, Option<&'a str>, &'a [u8]);

/// Builds a `multipart/form-data` body by hand, like a browser sends it.
fn multipart_body(parts: &[Part<'_>]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, file_name, content) in parts {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        match file_name {
            Some(file_name) => body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file_name}\"\r\n\
                     Content-Type: application/octet-stream\r\n\r\n"
                )
                .as_bytes(),
            ),
            None => body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
            ),
        }
        body.extend_from_slice(content);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    body
}

async fn post_multipart(app: Router, uri: &str, parts: &[Part<'_>]) -> TestResponse {
    let request = Request::post(uri)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(multipart_body(parts)))
        .unwrap();
    send(app, request).await
}

/// Uploads the bytes as the image of recipe `id`, as `photo.jpg`.
async fn upload_image(db: &SqlitePool, id: i64, bytes: &[u8]) -> TestResponse {
    post_multipart(
        app(db),
        &format!("/recipes/{id}/image"),
        &[("image", Some("photo.jpg"), bytes)],
    )
    .await
}

/// A one-colour JPEG made in the test.
fn test_jpeg(width: u32, height: u32, colour: [u8; 3]) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb(colour));
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode_image(&image)
        .unwrap();
    bytes
}

/// The hash in the image URL on the recipe page, checked to be 16 lowercase
/// hex digits.
#[track_caller]
fn shown_hash(response: &TestResponse, id: i64) -> String {
    let prefix = format!(r#"<img src="/recipes/{id}/image?v="#);
    let Some(at) = response.body.find(&prefix) else {
        panic!("missing {prefix:?} in:\n{}", response.body);
    };
    let rest = &response.body[at + prefix.len()..];
    let hash = &rest[..rest.find('"').unwrap()];
    assert_eq!(hash.len(), 16, "{hash}");
    assert!(
        hash.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{hash}"
    );
    hash.to_owned()
}

#[track_caller]
fn assert_redirects_to_recipe(response: &TestResponse, id: i64) {
    assert_eq!(response.status, StatusCode::SEE_OTHER, "{}", response.body);
    assert_eq!(
        header(response, &header::LOCATION),
        format!("/recipes/{id}")
    );
}

#[tokio::test]
async fn uploading_an_image_shows_it_on_the_recipe_page() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;

    let response = upload_image(&db, id, &test_jpeg(40, 30, [200, 40, 40])).await;
    assert_redirects_to_recipe(&response, id);

    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, IMAGE_LAYOUT);
    assert_contains(&page, &image_menu_item(id, "Change image"));
    let first = shown_hash(&page, id);
    assert_contains(&page, &image_figure(id, &first, 40, 30));
    let image = get_image(app(&db), &image_src(id, &first), None).await;
    assert_eq!(image.status, StatusCode::OK);
    assert_eq!(image.header(&header::CACHE_CONTROL), IMMUTABLE);
    assert!(image.body.starts_with(&[0xFF, 0xD8]));

    // A different image replaces it, with a new URL.
    let response = upload_image(&db, id, &test_jpeg(30, 40, [40, 40, 200])).await;
    assert_redirects_to_recipe(&response, id);

    let page = get(app(&db), &format!("/recipes/{id}")).await;
    let second = shown_hash(&page, id);
    assert_ne!(second, first);
    assert_contains(&page, &image_figure(id, &second, 30, 40));
}

#[tokio::test]
async fn uploading_after_removing_gives_a_new_image_url() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;

    upload_image(&db, id, &test_jpeg(40, 30, [200, 40, 40])).await;
    let first = shown_hash(&get(app(&db), &format!("/recipes/{id}")).await, id);
    let response = post_form(app(&db), &format!("/recipes/{id}/image/remove"), &[]).await;
    assert_redirects_to_recipe(&response, id);
    upload_image(&db, id, &test_jpeg(40, 30, [40, 200, 40])).await;
    let second = shown_hash(&get(app(&db), &format!("/recipes/{id}")).await, id);

    assert_ne!(second, first);
}

#[tokio::test]
async fn removing_the_image_brings_back_the_plain_layout() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    upload_image(&db, id, &test_jpeg(40, 30, [200, 40, 40])).await;
    let hash = shown_hash(&get(app(&db), &format!("/recipes/{id}")).await, id);

    let response = post_form(app(&db), &format!("/recipes/{id}/image/remove"), &[]).await;

    assert_redirects_to_recipe(&response, id);
    let image = get_image(app(&db), &image_src(id, &hash), None).await;
    assert_eq!(image.status, StatusCode::NOT_FOUND);
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);
    assert_contains(&page, &image_menu_item(id, "Add image"));
    assert_lacks(&page, "<img ");

    // Removing again, without an image, changes nothing.
    let response = post_form(app(&db), &format!("/recipes/{id}/image/remove"), &[]).await;
    assert_redirects_to_recipe(&response, id);
}

#[tokio::test]
async fn image_routes_of_a_missing_recipe_are_404() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let jpeg = test_jpeg(40, 30, [200, 40, 40]);

    for path in [
        "999".to_owned(),
        format!("0{id}"),
        format!("+{id}"),
        "abc".to_owned(),
    ] {
        let uri = format!("/recipes/{path}/image");
        let responses = [
            get(app(&db), &format!("{uri}/edit")).await,
            post_multipart(app(&db), &uri, &[("image", Some("photo.jpg"), &jpeg)]).await,
            // Not multipart: still 404, not the multipart rejection.
            post_form(app(&db), &uri, &[("image", "photo.jpg")]).await,
            send(app(&db), Request::post(&uri).body(Body::empty()).unwrap()).await,
            post_form(app(&db), &format!("{uri}/remove"), &[]).await,
        ];
        for response in responses {
            assert_eq!(response.status, StatusCode::NOT_FOUND, "{uri}");
            assert_full_page(&response);
        }
    }
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);
}

#[tokio::test]
async fn uploading_without_multipart_is_400() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let uri = format!("/recipes/{id}/image");

    for response in [
        post_form(app(&db), &uri, &[("image", "photo.jpg")]).await,
        send(app(&db), Request::post(&uri).body(Body::empty()).unwrap()).await,
    ] {
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{}",
            response.body
        );
    }
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);
}

const IMAGE_FIELD: &str = r#"<input id="image" name="image" type="file" accept="image/jpeg,image/png,image/webp" required>"#;
const INVALID_IMAGE_FIELD: &str = r#"<input id="image" name="image" type="file" accept="image/jpeg,image/png,image/webp" required aria-invalid="true" aria-describedby="image-error">"#;

fn image_error(message: &str) -> String {
    format!(r#"<small id="image-error" role="alert">{message}</small>"#)
}

fn upload_form(id: i64) -> String {
    format!(r#"<form method="post" action="/recipes/{id}/image" enctype="multipart/form-data">"#)
}

fn remove_image_form(id: i64) -> String {
    format!(r#"<form method="post" action="/recipes/{id}/image/remove">"#)
}

/// A PNG that claims to be `width` × `height` pixels: a signature, an 8-bit
/// greyscale IHDR chunk and an IDAT chunk with only a zlib header. The `png`
/// decoder reads up to the first IDAT before it reports the size.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    png_chunk(&mut bytes, *b"IHDR", &ihdr);
    png_chunk(&mut bytes, *b"IDAT", &[0x78, 0x01]);
    bytes
}

fn png_chunk(bytes: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    bytes.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
    let start = bytes.len();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    let crc = crc32(&bytes[start..]);
    bytes.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[tokio::test]
async fn invalid_uploads_show_the_image_page_with_a_message() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let uri = format!("/recipes/{id}/image");
    let gif = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".as_slice();
    let too_many_pixels = png_header(10_000, 5_000);

    let cases: [(&[Part<'_>], &str); 7] = [
        (&[], "Choose an image."),
        (&[("note", None, b"hello")], "Choose an image."),
        // A browser sends an empty part when no file is chosen.
        (&[("image", Some(""), b"")], "Choose an image."),
        (
            &[("image", Some("photo.gif"), gif)],
            "Use a JPEG, PNG or WebP image.",
        ),
        (
            &[("image", Some("photo.png"), b"not an image at all")],
            "Use a JPEG, PNG or WebP image.",
        ),
        (
            &[("image", Some("photo.jpg"), b"\xFF\xD8\xFF\xE0\x00\x10JF")],
            "Use a JPEG, PNG or WebP image.",
        ),
        (
            &[("image", Some("huge.png"), &too_many_pixels)],
            "The image has too many pixels.",
        ),
    ];
    for (parts, message) in cases {
        let response = post_multipart(app(&db), &uri, parts).await;

        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{message}"
        );
        assert_full_page(&response);
        assert_in_order(
            &response,
            &[&upload_form(id), INVALID_IMAGE_FIELD, &image_error(message)],
        );
    }
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);
}

#[tokio::test]
async fn upload_over_15_mb_is_413_with_a_message() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let jpeg = test_jpeg(40, 30, [200, 40, 40]);
    upload_image(&db, id, &jpeg).await;
    let hash = shown_hash(&get(app(&db), &format!("/recipes/{id}")).await, id);
    let padding = vec![b'x'; 15 * 1024 * 1024];

    let cases: [&[Part<'_>]; 2] = [
        &[("image", Some("photo.jpg"), &padding)],
        // Over the limit in a field after the image.
        &[
            ("image", Some("photo.jpg"), &jpeg),
            ("note", None, &padding),
        ],
    ];
    for parts in cases {
        let response = post_multipart(app(&db), &format!("/recipes/{id}/image"), parts).await;

        assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_full_page(&response);
        assert_in_order(
            &response,
            &[
                &upload_form(id),
                INVALID_IMAGE_FIELD,
                &image_error("The image is too large. Use one under 15 MB."),
            ],
        );
    }
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_eq!(shown_hash(&page, id), hash);
}

/// A multipart POST that declares `content_length`, whatever the body's
/// real length.
async fn post_multipart_declaring(
    app: Router,
    uri: &str,
    content_length: usize,
    body: Vec<u8>,
) -> TestResponse {
    let request = Request::post(uri)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header(header::CONTENT_LENGTH, content_length)
        .body(Body::from(body))
        .unwrap();
    send(app, request).await
}

#[tokio::test]
async fn upload_declaring_a_length_over_the_limit_is_413_before_reading() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let body = multipart_body(&[(
        "image",
        Some("photo.jpg"),
        &test_jpeg(40, 30, [200, 40, 40]),
    )]);

    let response = post_multipart_declaring(
        app(&db),
        &format!("/recipes/{id}/image"),
        15_000_001,
        body.clone(),
    )
    .await;

    assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_full_page(&response);
    assert_in_order(
        &response,
        &[
            &upload_form(id),
            INVALID_IMAGE_FIELD,
            &image_error("The image is too large. Use one under 15 MB."),
        ],
    );
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);

    // An unknown recipe is still a 404.
    let response =
        post_multipart_declaring(app(&db), "/recipes/999/image", 15_000_001, body.clone()).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_full_page(&response);

    // A declared length at the limit is read as usual.
    let response =
        post_multipart_declaring(app(&db), &format!("/recipes/{id}/image"), 15_000_000, body).await;
    assert_redirects_to_recipe(&response, id);
}

#[tokio::test]
async fn upload_with_a_broken_multipart_body_is_400() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let jpeg = test_jpeg(40, 30, [200, 40, 40]);
    let mut no_closing_boundary = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"photo.jpg\"\r\n\r\n"
    )
    .into_bytes();
    no_closing_boundary.extend_from_slice(&jpeg);
    let no_headers = format!("--{BOUNDARY}\r\n\r\nhello\r\n--{BOUNDARY}--\r\n").into_bytes();

    for body in [no_closing_boundary, no_headers] {
        let request = Request::post(format!("/recipes/{id}/image"))
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .body(Body::from(body))
            .unwrap();
        let response = send(app(&db), request).await;

        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{}",
            response.body
        );
    }
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, PLAIN_LAYOUT);
}

#[tokio::test]
async fn upload_route_accepts_a_body_over_the_default_limit() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let padding = vec![b'x'; 3 * 1024 * 1024];
    let jpeg = test_jpeg(40, 30, [200, 40, 40]);

    let response = post_multipart(
        app(&db),
        &format!("/recipes/{id}/image"),
        &[
            ("note", None, &padding),
            ("image", Some("photo.jpg"), &jpeg),
        ],
    )
    .await;

    assert_redirects_to_recipe(&response, id);
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_contains(&page, IMAGE_LAYOUT);
}

#[tokio::test]
async fn other_routes_keep_the_default_body_limit() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    let description = "x".repeat(3 * 1024 * 1024);

    let response = post_form(
        app(&db),
        &format!("/recipes/{id}"),
        &[
            ("name", "Pasta"),
            ("servings", "4"),
            ("description", &description),
        ],
    )
    .await;

    assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn archived_recipes_can_upload_an_image() {
    let db = database().await;
    let id = create(&db, &draft("Gammal", 2)).await;
    recipe_db::archive_recipe(&db, RecipeId::new(id))
        .await
        .unwrap();

    let response = upload_image(&db, id, &test_jpeg(40, 30, [200, 40, 40])).await;

    assert_redirects_to_recipe(&response, id);
    let page = get(app(&db), &format!("/recipes/{id}")).await;
    assert_in_order(&page, &[ARCHIVED_NOTICE, IMAGE_LAYOUT]);
    shown_hash(&page, id);
}

#[tokio::test]
async fn image_page_without_an_image_has_no_remove_button() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;

    let response = get(app(&db), &format!("/recipes/{id}/image/edit")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_full_page(&response);
    assert_in_order(
        &response,
        &[
            "<title>Image – Pasta – Recipe app</title>",
            "<h1>Add image</h1>",
            &upload_form(id),
            IMAGE_FIELD,
            r#"<button type="submit">Upload</button>"#,
            &format!(
                r#"<a href="/recipes/{id}" role="button" class="secondary outline">Cancel</a>"#
            ),
        ],
    );
    for absent in [
        "<img ",
        &remove_image_form(id),
        "Remove image",
        "aria-invalid",
    ] {
        assert_lacks(&response, absent);
    }
}

#[tokio::test]
async fn image_page_with_an_image_shows_it_and_a_remove_button() {
    let db = database().await;
    let id = create(&db, &draft("Pasta", 4)).await;
    set_image(&db, id, JPEG, (1200, 900), HASH).await;

    let response = get(app(&db), &format!("/recipes/{id}/image/edit")).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_in_order(
        &response,
        &[
            "<h1>Change image</h1>",
            &format!(
                r#"<img src="{}" alt="The current image" width="1200" height="900">"#,
                image_src(id, HASH)
            ),
            &upload_form(id),
            IMAGE_FIELD,
            &remove_image_form(id),
            r#"<button type="submit" class="secondary">Remove image</button>"#,
        ],
    );

    // A failed upload shows the page again with the current image.
    let response = post_multipart(
        app(&db),
        &format!("/recipes/{id}/image"),
        &[("image", Some("photo.jpg"), b"not an image")],
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_in_order(
        &response,
        &[
            &image_src(id, HASH),
            INVALID_IMAGE_FIELD,
            &remove_image_form(id),
        ],
    );
}
