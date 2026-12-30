//! What was done on a machine, frame by frame, and doing it again.
//!
//! A [`Recording`] notes what the machine really heard, and not who said it or
//! when they did. A machine that hears the same in the same frames does the same,
//! and a [`Replay`] looks each second whether that is so. What the machine reads
//! from its disks is not here, so other disks can make it go another way.

use std::fs::File;
use std::io::Read;
use std::ops::ControlFlow;
use std::path::Path;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use xnr_kernel::{InputEvent, Running};

const FORMAT: u64 = 1;
/// Frames from one check to the next: about a second.
const EVERY: u64 = 60;
/// Ten minutes.
pub const LONGEST: u64 = 33_000;
const MOST_EVENTS: usize = 500_000;
const LARGEST_FILE: u64 = 64 << 20;

/// How a machine is at one moment, as far as that is quick to see.
#[derive(Clone, PartialEq, Eq)]
struct Check {
    frame: u64,
    /// Since the beginning. Two that do other things are soon apart here.
    cycles: u64,
    picture: String,
}

impl Check {
    fn now(running: &mut Running<'_>, from: From) -> Self {
        let mut sum = Sha256::new();
        if let Some(picture) = running.picture() {
            for side in [picture.width, picture.height] {
                sum.update((side as u32).to_le_bytes());
            }
            let dots: Vec<u8> = picture
                .pixels
                .iter()
                .flat_map(|d| d.to_le_bytes())
                .collect();
            sum.update(dots);
        }
        Self {
            frame: from.frames(running),
            cycles: running.elapsed().saturating_sub(from.cycles),
            // Enough to tell pictures apart.
            picture: hex(&sum.finalize()[..16]),
        }
    }

    fn other(&self, one: &Self) -> Option<&'static str> {
        if self.cycles != one.cycles || self.frame != one.frame {
            return Some("time");
        }
        (self.picture != one.picture).then_some("picture")
    }

    fn write(&self) -> Value {
        json!([self.frame, self.cycles, self.picture])
    }

    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            frame: value[0].as_u64()?,
            cycles: value[1].as_u64()?,
            picture: value[2].as_str()?.into(),
        })
    }
}

/// When it began, in the time of the machine.
#[derive(Clone, Copy)]
struct From {
    frame: u64,
    cycles: u64,
}

impl From {
    fn now(running: &Running<'_>) -> Self {
        Self {
            frame: running.frames(),
            cycles: running.elapsed(),
        }
    }

    fn frames(self, running: &Running<'_>) -> u64 {
        running.frames().saturating_sub(self.frame)
    }
}

/// The end of a recording.
#[derive(Clone)]
struct End {
    why: &'static str,
    last: Check,
    /// Of the whole machine, unless it could not be saved then.
    state: Option<String>,
}

pub struct Recording {
    from: From,
    events: Vec<(u64, InputEvent)>,
    checks: Vec<Check>,
    end: Option<End>,
}

impl Recording {
    pub fn new(running: &Running<'_>) -> Self {
        Self {
            from: From::now(running),
            events: Vec::new(),
            checks: Vec::new(),
            end: None,
        }
    }

    /// The machine has been told something, before its next frame.
    pub fn heard(&mut self, running: &mut Running<'_>, event: InputEvent) {
        if self.end.is_some() {
            return;
        }
        self.events.push((self.from.frames(running), event));
        if self.events.len() >= MOST_EVENTS {
            self.end(running, "full");
        }
    }

    /// The machine has done a frame, or its program has `ended` in it.
    pub fn went(&mut self, running: &mut Running<'_>, ended: bool) {
        if self.end.is_some() {
            return;
        }
        if ended {
            self.end(running, "ended");
            return;
        }
        let frame = self.from.frames(running);
        if frame.is_multiple_of(EVERY) {
            self.checks.push(Check::now(running, self.from));
        }
        if frame >= LONGEST {
            self.end(running, "full");
        }
    }

    pub fn end(&mut self, running: &mut Running<'_>, why: &'static str) {
        if self.end.is_none() {
            self.end = Some(End {
                why,
                last: Check::now(running, self.from),
                state: state_of(running, why == "ended"),
            });
        }
    }

