//! The ARCL backend: a VM behind which runs an ARCL v0.6 MCP server (TOWNS, MSX,
//! PC-98, goose, arcl_windows_x68k, `xnr mcp` …) instead of an `xnr worker`.
//!
//! The hub tells it the methods that it tells a worker (`vm.run_frames`,
//! `vm.screen.capture`, `worker.state` …), and [`Arcl::call`] makes `arcl_*` tool
//! calls of them and answers as a worker would: with `vm_id`, `vm_frame`,
//! `vm_virtual_cycles` and `state`. So the rest of the hub does not know which of
//! the two it speaks to. How each method is done is in `docs/hub.md`:
//!
//! - as ARCL has it: `vm.run_frames` (`arcl_run`), `vm.step`, `vm.screen.capture`
//!   (`arcl_screenshot`), `vm.console.read`, `vm.input.*`, `vm.state.save/load`
//!   (named slots), and `vm.arcl.call`, which calls any tool of the server;
//! - done here of several calls: `vm.wait_until` (`arcl_run` with `text_match`,
//!   or a frame at a time with screenshots or the console), `worker.mark` and
//!   `worker.text` (what is new on the console), `worker.state` and
//!   `worker.resume` (a slot, whose file the server names);
//! - not there for ARCL, and refused as unsupported: `vm.app.run`, `vm.file.*`,
//!   `vm.abi.*`, recording and replaying, and live play with picture and sound.
//!
//! ARCL v0.6 12.12 (`arcl_link`) is not used yet. Where a hub would join two
//! machines, see [`Arcl::link_hook`].

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use xnr_platform::VmSpec;

use crate::vm_client::{CallError, VmClient};

type Body = Map<String, Value>;

/// How long a server may take to start and greet.
const GREETING: Duration = Duration::from_secs(60);
/// For a call that moves the machine for a slice, or looks at it.
const SHORT: Duration = Duration::from_secs(10);
/// The MCP versions that the hub speaks, newest first.
const PROTOCOL: &str = "2025-06-18";
/// The slots that the hub keeps for itself.
const AUTO_SLOT: &str = "xnr-hub-auto";
const RESUME_SLOT: &str = "xnr-hub-resume";
/// The longest state that the hub takes from a server.
const MOST_STATE: u64 = 256 << 20;
/// A picture that is to stand still is looked at this many times at least in
/// the frames that it has to.
const LOOKS: u64 = 6;

/// What the screen and the console were at a time.
#[derive(Default, Clone)]
struct Look {
    lines: Vec<String>,
    picture: Option<String>,
}

/// What `vm.wait_until` waits for, as the worker has it.
#[derive(Clone)]
enum Condition {
    ConsoleMatch(String),
    NewText(String),
    /// `exact`: not a dot changes. Else a cursor that blinks, or anything else
    /// that goes to and fro between two pictures, is still too.
    Still {
        frames: u64,
        exact: bool,
    },
    Changed,
    JobExit,
    /// What a worker sees of the program, but an ARCL server does not: never so.
    Ready,
}

impl Condition {
    fn needs_picture(&self) -> bool {
        matches!(self, Self::Still { .. } | Self::Changed)
    }
}

pub struct Arcl {
    vm_id: String,
    machine: String,
    /// The names of the tools, and their input schemas.
    tools: HashMap<String, Value>,
    status: Value,
    frame: u64,
    ended: bool,
    out: PathBuf,
    call: Duration,
    /// What was on the console when `vm.act` began.
    before_act: Vec<String>,
    /// What was there when a wait began, or at the last `worker.mark`.
    before_wait: Look,
    /// How long the picture has stood still, and as which one.
    still: Stillness,
    /// The frame at which a wait began.
    wait_from: u64,
}

/// For how many frames the picture has been the same (`exact`), and for how
/// many it has been one of two.
#[derive(Default, Clone)]
struct Stillness {
    exact: u64,
    last: Option<String>,
    loose: u64,
    two: Vec<String>,
}

impl Stillness {
    fn saw(&mut self, picture: Option<String>, frames: u64) {
        let Some(picture) = picture else {
            *self = Self::default();
            return;
        };
        if self.last.as_ref() == Some(&picture) {
            self.exact += frames;
        } else {
            self.exact = 0;
        }
        if self.two.contains(&picture) {
            self.loose += frames;
        } else if self.two.len() < 2 {
            self.two.push(picture.clone());
            self.loose += if self.two.len() == 1 { 0 } else { frames };
        } else {
            let last = self.last.clone().into_iter();
            self.two = last.chain([picture.clone()]).collect();
            self.loose = 0;
        }
        self.last = Some(picture);
    }

    fn frames(&self, exact: bool) -> u64 {
        if exact {
            self.exact
        } else {
            self.loose
        }
    }
}

