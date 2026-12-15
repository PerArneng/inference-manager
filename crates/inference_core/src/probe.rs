/// Edge trait for checking whether a local inference server port is accepting connections.
///
/// Implementations live in `inference_edges` (e.g. `TcpPortProbe`) so that
/// `inference_core` remains completely IO-free.
pub trait PortProbe: Send + Sync {
    /// Return `true` if `port` on the local host is accepting connections and ready.
    fn is_ready(&self, port: u16) -> bool;
}
