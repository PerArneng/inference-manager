use inference_types::{GpuInfo, GpuVendor, NodeInfo};

/// Probes a peer `inference-manager` instance for its announced [`NodeInfo`].
pub trait PeerClient: Send + Sync {
    /// Fetch `/api/v1/node` from `base_url`, returning `None` if unreachable or invalid.
    fn fetch_node(&self, base_url: &str) -> Option<NodeInfo>;
}

/// Resolve the built-in SVG icon identifier for a node.
///
/// Supported icons: `"apple"`, `"nvidia"`, `"amd"`, `"acer"`, `"intel"`, `"linux"`, `"server"`.
///
/// When `configured_icon` is `"auto"` (or unrecognized), matches vendor/hardware keywords
/// in `node_name`, then falls back to detected [`GpuVendor`], and finally `"server"`.
pub fn resolve_node_icon(configured_icon: &str, node_name: &str, gpus: &[GpuInfo]) -> &'static str {
    if let Some(explicit) = match_explicit_icon(configured_icon) {
        return explicit;
    }

    if let Some(from_name) = match_name_icon(node_name) {
        return from_name;
    }

    for gpu in gpus {
        match gpu.vendor {
            GpuVendor::Apple => return "apple",
            GpuVendor::Nvidia => return "nvidia",
            GpuVendor::Amd => return "amd",
            GpuVendor::Unknown => {}
        }
    }

    "server"
}

/// Match an explicitly configured built-in icon name (excluding `"auto"`).
pub(crate) fn match_explicit_icon(configured_icon: &str) -> Option<&'static str> {
    match configured_icon.trim().to_ascii_lowercase().as_str() {
        "apple" => Some("apple"),
        "nvidia" => Some("nvidia"),
        "amd" => Some("amd"),
        "acer" => Some("acer"),
        "intel" => Some("intel"),
        "linux" => Some("linux"),
        "server" => Some("server"),
        _ => None,
    }
}

/// Match vendor/hardware keywords inside a node name.
pub(crate) fn match_name_icon(node_name: &str) -> Option<&'static str> {
    let lower = node_name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }

    if lower.contains("acer") || lower.contains("veriton") {
        return Some("acer");
    }
    if lower.contains("mac") || lower.contains("apple") || has_apple_silicon_token(&lower) {
        return Some("apple");
    }
    if lower.contains("amd")
        || lower.contains("radeon")
        || lower.contains("rocm")
        || lower.contains("r9700")
        || lower.contains("9700")
    {
        return Some("amd");
    }
    if lower.contains("nvidia")
        || lower.contains("dgx")
        || lower.contains("spark")
        || lower.contains("rtx")
        || lower.contains("geforce")
        || lower.contains("blackwell")
    {
        return Some("nvidia");
    }
    if lower.contains("intel") {
        return Some("intel");
    }
    if lower.contains("linux") {
        return Some("linux");
    }
    None
}

fn has_apple_silicon_token(lower: &str) -> bool {
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| matches!(tok, "m1" | "m2" | "m3" | "m4" | "m5"))
}

/// Extract a clean `host[:port]` fallback display name from a peer URL when the peer is offline.
pub fn fallback_peer_name(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let without_scheme = match trimmed.find("://") {
        Some(idx) => &trimmed[idx + 3..],
        None => trimmed,
    };

    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme);

    let host_port = match authority.rsplit_once('@') {
        Some((_, after)) => after,
        None => authority,
    };

    let clean = host_port.trim();
    if clean.is_empty() {
        trimmed.to_string()
    } else {
        clean.to_string()
    }
}

