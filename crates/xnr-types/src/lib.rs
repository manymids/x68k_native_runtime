//! Types shared by every XNR crate. No dependency on CPU, GUI or host OS (ARCH-001).

pub mod keep;
mod pace;

pub use pace::Pace;

/// A guest physical address as seen on the 68000 bus.
///
/// The value is kept as the full 32-bit register value; [`GuestAddr::on_bus`] applies the
/// profile's address mask. Human68k stores tags in the upper byte of pointers, so the mask
/// must not be wider than the real bus (MEM-001).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GuestAddr(pub u32);

/// A length in bytes inside the guest address space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GuestLen(pub u32);

impl GuestAddr {
    pub fn on_bus(self, mask: AddressMask) -> GuestAddr {
        GuestAddr(self.0 & mask.0)
    }

    /// Checked addition that refuses to wrap past the top of the 32-bit space.
    pub fn checked_add(self, len: GuestLen) -> Option<GuestAddr> {
        self.0.checked_add(len.0).map(GuestAddr)
    }
}

/// Address mask of a machine profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddressMask(pub u32);

impl AddressMask {
    /// MC68000: 24 address lines.
    pub const MC68000: AddressMask = AddressMask(0x00FF_FFFF);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tagged_pointer_maps_to_low_24_bits_on_68000() {
        assert_eq!(
            GuestAddr(0x0300_679E).on_bus(AddressMask::MC68000),
            GuestAddr(0x0000_679E)
        );
    }

    #[test]
    fn checked_add_rejects_wrap() {
        assert_eq!(GuestAddr(0xFFFF_FFF0).checked_add(GuestLen(0x10)), None);
        assert_eq!(
            GuestAddr(0x1000).checked_add(GuestLen(0x10)),
            Some(GuestAddr(0x1010))
        );
    }
}
