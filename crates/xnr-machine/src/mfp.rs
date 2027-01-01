//! The MC68901 multi-function peripheral (`$E88000`–`$E8803F`).
//!
//! Written from the data sheets of the MC68901 and MC68HC901 and "Inside
//! X68000". What comes from where, and what they leave open, is in
//! `docs/device-sources.md`.

use std::collections::VecDeque;

// The registers, at the odd addresses.
const PINS: u32 = 0x01;
const EDGES: u32 = 0x03;
const DIRECTION: u32 = 0x05;
const ENABLE: u32 = 0x07;
const PENDING: u32 = 0x0B;
const IN_SERVICE: u32 = 0x0F;
const MASK: u32 = 0x13;
const VECTOR: u32 = 0x17;
const MODE_A: u32 = 0x19;
const MODE_B: u32 = 0x1B;
const MODE_CD: u32 = 0x1D;
const DATA: u32 = 0x1F;
const SYNC_CHARACTER: u32 = 0x27;
const FORMAT: u32 = 0x29;
const RECEIVER: u32 = 0x2B;
const TRANSMITTER: u32 = 0x2D;
const SERIAL: u32 = 0x2F;

// The lines of the general port.
const H_SYNC: u8 = 0x80;
const RASTER: u8 = 0x40;
const DISPLAY: u8 = 0x10;
const FM: u8 = 0x08;

/// The lines that the CRTC does not drive: bit 5 has no source, the FM chip and
/// the two other causes of power-on ask for nothing, and the switch is on.
pub const GPIP_FIXED: u8 = 0x2B;

// Interrupts by number, the highest first in line.
const RECEIVED: u32 = 12;
const SENT: u32 = 10;
const SEND_ERROR: u32 = 9;
/// Of timers A to D.
const TIMEOUT: [u32; 4] = [13, 8, 5, 4];
/// Of lines 0 to 7.
const LINE: [u32; 8] = [0, 1, 2, 3, 6, 7, 14, 15];

const SOFTWARE_END: u8 = 0x08;

// The receiver.
const FULL: u8 = 0x80;
const ARRIVING: u8 = 0x04;
const STRIP: u8 = 0x02;
const RECEIVES: u8 = 0x01;

// The transmitter.
const EMPTY: u8 = 0x80;
const UNDERRUN: u8 = 0x40;
const ENDED: u8 = 0x10;
const SENDS: u8 = 0x01;
/// What a program can set in its register.
const SEND_SETTING: u8 = 0x2F;

/// 10 bits at 2,400 bps, in cycles of 10 MHz.
const KEY_CYCLES: i32 = 41_667;
/// Keys that wait at most.
const MOST_KEYS: usize = 64;

/// What the 4 MHz clock of the timers is divided by.
const DIVIDE: [i32; 8] = [0, 4, 10, 16, 50, 64, 100, 200];
const COUNT_EVENTS: u8 = 8;

#[must_use]
pub fn is_gpip(address: u32) -> bool {
    address & 0x3F == PINS
}

/// Timers C and D have modes 0 to 7 only.
#[derive(Debug, Clone, Default)]
struct Timer {
    mode: u8,
    /// What the counter begins with again.
    data: u8,
    counter: u8,
    /// Fifths of a clock since the last count. A cycle of the CPU is two.
    passed: i32,
}

xnr_types::keep!(Timer {
    mode,
    data,
    counter,
    passed,
});

impl Timer {
    fn new(mode: u8, data: u8) -> Self {
        Self {
            mode,
            data,
            counter: data,
            passed: 0,
        }
    }

    /// What is left of a division is lost with every change.
    fn set_mode(&mut self, mode: u8) {
        if mode != self.mode {
            self.mode = mode;
            self.passed = 0;
        }
    }

    /// A timer that runs takes the new value when it next begins again.
    fn set_data(&mut self, data: u8) {
        self.data = data;
        if self.mode == 0 {
            self.counter = data;
        }
    }

    /// `true` when it went through 1.
    fn count(&mut self, counts: i32) -> bool {
        // 0 stands for 256.
        let whole = |value: u8| i32::from(value.wrapping_sub(1)) + 1;
        let left = whole(self.counter) - counts;
        if left > 0 {
            self.counter = left as u8;
            return false;
        }
        let period = whole(self.data);
        self.counter = (period - -left % period) as u8;
        true
    }

