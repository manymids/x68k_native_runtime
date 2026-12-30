//! A log of what the guest asks of DOS, IOCS and FE (OBS-002): one JSON object
//! on a line, as `spec/observe/calls.schema.json` has it.
//!
//! Nothing in it comes from the host unless its time was wanted, so that two
//! runs of the same input give the same bytes. It has no path of the host and
//! no memory of the guest but the words where a DOS call has its arguments.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::io::{self, Write};

use xnr_kernel::{Answer, Call, Family, Happening, Way};

use crate::names;
use crate::TraceError;

/// Lines that are kept when the log is full, so that it has the end of a run.
pub const LAST_LINES: usize = 200;

enum Kept {
    Call(Box<Call>),
    Line(&'static str, String),
}

pub struct CallLog<W> {
    out: W,
    run_id: String,
    seq: u64,
    /// Bytes there is still room for.
    room: u64,
    left_out: u64,
    /// Each with its number. A call is only written out when the log ends: some
    /// programs look at the keys a hundred thousand times a second.
    last: VecDeque<(u64, Kept)>,
    failed: Option<io::Error>,
}

impl<W: Write> CallLog<W> {
    /// `limit` is in bytes. When they are used up the log goes on with its
    /// last lines only, which [`CallLog::finish`] writes.
    pub fn new(run_id: &str, limit: u64, out: W) -> Result<Self, TraceError> {
        crate::check_run_id(run_id)?;
        Ok(Self {
            out,
            run_id: json(run_id),
            seq: 0,
            room: limit,
            left_out: 0,
            last: VecDeque::new(),
            failed: None,
        })
    }

