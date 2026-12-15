use std::collections::BTreeMap;

use inference_types::{DomainError, GpuInfo, GpuVendor, MemoryInfo};
use serde_json::Value;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * 1024 * 1024;
const TIB: u64 = 1024 * 1024 * 1024 * 1024;

/// Raw values read from Linux `/sys/class/drm/card*/device/` files for a single GPU.
#[derive(Debug, Clone, Default)]
pub struct SysfsGpuInput<'a> {
    pub index: u32,
    pub vendor_hex: Option<&'a str>,
    pub product_name: Option<&'a str>,
    pub vram_used_bytes: Option<&'a str>,
    pub vram_total_bytes: Option<&'a str>,
    pub gpu_busy_percent: Option<&'a str>,
    pub temp_millidegrees: Option<&'a str>,
}

/// Parsed GPU utilization and in-use memory metrics from macOS
/// `ioreg -r -d 1 -w 0 -c IOAccelerator` output.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MacosIoAcceleratorStats {
    pub device_utilization_percent: Option<f32>,
    pub in_use_memory_bytes: Option<u64>,
}

/// Parse Linux `/proc/meminfo` text into structured [`MemoryInfo`] byte counts.
///
/// Includes `Buffers` (`buffers_bytes`) and `Cached + SReclaimable` (`cached_bytes`),
/// following standard Linux `free` accounting (`used = total - free - buffers - cached`).
pub fn parse_proc_meminfo(raw: &str) -> Result<MemoryInfo, DomainError> {
    let mut fields: BTreeMap<&str, u64> = BTreeMap::new();

    for line in raw.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let mut parts = rest.split_whitespace();
        let Some(num_str) = parts.next() else {
            continue;
        };
        let Ok(value) = num_str.parse::<u64>() else {
            continue;
        };
        let unit = parts.next();
        let bytes = match unit {
            Some("kB") | Some("KB") | Some("KiB") => value.saturating_mul(KIB),
            Some("mB") | Some("MB") | Some("MiB") => value.saturating_mul(MIB),
            Some("gB") | Some("GB") | Some("GiB") => value.saturating_mul(GIB),
            _ => value,
        };
        fields.insert(key, bytes);
    }

    let Some(&total_bytes) = fields.get("MemTotal") else {
        return Err(DomainError::Telemetry(
            "missing MemTotal in /proc/meminfo".to_string(),
        ));
    };

    let mem_free = fields.get("MemFree").copied();
    let buffers_bytes = fields.get("Buffers").copied().unwrap_or(0);
    let cached_only = fields.get("Cached").copied().unwrap_or(0);
    let sreclaimable = fields.get("SReclaimable").copied().unwrap_or(0);
    let cached_bytes = cached_only.saturating_add(sreclaimable);

    let available_bytes = match fields.get("MemAvailable").copied() {
        Some(avail) => avail.min(total_bytes),
        None => mem_free
            .unwrap_or(0)
            .saturating_add(buffers_bytes)
            .saturating_add(cached_bytes)
            .min(total_bytes),
    };

    let used_bytes = match mem_free {
        Some(free) => total_bytes
            .saturating_sub(free)
            .saturating_sub(buffers_bytes)
            .saturating_sub(cached_bytes),
        None => total_bytes.saturating_sub(available_bytes),
    };

    let swap_total_bytes = fields.get("SwapTotal").copied().unwrap_or(0);
    let swap_free_bytes = fields.get("SwapFree").copied().unwrap_or(0);
    let swap_used_bytes = swap_total_bytes.saturating_sub(swap_free_bytes);

    Ok(MemoryInfo {
        total_bytes,
        used_bytes,
        available_bytes,
        buffers_bytes,
        cached_bytes,
        swap_total_bytes,
        swap_used_bytes,
    })
}

/// Parse macOS `vm_stat` output together with `hw.memsize` (`total_bytes`) into [`MemoryInfo`].
pub fn parse_macos_vm_stat(raw: &str, total_bytes: u64) -> MemoryInfo {
    let mut page_size: u64 = 4096;
    let mut pages: BTreeMap<&str, u64> = BTreeMap::new();

    for line in raw.lines() {
        if let Some(size) = parse_vm_stat_page_size(line) {
            page_size = size;
            continue;
        }
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let cleaned = val.trim().trim_end_matches('.');
        if let Ok(count) = cleaned.parse::<u64>() {
            pages.insert(key.trim(), count);
        }
    }

    let active = pages.get("Pages active").copied().unwrap_or(0);
    let inactive = pages.get("Pages inactive").copied().unwrap_or(0);
    let wired = pages.get("Pages wired down").copied().unwrap_or(0);
    let purgeable = pages.get("Pages purgeable").copied().unwrap_or(0);
    let file_backed = pages.get("File-backed pages").copied().unwrap_or(0);
    let anonymous = pages.get("Anonymous pages").copied().unwrap_or(0);
    let compressor = pages
        .get("Pages occupied by compressor")
        .copied()
        .unwrap_or(0);

    let cached_pages = if file_backed > 0 {
        file_backed
    } else {
        inactive
    };
    let cached_bytes = cached_pages.saturating_mul(page_size);

    let used_pages = if anonymous > 0 {
        anonymous
            .saturating_sub(purgeable)
            .saturating_add(wired)
            .saturating_add(compressor)
    } else {
        active.saturating_add(wired).saturating_add(compressor)
    };

    let raw_used_bytes = used_pages.saturating_mul(page_size);
    let used_bytes = if total_bytes > 0 {
        raw_used_bytes.min(total_bytes)
    } else {
        raw_used_bytes
    };
    let available_bytes = total_bytes.saturating_sub(used_bytes);

    MemoryInfo {
        total_bytes,
        used_bytes,
        available_bytes,
        buffers_bytes: 0,
        cached_bytes,
        swap_total_bytes: 0,
        swap_used_bytes: 0,
    }
}

