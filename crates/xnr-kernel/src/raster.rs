//! Drawing on the text planes by dots for M3: IOCS `$17`–`$1D`, `$D3`, `$D4`,
//! `$D6`–`$D8` and `$DF`.
//!
//! Writes go through the bus, so the CRTC's joined planes and mask apply to
//! them as they do to a guest's own writes.

use xnr_cpu::M68kCpu;
use xnr_machine::{BusError, RamBus, TVRAM_BASE, TVRAM_LEN, TVRAM_PLANE};
use xnr_types::GuestAddr;

use crate::cursor::restore_access;
use crate::fonts::{Fonts, Size};
use crate::layout::{read_u16, read_u32, write_u16, write_u32, AccessError, Field, Layout};

const WORK: GuestAddr = GuestAddr(0);

const ACCESS_MODE: GuestAddr = GuestAddr(0x00E8_002A);
const RASTER: GuestAddr = GuestAddr(0x00E8_002C);
const CRTC_PORT: GuestAddr = GuestAddr(0x00E8_0480);

/// Text scroll position. Four graphic pages follow it.
const TEXT_SCROLL: u32 = 0x00E8_0014;

/// The plane the drawing calls leave selected.
const RESTING_PLANE: u32 = TVRAM_BASE + 3 * TVRAM_PLANE;

/// Dots on a side of the text VRAM.
const SIDE: u16 = 1024;

type Step<T = ()> = Result<T, AccessError>;

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

#[derive(Debug, Clone)]
pub struct Raster {
    line_bytes: Field,
    text_vram: Field,
    plane: Field,
    origin_x: Field,
    origin_y: Field,
    left: Field,
    top: Field,
    right: Field,
    bottom: Field,
}

/// Limits of the drawing calls. The right and the bottom are outside.
#[derive(Debug, Clone, Copy)]
struct Limits {
    left: i16,
    top: i16,
    right: i16,
    bottom: i16,
}

/// A stretch that is left after cutting: where it starts and how long it is.
fn cut(start: i16, length: u16, low: i16, high: i16) -> Option<(i16, u16)> {
    if length == 0 || length >= 0x8000 || start >= high {
        return None;
    }
    let end = start.wrapping_add(length as i16);
    if end <= low {
        return None;
    }
    let (start, end) = (start.max(low), end.min(high));
    let length = end.wrapping_sub(start);
    (length > 0).then_some((start, length as u16))
}

/// A drawing surface: a plane and the bytes of a line.
#[derive(Debug, Clone, Copy)]
struct Surface {
    base: u32,
    line_bytes: u32,
}

impl Surface {
    /// Address of a byte. It wraps inside the text VRAM, so that a damaged
    /// work area cannot send a write elsewhere.
    fn byte(&self, column: u32, y: u16) -> GuestAddr {
        let offset = self
            .base
            .wrapping_sub(TVRAM_BASE)
            .wrapping_add((self.line_bytes & 0xFFFF) * u32::from(y))
            .wrapping_add(column);
        GuestAddr(TVRAM_BASE + offset % TVRAM_LEN)
    }

    /// Set or clear a single dot on the surface.
    fn set_dot(&self, bus: &mut RamBus, x: u16, y: u16, on: bool) -> Step {
        let at = self.byte(u32::from(x / 8), y);
        let bit = 0x80u8 >> (x % 8);
        let old = reached(bus.read_byte(at))?;
        let value = if on { old | bit } else { old & !bit };
        reached(bus.write_byte(at, value))
    }

    /// Change the dots from `x` on. `new` gets a byte of the screen and
    /// returns what its dots become.
    fn change(&self, bus: &mut RamBus, x: u16, y: u16, dots: u16, new: impl Fn(u8) -> u8) -> Step {
        let (first, end) = (u32::from(x), u32::from(x) + u32::from(dots));
        for column in first / 8..end.div_ceil(8) {
            let mask = (column * 8..column * 8 + 8)
                .filter(|dot| (first..end).contains(dot))
                .fold(0, |mask, dot| mask | 0x80u8 >> (dot % 8));
            let at = self.byte(column, y);
            let old = reached(bus.read_byte(at))?;
            let value = (old & !mask) | (new(old) & mask);
            reached(bus.write_byte(at, value))?;
        }
        Ok(())
    }

