//! The keyboard for M3: the key interrupt and IOCS `$00`–`$09`, `$0D`, `$0E`.
//!
//! Keys held down, the locks and the 64-character buffer are the guest's IOCS
//! work and nothing else (IOCS-003). A guest that writes there changes what the
//! next call returns.

use std::cell::Cell;

use xnr_abi::KeyTrap;
use xnr_machine::{BusError, RamBus};
use xnr_types::GuestAddr;

use crate::hook;
use crate::layout::{
    read_u16, read_u32, read_u8, write_u16, write_u32, write_u8, AccessError, Field, Layout,
};

const WORK: GuestAddr = GuestAddr(0);

/// Data register of the serial port that the keyboard is on.
const KEY_PORT: GuestAddr = GuestAddr(0x00E8_802F);

/// SRAM: 0 lets OPT.2 turn the cursor keys off as Shift does.
pub const SRAM_CURSOR_KEYS: GuestAddr = GuestAddr(0x00ED_0027);
/// SRAM: 0 is the JIS kana layout, anything else the one in kana order.
pub const SRAM_KANA_ORDER: GuestAddr = GuestAddr(0x00ED_002B);

const BUFFER_KEYS: u16 = 64;
const BUFFER_BYTES: u32 = 2 * BUFFER_KEYS as u32;

const RELEASED: u8 = 0x80;

// Bits of the shift state, the low byte of `_B_SFTSNS`.
const SHIFT: u8 = 1;
const CTRL: u8 = 2;
const OPT_1: u8 = 4;
const OPT_2: u8 = 8;
const KANA: u8 = 0x10;
const ROMAJI: u8 = 0x20;
const CODE_INPUT: u8 = 0x40;
const CAPS: u8 = 0x80;

// Keys with a part in the state.
const KEY_KANA: u8 = 0x5A;
const KEY_ROMAJI: u8 = 0x5B;
const KEY_CAPS: u8 = 0x5D;
const KEY_ZENKAKU: u8 = 0x60;
const KEY_SHIFT: u8 = 0x70;
const KEY_OPT_2: u8 = 0x73;

const KEY_DEL: u8 = 0x37;
const KEY_BREAK: u8 = 0x61;
const KEY_COPY: u8 = 0x62;
const CTRL_C: u8 = 3;
/// `TRAP #11` to `#13`, which BREAK, COPY and CTRL+C call.
const TRAP_BREAK: u32 = 43;
const TRAP_COPY: u32 = 44;
const TRAP_CTRL_C: u32 = 45;
const KEY_OPT_1: u8 = 0x72;
/// Keys below this one give characters that depend on the shift state.
const FIRST_FIXED_KEY: u8 = 0x35;

/// Character word OPT.1 and OPT.2 together leave behind. The ROM opens its
/// on-screen calculator for it, and M3 has none.
const CALCULATOR: u16 = 0x6D00;

/// Keys that give one control code: ESC, BS, TAB and RETURN.
const CONTROL_KEYS: [(u8, u8); 4] = [(0x01, 0x1B), (0x0F, 0x08), (0x10, 0x09), (0x1D, 0x0D)];

/// The four rows of the JIS keyboard (JIS X 6002), each from its first key
/// number on: what is printed on the keys, and the kana beside it.
const ROWS: [(u8, &str, &str); 4] = [
    (0x02, "1234567890-^\\", "ﾇﾌｱｳｴｵﾔﾕﾖﾜﾎﾍｰ"),
    (0x11, "QWERTYUIOP@[", "ﾀﾃｲｽｶﾝﾅﾆﾗｾﾞﾟ"),
    (0x1E, "ASDFGHJKL;:]", "ﾁﾄｼﾊｷｸﾏﾉﾘﾚｹﾑ"),
    (0x2A, "ZXCVBNM,./", "ﾂｻｿﾋｺﾐﾓﾈﾙﾒﾛ"),
];

