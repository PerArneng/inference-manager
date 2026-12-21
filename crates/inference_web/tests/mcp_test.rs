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
    DiskUsage, GpuInfo, GpuVendor, MemoryInfo, ModelEntry, NodeInfo, PeerInfo, RunningProcess,
    SystemStatus, SystemTelemetry, ValidationReport,
};
use inference_web::{build_router, StopResponse};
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

fn make_engine() -> (Arc<Engine>, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let gib = 1024u64 * 1024 * 1024;
    let catalog = Arc::new(
        MemoryModelCatalog::default()
            .with_yaml_sized("model-a", MODEL_A_YAML, 12 * gib)
            .with_yaml_sized("model-b", MODEL_B_SAME_PORT_YAML, 8 * gib)
            .with_yaml("broken", INVALID_MODEL_YAML),
    );
    let process_runner = Arc::new(FakeProcessRunner::new());
    let gpus = vec![GpuInfo {
        index: 0,
        vendor: GpuVendor::Nvidia,
        name: "NVIDIA MCP Test GPU".to_string(),
        memory_used_bytes: Some(4 * 1024 * 1024 * 1024),
        memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
        memory_utilization_percent: Some(16.7),
        gpu_utilization_percent: Some(20.0),
        temperature_celsius: Some(50.0),
        unified_memory: false,
    }];
    let memory = MemoryInfo {
        total_bytes: 64 * 1024 * 1024 * 1024,
        used_bytes: 16 * 1024 * 1024 * 1024,
        available_bytes: 40 * 1024 * 1024 * 1024,
        buffers_bytes: 2 * 1024 * 1024 * 1024,
        cached_bytes: 6 * 1024 * 1024 * 1024,
        swap_total_bytes: 0,
        swap_used_bytes: 0,
    };
    let system_monitor = Arc::new(FakeSystemMonitor::new(gpus, memory));
    let storage_monitor = Arc::new(FakeStorageMonitor::new(DiskUsage {
        path: "/srv/inference".to_string(),
        total_bytes: 200 * gib,
        used_bytes: 80 * gib,
        available_bytes: 120 * gib,
    }));
    let peer_client = Arc::new(FakePeerClient::new().with_peer(
        "http://peer-a.local:1337",
        NodeInfo {
            name: "Peer A".to_string(),
            icon: "amd".to_string(),
            icon_url: "/api/v1/icon".to_string(),
        },
    ));

    let engine = Arc::new(Engine::new(EngineEdges {
        clock: Arc::clone(&clock) as _,
        catalog,
        process_runner,
        system_monitor,
        storage_monitor,
        peer_client,
        port_probe: Arc::new(FakePortProbe::new()),
        chat_client: Arc::new(FakeOpenAiChatClient::new()),
        node_name: "mcp-host".to_string(),
        node_icon: "auto".to_string(),
        peers: vec![
            "http://peer-a.local:1337".to_string(),
            "http://peer-b.local:1337".to_string(),
        ],
    }));

    (engine, clock)
}

async fn mcp_post(
    router: &axum::Router,
    session_id: Option<&str>,
    payload: &Value,
) -> (StatusCode, http::HeaderMap, String) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::HOST, "localhost:1337")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream");

    if let Some(sid) = session_id {
        builder = builder.header("mcp-session-id", sid);
    }

    let request = builder
        .body(Body::from(serde_json::to_vec(payload).unwrap()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8(body.to_vec()).unwrap())
}

fn parse_mcp_json(body: &str) -> Value {
    let trimmed = body.trim();
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed).unwrap();
    }
    // Fallback for SSE framing if a response is streamed as `data: {...}`
    for line in trimmed.lines() {
        if let Some(data) = line.strip_prefix("data:") {
            let candidate = data.trim();
            if !candidate.is_empty() {
                return serde_json::from_str(candidate).unwrap();
            }
        }
    }
    panic!("could not parse MCP JSON response from body: {body}");
}

