//! Phase 7 evolution, snapshot branching (UC-08), and cross-adapter macro
//! portability (T-11 / UC-09) experiments (`hp7_evolution_exp`).

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use xnr_platform::{MpyConfig, MpySupervisor};

#[derive(Default)]
struct MiniAsm {
    words: Vec<u16>,
    labels: HashMap<&'static str, usize>,
    fixups: Vec<(usize, &'static str)>,
}

impl MiniAsm {
    fn put(mut self, w: &[u16]) -> Self {
        self.words.extend_from_slice(w);
        self
    }

    fn pea_pc(mut self, label: &'static str) -> Self {
        self.fixups.push((self.words.len() + 1, label));
        self.put(&[0x487A, 0])
    }

    fn label(mut self, name: &'static str) -> Self {
        self.labels.insert(name, self.words.len());
        self
    }

    fn cstr(self, s: &[u8]) -> Self {
        let mut bytes = [s, &[0, 0]].concat();
        bytes.truncate(bytes.len() / 2 * 2);
        let words: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_be_bytes(*p))
            .collect();
        self.put(&words)
    }

    fn zero_words(mut self, count: usize) -> Self {
        self.words.extend(std::iter::repeat_n(0u16, count));
        self
    }

    fn build_x(mut self) -> Vec<u8> {
        for (at, lbl) in self.fixups {
            let disp = ((self.labels[lbl] as i32 - at as i32) * 2) as u16;
            self.words[at] = disp;
        }
        let mut file = b"HU\0\0".to_vec();
        for long in [0u32, 0, self.words.len() as u32 * 2, 0, 0, 0, 0] {
            file.extend(long.to_be_bytes());
        }
        file.resize(64, 0);
        file.extend(self.words.iter().flat_map(|w| w.to_be_bytes()));
        file
    }
}

fn build_echo_file_x() -> Vec<u8> {
    MiniAsm::default()
        .put(&[0x3F3C, 0x0000])
        .pea_pc("fname")
        .put(&[0xFF3D, 0x5C8F, 0x3E00, 0x2F3C, 0x0000, 0x0040])
        .pea_pc("buf")
        .put(&[0x3F07, 0xFF3F, 0x4FEF, 0x000A, 0x3F07, 0xFF3E, 0x548F])
        .pea_pc("buf")
        .put(&[0xFF09, 0x588F, 0x3F3C, 0x0000, 0xFF4C])
        .label("fname")
        .cstr(b"JOB.TXT")
        .label("buf")
        .zero_words(34)
        .build_x()
}

