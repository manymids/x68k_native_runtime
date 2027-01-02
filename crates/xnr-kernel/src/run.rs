//! Run one ordinary `.X` until DOS exit.
//!
//! crt0 reaches `main` only if `_SETBLOCK` (`$FF4A`) returns a non-negative
//! D0 and `_B_BPEEK` (`$82`, issued with `moveq` so D0 is sign-extended)
//! returns. `_SETBLOCK` is a service on the chain of memory blocks. `_B_BPEEK`
//! is answered here just far enough for crt0, and any other unrecognized call
//! stops the run.

use xnr_abi::{
    arrive_m1, handle, m1_guest_owns, GatewayStep, Interrupt, M1Arrival, M1Target, Service,
};
use xnr_cpu::{GatewayCall, M68kCpu, RunExit};
use xnr_iocs::{font_window, FontSource};
use xnr_machine::{GuestMemory, Hardware, RamBus};
use xnr_types::{CpuModel, GuestAddr};

use crate::dos::Dos;
use crate::drive::Drive;
use crate::driver::{self, StartError};
use crate::entry::{publish_entry, EntryError, StartArgs};
use crate::fonts::MissingFont;
use crate::hook;
use crate::input::InputEvent;
use crate::layout::{read_u32, write_u32, AccessError, Layouts};
use crate::limits::{Allowance, Control, Limits, Usage};
use crate::load::{load, Kind, LoadError};
use crate::memory::{Block, Memory};
use crate::mouse;
use crate::service::P1Service;
use crate::sound;
use crate::watch::{self, Answer, Asked, Watch, Watched, Watcher};

const STEP_BUDGET: u64 = 2_000_000;
/// What one program may write to the console, unless a run says less.
pub const OUTPUT_LIMIT: usize = 16 << 20;
const LOAD_AT: u32 = 0x2_0000;
/// Where TRAP #15 goes when a guest calls the old entry from its own handler.
const M3_IOCS_ENTRY: u32 = 0x1000;
/// Behind the `jsr` of [`M3_DISPATCHER`].
const M3_CALLED: u32 = M3_IOCS_ENTRY + 24;
/// XNR's own dispatcher, written from what a guest can see of one
/// (`reports/p2-iocs.md`): the function number in the low byte of D0, its
/// routine through the table at `$400`, the number at `$A0E` while the routine
/// runs and `$FFFF` after it, and every register but the routine's results kept.
const M3_DISPATCHER: &[u16] = &[
    0x2F08, //                 move.l  a0,-(sp)
    0x0280, 0x0000, 0x00FF, // andi.l  #$FF,d0
    0x31C0, 0x0A0E, //         move.w  d0,$A0E.w
    0x3040, //                 movea.w d0,a0
    0xD0C8, //                 adda.w  a0,a0
    0xD0C8, //                 adda.w  a0,a0
    0x2068, 0x0400, //         movea.l $400(a0),a0
    0x4E90, //                 jsr     (a0)
    0x31FC, 0xFFFF, 0x0A0E, // move.w  #-1,$A0E.w
    0x205F, //                 movea.l (sp)+,a0
    0x4E73, //                 rte
];

/// Each IOCS function M3 answers has one `RTS` here, at `$10 * function`, for
/// a guest to chain to. They are where the ROM would be, as those of M0 are.
const M3_ROUTINES: u32 = 0x00FF_2000;

/// Where the vectors of the calls M3 has not lead.
const NO_CALL: u32 = 0x1050;

/// What the interrupt vectors name in M3. Each place is a `NOP`, where the
/// host does the work, and an `RTE`. A guest may hook the vector and jump here.
///
/// They are where the ROM would be, in a page that XNR makes and that is empty
/// but for them: resident programs take a TRAP or an interrupt for free when
/// its vector leads there. The first is for vectors nobody uses.
const M3_INTERRUPTS: [(u32, Option<Interrupt>); 6] = [
    (hook::NOTHING, None),
    (0x00FF_1044, Some(Interrupt::Timer)),
    (0x00FF_1048, Some(Interrupt::Keyboard)),
    (0x00FF_104C, Some(Interrupt::Mouse)),
    (0x00FF_1054, Some(Interrupt::Memory)),
    (0x00FF_1058, Some(Interrupt::Samples)),
];
const OWN_ROM: u32 = 0x00FF_1000;
/// The end of the ROM, all 0. Some programs clear a vector, and others look
/// for a name before the place it leads to.
const ROM_END: u32 = 0x00FF_FF00;
/// `NOP` and `RTE`.
const RETURN: u32 = 0x4E71_4E73;
/// What the F-line vector names until a program hooks it, a `NOP` and an `RTE`
/// that the host sees first. A hook sends the calls it does not know here.
const M3_FLINE: u32 = 0x00FF_1060;
/// The 6 × 12 shapes.
const SMALL_SHAPES: u32 = 0x00FF_3000;
/// Gives a packet of the mouse to the routine of the guest, and ends the
/// interrupt: `ANDI #$F8FF,SR`, `MOVEM.L D0-D7/A0-A6,-(SP)`, `LEA $CB1.W,A1`, `MOVEA.L $938.W,A0`,
/// `JSR (A0)`, `BCLR #7,$BBF.W`, `MOVEM.L (SP)+,D0-D7/A0-A6`, `RTE`.
const MOUSE_CALL: u32 = 0x00FF_10C0;
const MOUSE_CALL_WORDS: [u16; 15] = [
    0x027C, 0xF8FF, 0x48E7, 0xFFFE, 0x43F8, 0x0CB1, 0x2078, 0x0938, 0x4E90, 0x08B8, 0x0007, 0x0BBF,
    0x4CDF, 0x7FFF, 0x4E73,
];
/// The shape of the mouse cursor.
const ARROW_AT: u32 = 0x1080;

/// CPU cycles that pass before a call that waits is made again.
const WAIT_CYCLES: u64 = 200;
/// A guest that waits this long after the last event of the input log stops:
/// 10 seconds of virtual time.
const WAIT_LIMIT: u64 = 100_000_000;

/// A program that has looked for a key in vain for so long, and written
/// nothing, is given one: a fifth of a second.
const LOOKS_IN_VAIN: u64 = 2_000_000;

/// The answer of a [`Typist`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    /// One byte of a character of the guest.
    Byte(u8),
    NotYet,
    Over,
}

/// Asked when a program has no key: whether it waits for one, or only looks.
/// It may take some time to answer, but should not take long.
pub type Typist = Box<dyn FnMut(bool) -> Typed>;

const CMDLINE_AT: u32 = 0x9000;
const ENV_AT: u32 = 0x9100;
const ENV_SIZE: u32 = 0x200;
/// The environment of the root process when it starts programs, above the
/// shell's line.
const SHELL_ENV_AT: u32 = 0x9400;
const SHELL_ENV_SIZE: u32 = 0x1000;
/// Characters the programs make themselves, up to the first program's PSP.
const SHAPES_AT: u32 = SHELL_ENV_AT + SHELL_ENV_SIZE;
/// Bytes of variables that fit, each with a 0 after it.
pub const ENVIRONMENT_ROOM: usize = SHELL_ENV_SIZE as usize - 6;
const ENTRY_STACK: u32 = 0x8000;
/// The list of devices, which holds only `NUL`. A resident program looks for
/// it from `$6800` on, by the name and the attributes, and adds itself.
const DEVICES_AT: u32 = driver::DEVICES_AT;
const DEVICE_NUL: [u16; 11] = [
    0xFFFF, 0xFFFF, // the last of the list
    0x8024, // a character device, and the one that is NUL
    0x0000, 0x6916, 0x0000, 0x6916, // both of its routines: the RTS after it
    0x4E55, 0x4C20, 0x2020, 0x2020, // "NUL     "
];
/// Supervisor stack for M3. `M68kCpu::new` leaves SSP at 0, and `set_sr` into
/// user mode parks that value. An exception would then push its frame at 0.
const ENTRY_SSP: u32 = 0x6000;

/// What the guest produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestOutput {
    pub stdout: Vec<u8>,
    pub exit_code: i32,
    pub steps: u64,
    pub tvram: Vec<u8>,
    /// Characters the font has no shape for, each once.
    pub missing_font: Vec<MissingFont>,
}

/// `TRAP #15`, which calls IOCS.
pub const TRAP_15: u16 = 0x4E4F;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    Boot(AccessError),
    Load(LoadError),
    Entry(EntryError),
    /// A call this runner does not answer. `detail` is D0 at the stop, and
    /// `opcode` what made the call, or 0.
    Unsupported {
        pc: u32,
        detail: u32,
        opcode: u16,
    },
    /// An exception with no guest handler. `pc` is the instruction that caused it.
    Fault {
        pc: u32,
        kind: FaultKind,
    },
    Budget,
    /// The program wrote more than [`OUTPUT_LIMIT`] bytes to the console.
    Output,
    /// More virtual time than the run may have.
    Cycles,
    /// More to files than the run may write, or more files than it may make.
    /// What went over was not done.
    Files,
    /// The host's clock passed the end the run was given.
    Late,
    /// The host was asked to end the run.
    Cancelled,
    /// The guest waits for input and the input log has ended, or for the end
    /// of a picture on a screen that has none.
    NoInput,
    /// A call found what it needs in guest RAM broken, such as the chain of
    /// memory blocks (MEM-004). Nothing was changed.
    Broken {
        pc: u32,
        reason: &'static str,
    },
}

/// Why a handler-less guest stopped. The categories do not share a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultKind {
    /// Vector taken inside the step. 2 bus error, 3 address error, 5 zero
    /// divide, 6 CHK, 7 TRAPV, 8 privilege violation.
    Vector(u8),
    /// `TRAP #n`. `n` is not a vector number.
    Trap(u8),
    /// A-line opcode.
    Aline(u16),
    /// Illegal opcode.
    Illegal(u16),
    /// F-line opcode that was not answered as DOS or FE.
    Fline(u16),
    /// `BKPT #n`.
    Breakpoint(u8),
    /// `STOP` reached supervisor mode.
    Stop,
}

/// A machine that stands at the first instruction of a program.
pub(crate) struct Started {
    pub cpu: M68kCpu,
    pub bus: RamBus,
    pub service: P1Service,
    table: u32,
    slot: u32,
    /// Cycles that went by in calls that wait for a key. Only [`run_frames`]
    /// counts them. No state has them, as they do nothing to the machine.
    pub key_waits: u64,
}

/// Takes what the guest writes, as it writes it.
pub type Output<'a> = &'a mut dyn FnMut(&[u8]);

/// Load `file` on a 2 MiB machine and run it.
///
/// The window of `font` is installed at `$F00000`.
pub fn run_x(file: &[u8], font: FontSource) -> Result<GuestOutput, RunError> {
    run_x_with_input(file, font, &[])
}

/// [`run_x`] with an input log. Each event happens at its virtual time, in CPU
/// cycles from the start, and the log is in the order of time.
pub fn run_x_with_input(
    file: &[u8],
    font: FontSource,
    log: &[(u64, InputEvent)],
) -> Result<GuestOutput, RunError> {
    run_x_on(file, font, log, None)
}

/// [`run_x_with_input`] with drive A on a host folder.
pub fn run_x_on(
    file: &[u8],
    font: FontSource,
    log: &[(u64, InputEvent)],
    drive: Option<Drive>,
) -> Result<GuestOutput, RunError> {
    run_program(file, Kind::X, font, log, drive)
}

/// [`run_x_on`] for either kind of program file.
pub fn run_program(
    file: &[u8],
    kind: Kind,
    font: FontSource,
    log: &[(u64, InputEvent)],
    drive: Option<Drive>,
) -> Result<GuestOutput, RunError> {
    run_program_watched(
        file,
        kind,
        font,
        log,
        vec![drive],
        None,
        GuestMemory::default(),
    )
}

/// [`run_program`], with somebody who is told of its calls, whether to measure
/// how long the host takes for them, and how much memory the guest has.
pub fn run_program_watched(
    file: &[u8],
    kind: Kind,
    font: FontSource,
    log: &[(u64, InputEvent)],
    drives: Vec<Option<Drive>>,
    watcher: Option<(Watcher, bool)>,
    memory: GuestMemory,
) -> Result<GuestOutput, RunError> {
    run_program_watched_with_steps(file, kind, font, log, drives, watcher, memory, STEP_BUDGET)
}

/// Same as [`run_program_watched`], with an explicit guest instruction step
/// limit (`steps`, default 2,000,000).
#[allow(clippy::too_many_arguments)]
pub fn run_program_watched_with_steps(
    file: &[u8],
    kind: Kind,
    font: FontSource,
    log: &[(u64, InputEvent)],
    drives: Vec<Option<Drive>>,
    watcher: Option<(Watcher, bool)>,
    memory: GuestMemory,
    steps: u64,
) -> Result<GuestOutput, RunError> {
    let hardware = (memory, Hardware::default());
    run_program_on(file, kind, font, log, drives, watcher, hardware, steps)
}

/// [`run_program_watched_with_steps`] on a machine with this much memory and
/// this processor.
#[allow(clippy::too_many_arguments)]
pub fn run_program_on(
    file: &[u8],
    kind: Kind,
    font: FontSource,
    log: &[(u64, InputEvent)],
    drives: Vec<Option<Drive>>,
    watcher: Option<(Watcher, bool)>,
    (memory, hardware): (GuestMemory, Hardware),
    steps: u64,
) -> Result<GuestOutput, RunError> {
    let mut machine = start(file, kind, font, drives, memory, hardware)?;
    machine.service.watch = watcher.map(|(tell, timed)| Watch::new(tell, timed));
    let mut stdout = Vec::new();
    let limits = Limits {
        steps,
        ..Limits::default()
    };
    let control = Control {
        limits,
        ..Control::default()
    };
    let (ended, usage) = follow(
        &mut machine,
        log,
        &control,
        &mut |bytes| {
            stdout.extend_from_slice(bytes);
        },
        None,
    );
    let exit_code = ended?;
    Ok(GuestOutput {
        stdout,
        exit_code,
        steps: usage.steps,
        tvram: machine
            .bus
            .tvram_mut()
            .map(|bytes| bytes.to_vec())
            .unwrap_or_default(),
        missing_font: machine.service.missing_font(),
    })
}

/// Between calls, the end of a run is looked for this often. It takes well
/// under a millisecond.
const LOOK_EVERY: u64 = 4096;

/// What the DMA controller did since the last look, as a number of steps. A
/// step can start a transfer of 65,536 operands, and the next step another.
#[derive(Default)]
struct Moved(u64);

impl Moved {
    fn steps(&mut self, bus: &RamBus) -> u64 {
        let before = std::mem::replace(&mut self.0, bus.dma_operands());
        (self.0 - before) / 16
    }
}

/// Run until the program the host started ends, or a limit does. Gives its
/// exit code, and what it used in either case.
pub(crate) fn follow(
    machine: &mut Started,
    log: &[(u64, InputEvent)],
    control: &Control,
    output: Output,
    typist: Option<&mut Typist>,
) -> (Result<i32, RunError>, Usage) {
    let mut usage = Usage::default();
    let start = machine.bus.elapsed();
    if let Some(dos) = machine.service.dos_mut() {
        dos.allowance = Allowance::new(control.limits);
    }
    machine.service.watch(control, start);
    let ended = follow_to_end(machine, log, control, output, typist, &mut usage);
    usage.cycles = machine.bus.elapsed() - start;
    // Those of a call that did not come back.
    usage.steps += std::mem::take(&mut machine.service.driver_steps);
    if let Some(dos) = machine.service.dos_mut() {
        usage.written = dos.allowance.written;
        usage.created = dos.allowance.created;
    }
    (ended, usage)
}

fn follow_to_end(
    machine: &mut Started,
    log: &[(u64, InputEvent)],
    control: &Control,
    output: Output,
    mut typist: Option<&mut Typist>,
    usage: &mut Usage,
) -> Result<i32, RunError> {
    let limits = control.limits;
    let Started {
        cpu,
        bus,
        service,
        table,
        slot,
        ..
    } = machine;
    let end = bus.elapsed().saturating_add(limits.cycles);
    let mut since_look = LOOK_EVERY;
    let mut moved = Moved::default();
    let mut transferred = 0;
    let mut log = log.iter().peekable();
    let mut last_event = 0;
    let mut waits = false;
    // Since when a program has only looked for keys, and its steps then.
    let mut quiet = (bus.elapsed(), usage.steps);
    service.key_missed();
    loop {
        while let Some((_, event)) = log.next_if(|(at, _)| *at <= bus.elapsed()) {
            event.act(bus);
            last_event = bus.elapsed();
        }
        if usage.steps >= limits.steps {
            return Err(RunError::Budget);
        }
        if bus.elapsed() >= end {
            return Err(RunError::Cycles);
        }
        if since_look >= LOOK_EVERY {
            since_look = 0;
            if let Some(ended) = control.ended() {
                return Err(ended);
            }
        }
        since_look += 1 + moved.steps(bus);
        usage.steps += 1 + std::mem::take(&mut service.driver_steps);
        service.steps_left = limits.steps.saturating_sub(usage.steps);
        // A wait never passes the time of the next event.
        let patience = log.peek().map_or(WAIT_CYCLES, |(at, _)| {
            at.saturating_sub(bus.elapsed()).clamp(1, WAIT_CYCLES)
        });
        // A wait that ends on the time of an event leaves the interrupts for
        // the next round, so that the event is in the devices first.
        let on_event = log
            .peek()
            .is_some_and(|(at, _)| *at <= bus.elapsed() + patience);
        let wait = Wait {
            cycles: patience,
            take_interrupt: !on_event,
        };
        let step = step_m3(cpu, bus, service, (*table, *slot), wait);
        if !service.output.is_empty() {
            let room = limits.output - usage.output as usize;
            let shown = service.output.len().min(room);
            output(&service.output[..shown]);
            usage.output += shown as u64;
            let over = shown < service.output.len();
            service.output_left = room - shown;
            service.output.clear();
            if over {
                return Err(RunError::Output);
            }
            quiet = (bus.elapsed(), usage.steps);
        }
        if let Some(source) = typist.as_mut() {
            let ask = service.key_missed().is_some_and(|waits| {
                waits || bus.elapsed().saturating_sub(quiet.0) > LOOKS_IN_VAIN
            });
            if ask {
                let waiting = matches!(step, M3Step::Waiting);
                match source(waiting) {
                    Typed::Byte(byte) => {
                        service
                            .type_byte(bus, byte)
                            .ok_or(RunError::Boot(AccessError::Range))?;
                    }
                    // Somebody may still type. Nothing is used up meanwhile.
                    Typed::NotYet if waiting => {}
                    Typed::NotYet => usage.steps = quiet.1,
                    Typed::Over => typist = None,
                }
                quiet = (bus.elapsed(), usage.steps);
                last_event = bus.elapsed();
                since_look = LOOK_EVERY;
            }
        }
        match step {
            M3Step::Continue => {}
            M3Step::Answered => {
                waits = false;
                // A call may have taken the host long.
                since_look = LOOK_EVERY;
                if service.dos_mut().is_some_and(|dos| dos.allowance.over) {
                    return Err(RunError::Files);
                }
            }
            M3Step::Waiting => {
                let operands = bus.dma_operands();
                if service.awaits_transfer && operands != transferred {
                    // What it waits for comes nearer. The step stays counted:
                    // a transfer that never ends uses up the run.
                    transferred = operands;
                    last_event = bus.elapsed();
                    continue;
                }
                usage.steps -= 1;
                if !waits {
                    waits = true;
                    last_event = last_event.max(bus.elapsed());
                }
                if log.peek().is_none() && bus.elapsed() - last_event > WAIT_LIMIT {
                    return Err(RunError::NoInput);
                }
            }
            M3Step::Exited(code) => {
                return Ok(code);
            }
            M3Step::Failed(err) => return Err(service.driver_error.take().unwrap_or(err)),
        }
    }
}

/// Let a number of pictures pass, for a script that says what happens when.
/// Gives the exit code of a program that ended before. What the program writes to the console is on the screen, so it is dropped.
pub(crate) fn run_frames(
    machine: &mut Started,
    frames: u64,
    control: &Control,
) -> Result<Option<i32>, RunError> {
    let until = machine.bus.frames() + frames;
    let mut looks = Looks::default();
    while machine.bus.frames() < until {
        if let Some(code) = turn(machine, &mut looks, control)? {
            return Ok(Some(code));
        }
    }
    Ok(None)
}

/// When a run last looked whether it is to end.
#[derive(Default)]
pub(crate) struct Looks {
    since: u64,
    moved: Moved,
}

/// One instruction or one call. Gives the exit code when it was the last.
#[inline]
pub(crate) fn turn(
    machine: &mut Started,
    looks: &mut Looks,
    control: &Control,
) -> Result<Option<i32>, RunError> {
    looks.since += 1 + looks.moved.steps(&machine.bus);
    if looks.since >= LOOK_EVERY {
        looks.since = 0;
        if let Some(ended) = control.ended() {
            return Err(ended);
        }
    }
    let place = (machine.table, machine.slot);
    let (cpu, bus) = (&mut machine.cpu, &mut machine.bus);
    machine.service.driver_steps = 0;
    match step_m3(cpu, bus, &mut machine.service, place, PLAIN_WAIT) {
        M3Step::Continue => {}
        // Other calls wait too, for a mouse button or a picture.
        M3Step::Waiting => {
            if machine.service.key_missed() == Some(true) {
                machine.key_waits += PLAIN_WAIT.cycles;
            }
        }
        M3Step::Answered => machine.service.output.clear(),
        M3Step::Exited(code) => return Ok(Some(code)),
        M3Step::Failed(error) => {
            return Err(machine.service.driver_error.take().unwrap_or(error));
        }
    }
    Ok(None)
}

