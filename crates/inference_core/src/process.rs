use inference_types::{DomainError, InferenceConfig, ModelEntry, RunningProcess};

/// Manages the lifecycle of spawned inference engine processes.
pub trait ProcessRunner: Send + Sync {
    /// Launch the inference engine described by `entry` and `config`.
    fn start(
        &self,
        entry: &ModelEntry,
        config: &InferenceConfig,
        started_at_unix_secs: u64,
    ) -> Result<RunningProcess, DomainError>;

    /// Stop a currently running inference engine cleanly.
    fn stop(&self, id: &str) -> Result<(), DomainError>;

    /// Return metadata for all currently running managed processes.
    fn list_running(&self) -> Result<Vec<RunningProcess>, DomainError>;

    /// Look up a single running process by model id.
    fn get_running(&self, id: &str) -> Result<Option<RunningProcess>, DomainError> {
        let running = self.list_running()?;
        Ok(running.into_iter().find(|proc| proc.id == id))
    }

    /// Stop all running managed processes during manager shutdown.
    fn shutdown(&self) -> Result<(), DomainError> {
        let running = self.list_running()?;
        for proc in running {
            self.stop(&proc.id)?;
        }
        Ok(())
    }
}
