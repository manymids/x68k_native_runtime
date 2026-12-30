//! That one hub stays for an environment: all of the commands find it, only one is
//! ever there, and who has the token for clients cannot approve.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const PATIENCE: Duration = Duration::from_secs(20);
const MACRO: &str = "macro.three_vm_pipeline";

/// An environment, whose hub ends with it.
struct Env {
    base: PathBuf,
}

impl Env {
    fn new(name: &str) -> Option<Self> {
        let xnr = xnr_exe();
        if !xnr.is_file() {
            eprintln!("skipping {name}: missing {}", xnr.display());
            return None;
        }
        let base = std::env::temp_dir().join(format!("xnr-hub-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let env = Self { base };
        assert!(env.run(&["demo-init"]).status.success());
        // bra to itself, for ever
        let mut endless = b"HU\0\0".to_vec();
        endless.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2]);
        endless.resize(64, 0);
        endless.extend([0x60, 0xFE]);
        fs::write(env.base.join("workspace/vms/vm-a/LOOP.X"), endless).unwrap();
        Some(env)
    }

    fn command(&self, words: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xnr-hub"));
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        command.current_dir(root).arg("--env").arg(&self.base);
        command.arg("--xnr").arg(xnr_exe()).args(words);
        command
    }

    fn run(&self, words: &[&str]) -> Output {
        self.command(words).output().unwrap()
    }

    fn ok(&self, words: &[&str]) -> Value {
        let out = self.run(words);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{words:?}: {error}");
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn refused(&self, words: &[&str]) -> String {
        let out = self.run(words);
        assert!(!out.status.success(), "{words:?}");
        String::from_utf8(out.stderr).unwrap()
    }

    fn place(&self) -> Value {
        let text = fs::read(self.base.join("run/hub.json")).unwrap();
        serde_json::from_slice(&text).unwrap()
    }

    /// The port and the token for a person, as `ui` prints them.
    fn page(&self) -> (u64, String) {
        let out = self.run(&["ui"]);
        let text = String::from_utf8(out.stdout).unwrap();
        let url = text
            .trim()
            .strip_prefix("XNR_HUB_UI_URL=http://127.0.0.1:")
            .unwrap();
        let (port, token) = url.split_once("/#token=").unwrap();
        (port.parse().unwrap(), token.into())
    }

    fn audit(&self) -> String {
        fs::read_to_string(self.base.join("logs/audit.jsonl")).unwrap()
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

fn http(port: u64, token: &str, method: &str, path: &str, body: &Value) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
    let body = body.to_string();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-XNR-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer.split(' ').nth(1).unwrap().parse().unwrap();
    let body = answer.split_once("\r\n\r\n").unwrap().1;
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

fn runs(list: &Value, vm: &str) -> bool {
    let vms = list["vms"].as_array().unwrap();
    let vm = vms.iter().find(|one| one["vm_id"] == vm).unwrap();
    vm["running"].as_bool().unwrap()
}

struct Mcp {
    child: Child,
    lines: std::io::Lines<BufReader<std::process::ChildStdout>>,
}

impl Mcp {
    fn start(env: &Env) -> Self {
        let mut command = env.command(&["mcp"]);
        let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Self { child, lines }
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{message}").unwrap();
    }

    fn ask(&mut self, id: u64, name: &str, arguments: Value) {
        self.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        }));
    }

    fn call(&mut self, service_id: &str, arguments: Value) -> Value {
        let arguments = json!({"service_id": service_id, "arguments": arguments});
        self.ask(1, "service.call", arguments);
        let answer = self.answer();
        assert_eq!(answer["id"], 1, "{answer}");
        assert_ne!(answer["result"]["isError"], true, "{answer}");
        answer["result"]["structuredContent"].clone()
    }

    fn answer(&mut self) -> Value {
        serde_json::from_str(&self.lines.next().unwrap().unwrap()).unwrap()
    }

