//! Read-only JSONL traces (OBS-002): the calls of the guest ([`CallLog`], what
//! `xnr --trace` writes), and each CPU step ([`Tracer`], the P1 subset).
//!
//! [`Tracer::record`] borrows the CPU immutably and writes one object that
//! `spec/observe/trace.schema.json` accepts.
//! The run id is an opaque token: drive letters, slashes and backslashes are
//! rejected so a host path is not written into the log.

mod calls;
mod names;

pub use calls::{CallLog, Counted, Recent, LAST_LINES};

use std::io::{self, Write};

use serde_json::{json, Value};
use xnr_cpu::{GatewayCall, M68kCpu, RunExit};

const SCHEMA: &str = include_str!("../../../spec/observe/trace.schema.json");

/// A writer of trace events. It does not own the CPU or the bus.
pub struct Tracer<W> {
    run_id: String,
    seq: u64,
    out: W,
}

impl<W: Write> Tracer<W> {
    pub fn new(run_id: &str, out: W) -> Result<Self, TraceError> {
        check_run_id(run_id)?;
        Ok(Self {
            run_id: run_id.to_string(),
            seq: 0,
            out,
        })
    }

    /// Append one event for a step that has already finished.
    pub fn record(&mut self, cpu: &M68kCpu, exit: RunExit) -> io::Result<()> {
        self.seq += 1;
        let event = event(&self.run_id, self.seq, cpu, exit);
        serde_json::to_writer(&mut self.out, &event)?;
        self.out.write_all(b"\n")?;
        self.out.flush()
    }
}

fn check_run_id(run_id: &str) -> Result<(), TraceError> {
    let names_a_place = run_id.is_empty() || run_id.contains(['\\', '/', ':']);
    (!names_a_place).then_some(()).ok_or(TraceError::RunId)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceError {
    /// Empty, or contains a path separator or a drive-letter colon.
    RunId,
}

fn event(run_id: &str, seq: u64, cpu: &M68kCpu, exit: RunExit) -> Value {
    let regs = cpu.regs();
    let (entry, family, api_id, cycles) = classify(exit);
    json!({
        "schema_version": 1,
        "run_id": run_id,
        "seq": seq,
        "cpu": "m68000",
        "profile": "xvi",
        "pc": cpu.pc().0,
        "entry": entry,
        "api_family": family,
        "api_id": api_id,
        "virtual_cycles": cycles,
        "registers": {
            "d": regs.d,
            "a": regs.a,
            "sr": regs.sr,
        }
    })
}

fn classify(exit: RunExit) -> (&'static str, Option<&'static str>, Option<u32>, Option<i32>) {
    match exit {
        RunExit::Stepped { cycles } => ("stepped", None, None, Some(cycles)),
        RunExit::Gateway(GatewayCall::Iocs) => ("gateway", Some("iocs"), Some(15), None),
        RunExit::Gateway(GatewayCall::Dos { opcode }) => {
            ("gateway", Some("dos"), Some(u32::from(opcode)), None)
        }
        RunExit::Gateway(GatewayCall::Fe { opcode }) => {
            ("gateway", Some("fe"), Some(u32::from(opcode)), None)
        }
        RunExit::Gateway(GatewayCall::Fline { opcode }) => {
            ("gateway", Some("fline"), Some(u32::from(opcode)), None)
        }
        RunExit::Trap { number } => ("trap", None, Some(u32::from(number)), None),
        RunExit::Aline { opcode } => ("aline", None, Some(u32::from(opcode)), None),
        RunExit::Illegal { opcode } => ("illegal", None, Some(u32::from(opcode)), None),
        RunExit::Breakpoint { number } => ("breakpoint", None, Some(u32::from(number)), None),
        RunExit::Stopped => ("stopped", None, None, None),
    }
}

/// Structural check against the required keys and `additionalProperties: false`
/// objects in the schema. It is not a full JSON Schema evaluator.
pub fn line_fits_schema(line: &str) -> bool {
    let schema: Value = serde_json::from_str(SCHEMA).expect("trace schema is json");
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        return false;
    };
    object_fits(&schema, &event)
}

fn object_fits(schema: &Value, value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return false;
    };
    if schema.get("additionalProperties").and_then(Value::as_bool) == Some(false) {
        for key in object.keys() {
            if !properties.contains_key(key) {
                return false;
            }
        }
    }
    let Some(required) = schema.get("required").and_then(Value::as_array) else {
        return false;
    };
    for key in required {
        let Some(name) = key.as_str() else {
            return false;
        };
        let Some(child) = object.get(name) else {
            return false;
        };
        let Some(property) = properties.get(name) else {
            return false;
        };
        if property.get("properties").is_some() && !object_fits(property, child) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use xnr_machine::RamBus;
    use xnr_types::GuestAddr;

    fn boot(code_at: u32, words: &[u16]) -> (M68kCpu, RamBus) {
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        bus.write_long(GuestAddr(0), 0x0000_8000).unwrap();
        bus.write_long(GuestAddr(4), code_at).unwrap();
        for (i, word) in words.iter().enumerate() {
            bus.write_word(GuestAddr(code_at + (i as u32) * 2), *word)
                .unwrap();
        }
        let mut cpu = M68kCpu::new();
        cpu.reset(&mut bus);
        (cpu, bus)
    }

    #[test]
    fn rejects_a_host_path_as_the_run_id() {
        assert_eq!(
            Tracer::new(r"E:\secret\run", Vec::new()).err(),
            Some(TraceError::RunId)
        );
        assert!(Tracer::new("probe-1", Vec::new()).is_ok());
    }

    #[test]
    fn step_and_gateway_lines_match_the_schema() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E71, 0x4E4F]);
        let mut tracer = Tracer::new("probe-1", Vec::new()).unwrap();
        let stepped = cpu.step(&mut bus);
        tracer.record(&cpu, stepped).unwrap();
        let gateway = cpu.step(&mut bus);
        tracer.record(&cpu, gateway).unwrap();

        let text = String::from_utf8(tracer.out).unwrap();
        let mut lines = text.lines();
        let first: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        let second: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        assert!(lines.next().is_none());

        assert_eq!(first["seq"], 1);
        assert_eq!(first["entry"], "stepped");
        assert_eq!(first["pc"], 0x402);
        assert!(first["virtual_cycles"].as_i64().unwrap() > 0);
        assert!(first["api_family"].is_null());
        assert_eq!(first["registers"]["d"].as_array().unwrap().len(), 8);

        assert_eq!(second["seq"], 2);
        assert_eq!(second["entry"], "gateway");
        assert_eq!(second["api_family"], "iocs");
        assert_eq!(second["api_id"], 15);
        assert!(second["virtual_cycles"].is_null());
        assert_eq!(second["pc"], 0x404);

        for line in text.lines() {
            assert!(line_fits_schema(line), "{line}");
        }
    }
}
