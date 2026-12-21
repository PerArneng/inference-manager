#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use inference_core::{Clock, ModelCatalog, ProcessRunner, StorageMonitor};
use inference_edges::{FsModelCatalog, FsStorageMonitor, OsProcessRunner, SystemClock};
use inference_types::{DomainError, InferenceConfig, ModelEntry, ModelStatus, StartCommand};
use tempfile::TempDir;

const VALID_ALPHA_YAML: &str = r#"
name: alpha-model
description: Valid alpha inference model
port: 7331
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: 4
start:
  command: sh
  args:
    - -c
    - "echo alpha-started; sleep 30"
"#;

const INVALID_SCHEMA_YAML: &str = r#"
name: broken-model
description: Missing required port and start fields
"#;

const INVALID_SYNTAX_YAML: &str = "name: [unterminated";

fn write_model_yaml(root: &Path, dir_name: &str, contents: &str) {
    let model_dir = root.join(dir_name);
    fs::create_dir_all(&model_dir).expect("create model dir");
    fs::write(model_dir.join("inference.yaml"), contents).expect("write inference.yaml");
}

fn make_entry(id: &str, dir: &Path, port: u16, script: &str) -> (ModelEntry, InferenceConfig) {
    let config = InferenceConfig {
        name: id.to_string(),
        description: format!("test model {id}"),
        url: None,
        huggingface_url: None,
        port,
        api_type: "OpenAI".to_string(),
        context_length: 32768,
        max_concurrent_requests: 4,
        start: StartCommand {
            command: "sh".to_string(),
            args: vec!["-c".to_string(), script.to_string()],
            env: BTreeMap::new(),
            cwd: None,
        },
    };
    let entry = ModelEntry::valid(
        id,
        dir.to_string_lossy().into_owned(),
        dir.join("inference.yaml").to_string_lossy().into_owned(),
        config.clone(),
    );
    (entry, config)
}

#[test]
fn system_clock_returns_current_unix_timestamp() {
    let clock = SystemClock::new();
    let now = clock.now_unix_secs();
    assert!(
        now > 1_700_000_000,
        "expected unix timestamp after 2023, got {now}"
    );
}

#[test]
fn fs_catalog_discovers_valid_and_invalid_models_deterministically() {
    let temp = TempDir::new().expect("create temp dir");
    let root = temp.path();

    // Create directories out of alphabetical order plus non-model noise.
    write_model_yaml(root, "zeta-invalid-syntax", INVALID_SYNTAX_YAML);
    write_model_yaml(root, "alpha-valid", VALID_ALPHA_YAML);
    write_model_yaml(root, "beta-invalid-schema", INVALID_SCHEMA_YAML);
    fs::create_dir_all(root.join("no-config-subdir")).expect("create empty subdir");
    fs::write(root.join("stray-file.txt"), "ignore me").expect("create stray file");

    let catalog = FsModelCatalog::new(root);
    let entries = catalog.list().expect("catalog list should succeed");

    let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["alpha-valid", "beta-invalid-schema", "zeta-invalid-syntax"]
    );

    let alpha = &entries[0];
    assert!(alpha.valid);
    assert_eq!(alpha.status, ModelStatus::Stopped);
    assert!(alpha.issues.is_empty());
    assert_eq!(
        alpha.config.as_ref().map(|c| c.name.as_str()),
        Some("alpha-model")
    );

    let beta = &entries[1];
    assert!(!beta.valid);
    assert_eq!(beta.status, ModelStatus::Invalid);
    assert!(beta.config.is_none());
    assert!(!beta.issues.is_empty());

    let zeta = &entries[2];
    assert!(!zeta.valid);
    assert_eq!(zeta.status, ModelStatus::Invalid);
    assert!(zeta.config.is_none());
    assert!(zeta
        .issues
        .iter()
        .any(|issue| issue.message.contains("invalid YAML")));
}

