//! The interrupts of the I/O controller (`$E9C001`, `$E9C003`): of the floppy
//! controller, the drives, the hard disk and the printer.
//!
//! Only the floppy controller ever asks. There is no hard disk and no printer.
//! Written from "Inside X68000" and the technical data book. What comes from
//! where, and what they leave open, is in `docs/device-sources.md`, under the
//! fifth rewriting.

/// Of the floppy controller, in the state and in the permissions.
const FDC_STATE: u8 = 0x80;
const FDC_ALLOWED: u8 = 0x04;
const PERMISSIONS: u8 = 0x0F;
/// The low bits of the vector say who asks. 0 is the floppy controller.
const VECTOR: u8 = 0xFC;

#[derive(Debug, Clone)]
pub struct Ioc {
    allowed: u8,
    vector: u8,
    /// The line of the floppy controller is high.
    fdc_line: bool,
    /// And the CPU has not been told of it.
    fdc_asks: bool,
}

xnr_types::keep!(Ioc {
    allowed,
    vector,
    fdc_line,
    fdc_asks,
});

impl Default for Ioc {
    /// With the vectors of Human68k, since a program can begin without the ROM.
    fn default() -> Self {
        Self {
            allowed: 0,
            vector: 0x60,
            fdc_line: false,
            fdc_asks: false,
        }
    }
}

impl Ioc {
    pub fn read(&self, address: u32) -> u8 {
        match address & 3 {
            // Without a printer bit 5 stays 0: it is not ready.
            1 if self.fdc_line => FDC_STATE | self.allowed,
            1 => self.allowed,
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, address: u32, value: u8) {
        match address & 3 {
            1 => self.allowed = value & PERMISSIONS,
            3 => self.vector = value & VECTOR,
            _ => {}
        }
    }

    /// The line of the floppy controller goes up, or down.
    pub fn set_fdc(&mut self, high: bool) {
        self.fdc_line = high;
        self.fdc_asks = high;
    }

    /// The vector of the first device.
    pub fn vector(&self) -> u8 {
        self.vector
    }

    pub fn has_interrupt(&self) -> bool {
        self.fdc_asks && self.allowed & FDC_ALLOWED != 0
    }

    /// The line may stay high, but it does not ask again.
    pub fn acknowledge(&mut self) -> Option<u8> {
        self.has_interrupt().then(|| {
            self.fdc_asks = false;
            self.vector
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: u32 = 0x00E9_C001;
    const VECTORS: u32 = 0x00E9_C003;

    #[test]
    fn the_state_is_seen_without_permission() {
        let mut ioc = Ioc::default();
        assert_eq!((ioc.read(STATE), ioc.read(VECTORS)), (0, 0xFF));
        ioc.write(STATE, 0xFB);
        ioc.set_fdc(true);
        assert_eq!(ioc.read(STATE), 0x8B);
        assert_eq!((ioc.has_interrupt(), ioc.acknowledge()), (false, None));
        ioc.write(STATE, 0x04);
        assert!(ioc.has_interrupt());
        ioc.set_fdc(false);
        assert_eq!((ioc.read(STATE), ioc.has_interrupt()), (4, false));
    }

    #[test]
    fn one_rise_asks_once() {
        let mut ioc = Ioc::default();
        ioc.write(STATE, 4);
        ioc.write(VECTORS, 0x87);
        ioc.set_fdc(true);
        assert_eq!(ioc.acknowledge(), Some(0x84));
        assert_eq!((ioc.acknowledge(), ioc.read(STATE)), (None, 0x84));
        ioc.set_fdc(true);
        assert_eq!(ioc.acknowledge(), Some(0x84));
    }
}
