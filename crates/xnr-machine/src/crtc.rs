//! The CRT controller at `$E80000`: the lines of a frame, scrolling, the access to
//! the text screen, and the clearing of graphic VRAM.
//!
//! Where each rule comes from is written in `docs/device-sources.md`, under the
//! fourth rewriting.

use crate::gvram::{ClearArea, View};

/// CPU cycles of a frame at 31.5 kHz and at 15.98 kHz, with the standard
/// timing of the IPL ROM.
pub const VSYNC_HIGH: i32 = 180_317;
pub const VSYNC_NORM: i32 = 162_702;

/// The three oscillators of the dot clock, in Hz: 15 kHz, 31 kHz and 24 kHz.
const OSCILLATORS: [i64; 3] = [38_863_632, 69_551_900, 50_349_800];
/// For each choice of HRL ($E8E007 bit 1), high frequency (R20 bit 4) and the
/// horizontal resolution (R20 bits 1-0): the oscillator, and what divides it.
const OSCILLATOR_OF: [usize; 16] = [0, 0, 0, 0, 1, 1, 1, 2, 0, 0, 0, 0, 1, 1, 1, 2];
const DIVIDER_OF: [i64; 16] = [8, 4, 8, 8, 6, 3, 2, 2, 8, 4, 8, 8, 8, 4, 2, 2];

/// Four lines of one plane of the text screen: what a raster copy moves.
pub const RASTER_BYTES: usize = 4 * 128;

/// The bits that each register has. The others are lost.
const WIDTHS: [u16; 24] = [
    0x00FF, 0x00FF, 0x00FF, 0x00FF, 0x03FF, 0x03FF, 0x03FF, 0x03FF, // timing
    0x00FF, 0x03FF, // external sync, raster interrupt
    0x03FF, 0x03FF, // text scroll
    0x03FF, 0x03FF, 0x01FF, 0x01FF, 0x01FF, 0x01FF, 0x01FF, 0x01FF, // graphic scroll
    0x1F1F, 0x03FF, 0xFFFF, 0xFFFF, // modes, raster copy, mask
];

/// The timing of the standard 256 by 256 screen, which mode 0 stands for.
const FIRST: [u16; 9] = [37, 1, 0, 32, 259, 2, 16, 256, 36];

const MODE: usize = 20;
const ACCESS: usize = 21;
const RASTERS: usize = 22;
const MASK: usize = 23;

/// Mode register: graphic VRAM is plain memory, or one page of 1024 by 1024.
const STORAGE: u16 = 0x0800;
const LARGE: u16 = 0x0400;
const HIGH_FREQUENCY: u16 = 0x0010;

/// Action port.
const PORT: u32 = 0x481;
const COPY: u8 = 0x08;
const CLEAR: u8 = 0x02;
const CAPTURE: u8 = 0x01;

/// Bytes in each chosen plane of the text screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RasterCopy {
    pub from: usize,
    pub to: usize,
    pub planes: u8,
}

/// The lines of a frame. Line 0 is where the vertical sync begins, and the
/// lines from `top` up to `bottom` are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Raster {
    pub lines: i32,
    pub top: i32,
    pub bottom: i32,
    /// The line that asks for an interrupt.
    pub interrupt: i32,
    /// CPU cycles of all the lines.
    cycles: i32,
}

impl Default for Raster {
    /// Without a controller time still goes on by lines, and nothing is shown.
    fn default() -> Self {
        Self {
            lines: i32::from(FIRST[4]) + 1,
            top: 0,
            bottom: 0,
            interrupt: -1,
            cycles: VSYNC_NORM,
        }
    }
}

impl Raster {
    /// Cycles from the start of the frame to the end of a line. This goes on
    /// evenly after the last line, for a frame that became shorter while it ran.
    pub fn line_end(&self, line: i32) -> i32 {
        let passed = i64::from(line.max(0)) + 1;
        let end = passed * i64::from(self.cycles) / i64::from(self.lines.max(1));
        i32::try_from(end).unwrap_or(i32::MAX)
    }
}

/// How the lines on the tube and the rows of the picture go together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rows {
    /// Each row is on two lines.
    Twice,
    Once,
    /// Every line is two rows, one in each of two frames.
    Interlaced,
}

