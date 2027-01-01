//! A VM behind which runs an ARCL v0.6 MCP server instead of an `xnr worker`.
//! Without ROMs, the server is `xnr mcp` itself; goose and openMSX are tried when
//! the environment says where they are (`XNR_ARCL_GOOSE`, `XNR_ARCL_OPENMSX`).

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Mcp {
    fn start(hub_exe: &Path, env: &Path, xnr_exe: &Path) -> Self {
        let mut child = Command::new(hub_exe)
            .args(["--standalone", "--env"])
            .arg(env)
            .arg("--xnr")
            .arg(xnr_exe)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            stdin: child.stdin.take(),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }

    fn call(&mut self, service_id: &str, arguments: Value) -> Value {
        let request = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "service.call", "arguments": {"service_id": service_id, "arguments": arguments}}
        });
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{request}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"].clone()
    }

    fn ok(&mut self, service_id: &str, arguments: Value) -> Value {
        let result = self.call(service_id, arguments);
        assert!(result["isError"].is_null(), "{service_id}: {result}");
        result["structuredContent"].clone()
    }

    fn refused(&mut self, service_id: &str, arguments: Value) -> String {
        let result = self.call(service_id, arguments);
        assert_eq!(result["isError"], true, "{service_id}: {result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    fn console(&mut self, vm: &str) -> String {
        let read = self.ok("vm.console.read", json!({"vm": vm}));
        read["text"].as_str().unwrap().to_string()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let began = Instant::now();
        while matches!(self.child.try_wait(), Ok(None)) && began.elapsed() < Duration::from_secs(20)
        {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Writes each key that comes, for ever: _GETC, _PUTCHAR.
fn echo_x() -> Vec<u8> {
    let code: [u16; 5] = [0xFF08, 0x3F00, 0xFF02, 0x548F, 0x60F6];
    let mut file = b"HU\0\0".to_vec();
    for long in [0u32, 0, code.len() as u32 * 2, 0, 0, 0, 0] {
        file.extend(long.to_be_bytes());
    }
    file.resize(64, 0);
    file.extend(code.iter().flat_map(|word| word.to_be_bytes()));
    file
}

fn exes() -> Option<(PathBuf, PathBuf)> {
    let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
    let xnr_exe = hub_exe.with_file_name(if cfg!(windows) { "xnr.exe" } else { "xnr" });
    if !xnr_exe.is_file() {
        eprintln!("skipping: missing {}", xnr_exe.display());
        return None;
    }
    Some((hub_exe, xnr_exe))
}

/// An environment with one VM of each backend given, as JSON.
fn environment(name: &str, vms: Value) -> PathBuf {
    let base = std::env::temp_dir().join(format!("xnr-arcl-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("workspace")).unwrap();
    let env = json!({
        "schema_version": 1,
        "env_id": "arcl-test",
        "workspace_root": base.join("workspace"),
        "default_profile": "x68k-10mhz-base",
        "limits": {"max_vms": 4, "job_timeout_seconds": 60, "macro_timeout_seconds": 15,
                   "max_artifact_bytes": 16777216, "max_bus_messages": 64},
        "capabilities_allowed": ["env.*", "vm.*", "vm.arcl", "job.*"],
        "vms": vms,
    });
    fs::write(base.join("env.yaml"), env.to_string()).unwrap();
    base
}

#[test]
fn a_vm_is_driven_through_an_arcl_server() {
    let Some((hub_exe, xnr_exe)) = exes() else {
        return;
    };
    let xnr = xnr_exe.to_string_lossy().to_string();
    let command = json!([
        xnr, "mcp", "--layers", "l0,l1,l2", "--out", "{out}", "--drive", "{work}", "ECHO.X"
    ]);
    let base = environment(
        "xnr",
        json!([
            {"vm_id": "arc", "profile": "x68k-10mhz-base", "backend": {"kind": "arcl", "command": command}},
            {"vm_id": "old", "profile": "x68k-10mhz-base"}
        ]),
    );
    let work = base.join("workspace/vms/arc");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("ECHO.X"), echo_x()).unwrap();
    let mut mcp = Mcp::start(&hub_exe, &base, &xnr_exe);

    // It starts with env.vm.start, and says what it is.
    let started = mcp.ok("env.vm.start", json!({"vm_id": "arc"}));
    let status = &started["status"];
    assert_eq!(status["machine"], "x68k", "{started}");
    assert_eq!(status["backend"], "arcl");
    assert_eq!(status["arcl_spec"], "0.6");
    assert_eq!(status["program"], "arcl:x68k");
    assert!(status["tools"]
        .as_array()
        .unwrap()
        .contains(&json!("x68k_calls")));
    let list = mcp.ok("env.vm.list", json!({}));
    let arc = list["vms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|vm| vm["vm_id"] == "arc");
    assert_eq!(arc.unwrap()["backend"], "arcl");

    // Time goes on in slices, and the frames add up.
    let ran = mcp.ok("vm.run_frames", json!({"vm": "arc", "frames": 30}));
    assert_eq!(ran["frames_used"], 30, "{ran}");
    assert_eq!(ran["stop_reason"], "frames");
    assert_eq!(ran["state"], "paused");
    let frame = ran["vm_frame"].as_u64().unwrap();
    assert!(frame >= 30, "{ran}");

    // Keys: a tap holds for `frames` and lets go for one more.
    let tap = mcp.ok(
        "vm.input.key",
        json!({"vm": "arc", "key": "A", "action": "tap", "frames": 3}),
    );
    assert_eq!(tap["frames_used"], 4, "{tap}");
    let typed = mcp.ok("vm.input.type", json!({"vm": "arc", "text": "bc"}));
    assert_eq!(typed["chars_typed"], 2, "{typed}");
    mcp.ok("vm.run_frames", json!({"vm": "arc", "frames": 5}));
    assert!(mcp.console("arc").contains("abc"), "{}", mcp.console("arc"));
    mcp.ok(
        "vm.input.joystick",
        json!({"vm": "arc", "button": "a", "action": "press"}),
    );
    mcp.ok(
        "vm.input.mouse",
        json!({"vm": "arc", "action": "move", "dx": 2, "dy": -1}),
    );
    mcp.ok("vm.input.clear", json!({"vm": "arc"}));

    // The picture is a PNG, as that of a worker.
    let seen = mcp.call(
        "vm.screen.capture",
        json!({"vm": "arc", "path": "shot.png"}),
    );
    assert_eq!(seen["content"][1]["mimeType"], "image/png", "{seen}");
    assert!(seen["content"][1]["data"].as_str().unwrap().len() > 100);
    assert_eq!(seen["structuredContent"]["source_width"], 768);
    let shot = fs::read(base.join("instances/arc/snapshots/shot.png")).unwrap();
    assert_eq!(&shot[1..4], b"PNG");

    // A named state, and the machine as it was.
    let saved = mcp.ok("vm.state.save", json!({"vm": "arc", "name": "before-d"}));
    assert_eq!(saved["slot"], "before-d", "{saved}");
    mcp.ok("vm.input.type", json!({"vm": "arc", "text": "d"}));
    mcp.ok("vm.run_frames", json!({"vm": "arc", "frames": 3}));
    assert!(mcp.console("arc").contains("abcd"));
    mcp.ok("vm.state.load", json!({"vm": "arc", "name": "before-d"}));
    let back = mcp.console("arc");
    assert!(back.contains("abc") && !back.contains("abcd"), "{back}");
    let bad = mcp.refused("vm.state.save", json!({"vm": "arc", "name": "a.b"}));
    assert!(bad.contains("letters, digits"), "{bad}");

    // Waits: for new text, which ARCL finds itself, and with a virtual limit.
    mcp.ok(
        "vm.input.key",
        json!({"vm": "arc", "key": "z", "action": "press"}),
    );
    let waited = mcp.ok(
        "vm.wait_until",
        json!({"vm": "arc", "condition": "text", "value": "z", "timeout": {"clock": "virtual", "seconds": 2}}),
    );
    assert_eq!(
        (&waited["matched"], &waited["stop_reason"]),
        (&json!(true), &json!("text")),
        "{waited}"
    );
    mcp.ok(
        "vm.input.key",
        json!({"vm": "arc", "key": "z", "action": "release"}),
    );
    let none = mcp.ok(
        "vm.wait_until",
        json!({"vm": "arc", "condition": "text", "value": "never", "timeout": {"clock": "virtual", "seconds": 0.5}}),
    );
    assert_eq!(none["matched"], false, "{none}");
    assert_eq!(none["stop_reason"], "virtual_time_limit", "{none}");
    let changed = mcp.ok(
        "vm.wait_until",
        json!({"vm": "arc", "condition": "screen_stable", "stable_frames": 3, "timeout": {"clock": "virtual", "seconds": 5}}),
    );
    assert_eq!(changed["stop_reason"], "screen_stable", "{changed}");

    // vm.act: type, wait, and see what is new.
    let act = mcp.ok("vm.act", json!({"vm": "arc", "steps": [{"type": "xy"}]}));
    assert!(act["text"].as_str().unwrap().contains("xy"), "{act}");
    assert_eq!(act["stopped_by"], "still", "{act}");

    // Steps of the processor, which the hub has no service of its own for.
    let stepped = mcp.ok(
        "vm.arcl.call",
        json!({"vm": "arc", "tool": "arcl_step", "args": {"count": 3}}),
    );
    assert_eq!(stepped["result"]["steps"], 3, "{stepped}");
    assert!(stepped["result"]["pc"].as_str().unwrap().starts_with("0x"));

    // The tools of the server, machine-specific ones too.
    let raw = mcp.ok("vm.arcl.call", json!({"vm": "arc", "tool": "arcl_status"}));
    assert_eq!(raw["result"]["machine"], "x68k", "{raw}");
    assert_eq!(raw["result"]["arcl_spec"], "0.6");
    let calls = mcp.ok(
        "vm.arcl.call",
        json!({"vm": "arc", "tool": "x68k_calls", "args": {"count": 3}}),
    );
    assert!(calls["result"]["calls"].is_array(), "{calls}");
    let picture = mcp.call(
        "vm.arcl.call",
        json!({"vm": "arc", "tool": "arcl_screenshot"}),
    );
    assert_eq!(picture["content"][1]["mimeType"], "image/png", "{picture}");
    let missing = mcp.refused("vm.arcl.call", json!({"vm": "arc", "tool": "msx_vdp"}));
    assert!(missing.contains("no tool `msx_vdp`"), "{missing}");
    let wrong = mcp.refused(
        "vm.arcl.call",
        json!({"vm": "arc", "tool": "arcl_read_mem", "args": {"address": "100"}}),
    );
    assert!(wrong.contains("bad_argument"), "{wrong}");
    let worker = mcp.refused("vm.arcl.call", json!({"vm": "old", "tool": "arcl_status"}));
    assert!(worker.contains("backend is arcl"), "{worker}");

    // What ARCL has no counterpart for is refused, and the VM goes on.
    let run = mcp.refused("vm.app.run", json!({"vm": "arc", "path": "ECHO.X"}));
    assert!(run.contains("unsupported for backend arcl"), "{run}");
    let file = mcp.refused("vm.file.list", json!({"vm": "arc"}));
    assert!(file.contains("unsupported for backend arcl"), "{file}");
    mcp.ok("vm.run_frames", json!({"vm": "arc", "frames": 1}));

    // Stopped, it is kept, and goes on from there in a new server.
    let before = mcp.console("arc");
    let stopped = mcp.ok("env.vm.stop", json!({"vm_id": "arc"}));
    assert_eq!(stopped["saved"], true, "{stopped}");
    let resumed = mcp.ok("env.vm.resume", json!({"vm_id": "arc"}));
    assert_eq!(resumed["program"], "arcl:x68k", "{resumed}");
    assert_eq!(mcp.console("arc"), before);
    mcp.ok("vm.input.type", json!({"vm": "arc", "text": "w"}));
    mcp.ok("vm.run_frames", json!({"vm": "arc", "frames": 3}));
    assert!(mcp.console("arc").contains("xyw"), "{}", mcp.console("arc"));

    drop(mcp);
    let _ = fs::remove_dir_all(&base);
}

/// What a live backend needs: its command and the folder to run in.
fn live(name: &str, command: Value, cwd: Option<&str>, env: Value) {
    let Some((hub_exe, xnr_exe)) = exes() else {
        return;
    };
    let mut backend = json!({"kind": "arcl", "command": command, "env": env});
    if let Some(cwd) = cwd {
        backend["cwd"] = cwd.into();
    }
    let base = environment(
        name,
        json!([{"vm_id": "live", "profile": "x68k-10mhz-base", "backend": backend}]),
    );
    let mut mcp = Mcp::start(&hub_exe, &base, &xnr_exe);
    let started = mcp.ok("env.vm.start", json!({"vm_id": "live"}));
    eprintln!("{name}: {}", started["status"]);
    assert_eq!(started["status"]["arcl_spec"], "0.6", "{started}");
    // MSX's C-BIOS takes some 230 frames to its prompt.
    let ran = mcp.ok("vm.run_frames", json!({"vm": "live", "frames": 300}));
    assert_eq!(ran["frames_used"], 300, "{ran}");
    let seen = mcp.call("vm.screen.capture", json!({"vm": "live"}));
    assert_eq!(seen["content"][1]["mimeType"], "image/png", "{seen}");
    let tap = mcp.ok(
        "vm.input.key",
        json!({"vm": "live", "key": "space", "action": "tap"}),
    );
    assert_eq!(tap["frames_used"], 3, "{tap}");
    let saved = mcp.ok("vm.state.save", json!({"vm": "live", "name": "hub-test"}));
    mcp.ok("vm.run_frames", json!({"vm": "live", "frames": 30}));
    let loaded = mcp.ok("vm.state.load", json!({"vm": "live", "name": "hub-test"}));
    eprintln!("{name}: saved {saved} loaded {loaded}");
    let raw = mcp.ok("vm.arcl.call", json!({"vm": "live", "tool": "arcl_status"}));
    eprintln!("{name}: tools {}", raw["result"]["features"]);
    let console = mcp.call("vm.console.read", json!({"vm": "live"}));
    eprintln!("{name}: console {}", console["content"][0]["text"]);
    let stopped = mcp.ok("env.vm.stop", json!({"vm_id": "live"}));
    eprintln!("{name}: stopped {stopped}");
    if stopped["saved"] == true {
        let resumed = mcp.ok("env.vm.resume", json!({"vm_id": "live"}));
        eprintln!("{name}: resumed {resumed}");
        mcp.ok("vm.run_frames", json!({"vm": "live", "frames": 10}));
    }
    drop(mcp);
    let _ = fs::remove_dir_all(&base);
}

/// `XNR_ARCL_GOOSE` is a JSON list: the command line of goose's ARCL server.
#[test]
#[ignore = "needs goose: set XNR_ARCL_GOOSE"]
fn goose_is_driven_through_its_arcl_server() {
    let command: Value = serde_json::from_str(&std::env::var("XNR_ARCL_GOOSE").unwrap()).unwrap();
    live("goose", command, None, json!({}));
}

/// `XNR_ARCL_OPENMSX` is a JSON object: `command`, and `env` and `cwd` if need be.
#[test]
#[ignore = "needs openMSX: set XNR_ARCL_OPENMSX"]
fn openmsx_is_driven_through_its_arcl_server() {
    let given: Value = serde_json::from_str(&std::env::var("XNR_ARCL_OPENMSX").unwrap()).unwrap();
    live(
        "openmsx",
        given["command"].clone(),
        given["cwd"].as_str(),
        given.get("env").cloned().unwrap_or(json!({})),
    );
}
