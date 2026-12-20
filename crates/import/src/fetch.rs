//! Fetches a web page as text, within [`Limits`]. The call blocks, so async
//! code runs it with `tokio::task::spawn_blocking`.
//!
//! Only public addresses are fetched: the agent's resolver checks every
//! address it resolves, for the first request and each redirect, and ureq
//! connects only to the addresses the resolver returned.

use std::net::IpAddr;
use std::time::Duration;

use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::address::is_public;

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
    /// The host, or a redirect target, resolved to an address that isn't
    /// public and isn't allowed: the first such address. Nothing was sent to
    /// it.
    #[error("the address {0} is not a public address")]
    Blocked(IpAddr),
}

/// Fetches `url` with a `GET` and returns its body as text. Bytes that
/// aren't UTF-8 become `?`.
///
/// Only public addresses (globally routable unicast; IPv4-mapped, NAT64
/// and 6to4 IPv6 addresses are judged by the IPv4 address they embed) and
/// exactly the addresses in `allowed` are connected to, for the URL and for
/// every redirect target. If a host resolves to any other address, the fetch
/// fails. Production passes `&[]`; tests allow their local server. The
/// environment's proxy settings are ignored.
///
/// # Errors
///
/// [`FetchError::InvalidUrl`] before any request if the trimmed URL doesn't
/// start with `http://` or `https://` (in any letter case), isn't a valid
/// URI, or has no host. [`FetchError::Blocked`] if the host or a redirect
/// target resolves to an address that is neither public nor allowed.
/// [`FetchError::Transport`], [`FetchError::Status`] or
/// [`FetchError::TooLarge`] if the request fails, including any error ureq
/// reports for a redirect target.
pub fn fetch(
    url: &str,
    user_agent: &str,
    limits: &Limits,
    allowed: &[IpAddr],
) -> Result<String, FetchError> {
    let url = url.trim();
    let uri = http_uri(url).ok_or_else(|| FetchError::InvalidUrl(url.to_owned()))?;

    // No proxy: with one, ureq leaves resolving the target to the proxy, and
    // the resolver would never see the target's addresses.
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(limits.timeout))
        .max_redirects(limits.max_redirects)
        .http_status_as_error(false)
        .proxy(None)
        .build();
    let resolver = GuardedResolver {
        inner: DefaultResolver::default(),
        allowed: allowed.to_vec(),
    };
    let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), resolver);

    // A request header, not the agent's `user_agent` setting: ureq panics on
    // an invalid value there, but reports an error for a request header.
    // Redirects keep the header.
    let mut response = agent
        .get(uri)
        .header(ureq::http::header::USER_AGENT, user_agent)
        .call()
        .map_err(call_error)?;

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

/// ureq's default resolver, refusing any address that is neither public nor
/// in `allowed`. A host with any such address is refused as a whole.
#[derive(Debug)]
struct GuardedResolver {
    inner: DefaultResolver,
    allowed: Vec<IpAddr>,
}

impl Resolver for GuardedResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addresses = self.inner.resolve(uri, config, timeout)?;
        match addresses
            .iter()
            .map(std::net::SocketAddr::ip)
            .find(|ip| !is_public(*ip) && !self.allowed.contains(ip))
        {
            Some(ip) => Err(ureq::Error::Other(Box::new(Blocked(ip)))),
            None => Ok(addresses),
        }
    }
}

/// The resolver's refusal, carried through ureq as [`ureq::Error::Other`].
#[derive(Debug, thiserror::Error)]
#[error("the address {0} is not a public address")]
struct Blocked(IpAddr);

/// The [`FetchError`] for an error from sending the request, redirects
/// included.
fn call_error(error: ureq::Error) -> FetchError {
    match error {
        ureq::Error::Other(inner) => match inner.downcast::<Blocked>() {
            Ok(blocked) => FetchError::Blocked(blocked.0),
            Err(inner) => FetchError::Transport(ureq::Error::Other(inner)),
        },
        error => FetchError::Transport(error),
    }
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
    fn a_blocked_address_from_the_resolver_is_a_blocked_error() {
        let ip = IpAddr::from([10, 0, 0, 1]);

        let error = call_error(ureq::Error::Other(Box::new(Blocked(ip))));
        assert!(
            matches!(error, FetchError::Blocked(blocked) if blocked == ip),
            "{error:?}"
        );

        let error = call_error(ureq::Error::Other(Box::new(std::io::Error::other("x"))));
        assert!(
            matches!(&error, FetchError::Transport(ureq::Error::Other(inner)) if inner.to_string() == "x"),
            "{error:?}"
        );

        let error = call_error(ureq::Error::HostNotFound);
        assert!(
            matches!(error, FetchError::Transport(ureq::Error::HostNotFound)),
            "{error:?}"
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
