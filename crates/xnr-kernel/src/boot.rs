//! Minimal guest image for M3. Every stored field is named in `spec/layout/`.

use xnr_machine::RamBus;
use xnr_types::GuestAddr;

use crate::layout::{write_u32, write_u8, AccessError, Layouts};

/// Where the synthetic image places its own stack, entry and root process.
/// These are placement choices, not layout offsets.
const STACK: u32 = 0x8000;
const ENTRY: u32 = 0x0400;
const ROOT: u32 = 0x2000;
const ROOT_END: u32 = 0x3000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootImage {
    pub stack: GuestAddr,
    pub entry: GuestAddr,
    pub root: GuestAddr,
}

pub fn synthetic_boot(bus: &mut RamBus, layouts: &Layouts) -> Result<BootImage, AccessError> {
    let base = GuestAddr(0);
    write_u32(bus, base, layouts.vectors.get("reset_ssp")?, STACK)?;
    write_u32(bus, base, layouts.vectors.get("reset_pc")?, ENTRY)?;
    let memory_end = bus.ram_len();
    write_u32(bus, base, layouts.oswork.get("memory_end")?, memory_end)?;
    write_u32(bus, base, layouts.oswork.get("root_psp")?, ROOT)?;
    write_u8(bus, base, layouts.iocswork.get("led")?, 0)?;

    let root = GuestAddr(ROOT);
    write_u32(bus, root, layouts.memblk.get("prev")?, 0)?;
    write_u32(bus, root, layouts.memblk.get("parent")?, 0)?;
    write_u32(bus, root, layouts.memblk.get("end")?, ROOT_END)?;
    write_u32(bus, root, layouts.memblk.get("next")?, ROOT_END)?;
    write_u32(bus, root, layouts.psp.get("env_ptr")?, 0)?;

    Ok(BootImage {
        stack: GuestAddr(STACK),
        entry: GuestAddr(ENTRY),
        root,
    })
}

/// What the IOCS work says of the processor: its number at `$0CBC`, as the
/// IPL ROM of the X68030 leaves it (0 for the 68000, 3 for the 68030, 4 for
/// the 68040).
pub fn tell_processor(
    bus: &mut RamBus,
    layouts: &Layouts,
    cpu: xnr_types::CpuModel,
) -> Result<(), AccessError> {
    write_u8(
        bus,
        GuestAddr(0),
        layouts.iocswork.get("mpu_type")?,
        cpu.mpu_number(),
    )
}

#[cfg(test)]
mod tests {
    use super::{synthetic_boot, ENTRY, ROOT};
    use crate::layout::{read_u32, Layouts};
    use xnr_machine::RamBus;
    use xnr_types::{AddressMask, GuestAddr};

    #[test]
    fn boot_writes_through_named_fields() {
        let layouts = Layouts::builtin().unwrap();
        let mut ram = RamBus::new(0x1_0000, AddressMask::MC68000);
        let image = synthetic_boot(&mut ram, &layouts).unwrap();
        assert_eq!(image.root, GuestAddr(ROOT));
        assert_eq!(
            read_u32(
                &mut ram,
                GuestAddr(0),
                layouts.oswork.get("memory_end").unwrap()
            )
            .unwrap(),
            0x1_0000
        );
        assert_eq!(
            read_u32(
                &mut ram,
                GuestAddr(0),
                layouts.oswork.get("root_psp").unwrap()
            )
            .unwrap(),
            ROOT
        );
        assert_eq!(
            read_u32(
                &mut ram,
                GuestAddr(0),
                layouts.vectors.get("reset_pc").unwrap()
            )
            .unwrap(),
            ENTRY
        );
        assert_eq!(
            read_u32(&mut ram, image.root, layouts.memblk.get("end").unwrap()).unwrap(),
            read_u32(&mut ram, image.root, layouts.memblk.get("next").unwrap()).unwrap()
        );
        let led = layouts.iocswork.get("led").unwrap();
        assert_eq!(ram.read_byte(GuestAddr(led.offset)).unwrap(), 0);
    }
}
