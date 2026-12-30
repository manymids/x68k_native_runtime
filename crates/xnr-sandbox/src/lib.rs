//! OS-level child process isolation for `xnr-hub` (`hp4_os_sandbox`, T-06).
//!
//! All Win32 FFI is confined to `windows.rs` so the rest of the workspace
//! remains 100% `unsafe_code = "forbid"`.

#[cfg(windows)]
mod windows;

use std::ffi::OsStr;
use std::fmt;
use std::fs::File;
use std::path::Path;
use std::process::{Child, Output};
use std::time::Duration;

/// Resource and process-creation limits enforced by the OS Job Object.
#[derive(Debug, Clone, Copy)]
pub struct SandboxLimits {
    /// Maximum virtual/commit memory per process in bytes (0 = unlimited).
    pub max_memory_bytes: usize,
    /// Maximum active processes inside the job (e.g. `1` blocks spawning any
    /// unauthorized child process at the OS kernel level).
    pub max_active_processes: u32,
    /// Wall-clock timeout for one-shot restricted execution.
    pub timeout: Duration,
}

impl Default for SandboxLimits {
    fn default() -> Self {
        Self {
            max_memory_bytes: 512 * 1024 * 1024,
            max_active_processes: 1,
            timeout: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxError(pub String);

impl fmt::Display for SandboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SandboxError {}

/// Handle to an OS Job Object configured with `KILL_ON_JOB_CLOSE`, UI
/// restrictions, memory cap, and active-process cap. Dropping the handle
/// terminates all processes assigned to it.
pub struct SandboxJob {
    #[cfg(windows)]
    inner: windows::WinJob,
}

impl SandboxJob {
    pub fn new(limits: SandboxLimits) -> Result<Self, SandboxError> {
        #[cfg(windows)]
        {
            Ok(Self {
                inner: windows::WinJob::create(limits)?,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = limits;
            Ok(Self {})
        }
    }

    /// Assigns an existing child process to this Job Object.
    pub fn assign(&self, child: &Child) -> Result<(), SandboxError> {
        #[cfg(windows)]
        {
            self.inner.assign_child(child)
        }
        #[cfg(not(windows))]
        {
            let _ = child;
            Ok(())
        }
    }
}

/// A process that goes on when the one that started it is over.
pub struct Detached {
    #[cfg(windows)]
    inner: windows::WinDetached,
    #[cfg(not(windows))]
    inner: std::sync::Mutex<Child>,
}

impl Detached {
    /// Whether it still ends together with the program around this process,
    /// because that forbids its processes to leave its Job Object.
    pub fn tied(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.tied
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// `None` while it runs.
    pub fn exit_code(&self) -> Option<u32> {
        #[cfg(windows)]
        {
            self.inner.exit_code()
        }
        #[cfg(not(windows))]
        {
            let mut child = self.inner.lock().ok()?;
            let status = child.try_wait().ok()??;
            Some(status.code().map_or(1, |code| code as u32))
        }
    }
}

/// Starts a process that has no window and nothing of this one: no pipe that
/// somebody waits on for its end, and no Job Object if that lets it go.
pub fn spawn_detached(
    executable: &Path,
    args: &[&OsStr],
    cwd: &Path,
) -> Result<Detached, SandboxError> {
    #[cfg(windows)]
    {
        windows::spawn_detached(executable, args, cwd).map(|inner| Detached { inner })
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        Command::new(executable)
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map(|child| Detached {
                inner: std::sync::Mutex::new(child),
            })
            .map_err(|e| SandboxError(e.to_string()))
    }
}

/// Makes a new file that a process of [`run_restricted`] cannot read, although it
/// belongs to the same user.
pub fn create_private(path: &Path) -> Result<File, SandboxError> {
    #[cfg(windows)]
    {
        windows::create_private(path)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| SandboxError(e.to_string()))
    }
}

/// Runs a one-shot command inside a Windows Restricted Token (`DISABLE_MAX_PRIVILEGE`),
/// Low Integrity Level (`S-1-16-4096`), and Job Object (`KILL_ON_JOB_CLOSE`,
/// `max_memory_bytes`, `max_active_processes`), capturing stdout and stderr.
pub fn run_restricted(
    executable: &Path,
    args: &[&str],
    cwd: &Path,
    limits: SandboxLimits,
) -> Result<Output, SandboxError> {
    #[cfg(windows)]
    {
        windows::run_restricted_process(executable, args, cwd, limits)
    }
    #[cfg(not(windows))]
    {
        let _ = (executable, args, cwd, limits);
        Err(SandboxError(
            "OS-level restricted token sandbox is only implemented on Windows".into(),
        ))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn a_restricted_process_cannot_read_a_private_file() {
        let dir = std::env::temp_dir().join(format!("xnr-private-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (open, private) = (dir.join("open.txt"), dir.join("private.txt"));
        std::fs::write(&open, "for all").unwrap();
        let _ = std::fs::remove_file(&private);
        create_private(&private)
            .unwrap()
            .write_all(b"secret")
            .unwrap();
        assert_eq!(std::fs::read_to_string(&private).unwrap(), "secret");

        let cmd = std::env::var("ComSpec").unwrap();
        let read = |name: &str| {
            let args = ["/d", "/c", "type", name];
            let out = run_restricted(Path::new(&cmd), &args, &dir, SandboxLimits::default());
            String::from_utf8_lossy(&out.unwrap().stdout).into_owned()
        };
        assert_eq!(read("open.txt"), "for all");
        assert_eq!(read("private.txt"), "");
        // It keeps that under another name.
        std::fs::rename(&private, dir.join("moved.txt")).unwrap();
        assert_eq!(read("moved.txt"), "");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
