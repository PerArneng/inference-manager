#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use inference_core::testing::{
    FakeOpenAiChatClient, FakePortProbe, FakeProcessRunner, FakeSystemMonitor, ManualClock,
    MemoryModelCatalog,
};
use inference_core::{Engine, EngineEdges};
use inference_types::{ChatMessage, DomainError, GpuInfo, GpuVendor, MemoryInfo, ModelStatus};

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

const MODEL_C_OTHER_PORT_YAML: &str = r#"
name: model-c
description: Secondary model on port 7332
port: 7332
apiType: Ollama
contextLength: 65536
maxConcurrentRequests: 1
start:
  command: ./run-c.sh
"#;

const INVALID_MODEL_YAML: &str = r#"
name: broken-model
port: 0
"#;

fn make_engine() -> (Engine, Arc<ManualClock>, Arc<FakeProcessRunner>) {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let catalog = Arc::new(
        MemoryModelCatalog::default()
            .with_yaml("model-a", MODEL_A_YAML)
            .with_yaml("model-b", MODEL_B_SAME_PORT_YAML)
            .with_yaml("model-c", MODEL_C_OTHER_PORT_YAML)
            .with_yaml("broken", INVALID_MODEL_YAML),
    );
    let process_runner = Arc::new(FakeProcessRunner::new());
    let gpus = vec![GpuInfo {
        index: 0,
        vendor: GpuVendor::Nvidia,
        name: "RTX PRO 4500 Blackwell".to_string(),
        memory_used_bytes: Some(8 * 1024 * 1024 * 1024),
        memory_total_bytes: Some(32 * 1024 * 1024 * 1024),
        memory_utilization_percent: Some(25.0),
        gpu_utilization_percent: Some(12.0),
        temperature_celsius: Some(46.0),
        unified_memory: false,
    }];
    let memory = MemoryInfo {
        total_bytes: 128 * 1024 * 1024 * 1024,
        used_bytes: 32 * 1024 * 1024 * 1024,
        available_bytes: 96 * 1024 * 1024 * 1024,
        buffers_bytes: 2 * 1024 * 1024 * 1024,
        cached_bytes: 16 * 1024 * 1024 * 1024,
        swap_total_bytes: 0,
        swap_used_bytes: 0,
    };
    let system_monitor = Arc::new(FakeSystemMonitor::new(gpus, memory));
    let port_probe = Arc::new(FakePortProbe::new());

    let engine = Engine::new(EngineEdges {
        clock: clock.clone(),
        catalog,
        process_runner: process_runner.clone(),
        system_monitor,
        port_probe,
        chat_client: Arc::new(FakeOpenAiChatClient::new()),
    });

    (engine, clock, process_runner)
}

#[test]
fn lists_and_validates_all_models() {
    let (engine, _, _) = make_engine();

    let models = engine.list_models().expect("list models");
    assert_eq!(models.len(), 4);

    let broken = engine.get_model("broken").expect("get broken model");
    assert!(!broken.valid);
    assert_eq!(broken.status, ModelStatus::Invalid);
    assert!(!broken.issues.is_empty());

    let report = engine.validate_all().expect("validate all");
    assert_eq!(report.total, 4);
    assert_eq!(report.valid, 3);
    assert_eq!(report.invalid, 1);
    assert!(!report.is_all_valid());
}

#[test]
fn start_advance_uptime_and_stop_lifecycle() {
    let (engine, clock, runner) = make_engine();

    let proc = engine.start_model("model-a").expect("start model-a");
    assert_eq!(proc.id, "model-a");
    assert_eq!(proc.port, 7331);
    assert_eq!(proc.started_at_unix_secs, 1_700_000_000);

    clock.advance(42);

    let model = engine.get_model("model-a").expect("get running model-a");
    assert_eq!(model.status, ModelStatus::Running);
    assert_eq!(model.uptime_secs, Some(42));
    assert_eq!(model.process.as_ref().map(|p| p.pid), Some(proc.pid));

    let loaded = engine.loaded_models().expect("loaded models");
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id, "model-a");

    engine.stop_model("model-a").expect("stop model-a");
    assert!(engine
        .loaded_models()
        .expect("loaded after stop")
        .is_empty());
    assert_eq!(runner.started_history(), vec!["model-a"]);
    assert_eq!(runner.stopped_history(), vec!["model-a"]);
}

