//! Ricoh RP5C15 clock (`$E8A000`–`$E8BFFF`).
//!
//! Written from the data sheet of the RP/RF/RJ5C15 and "Inside X68000". What
//! comes from where, and what they leave open, is in `docs/device-sources.md`.

use crate::RTC_EPOCH;

/// The CPU clock, 10 MHz.
const CYCLES_PER_SECOND: u32 = 10_000_000;

// Registers of bank 0. Each pair is the low digit and then the high one.
const SECONDS: usize = 0x0;
const MINUTES: usize = 0x2;
const HOURS: usize = 0x4;
const WEEKDAY: usize = 0x6;
const DAYS: usize = 0x7;
const MONTHS: usize = 0x9;
const YEARS: usize = 0xB;

// Registers of bank 1.
const ADJUST: usize = 0x1;
const ALARM: std::ops::RangeInclusive<usize> = 0x2..=0x8;
const WHOLE_DAY: usize = 0xA;
const LEAP: usize = 0xB;

// Registers of both banks.
const MODE: usize = 0xD;
const RESET: usize = 0xF;

const MODE_BANK: u8 = 1;
const MODE_RUN: u8 = 8;
/// In a 12-hour day, bit 1 of the high digit of the hour.
const AFTERNOON: u8 = 2;

/// The bits that each register has. The others read 0.
const BITS: [[u8; 13]; 2] = [
    [15, 7, 15, 7, 15, 3, 7, 15, 3, 15, 1, 15, 15],
    [7, 1, 15, 7, 15, 3, 7, 15, 3, 0, 1, 3, 0],
];
const MODE_BITS: u8 = 0xD;

#[derive(Debug, Clone)]
pub struct Rtc {
    /// The digits as they were written, in the calendar or not.
    banks: [[u8; 13]; 2],
    mode: u8,
    /// Cycles since the last second.
    fraction: u32,
}

xnr_types::keep!(Rtc {
    banks,
    mode,
    fraction,
});

impl Default for Rtc {
    fn default() -> Self {
        Self::at_epoch()
    }
}

impl Rtc {
    /// Running, in 24-hour days, at [`RTC_EPOCH`].
    pub fn at_epoch() -> Self {
        let mut rtc = Self {
            banks: [[0; 13]; 2],
            mode: MODE_RUN,
            fraction: 0,
        };
        let seconds = RTC_EPOCH % 86_400;
        let (year, month, day) = date_of(RTC_EPOCH / 86_400);
        rtc.set_pair(SECONDS, (seconds % 60) as u8);
        rtc.set_pair(MINUTES, (seconds / 60 % 60) as u8);
        rtc.set_pair(HOURS, (seconds / 3_600) as u8);
        // 1970-01-01 was a Thursday, and 0 is Sunday.
        rtc.banks[0][WEEKDAY] = ((RTC_EPOCH / 86_400 + 4) % 7) as u8;
        rtc.set_pair(DAYS, day);
        rtc.set_pair(MONTHS, month);
        rtc.set_pair(YEARS, ((year - 1980) % 100) as u8);
        rtc.banks[1][WHOLE_DAY] = 1;
        rtc.banks[1][LEAP] = (year % 4) as u8;
        rtc
    }

    pub fn advance(&mut self, cycles: i32) {
        if self.mode & MODE_RUN == 0 {
            return;
        }
        let Ok(cycles) = u32::try_from(cycles) else {
            return;
        };
        // Less than a second and at most 2^31 cycles fit in 32 bits.
        self.fraction += cycles;
        while self.fraction >= CYCLES_PER_SECOND {
            self.fraction -= CYCLES_PER_SECOND;
            self.next_second();
        }
    }

    pub fn read(&self, address: u32) -> u8 {
        match register(address) {
            // The minute has already changed when this could be read.
            Some(ADJUST) if self.bank() == 1 => 0,
            Some(MODE) => self.mode,
            Some(at) if at < MODE => self.banks[self.bank()][at],
            // The test and reset registers can only be written.
            _ => 0,
        }
    }

    pub fn write(&mut self, address: u32, value: u8) {
        let bank = self.bank();
        match register(address) {
            Some(ADJUST) if bank == 1 => {
                if value & 1 != 0 {
                    self.adjust();
                }
            }
            Some(MODE) => self.mode = value & MODE_BITS,
            Some(RESET) => {
                if value & 2 != 0 {
                    self.fraction = 0;
                }
                if value & 1 != 0 {
                    self.banks[1][ALARM].fill(0);
                }
            }
            Some(at) if at < MODE => self.banks[bank][at] = value & BITS[bank][at],
            _ => {}
        }
    }

    fn bank(&self) -> usize {
        usize::from(self.mode & MODE_BANK)
    }

