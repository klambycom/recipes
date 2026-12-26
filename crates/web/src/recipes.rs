//! The recipe pages: the list of recipes, one recipe with its nutrition, the
//! forms to create and edit a recipe, and the import from a URL.

use std::net::IpAddr;
use std::sync::Arc;

use askama::Template;
use axum::Form;
use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use recipe_db::{ImageInfo, ListedRecipe, SameSourceRecipe};
use recipe_domain::recipe::{
    Ingredient, NutrientTotals, Recipe, RecipeId, RecipeNutrition, Servings, SourceUrl, nutrition,
    scale,
};
use recipe_import::{FetchError, ImportedRecipe, Limits, ParseError};
use serde::Deserialize;

use crate::auth::Layout;
use crate::batches::CookedRow;
use crate::error::{self, AppError};
use crate::images::{image_url, thumbnail_url};
use crate::numbers::{format_grams, format_kcal, format_minutes, format_weight};
use crate::recipe_form::{FieldErrors, RecipeForm, form_from_import, ingredients_text, steps_text};
use crate::routes::AppState;

/// Parses an id in a URL. A malformed or out-of-range id is a 404, not
/// axum's default 400: nothing lives at that address. So is a non-canonical
/// form such as `+5` or `007`, so each recipe or food has one URL.
pub(crate) fn parse_url_id(id: &str) -> Result<i64, AppError> {
    match id.parse::<i64>() {
        Ok(parsed) if parsed.to_string() == id => Ok(parsed),
        _ => Err(AppError::NotFound),
    }
}

/// Parses the id in a recipe URL, see [`parse_url_id`].
pub(crate) fn parse_id(id: &str) -> Result<RecipeId, AppError> {
    parse_url_id(id).map(RecipeId::new)
}

#[derive(Template)]
#[template(path = "recipes/list.html")]
struct List {
    recipes: Vec<ListRow>,
    layout: Layout,
}

/// A row of the active or archived recipe list.
struct ListRow {
    id: i64,
    name: String,
    /// The description on one line, see [`collapse_whitespace`].
    description: Option<String>,
    /// The thumbnail's URL, `None` without an image.
    thumbnail: Option<String>,
    /// The name's first letter, shown in place of a missing thumbnail.
    initial: String,
    servings: u32,
    /// `None` when no ingredient is matched to a food.
    nutrition: Option<ListNutrition>,
}

impl From<ListedRecipe> for ListRow {
    fn from(listed: ListedRecipe) -> Self {
        let ListedRecipe { summary, image } = listed;
        let id = summary.id.get();
        Self {
            id,
            name: summary.name.as_str().to_owned(),
            description: summary
                .description
                .as_ref()
                .map(|d| collapse_whitespace(d.as_str())),
            thumbnail: image.map(|image| thumbnail_url(id, &image.hash)),
            initial: initial(summary.name.as_str()),
            servings: summary.servings.get(),
            nutrition: ListNutrition::new(&summary.nutrition, summary.ingredients),
        }
    }
}

/// The kcal and protein per serving in a list row, or per portion in the
/// cook form's preview and the recipe page's Cooked rows.
#[derive(Debug, PartialEq)]
pub(crate) struct ListNutrition {
    pub(crate) kcal: String,
    pub(crate) protein: String,
    /// Whether some ingredients aren't matched, so the values are shown
    /// with "≈".
    pub(crate) approximate: bool,
    pub(crate) unmatched: usize,
    pub(crate) ingredients: usize,
}

impl ListNutrition {
    /// `None` when no ingredient is matched to a food, including a recipe
    /// without ingredients.
    pub(crate) fn new(nutrition: &RecipeNutrition, ingredients: usize) -> Option<Self> {
        (nutrition.unmatched < ingredients).then(|| Self {
            kcal: format_kcal(nutrition.per_serving.kcal),
            protein: format_grams(nutrition.per_serving.protein_g),
            approximate: nutrition.unmatched > 0,
            unmatched: nutrition.unmatched,
            ingredients,
        })
    }
}

/// The first character of the name, uppercased.
fn initial(name: &str) -> String {
    name.chars()
        .next()
        .map_or_default(|first| first.to_uppercase().collect())
}