/// Instructions that one routine of a driver may take. A copy of a sector takes
/// some thousands.
const DRIVER_STEPS: u64 = 20_000_000;

/// Run a routine of a driver, which a call of DOS waits for, until it has come
/// back with its stack as it was. The input log rests in the meantime.
pub(crate) fn run_driver(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut P1Service,
    stack: u32,
) -> Result<(), RunError> {
    // `power_on` makes sure of these.
    const PLACE: (u32, u32) = (0x400, 0x0A0E);
    let broken = |cpu: &M68kCpu, reason| {
        Err(RunError::Broken {
            pc: cpu.pc().0,
            reason,
        })
    };
    // A call may need very many short routines: each looks at its start.
    let mut since_look = LOOK_EVERY;
    let mut moved = Moved::default();
    for _ in 0..DRIVER_STEPS {
        if cpu.pc().0 & 0x00FF_FFFF == hook::DRIVER_RETURN {
            return if cpu.a(7) == stack {
                Ok(())
            } else {
                broken(cpu, "a driver came back with another stack")
            };
        }
        since_look += 1 + moved.steps(bus);
        if since_look >= LOOK_EVERY {
            since_look = 0;
            if let Some(ended) = service.ended() {
                return Err(ended);
            }
        }
        if service.driver_steps >= service.steps_left {
            return Err(RunError::Budget);
        }
        if bus.elapsed() >= service.cycles_end {
            return Err(RunError::Cycles);
        }
        service.driver_steps += 1;
        match step_m3(cpu, bus, service, PLACE, PLAIN_WAIT) {
            M3Step::Continue | M3Step::Waiting => {}
            M3Step::Answered => {
                since_look = LOOK_EVERY;
                if service.output.len() > service.output_left {
                    return Err(RunError::Output);
                }
            }
            M3Step::Exited(code) => {
                service.driver_exit = Some(code);
                return broken(cpu, "a program ended in a driver");
            }
            M3Step::Failed(error) => {
                return Err(service.driver_error.take().unwrap_or(error));
            }
        }
    }
    broken(cpu, "a driver did not end what it was asked")
}

#[cfg(test)]
fn start_x(file: &[u8], font: FontSource) -> Result<Started, RunError> {
    start(
        file,
        Kind::X,
        font,
        Vec::new(),
        GuestMemory::default(),
        Hardware::default(),
    )
}

/// The machine with no program: the root process is running, and all memory
/// above it is free. `variables` are its environment, each `NAME=value`.
pub(crate) fn start_empty(
    font: FontSource,
    drives: Vec<Option<Drive>>,
    variables: &[Vec<u8>],
    memory: GuestMemory,
    hardware: Hardware,
) -> Result<Started, RunError> {
    let (mut machine, layouts) = power_on(font, drives, memory, hardware)?;
    let bus = &mut machine.bus;
    place_root(bus, &layouts, false).map_err(RunError::Boot)?;
    let env = layouts.psp.get("env_ptr").map_err(RunError::Boot)?;
    let root = read_u32(
        bus,
        GuestAddr(0),
        layouts.oswork.get("root_psp").map_err(RunError::Boot)?,
    )
    .map_err(RunError::Boot)?;
    write_u32(bus, GuestAddr(root), env, SHELL_ENV_AT).map_err(RunError::Boot)?;
    let mut text = SHELL_ENV_SIZE.to_be_bytes().to_vec();
    for variable in variables {
        text.extend_from_slice(variable);
        text.push(0);
    }
    text.extend_from_slice(&[0, 0]);
    if text.len() > SHELL_ENV_SIZE as usize {
        return Err(RunError::Boot(AccessError::Range));
    }
    for (offset, byte) in (0..).zip(text) {
        bus.write_byte(GuestAddr(SHELL_ENV_AT + offset), byte)
            .map_err(|_| RunError::Boot(AccessError::Range))?;
    }
    Ok(machine)
}

/// Load device drivers before any program, each a path on a drive and its
/// arguments. Those that did not want to stay come back by their lines.
pub(crate) fn load_drivers(
    machine: &mut Started,
    drivers: &[String],
) -> Result<Vec<String>, StartError> {
    if drivers.is_empty() {
        return Ok(Vec::new());
    }
    let Started {
        cpu, bus, service, ..
    } = machine;
    let boot = |error| StartError::Run(RunError::Boot(error));
    let layouts = Layouts::builtin().map_err(boot)?;
    let field = |name| layouts.oswork.get(name).map_err(boot);
    let root = read_u32(bus, GuestAddr(0), field("root_psp")?).map_err(boot)?;
    let end = layouts.memblk.get("end").map_err(boot)?;
    // Nobody gets the memory they are loaded to.
    let top = read_u32(bus, GuestAddr(0), field("memory_end")?).map_err(boot)?;
    write_u32(bus, GuestAddr(root), end, top).map_err(boot)?;
    set_stacks(cpu);
    let (last, gone) = driver::load_all(service, cpu, bus, LOAD_AT - 0x100, drivers)?;
    let last = last.next_multiple_of(16);
    let top = read_u32(bus, GuestAddr(0), field("memory_end")?).map_err(boot)?;
    if last > top {
        let reason = "the drivers leave no memory".to_string();
        return Err(StartError::Driver(drivers.join(", "), reason));
    }
    write_u32(bus, GuestAddr(root), end, last).map_err(boot)?;
    Ok(gone)
}

/// The stacks a program finds that the host starts.
pub(crate) fn set_stacks(cpu: &mut M68kCpu) {
    cpu.set_sr(0x2700);
    cpu.set_a(7, ENTRY_SSP);
    cpu.set_sr(0);
    cpu.set_a(7, ENTRY_STACK);
}

fn power_on(
    font: FontSource,
    drives: Vec<Option<Drive>>,
    memory: GuestMemory,
    hardware: Hardware,
) -> Result<(Started, Layouts), RunError> {
    let cpu = hardware.cpu;
    let mut bus = RamBus::xvi_with(memory);
    bus.fit(hardware);
    // Power-on MFP timers would enter through an empty vector. The vectors are
    // filled below, and then the interrupts are let in.
    bus.set_interrupt_delivery(false);
    let layouts = Layouts::builtin().map_err(RunError::Boot)?;
    crate::synthetic_boot(&mut bus, &layouts).map_err(RunError::Boot)?;
    let mut service = P1Service::new(&layouts.iocswork).map_err(RunError::Boot)?;
    service
        .start(&mut bus, ARROW_AT, M3_INTERRUPTS[0].0)
        .map_err(RunError::Boot)?;
    service
        .screen
        .fonts_mut()
        .make_room(&mut bus, SHAPES_AT, LOAD_AT - 0x100)
        .map_err(RunError::Boot)?;
    service
        .mount_font(&mut bus, font_window(font))
        .map_err(|_| RunError::Boot(AccessError::Range))?;
    service
        .screen
        .fonts_mut()
        .make_small(&mut bus, SMALL_SHAPES)
        .map_err(RunError::Boot)?;
    let table = layouts
        .vectors
        .get("iocs_vector_table")
        .map_err(RunError::Boot)?;
    let slot = layouts
        .vectors
        .get("iocs_function_slot")
        .map_err(RunError::Boot)?;
    if table.offset != 0x400 || slot.offset != 0x0A0E {
        return Err(RunError::Boot(AccessError::Range));
    }
    // Without a folder the file calls answer that there is no drive.
    let dos = Dos::new(&layouts, drives).map_err(RunError::Boot)?;
    service.mount(&mut bus, dos).map_err(RunError::Boot)?;
    publish_m3_iocs(&mut bus, table.offset);
    publish_m3_interrupts(&mut bus).map_err(RunError::Boot)?;
    crate::boot::tell_processor(&mut bus, &layouts, cpu).map_err(RunError::Boot)?;
    let machine = Started {
        cpu: M68kCpu::with_model(cpu),
        bus,
        service,
        table: table.offset,
        slot: slot.offset,
        key_waits: 0,
    };
    Ok((machine, layouts))
}

/// A program from a host file, which is the only one the root process has.
fn start(
    file: &[u8],
    kind: Kind,
    font: FontSource,
    drives: Vec<Option<Drive>>,
    memory: GuestMemory,
    hardware: Hardware,
) -> Result<Started, RunError> {
    let (mut machine, layouts) = power_on(font, drives, memory, hardware)?;
    let bus = &mut machine.bus;
    let (base, limit) = (GuestAddr(LOAD_AT), GuestAddr(memory.bytes()));
    let loaded = load(bus, file, kind, base, limit).map_err(RunError::Load)?;
    place_root(bus, &layouts, true).map_err(RunError::Boot)?;
    bus.write_byte(GuestAddr(CMDLINE_AT), 0).ok();
    // Nothing is in it, and there is room, as much as M0 gives.
    bus.write_long(GuestAddr(ENV_AT), ENV_SIZE).ok();
    bus.write_byte(GuestAddr(ENV_AT + 4), 0).ok();
    let regs = publish_entry(
        bus,
        &layouts,
        GuestAddr(LOAD_AT - 0x100),
        loaded,
        StartArgs {
            cmdline: GuestAddr(CMDLINE_AT),
            env: GuestAddr(ENV_AT),
            stack: GuestAddr(ENTRY_STACK),
        },
    )
    .map_err(RunError::Entry)?;

    let cpu = &mut machine.cpu;
    cpu.set_sr(0x2700);
    cpu.set_a(7, ENTRY_SSP);
    cpu.set_sr(regs.sr);
    cpu.set_d(0, regs.d0);
    cpu.set_a(0, regs.a0);
    cpu.set_a(1, regs.a1);
    cpu.set_a(2, regs.a2);
    cpu.set_a(3, regs.a3);
    cpu.set_a(4, regs.a4);
    cpu.set_a(7, regs.a7);
    cpu.set_pc(regs.pc);

    Ok(machine)
}

/// The chain at the start: the root block holds everything below the
/// program, and the program's block holds the rest of memory, as Human68k
/// gives it. crt0 makes it smaller with `_SETBLOCK`. Without a program, the
/// root process runs and the rest is free.
fn place_root(bus: &mut RamBus, layouts: &Layouts, program: bool) -> Result<(), AccessError> {
    let memory = Memory::new(layouts)?;
    let top = read_u32(bus, GuestAddr(0), layouts.oswork.get("memory_end")?)?;
    let root = read_u32(bus, GuestAddr(0), layouts.oswork.get("root_psp")?)?;
    let (at, has_program) = (LOAD_AT - 0x100, program);
    let blocks = [
        Block {
            at: root,
            prev: 0,
            owner: 0,
            end: at,
            next: if has_program { at } else { 0 },
        },
        Block {
            at,
            prev: root,
            owner: root,
            end: top,
            next: 0,
        },
    ];
    for block in blocks.into_iter().take(1 + usize::from(has_program)) {
        memory
            .write_header(bus, block)
            .map_err(|_| AccessError::Range)?;
    }
    let current = if has_program { at } else { root };
    memory
        .set_current(bus, current)
        .map_err(|_| AccessError::Range)?;
    let blank = Dos::new(layouts, Vec::new())?;
    for at in [root, current] {
        blank.own_ends(bus, at)?;
    }
    // Where a program goes on that has a handler for its own end.
    write_u32(
        bus,
        GuestAddr(current),
        layouts.psp.get("parent_usp")?,
        ENTRY_STACK,
    )?;
    write_u32(
        bus,
        GuestAddr(current),
        layouts.psp.get("parent_ssp")?,
        ENTRY_SSP,
    )?;
    let last = layouts.oswork.get("last_exec_psp")?;
    write_u32(bus, GuestAddr(0), last, current)
}

enum M3Step {
    Continue,
    /// A call was answered.
    Answered,
    /// A call waits. Some virtual time has passed, and the guest is on the
    /// call again or in an interrupt routine.
    Waiting,
    Exited(i32),
    Failed(RunError),
}

fn m3_secondary(model: CpuModel, function: u32) -> Option<u32> {
    let function = function & 0xFF;
    Some(m3_routine(model, function))
}

/// What a vector of the table at `$400` holds at the start. A call that is
/// not there has its number on top, as in the ROM's table: programs look for
/// drivers that way.
fn m3_routine(model: CpuModel, function: u32) -> u32 {
    if xnr_abi::iocs_call_on(model, function) {
        M3_ROUTINES + function * 0x10
    } else {
        function << 24 | NO_CALL
    }
}

fn m3_target(cpu: &M68kCpu, table: u32, slot: u32) -> M1Target {
    M1Target {
        entry: Some(M3_IOCS_ENTRY),
        table,
        fn_slot: slot,
        secondary: m3_secondary(cpu.model(), cpu.regs().d[0]),
    }
}

fn publish_m3_iocs(bus: &mut RamBus, table: u32) {
    for (at, word) in (DEVICES_AT..)
        .step_by(2)
        .zip(DEVICE_NUL.iter().chain(&[0x4E75]))
    {
        bus.write_word(GuestAddr(at), *word).unwrap();
    }
    bus.write_long(GuestAddr(47 * 4), M3_IOCS_ENTRY).unwrap();
    for function in 0..=0xFF {
        let address = m3_routine(bus.cpu_model(), function);
        bus.write_long(GuestAddr(table + function * 4), address)
            .unwrap();
    }
    // moveq #-1,d0 / rts, for a program that goes there by itself.
    bus.write_long(GuestAddr(NO_CALL), 0x70FF_4E75).unwrap();
    for (index, word) in M3_DISPATCHER.iter().enumerate() {
        bus.write_word(GuestAddr(M3_IOCS_ENTRY + index as u32 * 2), *word)
            .unwrap();
    }
}

/// The vectors, and the devices M3 handles with the rates the ROM sets. Other
/// interrupt sources stay off until the guest turns them on.
///
/// As in the ROM, a vector that is free has its own number on top of an
/// address that can be read. Programs tell by it, and look for the name of a
/// resident driver in front of the address.
fn publish_m3_interrupts(bus: &mut RamBus) -> Result<(), AccessError> {
    let mut rom = vec![0; 0x100];
    for place in M3_INTERRUPTS.iter().map(|(at, _)| *at).chain([M3_FLINE]) {
        let at = (place - OWN_ROM) as usize;
        rom[at..at + 4].copy_from_slice(&RETURN.to_be_bytes());
    }
    let own = [
        (mouse::OWN_ROUTINE, 0x4E71),
        (mouse::OWN_ROUTINE + 2, 0x4E75),
    ];
    let call = (MOUSE_CALL..).step_by(2).zip(MOUSE_CALL_WORDS);
    for (place, word) in hook::RETURNS.into_iter().chain(own).chain(call) {
        let at = (place - OWN_ROM) as usize;
        rom[at..at + 2].copy_from_slice(&word.to_be_bytes());
    }
    // An `RTS` for each function, and nothing between them.
    let routines = [&[0x4E, 0x75][..], &[0; 14]].concat().repeat(0x100);
    for (at, bytes) in [
        (OWN_ROM, rom),
        (M3_ROUTINES, routines),
        (ROM_END, vec![0; 0x100]),
    ] {
        bus.install_own_rom(at, bytes)
            .map_err(|_| AccessError::Range)?;
    }
    let nothing = M3_INTERRUPTS[0].0;
    let place = |source| {
        M3_INTERRUPTS
            .iter()
            .find(|(_, of)| *of == Some(source))
            .map_or(nothing, |(at, _)| *at)
    };
    let mut put = |at: u32, value: u32| {
        bus.write_long(GuestAddr(at), value)
            .map_err(|_| AccessError::Range)
    };
    for vector in 0..=0xFF {
        let handler = match vector {
            11 => M3_FLINE,
            47 => M3_IOCS_ENTRY,
            0x45 => place(Interrupt::Timer),
            0x4C => place(Interrupt::Keyboard),
            0x54 => place(Interrupt::Mouse),
            0x68 | 0x69 => place(Interrupt::Memory),
            0x6A | 0x6B => place(Interrupt::Samples),
            // The ROM or the OS has a routine there, and M3 does without.
            0x08 | 0x1F | 0x2A..=0x2E | 0x40..=0x62 if !sound::FREE.contains(&vector) => nothing,
            _ => vector << 24 | nothing,
        };
        put(vector * 4, handler)?;
    }
    // The receiver and its errors; timer C and two of the switches.
    const GROUP_A: u8 = 0x18;
    const GROUP_B: u8 = 0x26;
    for (register, value) in [
        (0x03, 0x06),
        (0x07, GROUP_A),
        (0x09, GROUP_B),
        (0x13, GROUP_A),
        (0x15, GROUP_B),
        (0x19, 0x08),
        (0x1B, 0x01),
        (0x17, 0x40),
        (0x23, 200),
        (0x1D, 0x70),
    ] {
        bus.write_byte(GuestAddr(0x00E8_8000 + register), value)
            .map_err(|_| AccessError::Range)?;
    }
    bus.set_interrupt_delivery(true);
    Ok(())
}

/// Let time pass for a call that waits. An interrupt is taken with the call as
/// the place to return to.
/// How a call that waits lets time pass.
#[derive(Debug, Clone, Copy)]
struct Wait {
    cycles: u64,
    take_interrupt: bool,
}

const PLAIN_WAIT: Wait = Wait {
    cycles: WAIT_CYCLES,
    take_interrupt: true,
};

fn wait(cpu: &mut M68kCpu, bus: &mut RamBus, wait: Wait) -> M3Step {
    bus.advance_mfp(wait.cycles as i32);
    if !wait.take_interrupt {
        return M3Step::Waiting;
    }
    let mask = (cpu.regs().sr >> 8) as u8 & 7;
    if bus.pending_interrupt().is_some_and(|level| level > mask) {
        cpu.step(bus);
    }
    M3Step::Waiting
}

fn step_m3<S: Watched>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
    (table, slot): (u32, u32),
    patience: Wait,
) -> M3Step {
    if service.owes() {
        let owed = service.pay((cpu.pc().0, cpu.a(7)), patience.cycles);
        if owed != 0 {
            let part = Wait {
                cycles: owed,
                ..patience
            };
            wait(cpu, bus, part);
            return M3Step::Continue;
        }
    }
    let pc = cpu.pc().0 & 0x00FF_FFFF;
    // Nearly every instruction is the guest's own, and needs none of this.
    if !own_place(pc) {
        return step_guest(cpu, bus, service, (table, slot), patience, false);
    }
    if let Some((_, Some(source))) = M3_INTERRUPTS.iter().find(|(at, _)| *at == pc) {
        let guest_takes = service.interrupt(bus, *source);
        // Past the `NOP`, so that the work is not done twice.
        cpu.set_pc(GuestAddr(if guest_takes { MOUSE_CALL } else { pc + 2 }));
        return call_traps(cpu, bus, service, M3Step::Continue);
    }
    if pc == mouse::OWN_ROUTINE {
        service.mouse_packet(bus, cpu.a(1));
        cpu.set_pc(GuestAddr(pc + 2));
        return M3Step::Continue;
    }
    if pc == hook::KEY_RETURN {
        return match hook::leave_trap(cpu, bus, service) {
            Some(()) => M3Step::Continue,
            None => M3Step::Failed(RunError::Broken {
                pc,
                reason: "no memory at the stack of a routine that a key called",
            }),
        };
    }
    if hook::is_routine(pc) {
        let place = (pc, cpu.a(7));
        let asked = watch::by_dos_routine(cpu, bus, service);
        return match hook::arrive(cpu, bus, service) {
            Some((step, opcode)) => {
                let call = GatewayCall::Dos { opcode };
                let made = Made { call, place, asked };
                end_call(cpu, bus, service, patience, made, step)
            }
            None => {
                let reason = "a hook of a DOS call went on with a stack or a call it cannot";
                watch::told(cpu, bus, service, asked, Answer::Broken(reason));
                M3Step::Failed(RunError::Broken { pc, reason })
            }
        };
    }
    if pc == hook::HOOK_RETURN {
        hook::count_out(bus);
        // Past the `NOP`, as for an interrupt.
        cpu.set_pc(GuestAddr(pc + 2));
        return M3Step::Continue;
    }
    // The call goes on from the frame, past the hook that passed it here.
    let chained = pc == M3_FLINE && end_exception(cpu, bus);
    let asked = watch::by_iocs_routine(cpu, bus, service, (M3_IOCS_ENTRY, M3_CALLED));
    match arrive_m1(cpu, bus, service, m3_target(cpu, table, slot)) {
        M1Arrival::Returned => {
            service.charge(GatewayCall::Iocs, (cpu.pc().0, cpu.a(7)));
            watch::told(cpu, bus, service, asked, Answer::Done);
            return call_traps(cpu, bus, service, M3Step::Answered);
        }
        M1Arrival::Blocked => {
            watch::told(cpu, bus, service, asked, Answer::Waits);
            return wait(cpu, bus, patience);
        }
        M1Arrival::Exited { code } => {
            watch::told(cpu, bus, service, asked, Answer::Ended(code));
            return M3Step::Exited(code);
        }
        // What stands there gives -1 to the guest.
        M1Arrival::Continue if pc == NO_CALL => {
            let reason = "XNR does not do this call; it gives -1, as the ROM does";
            watch::told(cpu, bus, service, asked, Answer::Unsupported(reason));
        }
        M1Arrival::Continue => {}
    }
    step_guest(cpu, bus, service, (table, slot), patience, chained)
}

