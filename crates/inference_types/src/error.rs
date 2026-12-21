use thiserror::Error;

use crate::ValidationIssue;

/// Errors returned when parsing `Settings` from configuration variables.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SettingsError {
    #[error("setting `{key}` must not be empty")]
    EmptyValue { key: &'static str },

    #[error("setting `{key}` has invalid numeric value `{value}`")]
    InvalidNumber { key: &'static str, value: String },

    #[error("setting `{key}` value `{value}` is out of range (expected {expected})")]
    OutOfRange {
        key: &'static str,
        value: String,
        expected: &'static str,
    },

    #[error("invalid manager config file: {message}")]
    InvalidConfigFile { message: String },
}

/// Typed domain errors returned across core trait and facade boundaries.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainError {
    #[error("model `{id}` was not found")]
    ModelNotFound { id: String },

    #[error("model `{id}` has an invalid inference.yaml ({} issue(s))", issues.len())]
    InvalidModelConfig {
        id: String,
        issues: Vec<ValidationIssue>,
    },

    #[error("model `{id}` is already running (pid {pid})")]
    AlreadyRunning { id: String, pid: u32 },

    #[error("model `{id}` is not currently running")]
    NotRunning { id: String },

    #[error("port {port} is already in use by running model `{existing_model_id}`")]
    PortConflict {
        port: u16,
        existing_model_id: String,
    },

    #[error("catalog error: {0}")]
    Catalog(String),

    #[error("process error: {0}")]
    Process(String),

    #[error("telemetry error: {0}")]
    Telemetry(String),

    #[error("validation error: {0}")]
    Validation(String),

    #[error("chat error: {0}")]
    Chat(String),

    #[error(transparent)]
    Settings(#[from] SettingsError),
}
