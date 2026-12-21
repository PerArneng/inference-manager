use std::sync::Arc;

use inference_core::Engine;
use inference_types::DomainError;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{schemars, tool, tool_handler, tool_router, ErrorData as McpError, ServerHandler};
use serde::{Deserialize, Serialize};

use crate::routes::StopResponse;

const PACKAGE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Tool parameters identifying a discovered model by its directory id.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ModelIdParams {
    /// Directory identifier of the model (subdirectory name under the inference root).
    pub id: String,
}

/// Thin MCP server adapter delegating all tool calls to [`Engine`].
#[derive(Clone)]
pub struct InferenceMcpServer {
    engine: Arc<Engine>,
}

#[tool_router]
impl InferenceMcpServer {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self { engine }
    }

    #[tool(
        description = "List all discovered local inference models with inference.yaml metadata, validation status, and live running state."
    )]
    async fn list_models(&self) -> Result<CallToolResult, McpError> {
        run_engine_json(Arc::clone(&self.engine), |e| e.list_models()).await
    }

    #[tool(
        description = "Get a combined status snapshot including loaded/running models, model summary counts, and live GPU and system memory telemetry."
    )]
    async fn get_status(&self) -> Result<CallToolResult, McpError> {
        run_engine_json(Arc::clone(&self.engine), |e| e.status()).await
    }

    #[tool(
        description = "Get live GPU(s) telemetry (vendor, name, VRAM used/total, unified memory flag, utilization, temperature), host system memory (total, used, buffers, cache, available, swap), and model storage breakdown."
    )]
    async fn get_telemetry(&self) -> Result<CallToolResult, McpError> {
        run_engine_json(Arc::clone(&self.engine), |e| e.telemetry()).await
    }

    #[tool(
        description = "Get this inference-manager node's identity (configured name, resolved hardware/brand icon, and icon URL)."
    )]
    async fn get_node(&self) -> Result<CallToolResult, McpError> {
        run_engine_json(Arc::clone(&self.engine), |e| Ok(e.node_info())).await
    }

    #[tool(
        description = "List all configured peer inference-manager nodes with their announced name, icon URL, and online reachability."
    )]
    async fn list_peers(&self) -> Result<CallToolResult, McpError> {
        run_engine_json(Arc::clone(&self.engine), |e| Ok(e.list_peers())).await
    }

    #[tool(
        description = "Validate all discovered inference.yaml manifests against inference.schema.json and return a structured validation report."
    )]
    async fn validate_configs(&self) -> Result<CallToolResult, McpError> {
        run_engine_json(Arc::clone(&self.engine), |e| e.validate_all()).await
    }

    #[tool(
        description = "Start a discovered local inference model by its directory id, enforcing schema validity and port uniqueness."
    )]
    async fn start_model(
        &self,
        Parameters(params): Parameters<ModelIdParams>,
    ) -> Result<CallToolResult, McpError> {
        let id = params.id;
        run_engine_json(Arc::clone(&self.engine), move |e| e.start_model(&id)).await
    }

    #[tool(description = "Stop a currently running local inference model cleanly by its id.")]
    async fn stop_model(
        &self,
        Parameters(params): Parameters<ModelIdParams>,
    ) -> Result<CallToolResult, McpError> {
        let id = params.id;
        run_engine_json(Arc::clone(&self.engine), move |e| {
            e.stop_model(&id)?;
            Ok(StopResponse {
                id,
                status: "stopped".to_string(),
            })
        })
        .await
    }
}

#[tool_handler]
impl ServerHandler for InferenceMcpServer {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info.server_info = Implementation::new("inference-manager", PACKAGE_VERSION);
        info.instructions = Some(
            "Manage local AI inference engines: inspect discovered models, validate inference.yaml configs, view live GPU and system RAM telemetry, and start or stop inference servers."
                .to_string(),
        );
        info
    }
}

/// Build the Streamable HTTP MCP service to mount at `/mcp`.
pub fn build_mcp_service(
    engine: Arc<Engine>,
) -> StreamableHttpService<InferenceMcpServer, LocalSessionManager> {
    let config = StreamableHttpServerConfig::default()
        .disable_allowed_hosts()
        .with_json_response(true);

    StreamableHttpService::new(
        move || Ok(InferenceMcpServer::new(Arc::clone(&engine))),
        LocalSessionManager::default().into(),
        config,
    )
}

async fn run_engine_json<T, F>(engine: Arc<Engine>, op: F) -> Result<CallToolResult, McpError>
where
    T: Serialize + Send + 'static,
    F: FnOnce(&Engine) -> Result<T, DomainError> + Send + 'static,
{
    let result = tokio::task::spawn_blocking(move || op(&engine))
        .await
        .map_err(|err| McpError::internal_error(format!("engine task failed: {err}"), None))?;

    match result {
        Ok(value) => {
            let rendered = serde_json::to_string_pretty(&value).map_err(|err| {
                McpError::internal_error(format!("failed to serialize tool response: {err}"), None)
            })?;
            Ok(CallToolResult::success(vec![ContentBlock::text(rendered)]))
        }
        Err(err) => Ok(domain_error_to_tool_result(err)),
    }
}

fn domain_error_to_tool_result(err: DomainError) -> CallToolResult {
    let payload = match &err {
        DomainError::InvalidModelConfig { issues, .. } => serde_json::json!({
            "error": "invalid_model_config",
            "message": err.to_string(),
            "issues": issues,
        }),
        DomainError::ModelNotFound { .. } => serde_json::json!({
            "error": "model_not_found",
            "message": err.to_string(),
        }),
        DomainError::AlreadyRunning { .. } => serde_json::json!({
            "error": "already_running",
            "message": err.to_string(),
        }),
        DomainError::NotRunning { .. } => serde_json::json!({
            "error": "not_running",
            "message": err.to_string(),
        }),
        DomainError::PortConflict { .. } => serde_json::json!({
            "error": "port_conflict",
            "message": err.to_string(),
        }),
        DomainError::Validation(_) => serde_json::json!({
            "error": "validation_error",
            "message": err.to_string(),
        }),
        DomainError::Chat(_) => serde_json::json!({
            "error": "chat_error",
            "message": err.to_string(),
        }),
        DomainError::Settings(_) => serde_json::json!({
            "error": "settings_error",
            "message": err.to_string(),
        }),
        DomainError::Catalog(_) | DomainError::Process(_) | DomainError::Telemetry(_) => {
            serde_json::json!({
                "error": "internal_error",
                "message": err.to_string(),
            })
        }
    };

    CallToolResult::error(vec![ContentBlock::text(payload.to_string())])
}
