//! Date and time for M3: IOCS `$50`–`$5C` and `$7F`.
//!
//! The date is in the clock chip and the running time in the guest's IOCS
//! work, where the timer interrupt counts it.

use xnr_machine::{BusError, RamBus, RTC_BASE};
use xnr_types::GuestAddr;

use crate::layout::{read_u16, read_u32, write_u16, write_u32, AccessError, Field, Layout};

const WORK: GuestAddr = GuestAddr(0);

const REFUSED: u32 = 0xFFFF_FFFF;

/// The chip counts years from here, and the calls take 100 of them.
const FIRST_YEAR: u32 = 1980;
const LAST_YEAR: u32 = 2079;

const MINUTES_IN_DAY: u32 = 1440;

/// Timer ticks in a minute. One tick is 10 ms.
const TICKS_IN_MINUTE: u16 = 6000;

/// `_ONTIME` starts again after this many minutes: 65536 days.
const LAST_MINUTE: u32 = 65_536 * MINUTES_IN_DAY;

// Clock chip registers. Bank 1 has the rules, bank 0 the digits.
const SECONDS: u32 = 0x01;
const WEEKDAY: u32 = 0x0D;
const DAYS: u32 = 0x0F;
const HOURS_24: u32 = 0x15;
const LEAP: u32 = 0x17;
const MODE: u32 = 0x1B;
const MODE_BANK_1: u8 = 1;
const MODE_RUN: u8 = 8;

type Step<T = ()> = Result<T, AccessError>;

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

fn chip(bus: &mut RamBus, register: u32) -> Step<u8> {
    reached(bus.read_byte(GuestAddr(RTC_BASE + register)))
}

fn set_chip(bus: &mut RamBus, register: u32, value: u8) -> Step {
    reached(bus.write_byte(GuestAddr(RTC_BASE + register), value))
}

fn choose_bank(bus: &mut RamBus, bank: u8) -> Step {
    let mode = chip(bus, MODE)? & !MODE_BANK_1;
    set_chip(bus, MODE, mode | bank)
}

/// The alarm stands in the SRAM: how many minutes less one the machine stays
/// on, what it does then, when, and whether it is off.
const ALARM_MINUTES: u32 = 0x00ED_0014;
const ALARM_DOES: u32 = 0x00ED_001E;
const ALARM_AT: u32 = 0x00ED_0022;
const ALARM_OFF: u32 = 0x00ED_0026;
/// `$31` here lets the SRAM be written.
const SRAM_GUARD: GuestAddr = GuestAddr(0x00E8_E00D);

fn with_sram(bus: &mut RamBus, write: impl FnOnce(&mut RamBus) -> Result<(), BusError>) -> Step {
    reached(bus.write_byte(SRAM_GUARD, 0x31))?;
    let written = write(bus);
    reached(bus.write_byte(SRAM_GUARD, 0))?;
    reached(written)
}

/// Register 0 of bank 1: 0 lets the pin of the alarm out, 7 does not.
fn set_alarm_pin(bus: &mut RamBus, value: u8) -> Step {
    choose_bank(bus, MODE_BANK_1)?;
    set_chip(bus, SECONDS, value)?;
    choose_bank(bus, 0)
}

/// `_ALARMMOD`: 0 is off and 1 on. Whether it is on.
fn alarm_mode(bus: &mut RamBus, how: u32) -> Step<u32> {
    if let how @ (0 | 1) = how as u8 {
        let off = if how == 0 { 7 } else { 0 };
        set_alarm_pin(bus, off)?;
        with_sram(bus, |bus| bus.write_byte(GuestAddr(ALARM_OFF), off))?;
    }
    let off = reached(bus.read_byte(GuestAddr(ALARM_OFF)))?;
    Ok(u32::from(off & 1 == 0))
}

/// `_ALARMSET`: the weekday, day, hour and minute, how long, and what to do.
/// A digit of `$F` stays as it is in the chip.
fn set_alarm(bus: &mut RamBus, [when, minutes, does]: [u32; 3]) -> Step {
    with_sram(bus, |bus| {
        bus.write_long(GuestAddr(ALARM_DOES), does)?;
        bus.write_long(GuestAddr(ALARM_AT), when)?;
        bus.write_long(GuestAddr(ALARM_MINUTES), minutes.wrapping_sub(1))?;
        bus.write_byte(GuestAddr(ALARM_OFF), 0)
    })?;
    choose_bank(bus, MODE_BANK_1)?;
    for (index, register) in [0x05, 0x07, 0x09, 0x0B, 0x0F, 0x11, 0x0D]
        .into_iter()
        .enumerate()
    {
        let digit = (when >> (index * 4)) as u8 & 0xF;
        if digit != 0xF {
            set_chip(bus, register, digit)?;
        }
    }
    choose_bank(bus, 0)?;
    set_alarm_pin(bus, 0)
}

