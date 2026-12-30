//! Integration tests for `xnr worker` (JSON-RPC 2.0 over stdio, `hp1_worker`).

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

mod guest;
use guest::{exit, Code, PEA};

struct WorkerEnv {
    root: PathBuf,
}

impl WorkerEnv {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("xnr-worker-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a")).unwrap();
        fs::create_dir_all(root.join("out")).unwrap();
        fs::write(root.join("a/HELLO.X"), hello_program().file()).unwrap();
        fs::write(root.join("a/LOOP.X"), loop_program().file()).unwrap();
        Self { root }
    }

    fn spawn(&self, extra_args: &[&str]) -> WorkerClient {
        let xnr = std::env::var_os("XNR_EXE").unwrap_or_else(|| env!("CARGO_BIN_EXE_xnr").into());
        let mut cmd = Command::new(xnr);
        cmd.arg("worker")
            .args(["--vm-id", "vm-test", "--drive", "a", "--out", "out"])
            .args(extra_args)
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        WorkerClient {
            stdin: child.stdin.take().unwrap(),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
            next_id: 0,
        }
    }
}

impl Drop for WorkerEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct WorkerClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl WorkerClient {
    fn call(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        writeln!(self.stdin, "{req}").unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        let resp: Value = serde_json::from_str(&line).unwrap_or_else(|e| {
            panic!("invalid json response for {method}: {e}: {line:?}");
        });
        assert_eq!(resp["id"], json!(id));
        assert_eq!(resp["jsonrpc"], json!("2.0"));
        resp
    }

    fn ok(&mut self, method: &str, params: Value) -> Value {
        let resp = self.call(method, params);
        assert!(resp["error"].is_null(), "{method} failed: {resp}");
        let res = resp["result"].clone();
        assert_eq!(res["vm_id"], "vm-test", "{method} missing vm_id: {res}");
        assert!(
            res["vm_virtual_cycles"].is_u64(),
            "{method} missing vm_virtual_cycles: {res}"
        );
        assert!(res["vm_frame"].is_u64(), "{method} missing vm_frame: {res}");
        res
    }

    fn err(&mut self, method: &str, params: Value) -> Value {
        let resp = self.call(method, params);
        assert!(resp["error"].is_object(), "{method} should fail: {resp}");
        assert_eq!(resp["error"]["data"]["vm_id"], "vm-test");
        assert!(resp["error"]["data"]["vm_virtual_cycles"].is_u64());
        assert!(resp["error"]["data"]["vm_frame"].is_u64());
        resp["error"].clone()
    }
}

impl Drop for WorkerClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Prints "HELLO WORKER\r\n" via DOS _PRINT ($FF09) and exits 0.
fn hello_program() -> Code {
    exit(Code::default().to(PEA, "msg").put(&[0xFF09, 0x588F]), 0)
        .at("msg")
        .text(b"HELLO WORKER\r\n")
}

/// Prints "READY\r\n" then loops forever so step/frames/state/input/capture can run.
fn loop_program() -> Code {
    Code::default()
        .to(PEA, "msg")
        .put(&[0xFF09, 0x588F, 0x60FE])
        .at("msg")
        .text(b"READY\r\n")
}

