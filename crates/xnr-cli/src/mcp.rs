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

const USAGE: &str = "usage: xnr mcp [--layers l0,l1,l2] [--allow-write] [--out FOLDER] [--call-seconds N] [--path FOLDERS] [--before LINE]... [--device 'PATH ARGUMENTS']... [--mount B=PATH[:ro|:rw]] [--memory 1-12] [--time-policy accelerated|fidelity] --drive FOLDER|IMAGE [--writable] [--cgrom PATH | --font compat|minimal] NAME [ARGUMENTS]";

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

/// Why a tool did not do what it was asked, and what it did until then.
struct Failure {
    message: String,
    done: Option<Body>,
}

impl<T: Into<String>> From<T> for Failure {
    fn from(message: T) -> Self {
        Self {
            message: message.into(),
            done: None,
        }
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

/// Whether the arguments are what the tool takes. What has no type there is an
/// address.
fn check(schema: &Value, arguments: &Body) -> Result<(), String> {
    for name in schema["required"].as_array().into_iter().flatten() {
        let name = name.as_str().unwrap_or_default();
        if !arguments.contains_key(name) {
            return Err(format!("`{name}` is missing"));
        }
    }
    for (name, value) in arguments {
        let Some(rule) = schema["properties"].get(name) else {
            return Err(format!("there is no argument `{name}`"));
        };
        let size = match value {
            Value::String(text) => text.chars().count() as i64,
            Value::Array(items) => items.len() as i64,
            _ => value.as_i64().unwrap_or(0),
        };
        let fits = match rule["type"].as_str() {
            Some("integer") => value.is_i64(),
            Some("string") => value.is_string(),
            Some("boolean") => value.is_boolean(),
            Some("array") => value.is_array(),
            _ => address(value).is_some(),
        };
        if !fits {
            let kind = rule["type"]
                .as_str()
                .unwrap_or("an address below 0x1000000");
            return Err(format!("`{name}` must be {kind}"));
        }
        if let Some(allowed) = rule["enum"].as_array() {
            if !allowed.contains(value) {
                return Err(format!("`{name}` must be one of {}", rule["enum"]));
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
                return Err(format!("`{name}` must be {says} {}", rule[key]));
            }
        }
    }
    Ok(())
}

fn address(value: &Value) -> Option<u32> {
    let number = match value {
        Value::String(text) => {
            let digits = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"));
            let digits = digits.or_else(|| text.strip_prefix('$'))?;
            let plain = digits.bytes().all(|byte| byte.is_ascii_hexdigit());
            u64::from_str_radix(digits, 16).ok().filter(|_| plain)?
        }
        value => value.as_u64()?,
    };
    u32::try_from(number).ok().filter(|at| *at < 0x100_0000)
}

fn hex(value: impl Into<u32>) -> Value {
    format!("0x{:x}", value.into()).into()
}

/// What the person who started the server said.
struct Rules {
    layers: Vec<String>,
    write: bool,
    out: Option<PathBuf>,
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
    fn out_file(&self, name: &str) -> Result<PathBuf, String> {
        let Some(folder) = &self.rules.out else {
            return Err("`path` needs a server that was started with --out FOLDER".to_string());
        };
        let letters = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
        let stem = name.split('.').next().unwrap_or_default();
        let is_device = ["con", "prn", "aux", "nul"].contains(&&*stem.to_ascii_lowercase())
            || (stem.len() == 4 && ["com", "lpt"].contains(&&*stem[..3].to_ascii_lowercase()));
        let plain = name.len() <= 100 && !stem.is_empty() && !name.ends_with('.');
        if !plain || !name.bytes().all(letters) || is_device {
            return Err(
                "`path` takes the name of a file, of letters, digits, `.`, `_` and `-`, with no folder"
                    .to_string(),
            );
        }
        Ok(folder.join(name))
    }

    fn save(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.out_file(name)?;
        if self.saved + bytes.len() as u64 > SAVED {
            return Err("this server has saved 256 MiB, and saves no more".to_string());
        }
        let file = File::create_new(path);
        let mut file = file.map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => "a file of that name is there already",
            _ => "the file could not be made",
        })?;
        self.saved += bytes.len() as u64;
        let written = file.write_all(bytes);
        written.map_err(|_| "the file could not be written to its end".to_string())
    }

