//! Character shapes in the CGROM window and in guest RAM, found as `_FNTADR`
//! finds them.

use std::cell::{Cell, RefCell};

use xnr_iocs::MissingShapes;
use xnr_machine::{BusError, RamBus, CGROM_BASE};
use xnr_types::GuestAddr;

use crate::layout::{read_u32, write_u32, AccessError, Field, Layout};

const WORK: GuestAddr = GuestAddr(0);

/// SRAM byte whose low bits choose the shapes of three ASCII codes.
pub const SRAM_SHAPES: GuestAddr = GuestAddr(0x00ED_0059);

/// The character the ROM shows for a code that has no shape.
const MISSING: u16 = 0x2228;
const SHIFT_JIS_MISSING: u16 = 0x81A6;

/// Wide shapes in the CGROM: 78 rows of 94.
const ROM_WIDE: u32 = 78 * 94;

const WIDE_16: u32 = CGROM_BASE;
const HALF_8: u32 = CGROM_BASE + 0x3_A000;
const NARROW_16: u32 = CGROM_BASE + 0x3_A800;
const HALF_12: u32 = CGROM_BASE + 0x3_B800;
const NARROW_24: u32 = CGROM_BASE + 0x3_D000;
const WIDE_24: u32 = CGROM_BASE + 0x4_0000;

type Step<T = ()> = Result<T, AccessError>;

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

/// Height class of a shape. The calls name it by half the width of a kanji.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// 6 × 12 and 12 × 12.
    Small,
    /// 8 × 16 and 16 × 16.
    Medium,
    /// 12 × 24 and 24 × 24.
    Large,
}

impl Size {
    pub fn from_argument(value: u8) -> Self {
        match value {
            6 => Self::Small,
            8 => Self::Medium,
            _ => Self::Large,
        }
    }

    pub fn height(self) -> u32 {
        match self {
            Self::Small => 12,
            Self::Medium => 16,
            Self::Large => 24,
        }
    }
}

/// Where a shape is and how it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub address: u32,
    /// Dots on a line.
    pub width: u32,
    pub height: u32,
}

impl Shape {
    pub fn line_bytes(self) -> u32 {
        self.width.div_ceil(8)
    }

    /// One line, with its left dot in bit 31.
    pub fn line(self, bus: &mut RamBus, line: u32) -> Step<u32> {
        let at = self.address.wrapping_add(line * self.line_bytes());
        let mut dots = [0; 4];
        for (index, byte) in (0..self.line_bytes()).zip(&mut dots) {
            *byte = reached(bus.read_byte(GuestAddr(at.wrapping_add(index))))?;
        }
        Ok(u32::from_be_bytes(dots))
    }
}

/// A character that was shown as a substitute, not as its own shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingFont {
    pub code: u16,
    pub height: u8,
}

#[derive(Debug, Clone)]
pub struct Fonts {
    low_16: Field,
    high_16: Field,
    narrow_16: Field,
    low_24: Field,
    high_24: Field,
    narrow_24: Field,
    /// Room for a shape that is made when it is asked for.
    made: Field,
    /// The small narrow shapes, code after code, or 0 without such a table.
    small: u32,
    /// Where the room for user's characters ends in M3's own memory.
    room_end: u32,
    missing: MissingShapes,
    /// Substitutes handed out so far, each once. A log, not guest state.
    substitutes: RefCell<Vec<MissingFont>>,
    /// The last search ended at the shape for a character that has none.
    fell_back: Cell<bool>,
}

impl Fonts {
    pub fn new(work: &Layout) -> Step<Self> {
        let field = |name| work.get(name).cloned();
        Ok(Self {
            low_16: field("user_font_16_low")?,
            high_16: field("user_font_16_high")?,
            narrow_16: field("user_font_8x16")?,
            low_24: field("user_font_24_low")?,
            high_24: field("user_font_24_high")?,
            narrow_24: field("user_font_12x24")?,
            made: field("made_shape")?,
            small: 0,
            room_end: 0,
            missing: MissingShapes::default(),
            substitutes: RefCell::default(),
            fell_back: Cell::default(),
        })
    }

    /// Give a program room for characters of its own, in the order and with the
    /// sizes the ROM has, from `at` to below `end`.
    pub fn make_room(&mut self, bus: &mut RamBus, at: u32, end: u32) -> Step {
        self.room_end = end;
        let areas = [
            (&self.low_16, 188 * 32),
            (&self.high_16, 188 * 32),
            (&self.narrow_16, 512 * 16),
            (&self.low_24, 188 * 72),
            (&self.high_24, 188 * 72),
            (&self.narrow_24, 512 * 48),
        ];
        let mut at = at;
        for (field, bytes) in areas {
            write_u32(bus, WORK, field, at)?;
            at += bytes;
        }
        Ok(())
    }