/// Resolve a peer's `icon_url` (which is typically relative like `"/api/v1/icon"`)
/// against its configured `base_url`.
pub fn resolve_peer_icon_url(base_url: &str, icon_url: &str) -> String {
    let trimmed_icon = icon_url.trim();
    if trimmed_icon.starts_with("http://") || trimmed_icon.starts_with("https://") {
        return trimmed_icon.to_string();
    }
    let base = base_url.trim().trim_end_matches('/');
    if trimmed_icon.is_empty() {
        return format!("{base}/api/v1/icon");
    }
    if trimmed_icon.starts_with('/') {
        format!("{base}{trimmed_icon}")
    } else {
        format!("{base}/{trimmed_icon}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(vendor: GpuVendor) -> GpuInfo {
        GpuInfo {
            index: 0,
            vendor,
            name: "Test GPU".to_string(),
            memory_used_bytes: None,
            memory_total_bytes: None,
            memory_utilization_percent: None,
            gpu_utilization_percent: None,
            temperature_celsius: None,
            unified_memory: false,
        }
    }

    #[test]
    fn explicit_icon_wins_over_name_and_gpus() {
        assert_eq!(
            resolve_node_icon("acer", "Mac Studio M4", &[gpu(GpuVendor::Apple)]),
            "acer"
        );
        assert_eq!(
            resolve_node_icon("  NVIDIA  ", "workstation", &[]),
            "nvidia"
        );
        assert_eq!(resolve_node_icon("amd", "host", &[]), "amd");
        assert_eq!(resolve_node_icon("intel", "host", &[]), "intel");
        assert_eq!(resolve_node_icon("linux", "host", &[]), "linux");
        assert_eq!(resolve_node_icon("server", "dgx-spark", &[]), "server");
    }

    #[test]
    fn auto_icon_matches_node_name_keywords() {
        assert_eq!(resolve_node_icon("auto", "Acer Veriton AI", &[]), "acer");
        assert_eq!(resolve_node_icon("auto", "veriton-node", &[]), "acer");
        assert_eq!(resolve_node_icon("auto", "Mac Studio", &[]), "apple");
        assert_eq!(resolve_node_icon("auto", "studio-m4-max", &[]), "apple");
        assert_eq!(resolve_node_icon("auto", "radeon-r9700-box", &[]), "amd");
        assert_eq!(resolve_node_icon("auto", "rocm-worker", &[]), "amd");
        assert_eq!(resolve_node_icon("auto", "dgx-spark", &[]), "nvidia");
        assert_eq!(
            resolve_node_icon("auto", "rtx-blackwell-host", &[]),
            "nvidia"
        );
        assert_eq!(resolve_node_icon("auto", "intel-arc-node", &[]), "intel");
        assert_eq!(resolve_node_icon("auto", "linux-box", &[]), "linux");
    }

    #[test]
    fn auto_icon_falls_back_to_gpu_vendor_then_server() {
        assert_eq!(
            resolve_node_icon("auto", "node-01", &[gpu(GpuVendor::Apple)]),
            "apple"
        );
        assert_eq!(
            resolve_node_icon("auto", "node-01", &[gpu(GpuVendor::Nvidia)]),
            "nvidia"
        );
        assert_eq!(
            resolve_node_icon("unknown-icon", "node-01", &[gpu(GpuVendor::Amd)]),
            "amd"
        );
        assert_eq!(
            resolve_node_icon("auto", "node-01", &[gpu(GpuVendor::Unknown)]),
            "server"
        );
        assert_eq!(resolve_node_icon("auto", "node-01", &[]), "server");
    }

    #[test]
    fn does_not_false_match_m1_in_unrelated_words() {
        assert_eq!(resolve_node_icon("auto", "llm1-box", &[]), "server");
        assert_eq!(resolve_node_icon("auto", "arm64-host", &[]), "server");
    }

    #[test]
    fn fallback_peer_name_extracts_host_and_port() {
        assert_eq!(
            fallback_peer_name("http://gpu-host-a.local:1337"),
            "gpu-host-a.local:1337"
        );
        assert_eq!(
            fallback_peer_name("https://gpu-host-b.local:1337/dashboard?x=1"),
            "gpu-host-b.local:1337"
        );
        assert_eq!(
            fallback_peer_name("http://user:pass@gpu-host-c.local:1337/"),
            "gpu-host-c.local:1337"
        );
        assert_eq!(
            fallback_peer_name("gpu-host-d.local:1337"),
            "gpu-host-d.local:1337"
        );
        assert_eq!(fallback_peer_name("   "), "");
    }

    #[test]
    fn resolve_peer_icon_url_handles_relative_and_absolute_paths() {
        assert_eq!(
            resolve_peer_icon_url("http://gpu-host-a.local:1337/", "/api/v1/icon"),
            "http://gpu-host-a.local:1337/api/v1/icon"
        );
        assert_eq!(
            resolve_peer_icon_url("http://gpu-host-a.local:1337", "api/v1/icon"),
            "http://gpu-host-a.local:1337/api/v1/icon"
        );
        assert_eq!(
            resolve_peer_icon_url("http://gpu-host-a.local:1337", ""),
            "http://gpu-host-a.local:1337/api/v1/icon"
        );
        assert_eq!(
            resolve_peer_icon_url(
                "http://gpu-host-a.local:1337",
                "https://gpu-host-a.local:1337/api/v1/icons/nvidia"
            ),
            "https://gpu-host-a.local:1337/api/v1/icons/nvidia"
        );
    }
}
