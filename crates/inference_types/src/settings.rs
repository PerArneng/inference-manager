use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    SettingsError, DEFAULT_INFERENCE_DIR, DEFAULT_MANAGER_HOST, DEFAULT_MANAGER_PORT,
    DEFAULT_NODE_ICON, DEFAULT_NODE_NAME, DEFAULT_STOP_TIMEOUT_SECS,
};

/// Optional YAML configuration file (`manager.yaml` / `--config`) for `inference-manager`.
///
/// Environment variables and CLI flags override values specified here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerFileConfig {
    #[serde(default)]
    pub inference_dir: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub stop_timeout_secs: Option<u64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub peers: Option<Vec<String>>,
}

impl ManagerFileConfig {
    /// Parse a YAML configuration string into [`ManagerFileConfig`].
    pub fn parse_yaml(raw: &str) -> Result<Self, SettingsError> {
        if raw.trim().is_empty() {
            return Ok(Self::default());
        }
        serde_yaml_ng::from_str(raw).map_err(|err| SettingsError::InvalidConfigFile {
            message: err.to_string(),
        })
    }
}

/// Normalize peer base URLs by trimming whitespace, stripping trailing `/`,
/// skipping empty entries, and deduplicating while preserving first-seen order.
pub fn normalize_peer_urls(raw_urls: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut normalized = Vec::new();
    for raw in raw_urls {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let owned = trimmed.to_string();
        if seen.insert(owned.clone()) {
            normalized.push(owned);
        }
    }
    normalized
}

