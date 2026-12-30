//! Sound, DMA and interrupt hooks for M3: IOCS `$60`–`$6F` and `$82`–`$8D`.
//!
//! A call programs the guest's own devices, so a program that goes on with
//! their registers finds what the ROM would have left there. The transfer then
//! runs in the guest's time. Recording (`$61`, `$63`, `$65`) is not there.

use xnr_machine::{BusError, RamBus};
use xnr_types::GuestAddr;

use crate::layout::{read_u8, write_u8, AccessError, Field, Layout};
use crate::limits::Control;

const WORK: GuestAddr = GuestAddr(0);

const REFUSED: u32 = 0xFFFF_FFFF;

/// The channel for memory, and the one of the ADPCM chip.
const MEMORY: u32 = 0x00E8_4080;
const SAMPLES: u32 = 0x00E8_40C0;
// Registers of a channel.
const STATUS: u32 = 0x00;
const OPERATION: u32 = 0x05;
const SEQUENCE: u32 = 0x06;
const CONTROL: u32 = 0x07;
const COUNT: u32 = 0x0A;
const PLACE: u32 = 0x0C;
const DEVICE: u32 = 0x14;
const BLOCKS: u32 = 0x1A;
const CHAIN: u32 = 0x1C;

const ACTIVE: u8 = 0x08;
const START: u8 = 0x88;
const GO_ON: u8 = 0x08;
const ABORT: u8 = 0x10;
const HALT: u8 = 0x20;

/// The most one transfer takes. More than this goes in several.
const PIECE: u32 = 0xFF00;

const OPM_SELECT: u32 = 0x00E9_0001;
const OPM_DATA: u32 = 0x00E9_0003;
/// The register that also holds the clock of the ADPCM chip, in bit 7.
const OPM_OUTPUTS: u8 = 0x1B;
const ADPCM_COMMAND: u32 = 0x00E9_2001;
const ADPCM_STOP: u8 = 1;
const ADPCM_PLAY: u8 = 2;
/// The rate of the ADPCM chip in bits 2 and 3, and what is silent in 0 and 1.
const PORT_C: u32 = 0x00E9_A005;
const BOTH_SILENT: u8 = 3;

const MFP: u32 = 0x00E8_8000;
const EDGES: u32 = 0x03;
const ENABLE: u32 = 0x07;
const MASK: u32 = 0x13;
const TIMER_A_MODE: u32 = 0x19;
const TIMER_CD_MODE: u32 = 0x1D;
const TIMER_A_COUNT: u32 = 0x1F;
const TIMER_D_COUNT: u32 = 0x25;
/// The edge register's bit for the display period.
const DISPLAY_EDGE: u8 = 0x10;
const COUNT_EVENTS: u8 = 8;
const CRTC_RASTER: u32 = 0x00E8_0012;
const IOC: u32 = 0x00E9_C001;
const PRINTER: u8 = 1;

/// Bytes copied between two looks at the end of the run.
const LOOK_EVERY: u32 = 4096;

type Step<T = ()> = Result<T, AccessError>;

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

fn byte(bus: &mut RamBus, at: u32) -> Step<u8> {
    reached(bus.read_byte(GuestAddr(at)))
}

fn set_byte(bus: &mut RamBus, at: u32, value: u8) -> Step {
    reached(bus.write_byte(GuestAddr(at), value))
}

fn set_word(bus: &mut RamBus, at: u32, value: u32) -> Step {
    reached(bus.write_word(GuestAddr(at), value as u16))
}

fn set_long(bus: &mut RamBus, at: u32, value: u32) -> Step {
    reached(bus.write_long(GuestAddr(at), value))
}

/// The registers a call reads and leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registers {
    pub d0: u32,
    pub d1: u32,
    pub d2: u32,
    pub a1: u32,
    pub a2: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Done(Registers),
    /// The call is made again with these. How far it is stands in them, as on
    /// the ROM, so an interrupt routine may make calls of its own meanwhile.
    Again(Registers),
}

/// How a transfer finds its memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Plain,
    Array,
    Linked,
}

