//! What DOS adds to the text screen and the keyboard: `_CONCTRL`, `_FNCKEY`,
//! the row of the function keys, and what a key is for a program.
//!
//! The definitions of the keys, how the row is shown, the mode of the screen
//! and the characters not handed out yet are in guest RAM (SYS-006). Where M0
//! has them is not known, so the places are M3's own. The rules are those M0
//! shows without its Japanese input program, IOCS.X and HISTORY.X
//! (`tests/guest/screen/console.c` and `expand.c`, reports/p4-s2.md).

use xnr_machine::{BusError, RamBus};
use xnr_types::GuestAddr;

use crate::layout::{read_u8, write_u8, AccessError, Field, Layouts};
use crate::text::TextScreen;

/// The function keys, without Shift and then with it.
const LARGE_KEYS: u32 = 20;
const LARGE: u32 = 32;
/// ROLL UP, ROLL DOWN, INS, DEL, the arrows, CLR, HELP, HOME and UNDO.
const SMALL_KEYS: u32 = 12;
const SMALL: u32 = 6;
const TABLE: u32 = LARGE_KEYS * LARGE + SMALL_KEYS * SMALL;

/// In front of a text for the row alone: 7 characters that no program gets.
const LABEL: u8 = 0xFE;
const LABEL_LENGTH: u32 = 8;

const SHIFT_HELD: u8 = 1;
const CTRL_HELD: u8 = 2;

/// The value that asks instead of setting.
const ASK: u16 = 0xFFFF;
pub const REFUSED: u32 = 0xFFFF_FFFF;

/// How row 31 is used: the keys, the keys with Shift, nothing, or as a row
/// like the others.
const SHIFTED_KEYS: u8 = 1;
const EMPTY_ROW: u8 = 2;
const TEXT_ROW: u8 = 3;

/// `_CONCTRL` 16: the mode of `_CRTMOD`, and whether graphics are shown.
const SCREENS: [(u8, bool); 6] = [
    (16, false),
    (16, true),
    (4, false),
    (4, true),
    (8, true),
    (12, true),
];

type Step<T = ()> = Result<T, AccessError>;

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

#[derive(Debug, Clone)]
pub struct Console {
    keys: Field,
    pending: Field,
    row_use: Field,
    screen: Field,
}

impl Console {
    pub fn new(layouts: &Layouts) -> Step<Self> {
        let field = |name| layouts.oswork.get(name).cloned();
        Ok(Self {
            keys: field("m3_key_table")?,
            pending: field("m3_key_pending")?,
            row_use: field("m3_key_row")?,
            screen: field("m3_screen_mode")?,
        })
    }

    /// What the keys give before a program defines them. For the arrows and
    /// the keys around them it is what M0 gives with HISTORY.X, as the disk
    /// starts it. Without that M0 gives ESC and a letter, and commands for
    /// COMMAND.X on some.
    pub fn start(&self, bus: &mut RamBus) -> Step {
        let mut table = vec![0; TABLE as usize];
        for (index, letter) in b"STUVWEJPFZ".iter().enumerate() {
            let text = format!("\u{0}F{:<6}\u{1b}{}", index + 1, char::from(*letter));
            let place = &mut table[index * LARGE as usize..];
            place[..text.len()].copy_from_slice(text.as_bytes());
            place[0] = LABEL;
        }
        let small: [&[u8]; SMALL_KEYS as usize] = [
            b"\x05", b"\x17", b"\x1bP", b"\x07", b"\x01", b"\x13", b"\x04", b"\x06", b"", b"\x16",
            b"\x1bE", b"\x1bU",
        ];
        for (index, text) in small.iter().enumerate() {
            let at = (LARGE_KEYS * LARGE) as usize + index * SMALL as usize;
            table[at..at + text.len()].copy_from_slice(text);
        }
        for (offset, byte) in (self.keys.offset..).zip(table) {
            reached(bus.write_byte(GuestAddr(offset), byte))?;
        }
        Ok(())
    }

    // ---- Characters for a program ----

    /// The next character that a key has left, or `None`.
    pub fn pending(&self, bus: &mut RamBus) -> Step<Option<u8>> {
        let byte = reached(bus.read_byte(GuestAddr(self.pending.offset)))?;
        Ok((byte != 0).then_some(byte))
    }

