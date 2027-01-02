//! Adapter from [`m68k::CpuCore`] to the XNR bus.
//!
//! `step` returns TRAP #15 and F-line opcodes before the core takes their
//! vectors (ADR-004). Other instructions, including bus errors raised by
//! [`RamBus`], run inside the core.
//!
//! The core runs as the processor that [`CpuModel`] names. A wide model (68030,
//! 68040, 68060) has 32 address lines, but with no memory board this machine
//! decodes 24 of them, as on the X68000: programs keep other things in the high
//! byte of a pointer, and the vectors that nobody took have their number there.
//! A 060turbo board decodes 29, for its local memory at `$10000000`.
//!
//! The 68060 dropped some instructions from silicon (MOVEP, CHK2/CMP2, CAS2,
//! 64-bit MULx.L and DIVx.L, and part of the FPU), and on a real board the
//! driver of the board emulates them. XNR does the work of the OS, and here
//! the core runs them itself, as if that driver were there.
//! From the 68020 on
//! an exception frame has a format word after the PC; [`M68kCpu::push_frame`]
//! and [`M68kCpu::pop_frame`] write and read the frame of the model.

use m68k::core::memory::{BusFault, BusFaultKind};
use m68k::{AddressBus, CpuCore, CpuType, CycleBatchControl, CycleBatchExit, CycleBoundaryEvent};
use xnr_machine::{BusError, RamBus};
use xnr_types::keep::{shape_of, Broken, Keep, Source};
use xnr_types::{CpuModel, GuestAddr};

/// Data and address registers plus the status register, as read from the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestRegs {
    pub d: [u32; 8],
    pub a: [u32; 8],
    pub sr: u16,
}

/// Why `M68kCpu::step` returned to the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunExit {
    /// One ordinary instruction, including an exception the core did take.
    Stepped {
        cycles: i32,
    },
    /// TRAP #15 or an F-line opcode. The vector was not entered.
    Gateway(GatewayCall),
    /// TRAP #0 through #14. Not an HLE entry.
    Trap {
        number: u8,
    },
    /// F-line is classified inside [`GatewayCall`]; this is an A-line opcode.
    Aline {
        opcode: u16,
    },
    Illegal {
        opcode: u16,
    },
    Breakpoint {
        number: u8,
    },
    Stopped,
}

/// A stop that ADR-004 treats as a gateway, before the guest vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatewayCall {
    /// TRAP #15. The function number is not in this value.
    Iocs,
    /// F-line opcode whose high byte is `$FF`.
    Dos { opcode: u16 },
    /// F-line opcode whose high byte is `$FE`.
    Fe { opcode: u16 },
    /// Any other F-line opcode. The gateway sends this into vector 11.
    Fline { opcode: u16 },
}

/// 68000-family core bound to [`RamBus`].
pub struct M68kCpu {
    core: CpuCore,
    model: CpuModel,
}

/// The type of the core that a model is.
fn core_type(model: CpuModel) -> CpuType {
    match model {
        CpuModel::Mc68000 => CpuType::M68000,
        CpuModel::Mc68ec030 | CpuModel::Mc68ec030Fpu => CpuType::M68EC030,
        CpuModel::Mc68030 => CpuType::M68030,
        CpuModel::Mc68040 => CpuType::M68040,
        CpuModel::Mc68060 | CpuModel::Mc060Turbo => CpuType::M68060,
    }
}

/// PCR of an MC68EC060 (no FPU, which shows as PCR.DFP) and of the
/// MC68060 of a 060turbo board: identification, revision 1.
const PCR_EC060: u32 = 0x0431_0102;
const PCR_060: u32 = 0x0430_0100;

/// Set the parts of the core that its type does not say.
fn fit_core(core: &mut CpuCore, model: CpuModel) {
    // The 040 has its FPU inside; for a 68030 it is the MC68882.
    core.fpu_present = model.has_fpu();
    core.address_mask = address_lines(model);
    if model.is_060() {
        core.has_pmmu = model.has_mmu();
        core.emulate_unimplemented_060 = true;
    }
}

/// The address lines that the machine of `model` decodes.
fn address_lines(model: CpuModel) -> u32 {
    if model.has_local_memory() {
        xnr_types::LOCAL_MEMORY_LINES
    } else {
        ADDRESS_LINES
    }
}

impl M68kCpu {
    /// An MC68000.
    pub fn new() -> Self {
        Self::with_model(CpuModel::Mc68000)
    }

    pub fn with_model(model: CpuModel) -> Self {
        let mut core = CpuCore::new();
        core.set_cpu_type(core_type(model));
        fit_core(&mut core, model);
        if model.is_060() {
            core.pcr = if model.has_fpu() { PCR_060 } else { PCR_EC060 };
        }
        Self { core, model }
    }

    /// A fresh CPU of the model that drives `bus`.
    pub fn for_bus(bus: &RamBus) -> Self {
        Self::with_model(bus.cpu_model())
    }

    pub fn model(&self) -> CpuModel {
        self.model
    }

    /// Bytes of the frame of an ordinary exception: 6 on the 68000, 8 (with
    /// the format word) from the 68020 on.
    pub fn frame_len(&self) -> u32 {
        if self.model.is_wide() {
            8
        } else {
            6
        }
    }

    /// Write the frame of an ordinary exception (format 0 from the 68020 on)
    /// below `sp`, for `vector`, and give the new stack pointer. The stack
    /// pointer of the CPU is not changed.
    pub fn push_frame(
        &self,
        bus: &mut RamBus,
        sp: u32,
        sr: u16,
        pc: u32,
        vector: u8,
    ) -> Result<u32, BusError> {
        let at = sp.wrapping_sub(self.frame_len());
        bus.write_word(GuestAddr(at), sr)?;
        bus.write_long(GuestAddr(at.wrapping_add(2)), pc)?;
        if self.model.is_wide() {
            let word = u16::from(vector) * 4;
            bus.write_word(GuestAddr(at.wrapping_add(6)), word)?;
        }
        Ok(at)
    }

    /// Read the frame at `sp` as `RTE` reads it: SR, PC and the stack pointer
    /// above the frame. `None` for a format that `RTE` would not take.
    pub fn pop_frame(&self, bus: &mut RamBus, sp: u32) -> Option<(u16, u32, u32)> {
        let sr = bus.read_word(GuestAddr(sp)).ok()?;
        let pc = bus.read_long(GuestAddr(sp.wrapping_add(2))).ok()?;
        if !self.model.is_wide() {
            return Some((sr, pc, sp.wrapping_add(6)));
        }
        let format = bus.read_word(GuestAddr(sp.wrapping_add(6))).ok()? >> 12;
        let len = frame_bytes(self.model, format)?;
        Some((sr, pc, sp.wrapping_add(len)))
    }

    pub fn reset(&mut self, bus: &mut RamBus) {
        self.core.reset(&mut CoreBus(bus));
        // A reset keeps the identification of PCR and clears its writable
        // bits; an EC060 shows its FPU as disabled.
        if self.model.is_060() {
            self.core.pcr = if self.model.has_fpu() {
                PCR_060
            } else {
                PCR_EC060
            };
        }
    }

    /// Caches that the guest asked to clear (CACR strobes, CINV, CPUSH) since
    /// the last call. The core reads memory through the bus every time, so
    /// there is nothing to clear; the value is for a host that looks.
    pub fn take_cache_clears(&mut self) -> u32 {
        std::mem::take(&mut self.core.cacr_pending_ops)
    }

    /// The cache control register as the guest last wrote it.
    pub fn cacr(&self) -> u32 {
        self.core.cacr
    }