    fn pair(&self, at: usize) -> u8 {
        self.banks[0][at + 1] * 10 + self.banks[0][at]
    }

    fn set_pair(&mut self, at: usize, value: u8) {
        self.banks[0][at] = value % 10;
        self.banks[0][at + 1] = value / 10;
    }

    /// Goes from `last` to `first`, and tells whether it did.
    fn step(&mut self, at: usize, first: u8, last: u8) -> bool {
        let value = self.pair(at);
        let over = value >= last;
        self.set_pair(at, if over { first } else { value + 1 });
        over
    }

    /// To the nearest minute.
    fn adjust(&mut self) {
        let up = self.pair(SECONDS) >= 30;
        self.fraction = 0;
        self.set_pair(SECONDS, 0);
        if up {
            self.next_minute();
        }
    }

    fn next_second(&mut self) {
        if self.step(SECONDS, 0, 59) {
            self.next_minute();
        }
    }

    fn next_minute(&mut self) {
        if self.step(MINUTES, 0, 59) && self.next_hour() {
            self.next_day();
        }
    }

    /// Tells whether a day is over.
    fn next_hour(&mut self) -> bool {
        if self.banks[1][WHOLE_DAY] != 0 {
            return self.step(HOURS, 0, 23);
        }
        let half = self.banks[0][HOURS + 1] & AFTERNOON;
        self.banks[0][HOURS + 1] &= !AFTERNOON;
        let before = self.pair(HOURS);
        self.set_pair(HOURS, if before >= 12 { 1 } else { before + 1 });
        let turned = before == 11;
        let half = if turned { half ^ AFTERNOON } else { half };
        self.banks[0][HOURS + 1] |= half;
        turned && half == 0
    }

    fn next_day(&mut self) {
        let weekday = &mut self.banks[0][WEEKDAY];
        *weekday = if *weekday >= 6 { 0 } else { *weekday + 1 };
        let last = days_in(self.pair(MONTHS), self.banks[1][LEAP] == 0);
        if self.step(DAYS, 1, last) && self.step(MONTHS, 1, 12) {
            self.step(YEARS, 0, 99);
            self.banks[1][LEAP] = (self.banks[1][LEAP] + 1) & 3;
        }
    }
}

/// The registers are at the odd addresses, and repeat after 32 bytes.
fn register(address: u32) -> Option<usize> {
    (address & 1 != 0).then_some((address >> 1 & 0xF) as usize)
}