#[test]
fn worker_full_lifecycle_and_timestamps() {
    let env = WorkerEnv::new("lifecycle");
    let mut client = env.spawn(&["--writable"]);

    let ping = client.ok("worker.ping", json!({}));
    assert_eq!(ping["ok"], true);
    assert_eq!(ping["state"], "idle");

    let status = client.ok("worker.status", json!({}));
    assert_eq!(status["writable"], true);
    assert_eq!(status["out_enabled"], true);

    // 1. Run HELLO.X via vm.app.run from idle worker.
    let run = client.ok(
        "vm.app.run",
        json!({"path": "HELLO.X", "max_frames": 60, "timeout": {"clock": "real", "seconds": 10.0}}),
    );
    assert_eq!(run["stop_reason"], "ended");
    assert_eq!(run["exit_code"], 0);
    assert!(run["console"].as_str().unwrap().contains("HELLO WORKER"));
    assert!(run["vm_virtual_cycles"].as_u64().unwrap() > 0);

    // 2. ABI trace & coverage should show DOS _PRINT ($FF09) and _EXIT ($FF00).
    let trace = client.ok("vm.abi.trace", json!({"count": 20}));
    assert!(!trace["calls"].as_array().unwrap().is_empty());
    let cov = client.ok("vm.abi.coverage", json!({}));
    assert!(!cov["calls"].as_array().unwrap().is_empty());

    // 3. Launch LOOP.X so we can step, run frames, wait_until, capture, input, save/load.
    let run_loop = client.ok("vm.app.run", json!({"path": "LOOP.X", "max_frames": 2}));
    assert_eq!(run_loop["stop_reason"], "frames");
    assert_eq!(run_loop["state"], "paused");

    let cons = client.ok("vm.console.read", json!({}));
    assert!(cons["text"].as_str().unwrap().contains("READY"));
    assert_eq!(cons["untrusted_data"], true);

    let wait = client.ok(
        "vm.wait_until",
        json!({
            "condition": "console_match",
            "value": "READY",
            "timeout": {"clock": "virtual", "seconds": 1.0}
        }),
    );
    assert_eq!(wait["matched"], true);

    let step = client.ok("vm.step", json!({"count": 10}));
    assert_eq!(step["steps"], 10);
    assert!(step["pc"].is_string());

    let frames = client.ok("vm.run_frames", json!({"frames": 3}));
    assert_eq!(frames["frames_used"], 3);

    let cap = client.ok(
        "vm.screen.capture",
        json!({"x": 0, "y": 0, "w": 64, "h": 32, "path": "shot.png"}),
    );
    assert_eq!(cap["width"], 64);
    assert_eq!(cap["height"], 32);
    assert!(cap["png_base64"].as_str().unwrap().len() > 20);
    assert!(env.root.join("out/shot.png").is_file());

    // Input commands.
    client.ok("vm.input.key", json!({"key": "a", "action": "press"}));
    client.ok("vm.input.key", json!({"key": "a", "action": "release"}));
    client.ok(
        "vm.input.joystick",
        json!({"port": 0, "button": "a", "action": "tap", "frames": 1}),
    );
    client.ok(
        "vm.input.mouse",
        json!({"action": "move", "dx": 4, "dy": -2}),
    );
    client.ok("vm.input.clear", json!({}));

    // State save & load.
    let saved = client.ok("vm.state.save", json!({"name": "snap1.xnr"}));
    assert!(saved["bytes"].as_u64().unwrap() > 0);
    let saved_frame = saved["vm_frame"].as_u64().unwrap();
    client.ok("vm.run_frames", json!({"frames": 5}));
    let loaded = client.ok("vm.state.load", json!({"name": "snap1.xnr"}));
    assert_eq!(loaded["vm_frame"].as_u64().unwrap(), saved_frame);

    // File write / list / read and traversal rejection.
    client.ok(
        "vm.file.write",
        json!({"path": "SUB/TEST.TXT", "data_base64": "SEVMTE8="}),
    );
    let list = client.ok("vm.file.list", json!({"path": "SUB"}));
    assert_eq!(list["entries"][0]["name"], "TEST.TXT");
    let read = client.ok("vm.file.read", json!({"path": "SUB/TEST.TXT"}));
    assert_eq!(read["data_base64"], "SEVMTE8=");
    assert_eq!(read["bytes"], 5);
    client.err("vm.file.read", json!({"path": "../out/shot.png"}));

    let bye = client.ok("worker.shutdown", json!({}));
    assert_eq!(bye["shutdown"], true);
    let status = client.child.wait().unwrap();
    assert!(status.success());
}

