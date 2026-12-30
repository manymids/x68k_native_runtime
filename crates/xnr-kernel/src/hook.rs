//! Calls of DOS that a program has taken for itself (`_INTVCS` on `$FFxx`).
//!
//! Human68k goes through a table at `$1800` for every call. A hook finds a
//! frame there: the registers D1 to A6 as the caller has them, then SR and PC
//! of the caller (and from the 68020 on the format word of the F-line
//! exception), and on top the address its `RTS` goes to. D0 has the number
//! of the call and A6 its arguments. A hook gives the answer in D0, or goes on
//! to the routine that was in the table before, with a jump or with a `JSR`.
//!
//! In M3 the table leads to places of XNR's own, one for each call, and the
//! host does the work when the program counter comes to one. A call whose
//! entry is still its own place needs no frame at all.

use xnr_abi::{handle_dos, GatewayStep, KeyTrap, Service};
use xnr_cpu::M68kCpu;
use xnr_machine::RamBus;
use xnr_types::GuestAddr;

/// Where Human68k 3.02 has the table (`tests/guest/resident`).
pub(crate) const TABLE: u32 = 0x1800;
/// XNR's own places, an `RTS` and a `NOP` each.
const ROUTINES: u32 = 0x2400;
const ROUTINE: u32 = 0x4E75_4E71;
/// Where the `RTS` of a hook goes: `NOP`, `MOVEM.L (SP)+,D1-D7/A0-A6`, `RTE`.
pub(crate) const HOOK_RETURN: u32 = 0x00FF_1064;
/// Where the routine of `_SUPER_JSR` goes: `RTE`.
pub(crate) const JSR_RETURN: u32 = 0x00FF_1070;
/// Where a routine that a key calls comes back to: `NOP` and `RTE`.
pub(crate) const KEY_RETURN: u32 = 0x00FF_1074;
/// Where the vectors lead that nobody uses, `NOP` and `RTE`.
pub(crate) const NOTHING: u32 = 0x00FF_1040;
/// Where a driver comes back to. The host looks for it before each step.
pub(crate) const DRIVER_RETURN: u32 = 0x00FF_1078;
pub(crate) const RETURNS: [(u32, u16); 8] = [
    (HOOK_RETURN, 0x4E71),
    (HOOK_RETURN + 2, 0x4CDF),
    (HOOK_RETURN + 4, 0x7FFE),
    (HOOK_RETURN + 6, 0x4E73),
    (JSR_RETURN, 0x4E73),
    (KEY_RETURN, 0x4E71),
    (KEY_RETURN + 2, 0x4E73),
    (DRIVER_RETURN, 0x4E71),
];
/// A word: how many calls of DOS are under way. The byte after it has the
/// number of the last.
pub(crate) const IN_DOS: GuestAddr = GuestAddr(0x1C08);
const SUPERVISOR: u16 = 0x2000;
const TRACE: u16 = 0x8000;
const ZERO: u16 = 4;
/// XNR's own: the frame of each hook under way, by how many calls were under
/// way before it. 0 is a call without a frame, one that waits.
const FRAMES: u32 = 0x0E40;
const MOST_FRAMES: u16 = 16;
/// D1 to D7 and A0 to A6.
const KEPT: usize = 14;
/// The vector of an F-line opcode, through which every DOS call comes.
const FLINE_VECTOR: u8 = 11;

/// The vector of the TRAP that a key calls: its number is in the low byte of
/// what is left to do.
fn trap_vector(trap: &KeyTrap) -> u8 {
    trap.state as u8
}

/// The place of a call. From `$FF80` on are the calls from `$FF50` on again.
pub(crate) fn routine(low: u8) -> u32 {
    let low = match low {
        0x80..=0xAF => low - 0x30,
        low => low,
    };
    ROUTINES + u32::from(low) * 4
}

pub(crate) fn is_routine(pc: u32) -> bool {
    (ROUTINES..ROUTINES + 0x400).contains(&pc)
}

