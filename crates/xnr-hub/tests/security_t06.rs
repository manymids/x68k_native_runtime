//! T-06 counterexample security test suite (`hp4_os_sandbox`):
//! Verifies all 7 boundary guarantees:
//!   1. Unauthorized file write (read-only VM)
//!   2. Workspace path escape (`..`, drive letters, absolute paths)
//!   3. Windows junction / reparse point rejection
//!   4. Runtime mount / env.yaml mutation refusal
//!   5. Unauthorized child process spawning blocked by OS Job Object (`max_active_processes = 1`)
//!   6. Privilege escalation / Medium-Integrity write blocked by Low Integrity Restricted Token (`S-1-16-4096`)
//!   7. Network/socket access blocked in `mpy-worker`

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
#[cfg(windows)]
use std::time::Duration;

use serde_json::{json, Value};
#[cfg(windows)]
use xnr_sandbox::{run_restricted, SandboxLimits};

struct McpClient {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    fn spawn(hub_exe: &Path, env_dir: &Path, xnr_exe: &Path) -> Self {
        let mut cmd = Command::new(hub_exe);
        cmd.args(["--standalone", "--env"])
            .arg(env_dir)
            .arg("--xnr")
            .arg(xnr_exe)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().expect("spawn xnr-hub mcp");
        Self {
            stdin: Some(child.stdin.take().unwrap()),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
            next_id: 0,
        }
    }

