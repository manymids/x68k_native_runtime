//! Host input: what a person does to the keyboard and the mouse.
//!
//! An event only reaches the virtual devices. The guest's interrupt routines
//! carry it to the IOCS work, so DOS, IOCS and a guest that reads the work see
//! one and the same buffer (IOCS-003).

use xnr_machine::RamBus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    /// X68000 key number, with bit 7 set for a release.
    Key(u8),
    /// Dots to the right and down.
    Move(i32, i32),
    /// Buttons that are down. Bit 0 is the left one and bit 1 the right one.
    Buttons(u8),
    /// The port, and what is held as [`RamBus::hold_joystick`] takes it.
    Joystick(usize, u8),
}

impl InputEvent {
    pub fn act(self, bus: &mut RamBus) {
        match self {
            Self::Key(code) => {
                bus.send_key(code);
            }
            Self::Move(across, down) => bus.move_mouse(across, down),
            Self::Buttons(buttons) => bus.press_mouse(buttons),
            Self::Joystick(port, held) => bus.hold_joystick(port, held),
        }
    }
}

/// Reads an input log, one event on a line:
///
/// ```text
/// press a 1e          key name for a reader, then the key number
/// release a 1e
/// move 20 -3
/// press-button left
/// release-button left
/// joystick 0 up a     all that is held now: up down left right a b
/// ```
#[derive(Debug, Default)]
pub struct InputLog {
    /// The mouse buttons that are down.
    buttons: u8,
}

/// A line of an input log that says nothing known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoEvent;

impl InputLog {
    /// `None` is a line with nothing on it.
    pub fn line(&mut self, line: &str) -> Result<Option<InputEvent>, NoEvent> {
        let words: Vec<_> = line.split_whitespace().collect();
        let key = |code: &str| {
            u8::from_str_radix(code, 16)
                .ok()
                .filter(|code| *code < 0x80)
        };
        let button = |name: &str| match name {
            "left" => Some(1),
            "right" => Some(2),
            _ => None,
        };
        let event = match words[..] {
            [] => return Ok(None),
            [first, ..] if first.starts_with('#') => return Ok(None),
            ["press", _, code] => key(code).map(InputEvent::Key),
            ["release", _, code] => key(code).map(|code| InputEvent::Key(code | 0x80)),
            ["move", across, down] => across
                .parse()
                .ok()
                .zip(down.parse().ok())
                .map(|(across, down)| InputEvent::Move(across, down)),
            ["press-button", name] => button(name).map(|bit| {
                self.buttons |= bit;
                InputEvent::Buttons(self.buttons)
            }),
            ["release-button", name] => button(name).map(|bit| {
                self.buttons &= !bit;
                InputEvent::Buttons(self.buttons)
            }),
            ["joystick", port @ ("0" | "1"), ref held @ ..] => held
                .iter()
                .try_fold(0, |all, name| Some(all | joystick_switch(name)?))
                .map(|held| InputEvent::Joystick(usize::from(port == "1"), held)),
            _ => None,
        };
        event.map(Some).ok_or(NoEvent)
    }
}

fn joystick_switch(name: &str) -> Option<u8> {
    Some(match name {
        "up" => 0x01,
        "down" => 0x02,
        "left" => 0x04,
        "right" => 0x08,
        // Trigger A is bit 5 (JS6) and trigger B bit 6 (JS7) of the 8255.
        "a" => 0x20,
        "b" => 0x40,
        _ => return None,
    })
}

/// The events of a whole log. `Err` has the number of the first line that is none.
pub fn parse_events(text: &str) -> Result<Vec<InputEvent>, usize> {
    let mut log = InputLog::default();
    let mut events = Vec::new();
    for (number, line) in (1usize..).zip(text.lines()) {
        events.extend(log.line(line).map_err(|NoEvent| number)?);
    }
    Ok(events)
}

/// What `tests/guest/input/input.x` reads back after it sets the clock: the
/// 24-hour bit, then a date and a time four times. The oracle's clock ignores
/// writes, so M0 and M3 are held to the values that were set: 1999-12-30 (a
/// Thursday) 22:30, 2000-02-29 (Tuesday) 18:30, 2026-12-17 (Thursday) 24:30 and
/// 1980-01-01 (Tuesday) 20:30. The third time is none: `_TIMEBCD` gives -1 for
/// it. What is read of that, `3F 7F 70`, was neither measured nor worked out:
/// it is what the chip of XNR makes of it.
#[cfg(test)]
pub const CLOCK_READINGS: [u8; 36] = [
    1, 0, 0, 0, 4, 0x19, 0x12, 0x30, 1, 0x22, 0x30, 0, 2, 0x20, 0x02, 0x29, 1, 0x18, 0x30, 0, 4,
    0x46, 0x12, 0x17, 1, 0x3F, 0x7F, 0x70, 2, 0x00, 0x01, 0x01, 1, 0x20, 0x30, 0,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_has_keys_moves_and_buttons() {
        let log = "# note\npress a 1e\nrelease a 1e\n\nmove 20 -3\npress-button left\n\
                   press-button right\nrelease-button left\njoystick 1 up b\njoystick 0\n";
        assert_eq!(
            parse_events(log),
            Ok(vec![
                InputEvent::Key(0x1E),
                InputEvent::Key(0x9E),
                InputEvent::Move(20, -3),
                InputEvent::Buttons(1),
                InputEvent::Buttons(3),
                InputEvent::Buttons(2),
                InputEvent::Joystick(1, 0x41),
                InputEvent::Joystick(0, 0),
            ])
        );
        assert_eq!(parse_events("move 1 2\npress a 9e\n"), Err(2));
        assert_eq!(parse_events("joystick 2 up"), Err(1));
        assert_eq!(parse_events("joystick 0 fire"), Err(1));
    }
}