#[test]
fn rejects_port_conflict_and_allows_distinct_port() {
    let (engine, _, _) = make_engine();

    engine.start_model("model-a").expect("start model-a");

    let conflict = engine
        .start_model("model-b")
        .expect_err("port 7331 conflict should fail");
    assert_eq!(
        conflict,
        DomainError::PortConflict {
            port: 7331,
            existing_model_id: "model-a".to_string(),
        }
    );

    let proc_c = engine
        .start_model("model-c")
        .expect("model-c on 7332 should succeed");
    assert_eq!(proc_c.port, 7332);

    engine.shutdown().expect("shutdown all");
    assert!(engine.loaded_models().expect("none running").is_empty());
}

#[test]
fn rejects_starting_missing_invalid_or_already_running_model() {
    let (engine, _, _) = make_engine();

    let missing = engine.start_model("does-not-exist").expect_err("missing");
    assert_eq!(
        missing,
        DomainError::ModelNotFound {
            id: "does-not-exist".to_string()
        }
    );

    let invalid = engine.start_model("broken").expect_err("invalid config");
    assert!(matches!(invalid, DomainError::InvalidModelConfig { .. }));

    let proc = engine.start_model("model-a").expect("start model-a");
    let duplicate = engine.start_model("model-a").expect_err("already running");
    assert_eq!(
        duplicate,
        DomainError::AlreadyRunning {
            id: "model-a".to_string(),
            pid: proc.pid,
        }
    );
}

#[test]
fn rejects_stopping_non_running_model() {
    let (engine, _, _) = make_engine();

    let err = engine.stop_model("model-a").expect_err("not running");
    assert_eq!(
        err,
        DomainError::NotRunning {
            id: "model-a".to_string()
        }
    );
}

#[test]
fn returns_telemetry_and_combined_status_with_injected_clock() {
    let (engine, clock, _) = make_engine();

    engine.start_model("model-a").expect("start model-a");
    clock.advance(15);

    let telemetry = engine.telemetry().expect("telemetry");
    assert_eq!(telemetry.collected_at_unix_secs, 1_700_000_015);
    assert_eq!(telemetry.gpus.len(), 1);
    assert_eq!(telemetry.memory.buffers_bytes, 2 * 1024 * 1024 * 1024);

    let status = engine.status().expect("status");
    assert_eq!(status.total_models, 4);
    assert_eq!(status.valid_models, 3);
    assert_eq!(status.invalid_models, 1);
    assert_eq!(status.starting_models, 0);
    assert_eq!(status.running_models, 1);
    assert_eq!(status.loaded_models.len(), 1);
    assert_eq!(status.telemetry.collected_at_unix_secs, 1_700_000_015);
}