/// Parse macOS `sysctl -n vm.swapusage` output into `(swap_total_bytes, swap_used_bytes)`.
///
/// Example input: `total = 18432.00M  used = 16831.75M  free = 1600.25M  (encrypted)`
pub fn parse_macos_swapusage(raw: &str) -> (u64, u64) {
    let total = extract_swapusage_field(raw, "total").unwrap_or(0);
    let used = extract_swapusage_field(raw, "used").unwrap_or(0);
    (total, used.min(total))
}

/// Parse `nvidia-smi --query-gpu=... --format=csv,noheader,nounits` output.
///
/// Supports both 6-column (`index, name, memory.used, memory.total, utilization.gpu, temperature.gpu`)
/// and 5-column (`name, memory.used, memory.total, utilization.gpu, temperature.gpu`) CSV rows.
/// Handles unified-memory GPUs such as NVIDIA DGX Spark (GB10) where `memory.used` and
/// `memory.total` report `[N/A]` or `[Not Supported]`, setting `unified_memory: true`.
pub fn parse_nvidia_smi_csv(raw: &str) -> Vec<GpuInfo> {
    let mut gpus = Vec::new();

    for (row_idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let cols: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        let (index, name, mem_used_str, mem_total_str, util_str, temp_str) =
            if cols.len() >= 6 && cols[0].parse::<u32>().is_ok() {
                let Ok(idx) = cols[0].parse::<u32>() else {
                    continue;
                };
                (idx, cols[1], cols[2], cols[3], cols[4], cols[5])
            } else if cols.len() >= 5 {
                (row_idx as u32, cols[0], cols[1], cols[2], cols[3], cols[4])
            } else {
                continue;
            };

        if name.is_empty() {
            continue;
        }

        let memory_used_bytes = parse_nvidia_memory_bytes(mem_used_str);
        let memory_total_bytes = parse_nvidia_memory_bytes(mem_total_str);
        let gpu_utilization_percent = parse_nvidia_optional_f32(util_str);
        let temperature_celsius = parse_nvidia_optional_f32(temp_str);

        let unified_memory = memory_total_bytes.is_none() || is_known_nvidia_unified_name(name);
        let memory_utilization_percent =
            compute_utilization_percent(memory_used_bytes, memory_total_bytes);

        gpus.push(GpuInfo {
            index,
            vendor: GpuVendor::Nvidia,
            name: name.to_string(),
            memory_used_bytes,
            memory_total_bytes,
            memory_utilization_percent,
            gpu_utilization_percent,
            temperature_celsius,
            unified_memory,
        });
    }

    gpus
}

/// Parse AMD ROCm `amd-smi` JSON output (supports top-level arrays and `{"gpu_data": [...]}`).
pub fn parse_amd_smi_json(raw: &str) -> Vec<GpuInfo> {
    let Ok(root) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };

    let items: Option<&[Value]> = if let Some(arr) = root.as_array() {
        Some(arr.as_slice())
    } else if let Some(arr) = root.get("gpu_data").and_then(Value::as_array) {
        Some(arr.as_slice())
    } else {
        root.get("gpus")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
    };

    let Some(items) = items else {
        return Vec::new();
    };

    let mut gpus = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };

        let index = obj
            .get("gpu")
            .or_else(|| obj.get("index"))
            .and_then(Value::as_u64)
            .map(|n| n as u32)
            .unwrap_or(idx as u32);

        let name = extract_amd_smi_name(item).unwrap_or_else(|| "AMD GPU".to_string());

        let memory_total_bytes = item
            .pointer("/mem_usage/total_vram")
            .or_else(|| item.pointer("/vram/size"))
            .or_else(|| item.pointer("/memory_usage/vram_total"))
            .or_else(|| item.get("vram_total_bytes"))
            .and_then(|v| parse_json_memory_bytes(v, true));

        let memory_used_bytes = item
            .pointer("/mem_usage/used_vram")
            .or_else(|| item.pointer("/vram/used"))
            .or_else(|| item.pointer("/memory_usage/vram_used"))
            .or_else(|| item.get("vram_used_bytes"))
            .and_then(|v| parse_json_memory_bytes(v, true));

        let gpu_utilization_percent = item
            .pointer("/usage/gfx_activity")
            .or_else(|| item.pointer("/utilization/gfx_activity"))
            .or_else(|| item.get("gfx_activity"))
            .or_else(|| item.get("gpu_activity"))
            .and_then(parse_json_metric_f32);

        let temperature_celsius = item
            .pointer("/temperature/edge")
            .or_else(|| item.pointer("/temperature/hotspot"))
            .or_else(|| item.pointer("/temperature/junction"))
            .and_then(parse_json_metric_f32);

        let memory_utilization_percent =
            compute_utilization_percent(memory_used_bytes, memory_total_bytes);

        gpus.push(GpuInfo {
            index,
            vendor: GpuVendor::Amd,
            name,
            memory_used_bytes,
            memory_total_bytes,
            memory_utilization_percent,
            gpu_utilization_percent,
            temperature_celsius,
            unified_memory: false,
        });
    }

    gpus
}

