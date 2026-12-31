//! How long a call takes on the real machine (TIME-002), in CPU cycles.
//!
//! The numbers are measured, not read from the ROM: `tests/guest/time/cost.c`
//! makes each call many times on M0 and counts with a timer. The formulas are
//! fitted to those times; `reports/p5-time.md` says how well.
//!
//! What a call was given is looked up in main memory only, without the bus: a
//! read of a device can change it, and the call itself comes later. Elsewhere
//! a string is empty and a number is 0.
//!
//! M0 there is an emulator whose CPU gets some 2 % more than its 10 MHz: it
//! runs in slices of 200 cycles, and what the last instruction of a slice
//! takes past it is not counted. [`at_10_mhz`] gives that back.

use xnr_cpu::GatewayCall;
use xnr_types::keep::{Broken, Keep, Source};

use crate::fonts::is_lead_byte;

/// 10 seconds. A call that a guest gives absurd sizes takes no longer.
const LONGEST: u64 = 100_000_000;
/// A row of text wiped, and one moved.
const WIPE_ROW: u64 = 11_000;
const MOVE_ROW: u64 = 1_440;
/// A new row, with nothing in it.
const NEW_ROW: u64 = 9_500;
/// Characters of a string that are looked at.
const STRING: u32 = 0x1_0000;

/// Where the cursor of the text screen is, and the last column and row.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Place {
    pub column: u64,
    pub row: u64,
    pub last_column: u64,
    pub last_row: u64,
}

/// The drawing window, both corners in it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Window {
    pub left: i64,
    pub top: i64,
    pub right: i64,
    pub bottom: i64,
}

impl Window {
    /// Dots of a rectangle that are inside, across and down.
    fn part(&self, [x, y, to_x, to_y]: [i64; 4]) -> (u64, u64) {
        let across = x.max(to_x).min(self.right) - x.min(to_x).max(self.left) + 1;
        let down = y.max(to_y).min(self.bottom) - y.min(to_y).max(self.top) + 1;
        if across <= 0 || down <= 0 {
            return (0, 0);
        }
        (across as u64, down as u64)
    }

    /// The sides of the window that a place is beyond: left, right, above and
    /// below.
    fn beyond(&self, x: i64, y: i64) -> [bool; 4] {
        [x < self.left, x > self.right, y < self.top, y > self.bottom]
    }

    /// How often a line is cut at a side of the window, and the dots of what
    /// is left across and down. The first end is cut first, at the left before
    /// right, above and below: that order fits the times best.
    fn cut(&self, [mut x, mut y, mut to_x, mut to_y]: [i64; 4]) -> (u64, Option<(u64, u64)>) {
        // Rounding may put an end beside the window again, but not for long.
        for cuts in 0..8 {
            let (from, to) = (self.beyond(x, y), self.beyond(to_x, to_y));
            if (0..4).any(|side| from[side] && to[side]) {
                return (cuts, None);
            }
            let second = !from.contains(&true);
            if second && !to.contains(&true) {
                let dots = |from: i64, to: i64| from.abs_diff(to) + 1;
                return (cuts, Some((dots(x, to_x), dots(y, to_y))));
            }
            let out = if second { to } else { from };
            let (across, down) = (to_x - x, to_y - y);
            let at_x = |at: i64| (at, y + (down * (at - x)).div_euclid(across));
            let at_y = |at: i64| (x + (across * (at - y)).div_euclid(down), at);
            let end = match out {
                [true, ..] => at_x(self.left),
                [_, true, ..] => at_x(self.right),
                [_, _, true, _] => at_y(self.top),
                _ => at_y(self.bottom),
            };
            if second {
                (to_x, to_y) = end;
            } else {
                (x, y) = end;
            }
        }
        (8, None)
    }

    fn has(&self, x: i64, y: i64) -> bool {
        (self.left..=self.right).contains(&x) && (self.top..=self.bottom).contains(&y)
    }
}

/// A call as it was made.
pub(crate) struct Made {
    pub call: GatewayCall,
    pub d: [u32; 8],
    pub a: [u32; 8],
    pub place: Place,
    /// `None` until the graphics are on.
    pub window: Option<Window>,
}

