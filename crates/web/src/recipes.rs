//! The recipe pages: the list of recipes, one recipe with its nutrition, and
//! the forms to create and edit a recipe.

use askama::Template;
use axum::Form;
use axum::extract::rejection::FormRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use recipe_domain::recipe::{NutrientTotals, Recipe, RecipeId, RecipeSummary, nutrition};

use crate::error::AppError;
use crate::recipe_form::{
    FieldErrors, RecipeForm, format_grams, format_kcal, format_minutes, ingredients_text,
    steps_text,
};
use crate::routes::AppState;

/// Parses the id in a recipe URL. A malformed or out-of-range id is a 404,
/// not axum's default 400: no recipe lives at that address. So is a
/// non-canonical form such as `+5` or `007`, so each recipe has one URL.
fn parse_id(id: &str) -> Result<RecipeId, AppError> {
    match id.parse::<i64>() {
        Ok(parsed) if parsed.to_string() == id => Ok(RecipeId::new(parsed)),
        _ => Err(AppError::NotFound),
    }
}

#[derive(Template)]
#[template(path = "recipes/list.html")]
struct List {
    recipes: Vec<ListRow>,
}

struct ListRow {
    id: i64,
    name: String,
    servings: u32,
    total_time: Option<String>,
}

impl From<RecipeSummary> for ListRow {
    fn from(summary: RecipeSummary) -> Self {
        Self {
            id: summary.id.get(),
            name: summary.name.as_str().to_owned(),
            servings: summary.servings.get(),
            total_time: summary.times.total_minutes().map(format_minutes),
        }
    }
}

/// `GET /recipes`: the active recipes, in [`recipe_db::list_recipes`] order.
pub async fn list(State(state): State<AppState>) -> Result<Html<String>, AppError> {
    let recipes = recipe_db::list_recipes(&state.db).await?;
    let page = List {
        recipes: recipes.into_iter().map(ListRow::from).collect(),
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
    servings: u32,
    /// Only the times that are set, as label and formatted time.
    times: Vec<(&'static str, String)>,
    ingredients: Vec<Group>,
    steps: Vec<Group>,
    /// `None` when no ingredient is matched to a food.
    nutrition: Option<Nutrition>,
}

/// Consecutive ingredients or steps with the same section.
struct Group {
    section: Option<String>,
    /// The 1-based number of the group's first item across all groups.
    start: usize,
    /// Whether the group before this one has a section.
    follows_section: bool,
    items: Vec<String>,
}

struct Nutrition {
    per_serving: Totals,
    total: Totals,
    unmatched: usize,
    ingredients: usize,
}

struct Totals {
    kcal: String,
    protein: String,
    carbs: String,
    fat: String,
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
    fn new(recipe: &Recipe) -> Self {
        let times = [
            ("Prep", recipe.times.prep_minutes()),
            ("Cook", recipe.times.cook_minutes()),
            ("Total", recipe.times.total_minutes()),
        ]
        .into_iter()
        .filter_map(|(label, minutes)| Some((label, format_minutes(minutes?))))
        .collect();

        let totals = nutrition(recipe);
        let ingredients = recipe.ingredients.len();
        let nutrition = (totals.unmatched < ingredients).then(|| Nutrition {
            per_serving: totals.per_serving.into(),
            total: totals.total.into(),
            unmatched: totals.unmatched,
            ingredients,
        });

        Self {
            id: recipe.id.get(),
            name: recipe.name.as_str().to_owned(),
            description: recipe.description.as_ref().map(|d| d.as_str().to_owned()),
            source_url: recipe.source_url.as_ref().map(|u| u.as_str().to_owned()),
            servings: recipe.servings.get(),
            times,
            ingredients: groups(recipe.ingredients.iter().map(|i| (i.section(), i.text()))),
            steps: groups(recipe.steps.iter().map(|s| (s.section(), s.text()))),
            nutrition,
        }
    }
}

fn groups<'a>(lines: impl Iterator<Item = (Option<&'a str>, &'a str)>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (number, (section, text)) in lines.enumerate() {
        match groups.last_mut() {
            Some(group) if group.section.as_deref() == section => {
                group.items.push(text.to_owned());
            }
            last => {
                let follows_section = last.is_some_and(|group| group.section.is_some());
                groups.push(Group {
                    section: section.map(str::to_owned),
                    start: number + 1,
                    follows_section,
                    items: vec![text.to_owned()],
                });
            }
        }
    }
    groups
}

/// `GET /recipes/{id}`: one recipe with its nutrition. Archived recipes are
/// shown too.
pub async fn show(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Html<String>, AppError> {
    let id = parse_id(&id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Html(Show::new(&stored.recipe).render()?))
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
}

impl FormPage {
    fn new_recipe(form: RecipeForm, errors: FieldErrors) -> Self {
        Self {
            title: "New recipe",
            action: "/recipes".to_owned(),
            cancel: "/recipes".to_owned(),
            form,
            invalid: errors != FieldErrors::default(),
            errors,
        }
    }

    fn edit_recipe(id: RecipeId, form: RecipeForm, errors: FieldErrors) -> Self {
        let url = format!("/recipes/{}", id.get());
        Self {
            title: "Edit recipe",
            action: url.clone(),
            cancel: url,
            form,
            invalid: errors != FieldErrors::default(),
            errors,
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
pub async fn new() -> Result<Html<String>, AppError> {
    let form = RecipeForm {
        servings: "4".to_owned(),
        ..RecipeForm::default()
    };
    Ok(Html(
        FormPage::new_recipe(form, FieldErrors::default()).render()?,
    ))
}

/// `POST /recipes`: creates the recipe and redirects to it, or shows the
/// form again with 422 and everything typed.
pub async fn create(
    State(state): State<AppState>,
    Form(form): Form<RecipeForm>,
) -> Result<Response, AppError> {
    match form.to_draft(&[]) {
        Ok(draft) => {
            let id = recipe_db::create_recipe(&state.db, &draft).await?;
            Ok(Redirect::to(&format!("/recipes/{}", id.get())).into_response())
        }
        Err(errors) => {
            let page = FormPage::new_recipe(form, *errors);
            Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
        }
    }
}

/// `GET /recipes/{id}/edit`: the form, pre-filled with the recipe.
pub async fn edit(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Html<String>, AppError> {
    let id = parse_id(&id)?;
    let stored = recipe_db::get_recipe(&state.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let page = FormPage::edit_recipe(id, form_for(&stored.recipe), FieldErrors::default());
    Ok(Html(page.render()?))
}

/// `POST /recipes/{id}`: saves the recipe and redirects to it, or shows the
/// form again with 422 and everything typed. Unchanged ingredient lines keep
/// their food matches. A missing recipe is a 404, even for an invalid form
/// or a body that isn't a form.
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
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
            let page = FormPage::edit_recipe(id, form, *errors);
            Ok((StatusCode::UNPROCESSABLE_ENTITY, Html(page.render()?)).into_response())
        }
    }
}