#[test]
fn fs_catalog_returns_empty_list_when_dir_does_not_exist() {
    let temp = TempDir::new().expect("create temp dir");
    let missing = temp.path().join("does-not-exist");

    let catalog = FsModelCatalog::new(&missing);
    let entries = catalog
        .list()
        .expect("missing inference dir should return empty list");
    assert!(entries.is_empty());
}

#[test]
fn fs_catalog_sums_recursive_file_sizes_without_following_symlinks() {
    let temp = TempDir::new().expect("create temp dir");
    let root = temp.path();

    write_model_yaml(root, "sized-model", VALID_ALPHA_YAML);
    let model_dir = root.join("sized-model");
    let nested = model_dir.join("weights");
    fs::create_dir_all(&nested).expect("create nested dir");
    fs::write(nested.join("shard-0.bin"), vec![0u8; 4096]).expect("write shard-0");
    fs::write(nested.join("shard-1.bin"), vec![1u8; 2048]).expect("write shard-1");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        // Self-referential directory symlink must not cause infinite recursion or double counting.
        symlink(&model_dir, nested.join("loop-link")).expect("create loop symlink");
    }

    let catalog = FsModelCatalog::new(root);
    let entries = catalog.list().expect("list catalog");
    assert_eq!(entries.len(), 1);
    let expected = VALID_ALPHA_YAML.len() as u64 + 4096 + 2048;
    assert_eq!(entries[0].size_bytes, expected);
}

#[cfg(unix)]
#[test]
fn fs_storage_monitor_reports_live_disk_usage_and_walks_up_missing_dirs() {
    let temp = TempDir::new().expect("create temp dir");
    let monitor = FsStorageMonitor::new(temp.path());
    let usage = monitor.disk_usage().expect("disk usage for existing dir");
    assert!(usage.total_bytes > 0);
    assert!(usage.used_bytes <= usage.total_bytes);
    assert!(usage.available_bytes <= usage.total_bytes);
    assert!(!usage.path.is_empty());

    let nested_missing = temp.path().join("not-yet-created").join("inference");
    let missing_monitor = FsStorageMonitor::new(&nested_missing);
    let fallback_usage = missing_monitor
        .disk_usage()
        .expect("disk usage should walk up to nearest existing parent");
    assert!(fallback_usage.total_bytes > 0);
}