/// The text with its line breaks, blank lines and runs of spaces collapsed
/// into single spaces, for a description clamped to two lines.
fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `GET /recipes`: the active recipes, in [`recipe_db::list_recipes`] order.
pub async fn list(State(state): State<AppState>, layout: Layout) -> Result<Html<String>, AppError> {
    let recipes = recipe_db::list_recipes(&state.db).await?;
    let page = List {
        recipes: recipes.into_iter().map(ListRow::from).collect(),
        layout,
    };
    Ok(Html(page.render()?))
}

#[derive(Template)]
#[template(path = "recipes/archived.html")]
struct Archived {
    recipes: Vec<ListRow>,
    layout: Layout,
}

/// `GET /recipes/archived`: the archived recipes, in
/// [`recipe_db::list_archived_recipes`] order.
pub async fn archived(
    State(state): State<AppState>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let recipes = recipe_db::list_archived_recipes(&state.db).await?;
    let page = Archived {
        recipes: recipes.into_iter().map(ListRow::from).collect(),
        layout,
    };
    Ok(Html(page.render()?))
}

#[derive(Template)]
#[template(path = "recipes/show.html")]
struct Show {
    id: i64,
    name: String,
    description: Option<String>,
    source_url: Option<String>,
    /// The servings shown, scaled or not.
    servings: u32,
    /// The targets of the − and + links of the servings changer, see
    /// [`ServingsTargets`].
    targets: ServingsTargets,
    /// The recipe's own servings, set only when the page is scaled.
    scaled_from: Option<u32>,
    /// Only the times that are set, as label and formatted time.
    times: Vec<(&'static str, String)>,
    /// The number of ingredient lines, across all sections.
    ingredient_count: usize,
    ingredients: Vec<Group<IngredientItem>>,
    steps: Vec<Group<String>>,
    /// `None` when no ingredient is matched to a food.
    nutrition: Option<Nutrition>,
    /// Whether the recipe is archived: the page then has a notice with a
    /// Restore button, and the menu has no Archive item.
    archived: bool,
    /// The recipe's image: the page then uses the image layout, and the
    /// menu says "Change image" instead of "Add image".
    image: Option<ImageView>,
    /// The recipe's batches, newest first. The Cooked section is left out
    /// when there are none.
    cooked: Vec<CookedRow>,
    layout: Layout,
}

/// The image on the recipe page and the image page.
pub(crate) struct ImageView {
    pub(crate) src: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl ImageView {
    pub(crate) fn new(id: RecipeId, image: &ImageInfo) -> Self {
        Self {
            src: image_url(id.get(), &image.hash),
            width: image.width,
            height: image.height,
        }
    }
}

/// An ingredient line on the recipe page.
struct IngredientItem {
    /// The line's position in the recipe, for the unique id of its text
    /// that its ring is labelled by.
    position: usize,
    text: String,
    /// The matched food, linked to its page, and its weight.
    food: Option<FoodLink>,
}

/// A matched food with its weight, shown as "Nötfärs · 500 g" with the
/// name linked to the food page.
struct FoodLink {
    id: i64,
    name: String,
    weight: String,
}

impl FoodLink {
    fn new(ingredient: &Ingredient) -> Option<Self> {
        ingredient.food().map(|(food, grams)| Self {
            id: food.id.get(),
            name: food.name.clone(),
            weight: format_weight(grams),
        })
    }
}

/// Consecutive ingredients or steps with the same section.
pub(crate) struct Group<T> {
    pub(crate) section: Option<String>,
    /// The 1-based number of the group's first item across all groups.
    pub(crate) start: usize,
    /// Whether the group before this one has a section.
    pub(crate) follows_section: bool,
    pub(crate) items: Vec<T>,
}

/// The nutrition of a recipe with at least one matched ingredient, shown on
/// the recipe page and in the matching page's head.
pub(crate) struct Nutrition {
    pub(crate) per_serving: Totals,
    pub(crate) total: Totals,
    pub(crate) unmatched: usize,
    pub(crate) ingredients: usize,
}

impl Nutrition {
    /// `None` when no ingredient is matched to a food.
    pub(crate) fn new(recipe: &Recipe) -> Option<Self> {
        let totals = nutrition(recipe);
        let ingredients = recipe.ingredients.len();
        (totals.unmatched < ingredients).then(|| Self {
            per_serving: totals.per_serving.into(),
            total: totals.total.into(),
            unmatched: totals.unmatched,
            ingredients,
        })
    }
}

pub(crate) struct Totals {
    pub(crate) kcal: String,
    pub(crate) protein: String,
    pub(crate) carbs: String,
    pub(crate) fat: String,
}

/// The matched food and its weight, for example "Nötfärs · 500 g", or
/// `None` if the line isn't matched.
pub(crate) fn food_label(ingredient: &Ingredient) -> Option<String> {
    ingredient
        .food()
        .map(|(food, grams)| format!("{} · {} g", food.name, format_weight(grams)))
}

impl From<NutrientTotals> for Totals {
    fn from(totals: NutrientTotals) -> Self {
        Self {
            kcal: format_kcal(totals.kcal),
            protein: format_grams(totals.protein_g),
            carbs: format_grams(totals.carbs_g),
            fat: format_grams(totals.fat_g),
        }
    }
}

impl Show {
    fn new(recipe: &Recipe, archived: bool, image: Option<&ImageInfo>, layout: Layout) -> Self {
        let times = [
            ("Prep", recipe.times.prep_minutes()),
            ("Cook", recipe.times.cook_minutes()),
            ("Total", recipe.times.total_minutes()),
        ]
        .into_iter()
        .filter_map(|(label, minutes)| Some((label, format_minutes(minutes?))))
        .collect();

        let ingredients = recipe
            .ingredients
            .iter()
            .enumerate()
            .map(|(position, ingredient)| {
                let item = IngredientItem {
                    position,
                    text: ingredient.text().to_owned(),
                    food: FoodLink::new(ingredient),
                };
                (ingredient.section(), item)
            });

        Self {
            id: recipe.id.get(),
            name: recipe.name.as_str().to_owned(),
            description: recipe.description.as_ref().map(|d| d.as_str().to_owned()),
            source_url: recipe.source_url.as_ref().map(|u| u.as_str().to_owned()),
            servings: recipe.servings.get(),
            targets: ServingsTargets::new(recipe.servings.get()),
            scaled_from: None,
            times,
            ingredient_count: recipe.ingredients.len(),
            ingredients: groups(ingredients),
            steps: groups(
                recipe
                    .steps
                    .iter()
                    .map(|s| (s.section(), s.text().to_owned())),
            ),
            nutrition: Nutrition::new(recipe),
            archived,
            image: image.map(|image| ImageView::new(recipe.id, image)),
            cooked: Vec::new(),
            layout,
        }
    }

