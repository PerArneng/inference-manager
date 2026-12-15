mod chat;
mod config;
mod error;
mod model;
mod settings;
mod telemetry;
mod validation;

pub use chat::{ChatMessage, ChatRequest, ChatResponse};
pub use config::{
    InferenceConfig, StartCommand, DEFAULT_INFERENCE_DIR, DEFAULT_INFERENCE_PORT,
    DEFAULT_MANAGER_HOST, DEFAULT_MANAGER_PORT, DEFAULT_STOP_TIMEOUT_SECS,
};
pub use error::{DomainError, SettingsError};
pub use model::{ModelEntry, ModelStatus, RunningProcess, SystemStatus};
pub use settings::Settings;
pub use telemetry::{GpuInfo, GpuVendor, MemoryInfo, SystemTelemetry};
pub use validation::{ModelValidationEntry, ValidationIssue, ValidationReport};
