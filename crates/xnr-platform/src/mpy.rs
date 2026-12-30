//! Supervisor for the out-of-process restricted MicroPython runner
//! (`mpy-worker`, `hp1_mpy`).
//!
//! Enforces:
//! - Out-of-process isolation (keeps `xnr-platform` 100% `unsafe_code = "forbid"`).
//! - Fresh global namespace per macro call (handled by `tools/mpy/worker_runner.py`).
//! - Hard real-time timeout enforcement: on timeout or crash, kills the worker
//!   process and automatically respawns a clean replacement (T-10, T-13).

use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct MpyConfig {
    pub executable: PathBuf,
    pub runner_script: PathBuf,
    pub default_timeout: Duration,
}

impl MpyConfig {
    pub fn from_repo_root(root: &Path) -> Self {
        let executable = std::env::var_os("XNR_MPY_EXE")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("target").join("mpy").join("mpy-worker.exe"));
        let runner_script = root.join("tools").join("mpy").join("worker_runner.py");
        Self {
            executable,
            runner_script,
            default_timeout: Duration::from_secs(15),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MacroOutput {
    pub result: Value,
    pub logs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MpyError {
    SpawnFailed(String),
    Io(String),
    Timeout { timeout_ms: u64, restarted: bool },
    WorkerCrashed { restarted: bool },
    Cancelled,
    MacroRuntime(String),
    Protocol(String),
}

impl fmt::Display for MpyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SpawnFailed(msg) => write!(f, "failed to spawn mpy-worker: {msg}"),
            Self::Io(msg) => write!(f, "mpy-worker I/O error: {msg}"),
            Self::Timeout {
                timeout_ms,
                restarted,
            } => write!(
                f,
                "mpy-worker timed out after {timeout_ms} ms (restarted={restarted})"
            ),
            Self::WorkerCrashed { restarted } => {
                write!(f, "mpy-worker exited unexpectedly (restarted={restarted})")
            }
            Self::Cancelled => write!(f, "macro was cancelled"),
            Self::MacroRuntime(msg) => write!(f, "macro error: {msg}"),
            Self::Protocol(msg) => write!(f, "mpy-worker protocol error: {msg}"),
        }
    }
}

impl std::error::Error for MpyError {}

/// How long a macro may take.
pub struct MacroLimits<'a> {
    /// For the macro itself, without the time that it waits for services.
    pub own_time: Duration,
    /// For all of it.
    pub whole_time: Duration,
    /// Looked at while the macro runs. When it says yes the worker is killed.
    pub cancelled: &'a dyn Fn() -> bool,
}

struct LiveWorker {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Result<String, String>>,
}

