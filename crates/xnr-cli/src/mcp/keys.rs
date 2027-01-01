//! The names of keys: those the other ARCL servers have, and those of the keys
//! that only an X68000 has.

use std::collections::BTreeMap;

const SHIFT: u8 = 0x70;

const KEYS: [(&str, u8); 74] = [
    ("escape", 0x01),
    ("minus", 0x0C),
    ("caret", 0x0D),
    ("backslash", 0x0E),
    ("yen", 0x0E),
    ("backspace", 0x0F),
    ("tab", 0x10),
    ("at", 0x1B),
    ("leftbracket", 0x1C),
    ("return", 0x1D),
    ("enter", 0x1D),
    ("semicolon", 0x27),
    ("colon", 0x28),
    ("rightbracket", 0x29),
    ("comma", 0x31),
    ("period", 0x32),
    ("slash", 0x33),
    ("underscore", 0x34),
    ("space", 0x35),
    ("home", 0x36),
    ("delete", 0x37),
    ("rollup", 0x38),
    ("pagedown", 0x38),
    ("rolldown", 0x39),
    ("pageup", 0x39),
    ("undo", 0x3A),
    ("left", 0x3B),
    ("up", 0x3C),
    ("right", 0x3D),
    ("down", 0x3E),
    ("clr", 0x3F),
    ("kp_divide", 0x40),
    ("kp_multiply", 0x41),
    ("kp_minus", 0x42),
    ("kp7", 0x43),
    ("kp8", 0x44),
    ("kp9", 0x45),
    ("kp_plus", 0x46),
    ("kp4", 0x47),
    ("kp5", 0x48),
    ("kp6", 0x49),
    ("kp_equals", 0x4A),
    ("kp1", 0x4B),
    ("kp2", 0x4C),
    ("kp3", 0x4D),
    ("kp_enter", 0x4E),
    ("kp0", 0x4F),
    ("kp_comma", 0x50),
    ("kp_period", 0x51),
    ("symbol", 0x52),
    ("register", 0x53),
    ("help", 0x54),
    ("xf1", 0x55),
    ("xf2", 0x56),
    ("xf3", 0x57),
    ("xf4", 0x58),
    ("xf5", 0x59),
    ("kana", 0x5A),
    ("romaji", 0x5B),
    ("code", 0x5C),
    ("capslock", 0x5D),
    ("insert", 0x5E),
    ("hiragana", 0x5F),
    ("zenkaku", 0x60),
    ("break", 0x61),
    ("copy", 0x62),
    ("shift", SHIFT),
    ("lshift", SHIFT),
    ("rshift", SHIFT),
    ("ctrl", 0x71),
    ("lctrl", 0x71),
    ("rctrl", 0x71),
    ("opt1", 0x72),
    ("opt2", 0x73),
];

/// The keys of characters from 1, Q, A and Z on, one after the other.
const ROWS: [(u8, &str, &str); 4] = [
    (0x02, "1234567890-^\\", "!\"#$%&'() =~|"),
    (0x11, "qwertyuiop@[", "QWERTYUIOP`{"),
    (0x1E, "asdfghjkl;:]", "ASDFGHJKL+*}"),
    (0x2A, "zxcvbnm,./", "ZXCVBNM<>?"),
];

/// The number of a key by its name.
pub fn number(name: &str) -> Option<u8> {
    if let [byte @ (b'a'..=b'z' | b'0'..=b'9')] = name.as_bytes() {
        return typed((*byte).into()).map(|(key, _)| key);
    }
    let digits = name
        .strip_prefix('f')
        .filter(|rest| !rest.starts_with(['0', '+']));
    if let Some(number @ 1..=10) = digits.and_then(|digits| digits.parse::<u8>().ok()) {
        return Some(0x62 + number);
    }
    KEYS.iter()
        .find(|(known, _)| *known == name)
        .map(|(_, number)| *number)
}

/// Other names of keys, and the name that ARCL v0.6 gives each (12.6).
const ALIASES: [(&str, &str); 9] = [
    ("enter", "return"),
    ("esc", "escape"),
    ("bs", "backspace"),
    ("ins", "insert"),
    ("del", "delete"),
    ("yen", "backslash"),
    // There is no `=` key. This is the one to the right of `-`.
    ("equal", "caret"),
    ("pagedown", "rollup"),
    ("pageup", "rolldown"),
];

