---
id: 016
name: macos-sleep-prevention
description: Prevent host sleep via caffeinate while inference-manager serve is running
---

# 016 macos-sleep-prevention

**Depends on:** 004.

## Goal
Keep always-on macOS (Apple Silicon) inference hosts awake and reachable on the LAN for as long as `inference-manager serve` is running, by holding an OS power assertion via `/usr/bin/caffeinate` tied directly to the server process lifetime (with zero risk of orphaned assertions on crash or shutdown).

## Background
- Headless or always-on Apple Silicon Macs used as local inference servers can enter idle or disk sleep between requests, dropping SSH, REST API (`:1337`), MCP (`/mcp`), and loaded inference engines (`:7331`).
- macOS ships `/usr/bin/caffeinate`, which natively creates IOKit power assertions:
  - `-i`: prevent system idle sleep
  - `-m`: prevent disk idle sleep
  - `-s`: prevent system sleep while on AC power
  - `-w <pid>`: automatically exit `caffeinate` if the watched `inference-manager` PID exits or is killed (`SIGKILL`), guaranteeing no leaked sleep assertions.
- Keeping sleep prevention built into `inference-manager serve` (enabled by default on macOS, configurable via CLI flag / env var) removes the need for separate wrapper scripts while staying strictly IO-isolated behind a trait in `inference_edges`.

## Approach
1. **Settings (`crates/inference_types/src/settings.rs`):**
   - Add `pub prevent_sleep: bool` to `Settings`, configurable via `INFERENCE_MANAGER_PREVENT_SLEEP` (`true`/`false`/`1`/`0`) and CLI flags `--prevent-sleep` / `--no-prevent-sleep` on `serve`.
   - Default to `true` on macOS (`cfg!(target_os = "macos")`) and `false` (or no-op) on other platforms.
   - Add unit tests in `Settings::from_vars` covering default, `true`, `false`, and invalid boolean values.
2. **Core trait (`crates/inference_core`):**
   - Add `pub trait SleepInhibitor: Send + Sync` with `fn acquire(&self) -> Result<Box<dyn SleepGuard>, DomainError>` (where `SleepGuard: Send + Sync + Drop`), plus `NoopSleepInhibitor` in `inference_core::testing`.
   - Keep `inference_core` strictly IO-free (`architecture_test.rs` and `clippy.toml` must pass).
3. **Edge adapter (`crates/inference_edges/src/sleep.rs`):**
   - Implement `OsSleepInhibitor` implementing `SleepInhibitor`:
     - On **macOS (`#[cfg(target_os = "macos")]`)**: spawns `/usr/bin/caffeinate -ims -w <current_pid>` with null stdio; the returned `SleepGuard` terminates and reaps the `caffeinate` child on `Drop` (and `-w <pid>` provides a kernel-level fallback if the process crashes).
     - On **non-macOS**: returns a no-op guard (with a debug log if `prevent_sleep` was explicitly requested).
     - Graceful degradation: if `/usr/bin/caffeinate` cannot be spawned, log a warning rather than crashing `serve` (or surface a clean error depending on policy — log a clear warning and report `sleepPreventionActive: false`).
4. **CLI & Observability (`crates/inference_cli`, `crates/inference_web`):**
   - In `crates/inference_cli/src/main.rs` (`serve` command), acquire the `SleepGuard` when `settings.prevent_sleep` is enabled and hold it for the lifetime of the server until graceful shutdown completes.
   - Optionally expose `sleepPreventionActive: bool` on `/api/v1/health` (or `/api/v1/status`) so operators can verify sleep prevention is active remotely.
5. **Documentation (`README.md`):**
   - Document `--prevent-sleep` / `--no-prevent-sleep` and `INFERENCE_MANAGER_PREVENT_SLEEP`.
   - Add a brief "Always-On macOS Hosts" note with recommended complementary `pmset` settings (e.g. `sudo pmset -a sleep 0 disksleep 0 womp 1 autorestart 1`) for unattended servers (covering power-loss auto-restart and Wake-on-LAN, which `caffeinate` alone does not configure).

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- `uv run .agents/skills/gh-spec-driven/scripts/gh-spec-manager.py check --offline`.
- Unit tests in `inference_types` for `INFERENCE_MANAGER_PREVENT_SLEEP` parsing.
- Edge test in `crates/inference_edges/tests/sleep_test.rs` (on macOS): acquire `OsSleepInhibitor`, verify the `caffeinate` child process is alive, drop the guard, and verify the child exits cleanly.

## Out of scope
- Automatically running `sudo pmset` or installing a macOS `launchd` plist (handled by host provisioning / Ansible).
- Preventing display sleep (`-d`) by default (headless servers do not need displays kept lit; can be added later if needed).

## Result
Dropped: created in this repository by mistake; host-level macOS sleep prevention is handled outside `inference-manager` by host provisioning.