/// A tool's answer: its payload, and the pictures that came with it.
struct Answer {
    payload: Body,
    pictures: Vec<String>,
}

fn refused(why: impl Into<String>) -> CallError {
    CallError::Refused(why.into())
}

fn unsupported(method: &str, why: &str) -> CallError {
    refused(format!("`{method}` is unsupported for backend arcl: {why}"))
}

/// A slot name of ARCL v0.6 12.9.
fn is_slot(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// A name for a file of its own in a folder, and nothing else.
fn is_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':', '\0'])
}

/// A key name as ARCL v0.6 12.6 writes it. The server takes any case; these are
/// the other names that the hub has for keys.
fn key_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "enter" => "return".into(),
        "esc" => "escape".into(),
        "bs" => "backspace".into(),
        "ins" => "insert".into(),
        "del" => "delete".into(),
        "yen" => "backslash".into(),
        _ => lower,
    }
}

/// The lines that there are more of now than before, in their order.
fn new_lines<'a>(now: &'a [String], before: &[String]) -> Vec<&'a String> {
    let mut was: HashMap<&str, usize> = HashMap::new();
    for line in before {
        *was.entry(line.as_str()).or_default() += 1;
    }
    let mut new = Vec::new();
    for line in now.iter().filter(|line| !line.trim().is_empty()) {
        match was.get_mut(line.as_str()) {
            Some(count @ 1..) => *count -= 1,
            _ => new.push(line),
        }
    }
    new
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut bits = 0u32;
    let mut count = 0;
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\r' | b'\n' => continue,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
        }
    }
    Some(bytes)
}

fn conditions(params: &Body) -> Result<Vec<Condition>, CallError> {
    let number = |name: &str| params.get(name).and_then(Value::as_u64);
    let value = |cond: &str| {
        let value = params.get("value").and_then(Value::as_str);
        value
            .map(str::to_string)
            .ok_or_else(|| refused(format!("{cond} requires `value`")))
    };
    if let Some(any) = params.get("any").and_then(Value::as_array) {
        let one = |one: &Value| match (one.as_str(), &one["text"], &one["still"]) {
            (Some("ready"), ..) => Some(Condition::Ready),
            (Some("changed"), ..) => Some(Condition::Changed),
            (_, Value::String(text), _) => Some(Condition::NewText(text.clone())),
            (_, _, Value::Number(frames)) => Some(Condition::Still {
                frames: frames.as_u64()?.max(1),
                exact: false,
            }),
            _ => None,
        };
        let all: Option<Vec<_>> = any.iter().map(one).collect();
        return all.ok_or_else(|| refused("`any` has something that is no condition"));
    }
    let cond = params
        .get("condition")
        .and_then(Value::as_str)
        .ok_or_else(|| refused("`condition` is required"))?;
    let still = |frames: u64, exact| Condition::Still {
        frames: number("stable_frames").unwrap_or(frames).max(1),
        exact,
    };
    Ok(vec![match cond {
        // With the cursor, and without it as a worker has it: here a cursor
        // that blinks is still.
        "screen_stable" => still(5, true),
        "still" => still(30, false),
        "console_match" => Condition::ConsoleMatch(value(cond)?),
        "text" => Condition::NewText(value(cond)?),
        "changed" => Condition::Changed,
        "job_exit" => Condition::JobExit,
        "ready" => {
            return Err(unsupported(
                "vm.wait_until",
                "an ARCL server does not say when the program waits for a key; wait for `still` instead",
            ))
        }
        "virtual_cycles" => {
            return Err(unsupported(
                "vm.wait_until",
                "ARCL counts frames, not cycles; use vm.run_frames",
            ))
        }
        _ => return Err(refused(format!("unsupported wait condition `{cond}`"))),
    }])
}

