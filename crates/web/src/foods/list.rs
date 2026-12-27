//! The foods page, which lists and searches every food, with the panel of
//! the picked food, and the list fragment for the live search and "Show
//! more".

use std::collections::HashMap;

use askama::Template;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderName, HeaderValue};
use axum::response::{Html, IntoResponse, Response};
use recipe_domain::food::{Food, FoodId, FoodSource, search_words};
use serde::Deserialize;

use super::panel::Panel;
use crate::auth::Layout;
use crate::error::AppError;
use crate::numbers::{format_grams, format_kcal};
use crate::routes::AppState;

/// How many foods the foods page shows at a time.
const PAGE_SIZE: usize = 100;

/// The header that has htmx replace the URL in the address bar.
const HX_REPLACE_URL: HeaderName = HeaderName::from_static("hx-replace-url");

/// The query of `/foods` and `/foods/list`. The fields are strings, so that
/// a malformed number falls back to its default instead of rejecting the
/// request.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListQuery {
    q: String,
    food: String,
    shown: String,
    offset: String,
    mine: String,
}

impl ListQuery {
    /// The query, or an empty query if it can't be read, such as one with a
    /// repeated field.
    fn read(query: Result<Query<Self>, QueryRejection>) -> Self {
        query.map_or_default(|Query(query)| query)
    }

    /// How many foods to show from the start of the list: `shown`, or 100
    /// when it is missing, not a number or 0.
    fn shown(&self) -> usize {
        match self.shown.parse() {
            Ok(shown) if shown > 0 => shown,
            _ => PAGE_SIZE,
        }
    }

    /// Where the next foods for "Show more" start, if `offset` is a number.
    fn offset(&self) -> Option<usize> {
        self.offset.parse().ok()
    }

    /// The picked food, if `food` is a number. It may not be in the list.
    fn food(&self) -> Option<FoodId> {
        self.food.parse().ok().map(FoodId::new)
    }

    /// Whether only manual foods are listed: `mine=1`. Any other value is
    /// off.
    fn mine(&self) -> bool {
        self.mine == "1"
    }
}

/// What the links in the list keep: the query, the "My foods" filter and
/// the picked food.
#[derive(Clone, Copy)]
struct ListState<'a> {
    q: &'a str,
    mine: bool,
    food: Option<FoodId>,
}

/// Every food that matches a query, before the shown slice is taken.
struct Matches {
    foods: Vec<Food>,
    /// Whether the query has a word to search for. Without one, every food
    /// is listed A–Ö.
    searched: bool,
    /// Whether only manual foods are listed.
    mine: bool,
}

impl Matches {
    /// The ranked matches of `q`, or every food A–Ö when `q` has no word of
    /// at least 3 characters (see [`search_words`]), only the manual ones
    /// when `mine` is set. Removed foods are left out.
    async fn find(state: &AppState, q: &str, mine: bool) -> Result<Self, AppError> {
        let searched = !search_words(q).is_empty();
        let mut foods = if searched {
            recipe_db::search_foods(&state.db, q, usize::MAX).await?
        } else {
            recipe_db::list_foods(&state.db).await?
        };
        if mine {
            foods.retain(|food| food.source == FoodSource::Manual);
        }
        Ok(Self {
            foods,
            searched,
            mine,
        })
    }

    /// Whether the list leaves out some foods, so its length isn't the
    /// number of foods.
    const fn filtered(&self) -> bool {
        self.searched || self.mine
    }
}

#[derive(Template)]
#[template(path = "foods/index.html")]
struct Index {
    q: String,
    /// Whether the "My foods" box is ticked.
    mine: bool,
    /// The number of foods, as "2,606 foods".
    all: String,
    list: List,
    /// The food in the panel, for the search form to keep.
    food: Option<i64>,
    /// The panel, or `None` when nothing matches.
    panel: Option<Panel>,
    /// Whether the phone sheet starts open: only when `food` named a food
    /// in the list.
    open: bool,
    layout: Layout,
}

/// The list: the count and column labels, the shown rows and "Show more",
/// or a message when nothing matches.
#[derive(Template)]
#[template(path = "foods/list.html")]
struct List {
    q: String,
    searched: bool,
    mine: bool,
    /// The count above the rows, as "All 2,606 foods, A–Ö", "48 foods" or
    /// "3 foods of your own, A–Ö".
    label: String,
    rows: Rows,
}

