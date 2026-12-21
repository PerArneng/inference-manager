<p align="center">
  <img src="docs/logo.png" alt="inference-manager logo" width="128" height="128" />
</p>

<h1 align="center">inference-manager</h1>

<p align="center">
  A lightweight Rust manager for local AI inference engines — schema-validated model directories, REST API, dark-mode Web UI, GPU &amp; system memory telemetry, and a built-in Streamable HTTP MCP server.
</p>

---

## Features

- **Directory-driven catalog:** Scans a configured base directory (default `~/inference`) where each subdirectory holds a self-contained inference setup and an `inference.yaml` manifest.
- **JSON Schema validation:** Ships with `inference.schema.json` (Draft 2020-12) and validates every discovered `inference.yaml`, surfacing clear validation errors in the CLI, REST API, Web UI, and MCP tools.
- **Process lifecycle control:** Start, stop, and inspect running inference engines with clean process-group shutdown and standardized inference port `7331` (configurable per model).
- **REST API & Web UI (port `1337`):** Clean, zero-CDN dark-mode dashboard and JSON API showing available models, loaded status, start/stop controls, GPU telemetry, and system memory with buffers & cache.
- **Cross-platform GPU & memory telemetry:**
  - **NVIDIA:** Blackwell & Ampere/Ada/Hopper GPUs (including RTX PRO 4500, RTX PRO 2000) and **NVIDIA DGX Spark** (Grace Blackwell unified memory).
  - **AMD ROCm:** RDNA / CDNA GPUs via `amd-smi` / `rocm-smi` / sysfs.
  - **Apple Silicon:** macOS ARM64 unified memory telemetry.
  - **System RAM:** Total, used, available, **buffers**, and **cache**.
