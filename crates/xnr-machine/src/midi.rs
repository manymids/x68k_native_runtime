//! The YM3802 of the MIDI board CZ-6BM1 (`$EAFA01`–`$EAFA0F`). It sends, and
//! nothing is on its input.
//!
//! Written from the catalogue of the YM3802, "Outside X68000" and an article in
//! Oh!X. What comes from where, and what they leave open, is in
//! `docs/device-sources.md`.

use std::collections::VecDeque;

use crate::instrument::Instrument;

/// Bytes that wait to be sent, at most.
const DEPTH: usize = 16;
/// Messages that go before them, at most.
const URGENT_DEPTH: usize = 4;

/// The unit of both timers, 8 microseconds, in cycles of 10 MHz.
const TIMER_CYCLES: i32 = 80;
const TIMER_BITS: u16 = 0x3FFF;

// Causes of an interrupt, by bit.
const TIMER: u8 = 0x80;
const SENT: u8 = 0x40;
const RECORDED: u8 = 0x08;
const PLAYED: u8 = 0x04;
const CLICK: u8 = 0x02;

// Register 05.
const CLICK_IS_CLOCK: u8 = 0x08;
// Register 14.
const SEND_CLOCK: u8 = 0x10;
const CLOCK_SOURCE: u8 = 0x03;
// Register 55.
const CLEAR: u8 = 0x80;
const CLEAR_IDLE: u8 = 0x04;
const SENDS: u8 = 0x01;

const CLOCK_MESSAGE: u8 = 0xF8;
/// What a counter hears: begin, go on, stop.
const BEGIN: u8 = 2;
const GO_ON: u8 = 3;
const STOP: u8 = 4;

/// A 14-bit timer that begins again by itself. 0 is a timer that stands.
#[derive(Debug, Clone, Default)]
struct Timer {
    value: u16,
    /// Cycles until it is at 0.
    left: i32,
}

xnr_types::keep!(Timer { value, left });

impl Timer {
    fn set_low(&mut self, value: u8) {
        self.value = self.value & 0x3F00 | u16::from(value);
    }

    fn set_high(&mut self, value: u8) {
        self.value = (self.value & 0xFF | u16::from(value) << 8) & TIMER_BITS;
        if value & 0x80 != 0 {
            self.left = self.period();
        }
    }

    fn period(&self) -> i32 {
        i32::from(self.value) * TIMER_CYCLES
    }

    /// How often it came to 0.
    fn pass(&mut self, cycles: i32) -> i32 {
        if self.left == 0 {
            return 0;
        }
        self.left -= cycles;
        if self.left > 0 {
            return 0;
        }
        let period = self.period();
        if period == 0 {
            self.left = 0;
            return 1;
        }
        let over = -self.left;
        self.left = period - over % period;
        1 + over / period
    }
}

#[derive(Debug, Clone, Default)]
pub struct Midi {
    /// What the bytes that have gone out set on the other side.
    pub instrument: Instrument,
    /// The group that ports 4 to 7 are for.
    group: u8,
    in_reset: bool,
    vector: u8,
    interrupt_mode: u8,
    asked: u8,
    enabled: u8,
    clock_mode: u8,
    rate: u8,
    format: u8,
    sender: u8,
    waiting: VecDeque<u8>,
    urgent: VecDeque<u8>,
    /// The byte on the line, and the cycles until it is gone.
    sending: Option<u8>,
    send_left: i32,
    was_idle: bool,
    general: Timer,
    beat: Timer,
    click_from: u8,
    click: u8,
    click_rests: bool,
    /// Below 0 after its end.
    playback: i32,
    playback_step: u16,
    playback_rests: bool,
    recording: u8,
    recording_rests: bool,
    /// Counts of the two counters for each MIDI clock.
    parts: u8,
}

