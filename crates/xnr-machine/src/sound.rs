//! The control side of the sound chips: the YM2151 at `$E90001`–`$E90003` and the
//! MSM6258 at `$E92001`–`$E92003`. What they sound like is made elsewhere, from
//! the changes that are written down here.
//!
//! Written from the manual of the YM2151, the data sheet of the MSM6258, "Inside
//! X68000" and the technical data book. What comes from where, and what they
//! leave open, is in `docs/device-sources.md`.

/// Something that is heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundChange {
    /// A register of the YM2151 and its value.
    Fm(u8, u8),
    /// Timer A of the YM2151 has ended.
    TimerA,
    /// Two samples for the MSM6258, the low half first.
    Samples(u8),
    /// The MSM6258 begins or stops to play.
    Playing(bool),
    /// Samples of the MSM6258 in a second.
    Rate(u32),
    /// Where the MSM6258 is not heard: the low two bits of port C.
    Silent(u8),
    /// A byte sent by MIDI.
    Midi(u8),
    /// A register of the YMF288 of the Mercury Unit, bit 8 for its second
    /// bank, and its value.
    Opn(u16, u8),
    /// Timer A of the YMF288 has ended, where it holds keys.
    OpnTimerA,
    /// What the PCM of the Mercury Unit puts out from now on, left and right.
    Pcm(i16, i16),
}

/// A change and its time, in cycles of 10 MHz since the machine began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundEvent {
    pub at: u64,
    pub change: SoundChange,
}

// Registers of the YM2151.
const KEYS: u8 = 0x08;
const TIMER_A_HIGH: u8 = 0x10;
const TIMER_A_LOW: u8 = 0x11;
const TIMER_B: u8 = 0x12;
const TIMER_CONTROL: u8 = 0x14;
const DEPTHS: u8 = 0x19;

/// In [`DEPTHS`]: the value is for the pitch, and not for the loudness.
const OF_PITCH: u8 = 0x80;
/// In [`KEYS`]: the four slots, and the channel.
const SLOTS: u8 = 0x78;
const CHANNEL: u8 = 0x07;
/// In [`TIMER_CONTROL`]: the bits that clear a flag. They do not last.
const CLEAR_FLAGS: u8 = 0x30;

/// Cycles of 10 MHz in 64 and in 1024 clocks of 4 MHz.
const TIMER_A_UNIT: i64 = 160;
const TIMER_B_UNIT: i64 = 2560;

/// Cycles until a timer ends, or `None` while it stands.
#[derive(Debug, Clone, Default)]
struct Timer {
    left: Option<i64>,
}

xnr_types::keep!(Timer { left });

impl Timer {
    fn load(&mut self, on: bool, period: i64) {
        self.left = on.then(|| self.left.unwrap_or(period));
    }

    /// Whether it ended. It goes on with `period`.
    fn pass(&mut self, cycles: i64, period: i64) -> bool {
        let Some(left) = &mut self.left else {
            return false;
        };
        *left -= cycles;
        let ended = *left <= 0;
        if ended {
            *left = period - -*left % period;
        }
        ended
    }
}

/// The YM2151 (OPM).
#[derive(Debug, Clone)]
pub struct Opm {
    selected: u8,
    registers: [u8; 256],
    /// Which of them the program has written.
    written: [bool; 256],
    /// The two values behind register `$19`: loudness and pitch.
    depths: [Option<u8>; 2],
    /// The slots that are held in each channel, as in register 8.
    held: [u8; 8],
    timers: [Timer; 2],
    /// Bit 0 for timer A and bit 1 for B.
    flags: u8,
}

xnr_types::keep!(Opm {
    selected,
    registers,
    written,
    depths,
    held,
    timers,
    flags
});

impl Default for Opm {
    fn default() -> Self {
        Self::new()
    }
}

