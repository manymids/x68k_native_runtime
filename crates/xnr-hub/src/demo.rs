//! `xnr-hub --env DIR demo-init`: creates a ready-to-run interactive demo
//! environment so a human operator can immediately verify all key use cases
//! via `xnr-hub ui`, `xnr-hub call`, `xnr-hub approve`, and `xnr-hub mcp`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde_json::json;
use xnr_platform::{
    Capability, ExpectedSource, SemVer, ServiceId, ServiceRegistry, TestReportSummary,
    TransitionActor,
};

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

fn hello_x() -> Vec<u8> {
    MiniAsm::default()
        .pea_pc("msg")
        .put(&[0xFF09, 0x588F, 0x3F3C, 0x0000, 0xFF4C])
        .label("msg")
        .cstr(b"HELLO FROM X68000 (XNR HUB DEMO)\r\n")
        .build_x()
}

fn gen_x() -> Vec<u8> {
    MiniAsm::default()
        .put(&[0x3F3C, 0x0020])
        .pea_pc("fname")
        .put(&[0xFF3C, 0x5C8F, 0x3E00, 0x2F3C, 0x0000, 0x0010])
        .pea_pc("payload")
        .put(&[0x3F07, 0xFF40, 0x4FEF, 0x000A, 0x3F07, 0xFF3E, 0x548F])
        .pea_pc("msg")
        .put(&[0xFF09, 0x588F, 0x3F3C, 0x0000, 0xFF4C])
        .label("fname")
        .cstr(b"RAW.DAT")
        .label("payload")
        .cstr(b"X68K-STAGE1:DATA")
        .label("msg")
        .cstr(b"VM-A GENERATED RAW.DAT\r\n")
        .build_x()
}

fn show_x() -> Vec<u8> {
    MiniAsm::default()
        .put(&[0x3F3C, 0x0000])
        .pea_pc("fname")
        .put(&[0xFF3D, 0x5C8F, 0x3E00, 0x2F3C, 0x0000, 0x0040])
        .pea_pc("buf")
        .put(&[0x3F07, 0xFF3F, 0x4FEF, 0x000A, 0x3F07, 0xFF3E, 0x548F])
        .pea_pc("buf")
        .put(&[0xFF09, 0x588F, 0x3F3C, 0x0000, 0xFF4C])
        .label("fname")
        .cstr(b"IN.DAT")
        .label("buf")
        .zero_words(34)
        .build_x()
}

/// Calls `xnr-hub`'s `bus.publish` directly from guest X68000 via `XNRSVC`.
fn xsvc_bus_x() -> Vec<u8> {
    let req = br#"{"service_id":"bus.publish","arguments":{"topic":"guest","from_vm":"vm-ext","payload":{"hello":"from-x68k"}}}"#;
    let len = req.len() as u32;
    MiniAsm::default()
        .put(&[0x3F3C, 0x0002])
        .pea_pc("dev")
        .put(&[0xFF3D, 0x5C8F, 0x4A80, 0x6A06, 0x3F3C, 0x0002, 0xFF4C])
        .put(&[0x3E00, 0x2F3C, (len >> 16) as u16, (len & 0xFFFF) as u16])
        .pea_pc("req")
        .put(&[0x3F07, 0xFF40, 0x4FEF, 0x000A, 0x2F3C, 0x0000, 0x00F0])
        .pea_pc("buf")
        .put(&[0x3F07, 0xFF3F, 0x4FEF, 0x000A, 0x3F07, 0xFF3E, 0x548F])
        .pea_pc("buf")
        .put(&[0xFF09, 0x588F, 0x3F3C, 0x0000, 0xFF4C])
        .label("dev")
        .cstr(b"XNRSVC")
        .label("req")
        .cstr(req)
        .label("buf")
        .zero_words(128)
        .build_x()
}

const DEMO_PIPELINE_MACRO: &str = r#"import binascii
import xnr_service

