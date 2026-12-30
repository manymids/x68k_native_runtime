//! Phase 2 multi-VM independence, snapshot branching clone (`keep!`), fault
//! isolation, and in-host message bus integration tests (`hp2_multi_vm`, T-02, T-03).

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

/// Minimal Human68k `.X` that prints "ALIVE\r\n" via DOS _PRINT and loops forever.
fn build_loop_x() -> Vec<u8> {
    let mut words: Vec<u16> = vec![
        0x487A, 0x0008, // pea +8(pc) -> word 5
        0xFF09, // _PRINT
        0x588F, // addq.l #4, sp
        0x60FE, // bra.s .
    ];
    let text = b"ALIVE\r\n\0";
    for pair in text.as_chunks::<2>().0 {
        words.push(u16::from_be_bytes([pair[0], pair[1]]));
    }
    let mut file = b"HU\0\0".to_vec();
    for long in [0u32, 0, words.len() as u32 * 2, 0, 0, 0, 0] {
        file.extend(long.to_be_bytes());
    }
    file.resize(64, 0);
    file.extend(words.iter().flat_map(|w| w.to_be_bytes()));
    file
}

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

    fn call_ok(&mut self, service_id: &str, arguments: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": "service.call",
                "arguments": {
                    "service_id": service_id,
                    "arguments": arguments
                }
            }
        });
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{req}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        let resp: Value = serde_json::from_str(&line).unwrap();
        assert!(resp["error"].is_null(), "{service_id} rpc error: {resp}");
        assert!(
            resp["result"]["isError"].is_null(),
            "{service_id} tool error: {resp}"
        );
        resp["result"]["structuredContent"].clone()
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
                "arguments": {
                    "service_id": service_id,
                    "arguments": arguments
                }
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
            "{service_id} should fail: {resp}"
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
fn multi_vm_isolation_snapshot_clone_and_bus() {
    let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
    let xnr_exe = hub_exe
        .parent()
        .unwrap()
        .join(if cfg!(windows) { "xnr.exe" } else { "xnr" });
    if !xnr_exe.is_file() {
        eprintln!("skipping multi_vm: missing {}", xnr_exe.display());
        return;
    }

    let base = std::env::temp_dir().join(format!("xnr-hub-multivm-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let env_dir = base.join("env");
    let ws_root = base.join("workspace");
    let vm_a_dir = ws_root.join("vms").join("vm-a");
    let vm_b_dir = ws_root.join("vms").join("vm-b");
    fs::create_dir_all(&env_dir).unwrap();
    fs::create_dir_all(&vm_a_dir).unwrap();
    fs::create_dir_all(&vm_b_dir).unwrap();
    fs::write(vm_a_dir.join("LOOP.X"), build_loop_x()).unwrap();
    fs::write(vm_b_dir.join("LOOP.X"), build_loop_x()).unwrap();

    let env_yaml = format!(
        r#"
schema_version: 1
env_id: phase2-multivm
workspace_root: "{}"
default_profile: x68k-10mhz-base
limits:
  max_vms: 4
  job_timeout_seconds: 30
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 2
capabilities_allowed:
  - env.*
  - vm.*
  - bus.*
  - job.*
vms:
  - vm_id: vm-a
    profile: x68k-10mhz-base
    memory_mb: 2
    clock_mhz: 10
    writable: true
  - vm_id: vm-b
    profile: x68k-10mhz-base
    memory_mb: 2
    clock_mhz: 10
    writable: true
"#,
        ws_root.to_string_lossy().replace('\\', "\\\\")
    );
    fs::write(env_dir.join("env.yaml"), env_yaml).unwrap();

    let mut mcp = McpClient::spawn(&hub_exe, &env_dir, &xnr_exe);

    // 1. Start vm-a and vm-b concurrently and verify isolated workspace folders (T-02).
    mcp.call_ok("env.vm.start", json!({"vm_id": "vm-a"}));
    mcp.call_ok("env.vm.start", json!({"vm_id": "vm-b"}));

    mcp.call_ok(
        "vm.file.write",
        json!({"vm": "vm-a", "path": "ONLY_A.TXT", "data_base64": "QQ=="}),
    );
    // vm-b must NOT see vm-a's file.
    mcp.call_err("vm.file.read", json!({"vm": "vm-b", "path": "ONLY_A.TXT"}));

    // 2. Run LOOP.X on vm-a, advance 4 frames, then branch-clone via keep! snapshot to vm-c.
    mcp.call_ok(
        "vm.app.run",
        json!({"vm": "vm-a", "path": "LOOP.X", "max_frames": 4}),
    );
    let cloned = mcp.call_ok(
        "env.vm.clone",
        json!({"source_vm": "vm-a", "target_vm": "vm-c", "mode": "snapshot"}),
    );
    assert_eq!(cloned["mode"], "snapshot");
    assert_eq!(cloned["running"], true);
    assert!(cloned["snapshot_bytes"].as_u64().unwrap() > 0);

    // vm-c inherited both the running state (console has ALIVE) and the disk file ONLY_A.TXT.
    let c_cons = mcp.call_ok("vm.console.read", json!({"vm": "vm-c"}));
    assert!(c_cons["text"].as_str().unwrap().contains("ALIVE"));
    let c_file = mcp.call_ok("vm.file.read", json!({"vm": "vm-c", "path": "ONLY_A.TXT"}));
    assert_eq!(c_file["data_base64"], "QQ==");

    // 3. Stop vm-a and verify vm-b & vm-c continue running unaffected (fault/stop isolation).
    mcp.call_ok("env.vm.stop", json!({"vm_id": "vm-a"}));
    let c_frames = mcp.call_ok("vm.run_frames", json!({"vm": "vm-c", "frames": 2}));
    assert_eq!(c_frames["frames_used"], 2);
    let b_run = mcp.call_ok(
        "vm.app.run",
        json!({"vm": "vm-b", "path": "LOOP.X", "max_frames": 2}),
    );
    assert!(b_run["console"].as_str().unwrap().contains("ALIVE"));

    // 4. Stopped clone of vm-a -> vm-d.
    let d_clone = mcp.call_ok(
        "env.vm.clone",
        json!({"source_vm": "vm-a", "target_vm": "vm-d", "mode": "stopped"}),
    );
    assert_eq!(d_clone["mode"], "stopped");
    assert_eq!(d_clone["running"], false);

    // 5. In-host bounded message bus (max_bus_messages = 2).
    mcp.call_ok(
        "bus.publish",
        json!({"topic": "stage1", "from_vm": "vm-a", "vm_virtual_cycles": 1000, "payload": {"n": 1}}),
    );
    mcp.call_ok(
        "bus.publish",
        json!({"topic": "stage1", "from_vm": "vm-b", "vm_virtual_cycles": 2000, "payload": {"n": 2}}),
    );
    // 3rd publish exceeds max_bus_messages = 2 and must be rejected.
    let full_err = mcp.call_err(
        "bus.publish",
        json!({"topic": "stage1", "payload": {"n": 3}}),
    );
    assert!(full_err.contains("queue full"));

    let recv = mcp.call_ok(
        "bus.receive",
        json!({"topic": "stage1", "max_messages": 10}),
    );
    let msgs = recv["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0]["from_vm"], "vm-a");
    assert_eq!(msgs[0]["payload"]["n"], 1);
    assert_eq!(msgs[1]["from_vm"], "vm-b");
    assert_eq!(msgs[1]["payload"]["n"], 2);

    mcp.close();
    let _ = fs::remove_dir_all(&base);
}
