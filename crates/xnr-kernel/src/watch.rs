//! What the guest asks of DOS, IOCS and FE, told to somebody who watches
//! (OBS-002). Watching reads the registers and main RAM and changes nothing.
//! When nobody does, all of it costs one look at an `Option` for each call.

use std::time::{Duration, Instant};

use xnr_abi::Service;
use xnr_cpu::{GatewayCall, GuestRegs, M68kCpu};
use xnr_machine::RamBus;

use crate::hook;
use crate::service::P1Service;

/// Takes what happens, as it happens.
pub type Watcher = Box<dyn FnMut(&Happening)>;

#[derive(Debug, Clone)]
pub enum Happening<'a> {
    /// The host has started a program of the drive, by the name it was given.
    Program(&'a str),
    Call(&'a Call),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    Dos,
    Iocs,
    Fe,
}

/// How the guest has come to the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// By its word: `TRAP #15`, or the F-line opcode.
    Word,
    /// By the address of XNR's own routine, which it had from a vector.
    Routine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// XNR has done it.
    Done,
    /// A routine of the guest has the call. What that asks XNR for comes as
    /// calls of its own.
    Guest,
    /// It waits. The call comes a second time when it is over.
    Waits,
    /// It ended the program the host has started.
    Ended(i32),
    /// XNR has no answer, and why.
    Unsupported(&'static str),
    /// What the call needs in guest RAM is broken.
    Broken(&'static str),
}

/// One call and what came of it.
#[derive(Debug, Clone)]
pub struct Call {
    pub family: Family,
    /// The word of a DOS or FE call, or the function number of an IOCS call.
    pub number: u16,
    pub way: Way,
    /// Cycles of the machine's 10 MHz from its start to when the call was made.
    pub at: u64,
    /// The word of the call. For [`Way::Routine`] two before the place where
    /// the guest goes on, which is the word if a routine passed the call on.
    pub pc: u32,
    pub before: GuestRegs,
    /// For DOS the first words where it has its arguments, as many as there is
    /// memory. How many are arguments is up to the call.
    pub arguments: Vec<u16>,
    pub answer: Answer,
    pub after: GuestRegs,
    /// Where the guest goes on, when that is not behind the call.
    pub goes_to: Option<u32>,
    /// Cycles that passed until the answer, those of a wait.
    pub cycles: u64,
    /// Cycles the answer costs the guest after it, with
    /// [`TimePolicy::Fidelity`](crate::TimePolicy::Fidelity).
    pub cost: u64,
    /// Bytes the call wrote to the console and to files, and the files and
    /// folders it made.
    pub console: u64,
    pub written: u64,
    pub created: u64,
    /// A device driver of the guest made it, for a call that is not over.
    pub in_driver: bool,
    /// How long the host took, when that was wanted.
    pub took: Option<Duration>,
}

const ARGUMENTS: u32 = 8;
/// Calls that wait, one in an interrupt of another. More are not all alive.
const MOST_WAITS: usize = 16;

pub(crate) struct Watch {
    tell: Watcher,
    timed: bool,
    waits: Vec<Asked>,
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(out, "Watch({} waiting)", self.waits.len())
    }
}

impl Watch {
    pub fn new(tell: Watcher, timed: bool) -> Self {
        Self {
            tell,
            timed,
            waits: Vec::new(),
        }
    }

    pub fn program(&mut self, name: &str) {
        self.waits.clear();
        (self.tell)(&Happening::Program(name));
    }
}

/// A call that has been made, before anything is done for it.
pub(crate) struct Asked {
    call: Call,
    next: u32,
    began: Option<Instant>,
}

/// A service that may be watched.
pub(crate) trait Watched: Service {
    fn watch(&mut self) -> Option<&mut Watch> {
        None
    }

    /// Bytes to the console, bytes to files, and files made, up to now.
    fn effects(&self) -> [u64; 3] {
        [0; 3]
    }

    /// What the last answer costs.
    fn charged(&mut self) -> u64 {
        0
    }

    fn in_driver(&self) -> bool {
        false
    }
}

impl Watched for P1Service {
    fn watch(&mut self) -> Option<&mut Watch> {
        self.watch.as_mut()
    }

    fn effects(&self) -> [u64; 3] {
        let files = self.dos().map(|dos| &dos.allowance);
        [
            self.output.len() as u64,
            files.map_or(0, |files| files.written),
            files.map_or(0, |files| files.created),
        ]
    }

    fn charged(&mut self) -> u64 {
        std::mem::take(&mut self.charged)
    }

    fn in_driver(&self) -> bool {
        self.depth > 0
    }
}

fn word(bus: &RamBus, at: u32) -> Option<u16> {
    let at = (at & 0x00FF_FFFF) as usize;
    let bytes = bus.ram().get(at..at + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn long(bus: &RamBus, at: u32) -> Option<u32> {
    let high = word(bus, at)?;
    Some(u32::from(high) << 16 | u32::from(word(bus, at.wrapping_add(2))?))
}

/// A call by its word, which the CPU has just passed.
pub(crate) fn by_word<S: Watched>(
    cpu: &M68kCpu,
    bus: &RamBus,
    service: &mut S,
    call: GatewayCall,
) -> Option<Box<Asked>> {
    service.watch()?;
    let (family, number) = match call {
        GatewayCall::Iocs => (Family::Iocs, cpu.regs().d[0] as u16 & 0xFF),
        GatewayCall::Dos { opcode } => (Family::Dos, opcode),
        GatewayCall::Fe { opcode } => (Family::Fe, opcode),
        // No call of anything.
        GatewayCall::Fline { .. } => return None,
    };
    let arguments = cpu.a(7);
    ask(
        cpu,
        bus,
        service,
        (family, number, Way::Word),
        cpu.pc().0,
        arguments,
    )
}

/// The guest stands on XNR's routine of a DOS call.
pub(crate) fn by_dos_routine<S: Watched>(
    cpu: &M68kCpu,
    bus: &RamBus,
    service: &mut S,
) -> Option<Box<Asked>> {
    service.watch()?;
    let (number, next) = hook::caller(cpu, |at| long(bus, at));
    let call = (Family::Dos, number, Way::Routine);
    ask(cpu, bus, service, call, next, cpu.a(6))
}

/// The guest stands on XNR's dispatcher of IOCS or on one of its routines.
pub(crate) fn by_iocs_routine<S: Watched>(
    cpu: &M68kCpu,
    bus: &RamBus,
    service: &mut S,
    dispatcher: (u32, u32),
) -> Option<Box<Asked>> {
    service.watch()?;
    let sp = cpu.a(7);
    let (entry, inside) = dispatcher;
    // The frame of the exception, which may be under what the dispatcher keeps.
    let next = if cpu.pc().0 & 0x00FF_FFFF == entry {
        long(bus, sp.wrapping_add(2))
    } else {
        match long(bus, sp) {
            Some(back) if back & 0x00FF_FFFF == inside => long(bus, sp.wrapping_add(10)),
            back => back,
        }
    };
    let number = cpu.regs().d[0] as u16 & 0xFF;
    let call = (Family::Iocs, number, Way::Routine);
    ask(cpu, bus, service, call, next.unwrap_or(0), sp)
}

fn ask<S: Watched>(
    cpu: &M68kCpu,
    bus: &RamBus,
    service: &mut S,
    (family, number, way): (Family, u16, Way),
    next: u32,
    arguments: u32,
) -> Option<Box<Asked>> {
    let next = next & 0x00FF_FFFF;
    let [console, written, created] = service.effects();
    let in_driver = service.in_driver();
    // What an answer nobody was told of has cost.
    service.charged();
    let words = if family == Family::Dos { ARGUMENTS } else { 0 };
    let regs = cpu.regs();
    let call = Call {
        family,
        number,
        way,
        at: bus.elapsed(),
        pc: next.wrapping_sub(2) & 0x00FF_FFFF,
        before: regs,
        arguments: (0..words)
            .map_while(|index| word(bus, arguments.wrapping_add(index * 2)))
            .collect(),
        answer: Answer::Waits,
        after: regs,
        goes_to: None,
        cycles: 0,
        cost: 0,
        console,
        written,
        created,
        in_driver,
        took: None,
    };
    let began = service.watch()?.timed.then(Instant::now);
    Some(Box::new(Asked { call, next, began }))
}

/// What came of a call. A call that waits is told of once, and again when it
/// is over, then with all that happened from its start.
pub(crate) fn told<S: Watched>(
    cpu: &M68kCpu,
    bus: &RamBus,
    service: &mut S,
    asked: Option<Box<Asked>>,
    answer: Answer,
) {
    let Some(mut asked) = asked else {
        return;
    };
    let [console, written, created] = service.effects();
    let cost = service.charged();
    let Some(watch) = service.watch() else {
        return;
    };
    let call = &mut asked.call;
    // The output of a run can have been taken in the meantime.
    call.console = console.saturating_sub(call.console);
    call.written = written.saturating_sub(call.written);
    call.created = created.saturating_sub(call.created);
    call.took = asked.began.map(|began| began.elapsed());
    let place = |call: &Call| (call.pc, call.before.a[7], call.family, call.number);
    let here = place(call);
    let known = watch
        .waits
        .iter()
        .rposition(|wait| place(&wait.call) == here);
    if let Some(known) = known {
        let first = &watch.waits[known].call;
        call.at = first.at;
        call.console += first.console;
        call.written += first.written;
        call.created += first.created;
        call.took = call.took.zip(first.took).map(|(more, took)| took + more);
    }
    call.answer = answer;
    if answer == Answer::Waits {
        if let Some(known) = known {
            watch.waits[known] = *asked;
            return;
        }
        (watch.tell)(&Happening::Call(call));
        if watch.waits.len() == MOST_WAITS {
            watch.waits.remove(0);
        }
        watch.waits.push(*asked);
        return;
    }
    if let Some(known) = known {
        watch.waits.remove(known);
    }
    call.after = cpu.regs();
    // A state that was loaded while the call waited can be of an earlier time.
    call.cycles = bus.elapsed().saturating_sub(call.at);
    call.cost = cost;
    let on = cpu.pc().0 & 0x00FF_FFFF;
    let left = matches!(answer, Answer::Done | Answer::Guest) && on != asked.next;
    call.goes_to = left.then_some(on);
    (watch.tell)(&Happening::Call(call));
}

/// Why XNR did not answer.
pub(crate) fn why_not(call: GatewayCall, d0: u32) -> &'static str {
    let known = match call {
        GatewayCall::Dos { opcode } => crate::dos_calls().contains(&u32::from(opcode & 0xFF)),
        GatewayCall::Iocs => xnr_abi::iocs_call(d0),
        GatewayCall::Fe { .. } | GatewayCall::Fline { .. } => false,
    };
    if known {
        "XNR does this call, but not with these arguments or in this state"
    } else {
        "XNR does not do this call"
    }
}
