//! Gateway between a stopped 68000 and a native service (ADR-004).
//!
//! `M68kCpu::step` already returns TRAP #15 and F-line before the vector.
//! This crate decides what happens next. A P1 call stays on the instruction
//! after the opcode and pushes no frame. Any other F-line is sent into
//! vector 11. `$FE` is the FE family, not a line-1111 fault. Calls measured
//! against FLOAT 2.03 are answered here. Any other `$FE` opcode stops as
//! [`GatewayStep::Unsupported`] and does not enter the vector.

mod fe;

use fe::call_fe;
use xnr_cpu::{GatewayCall, M68kCpu};
use xnr_machine::RamBus;
use xnr_types::GuestAddr;

/// Registers captured at the stop, before a service runs (ABI-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Address of the TRAP or F-line word.
    pub call_pc: GuestAddr,
    /// Address of the following instruction. `step` has already moved here.
    pub next_pc: GuestAddr,
    /// The stack in use, where a call of DOS has its arguments.
    pub sp: u32,
    pub sr: u16,
    pub call: GatewayCall,
    /// Low 16 bits of D0. Present only for TRAP #15.
    pub iocs_function: Option<u16>,
}

/// What a native service did. The gateway does not invent register effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceOutcome {
    /// Resume at [`Entry::next_pc`]. `cost` is the HLE charge for this call.
    Return { cost: u64 },
    /// The call waits for an event and has changed nothing the guest can see.
    /// The guest stands on the call again; let virtual time pass, take the
    /// interrupts, and the call is made once more (TIME-005).
    Block,
    /// Do not resume the guest. DOS `_EXIT` / `_EXIT2` use this.
    Exit { code: i32 },
}

/// Native implementation of one recognized call.
pub trait Service {
    fn serve(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &Entry,
    ) -> Option<ServiceOutcome>;

    /// A device interrupt has reached the host's own handler.
    /// `true` when a routine of the guest takes what the mouse has sent.
    fn interrupt(&mut self, _bus: &mut RamBus, _source: Interrupt) -> bool {
        false
    }

    /// The host's own routine for the three bytes at `_packet` that the mouse
    /// has sent.
    fn mouse_packet(&mut self, _bus: &mut RamBus, _packet: u32) {}

    /// The last call was answered, and the program goes on at this place (the
    /// program counter and the stack pointer). Its time passes from there.
    fn charge(&mut self, _call: GatewayCall, _place: (u32, u32)) {}

    /// A routine of the guest that the last key calls.
    fn take_trap(&mut self) -> Option<KeyTrap> {
        None
    }

    /// One has come back, with this [`KeyTrap::state`]. The next of its key.
    fn trap_is_over(&mut self, _bus: &mut RamBus, _state: u32) -> Option<KeyTrap> {
        None
    }

    /// A call of DOS made at this place has to wait, with the low byte of its
    /// number, or does not any more.
    fn dos_waits(&mut self, _bus: &mut RamBus, _place: (u32, u32), _waits: Option<u8>) {}

    /// Whether any time has still to pass. Asked before every instruction.
    fn owes(&self) -> bool {
        false
    }

    /// Cycles, up to `most`, that have to pass before the program goes on at
    /// this place.
    fn pay(&mut self, _place: (u32, u32), _most: u64) -> u64 {
        0
    }

    /// Why the last call the service did not answer stops the run: what the
    /// call needs in guest RAM is broken. `None` when it simply has no answer.
    fn take_stop(&mut self) -> Option<&'static str> {
        None
    }
}

/// A routine of the guest that a key calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyTrap {
    pub handler: u32,
    pub d0: u32,
    /// What is left to do for the key, for [`Service::trap_is_over`].
    pub state: u32,
}

/// Devices whose interrupts the host handles in M3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interrupt {
    /// Every 10 ms.
    Timer,
    Keyboard,
    Mouse,
    /// A transfer from memory to memory ended.
    Memory,
    /// The ADPCM chip has its last sample.
    Samples,
}

/// A service that implements nothing. Every recognized call stops.
pub struct Unimplemented;