/// The same rows with the kana in their own order: the columns of the table of
/// kana side by side, five keys each.
const KANA_ORDER: [&str; 4] = ["ｱｲｳｴｵﾅﾆﾇﾈﾉﾗﾘﾙ", "ｶｷｸｹｺﾊﾋﾌﾍﾎﾚﾛ", "ｻｼｽｾｿﾏﾐﾑﾒﾓﾞﾟ", "ﾀﾁﾂﾃﾄﾔﾕﾖﾜｦﾝ"];

/// The key left of the right Shift. It has `_` only with Shift.
const KEY_UNDERLINE: u8 = 0x34;

const KEY_SPACE: u8 = 0x35;
/// The ten-key pad: each key and its character.
const PAD: [(u8, char); 18] = [
    (0x40, '/'),
    (0x41, '*'),
    (0x42, '-'),
    (0x43, '7'),
    (0x44, '8'),
    (0x45, '9'),
    (0x46, '+'),
    (0x47, '4'),
    (0x48, '5'),
    (0x49, '6'),
    (0x4A, '='),
    (0x4B, '1'),
    (0x4C, '2'),
    (0x4D, '3'),
    (0x4E, '\r'),
    (0x4F, '0'),
    (0x50, ','),
    (0x51, '.'),
];

/// What stands on a key: the row and the place in it.
fn place(code: u8) -> Option<(usize, usize)> {
    ROWS.iter().enumerate().find_map(|(row, (first, _, kana))| {
        let at = usize::from(code.checked_sub(*first)?);
        (at < kana.chars().count()).then_some((row, at))
    })
}

/// The character of a key without and with Shift. On this keyboard Shift turns
/// one bit of the code: `1` and `!`, `;` and `+`, `@` and the grave accent. The
/// ROM has capitals without Shift, and the CAPS lock turns letters later.
fn printed(code: u8) -> (u8, u8) {
    if let Some((_, control)) = CONTROL_KEYS.iter().find(|(key, _)| *key == code) {
        return (*control, *control);
    }
    if code == KEY_UNDERLINE {
        return (0, b'_');
    }
    let Some(plain) = place(code).and_then(|(row, at)| ROWS[row].1.as_bytes().get(at).copied())
    else {
        return (0, 0);
    };
    let shifted = match plain {
        b'0' => 0,
        b'@'.. => plain ^ 0x20,
        _ => plain ^ 0x10,
    };
    (plain, shifted)
}

/// JIS X 0201 code of the kana on a key.
fn kana_on(code: u8, kana_order: bool) -> u8 {
    let Some((row, at)) = place(code) else {
        return printed(code).0;
    };
    let kana = if kana_order {
        KANA_ORDER[row]
    } else {
        ROWS[row].2
    };
    // Unicode keeps the half-width kana in the order of JIS X 0201.
    let first = '｡' as u32;
    kana.chars()
        .nth(at)
        .map_or(0, |kana| (kana as u32 - first) as u8 + 0xA1)
}

type Step<T = ()> = Result<T, AccessError>;

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

/// Shift with a kana: small kana, the long vowel mark and the punctuation.
/// The two layouts keep them on different keys.
fn shifted_kana(kana: u8, kana_order: bool) -> u8 {
    match kana {
        0xB1..=0xB5 => kana - 0xB1 + 0xA7,
        0xD4..=0xD6 => kana - 0xD4 + 0xAC,
        0xC2 => 0xAF,
        _ if kana_order => match kana {
            0xBB => 0xA0,
            0xA6 => 0xA1,
            0xDB => 0xA2,
            0xDF => 0xA3,
            0xDC => 0xA4,
            0xDD => 0xA5,
            0xC9 => 0xA6,
            0xDE => 0xB0,
            _ => kana,
        },
        0xDB => 0xA0,
        0xD9 => 0xA1,
        0xDF => 0xA2,
        0xD1 => 0xA3,
        0xC8 => 0xA4,
        0xD2 => 0xA5,
        0xDC => 0xA6,
        _ => kana,
    }
}

