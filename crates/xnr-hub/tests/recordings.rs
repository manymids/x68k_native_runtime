//! What a person did is done again exactly, whoever else pressed keys meanwhile.
//! What does not stay the same stops. Only a person makes and names recordings.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const PATIENCE: Duration = Duration::from_secs(20);

struct Env {
    base: PathBuf,
}

impl Env {
    fn new(name: &str) -> Option<Self> {
        if !xnr_exe().is_file() {
            eprintln!("skipping {name}: missing {}", xnr_exe().display());
            return None;
        }
        let base = std::env::temp_dir().join(format!("xnr-tape-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let env = Self { base };
        assert!(env.run(&["demo-init"]).status.success());
        // One character after the other, and each key changes all that come after it:
        // moveq #1,d0 ; trap #15 ; tst.l d0 ; beq +6 ; moveq #0,d0 ; trap #15 ;
        // add.b d0,d7 ; moveq #0,d0 ; addq.b #1,d7 ; move.b d7,d0 ; andi.b #$3F,d0 ;
        // addi.b #$20,d0 ; move.w d0,-(sp) ; _PUTCHAR ; addq.l #2,sp ; and most of a
        // frame of nothing: move.w #1000,d1 ; divu #1,d2 ; dbra d1,-6 ; bra
        let words = [
            0x7001, 0x4E4F, 0x4A80, 0x6706, 0x7000, 0x4E4F, 0xDE00, 0x7000, 0x5207, 0x1007, 0x0200,
            0x003F, 0x0600, 0x0020, 0x3F00, 0xFF02, 0x548F, 0x323C, 0x03E8, 0x84FC, 0x0001, 0x51C9,
            0xFFFA, 0x60D0_u16,
        ];
        env.program("MIX.X", &words);
        // Fills the wide screen, makes it narrow at the first key, and at the next one
        // wide again to end in the same frame: move.w #1500,d7 ; move.w #'A',-(sp) ;
        // _PUTCHAR ; addq.l #2,sp ; dbra d7,-10 ; and _B_KEYINP and _CRTMOD twice
        // each ; _EXIT
        let wide = [
            0x3E3C, 0x05DC, 0x3F3C, 0x0041, 0xFF02, 0x548F, 0x51CF, 0xFFF6, 0x7000, 0x4E4F, 0x323C,
            0x0002, 0x7010, 0x4E4F, 0x7000, 0x4E4F, 0x323C, 0x0010, 0x7010, 0x4E4F, 0xFF00,
        ];
        env.program("WIDE.X", &wide);
        // The hub is there from now on.
        assert!(env.run(&["ui"]).status.success());
        Some(env)
    }

    fn program(&self, name: &str, words: &[u16]) {
        let mut file = b"HU\0\0".to_vec();
        for long in [0, 0, words.len() as u32 * 2] {
            file.extend(long.to_be_bytes());
        }
        file.resize(64, 0);
        file.extend(words.iter().flat_map(|word| word.to_be_bytes()));
        for vm in ["vm-a", "vm-b", "vm-ext"] {
            let folder = self.base.join("workspace/vms").join(vm);
            fs::write(folder.join(name), &file).unwrap();
        }
    }

    fn run(&self, words: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xnr-hub"));
        command.arg("--env").arg(&self.base).arg("--xnr");
        command.arg(xnr_exe()).args(words).output().unwrap()
    }

    fn call(&self, service: &str, arguments: Value) -> Result<Value, String> {
        let out = self.run(&["call", service, "--args", &arguments.to_string()]);
        if out.status.success() {
            Ok(serde_json::from_slice(&out.stdout).unwrap())
        } else {
            Err(String::from_utf8(out.stderr).unwrap())
        }
    }

    fn send(&self, role: &str, method: &str, path: &str, body: &Value) -> TcpStream {
        let run = self.base.join("run");
        let place: Value =
            serde_json::from_slice(&fs::read(run.join("hub.json")).unwrap()).unwrap();
        let token = match role {
            "operator" => fs::read_to_string(run.join("operator.token")).unwrap(),
            _ => place["client_token"].as_str().unwrap().to_string(),
        };
        let (port, token, body) = (&place["port"], token.trim(), body.to_string());
        let mut stream = TcpStream::connect(("127.0.0.1", port.as_u64().unwrap() as u16)).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-XNR-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream
    }

    fn http(&self, role: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let mut answer = String::new();
        let mut stream = self.send(role, method, path, &body);
        stream.read_to_string(&mut answer).unwrap();
        let status = answer.split(' ').nth(1).unwrap().parse().unwrap();
        let body = answer.split_once("\r\n\r\n").unwrap().1;
        (status, serde_json::from_str(body).unwrap_or(Value::Null))
    }

    /// What a person does on the page.
    fn page(&self, path: &str, body: Value) -> Value {
        let (status, answer) = self.http("operator", "POST", path, body);
        assert_eq!(status, 200, "{path}: {answer}");
        answer
    }

    fn refused(&self, path: &str, body: Value) -> String {
        let (status, answer) = self.http("operator", "POST", path, body);
        assert_eq!(status, 400, "{path}: {answer}");
        answer["error"].as_str().unwrap().into()
    }

    fn tapes(&self) -> Value {
        self.http("operator", "GET", "/api/recordings", Value::Null)
            .1
    }

    fn state(&self, vm: &str) -> Vec<u8> {
        let saved = self.call("vm.state.save", json!({"vm": vm, "name": "s"}));
        saved.unwrap();
        fs::read(self.base.join("instances").join(vm).join("snapshots/s")).unwrap()
    }

    fn look(&self) -> Viewer {
        let mut stream = self.send("operator", "GET", "/api/live/vm-a", &Value::Null);
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let status = Value::Null;
        Viewer { stream, status }
    }

    /// Taps a key for some frames, as somebody at the page.
    fn tap(&self, viewer: &mut Viewer, key: u8) {
        for down in [true, false] {
            let event = json!(["k", key, down]);
            let body = json!({"viewer": viewer.status["viewer"], "events": [event]});
            self.page("/api/live/vm-a/input", body);
            let from = viewer.frames();
            viewer.until(|status| status["frames"].as_u64().unwrap() > from + 3);
        }
    }

    /// Records what a person and a service do, with a pause in between, and names it.
    /// The machine stands still at the end of it.
    fn record(&self, name: &str) -> Value {
        let mut viewer = self.look();
        self.page("/api/live/vm-a/start", json!({"path": "MIX.X"}));
        viewer.until(|status| status["frames"].as_u64() > Some(20));
        self.page("/api/recordings/start", json!({"vm": "vm-a"}));
        self.tap(&mut viewer, 0x1E);
        self.page(
            "/api/live/vm-a/input",
            json!({"viewer": viewer.status["viewer"],
            "events": [["m", 3, -2], ["b", 1], ["b", 0], ["p", 0, 0x41], ["p", 0, 0]]}),
        );
        self.call("vm.input.type", json!({"vm": "vm-a", "text": "hi"}))
            .unwrap();
        self.page("/api/live/vm-a/pause", json!({}));
        self.call("vm.act", json!({"vm": "vm-a", "steps": [{"key": "z"}, {"frames": 90}], "look": {"picture": false}}))
            .unwrap();
        // Who has read nothing for some seconds does not look on any more.
        viewer = self.look();
        self.page("/api/live/vm-a/start", json!({}));
        viewer.until(|status| status["live"] == true);
        self.tap(&mut viewer, 0x2B);
        self.page("/api/live/vm-a/pause", json!({}));
        let done = self.page("/api/recordings/end", json!({"vm": "vm-a"}));
        assert_eq!(done["ended_by"], "person", "{done}");
        self.page("/api/recordings/keep", json!({"vm": "vm-a", "name": name}));
        done
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = self.run(&["stop", "--force"]);
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn xnr_exe() -> PathBuf {
    let hub_exe = PathBuf::from(env!("CARGO_BIN_EXE_xnr-hub"));
    hub_exe.with_file_name(if cfg!(windows) { "xnr.exe" } else { "xnr" })
}

struct Viewer {
    stream: TcpStream,
    status: Value,
}

impl Viewer {
    fn until(&mut self, what: impl Fn(&Value) -> bool) {
        let began = Instant::now();
        while !what(&self.status) {
            assert!(began.elapsed() < PATIENCE, "{}", self.status);
            let mut head = [0; 16];
            self.stream.read_exact(&mut head).unwrap();
            let length = u32::from_le_bytes(head[12..].try_into().unwrap());
            let mut body = vec![0; length as usize];
            self.stream.read_exact(&mut body).unwrap();
            if head.starts_with(b"XNRT") {
                self.status = serde_json::from_slice(&body).unwrap();
            }
        }
    }

    fn frames(&self) -> u64 {
        self.status["frames"].as_u64().unwrap()
    }
}

#[test]
fn a_replay_is_the_same_until_something_is_not() {
    let Some(env) = Env::new("same") else {
        return;
    };
    let done = env.record("one");
    let frames = done["frames"].as_u64().unwrap();
    // Two taps of a person with a word and a tap of services between them.
    assert!(
        frames > 100 && done["events"].as_u64() >= Some(15),
        "{done}"
    );
    let state = env.state("vm-a");
    let replay = |vm: &str| env.call("vm.replay", json!({"vm": vm, "recording": "one"}));
    // Also on another machine, and as often as one wants.
    for vm in ["vm-a", "vm-b", "vm-a"] {
        let body = replay(vm).unwrap();
        assert_eq!(body["stop_reason"], "replayed", "{body}");
        assert_eq!(
            (&body["same"], &body["state_checked"]),
            (&json!(true), &json!(true))
        );
        for told in ["frames_used", "frames_recorded", "same_until_frame"] {
            assert_eq!(body[told], frames, "{told}: {body}");
        }
        assert!(env.state(vm) == state, "{vm}");
    }
    // Only a part of it, and then it goes on in another way.
    let part = json!({"vm": "vm-a", "recording": "one", "until_frame": 70});
    let part = env.call("vm.replay", part).unwrap();
    assert_eq!(
        (&part["stop_reason"], &part["frame"]),
        (&json!("until_frame"), &json!(70))
    );
    assert_eq!(part["same_until_frame"], 60);
    env.call("vm.input.type", json!({"vm": "vm-a", "text": "x"}))
        .unwrap();

    // Another key than then.
    let file = env.base.join("recordings/one/events.jsonl");
    let text = fs::read_to_string(&file).unwrap();
    let mut lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let press = |line: &&mut Value| line[1] == "k" && line[2].as_u64() < Some(0x80);
    let line = lines.iter_mut().rfind(press).unwrap();
    line[2] = 0x2D.into();
    let at = line[0].as_u64().unwrap();
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(&file, text).unwrap();
    let body = replay("vm-a").unwrap();
    assert_eq!(
        (&body["stop_reason"], &body["same"]),
        (&json!("differs"), &json!(false))
    );
    assert_eq!(body["same_until_frame"], at / 60 * 60, "{at}: {body}");
    // What is no recording ends nothing that runs.
    let before = env.state("vm-a");
    fs::write(&file, "[1,\"k\",\"x\"]\n").unwrap();
    assert!(replay("vm-a").unwrap_err().contains("damaged"));
    assert!(env.state("vm-a") == before);
    // It is a machine of another kind.
    assert!(replay("vm-ext").unwrap_err().contains("another profile"));

    let audit = fs::read_to_string(env.base.join("logs/audit.jsonl")).unwrap();
    let told = |what: &str| audit.lines().filter(|line| line.contains(what)).count();
    for what in ["recording.start", "recording.end", "recording.keep"] {
        assert_eq!(told(&format!("\"{what}\"")), 1, "{what}");
    }
    assert!(audit.contains(&format!("\"events\":{}", done["events"])));
    assert!(!audit.contains("[\"k\""));
}

#[test]
fn what_was_on_the_screen_before_makes_no_difference() {
    let Some(env) = Env::new("before") else {
        return;
    };
    let ask = json!({"vm": "vm-a", "start": {"path": "WIDE.X"}, "look": {"picture": false},
        "steps": [{"until": "ready"}, {"key": "a"}, {"until": "ready"}, {"frames": 5}]});
    let body = env.call("vm.act", ask).unwrap();
    assert_eq!(body["state"], "paused", "{body}");
    env.page("/api/recordings/start", json!({"vm": "vm-a"}));
    env.call("vm.act", json!({"vm": "vm-a", "steps": [{"key": "a"}]}))
        .unwrap();
    // It ended with the program, and nobody had to end it.
    let began = Instant::now();
    while env.tapes()["unnamed"] == json!([]) {
        assert!(began.elapsed() < PATIENCE);
    }
    env.page("/api/recordings/keep", json!({"vm": "vm-a", "name": "one"}));
    for vm in ["vm-a", "vm-b"] {
        let ask = json!({"vm": vm, "recording": "one"});
        let body = env.call("vm.replay", ask).unwrap();
        assert_eq!(body["stop_reason"], "replayed", "{body}");
        assert_eq!(
            (&body["state"], &body["state_checked"]),
            (&json!("ended"), &json!(false))
        );
    }
}

#[test]
fn only_a_person_makes_recordings_and_clients_see_those_with_a_name() {
    let Some(env) = Env::new("rights") else {
        return;
    };
    let start = json!({"path": "MIX.X", "record": true});
    let mut viewer = env.look();
    env.page("/api/live/vm-a/start", start.clone());
    viewer.until(|status| status["tape"]["recorded"].as_u64() > Some(3));
    env.tap(&mut viewer, 0x1E);
    assert!(env
        .refused("/api/recordings/start", json!({"vm": "vm-a"}))
        .contains("already"));
    let seen = || {
        let mut all = env.call("recording.list", json!({})).unwrap().to_string();
        all += &env.call("env.vm.list", json!({})).unwrap().to_string();
        all
    };
    assert!(!seen().contains("MIX"), "{}", seen());
    let read = env.call("vm.console.read", json!({"vm": "vm-a"})).unwrap();
    assert!(read["tape"].is_null());

    // To stop the machine ends it, and it waits for its name.
    let state = {
        env.page("/api/live/vm-a/pause", json!({}));
        env.state("vm-a")
    };
    env.call("env.vm.stop", json!({"vm_id": "vm-a"})).unwrap();
    assert!(!seen().contains("frames\":"));
    let tapes = env.tapes();
    assert_eq!(tapes["unnamed"][0]["vm_id"], "vm-a", "{tapes}");
    assert_eq!(tapes["unnamed"][0]["from"], "program");
    let why = env.refused("/api/live/vm-a/start", start.clone());
    assert!(why.contains("has no name yet"), "{why}");
    let name = |name: &str| json!({"vm": "vm-a", "name": name});
    for bad in ["../x", ".new-x", "nul", ""] {
        env.refused("/api/recordings/keep", name(bad));
    }
    // It is still there with the next hub.
    assert!(env.run(&["stop"]).status.success());
    assert!(env.run(&["ui"]).status.success());
    env.page("/api/recordings/keep", name("最初から"));
    let list = env.call("recording.list", json!({})).unwrap();
    let one = &list["recordings"][0];
    assert_eq!(
        (&one["name"], &one["usable"]),
        (&json!("最初から"), &json!(true))
    );
    assert_eq!(one["vms"], json!(["vm-a", "vm-b", "vm-c"]));

    // From the start of a program it is the same too.
    let ask = json!({"vm": "vm-a", "recording": "最初から"});
    let body = env.call("vm.replay", ask.clone()).unwrap();
    assert_eq!(body["stop_reason"], "replayed", "{body}");
    assert!(env.state("vm-a") == state);

    // Nothing of the page is for clients, not even to read what was typed.
    for what in ["start", "end", "keep", "discard", "remove", "events"] {
        let path = format!("/api/recordings/{what}");
        assert_eq!(env.http("client", "POST", &path, name("最初から")).0, 403);
    }
    assert_eq!(
        env.http("client", "GET", "/api/recordings", json!({})).0,
        403
    );
    assert_eq!(
        env.http("client", "POST", "/api/live/vm-a/start", start).0,
        403
    );
    let why = env.call(
        "vm.app.run",
        json!({"vm": "vm-a", "path": "MIX.X", "record": true}),
    );
    assert!(why.unwrap_err().contains("record"));
    let read = env.page("/api/recordings/events", json!({"name": "最初から"}));
    assert!(
        read["events"].as_str().unwrap().contains("\"k\",30]"),
        "{read}"
    );

    // Another program ends one, whoever starts it.
    env.page("/api/recordings/start", json!({"vm": "vm-a"}));
    env.call(
        "vm.app.run",
        json!({"vm": "vm-a", "path": "MIX.X", "max_frames": 5}),
    )
    .unwrap();
    assert_eq!(env.tapes()["unnamed"][0]["frames"], 0);
    env.page("/api/recordings/discard", json!({"vm": "vm-a"}));
    env.page("/api/recordings/remove", json!({"name": "最初から"}));
    let left = fs::read_dir(env.base.join("recordings")).unwrap().count();
    assert_eq!(left, 0);

    env.run(&["stop", "--force"]);
    let yaml = env.base.join("env.yaml");
    let text = fs::read_to_string(&yaml).unwrap();
    fs::write(&yaml, text.replace("  - recording.*\n", "")).unwrap();
    for (service, ask) in [("recording.list", json!({})), ("vm.replay", ask)] {
        let why = env.call(service, ask).unwrap_err();
        assert!(why.contains("recording.use"), "{why}");
    }
}

#[test]
fn a_person_sees_a_replay_and_goes_on_from_the_middle() {
    let Some(env) = Env::new("watch") else {
        return;
    };
    env.record("one");
    let state = env.state("vm-a");
    let mut viewer = env.look();
    let replay = json!({"recording": "one"});
    env.page("/api/live/vm-a/start", replay.clone());
    viewer.until(|status| status["tape"]["replayed"].as_u64() > Some(5));
    // Nobody comes between, whatever they ask for.
    for (service, ask) in [
        ("vm.input.type", json!({"vm": "vm-a", "text": "x"})),
        ("vm.replay", json!({"vm": "vm-a", "recording": "one"})),
    ] {
        assert!(env.call(service, ask).is_err());
    }
    env.refused("/api/recordings/start", json!({"vm": "vm-a"}));
    viewer.until(|status| status["live"] == false);
    let end = &viewer.status["replay_end"];
    assert_eq!(end["stop_reason"], "replayed", "{end}");
    assert_eq!(end["how"]["state_checked"], true, "{end}");
    assert!(env.state("vm-a") == state);

    env.page("/api/live/vm-a/start", replay);
    viewer.until(|status| status["tape"]["replayed"].as_u64() > Some(5));
    // To let go of something is not to do something.
    let id = viewer.status["viewer"].clone();
    env.page(
        "/api/live/vm-a/input",
        json!({"viewer": id, "events": [["k", 30, false]]}),
    );
    let from = viewer.frames();
    viewer.until(|status| status["frames"].as_u64().unwrap() > from + 5);
    assert!(viewer.status["tape"].is_object());
    env.tap(&mut viewer, 0x1E);
    viewer.until(|status| status["tape"].is_null());
    assert_eq!(viewer.status["live"], true);
    env.call("vm.input.type", json!({"vm": "vm-a", "text": "x"}))
        .unwrap();
    env.page("/api/live/vm-a/pause", json!({}));

    // A job that is ended in the middle leaves a machine that others can use.
    let ask = json!({"vm": "vm-a", "recording": "one"}).to_string();
    let out = env.run(&["call", "vm.replay", "--detach", "--args", &ask]);
    let job: Value = serde_json::from_slice(&out.stdout).unwrap();
    let job = env
        .call("job.cancel", json!({"job_id": job["job_id"]}))
        .unwrap();
    let status = job["status"].as_str().unwrap();
    assert!(["cancelled", "succeeded"].contains(&status), "{job}");
    env.call("vm.run_frames", json!({"vm": "vm-a", "frames": 3}))
        .unwrap();
}
