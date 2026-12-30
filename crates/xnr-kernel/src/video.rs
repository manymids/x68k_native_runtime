//! Screen modes, the text palette and the contrast for M3: IOCS `$10`–`$15`,
//! and `$90`, which turns the graphics on.
//!
//! The mode, the limits and the graphic window are in the guest's IOCS work.
//! The palette, the contrast and the timing are in the video registers, and
//! the start-up colours are in SRAM, where a guest can read and change them.

use xnr_cpu::M68kCpu;
use xnr_machine::{BusError, RamBus, TVRAM_BASE, TVRAM_PLANE};
use xnr_types::GuestAddr;

use crate::cursor::CursorWork;
use crate::graphic::Graphic;
use crate::layout::{
    read_u16, read_u8, write_u16, write_u32, write_u8, AccessError, Field, Layout,
};

const WORK: GuestAddr = GuestAddr(0);

/// CRTC register 0. Register n is two bytes further for each n.
const CRTC: u32 = 0x00E8_0000;

/// CRTC registers 20 and 21: the memory mode with the dot clock, and which
/// text planes a write reaches.
const CRTC_MODE: GuestAddr = GuestAddr(0x00E8_0028);
const CRTC_ACCESS: GuestAddr = GuestAddr(0x00E8_002A);
const CRTC_PORT: GuestAddr = GuestAddr(0x00E8_0480);

/// Register 20 bit that turns the graphic VRAM into plain storage.
const GRAPHIC_STORAGE: u16 = 0x0800;

/// What the chip holds.
const GRAPHIC_VRAM: u32 = 0x00C0_0000;
const GRAPHIC_BYTES: u32 = 0x0008_0000;

const GRAPHIC_PALETTE: u32 = 0x00E8_2000;
const TEXT_PALETTE: u32 = 0x00E8_2200;
const VIDEO_MODE: GuestAddr = GuestAddr(0x00E8_2400);
const VIDEO_PRIORITY: GuestAddr = GuestAddr(0x00E8_2500);
const VIDEO_ENABLE: GuestAddr = GuestAddr(0x00E8_2600);
const CONTRAST: GuestAddr = GuestAddr(0x00E8_E001);

/// Sprite control, then four timing registers after it.
const SPRITE_CONTROL: u32 = 0x00EB_0808;

const SRAM_LOCK: GuestAddr = GuestAddr(0x00E8_E00D);
const SRAM_OPEN: u8 = 0x31;
const SRAM_CONTRAST: GuestAddr = GuestAddr(0x00ED_0028);

/// Six words: text colours 0 to 3, one for 4 to 7, and one for 8 to 15.
const SRAM_COLORS: u32 = 0x00ED_002E;

/// What a machine with untouched settings has in SRAM.
const START_CONTRAST: u8 = 14;
/// As the brightness of green, red and blue, 0 to 31. `_TPALET` shows them on
/// a machine that nobody has changed.
const START_COLORS: [[u16; 3]; 6] = [
    [0, 0, 0],
    [FULL, 0, FULL],
    [FULL, FULL, 0],
    [FULL, FULL, FULL],
    [27, 25, 22],
    [8, 0, 17],
];

const SRAM: u32 = 0x00ED_0000;
/// What says that the settings are settings: the name of the machine, its
/// first letter two bytes wide.
const SRAM_MARK: &[u8; 8] = b"\x82\x77\x36\x38000W";
/// 9600 baud, 8 bits, no parity, one stop bit, XON.
const SERIAL: u16 = 0x4E07;
/// The other settings of a machine nobody has changed, a word each.
/// SWITCH.X shows them.
const SRAM_SETTINGS: [(u32, u16); 24] = [
    // Memory, 2 MiB.
    (0x08, 0x0020),
    (0x0A, 0x0000),
    // Start from the first disk there is.
    (0x18, 0x0000),
    (0x1A, SERIAL),
    // The lamps of the keyboard, and mode 16.
    (0x1C, 0x0010),
    // No start by the clock, and what a television does then.
    (0x1E, 0x0000),
    (0x20, 0x0000),
    (0x22, 0xFFFF),
    (0x24, 0x0000),
    (0x26, 0x0700),
    // The contrast, and no ejecting at the end.
    (0x28, (START_CONTRAST as u16) << 8),
    // The keys for a television, the kana, and the LCD.
    (0x2A, 0x0D00),
    // SRAM is not used for anything else.
    (0x2C, 0x0000),
    // The first repeat of a key after 500 ms, the next after 50.
    (0x3A, 0x0302),
    // The wait for a printer.
    (0x3C, 0x0008),
    (0x3E, 0x0000),
    // How long and how often the machine was on.
    (0x40, 0x0000),
    (0x42, 0x0000),
    (0x44, 0x0000),
    (0x46, 0x0000),
    (0x50, 0x0000),
    (0x58, 0x0000),
    // No hard disk.
    (0x5A, 0x00FF),
    (0x56, 0x0100),
];

