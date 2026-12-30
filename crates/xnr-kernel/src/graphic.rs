//! Graphic drawing for M3: IOCS `$94` and `$B1`–`$BF`.
//!
//! The page, the window and the colour limit are in the guest's IOCS work, and
//! every dot goes through the bus, so a guest that draws by itself and the
//! calls see the same VRAM. The rules are in `reports/p3-graphic.md`.

use std::cell::Cell;

use xnr_machine::{BusError, RamBus};
use xnr_types::GuestAddr;

use crate::cost;
use crate::fonts::{is_lead_byte, Fonts, Size};
use crate::layout::{
    read_u16, read_u32, read_u8, write_u16, write_u32, AccessError, Field, Layout,
};
use crate::limits::Control;

const WORK: GuestAddr = GuestAddr(0);

const GRAPHIC_VRAM: u32 = 0x00C0_0000;
const GRAPHIC_VRAM_BYTES: u32 = 0x0020_0000;
const PAGE_BYTES: u32 = 0x0008_0000;

const PALETTE: u32 = 0x00E8_2000;
const VIDEO_ENABLE: GuestAddr = GuestAddr(0x00E8_2600);

/// Scroll position of graphic page 0. Each page has two words.
const SCROLL: u32 = 0x00E8_0018;

const DONE: u32 = 0;
/// Graphics have not been turned on.
const NOT_ON: u32 = 0xFFFF_FFFF;
/// An argument no mode accepts, or a colour above the limit.
const BAD_VALUE: u32 = 0xFFFF_FFFE;
/// An argument this mode does not accept, or a buffer that is too short.
const NOT_IN_MODE: u32 = 0xFFFF_FFFD;

/// Dots on a side of the largest page.
const SIDE: i16 = 1024;

type Step<T = ()> = Result<T, AccessError>;

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Point {
    x: i16,
    y: i16,
}

/// The drawing window. Both corners belong to it.
#[derive(Debug, Clone, Copy)]
struct Window {
    left: i16,
    top: i16,
    right: i16,
    bottom: i16,
}

/// Everything a drawing call reads from the work before it starts.
#[derive(Debug, Clone, Copy)]
struct Canvas {
    page: u32,
    line_bytes: u32,
    window: Window,
}

impl Canvas {
    /// A dot's address. It wraps inside the graphic VRAM, so that a damaged
    /// work area cannot send a write elsewhere.
    fn address(&self, at: Point) -> GuestAddr {
        let offset = self
            .page
            .wrapping_sub(GRAPHIC_VRAM)
            .wrapping_add(self.line_bytes * u32::from(at.y as u16))
            .wrapping_add_signed(i32::from(at.x) * 2);
        GuestAddr(GRAPHIC_VRAM + offset % GRAPHIC_VRAM_BYTES)
    }

    fn set(&self, bus: &mut RamBus, at: Point, color: u16) -> Step {
        reached(bus.write_word(self.address(at), color))
    }

    fn get(&self, bus: &mut RamBus, at: Point) -> Step<u16> {
        reached(bus.read_word(self.address(at)))
    }

    fn set_inside(&self, bus: &mut RamBus, at: Point, color: u16) -> Step {
        if self.window.contains(at) {
            self.set(bus, at, color)?;
        }
        Ok(())
    }
}

/// Sides of the window a point is beyond.
const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const ABOVE: u8 = 4;
const BELOW: u8 = 8;

impl Window {
    fn beyond(&self, at: Point) -> u8 {
        let side = |outside: bool, bit: u8| if outside { bit } else { 0 };
        side(at.x < self.left, LEFT)
            | side(at.x > self.right, RIGHT)
            | side(at.y < self.top, ABOVE)
            | side(at.y > self.bottom, BELOW)
    }

    fn contains(&self, at: Point) -> bool {
        self.beyond(at) == 0
    }

    /// The part of a line inside the window, or `None`.
    fn clip(&self, mut from: Point, mut to: Point) -> Option<(Point, Point)> {
        loop {
            let (a, b) = (self.beyond(from), self.beyond(to));
            if a | b == 0 {
                return Some((from, to));
            }
            if a & b != 0 {
                return None;
            }
            if a != 0 {
                from = self.cut(from, to, a);
            } else {
                to = self.cut(to, from, b);
            }
        }
    }