    pub fn forget(&self, bus: &mut RamBus) -> Step {
        reached(bus.write_byte(GuestAddr(self.pending.offset), 0))
    }

    /// Take the character [`Self::pending`] shows.
    pub fn take(&self, bus: &mut RamBus) -> Step {
        let first = self.pending.offset;
        for at in first..first + LARGE - 1 {
            let next = reached(bus.read_byte(GuestAddr(at + 1)))?;
            reached(bus.write_byte(GuestAddr(at), next))?;
        }
        reached(bus.write_byte(GuestAddr(first + LARGE - 1), 0))
    }

    /// Keep the characters a word of the key buffer is for the console. There
    /// may be none. `shifts` are the shift keys that are held now, not when
    /// the key went down; only the function keys ask.
    pub fn press(&self, bus: &mut RamBus, word: u16, shifts: u8) -> Step {
        let [key, low] = word.to_be_bytes();
        let mut text = Vec::new();
        if low != 0 {
            text.push(low);
        } else if let Some(number) = key_number(key, shifts) {
            let (at, length) = self.place(number);
            let mut index = 0;
            while index < length {
                match reached(bus.read_byte(GuestAddr(at + index)))? {
                    LABEL if index == 0 => {
                        index = LABEL_LENGTH;
                        continue;
                    }
                    0 => break,
                    byte => text.push(byte),
                }
                index += 1;
            }
        }
        text.resize(LARGE as usize, 0);
        for (at, byte) in (self.pending.offset..).zip(text) {
            reached(bus.write_byte(GuestAddr(at), byte))?;
        }
        Ok(())
    }

    /// Where the definition of key 1 to 32 is, and its size.
    fn place(&self, number: u32) -> (u32, u32) {
        let index = number - 1;
        match index.checked_sub(LARGE_KEYS) {
            None => (self.keys.offset + index * LARGE, LARGE),
            Some(small) => (self.keys.offset + LARGE_KEYS * LARGE + small * SMALL, SMALL),
        }
    }

    /// `_FNCKEY`: copy a definition, or all with number 0, from the guest's
    /// buffer (with anything in the high byte) or to it.
    pub fn define(
        &self,
        bus: &mut RamBus,
        screen: &TextScreen,
        number: u16,
        buffer: u32,
    ) -> Step<u32> {
        let [set, number] = number.to_be_bytes();
        let (at, length) = match u32::from(number) {
            0 => (self.keys.offset, TABLE),
            number @ 1..=32 => self.place(number),
            _ => return Ok(REFUSED),
        };
        for offset in 0..length {
            let (table, other) = (at + offset, buffer.wrapping_add(offset));
            let (from, to) = if set != 0 {
                (other, table)
            } else {
                (table, other)
            };
            let byte = reached(bus.read_byte(GuestAddr(from)))?;
            reached(bus.write_byte(GuestAddr(to), byte))?;
        }
        if set != 0 && self.row_use(bus)? <= SHIFTED_KEYS {
            self.show_row(bus, screen)?;
        }
        Ok(0)
    }

    // ---- The screen ----

    fn row_use(&self, bus: &mut RamBus) -> Step<u8> {
        read_u8(bus, GuestAddr(0), &self.row_use)
    }

    /// Row 31 as its use asks.
    fn show_row(&self, bus: &mut RamBus, screen: &TextScreen) -> Step {
        let how = self.row_use(bus)?;
        screen.with_cursor_off(bus, |bus| {
            screen.clear_key_row(bus)?;
            if how > SHIFTED_KEYS {
                return Ok(());
            }
            let first = if how == SHIFTED_KEYS { 11 } else { 1 };
            let mut texts = Vec::new();
            for number in first..first + 10 {
                let (at, _) = self.place(number);
                let mut text = [0; LABEL_LENGTH as usize];
                for (offset, byte) in (at..).zip(&mut text) {
                    *byte = reached(bus.read_byte(GuestAddr(offset)))?;
                }
                if text[0] == LABEL {
                    text[0] = b' ';
                }
                texts.push(text);
            }
            screen.draw_key_row(bus, &texts, how == SHIFTED_KEYS)
        })
    }

