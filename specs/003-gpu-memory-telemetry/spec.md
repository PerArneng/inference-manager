---
id: 003
name: gpu-memory-telemetry
description: Implement NVIDIA (Blackwell/DGX Spark), AMD ROCm, Apple Silicon GPU and system RAM telemetry
---

# 003 gpu-memory-telemetry

**Depends on:** 001.

## Goal
Implement cross-platform GPU and system memory telemetry (including Linux buffers and cache) behind the `SystemMonitor` trait, supporting NVIDIA GPUs (including Blackwell RTX PRO 4500, RTX PRO 2000, and NVIDIA DGX Spark unified memory), AMD ROCm GPUs, and Apple Silicon.

## Background
- Operators running local LLMs (especially MoE models with memory-mapped n-gram tables) need visibility into both **GPU VRAM load** and **host RAM breakdown (used, buffers, cache, available)** in the API, Web UI, and MCP server.
- Different GPU platforms expose memory differently:
  - Discrete NVIDIA GPUs (RTX PRO 4500, RTX PRO 2000, etc.) report dedicated VRAM via `nvidia-smi`.
  - **NVIDIA DGX Spark** (Grace Blackwell GB10) uses unified LPDDR5X memory where `nvidia-smi` may report `[N/A]` for dedicated framebuffer memory; telemetry must detect unified memory and report shared/unified pool metrics cleanly rather than failing to parse.
  - AMD ROCm GPUs report VRAM via `amd-smi`, `rocm-smi`, or Linux `/sys/class/drm/card*/device/mem_info_vram_{used,total}`.
  - Apple Silicon Macs report unified GPU/system memory via `sysctl` / `vm_stat` / `system_profiler`.

## Approach
1. **Pure parsers in `crates/inference_core/src/telemetry_parsers.rs`:**
   - `parse_proc_meminfo(&str) -> Result<MemoryInfo, ...>`: parses `MemTotal`, `MemFree`, `MemAvailable`, `Buffers`, `Cached`, `SReclaimable`, `SwapTotal`, `SwapFree` into structured byte counts (`total_bytes`, `used_bytes`, `available_bytes`, `buffers_bytes`, `cached_bytes`, `swap_total_bytes`, `swap_used_bytes`).
   - `parse_macos_vm_stat(&str, total_bytes: u64) -> MemoryInfo`.
   - `parse_nvidia_smi_csv(&str) -> Vec<GpuInfo>`: handles standard discrete GPUs (`name, memory.used, memory.total, utilization.gpu, temperature.gpu`) AND unified-memory `[N/A]` fields (e.g. DGX Spark), setting `unified_memory: true` and populating available fields gracefully.
   - `parse_amd_smi_json(&str) -> Vec<GpuInfo>` and `parse_rocm_smi_json(&str) -> Vec<GpuInfo>` plus sysfs VRAM parser.
   - `parse_macos_gpu_json(&str, unified_total_bytes: u64) -> Vec<GpuInfo>`.
2. **Edge adapter `OsSystemMonitor` in `crates/inference_edges/src/telemetry.rs`:**
   - Reads system memory (`/proc/meminfo` on Linux; `sysctl`/`vm_stat` on macOS).
   - Probes GPU backends in order (`nvidia-smi`, `amd-smi`, `rocm-smi`, Linux DRM sysfs, macOS `system_profiler`) and merges any detected GPUs (never failing the whole snapshot if one tool is absent).
   - When a GPU reports `unified_memory: true` with no discrete VRAM figure (such as DGX Spark), links the system unified memory pool totals so UI/API/MCP always show meaningful memory utilization.

## Verification
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Unit tests in `inference_core` with realistic fixture outputs for:
  - Linux `/proc/meminfo` (verifying `buffers_bytes` and `cached_bytes` accuracy).
  - NVIDIA discrete Blackwell (`RTX PRO 4500`, `RTX PRO 2000`) `nvidia-smi` CSV.
  - NVIDIA DGX Spark (`[N/A]` VRAM unified memory) `nvidia-smi` CSV.
  - AMD ROCm `amd-smi` JSON + sysfs fallback.
  - Apple Silicon `system_profiler` + `vm_stat`.
- Live smoke check running `OsSystemMonitor::snapshot()` on the local machine.

## Out of scope
- Continuous historical time-series storage (Prometheus/SQLite).

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