    /// What the hub is told with each answer.
    pub fn told(&self, running: &Running<'_>) -> Value {
        let frames = match &self.end {
            Some(end) => end.last.frame,
            None => self.from.frames(running),
        };
        json!({
            "recorded": frames,
            "events": self.events.len(),
            "over": self.end.as_ref().map(|end| end.why),
        })
    }

    /// What there is to check, and the events, a line for each.
    pub fn write(mut self, running: &mut Running<'_>) -> (Value, String) {
        self.end(running, "asked");
        let end = self.end.expect("it has just ended");
        let lines = self.events.iter().map(|(frame, event)| {
            let event = match *event {
                InputEvent::Key(code) => json!([frame, "k", code]),
                InputEvent::Move(across, down) => json!([frame, "m", across, down]),
                InputEvent::Buttons(held) => json!([frame, "b", held]),
                InputEvent::Joystick(port, held) => json!([frame, "p", port, held]),
            };
            format!("{event}\n")
        });
        let tape = json!({
            "format": FORMAT,
            "frames": end.last.frame,
            "events": self.events.len(),
            "over": end.why,
            "last": end.last.write(),
            "state_sha256": end.state,
            "checks": self.checks.iter().map(Check::write).collect::<Vec<_>>(),
        });
        (tape, lines.collect())
    }
}

