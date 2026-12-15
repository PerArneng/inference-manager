use inference_types::{DomainError, SystemTelemetry};

/// Collects GPU and host system memory telemetry.
pub trait SystemMonitor: Send + Sync {
    /// Capture a point-in-time hardware telemetry snapshot stamped with `now_unix_secs`.
    fn snapshot(&self, now_unix_secs: u64) -> Result<SystemTelemetry, DomainError>;
}