#[test]
fn worker_read_only_drive_rejects_file_write() {
    let env = WorkerEnv::new("ro");
    let mut client = env.spawn(&[]);
    let err = client.err(
        "vm.file.write",
        json!({"path": "BLOCKED.TXT", "data_base64": "QQ=="}),
    );
    assert!(err["message"].as_str().unwrap().contains("read-only"));
    client.ok("worker.shutdown", json!({}));
}

/// Says each key that it is given, and moves the picture with each of them.
fn echo_program() -> Code {
    // moveq #0,d0 ; trap #15 ; move.w d0,-(sp) ; _PUTCHAR ; addq.l #2,sp ; bra
    Code::default().put(&[0x7000, 0x4E4F, 0x3F00, 0xFF02, 0x548F, 0x60F4])
}

impl WorkerClient {
    fn live(&mut self, frames: u64, live: Value) -> (Value, Vec<u8>) {
        self.with_body("vm.run_frames", json!({"frames": frames, "live": live}))
    }

    fn with_body(&mut self, method: &str, params: Value) -> (Value, Vec<u8>) {
        let result = self.ok(method, params);
        let mut body = vec![0; result["body_bytes"].as_u64().unwrap() as usize];
        self.stdout.read_exact(&mut body).unwrap();
        (result, body)
    }
}

/// What persons do goes to the machine as the same keys one by one would, with or
/// without somebody who looks on.
#[test]
fn what_persons_do_comes_to_the_machine_frame_by_frame() {
    let env = WorkerEnv::new("live");
    fs::write(env.root.join("a/ECHO.X"), echo_program().file()).unwrap();
    let start = json!({"path": "ECHO.X", "max_frames": 5});
    let mut states = Vec::new();
    for picture in [true, false] {
        let mut worker = env.spawn(&[]);
        // Nothing runs yet, and that is no picture.
        assert!(worker.live(0, json!({"picture": true})).1.is_empty());
        worker.ok("vm.app.run", start.clone());
        let mut live = |frames: u64, events: Value| {
            worker
                .live(frames, json!({"events": events, "picture": picture}))
                .1
        };
        let first = live(1, json!([]));
        assert_eq!(first.len(), if picture { 16 + 768 * 512 * 2 } else { 0 });
        // Pressed and let go before the next frame: it is down for one.
        live(3, json!([["1", "k", 0x1E, true], ["1", "k", 0x1E, false]]));
        // Two persons hold B, and a stick, of which one goes away.
        live(2, json!([["1", "k", 0x2E, true], ["2", "k", 0x2E, true]]));
        live(
            2,
            json!([["1", "p", 0, 0x41], ["2", "p", 0, 0x02], ["1", "gone"]]),
        );
        live(2, json!([["2", "gone"]]));
        worker.ok("vm.state.save", json!({"name": "live.state"}));
        states.push(fs::read(env.root.join("out/live.state")).unwrap());
        let text = worker.ok("vm.console.read", json!({}));
        assert!(text["text"].as_str().unwrap().starts_with("ab"), "{text}");
    }
    assert!(states[0] == states[1], "to look on changes the machine");

    let mut worker = env.spawn(&[]);
    worker.ok("vm.app.run", start.clone());
    worker.ok("vm.run_frames", json!({"frames": 1}));
    worker.ok("vm.input.key", json!({"key": "a", "action": "press"}));
    worker.ok("vm.run_frames", json!({"frames": 1}));
    worker.ok("vm.input.key", json!({"key": "a", "action": "release"}));
    worker.ok("vm.run_frames", json!({"frames": 2}));
    worker.ok("vm.state.save", json!({"name": "one.state"}));
    let one = fs::read(env.root.join("out/one.state")).unwrap();
    worker.ok("vm.app.run", start);
    let events = json!([["1", "k", 0x1E, true], ["1", "k", 0x1E, false]]);
    worker.live(1, json!({"picture": true}));
    worker.live(3, json!({"events": events, "picture": true}));
    worker.ok("vm.state.save", json!({"name": "live.state"}));
    assert!(one == fs::read(env.root.join("out/live.state")).unwrap());

    // All is let go of without a frame, and what is no event is refused whole.
    let held = json!({"events": [["1", "k", 0x1E, true], ["1", "b", 1]]});
    worker.live(1, held);
    worker.live(0, json!({"release": true}));
    worker.ok("vm.run_frames", json!({"frames": 30}));
    let typed = worker.ok("vm.console.read", json!({}))["text"].clone();
    assert!(typed.as_str().unwrap().starts_with("aa"), "{typed}");
    for wrong in [
        json!(["1", "k", 0x80, true]),
        json!(["1", "p", 2, 0]),
        json!([1]),
    ] {
        let live = json!({"events": [["1", "k", 0x1E, true], wrong]});
        worker.err("vm.run_frames", json!({"frames": 1, "live": live}));
    }
    assert_eq!(worker.live(1, json!({})).0["body_bytes"], 0);
}