    /// Where the line from `outside` crosses the first side it is beyond.
    fn cut(&self, outside: Point, other: Point, beyond: u8) -> Point {
        let across = |edge| {
            let (x, y) = halve((outside.x, outside.y), (other.x, other.y), edge);
            Point { x, y }
        };
        let along = |edge| {
            let (y, x) = halve((outside.y, outside.x), (other.y, other.x), edge);
            Point { x, y }
        };
        if beyond & LEFT != 0 {
            across(self.left)
        } else if beyond & RIGHT != 0 {
            across(self.right)
        } else if beyond & ABOVE != 0 {
            along(self.top)
        } else {
            along(self.bottom)
        }
    }
}

/// Halve the line until its middle is on `edge`. Each half rounds down, so
/// the result is not always the nearest dot.
fn halve(a: (i16, i16), b: (i16, i16), edge: i16) -> (i16, i16) {
    let (mut low, mut high) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    if low.0 == edge {
        return low;
    }
    if high.0 == edge {
        return high;
    }
    let middle = |p: i16, q: i16| ((i32::from(p) + i32::from(q)) >> 1) as i16;
    loop {
        let at = (middle(low.0, high.0), middle(low.1, high.1));
        match at.0.cmp(&edge) {
            std::cmp::Ordering::Equal => return at,
            std::cmp::Ordering::Less => low = at,
            std::cmp::Ordering::Greater => high = at,
        }
    }
}

/// A colour and the dots of a line that get it: bit 15 is the next dot.
struct Pen {
    color: u16,
    style: u16,
}

impl Pen {
    fn solid(color: u16) -> Self {
        Self {
            color,
            style: 0xFFFF,
        }
    }

    fn draw(&mut self, canvas: &Canvas, bus: &mut RamBus, at: Point) -> Step {
        self.style = self.style.rotate_left(1);
        if self.style & 1 != 0 {
            canvas.set(bus, at, self.color)?;
        }
        Ok(())
    }
}

/// Both ends of a span cut to the limits, in the order they came in.
fn cut_span(from: i16, to: i16, low: i16, high: i16) -> Option<(i16, i16)> {
    let (near, far) = (from.min(to), from.max(to));
    if far < low || near > high {
        return None;
    }
    let (near, far) = (near.max(low), far.min(high));
    if near > far {
        return None;
    }
    Some(if from <= to { (near, far) } else { (far, near) })
}

fn span(from: i16, to: i16) -> impl Iterator<Item = i16> {
    let step = if from <= to { 1 } else { -1 };
    let count = i32::from(from).abs_diff(i32::from(to));
    (0..=count as i32).map(move |index| (i32::from(from) + index * step) as i16)
}

impl Canvas {
    fn level(&self, bus: &mut RamBus, from: i16, to: i16, y: i16, pen: &mut Pen) -> Step {
        let limits = self.window;
        if y < limits.top || y > limits.bottom {
            return Ok(());
        }
        let Some((from, to)) = cut_span(from, to, limits.left, limits.right) else {
            return Ok(());
        };
        span(from, to).try_for_each(|x| pen.draw(self, bus, Point { x, y }))
    }

    fn upright(&self, bus: &mut RamBus, x: i16, from: i16, to: i16, pen: &mut Pen) -> Step {
        let limits = self.window;
        if x < limits.left || x > limits.right {
            return Ok(());
        }
        let Some((from, to)) = cut_span(from, to, limits.top, limits.bottom) else {
            return Ok(());
        };
        span(from, to).try_for_each(|y| pen.draw(self, bus, Point { x, y }))
    }

    fn line(&self, bus: &mut RamBus, from: Point, to: Point, pen: &mut Pen) -> Step {
        let Some((from, to)) = self.window.clip(from, to) else {
            return Ok(());
        };
        if from.y == to.y {
            return self.level(bus, from.x, to.x, from.y, pen);
        }
        if from.x == to.x {
            return self.upright(bus, from.x, from.y, to.y, pen);
        }
        let wide = i32::from(to.x) - i32::from(from.x);
        let high = i32::from(to.y) - i32::from(from.y);
        let level = wide.abs() >= high.abs();
        let (long, short) = if level { (wide, high) } else { (high, wide) };
        let (steps, rise) = (long.abs(), short.abs());
        // Lines drawn backwards round the other way, so that both directions
        // pass through the same dots.
        let mut error = steps / 2 - i32::from(long < 0 && steps % 2 == 0);
        let (mut along, mut across) = (0, 0);
        for _ in 0..=steps {
            let (dx, dy) = if level {
                (along, across)
            } else {
                (across, along)
            };
            let at = Point {
                x: (i32::from(from.x) + dx) as i16,
                y: (i32::from(from.y) + dy) as i16,
            };
            pen.draw(self, bus, at)?;
            along += long.signum();
            error += rise;
            if error >= steps {
                error -= steps;
                across += short.signum();
            }
        }
        Ok(())
    }

