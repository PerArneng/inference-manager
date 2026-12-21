#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use axum::body::Body;
use http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use inference_core::testing::{
    FakeOpenAiChatClient, FakePeerClient, FakePortProbe, FakeProcessRunner, FakeStorageMonitor,
    FakeSystemMonitor, ManualClock, MemoryModelCatalog,
};
use inference_core::{Engine, EngineEdges};
use inference_types::{
    ChatResponse, DiskUsage, GpuInfo, GpuVendor, MemoryInfo, ModelEntry, ModelStatus, NodeInfo,
    PeerInfo, RunningProcess, SystemStatus, SystemTelemetry, ValidationReport,
};
use inference_web::{build_router, HealthResponse, StopResponse};
use serde_json::{json, Value};
use tower::ServiceExt;

const MODEL_A_YAML: &str = r#"
name: model-a
description: Primary model on standardized port
url: https://example.com/engine-a
huggingfaceUrl: https://huggingface.co/example/model-a
port: 7331
apiType: OpenAI
contextLength: 131072
maxConcurrentRequests: 4
start:
  command: ./run-a.sh
  args:
    - --port
    - "7331"
"#;

const MODEL_B_SAME_PORT_YAML: &str = r#"
name: model-b
description: Second model sharing port 7331
port: 7331
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: 2
start:
  command: ./run-b.sh
"#;

const INVALID_MODEL_YAML: &str = r#"
name: broken-model
port: 0
"#;

fn make_engine() -> (Arc<Engine>, Arc<ManualClock>, Arc<FakeProcessRunner>) {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let gib = 1024u64 * 1024 * 1024;
    let catalog = Arc::new(
        MemoryModelCatalog::default()
            .with_yaml_sized("model-a", MODEL_A_YAML, 20 * gib)
            .with_yaml_sized("model-b", MODEL_B_SAME_PORT_YAML, 10 * gib)
            .with_yaml_sized("broken", INVALID_MODEL_YAML, 1024),
    );
    let process_runner = Arc::new(FakeProcessRunner::new());
    let gpus = vec![
        GpuInfo {
            index: 0,
            vendor: GpuVendor::Nvidia,
            name: "NVIDIA Discrete Test GPU".to_string(),
            memory_used_bytes: Some(8 * 1024 * 1024 * 1024),
            memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
            memory_utilization_percent: Some(33.3),
            gpu_utilization_percent: Some(42.0),
            temperature_celsius: Some(58.0),
            unified_memory: false,
        },
        GpuInfo {
            index: 1,
            vendor: GpuVendor::Apple,
            name: "Apple Unified Test GPU".to_string(),
            memory_used_bytes: Some(16 * 1024 * 1024 * 1024),
            memory_total_bytes: Some(64 * 1024 * 1024 * 1024),
            memory_utilization_percent: Some(25.0),
            gpu_utilization_percent: None,
            temperature_celsius: None,
            unified_memory: true,
        },
    ];
    let memory = MemoryInfo {
        total_bytes: 128 * 1024 * 1024 * 1024,
        used_bytes: 32 * 1024 * 1024 * 1024,
        available_bytes: 80 * 1024 * 1024 * 1024,
        buffers_bytes: 4 * 1024 * 1024 * 1024,
        cached_bytes: 12 * 1024 * 1024 * 1024,
        swap_total_bytes: 8 * 1024 * 1024 * 1024,
        swap_used_bytes: 1024 * 1024 * 1024,
    };
    let system_monitor = Arc::new(FakeSystemMonitor::new(gpus, memory));
    let storage_monitor = Arc::new(FakeStorageMonitor::new(DiskUsage {
        path: "/srv/inference".to_string(),
        total_bytes: 500 * gib,
        used_bytes: 150 * gib,
        available_bytes: 350 * gib,
    }));
    let peer_client = Arc::new(FakePeerClient::new().with_peer(
        "http://gpu-host-a.local:1337",
        NodeInfo {
            name: "GPU Host A".to_string(),
            icon: "apple".to_string(),
            icon_url: "/api/v1/icon".to_string(),
        },
    ));

    let engine = Arc::new(Engine::new(EngineEdges {
        clock: Arc::clone(&clock) as _,
        catalog,
        process_runner: Arc::clone(&process_runner) as _,
        system_monitor,
        storage_monitor,
        peer_client,
        port_probe: Arc::new(FakePortProbe::new()),
        chat_client: Arc::new(FakeOpenAiChatClient::new()),
        node_name: "gpu-host-main".to_string(),
        node_icon: "auto".to_string(),
        peers: vec![
            "http://gpu-host-a.local:1337".to_string(),
            "http://gpu-host-b.local:1337".to_string(),
        ],
    }));

    (engine, clock, process_runner)
}