    /// `_CONCTRL` 14: how row 31 is used. Making it a row like the others, or
    /// ending that, gives the console the whole screen again.
    pub fn use_row(&self, bus: &mut RamBus, screen: &TextScreen, how: u16) -> Step<u32> {
        let before = self.row_use(bus)?;
        let how = match how {
            0..=3 => how as u8,
            _ => return Ok(before.into()),
        };
        write_u8(bus, GuestAddr(0), &self.row_use, how)?;
        if (before == TEXT_ROW) != (how == TEXT_ROW) {
            screen.set_region(bus, 0, last_row(how))?;
        }
        if how != TEXT_ROW || before != TEXT_ROW {
            self.show_row(bus, screen)?;
        }
        Ok(before.into())
    }

    /// `_CONCTRL` 15: the first row of the console and how many it has. As on
    /// M0, the end of the two is what has to fit, in 16 bits.
    pub fn region(
        &self,
        bus: &mut RamBus,
        screen: &TextScreen,
        first: u16,
        rows: u16,
    ) -> Step<u32> {
        if first.wrapping_add(rows) > last_row(self.row_use(bus)?) + 1 {
            return Ok(REFUSED);
        }
        screen.set_region(bus, first, rows.wrapping_sub(1))?;
        Ok(0)
    }

    /// `_CONCTRL` 16: the size of the screen and its graphics.
    pub fn show_screen(&self, bus: &mut RamBus, screen: &TextScreen, mode: u16) -> Step<u32> {
        let before = read_u8(bus, GuestAddr(0), &self.screen)?;
        if mode == ASK {
            return Ok(before.into());
        }
        let Some((size, graphics)) = SCREENS.get(usize::from(mode)) else {
            return Ok(before.into());
        };
        write_u8(bus, GuestAddr(0), &self.screen, mode as u8)?;
        screen.change_mode(bus, *size, *graphics)?;
        let how = self.row_use(bus)?;
        screen.set_region(bus, 0, last_row(how))?;
        if how <= EMPTY_ROW {
            self.show_row(bus, screen)?;
        }
        Ok(before.into())
    }
}

/// The last row of the console when all of the screen is its own.
fn last_row(how: u8) -> u16 {
    if how == TEXT_ROW {
        31
    } else {
        30
    }
}

/// Which definition a key without a character of its own has.
fn key_number(key: u8, shifts: u8) -> Option<u32> {
    let number = match key {
        0x38 => 21,
        0x39 => 22,
        0x5E => 23,
        0x37 => 24,
        0x3C => 25,
        0x3B => 26,
        0x3D => 27,
        0x3E => 28,
        0x3F => 29,
        0x54 => 30,
        0x36 => 31,
        0x3A => 32,
        0x63..=0x6C => {
            let key = u32::from(key - 0x63);
            return match shifts & (SHIFT_HELD | CTRL_HELD) {
                0 => Some(1 + key),
                SHIFT_HELD => Some(11 + key),
                _ => None,
            };
        }
        _ => return None,
    };
    Some(number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use xnr_types::AddressMask;

    /// What the keys give before a program defines them is chosen for
    /// M3, and no guest that runs on M0 compares it (reports/p4-s2.md).
    #[test]
    fn keys_have_their_characters_at_the_start() {
        let mut bus = RamBus::new(0x1_0000, AddressMask::MC68000);
        let console = Console::new(&Layouts::builtin().unwrap()).unwrap();
        console.start(&mut bus).unwrap();
        let mut typed = |key: u16, shifts| {
            console.press(&mut bus, key << 8, shifts).unwrap();
            let mut text = Vec::new();
            while let Some(byte) = console.pending(&mut bus).unwrap() {
                text.push(byte);
                console.take(&mut bus).unwrap();
            }
            text
        };
        for (key, text) in [
            (0x3C, &b"\x01"[..]),
            (0x3E, b"\x06"),
            (0x3B, b"\x13"),
            (0x3D, b"\x04"),
            (0x38, b"\x05"),
            (0x39, b"\x17"),
            (0x37, b"\x07"),
            (0x3F, b""),
            (0x63, b"\x1bS"),
            (0x6C, b"\x1bZ"),
        ] {
            assert_eq!(typed(key, 0), text, "{key:x}");
        }
        assert_eq!(typed(0x63, SHIFT_HELD), b"");
    }
}