impl Service for Unimplemented {
    fn serve(
        &mut self,
        _cpu: &mut M68kCpu,
        _bus: &mut RamBus,
        _entry: &Entry,
    ) -> Option<ServiceOutcome> {
        None
    }
}

/// Result of one M1 decision. DOS and FE are never [`M1Step::Native`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum M1Step {
    /// A known IOCS call ran on the host. The guest vector was not taken.
    Native(GatewayStep),
    /// The guest handler runs. Nothing was replaced.
    Guest,
}

/// Result of handling one gateway stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatewayStep {
    /// No frame was pushed. The next `step` runs the following instruction.
    Returned { cost: u64 },
    /// [`ServiceOutcome::Block`]. PC is on the call.
    Blocked,
    /// The guest does not continue.
    Exited { code: i32 },
    /// Recognized family, no P1 service. The vector was not taken.
    Unsupported,
    /// Unrecognized F-line. The CPU is now at vector 11's handler.
    CpuException { cycles: i32 },
}

impl Entry {
    fn capture(cpu: &M68kCpu, call: GatewayCall) -> Self {
        let regs = cpu.regs();
        let next_pc = cpu.pc();
        let iocs_function = match call {
            GatewayCall::Iocs => Some((regs.d[0] & 0xFF) as u16),
            _ => None,
        };
        Self {
            call_pc: GuestAddr(next_pc.0.wrapping_sub(2)),
            next_pc,
            sp: regs.a[7],
            sr: regs.sr,
            call,
            iocs_function,
        }
    }
}

/// DOS and IOCS calls M3 implements. FE is not in this set.
pub fn p1_call(call: GatewayCall, d0: u32) -> bool {
    match call {
        GatewayCall::Dos { opcode } => {
            matches!(
                opcode,
                0xFF00..=0xFF13 | 0xFF17 | 0xFF19 | 0xFF1B..=0xFF37 | 0xFF39
                    ..=0xFF58 | 0xFF5A..=0xFF5C | 0xFF5F | 0xFF7A..=0xFF7E | 0xFF80..=0xFF88 | 0xFF8A..=0xFF8C | 0xFF8F | 0xFFAA..=0xFFAE | 0xFFF1..=0xFFF7 | 0xFFFA | 0xFFFF
            )
        }
        GatewayCall::Iocs => iocs_call(d0),
        GatewayCall::Fe { .. } | GatewayCall::Fline { .. } => false,
    }
}

/// IOCS calls a service may answer: the keyboard, the mouse, the clock,
/// the floppy drives, sound, DMA, interrupts, memory, the ROM's version, screen modes, the fonts, and text and graphic drawing. The ROM looks at the
/// low byte of D0 alone. The service still decides for each input.
pub fn iocs_call(d0: u32) -> bool {
    matches!(
        d0 & 0xFF,
        0x00..=0x09 | 0x0D..=0x30 | 0x36 | 0x3B | 0x40 | 0x41 | 0x44..=0x47 | 0x4A | 0x4E | 0x50..=0x60 | 0x62 | 0x64 | 0x66..=0x7D | 0x7F..=0x94 | 0xA0..=0xA5 | 0xAC | 0xAE..=0xCF | 0xD3..=0xD8 | 0xDF | 0xF5
    )
}

/// [`iocs_call`] for a machine with this processor: `_SYS_STAT` (`$AC`) is a
/// call of the X68030's IPL ROM, and the X68000's has none.
pub fn iocs_call_on(model: xnr_types::CpuModel, d0: u32) -> bool {
    iocs_call(d0) && (d0 & 0xFF != 0xAC || model.is_wide())
}

/// The numbers of FE the runtime answers itself, as `FLOAT2.X` would.
pub fn fe_call(opcode: u16) -> bool {
    matches!(
        opcode,
        0xFE00..=0xFE02 | 0xFE04..=0xFE06 | 0xFE08 | 0xFE09 | 0xFE0C..=0xFE0E | 0xFE10..=0xFE18
            | 0xFE1A..=0xFE26 | 0xFE28..=0xFE56 | 0xFE58..=0xFE7F | 0xFEE0..=0xFEFE
    )
}

/// The supervisor bit of SR.
const SUPERVISOR: u16 = 0x2000;

