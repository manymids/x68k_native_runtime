//! The text screen of M3: IOCS `$1E`–`$2F` on the guest's IOCS work and VRAM.
//! The drawing calls are in [`crate::video`], [`crate::raster`] and
//! [`crate::graphic`], and start from here.
//!
//! The position, limits, colour, half-read character and escape sequence are
//! all in guest RAM (SYS-006). The rules are IPLROM 1.1's and are listed in
//! `reports/p3-text.md`.

use std::cell::Cell;

use xnr_abi::ServiceOutcome;
use xnr_cpu::M68kCpu;
use xnr_machine::{BusError, RamBus, TVRAM_BASE};
use xnr_types::GuestAddr;

use crate::cost::Place;
use crate::cursor::{
    restore_access, separate_planes, text_address, CursorWork, CELL_ROW_BYTES, LINE_BYTES,
};
use crate::fonts::{is_lead_byte, Fonts, Shape, Size, SRAM_SHAPES};
use crate::graphic::Graphic;
use crate::keyboard::{SRAM_CURSOR_KEYS, SRAM_KANA_ORDER};
use crate::layout::{
    read_u16, read_u32, read_u8, write_u16, write_u32, write_u8, AccessError, Field, Layout,
};
use crate::raster::Raster;
use crate::sprite;
use crate::video::Video;

/// The bits M0 keeps of where the console starts.
const CONSOLE_OFFSETS: u32 = 0x007F_FFFF;
const WORK: GuestAddr = GuestAddr(0);
const ESC: u16 = 0x1B;

/// D0 of a call whose argument is out of range.
const REFUSED: u32 = 0xFFFF_FFFF;

/// The whole bitmap is 64 rows high. A damaged limit does not go past it.
const ALL_ROWS: u32 = 64;

/// Raster units in one text row.
const ROW_RASTERS: u32 = 4;

const ESCAPE_BYTES: u32 = 10;

/// The row DOS keeps for the function keys, and the column of each.
const KEY_ROW: u32 = 31;
const WIDE_KEYS: [u32; 10] = [2, 11, 20, 29, 38, 50, 59, 68, 77, 86];
const NARROW_KEYS: [u32; 10] = [2, 8, 14, 20, 26, 33, 39, 45, 51, 57];
/// From this last column on, the row has the wide labels.
const WIDE_COLUMNS: u16 = 95;

const CRTC_RASTER: GuestAddr = GuestAddr(0x00E8_002C);
const CRTC_PORT: GuestAddr = GuestAddr(0x00E8_0480);

/// System port that allows SRAM writes while it holds [`SRAM_OPEN`].
const SRAM_LOCK: GuestAddr = GuestAddr(0x00E8_E00D);
const SRAM_OPEN: u8 = 0x31;

const BOLD: u8 = 4;
const REVERSED: u8 = 8;
const START_COLOR: u8 = 3;

type Step<T = ()> = Result<T, AccessError>;

/// Which part of a row or of the screen an erase call covers.
#[derive(Clone, Copy)]
enum Part {
    ToEnd,
    FromStart,
    All,
}

