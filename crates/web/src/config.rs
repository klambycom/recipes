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
    /// `LOG_FORMAT`: `json` for JSON logs, anything else for text.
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
            Some("json") => LogFormat::Json,
            _ => LogFormat::Text,
        };

        Ok(Self {
            listen_addr,
            database_path,
            log_format,
        })
    }
}