impl LiveWorker {
    fn spawn(cfg: &MpyConfig) -> Result<Self, MpyError> {
        let mut cmd = Command::new(&cfg.executable);
        cmd.arg(&cfg.runner_script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Nobody reads it, and a full pipe would stop the worker.
            .stderr(Stdio::null());
        let mut child = cmd
            .spawn()
            .map_err(|e| MpyError::SpawnFailed(format!("{}: {e}", cfg.executable.display())))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| MpyError::SpawnFailed("missing stdin pipe".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| MpyError::SpawnFailed("missing stdout pipe".into()))?;

        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        if tx.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        break;
                    }
                }
            }
        });

        Ok(Self {
            child,
            stdin,
            lines: rx,
        })
    }

    fn send(&mut self, value: &Value) -> Result<(), MpyError> {
        let line = value.to_string();
        self.stdin
            .write_all(line.as_bytes())
            .and_then(|()| self.stdin.write_all(b"\n"))
            .and_then(|()| self.stdin.flush())
            .map_err(|e| MpyError::Io(e.to_string()))
    }

    fn kill_and_reap(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Manages a single `mpy-worker` child process with automatic kill-and-restart
/// on timeout or unexpected crash.
pub struct MpySupervisor {
    cfg: MpyConfig,
    worker: Option<LiveWorker>,
    next_id: u64,
    restart_count: u64,
}

impl MpySupervisor {
    pub fn spawn(cfg: MpyConfig) -> Result<Self, MpyError> {
        let worker = LiveWorker::spawn(&cfg)?;
        Ok(Self {
            cfg,
            worker: Some(worker),
            next_id: 0,
            restart_count: 0,
        })
    }

    pub fn restart_count(&self) -> u64 {
        self.restart_count
    }

    fn ensure_worker(&mut self) -> Result<&mut LiveWorker, MpyError> {
        if self.worker.is_none() {
            self.worker = Some(LiveWorker::spawn(&self.cfg)?);
        }
        Ok(self.worker.as_mut().expect("worker present"))
    }

    fn kill_and_respawn(&mut self) -> bool {
        if let Some(old) = self.worker.take() {
            old.kill_and_reap();
        }
        match LiveWorker::spawn(&self.cfg) {
            Ok(fresh) => {
                self.worker = Some(fresh);
                self.restart_count += 1;
                true
            }
            Err(_) => false,
        }
    }

    pub fn ping(&mut self, timeout: Duration) -> Result<(), MpyError> {
        self.next_id += 1;
        let id = self.next_id;
        let req = json!({"jsonrpc": "2.0", "id": id, "method": "worker.ping", "params": {}});
        self.ensure_worker()?.send(&req)?;
        let deadline = Instant::now() + timeout;
        let line = self.recv_until(deadline, timeout)?;
        let msg: Value = serde_json::from_str(&line)
            .map_err(|e| MpyError::Protocol(format!("invalid JSON: {e}")))?;
        if msg["id"] == json!(id) && msg["result"]["ok"] == Value::Bool(true) {
            Ok(())
        } else {
            Err(MpyError::Protocol(format!("unexpected ping reply: {msg}")))
        }
    }

    /// Executes a MicroPython macro in a fresh global namespace, servicing any
    /// nested `xnr_service.call(...)` RPCs via `on_service_call`.
    pub fn execute<F>(
        &mut self,
        source: &str,
        entry: &str,
        args: Value,
        timeout: Duration,
        on_service_call: F,
    ) -> Result<MacroOutput, MpyError>
    where
        F: FnMut(&str, Value) -> Result<Value, String>,
    {
        let limits = MacroLimits {
            own_time: timeout,
            whole_time: Duration::MAX,
            cancelled: &|| false,
        };
        self.execute_within(source, entry, args, limits, on_service_call)
    }

    /// As [`Self::execute`], with a limit for everything together and a way to
    /// end it from outside.
    pub fn execute_within<F>(
        &mut self,
        source: &str,
        entry: &str,
        args: Value,
        limits: MacroLimits<'_>,
        mut on_service_call: F,
    ) -> Result<MacroOutput, MpyError>
    where
        F: FnMut(&str, Value) -> Result<Value, String>,
    {
        let began = Instant::now();
        self.next_id += 1;
        let req_id = self.next_id;
        let req = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": "macro.exec",
            "params": {
                "source": source,
                "entry": entry,
                "args": args,
            }
        });
        if self.ensure_worker()?.send(&req).is_err() {
            let restarted = self.kill_and_respawn();
            return Err(MpyError::WorkerCrashed { restarted });
        }

        let mut own_left = limits.own_time;
        loop {
            let whole_left = limits.whole_time.saturating_sub(began.elapsed());
            let asked = Instant::now();
            let line = self.recv_macro(own_left.min(whole_left), &limits)?;
            own_left = own_left.saturating_sub(asked.elapsed());
            let msg: Value = serde_json::from_str(&line)
                .map_err(|e| MpyError::Protocol(format!("invalid JSON: {e}")))?;

            if msg.get("method").and_then(Value::as_str) == Some("service.call") {
                let cb_id = msg["id"].clone();
                let params = &msg["params"];
                let service_id = params["service_id"].as_str().unwrap_or_default();
                let arguments = params["arguments"].clone();
                let reply = match on_service_call(service_id, arguments) {
                    Ok(res) => json!({"jsonrpc": "2.0", "id": cb_id, "result": res}),
                    Err(err_msg) => json!({
                        "jsonrpc": "2.0",
                        "id": cb_id,
                        "error": {"code": -32000, "message": err_msg},
                    }),
                };
                if self.ensure_worker()?.send(&reply).is_err() {
                    let restarted = self.kill_and_respawn();
                    return Err(MpyError::WorkerCrashed { restarted });
                }
                continue;
            }

            if msg["id"] == json!(req_id) {
                if let Some(err) = msg.get("error").filter(|v| !v.is_null()) {
                    let text = err["message"]
                        .as_str()
                        .unwrap_or("macro execution failed")
                        .to_string();
                    return Err(MpyError::MacroRuntime(text));
                }
                let result_obj = &msg["result"];
                let logs = result_obj["logs"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                return Ok(MacroOutput {
                    result: result_obj["result"].clone(),
                    logs,
                });
            }
        }
    }

    /// The next line of a macro, unless it is cancelled before.
    fn recv_macro(&mut self, left: Duration, limits: &MacroLimits<'_>) -> Result<String, MpyError> {
        const LOOK: Duration = Duration::from_millis(50);
        let deadline = Instant::now() + left;
        loop {
            if (limits.cancelled)() {
                // The next macro gets a new worker.
                if let Some(old) = self.worker.take() {
                    old.kill_and_reap();
                }
                return Err(MpyError::Cancelled);
            }
            let now = Instant::now();
            if deadline.saturating_duration_since(now) <= LOOK {
                return self.recv_until(deadline, limits.own_time);
            }
            match self.ensure_worker()?.lines.recv_timeout(LOOK) {
                Ok(Ok(line)) => return Ok(line),
                Err(RecvTimeoutError::Timeout) => {}
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                    let restarted = self.kill_and_respawn();
                    return Err(MpyError::WorkerCrashed { restarted });
                }
            }
        }
    }

    fn recv_until(
        &mut self,
        deadline: Instant,
        total_timeout: Duration,
    ) -> Result<String, MpyError> {
        let now = Instant::now();
        let remaining = deadline.saturating_duration_since(now);
        let recv_result = {
            let worker = self.ensure_worker()?;
            worker.lines.recv_timeout(remaining)
        };
        match recv_result {
            Ok(Ok(line)) => Ok(line),
            Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                let restarted = self.kill_and_respawn();
                Err(MpyError::WorkerCrashed { restarted })
            }
            Err(RecvTimeoutError::Timeout) => {
                let restarted = self.kill_and_respawn();
                Err(MpyError::Timeout {
                    timeout_ms: total_timeout.as_millis() as u64,
                    restarted,
                })
            }
        }
    }

    pub fn shutdown(mut self) {
        if let Some(mut worker) = self.worker.take() {
            let _ = worker.send(&json!({
                "jsonrpc": "2.0",
                "id": 0,
                "method": "worker.shutdown",
                "params": {}
            }));
            worker.kill_and_reap();
        }
    }
}

impl Drop for MpySupervisor {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.kill_and_reap();
        }
    }
}
