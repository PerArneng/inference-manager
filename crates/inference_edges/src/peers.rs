use std::time::Duration;

use inference_core::PeerClient;
use inference_types::NodeInfo;
use reqwest::blocking::Client;
use tracing::debug;

const DEFAULT_PEER_TIMEOUT: Duration = Duration::from_millis(800);

/// Blocking HTTP implementation of [`PeerClient`] using `reqwest::blocking`
/// with `no_proxy()` and a short LAN timeout.
#[derive(Debug, Clone)]
pub struct HttpPeerClient {
    client: Client,
}

impl Default for HttpPeerClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpPeerClient {
    /// Construct a client with the default 800ms timeout.
    pub fn new() -> Self {
        Self::with_timeout(DEFAULT_PEER_TIMEOUT)
    }

    /// Construct a client with an explicit request timeout.
    pub fn with_timeout(timeout: Duration) -> Self {
        let client = Client::builder()
            .timeout(timeout)
            .no_proxy()
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { client }
    }
}

impl PeerClient for HttpPeerClient {
    fn fetch_node(&self, base_url: &str) -> Option<NodeInfo> {
        let url = format!("{}/api/v1/node", base_url.trim().trim_end_matches('/'));
        let resp = match self.client.get(&url).send() {
            Ok(resp) => resp,
            Err(err) => {
                debug!(url = %url, error = %err, "peer /api/v1/node request failed");
                return None;
            }
        };

        if !resp.status().is_success() {
            debug!(url = %url, status = %resp.status(), "peer /api/v1/node returned non-2xx");
            return None;
        }

        match resp.json::<NodeInfo>() {
            Ok(node) => Some(node),
            Err(err) => {
                debug!(url = %url, error = %err, "failed to parse peer /api/v1/node JSON");
                None
            }
        }
    }
}

/// Read the local machine hostname from the OS, returning `None` if unavailable.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn system_hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast::<libc::c_char>(), buf.len()) };
    if rc != 0 {
        return None;
    }
    let nul_pos = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let raw = String::from_utf8_lossy(&buf[..nul_pos]);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Read the local machine hostname from the OS, returning `None` if unavailable.
#[cfg(not(unix))]
pub fn system_hostname() -> Option<String> {
    None
}
