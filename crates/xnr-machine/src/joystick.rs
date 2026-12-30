//! The two joystick ports, on ports A and B of the 8255 (`$E9A001`, `$E9A003`).
//!
//! Written from "Inside X68000". What comes from where is in
//! `docs/device-sources.md`.

/// The contacts of a stick. Bits 4 and 7 are pulled up and have none.
const CONTACTS: u8 = 0x6F;

/// What is held on each port, 1 for a closed contact.
#[derive(Debug, Clone, Copy, Default)]
pub struct Joysticks {
    held: [u8; 2],
}

xnr_types::keep!(Joysticks { held });

impl Joysticks {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Bits 0 to 3 are up, down, left and right, 5 and 6 the two buttons.
    pub fn hold(&mut self, port: usize, held: u8) {
        if let Some(stick) = self.held.get_mut(port) {
            *stick = held & CONTACTS;
        }
    }

    /// A closed contact pulls its line to 0.
    #[must_use]
    pub fn read(&self, port: usize) -> u8 {
        !self.held.get(port).copied().unwrap_or_default()
    }

    pub fn release_all(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_contact_reads_0() {
        let mut sticks = Joysticks::new();
        assert_eq!(sticks.read(0), 0xFF);
        sticks.hold(0, 0x21);
        sticks.hold(1, 0x4C);
        assert_eq!((sticks.read(0), sticks.read(1)), (0xDE, 0xB3));
        sticks.release_all();
        assert_eq!((sticks.read(0), sticks.read(1)), (0xFF, 0xFF));
    }

    #[test]
    fn two_lines_have_no_contact_and_other_ports_do_not_exist() {
        let mut sticks = Joysticks::new();
        sticks.hold(0, 0xFF);
        sticks.hold(2, 0xFF);
        sticks.hold(usize::MAX, 0xFF);
        assert_eq!(sticks.read(0), 0x90);
        assert_eq!((sticks.read(1), sticks.read(2)), (0xFF, 0xFF));
    }
}
