//! `xnr mcp`: a program of the drive for an agent, by the Model Context
//! Protocol on standard input and output (OBS-001, OBS-003). The names and the
//! arguments are those of ARCL, which the other emulators have as well.
//!
//! One JSON object on a line comes in and one goes out. There is no network.
//! Who starts the command says what the guest may touch and whether its memory
//! may be written; nothing that comes in later can widen that.

pub(crate) mod keys;
pub(crate) mod png;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use xnr_kernel::{
    Control, Hit, InputEvent, Layouts, Running, ScriptEnd, StateError, Stop, Watcher,
};
use xnr_observe::Recent;
use xnr_sound::{Synth, RATE};
use xnr_types::Pace;

use crate::result;
use crate::shell::{prepare_watched, refuse, why};
use crate::write_out;

const USAGE: &str = "usage: xnr mcp [--layers l0,l1,l2] [--allow-write] [--out FOLDER] [--state-dir FOLDER] [--call-seconds N] [--path FOLDERS] [--before LINE]... [--device 'PATH ARGUMENTS']... [--mount B=PATH[:ro|:rw]] [--memory 1-12] [--time-policy accelerated|fidelity] --drive FOLDER|IMAGE [--writable] [--cgrom PATH | --font compat|minimal] NAME [ARGUMENTS]";

const TOOLS: &str = include_str!("mcp/tools.json");
const LAYERS: [&str; 3] = ["l0", "l1", "l2"];
/// The versions of the protocol that have all that is used here, the newest first.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Bytes of a line that comes in.
const LINE: u64 = 1 << 20;
/// Lines that may wait while the machine goes on.
const WAITING: usize = 64;
/// Dots of a picture that goes out.
const DOTS: usize = 4_000_000;
/// Bytes of all files that are saved.
const SAVED: u64 = 256 << 20;
/// Calls that are kept for `x68k_calls`.
const CALLS: usize = 20_000;
/// Frames of a macro.
const MACRO: u64 = 10_000;
const STOPS: usize = 8;

type Body = Map<String, Value>;

/// The version of the ARCL common specification that this server meets.
const ARCL_SPEC: &str = "0.6";
/// The folder in that of `--out` where named states are kept, when no
/// `--state-dir` is given.
const STATE_DIR: &str = "arcl-state";

/// Why a tool did not do what it was asked, and what it did until then. The
/// code is one of ARCL v0.6 (12.1), or `ended` when the program is over.
struct Failure {
    code: &'static str,
    message: String,
    done: Option<Body>,
}

impl<T: Into<String>> From<T> for Failure {
    fn from(message: T) -> Self {
        fail("bad_argument", message)
    }
}

fn fail(code: &'static str, message: impl Into<String>) -> Failure {
    Failure {
        code,
        message: message.into(),
        done: None,
    }
}

type Done = Result<Body, Failure>;

/// A JSON object that [`json!`] made.
fn body(value: Value) -> Body {
    match value {
        Value::Object(body) => body,
        _ => Body::new(),
    }
}

struct Tool {
    name: String,
    layer: String,
    writes: bool,
    /// As `tools/list` has it.
    shown: Value,
}

fn tools() -> Vec<Tool> {
    let all: Vec<Value> = serde_json::from_str(TOOLS).unwrap_or_default();
    let tool = |tool: &Value| Tool {
        name: tool["name"].as_str().unwrap_or_default().to_string(),
        layer: tool["layer"].as_str().unwrap_or_default().to_string(),
        writes: tool["writes"] == true,
        shown: json!({
            "name": tool["name"],
            "description": tool["description"],
            "inputSchema": {
                "type": "object",
                "properties": tool["schema"],
                "required": tool.get("required").unwrap_or(&json!([])),
                "additionalProperties": false,
            },
        }),
    };
    all.iter().map(tool).collect()
}

/// Whether each argument has the JSON type that the tool takes: a call where
/// one has not is a mistake of the protocol (-32602). What has no type there is
/// an address: an integer or a string.
fn types(schema: &Value, arguments: &Body) -> Result<(), String> {
    for (name, value) in arguments {
        let Some(rule) = schema["properties"].get(name) else {
            continue;
        };
        // No type, or more than one, is an integer or a string.
        let fits = match rule["type"].as_str() {
            _ if name == "grid" => value.is_i64() || value.is_boolean(),
            Some("integer") => value.is_i64(),
            Some("string") => value.is_string(),
            Some("boolean") => value.is_boolean(),
            Some("array") => value.is_array(),
            Some("object") => value.is_object(),
            _ => value.is_i64() || value.is_u64() || value.is_string(),
        };
        if !fits {
            let kind = match rule["type"].as_str() {
                _ if name == "grid" => "an integer or a boolean",
                kind => kind.unwrap_or("an integer or a string"),
            };
            return Err(format!("`{name}` must be {kind}"));
        }
    }
    Ok(())
}

/// Whether the arguments are what the tool takes, their types aside: what is
/// missing, what is not there, and values out of their range (bad_argument),
/// and more frames than there may be (limit_exceeded).
fn check(schema: &Value, arguments: &Body) -> Result<(), Failure> {
    types(schema, arguments)?;
    for name in schema["required"].as_array().into_iter().flatten() {
        let name = name.as_str().unwrap_or_default();
        if !arguments.contains_key(name) {
            return Err(format!("`{name}` is missing").into());
        }
    }
    for (name, value) in arguments {
        let Some(rule) = schema["properties"].get(name) else {
            return Err(format!("there is no argument `{name}`").into());
        };
        let size = match value {
            Value::String(text) => text.chars().count() as i64,
            Value::Array(items) => items.len() as i64,
            _ => value.as_i64().unwrap_or(0),
        };
        if rule.get("type").is_none() && address(value).is_none() {
            return Err(format!(
                "`{name}` must be an address below 0x1000000: an integer, or hex with 0x, $ or h ({value} is none)"
            )
            .into());
        }
        if let Some(allowed) = rule["enum"].as_array() {
            if !allowed.contains(value) {
                return Err(format!("`{name}` must be one of {}", rule["enum"]).into());
            }
        }
        for (key, too, says) in [
            ("minimum", -1, "at least"),
            ("minLength", -1, "at least of length"),
            ("minItems", -1, "at least of length"),
            ("maximum", 1, "at most"),
            ("maxLength", 1, "at most of length"),
            ("maxItems", 1, "at most of length"),
        ] {
            let limit = rule[key].as_i64();
            if limit.is_some_and(|limit| size.cmp(&limit) as i64 == too) {
                let message = format!("`{name}` must be {says} {}", rule[key]);
                let over = name == "frames" && key == "maximum";
                return Err(fail(
                    if over {
                        "limit_exceeded"
                    } else {
                        "bad_argument"
                    },
                    message,
                ));
            }
        }
    }
    Ok(())
}

/// An address as ARCL v0.6 writes it (12.4): an integer, or hex with `0x`,
/// `0X` or `$` before it or `h` or `H` after it. A string with none of these
/// is no address, neither decimal nor hex.
fn address(value: &Value) -> Option<u32> {
    value32(value).filter(|at| *at < 0x100_0000)
}

/// A value of 32 bits: an integer, or hex as an address is written.
fn value32(value: &Value) -> Option<u32> {
    match value {
        Value::String(text) => {
            let digits = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"));
            let digits = digits.or_else(|| text.strip_prefix('$'));
            let digits = digits.or_else(|| text.strip_suffix(['h', 'H']))?;
            let plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
            u32::from_str_radix(digits, 16).ok().filter(|_| plain)
        }
        value => u32::try_from(value.as_u64()?).ok(),
    }
}

fn hex(value: impl Into<u32>) -> Value {
    format!("0x{:x}", value.into()).into()
}

/// What the person who started the server said.
struct Rules {
    layers: Vec<String>,
    write: bool,
    out: Option<PathBuf>,
    /// Where named states are kept: `--state-dir`, or a folder in `--out`.
    states: Option<PathBuf>,
    call: Duration,
}

