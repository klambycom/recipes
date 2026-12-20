//! Configuration from environment variables.

use std::env;
use std::ffi::OsString;
use std::net::{AddrParseError, SocketAddr};
use std::path::PathBuf;

use axum::http::Uri;

use crate::auth::Auth;

const DEFAULT_LISTEN_ADDR: &str = "127.0.0.1:8080";
const DEFAULT_DATABASE_PATH: &str = "./data/recipe.db";

#[derive(Debug, Clone)]
pub struct Config {
    /// `LISTEN_ADDR`, for example `0.0.0.0:8080`.
    pub listen_addr: SocketAddr,
    /// `DATABASE_PATH`, the SQLite database file.
    pub database_path: PathBuf,
    /// `LOG_FORMAT`: `json` for JSON logs, `text` (the default) for text.
    pub log_format: LogFormat,
    /// `AUTH_DISABLED` (`true` or `false`, the default) and `AUTH_LOGOUT_URL`.
    pub auth: Auth,
    /// True when `AUTH_LOGOUT_URL` is set while auth is disabled, so the URL
    /// is ignored. `main.rs` logs a warning once tracing is set up.
    pub logout_url_ignored: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    Text,
    Json,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("environment variable {name} is not valid UTF-8")]
    NotUnicode { name: &'static str },

    #[error("environment variable {name} is empty")]
    Empty { name: &'static str },

    #[error("environment variable LISTEN_ADDR={value:?} is not a socket address")]
    ListenAddr {
        value: String,
        #[source]
        source: AddrParseError,
    },

    #[error("environment variable LOG_FORMAT={value:?} must be `json` or `text`")]
    LogFormat { value: String },

    #[error("environment variable AUTH_DISABLED={value:?} must be `true` or `false`")]
    AuthDisabled { value: String },

    #[error(
        "environment variable AUTH_LOGOUT_URL={value:?} must be an http:// or https:// URL with a host"
    )]
    LogoutUrl { value: String },
}

impl Config {
    /// Reads the configuration from the process environment, using defaults
    /// for local development where a variable is unset.
    ///
    /// # Errors
    ///
    /// Returns a [`ConfigError`] naming the variable if a value is invalid.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| env::var_os(name))
    }

    /// Like [`Config::from_env`], but reads variables through `lookup`.
    ///
    /// # Errors
    ///
    /// Returns a [`ConfigError`] naming the variable if a value is invalid.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<OsString>) -> Result<Self, ConfigError> {
        let var = |name: &'static str| -> Result<Option<String>, ConfigError> {
            lookup(name)
                .map(|value| {
                    value
                        .into_string()
                        .map_err(|_| ConfigError::NotUnicode { name })
                })
                .transpose()
        };

        let listen_addr = var("LISTEN_ADDR")?.unwrap_or_else(|| DEFAULT_LISTEN_ADDR.to_owned());
        let listen_addr = listen_addr
            .parse()
            .map_err(|source| ConfigError::ListenAddr {
                value: listen_addr,
                source,
            })?;

        let database_path =
            var("DATABASE_PATH")?.unwrap_or_else(|| DEFAULT_DATABASE_PATH.to_owned());
        if database_path.is_empty() {
            return Err(ConfigError::Empty {
                name: "DATABASE_PATH",
            });
        }
        let database_path = database_path.into();

        let log_format = match var("LOG_FORMAT")?.as_deref() {
            None | Some("text") => LogFormat::Text,
            Some("json") => LogFormat::Json,
            Some(value) => {
                return Err(ConfigError::LogFormat {
                    value: value.to_owned(),
                });
            }
        };

        let disabled = match var("AUTH_DISABLED")?.as_deref() {
            None | Some("false") => false,
            Some("true") => true,
            Some(value) => {
                return Err(ConfigError::AuthDisabled {
                    value: value.to_owned(),
                });
            }
        };

        // Validated in both modes, so a typo is caught before auth is enabled.
        let logout_url = var("AUTH_LOGOUT_URL")?
            .map(|value| {
                if is_http_url(&value) {
                    Ok(value)
                } else {
                    Err(ConfigError::LogoutUrl { value })
                }
            })
            .transpose()?;

        let logout_url_ignored = disabled && logout_url.is_some();
        let auth = if disabled {
            Auth::Disabled
        } else {
            Auth::Forward { logout_url }
        };

        Ok(Self {
            listen_addr,
            database_path,
            log_format,
            auth,
            logout_url_ignored,
        })
    }
}

