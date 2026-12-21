use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use inference_core::Engine;
use inference_types::{
    ChatRequest, ChatResponse, DomainError, ModelEntry, NodeInfo, PeerInfo, RunningProcess,
    SystemStatus, SystemTelemetry, ValidationReport,
};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::icons::icon_svg;
use crate::mcp::build_mcp_service;
use crate::ws::ws_handler;

const INDEX_HTML: &str = include_str!("../assets/index.html");
const PACKAGE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Liveness response returned by `GET /api/v1/health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<NodeInfo>,
}

/// Response returned by `POST /api/v1/models/{id}/stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopResponse {
    pub id: String,
    pub status: String,
}

/// Build the Axum [`Router`] exposing the embedded Web UI, `/api/v1/*` REST API,
/// and Streamable HTTP MCP server at `/mcp`.
///
/// The router holds only an `Arc<Engine>` and delegates every operation to the core facade.
pub fn build_router(engine: Arc<Engine>) -> Router {
    let mcp_service = build_mcp_service(Arc::clone(&engine));

    Router::new()
        .route("/", get(index_handler))
        .route("/api/v1/health", get(health_handler))
        .route("/api/v1/node", get(node_handler))
        .route("/api/v1/icon", get(node_icon_handler))
        .route("/api/v1/icons/{name}", get(named_icon_handler))
        .route("/api/v1/peers", get(peers_handler))
        .route("/api/v1/status", get(status_handler))
        .route("/api/v1/models", get(list_models_handler))
        .route("/api/v1/models/{id}/start", post(start_model_handler))
        .route("/api/v1/models/{id}/stop", post(stop_model_handler))
        .route("/api/v1/models/{id}/chat", post(chat_model_handler))
        .route("/api/v1/telemetry", get(telemetry_handler))
        .route("/api/v1/validate", get(validate_handler))
        .route("/api/v1/schema", get(schema_handler))
        .route("/api/v1/ws", get(ws_handler))
        .nest_service("/mcp", mcp_service)
        .with_state(engine)
}

async fn run_engine<T, F>(engine: Arc<Engine>, op: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&Engine) -> Result<T, DomainError> + Send + 'static,
{
    let result = tokio::task::spawn_blocking(move || op(&engine))
        .await
        .map_err(|err| ApiError::internal(format!("engine task failed: {err}")))?;
    result.map_err(ApiError::from)
}

async fn index_handler() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn health_handler(
    State(engine): State<Arc<Engine>>,
) -> Result<Json<HealthResponse>, ApiError> {
    let node = run_engine(engine, |e| Ok(e.node_info())).await?;
    Ok(Json(HealthResponse {
        status: "ok".to_string(),
        version: PACKAGE_VERSION.to_string(),
        node: Some(node),
    }))
}

async fn node_handler(State(engine): State<Arc<Engine>>) -> Result<Json<NodeInfo>, ApiError> {
    let node = run_engine(engine, |e| Ok(e.node_info())).await?;
    Ok(Json(node))
}

async fn node_icon_handler(State(engine): State<Arc<Engine>>) -> Result<Response, ApiError> {
    let node = run_engine(engine, |e| Ok(e.node_info())).await?;
    let svg = icon_svg(&node.icon)
        .or_else(|| icon_svg("server"))
        .ok_or_else(|| ApiError::internal("built-in fallback icon missing"))?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "public, max-age=300"),
        ],
        svg,
    )
        .into_response())
}

async fn named_icon_handler(Path(name): Path<String>) -> Result<Response, ApiError> {
    let Some(svg) = icon_svg(&name) else {
        return Err(ApiError::not_found(format!("unknown icon `{name}`")));
    };
    Ok((
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "public, max-age=300"),
        ],
        svg,
    )
        .into_response())
}

async fn peers_handler(State(engine): State<Arc<Engine>>) -> Result<Json<Vec<PeerInfo>>, ApiError> {
    let peers = run_engine(engine, |e| Ok(e.list_peers())).await?;
    Ok(Json(peers))
}

async fn status_handler(State(engine): State<Arc<Engine>>) -> Result<Json<SystemStatus>, ApiError> {
    let status = run_engine(engine, |e| e.status()).await?;
    Ok(Json(status))
}

async fn list_models_handler(
    State(engine): State<Arc<Engine>>,
) -> Result<Json<Vec<ModelEntry>>, ApiError> {
    let models = run_engine(engine, |e| e.list_models()).await?;
    Ok(Json(models))
}

async fn start_model_handler(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
) -> Result<Json<RunningProcess>, ApiError> {
    let proc = run_engine(engine, move |e| e.start_model(&id)).await?;
    Ok(Json(proc))
}

async fn stop_model_handler(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
) -> Result<Json<StopResponse>, ApiError> {
    let id_for_engine = id.clone();
    run_engine(engine, move |e| e.stop_model(&id_for_engine)).await?;
    Ok(Json(StopResponse {
        id,
        status: "stopped".to_string(),
    }))
}

async fn chat_model_handler(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    Json(req): Json<ChatRequest>,
) -> Result<Json<ChatResponse>, ApiError> {
    let resp = run_engine(engine, move |e| e.chat_model(&id, &req.messages)).await?;
    Ok(Json(resp))
}

async fn telemetry_handler(
    State(engine): State<Arc<Engine>>,
) -> Result<Json<SystemTelemetry>, ApiError> {
    let telemetry = run_engine(engine, |e| e.telemetry()).await?;
    Ok(Json(telemetry))
}

async fn validate_handler(
    State(engine): State<Arc<Engine>>,
) -> Result<Json<ValidationReport>, ApiError> {
    let report = run_engine(engine, |e| e.validate_all()).await?;
    Ok(Json(report))
}

async fn schema_handler(State(engine): State<Arc<Engine>>) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/schema+json")],
        engine.schema_json(),
    )
}