/// A month that is not in the calendar has 31 days.
fn days_in(month: u8, leap: bool) -> u8 {
    match month {
        2 => 28 + u8::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The year, month and day that is so many days after 1970-01-01.
fn date_of(mut days: i64) -> (i64, u8, u8) {
    let mut year = 1970;
    loop {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        for month in 1..=12 {
            let length = i64::from(days_in(month, leap));
            if days < length {
                return (year, month, days as u8 + 1);
            }
            days -= length;
        }
        year += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xnr_types::keep::{Keep, Source};

    const SECOND: i32 = CYCLES_PER_SECOND as i32;

    fn at(register: usize) -> u32 {
        0x00E8_A001 + register as u32 * 2
    }

    fn bank(rtc: &mut Rtc, bank: u8) {
        let mode = rtc.read(at(MODE));
        rtc.write(at(MODE), mode & !MODE_BANK | bank);
    }

    fn set(rtc: &mut Rtc, first: usize, value: u8) {
        rtc.write(at(first), value % 10);
        rtc.write(at(first + 1), value / 10);
    }

    fn get(rtc: &Rtc, first: usize) -> u8 {
        rtc.read(at(first + 1)) * 10 + rtc.read(at(first))
    }

    fn date(rtc: &Rtc) -> [u8; 3] {
        [YEARS, MONTHS, DAYS].map(|first| get(rtc, first))
    }

    fn time(rtc: &Rtc) -> [u8; 3] {
        [HOURS, MINUTES, SECONDS].map(|first| get(rtc, first))
    }

    fn at_time(date: [u8; 3], leap: u8, time: [u8; 3]) -> Rtc {
        let mut rtc = Rtc::at_epoch();
        for (first, value) in [YEARS, MONTHS, DAYS].into_iter().zip(date) {
            set(&mut rtc, first, value);
        }
        for (first, value) in [HOURS, MINUTES, SECONDS].into_iter().zip(time) {
            set(&mut rtc, first, value);
        }
        bank(&mut rtc, 1);
        rtc.write(at(LEAP), leap);
        bank(&mut rtc, 0);
        rtc
    }

    #[test]
    fn starts_on_the_first_of_2026_and_runs() {
        let mut rtc = Rtc::default();
        assert_eq!(date(&rtc), [46, 1, 1]);
        assert_eq!(time(&rtc), [0, 0, 0]);
        assert_eq!(rtc.read(at(WEEKDAY)), 4);
        assert_eq!(rtc.read(at(MODE)), 8);
        bank(&mut rtc, 1);
        assert_eq!(rtc.read(at(WHOLE_DAY)), 1);
        assert_eq!(rtc.read(at(LEAP)), 2);
    }

    #[test]
    fn counts_whole_seconds_only() {
        let mut rtc = Rtc::at_epoch();
        rtc.advance(SECOND - 1);
        rtc.advance(0);
        rtc.advance(-5);
        rtc.advance(i32::MIN);
        assert_eq!(time(&rtc), [0, 0, 0]);
        rtc.advance(1);
        assert_eq!(time(&rtc), [0, 0, 1]);
        rtc.advance(i32::MAX);
        assert_eq!(time(&rtc), [0, 3, 35]);
    }

    #[test]
    fn carries_from_the_second_to_the_year() {
        let mut rtc = at_time([99, 12, 31], 3, [23, 59, 59]);
        rtc.write(at(WEEKDAY), 6);
        rtc.advance(SECOND);
        assert_eq!(date(&rtc), [0, 1, 1]);
        assert_eq!(time(&rtc), [0, 0, 0]);
        assert_eq!(rtc.read(at(WEEKDAY)), 0);
        bank(&mut rtc, 1);
        assert_eq!(rtc.read(at(LEAP)), 0);
    }

    #[test]
    fn months_have_their_lengths() {
        for (month, last) in [(1, 31), (4, 30), (6, 30), (9, 30), (11, 30), (8, 31)] {
            let mut rtc = at_time([46, month, last - 1], 2, [23, 59, 59]);
            rtc.advance(SECOND);
            assert_eq!(date(&rtc), [46, month, last]);
            rtc.advance(SECOND);
            assert_eq!(time(&rtc), [0, 0, 1]);
            set(&mut rtc, HOURS, 23);
            set(&mut rtc, MINUTES, 59);
            set(&mut rtc, SECONDS, 59);
            rtc.advance(SECOND);
            assert_eq!(date(&rtc), [46, month + 1, 1]);
        }
    }

    #[test]
    fn only_the_leap_counter_makes_a_leap_year() {
        // Year 44 is 2024, but the chip looks at the counter alone.
        for (leap, after) in [(0, [44, 2, 29]), (1, [44, 3, 1]), (3, [44, 3, 1])] {
            let mut rtc = at_time([44, 2, 28], leap, [23, 59, 59]);
            rtc.advance(SECOND);
            assert_eq!(date(&rtc), after);
        }
        let mut rtc = at_time([44, 2, 29], 0, [23, 59, 59]);
        rtc.advance(SECOND);
        assert_eq!(date(&rtc), [44, 3, 1]);
    }

    #[test]
    fn a_day_of_two_halves() {
        let hours = |rtc: &Rtc| (rtc.read(at(HOURS + 1)), rtc.read(at(HOURS)));
        let mut rtc = at_time([46, 5, 5], 2, [11, 59, 59]);
        bank(&mut rtc, 1);
        rtc.write(at(WHOLE_DAY), 0);
        bank(&mut rtc, 0);
        rtc.advance(SECOND);
        assert_eq!(hours(&rtc), (1 | AFTERNOON, 2));
        assert_eq!(date(&rtc), [46, 5, 5]);
        for (hour, digits) in [(1, (AFTERNOON, 1)), (9, (AFTERNOON, 9))] {
            while get(&rtc, HOURS) % 20 != hour {
                set(&mut rtc, MINUTES, 59);
                set(&mut rtc, SECONDS, 59);
                rtc.advance(SECOND);
            }
            assert_eq!(hours(&rtc), digits);
        }
        for expected in [(3, 0), (3, 1), (1, 2), (0, 1)] {
            set(&mut rtc, MINUTES, 59);
            set(&mut rtc, SECONDS, 59);
            rtc.advance(SECOND);
            assert_eq!(hours(&rtc), expected);
        }
        assert_eq!(date(&rtc), [46, 5, 6]);
    }

    #[test]
    fn stops_and_goes_on() {
        let mut rtc = Rtc::at_epoch();
        rtc.advance(SECOND / 2);
        rtc.write(at(MODE), 0);
        rtc.advance(SECOND * 5);
        assert_eq!(time(&rtc), [0, 0, 0]);
        rtc.write(at(MODE), MODE_RUN);
        rtc.advance(SECOND / 2);
        assert_eq!(time(&rtc), [0, 0, 1]);
    }

    #[test]
    fn the_alarm_is_another_bank() {
        let mut rtc = Rtc::at_epoch();
        bank(&mut rtc, 1);
        for register in ALARM {
            rtc.write(at(register), 0xFF);
        }
        let alarm = ALARM.map(|register| rtc.read(at(register)));
        assert_eq!(alarm.collect::<Vec<_>>(), [15, 7, 15, 3, 7, 15, 3]);
        rtc.write(at(0), 0xF);
        assert_eq!(rtc.read(at(0)), 7);
        for unused in [0x9, 0xC] {
            rtc.write(at(unused), 0xF);
            assert_eq!(rtc.read(at(unused)), 0);
        }
        bank(&mut rtc, 0);
        assert_eq!(date(&rtc), [46, 1, 1]);
        assert_eq!(time(&rtc), [0, 0, 0]);
        rtc.write(at(RESET), 1);
        bank(&mut rtc, 1);
        assert!(ALARM
            .into_iter()
            .all(|register| rtc.read(at(register)) == 0));
        assert_eq!(rtc.read(at(0)), 7);
    }

    #[test]
    fn adjusts_to_the_nearest_minute() {
        for (second, minute) in [(29, 10), (30, 11), (59, 11)] {
            let mut rtc = at_time([46, 1, 1], 2, [7, 10, second]);
            rtc.advance(SECOND - 1);
            bank(&mut rtc, 1);
            rtc.write(at(ADJUST), 1);
            assert_eq!(rtc.read(at(ADJUST)), 0);
            bank(&mut rtc, 0);
            rtc.advance(1);
            assert_eq!(time(&rtc), [7, minute, 0]);
        }
    }

    #[test]
    fn a_reset_starts_the_second_again() {
        let mut rtc = Rtc::at_epoch();
        rtc.advance(SECOND - 1);
        rtc.write(at(RESET), 2);
        rtc.advance(SECOND - 1);
        assert_eq!(time(&rtc), [0, 0, 0]);
        rtc.advance(1);
        assert_eq!(time(&rtc), [0, 0, 1]);
    }

    #[test]
    fn any_order_of_writes_gives_the_same_date() {
        let dates = [
            [44, 2, 29],
            [46, 12, 31],
            [19, 9, 30],
            [99, 12, 31],
            [0, 1, 1],
        ];
        for wanted in dates {
            let digits = [YEARS, MONTHS, DAYS]
                .into_iter()
                .zip(wanted)
                .flat_map(|(first, value)| [(first, value % 10), (first + 1, value / 10)])
                .collect::<Vec<_>>();
            for start in 0..digits.len() {
                for step in [1, 5] {
                    let mut rtc = at_time([99, 12, 31], 3, [12, 34, 56]);
                    rtc.write(at(WEEKDAY), 3);
                    for index in 0..digits.len() {
                        let (register, digit) = digits[(start + index * step) % digits.len()];
                        rtc.write(at(register), digit);
                    }
                    assert_eq!(date(&rtc), wanted);
                    assert_eq!(rtc.read(at(WEEKDAY)), 3);
                    assert_eq!(time(&rtc), [12, 34, 56]);
                    set(&mut rtc, HOURS, 1);
                    assert_eq!(date(&rtc), wanted);
                }
            }
        }
    }

    #[test]
    fn registers_repeat_at_odd_addresses() {
        let mut rtc = Rtc::at_epoch();
        rtc.write(0x01, 7);
        assert_eq!(rtc.read(0x00E8_A021), 7);
        assert_eq!(rtc.read(0x00E8_BFE1), 7);
        rtc.write(0x00E8_A000, 3);
        assert_eq!(rtc.read(0x00E8_A000), 0);
        assert_eq!(rtc.read(0x01), 7);
        for register in [0xE, RESET] {
            rtc.write(at(register), 0);
            assert_eq!(rtc.read(at(register)), 0);
        }
    }

    #[test]
    fn digits_outside_the_calendar_do_not_stop_it() {
        let mut rtc = at_time([0, 0, 0], 0, [0, 0, 0]);
        for register in 0..13 {
            rtc.write(at(register), 0xF);
        }
        rtc.advance(SECOND);
        assert_eq!(time(&rtc), [0, 0, 0]);
        assert_eq!(date(&rtc), [0, 1, 1]);
        assert_eq!(rtc.read(at(WEEKDAY)), 0);
    }

    #[test]
    fn a_kept_clock_goes_on() {
        let mut rtc = at_time([44, 2, 28], 0, [23, 59, 59]);
        rtc.advance(SECOND - 1);
        let mut bytes = Vec::new();
        rtc.store(&mut bytes);
        let mut back: Rtc = Source(&bytes).read().unwrap();
        back.advance(1);
        assert_eq!(date(&back), [44, 2, 29]);
        assert_eq!(back.shape(), rtc.shape());
    }
}