#[derive(Debug, Clone)]
pub struct Keyboard {
    /// Whether a call looked for a key that is not there, and waits for it.
    missed: Cell<Option<bool>>,
    /// The routine that the key just taken calls, for the CPU to go to.
    raised: Cell<Option<KeyTrap>>,
    trap_busy: Field,
    held: Field,
    lights: Field,
    shifts: Field,
    count: Field,
    newest: Field,
    oldest: Field,
    buffer: Field,
    replay_count: Field,
    replay: Field,
    text_use: Field,
    graphic_use: Field,
}

impl Keyboard {
    pub fn new(work: &Layout) -> Step<Self> {
        let field = |name| work.get(name).cloned();
        Ok(Self {
            missed: Cell::new(None),
            raised: Cell::new(None),
            trap_busy: field("m3_key_traps")?,
            held: field("keys_held")?,
            lights: field("led")?,
            shifts: field("shift")?,
            count: field("key_count")?,
            newest: field("key_newest")?,
            oldest: field("key_oldest")?,
            buffer: field("key_buffer")?,
            replay_count: field("key_replay_count")?,
            replay: field("key_replay")?,
            text_use: field("text_use")?,
            graphic_use: field("graphic_use")?,
        })
    }

    /// `_KEY_INIT`: nothing held, an empty buffer, and these locks.
    pub fn start(&self, bus: &mut RamBus, locks: u8) -> Step {
        for group in 0..16 {
            reached(bus.write_byte(GuestAddr(self.held.offset + group), 0))?;
        }
        write_u32(bus, WORK, &self.newest, self.buffer.offset)?;
        write_u32(bus, WORK, &self.oldest, self.buffer.offset)?;
        write_u16(bus, WORK, &self.count, 0)?;
        write_u8(bus, WORK, &self.lights, locks)?;
        // Seven lock keys from `$5A` count as held while their lock is on.
        let [high, low] = (u16::from(locks) << 2).to_be_bytes();
        reached(bus.write_byte(GuestAddr(self.held.offset + 11), low))?;
        reached(bus.write_byte(GuestAddr(self.held.offset + 12), high & 1))?;
        write_u8(bus, WORK, &self.shifts, locks << 4)
    }

    /// The key interrupt: take the byte and act on it.
    pub fn interrupt(&self, bus: &mut RamBus) -> Step {
        let code = reached(bus.read_byte(KEY_PORT))?;
        if code == 0xFF {
            return Ok(());
        }
        self.accept(bus, code)
    }

    fn accept(&self, bus: &mut RamBus, code: u8) -> Step {
        self.note_held(bus, code)?;
        self.change_locks(bus, code)?;
        let shifts = read_u8(bus, WORK, &self.shifts)?;
        let Some(low) = character(bus, code, shifts)? else {
            return Ok(());
        };
        let low = match (code, shifts & SHIFT) {
            (KEY_BREAK, 0) => CTRL_C,
            (KEY_BREAK, _) => 0x13,
            _ => low,
        };
        let word = u16::from_be_bytes([code, low]);
        if code & RELEASED == 0 {
            if let Some(trap) = self.next_trap(bus, word, 0)? {
                self.raised.set(Some(trap));
                return Ok(());
            }
        }
        // A released key has bit 7 and matches none of these.
        match code {
            KEY_DEL if shifts & (CTRL | OPT_1) == CTRL | OPT_1 => {
                // The ROM resets the machine here. M3 leaves that to its host.
                Ok(())
            }
            KEY_OPT_1 | KEY_OPT_2 => {
                self.store(bus, word)?;
                let other = if code == KEY_OPT_1 { OPT_2 } else { OPT_1 };
                if shifts & other != 0 {
                    self.store(bus, CALCULATOR)?;
                }
                Ok(())
            }
            _ => self.store(bus, word),
        }
    }