async fn send_request(
    router: &axum::Router,
    method: Method,
    uri: &str,
) -> (StatusCode, http::HeaderMap, Vec<u8>) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, body.to_vec())
}

async fn send_json_request(
    router: &axum::Router,
    method: Method,
    uri: &str,
    payload: &Value,
) -> (StatusCode, http::HeaderMap, Vec<u8>) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(payload).unwrap()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, body.to_vec())
}

#[tokio::test]
async fn root_serves_embedded_dark_mode_html() {
    let (engine, _, _) = make_engine();
    let router = build_router(engine);

    let (status, headers, body) = send_request(&router, Method::GET, "/").await;
    assert_eq!(status, StatusCode::OK);
    let content_type = headers.get(header::CONTENT_TYPE).unwrap().to_str().unwrap();
    assert!(content_type.starts_with("text/html"));

    let html = String::from_utf8(body).unwrap();
    assert!(html.contains("<!DOCTYPE html>"));
    assert!(html.contains("inference-manager"));
    assert!(html.contains("<svg"));
    assert!(html.contains("#22D3EE"));
    assert!(!html.contains("https://cdn."));
}

#[tokio::test]
async fn health_endpoint_returns_ok_and_version() {
    let (engine, _, _) = make_engine();
    let router = build_router(engine);

    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/health").await;
    assert_eq!(status, StatusCode::OK);

    let health: HealthResponse = serde_json::from_slice(&body).unwrap();
    assert_eq!(health.status, "ok");
    assert!(!health.version.is_empty());
    let node = health.node.expect("health should include node identity");
    assert_eq!(node.name, "gpu-host-main");
    assert_eq!(node.icon, "nvidia");
    assert_eq!(node.icon_url, "/api/v1/icon");
}

#[tokio::test]
async fn node_icon_and_peers_endpoints() {
    let (engine, _, _) = make_engine();
    let router = build_router(engine);

    // GET /api/v1/node
    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/node").await;
    assert_eq!(status, StatusCode::OK);
    let node: NodeInfo = serde_json::from_slice(&body).unwrap();
    assert_eq!(node.name, "gpu-host-main");
    assert_eq!(node.icon, "nvidia");
    assert_eq!(node.icon_url, "/api/v1/icon");

    // GET /api/v1/icon
    let (status, headers, body) = send_request(&router, Method::GET, "/api/v1/icon").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap().to_str().unwrap(),
        "image/svg+xml"
    );
    assert_eq!(
        headers
            .get(header::CACHE_CONTROL)
            .unwrap()
            .to_str()
            .unwrap(),
        "public, max-age=300"
    );
    let svg = String::from_utf8(body).unwrap();
    assert!(svg.starts_with("<svg "));
    assert!(svg.contains("#76B900"));

    // GET /api/v1/icons/{name}
    let (status, headers, body) = send_request(&router, Method::GET, "/api/v1/icons/apple").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap().to_str().unwrap(),
        "image/svg+xml"
    );
    assert!(String::from_utf8(body).unwrap().starts_with("<svg "));

    // Unknown icon -> 404 JSON
    let (status, _, body) =
        send_request(&router, Method::GET, "/api/v1/icons/does-not-exist").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "not_found");

    // GET /api/v1/peers
    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/peers").await;
    assert_eq!(status, StatusCode::OK);
    let peers: Vec<PeerInfo> = serde_json::from_slice(&body).unwrap();
    assert_eq!(peers.len(), 2);
    assert!(peers[0].online);
    assert_eq!(peers[0].name, "GPU Host A");
    assert_eq!(peers[0].icon, "apple");
    assert_eq!(
        peers[0].icon_url,
        "http://gpu-host-a.local:1337/api/v1/icon"
    );
    assert!(!peers[1].online);
    assert_eq!(peers[1].name, "gpu-host-b.local:1337");
    assert_eq!(peers[1].icon, "server");
    assert_eq!(peers[1].icon_url, "/api/v1/icons/server");
}

