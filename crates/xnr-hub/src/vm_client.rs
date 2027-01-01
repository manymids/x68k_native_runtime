//! Client managing one child process behind a VM over JSON-RPC 2.0 stdio: an
//! `xnr worker`, or an ARCL v0.6 MCP server ([`crate::arcl`]), which is told
//! the same methods as a worker and answers as one would.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use xnr_platform::{VmBackend, VmSpec};

use crate::arcl::Arcl;
use xnr_sandbox::{SandboxJob, SandboxLimits};

/// The longest that a worker may be silent while it works on a request. The hub
/// asks for slices of some hundredths of a second.
const SILENCE: Duration = Duration::from_secs(5);
/// The same for what takes longer: to start, load or save.
const LONG_SILENCE: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(100);

/// Why there is no result.
#[derive(Debug)]
pub enum CallError {
    /// The worker said no. It is as it was.
    Refused(String),
    /// The worker is of no use any more.
    Lost(String),
}

/// The drives of a machine, and what is for them on the command line.
#[derive(Clone)]
pub struct Drives {
    /// A folder or a disk image.
    pub a: PathBuf,
    pub writable: bool,
    /// The other ones, each as `--mount` takes it.
    pub mounts: Vec<OsString>,
    pub font: Option<PathBuf>,
}

/// A line of the worker, and the bytes that it says to come after it.
struct Line {
    text: String,
    body: Vec<u8>,
}

/// No picture is larger.
const MOST_BYTES: u64 = 16 << 20;

/// The next line, or `None` at the end or when it makes no sense. Only a
/// worker sends bytes after a line.
fn read_line(from: &mut impl BufRead, bodies: bool) -> Option<Line> {
    let mut text = String::new();
    if from.read_line(&mut text).ok()? == 0 {
        return None;
    }
    let mut body = Vec::new();
    // Hardly any answer has bytes after it, so not each is read twice.
    if bodies && text.contains("\"body_bytes\"") {
        let answer: Value = serde_json::from_str(&text).unwrap_or_default();
        let length = answer["result"]["body_bytes"].as_u64().unwrap_or(0);
        if length > MOST_BYTES {
            return None;
        }
        body.resize(length as usize, 0);
        from.read_exact(&mut body).ok()?;
    }
    Some(Line { text, body })
}

pub struct VmClient {
    _job: SandboxJob,
    child: Child,
    /// `None` once it was told to end.
    stdin: Option<ChildStdin>,
    lines: Receiver<Line>,
    /// What came after the line of the last answer.
    body: Vec<u8>,
    next_id: u64,
    silence: Duration,
    /// Set when the child is an ARCL server, which the methods of a worker are
    /// translated for.
    arcl: Option<Box<Arcl>>,
}

/// What a JSON-RPC request came to: its `result`, or its `error` (code, message).
pub type Rpc = Result<Value, (i64, String)>;

impl VmClient {
    pub fn spawn(
        xnr_exe: &Path,
        spec: &VmSpec,
        drives: &Drives,
        out_dir: &Path,
        call_seconds: u64,
        log: File,
    ) -> Result<Self, String> {
        fs::create_dir_all(out_dir).map_err(|e| format!("create vm out_dir: {e}"))?;

        let memory = spec
            .memory_mb
            .unwrap_or_else(|| spec.profile.default_memory_mb());
        let clock = spec
            .clock_mhz
            .unwrap_or_else(|| spec.profile.default_clock_mhz());

        let mut cmd = Command::new(xnr_exe);
        cmd.arg("worker")
            .args(["--vm-id", spec.vm_id.as_str()])
            .arg("--drive")
            .arg(&drives.a)
            .arg("--out")
            .arg(out_dir)
            .args(["--memory", &memory.to_string()])
            .args(["--clock", &clock.to_string()])
            .args(["--call-seconds", &call_seconds.to_string()]);
        if drives.writable {
            cmd.arg("--writable");
        }
        for mount in &drives.mounts {
            cmd.arg("--mount").arg(mount);
        }
        if let Some(font) = &drives.font {
            cmd.arg("--cgrom").arg(font);
        }
        if let Some(software) = &spec.software {
            if let Some(path) = &software.path {
                cmd.args(["--path", path]);
            }
            for line in &software.before {
                cmd.args(["--before", line]);
            }
            for device in &software.devices {
                cmd.args(["--device", device]);
            }
            cmd.args(&software.machine);
        }
        if spec.profile.allows_xnrsvc() {
            cmd.arg("--xnrsvc");
            cmd.arg("--ext-drives");
        }

        // Straight to a file: a pipe that nobody reads stops who writes to it.
        cmd.stderr(Stdio::from(log));
        Self::start(cmd, SILENCE, true)
            .map_err(|e| format!("failed to start {}: {e}", xnr_exe.display()))
    }

