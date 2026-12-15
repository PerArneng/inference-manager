//! OS and hardware edge adapters for `inference-manager`.

mod catalog;
mod clock;
mod process;

pub use catalog::FsModelCatalog;
pub use clock::SystemClock;
pub use process::OsProcessRunner;