    fn load_file(&self, name: &str) -> Result<Vec<u8>, String> {
        const LARGEST_STATE: u64 = 64 << 20;
        let path = self.out_file(name)?;
        if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
            return Err("the state file is not there".to_string());
        }
        let file =
            File::open(path).map_err(|_| "the state file could not be opened".to_string())?;
        let mut bytes = Vec::new();
        file.take(LARGEST_STATE)
            .read_to_end(&mut bytes)
            .map_err(|_| "the state file could not be read".to_string())?;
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
                if !self
                    .tools
                    .iter()
                    .any(|tool| tool.name == name && self.offers(tool))
                {
                    say_error(&id, -32602, "there is no such tool");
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
        let (message, body) = match done {
            Ok(body) => (None, Some(body)),
            Err(failure) => (Some(failure.message), failure.done),
        };
        let body = body.map(|mut body| {
            on.stamp(&mut body);
            Value::Object(body)
        });
        let text = match (&message, &body) {
            (Some(message), _) => message.clone(),
            (None, body) => body.as_ref().map(Value::to_string).unwrap_or_default(),
        };
        let mut content = vec![json!({"type": "text", "text": text})];
        content.extend(
            pictures
                .into_iter()
                .map(|data| json!({"type": "image", "data": data, "mimeType": "image/png"})),
        );
        let mut result = json!({"content": content});
        if let Some(body) = body {
            result["structuredContent"] = body;
        }
        if message.is_some() {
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
    stops: Vec<(u64, Stop)>,
    last_stop: u64,
    recent: Rc<RefCell<Recent>>,
    ear: Option<(Synth, Vec<[i16; 2]>)>,
}

/// How far a run went.
struct Went {
    frames: u64,
    reason: &'static str,
    more: Body,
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
            recent,
            ear: None,
        }
    }

    fn frame(&self) -> u64 {
        self.running.frames() - self.base
    }

