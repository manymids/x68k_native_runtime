//! Sprites and backgrounds: IOCS `$C0`–`$CF` for M3.
//!
//! All of it is in the registers and the pattern memory of the sprite chip,
//! which a program reads and writes too. The rules are those M0 shows
//! (`tests/guest/screen/sprite.c`, reports/p4-s2.md).

use xnr_cpu::M68kCpu;
use xnr_machine::{BusError, RamBus};
use xnr_types::GuestAddr;

use crate::layout::AccessError;
use crate::video::standard_color;

/// Four words for each of 128 sprites: x, y, pattern and priority.
const REGISTERS: u32 = 0x00EB_0000;
const SPRITES: u32 = 128;
/// x and y of each background, then what is shown.
const SCROLL: u32 = 0x00EB_0800;
const CONTROL: u32 = 0x00EB_0808;
const SHOWN: u16 = 0x0200;
const PATTERNS: u32 = 0x00EB_8000;
/// The two pages of 64 by 64 cells.
const CELLS: u32 = 0x00EB_C000;
const PAGE: u32 = 0x2000;
/// Sixteen blocks of sixteen colours. The first is the text screen's.
const COLORS: u32 = 0x00E8_2200;
const VIDEO_ENABLE: u32 = 0x00E8_2600;
const SPRITES_ENABLED: u16 = 0x0040;

const REFUSED: u32 = 0xFFFF_FFFF;
/// Block 0 of the colours is not for sprites.
const NOT_FOR_SPRITES: u32 = 0xFFFF_FFFE;
/// An argument that leaves what is there.
const KEEP: u32 = 0xFFFF_FFFF;

type Step<T = ()> = Result<T, AccessError>;

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

fn read(bus: &mut RamBus, at: u32) -> Step<u32> {
    reached(bus.read_word(GuestAddr(at))).map(u32::from)
}

fn write(bus: &mut RamBus, at: u32, value: u32) -> Step {
    reached(bus.write_word(GuestAddr(at), value as u16))
}

fn fill(bus: &mut RamBus, at: u32, bytes: u32, value: u32) -> Step {
    (0..bytes)
        .step_by(2)
        .try_for_each(|offset| write(bus, at + offset, value))
}

/// How many ends of a picture a call waits for first. Bit 31 of D1 says that
/// the caller has waited.
pub fn pictures(function: u16, d1: u32) -> u8 {
    match function {
        0xC0 => 2,
        0xC6 | 0xC8 | 0xCF if d1 & 0x8000_0000 == 0 => 1,
        _ => 0,
    }
}

/// D0 of a call. `possible` is whether the screen has a size with sprites.
pub fn call(function: u16, cpu: &mut M68kCpu, bus: &mut RamBus, possible: bool) -> Step<u32> {
    let [_, d1, d2, d3, d4, d5, ..] = cpu.regs().d;
    let a1 = cpu.regs().a[1];
    if !possible && !matches!(function, 0xC2 | 0xCF) {
        return Ok(REFUSED);
    }
    let register = REGISTERS + d1 % SPRITES * 8;
    let scroll = SCROLL + (d1 & 1) * 4;
    let shift = (d1 & 1) * 3;
    let page = CELLS + (d1 & 1) * PAGE;
    let cell = page + ((d3 & 63) * 64 + (d2 & 63)) * 2;
    match function {
        0xC0 => {
            fill(bus, REGISTERS, SPRITES * 8, 0)?;
            fill(bus, SCROLL, 10, 0)?;
            fill(bus, PATTERNS, CELLS + 2 * PAGE - PATTERNS, 0)?;
            for color in 16..256 {
                let value = standard_color(color as u16 & 15);
                write(bus, COLORS + color * 2, value.into())?;
            }
        }
        0xC1 => {
            let (control, enable) = (read(bus, CONTROL)?, read(bus, VIDEO_ENABLE)?);
            write(bus, CONTROL, control | u32::from(SHOWN))?;
            write(bus, VIDEO_ENABLE, enable | u32::from(SPRITES_ENABLED))?;
        }
        0xC2 => {
            let (control, enable) = (read(bus, CONTROL)?, read(bus, VIDEO_ENABLE)?);
            write(bus, CONTROL, control & !u32::from(SHOWN))?;
            write(bus, VIDEO_ENABLE, enable & !u32::from(SPRITES_ENABLED))?;
            return Ok(function.into());
        }
        0xC3 => fill(bus, PATTERNS + (d1 & 0xFF) * 128, 128, 0)?,
        0xC4 | 0xC5 => {
            let (pattern, bytes) = if d2 == 0 {
                (PATTERNS + (d1 & 0xFF) * 32, 32)
            } else {
                (PATTERNS + (d1 & 0xFF) * 128, 128)
            };
            // By words: the shapes take a lone byte into both halves of a word.
            for offset in (0..bytes).step_by(2) {
                let (inside, outside) = (pattern + offset, a1.wrapping_add(offset));
                let (from, to) = if function == 0xC4 {
                    (outside, inside)
                } else {
                    (inside, outside)
                };
                let word = reached(bus.read_word(GuestAddr(from)))?;
                reached(bus.write_word(GuestAddr(to), word))?;
            }
        }
        0xC6 => {
            let priority = if d5 == KEEP { KEEP } else { d5 & 3 };
            for (index, value) in (0..).zip([d2, d3, d4, priority]) {
                if value != KEEP {
                    write(bus, register + index * 2, value)?;
                }
            }
        }
        0xC7 => {
            for index in 0..4 {
                let value = read(bus, register + index * 2)?;
                cpu.set_d(2 + index as usize, value);
            }
        }
        0xC8 => {
            for (index, value) in (0..).zip([d2, d3]) {
                if value != KEEP {
                    write(bus, scroll + index * 2, value)?;
                }
            }
        }
        0xC9 => {
            for index in 0..2 {
                let value = read(bus, scroll + index * 2)?;
                cpu.set_d(2 + index as usize, value);
            }
        }
        0xCA => {
            let mut control = read(bus, CONTROL)?;
            if d2 != KEEP {
                control = control & !(6 << shift) | (d2 & 3) << 1 << shift;
            }
            if d3 != KEEP {
                control = control & !(1 << shift) | (d3 & 1) << shift;
            }
            write(bus, CONTROL, control)?;
        }
        0xCB => return Ok(read(bus, CONTROL)? >> shift & 7),
        0xCC => fill(bus, page, PAGE, d2)?,
        0xCD => write(bus, cell, d4)?,
        0xCE => return read(bus, cell),
        _ => {
            // With no block, the number counts through all of them.
            let block = if d2 & 15 == 0 { d1 >> 4 & 15 } else { d2 & 15 };
            if block == 0 {
                return Ok(NOT_FOR_SPRITES);
            }
            let at = COLORS + (block * 16 + (d1 & 15)) * 2;
            let before = read(bus, at)?;
            if d3 != KEEP {
                write(bus, at, d3)?;
            }
            return Ok(before);
        }
    }
    Ok(0)
}
