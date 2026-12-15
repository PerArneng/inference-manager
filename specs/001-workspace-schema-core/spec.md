---
id: 001
name: workspace-schema-core
description: Scaffold Rust workspace, inference.schema.json, validation, traits, and Engine facade
---

# 001 workspace-schema-core

**Depends on:** none.

## Goal
Establish the trait-fronted, IO-isolated Rust Cargo workspace for `inference-manager`, ship the Draft 2020-12 `inference.schema.json`, implement pure `inference.yaml` parsing and JSON Schema validation, define the core edge traits (`Clock`, `ModelCatalog`, `ProcessRunner`, `SystemMonitor`), and implement the `Engine` facade with full in-memory unit and facade tests.

## Background
- `inference-manager` scans a configured base directory (default `~/inference`) where each subdirectory contains an `inference.yaml` describing a local AI inference engine/model.
- Following `.agents/skills/rust-architecture/SKILL.md`, all domain logic, schema validation, and policy must live in pure Rust crates (`inference_types`, `inference_core`) with zero OS/network/clock/env IO, enforced by `clippy.toml` and `tests/architecture_test.rs`.

## Approach
1. **Workspace root:**
   - `Cargo.toml` with members `crates/inference_types`, `crates/inference_core`, `crates/inference_edges`, `crates/inference_web`, `crates/inference_cli` (stubbing `edges`, `web`, `cli` so the workspace compiles cleanly from day one).
   - `[workspace.lints]` with `unsafe_code = "warn"`, `clippy::all = "warn"`, `unwrap_used = "warn"`, `expect_used = "warn"`, `print_stdout = "warn"`, `print_stderr = "warn"`, `dbg_macro = "warn"`.
   - `clippy.toml` with `disallowed-methods` blocking `SystemTime::now`, `Instant::now`, `thread::sleep`, `env::var`, `env::vars`, `fs::read`, `fs::write`, `File::open`.
2. **Schema (`inference.schema.json` at repo root, embedded via `include_str!`):**
   - Draft 2020-12 JSON Schema validating `inference.yaml`:
     - `name` (required string, non-empty)
     - `description` (required string, non-empty)
     - `url` (optional URI string)
     - `huggingfaceUrl` (optional URI string)
     - `port` (required integer `1..=65535`, default `7331`)
     - `apiType` (required free-text string, e.g. `"OpenAI"`)
     - `start` (required object: `command` non-empty string, optional `args: string[]`, optional `env: Record<string, string>`, optional `cwd: string`)
3. **Pure crates:**
   - `crates/inference_types`: `InferenceConfig`, `StartCommand`, `ModelEntry` (valid/invalid status, validation errors, directory id), `RunningProcess`, `ModelStatus`, `GpuInfo`, `MemoryInfo`, `SystemTelemetry`, `Settings` (with pure `Settings::from_vars`), `DomainError`.
   - `crates/inference_core`:
     - Traits (plain nouns): `Clock`, `ModelCatalog`, `ProcessRunner`, `SystemMonitor`.
     - Pure YAML + JSON Schema validator (`validate_inference_yaml`) returning structured `ValidationIssue` lists.
     - `Engine` facade accepting `EngineEdges` via constructor injection, exposing `list_models`, `get_model`, `validate_all`, `start_model`, `stop_model`, `loaded_models`, `telemetry`, `schema_json`.
     - `#[cfg(feature = "testing")] pub mod testing;` with hand-written fakes (`ManualClock`, `MemoryModelCatalog`, `FakeProcessRunner`, `FakeSystemMonitor`).
     - `tests/architecture_test.rs` copied from `.agents/skills/rust-architecture/assets/architecture_test.rs`.
     - Happy and bad-case unit tests + `tests/engine_test.rs`.

## Verification
- `cargo fmt --check` passes.
- `cargo clippy --workspace --all-targets -- -D warnings` passes with 0 warnings.
- `cargo test --workspace` passes, including `architecture_test.rs`, schema validation tests (valid configs, missing required fields, bad port, unknown fields), `Settings::from_vars` tests, and `Engine` facade tests against in-memory fakes.

## Out of scope
- Real filesystem scanning, OS process spawning, GPU/RAM telemetry collection, HTTP server, and MCP server (handled in specs #2–#5).

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