/// Plays one tone for ever, but does not begin before a key.
fn tone_program() -> Code {
    let mut code = Code::default().put(&[0xFF08]); // _GETC
    let chip = [(0x20, 0xC7), (0x28, 0x4A), (0x08, 0x78)];
    let slots =
        [0, 8, 16, 24].map(|slot| [(0x40 + slot, 1), (0x80 + slot, 0x1F), (0xE0 + slot, 0x0F)]);
    for (register, value) in slots.as_flattened().iter().chain(&chip) {
        // _OPMSET of D2 into the register of D1.
        code = code.put(&[0x323C, *register, 0x343C, *value, 0x7068, 0x4E4F]);
    }
    code.at("end").to(0x6000, "end")
}

/// The sound is as long as the time of the machine that it is of, and to make it
/// changes nothing for the machine.
#[test]
fn sound_is_as_long_as_the_time_of_the_machine() {
    let env = WorkerEnv::new("sound");
    fs::write(env.root.join("a/TONE.X"), tone_program().file()).unwrap();
    let key = json!([["1", "k", 0x1E, true]]);
    let mut states = Vec::new();
    for sound in [true, false] {
        let mut worker = env.spawn(&[]);
        assert!(worker.live(0, json!({"sound": sound})).1.is_empty());
        let run = worker.ok("vm.app.run", json!({"path": "TONE.X", "max_frames": 5}));
        let began = run["vm_virtual_cycles"].as_u64().unwrap();
        let mut heard: Vec<i16> = Vec::new();
        let mut live = |frames: u64, events: &Value| {
            let ask = json!({"events": events, "sound": sound, "picture": true});
            let (said, body) = worker.live(frames, ask);
            let length = said["sound_bytes"].as_u64().unwrap() as usize;
            let (tone, picture) = body.split_at(length);
            assert!(picture.is_empty() || picture.starts_with(b"XNRP"));
            if let Some((head, tone)) = tone.split_first_chunk::<16>() {
                assert_eq!(head[..8], *b"XNRS\x24\xF4\0\0");
                assert_eq!(head[12..], (tone.len() as u32).to_le_bytes());
                let halves = tone.chunks(2);
                heard.extend(halves.map(|half| i16::from_le_bytes([half[0], half[1]])));
            }
            // 160 cycles are a sample.
            let now = said["vm_virtual_cycles"].as_u64().unwrap();
            let length = now.div_ceil(160) - began / 160;
            assert_eq!(heard.len() as u64, if sound { length * 2 } else { 0 });
            heard.iter().any(|half| half.unsigned_abs() > 100)
        };
        assert!(!live(3, &json!([])));
        live(1, &key);
        assert_eq!(live(20, &json!([])), sound);
        // What runs between two calls is heard by the next, also without a frame.
        worker.ok("vm.run_frames", json!({"frames": 7}));
        let (said, body) = worker.live(0, json!({"sound": sound}));
        let now = said["vm_virtual_cycles"].as_u64().unwrap();
        let more = (now.div_ceil(160) - began / 160) * 4 - heard.len() as u64 * 2;
        assert_eq!(body.len() as u64, if sound { 16 + more } else { 0 });
        // The tone goes on after a pause, in which the machine stands still.
        assert_eq!(worker.live(0, json!({"release": true})).1.len(), 0);
        worker.ok("worker.status", json!({}));
        let (_, body) = worker.live(3, json!({"sound": sound}));
        assert_eq!(body.iter().skip(16).any(|byte| *byte != 0), sound);
        // What it does while nobody listens is not told later.
        assert_eq!(worker.live(1, json!({})).1.len(), 0);
        worker.ok("vm.run_frames", json!({"frames": 9}));
        let (_, body) = worker.live(3, json!({"sound": sound}));
        assert_eq!(body.is_empty(), !sound);
        assert!(body.len() < 16 + 4 * 1_300 * 3);
        worker.ok("vm.state.save", json!({"name": "tone.state"}));
        states.push(fs::read(env.root.join("out/tone.state")).unwrap());
        // The time of the machine goes back, and the sound begins anew.
        worker.live(5, json!({"sound": sound}));
        worker.ok("vm.state.load", json!({"name": "tone.state"}));
        let (_, body) = worker.live(1, json!({"sound": sound}));
        assert_eq!(body.is_empty(), !sound);
    }
    assert!(states[0] == states[1], "to listen changes the machine");
}