/// Parse AMD `rocm-smi --showproductname --showmeminfo vram --showuse --showtemp --json` output.
pub fn parse_rocm_smi_json(raw: &str) -> Vec<GpuInfo> {
    let Ok(root) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(map) = root.as_object() else {
        return Vec::new();
    };

    let mut cards: Vec<(u32, &serde_json::Map<String, Value>)> = Vec::new();
    for (key, value) in map {
        let Some(suffix) = key.strip_prefix("card") else {
            continue;
        };
        let Ok(index) = suffix.parse::<u32>() else {
            continue;
        };
        if let Some(obj) = value.as_object() {
            cards.push((index, obj));
        }
    }
    cards.sort_by_key(|(idx, _)| *idx);

    let mut gpus = Vec::new();
    for (index, obj) in cards {
        let name = obj
            .get("Card series")
            .or_else(|| obj.get("Card Series"))
            .or_else(|| obj.get("Product Name"))
            .or_else(|| obj.get("Card model"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("AMD GPU")
            .to_string();

        let memory_total_bytes = obj.get("VRAM Total Memory (B)").and_then(parse_json_u64);

        let memory_used_bytes = obj
            .get("VRAM Total Used Memory (B)")
            .and_then(parse_json_u64);

        let gpu_utilization_percent = obj.get("GPU use (%)").and_then(parse_json_metric_f32);

        let temperature_celsius = obj
            .get("Temperature (Sensor edge) (C)")
            .or_else(|| obj.get("Temperature (Sensor junction) (C)"))
            .or_else(|| obj.get("Temperature (Sensor memory) (C)"))
            .and_then(parse_json_metric_f32);

        let memory_utilization_percent =
            compute_utilization_percent(memory_used_bytes, memory_total_bytes);

        gpus.push(GpuInfo {
            index,
            vendor: GpuVendor::Amd,
            name,
            memory_used_bytes,
            memory_total_bytes,
            memory_utilization_percent,
            gpu_utilization_percent,
            temperature_celsius,
            unified_memory: false,
        });
    }

    gpus
}

/// Parse Linux DRM sysfs values (`/sys/class/drm/card*/device/mem_info_vram_*`) into a [`GpuInfo`].
///
/// Returns `None` if neither VRAM used nor VRAM total is available.
pub fn parse_sysfs_gpu(input: &SysfsGpuInput<'_>) -> Option<GpuInfo> {
    let memory_used_bytes = input
        .vram_used_bytes
        .and_then(|s| s.trim().parse::<u64>().ok());
    let memory_total_bytes = input
        .vram_total_bytes
        .and_then(|s| s.trim().parse::<u64>().ok());

    if memory_used_bytes.is_none() && memory_total_bytes.is_none() {
        return None;
    }

    let vendor = match input
        .vendor_hex
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("0x1002") => GpuVendor::Amd,
        Some("0x10de") => GpuVendor::Nvidia,
        _ => GpuVendor::Unknown,
    };

    let name = input
        .product_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| match vendor {
            GpuVendor::Amd => "AMD GPU".to_string(),
            GpuVendor::Nvidia => "NVIDIA GPU".to_string(),
            GpuVendor::Apple => "Apple GPU".to_string(),
            GpuVendor::Unknown => "GPU".to_string(),
        });

    let gpu_utilization_percent = input
        .gpu_busy_percent
        .and_then(|s| s.trim().parse::<f32>().ok());

    let temperature_celsius = input
        .temp_millidegrees
        .and_then(|s| s.trim().parse::<f64>().ok())
        .map(|milli| (milli / 1000.0) as f32);

    let memory_utilization_percent =
        compute_utilization_percent(memory_used_bytes, memory_total_bytes);

    Some(GpuInfo {
        index: input.index,
        vendor,
        name,
        memory_used_bytes,
        memory_total_bytes,
        memory_utilization_percent,
        gpu_utilization_percent,
        temperature_celsius,
        unified_memory: false,
    })
}

/// Parse macOS `system_profiler SPDisplaysDataType -json` output into [`GpuInfo`] entries.
///
/// For Apple Silicon / unified-memory GPUs without discrete VRAM, sets `unified_memory: true`
/// and populates `memory_total_bytes` from `unified_total_bytes` when non-zero.
pub fn parse_macos_gpu_json(raw: &str, unified_total_bytes: u64) -> Vec<GpuInfo> {
    let Ok(root) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(entries) = root.get("SPDisplaysDataType").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut gpus = Vec::new();
    for entry in entries {
        let Some(obj) = entry.as_object() else {
            continue;
        };

        let is_gpu = obj
            .get("sppci_device_type")
            .and_then(Value::as_str)
            .map(|s| s.eq_ignore_ascii_case("spdisplays_gpu"))
            .unwrap_or(false)
            || obj.contains_key("sppci_model");
        if !is_gpu {
            continue;
        }

        let model_str = obj
            .get("sppci_model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let raw_name = obj
            .get("_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "spdisplays_display");
        let vendor_raw = obj
            .get("sppci_vendor")
            .and_then(Value::as_str)
            .unwrap_or("");

        let vendor = detect_macos_vendor(vendor_raw, model_str.or(raw_name));

        let name = model_str
            .or(raw_name)
            .map(str::to_string)
            .unwrap_or_else(|| match vendor {
                GpuVendor::Apple => "Apple Silicon GPU".to_string(),
                GpuVendor::Amd => "AMD GPU".to_string(),
                GpuVendor::Nvidia => "NVIDIA GPU".to_string(),
                GpuVendor::Unknown => "macOS GPU".to_string(),
            });

        let discrete_vram = obj
            .get("spdisplays_vram")
            .or_else(|| obj.get("spdisplays_vram_shared"))
            .and_then(Value::as_str)
            .and_then(parse_human_size_bytes);

        let unified_memory = vendor == GpuVendor::Apple || discrete_vram.is_none();
        let memory_total_bytes = if let Some(vram) = discrete_vram {
            Some(vram)
        } else if unified_memory && unified_total_bytes > 0 {
            Some(unified_total_bytes)
        } else {
            None
        };

        gpus.push(GpuInfo {
            index: gpus.len() as u32,
            vendor,
            name,
            memory_used_bytes: None,
            memory_total_bytes,
            memory_utilization_percent: None,
            gpu_utilization_percent: None,
            temperature_celsius: None,
            unified_memory,
        });
    }

    gpus
}

/// Parse macOS `ioreg -r -d 1 -w 0 -c IOAccelerator` output for live GPU compute
/// utilization (`"Device Utilization %"`) and GPU in-use memory (`"In use system memory"`).
pub fn parse_macos_ioreg_gpu(raw: &str) -> MacosIoAcceleratorStats {
    let device_utilization_percent = extract_ioreg_value(raw, "Device Utilization %")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 100.0));

    let in_use_memory_bytes =
        extract_ioreg_value(raw, "In use system memory").and_then(|s| s.parse::<u64>().ok());

    MacosIoAcceleratorStats {
        device_utilization_percent,
        in_use_memory_bytes,
    }
}

