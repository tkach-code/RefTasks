//! Settings read from the environment (and `.env`). Defaults work on localhost.

use std::path::PathBuf;

/// App settings. The listen address comes from Leptos (`LEPTOS_SITE_ADDR`), not from here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// SQLite database file. Created, with its folder, if missing.
    pub database_path: PathBuf,
    /// Passkey domain (WebAuthn relying-party id), e.g. `localhost`.
    pub rp_id: String,
    /// Site address browsers use (WebAuthn relying-party origin), e.g. `http://localhost:3344`.
    pub rp_origin: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("{0} must not be empty")]
    Empty(&'static str),
    #[error("RP_ORIGIN must start with http:// or https://, got {0:?}")]
    BadOrigin(String),
}

pub const DEFAULT_DATABASE_PATH: &str = "data/task-board.db";
pub const DEFAULT_RP_ID: &str = "localhost";
pub const DEFAULT_RP_ORIGIN: &str = "http://localhost:3344";

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Build from any key lookup, so tests don't touch the process environment.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let get = |key: &str, default: &str| lookup(key).unwrap_or_else(|| default.to_string());

        let database_path = get("DATABASE_PATH", DEFAULT_DATABASE_PATH);
        let rp_id = get("RP_ID", DEFAULT_RP_ID);
        let rp_origin = get("RP_ORIGIN", DEFAULT_RP_ORIGIN);

        if database_path.trim().is_empty() {
            return Err(ConfigError::Empty("DATABASE_PATH"));
        }
        if rp_id.trim().is_empty() {
            return Err(ConfigError::Empty("RP_ID"));
        }
        if !(rp_origin.starts_with("http://") || rp_origin.starts_with("https://")) {
            return Err(ConfigError::BadOrigin(rp_origin));
        }

        Ok(Self {
            database_path: PathBuf::from(database_path),
            rp_id,
            rp_origin,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn defaults_work_on_localhost() {
        let config = Config::from_lookup(lookup(&[])).unwrap();
        assert_eq!(config.database_path, PathBuf::from(DEFAULT_DATABASE_PATH));
        assert_eq!(config.rp_id, "localhost");
        assert_eq!(config.rp_origin, "http://localhost:3344");
    }

    #[test]
    fn environment_overrides_defaults() {
        let config = Config::from_lookup(lookup(&[
            ("DATABASE_PATH", "other.db"),
            ("RP_ID", "board.example.com"),
            ("RP_ORIGIN", "https://board.example.com"),
        ]))
        .unwrap();
        assert_eq!(config.database_path, PathBuf::from("other.db"));
        assert_eq!(config.rp_id, "board.example.com");
        assert_eq!(config.rp_origin, "https://board.example.com");
    }

    #[test]
    fn rejects_bad_values() {
        assert_eq!(
            Config::from_lookup(lookup(&[("RP_ORIGIN", "localhost:3344")])),
            Err(ConfigError::BadOrigin("localhost:3344".into()))
        );
        assert_eq!(
            Config::from_lookup(lookup(&[("RP_ID", " ")])),
            Err(ConfigError::Empty("RP_ID"))
        );
        assert_eq!(
            Config::from_lookup(lookup(&[("DATABASE_PATH", "")])),
            Err(ConfigError::Empty("DATABASE_PATH"))
        );
    }
}
