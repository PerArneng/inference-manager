use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use inference_types::{
    ChatMessage, ChatResponse, DiskUsage, DomainError, GpuInfo, InferenceConfig, MemoryInfo,
    ModelEntry, NodeInfo, RunningProcess, SystemTelemetry,
};

use crate::{
    validate_inference_yaml, Clock, ModelCatalog, OpenAiChatClient, PeerClient, PortProbe,
    ProcessRunner, StorageMonitor, SystemMonitor,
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
        self.with_yaml_sized(id, raw_yaml, 0)
    }

    /// Add a model entry parsed and validated from raw `inference.yaml` with an explicit byte size.
    pub fn with_yaml_sized(self, id: &str, raw_yaml: &str, size_bytes: u64) -> Self {
        let dir = format!("/virtual/inference/{id}");
        let config_path = format!("{dir}/inference.yaml");
        let entry = match validate_inference_yaml(raw_yaml) {
            Ok(config) => ModelEntry::valid(id, dir, config_path, config),
            Err(issues) => ModelEntry::invalid(id, dir, config_path, issues),
        }
        .with_size_bytes(size_bytes);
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
            storage: None,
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

/// Recorded invocation made to [`FakeOpenAiChatClient::chat`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedChatCall {
    pub port: u16,
    pub model: String,
    pub messages: Vec<ChatMessage>,
}

#[derive(Debug)]
struct FakeChatState {
    default_available: Option<String>,
    availability_overrides: BTreeMap<u16, Option<String>>,
    reply: Option<String>,
    latency_ms: u64,
    fail_chat: Option<String>,
    calls: Vec<RecordedChatCall>,
}

/// Configurable in-memory [`OpenAiChatClient`] for unit and integration tests.
///
/// Defaults to reporting every port as available with model id `"fake-model"` and
/// echoing the last message content; use [`FakeOpenAiChatClient::unavailable`],
/// [`FakeOpenAiChatClient::set_available`], [`FakeOpenAiChatClient::set_reply`], or
/// [`FakeOpenAiChatClient::fail_chat_with`] to customize behavior.
#[derive(Debug)]
pub struct FakeOpenAiChatClient {
    state: Mutex<FakeChatState>,
}

impl Default for FakeOpenAiChatClient {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeOpenAiChatClient {
    /// Construct a client that reports every port as available with model `"fake-model"`.
    pub fn new() -> Self {
        Self::with_default(Some("fake-model".to_string()))
    }

    /// Construct a client that reports every port as unavailable (`None`) by default.
    pub fn unavailable() -> Self {
        Self::with_default(None)
    }

    /// Construct a client with an explicit default availability response.
    pub fn with_default(default_available: Option<String>) -> Self {
        Self {
            state: Mutex::new(FakeChatState {
                default_available,
                availability_overrides: BTreeMap::new(),
                reply: None,
                latency_ms: 42,
                fail_chat: None,
                calls: Vec::new(),
            }),
        }
    }

    /// Override availability for a specific port (`Some(model_id)` or `None`).
    pub fn set_available(&self, port: u16, model_id: Option<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.availability_overrides.insert(port, model_id);
        }
    }

    /// Configure a fixed assistant reply string.
    pub fn set_reply(&self, reply: impl Into<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.reply = Some(reply.into());
        }
    }

    /// Configure the reported `latency_ms` on successful chat calls.
    pub fn set_latency_ms(&self, latency_ms: u64) {
        if let Ok(mut guard) = self.state.lock() {
            guard.latency_ms = latency_ms;
        }
    }

    /// Configure `chat` calls to fail with `DomainError::Chat(message)`.
    pub fn fail_chat_with(&self, message: impl Into<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.fail_chat = Some(message.into());
        }
    }

    /// Return all recorded `chat` calls in order.
    pub fn recorded_calls(&self) -> Vec<RecordedChatCall> {
        self.state
            .lock()
            .map(|g| g.calls.clone())
            .unwrap_or_default()
    }
}

impl OpenAiChatClient for FakeOpenAiChatClient {
    fn check_available(&self, port: u16) -> Option<String> {
        let guard = self.state.lock().ok()?;
        if let Some(overridden) = guard.availability_overrides.get(&port) {
            overridden.clone()
        } else {
            guard.default_available.clone()
        }
    }

    fn chat(
        &self,
        port: u16,
        model: &str,
        messages: &[ChatMessage],
    ) -> Result<ChatResponse, DomainError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| DomainError::Chat("chat client lock poisoned".to_string()))?;

        guard.calls.push(RecordedChatCall {
            port,
            model: model.to_string(),
            messages: messages.to_vec(),
        });

        if let Some(msg) = guard.fail_chat.as_ref() {
            return Err(DomainError::Chat(msg.clone()));
        }

        let reply = match guard.reply.as_ref() {
            Some(canned) => canned.clone(),
            None => {
                let last = messages
                    .last()
                    .map(|m| m.content.as_str())
                    .unwrap_or_default();
                format!("echo: {last}")
            }
        };

        Ok(ChatResponse {
            reply,
            model: model.to_string(),
            latency_ms: guard.latency_ms,
        })
    }
}

/// In-memory [`StorageMonitor`] returning scripted [`DiskUsage`] (or `None` when unavailable).
#[derive(Debug, Default)]
pub struct FakeStorageMonitor {
    usage: Mutex<Option<DiskUsage>>,
}

impl FakeStorageMonitor {
    pub fn new(usage: DiskUsage) -> Self {
        Self {
            usage: Mutex::new(Some(usage)),
        }
    }

    pub fn unavailable() -> Self {
        Self {
            usage: Mutex::new(None),
        }
    }

    pub fn set_usage(&self, usage: Option<DiskUsage>) {
        if let Ok(mut guard) = self.usage.lock() {
            *guard = usage;
        }
    }
}

impl StorageMonitor for FakeStorageMonitor {
    fn disk_usage(&self) -> Option<DiskUsage> {
        self.usage.lock().ok().and_then(|guard| guard.clone())
    }
}

/// In-memory [`PeerClient`] returning scripted [`NodeInfo`] responses keyed by peer base URL.
#[derive(Debug, Default)]
pub struct FakePeerClient {
    responses: Mutex<BTreeMap<String, NodeInfo>>,
}

impl FakePeerClient {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_peer(self, base_url: impl Into<String>, node: NodeInfo) -> Self {
        if let Ok(mut guard) = self.responses.lock() {
            guard.insert(base_url.into(), node);
        }
        self
    }

    pub fn set_peer(&self, base_url: impl Into<String>, node: Option<NodeInfo>) {
        if let Ok(mut guard) = self.responses.lock() {
            let key = base_url.into();
            match node {
                Some(info) => {
                    guard.insert(key, info);
                }
                None => {
                    guard.remove(&key);
                }
            }
        }
    }
}

impl PeerClient for FakePeerClient {
    fn fetch_node(&self, base_url: &str) -> Option<NodeInfo> {
        self.responses
            .lock()
            .ok()
            .and_then(|guard| guard.get(base_url).cloned())
    }
}