/// The three bytes below the top one.
fn parts(value: u32) -> [u32; 3] {
    let [_, high, middle, low] = value.to_be_bytes();
    [high, middle, low].map(u32::from)
}

fn joined([high, middle, low]: [u32; 3]) -> u32 {
    (high << 16) | (middle << 8) | low
}

fn to_bcd(value: u32) -> u32 {
    ((value / 10) << 4) | (value % 10)
}

fn from_bcd(value: u32) -> u32 {
    ((value >> 4) * 10 + (value & 15)) & 0xFF
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        2 if year.is_multiple_of(4) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 0 is Sunday. 1 January 1980 was a Tuesday.
fn weekday(year: u32, month: u32, day: u32) -> u32 {
    let years = year - FIRST_YEAR;
    let before: u32 = (1..month).map(|month| days_in_month(year, month)).sum();
    (2 + years * 365 + years.div_ceil(4) + before + day - 1) % 7
}

fn year_of(value: u32) -> Option<u32> {
    let year = (value >> 16) & 0xFFF;
    (FIRST_YEAR..=LAST_YEAR).contains(&year).then_some(year)
}

/// `_DATEBCD`: the form the chip takes, with the place in the leap cycle and
/// the day of the week on top.
fn date_to_chip(value: u32) -> u32 {
    let [_, month, day] = parts(value);
    let Some(year) = year_of(value).filter(|_| (1..=12).contains(&month)) else {
        return REFUSED;
    };
    if !(1..=days_in_month(year, month)).contains(&day) {
        return REFUSED;
    }
    let years = year - FIRST_YEAR;
    (years % 4) << 28 | weekday(year, month, day) << 24 | joined([years, month, day].map(to_bcd))
}

/// `_DATEBIN`. The day of the week moves to the top four bits.
fn date_from_chip(value: u32) -> u32 {
    let day_of_week = (value >> 24) & 15;
    (day_of_week << 28).wrapping_add(joined(parts(value).map(from_bcd)) + (FIRST_YEAR << 16))
}

fn valid_time([hour, minute, second]: [u32; 3]) -> bool {
    hour < 24 && minute < 60 && second < 60
}

/// `_TIMEBCD`. The bit on top asks for 24 hours.
fn time_to_chip(value: u32) -> u32 {
    let time = parts(value);
    if !valid_time(time) {
        return REFUSED;
    }
    1 << 24 | joined(time.map(to_bcd))
}

/// Six digits, the lowest first.
fn set_digits(bus: &mut RamBus, first: u32, value: u32) -> Step {
    for digit in 0..6 {
        let value = (value >> (digit * 4)) as u8 & 15;
        set_chip(bus, first + digit * 2, value)?;
    }
    Ok(())
}

fn digits(bus: &mut RamBus, first: u32) -> Step<u32> {
    (0..6).try_fold(0, |value, digit| {
        let digit_value = chip(bus, first + digit * 2)? & 15;
        Ok(value | u32::from(digit_value) << (digit * 4))
    })
}

fn set_date(bus: &mut RamBus, value: u32) -> Step<u32> {
    choose_bank(bus, MODE_BANK_1)?;
    set_chip(bus, LEAP, (value >> 28) as u8 & 3)?;
    choose_bank(bus, 0)?;
    set_chip(bus, WEEKDAY, (value >> 24) as u8 & 7)?;
    set_digits(bus, DAYS, value)?;
    let mode = chip(bus, MODE)?;
    set_chip(bus, MODE, mode | MODE_RUN)?;
    Ok(0)
}

fn set_time(bus: &mut RamBus, value: u32) -> Step<u32> {
    choose_bank(bus, MODE_BANK_1)?;
    set_chip(bus, HOURS_24, (value >> 24) as u8 & 1)?;
    choose_bank(bus, 0)?;
    set_digits(bus, SECONDS, value)?;
    Ok(0)
}

fn date(bus: &mut RamBus) -> Step<u32> {
    choose_bank(bus, 0)?;
    let day_of_week = u32::from(chip(bus, WEEKDAY)? & 7);
    Ok(day_of_week << 24 | digits(bus, DAYS)?)
}

fn time(bus: &mut RamBus) -> Step<u32> {
    choose_bank(bus, MODE_BANK_1)?;
    let whole_day = u32::from(chip(bus, HOURS_24)? & 1);
    choose_bank(bus, 0)?;
    Ok(whole_day << 24 | digits(bus, SECONDS)?)
}

/// Reads and writes of a text at A1.
struct Text<'a> {
    bus: &'a mut RamBus,
    at: u32,
}

