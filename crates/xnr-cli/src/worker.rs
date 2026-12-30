//! `xnr worker`: JSON-RPC 2.0 over stdio worker driving one virtual X68000
//! instance for the XNR HLE Service Platform (`hp1_worker`).
//!
//! Every response includes `vm_id`, `vm_virtual_cycles`, and `vm_frame`.
//!
//! The hub cuts a long call into slices, to do other things between them. The
//! first slice is an ordinary call with few frames. With `"continue": true`
//! `vm.run_frames` and `vm.wait_until` go on with that call: a virtual timeout
//! counts from its beginning, and so does a screen that stands still. `slice_ms`
//! ends a slice after that much real time too, with `stop_reason` `slice`.
//!
//! For a person who plays, `vm.run_frames` has `live`:
//!
//! ```text
//! "events":  [[WHO, "k", NUMBER, down], [WHO, "p", PORT, held], [WHO, "m", dx, dy],
//!             [WHO, "b", held], [WHO, "gone"]]
//! "release": true    let go of all that persons hold, and forget what waits
//! "picture": true    the picture, if it is not the one that was sent last
//! "sound":   true    what the machine played since the last call that asked for it
//! ```
//!
//! The answer then has `body_bytes`, and that many bytes follow its line: the sound
//! and the picture, each as `xnr play` sends it or not there. `sound_bytes` of them
//! are the sound. The first call hears only what it does itself, and so does one
//! after frames for which there was a call without `sound`. `frames` may be 0. An
//! event that undoes another one of the same frame waits for the frame after it.
//!
//! For the hub, which keeps where a machine was, `worker.state` gives the state in
//! `body_bytes`, and `worker.resume` starts `path`, a program with its arguments, and
//! goes on from the state that `file` has after its first line. That counts no
//! frame. When the state is refused, the program is at its beginning.
//!
//! For `vm.act`, which the hub makes of many calls: `worker.mark` keeps how the
//! screen is now, `vm.wait_until` with `any` compares with that and ends with the
//! first condition of the list that is so, and `worker.text` gives the text that
//! is there, or with `new` what was not there at the mark with `start`.
//!
//! For recordings ([`tape`](crate::tape)): `worker.record` notes from now on what the
//! machine is told, or with `path` from the start of that program. `worker.record_end`
//! gives what is to be checked as `tape` and the events in `body_bytes`. `worker.replay`
//! starts `path`, goes on from the state in `file` if there is one, and has each frame
//! after that do what `folder` has, until `stop_reason` is `replayed`, `differs` or
//! `until_frame`, or `worker.replay_end` lets go of what it holds. While there is one
//! or the other, each answer says in `tape` how far that is. Other programs and other
//! states end both.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, File};
use std::io::{self, BufRead, Read, Write};
use std::ops::ControlFlow::Break;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use xnr_kernel::{Control, InputEvent, Picture, Running, ScriptEnd, StateError, Watcher};
use xnr_observe::Recent;
use xnr_sound::Synth;

use crate::mcp::{keys, png};
use crate::play::{picture_message, sound_message, undoes};
use crate::result;
use crate::shell::{prepare_watched_optional, refuse, why};
use crate::tape::{Recording, Replay, Tape};
use crate::{write_out, write_out_with};

/// Room for the 16 MiB of a file in base64.
const LINE_MAX_BYTES: u64 = 24 << 20;
const CALLS_CAP: usize = 20_000;
const DOTS_CAP: usize = 4_000_000;
const SAVED_CAP: u64 = 256 << 20;
const FILE_READ_CAP: u64 = 16 << 20;
const CYCLES_PER_SECOND: f64 = 10_000_000.0;

type Body = Map<String, Value>;

struct WorkerConfig {
    vm_id: String,
    out: Option<PathBuf>,
    drive_folder: Option<PathBuf>,
    drive_writable: bool,
    xnrsvc: bool,
    call_limit: Duration,
    path: Option<String>,
    before: Vec<String>,
    session_args: Vec<String>,
}

struct WorkerState<'a> {
    running: Option<Running<'a>>,
    line: Option<String>,
    base_frame: u64,
    control: Control,
    end: Option<ScriptEnd>,
    held: keys::Held,
    recent: Rc<RefCell<Recent>>,
    /// How long each file is that was made in `--out`.
    saved: BTreeMap<String, u64>,
    /// When the call began that a slice goes on with.
    began_at: u64,
    still: Still,
    /// For what is to be new or to change in a wait.
    before_wait: Look,
    /// The text before `vm.act` began.
    before_act: Lines,
    people: People,
    /// The picture that was sent last to who looks on.
    shown: Option<Picture>,
    /// Makes the sound for who plays, as long as each `live` asks for it.
    ear: Option<Synth>,
    /// The time of the machine when the ear began to rest.
    rests: Option<u64>,
    /// Never both.
    recording: Option<Recording>,
    replay: Option<Replay>,
}

/// What persons do on the page of the hub. What each of them holds is kept apart,
/// so that nobody lets go of what another one holds. Their keys are in
/// [`keys::Held`] with their name before the number.
#[derive(Default)]
struct People {
    coming: VecDeque<(String, Act)>,
    /// What the machine has heard since the last frame.
    told: Vec<InputEvent>,
    hold: BTreeMap<String, Switches>,
}

#[derive(Default)]
struct Switches {
    pads: [u8; 2],
    buttons: u8,
}

#[derive(Clone, Copy)]
enum Act {
    Key(u8, bool),
    Pad(usize, u8),
    Move(i16, i16),
    Buttons(u8),
    Gone,
}

/// From here on are keys that say only once that they are down.
const NO_REPEAT: u8 = 0x5A;

fn acts(events: &Value) -> Result<Vec<(String, Act)>, String> {
    let Some(events) = events.as_array() else {
        return Ok(Vec::new());
    };
    let act = |event: &Value| {
        let who = event[0].as_str()?.to_string();
        let byte = |at: usize| u8::try_from(event[at].as_u64()?).ok();
        let way = |at: usize| i16::try_from(event[at].as_i64()?).ok();
        let act = match event[1].as_str()? {
            "k" => Act::Key(
                byte(2).filter(|n| (1..0x80).contains(n))?,
                event[3].as_bool()?,
            ),
            "p" => Act::Pad(byte(2).filter(|port| *port < 2)?.into(), byte(3)?),
            "m" => Act::Move(way(2)?, way(3)?),
            "b" => Act::Buttons(byte(2)?),
            "gone" => Act::Gone,
            _ => return None,
        };
        Some((who, act))
    };
    let events: Option<Vec<_>> = events.iter().map(act).collect();
    events.ok_or_else(|| "`live.events` has something that is no event".into())
}

/// A picture, and where the text cursor is that was left out of it.
type Seen = Option<(Picture, Option<(usize, usize)>)>;

/// How long it has been so: for a screen that is the same, and for a program that
/// waits for a key.
#[derive(Default)]
struct Still {
    frames: u64,
    picture: Seen,
    waits: u64,
}

/// What a wait compares the screen with.
#[derive(Default)]
struct Look {
    lines: Lines,
    picture: Seen,
}

/// Frames in a row in which a program waits for a key, until it is `ready`. In
/// one frame it may take a key that has just come.
const READY_FRAMES: u64 = 2;

enum Condition {
    /// These three are what they have always been, as macros count on them.
    Still {
        frames: u64,
        with_cursor: bool,
    },
    ConsoleMatch(String),
    JobExit,
    Cycles(u64),
    Ready,
    NewText(String),
    Changed,
}

/// `condition` as clients give it, or the list `any` of `vm.act`.
fn conditions(params: &Body) -> Result<Vec<Condition>, String> {
    let number = |name: &str| params.get(name).and_then(Value::as_u64);
    let value = |cond: &str| {
        let value = params.get("value").and_then(Value::as_str);
        value
            .map(str::to_string)
            .ok_or_else(|| format!("{cond} requires `value`"))
    };
    if let Some(any) = params.get("any").and_then(Value::as_array) {
        let one = |one: &Value| match (one.as_str(), &one["text"], &one["still"]) {
            (Some("ready"), ..) => Some(Condition::Ready),
            (Some("changed"), ..) => Some(Condition::Changed),
            (_, Value::String(text), _) => Some(Condition::NewText(text.clone())),
            (_, _, Value::Number(frames)) => Some(Condition::Still {
                frames: frames.as_u64()?.max(1),
                with_cursor: false,
            }),
            _ => None,
        };
        let all: Option<Vec<_>> = any.iter().map(one).collect();
        return all.ok_or_else(|| "`any` has something that is no condition".into());
    }
    let cond = params
        .get("condition")
        .and_then(Value::as_str)
        .ok_or("`condition` is required")?;
    let still = |frames: u64, with_cursor| Condition::Still {
        frames: number("stable_frames").unwrap_or(frames).max(1),
        with_cursor,
    };
    Ok(vec![match cond {
        "screen_stable" => still(5, true),
        "console_match" => Condition::ConsoleMatch(value(cond)?),
        "job_exit" => Condition::JobExit,
        "virtual_cycles" => Condition::Cycles(
            number("target_cycles").ok_or("virtual_cycles requires `target_cycles`")?,
        ),
        "ready" => Condition::Ready,
        "text" => Condition::NewText(value(cond)?),
        "still" => still(30, false),
        "changed" => Condition::Changed,
        _ => return Err(format!("unsupported wait condition `{cond}`")),
    }])
}