impl List {
    fn new(
        query: &ListQuery,
        state: ListState<'_>,
        matches: &Matches,
        recipes: &HashMap<FoodId, u32>,
    ) -> Self {
        let count = foods_text(matches.foods.len());
        Self {
            q: query.q.clone(),
            searched: matches.searched,
            mine: matches.mine,
            label: match (matches.mine, matches.searched) {
                (true, true) => format!("{count} of your own"),
                (true, false) => format!("{count} of your own, A–Ö"),
                (false, true) => count,
                (false, false) => format!("All {count}, A–Ö"),
            },
            rows: Rows::new(&matches.foods, 0, query.shown(), state, recipes),
        }
    }
}

/// Some rows of the list, and "Show more" if more foods follow them.
#[derive(Template)]
#[template(path = "foods/rows.html")]
struct Rows {
    rows: Vec<Row>,
    more: Option<More>,
}

impl Rows {
    /// The rows from `start` up to `shown` of `foods`, which may be past the
    /// end. A `start` past the end gives no rows. The rows link to the page
    /// with `shown` foods shown, as asked even past the end, and the picked
    /// food's row is marked.
    fn new(
        foods: &[Food],
        start: usize,
        shown: usize,
        state: ListState<'_>,
        recipes: &HashMap<FoodId, u32>,
    ) -> Self {
        let total = foods.len();
        let end = shown.min(total);
        let rows = foods
            .get(start..end)
            .unwrap_or_default()
            .iter()
            .map(|food| Row::new(food, state, shown, recipes))
            .collect();
        let more = (end < total).then(|| More {
            count: PAGE_SIZE.min(total - end),
            total: foods_text(total),
            href: list_url("/foods", state, Some(("shown", end + PAGE_SIZE))),
            fragment: list_url("/foods/list", state, Some(("offset", end))),
        });
        Self { rows, more }
    }
}

/// A food in the list, with its values per 100 g.
struct Row {
    id: i64,
    name: String,
    /// The page with this food picked.
    href: String,
    /// Whether this is the picked food.
    current: bool,
    /// The number of recipes that use the food, 0 for none.
    recipes: u32,
    /// Whether the food was added by hand, for the "My food" badge.
    manual: bool,
    kcal: String,
    protein: String,
}

impl Row {
    fn new(
        food: &Food,
        state: ListState<'_>,
        shown: usize,
        recipes: &HashMap<FoodId, u32>,
    ) -> Self {
        let picked = ListState {
            food: Some(food.id),
            ..state
        };
        Self {
            id: food.id.get(),
            name: food.name.clone(),
            href: list_url("/foods", picked, Some(("shown", shown))),
            current: state.food == Some(food.id),
            recipes: recipes.get(&food.id).copied().unwrap_or(0),
            manual: food.source == FoodSource::Manual,
            kcal: format_kcal(food.nutrients.kcal()),
            protein: format_grams(food.nutrients.protein_g()),
        }
    }
}

/// "Show N more of M foods": a link to the page with more foods shown, and
/// the URL of the next rows for htmx.
struct More {
    count: usize,
    total: String,
    href: String,
    fragment: String,
}

/// `path` with the query `q`, `mine=1` and the picked food, each left out
/// when there is none, and maybe one more parameter.
fn list_url(path: &str, state: ListState<'_>, param: Option<(&str, usize)>) -> String {
    let food = state.food.map(|food| food.get().to_string());
    let param = param.map(|(key, value)| (key, value.to_string()));
    let mut params = Vec::new();
    if !state.q.is_empty() {
        params.push(("q", state.q));
    }
    if state.mine {
        params.push(("mine", "1"));
    }
    if let Some(food) = &food {
        params.push(("food", food));
    }
    if let Some((key, value)) = &param {
        params.push((key, value));
    }
    if params.is_empty() {
        return path.to_owned();
    }
    let query = serde_urlencoded::to_string(params).expect("string pairs always encode");
    format!("{path}?{query}")
}

/// A number of foods, with thousands separated by commas: "1 food",
/// "2,606 foods".
fn foods_text(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    let noun = if count == 1 { "food" } else { "foods" };
    format!("{text} {noun}")
}

