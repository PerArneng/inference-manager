use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use inference_core::ProcessRunner;
use inference_types::{DomainError, InferenceConfig, ModelEntry, RunningProcess};
use tracing::{debug, info, warn};

const DEFAULT_MAX_LOG_LINES: usize = 200;
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(25);

struct ManagedChild {
    id: String,
    pid: u32,
    port: u16,
    started_at_unix_secs: u64,
    child: Child,
    logs: Arc<Mutex<VecDeque<String>>>,
}

impl ManagedChild {
    fn snapshot(&self) -> RunningProcess {
        let recent_logs = self
            .logs
            .lock()
            .map(|guard| guard.iter().cloned().collect())
            .unwrap_or_default();
        RunningProcess {
            id: self.id.clone(),
            pid: self.pid,
            port: self.port,
            started_at_unix_secs: self.started_at_unix_secs,
            ready: false,
            recent_logs,
        }
    }
}

/// OS-backed [`ProcessRunner`] that launches each inference engine in its own
/// process group, tracks live children, captures recent stdout/stderr lines,
/// enforces port uniqueness, and performs graceful `SIGTERM` -> `SIGKILL` shutdown.
pub struct OsProcessRunner {
    stop_timeout: Duration,
    max_log_lines: usize,
    children: Mutex<BTreeMap<String, ManagedChild>>,
}

impl OsProcessRunner {
    pub fn new(stop_timeout: Duration) -> Self {
        Self::with_log_capacity(stop_timeout, DEFAULT_MAX_LOG_LINES)
    }

    pub fn with_log_capacity(stop_timeout: Duration, max_log_lines: usize) -> Self {
        Self {
            stop_timeout,
            max_log_lines: max_log_lines.max(1),
            children: Mutex::new(BTreeMap::new()),
        }
    }

    fn lock_children(&self) -> Result<MutexGuard<'_, BTreeMap<String, ManagedChild>>, DomainError> {
        self.children
            .lock()
            .map_err(|_| DomainError::Process("process registry mutex poisoned".to_string()))
    }
}

impl ProcessRunner for OsProcessRunner {
    fn start(
        &self,
        entry: &ModelEntry,
        config: &InferenceConfig,
        started_at_unix_secs: u64,
    ) -> Result<RunningProcess, DomainError> {
        let mut map = self.lock_children()?;
        reap_exited(&mut map);

        if let Some(existing) = map.get(&entry.id) {
            return Err(DomainError::AlreadyRunning {
                id: entry.id.clone(),
                pid: existing.pid,
            });
        }

        for existing in map.values() {
            if existing.port == config.port {
                return Err(DomainError::PortConflict {
                    port: config.port,
                    existing_model_id: existing.id.clone(),
                });
            }
        }

        let cwd = config.start.cwd.as_deref().unwrap_or(&entry.directory);
        let program = resolve_command_path(&config.start.command, cwd);

        let mut command = Command::new(&program);
        command
            .args(&config.start.args)
            .envs(&config.start.env)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }

        let mut child = command.spawn().map_err(|err| {
            DomainError::Process(format!(
                "failed to spawn `{}` for model `{}` in `{cwd}`: {err}",
                config.start.command, entry.id
            ))
        })?;

        let pid = child.id();
        let logs = Arc::new(Mutex::new(VecDeque::with_capacity(self.max_log_lines)));

        if let Some(stdout) = child.stdout.take() {
            spawn_log_reader(
                format!("inference-stdout-{}", entry.id),
                stdout,
                Arc::clone(&logs),
                self.max_log_lines,
            );
        }
        if let Some(stderr) = child.stderr.take() {
            spawn_log_reader(
                format!("inference-stderr-{}", entry.id),
                stderr,
                Arc::clone(&logs),
                self.max_log_lines,
            );
        }

        let managed = ManagedChild {
            id: entry.id.clone(),
            pid,
            port: config.port,
            started_at_unix_secs,
            child,
            logs,
        };
        let snapshot = managed.snapshot();
        map.insert(entry.id.clone(), managed);

        info!(
            model_id = %entry.id,
            pid,
            port = config.port,
            cwd,
            "spawned inference process"
        );

