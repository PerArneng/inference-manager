use std::process::Command;

use inference_core::{
    link_unified_gpu_memory, parse_amd_smi_json, parse_nvidia_smi_csv, parse_rocm_smi_json,
    SystemMonitor,
};
use inference_types::{DomainError, GpuInfo, MemoryInfo, SystemTelemetry};
use tracing::debug;

#[cfg(target_os = "macos")]
use crate::macos_sensors;
#[cfg(target_os = "macos")]
use inference_core::{
    parse_macos_gpu_json, parse_macos_ioreg_gpu, parse_macos_swapusage, parse_macos_vm_stat,
    select_macos_gpu_temperature,
};
#[cfg(target_os = "linux")]
use inference_core::{parse_proc_meminfo, parse_sysfs_gpu, SysfsGpuInput};
#[cfg(target_os = "linux")]
use inference_types::GpuVendor;

/// OS/hardware adapter implementing [`SystemMonitor`] across Linux and macOS.
///
/// Collects host memory (including Linux buffers and cache) and probes available
/// GPU telemetry backends (`nvidia-smi`, `amd-smi`, `rocm-smi`, Linux DRM sysfs,
/// and macOS `system_profiler`) without failing a snapshot if any probe tool is absent.
#[derive(Debug, Default, Clone)]
pub struct OsSystemMonitor;

impl OsSystemMonitor {
    pub fn new() -> Self {
        Self
    }
}

impl SystemMonitor for OsSystemMonitor {
    fn snapshot(&self, now_unix_secs: u64) -> Result<SystemTelemetry, DomainError> {
        let memory = collect_memory();
        let mut gpus = collect_gpus(memory.total_bytes);
        link_unified_gpu_memory(&mut gpus, &memory);

        Ok(SystemTelemetry {
            collected_at_unix_secs: now_unix_secs,
            gpus,
            memory,
            storage: None,
        })
    }
}

fn run_probe(program: &str, args: &[&str]) -> Option<String> {
    let output = match Command::new(program).args(args).output() {
        Ok(out) => out,
        Err(err) => {
            debug!(program, error = %err, "telemetry probe unavailable");
            return None;
        }
    };

    if !output.status.success() {
        debug!(program, status = %output.status, "telemetry probe exited non-zero");
        return None;
    }

    String::from_utf8(output.stdout).ok()
}

#[cfg(target_os = "linux")]
fn collect_memory() -> MemoryInfo {
    match std::fs::read_to_string("/proc/meminfo") {
        Ok(raw) => match parse_proc_meminfo(&raw) {
            Ok(mem) => mem,
            Err(err) => {
                tracing::warn!(error = %err, "failed to parse /proc/meminfo");
                MemoryInfo::default()
            }
        },
        Err(err) => {
            tracing::warn!(error = %err, "failed to read /proc/meminfo");
            MemoryInfo::default()
        }
    }
}

#[cfg(target_os = "macos")]
fn collect_memory() -> MemoryInfo {
    let total_bytes = run_probe("sysctl", &["-n", "hw.memsize"])
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);

    let mut mem = match run_probe("vm_stat", &[]) {
        Some(raw) => parse_macos_vm_stat(&raw, total_bytes),
        None => MemoryInfo {
            total_bytes,
            available_bytes: total_bytes,
            ..MemoryInfo::default()
        },
    };

    if let Some(swap_raw) = run_probe("sysctl", &["-n", "vm.swapusage"]) {
        let (swap_total, swap_used) = parse_macos_swapusage(&swap_raw);
        mem.swap_total_bytes = swap_total;
        mem.swap_used_bytes = swap_used;
    }

    mem
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn collect_memory() -> MemoryInfo {
    MemoryInfo::default()
}