    /// One line of a picture from dot `x` on. A byte of the screen is read and
    /// written once: the CRTC may write to another plane than it reads. Dots
    /// past the width keep the screen and are ORed to it. `all` also writes a
    /// last byte that has no dot of the picture.
    fn put_line(
        &self,
        bus: &mut RamBus,
        x: u16,
        y: u16,
        picture: &[u8],
        width: u16,
        all: bool,
    ) -> Step {
        let shift = u32::from(x % 8);
        let columns = picture.len() + usize::from(shift != 0);
        let byte = |at: usize| u16::from(picture.get(at).copied().unwrap_or(0));
        let covered = |at: usize| {
            (0..8u16)
                .filter(|dot| at < picture.len() && at as u16 * 8 + dot < width)
                .fold(0, |mask, dot| mask | 0x80u16 >> dot)
        };
        let shifted = |of: &dyn Fn(usize) -> u16, at: usize| {
            let before = if at == 0 { 0 } else { of(at - 1) };
            ((before << 8 | of(at)) >> shift) as u8
        };
        for column in 0..columns {
            let cover = shifted(&covered, column);
            if cover == 0 && !all {
                continue;
            }
            let at = self.byte(u32::from(x / 8) + column as u32, y);
            let old = reached(bus.read_byte(at))?;
            let value = (old & !cover) | shifted(&byte, column);
            reached(bus.write_byte(at, value))?;
        }
        Ok(())
    }
}

/// Bytes of guest memory.
fn read_bytes(bus: &mut RamBus, at: u32, count: u32) -> Step<Vec<u8>> {
    (0..count)
        .map(|offset| reached(bus.read_byte(GuestAddr(at.wrapping_add(offset)))))
        .collect()
}

impl Raster {
    pub fn new(work: &Layout) -> Step<Self> {
        let field = |name| work.get(name).cloned();
        Ok(Self {
            line_bytes: field("text_line_bytes")?,
            text_vram: field("text_vram")?,
            plane: field("draw_plane")?,
            origin_x: field("draw_origin_x")?,
            origin_y: field("draw_origin_y")?,
            left: field("draw_left")?,
            top: field("draw_top")?,
            right: field("draw_right")?,
            bottom: field("draw_bottom")?,
        })
    }

    pub fn start(&self, bus: &mut RamBus) -> Step {
        write_u32(bus, WORK, &self.line_bytes, LINE_BYTES)?;
        write_u32(bus, WORK, &self.plane, RESTING_PLANE)?;
        for field in [&self.origin_x, &self.origin_y, &self.left, &self.top] {
            write_u16(bus, WORK, field, 0)?;
        }
        write_u16(bus, WORK, &self.right, SIDE)?;
        write_u16(bus, WORK, &self.bottom, SIDE)
    }

    /// D0 of one of these calls, or `None` for another function.
    pub fn call(
        &self,
        function: u16,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        fonts: &Fonts,
    ) -> Step<Option<u32>> {
        let regs = cpu.regs();
        let (x, y) = (regs.d[1] as u16, regs.d[2] as u16);
        // `$1A`, `$1B` and `$D3` to `$D8` promise no result. The ROM leaves a
        // part of its arithmetic in D0.
        let resting = u32::from(function);
        let done = match function {
            0x17 => bytes_to_memory(cpu, bus, true),
            0x18 => bytes_to_memory(cpu, bus, false),
            0x19 => store_shape(bus, fonts, regs.d[1], regs.a[1]),
            0x1A => self.copy(bus, x, y, regs.a[1], false).map(|()| resting),
            0x1B => self.copy(bus, x, y, regs.a[1], true).map(|()| resting),
            0x1C => {
                let place = (x as i16, y as i16);
                self.put_clipped(bus, place, regs.a[1], regs.a[2])
                    .map(|()| resting)
            }
            0x1D => scroll(bus, x, y, regs.d[3] as u16),
            0xD3..=0xD8 => self.draw(function, bus, regs.a[1]).map(|()| resting),
            0xDF => copy_rasters(bus, x, y, regs.d[3] as u16).map(|()| 0xFFFF),
            _ => return Ok(None),
        };
        done.map(Some)
    }

    // ---- Lines and boxes ----

    fn limits(&self, bus: &mut RamBus) -> Step<Limits> {
        Ok(Limits {
            left: read_u16(bus, WORK, &self.left)? as i16,
            top: read_u16(bus, WORK, &self.top)? as i16,
            right: read_u16(bus, WORK, &self.right)? as i16,
            bottom: read_u16(bus, WORK, &self.bottom)? as i16,
        })
    }

