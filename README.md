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

## `inference.yaml` format

Each subdirectory under `~/inference/<entry>/` contains an `inference.yaml` validated against `inference.schema.json`:

```yaml
name: qwen-35b-a3b
description: Qwen MoE 35B-A3B running on llama.cpp
url: https://github.com/ggml-org/llama.cpp
huggingfaceUrl: https://huggingface.co/Qwen/Qwen3-30B-A3B
port: 7331
apiType: OpenAI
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
| `start` | Yes | `{ command, args?, env?, cwd? }` used to launch the engine |

## Ports

- **`1337`** — `inference-manager` Web UI (`/`), REST API (`/api/v1/*`), and Streamable HTTP MCP server (`/mcp`)
- **`7331`** — Standardized port for managed inference engines (configurable per `inference.yaml`)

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
| `list_models` | — | List discovered models with `inference.yaml` metadata, validation issues, and running state |
| `get_status` | — | Combined snapshot of running models, model counts, and live GPU/RAM telemetry |
| `get_telemetry` | — | Detailed GPU(s) VRAM/utilization/temperature and host memory (including buffers & cache) |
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