    /// Whether the data and the instruction cache are on, from CACR.
    pub fn caches(&self) -> (bool, bool) {
        let cacr = self.core.cacr;
        match self.model {
            CpuModel::Mc68000 => (false, false),
            // The 68060 has its cache enables where the 68040 has them.
            CpuModel::Mc68040 | CpuModel::Mc68060 | CpuModel::Mc060Turbo => {
                (cacr & CACR_040_DC != 0, cacr & CACR_040_IC != 0)
            }
            _ => (cacr & CACR_030_ED != 0, cacr & CACR_030_EI != 0),
        }
    }

    /// Turn the caches on or off, as `MOVEC` to CACR does. The caches are
    /// cleared too. A 68000 has none.
    pub fn set_caches(&mut self, data: bool, instructions: bool) {
        let (dc, ic, clear) = match self.model {
            CpuModel::Mc68000 => return,
            CpuModel::Mc68040 | CpuModel::Mc68060 | CpuModel::Mc060Turbo => {
                (CACR_040_DC, CACR_040_IC, 0)
            }
            _ => (CACR_030_ED, CACR_030_EI, CACR_030_CD | CACR_030_CI),
        };
        let mut cacr = self.core.cacr & !(dc | ic);
        if data {
            cacr |= dc;
        }
        if instructions {
            cacr |= ic;
        }
        self.core.cacr = cacr;
        self.core.cacr_pending_ops |= clear;
    }

    pub fn step(&mut self, bus: &mut RamBus) -> RunExit {
        let level = bus.pending_interrupt().unwrap_or(0);
        if let Some(pc) = self.user_wide_pc(level) {
            // Both looks below start from the opcode. In RAM it is read once.
            let opcode = bus.ram_word(GuestAddr(pc & self.core.address_mask));
            if let Some(call) = self.user_dos_call(bus, pc, opcode) {
                return RunExit::Gateway(call);
            }
            if let Some(cycles) = self.user_move_from_sr(bus, pc, opcode) {
                bus.advance_mfp(cycles);
                return RunExit::Stepped { cycles };
            }
        }
        self.core.set_irq(level);
        // C68k checks the interrupt at the start of a slice, before the next
        // instruction. `step` checks at the end, which lets one more
        // instruction run after the timer has already expired.
        let mut instruction_cycles = None;
        let batch = self.core.run_for_cycles_with_boundary_hook(
            &mut CoreBus(bus),
            1_000_000,
            |_cpu, _bus, event| {
                if let CycleBoundaryEvent::Instruction { cycles } = event {
                    instruction_cycles = Some(cycles);
                }
                CycleBatchControl::Return
            },
        );
        let exit = match batch.exit {
            CycleBatchExit::BoundaryRequested => {
                if let Some(cycles) = instruction_cycles {
                    RunExit::Stepped { cycles }
                } else {
                    // Interrupt entry. Its cycles were charged from the
                    // acknowledge, which is inside this call.
                    RunExit::Stepped { cycles: 0 }
                }
            }
            CycleBatchExit::BudgetExhausted => RunExit::Stepped {
                cycles: instruction_cycles.unwrap_or(0),
            },
            // `STOP`: time passes until an interrupt. With every level masked
            // none can come, and that is an end like a double fault.
            CycleBatchExit::Stopped
                if self.core.is_stopped() && self.core.get_sr() & 0x0700 != 0x0700 =>
            {
                RunExit::Stepped {
                    cycles: bus.slice_left(),
                }
            }
            CycleBatchExit::Stopped => RunExit::Stopped,
            CycleBatchExit::AlineTrap { opcode } => RunExit::Aline { opcode },
            CycleBatchExit::FlineTrap { opcode } => RunExit::Gateway(fline(opcode)),
            CycleBatchExit::TrapInstruction { trap_num: 15 } => RunExit::Gateway(GatewayCall::Iocs),
            CycleBatchExit::TrapInstruction { trap_num } => RunExit::Trap { number: trap_num },
            CycleBatchExit::Breakpoint { bp_num } => RunExit::Breakpoint { number: bp_num },
            CycleBatchExit::IllegalInstruction { opcode } => RunExit::Illegal { opcode },
        };
        // The waits of the bus are cycles of the instruction too.
        let exit = match exit {
            RunExit::Stepped { cycles } => RunExit::Stepped {
                cycles: cycles + bus.take_waits(),
            },
            other => other,
        };
        if let RunExit::Stepped { cycles } = exit {
            bus.advance_mfp(cycles);
        }
        exit
    }

    /// The PC, when the two looks for the user state of a wide model apply:
    /// a wide model, the user state, no interrupt to take, not stopped, and an
    /// even PC. Neither look changes anything when it gives nothing, so the
    /// second sees the same as the first.
    fn user_wide_pc(&self, level: u8) -> Option<u32> {
        let sr = self.core.get_sr();
        let masked = level <= ((sr >> 8) & 7) as u8 && level != 7;
        if !self.model.is_wide() || sr & 0x2000 != 0 || !masked || self.core.is_stopped() {
            return None;
        }
        let pc = self.core.pc;
        (pc & 1 == 0).then_some(pc)
    }

    /// From the 68020 on, `$FF00` to `$FF7F` are cpSAVE and cpRESTORE of
    /// coprocessor 7, which are privileged: in the user state the CPU takes the
    /// privilege violation and not the F-line exception. Human68k for the
    /// X68030 takes such a word as the DOS call it is, and so does this. The
    /// call is the next instruction unless an interrupt comes first.
    fn user_dos_call(
        &mut self,
        bus: &mut RamBus,
        pc: u32,
        opcode: Option<u16>,
    ) -> Option<GatewayCall> {
        let opcode = match opcode {
            Some(opcode) => opcode,
            None => bus.read_word(GuestAddr(pc & self.core.address_mask)).ok()?,
        };
        if opcode & 0xFF80 != 0xFF00 {
            return None;
        }
        self.core.ppc = pc;
        self.set_pc(GuestAddr(pc.wrapping_add(2)));
        Some(fline(opcode))
    }

