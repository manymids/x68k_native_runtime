//! T-SVC-001 and T-SVC-002: `xnr describe` and `xnr invoke` from outside, as
//! another program uses them.

use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

mod guest;

/// The program under test. `XNR_EXE` names it where the tests do not run on the
/// machine that built them.
fn xnr() -> std::ffi::OsString {
    std::env::var_os("XNR_EXE").unwrap_or_else(|| env!("CARGO_BIN_EXE_xnr").into())
}
const TOOL: &[u8] = include_bytes!("../../../tests/guest/service/tool.x");

/// How many times longer everything may take here. Programs have to get
/// somewhere before a limit or a cancel comes, and in an emulator or on a small
/// machine they need more time: `XNR_TEST_SLOWNESS=20`.
fn slowness() -> u32 {
    std::env::var("XNR_TEST_SLOWNESS").map_or(1, |text| text.parse().unwrap())
}

fn millis(count: u32) -> Duration {
    Duration::from_millis(count.into()) * slowness()
}

/// A folder with a configuration, which goes at the end.
struct Host(PathBuf);

impl Host {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("xnr-service-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in ["tools", "input", "shared", "secret", "work"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        fs::write(root.join("tools/TOOL.X"), TOOL).unwrap();
        fs::write(root.join("tools/BAD.X"), [b'?'; 100]).unwrap();
        fs::write(root.join("input/IN.TXT"), b"in").unwrap();
        let one = |program: &str| {
            json!({"drive": "D", "mount": "tools", "program": program, "mounts": ["input", "shared", "out"],
                   "env": {"path": "D:\\"}})
        };
        let config = json!({
            "schema_version": 1,
            "work_root": "work",
            "applications": {"tool": one("TOOL.X"), "bad": one("BAD.X"), "gone": one("GONE.X")},
            "mounts": {
                "tools": {"kind": "folder", "path": "tools", "access": "ro"},
                "input": {"kind": "folder", "path": "input", "access": "ro"},
                "shared": {"kind": "folder", "path": "shared", "access": "rw"},
                "secret": {"kind": "folder", "path": "secret", "access": "rw"},
                "out": {"kind": "work"},
            },
            "limits": {"wall_ms": 20_000 * slowness(), "output_bytes": 100_000, "written_bytes": 50_000, "created_files": 20,
                       "artifact_bytes": 40_000, "request_bytes": 100_000},
        });
        fs::write(root.join("config.json"), config.to_string()).unwrap();
        Self(root)
    }

