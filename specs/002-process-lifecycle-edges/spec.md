---
id: 002
name: process-lifecycle-edges
description: Implement filesystem catalog and OS process runner edges with clean start/stop
---

# 002 process-lifecycle-edges

**Depends on:** 001.

## Goal
Implement the real OS adapters in `crates/inference_edges` for `Clock` (`SystemClock`), `ModelCatalog` (`FsModelCatalog`), and `ProcessRunner` (`OsProcessRunner`), plus CLI subcommands (`validate`, `list`, `serve`) in `crates/inference_cli` so `inference-manager` can discover `~/inference/*/inference.yaml`, validate them, and cleanly start/stop inference engines.

## Background
- Each managed inference engine lives in a subdirectory under the configured base directory (default `~/inference`).
- Stopping an inference server (which is often launched via a wrapper script like `./run-server.sh`) must terminate the entire process group cleanly (`SIGTERM` followed by `SIGKILL` after a grace period) so no orphaned GPU processes remain holding VRAM.

## Approach
1. **`SystemClock` (`crates/inference_edges/src/clock.rs`):** Implements `Clock` using `SystemTime::now()` / `Instant::now()`.
2. **`FsModelCatalog` (`crates/inference_edges/src/catalog.rs`):**
   - Scans immediate subdirectories of `inference_dir` (sorted deterministically by directory name).
   - Reads `<subdir>/inference.yaml` when present, passes raw YAML to the pure validator, and returns `Vec<ModelEntry>` with both valid entries and invalid entries (preserving exact schema/YAML error messages).
3. **`OsProcessRunner` (`crates/inference_edges/src/process.rs`):**
   - Spawns `start.command` with `start.args`, `start.env`, and `cwd` (defaulting to the model's subdirectory) in its own process group (`setsid` / `process_group(0)` on Unix).
   - Tracks running children in an internal mutex-guarded map, detects exited processes (`try_wait`), captures recent stdout/stderr lines in a bounded ring buffer for diagnostics, and rejects port conflicts if another managed process is already using the same port.
   - Clean `stop(id)`: sends `SIGTERM` to the negative PID (process group), waits up to a configurable timeout, escalates to `SIGKILL` if still alive, and reaps the child.
   - Implements `Drop` / `shutdown` to stop managed children cleanly on manager exit.
4. **CLI (`crates/inference_cli`):**
   - Single composition root wiring `Settings`, `SystemClock`, `FsModelCatalog`, `OsProcessRunner`, and `Engine`.
   - Subcommands: `validate` (exits non-zero if any `inference.yaml` is invalid), `list`, and `serve` (wired to web server in spec #4).

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Integration tests in `crates/inference_edges/tests/` using `tempfile::TempDir` exercising:
  - Valid & invalid `inference.yaml` discovery.
  - Spawning a real child process (e.g. `sh -c 'sleep 30'`), verifying running status & PID, stopping it cleanly, and verifying exit.
  - Port-conflict rejection when two entries share a port.

## Out of scope
- GPU and system memory telemetry (spec #3).
- HTTP API, Web UI, and MCP server (specs #4, #5).

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