/// Why keys were not held or typed to their end, if so.
fn cut(reasons: [&'static str; 2]) -> Option<&'static str> {
    let cuts = |reason: &&str| matches!(*reason, "ended" | "time_limit");
    reasons.into_iter().find(cuts)
}

fn with_cut(mut body: Body, reason: Option<&str>) -> Body {
    if let Some(reason) = reason {
        body.insert("cut_short".into(), reason.into());
    }
    body
}

/// The text screen at some time.
#[derive(Default, Clone)]
struct Lines {
    lines: Vec<String>,
    /// See [`Running::rolled`].
    rolled: u64,
    console: std::ops::Range<usize>,
}

impl Lines {
    fn of(running: &mut Running) -> Self {
        let (rolled, console) = running.rolled();
        Self {
            lines: running.text(),
            rolled,
            console,
        }
    }

    /// The lines that were not there before. Those that only went up with the
    /// others are not new. A command that is given twice can leave the very same
    /// screen, and what it said the second time is new all the same.
    fn new_since(&self, before: &Lines) -> Vec<&String> {
        let rolled = self.rolled.saturating_sub(before.rolled);
        let rolled = usize::try_from(rolled).unwrap_or(usize::MAX);
        let was = |up: usize, row: usize| {
            let from = if self.console.contains(&row) {
                let from = row.saturating_add(up);
                Some(from).filter(|from| self.console.contains(from))
            } else {
                Some(row)
            };
            let line = from.and_then(|from| before.lines.get(from));
            line.map_or("", String::as_str)
        };
        let rows = || self.lines.iter().enumerate();
        let same = |up: usize| {
            rows()
                .filter(|(row, line)| !line.is_empty() && was(up, *row) == *line)
                .count()
        };
        let up = if rolled > 0 {
            rolled
        } else {
            // A program can move them itself. Of ways that fit as well, that with
            // the least movement.
            let ways = 0..self.console.len().max(1);
            let best = ways.max_by_key(|up| (same(*up), std::cmp::Reverse(*up)));
            best.unwrap_or(0)
        };
        rows()
            .filter(|(row, line)| !line.is_empty() && was(up, *row) != *line)
            .map(|(_, line)| line)
            .collect()
    }
}

enum ControlFlow {
    Continue,
    Launch {
        request_id: Value,
        line: String,
        max_frames: u64,
        limits: Limits,
        start: Box<Start>,
    },
    Shutdown,
}

/// What there is to do with a program before its first frame.
#[derive(Default)]
struct Start {
    /// A file that has the state to go on from.
    state: Option<PathBuf>,
    record: bool,
    /// With the frame to stop at.
    replay: Option<(Tape, Option<u64>)>,
}

fn send_json(value: &Value) {
    write_out(&format!("{value}\n"));
}

fn send_result(id: &Value, mut body: Body, cfg: &WorkerConfig, st: &WorkerState<'_>) {
    stamp(&mut body, cfg, st);
    send_json(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": Value::Object(body),
    }));
}

fn send_error(id: &Value, code: i32, message: &str, cfg: &WorkerConfig, st: &WorkerState<'_>) {
    let mut data = Body::new();
    stamp(&mut data, cfg, st);
    send_json(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
            "data": Value::Object(data),
        }
    }));
}

fn stamp(body: &mut Body, cfg: &WorkerConfig, st: &WorkerState<'_>) {
    let (cycles, frame, state_str) = match (&st.running, &st.end) {
        (None, _) => (0u64, 0u64, "idle"),
        (Some(r), Some(_)) => (
            r.elapsed(),
            r.frames().saturating_sub(st.base_frame),
            "ended",
        ),
        (Some(r), None) => (
            r.elapsed(),
            r.frames().saturating_sub(st.base_frame),
            "paused",
        ),
    };
    body.insert("vm_id".into(), cfg.vm_id.clone().into());
    body.insert("vm_virtual_cycles".into(), cycles.into());
    body.insert("vm_frame".into(), frame.into());
    body.insert("state".into(), state_str.into());
    if let Some(end) = &st.end {
        body.insert("end".into(), why(end).into());
        if let ScriptEnd::Exited(code) = end {
            body.insert("exit_code".into(), (*code).into());
        }
    }
    if let Some(running) = &st.running {
        let recording = st.recording.as_ref().map(|one| one.told(running));
        let replay = st.replay.as_ref().map(|one| one.told(running));
        if let Some(told) = recording.or(replay) {
            body.insert("tape".into(), told);
        }
    }
}

fn read_line_json(input: &mut impl BufRead) -> Option<Result<Value, &'static str>> {
    loop {
        let mut line = Vec::new();
        match input
            .by_ref()
            .take(LINE_MAX_BYTES)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => return None,
            Ok(_) => {}
        }
        if line.len() as u64 == LINE_MAX_BYTES && !line.ends_with(b"\n") {
            while !line.ends_with(b"\n") {
                line.clear();
                match input
                    .by_ref()
                    .take(LINE_MAX_BYTES)
                    .read_until(b'\n', &mut line)
                {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            return Some(Err("request line exceeds 24 MiB"));
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        return Some(serde_json::from_slice(&line).map_err(|_| "invalid JSON"));
    }
}

fn obj(value: Value) -> Body {
    match value {
        Value::Object(m) => m,
        _ => Body::new(),
    }
}

fn hex_u32(v: impl Into<u32>) -> Value {
    format!("0x{:x}", v.into()).into()
}

fn out_file(cfg: &WorkerConfig, name: &str) -> Result<PathBuf, String> {
    let Some(folder) = &cfg.out else {
        return Err("operation requires worker started with --out FOLDER".into());
    };
    let ok_char = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b);
    let stem = name.split('.').next().unwrap_or_default();
    let is_dev = ["con", "prn", "aux", "nul"].contains(&&*stem.to_ascii_lowercase())
        || (stem.len() == 4 && ["com", "lpt"].contains(&&*stem[..3].to_ascii_lowercase()));
    if name.is_empty()
        || name.len() > 100
        || stem.is_empty()
        || name.ends_with('.')
        || !name.bytes().all(ok_char)
        || is_dev
    {
        return Err("file name must be plain ASCII letters, digits, '.', '_', '-'".into());
    }
    Ok(folder.join(name))
}

fn resolve_drive_path(cfg: &WorkerConfig, rel: &str) -> Result<PathBuf, String> {
    let Some(root) = &cfg.drive_folder else {
        return Err("drive A: is a disk image; vm.file.* works only when it is a folder".into());
    };
    if rel.contains(':') || rel.starts_with(['/', '\\']) {
        return Err("path must be relative to the drive root".into());
    }
    let mut cur = root.clone();
    for comp in Path::new(rel).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(part) => {
                cur.push(part);
                if let Ok(meta) = fs::symlink_metadata(&cur) {
                    if meta.file_type().is_symlink() {
                        return Err("symbolic links are not permitted".into());
                    }
                }
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("path escapes drive root".into());
            }
        }
    }
    Ok(cur)
}

/// When a call ends that is not over by itself.
#[derive(Clone, Copy)]
struct Limits {
    deadline: Instant,
    virtual_cycles: Option<u64>,
    /// Real time for a slice, which has a frame in any case.
    slice: Option<Duration>,
}

impl Limits {
    fn until(deadline: Instant) -> Self {
        Self {
            deadline,
            virtual_cycles: None,
            slice: None,
        }
    }

    fn slice_end(&self) -> Option<Instant> {
        self.slice.map(|slice| Instant::now() + slice)
    }
}

