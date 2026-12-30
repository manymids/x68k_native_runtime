//! Where a machine was is kept when it stops, and it goes on from there with another
//! hub as if nothing had been. What can not be kept or used is said, and is not lost
//! by mistake.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use xnr_types::keep::sum;

struct Env {
    base: PathBuf,
}

impl Env {
    fn new(name: &str) -> Option<Self> {
        if !xnr_exe().is_file() {
            eprintln!("skipping {name}: missing {}", xnr_exe().display());
            return None;
        }
        let base = std::env::temp_dir().join(format!("xnr-auto-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let env = Self { base };
        assert!(env.run(&["demo-init"]).status.success());
        // One character after the other: moveq #0,d0 ; addq.b #1,d7 ; move.b d7,d0 ;
        // andi.b #$3F,d0 ; addi.b #$20,d0 ; move.w d0,-(sp) ; _PUTCHAR ; addq.l #2,sp ;
        // bra
        let busy = [
            0x7000, 0x5207, 0x1007, 0x0200, 0x003F, 0x0600, 0x0020, 0x3F00, 0xFF02, 0x548F, 0x60EA,
        ];
        env.program("BUSY.X", &busy);
        // Writes on a new file, "T.DAT", and leaves it open: move.w #$20,-(sp) ;
        // pea name(pc) ; _CREATE ; addq.l #6,sp ; move.w d0,d7 ; pea 1.w ;
        // pea name(pc) ; move.w d7,-(sp) ; _WRITE ; bra *
        let writes = [
            0x3F3C, 0x0020, 0x487A, 0x0016, 0xFF3C, 0x5C8F, 0x3E00, 0x4878, 0x0001, 0x487A, 0x0008,
            0x3F07, 0xFF40, 0x60FE, 0x542E, 0x4441, 0x5400,
        ];
        env.program("WRITES.X", &writes);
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

    fn try_run(&self, words: &[&str]) -> Result<Value, String> {
        let out = self.run(words);
        if out.status.success() {
            Ok(serde_json::from_slice(&out.stdout).unwrap())
        } else {
            Err(String::from_utf8(out.stderr).unwrap())
        }
    }

    fn call(&self, service: &str, arguments: Value) -> Result<Value, String> {
        self.try_run(&["call", service, "--args", &arguments.to_string()])
    }

    fn ok(&self, service: &str, arguments: Value) -> Value {
        self.call(service, arguments).unwrap()
    }

    /// What a client is told of a machine.
    fn vm(&self, vm: &str) -> Value {
        let list = self.ok("env.vm.list", json!({}));
        let mut vms = list["vms"].as_array().unwrap().iter();
        vms.find(|one| one["vm_id"] == vm).unwrap().clone()
    }

    fn start(&self, program: &str, frames: u64) {
        let run = json!({"vm": "vm-a", "path": program, "max_frames": frames});
        self.ok("vm.app.run", run);
    }

    fn go_on(&self, frames: u64) {
        self.ok("vm.run_frames", json!({"vm": "vm-a", "frames": frames}));
    }

    fn stop(&self) -> Result<Value, String> {
        self.call("env.vm.stop", json!({"vm_id": "vm-a"}))
    }

    fn resume(&self) -> Result<Value, String> {
        self.call("env.vm.resume", json!({"vm_id": "vm-a"}))
    }

    fn state(&self) -> Vec<u8> {
        self.ok("vm.state.save", json!({"vm": "vm-a", "name": "s"}));
        fs::read(self.base.join("instances/vm-a/snapshots/s")).unwrap()
    }

    fn kept(&self) -> PathBuf {
        self.base.join("instances/vm-a/auto/state.xnr")
    }

    /// What only the page may do: how it went, and what the answer was.
    fn post(&self, what: &str, body: Value) -> (u16, Value) {
        let out = self.run(&["ui"]);
        let text = String::from_utf8(out.stdout).unwrap();
        let url = text.trim().strip_prefix("XNR_HUB_UI_URL=http://");
        let (host, token) = url.unwrap().split_once("/#token=").unwrap();
        let mut stream = TcpStream::connect(host).unwrap();
        let body = body.to_string();
        write!(
            stream,
            "POST /api/live/vm-a/{what} HTTP/1.1\r\nHost: {host}\r\nX-XNR-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let status = answer.split(' ').nth(1).unwrap().parse().unwrap();
        let body = answer.split_once("\r\n\r\n").unwrap().1;
        (status, serde_json::from_str(body).unwrap())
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

#[test]
fn a_machine_goes_on_with_another_hub_as_if_nothing_had_been() {
    let Some(env) = Env::new("same") else {
        return;
    };
    // Never stopped.
    env.start("BUSY.X", 40);
    let before = env.state();
    env.go_on(50);
    let after = env.state();
    assert!(before != after);

    // By `env.vm.stop`, and then by the end of the hub, which needs no force now.
    env.start("BUSY.X", 40);
    let stopped = env.stop().unwrap();
    assert_eq!(
        (&stopped["was_running"], &stopped["saved"]),
        (&json!(true), &json!(true))
    );
    let vm = env.vm("vm-a");
    assert_eq!(
        (&vm["running"], &vm["saved"]["program"]),
        (&json!(false), &json!("BUSY.X"))
    );
    assert_eq!(env.resume().unwrap()["program"], "BUSY.X");
    assert!(env.state() == before);
    assert!(env.resume().unwrap_err().contains("runs a program"));
    assert_eq!(env.try_run(&["stop"]).unwrap()["stopped"], true);
    assert!(env.vm("vm-a")["saved"]["at_ms"].is_u64());
    let there = env.resume().unwrap();
    assert!(env.state() == before, "{there}");
    env.go_on(50);
    assert!(env.state() == after);

    // Forced, the machine goes back to what was kept before.
    let forced = env.ok("env.vm.stop", json!({"vm_id": "vm-a", "force": true}));
    assert_eq!(forced["saved"], false);
    env.resume().unwrap();
    assert!(env.state() == before);
    // To start is still from the beginning.
    env.stop().unwrap();
    env.ok("env.vm.start", json!({"vm_id": "vm-a"}));
    let gone_on = env.call("vm.run_frames", json!({"vm": "vm-a", "frames": 1}));
    assert!(gone_on.is_err());
    // A program that is not there ends nothing for ever.
    env.start("BUSY.X", 5);
    let missing = json!({"vm": "vm-a", "path": "NOT.X", "max_frames": 5});
    assert!(env.call("vm.app.run", missing).is_err());
    assert_eq!(env.stop().unwrap()["saved"], false);
}

#[test]
fn what_can_not_be_kept_is_not_lost_by_mistake() {
    let Some(env) = Env::new("writes") else {
        return;
    };
    env.start("BUSY.X", 20);
    let before = env.state();
    env.stop().unwrap();

    env.start("WRITES.X", 20);
    let why = env.stop().unwrap_err();
    assert!(why.contains("writing: ") && why.contains("force"), "{why}");
    let vm = env.vm("vm-a");
    assert_eq!(vm["running"], true);
    assert!(
        vm["not_saved"].as_str().unwrap().starts_with("writing: "),
        "{vm}"
    );
    let why = env.try_run(&["stop"]).unwrap_err();
    assert!(
        why.contains("vm-a (writing: ") && why.contains("--force"),
        "{why}"
    );
    env.go_on(1);
    // What was kept before is as it was.
    assert_eq!(env.try_run(&["stop", "--force"]).unwrap()["stopped"], true);
    assert_eq!(env.resume().unwrap()["program"], "BUSY.X");
    assert!(env.state() == before);
}

#[test]
fn what_is_of_no_use_is_said_and_stays() {
    let Some(env) = Env::new("refused") else {
        return;
    };
    assert!(env.resume().unwrap_err().contains("nothing is saved"));
    env.start("BUSY.X", 20);
    let before = env.state();
    env.stop().unwrap();
    let good = fs::read(env.kept()).unwrap();
    let line = good.iter().position(|byte| *byte == b'\n').unwrap() + 1;

    let mut version = good.clone();
    version[line + 16] ^= 0xFF;
    // Whole, but of a machine that has other parts.
    let whole = sum(&[&version[line + 16..]]).to_le_bytes();
    version[line + 8..line + 16].copy_from_slice(&whole);
    let mut about: Value = serde_json::from_slice(&good[..line]).unwrap();
    about["spec"]["memory_mb"] = 3.into();
    let mut other = about.to_string().into_bytes();
    other.push(b'\n');
    other.extend(&good[line..]);
    for (bytes, reason) in [
        (&version[..], "version: "),
        (&other, "other: "),
        (&good[..good.len() / 2], "damaged: "),
        (&good[..line / 2], "damaged: "),
    ] {
        fs::write(env.kept(), bytes).unwrap();
        let why = env.resume().unwrap_err();
        assert!(why.contains(reason) && why.contains("still there"), "{why}");
        assert_eq!(env.vm("vm-a")["running"], false);
        assert!(fs::read(env.kept()).unwrap() == bytes);
    }
    // A hub that ended in the middle of the next one left a part of it.
    fs::write(env.kept(), &good).unwrap();
    fs::write(env.kept().with_extension("xnr.part"), &good[..100]).unwrap();
    env.try_run(&["stop"]).unwrap();
    env.resume().unwrap();
    assert!(env.state() == before);
    assert_eq!(env.stop().unwrap()["saved"], true);

    // It goes with its machine, and no copy has it.
    let copy = json!({"source_vm": "vm-a", "target_vm": "copy"});
    env.ok("env.vm.clone", copy.clone());
    assert!(env.vm("copy")["saved"].is_null());
    let left = env.base.join("instances/copy/auto");
    env.ok("env.vm.destroy", json!({"vm_id": "copy"}));
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join("state.xnr"), &good).unwrap();
    env.ok("env.vm.clone", copy);
    assert!(env.vm("copy")["saved"].is_null());
}

#[test]
fn a_machine_that_is_paused_or_stands_still_is_kept() {
    let Some(env) = Env::new("still") else {
        return;
    };
    let (status, job) = env.post("start", json!({"path": "BUSY.X"}));
    assert_eq!(status, 200, "{job}");
    thread::sleep(Duration::from_millis(500));
    // Not while somebody plays, and nobody goes back then.
    assert!(!env.kept().exists());
    assert!(env.resume().is_err());
    env.post("pause", json!({}));
    let job = job["job_id"].as_str().unwrap();
    let over = env
        .try_run(&["job", "wait", job, "--seconds", "15"])
        .unwrap();
    assert_eq!(over["result"]["saved"], true, "{over}");
    let paused = env.vm("vm-a")["saved"].clone();
    assert!(paused["vm_frame"].as_u64().unwrap() > 0, "{paused}");

    env.go_on(7);
    let moved = Instant::now();
    assert_eq!(env.vm("vm-a")["saved"], paused);
    let now = env.state();
    while env.vm("vm-a")["saved"] == paused {
        assert!(moved.elapsed() < Duration::from_secs(60));
        thread::sleep(Duration::from_secs(1));
    }
    assert!(moved.elapsed() > Duration::from_secs(25));
    let kept = fs::read(env.kept()).unwrap();
    assert!(kept.ends_with(&now));

    // A person who plays is paused when the hub ends, and is where they were.
    assert_eq!(env.post("start", json!({})).0, 200);
    thread::sleep(Duration::from_millis(300));
    env.try_run(&["stop"]).unwrap();
    let last = env.vm("vm-a")["saved"].clone();
    assert!(
        last["vm_frame"].as_u64() > paused["vm_frame"].as_u64(),
        "{last}"
    );
    assert_eq!(env.resume().unwrap()["vm_frame"], last["vm_frame"]);
    assert_eq!(env.post("start", json!({})).0, 200);
}
