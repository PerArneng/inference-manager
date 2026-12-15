---
id: 014
name: context-length-and-gpu-dials
description: Require contextLength in inference.yaml schema and add GPU compute & temperature dials
---

# 014 context-length-and-gpu-dials

**Depends on:** 012, 013.

## Goal
Make `contextLength` a mandatory positive integer field in `inference.schema.json` and `InferenceConfig` (surfaced in CLI, REST API, MCP, Web UI, and `README.md`), and replace the plain GPU compute/temperature text pills in the Web UI with crisp inline SVG visual dials/gauges so operators can read GPU load and thermal headroom at a glance.

## Background
- Context window size (`contextLength`, e.g. `32768`, `131072`, `262144`) is critical for knowing how much KV-cache VRAM a local LLM setup uses and what workloads it can handle; capturing it as a mandatory `inference.yaml` field ensures every model entry declares it consistently.
- GPU compute utilization (`0–100%`) and temperature (`°C`) are currently rendered as small text pills; visual radial/arc dials make live telemetry much easier to scan during model startup and inference.

## Approach
1. **Schema (`inference.schema.json`):**
   - Add `"contextLength"` to `required` and `properties`:
     - `type: "integer"`, `minimum: 1`, clear description (e.g. `"Configured maximum context length in tokens (e.g. 32768, 131072)."`).
2. **Types & Core (`crates/inference_types`, `crates/inference_core`):**
   - Add `pub context_length: u64` (`#[serde(rename = "contextLength")]`) to `InferenceConfig` in `crates/inference_types`.
   - Update all existing YAML/struct test fixtures across `inference_core`, `inference_edges`, `inference_web`, and `inference_cli` to include `contextLength`.
   - Add schema validation unit tests in `crates/inference_core` verifying:
     - Missing `contextLength` is rejected.
     - `contextLength: 0` or negative or non-integer values are rejected.
     - Valid positive integer `contextLength` (e.g. `32768`) passes and deserializes cleanly.
3. **Web UI (`crates/inference_web/assets/index.html`):**
   - **Model cards:** Format and display `contextLength` as a crisp badge on each valid model card (e.g. `32K ctx`, `128K ctx`, `1M ctx` for exact power-of-two/round values or clean compact notation like `32.8K ctx` / exact comma-formatted value in `title` tooltip), and include it in model search filtering.
   - **GPU Compute & Temperature visual dials:**
     - Add a pure inline SVG radial/arc gauge helper (zero external libraries, smooth stroke-dashoffset animation matching the slate/cyan dark theme):
       - **Compute dial (`0–100%`):** cyan `#22D3EE` arc (< 85%), amber `#F59E0B` (85–94%), red `#F43F5E` (≥ 95%), center readout `NN%`, label `Compute`.
       - **Temperature dial (`0–100°C`):** cyan `#22D3EE` (< 65°C), amber `#F59E0B` (65–79°C), red `#F43F5E` (≥ 80°C), center readout `NN°C`, label `Temp`.
     - Render both dials cleanly side-by-side inside each GPU card (gracefully showing muted `N/A` dial or omitting cleanly when a GPU backend doesn't report compute or temperature).
4. **Docs (`README.md`):**
   - Add `contextLength: 32768` to the `inference.yaml` example and document `contextLength` (Required: Yes) in the field table.

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- `uv run .agents/skills/gh-spec-driven/scripts/gh-spec-manager.py check --offline`.
- Schema tests confirm missing/zero/negative `contextLength` fails validation and valid `contextLength` passes.
- Web API tests verify `contextLength` is serialized in `/api/v1/models` and `/api/v1/schema` includes `contextLength` in `required`.

## Out of scope
- Runtime auto-detection of context length from inference server APIs (this spec captures the declared `contextLength` in `inference.yaml`).
- Historical sparkline charts for GPU temperature or compute.

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
