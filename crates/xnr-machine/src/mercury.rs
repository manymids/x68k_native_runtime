//! The control side of the Mercury Unit (`$ECC000`–`$ECDFFF`): PCM through DMA
//! channel 2 and a YMF288. What they sound like is made elsewhere, from the
//! changes that are written down here.
//!
//! Unlike the other devices this one is not written from documents. It is moved
//! from `src/x68k_mercury.goose` and `src/x68k_ymf288.goose` of
//! `goose_sharp_x68000` (GPL-2.0-or-later). See `docs/device-sources.md`.

use std::collections::VecDeque;

pub const BASE: u32 = 0x00EC_C000;
pub const LAST: u32 = 0x00EC_DFFF;

/// Cycles of 10 MHz in a second.
const SECOND: u64 = 10_000_000;
/// Stereo frames that wait to be played, at most.
const MOST: usize = 96_000;
/// Cycles in the units of timer A and timer B: 144 and 2304 clocks of 8 MHz.
const TIMER_A_UNIT: i64 = 180;
const TIMER_B_UNIT: i64 = 2880;

/// What the synthesizer has to be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Register {
    /// Bit 8 is the second bank.
    pub at: u16,
    pub value: u8,
}

#[derive(Debug, Clone)]
pub(crate) struct Mercury {
    vector: u8,
    side: u8,
    mode: u8,
    /// The high byte of a word of PCM.
    high: u8,
    /// The left word of a stereo frame, whose right one is still to come.
    first: Option<u32>,
    /// Frames, the left word in the high half.
    frames: VecDeque<u32>,
    /// When the next frame goes out, in cycles times the rate.
    due: u64,
    selected: [u8; 2],
    registers: [u8; 512],
    written: [bool; 512],
    /// Register `$28` as last written for each channel.
    keys: [u8; 8],
    /// Cycles until timer A and timer B end, or `None` while they stand.
    timers: [Option<i64>; 2],
    flags: u8,
    asks: bool,
}

xnr_types::keep!(Mercury {
    vector,
    side,
    mode,
    high,
    first,
    frames,
    due,
    selected,
    registers,
    written,
    keys,
    timers,
    flags,
    asks,
});

/// The shape of a state needs one.
impl Default for Mercury {
    fn default() -> Self {
        Self::new(0)
    }
}

impl Mercury {
    pub fn new(now: u64) -> Self {
        let mut registers = [0; 512];
        // All of the SSG is silent, and FM goes to both sides.
        registers[0x07] = 0x3F;
        for at in [0xB4, 0xB5, 0xB6, 0x1B4, 0x1B5, 0x1B6] {
            registers[at] = 0xC0;
        }
        let mut mercury = Self {
            vector: 0,
            side: 0,
            mode: 0,
            high: 0,
            first: None,
            frames: VecDeque::new(),
            due: 0,
            selected: [0; 2],
            registers,
            written: [false; 512],
            keys: [0; 8],
            timers: [None; 2],
            flags: 0,
            asks: false,
        };
        mercury.restart(now);
        mercury
    }

    /// Frames in a second. Bits 5 and 4 choose the clock, and bit 7 the whole
    /// of it, or else half.
    fn rate(&self) -> u64 {
        let whole = match self.mode >> 4 & 3 {
            1 => 32_000,
            2 => 44_100,
            3 => 48_000,
            // Nothing is known of this: what is there before any choice.
            _ => return 44_100,
        };
        if self.mode & 0x80 != 0 {
            whole
        } else {
            whole / 2
        }
    }

    /// The sampling clock: high and then low in the time of each frame.
    pub fn clock_line(&self, now: u64) -> bool {
        (now * self.rate() * 2 / SECOND) & 1 == 0
    }

    fn is_stereo(&self) -> bool {
        self.mode & 0x02 != 0
    }

    fn restart(&mut self, now: u64) {
        self.due = now * self.rate() + SECOND;
    }

    /// Cycles from `now` until the next frame.
    pub fn until(&self, now: u64) -> i32 {
        let rate = self.rate();
        self.due.saturating_sub(now * rate).div_ceil(rate) as i32
    }