impl Text<'_> {
    fn next(&mut self) -> Step<u8> {
        let byte = reached(self.bus.read_byte(GuestAddr(self.at)))?;
        self.at = self.at.wrapping_add(1);
        Ok(byte)
    }

    /// A number and the character that ends it, which may be the end of the
    /// text. Spaces in front are skipped. Digits past 16 bits are lost.
    fn number(&mut self) -> Step<u32> {
        let mut byte = self.next()?;
        while byte == b' ' {
            byte = self.next()?;
        }
        let mut number = 0u32;
        while byte.is_ascii_digit() {
            let shifted = (number & 0xFFFF) * 10;
            let low = (shifted as u16).wrapping_add(u16::from(byte - b'0'));
            number = (shifted & 0xFFFF_0000) | u32::from(low);
            byte = self.next()?;
        }
        Ok(number)
    }

    fn put(&mut self, text: &[u8]) -> Step {
        for byte in text {
            reached(self.bus.write_byte(GuestAddr(self.at), *byte))?;
            self.at = self.at.wrapping_add(1);
        }
        // A1 stays on the end of the text, so that more can follow.
        reached(self.bus.write_byte(GuestAddr(self.at), 0))
    }

    /// `_DATECNV`. Two-digit years are 1980 to 2079.
    fn read_date(&mut self) -> Step<u32> {
        let year = match self.number()? {
            year @ FIRST_YEAR..=LAST_YEAR => year,
            year @ 80..=99 => 1900 + year,
            year @ 0..=79 => 2000 + year,
            _ => return Ok(REFUSED),
        };
        let month = self.number()?;
        if !(1..=12).contains(&month) {
            return Ok(REFUSED);
        }
        let day = self.number()?;
        if !(1..=31).contains(&day) {
            return Ok(REFUSED);
        }
        Ok(joined([year, month, day]))
    }

    /// `_TIMECNV`.
    fn read_time(&mut self) -> Step<u32> {
        let mut time = [0; 3];
        for (part, limit) in time.iter_mut().zip([24, 60, 60]) {
            *part = self.number()?;
            if *part >= limit {
                return Ok(REFUSED);
            }
        }
        Ok(joined(time))
    }

    /// `_DATEASC`. Bit 29 asks for a year of two digits, and bit 28 for `-`.
    /// Only the size of the month and the day is checked.
    fn write_date(&mut self, value: u32) -> Step<u32> {
        let [_, month, day] = parts(value);
        let Some(year) = year_of(value) else {
            return Ok(REFUSED);
        };
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return Ok(REFUSED);
        }
        let mark = if value & 1 << 28 != 0 { '-' } else { '/' };
        let year = if value & 1 << 29 != 0 {
            format!("{:02}", year % 100)
        } else {
            year.to_string()
        };
        self.put(format!("{year}{mark}{month:02}{mark}{day:02}").as_bytes())?;
        Ok(0)
    }

    /// `_TIMEASC`. An hour below 10 begins with a space.
    fn write_time(&mut self, value: u32) -> Step<u32> {
        let hour = value >> 16;
        let [_, minute, second] = parts(value);
        if !valid_time([hour, minute, second]) {
            return Ok(REFUSED);
        }
        self.put(format!("{hour:2}:{minute:02}:{second:02}").as_bytes())?;
        Ok(0)
    }

    /// `_DAYASC`: one kanji in Shift_JIS from Sunday on, or a question mark.
    fn write_weekday(&mut self, day: u32) -> Step<u32> {
        const NAMES: [[u8; 2]; 8] = [
            [0x93, 0xFA],
            [0x8C, 0x8E],
            [0x89, 0xCE],
            [0x90, 0x85],
            [0x96, 0xD8],
            [0x8B, 0xE0],
            [0x93, 0x79],
            [0x81, 0x48],
        ];
        self.put(&NAMES[day as usize & 7])?;
        Ok(0)
    }
}

/// What a call leaves in D0, D1 and A1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reply {
    pub d0: u32,
    pub d1: u32,
    pub d2: u32,
    pub a1: u32,
}