/// `_B_SUPER`, the one IOCS call that returns in another mode.
fn changes_mode(function: Option<u16>) -> bool {
    function == Some(0x81)
}

/// Apply ADR-004 to one stop from [`M68kCpu::step`](xnr_cpu::M68kCpu::step).
pub fn handle<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    call: GatewayCall,
    service: &mut S,
) -> GatewayStep {
    if let GatewayCall::Fline { .. } = call {
        let cycles = cpu.take_fline_exception(bus);
        return GatewayStep::CpuException { cycles };
    }
    if let GatewayCall::Fe { opcode } = call {
        if call_fe(cpu, bus, opcode) {
            return GatewayStep::Returned { cost: 0 };
        }
        return GatewayStep::Unsupported;
    }
    let entry = Entry::capture(cpu, call);
    if !p1_call(call, cpu.regs().d[0]) {
        return GatewayStep::Unsupported;
    }
    answer(cpu, bus, service, &entry)
}

/// A call of DOS that did not come from its word but through a routine of the
/// guest: made at `call_pc`, with its arguments at `args`. The CPU stands
/// where the guest goes on.
pub fn handle_dos<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
    opcode: u16,
    call_pc: GuestAddr,
    args: u32,
) -> GatewayStep {
    let call = GatewayCall::Dos { opcode };
    if !p1_call(call, 0) {
        return GatewayStep::Unsupported;
    }
    let entry = Entry {
        call_pc,
        sp: args,
        ..Entry::capture(cpu, call)
    };
    answer(cpu, bus, service, &entry)
}

fn answer<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
    entry: &Entry,
) -> GatewayStep {
    match service.serve(cpu, bus, entry) {
        Some(ServiceOutcome::Return { cost }) => {
            if matches!(entry.call, GatewayCall::Iocs) {
                // The caller of TRAP #15 gets its SR back, as from an RTE.
                let mode = if changes_mode(entry.iocs_function) {
                    cpu.regs().sr
                } else {
                    entry.sr
                };
                cpu.set_sr(entry.sr & !SUPERVISOR | mode & SUPERVISOR);
            }
            GatewayStep::Returned { cost }
        }
        Some(ServiceOutcome::Block) => {
            cpu.set_pc(entry.call_pc);
            GatewayStep::Blocked
        }
        Some(ServiceOutcome::Exit { code }) => GatewayStep::Exited { code },
        None => GatewayStep::Unsupported,
    }
}

/// Addresses the M1 gate compares with guest RAM. `secondary` is the
/// unmodified per-call vector for the function in D0, or `None` when that
/// function has no reference vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct M1Target {
    pub entry: Option<u32>,
    pub table: u32,
    pub fn_slot: u32,
    pub secondary: Option<u32>,
}

/// What arriving at an old IOCS address did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum M1Arrival {
    /// PC was not an old entry, or the call stays on the guest.
    Continue,
    /// The native call finished and the guest was returned to its caller.
    Returned,
    /// [`ServiceOutcome::Block`]. PC is still on the old entry.
    Blocked,
    /// The service ended the guest.
    Exited { code: i32 },
}

/// M1 gate for a TRAP #15 or F-line that has not entered its vector.
///
/// Replacement requires the identified dispatcher, a TRAP #15 vector that
/// still holds it, a secondary vector that still holds its reference address,
/// a P1 IOCS function, and a service that returns. DOS, FE, a changed vector,
/// and a declined service stay on the guest.
pub fn handle_m1<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    call: GatewayCall,
    service: &mut S,
    target: M1Target,
) -> M1Step {
    let GatewayCall::Iocs = call else {
        return M1Step::Guest;
    };
    if !trap_is_entry(bus, target.entry) || !secondary_is_reference(bus, cpu, target) {
        return M1Step::Guest;
    }
    if !iocs_call_on(cpu.model(), cpu.regs().d[0]) {
        return M1Step::Guest;
    }
    // The ROM dispatcher leaves with RTE, so the caller never sees the CCR of
    // the routine behind the secondary vector.
    let sr = cpu.regs().sr;
    match serve(cpu, bus, service, call) {
        Some(ServiceOutcome::Return { cost }) => {
            cpu.set_sr(sr);
            mark_slot(bus, target.fn_slot);
            M1Step::Native(GatewayStep::Returned { cost })
        }
        Some(ServiceOutcome::Block) => {
            cpu.set_pc(GuestAddr(cpu.pc().0.wrapping_sub(2)));
            M1Step::Native(GatewayStep::Blocked)
        }
        Some(ServiceOutcome::Exit { code }) => M1Step::Native(GatewayStep::Exited { code }),
        None => M1Step::Guest,
    }
}