    /// The routine of the guest that comes before the word of a key, after that
    /// of the vector `done`. One that has not come back is not called again.
    /// Without one the OS has its own for SHIFT+BREAK, which forgets the keys.
    fn next_trap(&self, bus: &mut RamBus, word: u16, done: u32) -> Step<Option<KeyTrap>> {
        let [code, low] = word.to_be_bytes();
        let shifts = read_u8(bus, WORK, &self.shifts)?;
        let held = u32::from(shifts & 0x0F);
        let calls = [
            (code == KEY_BREAK, TRAP_BREAK, held),
            (code == KEY_COPY, TRAP_COPY, held),
            (low == CTRL_C, TRAP_CTRL_C, u32::from(code)),
        ];
        for (wanted, vector, d0) in calls {
            let busy = read_u8(bus, WORK, &self.trap_busy)?;
            let bit = 1 << (vector - TRAP_BREAK);
            if !wanted || vector <= done || busy & bit != 0 {
                continue;
            }
            let handler = reached(bus.read_long(GuestAddr(vector * 4)))?;
            if ![0, hook::NOTHING].contains(&(handler & 0x00FF_FFFF)) {
                write_u8(bus, WORK, &self.trap_busy, busy | bit)?;
                return Ok(Some(KeyTrap {
                    handler,
                    d0,
                    state: u32::from(word) << 16 | vector,
                }));
            } else if vector == TRAP_BREAK && shifts & SHIFT != 0 {
                self.forget(bus)?;
            }
        }
        Ok(None)
    }

    pub fn take_trap(&self) -> Option<KeyTrap> {
        self.raised.take()
    }

    /// A routine has come back: the next, or the word goes in the buffer. The
    /// state has been on the guest's stack and can be anything.
    pub fn trap_is_over(&self, bus: &mut RamBus, state: u32) -> Step<Option<KeyTrap>> {
        let (word, vector) = ((state >> 16) as u16, state & 0xFFFF);
        if (TRAP_BREAK..=TRAP_CTRL_C).contains(&vector) {
            let busy = read_u8(bus, WORK, &self.trap_busy)?;
            let bit = 1 << (vector - TRAP_BREAK);
            write_u8(bus, WORK, &self.trap_busy, busy & !bit)?;
        }
        let next = self.next_trap(bus, word, vector)?;
        if next.is_none() {
            self.store(bus, word)?;
        }
        Ok(next)
    }

    fn forget(&self, bus: &mut RamBus) -> Step {
        write_u32(bus, WORK, &self.newest, self.buffer.offset)?;
        write_u32(bus, WORK, &self.oldest, self.buffer.offset)?;
        write_u16(bus, WORK, &self.count, 0)
    }

    fn note_held(&self, bus: &mut RamBus, code: u8) -> Step {
        let key = code & !RELEASED;
        let at = GuestAddr(self.held.offset + u32::from(key / 8));
        let bit = 1 << (key % 8);
        let held = reached(bus.read_byte(at))?;
        let held = if code & RELEASED != 0 {
            held & !bit
        } else {
            held | bit
        };
        reached(bus.write_byte(at, held))
    }

    fn change_locks(&self, bus: &mut RamBus, code: u8) -> Step {
        let shifts = read_u8(bus, WORK, &self.shifts)?;
        let key = code & !RELEASED;
        if (KEY_SHIFT..=KEY_OPT_2).contains(&key) {
            let bit = 1 << (key - KEY_SHIFT);
            let shifts = if code & RELEASED != 0 {
                shifts & !bit
            } else {
                shifts | bit
            };
            return write_u8(bus, WORK, &self.shifts, shifts);
        }
        // The other locks change when the key goes down.
        if !(KEY_KANA..=KEY_ZENKAKU).contains(&code) {
            return Ok(());
        }
        let mut lights = read_u8(bus, WORK, &self.lights)?;
        if code <= KEY_CAPS {
            // Kana and romaji turn each other off.
            let rival = match code {
                KEY_KANA if shifts & KANA == 0 => ROMAJI,
                KEY_ROMAJI if shifts & ROMAJI == 0 => KANA,
                _ => 0,
            };
            lights &= !(rival >> 4);
            let shifts = (shifts & !rival) ^ KANA << (code - KEY_KANA);
            write_u8(bus, WORK, &self.shifts, shifts)?;
        }
        lights ^= 1 << (code - KEY_KANA);
        write_u8(bus, WORK, &self.lights, lights)?;
        show_lights(bus, lights)
    }