/// Cycles of a call. What it was given is read again, so this comes before
/// the call is made.
pub(crate) fn of(made: &Made, ram: &[u8]) -> u64 {
    let cycles = match made.call {
        GatewayCall::Iocs => iocs(made, ram),
        GatewayCall::Dos { opcode } => dos(opcode as u8, made.a[7], made.place, ram),
        // The gateway answers `$FE` calls itself; see `P1Service::charge`.
        GatewayCall::Fe { .. } | GatewayCall::Fline { .. } => 0,
    };
    cycles.min(LONGEST)
}

/// A time measured on M0, for a CPU that counts all of its cycles.
pub(crate) fn at_10_mhz(cycles: u64) -> u64 {
    cycles * 51 / 50
}

/// Cycles of `_PAINT`, by the dots and the lines that it filled.
pub(crate) fn flood(dots: u64, lines: u64) -> u64 {
    (7_000 + 62 * dots + 700 * lines).min(LONGEST)
}

fn byte(ram: &[u8], at: u32) -> Option<u8> {
    ram.get((at & 0x00FF_FFFF) as usize).copied()
}

fn word(ram: &[u8], at: u32, index: u32) -> u64 {
    let at = at.wrapping_add(index * 2);
    let half = |at| u64::from(byte(ram, at).unwrap_or(0));
    half(at) << 8 | half(at.wrapping_add(1))
}

/// A coordinate, which may be negative.
fn dot(ram: &[u8], at: u32, index: u32) -> i64 {
    i64::from(word(ram, at, index) as u16 as i16)
}

fn long(ram: &[u8], at: u32) -> u32 {
    (word(ram, at, 0) << 16 | word(ram, at, 1)) as u32
}

/// The bytes of a string up to its 0.
fn string(ram: &[u8], at: u32) -> Vec<u8> {
    (0..STRING)
        .map_while(|index| byte(ram, at.wrapping_add(index)))
        .take_while(|byte| *byte != 0)
        .collect()
}

/// How the dots of a line of text VRAM fall on its bytes: those in a byte that
/// starts before them, whole bytes, and those in the last byte.
fn on_bytes(x: u64, width: u64) -> (u64, u64, u64) {
    let left = match x & 7 {
        0 => 0,
        at => width.min(8 - at),
    };
    (left, (width - left) / 8, (width - left) % 8)
}

/// What the bytes that are not whole add to a line that is filled or reversed.
fn edges((left, whole, right): (u64, u64, u64)) -> u64 {
    let ends = match (left, right) {
        (0, 0) => return 0,
        (0, _) => 47 + 31 * right,
        (_, 0) => 88 + 30 * left,
        _ => 135 + 30 * left + 31 * right,
    };
    match (whole, left, right) {
        (0, 1.., 0) => ends - 100,
        (0, ..) => ends - 35,
        _ => ends,
    }
}

/// `_CLIPPUT` at a place in the text.
fn put_clipped(x: u64, y: u64, a1: u32, a2: u32, ram: &[u8]) -> u64 {
    let (x, y) = (x as u16 as i16 as i64, y as u16 as i16 as i64);
    let width = word(ram, a1, 0).min(1024) as i64;
    let height = word(ram, a1, 1).min(1024) as i64;
    let [left, top, right, bottom] = [0, 1, 2, 3].map(|index| dot(ram, a2, index));
    let (first, last) = (x.max(left), (x + width - 1).min(right));
    if last < first || right == x {
        return 510;
    }
    if (y + height - 1).min(bottom) < y.max(top) {
        return 713;
    }
    if (first, last) == (x, x + width - 1) && top <= y && bottom >= y + height - 1 {
        let (left, whole, right) = on_bytes(x as u64 & 7, width as u64);
        let part = |dots: u64| if dots == 0 { 0 } else { 170 + 25 * dots };
        let ends = part(left) + part(right);
        let ends = if whole == 0 {
            ends.saturating_sub(85)
        } else {
            ends
        };
        return 980 + height as u64 * (236 + 157 * whole + ends);
    }
    // The last line of the clip is not gone over. The bytes left out take
    // time as well.
    let lines = (bottom.min(y + height) - y.max(top)) as u64;
    let bytes = |from: i64, to: i64| (to.div_euclid(8) - from.div_euclid(8)) as u64;
    let shifted = 103 * u64::from(x & 7 > 0);
    let cut = 28 * u64::from((first - x) & 7 > 0);
    1_204
        + lines
            * (253
                + shifted
                + cut
                + 107 * bytes(x, first)
                + 165 * (bytes(first, last) + 1)
                + 138 * bytes(last, x + width - 1))
}

