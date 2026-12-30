//! Phase 2 Concept 13.1 demonstration scenario (`hp2_demo_3vm`, T-02, T-03, T-08):
//!   3 virtual X68000s (vm-a -> host MicroPython transform -> vm-b -> vm-c)
//!   orchestrated by a single MicroPython composite service, executed identically
//!   by Human CLI and MCP after a full restart, plus 1VM=1process IPC latency
//!   and throughput benchmarks.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Instant;

use serde_json::{json, Value};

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

/// VM A guest program: creates `RAW.DAT` with `"X68K-STAGE1:DATA"`, prints
/// `"STAGE1 OK\r\n"`, and exits 0.
fn build_gen_x() -> Vec<u8> {
    MiniAsm::default()
        .put(&[0x3F3C, 0x0020]) // move.w #$20, -(sp)
        .pea_pc("fname")
        .put(&[0xFF3C, 0x5C8F, 0x3E00]) // _CREATE; addq.l #6,sp; move.w d0,d7
        .put(&[0x2F3C, 0x0000, 0x0010]) // move.l #16, -(sp)
        .pea_pc("payload")
        .put(&[0x3F07, 0xFF40, 0x4FEF, 0x000A]) // move.w d7,-(sp); _WRITE; lea 10(sp),sp
        .put(&[0x3F07, 0xFF3E, 0x548F]) // move.w d7,-(sp); _CLOSE; addq.l #2,sp
        .pea_pc("msg")
        .put(&[0xFF09, 0x588F]) // _PRINT; addq.l #4,sp
        .put(&[0x3F3C, 0x0000, 0xFF4C]) // _EXIT2(0)
        .label("fname")
        .cstr(b"RAW.DAT")
        .label("payload")
        .cstr(b"X68K-STAGE1:DATA")
        .label("msg")
        .cstr(b"STAGE1 OK\r\n")
        .build_x()
}