    pub fn happened(&mut self, what: &Happening) {
        match what {
            Happening::Program(name) => {
                self.line("program", &format!(r#","name":{}"#, json(name)));
            }
            Happening::Call(call) if self.left_out > 0 => {
                self.seq += 1;
                self.keep(Kept::Call(Box::new((*call).clone())));
            }
            Happening::Call(call) => self.line("call", &of_call(call)),
        }
    }

    /// Why a program is over.
    pub fn end(&mut self, status: &str, message: &str) {
        let rest = format!(r#","status":{},"message":{}"#, json(status), json(message));
        self.line("end", &rest);
    }

    /// Write what was kept. Gives the lines that are missing, or why the log is
    /// not whole.
    pub fn finish(mut self) -> io::Result<u64> {
        let missing = self.left_out - self.last.len() as u64;
        if missing > 0 {
            let rest = format!(r#","lines":{missing}"#);
            let line = self.text(self.seq + 1 - self.left_out, "left_out", &rest);
            self.write(&line);
        }
        for (seq, kept) in std::mem::take(&mut self.last) {
            let line = match kept {
                Kept::Call(call) => self.text(seq, "call", &of_call(&call)),
                Kept::Line(event, rest) => self.text(seq, event, &rest),
            };
            self.write(&line);
        }
        match self.failed {
            Some(error) => Err(error),
            None => self.out.flush().map(|()| missing),
        }
    }

    fn text(&self, seq: u64, event: &str, rest: &str) -> String {
        text(&self.run_id, seq, event, rest)
    }

    fn line(&mut self, event: &'static str, rest: &str) {
        self.seq += 1;
        if self.left_out == 0 {
            let line = self.text(self.seq, event, rest);
            if let Some(room) = self.room.checked_sub(line.len() as u64) {
                self.room = room;
                self.write(&line);
                return;
            }
        }
        self.keep(Kept::Line(event, rest.to_string()));
    }

    fn keep(&mut self, what: Kept) {
        self.left_out += 1;
        if self.last.len() == LAST_LINES {
            self.last.pop_front();
        }
        self.last.push_back((self.seq, what));
    }

    fn write(&mut self, line: &str) {
        if self.failed.is_none() {
            self.failed = self.out.write_all(line.as_bytes()).err();
        }
    }
}

/// The log for somebody who asks while the run goes on: its last lines, and how
/// often each call was made and what came of it.
pub struct Recent {
    most: usize,
    seq: u64,
    last: VecDeque<(u64, Kept)>,
    counts: BTreeMap<(Family, u16, &'static str), u64>,
}

/// A call as it was answered in one way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counted {
    pub family: &'static str,
    pub id: String,
    pub name: Option<&'static str>,
    pub answer: &'static str,
    pub count: u64,
}

impl Recent {
    /// `most` is the number of lines it keeps.
    pub fn new(most: usize) -> Self {
        Self {
            most,
            seq: 0,
            last: VecDeque::new(),
            counts: BTreeMap::new(),
        }
    }

    pub fn happened(&mut self, what: &Happening) {
        let kept = match what {
            Happening::Program(name) => Kept::Line("program", format!(r#","name":{}"#, json(name))),
            Happening::Call(call) => {
                let answer = answer_name(call.answer).0;
                *self
                    .counts
                    .entry((call.family, call.number, answer))
                    .or_default() += 1;
                Kept::Call(Box::new((*call).clone()))
            }
        };
        self.seq += 1;
        if self.last.len() == self.most {
            self.last.pop_front();
        }
        self.last.push_back((self.seq, kept));
    }

    /// The number of the oldest line that is kept, and of the last one.
    pub fn range(&self) -> (u64, u64) {
        (self.seq + 1 - self.last.len() as u64, self.seq)
    }

    /// At most so many lines from this number on, as the log has them; those
    /// calls only that XNR had no answer to, when only these are wanted.
    pub fn lines(&self, from: u64, most: usize, unanswered: bool) -> Vec<String> {
        let wanted = |(seq, kept): &&(u64, Kept)| {
            *seq >= from
                && match kept {
                    Kept::Call(call) => {
                        !unanswered
                            || matches!(call.answer, Answer::Unsupported(_) | Answer::Broken(_))
                    }
                    Kept::Line(..) => !unanswered,
                }
        };
        let lines = self.last.iter().filter(wanted).take(most);
        let lines = lines.map(|(seq, kept)| match kept {
            Kept::Call(call) => text("\"run\"", *seq, "call", &of_call(call)),
            Kept::Line(event, rest) => text("\"run\"", *seq, event, rest),
        });
        lines.collect()
    }

    pub fn counts(&self) -> Vec<Counted> {
        let counts = self.counts.iter();
        let counts = counts.map(|((family, number, answer), count)| {
            let (family_name, digits) = family_name(*family);
            Counted {
                family: family_name,
                id: format!("{number:0digits$X}"),
                name: name_of(*family, *number),
                answer,
                count: *count,
            }
        });
        counts.collect()
    }
}

/// `run_id` is JSON already, and `rest` is the members of the event.
fn text(run_id: &str, seq: u64, event: &str, rest: &str) -> String {
    format!(
        r#"{{"schema_version":1,"run_id":{run_id},"seq":{seq},"event":"{event}","cpu":"m68000","profile":"xvi"{rest}}}{}"#,
        '\n'
    )
}

/// Its name, and how many digits its numbers have.
fn family_name(family: Family) -> (&'static str, usize) {
    match family {
        Family::Dos => ("dos", 4),
        Family::Iocs => ("iocs", 2),
        Family::Fe => ("fe", 4),
    }
}

fn answer_name(answer: Answer) -> (&'static str, Option<&'static str>) {
    match answer {
        Answer::Done => ("done", None),
        Answer::Guest => ("guest", None),
        Answer::Waits => ("waits", None),
        Answer::Ended(_) => ("ended", None),
        Answer::Unsupported(reason) => ("unsupported", Some(reason)),
        Answer::Broken(reason) => ("broken", Some(reason)),
    }
}

fn json(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

fn name_of(family: Family, number: u16) -> Option<&'static str> {
    let names = match family {
        Family::Dos => names::DOS,
        Family::Iocs => names::IOCS,
        Family::Fe => names::FE,
    };
    let found = names.binary_search_by_key(&number, |(number, _)| *number);
    found.ok().map(|index| names[index].1)
}

fn list<T: std::fmt::UpperHex>(values: impl IntoIterator<Item = T>, digits: usize) -> String {
    let mut text = String::from("[");
    for value in values {
        let comma = if text.len() > 1 { "," } else { "" };
        let _ = write!(text, r#"{comma}"{value:0digits$X}""#);
    }
    text.push(']');
    text
}

fn of_call(call: &Call) -> String {
    let (family, digits) = family_name(call.family);
    let way = match call.way {
        Way::Word => "word",
        Way::Routine => "routine",
    };
    let mut text = format!(
        r#","at_cycles":{},"pc":"{:06X}","family":"{family}","id":"{:0digits$X}""#,
        call.at, call.pc, call.number
    );
    let mut add = |part: std::fmt::Arguments| {
        let _ = text.write_fmt(part);
    };
    if let Some(name) = name_of(call.family, call.number) {
        add(format_args!(r#","name":"{name}""#));
    }
    add(format_args!(r#","way":"{way}""#));
    if call.in_driver {
        add(format_args!(r#","in_driver":true"#));
    }
    if call.family == Family::Dos {
        let words = list(call.arguments.iter().copied(), 4);
        add(format_args!(r#","arguments":{words}"#));
    }
    let before = &call.before;
    add(format_args!(
        r#","before":{{"d":{},"a":{},"sr":"{:04X}"}}"#,
        list(before.d, 8),
        list(before.a, 8),
        before.sr
    ));
    let (answer, reason) = answer_name(call.answer);
    add(format_args!(r#","answer":"{answer}""#));
    if let Some(reason) = reason {
        add(format_args!(r#","reason":{}"#, json(reason)));
    }
    if let Answer::Ended(code) = call.answer {
        add(format_args!(r#","exit_code":{code}"#));
    }
    if matches!(call.answer, Answer::Done) {
        add(format_args!(r#","d0":"{:08X}""#, call.after.d[0]));
        let changed = changes(call);
        if !changed.is_empty() {
            add(format_args!(r#","changed":{{{changed}}}"#));
        }
    }
    if let Some(on) = call.goes_to {
        add(format_args!(r#","goes_to":"{on:06X}""#));
    }
    for (name, value) in [
        ("cycles", call.cycles),
        ("cost_cycles", call.cost),
        ("console_bytes", call.console),
        ("file_bytes", call.written),
        ("files_made", call.created),
    ] {
        if value != 0 {
            add(format_args!(r#","{name}":{value}"#));
        }
    }
    if let Some(took) = call.took {
        add(format_args!(r#","host_ns":{}"#, took.as_nanos()));
    }
    text
}

/// The registers but D0 that are not what they were, as members of an object.
fn changes(call: &Call) -> String {
    let (before, after) = (&call.before, &call.after);
    let mut text = String::new();
    let mut add = |name: std::fmt::Arguments, was: u32, is: u32, digits: usize| {
        if was != is {
            let comma = if text.is_empty() { "" } else { "," };
            let _ = write!(text, r#"{comma}"{name}":"{is:0digits$X}""#);
        }
    };
    for index in 1..8 {
        add(format_args!("d{index}"), before.d[index], after.d[index], 8);
    }
    for index in 0..8 {
        add(format_args!("a{index}"), before.a[index], after.a[index], 8);
    }
    add(format_args!("sr"), before.sr.into(), after.sr.into(), 4);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use xnr_cpu::GuestRegs;

    const SCHEMA: &str = include_str!("../../../spec/observe/calls.schema.json");

    fn call(answer: Answer) -> Call {
        let regs = GuestRegs {
            d: [0x3D; 8],
            a: [0x8000; 8],
            sr: 0x2000,
        };
        Call {
            family: Family::Dos,
            number: 0xFF3D,
            way: Way::Word,
            at: 1234,
            pc: 0x2_0100,
            before: regs,
            arguments: vec![2, 0xABCD],
            answer,
            after: GuestRegs {
                d: [u32::MAX, 0x3D, 7, 0x3D, 0x3D, 0x3D, 0x3D, 0x3D],
                ..regs
            },
            goes_to: None,
            cycles: 0,
            cost: 0,
            console: 0,
            written: 0,
            created: 0,
            in_driver: false,
            took: None,
        }
    }

    fn log(limit: u64, fill: impl FnOnce(&mut CallLog<&mut Vec<u8>>)) -> (Vec<Value>, u64) {
        let mut out = Vec::new();
        let mut log = CallLog::new("run", limit, &mut out).unwrap();
        fill(&mut log);
        let missing = log.finish().unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines = text.lines().map(|line| serde_json::from_str(line).unwrap());
        (lines.collect(), missing)
    }

    /// Every member the line has is in the schema with a type or a value that
    /// fits, and every one that the schema wants is there.
    fn fits(line: &Value) {
        let schema: Value = serde_json::from_str(SCHEMA).unwrap();
        let event = line["event"].as_str().unwrap();
        let of_event = &schema["$defs"][event];
        let line = line.as_object().unwrap();
        for wanted in [&schema["required"], &of_event["required"]] {
            for name in wanted.as_array().unwrap() {
                assert!(line.contains_key(name.as_str().unwrap()), "{name}");
            }
        }
        for (name, value) in line {
            let rule = match &schema["properties"][name] {
                Value::Null => &of_event["properties"][name],
                rule => rule,
            };
            assert!(rule.is_object(), "{name} is not in the schema");
            if let Some(allowed) = rule["enum"].as_array() {
                assert!(allowed.contains(value), "{name}: {value}");
            }
            let kind = match value {
                Value::String(_) => "string",
                Value::Number(_) => "integer",
                Value::Bool(_) => "boolean",
                Value::Array(_) => "array",
                _ => "object",
            };
            if rule["const"].is_null() && rule["enum"].is_null() {
                assert_eq!(rule["type"], kind, "{name}");
            }
        }
    }

    #[test]
    fn a_line_has_what_was_asked_and_what_came_of_it() {
        let (lines, missing) = log(1 << 20, |log| {
            log.happened(&Happening::Program("A:\\TOOL.X"));
            log.happened(&Happening::Call(&call(Answer::Done)));
            log.end("exited", "the program ended with exit code 0");
        });
        assert_eq!((lines.len(), missing), (3, 0));
        lines.iter().for_each(fits);
        assert_eq!(lines[0]["name"], "A:\\TOOL.X");
        let call = &lines[1];
        assert_eq!(call["seq"], 2);
        assert_eq!(call["at_cycles"], 1234);
        assert_eq!(call["id"], "FF3D");
        assert_eq!(call["name"], "_OPEN");
        assert_eq!(call["arguments"], serde_json::json!(["0002", "ABCD"]));
        assert_eq!(call["d0"], "FFFFFFFF");
        assert_eq!(call["changed"], serde_json::json!({"d2": "00000007"}));
        assert_eq!(lines[2]["status"], "exited");
    }

    #[test]
    fn each_answer_fits_the_schema_and_a_refusal_has_its_reason() {
        for answer in [
            Answer::Done,
            Answer::Guest,
            Answer::Waits,
            Answer::Ended(-1),
            Answer::Unsupported("why"),
            Answer::Broken("why"),
        ] {
            for family in [Family::Dos, Family::Iocs, Family::Fe] {
                let call = Call {
                    family,
                    way: Way::Routine,
                    goes_to: Some(0x1000),
                    cycles: 1,
                    cost: 2,
                    console: 3,
                    written: 4,
                    created: 5,
                    in_driver: true,
                    took: Some(std::time::Duration::from_nanos(9)),
                    ..call(answer)
                };
                let (lines, _) = log(1 << 20, |log| log.happened(&Happening::Call(&call)));
                fits(&lines[0]);
                let refused = matches!(answer, Answer::Unsupported(_) | Answer::Broken(_));
                assert_eq!(lines[0]["reason"] == "why", refused);
            }
        }
    }

    #[test]
    fn a_full_log_has_its_start_and_its_end_and_says_what_is_missing() {
        let count = 1000;
        let (lines, missing) = log(10_000, |log| {
            for _ in 0..count {
                log.happened(&Happening::Call(&call(Answer::Done)));
            }
            log.end("exited", "");
        });
        lines.iter().for_each(fits);
        let at = lines.iter().position(|line| line["event"] == "left_out");
        let at = at.unwrap();
        assert_eq!(lines.len(), at + 1 + LAST_LINES);
        assert_eq!(lines[at]["lines"], missing);
        assert_eq!(at as u64 + missing + LAST_LINES as u64, count + 1);
        let seq = |index: usize| lines[index]["seq"].as_u64().unwrap();
        assert_eq!(seq(at), at as u64 + 1);
        assert_eq!(seq(at + 1), seq(at) + missing);
        assert_eq!(lines.last().unwrap()["event"], "end");
        // The first to have no room, and none that was only kept.
        let (lines, missing) = log(0, |log| log.end("exited", ""));
        assert_eq!((lines.len(), missing), (1, 0));
    }

    #[test]
    fn the_last_calls_are_there_for_who_asks_and_all_are_counted() {
        let mut recent = Recent::new(4);
        assert_eq!((recent.range(), recent.counts().len()), ((1, 0), 0));
        recent.happened(&Happening::Program("TOOL.X"));
        for answer in [Answer::Done, Answer::Unsupported("why"), Answer::Done] {
            recent.happened(&Happening::Call(&call(answer)));
        }
        assert_eq!(recent.range(), (1, 4));
        let seq = |lines: Vec<String>| -> Vec<u64> {
            let lines = lines.iter().map(|line| serde_json::from_str(line).unwrap());
            let lines: Vec<Value> = lines.collect();
            lines.iter().for_each(fits);
            lines.iter().map(|l| l["seq"].as_u64().unwrap()).collect()
        };
        assert_eq!(seq(recent.lines(0, 9, false)), [1, 2, 3, 4]);
        recent.happened(&Happening::Call(&call(Answer::Broken("why"))));
        assert_eq!(recent.range(), (2, 5));
        assert_eq!(seq(recent.lines(3, 2, false)), [3, 4]);
        assert_eq!(seq(recent.lines(0, 9, true)), [3, 5]);
        let counts = recent.counts();
        let counts: Vec<_> = counts.iter().map(|c| (c.answer, c.count)).collect();
        assert_eq!(counts, [("broken", 1), ("done", 2), ("unsupported", 1)]);
    }

    #[test]
    fn a_log_that_cannot_be_written_says_so() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("full"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut log = CallLog::new("run", 1 << 20, Full).unwrap();
        log.end("exited", "");
        assert!(log.finish().is_err());
        assert!(CallLog::new("C:\\me", 0, Full).is_err());
    }

    #[test]
    fn the_names_are_those_of_the_ledger() {
        let ledger = |text: &str| -> Vec<(u16, String)> {
            let mut symbol = "";
            let mut names = Vec::new();
            for line in text.lines() {
                if let Some(name) = line.strip_prefix("  symbol: ") {
                    symbol = name;
                }
                if let Some(number) = line.strip_prefix("  opcode: 0x") {
                    let number = u16::from_str_radix(number, 16).unwrap();
                    if symbol != "null" {
                        names.push((number, symbol.to_string()));
                    }
                }
            }
            names
        };
        for (names, text) in [
            (names::DOS, include_str!("../../../spec/api/dos.yaml")),
            (names::IOCS, include_str!("../../../spec/api/iocs.yaml")),
            (names::FE, include_str!("../../../spec/api/fe.yaml")),
        ] {
            let own: Vec<_> = names.iter().map(|(n, s)| (*n, s.to_string())).collect();
            assert!(own.len() > 50 && own == ledger(text));
            assert!(names.windows(2).all(|pair| pair[0].0 < pair[1].0));
        }
    }
}
