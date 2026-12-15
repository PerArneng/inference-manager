---
id: 017
name: macos-gpu-compute-temp
description: Add rootless Apple Silicon GPU compute utilization and temperature telemetry
---

# 017 macos-gpu-compute-temp

**Depends on:** 003, 014.

## Goal
Populate live GPU compute utilization (`gpuUtilizationPercent`), GPU temperature (`temperatureCelsius`), and GPU in-use memory on Apple Silicon Macs without requiring `sudo` or external third-party tools, so the Web UI GPU dials, REST API, and MCP telemetry report real-time Apple Silicon metrics.

## Background
- Currently on macOS, `OsSystemMonitor` only queries `system_profiler SPDisplaysDataType -json`, which returns static hardware metadata (chip name, cores) and leaves `gpu_utilization_percent` and `temperature_celsius` as `None`.
- macOS exposes both metrics without root privileges on Apple Silicon (M1–M5):
  - `ioreg -r -d 1 -w 0 -c IOAccelerator` exposes `PerformanceStatistics` containing `"Device Utilization %"` (and `"In use system memory"`).
  - macOS `IOKit` (`IOHIDEventSystemClient`, `PrimaryUsagePage = 0xFF00`, `PrimaryUsage = 5`) exposes live thermal sensor readings (`GPU MTR Temp Sensor*`, `PMGR SOC Die Temp Sensor*`, `PMU tdie*`).

## Approach
1. **Pure parsers & aggregation in `crates/inference_core/src/telemetry_parsers.rs`:**
   - `MacosIoAcceleratorStats { device_utilization_percent: Option<f32>, in_use_memory_bytes: Option<u64> }` and `parse_macos_ioreg_gpu(&str) -> MacosIoAcceleratorStats`: extracts `"Device Utilization %"` (clamped to `0.0..=100.0`) and `"In use system memory"` from `ioreg -r -d 1 -w 0 -c IOAccelerator` output.
   - `select_macos_gpu_temperature(&[(String, f64)]) -> Option<f32>`: filters plausible readings (`0.0..=130.0` °C), prefers dedicated GPU thermal sensors (name containing `"GPU"`, case-insensitive), falls back to SoC/die sensors (`"TDIE"` or `"SOC"`), and returns the mean temperature rounded cleanly.
   - Unit tests in `crates/inference_core/src/telemetry_parsers.rs` with realistic Apple Silicon `ioreg` fixtures and thermal sensor reading tables (preferring GPU sensors, falling back to `PMU tdie*`, ignoring out-of-range/NaN values, empty input).
2. **macOS edge adapter in `crates/inference_edges`:**
   - Add `crates/inference_edges/src/macos_sensors.rs` (`#[cfg(target_os = "macos")]` with tightly scoped `#[allow(unsafe_code)]`, linking `CoreFoundation` and `IOKit` frameworks via `#[link(name = "CoreFoundation", kind = "framework")]` and `#[link(name = "IOKit", kind = "framework")]`):
     - Queries `IOHIDEventSystemClientCreate` -> `IOHIDEventSystemClientSetMatching` (`PrimaryUsagePage = 0xFF00`, `PrimaryUsage = 5`) -> `IOHIDEventSystemClientCopyServices` -> reads `"Product"` string and temperature event (`type = 15`, field `15 << 16`), properly `CFRelease`-ing every owned CoreFoundation object.
     - Returns `Vec<(String, f64)>` fed into `select_macos_gpu_temperature`.
   - Update `crates/inference_edges/src/telemetry.rs` on macOS:
     - After discovering Apple Silicon GPU(s) via `system_profiler`, enrich with `ioreg -r -d 1 -w 0 -c IOAccelerator` (`gpu_utilization_percent`, and `memory_used_bytes` if present — while keeping `unified_memory: true` and `memory_total_bytes` linked to unified RAM!) and `macos_sensors::read_thermal_sensors()` (`temperature_celsius`).
     - Never fail the snapshot if either probe returns empty.
3. **Cross-platform safety:**
   - All `IOKit` / `CoreFoundation` code is strictly gated with `#[cfg(target_os = "macos")]` so Linux `x86_64` and `aarch64` builds remain 100% unaffected.

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- `uv run .agents/skills/gh-spec-driven/scripts/gh-spec-manager.py check --offline`.
- Unit tests in `inference_core` for `parse_macos_ioreg_gpu` and `select_macos_gpu_temperature`.
- Live macOS smoke test in `crates/inference_edges/tests/telemetry_test.rs` verifying `OsSystemMonitor::snapshot()` succeeds and logs/populates Apple Silicon GPU metrics cleanly.

## Out of scope
- Root-only `powermetrics` wattage/power-draw telemetry (requires `sudo`).

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