/// Runtime settings for `inference-manager`, parsed purely from an optional
/// config file and variable lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub inference_dir: String,
    pub host: String,
    pub port: u16,
    pub stop_timeout_secs: u64,
    pub node_name: String,
    pub node_icon: String,
    pub peers: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            inference_dir: DEFAULT_INFERENCE_DIR.to_string(),
            host: DEFAULT_MANAGER_HOST.to_string(),
            port: DEFAULT_MANAGER_PORT,
            stop_timeout_secs: DEFAULT_STOP_TIMEOUT_SECS,
            node_name: DEFAULT_NODE_NAME.to_string(),
            node_icon: DEFAULT_NODE_ICON.to_string(),
            peers: Vec::new(),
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
    /// - `INFERENCE_MANAGER_NAME` (defaults to `inference-manager`)
    /// - `INFERENCE_MANAGER_ICON` (defaults to `auto`)
    /// - `INFERENCE_MANAGER_PEERS` (comma-separated list of peer base URLs)
    pub fn from_vars(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, SettingsError> {
        Self::from_file_and_vars(None, lookup)
    }

    /// Parse `Settings` by layering environment variables over an optional
    /// [`ManagerFileConfig`] and built-in defaults.
    pub fn from_file_and_vars(
        file: Option<&ManagerFileConfig>,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, SettingsError> {
        let home = lookup("HOME");

        let inference_dir = match lookup("INFERENCE_MANAGER_DIR") {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(SettingsError::EmptyValue {
                        key: "INFERENCE_MANAGER_DIR",
                    });
                }
                expand_tilde(trimmed, home.as_deref())
            }
            None => match file.and_then(|f| f.inference_dir.as_deref()) {
                Some(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        return Err(SettingsError::EmptyValue {
                            key: "INFERENCE_MANAGER_DIR",
                        });
                    }
                    expand_tilde(trimmed, home.as_deref())
                }
                None => expand_tilde(DEFAULT_INFERENCE_DIR, home.as_deref()),
            },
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
            None => match file.and_then(|f| f.host.as_deref()) {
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
            },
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
            None => match file.and_then(|f| f.port) {
                Some(0) => {
                    return Err(SettingsError::OutOfRange {
                        key: "INFERENCE_MANAGER_PORT",
                        value: "0".to_string(),
                        expected: "1..=65535",
                    });
                }
                Some(p) => p,
                None => DEFAULT_MANAGER_PORT,
            },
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
            None => match file.and_then(|f| f.stop_timeout_secs) {
                Some(0) => {
                    return Err(SettingsError::OutOfRange {
                        key: "INFERENCE_MANAGER_STOP_TIMEOUT_SECS",
                        value: "0".to_string(),
                        expected: ">= 1",
                    });
                }
                Some(t) => t,
                None => DEFAULT_STOP_TIMEOUT_SECS,
            },
        };

        let node_name = match lookup("INFERENCE_MANAGER_NAME") {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(SettingsError::EmptyValue {
                        key: "INFERENCE_MANAGER_NAME",
                    });
                }
                trimmed.to_string()
            }
            None => match file.and_then(|f| f.name.as_deref()) {
                Some(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        return Err(SettingsError::EmptyValue {
                            key: "INFERENCE_MANAGER_NAME",
                        });
                    }
                    trimmed.to_string()
                }
                None => DEFAULT_NODE_NAME.to_string(),
            },
        };

        let node_icon = match lookup("INFERENCE_MANAGER_ICON") {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(SettingsError::EmptyValue {
                        key: "INFERENCE_MANAGER_ICON",
                    });
                }
                trimmed.to_string()
            }
            None => match file.and_then(|f| f.icon.as_deref()) {
                Some(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        return Err(SettingsError::EmptyValue {
                            key: "INFERENCE_MANAGER_ICON",
                        });
                    }
                    trimmed.to_string()
                }
                None => DEFAULT_NODE_ICON.to_string(),
            },
        };

        let peers = match lookup("INFERENCE_MANAGER_PEERS") {
            Some(raw) => normalize_peer_urls(raw.split(',').map(str::to_string)),
            None => match file.and_then(|f| f.peers.as_ref()) {
                Some(list) => normalize_peer_urls(list.iter().cloned()),
                None => Vec::new(),
            },
        };

        Ok(Self {
            inference_dir,
            host,
            port,
            stop_timeout_secs,
            node_name,
            node_icon,
            peers,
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
        assert_eq!(settings.node_name, "inference-manager");
        assert_eq!(settings.node_icon, "auto");
        assert!(settings.peers.is_empty());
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
            ("INFERENCE_MANAGER_NAME", "gpu-host-a"),
            ("INFERENCE_MANAGER_ICON", "nvidia"),
            (
                "INFERENCE_MANAGER_PEERS",
                " http://gpu-host-b.local:1337/ , http://gpu-host-c.local:1337/// , http://gpu-host-b.local:1337 , ",
            ),
        ]))
        .expect("custom settings");

        assert_eq!(settings.inference_dir, "/home/example/models");
        assert_eq!(settings.host, "127.0.0.1");
        assert_eq!(settings.port, 8080);
        assert_eq!(settings.stop_timeout_secs, 25);
        assert_eq!(settings.node_name, "gpu-host-a");
        assert_eq!(settings.node_icon, "nvidia");
        assert_eq!(
            settings.peers,
            vec![
                "http://gpu-host-b.local:1337".to_string(),
                "http://gpu-host-c.local:1337".to_string(),
            ]
        );
    }

    #[test]
    fn parses_manager_file_config_and_env_overrides_file() {
        let yaml = r#"
inferenceDir: ~/file-models
host: 127.0.0.1
port: 1444
stopTimeoutSecs: 20
name: File Host
icon: amd
peers:
  - http://peer-a.local:1337/
  - http://peer-b.local:1337
  - http://peer-a.local:1337
"#;
        let file_cfg = ManagerFileConfig::parse_yaml(yaml).expect("parse manager.yaml");

        // File values alone
        let from_file =
            Settings::from_file_and_vars(Some(&file_cfg), lookup_from(&[("HOME", "/srv/user")]))
                .expect("settings from file");
        assert_eq!(from_file.inference_dir, "/srv/user/file-models");
        assert_eq!(from_file.host, "127.0.0.1");
        assert_eq!(from_file.port, 1444);
        assert_eq!(from_file.stop_timeout_secs, 20);
        assert_eq!(from_file.node_name, "File Host");
        assert_eq!(from_file.node_icon, "amd");
        assert_eq!(
            from_file.peers,
            vec![
                "http://peer-a.local:1337".to_string(),
                "http://peer-b.local:1337".to_string(),
            ]
        );

        // Env overrides file values selectively
        let merged = Settings::from_file_and_vars(
            Some(&file_cfg),
            lookup_from(&[
                ("HOME", "/srv/user"),
                ("INFERENCE_MANAGER_NAME", "Env Host"),
                ("INFERENCE_MANAGER_PORT", "1555"),
                ("INFERENCE_MANAGER_PEERS", "http://peer-c.local:1337/"),
            ]),
        )
        .expect("merged settings");
        assert_eq!(merged.inference_dir, "/srv/user/file-models");
        assert_eq!(merged.host, "127.0.0.1");
        assert_eq!(merged.port, 1555);
        assert_eq!(merged.stop_timeout_secs, 20);
        assert_eq!(merged.node_name, "Env Host");
        assert_eq!(merged.node_icon, "amd");
        assert_eq!(merged.peers, vec!["http://peer-c.local:1337".to_string()]);
    }

    #[test]
    fn parses_empty_yaml_as_default_and_rejects_malformed_yaml() {
        let empty = ManagerFileConfig::parse_yaml("   \n").expect("empty yaml");
        assert_eq!(empty, ManagerFileConfig::default());

        let err = ManagerFileConfig::parse_yaml("peers: [unterminated")
            .expect_err("malformed yaml should fail");
        assert!(matches!(err, SettingsError::InvalidConfigFile { .. }));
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
    fn rejects_empty_node_name_and_icon() {
        let name_err = Settings::from_vars(lookup_from(&[("INFERENCE_MANAGER_NAME", "  ")]))
            .expect_err("empty name should fail");
        assert_eq!(
            name_err,
            SettingsError::EmptyValue {
                key: "INFERENCE_MANAGER_NAME"
            }
        );

        let icon_err = Settings::from_vars(lookup_from(&[("INFERENCE_MANAGER_ICON", "")]))
            .expect_err("empty icon should fail");
        assert_eq!(
            icon_err,
            SettingsError::EmptyValue {
                key: "INFERENCE_MANAGER_ICON"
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

    #[test]
    fn rejects_zero_port_in_file_config() {
        let cfg = ManagerFileConfig {
            port: Some(0),
            ..ManagerFileConfig::default()
        };
        let err = Settings::from_file_and_vars(Some(&cfg), lookup_from(&[]))
            .expect_err("zero port in file should fail");
        assert_eq!(
            err,
            SettingsError::OutOfRange {
                key: "INFERENCE_MANAGER_PORT",
                value: "0".to_string(),
                expected: "1..=65535",
            }
        );
    }
}
