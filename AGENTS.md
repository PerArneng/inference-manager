# inference-manager

A Rust service and CLI for discovering, validating, starting, stopping, and monitoring local AI inference engines and models. It scans a configured inference directory (default `~/inference`), validates every `<dir>/inference.yaml` against `inference.schema.json`, exposes a REST API and dark-mode Web UI on port `1337`, provides GPU and system memory (including buffers & cache) telemetry, and embeds a Streamable HTTP MCP server built with the official Rust MCP SDK (`rmcp`).

## Start here

Specs are GitHub issues on `PerArneng/inference-manager`, and their content lives in `specs/NNN-name/spec.md`.

```bash
uv run .agents/skills/gh-spec-driven/scripts/wave-manager.py next
uv run .agents/skills/gh-spec-driven/scripts/gh-spec-manager.py list
```

If a spec is in `working`, check that no other session owns it before resuming it.

## Architecture (Rust)

Follow `.agents/skills/rust-architecture/SKILL.md` strictly:

- **Workspace layout:**
  - `crates/inference_types` — pure Rust DTOs, enums, config/schema models, and shared error types.
  - `crates/inference_core` — pure Rust trait interfaces (`Clock`, `ModelCatalog`, `ProcessRunner`, `SystemMonitor`), schema validation & parsers, and the single `Engine` facade. Enforced IO-free via `clippy.toml` and `tests/architecture_test.rs`.
  - `crates/inference_edges` — thin OS/IO adapters: filesystem discovery, process lifecycle management, Linux/macOS memory telemetry, and NVIDIA / AMD ROCm / Apple Silicon GPU telemetry.
  - `crates/inference_web` — Axum HTTP server on port `1337` (REST API, embedded Web UI, and Streamable HTTP MCP endpoint at `/mcp` via `rmcp`).
  - `crates/inference_cli` — thin binary with the single composition root, CLI parsing, and logging setup.
- **Dependency direction:** composition root (`inference_cli`) → frontends (`inference_web`) & edges (`inference_edges`) → pure core (`inference_core`) → types (`inference_types`).
- **Verification commands (must pass on every change):**
  ```bash
  cargo fmt --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  ```

## Spec-driven development

All non-trivial changes are made from a spec. See `.agents/skills/gh-spec-driven/SKILL.md`. The bundled scripts are the only way to create specs and change their status.

**Needs a spec:**
- New crates, traits, endpoints, MCP tools, schema fields, telemetry backends, or UI features
- Process lifecycle, validation, or configuration behavior changes
- CI/CD, release packaging, and cross-compilation workflows
- Architecture decisions and substantial documentation additions

**Doesn't need a spec:** typo fixes, one-line fixes, and read-only status checks.

**Rules:**
- Fill in Goal, Background, Approach, Verification, and Out of scope before starting.
- Name the spec in commit messages (`spec #N: ...`) and run `uv run .agents/skills/gh-spec-driven/scripts/gh-spec-manager.py check` before committing spec changes.
- `done` is refused until the spec's `Result` is on `origin/main`. Merging/pushing to `main` needs the user's OK.
- **Public repository hygiene:** Never include private hostnames, local IPs, usernames, credentials, or environment-specific paths in specs, issues, tests, or code.

## Conventions

- **Manager HTTP port:** `1337` (REST API under `/api/v1/*`, Web UI at `/`, Streamable HTTP MCP at `/mcp`).
- **Standardized inference port:** `7331` (configurable per `inference.yaml` via `port`).
- **Schema:** `inference.schema.json` (Draft 2020-12) is the single source of truth for `inference.yaml` files and is embedded in the binary for runtime validation.
- **Hardware targets:** Linux `x86_64`, Linux `aarch64` (including NVIDIA Grace Blackwell / DGX Spark), and macOS `aarch64` (Apple Silicon); GPUs include NVIDIA (Blackwell RTX PRO series, GeForce/Datacenter, DGX Spark unified memory), AMD ROCm, and Apple Silicon.