/// How many of 64 places around an ellipse are outside the window.
fn outside(window: &Window, center: (i64, i64), radii: (i64, i64)) -> u64 {
    /// 256 times the sine of the 16 steps up to a right angle.
    const SINE: [i64; 17] = [
        0, 25, 50, 74, 98, 121, 142, 162, 181, 198, 213, 226, 237, 245, 251, 255, 256,
    ];
    let mut count = 0;
    for step in 0..16 {
        let (across, down) = (SINE[16 - step], SINE[step]);
        for (across, down) in [
            (across, down),
            (-down, across),
            (-across, -down),
            (down, -across),
        ] {
            let (x, y) = (across * radii.0 / 256, down * radii.1 / 256);
            count += u64::from(!window.has(center.0 + x, center.1 + y));
        }
    }
    count
}

/// A `_LINE`.
fn line(window: &Window, corners: [i64; 4]) -> u64 {
    match window.cut(corners) {
        (cuts, None) => 1_100 + 1_000 * cuts,
        (cuts, Some((across, down))) => {
            900 * cuts
                // What is left may be level or upright, which is faster.
                + if down == 1 {
                    1_470 + 38 * across
                } else if across == 1 {
                    1_520 + 61 * down
                } else if across > down {
                    1_360 + 101 * across + 65 * down
                } else {
                    1_360 + 114 * down + 57 * across
                }
        }
    }
}

/// `_POINT` to `_SYMBOL` while the graphics are on, `_PAINT` aside.
fn drawing(call: u64, a1: u32, window: &Window, ram: &[u8]) -> u64 {
    let corners = [0, 1, 2, 3].map(|index| dot(ram, a1, index));
    let (across, down) = window.part(corners);
    let [x, y, to_x, to_y] = corners;
    match call {
        0xB6 if window.has(x, y) => 814,
        0xB6 => 613,
        0xB7 if window.has(x, y) => 717,
        0xB7 => 512,
        0xB8 => line(window, corners),
        0xB9 if (x == to_x || y == to_y) && across == 0 => 713,
        0xB9 if x == to_x && y == to_y => 914,
        0xB9 if y == to_y => 940 + 38 * across,
        0xB9 if x == to_x => 850 + 61 * down,
        0xB9 => {
            // Four lines, without what a `_LINE` takes to begin.
            let sides = [
                [x, y, to_x, y],
                [to_x, y, to_x, to_y],
                [to_x, to_y, x, to_y],
                [x, to_y, x, y],
            ];
            1_120
                + (sides.into_iter().zip([38, 61, 38, 61]))
                    .map(|(side, each)| match window.cut(side) {
                        (cuts, Some((across, down))) => 272 + 98 * cuts + each * across.max(down),
                        _ => 50,
                    })
                    .sum::<u64>()
        }
        0xBA if across == 0 => 660,
        0xBA if across == 1 => 900 + 42 * down,
        0xBA => 900 + 53 * down + 107 * across * down / 10,
        // A picture that is not all inside is refused.
        0xBE | 0xBF if x < window.left => 510,
        0xBE | 0xBF if !window.has(x, y) || !window.has(to_x, to_y) => 713,
        0xBE => 1_220 + down * (40 + 183 * across / 2),
        0xBF => 1_220 + down * (40 + 169 * across / 2),
        0xBB => {
            let radius = to_x.clamp(0, 2_000);
            let (start, end) = (dot(ram, a1, 4).abs(), dot(ram, a1, 5).abs());
            let ratio = word(ram, a1, 6).max(1) as i64;
            let radii = if ratio > 256 {
                (radius * 256 / ratio, radius)
            } else {
                (radius, radius * ratio / 256)
            };
            // The whole circle is gone over, whatever is shown of it.
            let (begin, whole) = match ratio {
                257.. => (2_500 + 2_200 * radius.min(3), 3_519),
                256 => (3_000 + 900 * radius.min(4), 1_235),
                _ => (3_000 + 900 * radius.min(4), 1_340),
            };
            let shown = match end - start {
                degrees @ 0..=360 => degrees,
                degrees => (degrees + 360).clamp(0, 360),
            } as u64;
            // A dot outside the window takes half of the time of another.
            let inside = 64 - outside(window, (x, y), radii);
            begin as u64 + radius as u64 * (whole + shown * (3 * 64 + 3 * inside) / 64)
        }
        _ => symbols((x, y), a1, window, ram),
    }
}