const FULL: u16 = 31;
const HALF: u16 = 16;

/// A colour without the bit that brightens all three parts a little.
fn mix([green, red, blue]: [u16; 3]) -> u16 {
    green << 11 | red << 6 | blue << 1
}

/// The 16 colours a 256-dot mode starts with. Bits 3 to 1 of the number are
/// green, red and blue, and bit 0 is full instead of half brightness. Black has
/// no brighter form and white no darker one, so those two are greys.
pub(crate) fn standard_color(number: u16) -> u16 {
    match number {
        1 => mix([10; 3]),
        14 => mix([21; 3]),
        _ => {
            let level = if number & 1 != 0 { FULL } else { HALF };
            mix([8, 4, 2].map(|part| if number & part != 0 { level } else { 0 }))
        }
    }
}

/// D1 or D2 that asks for the current value, and D0 of a refused call.
const QUERY: u32 = 0xFFFF_FFFF;

/// D2 of `_TPALET` that restores the start-up colour.
const START_UP: u32 = 0xFFFF_FFFE;

/// The highest mode `_CRTMOD` has.
pub const LAST_MODE: u8 = 18;

type Step<T = ()> = Result<T, AccessError>;

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

/// One screen size: the counts the CRTC needs to show it.
struct Raster {
    dots: u16,
    lines: u16,
    /// Dot clock and size bits of CRTC register 20.
    clock: u8,
    /// Total, sync end, display start and display end, in characters.
    horizontal: [u16; 4],
    /// The same four in raster lines.
    vertical: [u16; 4],
    /// Horizontal adjustment for an external picture.
    adjust: u16,
    /// Sprite timing: total, display start, vertical start, resolution.
    sprite: [u16; 4],
}

/// Modes 0 to 3, and again for each colour depth up to mode 15.
const SMALL: [Raster; 4] = [
    Raster {
        dots: 512,
        lines: 512,
        clock: 0x15,
        horizontal: [91, 9, 17, 81],
        vertical: [567, 5, 40, 552],
        adjust: 27,
        sprite: [0xFF, 21, 40, 0x15],
    },
    Raster {
        dots: 512,
        lines: 512,
        clock: 0x05,
        horizontal: [75, 3, 5, 69],
        vertical: [259, 2, 16, 256],
        adjust: 44,
        sprite: [0xFF, 9, 16, 0x05],
    },
    Raster {
        dots: 256,
        lines: 256,
        clock: 0x10,
        horizontal: [45, 4, 6, 38],
        vertical: [567, 5, 40, 552],
        adjust: 27,
        sprite: [0xFF, 10, 40, 0x10],
    },
    Raster {
        dots: 256,
        lines: 256,
        clock: 0x00,
        horizontal: [37, 1, 0, 32],
        vertical: [259, 2, 16, 256],
        adjust: 36,
        sprite: [0x25, 4, 16, 0x00],
    },
];

/// Modes 16 to 18. They have no sprites.
const LARGE: [Raster; 3] = [
    Raster {
        dots: 768,
        lines: 512,
        clock: 0x16,
        horizontal: [137, 14, 28, 124],
        vertical: [567, 5, 40, 552],
        adjust: 27,
        sprite: [0xFF; 4],
    },
    Raster {
        dots: 1024,
        lines: 424,
        clock: 0x16,
        horizontal: [175, 15, 31, 159],
        vertical: [464, 7, 32, 456],
        adjust: 27,
        sprite: [0xFF; 4],
    },
    Raster {
        dots: 1024,
        lines: 848,
        clock: 0x1A,
        horizontal: [175, 15, 31, 159],
        vertical: [464, 7, 32, 456],
        adjust: 27,
        sprite: [0xFF; 4],
    },
];

