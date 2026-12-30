//! The text cursor: `_B_CURON`, `_B_CUROFF` and `_B_LOCATE` as IPLROM 1.1 has
//! them. M1 replaces `_B_LOCATE`. M3 answers all three.
//!
//! The cursor lives only in the guest's IOCS work (SYS-002). This file keeps
//! the offsets of that work and no copy of its values.

use xnr_abi::ServiceOutcome;
use xnr_cpu::M68kCpu;
use xnr_machine::{RamBus, TVRAM_BASE, TVRAM_PLANE};
use xnr_types::GuestAddr;

use crate::layout::{read_u16, read_u32, read_u8, write_u16, write_u8, AccessError, Field, Layout};

/// D1 that asks for the position without moving the cursor.
const QUERY: u16 = 0xFFFF;

/// D0 when the column or the row is past the limit.
const REFUSED: u32 = 0xFFFF_FFFF;

/// Ticks `_B_CURON` leaves until the next blink.
const BLINK_TICKS: u16 = 5;

/// Ticks between blinks.
const BLINK_PERIOD: u16 = 50;

const N: u16 = 8;
const Z: u16 = 4;

const WORK: GuestAddr = GuestAddr(0);

#[derive(Debug, Clone)]
pub struct CursorWork {
    pub max_column: Field,
    pub max_row: Field,
    pub column: Field,
    pub row: Field,
    console_offset: Field,
    drawn: Field,
    enabled: Field,
    pub locked: Field,
    timer: Field,
    period: Field,
}

impl CursorWork {
    pub fn new(work: &Layout) -> Result<Self, AccessError> {
        let field = |name| work.get(name).cloned();
        Ok(Self {
            max_column: field("cursor_max_column")?,
            max_row: field("cursor_max_row")?,
            column: field("cursor_column")?,
            row: field("cursor_row")?,
            console_offset: field("console_offset")?,
            drawn: field("cursor_drawn")?,
            enabled: field("cursor_enabled")?,
            locked: field("cursor_locked")?,
            timer: field("cursor_timer")?,
            period: field("cursor_period")?,
        })
    }

    /// Column in the high word and row in the low one.
    pub fn position(&self, bus: &mut RamBus) -> Result<u32, AccessError> {
        let column = read_u16(bus, WORK, &self.column)?;
        let row = read_u16(bus, WORK, &self.row)?;
        Ok((u32::from(column) << 16) | u32::from(row))
    }

    pub fn start_blinking(&self, bus: &mut RamBus) -> Result<(), AccessError> {
        write_u16(bus, WORK, &self.period, BLINK_PERIOD)?;
        write_u16(bus, WORK, &self.timer, BLINK_PERIOD)
    }

    /// One timer interrupt. The cursor blinks when the count runs out.
    pub fn tick(&self, bus: &mut RamBus) -> Result<(), AccessError> {
        let left = read_u16(bus, WORK, &self.timer)?.wrapping_sub(1);
        if left != 0 {
            return write_u16(bus, WORK, &self.timer, left);
        }
        let period = read_u16(bus, WORK, &self.period)?;
        write_u16(bus, WORK, &self.timer, period)?;
        if read_u8(bus, WORK, &self.enabled)? == 0 {
            return Ok(());
        }
        let drawn = read_u8(bus, WORK, &self.drawn)?;
        write_u8(bus, WORK, &self.drawn, !drawn)?;
        self.invert_cell(bus)
    }

    /// `_B_CURON`. The blink timer draws the cursor later.
    pub fn turn_on(&self, bus: &mut RamBus) -> Result<(), AccessError> {
        if read_u8(bus, WORK, &self.locked)? != 0 || read_u8(bus, WORK, &self.enabled)? != 0 {
            return Ok(());
        }
        write_u16(bus, WORK, &self.timer, BLINK_TICKS)?;
        write_u8(bus, WORK, &self.enabled, 0xFF)?;
        write_u8(bus, WORK, &self.drawn, 0)
    }

    /// `_B_CUROFF`. A cursor that is on the screen is inverted back.
    pub fn turn_off(&self, bus: &mut RamBus) -> Result<(), AccessError> {
        if read_u8(bus, WORK, &self.locked)? != 0 {
            return Ok(());
        }
        write_u16(bus, WORK, &self.timer, BLINK_TICKS)?;
        write_u8(bus, WORK, &self.enabled, 0)?;
        if read_u8(bus, WORK, &self.drawn)? != 0 {
            self.invert_cell(bus)?;
            write_u8(bus, WORK, &self.drawn, 0)?;
        }
        Ok(())
    }

    /// `$AE`: `_B_CURON` and `_B_CUROFF` count again, and the cursor shows.
    pub fn unlock(&self, bus: &mut RamBus) -> Result<(), AccessError> {
        write_u8(bus, WORK, &self.locked, 0)?;
        self.turn_on(bus)
    }

    /// `$AF`: no cursor until [`Self::unlock`].
    pub fn lock(&self, bus: &mut RamBus) -> Result<(), AccessError> {
        write_u8(bus, WORK, &self.locked, 0)?;
        self.turn_off(bus)?;
        write_u8(bus, WORK, &self.locked, 0xFF)
    }

