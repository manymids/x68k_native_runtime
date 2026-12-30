//! Integration test for the local management & approval UI (`hp5_gui_approve`, Q-10).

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
        .set_read_timeout(Some(Duration::from_secs(5)))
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

/// The status of a request with just these headers.
fn status_of(at: &str, request: &str, headers: &[(&str, &str)], body: &str) -> u16 {
    let mut stream = TcpStream::connect(at).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut text = format!("{request} HTTP/1.1\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    write!(stream, "{text}\r\n{body}").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[test]
fn gui_serves_contract_forms_review_diff_and_human_approval() {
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

    let base = std::env::temp_dir().join(format!("xnr-gui-approve-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let env_dir = base.join("env");
    let ws_root = base.join("workspace");
    fs::create_dir_all(&env_dir).unwrap();
    fs::create_dir_all(&ws_root).unwrap();

    let env_yaml = format!(
        r#"
schema_version: 1
env_id: phase5-gui
workspace_root: "{}"
default_profile: x68k-10mhz-base
limits:
  max_vms: 2
  job_timeout_seconds: 30
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 64
capabilities_allowed:
  - env.*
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

    // Prepare a Trial macro via MCP first.
    let mut mcp_child = Command::new(&hub_exe)
        .args(["--standalone", "--env"])
        .arg(&env_dir)
        .arg("--xnr")
        .arg(&xnr_exe)
        .arg("--mpy")
        .arg(&mpy_exe)
        .arg("--runner")
        .arg(&runner)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = mcp_child.stdin.take().unwrap();
        let mut stdout = BufReader::new(mcp_child.stdout.take().unwrap());
        for (id, name, args) in [
            (
                1,
                "macro.register",
                json!({
                    "service_id": "macro.gui_demo",
                    "version": "1.0.0",
                    "title": "GUI Demo Macro",
                    "source": "def main(a): return {'ok': True}\n",
                    "capabilities": ["macro.exec"]
                }),
            ),
            (
                2,
                "macro.test",
                json!({
                    "service_id": "macro.gui_demo",
                    "version": "1.0.0",
                    "test_args": {},
                    "expected_source": "human_baseline"
                }),
            ),
            (
                3,
                "macro.promote_trial",
                json!({"service_id": "macro.gui_demo", "version": "1.0.0"}),
            ),
        ] {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": {"name": name, "arguments": args}
            });
            writeln!(stdin, "{req}").unwrap();
            stdin.flush().unwrap();
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
        }
    }
    let _ = mcp_child.wait();

    // Start local GUI server on ephemeral port 0.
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

    // 1. HTML UI page loads.
    let (st, html) = http_req(&addr, "GET", "/", None);
    assert_eq!(st, 200);
    assert!(html.contains("Trial &rarr; Published Human Approval"));

    // 2. VM switcher & service catalog endpoints work.
    let (st, vms_body) = http_req(&addr, "GET", "/api/vms", None);
    assert_eq!(st, 200);
    let vms: Value = serde_json::from_str(&vms_body).unwrap();
    assert_eq!(vms["vms"][0]["vm_id"], "vm-a");

    // 3. Review bundle shows source, diff, test_report, and expected_source.
    let (st, rev_body) = http_req(&addr, "GET", "/api/review/macro.gui_demo/1.0.0", None);
    assert_eq!(st, 200);
    let rev: Value = serde_json::from_str(&rev_body).unwrap();
    assert_eq!(rev["test_report"]["passed"], true);
    assert_eq!(rev["test_report"]["expected_source"], "human_baseline");
    assert!(rev["diff"].as_str().unwrap().contains("+ def main(a):"));

    // 4. Human approval via GUI promotes Trial -> Published and persists approval.json.
    let approve_payload = json!({
        "service_id": "macro.gui_demo",
        "version": "1.0.0",
        "approved_by": "gui-reviewer",
        "note": "approved via local UI"
    })
    .to_string();
    // Nobody else can: not another site, not under another name, not without the token.
    let (at, token) = addr.split_once("/#token=").unwrap();
    assert_eq!(token.len(), 64);
    let port = at.rsplit_once(':').unwrap().1;
    let own = format!("http://{at}");
    let localhost = format!("localhost:{port}");
    let rebound = format!("evil.example:{port}");
    let refused: [&[(&str, &str)]; 6] = [
        &[("Host", at)],
        &[("Host", at), ("X-XNR-Token", "0")],
        &[("Host", at), ("Origin", &own)],
        &[
            ("Host", at),
            ("X-XNR-Token", token),
            ("Origin", "https://evil.example"),
        ],
        &[("Host", at), ("X-XNR-Token", token), ("Origin", "null")],
        &[("Host", &rebound), ("X-XNR-Token", token)],
    ];
    for headers in refused {
        for request in ["POST /api/approve", "POST /api/call", "POST /api/shutdown"] {
            let status = status_of(at, request, headers, &approve_payload);
            assert_eq!(status, 403, "{request} {headers:?}");
        }
        assert_eq!(status_of(at, "GET /api/vms", headers, ""), 403);
    }
    let (_, still) = http_req(&addr, "GET", "/api/trials", None);
    assert!(still.contains("macro.gui_demo"), "still Trial: {still}");
    for (host, origin) in [
        (at, own.clone()),
        (localhost.as_str(), format!("http://{localhost}")),
    ] {
        let headers = [("Host", host), ("Origin", &origin), ("X-XNR-Token", token)];
        assert_eq!(status_of(at, "GET /api/vms", &headers, ""), 200);
    }
    // The page opens without the token, but does not give it away.
    assert_eq!(status_of(at, "GET /", &[("Host", at)], ""), 200);
    assert!(!html.contains(token));

    let (st, app_body) = http_req(&addr, "POST", "/api/approve", Some(&approve_payload));
    assert_eq!(st, 200, "approve failed: {app_body}");
    let app: Value = serde_json::from_str(&app_body).unwrap();
    assert_eq!(app["contract"]["lifecycle"], "published");
    assert!(env_dir
        .join("registry/macro.gui_demo/v1.0.0/approval.json")
        .is_file());

    // 5. Execute the newly approved Published macro from GUI /api/call.
    let call_payload = json!({
        "service_id": "macro.gui_demo",
        "arguments": {}
    })
    .to_string();
    let (st, call_body) = http_req(&addr, "POST", "/api/call", Some(&call_payload));
    assert_eq!(st, 200, "call failed: {call_body}");
    let call_val: Value = serde_json::from_str(&call_body).unwrap();
    assert_eq!(call_val["result"]["ok"], true);

    let _ = http_req(&addr, "POST", "/api/shutdown", None);
    let _ = ui_child.wait();
    let _ = fs::remove_dir_all(&base);
}