fn collect_gpus(unified_total_bytes: u64) -> Vec<GpuInfo> {
    let mut gpus = Vec::new();

    // 1. NVIDIA (discrete Blackwell/Ampere/etc. and unified-memory DGX Spark)
    if let Some(out) = run_probe(
        "nvidia-smi",
        &[
            "--query-gpu=index,name,memory.used,memory.total,utilization.gpu,temperature.gpu",
            "--format=csv,noheader,nounits",
        ],
    ) {
        gpus.extend(parse_nvidia_smi_csv(&out));
    }

    // 2. AMD ROCm via amd-smi, falling back to rocm-smi
    let mut amd_gpus = run_probe("amd-smi", &["metric", "--json"])
        .map(|out| parse_amd_smi_json(&out))
        .unwrap_or_default();

    if amd_gpus.is_empty() {
        if let Some(out) = run_probe(
            "rocm-smi",
            &[
                "--showproductname",
                "--showmeminfo",
                "vram",
                "--showuse",
                "--showtemp",
                "--json",
            ],
        ) {
            amd_gpus = parse_rocm_smi_json(&out);
        }
    }
    gpus.extend(amd_gpus);

    // 3. Linux DRM sysfs fallback (primarily for AMD cards without ROCm CLI tools)
    #[cfg(target_os = "linux")]
    {
        let has_nvidia = gpus.iter().any(|g| g.vendor == GpuVendor::Nvidia);
        let has_amd = gpus.iter().any(|g| g.vendor == GpuVendor::Amd);
        if !has_amd {
            for gpu in collect_linux_drm_sysfs_gpus() {
                if gpu.vendor == GpuVendor::Nvidia && has_nvidia {
                    continue;
                }
                gpus.push(gpu);
            }
        }
    }

    // 4. macOS system_profiler + IOAccelerator / IOKit thermal telemetry
    #[cfg(target_os = "macos")]
    {
        if gpus.is_empty() {
            if let Some(out) = run_probe("system_profiler", &["SPDisplaysDataType", "-json"]) {
                gpus.extend(parse_macos_gpu_json(&out, unified_total_bytes));
            }
        }
        enrich_macos_gpus(&mut gpus);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = unified_total_bytes;

    // Normalize GPU indices sequentially when multiple backends contribute devices.
    for (idx, gpu) in gpus.iter_mut().enumerate() {
        gpu.index = idx as u32;
    }

    gpus
}

#[cfg(target_os = "macos")]
fn enrich_macos_gpus(gpus: &mut [GpuInfo]) {
    if gpus.is_empty() {
        return;
    }

    let ioreg_stats = run_probe(
        "ioreg",
        &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"],
    )
    .map(|out| parse_macos_ioreg_gpu(&out));

    let thermal_readings = macos_sensors::read_thermal_sensors();
    let gpu_temp = select_macos_gpu_temperature(&thermal_readings);

    for gpu in gpus {
        if let Some(stats) = ioreg_stats {
            if gpu.gpu_utilization_percent.is_none() {
                gpu.gpu_utilization_percent = stats.device_utilization_percent;
            }
            if gpu.memory_used_bytes.is_none() {
                gpu.memory_used_bytes = stats.in_use_memory_bytes;
            }
        }
        if gpu.temperature_celsius.is_none() {
            gpu.temperature_celsius = gpu_temp;
        }
    }
}

#[cfg(target_os = "linux")]
fn collect_linux_drm_sysfs_gpus() -> Vec<GpuInfo> {
    use std::path::Path;

    let drm_dir = Path::new("/sys/class/drm");
    let Ok(entries) = std::fs::read_dir(drm_dir) else {
        return Vec::new();
    };

    let mut cards: Vec<(u32, std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(suffix) = name.strip_prefix("card") else {
            continue;
        };
        let Ok(index) = suffix.parse::<u32>() else {
            continue;
        };
        cards.push((index, entry.path().join("device")));
    }
    cards.sort_by_key(|(idx, _)| *idx);

    let mut gpus = Vec::new();
    for (index, device_dir) in cards {
        let vendor_hex = std::fs::read_to_string(device_dir.join("vendor")).ok();
        let product_name = std::fs::read_to_string(device_dir.join("product_name")).ok();
        let vram_used = std::fs::read_to_string(device_dir.join("mem_info_vram_used")).ok();
        let vram_total = std::fs::read_to_string(device_dir.join("mem_info_vram_total")).ok();
        let gpu_busy = std::fs::read_to_string(device_dir.join("gpu_busy_percent")).ok();
        let temp = read_first_hwmon_temp(&device_dir.join("hwmon"));

        let input = SysfsGpuInput {
            index,
            vendor_hex: vendor_hex.as_deref(),
            product_name: product_name.as_deref(),
            vram_used_bytes: vram_used.as_deref(),
            vram_total_bytes: vram_total.as_deref(),
            gpu_busy_percent: gpu_busy.as_deref(),
            temp_millidegrees: temp.as_deref(),
        };

        if let Some(gpu) = parse_sysfs_gpu(&input) {
            gpus.push(gpu);
        }
    }

    gpus
}

#[cfg(target_os = "linux")]
fn read_first_hwmon_temp(hwmon_dir: &std::path::Path) -> Option<String> {
    let entries = std::fs::read_dir(hwmon_dir).ok()?;
    for entry in entries.flatten() {
        let temp_path = entry.path().join("temp1_input");
        if let Ok(raw) = std::fs::read_to_string(temp_path) {
            return Some(raw);
        }
    }
    None
}