    fn state(&self) -> &'static str {
        match (&self.end, &self.pace) {
            (Some(_), _) => "ended",
            (None, Some(_)) => "running",
            (None, None) => "paused",
        }
    }

    /// What every answer has.
    fn stamp(&self, body: &mut Body) {
        body.insert("machine".to_string(), "x68k".into());
        body.insert("frame".to_string(), self.frame().into());
        body.insert("state".to_string(), self.state().into());
        if let Some(end) = &self.end {
            body.insert("end".to_string(), why(end).into());
            if let ScriptEnd::Exited(code) = end {
                body.insert("exit_code".to_string(), (*code).into());
            }
        }
    }

    /// One frame of a machine that goes on by itself.
    fn go_on(&mut self) {
        if let Err(end) = self.running.frame(&self.control) {
            self.end = Some(end);
            self.pace = None;
        }
        let elapsed = self.running.elapsed();
        if let Some(pace) = &mut self.pace {
            thread::sleep(pace.wait(Instant::now(), elapsed));
        }
    }

    fn run(&mut self, server: &mut Server, frames: u64, text: Option<&str>, stops: bool) -> Went {
        self.pace = None;
        let from = self.frame();
        let mut more = Body::new();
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
                let stops: Vec<_> = self.stops.iter().map(|(_, stop)| stop.clone()).collect();
                self.running.frame_until(&stops, &self.control)
            } else {
                self.running.frame(&self.control).map(|()| None)
            };
            self.hear();
            match hit {
                Err(end) => self.end = Some(end),
                Ok(Some(hit)) => {
                    more.insert("breakpoint".to_string(), self.hit(&hit));
                    break "breakpoint";
                }
                Ok(None) => {}
            }
            let Some(text) = text else { continue };
            let lines = self.running.text();
            if let Some(line) = lines.into_iter().find(|line| line.contains(text)) {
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

    fn hit(&self, hit: &Hit) -> Value {
        let (id, stop) = &self.stops[hit.stop];
        let mut said = json!({"bp_id": id, "pc": hex(hit.pc)});
        match (stop, hit.change) {
            (Stop::Change(..), Some((at, was, is))) => {
                said["type"] = "write".into();
                said["address"] = hex(at);
                said["before"] = hex(was);
                said["after"] = hex(is);
                said["what"] = format!(
                    "the instruction at 0x{:x} changed the byte at 0x{at:x} from 0x{was:x} to 0x{is:x}",
                    hit.pc
                )
                .into();
            }
            _ => {
                said["type"] = "exec".into();
                said["address"] = hex(hit.pc);
                said["what"] = format!("the instruction at 0x{:x} is the next one", hit.pc).into();
            }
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
            Some(end) => Err(format!(
                "the program is over ({}); arcl_reset starts it again",
                why(end)
            )
            .into()),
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
            "arcl_status" => Ok(self.status(server)),
            "arcl_pause" => {
                self.pace = None;
                Ok(Body::new())
            }
            "arcl_resume" => {
                self.alive()?;
                self.pace.get_or_insert_with(Pace::new);
                Ok(Body::new())
            }
            "arcl_reset" => Ok(Body::new()),
            "arcl_save_state" => {
                self.alive()?;
                let name = word("path").unwrap_or_default();
                let bytes = self.running.save().map_err(|error| error.to_string())?;
                server.save(name, &bytes)?;
                Ok(body(json!({"path": name, "bytes": bytes.len()})))
            }
            "arcl_load_state" => {
                self.alive()?;
                let name = word("path").unwrap_or_default();
                let bytes = server.load_file(name)?;
                match self.running.load(&bytes, &self.control) {
                    Ok(()) => {
                        self.held = Default::default();
                        self.pace = None;
                        Ok(body(json!({"path": name, "bytes": bytes.len()})))
                    }
                    Err(error) => {
                        let message = error.to_string();
                        if error == StateError::Lost {
                            self.end = Some(ScriptEnd::Exited(1));
                        }
                        Err(message.into())
                    }
                }
            }
            "arcl_run" => {
                self.alive()?;
                let (text, stops) = (word("text_match"), arguments.get("until_break"));
                let stops = stops == Some(&Value::Bool(true));
                for (wanted, layer) in [(text.is_some(), "l1"), (stops, "l2")] {
                    if wanted && !server.rules.layers.iter().any(|known| known == layer) {
                        return Err(format!("this server has no {layer}").into());
                    }
                }
                let went = self.run(server, number("frames").unwrap_or(1), text, stops);
                let mut said = went.more;
                said.insert("frames_used".to_string(), went.frames.into());
                said.insert("stop_reason".to_string(), went.reason.into());
                Ok(said)
            }
            "arcl_screenshot" => self.screenshot(server, arguments),
            "arcl_key" => self.key(server, word("key").unwrap_or_default(), arguments),
            "arcl_type" => {
                let text = word("text").unwrap_or_default();
                self.type_text(server, text, number("frames").unwrap_or(2))
            }
            "arcl_joypad" => self.joypad(server, word("button").unwrap_or_default(), arguments),
            "arcl_mouse" => self.mouse(arguments),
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
                Ok(body(json!({"rows": lines.len(), "text": lines.join("\n")})))
            }
            "arcl_registers" => Ok(self.registers()),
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
            "arcl_breakpoint" => self.breakpoint(
                word("action").unwrap_or_default(),
                word("type").unwrap_or("exec"),
                place("address"),
                number("length"),
                number("bp_id"),
            ),
            "arcl_step" => {
                self.alive()?;
                self.pace = None;
                let (from, count) = (self.frame(), number("count").unwrap_or(1));
                let (mut steps, mut reason) = (0, "steps");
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
                said.insert("stop_reason".to_string(), reason.into());
                said.insert("frames_used".to_string(), (self.frame() - from).into());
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
            _ => Err("there is no such tool".into()),
        }
    }

    fn status(&mut self, server: &Server) -> Body {
        let picture = self.running.picture();
        let (width, height) = picture.map_or((0, 0), |picture| (picture.width, picture.height));
        body(json!({
            "server": format!("xnr {}", env!("CARGO_PKG_VERSION")),
            "program": self.line,
            "elapsed_cycles": self.running.elapsed(),
            "clock_hz": u64::from(self.running.clock_mhz()) * 1_000_000,
            "ram_bytes": self.running.ram_len(),
            "width": width,
            "height": height,
            "layers": server.rules.layers,
            "writes_allowed": server.rules.write,
            "files_allowed": server.rules.out.is_some(),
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

    /// Press, wait, let go, and wait for one frame, so that a second tap is one.
    fn tap(&mut self, server: &mut Server, frames: u64, act: impl Fn(&mut Self, bool)) -> Body {
        act(self, true);
        let went = self.run(server, frames, None, false);
        act(self, false);
        let after = self.run(server, 1, None, false);
        let mut said = Body::new();
        let used = went.frames + after.frames;
        said.insert("frames_used".to_string(), used.into());
        if used <= frames {
            said.insert("stop_reason".to_string(), after.reason.into());
        }
        said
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
        let number = keys::number(name).ok_or_else(|| format!("there is no key `{name}`"))?;
        let mut said = Body::new();
        match arguments["action"].as_str() {
            Some("press") => self.hold_key(name, number, true),
            Some("release") => self.hold_key(name, number, false),
            _ => {
                if self.held.is_down(number) {
                    return Err(format!("`{name}` is held already").into());
                }
                let frames = arguments.get("frames").and_then(Value::as_u64);
                said = self.tap(server, frames.unwrap_or(2), |on, down| {
                    on.hold_key(name, number, down);
                });
            }
        }
        said.insert("key".to_string(), name.into());
        said.insert("action".to_string(), arguments["action"].clone());
        Ok(said)
    }

    fn type_text(&mut self, server: &mut Server, text: &str, frames: u64) -> Done {
        self.alive()?;
        let mut strokes = Vec::new();
        for char in text.chars() {
            let stroke = keys::typed(char);
            strokes.push(stroke.ok_or_else(|| format!("there is no key for `{char}`"))?);
        }
        if !self.held.keys.is_empty() {
            return Err("a key is held; arcl_clear_input lets go of it".into());
        }
        let (mut typed, mut used) = (0u64, 0);
        for (number, shift) in strokes {
            let said = self.tap(server, frames, |on, down| {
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
            used += said["frames_used"].as_u64().unwrap_or(0);
            typed += 1;
            let Some(reason) = said.get("stop_reason") else {
                continue;
            };
            let done = body(json!({
                "chars_typed": typed, "frames_used": used, "stop_reason": reason,
            }));
            // RETURN may well end the program.
            if typed == text.chars().count() as u64 {
                return Ok(done);
            }
            let reason = reason.as_str().unwrap_or_default();
            return Err(Failure {
                message: format!("stopped ({reason}) after {typed} characters"),
                done: Some(done),
            });
        }
        Ok(body(json!({"chars_typed": typed, "frames_used": used})))
    }

    fn joypad(&mut self, server: &mut Server, button: &str, arguments: &Body) -> Done {
        self.alive()?;
        let port = arguments.get("port").and_then(Value::as_u64).unwrap_or(0) as usize;
        let bit = keys::PAD.iter().find(|(name, _)| *name == button);
        let bit = bit.ok_or("there is no such button")?.1;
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
                said = self.tap(server, frames.unwrap_or(2), hold);
            }
        }
        said.insert("port".to_string(), port.into());
        said.insert("button".to_string(), button.into());
        said.insert("action".to_string(), arguments["action"].clone());
        Ok(said)
    }

    fn mouse(&mut self, arguments: &Body) -> Done {
        self.alive()?;
        let action = arguments["action"].as_str().unwrap_or_default();
        let button = arguments.get("button").and_then(Value::as_str);
        let dots = ["dx", "dy"].map(|name| arguments.get(name).and_then(Value::as_i64));
        if action == "move" {
            if button.is_some() || dots == [None, None] {
                return Err("move takes `dx` and `dy`".into());
            }
            let [dx, dy] = dots.map(|dots| dots.unwrap_or(0) as i32);
            self.running.act(InputEvent::Move(dx, dy));
            return Ok(body(json!({"action": "move", "dx": dx, "dy": dy})));
        }
        if dots != [None, None] {
            return Err("only move takes `dx` and `dy`".into());
        }
        let found = keys::BUTTONS.iter().find(|(name, _)| Some(*name) == button);
        let (name, bit) = found.ok_or("press and release take `button`")?;
        if action == "press" {
            self.held.buttons |= bit;
        } else {
            self.held.buttons &= !bit;
        }
        self.running.act(InputEvent::Buttons(self.held.buttons));
        Ok(body(json!({"action": action, "button": name})))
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

    fn steps(&mut self, server: &mut Server, steps: &Value) -> Done {
        const OPS: [&str; 8] = [
            "key",
            "type",
            "joypad",
            "mouse",
            "clear_input",
            "run",
            "screenshot",
            "console_read",
        ];
        // All of it is looked at before anything is done.
        let mut wanted = Vec::new();
        let mut frames = 0;
        for (index, step) in steps.as_array().into_iter().flatten().enumerate() {
            let wrong = |message: &str| Failure::from(format!("step {}: {message}", index + 1));
            let mut arguments = body(step.clone());
            let op = arguments.remove("op");
            let op = op.as_ref().and_then(Value::as_str).unwrap_or_default();
            if !OPS.contains(&op) {
                return Err(wrong("`op` is none that a macro has"));
            }
            let name = format!("arcl_{op}");
            let tool = server.tools.iter().find(|tool| tool.name == name);
            let tool = tool.filter(|tool| server.offers(tool));
            let tool = tool.ok_or_else(|| wrong("this server does not offer that"))?;
            check(&tool.shown["inputSchema"], &arguments).map_err(|error| wrong(&error))?;
            let each = arguments.get("frames").and_then(Value::as_u64);
            let text = arguments.get("text").and_then(Value::as_str).unwrap_or("");
            frames += match op {
                "run" => each.unwrap_or(1),
                "type" => text.chars().count() as u64 * (each.unwrap_or(2) + 1),
                "key" | "joypad" if arguments["action"] == "tap" => each.unwrap_or(2) + 1,
                _ => 0,
            };
            wanted.push((name, arguments));
        }
        if frames > MACRO {
            return Err(format!("the steps have {frames} frames, and {MACRO} are the most").into());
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
                Err(failure) => failed = Some(failure.message),
            }
            let late = Instant::now() >= server.until;
            if results.len() < wanted.len() && failed.is_none() {
                failed = stopped
                    .or(late.then_some("time_limit"))
                    .map(|reason| format!("stopped ({reason})"));
            }
            if failed.is_some() {
                break;
            }
        }
        let done = body(json!({
            "steps_completed": results.len(),
            "frames_used": self.frame() - from,
            "results": results,
        }));
        match failed {
            None => Ok(done),
            Some(message) => Err(Failure {
                message: format!("after {} steps: {message}", done["steps_completed"]),
                done: Some(done),
            }),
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
        let grid = number("grid").unwrap_or(0);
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
            return Err("`path` needs a server that was started with --out FOLDER".into());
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
            "frames_used": went.frames, "stop_reason": went.reason,
        }));
        if let Some(name) = path {
            if let Err(message) = server.save(name, &wave(&samples)) {
                return Err(Failure {
                    message,
                    done: Some(said),
                });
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
                    return Err(format!("there are {STOPS} already, and no more fit").into());
                }
                let at = at.ok_or("add takes `address`")?;
                let stop = if kind == "write" {
                    let length = length.unwrap_or(1) as u32;
                    if at + length > self.running.ram_len() {
                        return Err("write breakpoints are for main RAM".into());
                    }
                    Stop::Change(at, length)
                } else {
                    if length.unwrap_or(1) != 1 || at % 2 != 0 {
                        return Err("exec takes the even address of one instruction".into());
                    }
                    Stop::At(at)
                };
                self.last_stop += 1;
                self.stops.push((self.last_stop, stop));
                Ok(body(json!({
                    "action": "add", "bp_id": self.last_stop, "type": kind, "address": hex(at),
                })))
            }
            "remove" => {
                let id = id.ok_or("remove takes `bp_id`")?;
                let place = self.stops.iter().position(|(known, _)| *known == id);
                self.stops
                    .remove(place.ok_or("there is no such breakpoint")?);
                Ok(body(json!({"action": "remove", "bp_id": id})))
            }
            "clear" => {
                self.stops.clear();
                Ok(body(json!({"action": "clear"})))
            }
            _ => {
                let stops = self.stops.iter().map(|(id, stop)| match stop {
                    Stop::At(at) => {
                        json!({"bp_id": id, "type": "exec", "address": hex(*at), "length": 1})
                    }
                    Stop::Change(at, length) => {
                        json!({"bp_id": id, "type": "write", "address": hex(*at), "length": length})
                    }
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
        call: Duration::from_secs(60),
    };
    let (mut path, mut before, mut rest) = (None, Vec::new(), Vec::new());
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--allow-write" => rules.write = true,
            "--path" => path = args.next(),
            "--before" => before.extend(args.next()),
            // The other options are read later, and these may stand among them.
            "--no-bus-wait" => rest.push(flag),
            "--memory" | "--clock" | "--cpu" | "--ext" => {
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
            _ => {
                rest.push(flag);
                rest.extend(args);
                break;
            }
        }
    }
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
        assert_eq!(server.save("a", b"123"), Ok(()));
        assert!(server.save("b", b"456").unwrap_err().contains("256 MiB"));
        assert_eq!(server.save("b", b"45"), Ok(()));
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