    /// From the 68010 on, `MOVE SR,<ea>` is privileged. Programs for the
    /// X68000 use it in the user state, and a wide model runs it here as the
    /// 68000 does, for them to go on. A form that this does not know goes to
    /// the core, which takes the privilege violation.
    fn user_move_from_sr(&mut self, bus: &mut RamBus, pc: u32, opcode: Option<u16>) -> Option<i32> {
        let sr = self.core.get_sr();
        let opcode = match opcode {
            Some(opcode) => opcode,
            None => bus.read_word(GuestAddr(pc & self.core.address_mask)).ok()?,
        };
        if opcode & 0xFFC0 != 0x40C0 {
            return None;
        }
        let (mode, reg) = ((opcode >> 3) & 7, usize::from(opcode & 7));
        let lines = self.core.address_mask;
        let word = |bus: &mut RamBus, at: u32| bus.read_word(GuestAddr(at & lines)).ok();
        let mut next = pc.wrapping_add(2);
        let target = match mode {
            0 => None,
            2 => Some(self.core.a(reg)),
            3 => Some(self.core.a(reg)),
            4 => Some(self.core.a(reg).wrapping_sub(2)),
            5 => {
                let offset = word(bus, next)? as i16 as i32;
                next = next.wrapping_add(2);
                Some(self.core.a(reg).wrapping_add(offset as u32))
            }
            6 => {
                let brief = word(bus, next)?;
                // The full format of the 68020 is left to the core.
                if brief & 0x0100 != 0 {
                    return None;
                }
                next = next.wrapping_add(2);
                let index_reg = usize::from((brief >> 12) & 7);
                let index = if brief & 0x8000 != 0 {
                    self.core.a(index_reg)
                } else {
                    self.core.d(index_reg)
                };
                let index = if brief & 0x0800 != 0 {
                    index
                } else {
                    index as u16 as i16 as i32 as u32
                };
                let scaled = index.wrapping_shl(u32::from((brief >> 9) & 3));
                let base = self
                    .core
                    .a(reg)
                    .wrapping_add(brief as u8 as i8 as i32 as u32);
                Some(base.wrapping_add(scaled))
            }
            7 if reg == 0 => {
                let at = word(bus, next)? as i16 as i32 as u32;
                next = next.wrapping_add(2);
                Some(at)
            }
            7 if reg == 1 => {
                let high = u32::from(word(bus, next)?);
                let low = u32::from(word(bus, next.wrapping_add(2))?);
                next = next.wrapping_add(4);
                Some(high << 16 | low)
            }
            _ => return None,
        };
        match target {
            None => {
                let d = self.core.d(reg);
                self.core.set_d(reg, (d & 0xFFFF_0000) | u32::from(sr));
            }
            Some(at) => {
                // A fault is left to the core, which takes the exception.
                if at & 1 != 0 {
                    return None;
                }
                bus.write_word(GuestAddr(at & self.core.address_mask), sr)
                    .ok()?;
                match mode {
                    3 => self.core.set_a(reg, at.wrapping_add(2)),
                    4 => self.core.set_a(reg, at),
                    _ => {}
                }
            }
        }
        self.core.ppc = pc;
        self.set_pc(GuestAddr(next));
        Some(if mode == 0 { 4 } else { 8 })
    }

    pub fn pc(&self) -> GuestAddr {
        GuestAddr(self.core.pc)
    }

    /// PC of the instruction the last `step` started. After an exception the
    /// core has already moved `pc` to the handler, so this is the faulting
    /// instruction.
    pub fn previous_pc(&self) -> u32 {
        self.core.address(self.core.ppc)
    }

    /// Vector entered inside the last `step`, if the core took one.
    /// Clears the field so a later step does not see the same entry.
    pub fn poll_exception_vector(&mut self) -> Option<u32> {
        self.core.last_exception_vector.take()
    }

    /// Architectural registers. The caller cannot use this to change the CPU.
    pub fn regs(&self) -> GuestRegs {
        GuestRegs {
            d: std::array::from_fn(|n| self.core.d(n)),
            a: std::array::from_fn(|n| self.core.a(n)),
            sr: self.core.get_sr(),
        }
    }

    /// The stack pointer of the user, which A7 is in the user state only.
    pub fn usp(&self) -> u32 {
        self.core.get_usp()
    }

    pub fn a(&self, reg: usize) -> u32 {
        self.core.a(reg)
    }

    pub fn set_d(&mut self, reg: usize, value: u32) {
        self.core.set_d(reg, value);
    }

    pub fn set_a(&mut self, reg: usize, value: u32) {
        self.core.set_a(reg, value);
    }

    pub fn set_pc(&mut self, pc: GuestAddr) {
        self.core.pc = pc.0;
        // The queue still holds words from the previous stream.
        self.core.invalidate_prefetch();
    }

    /// Writes SR, including the supervisor bit. That bit swaps A7 with USP.
    pub fn set_sr(&mut self, sr: u16) {
        self.core.set_sr(sr);
    }

    /// Unrecognized F-line. Rewinds to the opcode and takes vector 11.
    pub fn take_fline_exception(&mut self, bus: &mut RamBus) -> i32 {
        self.core.take_fline_exception(&mut CoreBus(bus))
    }

    /// TRAP #n after `step` stopped in front of it. The core refills the prefetch.
    pub fn take_trap(&mut self, bus: &mut RamBus, number: u8) -> i32 {
        self.core.take_trap_exception(&mut CoreBus(bus), number)
    }

    pub fn take_aline_exception(&mut self, bus: &mut RamBus) -> i32 {
        self.core.take_aline_exception(&mut CoreBus(bus))
    }

    pub fn take_illegal_exception(&mut self, bus: &mut RamBus) -> i32 {
        self.core.take_illegal_exception(&mut CoreBus(bus))
    }

    pub fn address_mask(&self) -> u32 {
        self.core.address_mask
    }
}

/// The core writes all that it goes on from, in a form of its own.
impl Keep for M68kCpu {
    fn store(&self, out: &mut Vec<u8>) {
        let text = serde_json::to_vec(&self.core).unwrap_or_default();
        text.store(out);
    }

    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        let text: Vec<u8> = from.read()?;
        let core: CpuCore = serde_json::from_slice(&text).map_err(|_| Broken)?;
        if core.cpu_type != core_type(self.model) {
            return Err(Broken);
        }
        // A 68060 of a board and an EC060 are one type of the core: the
        // identification in PCR tells them apart.
        if self.model.is_060() && (core.pcr >> 16) != (self.core.pcr >> 16) {
            return Err(Broken);
        }
        self.core = core;
        fit_core(&mut self.core, self.model);
        Ok(())
    }

    /// The core that `Cargo.toml` names.
    fn shape(&self) -> u64 {
        shape_of("m68k-rs 540b6e07", &[])
    }
}

impl Default for M68kCpu {
    fn default() -> Self {
        Self::new()
    }
}

fn fline(opcode: u16) -> GatewayCall {
    match (opcode >> 8) as u8 {
        0xFF => GatewayCall::Dos { opcode },
        0xFE => GatewayCall::Fe { opcode },
        _ => GatewayCall::Fline { opcode },
    }
}

/// The address lines that this machine decodes.
const ADDRESS_LINES: u32 = 0x00FF_FFFF;

/// CACR of the 68030: enable instruction cache, clear it, enable data cache,
/// clear it.
const CACR_030_EI: u32 = 1 << 0;
const CACR_030_CI: u32 = 1 << 3;
const CACR_030_ED: u32 = 1 << 8;
const CACR_030_CD: u32 = 1 << 11;
/// CACR of the 68040: enable instruction cache, enable data cache.
const CACR_040_IC: u32 = 1 << 15;
const CACR_040_DC: u32 = 1 << 31;

/// Bytes of a frame of `format`, the high 4 bits of the format word. Formats
/// that a model does not write are refused, as `RTE` refuses them.
fn frame_bytes(model: CpuModel, format: u16) -> Option<u32> {
    if model.is_060() {
        // MC68060UM 8.4: 0, 2, 3 and 4; format 1 is taken and thrown away.
        return Some(match format {
            0x0 | 0x1 => 8,
            0x2 | 0x3 => 12,
            0x4 => 16,
            _ => return None,
        });
    }
    let is_040 = model == CpuModel::Mc68040;
    Some(match format {
        0x0 | 0x1 => 8,
        0x2 => 12,
        0x3 if is_040 => 12,
        0x7 if is_040 => 60,
        0x9 if !is_040 => 20,
        0xA if !is_040 => 32,
        0xB if !is_040 => 92,
        _ => return None,
    })
}

/// The bus as the core sees it.
struct CoreBus<'a>(&'a mut RamBus);

fn noted(bus: &mut RamBus, err: BusError) -> BusFault {
    bus.note_fault(err.address.0);
    fault(err)
}

fn fault(err: BusError) -> BusFault {
    BusFault {
        kind: BusFaultKind::BusError,
        address: err.address.0,
    }
}