#[test]
fn transitions_from_stopped_to_starting_to_running_as_port_becomes_ready() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let catalog = Arc::new(
        MemoryModelCatalog::default()
            .with_yaml("model-a", MODEL_A_YAML)
            .with_yaml("model-c", MODEL_C_OTHER_PORT_YAML),
    );
    let process_runner = Arc::new(FakeProcessRunner::new());
    let system_monitor = Arc::new(FakeSystemMonitor::default());
    let port_probe = Arc::new(FakePortProbe::unready());

    let engine = Engine::new(EngineEdges {
        clock: clock.clone(),
        catalog,
        process_runner,
        system_monitor,
        port_probe: port_probe.clone(),
        chat_client: Arc::new(FakeOpenAiChatClient::new()),
    });

    // Initially stopped.
    let before = engine.get_model("model-a").expect("get model-a before");
    assert_eq!(before.status, ModelStatus::Stopped);
    assert!(before.process.is_none());

    // Start while port 7331 is not yet accepting connections -> Starting.
    let started = engine.start_model("model-a").expect("start model-a");
    assert!(!started.ready);
    clock.advance(3);

    let starting = engine.get_model("model-a").expect("get starting model-a");
    assert_eq!(starting.status, ModelStatus::Starting);
    assert_eq!(starting.uptime_secs, Some(3));
    assert_eq!(starting.process.as_ref().map(|p| p.ready), Some(false));

    let status_starting = engine.status().expect("status while starting");
    assert_eq!(status_starting.starting_models, 1);
    assert_eq!(status_starting.running_models, 0);
    assert_eq!(status_starting.loaded_models.len(), 1);
    assert_eq!(
        status_starting.loaded_models[0].status,
        ModelStatus::Starting
    );

    // Flip port 7331 to ready -> Running.
    port_probe.set_ready(7331, true);
    clock.advance(5);

    let running = engine.get_model("model-a").expect("get running model-a");
    assert_eq!(running.status, ModelStatus::Running);
    assert_eq!(running.uptime_secs, Some(8));
    assert_eq!(running.process.as_ref().map(|p| p.ready), Some(true));

    let status_running = engine.status().expect("status once running");
    assert_eq!(status_running.starting_models, 0);
    assert_eq!(status_running.running_models, 1);
    assert_eq!(status_running.loaded_models.len(), 1);
    assert_eq!(status_running.loaded_models[0].status, ModelStatus::Running);

    // Stopping a model while it is still starting is allowed.
    engine.start_model("model-c").expect("start model-c");
    assert_eq!(
        engine.get_model("model-c").expect("get model-c").status,
        ModelStatus::Starting
    );
    engine
        .stop_model("model-c")
        .expect("cancel starting model-c");
    assert_eq!(
        engine
            .get_model("model-c")
            .expect("get stopped model-c")
            .status,
        ModelStatus::Stopped
    );
}

#[test]
fn propagates_edge_errors_cleanly() {
    let clock = Arc::new(ManualClock::new(100));
    let engine = Engine::new(EngineEdges {
        clock,
        catalog: Arc::new(MemoryModelCatalog::failing("disk offline")),
        process_runner: Arc::new(FakeProcessRunner::new()),
        system_monitor: Arc::new(FakeSystemMonitor::failing("gpu driver unavailable")),
        port_probe: Arc::new(FakePortProbe::new()),
        chat_client: Arc::new(FakeOpenAiChatClient::new()),
    });

    assert_eq!(
        engine.list_models().expect_err("catalog failure"),
        DomainError::Catalog("disk offline".to_string())
    );
    assert_eq!(
        engine.telemetry().expect_err("telemetry failure"),
        DomainError::Telemetry("gpu driver unavailable".to_string())
    );
    assert!(engine.schema_json().contains("draft/2020-12/schema"));
}

#[test]
fn populates_chat_available_only_for_running_reachable_openai_models() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let catalog = Arc::new(
        MemoryModelCatalog::default()
            .with_yaml("model-a", MODEL_A_YAML)
            .with_yaml("model-c", MODEL_C_OTHER_PORT_YAML),
    );
    let port_probe = Arc::new(FakePortProbe::unready());
    let chat_client = Arc::new(FakeOpenAiChatClient::unavailable());

    let engine = Engine::new(EngineEdges {
        clock,
        catalog,
        process_runner: Arc::new(FakeProcessRunner::new()),
        system_monitor: Arc::new(FakeSystemMonitor::default()),
        port_probe: port_probe.clone(),
        chat_client: chat_client.clone(),
    });

    // Stopped OpenAI model -> chat_available is false.
    assert!(!engine.get_model("model-a").unwrap().chat_available);

    // Starting OpenAI model (port not ready) -> chat_available is false even if chat_client says available.
    engine.start_model("model-a").unwrap();
    chat_client.set_available(7331, Some("qwen-local".to_string()));
    assert_eq!(
        engine.get_model("model-a").unwrap().status,
        ModelStatus::Starting
    );
    assert!(!engine.get_model("model-a").unwrap().chat_available);

    // Running OpenAI model with reachable /v1/models -> chat_available is true.
    port_probe.set_ready(7331, true);
    let running_a = engine.get_model("model-a").unwrap();
    assert_eq!(running_a.status, ModelStatus::Running);
    assert!(running_a.chat_available);

    // Running OpenAI model when /v1/models becomes unreachable -> chat_available is false.
    chat_client.set_available(7331, None);
    assert!(!engine.get_model("model-a").unwrap().chat_available);

    // Running non-OpenAI (Ollama) model -> chat_available is always false.
    port_probe.set_ready(7332, true);
    chat_client.set_available(7332, Some("ollama-model".to_string()));
    engine.start_model("model-c").unwrap();
    let running_c = engine.get_model("model-c").unwrap();
    assert_eq!(running_c.status, ModelStatus::Running);
    assert!(!running_c.chat_available);
}

