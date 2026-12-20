//! Authentication through a forward-auth proxy (Authelia behind Traefik).
//!
//! In forward mode the proxy asks Authelia about every request and passes the
//! signed-in user in the `Remote-User` and `Remote-Name` headers. The app
//! trusts them: the pod must only be reachable through the proxy, which
//! overwrites the headers. [`require_user`] turns them into a [`CurrentUser`]
//! request extension, or rejects the request with a 401.

use std::convert::Infallible;
use std::future;

use axum::extract::{FromRequestParts, Request, State};
use axum::http::HeaderMap;
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::Response;

use crate::error::AppError;
use crate::routes::AppState;

/// How requests are authenticated, from `AUTH_DISABLED` and `AUTH_LOGOUT_URL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    /// No login: every request runs as the single user `local`.
    Disabled,
    /// The proxy passes the signed-in user in the `Remote-User` and
    /// `Remote-Name` headers.
    Forward { logout_url: Option<String> },
}

/// The user a request runs as, set as a request extension by
/// [`require_user`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentUser {
    /// The Authelia username, which keys future per-user data.
    pub username: String,
    /// The name to show, which falls back to the username.
    pub display_name: String,
}

/// The user when authentication is disabled.
const LOCAL_USER: &str = "local";

/// Finds the request's user from the headers, or `None` if forward mode has
/// no usable `Remote-User`.
///
/// In disabled mode the headers are ignored and the user is `local`.
#[must_use]
pub fn current_user(auth: &Auth, headers: &HeaderMap) -> Option<CurrentUser> {
    match auth {
        Auth::Disabled => Some(CurrentUser {
            username: LOCAL_USER.to_owned(),
            display_name: LOCAL_USER.to_owned(),
        }),
        Auth::Forward { .. } => {
            let username = header_text(headers, "remote-user")?;
            let display_name = header_text(headers, "remote-name").unwrap_or(username);
            Some(CurrentUser {
                username: username.to_owned(),
                display_name: display_name.to_owned(),
            })
        }
    }
}

/// A header's value as trimmed UTF-8 text, or `None` if it is missing, not
/// UTF-8 or empty.
///
/// `HeaderValue::to_str` accepts only visible ASCII, which would drop names
/// like "Åsa".
fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let value = headers.get(name)?;
    let text = std::str::from_utf8(value.as_bytes()).ok()?.trim();
    (!text.is_empty()).then_some(text)
}

/// Middleware that inserts the [`CurrentUser`] extension, or returns
/// [`AppError::Unauthorized`] if there is no user.
///
/// # Errors
///
/// [`AppError::Unauthorized`] when forward mode has no usable `Remote-User`.
pub async fn require_user(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Result<Response, AppError> {
    let user = current_user(&state.auth, request.headers()).ok_or(AppError::Unauthorized)?;
    request.extensions_mut().insert(user);
    Ok(next.run(request).await)
}

/// What `base.html` shows around a page's content: the signed-in account
/// in the footer. Every page template has a `layout` field, and handlers
/// take it as an extractor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// `None` when authentication is disabled or there is no user.
    pub account: Option<Account>,
}

/// The signed-in user in the footer, with the logout link if
/// `AUTH_LOGOUT_URL` is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub display_name: String,
    pub logout_url: Option<String>,
}

impl Layout {
    #[must_use]
    pub fn new(auth: &Auth, user: Option<&CurrentUser>) -> Self {
        let account = match auth {
            Auth::Disabled => None,
            Auth::Forward { logout_url } => user.map(|user| Account {
                display_name: user.display_name.clone(),
                logout_url: logout_url.clone(),
            }),
        };
        Self { account }
    }
}

/// Builds the layout from the [`CurrentUser`] extension that
/// [`require_user`] inserted.
impl FromRequestParts<AppState> for Layout {
    type Rejection = Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let layout = Self::new(&state.auth, parts.extensions.get::<CurrentUser>());
        future::ready(Ok(layout))
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn forward() -> Auth {
        Auth::Forward { logout_url: None }
    }