    fn pass(&mut self, cycles: i32) -> bool {
        let unit = DIVIDE[usize::from(self.mode & 7)] * 5;
        if unit == 0 {
            return false;
        }
        self.passed += cycles * 2;
        if self.passed < unit {
            return false;
        }
        let counts = self.passed / unit;
        self.passed %= unit;
        self.count(counts)
    }

    fn measures_width(&self) -> bool {
        self.mode > COUNT_EVENTS
    }
}

#[derive(Debug, Clone)]
pub struct Mfp {
    /// The level of each line from outside.
    lines: u8,
    /// What the program put on the lines, for those that go out.
    output: u8,
    edges: u8,
    direction: u8,
    // One bit for each interrupt.
    enabled: u16,
    pending: u16,
    in_service: u16,
    unmasked: u16,
    vector: u8,
    timers: [Timer; 4],
    sync_character: u8,
    format: u8,
    /// `STRIP` and `RECEIVES`.
    receiver: u8,
    received: u8,
    is_full: bool,
    keys: VecDeque<u8>,
    /// Cycles until the first of `keys` is here, 0 while none is on its way.
    key_left: i32,
    /// `SEND_SETTING` and the underrun.
    transmitter: u8,
    /// A byte waits for the one on the line.
    waits: bool,
    /// Cycles until the line is free, 0 when it is.
    send_left: i32,
}

xnr_types::keep!(Mfp {
    lines,
    output,
    edges,
    direction,
    enabled,
    pending,
    in_service,
    unmasked,
    vector,
    timers,
    sync_character,
    format,
    receiver,
    received,
    is_full,
    keys,
    key_left,
    transmitter,
    waits,
    send_left,
});

impl Default for Mfp {
    fn default() -> Self {
        Self::new()
    }
}

/// Registers of 16 interrupts come in two halves, the high numbers first.
fn half(bits: u16, second: bool) -> u8 {
    bits.to_be_bytes()[usize::from(second)]
}

fn set_half(bits: &mut u16, second: bool, value: u8) {
    let mut bytes = bits.to_be_bytes();
    bytes[usize::from(second)] = value;
    *bits = u16::from_be_bytes(bytes);
}

impl Mfp {
    /// As Human68k leaves it, since a program can begin without the ROM.
    #[must_use]
    pub fn new() -> Self {
        Self {
            lines: GPIP_FIXED | RASTER,
            output: 0,
            edges: 0x06,
            direction: 0,
            enabled: 0x183E,
            pending: 0,
            in_service: 0,
            unmasked: 0x183E,
            vector: 0x40,
            timers: [
                Timer::new(COUNT_EVENTS, 1),
                Timer::new(1, 13),
                Timer::new(7, 200),
                Timer::new(7, 20),
            ],
            sync_character: 0,
            format: 0x88,
            receiver: RECEIVES,
            received: 0,
            is_full: false,
            keys: VecDeque::new(),
            key_left: 0,
            transmitter: SENDS,
            waits: false,
            send_left: 0,
        }
    }

    pub fn read(&mut self, address: u32) -> u8 {
        let register = address & 0x3F;
        match register {
            PINS => self.pins(),
            EDGES => self.edges,
            DIRECTION => self.direction,
            ENABLE | 0x09 => half(self.enabled, register != ENABLE),
            PENDING | 0x0D => half(self.pending, register != PENDING),
            IN_SERVICE | 0x11 => half(self.in_service, register != IN_SERVICE),
            MASK | 0x15 => half(self.unmasked, register != MASK),
            VECTOR => self.vector,
            MODE_A => self.timers[0].mode,
            MODE_B => self.timers[1].mode,
            MODE_CD => self.timers[2].mode << 4 | self.timers[3].mode,
            0x1F | 0x21 | 0x23 | 0x25 => self.timers[(register - DATA) as usize / 2].counter,
            SYNC_CHARACTER => self.sync_character,
            FORMAT => self.format,
            RECEIVER => {
                self.receiver
                    | if self.is_full { FULL } else { 0 }
                    | if self.key_left > 0 { ARRIVING } else { 0 }
            }
            TRANSMITTER => {
                let state = self.transmitter
                    | if self.waits { 0 } else { EMPTY }
                    | if self.transmitter & SENDS == 0 {
                        ENDED
                    } else {
                        0
                    };
                self.transmitter &= !UNDERRUN;
                state
            }
            SERIAL => {
                self.is_full = false;
                self.received
            }
            _ => 0,
        }
    }