/// VM B / VM C guest program: reads `IN.DAT` (up to 64 bytes) and prints it to
/// the text screen via DOS _PRINT, then exits 0.
fn build_show_x() -> Vec<u8> {
    MiniAsm::default()
        .put(&[0x3F3C, 0x0000]) // move.w #0, -(sp) (read-only)
        .pea_pc("fname")
        .put(&[0xFF3D, 0x5C8F, 0x3E00]) // _OPEN; addq.l #6,sp; move.w d0,d7
        .put(&[0x2F3C, 0x0000, 0x0040]) // move.l #64, -(sp)
        .pea_pc("buf")
        .put(&[0x3F07, 0xFF3F, 0x4FEF, 0x000A]) // move.w d7,-(sp); _READ; lea 10(sp),sp
        .put(&[0x3F07, 0xFF3E, 0x548F]) // move.w d7,-(sp); _CLOSE; addq.l #2,sp
        .pea_pc("buf")
        .put(&[0xFF09, 0x588F]) // _PRINT; addq.l #4,sp
        .put(&[0x3F3C, 0x0000, 0xFF4C]) // _EXIT2(0)
        .label("fname")
        .cstr(b"IN.DAT")
        .label("buf")
        .zero_words(34)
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

fn percentile_ms(samples: &mut [f64], p: f64) -> f64 {
    samples.sort_by(|a, b| a.total_cmp(b));
    let idx = ((samples.len() as f64 - 1.0) * p).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

#[test]
fn three_vm_cooperative_macro_and_ipc_benchmark() {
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
        eprintln!("skipping demo_3vm: missing xnr or mpy-worker");
        return;
    }

    let base = std::env::temp_dir().join(format!("xnr-hub-demo3vm-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let env_dir = base.join("env");
    let ws_root = base.join("workspace");
    for vm in ["vm-a", "vm-b", "vm-c"] {
        fs::create_dir_all(ws_root.join("vms").join(vm)).unwrap();
    }
    fs::create_dir_all(&env_dir).unwrap();
    fs::write(ws_root.join("vms/vm-a/GEN.X"), build_gen_x()).unwrap();
    fs::write(ws_root.join("vms/vm-b/SHOW.X"), build_show_x()).unwrap();
    fs::write(ws_root.join("vms/vm-c/SHOW.X"), build_show_x()).unwrap();

    let env_yaml = format!(
        r#"
schema_version: 1
env_id: phase2-demo-3vm
workspace_root: "{}"
default_profile: x68k-10mhz-base
limits:
  max_vms: 4
  job_timeout_seconds: 30
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 256
capabilities_allowed:
  - env.*
  - vm.*
  - bus.*
  - job.*
  - macro.*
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
  - vm_id: vm-c
    profile: x68k-10mhz-base
    memory_mb: 2
    clock_mhz: 10
    writable: true
"#,
        ws_root.to_string_lossy().replace('\\', "\\\\")
    );
    fs::write(env_dir.join("env.yaml"), env_yaml).unwrap();

    let macro_src = r#"
import binascii
import xnr_service

def main(args):
    # Stage 1: VM A generates RAW.DAT
    a_run = xnr_service.call("vm.app.run", {"vm": "vm-a", "path": "GEN.X", "max_frames": 60})
    raw_file = xnr_service.call("vm.file.read", {"vm": "vm-a", "path": "RAW.DAT"})
    raw_bytes = binascii.a2b_base64(raw_file["data_base64"])
    crc = binascii.crc32(raw_bytes) & 0xFFFFFFFF

    # Host transform + message bus notification
    stage2_text = "B:" + raw_bytes.decode("ascii") + ":CRC=" + hex(crc) + "\r\n"
    xnr_service.call("bus.publish", {
        "topic": "pipeline",
        "from_vm": "vm-a",
        "vm_virtual_cycles": a_run.get("vm_virtual_cycles", 0),
        "payload": {"stage": 2, "crc": crc},
    })

    # Stage 2: VM B renders transformed data
    b_b64 = binascii.b2a_base64(stage2_text.encode("ascii")).decode("ascii").strip()
    xnr_service.call("vm.file.write", {"vm": "vm-b", "path": "IN.DAT", "data_base64": b_b64})
    b_run = xnr_service.call("vm.app.run", {"vm": "vm-b", "path": "SHOW.X", "max_frames": 60})

    # Stage 3: VM C displays final summary and captures PNG screen
    stage3_text = "C-FINAL:" + b_run.get("console", "").strip() + "\r\n"
    c_b64 = binascii.b2a_base64(stage3_text.encode("ascii")).decode("ascii").strip()
    xnr_service.call("vm.file.write", {"vm": "vm-c", "path": "IN.DAT", "data_base64": c_b64})
    c_run = xnr_service.call("vm.app.run", {"vm": "vm-c", "path": "SHOW.X", "max_frames": 60})
    cap = xnr_service.call("vm.screen.capture", {"vm": "vm-c", "x": 0, "y": 0, "w": 256, "h": 64})
    msgs = xnr_service.call("bus.receive", {"topic": "pipeline", "max_messages": 4})

    return {
        "a_cycles": a_run.get("vm_virtual_cycles"),
        "b_console": b_run.get("console", "").strip(),
        "c_console": c_run.get("console", "").strip(),
        "c_png_bytes": cap.get("bytes"),
        "bus_count": len(msgs.get("messages", [])),
    }
"#;

    // 1. Register -> Test -> Trial via MCP
    let mut mcp = McpClient::spawn(&hub_exe, &env_dir, &xnr_exe, &mpy_exe, &runner);
    mcp.tool_ok(
        "macro.register",
        json!({
            "service_id": "macro.three_vm_pipeline",
            "version": "1.0.0",
            "title": "3-VM cooperative pipeline (A generate -> host transform -> B render -> C display)",
            "source": macro_src,
            "capabilities": ["macro.exec"]
        }),
    );
    let tested = mcp.tool_ok(
        "macro.test",
        json!({
            "service_id": "macro.three_vm_pipeline",
            "version": "1.0.0",
            "test_args": {},
            "expect_contains": "C-FINAL:B:X68K-STAGE1:DATA",
            "expected_source": "human_baseline"
        }),
    );
    assert_eq!(
        tested["report"]["passed"], true,
        "3-VM test failed: {tested}"
    );
    mcp.tool_ok(
        "macro.promote_trial",
        json!({"service_id": "macro.three_vm_pipeline", "version": "1.0.0"}),
    );
    mcp.close();

    // 2. Local human approval (`xnr-hub approve`)
    let approve = Command::new(&hub_exe)
        .args(["--standalone", "--env"])
        .arg(&env_dir)
        .args([
            "approve",
            "macro.three_vm_pipeline",
            "1.0.0",
            "--by",
            "operator",
        ])
        .output()
        .unwrap();
    assert!(approve.status.success());

    // 3. After full restart: run identically via Human CLI and MCP (T-03, T-04, T-07)
    let cli_out = Command::new(&hub_exe)
        .args(["--standalone", "--env"])
        .arg(&env_dir)
        .arg("--xnr")
        .arg(&xnr_exe)
        .arg("--mpy")
        .arg(&mpy_exe)
        .arg("--runner")
        .arg(&runner)
        .args(["call", "macro.three_vm_pipeline"])
        .output()
        .unwrap();
    assert!(
        cli_out.status.success(),
        "cli call failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_val: Value = serde_json::from_slice(&cli_out.stdout).unwrap();
    assert!(cli_val["result"]["c_console"]
        .as_str()
        .unwrap()
        .contains("C-FINAL:B:X68K-STAGE1:DATA"));
    assert!(cli_val["result"]["c_png_bytes"].as_u64().unwrap() > 50);
    assert_eq!(cli_val["result"]["bus_count"], 1);

    // 4. IPC latency & throughput benchmark on live 3-VM MCP session (T-08)
    let mut mcp2 = McpClient::spawn(&hub_exe, &env_dir, &xnr_exe, &mpy_exe, &runner);
    let t_pipe = Instant::now();
    let mcp_val = mcp2.tool_ok(
        "service.call",
        json!({"service_id": "macro.three_vm_pipeline", "arguments": {}}),
    );
    let pipe_ms = t_pipe.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(
        mcp_val["result"]["c_console"],
        cli_val["result"]["c_console"]
    );

    // Measure 50 console reads and 20 screen captures over 1VM=1proc JSON-RPC stdio.
    let mut console_ms = Vec::with_capacity(50);
    for _ in 0..50 {
        let t = Instant::now();
        mcp2.tool_ok(
            "service.call",
            json!({"service_id": "vm.console.read", "arguments": {"vm": "vm-c"}}),
        );
        console_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    let mut capture_ms = Vec::with_capacity(20);
    for _ in 0..20 {
        let t = Instant::now();
        mcp2.tool_ok(
            "service.call",
            json!({
                "service_id": "vm.screen.capture",
                "arguments": {"vm": "vm-c", "x": 0, "y": 0, "w": 256, "h": 64}
            }),
        );
        capture_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    let c_p50 = percentile_ms(&mut console_ms, 0.50);
    let c_p95 = percentile_ms(&mut console_ms, 0.95);
    let s_p50 = percentile_ms(&mut capture_ms, 0.50);
    let s_p95 = percentile_ms(&mut capture_ms, 0.95);
    eprintln!(
        "IPC_BENCH: 3vm_pipeline={pipe_ms:.2}ms console_read_p50={c_p50:.2}ms console_read_p95={c_p95:.2}ms capture_256x64_p50={s_p50:.2}ms capture_256x64_p95={s_p95:.2}ms"
    );

    mcp2.close();
    let _ = fs::remove_dir_all(&base);
}
