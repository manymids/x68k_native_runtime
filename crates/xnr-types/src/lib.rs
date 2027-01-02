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

/// The processor of the machine: the X68000's MC68000, or the MC68030,
/// MC68040 or MC68060 of an X68030 or an accelerator board.
///
/// The X68030 itself has an MC68EC030 (no MMU) with a socket for an MC68882.
/// The full MC68030, the MC68040 and the MC68060 are the CPUs of
/// accelerator boards. The numbers in [`CpuModel::mpu_number`] are what the
/// IOCS work keeps at `$0CBC`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CpuModel {
    /// MC68000. 24 address lines, no coprocessor interface.
    #[default]
    Mc68000,
    /// MC68EC030 as in the X68030: no MMU, no FPU.
    Mc68ec030,
    /// MC68EC030 with an MC68882 in the socket of the X68030.
    Mc68ec030Fpu,
    /// MC68030 with its MMU, and an MC68882.
    Mc68030,
    /// MC68040 with its MMU and FPU.
    Mc68040,
    /// MC68060 with no FPU and no MMU (an MC68EC060).
    Mc68060,
    /// The MC68060 of a 060turbo board: FPU, MMU, and the local memory of the
    /// board at `$10000000`.
    Mc060Turbo,
}

impl CpuModel {
    /// Every model, in the order of their names.
    pub const ALL: [CpuModel; 7] = [
        CpuModel::Mc68000,
        CpuModel::Mc68ec030,
        CpuModel::Mc68ec030Fpu,
        CpuModel::Mc68030,
        CpuModel::Mc68040,
        CpuModel::Mc68060,
        CpuModel::Mc060Turbo,
    ];

    /// The name that `--cpu` takes.
    pub fn name(self) -> &'static str {
        match self {
            CpuModel::Mc68000 => "68000",
            CpuModel::Mc68ec030 => "68ec030",
            CpuModel::Mc68ec030Fpu => "68ec030+fpu",
            CpuModel::Mc68030 => "68030",
            CpuModel::Mc68040 => "68040",
            CpuModel::Mc68060 => "68060",
            CpuModel::Mc060Turbo => "060turbo",
        }
    }

    /// The model of a name that `--cpu` takes, with a few other spellings.
    pub fn from_name(name: &str) -> Option<CpuModel> {
        let name = name.trim().to_ascii_lowercase();
        let name = name.strip_prefix("mc").unwrap_or(&name);
        Some(match name {
            "68000" | "000" | "x68000" => CpuModel::Mc68000,
            "68ec030" | "ec030" | "x68030" => CpuModel::Mc68ec030,
            "68ec030+fpu" | "68ec030+68882" | "x68030+fpu" => CpuModel::Mc68ec030Fpu,
            "68030" | "030" => CpuModel::Mc68030,
            "68040" | "040" => CpuModel::Mc68040,
            "68060" | "060" | "68ec060" | "ec060" => CpuModel::Mc68060,
            "060turbo" | "060-turbo" | "68060turbo" => CpuModel::Mc060Turbo,
            _ => return None,
        })
    }

    /// What the IOCS work keeps at `$0CBC`: 0 for the 68000, 3 for a 68030,
    /// 4 for a 68040, 6 for a 68060.
    pub fn mpu_number(self) -> u8 {
        match self {
            CpuModel::Mc68000 => 0,
            CpuModel::Mc68ec030 | CpuModel::Mc68ec030Fpu | CpuModel::Mc68030 => 3,
            CpuModel::Mc68040 => 4,
            CpuModel::Mc68060 | CpuModel::Mc060Turbo => 6,
        }
    }

    /// Whether floating-point instructions run on the CPU, not as F-line.
    pub fn has_fpu(self) -> bool {
        matches!(
            self,
            CpuModel::Mc68ec030Fpu | CpuModel::Mc68030 | CpuModel::Mc68040 | CpuModel::Mc060Turbo
        )
    }

    /// Whether the CPU has an MMU.
    pub fn has_mmu(self) -> bool {
        matches!(
            self,
            CpuModel::Mc68030 | CpuModel::Mc68040 | CpuModel::Mc060Turbo
        )
    }

    /// Whether the CPU drives 32 address lines. A 68000 drives 24.
    pub fn is_wide(self) -> bool {
        self != CpuModel::Mc68000
    }

    /// The clock in MHz that the machine has unless it is given one: 10 for
    /// the X68000, 25 for the X68030 and the 68030 and 68040 boards, 50 for
    /// the 68060.
    pub fn default_clock_mhz(self) -> u32 {
        match self {
            CpuModel::Mc68000 => 10,
            CpuModel::Mc68060 | CpuModel::Mc060Turbo => 50,
            _ => 25,
        }
    }

    /// Whether this is a 68060.
    pub fn is_060(self) -> bool {
        matches!(self, CpuModel::Mc68060 | CpuModel::Mc060Turbo)
    }

    /// Whether the board has local memory at [`LOCAL_MEMORY_BASE`].
    pub fn has_local_memory(self) -> bool {
        self == CpuModel::Mc060Turbo
    }

    /// The address mask of the CPU's own bus.
    pub fn address_mask(self) -> AddressMask {
        if self.is_wide() {
            AddressMask::FULL
        } else {
            AddressMask::MC68000
        }
    }
}

/// Address mask of a machine profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddressMask(pub u32);

impl AddressMask {
    /// MC68000: 24 address lines.
    pub const MC68000: AddressMask = AddressMask(0x00FF_FFFF);
    /// MC68030 and MC68040: 32 address lines.
    pub const FULL: AddressMask = AddressMask(0xFFFF_FFFF);
}

/// Where the local memory of a 060turbo board begins. The board decodes 29
/// address lines: what is not local memory is the 24-bit bus of the X68030.
pub const LOCAL_MEMORY_BASE: u32 = 0x1000_0000;

/// The address lines that a 060turbo board decodes.
pub const LOCAL_MEMORY_LINES: u32 = 0x1FFF_FFFF;

/// The sizes of local memory in MiB that a 060turbo board takes. 16 unless it
/// is given another.
pub const LOCAL_MEMORY_SIZES: [u32; 4] = [16, 32, 64, 128];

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
    fn every_cpu_name_reads_back() {
        for model in CpuModel::ALL {
            assert_eq!(CpuModel::from_name(model.name()), Some(model));
        }
        assert_eq!(CpuModel::from_name("MC68030"), Some(CpuModel::Mc68030));
        assert_eq!(CpuModel::from_name("68020"), None);
        assert_eq!(CpuModel::default(), CpuModel::Mc68000);
        assert_eq!(CpuModel::Mc68040.mpu_number(), 4);
        assert!(!CpuModel::Mc68ec030.has_fpu());
        assert!(CpuModel::Mc68ec030Fpu.has_fpu());
        assert_eq!(CpuModel::Mc68060.mpu_number(), 6);
        assert!(!CpuModel::Mc68060.has_fpu() && !CpuModel::Mc68060.has_mmu());
        assert!(CpuModel::Mc060Turbo.has_fpu() && CpuModel::Mc060Turbo.has_mmu());
        assert!(CpuModel::Mc060Turbo.has_local_memory());
        assert!(!CpuModel::Mc68060.has_local_memory());
        assert_eq!(CpuModel::from_name("060TURBO"), Some(CpuModel::Mc060Turbo));
        assert_eq!(CpuModel::Mc68060.default_clock_mhz(), 50);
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
