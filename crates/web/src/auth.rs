//! Authentication through a forward-auth proxy (Authelia behind Traefik).

/// How requests are authenticated, from `AUTH_DISABLED` and `AUTH_LOGOUT_URL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    /// No login: every request runs as the single user `local`.
    Disabled,
    /// The proxy passes the signed-in user in the `Remote-User` and
    /// `Remote-Name` headers.
    Forward { logout_url: Option<String> },
}