/// PC is on the identified dispatcher or on the reference secondary routine.
/// A chain that jumped here is replaced. A changed secondary vector is not.
pub fn arrive_m1<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
    target: M1Target,
) -> M1Arrival {
    let Some(entry) = target.entry else {
        return M1Arrival::Continue;
    };
    let pc = low24(cpu.pc().0);
    let at_dispatcher = pc == low24(entry);
    let at_secondary = target.secondary.is_some_and(|address| pc == low24(address));
    if !at_dispatcher && !at_secondary {
        return M1Arrival::Continue;
    }
    if at_dispatcher && !secondary_is_reference(bus, cpu, target) {
        return M1Arrival::Continue;
    }
    if !iocs_call_on(cpu.model(), cpu.regs().d[0]) {
        return M1Arrival::Continue;
    }
    if at_dispatcher && changes_mode(Some(cpu.regs().d[0] as u16 & 0xFF)) {
        return arrive_for_mode(cpu, bus, service);
    }
    let outcome = serve(cpu, bus, service, GatewayCall::Iocs);
    let Some(outcome) = outcome else {
        return M1Arrival::Continue;
    };
    match outcome {
        ServiceOutcome::Exit { code } => return M1Arrival::Exited { code },
        ServiceOutcome::Block => return M1Arrival::Blocked,
        ServiceOutcome::Return { .. } => {}
    }
    let returned = if at_secondary {
        rts(cpu, bus)
    } else {
        mark_slot(bus, target.fn_slot);
        rte(cpu, bus)
    };
    if returned {
        M1Arrival::Returned
    } else {
        M1Arrival::Continue
    }
}

/// `_B_SUPER` behind a hooked TRAP #15. The mode it asks about and changes is
/// that of the caller, whose frame is still on the stack.
fn arrive_for_mode<S: Service>(cpu: &mut M68kCpu, bus: &mut RamBus, service: &mut S) -> M1Arrival {
    let (before, pc) = (cpu.regs(), cpu.pc());
    if !rte(cpu, bus) {
        return M1Arrival::Continue;
    }
    match serve(cpu, bus, service, GatewayCall::Iocs) {
        Some(ServiceOutcome::Return { .. }) => M1Arrival::Returned,
        Some(ServiceOutcome::Exit { code }) => M1Arrival::Exited { code },
        Some(ServiceOutcome::Block) | None => {
            cpu.set_sr(before.sr);
            cpu.set_a(7, before.a[7]);
            cpu.set_pc(pc);
            M1Arrival::Continue
        }
    }
}

fn serve<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
    call: GatewayCall,
) -> Option<ServiceOutcome> {
    let entry = Entry::capture(cpu, call);
    service.serve(cpu, bus, &entry)
}

/// The TRAP still names the ROM dispatcher and the `$400` slot names its ROM routine.
/// This is the decision, before the service accepts or declines.
pub fn m1_rom_call(bus: &mut RamBus, cpu: &M68kCpu, call: GatewayCall, target: M1Target) -> bool {
    matches!(call, GatewayCall::Iocs)
        && trap_is_entry(bus, target.entry)
        && secondary_is_reference(bus, cpu, target)
        && iocs_call_on(cpu.model(), cpu.regs().d[0])
}

/// The guest changed TRAP #15, or changed the secondary of a call that has one.
pub fn m1_guest_owns(bus: &mut RamBus, cpu: &M68kCpu, call: GatewayCall, target: M1Target) -> bool {
    if !matches!(call, GatewayCall::Iocs) {
        return false;
    }
    if !trap_is_entry(bus, target.entry) {
        return true;
    }
    target.secondary.is_some() && !secondary_is_reference(bus, cpu, target)
}