#[tokio::test]
async fn schema_endpoint_serves_embedded_json_schema() {
    let (engine, _, _) = make_engine();
    let expected = engine.schema_json().to_string();
    let router = build_router(engine);

    let (status, headers, body) = send_request(&router, Method::GET, "/api/v1/schema").await;
    assert_eq!(status, StatusCode::OK);
    let content_type = headers.get(header::CONTENT_TYPE).unwrap().to_str().unwrap();
    assert_eq!(content_type, "application/schema+json");

    let body_str = String::from_utf8(body).unwrap();
    assert_eq!(body_str, expected);
    let parsed: Value = serde_json::from_str(&body_str).unwrap();
    assert!(parsed.get("$schema").is_some());
    let required = parsed["required"]
        .as_array()
        .expect("required should be an array");
    assert!(
        required.iter().any(|v| v == "contextLength"),
        "schema required should include contextLength: {required:?}"
    );
    assert_eq!(parsed["properties"]["contextLength"]["type"], "integer");
    assert_eq!(parsed["properties"]["contextLength"]["minimum"], 1);
    assert!(
        required.iter().any(|v| v == "maxConcurrentRequests"),
        "schema required should include maxConcurrentRequests: {required:?}"
    );
    assert_eq!(
        parsed["properties"]["maxConcurrentRequests"]["type"],
        "integer"
    );
    assert_eq!(parsed["properties"]["maxConcurrentRequests"]["minimum"], 1);
}

#[tokio::test]
async fn models_validate_telemetry_and_status_endpoints() {
    let (engine, _, _) = make_engine();
    let router = build_router(engine);

    // GET /api/v1/models
    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/models").await;
    assert_eq!(status, StatusCode::OK);
    let raw_models: Vec<Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(raw_models[1]["config"]["contextLength"], json!(131072));
    assert_eq!(raw_models[1]["config"]["maxConcurrentRequests"], json!(4));
    assert_eq!(
        raw_models[1]["sizeBytes"],
        json!(20u64 * 1024 * 1024 * 1024)
    );
    let models: Vec<ModelEntry> = serde_json::from_slice(&body).unwrap();
    assert_eq!(models.len(), 3);
    assert_eq!(models[0].id, "broken");
    assert_eq!(models[0].status, ModelStatus::Invalid);
    assert!(!models[0].issues.is_empty());
    assert_eq!(models[1].id, "model-a");
    assert_eq!(models[1].status, ModelStatus::Stopped);
    let cfg_a = models[1].config.as_ref().unwrap();
    assert_eq!(cfg_a.port, 7331);
    assert_eq!(cfg_a.api_type, "OpenAI");
    assert_eq!(cfg_a.context_length, 131072);
    assert_eq!(cfg_a.max_concurrent_requests, 4);
    assert_eq!(cfg_a.url.as_deref(), Some("https://example.com/engine-a"));
    assert_eq!(
        cfg_a.huggingface_url.as_deref(),
        Some("https://huggingface.co/example/model-a")
    );

    // GET /api/v1/validate
    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/validate").await;
    assert_eq!(status, StatusCode::OK);
    let report: ValidationReport = serde_json::from_slice(&body).unwrap();
    assert_eq!(report.total, 3);
    assert_eq!(report.valid, 2);
    assert_eq!(report.invalid, 1);

    // GET /api/v1/telemetry
    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/telemetry").await;
    assert_eq!(status, StatusCode::OK);
    let telemetry: SystemTelemetry = serde_json::from_slice(&body).unwrap();
    assert_eq!(telemetry.collected_at_unix_secs, 1_700_000_000);
    assert_eq!(telemetry.gpus.len(), 2);
    assert!(!telemetry.gpus[0].unified_memory);
    assert!(telemetry.gpus[1].unified_memory);
    assert_eq!(telemetry.memory.buffers_bytes, 4 * 1024 * 1024 * 1024);
    assert_eq!(telemetry.memory.cached_bytes, 12 * 1024 * 1024 * 1024);
    let storage = telemetry.storage.expect("storage telemetry present");
    assert_eq!(storage.path, "/srv/inference");
    assert_eq!(storage.total_bytes, 500 * 1024 * 1024 * 1024);
    assert_eq!(storage.models_bytes, 30 * 1024 * 1024 * 1024 + 1024);

    // GET /api/v1/status
    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/status").await;
    assert_eq!(status, StatusCode::OK);
    let snapshot: SystemStatus = serde_json::from_slice(&body).unwrap();
    assert_eq!(snapshot.total_models, 3);
    assert_eq!(snapshot.valid_models, 2);
    assert_eq!(snapshot.invalid_models, 1);
    assert_eq!(snapshot.running_models, 0);
    assert!(snapshot.loaded_models.is_empty());
    assert_eq!(snapshot.telemetry.gpus.len(), 2);
    assert!(snapshot.telemetry.storage.is_some());
    assert_eq!(
        snapshot.node.as_ref().map(|n| n.name.as_str()),
        Some("gpu-host-main")
    );
}