    fn command(&self, operation: &str) -> Command {
        let mut command = Command::new(xnr());
        command
            .args([operation, "--config"])
            .arg(self.0.join("config.json"));
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// Send bytes, end the input, and take the one result.
    fn send(&self, bytes: &[u8]) -> Value {
        let mut child = self.command("invoke").spawn().unwrap();
        child.stdin.take().unwrap().write_all(bytes).unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        // Nothing of the host is told.
        let root = self.0.file_name().unwrap().to_str().unwrap();
        assert!(!text.contains(root), "{text}");
        let left = fs::read_dir(self.0.join("work")).unwrap().count();
        assert_eq!(left, 0, "the work folder is empty again");
        serde_json::from_str(&text).unwrap()
    }

    fn ask(&self, change: Value) -> Value {
        self.send(self.request(change).to_string().as_bytes())
    }

    fn request(&self, change: Value) -> Value {
        let mut request = json!({
            "schema_version": 1,
            "request_id": "probe-1",
            "application": "tool",
            "mode": "app-only",
            "profile": "xvi-human302",
            "time_policy": "deterministic-test",
        });
        for (key, value) in change.as_object().unwrap() {
            request[key] = value.clone();
        }
        request
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn status(result: &Value) -> (&str, &str) {
    let code = result["diagnostics"][0]["code"].as_str();
    (result["status"].as_str().unwrap(), code.unwrap_or(""))
}

fn out() -> Value {
    json!({"drive": "B", "ref": "out", "access": "rw"})
}

/// The bytes of a base64 field, by a decoder that is not the program's own.
fn bytes(value: &Value) -> Vec<u8> {
    let mut found = Vec::new();
    let (mut held, mut bits) = (0u32, 0);
    for byte in value.as_str().unwrap().bytes().filter(|byte| *byte != b'=') {
        let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        held = held << 6 | table.iter().position(|known| *known == byte).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            found.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    found
}

#[test]
fn a_program_gets_what_it_is_given_and_gives_what_it_made() {
    let host = Host::new("run");
    let seen = host.ask(json!({"args": ["e", "\"a  b\"", "漢字"], "env": {"V": "ア"}}));
    assert_eq!(status(&seen), ("exited", ""));
    assert_eq!(seen["guest_exit_code"], 300);
    let line = b"e \"a  b\" \x8a\xbf\x8e\x9a|\x83\x41!";
    assert_eq!(bytes(&seen["stdout_base64"]), line);
    assert_eq!(seen["stderr_base64"], "");

    // Every byte passes, and an empty input is an end, not a keyboard.
    let all = "AAECAwQFBgcICQoLDA0ODxAaG////v0=";
    let seen = host.ask(json!({"args": ["i"], "stdin_base64": all}));
    assert_eq!(
        (status(&seen), &seen["stdout_base64"]),
        (("exited", ""), &json!(all))
    );
    let seen = host.ask(json!({"args": ["i"], "stdin_base64": ""}));
    assert_eq!(
        (status(&seen), &seen["stdout_base64"]),
        (("exited", ""), &json!(""))
    );

    let mounts = json!([{"drive": "A", "ref": "input", "access": "ro"}, out()]);
    let seen = host.ask(json!({"args": ["w"], "mounts": mounts}));
    // Made, refused as read-only three times, no such drive, and on A.
    assert_eq!(bytes(&seen["stdout_base64"]), b"0 -19 -19 -15 -19 0 ");
    let files: Vec<(&str, Vec<u8>)> = seen["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| (file["name"].as_str().unwrap(), bytes(&file["body_base64"])))
        .collect();
    assert_eq!(
        files,
        [
            ("B:\\EMPTY", vec![]),
            ("B:\\OUT\\表.TXT", b"made\r\n".to_vec())
        ]
    );
    assert_eq!(seen["usage"]["written_bytes"], 6);
    assert_eq!(fs::read(host.0.join("input/IN.TXT")).unwrap(), b"in");
    assert_eq!(fs::read_dir(host.0.join("input")).unwrap().count(), 1);
    assert_eq!(fs::read_dir(host.0.join("tools")).unwrap().count(), 2);

    // A folder that is allowed to stay, stays, and is no artifact.
    let mount = json!([{"drive": "B", "ref": "shared", "access": "rw"}]);
    let seen = host.ask(json!({"args": ["w"], "mounts": mount}));
    assert_eq!(seen["artifacts"], json!([]));
    assert!(host.0.join("shared/OUT/表.TXT").is_file());
    let mount = json!([{"drive": "B", "ref": "shared", "access": "ro"}]);
    let seen = host.ask(json!({"args": ["w"], "mounts": mount}));
    assert!(bytes(&seen["stdout_base64"]).starts_with(b"-"));
    // So that the host can remove it.
    let mut permissions = fs::metadata(host.0.join("shared/OUT/表.TXT"))
        .unwrap()
        .permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(host.0.join("shared/OUT/表.TXT"), permissions).unwrap();
}

/// A disk image is a drive as a folder is, by the access of its mount, and a
/// kind of mount is only what it says.
#[test]
fn a_disk_image_is_a_drive() {
    let host = Host::new("image");
    let mut disk = vec![0; 1_261_568];
    disk[1024..1027].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
    fs::write(host.0.join("DISK.XDF"), &disk).unwrap();
    let config = fs::read_to_string(host.0.join("config.json")).unwrap();
    let mount = |kind: &str, path: &str, access: &str| {
        let shared = json!({"kind": kind, "path": path, "access": access});
        let mut config: Value = serde_json::from_str(&config).unwrap();
        config["mounts"]["shared"] = shared;
        fs::write(host.0.join("config.json"), config.to_string()).unwrap();
    };
    let ask = |access: &str| {
        let mounts = json!([{"drive": "B", "ref": "shared", "access": access}]);
        host.ask(json!({"args": ["w"], "mounts": mounts}))
    };
    for (kind, path) in [
        ("folder", "DISK.XDF"),
        ("image", "shared"),
        ("image", "tools/BAD.X"),
        ("image", "NONE.XDF"),
    ] {
        mount(kind, path, "rw");
        let out = host.command("describe").output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{kind} {path}");
        assert!(out.stdout.is_empty());
    }
    // Of the right size, but with nothing on it: only a run looks inside.
    fs::write(host.0.join("RAW.XDF"), vec![0; disk.len()]).unwrap();
    mount("image", "RAW.XDF", "rw");
    assert_eq!(status(&ask("rw")).0, "host_error");
    mount("image", "DISK.XDF", "ro");
    assert_eq!(status(&ask("rw")).1, "not_permitted");
    let seen = ask("ro");
    assert!(bytes(&seen["stdout_base64"]).starts_with(b"-19"));
    mount("image", "DISK.XDF", "rw");
    assert!(bytes(&ask("ro")["stdout_base64"]).starts_with(b"-19"));
    assert_eq!(fs::read(host.0.join("DISK.XDF")).unwrap(), disk);
    let seen = ask("rw");
    assert_eq!(status(&seen), ("exited", ""));
    let said = String::from_utf8(bytes(&seen["stdout_base64"])).unwrap();
    assert!(said.starts_with("0 -15"), "{said}");
    assert_eq!(seen["artifacts"], json!([]));
    let after = fs::read(host.0.join("DISK.XDF")).unwrap();
    assert_eq!(&after[5 * 1024..5 * 1024 + 11], b"OUT        ");
    assert_eq!(after.len(), disk.len());
}

/// The memory of each guest is what the configuration says, and `describe` too.
#[test]
fn the_configuration_has_the_size_of_memory() {
    let host = Host::new("megabytes");
    let program = guest::size_of_memory(&[]).file();
    fs::write(host.0.join("tools/TOOL.X"), program).unwrap();
    let config = fs::read_to_string(host.0.join("config.json")).unwrap();
    let with = |size: Value| {
        let mut config: Value = serde_json::from_str(&config).unwrap();
        if !size.is_null() {
            config["memory_megabytes"] = size;
        }
        fs::write(host.0.join("config.json"), config.to_string()).unwrap();
        host.command("describe").output().unwrap()
    };
    for (size, megabytes) in [(json!(null), 2), (json!(1), 1), (json!(12), 12)] {
        let out = with(size);
        let said = String::from_utf8(out.stdout).unwrap();
        assert!(said.contains(&(megabytes << 20).to_string()), "{said}");
        assert_eq!(host.ask(json!({}))["guest_exit_code"], json!(megabytes));
    }
    for size in [json!(0), json!(13), json!("2"), json!(2.5)] {
        assert_eq!(with(size).status.code(), Some(2));
    }
}

/// A hard disk with a table of parts of 100 sectors, whose FAT has 12 bits.
fn hard_disk(scsi: bool, parts: usize) -> Vec<u8> {
    let (table, first, unit) = if scsi {
        (0x800, 0x8000, 1024)
    } else {
        (0x400, 0x2100, 256)
    };
    let mut disk = vec![0; first];
    if scsi {
        disk[..8].copy_from_slice(b"X68SCSI1");
    }
    disk[table..table + 4].copy_from_slice(b"X68K");
    for number in 0..parts {
        let entry = table + 16 + number * 16;
        disk[entry..entry + 8].copy_from_slice(b"Human68k");
        let start = (disk.len() / unit) as u32;
        disk[entry + 8..entry + 12].copy_from_slice(&start.to_be_bytes());
        let size = (100 * 1024 / unit) as u32;
        disk[entry + 12..entry + 16].copy_from_slice(&size.to_be_bytes());
        let mut part = vec![0; 100 * 1024];
        part[0x12..0x1E].copy_from_slice(&[4, 0, 1, 2, 0, 1, 2, 0, 0, 100, 0xF8, 1]);
        for at in [1024, 2048] {
            part[at..at + 3].copy_from_slice(&[0xF8, 0xFF, 0xFF]);
        }
        disk.extend(part);
    }
    disk
}

/// The parts of a hard disk have drives one after the other. The tool makes NEW
/// on drive A, and OUT on B, which is the second part of the same disk.
#[test]
fn a_hard_disk_image_has_a_drive_for_each_part() {
    let host = Host::new("hard");
    let config = fs::read_to_string(host.0.join("config.json")).unwrap();
    for scsi in [false, true] {
        let ask = |parts: usize, access: &str| {
            let path = host.0.join("DISK.HDS");
            fs::write(&path, hard_disk(scsi, parts)).unwrap();
            let mut config: Value = serde_json::from_str(&config).unwrap();
            config["mounts"]["shared"] =
                json!({"kind": "image", "path": "DISK.HDS", "access": "rw"});
            fs::write(host.0.join("config.json"), config.to_string()).unwrap();
            let mounts = json!([{"drive": "A", "ref": "shared", "access": access}]);
            let seen = host.ask(json!({"args": ["w"], "mounts": mounts}));
            (seen, fs::read(&path).unwrap())
        };
        let (seen, after) = ask(2, "rw");
        assert_eq!(status(&seen), ("exited", ""));
        let before = hard_disk(scsi, 2);
        let second = before.len() - 100 * 1024;
        let first = second - 100 * 1024;
        assert!(after[..first] == before[..first]);
        for (part, name) in [(first, b"NEW        "), (second, b"OUT        ")] {
            assert!(after[part..part + 1024] == before[part..part + 1024]);
            assert_eq!(&after[part + 3 * 1024..part + 3 * 1024 + 11], name);
        }
        assert_eq!(after.len(), before.len());
        let (seen, after) = ask(2, "ro");
        assert!(bytes(&seen["stdout_base64"]).starts_with(b"-19"));
        assert!(after == before);
        // The fourth part would be drive D, where the tool is.
        let (seen, after) = ask(4, "rw");
        assert_eq!(status(&seen).0, "host_error");
        assert!(after == hard_disk(scsi, 4));
    }
}

/// T-SVC-002: what a request may not have, it does not get, and nothing runs.
#[test]
fn a_request_cannot_ask_for_more() {
    let host = Host::new("refuse");
    let mount = |drive: &str, id: &str, access: &str| json!({"mounts": [{"drive": drive, "ref": id, "access": access}]});
    let refused = [
        (json!({"application": "nothing"}), "unknown_reference"),
        (
            json!({"application": "../tools/TOOL.X"}),
            "unknown_reference",
        ),
        (mount("B", "secret", "ro"), "unknown_reference"),
        (mount("B", "tools", "ro"), "unknown_reference"),
        (mount("B", "C:\\Windows", "ro"), "unknown_reference"),
        (mount("B", "input", "rw"), "not_permitted"),
        (mount("B", "input", "RO"), "malformed"),
        (mount("D", "input", "ro"), "malformed"),
        (mount("E", "input", "ro"), "malformed"),
        (mount("b", "input", "ro"), "malformed"),
        (json!({"mounts": [out(), out()]}), "malformed"),
        (
            json!({"mounts": [{"drive": "B", "ref": "out", "access": "rw", "path": "C:\\"}]}),
            "unknown_field",
        ),
        (
            json!({"limits": {"wall_ms": 20_001 * slowness()}}),
            "not_permitted",
        ),
        (
            json!({"limits": {"written_bytes": 50_001}}),
            "not_permitted",
        ),
        (json!({"limits": {"wall_ms": 0}}), "malformed"),
        (json!({"limits": {"wall_ms": -1}}), "malformed"),
        (json!({"limits": {"wall_ms": 1.5}}), "malformed"),
        (json!({"limits": {"request_bytes": 5}}), "unknown_field"),
        (json!({"env": {"path": "A:\\"}}), "not_permitted"),
        (json!({"env": {"A=B": "x"}}), "unrepresentable"),
        (json!({"env": {"A": "\u{0}"}}), "unrepresentable"),
        (json!({"env": {"A": "x".repeat(5000)}}), "unrepresentable"),
        (json!({"env": {"A": 5}}), "malformed"),
        (json!({"args": ["a b"]}), "unrepresentable"),
        (json!({"args": [""]}), "unrepresentable"),
        (json!({"args": ["\u{1F600}"]}), "unrepresentable"),
        (json!({"args": ["a\r\nb"]}), "unrepresentable"),
        (json!({"args": ["x".repeat(300)]}), "unrepresentable"),
        (json!({"args": "e"}), "malformed"),
        (json!({"stdin_base64": "?"}), "malformed"),
        (json!({"program": "C:\\X.X"}), "unknown_field"),
        (json!({"schema_version": 2}), "malformed"),
        (json!({"request_id": "a/b"}), "malformed"),
        (json!({"request_id": ""}), "malformed"),
    ];
    for (change, code) in refused {
        let seen = host.ask(change.clone());
        assert_eq!(status(&seen), ("invalid_request", code), "{change}");
        assert!(seen["guest_exit_code"].is_null());
        assert_eq!(seen["usage"]["guest_steps"], 0);
    }
    // What there is no way to do is not done in another.
    for change in [
        json!({"mode": "m0"}),
        json!({"profile": "x68030"}),
        json!({"time_policy": "realtime"}),
    ] {
        assert_eq!(status(&host.ask(change)), ("unsupported", "unsupported"));
    }
    for bytes in [
        &b""[..],
        b"{",
        b"[]",
        b"\xff\xfe",
        &[b'['; 5000],
        &[b' '; 100_001],
    ] {
        assert_eq!(host.send(bytes)["status"], "invalid_request");
    }
    for id in ["bad", "gone"] {
        assert_eq!(
            status(&host.ask(json!({"application": id}))),
            ("host_error", "host_error")
        );
    }
}

/// T-SVC-002: each limit ends the run, and the result says which.
#[test]
fn every_limit_ends_a_run() {
    let host = Host::new("limits");
    let run = |what: &str, limits: Value| {
        host.ask(json!({"args": [what], "mounts": [out()], "limits": limits}))
    };
    let seen = run("l", json!({"guest_cycles": 5_000_000}));
    assert_eq!(status(&seen), ("resource_limit", "resource_limit"));
    let cycles = seen["usage"]["guest_cycles"].as_u64().unwrap();
    assert!((5_000_000..5_010_000).contains(&cycles), "{cycles}");
    // What there was is there, and is called partial.
    assert_eq!(bytes(&seen["stdout_base64"]), b"on");
    assert_eq!(seen["artifacts"][0]["name"], "B:\\PART");
    assert_eq!(seen["diagnostics"][1]["code"], "partial_artifacts");

    let start = Instant::now();
    let seen = run("l", json!({"wall_ms": 300 * slowness()}));
    assert_eq!(status(&seen), ("timeout", "timeout"));
    assert!(start.elapsed() < millis(5_000));

    let seen = run("o", json!({"output_bytes": 5_000}));
    assert_eq!(status(&seen).0, "resource_limit");
    assert_eq!(bytes(&seen["stdout_base64"]).len(), 5_000);
    for what in ["f", "r"] {
        let seen = run(what, json!({"written_bytes": 10_000}));
        assert_eq!(status(&seen).0, "resource_limit", "{what}");
        assert!(bytes(&seen["artifacts"][0]["body_base64"]).len() <= 10_000);
    }
    let seen = run("f", json!({"artifact_bytes": 10_000}));
    assert_eq!(
        (seen["status"].as_str(), &seen["artifacts"]),
        (Some("resource_limit"), &json!([]))
    );
    assert_eq!(seen["diagnostics"][1]["code"], "artifact_limit");
    for what in ["n", "m"] {
        let seen = run(what, json!({"created_files": 7}));
        assert_eq!(status(&seen).0, "resource_limit", "{what}");
        assert_eq!(seen["usage"]["created_files"], 7);
    }
    assert_eq!(status(&run("k", json!({}))).0, "resource_limit");
    assert_eq!(status(&run("x", json!({}))), ("guest_fault", "guest_fault"));
    assert_eq!(status(&run("u", json!({}))), ("unsupported", "unsupported"));
}

/// The clock and a cancel are looked at inside a call too: each byte of this
/// one moves or clears the whole screen.
#[test]
fn a_long_call_ends_in_time() {
    let host = Host::new("call");
    for what in ["s", "S", "g"] {
        let start = Instant::now();
        let seen = host.ask(json!({"args": [what], "limits": {"wall_ms": 2_000 * slowness()}}));
        assert_eq!(status(&seen), ("timeout", "timeout"), "{what}");
        assert!(start.elapsed() < millis(5_000), "{what}");
        // It was inside the call, what was shown is there, and no more.
        let shown = bytes(&seen["stdout_base64"]);
        let fits = shown.starts_with(b"on") && shown.len() < 300_000;
        assert!(fits, "{what}: {} bytes shown", shown.len());
        assert_eq!(shown.len() == 2, what == "g", "{what}");
        assert_eq!(seen["usage"]["output_bytes"], shown.len());
    }
    let seen = host.ask(json!({"args": ["S"], "limits": {"output_bytes": 100}}));
    assert_eq!(status(&seen).0, "resource_limit");
    assert_eq!(bytes(&seen["stdout_base64"]).len(), 100);

    let mut child = host.command("invoke").spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let request = host.request(json!({"args": ["s"]})).to_string();
    input.write_all(request.as_bytes()).unwrap();
    std::thread::sleep(millis(1_500));
    let start = Instant::now();
    input.write_all(b"{\"cancel\": \"probe-1\"}").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(start.elapsed() < millis(2_000));
    let seen: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(status(&seen).0, "cancelled");
}

/// A call that reads the input ends in time as well: bytes of 0 are passed
/// over, however many, and a line may have no end. At the end of the input a
/// line ends too.
#[test]
fn a_long_input_ends_in_time() {
    let host = Host::new("input");
    let seen = host.ask(json!({"args": ["G"], "stdin_base64": "YWINCgBjZA=="}));
    assert_eq!(status(&seen), ("exited", ""));
    // Each line is shown as it is read; LF is passed over.
    let shown = bytes(&seen["stdout_base64"]);
    assert_eq!(shown, b"ab\r[ab]cd\r[cd]\r[]");

    let shared = json!([{"drive": "C", "ref": "shared", "access": "ro"}]);
    for (what, byte) in [("0", 0u8), ("L", b'a')] {
        fs::write(host.0.join("shared/BIG"), vec![byte; 64 << 20]).unwrap();
        let start = Instant::now();
        let limits = json!({"wall_ms": 1_000 * slowness()});
        let seen = host.ask(json!({"args": [what], "mounts": shared, "limits": limits}));
        assert_eq!(status(&seen), ("timeout", "timeout"), "{what}");
        assert!(start.elapsed() < millis(4_000), "{what}");
    }
}

/// `_EXEC` looks for a program in the folders of `path`. There can be some
/// 16,000 of them, each with any number of files.
#[test]
fn a_long_search_ends_in_time() {
    let host = Host::new("search");
    for number in 0..500 {
        fs::write(host.0.join(format!("shared/F{number}")), b"").unwrap();
    }
    let shared = json!([{"drive": "C", "ref": "shared", "access": "ro"}]);
    let start = Instant::now();
    let limits = json!({"wall_ms": 1_000 * slowness()});
    let seen = host.ask(json!({"args": ["p"], "mounts": shared, "limits": limits}));
    assert_eq!(status(&seen), ("timeout", "timeout"));
    assert!(start.elapsed() < millis(3_000));
    // The call was reached, and the program did not go on after it.
    assert_eq!(bytes(&seen["stdout_base64"]), b"on");
}

/// The files of a stopped run come soon after its end, however many.
#[test]
fn many_files_come_soon() {
    let host = Host::new("many");
    let config = fs::read_to_string(host.0.join("config.json")).unwrap();
    let more = config.replace("\"created_files\":20", "\"created_files\":1000");
    fs::write(host.0.join("config.json"), more).unwrap();
    let limits = json!({"wall_ms": 5_000 * slowness()});
    let seen = host.ask(json!({"args": ["z"], "mounts": [out()], "limits": limits}));
    assert_eq!(status(&seen).0, "timeout");
    // How many it could make in the time is up to the disk.
    let made = seen["artifacts"].as_array().unwrap().len();
    let asked = seen["usage"]["created_files"].as_u64().unwrap() as usize;
    assert!(
        made > 20 && (made..=made + 1).contains(&asked),
        "{made} {asked}"
    );
    let wall = seen["usage"]["wall_ns"].as_u64().unwrap();
    assert!(Duration::from_nanos(wall) < millis(7_500), "{wall}");
}

/// Many small parts take far more memory than their text. Strings do not, and
/// what is in them is not counted.
#[test]
fn a_request_has_only_so_many_parts() {
    let host = Host::new("parts");
    let mut request = host.request(json!({"args": ["i"]}));
    // The text of a string, whatever is in it.
    request["env"] = json!({"V": ",[{:\\\"".repeat(400)});
    request["stdin_base64"] = json!("AAAA".repeat(15_000));
    let seen = host.send(request.to_string().as_bytes());
    assert_eq!(status(&seen), ("exited", ""));
    request["args"] = json!(vec![0; 10_001]);
    let text = request.to_string();
    assert_eq!(
        status(&host.send(text.as_bytes())),
        ("invalid_request", "malformed")
    );
    // By a file too.
    fs::write(host.0.join("request.json"), text).unwrap();
    let mut command = host.command("invoke");
    let out = command.arg("--request").arg(host.0.join("request.json"));
    let seen: Value = serde_json::from_slice(&out.output().unwrap().stdout).unwrap();
    assert_eq!(status(&seen), ("invalid_request", "malformed"));
}

/// Nobody reads the result. That is no crash, and the files still go.
#[test]
fn a_reader_may_leave() {
    let host = Host::new("reader");
    let mut child = host.command("invoke").spawn().unwrap();
    drop(child.stdout.take());
    let request = host.request(json!({"args": ["w"], "mounts": [out()]}));
    let mut input = child.stdin.take().unwrap();
    input.write_all(request.to_string().as_bytes()).unwrap();
    drop(input);
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
    assert_eq!(fs::read_dir(host.0.join("work")).unwrap().count(), 0);
}

/// The commands for people do not crash either.
#[test]
fn a_reader_of_the_shell_may_leave() {
    let host = Host::new("shell");
    let mut child = Command::new(xnr())
        .args(["shell", "--drive"])
        .arg(host.0.join("tools"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let mut input = child.stdin.take().unwrap();
    let _ = input.write_all(b"dir\r\ndir\r\n");
    drop(input);
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
}

/// What `xnr shell` writes for this standard input, which comes in parts with
/// a pause before each but the first.
fn typed_at_the_shell(name: &str, parts: &[&[u8]]) -> (Option<i32>, String, String) {
    let host = Host::new(name);
    let drive = host.0.join("typed");
    fs::create_dir(&drive).unwrap();
    let guest = include_bytes!("../../../tests/guest/shell/typed.x");
    fs::write(drive.join("TYPED.X"), guest).unwrap();
    let mut child = Command::new(xnr())
        .args(["shell", "--drive"])
        .arg(&drive)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for (at, part) in parts.iter().enumerate() {
        if at != 0 {
            std::thread::sleep(millis(400));
        }
        input.write_all(part).unwrap();
    }
    drop(input);
    let out = child.wait_with_output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace('\r', "");
    (out.status.code(), text(&out.stdout), text(&out.stderr))
}

/// A program takes lines and keys of the shell's input, and what it leaves is
/// the shell's.
#[test]
fn programs_take_the_input_of_the_shell() {
    let script =
        "typed l\none\n日本\n\ncd\ntyped k\nqcd\ntyped p\nzcd\ntyped i\nxcd\ntyped n\ncd\n";
    let (code, out, _) = typed_at_the_shell("typed", &[script.as_bytes()]);
    assert_eq!(code, Some(0));
    assert_eq!(
        out,
        "one\n[one]\n日本\n[日本]\nA:\\\n<71>\nA:\\\n<7a>\nA:\\\n<78>\nA:\\\n<00>\nA:\\\n"
    );
}

/// A key that a program saw and did not take is the shell's too.
#[test]
fn a_key_that_is_only_seen_is_left_for_the_shell() {
    let script = "typed s\ncd\ntyped s\n\ncd\n";
    let (code, out, _) = typed_at_the_shell("typed-seen", &[script.as_bytes()]);
    assert_eq!((code, &out[..]), (Some(0), "<00>\nA:\\\n<00>\nA:\\\n"));
}

/// What comes late is waited for, by a program that waits and by one that
/// looks. The first byte of a character of two is taken with its second.
#[test]
fn programs_wait_for_late_input_of_the_shell() {
    let parts: [&[u8]; 5] = [b"typed k\n", b"a", b"\ntyped p\n", "本cd".as_bytes(), b"\n"];
    let (code, out, _) = typed_at_the_shell("typed-late", &parts);
    assert_eq!(code, Some(0));
    assert_eq!(out, "<61>\n<96>\nA:\\\n");
}

/// The end of the input ends a program that waits for more.
#[test]
fn the_end_of_the_input_stops_a_program_of_the_shell() {
    let (code, out, err) = typed_at_the_shell("typed-end", &[b"typed l\nlast"]);
    assert_eq!((code, &out[..]), (Some(0), "last"));
    assert!(err.contains("resource_limit"), "{err}");
}

/// Someone on the host puts a junction into the folder of a run. Neither the
/// files behind it nor their removal are part of the run.
#[cfg(windows)]
#[test]
fn a_junction_in_the_work_folder_is_not_followed() {
    let host = Host::new("junction");
    let secret = host.0.join("secret");
    fs::write(secret.join("S.TXT"), b"secret").unwrap();
    let mut child = host.command("invoke").spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let request = host.request(json!({"args": ["l"], "mounts": [out()]}));
    input.write_all(request.to_string().as_bytes()).unwrap();
    std::thread::sleep(millis(700));
    let run = fs::read_dir(host.0.join("work"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let link = run.path().join("B").join("LINK");
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(&secret)
        .output()
        .unwrap();
    assert!(made.status.success(), "the junction could not be made");
    assert!(link.join("S.TXT").is_file());
    input.write_all(b"{\"cancel\": \"probe-1\"}").unwrap();
    let out = child.wait_with_output().unwrap();
    let seen: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(status(&seen).0, "cancelled");
    let names: Vec<&Value> = seen["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| &file["name"])
        .collect();
    assert_eq!(names, ["B:\\PART"]);
    assert_eq!(fs::read(secret.join("S.TXT")).unwrap(), b"secret");
    assert_eq!(fs::read_dir(host.0.join("work")).unwrap().count(), 0);
}

/// The input stays open, and a cancel comes while the program runs.
#[test]
fn a_run_can_be_cancelled() {
    let host = Host::new("cancel");
    let mut child = host.command("invoke").spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let request = host.request(json!({"args": ["l"], "mounts": [out()]}));
    input.write_all(request.to_string().as_bytes()).unwrap();
    input.flush().unwrap();
    std::thread::sleep(millis(700));
    assert!(child.try_wait().unwrap().is_none(), "it still runs");
    input.write_all(b"\n{\"cancel\": \"another\"}\n").unwrap();
    input.flush().unwrap();
    std::thread::sleep(millis(300));
    assert!(
        child.try_wait().unwrap().is_none(),
        "another's cancel does nothing"
    );
    let start = Instant::now();
    input.write_all(b"{\"cancel\": \"probe-1\"}\n").unwrap();
    input.flush().unwrap();
    let mut text = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
    assert!(start.elapsed() < millis(3_000));
    let seen: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(status(&seen), ("cancelled", "cancelled"));
    assert_eq!(seen["artifacts"][0]["name"], "B:\\PART");
    assert_eq!(fs::read_dir(host.0.join("work")).unwrap().count(), 0);
}

/// The configuration names device drivers, and a request cannot. A driver that
/// is refused ends the run, with nothing of the host in the words.
#[test]
fn an_application_can_have_device_drivers() {
    let host = Host::new("devices");
    let path = host.0.join("config.json");
    let config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (name, bytes) in [
        (
            "BLK.SYS",
            &include_bytes!("../../../tests/guest/driver/blk.sys")[..],
        ),
        (
            "BAD.SYS",
            &include_bytes!("../../../tests/guest/driver/bad.sys")[..],
        ),
        (
            "SLOW.SYS",
            &include_bytes!("../../../tests/guest/driver/slow.sys")[..],
        ),
    ] {
        fs::write(host.0.join("tools").join(name), bytes).unwrap();
    }
    let with = |devices: Value| {
        let mut config = config.clone();
        config["applications"]["tool"]["devices"] = devices;
        config["applications"]["tool"]["drive"] = json!("A");
        config["applications"]["tool"]["env"] = json!({"path": "A:\\"});
        fs::write(&path, config.to_string()).unwrap();
    };
    with(json!(["\\BLK.SYS /x"]));
    // The tool writes to B, which is the disk of the driver.
    let seen = host.ask(json!({"args": ["w"]}));
    assert_eq!(status(&seen), ("exited", ""));
    // Made on B, and refused on A, or not there.
    assert_eq!(bytes(&seen["stdout_base64"]), b"0 -19 -2 -15 -15 0 ");
    assert_eq!(seen["artifacts"], json!([]));
    for (devices, code) in [
        (json!(["\\BAD.SYS"]), "host_error"),
        (json!(["\\NONE.SYS"]), "host_error"),
        (json!(["\\TOOL.X"]), "host_error"),
    ] {
        with(devices);
        let seen = host.ask(json!({"args": ["e"]}));
        assert_eq!(status(&seen), ("host_error", code));
        assert!(!seen.to_string().contains(".SYS"), "{seen}");
    }
    // Minutes for its disk: the limits are those of the request.
    with(json!(["\\SLOW.SYS"]));
    let start = Instant::now();
    let seen = host.ask(json!({"args": ["e"], "limits": {"wall_ms": 300 * slowness()}}));
    assert_eq!(status(&seen), ("timeout", "timeout"));
    let seen = host.ask(json!({"args": ["e"], "limits": {"guest_cycles": 3_000_000}}));
    assert_eq!(status(&seen), ("resource_limit", "resource_limit"));
    assert!(seen["usage"]["guest_cycles"].as_u64() >= Some(3_000_000));
    assert!(start.elapsed().as_secs() < 10);
    with(json!([]));
    let seen = host.ask(json!({"args": ["e"], "devices": ["\\BLK.SYS"]}));
    assert_eq!(seen["status"], "invalid_request");
    for devices in [
        json!("\\BLK.SYS"),
        json!([1]),
        json!([" "]),
        json!(vec!["x"; 17]),
    ] {
        with(devices);
        let out = host.command("describe").output().unwrap();
        assert_eq!(out.status.code(), Some(2));
    }
}

/// The answer has the parts that its schema names, and no others.
#[test]
fn describe_has_the_parts_of_its_schema() {
    fn compare(answer: &Value, schema: &Value, at: &str) {
        let Some(known) = schema["properties"].as_object() else {
            return;
        };
        for (key, value) in answer.as_object().unwrap() {
            assert!(known.contains_key(key), "{at}.{key} is not in the schema");
            compare(value, &known[key], &format!("{at}.{key}"));
        }
        for key in schema["required"].as_array().into_iter().flatten() {
            assert!(
                !answer[key.as_str().unwrap()].is_null(),
                "{at} has no {key}"
            );
        }
    }
    let host = Host::new("schema");
    let out = host.command("describe").output().unwrap();
    let schema = include_str!("../../../spec/service/describe.schema.json");
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    compare(&answer, &serde_json::from_str(schema).unwrap(), "$");
}

#[test]
fn describe_names_no_host_path() {
    let host = Host::new("describe");
    let out = host.command("describe").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    for hidden in [
        "TOOL.X",
        "config",
        host.0.file_name().unwrap().to_str().unwrap(),
    ] {
        assert!(!text.contains(hidden), "{text}");
    }
    let seen: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(seen["modes"], json!(["app-only"]));
    assert_eq!(seen["limits"]["wall_ms"], 20_000 * slowness());
    assert_eq!(seen["mounts"].as_array().unwrap().len(), 5);
    let bad = |text: &str| {
        fs::write(host.0.join("config.json"), text).unwrap();
        let out = host.command("describe").output().unwrap();
        (out.status.code(), out.stdout.is_empty())
    };
    // A folder for the files of a run that is not there.
    for text in [
        "{\"schema_version\":1,\"work_root\":\"nowhere\",\"applications\":{},\"mounts\":{}}",
        "",
        "{}",
        "{\"schema_version\":1,\"applications\":{},\"mounts\":{}}",
        "{\"schema_version\":1,\"work_root\":\"work\",\"applications\":{},\"mounts\":{},\"more\":1}",
    ] {
        assert_eq!(bad(text), (Some(2), true));
    }
}