/// What comes in, and what goes out.
struct Server {
    rules: Rules,
    tools: Vec<Tool>,
    coming: Receiver<Result<Value, &'static str>>,
    /// Came while the machine was busy.
    kept: VecDeque<Result<Value, &'static str>>,
    saved: u64,
    /// The request that is being done, and when it must be over.
    request: Value,
    until: Instant,
    /// Somebody wants it to be over now.
    stopped: Option<&'static str>,
    /// Pictures that go with the answer.
    pictures: Vec<String>,
}

/// Reads lines until there are no more. One that is too long is thrown away.
fn read(mut input: impl BufRead, mut take: impl FnMut(Result<Value, &'static str>) -> bool) {
    loop {
        let mut line = Vec::new();
        match input.by_ref().take(LINE).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let mut said = serde_json::from_slice(&line).map_err(|_| "this is no JSON");
        if line.len() as u64 == LINE && !line.ends_with(b"\n") {
            said = Err("the line is longer than 1 MiB");
            while !line.ends_with(b"\n") {
                line.clear();
                match input.by_ref().take(LINE).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        } else if line.trim_ascii().is_empty() {
            continue;
        }
        if !take(said) {
            return;
        }
    }
}

/// A name that Windows keeps for a device, whatever follows it.
fn is_device(stem: &str) -> bool {
    let stem = stem.to_ascii_lowercase();
    ["con", "prn", "aux", "nul"].contains(&&*stem)
        || (stem.len() == 4
            && stem
                .get(..3)
                .is_some_and(|name| ["com", "lpt"].contains(&name))
            && stem.as_bytes()[3].is_ascii_digit())
}

fn say(message: &Value) {
    write_out(&format!("{message}\n"));
}

fn say_error(id: &Value, code: i32, message: &str) {
    say(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
}

/// What to do after a line.
enum Next {
    GoOn,
    /// Make the machine anew and answer the request then.
    Reset,
}

impl Server {
    /// Whether the call that is being done has to be over, and why.
    fn over(&mut self) -> Option<&'static str> {
        while self.kept.len() < WAITING {
            let line = match self.coming.try_recv() {
                Ok(line) => line,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // Nobody is there who could stop it later.
                    self.stopped = self.stopped.or(Some("closed"));
                    break;
                }
            };
            if let Ok(message) = &line {
                let params = &message["params"];
                if message["method"] == "notifications/cancelled"
                    && params["requestId"] == self.request
                {
                    self.stopped = Some("cancelled");
                    continue;
                }
                if message["method"] == "tools/call" && params["name"] == "arcl_pause" {
                    self.stopped = self.stopped.or(Some("paused"));
                }
            }
            self.kept.push_back(line);
        }
        let late = Instant::now() >= self.until;
        self.stopped.or(late.then_some("time_limit"))
    }

    fn offers(&self, tool: &Tool) -> bool {
        (tool.layer == "control" || self.rules.layers.contains(&tool.layer))
            && (!tool.writes || self.rules.write)
    }

    /// Save a new file in the folder of `--out`.
    fn out_file(&self, name: &str) -> Result<PathBuf, Failure> {
        let Some(folder) = &self.rules.out else {
            return Err(fail(
                "path_denied",
                "`path` needs a server that was started with --out FOLDER",
            ));
        };
        let letters = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
        let stem = name.split('.').next().unwrap_or_default();
        let plain = name.len() <= 100 && !stem.is_empty() && !name.ends_with('.');
        if !plain || !name.bytes().all(letters) || is_device(stem) {
            return Err(fail(
                "path_denied",
                "`path` takes the name of a file, of letters, digits, `.`, `_` and `-`, with no folder",
            ));
        }
        Ok(folder.join(name))
    }

    /// The file of a named state (12.9).
    fn slot_file(&self, slot: &str) -> Result<PathBuf, Failure> {
        let letters = |byte: u8| byte.is_ascii_alphanumeric() || b"_-".contains(&byte);
        if !(1..=64).contains(&slot.len()) || !slot.bytes().all(letters) || is_device(slot) {
            return Err(fail(
                "bad_argument",
                "`slot` takes a name of 1 to 64 letters, digits, `_` and `-`",
            ));
        }
        let Some(folder) = &self.rules.states else {
            return Err(fail(
                "path_denied",
                "`slot` needs a server that was started with --state-dir FOLDER or --out FOLDER",
            ));
        };
        Ok(folder.join(format!("{slot}.state")))
    }

    fn room(&self, bytes: &[u8]) -> Result<(), Failure> {
        if self.saved + bytes.len() as u64 > SAVED {
            return Err(fail(
                "limit_exceeded",
                "this server has saved 256 MiB, and saves no more",
            ));
        }
        Ok(())
    }

    fn save(&mut self, name: &str, bytes: &[u8]) -> Result<(), Failure> {
        let path = self.out_file(name)?;
        self.room(bytes)?;
        let file = File::create_new(path);
        let mut file = file.map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => {
                fail("path_denied", "a file of that name is there already")
            }
            _ => fail("internal", "the file could not be made"),
        })?;
        self.saved += bytes.len() as u64;
        let written = file.write_all(bytes);
        written.map_err(|_| fail("internal", "the file could not be written to its end"))
    }

    /// Keep a state under its name, in place of what had that name.
    fn save_slot(&mut self, slot: &str, bytes: &[u8]) -> Result<PathBuf, Failure> {
        let path = self.slot_file(slot)?;
        let folder = path.parent().map(PathBuf::from).unwrap_or_default();
        std::fs::create_dir_all(&folder)
            .map_err(|_| fail("internal", "the folder of the states could not be made"))?;
        self.room(bytes)?;
        self.saved += bytes.len() as u64;
        let part = folder.join(format!(".{slot}.part"));
        let written = std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&part);
            return Err(fail("internal", "the state file could not be written"));
        }
        Ok(path)
    }

    fn load_file(&self, path: &std::path::Path) -> Result<Vec<u8>, Failure> {
        const LARGEST_STATE: u64 = 64 << 20;
        if !std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) {
            return Err(fail("not_found", "the state file is not there"));
        }
        let file =
            File::open(path).map_err(|_| fail("internal", "the state file could not be opened"))?;
        let mut bytes = Vec::new();
        file.take(LARGEST_STATE)
            .read_to_end(&mut bytes)
            .map_err(|_| fail("internal", "the state file could not be read"))?;
        Ok(bytes)
    }

    /// Answer one line.
    fn answer(&mut self, on: &mut Machine, line: Result<Value, &'static str>) -> Next {
        let message = match line {
            Ok(message) => message,
            Err(error) => {
                say_error(&Value::Null, -32700, error);
                return Next::GoOn;
            }
        };
        let (id, params) = (message["id"].clone(), &message["params"]);
        let has_id = id.is_string() || id.is_number();
        let Some(method) = message["method"].as_str() else {
            // An answer to something that was never asked, or nothing known.
            if message.get("result").is_none() && message.get("error").is_none() {
                say_error(&id, -32600, "this is no request");
            }
            return Next::GoOn;
        };
        if !has_id {
            return Next::GoOn;
        }
        let result = match method {
            "initialize" => {
                let wanted = params["protocolVersion"].as_str().unwrap_or_default();
                let known = VERSIONS.iter().find(|version| **version == wanted);
                json!({
                    "protocolVersion": known.unwrap_or(&VERSIONS[0]),
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "xnr", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": "ARCL server for one X68000 program (machine: x68k). Observe, think, act: the machine stands still until arcl_run or another tool that says so advances it. The same start and the same calls give the same frames, unless arcl_resume is used or the program asks for the date.",
                })
            }
            "ping" => json!({}),
            "tools/list" => {
                let offered = self.tools.iter().filter(|tool| self.offers(tool));
                json!({"tools": offered.map(|tool| &tool.shown).collect::<Vec<_>>()})
            }
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default().to_string();
                let arguments = match &params["arguments"] {
                    Value::Null => Body::new(),
                    Value::Object(arguments) => arguments.clone(),
                    _ => {
                        say_error(&id, -32602, "the arguments are no object");
                        return Next::GoOn;
                    }
                };
                let tool = self.tools.iter().find(|tool| tool.name == name);
                let Some(tool) = tool.filter(|tool| self.offers(tool)) else {
                    say_error(&id, -32602, "there is no such tool");
                    return Next::GoOn;
                };
                if let Err(message) = types(&tool.shown["inputSchema"], &arguments) {
                    say_error(&id, -32602, &message);
                    return Next::GoOn;
                }
                self.request = id;
                self.until = Instant::now() + self.rules.call;
                self.stopped = None;
                let done = on.call(self, &name, &arguments);
                if name == "arcl_reset" && done.is_ok() {
                    return Next::Reset;
                }
                self.reply(on, done);
                return Next::GoOn;
            }
            _ => {
                say_error(&id, -32601, "there is no such method");
                return Next::GoOn;
            }
        };
        say(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
        Next::GoOn
    }

    fn reply(&mut self, on: &Machine, done: Done) {
        let pictures = std::mem::take(&mut self.pictures);
        // Nobody waits for the answer of a request that was taken back.
        if self.stopped == Some("cancelled") {
            return;
        }
        let failed = done.is_err();
        let mut body = match done {
            Ok(body) => body,
            Err(failure) => {
                let mut body = failure.done.unwrap_or_default();
                let error = json!({"code": failure.code, "message": failure.message});
                body.insert("error".to_string(), error);
                body
            }
        };
        on.stamp(&mut body);
        let body = Value::Object(body);
        let mut content = vec![json!({"type": "text", "text": body.to_string()})];
        content.extend(
            pictures
                .into_iter()
                .map(|data| json!({"type": "image", "data": data, "mimeType": "image/png"})),
        );
        let mut result = json!({"content": content, "structuredContent": body});
        if failed {
            result["isError"] = true.into();
        }
        say(&json!({"jsonrpc": "2.0", "id": self.request, "result": result}));
    }
}