fn trap_is_entry(bus: &mut RamBus, entry: Option<u32>) -> bool {
    let Some(entry) = entry else {
        return false;
    };
    let live = bus.read_long(GuestAddr(47 * 4)).unwrap_or(0);
    low24(live) == low24(entry)
}

fn secondary_is_reference(bus: &mut RamBus, cpu: &M68kCpu, target: M1Target) -> bool {
    let Some(expected) = target.secondary else {
        return false;
    };
    let Some(addr) = target.table.checked_add((cpu.regs().d[0] & 0xFF) * 4) else {
        return false;
    };
    let live = bus.read_long(GuestAddr(addr)).unwrap_or(0);
    low24(live) == low24(expected)
}

fn mark_slot(bus: &mut RamBus, slot: u32) {
    let _ = bus.write_word(GuestAddr(slot), 0xFFFF);
}

fn rte(cpu: &mut M68kCpu, bus: &mut RamBus) -> bool {
    let sp = low24(cpu.regs().a[7]);
    let Some((sr, pc, above)) = cpu.pop_frame(bus, sp) else {
        return false;
    };
    cpu.set_a(7, above);
    cpu.set_sr(sr);
    cpu.set_pc(GuestAddr(pc));
    true
}

fn rts(cpu: &mut M68kCpu, bus: &mut RamBus) -> bool {
    let sp = low24(cpu.regs().a[7]);
    let Ok(pc) = bus.read_long(GuestAddr(sp)) else {
        return false;
    };
    cpu.set_a(7, sp.wrapping_add(4));
    cpu.set_pc(GuestAddr(pc));
    true
}

fn low24(value: u32) -> u32 {
    value & 0x00FF_FFFF
}

#[cfg(test)]
mod tests {
    use super::*;
    use xnr_types::GuestAddr;

    const LINE_F_VECTOR: u32 = 11 * 4;

    struct Answer {
        outcome: Option<ServiceOutcome>,
        seen: Option<Entry>,
    }

    impl Service for Answer {
        fn serve(
            &mut self,
            _cpu: &mut M68kCpu,
            _bus: &mut RamBus,
            entry: &Entry,
        ) -> Option<ServiceOutcome> {
            self.seen = Some(*entry);
            self.outcome
        }
    }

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

    fn step_call(cpu: &mut M68kCpu, bus: &mut RamBus) -> GatewayCall {
        match cpu.step(bus) {
            xnr_cpu::RunExit::Gateway(call) => call,
            other => panic!("expected a gateway stop, got {other:?}"),
        }
    }

