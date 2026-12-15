/// Source of wall-clock timestamps injected into the core.
pub trait Clock: Send + Sync {
    /// Current Unix timestamp in whole seconds.
    fn now_unix_secs(&self) -> u64;
}
