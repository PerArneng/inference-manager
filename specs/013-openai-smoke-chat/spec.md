---
id: 013
name: openai-smoke-chat
description: Add rudimentary OpenAI smoke-test chat button and modal for running models
---

# 013 openai-smoke-chat

**Depends on:** 012.

## Goal
Add a **Chat** button next to **Stop** on running models whose `apiType` is OpenAI-compatible, enabled only when the model's OpenAI API is actually reachable (`/v1/models` responds `2xx`), opening a minimal in-memory chat modal with **Send**, **Clear session**, and **Close** to quickly smoke-test a loaded model directly from the Web UI.

## Background
- After starting an OpenAI-compatible local inference engine (e.g. `llama.cpp`, `vLLM`, `SGLang`, `Ollama`), operators want a one-click way to verify the model responds coherently without opening another tool or crafting a `curl` command.
- Because the dashboard is often accessed over a LAN, proxying chat and availability checks through `inference-manager` avoids browser CORS issues and works even when port `7331` is only reachable on loopback.
- This is strictly a rudimentary smoke test: no chat persistence, no saved history, no system prompt editor or multi-session management.

## Approach
1. **Types (`crates/inference_types`):**
   - Add `chat_available: bool` (`#[serde(default)]`, serialized as `chatAvailable`) to `ModelEntry`.
   - Add `ChatMessage { role: String, content: String }`, `ChatRequest { messages: Vec<ChatMessage> }`, and `ChatResponse { reply: String, model: String, latency_ms: u64 }` (camelCase JSON).
2. **Core (`crates/inference_core`):**
   - Add a pure helper `is_openai_api_type(api_type: &str) -> bool` (case-insensitive check for `"openai"`).
   - Add `pub trait OpenAiChatClient: Send + Sync`:
     - `fn check_available(&self, port: u16) -> Option<String>` — probes `GET http://127.0.0.1:{port}/v1/models` and returns `Some(discovered_model_id)` (or `Some(String::new())` if 2xx with no list) when reachable, `None` otherwise.
     - `fn chat(&self, port: u16, model: &str, messages: &[ChatMessage]) -> Result<ChatResponse, DomainError>` — calls `POST http://127.0.0.1:{port}/v1/chat/completions` (`stream: false`) and returns the assistant's reply + elapsed latency.
   - Add `FakeOpenAiChatClient` in `inference_core::testing` (configurable availability per port + canned/echo reply or error).
   - Inject `chat_client: Arc<dyn OpenAiChatClient>` into `EngineEdges` and `Engine`:
     - When computing a model entry, if `status == ModelStatus::Running` and `is_openai_api_type(&cfg.api_type)`, set `chat_available = self.chat_client.check_available(port).is_some()`.
     - Add `Engine::chat_model(&self, id: &str, messages: &[ChatMessage]) -> Result<ChatResponse, DomainError>` verifying the model exists, is running, has an OpenAI-compatible `apiType`, and has non-empty messages; resolves model name from `check_available(port)` (falling back to `cfg.name`) and delegates to `chat_client.chat(...)`.
   - Keep `inference_core` 100% IO-free (`architecture_test.rs` and `clippy.toml` must pass).
3. **Edges & CLI (`crates/inference_edges`, `crates/inference_cli`):**
   - Implement `HttpOpenAiChatClient` in `crates/inference_edges/src/openai_chat.rs` using `reqwest` with `default-features = false` + `["blocking", "json"]` (no TLS/OpenSSL needed since it only talks to `http://127.0.0.1:{port}` loopback, keeping Linux ARM64 cross-compilation zero-dependency!).
     - `check_available`: `GET http://127.0.0.1:{port}/v1/models` with a short 250ms timeout; returns `Some(first_id_or_empty)` on 2xx, `None` otherwise.
     - `chat`: `POST http://127.0.0.1:{port}/v1/chat/completions` with a generous timeout (e.g. 120s for slow LLM prefill/generation), extracts `choices[0].message.content`, and returns `ChatResponse { reply, model, latency_ms }`.
   - Wire `HttpOpenAiChatClient` in `crates/inference_cli/src/main.rs`.
   - Add edge test in `crates/inference_edges/tests/openai_chat_test.rs` against a tiny local mock HTTP server (`TcpListener` or Axum) verifying `check_available` (returns `Some(model_id)` when 200, `None` when closed/500) and `chat` (parses `choices[0].message.content`).
4. **Web API (`crates/inference_web`):**
   - Add `POST /api/v1/models/{id}/chat` accepting `ChatRequest` and returning `200 OK` `ChatResponse` (or structured `400`/`404`/`409`/`502` JSON error).
   - Add HTTP integration tests in `crates/inference_web/tests/http_api_test.rs` covering `chatAvailable` on `/api/v1/models`, `POST /api/v1/models/{id}/chat` happy path, non-OpenAI model rejection, stopped model rejection, and empty messages rejection.
5. **Web UI (`crates/inference_web/assets/index.html`):**
   - On running models with OpenAI-compatible `apiType`, render a **Chat** button right next to **Stop**:
     - Enabled when `m.chatAvailable === true`, disabled (with tooltip e.g. `"Waiting for OpenAI API..."`) when `false`.
   - Clicking **Chat** opens a clean dark-mode modal overlay:
     - Header: model name + port + **Clear session** button + **Close** button (also closes on `Esc` or backdrop click).
     - Body: scrollable message list (in-memory only for the open session; cleared on Clear session or Close).
     - Footer: text input/textarea + **Send** button (`Enter` to send, `Shift+Enter` for newline; disables Send while awaiting reply and shows a simple `Thinking...` indicator; displays assistant reply + latency ms or inline error message).

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- `uv run .agents/skills/gh-spec-driven/scripts/gh-spec-manager.py check --offline`.
- Core unit tests for `is_openai_api_type`, `chatAvailable`, and `Engine::chat_model` (happy + bad cases).
- Edge test in `crates/inference_edges/tests/openai_chat_test.rs` exercising `HttpOpenAiChatClient` against a local mock HTTP server.
- Web integration test in `crates/inference_web/tests/http_api_test.rs` exercising `POST /api/v1/models/{id}/chat`.

## Out of scope
- Persistent chat history, database/localStorage saving, markdown rendering, streaming SSE token-by-token output, system prompt / temperature controls, or Anthropic/Ollama-native chat formats.

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