/// Fill the table and the places.
pub(crate) fn publish(bus: &mut RamBus) -> Option<()> {
    for low in 0..=0xFF_u8 {
        let index = u32::from(low) * 4;
        bus.write_long(GuestAddr(TABLE + index), routine(low))
            .ok()?;
        bus.write_long(GuestAddr(ROUTINES + index), ROUTINE).ok()?;
    }
    clear_in_dos(bus)
}

/// No call of DOS is under way: a process starts or ends.
pub(crate) fn clear_in_dos(bus: &mut RamBus) -> Option<()> {
    bus.write_long(IN_DOS, 0).ok()
}

/// One more call is under way, with this frame or 0.
pub(crate) fn count_in(bus: &mut RamBus, low: u8, frame: u32) -> Option<()> {
    let count = bus.read_word(IN_DOS).ok()?;
    if count < MOST_FRAMES {
        let at = FRAMES + u32::from(count) * 4;
        bus.write_long(GuestAddr(at), frame).ok()?;
    }
    bus.write_word(IN_DOS, count.wrapping_add(1)).ok()?;
    bus.write_byte(GuestAddr(IN_DOS.0 + 2), low).ok()
}

/// One less.
pub(crate) fn count_out(bus: &mut RamBus) -> Option<()> {
    let count = bus.read_word(IN_DOS).ok()?.saturating_sub(1);
    bus.write_word(IN_DOS, count).ok()?;
    bus.write_byte(GuestAddr(IN_DOS.0 + 2), 0).ok()
}

/// The frame of the first or the last of the hooks under way.
fn frame(bus: &mut RamBus, first: bool) -> Option<u32> {
    let index = match (bus.read_word(IN_DOS).ok()?, first) {
        (0, _) => return None,
        (_, true) => 0,
        (count, false) => count - 1,
    };
    if index >= MOST_FRAMES {
        return None;
    }
    let at = FRAMES + u32::from(index) * 4;
    let frame = bus.read_long(GuestAddr(at)).ok()?;
    // A guest can have written over either.
    (frame != 0 && bus.read_long(GuestAddr(frame)) == Ok(HOOK_RETURN)).then_some(frame)
}

/// The routine a program has put in the table for a call.
pub(crate) fn hooked(bus: &mut RamBus, opcode: u16) -> Option<u32> {
    let low = opcode as u8;
    let there = bus
        .read_long(GuestAddr(TABLE + u32::from(low) * 4))
        .unwrap_or(0);
    (there != 0 && there != routine(low)).then_some(there)
}

/// Go into a hook, from behind the word of the call. `None` when there is no
/// memory where the supervisor stack is.
pub(crate) fn enter(cpu: &mut M68kCpu, bus: &mut RamBus, opcode: u16, hook: u32) -> Option<()> {
    let caller = cpu.regs();
    let next = cpu.pc().0;
    let low = opcode as u8;
    cpu.set_sr((caller.sr & 0x0700) | SUPERVISOR | ZERO);
    let mut sp = cpu
        .push_frame(bus, cpu.regs().a[7], caller.sr, next, FLINE_VECTOR)
        .ok()?;
    let mut push = |value: u32| {
        sp = sp.wrapping_sub(4);
        bus.write_long(GuestAddr(sp), value).ok()
    };
    let kept = caller.d[1..8].iter().chain(&caller.a[..7]);
    for value in kept.rev() {
        push(*value)?;
    }
    push(HOOK_RETURN)?;
    count_in(bus, low, sp)?;
    cpu.set_a(7, sp);
    cpu.set_d(0, low.into());
    cpu.set_d(1, u32::from(low) * 4);
    cpu.set_a(0, hook);
    cpu.set_a(5, next);
    cpu.set_a(6, caller.a[7]);
    cpu.set_pc(GuestAddr(hook));
    Some(())
}

/// `_SUPER_JSR`: call a routine in supervisor mode. It gets the registers of
/// the caller, and the caller gets those of the routine.
pub(crate) fn super_jsr(cpu: &mut M68kCpu, bus: &mut RamBus, args: u32) -> Option<()> {
    let target = bus.read_long(GuestAddr(args)).ok()?;
    let (sr, next) = (cpu.regs().sr, cpu.pc().0);
    cpu.set_sr((sr | SUPERVISOR) & !TRACE);
    let frame = cpu
        .push_frame(bus, cpu.regs().a[7], sr, next, FLINE_VECTOR)
        .ok()?;
    let sp = frame.wrapping_sub(4);
    bus.write_long(GuestAddr(sp), JSR_RETURN).ok()?;
    cpu.set_a(7, sp);
    cpu.set_pc(GuestAddr(target));
    Some(())
}