    fn after(&self, at: u32) -> u32 {
        let next = at.wrapping_add(2);
        if next < self.buffer.offset + BUFFER_BYTES {
            next
        } else {
            self.buffer.offset
        }
    }

    /// A word at the end of the buffer, unless it is full.
    pub fn store(&self, bus: &mut RamBus, word: u16) -> Step {
        let count = read_u16(bus, WORK, &self.count)?;
        if count >= BUFFER_KEYS {
            return Ok(());
        }
        let at = self.after(read_u32(bus, WORK, &self.newest)?);
        reached(bus.write_word(GuestAddr(at), word))?;
        write_u32(bus, WORK, &self.newest, at)?;
        write_u16(bus, WORK, &self.count, count + 1)
    }

    /// The oldest key, and whether to take it out.
    fn key(&self, bus: &mut RamBus, take: bool) -> Step<Option<u16>> {
        let replayed = read_u16(bus, WORK, &self.replay_count)?;
        if replayed != 0 {
            let at = read_u32(bus, WORK, &self.replay)?;
            let word = reached(bus.read_word(GuestAddr(at)))?;
            if take {
                write_u16(bus, WORK, &self.replay_count, replayed - 1)?;
                write_u32(bus, WORK, &self.replay, at.wrapping_add(2))?;
            }
            return Ok(Some(word));
        }
        loop {
            let count = read_u16(bus, WORK, &self.count)?;
            if count == 0 {
                return Ok(None);
            }
            let at = self.after(read_u32(bus, WORK, &self.oldest)?);
            let word = reached(bus.read_word(GuestAddr(at)))?;
            if take || word == CALCULATOR {
                write_u32(bus, WORK, &self.oldest, at)?;
                write_u16(bus, WORK, &self.count, count - 1)?;
            }
            if word != CALCULATOR {
                return Ok(Some(word));
            }
        }
    }

    /// Whether a call has looked for a key in vain since this was last asked,
    /// and if so whether it waits for one.
    pub fn missed(&self) -> Option<bool> {
        self.missed.take()
    }

    /// `_LEDMOD`: turn one lock on or off.
    fn set_lock(&self, bus: &mut RamBus, lock: u16, on: bool) -> Step<u32> {
        if lock >= 7 {
            return Ok(0xFFFF_FFFF);
        }
        let mut lights = read_u8(bus, WORK, &self.lights)?;
        let mut shifts = read_u8(bus, WORK, &self.shifts)?;
        if on && lock < 2 {
            lights &= !(1 << (lock ^ 1));
            shifts &= !(KANA << (lock ^ 1));
        }
        let light = 1u8 << lock;
        let shift = if lock < 4 { KANA << lock } else { 0 };
        if on {
            lights |= light;
            shifts |= shift;
        } else {
            lights &= !light;
            shifts &= !shift;
        }
        write_u8(bus, WORK, &self.lights, lights)?;
        write_u8(bus, WORK, &self.shifts, shifts)?;
        show_lights(bus, lights)?;
        Ok(0)
    }

    /// `_TGUSEMD`: what the text (0) or the graphic screen (1) is used for.
    fn screen_use(&self, bus: &mut RamBus, screen: u8, new: u8) -> Step<u32> {
        let field = match screen {
            0 => &self.text_use,
            1 => &self.graphic_use,
            _ => return Ok(0xFFFF_FFFF),
        };
        let old = read_u8(bus, WORK, field)?;
        if new != 0xFF {
            write_u8(bus, WORK, field, new)?;
        }
        Ok(u32::from(old))
    }

