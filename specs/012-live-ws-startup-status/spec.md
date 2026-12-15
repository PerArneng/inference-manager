---
id: 012
name: live-ws-startup-status
description: Add WebSocket live updates with adaptive cadence and startup readiness tracking
---

# 012 live-ws-startup-status

**Depends on:** 004, 005.

## Goal
Track true inference-engine startup readiness (`starting` vs `running`) by probing the configured inference port while a managed process is booting, and push live hardware telemetry and model status to the Web UI over a WebSocket (`/api/v1/ws`) that streams every **1 second** while any model is starting (or stopping) and automatically slows down to **5 seconds** once all models are steady.

## Background
- Currently `POST /api/v1/models/{id}/start` spawns the child process and returns immediately, causing the UI to flip straight to `Running` before the inference server finishes loading weights into VRAM and binds its port (e.g. `7331`).
- Currently the Web UI polls REST endpoints on a fixed 3-second `setInterval`, which misses rapid VRAM/RAM ramp-up during model load and keeps polling even when idle.
- Users want the **Start** button disabled with a clear `Starting...` state until the model is actually listening/ready, with 1-second live telemetry updates during startup that slow down once started.

## Approach
1. **Types (`crates/inference_types`):**
   - Add `ModelStatus::Starting` (serialized as `"starting"`), and optional `ready: bool` on `RunningProcess` (defaulting to `false` until the configured port is ready, or `true` in tests/fakes when appropriate).
   - Add `starting_models: usize` to `SystemStatus` (keep `running_models` for ready/running models, or count active models clearly; expose `startingModels` in JSON).
2. **Core (`crates/inference_core`):**
   - Add a `PortProbe` trait (plain noun, IO-free interface in `inference_core`, e.g. `fn is_ready(&self, port: u16) -> bool`), or include readiness probing inside `ProcessRunner` / `EngineEdges` via `PortProbe` so `inference_core` stays 100% IO-free!
   - Even cleaner: add `pub trait PortProbe: Send + Sync { fn is_ready(&self, port: u16) -> bool; }` to `crates/inference_core/src/traits.rs` (with `FakePortProbe` in `testing` defaulting to `true` or configurable per port!), inject it into `EngineEdges` (or optional default), and compute `ModelStatus::Starting` when a process is alive and `!port_probe.is_ready(proc.port)` and `ModelStatus::Running` once `port_probe.is_ready(proc.port)` is `true`.
   - `Engine::status()` reports `starting_models` and `running_models` accurately.
3. **Edges (`crates/inference_edges`):**
   - Implement `TcpPortProbe` (`crates/inference_edges/src/probe.rs`) implementing `PortProbe` via a short-timeout TCP connect (`127.0.0.1:<port>`, e.g. 150ms timeout).
   - Wire `TcpPortProbe` in `crates/inference_cli/src/main.rs`.
4. **WebSocket endpoint (`crates/inference_web`):**
   - Enable `ws` feature on `axum` in `Cargo.toml`.
   - Add `GET /api/v1/ws` upgrading to a WebSocket stream that sends JSON live snapshots (`{ type: "snapshot", version, intervalMs, status, models }`) immediately on connect and then on an adaptive ticker:
     - **1000 ms** whenever any model has `status == "starting"` (or right after a start/stop action).
     - **5000 ms** when all models are steady (`running`, `stopped`, or `invalid`).
   - Support an optional client-sent `"refresh"` text message so the UI can trigger an immediate snapshot after clicking Start/Stop without waiting for the next tick.
5. **Web UI (`crates/inference_web/assets/index.html`):**
   - Connect to `ws(s)://<host>/api/v1/ws` when `Live updates: ON` (replaces fixed polling as primary transport, with automatic exponential backoff reconnect and graceful fallback to REST refresh on manual Refresh).
   - Display the live cadence in the top bar (e.g. `Live · 1s` while starting, `Live · 5s` when steady, `Paused` when toggled off).
   - Render `status === "starting"` with a pulsing amber **`Starting...`** pill, amber card accent, **Start** button disabled (or replaced with a disabled `Starting...` indicator alongside a **Stop** button to cancel startup if needed).

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Unit tests in `inference_core` verifying `ModelStatus::Starting` -> `ModelStatus::Running` transition via `FakePortProbe`, plus `architecture_test.rs` passing.
- Edge test in `inference_edges` verifying `TcpPortProbe` returns `false` on an unbound port and `true` on a bound `TcpListener`.
- Integration test in `crates/inference_web/tests/` connecting a real WebSocket client to `/api/v1/ws` (on an ephemeral `127.0.0.1:0` listener), verifying initial snapshot, `intervalMs == 1000` while a model is `starting`, and `intervalMs == 5000` once `FakePortProbe` flips to ready (`running`).

## Out of scope
- Full streaming process stdout/stderr log viewer in the browser (future spec).
- Custom HTTP healthcheck path configuration in `inference.yaml` (TCP port readiness is sufficient for v0.2).

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
