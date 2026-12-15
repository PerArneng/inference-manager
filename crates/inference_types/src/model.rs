use serde::{Deserialize, Serialize};

use crate::{InferenceConfig, SystemTelemetry, ValidationIssue};

/// Lifecycle state of a discovered model entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelStatus {
    Stopped,
    Starting,
    Running,
    Invalid,
}

/// Metadata for a currently running managed inference process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningProcess {
    pub id: String,
    pub pid: u32,
    pub port: u16,
    pub started_at_unix_secs: u64,
    #[serde(default)]
    pub ready: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_logs: Vec<String>,
}

/// A discovered model directory under the inference root, together with its
/// validation state and (when enriched by `Engine`) live running state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntry {
    pub id: String,
    pub directory: String,
    pub config_path: String,
    pub valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<InferenceConfig>,
    #[serde(default)]
    pub issues: Vec<ValidationIssue>,
    pub status: ModelStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<RunningProcess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uptime_secs: Option<u64>,
    #[serde(default)]
    pub chat_available: bool,
}

impl ModelEntry {
    /// Construct a valid, stopped `ModelEntry` from a parsed config.
    pub fn valid(
        id: impl Into<String>,
        directory: impl Into<String>,
        config_path: impl Into<String>,
        config: InferenceConfig,
    ) -> Self {
        Self {
            id: id.into(),
            directory: directory.into(),
            config_path: config_path.into(),
            valid: true,
            config: Some(config),
            issues: Vec::new(),
            status: ModelStatus::Stopped,
            process: None,
            uptime_secs: None,
            chat_available: false,
        }
    }

    /// Construct an invalid `ModelEntry` with structured validation issues.
    pub fn invalid(
        id: impl Into<String>,
        directory: impl Into<String>,
        config_path: impl Into<String>,
        issues: Vec<ValidationIssue>,
    ) -> Self {
        Self {
            id: id.into(),
            directory: directory.into(),
            config_path: config_path.into(),
            valid: false,
            config: None,
            issues,
            status: ModelStatus::Invalid,
            process: None,
            uptime_secs: None,
            chat_available: false,
        }
    }
}

/// Combined status snapshot returned by `Engine::status`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemStatus {
    pub total_models: usize,
    pub valid_models: usize,
    pub invalid_models: usize,
    pub starting_models: usize,
    pub running_models: usize,
    pub loaded_models: Vec<ModelEntry>,
    pub telemetry: SystemTelemetry,
}