fn raster(mode: u8) -> &'static Raster {
    match mode {
        0..=15 => &SMALL[usize::from(mode % 4)],
        _ => &LARGE[usize::from(mode - 16).min(LARGE.len() - 1)],
    }
}

/// Modes 4 to 15 have a 512-dot graphic page. The others have 1024 dots.
fn has_small_page(mode: u8) -> bool {
    (4..16).contains(&mode)
}

fn graphic_pages(mode: u8) -> u8 {
    match mode {
        4..=7 => 4,
        8..=11 => 2,
        _ => 1,
    }
}

#[derive(Debug, Clone)]
pub struct Video {
    mode: Field,
    pages: Field,
    planes: Field,
    text_vram: Field,
    console_offset: Field,
    line_bytes: Field,
    color_mask: Field,
    word_966: Field,
    serial: Field,
    left: Field,
    top: Field,
    right: Field,
    bottom: Field,
}

impl Video {
    pub fn new(work: &Layout) -> Step<Self> {
        let field = |name| work.get(name).cloned();
        Ok(Self {
            mode: field("crt_mode")?,
            pages: field("graphic_pages")?,
            planes: field("text_planes")?,
            text_vram: field("text_vram")?,
            console_offset: field("console_offset")?,
            line_bytes: field("graphic_line_bytes")?,
            color_mask: field("graphic_color_mask")?,
            word_966: field("word_966")?,
            serial: field("serial_mode")?,
            left: field("graphic_left")?,
            top: field("graphic_top")?,
            right: field("graphic_right")?,
            bottom: field("graphic_bottom")?,
        })
    }

    /// Whether the screen has a size with sprites.
    pub fn has_sprites(&self, bus: &mut RamBus) -> Step<bool> {
        Ok(read_u8(bus, WORK, &self.mode)? < 16)
    }

    /// Put the start-up settings in SRAM and show mode 16.
    pub fn start(&self, bus: &mut RamBus, cursor: &CursorWork) -> Step {
        reached(bus.write_byte(SRAM_LOCK, SRAM_OPEN))?;
        reached(bus.write_byte(SRAM_CONTRAST, START_CONTRAST))?;
        for (index, color) in (0..).zip(START_COLORS) {
            reached(bus.write_word(GuestAddr(SRAM_COLORS + index * 2), mix(color)))?;
        }
        for (index, byte) in (0..).zip(*SRAM_MARK) {
            reached(bus.write_byte(GuestAddr(SRAM + index), byte))?;
        }
        for (offset, value) in SRAM_SETTINGS {
            reached(bus.write_word(GuestAddr(SRAM + offset), value))?;
        }
        reached(bus.write_byte(SRAM_LOCK, 0))?;
        write_u16(bus, WORK, &self.serial, SERIAL)?;
        // Both are what a program finds on M0 before it changes them.
        write_u16(bus, WORK, &self.planes, 1)?;
        write_u16(bus, WORK, &self.word_966, 0x000F)?;
        self.set_mode(bus, cursor, 16)
    }

    /// D0 of `$10`–`$15` or `$90`, or `None` for another function.
    pub fn call(
        &self,
        function: u16,
        cpu: &M68kCpu,
        bus: &mut RamBus,
        cursor: &CursorWork,
        graphic: &Graphic,
    ) -> Step<Option<u32>> {
        let (d1, d2) = (cpu.regs().d[1], cpu.regs().d[2]);
        let done = match function {
            0x10 => self.crt_mode(bus, cursor, d1 as u16),
            0x11 => contrast(bus, d1 as u8),
            0x12 => Ok(rgb_from_hsv(d1)),
            0x13 => text_palette(bus, d1 as u8, d2),
            0x14 => one_text_color(bus, d1 as u8, d2),
            0x15 => self.text_planes(bus, d1 as u16),
            0x90 => self.clear_on(bus, graphic),
            0x91 => graphic_memory(bus, d1 as u16),
            0x92 => exchange(bus, VIDEO_PRIORITY, d1 as u16),
            0x93 => exchange(bus, VIDEO_ENABLE, d1 as u16),
            // `_SET232C` that asks. M3 has nothing to set.
            0x30 if d1 as u16 == 0xFFFF => read_u16(bus, WORK, &self.serial).map(u32::from),
            _ => return Ok(None),
        };
        done.map(Some)
    }