xnr_types::keep!(Midi {
    instrument,
    group,
    in_reset,
    vector,
    interrupt_mode,
    asked,
    enabled,
    clock_mode,
    rate,
    format,
    sender,
    waiting,
    urgent,
    sending,
    send_left,
    was_idle,
    general,
    beat,
    click_from,
    click,
    click_rests,
    playback,
    playback_step,
    playback_rests,
    recording,
    recording_rests,
    parts,
});

/// The number of the register, or `None` where the board has none.
fn port(address: u32) -> Option<u8> {
    let offset = address.wrapping_sub(0x00EA_FA00);
    (offset < 0x10 && offset & 1 != 0).then_some((offset >> 1) as u8)
}

impl Midi {
    /// The registers as after a reset. The other side does not hear of it.
    fn reset(&mut self) {
        *self = Self {
            instrument: std::mem::take(&mut self.instrument),
            ..Self::default()
        };
    }

    pub fn read(&mut self, address: u32) -> u8 {
        match port(address) {
            Some(0) => self.vector_now(),
            Some(2) => self.asked,
            Some(port) if port >= 4 => match (self.group, port) {
                (5, 4) => self.send_state(),
                (7, 4) => self.recording,
                // Nothing is received, and nothing is on the parallel port.
                _ => 0,
            },
            _ => 0,
        }
    }

    pub fn write(&mut self, address: u32, value: u8) {
        let Some(port) = port(address) else {
            return;
        };
        if port == 1 {
            if value & 0x80 != 0 {
                self.reset();
            }
            self.in_reset = value & 0x80 != 0;
            self.group = value & 0x0F;
            return;
        }
        if self.in_reset {
            return;
        }
        match (self.group, port) {
            (_, 3) => self.asked &= !value,
            (_, 0..=2) => {}
            (0, 4) => self.vector = value & 0xE0,
            (0, 5) => self.interrupt_mode = value & 0x0F,
            (0, 6) => self.enabled = value,
            (1, 4) => self.clock_mode = value,
            (1, 5) => self.tell(value),
            (4, 4) => self.rate = value,
            (4, 5) => self.format = value,
            (5, 5) => self.steer(value),
            (5, 6) => self.put(value),
            (6, 7) => {
                self.click_from = value & 0x7F;
                if value & 0x80 != 0 {
                    self.click = self.click_from;
                }
            }
            (7, 5) => {
                self.parts = value & 0x0F;
                if value & 0x10 != 0 {
                    self.playback = 0;
                }
                if value & 0x20 != 0 {
                    let step = i32::from(self.playback_step);
                    self.playback = (self.playback + step).min(0x7FFF);
                }
            }
            (7, 6) => self.playback_step = self.playback_step & 0x7F00 | u16::from(value),
            (7, 7) => {
                self.playback_step = self.playback_step & 0xFF | u16::from(value & 0x7F) << 8;
            }
            (8, 4) => self.general.set_low(value),
            (8, 5) => self.general.set_high(value),
            (8, 6) => self.beat.set_low(value),
            (8, 7) => self.beat.set_high(value),
            _ => {}
        }
    }

    fn send_state(&self) -> u8 {
        u8::from(self.waiting.is_empty()) << 7
            | u8::from(self.waiting.len() < DEPTH) << 6
            | u8::from(self.was_idle) << 2
            | u8::from(self.sending.is_some())
    }

    fn steer(&mut self, value: u8) {
        self.sender = value;
        if value & CLEAR != 0 {
            self.waiting.clear();
            self.urgent.clear();
        }
        if value & CLEAR_IDLE != 0 {
            self.was_idle = false;
        }
        self.begin_byte();
    }

    /// The chip has no place for a byte when it is full. It is lost.
    fn put(&mut self, byte: u8) {
        if self.waiting.len() < DEPTH {
            self.waiting.push_back(byte);
            self.begin_byte();
        }
    }

    fn put_urgent(&mut self, byte: u8) {
        if self.urgent.len() < URGENT_DEPTH {
            self.urgent.push_back(byte);
            self.begin_byte();
        }
    }