/// Select the representative GPU temperature (°C) from macOS IOKit thermal sensor readings.
///
/// Filters plausible finite readings in `0.0..=130.0` °C, prefers dedicated GPU sensors
/// (name containing `"GPU"`, case-insensitive), and falls back to SoC/die sensors
/// (`"TDIE"` or `"SOC"`, case-insensitive). Returns the arithmetic mean rounded to 1 decimal place.
pub fn select_macos_gpu_temperature(readings: &[(String, f64)]) -> Option<f32> {
    let mut gpu_temps = Vec::new();
    let mut soc_temps = Vec::new();

    for (name, temp) in readings {
        if !temp.is_finite() || !(0.0..=130.0).contains(temp) {
            continue;
        }
        let upper = name.to_ascii_uppercase();
        if upper.contains("GPU") {
            gpu_temps.push(*temp);
        } else if upper.contains("TDIE") || upper.contains("SOC") {
            soc_temps.push(*temp);
        }
    }

    let selected = if !gpu_temps.is_empty() {
        &gpu_temps
    } else if !soc_temps.is_empty() {
        &soc_temps
    } else {
        return None;
    };

    let mean = selected.iter().sum::<f64>() / (selected.len() as f64);
    Some(((mean * 10.0).round() / 10.0) as f32)
}

/// Populate unified-memory GPU pool metrics from host system [`MemoryInfo`] when a GPU
/// reports `unified_memory: true` without discrete VRAM counters (e.g. NVIDIA DGX Spark
/// or Apple Silicon).
pub fn link_unified_gpu_memory(gpus: &mut [GpuInfo], memory: &MemoryInfo) {
    if memory.total_bytes == 0 {
        return;
    }

    for gpu in gpus {
        if !gpu.unified_memory {
            continue;
        }
        if gpu.memory_total_bytes.is_none() {
            gpu.memory_total_bytes = Some(memory.total_bytes);
        }
        if gpu.memory_used_bytes.is_none() {
            gpu.memory_used_bytes = Some(memory.used_bytes);
        }
        if gpu.memory_utilization_percent.is_none() {
            gpu.memory_utilization_percent =
                compute_utilization_percent(gpu.memory_used_bytes, gpu.memory_total_bytes);
        }
    }
}

fn extract_ioreg_value<'a>(raw: &'a str, key: &str) -> Option<&'a str> {
    let pattern = format!("\"{key}\"");
    let mut search_from = 0;

    while let Some(rel_idx) = raw[search_from..].find(&pattern) {
        let after_key = search_from + rel_idx + pattern.len();
        let rest = raw[after_key..].trim_start_matches([' ', '\t']);
        if let Some(after_eq) = rest.strip_prefix('=') {
            let value_start = after_eq.trim_start_matches([' ', '\t']);
            let end = value_start
                .find(|c: char| {
                    c == ',' || c == '}' || c == ';' || c == '\n' || c == '\r' || c.is_whitespace()
                })
                .unwrap_or(value_start.len());
            let token = &value_start[..end];
            if !token.is_empty() {
                return Some(token);
            }
        }
        search_from = after_key;
    }

    None
}

fn parse_vm_stat_page_size(line: &str) -> Option<u64> {
    let marker = "page size of ";
    let start = line.find(marker)? + marker.len();
    let rest = &line[start..];
    let end = rest.find(" bytes")?;
    rest[..end].trim().parse::<u64>().ok()
}

fn extract_swapusage_field(raw: &str, key: &str) -> Option<u64> {
    let pattern = format!("{key} =");
    let start = raw.find(&pattern)? + pattern.len();
    let token = raw[start..].split_whitespace().next()?;
    parse_compact_size_bytes(token)
}

fn parse_compact_size_bytes(token: &str) -> Option<u64> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return None;
    }
    let last = trimmed.chars().last()?;
    let (num_part, mult) = match last.to_ascii_uppercase() {
        'K' => (&trimmed[..trimmed.len() - 1], KIB as f64),
        'M' => (&trimmed[..trimmed.len() - 1], MIB as f64),
        'G' => (&trimmed[..trimmed.len() - 1], GIB as f64),
        'T' => (&trimmed[..trimmed.len() - 1], TIB as f64),
        'B' => (&trimmed[..trimmed.len() - 1], 1.0),
        _ => (trimmed, 1.0),
    };
    let val = num_part.trim().parse::<f64>().ok()?;
    if val.is_finite() && val >= 0.0 {
        Some((val * mult).round() as u64)
    } else {
        None
    }
}

fn parse_human_size_bytes(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    let mut parts = trimmed.split_whitespace();
    let num_str = parts.next()?;
    let unit = parts.next().unwrap_or("B").to_ascii_uppercase();
    let val = num_str.parse::<f64>().ok()?;
    if !val.is_finite() || val < 0.0 {
        return None;
    }
    let mult = match unit.as_str() {
        "B" | "BYTES" => 1.0,
        "KB" | "KIB" => KIB as f64,
        "MB" | "MIB" => MIB as f64,
        "GB" | "GIB" => GIB as f64,
        "TB" | "TIB" => TIB as f64,
        _ => return None,
    };
    Some((val * mult).round() as u64)
}

