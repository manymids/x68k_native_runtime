//! Native DOS and IOCS calls for the P1 set.
//!
//! Register results follow the M0 probes in `reports/p1-services.md` and
//! `reports/p1-fntadr.md`. The gateway has already left the PC on the next
//! instruction and has not pushed a frame. This code does not pop caller
//! arguments.

use std::collections::VecDeque;

use xnr_abi::{Entry, Interrupt, KeyTrap, Service, ServiceOutcome};
use xnr_cpu::{GatewayCall, M68kCpu};
use xnr_iocs::FontWindow;
use xnr_machine::{CgromInstallError, RamBus, TimePolicy};
use xnr_types::keep::{shape_of, Broken, Keep, Source};
use xnr_types::{keep, GuestAddr};

use crate::clock::Clock;
use crate::console;
use crate::cost::{self, Debts};
use crate::dos::{Answer as DosAnswer, Dos, Stream};
use crate::driver;
use crate::fonts::{MissingFont, Size};
use crate::hook::{self, Kept};
use crate::keyboard::{self, Keyboard};
use crate::layout::{AccessError, Layout, Layouts};
use crate::limits::Control;
use crate::mouse::{self, Caller, Mouse, Watches};
use crate::process::Process;
use crate::run::RunError;
use crate::sound::{self, Sound};
use crate::sprite;
use crate::text::TextScreen;
use crate::vfs;
use crate::video::LAST_MODE;
use crate::watch::Watch;

/// Human68k 3.02, the value `_VERNUM` returned on M0.
/// What `_ROMVER` answers: version 1.1 of 1991-01-11, the ROM of the X68000 XVI,
/// which M0 has.
const ROM_VERSION: u32 = 0x1191_0111;
/// What `_ROMVER` answers on a machine with a 68030 or a 68040: version 1.3
/// of 1992-11-27, the IPL ROM of the X68030, which has `_SYS_STAT`.
const ROM_VERSION_030: u32 = 0x1392_1127;

const VERNUM: u32 = 0x3638_0302;

/// Stop reading a guest string after this many bytes.
const MAX_STRING: usize = 64 * 1024;
/// The bit of SR, and what `_SUPER` says when it is set already.
const SUPERVISOR: u16 = 0x2000;
/// The port of the MFP that shows whether the beam is in the picture.
const PICTURE_PIN: GuestAddr = GuestAddr(0x00E8_8001);
const PICTURE: u8 = 0x10;
const CTRL_C: u8 = 3;
const CTRL_N: u8 = 0x0E;
const CTRL_P: u8 = 0x10;
const CTRL_S: u8 = 0x13;
/// How many calls that wait are kept in mind.
const MOST_WAITS: usize = 32;
const IS_SUPERVISOR: u32 = -26i32 as u32;
/// Text shown between two looks at the end of the run. Clearing the screen for
/// each takes some 30 ms.
const LOOK_EVERY_BYTES: usize = 16;

/// What a call of the console comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Char(u8),
    /// No key, and the call does not wait.
    Nothing,
    /// The end of the file that is handle 0.
    End,
    /// The run is over. What the call returns is seen by nobody.
    Over,
    Value(u32),
    Wait,
    /// CTRL+C, for a call that looks for it.
    Break,
}

/// Where a call was made and its stack, how many pictures are still to come,
/// and whether the one now was seen.
type PictureWait = ((u32, u32), u8, bool);

/// Where a line goes: after the size and the count of a buffer of the guest, or
/// into [`Line::text`]; and whether it is always of the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Editor {
    buffer: Option<u32>,
    size: u8,
    typed: bool,
}

/// What the next character is for a line that is typed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Expects {
    #[default]
    Text,
    /// ESC came.
    Command,
    /// The character to go to in the line before, copying or not. Of one of two
    /// bytes the first may have come.
    Goal { copy: bool, lead: Option<u8> },
}

/// How many bytes the character at a place has. Nothing is behind the end.
fn width(text: &[u8], at: usize) -> usize {
    match text.get(at..) {
        Some([lead, _, ..]) if vfs::is_lead(*lead) => 2,
        Some([_, ..]) => 1,
        _ => 0,
    }
}

/// How far `_GETS` is with its line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Line {
    count: u8,
    /// The line of `_READ`, which the guest does not have before it ends.
    text: Vec<u8>,
    /// What the next character is.
    expects: Expects,
    /// The line before, and how far it is used. It is read when the line begins.
    old: Vec<u8>,
    at: usize,
    begun: bool,
    /// Characters go in before the rest of the line before, not over it.
    insert: bool,
    /// For text that CTRL+S holds: how much of it is shown.
    shown: usize,
}

impl Line {
    /// The width of the next character of the line before.
    fn width(&self) -> usize {
        width(&self.old, self.at)
    }

    /// Begin again, at the start of the line before.
    fn restart(&mut self) {
        self.count = 0;
        self.text.clear();
        self.at = 0;
        self.insert = false;
    }

    /// What was typed so far.
    fn typed(&self, bus: &mut RamBus, editor: Editor) -> Option<Vec<u8>> {
        let Some(buffer) = editor.buffer else {
            return Some(self.text.clone());
        };
        (0..u32::from(self.count))
            .map(|at| {
                let place = buffer.wrapping_add(2 + at);
                bus.read_byte(GuestAddr(place)).ok()
            })
            .collect()
    }

    /// One byte more. There is room for it.
    fn add(&mut self, bus: &mut RamBus, editor: Editor, byte: u8) -> Option<()> {
        if let Some(buffer) = editor.buffer {
            let place = buffer.wrapping_add(2 + u32::from(self.count));
            bus.write_byte(GuestAddr(place), byte).ok()?;
        } else {
            self.text.push(byte);
        }
        self.count += 1;
        Some(())
    }
}

/// Console and font services. The screen state is in guest RAM; `output` is the
/// log of the bytes a program wrote, for the result document.
#[derive(Debug)]
pub struct P1Service {
    pub screen: TextScreen,
    keyboard: Keyboard,
    mouse: Mouse,
    clock: Clock,
    sound: Sound,
    /// Where the calls that wait for a mouse button stand.
    watches: Watches,
    /// Guest address of the mouse cursor's shape.
    arrow: u32,
    pub output: Vec<u8>,
    cgrom_ready: bool,
    /// Files on a host folder, when the run has one.
    dos: Option<Dos>,
    /// Why a call stopped the run, when the guest broke what the call needs.
    stopped: Option<&'static str>,
    /// The call of the console that waits, where it was called and its stack.
    /// When it is made again it goes on: `_KFLUSH` does not forget the keys
    /// again, and `_GETS` keeps the line it has. The first is of a program,
    /// the second of supervisor mode: an interrupt routine that reads the
    /// console leaves the program's call alone.
    waiting: [Option<((u32, u32), Line)>; 2],
    /// Where the calls of DOS stand that wait, each its place and its stack: a
    /// later one is in an interrupt of the one before.
    dos_waits: Vec<(u32, u32)>,
    /// What `_READ` has left of the last line typed.
    typed: VecDeque<u8>,
    /// The line of `_READ` before, which editing takes up.
    last_read: Vec<u8>,
    /// The call that waits for the end of a picture, as in `waiting`.
    pictures: [Option<PictureWait>; 2],
    /// The call that waits, waits for the DMA controller.
    pub(crate) awaits_transfer: bool,
    /// What may end the run, asked while a call shows text.
    control: Control,
    /// Bytes of output the run has left.
    pub(crate) output_left: usize,
    pub(crate) policy: TimePolicy,
    /// Cycles of the last call.
    cost: u64,
    /// How many requests to drivers are under way, one in another.
    pub(crate) depth: u8,
    /// The instructions of drivers that the run has not counted yet.
    pub(crate) driver_steps: u64,
    /// What the run has left: instructions for drivers, and the virtual time at
    /// which it ends.
    pub(crate) steps_left: u64,
    pub(crate) cycles_end: u64,
    /// Why a driver ended the run.
    pub(crate) driver_error: Option<RunError>,
    /// A program ended while a driver ran.
    pub(crate) driver_exit: Option<i32>,
    debts: Debts,
    /// What the last call that was answered costs, for who watches.
    pub(crate) charged: u64,
    pub(crate) watch: Option<Watch>,
    /// Current IOCS `_DRAWMODE` (`$B0`) value.
    draw_mode: u16,
}

keep!(Line {
    count,
    text,
    expects,
    old,
    at,
    begun,
    insert,
    shown
});

impl Keep for Expects {
    fn store(&self, out: &mut Vec<u8>) {
        let (kind, copy, lead): (u8, bool, Option<u8>) = match self {
            Self::Text => (0, false, None),
            Self::Command => (1, false, None),
            Self::Goal { copy, lead } => (2, *copy, *lead),
        };
        (kind, copy, lead).store(out);
    }

    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        *self = match from.read()? {
            (0u8, _, _) => Self::Text,
            (1, _, _) => Self::Command,
            (2, copy, lead) => Self::Goal { copy, lead },
            _ => return Err(Broken),
        };
        Ok(())
    }

    fn shape(&self) -> u64 {
        shape_of("Expects 3", &[])
    }
}

// The state between two instructions, but for DOS (`Dos`). The
// screen, the keyboard, the mouse, the clock and the sound have theirs in guest
// RAM: here they are only places. The rest is the host's own business with the
// run, or is over when a call is.
keep!(P1Service {
    watches, waiting, dos_waits, typed, last_read, pictures, awaits_transfer, cost, debts, charged,
    draw_mode,
} but {
    screen, keyboard, mouse, clock, sound, arrow, output, cgrom_ready, dos, stopped, control,
    output_left, policy, depth, driver_steps, steps_left, cycles_end, driver_error, driver_exit,
    watch,
});

impl Default for P1Service {
    fn default() -> Self {
        let layouts = Layouts::builtin().expect("built-in layout");
        Self::new(&layouts.iocswork).expect("text screen fields")
    }
}

impl Service for P1Service {
    fn serve(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        let answer = self.serve_call(cpu, bus, entry);
        if answer.is_none() {
            // The program ended while a driver ran.
            if let Some(code) = self.driver_exit.take() {
                self.driver_error = None;
                self.stopped = None;
                return Some(ServiceOutcome::Exit { code });
            }
        }
        answer
    }