    /// Where a cursor that is on has its cell, as an offset in a plane, and
    /// whether the cell is inverted now.
    pub fn cell(&self, bus: &mut RamBus) -> Result<Option<(u32, bool)>, AccessError> {
        if read_u8(bus, WORK, &self.enabled)? == 0 {
            return Ok(None);
        }
        let drawn = read_u8(bus, WORK, &self.drawn)? != 0;
        Ok(Some((self.cell_offset(bus)?, drawn)))
    }

    /// A cursor past the last column shows on the last one.
    fn cell_offset(&self, bus: &mut RamBus) -> Result<u32, AccessError> {
        let last = read_u16(bus, WORK, &self.max_column)?;
        let column = read_u16(bus, WORK, &self.column)?.min(last);
        let row = read_u16(bus, WORK, &self.row)?;
        Ok(read_u32(bus, WORK, &self.console_offset)?
            .wrapping_add(u32::from(row) * CELL_ROW_BYTES)
            .wrapping_add(u32::from(column)))
    }

    /// Invert the cell on planes 0 and 1.
    fn invert_cell(&self, bus: &mut RamBus) -> Result<(), AccessError> {
        let offset = self.cell_offset(bus)?;
        let mode = separate_planes(bus)?;
        for plane in 0..2 {
            for line in 0..16 {
                let at = text_address(plane, offset.wrapping_add(line * LINE_BYTES));
                let byte = bus.read_byte(at).map_err(|_| AccessError::Range)?;
                bus.write_byte(at, !byte).map_err(|_| AccessError::Range)?;
            }
        }
        restore_access(bus, mode)
    }

    /// `_B_LOCATE`, or `None` when the guest's work cannot be reached.
    pub fn locate(&self, cpu: &mut M68kCpu, bus: &mut RamBus) -> Option<ServiceOutcome> {
        self.try_locate(cpu, bus).ok()
    }

    fn try_locate(
        &self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
    ) -> Result<ServiceOutcome, AccessError> {
        let to_column = cpu.regs().d[1] as u16;
        let to_row = cpu.regs().d[2] as u16;
        self.move_to(bus, to_column, to_row)
            .map(|(d0, ccr)| finish(cpu, d0, ccr))
    }

    /// The old position and the condition codes the ROM has with it.
    pub fn move_to(
        &self,
        bus: &mut RamBus,
        to_column: u16,
        to_row: u16,
    ) -> Result<(u32, u16), AccessError> {
        let before = self.position(bus)?;
        if to_column == QUERY {
            return Ok((before, Z));
        }
        if to_column > read_u16(bus, WORK, &self.max_column)?
            || to_row > read_u16(bus, WORK, &self.max_row)?
        {
            return Ok((REFUSED, N));
        }
        // The ROM turns the cursor off and on around the move, so the call
        // leaves it enabled even when the guest had turned it off.
        self.turn_off(bus)?;
        write_u16(bus, WORK, &self.column, to_column)?;
        write_u16(bus, WORK, &self.row, to_row)?;
        self.turn_on(bus)?;
        let n = if before & 0x8000_0000 != 0 { N } else { 0 };
        let z = if before == 0 { Z } else { 0 };
        Ok((before, n | z))
    }
}

/// CRTC register `$2A`: which planes a write reaches, and the bit mask.
const ACCESS_MODE: GuestAddr = GuestAddr(0x00E8_002A);

/// Bytes from one raster line to the next.
pub const LINE_BYTES: u32 = 128;

/// Bytes from one text row to the next.
pub const CELL_ROW_BYTES: u32 = 16 * LINE_BYTES;

/// Address of `offset` in a text plane. The offset wraps inside the plane, so
/// that a damaged work area cannot reach the registers behind the text VRAM.
pub fn text_address(plane: u32, offset: u32) -> GuestAddr {
    GuestAddr(TVRAM_BASE + plane * TVRAM_PLANE + offset % TVRAM_PLANE)
}

/// Make text writes go to the plane of their address, unmasked. Returns the
/// register for [`restore_access`].
pub fn separate_planes(bus: &mut RamBus) -> Result<u16, AccessError> {
    let mode = bus.read_word(ACCESS_MODE).map_err(|_| AccessError::Range)?;
    bus.write_word(ACCESS_MODE, mode & 0x00FF)
        .map_err(|_| AccessError::Range)?;
    Ok(mode)
}

pub fn restore_access(bus: &mut RamBus, mode: u16) -> Result<(), AccessError> {
    bus.write_word(ACCESS_MODE, mode)
        .map_err(|_| AccessError::Range)
}

/// D0 and the CCR the ROM routine has at its `RTS`. X is not touched. A call
/// through TRAP #15 does not show this CCR: the dispatcher restores SR.
fn finish(cpu: &mut M68kCpu, d0: u32, nzvc: u16) -> ServiceOutcome {
    cpu.set_d(0, d0);
    let sr = cpu.regs().sr;
    cpu.set_sr((sr & !0x000F) | nzvc);
    ServiceOutcome::Return { cost: 0 }
}
