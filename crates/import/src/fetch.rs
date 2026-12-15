//! Fetches a web page as text, within [`Limits`]. The call blocks, so async
//! code runs it with `tokio::task::spawn_blocking`.

use std::time::Duration;

/// How long and how large a fetch may be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// The total time for the whole fetch, redirects and body included.
    pub timeout: Duration,
    /// The most redirects followed. One more is an error.
    pub max_redirects: u32,
    /// The largest body read. A larger body is an error.
    pub max_body_bytes: u64,
}

impl Default for Limits {
    /// 15 seconds, 5 redirects and 5 MB.
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(15),
            max_redirects: 5,
            max_body_bytes: 5 * 1024 * 1024,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    /// The URL isn't an `http` or `https` URL, or ureq can't use it.
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    /// The request failed: no connection, a timeout, too many redirects, or
    /// a broken response.
    #[error("request failed: {0}")]
    Transport(#[source] ureq::Error),
    /// The server answered with a status other than 2xx.
    #[error("the server answered with status {0}")]
    Status(u16),
    /// The body is larger than [`Limits::max_body_bytes`].
    #[error("the page is larger than {0} bytes")]
    TooLarge(u64),
}

/// Fetches `url` with a `GET` and returns its body as text. Bytes that
/// aren't UTF-8 become `?`.
///
/// # Errors
///
/// [`FetchError::InvalidUrl`] before any request if the trimmed URL doesn't
/// start with `http://` or `https://` (in any letter case), or if ureq
/// rejects it. [`FetchError::Transport`], [`FetchError::Status`] or
/// [`FetchError::TooLarge`] if the request fails.
pub fn fetch(url: &str, user_agent: &str, limits: &Limits) -> Result<String, FetchError> {
    let url = url.trim();
    if !has_http_scheme(url) {
        return Err(FetchError::InvalidUrl(url.to_owned()));
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(limits.timeout))
        .max_redirects(limits.max_redirects)
        .http_status_as_error(false)
        .user_agent(user_agent)
        .build()
        .into();

    let mut response = agent.get(url).call().map_err(|error| match error {
        ureq::Error::Http(_) | ureq::Error::BadUri(_) => FetchError::InvalidUrl(url.to_owned()),
        error => FetchError::Transport(error),
    })?;

    let status = response.status();
    if !status.is_success() {
        return Err(FetchError::Status(status.as_u16()));
    }

    response
        .body_mut()
        .with_config()
        .limit(limits.max_body_bytes)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|error| match error {
            ureq::Error::BodyExceedsLimit(_) => FetchError::TooLarge(limits.max_body_bytes),
            error => FetchError::Transport(error),
        })
}

/// Whether `url` starts with `http://` or `https://`, in any letter case.
fn has_http_scheme(url: &str) -> bool {
    ["http://", "https://"].iter().any(|prefix| {
        url.get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_limits() {
        assert_eq!(
            Limits::default(),
            Limits {
                timeout: Duration::from_secs(15),
                max_redirects: 5,
                max_body_bytes: 5_242_880,
            }
        );
    }

    #[test]
    fn http_schemes_in_any_case() {
        for url in [
            "http://example.com",
            "https://example.com",
            "HTTPS://example.com",
            "Http://",
        ] {
            assert!(has_http_scheme(url), "{url}");
        }
        for url in [
            "ftp://example.com",
            "example.com",
            "https:/example.com",
            "httpx://example.com",
            "",
            "å",
        ] {
            assert!(!has_http_scheme(url), "{url}");
        }
    }
}