    /// Make all the small narrow shapes at once, at `at` in the window of the
    /// IPL, where the ROM has its own. A program may ask for the first and count
    /// from there.
    pub fn make_small(&mut self, bus: &mut RamBus, at: u32) -> Step {
        let mut table = Vec::with_capacity(0x100 * 12);
        for code in 0..0x100 {
            let shape = self.narrow(bus, NARROW_24, code, Size::Small)?;
            for line in 0..shape.height {
                table.push(shape.line(bus, line)?.to_be_bytes()[0]);
            }
        }
        bus.install_own_rom(at, table)
            .map_err(|_| AccessError::Range)?;
        self.small = at;
        Ok(())
    }

    /// `_DEFCHR`: store the shape of a user's character. `false` for one that
    /// is in the ROM. The ROM lets the rows past `$77` run into the next areas;
    /// so does this, but not past the end of the room.
    pub fn define(&self, bus: &mut RamBus, code: u16, size: Size, from: u32) -> Step<bool> {
        if size == Size::Small {
            return Ok(false);
        }
        let shape = self.shape(bus, code, size)?;
        let bytes = shape.height * shape.line_bytes();
        let last = shape.address.wrapping_add(bytes);
        let in_rom = shape.address >= CGROM_BASE;
        if in_rom || (shape.address < self.room_end && last > self.room_end) {
            return Ok(false);
        }
        for index in 0..bytes {
            let byte = reached(bus.read_byte(GuestAddr(from.wrapping_add(index))))?;
            reached(bus.write_byte(GuestAddr(shape.address + index), byte))?;
        }
        Ok(true)
    }

    /// What the window of the chosen font does not have.
    pub fn set_missing(&mut self, missing: MissingShapes) {
        self.missing = missing;
        self.substitutes.take();
    }

    pub fn substitutes(&self) -> Vec<MissingFont> {
        self.substitutes.borrow().clone()
    }

    fn is_substitute(&self, code: u16, size: Size) -> bool {
        let listed = self.missing.narrow.contains(&(code as u8));
        match code {
            0x2121..=0x7E7E | 0x8140..=0xEFFF => self.missing.only_narrow_16,
            0xF000..=0xF3FF => self.missing.only_narrow_16 || listed,
            // Shapes in guest RAM are the guest's own. Without them the
            // search falls back to the mark, and says so.
            0xF400.. => false,
            _ => match size {
                // The ROM's own 6 × 12 font is not in the CGROM.
                Size::Small => true,
                Size::Medium => listed,
                Size::Large => self.missing.only_narrow_16 || listed,
            },
        }
    }

    /// The shape of a character that has one. This is no use of the font, so
    /// no substitute is written down.
    pub fn own_shape(&self, bus: &mut RamBus, code: u16, size: Size) -> Option<Shape> {
        self.fell_back.set(false);
        let shape = self.shape(bus, code, size).ok()?;
        (!self.fell_back.get()).then_some(shape)
    }

    pub fn find(&self, bus: &mut RamBus, code: u16, size: Size) -> Step<Shape> {
        self.fell_back.set(false);
        let shape = self.shape(bus, code, size)?;
        if self.fell_back.get() || self.is_substitute(code, size) {
            let used = MissingFont {
                code,
                height: size.height() as u8,
            };
            let mut substitutes = self.substitutes.borrow_mut();
            if !substitutes.contains(&used) {
                substitutes.push(used);
            }
        }
        Ok(shape)
    }

    /// The shape of the missing-character mark, for a code that has none: an
    /// unknown code, or a user's character before the guest gives its address.
    fn mark(&self, bus: &mut RamBus, size: Size) -> Step<Shape> {
        self.fell_back.set(true);
        self.wide(bus, MISSING, size)
    }

    fn shape(&self, bus: &mut RamBus, code: u16, size: Size) -> Step<Shape> {
        match code {
            0x2121..=0x7E7E => self.wide(bus, code, size),
            0x8140..=0xEFFF => match jis_from_shift_jis(code) {
                // A second byte that Shift_JIS does not have.
                MISSING if code != SHIFT_JIS_MISSING => self.mark(bus, size),
                jis => self.wide(bus, jis, size),
            },
            0xF000..=0xF3FF => self.half_height(bus, code, size),
            0xF400.. => {
                let field = match size {
                    Size::Medium => &self.narrow_16,
                    _ => &self.narrow_24,
                };
                match read_u32(bus, WORK, field)? {
                    0 => self.mark(bus, size),
                    base => self.narrow(bus, base, code & 0x1FF, size),
                }
            }
            _ => {
                let low = code as u8;
                let low = if (0x80A6..0x80DE).contains(&code) {
                    low ^ 0x20
                } else {
                    low
                };
                let low = u16::from(chosen_shape(bus, low)?);
                if size == Size::Small && self.small != 0 {
                    return Ok(Shape {
                        address: self.small + u32::from(low) * 12,
                        width: 6,
                        height: 12,
                    });
                }
                let base = match size {
                    Size::Medium => NARROW_16,
                    _ => NARROW_24,
                };
                self.narrow(bus, base, low, size)
            }
        }
    }

    /// A narrow shape from a table. The small size is made from the large
    /// one: the ROM has a 6 × 12 font of its own, and M3 does not.
    fn narrow(&self, bus: &mut RamBus, base: u32, index: u16, size: Size) -> Step<Shape> {
        let index = u32::from(index);
        if size == Size::Medium {
            return Ok(Shape {
                address: base.wrapping_add(index * 16),
                width: 8,
                height: 16,
            });
        }
        let large = Shape {
            address: base.wrapping_add(index * 48),
            width: 12,
            height: 24,
        };
        self.fit(bus, large, size)
    }

