use crate::{
    SettingsError, DEFAULT_INFERENCE_DIR, DEFAULT_MANAGER_HOST, DEFAULT_MANAGER_PORT,
    DEFAULT_STOP_TIMEOUT_SECS,
};

/// Runtime settings for `inference-manager`, parsed purely from a variable lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub inference_dir: String,
    pub host: String,
    pub port: u16,
    pub stop_timeout_secs: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            inference_dir: DEFAULT_INFERENCE_DIR.to_string(),
            host: DEFAULT_MANAGER_HOST.to_string(),
            port: DEFAULT_MANAGER_PORT,
            stop_timeout_secs: DEFAULT_STOP_TIMEOUT_SECS,
        }
    }
}

impl Settings {
    /// Parse `Settings` from an injected environment variable lookup function.
    ///
    /// Recognized variables:
    /// - `INFERENCE_MANAGER_DIR` (defaults to `$HOME/inference` if `HOME` is set, else `~/inference`)
    /// - `INFERENCE_MANAGER_HOST` (defaults to `0.0.0.0`)
    /// - `INFERENCE_MANAGER_PORT` (defaults to `1337`, must be `1..=65535`)
    /// - `INFERENCE_MANAGER_STOP_TIMEOUT_SECS` (defaults to `10`, must be `>= 1`)
    pub fn from_vars(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, SettingsError> {
        let inference_dir = match lookup("INFERENCE_MANAGER_DIR") {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(SettingsError::EmptyValue {
                        key: "INFERENCE_MANAGER_DIR",
                    });
                }
                expand_tilde(trimmed, lookup("HOME").as_deref())
            }
            None => expand_tilde(DEFAULT_INFERENCE_DIR, lookup("HOME").as_deref()),
        };

        let host = match lookup("INFERENCE_MANAGER_HOST") {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(SettingsError::EmptyValue {
                        key: "INFERENCE_MANAGER_HOST",
                    });
                }
                trimmed.to_string()
            }
            None => DEFAULT_MANAGER_HOST.to_string(),
        };

        let port = match lookup("INFERENCE_MANAGER_PORT") {
            Some(raw) => {
                let trimmed = raw.trim();
                let parsed = trimmed
                    .parse::<u16>()
                    .map_err(|_| SettingsError::InvalidNumber {
                        key: "INFERENCE_MANAGER_PORT",
                        value: raw.clone(),
                    })?;
                if parsed == 0 {
                    return Err(SettingsError::OutOfRange {
                        key: "INFERENCE_MANAGER_PORT",
                        value: raw,
                        expected: "1..=65535",
                    });
                }
                parsed
            }
            None => DEFAULT_MANAGER_PORT,
        };

        let stop_timeout_secs = match lookup("INFERENCE_MANAGER_STOP_TIMEOUT_SECS") {
            Some(raw) => {
                let trimmed = raw.trim();
                let parsed = trimmed
                    .parse::<u64>()
                    .map_err(|_| SettingsError::InvalidNumber {
                        key: "INFERENCE_MANAGER_STOP_TIMEOUT_SECS",
                        value: raw.clone(),
                    })?;
                if parsed == 0 {
                    return Err(SettingsError::OutOfRange {
                        key: "INFERENCE_MANAGER_STOP_TIMEOUT_SECS",
                        value: raw,
                        expected: ">= 1",
                    });
                }
                parsed
            }
            None => DEFAULT_STOP_TIMEOUT_SECS,
        };

        Ok(Self {
            inference_dir,
            host,
            port,
            stop_timeout_secs,
        })
    }
}

fn expand_tilde(path: &str, home: Option<&str>) -> String {
    let Some(home_dir) = home.map(str::trim).filter(|h| !h.is_empty()) else {
        return path.to_string();
    };
    let home_trimmed = home_dir.trim_end_matches('/');
    if path == "~" {
        home_trimmed.to_string()
    } else if let Some(rest) = path.strip_prefix("~/") {
        format!("{home_trimmed}/{rest}")
    } else {
        path.to_string()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn lookup_from(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn defaults_without_env_vars() {
        let settings = Settings::from_vars(lookup_from(&[])).expect("default settings");
        assert_eq!(settings.inference_dir, "~/inference");
        assert_eq!(settings.host, "0.0.0.0");
        assert_eq!(settings.port, 1337);
        assert_eq!(settings.stop_timeout_secs, 10);
    }

    #[test]
    fn expands_home_for_default_inference_dir() {
        let settings =
            Settings::from_vars(lookup_from(&[("HOME", "/home/example/")])).expect("with HOME");
        assert_eq!(settings.inference_dir, "/home/example/inference");
    }

    #[test]
    fn parses_custom_values_and_expands_tilde() {
        let settings = Settings::from_vars(lookup_from(&[
            ("HOME", "/home/example"),
            ("INFERENCE_MANAGER_DIR", "~/models"),
            ("INFERENCE_MANAGER_HOST", "127.0.0.1"),
            ("INFERENCE_MANAGER_PORT", "8080"),
            ("INFERENCE_MANAGER_STOP_TIMEOUT_SECS", "25"),
        ]))
        .expect("custom settings");

        assert_eq!(settings.inference_dir, "/home/example/models");
        assert_eq!(settings.host, "127.0.0.1");
        assert_eq!(settings.port, 8080);
        assert_eq!(settings.stop_timeout_secs, 25);
    }

    #[test]
    fn rejects_empty_dir() {
        let err = Settings::from_vars(lookup_from(&[("INFERENCE_MANAGER_DIR", "   ")]))
            .expect_err("empty dir should fail");
        assert_eq!(
            err,
            SettingsError::EmptyValue {
                key: "INFERENCE_MANAGER_DIR"
            }
        );
    }

    #[test]
    fn rejects_empty_host() {
        let err = Settings::from_vars(lookup_from(&[("INFERENCE_MANAGER_HOST", "")]))
            .expect_err("empty host should fail");
        assert_eq!(
            err,
            SettingsError::EmptyValue {
                key: "INFERENCE_MANAGER_HOST"
            }
        );
    }

    #[test]
    fn rejects_invalid_port() {
        let err = Settings::from_vars(lookup_from(&[("INFERENCE_MANAGER_PORT", "not-a-port")]))
            .expect_err("non-numeric port should fail");
        assert_eq!(
            err,
            SettingsError::InvalidNumber {
                key: "INFERENCE_MANAGER_PORT",
                value: "not-a-port".to_string(),
            }
        );
    }

    #[test]
    fn rejects_zero_port() {
        let err = Settings::from_vars(lookup_from(&[("INFERENCE_MANAGER_PORT", "0")]))
            .expect_err("port 0 should fail");
        assert_eq!(
            err,
            SettingsError::OutOfRange {
                key: "INFERENCE_MANAGER_PORT",
                value: "0".to_string(),
                expected: "1..=65535",
            }
        );
    }

    #[test]
    fn rejects_zero_stop_timeout() {
        let err = Settings::from_vars(lookup_from(&[("INFERENCE_MANAGER_STOP_TIMEOUT_SECS", "0")]))
            .expect_err("zero timeout should fail");
        assert_eq!(
            err,
            SettingsError::OutOfRange {
                key: "INFERENCE_MANAGER_STOP_TIMEOUT_SECS",
                value: "0".to_string(),
                expected: ">= 1",
            }
        );
    }
}
