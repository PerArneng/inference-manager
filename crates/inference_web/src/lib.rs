//! HTTP REST API, embedded dark-mode Web UI, and Streamable HTTP MCP server.
//!
//! This crate is a thin HTTP frontend holding `Arc<Engine>` with zero business logic
//! or direct OS/filesystem IO.

mod error;
mod icons;
mod mcp;
mod routes;
mod server;
mod ws;

pub use error::{ApiError, ApiErrorBody, WebError};
pub use icons::{icon_svg, SUPPORTED_ICONS};
pub use mcp::{build_mcp_service, InferenceMcpServer, ModelIdParams};
pub use routes::{build_router, HealthResponse, StopResponse};
pub use server::{serve, serve_router};
pub use ws::{compute_interval_ms, LiveSnapshot, FAST_INTERVAL_MS, STEADY_INTERVAL_MS};