    /// The calls with a block: plane, place, size, and a pattern.
    fn draw(&self, function: u16, bus: &mut RamBus, block: u32) -> Step {
        let mut words = [0u16; 6];
        let count = match function {
            0xD5..=0xD7 => 6,
            _ => 5,
        };
        for (index, word) in (0..count).zip(&mut words) {
            *word = reached(bus.read_word(GuestAddr(block.wrapping_add(index * 2))))?;
        }
        let [plane, x, y, width, height, pattern] = words;
        let (x, y) = (x as i16, y as i16);
        let surface = Surface {
            base: TVRAM_BASE + u32::from(plane & 3) * TVRAM_PLANE,
            line_bytes: read_u32(bus, WORK, &self.line_bytes)?,
        };
        write_u32(bus, WORK, &self.plane, surface.base)?;
        match function {
            // These two have the pattern right after the length.
            0xD3 => self.level(bus, surface, x, y, width, height as u8)?,
            0xD4 => self.upright(bus, surface, x, y, width, height as u8)?,
            0xD5 => self.line(
                bus,
                surface,
                x,
                y,
                width as i16,
                height as i16,
                pattern as u8,
            )?,
            0xD6 => {
                let far = |start: i16, size: u16| start.wrapping_add(size as i16).wrapping_sub(1);
                let pattern = pattern as u8;
                self.level(bus, surface, x, y, width, pattern)?;
                self.upright(bus, surface, x, y, height, pattern)?;
                self.level(bus, surface, x, far(y, height), width, pattern)?;
                self.upright(bus, surface, far(x, width), y, height, pattern)?;
            }
            0xD7 => {
                // Even lines take the low byte of the pattern, odd ones the high.
                let [odd, even] = pattern.to_be_bytes();
                self.area(bus, surface, x, y, width, height, |line, _| {
                    if line & 1 == 0 {
                        even
                    } else {
                        odd
                    }
                })?;
            }
            _ => self.area(bus, surface, x, y, width, height, |_, old| !old)?,
        }
        write_u32(bus, WORK, &self.plane, RESTING_PLANE)
    }

    /// Bit 7 of the pattern is for dots whose place is a multiple of 8.
    fn level(
        &self,
        bus: &mut RamBus,
        surface: Surface,
        x: i16,
        y: i16,
        length: u16,
        pattern: u8,
    ) -> Step {
        self.area(bus, surface, x, y, length, 1, |_, _| pattern)
    }

    /// The pattern turns right by one bit on each line.
    fn upright(
        &self,
        bus: &mut RamBus,
        surface: Surface,
        x: i16,
        y: i16,
        length: u16,
        pattern: u8,
    ) -> Step {
        let limits = self.limits(bus)?;
        let Some((top, _)) = cut(y, length, limits.top, limits.bottom) else {
            return Ok(());
        };
        let first = read_u16(bus, WORK, &self.origin_y)?.wrapping_add(top as u16);
        self.area(bus, surface, x, y, 1, length, |line, _| {
            pattern.rotate_right(u32::from(line.wrapping_sub(first)) % 8)
        })
    }

    /// `_TXLINE`: draw a line from `(x, y)` by `(dx, dy)` using an 8-bit style.
    #[allow(clippy::too_many_arguments)]
    fn line(
        &self,
        bus: &mut RamBus,
        surface: Surface,
        x: i16,
        y: i16,
        dx: i16,
        dy: i16,
        pattern: u8,
    ) -> Step {
        let abs_x = i32::from(dx).abs();
        let abs_y = i32::from(dy).abs();
        let steps = abs_x.max(abs_y);
        if steps == 0 {
            return Ok(());
        }
        let limits = self.limits(bus)?;
        let origin_x = read_u16(bus, WORK, &self.origin_x)?;
        let origin_y = read_u16(bus, WORK, &self.origin_y)?;
        let step_x = i32::from(dx).signum();
        let step_y = i32::from(dy).signum();
        let (mut px, mut py) = (i32::from(x), i32::from(y));
        let mut error = 0i32;
        for step in 0..steps {
            let on = (pattern << (step as u32 % 8)) & 0x80 != 0;
            if px >= i32::from(limits.left)
                && px < i32::from(limits.right)
                && py >= i32::from(limits.top)
                && py < i32::from(limits.bottom)
            {
                let sx = origin_x.wrapping_add(px as u16);
                let sy = origin_y.wrapping_add(py as u16);
                surface.set_dot(bus, sx, sy, on)?;
            }
            if abs_x >= abs_y {
                px += step_x;
                error += abs_y;
                if error >= abs_x {
                    error -= abs_x;
                    py += step_y;
                }
            } else {
                py += step_y;
                error += abs_x;
                if error >= abs_y {
                    error -= abs_y;
                    px += step_x;
                }
            }
        }
        Ok(())
    }