/// `_SYMBOL`.
fn symbols((x, y): (i64, i64), a1: u32, window: &Window, ram: &[u8]) -> u64 {
    let text = long(ram, a1.wrapping_add(4));
    let mags = word(ram, a1, 4);
    let [font, turn] = (word(ram, a1, 6) as u16).to_be_bytes();
    let (width, height) = match font {
        0 => (6, 12),
        1 => (8, 16),
        _ => (12, 24),
    };
    let (wide, high) = ((mags >> 8).max(1), (mags & 0xFF).max(1));
    let count = string(ram, text).len() as u64;
    if count == 0 {
        return 1_600;
    }
    // Where the text is, and how much of it is inside the window.
    let along = (count * width * wide) as i64 - 1;
    let below = (height * high) as i64 - 1;
    let (to_x, to_y) = match turn {
        0 => (x + along, y + below),
        1 => (x + below, y - along),
        2 => (x - along, y - below),
        _ => (x - below, y + along),
    };
    let (across, down) = window.part([x, y, to_x, to_y]);
    let dots = count * width * height;
    let inside = dots * across * down / ((along + 1) * (below + 1)) as u64;
    1_000 + count * 3_000 + dots * 180 + inside * (85 + 8 * (wide * high).min(64))
}

/// The whole text moved by a row.
fn scroll(rows: u64) -> u64 {
    NEW_ROW + MOVE_ROW * rows
}

/// Text that `_B_PUTC` shows, with `each` more for every byte.
fn shown(text: impl IntoIterator<Item = u8>, mut place: Place, each: u64) -> u64 {
    let mut cycles = 0;
    let mut text = text.into_iter();
    let feed = |place: &mut Place| {
        if place.row >= place.last_row {
            return scroll(place.last_row + 1);
        }
        place.row += 1;
        0
    };
    while let Some(byte) = text.next() {
        cycles += each;
        let width = match byte {
            0x1B => {
                // To the letter that ends it. `J` and `K` wipe.
                for byte in text.by_ref() {
                    cycles += each + 600;
                    match byte {
                        b'J' => cycles += WIPE_ROW * (place.last_row + 1),
                        b'K' => cycles += 25_000,
                        _ => {}
                    }
                    if byte.is_ascii_alphabetic() || byte == b'*' {
                        break;
                    }
                }
                0
            }
            0x0A => {
                cycles += 600 + feed(&mut place);
                0
            }
            0x0D => {
                cycles += 600;
                place.column = 0;
                0
            }
            0x1A => {
                cycles += WIPE_ROW * (place.last_row + 1);
                0
            }
            0..=0x1F => {
                cycles += 600;
                0
            }
            _ if is_lead_byte(byte) => {
                cycles += 3_100;
                if text.next().is_some() {
                    cycles += each;
                }
                2
            }
            _ => {
                cycles += 2_110;
                1
            }
        };
        place.column += width;
        if place.column > place.last_column {
            place.column = 0;
            cycles += feed(&mut place);
        }
    }
    cycles
}

