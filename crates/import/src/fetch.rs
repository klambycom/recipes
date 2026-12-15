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
    /// The entered URL isn't an `http` or `https` URL with a host.
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    /// The request failed: no connection, a timeout, too many redirects, a
    /// redirect that can't be followed, a broken response, or a user agent
    /// that isn't a valid header value.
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
/// start with `http://` or `https://` (in any letter case), isn't a valid
/// URI, or has no host. [`FetchError::Transport`], [`FetchError::Status`] or
/// [`FetchError::TooLarge`] if the request fails, including any error ureq
/// reports for a redirect target.
pub fn fetch(url: &str, user_agent: &str, limits: &Limits) -> Result<String, FetchError> {
    let url = url.trim();
    let uri = http_uri(url).ok_or_else(|| FetchError::InvalidUrl(url.to_owned()))?;

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(limits.timeout))
        .max_redirects(limits.max_redirects)
        .http_status_as_error(false)
        .build()
        .into();

    // A request header, not the agent's `user_agent` setting: ureq panics on
    // an invalid value there, but reports an error for a request header.
    // Redirects keep the header.
    let mut response = agent
        .get(uri)
        .header(ureq::http::header::USER_AGENT, user_agent)
        .call()
        .map_err(FetchError::Transport)?;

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

/// `url` as a URI, if it has an `http` or `https` scheme and a host. This is
/// checked before the request, so that every error ureq reports later is
/// about the request, not about the entered URL.
fn http_uri(url: &str) -> Option<ureq::http::Uri> {
    if !has_http_scheme(url) {
        return None;
    }
    let uri: ureq::http::Uri = url.parse().ok()?;
    uri.host()
        .is_some_and(|host| !host.is_empty())
        .then_some(uri)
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

    #[test]
    fn http_uris_need_a_valid_uri_with_a_host() {
        for url in [
            "http://example.com",
            "HTTPS://example.com/recept?id=1",
            "http://127.0.0.1:8080/",
        ] {
            assert!(http_uri(url).is_some(), "{url}");
        }
        for url in [
            "ftp://example.com",
            "http://",
            "http:///recept",
            "http://exa mple.com/",
        ] {
            assert!(http_uri(url).is_none(), "{url}");
        }
    }
}