/// The program that runs, from its start to a reset.
struct Machine<'a> {
    running: Running<'a>,
    /// The line that started it.
    line: &'a str,
    /// The machine's frames before it.
    base: u64,
    control: Control,
    end: Option<ScriptEnd>,
    /// Set while it goes on by itself.
    pace: Option<Pace>,
    held: keys::Held,
    /// The breakpoints: their id, their kind (exec, write, read or access) and
    /// what the machine looks for.
    stops: Vec<(u64, &'static str, Stop)>,
    last_stop: u64,
    /// The hit that stopped free running (ARCL v0.6 12.3), told by
    /// `arcl_status` and `arcl_pause` until the machine goes on again.
    stopped_by: Option<Value>,
    recent: Rc<RefCell<Recent>>,
    ear: Option<(Synth, Vec<[i16; 2]>)>,
}

/// How far a run went.
struct Went {
    frames: u64,
    /// As XNR has it: frames, text_match, breakpoint, ended, time_limit,
    /// paused, cancelled or closed.
    reason: &'static str,
    more: Body,
}

/// `stop_reason` as ARCL v0.6 has it (12.3), and what XNR says more of a
/// stop that nobody asked for.
fn stop_reason(reason: &'static str) -> (&'static str, Option<&'static str>) {
    match reason {
        "frames" | "text_match" | "breakpoint" | "step" => (reason, None),
        "steps" => ("step", None),
        other => ("stopped", Some(other)),
    }
}

impl Went {
    /// `frames_used`, `stop_reason` and what else the run found.
    fn said(self) -> Body {
        let mut said = self.more;
        said.insert("frames_used".to_string(), self.frames.into());
        let (reason, cause) = stop_reason(self.reason);
        said.insert("stop_reason".to_string(), reason.into());
        if let Some(cause) = cause {
            said.insert("stop_cause".to_string(), cause.into());
        }
        said
    }
}

impl<'a> Machine<'a> {
    fn new(running: Running<'a>, line: &'a str, recent: Rc<RefCell<Recent>>) -> Self {
        Self {
            base: running.frames(),
            running,
            line,
            control: Control::default(),
            end: None,
            pace: None,
            held: keys::Held::default(),
            stops: Vec::new(),
            last_stop: 0,
            stopped_by: None,
            recent,
            ear: None,
        }
    }

    fn frame(&self) -> u64 {
        self.running.frames() - self.base
    }