    pub fn write(&mut self, address: u32, value: u8) {
        let register = address & 0x3F;
        match register {
            PINS => self.with_lines(|mfp| mfp.output = value),
            EDGES => self.with_lines(|mfp| mfp.edges = value),
            DIRECTION => self.with_lines(|mfp| mfp.direction = value),
            ENABLE | 0x09 => {
                set_half(&mut self.enabled, register != ENABLE, value);
                self.pending &= self.enabled;
            }
            PENDING | 0x0D => {
                let kept = half(self.pending, register != PENDING) & value;
                set_half(&mut self.pending, register != PENDING, kept);
            }
            IN_SERVICE | 0x11 => {
                let kept = half(self.in_service, register != IN_SERVICE) & value;
                set_half(&mut self.in_service, register != IN_SERVICE, kept);
            }
            MASK | 0x15 => set_half(&mut self.unmasked, register != MASK, value),
            VECTOR => {
                self.vector = value & 0xF8;
                if value & SOFTWARE_END == 0 {
                    self.in_service = 0;
                }
            }
            MODE_A => self.with_lines(|mfp| mfp.timers[0].set_mode(value & 0x0F)),
            MODE_B => self.with_lines(|mfp| mfp.timers[1].set_mode(value & 0x0F)),
            MODE_CD => {
                self.timers[2].set_mode(value >> 4 & 7);
                self.timers[3].set_mode(value & 7);
            }
            0x1F | 0x21 | 0x23 | 0x25 => {
                self.timers[(register - DATA) as usize / 2].set_data(value);
            }
            SYNC_CHARACTER => self.sync_character = value,
            FORMAT => self.format = value & 0xFE,
            RECEIVER => {
                self.receiver = value & (STRIP | RECEIVES);
                if value & RECEIVES == 0 {
                    self.is_full = false;
                    self.key_left = 0;
                }
            }
            TRANSMITTER => {
                let underrun = if value & SENDS == 0 { 0 } else { UNDERRUN };
                self.transmitter = self.transmitter & underrun | value & SEND_SETTING;
                self.send();
            }
            SERIAL => {
                self.waits = true;
                self.send();
            }
            _ => {}
        }
    }

    /// The lines as a program reads them.
    fn pins(&self) -> u8 {
        self.output & self.direction | self.lines & !self.direction
    }

    /// Lines at the level that asks for an interrupt when it comes. The end of
    /// a pulse that a timer measures asks, not its beginning.
    fn active(&self) -> u8 {
        let mut turned = 0;
        for (timer, line) in [(0, DISPLAY), (1, FM)] {
            if self.timers[timer].measures_width() {
                turned |= line;
            }
        }
        !(self.pins() ^ self.edges) ^ turned
    }

    /// Change what the lines depend on, and ask for what comes of it.
    fn with_lines(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.active();
        change(self);
        let mut came = self.active() & !before;
        while came != 0 {
            let line = came.trailing_zeros();
            came &= came - 1;
            self.ask(LINE[line as usize]);
        }
    }

    fn set_line(&mut self, line: u8, high: bool) {
        self.with_lines(|mfp| {
            if high {
                mfp.lines |= line;
            } else {
                mfp.lines &= !line;
            }
        });
    }

    fn ask(&mut self, number: u32) {
        self.pending |= self.enabled & 1 << number;
    }

    /// Timers and the serial line. The length of a frame has no part in them:
    /// timer A counts the frames that `begin_line` shows.
    pub fn step_cycles(&mut self, cycles: i32, _frame_cycles: i32) {
        // A longer time than any frame, and no overflow.
        let cycles = cycles.clamp(0, 1 << 28);
        for index in 0..self.timers.len() {
            // The inputs are the display period and, for timer B, always low.
            let gate = match index {
                0 => self.lines & DISPLAY != 0,
                _ => false,
            };
            let edge = self.edges & [DISPLAY, FM][index & 1] != 0;
            let timer = &mut self.timers[index];
            if timer.measures_width() && gate != edge {
                continue;
            }
            if timer.pass(cycles) {
                self.ask(TIMEOUT[index]);
            }
        }
        self.pass_send(cycles);
        self.pass_key(cycles);
    }

