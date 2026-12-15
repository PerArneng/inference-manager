//! HTTP REST API, embedded dark-mode Web UI, and Streamable HTTP MCP server.
//!
//! This crate is a thin HTTP frontend holding `Arc<Engine>` with zero business logic
//! or direct OS/filesystem IO.

mod error;
mod routes;
mod server;

pub use error::{ApiError, ApiErrorBody, WebError};
pub use routes::{build_router, HealthResponse, StopResponse};
pub use server::{serve, serve_router};