    /// `running` while it goes on by itself, and `paused` else, also when the
    /// program is over: `ended` says that.
    fn state(&self) -> &'static str {
        match (&self.end, &self.pace) {
            (None, Some(_)) => "running",
            _ => "paused",
        }
    }

    /// What every answer has (12.2).
    fn stamp(&self, body: &mut Body) {
        body.insert("machine".to_string(), "x68k".into());
        body.insert("frame".to_string(), self.frame().into());
        body.insert("state".to_string(), self.state().into());
        body.insert("running".to_string(), (self.state() == "running").into());
        if let Some(end) = &self.end {
            body.insert("ended".to_string(), true.into());
            body.insert("end".to_string(), why(end).into());
            if let ScriptEnd::Exited(code) = end {
                body.insert("exit_code".to_string(), (*code).into());
            }
        }
    }

    /// One frame of a machine that goes on by itself. ARCL v0.6 12.3: a
    /// breakpoint or watchpoint hit while free running stops the machine
    /// like a debugger, and `arcl_status` and `arcl_pause` say what it hit.
    fn go_on(&mut self) {
        let hit = if self.stops.is_empty() {
            self.running.frame(&self.control).map(|()| None)
        } else {
            let stops: Vec<_> = self.stops.iter().map(|(.., stop)| stop.clone()).collect();
            self.running.frame_until(&stops, &self.control)
        };
        match hit {
            Err(end) => {
                self.end = Some(end);
                self.pace = None;
            }
            Ok(Some(hit)) => {
                let said = self.hit(&hit);
                self.stopped_by = Some(said);
                self.pace = None;
                return;
            }
            Ok(None) => {}
        }
        let elapsed = self.running.elapsed();
        if let Some(pace) = &mut self.pace {
            thread::sleep(pace.wait(Instant::now(), elapsed));
        }
    }

    fn run(&mut self, server: &mut Server, frames: u64, text: Option<&str>, stops: bool) -> Went {
        self.pace = None;
        self.stopped_by = None;
        let from = self.frame();
        let mut more = Body::new();
        // Only what comes after the call is looked for (12.3): a line with
        // the text counts when there are more of it than there were.
        let before = text.map(|text| lines_with(&self.running.text(), text));
        let reason = loop {
            if self.end.is_some() {
                break "ended";
            }
            if self.frame() - from >= frames {
                break "frames";
            }
            if let Some(reason) = server.over() {
                break reason;
            }
            let hit = if stops && !self.stops.is_empty() {
                let stops: Vec<_> = self.stops.iter().map(|(.., stop)| stop.clone()).collect();
                self.running.frame_until(&stops, &self.control)
            } else {
                self.running.frame(&self.control).map(|()| None)
            };
            self.hear();
            match hit {
                Err(end) => self.end = Some(end),
                Ok(Some(hit)) => {
                    more.insert("break".to_string(), self.hit(&hit));
                    break "breakpoint";
                }
                Ok(None) => {}
            }
            let (Some(text), Some(before)) = (text, &before) else {
                continue;
            };
            let now = lines_with(&self.running.text(), text);
            let new = now
                .into_iter()
                .find(|(line, count)| *count > before.get(line).copied().unwrap_or(0));
            if let Some((line, _)) = new {
                more.insert("matched_line".to_string(), line.into());
                break "text_match";
            }
        };
        Went {
            frames: self.frame() - from,
            reason,
            more,
        }
    }

    /// What a breakpoint saw, as ARCL v0.6 has it (12.10).
    fn hit(&mut self, hit: &Hit) -> Value {
        let (id, kind, stop) = self.stops[hit.stop].clone();
        let pc = hit.pc;
        let (kind, address, size, value, is_write, description) = match (&stop, hit.change, hit.access) {
            (Stop::Access { .. }, _, Some(access)) => {
                let (at, size, value) = (access.address, access.size, access.value);
                let digits = usize::from(size) * 2;
                let bytes = if size == 1 { "byte" } else { "bytes" };
                let (what, to) = if access.is_write {
                    ("write", "to")
                } else {
                    ("read", "from")
                };
                (
                    kind,
                    at,
                    u32::from(size),
                    Some(value),
                    access.is_write,
                    format!(
                        "{what} of 0x{value:0digits$x} ({size} {bytes}) {to} 0x{at:06x} by the instruction at 0x{pc:06x}"
                    ),
                )
            }
            (Stop::Change(..), Some((at, was, is)), _) => (
                "write",
                at,
                1,
                Some(u32::from(is)),
                true,
                format!(
                    "write of 0x{is:02x} (1 byte, was 0x{was:02x}) to 0x{at:06x} by the instruction at 0x{pc:06x}"
                ),
            ),
            _ => {
                let opcode = self.running.read(pc, 2).ok();
                let opcode = opcode.map(|bytes| u32::from(bytes[0]) << 8 | u32::from(bytes[1]));
                (
                    kind,
                    pc,
                    2,
                    opcode,
                    false,
                    format!("the instruction at 0x{pc:06x} is about to run"),
                )
            }
        };
        let mut said = json!({
            "id": id, "type": kind, "pc": hex(pc), "address": hex(address), "size": size,
            "value": value.map(hex), "is_write": is_write, "description": description,
        });
        if let (Stop::Change(..), Some((_, was, _))) = (&stop, hit.change) {
            said["before"] = hex(was);
        }
        said
    }

    fn hear(&mut self) {
        if let Some((synth, samples)) = &mut self.ear {
            synth.play(&self.running.sound(), self.running.elapsed(), samples);
        }
    }

    /// An action on a program that is over does nothing, which nobody expects.
    fn alive(&self) -> Result<(), Failure> {
        match &self.end {
            None => Ok(()),
            Some(end) => Err(fail(
                "ended",
                format!(
                    "the program is over ({}); arcl_reset starts it again",
                    why(end)
                ),
            )),
        }
    }

    fn call(&mut self, server: &mut Server, name: &str, arguments: &Body) -> Done {
        let Some(tool) = server.tools.iter().find(|tool| tool.name == name) else {
            return Err("there is no such tool".into());
        };
        check(&tool.shown["inputSchema"], arguments)?;
        let number = |name: &str| arguments.get(name).and_then(Value::as_u64);
        let word = |name: &str| arguments.get(name).and_then(Value::as_str);
        let place = |name: &str| arguments.get(name).and_then(address);
        match name {
            "arcl_status" => {
                let mut said = self.status(server);
                if let Some(hit) = &self.stopped_by {
                    said.insert("break".to_string(), hit.clone());
                }
                Ok(said)
            }
            "arcl_pause" => {
                self.pace = None;
                let mut said = Body::new();
                if let Some(hit) = &self.stopped_by {
                    said.insert("stop_reason".to_string(), "breakpoint".into());
                    said.insert("break".to_string(), hit.clone());
                }
                Ok(said)
            }
            "arcl_resume" => {
                self.alive()?;
                self.stopped_by = None;
                self.pace.get_or_insert_with(Pace::new);
                Ok(Body::new())
            }
            "arcl_reset" => Ok(Body::new()),
            "arcl_save_state" => {
                self.alive()?;
                let file = state_file(word("slot"), word("path"))?;
                let bytes = self
                    .running
                    .save()
                    .map_err(|error| fail("busy", error.to_string()))?;
                let mut said = Body::new();
                match file {
                    StateFile::Slot(slot) => {
                        let path = server.save_slot(slot, &bytes)?;
                        said.insert("slot".to_string(), slot.into());
                        said.insert("path".to_string(), path.display().to_string().into());
                    }
                    StateFile::Path(name) => {
                        server.save(name, &bytes)?;
                        said.insert("path".to_string(), name.into());
                    }
                }
                said.insert("bytes".to_string(), bytes.len().into());
                Ok(said)
            }
            "arcl_load_state" => {
                self.alive()?;
                let file = state_file(word("slot"), word("path"))?;
                let mut said = Body::new();
                let path = match file {
                    StateFile::Slot(slot) => {
                        said.insert("slot".to_string(), slot.into());
                        server.slot_file(slot)?
                    }
                    StateFile::Path(name) => server.out_file(name)?,
                };
                let bytes = server.load_file(&path)?;
                let shown = match file {
                    StateFile::Slot(_) => path.display().to_string(),
                    StateFile::Path(name) => name.to_string(),
                };
                said.insert("path".to_string(), shown.into());
                said.insert("bytes".to_string(), bytes.len().into());
                match self.running.load_held(&bytes, &self.control) {
                    Ok(()) => {
                        // A state has no picture, but all that one is made of.
                        self.running.renew_screen();
                        self.held = keys::Held::of(self.running.held());
                        self.pace = None;
                        Ok(said)
                    }
                    Err(error) => {
                        let message = error.to_string();
                        if error == StateError::Lost {
                            self.end = Some(ScriptEnd::Exited(1));
                        }
                        Err(fail("bad_argument", message))
                    }
                }
            }
            "arcl_run" => {
                self.alive()?;
                let (text, stops) = (word("text_match"), arguments.get("until_break"));
                let stops = stops == Some(&Value::Bool(true));
                for (wanted, layer) in [(text.is_some(), "l1"), (stops, "l2")] {
                    if wanted && !server.rules.layers.iter().any(|known| known == layer) {
                        return Err(fail(
                            "layer_disabled",
                            format!("this server has no {layer}"),
                        ));
                    }
                }
                let went = self.run(server, number("frames").unwrap_or(1), text, stops);
                Ok(went.said())
            }
            "arcl_screenshot" => self.screenshot(server, arguments),
            "arcl_key" => self.key(server, word("key").unwrap_or_default(), arguments),
            "arcl_type" => {
                let text = word("text").unwrap_or_default();
                self.type_text(server, text, number("frames").unwrap_or(2))
            }
            "arcl_joypad" => self.joypad(server, word("button").unwrap_or_default(), arguments),
            "arcl_mouse" => self.mouse(server, arguments),
            "arcl_clear_input" => {
                self.alive()?;
                let held = std::mem::take(&mut self.held);
                let mut numbers: Vec<_> = held.keys.into_values().collect();
                numbers.sort_unstable();
                numbers.dedup();
                for number in numbers {
                    self.running.act(InputEvent::Key(number | 0x80));
                }
                self.running.act(InputEvent::Joystick(0, 0));
                self.running.act(InputEvent::Joystick(1, 0));
                self.running.act(InputEvent::Buttons(0));
                Ok(body(json!({"cleared": true})))
            }
            "arcl_input_state" => Ok(self.input_state()),
            "arcl_input_macro" => self.steps(server, &arguments["steps"]),
            "arcl_audio_record" => self.record(server, number("frames").unwrap_or(1), word("path")),
            "arcl_console_read" => {
                let lines = self.running.text();
                Ok(body(json!({
                    "lines": lines, "rows": lines.len(), "text": lines.join("\n"),
                })))
            }
            "arcl_registers" => Ok(self.registers()),
            "arcl_write_registers" => {
                self.alive()?;
                let mut wanted = Vec::new();
                for (name, value) in arguments {
                    let wide = if name == "sr" { 0xFFFF } else { u32::MAX };
                    let number = value32(value).filter(|number| *number <= wide);
                    let number = number.ok_or_else(|| {
                        format!("`{name}` must be an integer or hex with 0x, $ or h, at most 0x{wide:x}")
                    })?;
                    let order = match name.as_str() {
                        "sr" => 0,
                        "pc" => 2,
                        _ => 1,
                    };
                    wanted.push((order, name.clone(), number));
                }
                if wanted.is_empty() {
                    return Err("give at least one register".into());
                }
                wanted.sort();
                for (_, name, number) in &wanted {
                    self.running.set_register(name, *number);
                }
                let mut said = self.registers();
                let names: Vec<_> = wanted.into_iter().map(|(_, name, _)| name).collect();
                said.insert("written".to_string(), names.into());
                Ok(said)
            }
            "arcl_stack" => {
                let sp = self.running.regs().a[7] & 0x00FF_FFFF;
                let mut words = Vec::new();
                for index in 0..number("count").unwrap_or(16) as u32 {
                    let at = sp + index * 4;
                    let Ok(bytes) = self.running.read(at, 4) else {
                        break;
                    };
                    let value = bytes
                        .iter()
                        .fold(0, |all, byte| all << 8 | u32::from(*byte));
                    words.push(json!({"address": hex(at), "value": hex(value)}));
                }
                Ok(body(json!({"sp": hex(sp), "words": words})))
            }
            "arcl_read_mem" => {
                let (from, length) = (place("address").unwrap_or(0), number("length"));
                let bytes = self.running.read(from, length.unwrap_or(16) as u32);
                let bytes = bytes.map_err(cannot_reach)?;
                let data: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                Ok(body(json!({
                    "address": hex(from), "length": bytes.len(), "data": data,
                })))
            }
            "arcl_write_mem" => {
                self.alive()?;
                let from = place("address").unwrap_or(0);
                let bytes = from_hex(word("data").unwrap_or_default())
                    .ok_or("`data` must be pairs of hex digits")?;
                self.running.write(from, &bytes).map_err(cannot_reach)?;
                Ok(body(json!({"address": hex(from), "length": bytes.len()})))
            }
            "arcl_breakpoint" => {
                let id = number("id").or(number("bp_id"));
                self.breakpoint(
                    word("action").unwrap_or_default(),
                    word("type").unwrap_or("exec"),
                    place("address"),
                    number("length"),
                    id,
                )
            }
            "arcl_step" => {
                self.alive()?;
                self.pace = None;
                self.stopped_by = None;
                let (from, count) = (self.frame(), number("count").unwrap_or(1));
                let (mut steps, mut reason) = (0, "step");
                while steps < count {
                    if steps % 1024 == 1023 {
                        if let Some(why) = server.over() {
                            reason = why;
                            break;
                        }
                    }
                    steps += 1;
                    if let Err(end) = self.running.step(&self.control) {
                        self.end = Some(end);
                        reason = "ended";
                        break;
                    }
                }
                let mut said = self.registers();
                said.insert("steps".to_string(), steps.into());
                let went = Went {
                    frames: self.frame() - from,
                    reason,
                    more: Body::new(),
                };
                said.extend(went.said());
                Ok(said)
            }
            "x68k_layout" => self.layout(word("structure").unwrap_or_default(), place("address")),
            "x68k_calls" => {
                let recent = self.recent.borrow();
                let (oldest, newest) = recent.range();
                let count = number("count").unwrap_or(50);
                let unanswered = arguments.get("unanswered") == Some(&Value::Bool(true));
                let lines = match number("from") {
                    Some(from) => recent.lines(from, count as usize, unanswered),
                    None => {
                        let all = recent.lines(0, usize::MAX, unanswered);
                        all[all.len().saturating_sub(count as usize)..].to_vec()
                    }
                };
                let lines = lines.iter().map(|line| serde_json::from_str(line));
                let lines: Vec<Value> = lines.filter_map(Result::ok).collect();
                Ok(body(
                    json!({"oldest": oldest, "newest": newest, "calls": lines}),
                ))
            }
            "x68k_coverage" => {
                let counts = self.recent.borrow().counts().into_iter();
                let counts = counts.map(|call| {
                    json!({
                        "family": call.family, "id": call.id, "name": call.name,
                        "answer": call.answer, "count": call.count,
                    })
                });
                Ok(body(json!({"calls": counts.collect::<Vec<_>>()})))
            }
            _ => Err(fail("unsupported", "there is no such tool")),
        }
    }

    fn status(&mut self, server: &Server) -> Body {
        let picture = self.running.picture();
        let (width, height) = picture.map_or((0, 0), |picture| (picture.width, picture.height));
        let mut layers = vec!["control".to_string()];
        layers.extend(server.rules.layers.iter().cloned());
        body(json!({
            "arcl_spec": ARCL_SPEC,
            "server": {"name": "xnr", "version": env!("CARGO_PKG_VERSION")},
            "fps": self.running.fps(),
            "screen": {"width": width, "height": height},
            "features": ["exact_break", "named_states", "audio"],
            "program": self.line,
            "elapsed_cycles": self.running.elapsed(),
            "clock_hz": u64::from(self.running.clock_mhz()) * 1_000_000,
            "ram_bytes": self.running.ram_len(),
            "width": width,
            "height": height,
            "layers": layers,
            "writes_allowed": server.rules.write,
            "files_allowed": server.rules.out.is_some(),
            "states_folder": server.rules.states.as_ref().map(|folder| folder.display().to_string()),
            "call_seconds": server.rules.call.as_secs(),
        }))
    }

    fn registers(&self) -> Body {
        let regs = self.running.regs();
        let mut said = Body::new();
        said.insert("pc".to_string(), hex(self.running.pc()));
        said.insert("sr".to_string(), hex(regs.sr));
        said.insert("usp".to_string(), hex(self.running.usp()));
        for (letter, values) in [("d", regs.d), ("a", regs.a)] {
            for (index, value) in values.into_iter().enumerate() {
                said.insert(format!("{letter}{index}"), hex(value));
            }
        }
        said
    }

    /// Press, go on by exactly `frames`, and let go (12.5): the next call sees
    /// it let go, and nothing more has run.
    fn tap(&mut self, server: &mut Server, frames: u64, act: impl Fn(&mut Self, bool)) -> Body {
        act(self, true);
        let went = self.run(server, frames, None, false);
        act(self, false);
        went.said()
    }

    fn hold_key(&mut self, name: &str, number: u8, down: bool) {
        let was = self.held.is_down(number);
        if down {
            self.held.keys.insert(name.to_string(), number);
        } else {
            self.held.keys.remove(name);
        }
        let is = self.held.is_down(number);
        if was != is {
            let up = if is { 0 } else { 0x80 };
            self.running.act(InputEvent::Key(number | up));
        }
    }

    fn key(&mut self, server: &mut Server, name: &str, arguments: &Body) -> Done {
        self.alive()?;
        let (name, number) = keys::canonical(name)
            .ok_or_else(|| fail("unknown_key", format!("there is no key `{name}`")))?;
        let mut said = Body::new();
        match arguments["action"].as_str() {
            Some("press") => self.hold_key(&name, number, true),
            Some("release") => self.hold_key(&name, number, false),
            _ => {
                if self.held.is_down(number) {
                    return Err(format!("`{name}` is held already").into());
                }
                let frames = arguments.get("frames").and_then(Value::as_u64);
                said = self.tap(server, frames.unwrap_or(1), |on, down| {
                    on.hold_key(&name, number, down);
                });
            }
        }
        said.insert("key".to_string(), name.into());
        said.insert("action".to_string(), arguments["action"].clone());
        Ok(said)
    }

    /// Each character held for `frames` and let go for one frame, so that two
    /// of the same key are two.
    fn type_text(&mut self, server: &mut Server, text: &str, frames: u64) -> Done {
        self.alive()?;
        let mut strokes = Vec::new();
        for char in text.chars() {
            let stroke = keys::typed(char);
            strokes.push(
                stroke
                    .ok_or_else(|| fail("unknown_key", format!("there is no key for `{char}`")))?,
            );
        }
        if !self.held.keys.is_empty() {
            return Err("a key is held; arcl_clear_input lets go of it".into());
        }
        let total = strokes.len() as u64;
        let (mut typed, mut used) = (0u64, 0);
        for (number, shift) in strokes {
            let held = self.tap(server, frames, |on, down| {
                // SHIFT goes down first and comes up last.
                let mut both = [("shift", 0x70), ("character", number)];
                if !down {
                    both.reverse();
                }
                for (name, number) in both {
                    if name != "shift" || shift {
                        on.hold_key(name, number, down);
                    }
                }
            });
            used += held["frames_used"].as_u64().unwrap_or(0);
            let said = if held["stop_reason"] == "frames" {
                let rest = self.run(server, 1, None, false).said();
                used += rest["frames_used"].as_u64().unwrap_or(0);
                rest
            } else {
                held
            };
            typed += 1;
            if said["stop_reason"] == "frames" {
                continue;
            }
            let mut done = body(json!({
                "typed": typed, "dropped": total - typed, "frames_used": used,
                "stop_reason": said["stop_reason"],
            }));
            if let Some(cause) = said.get("stop_cause") {
                done.insert("stop_cause".to_string(), cause.clone());
            }
            // RETURN may well end the program.
            if typed == total {
                return Ok(done);
            }
            let cause = said
                .get("stop_cause")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let code = if cause == "ended" { "ended" } else { "busy" };
            return Err(Failure {
                code,
                message: format!("stopped ({cause}) after {typed} characters"),
                done: Some(done),
            });
        }
        Ok(body(json!({
            "typed": typed, "dropped": 0, "frames_used": used, "stop_reason": "frames",
        })))
    }

    fn joypad(&mut self, server: &mut Server, button: &str, arguments: &Body) -> Done {
        self.alive()?;
        let port = arguments.get("port").and_then(Value::as_u64).unwrap_or(0) as usize;
        let button = button.to_ascii_lowercase();
        let bit = keys::PAD.iter().find(|(name, _)| *name == button);
        let bit = bit
            .ok_or_else(|| fail("unknown_key", format!("there is no button `{button}`")))?
            .1;
        let hold = |on: &mut Self, down: bool| {
            let pad = &mut on.held.pads[port];
            *pad = if down { *pad | bit } else { *pad & !bit };
            let held = InputEvent::Joystick(port, *pad);
            on.running.act(held);
        };
        let mut said = Body::new();
        match arguments["action"].as_str() {
            Some("press") => hold(self, true),
            Some("release") => hold(self, false),
            _ => {
                if self.held.pads[port] & bit != 0 {
                    return Err(format!("`{button}` is held already").into());
                }
                let frames = arguments.get("frames").and_then(Value::as_u64);
                said = self.tap(server, frames.unwrap_or(1), hold);
            }
        }
        said.insert("port".to_string(), port.into());
        said.insert("button".to_string(), button.into());
        said.insert("action".to_string(), arguments["action"].clone());
        Ok(said)
    }

    fn mouse(&mut self, server: &mut Server, arguments: &Body) -> Done {
        self.alive()?;
        let action = arguments["action"].as_str().unwrap_or_default();
        let button = arguments.get("button").and_then(Value::as_str);
        let button = button.map(str::to_ascii_lowercase);
        let dots = ["dx", "dy"].map(|name| arguments.get(name).and_then(Value::as_i64));
        if action == "move" {
            if button.is_some() || dots == [None, None] {
                return Err("move takes `dx` and `dy`".into());
            }
            if arguments.contains_key("frames") {
                return Err("move does not advance the machine and takes no `frames`".into());
            }
            let [dx, dy] = dots.map(|dots| dots.unwrap_or(0) as i32);
            self.running.act(InputEvent::Move(dx, dy));
            return Ok(body(json!({"action": "move", "dx": dx, "dy": dy})));
        }
        if dots != [None, None] {
            return Err("only move takes `dx` and `dy`".into());
        }
        let found = keys::BUTTONS
            .iter()
            .find(|(name, _)| Some(*name) == button.as_deref());
        let (name, bit) = *found.ok_or("press, release and tap take `button`: left or right")?;
        let hold = |on: &mut Self, down: bool| {
            if down {
                on.held.buttons |= bit;
            } else {
                on.held.buttons &= !bit;
            }
            on.running.act(InputEvent::Buttons(on.held.buttons));
        };
        let mut said = Body::new();
        match action {
            "press" => hold(self, true),
            "release" => hold(self, false),
            _ => {
                if self.held.buttons & bit != 0 {
                    return Err(format!("`{name}` is held already").into());
                }
                let frames = arguments.get("frames").and_then(Value::as_u64);
                said = self.tap(server, frames.unwrap_or(1), hold);
            }
        }
        said.insert("action".to_string(), action.into());
        said.insert("button".to_string(), name.into());
        Ok(said)
    }

    fn input_state(&self) -> Body {
        let keys: Vec<_> = self.held.keys.keys().collect();
        let mut pads = Vec::new();
        for (port, held) in self.held.pads.iter().enumerate() {
            for (name, bit) in keys::PAD {
                if held & bit != 0 {
                    pads.push(json!({"port": port, "button": name}));
                }
            }
        }
        let [left, right] = keys::BUTTONS.map(|(_, bit)| self.held.buttons & bit != 0);
        body(json!({
            "keys": keys, "joypad": pads, "mouse": {"left": left, "right": right},
        }))
    }

    /// A macro (12.7). Every step is looked at before any is done.
    fn steps(&mut self, server: &mut Server, steps: &Value) -> Done {
        const TOOLS: [&str; 8] = [
            "arcl_key",
            "arcl_type",
            "arcl_joypad",
            "arcl_mouse",
            "arcl_clear_input",
            "arcl_run",
            "arcl_screenshot",
            "arcl_console_read",
        ];
        let undone = |index: usize, failure: Failure| {
            let mut failure = failure;
            failure.message = format!("step {index}: {}", failure.message);
            let mut done = body(json!({
                "steps_completed": 0, "frames_used": 0, "results": [], "failed_step": index,
            }));
            done.extend(failure.done.take().unwrap_or_default());
            failure.done = Some(done);
            failure
        };
        let mut wanted = Vec::new();
        let mut frames = 0;
        for (index, step) in steps.as_array().into_iter().flatten().enumerate() {
            let (name, arguments) =
                macro_step(step).map_err(|message| undone(index, message.into()))?;
            if !TOOLS.contains(&&*name) {
                return Err(undone(
                    index,
                    fail(
                        "bad_argument",
                        format!("`{name}` is no tool that a macro has"),
                    ),
                ));
            }
            let tool = server.tools.iter().find(|tool| tool.name == name);
            let tool = tool.filter(|tool| server.offers(tool));
            let tool = tool.ok_or_else(|| {
                undone(
                    index,
                    fail("layer_disabled", "this server does not offer that"),
                )
            })?;
            check(&tool.shown["inputSchema"], &arguments).map_err(|error| undone(index, error))?;
            let each = arguments.get("frames").and_then(Value::as_u64);
            let text = arguments.get("text").and_then(Value::as_str).unwrap_or("");
            frames += match &*name {
                "arcl_run" => each.unwrap_or(1),
                "arcl_type" => text.chars().count() as u64 * (each.unwrap_or(2) + 1),
                "arcl_key" | "arcl_joypad" | "arcl_mouse" if arguments["action"] == "tap" => {
                    each.unwrap_or(1)
                }
                _ => 0,
            };
            wanted.push((name, arguments));
        }
        if wanted.is_empty() {
            return Err(fail("bad_argument", "there are no steps"));
        }
        if frames > MACRO {
            return Err(fail(
                "limit_exceeded",
                format!("the steps have {frames} frames, and {MACRO} are the most"),
            ));
        }
        let from = self.frame();
        let mut results = Vec::new();
        let mut failed = None;
        for (name, arguments) in &wanted {
            let done = self.call(server, name, arguments);
            let stopped = server.stopped;
            match done {
                Ok(mut said) => {
                    self.stamp(&mut said);
                    results.push(Value::Object(said));
                }
                Err(failure) => failed = Some((failure.code, failure.message)),
            }
            let late = Instant::now() >= server.until;
            if results.len() < wanted.len() && failed.is_none() {
                failed = stopped
                    .or(late.then_some("time_limit"))
                    .map(|reason| ("busy", format!("stopped ({reason})")));
            }
            if failed.is_some() {
                break;
            }
        }
        let mut done = body(json!({
            "steps_completed": results.len(),
            "frames_used": self.frame() - from,
            "results": results,
        }));
        match failed {
            None => Ok(done),
            Some((code, message)) => {
                let index = done["steps_completed"].as_u64().unwrap_or(0);
                done.insert("failed_step".to_string(), index.into());
                Err(Failure {
                    code,
                    message: format!("step {index}: {message}"),
                    done: Some(done),
                })
            }
        }
    }

    fn screenshot(&mut self, server: &mut Server, arguments: &Body) -> Done {
        let number = |name: &str| arguments.get(name).and_then(Value::as_u64);
        let number = |name: &str| number(name).map(|value| value.min(1 << 20) as usize);
        let picture = self.running.picture().ok_or("there is no picture")?;
        let (width, height) = (picture.width, picture.height);
        let (x, y) = (number("x").unwrap_or(0), number("y").unwrap_or(0));
        let w = number("w").unwrap_or(width.saturating_sub(x));
        let h = number("h").unwrap_or(height.saturating_sub(y));
        if w == 0 || h == 0 || x + w > width || y + h > height {
            return Err(format!("that is not inside the picture of {width}x{height}").into());
        }
        let scale = number("scale").unwrap_or(1);
        let grid = match arguments.get("grid") {
            Some(Value::Bool(on)) => usize::from(*on) * 8,
            _ => number("grid").unwrap_or(0),
        };
        if grid > 0 && scale < 2 {
            return Err("`grid` needs `scale` of 2 or more".into());
        }
        if w * h * scale * scale > DOTS {
            return Err(
                format!("that is more than {DOTS} dots; cut a part or lower `scale`").into(),
            );
        }
        let dots = enlarged(&picture.pixels, width, (x, y, w, h), scale, grid);
        let image = png::Image {
            width: w * scale,
            height: h * scale,
            dots,
        };
        let file = png::encode(&image);
        let mut said = body(json!({
            "source_width": width, "source_height": height,
            "x": x, "y": y, "w": w, "h": h, "scale": scale,
            "width": image.width, "height": image.height,
        }));
        if let Some(name) = arguments.get("path").and_then(Value::as_str) {
            server.save(name, &file)?;
            said.insert("path".to_string(), name.into());
        }
        if arguments.get("inline") != Some(&Value::Bool(false)) {
            server.pictures.push(result::encode(&file));
        }
        Ok(said)
    }

    fn record(&mut self, server: &mut Server, frames: u64, path: Option<&str>) -> Done {
        self.alive()?;
        if path.is_some() && server.rules.out.is_none() {
            return Err(fail(
                "path_denied",
                "`path` needs a server that was started with --out FOLDER",
            ));
        }
        self.running.listen(true);
        self.ear = Some((Synth::new(self.running.elapsed()), Vec::new()));
        let went = self.run(server, frames, None, false);
        self.running.listen(false);
        let samples = self.ear.take().map(|(_, samples)| samples);
        let samples = samples.unwrap_or_default();
        let halves = samples.iter().flatten().map(|half| i32::from(*half));
        let peak = halves.clone().map(i32::abs).max().unwrap_or(0);
        let squares: f64 = halves.map(|half| f64::from(half) * f64::from(half)).sum();
        let rms = (squares / (samples.len().max(1) * 2) as f64).sqrt();
        let first = samples
            .iter()
            .position(|sample| sample.iter().any(|half| *half != 0));
        let mut said = body(json!({
            "rate": RATE, "samples": samples.len(),
            "seconds": samples.len() as f64 / f64::from(RATE),
            "peak": peak, "rms": rms.round() as u64, "silent": peak < 256,
            "first_sound_sample": first,
        }));
        said.extend(went.said());
        if let Some(name) = path {
            if let Err(mut failure) = server.save(name, &wave(&samples)) {
                failure.done = Some(said);
                return Err(failure);
            }
            said.insert("path".to_string(), name.into());
        }
        Ok(said)
    }

    fn breakpoint(
        &mut self,
        action: &str,
        kind: &str,
        at: Option<u32>,
        length: Option<u64>,
        id: Option<u64>,
    ) -> Done {
        match action {
            "add" => {
                if self.stops.len() == STOPS {
                    return Err(fail(
                        "limit_exceeded",
                        format!("there are {STOPS} already, and no more fit"),
                    ));
                }
                let at = at.ok_or("add takes `address`")?;
                let (kind, stop) = match kind {
                    "write" => {
                        let length = length.unwrap_or(1) as u32;
                        if at + length > self.running.ram_len() {
                            return Err("write breakpoints are for main RAM".into());
                        }
                        ("write", Stop::Change(at, length))
                    }
                    "exec" => {
                        if length.unwrap_or(1) != 1 || at % 2 != 0 {
                            return Err("exec takes the even address of one instruction".into());
                        }
                        ("exec", Stop::At(at))
                    }
                    _ => {
                        let length = length.unwrap_or(1) as u32;
                        if at + length > 0x100_0000 {
                            return Err("the place goes past 0xffffff".into());
                        }
                        let (name, reads, writes) = match kind {
                            "read" => ("read", true, false),
                            _ => ("access", true, true),
                        };
                        let stop = Stop::Access {
                            from: at,
                            length,
                            reads,
                            writes,
                        };
                        (name, stop)
                    }
                };
                self.last_stop += 1;
                self.stops.push((self.last_stop, kind, stop));
                Ok(body(json!({
                    "action": "add", "id": self.last_stop, "type": kind, "address": hex(at),
                    "length": length.unwrap_or(1),
                })))
            }
            "remove" => {
                let id = id.ok_or("remove takes `id`")?;
                let place = self.stops.iter().position(|(known, ..)| *known == id);
                let place =
                    place.ok_or_else(|| fail("not_found", "there is no such breakpoint"))?;
                self.stops.remove(place);
                Ok(body(json!({"action": "remove", "id": id})))
            }
            "clear" => {
                self.stops.clear();
                Ok(body(json!({"action": "clear"})))
            }
            _ => {
                let stops = self.stops.iter().map(|(id, kind, stop)| {
                    let (at, length) = match stop {
                        Stop::At(at) => (*at, 1),
                        Stop::Change(at, length)
                        | Stop::Access {
                            from: at, length, ..
                        } => (*at, *length),
                    };
                    json!({"id": id, "type": kind, "address": hex(at), "length": length})
                });
                Ok(body(
                    json!({"action": "list", "breakpoints": stops.collect::<Vec<_>>()}),
                ))
            }
        }
    }

    fn layout(&mut self, name: &str, at: Option<u32>) -> Done {
        let all = Layouts::builtin().map_err(|_| "the layouts could not be read")?;
        let (layout, moves) = match name {
            "vectors" => (all.vectors, false),
            "oswork" => (all.oswork, false),
            "iocswork" => (all.iocswork, false),
            "memblk" => (all.memblk, true),
            _ => (all.psp, true),
        };
        if moves != at.is_some() {
            return Err(if moves {
                "this structure needs `address`"
            } else {
                "this structure has one place, and takes no `address`"
            }
            .into());
        }
        let base = at.unwrap_or(0);
        let mut fields = Vec::new();
        for field in layout.fields() {
            let at = base + field.offset;
            let mut said = json!({"name": field.name, "address": hex(at), "width": field.width});
            if let Some(width @ 1..=4) = field.width {
                if let Ok(bytes) = self.running.read(at, width) {
                    let value = bytes
                        .iter()
                        .fold(0, |all, byte| all << 8 | u32::from(*byte));
                    said["value"] = hex(value);
                }
            }
            fields.push(said);
        }
        Ok(body(json!({"structure": name, "fields": fields})))
    }
}