    /// `_CRTMOD`. Adding `$100` changes the size and keeps the picture. An
    /// unknown mode does nothing, and D0 stays the function number.
    fn crt_mode(&self, bus: &mut RamBus, cursor: &CursorWork, d1: u16) -> Step<u32> {
        if d1 == 0xFFFF {
            return read_u8(bus, WORK, &self.mode).map(u32::from);
        }
        let mode = d1 as u8;
        if mode > LAST_MODE {
            return Ok(0x10);
        }
        if d1 < 0x100 {
            self.set_mode(bus, cursor, mode)?;
            Ok(0xFFFF)
        } else {
            self.resize(bus, cursor, mode)
        }
    }

    /// A mode as `_CRTMOD` sets it, with an empty graphic screen on or none.
    pub fn show(
        &self,
        bus: &mut RamBus,
        cursor: &CursorWork,
        graphic: &Graphic,
        mode: u8,
        graphics: bool,
    ) -> Step {
        self.set_mode(bus, cursor, mode)?;
        if graphics {
            self.clear_on(bus, graphic)?;
        }
        Ok(())
    }

    fn set_mode(&self, bus: &mut RamBus, cursor: &CursorWork, mode: u8) -> Step {
        write_u8(bus, WORK, &self.mode, mode)?;
        reached(bus.write_word(VIDEO_ENABLE, 0))?;
        cursor.turn_off(bus)?;
        // Planes 0 and 1 together, whole bitmap.
        reached(bus.write_word(CRTC_ACCESS, 0x0133))?;
        for at in (0..TVRAM_PLANE).step_by(4) {
            reached(bus.write_long(GuestAddr(TVRAM_BASE + at), 0))?;
        }
        reached(bus.write_word(CRTC_ACCESS, 0x0033))?;
        self.program(bus, cursor, mode)?;
        reached(bus.write_word(CRTC_PORT, 0))?;
        graphic_colors(bus, raster(mode).clock & 3)?;
        let memory = reached(bus.read_word(CRTC_MODE))?;
        reached(bus.write_word(CRTC_MODE, memory | GRAPHIC_STORAGE))?;
        cursor.turn_on(bus)?;
        for color in 0..16 {
            let value = start_color(bus, color)?;
            reached(bus.write_word(text_color_at(color), value))?;
        }
        let level = reached(bus.read_byte(SRAM_CONTRAST))?;
        reached(bus.write_byte(CONTRAST, level))?;
        reached(bus.write_word(GuestAddr(SPRITE_CONTROL), 0x0010))?;
        reached(bus.write_word(VIDEO_ENABLE, 0x0020))?;
        reached(bus.write_word(VIDEO_PRIORITY, 0x06E4))
    }

    /// D0 is the depth that was set again, or 0 when no graphics are shown.
    fn resize(&self, bus: &mut RamBus, cursor: &CursorWork, mode: u8) -> Step<u32> {
        write_u8(bus, WORK, &self.mode, mode)?;
        let shown = reached(bus.read_word(VIDEO_ENABLE))?;
        reached(bus.write_word(VIDEO_ENABLE, 0))?;
        self.program(bus, cursor, mode)?;
        let depth = if shown & 0x1F != 0 {
            self.keep_graphics(bus, mode)?
        } else {
            0
        };
        reached(bus.write_word(VIDEO_ENABLE, shown))?;
        Ok(u32::from(depth))
    }

    /// Set the colour depth of the mode again while graphics are shown.
    fn keep_graphics(&self, bus: &mut RamBus, mode: u8) -> Step<u16> {
        let (depth, mask) = match mode & 0x0C {
            0x0C => (3, 0xFFFF),
            0x08 => (1, 0x00FF),
            _ => (0, 0x000F),
        };
        let wide = mode & 0x0F < 4;
        let depth = if wide { depth | 4 } else { depth };
        let memory = reached(bus.read_word(CRTC_MODE))?;
        reached(bus.write_word(CRTC_MODE, (memory & 0xF8FF) | (depth << 8)))?;
        reached(bus.write_word(VIDEO_MODE, depth))?;
        write_u16(bus, WORK, &self.color_mask, mask)?;
        let line = if wide { 2048 } else { 1024 };
        write_u32(bus, WORK, &self.line_bytes, line)?;
        Ok(depth)
    }