#[derive(Debug, Clone)]
pub struct Clock {
    minute_ticks: Field,
    ticks_left: Field,
    minutes: Field,
}

impl Clock {
    pub fn new(work: &Layout) -> Step<Self> {
        let field = |name| work.get(name).cloned();
        Ok(Self {
            minute_ticks: field("minute_ticks")?,
            ticks_left: field("minute_ticks_left")?,
            minutes: field("minutes")?,
        })
    }

    pub fn start(&self, bus: &mut RamBus) -> Step {
        write_u16(bus, WORK, &self.minute_ticks, TICKS_IN_MINUTE)?;
        write_u16(bus, WORK, &self.ticks_left, TICKS_IN_MINUTE)?;
        write_u32(bus, WORK, &self.minutes, 0)?;
        let now = time(bus)?;
        set_time(bus, 1 << 24 | now).map(|_| ())
    }

    /// The clock chip's date and time as DOS writes them: date in the high word.
    pub fn dos_now(&self, bus: &mut RamBus) -> Step<u32> {
        let [_, year, month, day] = date(bus)?.to_be_bytes().map(u32::from);
        let [_, hour, minute, second] = time(bus)?.to_be_bytes().map(u32::from);
        let [year, month, day, hour, minute, second] =
            [year, month, day, hour, minute, second].map(from_bcd);
        // The chip can have digits that are no date or time.
        let date = (year & 127) << 9 | (month & 15) << 5 | day & 31;
        Ok(date << 16 | (hour & 31) << 11 | (minute & 63) << 5 | (second / 2) & 31)
    }

    /// `_GETDATE`: the day of the week in the high word.
    pub fn dos_date(&self, bus: &mut RamBus) -> Step<u32> {
        let day_of_week = date(bus)? >> 24;
        Ok(day_of_week << 16 | self.dos_now(bus)? >> 16)
    }

    /// `_GETTIM2`: a byte each for the hour, the minute and the second.
    pub fn dos_time_2(&self, bus: &mut RamBus) -> Step<u32> {
        let [_, time @ ..] = time(bus)?.to_be_bytes().map(u32::from);
        Ok(joined(time.map(from_bcd)))
    }

    /// `_SETDATE`. `false` for a day that is not in the calendar, or after 2079.
    pub fn set_dos_date(&self, bus: &mut RamBus, value: u16) -> Step<bool> {
        let value = u32::from(value);
        let [years, month, day] = [value >> 9, value >> 5 & 15, value & 31];
        let chip = date_to_chip(joined([FIRST_YEAR + years, month, day]));
        if chip == REFUSED {
            return Ok(false);
        }
        set_date(bus, chip)?;
        Ok(true)
    }

    /// `_SETTIME` and `_SETTIM2`, with the time as [`Self::dos_time_2`] has it.
    pub fn set_dos_time(&self, bus: &mut RamBus, value: u32) -> Step<bool> {
        let chip = time_to_chip(value & 0x00FF_FFFF);
        if chip == REFUSED {
            return Ok(false);
        }
        set_time(bus, chip)?;
        Ok(true)
    }

    /// One timer interrupt.
    pub fn tick(&self, bus: &mut RamBus) -> Step {
        let left = read_u16(bus, WORK, &self.ticks_left)?.wrapping_sub(1);
        if left != 0 {
            return write_u16(bus, WORK, &self.ticks_left, left);
        }
        let ticks = read_u16(bus, WORK, &self.minute_ticks)?;
        write_u16(bus, WORK, &self.ticks_left, ticks)?;
        let minutes = read_u32(bus, WORK, &self.minutes)?.wrapping_add(1);
        write_u32(bus, WORK, &self.minutes, minutes)
    }

    /// `_ONTIME`: the ticks of this day and the whole days before it.
    fn running_time(&self, bus: &mut RamBus) -> Step<(u32, u32)> {
        let minutes = read_u32(bus, WORK, &self.minutes)?;
        let minutes = if minutes < LAST_MINUTE { minutes } else { 0 };
        let all = read_u16(bus, WORK, &self.minute_ticks)?;
        let left = read_u16(bus, WORK, &self.ticks_left)?;
        let today = minutes % MINUTES_IN_DAY * u32::from(TICKS_IN_MINUTE);
        Ok((
            today + u32::from(all.wrapping_sub(left)),
            minutes / MINUTES_IN_DAY,
        ))
    }

