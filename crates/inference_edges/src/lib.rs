//! OS and hardware edge adapters for `inference-manager`.

mod catalog;
mod clock;
#[cfg(target_os = "macos")]
mod macos_sensors;
mod openai_chat;
mod probe;
mod process;
mod telemetry;

pub use catalog::FsModelCatalog;
pub use clock::SystemClock;
pub use openai_chat::HttpOpenAiChatClient;
pub use probe::TcpPortProbe;
pub use process::OsProcessRunner;
pub use telemetry::OsSystemMonitor;