/// Whether XNR put something at this address that the host acts on: the
/// dispatcher, the routines of IOCS and DOS, or a place for an interrupt.
fn own_place(pc: u32) -> bool {
    (M3_IOCS_ENTRY..ARROW_AT).contains(&pc) || pc >= OWN_ROM || hook::is_routine(pc)
}

/// One instruction, and the call it makes.
fn step_guest<S: Watched>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
    (table, slot): (u32, u32),
    patience: Wait,
    chained: bool,
) -> M3Step {
    match cpu.step(bus) {
        RunExit::Stepped { .. } => {
            // These are taken inside the step. A zero vector has already
            // sent the core to address 0; stop with the instruction that
            // caused it. A planted handler is already entered.
            if let Some(vector) = cpu.poll_exception_vector() {
                const TAKEN: [u32; 6] = [2, 3, 5, 6, 7, 8];
                if TAKEN.contains(&vector) && !guest_handler(bus, vector) {
                    return M3Step::Failed(RunError::Fault {
                        pc: cpu.previous_pc(),
                        kind: FaultKind::Vector(u8::try_from(vector).unwrap_or(0)),
                    });
                }
            }
            M3Step::Continue
        }
        RunExit::Gateway(call) => {
            let asked = watch::by_word(cpu, bus, service, call);
            if fline_call(call) && !chained && guest_handler(bus, 11) {
                cpu.take_fline_exception(bus);
                watch::told(cpu, bus, service, asked, Answer::Guest);
                return M3Step::Continue;
            }
            if m1_guest_owns(bus, cpu, call, m3_target(cpu, table, slot)) {
                cpu.take_trap(bus, 15);
                watch::told(cpu, bus, service, asked, Answer::Guest);
                return M3Step::Continue;
            }
            if let GatewayCall::Fline { opcode } = call {
                return M3Step::Failed(RunError::Fault {
                    pc: cpu.previous_pc(),
                    kind: FaultKind::Fline(opcode),
                });
            }
            if let GatewayCall::Dos { opcode } = call {
                if let Some(routine) = hook::hooked(bus, opcode) {
                    let entered = hook::enter(cpu, bus, opcode, routine).is_some();
                    let reason = "no memory at the supervisor stack for a hook of DOS";
                    let answer = if entered {
                        Answer::Guest
                    } else {
                        Answer::Broken(reason)
                    };
                    watch::told(cpu, bus, service, asked, answer);
                    if entered {
                        return M3Step::Continue;
                    }
                    let pc = cpu.pc().0;
                    return M3Step::Failed(RunError::Broken { pc, reason });
                }
            }
            let place = (cpu.pc().0, cpu.a(7));
            let step = handle(cpu, bus, call, service);
            let made = Made { call, place, asked };
            end_call(cpu, bus, service, patience, made, step)
        }
        RunExit::Trap { number } => {
            // Those of the keys do nothing until a program has a routine.
            if (11..=13).contains(&number) || guest_handler(bus, 32 + u32::from(number)) {
                cpu.take_trap(bus, number);
                M3Step::Continue
            } else {
                M3Step::Failed(RunError::Fault {
                    pc: cpu.previous_pc(),
                    kind: FaultKind::Trap(number),
                })
            }
        }
        RunExit::Aline { opcode } => {
            if guest_handler(bus, 10) {
                cpu.take_aline_exception(bus);
                M3Step::Continue
            } else {
                M3Step::Failed(RunError::Fault {
                    pc: cpu.previous_pc(),
                    kind: FaultKind::Aline(opcode),
                })
            }
        }
        RunExit::Illegal { opcode } => {
            if guest_handler(bus, 4) {
                cpu.take_illegal_exception(bus);
                M3Step::Continue
            } else {
                M3Step::Failed(RunError::Fault {
                    pc: cpu.previous_pc(),
                    kind: FaultKind::Illegal(opcode),
                })
            }
        }
        RunExit::Breakpoint { number } => M3Step::Failed(RunError::Fault {
            pc: cpu.previous_pc(),
            kind: FaultKind::Breakpoint(number),
        }),
        RunExit::Stopped => M3Step::Failed(RunError::Fault {
            pc: cpu.previous_pc(),
            kind: FaultKind::Stop,
        }),
    }
}

/// Let the guest's routine run that a key calls (`hook::enter_trap`).
fn call_traps<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
    then: M3Step,
) -> M3Step {
    let Some(trap) = service.take_trap() else {
        return then;
    };
    match hook::enter_trap(cpu, bus, trap) {
        Some(()) => then,
        None => M3Step::Failed(RunError::Broken {
            pc: cpu.pc().0,
            reason: "no memory at the supervisor stack for a routine that a key calls",
        }),
    }
}

struct Made {
    call: GatewayCall,
    /// Where it was made and its stack.
    place: (u32, u32),
    /// For who watches.
    asked: Option<Box<Asked>>,
}

/// What a call has come to.
fn end_call<S: Watched>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
    patience: Wait,
    Made { call, place, asked }: Made,
    step: GatewayStep,
) -> M3Step {
    if let GatewayCall::Dos { opcode } = call {
        let waits = (step == GatewayStep::Blocked).then_some(opcode as u8);
        service.dos_waits(bus, place, waits);
    }
    match step {
        GatewayStep::Returned { .. } => {
            service.charge(call, (cpu.pc().0, cpu.a(7)));
            watch::told(cpu, bus, service, asked, Answer::Done);
            call_traps(cpu, bus, service, M3Step::Answered)
        }
        GatewayStep::Blocked => {
            watch::told(cpu, bus, service, asked, Answer::Waits);
            wait(cpu, bus, patience)
        }
        GatewayStep::Exited { code } => {
            watch::told(cpu, bus, service, asked, Answer::Ended(code));
            M3Step::Exited(code)
        }
        GatewayStep::Unsupported => {
            if let Some(reason) = service.take_stop() {
                watch::told(cpu, bus, service, asked, Answer::Broken(reason));
                M3Step::Failed(RunError::Broken {
                    pc: cpu.pc().0,
                    reason,
                })
            } else if answer_crt0(cpu, bus, call) {
                watch::told(cpu, bus, service, asked, Answer::Done);
                M3Step::Continue
            } else {
                let reason = watch::why_not(call, cpu.regs().d[0]);
                watch::told(cpu, bus, service, asked, Answer::Unsupported(reason));
                M3Step::Failed(RunError::Unsupported {
                    pc: cpu.pc().0,
                    detail: cpu.regs().d[0],
                    opcode: match call {
                        GatewayCall::Iocs => TRAP_15,
                        GatewayCall::Dos { opcode }
                        | GatewayCall::Fe { opcode }
                        | GatewayCall::Fline { opcode } => opcode,
                    },
                })
            }
        }
        GatewayStep::CpuException { .. } => {
            let pc = cpu.previous_pc();
            let opcode = bus.read_word(GuestAddr(pc)).unwrap_or(0);
            M3Step::Failed(RunError::Fault {
                pc,
                kind: FaultKind::Fline(opcode),
            })
        }
    }
}

fn guest_handler(bus: &mut RamBus, vector: u32) -> bool {
    let there = bus.read_long(GuestAddr(vector * 4)).unwrap_or(0) & 0x00FF_FFFF;
    ![0, M3_INTERRUPTS[0].0, M3_FLINE].contains(&there)
}

/// Return from an exception, as `RTE` does.
fn end_exception(cpu: &mut M68kCpu, bus: &mut RamBus) -> bool {
    let sp = cpu.regs().a[7];
    let Some((sr, pc, above)) = cpu.pop_frame(bus, sp) else {
        return false;
    };
    cpu.set_a(7, above);
    cpu.set_sr(sr);
    cpu.set_pc(GuestAddr(pc));
    true
}

fn fline_call(call: GatewayCall) -> bool {
    matches!(
        call,
        GatewayCall::Dos { .. } | GatewayCall::Fe { .. } | GatewayCall::Fline { .. }
    )
}