    /// Starts the ARCL server of a VM whose backend is `arcl`, and greets it.
    /// `work` is the VM's work folder, `out` its folder of snapshots.
    pub fn spawn_arcl(
        spec: &VmSpec,
        backend: &VmBackend,
        work: &Path,
        out: &Path,
        call_seconds: u64,
        log: File,
    ) -> Result<Self, String> {
        fs::create_dir_all(out).map_err(|e| format!("create vm out_dir: {e}"))?;
        fs::create_dir_all(work).map_err(|e| format!("create vm work_dir: {e}"))?;
        let fill = |text: &str| {
            text.replace("{work}", &work.to_string_lossy())
                .replace("{out}", &out.to_string_lossy())
                .replace("{vm}", spec.vm_id.as_str())
        };
        let (program, args) = backend
            .command
            .split_first()
            .ok_or("the arcl backend has no command")?;
        let cwd = match &backend.cwd {
            Some(cwd) => work.join(fill(cwd)),
            None => work.to_path_buf(),
        };
        let mut cmd = Command::new(fill(program));
        cmd.args(args.iter().map(|arg| fill(arg))).current_dir(&cwd);
        for (name, value) in &backend.env {
            cmd.env(name, fill(value));
        }
        cmd.stderr(Stdio::from(log));
        let mut client = Self::start(cmd, SILENCE, false)
            .map_err(|e| format!("failed to start the ARCL server `{program}`: {e}"))?;
        let arcl = Arcl::connect(&mut client, spec, out, call_seconds).map_err(|e| match e {
            CallError::Refused(why) | CallError::Lost(why) => {
                format!("the ARCL server `{program}` of vm `{}`: {why}", spec.vm_id)
            }
        })?;
        client.arcl = Some(Box::new(arcl));
        Ok(client)
    }

    /// Whether the child is an ARCL server.
    pub fn is_arcl(&self) -> bool {
        self.arcl.is_some()
    }