impl Shape {
    fn operation(self) -> u8 {
        match self {
            Shape::Plain => 0x00,
            Shape::Array => 0x08,
            Shape::Linked => 0x0C,
        }
    }

    /// What the work holds while samples are sent this way.
    fn sending(self) -> u8 {
        match self {
            Shape::Plain => 0x02,
            Shape::Array => 0x12,
            Shape::Linked => 0x22,
        }
    }
}

/// An interrupt a program can ask for: its vector and its bit in the MFP.
struct Hook {
    vector: u32,
    /// Group of the MFP, 0 for A and 1 for B, and the bit.
    source: Option<(u32, u8)>,
}

/// The vectors of these.
pub const FREE: [u32; 6] = [0x43, 0x44, 0x4D, 0x4E, 0x4F, 0x63];

fn hook(function: u16) -> Hook {
    let (vector, source) = match function {
        0x6A => (0x43, Some((1, 0x08))),
        0x6B => (0x44, Some((1, 0x10))),
        0x6C => (0x4D, Some((0, 0x20))),
        0x6D => (0x4E, Some((0, 0x40))),
        0x6E => (0x4F, Some((0, 0x80))),
        _ => (0x63, None),
    };
    Hook { vector, source }
}

/// A step of an address for the low two bits of `how`.
fn stride(how: u32) -> i32 {
    match how & 3 {
        0 => 0,
        2 => -1,
        _ => 1,
    }
}

#[derive(Debug)]
pub struct Sound {
    /// What the ADPCM chip does: 0, or how it is being sent samples.
    sending: Field,
    /// Register `$1B` of the OPM, which cannot be read.
    outputs: Field,
    /// Where a vector goes that no program has asked for.
    nothing: u32,
}

impl Sound {
    pub fn new(layout: &Layout) -> Result<Self, AccessError> {
        Ok(Self {
            sending: layout.get("adpcm_mode")?.clone(),
            outputs: layout.get("opm_reg_1b")?.clone(),
            nothing: 0,
        })
    }

    /// Leave the DMA controller and the I/O controller as the ROM does.
    pub fn start(&mut self, bus: &mut RamBus, nothing: u32) -> Step {
        self.nothing = nothing;
        // Device, sequence and priority of each channel, the address of its
        // device and its vector, 0 for one that is polled.
        let channels = [
            (0x80, 0x04, 0, 0x00E9_4003, 0),
            (0x80, 0x04, 2, 0x00E9_6001, 0),
            (0x08, 0x00, 3, 0, 0x68),
            (0x80, 0x04, 1, 0x00E9_2003, 0x6A),
        ];
        for (index, (device, sequence, priority, at, vector)) in (0..).zip(channels) {
            let base = 0x00E8_4000 + index * 0x40;
            set_byte(bus, base + 0x04, device)?;
            set_byte(bus, base + SEQUENCE, sequence)?;
            set_byte(bus, base + 0x2D, priority)?;
            set_long(bus, base + DEVICE, at)?;
            if vector != 0 {
                set_byte(bus, base + 0x25, vector)?;
                set_byte(bus, base + 0x27, vector + 1)?;
            }
            for function in [0x29, 0x31, 0x39] {
                set_byte(bus, base + function, 5)?;
            }
        }
        set_byte(bus, IOC + 2, 0x60)?;
        set_byte(bus, IOC, 0x06)?;
        write_u8(bus, WORK, &self.sending, 0)?;
        write_u8(bus, WORK, &self.outputs, 0)
    }

    /// Channel 2 has ended.
    pub fn memory_ended(&self, bus: &mut RamBus) -> Step {
        set_byte(bus, MEMORY + STATUS, 0xFF)
    }

    /// Channel 3 has ended: the chip has all its samples.
    pub fn samples_ended(&self, bus: &mut RamBus) -> Step {
        set_byte(bus, SAMPLES + STATUS, 0xFF)?;
        self.fall_silent(bus)
    }

    fn fall_silent(&self, bus: &mut RamBus) -> Step {
        set_byte(bus, ADPCM_COMMAND, ADPCM_STOP)?;
        let port = byte(bus, PORT_C)?;
        set_byte(bus, PORT_C, port | BOTH_SILENT)?;
        write_u8(bus, WORK, &self.sending, 0)
    }

