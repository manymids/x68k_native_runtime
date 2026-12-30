//! Software and disk images: a machine starts with copies of them, what the user
//! gave is never written, and a client can neither add some nor see where it is.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

const FLOPPY: usize = 1_261_568;

/// An environment, whose hub ends with it.
struct Env {
    base: PathBuf,
}

impl Env {
    fn new(name: &str) -> Option<Self> {
        if !xnr_exe().is_file() {
            eprintln!("skipping {name}: missing {}", xnr_exe().display());
            return None;
        }
        let base = std::env::temp_dir().join(format!("xnr-soft-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let env = Self { base };
        assert!(env.run(&["demo-init"]).status.success());
        Some(env)
    }

    fn run(&self, words: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xnr-hub"));
        command.arg("--env").arg(self.base.join("env"));
        command.arg("--xnr").arg(xnr_exe()).args(words);
        command.output().unwrap()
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

    fn call(&self, service: &str, arguments: Value) -> Value {
        self.ok(&["call", service, "--args", &arguments.to_string()])
    }

    fn call_refused(&self, service: &str, arguments: Value) -> String {
        self.refused(&["call", service, "--args", &arguments.to_string()])
    }

    /// Runs a program and gives what is on the screen as text.
    fn play(&self, vm: &str, program: &str) -> String {
        let run = json!({"vm": vm, "path": program, "max_frames": 60});
        let body = self.call("vm.app.run", run);
        body["console"].as_str().unwrap().to_string()
    }

    fn list(&self) -> Vec<Value> {
        let list = self.ok(&["software", "list"]);
        list["software"].as_array().unwrap().clone()
    }

    fn vms(&self) -> Vec<Value> {
        let list = self.ok(&["call", "env.vm.list"]);
        list["vms"].as_array().unwrap().clone()
    }

    fn program(&self, name: &str) -> Vec<u8> {
        fs::read(self.base.join("env/workspace/vms/vm-a").join(name)).unwrap()
    }

    /// A folder in `library` with `game.txt` and more files.
    fn software(&self, library: &str, id: &str, game: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let folder = self.base.join(library).join(id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("game.txt"), game).unwrap();
        for (name, bytes) in files {
            let path = folder.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        folder
    }

    fn add_to_env(&self, text: &str) {
        let path = self.base.join("env/env.yaml");
        let yaml = fs::read_to_string(&path).unwrap();
        fs::write(path, yaml.replace("\nvms:", &format!("\n{text}\nvms:"))).unwrap();
    }

    fn http(&self, role: &str, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let run = self.base.join("env/run");
        let place: Value =
            serde_json::from_slice(&fs::read(run.join("hub.json")).unwrap()).unwrap();
        let token = match role {
            "operator" => fs::read_to_string(run.join("operator.token")).unwrap(),
            _ => place["client_token"].as_str().unwrap().to_string(),
        };
        let (port, token, body) = (&place["port"], token.trim(), body.to_string());
        let mut stream = TcpStream::connect(("127.0.0.1", port.as_u64().unwrap() as u16)).unwrap();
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

/// Puts small files into the root of an empty disk with sectors of 1 KB and a FAT
/// of 12 bits, each in a cluster of its own.
fn put(disk: &mut [u8], root: usize, data: usize, files: &[(&[u8; 11], &[u8])]) {
    for (number, (name, bytes)) in files.iter().enumerate() {
        assert!(bytes.len() <= 1024);
        let cluster = number + 2;
        for fat in [1024, root - (root - 1024) / 2] {
            // The last one of a chain: 0xFFF in one and a half bytes.
            let at = fat + cluster * 3 / 2;
            let ones: [u8; 2] = if cluster % 2 == 0 {
                [0xFF, 0x0F]
            } else {
                [0xF0, 0xFF]
            };
            disk[at] |= ones[0];
            disk[at + 1] |= ones[1];
        }
        let entry = root + number * 32;
        disk[entry..entry + 11].copy_from_slice(*name);
        disk[entry + 11] = 0x20;
        disk[entry + 26..entry + 28].copy_from_slice(&(cluster as u16).to_le_bytes());
        disk[entry + 28..entry + 32].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        let at = data + number * 1024;
        disk[at..at + bytes.len()].copy_from_slice(bytes);
    }
}

fn floppy(files: &[(&[u8; 11], &[u8])]) -> Vec<u8> {
    let mut disk = vec![0; FLOPPY];
    for fat in [1024, 3 * 1024] {
        disk[fat..fat + 3].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
    }
    put(&mut disk, 5 * 1024, 11 * 1024, files);
    disk
}

/// A SASI hard disk with one part of 100 sectors.
fn hard_disk(files: &[(&[u8; 11], &[u8])]) -> Vec<u8> {
    let mut disk = vec![0; 0x2100];
    disk[0x400..0x404].copy_from_slice(b"X68K");
    disk[0x410..0x418].copy_from_slice(b"Human68k");
    disk[0x418..0x41C].copy_from_slice(&0x21u32.to_be_bytes());
    disk[0x41C..0x420].copy_from_slice(&400u32.to_be_bytes());
    let mut part = vec![0; 100 * 1024];
    part[0x12..0x1E].copy_from_slice(&[4, 0, 1, 2, 0, 1, 2, 0, 0, 100, 0xF8, 1]);
    for fat in [1024, 2048] {
        part[fat..fat + 3].copy_from_slice(&[0xF8, 0xFF, 0xFF]);
    }
    put(&mut part, 3 * 1024, 19 * 1024, files);
    disk.extend(part);
    disk
}

fn all_files(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(all_files(&path));
        } else {
            let bytes = fs::read(&path).unwrap();
            files.push((path, bytes));
        }
    }
    files.sort();
    files
}

const HELLO: &str = "HELLO FROM X68000";
const GEN: &str = "GENERATED RAW.DAT";

#[test]
fn a_folder_starts_as_it_says_and_the_original_stays() {
    let Some(env) = Env::new("folder") else {
        return;
    };
    let (hello, gen) = (env.program("HELLO.X"), env.program("GEN.X"));
    let second = floppy(&[(b"HELLO   X  ", &hello)]);
    let game = "--path\r\nA:\\;A:\\BIN\r\n--before\r\nGEN\r\n--memory\r\n4\r\n--mount\r\nB=second.xdf\r\nHELLO\r\n";
    let files: [(&str, &[u8]); 4] = [
        ("disk/BIN/HELLO.X", &hello),
        ("disk/BIN/GEN.X", &gen),
        ("second.xdf", &second),
        ("title.txt", "題名\r\n遊び方\r\n".as_bytes()),
    ];
    // From a folder that env.yaml names.
    let given = env.software("games", "遊び1", game, &files);
    env.add_to_env(&format!(
        "software_dirs:\n  - \"{}\"",
        env.base
            .join("games")
            .display()
            .to_string()
            .replace('\\', "\\\\")
    ));
    let before = all_files(&given);

    let list = env.list();
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0]["id"], "遊び1");
    assert_eq!(
        (&list[0]["title"], &list[0]["hint"]),
        (&json!("題名"), &json!("遊び方"))
    );
    assert_eq!(list[0]["usable"], true);
    assert_eq!(list[0]["drives"], json!({"A": "disk", "B": "second.xdf"}));

    let made = env.call(
        "env.vm.create",
        json!({"vm_id": "play", "software": "遊び1"}),
    );
    assert_eq!(made["program"], "HELLO", "{made}");
    // By the path of the software, with what is to run before it.
    assert!(env.play("play", "HELLO").contains(HELLO));
    assert!(env.play("play", "B:\\HELLO.X").contains(HELLO));
    let status = env.call("env.vm.start", json!({"vm_id": "play"}));
    assert_eq!(status["status"]["ram_bytes"], 4 << 20, "{status}");
    let raw = env.call("vm.file.list", json!({"vm": "play", "path": "."}));
    assert!(raw.to_string().contains("RAW.DAT"), "{raw}");
    assert_eq!(all_files(&given), before);

    // It stays with the next hub, and without the software.
    env.ok(&["stop", "--force"]);
    fs::remove_dir_all(&given).unwrap();
    assert_eq!(env.list(), Vec::<Value>::new());
    let vms = env.vms();
    let vm = vms.iter().find(|vm| vm["vm_id"] == "play").unwrap();
    assert_eq!(
        (&vm["software"], &vm["program"]),
        (&json!("遊び1"), &json!("HELLO"))
    );
    assert!(env.play("play", "HELLO").contains(HELLO));

    env.call("env.vm.stop", json!({"vm_id": "play"}));
    env.call("env.vm.destroy", json!({"vm_id": "play"}));
    assert!(!env.base.join("env/instances/play").exists());
}

#[test]
fn disk_images_are_added_by_a_person_and_never_written() {
    let Some(env) = Env::new("image") else {
        return;
    };
    let (hello, gen) = (env.program("HELLO.X"), env.program("GEN.X"));
    let files: [(&[u8; 11], &[u8]); 2] = [(b"HELLO   X  ", &hello), (b"GEN     X  ", &gen)];
    for (name, bytes) in [
        ("Disk A.XDF", floppy(&files)),
        ("HARD.HDF", hard_disk(&files)),
    ] {
        let image = env.base.join(name);
        fs::write(&image, &bytes).unwrap();
        // One that is only to read is no worse.
        let mut access = fs::metadata(&image).unwrap().permissions();
        access.set_readonly(true);
        fs::set_permissions(&image, access).unwrap();

        let path = image.to_str().unwrap();
        let added = env.ok(&["software", "add", path, "--program", "HELLO.X"]);
        let id = added["id"].as_str().unwrap();
        let vm = if name == "HARD.HDF" { "hard" } else { "floppy" };
        let made = env.call("env.vm.create", json!({"vm_id": vm, "software": id}));
        assert!(env
            .play(vm, made["program"].as_str().unwrap())
            .contains(HELLO));
        let screen = env.call("vm.screen.capture", json!({"vm": vm}));
        assert!(screen["png_base64"].as_str().unwrap().len() > 100);
        assert!(env.play(vm, "GEN.X").contains(GEN));

        let why = env.call_refused("vm.file.list", json!({"vm": vm}));
        assert!(why.contains("disk image"), "{why}");
        // The machine has written on its own copy only.
        let clone = |mode: &str| json!({"source_vm": vm, "target_vm": "copy", "mode": mode});
        let why = env.call_refused("env.vm.clone", clone("snapshot"));
        assert!(why.contains("stopped"), "{why}");
        env.call("env.vm.stop", json!({"vm_id": vm}));
        let own = all_files(&env.base.join("env/instances").join(vm).join("disks"));
        assert_eq!(own.len(), 1);
        assert!(own[0].1 != bytes);
        assert!(fs::read(&image).unwrap() == bytes);

        env.call("env.vm.clone", clone("stopped"));
        let copy = all_files(&env.base.join("env/instances/copy/disks"));
        assert!(copy[0].1 == own[0].1);
        assert!(env.play("copy", "HELLO.X").contains(HELLO));
        env.call("env.vm.stop", json!({"vm_id": "copy"}));
        env.call("env.vm.destroy", json!({"vm_id": "copy"}));

        let why = env.refused(&["software", "add", path]);
        assert!(why.contains("already"), "{why}");
        let gone = env.ok(&["software", "remove", id]);
        assert!(Path::new(gone["kept_in"].as_str().unwrap())
            .join("game.txt")
            .is_file());
        assert!(env.play(vm, "HELLO.X").contains(HELLO));

        let mut access = fs::metadata(&image).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        access.set_readonly(false);
        fs::set_permissions(&image, access).unwrap();
    }
    assert_eq!(env.list(), Vec::<Value>::new());
    for (name, bytes) in [("short.xdf", &b"no disk"[..]), ("notes.txt", b"text")] {
        let path = env.base.join(name);
        fs::write(&path, bytes).unwrap();
        env.refused(&["software", "add", path.to_str().unwrap()]);
    }
    assert_eq!(env.list(), Vec::<Value>::new());
    let log = fs::read_to_string(env.base.join("env/logs/audit.jsonl")).unwrap();
    assert!(log.contains("software.add") && !log.contains("Disk A.XDF"));
}

#[test]
fn a_client_chooses_but_does_not_add_and_sees_no_path() {
    let Some(env) = Env::new("client") else {
        return;
    };
    let hello = env.program("HELLO.X");
    let disk: [(&str, &[u8]); 1] = [("disk/HELLO.X", &hello)];
    env.software("games", "good", "HELLO.X\n", &disk);
    for (id, game) in [
        ("up", "--mount\nB=..\nHELLO.X\n"),
        ("away", "--mount\nB=C:\\Windows\nHELLO.X\n"),
        ("option", "--trace\nC:\\x\nHELLO.X\n"),
    ] {
        env.software("games", id, game, &disk);
    }
    env.software("games", "empty", "HELLO.X\n", &[]);
    env.add_to_env("software_dirs: [../games]");

    let list = env.list();
    assert_eq!(list.len(), 5);
    for item in &list {
        assert_eq!(item["usable"], item["id"] == "good", "{item}");
        if item["id"] != "good" {
            let asked = json!({"vm_id": "bad", "software": item["id"]});
            env.call_refused("env.vm.create", asked);
        }
    }
    env.call(
        "env.vm.create",
        json!({"vm_id": "good", "software": "good"}),
    );
    env.call_refused(
        "env.vm.create",
        json!({"vm_id": "bad", "software": "../games/good"}),
    );
    assert_eq!(env.vms().len(), 5);
    assert!(!env.base.join("env/instances/bad").exists());

    // Nothing of what a client can ask tells where the software is.
    let policy = env.ok(&["call", "env.policy.describe"]);
    for told in [json!(list), json!(env.vms()), policy] {
        assert!(!told.to_string().contains("games"), "{told}");
    }

    let body = json!({"path": env.base.join("x.xdf"), "id": "good"});
    for path in ["/api/software/add", "/api/software/remove"] {
        assert_eq!(env.http("client", "POST", path, &body).0, 403);
        assert_eq!(env.http("operator", "POST", path, &body).0, 400);
    }
    let (status, seen) = env.http("operator", "GET", "/api/software", &json!({}));
    assert_eq!(
        (status, seen["software"].as_array().unwrap().len()),
        (200, 5)
    );

    // Without the capability there is nothing of it.
    env.ok(&["stop", "--force"]);
    let yaml = env.base.join("env/env.yaml");
    let text = fs::read_to_string(&yaml).unwrap();
    fs::write(&yaml, text.replace("  - software.*\n", "")).unwrap();
    for (service, asked) in [
        ("software.list", json!({})),
        (
            "env.vm.create",
            json!({"vm_id": "more", "software": "good"}),
        ),
    ] {
        let why = env.call_refused(service, asked);
        assert!(why.contains("software.use"), "{why}");
    }
    env.ok(&["stop", "--force"]);

    // Where a build of a client can write is no place for software.
    fs::write(&yaml, text.replace("[../games]", "[workspace/vms]")).unwrap();
    let why = env.refused(&["call", "env.vm.list"]);
    assert!(why.contains("workspace_root"), "{why}");
}

#[test]
fn shared_drives_are_there() {
    let Some(env) = Env::new("shared") else {
        return;
    };
    env.add_to_env(
        "shared_drives:\n  - id: tools\n    relative_path: shared/tools\n    access: ro\n  - id: exchange\n    relative_path: shared/exchange\n    access: rw",
    );
    let shared = env.base.join("env/workspace/shared");
    for name in ["tools", "exchange"] {
        fs::create_dir_all(shared.join(name)).unwrap();
        fs::write(shared.join(name).join("GEN.X"), env.program("GEN.X")).unwrap();
        fs::write(shared.join(name).join("HELLO.X"), env.program("HELLO.X")).unwrap();
    }
    let ids = json!(["tools", "exchange"]);
    env.call(
        "env.vm.create",
        json!({"vm_id": "both", "shared_mounts": ids}),
    );
    let vms = env.vms();
    let vm = vms.iter().find(|vm| vm["vm_id"] == "both").unwrap();
    assert_eq!(vm["shared_drives"], json!({"D": "tools", "C": "exchange"}));
    assert!(env.play("both", "D:\\HELLO.X").contains(HELLO));
    assert!(env.play("both", "C:\\HELLO.X").contains(HELLO));

    env.call_refused(
        "env.vm.create",
        json!({"vm_id": "no", "shared_mounts": ["none"]}),
    );
    let many = json!(["tools", "tools", "tools", "tools"]);
    env.call_refused(
        "env.vm.create",
        json!({"vm_id": "no", "shared_mounts": many}),
    );
}
