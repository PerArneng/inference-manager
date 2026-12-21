---
id: 018
name: disk-storage-and-peer-fleet
description: Add model disk storage breakdown, per-model sizes, node identity icons, and peer fleet bar
---

# 018 disk-storage-and-peer-fleet

**Depends on:** 015, 017.

## Goal
1. Surface **disk storage telemetry** for the filesystem hosting the configured inference models directory (`totalBytes`, `usedBytes`, `modelsBytes`, `otherUsedBytes`, `availableBytes`) and **per-model directory size** (`sizeBytes`) across the REST API, MCP server, CLI, and Web UI (rendered as a stacked breakdown bar matching the System Memory card).
2. Add **node identity** (`name` + brand/hardware SVG `icon` + `iconUrl`) and a configurable **peer inference managers** list (`peers`) so each `inference-manager` announces its name and SVG icon over the API and displays a clickable horizontal fleet bar at the top of the Web UI linking to all peer machines.

## Background
- Local LLM weights (GGUF/safetensors) routinely consume tens to hundreds of gigabytes; operators need immediate visibility into both total disk headroom and how much space is occupied by models vs. other files, plus each individual model's footprint.
- Operators running multiple inference hosts on a LAN (e.g. an Acer Veriton workstation, an AMD Radeon host, a Mac Studio, or an NVIDIA DGX Spark) want one-click navigation between every `inference-manager` dashboard with recognizable vendor/hardware icons.

## Approach
1. **Types (`crates/inference_types`):**
   - Add `size_bytes: u64` (`#[serde(default)]`, serialized as `sizeBytes`) to `ModelEntry`.
   - Add `StorageInfo` (`path`, `total_bytes`, `used_bytes`, `models_bytes`, `other_used_bytes`, `available_bytes`, camelCase JSON) and add `pub storage: Option<StorageInfo>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`) to `SystemTelemetry`.
   - Add `NodeInfo { pub name: String, pub icon: String, pub icon_url: String }` (`iconUrl`) and `PeerInfo { pub url: String, pub name: String, pub icon: String, pub icon_url: String, pub online: bool }` (`iconUrl`).
   - Add `node: Option<NodeInfo>` to `SystemStatus` (optional with `#[serde(default)]` for backwards compatibility).
   - Extend `Settings`:
     - `node_name: String` (`INFERENCE_MANAGER_NAME`, `--name`, or YAML config `name`, defaulting to `"inference-manager"` in pure `Settings::from_vars` and host hostname in CLI if unset).
     - `node_icon: String` (`INFERENCE_MANAGER_ICON`, `--icon`, or YAML config `icon`, defaulting to `"auto"`).
     - `peers: Vec<String>` (`INFERENCE_MANAGER_PEERS` comma-separated, repeatable `--peer <URL>`, or YAML config `peers: [...]`; normalized by trimming trailing slashes and deduplicating).
     - Support an optional YAML manager config file (`--config <path>` / `INFERENCE_MANAGER_CONFIG`, plus auto-loading `<inference_dir>/manager.yaml` if present) parsed via a pure `ManagerFileConfig` deserializer in `inference_types` (env vars and CLI flags override file values).
2. **Core (`crates/inference_core`):**
   - Pure helper `resolve_node_icon(configured_icon: &str, node_name: &str, gpus: &[GpuInfo]) -> &'static str`:
     - Supports explicit icons: `"apple"`, `"nvidia"`, `"amd"`, `"acer"`, `"intel"`, `"linux"`, `"server"`.
     - When `"auto"` (or unknown), matches keywords in `node_name` (`acer`/`veriton`, `mac`/`apple`/`m1`..`m5`, `amd`/`radeon`/`rocm`/`r9700`, `nvidia`/`dgx`/`spark`/`rtx`/`geforce`/`blackwell`, `intel`, `linux`), then falls back to detected `GpuVendor` (`Apple`/`Nvidia`/`Amd`), then `"server"`.
   - Pure helper `fallback_peer_name(url: &str) -> String` extracting host[:port] when a peer is unreachable.
   - Add `pub trait StorageMonitor: Send + Sync { fn disk_usage(&self) -> Option<DiskUsage>; }` (or extend `SystemMonitor` / `EngineEdges` with `storage_monitor: Arc<dyn StorageMonitor>` and `peer_client: Arc<dyn PeerClient>`), with hand-written `FakeStorageMonitor` and `FakePeerClient` in `inference_core::testing`.
   - In `Engine`:
     - Enrich `telemetry()` with `StorageInfo` combining `storage_monitor.disk_usage()` and `models_bytes = sum(entry.size_bytes)` across discovered models (`other_used_bytes = used_bytes.saturating_sub(models_bytes)`).
     - Add `Engine::node_info(&self) -> NodeInfo` (resolving icon via `resolve_node_icon` and setting `icon_url: "/api/v1/icon"`).
     - Add `Engine::list_peers(&self) -> Vec<PeerInfo>` querying each configured peer URL via `PeerClient` (preserving configured order, falling back cleanly when offline).
   - Keep `inference_core` 100% IO-free (`architecture_test.rs` and `clippy.toml` must pass).