        Ok(snapshot)
    }

    fn stop(&self, id: &str) -> Result<(), DomainError> {
        let mut managed = {
            let mut map = self.lock_children()?;
            reap_exited(&mut map);
            map.remove(id)
                .ok_or_else(|| DomainError::NotRunning { id: id.to_string() })?
        };

        terminate_child(&mut managed.child, managed.pid, self.stop_timeout, id)
    }

    fn list_running(&self) -> Result<Vec<RunningProcess>, DomainError> {
        let mut map = self.lock_children()?;
        reap_exited(&mut map);
        Ok(map.values().map(ManagedChild::snapshot).collect())
    }

    fn get_running(&self, id: &str) -> Result<Option<RunningProcess>, DomainError> {
        let mut map = self.lock_children()?;
        reap_exited(&mut map);
        Ok(map.get(id).map(ManagedChild::snapshot))
    }

    fn shutdown(&self) -> Result<(), DomainError> {
        let to_stop: Vec<ManagedChild> = {
            let mut map = self.lock_children()?;
            reap_exited(&mut map);
            let keys: Vec<String> = map.keys().cloned().collect();
            let mut drained = Vec::with_capacity(keys.len());
            for key in keys {
                if let Some(child) = map.remove(&key) {
                    drained.push(child);
                }
            }
            drained
        };

        let mut first_err: Option<DomainError> = None;
        for mut managed in to_stop {
            if let Err(err) = terminate_child(
                &mut managed.child,
                managed.pid,
                self.stop_timeout,
                &managed.id,
            ) {
                warn!(model_id = %managed.id, pid = managed.pid, error = %err, "failed to stop managed process during shutdown");
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }

        match first_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

impl Drop for OsProcessRunner {
    fn drop(&mut self) {
        if let Err(err) = self.shutdown() {
            warn!(error = %err, "error while shutting down managed processes on drop");
        }
    }
}

fn resolve_command_path(command: &str, cwd: &str) -> PathBuf {
    let path = Path::new(command);
    if path.is_relative() && path.components().count() > 1 {
        Path::new(cwd).join(path)
    } else {
        path.to_path_buf()
    }
}

fn spawn_log_reader<R: Read + Send + 'static>(
    thread_name: String,
    reader: R,
    logs: Arc<Mutex<VecDeque<String>>>,
    max_lines: usize,
) {
    let result = thread::Builder::new().name(thread_name).spawn(move || {
        let buf_reader = BufReader::new(reader);
        for line_result in buf_reader.lines() {
            match line_result {
                Ok(line) => {
                    if let Ok(mut guard) = logs.lock() {
                        while guard.len() >= max_lines {
                            guard.pop_front();
                        }
                        guard.push_back(line);
                    }
                }
                Err(_) => break,
            }
        }
    });

    if let Err(err) = result {
        warn!(error = %err, "failed to spawn log reader thread");
    }
}

fn reap_exited(map: &mut BTreeMap<String, ManagedChild>) {
    let mut exited_ids = Vec::new();
    for (id, managed) in map.iter_mut() {
        match managed.child.try_wait() {
            Ok(Some(status)) => {
                info!(
                    model_id = %id,
                    pid = managed.pid,
                    exit_status = %status,
                    "managed inference process exited"
                );
                exited_ids.push(id.clone());
            }
            Ok(None) => {}
            Err(err) => {
                warn!(
                    model_id = %id,
                    pid = managed.pid,
                    error = %err,
                    "failed to poll managed process status; removing from active map"
                );
                exited_ids.push(id.clone());
            }
        }
    }
    for id in exited_ids {
        map.remove(&id);
    }
}

#[allow(clippy::disallowed_methods)]
fn terminate_child(
    child: &mut Child,
    pid: u32,
    stop_timeout: Duration,
    model_id: &str,
) -> Result<(), DomainError> {
    if let Ok(Some(_)) = child.try_wait() {
        return Ok(());
    }

    #[cfg(unix)]
    {
        debug!(model_id, pid, "sending SIGTERM to process group");
        send_signal_to_process_group(pid, libc::SIGTERM)?;

        let deadline = Instant::now() + stop_timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    info!(
                        model_id,
                        pid,
                        exit_status = %status,
                        "managed inference process stopped cleanly"
                    );
                    return Ok(());
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    thread::sleep(STOP_POLL_INTERVAL);
                }
                Err(err) => {
                    return Err(DomainError::Process(format!(
                        "failed while waiting for model `{model_id}` (pid {pid}) to exit: {err}"
                    )));
                }
            }
        }

        warn!(
            model_id,
            pid,
            timeout_secs = stop_timeout.as_secs(),
            "process did not exit after SIGTERM; escalating to SIGKILL"
        );
        send_signal_to_process_group(pid, libc::SIGKILL)?;
        let _ = child.kill();
        child.wait().map_err(|err| {
            DomainError::Process(format!(
                "failed to reap model `{model_id}` (pid {pid}) after SIGKILL: {err}"
            ))
        })?;
        Ok(())
    }

    #[cfg(not(unix))]
    {
        let _ = stop_timeout;
        child.kill().map_err(|err| {
            DomainError::Process(format!(
                "failed to kill model `{model_id}` (pid {pid}): {err}"
            ))
        })?;
        child.wait().map_err(|err| {
            DomainError::Process(format!(
                "failed to reap model `{model_id}` (pid {pid}): {err}"
            ))
        })?;
        Ok(())
    }
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn send_signal_to_process_group(pid: u32, signal: libc::c_int) -> Result<(), DomainError> {
    let pgid = libc::pid_t::try_from(pid).map_err(|_| {
        DomainError::Process(format!("process id {pid} does not fit in libc::pid_t"))
    })?;
    let rc = unsafe { libc::kill(-pgid, signal) };
    if rc == 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::ESRCH) {
        return Ok(());
    }
    Err(DomainError::Process(format!(
        "failed to send signal {signal} to process group -{pgid}: {err}"
    )))
}