#[tokio::test]
async fn start_and_stop_model_lifecycle_and_error_codes() {
    let (engine, clock, _) = make_engine();
    let router = build_router(engine);

    // Start unknown model -> 404
    let (status, _, body) =
        send_request(&router, Method::POST, "/api/v1/models/does-not-exist/start").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "model_not_found");

    // Start invalid model -> 400 with issues
    let (status, _, body) =
        send_request(&router, Method::POST, "/api/v1/models/broken/start").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "invalid_model_config");
    assert!(!err["issues"].as_array().unwrap().is_empty());

    // Start model-a -> 200
    let (status, _, body) =
        send_request(&router, Method::POST, "/api/v1/models/model-a/start").await;
    assert_eq!(status, StatusCode::OK);
    let proc: RunningProcess = serde_json::from_slice(&body).unwrap();
    assert_eq!(proc.id, "model-a");
    assert_eq!(proc.port, 7331);
    assert_eq!(proc.pid, 1000);

    // Advance clock and check status & uptime
    clock.advance(45);
    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/status").await;
    assert_eq!(status, StatusCode::OK);
    let snapshot: SystemStatus = serde_json::from_slice(&body).unwrap();
    assert_eq!(snapshot.running_models, 1);
    assert_eq!(snapshot.loaded_models.len(), 1);
    assert_eq!(snapshot.loaded_models[0].uptime_secs, Some(45));

    // Starting model-a again -> 409 already_running
    let (status, _, body) =
        send_request(&router, Method::POST, "/api/v1/models/model-a/start").await;
    assert_eq!(status, StatusCode::CONFLICT);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "already_running");

    // Starting model-b on same port 7331 -> 409 port_conflict
    let (status, _, body) =
        send_request(&router, Method::POST, "/api/v1/models/model-b/start").await;
    assert_eq!(status, StatusCode::CONFLICT);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "port_conflict");

    // Stop model-a -> 200
    let (status, _, body) =
        send_request(&router, Method::POST, "/api/v1/models/model-a/stop").await;
    assert_eq!(status, StatusCode::OK);
    let stop_resp: StopResponse = serde_json::from_slice(&body).unwrap();
    assert_eq!(stop_resp.id, "model-a");
    assert_eq!(stop_resp.status, "stopped");

    // Stopping model-a again -> 409 not_running
    let (status, _, body) =
        send_request(&router, Method::POST, "/api/v1/models/model-a/stop").await;
    assert_eq!(status, StatusCode::CONFLICT);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "not_running");
}

#[tokio::test]
async fn internal_edge_failures_return_500_json() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let catalog = Arc::new(MemoryModelCatalog::failing("disk unreadable"));
    let process_runner = Arc::new(FakeProcessRunner::new());
    let system_monitor = Arc::new(FakeSystemMonitor::failing("sensor unavailable"));

    let engine = Arc::new(Engine::new(EngineEdges {
        clock,
        catalog,
        process_runner,
        system_monitor,
        storage_monitor: Arc::new(FakeStorageMonitor::default()),
        peer_client: Arc::new(FakePeerClient::new()),
        port_probe: Arc::new(FakePortProbe::new()),
        chat_client: Arc::new(FakeOpenAiChatClient::new()),
        node_name: "failing-node".to_string(),
        node_icon: "server".to_string(),
        peers: Vec::new(),
    }));
    let router = build_router(engine);

    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/models").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "internal_error");
    assert!(err["message"].as_str().unwrap().contains("disk unreadable"));

    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/telemetry").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "internal_error");
    assert!(err["message"]
        .as_str()
        .unwrap()
        .contains("sensor unavailable"));
}