fn is_na_token(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower == "[n/a]"
        || lower == "n/a"
        || lower == "[not supported]"
        || lower == "not supported"
        || lower == "[unknown error]"
        || lower == "err!"
}

fn parse_nvidia_memory_bytes(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if is_na_token(trimmed) {
        return None;
    }
    let mut parts = trimmed.split_whitespace();
    let num = parts.next()?.parse::<f64>().ok()?;
    if !num.is_finite() || num < 0.0 {
        return None;
    }
    let mult = match parts.next().map(str::to_ascii_lowercase).as_deref() {
        Some("b") | Some("bytes") => 1.0,
        Some("kib") | Some("kb") => KIB as f64,
        Some("gib") | Some("gb") => GIB as f64,
        Some("mib") | Some("mb") | None => MIB as f64,
        _ => MIB as f64,
    };
    Some((num * mult).round() as u64)
}

fn parse_nvidia_optional_f32(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    if is_na_token(trimmed) {
        return None;
    }
    let num_token = trimmed
        .trim_end_matches('%')
        .trim_end_matches('C')
        .split_whitespace()
        .next()?;
    let val = num_token.parse::<f32>().ok()?;
    if val.is_finite() {
        Some(val)
    } else {
        None
    }
}

fn is_known_nvidia_unified_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("gb10") || lower.contains("dgx spark")
}