/// Where a state goes: a name in the folder of states, or a file in `--out`.
#[derive(Clone, Copy)]
enum StateFile<'a> {
    Slot(&'a str),
    Path(&'a str),
}

fn state_file<'a>(slot: Option<&'a str>, path: Option<&'a str>) -> Result<StateFile<'a>, Failure> {
    match (slot, path) {
        (Some(slot), None) => Ok(StateFile::Slot(slot)),
        (None, Some(path)) => Ok(StateFile::Path(path)),
        _ => Err(fail("bad_argument", "give either `slot` or `path`")),
    }
}

/// A step of a macro as the tool and its arguments: `{"tool", "args"}` as
/// ARCL v0.6 has it, or the older `{"tool", ...}` and `{"op", ...}` with the
/// arguments beside it.
fn macro_step(step: &Value) -> Result<(String, Body), String> {
    let Value::Object(step) = step else {
        return Err("a step is an object with `tool` and `args`".to_string());
    };
    let mut step = step.clone();
    let tool = match (step.remove("tool"), step.remove("op")) {
        (Some(Value::String(tool)), None) => tool,
        (None, Some(Value::String(op))) => format!("arcl_{op}"),
        _ => return Err("a step names its `tool` (or the older `op`)".to_string()),
    };
    match step.remove("args") {
        None => Ok((tool, step)),
        Some(Value::Object(args)) if step.is_empty() => Ok((tool, args)),
        Some(Value::Object(_)) => Err("a step has `tool` and `args`, and nothing more".to_string()),
        Some(_) => Err("`args` is an object".to_string()),
    }
}

/// The lines that have `text`, and how many of each there are.
fn lines_with(lines: &[String], text: &str) -> std::collections::BTreeMap<String, usize> {
    let mut counts = std::collections::BTreeMap::new();
    for line in lines.iter().filter(|line| line.contains(text)) {
        *counts.entry(line.clone()).or_insert(0) += 1;
    }
    counts
}

fn cannot_reach(at: u32) -> Failure {
    format!("nothing at 0x{at:x} can be reached this way").into()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let pairs = (0..text.len()).step_by(2);
    pairs
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

/// A part of a picture with each dot as a square of `scale`, and a line at the
/// first dot of every `grid`.
fn enlarged(
    pixels: &[u16],
    width: usize,
    (x, y, w, h): (usize, usize, usize, usize),
    scale: usize,
    grid: usize,
) -> Vec<[u8; 3]> {
    let on_grid = |at: usize| grid > 0 && at.is_multiple_of(grid * scale);
    let mut dots = Vec::with_capacity(w * h * scale * scale);
    for row in 0..h * scale {
        let line = &pixels[(y + row / scale) * width + x..][..w];
        for column in 0..w * scale {
            dots.push(if on_grid(row) || on_grid(column) {
                [0xFF, 0, 0xFF]
            } else {
                colour(line[column / scale])
            });
        }
    }
    dots
}

fn colour(dot: u16) -> [u8; 3] {
    let five = |part: u16| (part << 3 | part >> 2) as u8;
    let green = dot >> 5 & 0x3F;
    [
        five(dot >> 11),
        (green << 2 | green >> 4) as u8,
        five(dot & 0x1F),
    ]
}

fn wave(samples: &[[i16; 2]]) -> Vec<u8> {
    let length = samples.len() as u32 * 4;
    let mut file = b"RIFF".to_vec();
    file.extend((36 + length).to_le_bytes());
    file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 4).to_le_bytes());
    file.extend(b"\x04\0\x10\0data");
    file.extend(length.to_le_bytes());
    file.extend(samples.iter().flatten().flat_map(|half| half.to_le_bytes()));
    file
}