/// The name of a key as ARCL v0.6 writes it, whatever its case, and its
/// number: `Enter` is `return`.
pub fn canonical(name: &str) -> Option<(String, u8)> {
    let lower = name.to_ascii_lowercase();
    let known = ALIASES.iter().find(|(alias, _)| *alias == lower);
    let lower = known.map_or(lower, |(_, canonical)| (*canonical).to_string());
    number(&lower).map(|number| (lower, number))
}

/// The name of a key by its number.
fn name(number: u8) -> Option<String> {
    let plain = (b'a'..=b'z').chain(b'0'..=b'9').map(char::from);
    let plain = plain.map(String::from);
    let plain = plain.chain((1..=10).map(|key| format!("f{key}")));
    let known = KEYS.iter().map(|(name, _)| (*name).to_string());
    plain
        .chain(known)
        .find(|name| self::number(name) == Some(number))
        .and_then(|name| canonical(&name))
        .map(|(name, _)| name)
}

/// The key for a character, and whether SHIFT is down with it.
pub fn typed(char: char) -> Option<(u8, bool)> {
    match char {
        '\n' => return Some((0x1D, false)),
        '\t' => return Some((0x10, false)),
        ' ' => return Some((0x35, false)),
        '_' => return Some((0x34, true)),
        _ => {}
    }
    ROWS.iter().find_map(|(first, plain, shifted)| {
        let place = |row: &str| row.chars().position(|known| known == char);
        let found = place(plain).map(|at| (at, false));
        let (at, shift) = found.or_else(|| place(shifted).map(|at| (at, true)))?;
        Some((first + at as u8, shift))
    })
}

/// What is held, as the machine was told.
#[derive(Default)]
pub struct Held {
    /// By name, so that two names of one key are two hands.
    pub keys: BTreeMap<String, u8>,
    pub pads: [u8; 2],
    pub buttons: u8,
}

impl Held {
    /// As [`xnr_kernel::Running::held`] gives it.
    pub fn of((down, pads, buttons): (u128, [u8; 2], u8)) -> Self {
        let numbers = (0..0x80).filter(|number| down & 1 << number != 0);
        let keys = numbers.filter_map(|number| Some((name(number)?, number)));
        Self {
            keys: keys.collect(),
            pads,
            buttons,
        }
    }

    pub fn is_down(&self, number: u8) -> bool {
        self.keys.values().any(|held| *held == number)
    }
}

pub const PAD: [(&str, u8); 6] = [
    ("up", 0x01),
    ("down", 0x02),
    ("left", 0x04),
    ("right", 0x08),
    // 8255 port A: bit 5 is trigger A (JS6), bit 6 is trigger B (JS7).
    ("a", 0x20),
    ("b", 0x40),
];

pub const BUTTONS: [(&str, u8); 2] = [("left", 1), ("right", 2)];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_numbers_of_the_keyboard() {
        let known = [
            ("a", 0x1E),
            ("1", 0x02),
            ("0", 0x0B),
            ("p", 0x1A),
            ("z", 0x2A),
            ("f1", 0x63),
            ("f10", 0x6C),
            ("return", 0x1D),
            ("rollup", 0x38),
            ("rolldown", 0x39),
            ("left", 0x3B),
            ("up", 0x3C),
            ("right", 0x3D),
            ("down", 0x3E),
        ];
        for (name, code) in known {
            assert_eq!(number(name), Some(code), "{name}");
        }
        for name in ["f0", "f11", "f01", "f+1", "A", "", "!", "f12"] {
            assert_eq!(number(name), None, "{name}");
        }
    }

    #[test]
    fn names_are_read_in_any_case_and_given_back_as_arcl_has_them() {
        for (name, want, code) in [
            ("A", "a", 0x1E),
            ("Return", "return", 0x1D),
            ("ENTER", "return", 0x1D),
            ("Esc", "escape", 0x01),
            ("bs", "backspace", 0x0F),
            ("Del", "delete", 0x37),
            ("INS", "insert", 0x5E),
            ("F10", "f10", 0x6C),
            ("XF1", "xf1", 0x55),
            ("Yen", "backslash", 0x0E),
        ] {
            assert_eq!(canonical(name), Some((want.to_string(), code)), "{name}");
        }
        assert_eq!(canonical("nokey"), None);
        assert_eq!(canonical(""), None);
    }

    #[test]
    fn every_character_of_ascii_has_a_key_of_its_own() {
        let mut keys: Vec<_> = (' '..='~').map(|char| typed(char).unwrap()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 95);
        assert_eq!(typed('+'), Some((0x27, true)));
        assert_eq!(typed('='), Some((0x0C, true)));
        assert_eq!(typed('/'), Some((0x33, false)));
        assert_eq!(typed('あ'), None);
    }
}
