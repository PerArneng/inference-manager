use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

use inference_core::PortProbe;

const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_millis(150);

/// Loopback TCP [`PortProbe`] that checks whether a local inference engine is
/// accepting connections on `127.0.0.1:<port>`.
#[derive(Debug, Clone)]
pub struct TcpPortProbe {
    timeout: Duration,
}

impl Default for TcpPortProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl TcpPortProbe {
    pub fn new() -> Self {
        Self {
            timeout: DEFAULT_PROBE_TIMEOUT,
        }
    }

    pub fn with_timeout(timeout: Duration) -> Self {
        Self { timeout }
    }
}

impl PortProbe for TcpPortProbe {
    fn is_ready(&self, port: u16) -> bool {
        if port == 0 {
            return false;
        }
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
        TcpStream::connect_timeout(&addr, self.timeout).is_ok()
    }
}
