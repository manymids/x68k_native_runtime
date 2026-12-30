//! A person plays in real time: to look on changes nothing for the machine, who is
//! slow delays nobody, services can not come between, and no key stays down.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::thread;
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
        let base = std::env::temp_dir().join(format!("xnr-live-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let env = Self { base };
        assert!(env.run(&["demo-init"]).status.success());
        // Says each key: moveq #0,d0 ; trap #15 ; move.w d0,-(sp) ; _PUTCHAR ;
        // addq.l #2,sp ; bra
        env.program("ECHO.X", &[0x7000, 0x4E4F, 0x3F00, 0xFF02, 0x548F, 0x60F4]);
        // One character after the other, so that each picture is another one:
        // moveq #0,d0 ; addq.b #1,d7 ; move.b d7,d0 ; andi.b #$3F,d0 ;
        // addi.b #$20,d0 ; move.w d0,-(sp) ; _PUTCHAR ; addq.l #2,sp ; bra
        let busy = [
            0x7000, 0x5207, 0x1007, 0x0200, 0x003F, 0x0600, 0x0020, 0x3F00, 0xFF02, 0x548F, 0x60EA,
        ];
        env.program("BUSY.X", &busy);
        Some(env)
    }

    fn program(&self, name: &str, words: &[u16]) {
        let mut file = b"HU\0\0".to_vec();
        for long in [0, 0, words.len() as u32 * 2] {
            file.extend(long.to_be_bytes());
        }
        file.resize(64, 0);
        file.extend(words.iter().flat_map(|word| word.to_be_bytes()));
        fs::write(self.base.join("workspace/vms/vm-a").join(name), file).unwrap();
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

    fn page(&self) -> Page {
        let out = self.run(&["ui"]);
        let text = String::from_utf8(out.stdout).unwrap();
        let url = text.trim().strip_prefix("XNR_HUB_UI_URL=http://");
        let (host, token) = url.unwrap().split_once("/#token=").unwrap();
        Page {
            host: host.into(),
            token: token.into(),
        }
    }

    fn state(&self) -> Vec<u8> {
        self.call("vm.state.save", json!({"vm": "vm-a", "name": "s"}))
            .unwrap();
        let mut found = Vec::new();
        let mut folders = vec![self.base.join("instances/vm-a")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.file_name().unwrap() == "s" {
                    found.push(path);
                }
            }
        }
        assert_eq!(found.len(), 1);
        fs::read(&found[0]).unwrap()
    }

    fn text(&self) -> String {
        let body = self.call("vm.console.read", json!({"vm": "vm-a"})).unwrap();
        body["text"].as_str().unwrap().trim_end().to_string()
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

struct Page {
    host: String,
    token: String,
}

impl Page {
    fn send(&self, method: &str, path: &str, body: &Value) -> TcpStream {
        let mut stream = TcpStream::connect(&self.host).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        let (host, token, body) = (&self.host, &self.token, body.to_string());
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\nX-XNR-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream
    }

    fn post(&self, what: &str, body: Value) -> (u16, Value) {
        let path = format!("/api/live/vm-a/{what}");
        let mut answer = String::new();
        let mut stream = self.send("POST", &path, &body);
        stream.read_to_string(&mut answer).unwrap();
        let status = answer.split(' ').nth(1).unwrap().parse().unwrap();
        let body = answer.split_once("\r\n\r\n").unwrap().1;
        (status, serde_json::from_str(body).unwrap())
    }

    fn start(&self, body: Value) -> String {
        let (status, answer) = self.post("start", body);
        assert_eq!(status, 200, "{answer}");
        answer["job_id"].as_str().unwrap().into()
    }

    fn look(&self) -> Viewer {
        let mut stream = self.send("GET", "/api/live/vm-a", &json!({}));
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        assert!(head.starts_with(b"HTTP/1.1 200"));
        Viewer {
            stream,
            pictures: 0,
            samples: 0,
            status: Value::Null,
        }
    }
}

struct Viewer {
    stream: TcpStream,
    pictures: usize,
    /// Samples of sound.
    samples: usize,
    status: Value,
}

impl Viewer {
    fn next(&mut self) {
        let mut head = [0; 16];
        self.stream.read_exact(&mut head).unwrap();
        let length = u32::from_le_bytes(head[12..].try_into().unwrap());
        let mut body = vec![0; length as usize];
        self.stream.read_exact(&mut body).unwrap();
        if head.starts_with(b"XNRP") {
            let side = |at: usize| usize::from(u16::from_le_bytes([head[at], head[at + 1]]));
            assert_eq!(body.len(), side(4) * side(6) * 2);
            self.pictures += 1;
        } else if head.starts_with(b"XNRS") {
            assert_eq!(head[4..8], 62_500u32.to_le_bytes());
            assert_eq!(self.status["live"], true, "nobody plays");
            self.samples += body.len() / 4;
        } else {
            assert!(head.starts_with(b"XNRT"));
            self.status = serde_json::from_slice(&body).unwrap();
        }
    }

    fn until(&mut self, what: impl Fn(&Self) -> bool) {
        let began = Instant::now();
        while !what(self) {
            assert!(began.elapsed() < PATIENCE, "{}", self.status);
            self.next();
        }
    }

    fn id(&mut self) -> u64 {
        self.until(|one| one.status["viewer"].is_u64());
        self.status["viewer"].as_u64().unwrap()
    }
}

#[test]
fn to_look_on_changes_nothing_and_services_can_not_come_between() {
    let Some(env) = Env::new("same") else {
        return;
    };
    let page = env.page();
    let mut states = Vec::new();
    for looks in [true, false] {
        let mut viewer = looks.then(|| page.look());
        assert_eq!(
            page.post("start", json!({})).0,
            if states.is_empty() { 400 } else { 200 }
        );
        page.post("pause", json!({}));
        let began = Instant::now();
        let job = page.start(json!({"path": "BUSY.X"}));
        match &mut viewer {
            Some(viewer) => viewer.until(|one| one.pictures > 20),
            None => thread::sleep(Duration::from_millis(1200)),
        }
        if looks {
            let vm = json!({"vm": "vm-a"});
            for (service, mut asked) in [
                ("vm.run_frames", json!({"vm": "vm-a", "frames": 1})),
                ("vm.act", json!({"vm": "vm-a", "steps": [{"type": "q"}]})),
                ("vm.app.run", json!({"vm": "vm-a", "path": "ECHO.X"})),
                ("vm.state.load", json!({"vm": "vm-a", "name": "s"})),
                ("env.vm.stop", json!({"vm_id": "vm-a"})),
                ("job.cancel", json!({"job_id": job})),
            ] {
                let why = env.call(service, asked.take()).unwrap_err();
                assert!(why.contains("a person plays"), "{service}: {why}");
            }
            assert_eq!(page.post("start", json!({})).0, 400);
            env.call("vm.screen.capture", vm.clone()).unwrap();
            env.call("vm.console.read", vm).unwrap();
        }
        assert_eq!(page.post("pause", json!({})).1["was_live"], true);
        let took = began.elapsed();
        let ended = env.call("job.status", json!({"job_id": job})).unwrap();
        assert_eq!(ended["result"]["stop_reason"], "paused", "{ended}");
        if let Some(viewer) = &mut viewer {
            viewer.until(|one| one.status["live"] == false);
            assert!(viewer.samples > 0);
        }
        let frames = ended["vm_frame"].as_u64().unwrap();
        // 55.46 pictures a second, and never faster than the clock.
        assert!(
            frames as f64 <= took.as_secs_f64() * 55.5 + 2.0,
            "{frames} in {took:?}"
        );
        assert!(frames > 3, "{frames} in {took:?}");

        let live = env.state();
        let run = json!({"vm": "vm-a", "path": "BUSY.X", "max_frames": frames});
        env.call("vm.app.run", run).unwrap();
        assert!(env.state() == live, "with somebody who looks on: {looks}");
        states.push(live);
    }
}

#[test]
fn keys_go_to_the_machine_and_nobody_leaves_one_down() {
    let Some(env) = Env::new("keys") else {
        return;
    };
    let page = env.page();
    let mut viewer = page.look();
    let id = viewer.id();
    let act = |id: u64, events: Value| page.post("input", json!({"viewer": id, "events": events}));
    assert_eq!(
        act(id, json!([["k", 0x1E, true]])).0,
        400,
        "nobody plays yet"
    );
    let job = page.start(json!({"path": "ECHO.X"}));
    viewer.until(|one| one.status["frames"].as_u64().is_some_and(|n| n > 5));
    // Down and up in one request, and then what a service types.
    let (status, taken) = act(id, json!([["k", 0x1E, true], ["k", 0x1E, false]]));
    assert_eq!((status, &taken["taken"]), (200, &json!(2)), "{taken}");
    let typed = json!({"vm": "vm-a", "text": "bc"});
    assert_eq!(env.call("vm.input.type", typed).unwrap()["chars_typed"], 2);
    let tap = json!({"vm": "vm-a", "key": "d", "action": "tap", "frames": 5});
    env.call("vm.input.key", tap).unwrap();
    assert_eq!(env.text(), "abcd");

    for wrong in [
        json!([["k", 0x80, true]]),
        json!([["gone"]]),
        json!([["p", 2, 0]]),
        json!(7),
    ] {
        assert_eq!(act(id, wrong).0, 400);
    }
    assert_eq!(act(id + 7, json!([["k", 0x1E, true]])).0, 400);

    // Whoever goes away with a key down lets go of it, and the play ends later.
    act(id, json!([["k", 0x12, true], ["p", 0, 0x41]]));
    let left = Instant::now();
    drop(viewer);
    let wait = json!({"job_id": job, "timeout": {"clock": "real", "seconds": 18}});
    let ended = env.call("job.wait", wait).unwrap();
    assert_eq!(ended["result"]["stop_reason"], "nobody_looks", "{ended}");
    assert!(left.elapsed() >= Duration::from_secs(10));
    assert_eq!(ended["result"]["inputs"], 5, "{ended}");
    assert_eq!(env.text(), "abcdw");
    // If W were still down, this would be no new key.
    let tap = json!({"vm": "vm-a", "key": "w", "action": "tap"});
    env.call("vm.input.key", tap).unwrap();
    assert_eq!(env.text(), "abcdww");

    // The log has the play and how much was done, but no key of the person.
    let log = fs::read_to_string(env.base.join("logs/audit.jsonl")).unwrap();
    let play: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|entry: &Value| entry["service_id"] == "vm.live")
        .collect();
    assert_eq!(play.len(), 2, "{play:?}");
    assert_eq!(play[1]["detail"]["inputs"], 5);
}

#[test]
fn who_reads_nothing_delays_nobody_and_only_a_person_plays() {
    let Some(env) = Env::new("slow") else {
        return;
    };
    let page = env.page();
    let stuck = page.look();
    let mut viewer = page.look();
    page.start(json!({"path": "BUSY.X"}));
    // So many are more than what waits on the way to who does not read.
    viewer.until(|one| one.pictures > 30);
    let (began, before) = (Instant::now(), viewer.pictures);
    let frames = |one: &Viewer| one.status["frames"].as_u64().unwrap();
    let mut heard = Vec::new();
    while began.elapsed() < Duration::from_secs(3) {
        let last = frames(&viewer);
        viewer.next();
        if frames(&viewer) != last {
            heard.push((frames(&viewer), viewer.samples as u64));
        }
    }
    // Who reads all hears all: a frame of this picture is 1127 samples.
    let (first, last) = (heard[0], heard[heard.len() - 1]);
    let (frames, samples) = (last.0 - first.0, last.1 - first.1);
    let length = samples / 1_127;
    assert!(frames > 3 && length.abs_diff(frames) <= 2, "{heard:?}");
    // It would be a hundred and sixty, but not each build of xnr is that fast.
    let seen = viewer.pictures - before;
    assert!(seen > 5, "{seen} pictures in three seconds");
    drop(stuck);

    // A job of a service shows its pictures as well, and is not a person's. It is as
    // fast as it can be, so it has no sound.
    page.post("pause", json!({}));
    viewer.until(|one| one.status["live"] == false);
    let before = viewer.pictures;
    // Meanwhile this one reads nothing, which must not take ten seconds.
    let run = json!({"vm": "vm-a", "frames": 100});
    let job = env.call("vm.run_frames", run).unwrap();
    assert_eq!(job["frames_used"], 100);
    viewer.until(|one| one.pictures > before);

    let place = fs::read(env.base.join("run/hub.json")).unwrap();
    let place: Value = serde_json::from_slice(&place).unwrap();
    let client = Page {
        host: page.host.clone(),
        token: place["client_token"].as_str().unwrap().into(),
    };
    for what in ["start", "pause", "input"] {
        assert_eq!(client.post(what, json!({})).0, 403);
    }
    // A machine that is stopped shows nothing, and one that is gone ends it.
    env.call("env.vm.stop", json!({"vm_id": "vm-a"})).unwrap();
    viewer.until(|one| one.status["running"] == false);
    env.call("env.vm.destroy", json!({"vm_id": "vm-a"}))
        .unwrap();
    let mut rest = Vec::new();
    viewer.stream.read_to_end(&mut rest).unwrap();
}