    /// The registers and the work that follow from the size.
    fn program(&self, bus: &mut RamBus, cursor: &CursorWork, mode: u8) -> Step {
        let size = raster(mode);
        let timing = size.horizontal.iter().chain(&size.vertical);
        for (register, value) in (0..).zip(timing.chain([&size.adjust])) {
            reached(bus.write_word(GuestAddr(CRTC + register * 2), *value))?;
        }
        // The raster interrupt line and every scroll position.
        for register in 9..20 {
            reached(bus.write_word(GuestAddr(CRTC + register * 2), 0))?;
        }
        reached(bus.write_word(CRTC_ACCESS, 0x0033))?;
        for register in 22..25 {
            reached(bus.write_word(GuestAddr(CRTC + register * 2), 0))?;
        }
        reached(bus.write_word(CRTC_MODE, 0x0300 | u16::from(size.clock)))?;
        reached(bus.write_word(VIDEO_MODE, 3))?;
        for (register, value) in (1..).zip(size.sprite) {
            reached(bus.write_word(GuestAddr(SPRITE_CONTROL + register * 2), value))?;
        }

        let line = if has_small_page(mode) { 1024 } else { 2048 };
        write_u16(bus, WORK, &self.color_mask, 0)?;
        write_u32(bus, WORK, &self.line_bytes, line)?;
        write_u16(bus, WORK, &self.left, 0)?;
        write_u16(bus, WORK, &self.top, 0)?;
        write_u16(bus, WORK, &self.right, size.dots - 1)?;
        write_u16(bus, WORK, &self.bottom, size.lines - 1)?;
        write_u8(bus, WORK, &self.pages, graphic_pages(mode))?;
        write_u32(bus, WORK, &self.text_vram, TVRAM_BASE)?;
        write_u32(bus, WORK, &self.console_offset, 0)?;
        write_u16(bus, WORK, &cursor.max_column, size.dots / 8 - 1)?;
        write_u16(bus, WORK, &cursor.max_row, size.lines / 16 - 1)?;
        write_u16(bus, WORK, &cursor.column, 0)?;
        write_u16(bus, WORK, &cursor.row, 0)
    }

    /// `_G_CLR_ON`: clear graphic VRAM and show it in the depth of the mode.
    fn clear_on(&self, bus: &mut RamBus, graphic: &Graphic) -> Step<u32> {
        reached(bus.write_word(VIDEO_ENABLE, 0x0020))?;
        let memory = reached(bus.read_word(CRTC_MODE))?;
        // As plain storage, one page reaches everything the chip holds.
        reached(bus.write_word(CRTC_MODE, memory | GRAPHIC_STORAGE))?;
        graphic.start(bus)?;
        for at in (0..GRAPHIC_BYTES).step_by(4) {
            reached(bus.write_long(GuestAddr(GRAPHIC_VRAM + at), 0))?;
        }
        reached(bus.write_word(CRTC_MODE, memory & !GRAPHIC_STORAGE))?;
        let mode = read_u8(bus, WORK, &self.mode)?;
        let depth = self.keep_graphics(bus, mode)?;
        graphic_colors(bus, (depth & 3) as u8)?;
        reached(bus.write_word(VIDEO_ENABLE, 0x003F))?;
        Ok(0xFFFF)
    }

    /// `_TCOLOR`: text drawing goes to the lowest plane in the mask.
    fn text_planes(&self, bus: &mut RamBus, mask: u16) -> Step<u32> {
        let mask = mask & 0x0F;
        let plane = if mask == 0 { 0 } else { mask.trailing_zeros() };
        let base = TVRAM_BASE + plane * TVRAM_PLANE;
        write_u16(bus, WORK, &self.planes, mask)?;
        write_u32(bus, WORK, &self.text_vram, base)?;
        Ok(base)
    }
}

/// Start-up graphic colours: the 16 standard ones, 256 mixed ones, or a ramp
/// for 65536 colours. A mode change picks the set by the dot clock, and
/// `_G_CLR_ON` by the colour depth.
fn graphic_colors(bus: &mut RamBus, set: u8) -> Step {
    let count = if set == 0 { 16 } else { 256 };
    for index in 0..count {
        let color = match set {
            0 => standard_color(index as u16),
            1 => mixed_color(index as u16),
            _ => {
                let even = index as u16 & 0xFE;
                (even << 8) | even | 1
            }
        };
        reached(bus.write_word(GuestAddr(GRAPHIC_PALETTE + index * 2), color))?;
    }
    Ok(())
}

