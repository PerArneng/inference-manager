#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_methods)]

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

const VALID_YAML: &str = r#"
name: cli-test-model
description: Valid model for CLI tests
port: 7331
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: 4
start:
  command: sh
  args: ["-c", "sleep 1"]
"#;

const INVALID_YAML: &str = r#"
name: cli-invalid-model
description: Missing port and start
"#;

fn write_model(root: &Path, id: &str, contents: &str) {
    let dir = root.join(id);
    fs::create_dir_all(&dir).expect("create model dir");
    fs::write(dir.join("inference.yaml"), contents).expect("write inference.yaml");
}

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_inference-manager")
}

#[test]
fn cli_validate_exits_zero_when_all_models_valid() {
    let temp = TempDir::new().expect("tempdir");
    write_model(temp.path(), "good-model", VALID_YAML);

    let output = Command::new(bin_path())
        .args(["validate", "--inference-dir"])
        .arg(temp.path())
        .output()
        .expect("run validate");

    assert!(output.status.success(), "expected exit 0, got {output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("1 valid, 0 invalid"));
}

#[test]
fn cli_validate_exits_nonzero_when_any_model_invalid() {
    let temp = TempDir::new().expect("tempdir");
    write_model(temp.path(), "good-model", VALID_YAML);
    write_model(temp.path(), "bad-model", INVALID_YAML);

    let output = Command::new(bin_path())
        .args(["validate", "--inference-dir"])
        .arg(temp.path())
        .output()
        .expect("run validate");

    assert!(
        !output.status.success(),
        "expected non-zero exit when invalid model present"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("1 valid, 1 invalid"));
    assert!(stdout.contains("[INVALID] bad-model"));
}

#[test]
fn cli_list_json_outputs_discovered_models() {
    let temp = TempDir::new().expect("tempdir");
    write_model(temp.path(), "alpha", VALID_YAML);

    let output = Command::new(bin_path())
        .args(["list", "--json", "--inference-dir"])
        .arg(temp.path())
        .output()
        .expect("run list --json");

    assert!(output.status.success(), "expected exit 0, got {output:?}");
    let parsed: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("stdout should be valid JSON");
    let array = parsed.as_array().expect("expected JSON array");
    assert_eq!(array.len(), 1);
    assert_eq!(array[0]["id"], "alpha");
    assert_eq!(array[0]["config"]["contextLength"], 32768);
    assert_eq!(array[0]["config"]["maxConcurrentRequests"], 4);
}

#[test]
fn cli_list_human_outputs_context_and_parallel() {
    let temp = TempDir::new().expect("tempdir");
    write_model(temp.path(), "alpha", VALID_YAML);

    let output = Command::new(bin_path())
        .args(["list", "--inference-dir"])
        .arg(temp.path())
        .output()
        .expect("run list");

    assert!(output.status.success(), "expected exit 0, got {output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("ctx=32768\tparallel=4\tsize="),
        "expected ctx, parallel, and size in stdout, got: {stdout}"
    );
}

#[test]
fn cli_serve_invalid_host_exits_nonzero() {
    let temp = TempDir::new().expect("tempdir");
    let output = Command::new(bin_path())
        .args(["serve", "--host", "not-an-ip", "--inference-dir"])
        .arg(temp.path())
        .output()
        .expect("run serve");

    assert!(
        !output.status.success(),
        "expected non-zero exit for invalid host, got {output:?}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("invalid bind address"));
}