fn parse_timeout(params: &Body, cfg: &WorkerConfig) -> Result<Limits, String> {
    let slice = params.get("slice_ms").and_then(Value::as_u64);
    let limits = |real: Duration, virtual_cycles| Limits {
        deadline: Instant::now() + real,
        virtual_cycles,
        slice: slice.map(Duration::from_millis),
    };
    let hard_max = cfg.call_limit;
    let Some(timeout) = params.get("timeout") else {
        return Ok(limits(hard_max, None));
    };
    let Some(map) = timeout.as_object() else {
        return Err("`timeout` must be an object".into());
    };
    let clock = map.get("clock").and_then(Value::as_str).unwrap_or("");
    let seconds = map
        .get("seconds")
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && *s >= 0.1)
        .ok_or("`timeout.seconds` must be a finite number >= 0.1")?;
    match clock {
        "real" => {
            let req = Duration::from_secs_f64(seconds).min(hard_max);
            Ok(limits(req, None))
        }
        "virtual" => {
            let cycles = (seconds * CYCLES_PER_SECOND).ceil() as u64;
            Ok(limits(hard_max, Some(cycles)))
        }
        _ => Err("`timeout.clock` must be `real` or `virtual`".into()),
    }
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    const TABLE: [i8; 128] = {
        let mut t = [-1i8; 128];
        let mut i = 0u8;
        while i < 26 {
            t[(b'A' + i) as usize] = i as i8;
            t[(b'a' + i) as usize] = (i + 26) as i8;
            i += 1;
        }
        let mut d = 0u8;
        while d < 10 {
            t[(b'0' + d) as usize] = (d + 52) as i8;
            d += 1;
        }
        t[b'+' as usize] = 62;
        t[b'/' as usize] = 63;
        t
    };
    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !bytes.len().is_multiple_of(4) {
        return Err("invalid base64 length".into());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.as_chunks::<4>().0 {
        let mut vals = [0u32; 4];
        let mut pad = 0usize;
        for (idx, &b) in chunk.iter().enumerate() {
            if b == b'=' && idx >= 2 {
                pad += 1;
                vals[idx] = 0;
            } else if b < 128 && TABLE[b as usize] >= 0 {
                if pad > 0 {
                    return Err("invalid base64 padding".into());
                }
                vals[idx] = TABLE[b as usize] as u32;
            } else {
                return Err("invalid base64 character".into());
            }
        }
        let triple = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
        out.push(((triple >> 16) & 0xFF) as u8);
        if pad < 2 {
            out.push(((triple >> 8) & 0xFF) as u8);
        }
        if pad == 0 {
            out.push((triple & 0xFF) as u8);
        }
    }
    Ok(out)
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

fn enlarged(
    pixels: &[u16],
    width: usize,
    (x, y, w, h): (usize, usize, usize, usize),
    scale: usize,
) -> Vec<[u8; 3]> {
    let mut dots = Vec::with_capacity(w * h * scale * scale);
    for row in 0..h * scale {
        let line = &pixels[(y + row / scale) * width + x..][..w];
        for column in 0..w * scale {
            dots.push(colour(line[column / scale]));
        }
    }
    dots
}

impl<'a> WorkerState<'a> {
    fn new(
        running: Option<Running<'a>>,
        line: Option<String>,
        recent: Rc<RefCell<Recent>>,
    ) -> Self {
        let base_frame = running.as_ref().map_or(0, Running::frames);
        Self {
            running,
            line,
            base_frame,
            control: Control::default(),
            end: None,
            held: keys::Held::default(),
            recent,
            saved: BTreeMap::new(),
            began_at: 0,
            still: Still::default(),
            before_wait: Look::default(),
            before_act: Lines::default(),
            people: People::default(),
            shown: None,
            ear: None,
            rests: None,
            recording: None,
            replay: None,
        }
        .begun()
    }

    fn begun(mut self) -> Self {
        self.begin(&Body::new());
        self
    }

    /// A call begins, or with `continue` goes on.
    fn begin(&mut self, params: &Body) {
        if params.get("continue") != Some(&Value::Bool(true)) {
            self.began_at = self.running.as_ref().map_or(0, Running::elapsed);
            self.still = Still::default();
        }
    }

    fn require_alive(&mut self) -> Result<&mut Running<'a>, String> {
        if let Some(end) = &self.end {
            return Err(format!("program already ended ({})", why(end)));
        }
        self.running
            .as_mut()
            .ok_or_else(|| "no program is running; call vm.app.run first".to_string())
    }

    /// The machine hears something. There is no other way for it to do so.
    fn tell(&mut self, event: InputEvent) {
        if let Some(running) = self.running.as_mut() {
            running.act(event);
            if let Some(recording) = &mut self.recording {
                recording.heard(running, event);
            }
        }
    }

    /// One frame of the machine, which is there.
    fn advance(&mut self) -> Result<(), ScriptEnd> {
        let running = self.running.as_mut().expect("a program is there");
        let done = running.frame(&self.control);
        if let Some(recording) = &mut self.recording {
            recording.went(running, done.is_err());
        }
        done
    }

    fn start_recording(&mut self) -> Result<(), String> {
        if self.recording.is_some() || self.replay.is_some() {
            return Err("there is a recording or a replay already".into());
        }
        let running = self.require_alive()?;
        running.renew_screen();
        self.recording = Some(Recording::new(running));
        Ok(())
    }

    /// Lets go of what the replay holds.
    fn end_replay(&mut self) {
        let held = self.replay.take().map(Replay::let_go).unwrap_or_default();
        if self.end.is_none() {
            held.into_iter().for_each(|event| self.tell(event));
        }
    }

    fn run_frames_bounded(
        &mut self,
        max_frames: u64,
        limits: Limits,
    ) -> Result<(u64, &'static str), String> {
        let start_cycles = self.began_at;
        let slice_end = limits.slice_end();
        let mut used = 0u64;
        let reason = loop {
            if self.end.is_some() {
                break "ended";
            }
            if used >= max_frames {
                break "frames";
            }
            if used > 0 && slice_end.is_some_and(|end| Instant::now() >= end) {
                break "slice";
            }
            if Instant::now() >= limits.deadline {
                break "time_limit";
            }
            let Some(running) = self.running.as_mut() else {
                return Err("no program is running; call vm.app.run first".into());
            };
            if let Some(vlim) = limits.virtual_cycles {
                if running.elapsed().saturating_sub(start_cycles) >= vlim {
                    break "virtual_time_limit";
                }
            }
            if !self.people.coming.is_empty() {
                self.hear_people();
            }
            self.people.told.clear();
            if let (Some(replay), Some(running)) = (&mut self.replay, &mut self.running) {
                if let Break(why) = replay.before(running) {
                    break why;
                }
            }
            let done = self.advance();
            used += u64::from(done.is_ok());
            let ended = done.is_err();
            self.end = done.err();
            if let (Some(replay), Some(running)) = (&mut self.replay, &mut self.running) {
                if let Break(why) = replay.after(running, ended) {
                    break why;
                }
            }
            if ended {
                break "ended";
            }
        };
        Ok((used, reason))
    }

    /// What all hold of a stick.
    fn pad(&self, port: usize) -> u8 {
        let persons = self.people.hold.values();
        persons.fold(self.held.pads[port], |all, one| all | one.pads[port])
    }

    fn buttons(&self) -> u8 {
        let persons = self.people.hold.values();
        persons.fold(self.held.buttons, |all, one| all | one.buttons)
    }

    /// What persons did, up to what a program that looks once a frame would miss.
    fn hear_people(&mut self) {
        while let Some((who, act)) = self.people.coming.pop_front() {
            if let Act::Gone = act {
                // One thing after the other, as if they had let go of each.
                for event in self.held_by(&who).into_iter().rev() {
                    self.people.coming.push_front((who.clone(), event));
                }
                continue;
            }
            let (keys, hold) = (self.held.keys.clone(), self.people.hold.get(&who));
            let before = hold.map(|one| (one.pads, one.buttons)).unwrap_or_default();
            let Some(event) = self.does(&who, act) else {
                continue;
            };
            if undoes(event, &self.people.told) {
                self.held.keys = keys;
                let hold = self.people.hold.entry(who.clone()).or_default();
                (hold.pads, hold.buttons) = before;
                self.people.coming.push_front((who, act));
                return;
            }
            self.tell(event);
            self.people.told.push(event);
        }
    }

    /// Keeps what somebody holds now, and says what the machine hears of it.
    fn does(&mut self, who: &str, act: Act) -> Option<InputEvent> {
        match act {
            Act::Key(number, down) => {
                let name = format!("{who}/{number:02x}");
                let was = self.held.is_down(number);
                if down {
                    // The keyboard says it again and again while a key is down.
                    let again = self.held.keys.insert(name, number).is_some();
                    (!was || again && number < NO_REPEAT).then_some(InputEvent::Key(number))
                } else {
                    self.held.keys.remove(&name)?;
                    (!self.held.is_down(number)).then_some(InputEvent::Key(number | 0x80))
                }
            }
            Act::Pad(port, held) => {
                let was = self.pad(port);
                self.people.hold.entry(who.into()).or_default().pads[port] = held;
                let now = self.pad(port);
                (was != now).then_some(InputEvent::Joystick(port, now))
            }
            Act::Buttons(held) => {
                let was = self.buttons();
                self.people.hold.entry(who.into()).or_default().buttons = held;
                let now = self.buttons();
                (was != now).then_some(InputEvent::Buttons(now))
            }
            Act::Move(across, down) => Some(InputEvent::Move(across.into(), down.into())),
            Act::Gone => None,
        }
    }

    /// What lets go of all that somebody holds.
    fn held_by(&self, who: &str) -> Vec<Act> {
        let mine = |name: &str| {
            name.strip_prefix(who)
                .is_some_and(|rest| rest.starts_with('/'))
        };
        let keys = self.held.keys.iter().filter(|(name, _)| mine(name));
        let mut acts: Vec<Act> = keys.map(|(_, number)| Act::Key(*number, false)).collect();
        if let Some(hold) = self.people.hold.get(who) {
            let pads = (0..2).filter(|port| hold.pads[*port] != 0);
            acts.extend(pads.map(|port| Act::Pad(port, 0)));
            if hold.buttons != 0 {
                acts.push(Act::Buttons(0));
            }
        }
        acts
    }

    /// Nobody plays any more: at once, as there may be no frame after it.
    fn release_people(&mut self) {
        self.people.coming.clear();
        let mut who: Vec<String> = self.people.hold.keys().cloned().collect();
        let names = self
            .held
            .keys
            .keys()
            .filter_map(|name| name.split_once('/'));
        who.extend(names.map(|(who, _)| who.to_string()));
        who.sort_unstable();
        who.dedup();
        for who in who {
            for act in self.held_by(&who) {
                let event = self.does(&who, act);
                if let Some(event) = event {
                    self.tell(event);
                }
            }
        }
        self.people.hold.clear();
    }

    /// Hears the machine from now on, or rests. A chip does not say which notes it
    /// holds, so who goes on at the same moment goes on with the same ear.
    fn listen(&mut self, on: bool) {
        if !on {
            let now = self.running.as_ref().map(Running::elapsed);
            self.rests = now.filter(|_| self.ear.is_some());
            return;
        }
        self.rests = None;
        if let (None, Some(running)) = (&self.ear, self.running.as_mut()) {
            running.listen(true);
            self.ear = Some(Synth::new(running.elapsed()));
        }
    }

    /// Nobody hears what the machine does from here on.
    fn deafen(&mut self) {
        (self.ear, self.rests) = (None, None);
        if let Some(running) = self.running.as_mut() {
            running.listen(false);
        }
    }

    /// What was to be heard since the last time, up to now.
    fn heard(&mut self) -> Vec<u8> {
        let (Some(running), Some(ear)) = (self.running.as_mut(), self.ear.as_mut()) else {
            return Vec::new();
        };
        if self.rests.is_some() {
            return Vec::new();
        }
        let mut samples = Vec::new();
        ear.play(&running.sound(), running.elapsed(), &mut samples);
        if samples.is_empty() {
            return Vec::new();
        }
        sound_message(samples.iter().flatten().flat_map(|half| half.to_le_bytes()))
    }

    /// Some frames for a person, and what is to be seen and heard then.
    fn live(&mut self, params: &Body, limits: Limits) -> Result<(Body, Vec<u8>), String> {
        let live = &params["live"];
        let events = acts(&live["events"])?;
        if live["release"] == true {
            self.release_people();
        }
        self.people.coming.extend(events);
        self.listen(live["sound"] == true);
        let frames = params.get("frames").and_then(Value::as_u64).unwrap_or(1);
        let (used, reason) = match frames {
            // A service is about to press keys, and these were first.
            0 => {
                self.hear_people();
                (0, "frames")
            }
            _ => self.run_frames_bounded(frames, limits)?,
        };
        let mut shown = self.heard();
        let sound_bytes = shown.len();
        let short = self.end.is_some();
        if let Some(running) = self.running.as_mut().filter(|_| live["picture"] == true) {
            if short || running.frames() == self.base_frame {
                running.flush_screen();
            }
            let now = running.picture();
            if now != self.shown {
                if let Some(now) = &now {
                    let frame = running.frames().saturating_sub(self.base_frame);
                    shown.extend(picture_message(now, frame));
                }
                self.shown = now;
            }
        }
        let body = json!({
            "frames_used": used,
            "stop_reason": reason,
            "body_bytes": shown.len(),
            "sound_bytes": sound_bytes,
        });
        Ok((obj(body), shown))
    }

    /// That of a program that has ended is let go of as well.
    fn let_go_key(&mut self, name: &str, number: u8) -> Result<(), String> {
        if self.end.is_some() {
            self.held.keys.remove(name);
            return Ok(());
        }
        self.hold_key(name, number, false)
    }

    fn hold_key(&mut self, name: &str, number: u8, down: bool) -> Result<(), String> {
        let was = self.held.is_down(number);
        if down {
            self.held.keys.insert(name.to_string(), number);
        } else {
            self.held.keys.remove(name);
        }
        let is = self.held.is_down(number);
        if was != is {
            let up = if is { 0 } else { 0x80 };
            self.require_alive()?;
            self.tell(InputEvent::Key(number | up));
        }
        Ok(())
    }

    fn handle(
        &mut self,
        cfg: &WorkerConfig,
        id: &Value,
        method: &str,
        params: &Body,
    ) -> ControlFlow {
        let now = self.running.as_ref().map(Running::elapsed);
        if self.rests.is_some() && self.rests != now {
            self.deafen();
        }
        match method {
            "worker.ping" => {
                send_result(id, obj(json!({"ok": true})), cfg, self);
                ControlFlow::Continue
            }
            "worker.status" => {
                let (w, h, ram) = match self.running.as_mut() {
                    Some(r) => {
                        let ram = r.ram_len();
                        let (w, h) = r.picture().map_or((0, 0), |p| (p.width, p.height));
                        (w, h, ram)
                    }
                    None => (0, 0, 0),
                };
                send_result(
                    id,
                    obj(json!({
                        "server": format!("xnr-worker {}", env!("CARGO_PKG_VERSION")),
                        "program": self.line,
                        "ram_bytes": ram,
                        "width": w,
                        "height": h,
                        "writable": cfg.drive_writable,
                        "out_enabled": cfg.out.is_some(),
                    })),
                    cfg,
                    self,
                );
                ControlFlow::Continue
            }
            "worker.shutdown" => {
                send_result(id, obj(json!({"shutdown": true})), cfg, self);
                ControlFlow::Shutdown
            }
            "vm.app.run" => {
                let Some(path) = params.get("path").and_then(Value::as_str) else {
                    send_error(id, -32602, "`path` is required", cfg, self);
                    return ControlFlow::Continue;
                };
                let mut line = path.to_string();
                if let Some(args) = params.get("args").and_then(Value::as_array) {
                    for a in args {
                        if let Some(s) = a.as_str() {
                            line.push(' ');
                            line.push_str(s);
                        }
                    }
                }
                let max_frames = params
                    .get("max_frames")
                    .and_then(Value::as_u64)
                    .unwrap_or(600)
                    .min(36_000);
                let limits = match parse_timeout(params, cfg) {
                    Ok(t) => t,
                    Err(e) => {
                        send_error(id, -32602, &e, cfg, self);
                        return ControlFlow::Continue;
                    }
                };
                ControlFlow::Launch {
                    request_id: id.clone(),
                    line,
                    max_frames,
                    limits,
                    start: Box::default(),
                }
            }
            "worker.resume" => {
                let text = |name: &str| params.get(name).and_then(Value::as_str);
                let (Some(line), Some(file)) = (text("path"), text("file")) else {
                    send_error(id, -32602, "`path` and `file` are required", cfg, self);
                    return ControlFlow::Continue;
                };
                match parse_timeout(params, cfg) {
                    Ok(limits) => ControlFlow::Launch {
                        request_id: id.clone(),
                        line: line.into(),
                        max_frames: 0,
                        limits,
                        start: Box::new(Start {
                            state: Some(file.into()),
                            ..Start::default()
                        }),
                    },
                    Err(e) => {
                        send_error(id, -32602, &e, cfg, self);
                        ControlFlow::Continue
                    }
                }
            }
            "worker.record" | "worker.replay" => match self.tape(method, params, cfg) {
                Ok(Some((line, limits, start))) => ControlFlow::Launch {
                    request_id: id.clone(),
                    line,
                    max_frames: 0,
                    limits,
                    start: Box::new(start),
                },
                Ok(None) => {
                    send_result(id, obj(json!({"recording": true})), cfg, self);
                    ControlFlow::Continue
                }
                Err(e) => {
                    send_error(id, -32000, &e, cfg, self);
                    ControlFlow::Continue
                }
            },
            "worker.record_end" => {
                let recording = self.recording.take();
                match (recording, self.running.as_mut()) {
                    (Some(recording), Some(running)) => {
                        let (tape, events) = recording.write(running);
                        let mut body = obj(json!({"body_bytes": events.len()}));
                        stamp(&mut body, cfg, self);
                        body.insert("tape".into(), tape);
                        let line = json!({"jsonrpc": "2.0", "id": id, "result": body});
                        write_out_with(&format!("{line}\n"), events.as_bytes());
                    }
                    _ => send_error(id, -32000, "nothing is recorded", cfg, self),
                }
                ControlFlow::Continue
            }
            "worker.replay_end" => {
                self.end_replay();
                send_result(id, obj(json!({"replay": false})), cfg, self);
                ControlFlow::Continue
            }
            "worker.mark" | "worker.text" => {
                let done = match method {
                    "worker.mark" => self.mark(params),
                    _ => self.text_after(params),
                };
                match done {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "worker.state" => {
                let state = self
                    .require_alive()
                    .and_then(|running| running.save().map_err(|e| e.to_string()));
                match state {
                    Ok(state) => {
                        let mut body = obj(json!({
                            "body_bytes": state.len(),
                            "program": self.line,
                        }));
                        stamp(&mut body, cfg, self);
                        let line = json!({"jsonrpc": "2.0", "id": id, "result": body});
                        write_out_with(&format!("{line}\n"), &state);
                    }
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.run_frames" => {
                let frames = params
                    .get("frames")
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .clamp(1, 36_000);
                let limits = match parse_timeout(params, cfg) {
                    Ok(t) => t,
                    Err(e) => {
                        send_error(id, -32602, &e, cfg, self);
                        return ControlFlow::Continue;
                    }
                };
                self.begin(params);
                if params.contains_key("live") {
                    match self.live(params, limits) {
                        Ok((mut body, shown)) => {
                            stamp(&mut body, cfg, self);
                            let line = json!({"jsonrpc": "2.0", "id": id, "result": body});
                            write_out_with(&format!("{line}\n"), &shown);
                        }
                        Err(e) => send_error(id, -32000, &e, cfg, self),
                    }
                    return ControlFlow::Continue;
                }
                match self.run_frames_bounded(frames, limits) {
                    Ok((used, reason)) => {
                        send_result(
                            id,
                            obj(json!({"frames_used": used, "stop_reason": reason})),
                            cfg,
                            self,
                        );
                    }
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.step" => {
                let count = params
                    .get("count")
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .clamp(1, 1_000_000);
                let deadline = Instant::now() + cfg.call_limit;
                let mut steps = 0u64;
                let mut reason = "steps";
                if let Err(e) = self.require_alive() {
                    send_error(id, -32000, &e, cfg, self);
                    return ControlFlow::Continue;
                }
                while steps < count {
                    if steps % 1024 == 1023 && Instant::now() >= deadline {
                        reason = "time_limit";
                        break;
                    }
                    steps += 1;
                    let res = self.running.as_mut().unwrap().step(&self.control);
                    if let Err(end) = res {
                        self.end = Some(end);
                        reason = "ended";
                        break;
                    }
                }
                let r = self.running.as_ref().unwrap();
                let regs = r.regs();
                let mut body = obj(json!({
                    "steps": steps,
                    "stop_reason": reason,
                    "pc": hex_u32(r.pc()),
                    "sr": hex_u32(regs.sr),
                    "usp": hex_u32(r.usp()),
                }));
                for (prefix, vals) in [("d", regs.d), ("a", regs.a)] {
                    for (idx, v) in vals.into_iter().enumerate() {
                        body.insert(format!("{prefix}{idx}"), hex_u32(v));
                    }
                }
                send_result(id, body, cfg, self);
                ControlFlow::Continue
            }
            "vm.wait_until" => {
                match self.wait_until(cfg, params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.screen.capture" => {
                match self.capture(cfg, params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.console.read" => {
                let Some(r) = self.running.as_mut() else {
                    send_error(id, -32000, "no program is running", cfg, self);
                    return ControlFlow::Continue;
                };
                let lines = r.text();
                let text = lines.join("\n");
                send_result(
                    id,
                    obj(json!({
                        "rows": lines.len(),
                        "lines": lines,
                        "text": text,
                        "untrusted_data": true,
                    })),
                    cfg,
                    self,
                );
                ControlFlow::Continue
            }
            "vm.input.key" => {
                match self.input_key(cfg, params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.input.type" => {
                match self.input_type(cfg, params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.input.joystick" => {
                match self.input_joystick(cfg, params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.input.mouse" => {
                match self.input_mouse(params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.input.clear" => {
                if let Err(e) = self.require_alive() {
                    send_error(id, -32000, &e, cfg, self);
                    return ControlFlow::Continue;
                }
                self.people = People::default();
                let held = std::mem::take(&mut self.held);
                let mut codes: Vec<_> = held.keys.into_values().collect();
                codes.sort_unstable();
                codes.dedup();
                for code in codes {
                    self.tell(InputEvent::Key(code | 0x80));
                }
                self.tell(InputEvent::Joystick(0, 0));
                self.tell(InputEvent::Joystick(1, 0));
                self.tell(InputEvent::Buttons(0));
                send_result(id, obj(json!({"cleared": true})), cfg, self);
                ControlFlow::Continue
            }
            "vm.file.list" => {
                match self.file_list(cfg, params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.file.read" => {
                match self.file_read(cfg, params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.file.write" => {
                match self.file_write(cfg, params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.state.save" => {
                match self.state_save(cfg, params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.state.load" => {
                match self.state_load(cfg, params) {
                    Ok(body) => send_result(id, body, cfg, self),
                    Err(e) => send_error(id, -32000, &e, cfg, self),
                }
                ControlFlow::Continue
            }
            "vm.abi.trace" => {
                let recent = self.recent.borrow();
                let (oldest, newest) = recent.range();
                let count = params
                    .get("count")
                    .and_then(Value::as_u64)
                    .unwrap_or(50)
                    .min(500) as usize;
                let unanswered = params.get("unanswered") == Some(&Value::Bool(true));
                let lines = match params.get("from").and_then(Value::as_u64) {
                    Some(from) => recent.lines(from, count, unanswered),
                    None => {
                        let all = recent.lines(0, usize::MAX, unanswered);
                        all[all.len().saturating_sub(count)..].to_vec()
                    }
                };
                let calls: Vec<Value> = lines
                    .iter()
                    .filter_map(|l| serde_json::from_str(l).ok())
                    .collect();
                send_result(
                    id,
                    obj(json!({"oldest": oldest, "newest": newest, "calls": calls})),
                    cfg,
                    self,
                );
                ControlFlow::Continue
            }
            "vm.abi.coverage" => {
                let counts: Vec<Value> = self
                    .recent
                    .borrow()
                    .counts()
                    .into_iter()
                    .map(|c| {
                        json!({
                            "family": c.family,
                            "id": c.id,
                            "name": c.name,
                            "answer": c.answer,
                            "count": c.count,
                        })
                    })
                    .collect();
                send_result(id, obj(json!({"calls": counts})), cfg, self);
                ControlFlow::Continue
            }
            _ => {
                send_error(id, -32601, "unknown method", cfg, self);
                ControlFlow::Continue
            }
        }
    }

    fn wait_until(&mut self, cfg: &WorkerConfig, params: &Body) -> Result<Body, String> {
        let conditions = conditions(params)?;
        let for_exit = conditions.iter().any(|c| matches!(c, Condition::JobExit));
        let limits = parse_timeout(params, cfg)?;
        if self.running.is_none() {
            return Err("no program is running".into());
        }
        self.begin(params);
        let first = params.get("continue") != Some(&Value::Bool(true));
        if first && !params.contains_key("any") {
            self.before_wait = self.look();
        }
        let start_cycles = self.began_at;
        let max_frames = params
            .get("max_frames")
            .and_then(Value::as_u64)
            .unwrap_or(u64::MAX);
        let slice_end = limits.slice_end();
        let mut frames_used = 0u64;

        let (matched, reason, extra) = loop {
            // Before the look at the screen, which the next slice begins with.
            if frames_used >= max_frames {
                break (false, "frames", None);
            }
            if frames_used > 0 && slice_end.is_some_and(|end| Instant::now() >= end) {
                break (false, "slice", None);
            }
            if let Some((name, line)) = self.holds(&conditions) {
                let extra = line.map(|line| json!({"matched_line": line}));
                break (true, name, extra);
            }
            if self.end.is_some() {
                break (false, "ended", None);
            }
            if Instant::now() >= limits.deadline {
                break (false, "time_limit", None);
            }
            if let Some(limit) = limits.virtual_cycles {
                if self
                    .running
                    .as_ref()
                    .unwrap()
                    .elapsed()
                    .saturating_sub(start_cycles)
                    >= limit
                {
                    break (false, "virtual_time_limit", None);
                }
            }
            match self.advance() {
                Ok(()) => {
                    frames_used += 1;
                    self.count_frame();
                }
                Err(end) => {
                    self.end = Some(end);
                    if for_exit {
                        break (true, "job_exit", None);
                    }
                    break (false, "ended", None);
                }
            }
        };
        let mut body = obj(json!({
            "matched": matched,
            "stop_reason": reason,
            "frames_used": frames_used,
        }));
        if let Some(Value::Object(map)) = extra {
            body.extend(map);
        }
        Ok(body)
    }

    fn look(&mut self) -> Look {
        let Some(running) = self.running.as_mut() else {
            return Look::default();
        };
        Look {
            lines: Lines::of(running),
            picture: running.picture_but_cursor(),
        }
    }

    /// Whether the program has waited for a key in the frame that was.
    fn count_frame(&mut self) {
        let waits = self.running.as_ref().is_some_and(Running::waits_for_key);
        self.still.waits = if waits { self.still.waits + 1 } else { 0 };
    }

    /// The first of the conditions that is so now, and the line that it is about.
    fn holds(&mut self, conditions: &[Condition]) -> Option<(&'static str, Option<String>)> {
        let ended = self.end.is_some();
        let running = self.running.as_mut()?;
        for condition in conditions {
            match condition {
                Condition::ConsoleMatch(needle) => {
                    if let Some(line) = running.text().into_iter().find(|l| l.contains(needle)) {
                        return Some(("console_match", Some(line)));
                    }
                }
                Condition::NewText(needle) => {
                    let now = Lines::of(running);
                    let mut new = now.new_since(&self.before_wait.lines).into_iter();
                    if let Some(line) = new.find(|line| line.contains(needle)) {
                        return Some(("text", Some(line.clone())));
                    }
                }
                Condition::JobExit if ended => return Some(("job_exit", None)),
                Condition::Cycles(target) if running.elapsed() >= *target => {
                    return Some(("virtual_cycles", None));
                }
                Condition::JobExit | Condition::Cycles(_) => {}
                Condition::Ready if self.still.waits >= READY_FRAMES => {
                    return Some(("ready", None));
                }
                Condition::Ready => {}
                Condition::Changed => {
                    if running.picture_but_cursor() != self.before_wait.picture {
                        return Some(("changed", None));
                    }
                }
                Condition::Still {
                    frames,
                    with_cursor,
                } => {
                    let now = if *with_cursor {
                        running.picture().map(|picture| (picture, None))
                    } else {
                        running.picture_but_cursor()
                    };
                    if now.is_none() {
                        continue;
                    }
                    if self.still.picture == now {
                        self.still.frames += 1;
                        if self.still.frames >= *frames {
                            let name = if *with_cursor {
                                "screen_stable"
                            } else {
                                "still"
                            };
                            return Some((name, None));
                        }
                    } else {
                        self.still.frames = 0;
                        self.still.picture = now;
                    }
                }
            }
        }
        None
    }

    /// For `vm.act`: what the screen is before the last key of a step, and with
    /// `start` before all of it. `keys` are names of keys that are to come.
    fn mark(&mut self, params: &Body) -> Result<Body, String> {
        let keys = params.get("keys").and_then(Value::as_array);
        for name in keys.into_iter().flatten().filter_map(Value::as_str) {
            keys::number(name).ok_or_else(|| format!("unknown key `{name}`"))?;
        }
        self.before_wait = self.look();
        if params.get("start") == Some(&Value::Bool(true)) {
            self.before_act = self.before_wait.lines.clone();
        }
        Ok(Body::new())
    }

    /// For `vm.act`: the text that is on the screen, or what of it is new.
    fn text_after(&mut self, params: &Body) -> Result<Body, String> {
        let running = self.running.as_mut().ok_or("no program is running")?;
        let now = Lines::of(running);
        let mut lines = now.lines.clone();
        if params.get("new") == Some(&Value::Bool(true)) {
            let new = now.new_since(&self.before_act);
            lines = new.into_iter().cloned().collect();
        }
        // Drawings on the text screen, which many games have, are no text.
        let drawn =
            |line: &str| line.contains("??") && line.chars().all(|char| matches!(char, '?' | ' '));
        lines.retain(|line| !drawn(line));
        Ok(obj(json!({"text": lines.join("\n")})))
    }

    fn capture(&mut self, cfg: &WorkerConfig, params: &Body) -> Result<Body, String> {
        let num = |k: &str| {
            params
                .get(k)
                .and_then(Value::as_u64)
                .map(|v| v.min(1 << 20) as usize)
        };
        let ended = self.end.is_some();
        let base_frame = self.base_frame;
        let r = self.running.as_mut().ok_or("no program is running")?;
        if ended || r.frames() == base_frame {
            r.flush_screen();
        }
        let picture = r.picture().ok_or("there is no picture")?;
        let (width, height) = (picture.width, picture.height);
        let (x, y) = (num("x").unwrap_or(0), num("y").unwrap_or(0));
        let w = num("w").unwrap_or(width.saturating_sub(x));
        let h = num("h").unwrap_or(height.saturating_sub(y));
        if w == 0 || h == 0 || x + w > width || y + h > height {
            return Err(format!("crop outside picture {width}x{height}"));
        }
        let scale = num("scale").unwrap_or(1).clamp(1, 16);
        if w * h * scale * scale > DOTS_CAP {
            return Err("picture exceeds pixel limit".into());
        }
        let image = png::Image {
            width: w * scale,
            height: h * scale,
            dots: enlarged(&picture.pixels, width, (x, y, w, h), scale),
        };
        let bytes = png::encode(&image);
        let mut body = obj(json!({
            "source_width": width,
            "source_height": height,
            "width": image.width,
            "height": image.height,
            "bytes": bytes.len(),
            "untrusted_data": true,
        }));
        if let Some(name) = params.get("path").and_then(Value::as_str) {
            self.save_out(cfg, name, &bytes)?;
            body.insert("path".into(), name.into());
        }
        if params.get("inline") != Some(&Value::Bool(false)) {
            body.insert("png_base64".into(), result::encode(&bytes).into());
        }
        Ok(body)
    }

    fn input_key(&mut self, cfg: &WorkerConfig, params: &Body) -> Result<Body, String> {
        let name = params
            .get("key")
            .and_then(Value::as_str)
            .ok_or("`key` is required")?;
        let action = params
            .get("action")
            .and_then(Value::as_str)
            .ok_or("`action` is required")?;
        let code = keys::number(name).ok_or_else(|| format!("unknown key `{name}`"))?;
        let mut frames_used = 0u64;
        let mut cut_short = None;
        match action {
            "press" => self.hold_key(name, code, true)?,
            "release" => self.let_go_key(name, code)?,
            "tap" => {
                let hold = params
                    .get("frames")
                    .and_then(Value::as_u64)
                    .unwrap_or(2)
                    .clamp(1, 3600);
                self.hold_key(name, code, true)?;
                let deadline = Instant::now() + cfg.call_limit;
                let (u1, r1) = self.run_frames_bounded(hold, Limits::until(deadline))?;
                self.let_go_key(name, code)?;
                let (u2, r2) = self.run_frames_bounded(1, Limits::until(deadline))?;
                frames_used = u1 + u2;
                cut_short = cut([r1, r2]);
            }
            _ => return Err("`action` must be press, release, or tap".into()),
        }
        Ok(with_cut(
            obj(json!({
                "key": name,
                "action": action,
                "frames_used": frames_used,
            })),
            cut_short,
        ))
    }

    fn input_type(&mut self, cfg: &WorkerConfig, params: &Body) -> Result<Body, String> {
        let text = params
            .get("text")
            .and_then(Value::as_str)
            .ok_or("`text` is required")?;
        let hold = params
            .get("frames")
            .and_then(Value::as_u64)
            .unwrap_or(2)
            .clamp(1, 60);
        let mut strokes = Vec::new();
        for ch in text.chars() {
            let stroke = keys::typed(ch).ok_or_else(|| format!("no key for `{ch}`"))?;
            strokes.push(stroke);
        }
        let deadline = Instant::now() + cfg.call_limit;
        let mut total_frames = 0u64;
        let mut typed = 0u64;
        let mut cut_short = None;
        for (code, shift) in strokes {
            if shift {
                self.hold_key("shift", 0x70, true)?;
            }
            self.hold_key("character", code, true)?;
            let (u1, r1) = self.run_frames_bounded(hold, Limits::until(deadline))?;
            self.let_go_key("character", code)?;
            if shift {
                self.let_go_key("shift", 0x70)?;
            }
            let (u2, r2) = self.run_frames_bounded(1, Limits::until(deadline))?;
            total_frames += u1 + u2;
            typed += 1;
            cut_short = cut([r1, r2]);
            if cut_short.is_some() {
                break;
            }
        }
        Ok(with_cut(
            obj(json!({
                "chars_typed": typed,
                "frames_used": total_frames,
            })),
            cut_short,
        ))
    }

    fn input_joystick(&mut self, cfg: &WorkerConfig, params: &Body) -> Result<Body, String> {
        let port = params.get("port").and_then(Value::as_u64).unwrap_or(0) as usize;
        if port > 1 {
            return Err("`port` must be 0 or 1".into());
        }
        let button = params
            .get("button")
            .and_then(Value::as_str)
            .ok_or("`button` is required")?;
        let action = params
            .get("action")
            .and_then(Value::as_str)
            .ok_or("`action` is required")?;
        let bit = keys::PAD
            .iter()
            .find(|(n, _)| *n == button)
            .ok_or("unknown joystick button")?
            .1;
        let set = |st: &mut Self, down: bool| -> Result<(), String> {
            let pad = &mut st.held.pads[port];
            *pad = if down { *pad | bit } else { *pad & !bit };
            let val = st.pad(port);
            if !down && st.end.is_some() {
                return Ok(());
            }
            st.require_alive()?;
            st.tell(InputEvent::Joystick(port, val));
            Ok(())
        };
        let mut frames_used = 0u64;
        let mut cut_short = None;
        match action {
            "press" => set(self, true)?,
            "release" => set(self, false)?,
            "tap" => {
                let hold = params
                    .get("frames")
                    .and_then(Value::as_u64)
                    .unwrap_or(2)
                    .clamp(1, 3600);
                set(self, true)?;
                let deadline = Instant::now() + cfg.call_limit;
                let (u1, r1) = self.run_frames_bounded(hold, Limits::until(deadline))?;
                set(self, false)?;
                let (u2, r2) = self.run_frames_bounded(1, Limits::until(deadline))?;
                frames_used = u1 + u2;
                cut_short = cut([r1, r2]);
            }
            _ => return Err("`action` must be press, release, or tap".into()),
        }
        Ok(with_cut(
            obj(json!({
                "port": port,
                "button": button,
                "action": action,
                "frames_used": frames_used,
            })),
            cut_short,
        ))
    }

    fn input_mouse(&mut self, params: &Body) -> Result<Body, String> {
        let action = params
            .get("action")
            .and_then(Value::as_str)
            .ok_or("`action` is required")?;
        match action {
            "move" => {
                let dx = params.get("dx").and_then(Value::as_i64).unwrap_or(0) as i32;
                let dy = params.get("dy").and_then(Value::as_i64).unwrap_or(0) as i32;
                self.require_alive()?;
                self.tell(InputEvent::Move(dx, dy));
                Ok(obj(json!({"action": "move", "dx": dx, "dy": dy})))
            }
            "press" | "release" => {
                let btn = params
                    .get("button")
                    .and_then(Value::as_str)
                    .ok_or("`button` is required")?;
                let bit = keys::BUTTONS
                    .iter()
                    .find(|(n, _)| *n == btn)
                    .ok_or("unknown mouse button")?
                    .1;
                if action == "press" {
                    self.held.buttons |= bit;
                } else {
                    self.held.buttons &= !bit;
                }
                let val = self.buttons();
                self.require_alive()?;
                self.tell(InputEvent::Buttons(val));
                Ok(obj(json!({"action": action, "button": btn})))
            }
            _ => Err("`action` must be move, press, or release".into()),
        }
    }

    fn file_list(&self, cfg: &WorkerConfig, params: &Body) -> Result<Body, String> {
        let rel = params.get("path").and_then(Value::as_str).unwrap_or("");
        let dir = resolve_drive_path(cfg, rel)?;
        let entries = fs::read_dir(&dir).map_err(|_| "directory could not be read")?;
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.file_type().is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            files.push(json!({
                "name": name,
                "is_dir": meta.is_dir(),
                "bytes": if meta.is_file() { meta.len() } else { 0 },
            }));
        }
        files.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(obj(json!({"path": rel, "entries": files})))
    }

    fn file_read(&self, cfg: &WorkerConfig, params: &Body) -> Result<Body, String> {
        let rel = params
            .get("path")
            .and_then(Value::as_str)
            .ok_or("`path` is required")?;
        let path = resolve_drive_path(cfg, rel)?;
        let meta = fs::symlink_metadata(&path).map_err(|_| "file not found")?;
        if !meta.is_file() {
            return Err("target is not a regular file".into());
        }
        if meta.len() > FILE_READ_CAP {
            return Err("file exceeds 16 MiB limit".into());
        }
        let mut bytes = Vec::new();
        File::open(&path)
            .map_err(|_| "file could not be opened")?
            .take(FILE_READ_CAP)
            .read_to_end(&mut bytes)
            .map_err(|_| "file could not be read")?;
        Ok(obj(json!({
            "path": rel,
            "bytes": bytes.len(),
            "data_base64": result::encode(&bytes),
            "untrusted_data": true,
        })))
    }

    fn file_write(&self, cfg: &WorkerConfig, params: &Body) -> Result<Body, String> {
        if !cfg.drive_writable {
            return Err("drive is read-only; start worker with --writable".into());
        }
        let rel = params
            .get("path")
            .and_then(Value::as_str)
            .ok_or("`path` is required")?;
        let b64 = params
            .get("data_base64")
            .and_then(Value::as_str)
            .ok_or("`data_base64` is required")?;
        let bytes = decode_base64(b64)?;
        if bytes.len() as u64 > FILE_READ_CAP {
            return Err("write exceeds 16 MiB limit".into());
        }
        let path = resolve_drive_path(cfg, rel)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|_| "parent directory could not be created")?;
        }
        fs::write(&path, &bytes).map_err(|_| "file could not be written")?;
        Ok(obj(json!({"path": rel, "bytes": bytes.len()})))
    }

    fn save_out(&mut self, cfg: &WorkerConfig, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = out_file(cfg, name)?;
        // On Windows a name is the same in capitals.
        let key = name.to_ascii_lowercase();
        let others = self.saved.iter().filter(|(name, _)| **name != key);
        let others: u64 = others.map(|(_, length)| length).sum();
        if others + bytes.len() as u64 > SAVED_CAP {
            return Err("worker output quota (256 MiB) exceeded".into());
        }
        // What was there stays until the new one is whole.
        let mut part = path.clone().into_os_string();
        part.push(".new");
        let mut f = File::create(&part).map_err(|_| "output file could not be created")?;
        let written = f.write_all(bytes).and_then(|()| f.sync_all());
        drop(f);
        if written.and_then(|()| fs::rename(&part, &path)).is_err() {
            let _ = fs::remove_file(&part);
            return Err("output file could not be written".into());
        }
        self.saved.insert(key, bytes.len() as u64);
        Ok(())
    }

    fn state_save(&mut self, cfg: &WorkerConfig, params: &Body) -> Result<Body, String> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or("`name` is required")?;
        let r = self.require_alive()?;
        let bytes = r.save().map_err(|e| e.to_string())?;
        self.save_out(cfg, name, &bytes)?;
        Ok(obj(json!({"name": name, "bytes": bytes.len()})))
    }

    fn state_load(&mut self, cfg: &WorkerConfig, params: &Body) -> Result<Body, String> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or("`name` is required")?;
        let path = out_file(cfg, name)?;
        let meta = fs::symlink_metadata(&path).map_err(|_| "state file not found")?;
        if !meta.is_file() {
            return Err("state file not found".into());
        }
        let mut bytes = Vec::new();
        File::open(&path)
            .map_err(|_| "state file could not be opened")?
            .take(64 << 20)
            .read_to_end(&mut bytes)
            .map_err(|_| "state file could not be read")?;
        self.take_state(&bytes)?;
        Ok(obj(json!({"name": name, "bytes": bytes.len()})))
    }

    /// Goes on from what is in a file after its first line.
    fn resume(&mut self, file: &Path) -> Result<(), String> {
        let mut bytes = Vec::new();
        File::open(file)
            .and_then(|file| file.take(65 << 20).read_to_end(&mut bytes))
            .map_err(|e| format!("host: {e}"))?;
        let line = bytes.iter().position(|byte| *byte == b'\n');
        self.take_state(&bytes[line.map_or(0, |at| at + 1)..])?;
        // The picture is no part of the state, and somebody may look before it goes on.
        if let Some(running) = self.running.as_mut() {
            running.flush_screen();
        }
        Ok(())
    }

    /// What `worker.record` and `worker.replay` ask for: the program that is to be
    /// started, or `None` when that was all.
    fn tape(
        &mut self,
        method: &str,
        params: &Body,
        cfg: &WorkerConfig,
    ) -> Result<Option<(String, Limits, Start)>, String> {
        let text = |name: &str| params.get(name).and_then(Value::as_str);
        let limits = parse_timeout(params, cfg)?;
        let line = text("path").map(str::to_string);
        if method == "worker.record" {
            let Some(line) = line else {
                self.start_recording()?;
                return Ok(None);
            };
            let start = Start {
                record: true,
                ..Start::default()
            };
            return Ok(Some((line, limits, start)));
        }
        let folder = text("folder").ok_or("`folder` is required")?;
        let until = params.get("until_frame").and_then(Value::as_u64);
        // Before anything else ends, as it may be of no use.
        let tape = Tape::read(Path::new(folder))?;
        let start = Start {
            state: text("file").map(PathBuf::from),
            record: false,
            replay: Some((tape, until)),
        };
        Ok(Some((line.ok_or("`path` is required")?, limits, start)))
    }

    /// Does what is to be done before the first frame.
    fn prepare(&mut self, start: Start) -> Result<(), String> {
        if let Some(file) = &start.state {
            self.resume(file)?;
        }
        if start.record {
            self.start_recording()?;
        }
        if let (Some((tape, until)), Some(running)) = (start.replay, &mut self.running) {
            running.renew_screen();
            self.replay = Some(Replay::new(tape, until, running));
        }
        Ok(())
    }

    fn take_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        // Its time is another then.
        self.deafen();
        let r = self.running.as_mut().ok_or("no program is running")?;
        match r.load(bytes, &self.control) {
            Ok(()) => {
                self.held = Default::default();
                self.people = People::default();
                self.end = None;
                (self.recording, self.replay) = (None, None);
                Ok(())
            }
            Err(err) => {
                if err == StateError::Lost {
                    self.end = Some(ScriptEnd::Exited(1));
                }
                Err(err.to_string())
            }
        }
    }
}

pub fn worker_command(mut args: impl Iterator<Item = String>) -> ExitCode {
    let mut cfg = WorkerConfig {
        vm_id: "vm-0".into(),
        out: None,
        drive_folder: None,
        drive_writable: false,
        xnrsvc: false,
        call_limit: Duration::from_secs(60),
        path: None,
        before: Vec::new(),
        session_args: Vec::new(),
    };

    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--vm-id" => {
                let Some(id) = args.next().filter(|s| !s.is_empty()) else {
                    return refuse("--vm-id requires an identifier");
                };
                cfg.vm_id = id;
            }
            "--out" => {
                let folder = args.next().map(PathBuf::from);
                cfg.out = folder.filter(|f| f.is_dir());
                if cfg.out.is_none() {
                    return refuse("--out requires an existing folder");
                }
            }
            "--call-seconds" => {
                let secs = args.next().and_then(|s| s.parse::<u64>().ok());
                let Some(secs @ 1..=3600) = secs else {
                    return refuse("--call-seconds requires 1..=3600");
                };
                cfg.call_limit = Duration::from_secs(secs);
            }
            "--path" => cfg.path = args.next(),
            "--before" => cfg.before.extend(args.next()),
            "--drive" => {
                let Some(path) = args.next() else {
                    return refuse("--drive requires a folder or image path");
                };
                let pb = PathBuf::from(&path);
                if pb.is_dir() {
                    cfg.drive_folder = Some(pb);
                }
                cfg.session_args.push(flag);
                cfg.session_args.push(path);
            }
            "--writable" => {
                cfg.drive_writable = true;
                cfg.session_args.push(flag);
            }
            "--xnrsvc" => {
                cfg.xnrsvc = true;
            }
            _ => {
                cfg.session_args.push(flag);
            }
        }
    }

    let reader = Rc::new(RefCell::new(io::BufReader::new(io::stdin())));
    let xsvc_seq = Rc::new(RefCell::new(0u64));
    let mut pending_launch: Option<(Value, String, u64, Limits, Box<Start>)> = None;

    loop {
        let recent = Rc::new(RefCell::new(Recent::new(CALLS_CAP)));
        let told = Rc::clone(&recent);
        let watcher: Watcher = Box::new(move |what| told.borrow_mut().happened(what));

        let (mut session, initial_line) = match prepare_watched_optional(
            cfg.session_args.clone(),
            cfg.path.clone(),
            &cfg.before,
            watcher,
        ) {
            Ok(v) => v,
            Err(msg) => {
                if let Some((req_id, ..)) = pending_launch.take() {
                    let dummy = WorkerState::new(None, None, recent);
                    send_error(&req_id, -32603, &msg, &cfg, &dummy);
                    continue;
                }
                return refuse(&msg);
            }
        };
        if cfg.xnrsvc {
            let vm_id = cfg.vm_id.clone();
            let bridge_reader = Rc::clone(&reader);
            let bridge_seq = Rc::clone(&xsvc_seq);
            session.set_xnrsvc(Box::new(move |req_bytes| {
                handle_xnrsvc(&vm_id, req_bytes, &bridge_reader, &bridge_seq)
            }));
        }

        let (running, line, launch_ctx) =
            if let Some((req_id, cmd, max_frames, limits, start)) = pending_launch.take() {
                match session.start(&cmd) {
                    Ok(r) => (
                        Some(r),
                        Some(cmd),
                        Some((req_id, max_frames, limits, start)),
                    ),
                    Err(end) => {
                        let dummy = WorkerState::new(None, None, Rc::clone(&recent));
                        send_error(&req_id, -32000, &why(&end), &cfg, &dummy);
                        (None, None, None)
                    }
                }
            } else if let Some(cmd) = initial_line {
                match session.start(&cmd) {
                    Ok(r) => (Some(r), Some(cmd), None),
                    Err(end) => return refuse(&why(&end)),
                }
            } else {
                (None, None, None)
            };

        let mut st = WorkerState::new(running, line, recent);
        if let Some((req_id, max_frames, limits, start)) = launch_ctx {
            let prepared = st.prepare(*start);
            match prepared.and_then(|()| st.run_frames_bounded(max_frames, limits)) {
                Ok((used, reason)) => {
                    let console = st
                        .running
                        .as_mut()
                        .map(|r| r.text().join("\n"))
                        .unwrap_or_default();
                    send_result(
                        &req_id,
                        obj(json!({
                            "frames_used": used,
                            "stop_reason": reason,
                            "console": console,
                            "untrusted_data": true,
                        })),
                        &cfg,
                        &st,
                    );
                }
                Err(e) => send_error(&req_id, -32000, &e, &cfg, &st),
            }
        }

        loop {
            let Some(line) = read_line_json(&mut *reader.borrow_mut()) else {
                return ExitCode::SUCCESS;
            };
            let msg = match line {
                Ok(v) => v,
                Err(e) => {
                    send_error(&Value::Null, -32700, e, &cfg, &st);
                    continue;
                }
            };
            let id = msg["id"].clone();
            let Some(method) = msg["method"].as_str() else {
                send_error(&id, -32600, "missing method", &cfg, &st);
                continue;
            };
            let params = match &msg["params"] {
                Value::Null => Body::new(),
                Value::Object(m) => m.clone(),
                _ => {
                    send_error(&id, -32602, "params must be an object", &cfg, &st);
                    continue;
                }
            };
            match st.handle(&cfg, &id, method, &params) {
                ControlFlow::Continue => {}
                ControlFlow::Launch {
                    request_id,
                    line,
                    max_frames,
                    limits,
                    start,
                } => {
                    pending_launch = Some((request_id, line, max_frames, limits, start));
                    break;
                }
                ControlFlow::Shutdown => return ExitCode::SUCCESS,
            }
        }
    }
}

/// JSON-Lines handler for the opt-in `XNRSVC` virtual character device.
///
/// - When the guest JSON contains `"service_id"`, forwards the request over
///   bidirectional JSON-RPC stdio (`xnrsvc.call`) to `xnr-hub` so it passes
///   through policy enforcement and audit logging.
/// - Local diagnostic `"op"` commands (`ping`, `upper`, `ext_fb_fill`) remain
///   available directly in the worker.
fn handle_xnrsvc(
    vm_id: &str,
    req_bytes: &[u8],
    reader: &Rc<RefCell<io::BufReader<io::Stdin>>>,
    seq: &Rc<RefCell<u64>>,
) -> Vec<u8> {
    let text = String::from_utf8_lossy(req_bytes);
    let trimmed = text.trim();
    let parsed: Result<Value, _> = serde_json::from_str(trimmed);
    let reply = match parsed {
        Ok(val) => {
            if let Some(service_id) = val.get("service_id").and_then(Value::as_str) {
                let cb_id = {
                    let mut s = seq.borrow_mut();
                    *s += 1;
                    format!("xsvc-{}", *s)
                };
                let args = val.get("arguments").cloned().unwrap_or_else(|| json!({}));
                send_json(&json!({
                    "jsonrpc": "2.0",
                    "id": cb_id,
                    "method": "xnrsvc.call",
                    "params": {
                        "vm_id": vm_id,
                        "service_id": service_id,
                        "arguments": args,
                    }
                }));
                let mut rdr = reader.borrow_mut();
                match read_line_json(&mut *rdr) {
                    Some(Ok(msg)) if msg["id"] == json!(cb_id) => {
                        if let Some(err) = msg.get("error").filter(|v| !v.is_null()) {
                            json!({"ok": false, "error": err["message"]})
                        } else {
                            json!({"ok": true, "result": msg["result"]})
                        }
                    }
                    _ => json!({"ok": false, "error": "hub bridge closed or protocol mismatch"}),
                }
            } else {
                match val.get("op").and_then(Value::as_str) {
                    Some("ping") => json!({"ok": true, "vm_id": vm_id, "device": "XNRSVC"}),
                    Some("upper") => {
                        let s = val.get("text").and_then(Value::as_str).unwrap_or("");
                        json!({"ok": true, "result": s.to_ascii_uppercase()})
                    }
                    Some("ext_fb_fill") => {
                        let w = val
                            .get("w")
                            .and_then(Value::as_u64)
                            .unwrap_or(1024)
                            .clamp(1, 1920);
                        let h = val
                            .get("h")
                            .and_then(Value::as_u64)
                            .unwrap_or(768)
                            .clamp(1, 1080);
                        let pixels = w * h;
                        json!({
                            "ok": true,
                            "profile": "x68k-ext-lab",
                            "width": w,
                            "height": h,
                            "bytes": pixels * 3,
                            "isolated_from_vram": true
                        })
                    }
                    Some(other) => json!({"ok": false, "error": format!("unknown op `{other}`")}),
                    None => json!({"ok": false, "error": "missing `service_id` or `op`"}),
                }
            }
        }
        Err(_) => json!({"ok": false, "error": "invalid JSON request"}),
    };
    let mut out = reply.to_string().into_bytes();
    out.push(b'\n');
    out
}
