//! Registers at the first instruction of a normal `.X`.
//!
//! M0 (ENTRYPRB.X, 2026-12-13) and the x68k crt0 agree on A0, A1, A2, A3 and
//! the stack. D0 and A4 held the entry address on that run. crt0 overwrites
//! both before it uses them. Other data registers, A5, A6 and the Z flag are
//! recorded in `reports/p1-entry.md` and are not written here.

use xnr_machine::RamBus;
use xnr_types::GuestAddr;

use crate::layout::{write_u32, AccessError, Layouts};
use crate::load::Loaded;

/// User mode with Z set, as sampled at the first instruction on M0.
const ENTRY_SR: u16 = 0x0004;

/// Pointers the program does not carry inside the `.X`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartArgs {
    pub cmdline: GuestAddr,
    pub env: GuestAddr,
    pub stack: GuestAddr,
}

/// Values to write after `set_sr`, so A7 is the user stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryRegs {
    pub d0: u32,
    pub a0: u32,
    pub a1: u32,
    pub a2: u32,
    pub a3: u32,
    pub a4: u32,
    pub a7: u32,
    pub pc: GuestAddr,
    pub sr: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryError {
    Access(AccessError),
    /// The image is not at PSP plus the PSP size from `spec/layout`.
    Place,
}

/// Fill the PSP fields crt0 reads, and return the entry registers.
pub fn publish_entry(
    bus: &mut RamBus,
    layouts: &Layouts,
    psp: GuestAddr,
    loaded: Loaded,
    args: StartArgs,
) -> Result<EntryRegs, EntryError> {
    let psp_size = layouts.psp.get("psp")?.width.ok_or(AccessError::NoWidth)?;
    let image = loaded
        .image_end
        .0
        .checked_sub(loaded.text_data + loaded.bss);
    let text = image.ok_or(EntryError::Place)?;
    if text != psp.0.wrapping_add(psp_size) {
        return Err(EntryError::Place);
    }
    let bss = text.wrapping_add(loaded.text_data);
    write_u32(bus, psp, layouts.psp.get("env_ptr")?, args.env.0)?;
    write_u32(bus, psp, layouts.psp.get("cmdline_ptr")?, args.cmdline.0)?;
    write_u32(bus, psp, layouts.psp.get("bss_ptr")?, bss)?;
    write_u32(bus, psp, layouts.psp.get("heap_ptr")?, bss)?;
    write_u32(bus, psp, layouts.psp.get("stack_ptr")?, loaded.image_end.0)?;
    Ok(EntryRegs {
        d0: loaded.entry.0,
        a0: psp.0,
        a1: loaded.image_end.0,
        a2: args.cmdline.0,
        a3: args.env.0,
        a4: loaded.entry.0,
        a7: args.stack.0,
        pc: loaded.entry,
        sr: ENTRY_SR,
    })
}

impl From<AccessError> for EntryError {
    fn from(err: AccessError) -> Self {
        EntryError::Access(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xnr_cpu::M68kCpu;
    use xnr_machine::RamBus;
    use xnr_types::GuestAddr;

    use crate::layout::Layouts;

    #[test]
    fn entry_matches_the_m0_relationships() {
        let layouts = Layouts::builtin().unwrap();
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        let psp = GuestAddr(0x2000);
        let loaded = Loaded {
            entry: GuestAddr(0x2104),
            image_end: GuestAddr(0x2140),
            text_data: 0x20,
            bss: 0x20,
        };
        let args = StartArgs {
            cmdline: GuestAddr(0x1800),
            env: GuestAddr(0x1900),
            stack: GuestAddr(0x4000),
        };
        let regs = publish_entry(&mut bus, &layouts, psp, loaded, args).unwrap();
        assert_eq!(regs.a0, 0x2000);
        assert_eq!(regs.pc, GuestAddr(0x2104));
        assert_eq!(regs.d0, regs.pc.0);
        assert_eq!(regs.a4, regs.pc.0);
        assert_eq!(regs.a1, 0x2140);
        assert_eq!(regs.a2, 0x1800);
        assert_eq!(regs.a3, 0x1900);
        assert_eq!(regs.a7, 0x4000);
        assert_eq!(regs.sr, 0x0004);
        assert_eq!(
            crate::layout::read_u32(&mut bus, psp, layouts.psp.get("bss_ptr").unwrap()).unwrap(),
            0x2120
        );
        assert_eq!(
            crate::layout::read_u32(&mut bus, psp, layouts.psp.get("stack_ptr").unwrap()).unwrap(),
            0x2140
        );

        let mut cpu = M68kCpu::new();
        cpu.reset(&mut bus);
        cpu.set_sr(regs.sr);
        cpu.set_d(0, regs.d0);
        cpu.set_a(0, regs.a0);
        cpu.set_a(1, regs.a1);
        cpu.set_a(2, regs.a2);
        cpu.set_a(3, regs.a3);
        cpu.set_a(4, regs.a4);
        cpu.set_a(7, regs.a7);
        cpu.set_pc(regs.pc);
        let got = cpu.regs();
        assert_eq!(got.sr, 0x0004);
        assert_eq!(got.d[0], 0x2104);
        assert_eq!(got.a[0], 0x2000);
        assert_eq!(got.a[7], 0x4000);
        assert_eq!(cpu.pc(), GuestAddr(0x2104));
    }

    #[test]
    fn a_load_that_is_not_above_the_psp_is_refused() {
        let layouts = Layouts::builtin().unwrap();
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        let loaded = Loaded {
            entry: GuestAddr(0x3000),
            image_end: GuestAddr(0x3010),
            text_data: 0x10,
            bss: 0,
        };
        let args = StartArgs {
            cmdline: GuestAddr(0),
            env: GuestAddr(0),
            stack: GuestAddr(0x1000),
        };
        assert_eq!(
            publish_entry(&mut bus, &layouts, GuestAddr(0x2000), loaded, args).unwrap_err(),
            EntryError::Place
        );
    }
}
