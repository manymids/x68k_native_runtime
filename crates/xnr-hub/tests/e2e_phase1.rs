//! Phase 1 end-to-end integration test (`hp1_hub_mcp`):
//!   1VM (`vm-a`) + `xnr worker` + restricted `mpy-worker` + `xnr-hub`
//!   verifying T-04 (shared entrypoint), T-05 (dynamic registration),
//!   T-07 (persistence across full restart), and T-14 (human-only Published).

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

/// Minimal Human68k `.X` executable that prints "HELLO PHASE1\r\n" via DOS _PRINT
/// ($FF09) and exits 0 via DOS _EXIT2 ($FF4C).
fn build_hello_x() -> Vec<u8> {
    // Words:
    //   0: pea msg(pc)  -> 0x487A, disp (= +10 bytes from word 1 -> word 6)
    //   2: _PRINT       -> 0xFF09
    //   3: addq.l #4,sp -> 0x588F
    //   4: move.w #0,-(sp) -> 0x3F3C, 0x0000
    //   6: _EXIT2       -> 0xFF4C
    //   7..: "HELLO PHASE1\r\n\0\0"
    let mut words: Vec<u16> = vec![
        0x487A, 0x000C, // pea +12(pc) -> word 7
        0xFF09, // _PRINT
        0x588F, // addq.l #4, sp
        0x3F3C, 0x0000, // move.w #0, -(sp)
        0xFF4C, // _EXIT2
    ];
    let text = b"HELLO PHASE1\r\n\0\0";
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
    fn spawn(
        hub_exe: &Path,
        env_dir: &Path,
        xnr_exe: &Path,
        mpy_exe: &Path,
        runner: &Path,
    ) -> Self {
        let mut cmd = Command::new(hub_exe);
        cmd.args(["--standalone", "--env"])
            .arg(env_dir)
            .arg("--xnr")
            .arg(xnr_exe)
            .arg("--mpy")
            .arg(mpy_exe)
            .arg("--runner")
            .arg(runner)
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

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{req}").unwrap();
        stdin.flush().unwrap();
        let resp = loop {
            let mut line = String::new();
            self.stdout.read_line(&mut line).unwrap();
            let resp: Value = serde_json::from_str(&line).unwrap_or_else(|e| {
                panic!("invalid JSON from xnr-hub mcp for {method}: {e}: {line:?}")
            });
            // The hub also tells by itself that the tools have changed.
            if resp["method"].is_null() {
                break resp;
            }
        };
        assert_eq!(resp["id"], json!(id));
        resp
    }

    fn tool_ok(&mut self, name: &str, arguments: Value) -> Value {
        let resp = self.rpc("tools/call", json!({"name": name, "arguments": arguments}));
        assert!(resp["error"].is_null(), "{name} rpc error: {resp}");
        assert!(
            resp["result"]["isError"].is_null(),
            "{name} tool error: {resp}"
        );
        resp["result"]["structuredContent"].clone()
    }

    fn tool_err(&mut self, name: &str, arguments: Value) -> String {
        let resp = self.rpc("tools/call", json!({"name": name, "arguments": arguments}));
        assert_eq!(
            resp["result"]["isError"], true,
            "{name} expected error: {resp}"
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
fn phase1_register_test_approve_restart_and_reuse() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
    let xnr_exe = hub_exe
        .parent()
        .unwrap()
        .join(if cfg!(windows) { "xnr.exe" } else { "xnr" });
    let mpy_exe = repo_root.join("target").join("mpy").join("mpy-worker.exe");
    let runner = repo_root.join("tools").join("mpy").join("worker_runner.py");

    if !xnr_exe.is_file() || !mpy_exe.is_file() {
        eprintln!(
            "skipping e2e_phase1: missing xnr ({}) or mpy-worker ({})",
            xnr_exe.display(),
            mpy_exe.display()
        );
        return;
    }

    let base = std::env::temp_dir().join(format!("xnr-hub-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let env_dir = base.join("env");
    let ws_root = base.join("workspace");
    let vm_a_dir = ws_root.join("vms").join("vm-a");
    fs::create_dir_all(&env_dir).unwrap();
    fs::create_dir_all(&vm_a_dir).unwrap();
    fs::write(vm_a_dir.join("HELLO.X"), build_hello_x()).unwrap();

    let env_yaml = format!(
        r#"
schema_version: 1
env_id: phase1-e2e
workspace_root: "{}"
default_profile: x68k-10mhz-base
limits:
  max_vms: 2
  job_timeout_seconds: 30
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 256
capabilities_allowed:
  - env.read
  - vm.*
  - job.*
  - macro.*
vms:
  - vm_id: vm-a
    profile: x68k-10mhz-base
    memory_mb: 2
    clock_mhz: 10
    writable: true
"#,
        ws_root.to_string_lossy().replace('\\', "\\\\")
    );
    fs::write(env_dir.join("env.yaml"), env_yaml).unwrap();

    // --- Session 1: MCP registers, tests, and promotes macro to Trial ---
    let mut mcp = McpClient::spawn(&hub_exe, &env_dir, &xnr_exe, &mpy_exe, &runner);
    let init = mcp.rpc("initialize", json!({"protocolVersion": "2025-11-25"}));
    assert_eq!(init["result"]["serverInfo"]["name"], "xnr-hub");

    // Verify T-14: no `approve` / `promote_published` tool is exposed in tools/list.
    let tools = mcp.rpc("tools/list", json!({}))["result"]["tools"]
        .as_array()
        .unwrap()
        .clone();
    assert!(tools.iter().all(|t| {
        let name = t["name"].as_str().unwrap_or("");
        !name.contains("approve") && !name.contains("publish")
    }));

    let macro_src = r#"
import xnr_service

def main(args):
    vm = args["vm"]
    xnr_service.log("running HELLO.X on " + vm)
    res = xnr_service.call("vm.app.run", {"vm": vm, "path": "HELLO.X", "max_frames": 60})
    return {
        "vm": vm,
        "exit_code": res.get("exit_code"),
        "console": res.get("console", ""),
        "vm_virtual_cycles": res.get("vm_virtual_cycles"),
    }
"#;

    let reg = mcp.tool_ok(
        "macro.register",
        json!({
            "service_id": "macro.run_hello",
            "version": "1.0.0",
            "title": "Run HELLO.X on a VM and return console",
            "source": macro_src,
            "capabilities": ["macro.exec"]
        }),
    );
    assert_eq!(reg["lifecycle"], "draft");

    // Calling Draft via service.call must be refused.
    let err_draft = mcp.tool_err(
        "service.call",
        json!({"service_id": "macro.run_hello", "arguments": {"vm": "vm-a"}}),
    );
    assert!(!err_draft.is_empty());

    // Run macro.test -> executes mpy-worker -> xnr-hub -> xnr worker (vm-a) -> HELLO.X.
    let tested = mcp.tool_ok(
        "macro.test",
        json!({
            "service_id": "macro.run_hello",
            "version": "1.0.0",
            "test_args": {"vm": "vm-a"},
            "expect_contains": "HELLO PHASE1",
            "expected_source": "human_baseline"
        }),
    );
    assert_eq!(tested["lifecycle"], "testing");
    assert_eq!(tested["report"]["passed"], true);

    // Promote Testing -> Trial via MCP.
    let trial = mcp.tool_ok(
        "macro.promote_trial",
        json!({"service_id": "macro.run_hello", "version": "1.0.0"}),
    );
    assert_eq!(trial["lifecycle"], "trial");

    // T-14: Default service.call (without allow_trial) still refuses unapproved Trial.
    let err_trial = mcp.tool_err(
        "service.call",
        json!({"service_id": "macro.run_hello", "arguments": {"vm": "vm-a"}}),
    );
    assert!(!err_trial.is_empty());

    // Close first MCP hub process completely.
    mcp.close();

    // --- Local Human CLI Approval (`xnr-hub approve`, T-14) ---
    let approve_out = Command::new(&hub_exe)
        .args(["--standalone", "--env"])
        .arg(&env_dir)
        .args([
            "approve",
            "macro.run_hello",
            "1.0.0",
            "--by",
            "human-reviewer",
            "--note",
            "verified HELLO PHASE1",
        ])
        .output()
        .expect("run xnr-hub approve");
    assert!(
        approve_out.status.success(),
        "approve failed: {}",
        String::from_utf8_lossy(&approve_out.stderr)
    );
    assert!(env_dir
        .join("registry/macro.run_hello/v1.0.0/approval.json")
        .is_file());

    // --- Session 2 (after full restart): Human CLI & MCP both reuse Published macro (T-04, T-07) ---
    let cli_out = Command::new(&hub_exe)
        .args(["--standalone", "--env"])
        .arg(&env_dir)
        .arg("--xnr")
        .arg(&xnr_exe)
        .arg("--mpy")
        .arg(&mpy_exe)
        .arg("--runner")
        .arg(&runner)
        .args(["call", "macro.run_hello", "--args", r#"{"vm":"vm-a"}"#])
        .output()
        .expect("run xnr-hub call");
    assert!(
        cli_out.status.success(),
        "human cli call failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_json: Value = serde_json::from_slice(&cli_out.stdout).expect("cli json");
    assert!(cli_json["result"]["console"]
        .as_str()
        .unwrap()
        .contains("HELLO PHASE1"));

    let mut mcp2 = McpClient::spawn(&hub_exe, &env_dir, &xnr_exe, &mpy_exe, &runner);
    let mcp_call = mcp2.tool_ok(
        "service.call",
        json!({
            "service_id": "macro.run_hello",
            "arguments": {"vm": "vm-a"},
            "correlation_id": "e2e-reuse-1"
        }),
    );
    assert!(mcp_call["result"]["console"]
        .as_str()
        .unwrap()
        .contains("HELLO PHASE1"));
    mcp2.close();

    // Verify audit.jsonl contains correlation_id propagation and valid schema entries.
    let audit_raw = fs::read_to_string(env_dir.join("logs/audit.jsonl")).unwrap();
    let audit_lines: Vec<Value> = audit_raw
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid audit json"))
        .collect();
    assert!(audit_lines
        .iter()
        .any(|l| l["correlation_id"] == "e2e-reuse-1"));
    assert!(audit_lines
        .iter()
        .any(|l| l["correlation_id"] == "e2e-reuse-1" && l["parent_call_id"].is_string()));
    for entry in &audit_lines {
        assert!(
            xnr_platform::schema::fits_audit_schema(entry),
            "audit entry failed schema: {entry}"
        );
    }

    let _ = fs::remove_dir_all(&base);
}
