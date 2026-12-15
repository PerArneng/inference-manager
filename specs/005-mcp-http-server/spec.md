---
id: 005
name: mcp-http-server
description: Mount Streamable HTTP MCP server using official Rust MCP SDK (rmcp) on port 1337
---

# 005 mcp-http-server

**Depends on:** 004.

## Goal
Embed a Streamable HTTP Model Context Protocol (MCP) server inside `crates/inference_web` at `/mcp` on port `1337` using the official Rust MCP SDK (`rmcp`, `https://github.com/modelcontextprotocol/rust-sdk`), exposing the same model catalog, validation, lifecycle control, and GPU/RAM telemetry capabilities to AI agents and MCP clients.

## Background
- AI coding agents and orchestrators should be able to discover available local inference models, check which model is loaded and how much GPU/RAM headroom exists, and switch models directly via standard MCP over HTTP without shelling out or scraping HTML.

## Approach
1. **Dependency:** Add `rmcp` (with `server`, `transport-streamable-http-server`, and `macros` features) from crates.io (official `modelcontextprotocol/rust-sdk`).
2. **MCP Server Handler (`crates/inference_web/src/mcp.rs`):**
   - Thin adapter holding `Arc<Engine>` (zero business logic; delegates every call to `Engine` facade methods).
   - Expose MCP tools:
     - `list_models` — lists all discovered inference engines/models with metadata (`name`, `description`, `url`, `huggingfaceUrl`, `port`, `apiType`), validation status, and running state.
     - `get_status` — returns currently loaded/running models plus live GPU and system memory (including buffers & cache) telemetry.
     - `get_telemetry` — returns detailed GPU(s) and system RAM telemetry.
     - `validate_configs` — validates all `inference.yaml` files against `inference.schema.json` and returns any errors.
     - `start_model` — starts a model by directory id (`id: String`).
     - `stop_model` — stops a running model by directory id (`id: String`).
3. **HTTP Mount:**
   - Mount `StreamableHttpService` at `/mcp` on the existing Axum router on port `1337` alongside `/` and `/api/v1/*`.
   - Document MCP client configuration snippet in `README.md`.

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Integration test in `crates/inference_web/tests/` sending MCP JSON-RPC `initialize`, `tools/list`, and `tools/call` (`list_models`, `get_status`, `start_model`, `stop_model`) requests over HTTP to `/mcp` against an `Engine` with in-memory fakes.

## Out of scope
- stdio MCP transport (HTTP Streamable transport is the primary target for remote/LAN hosts).

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
