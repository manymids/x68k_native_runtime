//! Phase 5 dynamic MCP gateway tests (`hp5_dynamic_mcp`, T-05, T-14):
//!   - MCP 2026-07-28 `notifications/tools/list_changed` + `subscriptions/listen`
//!   - Dynamic projection of Trial/Published macros alongside fixed canonical tools
//!   - Version rollback via `macro.disable` (v2.0.0 disabled -> v1.0.0 restored)
//!   - Re-testing a Disabled version (`Disabled -> Testing`)

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

struct DynMcpClient {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    notifications: Vec<Value>,
}

impl DynMcpClient {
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
            notifications: Vec::new(),
        }
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{req}").unwrap();
        stdin.flush().unwrap();
        loop {
            let mut line = String::new();
            self.stdout.read_line(&mut line).unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap();
            if msg.get("id").is_none() || msg["id"].is_null() {
                self.notifications.push(msg);
                continue;
            }
            assert_eq!(msg["id"], json!(id));
            return msg;
        }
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

    fn close(mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

impl Drop for DynMcpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn dynamic_mcp_notifications_listen_rollback_and_retest() {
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
        eprintln!("skipping dynamic_mcp: missing xnr or mpy-worker");
        return;
    }

    let base = std::env::temp_dir().join(format!("xnr-dynmcp-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let env_dir = base.join("env");
    let ws_root = base.join("workspace");
    fs::create_dir_all(&env_dir).unwrap();
    fs::create_dir_all(&ws_root).unwrap();

    let env_yaml = format!(
        r#"
schema_version: 1
env_id: phase5-dynmcp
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
vms: []
"#,
        ws_root.to_string_lossy().replace('\\', "\\\\")
    );
    fs::write(env_dir.join("env.yaml"), env_yaml).unwrap();

    // 1. Negotiate MCP 2026-07-28 and register + promote v1.0.0 to Trial.
    let mut mcp = DynMcpClient::spawn(&hub_exe, &env_dir, &xnr_exe, &mpy_exe, &runner);
    let init = mcp.rpc("initialize", json!({"protocolVersion": "2026-07-28"}));
    assert_eq!(init["result"]["protocolVersion"], "2026-07-28");
    assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
    assert_eq!(
        init["result"]["capabilities"]["subscriptions"]["listen"],
        true
    );

    mcp.tool_ok(
        "macro.register",
        json!({
            "service_id": "macro.dyn_echo",
            "version": "1.0.0",
            "title": "Echo v1",
            "source": "def main(a): return {'ver': 1, 'x': a.get('x', 0)}\n",
            "capabilities": ["macro.exec"]
        }),
    );
    // Draft is NOT projected into tools/list.
    let list0 = mcp.rpc("tools/list", json!({}))["result"]["tools"]
        .as_array()
        .unwrap()
        .clone();
    assert!(!list0.iter().any(|t| t["name"] == "macro.dyn_echo"));

    mcp.tool_ok(
        "macro.test",
        json!({"service_id": "macro.dyn_echo", "version": "1.0.0", "test_args": {"x": 5}}),
    );
    mcp.tool_ok(
        "macro.promote_trial",
        json!({"service_id": "macro.dyn_echo", "version": "1.0.0"}),
    );

    // Calling tools/list receives any queued `notifications/tools/list_changed` first.
    let list1 = mcp.rpc("tools/list", json!({}))["result"]["tools"]
        .as_array()
        .unwrap()
        .clone();
    assert!(list1.iter().any(|t| t["name"] == "macro.dyn_echo"));
    assert!(mcp
        .notifications
        .iter()
        .any(|n| n["method"] == "notifications/tools/list_changed"));

    // subscriptions/listen returns cursor and list_changed event.
    let listened = mcp.rpc("subscriptions/listen", json!({"cursor": 1}))["result"].clone();
    assert!(listened["cursor"].as_u64().unwrap() >= 2);
    assert!(!listened["events"].as_array().unwrap().is_empty());

    // Direct dynamic tool call works alongside fixed `service.call`.
    let direct_v1 = mcp.tool_ok("macro.dyn_echo", json!({"x": 7}));
    assert_eq!(direct_v1["result"], json!({"ver": 1, "x": 7}));

    // Register & test & promote v2.0.0 to Trial as well.
    mcp.tool_ok(
        "macro.register",
        json!({
            "service_id": "macro.dyn_echo",
            "version": "2.0.0",
            "title": "Echo v2",
            "source": "def main(a): return {'ver': 2, 'x': a.get('x', 0)}\n",
            "capabilities": ["macro.exec"]
        }),
    );
    mcp.tool_ok(
        "macro.test",
        json!({"service_id": "macro.dyn_echo", "version": "2.0.0", "test_args": {"x": 5}}),
    );
    mcp.tool_ok(
        "macro.promote_trial",
        json!({"service_id": "macro.dyn_echo", "version": "2.0.0"}),
    );
    mcp.close();

    // 2. Human locally approves both v1.0.0 and v2.0.0 to Published.
    for ver in ["1.0.0", "2.0.0"] {
        let out = Command::new(&hub_exe)
            .args(["--standalone", "--env"])
            .arg(&env_dir)
            .args(["approve", "macro.dyn_echo", ver, "--by", "operator"])
            .output()
            .unwrap();
        assert!(out.status.success());
    }

    // 3. New MCP session: latest Published (v2.0.0) is active; disabling v2.0.0 rolls back to v1.0.0!
    let mut mcp2 = DynMcpClient::spawn(&hub_exe, &env_dir, &xnr_exe, &mpy_exe, &runner);
    mcp2.rpc("initialize", json!({"protocolVersion": "2026-07-28"}));

    let call_v2 = mcp2.tool_ok(
        "service.call",
        json!({"service_id": "macro.dyn_echo", "arguments": {"x": 10}}),
    );
    assert_eq!(call_v2["result"]["ver"], 2);

    mcp2.tool_ok(
        "macro.disable",
        json!({"service_id": "macro.dyn_echo", "version": "2.0.0"}),
    );

    // Rollback verified: both fixed `service.call` and direct dynamic tool now invoke v1.0.0!
    let call_rolled = mcp2.tool_ok(
        "service.call",
        json!({"service_id": "macro.dyn_echo", "arguments": {"x": 10}}),
    );
    assert_eq!(call_rolled["result"]["ver"], 1);
    let direct_rolled = mcp2.tool_ok("macro.dyn_echo", json!({"x": 11}));
    assert_eq!(direct_rolled["result"]["ver"], 1);

    // Re-verifying the Disabled v2.0.0 transitions Disabled -> Testing.
    let retest = mcp2.tool_ok(
        "macro.test",
        json!({"service_id": "macro.dyn_echo", "version": "2.0.0", "test_args": {"x": 3}}),
    );
    assert_eq!(retest["lifecycle"], "testing");
    assert_eq!(retest["report"]["passed"], true);

    mcp2.close();
    let _ = fs::remove_dir_all(&base);
}