fn iocs(made: &Made, ram: &[u8]) -> u64 {
    let [d0, d1, d2, _, d4, ..] = made.d.map(u64::from);
    let (a1, place) = (made.a[1], made.place);
    let rows = place.last_row + 1;
    // The width and the height of a picture that has them in front.
    let sides = |ram: &[u8]| (word(ram, a1, 0).min(1024), word(ram, a1, 1).min(1024));
    match d0 & 0xFF {
        0x02 | 0x04 | 0x66 | 0x69 => 260,
        0x01 | 0x68 => 405,
        0x0F => 1_945,
        // Only the question what the mode is, or the whole screen anew.
        0x10 if d1 & 0xFFFF == 0xFFFF => 304,
        0x10 => 1_122_000,
        0x12 => 818,
        0x13 | 0x14 => 5_450,
        0x16 if d1 & 0xFF00 == 0 => 468,
        0x16 => 913,
        0x17 | 0x18 => {
            let (bytes, lines) = ((d1 & 0xFFFF) + 1, (d2 & 0xFFFF) + 1);
            200 + lines * 25 + bytes * lines * 22
        }
        0x19 => match (d1 >> 16 & 0xFF, d1 & 0xFF00) {
            (12, _) => 2_700,
            (_, 0) => 1_021,
            _ => 1_827,
        },
        0x1A => {
            let (width, lines) = sides(ram);
            let bytes = width.div_ceil(8);
            680 + match d1 & 7 {
                0 => lines * (28 + bytes * 45) / 2,
                at => lines * (5 + 2 * at + bytes * (57 + 4 * (7 - at))),
            }
        }
        0x1B => {
            let (width, lines) = sides(ram);
            let bytes = width.div_ceil(8);
            650 + match d1 & 7 {
                0 => lines * (22 + bytes * 45 / 2),
                at => lines * (54 + bytes * (67 + 4 * (7 - at))),
            }
        }
        0x1C => put_clipped(d1, d2, a1, made.a[2], ram),
        0x1D | 0xAE => 406,
        0x20 => {
            let code = d1 as u16;
            let bytes = code.to_be_bytes();
            let from = usize::from(code < 0x100);
            250 + shown(bytes[from..].iter().copied(), place, 0)
        }
        0x21 => 400 + shown(string(ram, a1), place, 0),
        0x23 => 644,
        0x24 if place.row >= place.last_row => scroll(rows),
        0x25 if place.row == 0 => scroll(rows),
        0x24..=0x29 => 710,
        0x2A => {
            let above = place.row.min(place.last_row);
            4_000
                + WIPE_ROW
                    * match d1 & 0xFF {
                        0 => place.last_row - above + 1,
                        1 => above,
                        _ => rows,
                    }
        }
        0x2B => match d1 & 0xFF {
            0 => 1_200 + 286 * (place.last_column + 1).saturating_sub(place.column),
            1 => 1_200 + 286 * (place.column + 1),
            _ => 12_000,
        },
        0x2C | 0x2D => {
            let count = (d1 & 0xFF).clamp(1, rows);
            NEW_ROW * count + MOVE_ROW * rows.saturating_sub(place.row)
        }
        0x2F => 200 + 1_640 * ((d4 & 0xFFFF) + 1).min(string(ram, a1).len() as u64),
        0x50 | 0x58 => 1_530,
        0x52 => 715,
        0x54 => 1_058,
        0x55 => 851,
        0x56 | 0x57 => 813,
        0x59 | 0x5A => 1_325,
        0x5B => 924,
        0x73..=0x75 | 0x7F => 510,
        0x76 | 0x77 => 1_070,
        0x81 => 373,
        0x82..=0x84 | 0x86..=0x88 => 238,
        0x85 | 0x89 => 280 + (d1 + 1) * 21,
        0x90 => 4_447_000,
        0xB1 => 409,
        0xB2 => 511,
        0xB3 => 713,
        0xB4 => 443,
        0xB5 => 439_000,
        // `_PAINT` is charged by what it filled.
        0xBC if made.window.is_some() => 0,
        0xB6..=0xBF => match &made.window {
            Some(window) => drawing(d0 & 0xFF, a1, window, ram),
            None => 265,
        },
        0xC3 => 1_535,
        0xC4 | 0xC5 if d2 & 0xFF == 0 => 817,
        0xC4 | 0xC5 => 1_835,
        0xC6 | 0xCA => 510,
        0xC7 | 0xC8 | 0xCF => 408,
        0xC9 => 376,
        0xCC => 98_500,
        0xCD | 0xCE => 470,
        0xD4 => 900 + word(ram, a1, 3).min(1024) * 157 / 2,
        0xD3 | 0xD6..=0xD8 => {
            let (x, width) = (word(ram, a1, 1), word(ram, a1, 3).min(1024));
            let (left, whole, right) = on_bytes(x, width);
            let more = edges((left, whole, right));
            let reversed = 213 + 18 * whole + more;
            let height = word(ram, a1, 4).min(1024);
            match d0 & 0xFF {
                0xD3 => 720 + reversed,
                0xD6 => 2_400 + 2 * reversed + 156 * height.saturating_sub(1),
                0xD7 => 1_110 + height * reversed,
                _ => 1_110 + height * (185 + 45 * whole / 2 + more),
            }
        }
        0xDF => 650 + 350 * (d2 & 0xFFFF).min(1024),
        // A call that only sets or answers something.
        _ => 305,
    }
}

