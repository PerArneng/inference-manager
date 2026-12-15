use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use inference_types::{
    DomainError, GpuInfo, InferenceConfig, MemoryInfo, ModelEntry, RunningProcess, SystemTelemetry,
};

use crate::{
    validate_inference_yaml, Clock, ModelCatalog, PortProbe, ProcessRunner, SystemMonitor,
};

/// Deterministic in-memory [`Clock`] for tests.
#[derive(Debug)]
pub struct ManualClock {
    now_unix_secs: AtomicU64,
}

impl ManualClock {
    pub fn new(initial_unix_secs: u64) -> Self {
        Self {
            now_unix_secs: AtomicU64::new(initial_unix_secs),
        }
    }

    pub fn advance(&self, delta_secs: u64) {
        self.now_unix_secs.fetch_add(delta_secs, Ordering::SeqCst);
    }

    pub fn set(&self, unix_secs: u64) {
        self.now_unix_secs.store(unix_secs, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_unix_secs(&self) -> u64 {
        self.now_unix_secs.load(Ordering::SeqCst)
    }
}

/// In-memory [`ModelCatalog`] for unit and facade tests.
#[derive(Debug, Default)]
pub struct MemoryModelCatalog {
    entries: Mutex<Vec<ModelEntry>>,
    failure: Mutex<Option<String>>,
}

impl MemoryModelCatalog {
    pub fn new(entries: Vec<ModelEntry>) -> Self {
        Self {
            entries: Mutex::new(entries),
            failure: Mutex::new(None),
        }
    }

    /// Add a model entry parsed and validated from raw `inference.yaml`.
    pub fn with_yaml(self, id: &str, raw_yaml: &str) -> Self {
        let dir = format!("/virtual/inference/{id}");
        let config_path = format!("{dir}/inference.yaml");
        let entry = match validate_inference_yaml(raw_yaml) {
            Ok(config) => ModelEntry::valid(id, dir, config_path, config),
            Err(issues) => ModelEntry::invalid(id, dir, config_path, issues),
        };
        if let Ok(mut guard) = self.entries.lock() {
            guard.push(entry);
            guard.sort_by(|a, b| a.id.cmp(&b.id));
        }
        self
    }

    /// Configure this catalog to fail every call with `DomainError::Catalog`.
    pub fn failing(message: impl Into<String>) -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
            failure: Mutex::new(Some(message.into())),
        }
    }
}

impl ModelCatalog for MemoryModelCatalog {
    fn list(&self) -> Result<Vec<ModelEntry>, DomainError> {
        let failure_guard = self
            .failure
            .lock()
            .map_err(|_| DomainError::Catalog("catalog lock poisoned".to_string()))?;
        if let Some(msg) = failure_guard.as_ref() {
            return Err(DomainError::Catalog(msg.clone()));
        }
        drop(failure_guard);

        let entries_guard = self
            .entries
            .lock()
            .map_err(|_| DomainError::Catalog("catalog lock poisoned".to_string()))?;
        Ok(entries_guard.clone())
    }
}

#[derive(Debug)]
struct FakeProcessState {
    next_pid: u32,
    running: BTreeMap<String, RunningProcess>,
    started_history: Vec<String>,
    stopped_history: Vec<String>,
    fail_start: Option<String>,
    fail_stop: Option<String>,
}

/// In-memory [`ProcessRunner`] that tracks running processes without spawning OS children.
#[derive(Debug)]
pub struct FakeProcessRunner {
    state: Mutex<FakeProcessState>,
}

impl Default for FakeProcessRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeProcessRunner {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(FakeProcessState {
                next_pid: 1000,
                running: BTreeMap::new(),
                started_history: Vec::new(),
                stopped_history: Vec::new(),
                fail_start: None,
                fail_stop: None,
            }),
        }
    }

    pub fn fail_start_with(&self, message: impl Into<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.fail_start = Some(message.into());
        }
    }

    pub fn fail_stop_with(&self, message: impl Into<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.fail_stop = Some(message.into());
        }
    }

    pub fn started_history(&self) -> Vec<String> {
        self.state
            .lock()
            .map(|g| g.started_history.clone())
            .unwrap_or_default()
    }

    pub fn stopped_history(&self) -> Vec<String> {
        self.state
            .lock()
            .map(|g| g.stopped_history.clone())
            .unwrap_or_default()
    }
}