3. **Edges (`crates/inference_edges`):**
   - In `FsModelCatalog`: recursively sum file lengths (`symlink_metadata` without following directory symlinks to avoid cycles) for each model directory to populate `ModelEntry.size_bytes`.
   - Add `FsStorageMonitor` (`crates/inference_edges/src/storage.rs`): queries filesystem capacity (`total_bytes`, `available_bytes`, `used_bytes`) for `inference_dir` (walking up to nearest existing parent if `inference_dir` does not exist yet) via Unix `libc::statvfs` (Linux & macOS, zero external binaries).
   - Add `HttpPeerClient` (`crates/inference_edges/src/peers.rs`): queries `GET <peer_url>/api/v1/node` with `reqwest::blocking` (`no_proxy()`, 800ms timeout) and resolves relative `iconUrl` against `<peer_url>` so the UI can load `<peer_url>/api/v1/icon` directly.
   - Wire `FsStorageMonitor`, `HttpPeerClient`, and optional `manager.yaml` / `--config` loading in `crates/inference_cli/src/main.rs` (plus `--name`, `--icon`, `--peer`, `--config` flags on `serve` and `size` in `list`).
4. **Web API, Icons & MCP (`crates/inference_web`):**
   - Add `crates/inference_web/src/icons.rs` with clean, flat 2D embedded SVG brand/hardware icons (`apple`, `nvidia`, `amd`, `acer`, `intel`, `linux`, `server`).
   - Add REST endpoints:
     - `GET /api/v1/node` -> `NodeInfo` (`{ name, icon, iconUrl }`)
     - `GET /api/v1/icon` -> `200 OK` `image/svg+xml` for this node's resolved icon
     - `GET /api/v1/icons/{name}` -> `200 OK` `image/svg+xml` (or `404`)
     - `GET /api/v1/peers` -> `Vec<PeerInfo>`
     - Include `node` (`name`, `icon`, `iconUrl`) in `GET /api/v1/health` and `GET /api/v1/status` (and WebSocket snapshots).
   - MCP (`crates/inference_web/src/mcp.rs`):
     - `list_models`, `get_status`, `get_telemetry` automatically include `sizeBytes`, `storage`, and `node`.
     - Add `get_node` and `list_peers` MCP tools.
5. **Web UI (`crates/inference_web/assets/index.html`):**
   - **Top Fleet Row:** Render a sleek horizontal row of machine links at the top of the UI:
     - Current node pill first (highlighted as active, showing `<img src="/api/v1/icon">` + node `name` + green dot).
     - Clickable `<a href="...">` pills for every configured peer showing its SVG icon (`iconUrl` with `/api/v1/icons/server` fallback), announced `name`, and online/offline status dot.
     - Refresh peers on initial load and periodically (every ~30s) or on manual Refresh.
   - **Model Storage Card:** In the Hardware Telemetry grid, render a **Model Storage** card using the exact same stacked breakdown bar style as **System Memory**:
     - Segments: **Models** (emerald/cyan), **Other Used** (slate/blue), **Free** (track).
     - Legend with exact GiB/TiB amounts and free percentage, plus mount/path subtitle.
   - **Model Cards:** Display each model's disk footprint (`sizeBytes`, formatted e.g. `26.2 GiB`) as a crisp tag on the card.
6. **Docs (`README.md`):**
   - Document `manager.yaml` / `--config`, `--name`, `--icon`, `--peer` / `INFERENCE_MANAGER_PEERS`, new `/api/v1/node`, `/api/v1/icon`, `/api/v1/peers` endpoints, and new MCP tools.

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- `uv run .agents/skills/gh-spec-driven/scripts/gh-spec-manager.py check --offline`.
- Core tests: `resolve_node_icon` (explicit + keyword + GPU fallback), `StorageInfo` breakdown calculation (`models_bytes` + `other_used_bytes`), `Engine::list_peers` (online + offline fallback), `Settings` / `ManagerFileConfig` parsing, `architecture_test.rs`.
- Edge tests: `FsModelCatalog` recursive `size_bytes` calculation, `FsStorageMonitor` live `statvfs` smoke test, isolated `HttpPeerClient` test against a local mock HTTP server.
- Web & MCP tests: `/api/v1/node`, `/api/v1/icon`, `/api/v1/icons/{name}`, `/api/v1/peers`, `storage` in `/api/v1/telemetry` & `/api/v1/status`, `sizeBytes` in `/api/v1/models`, and MCP `get_node` / `list_peers` / `get_telemetry` tests.

## Out of scope
- Remote model start/stop proxy across peers (clicking a peer opens that peer's own dashboard directly).
- Polling external internet URLs for SVG icons at runtime (all brand/hardware SVGs are embedded locally for zero-CDN offline LAN operation).

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