    /// Four sides in one stroke. Each stops one dot before the next corner.
    fn frame(&self, bus: &mut RamBus, a: Point, b: Point, pen: &mut Pen) -> Step {
        if a.y == b.y {
            return self.level(bus, a.x, b.x, a.y, pen);
        }
        if a.x == b.x {
            return self.upright(bus, a.x, a.y, b.y, pen);
        }
        // The ROM compares the corners unsigned: a negative one counts as
        // being beyond every positive one.
        let before = |from: i16, to: i16| {
            if to as u16 >= from as u16 {
                to.wrapping_sub(1)
            } else {
                to.wrapping_add(1)
            }
        };
        self.level(bus, a.x, before(a.x, b.x), a.y, pen)?;
        self.upright(bus, b.x, a.y, before(a.y, b.y), pen)?;
        self.level(bus, b.x, before(b.x, a.x), b.y, pen)?;
        self.upright(bus, a.x, b.y, before(b.y, a.y), pen)
    }

    fn fill(&self, bus: &mut RamBus, a: Point, b: Point, color: u16) -> Step {
        let limits = self.window;
        let left = a.x.min(b.x).max(limits.left);
        let right = a.x.max(b.x).min(limits.right);
        let top = a.y.min(b.y).max(limits.top);
        let bottom = a.y.max(b.y).min(limits.bottom);
        for y in top..=bottom {
            for x in left..=right {
                self.set(bus, Point { x, y }, color)?;
            }
        }
        Ok(())
    }

    /// Fill the dots that touch `seed` and have its colour.
    /// Gives how many dots and runs of them it filled.
    fn flood(&self, bus: &mut RamBus, seed: Point, color: u16) -> Step<(u64, u64)> {
        if !self.window.contains(seed) {
            return Ok((0, 0));
        }
        let old = self.get(bus, seed)?;
        if old == color {
            return Ok((0, 0));
        }
        let (mut dots, mut runs) = (0, 0);
        let limits = self.window;
        let mut waiting = vec![seed];
        while let Some(start) = waiting.pop() {
            if self.get(bus, start)? != old {
                continue;
            }
            let reach = |bus: &mut RamBus, step: i16, end: i16| -> Step<i16> {
                let mut x = start.x;
                while x != end
                    && self.get(
                        bus,
                        Point {
                            x: x + step,
                            ..start
                        },
                    )? == old
                {
                    x += step;
                }
                Ok(x)
            };
            let left = reach(bus, -1, limits.left)?;
            let right = reach(bus, 1, limits.right)?;
            for x in left..=right {
                self.set(bus, Point { x, ..start }, color)?;
                dots += 1;
            }
            runs += 1;
            for y in [start.y - 1, start.y + 1] {
                if y < limits.top || y > limits.bottom {
                    continue;
                }
                // One waiting point for each run of the old colour.
                let mut in_run = false;
                for x in left..=right {
                    let same = self.get(bus, Point { x, y })? == old;
                    if same && !in_run {
                        waiting.push(Point { x, y });
                    }
                    in_run = same;
                }
            }
        }
        Ok((dots, runs))
    }
}

/// Sines of 0° to 44°, in 256ths.
fn sine(degrees: u16) -> u32 {
    (f64::from(degrees).to_radians().sin() * 256.0).round() as u32
}

/// How much of one eighth of a circle an arc covers.
#[derive(Debug, Clone, Copy, Default)]
struct Eighth {
    whole: bool,
    starts: bool,
    ends: bool,
}

/// One end of an arc: its eighth, counted from the right and upwards, and the
/// short coordinate of the end in that eighth.
fn arc_end(degrees: u16, radius: u32) -> (usize, u16) {
    let degrees = degrees.min(360);
    let eighth = degrees.saturating_sub(1) / 45;
    let rest = degrees - eighth * 45;
    let rest = if eighth % 2 == 1 { 45 - rest } else { rest };
    let limit = if rest == 45 {
        u16::MAX
    } else {
        (sine(rest) * radius / 256) as u16
    };
    (usize::from(eighth), limit)
}