fn build_loop_x() -> Vec<u8> {
    MiniAsm::default()
        .pea_pc("msg")
        .put(&[0xFF09, 0x588F, 0x60FE])
        .label("msg")
        .cstr(b"BASE_STATE\r\n")
        .build_x()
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

    fn tool_ok(&mut self, name: &str, arguments: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        });
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{req}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        let resp: Value = serde_json::from_str(&line).unwrap();
        assert!(resp["error"].is_null(), "{name} rpc error: {resp}");
        assert!(
            resp["result"]["isError"].is_null(),
            "{name} tool error: {resp}"
        );
        resp["result"]["structuredContent"].clone()
    }

    fn call_ok(&mut self, service_id: &str, arguments: Value) -> Value {
        self.tool_ok(
            "service.call",
            json!({"service_id": service_id, "arguments": arguments}),
        )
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

/// Shared portable MicroPython macro used verbatim on BOTH XNR (`x68k`) and a
/// simulated alternate runtime adapter (`alt-pc98`) for T-11 / UC-09.
const PORTABLE_MACRO_SRC: &str = r#"
import binascii
import xnr_service

def main(args):
    vm = args["vm"]
    payload_b64 = binascii.b2a_base64((args["text"] + "\r\n").encode("ascii")).decode("ascii").strip()
    xnr_service.call("vm.file.write", {"vm": vm, "path": "JOB.TXT", "data_base64": payload_b64})
    run = xnr_service.call("vm.app.run", {"vm": vm, "path": "ECHO.X", "max_frames": 60})
    cons = xnr_service.call("vm.console.read", {"vm": vm})
    return {
        "vm": vm,
        "exit_code": run.get("exit_code"),
        "console": cons.get("text", "").strip(),
        "vm_virtual_cycles": run.get("vm_virtual_cycles"),
    }
"#;

#[test]
fn phase7_evolution_metrics_branching_and_t11_portability() {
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
        return;
    }

    let base = std::env::temp_dir().join(format!("xnr-p7-evo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let env_dir = base.join("env");
    let ws_root = base.join("workspace");
    let vm_orig = ws_root.join("vms").join("vm-orig");
    fs::create_dir_all(&env_dir).unwrap();
    fs::create_dir_all(&vm_orig).unwrap();
    fs::write(vm_orig.join("ECHO.X"), build_echo_file_x()).unwrap();
    fs::write(vm_orig.join("LOOP.X"), build_loop_x()).unwrap();

    let env_yaml = format!(
        r#"
schema_version: 1
env_id: phase7-evolution
workspace_root: "{}"
default_profile: x68k-10mhz-base
limits:
  max_vms: 6
  job_timeout_seconds: 30
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 128
capabilities_allowed:
  - env.*
  - vm.*
  - job.*
  - macro.*
vms:
  - vm_id: vm-orig
    profile: x68k-10mhz-base
    memory_mb: 2
    clock_mhz: 10
    writable: true
"#,
        ws_root.to_string_lossy().replace('\\', "\\\\")
    );
    fs::write(env_dir.join("env.yaml"), env_yaml).unwrap();

    // --- Experiment 1: Without accumulated macro vs With accumulated Published macro ---
    let mut mcp = McpClient::spawn(&hub_exe, &env_dir, &xnr_exe, &mpy_exe, &runner);
    let iterations = 5usize;

    let t_raw = Instant::now();
    let mut raw_rpcs = 0usize;
    for i in 0..iterations {
        let b64 = match i {
            0 => "Sk9CLTA=",
            1 => "Sk9CLTE=",
            2 => "Sk9CLTI=",
            3 => "Sk9CLTM=",
            _ => "Sk9CLTQA",
        };
        mcp.call_ok(
            "vm.file.write",
            json!({"vm": "vm-orig", "path": "JOB.TXT", "data_base64": b64}),
        );
        mcp.call_ok(
            "vm.app.run",
            json!({"vm": "vm-orig", "path": "ECHO.X", "max_frames": 60}),
        );
        let cons = mcp.call_ok("vm.console.read", json!({"vm": "vm-orig"}));
        assert!(cons["text"].as_str().unwrap().contains("JOB-"));
        raw_rpcs += 3;
    }
    let raw_ms = t_raw.elapsed().as_secs_f64() * 1000.0;

    // Register, test, promote_trial, and human-approve the portable macro.
    mcp.tool_ok(
        "macro.register",
        json!({
            "service_id": "macro.run_echo_job",
            "version": "1.0.0",
            "title": "Portable write+run+read job",
            "source": PORTABLE_MACRO_SRC,
            "capabilities": ["macro.exec"]
        }),
    );
    mcp.tool_ok(
        "macro.test",
        json!({
            "service_id": "macro.run_echo_job",
            "version": "1.0.0",
            "test_args": {"vm": "vm-orig", "text": "TEST-0"},
            "expect_contains": "TEST-0",
            "expected_source": "human_baseline"
        }),
    );
    mcp.tool_ok(
        "macro.promote_trial",
        json!({"service_id": "macro.run_echo_job", "version": "1.0.0"}),
    );
    mcp.close();

    let approve = Command::new(&hub_exe)
        .args(["--standalone", "--env"])
        .arg(&env_dir)
        .args(["approve", "macro.run_echo_job", "1.0.0", "--by", "operator"])
        .output()
        .unwrap();
    assert!(approve.status.success());

    let mut mcp2 = McpClient::spawn(&hub_exe, &env_dir, &xnr_exe, &mpy_exe, &runner);
    let t_macro = Instant::now();
    let mut macro_rpcs = 0usize;
    for i in 0..iterations {
        let tag = format!("JOB-{i}");
        let res = mcp2.call_ok("macro.run_echo_job", json!({"vm": "vm-orig", "text": tag}));
        assert!(res["result"]["console"].as_str().unwrap().contains(&tag));
        macro_rpcs += 1;
    }
    let macro_ms = t_macro.elapsed().as_secs_f64() * 1000.0;

    // --- Experiment 2: keep! snapshot branching (UC-08) ---
    mcp2.call_ok(
        "vm.app.run",
        json!({"vm": "vm-orig", "path": "LOOP.X", "max_frames": 3}),
    );
    let t_branch = Instant::now();
    mcp2.call_ok(
        "env.vm.clone",
        json!({"source_vm": "vm-orig", "target_vm": "vm-b1", "mode": "snapshot"}),
    );
    mcp2.call_ok(
        "env.vm.clone",
        json!({"source_vm": "vm-orig", "target_vm": "vm-b2", "mode": "snapshot"}),
    );
    let branch_ms = t_branch.elapsed().as_secs_f64() * 1000.0;

    // Mutate branches independently and verify complete isolation.
    mcp2.call_ok(
        "vm.file.write",
        json!({"vm": "vm-b1", "path": "EXP.TXT", "data_base64": "QjE="}),
    );
    mcp2.call_ok(
        "vm.file.write",
        json!({"vm": "vm-b2", "path": "EXP.TXT", "data_base64": "QjI="}),
    );
    let f1 = mcp2.call_ok("vm.file.read", json!({"vm": "vm-b1", "path": "EXP.TXT"}));
    let f2 = mcp2.call_ok("vm.file.read", json!({"vm": "vm-b2", "path": "EXP.TXT"}));
    assert_eq!(f1["data_base64"], "QjE=");
    assert_eq!(f2["data_base64"], "QjI=");
    mcp2.close();

    // --- Experiment 3: Cross-environment adapter macro portability (T-11 / UC-09) ---
    // Run the EXACT SAME `PORTABLE_MACRO_SRC` without a single character changed
    // against a non-XNR mock adapter ("alt-pc98") implementing the same unified contract.
    let mut sup = MpySupervisor::spawn(MpyConfig::from_repo_root(repo_root)).unwrap();
    let mut alt_files: HashMap<String, String> = HashMap::new();
    let mut alt_console = String::new();
    let alt_out = sup
        .execute(
            PORTABLE_MACRO_SRC,
            "main",
            json!({"vm": "alt-pc98-01", "text": "PORTABLE_OK"}),
            Duration::from_secs(5),
            |service_id, args| match service_id {
                "vm.file.write" => {
                    alt_files.insert(
                        args["path"].as_str().unwrap().to_string(),
                        args["data_base64"].as_str().unwrap().to_string(),
                    );
                    Ok(json!({"vm_id": "alt-pc98-01", "vm_virtual_cycles": 100, "vm_frame": 1}))
                }
                "vm.app.run" => {
                    alt_console = format!("ALT_ADAPTER:{}", alt_files.get("JOB.TXT").unwrap());
                    Ok(json!({"exit_code": 0, "vm_virtual_cycles": 500, "vm_frame": 2}))
                }
                "vm.console.read" => {
                    Ok(json!({"text": alt_console, "vm_virtual_cycles": 500, "vm_frame": 2}))
                }
                other => Err(format!("unsupported in alt adapter: {other}")),
            },
        )
        .expect("portable macro should run unchanged on alternate adapter");
    assert_eq!(alt_out.result["vm"], "alt-pc98-01");
    assert_eq!(alt_out.result["exit_code"], 0);
    assert!(alt_out.result["console"]
        .as_str()
        .unwrap()
        .starts_with("ALT_ADAPTER:"));
    sup.shutdown();

    eprintln!(
        "P7_EVOLUTION: raw_rpcs={raw_rpcs} raw_ms={raw_ms:.2} macro_rpcs={macro_rpcs} macro_ms={macro_ms:.2} branch_2vms_ms={branch_ms:.2} t11_portable=PASS"
    );

    let _ = fs::remove_dir_all(&base);
}