    fn pass_key(&mut self, cycles: i32) {
        if self.keys.is_empty() || self.is_full || self.receiver & RECEIVES == 0 {
            return;
        }
        // The keyboard sends the next one when the last one is read.
        if self.key_left == 0 {
            self.key_left = KEY_CYCLES;
        }
        self.key_left = (self.key_left - cycles).max(0);
        if self.key_left == 0 {
            if let Some(key) = self.keys.pop_front() {
                self.received = key;
                self.is_full = true;
                self.ask(RECEIVED);
            }
        }
    }

    /// Nothing in the keyboard depends on what is sent to it.
    fn send(&mut self) {
        if self.waits && self.send_left == 0 && self.transmitter & SENDS != 0 {
            self.waits = false;
            self.send_left = KEY_CYCLES;
            self.ask(SENT);
        }
    }

    fn pass_send(&mut self, cycles: i32) {
        if self.send_left == 0 {
            return;
        }
        self.send_left = (self.send_left - cycles).max(0);
        if self.send_left == 0 {
            if !self.waits && self.transmitter & SENDS != 0 {
                self.transmitter |= UNDERRUN;
                self.ask(SEND_ERROR);
            }
            self.send();
        }
    }

    /// The beam is at the start of `line`. Its sync pulse is short, so both of
    /// its edges are here.
    pub fn begin_line(&mut self, line: i32, raster: &crate::crtc::Raster) {
        self.set_line(H_SYNC, true);
        self.set_line(H_SYNC, false);
        self.set_line(RASTER, line != raster.interrupt);
        let shown = (raster.top..raster.bottom).contains(&line);
        if shown == (self.lines & DISPLAY != 0) {
            return;
        }
        self.set_line(DISPLAY, shown);
        let counts = self.timers[0].mode == COUNT_EVENTS;
        if counts && shown == (self.edges & DISPLAY != 0) && self.timers[0].count(1) {
            self.ask(TIMEOUT[0]);
        }
    }

    /// The beam leaves `line`.
    pub fn end_line(&mut self, _line: i32, _raster: &crate::crtc::Raster) {
        self.set_line(RASTER, true);
    }

    /// The FM chip asks. Its line is high again at once.
    pub fn sound(&mut self) {
        self.set_line(FM, false);
        self.set_line(FM, true);
    }

    /// `false` when too many wait already. For keys that come up there is
    /// more room, one place for each key: one that is lost stays down.
    pub fn send_key(&mut self, code: u8) -> bool {
        let most = MOST_KEYS + if code & 0x80 == 0 { 0 } else { 0x80 };
        let room = self.keys.len() < most;
        if room {
            self.keys.push_back(code);
        }
        room
    }

    #[must_use]
    pub fn keys_taken(&self) -> bool {
        self.keys.is_empty() && !self.is_full
    }

    /// The interrupt that is first in line. One in service holds back itself
    /// and all below.
    fn first(&self) -> Option<u32> {
        let number = (self.pending & self.unmasked).checked_ilog2()?;
        self.in_service
            .checked_ilog2()
            .is_none_or(|served| served < number)
            .then_some(number)
    }

    #[must_use]
    pub fn has_pending(&self) -> bool {
        self.first().is_some()
    }

