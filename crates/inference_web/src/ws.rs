use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::IntoResponse;
use inference_core::Engine;
use inference_types::{DomainError, ModelEntry, SystemStatus};
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

const PACKAGE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Fast cadence (1 second) used while any model is actively starting.
pub const FAST_INTERVAL_MS: u64 = 1000;
/// Steady cadence (5 seconds) used when all models are steady (`running`, `stopped`, or `invalid`).
pub const STEADY_INTERVAL_MS: u64 = 5000;

/// Live JSON snapshot pushed over `GET /api/v1/ws`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSnapshot {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: String,
    pub interval_ms: u64,
    pub status: SystemStatus,
    pub models: Vec<ModelEntry>,
}

/// Error frame pushed over `GET /api/v1/ws` if a snapshot fails.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LiveErrorFrame {
    #[serde(rename = "type")]
    kind: String,
    message: String,
}

/// Compute the adaptive push cadence in milliseconds from a [`SystemStatus`] snapshot.
pub fn compute_interval_ms(status: &SystemStatus) -> u64 {
    if status.starting_models > 0 {
        FAST_INTERVAL_MS
    } else {
        STEADY_INTERVAL_MS
    }
}

pub(crate) async fn ws_handler(
    ws: WebSocketUpgrade,
    State(engine): State<Arc<Engine>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, engine))
}

async fn collect_snapshot(engine: Arc<Engine>) -> Result<LiveSnapshot, DomainError> {
    let joined = tokio::task::spawn_blocking(move || engine.snapshot())
        .await
        .map_err(|err| DomainError::Process(format!("snapshot task failed: {err}")))?;

    let (status, models) = joined?;
    let interval_ms = compute_interval_ms(&status);

    Ok(LiveSnapshot {
        kind: "snapshot".to_string(),
        version: PACKAGE_VERSION.to_string(),
        interval_ms,
        status,
        models,
    })
}

async fn send_snapshot(socket: &mut WebSocket, engine: &Arc<Engine>) -> Option<u64> {
    match collect_snapshot(Arc::clone(engine)).await {
        Ok(snapshot) => {
            let interval_ms = snapshot.interval_ms;
            let payload = match serde_json::to_string(&snapshot) {
                Ok(text) => text,
                Err(err) => {
                    warn!(error = %err, "failed to serialize websocket snapshot");
                    return Some(STEADY_INTERVAL_MS);
                }
            };
            if socket.send(Message::Text(payload.into())).await.is_err() {
                return None;
            }
            Some(interval_ms)
        }
        Err(err) => {
            warn!(error = %err, "failed to collect websocket snapshot");
            let frame = LiveErrorFrame {
                kind: "error".to_string(),
                message: err.to_string(),
            };
            if let Ok(text) = serde_json::to_string(&frame) {
                if socket.send(Message::Text(text.into())).await.is_err() {
                    return None;
                }
            }
            Some(STEADY_INTERVAL_MS)
        }
    }
}

fn is_refresh_request(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("refresh") {
        return true;
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if value
            .get("type")
            .and_then(|v| v.as_str())
            .is_some_and(|t| t.eq_ignore_ascii_case("refresh"))
        {
            return true;
        }
    }
    false
}

async fn handle_socket(mut socket: WebSocket, engine: Arc<Engine>) {
    let Some(mut interval_ms) = send_snapshot(&mut socket, &engine).await else {
        return;
    };

    loop {
        let sleep = tokio::time::sleep(Duration::from_millis(interval_ms));
        tokio::pin!(sleep);

        tokio::select! {
            () = &mut sleep => {
                match send_snapshot(&mut socket, &engine).await {
                    Some(next_ms) => interval_ms = next_ms,
                    None => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if is_refresh_request(&text) {
                            match send_snapshot(&mut socket, &engine).await {
                                Some(next_ms) => interval_ms = next_ms,
                                None => break,
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        debug!("websocket client closed connection");
                        break;
                    }
                    Some(Ok(_)) => {}
                    Some(Err(err)) => {
                        debug!(error = %err, "websocket receive error");
                        break;
                    }
                }
            }
        }
    }
}