    fn charge(&mut self, call: GatewayCall, place: (u32, u32)) {
        if self.policy != TimePolicy::Fidelity {
            return;
        }
        let mut cost = match call {
            GatewayCall::Fe { opcode } => cost::real(opcode as u8),
            _ => std::mem::take(&mut self.cost),
        };
        let (dots, runs) = self.screen.graphic.filled.take();
        if dots != 0 {
            cost += cost::flood(dots, runs);
        }
        self.charged = cost::at_10_mhz(cost);
        self.debts.owe(place, self.charged);
    }

    fn owes(&self) -> bool {
        !self.debts.is_empty()
    }

    fn pay(&mut self, place: (u32, u32), most: u64) -> u64 {
        self.debts.pay(place, most)
    }

    fn take_trap(&mut self) -> Option<KeyTrap> {
        self.keyboard.take_trap()
    }

    fn trap_is_over(&mut self, bus: &mut RamBus, state: u32) -> Option<KeyTrap> {
        self.keyboard.trap_is_over(bus, state).ok().flatten()
    }

    fn dos_waits(&mut self, bus: &mut RamBus, place: (u32, u32), waits: Option<u8>) {
        let blocked = waits.is_some();
        let known = self.dos_waits.last() == Some(&place);
        if blocked && !known {
            // A routine that never comes back to its call leaves it here.
            if self.dos_waits.len() == MOST_WAITS {
                self.dos_waits.remove(0);
            }
            self.dos_waits.push(place);
        } else if !blocked && known {
            self.dos_waits.pop();
        } else {
            return;
        }
        match waits {
            Some(low) => hook::count_in(bus, low, 0),
            None => hook::count_out(bus),
        };
    }

    fn take_stop(&mut self) -> Option<&'static str> {
        self.stopped.take()
    }

    /// A guest that has damaged the work only loses the event.
    fn interrupt(&mut self, bus: &mut RamBus, source: Interrupt) -> bool {
        if source == Interrupt::Mouse {
            return self.mouse.interrupt(bus).unwrap_or(false);
        }
        let _ = match source {
            Interrupt::Timer => self
                .clock
                .tick(bus)
                .and_then(|()| self.screen.tick(bus))
                .and_then(|()| self.mouse.tick(bus)),
            Interrupt::Keyboard => self.keyboard.interrupt(bus),
            Interrupt::Mouse => Ok(()),
            Interrupt::Memory => self.sound.memory_ended(bus),
            Interrupt::Samples => self.sound.samples_ended(bus),
        };
        false
    }

    fn mouse_packet(&mut self, bus: &mut RamBus, packet: u32) {
        let _ = self.mouse.take(bus, packet);
    }
}

impl P1Service {
    fn serve_call(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        let GatewayCall::Dos { opcode } = entry.call else {
            return self.answer(cpu, bus, entry);
        };
        // Those that stand twice, as in `answer`.
        let opcode = match opcode {
            0xFF80..=0xFFAF => opcode - 0x30,
            opcode => opcode,
        };
        match driver::device_call(self, opcode, cpu, bus, entry.sp) {
            Ok(None) => {}
            Ok(Some(d0)) => return Some(driver::outcome(cpu, d0)),
            Err(error) => return self.driver_failed(error),
        }
        if !self.dos.as_ref().is_some_and(driver::may_have) {
            return self.answer(cpu, bus, entry);
        }
        let kept = Kept::of(cpu);
        if let Some(dos) = &mut self.dos {
            dos.uncheck();
        }
        loop {
            let answer = self.answer(cpu, bus, entry);
            if let Some(index) = self.dos.as_ref().and_then(Dos::take_stale) {
                // Nothing has been changed yet but the registers.
                kept.put_back(cpu);
                self.stopped = None;
                match driver::refresh(self, cpu, bus, index) {
                    Ok(()) => continue,
                    Err(error) => return self.driver_failed(error),
                }
            }
            return match driver::flush(self, cpu, bus) {
                Ok(true) => answer,
                Ok(false) => {
                    if matches!(answer, Some(ServiceOutcome::Return { .. })) {
                        cpu.set_d(0, vfs::BAD_ACCESS as u32);
                    }
                    answer
                }
                Err(error) => self.driver_failed(error),
            };
        }
    }

    /// The end of a run in the middle of a request.
    fn driver_failed<T>(&mut self, error: RunError) -> Option<T> {
        self.stopped = Some("a driver ended the run");
        self.driver_error.get_or_insert(error);
        None
    }

    fn answer(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        self.awaits_transfer = false;
        self.cost = 0;
        // Human68k 3 has the calls from $FF50 on again from $FF80 on.
        let mut entry = *entry;
        if let GatewayCall::Dos {
            opcode: opcode @ 0xFF80..=0xFFAF,
        } = &mut entry.call
        {
            *opcode -= 0x30;
        }
        let entry = &entry;
        if self.policy == TimePolicy::Fidelity {
            self.screen.graphic.filled.set((0, 0));
            self.cost = self.cost_of(entry, cpu, bus);
        }
        if let GatewayCall::Dos { opcode } = entry.call {
            if let Some(process) = self.process_call(opcode, cpu, bus, entry.sp) {
                return match process {
                    Process::Goes => Some(ServiceOutcome::Return { cost: 0 }),
                    Process::Ended(code) => Some(ServiceOutcome::Exit { code }),
                    Process::Stop(reason) => {
                        self.stopped = Some(reason);
                        None
                    }
                    Process::Unsupported => None,
                };
            }
        }
        match entry.call {
            // A service with no DOS state has one program and no files.
            GatewayCall::Dos { opcode: 0xFF00 } => Some(ServiceOutcome::Exit { code: 0 }),
            GatewayCall::Dos { opcode: 0xFF02 } => self.putchar(cpu, bus, entry),
            GatewayCall::Dos { opcode: 0xFF09 } => self.print(cpu, bus, entry),
            GatewayCall::Dos { opcode: 0xFF30 } => {
                cpu.set_d(0, VERNUM);
                Some(ServiceOutcome::Return { cost: 0 })
            }
            GatewayCall::Dos {
                opcode: opcode @ (0xFF01 | 0xFF06..=0xFF08 | 0xFF0A..=0xFF0C),
            } => self.console_input(opcode, cpu, bus, entry),
            // `_KNJCTRL`: no Japanese input program is there to ask.
            GatewayCall::Dos { opcode: 0xFF22 } => {
                cpu.set_d(0, u32::MAX);
                Some(ServiceOutcome::Return { cost: 0 })
            }
            GatewayCall::Dos { opcode: 0xFF20 } => self.super_mode(cpu, bus, entry),
            GatewayCall::Dos { opcode: 0xFF21 } => self.function_keys(cpu, bus, entry.sp),
            GatewayCall::Dos { opcode: 0xFF23 } => self.console(cpu, bus, entry.sp),
            GatewayCall::Dos { opcode: 0xFF24 } => self.key_control(cpu, bus, entry.sp),
            GatewayCall::Dos {
                opcode: opcode @ (0xFF1B | 0xFF1C | 0xFF3F),
            } if self.reads_keys(opcode, bus, entry.sp) => {
                self.typed_input(opcode, cpu, bus, entry)
            }
            GatewayCall::Dos {
                opcode: opcode @ (0xFF27 | 0xFF28 | 0xFF2A..=0xFF2D),
            } => self.date_call(opcode, cpu, bus, entry.sp),
            GatewayCall::Dos { opcode: 0xFF4C } => self.exit2(bus, entry.sp),
            GatewayCall::Dos { opcode: 0xFFF5 } => {
                cpu.set_d(0, hook::IN_DOS.0);
                Some(ServiceOutcome::Return { cost: 0 })
            }
            GatewayCall::Dos { opcode: 0xFFF6 } => {
                hook::super_jsr(cpu, bus, entry.sp)?;
                Some(ServiceOutcome::Return { cost: 0 })
            }
            GatewayCall::Dos { opcode } => {
                let outcome = self.file_call(opcode, cpu, bus, entry);
                // `_READ` takes the time of the bytes that it read, not of
                // those that it was asked for: a program may ask for far more
                // than the file has.
                if opcode == 0xFF3F && self.policy == TimePolicy::Fidelity && !self.awaits_transfer
                {
                    if let Some(read) = i32::try_from(cpu.regs().d[0]).ok().filter(|n| *n >= 0) {
                        self.cost = cost::transfer(read as u64);
                    }
                }
                outcome
            }
            GatewayCall::Iocs => match entry.iocs_function {
                Some(0x16) => self.fntadr(cpu, bus),
                Some(0x20) => self.b_putc(cpu, bus),
                Some(0x21) => self.b_print(cpu, bus),
                Some(function) => self.iocs(function, cpu, bus, entry),
                None => None,
            },
            _ => None,
        }
    }
}

impl P1Service {
    fn cost_of(&self, entry: &Entry, cpu: &M68kCpu, bus: &mut RamBus) -> u64 {
        let regs = cpu.regs();
        let mut a = regs.a;
        a[7] = entry.sp;
        let made = cost::Made {
            call: entry.call,
            d: regs.d,
            a,
            place: self.screen.cursor_place(bus).unwrap_or_default(),
            window: self.screen.graphic.window(bus),
        };
        cost::of(&made, bus.ram())
    }

    pub fn new(iocs_work: &Layout) -> Result<Self, AccessError> {
        Ok(Self {
            screen: TextScreen::new(iocs_work)?,
            keyboard: Keyboard::new(iocs_work)?,
            mouse: Mouse::new(iocs_work)?,
            clock: Clock::new(iocs_work)?,
            sound: Sound::new(iocs_work)?,
            watches: Watches::new(),
            arrow: 0,
            output: Vec::new(),
            cgrom_ready: false,
            dos: None,
            stopped: None,
            waiting: [const { None }; 2],
            dos_waits: Vec::new(),
            typed: VecDeque::new(),
            last_read: Vec::new(),
            pictures: [None; 2],
            awaits_transfer: false,
            control: Control::default(),
            output_left: usize::MAX,
            policy: TimePolicy::default(),
            cost: 0,
            depth: 0,
            driver_steps: 0,
            steps_left: u64::MAX,
            cycles_end: u64::MAX,
            driver_error: None,
            driver_exit: None,
            debts: Debts::default(),
            charged: 0,
            watch: None,
            draw_mode: 0,
        })
    }

    /// Give the guest the IOCS work a booted machine has. `arrow` is free
    /// guest RAM for the shape of the mouse cursor, and `nothing` is where the
    /// vectors go that no program has asked for.
    pub fn start(&mut self, bus: &mut RamBus, arrow: u32, nothing: u32) -> Result<(), AccessError> {
        for (index, word) in (0..).zip(mouse::arrow()) {
            bus.write_word(GuestAddr(arrow + index * 2), word)
                .map_err(|_| AccessError::Range)?;
        }
        self.arrow = arrow;
        self.screen.start(bus)?;
        self.keyboard.start(bus, 0)?;
        self.clock.start(bus)?;
        self.sound.start(bus, nothing)?;
        self.mouse.start(bus, arrow)?;
        self.mouse.fit_screen(bus)
    }