    /// Each line of a rectangle inside the limits. `new` gets the line on the
    /// screen and the old byte.
    #[allow(clippy::too_many_arguments)]
    fn area(
        &self,
        bus: &mut RamBus,
        surface: Surface,
        x: i16,
        y: i16,
        width: u16,
        height: u16,
        new: impl Fn(u16, u8) -> u8,
    ) -> Step {
        let limits = self.limits(bus)?;
        let columns = cut(x, width, limits.left, limits.right);
        let lines = cut(y, height, limits.top, limits.bottom);
        let (Some((x, width)), Some((y, height))) = (columns, lines) else {
            return Ok(());
        };
        let x = read_u16(bus, WORK, &self.origin_x)?.wrapping_add(x as u16);
        let y = read_u16(bus, WORK, &self.origin_y)?.wrapping_add(y as u16);
        for line in 0..height {
            let y = y.wrapping_add(line);
            surface.change(bus, x, y, width, |old| new(y, old))?;
        }
        Ok(())
    }

    // ---- Pictures ----

    fn picture(&self, bus: &mut RamBus) -> Step<Surface> {
        Ok(Surface {
            base: read_u32(bus, WORK, &self.text_vram)?,
            line_bytes: read_u32(bus, WORK, &self.line_bytes)?,
        })
    }

    /// `_TEXTGET` and `_TEXTPUT`: a picture is its width, its height, and whole
    /// bytes for each line. Dots past the width come back as 0, and are ORed
    /// to the screen when they go the other way.
    fn copy(&self, bus: &mut RamBus, x: u16, y: u16, picture: u32, put: bool) -> Step {
        let surface = self.picture(bus)?;
        let width = reached(bus.read_word(GuestAddr(picture)))?;
        let height = reached(bus.read_word(GuestAddr(picture.wrapping_add(2))))?;
        if width == 0 || height == 0 {
            return Ok(());
        }
        let mut at = picture.wrapping_add(4);
        let (first, x, shift) = (x, u32::from(x / 8), x % 8);
        for line in 0..height {
            let y = y.wrapping_add(line);
            if put {
                let bytes = u32::from(width.div_ceil(8));
                let picture = read_bytes(bus, at, bytes)?;
                at = at.wrapping_add(bytes);
                surface.put_line(bus, first, y, &picture, width, true)?;
                continue;
            }
            for column in 0..u32::from(width.div_ceil(8)) {
                let dots = (width - column as u16 * 8).min(8);
                let inside = (0xFF00u16 >> dots) as u8;
                let here = [0, 1].map(|next| surface.byte(x + column + next, y));
                let old = u16::from_be_bytes([
                    reached(bus.read_byte(here[0]))?,
                    reached(bus.read_byte(here[1]))?,
                ]);
                let data = ((old << shift) >> 8) as u8 & inside;
                reached(bus.write_byte(GuestAddr(at), data))?;
                at = at.wrapping_add(1);
            }
        }
        Ok(())
    }

    /// `_CLIPPUT`: put a picture, but only inside a rectangle whose right and
    /// bottom are outside.
    fn put_clipped(&self, bus: &mut RamBus, (x, y): (i16, i16), picture: u32, clip: u32) -> Step {
        let surface = self.picture(bus)?;
        let picture_width = reached(bus.read_word(GuestAddr(picture)))?;
        let height = reached(bus.read_word(GuestAddr(picture.wrapping_add(2))))?;
        let mut edges = [0i16; 4];
        for (index, edge) in (0..).zip(&mut edges) {
            *edge = reached(bus.read_word(GuestAddr(clip.wrapping_add(index * 2))))? as i16;
        }
        // A left edge outside the screen leaves nothing. A right one there cuts
        // nothing off a picture that starts before it. A first line above the
        // screen leaves nothing either.
        if edges[0] < 0 || (y < 0 && edges[1] < 0) {
            return Ok(());
        }
        if edges[2] < 0 && x < edges[2] {
            edges[2] = SIDE as i16;
        }
        let [left, top, right, bottom] = edges.map(|edge| edge.clamp(0, SIDE as i16));
        let columns = cut(x, picture_width, left, right);
        let lines = cut(y, height, top, bottom);
        let (Some((first, width)), Some((line, height))) = (columns, lines) else {
            return Ok(());
        };
        // When the picture starts inside the byte in which it ends, M0 leaves
        // out only what the right edge cuts: what a picture has past its width
        // is ORed.
        let last = first as u16 + width - 1;
        let spill = if x & 7 != 0 && i32::from(x >> 3) == i32::from(last / 8) {
            (7 - last % 8).min(right as u16 - 1 - last)
        } else {
            0
        };
        let line_bytes = u32::from(reached(bus.read_word(GuestAddr(picture)))?.div_ceil(8));
        for line in line..line + height as i16 {
            let row = picture
                .wrapping_add(4)
                .wrapping_add(u32::from(line.abs_diff(y)) * line_bytes);
            let mut dots = vec![0; usize::from(width.div_ceil(8))];
            for dot in 0..width + spill {
                let from = u32::from(first.abs_diff(x) + dot);
                let byte = reached(bus.read_byte(GuestAddr(row.wrapping_add(from / 8))))?;
                if byte << (from % 8) & 0x80 != 0 {
                    dots[usize::from(dot / 8)] |= 0x80 >> (dot % 8);
                }
            }
            surface.put_line(bus, first as u16, line as u16, &dots, width, false)?;
        }
        Ok(())
    }
}

