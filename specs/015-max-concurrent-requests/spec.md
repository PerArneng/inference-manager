---
id: 015
name: max-concurrent-requests
description: Require maxConcurrentRequests in inference.yaml schema, types, UI, and docs
---

# 015 max-concurrent-requests

**Depends on:** 014.

## Goal
Add a mandatory `maxConcurrentRequests` positive integer field (`minimum: 1`) to `inference.schema.json` and `InferenceConfig` to declare the maximum number of parallel/concurrent inference requests a configured engine supports, and surface it across the CLI, REST API, MCP server, Web UI, and `README.md`.

## Background
- Local inference engines (e.g. `llama.cpp --parallel N`, `vLLM --max-num-seqs N`, `Ollama OLLAMA_NUM_PARALLEL`) allocate KV-cache slots based on maximum request concurrency.
- Downstream orchestrators, AI agents via MCP, and human operators in the Web UI need to know how many concurrent requests a loaded model can handle.
- `maxConcurrentRequests` is the standard camelCase API/configuration name matching `contextLength`, `apiType`, and `huggingfaceUrl`.

## Approach
1. **Schema (`inference.schema.json`):**
   - Add `"maxConcurrentRequests"` to `required` and `properties`:
     - `type: "integer"`, `minimum: 1`, description `"Maximum number of concurrent/parallel requests the inference engine is configured to serve (e.g. 1, 4, 8)."`
2. **Types & Core (`crates/inference_types`, `crates/inference_core`):**
   - Add `pub max_concurrent_requests: u32` (`#[serde(rename = "maxConcurrentRequests")]`) to `InferenceConfig` in `crates/inference_types/src/config.rs`.
   - Update all YAML and struct test fixtures across `inference_core`, `inference_edges`, `inference_web`, and `inference_cli`.
   - Add schema validation unit tests in `crates/inference_core/src/schema.rs` verifying missing, `0`, negative, float, and string values are rejected, and valid positive integers pass and deserialize cleanly.
3. **CLI & Web UI (`crates/inference_cli`, `crates/inference_web`):**
   - Surface `maxConcurrentRequests` in `inference_cli` human-readable `list` output (e.g. `parallel={}`).
   - Display a crisp badge on each valid model card in `crates/inference_web/assets/index.html` (e.g. `4 concurrent` with `title="Max concurrent requests: 4"`), and include it in model search filtering.
   - Assert in `crates/inference_web/tests/http_api_test.rs` that `/api/v1/schema` requires `maxConcurrentRequests` (`integer`, `minimum: 1`) and `/api/v1/models` serializes it.
4. **Docs (`README.md`):**
   - Add `maxConcurrentRequests: 4` to the example `inference.yaml` and add a Required: Yes row to the field table.

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- `uv run .agents/skills/gh-spec-driven/scripts/gh-spec-manager.py check --offline`.
- Schema unit tests confirm missing/zero/negative/non-integer `maxConcurrentRequests` fails validation and valid positive integers pass.
- Web API integration tests confirm `/api/v1/schema` and `/api/v1/models` expose `maxConcurrentRequests`.

## Out of scope
- Enforcing request-level concurrency limiting inside `inference-manager` itself (the field declares the engine's configured concurrency).

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