impl Arcl {
    /// MCP `initialize`, `notifications/initialized`, `tools/list` and
    /// `arcl_status`.
    pub fn connect(
        client: &mut VmClient,
        spec: &VmSpec,
        out: &Path,
        call_seconds: u64,
    ) -> Result<Self, CallError> {
        let hello = json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {},
            "clientInfo": {"name": "xnr-hub", "version": env!("CARGO_PKG_VERSION")},
        });
        client
            .request("initialize", hello, GREETING)?
            .map_err(|(code, why)| refused(format!("initialize was refused ({code}): {why}")))?;
        client.notify("notifications/initialized", json!({}))?;
        let mut tools = HashMap::new();
        let mut cursor = Value::Null;
        loop {
            let params = match &cursor {
                Value::Null => json!({}),
                cursor => json!({"cursor": cursor}),
            };
            let list = client
                .request("tools/list", params, GREETING)?
                .map_err(|(code, why)| {
                    refused(format!("tools/list was refused ({code}): {why}"))
                })?;
            for tool in list["tools"].as_array().into_iter().flatten() {
                if let Some(name) = tool["name"].as_str() {
                    tools.insert(name.to_string(), tool["inputSchema"].clone());
                }
            }
            cursor = list["nextCursor"].clone();
            if !cursor.is_string() {
                break;
            }
        }
        if !tools.contains_key("arcl_status") {
            return Err(refused(
                "the server has no arcl_status, so it is no ARCL server",
            ));
        }
        let mut arcl = Self {
            vm_id: spec.vm_id.to_string(),
            machine: String::new(),
            tools,
            status: Value::Null,
            frame: 0,
            ended: false,
            out: out.to_path_buf(),
            call: Duration::from_secs(call_seconds.max(1)).max(SHORT),
            before_act: Vec::new(),
            before_wait: Look::default(),
            still: Stillness::default(),
            wait_from: 0,
        };
        let status = arcl.tool(client, "arcl_status", json!({}), GREETING)?;
        arcl.status = Value::Object(status.payload);
        arcl.machine = arcl.status["machine"].as_str().unwrap_or("unknown").into();
        Ok(arcl)
    }

    fn has(&self, tool: &str) -> bool {
        self.tools.contains_key(tool)
    }

    fn need(&self, tool: &str, method: &str) -> Result<(), CallError> {
        if self.has(tool) {
            return Ok(());
        }
        Err(unsupported(
            method,
            &format!("the {} server has no `{tool}`", self.machine),
        ))
    }

    /// `tools/call`. A failure of the tool is refused with its code and message.
    fn tool(
        &mut self,
        client: &mut VmClient,
        name: &str,
        arguments: Value,
        silence: Duration,
    ) -> Result<Answer, CallError> {
        let params = json!({"name": name, "arguments": arguments});
        let result = client.request("tools/call", params, silence)?;
        let result = result.map_err(|(code, why)| match code {
            -32602 => refused(format!(
                "`{name}` refused its arguments or is not there (-32602): {why}"
            )),
            code => refused(format!("`{name}` was refused ({code}): {why}")),
        })?;
        let content = result["content"].as_array().cloned().unwrap_or_default();
        let pictures = content
            .iter()
            .filter(|block| block["type"] == "image")
            .filter_map(|block| block["data"].as_str().map(str::to_string))
            .collect();
        let payload = match &result["structuredContent"] {
            Value::Object(payload) => payload.clone(),
            _ => content
                .iter()
                .filter(|block| block["type"] == "text")
                .find_map(|block| serde_json::from_str(block["text"].as_str()?).ok())
                .unwrap_or_default(),
        };
        if let Some(frame) = payload.get("frame").and_then(Value::as_u64) {
            self.frame = frame;
        }
        if payload.get("ended") == Some(&Value::Bool(true)) {
            self.ended = true;
        }
        if result["isError"] == true {
            let error = &payload["error"];
            let code = error["code"].as_str().unwrap_or("error");
            let message = error["message"].as_str().unwrap_or("the tool failed");
            return Err(refused(format!("{name}: {message} ({code})")));
        }
        Ok(Answer { payload, pictures })
    }

    /// What every answer has, as a worker gives it. ARCL counts no cycles, so
    /// `vm_virtual_cycles` is the frame: it moves when the machine does.
    fn stamp(&self, mut body: Body) -> Value {
        body.insert("vm_id".into(), self.vm_id.clone().into());
        body.insert("vm_frame".into(), self.frame.into());
        body.insert("vm_virtual_cycles".into(), self.frame.into());
        let state = if self.ended { "ended" } else { "paused" };
        body.insert("state".into(), state.into());
        body.insert("machine".into(), self.machine.clone().into());
        body.insert("backend".into(), "arcl".into());
        Value::Object(body)
    }

    /// One method of a worker.
    pub fn call(
        &mut self,
        client: &mut VmClient,
        method: &str,
        params: Value,
    ) -> Result<Value, CallError> {
        let params = match params {
            Value::Object(params) => params,
            _ => Body::new(),
        };
        let body = self.answer(client, method, &params)?;
        Ok(self.stamp(body))
    }

    fn answer(
        &mut self,
        client: &mut VmClient,
        method: &str,
        params: &Body,
    ) -> Result<Body, CallError> {
        let number = |name: &str| params.get(name).and_then(Value::as_u64);
        let text = |name: &str| params.get(name).and_then(Value::as_str);
        match method {
            "worker.ping" => Ok(body(json!({"ok": true}))),
            "worker.status" => self.status(client),
            "worker.shutdown" => Ok(body(json!({"shutdown": true}))),
            "vm.run_frames" => {
                if params.contains_key("live") {
                    return Err(unsupported(
                        method,
                        "ARCL has no stream of pictures and sound at the pace of the real machine, so a person can not play it in the page yet",
                    ));
                }
                let frames = number("frames").unwrap_or(1).clamp(1, 36_000);
                self.run(client, frames, None)
            }
            "vm.step" => self.step(client, number("count").unwrap_or(1).clamp(1, 1_000_000)),
            "vm.wait_until" => self.wait_until(client, params),
            "vm.screen.capture" => self.capture(client, params),
            "vm.console.read" => {
                let lines = self.lines(client, method)?;
                let text = lines.join("\n");
                Ok(body(json!({
                    "rows": lines.len(), "lines": lines, "text": text, "untrusted_data": true,
                })))
            }
            "vm.input.key" => {
                let key = text("key").ok_or_else(|| refused("`key` is required"))?;
                let args = json!({"key": key_name(key)});
                self.press(client, method, "arcl_key", args, params)
            }
            "vm.input.joystick" => {
                let button = text("button").ok_or_else(|| refused("`button` is required"))?;
                let port = number("port").unwrap_or(0);
                let args = json!({"button": button.to_ascii_lowercase(), "port": port});
                self.press(client, method, "arcl_joypad", args, params)
            }
            "vm.input.mouse" => {
                self.need("arcl_mouse", method)?;
                let mut args = params.clone();
                args.retain(|name, _| ["action", "dx", "dy", "button", "frames"].contains(&name.as_str()));
                let said = self.tool(client, "arcl_mouse", Value::Object(args), SHORT)?;
                Ok(said.payload)
            }
            "vm.input.type" => {
                self.need("arcl_type", method)?;
                let text = text("text").ok_or_else(|| refused("`text` is required"))?;
                let hold = number("frames").unwrap_or(2).clamp(1, 60);
                let args = json!({"text": text, "frames": hold});
                let said = self.tool(client, "arcl_type", args, self.call)?.payload;
                let typed = said.get("typed").and_then(Value::as_u64).unwrap_or(0);
                let mut answer = body(json!({
                    "chars_typed": typed,
                    "frames_used": said.get("frames_used").cloned().unwrap_or(0.into()),
                }));
                if let Some(dropped @ 1..) = said.get("dropped").and_then(Value::as_u64) {
                    answer.insert("dropped".into(), dropped.into());
                }
                if self.ended {
                    answer.insert("cut_short".into(), "ended".into());
                }
                Ok(answer)
            }
            "vm.input.clear" => {
                self.need("arcl_clear_input", method)?;
                self.tool(client, "arcl_clear_input", json!({}), SHORT)?;
                Ok(body(json!({"cleared": true})))
            }
            "vm.state.save" | "vm.state.load" => {
                let name = text("name").ok_or_else(|| refused("`name` is required"))?;
                if !is_slot(name) {
                    return Err(refused(format!(
                        "`{name}` can not name a state of an ARCL server: use letters, digits, _ and - (64 at most)"
                    )));
                }
                let (tool, long) = match method {
                    "vm.state.save" => ("arcl_save_state", self.call),
                    _ => ("arcl_load_state", self.call),
                };
                self.need(tool, method)?;
                let said = self.tool(client, tool, json!({"slot": name}), long)?.payload;
                let mut answer = body(json!({"name": name, "slot": name}));
                if let Some(path) = said.get("path") {
                    answer.insert("path".into(), path.clone());
                }
                if let Some(bytes) = said.get("bytes") {
                    answer.insert("bytes".into(), bytes.clone());
                }
                Ok(answer)
            }
            "worker.state" => self.keep(client),
            "worker.resume" => {
                let file = text("file").ok_or_else(|| refused("`file` is required"))?;
                self.resume(client, Path::new(file))
            }
            "worker.mark" => {
                if params.get("start") == Some(&Value::Bool(true)) {
                    self.before_wait = self.look(client, true)?;
                    self.before_act = self.before_wait.lines.clone();
                } else {
                    self.before_wait = self.look(client, true)?;
                }
                Ok(Body::new())
            }
            "worker.text" => {
                let now = self.lines(client, method)?;
                let mut lines = now.clone();
                if params.get("new") == Some(&Value::Bool(true)) {
                    lines = new_lines(&now, &self.before_act).into_iter().cloned().collect();
                }
                Ok(body(json!({"text": lines.join("\n")})))
            }
            "vm.arcl.call" => self.raw(client, params),
            "vm.app.run" => Err(unsupported(
                method,
                "the command line of the backend says what the machine runs; use vm.arcl.call with arcl_mount or arcl_command where the server has them",
            )),
            "vm.file.list" | "vm.file.read" | "vm.file.write" => Err(unsupported(
                method,
                "ARCL has no common tool to read or write the guest's files",
            )),
            "vm.abi.trace" | "vm.abi.coverage" => Err(unsupported(
                method,
                "the calls of the program are machine-specific; use vm.arcl.call (x68k_calls on an X68000)",
            )),
            "worker.record" | "worker.record_end" | "worker.replay" | "worker.replay_end" => {
                Err(unsupported(method, "recording and replaying are for an xnr worker"))
            }
            _ => Err(refused(format!("unknown method `{method}`"))),
        }
    }

    fn status(&mut self, client: &mut VmClient) -> Result<Body, CallError> {
        let said = self.tool(client, "arcl_status", json!({}), SHORT)?.payload;
        self.status = Value::Object(said.clone());
        let screen = &said.get("screen").cloned().unwrap_or_default();
        let mut answer = body(json!({
            "server": said.get("server").cloned().unwrap_or_default(),
            "program": self.program(),
            "arcl_spec": said.get("arcl_spec").cloned().unwrap_or_default(),
            "fps": said.get("fps").cloned().unwrap_or_default(),
            "features": said.get("features").cloned().unwrap_or_default(),
            "layers": said.get("layers").cloned().unwrap_or_default(),
            "width": screen["width"],
            "height": screen["height"],
            "arcl_state": said.get("state").cloned().unwrap_or_default(),
            "tools": self.tool_names(),
        }));
        if let Some(brk) = said.get("break") {
            answer.insert("break".into(), brk.clone());
        }
        Ok(answer)
    }

    fn tool_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.tools.keys().cloned().collect();
        names.sort();
        names
    }

    /// What the hub keeps as the program of the machine.
    fn program(&self) -> String {
        format!("arcl:{}", self.machine)
    }

    /// `arcl_run`, with `stop_reason` as a worker says it.
    fn run(
        &mut self,
        client: &mut VmClient,
        frames: u64,
        text_match: Option<&str>,
    ) -> Result<Body, CallError> {
        let mut args = json!({"frames": frames});
        if let Some(text) = text_match {
            args["text_match"] = text.into();
        }
        let said = self.tool(client, "arcl_run", args, self.call)?.payload;
        // ARCL v0.6 12.12 hook: here, between two slices, is where a hub that
        // links machines would move bytes (see `link_hook`).
        let mut answer = Body::new();
        let used = said.get("frames_used").and_then(Value::as_u64).unwrap_or(0);
        answer.insert("frames_used".into(), used.into());
        let reason = match said.get("stop_reason").and_then(Value::as_str) {
            _ if self.ended => "ended",
            Some("stopped") => "stopped",
            Some(reason) => reason,
            None => "frames",
        };
        answer.insert("stop_reason".into(), reason.into());
        for more in ["break", "matched_line", "stop_cause"] {
            if let Some(value) = said.get(more) {
                answer.insert(more.into(), value.clone());
            }
        }
        Ok(answer)
    }

    /// Where a hub that joins two ARCL machines (ARCL v0.6 12.12, `arcl_link`)
    /// would do so: after each slice of one, `recv` what its guest sent and
    /// `send` it to the other before that one's next slice. Not done yet; the
    /// hub would need from `arcl_link` the names of the ports (`list`), bytes
    /// that come out without time going on (`recv`), and bytes that the guest
    /// reads once time goes on (`send`).
    #[allow(dead_code)]
    pub fn link_hook(&self) -> Option<&str> {
        self.has("arcl_link").then_some("arcl_link")
    }

    fn step(&mut self, client: &mut VmClient, count: u64) -> Result<Body, CallError> {
        self.need("arcl_step", "vm.step")?;
        let takes_count = self.tools["arcl_step"]["properties"].get("count").is_some();
        let deadline = Instant::now() + self.call;
        let (mut steps, mut last) = (0, Body::new());
        let mut reason = "steps";
        while steps < count {
            let args = if takes_count {
                json!({"count": count - steps})
            } else {
                json!({})
            };
            last = self.tool(client, "arcl_step", args, self.call)?.payload;
            let done = last
                .get("steps")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .max(1);
            steps += if takes_count {
                done.min(count - steps)
            } else {
                1
            };
            if self.ended {
                reason = "ended";
                break;
            }
            if takes_count {
                break;
            }
            if Instant::now() >= deadline {
                reason = "time_limit";
                break;
            }
        }
        last.retain(|name, _| !["machine", "frame", "state", "running"].contains(&name.as_str()));
        last.insert("steps".into(), steps.into());
        last.insert("stop_reason".into(), reason.into());
        Ok(last)
    }

    /// `arcl_key` or `arcl_joypad`. A tap of a worker holds for `frames` (default
    /// 2) and lets go one frame before it ends: `frames` of ARCL and one of
    /// `arcl_run`, as ARCL's tap advances exactly `frames`.
    fn press(
        &mut self,
        client: &mut VmClient,
        method: &str,
        tool: &str,
        mut args: Value,
        params: &Body,
    ) -> Result<Body, CallError> {
        self.need(tool, method)?;
        let action = params
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| refused("`action` is required"))?;
        args["action"] = action.into();
        let mut used = 0;
        if action == "tap" {
            let hold = params.get("frames").and_then(Value::as_u64).unwrap_or(2);
            args["frames"] = hold.clamp(1, 3600).into();
        }
        let said = self.tool(client, tool, args.clone(), self.call)?.payload;
        used += said.get("frames_used").and_then(Value::as_u64).unwrap_or(0);
        let mut answer = args.as_object().cloned().unwrap_or_default();
        if let Some(name) = said.get("key").or(said.get("button")) {
            let field = if tool == "arcl_key" { "key" } else { "button" };
            answer.insert(field.into(), name.clone());
        }
        if action == "tap" && !self.ended {
            let after = self.run(client, 1, None)?;
            used += after["frames_used"].as_u64().unwrap_or(0);
        }
        answer.remove("frames");
        answer.insert("frames_used".into(), used.into());
        if self.ended {
            answer.insert("cut_short".into(), "ended".into());
        }
        Ok(answer)
    }

    fn lines(&mut self, client: &mut VmClient, method: &str) -> Result<Vec<String>, CallError> {
        self.need("arcl_console_read", method)?;
        let said = self
            .tool(client, "arcl_console_read", json!({}), SHORT)?
            .payload;
        let lines = said.get("lines").and_then(Value::as_array);
        Ok(lines
            .into_iter()
            .flatten()
            .map(|line| line.as_str().unwrap_or_default().to_string())
            .collect())
    }

    /// The picture as the server encodes it, to compare only.
    fn picture(&mut self, client: &mut VmClient) -> Result<Option<String>, CallError> {
        if !self.has("arcl_screenshot") {
            return Ok(None);
        }
        let said = self.tool(client, "arcl_screenshot", json!({}), SHORT)?;
        Ok(said.pictures.into_iter().next())
    }

    fn look(&mut self, client: &mut VmClient, picture: bool) -> Result<Look, CallError> {
        let lines = if self.has("arcl_console_read") {
            self.lines(client, "worker.mark")?
        } else {
            Vec::new()
        };
        let picture = if picture { self.picture(client)? } else { None };
        Ok(Look { lines, picture })
    }

    /// The first condition that holds now, and the line that it is about.
    fn holds(
        &mut self,
        client: &mut VmClient,
        conditions: &[Condition],
        picture: Option<&String>,
    ) -> Result<Option<(&'static str, Option<String>)>, CallError> {
        let texts = conditions
            .iter()
            .any(|one| matches!(one, Condition::ConsoleMatch(_) | Condition::NewText(_)));
        let lines = if texts {
            self.lines(client, "vm.wait_until")?
        } else {
            Vec::new()
        };
        for condition in conditions {
            match condition {
                Condition::ConsoleMatch(needle) => {
                    if let Some(line) = lines.iter().find(|line| line.contains(needle.as_str())) {
                        return Ok(Some(("console_match", Some(line.clone()))));
                    }
                }
                Condition::NewText(needle) => {
                    let new = new_lines(&lines, &self.before_wait.lines);
                    if let Some(line) = new.into_iter().find(|line| line.contains(needle.as_str()))
                    {
                        return Ok(Some(("text", Some(line.clone()))));
                    }
                }
                Condition::JobExit if self.ended => return Ok(Some(("job_exit", None))),
                Condition::Changed => {
                    if picture.is_some() && picture != self.before_wait.picture.as_ref() {
                        return Ok(Some(("changed", None)));
                    }
                }
                Condition::Still { frames, exact } if self.still.frames(*exact) >= *frames => {
                    let name = if *exact { "screen_stable" } else { "still" };
                    return Ok(Some((name, None)));
                }
                _ => {}
            }
        }
        Ok(None)
    }

    fn wait_until(&mut self, client: &mut VmClient, params: &Body) -> Result<Body, CallError> {
        let conditions = conditions(params)?;
        let pictures = conditions.iter().any(Condition::needs_picture);
        if pictures && !self.has("arcl_screenshot") {
            return Err(unsupported(
                "vm.wait_until",
                "the server has no arcl_screenshot",
            ));
        }
        let first = params.get("continue") != Some(&Value::Bool(true));
        if first {
            self.wait_from = self.frame;
            self.still = Stillness::default();
            if !params.contains_key("any") {
                self.before_wait = self.look(client, pictures)?;
            }
        }
        let most = params
            .get("max_frames")
            .and_then(Value::as_u64)
            .unwrap_or(u64::MAX);
        let slice = params
            .get("slice_ms")
            .and_then(Value::as_u64)
            .map(Duration::from_millis);
        let slice_end = slice.map(|slice| Instant::now() + slice);
        let deadline = Instant::now() + self.call;
        // A virtual timeout is in the frames of the real machine.
        let timeout = &params.get("timeout").cloned().unwrap_or_default();
        let fps = self.status["fps"]
            .as_f64()
            .filter(|fps| *fps > 0.0)
            .unwrap_or(60.0);
        let virtual_frames = (timeout["clock"] == "virtual")
            .then(|| timeout["seconds"].as_f64())
            .flatten()
            .map(|seconds| (seconds * fps).ceil() as u64);
        // One text to find, and nothing to look at: ARCL finds it itself.
        let one_text = match conditions.as_slice() {
            [Condition::ConsoleMatch(text) | Condition::NewText(text)] => Some(text.clone()),
            _ => None,
        };
        // Each picture to stand still is looked at LOOKS times in its frames.
        let every = conditions
            .iter()
            .filter_map(|one| match one {
                Condition::Still { frames, .. } => Some((frames / LOOKS).max(1)),
                _ => None,
            })
            .min()
            .unwrap_or(1);
        let mut used = 0u64;
        let mut picture = self.still.last.clone();
        let (matched, reason, line) = loop {
            if let Some((name, line)) = self.holds(client, &conditions, picture.as_ref())? {
                break (true, name, line);
            }
            if self.ended {
                break (false, "ended", None);
            }
            if used >= most {
                break (false, "frames", None);
            }
            if used > 0 && slice_end.is_some_and(|end| Instant::now() >= end) {
                break (false, "slice", None);
            }
            if Instant::now() >= deadline {
                break (false, "time_limit", None);
            }
            let went = self.frame.saturating_sub(self.wait_from);
            if virtual_frames.is_some_and(|limit| went >= limit) {
                break (false, "virtual_time_limit", None);
            }
            let left = virtual_frames.map_or(u64::MAX, |limit| limit - went);
            let frames = match (&one_text, pictures) {
                (Some(_), false) => (most - used).min(left).min(36_000),
                _ => every.min(most - used).min(left),
            };
            let said = self.run(client, frames, one_text.as_deref())?;
            used += said["frames_used"].as_u64().unwrap_or(0);
            if said["stop_reason"] == "text_match" {
                let line = said["matched_line"].as_str().map(str::to_string);
                let name = match conditions[0] {
                    Condition::ConsoleMatch(_) => "console_match",
                    _ => "text",
                };
                break (true, name, line);
            }
            if said["stop_reason"] == "breakpoint" {
                break (false, "breakpoint", None);
            }
            if pictures {
                picture = self.picture(client)?;
                let went = said["frames_used"].as_u64().unwrap_or(frames);
                self.still.saw(picture.clone(), went);
            }
        };
        let mut answer = body(json!({
            "matched": matched, "stop_reason": reason, "frames_used": used,
        }));
        if let Some(line) = line {
            answer.insert("matched_line".into(), line.into());
        }
        Ok(answer)
    }

    fn capture(&mut self, client: &mut VmClient, params: &Body) -> Result<Body, CallError> {
        self.need("arcl_screenshot", "vm.screen.capture")?;
        let mut args = params.clone();
        args.retain(|name, _| ["x", "y", "w", "h", "scale"].contains(&name.as_str()));
        args.insert("inline".into(), true.into());
        let said = self.tool(client, "arcl_screenshot", Value::Object(args), SHORT)?;
        let data = said
            .pictures
            .into_iter()
            .next()
            .ok_or_else(|| refused("the server gave no picture"))?;
        let bytes = decode_base64(&data).ok_or_else(|| refused("the picture is no base64"))?;
        let payload = said.payload;
        let mut answer = Body::new();
        for name in [
            "source_width",
            "source_height",
            "width",
            "height",
            "x",
            "y",
            "w",
            "h",
            "scale",
        ] {
            if let Some(value) = payload.get(name) {
                answer.insert(name.into(), value.clone());
            }
        }
        answer.insert("bytes".into(), bytes.len().into());
        answer.insert("untrusted_data".into(), true.into());
        if let Some(name) = params.get("path").and_then(Value::as_str) {
            if !is_file_name(name) {
                return Err(refused(format!("`{name}` is no plain file name")));
            }
            fs::write(self.out.join(name), &bytes)
                .map_err(|e| refused(format!("the picture could not be saved: {e}")))?;
            answer.insert("path".into(), name.into());
        }
        if params.get("inline") != Some(&Value::Bool(false)) {
            answer.insert("png_base64".into(), data.into());
        }
        Ok(answer)
    }

    /// Saves to the hub's own slot, and gives the bytes of its file.
    fn keep(&mut self, client: &mut VmClient) -> Result<Body, CallError> {
        self.need("arcl_save_state", "worker.state")?;
        let args = json!({"slot": AUTO_SLOT});
        let said = self
            .tool(client, "arcl_save_state", args, self.call)?
            .payload;
        let path = self.slot_file(&said)?;
        let bytes = read_state(&path)?;
        client.set_body(bytes);
        Ok(body(json!({"program": self.program(), "slot": AUTO_SLOT})))
    }

    /// The file that a server says it keeps a slot in.
    fn slot_file(&self, said: &Body) -> Result<PathBuf, CallError> {
        let path = said.get("path").and_then(Value::as_str).map(PathBuf::from);
        path.filter(|path| path.is_absolute() && path.is_file())
            .ok_or_else(|| {
                refused(format!(
                    "the {} server does not say in which file of this computer it keeps a state, so the hub can not keep one",
                    self.machine
                ))
            })
    }

    /// Goes on from a state that [`Self::keep`] gave: the server makes its slot
    /// file, the hub writes the state there, and the server loads it.
    fn resume(&mut self, client: &mut VmClient, file: &Path) -> Result<Body, CallError> {
        self.need("arcl_load_state", "worker.resume")?;
        self.need("arcl_save_state", "worker.resume")?;
        let whole = read_state(file)?;
        let line = whole.iter().position(|byte| *byte == b'\n');
        let state = &whole[line.map_or(0, |at| at + 1)..];
        let args = json!({"slot": RESUME_SLOT});
        let said = self
            .tool(client, "arcl_save_state", args.clone(), self.call)?
            .payload;
        let path = self.slot_file(&said)?;
        fs::write(&path, state).map_err(|e| refused(format!("host: {e}")))?;
        self.tool(client, "arcl_load_state", args, self.call)?;
        let console = match self.has("arcl_console_read") {
            true => self.lines(client, "worker.resume")?.join("\n"),
            false => String::new(),
        };
        Ok(body(json!({"program": self.program(), "console": console})))
    }

    /// `vm.arcl.call`: any tool of the server, as it answers.
    fn raw(&mut self, client: &mut VmClient, params: &Body) -> Result<Body, CallError> {
        let tool = params
            .get("tool")
            .and_then(Value::as_str)
            .ok_or_else(|| refused("`tool` is required"))?;
        if !self.has(tool) {
            let mut names = self.tool_names();
            names.truncate(80);
            return Err(refused(format!(
                "the {} server has no tool `{tool}`; it has {}",
                self.machine,
                names.join(", ")
            )));
        }
        let args = params.get("args").cloned().unwrap_or_else(|| json!({}));
        let said = self.tool(client, tool, args, self.call)?;
        let mut answer = body(json!({
            "tool": tool,
            "result": said.payload,
            "untrusted_data": true,
        }));
        let mut pictures = said.pictures.into_iter();
        if let Some(first) = pictures.next() {
            answer.insert("png_base64".into(), first.into());
        }
        let more: Vec<Value> = pictures.map(|data| json!({"png_base64": data})).collect();
        if !more.is_empty() {
            answer.insert("more_pictures".into(), more.into());
        }
        Ok(answer)
    }
}