    fn wide(&self, bus: &mut RamBus, jis: u16, size: Size) -> Step<Shape> {
        let inside = |byte: u8| (0x21..0x7F).contains(&byte);
        let [high, low] = jis.to_be_bytes();
        let [high, low] = if inside(high) && inside(low) {
            [high, low]
        } else {
            self.fell_back.set(true);
            MISSING.to_be_bytes()
        };
        let (rom, low_field, high_field, width, bytes) = match size {
            Size::Medium => (WIDE_16, &self.low_16, &self.high_16, 16, 32),
            _ => (WIDE_24, &self.low_24, &self.high_24, 24, 72),
        };
        let cell = |row: u8| u32::from(row) * 94 + u32::from(low - 0x21);
        let (base, index) = match high {
            0x2C | 0x2D => (read_u32(bus, WORK, low_field)?, cell(high - 0x2C)),
            _ => {
                let row = if high < 0x30 { high } else { high - 7 } - 0x21;
                match cell(row).checked_sub(ROM_WIDE) {
                    None => (rom, cell(row)),
                    Some(beyond) => (read_u32(bus, WORK, high_field)?, beyond),
                }
            }
        };
        if base == 0 {
            // A user shape comes from guest RAM. M3 has none until a guest
            // stores the address of some.
            return self.mark(bus, size);
        }
        let shape = Shape {
            address: base.wrapping_add(index * bytes),
            width,
            height: width,
        };
        self.fit(bus, shape, size)
    }

    /// `$F000`–`$F3FF`: a small shape in the upper or the lower half.
    fn half_height(&self, bus: &mut RamBus, code: u16, size: Size) -> Step<Shape> {
        let low = code as u8;
        let low = if code & 0x100 != 0 && (0xA6..0xDE).contains(&low) {
            low ^ 0x20
        } else {
            low
        };
        let low = u32::from(chosen_shape(bus, low)?);
        let (from, bytes, whole) = match size {
            Size::Medium => (HALF_8 + low * 8, 8, (8, 16)),
            _ => (HALF_12 + low * 24, 24, (12, 24)),
        };
        let at = self.made.offset;
        for index in 0..72 {
            reached(bus.write_byte(GuestAddr(at + index), 0))?;
        }
        let half = if code & 0x200 != 0 { bytes } else { 0 };
        for index in 0..bytes {
            let byte = reached(bus.read_byte(GuestAddr(from + index)))?;
            reached(bus.write_byte(GuestAddr(at + half + index), byte))?;
        }
        let shape = Shape {
            address: at,
            width: whole.0,
            height: whole.1,
        };
        self.fit(bus, shape, size)
    }

    /// Make a small shape from a large one: each dot is set when any of the
    /// four dots it stands for is.
    fn fit(&self, bus: &mut RamBus, shape: Shape, size: Size) -> Step<Shape> {
        if size != Size::Small {
            return Ok(shape);
        }
        let small = Shape {
            address: self.made.offset,
            width: shape.width / 2,
            height: 12,
        };
        for line in 0..12 {
            let dots = shape.line(bus, line * 2)? | shape.line(bus, line * 2 + 1)?;
            let halved = (0..small.width)
                .filter(|dot| dots & (0xC000_0000 >> (dot * 2)) != 0)
                .fold(0u32, |halved, dot| halved | 0x8000_0000 >> dot);
            for (index, byte) in (0..small.line_bytes()).zip(halved.to_be_bytes()) {
                let at = small.address + line * small.line_bytes() + index;
                reached(bus.write_byte(GuestAddr(at), byte))?;
            }
        }
        Ok(small)
    }
}

/// SRAM may swap the yen sign, the overline and the bar for other shapes.
fn chosen_shape(bus: &mut RamBus, code: u8) -> Step<u8> {
    let (bit, other) = match code {
        0x5C => (0, 0x80),
        0x7E => (1, 0x81),
        0x7C => (2, 0x82),
        _ => return Ok(code),
    };
    let choice = reached(bus.read_byte(SRAM_SHAPES))?;
    Ok(if choice & (1 << bit) != 0 {
        other
    } else {
        code
    })
}

fn jis_from_shift_jis(code: u16) -> u16 {
    let [high, low] = code.to_be_bytes();
    let pair = match high {
        0x81..=0x9F => high - 0x81,
        0xE0..=0xEF => high - 0xC1,
        _ => return MISSING,
    };
    let cell = match low {
        0x40..=0x7E => low - 0x40,
        0x80..=0xFC => low - 0x41,
        _ => return MISSING,
    };
    let row = 0x21 + pair * 2 + cell / 94;
    u16::from_be_bytes([row, 0x21 + cell % 94])
}

/// The first byte of a two-byte character.
pub fn is_lead_byte(byte: u8) -> bool {
    matches!(byte, 0x80..=0x9F | 0xE0..)
}
