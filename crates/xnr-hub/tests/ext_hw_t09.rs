//! Phase 6 extended hardware profile (`x68k-ext-lab`) vs base profile
//! (`x68k-10mhz-base`) non-interference tests (`hp6_ext_hw`, T-01, T-09).

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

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

/// Reads `Z:\EXT.TXT` (26th drive!) and prints it via DOS `_PRINT`.
fn build_read_z_x() -> Vec<u8> {
    MiniAsm::default()
        .put(&[0x3F3C, 0x0000])
        .pea_pc("fname")
        .put(&[0xFF3D, 0x5C8F]) // _OPEN
        .put(&[0x4A80, 0x6A06, 0x3F3C, 0x0002, 0xFF4C]) // if <0 exit 2
        .put(&[0x3E00, 0x2F3C, 0x0000, 0x0040])
        .pea_pc("buf")
        .put(&[0x3F07, 0xFF3F, 0x4FEF, 0x000A]) // _READ
        .put(&[0x3F07, 0xFF3E, 0x548F]) // _CLOSE
        .pea_pc("buf")
        .put(&[0xFF09, 0x588F, 0x3F3C, 0x0000, 0xFF4C]) // _PRINT; _EXIT2(0)
        .label("fname")
        .cstr(b"Z:\\EXT.TXT")
        .label("buf")
        .zero_words(34)
        .build_x()
}

/// Calls `XNRSVC` with `{"op":"ext_fb_fill","w":1024,"h":768}` and prints the reply.
fn build_ext_fb_x() -> Vec<u8> {
    let req = br#"{"op":"ext_fb_fill","w":1024,"h":768}"#;
    let len = req.len() as u32;
    MiniAsm::default()
        .put(&[0x3F3C, 0x0002])
        .pea_pc("dev")
        .put(&[0xFF3D, 0x5C8F])
        .put(&[0x4A80, 0x6A06, 0x3F3C, 0x0002, 0xFF4C])
        .put(&[0x3E00, 0x2F3C, (len >> 16) as u16, (len & 0xFFFF) as u16])
        .pea_pc("req")
        .put(&[0x3F07, 0xFF40, 0x4FEF, 0x000A])
        .put(&[0x2F3C, 0x0000, 0x00A0])
        .pea_pc("buf")
        .put(&[0x3F07, 0xFF3F, 0x4FEF, 0x000A])
        .put(&[0x3F07, 0xFF3E, 0x548F])
        .pea_pc("buf")
        .put(&[0xFF09, 0x588F, 0x3F3C, 0x0000, 0xFF4C])
        .label("dev")
        .cstr(b"XNRSVC")
        .label("req")
        .cstr(req)
        .label("buf")
        .zero_words(84)
        .build_x()
}

#[test]
fn t09_ext_profile_26_drives_and_ext_fb_without_affecting_base() {
    let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
    let xnr_exe = hub_exe
        .parent()
        .unwrap()
        .join(if cfg!(windows) { "xnr.exe" } else { "xnr" });
    if !xnr_exe.is_file() {
        return;
    }

    let base = std::env::temp_dir().join(format!("xnr-ext-t09-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let drive_a = base.join("a");
    let drive_z = base.join("z");
    fs::create_dir_all(&drive_a).unwrap();
    fs::create_dir_all(&drive_z).unwrap();
    fs::write(drive_a.join("READZ.X"), build_read_z_x()).unwrap();
    fs::write(drive_a.join("EXTFB.X"), build_ext_fb_x()).unwrap();
    fs::write(drive_z.join("EXT.TXT"), b"HELLO FROM DRIVE Z\r\n").unwrap();

    // 1. Base profile (no --ext-drives) MUST reject mounting drive Z:.
    let base_mount_z = Command::new(&xnr_exe)
        .args(["worker", "--vm-id", "base", "--drive"])
        .arg(&drive_a)
        .arg("--mount")
        .arg(format!("Z={}", drive_z.display()))
        .output()
        .unwrap();
    assert!(
        !base_mount_z.status.success(),
        "base profile must reject drive Z: mount"
    );

    // 2. Extended profile (--ext-drives + --xnrsvc) mounts Z: and supports 1024x768 ext_fb_fill.
    let mut child = Command::new(&xnr_exe)
        .args([
            "worker",
            "--vm-id",
            "ext",
            "--ext-drives",
            "--xnrsvc",
            "--drive",
        ])
        .arg(&drive_a)
        .arg("--mount")
        .arg(format!("Z={}", drive_z.display()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let mut ask = |id: u64, method: &str, params: Value| -> Value {
        let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(stdin, "{req}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        let resp: Value = serde_json::from_str(&line).unwrap();
        assert!(resp["error"].is_null(), "{method} failed: {resp}");
        resp["result"].clone()
    };

    let rz = ask(
        1,
        "vm.app.run",
        json!({"path": "READZ.X", "max_frames": 60}),
    );
    assert_eq!(rz["exit_code"], 0);
    assert!(rz["console"]
        .as_str()
        .unwrap()
        .contains("HELLO FROM DRIVE Z"));

    let fb = ask(
        2,
        "vm.app.run",
        json!({"path": "EXTFB.X", "max_frames": 60}),
    );
    assert_eq!(fb["exit_code"], 0);
    let fb_cons = fb["console"].as_str().unwrap();
    assert!(fb_cons.contains("1024"), "missing width 1024: {fb_cons}");
    assert!(fb_cons.contains("768"), "missing height 768: {fb_cons}");
    assert!(
        fb_cons.contains("isolated_from_vram"),
        "missing isolation marker: {fb_cons}"
    );

    let _ = ask(3, "worker.shutdown", json!({}));
    let _ = child.wait();
    let _ = fs::remove_dir_all(&base);
}