    #[test]
    fn print_keeps_the_callers_stack_slot() {
        // M0: _PRINT does not pop. A7 was the same before and after.
        let (mut cpu, mut bus) = boot(0x400, &[0xFF09]);
        cpu.set_a(7, 0x7000);
        bus.write_long(GuestAddr(0x7000), 0x0000_1234).unwrap();
        let sr = cpu.regs().sr;
        let call = step_call(&mut cpu, &mut bus);
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Return { cost: 0 }),
            seen: None,
        };
        assert_eq!(
            handle(&mut cpu, &mut bus, call, &mut service),
            GatewayStep::Returned { cost: 0 }
        );
        let seen = service.seen.unwrap();
        assert_eq!(seen.call_pc, GuestAddr(0x400));
        assert_eq!(seen.next_pc, GuestAddr(0x402));
        assert_eq!(seen.sp, 0x7000);
        assert_eq!(cpu.pc(), GuestAddr(0x402));
        assert_eq!(cpu.regs().a[7], 0x7000);
        assert_eq!(cpu.regs().sr, sr);
        assert_eq!(bus.read_long(GuestAddr(0x7000)).unwrap(), 0x0000_1234);
        assert_eq!(bus.read_long(GuestAddr(LINE_F_VECTOR)).unwrap(), 0);
    }

    #[test]
    fn b_putc_reads_the_function_number_from_d0() {
        // M0: D0 was $20 and D1 was the character. D1 and A7 stayed put.
        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F]);
        cpu.set_d(0, 0x20);
        cpu.set_d(1, 0x5A);
        let sp = cpu.regs().a[7];
        let call = step_call(&mut cpu, &mut bus);
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Return { cost: 0 }),
            seen: None,
        };
        assert_eq!(
            handle(&mut cpu, &mut bus, call, &mut service),
            GatewayStep::Returned { cost: 0 }
        );
        assert_eq!(service.seen.unwrap().iocs_function, Some(0x20));
        assert_eq!(cpu.regs().d[1], 0x5A);
        assert_eq!(cpu.regs().a[7], sp);
        assert_eq!(cpu.pc(), GuestAddr(0x402));
        assert_eq!(bus.read_long(GuestAddr(47 * 4)).unwrap(), 0);
    }

    #[test]
    fn exit_does_not_resume() {
        let (mut cpu, mut bus) = boot(0x400, &[0xFF00]);
        let call = step_call(&mut cpu, &mut bus);
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Exit { code: 0 }),
            seen: None,
        };
        assert_eq!(
            handle(&mut cpu, &mut bus, call, &mut service),
            GatewayStep::Exited { code: 0 }
        );
        assert_eq!(cpu.pc(), GuestAddr(0x402));
        assert_eq!(bus.read_long(GuestAddr(LINE_F_VECTOR)).unwrap(), 0);
    }

    #[test]
    fn unknown_dos_and_fe_do_not_take_line_1111() {
        let (mut cpu, mut bus) = boot(0x400, &[0xFF48]);
        let call = step_call(&mut cpu, &mut bus);
        assert_eq!(
            handle(&mut cpu, &mut bus, call, &mut Unimplemented),
            GatewayStep::Unsupported
        );
        assert_eq!(cpu.pc(), GuestAddr(0x402));
        assert_eq!(bus.read_long(GuestAddr(LINE_F_VECTOR)).unwrap(), 0);

        let (mut cpu, mut bus) = boot(0x400, &[0xFEFF]);
        let call = step_call(&mut cpu, &mut bus);
        assert_eq!(
            handle(&mut cpu, &mut bus, call, &mut Unimplemented),
            GatewayStep::Unsupported
        );
        assert_eq!(bus.read_long(GuestAddr(LINE_F_VECTOR)).unwrap(), 0);
    }

    #[test]
    fn unknown_iocs_function_does_not_take_trap_15() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F]);
        cpu.set_d(0, 0x99);
        let call = step_call(&mut cpu, &mut bus);
        assert_eq!(
            handle(&mut cpu, &mut bus, call, &mut Unimplemented),
            GatewayStep::Unsupported
        );
        assert_eq!(bus.read_long(GuestAddr(47 * 4)).unwrap(), 0);
    }

    #[test]
    fn other_fline_enters_vector_11() {
        let (mut cpu, mut bus) = boot(0x400, &[0xF000]);
        bus.write_long(GuestAddr(LINE_F_VECTOR), 0x3000).unwrap();
        let sr = cpu.regs().sr;
        let sp = cpu.regs().a[7];
        let call = step_call(&mut cpu, &mut bus);
        let cycles = match handle(&mut cpu, &mut bus, call, &mut Unimplemented) {
            GatewayStep::CpuException { cycles } => cycles,
            other => panic!("expected the real exception, got {other:?}"),
        };
        assert!(cycles > 0);
        assert_eq!(cpu.pc(), GuestAddr(0x3000));
        assert_eq!(cpu.regs().a[7], sp - 6);
        let frame = cpu.regs().a[7];
        assert_eq!(bus.read_word(GuestAddr(frame)).unwrap(), sr);
        assert_eq!(bus.read_long(GuestAddr(frame + 2)).unwrap(), 0x400);
    }

    fn target(entry: Option<u32>, secondary: Option<u32>) -> M1Target {
        M1Target {
            entry,
            table: 0x400,
            fn_slot: 0x0A0E,
            secondary,
        }
    }

    fn plant(bus: &mut RamBus, function: u32, address: u32) {
        bus.write_long(GuestAddr(0x400 + (function & 0xFF) * 4), address)
            .unwrap();
    }

    #[test]
    fn m1_replaces_a_known_call_only_at_the_identified_entry() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F]);
        cpu.set_d(0, 0x20);
        cpu.set_a(7, 0x7000);
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        plant(&mut bus, 0x20, 0x6000);
        let call = step_call(&mut cpu, &mut bus);
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Return { cost: 0 }),
            seen: None,
        };
        let step = handle_m1(
            &mut cpu,
            &mut bus,
            call,
            &mut service,
            target(Some(0x00FF_1E10), Some(0x6000)),
        );
        assert_eq!(step, M1Step::Native(GatewayStep::Returned { cost: 0 }));
        assert_eq!(service.seen.unwrap().iocs_function, Some(0x20));
        assert_eq!(cpu.pc(), GuestAddr(0x402));
        assert_eq!(cpu.regs().a[7], 0x7000);
        assert_eq!(bus.read_word(GuestAddr(0x0A0E)).unwrap(), 0xFFFF);
    }

    #[test]
    fn m1_does_not_replace_when_the_rom_was_not_identified() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F]);
        cpu.set_d(0, 0x20);
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        let call = step_call(&mut cpu, &mut bus);
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Return { cost: 0 }),
            seen: None,
        };
        assert_eq!(
            handle_m1(
                &mut cpu,
                &mut bus,
                call,
                &mut service,
                target(None, Some(0x6000))
            ),
            M1Step::Guest
        );
        assert!(service.seen.is_none());
        cpu.take_trap(&mut bus, 15);
        assert_eq!(cpu.pc(), GuestAddr(0x00FF_1E10));
    }

    #[test]
    fn m1_does_not_replace_a_changed_vector_or_an_unknown_function() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F]);
        cpu.set_d(0, 0x20);
        bus.write_long(GuestAddr(47 * 4), 0x3000).unwrap();
        plant(&mut bus, 0x20, 0x6000);
        let call = step_call(&mut cpu, &mut bus);
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Return { cost: 0 }),
            seen: None,
        };
        assert_eq!(
            handle_m1(
                &mut cpu,
                &mut bus,
                call,
                &mut service,
                target(Some(0x00FF_1E10), Some(0x6000))
            ),
            M1Step::Guest
        );
        assert!(service.seen.is_none());

        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F]);
        cpu.set_d(0, 0x99);
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        plant(&mut bus, 0x99, 0x6000);
        let call = step_call(&mut cpu, &mut bus);
        assert_eq!(
            handle_m1(
                &mut cpu,
                &mut bus,
                call,
                &mut service,
                target(Some(0x00FF_1E10), Some(0x6000))
            ),
            M1Step::Guest
        );
        assert!(service.seen.is_none());
    }

    #[test]
    fn m1_does_not_replace_dos_or_a_declined_iocs_call() {
        let (mut cpu, mut bus) = boot(0x400, &[0xFF09]);
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        let call = step_call(&mut cpu, &mut bus);
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Return { cost: 0 }),
            seen: None,
        };
        assert_eq!(
            handle_m1(
                &mut cpu,
                &mut bus,
                call,
                &mut service,
                target(Some(0x00FF_1E10), Some(0x6000))
            ),
            M1Step::Guest
        );
        assert!(service.seen.is_none());

        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F]);
        cpu.set_d(0, 0x21);
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        plant(&mut bus, 0x21, 0x6000);
        let call = step_call(&mut cpu, &mut bus);
        service.outcome = None;
        assert_eq!(
            handle_m1(
                &mut cpu,
                &mut bus,
                call,
                &mut service,
                target(Some(0x00FF_1E10), Some(0x6000))
            ),
            M1Step::Guest
        );
        assert!(service.seen.is_some());
    }

    #[test]
    fn m1_does_not_replace_a_changed_secondary_vector() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F]);
        cpu.set_d(0, 0x20);
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        plant(&mut bus, 0x20, 0x3000);
        let call = step_call(&mut cpu, &mut bus);
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Return { cost: 0 }),
            seen: None,
        };
        assert_eq!(
            handle_m1(
                &mut cpu,
                &mut bus,
                call,
                &mut service,
                target(Some(0x00FF_1E10), Some(0x6000))
            ),
            M1Step::Guest
        );
        assert!(service.seen.is_none());
        cpu.take_trap(&mut bus, 15);
        assert_eq!(cpu.pc(), GuestAddr(0x00FF_1E10));
    }

    #[test]
    fn a_guest_rewrite_of_iocs_work_is_what_the_next_call_sees() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F, 0x4E4F]);
        cpu.set_d(0, 0x20);
        cpu.set_sr(0x2700);
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        plant(&mut bus, 0x20, 0x6000);
        bus.write_byte(GuestAddr(0x810), 0x5A).unwrap();
        let call = step_call(&mut cpu, &mut bus);
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Return { cost: 0 }),
            seen: None,
        };
        assert!(matches!(
            handle_m1(
                &mut cpu,
                &mut bus,
                call,
                &mut service,
                target(Some(0x00FF_1E10), Some(0x6000))
            ),
            M1Step::Native(_)
        ));
        assert_eq!(bus.read_word(GuestAddr(0x0A0E)).unwrap(), 0xFFFF);

        bus.write_word(GuestAddr(0x0A0E), 0x1234).unwrap();
        bus.write_byte(GuestAddr(0x810), 0xA5).unwrap();
        plant(&mut bus, 0x20, 0x3000);
        cpu.set_d(0, 0x20);
        cpu.set_pc(GuestAddr(0x402));
        let call = step_call(&mut cpu, &mut bus);
        assert_eq!(
            handle_m1(
                &mut cpu,
                &mut bus,
                call,
                &mut service,
                target(Some(0x00FF_1E10), Some(0x6000))
            ),
            M1Step::Guest
        );
        assert_eq!(bus.read_word(GuestAddr(0x0A0E)).unwrap(), 0x1234);
        assert_eq!(bus.read_byte(GuestAddr(0x810)).unwrap(), 0xA5);
    }

    #[test]
    fn m1_chain_to_the_dispatcher_returns_with_rte() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E4F]);
        cpu.set_d(0, 0x20);
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x2000);
        bus.write_word(GuestAddr(0x2000), 0x2700).unwrap();
        bus.write_long(GuestAddr(0x2002), 0x0000_1234).unwrap();
        plant(&mut bus, 0x20, 0x6000);
        cpu.set_pc(GuestAddr(0x00FF_1E10));
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Return { cost: 0 }),
            seen: None,
        };
        assert_eq!(
            arrive_m1(
                &mut cpu,
                &mut bus,
                &mut service,
                target(Some(0x00FF_1E10), Some(0x6000))
            ),
            M1Arrival::Returned
        );
        assert_eq!(cpu.pc(), GuestAddr(0x1234));
        assert_eq!(cpu.regs().a[7], 0x2006);
        assert_eq!(bus.read_word(GuestAddr(0x0A0E)).unwrap(), 0xFFFF);
    }

    #[test]
    fn m1_chain_to_the_old_secondary_returns_with_rts() {
        let (mut cpu, mut bus) = boot(0x400, &[0x4E71]);
        cpu.set_d(0, 0x20);
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x2000);
        bus.write_long(GuestAddr(0x2000), 0x0000_7000).unwrap();
        plant(&mut bus, 0x20, 0x3000);
        cpu.set_pc(GuestAddr(0x6000));
        let mut service = Answer {
            outcome: Some(ServiceOutcome::Return { cost: 0 }),
            seen: None,
        };
        assert_eq!(
            arrive_m1(
                &mut cpu,
                &mut bus,
                &mut service,
                target(Some(0x00FF_1E10), Some(0x6000))
            ),
            M1Arrival::Returned
        );
        assert_eq!(service.seen.unwrap().iocs_function, Some(0x20));
        assert_eq!(cpu.pc(), GuestAddr(0x7000));
        assert_eq!(cpu.regs().a[7], 0x2004);
    }

    #[test]
    fn m1_trap15_candidate_is_outside_xvi_ram() {
        // ADR-004 names IPLROM $FF1E10 as an M1 candidate only. M3 has no
        // guest gateway address, and that ROM address is not in 2 MiB RAM.
        let mut bus = RamBus::xvi();
        assert!(bus.read_byte(GuestAddr(0x00FF_1E10)).is_err());
    }
}
