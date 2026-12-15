use std::collections::BTreeMap;
use std::sync::Arc;

use inference_types::{
    DomainError, ModelEntry, ModelStatus, ModelValidationEntry, RunningProcess, SystemStatus,
    SystemTelemetry, ValidationReport,
};
use tracing::{info, warn};

use crate::{schema_json, Clock, ModelCatalog, ProcessRunner, SystemMonitor};

/// Injected edge collaborators required to construct an [`Engine`].
pub struct EngineEdges {
    pub clock: Arc<dyn Clock>,
    pub catalog: Arc<dyn ModelCatalog>,
    pub process_runner: Arc<dyn ProcessRunner>,
    pub system_monitor: Arc<dyn SystemMonitor>,
}

/// Single core facade coordinating model catalog discovery, validation,
/// process lifecycle control, and hardware telemetry.
pub struct Engine {
    edges: EngineEdges,
}

impl Engine {
    pub fn new(edges: EngineEdges) -> Self {
        Self { edges }
    }

    /// Return the embedded Draft 2020-12 `inference.schema.json`.
    pub fn schema_json(&self) -> &'static str {
        schema_json()
    }

    /// List all discovered models enriched with live process state and uptime.
    pub fn list_models(&self) -> Result<Vec<ModelEntry>, DomainError> {
        let entries = self.edges.catalog.list()?;
        let running = self.edges.process_runner.list_running()?;
        let now = self.edges.clock.now_unix_secs();

        let running_by_id: BTreeMap<String, RunningProcess> = running
            .into_iter()
            .map(|proc| (proc.id.clone(), proc))
            .collect();

        Ok(entries
            .into_iter()
            .map(|entry| {
                let proc = running_by_id.get(&entry.id);
                enrich_model_entry(entry, proc, now)
            })
            .collect())
    }

    /// Fetch a single model entry by directory id, enriched with live process state.
    pub fn get_model(&self, id: &str) -> Result<ModelEntry, DomainError> {
        let entry = self
            .edges
            .catalog
            .get(id)?
            .ok_or_else(|| DomainError::ModelNotFound { id: id.to_string() })?;

        let running = self.edges.process_runner.get_running(id)?;
        let now = self.edges.clock.now_unix_secs();

        Ok(enrich_model_entry(entry, running.as_ref(), now))
    }

    /// Validate all discovered `inference.yaml` entries and return a structured report.
    pub fn validate_all(&self) -> Result<ValidationReport, DomainError> {
        let entries = self.edges.catalog.list()?;
        let total = entries.len();
        let valid = entries.iter().filter(|e| e.valid).count();
        let invalid = total.saturating_sub(valid);

        let report_entries = entries
            .into_iter()
            .map(|entry| ModelValidationEntry {
                id: entry.id,
                config_path: entry.config_path,
                valid: entry.valid,
                issues: entry.issues,
            })
            .collect();

        Ok(ValidationReport {
            total,
            valid,
            invalid,
            entries: report_entries,
        })
    }

    /// Start the inference engine for `id`, enforcing config validity and port uniqueness.
    pub fn start_model(&self, id: &str) -> Result<RunningProcess, DomainError> {
        let entry = self
            .edges
            .catalog
            .get(id)?
            .ok_or_else(|| DomainError::ModelNotFound { id: id.to_string() })?;

        let config = match (&entry.config, entry.valid) {
            (Some(cfg), true) => cfg,
            _ => {
                return Err(DomainError::InvalidModelConfig {
                    id: entry.id,
                    issues: entry.issues,
                });
            }
        };

        let running = self.edges.process_runner.list_running()?;
        for proc in &running {
            if proc.id == id {
                return Err(DomainError::AlreadyRunning {
                    id: id.to_string(),
                    pid: proc.pid,
                });
            }
            if proc.port == config.port {
                warn!(
                    model_id = %id,
                    port = config.port,
                    existing_model_id = %proc.id,
                    "refusing to start model due to port conflict"
                );
                return Err(DomainError::PortConflict {
                    port: config.port,
                    existing_model_id: proc.id.clone(),
                });
            }
        }

        let started_at = self.edges.clock.now_unix_secs();
        let proc = self
            .edges
            .process_runner
            .start(&entry, config, started_at)?;
        info!(model_id = %id, pid = proc.pid, port = proc.port, "started inference model");
        Ok(proc)
    }

    /// Stop a currently running inference engine by directory id.
    pub fn stop_model(&self, id: &str) -> Result<(), DomainError> {
        let running = self.edges.process_runner.get_running(id)?;
        if running.is_none() {
            return Err(DomainError::NotRunning { id: id.to_string() });
        }
        self.edges.process_runner.stop(id)?;
        info!(model_id = %id, "stopped inference model");
        Ok(())
    }

    /// Return only currently loaded/running models.
    pub fn loaded_models(&self) -> Result<Vec<ModelEntry>, DomainError> {
        let models = self.list_models()?;
        Ok(models
            .into_iter()
            .filter(|m| m.status == ModelStatus::Running)
            .collect())
    }

    /// Capture live GPU and host memory telemetry stamped with the injected clock.
    pub fn telemetry(&self) -> Result<SystemTelemetry, DomainError> {
        let now = self.edges.clock.now_unix_secs();
        self.edges.system_monitor.snapshot(now)
    }

    /// Capture a combined status snapshot of catalog counts, loaded models, and telemetry.
    pub fn status(&self) -> Result<SystemStatus, DomainError> {
        let models = self.list_models()?;
        let telemetry = self.telemetry()?;

        let total_models = models.len();
        let valid_models = models.iter().filter(|m| m.valid).count();
        let invalid_models = total_models.saturating_sub(valid_models);
        let loaded_models: Vec<ModelEntry> = models
            .into_iter()
            .filter(|m| m.status == ModelStatus::Running)
            .collect();
        let running_models = loaded_models.len();

        Ok(SystemStatus {
            total_models,
            valid_models,
            invalid_models,
            running_models,
            loaded_models,
            telemetry,
        })
    }

    /// Gracefully stop all managed child processes.
    pub fn shutdown(&self) -> Result<(), DomainError> {
        self.edges.process_runner.shutdown()
    }
}

fn enrich_model_entry(
    mut entry: ModelEntry,
    running: Option<&RunningProcess>,
    now_unix_secs: u64,
) -> ModelEntry {
    if let Some(proc) = running {
        entry.status = ModelStatus::Running;
        entry.uptime_secs = Some(now_unix_secs.saturating_sub(proc.started_at_unix_secs));
        entry.process = Some(proc.clone());
    } else if !entry.valid {
        entry.status = ModelStatus::Invalid;
        entry.process = None;
        entry.uptime_secs = None;
    } else {
        entry.status = ModelStatus::Stopped;
        entry.process = None;
        entry.uptime_secs = None;
    }
    entry
}