    /// `None` for a call that is not here.
    pub fn call(
        &self,
        function: u16,
        bus: &mut RamBus,
        regs: Registers,
        control: &Control,
    ) -> Step<Option<Answer>> {
        let done = |d0| Ok(Some(Answer::Done(Registers { d0, ..regs })));
        match function {
            0x60 => self.send(bus, Shape::Plain, regs).map(Some),
            0x62 => self.send(bus, Shape::Array, regs).map(Some),
            0x64 => self.send(bus, Shape::Linked, regs).map(Some),
            0x66 => done(u32::from(read_u8(bus, WORK, &self.sending)?)),
            0x67 => done(self.steer(bus, regs.d1)?),
            0x68 => done(u32::from(self.set_opm(
                bus,
                regs.d1 as u8,
                regs.d2 as u8,
            )?)),
            0x69 => done(u32::from(byte(bus, OPM_DATA)?)),
            0x6A..=0x6F => done(self.ask(bus, function, regs)?),
            0x82..=0x84 | 0x86..=0x88 => Self::one(bus, function, regs).map(Some),
            0x85 | 0x89 => Self::several(bus, function == 0x85, regs, control).map(Some),
            0x8A => Self::transfer(bus, Shape::Plain, regs).map(Some),
            0x8B => Self::transfer(bus, Shape::Array, regs).map(Some),
            0x8C => Self::transfer(bus, Shape::Linked, regs).map(Some),
            0x8D => done(Self::transferring(bus)?),
            _ => Ok(None),
        }
    }

    /// `_B_BPEEK` to `_B_LPEEK`, and `_B_BPOKE` to `_B_LPOKE`.
    fn one(bus: &mut RamBus, function: u16, mut regs: Registers) -> Step<Answer> {
        let at = GuestAddr(regs.a1);
        let size = match function {
            0x82 => {
                regs.d0 = reached(bus.read_byte(at))?.into();
                1
            }
            0x83 => {
                regs.d0 = reached(bus.read_word(at))?.into();
                2
            }
            0x84 => {
                regs.d0 = reached(bus.read_long(at))?;
                4
            }
            0x86 => {
                reached(bus.write_byte(at, regs.d1 as u8))?;
                1
            }
            0x87 => {
                reached(bus.write_word(at, regs.d1 as u16))?;
                2
            }
            _ => {
                reached(bus.write_long(at, regs.d1))?;
                4
            }
        };
        if function >= 0x86 {
            regs.d0 = function.into();
        }
        regs.a1 = regs.a1.wrapping_add(size);
        Ok(Answer::Done(regs))
    }

    /// `_B_MEMSTR` and `_B_MEMSET`: one byte more than D1 says.
    fn several(
        bus: &mut RamBus,
        to_second: bool,
        mut regs: Registers,
        control: &Control,
    ) -> Step<Answer> {
        for index in 0..=regs.d1 {
            if index % LOOK_EVERY == 0 && control.ended().is_some() {
                break;
            }
            let (from, to) = if to_second {
                (regs.a1, regs.a2)
            } else {
                (regs.a2, regs.a1)
            };
            let value = byte(bus, from)?;
            set_byte(bus, to, value)?;
            regs.a1 = regs.a1.wrapping_add(1);
            regs.a2 = regs.a2.wrapping_add(1);
        }
        regs.d0 = if to_second { 0x85 } else { 0x89 };
        regs.d1 = REFUSED;
        Ok(Answer::Done(regs))
    }

