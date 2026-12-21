#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use inference_core::testing::{
    FakeOpenAiChatClient, FakePeerClient, FakePortProbe, FakeProcessRunner, FakeStorageMonitor,
    FakeSystemMonitor, ManualClock, MemoryModelCatalog,
};
use inference_core::{Engine, EngineEdges};
use inference_types::{DiskUsage, GpuInfo, GpuVendor, MemoryInfo, ModelStatus};
use inference_web::{build_router, LiveSnapshot, FAST_INTERVAL_MS, STEADY_INTERVAL_MS};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

const MODEL_A_YAML: &str = r#"
name: model-a
description: Primary model on standardized port
port: 7331
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: 4
start:
  command: ./run-a.sh
"#;

async fn recv_snapshot<S>(stream: &mut S) -> LiveSnapshot
where
    S: StreamExt<
            Item = Result<
                tokio_tungstenite::tungstenite::Message,
                tokio_tungstenite::tungstenite::Error,
            >,
        > + Unpin,
{
    let frame = tokio::time::timeout(Duration::from_secs(3), stream.next())
        .await
        .expect("timed out waiting for websocket snapshot")
        .expect("websocket stream ended unexpectedly")
        .expect("websocket frame error");

    match frame {
        Message::Text(text) => serde_json::from_str(&text).expect("valid LiveSnapshot JSON"),
        other => panic!("expected text frame, got {other:?}"),
    }
}

#[tokio::test]
async fn websocket_streams_adaptive_cadence_and_startup_transition() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let gib = 1024u64 * 1024 * 1024;
    let catalog =
        Arc::new(MemoryModelCatalog::default().with_yaml_sized("model-a", MODEL_A_YAML, 16 * gib));
    let process_runner = Arc::new(FakeProcessRunner::new());
    let port_probe = Arc::new(FakePortProbe::unready());
    let system_monitor = Arc::new(FakeSystemMonitor::new(
        vec![GpuInfo {
            index: 0,
            vendor: GpuVendor::Nvidia,
            name: "Test GPU".to_string(),
            memory_used_bytes: Some(4 * 1024 * 1024 * 1024),
            memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
            memory_utilization_percent: Some(16.7),
            gpu_utilization_percent: Some(10.0),
            temperature_celsius: Some(45.0),
            unified_memory: false,
        }],
        MemoryInfo {
            total_bytes: 64 * 1024 * 1024 * 1024,
            used_bytes: 16 * 1024 * 1024 * 1024,
            available_bytes: 48 * 1024 * 1024 * 1024,
            buffers_bytes: 1024 * 1024 * 1024,
            cached_bytes: 4 * 1024 * 1024 * 1024,
            swap_total_bytes: 0,
            swap_used_bytes: 0,
        },
    ));

    let engine = Arc::new(Engine::new(EngineEdges {
        clock: Arc::clone(&clock) as _,
        catalog,
        process_runner,
        system_monitor,
        storage_monitor: Arc::new(FakeStorageMonitor::new(DiskUsage {
            path: "/srv/inference".to_string(),
            total_bytes: 256 * gib,
            used_bytes: 64 * gib,
            available_bytes: 192 * gib,
        })),
        peer_client: Arc::new(FakePeerClient::new()),
        port_probe: Arc::clone(&port_probe) as _,
        chat_client: Arc::new(FakeOpenAiChatClient::new()),
        node_name: "ws-host".to_string(),
        node_icon: "auto".to_string(),
        peers: Vec::new(),
    }));

    // Start model-a while port 7331 is not yet ready -> status is Starting.
    engine.start_model("model-a").expect("start model-a");

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral listener");
    let addr = listener.local_addr().expect("local addr");
    let router = build_router(Arc::clone(&engine));

    let server_handle = tokio::spawn(async move {
        axum::serve(listener, router).await.expect("serve router");
    });

    let ws_url = format!("ws://{addr}/api/v1/ws");
    let (mut ws_stream, _) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .expect("connect websocket");

    // 1. Initial snapshot immediately on connect: model is starting, cadence is 1000ms.
    let initial = recv_snapshot(&mut ws_stream).await;
    assert_eq!(initial.kind, "snapshot");
    assert!(!initial.version.is_empty());
    assert_eq!(initial.interval_ms, FAST_INTERVAL_MS);
    assert_eq!(initial.status.starting_models, 1);
    assert_eq!(initial.status.running_models, 0);
    assert_eq!(
        initial.status.node.as_ref().map(|n| n.name.as_str()),
        Some("ws-host")
    );
    assert_eq!(
        initial
            .status
            .telemetry
            .storage
            .as_ref()
            .map(|s| s.models_bytes),
        Some(16 * gib)
    );
    assert_eq!(initial.models.len(), 1);
    assert_eq!(initial.models[0].size_bytes, 16 * gib);
    assert_eq!(initial.models[0].status, ModelStatus::Starting);
    assert_eq!(
        initial.models[0].process.as_ref().map(|p| p.ready),
        Some(false)
    );

    // 2. Flip port 7331 to ready, advance clock, and request immediate refresh.
    port_probe.set_ready(7331, true);
    clock.advance(12);
    ws_stream
        .send(Message::Text("refresh".into()))
        .await
        .expect("send refresh");

    let ready_snap = recv_snapshot(&mut ws_stream).await;
    assert_eq!(ready_snap.kind, "snapshot");
    assert_eq!(ready_snap.interval_ms, STEADY_INTERVAL_MS);
    assert_eq!(ready_snap.status.starting_models, 0);
    assert_eq!(ready_snap.status.running_models, 1);
    assert_eq!(ready_snap.models[0].status, ModelStatus::Running);
    assert_eq!(ready_snap.models[0].uptime_secs, Some(12));
    assert_eq!(
        ready_snap.models[0].process.as_ref().map(|p| p.ready),
        Some(true)
    );

    // 3. Stop model-a and request refresh -> steady cadence (5000ms) and stopped status.
    engine.stop_model("model-a").expect("stop model-a");
    ws_stream
        .send(Message::Text("refresh".into()))
        .await
        .expect("send refresh after stop");

    let stopped_snap = recv_snapshot(&mut ws_stream).await;
    assert_eq!(stopped_snap.interval_ms, STEADY_INTERVAL_MS);
    assert_eq!(stopped_snap.status.starting_models, 0);
    assert_eq!(stopped_snap.status.running_models, 0);
    assert_eq!(stopped_snap.models[0].status, ModelStatus::Stopped);

    let _ = ws_stream.close(None).await;
    server_handle.abort();
}