    fn start(mut cmd: Command, silence: Duration, bodies: bool) -> Result<Self, String> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let job = SandboxJob::new(SandboxLimits {
            max_memory_bytes: 512 * 1024 * 1024,
            max_active_processes: 1,
            ..SandboxLimits::default()
        })
        .map_err(|e| format!("create sandbox job: {e}"))?;
        if let Err(e) = job.assign(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("assign worker to sandbox job: {e}"));
        }
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "missing worker stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "missing worker stdout".to_string())?;
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            while let Some(line) = read_line(&mut stdout, bodies) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });

        Ok(Self {
            _job: job,
            child,
            stdin: Some(stdin),
            lines,
            body: Vec::new(),
            next_id: 0,
            silence,
            arcl: None,
        })
    }

    fn send(&mut self, message: &Value) -> Result<(), CallError> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| CallError::Lost("the worker was told to end".into()))?;
        writeln!(stdin, "{message}")
            .and_then(|()| stdin.flush())
            .map_err(|e| CallError::Lost(format!("the worker takes no requests: {e}")))
    }

    /// A JSON-RPC notification, which gets no answer.
    pub(crate) fn notify(&mut self, method: &str, params: Value) -> Result<(), CallError> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// A JSON-RPC request and its answer. Lines of the child that answer
    /// nothing of this (its notifications, late answers) are passed over.
    pub(crate) fn request(
        &mut self,
        method: &str,
        params: Value,
        silence: Duration,
    ) -> Result<Rpc, CallError> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            let line = self.line(silence)?;
            let Ok(answer) = serde_json::from_str::<Value>(&line.text) else {
                return Err(CallError::Lost(
                    "the server sent a line that is no JSON".into(),
                ));
            };
            if answer["id"] != json!(id) {
                continue;
            }
            if let Some(error) = answer.get("error").filter(|error| !error.is_null()) {
                let code = error["code"].as_i64().unwrap_or(0);
                let message = error["message"].as_str().unwrap_or("error").to_string();
                return Ok(Err((code, message)));
            }
            return Ok(Ok(answer["result"].clone()));
        }
    }

    /// What is to come after the answer, as a worker sends it.
    pub(crate) fn set_body(&mut self, body: Vec<u8>) {
        self.body = body;
    }

    fn line(&mut self, silence: Duration) -> Result<Line, CallError> {
        // By ticks, not by the clock: while the computer sleeps the worker does too.
        for _ in 0..silence.as_millis().div_ceil(TICK.as_millis()) {
            match self.lines.recv_timeout(TICK) {
                Ok(line) => return Ok(line),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(CallError::Lost("the worker ended unexpectedly".into()))
                }
            }
        }
        Err(CallError::Lost("the worker does not answer".into()))
    }

    /// Sends a JSON-RPC request to `xnr worker` and services any nested
    /// `xnrsvc.call` callbacks originated by a guest writing to `XNRSVC`.
    pub fn call_with_xnrsvc<F>(
        &mut self,
        method: &str,
        params: Value,
        mut on_xnrsvc: F,
    ) -> Result<Value, CallError>
    where
        F: FnMut(&str, Value) -> Result<Value, String>,
    {
        if let Some(mut arcl) = self.arcl.take() {
            self.body.clear();
            let result = arcl.call(self, method, params);
            self.arcl = Some(arcl);
            return result;
        }
        if method == "vm.arcl.call" {
            return Err(CallError::Refused(
                "vm.arcl.call is for VMs whose backend is arcl; this one is an xnr worker".into(),
            ));
        }
        self.next_id += 1;
        let id = self.next_id;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.send(&req)?;
        let silence = match method {
            "vm.app.run" | "vm.state.save" | "vm.state.load" | "vm.file.read" | "vm.file.write"
            | "worker.state" | "worker.resume" => self.silence.max(LONG_SILENCE),
            _ => self.silence,
        };
        loop {
            let line = self.line(silence)?;
            self.body = line.body;
            let resp: Value = serde_json::from_str(&line.text)
                .map_err(|e| CallError::Lost(format!("the worker sent no JSON: {e}")))?;
            if resp.get("method").and_then(Value::as_str) == Some("xnrsvc.call") {
                let cb_id = resp["id"].clone();
                let p = &resp["params"];
                let sid = p["service_id"].as_str().unwrap_or_default();
                let args = p.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let reply = match on_xnrsvc(sid, args) {
                    Ok(res) => json!({"jsonrpc": "2.0", "id": cb_id, "result": res}),
                    Err(err_msg) => json!({
                        "jsonrpc": "2.0",
                        "id": cb_id,
                        "error": {"code": -32000, "message": err_msg},
                    }),
                };
                self.send(&reply)?;
                continue;
            }
            if let Some(err) = resp.get("error").filter(|v| !v.is_null()) {
                let msg = err["message"]
                    .as_str()
                    .unwrap_or("worker returned error")
                    .to_string();
                return Err(CallError::Refused(msg));
            }
            return Ok(resp["result"].clone());
        }
    }

    pub fn take_body(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.body)
    }

    pub fn shutdown(mut self) {
        if self.arcl.is_some() {
            // An ARCL server ends at the end of its input (ARCL 12.13).
            drop(self.stdin.take());
            for _ in 0..10 {
                if !matches!(self.child.try_wait(), Ok(None)) {
                    return;
                }
                thread::sleep(TICK);
            }
            return;
        }
        // It ends by itself at the end of its input, but must not take long.
        let bye = json!({"jsonrpc": "2.0", "id": 0, "method": "worker.shutdown", "params": {}});
        if self.send(&bye).is_ok() {
            let _ = self.lines.recv_timeout(Duration::from_secs(1));
        }
    }
}

impl Drop for VmClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn default_xnr_exe() -> PathBuf {
    if let Some(env_path) = std::env::var_os("XNR_EXE") {
        return PathBuf::from(env_path);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(if cfg!(windows) { "xnr.exe" } else { "xnr" });
            if sibling.is_file() {
                return sibling;
            }
        }
    }
    PathBuf::from(if cfg!(windows) { "xnr.exe" } else { "xnr" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_that_does_not_answer_is_given_up() {
        // Reads all of its input before it says anything.
        let mut silent = if cfg!(windows) {
            let mut findstr = Command::new("findstr");
            findstr.arg("NOTHING-HAS-THIS");
            findstr
        } else {
            let mut cat = Command::new("sh");
            cat.args(["-c", "cat >/dev/null"]);
            cat
        };
        silent.stderr(Stdio::null());
        let mut client = VmClient::start(silent, Duration::from_millis(300), true).unwrap();
        let began = std::time::Instant::now();
        let result = client.call_with_xnrsvc("worker.ping", json!({}), |_, _| Ok(json!({})));
        assert!(matches!(result, Err(CallError::Lost(why)) if why.contains("does not answer")));
        assert!(began.elapsed() < Duration::from_secs(3));
    }
}
