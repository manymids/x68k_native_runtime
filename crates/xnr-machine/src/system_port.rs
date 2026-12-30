//! The system port (`$E8E000`): contrast, the display, the keyboard, and the lock
//! of the SRAM.
//!
//! Written from "Inside X68000", the technical data book and the service manual.
//! What comes from where, and what they leave open, is in
//! `docs/device-sources.md`, under the fifth rewriting.

const CONTRAST: u32 = 0x1;
const DISPLAY: u32 = 0x3;
const KEYBOARD: u32 = 0x7;
const SPEED: u32 = 0xB;
const SRAM_LOCK: u32 = 0xD;

/// What opens the SRAM for writing. Everything else locks it.
const OPEN: u8 = 0x31;
/// The two shutters of the glasses.
const SHUTTERS: u8 = 0x03;
/// The choice between two dot clocks.
const DOT_CLOCK: u8 = 0x02;

#[derive(Debug, Clone)]
pub struct SystemPort {
    contrast: u8,
    shutters: u8,
    dot_clock: u8,
    sram_open: bool,
}

xnr_types::keep!(SystemPort {
    contrast,
    shutters,
    dot_clock,
    sram_open,
});

impl Default for SystemPort {
    /// With the contrast that Human68k uses, since a program can begin without
    /// the ROM.
    fn default() -> Self {
        Self {
            contrast: 14,
            shutters: 0,
            dot_clock: 0,
            sram_open: false,
        }
    }
}

impl SystemPort {
    /// 0 to 15.
    pub fn contrast(&self) -> u8 {
        self.contrast
    }

    pub fn sram_is_open(&self) -> bool {
        self.sram_open
    }

    /// `is_fast` is a CPU above 10 MHz. Bits without a meaning are 1.
    pub fn read(&self, address: u32, is_fast: bool) -> u8 {
        match address & 0xF {
            CONTRAST => 0xF0 | self.contrast,
            // Bit 3 is 0 for a display that is on, and bit 2 is the field.
            DISPLAY => 0xF0 | self.shutters,
            // Bit 3 is 1 for a keyboard that is there.
            KEYBOARD => !DOT_CLOCK | self.dot_clock,
            SPEED if is_fast => 0xFE,
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, address: u32, value: u8) {
        match address & 0xF {
            CONTRAST => self.contrast = value & 0x0F,
            DISPLAY => self.shutters = value & SHUTTERS,
            KEYBOARD => self.dot_clock = value & DOT_CLOCK,
            SRAM_LOCK => self.sram_open = value == OPEN,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x00E8_E000;

    #[test]
    fn each_register_gives_back_the_bits_it_has() {
        let mut port = SystemPort::default();
        assert_eq!(port.read(BASE + 1, false), 0xFE);
        for at in (1..16).step_by(2) {
            port.write(BASE + at, 0);
        }
        let read = |port: &SystemPort| [1, 3, 5, 7, 9].map(|at| port.read(BASE + at, false));
        assert_eq!(read(&port), [0xF0, 0xF0, 0xFF, 0xFD, 0xFF]);
        for at in (1..16).step_by(2) {
            port.write(BASE + at, 0xFF);
        }
        assert_eq!(read(&port), [0xFF, 0xF3, 0xFF, 0xFF, 0xFF]);
        assert_eq!(port.contrast(), 15);
        // The registers come again, and only at odd addresses.
        port.write(BASE + 0x11, 3);
        port.write(BASE, 9);
        assert_eq!((port.contrast(), port.read(BASE, false)), (3, 0xFF));
    }

    #[test]
    fn a_fast_machine_says_so() {
        let port = SystemPort::default();
        assert_eq!(port.read(BASE + 0xB, false), 0xFF);
        assert_eq!(port.read(BASE + 0xB, true), 0xFE);
    }

    #[test]
    fn only_one_value_opens_the_sram() {
        let mut port = SystemPort::default();
        assert!(!port.sram_is_open());
        for value in 0..=255 {
            port.write(BASE + 0xD, 0x31);
            assert!(port.sram_is_open());
            port.write(BASE + 0xD, value);
            assert_eq!(port.sram_is_open(), value == 0x31);
        }
    }
}
