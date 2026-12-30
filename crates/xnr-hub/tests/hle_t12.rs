//! Phase 3 HLE boundary evaluation tests (`hp3_hle_eval`, T-12):
//! 1. Verifies the opt-in virtual character device `XNRSVC` + guest tool `XSVC.X`
//!    under `x68k-ext-lab` profile, while ensuring `x68k-10mhz-base` rejects it
//!    (M0 compatibility preserved).
//! 2. Measures semantic fault diagnosis via `vm.abi.trace` (DOS `_OPEN` failure
//!    `-2` identified in a single structured call).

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

/// Guest tool `XSVC.X`: opens `XNRSVC` (mode 2 = RW), writes a JSON-Line
/// request `{"op":"upper","text":"hello x68k"}\n`, reads back the structured
/// JSON response, prints it via DOS `_PRINT`, and exits 0 (or exits 2 if
/// `_OPEN("XNRSVC")` fails).
fn build_xsvc_x() -> Vec<u8> {
    let req = br#"{"op":"upper","text":"hello x68k"}"#;
    let req_len = req.len() as u32;
    MiniAsm::default()
        .put(&[0x3F3C, 0x0002]) // move.w #2, -(sp) (RW)
        .pea_pc("dev")
        .put(&[0xFF3D, 0x5C8F]) // _OPEN; addq.l #6,sp
        .put(&[0x4A80, 0x6A06]) // tst.l d0; bpl.s +6 (skip fail exit)
        .put(&[0x3F3C, 0x0002, 0xFF4C]) // _EXIT2(2)
        .put(&[0x3E00]) // move.w d0, d7
        .put(&[0x2F3C, (req_len >> 16) as u16, (req_len & 0xFFFF) as u16])
        .pea_pc("req")
        .put(&[0x3F07, 0xFF40, 0x4FEF, 0x000A]) // _WRITE
        .put(&[0x2F3C, 0x0000, 0x0078]) // move.l #120, -(sp)
        .pea_pc("buf")
        .put(&[0x3F07, 0xFF3F, 0x4FEF, 0x000A]) // _READ
        .put(&[0x3F07, 0xFF3E, 0x548F]) // _CLOSE
        .pea_pc("buf")
        .put(&[0xFF09, 0x588F]) // _PRINT
        .put(&[0x3F3C, 0x0000, 0xFF4C]) // _EXIT2(0)
        .label("dev")
        .cstr(b"XNRSVC")
        .label("req")
        .cstr(req)
        .label("buf")
        .zero_words(64)
        .build_x()
}

/// Guest program that tries to open a missing file `NO_SUCH.DAT` and exits 1.
fn build_missing_file_x() -> Vec<u8> {
    MiniAsm::default()
        .put(&[0x3F3C, 0x0000])
        .pea_pc("fname")
        .put(&[0xFF3D, 0x5C8F]) // _OPEN -> -2 (NO_FILE)
        .put(&[0x3F3C, 0x0001, 0xFF4C]) // _EXIT2(1)
        .label("fname")
        .cstr(b"NO_SUCH.DAT")
        .build_x()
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
                "arguments": {"service_id": service_id, "arguments": arguments}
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
fn hle_xnrsvc_opt_in_and_semantic_fault_diagnosis() {
    let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
    let xnr_exe = hub_exe
        .parent()
        .unwrap()
        .join(if cfg!(windows) { "xnr.exe" } else { "xnr" });
    if !xnr_exe.is_file() {
        eprintln!("skipping hle_t12: missing {}", xnr_exe.display());
        return;
    }

    let base = std::env::temp_dir().join(format!("xnr-hub-hlet12-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let env_dir = base.join("env");
    let ws_root = base.join("workspace");
    for vm in ["vm-base", "vm-ext"] {
        let dir = ws_root.join("vms").join(vm);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("XSVC.X"), build_xsvc_x()).unwrap();
        fs::write(dir.join("FAIL.X"), build_missing_file_x()).unwrap();
    }
    fs::create_dir_all(&env_dir).unwrap();

    let env_yaml = format!(
        r#"
schema_version: 1
env_id: phase3-t12
workspace_root: "{}"
default_profile: x68k-10mhz-base
limits:
  max_vms: 4
  job_timeout_seconds: 30
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 64
capabilities_allowed:
  - env.*
  - vm.*
  - job.*
vms:
  - vm_id: vm-base
    profile: x68k-10mhz-base
    memory_mb: 2
    clock_mhz: 10
    writable: true
  - vm_id: vm-ext
    profile: x68k-ext-lab
    memory_mb: 12
    clock_mhz: 10
    writable: true
"#,
        ws_root.to_string_lossy().replace('\\', "\\\\")
    );
    fs::write(env_dir.join("env.yaml"), env_yaml).unwrap();

    let mut mcp = McpClient::spawn(&hub_exe, &env_dir, &xnr_exe);

    // 1. Base profile (`x68k-10mhz-base`) MUST NOT expose XNRSVC (exits 2).
    let base_run = mcp.call_ok(
        "vm.app.run",
        json!({"vm": "vm-base", "path": "XSVC.X", "max_frames": 60}),
    );
    assert_eq!(
        base_run["exit_code"], 2,
        "base profile must not expose XNRSVC"
    );

    // 2. Extended profile (`x68k-ext-lab`) exposes XNRSVC and returns structured JSON.
    let t_xsvc = Instant::now();
    let ext_run = mcp.call_ok(
        "vm.app.run",
        json!({"vm": "vm-ext", "path": "XSVC.X", "max_frames": 60}),
    );
    let xsvc_ms = t_xsvc.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(ext_run["exit_code"], 0, "XSVC.X failed: {ext_run}");
    assert!(
        ext_run["console"].as_str().unwrap().contains("HELLO X68K"),
        "expected transformed reply on console: {ext_run}"
    );

    // 3. Semantic fault diagnosis via `vm.abi.trace`: identify missing-file DOS _OPEN (-2) in 1 call.
    let t_diag = Instant::now();
    let fail_run = mcp.call_ok(
        "vm.app.run",
        json!({"vm": "vm-ext", "path": "FAIL.X", "max_frames": 60}),
    );
    assert_eq!(fail_run["exit_code"], 1);
    let trace = mcp.call_ok("vm.abi.trace", json!({"vm": "vm-ext", "count": 50}));
    let diag_ms = t_diag.elapsed().as_secs_f64() * 1000.0;

    let calls = trace["calls"].as_array().unwrap();
    let open_fail = calls
        .iter()
        .find(|c| c["family"] == "dos" && c["name"] == "_OPEN" && c["d0"] == "FFFFFFFE");
    assert!(
        open_fail.is_some(),
        "expected structured DOS _OPEN -2 in vm.abi.trace: {calls:?}"
    );

    eprintln!(
        "HLE_T12: xsvc_roundtrip={xsvc_ms:.2}ms fault_diag_1call={diag_ms:.2}ms trace_entries={}",
        calls.len()
    );

    mcp.close();
    let _ = fs::remove_dir_all(&base);
}