const MODEL_OLLAMA_YAML: &str = r#"
name: model-ollama
description: Non-OpenAI model on port 7332
port: 7332
apiType: Ollama
contextLength: 65536
maxConcurrentRequests: 1
start:
  command: ./run-ollama.sh
"#;

#[tokio::test]
async fn chat_endpoint_and_chat_available_flag() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let catalog = Arc::new(
        MemoryModelCatalog::default()
            .with_yaml("model-a", MODEL_A_YAML)
            .with_yaml("model-ollama", MODEL_OLLAMA_YAML),
    );
    let chat_client = Arc::new(FakeOpenAiChatClient::unavailable());
    chat_client.set_reply("Smoke test OK");
    chat_client.set_latency_ms(87);

    let engine = Arc::new(Engine::new(EngineEdges {
        clock,
        catalog,
        process_runner: Arc::new(FakeProcessRunner::new()),
        system_monitor: Arc::new(FakeSystemMonitor::default()),
        storage_monitor: Arc::new(FakeStorageMonitor::default()),
        peer_client: Arc::new(FakePeerClient::new()),
        port_probe: Arc::new(FakePortProbe::new()),
        chat_client: Arc::clone(&chat_client) as _,
        node_name: "chat-node".to_string(),
        node_icon: "server".to_string(),
        peers: Vec::new(),
    }));
    let router = build_router(Arc::clone(&engine));

    // Stopped OpenAI model -> chatAvailable is false, chat endpoint returns 409 not_running.
    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/models").await;
    assert_eq!(status, StatusCode::OK);
    let raw_models: Vec<Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(raw_models[0]["id"], "model-a");
    assert_eq!(raw_models[0]["chatAvailable"], json!(false));

    let chat_payload = json!({
        "messages": [
            { "role": "user", "content": "Hello!" }
        ]
    });
    let (status, _, body) = send_json_request(
        &router,
        Method::POST,
        "/api/v1/models/model-a/chat",
        &chat_payload,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "not_running");

    // Start model-a while OpenAI probe is still unavailable -> chatAvailable is false.
    let (status, _, _) = send_request(&router, Method::POST, "/api/v1/models/model-a/start").await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/models").await;
    assert_eq!(status, StatusCode::OK);
    let raw_models: Vec<Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(raw_models[0]["chatAvailable"], json!(false));

    // Mark port 7331 OpenAI API available -> chatAvailable flips to true.
    chat_client.set_available(7331, Some("qwen-local".to_string()));
    let (status, _, body) = send_request(&router, Method::GET, "/api/v1/models").await;
    assert_eq!(status, StatusCode::OK);
    let raw_models: Vec<Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(raw_models[0]["chatAvailable"], json!(true));

    // Happy path chat -> 200 OK with ChatResponse (camelCase latencyMs).
    let (status, _, body) = send_json_request(
        &router,
        Method::POST,
        "/api/v1/models/model-a/chat",
        &chat_payload,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let raw_resp: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(raw_resp["latencyMs"], json!(87));
    let chat_resp: ChatResponse = serde_json::from_slice(&body).unwrap();
    assert_eq!(chat_resp.reply, "Smoke test OK");
    assert_eq!(chat_resp.model, "qwen-local");
    assert_eq!(chat_resp.latency_ms, 87);

    // Empty messages -> 400 validation_error.
    let (status, _, body) = send_json_request(
        &router,
        Method::POST,
        "/api/v1/models/model-a/chat",
        &json!({ "messages": [] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "validation_error");

    // Non-OpenAI model -> 400 validation_error even when running.
    let (status, _, _) =
        send_request(&router, Method::POST, "/api/v1/models/model-ollama/start").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, body) = send_json_request(
        &router,
        Method::POST,
        "/api/v1/models/model-ollama/chat",
        &chat_payload,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "validation_error");

    // Upstream chat failure -> 502 chat_error.
    chat_client.fail_chat_with("connection reset by peer");
    let (status, _, body) = send_json_request(
        &router,
        Method::POST,
        "/api/v1/models/model-a/chat",
        &chat_payload,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "chat_error");
    assert!(err["message"]
        .as_str()
        .unwrap()
        .contains("connection reset by peer"));
}