/// BREAK, COPY and CTRL+C call `TRAP #11` to `#13` before their word is in the
/// key buffer. When a program has a routine there, the guest runs it as an
/// exception, and then comes back to where it stands now. What is left to do
/// for the key stays on the guest's stack, since the routine may press another:
/// from the bottom the caller's frame, its D0, and `KeyTrap::state`.
pub(crate) fn enter_trap(cpu: &mut M68kCpu, bus: &mut RamBus, trap: KeyTrap) -> Option<()> {
    let regs = cpu.regs();
    let here = cpu.pc().0;
    cpu.set_sr((regs.sr | SUPERVISOR) & !TRACE);
    let vector = trap_vector(&trap);
    let frame = cpu
        .push_frame(bus, cpu.regs().a[7], regs.sr, here, vector)
        .ok()?;
    let sp = frame.wrapping_sub(8);
    bus.write_long(GuestAddr(sp.wrapping_add(4)), regs.d[0])
        .ok()?;
    call_trap(cpu, bus, trap, sp)
}

/// Call the routine, with the state of its key at `sp`.
fn call_trap(cpu: &mut M68kCpu, bus: &mut RamBus, trap: KeyTrap, sp: u32) -> Option<()> {
    bus.write_long(GuestAddr(sp), trap.state).ok()?;
    let vector = trap_vector(&trap);
    let frame = cpu
        .push_frame(bus, sp, cpu.regs().sr, KEY_RETURN, vector)
        .ok()?;
    cpu.set_a(7, frame);
    cpu.set_d(0, trap.d0);
    cpu.set_pc(GuestAddr(trap.handler));
    Some(())
}

/// A routine has come back to [`KEY_RETURN`]: the next one of its key, or back
/// to where the key found the program.
pub(crate) fn leave_trap<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
) -> Option<()> {
    let sp = cpu.a(7);
    let state = bus.read_long(GuestAddr(sp)).ok()?;
    if let Some(trap) = service.trap_is_over(bus, state) {
        return call_trap(cpu, bus, trap, sp);
    }
    let kept = bus.read_long(GuestAddr(sp.wrapping_add(4))).ok()?;
    cpu.set_d(0, kept);
    cpu.set_a(7, sp.wrapping_add(8));
    cpu.set_pc(GuestAddr(KEY_RETURN + 2));
    Some(())
}

/// What the registers of the CPU are, to put them back.
pub(crate) struct Kept {
    d: [u32; 8],
    a: [u32; 8],
    sr: u16,
    pc: u32,
}

impl Kept {
    pub(crate) fn of(cpu: &M68kCpu) -> Self {
        let regs = cpu.regs();
        Self {
            d: regs.d,
            a: regs.a,
            sr: regs.sr,
            pc: cpu.pc().0,
        }
    }

    pub(crate) fn put_back(&self, cpu: &mut M68kCpu) {
        cpu.set_sr(self.sr);
        for index in 0..8 {
            cpu.set_d(index, self.d[index]);
            cpu.set_a(index, self.a[index]);
        }
        cpu.set_pc(GuestAddr(self.pc));
    }
}

/// Take the caller back from the frame at `sp`.
fn leave(cpu: &mut M68kCpu, bus: &mut RamBus, sp: u32) -> Option<()> {
    let mut at = sp.wrapping_add(4);
    for index in 0..KEPT {
        let value = bus.read_long(GuestAddr(at)).ok()?;
        match index {
            0..=6 => cpu.set_d(index + 1, value),
            _ => cpu.set_a(index - 7, value),
        }
        at = at.wrapping_add(4);
    }
    let (sr, next, above) = cpu.pop_frame(bus, at)?;
    // The frame is on this stack, whichever the caller was on.
    cpu.set_sr(cpu.regs().sr | SUPERVISOR);
    cpu.set_a(7, above);
    cpu.set_sr(sr);
    cpu.set_pc(GuestAddr(next));
    Some(())
}

