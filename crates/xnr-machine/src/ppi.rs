//! The 8255 (`$E9A001`–`$E9A007`): the two joysticks on ports A and B, and on port C
//! what steers them and the ADPCM.
//!
//! Written from the data sheet of the 82C55A and "Inside X68000". What comes from
//! where, and what they leave open, is in `docs/device-sources.md`, under the
//! fifth rewriting.

use crate::joystick::Joysticks;

// The control word.
const MODE_SET: u8 = 0x80;
const A_IN: u8 = 0x10;
const C_HIGH_IN: u8 = 0x08;
const B_IN: u8 = 0x02;
const C_LOW_IN: u8 = 0x01;

/// The two buttons of joystick 1, which port C can press.
const BUTTONS: u8 = 0x60;

#[derive(Debug, Clone)]
pub struct Ppi {
    control: u8,
    /// What the program put on ports A, B and C.
    output: [u8; 3],
}

xnr_types::keep!(Ppi { control, output });

impl Default for Ppi {
    /// A program can begin without the ROM: the sticks work, and the ADPCM is
    /// silent on both sides and has 15.6 kHz.
    fn default() -> Self {
        Self {
            control: MODE_SET | A_IN | B_IN,
            output: [0, 0, 0x0B],
        }
    }
}

impl Ppi {
    /// The lines of port C. Those that go in are pulled up.
    pub fn port_c(&self) -> u8 {
        let mut free = 0;
        if self.control & C_HIGH_IN != 0 {
            free |= 0xF0;
        }
        if self.control & C_LOW_IN != 0 {
            free |= 0x0F;
        }
        self.output[2] | free
    }

    fn stick(&self, sticks: &Joysticks, port: usize) -> u8 {
        let port_c = self.port_c();
        let lines = if port_c >> (4 + port) & 1 == 0 {
            sticks.read(port)
        } else {
            0xFF
        };
        if port == 0 {
            lines & !(port_c >> 1 & BUTTONS)
        } else {
            lines
        }
    }

    pub fn read(&self, address: u32, sticks: &Joysticks) -> u8 {
        match address & 7 {
            1 if self.control & A_IN != 0 => self.stick(sticks, 0),
            1 => self.output[0],
            3 if self.control & B_IN != 0 => self.stick(sticks, 1),
            3 => self.output[1],
            5 => self.port_c(),
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, address: u32, value: u8) {
        match address & 7 {
            at @ (1 | 3 | 5) => self.output[at as usize / 2] = value,
            7 if value & MODE_SET != 0 => {
                self.control = value;
                self.output = [0; 3];
            }
            7 => {
                let bit = 1 << (value >> 1 & 7);
                if value & 1 != 0 {
                    self.output[2] |= bit;
                } else {
                    self.output[2] &= !bit;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: u32 = 0x00E9_A001;
    const B: u32 = 0x00E9_A003;
    const C: u32 = 0x00E9_A005;
    const CONTROL: u32 = 0x00E9_A007;

    #[test]
    fn port_c_is_set_bit_by_bit_or_at_once() {
        let (mut ppi, sticks) = (Ppi::default(), Joysticks::new());
        ppi.write(C, 0x0A);
        for bit in 0..8 {
            ppi.write(CONTROL, bit << 1 | 1);
            assert_eq!(ppi.read(C, &sticks), 0x0A | 1 << bit);
            ppi.write(CONTROL, bit << 1);
            assert_eq!(ppi.read(C, &sticks), 0x0A & !(1 << bit));
            ppi.write(C, 0x0A);
        }
        assert_eq!(ppi.read(CONTROL, &sticks), 0xFF);
        assert_eq!(ppi.read(C - 1, &sticks), 0xFF);
        assert_eq!(ppi.read(C + 8, &sticks), 0x0A);
    }

    #[test]
    fn a_new_mode_clears_what_goes_out() {
        let (mut ppi, sticks) = (Ppi::default(), Joysticks::new());
        ppi.write(C, 0xFF);
        ppi.write(CONTROL, 0x92);
        assert_eq!(ppi.port_c(), 0);
        ppi.write(CONTROL, 0x93);
        assert_eq!(ppi.port_c(), 0x0F);
        ppi.write(CONTROL, 0x9A);
        assert_eq!(ppi.port_c(), 0xF0);
        ppi.write(CONTROL, 0x80);
        ppi.write(A, 0x12);
        ppi.write(B, 0x34);
        assert_eq!((ppi.read(A, &sticks), ppi.read(B, &sticks)), (0x12, 0x34));
    }

    #[test]
    fn port_c_silences_a_stick_and_presses_its_buttons() {
        let (mut ppi, mut sticks) = (Ppi::default(), Joysticks::new());
        assert_eq!(ppi.port_c(), 0x0B);
        sticks.hold(0, 0x01);
        sticks.hold(1, 0x22);
        let read = |ppi: &Ppi| (ppi.read(A, &sticks), ppi.read(B, &sticks));
        assert_eq!(read(&ppi), (0xFE, 0xDD));
        ppi.write(C, 0x10);
        assert_eq!(read(&ppi), (0xFF, 0xDD));
        ppi.write(C, 0x20);
        assert_eq!(read(&ppi), (0xFE, 0xFF));
        // Button A is bit 5 and button B is bit 6.
        ppi.write(C, 0x40);
        assert_eq!(read(&ppi), (0xDE, 0xDD));
        ppi.write(C, 0x80);
        assert_eq!(read(&ppi), (0xBE, 0xDD));
    }
}