    fn end(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn all_commands_share_one_hub_and_its_vms_stay() {
    let Some(env) = Env::new("shared") else {
        return;
    };
    assert_eq!(env.ok(&["status"])["running"], false);
    env.ok(&["call", "env.vm.start", "--args", r#"{"vm_id":"vm-a"}"#]);
    let pid = env.ok(&["status"])["pid"].clone();

    let mut mcp = Mcp::start(&env);
    let list = mcp.call("env.vm.list", json!({}));
    assert!(runs(&list, "vm-a"));
    let (port, operator) = env.page();
    let (status, list) = http(port, &operator, "GET", "/api/vms", &json!({}));
    assert_eq!((status, runs(&list, "vm-a")), (200, true));

    // What an MCP client starts stays when it ends.
    mcp.call("env.vm.start", json!({"vm_id": "vm-b"}));
    mcp.end();
    let list = env.ok(&["call", "env.vm.list"]);
    assert!(runs(&list, "vm-b"));

    // A job of one command is there for the next ones.
    let run = r#"{"vm":"vm-a","path":"LOOP.X","max_frames":36000}"#;
    let job = env.ok(&["call", "vm.app.run", "--detach", "--args", run]);
    let job = job["job_id"].as_str().unwrap();
    assert_eq!(env.ok(&["job", "status", job])["status"], "running");
    assert_eq!(env.ok(&["status"])["jobs_under_way"], 1);
    env.ok(&["job", "cancel", job]);
    let over = env.ok(&["job", "wait", job, "--seconds", "15"]);
    assert_eq!(over["status"], "cancelled", "{over}");

    // Nothing that is under way is lost by mistake.
    let job = env.ok(&["call", "vm.app.run", "--detach", "--args", run]);
    let why = env.refused(&["stop"]);
    assert!(
        why.contains(&format!("vm-a ({})", job["job_id"].as_str().unwrap())),
        "{why}"
    );
    assert_eq!(env.ok(&["status"])["pid"], pid);
    assert_eq!(env.ok(&["stop", "--force"])["stopped"], true);
    assert_eq!(env.ok(&["status"])["running"], false);
    assert!(!env.base.join("run/hub.json").exists());
    assert!(!env.base.join("run/operator.token").exists());
    assert_eq!(env.ok(&["stop"])["stopped"], false);
}

#[test]
fn an_mcp_client_can_cancel_a_call_at_the_hub() {
    let Some(env) = Env::new("cancel") else {
        return;
    };
    let mut mcp = Mcp::start(&env);
    mcp.call("env.vm.start", json!({"vm_id": "vm-a"}));
    let run = json!({"service_id": "vm.app.run",
        "arguments": {"vm": "vm-a", "path": "LOOP.X", "max_frames": 36000}});
    let cancel = |id: u64| {
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": {"requestId": id}})
    };
    let began = Instant::now();
    mcp.ask(7, "service.call", run.clone());
    let wait_until_busy = |mcp: &mut Mcp, busy: bool| {
        // A cancelled call gets no answer, so the next one is that to the list.
        while mcp.call("env.vm.list", json!({}))["vms"][0]["busy_with"].is_null() == busy {
            assert!(began.elapsed() < PATIENCE);
            thread::sleep(Duration::from_millis(50));
        }
    };
    wait_until_busy(&mut mcp, true);
    mcp.send(&cancel(7));
    wait_until_busy(&mut mcp, false);

    // At once, so that it can come to the hub before the call. The client waits
    // at its end for what it asked, which would take minutes.
    mcp.ask(8, "service.call", run);
    mcp.send(&cancel(8));
    mcp.end();
    assert!(began.elapsed() < PATIENCE);
    let list = env.ok(&["call", "env.vm.list"]);
    assert!(list["vms"][0]["busy_with"].is_null(), "{list}");
}

#[test]
fn many_starts_at_one_time_give_one_hub() {
    let Some(env) = Env::new("race") else {
        return;
    };
    let all: Vec<Child> = (0..8)
        .map(|_| {
            let mut command = env.command(&["ui"]);
            command.stdout(Stdio::piped()).stderr(Stdio::piped());
            command.spawn().unwrap()
        })
        .collect();
    let pages: Vec<Output> = all
        .into_iter()
        .map(|child| child.wait_with_output().unwrap())
        .collect();
    for page in &pages {
        let error = String::from_utf8_lossy(&page.stderr);
        assert!(page.status.success(), "{error}");
        // The address has the port and the token, which are of one hub only.
        assert_eq!(page.stdout, pages[0].stdout);
    }

    // Nobody else gets the environment, and is told why.
    assert_eq!(env.run(&["serve"]).status.code(), Some(3));
    let mut alone = env.command(&["--standalone", "call", "env.vm.list"]);
    let alone = alone.output().unwrap();
    assert!(!alone.status.success());
    let why = String::from_utf8(alone.stderr).unwrap();
    assert!(why.contains("already has this environment"), "{why}");
}

#[test]
fn a_new_hub_comes_after_one_that_was_killed() {
    let Some(env) = Env::new("killed") else {
        return;
    };
    let mut serve = env.command(&["serve"]);
    let mut serve = serve.stdout(Stdio::piped()).spawn().unwrap();
    // It says when it is ready.
    let mut line = String::new();
    let mut said = BufReader::new(serve.stdout.take().unwrap());
    said.read_line(&mut line).unwrap();
    assert!(line.starts_with("XNR_HUB_PORT="), "{line}");
    let mut mcp = Mcp::start(&env);
    mcp.call("env.vm.start", json!({"vm_id": "vm-a"}));
    let old = env.place();
    assert_eq!(old["pid"], serve.id());

    serve.kill().unwrap();
    serve.wait().unwrap();
    // It left its files, and a client that knows only the old one goes on.
    assert_eq!(env.place(), old);
    let list = mcp.call("env.vm.list", json!({}));
    assert!(!runs(&list, "vm-a"));
    mcp.end();
    let new = env.place();
    assert_ne!(new["pid"], old["pid"]);
    assert_ne!(new["client_token"], old["client_token"]);
}

#[test]
fn a_client_cannot_do_what_only_a_person_may() {
    let Some(env) = Env::new("roles") else {
        return;
    };
    env.ok(&["call", "env.vm.list"]);
    let place = env.place();
    let (port, client) = (
        place["port"].as_u64().unwrap(),
        place["client_token"].as_str().unwrap(),
    );
    let approval = json!({"service_id": MACRO, "version": "1.0.0", "approved_by": "human"});
    let disable = json!({"service_id": MACRO, "version": "1.0.0"});
    for (method, path, body) in [
        ("POST", "/api/approve", &approval),
        ("POST", "/api/disable", &disable),
        ("POST", "/api/shutdown", &json!({})),
        ("POST", "/api/call", &json!({"service_id": "env.vm.list"})),
        ("GET", "/api/audit", &json!({})),
        ("GET", "/api/approve", &json!({})),
    ] {
        let (status, body) = http(port, client, method, path, body);
        assert_eq!(status, 403, "{path}: {body}");
    }
    assert_eq!(http(port, "", "GET", "/api/hub", &json!({})).0, 403);

    // It cannot say that it is a person either, nor is there a tool for it.
    for name in ["service.approve", "approve", "macro.approve"] {
        let body = json!({"as": "human_cli", "name": name, "arguments": approval});
        assert_eq!(http(port, client, "POST", "/api/tool", &body).0, 400);
    }
    let body = json!({"as": "human_gui", "name": "service.call",
        "arguments": {"service_id": "env.vm.list"}});
    assert_eq!(http(port, client, "POST", "/api/tool", &body).0, 200);
    let audit = env.audit();
    assert!(audit.contains(r#""kind":"client""#), "{audit}");
    assert!(!audit.contains(r#""kind":"human"#), "{audit}");
    assert!(!audit.contains(client), "the token is in the audit log");

    // The person can, also while the hub runs.
    let approve = env.run(&["approve", MACRO, "1.0.0", "--by", "tester"]);
    assert!(approve.status.success(), "{approve:?}");
    assert!(env.audit().contains(r#""kind":"human"#));
    let about = env.ok(&["describe", MACRO]);
    assert!(about.to_string().contains("published"), "{about}");
    let (port, operator) = env.page();
    assert_ne!(operator, client);
    let (status, _) = http(port, &operator, "GET", "/api/audit", &json!({}));
    assert_eq!(status, 200);
}

#[test]
fn a_hub_ends_when_nobody_needs_it() {
    let Some(env) = Env::new("idle") else {
        return;
    };
    let mut serve = env.command(&["serve", "--idle-exit", "2"]);
    let mut serve = serve.stdout(Stdio::null()).spawn().unwrap();
    // It waits for news all the time, which is no need for the hub.
    let mut mcp = Mcp::start(&env);
    env.ok(&["call", "env.vm.start", "--args", r#"{"vm_id":"vm-a"}"#]);
    // Longer than it would stay without the VM.
    thread::sleep(Duration::from_secs(4));
    assert!(serve.try_wait().unwrap().is_none());
    env.ok(&["call", "env.vm.stop", "--args", r#"{"vm_id":"vm-a"}"#]);
    // One that was made is saved, so it does not need the hub either.
    env.ok(&["call", "env.vm.create", "--args", r#"{"vm_id":"vm-new"}"#]);
    let deadline = Instant::now() + PATIENCE;
    while serve.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(50));
    }
    assert!(serve.wait().unwrap().success());
    assert!(!env.base.join("run/hub.json").exists());
    // The client does not bring it back until it has something to do.
    thread::sleep(Duration::from_secs(3));
    assert_eq!(env.ok(&["status"])["running"], false);
    assert!(!runs(&mcp.call("env.vm.list", json!({})), "vm-new"));
    mcp.end();
}

fn ids(list: &Value) -> Vec<&str> {
    let vms = list["vms"].as_array().unwrap();
    vms.iter().map(|vm| vm["vm_id"].as_str().unwrap()).collect()
}

#[test]
fn vms_that_were_made_come_back_with_the_next_hub() {
    let Some(env) = Env::new("saved") else {
        return;
    };
    let call = |service: &str, arguments: Value| {
        env.ok(&["call", service, "--args", &arguments.to_string()])
    };
    call(
        "env.vm.create",
        json!({"vm_id": "vm-new", "profile": "x68k-ext-lab", "memory_mb": 4, "writable": true}),
    );
    call(
        "vm.file.write",
        json!({"vm": "vm-new", "path": "A.TXT", "data_base64": "aGk="}),
    );
    call("env.vm.stop", json!({"vm_id": "vm-new"}));
    call(
        "env.vm.clone",
        json!({"source_vm": "vm-new", "target_vm": "vm-copy"}),
    );
    env.ok(&["stop"]);

    let list = call("env.vm.list", json!({}));
    assert!(list["unusable"].is_null(), "{list}");
    assert_eq!(
        ids(&list),
        ["vm-a", "vm-b", "vm-c", "vm-copy", "vm-ext", "vm-new"]
    );
    assert_eq!(list["vms"][3]["profile"], "x68k-ext-lab");
    let file = call("vm.file.read", json!({"vm": "vm-copy", "path": "A.TXT"}));
    assert_eq!(file["data_base64"], "aGk=", "{file}");
    // One that is destroyed stays away.
    call("env.vm.destroy", json!({"vm_id": "vm-new"}));
    call("env.vm.stop", json!({"vm_id": "vm-copy"}));
    env.ok(&["stop"]);

    // What can not be used is told, and nothing of it is touched.
    let instances = env.base.join("instances");
    let good = fs::read_to_string(instances.join("vm-copy/profile.json")).unwrap();
    let too_large = good
        .replace("vm-copy", "vm-large")
        .replace(r#""memory_mb": 4"#, r#""memory_mb": 400"#);
    for (name, text) in [
        ("vm-broken", "{"),
        ("vm-other", good.as_str()),
        ("vm-large", too_large.as_str()),
    ] {
        fs::create_dir_all(instances.join(name)).unwrap();
        fs::write(instances.join(name).join("profile.json"), text).unwrap();
    }
    let list = call("env.vm.list", json!({}));
    assert_eq!(ids(&list), ["vm-a", "vm-b", "vm-c", "vm-copy", "vm-ext"]);
    let why = |name: &str| list["unusable"][name].as_str().unwrap();
    assert!(why("vm-other").contains("vm-copy"), "{list}");
    assert!(why("vm-large").contains("memory_mb"), "{list}");
    let refused = env.refused(&[
        "call",
        "env.vm.create",
        "--args",
        r#"{"vm_id":"vm-broken"}"#,
    ]);
    assert!(refused.contains("made before"), "{refused}");
    let broken = fs::read_to_string(instances.join("vm-broken/profile.json"));
    assert_eq!(broken.unwrap(), "{");
}

#[test]
fn who_shows_the_hub_is_told_of_changes() {
    let Some(env) = Env::new("events") else {
        return;
    };
    let (port, token) = env.page();
    let get = |token: &str, path: &str| http(port, token, "GET", path, &json!({}));
    let (_, first) = get(&token, "/api/events?after=0");
    let all = json!([
        "vms",
        "jobs",
        "services",
        "screens",
        "audit",
        "software",
        "recordings"
    ]);
    assert_eq!(first["changed"], all);

    // To look is no change and no call: else a page would wake itself for ever.
    let audit = env.audit();
    assert_eq!(get(&token, "/api/vms").0, 200);
    let (status, view) = get(&token, "/api/view/vm-a");
    assert_eq!((status, &view["running"]), (200, &json!(false)));
    assert_eq!(env.audit(), audit);
    let (_, list) = get(&token, "/api/vms");
    assert!(!runs(&list, "vm-a"), "a look started it");

    let after = first["now"].as_u64().unwrap();
    let waiter = {
        let token = token.clone();
        let path = format!("/api/events?after={after}&topics=vms");
        thread::spawn(move || {
            let answer = http(port, &token, "GET", &path, &json!({}));
            (answer, Instant::now())
        })
    };
    thread::sleep(Duration::from_millis(300));
    assert!(!waiter.is_finished());
    env.ok(&["call", "env.vm.start", "--args", r#"{"vm_id":"vm-a"}"#]);
    let done = Instant::now();
    let ((_, told), at) = waiter.join().unwrap();
    assert_eq!(told["changed"], json!(["vms"]));
    assert!(at.saturating_duration_since(done) < Duration::from_secs(1));

    // The end of a job is told as well as its beginning, and that a program ran.
    let run = r#"{"vm":"vm-a","path":"LOOP.X","max_frames":2}"#;
    let now = told["now"].as_u64().unwrap();
    env.ok(&["call", "vm.app.run", "--args", run]);
    let (_, told) = get(&token, &format!("/api/events?after={now}"));
    assert_eq!(told["changed"], json!(["vms", "jobs", "screens", "audit"]));

    let (_, view) = get(&token, "/api/view/vm-a");
    assert_eq!(view["running"], true, "{view}");
    assert!(view["png_base64"].as_str().unwrap().starts_with("iVBOR"));

    let client = env.place()["client_token"].as_str().unwrap().to_string();
    assert_eq!(get(&client, "/api/events?after=0").0, 200);
    assert_eq!(get(&client, "/api/view/vm-a").0, 403);
}

#[test]
fn an_mcp_client_is_told_when_others_change_the_tools() {
    let Some(env) = Env::new("tools") else {
        return;
    };
    let mut mcp = Mcp::start(&env);
    mcp.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-11-25"}}));
    assert_eq!(mcp.answer()["result"]["protocolVersion"], "2025-11-25");
    let asked = Instant::now();
    assert!(env.run(&["disable", MACRO, "1.0.0"]).status.success());
    // It has asked for nothing.
    assert_eq!(mcp.answer()["method"], "notifications/tools/list_changed");
    assert!(asked.elapsed() < Duration::from_secs(5));
    mcp.end();
}

#[test]
fn a_hub_that_cannot_start_says_why() {
    let Some(env) = Env::new("broken") else {
        return;
    };
    fs::write(env.base.join("env.yaml"), "schema_version: nonsense\n").unwrap();
    let asked = Instant::now();
    let why = env.refused(&["call", "env.vm.list"]);
    assert!(why.contains("the hub did not start"), "{why}");
    assert!(asked.elapsed() < Duration::from_secs(10));
    let none = env.base.join("none");
    let mut command = Command::new(env!("CARGO_BIN_EXE_xnr-hub"));
    let out = command.arg("--env").arg(&none).arg("mcp").output().unwrap();
    assert!(!out.status.success() && !none.exists());
}