/// A DOS call with its arguments at `sp`. What a real drive adds, the turning
/// of the disk and the way of the head, is not here: the drives of the host
/// have neither.
fn dos(call: u8, sp: u32, place: Place, ram: &[u8]) -> u64 {
    // More for a character than IOCS takes for it.
    const PRINTED: u64 = 3_760;
    let to_console = |handle: u64| matches!(handle, 1 | 2);
    let bytes = transfer;
    match call {
        0x01 | 0x06..=0x08 | 0x0A..=0x0C => 2_600,
        0x02 => 900 + shown([word(ram, sp, 0) as u8], place, PRINTED),
        0x09 => {
            let text = long(ram, sp);
            1_000 + shown(string(ram, text), place, PRINTED)
        }
        0x19 | 0x30 => 870,
        0x23 => 1_800,
        0x35 | 0x51 => 1_020,
        0x1B..=0x22 | 0x25 | 0x42 | 0x44..=0x46 => 1_300,
        0x36 => 260_000,
        0x37..=0x3A | 0x3C | 0x3D | 0x41 | 0x43 | 0x4E | 0x4F | 0x56 | 0x57 | 0x5A | 0x5B => 32_000,
        0x3E => 11_000,
        0x3F => bytes(u64::from(long(ram, sp.wrapping_add(6)))),
        0x40 => {
            let count = long(ram, sp.wrapping_add(6));
            if to_console(word(ram, sp, 0)) {
                let text = long(ram, sp.wrapping_add(2));
                let text: Vec<_> = (0..count.min(STRING))
                    .map_while(|index| byte(ram, text.wrapping_add(index)))
                    .collect();
                1_000 + shown(text, place, PRINTED - 160)
            } else {
                bytes(u64::from(count))
            }
        }
        0x47 => 4_520,
        0x48..=0x4A => 1_860,
        0x53 => 1_670,
        _ => 1_000,
    }
}

/// `_READ` or `_WRITE` of so many bytes to or from a file.
pub(crate) fn transfer(count: u64) -> u64 {
    5_400 + 43 * count.min(0x0100_0000) / 2
}

/// A call of the floating-point driver, for numbers of an ordinary size.
pub(crate) fn real(call: u8) -> u64 {
    // `$FEE0` on are the same work with the arguments on the stack.
    match call {
        0x01 => 610,
        0x02 | 0x06 | 0x09 => 1_930,
        0x05 | 0x1D => 510,
        0x08 | 0x2B | 0x2C => 615,
        0x0D => 6_010,
        0x10 | 0x12 => 1_070,
        0x1B => 540,
        0x1E | 0x29 | 0x59 => 320,
        0x2D => 1_630,
        0x2E => 2_140,
        0x36 | 0x37 => 2_250,
        0x5B | 0x5C => 780,
        0x5D | 0x5E => 970,
        0xE0.. => 1_000,
        _ => 420,
    }
}

/// Calls whose time has not passed yet. The time belongs to the place the
/// call returns to: an interrupt routine that comes in between, and its own
/// calls, do not use it up.
#[derive(Debug, Default)]
pub(crate) struct Debts(Vec<Debt>);

#[derive(Debug)]
struct Debt {
    /// The program counter and the stack pointer.
    place: (u32, u32),
    cycles: u64,
}

impl Debts {
    /// An interrupt routine that never returns leaves its place behind. Only
    /// so many are kept.
    const MOST: usize = 32;

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn owe(&mut self, place: (u32, u32), cycles: u64) {
        if cycles == 0 {
            return;
        }
        // The same place again: the program left before it had paid the first.
        self.0.retain(|debt| debt.place != place);
        if self.0.len() == Self::MOST {
            self.0.remove(0);
        }
        self.0.push(Debt { place, cycles });
    }

    /// Take up to `most` of what is owed at a place.
    pub fn pay(&mut self, place: (u32, u32), most: u64) -> u64 {
        let Some(at) = self.0.iter().rposition(|debt| debt.place == place) else {
            return 0;
        };
        let paid = self.0[at].cycles.min(most);
        self.0[at].cycles -= paid;
        if self.0[at].cycles == 0 {
            self.0.remove(at);
        }
        paid
    }
}