/// Whether `value` is an absolute `http` or `https` URL with a host.
fn is_http_url(value: &str) -> bool {
    value.parse::<Uri>().is_ok_and(|uri| {
        matches!(uri.scheme_str(), Some("http" | "https"))
            && uri.host().is_some_and(|host| !host.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
        Config::from_lookup(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        })
    }

    #[test]
    fn defaults_when_unset() {
        let config = config(&[]).unwrap();
        assert_eq!(config.listen_addr, "127.0.0.1:8080".parse().unwrap());
        assert_eq!(config.database_path, PathBuf::from("./data/recipe.db"));
        assert_eq!(config.log_format, LogFormat::Text);
    }

    #[test]
    fn reads_set_values() {
        let config = config(&[
            ("LISTEN_ADDR", "0.0.0.0:9000"),
            ("DATABASE_PATH", "/data/recipe.db"),
            ("LOG_FORMAT", "json"),
        ])
        .unwrap();
        assert_eq!(config.listen_addr, "0.0.0.0:9000".parse().unwrap());
        assert_eq!(config.database_path, PathBuf::from("/data/recipe.db"));
        assert_eq!(config.log_format, LogFormat::Json);
    }

    #[test]
    fn invalid_listen_addr_names_variable_and_value() {
        let err = config(&[("LISTEN_ADDR", "localhost")]).unwrap_err();
        assert!(matches!(err, ConfigError::ListenAddr { .. }));
        let message = err.to_string();
        assert!(message.contains("LISTEN_ADDR"), "{message}");
        assert!(message.contains("\"localhost\""), "{message}");
    }

    #[test]
    fn empty_database_path_is_rejected() {
        let err = config(&[("DATABASE_PATH", "")]).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Empty {
                name: "DATABASE_PATH"
            }
        ));
        assert!(err.to_string().contains("DATABASE_PATH"));
    }

    #[test]
    fn log_format_text_and_json() {
        let text = config(&[("LOG_FORMAT", "text")]).unwrap();
        assert_eq!(text.log_format, LogFormat::Text);
        let json = config(&[("LOG_FORMAT", "json")]).unwrap();
        assert_eq!(json.log_format, LogFormat::Json);
    }

    #[test]
    fn other_log_formats_are_rejected_with_variable_and_value() {
        for value in ["JSON", "pretty", ""] {
            let err = config(&[("LOG_FORMAT", value)]).unwrap_err();
            assert!(matches!(err, ConfigError::LogFormat { .. }), "{value:?}");
            let message = err.to_string();
            assert!(message.contains("LOG_FORMAT"), "{message}");
            assert!(message.contains(&format!("{value:?}")), "{message}");
        }
    }

    #[test]
    fn auth_defaults_to_forward_without_logout_url() {
        let config = config(&[]).unwrap();
        assert_eq!(config.auth, Auth::Forward { logout_url: None });
        assert!(!config.logout_url_ignored);
    }

    #[test]
    fn auth_disabled_true_and_false() {
        let disabled = config(&[("AUTH_DISABLED", "true")]).unwrap();
        assert_eq!(disabled.auth, Auth::Disabled);
        assert!(!disabled.logout_url_ignored);
        let enabled = config(&[("AUTH_DISABLED", "false")]).unwrap();
        assert_eq!(enabled.auth, Auth::Forward { logout_url: None });
    }

    #[test]
    fn other_auth_disabled_values_are_rejected_with_variable_and_value() {
        for value in ["yes", "TRUE", "1", ""] {
            let err = config(&[("AUTH_DISABLED", value)]).unwrap_err();
            assert!(matches!(err, ConfigError::AuthDisabled { .. }), "{value:?}");
            let message = err.to_string();
            assert!(message.contains("AUTH_DISABLED"), "{message}");
            assert!(message.contains(&format!("{value:?}")), "{message}");
        }
    }

    #[test]
    fn logout_url_is_read_in_forward_mode() {
        for url in [
            "https://auth.example.com/logout",
            "http://auth.local:9091/logout?rd=https://recipes.example.com/",
        ] {
            let config = config(&[("AUTH_LOGOUT_URL", url)]).unwrap();
            assert_eq!(
                config.auth,
                Auth::Forward {
                    logout_url: Some(url.to_owned())
                }
            );
            assert!(!config.logout_url_ignored);
        }
    }

    #[test]
    fn logout_url_without_http_scheme_or_host_is_rejected() {
        for value in [
            "ftp://auth.example.com/logout",
            "auth.example.com/logout",
            "/logout",
            "https://",
            "https:///logout",
            "not a url",
            "",
        ] {
            let err = config(&[("AUTH_LOGOUT_URL", value)]).unwrap_err();
            assert!(matches!(err, ConfigError::LogoutUrl { .. }), "{value:?}");
            let message = err.to_string();
            assert!(message.contains("AUTH_LOGOUT_URL"), "{message}");
            assert!(message.contains(&format!("{value:?}")), "{message}");
        }
    }

    #[test]
    fn logout_url_is_ignored_while_auth_is_disabled() {
        let config = config(&[
            ("AUTH_DISABLED", "true"),
            ("AUTH_LOGOUT_URL", "https://auth.example.com/logout"),
        ])
        .unwrap();
        assert_eq!(config.auth, Auth::Disabled);
        assert!(config.logout_url_ignored);
    }

    #[test]
    fn invalid_logout_url_is_rejected_while_auth_is_disabled() {
        let err = config(&[
            ("AUTH_DISABLED", "true"),
            ("AUTH_LOGOUT_URL", "ftp://auth.example.com/logout"),
        ])
        .unwrap_err();
        assert!(matches!(err, ConfigError::LogoutUrl { .. }));
    }
}
