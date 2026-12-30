//! What is held on the keyboard of the PC, as lines of an input log, as
//! windows/src/Keys.cs has it. A key is taken by its place: X11 gives the code
//! of evdev plus 8, which this turns into the scan code of set 1 that the
//! window of Windows uses, with [`EXTENDED`] added to the keys that came later.

use std::collections::BTreeMap;

/// Added to the scan code of a key that came later: the arrows and their neighbours.
pub const EXTENDED: u16 = 0x100;
const LEFT_SHIFT: u16 = 0x2A;
const RIGHT_SHIFT: u16 = 0x36;

/// The scan code of a key, from the keycode of the X server.
pub fn scan_of(keycode: u8) -> Option<u16> {
    let evdev = u16::from(keycode).checked_sub(8)?;
    Some(match evdev {
        // NUM LOCK, which the X68000 does not have: Pause is BREAK.
        69 => EXTENDED + 0x45,
        1..=88 => evdev,
        89 => 0x73,            // _ of a Japanese keyboard
        92 => 0x79,            // 変換
        93 => 0x70,            // カタカナ
        94 => 0x7B,            // 無変換
        96 => EXTENDED + 0x1C, // ENTER of the keypad
        97 => EXTENDED + 0x1D, // CTRL on the right
        98 => EXTENDED + 0x35, // / of the keypad
        102 => EXTENDED + 0x47,
        103 => EXTENDED + 0x48,
        104 => EXTENDED + 0x49,
        105 => EXTENDED + 0x4B,
        106 => EXTENDED + 0x4D,
        107 => EXTENDED + 0x4F,
        108 => EXTENDED + 0x50,
        109 => EXTENDED + 0x51,
        110 => EXTENDED + 0x52,
        111 => EXTENDED + 0x53,
        119 => 0x45, // Pause
        124 => 0x7D, // the yen of a Japanese keyboard
        _ => return None,
    })
}

/// F11, F12 and Scroll Lock, which the window keeps for itself.
pub const F11: u16 = 0x57;
pub const F12: u16 = 0x58;
pub const SCROLL_LOCK: u16 = 0x46;

/// The numbers of the X68000 by scan code.
fn number(scan: u16) -> Option<u8> {
    let number = match scan {
        0x01..=0x0D => scan,
        0x0E..=0x1C => scan + 1,
        0x1E..=0x28 => scan,
        0x2B => 0x29,
        0x2C..=0x35 => scan - 2,
        0x39 => 0x35,
        0x3B..=0x44 => scan - 0x3B + 0x63,
        0x3A => 0x5D,
        LEFT_SHIFT | RIGHT_SHIFT => 0x70,
        0x1D => 0x71,
        0x73 => 0x34,
        0x7D => 0x0E,
        0x37 => 0x41,
        0x4A => 0x42,
        0x4E => 0x46,
        0x47 => 0x43,
        0x48 => 0x44,
        0x49 => 0x45,
        0x4B => 0x47,
        0x4C => 0x48,
        0x4D => 0x49,
        0x4F => 0x4B,
        0x50 => 0x4C,
        0x51 => 0x4D,
        0x52 => 0x4F,
        0x53 => 0x51,
        0x45 => 0x61,
        _ => match scan.checked_sub(EXTENDED)? {
            0x1D => 0x71,
            0x35 => 0x40,
            0x1C => 0x4E,
            0x47 => 0x36,
            0x53 => 0x37,
            0x52 => 0x5E,
            0x51 => 0x38,
            0x49 => 0x39,
            0x4F => 0x3A,
            0x4B => 0x3B,
            0x48 => 0x3C,
            0x4D => 0x3D,
            0x50 => 0x3E,
            _ => return None,
        },
    };
    Some(number as u8)
}

