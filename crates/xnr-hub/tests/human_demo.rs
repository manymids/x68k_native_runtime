//! End-to-end verification of the human-operated demo environment (`demo-init`),
//! `XNRSVC` full hub bridge (`GuestXnrsvc` -> policy router -> `bus.publish`),
//! live PNG screen endpoint (`/api/screen/<vm>`), and audit log endpoint (`/api/audit`).

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

/// `addr` is what the hub printed: `HOST:PORT/#token=TOKEN`.
fn http_req(addr: &str, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
    let (addr, token) = addr.split_once("/#token=").expect("token in URL");
    let mut stream = TcpStream::connect(addr).expect("connect ui server");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let body_str = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nX-XNR-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_str}",
        body_str.len()
    );
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    let (head, body_out) = resp.split_once("\r\n\r\n").unwrap();
    let status: u16 = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (status, body_out.to_string())
}

#[test]
fn demo_init_xnrsvc_full_hub_bridge_and_live_ui() {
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

    let base = std::env::temp_dir().join(format!("xnr-human-demo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let env_dir = base.join("demo_env");

    // 1. Initialize complete demo environment with one command.
    let init = Command::new(&hub_exe)
        .args(["--standalone", "--env"])
        .arg(&env_dir)
        .arg("demo-init")
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "demo-init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    // 2. Launch UI server on ephemeral port 0.
    let mut ui_child = Command::new(&hub_exe)
        .args(["--standalone", "--env"])
        .arg(&env_dir)
        .arg("--xnr")
        .arg(&xnr_exe)
        .arg("--mpy")
        .arg(&mpy_exe)
        .arg("--runner")
        .arg(&runner)
        .args(["ui", "--port", "0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ui_out = BufReader::new(ui_child.stdout.take().unwrap());
    let mut url_line = String::new();
    ui_out.read_line(&mut url_line).unwrap();
    let addr = url_line
        .trim()
        .strip_prefix("XNR_HUB_UI_URL=http://")
        .unwrap()
        .to_string();

    // 3. Guest X68000 (`XSVC_BUS.X` on `vm-ext`) calls `xnr-hub`'s `bus.publish`
    //    through the bidirectional `XNRSVC` bridge (policy + audit logged!).
    let run_xsvc = json!({
        "service_id": "vm.app.run",
        "arguments": {"vm": "vm-ext", "path": "XSVC_BUS.X", "max_frames": 60}
    })
    .to_string();
    let (st, run_body) = http_req(&addr, "POST", "/api/call", Some(&run_xsvc));
    assert_eq!(st, 200, "XSVC_BUS.X failed: {run_body}");
    let run_val: Value = serde_json::from_str(&run_body).unwrap();
    assert_eq!(run_val["exit_code"], 0, "XSVC_BUS.X exit != 0: {run_val}");

    // Verify the message published by the guest X68000 arrived on the hub message bus!
    let recv_req = json!({
        "service_id": "bus.receive",
        "arguments": {"topic": "guest", "max_messages": 4}
    })
    .to_string();
    let (st, recv_body) = http_req(&addr, "POST", "/api/call", Some(&recv_req));
    assert_eq!(st, 200);
    let recv_val: Value = serde_json::from_str(&recv_body).unwrap();
    assert_eq!(recv_val["messages"][0]["payload"]["hello"], "from-x68k");

    // 4. Live screen capture endpoint returns non-blank PNG + console + virtual timestamp
    //    even for short programs like HELLO.X that exit before frame 1 completes.
    let run_hello = json!({
        "service_id": "vm.app.run",
        "arguments": {"vm": "vm-a", "path": "HELLO.X", "max_frames": 60}
    })
    .to_string();
    let (st, hello_body) = http_req(&addr, "POST", "/api/call", Some(&run_hello));
    assert_eq!(st, 200, "HELLO.X failed: {hello_body}");
    let (st, scr_body) = http_req(&addr, "GET", "/api/screen/vm-a", None);
    assert_eq!(st, 200);
    let scr_val: Value = serde_json::from_str(&scr_body).unwrap();
    let png_b64 = scr_val["png_base64"].as_str().unwrap();
    // A 768x512 all-black PNG compresses to ~900 bytes; rendered white text produces noticeably more.
    assert!(
        scr_val["bytes"].as_u64().unwrap() > 1500,
        "HELLO.X captured screen looks blank/black ({} bytes)",
        scr_val["bytes"]
    );
    assert!(png_b64.len() > 2000);
    assert!(scr_val["console"]
        .as_str()
        .unwrap()
        .contains("HELLO FROM X68000"));
    assert!(scr_val["vm_virtual_cycles"].as_u64().unwrap() > 0);

    // 5. Audit endpoint records the `guest_xnrsvc` actor call chain.
    let (st, audit_body) = http_req(&addr, "GET", "/api/audit", None);
    assert_eq!(st, 200);
    let audit_val: Value = serde_json::from_str(&audit_body).unwrap();
    assert!(audit_val["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["actor"]["kind"] == "guest_xnrsvc" && e["service_id"] == "bus.publish"));

    // 6. Approve the demo Trial macro from UI and run the 3-VM cooperative pipeline!
    let approve_req = json!({
        "service_id": "macro.three_vm_pipeline",
        "version": "1.0.0",
        "approved_by": "human-verifier",
        "note": "verified live in UI"
    })
    .to_string();
    let (st, app_body) = http_req(&addr, "POST", "/api/approve", Some(&approve_req));
    assert_eq!(st, 200, "approve failed: {app_body}");

    let run_pipe = json!({
        "service_id": "macro.three_vm_pipeline",
        "arguments": {}
    })
    .to_string();
    let (st, pipe_body) = http_req(&addr, "POST", "/api/call", Some(&run_pipe));
    assert_eq!(st, 200, "pipeline failed: {pipe_body}");
    let pipe_val: Value = serde_json::from_str(&pipe_body).unwrap();
    assert!(pipe_val["result"]["c_console"]
        .as_str()
        .unwrap()
        .contains("C-FINAL:B:X68K-STAGE1:DATA"));

    let _ = http_req(&addr, "POST", "/api/shutdown", None);
    let _ = ui_child.wait();
    let _ = fs::remove_dir_all(&base);
}