impl Keep for Debts {
    fn store(&self, out: &mut Vec<u8>) {
        let debts = self.0.iter().map(|debt| (debt.place, debt.cycles));
        debts.collect::<Vec<_>>().store(out);
    }

    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        let debts: Vec<((u32, u32), u64)> = from.read()?;
        let debts = debts.into_iter();
        self.0 = debts
            .map(|(place, cycles)| Debt { place, cycles })
            .collect();
        Ok(())
    }

    fn shape(&self) -> u64 {
        Vec::<((u32, u32), u64)>::new().shape()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_is_owed_at_the_place_the_call_returns_to() {
        let mut debts = Debts::default();
        debts.owe((0x1000, 0x8000), 500);
        assert_eq!(debts.pay((0x2000, 0x8000), 200), 0);
        // The same code on another stack, as in an interrupt routine.
        assert_eq!(debts.pay((0x1000, 0x7F00), 200), 0);
        assert_eq!(debts.pay((0x1000, 0x8000), 200), 200);
        // An interrupt routine makes a call of its own.
        debts.owe((0x5000, 0x7F00), 50);
        assert_eq!(debts.pay((0x5000, 0x7F00), 200), 50);
        assert_eq!(debts.pay((0x1000, 0x8000), 200), 200);
        assert_eq!(debts.pay((0x1000, 0x8000), 200), 100);
        assert_eq!(debts.pay((0x1000, 0x8000), 200), 0);
        // The first of two at a place is not paid as well.
        debts.owe((0x1000, 0x8000), 70);
        debts.owe((0x1000, 0x8000), 30);
        assert_eq!(debts.pay((0x1000, 0x8000), 200), 30);
        assert_eq!(debts.pay((0x1000, 0x8000), 200), 0);
        for place in 0..100 {
            debts.owe((place, 0), 1);
        }
        assert_eq!(debts.0.len(), Debts::MOST);
    }

    #[test]
    fn a_line_feed_costs_more_on_the_last_row() {
        let place = |row| Place {
            column: 0,
            row,
            last_column: 95,
            last_row: 30,
        };
        let above = shown(*b"\n", place(3), 0);
        assert_eq!(shown(*b"\n", place(30), 0), above + scroll(31));
        // The second of two reaches the last row, the third moves it.
        assert_eq!(shown(*b"\n\n\n", place(28), 0), 3 * above + scroll(31));
        let wrapped = shown([b'x'; 96], place(30), 0);
        assert_eq!(wrapped, 96 * 2_110 + scroll(31));
    }

    /// A clip that ends where the picture begins shows nothing, which takes
    /// 510 cycles on M0.
    #[test]
    fn a_clip_ends_before_its_right_side() {
        let words = |words: &[u16]| -> Vec<u8> {
            words.iter().flat_map(|word| word.to_be_bytes()).collect()
        };
        let ram = words(&[3, 29, 106, 80, 108, 84]);
        assert_eq!(put_clipped(108, 64, 0, 4, &ram), 510);
        let ram = words(&[3, 29, 106, 80, 109, 84]);
        assert!(put_clipped(108, 64, 0, 4, &ram) > 2_000);
    }

    #[test]
    fn no_size_makes_a_call_endless() {
        let ram = [0xFF; 0x1000];
        for (call, a) in (0..0x100u32).flat_map(|call| [(call, 0), (call, 0xFFFF_FFF0)]) {
            let calls = [
                GatewayCall::Iocs,
                GatewayCall::Dos {
                    opcode: 0xFF00 | call as u16,
                },
            ];
            for kind in calls {
                let mut d = [u32::MAX; 8];
                d[0] = call;
                let made = Made {
                    call: kind,
                    d,
                    a: [a; 8],
                    place: Place {
                        column: 0xFFFF,
                        row: 0xFFFF,
                        last_column: 0,
                        last_row: 0xFFFF,
                    },
                    window: Some(Window {
                        left: 0,
                        top: 0,
                        right: 1023,
                        bottom: 1023,
                    }),
                };
                assert!(of(&made, &ram) <= LONGEST);
            }
        }
    }
}
