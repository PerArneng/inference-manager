---
id: 004
name: http-api-web-ui
description: Serve REST API and dark-mode Web UI dashboard on port 1337
---

# 004 http-api-web-ui

**Depends on:** 001, 002, 003.

## Goal
Build `crates/inference_web` using `axum` on port `1337` (configurable via `--host` / `--port` / `INFERENCE_MANAGER_PORT`), exposing a clean JSON REST API and a professional embedded dark-mode Web UI showing installed GPUs, VRAM load, system memory (with buffers & cache), discovered/validated models, and one-click Start/Stop controls.

## Background
- `inference-manager` should be usable both programmatically via REST and interactively via a browser on port `1337` without requiring external CDN assets or a separate frontend build step.

## Approach
1. **REST API (`/api/v1/*`):**
   - `GET /api/v1/health` — liveness check (`{ "status": "ok", "version": "..." }`).
   - `GET /api/v1/status` — combined snapshot: loaded/running models, model summary counts, and live GPU + system memory telemetry.
   - `GET /api/v1/models` — list all discovered inference directories with `inference.yaml` metadata (`name`, `description`, `url`, `huggingfaceUrl`, `port`, `apiType`), validation status/errors, and running state (`stopped` | `running`, PID, uptime).
   - `POST /api/v1/models/{id}/start` — starts the specified model (returns `200` with running state or structured `4xx`/`409` on invalid config or port conflict).
   - `POST /api/v1/models/{id}/stop` — stops the specified model cleanly.
   - `GET /api/v1/telemetry` — live GPU(s) (vendor, name, VRAM used/total/percent, unified memory flag, utilization, temperature) and system RAM (total, used, buffers, cache, available, swap).
   - `GET /api/v1/validate` — validation report across all `inference.yaml` files.
   - `GET /api/v1/schema` — serves the embedded `inference.schema.json`.
2. **Embedded Web UI (`GET /`):**
   - Single self-contained HTML/CSS/JS asset embedded via `include_str!` (zero CDN dependencies, works offline on LAN).
   - Professional dark-mode design matching the cyan/slate brand icon:
     - Top bar with logo SVG, service status badge, and auto-refresh indicator.
     - Hardware cards: per-GPU VRAM usage bar (handling both discrete VRAM and unified memory like DGX Spark / Apple Silicon), plus System Memory card with stacked Used / Buffers / Cache / Free bar.
     - Models & Engines table/cards: status pill (Running / Stopped / Invalid), `name`, `description`, `apiType`, `port` (e.g. `7331`), clickable links to `url` and `huggingfaceUrl`, inline schema validation error expandable details, and Start / Stop buttons.
3. **Wire `serve` command in `crates/inference_cli`:**
   - Binds `0.0.0.0:1337` by default, installs graceful Ctrl+C / SIGTERM shutdown that stops running inference child processes cleanly.

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- HTTP router integration tests in `crates/inference_web/tests/` using `tower::ServiceExt::oneshot` against an `Engine` backed by in-memory fakes (testing all REST endpoints, error codes, and `GET /` returning `200 OK` HTML).
- Live manual check starting `inference-manager serve` on port `1337` and verifying API responses and Web UI rendering.

## Out of scope
- Authentication / TLS termination (LAN-scoped tool; reverse proxy can wrap it if needed).
- MCP endpoint (spec #5).

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