#[test]
fn chat_model_happy_path_fallback_and_validation_errors() {
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let catalog = Arc::new(
        MemoryModelCatalog::default()
            .with_yaml("model-a", MODEL_A_YAML)
            .with_yaml("model-c", MODEL_C_OTHER_PORT_YAML)
            .with_yaml("broken", INVALID_MODEL_YAML),
    );
    let port_probe = Arc::new(FakePortProbe::new());
    let chat_client = Arc::new(FakeOpenAiChatClient::new());
    chat_client.set_available(7331, Some("discovered-qwen".to_string()));
    chat_client.set_reply("Hello from local model!");
    chat_client.set_latency_ms(128);

    let engine = Engine::new(EngineEdges {
        clock,
        catalog,
        process_runner: Arc::new(FakeProcessRunner::new()),
        system_monitor: Arc::new(FakeSystemMonitor::default()),
        port_probe: port_probe.clone(),
        chat_client: chat_client.clone(),
    });

    let msg = vec![ChatMessage {
        role: "user".to_string(),
        content: "ping".to_string(),
    }];

    // Empty messages rejected.
    let empty_err = engine.chat_model("model-a", &[]).expect_err("empty");
    assert!(matches!(empty_err, DomainError::Validation(_)));

    let blank_err = engine
        .chat_model(
            "model-a",
            &[ChatMessage {
                role: "user".to_string(),
                content: "   ".to_string(),
            }],
        )
        .expect_err("blank");
    assert!(matches!(blank_err, DomainError::Validation(_)));

    // Missing model rejected.
    let missing_err = engine.chat_model("missing", &msg).expect_err("missing");
    assert_eq!(
        missing_err,
        DomainError::ModelNotFound {
            id: "missing".to_string()
        }
    );

    // Invalid model config rejected.
    let invalid_err = engine.chat_model("broken", &msg).expect_err("invalid");
    assert!(matches!(
        invalid_err,
        DomainError::InvalidModelConfig { .. }
    ));

    // Stopped OpenAI model rejected.
    let stopped_err = engine.chat_model("model-a", &msg).expect_err("stopped");
    assert_eq!(
        stopped_err,
        DomainError::NotRunning {
            id: "model-a".to_string()
        }
    );

    // Non-OpenAI model rejected even when running.
    engine.start_model("model-c").unwrap();
    let non_openai_err = engine.chat_model("model-c", &msg).expect_err("non-openai");
    assert!(matches!(non_openai_err, DomainError::Validation(_)));

    // Starting (port not ready) OpenAI model rejected.
    port_probe.set_ready(7331, false);
    engine.start_model("model-a").unwrap();
    let starting_err = engine.chat_model("model-a", &msg).expect_err("starting");
    assert_eq!(
        starting_err,
        DomainError::NotRunning {
            id: "model-a".to_string()
        }
    );

    // Running OpenAI model succeeds using discovered model id.
    port_probe.set_ready(7331, true);
    let resp = engine.chat_model("model-a", &msg).expect("chat succeeds");
    assert_eq!(resp.reply, "Hello from local model!");
    assert_eq!(resp.model, "discovered-qwen");
    assert_eq!(resp.latency_ms, 128);

    // Falls back to cfg.name when check_available returns empty string.
    chat_client.set_available(7331, Some(String::new()));
    let resp_fallback = engine
        .chat_model("model-a", &msg)
        .expect("chat fallback succeeds");
    assert_eq!(resp_fallback.model, "model-a");

    // Propagates upstream chat error cleanly.
    chat_client.fail_chat_with("upstream 500");
    let chat_err = engine.chat_model("model-a", &msg).expect_err("chat error");
    assert_eq!(chat_err, DomainError::Chat("upstream 500".to_string()));
}