    /// `_DMAMOVE`, `_DMAMOV_A` and `_DMAMOV_L`.
    fn transfer(bus: &mut RamBus, shape: Shape, mut regs: Registers) -> Step<Answer> {
        if byte(bus, MEMORY + STATUS)? & ACTIVE != 0 {
            return Ok(Answer::Again(regs));
        }
        let how = regs.d1 as u8;
        set_byte(bus, MEMORY + STATUS, 0xFF)?;
        set_byte(
            bus,
            MEMORY + OPERATION,
            (how & 0x80) | shape.operation() | 1,
        )?;
        set_byte(bus, MEMORY + SEQUENCE, how & 0x7F)?;
        set_long(bus, MEMORY + DEVICE, regs.a2)?;
        if shape != Shape::Plain {
            set_word(bus, MEMORY + BLOCKS, regs.d2)?;
            set_long(bus, MEMORY + CHAIN, regs.a1)?;
            set_byte(bus, MEMORY + CONTROL, START)?;
            regs.d0 = u32::from(how & 0x7F);
            return Ok(Answer::Done(regs));
        }
        let piece = regs.d2.min(PIECE);
        set_word(bus, MEMORY + COUNT, piece)?;
        set_long(bus, MEMORY + PLACE, regs.a1)?;
        set_byte(bus, MEMORY + CONTROL, START)?;
        if piece < PIECE {
            // D0 is `$FF8A` when a piece has gone before, see below.
            let before = if regs.d0 == PIECE | 0x8A { PIECE } else { 0 };
            regs.d0 = before | u32::from(how & 0x7F);
            return Ok(Answer::Done(regs));
        }
        let past = |at: u32, how: u32| at.wrapping_add_signed(stride(how) * PIECE as i32);
        regs.a1 = past(regs.a1, regs.d1 >> 2);
        regs.a2 = past(regs.a2, regs.d1);
        Ok(Self::next_piece(regs, 0x8A))
    }

    /// A whole piece went. Its size stays in D0, above the number of the call
    /// when that has to be made again.
    fn next_piece(mut regs: Registers, function: u32) -> Answer {
        regs.d2 -= PIECE;
        if regs.d2 == 0 {
            regs.d0 = PIECE;
            return Answer::Done(regs);
        }
        regs.d0 = PIECE | function;
        Answer::Again(regs)
    }

    /// `_DMAMODE`: the number of the call that is still at work.
    fn transferring(bus: &mut RamBus) -> Step<u32> {
        if byte(bus, MEMORY + STATUS)? & ACTIVE == 0 {
            return Ok(0);
        }
        Ok(match byte(bus, MEMORY + OPERATION)? & 0x0C {
            0x08 => 0x8B,
            0x0C => 0x8C,
            _ => 0x8A,
        })
    }

    /// `_ADPCMOUT`, `_ADPCMAOT` and `_ADPCMLOT`. A call waits for the samples
    /// of the one before.
    fn send(&self, bus: &mut RamBus, shape: Shape, mut regs: Registers) -> Step<Answer> {
        if read_u8(bus, WORK, &self.sending)? != 0 {
            return Ok(Answer::Again(regs));
        }
        let (rate, sides) = ((regs.d1 >> 8) as u8, regs.d1 as u8);
        // The two slowest rates are the next two with half the clock.
        let slow = if rate < 2 { 0x80 } else { 0 };
        let outputs = read_u8(bus, WORK, &self.outputs)? & 0x7F | slow;
        write_u8(bus, WORK, &self.outputs, outputs)?;
        Self::put_opm(bus, OPM_OUTPUTS, outputs)?;
        let divider = if rate < 2 { rate } else { rate - 2 };
        let silent = match sides & 3 {
            0 => 3,
            3 => 0,
            side => side,
        };
        let port = byte(bus, PORT_C)? & 0xF0 | divider << 2 | silent;
        set_byte(bus, PORT_C, port)?;

        write_u8(bus, WORK, &self.sending, shape.sending())?;
        set_byte(bus, SAMPLES + STATUS, 0xFF)?;
        set_byte(bus, SAMPLES + OPERATION, 0x32 | shape.operation())?;
        set_byte(bus, ADPCM_COMMAND, ADPCM_PLAY)?;
        let piece = regs.d2.min(PIECE);
        if shape == Shape::Plain {
            set_word(bus, SAMPLES + COUNT, piece)?;
            set_long(bus, SAMPLES + PLACE, regs.a1)?;
        } else {
            set_word(bus, SAMPLES + BLOCKS, regs.d2)?;
            set_long(bus, SAMPLES + CHAIN, regs.a1)?;
        }
        set_byte(bus, SAMPLES + CONTROL, START)?;
        if shape == Shape::Plain && piece == PIECE {
            regs.a1 = regs.a1.wrapping_add(PIECE);
            return Ok(Self::next_piece(regs, 0x60));
        }
        regs.d0 = u32::from(divider) << 8 | u32::from(port);
        Ok(Answer::Done(regs))
    }