struct Arc {
    center: Point,
    radius: i16,
    start: i16,
    end: i16,
    /// Height for 256 dots of width. Above 256 the width shrinks instead.
    ratio: u16,
}

impl Canvas {
    fn arc(&self, bus: &mut RamBus, arc: &Arc, color: u16) -> Step {
        let radius = if arc.radius < 0 { i16::MAX } else { arc.radius };
        // A negative angle also draws the line from that end to the centre.
        let (start, end) = (arc.start.unsigned_abs(), arc.end.unsigned_abs());
        let wraps = end < start;
        let (first, mut start_limit) = arc_end(start, radius as u32);
        let (last, mut end_limit) = arc_end(end, radius as u32);
        let mut eighths = [Eighth::default(); 8];
        eighths[last].ends = true;
        eighths[first].starts = true;
        if first != last || wraps {
            let mut next = (first + 1) % 8;
            while next != last {
                eighths[next].whole = true;
                next = (next + 1) % 8;
            }
        }

        let (mut long, mut short) = (radius, 0i16);
        let mut error = radius;
        loop {
            let left = long.wrapping_sub(short);
            let over = left == 0 || left == 1;
            if over {
                // The last step may stop short of an end at 45°.
                start_limit = start_limit.min(short as u16);
                end_limit = end_limit.min(short as u16);
            }
            for (index, eighth) in eighths.iter().enumerate() {
                let at = arc.dot(index, long, short);
                let rising = index % 2 == 0;
                let now = short as u16;
                // `Some(true)` is inside the arc, `None` exactly at the end.
                let after_start = compare(now, start_limit, rising);
                let before_end = compare(now, end_limit, !rising);
                let shown = match (eighth.starts, eighth.ends) {
                    _ if eighth.whole => Some(true),
                    (false, false) => Some(false),
                    (true, false) => after_start,
                    (false, true) => before_end,
                    (true, true) => match after_start {
                        None => None,
                        Some(true) if wraps => Some(true),
                        Some(false) if !wraps => Some(false),
                        Some(_) => before_end,
                    },
                };
                let at_start = eighth.starts && after_start.is_none();
                match shown {
                    Some(true) => self.set_inside(bus, at, color)?,
                    Some(false) => {}
                    None => {
                        let ray = if at_start { arc.start } else { arc.end } < 0;
                        if ray {
                            self.line(bus, at, arc.center, &mut Pen::solid(color))?;
                        } else {
                            self.set_inside(bus, at, color)?;
                        }
                    }
                }
            }
            if over {
                return Ok(());
            }
            short = short.wrapping_add(1);
            error = error.wrapping_sub(short.wrapping_mul(2)).wrapping_add(1);
            if error < 0 {
                long = long.wrapping_sub(1);
                error = error.wrapping_add(long.wrapping_mul(2)).wrapping_add(1);
            }
        }
    }
}

/// `now` against a limit: `None` on it, else whether it is on the wanted side.
fn compare(now: u16, limit: u16, above: bool) -> Option<bool> {
    match now.cmp(&limit) {
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some(above),
        std::cmp::Ordering::Less => Some(!above),
    }
}

