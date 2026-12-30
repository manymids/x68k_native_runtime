//! That a hub does several things at one time: a program that runs holds up
//! nobody, jobs can be waited for and cancelled, and calls that go round in a
//! circle are refused and do not hang.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Longer than anything here takes. What hangs fails.
const PATIENCE: Duration = Duration::from_secs(20);
/// A call that does not wait for a running program. It is some milliseconds, but
/// the computer that runs the tests may have much to do.
const SOON: Duration = Duration::from_secs(1);

struct Hub {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
    early: HashMap<u64, Value>,
    last: u64,
    base: PathBuf,
}

impl Hub {
    fn start(name: &str) -> Option<Self> {
        let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
        let xnr_exe = xnr_exe();
        if !xnr_exe.is_file() {
            eprintln!("skipping {name}: missing {}", xnr_exe.display());
            return None;
        }
        let base = std::env::temp_dir().join(format!("xnr-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        for vm in ["vm-a", "vm-b"] {
            fs::create_dir_all(base.join("workspace/vms").join(vm)).unwrap();
        }
        fs::write(base.join("env.yaml"), env_yaml(&base)).unwrap();
        let mut child = Command::new(hub_exe)
            .current_dir(repo_root())
            .args(["--standalone", "--env"])
            .arg(&base)
            .arg("--xnr")
            .arg(xnr_exe)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                let _ = sender.send(serde_json::from_str(&line).unwrap());
            }
        });
        Some(Self {
            stdin: child.stdin.take(),
            child,
            lines,
            early: HashMap::new(),
            last: 0,
            base,
        })
    }

    fn put(&self, vm: &str, name: &str, bytes: &[u8]) {
        let dir = self.base.join("workspace/vms").join(vm);
        fs::write(dir.join(name), bytes).unwrap();
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.stdin.as_mut().unwrap(), "{message}").unwrap();
    }

    fn ask_tool(&mut self, name: &str, arguments: Value) -> u64 {
        self.last += 1;
        let id = self.last;
        self.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        }));
        id
    }

    fn ask(&mut self, service_id: &str, arguments: Value) -> u64 {
        let arguments = json!({"service_id": service_id, "arguments": arguments});
        self.ask_tool("service.call", arguments)
    }

    /// The answer to a request, whenever it comes.
    fn answer(&mut self, id: u64) -> Result<Value, String> {
        let deadline = Instant::now() + PATIENCE;
        let result = loop {
            if let Some(result) = self.early.remove(&id) {
                break result;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let message = self.lines.recv_timeout(left).expect("an answer in time");
            if let Some(id) = message["id"].as_u64() {
                self.early.insert(id, message["result"].clone());
            }
        };
        if result["isError"] == true {
            Err(result["content"][0]["text"].as_str().unwrap().to_string())
        } else {
            Ok(result["structuredContent"].clone())
        }
    }

    fn call(&mut self, service_id: &str, arguments: Value) -> Result<Value, String> {
        let id = self.ask(service_id, arguments);
        self.answer(id)
    }

    fn ok(&mut self, service_id: &str, arguments: Value) -> Value {
        self.call(service_id, arguments)
            .unwrap_or_else(|why| panic!("{service_id}: {why}"))
    }

    fn soon(&mut self, service_id: &str, arguments: Value) -> Value {
        let asked = Instant::now();
        let body = self.ok(service_id, arguments);
        let took = asked.elapsed();
        assert!(took < SOON, "{service_id} took {took:?}");
        body
    }

    fn detach(&mut self, service_id: &str, arguments: Value) -> String {
        let id = self.ask_tool(
            "service.call",
            json!({"service_id": service_id, "arguments": arguments, "detach": true}),
        );
        let body = self.answer(id).unwrap();
        body["job_id"].as_str().unwrap().to_string()
    }

    fn wait(&mut self, job_id: &str) -> Value {
        self.ok(
            "job.wait",
            json!({"job_id": job_id, "timeout": {"clock": "real", "seconds": 15}}),
        )
    }

    fn end(mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn xnr_exe() -> PathBuf {
    let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
    hub_exe.with_file_name(if cfg!(windows) { "xnr.exe" } else { "xnr" })
}

fn env_yaml(base: &std::path::Path) -> String {
    let root = base.join("workspace").display().to_string();
    let root = root.replace('\\', "/");
    ENV_YAML.replace("@ROOT@", &root)
}

const ENV_YAML: &str = r#"
schema_version: 1
env_id: concurrency
workspace_root: "@ROOT@"
default_profile: x68k-ext-lab
limits:
  max_vms: 4
  job_timeout_seconds: 60
  macro_timeout_seconds: 15
  max_artifact_bytes: 16777216
  max_bus_messages: 16
capabilities_allowed:
  - env.*
  - vm.*
  - bus.*
  - job.*
  - macro.*
vms:
  - vm_id: vm-a
    profile: x68k-ext-lab
    memory_mb: 2
    clock_mhz: 10
  - vm_id: vm-b
    profile: x68k-ext-lab
    memory_mb: 2
    clock_mhz: 10
"#;

fn x_file(code: &[u16]) -> Vec<u8> {
    let mut file = b"HU\0\0".to_vec();
    for long in [0u32, 0, code.len() as u32 * 2, 0, 0, 0, 0] {
        file.extend(long.to_be_bytes());
    }
    file.resize(64, 0);
    file.extend(code.iter().flat_map(|word| word.to_be_bytes()));
    file
}

/// Does nothing, for ever.
fn loop_x() -> Vec<u8> {
    x_file(&[0x60FE])
}

/// Counts in D0 and in memory, for ever, so that each moment is another state.
fn count_x() -> Vec<u8> {
    // lea (count,pc),a0; addq.l #1,d0; move.l d0,(a0); bra
    x_file(&[0x41FA, 0x0008, 0x5280, 0x2080, 0x60FA, 0, 0])
}

/// Writes each key that comes, for ever: _GETC, _PUTCHAR.
fn echo_x() -> Vec<u8> {
    x_file(&[0xFF08, 0x3F00, 0xFF02, 0x548F, 0x60F6])
}

/// Calls a service through `XNRSVC` and prints the answer, some times.
fn service_x(request: &Value, times: u16) -> Vec<u8> {
    const ANSWER: usize = 200;
    let request = request.to_string();
    let mut code: Vec<u16> = vec![0x3F3C, 2];
    let mut places = Vec::new();
    let mut pea = |code: &mut Vec<u16>, what: usize| {
        code.push(0x487A);
        places.push((code.len(), what));
        code.push(0);
    };
    pea(&mut code, 0);
    // _OPEN, the handle to D7, the count to D6
    code.extend([0xFF3D, 0x5C8F, 0x3E00, 0x3C3C, times - 1]);
    let again = code.len();
    code.extend([0x2F3C, 0, request.len() as u16]);
    pea(&mut code, 1);
    // _WRITE
    code.extend([0x3F07, 0xFF40, 0x4FEF, 10]);
    code.extend([0x2F3C, 0, ANSWER as u16 - 8]);
    pea(&mut code, 2);
    // _READ, _PRINT
    code.extend([0x3F07, 0xFF3F, 0x4FEF, 10]);
    pea(&mut code, 2);
    code.extend([0xFF09, 0x588F]);
    // dbra d6, _EXIT
    let back = (again as i32 - (code.len() as i32 + 1)) * 2;
    code.extend([0x51CE, back as i16 as u16, 0xFF00]);
    let mut at = Vec::new();
    for bytes in [b"XNRSVC".as_slice(), request.as_bytes(), &[0; ANSWER]] {
        at.push(code.len());
        let mut bytes = bytes.to_vec();
        bytes.push(0);
        bytes.resize(bytes.len().next_multiple_of(2), 0);
        let words = bytes
            .chunks(2)
            .map(|two| u16::from_be_bytes([two[0], two[1]]));
        code.extend(words);
    }
    for (place, what) in places {
        code[place] = ((at[what] - place) * 2) as u16;
    }
    x_file(&code)
}

#[test]
fn a_running_program_holds_up_nobody_and_can_be_cancelled() {
    let Some(mut hub) = Hub::start("while-running") else {
        return;
    };
    for vm in ["vm-a", "vm-b"] {
        hub.put(vm, "LOOP.X", &loop_x());
        hub.put(vm, "ECHO.X", &echo_x());
        hub.ok("env.vm.start", json!({"vm_id": vm}));
    }

    let job = hub.detach(
        "vm.app.run",
        json!({"vm": "vm-a", "path": "ECHO.X", "max_frames": 36000}),
    );
    // Another VM, and the list of them.
    let list = hub.soon("env.vm.list", json!({}));
    assert_eq!(list["vms"][0]["busy_with"], job.as_str(), "{list}");
    assert!(list["vms"][1]["busy_with"].is_null(), "{list}");
    let other = json!({"vm": "vm-b", "path": "LOOP.X", "max_frames": 2});
    let other = hub.soon("vm.app.run", other);
    assert_eq!(other["frames_used"], 2);

    // The running one itself: keys, the text that comes of them, the screen.
    let typed = hub.soon("vm.input.type", json!({"vm": "vm-a", "text": "hello"}));
    assert_eq!(typed["chars_typed"], 5);
    let deadline = Instant::now() + PATIENCE;
    loop {
        let console = hub.soon("vm.console.read", json!({"vm": "vm-a"}));
        if console["text"].as_str().unwrap().contains("hello") {
            break;
        }
        assert!(Instant::now() < deadline, "{console}");
    }
    let picture = hub.ok("vm.screen.capture", json!({"vm": "vm-a"}));
    assert_eq!(picture["png_content_index"], 1);
    let one = hub.soon("job.status", json!({"job_id": job}));
    assert_eq!(one["status"], "running");

    // One thing at a time moves its clock, and the refusal says which.
    for (service, arguments) in [
        ("vm.run_frames", json!({"vm": "vm-a", "frames": 1})),
        ("vm.state.load", json!({"vm": "vm-a", "name": "none.xnr"})),
        ("vm.app.run", json!({"vm": "vm-a", "path": "LOOP.X"})),
    ] {
        let why = hub.call(service, arguments).unwrap_err();
        assert!(why.contains(&job), "{service}: {why}");
    }

    // To wait for it does not hold up others either, and ends with the timeout.
    let short = json!({"job_id": job, "timeout": {"clock": "real", "seconds": 0.3}});
    let waits = hub.ask("job.wait", short);
    hub.soon("env.vm.list", json!({}));
    assert_eq!(hub.answer(waits).unwrap()["status"], "running");

    // Cancelled, the program is still there and goes on.
    let waits = hub.ask("job.wait", json!({"job_id": job}));
    let over = hub.soon("job.cancel", json!({"job_id": job}));
    assert_eq!(over["status"], "cancelled", "{over}");
    assert_eq!(over["result"]["stop_reason"], "cancelled");
    assert_eq!(over["result"]["state"], "paused");
    assert!(over["started_at_ms"].as_u64().unwrap() <= over["finished_at_ms"].as_u64().unwrap());
    assert_eq!(hub.answer(waits).unwrap()["status"], "cancelled");
    let on = hub.ok("vm.run_frames", json!({"vm": "vm-a", "frames": 7}));
    assert_eq!(on["frames_used"], 7);
    assert_eq!(on["stop_reason"], "frames");
    assert_eq!(
        on["vm_frame"].as_u64().unwrap(),
        over["result"]["vm_frame"].as_u64().unwrap() + 7
    );

    // A VM that is stopped takes its job with it, and is free again at once.
    let job = hub.detach("vm.run_frames", json!({"vm": "vm-a", "frames": 36000}));
    let stopped = hub.ok("env.vm.stop", json!({"vm_id": "vm-a"}));
    assert_eq!(stopped["was_running"], true);
    assert_eq!(hub.wait(&job)["status"], "cancelled");
    hub.ok(
        "vm.app.run",
        json!({"vm": "vm-a", "path": "LOOP.X", "max_frames": 1}),
    );
    hub.end();
}

#[test]
fn a_client_can_cancel_its_request_and_a_time_limit_ends_a_job() {
    let Some(mut hub) = Hub::start("limits") else {
        return;
    };
    hub.put("vm-a", "LOOP.X", &loop_x());
    let run = json!({"vm": "vm-a", "path": "LOOP.X", "max_frames": 36000});
    let long = hub.ask("vm.app.run", run);
    let deadline = Instant::now() + PATIENCE;
    // One that is cancelled before its first frame starts no program at all.
    loop {
        assert!(Instant::now() < deadline);
        let busy = hub.ok("env.vm.list", json!({}))["vms"][0]["busy_with"].take();
        if busy.is_null() {
            continue;
        }
        let job = hub.ok("job.status", json!({"job_id": busy}));
        if job["vm_frame"].as_u64().is_some_and(|frame| frame > 0) {
            break;
        }
    }
    hub.send(&json!({
        "jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": {"requestId": long}
    }));
    while !hub.ok("env.vm.list", json!({}))["vms"][0]["busy_with"].is_null() {
        assert!(Instant::now() < deadline);
    }
    assert!(
        !hub.early.contains_key(&long),
        "a cancelled request was answered"
    );

    let limit = json!({"clock": "real", "seconds": 0.3});
    let late = hub.ok(
        "vm.run_frames",
        json!({"vm": "vm-a", "frames": 36000, "timeout": limit}),
    );
    assert_eq!(late["stop_reason"], "time_limit");
    let job = late["job_id"].as_str().unwrap().to_string();
    let record = hub.ok("job.status", json!({"job_id": job}));
    assert_eq!(record["status"], "timed_out", "{record}");

    // That of the machine counts over all of the slices: 0.5 s are some 28 frames.
    let limit = json!({"clock": "virtual", "seconds": 0.5});
    let late = hub.ok(
        "vm.run_frames",
        json!({"vm": "vm-a", "frames": 36000, "timeout": limit}),
    );
    assert_eq!(late["stop_reason"], "virtual_time_limit");
    let frames = late["frames_used"].as_u64().unwrap();
    assert!((26..=30).contains(&frames), "{late}");

    let why = hub.call("job.status", json!({"job_id": "job-none"}));
    assert!(why.unwrap_err().contains("not found"));
    hub.end();
}

/// The hub cuts what it runs into slices. The machine must not notice.
#[test]
fn slices_make_no_difference_to_the_machine() {
    let Some(mut hub) = Hub::start("slices") else {
        return;
    };
    let request = json!({"service_id": "bus.publish", "arguments": {"topic": "t", "payload": 1}});
    let guests = [
        ("COUNT.X", count_x(), "x"),
        ("ECHO.X", echo_x(), "Quick fox! 09"),
    ];
    for (name, bytes, _) in &guests {
        hub.put("vm-a", name, bytes);
    }
    for (name, _, text) in &guests {
        let run = json!({"path": name, "max_frames": 20});
        let typing = json!({"text": text, "frames": 3});
        let tap = json!({"key": "a", "action": "tap", "frames": 30});
        let still = json!({
            "condition": "screen_stable", "stable_frames": 12,
            "timeout": {"clock": "virtual", "seconds": 5}
        });
        let steps = [
            ("vm.app.run", run),
            ("vm.input.type", typing),
            ("vm.input.key", tap),
            ("vm.run_frames", json!({"frames": 20})),
            // The hub must count the frames that the screen stands still over
            // the slices, and no frame twice.
            ("vm.wait_until", still),
            ("vm.state.save", json!({"name": "end.xnr"})),
        ];

        // Without a hub each is one call to a worker.
        let alone = hub.base.join("alone");
        let _ = fs::remove_dir_all(&alone);
        fs::create_dir_all(&alone).unwrap();
        let mut worker = Command::new(xnr_exe())
            .args(["worker", "--vm-id", "vm-a", "--memory", "2"])
            .args(["--xnrsvc", "--ext-drives"])
            .args(["--clock", "10", "--call-seconds", "60", "--drive"])
            .arg(hub.base.join("workspace/vms/vm-a"))
            .arg("--out")
            .arg(&alone)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = worker.stdin.take().unwrap();
        for (id, (method, params)) in steps.iter().enumerate() {
            let ask = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
            writeln!(stdin, "{ask}").unwrap();
        }
        drop(stdin);
        let out = worker.wait_with_output().unwrap();
        let plain: Vec<Value> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap()["result"].clone())
            .collect();

        for ((method, params), plain) in steps.iter().zip(&plain) {
            let mut params = params.clone();
            params["vm"] = "vm-a".into();
            let mut sliced = hub.ok(method, params);
            sliced.as_object_mut().unwrap().remove("job_id");
            assert_eq!(&sliced, plain, "{name}: {method}");
        }
        let same = fs::read(alone.join("end.xnr")).unwrap()
            == fs::read(hub.base.join("instances/vm-a/snapshots/end.xnr")).unwrap();
        assert!(same, "{name}: the states differ");
    }

    // A guest that calls services gets each call done once.
    hub.put("vm-b", "SVC.X", &service_x(&request, 1));
    let run = hub.ok("vm.app.run", json!({"vm": "vm-b", "path": "SVC.X"}));
    assert_eq!(run["state"], "ended", "{run}");
    let got = hub.ok("bus.receive", json!({"topic": "t"}));
    assert_eq!(got["messages"].as_array().unwrap().len(), 1, "{run} {got}");
    hub.end();
}

#[test]
fn calls_that_go_round_are_refused_and_do_not_hang() {
    let Some(mut hub) = Hub::start("circles") else {
        return;
    };
    let read = |vm: &str| json!({"service_id": "vm.console.read", "arguments": {"vm": vm}});

    // A guest that asks for its own machine. Once that started a second worker.
    hub.put("vm-a", "SELF.X", &service_x(&read("vm-a"), 1));
    let run = hub.ok("vm.app.run", json!({"vm": "vm-a", "path": "SELF.X"}));
    let console = run["console"].as_str().unwrap();
    assert!(console.contains("waiting for this very call"), "{run}");

    // Two that ask for each other all the time.
    hub.put("vm-a", "OTHER.X", &service_x(&read("vm-b"), 100));
    hub.put("vm-b", "OTHER.X", &service_x(&read("vm-a"), 100));
    let start = |hub: &mut Hub| {
        ["vm-a", "vm-b"].map(|vm| {
            let run = json!({"vm": vm, "path": "OTHER.X", "max_frames": 36000});
            hub.detach("vm.app.run", run)
        })
    };
    for job in start(&mut hub) {
        let over = hub.wait(&job);
        assert_eq!(over["status"], "succeeded", "{over}");
        assert_eq!(over["result"]["state"], "ended", "{over}");
    }
    // A guest can call a thousand times in a frame, and only then its machine can
    // stop. A cancelled one has not long to go all the same.
    for (vm, other) in [("vm-a", "vm-b"), ("vm-b", "vm-a")] {
        hub.put(vm, "OTHER.X", &service_x(&read(other), 60000));
    }
    let jobs = start(&mut hub);
    thread::sleep(Duration::from_millis(500));
    for job in jobs {
        hub.ok("job.cancel", json!({"job_id": job}));
        let over = hub.wait(&job);
        assert_eq!(over["status"], "cancelled", "{over}");
    }

    // A guest that waits long for something else can be stopped all the same.
    hub.put("vm-b", "LOOP.X", &loop_x());
    let endless = hub.detach(
        "vm.app.run",
        json!({"vm": "vm-b", "path": "LOOP.X", "max_frames": 36000}),
    );
    let wait = json!({"service_id": "job.wait", "arguments": {"job_id": endless}});
    hub.put("vm-a", "WAIT.X", &service_x(&wait, 1));
    let waits = hub.detach("vm.app.run", json!({"vm": "vm-a", "path": "WAIT.X"}));
    thread::sleep(Duration::from_millis(300));
    let over = hub.soon("job.cancel", json!({"job_id": waits}));
    assert!(
        matches!(over["status"].as_str(), Some("cancelled" | "succeeded")),
        "{over}"
    );
    let still = hub.ok("job.status", json!({"job_id": endless}));
    assert_eq!(still["status"], "running");
    hub.ok("job.cancel", json!({"job_id": endless}));
    hub.end();
}

/// Registers a macro and brings it to where it can be called.
fn trial(hub: &mut Hub, name: &str, source: &str) {
    let which = json!({"service_id": name, "version": "1.0.0"});
    let mut register = which.clone();
    register["title"] = name.into();
    register["source"] = source.into();
    let id = hub.ask_tool("macro.register", register);
    hub.answer(id).unwrap();
    let mut test = which.clone();
    test["test_args"] = json!({"frames": 1});
    let id = hub.ask_tool("macro.test", test);
    let tested = hub.answer(id).unwrap();
    assert_eq!(tested["report"]["passed"], true, "{tested}");
    let id = hub.ask_tool("macro.promote_trial", which);
    hub.answer(id).unwrap();
}

#[test]
fn macros_run_beside_each_other_and_take_their_jobs_with_them() {
    if !xnr_platform::MpyConfig::from_repo_root(&repo_root())
        .executable
        .is_file()
    {
        eprintln!("skipping macros: no MicroPython");
        return;
    }
    let Some(mut hub) = Hub::start("macros") else {
        return;
    };
    for vm in ["vm-a", "vm-b"] {
        hub.put(vm, "LOOP.X", &loop_x());
        let run = json!({"vm": vm, "path": "LOOP.X", "max_frames": 1});
        hub.ok("vm.app.run", run);
    }
    let source = "import xnr_service\ndef main(args):\n    vm = args.get('vm', 'vm-a')\n    return xnr_service.call('vm.run_frames', {'vm': vm, 'frames': args['frames']})\n";
    trial(&mut hub, "test.frames", source);

    let start = |hub: &mut Hub, vm: &str| {
        let id = hub.ask_tool(
            "service.call",
            json!({
                "service_id": "test.frames", "version": "1.0.0", "allow_trial": true,
                "detach": true, "arguments": {"vm": vm, "frames": 36000}
            }),
        );
        let body = hub.answer(id).unwrap();
        body["job_id"].as_str().unwrap().to_string()
    };
    let jobs = ["vm-a", "vm-b"].map(|vm| start(&mut hub, vm));
    let deadline = Instant::now() + PATIENCE;
    let busy = |hub: &mut Hub| {
        let list = hub.soon("env.vm.list", json!({}));
        let vms = list["vms"].as_array().unwrap().clone();
        vms.iter().filter(|vm| vm["busy_with"].is_string()).count()
    };
    while busy(&mut hub) != 2 {
        assert!(Instant::now() < deadline, "the macros do not run together");
    }
    for job in jobs {
        let over = hub.soon("job.cancel", json!({"job_id": job}));
        assert_eq!(over["status"], "cancelled", "{over}");
    }
    assert_eq!(busy(&mut hub), 0, "a job outlived its macro");
    hub.end();
}

/// Turns the text cursor on, which then blinks, and does what [`echo_x`] does.
fn cursor_echo_x() -> Vec<u8> {
    // moveq #$1E,d0; trap #15
    x_file(&[0x701E, 0x4E4F, 0xFF08, 0x3F00, 0xFF02, 0x548F, 0x60F6])
}

/// Writes the same line for each key: _GETC, _PRINT.
fn again_x() -> Vec<u8> {
    // _GETC; pea (text,pc); _PRINT; addq.l #4,sp; bra; "SAME\r\n"
    let text = [0x5341, 0x4D45, 0x0D0A, 0];
    let mut code = vec![0xFF08, 0x487A, 0x0008, 0xFF09, 0x588F, 0x60F4];
    code.extend(text);
    x_file(&code)
}

/// Waits for ever in a call, for a button of the mouse: `_MS_ONTM`.
fn mouse_x() -> Vec<u8> {
    x_file(&[0x7079, 0x7200, 0x7400, 0x4E4F, 0x60F6])
}

impl Hub {
    fn act(&mut self, arguments: Value) -> Value {
        let mut arguments = arguments;
        arguments["vm"] = "vm-a".into();
        let id = self.ask_tool("vm.act", arguments);
        self.answer(id).unwrap_or_else(|why| panic!("{why}"))
    }

    fn text(&mut self) -> String {
        let console = self.ok("vm.console.read", json!({"vm": "vm-a"}));
        console["text"].as_str().unwrap().trim_end().to_string()
    }

    fn state(&mut self, name: &str) -> Vec<u8> {
        self.ok("vm.state.save", json!({"vm": "vm-a", "name": name}));
        fs::read(self.base.join("instances/vm-a/snapshots").join(name)).unwrap()
    }
}

/// One call does what many do, and says what came of it.
#[test]
fn an_act_does_what_the_single_calls_do() {
    let Some(mut hub) = Hub::start("act-same") else {
        return;
    };
    hub.put("vm-a", "ECHO.X", &cursor_echo_x());
    let vm = |mut value: Value| {
        value["vm"] = "vm-a".into();
        value
    };
    let virtual_time = json!({"clock": "virtual", "seconds": 5});
    let ready = vm(json!({"condition": "ready", "timeout": virtual_time}));

    hub.ok("vm.app.run", vm(json!({"path": "ECHO.X", "max_frames": 1})));
    for (service, arguments) in [
        ("vm.wait_until", ready.clone()),
        ("vm.input.type", vm(json!({"text": "Quick Fox"}))),
        (
            "vm.input.key",
            vm(json!({"key": "z", "action": "tap", "frames": 40})),
        ),
        (
            "vm.input.joystick",
            vm(json!({"button": "a", "action": "tap", "frames": 5})),
        ),
        ("vm.run_frames", vm(json!({"frames": 70}))),
        ("vm.wait_until", ready),
    ] {
        hub.ok(service, arguments);
    }
    let one_by_one = hub.state("one.xnr");
    let text = hub.text();
    assert!(text.contains("Quick Foxz"), "{text}");

    let done = hub.act(json!({
        "start": {"path": "ECHO.X"},
        "steps": [
            {"type": "Quick Fox"}, {"key": "z", "frames": 40},
            {"pad": ["a"], "frames": 5}, {"frames": 70}, {"until": "ready"}
        ]
    }));
    assert_eq!(done["stopped_by"], "ready", "{done}");
    assert_eq!(
        (&done["steps"], &done["steps_done"]),
        (&json!(5), &json!(5))
    );
    assert_eq!(done["frames_used"], done["vm_frame"]);
    assert_eq!(done["picture"]["png_content_index"], 1);
    assert_eq!(done["untrusted_data"], true);
    assert_eq!(done["text"], text.as_str());
    assert!(one_by_one == hub.state("act.xnr"), "the states differ");

    // To look takes no time, and gives all of the text.
    let look = hub.act(json!({"look": {"picture": false}}));
    assert_eq!(look["vm_virtual_cycles"], done["vm_virtual_cycles"]);
    assert_eq!(look["frames_used"], 0);
    assert_eq!(look["text"].as_str().unwrap().trim_end(), text);
    assert!(look["picture"].is_null());

    // The log says what it came to, and not what was typed.
    let log = fs::read_to_string(hub.base.join("logs/audit.jsonl")).unwrap();
    assert!(log.contains(r#""stopped_by":"ready""#), "{log}");
    assert!(!log.contains("Quick"));
    hub.end();
}

#[test]
fn a_wait_ends_for_what_is_new_and_not_for_what_was_there() {
    let Some(mut hub) = Hub::start("act-waits") else {
        return;
    };
    hub.put("vm-a", "ECHO.X", &cursor_echo_x());
    hub.put("vm-a", "LOOP.X", &loop_x());
    hub.put("vm-a", "MOUSE.X", &mouse_x());
    // _GETC, _EXIT
    hub.put("vm-a", "ONE.X", &x_file(&[0xFF08, 0xFF00]));

    let typed = hub.act(json!({
        "start": {"path": "ECHO.X"},
        "steps": [{"type": "abc"}], "until": {"text": "bc"}
    }));
    assert_eq!(typed["stopped_by"], "text", "{typed}");
    assert_eq!(typed["matched_line"], "abc");
    let wait = |condition: &str, more: Value| {
        let mut wait = json!({
            "vm": "vm-a", "condition": condition,
            "timeout": {"clock": "virtual", "seconds": 4}
        });
        let more = more.as_object().unwrap().clone();
        wait.as_object_mut().unwrap().extend(more);
        wait
    };
    let old = hub.act(json!({"until": {"text": "bc"}, "limit_frames": 90}));
    assert_eq!(old["stopped_by"], "limit", "{old}");
    assert_eq!(old["frames_used"], 90);
    assert_eq!(old["text"], "");
    let old = hub.ok("vm.wait_until", wait("text", json!({"value": "bc"})));
    assert_eq!(old["matched"], false, "{old}");
    let old = hub.ok(
        "vm.wait_until",
        wait("console_match", json!({"value": "bc"})),
    );
    assert_eq!(
        (&old["matched"], &old["frames_used"]),
        (&json!(true), &json!(0))
    );

    // A cursor that blinks changes the picture, and is no change for `still`.
    let long = json!({"stable_frames": 60});
    let blinks = hub.ok("vm.wait_until", wait("screen_stable", long.clone()));
    assert_eq!(blinks["matched"], false, "{blinks}");
    let still = hub.ok("vm.wait_until", wait("still", long));
    assert_eq!(still["matched"], true, "{still}");
    let changed = hub.act(json!({"until": "changed", "limit_frames": 90}));
    assert_eq!(changed["stopped_by"], "limit", "{changed}");
    let changed = hub.act(json!({"steps": [{"key": "d"}], "until": "changed"}));
    assert_eq!(changed["stopped_by"], "changed", "{changed}");
    // It is not read as a letter either, whether it is there or not.
    for _ in 0..12 {
        hub.ok("vm.run_frames", json!({"vm": "vm-a", "frames": 5}));
        assert_eq!(hub.text(), "abcd");
    }

    // What a program says again is new, also when the screen is the same after it.
    hub.put("vm-a", "AGAIN.X", &again_x());
    hub.act(json!({"start": {"path": "AGAIN.X"}}));
    // Two lines at each turn, on a screen of 31.
    let look = json!({"picture": false});
    for turn in 0..20 {
        let again = hub.act(json!({
            "steps": [{"type": "x"}], "until": {"text": "SAME"}, "limit_frames": 60, "look": look
        }));
        assert_eq!(again["stopped_by"], "text", "{turn}: {again}");
        let again = hub.act(json!({"steps": [{"type": "x"}], "look": look}));
        assert_eq!(again["text"], "SAME", "{turn}: {again}");
    }
    hub.act(json!({"start": {"path": "ECHO.X"}, "steps": [{"type": "abcd"}]}));

    // Keys are not typed when what they should come after did not come.
    let missed = hub.act(json!({
        "steps": [{"frames": 5}, {"until": {"text": "never"}}, {"type": "zz"}],
        "limit_frames": 50
    }));
    assert_eq!(missed["stopped_by"], "limit", "{missed}");
    assert_eq!(
        (&missed["steps_done"], &missed["steps"]),
        (&json!(1), &json!(3))
    );
    assert_eq!(hub.text(), "abcd");

    // Nor is anything done when a part of it can not be done.
    let before = hub.act(json!({"look": {"picture": false}}));
    for (steps, why) in [
        (
            json!([{"type": "q"}, {"key": "nokey"}]),
            "unknown key `nokey`",
        ),
        (json!([{"type": "q"}, {"until": "soon"}]), "`steps[1]`"),
        (json!([{"type": "q"}, {"pad": ["c"]}]), "`steps[1].pad[0]`"),
    ] {
        let refused = hub.call("vm.act", json!({"vm": "vm-a", "steps": steps}));
        let refused = refused.unwrap_err();
        assert!(refused.contains(why), "{refused}");
    }
    let after = hub.act(json!({"look": {"picture": false}}));
    assert_eq!(before["vm_virtual_cycles"], after["vm_virtual_cycles"]);
    assert_eq!(before["text"], after["text"]);

    // Only a program that waits for a key is ready.
    for name in ["LOOP.X", "MOUSE.X"] {
        let never = json!({"start": {"path": name}, "until": "ready", "limit_frames": 120});
        let never = hub.act(never);
        assert_eq!(never["stopped_by"], "limit", "{name}: {never}");
        assert_eq!(never["state"], "paused");
    }

    // The end of the program ends everything.
    let ended = hub.act(json!({
        "start": {"path": "ONE.X"}, "steps": [{"type": "xyz"}, {"frames": 9}]
    }));
    assert_eq!(ended["stopped_by"], "ended", "{ended}");
    assert_eq!(
        (&ended["steps_done"], &ended["exit_code"]),
        (&json!(0), &json!(0))
    );
    hub.ok(
        "vm.app.run",
        json!({"vm": "vm-a", "path": "ONE.X", "max_frames": 5}),
    );
    let cut = hub.ok("vm.input.type", json!({"vm": "vm-a", "text": "xyz"}));
    assert_eq!(
        (&cut["cut_short"], &cut["chars_typed"]),
        (&json!("ended"), &json!(1))
    );
    hub.end();
}

#[test]
fn nobody_comes_between_the_steps_and_a_cancel_lets_go_of_the_keys() {
    let Some(mut hub) = Hub::start("act-alone") else {
        return;
    };
    hub.put("vm-a", "ECHO.X", &echo_x());
    hub.act(json!({"start": {"path": "ECHO.X"}}));
    let long = json!({"vm": "vm-a", "steps": [{"key": "a", "frames": 30000}]});
    let job = hub.detach("vm.act", long);
    let deadline = Instant::now() + PATIENCE;
    while !hub.text().contains('a') {
        assert!(Instant::now() < deadline);
    }
    let key = json!({"vm": "vm-a", "text": "b"});
    let why = hub.call("vm.input.type", key.clone()).unwrap_err();
    assert!(why.contains("busy with vm.act"), "{why}");
    let why = hub.call("vm.act", json!({"vm": "vm-a", "steps": [{"type": "b"}]}));
    assert!(why.unwrap_err().contains(&job));

    let over = hub.ok("job.cancel", json!({"job_id": job}));
    assert_eq!(over["status"], "cancelled", "{over}");
    assert_eq!(over["result"]["stopped_by"], "cancelled");
    assert_eq!(over["result"]["steps_done"], 0);
    // A key that was still down could not go down again.
    let again = hub.act(json!({"steps": [{"type": "a"}]}));
    assert_eq!(again["text"], "aa", "{again}");
    hub.ok("vm.input.type", key);
    hub.act(json!({"until": "ready"}));
    assert_eq!(hub.text(), "aab");

    // The limit of real time does the same.
    let late = hub.act(json!({
        "steps": [{"key": "a", "frames": 30000}],
        "timeout": {"clock": "real", "seconds": 0.3}
    }));
    assert_eq!(late["stopped_by"], "time_limit", "{late}");
    let again = hub.act(json!({"steps": [{"type": "a"}]}));
    assert_eq!(again["text"], "aabaa", "{again}");
    hub.end();
}