/// The stick of port 0 for those who hold it on the keyboard.
fn stick(scan: u16) -> Option<&'static str> {
    Some(match scan {
        0x148 => "up",
        0x150 => "down",
        0x14B => "left",
        0x14D => "right",
        0x2C => "a",
        0x2D => "b",
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Key(u8),
    Switch(&'static str),
}

/// The keys that are down, and the lines that tell of them.
#[derive(Default)]
pub struct Keys {
    held: BTreeMap<u16, Held>,
    /// Whether the arrows, Z and X are the stick.
    pub stick_is_keys: bool,
}

impl Keys {
    /// A key goes down, maybe again while it is held. The lines to say.
    pub fn down(&mut self, scan: u16) -> Vec<String> {
        let mut said = Vec::new();
        let (what, again) = match self.held.get(&scan) {
            Some(&what) => (what, true),
            None => {
                let what = match (self.stick_is_keys, stick(scan), number(scan)) {
                    (true, Some(name), _) => Held::Switch(name),
                    (_, _, Some(number)) => Held::Key(number),
                    _ => return said,
                };
                // Two keys of the PC may be one of the X68000.
                let again = self.held.values().any(|&one| one == what);
                self.held.insert(scan, what);
                (what, again)
            }
        };
        match what {
            // Those that are only held say so once.
            Held::Key(number) if !again || number < 0x5A => {
                said.push(format!("press key {number:02x}"))
            }
            Held::Switch(_) if !again => said.push(self.stick_line()),
            _ => {}
        }
        said
    }

    pub fn up(&mut self, scan: u16) -> Vec<String> {
        let Some(what) = self.held.remove(&scan) else {
            return Vec::new();
        };
        match what {
            Held::Switch(_) => vec![self.stick_line()],
            Held::Key(number) if !self.held.values().any(|&one| one == what) => {
                vec![format!("release key {number:02x}")]
            }
            Held::Key(_) => Vec::new(),
        }
    }

    /// Lets go of all, for when the window no longer hears the keys.
    pub fn release(&mut self) -> Vec<String> {
        let scans: Vec<u16> = self.held.keys().copied().collect();
        scans.into_iter().flat_map(|scan| self.up(scan)).collect()
    }

    fn stick_line(&self) -> String {
        let mut names: Vec<&str> = self
            .held
            .values()
            .filter_map(|one| match one {
                Held::Switch(name) => Some(*name),
                Held::Key(_) => None,
            })
            .collect();
        names.sort_unstable();
        names.dedup();
        let mut line = String::from("joystick 0");
        for name in names {
            line.push(' ');
            line.push_str(name);
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_go_by_their_places_as_on_windows() {
        // A is evdev 30, keycode 38.
        assert_eq!(scan_of(38), Some(0x1E));
        assert_eq!(number(0x1E), Some(0x1E));
        // RETURN, SPACE, F1, the up arrow and the yen.
        assert_eq!(number(scan_of(28 + 8).unwrap()), Some(0x1D));
        assert_eq!(number(scan_of(57 + 8).unwrap()), Some(0x35));
        assert_eq!(number(scan_of(59 + 8).unwrap()), Some(0x63));
        assert_eq!(number(scan_of(103 + 8).unwrap()), Some(0x3C));
        assert_eq!(number(scan_of(124 + 8).unwrap()), Some(0x0E));
        // Pause is BREAK, and NUM LOCK is nothing.
        assert_eq!(number(scan_of(119 + 8).unwrap()), Some(0x61));
        assert_eq!(number(scan_of(69 + 8).unwrap()), None);
    }

    #[test]
    fn a_key_goes_down_and_up_once_and_comes_again_while_held() {
        let mut keys = Keys::default();
        assert_eq!(keys.down(0x1E), ["press key 1e"]);
        assert_eq!(keys.down(0x1E), ["press key 1e"]);
        assert_eq!(keys.up(0x1E), ["release key 1e"]);
        assert!(keys.up(0x1E).is_empty());
        // SHIFT is only held.
        assert_eq!(keys.down(LEFT_SHIFT), ["press key 70"]);
        assert!(keys.down(LEFT_SHIFT).is_empty());
        assert!(keys.down(RIGHT_SHIFT).is_empty());
        assert!(keys.up(LEFT_SHIFT).is_empty());
        assert_eq!(keys.up(RIGHT_SHIFT), ["release key 70"]);
    }

    #[test]
    fn the_arrows_can_be_the_stick() {
        let mut keys = Keys {
            stick_is_keys: true,
            ..Keys::default()
        };
        assert_eq!(keys.down(0x148), ["joystick 0 up"]);
        assert_eq!(keys.down(0x2C), ["joystick 0 a up"]);
        assert!(keys.down(0x2C).is_empty());
        assert_eq!(keys.release(), ["joystick 0 up", "joystick 0"]);
    }
}