    /// The page for the recipe scaled to `servings`, with a note that says
    /// so. See [`scale`].
    fn scaled(
        recipe: &Recipe,
        servings: Servings,
        archived: bool,
        image: Option<&ImageInfo>,
        layout: Layout,
    ) -> Self {
        Self {
            scaled_from: Some(recipe.servings.get()),
            ..Self::new(&scale(recipe, servings), archived, image, layout)
        }
    }

    /// Whether the facts row under the name has anything to show: a time,
    /// or the per-serving values when an ingredient is matched.
    fn has_facts(&self) -> bool {
        !self.times.is_empty() || self.nutrition.is_some()
    }
}

/// The most servings the show page scales a recipe to.
pub(crate) const MAX_REQUESTED_SERVINGS: u32 = 999;

/// The query of the show page and the cook form. `servings` is kept as
/// text, so that an invalid value is ignored instead of rejected.
#[derive(Debug, Default, Deserialize)]
pub struct ShowQuery {
    pub(crate) servings: Option<String>,
}

/// The servings asked for in the URL: ASCII digits only, after trimming,
/// with a value from 1 to [`MAX_REQUESTED_SERVINGS`]. `None` for anything
/// else.
pub(crate) fn requested_servings(raw: Option<&str>) -> Option<Servings> {
    let raw = raw?.trim();
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let servings = raw.parse::<u32>().ok()?;
    if servings > MAX_REQUESTED_SERVINGS {
        return None;
    }
    Servings::new(servings).ok()
}

/// The servings that the − and + links of the servings changer go to.
/// `None` disables the link.
#[derive(Debug, PartialEq, Eq)]
struct ServingsTargets {
    /// One fewer, at most [`MAX_REQUESTED_SERVINGS`], so a recipe saved
    /// with more servings than that can still be scaled down. `None` at 1.
    fewer: Option<u32>,
    /// One more. `None` from [`MAX_REQUESTED_SERVINGS`] up, which the page
    /// can't be scaled beyond.
    more: Option<u32>,
}

impl ServingsTargets {
    fn new(servings: u32) -> Self {
        Self {
            fewer: (servings > 1).then(|| (servings - 1).min(MAX_REQUESTED_SERVINGS)),
            more: (servings < MAX_REQUESTED_SERVINGS).then(|| servings + 1),
        }
    }
}

/// Groups consecutive items with the same section.
pub(crate) fn groups<'a, T>(lines: impl Iterator<Item = (Option<&'a str>, T)>) -> Vec<Group<T>> {
    let mut groups: Vec<Group<T>> = Vec::new();
    for (number, (section, item)) in lines.enumerate() {
        match groups.last_mut() {
            Some(group) if group.section.as_deref() == section => {
                group.items.push(item);
            }
            last => {
                let follows_section = last.is_some_and(|group| group.section.is_some());
                groups.push(Group {
                    section: section.map(str::to_owned),
                    start: number + 1,
                    follows_section,
                    items: vec![item],
                });
            }
        }
    }
    groups
}