/// `GET /foods?q=…&mine=1&food=…&shown=…`: the search field and the list,
/// the first `shown` foods (100 by default) of the matches of `q`, or of
/// every food A–Ö when `q` has nothing to search for, only the manual ones
/// with `mine=1`, and the panel of the food `food`. When `food` isn't in
/// the list, the panel has the list's first food, and the phone sheet
/// starts closed. The header always counts every food.
pub async fn index(
    State(state): State<AppState>,
    query: Result<Query<ListQuery>, QueryRejection>,
    layout: Layout,
) -> Result<Html<String>, AppError> {
    let query = ListQuery::read(query);
    let matches = Matches::find(&state, &query.q, query.mine()).await?;
    let all = if matches.filtered() {
        recipe_db::count_foods(&state.db).await?
    } else {
        matches.foods.len()
    };
    let requested = query
        .food()
        .and_then(|id| matches.foods.iter().find(|food| food.id == id));
    let open = requested.is_some();
    let picked = requested
        .or_else(|| matches.foods.first())
        .map(|food| food.id);
    let panel = match picked {
        Some(id) => {
            let stored = recipe_db::get_food(&state.db, id)
                .await?
                .ok_or(AppError::NotFound)?;
            Some(Panel::load(&state, &stored).await?)
        }
        None => None,
    };
    let recipes = recipe_db::count_recipes_by_food(&state.db).await?;
    let list_state = ListState {
        q: &query.q,
        mine: matches.mine,
        food: picked,
    };
    let page = Index {
        q: query.q.clone(),
        mine: matches.mine,
        all: foods_text(all),
        list: List::new(&query, list_state, &matches, &recipes),
        food: picked.map(FoodId::get),
        panel,
        open,
        layout,
    };
    Ok(Html(page.render()?))
}

/// `GET /foods/list?q=…&mine=1&food=…&shown=…`: the list for the live
/// search and the "My foods" box, as on [`index`], with the row of `food`
/// marked if it is in the list. It replaces the URL with the page's,
/// `/foods?q=…&mine=1&food=…`. With `offset=N` it is only the 100 rows from
/// `N` and the next "Show more", for "Show more" to replace itself with; an
/// offset past the end gives nothing.
pub async fn list(
    State(state): State<AppState>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Response, AppError> {
    let query = ListQuery::read(query);
    let matches = Matches::find(&state, &query.q, query.mine()).await?;
    let recipes = recipe_db::count_recipes_by_food(&state.db).await?;
    let list_state = ListState {
        q: &query.q,
        mine: matches.mine,
        food: query.food(),
    };
    if let Some(offset) = query.offset() {
        let rows = Rows::new(
            &matches.foods,
            offset,
            offset.saturating_add(PAGE_SIZE),
            list_state,
            &recipes,
        );
        return Ok(Html(rows.render()?).into_response());
    }
    let url = HeaderValue::try_from(list_url("/foods", list_state, None))
        .expect("URL-encoded text is a valid header value");
    let list = List::new(&query, list_state, &matches, &recipes);
    Ok(([(HX_REPLACE_URL, url)], Html(list.render()?)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foods_text_separates_thousands_with_commas() {
        assert_eq!(foods_text(0), "0 foods");
        assert_eq!(foods_text(1), "1 food");
        assert_eq!(foods_text(999), "999 foods");
        assert_eq!(foods_text(2_606), "2,606 foods");
        assert_eq!(foods_text(1_234_567), "1,234,567 foods");
    }

    #[test]
    fn list_url_leaves_out_an_empty_query_and_encodes_it() {
        let empty = ListState {
            q: "",
            mine: false,
            food: None,
        };
        assert_eq!(list_url("/foods", empty, None), "/foods");
        assert_eq!(
            list_url("/foods", empty, Some(("shown", 200))),
            "/foods?shown=200"
        );
        let state = ListState {
            q: "röd lök&",
            mine: false,
            food: Some(FoodId::new(7)),
        };
        assert_eq!(
            list_url("/foods/list", state, Some(("offset", 100))),
            "/foods/list?q=r%C3%B6d+l%C3%B6k%26&food=7&offset=100"
        );
        assert_eq!(
            list_url("/foods", ListState { q: "", ..state }, None),
            "/foods?food=7"
        );
        assert_eq!(
            list_url(
                "/foods",
                ListState {
                    mine: true,
                    ..state
                },
                None
            ),
            "/foods?q=r%C3%B6d+l%C3%B6k%26&mine=1&food=7"
        );
        assert_eq!(
            list_url(
                "/foods",
                ListState {
                    mine: true,
                    ..empty
                },
                None
            ),
            "/foods?mine=1"
        );
    }
}