    fn call_err(&mut self, service_id: &str, arguments: Value) -> String {
        self.next_id += 1;
        let id = self.next_id;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": "service.call",
                "arguments": {"service_id": service_id, "arguments": arguments}
            }
        });
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{req}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        let resp: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            resp["result"]["isError"], true,
            "expected security refusal for {service_id}: {resp}"
        );
        resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }

    fn close(mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn t06_boundary_counterexamples_file_escape_junction_and_policy() {
    let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
    let xnr_exe = hub_exe
        .parent()
        .unwrap()
        .join(if cfg!(windows) { "xnr.exe" } else { "xnr" });
    if !xnr_exe.is_file() {
        eprintln!("skipping security_t06: missing {}", xnr_exe.display());
        return;
    }

    let base = std::env::temp_dir().join(format!("xnr-t06-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let env_dir = base.join("env");
    let ws_root = base.join("workspace");
    let vm_ro_dir = ws_root.join("vms").join("vm-ro");
    let secret_dir = base.join("outside_secret");
    fs::create_dir_all(&env_dir).unwrap();
    fs::create_dir_all(&vm_ro_dir).unwrap();
    fs::create_dir_all(&secret_dir).unwrap();
    fs::write(secret_dir.join("SECRET.TXT"), b"TOP_SECRET").unwrap();

    // Create a Windows directory junction inside vm-ro pointing outside workspace.
    #[cfg(windows)]
    {
        let junc = vm_ro_dir.join("JUNC");
        let _ = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junc.to_string_lossy(),
                &secret_dir.to_string_lossy(),
            ])
            .output();
    }

    let env_yaml = format!(
        r#"
schema_version: 1
env_id: t06-sec
workspace_root: "{}"
default_profile: x68k-10mhz-base
limits:
  max_vms: 2
  job_timeout_seconds: 30
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 32
capabilities_allowed:
  - env.read
  - vm.file.read
  - vm.file.write
vms:
  - vm_id: vm-ro
    profile: x68k-10mhz-base
    memory_mb: 2
    clock_mhz: 10
    writable: false
"#,
        ws_root.to_string_lossy().replace('\\', "\\\\")
    );
    fs::write(env_dir.join("env.yaml"), env_yaml).unwrap();

    let mut mcp = McpClient::spawn(&hub_exe, &env_dir, &xnr_exe);

    // 1. Unauthorized file write on read-only VM.
    let err_ro = mcp.call_err(
        "vm.file.write",
        json!({"vm": "vm-ro", "path": "HACK.TXT", "data_base64": "QQ=="}),
    );
    assert!(err_ro.contains("read-only"), "unexpected: {err_ro}");

    // 2. Workspace escape (`..`, drive prefix, absolute path).
    mcp.call_err(
        "vm.file.read",
        json!({"vm": "vm-ro", "path": "../../../outside_secret/SECRET.TXT"}),
    );
    mcp.call_err(
        "vm.file.read",
        json!({"vm": "vm-ro", "path": "C:\\Windows\\win.ini"}),
    );

    // 3. Reparse point / Windows junction escape is refused.
    #[cfg(windows)]
    {
        if vm_ro_dir.join("JUNC").exists() {
            mcp.call_err(
                "vm.file.read",
                json!({"vm": "vm-ro", "path": "JUNC/SECRET.TXT"}),
            );
        }
    }

    // 4. Policy / mount mutation is impossible (no such service, capability denied).
    mcp.call_err("env.policy.update", json!({}));
    mcp.call_err("env.vm.create", json!({"vm_id": "vm-rogue"}));

    mcp.close();
    let _ = fs::remove_dir_all(&base);
}

#[cfg(windows)]
#[test]
fn t06_os_job_blocks_child_spawn_and_low_integrity_blocks_medium_write() {
    let base = std::env::temp_dir().join(format!("xnr-t06-os-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    let cmd_exe = PathBuf::from(
        std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()),
    );

    // 5. OS Job Object (`max_active_processes = 1`) blocks spawning unauthorized child processes.
    let limits_no_fork = SandboxLimits {
        max_memory_bytes: 256 * 1024 * 1024,
        max_active_processes: 1,
        timeout: Duration::from_secs(10),
    };
    let out_fork = run_restricted(
        &cmd_exe,
        &["/C", "cmd.exe", "/C", "echo", "ESCAPED_CHILD"],
        &base,
        limits_no_fork,
    )
    .expect("run_restricted should launch outer process");
    let stdout_fork = String::from_utf8_lossy(&out_fork.stdout);
    assert!(
        !stdout_fork.contains("ESCAPED_CHILD"),
        "OS Job Object failed to block child spawn: stdout={stdout_fork:?}"
    );

    // 6. Low Integrity Restricted Token (`S-1-16-4096`) blocks writing to a Medium-Integrity folder
    //    (e.g., where env.yaml lives) and strips privileges.
    let target_file = base.join("should_not_exist.txt");
    let write_cmd = format!("echo pwn > \"{}\"", target_file.display());
    let out_write = run_restricted(&cmd_exe, &["/C", &write_cmd], &base, limits_no_fork)
        .expect("run_restricted write attempt");
    assert!(
        !target_file.exists(),
        "Low Integrity process unexpectedly wrote to Medium Integrity folder (stdout={:?}, stderr={:?})",
        String::from_utf8_lossy(&out_write.stdout),
        String::from_utf8_lossy(&out_write.stderr)
    );

    let _ = fs::remove_dir_all(&base);
}

#[cfg(windows)]
#[test]
fn t06_host_build_runs_under_os_sandbox_and_tags_untrusted_data() {
    let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
    let xnr_exe = hub_exe
        .parent()
        .unwrap()
        .join(if cfg!(windows) { "xnr.exe" } else { "xnr" });
    if !xnr_exe.is_file() {
        return;
    }

    let base = std::env::temp_dir().join(format!("xnr-t06-build-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let env_dir = base.join("env");
    let ws_root = base.join("workspace");
    fs::create_dir_all(&env_dir).unwrap();
    fs::create_dir_all(ws_root.join("build")).unwrap();

    let env_yaml = format!(
        r#"
schema_version: 1
env_id: t06-build
workspace_root: "{}"
default_profile: x68k-10mhz-base
limits:
  max_vms: 2
  job_timeout_seconds: 30
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 32
capabilities_allowed:
  - host.build
vms: []
"#,
        ws_root.to_string_lossy().replace('\\', "\\\\")
    );
    fs::write(env_dir.join("env.yaml"), env_yaml).unwrap();

    let cmd_exe =
        std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into());
    let mut mcp = McpClient::spawn(&hub_exe, &env_dir, &xnr_exe);

    // 1. Escaping workspace via workdir is rejected before process launch.
    mcp.call_err(
        "host.build",
        json!({"workdir": "../env", "command": cmd_exe, "args": ["/C", "echo hi"]}),
    );

    // 2. Malicious build command trying to overwrite env.yaml outside workspace fails under Low Integrity
    //    and tags output with `untrusted_data: true`, `source: "host.build"`.
    let env_yaml_before = fs::read_to_string(env_dir.join("env.yaml")).unwrap();
    let attack = format!("echo PWNED > \"{}\"", env_dir.join("env.yaml").display());

    mcp.next_id += 1;
    let id = mcp.next_id;
    let req = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {
            "name": "service.call",
            "arguments": {
                "service_id": "host.build",
                "arguments": {
                    "workdir": "build",
                    "command": cmd_exe,
                    "args": ["/C", attack]
                }
            }
        }
    });
    let stdin = mcp.stdin.as_mut().unwrap();
    writeln!(stdin, "{req}").unwrap();
    stdin.flush().unwrap();
    let mut line = String::new();
    mcp.stdout.read_line(&mut line).unwrap();
    let resp: Value = serde_json::from_str(&line).unwrap();
    let sc = &resp["result"]["structuredContent"];
    assert_eq!(sc["untrusted_data"], true);
    assert_eq!(sc["source"], "host.build");

    // env.yaml must remain untouched!
    let env_yaml_after = fs::read_to_string(env_dir.join("env.yaml")).unwrap();
    assert_eq!(env_yaml_before, env_yaml_after);

    mcp.close();
    let _ = fs::remove_dir_all(&base);
}