fn body(value: Value) -> Body {
    match value {
        Value::Object(body) => body,
        _ => Body::new(),
    }
}

fn read_state(path: &Path) -> Result<Vec<u8>, CallError> {
    let length = fs::metadata(path)
        .map_err(|e| refused(format!("host: {e}")))?
        .len();
    if length > MOST_STATE {
        return Err(refused("the state is larger than 256 MiB"));
    }
    fs::read(path).map_err(|e| refused(format!("host: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_as_arcl_has_them() {
        assert_eq!(key_name("Enter"), "return");
        assert_eq!(key_name("XF1"), "xf1");
        assert!(is_slot("a-b_9") && !is_slot("clone_x.xnr") && !is_slot(""));
        assert!(is_file_name("shot.png") && !is_file_name("../x") && !is_file_name(".x"));
    }

    #[test]
    fn what_is_new_is_what_there_is_more_of() {
        let lines = |text: &str| text.lines().map(str::to_string).collect::<Vec<_>>();
        let before = lines("A>\nok\n");
        let now = lines("A>\nok\nok\nhello\n");
        assert_eq!(
            new_lines(&now, &before),
            [&"ok".to_string(), &"hello".to_string()]
        );
    }

    #[test]
    fn a_cursor_that_blinks_is_still_unless_exact() {
        let mut still = Stillness::default();
        let [a, b, c] = ["a", "b", "c"].map(|one| Some(one.to_string()));
        for picture in [&a, &b, &a, &b, &a] {
            still.saw(picture.clone(), 5);
        }
        assert_eq!((still.frames(false), still.frames(true)), (20, 0));
        still.saw(a.clone(), 5);
        assert_eq!(still.frames(true), 5);
        still.saw(c, 5);
        assert_eq!((still.frames(false), still.frames(true)), (0, 0));
        still.saw(a, 5);
        assert_eq!(still.frames(false), 5);
    }

    #[test]
    fn base64_is_read() {
        assert_eq!(decode_base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(
            decode_base64("iVBORw0KGgo=").unwrap()[..4],
            [0x89, b'P', b'N', b'G']
        );
        assert!(decode_base64("a*b").is_none());
    }
}
