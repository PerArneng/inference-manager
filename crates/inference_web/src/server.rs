use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use inference_core::Engine;
use tokio::net::TcpListener;
use tracing::info;

use crate::error::WebError;
use crate::routes::build_router;

/// Bind `host:port` and serve the default REST API + Web UI router until `shutdown_signal` resolves.
pub async fn serve<F>(
    engine: Arc<Engine>,
    host: &str,
    port: u16,
    shutdown_signal: F,
) -> Result<(), WebError>
where
    F: Future<Output = ()> + Send + 'static,
{
    let router = build_router(engine);
    serve_router(router, host, port, shutdown_signal).await
}

/// Bind `host:port` and serve a caller-composed [`Router`] until `shutdown_signal` resolves.
///
/// This allows additional services (such as `/mcp`) to be mounted on top of [`build_router`]
/// while sharing the same listener and graceful shutdown lifecycle.
pub async fn serve_router<F>(
    router: Router,
    host: &str,
    port: u16,
    shutdown_signal: F,
) -> Result<(), WebError>
where
    F: Future<Output = ()> + Send + 'static,
{
    let addr = parse_bind_addr(host, port)?;
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|source| WebError::Bind {
            addr: addr.to_string(),
            source,
        })?;

    let local_addr = listener.local_addr().unwrap_or(addr);
    info!(address = %local_addr, "HTTP server listening");

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal)
        .await
        .map_err(WebError::Serve)
}

fn parse_bind_addr(host: &str, port: u16) -> Result<SocketAddr, WebError> {
    let ip: IpAddr = host.parse().map_err(|source| WebError::InvalidAddress {
        addr: format!("{host}:{port}"),
        source,
    })?;
    Ok(SocketAddr::new(ip, port))
}