impl Arc {
    /// The dot in one eighth. Eighth 0 begins at the right and goes up.
    fn dot(&self, eighth: usize, long: i16, short: i16) -> Point {
        let (along, up) = match eighth {
            0 => (long, short),
            1 => (short, long),
            2 => (-short, long),
            3 => (-long, short),
            4 => (-long, -short),
            5 => (-short, -long),
            6 => (short, -long),
            _ => (long, -short),
        };
        let scaled = |value: i16, scale: fn(u32, u32) -> u32| {
            let size = scale(u32::from(value.unsigned_abs()), u32::from(self.ratio)) as i16;
            if value < 0 {
                size.wrapping_neg()
            } else {
                size
            }
        };
        let (along, up) = match self.ratio {
            256 => (along, up),
            0..=255 => (along, scaled(up, |size, ratio| size * ratio / 256)),
            _ => (scaled(along, |size, ratio| size * 256 / ratio), up),
        };
        Point {
            x: self.center.x.wrapping_add(along),
            y: self.center.y.wrapping_sub(up),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Graphic {
    page: Field,
    pages: Field,
    line_bytes: Field,
    color_mask: Field,
    left: Field,
    top: Field,
    right: Field,
    bottom: Field,
    /// What may end the run, asked while a text is drawn.
    pub(crate) control: Control,
    /// Dots and runs that the last `_PAINT` filled.
    pub(crate) filled: Cell<(u64, u64)>,
}

/// Words of a parameter block.
struct Block {
    at: u32,
}

impl Block {
    fn word(&self, bus: &mut RamBus, index: u32) -> Step<u16> {
        reached(bus.read_word(GuestAddr(self.at.wrapping_add(index * 2))))
    }

    fn long(&self, bus: &mut RamBus, index: u32) -> Step<u32> {
        reached(bus.read_long(GuestAddr(self.at.wrapping_add(index * 2))))
    }

    fn point(&self, bus: &mut RamBus, index: u32) -> Step<Point> {
        Ok(Point {
            x: self.word(bus, index)? as i16,
            y: self.word(bus, index + 1)? as i16,
        })
    }
}

impl Graphic {
    pub fn new(work: &Layout) -> Step<Self> {
        let field = |name| work.get(name).cloned();
        Ok(Self {
            page: field("graphic_page")?,
            pages: field("graphic_pages")?,
            line_bytes: field("graphic_line_bytes")?,
            color_mask: field("graphic_color_mask")?,
            left: field("graphic_left")?,
            top: field("graphic_top")?,
            right: field("graphic_right")?,
            bottom: field("graphic_bottom")?,
            control: Control::default(),
            filled: Cell::default(),
        })
    }

    pub fn start(&self, bus: &mut RamBus) -> Step {
        write_u32(bus, WORK, &self.page, GRAPHIC_VRAM)
    }

    /// D0 of `$94` or `$B1`–`$BF`, or `None` for another function.
    pub fn call(
        &self,
        function: u16,
        registers: [u32; 8],
        block: u32,
        bus: &mut RamBus,
        fonts: &Fonts,
    ) -> Step<Option<u32>> {
        if !matches!(function, 0x94 | 0xB1..=0xBF) {
            return Ok(None);
        }
        let limit = read_u16(bus, WORK, &self.color_mask)?;
        if limit == 0 {
            return Ok(Some(NOT_ON));
        }
        let [_, d1, d2, d3, d4, ..] = registers;
        let block = Block { at: block };
        // Where the colour is, for the calls that have one.
        let color = match function {
            0xB6 | 0xBC => Some(2),
            0xB8..=0xBA => Some(4),
            0xBB => Some(3),
            0xBD => Some(5),
            _ => None,
        };
        let color = match color {
            Some(index) => block.word(bus, index)?,
            None => 0,
        };
        if color > limit {
            return Ok(Some(BAD_VALUE));
        }
        let done = match function {
            0x94 => palette(bus, limit, d1 as u16, d2),
            0xB1 => self.draw_page(bus, d1 as u8),
            0xB2 => self.show_pages(bus, d1 as u16),
            0xB3 => self.scroll(bus, d1 as u8, d2 as u16, d3 as u16),
            0xB4 => self.set_window(bus, [d1, d2, d3, d4].map(|value| value as u16)),
            0xB7 => self.point(bus, &block),
            0xBE => self.copy(bus, &block, limit, false),
            0xBF => self.copy(bus, &block, limit, true),
            _ => self
                .draw(function, bus, &block, color, fonts)
                .map(|()| DONE),
        };
        done.map(Some)
    }

    /// The window, if there is something to draw on.
    pub(crate) fn window(&self, bus: &mut RamBus) -> Option<cost::Window> {
        if read_u16(bus, WORK, &self.color_mask).ok()? == 0 {
            return None;
        }
        let window = self.canvas(bus).ok()?.window;
        Some(cost::Window {
            left: window.left.into(),
            top: window.top.into(),
            right: window.right.into(),
            bottom: window.bottom.into(),
        })
    }

    fn canvas(&self, bus: &mut RamBus) -> Step<Canvas> {
        Ok(Canvas {
            page: read_u32(bus, WORK, &self.page)?,
            line_bytes: read_u32(bus, WORK, &self.line_bytes)? & 0xFFFF,
            // `_WINDOW` stores nothing beyond the largest page. A damaged work
            // area must not make a call run over more than that.
            window: Window {
                left: (read_u16(bus, WORK, &self.left)? as i16).max(0),
                top: (read_u16(bus, WORK, &self.top)? as i16).max(0),
                right: (read_u16(bus, WORK, &self.right)? as i16).min(SIDE - 1),
                bottom: (read_u16(bus, WORK, &self.bottom)? as i16).min(SIDE - 1),
            },
        })
    }

    fn draw(
        &self,
        function: u16,
        bus: &mut RamBus,
        block: &Block,
        color: u16,
        fonts: &Fonts,
    ) -> Step {
        let canvas = self.canvas(bus)?;
        if function == 0xB5 {
            let all = canvas.window;
            let (a, b) = (
                Point {
                    x: all.left,
                    y: all.top,
                },
                Point {
                    x: all.right,
                    y: all.bottom,
                },
            );
            // A damaged window that is inside out has nothing to wipe.
            return if all.left <= all.right && all.top <= all.bottom {
                canvas.fill(bus, a, b, 0)
            } else {
                Ok(())
            };
        }
        let a = block.point(bus, 0)?;
        match function {
            0xB6 => canvas.set_inside(bus, a, color),
            0xB8 | 0xB9 => {
                let b = block.point(bus, 2)?;
                let style = block.word(bus, 5)?;
                let mut pen = Pen { color, style };
                if function == 0xB8 {
                    canvas.line(bus, a, b, &mut pen)
                } else {
                    canvas.frame(bus, a, b, &mut pen)
                }
            }
            0xBA => {
                let b = block.point(bus, 2)?;
                canvas.fill(bus, a, b, color)
            }
            0xBB => {
                let arc = Arc {
                    center: a,
                    radius: block.word(bus, 2)? as i16,
                    start: block.word(bus, 4)? as i16,
                    end: block.word(bus, 5)? as i16,
                    ratio: block.word(bus, 6)?,
                };
                canvas.arc(bus, &arc, color)
            }
            0xBC => {
                let (from, to) = (block.long(bus, 3)?, block.long(bus, 5)?);
                if to < from {
                    return Ok(());
                }
                self.filled.set(canvas.flood(bus, a, color)?);
                Ok(())
            }
            _ => symbol(bus, &canvas, fonts, a, block, color, &self.control),
        }
    }

    /// `_APAGE`: the page the other calls draw on. `$FF` only asks.
    fn draw_page(&self, bus: &mut RamBus, page: u8) -> Step<u32> {
        if page == 0xFF {
            let now = read_u32(bus, WORK, &self.page)?;
            return Ok((now.wrapping_sub(GRAPHIC_VRAM) / PAGE_BYTES) & 3);
        }
        if page >= 4 {
            return Ok(BAD_VALUE);
        }
        if page >= read_u8(bus, WORK, &self.pages)? {
            return Ok(NOT_IN_MODE);
        }
        let at = GRAPHIC_VRAM + u32::from(page) * PAGE_BYTES;
        write_u32(bus, WORK, &self.page, at).map(|()| DONE)
    }

    /// The hardware has four 4-bit pages. A mode with fewer pages uses two or
    /// four of them for each.
    fn hardware_pages(&self, bus: &mut RamBus, pages: u16) -> Step<Result<u16, u32>> {
        if pages & 0xFF >= 16 {
            return Ok(Err(BAD_VALUE));
        }
        let count = read_u8(bus, WORK, &self.pages)?;
        if pages & 0xFF >= 1 << count.min(8) {
            return Ok(Err(NOT_IN_MODE));
        }
        Ok(Ok(match count {
            1 if pages & 1 != 0 => 0x0F,
            2 => {
                let pair = |bit: u16, both: u16| if pages & bit != 0 { both } else { 0 };
                (pages & !3) | pair(1, 0x03) | pair(2, 0x0C)
            }
            _ => pages,
        }))
    }

    /// `_VPAGE`: the pages on the screen.
    fn show_pages(&self, bus: &mut RamBus, pages: u16) -> Step<u32> {
        let pages = match self.hardware_pages(bus, pages)? {
            Ok(pages) => pages,
            Err(refused) => return Ok(refused),
        };
        let any = if pages & 0xFF != 0 { 0x10 } else { 0 };
        let now = reached(bus.read_word(VIDEO_ENABLE))?;
        reached(bus.write_word(VIDEO_ENABLE, (now & !0x1F) | pages | any))?;
        Ok(DONE)
    }

    /// `_HOME`: scroll some pages. No page at all means every page.
    fn scroll(&self, bus: &mut RamBus, pages: u8, x: u16, y: u16) -> Step<u32> {
        if pages >= 16 || x >= 1024 || y >= 1024 {
            return Ok(BAD_VALUE);
        }
        let dots = self.dots(bus)?;
        if x >= dots || y >= dots {
            return Ok(NOT_IN_MODE);
        }
        let pages = match self.hardware_pages(bus, u16::from(pages))? {
            Ok(0) => 0x0F,
            Ok(pages) => pages,
            Err(refused) => return Ok(refused),
        };
        for page in (0..4).filter(|page| pages & (1 << page) != 0) {
            let at = SCROLL + page * 4;
            reached(bus.write_word(GuestAddr(at), x))?;
            reached(bus.write_word(GuestAddr(at + 2), y))?;
        }
        Ok(DONE)
    }

    /// Dots on a side of the page.
    fn dots(&self, bus: &mut RamBus) -> Step<u16> {
        Ok((read_u32(bus, WORK, &self.line_bytes)? / 2) as u16)
    }

    /// `_WINDOW`. The corners are not put in order.
    fn set_window(&self, bus: &mut RamBus, corners: [u16; 4]) -> Step<u32> {
        if corners.iter().any(|value| *value >= 1024) {
            return Ok(BAD_VALUE);
        }
        let dots = self.dots(bus)?;
        if corners.iter().any(|value| *value >= dots) {
            return Ok(NOT_IN_MODE);
        }
        for (field, value) in [&self.left, &self.top, &self.right, &self.bottom]
            .into_iter()
            .zip(corners)
        {
            write_u16(bus, WORK, field, value)?;
        }
        Ok(DONE)
    }

    /// `_POINT`: the colour goes to the third word. Outside it is 0.
    fn point(&self, bus: &mut RamBus, block: &Block) -> Step<u32> {
        let canvas = self.canvas(bus)?;
        let at = block.point(bus, 0)?;
        let color = if canvas.window.contains(at) {
            canvas.get(bus, at)?
        } else {
            0
        };
        reached(bus.write_word(GuestAddr(block.at.wrapping_add(4)), color))?;
        Ok(DONE)
    }

    /// `_GETGRM` and `_PUTGRM`. The rectangle must be inside the window. Dots
    /// take 16, 8 or 4 bits, and 4-bit dots run on from line to line.
    fn copy(&self, bus: &mut RamBus, block: &Block, limit: u16, put: bool) -> Step<u32> {
        let canvas = self.canvas(bus)?;
        let (a, b) = (block.point(bus, 0)?, block.point(bus, 2)?);
        let (from, to) = (block.long(bus, 4)?, block.long(bus, 6)?);
        let low = Point {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
        };
        let high = Point {
            x: a.x.max(b.x),
            y: a.y.max(b.y),
        };
        if !canvas.window.contains(low) || !canvas.window.contains(high) {
            return Ok(BAD_VALUE);
        }
        let size = |low: i16, high: i16| i32::from(low).abs_diff(i32::from(high)) + 1;
        let dots = size(low.x, high.x) * size(low.y, high.y);
        let bytes = match limit {
            0x8000.. => dots * 2,
            _ if limit & 0x80 != 0 => dots,
            _ => dots.div_ceil(2),
        };
        if from.wrapping_add(bytes - 1) > to {
            return Ok(NOT_IN_MODE);
        }
        let places = (low.y..=high.y).flat_map(|y| (low.x..=high.x).map(move |x| Point { x, y }));
        for (index, at) in (0u32..).zip(places) {
            let byte = |offset: u32| GuestAddr(from.wrapping_add(offset));
            match limit {
                0x8000.. => {
                    if put {
                        let color = reached(bus.read_word(byte(index * 2)))?;
                        canvas.set(bus, at, color)?;
                    } else {
                        let color = canvas.get(bus, at)?;
                        reached(bus.write_word(byte(index * 2), color))?;
                    }
                }
                _ if limit & 0x80 != 0 => {
                    if put {
                        let color = reached(bus.read_byte(byte(index)))?;
                        canvas.set(bus, at, u16::from(color))?;
                    } else {
                        let color = canvas.get(bus, at)?;
                        reached(bus.write_byte(byte(index), color as u8))?;
                    }
                }
                _ => {
                    let pair = byte(index / 2);
                    let first = index.is_multiple_of(2);
                    if put {
                        let both = reached(bus.read_byte(pair))?;
                        let color = if first { both >> 4 } else { both & 0x0F };
                        canvas.set(bus, at, u16::from(color))?;
                    } else {
                        let color = canvas.get(bus, at)? as u8;
                        let both = if first {
                            color << 4
                        } else {
                            (reached(bus.read_byte(pair))? & 0xF0) | (color & 0x0F)
                        };
                        reached(bus.write_byte(pair, both))?;
                    }
                }
            }
        }
        Ok(DONE)
    }
}

/// `_GPALET`. Below 65536 colours a colour has one word.
fn palette(bus: &mut RamBus, limit: u16, color: u16, value: u32) -> Step<u32> {
    let asks = value == u32::MAX;
    if limit != 0xFFFF {
        if color > limit {
            return Ok(NOT_ON);
        }
        let at = GuestAddr(PALETTE + u32::from(color) * 2);
        return if asks {
            reached(bus.read_word(at)).map(u32::from)
        } else {
            reached(bus.write_word(at, value as u16)).map(|()| DONE)
        };
    }
    // With 65536 colours the palette turns each half of a colour into another
    // byte. Two neighbouring values of a half share two words.
    let place = |half: u8| PALETTE + u32::from(half >> 1) * 4 + u32::from(half & 1);
    let [high, low] = color.to_be_bytes();
    let (high, low) = (place(high), place(low));
    if asks {
        // The ROM reads the high half where the low one is stored.
        let first = reached(bus.read_byte(GuestAddr(high)))?;
        let second = reached(bus.read_byte(GuestAddr(low)))?;
        return Ok(u32::from(u16::from_be_bytes([first, second])));
    }
    let [first, second] = (value as u16).to_be_bytes();
    reached(bus.write_byte(GuestAddr(low), second))?;
    reached(bus.write_byte(GuestAddr(high + 2), first))?;
    Ok(DONE)
}

/// `_SYMBOL`: text with every dot drawn as a rectangle, turned by quarters. The
/// text can be as long as guest RAM, so when the run is over, the rest is left
/// undrawn, as [`crate::service::P1Service`] leaves long output.
fn symbol(
    bus: &mut RamBus,
    canvas: &Canvas,
    fonts: &Fonts,
    origin: Point,
    block: &Block,
    color: u16,
    control: &Control,
) -> Step {
    let mut text = block.long(bus, 2)?;
    let [wide, high] = block.word(bus, 4)?.to_be_bytes().map(|size| size.max(1));
    let [size, turn] = block.word(bus, 6)?.to_be_bytes();
    let size = match size {
        0 => Size::Small,
        1 => Size::Medium,
        _ => Size::Large,
    };
    let (wide, high) = (i32::from(wide), i32::from(high));
    let mut start = 0;
    loop {
        let mut take = |bus: &mut RamBus| -> Step<u8> {
            let byte = reached(bus.read_byte(GuestAddr(text)))?;
            if byte != 0 {
                text = text.wrapping_add(1);
            }
            Ok(byte)
        };
        let first = take(bus)?;
        if first == 0 {
            return Ok(());
        }
        let code = if is_lead_byte(first) {
            u16::from_be_bytes([first, take(bus)?])
        } else {
            u16::from(first)
        };
        let shape = fonts.find(bus, code, size)?;
        for line in 0..shape.height {
            if control.ended().is_some() {
                return Ok(());
            }
            let dots = shape.line(bus, line)?;
            for column in (0..shape.width).filter(|column| dots << column & 0x8000_0000 != 0) {
                // Along the text and down from its top, then turned.
                let along = start + column as i32 * wide;
                let down = line as i32 * high;
                let corner = |along: i32, down: i32| {
                    let (x, y) = match turn {
                        0 => (along, down),
                        1 => (down, -along),
                        2 => (-along, -down),
                        _ => (-down, along),
                    };
                    Point {
                        x: (i32::from(origin.x) + x) as i16,
                        y: (i32::from(origin.y) + y) as i16,
                    }
                };
                let far = corner(along + wide - 1, down + high - 1);
                canvas.fill(bus, corner(along, down), far, color)?;
            }
        }
        // Places are 16 bits wide, so a long text comes round again.
        start = (start + shape.width as i32 * wide) & 0xFFFF;
    }
}
