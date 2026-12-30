//! What a client of the hub needs to work with a running program: to see the
//! picture, to type, and to hear what was wrong with a call.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

struct Mcp {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Mcp {
    fn tool(&mut self, name: &str, arguments: Value) -> Value {
        let request = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        });
        writeln!(self.stdin, "{request}").unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"].clone()
    }

    fn call(&mut self, service_id: &str, arguments: Value) -> Value {
        self.tool(
            "service.call",
            json!({"service_id": service_id, "arguments": arguments}),
        )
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

#[test]
fn a_client_sees_the_picture_types_and_hears_what_was_wrong() {
    let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
    let xnr_exe = hub_exe.with_file_name(if cfg!(windows) { "xnr.exe" } else { "xnr" });
    if !xnr_exe.is_file() {
        eprintln!("skipping look_and_type: missing {}", xnr_exe.display());
        return;
    }
    let base = std::env::temp_dir().join(format!("xnr-look-and-type-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let init = Command::new(&hub_exe)
        .args(["--standalone", "--env"])
        .arg(&base)
        .arg("demo-init")
        .output()
        .unwrap();
    assert!(init.status.success());
    fs::write(base.join("workspace/vms/vm-a/ECHO.X"), echo_x()).unwrap();

    let mut child = Command::new(&hub_exe)
        .args(["--standalone", "--env"])
        .arg(&base)
        .arg("--xnr")
        .arg(&xnr_exe)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut mcp = Mcp {
        stdin: child.stdin.take().unwrap(),
        stdout: BufReader::new(child.stdout.take().unwrap()),
        child,
    };

    // Type to a program that waits for keys, and read what it made of them.
    let run = mcp.ok(
        "vm.app.run",
        json!({"vm": "vm-a", "path": "ECHO.X", "max_frames": 10}),
    );
    assert_eq!(run["state"], "paused");
    let typed = mcp.ok("vm.input.type", json!({"vm": "vm-a", "text": "Hi, x68k!"}));
    assert_eq!(typed["chars_typed"], 9);
    mcp.ok(
        "vm.input.key",
        json!({"vm": "vm-a", "key": "z", "action": "tap"}),
    );
    mcp.ok("vm.run_frames", json!({"vm": "vm-a", "frames": 5}));
    let console = mcp.ok("vm.console.read", json!({"vm": "vm-a"}));
    assert!(
        console["text"].as_str().unwrap().contains("Hi, x68k!z"),
        "{console}"
    );
    mcp.ok(
        "vm.input.joystick",
        json!({"vm": "vm-a", "button": "a", "action": "press"}),
    );
    mcp.ok(
        "vm.input.mouse",
        json!({"vm": "vm-a", "action": "move", "dx": -3, "dy": 4}),
    );
    mcp.ok("vm.input.clear", json!({"vm": "vm-a"}));

    // The picture is a picture, and its letters are not in the text as well.
    let seen = mcp.call("vm.screen.capture", json!({"vm": "vm-a"}));
    assert_eq!(seen["content"][1]["type"], "image");
    assert_eq!(seen["content"][1]["mimeType"], "image/png");
    assert!(seen["content"][1]["data"].as_str().unwrap().len() > 1000);
    assert_eq!(seen["structuredContent"]["png_content_index"], 1);
    assert!(seen["structuredContent"]["png_base64"].is_null());
    assert!(seen["content"][0]["text"].as_str().unwrap().len() < 1000);

    // A slip in a call is refused before the VM moves, and named.
    let before = mcp.ok("vm.console.read", json!({"vm": "vm-a"}));
    let slip = mcp.refused("vm.run_frames", json!({"vm": "vm-a", "frame": 5}));
    assert!(slip.contains("did you mean `frames`?"), "{slip}");
    assert!(slip.contains("`frames` is required"), "{slip}");
    let much = mcp.refused("vm.run_frames", json!({"vm": "vm-a", "frames": 36001}));
    assert!(much.contains("36000 or less"), "{much}");
    let after = mcp.ok("vm.console.read", json!({"vm": "vm-a"}));
    assert_eq!(before["vm_frame"], after["vm_frame"]);

    // So is a slip in the tool around it, which once was a call with no arguments.
    let around = mcp.tool(
        "service.call",
        json!({"service_id": "vm.console.read", "argument": {"vm": "vm-a"}}),
    );
    assert_eq!(around["isError"], true);
    assert!(around["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("did you mean `arguments`?"));

    drop(mcp.stdin);
    let _ = mcp.child.wait();
    let _ = fs::remove_dir_all(&base);
}