    /// The next byte goes to the line when that is free.
    fn begin_byte(&mut self) {
        if self.sending.is_some() || self.sender & SENDS == 0 {
            return;
        }
        self.sending = self.urgent.pop_front();
        if self.sending.is_none() {
            self.sending = self.waiting.pop_front();
            if self.sending.is_some() && self.waiting.is_empty() {
                self.asked |= SENT;
            }
        }
        if self.sending.is_some() {
            self.send_left += self.byte_cycles();
        }
    }

    /// 10 bits of 320 cycles in the setting for MIDI.
    fn byte_cycles(&self) -> i32 {
        let data = if self.format & 0x20 == 0 { 8 } else { 7 };
        let parity = match self.format & 0x18 {
            0x10 => 1,
            0x18 => 4,
            _ => 0,
        };
        let stop = if self.format & 0x02 == 0 { 1 } else { 2 };
        let bits = 1 + data + parity + stop;
        match self.rate >> 3 & 3 {
            0 => bits * 160,
            1 => bits * 320,
            // From a clock of 614.4 kHz: 10 MHz is 3,125 for each 192 of it.
            2 => bits * 32 * 3125 / 192,
            _ => ((bits * 3125) << (6 + (self.rate & 7))) / 192,
        }
    }

    /// A message to the parts of the chip.
    fn tell(&mut self, value: u8) {
        let message = value & 7;
        if message == 0 {
            // The clock is for all of them.
            self.put_urgent(CLOCK_MESSAGE);
            self.count_clock();
            return;
        }
        if message > 5 {
            return;
        }
        if value & 0x80 != 0 {
            self.put_urgent(CLOCK_MESSAGE + message);
        }
        if message == BEGIN {
            if value & 0x20 != 0 {
                self.click = self.click_from;
            }
            if value & 0x08 != 0 {
                self.recording = 0;
            }
        }
        for (part, rests) in [
            (0x20, &mut self.click_rests),
            (0x10, &mut self.playback_rests),
            (0x08, &mut self.recording_rests),
        ] {
            if value & part != 0 {
                match message {
                    BEGIN | GO_ON => *rests = false,
                    STOP => *rests = true,
                    _ => {}
                }
            }
        }
    }

    /// One MIDI clock for each counter.
    fn count_clock(&mut self) {
        if !self.click_rests && self.click != 0 {
            self.click -= 1;
            if self.click == 0 {
                self.click = self.click_from;
                if self.interrupt_mode & CLICK_IS_CLOCK == 0 {
                    self.asked |= CLICK;
                }
            }
        }
        if !self.playback_rests && self.parts != 0 {
            let before = self.playback;
            self.playback = (before - i32::from(self.parts)).max(-0x8000);
            if before >= 0 && self.playback < 0 {
                self.asked |= PLAYED;
            }
        }
        if !self.recording_rests {
            let (count, wrapped) = self.recording.overflowing_add(self.parts);
            self.recording = count;
            if wrapped {
                self.asked |= RECORDED;
            }
        }
    }

    /// Let time pass, about a line of the screen at once. A byte has gone out
    /// when it is returned.
    pub fn pass(&mut self, cycles: i32) -> Option<u8> {
        if self.in_reset || cycles <= 0 {
            return None;
        }
        if self.general.pass(cycles) != 0 {
            self.asked |= TIMER;
        }
        let beats = self.beat.pass(cycles);
        if self.clock_mode & CLOCK_SOURCE == CLOCK_SOURCE {
            for _ in 0..beats {
                if self.clock_mode & SEND_CLOCK != 0 {
                    self.put_urgent(CLOCK_MESSAGE);
                }
                self.count_clock();
            }
        }
        self.sending?;
        self.send_left = self.send_left.saturating_sub(cycles);
        if self.send_left > 0 {
            return None;
        }
        let gone = self.sending.take()?;
        self.instrument.take(gone);
        // The next byte began when this one ended.
        self.begin_byte();
        if self.sending.is_none() {
            self.send_left = 0;
            self.was_idle = true;
        }
        Some(gone)
    }