/// `GET /recipes/{id}`: one recipe with its nutrition and its batches.
/// Archived recipes are shown too, with a notice. A valid `servings`
/// parameter that differs from the recipe's own scales the page; an invalid
/// or repeated one is ignored.
pub async fn show(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<ShowQuery>, QueryRejection>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let id = parse_id(&id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let recipe = &stored.recipe;
    let requested = query
        .ok()
        .and_then(|Query(query)| requested_servings(query.servings.as_deref()));
    let archived = stored.archived_at.is_some();
    let image = stored.image.as_ref();
    let mut page = match requested {
        Some(servings) if servings != recipe.servings => {
            Show::scaled(recipe, servings, archived, image, layout)
        }
        _ => Show::new(recipe, archived, image, layout),
    };
    let batches = recipe_db::list_batches(&state.db, id).await?;
    page.cooked = batches.iter().map(CookedRow::from).collect();
    Ok(Html(page.render()?))
}

/// `POST /recipes/{id}/archive`: archives the recipe and redirects to its
/// page. Archiving an archived recipe changes nothing.
pub async fn archive(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Redirect, AppError> {
    let id = parse_id(&id)?;
    recipe_db::archive_recipe(&state.db, id).await?;
    Ok(Redirect::to(&format!("/recipes/{}", id.get())))
}

/// `POST /recipes/{id}/restore`: restores the archived recipe and redirects
/// to its page. Restoring an active recipe changes nothing.
pub async fn restore(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Redirect, AppError> {
    let id = parse_id(&id)?;
    recipe_db::restore_recipe(&state.db, id).await?;
    Ok(Redirect::to(&format!("/recipes/{}", id.get())))
}

/// The recipe form page, with a message next to each invalid field.
#[derive(Template)]
#[template(path = "recipes/form.html")]
struct FormPage {
    title: &'static str,
    action: String,
    cancel: String,
    form: RecipeForm,
    errors: FieldErrors,
    invalid: bool,
    /// The recipes with the same source URL as an import, shown in a notice.
    /// Empty except on the form filled in by an import.
    duplicates: Vec<DuplicateLink>,
    layout: Layout,
}

/// A link to a recipe with the same source URL as an import.
struct DuplicateLink {
    id: i64,
    name: String,
    archived: bool,
}

impl From<SameSourceRecipe> for DuplicateLink {
    fn from(recipe: SameSourceRecipe) -> Self {
        Self {
            id: recipe.id.get(),
            name: recipe.name,
            archived: recipe.archived,
        }
    }
}

impl FormPage {
    fn new_recipe(form: RecipeForm, errors: FieldErrors, layout: Layout) -> Self {
        Self {
            title: "New recipe",
            action: "/recipes".to_owned(),
            cancel: "/recipes".to_owned(),
            form,
            invalid: errors != FieldErrors::default(),
            errors,
            duplicates: Vec::new(),
            layout,
        }
    }

    fn edit_recipe(id: RecipeId, form: RecipeForm, errors: FieldErrors, layout: Layout) -> Self {
        let url = format!("/recipes/{}", id.get());
        Self {
            title: "Edit recipe",
            action: url.clone(),
            cancel: url,
            form,
            invalid: errors != FieldErrors::default(),
            errors,
            duplicates: Vec::new(),
            layout,
        }
    }
}

/// The form fields for a stored recipe, with ingredients and steps in the
/// text format.
fn form_for(recipe: &Recipe) -> RecipeForm {
    let minutes = |minutes: Option<u32>| minutes.map_or_default(|m| m.to_string());
    RecipeForm {
        name: recipe.name.as_str().to_owned(),
        description: recipe
            .description
            .as_ref()
            .map_or_default(|d| d.as_str().to_owned()),
        servings: recipe.servings.get().to_string(),
        source_url: recipe
            .source_url
            .as_ref()
            .map_or_default(|u| u.as_str().to_owned()),
        prep_minutes: minutes(recipe.times.prep_minutes()),
        cook_minutes: minutes(recipe.times.cook_minutes()),
        total_minutes: minutes(recipe.times.total_minutes()),
        ingredients: ingredients_text(&recipe.ingredients),
        steps: steps_text(&recipe.steps),
    }
}

/// `GET /recipes/new`: the empty form, with 4 servings.
pub async fn new(layout: Layout) -> Result<Html<String>, AppError> {
    let form = RecipeForm {
        servings: "4".to_owned(),
        ..RecipeForm::default()
    };
    Ok(Html(
        FormPage::new_recipe(form, FieldErrors::default(), layout).render()?,
    ))
}

/// `POST /recipes`: creates the recipe and redirects to it, or shows the
/// form again with 422 and everything typed.
pub async fn create(
    State(state): State<AppState>,
    layout: Layout,
    Form(form): Form<RecipeForm>,
) -> Result<Response, AppError> {
    match form.to_draft(&[]) {
        Ok(draft) => {
            let id = recipe_db::create_recipe(&state.db, &draft).await?;
            Ok(Redirect::to(&format!("/recipes/{}", id.get())).into_response())
        }
        Err(errors) => {
            let page = FormPage::new_recipe(form, *errors, layout);
            Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
        }
    }
}

/// `GET /recipes/{id}/edit`: the form, pre-filled with the recipe.
pub async fn edit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let id = parse_id(&id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let page = FormPage::edit_recipe(id, form_for(&stored.recipe), FieldErrors::default(), layout);
    Ok(Html(page.render()?))
}

/// `POST /recipes/{id}`: saves the recipe and redirects to it, or shows the
/// form again with 422 and everything typed. Unchanged ingredient lines keep
/// their food matches. A missing recipe is a 404, even for an invalid form
/// or a body that isn't a form.
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    layout: Layout,
    form: Result<Form<RecipeForm>, FormRejection>,
) -> Result<Response, AppError> {
    let id = parse_id(&id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let Form(form) = match form {
        Ok(form) => form,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    match form.to_draft(&stored.recipe.ingredients) {
        Ok(draft) => {
            recipe_db::update_recipe(&state.db, id, &draft).await?;
            Ok(Redirect::to(&format!("/recipes/{}", id.get())).into_response())
        }
        Err(errors) => {
            let page = FormPage::edit_recipe(id, form, *errors, layout);
            Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
        }
    }
}

/// The import page: a URL field, and a message when an import failed.
#[derive(Template)]
#[template(path = "recipes/import.html")]
struct ImportPage {
    url: String,
    error: Option<String>,
    layout: Layout,
}

/// The posted import form. A missing URL is empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ImportForm {
    url: String,
}

/// `GET /recipes/import`: the empty import form.
pub async fn import_form(layout: Layout) -> Result<Html<String>, AppError> {
    let page = ImportPage {
        url: String::new(),
        error: None,
        layout,
    };
    Ok(Html(page.render()?))
}

/// `POST /recipes/import`: fetches the page and shows the new recipe form
/// filled in from it, without saving, with a notice listing the recipes that
/// already have the same source URL. A failure shows the import form again
/// with 422, the entered URL and a message.
pub async fn import(
    State(state): State<AppState>,
    layout: Layout,
    Form(form): Form<ImportForm>,
) -> Result<Response, AppError> {
    let url = form.url.trim();
    match import_recipe(url, Arc::clone(&state.import_allowed)).await {
        Ok(recipe) => {
            let duplicates = match SourceUrl::new(url) {
                Ok(source_url) => recipe_db::recipes_with_source_url(&state.db, &source_url)
                    .await?
                    .into_iter()
                    .map(DuplicateLink::from)
                    .collect(),
                Err(_) => Vec::new(),
            };
            let page = FormPage {
                duplicates,
                ..FormPage::new_recipe(
                    form_from_import(&recipe, url),
                    FieldErrors::default(),
                    layout,
                )
            };
            Ok(Html(page.render()?).into_response())
        }
        Err(message) => {
            let page = ImportPage {
                url: form.url,
                error: Some(message),
                layout,
            };
            Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
        }
    }
}

/// Fetches and parses the recipe at `url`, or gives a message for the user.
/// Each failure is logged with its cause. Besides public addresses, only the
/// addresses in `allowed` are fetched from.
async fn import_recipe(url: &str, allowed: Arc<[IpAddr]>) -> Result<ImportedRecipe, String> {
    let fetch_url = url.to_owned();
    let fetched = tokio::task::spawn_blocking(move || {
        recipe_import::fetch(&fetch_url, IMPORT_USER_AGENT, &Limits::default(), &allowed)
    })
    .await;
    let html = match fetched {
        Ok(Ok(html)) => html,
        Ok(Err(err)) => {
            tracing::warn!(url, error = %error::chain(&err), "recipe import failed");
            return Err(fetch_message(&err));
        }
        Err(err) => {
            tracing::warn!(url, error = %err, "recipe import failed");
            return Err(FETCH_FAILED.to_owned());
        }
    };
    recipe_import::parse_recipe(&html).map_err(|err| {
        tracing::warn!(url, error = %err, "recipe import failed");
        parse_message(&err)
    })
}

/// The user agent the import sends. Recipe sites such as ICA have bot
/// protection that blocks user agents it doesn't know, `recipe-app/<version>`
/// included, but lets curl through.
const IMPORT_USER_AGENT: &str = "curl/8.7.1";

const FETCH_FAILED: &str = "The page couldn't be fetched. Check the URL and try again.";

/// The message for the user. [`FetchError`]'s own messages are for logs.
fn fetch_message(error: &FetchError) -> String {
    match error {
        FetchError::InvalidUrl(_) => "Enter a valid http:// or https:// URL.".to_owned(),
        FetchError::Transport(_) => FETCH_FAILED.to_owned(),
        FetchError::Status(403) => {
            "The site blocks automatic import. Enter the recipe by hand instead.".to_owned()
        }
        FetchError::Status(status) => {
            format!("The page couldn't be fetched: the site answered with status {status}.")
        }
        FetchError::TooLarge(_) => "The page is too large to import.".to_owned(),
        FetchError::Blocked(_) => {
            "That address is on a private network and can't be imported from.".to_owned()
        }
    }
}

/// The message for the user. [`ParseError`]'s own messages are for logs.
fn parse_message(error: &ParseError) -> String {
    match error {
        ParseError::RecipeList => {
            "That page lists several recipes. Open one of them and import its address.".to_owned()
        }
        ParseError::NoRecipe => "No recipe found on that page. Some sites add their recipes \
                                 with JavaScript, which the import can't read."
            .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_fetch_error_has_a_message_for_the_user() {
        for (error, expected) in [
            (
                FetchError::InvalidUrl("ftp://x".to_owned()),
                "Enter a valid http:// or https:// URL.",
            ),
            (
                FetchError::Status(403),
                "The site blocks automatic import. Enter the recipe by hand instead.",
            ),
            (
                FetchError::Status(404),
                "The page couldn't be fetched: the site answered with status 404.",
            ),
            (
                FetchError::TooLarge(5_242_880),
                "The page is too large to import.",
            ),
            (
                FetchError::Blocked(IpAddr::from([10, 0, 0, 1])),
                "That address is on a private network and can't be imported from.",
            ),
        ] {
            assert_eq!(fetch_message(&error), expected, "{error}");
        }
    }

    #[test]
    fn each_parse_error_has_a_message_for_the_user() {
        for (error, expected) in [
            (
                ParseError::RecipeList,
                "That page lists several recipes. Open one of them and import its address.",
            ),
            (
                ParseError::NoRecipe,
                "No recipe found on that page. Some sites add their recipes with JavaScript, \
                 which the import can't read.",
            ),
        ] {
            assert_eq!(parse_message(&error), expected, "{error}");
        }
    }

    #[test]
    fn requested_servings_accepts_whole_numbers_from_1_to_999() {
        for (raw, expected) in [("4", 4), (" 4 ", 4), ("999", 999)] {
            assert_eq!(
                requested_servings(Some(raw)).map(Servings::get),
                Some(expected),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn requested_servings_rejects_anything_else() {
        assert_eq!(requested_servings(None), None);
        for raw in ["", "0", "abc", "1.5", "-1", "+4", "1000", "99999999999"] {
            assert_eq!(requested_servings(Some(raw)), None, "{raw:?}");
        }
    }

    #[test]
    fn initial_is_the_first_character_uppercased() {
        for (name, expected) in [
            ("Chili", "C"),
            ("ärtsoppa", "Ä"),
            ("Överbakad", "Ö"),
            ("ßtrudel", "SS"),
            ("1-2-3 soup", "1"),
            ("", ""),
        ] {
            assert_eq!(initial(name), expected, "{name:?}");
        }
    }

    #[test]
    fn collapse_whitespace_joins_line_breaks_and_blank_lines() {
        assert_eq!(
            collapse_whitespace("  Oven-baked salmon,\nnew potatoes.\r\n\r\n\tA  quick sauce. "),
            "Oven-baked salmon, new potatoes. A quick sauce."
        );
    }

    fn recipe_nutrition(kcal: f64, protein_g: f64, unmatched: usize) -> RecipeNutrition {
        let per_serving = NutrientTotals {
            kcal,
            protein_g,
            ..NutrientTotals::default()
        };
        RecipeNutrition {
            total: per_serving,
            per_serving,
            unmatched,
        }
    }

    #[test]
    fn list_nutrition_is_none_without_a_matched_ingredient() {
        assert_eq!(ListNutrition::new(&recipe_nutrition(0.0, 0.0, 0), 0), None);
        assert_eq!(ListNutrition::new(&recipe_nutrition(0.0, 0.0, 3), 3), None);
    }

    #[test]
    fn list_nutrition_is_approximate_with_unmatched_ingredients() {
        assert_eq!(
            ListNutrition::new(&recipe_nutrition(559.6, 38.04, 2), 9),
            Some(ListNutrition {
                kcal: "560".to_owned(),
                protein: "38.0".to_owned(),
                approximate: true,
                unmatched: 2,
                ingredients: 9,
            })
        );
    }

    #[test]
    fn list_nutrition_is_exact_with_all_ingredients_matched() {
        assert_eq!(
            ListNutrition::new(&recipe_nutrition(320.0, 17.04, 0), 4),
            Some(ListNutrition {
                kcal: "320".to_owned(),
                protein: "17.0".to_owned(),
                approximate: false,
                unmatched: 0,
                ingredients: 4,
            })
        );
    }

    #[test]
    fn servings_targets_stop_at_1_and_999() {
        for (servings, fewer, more) in [
            (1, None, Some(2)),
            (2, Some(1), Some(3)),
            (998, Some(997), Some(999)),
            (999, Some(998), None),
            (1000, Some(999), None),
            (1500, Some(999), None),
        ] {
            assert_eq!(
                ServingsTargets::new(servings),
                ServingsTargets { fewer, more },
                "{servings}"
            );
        }
    }
}