async fn initialize_session(router: &axum::Router) -> (String, Value) {
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {
                "name": "test-client",
                "version": "0.1.0"
            }
        }
    });

    let (status, headers, body) = mcp_post(router, None, &init_req).await;
    assert_eq!(status, StatusCode::OK, "initialize failed: {body}");
    let session_id = headers
        .get("mcp-session-id")
        .expect("expected mcp-session-id header")
        .to_str()
        .unwrap()
        .to_string();
    let init_resp = parse_mcp_json(&body);

    let initialized_notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    });
    let (notif_status, _, notif_body) =
        mcp_post(router, Some(&session_id), &initialized_notif).await;
    assert!(
        notif_status.is_success(),
        "notifications/initialized failed ({notif_status}): {notif_body}"
    );

    (session_id, init_resp)
}

async fn call_tool(
    router: &axum::Router,
    session_id: &str,
    req_id: u64,
    tool_name: &str,
    arguments: Value,
) -> Value {
    let req = json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": arguments
        }
    });
    let (status, _, body) = mcp_post(router, Some(session_id), &req).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "tools/call {tool_name} failed: {body}"
    );
    let parsed = parse_mcp_json(&body);
    assert!(
        parsed.get("error").is_none(),
        "unexpected JSON-RPC error for {tool_name}: {parsed}"
    );
    parsed["result"].clone()
}

fn tool_text(result: &Value) -> &str {
    result["content"][0]["text"]
        .as_str()
        .expect("expected text content block")
}

#[tokio::test]
async fn mcp_initialize_and_list_tools() {
    let (engine, _) = make_engine();
    let router = build_router(engine);

    let (session_id, init_resp) = initialize_session(&router).await;
    assert_eq!(
        init_resp["result"]["serverInfo"]["name"],
        "inference-manager"
    );
    assert!(init_resp["result"]["capabilities"]["tools"].is_object());

    let list_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    });
    let (status, _, body) = mcp_post(&router, Some(&session_id), &list_req).await;
    assert_eq!(status, StatusCode::OK, "tools/list failed: {body}");
    let parsed = parse_mcp_json(&body);
    let tools = parsed["result"]["tools"]
        .as_array()
        .expect("expected tools array");
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort_unstable();

    assert_eq!(
        names,
        vec![
            "get_node",
            "get_status",
            "get_telemetry",
            "list_models",
            "list_peers",
            "start_model",
            "stop_model",
            "validate_configs",
        ]
    );
}

