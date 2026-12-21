use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Standardized default TCP port for managed inference engines.
pub const DEFAULT_INFERENCE_PORT: u16 = 7331;

/// Default bind host for the inference-manager HTTP server.
pub const DEFAULT_MANAGER_HOST: &str = "0.0.0.0";

/// Default TCP port for the inference-manager HTTP server (REST, Web UI, MCP).
pub const DEFAULT_MANAGER_PORT: u16 = 1337;

/// Default base directory scanned for `<model>/inference.yaml` entries.
pub const DEFAULT_INFERENCE_DIR: &str = "~/inference";

/// Default grace period (in seconds) before escalating `SIGTERM` to `SIGKILL`.
pub const DEFAULT_STOP_TIMEOUT_SECS: u64 = 10;

/// Default node display name when none is configured.
pub const DEFAULT_NODE_NAME: &str = "inference-manager";

/// Default node icon mode (`"auto"` resolves from node name and detected GPUs).
pub const DEFAULT_NODE_ICON: &str = "auto";

/// Command specification used to launch a managed inference engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartCommand {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Parsed and schema-validated contents of an `inference.yaml` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InferenceConfig {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub huggingface_url: Option<String>,
    pub port: u16,
    pub api_type: String,
    #[serde(rename = "contextLength")]
    pub context_length: u64,
    #[serde(rename = "maxConcurrentRequests")]
    pub max_concurrent_requests: u32,
    pub start: StartCommand,
}