/// CTRL+C in a call that a hook made: every hook under way is given up, and the
/// program that made the first call goes on.
pub(crate) fn give_up(cpu: &mut M68kCpu, bus: &mut RamBus) -> Option<()> {
    match frame(bus, true) {
        Some(frame) => leave(cpu, bus, frame),
        None => Some(()),
    }
}

/// `_EXEC` that a hook has called with a `JSR`. Human68k answers the hook at
/// once: the child starts only when the hook returns, since what changes is
/// the frame of the caller.
fn exec_in_a_hook<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
    here: &Kept,
    (at, back): (u32, u32),
) -> Option<(GatewayStep, u16)> {
    const EXEC: u16 = 0xFF4B;
    leave(cpu, bus, at)?;
    let call_pc = cpu.pc().0.wrapping_sub(2);
    let step = handle_dos(cpu, bus, service, EXEC, GuestAddr(call_pc), here.a[6]);
    if matches!(step, GatewayStep::Returned { .. }) {
        let after = Kept::of(cpu);
        let kept = after.d[1..].iter().chain(&after.a[..7]);
        for (place, value) in (1..).zip(kept) {
            bus.write_long(GuestAddr(at + place * 4), *value).ok()?;
        }
        bus.write_word(GuestAddr(at + 60), after.sr).ok()?;
        bus.write_long(GuestAddr(at + 62), after.pc).ok()?;
        here.put_back(cpu);
        cpu.set_d(0, after.d[0]);
        cpu.set_a(7, here.a[7].wrapping_add(4));
        cpu.set_pc(GuestAddr(back));
    }
    Some((step, EXEC))
}

/// The call whose place the CPU stands on, and where its caller goes on, or 0
/// when the stack is not in memory.
pub(crate) fn caller(cpu: &M68kCpu, long: impl Fn(u32) -> Option<u32>) -> (u16, u32) {
    let low = ((cpu.pc().0 & 0x00FF_FFFF) - ROUTINES) / 4;
    let sp = cpu.a(7);
    let back = long(sp).map(|back| match back & 0x00FF_FFFF {
        HOOK_RETURN => long(sp.wrapping_add(4 + KEPT as u32 * 4 + 2)),
        back => Some(back),
    });
    (0xFF00 | low as u16, back.flatten().unwrap_or(0))
}

/// The guest has come to a place of [`ROUTINES`]: do the call. With `None` the
/// stack or the frame is not in memory, or the call would have to change the
/// frame of a hook that waits for its return.
pub(crate) fn arrive<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
) -> Option<(GatewayStep, u16)> {
    let here = Kept::of(cpu);
    let low = ((here.pc - ROUTINES) / 4) as u8;
    let opcode = 0xFF00 | u16::from(low);
    let sp = here.a[7];
    let back = bus.read_long(GuestAddr(sp)).ok()? & 0x00FF_FFFF;
    let framed = back == HOOK_RETURN && here.sr & SUPERVISOR != 0;
    let mut call_pc = here.pc;
    if framed {
        // The hook is done with it. The call goes on from the caller, who may
        // be in user mode, and to whom `_SUPER` gives another.
        leave(cpu, bus, sp)?;
        call_pc = cpu.pc().0.wrapping_sub(2);
    } else {
        if matches!(opcode, 0xFF20 | 0xFFF6) {
            return None;
        }
        if opcode == 0xFF4B {
            if let Some(frame) = frame(bus, false) {
                return exec_in_a_hook(cpu, bus, service, &here, (frame, back));
            }
        }
        cpu.set_a(7, sp.wrapping_add(4));
        cpu.set_pc(GuestAddr(back));
    }
    let step = handle_dos(cpu, bus, service, opcode, GuestAddr(call_pc), here.a[6]);
    match step {
        // The hook's frame stays while the call waits.
        GatewayStep::Blocked => here.put_back(cpu),
        GatewayStep::Returned { .. } if framed => count_out(bus)?,
        _ => {}
    }
    Some((step, opcode))
}