/// Two bits of green, three of red and three of blue, each spread over 0–31.
fn mixed_color(index: u16) -> u16 {
    let spread = |value: u16, top: u16| (value * 31 * 2 + top) / (top * 2);
    let green = spread(index >> 6, 3);
    let red = spread((index >> 3) & 7, 7);
    let blue = spread(index & 7, 7);
    (green << 11) | (red << 6) | (blue << 1)
}

fn text_color_at(color: u32) -> GuestAddr {
    GuestAddr(TEXT_PALETTE + color * 2)
}

fn start_color(bus: &mut RamBus, color: u32) -> Step<u16> {
    let index = match color {
        0..=3 => color,
        4..=7 => 4,
        _ => 5,
    };
    reached(bus.read_word(GuestAddr(SRAM_COLORS + index * 2)))
}

/// `$91`: how the graphic memory is split into pages. The answer is the high
/// byte of the CRTC's mode, and `$FFFF` only asks. The register would keep all
/// bits; the call passes on three of the low byte.
fn graphic_memory(bus: &mut RamBus, kind: u16) -> Step<u32> {
    let mode = reached(bus.read_word(CRTC_MODE))?;
    if kind != 0xFFFF {
        reached(bus.write_word(VIDEO_MODE, kind & 0xFF07))?;
        reached(bus.write_word(CRTC_MODE, mode & 0xF8FF | (kind & 7) << 8))?;
    }
    Ok(u32::from(mode >> 8))
}

/// `$92` and `$93`: a register of the video controller as it was. `$FFFF` only asks.
fn exchange(bus: &mut RamBus, register: GuestAddr, value: u16) -> Step<u32> {
    let old = reached(bus.read_word(register))?;
    if value != 0xFFFF {
        reached(bus.write_word(register, value))?;
    }
    Ok(u32::from(old))
}

/// `_CONTRAST`: the old level. `$FF` only asks, and `$FE` takes SRAM's.
fn contrast(bus: &mut RamBus, level: u8) -> Step<u32> {
    let before = reached(bus.read_byte(CONTRAST))? & 0x0F;
    let level = match level {
        0xFF => return Ok(u32::from(before)),
        0xFE => reached(bus.read_byte(SRAM_CONTRAST))?,
        level => level,
    };
    reached(bus.write_byte(CONTRAST, level))?;
    Ok(u32::from(before))
}

/// `_TPALET`. Colours 4 to 7 change together, and so do 8 to 15.
fn text_palette(bus: &mut RamBus, color: u8, value: u32) -> Step<u32> {
    if value == QUERY {
        return one_text_color(bus, color, value);
    }
    let color = u32::from(color);
    let value = if value == START_UP {
        start_color(bus, color)?
    } else {
        value as u16
    };
    let group = match color {
        0..=3 => color..color + 1,
        4..=7 => 4..8,
        _ => 8..16,
    };
    for color in group {
        reached(bus.write_word(text_color_at(color), value))?;
    }
    Ok(0)
}

/// `_TPALET2`, and the question both palette calls share.
fn one_text_color(bus: &mut RamBus, color: u8, value: u32) -> Step<u32> {
    if color > 15 {
        return Ok(QUERY);
    }
    let at = text_color_at(u32::from(color));
    if value == QUERY {
        return reached(bus.read_word(at)).map(u32::from);
    }
    reached(bus.write_word(at, value as u16))?;
    Ok(0)
}

/// `_HSVTORGB`: hue 0–191, saturation and value 0–31, from the high word down.
/// The result has green in the top five bits, then red and blue.
fn rgb_from_hsv(hsv: u32) -> u32 {
    let value = hsv & 31;
    let saturation = (hsv >> 8) & 31;
    let hue = hsv >> 16;
    let pack = |green: u32, red: u32, blue: u32| (green << 11) | (red << 6) | (blue << 1);
    if saturation == 0 {
        return pack(value, value, value);
    }
    // Both drops are rounded products of odd numbers, so that 31 acts as 1.
    let full = (value * 2 + 1) * (saturation * 2 + 1);
    let part = full * ((hue & 31) * 2 + 1);
    let low = value - (full + 64) / 128;
    let falling = value - (part + 4096) / 8192;
    let rising = low + value - falling;
    match (hue >> 5) & 7 {
        0 => pack(rising, value, low),
        1 => pack(value, falling, low),
        2 => pack(value, low, rising),
        3 => pack(falling, low, value),
        4 => pack(low, rising, value),
        5 => pack(low, value, falling),
        _ => QUERY,
    }
}