impl Opm {
    pub fn new() -> Self {
        Self {
            selected: 0,
            registers: [0; 256],
            written: [false; 256],
            depths: [None; 2],
            held: [0; 8],
            timers: Default::default(),
            flags: 0,
        }
    }

    pub fn select(&mut self, reg: u8) {
        self.selected = reg;
    }

    /// Returns the register that was written.
    pub fn write(&mut self, val: u8) -> u8 {
        let register = self.selected;
        match register {
            KEYS => self.held[usize::from(val & CHANNEL)] = val & SLOTS,
            DEPTHS => self.depths[usize::from(val & OF_PITCH != 0)] = Some(val),
            _ => {
                let kept = if register == TIMER_CONTROL {
                    self.flags &= !(val >> 4 & 3);
                    val & !CLEAR_FLAGS
                } else {
                    val
                };
                self.registers[usize::from(register)] = kept;
                self.written[usize::from(register)] = true;
            }
        }
        if register == TIMER_CONTROL {
            let periods = self.periods();
            for (index, timer) in self.timers.iter_mut().enumerate() {
                timer.load(val >> index & 1 != 0, periods[index]);
            }
        }
        register
    }

    /// What brings another chip to the state of this one. The keys that are held
    /// come last, when their tone and pitch are there.
    pub fn changes(&self) -> impl Iterator<Item = SoundChange> + '_ {
        let registers = (0..=255).filter(|&register| self.written[usize::from(register)]);
        let registers = registers
            .map(|register| SoundChange::Fm(register, self.registers[usize::from(register)]));
        let depths = self.depths.iter().flatten();
        let depths = depths.map(|&value| SoundChange::Fm(DEPTHS, value));
        let held = (0..).zip(self.held).filter(|(_, slots)| *slots != 0);
        let held = held.map(|(channel, slots)| SoundChange::Fm(KEYS, slots | channel));
        registers.chain(depths).chain(held)
    }

    /// It is never busy: time goes on by whole lines, far longer than the 17
    /// microseconds a write takes.
    pub fn status(&self) -> u8 {
        self.flags
    }

    /// Whether the chip asks for an interrupt that it did not ask for before, and
    /// whether timer A has ended.
    pub fn pass(&mut self, cycles: i32) -> (bool, bool) {
        if cycles <= 0 {
            return (false, false);
        }
        let periods = self.periods();
        let asked = self.flags != 0;
        let allowed = self.registers[usize::from(TIMER_CONTROL)] >> 2 & 3;
        let mut ended = 0;
        for (index, timer) in self.timers.iter_mut().enumerate() {
            ended |= u8::from(timer.pass(cycles.into(), periods[index])) << index;
        }
        self.flags |= ended & allowed;
        (!asked && self.flags != 0, ended & 1 != 0)
    }

    fn periods(&self) -> [i64; 2] {
        let value = |register: u8| i64::from(self.registers[usize::from(register)]);
        let a = value(TIMER_A_HIGH) << 2 | value(TIMER_A_LOW) & 3;
        [
            (1024 - a) * TIMER_A_UNIT,
            (256 - value(TIMER_B)) * TIMER_B_UNIT,
        ]
    }
}

// Commands of the MSM6258.
const STOP: u8 = 1;
const PLAY: u8 = 2;
const RECORD: u8 = 4;
/// The status: it does not play, and a bit that is always 1.
const NOT_PLAYING: u8 = 0x80;
const ALWAYS: u8 = 0x40;

/// The MSM6258 (ADPCM).
#[derive(Debug, Clone)]
pub struct Adpcm {
    playing: bool,
    recording: bool,
    /// Its clock is 4 MHz, and not 8.
    slow: bool,
    /// Bits 2 and 3 of port C, as 0 to 3.
    rate: u8,
    /// Cycles until the next sample. This goes on while the chip stands.
    left: i32,
    /// The next sample is the second one of a byte.
    second: bool,
}

xnr_types::keep!(Adpcm {
    playing,
    recording,
    slow,
    rate,
    left,
    second
});