/// Bytes from one raster line to the next.
const LINE_BYTES: u32 = 128;

/// `_VRAMGET` and `_VRAMPUT`: D1 + 1 bytes on D2 + 1 lines between A1 and A2.
/// D3 more bytes are passed on the side of A2 after each line.
fn bytes_to_memory(cpu: &mut M68kCpu, bus: &mut RamBus, get: bool) -> Step<u32> {
    let regs = cpu.regs();
    let (mut near, mut far) = (regs.a[1], regs.a[2]);
    for _ in 0..=regs.d[2] as u16 {
        for _ in 0..=regs.d[1] as u16 {
            let (from, to) = if get { (far, near) } else { (near, far) };
            let byte = reached(bus.read_byte(GuestAddr(from)))?;
            reached(bus.write_byte(GuestAddr(to), byte))?;
            near = near.wrapping_add(1);
            far = far.wrapping_add(1);
        }
        far = far.wrapping_add(regs.d[3]);
    }
    cpu.set_a(1, near);
    cpu.set_a(2, far);
    cpu.set_d(2, regs.d[2] | 0xFFFF);
    Ok(0xFFFF)
}

/// `_FNTGET`: a shape with its width and height in front. D0 is its address
/// in the font.
fn store_shape(bus: &mut RamBus, fonts: &Fonts, d1: u32, to: u32) -> Step<u32> {
    let size = match (d1 >> 16) as u16 {
        0 => Size::Medium,
        size => Size::from_argument(size as u8),
    };
    let shape = fonts.find(bus, d1 as u16, size)?;
    reached(bus.write_word(GuestAddr(to), shape.width as u16))?;
    reached(bus.write_word(GuestAddr(to.wrapping_add(2)), shape.height as u16))?;
    for index in 0..shape.line_bytes() * shape.height {
        let byte = reached(bus.read_byte(GuestAddr(shape.address.wrapping_add(index))))?;
        reached(bus.write_byte(GuestAddr(to.wrapping_add(4 + index)), byte))?;
    }
    Ok(shape.address)
}

/// `_SCROLL`: D1 0 to 3 is a graphic page and 8 is the text. Other values only
/// ask, and the registers read as 0.
fn scroll(bus: &mut RamBus, target: u16, x: u16, y: u16) -> Step<u32> {
    let at = match target {
        0..=7 => TEXT_SCROLL + 4 + u32::from(target & 3) * 4,
        _ => TEXT_SCROLL,
    };
    let before = reached(bus.read_long(GuestAddr(at)))?;
    if matches!(target, 0..=3 | 8) {
        reached(bus.write_word(GuestAddr(at), x))?;
        reached(bus.write_word(GuestAddr(at + 2), y))?;
    }
    Ok(before)
}

/// `_TXRASCPY`: D1 names the first source and destination raster, D2 the
/// count, and D3 the planes. A negative D3 goes upwards.
fn copy_rasters(bus: &mut RamBus, rasters: u16, count: u16, planes: u16) -> Step {
    let mode = reached(bus.read_word(ACCESS_MODE))?;
    reached(bus.write_word(ACCESS_MODE, 0x0100 | (planes & 0x0F)))?;
    let step = if planes & 0x8000 != 0 { 0xFEFF } else { 0x0101 };
    let mut pair = rasters;
    if count < 0x8001 {
        for _ in 0..count {
            reached(bus.write_word(RASTER, pair))?;
            reached(bus.write_word(CRTC_PORT, 8))?;
            reached(bus.write_word(CRTC_PORT, 0))?;
            pair = pair.wrapping_add(step);
        }
    }
    restore_access(bus, mode)
}
