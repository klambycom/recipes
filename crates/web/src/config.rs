//! Configuration from environment variables.

use std::env;
use std::ffi::OsString;
use std::net::{AddrParseError, SocketAddr};
use std::path::PathBuf;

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

        Ok(Self {
            listen_addr,
            database_path,
            log_format,
        })
    }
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
}