#[test]
fn process_runner_spawns_tracks_logs_and_stops_cleanly() {
    let temp = TempDir::new().expect("create temp dir");
    let (entry, config) = make_entry(
        "sleep-model",
        temp.path(),
        7331,
        "echo hello-from-inference; sleep 30",
    );

    let runner = OsProcessRunner::new(Duration::from_secs(3));
    let started = runner
        .start(&entry, &config, 1_750_000_000)
        .expect("process should start");

    assert_eq!(started.id, "sleep-model");
    assert!(started.pid > 0);
    assert_eq!(started.port, 7331);
    assert_eq!(started.started_at_unix_secs, 1_750_000_000);

    // Wait briefly for stdout reader thread to capture the line.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut captured_log = false;
    while Instant::now() < deadline {
        let running = runner
            .get_running("sleep-model")
            .expect("get_running")
            .expect("process should still be running");
        if running
            .recent_logs
            .iter()
            .any(|line| line.contains("hello-from-inference"))
        {
            captured_log = true;
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert!(captured_log, "expected stdout line to be captured in logs");

    let all_running = runner.list_running().expect("list_running");
    assert_eq!(all_running.len(), 1);
    assert_eq!(all_running[0].pid, started.pid);

    // Duplicate start of same model should be rejected.
    let dup_err = runner
        .start(&entry, &config, 1_750_000_005)
        .expect_err("duplicate start should fail");
    assert_eq!(
        dup_err,
        DomainError::AlreadyRunning {
            id: "sleep-model".to_string(),
            pid: started.pid,
        }
    );

    // Stop cleanly and verify it is no longer running.
    runner.stop("sleep-model").expect("clean stop should work");
    assert!(runner
        .get_running("sleep-model")
        .expect("get_running")
        .is_none());
    assert!(runner.list_running().expect("list_running").is_empty());

    let second_stop = runner
        .stop("sleep-model")
        .expect_err("stopping again should return NotRunning");
    assert_eq!(
        second_stop,
        DomainError::NotRunning {
            id: "sleep-model".to_string()
        }
    );
}

#[test]
fn process_runner_rejects_port_conflicts() {
    let temp = TempDir::new().expect("create temp dir");
    let (entry_a, config_a) = make_entry("model-a", temp.path(), 7331, "sleep 30");
    let (entry_b, config_b) = make_entry("model-b", temp.path(), 7331, "sleep 30");

    let runner = OsProcessRunner::new(Duration::from_secs(2));
    runner
        .start(&entry_a, &config_a, 1_750_000_000)
        .expect("model-a should start");

    let conflict_err = runner
        .start(&entry_b, &config_b, 1_750_000_001)
        .expect_err("conflicting port should be rejected");
    assert_eq!(
        conflict_err,
        DomainError::PortConflict {
            port: 7331,
            existing_model_id: "model-a".to_string(),
        }
    );

    runner.stop("model-a").expect("stop model-a");

    // Once model-a is stopped, model-b can claim the port.
    runner
        .start(&entry_b, &config_b, 1_750_000_002)
        .expect("model-b should start after port is freed");
    runner.shutdown().expect("shutdown runner");
}

#[test]
fn process_runner_detects_natural_process_exit() {
    let temp = TempDir::new().expect("create temp dir");
    let (entry, config) = make_entry("short-lived", temp.path(), 7332, "exit 0");

    let runner = OsProcessRunner::new(Duration::from_secs(2));
    runner
        .start(&entry, &config, 1_750_000_000)
        .expect("short-lived process should start");

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if runner.get_running("short-lived").expect("poll").is_none() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "short-lived process should have been reaped"
        );
        thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(unix)]
#[test]
fn process_runner_escalates_to_sigkill_when_sigterm_is_ignored() {
    let temp = TempDir::new().expect("create temp dir");
    let (entry, config) = make_entry(
        "stubborn-model",
        temp.path(),
        7333,
        "trap '' TERM; sleep 30",
    );

    let runner = OsProcessRunner::new(Duration::from_millis(200));
    runner
        .start(&entry, &config, 1_750_000_000)
        .expect("stubborn process should start");

    // Give the shell a moment to install the SIGTERM trap.
    thread::sleep(Duration::from_millis(100));

    let stop_started = Instant::now();
    runner
        .stop("stubborn-model")
        .expect("stop should escalate to SIGKILL and reap cleanly");
    assert!(
        stop_started.elapsed() < Duration::from_secs(3),
        "SIGKILL escalation took unexpectedly long"
    );
    assert!(runner
        .get_running("stubborn-model")
        .expect("get_running")
        .is_none());
}

#[test]
fn process_runner_bounds_recent_log_ring_buffer() {
    let temp = TempDir::new().expect("create temp dir");
    let (entry, config) = make_entry(
        "noisy-model",
        temp.path(),
        7334,
        "i=1; while [ $i -le 20 ]; do echo line-$i; i=$((i+1)); done; sleep 30",
    );

    let runner = OsProcessRunner::with_log_capacity(Duration::from_secs(2), 5);
    runner
        .start(&entry, &config, 1_750_000_000)
        .expect("noisy process should start");

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut final_logs = Vec::new();
    while Instant::now() < deadline {
        if let Some(proc_info) = runner.get_running("noisy-model").expect("get_running") {
            if proc_info.recent_logs.iter().any(|l| l == "line-20") {
                final_logs = proc_info.recent_logs;
                break;
            }
        }
        thread::sleep(Duration::from_millis(25));
    }

    assert_eq!(
        final_logs,
        vec!["line-16", "line-17", "line-18", "line-19", "line-20"]
    );
    runner.stop("noisy-model").expect("stop noisy model");
}