fn answer_crt0(cpu: &mut M68kCpu, bus: &mut RamBus, call: GatewayCall) -> bool {
    match call {
        GatewayCall::Iocs => match cpu.regs().d[0] & 0xFF {
            0x82 => {
                let byte = bus.read_byte(GuestAddr(cpu.regs().a[1])).unwrap_or(0);
                cpu.set_d(0, u32::from(byte));
                true
            }
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod measure;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{blank_disk, blank_hard_disk};
    use crate::{compare, DiskImage, HostFolder, Observation, TimePolicy};
    use std::cell::Cell;
    use xnr_iocs::read_ank;

    thread_local! {
        /// The processor that the machines of a test have. Each test has a
        /// thread of its own.
        static CPU: Cell<CpuModel> = const { Cell::new(CpuModel::Mc68000) };
    }

    fn test_cpu() -> Hardware {
        CPU.with(Cell::get).into()
    }

    /// Run `test` with machines that have this processor.
    fn on_cpu(model: CpuModel, test: impl FnOnce()) {
        CPU.with(|cpu| cpu.set(model));
        test();
        CPU.with(|cpu| cpu.set(CpuModel::Mc68000));
    }

    #[test]
    fn hello_x_prints_hello_and_exits_zero() {
        let file = include_bytes!("../../../tests/guest/hello/hello.x");
        let out = run_x(file, FontSource::Minimal).expect("hello.x");
        assert_eq!(out.stdout, b"hello\r\n");
        assert_eq!(out.exit_code, 0);
        for (col, code) in b"hello".iter().enumerate() {
            assert_eq!(
                &read_ank(&out.tvram, col as u16, 0, 0)[..],
                xnr_iocs::glyph(*code)
            );
            assert_eq!(
                &read_ank(&out.tvram, col as u16, 0, 0x2_0000)[..],
                xnr_iocs::glyph(*code)
            );
            assert_eq!(read_ank(&out.tvram, col as u16, 0, 0x4_0000), [0; 16]);
        }
        let cells = xnr_iocs::cells_from_stdout(&out.tvram, &out.stdout);
        let m3 = Observation {
            stdout: out.stdout.clone(),
            exit_code: out.exit_code,
            cells: Some(cells.clone()),
        };
        let m0_console = Observation {
            stdout: b"hello\r\n".to_vec(),
            exit_code: 0,
            cells: None,
        };
        let redirected = compare(&m0_console, &m3);
        assert!(redirected.stdout_equal);
        assert!(redirected.exit_equal);
        assert!(!redirected.same());
    }

    /// A same-font capture stores the installed 8×16 bytes, not the authored table.
    #[test]
    fn hello_cells_match_the_font_that_was_installed() {
        let file = include_bytes!("../../../tests/guest/hello/hello.x");
        let mut image = vec![0xFFu8; xnr_iocs::CGROM_BYTES as usize];
        for (index, code) in b"hello".iter().enumerate() {
            let mut glyph = [0u8; 16];
            glyph[0] = *code;
            glyph[1] = 0x5A;
            glyph[index + 2] = 0xA5;
            let at = 0x3_A800 + usize::from(*code) * 16;
            image[at..at + 16].copy_from_slice(&glyph);
        }
        let mut expected = Vec::new();
        for code in b"hello" {
            let glyph = &image[0x3_A800 + usize::from(*code) * 16..][..16];
            expected.extend_from_slice(glyph);
            expected.extend_from_slice(glyph);
            expected.extend_from_slice(&[0u8; 16]);
        }
        let out = run_x(file, FontSource::user(image)).expect("hello.x");
        let cells = xnr_iocs::cells_from_stdout(&out.tvram, &out.stdout);
        assert_eq!(cells, expected);
        let m0 = Observation {
            stdout: b"hello\r\n".to_vec(),
            exit_code: 0,
            cells: Some(expected),
        };
        let m3 = Observation {
            stdout: out.stdout,
            exit_code: out.exit_code,
            cells: Some(cells),
        };
        assert!(compare(&m0, &m3).same());
    }

    /// M0 stored these same file bytes at text row 28 (`reports/p1-diff.md`).
    #[test]
    fn hello_cells_match_the_user_cgrom_file() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keropi/cgrom.dat");
        let Ok(image) = std::fs::read(&path) else {
            eprintln!("keropi/cgrom.dat is absent; same-font hello cells were not compared");
            return;
        };
        assert_eq!(image.len() as u64, xnr_iocs::CGROM_BYTES);
        let file = include_bytes!("../../../tests/guest/hello/hello.x");
        let out = run_x(file, FontSource::user(image.clone())).expect("hello.x");
        let mut expected = Vec::new();
        for code in b"hello" {
            let glyph = &image[0x3_A800 + usize::from(*code) * 16..][..16];
            expected.extend_from_slice(glyph);
            expected.extend_from_slice(glyph);
            expected.extend_from_slice(&[0u8; 16]);
        }
        let cells = xnr_iocs::cells_from_stdout(&out.tvram, &out.stdout);
        assert_eq!(cells, expected);
        let m0 = crate::Observation {
            stdout: b"hello\r\n".to_vec(),
            exit_code: 0,
            cells: Some(expected),
        };
        let m3 = crate::Observation {
            stdout: out.stdout,
            exit_code: out.exit_code,
            cells: Some(cells),
        };
        assert!(crate::compare(&m0, &m3).same());
    }

    #[test]
    fn print_loop_and_empty_exit_zero() {
        let empty = include_bytes!("../../../tests/guest/print/empty.x");
        let sprint = include_bytes!("../../../tests/guest/print/sprint.x");
        let quiet = run_x(empty, FontSource::Minimal).expect("empty.x");
        let busy = run_x(sprint, FontSource::Minimal).expect("sprint.x");
        assert_eq!(quiet.exit_code, 0);
        assert_eq!(quiet.stdout, b"");
        assert_eq!(busy.exit_code, 0);
        assert_eq!(busy.stdout, b"x\r\n".repeat(16));
        assert_eq!(quiet.steps, 2);
        assert_eq!(busy.steps, 99);
    }

    #[test]
    fn guest_exception_handlers_run_through_run_x() {
        let file = include_bytes!("../../../tests/guest/except/vectors.x");
        let out = run_x(file, FontSource::Minimal).expect("vectors.x");
        assert_eq!(out.exit_code, 5, "steps {}", out.steps);
    }

    #[test]
    fn a_missing_handler_names_the_fault_and_its_instruction() {
        let cases: &[(&[u8], u32, FaultKind)] = &[
            (
                include_bytes!("../../../tests/guest/except/priv.x"),
                0x2_0000,
                FaultKind::Vector(8),
            ),
            (
                include_bytes!("../../../tests/guest/except/addr.x"),
                0x2_0000,
                FaultKind::Vector(3),
            ),
            (
                include_bytes!("../../../tests/guest/except/bus.x"),
                0x2_0000,
                FaultKind::Vector(2),
            ),
            (
                include_bytes!("../../../tests/guest/except/div0.x"),
                0x2_0000,
                FaultKind::Vector(5),
            ),
            (
                include_bytes!("../../../tests/guest/except/chk.x"),
                0x2_0000,
                FaultKind::Vector(6),
            ),
            (
                include_bytes!("../../../tests/guest/except/trapv.x"),
                0x2_0004,
                FaultKind::Vector(7),
            ),
        ];
        for (file, pc, kind) in cases {
            assert_eq!(
                run_x(file, FontSource::Minimal).expect_err("handler is absent"),
                RunError::Fault {
                    pc: *pc,
                    kind: *kind
                }
            );
        }
    }

    #[test]
    fn a_trap_number_is_not_a_vector_or_a_stop() {
        let trap = |number: u8| RunError::Fault {
            pc: 0x2_0002,
            kind: FaultKind::Trap(number),
        };
        let trap0 = run_x(
            include_bytes!("../../../tests/guest/except/trap0.x"),
            FontSource::Minimal,
        )
        .expect_err("trap 0");
        let trap2 = run_x(
            include_bytes!("../../../tests/guest/except/trap2.x"),
            FontSource::Minimal,
        )
        .expect_err("trap 2");
        let trap8 = run_x(
            include_bytes!("../../../tests/guest/except/trap8.x"),
            FontSource::Minimal,
        )
        .expect_err("trap 8");
        let stop = run_x(
            include_bytes!("../../../tests/guest/except/stop.x"),
            FontSource::Minimal,
        )
        .expect_err("stop");
        let bus = run_x(
            include_bytes!("../../../tests/guest/except/bus.x"),
            FontSource::Minimal,
        )
        .expect_err("bus");
        let privilege = run_x(
            include_bytes!("../../../tests/guest/except/priv.x"),
            FontSource::Minimal,
        )
        .expect_err("privilege");
        assert_eq!(trap0, trap(0));
        assert_eq!(trap2, trap(2));
        assert_eq!(trap8, trap(8));
        assert_eq!(
            stop,
            RunError::Fault {
                pc: 0x2_000A,
                kind: FaultKind::Stop,
            }
        );
        assert_ne!(trap0, stop);
        assert_ne!(trap2, bus);
        assert_ne!(trap8, privilege);
    }

    #[test]
    fn a_surfaced_fault_names_its_instruction() {
        let cases: &[(&[u8], FaultKind)] = &[
            (
                include_bytes!("../../../tests/guest/except/aline.x"),
                FaultKind::Aline(0xA123),
            ),
            (
                include_bytes!("../../../tests/guest/except/illegal.x"),
                FaultKind::Illegal(0x4AFC),
            ),
            (
                include_bytes!("../../../tests/guest/except/fline.x"),
                FaultKind::Fline(0xF123),
            ),
        ];
        for (file, kind) in cases {
            assert_eq!(
                run_x(file, FontSource::Minimal).expect_err("handler is absent"),
                RunError::Fault {
                    pc: 0x2_0002,
                    kind: *kind
                }
            );
        }
    }

    #[test]
    fn a_privilege_handler_still_returns_through_run_x() {
        let file = include_bytes!("../../../tests/guest/except/priv_go.x");
        let out = run_x(file, FontSource::Minimal).expect("priv_go.x");
        assert_eq!(out.exit_code, 9);
    }

    #[test]
    fn an_unreplaced_fe_call_still_returns_through_run_x() {
        let file = include_bytes!("../../../tests/guest/except/fe_hle.x");
        let out = run_x(file, FontSource::Minimal).expect("fe_hle.x");
        assert_eq!(out.exit_code, 6);
    }

    #[test]
    fn the_double_fe_calls_return_through_run_x() {
        let file = include_bytes!("../../../tests/guest/except/fe_double.x");
        let out = run_x(file, FontSource::Minimal).expect("fe_double.x");
        assert_eq!(out.exit_code, 7);
    }

    struct Stamp;

    impl Watched for Stamp {}

    impl xnr_abi::Service for Stamp {
        fn serve(
            &mut self,
            cpu: &mut M68kCpu,
            _bus: &mut RamBus,
            _entry: &xnr_abi::Entry,
        ) -> Option<xnr_abi::ServiceOutcome> {
            cpu.set_d(0, 0x42);
            Some(xnr_abi::ServiceOutcome::Return { cost: 0 })
        }
    }

    fn trap_machine() -> (M68kCpu, RamBus) {
        let mut bus = RamBus::xvi();
        bus.set_interrupt_delivery(false);
        publish_m3_iocs(&mut bus, 0x400);
        publish_m3_interrupts(&mut bus).unwrap();
        bus.write_word(GuestAddr(0x2000), 0x4E4F).unwrap();
        bus.write_word(GuestAddr(0x2002), 0x4E71).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x8000);
        cpu.set_d(0, 0x20);
        cpu.set_pc(GuestAddr(0x2000));
        (cpu, bus)
    }

    #[test]
    fn m3_keeps_an_unreplaced_iocs_call_on_the_service() {
        let (mut cpu, mut bus) = trap_machine();
        let mut service = Stamp;
        step_m3(
            &mut cpu,
            &mut bus,
            &mut service,
            (0x400, 0x0A0E),
            PLAIN_WAIT,
        );
        assert_eq!(cpu.pc().0, 0x2002);
        assert_eq!(cpu.regs().d[0], 0x42);
        assert_eq!(cpu.regs().a[7], 0x8000);
    }

    #[test]
    fn m3_trap_and_secondary_chains_return_to_the_old_entry() {
        let (mut cpu, mut bus) = trap_machine();
        bus.write_long(GuestAddr(47 * 4), 0x5000).unwrap();
        let hook = [
            0x13u8, 0xFC, 0x00, 0x01, 0x00, 0x00, 0x51, 0x00, 0x4E, 0xF9, 0x00, 0x00, 0x10, 0x00,
        ];
        for (index, byte) in hook.iter().enumerate() {
            bus.write_byte(GuestAddr(0x5000 + index as u32), *byte)
                .unwrap();
        }
        let mut service = Stamp;
        for _ in 0..8 {
            if cpu.pc().0 == 0x2002 {
                break;
            }
            step_m3(
                &mut cpu,
                &mut bus,
                &mut service,
                (0x400, 0x0A0E),
                PLAIN_WAIT,
            );
        }
        assert_eq!(cpu.pc().0, 0x2002, "pc {:08X}", cpu.pc().0);
        assert_eq!(bus.read_byte(GuestAddr(0x5100)).unwrap(), 1);
        assert_eq!(cpu.regs().d[0], 0x42);
        assert_eq!(cpu.regs().a[7], 0x8000);

        let (mut cpu, mut bus) = trap_machine();
        bus.write_long(GuestAddr(0x480), 0x5000).unwrap();
        let hook = [
            0x13u8, 0xFC, 0x00, 0x01, 0x00, 0x00, 0x52, 0x00, 0x4E, 0xF9, 0x00, 0xFF, 0x22, 0x00,
        ];
        for (index, byte) in hook.iter().enumerate() {
            bus.write_byte(GuestAddr(0x5000 + index as u32), *byte)
                .unwrap();
        }
        let mut service = Stamp;
        for _ in 0..40 {
            if cpu.pc().0 == 0x2002 {
                break;
            }
            step_m3(
                &mut cpu,
                &mut bus,
                &mut service,
                (0x400, 0x0A0E),
                PLAIN_WAIT,
            );
        }
        assert_eq!(cpu.pc().0, 0x2002, "pc {:08X}", cpu.pc().0);
        assert_eq!(bus.read_byte(GuestAddr(0x5200)).unwrap(), 1);
        assert_eq!(cpu.regs().d[0], 0x42);
        assert_eq!(cpu.regs().a[7], 0x8000);
        assert_eq!(bus.read_word(GuestAddr(0x0A0E)).unwrap(), 0xFFFF);
    }

    /// Run `file` until it writes `marker` at `$FE0`.
    fn bus_at_marker(file: &[u8], cgrom: Vec<u8>, marker: &[u8; 4], events: &str) -> RamBus {
        started_to_marker(file, FontSource::user(cgrom), marker, events).bus
    }

    fn started_to_marker(file: &[u8], font: FontSource, marker: &[u8; 4], events: &str) -> Started {
        to_marker(start_x(file, font).unwrap(), marker, events)
    }

    fn to_marker(mut on: Started, marker: &[u8; 4], events: &str) -> Started {
        // The guest asks for a line of `events` by its number at `$FEC`.
        let events = crate::input::parse_events(events).unwrap();
        let mut asked = 0;
        for step in 0..400_000_000u64 {
            let done = step_m3(
                &mut on.cpu,
                &mut on.bus,
                &mut on.service,
                (on.table, on.slot),
                PLAIN_WAIT,
            );
            assert!(
                matches!(done, M3Step::Continue | M3Step::Answered | M3Step::Waiting),
                "stopped at {:08X}",
                on.cpu.pc().0
            );
            if step % 1_000 == 0 {
                let request = on.bus.read_long(GuestAddr(0xFEC)).unwrap() as usize;
                while asked < request.min(events.len()) {
                    events[asked].act(&mut on.bus);
                    asked += 1;
                }
            }
            if step % 1_000 == 0
                && on.bus.read_long(GuestAddr(0xFE0)).unwrap() == u32::from_be_bytes(*marker)
            {
                return on;
            }
        }
        panic!("no marker, pc {:08X}", on.cpu.pc().0);
    }

    /// The calls that SX-WINDOW needs: the alarm, the routine for what the mouse
    /// sends, `_GET_FCB_ADR` and `_KNJCTRL`. The tables are the oracle's, without
    /// a Japanese input program.
    #[test]
    fn the_calls_of_the_window_system_match_the_oracle() {
        for (file, marker, events, oracle) in [
            (
                &include_bytes!("../../../tests/guest/sx/calls1.x")[..],
                b"SXW1",
                "",
                "64f473395c582f9bac8c4cc5a777520fbc0d5feef89d092c1d9b934de035dff9",
            ),
            (
                &include_bytes!("../../../tests/guest/sx/calls2.x")[..],
                b"SXW2",
                include_str!("../../../tests/guest/sx/mouse.txt"),
                "adc9da431f9d5376fce0cb87576a00f533aa79be31e715c3865fa45578f487f7",
            ),
            (
                &include_bytes!("../../../tests/guest/sx/calls3.x")[..],
                b"SXW3",
                "",
                "1f2efefef75cf17ea7078d6525244564dbed36ef4a85f3d8449a3785e033b5d3",
            ),
            (
                &include_bytes!("../../../tests/guest/sx/calls4.x")[..],
                b"SXW4",
                include_str!("../../../tests/guest/sx/held.txt"),
                "581355c07363dcb60312575cfe9a0b9594cc534b220f552d0e774cb63255f75d",
            ),
            (
                &include_bytes!("../../../tests/guest/sx/calls5.x")[..],
                b"SXW5",
                "",
                "dd2d5a198f80551e3f8059411a1f9373e8b05048cfc66bf4687fd223bac6a0cc",
            ),
            (
                &include_bytes!("../../../tests/guest/sx/calls6.x")[..],
                b"SXW6",
                "",
                "78294de86e86f63e74b46475c80ba78d7ae0a63b2654489c90e6f25391660d22",
            ),
        ] {
            let name = std::str::from_utf8(marker).unwrap();
            let folder = scratch_folder(name);
            let drive = HostFolder::new(&folder, true).unwrap();
            let on = start(
                file,
                Kind::X,
                FontSource::Minimal,
                vec![Some(drive.into())],
                GuestMemory::default(),
                test_cpu(),
            )
            .unwrap();
            let mut on = to_marker(on, marker, events);
            let at = on.bus.read_long(GuestAddr(0xFE4)).unwrap();
            let size = on.bus.read_long(GuestAddr(0xFE8)).unwrap();
            let table: Vec<u8> = (at..at + size)
                .map(|at| on.bus.read_byte(GuestAddr(at)).unwrap())
                .collect();
            drop(on);
            std::fs::remove_dir_all(&folder).unwrap();
            if let Ok(dump) = std::env::var("XNR_DUMP_TVRAM") {
                std::fs::write(std::path::Path::new(&dump).join(name), &table).unwrap();
            }
            assert_eq!(xnr_iocs::sha256_hex(&table), oracle, "{name}");
        }
    }

    /// The hashes are the tables the oracle filled, with IOCS.X commented out
    /// (`tools/oracle/text_vram.py --table`).
    #[test]
    fn the_text_screen_matches_the_oracle() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keropi/cgrom.dat");
        let Ok(cgrom) = std::fs::read(path) else {
            eprintln!("skip: CGROM image is not present");
            return;
        };
        for (name, program, marker, oracle) in [
            (
                "console",
                &include_bytes!("../../../tests/guest/text/console.x")[..],
                b"CONS",
                "f10f99fbbd3e142b5da9bc027d3a651b040e59c821cf073f1ad2f07a13da0661",
            ),
            (
                "plain",
                &include_bytes!("../../../tests/guest/text/plain.x")[..],
                b"CONS",
                "ad9e29c4adf55bb1864e93b8ea43ff3a5ffbe0d9d7d083a2d0ef9c7a6415222c",
            ),
            (
                "mode",
                &include_bytes!("../../../tests/guest/text/mode.x")[..],
                b"MODE",
                "489958091debf8cd78fb431018a0dbc0884fd913cc789d069290cfb1e0474cd1",
            ),
            (
                "draw",
                &include_bytes!("../../../tests/guest/graphic/draw.x")[..],
                b"DRAW",
                // CRTC fast clear follows real hardware / XEiJ (even scroll X
                // truncation and 1024-dot dual-page clear); px68k differs only
                // on those fast-clear words.
                // Not the table of the oracle: at 15 kHz the CRTC clears the 240 or 480
                // rows that are shown, and the oracle 256 or 512 (`device-sources.md`).
                "6a76c938e91a75741b687330ad6603bce8c7c23350532387e928718df24a0487",
            ),
            (
                "input",
                &include_bytes!("../../../tests/guest/input/input.x")[..],
                b"INPT",
                "3fc9311ad601a70d13a7f0a15394a9b417b186a63d00f5ac249797156ba2a520",
            ),
        ] {
            let events = match name {
                "input" => include_str!("../../../tests/guest/input/events.txt"),
                _ => "",
            };
            let mut bus = bus_at_marker(program, cgrom.clone(), marker, events);
            let at = bus.read_long(GuestAddr(0xFE4)).unwrap() as usize;
            let length = bus.read_long(GuestAddr(0xFE8)).unwrap() as usize;
            if marker == b"INPT" {
                let at = bus.read_long(GuestAddr(0xFF0)).unwrap() as usize;
                let length = bus.read_long(GuestAddr(0xFF4)).unwrap() as usize;
                assert_eq!(bus.ram()[at..at + length], crate::input::CLOCK_READINGS);
            }
            let table = bus.ram()[at..at + length].to_vec();
            if let Ok(dir) = std::env::var("XNR_DUMP_TVRAM") {
                std::fs::write(format!("{dir}/{name}-m3.bin"), &table).unwrap();
            }
            assert_eq!(xnr_iocs::sha256_hex(&table), oracle, "{name}");
        }
    }

    #[test]
    fn a_waiting_guest_gets_its_keys_at_their_time() {
        let file = include_bytes!("../../../tests/guest/input/wait.x");
        let key = |at: u64, code| (at * 10_000_000, InputEvent::Key(code));
        // h, i, RETURN. The last release comes after the guest has ended.
        let log = [
            key(1, 0x23),
            key(2, 0xA3),
            key(2, 0x18),
            key(3, 0x98),
            key(60, 0x1D),
            key(61, 0x9D),
        ];
        let out = run_x_with_input(file, FontSource::default(), &log).unwrap();
        assert_eq!(out.stdout, b"hi");
        assert_eq!(out.exit_code, 5);
        // A minute of waiting costs no instructions but the interrupts'.
        assert!(out.steps < 60_000, "{}", out.steps);

        let silent = run_x_with_input(file, FontSource::default(), &log[..3]);
        assert_eq!(silent, Err(RunError::NoInput));
    }

    /// Run `ref.x` with a font and compare every dot with the reference
    /// drawing. Returns the guest's table and the substitutes that were shown.
    fn check_against_the_reference(font: FontSource) -> (Vec<u8>, Vec<MissingFont>) {
        let program = include_bytes!("../../../tests/guest/font/ref.x");
        let script = include_bytes!("../../../tests/guest/font/ref.bin");
        let window = font_window(font.clone());
        let mut reference = crate::reference::Reference::new(&window.bytes);
        reference.run(script);

        let mut on = started_to_marker(program, font, b"FREF", "");
        let at = on.bus.read_long(GuestAddr(0xFE4)).unwrap() as usize;
        let length = on.bus.read_long(GuestAddr(0xFE8)).unwrap() as usize;
        let table = on.bus.ram()[at..at + length].to_vec();
        let results: Vec<u32> = table[..length - 32]
            .chunks(4)
            .map(|long| u32::from_be_bytes(long.try_into().unwrap()))
            .collect();
        for (index, pair) in results.iter().zip(&reference.results).enumerate() {
            assert_eq!(pair.0, pair.1, "result {index}");
        }
        assert_eq!(results.len(), reference.results.len());

        let tvram = on.bus.tvram_mut().unwrap().to_vec();
        for plane in 0..4 {
            for y in 0..1024 {
                for x in 0..1024 {
                    let byte = tvram[plane * 0x2_0000 + y * 128 + x / 8];
                    assert_eq!(
                        byte & (0x80 >> (x % 8)) != 0,
                        reference.text[plane][y * 1024 + x],
                        "plane {plane} x {x} y {y}"
                    );
                }
            }
        }
        // `ref.c` leaves the graphic VRAM as plain storage. Show it as mode 16 does.
        let mode = on.bus.read_word(GuestAddr(0xE8_0028)).unwrap();
        on.bus
            .write_word(GuestAddr(0xE8_0028), mode & !0x0800)
            .unwrap();
        for (index, color) in (0..).zip(&reference.graphic) {
            let dot = on.bus.read_word(GuestAddr(0xC0_0000 + index * 2)).unwrap();
            assert_eq!(
                dot,
                u16::from(*color),
                "x {} y {}",
                index % 1024,
                index / 1024
            );
        }
        (table, on.service.missing_font())
    }

    /// T-FONT-002. The hash of the results that do not depend on the font is
    /// the oracle's, with the CGROM in the oracle and the free fonts here.
    #[test]
    fn the_compatible_fonts_match_the_reference_drawing() {
        let (table, missing) = check_against_the_reference(FontSource::Compatible);
        let results = &table[..table.len() - 32];
        assert_eq!(xnr_iocs::sha256_hex(results), SAME_FOR_ALL_FONTS);
        assert_eq!(missing, []);
    }

    /// T-FONT-001. The smallest font shows its blocks, and says where.
    #[test]
    fn the_minimal_font_records_every_substitute_it_shows() {
        let (table, missing) = check_against_the_reference(FontSource::Minimal);
        let results = &table[..table.len() - 32];
        assert_eq!(xnr_iocs::sha256_hex(results), SAME_FOR_ALL_FONTS);
        assert!(missing
            .iter()
            .any(|shape| shape.code >= 0x8140 && shape.height == 16));
        assert!(missing
            .iter()
            .any(|shape| shape.code < 0x80 && shape.height == 24));
        // It has ASCII and katakana in 8 × 16.
        assert!(!missing
            .iter()
            .any(|shape| shape.code < 0x80 && shape.height == 16));
    }

    /// The reference drawing itself: with the CGROM it has to agree with M3,
    /// and M3 with the oracle.
    #[test]
    fn the_reference_drawing_matches_the_oracle_with_the_cgrom() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keropi/cgrom.dat");
        let Ok(cgrom) = std::fs::read(path) else {
            eprintln!("skip: CGROM image is not present");
            return;
        };
        let (table, _) = check_against_the_reference(FontSource::user(cgrom));
        let results = &table[..table.len() - 32];
        assert_eq!(xnr_iocs::sha256_hex(results), SAME_FOR_ALL_FONTS);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "14ccd4b1e50c31ba374d0faa0fd962dab2d6adb019917bf4a559512e65a93ae9"
        );
    }

    const SAME_FOR_ALL_FONTS: &str =
        "ec8e89439f52dc52b2a0b5086487938995d5fbabf9399040a59336d449ef2b37";

    /// Run a guest of the W3.1 to W3.3 review and return its longs, which it
    /// prints in hexadecimal.
    fn reviewed(file: &[u8], log: &[(u64, InputEvent)]) -> Vec<u32> {
        let out = run_x_with_input(file, FontSource::Minimal, log).unwrap();
        out.stdout
            .chunks(8)
            .map(|digits| u32::from_str_radix(std::str::from_utf8(digits).unwrap(), 16).unwrap())
            .collect()
    }

    #[test]
    fn a_wait_inside_a_wait_keeps_its_own_start() {
        let log = [
            (600_000, InputEvent::Key(0x22)),
            (1_200_000, InputEvent::Buttons(1)),
        ];
        let alone = reviewed(
            include_bytes!("../../../tests/guest/review/waitirq.x"),
            &log,
        );
        let nested = reviewed(
            include_bytes!("../../../tests/guest/review/waitnested.x"),
            &log,
        );
        // The right button is already up, so the call in the interrupt is over
        // at once. The call it interrupted does not notice.
        assert_eq!(nested[2], 1);
        assert_eq!(nested[0], alone[0]);
        // K, T and M for each key, timer and mouse interrupt, in the order M0
        // takes them.
        let order: Vec<u8> = alone[3..]
            .iter()
            .flat_map(|long| long.to_be_bytes())
            .collect();
        assert_eq!(
            order.trim_ascii_end(),
            b"TMMMTTMMMTTMMMTKTMMMTTMMMTTMMMTTMMM\0\0\0\0\0"
        );
    }

    #[test]
    fn a_window_inside_out_draws_nothing() {
        let results = reviewed(include_bytes!("../../../tests/guest/review/edges.x"), &[]);
        assert_eq!(
            results[..10],
            [
                0,
                0x0013_0006,
                0x0004_0015,
                0,
                0,
                4,
                0x0015_0013,
                0x0006_0000,
                0,
                0
            ]
        );
    }

    #[test]
    fn moving_on_goes_where_m0_goes() {
        use InputEvent::{Key, Move};
        let log = [
            (2_020_000, Move(19, 7)),
            (2_135_000, Move(24, -9)),
            (2_250_000, Move(-14, 15)),
            (5_000_000, Key(0x22)),
            (5_200_000, Key(0xA2)),
            (6_020_000, Move(-31, 20)),
            (6_135_000, Move(12, 11)),
            (6_250_000, Move(14, -18)),
            (9_000_000, Key(0x24)),
        ];
        let results = reviewed(include_bytes!("../../../tests/guest/review/motion.x"), &log);
        // Places in longs 2 and 5, as M0 had them with the same log.
        assert_eq!(results[2], 0x0103_00D7);
        assert_eq!(results[5], 0x00F0_0101);
    }

    /// A folder of its own for a test, empty, under the system's temporary one.
    fn scratch_folder(name: &str) -> std::path::PathBuf {
        // Tests run side by side, and some run the guest of another test.
        let thread = format!("{:?}", std::thread::current().id());
        let thread: String = thread.chars().filter(char::is_ascii_digit).collect();
        let place = format!("xnr-{name}-{}-{thread}", std::process::id());
        let path = std::env::temp_dir().join(place);
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    /// Run a file guest on a fresh writable folder until its marker. Gives
    /// its table and what it left in the folder.
    fn dos_table(file: &[u8], name: &str, marker: &[u8; 4]) -> (Vec<u8>, usize) {
        table_on(file, name, marker, 1, None, &[])
    }

    /// [`dos_table`] on one or more drives, A with the programs of a folder in
    /// `\BIN`. When a program waits, it is given the next of `keys`, round and
    /// round. Gives what is
    /// left on all drives.
    fn table_on(
        file: &[u8],
        name: &str,
        marker: &[u8; 4],
        drives: usize,
        programs: Option<&std::path::Path>,
        keys: &[u8],
    ) -> (Vec<u8>, usize) {
        table_with(
            FontSource::Minimal,
            file,
            name,
            marker,
            drives,
            programs,
            keys,
        )
    }

    fn table_with(
        font: FontSource,
        file: &[u8],
        name: &str,
        marker: &[u8; 4],
        drives: usize,
        programs: Option<&std::path::Path>,
        keys: &[u8],
    ) -> (Vec<u8>, usize) {
        let folders: Vec<_> = (0..drives)
            .map(|drive| scratch_folder(&format!("{name}-{drive}")))
            .collect();
        if let Some(programs) = programs {
            let bin = folders[0].join("BIN");
            std::fs::create_dir(&bin).unwrap();
            for program in std::fs::read_dir(programs).unwrap() {
                let program = program.unwrap();
                std::fs::copy(program.path(), bin.join(program.file_name())).unwrap();
            }
        }
        let open =
            |folder: &std::path::PathBuf| Some(HostFolder::new(folder, true).unwrap().into());
        let drives = folders.iter().map(open).collect();
        let table = table_from(font, file, name, marker, drives, keys);
        let count = |folder| std::fs::read_dir(folder).unwrap().count();
        let left = folders.iter().map(count).sum();
        for folder in &folders {
            std::fs::remove_dir_all(folder).unwrap();
        }
        (table, left)
    }

    /// Run a guest with a blank disk image as drive B, and give its table and
    /// the image it leaves.
    fn disk_table(file: &[u8], name: &str, marker: &[u8; 4]) -> (Vec<u8>, Vec<u8>) {
        let folder = scratch_folder(name);
        let path = folder.join("DISK.XDF");
        std::fs::write(&path, blank_disk()).unwrap();
        let a = HostFolder::new(&folder, true).unwrap();
        let b = DiskImage::new(&path, true).unwrap();
        let drives = vec![Some(a.into()), Some(b.into())];
        let table = table_from(FontSource::Minimal, file, name, marker, drives, &[]);
        let image = std::fs::read(&path).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        (table, image)
    }

    /// The table of a guest that has the three parts of a hard disk as A, B and
    /// C, and the parts as they are afterwards.
    fn hard_disk_table(
        scsi: bool,
        file: &[u8],
        name: &str,
        marker: &[u8; 4],
    ) -> (Vec<u8>, Vec<u8>) {
        let folder = scratch_folder(&format!("{name}{scsi}"));
        let path = folder.join("DISK.IMG");
        let sasi = blank_hard_disk(false, &[8000, 5000, 3000]);
        let (disk, first) = if scsi {
            // The same parts with what a SCSI disk has before them, where
            // places are in 1,024 bytes and not in 256.
            let mut disk = vec![0; 0x8000];
            disk[..8].copy_from_slice(b"X68SCSI1");
            disk[0x800..0x900].copy_from_slice(&sasi[0x400..0x500]);
            let mut start = 32_u32;
            for (entry, size) in [(0x810, 8000_u32), (0x820, 5000), (0x830, 3000)] {
                disk[entry + 8..entry + 12].copy_from_slice(&start.to_be_bytes());
                disk[entry + 12..entry + 16].copy_from_slice(&size.to_be_bytes());
                start += size;
            }
            disk.extend(&sasi[0x2100..]);
            (disk, 0x8000)
        } else {
            (sasi, 0x2100)
        };
        std::fs::write(&path, disk).unwrap();
        let drives = Drive::open_all(&path, true).unwrap();
        let drives = drives.into_iter().map(Some).collect();
        let table = table_from(FontSource::Minimal, file, name, marker, drives, &[]);
        let image = std::fs::read(&path).unwrap()[first..].to_vec();
        std::fs::remove_dir_all(&folder).unwrap();
        (table, image)
    }

    fn table_from(
        font: FontSource,
        file: &[u8],
        name: &str,
        marker: &[u8; 4],
        drives: Vec<Option<Drive>>,
        keys: &[u8],
    ) -> Vec<u8> {
        let on = start(
            file,
            Kind::X,
            font,
            drives,
            GuestMemory::default(),
            test_cpu(),
        )
        .unwrap();
        table_of(on, name, marker, keys)
    }

    /// For looking at guests that are not in the tree yet: `XNR_GUEST` names the
    /// files, and `XNR_DUMP_TVRAM` where the tables go. The marker is whatever a
    /// guest leaves.
    #[test]
    #[ignore = "for work by hand"]
    fn guests_by_hand() {
        for path in std::env::var("XNR_GUEST").unwrap().split(';') {
            let file = std::fs::read(path).unwrap();
            let name = std::path::Path::new(path).file_stem().unwrap();
            let name = name.to_str().unwrap().to_owned();
            let marker = std::env::var("XNR_MARKER").unwrap();
            let marker: [u8; 4] = marker.as_bytes().try_into().unwrap();
            // A folder for `\BIN`, with programs of the user.
            let programs = std::env::var("XNR_PROGRAMS").ok();
            let programs = programs.as_ref().map(std::path::Path::new);
            let done =
                std::panic::catch_unwind(|| table_on(&file, &name, &marker, 2, programs, &[]));
            println!("{name}: {}", if done.is_ok() { "done" } else { "stopped" });
        }
    }

    /// Run a guest that measures time, with the calls taking theirs.
    fn timed_table(file: &[u8], name: &str, marker: &[u8; 4]) -> Vec<u8> {
        let folder = scratch_folder(name);
        let drive = HostFolder::new(&folder, true).unwrap();
        let mut on = start(
            file,
            Kind::X,
            FontSource::Minimal,
            vec![Some(drive.into())],
            GuestMemory::default(),
            test_cpu(),
        )
        .unwrap();
        on.service.policy = TimePolicy::Fidelity;
        let table = table_of(on, name, marker, &[]);
        std::fs::remove_dir_all(&folder).unwrap();
        table
    }

    fn table_of(mut on: Started, name: &str, marker: &[u8; 4], keys: &[u8]) -> Vec<u8> {
        table_in(&mut on, name, marker, keys)
    }

    /// The table of a guest that a session starts from drive A, with drivers
    /// from there too.
    fn driver_table(
        guest: &[u8],
        name: &str,
        marker: &[u8; 4],
        files: &[(&str, &[u8])],
        drivers: &[&str],
    ) -> Vec<u8> {
        let folder = scratch_folder(name);
        std::fs::write(folder.join("GUEST.X"), guest).unwrap();
        for (file, bytes) in files {
            std::fs::write(folder.join(file), bytes).unwrap();
        }
        // B is there, as on M0 with its two floppy drives.
        std::fs::create_dir(folder.join("B")).unwrap();
        let drives = [&folder, &folder.join("B")]
            .map(|path| Some(HostFolder::new(path, true).unwrap().into()));
        let lines = drivers.iter().map(|line| line.to_string()).collect();
        let variables = vec![b"path=\\".to_vec()];
        let mut session = crate::Session::with_drivers(
            FontSource::Minimal,
            drives.into(),
            variables,
            lines,
            &Control::default(),
        )
        .unwrap();
        let on = session.begin_script("GUEST.X").unwrap().unwrap();
        let table = table_in(on, name, marker, &[]);
        drop(session);
        std::fs::remove_dir_all(&folder).unwrap();
        table
    }

    /// Run a guest with drivers by hand: `XNR_GUEST`, `XNR_MARKER`, and
    /// `XNR_DRIVERS` with `;` between them, each a file of the host and its
    /// arguments. `XNR_DUMP_TVRAM` is where the table goes.
    #[test]
    #[ignore = "for a person, with a guest of one's own"]
    fn drivers_by_hand() {
        let path = std::env::var("XNR_GUEST").unwrap();
        let guest = std::fs::read(&path).unwrap();
        let name = std::path::Path::new(&path).file_stem().unwrap();
        let name = name.to_str().unwrap().to_owned();
        let marker = std::env::var("XNR_MARKER").unwrap();
        let mut files = Vec::new();
        let mut lines = Vec::new();
        for line in std::env::var("XNR_DRIVERS").unwrap().split(';') {
            let (file, rest) = line.split_once(' ').unwrap_or((line, ""));
            let short = std::path::Path::new(file).file_name().unwrap();
            let short = short.to_str().unwrap().to_uppercase();
            lines.push(format!("\\{short} {rest}"));
            files.push((short, std::fs::read(file).unwrap()));
        }
        let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (&n[..], &b[..])).collect();
        let lines: Vec<&str> = lines.iter().map(|line| &line[..]).collect();
        let marker = marker.as_bytes().try_into().unwrap();
        driver_table(&guest, &name, marker, &files, &lines);
    }

    fn table_in(on: &mut Started, name: &str, marker: &[u8; 4], keys: &[u8]) -> Vec<u8> {
        let mut keys = keys.iter().cycle();
        for _ in 0..40_000_000u64 {
            let step = step_m3(
                &mut on.cpu,
                &mut on.bus,
                &mut on.service,
                (on.table, on.slot),
                PLAIN_WAIT,
            );
            match step {
                M3Step::Continue | M3Step::Answered => {}
                M3Step::Waiting => {
                    if let Some(key) = keys.next() {
                        InputEvent::Key(*key).act(&mut on.bus);
                    }
                }
                M3Step::Exited(code) => panic!("{name} ended with {code}"),
                M3Step::Failed(error) => panic!(
                    "{name} stopped: {error:X?}, {:X?}, at {:X?}",
                    on.cpu.regs(),
                    on.bus.first_fault()
                ),
            }
            if on.bus.read_long(GuestAddr(0xFE0)).unwrap() == u32::from_be_bytes(*marker) {
                break;
            }
        }
        let at = on.bus.read_long(GuestAddr(0xFE4)).unwrap() as usize;
        let length = on.bus.read_long(GuestAddr(0xFE8)).unwrap() as usize;
        let table = on.bus.ram()[at..at + length].to_vec();
        if let Ok(dir) = std::env::var("XNR_DUMP_TVRAM") {
            std::fs::write(format!("{dir}/{name}-m3.bin"), &table).unwrap();
        }
        table
    }

    /// T-DOS-002, T-DOS-003. `files.x` works in a folder of its own on drive A
    /// and leaves the drive as it found it.
    #[test]
    fn files_on_a_host_folder_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/dos/files.x");
        let (table, left) = dos_table(file, "files", b"FILE");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "a2557252a367d0f3e887c9a6cbcc2e70c5ab2a358725c26e14264d4c2a9f1ce1"
        );
    }

    /// T-DOS-003. `misc.x`: two drives, each with its own folder, names taken
    /// apart, the environment, what folders can be marked with, and programs
    /// on the second drive.
    #[test]
    fn drives_names_and_variables_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/dos/misc.x");
        let (table, left) = table_on(file, "misc", b"MISC", 2, None, &[]);
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "ab684ea29fa760b2fad84ca77683a5e5a6097fc4e43d70c0aa015b086c228c5a"
        );
    }

    /// T-STATE-001, IOCS-003. `state.x` writes the key buffer, the headers of
    /// memory blocks, the end of memory and its own PSP itself; the next calls
    /// of DOS and IOCS see it, as on M0. One buffer is shared by both.
    #[test]
    fn what_the_guest_writes_itself_is_what_the_calls_see() {
        let file = include_bytes!("../../../tests/guest/state/state.x");
        let keys = [0x11, 0x91, 0x1D, 0x9D];
        let (table, left) = table_on(file, "state", b"STAT", 1, None, &keys);
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "d4e9ae8c954630310352c09a2302f6f0d43570253b489b9733145d5e4f646e4a"
        );
    }

    /// IOCS-003, T-DOS-003. `input.x`: lines with two-byte characters, a file
    /// for handle 0, and looks ahead across a change of handle 0.
    #[test]
    fn lines_and_files_for_the_console_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/state/input.x");
        let (table, left) = table_on(file, "input", b"INPT", 1, None, &[]);
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "706209923baa5d11108306ecd2049065d511b4a2ea85a90ff41383ec384baf52"
        );
    }

    /// T-DOS-003, W6.4. `edit1.x` to `edit4.x` are the parts of `edit.c`: the
    /// line editing of `_GETS`, `_READ` and `_FGETS`.
    #[test]
    fn lines_are_edited_as_on_the_oracle() {
        // What ends each full line of part 4: `q` and RETURN.
        let typed = [0x11, 0x91, 0x1D, 0x9D].repeat(9);
        for (part, file, keys, want) in [
            (
                1,
                &include_bytes!("../../../tests/guest/state/edit1.x")[..],
                &[][..],
                "948c45d3b9733a8bf0cfb7bb25845bff9b5c9b570e9ca117bfea76073e30bad2",
            ),
            (
                2,
                include_bytes!("../../../tests/guest/state/edit2.x"),
                &[],
                "b7d7f354a93871ba71712cfb64aa488d87eb84a499a75374b64a05534ec378c1",
            ),
            (
                3,
                include_bytes!("../../../tests/guest/state/edit3.x"),
                &[],
                "9b4b3cf10089464d1eb84120c54c51a10fe12e7eda4eb670a77d2aca94a23f86",
            ),
            (
                4,
                include_bytes!("../../../tests/guest/state/edit4.x"),
                &typed,
                "cf9244f2a86c50f0eb47801746c1a1807fe2827b153630208bd89ed76b6c491c",
            ),
        ] {
            let marker = [b'E', b'D', b'T', b'0' + part];
            let (table, _) = table_on(file, &format!("edit{part}"), &marker, 1, None, keys);
            assert_eq!(xnr_iocs::sha256_hex(&table), want, "part {part}");
        }
    }

    /// T-DOS-003. `keys.x`: what `_GETC` gives for each key, alone and with
    /// shift keys, what `_KFLUSH` forgets, and both with a file for handle 0.
    #[test]
    fn keys_through_dos_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/dos/keys.x");
        let (table, left) = table_on(file, "keys", b"KEYS", 1, None, &[0x11, 0x91]);
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "94b29007b870a6eb7ff03c3bab207db57506f6d8acaf2737226936fcd25c1b66"
        );
    }

    /// The reviewer's own guest for W4.1 (2026-12-18): long and two-byte
    /// names, wildcards, running out of handles, a write of nothing, deep
    /// folders, and the current folder written by the guest.
    #[test]
    fn the_review_guest_for_files_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/review/vfs.x");
        let (table, _) = dos_table(file, "review-vfs", b"WF41");
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "d59c34432fbb8fbd7a0fe006998cc404b154f529c2a9a308a759483cb9278390"
        );
    }

    /// T-DOS-004. `mem.x` allocates, frees and resizes blocks, and walks the
    /// chain; its table is the oracle's.
    #[test]
    fn memory_blocks_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/mem/mem.x");
        let (table, _) = dos_table(file, "mem", b"MEM0");
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "f1168fae0ae022d86109a9d7435e146b8c807f7572a5ae8ea4ee442beb185237"
        );
    }

    /// T-DOS-005. `exec.x` starts its child in every mode; what both see is
    /// the oracle's, and nothing is left on the drive.
    #[test]
    fn parents_and_children_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/exec/exec.x");
        let (table, left) = dos_table(file, "exec", b"EXEC");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "8802d7fa87cec916d2352f48ca1db16370c8275e1f0d0d3543a623d5cc26d6d8"
        );
    }

    /// The reviewer's own guest for W4.2 (2026-12-18): rooms among blocks,
    /// `_MALLOC2` with an owner, programs that stay, a child's child, and the
    /// spellings of `path`.
    #[test]
    fn the_review_guest_for_processes_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/review/process/probe.x");
        let (table, _) = dos_table(file, "review-process", b"W42P");
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "f903dcef3e6d72724039c4715f91fffa5dd86c57783b7abdbe0445f895fdeace"
        );
    }

    /// T-LOAD-001, T-LOAD-002. `load.x` makes X and R files of every kind,
    /// loads them and runs them.
    #[test]
    fn program_files_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/load/load.x");
        let (table, left) = dos_table(file, "load", b"LOAD");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "361d490bbabe890d4a9ce2d0da60eaa57750623286a29129bd535376e79592a8"
        );
    }

    /// What the function keys and the editing keys are, and what they type.
    #[test]
    fn the_text_of_a_key_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/screen/expand.x");
        let (table, left) = dos_table(file, "expand", b"FKEY");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "7fe44131b7fdb991d1642f95d183057297405d5e5d0ba0115090ac901284d868"
        );
    }

    /// Every IOCS call for sprites and backgrounds, with the registers it leaves.
    #[test]
    fn sprites_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/screen/sprite.x");
        let (table, left) = dos_table(file, "sprite", b"SPRT");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "13f418381f5a944b54f93dae7020f51f214adafd9db5a4b2d82dcb014cd6ab47"
        );
    }

    /// Numbers written and read by the FLOAT calls.
    #[test]
    fn numbers_as_text_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/screen/text.x");
        let (table, left) = dos_table(file, "text", b"FTXT");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "efb0e583931b1769652baaee5d2d2a53c8370a79a8aaca0d8bb004b1111ce017"
        );
    }

    /// Several programs in one file, started by number and by name.
    #[test]
    fn bound_programs_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/screen/bound.x");
        let (table, left) = dos_table(file, "bound", b"BOUN");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "9fbdfa5c5d5422400f086f8b4793a80a3f1b8e96cff2aac58f8750f5ad8a5f34"
        );
    }

    /// What a file is taken for, by its extension and by the caller.
    #[test]
    fn the_kind_of_a_program_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/screen/kind.x");
        let (table, left) = dos_table(file, "kind", b"KIND");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "fa71bbd01579631db9d8e30a6a015262f4fdcefa4038ed536632a541190c9629"
        );
    }

    /// AUX, PRN, NUL and CON, opened by name. M0 has no drivers of its own for
    /// them here.
    #[test]
    fn devices_by_name_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/screen/device.x");
        let (table, left) = dos_table(file, "device", b"DEVI");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "17f2e3ed9a8df12e4e4ce0ebd84d3e704ec4d2fc32731071e338a19a71adf43a"
        );
    }

    /// The DMA controller, the sound timers, the MIDI board, `STOP` and the
    /// interrupts of the CRTC, by their registers: status, order and end. The
    /// table is what the documents say (`docs/device-sources.md`), and the
    /// oracle has another one: 550a668176e18e47c76c85bd5a8fc571801fe3c1671b467bc860206ae408adb7.
    /// Whether a block at the limited rate is over before the program continues it
    /// depends on when the DMA controller has its turn, which no document says.
    /// The waits of the bus make the program slower, and that changes the
    /// table: without them it is
    /// 979088bda5e9aeac2b01dbbe2fd65c027665d1ee775a40afe819281fe4436109.
    #[test]
    fn the_devices_follow_their_documents() {
        let file = include_bytes!("../../../tests/guest/hardware/devices.x");
        let (table, left) = dos_table(file, "devices", b"HARD");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "df852d150f09a58de849c7f7e1edd1d3e5b55c52b450a21648da4d6a8aacf75e"
        );
    }

    /// The IOCS calls for memory, DMA and sound, and `_JOYGET`. The oracle has
    /// another table, 761489d53812312edd8f56c83fa04d67876d157171e644ac65f2aa69378bf43a,
    /// where a program reads the registers of the DMA controller: the start bit,
    /// the cause of a cleared error, bits that a register does not have, and
    /// a setting that is not defined. The status of the ADPCM chip has bit 7 at 0
    /// while it plays, and the oracle has it the other way round.
    #[test]
    fn the_calls_for_memory_and_sound_follow_the_documents() {
        let file = include_bytes!("../../../tests/guest/hardware/calls.x");
        let (table, left) = dos_table(file, "calls", b"CALL");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "3f3e6e3c7694f5f83bc137dc0813366237217c8e058dcc97f860109f94c37665"
        );
    }

    /// IOCS `$8E` (`_BOOTINF`), `$A0`–`$A2` (`_SFTJIS`, `_JISSFT`, `_AKCONV`),
    /// `$A4`–`$A5` (`_DAKJOB`, `_HANJOB`), and FE `$FEFE` (`_FEVARG`).
    #[test]
    fn text_conversion_and_fevarg_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/compat/compat.x");
        let (table, left) = dos_table(file, "compat", b"COMP");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "919316b034cecc73935158aa2aad8aff603b6ea83b997779bd819394d5ca01df"
        );
    }

    /// DOS `_ASSIGN` (`$FF8F`), `_DRVXCHG` (`$FF34`), and IOCS `$F5` (`_SCSIDRV`).
    #[test]
    fn assign_drvxchg_and_scsidrv_work() {
        use crate::image::blank_hard_disk;
        use crate::{Running, ScriptEnd, Session};

        let root = std::env::temp_dir().join(
            format!(
                "xnr-compat-ext-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            )
            .replace(['(', ')'], ""),
        );
        let _ = std::fs::remove_dir_all(&root);
        let dir_a = root.join("a");
        let dir_b = root.join("b");
        std::fs::create_dir_all(dir_a.join("SUB")).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::write(dir_a.join("SUB/HI.TXT"), b"HELLO").unwrap();
        std::fs::write(dir_b.join("B.TXT"), b"BFILE").unwrap();

        let scsi_path = root.join("scsi.hds");
        std::fs::write(&scsi_path, blank_hard_disk(true, &[200])).unwrap();

        // Guest program (.R) at 0x20000:
        // 1. _ASSIGN mode 1: C: -> A:\SUB, mode 0x50
        // 2. _OPEN "C:\HI.TXT" (mode 0) -> handle >= 5, _CLOSE
        // 3. _ASSIGN mode 0 on C: -> returns 0x50
        // 4. _ASSIGN mode 4 on C: -> clears assignment
        // 5. _DRVXCHG(1, 2) -> swaps A: and B:, then _OPEN "A:\B.TXT" succeeds, swap back
        // 6. IOCS $F5 S_TESTUNIT (D1=0x24, D4=0) == 0, S_TESTUNIT (D4=1) == -1
        // 7. IOCS $F5 S_READCAP (D1=0x25, D4=0, A1=buf) -> block size == 1024
        // 8. IOCS $F5 S_READ (D1=0x21, D2=0, D3=1, D4=0, D5=2, A1=buf) -> "X68SCSI1"
        // Exit with code 0 on all checks passing, else non-zero.
        let mut code: Vec<u16> = Vec::new();
        // Helper: push strings at fixed RAM 0x30000..
        // Use a small hand-assembled .R binary that stores results at 0x31000.. and exits 0.
        // Instead, test via `Dos` + `Session` with a tiny .R program:
        //   _ASSIGN(1, 0x30000("D:"), 0x30010("A:\\SUB"), 0x50) -> D0 -> (0x31000)
        //   _ASSIGN(0, 0x30000("D:"), 0x30100)                  -> D0 -> (0x31004)
        //   _OPEN(0x30020("D:\\HI.TXT"), 0)                     -> D0 -> (0x31008)
        //   _ASSIGN(4, 0x30000("D:"))                           -> D0 -> (0x3100C)
        //   _DRVXCHG(1, 2)                                      -> D0 -> (0x31010)
        //   _OPEN(0x30030("A:\\B.TXT"), 0)                      -> D0 -> (0x31014)
        //   _DRVXCHG(1, 2)                                      -> D0 -> (0x31018)
        //   IOCS $F5 S_TESTUNIT id=0                            -> D0 -> (0x3101C)
        //   IOCS $F5 S_TESTUNIT id=1                            -> D0 -> (0x31020)
        //   IOCS $F5 S_READCAP id=0, A1=0x30200                 -> D0 -> (0x31024)
        //   IOCS $F5 S_READ id=0, lba=0, cnt=1, sz=2, A1=0x30300-> D0 -> (0x31028)
        //   _EXIT
        let push_l = |code: &mut Vec<u16>, v: u32| {
            code.extend([0x2F3C, (v >> 16) as u16, v as u16]); // move.l #v,-(sp)
        };
        let push_w = |code: &mut Vec<u16>, v: u16| {
            code.extend([0x3F3C, v]); // move.w #v,-(sp)
        };
        let add_sp = |code: &mut Vec<u16>, n: u16| {
            code.extend([0xDEFC, n]); // adda.w #n,sp
        };
        let store_d0 = |code: &mut Vec<u16>, addr: u32| {
            code.extend([0x23C0, (addr >> 16) as u16, addr as u16]); // move.l d0,(addr).l
        };

        // Write strings via move.l #imm,(addr).l
        let store_str = |code: &mut Vec<u16>, addr: u32, s: &[u8]| {
            for (i, &b) in s.iter().chain([0].iter()).enumerate() {
                let a = addr + i as u32;
                code.extend([0x13FC, u16::from(b), (a >> 16) as u16, a as u16]);
            }
        };
        store_str(&mut code, 0x30000, b"D:");
        store_str(&mut code, 0x30010, b"A:\\SUB");
        store_str(&mut code, 0x30020, b"D:\\HI.TXT");
        store_str(&mut code, 0x30030, b"A:\\B.TXT");

        // 1. _ASSIGN(1, "D:", "A:\\SUB", 0x50)
        push_w(&mut code, 0x0050);
        push_l(&mut code, 0x30010);
        push_l(&mut code, 0x30000);
        push_w(&mut code, 1);
        code.push(0xFF8F);
        add_sp(&mut code, 12);
        store_d0(&mut code, 0x31000);

        // 2. _ASSIGN(0, "D:", 0x30100)
        push_l(&mut code, 0x30100);
        push_l(&mut code, 0x30000);
        push_w(&mut code, 0);
        code.push(0xFF8F);
        add_sp(&mut code, 10);
        store_d0(&mut code, 0x31004);

        // 3. _OPEN("D:\\HI.TXT", 0)
        push_w(&mut code, 0);
        push_l(&mut code, 0x30020);
        code.push(0xFF3D);
        add_sp(&mut code, 6);
        store_d0(&mut code, 0x31008);

        // 4. _ASSIGN(4, "D:")
        push_l(&mut code, 0x30000);
        push_w(&mut code, 4);
        code.push(0xFF8F);
        add_sp(&mut code, 6);
        store_d0(&mut code, 0x3100C);

        // 5. _DRVXCHG(1, 2)
        push_w(&mut code, 2);
        push_w(&mut code, 1);
        code.push(0xFF34);
        add_sp(&mut code, 4);
        store_d0(&mut code, 0x31010);

        // 6. _OPEN("A:\\B.TXT", 0)
        push_w(&mut code, 0);
        push_l(&mut code, 0x30030);
        code.push(0xFF3D);
        add_sp(&mut code, 6);
        store_d0(&mut code, 0x31014);

        // 7. _DRVXCHG(1, 2) back
        push_w(&mut code, 2);
        push_w(&mut code, 1);
        code.push(0xFF34);
        add_sp(&mut code, 4);
        store_d0(&mut code, 0x31018);

        // 8. IOCS $F5 S_TESTUNIT id=0
        code.extend([0x70F5, 0x7224, 0x7800, 0x4E4F]); // moveq #$f5,d0; moveq #$24,d1; moveq #0,d4; trap #15
        store_d0(&mut code, 0x3101C);

        // 9. IOCS $F5 S_TESTUNIT id=1
        code.extend([0x70F5, 0x7224, 0x7801, 0x4E4F]);
        store_d0(&mut code, 0x31020);

        // 10. IOCS $F5 S_READCAP id=0, A1=0x30200
        code.extend([0x227C, 0x0003, 0x0200, 0x70F5, 0x7225, 0x7800, 0x4E4F]);
        store_d0(&mut code, 0x31024);

        // 11. IOCS $F5 S_READ id=0, lba=0, cnt=1, sz=2, A1=0x30300
        code.extend([
            0x227C, 0x0003, 0x0300, 0x70F5, 0x7221, 0x7400, 0x7601, 0x7800, 0x7A02, 0x4E4F,
        ]);
        store_d0(&mut code, 0x31028);

        // _EXIT
        code.push(0xFF00);

        let bytes: Vec<u8> = code.iter().flat_map(|w| w.to_be_bytes()).collect();
        std::fs::write(dir_a.join("TEST.R"), &bytes).unwrap();

        let drive_a = Drive::Folder(HostFolder::new(&dir_a, true).unwrap());
        let drive_b = Drive::Folder(HostFolder::new(&dir_b, true).unwrap());
        let drive_c = Drive::Image(DiskImage::new(&scsi_path, true).unwrap());
        let mut session = Session::new(
            FontSource::Minimal,
            vec![Some(drive_a), Some(drive_b), Some(drive_c)],
        )
        .unwrap();
        let mut running = session.start("TEST").unwrap();
        let control = Control::default();
        loop {
            match running.frame(&control) {
                Ok(()) => {}
                Err(ScriptEnd::Exited(0)) => break,
                Err(other) => panic!("unexpected end: {other:?}"),
            }
        }
        let read_u32 = |running: &mut Running, addr: u32| {
            u32::from_be_bytes(running.read(addr, 4).unwrap().try_into().unwrap())
        };
        assert_eq!(read_u32(&mut running, 0x31000), 0); // _ASSIGN set
        assert_eq!(read_u32(&mut running, 0x31004), 0x50); // _ASSIGN query
        assert_eq!(&running.read(0x30100, 7).unwrap(), b"A:\\SUB\0");
        assert!(read_u32(&mut running, 0x31008) >= 5); // _OPEN D:\HI.TXT
        assert_eq!(read_u32(&mut running, 0x3100C), 0); // _ASSIGN clear
        assert_eq!(read_u32(&mut running, 0x31010), 0); // _DRVXCHG(1, 2)
        assert!(read_u32(&mut running, 0x31014) >= 5); // _OPEN A:\B.TXT after swap
        assert_eq!(read_u32(&mut running, 0x31018), 0); // _DRVXCHG(1, 2) back
        assert_eq!(read_u32(&mut running, 0x3101C), 0); // S_TESTUNIT id=0
        assert_eq!(read_u32(&mut running, 0x31020), u32::MAX); // S_TESTUNIT id=1
        assert_eq!(read_u32(&mut running, 0x31024), 0); // S_READCAP
        assert_eq!(read_u32(&mut running, 0x30204), 1024); // block size
        assert_eq!(read_u32(&mut running, 0x31028), 0); // S_READ lba=0
        assert_eq!(&running.read(0x30300, 8).unwrap(), b"X68SCSI1");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// `_DEFCHR`, and what the calls that show characters give after it.
    #[test]
    fn the_characters_a_program_makes_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/hardware/define.x");
        let (table, left) = dos_table(file, "define", b"DEFC");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "88203347e789bbdaa29e7a2912da5931e068ca0cfa08cabb3bf291753019ea3b"
        );
    }

    /// The random numbers, sine and cosine, and the calls of `$FE` that take
    /// their arguments on the stack.
    #[test]
    fn the_floating_point_of_games_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/hardware/real.x");
        let (table, left) = dos_table(file, "real", b"REAL");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "fc030ef79af55c59d0178393a6d68a7e1ff03cac7842c2ffe4aa9da8991a4154"
        );
    }

    /// A program that takes the F-line vector and TRAP #15 and sends the calls
    /// on, `_B_SUPER` among them.
    #[test]
    fn calls_sent_on_by_a_hook_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/hardware/chain.x");
        let (table, left) = dos_table(file, "chain", b"CHAN");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "1003015547db30df4c4e8575a1028645efc5e7c477de81c62331686cb930eedd"
        );
    }

    /// `_B_SUPER` back to user mode does not touch the stack the user had.
    #[test]
    fn the_stack_of_the_user_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/hardware/stack.x");
        let (table, left) = dos_table(file, "stack", b"STCK");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "4fea5e6a3ec5f5474a26d858bc77b6d7bd3ab864ea02d988683fdc648602b248"
        );
    }

    /// The calls of W6.1: the mode, files, characters, the clock, shared areas
    /// and what is typed.
    #[test]
    fn more_dos_calls_match_the_oracle() {
        for (part, file, m0) in [
            (
                1,
                &include_bytes!("../../../tests/guest/more/more1.x")[..],
                "fa28ddcbd6168bd1fbdc2748daef20b756d6d7f594b6be9d1b8282c4d1bd7978",
            ),
            (
                2,
                &include_bytes!("../../../tests/guest/more/more2.x")[..],
                "851676edbc41d8e8c01a1259e2de42a60c19b185e06da6b49618f57fcd7cda52",
            ),
            (
                3,
                &include_bytes!("../../../tests/guest/more/more3.x")[..],
                "ab412c90df3f10392156334826c9d6b99dad25a9de7d9acda48a5ea3eb3a562d",
            ),
            (
                4,
                &include_bytes!("../../../tests/guest/more/more4.x")[..],
                "06782889842fc9e09404733984d99483d909d089e79faf8b8eaa3bf0ad73ef40",
            ),
            (
                5,
                &include_bytes!("../../../tests/guest/more/more5.x")[..],
                "951da65be440d943224d23278949b27bbbd9cdaea16e929afbb4558c5bd3dfda",
            ),
            (
                7,
                &include_bytes!("../../../tests/guest/more/more7.x")[..],
                "0c6c5c1ed92fb231051b4753171fa245062e47e37f64347a3ff0fd2b39a07cd6",
            ),
            (
                8,
                &include_bytes!("../../../tests/guest/more/more8.x")[..],
                "fff596ce01fca254e3b893c9229dd8f56060f0516d78e3987f9bad0130051fea",
            ),
            (
                9,
                &include_bytes!("../../../tests/guest/more/more9.x")[..],
                "b470b436040f22bd8e47ea335012b57c39b3578fb785fcb62d191c4742505e72",
            ),
        ] {
            let marker = [b'M', b'O', b'R', b'0' + part];
            let (table, _) = dos_table(file, &format!("more{part}"), &marker);
            assert_eq!(xnr_iocs::sha256_hex(&table), m0, "part {part}");
        }
    }

    /// `_DUP0`, and where `_FATCHK` says the files of a disk are.
    #[test]
    fn the_places_of_files_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/more/more6.x");
        let (table, _) = disk_table(file, "more6", b"MOR6");
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "41c33559386b5a96e4917e1f9b4de4a98251d390abc6e20b6485673f8244d8b0"
        );
    }

    /// T-ABI-004: DOS and IOCS from inside interrupts, also while a call waits,
    /// and from traps and routines the guest put in place of a call. Nothing of
    /// this may depend on when the interrupts come.
    #[test]
    fn calls_inside_interrupts_and_callbacks_match_the_oracle() {
        for (part, file, m0) in [
            (
                1,
                &include_bytes!("../../../tests/guest/reenter/reenter1.x")[..],
                "250f6046a1b7d4a6b7813293c40889cccdf879bfeae0544448ac29b74b06e42d",
            ),
            (
                2,
                &include_bytes!("../../../tests/guest/reenter/reenter2.x")[..],
                "bc479433febf0f886720f7b3e6eb0c201c22c1f40b141f072d9b9681b82dc5a5",
            ),
            (
                3,
                &include_bytes!("../../../tests/guest/reenter/reenter3.x")[..],
                "c0272c719d226ff74508c45f349a1313722111b459244fb3acae76b392aebe9f",
            ),
            (
                4,
                &include_bytes!("../../../tests/guest/reenter/reenter4.x")[..],
                "a3480a148afc02b8f345f028436d02cca05539f313cd19edff109a5098081ad9",
            ),
        ] {
            let marker = [b'R', b'E', b'N', b'0' + part];
            let name = format!("reenter{part}");
            let (table, _) = dos_table(file, &name, &marker);
            assert_eq!(xnr_iocs::sha256_hex(&table), m0, "part {part}");
            let table = timed_table(file, &name, &marker);
            assert_eq!(xnr_iocs::sha256_hex(&table), m0, "timed part {part}");
        }
    }

    /// Each guest: its marker, the file, and what its table is on M0. The time
    /// that calls take changes nothing.
    fn same_as_the_oracle(guests: &[(&str, &[u8; 4], &[u8], &str)]) {
        for (name, marker, file, m0) in guests {
            let (table, _) = dos_table(file, name, marker);
            assert_eq!(xnr_iocs::sha256_hex(&table), *m0, "{name}");
            let table = timed_table(file, name, marker);
            assert_eq!(xnr_iocs::sha256_hex(&table), *m0, "timed {name}");
        }
    }

    /// T-TSR-001: calls of DOS that a program has taken for itself, also ones that
    /// wait or are broken off, and the ends of processes.
    #[test]
    fn hooks_of_dos_calls_match_the_oracle() {
        same_as_the_oracle(&[
            (
                "hooks1",
                b"HOO1",
                &include_bytes!("../../../tests/guest/resident/hooks1.x")[..],
                "519709976891d8e620f10cceeae628459def206dd43d9d7bb319f7c8536716e5",
            ),
            (
                "hooks2",
                b"HOO2",
                &include_bytes!("../../../tests/guest/resident/hooks2.x")[..],
                "3fba29c826940f84ca2ee60b96eb9bc6ac6d9af87b7f5893f81ec908985233e0",
            ),
            (
                "hooks3",
                b"HOO3",
                &include_bytes!("../../../tests/guest/resident/hooks3.x")[..],
                "2b89683e8b28ec29938b9ed576346aff553d07e67078a0e28197d9aa2848d46e",
            ),
        ]);
    }

    /// T-TSR-001: a program stays, is called back, and is taken out again.
    #[test]
    fn a_resident_program_matches_the_oracle() {
        same_as_the_oracle(&[
            (
                "resident1",
                b"RES1",
                &include_bytes!("../../../tests/guest/resident/resident1.x")[..],
                "3982251c6f8cc30b8da92b9a0849e7e01e9c3970adcdd9008e57a631d31dfb54",
            ),
            (
                "resident2",
                b"RES2",
                &include_bytes!("../../../tests/guest/resident/resident2.x")[..],
                "2f1441f67f48a1248b2770466c084b137f3286126e2d626a14a1b0eefe4634a3",
            ),
            (
                "resident3",
                b"RES3",
                &include_bytes!("../../../tests/guest/resident/resident3.x")[..],
                "693978a8cc008e4eb9d26c42bef838f56007a06e34d49460d46b3b15637d6252",
            ),
        ]);
    }

    /// What `_FILES` takes for each attribute and pattern, also with $100, which
    /// HISTORY asks for to complete a name.
    #[test]
    fn patterns_of_files_match_the_oracle() {
        same_as_the_oracle(&[
            (
                "files1",
                b"FIL1",
                &include_bytes!("../../../tests/guest/resident/files1.x")[..],
                "4fb4c92970e29428f86a350d158bdf0c52dc34f3fc5b52aaf9a34cf659cb49a5",
            ),
            (
                "files2",
                b"FIL2",
                &include_bytes!("../../../tests/guest/resident/files2.x")[..],
                "8db52a030a23fa496c6fc6624764e67c011c132c6cee4daec27a9d864e1f23b7",
            ),
        ]);
    }

    /// The address of `_INDOSFLG` while calls wait for a key.
    #[test]
    fn calls_that_wait_are_counted_as_on_the_oracle() {
        same_as_the_oracle(&[(
            "busy1",
            b"BUS1",
            &include_bytes!("../../../tests/guest/resident/busy1.x")[..],
            "47d65087e21e8fdc55b2c04f4d31cfad63a2a08fcf59bfdc7d80ce65e02c4f97",
        )]);
    }

    /// CTRL+C, CTRL+S, CTRL+N and BREAK in every call of the console.
    #[test]
    fn breaks_in_the_console_match_the_oracle() {
        same_as_the_oracle(&[
            (
                "keys1",
                b"KEY1",
                &include_bytes!("../../../tests/guest/resident/keys1.x")[..],
                "6757ac2a088490ce94e5ab582b2e9f9e5b1dabfbfe3112cd8fd6454e310a397f",
            ),
            (
                "keys2",
                b"KEY2",
                &include_bytes!("../../../tests/guest/resident/keys2.x")[..],
                "c698cb368ac3afbd05f44447f2080a749406faee796609ff109b07f943ee075e",
            ),
            (
                "keys3",
                b"KEY3",
                &include_bytes!("../../../tests/guest/resident/keys3.x")[..],
                "028eb1968b314e30fb1b92ae7625cac9aa5f540c837b24663900aeb5db5b8dc7",
            ),
            (
                "keys4",
                b"KEY4",
                &include_bytes!("../../../tests/guest/resident/keys4.x")[..],
                "600df89469aa436dfbe1a00fee6d6249b28b354184b313039de6b4c1ae6367d9",
            ),
            (
                "keys5",
                b"KEY5",
                &include_bytes!("../../../tests/guest/resident/keys5.x")[..],
                "bf33e5b4fd1c90ee5469987dc724b9d82c4d6cbe0b4774ba57a1aaa44829e3bb",
            ),
            (
                "traps1",
                b"TRA1",
                &include_bytes!("../../../tests/guest/resident/traps1.x")[..],
                "b5a683457878f8924e8fc8e04b12b0b9cdf916f7b7f7ff56093c1176edd41ac3",
            ),
        ]);
    }

    /// T-TSR-001: CTRL+C below hooks that wait for the call, keys that the routine
    /// of a key presses, and `_EXEC` that a hook calls.
    #[test]
    fn calls_inside_hooks_and_keys_match_the_oracle() {
        same_as_the_oracle(&[
            (
                "outer1",
                b"OUT1",
                &include_bytes!("../../../tests/guest/resident/outer1.x")[..],
                "6d582910d692e2929d8330f64309f4a1334654a895ea4cc6a99ec3f32963ad0a",
            ),
            (
                "nested1",
                b"NES1",
                &include_bytes!("../../../tests/guest/resident/nested1.x")[..],
                "8a8b2ef94810477d5b2605aaf73dfe9e5a11c3cad0ef21fd3609e4a9cb573a45",
            ),
            (
                "launch1",
                b"LAU1",
                &include_bytes!("../../../tests/guest/resident/launch1.x")[..],
                "3c1001e2fb0b326243b3ad587b9c48bf707baa918464a9912d9a90314164e6d8",
            ),
        ]);
    }

    /// The CGROM, for guests whose pictures have letters.
    fn cgrom() -> Option<FontSource> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keropi/cgrom.dat");
        let image = std::fs::read(path).ok();
        if image.is_none() {
            eprintln!("keropi/cgrom.dat is absent; the letters were not compared");
        }
        image.map(FontSource::user)
    }

    /// Text, graphics, colours and sprites, by direct access and by IOCS in turn.
    #[test]
    fn direct_access_and_iocs_mix_as_on_the_oracle() {
        let file = include_bytes!("../../../tests/guest/hardware/direct.x");
        let Some(font) = cgrom() else {
            return;
        };
        let (table, left) = table_with(font, file, "direct", b"DIRC", 1, None, &[]);
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            // Not the table of the oracle, for two rules of `device-sources.md`: the
            // bits that R21 does not have read as 0, and a raster copy goes on with
            // what is written to R22, though only the source is another.
            "c6bbf687a78b3ce020f5be9c124532da9f90dbc1d99cfc5b34b6e3629dca1016"
        );
    }

    /// Drawing calls while the CRTC writes to more planes than one.
    #[test]
    fn drawing_on_joined_planes_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/hardware/joined.x");
        let (table, left) = dos_table(file, "joined", b"JOIN");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "4babd857e25f22db2cb910b88258c112be467d0ce202d5a30b213b3d49d36fa3"
        );
    }

    /// The console while a program has the CRTC join or mask planes.
    #[test]
    fn the_console_on_joined_planes_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/hardware/console.x");
        let Some(font) = cgrom() else {
            return;
        };
        let (table, left) = table_with(font, file, "console-planes", b"CONS", 1, None, &[]);
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "250eaf6728c17c16fe5758c184d88800b8aa1676a0eeb42d5da1e4d537cee547"
        );
    }

    /// Which dots `_CLIPPUT` sets and clears, for all places between the edges.
    #[test]
    fn a_picture_between_edges_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/hardware/clip.x");
        let (table, left) = dos_table(file, "clip", b"CLIP");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "3439fc3ed00dba7b4e56deef32e1e27b7cce853afb327b7affe5a55741560883"
        );
    }

    /// Lone bytes to the video devices, by the CPU and by DMA. The oracle has
    /// another table, 145739aa222dffef9a36109458d1ab1a2a5067597551c38e28add631cca6cad6:
    /// it takes size 3 for a 16-bit device, which is an error of the setting.
    #[test]
    fn lone_bytes_to_the_video_devices_follow_the_documents() {
        let file = include_bytes!("../../../tests/guest/hardware/halves.x");
        let (table, left) = dos_table(file, "halves", b"HALF");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "7d4cf344295d04db5aa97ff253e4d977b0e22129501f5021a403e0098ef6ba3b"
        );
    }

    /// Where a device leaves its page empty. The oracle has another table,
    /// f1b87209bd35fc5a081bc96634af6868a05de133e09fb366946ede0228f37862, for the
    /// I/O controller alone: the books have it at `E9C**1H`, so it comes again.
    #[test]
    fn the_gaps_of_the_devices_are_empty_but_for_the_io_controller() {
        let file = include_bytes!("../../../tests/guest/hardware/gaps.x");
        let (table, left) = dos_table(file, "gaps", b"GAPS");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "5891ab9647141290375d069abfed951a1ece1ff1ebd2c86e0a7cc44eda7f2144"
        );
    }

    /// Not the table of the oracle, which has no bus error anywhere: here there is
    /// one above the memory, and where a board would be that is not there.
    #[test]
    fn nothing_answers_where_there_is_no_device() {
        let file = include_bytes!("../../../tests/guest/hardware/map.x");
        let (table, left) = dos_table(file, "map", b"MAP ");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "5649d010a766f60d97b7088faa175a4bb7c4088df7f084bdbf620d33f5674b15"
        );
    }

    /// `_SETENV`, `_SETPDB` and the other names of the calls on processes.
    #[test]
    fn the_environment_of_a_process_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/exec/environ.x");
        let (table, left) = dos_table(file, "environ", b"ENVS");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "5927b335ac321c2b296983a0a226adf2583365cb7be3f1b2bd9f767490fe6c00"
        );
    }

    /// A call that waits 25 seconds for its samples is not a wait for input,
    /// and a transfer without an end does not keep the host from ending.
    #[test]
    fn long_transfers_go_on_and_can_be_ended() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        let file = include_bytes!("../../../tests/guest/hardware/long.x");
        let mut machine = start_x(file, FontSource::Minimal).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let asked = Arc::new(Mutex::new(None));
        let control = Control {
            cancel: Some(Arc::clone(&cancel)),
            ..Control::default()
        };
        let mut shown = Vec::new();
        let (ended, _) = follow(
            &mut machine,
            &[],
            &control,
            &mut |bytes| {
                shown.extend_from_slice(bytes);
                let (cancel, asked) = (Arc::clone(&cancel), Arc::clone(&asked));
                // The guest is in its chain by then.
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(300));
                    *asked.lock().unwrap() = Some(Instant::now());
                    cancel.store(true, Ordering::Relaxed);
                });
            },
            None,
        );
        assert_eq!(shown, b"played");
        assert_eq!(ended, Err(RunError::Cancelled));
        // Some milliseconds. Without counting the operands it is 1.6 seconds,
        // and much more in a debug build.
        let late = asked.lock().unwrap().unwrap().elapsed();
        let slowness = std::env::var("XNR_TEST_SLOWNESS").map_or(1, |text| text.parse().unwrap());
        assert!(late < Duration::from_secs(1) * slowness, "{late:?}");
        assert_ne!(machine.bus.read_byte(GuestAddr(0xE8_4080)).unwrap() & 8, 0);
    }

    /// `$91` to `$93`, the registers of the video controller.
    #[test]
    fn the_calls_for_the_video_registers_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/hardware/video.x");
        let (table, left) = dos_table(file, "video", b"VIDE");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "5c26b8ddeafe66cbe496a1927fdedd34da9ed3e7d70c302e70a20a5edcc6b94b"
        );
    }

    /// The characters of F1 to F10 before a program defines them.
    #[test]
    fn the_first_function_keys_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/screen/keys.x");
        let (table, left) = dos_table(file, "fkeys", b"KEYS");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "931408061afb258f54e43fc50b9b5a41a9c8e0caeb171d2afe14009707d856d5"
        );
    }

    /// Which numbers `_DSKFRE` takes for drives, and that its answer and what
    /// it writes agree. The size of a drive is M3's own.
    #[test]
    fn the_free_space_of_drives_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/screen/free.x");
        let (table, left) = table_on(file, "free", b"FREE", 2, None, &[]);
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "b8927c9f88b21b2cce366362c15ea1bb402fe7c7595f645767f2514da6b5d942"
        );
    }

    /// `_CONCTRL` and what it leaves on the screen, with the letters of the
    /// CGROM.
    #[test]
    fn the_console_calls_match_the_oracle_with_the_cgrom() {
        let Some(font) = cgrom() else {
            return;
        };
        let file = include_bytes!("../../../tests/guest/screen/console.x");
        let (table, left) = table_with(font, file, "console", b"CONS", 1, None, &[]);
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "5a9cf00e9a9e6082446c5727e73493a068c68b3a86dae96f1c6bdf21b64e6def"
        );
    }

    fn words(table: &[u8]) -> Vec<u32> {
        let (words, _) = table.as_chunks::<4>();
        words.iter().map(|word| u32::from_be_bytes(*word)).collect()
    }

    /// Each call takes the time that it takes on M0 (TIME-002), to 15 % or to
    /// 60 cycles, and all of them together 2 % more than there. The reads of a
    /// file that need the disk are not compared: the host's drives do not turn.
    #[test]
    fn the_calls_take_the_time_of_the_oracle() {
        const FROM_THE_DISK: [u32; 4] = [0x2_3F00, 0x2_3F05, 0x2_3F06, 0x2_3F07];
        // Sloping lines that the window cuts, by their part.
        const APART: [(i32, u32); 3] = [(8, 0x40B8_011C), (8, 0x40B8_0224), (9, 0x40B8_0118)];
        // Parts 7 and 9 have sizes and places to check the model with.
        let parts: [&[u8]; 9] = [
            include_bytes!("../../../tests/guest/time/cost1.x"),
            include_bytes!("../../../tests/guest/time/cost2.x"),
            include_bytes!("../../../tests/guest/time/cost3.x"),
            include_bytes!("../../../tests/guest/time/cost4.x"),
            include_bytes!("../../../tests/guest/time/cost5.x"),
            include_bytes!("../../../tests/guest/time/cost6.x"),
            include_bytes!("../../../tests/guest/time/cost7.x"),
            include_bytes!("../../../tests/guest/time/cost8.x"),
            include_bytes!("../../../tests/guest/time/cost9.x"),
        ];
        let oracle = include_str!("../../../tests/guest/time/m0.txt");
        let mut compared = 0;
        let (mut ratios, mut long) = (0.0, 0);
        // The parts take long, so each has a thread.
        let tables = std::thread::scope(|scope| {
            let parts: Vec<_> = (1..)
                .zip(parts)
                .map(|(number, file)| {
                    let name = format!("cost{number}");
                    scope.spawn(move || words(&timed_table(file, &name, b"COST")))
                })
                .collect();
            let tables = parts.into_iter().map(|part| part.join().unwrap());
            tables.collect::<Vec<_>>()
        });
        for (number, (table, wanted)) in (1..).zip(tables.iter().zip(oracle.split("part ").skip(1)))
        {
            let cases: Vec<_> = table
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|case| case[1] != 0)
                .map(|case| (case[0], f64::from(case[2]) * 500.0 / f64::from(case[1])))
                .collect();
            // The loop alone comes first, and with the arguments of DOS and of
            // the $FE calls again.
            let mut wanted = wanted.lines().skip(1);
            let mut empty = 0.0;
            for (case, cycles) in cases {
                if case < 0x1_0000 {
                    empty = cycles;
                    continue;
                }
                let (name, oracle) = wanted.next().unwrap().split_once(' ').unwrap();
                assert_eq!(name, format!("{case:05X}"));
                if FROM_THE_DISK.contains(&case) || APART.contains(&(number, case)) {
                    continue;
                }
                let oracle: f64 = oracle.parse().unwrap();
                if oracle > 1_000.0 {
                    ratios += (cycles - empty) / oracle;
                    long += 1;
                }
                let oracle = oracle * 1.02;
                let apart = (cycles - empty - oracle).abs();
                assert!(
                    apart <= f64::max(oracle * 0.15, 60.0),
                    "{name}: {:.0} for {oracle:.0}",
                    cycles - empty
                );
                compared += 1;
            }
            assert_eq!(wanted.next(), None);
        }
        assert_eq!(compared, 1_981);
        let more = ratios / f64::from(long);
        assert!((1.012..1.028).contains(&more), "{more}");
    }

    /// The time belongs to the program that made the call: a child, the other
    /// side of `_B_SUPER`, an interrupt in the middle of a long call. In units
    /// of 500 cycles; the last number counts the calls of the interrupt.
    #[test]
    fn time_is_paid_once_wherever_the_program_goes_on() {
        const ORACLE: [u32; 7] = [446, 6_370, 165, 3_417, 13_648, 13_764, 54];
        let file = include_bytes!("../../../tests/guest/time/nest.x");
        let table = words(&timed_table(file, "nest", b"NEST"));
        assert_eq!(table.len(), ORACLE.len());
        for (at, (took, oracle)) in table.iter().zip(ORACLE).enumerate() {
            let apart = took.abs_diff(oracle);
            assert!(apart <= (oracle / 20).max(4), "{at}: {took} for {oracle}");
        }
    }

    /// The time that a call takes does not keep the host waiting: the end is
    /// looked for while it passes.
    #[test]
    fn calls_that_take_long_can_be_ended() {
        use std::time::{Duration, Instant};

        // The graphics on, and then `_CIRCLE` with a radius of 2,000 again and
        // again.
        const PROGRAM: [u16; 21] = [
            0x7010, 0x7204, 0x4E4F, // `_CRTMOD` 4
            0x203C, 0x0000, 0x0090, 0x4E4F, // `_G_CLR_ON`
            0x43FA, 0x000C, 0x203C, 0x0000, 0x00BB, 0x4E4F, 0x60F2, // `_CIRCLE`, once more
            256, 256, 2_000, 3, 0, 360, 256,
        ];
        let file: Vec<u8> = PROGRAM.iter().flat_map(|word| word.to_be_bytes()).collect();
        for policy in [TimePolicy::Accelerated, TimePolicy::Fidelity] {
            for cancelled in [false, true] {
                let mut machine = start(
                    &file,
                    Kind::R,
                    FontSource::Minimal,
                    Vec::new(),
                    GuestMemory::default(),
                    test_cpu(),
                )
                .unwrap();
                machine.service.policy = policy;
                let end = Instant::now() + Duration::from_millis(300);
                let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let control = Control {
                    cancel: Some(std::sync::Arc::clone(&flag)),
                    deadline: (!cancelled).then_some(end),
                    ..Control::default()
                };
                if cancelled {
                    std::thread::spawn(move || {
                        std::thread::sleep(end.saturating_duration_since(Instant::now()));
                        flag.store(true, std::sync::atomic::Ordering::Relaxed);
                    });
                }
                let (ended, usage) = follow(&mut machine, &[], &control, &mut |_| {}, None);
                let late = end.elapsed();
                let wanted = if cancelled {
                    RunError::Cancelled
                } else {
                    RunError::Late
                };
                assert_eq!(ended, Err(wanted), "{policy:?} {usage:?}");
                assert!(late < Duration::from_secs(1), "{late:?} {policy:?}");
            }
        }
    }

    /// The time of a call is found without reading a device, which the reading
    /// may change (the SCC here).
    #[test]
    fn a_string_in_a_device_is_read_by_the_call_alone() {
        let file = include_bytes!("../../../tests/guest/time/ahead.x");
        let timed = timed_table(file, "ahead-timed", b"AHAD");
        let (plain, _) = dos_table(file, "ahead", b"AHAD");
        assert_eq!(timed, plain);
    }

    /// The turns of a loop in 60 pictures, alone and with calls that show text
    /// or ask the time, and the interrupts of a timer meanwhile. An interrupt
    /// comes in the middle of a call that takes long.
    #[test]
    fn a_program_gets_as_much_done_as_on_the_oracle() {
        const ORACLE: [(u32, u32); 5] = [
            (83_390, 216),
            (3_971, 216),
            (143, 218),
            (89, 216),
            (9_105, 216),
        ];
        let file = include_bytes!("../../../tests/guest/time/speed.x");
        let table = words(&timed_table(file, "speed", b"SPED"));
        for (at, (turns, ticks)) in ORACLE.into_iter().enumerate() {
            let slower = f64::from(turns) / f64::from(table[at * 2]);
            assert!((1.0..1.06).contains(&slower), "{at}: {slower}");
            assert!(table[at * 2 + 1].abs_diff(ticks) <= 3, "{at}");
        }
    }

    /// For work on a guest: run XNR_GUEST until XNR_MARK, and have its table
    /// written to XNR_DUMP_TVRAM.
    #[test]
    #[ignore]
    fn guest_from_the_environment() {
        let name = |key: &str| std::env::var(key).unwrap();
        let file = std::fs::read(name("XNR_GUEST")).unwrap();
        let mark = name("XNR_MARK").into_bytes().try_into().unwrap();
        let programs = std::env::var("XNR_PROGRAMS").ok();
        let drives = std::env::var("XNR_DRIVES").map_or(1, |text| text.parse().unwrap());
        // Key codes in hexadecimal; without them, space.
        let keys = std::env::var("XNR_KEYS").unwrap_or("35 b5".to_string());
        let code = |text| u8::from_str_radix(text, 16).unwrap();
        let keys: Vec<u8> = keys.split_whitespace().map(code).collect();
        let tag = std::env::var("XNR_TAG").unwrap_or("guest".to_string());
        let font = std::env::var("XNR_CGROM").map_or(FontSource::Minimal, |path| {
            FontSource::user(std::fs::read(path).unwrap())
        });
        if std::env::var("XNR_DISK").is_ok() {
            disk_table(&file, &tag, &mark);
            return;
        }
        if std::env::var("XNR_FIDELITY").is_ok() {
            timed_table(&file, &tag, &mark);
            return;
        }
        table_with(
            font,
            &file,
            &tag,
            &mark,
            drives,
            programs.as_deref().map(std::path::Path::new),
            &keys,
        );
    }

    /// Files on a disk image, and what they leave in its FAT, its folders and
    /// its data. The digests are of the tables M0 gives with a blank disk in
    /// drive B.
    fn on_a_disk(file: &[u8], name: &str, marker: &[u8; 4], digest: &str) {
        let (table, image) = disk_table(file, name, marker);
        assert_eq!(xnr_iocs::sha256_hex(&table), digest);
        // What the guest wrote is in the file of the host.
        assert_ne!(image, blank_disk());
    }

    #[test]
    fn files_on_a_disk_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/disk/files.x");
        let digest = "69cc8d2a17a0c7dfe29cf6fb3ba790610f8c93621f7ff9c0a80a035f1e4dd2b1";
        on_a_disk(file, "disk-files", b"DISK", digest);
    }

    #[test]
    fn a_full_disk_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/disk/full.x");
        let digest = "6f68497166dee661ccbf8aa70ea6d7abbca240c38a4189bcecfa83ac493ea937";
        on_a_disk(file, "disk-full", b"FULL", digest);
    }

    #[test]
    fn sectors_below_the_files_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/disk/raw.x");
        let digest = "aa0f3431c451e175113675d4467249764394f3ae0edd54a25d46b457d7765616";
        on_a_disk(file, "disk-raw", b"RAWD", digest);
    }

    #[test]
    fn sectors_by_iocs_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/disk/sectors.x");
        let digest = "bdcfa1c67d3811f260dd86861511eb9cafa514f8aa538d099e13d952907ca1a6";
        on_a_disk(file, "disk-sectors", b"SECT", digest);
    }

    /// Files on the parts of a hard disk, one with a FAT of 16 bits and one of
    /// 12, and what they leave there. The digests are of the tables M0 gives
    /// (`tools/oracle/hard_disk.py`).
    #[test]
    fn files_on_a_hard_disk_match_the_oracle() {
        let wide = include_bytes!("../../../tests/guest/disk/hard.x");
        let narrow = include_bytes!("../../../tests/guest/disk/hard12.x");
        let mut seen = Vec::new();
        for (file, name, marker, digest) in [
            (
                &wide[..],
                "hard",
                b"HARD",
                "244bf76807ad866d9e2aae470ffeec5db9e04b9e0336e1b1d69f0090460a362c",
            ),
            (
                &narrow[..],
                "hard12",
                b"HRDN",
                "6a5a322d8e372e8761bed28f6d672343fb5f8c6506b5da952f88e3a5a11f7a29",
            ),
        ] {
            let (table, image) = hard_disk_table(false, file, name, marker);
            if let Ok(folder) = std::env::var("XNR_DUMP_TVRAM") {
                std::fs::write(format!("{folder}/{name}-m3.hdf"), &image).unwrap();
            }
            // On SCSI, seen on XEiJ (tools/oracle/xeij_scsi.py), all is the same
            // but `_DRVCTRL` 9, 16 and 255.
            let mut there = table.clone();
            for place in 11..14 {
                there[place * 4..][..4].copy_from_slice(&0xFF_u32.to_be_bytes());
            }
            let same = hard_disk_table(true, file, name, marker) == (there, image);
            assert!(same, "{name} on SCSI");
            seen.push((name, xnr_iocs::sha256_hex(&table), digest));
        }
        for (name, table, digest) in seen {
            assert_eq!(table, digest, "{name}");
        }
    }

    /// What drivers are asked, and what the calls make of their answers: a
    /// device of characters, one in the place of AUX, a disk, and several.
    #[test]
    fn device_drivers_match_the_oracle() {
        macro_rules! file {
            ($name:literal) => {
                &include_bytes!(concat!("../../../tests/guest/driver/", $name))[..]
            };
        }
        fn table(
            guest: &[u8],
            name: &str,
            marker: &[u8; 4],
            files: &[(&str, &[u8])],
            lines: &[&str],
        ) -> String {
            xnr_iocs::sha256_hex(&driver_table(guest, name, marker, files, lines))
        }
        let (chr, aux) = (
            ("CHR.SYS", file!("chr.sys")),
            ("AUXD.SYS", file!("auxd.sys")),
        );
        let blk = ("BLK.SYS", file!("blk.sys"));
        // In the place of the console, and what a request has in it when
        // another driver was asked in the middle.
        let nest = ("NEST.SYS", file!("nest.sys"));
        let nested: (&[_], &[_]) = (&[aux, nest], &["\\AUXD.SYS", "\\NEST.SYS"]);
        let chr_only: (&[_], &[_]) = (&[chr], &["\\CHR.SYS"]);
        for (guest, part, (files, lines), m0) in [
            (
                file!("char3.x"),
                b'3',
                chr_only,
                "fad80b977068472a03cf2d32039796ff51b0ff831aa0a4e7ac92e62cf399fc27",
            ),
            (
                file!("char4.x"),
                b'4',
                chr_only,
                "5d505e28d43a3aa809dc213e0f3597b0108437abc49695fe136732122337c5ca",
            ),
            (
                file!("char5.x"),
                b'5',
                chr_only,
                "899e04eac284d96318ff17e3424d6a0aabde59b5355c1fa7db03f27322481b7f",
            ),
            (
                file!("char6.x"),
                b'6',
                chr_only,
                "6f7a9b0ab242f065a710e7fc6829e93fec5f8169f1b2fac7f91525598ab2675b",
            ),
            (
                file!("char7.x"),
                b'7',
                chr_only,
                "ab029f58fdf9ad11adb189c24d7c4287372dc2e76d5710dd3db58abd428f371f",
            ),
            (
                file!("char8.x"),
                b'8',
                nested,
                "d1efcb05b9806b7424b21376c1c8ff717dd05d84b1a5ef5edb1159071b1c4b96",
            ),
            (
                file!("char9.x"),
                b'9',
                nested,
                "65c66a46c9750b6a69fa9684acc7d1b713341c62ee590d68fe6ab6c1e02f5c9e",
            ),
        ] {
            let name = format!("char{}", part - b'0');
            let marker = [b'C', b'H', b'A', part];
            let seen = table(guest, &name, &marker, files, lines);
            assert_eq!(seen, m0, "{name}");
        }
        let seen = table(file!("block3.x"), "block3", b"BLK3", &[blk], &["\\BLK.SYS"]);
        assert_eq!(
            seen,
            "a61cc6f569f1c9f1effc63dacd2f6ec18353dafb78a6d0973bd6fe48d3487942"
        );
        let seen = table(
            file!("char1.x"),
            "char1",
            b"CHA1",
            &[chr],
            &["\\CHR.SYS /a1 test"],
        );
        assert_eq!(
            seen,
            "2dd46f180ccacddaf9298e57bad88e003b616b5ede07fd3bab42ee9199b2222e"
        );
        // The name of the device in `_GET_FCB_ADR`.
        let named = include_bytes!("../../../tests/guest/sx/calls7.x");
        assert_eq!(
            table(named, "calls7", b"SXW7", &[chr], &["\\CHR.SYS"]),
            "26a976b790cea9524df67043edd5fc75967bbe24d8d66273e56c50e96eb21b3c"
        );
        let seen = table(file!("char2.x"), "char2", b"CHA2", &[aux], &["\\AUXD.SYS"]);
        assert_eq!(
            seen,
            "41358a3de06ce0409d0b9296996156ae6ef3b22f6f01a8325b1b0dafe3b46a3d"
        );
        let seen = table(
            file!("block1.x"),
            "block1",
            b"BLK1",
            &[blk],
            &["\\BLK.SYS /x"],
        );
        assert_eq!(
            seen,
            "70f2630d949c6144abec998711b724878fd3afb001efbdd2c7455fba3df40b9d"
        );
        let files = [
            chr,
            ("TWO.SYS", file!("two.sys")),
            ("BAD.SYS", file!("bad.sys")),
            ("TWIN.SYS", file!("twin.sys")),
            aux,
        ];
        let lines = files.map(|(name, _)| format!("\\{name}"));
        let lines = lines.each_ref().map(|line| &line[..]);
        let seen = table(file!("chain1.x"), "chain1", b"CHN1", &files, &lines);
        assert_eq!(
            seen,
            "f3b67176062460c9d0497fc6cd022d362a96e5bb1dbe07cb7bed6e19e18e9158"
        );
    }

    /// `_DRVCTRL` and `_GETDPB`.
    #[test]
    fn the_control_of_a_drive_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/disk/control.x");
        let digest = "38afb6b39f0b2a947aac56b19908e72f63fc2e682b1087d35cc3525179afc29e";
        let (table, _) = disk_table(file, "disk-control", b"DCTR");
        assert_eq!(xnr_iocs::sha256_hex(&table), digest);
    }

    /// Clusters that lead back or end too soon, attributes that change what an
    /// entry is, and patterns in the folders of a path.
    #[test]
    fn a_damaged_disk_matches_the_oracle() {
        let file = include_bytes!("../../../tests/guest/disk/broken.x");
        let digest = "faf069db01d5259a2689ec25c88eec21341ecbbe5c7319c0177ed1cceea2f242";
        on_a_disk(file, "disk-broken", b"BROK", digest);
    }

    /// What names are taken, how files open, and what protects them.
    #[test]
    fn names_and_protection_match_the_oracle() {
        let file = include_bytes!("../../../tests/guest/dos/names.x");
        let (table, left) = dos_table(file, "names", b"NAME");
        assert_eq!(left, 0);
        assert_eq!(
            xnr_iocs::sha256_hex(&table),
            "9fa3fb16441bcf512f427910cb27f20269366f62d577adaa463af89b99cf5a88"
        );
    }

    /// The guests of the second reviewer (2026-12-18), for files, searches,
    /// families of processes, programs that stay, and every load mode.
    #[test]
    fn the_second_review_guests_match_the_oracle() {
        let guests: [(&str, &[u8], &[u8; 4], &str); 9] = [
            (
                "agent-g1",
                include_bytes!("../../../tests/guest/review/agent/g1.x"),
                b"AGR1",
                "1d395774b0659f598565ca2984aef5aff7de6e485c197a43463b54827d433570",
            ),
            (
                "agent-g3",
                include_bytes!("../../../tests/guest/review/agent/g3.x"),
                b"AGR3",
                "bc7e216f8dc78e37c18a0e391e340cd55ef71d473c970ba0194e1e2ff2d111f0",
            ),
            (
                "agent-g4",
                include_bytes!("../../../tests/guest/review/agent/g4.x"),
                b"AGR4",
                "744a3a93f7ab728ab18a4193a42875d1a0a8715a21212b6fdc87df300b92e825",
            ),
            (
                "agent-g5",
                include_bytes!("../../../tests/guest/review/agent/g5.x"),
                b"AGR5",
                "878bca1a3291ec3248cd35f7a4180d2d0169b13d1afc3ea8923ecb68b9885296",
            ),
            (
                "agent-g7",
                include_bytes!("../../../tests/guest/review/agent/g7.x"),
                b"AGR7",
                "fb5305ddd87a98a8341347dc80b4f5d799ce32477e85cb5c8b5a1188a5a72f9a",
            ),
            (
                "agent-h1",
                include_bytes!("../../../tests/guest/review/agent/h1.x"),
                b"AHR1",
                "01c9886b8fa056aa7327d74a0ef9b69291a1cdf3ca69e1e968649be662486334",
            ),
            (
                "agent-h2",
                include_bytes!("../../../tests/guest/review/agent/h2.x"),
                b"AHR2",
                "19bf564107f755bd4b8dbcb1b21dbd21fac88327c622fc7a4083bd5bffc7932a",
            ),
            (
                "agent-h3",
                include_bytes!("../../../tests/guest/review/agent/h3.x"),
                b"AHR3",
                "d1db94a5cf3e7bf48869a083758d502b4c63fe88047e4b8aaf4cef4f0a2ec785",
            ),
            (
                "agent-h4",
                include_bytes!("../../../tests/guest/review/agent/h4.x"),
                b"AHR4",
                "35c9cae07357e78c6170bb821696d5529e42170c0869099e2c304ba8f59d4edf",
            ),
        ];
        for (name, file, mark, oracle) in guests {
            let (table, _) = dos_table(file, name, mark);
            assert_eq!(xnr_iocs::sha256_hex(&table), oracle, "{name}");
        }
    }

    #[test]
    fn txline_drawmode_and_z_loader_work() {
        // 1. Build a .Z executable (magic 0x601A, flag 0xFFFF, text + data + bss):
        //    - Calls IOCS $B0 (_DRAWMODE): query -> 0, set 2 -> 0, query -> 2, set 0 -> 2
        //    - Calls IOCS $D5 (_TXLINE) on plane 2: (0, 0), dx=8, dy=4, pattern=0x00FF
        //    - Calls FE $FE0C (_RANDOMIZE), $FE40 (_RND), $FE70 (_FRND)
        //    - Verifies data byte (0x5A) and zeroed bss byte (0x00)
        //    - Exits with 0x5A02 (data byte << 8 | drawmode query result)
        let mut text = Vec::<u8>::new();
        let emit16 = |buf: &mut Vec<u8>, w: u16| buf.extend_from_slice(&w.to_be_bytes());
        let emit32 = |buf: &mut Vec<u8>, l: u32| buf.extend_from_slice(&l.to_be_bytes());

        // _DRAWMODE(2): d0 = $B0, d1 = 2, trap #15
        emit16(&mut text, 0x203C);
        emit32(&mut text, 0x0000_00B0);
        emit16(&mut text, 0x7202); // moveq #2, d1
        emit16(&mut text, 0x4E4F); // trap #15
                                   // _DRAWMODE(-1): query -> d0 = 2, save in d3
        emit16(&mut text, 0x203C);
        emit32(&mut text, 0x0000_00B0);
        emit16(&mut text, 0x72FF); // moveq #-1, d1
        emit16(&mut text, 0x4E4F); // trap #15
        emit16(&mut text, 0x3600); // move.w d0, d3
                                   // _RANDOMIZE(42), _RND, _FRND
        emit16(&mut text, 0x702A); // moveq #42, d0
        emit16(&mut text, 0xFE0C);
        emit16(&mut text, 0xFE40);
        emit16(&mut text, 0xFE70);
        // _TXLINE ($D5): a1 -> block in data section (at offset 0x3C from start)
        let lea_disp_at = text.len() + 2;
        emit16(&mut text, 0x43FA);
        emit16(&mut text, 0); // patched below
        emit16(&mut text, 0x203C);
        emit32(&mut text, 0x0000_00D5);
        emit16(&mut text, 0x4E4F);
        // Read data_byte and bss_byte (patched below)
        emit16(&mut text, 0x4240); // clr.w d0
        let data_disp_at = text.len() + 2;
        emit16(&mut text, 0x103A);
        emit16(&mut text, 0); // move.b data_byte(pc), d0
        emit16(&mut text, 0xE148); // lsl.w #8, d0
        let bss_disp_at = text.len() + 2;
        emit16(&mut text, 0x103A);
        emit16(&mut text, 0); // move.b bss_byte(pc), d0 (0x00 from bss)
        emit16(&mut text, 0x8043); // or.w d3, d0 -> 0x5A02
        emit16(&mut text, 0x3F00); // move.w d0, -(sp)
        emit16(&mut text, 0xFF4C); // _EXIT2

        let text_len = text.len();
        let data_byte_off = text_len + 12;
        let bss_byte_off = text_len + 16;
        let patch = |buf: &mut [u8], disp_at: usize, target: usize| {
            let disp = (target as i16 - disp_at as i16).to_be_bytes();
            buf[disp_at] = disp[0];
            buf[disp_at + 1] = disp[1];
        };
        patch(&mut text, lea_disp_at, text_len);
        patch(&mut text, data_disp_at, data_byte_off);
        patch(&mut text, bss_disp_at, bss_byte_off);

        let mut data = Vec::<u8>::new();
        // 0x38: _TXLINE block: plane=2, x=0, y=0, dx=8, dy=4, pattern=0x00FF
        for w in [2u16, 0, 0, 8, 4, 0x00FF] {
            emit16(&mut data, w);
        }
        // 0x44: data byte 0x5A + 3 pad bytes
        data.extend_from_slice(&[0x5A, 0, 0, 0]);
        assert_eq!(data.len(), 0x10);

        let mut zfile = Vec::new();
        emit16(&mut zfile, 0x601A);
        emit32(&mut zfile, text.len() as u32);
        emit32(&mut zfile, data.len() as u32);
        emit32(&mut zfile, 0x10); // bss
        emit32(&mut zfile, 0);
        emit32(&mut zfile, 0);
        emit32(&mut zfile, 0);
        emit16(&mut zfile, 0xFFFF); // no-reloc flag
        zfile.extend_from_slice(&text);
        zfile.extend_from_slice(&data);

        let mut on = start(
            &zfile,
            Kind::Z,
            FontSource::Minimal,
            Vec::new(),
            GuestMemory::default(),
            test_cpu(),
        )
        .expect("start .Z");
        let exit_code = loop {
            match step_m3(
                &mut on.cpu,
                &mut on.bus,
                &mut on.service,
                (on.table, on.slot),
                PLAIN_WAIT,
            ) {
                M3Step::Exited(code) => break code,
                M3Step::Continue | M3Step::Answered | M3Step::Waiting => {}
                M3Step::Failed(err) => panic!("unexpected failure: {err:?}"),
            }
        };
        assert_eq!(exit_code, 0x5A02);

        // Verify _TXLINE drew exact M0 pixels on TVRAM plane 2 (0x00E4_0000):
        // row 0: 0xC0, row 1: 0x30, row 2: 0x0C, row 3: 0x03, row 4: 0x00
        let p2 = 0x00E4_0000u32;
        for (row, expected) in [0xC0u8, 0x30, 0x0C, 0x03, 0x00].into_iter().enumerate() {
            let actual = on.bus.read_byte(GuestAddr(p2 + row as u32 * 128)).unwrap();
            assert_eq!(actual, expected, "row {row}");
        }

        // Verify .Z loader rejects flag == 0 and bad magic
        let mut bad_flag = zfile.clone();
        bad_flag[0x1A] = 0;
        bad_flag[0x1B] = 0;
        assert!(start(
            &bad_flag,
            Kind::Z,
            FontSource::Minimal,
            Vec::new(),
            GuestMemory::default(),
            test_cpu(),
        )
        .is_err());
    }

    /// The guests of the oracle on the processors of the X68030 and of the
    /// boards, the 68060 ones too: what they see is what they see on the 68000.
    /// Left out are the tables that count time or instructions (the clock of
    /// these is 25 MHz, and a 68030 takes fewer cycles for most instructions).
    #[test]
    fn the_oracle_tables_are_the_same_on_a_68030_and_a_68040() {
        let tests: &[(&str, fn())] = &[
            (
                "a_picture_between_edges_matches_the_oracle",
                a_picture_between_edges_matches_the_oracle,
            ),
            (
                "a_resident_program_matches_the_oracle",
                a_resident_program_matches_the_oracle,
            ),
            (
                "a_string_in_a_device_is_read_by_the_call_alone",
                a_string_in_a_device_is_read_by_the_call_alone,
            ),
            (
                "bound_programs_match_the_oracle",
                bound_programs_match_the_oracle,
            ),
            (
                "breaks_in_the_console_match_the_oracle",
                breaks_in_the_console_match_the_oracle,
            ),
            (
                "calls_inside_hooks_and_keys_match_the_oracle",
                calls_inside_hooks_and_keys_match_the_oracle,
            ),
            (
                "calls_inside_interrupts_and_callbacks_match_the_oracle",
                calls_inside_interrupts_and_callbacks_match_the_oracle,
            ),
            (
                "calls_sent_on_by_a_hook_match_the_oracle",
                calls_sent_on_by_a_hook_match_the_oracle,
            ),
            (
                "calls_that_wait_are_counted_as_on_the_oracle",
                calls_that_wait_are_counted_as_on_the_oracle,
            ),
            (
                "devices_by_name_match_the_oracle",
                devices_by_name_match_the_oracle,
            ),
            (
                "drawing_on_joined_planes_matches_the_oracle",
                drawing_on_joined_planes_matches_the_oracle,
            ),
            (
                "drives_names_and_variables_match_the_oracle",
                drives_names_and_variables_match_the_oracle,
            ),
            (
                "files_on_a_hard_disk_match_the_oracle",
                files_on_a_hard_disk_match_the_oracle,
            ),
            (
                "files_on_a_host_folder_match_the_oracle",
                files_on_a_host_folder_match_the_oracle,
            ),
            (
                "keys_through_dos_match_the_oracle",
                keys_through_dos_match_the_oracle,
            ),
            (
                "lines_and_files_for_the_console_match_the_oracle",
                lines_and_files_for_the_console_match_the_oracle,
            ),
            (
                "lines_are_edited_as_on_the_oracle",
                lines_are_edited_as_on_the_oracle,
            ),
            (
                "lone_bytes_to_the_video_devices_follow_the_documents",
                lone_bytes_to_the_video_devices_follow_the_documents,
            ),
            (
                "memory_blocks_match_the_oracle",
                memory_blocks_match_the_oracle,
            ),
            (
                "more_dos_calls_match_the_oracle",
                more_dos_calls_match_the_oracle,
            ),
            ("moving_on_goes_where_m0_goes", moving_on_goes_where_m0_goes),
            (
                "names_and_protection_match_the_oracle",
                names_and_protection_match_the_oracle,
            ),
            (
                "nothing_answers_where_there_is_no_device",
                nothing_answers_where_there_is_no_device,
            ),
            (
                "numbers_as_text_match_the_oracle",
                numbers_as_text_match_the_oracle,
            ),
            (
                "parents_and_children_match_the_oracle",
                parents_and_children_match_the_oracle,
            ),
            (
                "patterns_of_files_match_the_oracle",
                patterns_of_files_match_the_oracle,
            ),
            (
                "program_files_match_the_oracle",
                program_files_match_the_oracle,
            ),
            ("sprites_match_the_oracle", sprites_match_the_oracle),
            (
                "text_conversion_and_fevarg_match_the_oracle",
                text_conversion_and_fevarg_match_the_oracle,
            ),
            (
                "the_calls_for_the_video_registers_match_the_oracle",
                the_calls_for_the_video_registers_match_the_oracle,
            ),
            (
                "the_calls_take_the_time_of_the_oracle",
                the_calls_take_the_time_of_the_oracle,
            ),
            (
                "the_characters_a_program_makes_match_the_oracle",
                the_characters_a_program_makes_match_the_oracle,
            ),
            (
                "the_control_of_a_drive_matches_the_oracle",
                the_control_of_a_drive_matches_the_oracle,
            ),
            (
                "the_environment_of_a_process_matches_the_oracle",
                the_environment_of_a_process_matches_the_oracle,
            ),
            (
                "the_first_function_keys_match_the_oracle",
                the_first_function_keys_match_the_oracle,
            ),
            (
                "the_floating_point_of_games_matches_the_oracle",
                the_floating_point_of_games_matches_the_oracle,
            ),
            (
                "the_free_space_of_drives_matches_the_oracle",
                the_free_space_of_drives_matches_the_oracle,
            ),
            (
                "the_gaps_of_the_devices_are_empty_but_for_the_io_controller",
                the_gaps_of_the_devices_are_empty_but_for_the_io_controller,
            ),
            (
                "the_kind_of_a_program_matches_the_oracle",
                the_kind_of_a_program_matches_the_oracle,
            ),
            (
                "the_places_of_files_match_the_oracle",
                the_places_of_files_match_the_oracle,
            ),
            (
                "the_review_guest_for_files_matches_the_oracle",
                the_review_guest_for_files_matches_the_oracle,
            ),
            (
                "the_review_guest_for_processes_matches_the_oracle",
                the_review_guest_for_processes_matches_the_oracle,
            ),
            (
                "the_second_review_guests_match_the_oracle",
                the_second_review_guests_match_the_oracle,
            ),
            (
                "the_stack_of_the_user_matches_the_oracle",
                the_stack_of_the_user_matches_the_oracle,
            ),
            (
                "the_text_of_a_key_matches_the_oracle",
                the_text_of_a_key_matches_the_oracle,
            ),
            (
                "what_the_guest_writes_itself_is_what_the_calls_see",
                what_the_guest_writes_itself_is_what_the_calls_see,
            ),
        ];
        for model in [
            CpuModel::Mc68ec030,
            CpuModel::Mc68030,
            CpuModel::Mc68040,
            CpuModel::Mc68060,
            CpuModel::Mc060Turbo,
        ] {
            let mut failed = Vec::new();
            for (name, test) in tests {
                // The resident program counts vertical blanks while it runs,
                // and at 50 MHz a 68060 is done before the first. At 25 MHz
                // its table is the oracle's.
                if model.is_060() && *name == "a_resident_program_matches_the_oracle" {
                    continue;
                }
                if std::panic::catch_unwind(|| on_cpu(model, *test)).is_err() {
                    failed.push(*name);
                }
            }
            assert!(failed.is_empty(), "{model:?}: {failed:?}");
        }
    }

    /// The hooks of DOS calls on a wide processor. The one note that differs
    /// is how much `_SUPER_JSR` puts on the supervisor stack: its frame has the
    /// format word, 2 bytes more than on the 68000.
    #[test]
    fn hooks_of_dos_calls_on_a_68030_have_the_larger_frame() {
        let guests: [(&str, &[u8; 4], &[u8]); 3] = [
            (
                "hooks1",
                b"HOO1",
                include_bytes!("../../../tests/guest/resident/hooks1.x"),
            ),
            (
                "hooks2",
                b"HOO2",
                include_bytes!("../../../tests/guest/resident/hooks2.x"),
            ),
            (
                "hooks3",
                b"HOO3",
                include_bytes!("../../../tests/guest/resident/hooks3.x"),
            ),
        ];
        for model in [CpuModel::Mc68ec030, CpuModel::Mc68040, CpuModel::Mc68060] {
            for (name, marker, file) in guests {
                let (on_68000, _) = dos_table(file, name, marker);
                let mut wide = Vec::new();
                on_cpu(model, || wide = dos_table(file, name, marker).0);
                assert_eq!(on_68000.len(), wide.len(), "{name}");
                let differ: Vec<_> = on_68000
                    .chunks(4)
                    .zip(wide.chunks(4))
                    .enumerate()
                    .filter(|(_, (a, b))| a != b)
                    .map(|(at, (a, b))| (at, a.to_vec(), b.to_vec()))
                    .collect();
                if name == "hooks3" {
                    let expected = vec![(491, vec![0, 0, 0, 0x18], vec![0, 0, 0, 0x1A])];
                    assert_eq!(differ, expected, "{model:?} {name}");
                } else {
                    assert!(differ.is_empty(), "{model:?} {name}: {differ:?}");
                }
            }
        }
    }

    /// `_SYS_STAT`, `_ROMVER` and the number of the processor at `$0CBC`.
    #[test]
    fn a_program_is_told_which_processor_it_has() {
        const PROGRAM: [u16; 35] = [
            0x7200, 0x203C, 0x0000, 0x00AC, 0x4E4F, 0x2E00, // `_SYS_STAT` 0
            0x7201, 0x203C, 0x0000, 0x00AC, 0x4E4F, 0x2C00, // `_SYS_STAT` 1
            0x203C, 0x0000, 0x008F, 0x4E4F, 0x2A00, // `_ROMVER`
            0x7800, 0x1838, 0x0CBC, // `$0CBC`
            0x41FA, 0x000C, 0x20C7, 0x20C6, 0x20C5, 0x20C4, 0xFF00, // the answers; `_EXIT`
            0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let file: Vec<u8> = PROGRAM.iter().flat_map(|word| word.to_be_bytes()).collect();
        let run = |model: CpuModel| {
            let mut machine = start(
                &file,
                Kind::R,
                FontSource::Minimal,
                Vec::new(),
                GuestMemory::default(),
                model.into(),
            )
            .unwrap();
            let (ended, _) = follow(&mut machine, &[], &Control::default(), &mut |_| {}, None);
            (ended, machine)
        };
        let answers = |model: CpuModel| {
            let (ended, mut machine) = run(model);
            assert_eq!(ended, Ok(0), "{model:?}");
            let mut at = |index: u32| {
                let address = GuestAddr(LOAD_AT + 0x36 + index * 4);
                machine.bus.read_long(address).unwrap()
            };
            [at(0), at(1), at(2), at(3)]
        };
        // The IPL ROM of the X68000 has no `_SYS_STAT`.
        let (ended, mut machine) = run(CpuModel::Mc68000);
        assert!(
            matches!(ended, Err(RunError::Unsupported { detail: 0xAC, .. })),
            "{ended:?}"
        );
        assert_eq!(machine.bus.read_byte(GuestAddr(0x0CBC)).unwrap(), 0);
        // 25 MHz: 250 tenths.
        let cases = [
            (CpuModel::Mc68ec030, 0x00FA_0003),
            (CpuModel::Mc68ec030Fpu, 0x00FA_8003),
            (CpuModel::Mc68030, 0x00FA_C003),
            (CpuModel::Mc68040, 0x00FA_C004),
            // 50 MHz: 500 tenths.
            (CpuModel::Mc68060, 0x01F4_0006),
            (CpuModel::Mc060Turbo, 0x01F4_C006),
        ];
        for (model, status) in cases {
            let [got, caches, version, number] = answers(model);
            assert_eq!(got, status, "{model:?}");
            assert_eq!(caches, 0, "{model:?}");
            assert_eq!(version, 0x1392_1127, "{model:?}");
            assert_eq!(number, u32::from(model.mpu_number()), "{model:?}");
        }
    }
}