    fn headers(pairs: &[(&'static str, &[u8])]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for &(name, value) in pairs {
            headers.insert(name, HeaderValue::from_bytes(value).unwrap());
        }
        headers
    }

    fn user(username: &str, display_name: &str) -> CurrentUser {
        CurrentUser {
            username: username.to_owned(),
            display_name: display_name.to_owned(),
        }
    }

    #[test]
    fn forward_uses_remote_user_and_remote_name() {
        let headers = headers(&[("remote-user", b"alice"), ("remote-name", b"Alice")]);
        assert_eq!(
            current_user(&forward(), &headers),
            Some(user("alice", "Alice"))
        );
    }

    #[test]
    fn forward_with_a_logout_url_reads_the_same_headers() {
        let auth = Auth::Forward {
            logout_url: Some("https://auth.example.com/logout".to_owned()),
        };
        let headers = headers(&[("remote-user", b"alice"), ("remote-name", b"Alice")]);
        assert_eq!(current_user(&auth, &headers), Some(user("alice", "Alice")));
    }

    #[test]
    fn forward_without_a_usable_remote_user_has_no_user() {
        let cases: [&[(&'static str, &[u8])]; 5] = [
            &[],
            &[("remote-name", b"Alice")],
            &[("remote-user", b"")],
            &[("remote-user", b"  \t ")],
            &[("remote-user", b"\xff\xfe"), ("remote-name", b"Alice")],
        ];
        for case in cases {
            assert_eq!(current_user(&forward(), &headers(case)), None, "{case:?}");
        }
    }

    #[test]
    fn forward_trims_the_username_and_the_name() {
        let headers = headers(&[("remote-user", b" alice "), ("remote-name", b" Alice ")]);
        assert_eq!(
            current_user(&forward(), &headers),
            Some(user("alice", "Alice"))
        );
    }

    #[test]
    fn forward_falls_back_to_the_username_without_a_usable_name() {
        let cases: [&[(&'static str, &[u8])]; 4] = [
            &[("remote-user", b"alice")],
            &[("remote-user", b"alice"), ("remote-name", b"")],
            &[("remote-user", b"alice"), ("remote-name", b"   ")],
            &[("remote-user", b"alice"), ("remote-name", b"\xff\xfe")],
        ];
        for case in cases {
            assert_eq!(
                current_user(&forward(), &headers(case)),
                Some(user("alice", "alice")),
                "{case:?}"
            );
        }
    }

    #[test]
    fn forward_keeps_a_non_ascii_name() {
        let headers = headers(&[
            ("remote-user", "åsa".as_bytes()),
            ("remote-name", "Åsa Öberg".as_bytes()),
        ]);
        assert_eq!(
            current_user(&forward(), &headers),
            Some(user("åsa", "Åsa Öberg"))
        );
    }

    #[test]
    fn disabled_is_local_without_headers() {
        assert_eq!(
            current_user(&Auth::Disabled, &HeaderMap::new()),
            Some(user("local", "local"))
        );
    }

    #[test]
    fn layout_shows_the_account_in_forward_mode() {
        let auth = Auth::Forward {
            logout_url: Some("https://auth.example.com/logout".to_owned()),
        };
        assert_eq!(
            Layout::new(&auth, Some(&user("alice", "Alice"))),
            Layout {
                account: Some(Account {
                    display_name: "Alice".to_owned(),
                    logout_url: Some("https://auth.example.com/logout".to_owned()),
                }),
            }
        );
    }

    #[test]
    fn layout_has_no_account_without_a_user_or_when_disabled() {
        assert_eq!(Layout::new(&forward(), None), Layout { account: None });
        assert_eq!(
            Layout::new(&Auth::Disabled, Some(&user("local", "local"))),
            Layout { account: None }
        );
    }

    #[test]
    fn disabled_ignores_the_headers() {
        let headers = headers(&[("remote-user", b"alice"), ("remote-name", b"Alice")]);
        assert_eq!(
            current_user(&Auth::Disabled, &headers),
            Some(user("local", "local"))
        );
    }
}