    /// Every IOCS call but the few that have a result of their own.
    fn iocs(
        &mut self,
        function: u16,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        let regs = cpu.regs();
        let (d1, d2, a1) = (regs.d[1], regs.d[2], regs.a[1]);
        let done = |cpu: &mut M68kCpu, d0| {
            cpu.set_d(0, d0);
            Some(ServiceOutcome::Return { cost: 0 })
        };
        match function {
            0x00..=0x0E => match self.keyboard.call(function, bus, d1, d2).ok()?? {
                keyboard::Answer::Done(d0) => done(cpu, d0),
                keyboard::Answer::Wait => Some(ServiceOutcome::Block),
            },
            // `_B_INTVCS`: a vector of the CPU, or of IOCS from $100.
            0x80 => {
                let at = GuestAddr((d1 & 0xFFFF) * 4);
                let before = bus.read_long(at).ok()?;
                bus.write_long(at, a1).ok()?;
                done(cpu, before)
            }
            0x81 => self.b_super(cpu, entry),
            0x8E => done(cpu, 0x90),
            0x8F if cpu.model().is_wide() => done(cpu, ROM_VERSION_030),
            0x8F => done(cpu, ROM_VERSION),
            // `_SYS_STAT`, which the IPL ROM of the X68030 has and that of the
            // X68000 does not.
            0xAC if cpu.model().is_wide() => {
                let answer = sys_stat(cpu, bus.clock_mhz(), d1, d2);
                done(cpu, answer)
            }
            0xA0 => done(cpu, crate::text_conv::sftjis(d1)),
            0xA1 => done(cpu, crate::text_conv::jissft(d1)),
            0xA2 => done(cpu, crate::text_conv::akconv(d1)),
            0xA3 => done(cpu, crate::text_conv::rmacnv(bus, d1, a1, regs.a[2])?),
            0xA4 => done(cpu, crate::text_conv::dakjob(bus, a1)?),
            0xA5 => done(cpu, crate::text_conv::hanjob(bus, a1)?),
            0xB0 => {
                let prev = u32::from(self.draw_mode);
                if d1 != u32::MAX {
                    self.draw_mode = d1 as u16;
                }
                done(cpu, prev)
            }
            0xF5 => {
                let answer = self
                    .dos
                    .as_mut()?
                    .scsi_call(bus, [d1, d2, regs.d[3], regs.d[4], regs.d[5], a1])?;
                done(cpu, answer)
            }
            0x40..=0x4E => {
                let registers = (d1, d2, regs.d[3], a1);
                let answer = self.dos.as_mut()?.floppy_call(function, bus, registers)?;
                cpu.set_d(2, answer.d2);
                cpu.set_a(1, answer.a1);
                done(cpu, answer.d0)
            }
            // `_DEFCHR`: any size but 6 and 8 is the large one.
            0x0F => {
                let size = match (d1 >> 16) as u16 {
                    6 => Size::Small,
                    8 => Size::Medium,
                    _ => Size::Large,
                };
                let fonts = self.screen.fonts();
                let defined = fonts.define(bus, d1 as u16, size, a1).ok()?;
                done(cpu, if defined { 0 } else { u32::MAX })
            }
            0x60 | 0x62 | 0x64 | 0x66..=0x6F | 0x82..=0x8D => {
                let before = sound::Registers {
                    d0: regs.d[0],
                    d1,
                    d2,
                    a1,
                    a2: regs.a[2],
                };
                let answer = self
                    .sound
                    .call(function, bus, before, &self.control)
                    .ok()??;
                let (after, outcome) = match answer {
                    sound::Answer::Done(after) => (after, ServiceOutcome::Return { cost: 0 }),
                    sound::Answer::Again(after) => {
                        self.awaits_transfer = true;
                        (after, ServiceOutcome::Block)
                    }
                };
                cpu.set_d(0, after.d0);
                cpu.set_d(1, after.d1);
                cpu.set_d(2, after.d2);
                cpu.set_a(1, after.a1);
                cpu.set_a(2, after.a2);
                Some(outcome)
            }
            // `_JOYGET`: a port as the chip shows it, and 0 for one that is not there.
            0x3B => {
                let held = match d1 as u16 {
                    port @ (0 | 1) => {
                        let at = 0x00E9_A001 + u32::from(port) * 2;
                        u32::from(bus.read_byte(GuestAddr(at)).ok()?)
                    }
                    _ => 0,
                };
                done(cpu, held)
            }
            // Who gets what the mouse sends. D0 keeps the number of the call.
            0x36 => {
                self.mouse.give_to(bus, d1, d2 as u16).ok()?;
                Some(ServiceOutcome::Return { cost: 0 })
            }
            0x50..=0x5F | 0x7F => {
                let reply = self.clock.call(function, bus, [d1, d2, a1]).ok()??;
                cpu.set_d(1, reply.d1);
                cpu.set_d(2, reply.d2);
                cpu.set_a(1, reply.a1);
                done(cpu, reply.d0)
            }
            0x70..=0x7D => {
                let arguments = [d1, d2, a1];
                let caller = Caller {
                    pc: entry.call_pc.0,
                    sp: entry.sp,
                    supervisor: entry.sr & 0x2000 != 0,
                };
                let answer = self
                    .mouse
                    .call(
                        function,
                        bus,
                        arguments,
                        self.arrow,
                        (&mut self.watches, caller),
                    )
                    .ok()??;
                match answer {
                    mouse::Answer::Done(d0) => done(cpu, d0),
                    mouse::Answer::Wait => Some(ServiceOutcome::Block),
                }
            }
            0xC0..=0xCF if self.picture_goes_on(function, d1, bus, entry)? => {
                Some(ServiceOutcome::Block)
            }
            _ => {
                let outcome = self.screen.serve(function, cpu, bus)?;
                if function == 0x10 && d1 as u16 != 0xFFFF && d1 as u8 <= LAST_MODE {
                    self.mouse.fit_screen(bus).ok()?;
                }
                Some(outcome)
            }
        }
    }

