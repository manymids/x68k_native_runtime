//! `xnr mcp` from outside, as a client sees it.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

mod guest;
use guest::{exit, Code, PEA};

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("xnr-mcp-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("a")).unwrap();
        fs::create_dir_all(folder.join("out")).unwrap();
        fs::write(folder.join("a/KEYS.X"), keys().file()).unwrap();
        fs::write(folder.join("a/DEVICES.X"), devices().file()).unwrap();
        Self(folder)
    }

    fn command(&self, options: &[&str], program: &str) -> Command {
        let xnr = std::env::var_os("XNR_EXE").unwrap_or_else(|| env!("CARGO_BIN_EXE_xnr").into());
        let mut command = Command::new(xnr);
        command
            .arg("mcp")
            .args(options)
            .args(["--drive", "a", program])
            .current_dir(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn client(&self, options: &[&str], program: &str) -> Client {
        let mut child = self.command(options, program).spawn().unwrap();
        Client {
            to: child.stdin.take(),
            from: BufReader::new(child.stdout.take().unwrap()),
            child,
            last: 0,
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Client {
    child: Child,
    to: Option<ChildStdin>,
    from: BufReader<ChildStdout>,
    last: u64,
}

impl Client {
    fn say(&mut self, line: impl AsRef<[u8]>) {
        let to = self.to.as_mut().unwrap();
        to.write_all(&[line.as_ref(), b"\n"].concat()).unwrap();
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        line
    }

    fn hear(&mut self) -> Value {
        serde_json::from_str(&self.line()).unwrap()
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.last += 1;
        let id = self.last;
        let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.say(request.to_string());
        let answer = self.hear();
        assert_eq!(
            (&answer["id"], &answer["jsonrpc"]),
            (&json!(id), &json!("2.0"))
        );
        answer
    }

    fn whole(&mut self, name: &str, arguments: Value) -> Value {
        let mut answer = self.ask("tools/call", json!({"name": name, "arguments": arguments}));
        assert!(answer["error"].is_null(), "{answer}");
        answer["result"].take()
    }

    /// What the tool says when it did what it was asked.
    fn tool(&mut self, name: &str, arguments: Value) -> Value {
        let mut result = self.whole(name, arguments);
        assert!(result["isError"].is_null(), "{name}: {result}");
        let said = result["structuredContent"].take();
        assert_eq!(result["content"][0]["text"], said.to_string());
        assert_eq!(said["machine"], "x68k");
        assert!(said["frame"].is_u64() && said["state"].is_string());
        assert_eq!(said["running"], said["state"] == "running");
        said
    }

    /// Why it did not: the message of its error, which has the fields of
    /// every answer too.
    fn refused(&mut self, name: &str, arguments: Value) -> String {
        self.failure(name, arguments)["message"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// The error of a tool that did not do what it was asked (ARCL v0.6 12.1).
    fn failure(&mut self, name: &str, arguments: Value) -> Value {
        let mut result = self.whole(name, arguments);
        assert_eq!(result["isError"], true, "{name}: {result}");
        let said = result["structuredContent"].take();
        assert_eq!(result["content"][0]["text"], said.to_string());
        assert_eq!(said["machine"], "x68k");
        assert!(said["frame"].is_u64() && said["running"].is_boolean());
        assert!(said["error"]["code"].is_string(), "{said}");
        said["error"].clone()
    }

    fn run(&mut self, frames: u64) {
        let said = self.tool("arcl_run", json!({"frames": frames}));
        assert_eq!(said["frames_used"], frames);
        assert_eq!(said["stop_reason"], "frames");
    }

    fn memory(&mut self, place: &str, length: u64) -> String {
        let address = format!("0x{place}");
        let said = self.tool(
            "arcl_read_mem",
            json!({"address": address, "length": length}),
        );
        said["data"].as_str().unwrap().to_string()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Shows a line, and then keeps each key in memory, until a `q` ends it.
fn keys() -> Code {
    let code = Code::default()
        .to(PEA, "text")
        .put(&[0xFF09, 0x588F]) // _PRINT
        .at("loop")
        .put(&[0xFF08]) // _GETC
        .to(0x41FA, "key")
        .at("keeps")
        .put(&[0x2080, 0x0C00, 0x0071]) // MOVE.L D0,(A0) and CMPI.B #'q',D0
        .to(0x6600, "loop");
    exit(code, 7)
        .at("key")
        .put(&[0, 0])
        .at("text")
        // "ready" in ASCII and two kanji, a narrow kana.
        .text(b"ready \x8A\xBF\x8E\x9A \xB1\r\n")
}

/// Keeps the joysticks, the buttons and the way of the mouse in memory.
fn devices() -> Code {
    Code::default()
        .put(&[0x7070, 0x4E4F]) // _MS_INIT
        .at("loop")
        .put(&[0x7200, 0x703B, 0x4E4F]) // _JOYGET of port 0
        .to(0x41FA, "stick")
        .put(&[0x2080])
        .put(&[0x7201, 0x703B, 0x4E4F]) // and of port 1
        .to(0x41FA, "second")
        .put(&[0x2080])
        .put(&[0x7074, 0x4E4F]) // _MS_GETDT
        .to(0x41FA, "mouse")
        .put(&[0x2080])
        .put(&[0x7075, 0x4E4F]) // _MS_CURGT
        .to(0x41FA, "cursor")
        .put(&[0x2080])
        .to(0x6000, "loop")
        .at("stick")
        .put(&[0, 0])
        .at("second")
        .put(&[0, 0])
        .at("mouse")
        .put(&[0, 0])
        .at("cursor")
        .put(&[0, 0])
}

#[test]
fn the_protocol_is_spoken() {
    let place = Place::new("protocol");
    let mut client = place.client(&[], "KEYS.X");
    for (wanted, given) in [
        ("2024-11-05", "2024-11-05"),
        ("2025-06-18", "2025-06-18"),
        ("1999-01-01", "2025-11-25"),
    ] {
        let answer = client.ask("initialize", json!({"protocolVersion": wanted}));
        assert_eq!(answer["result"]["protocolVersion"], given);
        assert_eq!(answer["result"]["serverInfo"]["name"], "xnr");
        assert!(answer["result"]["capabilities"]["tools"].is_object());
    }
    // None of these has an answer.
    client.say(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    client.say(r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"arcl_run"}}"#);
    client.say(r#"{"jsonrpc":"2.0","id":7,"result":{}}"#);
    client.say("  ");
    assert_eq!(client.ask("ping", json!({}))["result"], json!({}));
    assert_eq!(client.tool("arcl_status", json!({}))["frame"], 0);

    assert_eq!(
        client.ask("resources/list", json!({}))["error"]["code"],
        -32601
    );
    let unknown = client.ask("tools/call", json!({"name": "arcl_none"}));
    assert_eq!(unknown["error"]["code"], -32602);
    let wrong = client.ask("tools/call", json!({"name": "arcl_run", "arguments": [1]}));
    assert_eq!(wrong["error"]["code"], -32602);
    let long = vec![b' '; (1 << 20) + 5];
    let deep = vec![b'['; 100_000];
    for (line, code) in [
        (&b"{nonsense"[..], -32700),
        (b"\xFF\xFE", -32700),
        (&long, -32700),
        (&deep, -32700),
        (b"[]", -32600),
        (b"5", -32600),
        (br#"{"id":1}"#, -32600),
    ] {
        client.say(line);
        assert_eq!(client.hear()["error"]["code"], code);
    }
    // It ends when nobody has anything more to say.
    client.run(1);
    client.to = None;
    assert!(client.child.wait().unwrap().success());
}

#[test]
fn every_tool_in_the_list_is_there_and_takes_what_it_says() {
    let place = Place::new("list");
    let names = |client: &mut Client| -> Vec<String> {
        let answer = client.ask("tools/list", json!({}));
        let tools = answer["result"]["tools"].as_array().unwrap().clone();
        for tool in &tools {
            let schema = &tool["inputSchema"];
            assert!(schema["type"] == "object" && schema["additionalProperties"] == false);
            assert!(tool["description"].as_str().unwrap().len() > 40);
            for name in schema["required"].as_array().unwrap() {
                assert!(schema["properties"][name.as_str().unwrap()].is_object());
            }
        }
        let name = |tool: &Value| tool["name"].as_str().unwrap().to_string();
        tools.iter().map(name).collect()
    };
    let mut all = place.client(&["--allow-write"], "KEYS.X");
    let known = names(&mut all);
    assert_eq!(known.len(), 27);
    for name in &known {
        let error = all.failure(name, json!({"no such": 1}));
        let text = error["message"].as_str().unwrap();
        assert!(
            text.contains("is missing") || text.contains("no argument"),
            "{text}"
        );
        assert_eq!(error["code"], "bad_argument");
        // And with nothing: done, or something is missing.
        let result = all.whole(name, json!({}));
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(
            result["isError"].is_null()
                || text.contains("is missing")
                || text.contains("either")
                || text.contains("at least one"),
            "{text}"
        );
    }
    let mut plain = place.client(&[], "KEYS.X");
    let without: Vec<_> = known
        .iter()
        .filter(|name| !name.starts_with("arcl_write_"))
        .collect();
    assert_eq!(names(&mut plain).iter().collect::<Vec<_>>(), without);
    let write = json!({"name": "arcl_write_mem", "arguments": {"address": 0, "data": "00"}});
    assert_eq!(plain.ask("tools/call", write)["error"]["code"], -32602);

    let mut few = place.client(&["--layers", "l0"], "KEYS.X");
    let few_names = names(&mut few);
    assert!(few_names.contains(&"arcl_run".to_string()));
    assert!(!few_names.contains(&"arcl_registers".to_string()));
    assert!(!few_names.contains(&"arcl_console_read".to_string()));
    let text = json!({"text_match": "ready"});
    assert!(few.refused("arcl_run", text).contains("no l1"));
    assert!(few
        .refused("arcl_run", json!({"until_break": true}))
        .contains("no l2"));
    let steps = json!({"steps": [{"op": "console_read"}]});
    assert!(few
        .refused("arcl_input_macro", steps)
        .contains("does not offer"));

    // A wrong type is a mistake of the protocol (12.1).
    for (tool, arguments) in [
        ("arcl_run", json!({"frames": 1.5})),
        ("arcl_run", json!({"frames": true})),
        ("arcl_run", json!({"frames": "5"})),
        ("arcl_read_mem", json!({"address": true})),
        ("arcl_key", json!({"key": 1, "action": "tap"})),
    ] {
        let call = json!({"name": tool, "arguments": arguments});
        assert_eq!(plain.ask("tools/call", call)["error"]["code"], -32602);
    }
    for (tool, arguments, code) in [
        ("arcl_run", json!({"frames": 0}), "bad_argument"),
        ("arcl_run", json!({"frames": -1}), "bad_argument"),
        ("arcl_run", json!({"frames": 36001}), "limit_exceeded"),
        (
            "arcl_key",
            json!({"key": "nokey", "action": "press"}),
            "unknown_key",
        ),
        ("arcl_read_mem", json!({"address": "30000"}), "bad_argument"),
        ("arcl_read_mem", json!({"address": "0x"}), "bad_argument"),
        ("arcl_save_state", json!({"slot": "a"}), "path_denied"),
        (
            "arcl_save_state",
            json!({"slot": "a", "path": "b"}),
            "bad_argument",
        ),
        (
            "arcl_breakpoint",
            json!({"action": "add", "type": "read", "address": "0xffffff", "length": 2}),
            "bad_argument",
        ),
    ] {
        assert_eq!(plain.failure(tool, arguments)["code"], code);
    }
    // Hex is 0x, $ or h; the answer gives 0x.
    for address in [
        json!(0x1000),
        json!("0x1000"),
        json!("$1000"),
        json!("1000h"),
        json!("1000H"),
    ] {
        let said = plain.tool("arcl_read_mem", json!({"address": address, "length": 1}));
        assert_eq!(said["address"], "0x1000");
    }
    for (tool, arguments) in [
        ("arcl_run", json!({"frames": 0})),
        ("arcl_run", json!({"frames": 36001})),
        ("arcl_run", json!({"text_match": ""})),
        ("arcl_key", json!({"key": "a", "action": "hit"})),
        ("arcl_key", json!({"key": "nokey", "action": "press"})),
        ("arcl_type", json!({"text": "あ"})),
        ("arcl_mouse", json!({"action": "press"})),
        ("arcl_mouse", json!({"action": "move"})),
        ("arcl_read_mem", json!({"address": "0x1000000"})),
        ("arcl_read_mem", json!({"address": -1})),
        ("arcl_read_mem", json!({"address": "0x+1"})),
        (
            "arcl_read_mem",
            json!({"address": "0xffffff", "length": 65536}),
        ),
        ("x68k_layout", json!({"structure": "psp"})),
        ("x68k_layout", json!({"structure": "oswork", "address": 0})),
    ] {
        plain.refused(tool, arguments);
    }
    assert_eq!(plain.tool("arcl_status", json!({}))["frame"], 0);
}

#[test]
fn a_program_is_typed_to_read_and_started_again() {
    let place = Place::new("play");
    let mut client = place.client(&[], "KEYS.X");
    let key = keys().address("key");
    let ready = json!({"frames": 100, "text_match": "ready"});
    let said = client.tool("arcl_run", ready.clone());
    assert_eq!(said["stop_reason"], "text_match");
    assert_eq!(said["matched_line"], "ready 漢字 ｱ");
    assert!(said["frames_used"].as_u64().unwrap() < 100);
    let screen = client.tool("arcl_console_read", json!({}));
    assert!(screen["text"]
        .as_str()
        .unwrap()
        .starts_with("ready 漢字 ｱ\n"));
    assert_eq!(screen["rows"], 32);
    assert_eq!(screen["lines"][0], "ready 漢字 ｱ");
    // Only what comes after the call is matched (12.3).
    let again = client.tool("arcl_run", json!({"frames": 5, "text_match": "ready"}));
    assert_eq!(again["stop_reason"], "frames");

    let typed = client.tool("arcl_type", json!({"text": "aB"}));
    assert_eq!(
        (&typed["typed"], &typed["dropped"], &typed["frames_used"]),
        (&json!(2), &json!(0), &json!(6))
    );
    client.run(3);
    assert_eq!(client.memory(&key, 4), "00000042");
    let tapped = client.tool(
        "arcl_key",
        json!({"key": "f", "action": "tap", "frames": 4}),
    );
    assert_eq!(
        (&tapped["frames_used"], &tapped["stop_reason"]),
        (&json!(4), &json!("frames"))
    );
    client.run(3);
    assert_eq!(client.memory(&key, 4), "00000066");

    // It ends in the middle of what is typed.
    let result = client.whole("arcl_type", json!({"text": "xqyz"}));
    assert_eq!(result["isError"], true);
    let done = &result["structuredContent"];
    assert_eq!(
        (&done["state"], &done["ended"], &done["exit_code"]),
        (&json!("paused"), &json!(true), &json!(7))
    );
    assert_eq!(
        (&done["stop_reason"], &done["stop_cause"]),
        (&json!("stopped"), &json!("ended"))
    );
    assert_eq!(done["error"]["code"], "ended");
    let typed = done["typed"].as_u64().unwrap();
    assert!(typed < 4);
    assert_eq!(done["dropped"].as_u64().unwrap(), 4 - typed);
    assert!(client.refused("arcl_run", json!({})).contains("arcl_reset"));
    assert_eq!(client.failure("arcl_run", json!({}))["code"], "ended");
    assert!(client
        .refused("arcl_step", json!({}))
        .contains("arcl_reset"));
    // What it left can still be looked at.
    assert_eq!(client.memory(&key, 4), "00000071");

    let again = client.tool("arcl_reset", json!({}));
    assert_eq!(
        (&again["frame"], &again["state"]),
        (&json!(0), &json!("paused"))
    );
    assert_eq!(client.memory(&key, 4), "00000000");
    assert_eq!(client.tool("arcl_run", ready)["stop_reason"], "text_match");
    // And as the last of what is typed the end is no failure.
    let last = client.tool("arcl_type", json!({"text": "q"}));
    assert_eq!((&last["typed"], &last["ended"]), (&json!(1), &json!(true)));
}

#[test]
fn the_same_calls_have_the_same_answers_and_are_what_a_script_does() {
    let place = Place::new("same");
    let mut transcripts = Vec::new();
    for _ in 0..2 {
        let mut client = place.client(&[], "KEYS.X");
        let mut said = String::new();
        for (tool, arguments) in [
            ("arcl_run", json!({"frames": 20})),
            ("arcl_type", json!({"text": "hello"})),
            ("arcl_key", json!({"key": "z", "action": "press"})),
            ("arcl_run", json!({"frames": 60})),
            ("arcl_key", json!({"key": "z", "action": "release"})),
            ("arcl_audio_record", json!({"frames": 5})),
            ("arcl_step", json!({"count": 500})),
            ("arcl_screenshot", json!({})),
            ("arcl_read_mem", json!({"address": 0, "length": 65536})),
            ("arcl_registers", json!({})),
            ("x68k_layout", json!({"structure": "iocswork"})),
            ("x68k_calls", json!({"count": 500})),
            ("x68k_coverage", json!({})),
            ("arcl_status", json!({})),
        ] {
            said += &client.whole(tool, arguments).to_string();
        }
        transcripts.push(said);
    }
    assert!(transcripts[0] == transcripts[1]);

    let script = "run 20\npress a 1e\nrun 4\nrelease a 1e\nrun 30\nsnap end\n";
    fs::write(place.0.join("s.txt"), script).unwrap();
    let mut command = place.command(&[], "KEYS.X");
    let xnr = command.get_program().to_os_string();
    command = Command::new(xnr);
    let line = "scenario --m3 --script s.txt --out out --drive a KEYS.X";
    let out = command.args(line.split(' ')).current_dir(&place.0).output();
    assert!(out.unwrap().status.success());
    let mut client = place.client(&[], "KEYS.X");
    client.run(20);
    client.tool(
        "arcl_key",
        json!({"key": "a", "action": "tap", "frames": 4}),
    );
    client.run(30);
    for (name, at, length) in [("work", "800", 0x500), ("text", "e00000", 0x1_0000)] {
        let file = fs::read(place.0.join(format!("out/end-{name}.bin"))).unwrap();
        let hex: String = file[..length]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert!(client.memory(at, length as u64) == hex, "{name}");
    }
}

#[test]
fn a_run_stops_at_an_instruction_and_at_a_change() {
    let place = Place::new("stops");
    let mut client = place.client(&[], "KEYS.X");
    let at = |place: &str| {
        format!(
            "0x{}",
            keys().address(place).to_lowercase().trim_start_matches('0')
        )
    };
    let (keeps, key) = (at("keeps"), at("key"));
    let add = |kind: &str, address: &str| json!({"action": "add", "type": kind, "address": address, "length": if kind == "write" { 4 } else { 1 }});
    client.run(5);
    assert_eq!(client.tool("arcl_breakpoint", add("exec", &keeps))["id"], 1);
    client.tool("arcl_key", json!({"key": "a", "action": "press"}));
    let until = json!({"frames": 20, "until_break": true});
    let said = client.tool("arcl_run", until.clone());
    assert_eq!(said["stop_reason"], "breakpoint");
    let hit = &said["break"];
    assert_eq!((&hit["id"], &hit["type"]), (&json!(1), &json!("exec")));
    assert_eq!(
        (&hit["pc"], &hit["address"]),
        (&json!(keeps), &json!(keeps))
    );
    assert_eq!(
        (&hit["value"], &hit["is_write"]),
        (&json!("0x2080"), &json!(false))
    );
    assert!(hit["description"].as_str().unwrap().contains(&keeps[2..]));
    let regs = client.tool("arcl_registers", json!({}));
    assert_eq!(
        (&regs["pc"], &regs["d0"], &regs["a0"]),
        (&json!(keeps), &json!("0x61"), &json!(key))
    );
    // Not done yet, and done after one step.
    assert_eq!(client.memory(&keys().address("key"), 4), "00000000");
    let stepped = client.tool("arcl_step", json!({}));
    assert_eq!(
        (&stepped["steps"], &stepped["frames_used"]),
        (&json!(1), &json!(0))
    );
    let next = u32::from_str_radix(&keeps[2..], 16).unwrap() + 2;
    assert_eq!(stepped["pc"], format!("0x{next:x}"));
    assert_eq!(client.memory(&keys().address("key"), 4), "00000061");
    // Without `until_break` it goes past, and it goes on from where it stands.
    // `bp_id` is the older name of `id`.
    client.tool("arcl_breakpoint", json!({"action": "remove", "bp_id": 1}));
    let gone = json!({"action": "remove", "id": 1});
    assert_eq!(client.failure("arcl_breakpoint", gone)["code"], "not_found");

    assert_eq!(client.tool("arcl_breakpoint", add("write", &key))["id"], 2);
    client.tool("arcl_clear_input", json!({}));
    client.run(2);
    client.tool("arcl_key", json!({"key": "b", "action": "press"}));
    let said = client.tool("arcl_run", until.clone());
    let hit = &said["break"];
    assert_eq!((&hit["type"], &hit["id"]), (&json!("write"), &json!(2)));
    assert_eq!((&hit["size"], &hit["is_write"]), (&json!(1), &json!(true)));
    assert_eq!(hit["pc"], keeps);
    let last = u32::from_str_radix(&key[2..], 16).unwrap() + 3;
    assert_eq!(hit["address"], format!("0x{last:x}"));
    assert_eq!(
        (&hit["before"], &hit["value"]),
        (&json!("0x61"), &json!("0x62"))
    );
    assert_eq!(client.tool("arcl_run", until)["stop_reason"], "frames");
    // Without until_break nothing stops the run (12.3).
    client.tool("arcl_key", json!({"key": "c", "action": "press"}));
    let said = client.tool("arcl_run", json!({"frames": 20}));
    assert_eq!(
        (&said["stop_reason"], &said["frames_used"]),
        (&json!("frames"), &json!(20))
    );

    let list = client.tool("arcl_breakpoint", json!({"action": "list"}));
    assert_eq!(list["breakpoints"].as_array().unwrap().len(), 1);
    assert_eq!(list["breakpoints"][0]["id"], 2);
    client.tool("arcl_breakpoint", json!({"action": "clear"}));
    for _ in 0..8 {
        client.tool("arcl_breakpoint", add("exec", "0x100"));
    }
    let full = client.failure("arcl_breakpoint", add("exec", "0x100"));
    assert!(full["message"].as_str().unwrap().contains("8 already"));
    assert_eq!(full["code"], "limit_exceeded");
    client.tool("arcl_breakpoint", json!({"action": "clear"}));
    client.refused("arcl_breakpoint", add("exec", "0x101"));
    client.refused("arcl_breakpoint", add("write", "0xe00000"));
}

#[test]
fn joysticks_and_the_mouse_get_to_the_program() {
    let place = Place::new("devices");
    let mut client = place.client(&[], "DEVICES.X");
    let at = |name: &str| devices().address(name);
    client.run(5);
    assert_eq!(client.memory(&at("stick"), 4), "000000ff");
    client.tool("arcl_joypad", json!({"button": "left", "action": "press"}));
    client.tool("arcl_joypad", json!({"button": "a", "action": "press"}));
    client.tool(
        "arcl_joypad",
        json!({"button": "up", "action": "press", "port": 1}),
    );
    client.tool("arcl_mouse", json!({"action": "press", "button": "left"}));
    client.run(5);
    // What is down has its bit clear.
    assert_eq!(client.memory(&at("stick"), 4), "000000db");
    assert_eq!(client.memory(&at("second"), 4), "000000fe");
    assert_eq!(&client.memory(&at("mouse"), 4)[4..6], "ff");
    let held = client.tool("arcl_input_state", json!({}));
    let pads = [(0, "left"), (0, "a"), (1, "up")];
    let pads = pads.map(|(port, button)| json!({"port": port, "button": button}));
    assert_eq!(held["joypad"], json!(pads));
    assert_eq!(held["mouse"], json!({"left": true, "right": false}));
    client.refused("arcl_joypad", json!({"button": "a", "action": "tap"}));

    client.tool("arcl_joypad", json!({"button": "a", "action": "release"}));
    client.run(3);
    assert_eq!(client.memory(&at("stick"), 4), "000000fb");
    client.tool("arcl_key", json!({"key": "shift", "action": "press"}));
    client.tool("arcl_clear_input", json!({}));
    client.run(3);
    let held = client.tool("arcl_input_state", json!({}));
    assert_eq!((&held["joypad"], &held["keys"]), (&json!([]), &json!([])));
    assert_eq!(client.memory(&at("stick"), 4), "000000ff");
    assert_eq!(client.memory(&at("second"), 4), "000000ff");
    assert_eq!(&client.memory(&at("mouse"), 4)[4..6], "00");

    let before = client.memory(&at("cursor"), 4);
    client.tool("arcl_mouse", json!({"action": "move", "dx": 30, "dy": 10}));
    client.run(10);
    assert_ne!(client.memory(&at("cursor"), 4), before);
}

#[test]
fn a_picture_is_cut_and_enlarged_and_files_stay_in_their_folder() {
    let place = Place::new("files");
    let mut client = place.client(&["--out", "out"], "KEYS.X");
    client.run(10);
    let shot = json!({"x": 2, "y": 1, "w": 30, "h": 12, "scale": 3, "path": "a.png"});
    let result = client.whole("arcl_screenshot", shot.clone());
    let said = &result["structuredContent"];
    assert_eq!((&said["width"], &said["height"]), (&json!(90), &json!(36)));
    assert_eq!(
        (&said["source_width"], &said["source_height"]),
        (&json!(768), &json!(512))
    );
    assert_eq!(result["content"][1]["mimeType"], "image/png");
    let file = fs::read(place.0.join("out/a.png")).unwrap();
    assert_eq!(file[16..24], [0, 0, 0, 90, 0, 0, 0, 36]);
    assert_eq!(
        result["content"][1]["data"].as_str().unwrap().len(),
        file.len().div_ceil(3) * 4
    );
    assert!(client
        .refused("arcl_screenshot", shot)
        .contains("there already"));
    let quiet = client.whole("arcl_screenshot", json!({"inline": false}));
    assert_eq!(quiet["content"].as_array().unwrap().len(), 1);
    for wrong in [
        json!({"x": 760, "w": 9}),
        json!({"y": 512}),
        json!({"scale": 16}),
        json!({"grid": 8}),
        json!({"grid": true}),
    ] {
        client.refused("arcl_screenshot", wrong);
    }

    let sound = client.tool("arcl_audio_record", json!({"frames": 55, "path": "s.wav"}));
    assert_eq!(
        (&sound["silent"], &sound["frames_used"]),
        (&json!(true), &json!(55))
    );
    // 55 frames are about a second.
    let samples = sound["samples"].as_u64().unwrap();
    assert!((60_000..65_000).contains(&samples), "{samples}");
    let file = fs::read(place.0.join("out/s.wav")).unwrap();
    assert_eq!(file.len() as u64, 44 + samples * 4);
    assert_eq!(
        (&file[..4], &file[24..28]),
        (&b"RIFF"[..], &62_500u32.to_le_bytes()[..])
    );

    fs::create_dir(place.0.join("out/a")).unwrap();
    for name in [
        "../b", "a/b", "a\\b", "C:b", ".b", "", "b.", "con.png", "COM1", "あ",
    ] {
        let result = client.whole("arcl_screenshot", json!({"path": name}));
        assert_eq!(result["isError"], true, "{name}");
        assert_eq!(result["content"].as_array().unwrap().len(), 1);
    }
    assert_eq!(fs::read_dir(place.0.join("out")).unwrap().count(), 3);
    let mut none = place.client(&[], "KEYS.X");
    let path = json!({"path": "c.png"});
    assert!(none.refused("arcl_screenshot", path).contains("--out"));
}

#[test]
fn memory_is_read_without_devices_and_written_only_when_allowed() {
    let place = Place::new("memory");
    let mut client = place.client(&["--allow-write", "--memory", "2"], "KEYS.X");
    client.run(2);
    for (at, data) in [
        ("0x100001", "deadbeef01"),
        ("0xe00100", "ff00"),
        ("0xe82002", "1234"),
    ] {
        client.tool("arcl_write_mem", json!({"address": at, "data": data}));
        let length = data.len() / 2;
        let said = client.tool("arcl_read_mem", json!({"address": at, "length": length}));
        assert_eq!(said["data"], data);
    }
    // The end of RAM, the serial port, the MFP, the disk, and the ROM's place.
    for at in ["0xfe0000", "0x1fffff", "0xe98001", "0xe88001", "0xe94003"] {
        client.refused("arcl_read_mem", json!({"address": at, "length": 2}));
        client.refused("arcl_write_mem", json!({"address": at, "data": "5555"}));
    }
    client.refused(
        "arcl_write_mem",
        json!({"address": "0xf00000", "data": "00"}),
    );
    client.refused("arcl_write_mem", json!({"address": 0x2000, "data": "123"}));
    client.refused("arcl_write_mem", json!({"address": 0x2000, "data": "+1"}));
    // The fonts are there to read: the `A` of eight by sixteen dots.
    assert!(client
        .memory("f3ac10", 16)
        .bytes()
        .any(|digit| digit != b'0'));
    // Nothing of what goes over the end is written.
    assert_eq!(client.memory("1fffff", 1), "00");

    let fields = client.tool("x68k_layout", json!({"structure": "oswork"}));
    let end = fields["fields"].as_array().unwrap().iter();
    let end = end
        .clone()
        .find(|field| field["name"] == "memory_end")
        .unwrap();
    assert_eq!(
        (&end["address"], &end["value"]),
        (&json!("0x1c00"), &json!("0x200000"))
    );
}

#[test]
fn the_calls_of_the_program_are_kept() {
    let place = Place::new("calls");
    fs::write(
        place.0.join("a/BAD.X"),
        Code::default().put(&[0xFF91]).file(),
    )
    .unwrap();
    let mut client = place.client(&[], "KEYS.X");
    client.run(5);
    client.tool("arcl_type", json!({"text": "ab"}));
    client.run(3);
    let all = client.tool("x68k_calls", json!({}));
    let ids = |said: &Value| -> Vec<String> {
        let calls = said["calls"].as_array().unwrap().iter();
        let id = |call: &Value| format!("{}{}", call["id"], call["answer"]).replace('"', "");
        calls.map(id).collect()
    };
    let expected = [
        "nullnull",
        "FF09done",
        "FF08waits",
        "FF08done",
        "FF08waits",
        "FF08done",
        "FF08waits",
    ];
    assert_eq!(ids(&all), expected);
    assert_eq!((&all["oldest"], &all["newest"]), (&json!(1), &json!(7)));
    let some = client.tool("x68k_calls", json!({"from": 2, "count": 2}));
    assert_eq!(ids(&some), expected[1..3]);
    let last = client.tool("x68k_calls", json!({"count": 1}));
    assert_eq!(last["calls"][0]["seq"], 7);
    let counts = client.tool("x68k_coverage", json!({}));
    let waits =
        json!({"family": "dos", "id": "FF08", "name": "_GETC", "answer": "waits", "count": 3});
    assert!(counts["calls"].as_array().unwrap().contains(&waits));

    let mut bad = place.client(&[], "BAD.X");
    let said = bad.tool("arcl_run", json!({"frames": 5}));
    assert_eq!(
        (&said["stop_reason"], &said["stop_cause"], &said["ended"]),
        (&json!("stopped"), &json!("ended"), &json!(true))
    );
    assert!(said["end"].as_str().unwrap().contains("DOS $FF91"));
    let calls = bad.tool("x68k_calls", json!({"unanswered": true}));
    assert_eq!(ids(&calls), ["FF91unsupported"]);
}

#[test]
fn a_macro_says_how_far_it_got() {
    let place = Place::new("macro");
    let mut client = place.client(&[], "KEYS.X");
    let steps = json!({"steps": [
        {"op": "run", "frames": 10},
        {"op": "type", "text": "x"},
        {"op": "console_read"},
        {"op": "screenshot", "w": 8, "h": 8},
        {"op": "mouse", "action": "move", "dx": 1},
        {"op": "joypad", "button": "a", "action": "tap"},
    ]});
    let result = client.whole("arcl_input_macro", steps);
    let said = &result["structuredContent"];
    assert_eq!(
        (&said["steps_completed"], &said["frames_used"]),
        (&json!(6), &json!(14))
    );
    assert!(said["results"][2]["text"]
        .as_str()
        .unwrap()
        .starts_with("ready"));
    assert_eq!(said["results"][0]["frame"], 10);
    assert_eq!(result["content"].as_array().unwrap().len(), 2);

    let steps = json!({"steps": [{"op": "run"}, {"op": "key", "key": "none", "action": "tap"}, {"op": "run"}]});
    let result = client.whole("arcl_input_macro", steps);
    assert_eq!(result["isError"], true);
    let said = &result["structuredContent"];
    assert_eq!(
        (
            &said["steps_completed"],
            &said["failed_step"],
            &said["frame"]
        ),
        (&json!(1), &json!(1), &json!(15))
    );
    assert_eq!(said["error"]["code"], "unknown_key");

    // The form of ARCL v0.6: the tool and its arguments.
    let step = |tool: &str, args: Value| json!({"tool": tool, "args": args});
    let steps = json!({"steps": [
        step("arcl_key", json!({"key": "A", "action": "press"})),
        step("arcl_run", json!({"frames": 4})),
        step("arcl_key", json!({"key": "a", "action": "release"})),
        step("arcl_run", json!({"frames": 2})),
    ]});
    let said = client.tool("arcl_input_macro", steps);
    assert_eq!(
        (
            &said["steps_completed"],
            &said["frames_used"],
            &said["frame"]
        ),
        (&json!(4), &json!(6), &json!(21))
    );
    assert_eq!(said["results"][0]["key"], "a");
    // A step that could never be done stops all before any is done.
    let steps = json!({"steps": [
        step("arcl_run", json!({"frames": 3})),
        step("arcl_no_such_tool", json!({})),
    ]});
    let result = client.whole("arcl_input_macro", steps);
    let said = &result["structuredContent"];
    assert_eq!(
        (
            &said["steps_completed"],
            &said["failed_step"],
            &said["frame"]
        ),
        (&json!(0), &json!(1), &json!(21))
    );
    // Nothing is done when one of them could never be.
    for steps in [
        json!([{"op": "run"}, {"op": "run", "frames": 0}]),
        json!([{"op": "run"}, {"op": "reset"}]),
        json!([{"tool": "arcl_run", "args": {"frames": 1}, "frames": 2}]),
        json!([{"tool": "arcl_run", "args": 1}]),
        json!([{"op": "run", "frames": 9000}, {"op": "type", "text": "x", "frames": 60}, {"op": "run", "frames": 940}]),
        json!([]),
        json!([5]),
    ] {
        client.refused("arcl_input_macro", json!({"steps": steps}));
    }
    assert_eq!(client.tool("arcl_status", json!({}))["frame"], 21);
}

#[test]
fn a_long_run_can_be_cut_short() {
    let place = Place::new("short");
    let mut client = place.client(&["--call-seconds", "1"], "DEVICES.X");
    let run = |id: &str| {
        let params = json!({"name": "arcl_run", "arguments": {"frames": 36000}});
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params}).to_string()
    };
    let began = Instant::now();
    client.say(run("late"));
    let late = client.hear();
    assert_eq!(late["id"], "late");
    let said = &late["result"]["structuredContent"];
    assert_eq!(
        (&said["stop_reason"], &said["stop_cause"]),
        (&json!("stopped"), &json!("time_limit"))
    );
    assert!(said["frames_used"].as_u64().unwrap() < 36000);
    assert!(began.elapsed() < Duration::from_secs(20));

    let mut client = place.client(&[], "DEVICES.X");
    let began = Instant::now();
    client.say(run("paused"));
    let pause = json!({"jsonrpc": "2.0", "id": "p", "method": "tools/call", "params": {"name": "arcl_pause"}});
    client.say(pause.to_string());
    let paused = client.hear();
    assert_eq!(paused["id"], "paused");
    assert_eq!(
        paused["result"]["structuredContent"]["stop_cause"],
        "paused"
    );
    assert_eq!(client.hear()["id"], "p");

    // Who leaves gets what was done until then, and the server ends.
    let mut left = place.client(&[], "DEVICES.X");
    let since = Instant::now();
    left.say(run("left"));
    left.to = None;
    let said = left.hear();
    assert_eq!(said["result"]["structuredContent"]["stop_cause"], "closed");
    assert!(left.child.wait().unwrap().success());
    assert!(since.elapsed() < Duration::from_secs(20));

    // Only the one that it names is taken back.
    client.say(run("stays"));
    client.say(
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"other"}}"#,
    );
    client.say(pause.to_string());
    assert_eq!(client.hear()["id"], "stays");
    assert_eq!(client.hear()["id"], "p");

    // One that is taken back has no answer.
    client.say(run("gone"));
    let cancel = |id: &str| json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id}});
    client.say(cancel("gone").to_string());
    assert_eq!(client.ask("ping", json!({}))["result"], json!({}));
    client.run(1);
    assert!(began.elapsed() < Duration::from_secs(30));
}

#[test]
fn it_goes_on_by_itself_between_resume_and_pause() {
    let place = Place::new("resume");
    let mut client = place.client(&[], "KEYS.X");
    assert_eq!(client.tool("arcl_resume", json!({}))["state"], "running");
    let began = Instant::now();
    let frame = |client: &mut Client| {
        client.tool("arcl_status", json!({}))["frame"]
            .as_u64()
            .unwrap()
    };
    while frame(&mut client) < 20 {
        assert!(began.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(20));
    }
    // About 55 frames in a second, and not as fast as it can.
    assert!(began.elapsed() > Duration::from_millis(250));
    let paused = client.tool("arcl_pause", json!({}));
    assert_eq!(paused["state"], "paused");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(frame(&mut client), paused["frame"].as_u64().unwrap());
    // A run ends standing still, whatever was before.
    client.tool("arcl_resume", json!({}));
    assert_eq!(client.tool("arcl_run", json!({}))["state"], "paused");
    // The program may end meanwhile.
    client.tool("arcl_key", json!({"key": "q", "action": "press"}));
    client.tool("arcl_resume", json!({}));
    let ended = |client: &mut Client| client.tool("arcl_status", json!({}))["ended"].clone();
    while ended(&mut client) != true {
        assert!(began.elapsed() < Duration::from_secs(60));
    }
    client.refused("arcl_resume", json!({}));
}

#[test]
fn a_hit_stops_it_going_on_by_itself() {
    let place = Place::new("resume-stop");
    let mut client = place.client(&[], "KEYS.X");
    let key = format!(
        "0x{}",
        keys().address("key").to_lowercase().trim_start_matches('0')
    );
    client.run(5);
    let add = json!({"action": "add", "type": "write", "address": key, "length": 4});
    assert_eq!(client.tool("arcl_breakpoint", add)["id"], 1);
    client.tool("arcl_key", json!({"key": "a", "action": "press"}));
    assert_eq!(client.tool("arcl_resume", json!({}))["state"], "running");
    let began = Instant::now();
    // ARCL v0.6 12.3: a hit while free running stops the machine.
    let status = loop {
        let status = client.tool("arcl_status", json!({}));
        if status["state"] == "paused" {
            break status;
        }
        assert!(began.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status["running"], false);
    let hit = &status["break"];
    assert_eq!((&hit["id"], &hit["type"]), (&json!(1), &json!("write")));
    assert_eq!(hit["value"], "0x61");
    let frame = status["frame"].as_u64().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let paused = client.tool("arcl_pause", json!({}));
    assert_eq!(paused["frame"].as_u64().unwrap(), frame);
    assert_eq!(
        (&paused["stop_reason"], &paused["break"]),
        (&json!("breakpoint"), hit)
    );
    // Going on again forgets it.
    client.tool("arcl_run", json!({}));
    assert!(client.tool("arcl_status", json!({})).get("break").is_none());
}

#[test]
fn a_wrong_start_is_refused_before_anything_is_said() {
    let place = Place::new("start");
    for (options, program) in [
        (&["--trace", "t.jsonl"][..], "KEYS.X"),
        (&["--layers", "l0,l9"], "KEYS.X"),
        (&["--out", "none"], "KEYS.X"),
        (&["--call-seconds", "0"], "KEYS.X"),
        (&["--what", "1"], "KEYS.X"),
        (&[], "NONE.X"),
    ] {
        let mut child = place.command(options, program).spawn().unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(2), "{options:?}");
        let (mut out, mut notes) = (String::new(), String::new());
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut notes)
            .unwrap();
        assert!(out.is_empty() && notes.starts_with("xnr: "), "{notes}");
    }
    assert!(!place.0.join("t.jsonl").exists());
}

#[test]
fn the_screen_is_read_in_any_colour_and_where_it_is_scrolled_to() {
    let place = Place::new("screen");
    let code = Code::default()
        .to(PEA, "text")
        .put(&[0xFF09, 0x588F, 0xFF08]) // _PRINT and _GETC
        .at("text")
        .text(b"\x1B[31mone \x1B[32mtwo \x1B[33mthree\r\n\x1B[43mfour \x8A\xBF\x1B[m\r\nfive");
    fs::write(place.0.join("a/SCREEN.X"), code.file()).unwrap();
    let mut client = place.client(&["--allow-write"], "SCREEN.X");
    client.run(10);
    let lines = |client: &mut Client| -> Vec<String> {
        let said = client.tool("arcl_console_read", json!({}));
        let text = said["text"].as_str().unwrap();
        text.lines().take(3).map(str::to_string).collect()
    };
    assert_eq!(lines(&mut client), ["one two three", "four 漢", "five"]);
    // Sixteen lines down, and then eight dots to the right.
    client.tool(
        "arcl_write_mem",
        json!({"address": "0xe80016", "data": "0010"}),
    );
    assert_eq!(lines(&mut client)[..2], ["four 漢", "five"]);
    client.tool(
        "arcl_write_mem",
        json!({"address": "0xe80014", "data": "0008"}),
    );
    assert_eq!(lines(&mut client)[..2], ["our 漢", "ive"]);
}

#[test]
fn what_the_program_plays_is_recorded() {
    let place = Place::new("sound");
    let mut code = Code::default().put(&[0xFF08]); // _GETC
    let chip = [(0x20, 0xC7), (0x28, 0x4A), (0x08, 0x78)];
    let slots =
        [0, 8, 16, 24].map(|slot| [(0x40 + slot, 1), (0x80 + slot, 0x1F), (0xE0 + slot, 0x0F)]);
    for (register, value) in slots.as_flattened().iter().chain(&chip) {
        // _OPMSET of D2 into the register of D1.
        code = code.put(&[0x323C, *register, 0x343C, *value, 0x7068, 0x4E4F]);
    }
    fs::write(
        place.0.join("a/TONE.X"),
        code.at("end").to(0x6000, "end").file(),
    )
    .unwrap();
    let mut client = place.client(&[], "TONE.X");
    client.run(5);
    let quiet = client.tool("arcl_audio_record", json!({"frames": 3}));
    assert_eq!(quiet["silent"], true);
    client.tool("arcl_key", json!({"key": "a", "action": "press"}));
    let loud = client.tool("arcl_audio_record", json!({"frames": 10}));
    assert_eq!(loud["silent"], false, "{loud}");
    assert!(loud["first_sound_sample"].is_u64());
}

#[test]
fn a_saved_state_is_taken_back() {
    let place = Place::new("state");
    // Without --out both tools are refused.
    let mut no_out = place.client(&[], "KEYS.X");
    assert!(no_out
        .refused("arcl_save_state", json!({"path": "s1.xst"}))
        .contains("--out"));
    assert!(no_out
        .refused("arcl_load_state", json!({"path": "s1.xst"}))
        .contains("--out"));
    drop(no_out);

    let mut client = place.client(&["--out", "out"], "KEYS.X");
    client.run(5);
    let regs_before = client.tool("arcl_registers", json!({}));
    let saved = client.tool("arcl_save_state", json!({"path": "snap.xst"}));
    assert_eq!(saved["path"], "snap.xst");
    assert!(saved["bytes"].as_u64().unwrap() > 100);
    // Saving to the same file name again is refused.
    assert!(client
        .refused("arcl_save_state", json!({"path": "snap.xst"}))
        .contains("already"));
    // Path traversal is refused.
    assert!(client
        .refused("arcl_load_state", json!({"path": "../snap.xst"}))
        .contains("no folder"));
    // Missing or damaged files are refused without altering the machine.
    assert!(client
        .refused("arcl_load_state", json!({"path": "missing.xst"}))
        .contains("not there"));
    fs::write(place.0.join("out/bad.xst"), b"not a state").unwrap();
    assert!(client
        .refused("arcl_load_state", json!({"path": "bad.xst"}))
        .contains("damaged"));

    // Advance the machine, then restore the snapshot and verify frame & registers match.
    client.tool("arcl_key", json!({"key": "a", "action": "press"}));
    client.run(10);
    assert_eq!(client.tool("arcl_status", json!({}))["frame"], 15);
    let loaded = client.tool("arcl_load_state", json!({"path": "snap.xst"}));
    assert_eq!(loaded["frame"], 5);
    let regs_after = client.tool("arcl_registers", json!({}));
    assert_eq!(regs_after["pc"], regs_before["pc"]);
    assert_eq!(regs_after["a7"], regs_before["a7"]);
    // Held keys were cleared on load.
    let input = client.tool("arcl_input_state", json!({}));
    assert_eq!(input["keys"], json!([]));
}

#[test]
fn named_states_are_kept_apart_and_outlive_the_server() {
    let place = Place::new("slots");
    let mut client = place.client(&["--out", "out"], "KEYS.X");
    client.run(5);
    let saved = client.tool("arcl_save_state", json!({"slot": "first"}));
    assert_eq!(saved["slot"], "first");
    let file = PathBuf::from(saved["path"].as_str().unwrap());
    assert!(file.ends_with("out/arcl-state/first.state"));
    assert!(place.0.join("out/arcl-state/first.state").is_file());
    client.run(3);
    client.tool("arcl_save_state", json!({"slot": "second"}));
    client.run(3);
    // Another name is another state, and the same name is saved over.
    assert_eq!(
        client.tool("arcl_load_state", json!({"slot": "first"}))["frame"],
        5
    );
    client.run(1);
    client.tool("arcl_save_state", json!({"slot": "first"}));
    assert_eq!(
        client.tool("arcl_load_state", json!({"slot": "second"}))["frame"],
        8
    );
    assert_eq!(
        client.tool("arcl_load_state", json!({"slot": "first"}))["frame"],
        6
    );
    for (slot, code) in [
        ("a/b", "bad_argument"),
        ("..", "bad_argument"),
        ("con", "bad_argument"),
        ("none", "not_found"),
    ] {
        let wrong = json!({"slot": slot});
        assert_eq!(
            client.failure("arcl_load_state", wrong)["code"],
            code,
            "{slot}"
        );
    }
    let long = "x".repeat(65);
    client.refused("arcl_save_state", json!({"slot": long}));
    drop(client);

    // Another server finds them, in a folder of its own choosing.
    let mut again = place.client(&["--state-dir", "out/arcl-state"], "KEYS.X");
    let loaded = again.tool("arcl_load_state", json!({"slot": "second"}));
    assert_eq!(
        (&loaded["frame"], &loaded["slot"]),
        (&json!(8), &json!("second"))
    );
    let status = again.tool("arcl_status", json!({}));
    assert_eq!(status["arcl_spec"], "0.6");

    // What was held then is held again, and only that.
    again.tool("arcl_key", json!({"key": "equal", "action": "press"}));
    again.tool("arcl_joypad", json!({"button": "a", "action": "press"}));
    let held = again.tool("arcl_input_state", json!({}));
    assert_eq!(held["keys"], json!(["caret"]));
    again.tool("arcl_save_state", json!({"slot": "held"}));
    again.tool("arcl_clear_input", json!({}));
    again.tool("arcl_key", json!({"key": "x", "action": "press"}));
    again.tool("arcl_load_state", json!({"slot": "held"}));
    let back = again.tool("arcl_input_state", json!({}));
    for part in ["keys", "joypad", "mouse"] {
        assert_eq!(back[part], held[part]);
    }
    assert!(status["states_folder"]
        .as_str()
        .unwrap()
        .ends_with("arcl-state"));
}

#[test]
fn the_status_says_what_a_hub_needs() {
    let place = Place::new("status");
    let mut client = place.client(&["--layers", "l0,l1"], "KEYS.X");
    client.run(1);
    let status = client.tool("arcl_status", json!({}));
    assert_eq!(status["arcl_spec"], "0.6");
    assert_eq!(status["server"]["name"], "xnr");
    assert_eq!(status["layers"], json!(["control", "l0", "l1"]));
    assert_eq!(status["screen"], json!({"width": 768, "height": 512}));
    let fps = status["fps"].as_f64().unwrap();
    assert!((50.0..62.0).contains(&fps), "{fps}");
    assert!(status["features"]
        .as_array()
        .unwrap()
        .contains(&json!("named_states")));
    // Names of keys in any case, given back as ARCL writes them.
    client.tool("arcl_key", json!({"key": "Enter", "action": "press"}));
    client.tool("arcl_key", json!({"key": "XF1", "action": "press"}));
    let held = client.tool("arcl_input_state", json!({}));
    assert_eq!(held["keys"], json!(["return", "xf1"]));
    client.tool("arcl_key", json!({"key": "RETURN", "action": "release"}));
    let held = client.tool("arcl_input_state", json!({}));
    assert_eq!(held["keys"], json!(["xf1"]));
    client.tool("arcl_clear_input", json!({}));
    // A tap of the mouse goes on by its frames, and a move by none.
    let tap = client.tool(
        "arcl_mouse",
        json!({"action": "tap", "button": "Left", "frames": 3}),
    );
    assert_eq!((&tap["frames_used"], &tap["frame"]), (&json!(3), &json!(4)));
    let moved = client.tool("arcl_mouse", json!({"action": "move", "dx": 1, "dy": 1}));
    assert_eq!(moved["frame"], 4);
    let pad = client.tool(
        "arcl_joypad",
        json!({"button": "A", "action": "tap", "frames": 2}),
    );
    assert_eq!(
        (&pad["button"], &pad["frames_used"], &pad["frame"]),
        (&json!("a"), &json!(2), &json!(6))
    );
}

#[test]
fn a_run_stops_where_memory_is_read_or_touched() {
    let place = Place::new("reads");
    // A counter that one instruction reads and writes, and another only reads.
    let code = Code::default()
        .at("loop")
        .to(0x41FA, "count") // LEA count(PC),A0
        .at("adds")
        .put(&[0x5290]) // ADDQ.L #1,(A0)
        .at("reads")
        .put(&[0x2210]) // MOVE.L (A0),D1
        .to(0x6000, "loop")
        .at("count")
        .put(&[0, 0]);
    fs::write(place.0.join("a/COUNT.X"), code.file()).unwrap();
    let at = |name: &str| {
        format!(
            "0x{}",
            code.address(name).to_lowercase().trim_start_matches('0')
        )
    };
    let mut client = place.client(&[], "COUNT.X");
    client.run(2);
    let until = json!({"frames": 5, "until_break": true});
    let add = |kind: &str, place: &str, length: u64| json!({"action": "add", "type": kind, "address": place, "length": length});

    let read = client.tool("arcl_breakpoint", add("read", &at("count"), 4));
    assert_eq!(read["type"], "read");
    let said = client.tool("arcl_run", until.clone());
    assert_eq!(said["stop_reason"], "breakpoint");
    let hit = &said["break"];
    assert_eq!(
        (
            &hit["type"],
            &hit["pc"],
            &hit["address"],
            &hit["size"],
            &hit["is_write"]
        ),
        (
            &json!("read"),
            &json!(at("adds")),
            &json!(at("count")),
            &json!(4),
            &json!(false)
        )
    );
    assert!(hit["description"]
        .as_str()
        .unwrap()
        .starts_with("read of 0x"));
    // The next read is that of the other instruction.
    let said = client.tool("arcl_run", until.clone());
    assert_eq!(said["break"]["pc"], at("reads"));
    // Without until_break nothing stops.
    let said = client.tool("arcl_run", json!({"frames": 3}));
    assert_eq!(said["frames_used"], 3);
    client.tool("arcl_breakpoint", json!({"action": "clear"}));

    // An access is a read or a write; a write of a byte in the middle counts.
    client.tool("arcl_breakpoint", add("access", &at("count"), 4));
    let said = client.tool("arcl_run", until.clone());
    assert_eq!(said["break"]["type"], "access");
    client.tool("arcl_breakpoint", json!({"action": "clear"}));

    // The fetch of the instructions themselves is no read.
    client.tool("arcl_breakpoint", add("read", &at("loop"), 10));
    let said = client.tool("arcl_run", until.clone());
    assert_eq!(said["stop_reason"], "frames");
    let list = client.tool("arcl_breakpoint", json!({"action": "list"}));
    assert_eq!(list["breakpoints"][0]["type"], "read");
}

#[test]
fn registers_are_written_and_the_stack_is_read() {
    let place = Place::new("registers");
    let mut client = place.client(&["--allow-write"], "KEYS.X");
    client.run(2);
    let before = client.tool("arcl_registers", json!({}));
    let written = client.tool(
        "arcl_write_registers",
        json!({"d3": "0x12345678", "a2": 4096, "d7": "$ffffffff"}),
    );
    assert_eq!(
        (&written["d3"], &written["a2"], &written["d7"]),
        (&json!("0x12345678"), &json!("0x1000"), &json!("0xffffffff"))
    );
    assert_eq!(written["written"], json!(["a2", "d3", "d7"]));
    assert_eq!(written["pc"], before["pc"]);
    for wrong in [
        json!({"d0": "12"}),
        json!({"sr": "0x10000"}),
        json!({"d0": -1}),
        json!({"x9": 1}),
        json!({}),
    ] {
        assert_eq!(
            client.failure("arcl_write_registers", wrong)["code"],
            "bad_argument"
        );
    }
    // Nothing of a call that was refused is written.
    let call = json!({"d1": 5, "d2": "nothing"});
    client.refused("arcl_write_registers", call);
    let now = client.tool("arcl_registers", json!({}));
    assert_eq!(now["d1"], before["d1"]);

    let sp = u32::from_str_radix(&before["a7"].as_str().unwrap()[2..], 16).unwrap();
    client.tool("arcl_write_mem", json!({"address": sp, "data": "cafef00d"}));
    let stack = client.tool("arcl_stack", json!({"count": 2}));
    assert_eq!(stack["sp"], format!("0x{sp:x}"));
    assert_eq!(stack["words"][0]["value"], "0xcafef00d");
    assert_eq!(stack["words"][1]["address"], format!("0x{:x}", sp + 4));
    let mut plain = place.client(&[], "KEYS.X");
    let call = json!({"name": "arcl_write_registers", "arguments": {"d0": 1}});
    assert_eq!(plain.ask("tools/call", call)["error"]["code"], -32602);
}