impl ProcessRunner for FakeProcessRunner {
    fn start(
        &self,
        entry: &ModelEntry,
        config: &InferenceConfig,
        started_at_unix_secs: u64,
    ) -> Result<RunningProcess, DomainError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| DomainError::Process("process runner lock poisoned".to_string()))?;

        if let Some(msg) = guard.fail_start.as_ref() {
            return Err(DomainError::Process(msg.clone()));
        }

        if let Some(existing) = guard.running.get(&entry.id) {
            return Err(DomainError::AlreadyRunning {
                id: entry.id.clone(),
                pid: existing.pid,
            });
        }

        if let Some(conflict) = guard.running.values().find(|p| p.port == config.port) {
            return Err(DomainError::PortConflict {
                port: config.port,
                existing_model_id: conflict.id.clone(),
            });
        }

        let pid = guard.next_pid;
        guard.next_pid = guard.next_pid.saturating_add(1);

        let proc = RunningProcess {
            id: entry.id.clone(),
            pid,
            port: config.port,
            started_at_unix_secs,
            ready: false,
            recent_logs: Vec::new(),
        };
        guard.running.insert(entry.id.clone(), proc.clone());
        guard.started_history.push(entry.id.clone());
        Ok(proc)
    }

    fn stop(&self, id: &str) -> Result<(), DomainError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| DomainError::Process("process runner lock poisoned".to_string()))?;

        if let Some(msg) = guard.fail_stop.as_ref() {
            return Err(DomainError::Process(msg.clone()));
        }

        if guard.running.remove(id).is_none() {
            return Err(DomainError::NotRunning { id: id.to_string() });
        }
        guard.stopped_history.push(id.to_string());
        Ok(())
    }

    fn list_running(&self) -> Result<Vec<RunningProcess>, DomainError> {
        let guard = self
            .state
            .lock()
            .map_err(|_| DomainError::Process("process runner lock poisoned".to_string()))?;
        Ok(guard.running.values().cloned().collect())
    }
}

/// In-memory [`SystemMonitor`] returning scripted GPU and memory telemetry.
#[derive(Debug)]
pub struct FakeSystemMonitor {
    gpus: Mutex<Vec<GpuInfo>>,
    memory: Mutex<MemoryInfo>,
    failure: Mutex<Option<String>>,
}

impl Default for FakeSystemMonitor {
    fn default() -> Self {
        Self::new(Vec::new(), MemoryInfo::default())
    }
}

impl FakeSystemMonitor {
    pub fn new(gpus: Vec<GpuInfo>, memory: MemoryInfo) -> Self {
        Self {
            gpus: Mutex::new(gpus),
            memory: Mutex::new(memory),
            failure: Mutex::new(None),
        }
    }

    pub fn failing(message: impl Into<String>) -> Self {
        Self {
            gpus: Mutex::new(Vec::new()),
            memory: Mutex::new(MemoryInfo::default()),
            failure: Mutex::new(Some(message.into())),
        }
    }
}

impl SystemMonitor for FakeSystemMonitor {
    fn snapshot(&self, now_unix_secs: u64) -> Result<SystemTelemetry, DomainError> {
        let failure_guard = self
            .failure
            .lock()
            .map_err(|_| DomainError::Telemetry("telemetry lock poisoned".to_string()))?;
        if let Some(msg) = failure_guard.as_ref() {
            return Err(DomainError::Telemetry(msg.clone()));
        }
        drop(failure_guard);

        let gpus = self
            .gpus
            .lock()
            .map_err(|_| DomainError::Telemetry("telemetry lock poisoned".to_string()))?
            .clone();
        let memory = self
            .memory
            .lock()
            .map_err(|_| DomainError::Telemetry("telemetry lock poisoned".to_string()))?
            .clone();

        Ok(SystemTelemetry {
            collected_at_unix_secs: now_unix_secs,
            gpus,
            memory,
        })
    }
}

/// Configurable in-memory [`PortProbe`] for unit and integration tests.
///
/// Defaults to reporting every port as ready (`true`) so existing lifecycle tests
/// observe immediate `Running` state; use [`FakePortProbe::unready`] or
/// [`FakePortProbe::set_ready`] to simulate startup readiness transitions.
#[derive(Debug)]
pub struct FakePortProbe {
    default_ready: bool,
    overrides: Mutex<BTreeMap<u16, bool>>,
}

impl Default for FakePortProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl FakePortProbe {
    /// Construct a probe that defaults to `true` (ready) for all ports.
    pub fn new() -> Self {
        Self::with_default(true)
    }

    /// Construct a probe that defaults to `false` (not yet ready) for all ports.
    pub fn unready() -> Self {
        Self::with_default(false)
    }

    /// Construct a probe with an explicit default readiness value.
    pub fn with_default(default_ready: bool) -> Self {
        Self {
            default_ready,
            overrides: Mutex::new(BTreeMap::new()),
        }
    }

    /// Override readiness for a specific port.
    pub fn set_ready(&self, port: u16, ready: bool) {
        if let Ok(mut guard) = self.overrides.lock() {
            guard.insert(port, ready);
        }
    }

    /// Remove any per-port override so `port` falls back to the default.
    pub fn clear_override(&self, port: u16) {
        if let Ok(mut guard) = self.overrides.lock() {
            guard.remove(&port);
        }
    }
}

impl PortProbe for FakePortProbe {
    fn is_ready(&self, port: u16) -> bool {
        self.overrides
            .lock()
            .ok()
            .and_then(|guard| guard.get(&port).copied())
            .unwrap_or(self.default_ready)
    }
}