    pub fn is_due(&self, now: u64) -> bool {
        now * self.rate() >= self.due
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// The frame that goes out now, when there is one.
    pub fn next_frame(&mut self) -> Option<(i16, i16)> {
        self.due += SECOND;
        let frame = self.frames.pop_front()?;
        Some(((frame >> 16) as u16 as i16, frame as u16 as i16))
    }

    fn word(&mut self, word: u16) {
        let word = u32::from(word);
        let frame = if !self.is_stereo() {
            word << 16 | word
        } else if let Some(left) = self.first.take() {
            left << 16 | word
        } else {
            self.first = Some(word);
            return;
        };
        if self.frames.len() >= MOST {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }

    /// The registers of the YMF288 are at the odd addresses `$ECC0C1`–`$ECC0C7`.
    fn port(address: u32) -> Option<u32> {
        let at = address - BASE;
        (matches!(at, 0xC0..=0xC7) && at & 1 != 0).then_some(at >> 1 & 3)
    }

    pub fn read(&mut self, address: u32) -> u8 {
        if let Some(port) = Self::port(address) {
            return match port {
                0 | 2 => self.flags,
                1 => match self.selected[0] {
                    register @ 0..=0x0F => self.registers[usize::from(register)],
                    0xFF => 1 + (self.registers[0x20] & 1),
                    _ => 0,
                },
                _ => 0xFF,
            };
        }
        match address - BASE {
            // Which side is next: here it turns with every read.
            0x90 => {
                self.side ^= 0x08;
                self.side
            }
            0x91 => self.mode,
            0xA1 => 0x0F,
            0xB1 => self.vector,
            _ => 0xFF,
        }
    }

    /// The register of the YMF288 that was written, if one was.
    pub fn write(&mut self, address: u32, value: u8, now: u64) -> Option<Register> {
        if let Some(port) = Self::port(address) {
            let bank = (port >> 1) as usize;
            if port & 1 == 0 {
                self.selected[bank] = value;
                return None;
            }
            return Some(self.set(bank, self.selected[bank], value));
        }
        match address - BASE {
            0x80..=0x8F if address & 1 == 0 => self.high = value,
            0x80..=0x8F => self.word(u16::from_be_bytes([self.high, value])),
            0x91 => {
                let rate = self.rate();
                self.mode = value;
                self.first = None;
                if rate != self.rate() {
                    self.restart(now);
                }
            }
            0xB1 => self.vector = value,
            _ => {}
        }
        None
    }

    fn set(&mut self, bank: usize, register: u8, value: u8) -> Register {
        let at = bank << 8 | usize::from(register);
        self.registers[at] = value;
        self.written[at] = true;
        match at {
            0x27 => {
                self.flags &= !(value >> 4 & 3);
                let periods = self.periods();
                for (index, timer) in self.timers.iter_mut().enumerate() {
                    *timer = (value >> index & 1 != 0).then(|| timer.unwrap_or(periods[index]));
                }
            }
            0x28 => self.keys[usize::from(value & 7)] = value,
            _ => {}
        }
        Register {
            at: at as u16,
            value,
        }
    }

    fn periods(&self) -> [i64; 2] {
        let a = i64::from(self.registers[0x24]) << 2 | i64::from(self.registers[0x25] & 3);
        let b = i64::from(self.registers[0x26]);
        [(1024 - a) * TIMER_A_UNIT, (256 - b) * TIMER_B_UNIT]
    }

    /// `true` when timer A has ended in the mode in which it holds the keys of
    /// channel 3.
    pub fn pass(&mut self, cycles: i32) -> bool {
        let periods = self.periods();
        let mut speaks = false;
        for (index, timer) in self.timers.iter_mut().enumerate() {
            let Some(left) = timer else {
                continue;
            };
            *left -= i64::from(cycles);
            if *left > 0 {
                continue;
            }
            *left = periods[index] - -*left % periods[index];
            if self.registers[0x27] & (0x04 << index) != 0 {
                self.asks |= self.flags == 0;
                self.flags |= 1 << index;
            }
            speaks |= index == 0 && self.registers[0x27] & 0xC0 == 0x80;
        }
        speaks
    }

    pub fn has_interrupt(&self) -> bool {
        self.asks
    }

    pub fn acknowledge(&mut self) -> u8 {
        self.asks = false;
        self.vector
    }

    /// What a synthesizer that begins now has to be told.
    pub fn changes(&self) -> impl Iterator<Item = Register> + '_ {
        // The high part of a frequency is only taken with the low one.
        let is_high = |at: usize| matches!(at & 0xFF, 0xA4..=0xA6 | 0xAC..=0xAE);
        let registers = [true, false].into_iter().flat_map(move |high| {
            (0..512).filter(move |&at| is_high(at) == high && self.written[at] && at != 0x28)
        });
        let held = self.keys.iter().filter(|&&value| value & 0xF0 != 0);
        registers
            .map(|at| Register {
                at: at as u16,
                value: self.registers[at],
            })
            .chain(held.map(|&value| Register { at: 0x28, value }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(mercury: &mut Mercury, register: u8, value: u8) {
        mercury.write(BASE + 0xC1, register, 0);
        mercury.write(BASE + 0xC3, value, 0);
    }

    fn word(mercury: &mut Mercury, value: u16) {
        let [high, low] = value.to_be_bytes();
        mercury.write(BASE + 0x80, high, 0);
        mercury.write(BASE + 0x81, low, 0);
    }

    #[test]
    fn stereo_takes_two_words_for_a_frame_and_mono_one() {
        let mut mercury = Mercury::new(0);
        mercury.write(BASE + 0x91, 0x02, 0);
        word(&mut mercury, 0x0100);
        assert!(mercury.is_empty());
        word(&mut mercury, 0xFF00);
        assert_eq!(mercury.next_frame(), Some((0x0100, -0x0100)));
        mercury.write(BASE + 0x91, 0, 0);
        word(&mut mercury, 5);
        assert_eq!(mercury.next_frame(), Some((5, 5)));
        assert_eq!(mercury.next_frame(), None);
    }

    #[test]
    fn frames_come_at_the_rate_that_is_chosen() {
        // As `PCM8PP.X` has them for its rates, and the value at the start.
        for (mode, rate) in [
            (0x9F, 32_000),
            (0xAF, 44_100),
            (0xBF, 48_000),
            (0x1F, 16_000),
            (0x2F, 22_050),
            (0x3F, 24_000),
            (0x00, 44_100),
        ] {
            let mut mercury = Mercury::new(0);
            mercury.write(BASE + 0x91, mode, 0);
            let mut frames = 0;
            for now in 1..=SECOND / 10 {
                while mercury.is_due(now) {
                    mercury.next_frame();
                    frames += 1;
                }
            }
            assert_eq!(frames, rate / 10);
        }
    }

    #[test]
    fn timer_a_ends_and_asks_with_the_vector_of_the_program() {
        let mut mercury = Mercury::new(0);
        mercury.write(BASE + 0xB1, 0x40, 0);
        set(&mut mercury, 0x24, 0xFF);
        set(&mut mercury, 0x25, 0x03);
        set(&mut mercury, 0x27, 0x05);
        mercury.pass(179);
        assert!(!mercury.has_interrupt());
        mercury.pass(1);
        assert!(mercury.has_interrupt());
        assert_eq!(mercury.read(BASE + 0xC1), 1);
        assert_eq!(mercury.acknowledge(), 0x40);
        assert!(!mercury.has_interrupt());
        set(&mut mercury, 0x27, 0x15);
        assert_eq!(mercury.read(BASE + 0xC1), 0);
    }

    #[test]
    fn a_new_listener_gets_the_high_part_of_a_frequency_first() {
        let mut mercury = Mercury::new(0);
        set(&mut mercury, 0xA0, 0x34);
        set(&mut mercury, 0xA4, 0x22);
        set(&mut mercury, 0x28, 0xF0);
        let told: Vec<_> = mercury.changes().map(|register| register.at).collect();
        assert_eq!(told, [0xA4, 0xA0, 0x28]);
    }
}