/// That of a program that has ended says nothing more.
fn state_of(running: &Running<'_>, ended: bool) -> Option<String> {
    let state = running.save().ok().filter(|_| !ended)?;
    Some(hex(&Sha256::digest(state)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A recording that is read again.
pub struct Tape {
    events: Vec<(u64, InputEvent)>,
    checks: Vec<Check>,
    last: Check,
    state: Option<String>,
    ended: bool,
}

impl Tape {
    /// `record.json` and `events.jsonl` of a folder that the hub has made.
    pub fn read(folder: &Path) -> Result<Self, String> {
        let text = |name: &str| -> Result<String, String> {
            let mut text = String::new();
            File::open(folder.join(name))
                .and_then(|file| file.take(LARGEST_FILE).read_to_string(&mut text))
                .map_err(|e| format!("host: {e}"))?;
            Ok(text)
        };
        let damaged = || "damaged: this is not a whole recording".to_string();
        let record: Value = serde_json::from_str(&text("record.json")?).map_err(|_| damaged())?;
        let tape = &record["tape"];
        if tape["format"] != FORMAT {
            return Err("version: the recording is of another version of XNR".into());
        }
        let checks = tape["checks"].as_array().ok_or_else(damaged)?;
        let checks: Option<Vec<Check>> = checks.iter().map(Check::read).collect();
        let last = Check::read(&tape["last"]).ok_or_else(damaged)?;
        let mut events = Vec::new();
        for line in text("events.jsonl")?.lines() {
            events.push(read_event(line).ok_or_else(damaged)?);
        }
        let in_order = events.windows(2).all(|two| two[0].0 <= two[1].0);
        if !in_order || events.last().is_some_and(|(frame, _)| *frame > last.frame) {
            return Err(damaged());
        }
        Ok(Self {
            events,
            checks: checks.ok_or_else(damaged)?,
            last,
            state: tape["state_sha256"].as_str().map(str::to_string),
            ended: tape["over"] == "ended",
        })
    }
}

fn read_event(line: &str) -> Option<(u64, InputEvent)> {
    let event: Value = serde_json::from_str(line).ok()?;
    let byte = |at: usize| event[at].as_u64().and_then(|n| u8::try_from(n).ok());
    let way = |at: usize| event[at].as_i64().and_then(|n| i32::try_from(n).ok());
    let heard = match event[1].as_str()? {
        "k" => InputEvent::Key(byte(2)?),
        "m" => InputEvent::Move(way(2)?, way(3)?),
        "b" => InputEvent::Buttons(byte(2)?),
        "p" => InputEvent::Joystick(byte(2).filter(|port| *port < 2)?.into(), byte(3)?),
        _ => return None,
    };
    Some((event[0].as_u64()?, heard))
}

/// What a replay holds down now.
#[derive(Default)]
struct Holds {
    keys: Vec<u8>,
    pads: [u8; 2],
    buttons: u8,
}

pub struct Replay {
    tape: Tape,
    from: From,
    /// The next event and the next check.
    event: usize,
    check: usize,
    until: Option<u64>,
    holds: Holds,
    /// Up to this frame all that was looked at was the same.
    same: u64,
    differs_in: Option<&'static str>,
    over: Option<&'static str>,
}

impl Replay {
    pub fn new(tape: Tape, until: Option<u64>, running: &Running<'_>) -> Self {
        Self {
            tape,
            from: From::now(running),
            event: 0,
            check: 0,
            until,
            holds: Holds::default(),
            same: 0,
            differs_in: None,
            over: None,
        }
    }

    fn is_over(&mut self, why: &'static str) -> ControlFlow<&'static str> {
        self.over = Some(why);
        ControlFlow::Break(why)
    }

    fn differs(&mut self, what: &'static str) -> ControlFlow<&'static str> {
        self.differs_in = Some(what);
        self.is_over("differs")
    }

    /// Tells the machine what it heard before the frame that is next, unless there
    /// is no next one.
    pub fn before(&mut self, running: &mut Running<'_>) -> ControlFlow<&'static str> {
        if let Some(why) = self.over {
            return ControlFlow::Break(why);
        }
        let now = self.from.frames(running);
        if self.until.is_some_and(|until| now >= until) {
            return self.is_over("until_frame");
        }
        while let Some((_, event)) = self.tape.events.get(self.event).filter(|e| e.0 <= now) {
            self.holds.heard(*event);
            running.act(*event);
            self.event += 1;
        }
        if now < self.tape.last.frame || self.tape.ended {
            return ControlFlow::Continue(());
        }
        if let Some(what) = Check::now(running, self.from).other(&self.tape.last) {
            return self.differs(what);
        }
        if self.tape.state.is_some() && self.tape.state != state_of(running, false) {
            return self.differs("state");
        }
        self.same = now;
        self.is_over("replayed")
    }

    /// The machine has done that frame, or its program has `ended` in it.
    pub fn after(&mut self, running: &mut Running<'_>, ended: bool) -> ControlFlow<&'static str> {
        let now = self.from.frames(running);
        let last = self.tape.last.frame;
        if ended || now > last {
            if !(ended && self.tape.ended) {
                return self.differs("end");
            }
            if let Some(what) = Check::now(running, self.from).other(&self.tape.last) {
                return self.differs(what);
            }
            self.same = last;
            return self.is_over("replayed");
        }
        let check = self.tape.checks.get(self.check);
        if let Some(check) = check.filter(|check| check.frame <= now) {
            if let Some(what) = Check::now(running, self.from).other(check) {
                return self.differs(what);
            }
            self.same = now;
            self.check += 1;
        }
        ControlFlow::Continue(())
    }

    pub fn told(&self, running: &Running<'_>) -> Value {
        json!({
            "replayed": self.from.frames(running).min(self.tape.last.frame),
            "of": self.tape.last.frame,
            "same_until": self.same,
            "differs_in": self.differs_in,
            // Without one, only the pictures and the time are the same.
            "state_checked": self.over == Some("replayed") && self.tape.state.is_some(),
        })
    }

    /// What lets go of all that is held.
    pub fn let_go(self) -> Vec<InputEvent> {
        let mut events: Vec<_> = self
            .holds
            .keys
            .iter()
            .map(|key| InputEvent::Key(key | 0x80))
            .collect();
        let pads = (0..2).filter(|port| self.holds.pads[*port] != 0);
        events.extend(pads.map(|port| InputEvent::Joystick(port, 0)));
        if self.holds.buttons != 0 {
            events.push(InputEvent::Buttons(0));
        }
        events
    }
}

impl Holds {
    fn heard(&mut self, event: InputEvent) {
        match event {
            InputEvent::Key(code) => {
                self.keys.retain(|key| *key != code & 0x7F);
                if code & 0x80 == 0 {
                    self.keys.push(code);
                }
            }
            InputEvent::Joystick(port, held) => self.pads[port] = held,
            InputEvent::Buttons(held) => self.buttons = held,
            InputEvent::Move(..) => {}
        }
    }
}