impl Default for Adpcm {
    fn default() -> Self {
        let mut chip = Self {
            playing: false,
            recording: false,
            slow: false,
            rate: 0,
            left: 0,
            second: false,
        };
        chip.left = chip.period();
        chip
    }
}

impl Adpcm {
    pub fn changes(&self) -> [SoundChange; 2] {
        [self.speed(), SoundChange::Playing(self.playing)]
    }

    /// Samples in a second, without what is behind the point.
    pub fn speed(&self) -> SoundChange {
        let clock = if self.slow { 4_000_000 } else { 8_000_000 };
        SoundChange::Rate(clock / self.divider())
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn status(&self) -> u8 {
        if self.playing {
            ALWAYS
        } else {
            NOT_PLAYING | ALWAYS
        }
    }

    /// `$E92001`.
    pub fn command(&mut self, value: u8) {
        if value & STOP != 0 {
            self.playing = false;
            self.recording = false;
        } else if value & (PLAY | RECORD) != 0 && !self.playing && !self.recording {
            self.playing = value & PLAY != 0;
            self.recording = !self.playing;
            self.second = false;
        }
    }

    /// The clock is 4 MHz, by bit 7 of register `$1B` of the YM2151.
    pub fn set_slow(&mut self, slow: bool) {
        self.slow = slow;
        self.left = self.left.min(self.period());
    }

    /// Bits 2 and 3 of port C divide the clock.
    pub fn set_port(&mut self, port_c: u8) {
        self.rate = port_c >> 2 & 3;
        self.left = self.left.min(self.period());
    }

    /// How many bytes the chip asks for. It asks only while it plays or records.
    pub fn pass(&mut self, cycles: i32) -> u32 {
        if cycles < self.left {
            self.left -= cycles.max(0);
            return 0;
        }
        let period = self.period();
        let past = cycles - self.left;
        self.left = period - past % period;
        if !self.playing && !self.recording {
            return 0;
        }
        let samples = (past / period) as u32 + 1;
        let bytes = (samples + u32::from(!self.second)) / 2;
        self.second ^= !samples.is_multiple_of(2);
        bytes
    }

    fn divider(&self) -> u32 {
        match self.rate {
            0 => 1024,
            2 => 512,
            // The data sheet forbids 3. "Inside X68000" found it to be as 1.
            _ => 768,
        }
    }

    /// Cycles of 10 MHz in a sample. All of them are whole.
    fn period(&self) -> i32 {
        let clocks = self.divider() as i32;
        if self.slow {
            clocks * 5 / 2
        } else {
            clocks * 5 / 4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(opm: &mut Opm, register: u8, value: u8) {
        opm.select(register);
        assert_eq!(opm.write(value), register);
    }

    /// Cycles until timer A ends or an interrupt is asked for, seen one by one.
    fn wait(opm: &mut Opm) -> (i32, (bool, bool)) {
        for cycles in 1..=700_000 {
            let seen = opm.pass(1);
            if seen != (false, false) {
                return (cycles, seen);
            }
        }
        panic!("nothing ended");
    }

    #[test]
    fn timer_a_counts_64_clocks_of_4_mhz() {
        for (high, low, cycles) in [(0xFF, 3, 160), (0xFF, 0, 640), (0, 0, 163_840)] {
            let mut opm = Opm::new();
            set(&mut opm, 0x10, high);
            // Only two bits of register 11 count.
            set(&mut opm, 0x11, low | 0xFC);
            set(&mut opm, 0x14, 0x05);
            assert_eq!(wait(&mut opm), (cycles, (true, true)));
            assert_eq!(opm.status(), 1);
            // It goes on by itself. The line is still low.
            assert_eq!(wait(&mut opm), (cycles, (false, true)));
        }
    }

    #[test]
    fn timer_b_counts_1024_clocks_of_4_mhz() {
        for (value, cycles) in [(0xFF, 2_560), (0xFE, 5_120), (0, 655_360)] {
            let mut opm = Opm::new();
            set(&mut opm, 0x12, value);
            set(&mut opm, 0x14, 0x0A);
            assert_eq!(wait(&mut opm), (cycles, (true, false)));
            assert_eq!(opm.status(), 2);
        }
    }

    #[test]
    fn long_steps_end_a_timer_as_short_ones_do() {
        let mut opm = Opm::new();
        set(&mut opm, 0x10, 0xFF);
        set(&mut opm, 0x14, 0x01);
        // 640 cycles each: 1,000 end one and leave 280 to go.
        assert_eq!(opm.pass(1_000), (false, true));
        assert_eq!(opm.pass(279), (false, false));
        assert_eq!(opm.pass(1), (false, true));
        assert_eq!(opm.pass(1_280), (false, true));
        assert_eq!(opm.pass(639), (false, false));
        assert_eq!(opm.pass(1), (false, true));
    }

    #[test]
    fn a_flag_needs_its_permission_and_stays_until_it_is_cleared() {
        let mut opm = Opm::new();
        set(&mut opm, 0x10, 0xFF);
        set(&mut opm, 0x14, 0x01);
        assert_eq!(opm.pass(640), (false, true));
        assert_eq!(opm.status(), 0);
        set(&mut opm, 0x14, 0x05);
        assert_eq!(opm.pass(640), (true, true));
        // Without the permission it stays. The bit for B does not clear it.
        set(&mut opm, 0x14, 0x21);
        assert_eq!(opm.status(), 1);
        set(&mut opm, 0x14, 0x15);
        assert_eq!(opm.status(), 0);
        assert_eq!(opm.pass(640), (true, true));
    }

    #[test]
    fn a_line_that_is_low_already_asks_no_more() {
        let mut opm = Opm::new();
        set(&mut opm, 0x10, 0xFF);
        set(&mut opm, 0x12, 0xFF);
        set(&mut opm, 0x14, 0x0F);
        assert_eq!(opm.pass(640), (true, true));
        assert_eq!(opm.pass(1_920), (false, true));
        assert_eq!(opm.status(), 3);
        // One is cleared, and the other holds the line.
        set(&mut opm, 0x14, 0x1F);
        assert_eq!(opm.pass(640), (false, true));
        set(&mut opm, 0x14, 0x3F);
        assert_eq!(opm.pass(640), (true, true));
    }

    #[test]
    fn a_timer_begins_when_its_bit_becomes_1_and_stops_with_0() {
        let mut opm = Opm::new();
        set(&mut opm, 0x10, 0xFF);
        set(&mut opm, 0x14, 0x01);
        opm.pass(600);
        // Written again, it goes on. A new time waits for the next round.
        set(&mut opm, 0x14, 0x01);
        set(&mut opm, 0x10, 0xFE);
        assert_eq!(wait(&mut opm).0, 40);
        assert_eq!(wait(&mut opm).0, 1_280);
        opm.pass(600);
        set(&mut opm, 0x14, 0x00);
        assert_eq!(opm.pass(i32::MAX), (false, false));
        set(&mut opm, 0x14, 0x01);
        assert_eq!(wait(&mut opm).0, 1_280);
    }

    #[test]
    fn another_chip_gets_both_depths_and_only_what_was_written() {
        let mut opm = Opm::new();
        assert_eq!(opm.changes().count(), 0);
        for (register, value) in [(0x40, 5), (0x19, 0x92), (0x19, 0x12), (0x14, 0x3A)] {
            set(&mut opm, register, value);
        }
        // Clearing a flag is over when it is done.
        let expected = [(0x14, 0x0A), (0x40, 5), (0x19, 0x12), (0x19, 0x92)];
        let expected = expected.map(|(register, value)| SoundChange::Fm(register, value));
        assert_eq!(opm.changes().collect::<Vec<_>>(), expected);
    }

    #[test]
    fn keys_that_are_held_come_last() {
        let mut opm = Opm::new();
        // Channel 1 is let go, and 5 keeps two of its slots.
        for value in [0x79, 0x7D, 0x01, 0x2D, 0x7A] {
            set(&mut opm, 0x08, value);
        }
        set(&mut opm, 0xFF, 0x0F);
        let expected = [(0xFF, 0x0F), (0x08, 0x7A), (0x08, 0x2D)];
        let expected = expected.map(|(register, value)| SoundChange::Fm(register, value));
        assert_eq!(opm.changes().collect::<Vec<_>>(), expected);
    }

    #[test]
    fn port_c_and_the_clock_set_the_speed() {
        for (port_c, fast, slow) in [
            (0x00, 7_812, 3_906),
            (0x04, 10_416, 5_208),
            (0x08, 15_625, 7_812),
            (0x0C, 10_416, 5_208),
        ] {
            let mut adpcm = Adpcm::default();
            adpcm.set_port(port_c | 0xF3);
            assert_eq!(adpcm.speed(), SoundChange::Rate(fast));
            adpcm.set_slow(true);
            assert_eq!(adpcm.speed(), SoundChange::Rate(slow));
            assert_eq!(adpcm.period(), 10_000_000 / slow as i32);
        }
    }

    #[test]
    fn a_byte_is_asked_for_every_second_sample() {
        let mut adpcm = Adpcm::default();
        adpcm.set_port(0x08);
        adpcm.command(PLAY);
        let mut asked = Vec::new();
        for cycle in 1..=5_000 {
            if adpcm.pass(1) != 0 {
                asked.push(cycle);
            }
        }
        assert_eq!(asked, [640, 1_920, 3_200, 4_480]);
        // The same in a second, however it is cut.
        for step in [1, 7, 317, 640, 1_000, 10_000_000] {
            let mut adpcm = Adpcm::default();
            adpcm.set_port(0x08);
            adpcm.command(PLAY);
            let whole: u32 = (0..10_000_000 / step).map(|_| adpcm.pass(step)).sum();
            let rest = adpcm.pass(10_000_000 % step);
            assert_eq!(whole + rest, 7_813, "{step}");
        }
    }

    #[test]
    fn a_chip_that_stands_asks_for_nothing() {
        let mut adpcm = Adpcm::default();
        assert_eq!(adpcm.pass(1_000_000), 0);
        adpcm.command(RECORD);
        assert!(!adpcm.is_playing());
        assert_ne!(adpcm.pass(1_000_000), 0);
        adpcm.command(PLAY | STOP);
        assert_eq!(adpcm.pass(1_000_000), 0);
    }

    #[test]
    fn the_status_says_whether_it_plays() {
        let mut adpcm = Adpcm::default();
        assert_eq!(adpcm.status(), 0xC0);
        adpcm.command(PLAY);
        assert_eq!(adpcm.status(), 0x40);
        adpcm.command(0);
        adpcm.command(RECORD);
        assert_eq!(adpcm.status(), 0x40);
        adpcm.command(STOP);
        assert_eq!(adpcm.status(), 0xC0);
        adpcm.command(RECORD);
        assert_eq!(adpcm.status(), 0xC0);
    }

    #[test]
    fn no_value_is_too_much() {
        let mut opm = Opm::new();
        let mut adpcm = Adpcm::default();
        for register in 0..=255 {
            for value in 0..=255 {
                set(&mut opm, register, value);
            }
        }
        set(&mut opm, 0x14, 0x0F);
        adpcm.command(PLAY);
        for cycles in [i32::MIN, -1, 0, 1, i32::MAX, i32::MAX] {
            opm.pass(cycles);
            adpcm.pass(cycles);
            adpcm.set_port(cycles as u8);
            adpcm.set_slow(cycles > 0);
        }
        assert!(opm.changes().count() > 200);
    }
}