    /// The top bits are the program's. Below is the highest cause, or 8.
    fn vector_now(&self) -> u8 {
        let cause = (self.asked & self.enabled).checked_ilog2().unwrap_or(8);
        self.vector | (cause as u8) << 1
    }

    #[must_use]
    pub fn has_interrupt(&self) -> bool {
        self.asked & self.enabled != 0
    }

    /// The program clears the cause itself.
    pub fn acknowledge(&mut self) -> Option<u8> {
        self.has_interrupt().then(|| self.vector_now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BYTE: i32 = 3200;

    fn set(midi: &mut Midi, register: u8, value: u8) {
        let (group, port) = (register >> 4, u32::from(register & 15));
        midi.write(0x00EA_FA03, group);
        midi.write(0x00EA_FA01 + port * 2, value);
    }

    fn get(midi: &mut Midi, register: u8) -> u8 {
        let (group, port) = (register >> 4, u32::from(register & 15));
        midi.write(0x00EA_FA03, group);
        midi.read(0x00EA_FA01 + port * 2)
    }

    /// Set for MIDI, with the vectors of the board.
    fn ready() -> Midi {
        let mut midi = Midi::default();
        set(&mut midi, 0x04, 0x80);
        set(&mut midi, 0x44, 0x08);
        set(&mut midi, 0x55, 0x01);
        midi
    }

    fn sent(midi: &mut Midi, bytes: i32) -> Vec<u8> {
        (0..bytes).filter_map(|_| midi.pass(BYTE)).collect()
    }

    #[test]
    fn a_byte_is_on_the_line_for_ten_bits() {
        let mut midi = ready();
        assert_eq!(get(&mut midi, 0x54), 0xC0);
        set(&mut midi, 0x56, 0x90);
        assert_eq!(get(&mut midi, 0x54), 0xC1);
        assert_eq!(midi.pass(BYTE - 1), None);
        assert_eq!(midi.pass(1), Some(0x90));
        assert_eq!(get(&mut midi, 0x54), 0xC4);
        set(&mut midi, 0x55, 0x05);
        assert_eq!(get(&mut midi, 0x54), 0xC0);
        assert_eq!(midi.pass(BYTE), None);
    }

    #[test]
    fn bytes_follow_each_other_without_a_gap() {
        let mut midi = ready();
        for byte in 0..3 {
            set(&mut midi, 0x56, byte);
        }
        let times: Vec<_> = (1..=10_000)
            .filter_map(|time| midi.pass(1).map(|byte| (time, byte)))
            .collect();
        assert_eq!(times, [(3200, 0), (6400, 1), (9600, 2)]);
        // Lines of the screen do not end with a byte.
        for byte in 0..3 {
            set(&mut midi, 0x56, byte);
        }
        let lines: Vec<_> = (1..=40)
            .filter_map(|line| midi.pass(317).map(|_| line))
            .collect();
        assert_eq!(lines, [11, 21, 31]);
    }

    #[test]
    fn the_buffer_holds_16_and_loses_what_comes_after() {
        let mut midi = ready();
        for byte in 0..17 {
            assert_ne!(get(&mut midi, 0x54) & 0x40, 0);
            set(&mut midi, 0x56, byte);
        }
        assert_eq!(get(&mut midi, 0x54), 0x01);
        set(&mut midi, 0x56, 99);
        assert_eq!(sent(&mut midi, 20), (0..17).collect::<Vec<_>>());
        // Nothing leaves while the sender is off.
        set(&mut midi, 0x55, 0);
        set(&mut midi, 0x56, 1);
        assert_eq!(get(&mut midi, 0x54), 0x44);
        assert!(sent(&mut midi, 2).is_empty());
        set(&mut midi, 0x55, 0x80);
        assert_eq!(get(&mut midi, 0x54), 0xC4);
    }

    #[test]
    fn the_buffer_asks_when_it_becomes_empty() {
        let mut midi = ready();
        set(&mut midi, 0x06, SENT);
        assert!(!midi.has_interrupt());
        set(&mut midi, 0x56, 1);
        assert_eq!(midi.acknowledge(), Some(0x8C));
        assert_eq!(get(&mut midi, 0x00), 0x8C);
        set(&mut midi, 0x03, SENT);
        assert_eq!((midi.acknowledge(), get(&mut midi, 0x00)), (None, 0x90));
        set(&mut midi, 0x56, 2);
        assert!(!midi.has_interrupt());
        midi.pass(BYTE);
        assert!(midi.has_interrupt());
    }

    #[test]
    fn the_speed_of_the_line_can_be_set() {
        for (rate, format, cycles) in [
            (0x00, 0x00, 1600),
            (0x08, 0x12, 3840),
            (0x08, 0x38, 4160),
            (0x10, 0x00, 5208),
            (0x18, 0x00, 10416),
            (0x1F, 0x00, 1_333_333),
        ] {
            let mut midi = ready();
            set(&mut midi, 0x44, rate);
            set(&mut midi, 0x45, format);
            set(&mut midi, 0x56, 1);
            assert_eq!(midi.pass(cycles - 1), None, "{rate:02X} {format:02X}");
            assert_eq!(midi.pass(1), Some(1));
        }
    }

    #[test]
    fn the_general_timer_counts_8_microseconds() {
        let mut midi = ready();
        set(&mut midi, 0x06, TIMER);
        set(&mut midi, 0x84, 0xE8);
        set(&mut midi, 0x85, 0x03);
        midi.pass(1_000_000);
        assert!(!midi.has_interrupt());
        set(&mut midi, 0x85, 0x83);
        for _ in 0..2 {
            midi.pass(79_999);
            assert!(!midi.has_interrupt());
            midi.pass(1);
            assert_eq!(midi.acknowledge(), Some(0x8E));
            set(&mut midi, 0x03, TIMER);
        }
        // A new value without the top bit waits for the next beginning.
        set(&mut midi, 0x84, 0x01);
        set(&mut midi, 0x85, 0x00);
        midi.pass(80_000 - 1);
        assert!(!midi.has_interrupt());
        midi.pass(1 + 80 * 500 + 40);
        set(&mut midi, 0x03, 0xFF);
        midi.pass(39);
        assert!(!midi.has_interrupt());
        midi.pass(1);
        assert!(midi.has_interrupt());
        // 0 stops it.
        set(&mut midi, 0x84, 0);
        set(&mut midi, 0x85, 0x80);
        set(&mut midi, 0x03, 0xFF);
        midi.pass(1_000_000);
        assert!(!midi.has_interrupt());
    }

    #[test]
    fn the_clock_timer_drives_the_counters() {
        let mut midi = ready();
        set(&mut midi, 0x06, 0xFF);
        set(&mut midi, 0x86, 1);
        set(&mut midi, 0x87, 0x80);
        set(&mut midi, 0x67, 0x83);
        midi.pass(800);
        assert_eq!(midi.asked, 0);
        set(&mut midi, 0x14, 0x03);
        midi.pass(160);
        assert_eq!(midi.asked, 0);
        midi.pass(80);
        assert_eq!(midi.acknowledge(), Some(0x82));
        set(&mut midi, 0x03, CLICK);
        // As the clock of the input it does not come from here.
        set(&mut midi, 0x05, CLICK_IS_CLOCK);
        midi.pass(800);
        assert_eq!(midi.asked, 0);
        set(&mut midi, 0x05, 0);
        // Stop it, let it go on, and begin it.
        set(&mut midi, 0x15, 0x24);
        midi.pass(800);
        assert_eq!(midi.asked, 0);
        set(&mut midi, 0x15, 0x22);
        midi.pass(160);
        assert_eq!(midi.asked, 0);
        midi.pass(80);
        assert_eq!(midi.asked, CLICK);
    }

    #[test]
    fn the_two_long_counters_count_parts_of_a_clock() {
        let mut midi = ready();
        set(&mut midi, 0x06, 0xFF);
        set(&mut midi, 0x76, 9);
        set(&mut midi, 0x77, 0);
        set(&mut midi, 0x75, 0x35);
        // 9, 4 and then below 0.
        set(&mut midi, 0x15, 0);
        assert_eq!((midi.asked, get(&mut midi, 0x74)), (0, 5));
        set(&mut midi, 0x15, 0);
        assert_eq!(midi.acknowledge(), Some(0x84));
        set(&mut midi, 0x03, PLAYED);
        set(&mut midi, 0x15, 0);
        assert_eq!(midi.asked, 0);
        for _ in 0..48 {
            set(&mut midi, 0x15, 0);
        }
        assert_eq!((midi.asked, midi.recording), (0, 255));
        set(&mut midi, 0x15, 0);
        assert_eq!(midi.acknowledge(), Some(0x86));
        set(&mut midi, 0x15, 0x0A);
        assert_eq!(get(&mut midi, 0x74), 0);
    }

    #[test]
    fn a_real_time_message_goes_before_the_rest() {
        let mut midi = ready();
        for byte in [0x90, 0x40, 0x7F] {
            set(&mut midi, 0x56, byte);
        }
        set(&mut midi, 0x15, 0x82);
        assert_eq!(sent(&mut midi, 5), [0x90, 0xFA, 0x40, 0x7F]);
        // The clock by itself, when that is wanted.
        set(&mut midi, 0x86, 40);
        set(&mut midi, 0x87, 0x80);
        set(&mut midi, 0x14, 0x13);
        midi.pass(BYTE);
        assert_eq!(midi.pass(BYTE), Some(0xF8));
    }

    #[test]
    fn the_first_cause_is_the_highest() {
        let mut midi = ready();
        midi.asked = 0xFF;
        let vectors: Vec<_> = (0..8)
            .rev()
            .map(|bit| {
                set(&mut midi, 0x06, 0xFF);
                let vector = midi.acknowledge().unwrap();
                set(&mut midi, 0x03, 1 << bit);
                vector
            })
            .collect();
        assert_eq!(vectors, [0x8E, 0x8C, 0x8A, 0x88, 0x86, 0x84, 0x82, 0x80]);
        assert!(!midi.has_interrupt());
    }

    #[test]
    fn a_reset_clears_the_chip_and_holds_it() {
        let mut midi = ready();
        set(&mut midi, 0x56, 1);
        midi.write(0x00EA_FA03, 0x85);
        midi.write(0x00EA_FA0D, 1);
        assert_eq!(midi.pass(BYTE), None);
        midi.write(0x00EA_FA03, 0x05);
        assert_eq!(midi.read(0x00EA_FA09), 0xC0);
        assert_eq!(get(&mut midi, 0x00), 0x10);
    }

    #[test]
    fn other_places_have_nothing() {
        let mut midi = ready();
        for address in [0x00EA_FA00, 0x00EA_FA02, 0x00EA_FA11, 0x00EA_E001] {
            midi.write(address, 0xFF);
            assert_eq!(midi.read(address), 0);
        }
        assert_eq!(get(&mut midi, 0x34), 0);
    }

    #[test]
    fn no_value_stops_the_host() {
        let mut midi = Midi::default();
        let mut value = 1u32;
        for _ in 0..50_000 {
            value = value.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            midi.write(0x00EA_FA00 + (value >> 8 & 15), (value >> 20) as u8);
            midi.read(0x00EA_FA00 + (value >> 12 & 15));
            midi.pass((value >> 16) as i32);
        }
        for _ in 0..4 {
            set(&mut midi, 0x55, 1);
            set(&mut midi, 0x56, 1);
            midi.pass(i32::MAX);
        }
    }
}
