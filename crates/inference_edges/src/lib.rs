//! OS and hardware edge adapters for `inference-manager`.

mod catalog;
mod clock;
mod probe;
mod process;
mod telemetry;

pub use catalog::FsModelCatalog;
pub use clock::SystemClock;
pub use probe::TcpPortProbe;
pub use process::OsProcessRunner;
pub use telemetry::OsSystemMonitor;