    pub fn acknowledge(&mut self) -> Option<u8> {
        let number = self.first()?;
        self.pending &= !(1 << number);
        if self.vector & SOFTWARE_END != 0 {
            self.in_service |= 1 << number;
        }
        Some(self.vector & 0xF0 | number as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crtc::Raster;

    const FRAME: i32 = 180_317;

    /// All interrupts on, no timer running and nothing pending.
    fn quiet() -> Mfp {
        let mut mfp = Mfp::new();
        for (register, value) in [
            (MODE_A, 0),
            (MODE_B, 0),
            (MODE_CD, 0),
            (ENABLE, 0xFF),
            (0x09, 0xFF),
            (MASK, 0xFF),
            (0x15, 0xFF),
        ] {
            mfp.write(register, value);
        }
        mfp
    }

    fn raster() -> Raster {
        let mut raster = Raster::default();
        raster.lines = 10;
        raster.top = 2;
        raster.bottom = 8;
        raster.interrupt = 5;
        raster
    }

    fn frame(mfp: &mut Mfp) {
        for line in 0..10 {
            mfp.begin_line(line, &raster());
            mfp.end_line(line, &raster());
        }
    }

    /// The interrupts that ask, highest first, and none after.
    fn asked(mfp: &mut Mfp) -> Vec<u8> {
        std::iter::from_fn(|| mfp.acknowledge().map(|vector| vector & 15)).collect()
    }

    #[test]
    fn it_begins_as_the_system_leaves_it() {
        let mut mfp = Mfp::new();
        for (register, value) in [
            (0x03, 0x06),
            (0x05, 0x00),
            (0x07, 0x18),
            (0x09, 0x3E),
            (0x13, 0x18),
            (0x15, 0x3E),
            (0x17, 0x40),
            (0x19, 0x08),
            (0x1B, 0x01),
            (0x1D, 0x77),
            (0x1F, 1),
            (0x21, 13),
            (0x23, 200),
            (0x25, 20),
            (0x29, 0x88),
            (0x2B, 0x01),
            (0x2D, 0x81),
            (0x31, 0),
            (0x02, 0),
        ] {
            assert_eq!(mfp.read(0x00E8_8000 + register), value, "{register:02X}");
        }
        assert!(is_gpip(0x00E8_8001) && !is_gpip(0x00E8_8003));
    }

    #[test]
    fn a_register_keeps_only_the_bits_it_has() {
        let mut mfp = quiet();
        for (register, value) in [(VECTOR, 0xF8), (FORMAT, 0xFE), (RECEIVER, 0x03)] {
            mfp.write(register, 0xFF);
            assert_eq!(mfp.read(register), value);
        }
        mfp.write(MODE_CD, 0xFF);
        assert_eq!(mfp.read(MODE_CD), 0x77);
        mfp.write(MODE_A, 0x1F);
        assert_eq!(mfp.read(MODE_A), 0x0F);
    }

    #[test]
    fn a_timer_begins_again_after_1() {
        let mut mfp = quiet();
        // 4 MHz by 10 is 25 cycles for each count.
        mfp.write(0x23, 3);
        mfp.write(MODE_CD, 0x20);
        mfp.step_cycles(74, FRAME);
        assert_eq!((mfp.read(0x23), mfp.has_pending()), (1, false));
        mfp.step_cycles(1, FRAME);
        assert_eq!((mfp.read(0x23), asked(&mut mfp)), (3, vec![5]));
        // A long time is one request, and the count goes on in step.
        mfp.step_cycles(75 * 1000 + 25, FRAME);
        assert_eq!((mfp.read(0x23), asked(&mut mfp)), (2, vec![5]));
    }

    #[test]
    fn the_length_of_a_count_is_exact() {
        for (mode, tenths) in [
            (1, 100),
            (2, 250),
            (3, 400),
            (4, 1250),
            (5, 1600),
            (6, 2500),
            (7, 5000),
        ] {
            let mut mfp = quiet();
            // 0 counts 256.
            mfp.write(0x25, 0);
            mfp.write(MODE_CD, mode);
            let period = tenths * 256 / 10;
            for _ in 0..period - 1 {
                mfp.step_cycles(1, FRAME);
            }
            assert!(!mfp.has_pending());
            mfp.step_cycles(1, FRAME);
            assert_eq!(asked(&mut mfp), [4]);
            assert_eq!(mfp.read(0x25), 0);
        }
    }

    #[test]
    fn a_running_timer_takes_a_new_value_when_it_begins_again() {
        let mut mfp = quiet();
        mfp.write(0x21, 2);
        mfp.write(MODE_B, 1);
        mfp.write(0x21, 9);
        assert_eq!(mfp.read(0x21), 2);
        mfp.step_cycles(20, FRAME);
        assert_eq!((mfp.read(0x21), asked(&mut mfp)), (9, vec![8]));
        // A stop keeps the count and loses the rest of the division.
        mfp.step_cycles(19, FRAME);
        mfp.write(MODE_B, 0);
        mfp.step_cycles(1000, FRAME);
        assert_eq!(mfp.read(0x21), 8);
        mfp.write(MODE_B, 1);
        mfp.step_cycles(9, FRAME);
        assert_eq!(mfp.read(0x21), 8);
        mfp.step_cycles(1, FRAME);
        assert_eq!(mfp.read(0x21), 7);
    }

    #[test]
    fn timer_a_counts_frames_at_the_edge_that_is_set() {
        for (edges, last) in [(0x00, 7), (0x10, 1)] {
            let mut mfp = quiet();
            mfp.write(EDGES, edges);
            mfp.write(0x1F, 2);
            mfp.write(MODE_A, COUNT_EVENTS);
            frame(&mut mfp);
            assert_eq!(mfp.read(0x1F), 1);
            mfp.write(PENDING, 0);
            for line in 0..=last {
                mfp.begin_line(line, &raster());
            }
            assert_eq!(mfp.read(0x1F), 1);
            mfp.begin_line(last + 1, &raster());
            assert_eq!(mfp.read(0x1F), 2);
            assert_ne!(mfp.read(PENDING) & 0x20, 0);
        }
    }

    #[test]
    fn a_width_is_counted_while_the_line_is_active() {
        let mut mfp = quiet();
        mfp.write(EDGES, 0x10);
        mfp.write(0x1F, 100);
        mfp.write(MODE_A, 9);
        mfp.step_cycles(50, FRAME);
        assert_eq!(mfp.read(0x1F), 100);
        mfp.begin_line(2, &raster());
        mfp.write(0x0D, 0);
        mfp.step_cycles(50, FRAME);
        assert_eq!(mfp.read(0x1F), 95);
        // The end of the pulse asks.
        assert_eq!(mfp.read(0x0D) & 0x40, 0);
        mfp.begin_line(8, &raster());
        assert_ne!(mfp.read(0x0D) & 0x40, 0);
        mfp.step_cycles(50, FRAME);
        assert_eq!(mfp.read(0x1F), 95);
        // The line of timer B is always low.
        mfp.write(0x21, 100);
        mfp.write(MODE_B, 9);
        mfp.step_cycles(50, FRAME);
        assert_eq!(mfp.read(0x21), 95);
    }

    #[test]
    fn the_lines_of_the_screen_ask() {
        let mut mfp = quiet();
        frame(&mut mfp);
        // Falling edges: line sync, raster and the end of the display.
        assert_eq!(asked(&mut mfp), [15, 14, 6]);
        mfp.begin_line(4, &raster());
        assert_eq!(asked(&mut mfp), [15]);
        mfp.begin_line(5, &raster());
        assert_eq!(
            (mfp.read(PINS) & RASTER, asked(&mut mfp)),
            (0, vec![15, 14])
        );
        // With the other edge the raster asks when its line ends.
        mfp.end_line(5, &raster());
        mfp.write(EDGES, RASTER | 0x06);
        assert_eq!(asked(&mut mfp), [14]);
        mfp.begin_line(5, &raster());
        assert_eq!(asked(&mut mfp), [15]);
        mfp.end_line(5, &raster());
        assert_eq!(asked(&mut mfp), [14]);
    }

    #[test]
    fn the_sound_chip_asks_each_time() {
        let mut mfp = quiet();
        for edges in [0, FM] {
            mfp.write(EDGES, edges);
            asked(&mut mfp);
            mfp.sound();
            assert_eq!(asked(&mut mfp), [3]);
        }
        assert_eq!(mfp.read(PINS) & FM, FM);
    }

    #[test]
    fn a_line_that_goes_out_reads_what_was_written() {
        let mut mfp = quiet();
        mfp.write(DIRECTION, 0x03);
        mfp.write(PINS, 0xFE);
        assert_eq!(mfp.read(PINS), GPIP_FIXED & !1 | RASTER);
    }

    #[test]
    fn a_disabled_interrupt_is_lost_and_a_masked_one_waits() {
        let mut mfp = quiet();
        mfp.write(0x15, 0xF7);
        mfp.sound();
        assert!(!mfp.has_pending());
        assert_eq!(mfp.read(0x0D), 0x08);
        mfp.write(0x15, 0xFF);
        assert!(mfp.has_pending());
        mfp.write(0x09, 0xF7);
        assert_eq!(mfp.read(0x0D), 0);
        mfp.sound();
        mfp.write(0x09, 0xFF);
        assert!(!mfp.has_pending());
        // A 0 clears, a 1 does not set.
        mfp.sound();
        mfp.write(0x0D, 0xFF);
        assert_eq!(mfp.read(0x0D), 0x08);
        mfp.write(0x0D, 0xF7);
        assert_eq!(mfp.read(0x0D), 0);
    }

    #[test]
    fn one_in_service_holds_back_those_below() {
        let mut mfp = quiet();
        mfp.write(VECTOR, 0x48);
        mfp.sound();
        assert_eq!(mfp.acknowledge(), Some(0x43));
        assert_eq!(mfp.read(0x11), 0x08);
        mfp.sound();
        assert!(!mfp.has_pending());
        mfp.begin_line(0, &raster());
        assert_eq!(mfp.acknowledge(), Some(0x4F));
        mfp.write(IN_SERVICE, 0x7F);
        assert!(!mfp.has_pending());
        mfp.write(0x11, 0xF7);
        assert_eq!(mfp.acknowledge(), Some(0x43));
        // Without the bit nothing stays in service.
        mfp.write(VECTOR, 0x50);
        assert_eq!(mfp.read(0x11), 0);
        mfp.sound();
        assert_eq!(mfp.acknowledge(), Some(0x53));
        assert_eq!((mfp.read(0x11), mfp.acknowledge()), (0, None));
    }

    #[test]
    fn a_key_waits_for_the_one_before_to_be_read() {
        let mut mfp = quiet();
        assert!(mfp.keys_taken());
        assert!(mfp.send_key(0x1E) && mfp.send_key(0x9E));
        mfp.step_cycles(KEY_CYCLES - 1, FRAME);
        assert_eq!((mfp.read(RECEIVER), mfp.has_pending()), (0x05, false));
        mfp.step_cycles(1, FRAME);
        assert_eq!((mfp.read(RECEIVER), asked(&mut mfp)), (0x81, vec![12]));
        mfp.step_cycles(10 * KEY_CYCLES, FRAME);
        assert!(!mfp.has_pending());
        assert_eq!(mfp.read(SERIAL), 0x1E);
        assert_eq!(mfp.read(RECEIVER), 0x01);
        mfp.step_cycles(KEY_CYCLES, FRAME);
        assert!(!mfp.keys_taken());
        assert_eq!(mfp.read(SERIAL), 0x9E);
        assert!(mfp.keys_taken());
    }

    #[test]
    fn keys_wait_for_the_receiver_and_not_without_end() {
        let mut mfp = quiet();
        mfp.write(RECEIVER, 0);
        assert!((0..MOST_KEYS).all(|_| mfp.send_key(1)));
        assert!(!mfp.send_key(1));
        assert!((0x80..=0xFF).all(|key| mfp.send_key(key)));
        assert!(!mfp.send_key(0x81));
        mfp.step_cycles(2 * KEY_CYCLES, FRAME);
        assert!(!mfp.has_pending());
        mfp.write(RECEIVER, 1);
        mfp.step_cycles(KEY_CYCLES, FRAME);
        assert_eq!(asked(&mut mfp), [12]);
        mfp.write(RECEIVER, 0);
        assert_eq!(mfp.read(RECEIVER), 0);
    }

    #[test]
    fn bytes_to_the_keyboard_leave_one_after_the_other() {
        let mut mfp = quiet();
        mfp.write(SERIAL, 0x80);
        assert_eq!((mfp.read(TRANSMITTER), asked(&mut mfp)), (0x81, vec![10]));
        mfp.write(SERIAL, 0x81);
        assert_eq!((mfp.read(TRANSMITTER), mfp.has_pending()), (0x01, false));
        mfp.step_cycles(KEY_CYCLES, FRAME);
        assert_eq!((mfp.read(TRANSMITTER), asked(&mut mfp)), (0x81, vec![10]));
        mfp.step_cycles(KEY_CYCLES, FRAME);
        assert_eq!((mfp.read(TRANSMITTER), asked(&mut mfp)), (0xC1, vec![9]));
        assert_eq!(mfp.read(TRANSMITTER), 0x81);
        mfp.write(TRANSMITTER, 0);
        mfp.write(SERIAL, 0x80);
        assert_eq!(mfp.read(TRANSMITTER), 0x10);
    }

    #[test]
    fn no_value_stops_the_host() {
        let mut mfp = Mfp::new();
        let mut value = 1u32;
        for _ in 0..50_000 {
            value = value.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            mfp.write(value >> 8, (value >> 20) as u8);
            mfp.read(value >> 9);
            mfp.step_cycles(value as i32, FRAME);
            mfp.begin_line(value as i32 >> 4, &raster());
            mfp.acknowledge();
        }
    }
}