    /// `_ADPCMMOD`: end, rest or go on.
    fn steer(&self, bus: &mut RamBus, how: u32) -> Step<u32> {
        match how {
            0 => {
                set_byte(bus, SAMPLES + CONTROL, ABORT)?;
                self.fall_silent(bus)?;
            }
            1 => set_byte(bus, SAMPLES + CONTROL, HALT)?,
            2 => set_byte(bus, SAMPLES + CONTROL, GO_ON)?,
            _ => return Ok(REFUSED),
        }
        Ok(0)
    }

    fn put_opm(bus: &mut RamBus, register: u8, value: u8) -> Step {
        set_byte(bus, OPM_SELECT, register)?;
        set_byte(bus, OPM_DATA, value)
    }

    /// `_OPMSET`. The two top bits of `$1B` are of the ADPCM chip and of the
    /// floppy, and stay.
    fn set_opm(&self, bus: &mut RamBus, register: u8, value: u8) -> Step<u8> {
        let mut value = value;
        if register == OPM_OUTPUTS {
            value = read_u8(bus, WORK, &self.outputs)? & 0xC0 | value & 0x3F;
            write_u8(bus, WORK, &self.outputs, value)?;
        }
        Self::put_opm(bus, register, value)?;
        Ok(value)
    }

    /// `_OPMINTST` to `_PRNINTST`: call A1 at an interrupt, or no longer when
    /// it is 0. Refused, with the routine that is there, when one is.
    fn ask(&self, bus: &mut RamBus, function: u16, regs: Registers) -> Step<u32> {
        let hook = hook(function);
        let vector = hook.vector * 4;
        let (rate, count) = ((regs.d1 >> 8) as u8, regs.d1 as u8);
        if regs.a1 == 0 {
            Self::switch(bus, &hook, false)?;
            if function == 0x6B {
                let mode = byte(bus, MFP + TIMER_CD_MODE)? & 0xF0;
                set_byte(bus, MFP + TIMER_CD_MODE, mode)?;
            }
            set_long(bus, vector, hook.vector << 24 | self.nothing)?;
            return Ok(0);
        }
        let there = reached(bus.read_long(GuestAddr(vector)))?;
        if there >> 24 != hook.vector {
            return Ok(there);
        }
        set_long(bus, vector, regs.a1)?;
        match function {
            0x6B => {
                let mode = byte(bus, MFP + TIMER_CD_MODE)? & 0xF0;
                set_byte(bus, MFP + TIMER_CD_MODE, mode)?;
                set_byte(bus, MFP + TIMER_D_COUNT, count)?;
                set_byte(bus, MFP + TIMER_CD_MODE, mode | rate & 7)?;
            }
            0x6C => {
                let edges = byte(bus, MFP + EDGES)? & !DISPLAY_EDGE;
                let edge = if rate & 1 != 0 { DISPLAY_EDGE } else { 0 };
                set_byte(bus, MFP + EDGES, edges | edge)?;
                set_byte(bus, MFP + TIMER_A_MODE, 0)?;
                set_byte(bus, MFP + TIMER_A_COUNT, count)?;
                set_byte(bus, MFP + TIMER_A_MODE, COUNT_EVENTS)?;
            }
            0x6D => set_word(bus, CRTC_RASTER, regs.d1)?,
            _ => {}
        }
        Self::switch(bus, &hook, true)?;
        Ok(0)
    }

    fn switch(bus: &mut RamBus, hook: &Hook, on: bool) -> Step {
        let mut change = |at: u32, bit: u8, keep: u8| {
            let old = byte(bus, at)? & keep;
            set_byte(bus, at, if on { old | bit } else { old & !bit })
        };
        match hook.source {
            Some((group, bit)) => {
                change(MFP + ENABLE + group * 2, bit, 0xFF)?;
                change(MFP + MASK + group * 2, bit, 0xFF)
            }
            None => change(IOC, PRINTER, 0x0F),
        }
    }
}