- **Built-in HTTP MCP server:** Uses the official [Rust MCP SDK (`rmcp`)](https://github.com/modelcontextprotocol/rust-sdk) over Streamable HTTP (`/mcp` on port `1337`), allowing AI clients and agents to inspect available models, check hardware load, and start/stop inference engines.
- **Prebuilt release binaries:** Automated GitHub Actions builds for Linux `x86_64`, Linux `aarch64`, and macOS `aarch64`.
- **Model Storage & Disk Telemetry:** Reports disk usage breakdown for the volume hosting the inference directory (Models vs. Other vs. Free) alongside per-model directory footprints (`sizeBytes`).
- **Node Identity & Peer Fleet Bar:** Announces each host's display name and embedded brand/hardware SVG icon (`apple`, `nvidia`, `amd`, `acer`, `intel`, `linux`, `server`), with a clickable top fleet bar linking to peer `inference-manager` hosts on your LAN.

## Installation / Prebuilt Releases

Prebuilt release tarballs and `SHA256SUMS.txt` are published on [GitHub Releases](https://github.com/PerArneng/inference-manager/releases) for:

| Platform | Target triple |
|---|---|
| Linux x86_64 | `x86_64-unknown-linux-gnu` |
| Linux ARM64 (e.g. DGX Spark, Raspberry Pi) | `aarch64-unknown-linux-gnu` |
| macOS Apple Silicon | `aarch64-apple-darwin` |

Download the archive for your platform along with `SHA256SUMS.txt`, verify the checksum, and extract the binary:

```bash
VERSION=v0.1.0
TARGET=x86_64-unknown-linux-gnu # or aarch64-unknown-linux-gnu / aarch64-apple-darwin
ARCHIVE="inference-manager-${VERSION}-${TARGET}.tar.gz"
BASE_URL="https://github.com/PerArneng/inference-manager/releases/download/${VERSION}"

curl -fsSLO "${BASE_URL}/${ARCHIVE}"
curl -fsSLO "${BASE_URL}/SHA256SUMS.txt"

# Verify checksum (Linux)
grep "${ARCHIVE}" SHA256SUMS.txt | sha256sum -c -
# Verify checksum (macOS)
# grep "${ARCHIVE}" SHA256SUMS.txt | shasum -a 256 -c -

tar -xzf "${ARCHIVE}"
install -m 755 "inference-manager-${VERSION}-${TARGET}/inference-manager" /usr/local/bin/inference-manager
```

Each archive includes `inference-manager`, `inference.schema.json`, `LICENSE`, and `README.md`.

## `inference.yaml` format

Each subdirectory under `~/inference/<entry>/` contains an `inference.yaml` validated against `inference.schema.json`:

```yaml
name: qwen-35b-a3b
description: Qwen MoE 35B-A3B running on llama.cpp
url: https://github.com/ggml-org/llama.cpp
huggingfaceUrl: https://huggingface.co/Qwen/Qwen3-30B-A3B
port: 7331
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: 4
start:
  command: ./run-server.sh
  args:
    - --port
    - "7331"
```

| Field | Required | Description |
|---|---|---|
| `name` | Yes | Human-readable model / inference engine name |
| `description` | Yes | Short description of the model and configuration |
| `url` | No | Link to documentation, engine repo, or notes |
| `huggingfaceUrl` | No | Link to the model repository on Hugging Face |
| `port` | Yes | Port the inference server listens on (standardized default: `7331`) |
| `apiType` | Yes | Free-text API protocol identifier (e.g. `OpenAI`, `Ollama`, `Anthropic`) |
| `contextLength` | Yes | Configured maximum context length in tokens (e.g. `32768`, `131072`) |
| `maxConcurrentRequests` | Yes | Maximum number of concurrent/parallel requests the engine is configured to serve (e.g. `1`, `4`, `8`) |
| `start` | Yes | `{ command, args?, env?, cwd? }` used to launch the engine |

## Ports

- **`1337`** — `inference-manager` Web UI (`/`), REST API (`/api/v1/*`), and Streamable HTTP MCP server (`/mcp`)
- **`7331`** — Standardized port for managed inference engines (configurable per `inference.yaml`)

## Configuration (`manager.yaml`, Environment Variables & CLI Flags)

`inference-manager` automatically loads `<inference_dir>/manager.yaml` if present, or you can point to an explicit file via `--config <path>` / `INFERENCE_MANAGER_CONFIG`. Environment variables and CLI flags override values from `manager.yaml`.

```yaml
name: gpu-host-a
icon: auto # apple | nvidia | amd | acer | intel | linux | server | auto
peers:
  - http://gpu-host-b.local:1337
  - http://gpu-host-c.local:1337
```

| Setting | YAML key | Environment variable | CLI flag | Default |
|---|---|---|---|---|
| Inference directory | `inferenceDir` | `INFERENCE_MANAGER_DIR` | `--inference-dir` | `~/inference` |
| Bind host | `host` | `INFERENCE_MANAGER_HOST` | `--host` | `0.0.0.0` |
| Bind port | `port` | `INFERENCE_MANAGER_PORT` | `--port` | `1337` |
| Stop timeout (s) | `stopTimeoutSecs` | `INFERENCE_MANAGER_STOP_TIMEOUT_SECS` | `--stop-timeout-secs` | `10` |
| Node display name | `name` | `INFERENCE_MANAGER_NAME` | `--name` | host hostname |
| Node icon | `icon` | `INFERENCE_MANAGER_ICON` | `--icon` | `auto` |
| Peer URLs | `peers` | `INFERENCE_MANAGER_PEERS` (comma-separated) | `--peer <URL>` (repeatable) | `[]` |

Supported built-in SVG icons (embedded locally for zero-CDN offline operation): `apple`, `nvidia`, `amd`, `acer`, `intel`, `linux`, `server`. When set to `auto`, the icon is inferred from keywords in the node name, then from detected GPU vendor, falling back to `server`.

## REST API Endpoints

| Endpoint | Description |
|---|---|
| `GET /api/v1/health` | Liveness check (`status`, `version`, and `node` identity) |
| `GET /api/v1/node` | This host's announced identity (`name`, `icon`, `iconUrl`) |
| `GET /api/v1/icon` | Embedded `image/svg+xml` icon for this host |
| `GET /api/v1/icons/{name}` | Embedded `image/svg+xml` icon by name (`apple`, `nvidia`, `amd`, `acer`, `intel`, `linux`, `server`) |
| `GET /api/v1/peers` | Reachability, announced name, and icon URL for every configured peer |
| `GET /api/v1/status` | Combined snapshot (`node`, model counts, loaded models, GPU/RAM/storage telemetry) |
| `GET /api/v1/models` | Discovered models with metadata, `sizeBytes`, validation issues, and running state |
| `GET /api/v1/telemetry` | Live GPU, host memory (buffers & cache), and model storage breakdown |
| `GET /api/v1/validate` | Schema validation report for all discovered `inference.yaml` files |
| `GET /api/v1/schema` | Embedded Draft 2020-12 `inference.schema.json` |
| `POST /api/v1/models/{id}/start` | Start a model by directory id |
| `POST /api/v1/models/{id}/stop` | Stop a running model by directory id |
| `POST /api/v1/models/{id}/chat` | Non-streaming smoke-test chat against a running OpenAI-compatible model |
| `GET /api/v1/ws` | Adaptive live WebSocket status stream |

## MCP Server Configuration

`inference-manager serve` automatically mounts a Streamable HTTP MCP server at `/mcp` on port `1337`. Connect any Streamable HTTP MCP client (Claude Code, Codex, Cursor, etc.) with:

```json
{
  "mcpServers": {
    "inference-manager": {
      "type": "http",
      "url": "http://localhost:1337/mcp"
    }
  }
}
```

Exposed MCP tools:

| Tool | Parameters | Description |
|---|---|---|
| `list_models` | — | List discovered models with `inference.yaml` metadata, `sizeBytes`, validation issues, and running state |
| `get_status` | — | Combined snapshot of `node` identity, running models, model counts, and live GPU/RAM/storage telemetry |
| `get_telemetry` | — | Detailed GPU(s) VRAM/utilization/temperature, host memory (including buffers & cache), and model storage breakdown |
| `get_node` | — | Get this node's announced name, resolved icon, and icon URL |
| `list_peers` | — | List configured peer `inference-manager` hosts with their announced identity and online status |
| `validate_configs` | — | Validate all `inference.yaml` manifests against `inference.schema.json` |
| `start_model` | `{ "id": "<model-dir>" }` | Start a model by directory id (enforces schema validity and port uniqueness) |
| `stop_model` | `{ "id": "<model-dir>" }` | Stop a running model cleanly by directory id |

## Development

Built as a trait-fronted, IO-isolated Rust Cargo workspace (see `AGENTS.md` and `.agents/skills/rust-architecture/SKILL.md`):

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## License

MIT — see [LICENSE](LICENSE).