#[tokio::test]
async fn mcp_tool_calls_cover_catalog_telemetry_and_lifecycle() {
    let (engine, clock) = make_engine();
    let router = build_router(engine);
    let (session_id, _) = initialize_session(&router).await;

    // 1. list_models
    let list_res = call_tool(&router, &session_id, 10, "list_models", json!({})).await;
    assert_ne!(list_res["isError"], json!(true));
    let models: Vec<ModelEntry> = serde_json::from_str(tool_text(&list_res)).unwrap();
    assert_eq!(models.len(), 3);
    assert_eq!(models[1].id, "model-a");

    // 2. validate_configs
    let val_res = call_tool(&router, &session_id, 11, "validate_configs", json!({})).await;
    assert_ne!(val_res["isError"], json!(true));
    let report: ValidationReport = serde_json::from_str(tool_text(&val_res)).unwrap();
    assert_eq!(report.total, 3);
    assert_eq!(report.valid, 2);
    assert_eq!(report.invalid, 1);

    // 3. get_telemetry
    let tel_res = call_tool(&router, &session_id, 12, "get_telemetry", json!({})).await;
    assert_ne!(tel_res["isError"], json!(true));
    let telemetry: SystemTelemetry = serde_json::from_str(tool_text(&tel_res)).unwrap();
    assert_eq!(telemetry.gpus.len(), 1);
    assert_eq!(telemetry.memory.buffers_bytes, 2 * 1024 * 1024 * 1024);
    assert_eq!(telemetry.memory.cached_bytes, 6 * 1024 * 1024 * 1024);
    let storage = telemetry.storage.expect("storage in MCP get_telemetry");
    assert_eq!(storage.models_bytes, 20 * 1024 * 1024 * 1024);

    // 3b. get_node
    let node_res = call_tool(&router, &session_id, 120, "get_node", json!({})).await;
    assert_ne!(node_res["isError"], json!(true));
    let node: NodeInfo = serde_json::from_str(tool_text(&node_res)).unwrap();
    assert_eq!(node.name, "mcp-host");
    assert_eq!(node.icon, "nvidia");
    assert_eq!(node.icon_url, "/api/v1/icon");

    // 3c. list_peers
    let peers_res = call_tool(&router, &session_id, 121, "list_peers", json!({})).await;
    assert_ne!(peers_res["isError"], json!(true));
    let peers: Vec<PeerInfo> = serde_json::from_str(tool_text(&peers_res)).unwrap();
    assert_eq!(peers.len(), 2);
    assert!(peers[0].online);
    assert_eq!(peers[0].name, "Peer A");
    assert!(!peers[1].online);
    assert_eq!(peers[1].name, "peer-b.local:1337");

    // 4. start_model
    let start_res = call_tool(
        &router,
        &session_id,
        13,
        "start_model",
        json!({ "id": "model-a" }),
    )
    .await;
    assert_ne!(start_res["isError"], json!(true));
    let proc: RunningProcess = serde_json::from_str(tool_text(&start_res)).unwrap();
    assert_eq!(proc.id, "model-a");
    assert_eq!(proc.port, 7331);
    assert_eq!(proc.pid, 1000);

    // 5. get_status after advancing clock
    clock.advance(30);
    let status_res = call_tool(&router, &session_id, 14, "get_status", json!({})).await;
    assert_ne!(status_res["isError"], json!(true));
    let snapshot: SystemStatus = serde_json::from_str(tool_text(&status_res)).unwrap();
    assert_eq!(snapshot.running_models, 1);
    assert_eq!(snapshot.loaded_models.len(), 1);
    assert_eq!(snapshot.loaded_models[0].uptime_secs, Some(30));

    // 6. start_model on conflicting port -> tool error
    let conflict_res = call_tool(
        &router,
        &session_id,
        15,
        "start_model",
        json!({ "id": "model-b" }),
    )
    .await;
    assert_eq!(conflict_res["isError"], json!(true));
    let conflict_err: Value = serde_json::from_str(tool_text(&conflict_res)).unwrap();
    assert_eq!(conflict_err["error"], "port_conflict");

    // 7. stop_model
    let stop_res = call_tool(
        &router,
        &session_id,
        16,
        "stop_model",
        json!({ "id": "model-a" }),
    )
    .await;
    assert_ne!(stop_res["isError"], json!(true));
    let stopped: StopResponse = serde_json::from_str(tool_text(&stop_res)).unwrap();
    assert_eq!(stopped.id, "model-a");
    assert_eq!(stopped.status, "stopped");

    // 8. stop_model when already stopped -> tool error
    let stop_again = call_tool(
        &router,
        &session_id,
        17,
        "stop_model",
        json!({ "id": "model-a" }),
    )
    .await;
    assert_eq!(stop_again["isError"], json!(true));
    let not_running_err: Value = serde_json::from_str(tool_text(&stop_again)).unwrap();
    assert_eq!(not_running_err["error"], "not_running");

    // 9. start_model unknown -> tool error
    let missing_res = call_tool(
        &router,
        &session_id,
        18,
        "start_model",
        json!({ "id": "unknown-model" }),
    )
    .await;
    assert_eq!(missing_res["isError"], json!(true));
    let missing_err: Value = serde_json::from_str(tool_text(&missing_res)).unwrap();
    assert_eq!(missing_err["error"], "model_not_found");
}