fn extract_amd_smi_name(item: &Value) -> Option<String> {
    item.pointer("/asic/market_name")
        .or_else(|| item.pointer("/asic/product_name"))
        .or_else(|| item.get("market_name"))
        .or_else(|| item.get("product_name"))
        .or_else(|| item.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_json_memory_bytes(value: &Value, default_mib_when_small: bool) -> Option<u64> {
    if let Some(obj) = value.as_object() {
        let num = obj.get("value").and_then(parse_json_f64)?;
        if !num.is_finite() || num < 0.0 {
            return None;
        }
        let unit = obj
            .get("unit")
            .and_then(Value::as_str)
            .unwrap_or("MB")
            .to_ascii_uppercase();
        let mult = match unit.as_str() {
            "B" | "BYTE" | "BYTES" => 1.0,
            "KB" | "KIB" => KIB as f64,
            "MB" | "MIB" => MIB as f64,
            "GB" | "GIB" => GIB as f64,
            "TB" | "TIB" => TIB as f64,
            _ => MIB as f64,
        };
        return Some((num * mult).round() as u64);
    }

    let num = parse_json_u64(value)?;
    if default_mib_when_small && num < 1_048_576 {
        Some(num.saturating_mul(MIB))
    } else {
        Some(num)
    }
}

fn parse_json_metric_f32(value: &Value) -> Option<f32> {
    if let Some(obj) = value.as_object() {
        return obj
            .get("value")
            .and_then(parse_json_f64)
            .filter(|v| v.is_finite())
            .map(|v| v as f32);
    }
    parse_json_f64(value)
        .filter(|v| v.is_finite())
        .map(|v| v as f32)
}

fn parse_json_u64(value: &Value) -> Option<u64> {
    if let Some(n) = value.as_u64() {
        return Some(n);
    }
    if let Some(s) = value.as_str() {
        return s.trim().parse::<u64>().ok();
    }
    None
}

fn parse_json_f64(value: &Value) -> Option<f64> {
    if let Some(n) = value.as_f64() {
        return Some(n);
    }
    if let Some(s) = value.as_str() {
        let cleaned = s.trim();
        if is_na_token(cleaned) {
            return None;
        }
        return cleaned.parse::<f64>().ok();
    }
    None
}

fn detect_macos_vendor(vendor_raw: &str, name: Option<&str>) -> GpuVendor {
    let combined = format!(
        "{} {}",
        vendor_raw.to_ascii_lowercase(),
        name.unwrap_or("").to_ascii_lowercase()
    );
    if combined.contains("apple") {
        GpuVendor::Apple
    } else if combined.contains("amd") || combined.contains("ati") || combined.contains("radeon") {
        GpuVendor::Amd
    } else if combined.contains("nvidia") {
        GpuVendor::Nvidia
    } else {
        GpuVendor::Unknown
    }
}

fn compute_utilization_percent(used: Option<u64>, total: Option<u64>) -> Option<f32> {
    let (used, total) = (used?, total?);
    if total == 0 {
        return None;
    }
    let pct = (used as f64 / total as f64) * 100.0;
    Some(pct.clamp(0.0, 100.0) as f32)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const LINUX_MEMINFO_FIXTURE: &str = "\
MemTotal:       131823456 kB
MemFree:         24123456 kB
MemAvailable:    98123456 kB
Buffers:          4194304 kB
Cached:          65536000 kB
SwapCached:             0 kB
Active:          48000000 kB
Inactive:        50000000 kB
SwapTotal:        8388608 kB
SwapFree:         6291456 kB
SReclaimable:     3145728 kB
SUnreclaim:       1048576 kB
";

    const MACOS_VM_STAT_FIXTURE: &str = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                                    58263.
Pages active:                                1503941.
Pages inactive:                              1488564.
Pages speculative:                             14372.
Pages throttled:                                   0.
Pages wired down:                             422171.
Pages purgeable:                               31971.
File-backed pages:                            864394.
Anonymous pages:                             2142483.
Pages stored in compressor:                  1013290.
Pages occupied by compressor:                 668016.
";

    const NVIDIA_DISCRETE_BLACKWELL_CSV: &str = "\
0, NVIDIA RTX PRO 4500 Blackwell, 18432, 32768, 67, 54
1, NVIDIA RTX PRO 2000 Blackwell, 4096, 16384, 12, 41
";

    const NVIDIA_DGX_SPARK_CSV: &str = "\
0, NVIDIA GB10, [N/A], [N/A], 38, 46
";

    const AMD_SMI_JSON_FIXTURE: &str = r#"{
  "gpu_data": [
    {
      "gpu": 0,
      "asic": {
        "market_name": "AMD Radeon PRO W7900"
      },
      "mem_usage": {
        "total_vram": { "value": 49152, "unit": "MB" },
        "used_vram": { "value": 24576, "unit": "MB" }
      },
      "usage": {
        "gfx_activity": { "value": 74, "unit": "%" }
      },
      "temperature": {
        "edge": { "value": 61, "unit": "C" }
      }
    }
  ]
}"#;

    const ROCM_SMI_JSON_FIXTURE: &str = r#"{
  "system": {
    "Driver version": "6.3.0"
  },
  "card1": {
    "Card series": "AMD Instinct MI300X",
    "VRAM Total Memory (B)": "206158430208",
    "VRAM Total Used Memory (B)": "51539607552",
    "GPU use (%)": "25",
    "Temperature (Sensor edge) (C)": "48.5"
  },
  "card0": {
    "Card series": "AMD Instinct MI300X",
    "VRAM Total Memory (B)": "206158430208",
    "VRAM Total Used Memory (B)": "103079215104",
    "GPU use (%)": "80",
    "Temperature (Sensor edge) (C)": "62.0"
  }
}"#;

    const MACOS_APPLE_SILICON_GPU_JSON: &str = r#"{
  "SPDisplaysDataType": [
    {
      "_name": "Apple M3 Max",
      "sppci_bus": "spdisplays_builtin",
      "sppci_cores": "40",
      "sppci_device_type": "spdisplays_gpu",
      "sppci_model": "Apple M3 Max",
      "sppci_vendor": "sppci_vendor_Apple"
    }
  ]
}"#;

    #[test]
    fn parses_linux_proc_meminfo_with_buffers_and_cache() {
        let mem = parse_proc_meminfo(LINUX_MEMINFO_FIXTURE).expect("valid meminfo");
        assert_eq!(mem.total_bytes, 131_823_456 * KIB);
        assert_eq!(mem.available_bytes, 98_123_456 * KIB);
        assert_eq!(mem.buffers_bytes, 4_194_304 * KIB);
        // Cached + SReclaimable
        assert_eq!(mem.cached_bytes, (65_536_000 + 3_145_728) * KIB);
        // used = total - free - buffers - cached
        assert_eq!(
            mem.used_bytes,
            (131_823_456 - 24_123_456 - 4_194_304 - 65_536_000 - 3_145_728) * KIB
        );
        assert_eq!(mem.swap_total_bytes, 8_388_608 * KIB);
        assert_eq!(mem.swap_used_bytes, (8_388_608 - 6_291_456) * KIB);
    }

    #[test]
    fn proc_meminfo_falls_back_when_mem_available_missing() {
        let legacy = "\
MemTotal:       16384000 kB
MemFree:         2000000 kB
Buffers:          500000 kB
Cached:          4000000 kB
";
        let mem = parse_proc_meminfo(legacy).expect("valid legacy meminfo");
        assert_eq!(mem.available_bytes, (2_000_000 + 500_000 + 4_000_000) * KIB);
        assert_eq!(mem.used_bytes, (16_384_000 - 6_500_000) * KIB);
    }

    #[test]
    fn proc_meminfo_rejects_empty_or_missing_total() {
        assert!(parse_proc_meminfo("").is_err());
        assert!(parse_proc_meminfo("MemFree: 1024 kB\n").is_err());
    }

    #[test]
    fn parses_macos_vm_stat_and_swapusage() {
        let total = 68_719_476_736_u64; // 64 GiB
        let mem = parse_macos_vm_stat(MACOS_VM_STAT_FIXTURE, total);
        assert_eq!(mem.total_bytes, total);
        assert_eq!(mem.buffers_bytes, 0);
        assert_eq!(mem.cached_bytes, 864_394 * 16_384);
        let expected_used = (2_142_483 - 31_971 + 422_171 + 668_016) * 16_384;
        assert_eq!(mem.used_bytes, expected_used);
        assert_eq!(mem.available_bytes, total - expected_used);

        let (swap_total, swap_used) = parse_macos_swapusage(
            "total = 18432.00M  used = 16831.75M  free = 1600.25M  (encrypted)",
        );
        assert_eq!(swap_total, 18_432 * MIB);
        assert_eq!(swap_used, (16_831.75 * MIB as f64).round() as u64);
    }

    #[test]
    fn macos_vm_stat_handles_empty_input_gracefully() {
        let mem = parse_macos_vm_stat("", 16 * GIB);
        assert_eq!(mem.total_bytes, 16 * GIB);
        assert_eq!(mem.used_bytes, 0);
        assert_eq!(mem.available_bytes, 16 * GIB);
    }

    #[test]
    fn parses_nvidia_discrete_blackwell_csv() {
        let gpus = parse_nvidia_smi_csv(NVIDIA_DISCRETE_BLACKWELL_CSV);
        assert_eq!(gpus.len(), 2);

        assert_eq!(gpus[0].index, 0);
        assert_eq!(gpus[0].vendor, GpuVendor::Nvidia);
        assert_eq!(gpus[0].name, "NVIDIA RTX PRO 4500 Blackwell");
        assert_eq!(gpus[0].memory_used_bytes, Some(18_432 * MIB));
        assert_eq!(gpus[0].memory_total_bytes, Some(32_768 * MIB));
        assert_eq!(gpus[0].gpu_utilization_percent, Some(67.0));
        assert_eq!(gpus[0].temperature_celsius, Some(54.0));
        assert!(!gpus[0].unified_memory);
        let pct = gpus[0].memory_utilization_percent.expect("mem util");
        assert!((pct - 56.25).abs() < 0.01);

        assert_eq!(gpus[1].index, 1);
        assert_eq!(gpus[1].name, "NVIDIA RTX PRO 2000 Blackwell");
        assert_eq!(gpus[1].memory_used_bytes, Some(4_096 * MIB));
        assert_eq!(gpus[1].memory_total_bytes, Some(16_384 * MIB));
        assert_eq!(gpus[1].memory_utilization_percent, Some(25.0));
        assert!(!gpus[1].unified_memory);
    }

    #[test]
    fn parses_nvidia_five_column_csv_with_units() {
        let csv = "NVIDIA RTX PRO 4500 Blackwell, 8192 MiB, 32768 MiB, 50 %, 49 C\n";
        let gpus = parse_nvidia_smi_csv(csv);
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].index, 0);
        assert_eq!(gpus[0].memory_used_bytes, Some(8_192 * MIB));
        assert_eq!(gpus[0].memory_total_bytes, Some(32_768 * MIB));
        assert_eq!(gpus[0].gpu_utilization_percent, Some(50.0));
        assert_eq!(gpus[0].temperature_celsius, Some(49.0));
    }

    #[test]
    fn parses_nvidia_dgx_spark_unified_memory_na_fields() {
        let mut gpus = parse_nvidia_smi_csv(NVIDIA_DGX_SPARK_CSV);
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].vendor, GpuVendor::Nvidia);
        assert_eq!(gpus[0].name, "NVIDIA GB10");
        assert!(gpus[0].unified_memory);
        assert_eq!(gpus[0].memory_used_bytes, None);
        assert_eq!(gpus[0].memory_total_bytes, None);
        assert_eq!(gpus[0].memory_utilization_percent, None);
        assert_eq!(gpus[0].gpu_utilization_percent, Some(38.0));
        assert_eq!(gpus[0].temperature_celsius, Some(46.0));

        // Linking host unified memory pool populates total, used, and utilization.
        let host_mem = MemoryInfo {
            total_bytes: 128 * GIB,
            used_bytes: 32 * GIB,
            available_bytes: 96 * GIB,
            buffers_bytes: 0,
            cached_bytes: 0,
            swap_total_bytes: 0,
            swap_used_bytes: 0,
        };
        link_unified_gpu_memory(&mut gpus, &host_mem);
        assert_eq!(gpus[0].memory_total_bytes, Some(128 * GIB));
        assert_eq!(gpus[0].memory_used_bytes, Some(32 * GIB));
        assert_eq!(gpus[0].memory_utilization_percent, Some(25.0));
    }

    #[test]
    fn nvidia_smi_csv_ignores_malformed_lines() {
        let bad = "\nmalformed,line\n\n";
        assert!(parse_nvidia_smi_csv(bad).is_empty());
    }

    #[test]
    fn parses_amd_smi_json() {
        let gpus = parse_amd_smi_json(AMD_SMI_JSON_FIXTURE);
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].index, 0);
        assert_eq!(gpus[0].vendor, GpuVendor::Amd);
        assert_eq!(gpus[0].name, "AMD Radeon PRO W7900");
        assert_eq!(gpus[0].memory_total_bytes, Some(49_152 * MIB));
        assert_eq!(gpus[0].memory_used_bytes, Some(24_576 * MIB));
        assert_eq!(gpus[0].memory_utilization_percent, Some(50.0));
        assert_eq!(gpus[0].gpu_utilization_percent, Some(74.0));
        assert_eq!(gpus[0].temperature_celsius, Some(61.0));
        assert!(!gpus[0].unified_memory);
    }

    #[test]
    fn parses_rocm_smi_json_sorted_by_card_index() {
        let gpus = parse_rocm_smi_json(ROCM_SMI_JSON_FIXTURE);
        assert_eq!(gpus.len(), 2);

        assert_eq!(gpus[0].index, 0);
        assert_eq!(gpus[0].vendor, GpuVendor::Amd);
        assert_eq!(gpus[0].name, "AMD Instinct MI300X");
        assert_eq!(gpus[0].memory_total_bytes, Some(206_158_430_208));
        assert_eq!(gpus[0].memory_used_bytes, Some(103_079_215_104));
        assert_eq!(gpus[0].memory_utilization_percent, Some(50.0));
        assert_eq!(gpus[0].gpu_utilization_percent, Some(80.0));
        assert_eq!(gpus[0].temperature_celsius, Some(62.0));

        assert_eq!(gpus[1].index, 1);
        assert_eq!(gpus[1].memory_utilization_percent, Some(25.0));
        assert_eq!(gpus[1].temperature_celsius, Some(48.5));
    }

    #[test]
    fn parses_linux_drm_sysfs_gpu_and_ignores_missing_vram() {
        let gpu = parse_sysfs_gpu(&SysfsGpuInput {
            index: 0,
            vendor_hex: Some("0x1002\n"),
            product_name: Some("AMD Radeon RX 7900 XTX\n"),
            vram_used_bytes: Some("6442450944\n"),
            vram_total_bytes: Some("25769803776\n"),
            gpu_busy_percent: Some("33\n"),
            temp_millidegrees: Some("52000\n"),
        })
        .expect("valid sysfs GPU");

        assert_eq!(gpu.vendor, GpuVendor::Amd);
        assert_eq!(gpu.name, "AMD Radeon RX 7900 XTX");
        assert_eq!(gpu.memory_used_bytes, Some(6_442_450_944));
        assert_eq!(gpu.memory_total_bytes, Some(25_769_803_776));
        assert_eq!(gpu.memory_utilization_percent, Some(25.0));
        assert_eq!(gpu.gpu_utilization_percent, Some(33.0));
        assert_eq!(gpu.temperature_celsius, Some(52.0));

        // Virtual adapter without VRAM files should be skipped.
        assert!(parse_sysfs_gpu(&SysfsGpuInput::default()).is_none());
    }

    #[test]
    fn parses_macos_apple_silicon_gpu_json() {
        let total = 64 * GIB;
        let gpus = parse_macos_gpu_json(MACOS_APPLE_SILICON_GPU_JSON, total);
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].index, 0);
        assert_eq!(gpus[0].vendor, GpuVendor::Apple);
        assert_eq!(gpus[0].name, "Apple M3 Max");
        assert!(gpus[0].unified_memory);
        assert_eq!(gpus[0].memory_total_bytes, Some(total));
        assert_eq!(gpus[0].memory_used_bytes, None);
    }

    #[test]
    fn invalid_json_inputs_return_empty_vecs() {
        assert!(parse_amd_smi_json("not json").is_empty());
        assert!(parse_rocm_smi_json("{broken").is_empty());
        assert!(parse_macos_gpu_json("[]", 16 * GIB).is_empty());
    }

    const MACOS_IOREG_IOACCELERATOR_FIXTURE: &str = r#"+-o AGXAcceleratorG13X  <class AGXAcceleratorG13X, id 0x1000003f2, registered, matched, active, busy 0 (123 ms), retain 42>
  {
    "IOClass" = "AGXAcceleratorG13X"
    "PerformanceStatistics" = {"Alloc system memory"=2147483648,"Device Utilization %"=37,"In use system memory (driver)"=536870912,"In use system memory"=1073741824,"Recovery count"=0,"Renderer Utilization %"=34,"SplitSceneCount"=0,"TiledSceneBytes"=524288,"Tiler Utilization %"=19}
  }