    /// `None` for another function.
    pub fn call(
        &self,
        function: u16,
        bus: &mut RamBus,
        [d1, d2, a1]: [u32; 3],
    ) -> Step<Option<Reply>> {
        let mut reply = Reply { d0: 0, d1, d2, a1 };
        let mut text = Text { bus, at: a1 };
        reply.d0 = match function {
            0x50 => date_to_chip(d1),
            0x51 => set_date(text.bus, d1)?,
            0x52 => time_to_chip(d1),
            0x53 => set_time(text.bus, d1)?,
            0x54 => date(text.bus)?,
            0x55 => date_from_chip(d1),
            0x56 => time(text.bus)?,
            0x57 => joined(parts(d1).map(from_bcd)),
            0x58 => text.read_date()?,
            0x59 => text.read_time()?,
            0x5A => text.write_date(d1)?,
            0x5B => text.write_time(d1)?,
            0x5C => text.write_weekday(d1)?,
            0x5D => alarm_mode(text.bus, d1)?,
            0x5E => {
                set_alarm(text.bus, [d1, d2, a1])?;
                // What M0 leaves.
                (reply.d1, reply.d2) = (d1.rotate_left(8), 0xF);
                0
            }
            0x5F => {
                reply.d1 = reached(text.bus.read_long(GuestAddr(ALARM_AT)))?;
                reply.d2 = reached(text.bus.read_long(GuestAddr(ALARM_MINUTES)))?.wrapping_add(1);
                reached(text.bus.read_long(GuestAddr(ALARM_DOES)))?
            }
            0x7F => {
                let (ticks, days) = self.running_time(text.bus)?;
                reply.d1 = days;
                ticks
            }
            _ => return Ok(None),
        };
        reply.a1 = text.at;
        Ok(Some(reply))
    }
}

#[cfg(test)]
mod tests {
    use xnr_types::AddressMask;

    use super::*;
    use crate::layout::Layouts;

    /// The clock of the oracle cannot be set, so what `_SETDATE` and the others
    /// leave is only checked here.
    #[test]
    fn what_dos_sets_is_what_dos_reads() {
        let clock = Clock::new(&Layouts::builtin().unwrap().iocswork).unwrap();
        let mut bus = RamBus::new(0x1_0000, AddressMask::MC68000);
        bus.map_rtc();
        // 2024-02-29, a Thursday, 23:58:46.
        let date = 44 << 9 | 2 << 5 | 29;
        assert!(clock.set_dos_date(&mut bus, date).unwrap());
        assert!(clock.set_dos_time(&mut bus, 0xAA17_3A2E).unwrap());
        assert_eq!(clock.dos_date(&mut bus).unwrap(), 4 << 16 | u32::from(date));
        assert_eq!(clock.dos_time_2(&mut bus).unwrap(), 0x0017_3A2E);
        let now = clock.dos_now(&mut bus).unwrap();
        assert_eq!(now & 0xFFFF, 23 << 11 | 58 << 5 | 23);
        // What is refused changes nothing.
        for wrong in [0, 45 << 9 | 2 << 5 | 29, 100 << 9 | 1 << 5 | 1] {
            assert!(!clock.set_dos_date(&mut bus, wrong).unwrap());
        }
        assert!(!clock.set_dos_time(&mut bus, 0x0018_0000).unwrap());
        assert_eq!(clock.dos_now(&mut bus).unwrap(), now);
    }

    /// The oracle does not show what is in the chip. A digit of `$F` in the time
    /// of the alarm leaves the one that is there.
    #[test]
    fn an_alarm_leaves_the_digits_it_does_not_name() {
        let mut bus = RamBus::new(0x1_0000, AddressMask::MC68000);
        bus.map_rtc();
        bus.map_sram();
        bus.map_area();
        let digits = |bus: &mut RamBus| {
            choose_bank(bus, MODE_BANK_1).unwrap();
            let read = [0x05, 0x07, 0x09, 0x0B, 0x0F, 0x11, 0x0D].map(|at| chip(bus, at).unwrap());
            choose_bank(bus, 0).unwrap();
            read
        };
        set_alarm(&mut bus, [0x0225_1530, 10, 0]).unwrap();
        assert_eq!(digits(&mut bus), [0, 3, 5, 1, 5, 2, 2]);
        set_alarm(&mut bus, [0x0FFF_0745, 10, 0]).unwrap();
        assert_eq!(digits(&mut bus), [5, 4, 7, 0, 5, 2, 2]);
    }
}