    /// Whether a sprite call has to wait for the end of a picture. The call is
    /// made again until it has not.
    fn picture_goes_on(
        &mut self,
        function: u16,
        d1: u32,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<bool> {
        let here = (entry.call_pc.0, entry.sp);
        let mode = usize::from(entry.sr & SUPERVISOR != 0);
        let wanted = match sprite::pictures(function, d1) {
            0 => return Some(false),
            _ if !self.screen.has_sprites(bus).ok()? && function != 0xCF => return Some(false),
            wanted => wanted,
        };
        let (mut left, mut seen) = match self.pictures[mode].take() {
            Some((place, left, seen)) if place == here => (left, seen),
            _ => (wanted, false),
        };
        if bus.read_byte(PICTURE_PIN).ok()? & PICTURE != 0 {
            seen = true;
        } else if seen {
            left -= 1;
            seen = false;
        }
        if left != 0 {
            self.pictures[mode] = Some((here, left, seen));
        }
        Some(left != 0)
    }

    /// Map `window` at `$F00000` and remember which glyphs are substitutes.
    pub fn mount_font(
        &mut self,
        bus: &mut RamBus,
        window: FontWindow,
    ) -> Result<(), CgromInstallError> {
        bus.install_cgrom(window.bytes)?;
        self.screen.fonts_mut().set_missing(window.missing);
        self.cgrom_ready = true;
        Ok(())
    }

    /// Give the run a drive A on a host folder.
    pub fn mount(&mut self, bus: &mut RamBus, dos: Dos) -> Result<(), AccessError> {
        dos.start(bus)?;
        self.dos = Some(dos);
        Ok(())
    }

    pub(crate) fn ended(&self) -> Option<RunError> {
        self.control.ended()
    }

    /// Give the calls that can take long what may end the run.
    pub(crate) fn watch(&mut self, control: &Control, now: u64) {
        self.control = control.clone();
        self.screen.graphic.control = control.clone();
        self.output_left = control.limits.output;
        self.driver_steps = 0;
        self.steps_left = control.limits.steps;
        self.cycles_end = now.saturating_add(control.limits.cycles);
        if let Some(dos) = &mut self.dos {
            dos.control = control.clone();
        }
    }

    pub(crate) fn dos(&self) -> Option<&Dos> {
        self.dos.as_ref()
    }

    pub(crate) fn dos_mut(&mut self) -> Option<&mut Dos> {
        self.dos.as_mut()
    }

    /// The machine's clock, as a DOS date and time.
    pub(crate) fn now(&self, bus: &mut RamBus) -> u32 {
        self.clock.dos_now(bus).unwrap_or(0)
    }

    fn process_call(
        &mut self,
        opcode: u16,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        sp: u32,
    ) -> Option<Process> {
        let now = self.clock.dos_now(bus).ok()?;
        self.dos.as_mut()?.process_call(opcode, cpu, bus, sp, now)
    }

    fn file_call(
        &mut self,
        opcode: u16,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        let now = self.clock.dos_now(bus).ok()?;
        let answer = self.dos.as_mut()?.call(opcode, bus, entry.sp, now)?;
        let d0 = match answer {
            DosAnswer::Done(d0) => d0,
            DosAnswer::Console(bytes, d0) if opcode == 0xFF40 => {
                return match self.show(bus, entry, &bytes)? {
                    Next::Break => self.break_off(cpu, bus, entry),
                    Next::Wait => Some(ServiceOutcome::Block),
                    _ => {
                        cpu.set_d(0, d0 as u32);
                        Some(ServiceOutcome::Return { cost: 0 })
                    }
                };
            }
            DosAnswer::Console(bytes, d0) => {
                self.emit(bus, &bytes)?;
                d0
            }
            DosAnswer::Stop(reason) => {
                self.stopped = Some(reason);
                return None;
            }
        };
        cpu.set_d(0, d0 as u32);
        Some(ServiceOutcome::Return { cost: 0 })
    }

    /// Characters that were shown as substitutes, each once.
    pub fn missing_font(&self) -> Vec<MissingFont> {
        self.screen.fonts().substitutes()
    }

    pub(crate) fn fonts(&self) -> &crate::fonts::Fonts {
        self.screen.fonts()
    }

    /// `_FNTADR`: D0 is the address, D1 the width in dots and the bytes of a
    /// line less one, and D2 the height less one.
    fn fntadr(&mut self, cpu: &mut M68kCpu, bus: &mut RamBus) -> Option<ServiceOutcome> {
        if !self.cgrom_ready {
            return None;
        }
        let code = cpu.regs().d[1] as u16;
        // M0 with IOCS.X takes 0 as 8.
        let size = match cpu.regs().d[2] as u8 {
            0 => Size::Medium,
            size => Size::from_argument(size),
        };
        let shape = self.screen.find_shape(bus, code, size).ok()?;
        cpu.set_d(0, shape.address);
        cpu.set_d(1, (shape.width << 16) | (shape.line_bytes() - 1));
        cpu.set_d(2, shape.height - 1);
        Some(ServiceOutcome::Return { cost: 0 })
    }

    /// Write bytes as `_B_PUTC` does, and return the new position. One byte can
    /// move or clear the whole screen, and one call can have as many as guest
    /// RAM. So when the run is over, the rest is left: the run ends right after
    /// the call, and nobody sees what the call returns.
    fn emit(&mut self, bus: &mut RamBus, bytes: &[u8]) -> Option<u32> {
        for (index, byte) in bytes.iter().enumerate() {
            if index % LOOK_EVERY_BYTES == LOOK_EVERY_BYTES - 1 && self.control.ended().is_some() {
                break;
            }
            self.screen.put(bus, u16::from(*byte)).ok()?;
            self.output.push(*byte);
            // One byte over the limit says that there was more.
            if self.output.len() > self.output_left {
                break;
            }
        }
        self.screen.position(bus).ok()
    }

    fn putchar(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        let word = bus.read_word(GuestAddr(entry.sp)).ok()?;
        self.print_bytes(cpu, bus, entry, &[word as u8])
    }

    fn print(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        let ptr = bus.read_long(GuestAddr(entry.sp)).ok()?;
        let bytes = read_cstr(bus, ptr)?;
        self.print_bytes(cpu, bus, entry, &bytes)
    }

    fn print_bytes(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
        bytes: &[u8],
    ) -> Option<ServiceOutcome> {
        let shown = match self.dos.as_ref().map(Dos::output) {
            None | Some(Stream::Console) => self.show(bus, entry, bytes)?,
            Some(Stream::File) => {
                self.dos.as_mut()?.output_bytes(bytes);
                Next::Nothing
            }
            Some(stream) => {
                let taken = self.send(cpu, bus, stream, bytes)?;
                let d0 = match (taken, bytes.is_empty()) {
                    (false, _) => vfs::BAD_ACCESS as u32,
                    // What M0 leaves there: the number of `_PRINT`.
                    (true, true) => 0x09,
                    (true, false) => 0,
                };
                cpu.set_d(0, d0);
                return Some(ServiceOutcome::Return { cost: 0 });
            }
        };
        match shown {
            Next::Break => self.break_off(cpu, bus, entry),
            Next::Wait => Some(ServiceOutcome::Block),
            _ => {
                cpu.set_d(0, self.screen.position(bus).ok()?);
                Some(ServiceOutcome::Return { cost: 0 })
            }
        }
    }

    /// Bytes for `NUL` or a driver that has the place of the console: one by
    /// one, also when it is raw. `false` when it did not take one.
    fn send(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        stream: Stream,
        bytes: &[u8],
    ) -> Option<bool> {
        let Stream::Driver(header) = stream else {
            return Some(true);
        };
        for byte in bytes {
            match driver::give(self, cpu, bus, header, *byte) {
                Ok(true) => {}
                Ok(false) => return Some(false),
                Err(error) => return self.driver_failed(error),
            }
        }
        Some(true)
    }

    /// Text of `_PUTCHAR`, `_PRINT` and `_WRITE` for the console. After every
    /// character they look at the next key, which leaves the buffer of IOCS for
    /// that: CTRL+C breaks off, and CTRL+S waits for another key, which is lost.
    fn show(&mut self, bus: &mut RamBus, entry: &Entry, bytes: &[u8]) -> Option<Next> {
        if self.dos.is_none() {
            self.emit(bus, bytes)?;
            return Some(Next::Nothing);
        }
        let here = (entry.call_pc.0, entry.sp);
        let mode = usize::from(entry.sr & SUPERVISOR != 0);
        let (mut shown, mut holds) = (0, false);
        // What another call waits with stays.
        if self.waiting[mode]
            .as_ref()
            .is_some_and(|(place, line)| *place == here && line.shown != 0)
        {
            shown = self.waiting[mode].take()?.1.shown;
            holds = true;
        }
        loop {
            if holds {
                match self.next_key(bus, true, true, true)? {
                    Next::Wait => {
                        let line = Line {
                            shown,
                            ..Line::default()
                        };
                        self.waiting[mode] = Some((here, line));
                        return Some(Next::Wait);
                    }
                    Next::Break => return Some(Next::Break),
                    _ => holds = false,
                }
            }
            let Some(byte) = bytes.get(shown) else {
                return Some(Next::Nothing);
            };
            let over =
                shown % LOOK_EVERY_BYTES == LOOK_EVERY_BYTES - 1 && self.control.ended().is_some();
            if over || self.output.len() > self.output_left {
                return Some(Next::Nothing);
            }
            self.emit(bus, &[*byte])?;
            shown += 1;
            match self.next_key(bus, false, false, true)? {
                Next::Break => return Some(Next::Break),
                Next::Char(CTRL_S) => {
                    self.dos.as_ref()?.console.take(bus).ok()?;
                    holds = true;
                }
                _ => {}
            }
        }
    }

    /// CTRL+C in a call of the console: the keys are forgotten, `^C` is shown,
    /// and the program goes on in its handler, with its registers and its stack
    /// as at the call. Without a handler it ends.
    fn break_off(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        self.forget_keys(bus)?;
        self.emit(bus, b"^C\r\n")?;
        self.dos_waits.clear();
        let handler = hook::hooked(bus, 0xFFF1);
        if handler.is_some() {
            hook::give_up(cpu, bus)?;
        }
        hook::clear_in_dos(bus)?;
        if let Some(handler) = handler {
            cpu.set_sr(cpu.regs().sr & 0x2700);
            cpu.set_d(0, u32::from(SUPERVISOR));
            cpu.set_pc(GuestAddr(handler));
            return Some(ServiceOutcome::Return { cost: 0 });
        }
        match self.process_call(0xFFF1, cpu, bus, entry.sp)? {
            Process::Goes => Some(ServiceOutcome::Return { cost: 0 }),
            Process::Ended(code) => Some(ServiceOutcome::Exit { code }),
            Process::Stop(reason) => {
                self.stopped = Some(reason);
                None
            }
            Process::Unsupported => None,
        }
    }

    /// See [`Keyboard::missed`].
    pub(crate) fn key_missed(&self) -> Option<bool> {
        self.keyboard.missed()
    }

    /// Whether a key waits to be taken.
    pub(crate) fn has_keys(&self, bus: &mut RamBus) -> bool {
        let look = self.keyboard.call(0x01, bus, 0, 0);
        let kept = self
            .dos
            .as_ref()
            .is_some_and(|dos| matches!(dos.console.pending(bus), Ok(Some(_))));
        kept || matches!(look, Ok(Some(keyboard::Answer::Done(1..))))
    }

    /// A byte that came from no key, as if one had been pressed.
    pub(crate) fn type_byte(&mut self, bus: &mut RamBus, byte: u8) -> Option<()> {
        let key: u16 = match byte {
            0x1B => 0x01,
            0x08 => 0x0F,
            b'\t' => 0x10,
            b'\r' => 0x1D,
            b' ' => 0x35,
            _ => 0,
        };
        self.keyboard.store(bus, key << 8 | u16::from(byte)).ok()
    }

    pub(crate) fn forget_keys(&mut self, bus: &mut RamBus) -> Option<()> {
        self.dos.as_ref()?.console.forget(bus).ok()?;
        while let keyboard::Answer::Done(1..) = self.keyboard.call(0x01, bus, 0, 0).ok()?? {
            self.keyboard.call(0x00, bus, 0, 0).ok()??;
        }
        Some(())
    }

    /// The next character of the console. A file that is handle 0 has no look
    /// ahead and leaves the keyboard alone, with what DOS has kept of it. So do
    /// `NUL`, which never has any, and a driver.
    fn next_char(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        wait: bool,
        take: bool,
        breaks: bool,
    ) -> Option<Next> {
        match self.dos.as_ref()?.input() {
            Stream::Console => self.next_key(bus, wait, take, breaks),
            Stream::File => self.next_byte(),
            Stream::Nothing => Some(if wait { Next::End } else { Next::Nothing }),
            Stream::Driver(header) => {
                let next = self.next_of_driver(cpu, bus, header, (wait, take, breaks));
                next.or_else(|error| self.driver_failed(error).ok_or(()))
                    .ok()
            }
        }
    }

    /// The same of a driver, with the rules of the keyboard. It is asked before
    /// each character whether it has one.
    fn next_of_driver(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        header: u32,
        (wait, take, breaks): (bool, bool, bool),
    ) -> Result<Next, RunError> {
        const FAILED: Next = Next::Value(vfs::BAD_ACCESS as u32);
        loop {
            let byte = match driver::look(self, cpu, bus, header)? {
                None => return Ok(FAILED),
                Some(0) if wait => return Ok(Next::Wait),
                Some(0) => return Ok(Next::Nothing),
                Some(byte) => byte,
            };
            let passed = breaks && matches!(byte, CTRL_N | CTRL_P);
            let looked_for = self
                .dos
                .as_ref()
                .is_some_and(|dos| dos.looks_for_breaks(bus));
            if byte == CTRL_C && breaks && looked_for {
                return Ok(Next::Break);
            }
            if !take && !passed {
                return Ok(Next::Char(byte));
            }
            match driver::take(self, cpu, bus, header)? {
                None => return Ok(FAILED),
                Some(_) if passed && !wait => return Ok(Next::Nothing),
                Some(_) if passed => {}
                Some(byte) => return Ok(Next::Char(byte)),
            }
        }
    }

    /// The next character of the keyboard. With `breaks` CTRL+C is none, unless
    /// `_BREAKCK` says so.
    fn next_key(&mut self, bus: &mut RamBus, wait: bool, take: bool, breaks: bool) -> Option<Next> {
        let console = self.dos.as_ref()?.console.clone();
        // Keys that give no character are passed over.
        let byte = loop {
            match console.pending(bus).ok()? {
                // CTRL+P and CTRL+N are about a printer. A call that does not
                // wait looks no further.
                Some(CTRL_N | CTRL_P) if breaks => {
                    console.take(bus).ok()?;
                    if !wait {
                        return Some(Next::Nothing);
                    }
                    continue;
                }
                Some(byte) => break byte,
                None => {}
            }
            if !wait {
                if let keyboard::Answer::Done(0) = self.keyboard.call(0x01, bus, 0, 0).ok()?? {
                    return Some(Next::Nothing);
                }
            }
            let word = match self.keyboard.call(0x00, bus, 0, 0).ok()?? {
                keyboard::Answer::Wait => return Some(Next::Wait),
                keyboard::Answer::Done(word) => word as u16,
            };
            let shifts = match self.keyboard.call(0x02, bus, 0, 0).ok()?? {
                keyboard::Answer::Done(shifts) => shifts as u8,
                keyboard::Answer::Wait => return None,
            };
            console.press(bus, word, shifts).ok()?;
        };
        if byte == CTRL_C && breaks && self.dos.as_ref()?.looks_for_breaks(bus) {
            return Some(Next::Break);
        }
        if take {
            console.take(bus).ok()?;
        }
        Some(Next::Char(byte))
    }

    /// The next byte of the file that is handle 0. Bytes of 0 are passed over,
    /// and a file can have any number of them.
    fn next_byte(&mut self) -> Option<Next> {
        loop {
            match self.dos.as_mut()?.input_byte() {
                None => return Some(Next::End),
                Some(0) if self.control.ended().is_some() => return Some(Next::Over),
                Some(0) => {}
                Some(byte) => return Some(Next::Char(byte)),
            }
        }
    }

    /// The calls that read the console: `_GETCHAR` (with an echo), `_INPOUT`,
    /// `_INKEY`, `_GETC`, `_GETS`, `_KEYSNS` and `_KFLUSH`. They take from the
    /// key buffer of IOCS in guest RAM, as IOCS does (IOCS-003).
    fn console_input(
        &mut self,
        opcode: u16,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        let here = (entry.call_pc.0, entry.sp);
        let mode = usize::from(entry.sr & 0x2000 != 0);
        let before = self.waiting[mode]
            .take()
            .filter(|(place, _)| *place == here);
        let mut line = before.map(|(_, line)| line);
        let input = self.dos.as_ref()?.input();
        let from_file = input == Stream::File;
        let mut call = opcode & 0xFF;
        let mut sp = entry.sp;
        if call == 0x0C {
            call = bus.read_word(GuestAddr(sp)).ok()?;
            sp = sp.wrapping_add(2);
            // With a file for handle 0 the keys stay.
            match input {
                _ if line.is_some() => {}
                Stream::Console => self.forget_keys(bus)?,
                Stream::Driver(header) => {
                    if let Err(error) = driver::forget(self, cpu, bus, header) {
                        return self.driver_failed(error);
                    }
                }
                Stream::File | Stream::Nothing => {}
            }
            if !matches!(call, 0x01 | 0x06 | 0x07 | 0x08 | 0x0A) {
                cpu.set_d(0, 0);
                return Some(ServiceOutcome::Return { cost: 0 });
            }
        }
        let answer = match call {
            0x01 | 0x07 | 0x08 => match loop {
                match self.next_char(cpu, bus, true, true, call != 0x07)? {
                    // When nothing looks for it, `_GETC` alone passes it over.
                    Next::Char(CTRL_C) if call == 0x08 && !from_file => {}
                    other => break other,
                }
            } {
                // M0 never comes back from here. A program that reads on finds
                // the end of the file.
                Next::End => Next::Char(0x1A),
                Next::Char(byte) if call == 0x01 => {
                    self.emit_to_handle(cpu, bus, &[byte])?;
                    Next::Char(byte)
                }
                other => other,
            },
            // Only the low byte counts.
            0x06 => match bus.read_word(GuestAddr(sp)).ok()? as u8 {
                0xFF => self.next_char(cpu, bus, false, true, false)?,
                0xFE if from_file => Next::Char(b' '),
                0xFE => self.next_char(cpu, bus, false, false, false)?,
                byte => {
                    self.emit_to_handle(cpu, bus, &[byte])?;
                    Next::Nothing
                }
            },
            0x0B if from_file => Next::Value(0xFFFF_FFFF),
            0x0B => match self.next_char(cpu, bus, false, false, true)? {
                Next::Char(_) => Next::Value(0xFFFF_FFFF),
                other => other,
            },
            _ => {
                let buffer = bus.read_long(GuestAddr(sp)).ok()?;
                let editor = Editor {
                    buffer: Some(buffer),
                    size: bus.read_byte(GuestAddr(buffer)).ok()?,
                    typed: false,
                };
                self.edit(cpu, bus, editor, line.get_or_insert_default())?
            }
        };
        let d0 = match answer {
            Next::Wait => {
                self.waiting[mode] = Some((here, line.unwrap_or_default()));
                return Some(ServiceOutcome::Block);
            }
            Next::Char(byte) => u32::from(byte),
            Next::Value(value) => value,
            Next::Break => return self.break_off(cpu, bus, entry),
            Next::Nothing | Next::End | Next::Over => 0,
        };
        cpu.set_d(0, d0);
        Some(ServiceOutcome::Return { cost: 0 })
    }

    /// Whether `_FGETC`, `_FGETS` or `_READ` is of the keyboard.
    fn reads_keys(&self, opcode: u16, bus: &mut RamBus, sp: u32) -> bool {
        let at = if opcode == 0xFF1C { 4 } else { 0 };
        let number = bus.read_word(GuestAddr(sp.wrapping_add(at)));
        let dos = self.dos.as_ref();
        number.is_ok_and(|number| dos.is_some_and(|dos| dos.is_typed(number)))
    }

    /// Those calls: a character without an echo, a line as `_GETS` has it, and
    /// a line with CR and LF, of which a later `_READ` gets what is left.
    fn typed_input(
        &mut self,
        opcode: u16,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        let here = (entry.call_pc.0, entry.sp);
        let mode = usize::from(entry.sr & 0x2000 != 0);
        let mut line = self.waiting[mode]
            .take()
            .filter(|(place, _)| *place == here)
            .map(|(_, line)| line)
            .unwrap_or_default();
        let long = |bus: &mut RamBus, at: u32| bus.read_long(GuestAddr(entry.sp.wrapping_add(at)));
        let answer = match opcode {
            0xFF1B => self.next_key(bus, true, true, false)?,
            0xFF1C => {
                let buffer = long(bus, 0).ok()?;
                let editor = Editor {
                    buffer: Some(buffer),
                    size: bus.read_byte(GuestAddr(buffer)).ok()?,
                    typed: true,
                };
                self.edit(cpu, bus, editor, &mut line)?
            }
            _ => {
                let (buffer, length) = (long(bus, 2).ok()?, long(bus, 6).ok()?);
                let editor = Editor {
                    buffer: None,
                    size: u8::MAX,
                    typed: true,
                };
                let ended = if self.typed.is_empty() && length != 0 {
                    let ended = self.edit(cpu, bus, editor, &mut line)?;
                    if matches!(ended, Next::Value(_)) {
                        // CTRL+Z ends the file, and the rest is lost.
                        match line.text.iter().position(|byte| *byte == 0x1A) {
                            Some(end) => self.typed.extend(line.text.drain(..=end)),
                            None => {
                                self.typed.extend(line.text.drain(..));
                                self.typed.extend(b"\r\n");
                            }
                        }
                    }
                    ended
                } else {
                    Next::Value(0)
                };
                match ended {
                    Next::Value(_) => {
                        let count = self.typed.len().min(length as usize);
                        for (at, byte) in (0..).zip(self.typed.drain(..count)) {
                            bus.write_byte(GuestAddr(buffer.wrapping_add(at)), byte)
                                .ok()?;
                        }
                        Next::Value(count as u32)
                    }
                    other => other,
                }
            }
        };
        let d0 = match answer {
            Next::Wait => {
                self.waiting[mode] = Some((here, line));
                return Some(ServiceOutcome::Block);
            }
            Next::Char(byte) => u32::from(byte),
            Next::Value(value) => value,
            Next::Break => return self.break_off(cpu, bus, entry),
            Next::Nothing | Next::End | Next::Over => 0,
        };
        cpu.set_d(0, d0);
        Some(ServiceOutcome::Return { cost: 0 })
    }

    /// `_GETDATE`, `_SETDATE`, `_GETTIME`, `_SETTIME`, `_GETTIM2`, `_SETTIM2`:
    /// the clock of the machine, never that of the host.
    fn date_call(
        &mut self,
        opcode: u16,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        sp: u32,
    ) -> Option<ServiceOutcome> {
        let done = |set: bool| if set { 0 } else { u32::MAX };
        let d0 = match opcode {
            0xFF27 => self.clock.dos_time_2(bus).ok()?,
            0xFF28 => {
                let time = bus.read_long(GuestAddr(sp)).ok()?;
                done(self.clock.set_dos_time(bus, time).ok()?)
            }
            0xFF2A => self.clock.dos_date(bus).ok()?,
            0xFF2B => {
                let date = bus.read_word(GuestAddr(sp)).ok()?;
                done(self.clock.set_dos_date(bus, date).ok()?)
            }
            0xFF2C => self.clock.dos_now(bus).ok()? & 0xFFFF,
            _ => {
                let time = u32::from(bus.read_word(GuestAddr(sp)).ok()?);
                let time = (time >> 11) << 16 | (time >> 5 & 63) << 8 | ((time & 31) * 2);
                done(self.clock.set_dos_time(bus, time).ok()?)
            }
        };
        cpu.set_d(0, d0);
        Some(ServiceOutcome::Return { cost: 0 })
    }

    /// `_GETS`: a line into the guest's buffer, its size first and the count
    /// second, ended by RETURN, or by the end of a file. What is typed is
    /// shown. The line before is still in the buffer, up to a 0; ESC and a
    /// letter, which the function keys give, take it over in part or whole
    /// (`tests/guest/state/edit.c`).
    fn edit(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        editor: Editor,
        line: &mut Line,
    ) -> Option<Next> {
        if !std::mem::replace(&mut line.begun, true) {
            line.old = match editor.buffer {
                Some(buffer) => {
                    let mut old = Vec::new();
                    for at in 0..u32::from(u8::MAX) {
                        let place = buffer.wrapping_add(2 + at);
                        match bus.read_byte(GuestAddr(place)).ok()? {
                            0 => break,
                            byte => old.push(byte),
                        }
                    }
                    old
                }
                None => self.last_read.clone(),
            };
        }
        loop {
            // A file may have a line of any length.
            if self.control.ended().is_some() {
                return Some(Next::Over);
            }
            let next = if editor.typed {
                self.next_key(bus, true, true, true)?
            } else {
                self.next_char(cpu, bus, true, true, true)?
            };
            let byte = match next {
                Next::Char(byte) => byte,
                Next::End => {
                    line.expects = Expects::Text;
                    b'\r'
                }
                other => return Some(other),
            };
            match std::mem::take(&mut line.expects) {
                Expects::Text => match byte {
                    b'\r' => return self.end_line(cpu, bus, editor, line),
                    b'\n' => {}
                    0x08 => self.take_back(cpu, bus, editor, line, false)?,
                    0x1B => line.expects = Expects::Command,
                    _ => self.type_in(cpu, bus, editor, line, byte)?,
                },
                Expects::Command => self.line_command(cpu, bus, editor, line, byte)?,
                Expects::Goal { copy, lead: None } if vfs::is_lead(byte) => {
                    line.expects = Expects::Goal {
                        copy,
                        lead: Some(byte),
                    };
                }
                Expects::Goal { copy, lead } => {
                    line.insert = false;
                    let goal: Vec<u8> = lead.into_iter().chain([byte]).collect();
                    let mut end = line.at + line.width();
                    while end < line.old.len() && !line.old[end..].starts_with(&goal) {
                        end += width(&line.old, end);
                    }
                    if end < line.old.len() {
                        if copy {
                            // M0 does not look at the size here.
                            self.copy(cpu, bus, editor, line, end, u8::MAX)?;
                        }
                        line.at = end;
                    }
                }
            }
        }
    }

    /// RETURN: the count, and a 0 behind the line.
    fn end_line(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        editor: Editor,
        line: &mut Line,
    ) -> Option<Next> {
        if let Some(buffer) = editor.buffer {
            let end = buffer.wrapping_add(2 + u32::from(line.count));
            bus.write_byte(GuestAddr(end), 0).ok()?;
            bus.write_byte(GuestAddr(buffer.wrapping_add(1)), line.count)
                .ok()?;
            self.emit_to_handle(cpu, bus, b"\r")?;
        } else {
            self.last_read.clone_from(&line.text);
            self.emit_to_handle(cpu, bus, b"\r\n")?;
        }
        Some(Next::Value(u32::from(line.count)))
    }

    /// What ESC and `byte` ask for.
    fn line_command(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        editor: Editor,
        line: &mut Line,
        byte: u8,
    ) -> Option<()> {
        match byte.to_ascii_uppercase() {
            // One character of the line before, up to a character, or all.
            b'S' => {
                line.insert = false;
                let end = line.at + line.width();
                if usize::from(line.count) + end - line.at <= usize::from(editor.size) {
                    self.copy(cpu, bus, editor, line, end, editor.size)?;
                }
            }
            command @ (b'T' | b'W') => {
                line.expects = Expects::Goal {
                    copy: command == b'T',
                    lead: None,
                };
            }
            b'U' => {
                line.insert = false;
                self.copy(cpu, bus, editor, line, line.old.len(), editor.size)?;
            }
            // Pass one character over.
            b'V' => {
                line.insert = false;
                line.at += line.width();
            }
            b'P' => line.insert = !line.insert,
            b'E' => self.take_back(cpu, bus, editor, line, true)?,
            // The line so far is the line before from now on. After F comes a
            // character as after T.
            command @ (b'F' | b'J') => {
                line.old = line.typed(bus, editor)?;
                if command == b'F' {
                    self.take_back(cpu, bus, editor, line, true)?;
                    line.expects = Expects::Goal {
                        copy: true,
                        lead: None,
                    };
                } else {
                    self.emit_to_handle(cpu, bus, b"@\r\n")?;
                    line.restart();
                }
            }
            0x40..=0x7F => self.type_in(cpu, bus, editor, line, byte & 0x1F)?,
            0..=0x1F => self.type_in(cpu, bus, editor, line, byte)?,
            _ => {}
        }
        Some(())
    }

    /// One byte into the line, over one of the line before unless characters
    /// are being inserted. When there is no room the keys that wait are
    /// forgotten.
    fn type_in(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        editor: Editor,
        line: &mut Line,
        byte: u8,
    ) -> Option<()> {
        let room = 1 + u16::from(vfs::is_lead(byte));
        if u16::from(line.count) + room > u16::from(editor.size) {
            if editor.typed || self.dos.as_ref()?.input() == Stream::Console {
                self.forget_keys(bus)?;
            }
            return Some(());
        }
        line.add(bus, editor, byte)?;
        if !line.insert && line.at < line.old.len() {
            if line.width() == 2 {
                line.old[line.at + 1] = b' ';
            }
            line.at += 1;
        }
        self.show_typed(cpu, bus, byte)
    }

    /// The line before, from where it is at to `end`.
    fn copy(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        editor: Editor,
        line: &mut Line,
        end: usize,
        size: u8,
    ) -> Option<()> {
        while line.at < end && line.count < size {
            let byte = line.old[line.at];
            line.at += 1;
            line.add(bus, editor, byte)?;
            self.show_typed(cpu, bus, byte)?;
        }
        Some(())
    }

    fn show_typed(&mut self, cpu: &mut M68kCpu, bus: &mut RamBus, byte: u8) -> Option<()> {
        match byte {
            0..=0x1F => self.emit_to_handle(cpu, bus, &[b'^', byte + 0x40]),
            _ => self.emit_to_handle(cpu, bus, &[byte]),
        }
    }

    /// Take the last character of a line back, or all, on the screen too.
    fn take_back(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        editor: Editor,
        line: &mut Line,
        all: bool,
    ) -> Option<()> {
        let typed = line.typed(bus, editor)?;
        // Where the last character starts is known only from the first.
        let (mut start, mut next, mut cells) = (0, 0, 0);
        while next < typed.len() {
            if !all {
                (start, cells) = (next, 0);
            }
            let wide = width(&typed, next);
            // `^A` is one byte and two cells.
            cells += if typed[next] < 0x20 { 2 } else { wide };
            next += wide;
        }
        if all {
            line.restart();
        } else if !typed.is_empty() {
            line.insert = false;
            line.at = line.at.saturating_sub(typed.len() - start);
            line.count = start as u8;
            line.text.truncate(start);
        }
        for bytes in [b"\x08", b" ", b"\x08"] {
            self.emit_to_handle(cpu, bus, &bytes.repeat(cells))?;
        }
        Some(())
    }

    /// `_CONCTRL`: the text screen, whatever handle 1 is.
    fn console(&mut self, cpu: &mut M68kCpu, bus: &mut RamBus, sp: u32) -> Option<ServiceOutcome> {
        let word = |bus: &mut RamBus, at: u32| bus.read_word(GuestAddr(sp.wrapping_add(at))).ok();
        let function = word(bus, 0)?;
        let console = self.dos.as_ref()?.console.clone();
        let answer = match function {
            0 => {
                let code = word(bus, 2)?;
                self.put_code(bus, code)?
            }
            1 => {
                let text = bus.read_long(GuestAddr(sp.wrapping_add(2))).ok()?;
                let bytes = read_cstr(bus, text)?;
                self.emit(bus, &bytes)?
            }
            3 => {
                let (column, row) = (word(bus, 2)?, word(bus, 4)?);
                self.screen.move_to(bus, column, row).ok()?
            }
            2 | 4..=13 => {
                let value = word(bus, 2)?;
                let stroke = [0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29]
                    .into_iter()
                    .chain(0x2A..=0x2D)
                    .nth(usize::from(function) - 2)?;
                self.screen.stroke(stroke, value, bus).ok()??
            }
            14 => {
                let how = word(bus, 2)?;
                console.use_row(bus, &self.screen, how).ok()?
            }
            15 => {
                let (first, rows) = (word(bus, 2)?, word(bus, 4)?);
                console.region(bus, &self.screen, first, rows).ok()?
            }
            16 => {
                let mode = word(bus, 2)?;
                let before = console.show_screen(bus, &self.screen, mode).ok()?;
                self.mouse.fit_screen(bus).ok()?;
                before
            }
            17 => self.screen.stroke(0xAE, 0, bus).ok()??,
            18 => self.screen.stroke(0xAF, 0, bus).ok()??,
            _ => console::REFUSED,
        };
        cpu.set_d(0, answer);
        Some(ServiceOutcome::Return { cost: 0 })
    }

    /// `_FNCKEY`.
    fn function_keys(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        sp: u32,
    ) -> Option<ServiceOutcome> {
        let number = bus.read_word(GuestAddr(sp)).ok()?;
        let buffer = bus.read_long(GuestAddr(sp.wrapping_add(2))).ok()?;
        let console = &self.dos.as_ref()?.console;
        let d0 = console.define(bus, &self.screen, number, buffer).ok()?;
        cpu.set_d(0, d0);
        Some(ServiceOutcome::Return { cost: 0 })
    }

    /// `_KEYCTRL`: the keyboard, whatever handle 0 is.
    fn key_control(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        sp: u32,
    ) -> Option<ServiceOutcome> {
        let function = bus.read_word(GuestAddr(sp)).ok()?;
        let asked = |keyboard: &Keyboard, bus: &mut RamBus, function, group| match keyboard
            .call(function, bus, group, 0)
            .ok()??
        {
            keyboard::Answer::Done(d0) => Some(d0),
            keyboard::Answer::Wait => None,
        };
        let d0 = match function {
            0 | 1 => match self.next_key(bus, function == 0, function == 0, false)? {
                Next::Char(byte) => u32::from(byte),
                Next::Wait => return Some(ServiceOutcome::Block),
                _ => 0,
            },
            2 => asked(&self.keyboard, bus, 0x02, 0)?,
            3 => {
                let group = bus.read_word(GuestAddr(sp.wrapping_add(2))).ok()?;
                asked(&self.keyboard, bus, 0x04, group.into())?
            }
            // Whether what is typed goes in between: only the Japanese input
            // program of M0 keeps it.
            4 => 0,
            _ => console::REFUSED,
        };
        cpu.set_d(0, d0);
        Some(ServiceOutcome::Return { cost: 0 })
    }

    /// `_SUPER`: with 0 into supervisor mode, on the stack in use. The old
    /// supervisor stack is what brings the program back.
    fn super_mode(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome> {
        let stack = bus.read_long(GuestAddr(entry.sp)).ok()?;
        let sr = cpu.regs().sr;
        let supervisor = sr & SUPERVISOR != 0;
        match (stack, supervisor) {
            (0, true) => cpu.set_d(0, IS_SUPERVISOR),
            (0, false) => {
                cpu.set_sr(sr | SUPERVISOR);
                let before = cpu.regs().a[7];
                cpu.set_a(7, entry.sp);
                cpu.set_d(0, before);
            }
            (stack, true) => {
                cpu.set_a(7, stack);
                // The stack of the user is the one it had when it left.
                cpu.set_sr(sr & !SUPERVISOR);
                // M0 leaves its own stack here, with what it saved on it.
                cpu.set_d(0, stack.wrapping_sub(66));
            }
            // Not measured: M0 would take the stack without being asked for.
            (_, false) => return None,
        }
        Some(ServiceOutcome::Return { cost: 0 })
    }

    /// `_B_SUPER`: like `_SUPER`, with the stack in A1.
    fn b_super(&mut self, cpu: &mut M68kCpu, entry: &Entry) -> Option<ServiceOutcome> {
        let regs = cpu.regs();
        let (sr, stack) = (regs.sr, regs.a[1]);
        match (stack, sr & SUPERVISOR != 0) {
            (0, true) => cpu.set_d(0, u32::MAX),
            (0, false) => {
                cpu.set_sr(sr | SUPERVISOR);
                let before = cpu.regs().a[7];
                cpu.set_a(7, entry.sp);
                cpu.set_d(0, before);
            }
            (_, true) => {
                cpu.set_a(7, stack);
                // The stack of the user is the one it had when it left.
                cpu.set_sr(sr & !SUPERVISOR);
                cpu.set_d(0, 0);
                // The ROM has moved its return frame there through A1.
                cpu.set_a(1, stack.wrapping_sub(14));
            }
            // Not measured: M0 would take the stack without being asked for.
            (_, false) => return None,
        }
        Some(ServiceOutcome::Return { cost: 0 })
    }

    /// The echo of DOS goes where handle 1 goes.
    fn emit_to_handle(&mut self, cpu: &mut M68kCpu, bus: &mut RamBus, bytes: &[u8]) -> Option<()> {
        match self.dos.as_ref().map(Dos::output) {
            None | Some(Stream::Console) => self.emit(bus, bytes).map(|_| ()),
            Some(Stream::File) => {
                self.dos.as_mut()?.output_bytes(bytes);
                Some(())
            }
            Some(stream) => self.send(cpu, bus, stream, bytes).map(|_| ()),
        }
    }

    fn exit2(&mut self, bus: &mut RamBus, sp: u32) -> Option<ServiceOutcome> {
        let code = bus.read_word(GuestAddr(sp)).ok()?;
        Some(ServiceOutcome::Exit {
            code: i32::from(code as i16),
        })
    }

    /// D1 is a word. Above `$FF` it is a whole two-byte character.
    fn b_putc(&mut self, cpu: &mut M68kCpu, bus: &mut RamBus) -> Option<ServiceOutcome> {
        let code = cpu.regs().d[1] as u16;
        let position = self.put_code(bus, code)?;
        cpu.set_d(0, position);
        Some(ServiceOutcome::Return { cost: 0 })
    }

    fn put_code(&mut self, bus: &mut RamBus, code: u16) -> Option<u32> {
        self.screen.put(bus, code).ok()?;
        match code.to_be_bytes() {
            [0, low] => self.output.push(low),
            pair => self.output.extend_from_slice(&pair),
        }
        self.screen.position(bus).ok()
    }

    fn b_print(&mut self, cpu: &mut M68kCpu, bus: &mut RamBus) -> Option<ServiceOutcome> {
        let start = cpu.regs().a[1];
        let bytes = read_cstr(bus, start)?;
        let position = self.emit(bus, &bytes)?;
        cpu.set_a(1, start.wrapping_add(bytes.len() as u32).wrapping_add(1));
        cpu.set_d(0, position);
        Some(ServiceOutcome::Return { cost: 0 })
    }
}

fn read_cstr(bus: &mut RamBus, start: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut addr = start;
    for _ in 0..MAX_STRING {
        let byte = bus.read_byte(GuestAddr(addr)).ok()?;
        if byte == 0 {
            return Some(out);
        }
        out.push(byte);
        addr = addr.wrapping_add(1);
    }
    None
}

/// `_SYS_STAT` of the X68030's IPL ROM, by the mode in D1.
///
/// - 0: the processor. Bits 0 to 7 are its number (3 for the 68030, 4 for the
///   68040), bit 14 is set with an MMU, bit 15 with an FPU, and the high word is
///   the clock in tenths of a MHz.
/// - 1: the caches. Bit 0 is the data cache, bit 1 the instruction cache.
/// - 2: the caches as SRAM says. XNR keeps no such setting, and turns both on.
/// - 3: clear the caches.
/// - 4: set the caches from D2, with bits as in mode 1; the answer is as before.
///
/// Any other mode is -1.
fn sys_stat(cpu: &mut M68kCpu, clock_mhz: u32, d1: u32, d2: u32) -> u32 {
    let model = cpu.model();
    let caches = |cpu: &M68kCpu| {
        let (data, instructions) = cpu.caches();
        u32::from(data) | u32::from(instructions) << 1
    };
    match d1 {
        0 => {
            let mut answer = u32::from(model.mpu_number());
            if model.has_mmu() {
                answer |= 1 << 14;
            }
            if model.has_fpu() {
                answer |= 1 << 15;
            }
            answer | (clock_mhz * 10) << 16
        }
        1 => caches(cpu),
        2 => {
            let before = caches(cpu);
            cpu.set_caches(true, true);
            before
        }
        3 => {
            let (data, instructions) = cpu.caches();
            cpu.set_caches(data, instructions);
            0
        }
        4 => {
            let before = caches(cpu);
            cpu.set_caches(d2 & 1 != 0, d2 & 2 != 0);
            before
        }
        _ => u32::MAX,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xnr_abi::Entry;
    use xnr_cpu::{GatewayCall, M68kCpu};
    use xnr_machine::RamBus;
    use xnr_types::GuestAddr;

    fn machine() -> (M68kCpu, RamBus) {
        (M68kCpu::new(), RamBus::xvi())
    }

    fn entry(call: GatewayCall, sp: u32) -> Entry {
        Entry {
            call_pc: GuestAddr(0x400),
            next_pc: GuestAddr(0x402),
            sp,
            sr: 0,
            call,
            iocs_function: match call {
                GatewayCall::Iocs => Some(0),
                _ => None,
            },
        }
    }

    /// A `_GETS` waits, and an interrupt routine looks at the console from
    /// supervisor mode. The line goes on after it.
    #[test]
    fn an_interrupt_leaves_a_waiting_line_alone() {
        let layouts = Layouts::builtin().unwrap();
        let mut bus = RamBus::xvi();
        let mut cpu = M68kCpu::new();
        let mut svc = P1Service::new(&layouts.iocswork).unwrap();
        svc.start(&mut bus, 0x1080, 0x1040).unwrap();
        let dos = Dos::new(&layouts, Vec::new()).unwrap();
        svc.mount(&mut bus, dos).unwrap();
        place(&mut svc, &mut bus, 0, 0);
        bus.write_long(GuestAddr(0x2000), 0x3000).unwrap();
        bus.write_byte(GuestAddr(0x3000), 10).unwrap();
        let gets = entry(GatewayCall::Dos { opcode: 0xFF0A }, 0x2000);
        let mut look = entry(GatewayCall::Dos { opcode: 0xFF0B }, 0x5000);
        look.sr = 0x2000;
        let mut answers = Vec::new();
        for key in [0x1E, 0x2E, 0x2C, 0x1D] {
            svc.keyboard.call(0x05, &mut bus, key, 0).unwrap();
            answers.push(svc.serve(&mut cpu, &mut bus, &gets));
            svc.serve(&mut cpu, &mut bus, &look).unwrap();
        }
        let done = Some(ServiceOutcome::Return { cost: 0 });
        let waits = Some(ServiceOutcome::Block);
        assert_eq!(answers, [waits, waits, waits, done]);
        assert_eq!(bus.ram()[0x3000..0x3006], *b"\x0a\x03abc\0");
    }

    fn place(svc: &mut P1Service, bus: &mut RamBus, column: u32, row: u32) {
        if !bus.has_cgrom() {
            svc.mount_font(bus, xnr_iocs::font_window(xnr_iocs::FontSource::Minimal))
                .unwrap();
        }
        svc.screen.start(bus).unwrap();
        bus.write_long(GuestAddr(0x974), (column << 16) | row)
            .unwrap();
    }

    fn plant(bus: &mut RamBus, at: u32, bytes: &[u8]) {
        for (i, byte) in bytes.iter().enumerate() {
            bus.write_byte(GuestAddr(at + i as u32), *byte).unwrap();
        }
    }

    #[test]
    fn print_matches_hi_and_does_not_pop() {
        let (mut cpu, mut bus) = machine();
        plant(&mut bus, 0x1000, b"Hi\0");
        bus.write_long(GuestAddr(0x2000), 0x1000).unwrap();
        cpu.set_a(7, 0x2000);
        cpu.set_d(1, 0xAAAA_AAAA);
        let mut svc = P1Service::default();
        place(&mut svc, &mut bus, 0, 0x1D);
        let seen = entry(GatewayCall::Dos { opcode: 0xFF09 }, 0x2000);
        assert_eq!(
            svc.serve(&mut cpu, &mut bus, &seen),
            Some(ServiceOutcome::Return { cost: 0 })
        );
        assert_eq!(cpu.regs().d[0], 0x0002_001D);
        assert_eq!(cpu.regs().d[1], 0xAAAA_AAAA);
        assert_eq!(cpu.regs().a[7], 0x2000);
        assert_eq!(svc.output, b"Hi");
    }

    #[test]
    fn abi_print_of_crlf_lands_on_the_next_row() {
        let (mut cpu, mut bus) = machine();
        plant(&mut bus, 0x1000, b"ABI\r\n\0");
        bus.write_long(GuestAddr(0x2000), 0x1000).unwrap();
        let mut svc = P1Service::default();
        place(&mut svc, &mut bus, 0, 0x1C);
        let seen = entry(GatewayCall::Dos { opcode: 0xFF09 }, 0x2000);
        svc.serve(&mut cpu, &mut bus, &seen).unwrap();
        assert_eq!(cpu.regs().d[0], 0x0000_001D);
    }

    #[test]
    fn putchar_and_vernum_and_exits() {
        let (mut cpu, mut bus) = machine();
        bus.write_word(GuestAddr(0x2000), 0x0051).unwrap();
        let mut svc = P1Service::default();
        place(&mut svc, &mut bus, 0, 0x1E);
        let seen = entry(GatewayCall::Dos { opcode: 0xFF02 }, 0x2000);
        svc.serve(&mut cpu, &mut bus, &seen).unwrap();
        assert_eq!(cpu.regs().d[0], 0x0001_001E);
        assert_eq!(svc.output, b"Q");

        cpu.set_d(0, 0x3333_3333);
        let seen = entry(GatewayCall::Dos { opcode: 0xFF30 }, 0);
        svc.serve(&mut cpu, &mut bus, &seen).unwrap();
        assert_eq!(cpu.regs().d[0], 0x3638_0302);

        let seen = entry(GatewayCall::Dos { opcode: 0xFF00 }, 0);
        assert_eq!(
            svc.serve(&mut cpu, &mut bus, &seen),
            Some(ServiceOutcome::Exit { code: 0 })
        );
        bus.write_word(GuestAddr(0x2000), 3).unwrap();
        let seen = entry(GatewayCall::Dos { opcode: 0xFF4C }, 0x2000);
        assert_eq!(
            svc.serve(&mut cpu, &mut bus, &seen),
            Some(ServiceOutcome::Exit { code: 3 })
        );
    }

    #[test]
    fn b_putc_keeps_d1_and_b_print_steps_past_the_nul() {
        let (mut cpu, mut bus) = machine();
        cpu.set_d(0, 0x20);
        cpu.set_d(1, 0x5A);
        let mut svc = P1Service::default();
        place(&mut svc, &mut bus, 0, 0x1E);
        let mut seen = entry(GatewayCall::Iocs, 0x3000);
        seen.iocs_function = Some(0x20);
        svc.serve(&mut cpu, &mut bus, &seen).unwrap();
        assert_eq!(cpu.regs().d[0], 0x0001_001E);
        assert_eq!(cpu.regs().d[1], 0x5A);

        plant(&mut bus, 0x1800, b"AB\r\n\0");
        cpu.set_a(1, 0x1800);
        cpu.set_d(0, 0x21);
        seen.iocs_function = Some(0x21);
        svc.serve(&mut cpu, &mut bus, &seen).unwrap();
        assert_eq!(cpu.regs().d[0], 0x0000_001E);
        assert_eq!(cpu.regs().a[1], 0x1805);
    }

    #[test]
    fn a_pointer_past_ram_does_not_panic() {
        let (mut cpu, mut bus) = machine();
        bus.write_long(GuestAddr(0x2000), 0x00F0_0000).unwrap();
        let mut svc = P1Service::default();
        let seen = entry(GatewayCall::Dos { opcode: 0xFF09 }, 0x2000);
        assert_eq!(svc.serve(&mut cpu, &mut bus, &seen), None);
        assert!(svc.output.is_empty());
    }

    fn fnt(
        cpu: &mut M68kCpu,
        svc: &mut P1Service,
        bus: &mut RamBus,
        d1: u32,
        d2: u32,
    ) -> Option<u32> {
        cpu.set_d(0, 0x16);
        cpu.set_d(1, d1);
        cpu.set_d(2, d2);
        let mut seen = entry(GatewayCall::Iocs, 0);
        seen.iocs_function = Some(0x16);
        svc.serve(cpu, bus, &seen)?;
        Some(cpu.regs().d[0])
    }

    #[test]
    fn fntadr_addresses_match_m0_and_the_bus_bytes() {
        let (mut cpu, mut bus) = machine();
        let mut svc = P1Service::default();
        svc.mount_font(
            &mut bus,
            xnr_iocs::font_window(xnr_iocs::FontSource::Minimal),
        )
        .unwrap();

        assert_eq!(
            fnt(&mut cpu, &mut svc, &mut bus, 0x41, 8),
            Some(0x00F3_AC10)
        );
        let mut glyph = [0u8; 16];
        for (i, byte) in glyph.iter_mut().enumerate() {
            *byte = bus.read_byte(GuestAddr(0x00F3_AC10 + i as u32)).unwrap();
        }
        assert_eq!(&glyph, xnr_iocs::glyph(b'A'));
        assert!(svc.missing_font().is_empty());

        assert_eq!(fnt(&mut cpu, &mut svc, &mut bus, 0, 8), Some(0x00F3_A800));
        assert_eq!(fnt(&mut cpu, &mut svc, &mut bus, 1, 8), Some(0x00F3_A810));
        assert_eq!(
            fnt(&mut cpu, &mut svc, &mut bus, 0x100, 8),
            Some(0x00F3_A800)
        );
        assert_eq!(
            fnt(&mut cpu, &mut svc, &mut bus, 0x0018_0041, 8),
            Some(0x00F3_AC10)
        );
        assert_eq!(
            fnt(&mut cpu, &mut svc, &mut bus, 0x41, 0),
            Some(0x00F3_AC10)
        );
        assert_eq!(
            fnt(&mut cpu, &mut svc, &mut bus, 0, 0x18),
            Some(0x00F3_D000)
        );
        assert_eq!(fnt(&mut cpu, &mut svc, &mut bus, 1, 4), Some(0x00F3_D030));
        assert_eq!(
            fnt(&mut cpu, &mut svc, &mut bus, 0x41, 0x18),
            Some(0x00F3_DC30)
        );
        assert_eq!(bus.read_byte(GuestAddr(0x00F3_DC30)).unwrap(), 0xFF);
        assert!(svc.missing_font().contains(&MissingFont {
            code: 0x00,
            height: 16
        }));
        assert!(svc.missing_font().contains(&MissingFont {
            code: 0x41,
            height: 24
        }));
        // A user's character that the guest has not given shows the mark of a
        // missing character, and is recorded.
        let mark = fnt(&mut cpu, &mut svc, &mut bus, 0x2228, 8);
        assert_eq!(fnt(&mut cpu, &mut svc, &mut bus, 0xF400, 8), mark);
        assert!(svc.missing_font().contains(&MissingFont {
            code: 0xF400,
            height: 16
        }));
        // The ROM answers with its own 6 × 12 font. M3 makes one and says so.
        assert_eq!(fnt(&mut cpu, &mut svc, &mut bus, 0x41, 6), Some(0xC46));
        assert_eq!(
            (cpu.regs().d[1], cpu.regs().d[2]),
            (0x0006_0000, 11),
            "width, line bytes and height"
        );
        assert!(svc.missing_font().contains(&MissingFont {
            code: 0x41,
            height: 12
        }));

        let mut image = vec![0x11; xnr_iocs::CGROM_BYTES as usize];
        image[0x3_A800 + 0x41 * 16] = 0x5A;
        let mut user = P1Service::default();
        user.mount_font(
            &mut bus,
            xnr_iocs::font_window(xnr_iocs::FontSource::user(image)),
        )
        .unwrap();
        assert_eq!(
            fnt(&mut cpu, &mut user, &mut bus, 0x41, 8),
            Some(0x00F3_AC10)
        );
        assert_eq!(bus.read_byte(GuestAddr(0x00F3_AC10)).unwrap(), 0x5A);
        assert!(user.missing_font().is_empty());
    }

    #[test]
    fn fntadr_without_a_window_is_unsupported() {
        let (mut cpu, mut bus) = machine();
        let mut svc = P1Service::default();
        assert_eq!(fnt(&mut cpu, &mut svc, &mut bus, 0x41, 8), None);
    }

    #[test]
    fn printing_a_paints_the_cgrom_glyph_on_planes_0_and_1() {
        let (mut cpu, mut bus) = machine();
        let mut image = vec![0u8; xnr_iocs::CGROM_BYTES as usize];
        let glyph = [
            0x00, 0x10, 0x28, 0x44, 0x82, 0x82, 0x82, 0x82, 0xFE, 0x82, 0x82, 0x82, 0x82, 0x82,
            0x00, 0x00,
        ];
        let at = 0x3_A800 + usize::from(b'A') * 16;
        image[at..at + 16].copy_from_slice(&glyph);
        let mut svc = P1Service::default();
        svc.mount_font(
            &mut bus,
            xnr_iocs::font_window(xnr_iocs::FontSource::user(image)),
        )
        .unwrap();
        place(&mut svc, &mut bus, 0, 10);
        plant(&mut bus, 0x1000, b"A\0");
        bus.write_long(GuestAddr(0x2000), 0x1000).unwrap();
        let seen = entry(GatewayCall::Dos { opcode: 0xFF09 }, 0x2000);
        svc.serve(&mut cpu, &mut bus, &seen).unwrap();
        let line = 0x00E0_0000 + (161 * 128);
        assert_eq!(bus.read_byte(GuestAddr(line)).unwrap(), 0x10);
        assert_eq!(bus.read_byte(GuestAddr(line + 0x2_0000)).unwrap(), 0x10);
        assert_eq!(bus.read_byte(GuestAddr(line + 0x4_0000)).unwrap(), 0);
        assert_eq!(cpu.regs().d[0], 0x0001_000A);
    }

    /// Whatever a guest leaves in the work of the input devices, the calls and
    /// the interrupts come back.
    #[test]
    fn damaged_input_work_does_not_stop_the_host() {
        let layouts = Layouts::builtin().unwrap();
        let mut seed = 0x2468_1357u32;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for _ in 0..200 {
            let (mut cpu, mut bus) = machine();
            let mut service = P1Service::new(&layouts.iocswork).unwrap();
            service.start(&mut bus, 0x1080, 0x1040).unwrap();
            for at in (0x800..0xBD0).step_by(2) {
                if random() % 3 == 0 {
                    bus.write_word(GuestAddr(at), random() as u16).unwrap();
                }
            }
            for _ in 0..60 {
                bus.send_key(random() as u8);
                bus.move_mouse(random() as i8 as i32, random() as i8 as i32);
                bus.advance_mfp(200_000);
                for source in [Interrupt::Keyboard, Interrupt::Timer, Interrupt::Mouse] {
                    service.interrupt(&mut bus, source);
                }
                let function = [0x00, 0x50, 0x70][random() as usize % 3] + random() as u16 % 14;
                for reg in 1..3 {
                    cpu.set_d(reg, random());
                }
                cpu.set_a(1, random() % 0x20_0000);
                let seen = entry(GatewayCall::Iocs, random() % 0x20_0000);
                let _ = service.iocs(function, &mut cpu, &mut bus, &seen);
            }
        }
    }
}