impl Rows {
    pub fn count(self, lines: i32) -> i32 {
        match self {
            Self::Twice => lines / 2,
            Self::Once => lines,
            Self::Interlaced => lines * 2,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Crtc {
    registers: [u16; WIDTHS.len()],
    /// Copying and capturing go on until the program stops them.
    going: u8,
    /// A clear of graphic VRAM waits for the next display period.
    asked: bool,
    /// Display periods that begin until the clear that goes on is done.
    clearing: u8,
    /// HRL, the choice between two dot clocks at the system port ($E8E007
    /// bit 1). The bus hands it over.
    hrl: bool,
}

xnr_types::keep!(Crtc {
    registers,
    going,
    asked,
    clearing,
    hrl,
});

impl Default for Crtc {
    fn default() -> Self {
        Self::new()
    }
}

impl Crtc {
    pub fn new() -> Self {
        let mut registers = [0; WIDTHS.len()];
        registers[..FIRST.len()].copy_from_slice(&FIRST);
        Self {
            registers,
            going: 0,
            asked: false,
            clearing: 0,
            hrl: false,
        }
    }

    /// The system port chose a dot clock.
    pub fn set_hrl(&mut self, hrl: bool) {
        self.hrl = hrl;
    }

    fn register(&self, index: usize) -> u16 {
        self.registers.get(index).copied().unwrap_or(0)
    }

    /// The register at a distance from `$E80000`, also one that a program
    /// cannot read.
    pub(crate) fn pair(&self, at: i32) -> i32 {
        usize::try_from(at / 2).map_or(0, |index| i32::from(self.register(index)))
    }

    pub fn read(&self, address: u32) -> u8 {
        let at = address & 0xFFF;
        if at == PORT {
            let clearing = if self.clearing > 0 { CLEAR } else { 0 };
            return self.going | clearing;
        }
        let index = at as usize / 2;
        match index {
            MODE | ACCESS => self.register(index).to_be_bytes()[at as usize % 2],
            _ => 0,
        }
    }

    /// The text screen is out of here, so a raster copy is handed back.
    pub fn write(&mut self, address: u32, value: u8) -> Option<RasterCopy> {
        let at = address & 0xFFF;
        if at == PORT {
            self.going = value & (COPY | CAPTURE);
            // Only a clear that goes on reads as 1, and it takes no other.
            self.asked |= value & CLEAR != 0 && self.clearing == 0;
            return self.raster_copy();
        }
        let index = at as usize / 2;
        let register = self.registers.get_mut(index)?;
        let mut bytes = register.to_be_bytes();
        bytes[at as usize % 2] = value;
        *register = u16::from_be_bytes(bytes) & WIDTHS[index];
        // A word comes with its high byte first, so only now both are there.
        (index == RASTERS && at % 2 == 1)
            .then(|| self.raster_copy())
            .flatten()
    }

    fn raster_copy(&self) -> Option<RasterCopy> {
        let planes = self.register(ACCESS) as u8 & 0x0F;
        let [from, to] = self.register(RASTERS).to_be_bytes();
        (self.going & COPY != 0 && planes != 0).then_some(RasterCopy {
            from: usize::from(from) * RASTER_BYTES,
            to: usize::from(to) * RASTER_BYTES,
            planes,
        })
    }

    /// The registers hold one less than what they count.
    pub fn raster(&self) -> Raster {
        let lines = self.pair(0x08) + 1;
        let top = (self.pair(0x0C) + 1).min(lines);
        Raster {
            lines,
            top,
            bottom: (self.pair(0x0E) + 1).clamp(top, lines),
            interrupt: self.pair(0x12),
            cycles: self.vertical_cycles(),
        }
    }

    /// CPU cycles of a frame at 10 MHz, as XEiJ counts them: 8 dots a
    /// character, R00 + 1 characters a line and R04 + 1 lines, at the dot
    /// clock that HRL and R20 choose. Without a horizontal total the standard
    /// frame of the frequency stands in.
    pub fn vertical_cycles(&self) -> i32 {
        let mode = usize::from(self.register(MODE) as u8);
        let characters = i64::from(self.pair(0x00)) + 1;
        if characters < 2 {
            return if mode & usize::from(HIGH_FREQUENCY) != 0 {
                VSYNC_HIGH
            } else {
                VSYNC_NORM
            };
        }
        let lines = match i64::from(self.pair(0x08) & 0x3FF) + 1 {
            1 => 568,
            lines => lines,
        };
        let choice = usize::from(self.hrl) << 3 | (mode >> 2 & 4) | (mode & 3);
        let cycles = 8 * DIVIDER_OF[choice] * characters * lines * 10_000_000
            / OSCILLATORS[OSCILLATOR_OF[choice]];
        i32::try_from(cycles).unwrap_or(i32::MAX)
    }

    pub fn rows(&self) -> Rows {
        let mode = self.register(MODE);
        match (mode & HIGH_FREQUENCY != 0, mode >> 2 & 3) {
            (true, 0) => Rows::Twice,
            (true, 1) | (false, 0) => Rows::Once,
            _ => Rows::Interlaced,
        }
    }

    /// Dots and rows that are shown, whatever the registers say.
    pub fn size(&self) -> (usize, usize) {
        let raster = self.raster();
        let width = (self.pair(0x06) - self.pair(0x04)) * 8;
        let height = self.rows().count(raster.bottom - raster.top);
        (
            width.clamp(8, 1024) as usize,
            height.clamp(1, 1024) as usize,
        )
    }

    /// The sprite controller does not follow the dot clock of 768 dots.
    pub fn has_sprites(&self) -> bool {
        self.register(MODE) & 2 == 0
    }

    /// The bits of the MFP's pins at a time of the frame: vertical display (4),
    /// raster interrupt (6, low while it asks) and horizontal sync (7).
    pub fn sync_pins(&self, beam: i32) -> u8 {
        let raster = self.raster();
        let beam = beam.max(0);
        let about = i64::from(beam) * i64::from(raster.lines) / i64::from(raster.cycles);
        let mut line = about as i32;
        if beam >= raster.line_end(line) {
            line += 1;
        }
        let began = if line == 0 {
            0
        } else {
            raster.line_end(line - 1)
        };
        let length = i64::from(raster.line_end(line) - began);
        let characters = i64::from(self.pair(0) | 1) + 1;
        let sync = i64::from(self.pair(2)) + 1;
        let shown = (raster.top..raster.bottom).contains(&line);
        let in_sync = i64::from(beam - began) * characters < sync * length;
        u8::from(shown) << 4 | u8::from(line != raster.interrupt) << 6 | u8::from(in_sync) << 7
    }

    /// How the CPU sees graphic VRAM.
    pub fn graphic_view(&self) -> View {
        let mode = self.register(MODE);
        if mode & STORAGE != 0 {
            return View::Storage;
        }
        if mode & LARGE != 0 {
            return View::Large;
        }
        match mode >> 8 & 3 {
            0 => View::Nibbles,
            1 => View::Bytes,
            2 => View::Doubled,
            _ => View::Words,
        }
    }

    /// The beam begins a line. Where the display period begins, a clear of
    /// graphic VRAM begins that a program has asked for, or one is done.
    pub fn begin_line(&mut self, line: i32) -> Option<ClearArea> {
        if !self.asked && self.clearing == 0 {
            return None;
        }
        let raster = self.raster();
        // Without a display period a frame counts from its first line.
        let begins = if raster.top < raster.bottom {
            raster.top
        } else {
            0
        };
        if line != begins {
            return None;
        }
        if self.asked {
            self.asked = false;
            self.clearing = match self.rows() {
                Rows::Interlaced => 2,
                _ => 1,
            };
            return None;
        }
        self.clearing = self.clearing.checked_sub(1)?;
        if self.clearing > 0 {
            return None;
        }
        let (width, height) = self.size();
        let large = self.register(MODE) & LARGE != 0;
        Some(ClearArea {
            large,
            blocks: self.register(ACCESS) as u8 & 0x0F,
            x: self.pair(0x18) as usize & !1,
            y: self.pair(0x1A) as usize,
            width,
            height,
        })
    }

    /// The planes that a write to any of them reaches, or `None` when it goes
    /// where its address says.
    pub fn joined_planes(&self) -> Option<u8> {
        let access = self.register(ACCESS);
        (access & 0x0100 != 0).then_some((access >> 4) as u8 & 0x0F)
    }

    /// The bits of a byte of the text screen that a write leaves as they are.
    pub fn protected_bits(&self, offset: usize) -> u8 {
        if self.register(ACCESS) & 0x0200 == 0 {
            return 0;
        }
        self.register(MASK).to_be_bytes()[offset % 2]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIGH_768: [u16; 9] = [137, 14, 28, 124, 567, 5, 40, 552, 27];

    fn set(crtc: &mut Crtc, register: u32, value: u16) -> Option<RasterCopy> {
        let [high, low] = value.to_be_bytes();
        let at = 0x00E8_0000 + register * 2;
        let first = crtc.write(at, high);
        assert_eq!(first, None);
        crtc.write(at + 1, low)
    }

    fn act(crtc: &mut Crtc, value: u8) -> Option<RasterCopy> {
        crtc.write(0x00E8_0480, 0);
        crtc.write(0x00E8_0481, value)
    }

    fn with(timing: [u16; 9], mode: u16) -> Crtc {
        let mut crtc = Crtc::new();
        for (register, value) in (0..).zip(timing) {
            set(&mut crtc, register, value);
        }
        set(&mut crtc, 20, mode);
        crtc
    }

    /// The table of the standard modes: the sizes and the rows come out of it.
    #[test]
    fn standard_timings_give_their_sizes() {
        let high = |horizontal: [u16; 4]| {
            let [a, b, c, d] = horizontal;
            [a, b, c, d, 567, 5, 40, 552, 27]
        };
        let low = |horizontal: [u16; 4]| {
            let [a, b, c, d] = horizontal;
            [a, b, c, d, 259, 2, 16, 256, 44]
        };
        for (timing, mode, size) in [
            (HIGH_768, 0x16, (768, 512)),
            (high([91, 9, 17, 81]), 0x15, (512, 512)),
            (high([91, 9, 17, 81]), 0x11, (512, 256)),
            (high([45, 4, 6, 38]), 0x10, (256, 256)),
            (low([75, 3, 5, 69]), 0x05, (512, 480)),
            (low([75, 3, 5, 69]), 0x01, (512, 240)),
            (low([37, 1, 0, 32]), 0x00, (256, 240)),
            // 24 kHz: 1024 by 424, and interlaced by 848.
            ([175, 15, 31, 159, 464, 7, 32, 456, 27], 0x16, (1024, 424)),
            ([175, 15, 31, 159, 464, 7, 32, 456, 27], 0x1A, (1024, 848)),
        ] {
            assert_eq!(with(timing, mode).size(), size, "mode {mode:02X}");
        }
        assert_eq!(Crtc::new().size(), (256, 240));
    }

    /// The frame is as long as the timing registers and the dot clock make
    /// it. The numbers are XEiJ's, measured with its clock in two games.
    #[test]
    fn the_frame_follows_the_timing_registers() {
        assert_eq!(with(HIGH_768, 0x16).vertical_cycles(), VSYNC_HIGH);
        // 256 dots at 31 kHz (SION II): 46 characters of 6 oscillator periods.
        let sion = with([45, 4, 6, 38, 567, 5, 40, 552, 27], 0x10);
        assert_eq!(sion.vertical_cycles(), VSYNC_HIGH);
        // 512 dots with HRL (Cho Ren Sha 68K): XEiJ counts 182,930 to 182,931.
        let mut ch68 = with([69, 6, 18, 50, 567, 5, 40, 552, 27], 0x11);
        assert_eq!(ch68.vertical_cycles(), 137_198);
        ch68.set_hrl(true);
        assert_eq!(ch68.vertical_cycles(), 182_931);
        assert_eq!(Crtc::new().vertical_cycles(), VSYNC_NORM);
    }

    #[test]
    fn lines_are_counted_from_the_vertical_sync() {
        let mut crtc = with(HIGH_768, 0x16);
        set(&mut crtc, 9, 100);
        let raster = crtc.raster();
        assert_eq!((raster.lines, raster.top, raster.bottom), (568, 41, 553));
        assert_eq!(raster.interrupt, 100);
        assert_eq!(raster.line_end(567), VSYNC_HIGH);
        assert!((0..2000).all(|line| raster.line_end(line) < raster.line_end(line + 1)));
        assert!(Raster::default().line_end(0) > 0);
    }

    #[test]
    fn any_registers_give_a_frame_that_ends() {
        for value in [0, 1, 0x00FF, 0x0155, 0x02AA, 0x03FF, 0xFFFF] {
            for other in [0, 7, 0x0200, 0xFFFF] {
                let mut crtc = Crtc::new();
                for register in 0..24 {
                    set(
                        &mut crtc,
                        register,
                        if register % 2 == 0 { value } else { other },
                    );
                }
                let raster = crtc.raster();
                assert!(raster.lines >= 1 && raster.top <= raster.bottom);
                assert!(raster.bottom <= raster.lines);
                let (width, height) = crtc.size();
                assert!((8..=1024).contains(&width) && (1..=1024).contains(&height));
                for beam in [i32::MIN, -1, 0, 1, VSYNC_HIGH - 1, VSYNC_HIGH * 2] {
                    crtc.sync_pins(beam);
                }
                act(&mut crtc, 0xFF);
                frame(&mut crtc);
                frame(&mut crtc);
            }
        }
    }

    #[test]
    fn pins_follow_the_beam() {
        let mut crtc = with(HIGH_768, 0x16);
        set(&mut crtc, 9, 41);
        let raster = crtc.raster();
        let begin = |line: i32| raster.line_end(line - 1);
        // 15 of 138 characters are sync, 34 of 317 cycles.
        for line in [1, 40, 41, 42, 552, 553, 567] {
            let shown = if (41..553).contains(&line) { 0x10 } else { 0 };
            let quiet = if line == 41 { 0 } else { 0x40 };
            assert_eq!(crtc.sync_pins(begin(line)), 0x80 | shown | quiet, "{line}");
            assert_eq!(crtc.sync_pins(begin(line) + 33), 0x80 | shown | quiet);
            assert_eq!(crtc.sync_pins(begin(line) + 36), shown | quiet);
            assert_eq!(crtc.sync_pins(begin(line + 1) - 1), shown | quiet);
        }
    }

    #[test]
    fn only_the_modes_and_the_port_are_read_back() {
        let mut crtc = Crtc::new();
        for register in 0..24 {
            set(&mut crtc, register, 0xFFFF);
        }
        for register in 0..24 {
            let at = 0x00E8_0000 + register * 2;
            let word = u16::from_be_bytes([crtc.read(at), crtc.read(at + 1)]);
            let expected = match register {
                20 => 0x1F1F,
                21 => 0x03FF,
                _ => 0,
            };
            assert_eq!(word, expected, "R{register:02}");
        }
        assert_eq!((crtc.pair(0x14), crtc.pair(0x1C)), (0x3FF, 0x1FF));
        assert_eq!((crtc.read(0x00E8_0030), crtc.read(0x00E8_04FF)), (0, 0));
        assert_eq!(crtc.write(0x00E8_0100, 0xFF), None);
    }

    #[test]
    fn a_raster_copy_goes_on_until_it_is_stopped() {
        let mut crtc = Crtc::new();
        assert_eq!(set(&mut crtc, 22, 0x0207), None);
        assert_eq!(act(&mut crtc, 8), None, "no plane is chosen");
        set(&mut crtc, 21, 0x0005);
        let copy = |from: usize, to: usize| {
            Some(RasterCopy {
                from: from * 512,
                to: to * 512,
                planes: 5,
            })
        };
        assert_eq!(act(&mut crtc, 8), copy(2, 7));
        assert_eq!(crtc.read(0x00E8_0481), 8);
        assert_eq!(set(&mut crtc, 22, 0x03FF), copy(3, 255));
        assert_eq!(act(&mut crtc, 0), None);
        assert_eq!(set(&mut crtc, 22, 0x0101), None);
    }

    /// The beam passes all lines of a frame.
    fn frame(crtc: &mut Crtc) -> Option<ClearArea> {
        let done: Vec<_> = (0..crtc.raster().lines)
            .filter_map(|line| crtc.begin_line(line))
            .collect();
        assert!(done.len() < 2);
        done.into_iter().next()
    }

    /// What the port reads after each frame, until the clear is done.
    fn clear_of(crtc: &mut Crtc) -> (Vec<u8>, ClearArea) {
        let mut seen = vec![crtc.read(0x00E8_0481)];
        loop {
            let area = frame(crtc);
            seen.push(crtc.read(0x00E8_0481));
            if let Some(area) = area {
                return (seen, area);
            }
            assert!(seen.len() < 9, "it does not end");
        }
    }

    #[test]
    fn a_clear_waits_for_a_vertical_period_and_takes_all_of_it() {
        let mut crtc = with(HIGH_768, 0x0316);
        set(&mut crtc, 21, 0x0003);
        set(&mut crtc, 12, 0x0105);
        set(&mut crtc, 13, 7);
        assert_eq!(frame(&mut crtc), None);
        act(&mut crtc, 2);
        let (seen, area) = clear_of(&mut crtc);
        assert_eq!(seen, [0, 2, 0]);
        assert_eq!((area.large, area.blocks), (false, 3));
        // The lowest bit of the horizontal place counts for nothing.
        assert_eq!((area.x, area.y), (0x104, 7));
        assert_eq!((area.width, area.height), (768, 512));
        assert_eq!(frame(&mut crtc), None);
        assert_eq!(frame(&mut crtc), None);
        // An interlaced screen takes two.
        set(&mut crtc, 20, 0x0305);
        act(&mut crtc, 2);
        assert_eq!(clear_of(&mut crtc).0, [0, 2, 2, 0]);
        assert_eq!(frame(&mut crtc), None);
    }

    /// The same on a whole machine: when the dots go, and what is read till then.
    #[test]
    fn a_clear_goes_from_one_display_period_to_the_next() {
        use xnr_types::GuestAddr;
        for (mode, periods) in [(0x0316, 1), (0x031A, 2)] {
            // The standard 768 by 512 timing: 41 of the 568 lines are before
            // the display period, and the frame is as long as the registers say.
            let raster = with(HIGH_768, mode).raster();
            let first = raster.line_end(raster.top - 1) as u64;
            let length = raster.line_end(raster.lines - 1) as u64;
            assert_eq!(length, VSYNC_HIGH as u64);
            for waited in [100, first - 100, first + 10, 90_000, 170_000] {
                let mut bus = crate::RamBus::xvi();
                for (index, value) in HIGH_768.iter().enumerate() {
                    bus.write_word(GuestAddr(0x00E8_0000 + 2 * index as u32), *value)
                        .unwrap();
                }
                for (at, value) in [(0x28, mode), (0x2A, 0x0F)] {
                    bus.write_word(GuestAddr(0x00E8_0000 + at), value).unwrap();
                }
                bus.write_word(GuestAddr(0x00C0_0000), 0x1234).unwrap();
                bus.advance_mfp(i32::try_from(waited).unwrap());
                bus.write_word(GuestAddr(0x00E8_0480), 2).unwrap();
                let begins = if waited < first {
                    first
                } else {
                    length + first
                };
                let ends = begins + periods * length;
                while bus.elapsed() < ends + 200_000 {
                    let now = bus.elapsed();
                    let port = bus.read_word(GuestAddr(0x00E8_0480)).unwrap();
                    let dot = bus.read_word(GuestAddr(0x00C0_0000)).unwrap();
                    assert_eq!(port == 2, (begins..ends).contains(&now), "{now}");
                    assert_eq!(dot, if now < ends { 0x1234 } else { 0 }, "{now}");
                    bus.advance_mfp(300);
                }
            }
        }
    }

    #[test]
    fn a_screen_that_shows_nothing_ends_a_clear_too() {
        for shown in [[600, 700], [100, 100], [200, 100]] {
            let mut crtc = with(HIGH_768, 0x0316);
            set(&mut crtc, 6, shown[0]);
            set(&mut crtc, 7, shown[1]);
            act(&mut crtc, 2);
            assert_eq!(clear_of(&mut crtc).0, [0, 2, 0]);
        }
    }

    #[test]
    fn a_clear_is_not_stopped_and_not_asked_for_twice() {
        let mut crtc = with(HIGH_768, 0x0316);
        act(&mut crtc, 2);
        act(&mut crtc, 0);
        assert_eq!(frame(&mut crtc), None);
        act(&mut crtc, 0);
        assert_eq!(crtc.read(0x00E8_0481), 2, "a zero does not stop it");
        // Whoever asks while one goes on is not heard.
        act(&mut crtc, 2);
        assert!(frame(&mut crtc).is_some());
        assert_eq!(frame(&mut crtc), None);
        assert_eq!(crtc.read(0x00E8_0481), 0);
        // But at once after it.
        act(&mut crtc, 2);
        assert_eq!(clear_of(&mut crtc).0, [0, 2, 0]);
    }

    #[test]
    fn a_one_in_the_mask_keeps_a_bit() {
        let mut crtc = Crtc::new();
        set(&mut crtc, 23, 0xF00F);
        assert_eq!((crtc.protected_bits(0), crtc.joined_planes()), (0, None));
        set(&mut crtc, 21, 0x0350);
        assert_eq!(
            (crtc.protected_bits(6), crtc.protected_bits(7)),
            (0xF0, 0x0F)
        );
        assert_eq!(crtc.joined_planes(), Some(5));
    }

    #[test]
    fn the_mode_says_how_graphic_memory_looks() {
        for (mode, view) in [
            (0x0016, View::Nibbles),
            (0x0116, View::Bytes),
            (0x0216, View::Doubled),
            (0x0316, View::Words),
            (0x0416, View::Large),
            (0x0B16, View::Storage),
            (0x0C16, View::Storage),
        ] {
            assert_eq!(with(HIGH_768, mode).graphic_view(), view);
        }
    }
}