impl Part {
    fn from_argument(value: u16) -> Option<Self> {
        match value as u8 {
            0 => Some(Self::ToEnd),
            1 => Some(Self::FromStart),
            2 => Some(Self::All),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextScreen {
    cursor: CursorWork,
    /// Rows that went out at the top, for who compares the text with that of
    /// before. It does nothing to the machine, and no state has it.
    rolled: Cell<u64>,
    video: Video,
    text_vram: Field,
    console_offset: Field,
    escape_tail: Field,
    escape_buffer: Field,
    pending: Field,
    color: Field,
    saved_color: Field,
    saved_column: Field,
    saved_row: Field,
    fonts: Fonts,
    pub(crate) graphic: Graphic,
    raster: Raster,
}

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

impl TextScreen {
    pub fn new(work: &Layout) -> Step<Self> {
        let field = |name| work.get(name).cloned();
        Ok(Self {
            cursor: CursorWork::new(work)?,
            rolled: Cell::new(0),
            video: Video::new(work)?,
            text_vram: field("text_vram")?,
            console_offset: field("console_offset")?,
            escape_tail: field("escape_tail")?,
            escape_buffer: field("escape_buffer")?,
            pending: field("pending_byte")?,
            color: field("text_color")?,
            saved_color: field("saved_color")?,
            saved_column: field("saved_column")?,
            saved_row: field("saved_row")?,
            fonts: Fonts::new(work)?,
            graphic: Graphic::new(work)?,
            raster: Raster::new(work)?,
        })
    }

    /// Mode 16 with 31 of its 32 rows, which is what Human68k leaves to a
    /// program, and white text.
    pub fn start(&self, bus: &mut RamBus) -> Step {
        // An erased SRAM would choose the other shapes and keys. The ROM
        // stores 0.
        reached(bus.write_byte(SRAM_LOCK, SRAM_OPEN))?;
        for setting in [SRAM_SHAPES, SRAM_CURSOR_KEYS, SRAM_KANA_ORDER] {
            reached(bus.write_byte(setting, 0))?;
        }
        reached(bus.write_byte(SRAM_LOCK, 0))?;
        write_u8(bus, WORK, &self.color, START_COLOR)?;
        write_u8(bus, WORK, &self.saved_color, START_COLOR)?;
        self.cursor.start_blinking(bus)?;
        self.video.start(bus, &self.cursor)?;
        self.graphic.start(bus)?;
        self.raster.start(bus)?;
        write_u16(bus, WORK, &self.cursor.max_row, 30)
    }

    /// One timer interrupt.
    pub fn tick(&self, bus: &mut RamBus) -> Step {
        self.cursor.tick(bus)
    }

    /// Column in the high word and row in the low one.
    /// How many rows went out at the top since the machine began, all of them for
    /// a screen that was cleared, and which rows of the plane the console has.
    pub(crate) fn rolled(&self, bus: &mut RamBus) -> Option<(u64, u32, u32)> {
        let first = read_u32(bus, WORK, &self.console_offset).ok()? / CELL_ROW_BYTES;
        let rows = u32::from(self.max_row(bus).ok()?) + 1;
        Some((self.rolled.get(), first, rows))
    }

    /// See [`CursorWork::cell`].
    pub(crate) fn cursor_cell(&self, bus: &mut RamBus) -> Option<(u32, bool)> {
        self.cursor.cell(bus).ok().flatten()
    }

    pub(crate) fn cursor_place(&self, bus: &mut RamBus) -> Step<Place> {
        Ok(Place {
            column: self.column(bus)?.into(),
            row: self.row(bus)?.into(),
            last_column: self.max_column(bus)?.into(),
            last_row: self.max_row(bus)?.into(),
        })
    }

    pub fn position(&self, bus: &mut RamBus) -> Step<u32> {
        self.cursor.position(bus)
    }

    /// Answer one IOCS call, or `None` when this screen has no such call or
    /// the guest's work cannot be reached.
    pub fn serve(
        &self,
        function: u16,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
    ) -> Option<ServiceOutcome> {
        if function == 0x23 {
            return self.cursor.locate(cpu, bus);
        }
        let d0 = self.call(function, cpu, bus).ok()??;
        cpu.set_d(0, d0);
        Some(ServiceOutcome::Return { cost: 0 })
    }

    fn call(&self, function: u16, cpu: &mut M68kCpu, bus: &mut RamBus) -> Step<Option<u32>> {
        if let Some(d0) = self.stroke(function, cpu.regs().d[1] as u16, bus)? {
            return Ok(Some(d0));
        }
        let done = match function {
            0x2E => self.console(cpu, bus),
            0x2F => self.message(cpu, bus),
            _ => return self.drawing(function, cpu, bus),
        };
        done.map(Some)
    }

    /// The calls with one number at most, as DOS makes them too.
    pub(crate) fn stroke(&self, function: u16, count: u16, bus: &mut RamBus) -> Step<Option<u32>> {
        let done = match function {
            0x1E => self.cursor.turn_on(bus).map(|()| u32::from(function)),
            0x1F => self.cursor.turn_off(bus).map(|()| u32::from(function)),
            0x22 => self.set_color(bus, count),
            0x24 => self.moving(bus, |bus| self.line_feed(bus)),
            0x25 => self.moving(bus, |bus| self.reverse_line_feed(bus)),
            0x26 => self.moving(bus, |bus| self.up(bus, count)),
            0x27 => self.moving(bus, |bus| self.down(bus, count)),
            0x28 => self.moving(bus, |bus| self.right(bus, count)),
            0x29 => self.moving(bus, |bus| self.left(bus, count)),
            0x2A => self.with_cursor_off(bus, |bus| self.erase_screen(bus, count)),
            0x2B => self.with_cursor_off(bus, |bus| self.erase_row(bus, count)),
            0x2C => self.moving(bus, |bus| self.insert_rows(bus, count)),
            0x2D => self.moving(bus, |bus| self.delete_rows(bus, count)),
            0xAE => self.cursor.unlock(bus).map(|()| u32::from(function)),
            0xAF => self.cursor.lock(bus).map(|()| u32::from(function)),
            _ => return Ok(None),
        };
        done.map(Some)
    }

    /// Whether the screen has a size with sprites.
    pub fn has_sprites(&self, bus: &mut RamBus) -> Step<bool> {
        self.video.has_sprites(bus)
    }

    /// The calls that do not belong to the console.
    fn drawing(&self, function: u16, cpu: &mut M68kCpu, bus: &mut RamBus) -> Step<Option<u32>> {
        if let 0xC0..=0xCF = function {
            let possible = self.has_sprites(bus)?;
            return sprite::call(function, cpu, bus, possible).map(Some);
        }
        if let Some(d0) = self
            .video
            .call(function, cpu, bus, &self.cursor, &self.graphic)?
        {
            return Ok(Some(d0));
        }
        if let Some(d0) = self.raster.call(function, cpu, bus, &self.fonts)? {
            return Ok(Some(d0));
        }
        let regs = cpu.regs();
        self.graphic
            .call(function, regs.d, regs.a[1], bus, &self.fonts)
    }

    pub fn fonts(&self) -> &Fonts {
        &self.fonts
    }

    pub fn fonts_mut(&mut self) -> &mut Fonts {
        &mut self.fonts
    }

    /// Where `_FNTADR` finds a character.
    pub fn find_shape(&self, bus: &mut RamBus, code: u16, size: Size) -> Step<Shape> {
        self.fonts.find(bus, code, size)
    }

    pub(crate) fn with_cursor_off<T>(
        &self,
        bus: &mut RamBus,
        action: impl FnOnce(&mut RamBus) -> Step<T>,
    ) -> Step<T> {
        self.cursor.turn_off(bus)?;
        let done = action(bus)?;
        self.cursor.turn_on(bus)?;
        Ok(done)
    }

    fn moving(&self, bus: &mut RamBus, action: impl FnOnce(&mut RamBus) -> Step) -> Step<u32> {
        self.with_cursor_off(bus, action).map(|()| 0)
    }

    // ---- Position ----

    fn column(&self, bus: &mut RamBus) -> Step<u16> {
        read_u16(bus, WORK, &self.cursor.column)
    }

    fn row(&self, bus: &mut RamBus) -> Step<u16> {
        read_u16(bus, WORK, &self.cursor.row)
    }

    fn max_column(&self, bus: &mut RamBus) -> Step<u16> {
        read_u16(bus, WORK, &self.cursor.max_column)
    }

    fn max_row(&self, bus: &mut RamBus) -> Step<u16> {
        read_u16(bus, WORK, &self.cursor.max_row)
    }

    fn set_column(&self, bus: &mut RamBus, value: u16) -> Step {
        write_u16(bus, WORK, &self.cursor.column, value)
    }

    fn set_row(&self, bus: &mut RamBus, value: u16) -> Step {
        write_u16(bus, WORK, &self.cursor.row, value)
    }

    fn line_feed(&self, bus: &mut RamBus) -> Step {
        let row = self.row(bus)?.wrapping_add(1);
        if row <= self.max_row(bus)? {
            self.set_row(bus, row)
        } else {
            self.scroll_up(bus)
        }
    }

    fn reverse_line_feed(&self, bus: &mut RamBus) -> Step {
        match self.row(bus)? {
            0 => self.scroll_down(bus),
            row => self.set_row(bus, row - 1),
        }
    }

    fn new_line(&self, bus: &mut RamBus) -> Step {
        self.set_column(bus, 0)?;
        self.line_feed(bus)
    }

    /// The cursor may stand one past the last column. The next character or
    /// step then starts a new line first.
    fn wrap_if_past_the_end(&self, bus: &mut RamBus) -> Step {
        if self.column(bus)? > self.max_column(bus)? {
            self.new_line(bus)?;
        }
        Ok(())
    }

    fn advance(&self, bus: &mut RamBus) -> Step {
        self.wrap_if_past_the_end(bus)?;
        let column = self.column(bus)?;
        self.set_column(bus, column.wrapping_add(1))
    }

    /// A move above the top row does nothing at all.
    fn up(&self, bus: &mut RamBus, count: u16) -> Step {
        match self.row(bus)?.checked_sub(distance(count)) {
            Some(row) => self.set_row(bus, row),
            None => Ok(()),
        }
    }

    fn down(&self, bus: &mut RamBus, count: u16) -> Step {
        let row = self.row(bus)?.wrapping_add(distance(count));
        let last = self.max_row(bus)?;
        self.set_row(bus, row.min(last))
    }

    fn right(&self, bus: &mut RamBus, count: u16) -> Step {
        let column = self.column(bus)?.wrapping_add(distance(count));
        let last = self.max_column(bus)?;
        self.set_column(bus, column.min(last))
    }

    fn left(&self, bus: &mut RamBus, count: u16) -> Step {
        let column = self.column(bus)?.saturating_sub(distance(count));
        self.set_column(bus, column)
    }

    // ---- Characters ----

    /// `_B_PUTC`: one byte of a stream, or a whole two-byte character.
    pub fn put(&self, bus: &mut RamBus, code: u16) -> Step {
        let code = match read_u8(bus, WORK, &self.pending)? {
            0 if code == ESC || (code < 0x100 && is_lead_byte(code as u8)) => {
                write_u8(bus, WORK, &self.pending, code as u8)?;
                return write_u32(bus, WORK, &self.escape_tail, self.escape_buffer.offset);
            }
            0 => code,
            0x1B => return self.escape(bus, code as u8),
            lead => {
                write_u8(bus, WORK, &self.pending, 0)?;
                u16::from_be_bytes([lead, code as u8])
            }
        };
        self.with_cursor_off(bus, |bus| {
            if code != 8 {
                self.wrap_if_past_the_end(bus)?;
            }
            if code < 0x20 {
                self.control(bus, code)
            } else {
                self.print(bus, code)
            }
        })
    }

    fn print(&self, bus: &mut RamBus, code: u16) -> Step {
        let double = (0x8140..0xF000).contains(&code);
        if double && self.column(bus)? == self.max_column(bus)? {
            // No room for both halves: a space fills the last column.
            self.draw_at_cursor(bus, 0x20)?;
            self.new_line(bus)?;
        }
        self.draw_at_cursor(bus, code)?;
        self.advance(bus)?;
        if double {
            self.advance(bus)?;
        }
        Ok(())
    }

    fn control(&self, bus: &mut RamBus, code: u16) -> Step {
        match code {
            0x08 => match (self.column(bus)?, self.row(bus)?) {
                (0, 0) => Ok(()),
                (0, row) => {
                    let last = self.max_column(bus)?;
                    self.set_column(bus, last)?;
                    self.set_row(bus, row - 1)
                }
                (column, _) => self.set_column(bus, column - 1),
            },
            0x09 => {
                let column = self.column(bus)?.wrapping_add(8) & !7;
                if column > self.max_column(bus)? {
                    self.new_line(bus)
                } else {
                    self.set_column(bus, column)
                }
            }
            0x0A => self.line_feed(bus),
            0x0B => {
                let row = self.row(bus)?;
                self.set_row(bus, row.saturating_sub(1))
            }
            0x0C => self.advance(bus),
            0x0D => self.set_column(bus, 0),
            0x1A => self.clear(bus),
            0x1E => self.home(bus),
            // The bell has no sound in M3. The rest do nothing in the ROM.
            _ => Ok(()),
        }
    }

    fn home(&self, bus: &mut RamBus) -> Step {
        self.set_column(bus, 0)?;
        self.set_row(bus, 0)
    }

    fn clear(&self, bus: &mut RamBus) -> Step {
        let rows = u32::from(self.max_row(bus)?) + 1;
        self.fill_rows(bus, 0, rows)?;
        self.home(bus)
    }

    /// `_B_COLOR`: the old colour, after storing a new one below 16.
    fn set_color(&self, bus: &mut RamBus, color: u16) -> Step<u32> {
        let before = u32::from(read_u8(bus, WORK, &self.color)?);
        match color {
            0xFFFF => Ok(before),
            0..=15 => write_u8(bus, WORK, &self.color, color as u8).map(|()| before),
            _ => Ok(REFUSED),
        }
    }

    // ---- Escape sequences ----

    fn escape(&self, bus: &mut RamBus, byte: u8) -> Step {
        let first = self.escape_buffer.offset;
        // A damaged tail goes back into the buffer. The last cell is reused.
        let last = first + ESCAPE_BYTES - 1;
        let at = read_u32(bus, WORK, &self.escape_tail)?.clamp(first, last);
        reached(bus.write_byte(GuestAddr(at), byte))?;
        if at != last {
            write_u32(bus, WORK, &self.escape_tail, at + 1)?;
        }
        let mut text = [0u8; ESCAPE_BYTES as usize];
        for (index, cell) in (0..).zip(&mut text) {
            *cell = reached(bus.read_byte(GuestAddr(first + index)))?;
        }
        let complete = match text[0] {
            b'[' => byte.is_ascii_alphabetic(),
            b'=' => at == first + 2,
            _ => true,
        };
        if !complete {
            return Ok(());
        }
        self.with_cursor_off(bus, |bus| {
            match text[0] {
                b'[' => self.control_sequence(bus, &text[1..])?,
                b'=' => {
                    let place = |cell: u8| u16::from(cell).wrapping_sub(0x20);
                    self.place(bus, place(text[2]), place(text[1]))?;
                }
                b'*' => self.clear(bus)?,
                b'D' => self.line_feed(bus)?,
                b'E' => self.new_line(bus)?,
                b'M' => self.reverse_line_feed(bus)?,
                _ => {}
            }
            write_u8(bus, WORK, &self.pending, 0)
        })
    }

    /// Move there if both are inside the limits.
    fn place(&self, bus: &mut RamBus, column: u16, row: u16) -> Step {
        if column > self.max_column(bus)? || row > self.max_row(bus)? {
            return Ok(());
        }
        self.set_column(bus, column)?;
        self.set_row(bus, row)
    }

    /// `ESC [` and up to three numbers. Anything else is ignored; the ROM
    /// offers it to a guest routine, which M3 does not call.
    fn control_sequence(&self, bus: &mut RamBus, text: &[u8]) -> Step {
        if text[0] == b'>' {
            return match &text[1..3] {
                b"5l" => write_u8(bus, WORK, &self.cursor.locked, 0),
                b"5h" => write_u8(bus, WORK, &self.cursor.locked, 0xFF),
                _ => Ok(()),
            };
        }
        let mut rest = text;
        let mut numbers = [None; 3];
        let mut used = 0;
        let end = loop {
            let (number, end) = take_number(&mut rest);
            numbers[used] = number;
            used += 1;
            if end != b';' || used == numbers.len() {
                break end;
            }
        };
        let first = numbers[0];
        let count = first.unwrap_or(0);
        match (used, end) {
            (1, b'A') => self.up(bus, count),
            (1, b'B') => self.down(bus, count),
            (1, b'C') => self.right(bus, count),
            (1, b'D') => self.left(bus, count),
            (1, b'J') => self.erase_screen(bus, count).map(|_| ()),
            (1, b'K') => self.erase_row(bus, count).map(|_| ()),
            (1, b'L') => self.insert_rows(bus, count),
            (1, b'M') => self.delete_rows(bus, count),
            (1, b's') if first.is_none() => self.save(bus),
            (1, b'u') if first.is_none() => self.restore(bus),
            (2, b'H' | b'f') => {
                let row = first.unwrap_or(1).checked_sub(1);
                let column = numbers[1].unwrap_or(1).checked_sub(1);
                match (column, row) {
                    (Some(column), Some(row)) => self.place(bus, column, row),
                    _ => Ok(()),
                }
            }
            (_, b'm') => numbers[..used]
                .iter()
                .try_for_each(|number| self.attribute(bus, number.unwrap_or(0) as u8)),
            _ => Ok(()),
        }
    }

    fn attribute(&self, bus: &mut RamBus, code: u8) -> Step {
        let now = read_u8(bus, WORK, &self.color)?;
        let color = match code {
            0 => START_COLOR,
            1 => now ^ BOLD,
            7 => now ^ REVERSED,
            30..=37 => code - 30,
            40..=47 => code - 32,
            _ => return Ok(()),
        };
        write_u8(bus, WORK, &self.color, color)
    }

    fn save(&self, bus: &mut RamBus) -> Step {
        let (column, row) = (self.column(bus)?, self.row(bus)?);
        let color = read_u8(bus, WORK, &self.color)?;
        write_u16(bus, WORK, &self.saved_column, column)?;
        write_u16(bus, WORK, &self.saved_row, row)?;
        write_u8(bus, WORK, &self.saved_color, color)
    }

    fn restore(&self, bus: &mut RamBus) -> Step {
        let column = read_u16(bus, WORK, &self.saved_column)?;
        let row = read_u16(bus, WORK, &self.saved_row)?;
        let color = read_u8(bus, WORK, &self.saved_color)?;
        self.set_column(bus, column)?;
        self.set_row(bus, row)?;
        write_u8(bus, WORK, &self.color, color)
    }

    // ---- Erasing and scrolling ----

    /// What an erase stores in planes 0 and 1: a reversed colour fills the
    /// planes that colour uses.
    fn background(&self, bus: &mut RamBus) -> Step<[u8; 2]> {
        let color = read_u8(bus, WORK, &self.color)?;
        let fill = |plane: u8| {
            if color & REVERSED != 0 && color & (1 << plane) != 0 {
                0xFF
            } else {
                0
            }
        };
        Ok([fill(0), fill(1)])
    }

    /// Bytes from the start of a text plane to the cell.
    fn cell_offset(&self, bus: &mut RamBus, column: u32, row: u32) -> Step<u32> {
        let base = read_u32(bus, WORK, &self.text_vram)?.wrapping_sub(TVRAM_BASE);
        let console = read_u32(bus, WORK, &self.console_offset)?;
        Ok(base
            .wrapping_add(console)
            .wrapping_add(row.wrapping_mul(CELL_ROW_BYTES))
            .wrapping_add(column))
    }

    /// Fill `width` bytes on each of `lines` raster lines.
    fn fill(&self, bus: &mut RamBus, offset: u32, width: u32, lines: u32) -> Step {
        let values = self.background(bus)?;
        // With one value for both planes M0 joins the planes that the CRTC has,
        // whichever these are, and leaves them apart.
        let joined = values[0] == values[1];
        let mode = separate_planes(bus)?;
        if joined {
            restore_access(bus, mode | 0x0100)?;
        }
        for (plane, value) in (0..if joined { 1 } else { 2 }).zip(values) {
            for line in 0..lines {
                for column in 0..width {
                    let at = offset.wrapping_add(line * LINE_BYTES + column);
                    reached(bus.write_byte(text_address(plane, at), value))?;
                }
            }
        }
        restore_access(bus, mode & 0xFEFF)
    }

    /// Whole rows. They are 1024 dots wide, whatever the console width is.
    fn fill_rows(&self, bus: &mut RamBus, row: u32, rows: u32) -> Step {
        let offset = self.cell_offset(bus, 0, row)?;
        self.fill(bus, offset, LINE_BYTES, rows.min(ALL_ROWS) * 16)
    }

    fn erase_row(&self, bus: &mut RamBus, argument: u16) -> Step<u32> {
        let Some(part) = Part::from_argument(argument) else {
            return Ok(REFUSED);
        };
        let row = u32::from(self.row(bus)?);
        let column = self.column(bus)?;
        let last = self.max_column(bus)?;
        let (from, to) = match part {
            Part::All => return self.fill_rows(bus, row, 1).map(|()| 0),
            Part::ToEnd => (column, last),
            Part::FromStart => (0, column),
        };
        let Some(width) = to.checked_sub(from) else {
            // Past the last column there is nothing left to erase.
            return Ok(u32::from(to.wrapping_sub(from)));
        };
        let offset = self.cell_offset(bus, u32::from(from), row)?;
        let width = (u32::from(width) + 1).min(LINE_BYTES);
        self.fill(bus, offset, width, 16).map(|()| 0)
    }

    fn erase_screen(&self, bus: &mut RamBus, argument: u16) -> Step<u32> {
        let Some(part) = Part::from_argument(argument) else {
            return Ok(REFUSED);
        };
        let row = self.row(bus)?;
        match part {
            Part::All => {
                self.rolled.set(self.rolled.get() + u64::from(ALL_ROWS));
                return self.clear(bus).map(|()| 0xFFFF);
            }
            Part::ToEnd => {
                let last = self.max_row(bus)?;
                let Some(below) = last.checked_sub(row) else {
                    return Ok(u32::from(last.wrapping_sub(row)));
                };
                self.fill_rows(bus, u32::from(row) + 1, u32::from(below))?;
            }
            Part::FromStart => self.fill_rows(bus, 0, u32::from(row))?,
        }
        self.erase_row(bus, argument)
    }

    /// Copy `rows` rows with the CRTC. The rows may overlap.
    fn copy_rows(&self, bus: &mut RamBus, from: u32, to: u32, rows: u32) -> Step {
        let console = read_u32(bus, WORK, &self.console_offset)?;
        let first = (console / (CELL_ROW_BYTES / ROW_RASTERS)) & 0xFF;
        let units = rows.min(ALL_ROWS) * ROW_RASTERS;
        for step in 0..units {
            let unit = if to < from { step } else { units - 1 - step };
            let raster = |row: u32| (first + row * ROW_RASTERS + unit) & 0xFF;
            let pair = (raster(from) << 8) | raster(to);
            reached(bus.write_word(CRTC_RASTER, pair as u16))?;
            reached(bus.write_word(CRTC_PORT, 8))?;
            reached(bus.write_word(CRTC_PORT, 0))?;
        }
        Ok(())
    }

    fn scroll_up(&self, bus: &mut RamBus) -> Step {
        self.rolled.set(self.rolled.get() + 1);
        let last = u32::from(self.max_row(bus)?);
        self.copy_rows(bus, 1, 0, last)?;
        self.fill_rows(bus, last, 1)
    }

    fn scroll_down(&self, bus: &mut RamBus) -> Step {
        let last = u32::from(self.max_row(bus)?);
        self.copy_rows(bus, 0, 1, last)?;
        self.fill_rows(bus, 0, 1)
    }

    /// The cursor row, the rows from it to the bottom, and how many of those
    /// `count` covers.
    fn rows_below(&self, bus: &mut RamBus, count: u16) -> Step<(u32, u32, u32)> {
        let count = if count & 0xFF == 0 { 1 } else { count };
        let row = self.row(bus)?;
        let below = self.max_row(bus)?.wrapping_add(1).wrapping_sub(row);
        Ok((
            u32::from(row),
            u32::from(below),
            u32::from(count.min(below)),
        ))
    }

    fn insert_rows(&self, bus: &mut RamBus, count: u16) -> Step {
        let (row, below, count) = self.rows_below(bus, count)?;
        self.copy_rows(bus, row, row + count, below - count)?;
        self.fill_rows(bus, row, count)?;
        self.set_column(bus, 0)
    }

    fn delete_rows(&self, bus: &mut RamBus, count: u16) -> Step {
        let (row, below, count) = self.rows_below(bus, count)?;
        self.copy_rows(bus, row + count, row, below - count)?;
        self.fill_rows(bus, row + below - count, count)?;
        self.set_column(bus, 0)
    }

    // ---- For the console of DOS ----

    /// `_B_LOCATE`.
    pub(crate) fn move_to(&self, bus: &mut RamBus, column: u16, row: u16) -> Step<u32> {
        self.cursor.move_to(bus, column, row).map(|(d0, _)| d0)
    }

    /// The rows of the console, from `first` on. The cursor goes home.
    pub(crate) fn set_region(&self, bus: &mut RamBus, first: u16, last: u16) -> Step {
        self.with_cursor_off(bus, |bus| {
            let offset = (u32::from(first) * CELL_ROW_BYTES) & CONSOLE_OFFSETS;
            write_u32(bus, WORK, &self.console_offset, offset)?;
            write_u16(bus, WORK, &self.cursor.max_row, last)?;
            self.home(bus)
        })
    }

    /// `_CRTMOD`, and `_G_CLR_ON` when graphics are wanted.
    pub(crate) fn change_mode(&self, bus: &mut RamBus, mode: u8, graphics: bool) -> Step {
        self.video
            .show(bus, &self.cursor, &self.graphic, mode, graphics)
    }

    pub(crate) fn clear_key_row(&self, bus: &mut RamBus) -> Step {
        let base = self.key_row(bus)?;
        let mode = separate_planes(bus)?;
        for plane in 0..2 {
            for offset in 0..CELL_ROW_BYTES {
                let at = text_address(plane, base.wrapping_add(offset));
                reached(bus.write_byte(at, 0))?;
            }
        }
        restore_access(bus, mode)
    }

    fn key_row(&self, bus: &mut RamBus) -> Step<u32> {
        let base = read_u32(bus, WORK, &self.text_vram)?.wrapping_sub(TVRAM_BASE);
        Ok(base.wrapping_add(KEY_ROW * CELL_ROW_BYTES))
    }

    /// The labels of ten keys, each up to a 0. What does not fit is cut, and
    /// a half that does not fit is a space.
    pub(crate) fn draw_key_row(&self, bus: &mut RamBus, texts: &[[u8; 8]], shifted: bool) -> Step {
        let base = self.key_row(bus)?;
        let wide = self.max_column(bus)? >= WIDE_COLUMNS;
        let (cells, columns) = if wide {
            (8, WIDE_KEYS)
        } else {
            (5, NARROW_KEYS)
        };
        if shifted {
            self.draw(bus, base, START_COLOR, u16::from(b'*'))?;
        }
        for (text, column) in texts.iter().zip(columns) {
            let mut rest = text.iter().copied().take_while(|byte| *byte != 0);
            let mut cell = 0;
            while cell < cells {
                let mut code = u16::from(rest.next().unwrap_or(b' '));
                if is_lead_byte(code as u8) && !matches!(code, 0x80 | 0xF0..) {
                    code = match rest.next() {
                        Some(second) if cell + 1 < cells => code << 8 | u16::from(second),
                        _ => 0x20,
                    };
                }
                let at = base.wrapping_add(column + cell);
                cell += self.draw(bus, at, START_COLOR | REVERSED, code)?.max(1);
            }
        }
        Ok(())
    }

    // ---- Whole-console calls ----

    /// `_B_CONSOL`: set the origin (D1, in dots) and the limits (D2). Both
    /// registers return the old values.
    fn console(&self, cpu: &mut M68kCpu, bus: &mut RamBus) -> Step<u32> {
        let (origin, limits) = (cpu.regs().d[1], cpu.regs().d[2]);
        let offset = read_u32(bus, WORK, &self.console_offset)?;
        let last = (self.max_column(bus)?, self.max_row(bus)?);
        self.with_cursor_off(bus, |bus| {
            if origin != REFUSED {
                let moved = (origin & 0xFFFC) * LINE_BYTES + (origin >> 19);
                write_u32(bus, WORK, &self.console_offset, moved)?;
                self.home(bus)?;
            }
            if limits != REFUSED {
                write_u16(bus, WORK, &self.cursor.max_column, (limits >> 16) as u16)?;
                write_u16(bus, WORK, &self.cursor.max_row, limits as u16)?;
                self.home(bus)?;
            }
            Ok(())
        })?;
        let line = (offset & !511) / LINE_BYTES;
        cpu.set_d(1, ((offset % LINE_BYTES * 8) << 16) | line);
        cpu.set_d(2, (u32::from(last.0) << 16) | u32::from(last.1));
        Ok(0)
    }

    /// `_B_PUTMES`: D1 colour, D2 column, D3 row, D4 cells - 1, A1 text. A
    /// short text is padded with spaces. The cursor is not used.
    fn message(&self, cpu: &mut M68kCpu, bus: &mut RamBus) -> Step<u32> {
        let regs = cpu.regs();
        let color = regs.d[1] as u8;
        let row = regs.d[3] & 0xFFFF;
        let mut column = regs.d[2];
        let mut left = regs.d[4] as u16;
        let mut text = regs.a[1];
        let width = loop {
            let first = match take_byte(bus, &mut text)? {
                None | Some(0xFE) => b' ',
                Some(byte) => byte,
            };
            let mut code = u16::from(first);
            if is_lead_byte(first) {
                if !matches!(first, 0x80 | 0xF0..) {
                    let (fewer, none_left) = left.overflowing_sub(1);
                    left = fewer;
                    if none_left {
                        // Half of a wide character does not fit.
                        let width = self.draw_message(bus, color, column, row, 0x20)?;
                        column = add_low_word(column, width);
                        break width;
                    }
                }
                code = match take_byte(bus, &mut text)? {
                    None => 0x8140,
                    Some(second) => u16::from_be_bytes([first, second]),
                };
            }
            let width = self.draw_message(bus, color, column, row, code)?;
            column = add_low_word(column, width);
            let (fewer, none_left) = left.overflowing_sub(1);
            left = fewer;
            if none_left {
                break width;
            }
        };
        cpu.set_d(2, column);
        cpu.set_d(4, (regs.d[4] & 0xFFFF_0000) | u32::from(left));
        cpu.set_a(1, text);
        Ok(width)
    }

    /// Draw one character of a message. Returns the cells it took, or 0 when
    /// the place is outside the text VRAM.
    fn draw_message(
        &self,
        bus: &mut RamBus,
        color: u8,
        column: u32,
        row: u32,
        code: u16,
    ) -> Step<u32> {
        let column = column & 0xFFFF;
        let offset = row * CELL_ROW_BYTES + column;
        if offset >= ALL_ROWS * CELL_ROW_BYTES || column >= LINE_BYTES {
            return Ok(0);
        }
        let base = read_u32(bus, WORK, &self.text_vram)?.wrapping_sub(TVRAM_BASE);
        self.draw(bus, base.wrapping_add(offset), color, code)
    }

    // ---- Shapes ----

    fn draw_at_cursor(&self, bus: &mut RamBus, code: u16) -> Step {
        let column = u32::from(self.column(bus)?);
        let row = u32::from(self.row(bus)?);
        let offset = self.cell_offset(bus, column, row)?;
        let color = read_u8(bus, WORK, &self.color)?;
        self.draw(bus, offset, color, code).map(|_| ())
    }

    /// Draw on planes 0 and 1. Returns the width in cells.
    fn draw(&self, bus: &mut RamBus, offset: u32, color: u8, code: u16) -> Step<u32> {
        let shape = self.fonts.find(bus, code, Size::Medium)?;
        let width = shape.line_bytes();
        let mut lines = [0; 16];
        for (index, line) in (0..).zip(&mut lines) {
            *line = shape.line(bus, index)?;
        }
        let mode = separate_planes(bus)?;
        for plane in 0..2u32 {
            for (line, dots) in (0u32..).zip(lines) {
                let dots = if color & (1 << plane) == 0 {
                    0
                } else {
                    // Bold dots that leave the cell are lost.
                    let dots = if color & BOLD != 0 {
                        dots | (dots >> 1)
                    } else {
                        dots
                    };
                    if color & REVERSED != 0 {
                        !dots
                    } else {
                        dots
                    }
                };
                for (cell, byte) in (0..width).zip(dots.to_be_bytes()) {
                    let at = offset.wrapping_add(line * LINE_BYTES + cell);
                    reached(bus.write_byte(text_address(plane, at), byte))?;
                }
            }
        }
        restore_access(bus, mode)?;
        Ok(width)
    }
}

/// Distance of a relative move: the low byte, with 0 meaning 1.
fn distance(count: u16) -> u16 {
    (count & 0xFF).max(1)
}

fn add_low_word(value: u32, add: u32) -> u32 {
    (value & 0xFFFF_0000) | (value.wrapping_add(add) & 0xFFFF)
}

/// The next byte of a text, or `None` at its end. The end is not passed.
fn take_byte(bus: &mut RamBus, at: &mut u32) -> Step<Option<u8>> {
    let byte = reached(bus.read_byte(GuestAddr(*at)))?;
    if byte == 0 {
        return Ok(None);
    }
    *at = at.wrapping_add(1);
    Ok(Some(byte))
}

/// A number and the character that ends it. Spaces are skipped.
fn take_number(text: &mut &[u8]) -> (Option<u16>, u8) {
    let mut number = None;
    while let Some((&byte, rest)) = text.split_first() {
        *text = rest;
        match byte {
            b' ' => {}
            b'0'..=b'9' => {
                let digit = u16::from(byte - b'0');
                number = Some(number.unwrap_or(0u16).wrapping_mul(10).wrapping_add(digit));
            }
            _ => return (number, byte),
        }
    }
    (number, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Layouts;

    fn random(seed: &mut u32) -> u32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        *seed
    }

    /// The calls that write nothing but the work and the screen.
    const SCREEN_CALLS: [u16; 47] = [
        0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x24,
        0x25, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x2D, 0x2E, 0x2F, 0x90, 0x94, 0xB1, 0xB2,
        0xB3, 0xB4, 0xB5, 0xB6, 0xB8, 0xB9, 0xBA, 0xBB, 0xBC, 0xBD, 0xBF, 0xD3, 0xD4, 0xD6, 0xD7,
        0xD8, 0xDF,
    ];

    /// Any contents of the work area end in a finite time, and nothing but the
    /// work, the text VRAM and its registers is written.
    #[test]
    fn damaged_work_neither_hangs_nor_reaches_other_memory() {
        let layouts = Layouts::builtin().unwrap();
        let screen = TextScreen::new(&layouts.iocswork).unwrap();
        let mut bus = RamBus::xvi();
        bus.install_cgrom(xnr_iocs::font_window(xnr_iocs::FontSource::Minimal).bytes)
            .unwrap();
        let mut cpu = M68kCpu::new();
        let mut seed = 0x1357_2468;
        for _ in 0..80 {
            screen.start(&mut bus).unwrap();
            for at in (0x93C..0x9B2).step_by(2) {
                if random(&mut seed).is_multiple_of(3) {
                    let value = random(&mut seed) as u16;
                    bus.write_word(GuestAddr(at), value).unwrap();
                }
            }
            let before = bus.ram().to_vec();
            for _ in 0..6 {
                let function = SCREEN_CALLS[random(&mut seed) as usize % SCREEN_CALLS.len()];
                for reg in 1..5 {
                    cpu.set_d(reg, random(&mut seed));
                }
                cpu.set_d(4, random(&mut seed) % 200);
                cpu.set_a(1, random(&mut seed) % 0x20_0000);
                let _ = screen.serve(function, &mut cpu, &mut bus);
                let _ = screen.put(&mut bus, random(&mut seed) as u16);
                let _ = screen.put(&mut bus, 0x1B);
                let _ = screen.put(&mut bus, u16::from(b'M'));
            }
            let outside = (0..before.len())
                .filter(|at| !(0x93C..0x9BE).contains(at) && !(0xC46..0xC8E).contains(at))
                .find(|at| before[*at] != bus.ram()[*at]);
            assert_eq!(outside, None);
        }
    }
}