pub fn mcp_command(mut args: impl Iterator<Item = String>) -> ExitCode {
    let mut rules = Rules {
        layers: LAYERS.map(String::from).to_vec(),
        write: false,
        out: None,
        states: None,
        call: Duration::from_secs(60),
    };
    let (mut path, mut before, mut rest) = (None, Vec::new(), Vec::new());
    let mut states = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--allow-write" => rules.write = true,
            "--path" => path = args.next(),
            "--before" => before.extend(args.next()),
            // The other options are read later, and these may stand among them.
            "--no-bus-wait" => rest.push(flag),
            "--memory" | "--clock" | "--cpu" | "--local-mem" | "--ext" => {
                rest.extend([flag].into_iter().chain(args.next()))
            }
            "--layers" => {
                let names = args.next().unwrap_or_default();
                rules.layers = names.split(',').map(str::to_string).collect();
                if !rules.layers.iter().all(|name| LAYERS.contains(&&**name)) {
                    return refuse("--layers takes some of l0,l1,l2");
                }
            }
            "--call-seconds" => {
                let seconds = args.next().and_then(|text| text.parse().ok());
                let Some(seconds @ 1..=3600) = seconds else {
                    return refuse("--call-seconds takes a number from 1 to 3600");
                };
                rules.call = Duration::from_secs(seconds);
            }
            "--out" => {
                let folder = args.next().map(PathBuf::from);
                rules.out = folder.filter(|folder| folder.is_dir());
                if rules.out.is_none() {
                    return refuse("--out takes a folder that is there");
                }
            }
            "--state-dir" => {
                let folder = args.next().map(PathBuf::from);
                let made = folder.filter(|folder| std::fs::create_dir_all(folder).is_ok());
                states = made.filter(|folder| folder.is_dir());
                if states.is_none() {
                    return refuse("--state-dir takes a folder that is there or can be made");
                }
            }
            _ => {
                rest.push(flag);
                rest.extend(args);
                break;
            }
        }
    }
    // Named states are kept apart from the other files of --out.
    rules.states = states.or_else(|| rules.out.as_ref().map(|out| out.join(STATE_DIR)));
    let (sender, coming) = mpsc::sync_channel(WAITING);
    let mut server = Server {
        rules,
        tools: tools(),
        coming,
        kept: VecDeque::new(),
        saved: 0,
        request: Value::Null,
        until: Instant::now(),
        stopped: None,
        pictures: Vec::new(),
    };
    let mut reader = Some(move || {
        read(io::stdin().lock(), |line| sender.send(line).is_ok());
    });
    let mut reset = false;
    loop {
        let recent = Rc::new(RefCell::new(Recent::new(CALLS)));
        let told = Rc::clone(&recent);
        let watcher: Watcher = Box::new(move |what| told.borrow_mut().happened(what));
        let begun = prepare_watched(rest.clone(), path.clone(), &before, USAGE, watcher);
        let failed = |server: &Server, message: &str| {
            if reset {
                say_error(
                    &server.request,
                    -32603,
                    "the program could not be started again",
                );
            }
            refuse(message)
        };
        let (mut session, line) = match begun {
            Ok(begun) => begun,
            Err(message) => return failed(&server, &message),
        };
        let running = match session.start(&line) {
            Ok(running) => running,
            Err(end) => return failed(&server, &why(&end)),
        };
        if let Some(reader) = reader.take() {
            thread::spawn(reader);
        }
        let mut on = Machine::new(running, &line, recent);
        if reset {
            server.reply(&on, Ok(Body::new()));
        }
        loop {
            let next = match server.kept.pop_front() {
                Some(line) => Some(line),
                None if on.pace.is_none() => match server.coming.recv() {
                    Ok(line) => Some(line),
                    Err(_) => return ExitCode::SUCCESS,
                },
                None => match server.coming.try_recv() {
                    Ok(line) => Some(line),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return ExitCode::SUCCESS,
                },
            };
            match next {
                None => on.go_on(),
                Some(line) => {
                    if let Next::Reset = server.answer(&mut on, line) {
                        break;
                    }
                }
            }
        }
        reset = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_more_is_saved_than_there_is_room_for() {
        let folder = std::env::temp_dir().join(format!("xnr-mcp-saved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir(&folder).unwrap();
        let (_, coming) = mpsc::sync_channel(1);
        let mut server = Server {
            rules: Rules {
                layers: Vec::new(),
                write: false,
                out: Some(folder.clone()),
                states: None,
                call: Duration::ZERO,
            },
            tools: Vec::new(),
            coming,
            kept: VecDeque::new(),
            saved: SAVED - 5,
            request: Value::Null,
            until: Instant::now(),
            stopped: None,
            pictures: Vec::new(),
        };
        assert!(server.save("a", b"123").is_ok());
        let failure = server.save("b", b"456").unwrap_err();
        assert!(failure.message.contains("256 MiB"));
        assert_eq!(failure.code, "limit_exceeded");
        assert!(server.save("b", b"45").is_ok());
        assert!(server.save("c", b"6").is_err());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_part_of_a_picture_is_enlarged() {
        let pixels: Vec<u16> = (0..12).map(|number| number << 11).collect();
        let is = |number: u16| colour(number << 11);
        let part = enlarged(&pixels, 4, (1, 1, 2, 2), 2, 0);
        let lines = [[5, 5, 6, 6], [5, 5, 6, 6], [9, 9, 10, 10], [9, 9, 10, 10]];
        assert_eq!(
            part,
            lines
                .as_flattened()
                .iter()
                .map(|n| is(*n))
                .collect::<Vec<_>>()
        );
        let part = enlarged(&pixels, 4, (1, 1, 2, 1), 2, 1);
        let line = [0xFF, 0, 0xFF];
        assert_eq!(part, [line, line, line, line, line, is(5), line, is(6)]);
    }
}