"#;

    #[test]
    fn parses_macos_ioreg_gpu_performance_statistics() {
        let stats = parse_macos_ioreg_gpu(MACOS_IOREG_IOACCELERATOR_FIXTURE);
        assert_eq!(stats.device_utilization_percent, Some(37.0));
        // Must match "In use system memory" and NOT "In use system memory (driver)".
        assert_eq!(stats.in_use_memory_bytes, Some(1_073_741_824));
    }

    #[test]
    fn parses_macos_ioreg_gpu_clamps_and_handles_missing_fields() {
        let clamped_high = r#"{"Device Utilization %" = 142, "In use system memory" = 4096}"#;
        let stats_high = parse_macos_ioreg_gpu(clamped_high);
        assert_eq!(stats_high.device_utilization_percent, Some(100.0));
        assert_eq!(stats_high.in_use_memory_bytes, Some(4096));

        let clamped_low = r#"{"Device Utilization %"= -5, "In use system memory"= -10}"#;
        let stats_low = parse_macos_ioreg_gpu(clamped_low);
        assert_eq!(stats_low.device_utilization_percent, Some(0.0));
        assert_eq!(stats_low.in_use_memory_bytes, None);

        let empty = parse_macos_ioreg_gpu("");
        assert_eq!(empty, MacosIoAcceleratorStats::default());
    }

    #[test]
    fn selects_macos_gpu_temperature_preferring_gpu_sensors() {
        let readings = vec![
            ("PMU tdie1".to_string(), 42.0),
            ("PMGR SOC Die Temp Sensor0".to_string(), 44.0),
            ("GPU MTR Temp Sensor1".to_string(), 51.2),
            ("gpu mtr temp sensor2".to_string(), 53.6),
            ("NAND CH0 temp".to_string(), 35.0),
        ];
        // Mean of GPU sensors only: (51.2 + 53.6) / 2 = 52.4
        assert_eq!(select_macos_gpu_temperature(&readings), Some(52.4));
    }

    #[test]
    fn selects_macos_gpu_temperature_falls_back_to_soc_and_tdie() {
        let readings = vec![
            ("NAND CH0 temp".to_string(), 35.0),
            ("PMU tdie1".to_string(), 46.2),
            ("PMU tdie2".to_string(), 48.5),
            ("PMGR SOC Die Temp Sensor0".to_string(), 49.0),
        ];
        // Mean of (46.2 + 48.5 + 49.0) / 3 = 47.9
        assert_eq!(select_macos_gpu_temperature(&readings), Some(47.9));
    }

    #[test]
    fn selects_macos_gpu_temperature_ignores_out_of_range_and_nan() {
        let readings = vec![
            ("GPU MTR Temp Sensor0".to_string(), f64::NAN),
            ("GPU MTR Temp Sensor1".to_string(), f64::INFINITY),
            ("GPU MTR Temp Sensor2".to_string(), -12.5),
            ("GPU MTR Temp Sensor3".to_string(), 145.0),
            ("PMU tdie1".to_string(), 50.0),
        ];
        // All GPU readings invalid -> falls back to valid PMU tdie1.
        assert_eq!(select_macos_gpu_temperature(&readings), Some(50.0));

        assert_eq!(select_macos_gpu_temperature(&[]), None);
        assert_eq!(
            select_macos_gpu_temperature(&[("Battery Temp".to_string(), 31.0)]),
            None
        );
    }

    #[test]
    fn link_unified_gpu_memory_preserves_existing_gpu_used_bytes() {
        let mut gpus = parse_macos_gpu_json(MACOS_APPLE_SILICON_GPU_JSON, 64 * GIB);
        gpus[0].memory_used_bytes = Some(16 * GIB);

        let host_mem = MemoryInfo {
            total_bytes: 64 * GIB,
            used_bytes: 40 * GIB,
            available_bytes: 24 * GIB,
            buffers_bytes: 0,
            cached_bytes: 0,
            swap_total_bytes: 0,
            swap_used_bytes: 0,
        };
        link_unified_gpu_memory(&mut gpus, &host_mem);

        assert_eq!(gpus[0].memory_total_bytes, Some(64 * GIB));
        assert_eq!(gpus[0].memory_used_bytes, Some(16 * GIB));
        assert_eq!(gpus[0].memory_utilization_percent, Some(25.0));
    }
}