impl AddressBus for CoreBus<'_> {
    fn read_byte(&mut self, address: u32) -> u8 {
        self.try_read_byte(address).unwrap_or(0xFF)
    }

    fn read_word(&mut self, address: u32) -> u16 {
        self.try_read_word(address).unwrap_or(0xFFFF)
    }

    fn read_long(&mut self, address: u32) -> u32 {
        self.try_read_long(address).unwrap_or(0xFFFF_FFFF)
    }

    fn write_byte(&mut self, address: u32, value: u8) {
        let _ = self.try_write_byte(address, value);
    }

    fn write_word(&mut self, address: u32, value: u16) {
        let _ = self.try_write_word(address, value);
    }

    fn write_long(&mut self, address: u32, value: u32) {
        let _ = self.try_write_long(address, value);
    }

    fn interrupt_acknowledge(&mut self, level: u8) -> u32 {
        match self.0.acknowledge_interrupt(level) {
            Some(vector) => {
                self.0.note_interrupt_accept(vector);
                u32::from(vector)
            }
            None => {
                self.0.note_interrupt_accept(24 + level);
                0xFFFF_FFFF
            }
        }
    }

    fn try_read_byte(&mut self, address: u32) -> Result<u8, BusFault> {
        self.0.wait_for(GuestAddr(address), 1);
        let value = self
            .0
            .read_byte(GuestAddr(address))
            .map_err(|err| noted(self.0, err))?;
        self.0.note_access(address, 1, u32::from(value), false);
        Ok(value)
    }

    fn try_read_word(&mut self, address: u32) -> Result<u16, BusFault> {
        self.0.wait_for(GuestAddr(address), 1);
        let value = self
            .0
            .read_word(GuestAddr(address))
            .map_err(|err| noted(self.0, err))?;
        self.0.note_access(address, 2, u32::from(value), false);
        Ok(value)
    }

    fn try_read_long(&mut self, address: u32) -> Result<u32, BusFault> {
        self.0.wait_for(GuestAddr(address), 2);
        let value = self
            .0
            .read_long(GuestAddr(address))
            .map_err(|err| noted(self.0, err))?;
        self.0.note_access(address, 4, value, false);
        Ok(value)
    }

    fn try_write_byte(&mut self, address: u32, value: u8) -> Result<(), BusFault> {
        self.0.wait_for(GuestAddr(address), 1);
        self.0
            .write_byte(GuestAddr(address), value)
            .map_err(|err| noted(self.0, err))?;
        self.0.note_access(address, 1, u32::from(value), true);
        Ok(())
    }

    fn try_write_word(&mut self, address: u32, value: u16) -> Result<(), BusFault> {
        self.0.wait_for(GuestAddr(address), 1);
        self.0
            .write_word(GuestAddr(address), value)
            .map_err(|err| noted(self.0, err))?;
        self.0.note_access(address, 2, u32::from(value), true);
        Ok(())
    }

    fn try_write_long(&mut self, address: u32, value: u32) -> Result<(), BusFault> {
        self.0.wait_for(GuestAddr(address), 2);
        self.0
            .write_long(GuestAddr(address), value)
            .map_err(|err| noted(self.0, err))?;
        self.0.note_access(address, 4, value, true);
        Ok(())
    }

    // The fetch of an instruction is no access that a debugger looks for.
    fn try_read_immediate_word(&mut self, address: u32) -> Result<u16, BusFault> {
        self.0.wait_for(GuestAddr(address), 1);
        self.0
            .read_word(GuestAddr(address))
            .map_err(|err| noted(self.0, err))
    }

    fn try_read_immediate_long(&mut self, address: u32) -> Result<u32, BusFault> {
        self.0.wait_for(GuestAddr(address), 2);
        self.0
            .read_long(GuestAddr(address))
            .map_err(|err| noted(self.0, err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xnr_types::GuestAddr;

    const TRAP15_VECTOR: u32 = 47 * 4;

    fn boot(code_at: u32, words: &[u16]) -> (M68kCpu, RamBus) {
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        bus.write_long(GuestAddr(0), 0x0000_8000).unwrap();
        bus.write_long(GuestAddr(4), code_at).unwrap();
        for (i, word) in words.iter().enumerate() {
            bus.write_word(GuestAddr(code_at + (i as u32) * 2), *word)
                .unwrap();
        }
        let mut cpu = M68kCpu::new();
        cpu.reset(&mut bus);
        (cpu, bus)
    }

    #[test]
    fn adapter_is_a_68000_with_a_24_bit_mask() {
        let cpu = M68kCpu::new();
        assert_eq!(cpu.address_mask(), 0x00FF_FFFF);
    }

    #[test]
    fn set_pc_discards_the_prefetched_word() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E71, 0x4E71]);
        assert!(matches!(cpu.step(&mut bus), RunExit::Stepped { .. }));
        bus.write_word(GuestAddr(0x5000), 0x4E71).unwrap();
        cpu.set_pc(GuestAddr(0x5000));
        assert!(matches!(cpu.step(&mut bus), RunExit::Stepped { .. }));
        assert_eq!(cpu.pc(), GuestAddr(0x5002));
    }

    /// Cycles of `iterations` of a loop at `$400` that ends where it began.
    fn loop_cycles(words: &[u16], waits: bool, model: CpuModel, iterations: u32) -> i32 {
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        bus.set_cpu_model(model);
        bus.set_bus_waits(waits);
        bus.write_long(GuestAddr(0), 0x0000_8000).unwrap();
        bus.write_long(GuestAddr(4), 0x400).unwrap();
        for (i, word) in words.iter().enumerate() {
            bus.write_word(GuestAddr(0x400 + (i as u32) * 2), *word)
                .unwrap();
        }
        let mut cpu = M68kCpu::with_model(model);
        cpu.reset(&mut bus);
        let (mut cycles, mut rounds) = (0, 0);
        while rounds < iterations {
            if let RunExit::Stepped { cycles: these } = cpu.step(&mut bus) {
                cycles += these;
            }
            if cpu.pc() == GuestAddr(0x400) {
                rounds += 1;
            }
        }
        cycles
    }

    /// Every access of a 68000 to the DRAM waits 1/8 of a cycle for its
    /// refresh, as in XEiJ: `ADDQ.L #1,D1 ; BRA.S` is 8 + 10 cycles and 3
    /// accesses, and in XEiJ 0.26.10.08 it runs 18.375 cycles a round.
    #[test]
    fn a_68000_waits_for_the_refresh_of_the_dram() {
        let bra_s = [0x5281, 0x60FC];
        assert_eq!(loop_cycles(&bra_s, true, CpuModel::Mc68000, 8), 147);
        assert_eq!(loop_cycles(&bra_s, false, CpuModel::Mc68000, 8), 144);
        // MOVE.L (A0),D0 reads two words more.
        let move_l = [0x2010, 0x5281, 0x60FA];
        assert_eq!(loop_cycles(&move_l, true, CpuModel::Mc68000, 8), 246);
        // A 68030 here has no waits.
        let with = loop_cycles(&bra_s, true, CpuModel::Mc68030, 8);
        assert_eq!(with, loop_cycles(&bra_s, false, CpuModel::Mc68030, 8));
    }

    #[test]
    fn nop_advances_pc() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E71]);
        assert_eq!(cpu.pc(), GuestAddr(0x400));
        let exit = cpu.step(&mut bus);
        assert!(matches!(exit, RunExit::Stepped { cycles } if cycles > 0));
        assert_eq!(cpu.pc(), GuestAddr(0x402));
    }

    #[test]
    fn iocs_dispatcher_jsrs_the_secondary_vector_and_rtes() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keropi/IPLROMXV.DAT");
        let Ok(image) = std::fs::read(path) else {
            eprintln!("skip: IPL image is not present");
            return;
        };
        let mut bus = RamBus::xvi();
        bus.install_ipl(image).unwrap();
        bus.write_long(GuestAddr(0x480), 0x6000).unwrap();
        bus.write_word(GuestAddr(0x6000), 0x23C0).unwrap();
        bus.write_long(GuestAddr(0x6002), 0x0000_5000).unwrap();
        bus.write_word(GuestAddr(0x6006), 0x4E75).unwrap();
        bus.write_word(GuestAddr(0x2000), 0x2700).unwrap();
        bus.write_long(GuestAddr(0x2002), 0x0000_1234).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x2000);
        cpu.set_a(0, 0x1111_2222);
        cpu.set_d(0, 0x0000_0120);
        cpu.set_pc(GuestAddr(0x00FF_1E10));
        for _ in 0..32 {
            if cpu.pc().0 == 0x1234 {
                break;
            }
            let exit = cpu.step(&mut bus);
            assert!(
                matches!(exit, RunExit::Stepped { .. }),
                "pc {:08X} exit {exit:?}",
                cpu.pc().0
            );
        }
        assert_eq!(cpu.pc().0, 0x1234, "stopped at {:08X}", cpu.pc().0);
        assert_eq!(bus.read_long(GuestAddr(0x5000)).unwrap(), 0x20);
        assert_eq!(cpu.regs().a[0], 0x1111_2222);
        assert_eq!(bus.read_word(GuestAddr(0x0A0E)).unwrap(), 0xFFFF);
    }

    #[test]
    fn user_reset_enters_the_privilege_vector() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E70]);
        cpu.set_sr(0);
        bus.write_long(GuestAddr(0x20), 0x3000).unwrap();
        let exit = cpu.step(&mut bus);
        assert!(matches!(exit, RunExit::Stepped { .. }), "{exit:?}");
        assert_eq!(cpu.pc(), GuestAddr(0x3000));
    }

    #[test]
    fn an_odd_word_read_enters_the_address_error_vector() {
        let (mut cpu, mut bus) = boot(0x400, &[0x3010]);
        cpu.set_a(0, 0x2001);
        bus.write_long(GuestAddr(0x0C), 0x3000).unwrap();
        let exit = cpu.step(&mut bus);
        assert!(matches!(exit, RunExit::Stepped { .. }), "{exit:?}");
        assert_eq!(cpu.pc(), GuestAddr(0x3000));
    }

    #[test]
    fn trap15_returns_before_the_vector() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F]);
        assert_eq!(cpu.step(&mut bus), RunExit::Gateway(GatewayCall::Iocs));
        assert_eq!(cpu.pc(), GuestAddr(0x402));
        assert_eq!(bus.read_long(GuestAddr(TRAP15_VECTOR)).unwrap(), 0);
    }

    #[test]
    fn dos_and_fe_flines_are_gateway_calls() {
        let (mut cpu, mut bus) = boot(0x400, &[0xFF09]);
        assert_eq!(
            cpu.step(&mut bus),
            RunExit::Gateway(GatewayCall::Dos { opcode: 0xFF09 })
        );
        assert_eq!(cpu.pc(), GuestAddr(0x402));
        assert_eq!(bus.read_long(GuestAddr(TRAP15_VECTOR)).unwrap(), 0);

        let (mut cpu, mut bus) = boot(0x400, &[0xFE22]);
        assert_eq!(
            cpu.step(&mut bus),
            RunExit::Gateway(GatewayCall::Fe { opcode: 0xFE22 })
        );
    }

    #[test]
    fn other_fline_is_not_a_dos_call() {
        let (mut cpu, mut bus) = boot(0x400, &[0xF000]);
        assert_eq!(
            cpu.step(&mut bus),
            RunExit::Gateway(GatewayCall::Fline { opcode: 0xF000 })
        );
    }

    #[test]
    fn tagged_address_register_stores_into_low_24_bits() {
        // MOVE.W D0,(A0). A0 still carries the Human68k tag byte.
        let (mut cpu, mut bus) = boot(0x400, &[0x3080]);
        cpu.set_d(0, 0x0000_BEEF);
        cpu.set_a(0, 0x0300_2000);
        assert!(matches!(cpu.step(&mut bus), RunExit::Stepped { .. }));
        assert_eq!(bus.read_word(GuestAddr(0x2000)).unwrap(), 0xBEEF);
        assert_eq!(bus.read_byte(GuestAddr(0x2000)).unwrap(), 0xBE);
        assert_eq!(bus.read_byte(GuestAddr(0x2001)).unwrap(), 0xEF);
    }

    #[test]
    fn operand_past_ram_takes_the_bus_error_vector() {
        // MOVE.B $00010000.L, D0. The absolute address is past this 64 KiB RAM.
        // Vector 2 is planted at $3000; the core must enter it.
        let (mut cpu, mut bus) = boot(0x400, &[0x1039, 0x0001, 0x0000]);
        bus.write_long(GuestAddr(8), 0x3000).unwrap();
        let exit = cpu.step(&mut bus);
        assert!(matches!(exit, RunExit::Stepped { .. }));
        assert_eq!(cpu.pc(), GuestAddr(0x3000));
    }

    #[test]
    fn iocs_prologue_writes_the_stack() {
        let mut image = vec![0u8; xnr_machine::IPL_LEN as usize];
        for (index, word) in [0x48E7u16, 0x0080, 0xC0BC].iter().enumerate() {
            let at = 0x1_1E10 + index * 2;
            image[at..at + 2].copy_from_slice(&word.to_be_bytes());
        }
        let mut bus = RamBus::xvi();
        bus.install_ipl(image).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x1FF6);
        cpu.set_a(0, 0x00FF_0DB8);
        cpu.set_a(1, 0x0A7A);
        cpu.set_d(0, 0x70);
        cpu.set_pc(GuestAddr(0x00FF_1E10));
        let exit = cpu.step(&mut bus);
        assert_eq!(bus.first_fault(), None, "fault {exit:?}");
        assert_eq!(cpu.regs().a[7], 0x1FF2);
        assert_eq!(bus.read_long(GuestAddr(0x1FF2)).unwrap(), 0x00FF_0DB8);
    }

    #[test]
    fn enter_exception_stays_on_the_supervisor_stack() {
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x2000);
        cpu.set_pc(GuestAddr(0x1000));
        bus.write_word(GuestAddr(0x1000), 0x4E4F).unwrap();
        assert!(matches!(
            cpu.step(&mut bus),
            RunExit::Gateway(GatewayCall::Iocs)
        ));
        cpu.take_trap(&mut bus, 15);
        assert_eq!(cpu.regs().a[7], 0x1FFA, "sp {:08X}", cpu.regs().a[7]);
        assert_eq!(cpu.pc().0, 0x00FF_1E10);
        assert_eq!(bus.read_word(GuestAddr(0x1FFA)).unwrap(), 0x2700);
        assert_eq!(bus.read_long(GuestAddr(0x1FFC)).unwrap(), 0x1002);
    }

    #[test]
    fn a_bsr_keeps_the_high_byte_of_pc() {
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        bus.write_word(GuestAddr(0x400), 0x6102).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x8000);
        cpu.set_pc(GuestAddr(0x2F00_0400));
        assert!(matches!(cpu.step(&mut bus), RunExit::Stepped { .. }));
        let pushed = bus.read_long(GuestAddr(0x7FFC)).unwrap();
        assert_eq!(pushed, 0x2F00_0402, "bsr pushed {pushed:08X}");
    }

    #[test]
    fn reset_takes_ssp_and_pc_from_the_ipl_image() {
        let mut image = vec![0u8; xnr_machine::IPL_LEN as usize];
        image[0x1_0000..0x1_0004].copy_from_slice(&0x0000_2000u32.to_be_bytes());
        image[0x1_0004..0x1_0008].copy_from_slice(&0x00FF_0010u32.to_be_bytes());
        image[0x1_0010] = 0x4E;
        image[0x1_0011] = 0x71;
        let mut bus = RamBus::xvi();
        bus.install_ipl(image).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.reset(&mut bus);
        assert_eq!(cpu.regs().a[7], 0x2000);
        assert_eq!(cpu.pc(), GuestAddr(0x00FF_0010));
        assert!(matches!(cpu.step(&mut bus), RunExit::Stepped { .. }));
        assert_eq!(cpu.pc(), GuestAddr(0x00FF_0012));
    }

    #[test]
    fn user_ipl_reads_the_floppy() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keropi/IPLROMXV.DAT");
        let Ok(bytes) = std::fs::read(&path) else {
            eprintln!("skip: IPL image is not present");
            return;
        };
        let disk_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../HUMAN302.XDF");
        let Ok(disk) = std::fs::read(&disk_path) else {
            eprintln!("skip: disk image is not present");
            return;
        };
        let cgrom_path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keropi/cgrom.dat");
        let Ok(cgrom) = std::fs::read(&cgrom_path) else {
            eprintln!("skip: CGROM image is not present");
            return;
        };
        let ssp = u32::from_be_bytes(bytes[0x1_0000..0x1_0004].try_into().unwrap());
        let entry = u32::from_be_bytes(bytes[0x1_0004..0x1_0008].try_into().unwrap());
        let mut bus = RamBus::xvi();
        bus.install_ipl(bytes).unwrap();
        bus.install_cgrom(cgrom).unwrap();
        bus.insert_xdf(disk);
        let mut cpu = M68kCpu::new();
        cpu.reset(&mut bus);
        assert_eq!(cpu.regs().a[7], ssp);
        assert_eq!(cpu.pc().0, entry);
        let mut seen = std::collections::BTreeSet::new();
        let mut first = Vec::new();
        let mut steps = 0u32;
        let mut repeats = std::collections::BTreeMap::<u32, u32>::new();
        let mut stopped = "budget";
        for _ in 0..4_000_000 {
            let raw = cpu.pc().0;
            let pc = raw & 0x00FF_FFFF;
            steps += 1;
            if seen.insert(pc) {
                first.push(pc);
            }
            let count = repeats.entry(pc).or_insert(0);
            *count += 1;
            // Sector reads poll one ROM address until the byte-paced DMA
            // finishes. A missing device used to stick well before this.
            if *count == 2_000_000 {
                stopped = "repeat";
                break;
            }
            match cpu.step(&mut bus) {
                RunExit::Gateway(GatewayCall::Iocs) => {
                    cpu.take_trap(&mut bus, 15);
                }
                RunExit::Trap { number } => {
                    cpu.take_trap(&mut bus, number);
                }
                RunExit::Gateway(
                    GatewayCall::Fline { .. } | GatewayCall::Dos { .. } | GatewayCall::Fe { .. },
                ) => {
                    cpu.take_fline_exception(&mut bus);
                }
                RunExit::Aline { .. } => {
                    cpu.take_aline_exception(&mut bus);
                }
                RunExit::Illegal { .. } => {
                    cpu.take_illegal_exception(&mut bus);
                }
                _ => {}
            }
        }
        let regs = cpu.regs();
        eprintln!(
            "ipl steps {steps} stop {stopped} pc {:08X} fault {} sr {:04X} a0 {:08X} a4 {:08X} d0 {:08X}",
            cpu.pc().0,
            bus.first_fault()
                .map(|addr| format!("{addr:06X}"))
                .unwrap_or_else(|| "none".to_string()),
            regs.sr,
            regs.a[0],
            regs.a[4],
            regs.d[0],
        );
        assert_eq!(bus.first_fault(), None);
        assert!(first.contains(&0x00FF_148A));
        assert!(first.contains(&0x00FF_1E10));
        assert!(first.contains(&0x0000_E2F4));
        let _ = (stopped, regs, steps);
    }
    fn boot_as(model: CpuModel, code_at: u32, words: &[u16]) -> (M68kCpu, RamBus) {
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        bus.set_cpu_model(model);
        bus.write_long(GuestAddr(0), 0x0000_8000).unwrap();
        bus.write_long(GuestAddr(4), code_at).unwrap();
        for (i, word) in words.iter().enumerate() {
            bus.write_word(GuestAddr(code_at + (i as u32) * 2), *word)
                .unwrap();
        }
        let mut cpu = M68kCpu::for_bus(&bus);
        cpu.reset(&mut bus);
        (cpu, bus)
    }

    const WIDE: [CpuModel; 4] = [
        CpuModel::Mc68ec030,
        CpuModel::Mc68ec030Fpu,
        CpuModel::Mc68030,
        CpuModel::Mc68040,
    ];

    #[test]
    fn a_wide_model_decodes_24_address_lines() {
        for model in WIDE {
            assert_eq!(M68kCpu::with_model(model).address_mask(), 0x00FF_FFFF);
            assert_eq!(M68kCpu::with_model(model).frame_len(), 8);
        }
        assert_eq!(M68kCpu::new().frame_len(), 6);
    }

    #[test]
    fn the_high_byte_of_an_address_is_not_looked_at() {
        // MOVE.B $24000500.L, D0 is $000500, as on the 68000.
        for model in WIDE {
            let (mut cpu, mut bus) = boot_as(model, 0x400, &[0x1039, 0x2400, 0x0500]);
            bus.write_word(GuestAddr(0x500), 0x5A00).unwrap();
            let exit = cpu.step(&mut bus);
            assert!(
                matches!(exit, RunExit::Stepped { .. }),
                "{model:?} {exit:?}"
            );
            assert_eq!(cpu.pc(), GuestAddr(0x0406), "{model:?}");
            assert_eq!(cpu.regs().d[0] & 0xFF, 0x5A, "{model:?}");
        }
    }

    #[test]
    fn a_dos_call_is_taken_through_a_pc_with_a_high_byte() {
        for model in WIDE {
            let (mut cpu, mut bus) = boot_as(model, 0x400, &[0xFF00]);
            cpu.set_pc(GuestAddr(0x2400_0400));
            cpu.set_sr(0x0000);
            assert_eq!(
                cpu.step(&mut bus),
                RunExit::Gateway(GatewayCall::Dos { opcode: 0xFF00 }),
                "{model:?}"
            );
        }
    }

    /// FMOVE.L #2,FP0; FADD.L #3,FP0; FMOVE.L FP0,D0.
    const FPU_SUM: [u16; 10] = [
        0xF23C, 0x4000, 0x0000, 0x0002, 0xF23C, 0x4022, 0x0000, 0x0003, 0xF200, 0x6000,
    ];

    #[test]
    fn the_fpu_runs_on_a_model_that_has_one() {
        for model in [CpuModel::Mc68ec030Fpu, CpuModel::Mc68030, CpuModel::Mc68040] {
            let (mut cpu, mut bus) = boot_as(model, 0x400, &FPU_SUM);
            for _ in 0..3 {
                let exit = cpu.step(&mut bus);
                assert!(
                    matches!(exit, RunExit::Stepped { .. }),
                    "{model:?} {exit:?}"
                );
            }
            assert_eq!(cpu.regs().d[0], 5, "{model:?}");
        }
    }

    #[test]
    fn without_an_fpu_its_words_are_f_line() {
        for model in [CpuModel::Mc68000, CpuModel::Mc68ec030] {
            let (mut cpu, mut bus) = boot_as(model, 0x400, &FPU_SUM);
            assert_eq!(
                cpu.step(&mut bus),
                RunExit::Gateway(GatewayCall::Fline { opcode: 0xF23C }),
                "{model:?}"
            );
        }
    }

    #[test]
    fn dos_calls_are_calls_in_either_state_on_every_model() {
        // $FF30 is cpSAVE of coprocessor 7 from the 68020 on, and privileged.
        for model in CpuModel::ALL {
            for sr in [0x0000, 0x2000] {
                let (mut cpu, mut bus) = boot_as(model, 0x400, &[0xFF30, 0xFF09, 0xFE22]);
                bus.write_long(GuestAddr(0x20), 0x3000).unwrap();
                cpu.set_sr(sr);
                for opcode in [0xFF30, 0xFF09] {
                    assert_eq!(
                        cpu.step(&mut bus),
                        RunExit::Gateway(GatewayCall::Dos { opcode }),
                        "{model:?} sr {sr:04X}"
                    );
                }
                assert_eq!(cpu.previous_pc(), 0x402, "{model:?}");
                assert_eq!(cpu.pc(), GuestAddr(0x404), "{model:?}");
                assert_eq!(
                    cpu.step(&mut bus),
                    RunExit::Gateway(GatewayCall::Fe { opcode: 0xFE22 }),
                    "{model:?}"
                );
            }
        }
    }

    #[test]
    fn move_from_sr_in_the_user_state_runs_as_on_the_68000() {
        // MOVE.W SR,D1; MOVE.W SR,-(A7); MOVE.W SR,$2000.W; MOVE.W SR,4(A0,D2.W)
        let words = [0x40C1, 0x40E7, 0x40F8, 0x2000, 0x40F0, 0x2004];
        for model in CpuModel::ALL {
            let (mut cpu, mut bus) = boot_as(model, 0x400, &words);
            cpu.set_sr(0x0000);
            cpu.set_sr(0x0015);
            cpu.set_a(7, 0x7000);
            cpu.set_a(0, 0x2100);
            cpu.set_d(2, 0x0010);
            cpu.set_d(1, 0x1234_5678);
            for _ in 0..4 {
                let exit = cpu.step(&mut bus);
                assert!(
                    matches!(exit, RunExit::Stepped { .. }),
                    "{model:?} {exit:?}"
                );
            }
            assert_eq!(cpu.regs().d[1], 0x1234_0015, "{model:?}");
            assert_eq!(cpu.regs().a[7], 0x6FFE, "{model:?}");
            assert_eq!(bus.read_word(GuestAddr(0x6FFE)).unwrap(), 0x0015);
            assert_eq!(bus.read_word(GuestAddr(0x2000)).unwrap(), 0x0015);
            assert_eq!(bus.read_word(GuestAddr(0x2114)).unwrap(), 0x0015);
            assert_eq!(cpu.pc(), GuestAddr(0x40C), "{model:?}");
        }
    }

    #[test]
    fn rte_takes_the_frame_that_push_frame_wrote() {
        for model in CpuModel::ALL {
            let (mut cpu, mut bus) = boot_as(model, 0x400, &[0x4E73]);
            cpu.set_sr(0x2700);
            let sp = cpu
                .push_frame(&mut bus, 0x7000, 0x0004, 0x1234, 11)
                .unwrap();
            assert_eq!(0x7000 - sp, cpu.frame_len());
            assert_eq!(cpu.pop_frame(&mut bus, sp), Some((0x0004, 0x1234, 0x7000)));
            cpu.set_a(7, sp);
            let exit = cpu.step(&mut bus);
            assert!(
                matches!(exit, RunExit::Stepped { .. }),
                "{model:?} {exit:?}"
            );
            assert_eq!(cpu.pc(), GuestAddr(0x1234), "{model:?}");
            assert_eq!(cpu.regs().sr, 0x0004, "{model:?}");
            assert_eq!(cpu.usp(), cpu.regs().a[7]);
            cpu.set_sr(0x2000);
            assert_eq!(cpu.regs().a[7], 0x7000, "{model:?}");
        }
    }

    #[test]
    fn the_caches_follow_cacr() {
        for model in WIDE {
            let mut cpu = M68kCpu::with_model(model);
            assert_eq!(cpu.caches(), (false, false));
            cpu.set_caches(true, false);
            assert_eq!(cpu.caches(), (true, false), "{model:?}");
            cpu.set_caches(false, true);
            assert_eq!(cpu.caches(), (false, true), "{model:?}");
        }
        let mut cpu = M68kCpu::new();
        cpu.set_caches(true, true);
        assert_eq!(cpu.caches(), (false, false));
    }

    #[test]
    fn a_state_comes_back_only_into_the_same_model() {
        let (mut cpu, mut bus) = boot_as(CpuModel::Mc68030, 0x400, &FPU_SUM);
        cpu.step(&mut bus);
        let mut kept = Vec::new();
        cpu.store(&mut kept);
        let mut same = M68kCpu::with_model(CpuModel::Mc68030);
        same.restore(&mut Source(&kept)).unwrap();
        assert_eq!(same.pc(), cpu.pc());
        let mut other = M68kCpu::new();
        assert!(other.restore(&mut Source(&kept)).is_err());
    }

    #[test]
    fn cas_sets_the_flags_of_the_destination_less_dc() {
        // CAS.L D0,D1,(A0) with 1 in memory and 2 in D0: 1 - 2 is negative
        // and borrows (M68000PRM), and D0 takes the 1.
        for model in [
            CpuModel::Mc68ec030,
            CpuModel::Mc68030,
            CpuModel::Mc68040,
            CpuModel::Mc68060,
        ] {
            let (mut cpu, mut bus) = boot_as(model, 0x400, &[0x0ED0, 0x0040]);
            bus.write_long(GuestAddr(0x3000), 1).unwrap();
            cpu.set_sr(0x2700);
            cpu.set_a(0, 0x3000);
            cpu.set_d(0, 2);
            let exit = cpu.step(&mut bus);
            assert!(
                matches!(exit, RunExit::Stepped { .. }),
                "{model:?} {exit:?}"
            );
            assert_eq!(cpu.regs().sr & 0x1F, 0x09, "{model:?}");
            assert_eq!(cpu.regs().d[0], 1, "{model:?}");
        }
    }

    #[test]
    fn a_68060_drives_24_lines_and_a_060turbo_29() {
        let plain = M68kCpu::with_model(CpuModel::Mc68060);
        assert_eq!(plain.address_mask(), 0x00FF_FFFF);
        assert_eq!(plain.frame_len(), 8);
        let turbo = M68kCpu::with_model(CpuModel::Mc060Turbo);
        assert_eq!(turbo.address_mask(), 0x1FFF_FFFF);
        assert_eq!(turbo.frame_len(), 8);
    }

    #[test]
    fn the_060turbo_reaches_its_local_memory() {
        // MOVE.L D0,$10000000.L; MOVE.L $30000000.L,D1
        let words = [0x23C0, 0x1000, 0x0000, 0x2239, 0x3000, 0x0000];
        let (mut cpu, mut bus) = boot_as(CpuModel::Mc060Turbo, 0x400, &words);
        bus.map_local_memory(16);
        cpu.set_d(0, 0xCAFE_F00D);
        for _ in 0..2 {
            let exit = cpu.step(&mut bus);
            assert!(matches!(exit, RunExit::Stepped { .. }), "{exit:?}");
        }
        assert_eq!(cpu.regs().d[1], 0xCAFE_F00D);
        assert_eq!(bus.local_memory().unwrap()[..4], [0xCA, 0xFE, 0xF0, 0x0D]);
        assert_eq!(bus.read_long(GuestAddr(0)).unwrap(), 0x0000_8000);
    }

    #[test]
    fn the_fpu_of_the_060turbo_runs() {
        let (mut cpu, mut bus) = boot_as(CpuModel::Mc060Turbo, 0x400, &FPU_SUM);
        for _ in 0..3 {
            let exit = cpu.step(&mut bus);
            assert!(matches!(exit, RunExit::Stepped { .. }), "{exit:?}");
        }
        assert_eq!(cpu.regs().d[0], 5);
    }

    #[test]
    fn on_a_68060_without_an_fpu_its_words_take_vector_11_with_frame_4() {
        let (mut cpu, mut bus) = boot_as(CpuModel::Mc68060, 0x400, &FPU_SUM);
        bus.write_long(GuestAddr(11 * 4), 0x3000).unwrap();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x7000);
        let exit = cpu.step(&mut bus);
        assert!(matches!(exit, RunExit::Stepped { .. }), "{exit:?}");
        assert_eq!(cpu.pc(), GuestAddr(0x3000));
        let sp = cpu.regs().a[7];
        assert_eq!(sp, 0x7000 - 16);
        assert_eq!(bus.read_word(GuestAddr(sp)).unwrap(), 0x2700);
        assert_eq!(bus.read_word(GuestAddr(sp + 6)).unwrap(), 0x402C);
        // The address of the instruction, as the FPSP wants it.
        assert_eq!(bus.read_long(GuestAddr(sp + 12)).unwrap(), 0x400);
    }

    #[test]
    fn a_68060_does_what_its_board_driver_would_for_dropped_instructions() {
        // MULU.L D0,D1:D2, which the 68060 leaves to software.
        for model in [CpuModel::Mc68060, CpuModel::Mc060Turbo] {
            let (mut cpu, mut bus) = boot_as(model, 0x400, &[0x4C00, 0x2401]);
            cpu.set_d(0, 0x0001_0000);
            cpu.set_d(2, 0x0001_0000);
            let exit = cpu.step(&mut bus);
            assert!(
                matches!(exit, RunExit::Stepped { .. }),
                "{model:?} {exit:?}"
            );
            assert_eq!((cpu.regs().d[1], cpu.regs().d[2]), (1, 0), "{model:?}");
        }
    }

    #[test]
    fn the_caches_of_a_68060_follow_cacr() {
        for model in [CpuModel::Mc68060, CpuModel::Mc060Turbo] {
            let mut cpu = M68kCpu::with_model(model);
            assert_eq!(cpu.caches(), (false, false));
            cpu.set_caches(true, true);
            assert_eq!(cpu.caches(), (true, true), "{model:?}");
        }
    }

    #[test]
    fn a_state_of_a_68060_comes_back_only_into_the_same_model() {
        let (mut cpu, mut bus) = boot_as(CpuModel::Mc060Turbo, 0x400, &FPU_SUM);
        cpu.step(&mut bus);
        let mut kept = Vec::new();
        cpu.store(&mut kept);
        let mut same = M68kCpu::with_model(CpuModel::Mc060Turbo);
        same.restore(&mut Source(&kept)).unwrap();
        assert_eq!(same.pc(), cpu.pc());
        for other in [CpuModel::Mc68040, CpuModel::Mc68060] {
            let mut other = M68kCpu::with_model(other);
            assert!(other.restore(&mut Source(&kept)).is_err());
        }
    }
    /// MC68060UM section 10, one instruction at a time, as goose counts them.
    #[test]
    fn a_68060_takes_the_cycles_of_its_manual() {
        let cases: &[(&str, u16, &[u16], u32)] = &[
            ("NOP", 0x2700, &[0x4E71], 9),
            ("MOVE.L D0,D1", 0x2700, &[0x2200], 1),
            ("MOVE.L (A0),(A1)", 0x2700, &[0x2290], 2),
            ("MOVE.L #imm,(d16,A1)", 0x2700, &[0x237C, 0, 1, 8], 2),
            ("ADD.L D0,D1", 0x2700, &[0xD280], 1),
            ("MULU.W D0,D1", 0x2700, &[0xC2C0], 2),
            ("DIVU.L D1,D0", 0x2700, &[0x4C41, 0x0000], 38),
            ("BNE.S not taken", 0x2704, &[0x6604], 1),
            ("BNE.S fwd taken", 0x2700, &[0x6604], 7),
            ("BNE.S back taken", 0x2700, &[0x66FC], 3),
            ("DBF loop", 0x2700, &[0x51C8, 0xFFFE], 3),
            ("DBF fall", 0x2700, &[0x51CC, 0xFFFE], 7),
            ("MOVEM.L (A0)+,D0-D3", 0x2700, &[0x4CD8, 0x000F], 4),
            (
                "MOVEM.L D0-D3,(d8,A0,D0.W)",
                0x2700,
                &[0x48F0, 0x000F, 0x0000],
                5,
            ),
            ("MOVEC D0,VBR", 0x2700, &[0x4E7B, 0x0801], 12),
            ("MOVEC CACR,D0", 0x2700, &[0x4E7A, 0x0002], 14),
            ("RTS", 0x2700, &[0x4E75], 7),
            ("LEA (d8,A0,D0.W),A1", 0x2700, &[0x43F0, 0x0000], 1),
            ("LEA full", 0x2700, &[0x43F0, 0x0110], 2),
            ("LEA memind", 0x2700, &[0x43F0, 0x0111], 4),
            ("JSR (A0)", 0x2700, &[0x4E90], 5),
            ("JMP (xxx).W", 0x2700, &[0x4EF8, 0x2100], 3),
            ("ORI #,SR", 0x2700, &[0x007C, 0x0700], 5),
            ("MOVE #,SR", 0x2700, &[0x46FC, 0x2700], 12),
            ("BFEXTU D0{0:8},D1", 0x2700, &[0xE9C0, 0x1008], 6),
            ("BFEXTU 5 bytes", 0x2700, &[0xE9D0, 0x1100], 8),
            ("CHK out of range", 0x2700, &[0x4583], 20),
            ("RESET", 0x2700, &[0x4E70], 520),
            ("FADD.X FP1,FP0", 0x2700, &[0xF200, 0x0422], 3),
            ("FDIV.X FP2,FP0", 0x2700, &[0xF200, 0x0820], 37),
            ("FSQRT.X FP2,FP2", 0x2700, &[0xF200, 0x0904], 68),
        ];
        for (name, sr, words, want) in cases {
            let (mut cpu, mut bus) = boot_as(CpuModel::Mc060Turbo, 0x2000, words);
            for v in 0..64 {
                bus.write_long(GuestAddr(v * 4), 0x4000).unwrap();
            }
            bus.write_word(GuestAddr(0x4000), 0x4E71).unwrap();
            bus.write_long(GuestAddr(0x8000), 0x2100).unwrap();
            cpu.set_pc(GuestAddr(0x2000));
            cpu.set_sr(*sr);
            cpu.set_a(7, 0x8000);
            cpu.set_a(0, 0x3000);
            cpu.set_a(1, 0x3100);
            cpu.set_d(0, if *name == "DIVU.L D1,D0" { 100 } else { 2 });
            cpu.set_d(1, if *name == "DIVU.L D1,D0" { 7 } else { 3 });
            cpu.set_d(2, 100);
            cpu.set_d(3, 50);
            let exit = cpu.step(&mut bus);
            assert_eq!(
                exit,
                RunExit::Stepped {
                    cycles: *want as i32
                },
                "{name}"
            );
        }
    }
}