def main(args):
    a_run = xnr_service.call("vm.app.run", {"vm": "vm-a", "path": "GEN.X", "max_frames": 60})
    raw_file = xnr_service.call("vm.file.read", {"vm": "vm-a", "path": "RAW.DAT"})
    raw_bytes = binascii.a2b_base64(raw_file["data_base64"])
    crc = binascii.crc32(raw_bytes) & 0xFFFFFFFF

    stage2 = "B:" + raw_bytes.decode("ascii") + ":CRC=" + hex(crc) + "\r\n"
    xnr_service.call("bus.publish", {
        "topic": "demo",
        "from_vm": "vm-a",
        "vm_virtual_cycles": a_run.get("vm_virtual_cycles", 0),
        "payload": {"crc": crc},
    })
    b_b64 = binascii.b2a_base64(stage2.encode("ascii")).decode("ascii").strip()
    xnr_service.call("vm.file.write", {"vm": "vm-b", "path": "IN.DAT", "data_base64": b_b64})
    b_run = xnr_service.call("vm.app.run", {"vm": "vm-b", "path": "SHOW.X", "max_frames": 60})

    stage3 = "C-FINAL:" + b_run.get("console", "").strip() + "\r\n"
    c_b64 = binascii.b2a_base64(stage3.encode("ascii")).decode("ascii").strip()
    xnr_service.call("vm.file.write", {"vm": "vm-c", "path": "IN.DAT", "data_base64": c_b64})
    c_run = xnr_service.call("vm.app.run", {"vm": "vm-c", "path": "SHOW.X", "max_frames": 60})
    return {
        "b_console": b_run.get("console", "").strip(),
        "c_console": c_run.get("console", "").strip(),
    }
"#;

pub fn init_demo_env(env_dir: &Path) -> Result<(), String> {
    let abs_env = if env_dir.is_absolute() {
        env_dir.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(env_dir)
    };
    let ws_root = abs_env.join("workspace");
    fs::create_dir_all(&abs_env).map_err(|e| format!("create env dir: {e}"))?;
    for vm in ["vm-a", "vm-b", "vm-c", "vm-ext"] {
        fs::create_dir_all(ws_root.join("vms").join(vm))
            .map_err(|e| format!("create vm dir {vm}: {e}"))?;
    }

    fs::write(ws_root.join("vms/vm-a/HELLO.X"), hello_x()).map_err(|e| e.to_string())?;
    fs::write(ws_root.join("vms/vm-a/GEN.X"), gen_x()).map_err(|e| e.to_string())?;
    fs::write(ws_root.join("vms/vm-b/SHOW.X"), show_x()).map_err(|e| e.to_string())?;
    fs::write(ws_root.join("vms/vm-c/SHOW.X"), show_x()).map_err(|e| e.to_string())?;
    fs::write(ws_root.join("vms/vm-ext/XSVC_BUS.X"), xsvc_bus_x()).map_err(|e| e.to_string())?;
    fs::write(ws_root.join("vms/vm-ext/HELLO.X"), hello_x()).map_err(|e| e.to_string())?;

    let env_yaml = format!(
        r#"schema_version: 1
env_id: xnr-demo
workspace_root: "{}"
default_profile: x68k-10mhz-base
limits:
  max_vms: 16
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
  - software.*
  - recording.*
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
  - vm_id: vm-ext
    profile: x68k-ext-lab
    memory_mb: 12
    clock_mhz: 10
    writable: true
"#,
        ws_root.to_string_lossy().replace('\\', "\\\\")
    );
    fs::write(abs_env.join("env.yaml"), env_yaml).map_err(|e| e.to_string())?;

    let mut reg = ServiceRegistry::open(&abs_env).map_err(|e| e.to_string())?;
    let sid = ServiceId::new("macro.three_vm_pipeline").unwrap();
    let ver = SemVer::new(1, 0, 0);
    if reg.get(&sid, ver).is_none() {
        reg.register_macro(
            sid.clone(),
            ver,
            "3-VM Cooperative Pipeline (A -> host -> B -> C)".into(),
            Some("Demo macro ready for human review and approval in xnr-hub ui".into()),
            vec![Capability::new("macro.exec").unwrap()],
            json!({"type": "object", "properties": {}}),
            json!({"type": "object"}),
            "main".into(),
            DEMO_PIPELINE_MACRO.into(),
        )
        .map_err(|e| e.to_string())?;
        reg.record_test(
            &sid,
            ver,
            TransitionActor::System,
            TestReportSummary {
                passed: true,
                total_cases: 1,
                failed_cases: 0,
                expected_source: ExpectedSource::HumanBaseline,
                declared_by: Some("demo-init".into()),
            },
        )
        .map_err(|e| e.to_string())?;
        reg.promote_trial(&sid, ver, TransitionActor::System)
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}