#[test]
fn a_state_is_saved_as_often_as_one_likes_and_goes_on_in_another_worker() {
    let env = WorkerEnv::new("resume");
    // Fills 1 MB with what can not be packed, and then says each key:
    // lea end(pc),a0 ; move.l #$40000,d1 ; addi.l #$9E3779B9,d0 ; move.l d0,(a0)+ ;
    // subq.l #1,d1 ; bne
    let program = Code::default()
        .to(0x41FA, "end")
        .put(&[0x223C, 0x0004, 0x0000, 0x0680, 0x9E37, 0x79B9, 0x20C0])
        .put(&[0x5381, 0x66F4])
        .put(&[0x7000, 0x4E4F, 0x3F00, 0xFF02, 0x548F, 0x60F4])
        .at("end");
    fs::write(env.root.join("a/ECHO.X"), program.file()).unwrap();
    let start = json!({"path": "ECHO.X", "max_frames": 200});
    let mut worker = env.spawn(&[]);
    worker.err("worker.state", json!({}));
    worker.ok("vm.app.run", start);
    worker.ok("vm.input.type", json!({"text": "ab"}));
    worker.ok("vm.run_frames", json!({"frames": 20}));
    // One name is one file, however often: 300 of them are more than the quota.
    let mut all = 0;
    for _ in 0..300 {
        let saved = worker.ok("vm.state.save", json!({"name": "s"}));
        all += saved["bytes"].as_u64().unwrap();
    }
    assert!(all > 256 << 20, "{all}");
    let names = fs::read_dir(env.root.join("out")).unwrap();
    let names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names, ["s"]);

    let (about, state) = worker.with_body("worker.state", json!({}));
    assert_eq!(about["program"], "ECHO.X");
    assert!(state == fs::read(env.root.join("out/s")).unwrap());
    let file = env.root.join("kept");
    fs::write(&file, [b"{}\n", &state[..]].concat()).unwrap();
    worker.ok("vm.run_frames", json!({"frames": 30}));
    let on = worker.with_body("worker.state", json!({})).1;

    let resume = json!({"path": "ECHO.X", "file": file});
    let mut other = env.spawn(&[]);
    let there = other.ok("worker.resume", resume.clone());
    // Not one frame of the new start was run.
    assert_eq!(there["vm_virtual_cycles"], about["vm_virtual_cycles"]);
    assert_eq!(there["state"], "paused");
    assert!(state == other.with_body("worker.state", json!({})).1);
    other.ok("vm.run_frames", json!({"frames": 30}));
    assert!(on == other.with_body("worker.state", json!({})).1);

    // Of another program it is refused.
    let wrong = json!({"path": "LOOP.X", "file": file});
    other.err("worker.resume", wrong);
    other.err("worker.resume", json!({"path": "ECHO.X"}));
}