    /// D0 of a call, or `None` for another function.
    pub fn call(&self, function: u16, bus: &mut RamBus, d1: u32, d2: u32) -> Step<Option<Answer>> {
        let d0 = match function {
            0x00 => match self.key(bus, true)? {
                Some(word) => u32::from(word),
                None => {
                    self.missed.set(Some(true));
                    return Ok(Some(Answer::Wait));
                }
            },
            0x01 => match self.key(bus, false)? {
                Some(word) => 0x1_0000 | u32::from(word),
                None => {
                    self.missed.set(Some(false));
                    0
                }
            },
            0x02 => {
                let lights = read_u8(bus, WORK, &self.lights)?;
                let shifts = read_u8(bus, WORK, &self.shifts)?;
                u32::from(u16::from_be_bytes([lights, shifts]))
            }
            0x03 => {
                self.start(bus, d1 as u8)?;
                show_lights(bus, d1 as u8)?;
                0
            }
            0x04 => {
                let group = i32::from(d1 as u16 as i16);
                let at = self.held.offset.wrapping_add_signed(group);
                u32::from(reached(bus.read_byte(GuestAddr(at)))?)
            }
            0x05 => {
                self.accept(bus, d1 as u8)?;
                d1
            }
            0x06 => {
                show_lights(bus, d1 as u8)?;
                u32::from(function)
            }
            0x07 => {
                let lights = read_u8(bus, WORK, &self.lights)?;
                show_lights(bus, lights)?;
                u32::from(function)
            }
            // How soon and how fast a held key repeats.
            0x08 => {
                reached(bus.write_byte(KEY_PORT, 0x60 | (d1 as u8 & 15)))?;
                u32::from(function)
            }
            0x09 => {
                reached(bus.write_byte(KEY_PORT, 0x70 | (d1 as u8 & 15)))?;
                u32::from(function)
            }
            0x0D => self.set_lock(bus, d1 as u16, d2 as u8 != 0)?,
            0x0E => self.screen_use(bus, d1 as u8, d2 as u8)?,
            _ => return Ok(None),
        };
        Ok(Some(Answer::Done(d0)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Done(u32),
    /// No key yet. The call has done nothing and has to be made again.
    Wait,
}

/// The keyboard takes the lights upside down, with bit 7 as the command.
fn show_lights(bus: &mut RamBus, lights: u8) -> Step {
    reached(bus.write_byte(KEY_PORT, !lights | 0x80))
}

/// Low byte of the key's word, or `None` when the key gives no word.
fn character(bus: &mut RamBus, code: u8, shifts: u8) -> Step<Option<u8>> {
    if code & RELEASED != 0 {
        // Only the shift keys tell when they are released.
        return Ok((code >= RELEASED | KEY_SHIFT).then_some(0));
    }
    let off = shifts & SHIFT != 0
        || (shifts & OPT_2 != 0 && reached(bus.read_byte(SRAM_CURSOR_KEYS))? == 0);
    // With Shift these keys move the mouse cursor of the on-screen keyboard.
    if off && matches!(code, 0x3B..=0x4D | 0x4F..=0x51) {
        return Ok(None);
    }
    if code >= FIRST_FIXED_KEY {
        let pad = PAD
            .iter()
            .find(|(key, _)| *key == code)
            .map(|(_, char)| *char as u8);
        let low = match pad {
            Some(low) => low,
            None if code == KEY_SPACE => b' ',
            // Editing and function keys have no character.
            None => 0,
        };
        return Ok(Some(low));
    }
    let (plain, shifted) = printed(code);
    let with_shift = if shifts & SHIFT != 0 { shifted } else { plain };
    if shifts & CTRL != 0 {
        return Ok(Some(match shifted {
            control @ ..=0x1F => control,
            letter @ 0x40..=0x7F => letter & 0x1F,
            _ => 0,
        }));
    }
    if shifts & CODE_INPUT != 0 {
        return Ok(Some(plain));
    }
    if shifts & OPT_1 == 0 {
        if shifts & KANA != 0 {
            let order = reached(bus.read_byte(SRAM_KANA_ORDER))? != 0;
            let kana = kana_on(code, order);
            return Ok(Some(if shifts & SHIFT != 0 {
                shifted_kana(kana, order)
            } else {
                kana
            }));
        }
        if shifts & ROMAJI != 0 {
            return Ok(Some(with_shift));
        }
    }
    let swap = shifts & CAPS == 0 && with_shift.is_ascii_alphabetic();
    Ok(Some(if swap { with_shift ^ 0x20 } else { with_shift }))
}
