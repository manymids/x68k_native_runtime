//! M0 boot of the reference machine.
//!
//! Interrupt delivery stays on. The synthetic M3 runner is the one that holds
//! interrupts, because that image has no handler.

use xnr_abi::{arrive_m1, handle_m1, m1_rom_call, M1Arrival, M1Step, M1Target, Service};
use xnr_cpu::{GatewayCall, M68kCpu, RunExit};
use xnr_iocs::identify_ipl;
use xnr_machine::RamBus;
use xnr_types::GuestAddr;

use crate::cursor::CursorWork;
use crate::layout::Layouts;

/// The shell's first echoed line, as 8×16 CGROM cells on text VRAM.
const PROMPT_CODES: &[u8] = b"A>ECHO OFF";

/// How far an automated boot looks, in instructions.
pub const M0_STEP_LIMIT: u64 = 16_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct M0Stop {
    pub steps: u64,
    pub prompt: bool,
    pub fault: Option<u32>,
    pub pc: u32,
    pub sr: u16,
    pub a7: u32,
    pub d: [u32; 8],
    pub a: [u32; 8],
    /// Main RAM at the stop. Guest address 0 is the first byte.
    pub ram: Vec<u8>,
    /// Text VRAM at the stop, or empty when the window was not mapped.
    pub tvram: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum M0Error {
    Ipl,
    Cgrom,
}

/// M0 stop plus the IOCS entry the ROM check named. `None` means the check failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct M1Stop {
    pub boot: M0Stop,
    pub iocs_entry: Option<u32>,
    /// Times the ROM entry and a ROM secondary were both still in place
    /// for `$16`, `$20`, `$21` or `$23`. Traced `_FNTADR` inputs and
    /// `_B_LOCATE` in that count are replaced. The others still enter the guest.
    pub rom_calls: u64,
    /// Times the service returned a result. A declined call stays in `rom_calls` only.
    pub replaced: u64,
}

/// Boot the XVI image until `A>ECHO OFF` appears or `limit` instructions run.
pub fn boot_m0(ipl: Vec<u8>, disk: Vec<u8>, cgrom: Vec<u8>, limit: u64) -> Result<M0Stop, M0Error> {
    boot_m0_until(ipl, disk, cgrom, limit, PROMPT_CODES)
}

fn boot_m0_until(
    ipl: Vec<u8>,
    disk: Vec<u8>,
    cgrom: Vec<u8>,
    limit: u64,
    stop: &[u8],
) -> Result<M0Stop, M0Error> {
    let mut bus = RamBus::xvi();
    bus.install_ipl(ipl).map_err(|_| M0Error::Ipl)?;
    bus.install_cgrom(cgrom).map_err(|_| M0Error::Cgrom)?;
    bus.insert_xdf(disk);
    let mut cpu = M68kCpu::new();
    cpu.reset(&mut bus);
    let mut steps = 0u64;
    loop {
        if steps >= limit {
            let seen = text_visible(&mut bus, stop);
            return Ok(finish(&mut bus, &cpu, steps, seen));
        }
        steps += 1;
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
        if steps.is_multiple_of(1_000_000) && text_visible(&mut bus, stop) {
            return Ok(finish(&mut bus, &cpu, steps, true));
        }
    }
}

/// M1 boot. Traced `_FNTADR` inputs and `_B_LOCATE` are replaced. Every other
/// call stays on the guest. `rom_calls` counts matches of the ROM entry, replaced or not.
/// `replaced` counts only the calls the service answered.
pub fn boot_m1(ipl: Vec<u8>, disk: Vec<u8>, cgrom: Vec<u8>, limit: u64) -> Result<M1Stop, M0Error> {
    boot_m1_until(ipl, disk, cgrom, limit, PROMPT_CODES)
}

fn boot_m1_until(
    ipl: Vec<u8>,
    disk: Vec<u8>,
    cgrom: Vec<u8>,
    limit: u64,
    stop: &[u8],
) -> Result<M1Stop, M0Error> {
    let iocs_entry = identify_ipl(&ipl).map(|found| found.iocs_entry);
    let (table, fn_slot) = iocs_gate_layout();
    let mut bus = RamBus::xvi();
    bus.install_ipl(ipl).map_err(|_| M0Error::Ipl)?;
    bus.install_cgrom(cgrom).map_err(|_| M0Error::Cgrom)?;
    bus.insert_xdf(disk);
    let mut cpu = M68kCpu::new();
    cpu.reset(&mut bus);
    let mut service = M1Service::new();
    let mut steps = 0u64;
    let mut rom_calls = 0u64;
    let mut replaced = 0u64;
    loop {
        if steps >= limit {
            let seen = text_visible(&mut bus, stop);
            return Ok(M1Stop {
                boot: finish(&mut bus, &cpu, steps, seen),
                iocs_entry,
                rom_calls,
                replaced,
            });
        }
        steps += 1;
        let target = M1Target {
            entry: iocs_entry,
            table,
            fn_slot,
            secondary: reference_secondary(cpu.regs().d[0]),
        };
        if let M1Arrival::Exited { .. } = m1_turn(
            &mut cpu,
            &mut bus,
            &mut service,
            target,
            &mut rom_calls,
            &mut replaced,
        ) {
            let seen = text_visible(&mut bus, stop);
            return Ok(M1Stop {
                boot: finish(&mut bus, &cpu, steps, seen),
                iocs_entry,
                rom_calls,
                replaced,
            });
        }
        if steps.is_multiple_of(1_000_000) && text_visible(&mut bus, stop) {
            return Ok(M1Stop {
                boot: finish(&mut bus, &cpu, steps, true),
                iocs_entry,
                rom_calls,
                replaced,
            });
        }
    }
}

/// A machine that boots the reference images, on M0 or on M1.
pub(crate) struct Machine {
    pub cpu: M68kCpu,
    pub bus: RamBus,
    m1: Option<(M1Service, M1Target)>,
}

impl Machine {
    pub fn new((ipl, disk, cgrom): (Vec<u8>, Vec<u8>, Vec<u8>), m1: bool) -> Result<Self, M0Error> {
        let iocs_entry = identify_ipl(&ipl).map(|found| found.iocs_entry);
        let (table, fn_slot) = iocs_gate_layout();
        let mut bus = RamBus::xvi();
        bus.install_ipl(ipl).map_err(|_| M0Error::Ipl)?;
        bus.install_cgrom(cgrom).map_err(|_| M0Error::Cgrom)?;
        bus.insert_xdf(disk);
        let mut cpu = M68kCpu::new();
        cpu.reset(&mut bus);
        let m1 = m1.then(|| {
            let target = M1Target {
                entry: iocs_entry,
                table,
                fn_slot,
                secondary: None,
            };
            (M1Service::new(), target)
        });
        Ok(Self { cpu, bus, m1 })
    }
}

/// One instruction or one replaced call. `false` when the guest has left.
pub(crate) fn machine_turn(machine: &mut Machine) -> bool {
    let Machine { cpu, bus, m1 } = machine;
    if let Some((service, target)) = m1 {
        target.secondary = reference_secondary(cpu.regs().d[0]);
        let (mut calls, mut replaced) = (0, 0);
        let turn = m1_turn(cpu, bus, service, *target, &mut calls, &mut replaced);
        return !matches!(turn, M1Arrival::Exited { .. });
    }
    match cpu.step(bus) {
        RunExit::Gateway(call) => enter_guest(cpu, bus, call),
        RunExit::Trap { number } => {
            cpu.take_trap(bus, number);
        }
        RunExit::Aline { .. } => {
            cpu.take_aline_exception(bus);
        }
        RunExit::Illegal { .. } => {
            cpu.take_illegal_exception(bus);
        }
        RunExit::Stepped { .. } => {}
        RunExit::Breakpoint { .. } | RunExit::Stopped => return false,
    }
    true
}

/// The calls M1 answers.
struct M1Service {
    cursor: CursorWork,
}

impl M1Service {
    fn new() -> Self {
        let work = Layouts::builtin().expect("iocs work layout").iocswork;
        Self {
            cursor: CursorWork::new(&work).expect("cursor work"),
        }
    }
}

impl Service for M1Service {
    fn serve(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        entry: &xnr_abi::Entry,
    ) -> Option<xnr_abi::ServiceOutcome> {
        match entry.iocs_function {
            Some(0x23) => self.cursor.locate(cpu, bus),
            _ => FontService.serve(cpu, bus, entry),
        }
    }
}

/// ROM `_FNTADR` (`$FF6D76`) for the ASCII path that does not read SRAM and
/// does not call the 12-byte subroutine. Other inputs are declined, so the
/// ROM routine runs.
struct FontService;

impl Service for FontService {
    fn serve(
        &mut self,
        cpu: &mut M68kCpu,
        _bus: &mut RamBus,
        entry: &xnr_abi::Entry,
    ) -> Option<xnr_abi::ServiceOutcome> {
        if entry.iocs_function != Some(0x16) {
            return None;
        }
        let d1 = cpu.regs().d[1] & 0xFFFF;
        if d1 >= 0x2121 {
            return None;
        }
        let code = d1 & 0xFF;
        if matches!(code, 0x5C | 0x7E | 0x7C) {
            return None;
        }
        let d2 = cpu.regs().d[2] & 0xFF;
        if d2 == 6 {
            return None;
        }
        if d2 == 8 {
            cpu.set_d(0, 0x00F3_A800 + code * 16);
            cpu.set_d(1, 0x0008_0000);
            cpu.set_d(2, 0x0F);
        } else {
            cpu.set_d(0, 0x00F3_D000 + code * 0x30);
            cpu.set_d(1, 0x000C_0001);
            cpu.set_d(2, 0x17);
        }
        Some(xnr_abi::ServiceOutcome::Return { cost: 0 })
    }
}

/// ROM routine reached from `$FF1E10` through the `$400` table.
/// `$16` is `$FF6D76`, `$20` is `$FF755C`, `$21` is `$FF756C`, `$23` is
/// `$FF75A6`. `$058F98`, `$057D80`, `$057D8E` and `$057DC6` are the resident
/// copies, and by then TRAP #15 is `$05AD80`.
fn reference_secondary(function: u32) -> Option<u32> {
    match function & 0xFF {
        0x16 => Some(0x00FF_6D76),
        0x20 => Some(0x00FF_755C),
        0x21 => Some(0x00FF_756C),
        0x23 => Some(0x00FF_75A6),
        _ => None,
    }
}

fn iocs_gate_layout() -> (u32, u32) {
    let vectors = Layouts::builtin().expect("vector layout").vectors;
    let table = vectors.get("iocs_vector_table").expect("iocs table").offset;
    let slot = vectors.get("iocs_function_slot").expect("iocs slot").offset;
    (table, slot)
}

fn m1_turn<S: Service>(
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    service: &mut S,
    target: M1Target,
    rom_calls: &mut u64,
    replaced: &mut u64,
) -> M1Arrival {
    match arrive_m1(cpu, bus, service, target) {
        // Nothing M1 replaces waits.
        M1Arrival::Continue | M1Arrival::Blocked => {}
        M1Arrival::Returned => {
            *replaced += 1;
            return M1Arrival::Returned;
        }
        M1Arrival::Exited { code } => {
            *replaced += 1;
            return M1Arrival::Exited { code };
        }
    }
    match cpu.step(bus) {
        RunExit::Gateway(call) => {
            if m1_rom_call(bus, cpu, call, target) {
                *rom_calls += 1;
            }
            match handle_m1(cpu, bus, call, service, target) {
                M1Step::Native(xnr_abi::GatewayStep::Exited { code }) => {
                    *replaced += 1;
                    return M1Arrival::Exited { code };
                }
                M1Step::Native(xnr_abi::GatewayStep::Returned { .. }) => {
                    *replaced += 1;
                }
                M1Step::Native(_) => {}
                M1Step::Guest => enter_guest(cpu, bus, call),
            }
        }
        RunExit::Trap { number } => {
            cpu.take_trap(bus, number);
        }
        RunExit::Aline { .. } => {
            cpu.take_aline_exception(bus);
        }
        RunExit::Illegal { .. } => {
            cpu.take_illegal_exception(bus);
        }
        _ => {}
    }
    M1Arrival::Continue
}

fn enter_guest(cpu: &mut M68kCpu, bus: &mut RamBus, call: GatewayCall) {
    match call {
        GatewayCall::Iocs => {
            cpu.take_trap(bus, 15);
        }
        GatewayCall::Dos { .. } | GatewayCall::Fe { .. } | GatewayCall::Fline { .. } => {
            cpu.take_fline_exception(bus);
        }
    }
}

fn finish(bus: &mut RamBus, cpu: &M68kCpu, steps: u64, prompt: bool) -> M0Stop {
    M0Stop {
        steps,
        prompt,
        fault: bus.first_fault(),
        pc: cpu.pc().0,
        sr: cpu.regs().sr,
        a7: cpu.regs().a[7],
        d: cpu.regs().d,
        a: cpu.regs().a,
        ram: bus.ram().to_vec(),
        tvram: bus
            .tvram_mut()
            .map(|image| image.to_vec())
            .unwrap_or_default(),
    }
}

fn text_visible(bus: &mut RamBus, codes: &[u8]) -> bool {
    let mut glyphs = vec![[0u8; 16]; codes.len()];
    let base = 0x00F3_A800u32;
    for (code_index, code) in codes.iter().enumerate() {
        let start = base + u32::from(*code) * 16;
        for line in 0..16u32 {
            glyphs[code_index][line as usize] = bus.read_byte(GuestAddr(start + line)).unwrap_or(0);
        }
    }
    let Some(tvram) = bus.tvram_mut() else {
        return false;
    };
    for row in 0..64u16 {
        for col in 0..(128 - codes.len() as u16) {
            if (0..codes.len()).all(|index| cell(tvram, col + index as u16, row) == glyphs[index]) {
                return true;
            }
        }
    }
    false
}

fn cell(tvram: &[u8], col: u16, row: u16) -> [u8; 16] {
    let x = u32::from(col) * 8;
    let y0 = u32::from(row) * 16;
    let mut out = [0u8; 16];
    for line in 0..16u32 {
        let addr = ((y0 + line) * 128 + (x >> 3)) as usize;
        out[line as usize] = tvram.get(addr).copied().unwrap_or(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use xnr_abi::Unimplemented;

    #[test]
    fn replaced_fntadr_matches_the_rom_around_the_call() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let Ok(ipl) = std::fs::read(root.join("keropi/IPLROMXV.DAT")) else {
            eprintln!("skip: IPL image is not present");
            return;
        };
        for (d1, d2, steps_at_most) in [(0x41u32, 8u32, 80u64), (0x41, 0, 80), (0x20, 8, 80)] {
            let (m0_after, m0_steps) = run_rom(&ipl, d1, d2);
            let (m1_after, m1_steps) = run_m1(&ipl, d1, d2);
            assert!(m0_steps > m1_steps, "d1 {d1:X} d2 {d2:X}");
            assert!(m0_steps <= steps_at_most);
            assert_eq!(m1_steps, 1);
            assert_eq!(m0_after.pc, m1_after.pc);
            assert_eq!(m0_after.sr, m1_after.sr);
            assert_eq!(m0_after.d, m1_after.d);
            assert_eq!(m0_after.a, m1_after.a);
            assert_eq!(m0_after.tvram, m1_after.tvram);
            assert_eq!(m0_after.fault, None);
            assert_eq!(m1_after.fault, None);
            let mut stack = Vec::new();
            for (index, (left, right)) in m0_after.ram.iter().zip(&m1_after.ram).enumerate() {
                if left != right {
                    stack.push(index);
                }
            }
            assert!(
                stack.iter().all(|addr| (0x7FEF..0x8000).contains(addr)),
                "d1 {d1:X} d2 {d2:X} ram {stack:X?}"
            );
            assert!(!stack.is_empty());
        }
    }

    fn run_rom(ipl: &[u8], d1: u32, d2: u32) -> (M0Stop, u64) {
        let (mut cpu, mut bus) = plant_fntadr(ipl, d1, d2);
        let mut steps = 0u64;
        loop {
            steps += 1;
            assert!(steps < 200, "rom did not return");
            match cpu.step(&mut bus) {
                RunExit::Gateway(GatewayCall::Iocs) => {
                    cpu.take_trap(&mut bus, 15);
                }
                RunExit::Gateway(_) => {
                    cpu.take_fline_exception(&mut bus);
                }
                RunExit::Trap { number } => {
                    cpu.take_trap(&mut bus, number);
                }
                RunExit::Aline { .. } => {
                    cpu.take_aline_exception(&mut bus);
                }
                RunExit::Illegal { .. } => {
                    cpu.take_illegal_exception(&mut bus);
                }
                _ => {}
            }
            if cpu.pc().0 == 0x2002 {
                return (finish(&mut bus, &cpu, steps, false), steps);
            }
        }
    }

    fn run_m1(ipl: &[u8], d1: u32, d2: u32) -> (M0Stop, u64) {
        let (mut cpu, mut bus) = plant_fntadr(ipl, d1, d2);
        let target = M1Target {
            entry: Some(0x00FF_1E10),
            table: 0x400,
            fn_slot: 0x0A0E,
            secondary: Some(0x00FF_6D76),
        };
        let mut service = FontService;
        let mut counted = 0u64;
        let mut replaced = 0u64;
        let arrival = m1_turn(
            &mut cpu,
            &mut bus,
            &mut service,
            target,
            &mut counted,
            &mut replaced,
        );
        assert_eq!(arrival, M1Arrival::Continue);
        assert_eq!(counted, 1);
        assert_eq!(replaced, 1);
        assert_eq!(cpu.pc().0, 0x2002);
        (finish(&mut bus, &cpu, 1, false), 1)
    }

    fn plant_fntadr(ipl: &[u8], d1: u32, d2: u32) -> (M68kCpu, RamBus) {
        let mut bus = RamBus::xvi();
        bus.install_ipl(ipl.to_vec()).unwrap();
        bus.set_interrupt_delivery(false);
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        bus.write_long(GuestAddr(0x400 + 0x16 * 4), 0x00FF_6D76)
            .unwrap();
        bus.write_word(GuestAddr(0x2000), 0x4E4F).unwrap();
        bus.write_word(GuestAddr(0x2002), 0x4E71).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x8000);
        cpu.set_d(0, 0x16);
        cpu.set_d(1, d1);
        cpu.set_d(2, d2);
        cpu.set_d(3, 0x3333_3333);
        cpu.set_a(0, 0x2222_2222);
        cpu.set_pc(GuestAddr(0x2000));
        (cpu, bus)
    }

    #[test]
    fn m0_reaches_the_echo_off_prompt() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let Ok(ipl) = std::fs::read(root.join("keropi/IPLROMXV.DAT")) else {
            eprintln!("skip: IPL image is not present");
            return;
        };
        let Ok(disk) = std::fs::read(root.join("HUMAN302.XDF")) else {
            eprintln!("skip: disk image is not present");
            return;
        };
        let Ok(cgrom) = std::fs::read(root.join("keropi/cgrom.dat")) else {
            eprintln!("skip: CGROM image is not present");
            return;
        };
        let stop = boot_m0(ipl, disk, cgrom, M0_STEP_LIMIT).unwrap();
        eprintln!("m0 prompt steps {}", stop.steps);
        assert_eq!(stop.fault, None);
        assert!(stop.prompt, "steps {} pc {:08X}", stop.steps, stop.pc);
        assert!(stop.steps > 1_000_000, "steps {}", stop.steps);
    }

    #[test]
    fn m1_names_the_entry_and_still_reaches_the_prompt() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let Ok(ipl) = std::fs::read(root.join("keropi/IPLROMXV.DAT")) else {
            eprintln!("skip: IPL image is not present");
            return;
        };
        let Ok(disk) = std::fs::read(root.join("HUMAN302.XDF")) else {
            eprintln!("skip: disk image is not present");
            return;
        };
        let Ok(cgrom) = std::fs::read(root.join("keropi/cgrom.dat")) else {
            eprintln!("skip: CGROM image is not present");
            return;
        };
        let stop = boot_m1(ipl, disk, cgrom, M0_STEP_LIMIT).unwrap();
        assert_eq!(stop.iocs_entry, Some(0x00FF_1E10));
        assert_eq!(stop.rom_calls, 709, "rom calls {}", stop.rom_calls);
        assert_eq!(stop.replaced, 0, "replaced {}", stop.replaced);
        assert_eq!(stop.boot.fault, None);
        assert!(
            stop.boot.prompt,
            "steps {} pc {:08X}",
            stop.boot.steps, stop.boot.pc
        );
    }

    fn reference_images() -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let ipl = std::fs::read(root.join("keropi/IPLROMXV.DAT")).ok()?;
        let disk = std::fs::read(root.join("HUMAN302.XDF")).ok()?;
        let cgrom = std::fs::read(root.join("keropi/cgrom.dat")).ok()?;
        Some((ipl, disk, cgrom))
    }

    fn differing(left: &[u8], right: &[u8]) -> usize {
        left.iter().zip(right).filter(|(a, b)| a != b).count() + left.len().abs_diff(right.len())
    }

    #[test]
    fn m1_prompt_matches_m0_register_and_memory() {
        let Some((ipl, disk, cgrom)) = reference_images() else {
            eprintln!("skip: reference images are not present");
            return;
        };
        let m0 = boot_m0(ipl.clone(), disk.clone(), cgrom.clone(), M0_STEP_LIMIT).unwrap();
        let m1 = boot_m1(ipl, disk, cgrom, M0_STEP_LIMIT).unwrap().boot;
        assert_eq!(m1.steps, m0.steps);
        assert_eq!(m1.pc, m0.pc);
        assert_eq!(m1.sr, m0.sr);
        assert_eq!(m1.d, m0.d);
        assert_eq!(m1.a, m0.a);
        assert_eq!(m1.fault, m0.fault);
        assert_eq!(m1.prompt, m0.prompt);
        let ram = differing(&m0.ram, &m1.ram);
        let tvram = differing(&m0.tvram, &m1.tvram);
        assert_eq!(ram, 0, "ram bytes");
        assert_eq!(tvram, 0, "tvram bytes");
    }

    const SECTOR: usize = 1024;
    const FAT_OFF: usize = SECTOR;
    const FAT_LEN: usize = 4 * SECTOR;
    const ROOT_OFF: usize = 5 * SECTOR;
    const ROOT_ENTRIES: usize = 192;
    const DATA_SECTOR: usize = 11;

    fn fat_get(fat: &[u8], index: usize) -> u16 {
        let offset = (index * 3) / 2;
        let word = u16::from(fat[offset]) | (u16::from(fat[offset + 1]) << 8);
        if index & 1 == 1 {
            (word >> 4) & 0xFFF
        } else {
            word & 0xFFF
        }
    }

    fn fat_set(fat: &mut [u8], index: usize, value: u16) {
        let offset = (index * 3) / 2;
        let mut word = u16::from(fat[offset]) | (u16::from(fat[offset + 1]) << 8);
        if index & 1 == 1 {
            word = (word & 0x000F) | ((value & 0xFFF) << 4);
        } else {
            word = (word & 0xF000) | (value & 0xFFF);
        }
        fat[offset] = (word & 0xFF) as u8;
        fat[offset + 1] = (word >> 8) as u8;
    }

    fn inject_x(image: &mut [u8], payload: &[u8], name: &[u8; 11]) -> bool {
        let mut fat = image[FAT_OFF..FAT_OFF + FAT_LEN].to_vec();
        let mut parts = Vec::new();
        let mut offset = 0usize;
        while offset < payload.len() {
            let Some(cluster) = (2..0xFF0).find(|&index| fat_get(&fat, index) == 0) else {
                return false;
            };
            let n = (payload.len() - offset).min(SECTOR);
            fat_set(&mut fat, cluster, 0xFFF);
            parts.push((cluster, offset, n));
            offset += n;
        }
        if parts.is_empty() {
            return false;
        }
        for i in 0..parts.len() {
            let next = if i + 1 == parts.len() {
                0xFFF
            } else {
                parts[i + 1].0 as u16
            };
            fat_set(&mut fat, parts[i].0, next);
        }
        image[FAT_OFF..FAT_OFF + FAT_LEN].copy_from_slice(&fat);
        let first = parts[0].0 as u16;
        for (cluster, at_payload, n) in parts {
            let at = (DATA_SECTOR + cluster - 2) * SECTOR;
            image[at..at + SECTOR].fill(0);
            image[at..at + n].copy_from_slice(&payload[at_payload..at_payload + n]);
        }
        let Some(slot) = (0..ROOT_ENTRIES).find(|&index| {
            let at = ROOT_OFF + index * 32;
            image[at] == 0x00 || image[at] == 0xE5
        }) else {
            return false;
        };
        let at = ROOT_OFF + slot * 32;
        image[at..at + 32].fill(0);
        image[at..at + 11].copy_from_slice(name);
        image[at + 11] = 0x20;
        image[at + 26] = first as u8;
        image[at + 27] = (first >> 8) as u8;
        image[at + 28..at + 32].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        true
    }

    /// Comment out `IOCS.X`, place the program, and run it from `AUTOEXEC.BAT`.
    /// `name` is four characters.
    fn disk_without_iocs(base: &[u8], program: &[u8], name: &str) -> Option<Vec<u8>> {
        let mut image = base.to_vec();
        let marker = b"DEVICE    = \\SYS\\IOCS.X";
        let j = image.windows(marker.len()).position(|w| w == marker)?;
        image[j] = b'*';
        let auto = (0..ROOT_ENTRIES).find(|&k| {
            let at = ROOT_OFF + k * 32;
            &image[at..at + 8] == b"AUTOEXEC"
        })?;
        let at = ROOT_OFF + auto * 32;
        let cluster = usize::from(u16::from(image[at + 26]) | (u16::from(image[at + 27]) << 8));
        let off = (DATA_SECTOR + cluster - 2) * SECTOR;
        let body = format!("ECHO OFF\r\n{name}\r\n\x1a").into_bytes();
        image[off..off + SECTOR].fill(0);
        image[off..off + body.len()].copy_from_slice(&body);
        image[at + 28..at + 32].copy_from_slice(&(body.len() as u32).to_le_bytes());
        let entry: [u8; 11] = format!("{name:<8}X  ").into_bytes().try_into().ok()?;
        if !inject_x(&mut image, program, &entry) {
            return None;
        }
        Some(image)
    }

    #[test]
    fn replaced_fntadr_runs_when_iocs_x_is_absent() {
        let Some((ipl, disk, cgrom)) = reference_images() else {
            eprintln!("skip: reference images are not present");
            return;
        };
        let program = include_bytes!("../../../tests/guest/fnt/fntp.x");
        let Some(image) = disk_without_iocs(&disk, program, "FNTP") else {
            panic!("the reference disk has no IOCS.X line");
        };
        let stop_at = b"00F3AFA0";
        let limit = 24_000_000;
        let font = cgrom.clone();
        let m0 = boot_m0_until(ipl.clone(), image.clone(), cgrom.clone(), limit, stop_at).unwrap();
        let m1 = boot_m1_until(ipl, image, font.clone(), limit, stop_at).unwrap();
        if !m0.prompt || !m1.boot.prompt || differing(&m0.tvram, &m1.boot.tvram) != 0 {
            eprintln!(
                "m0 steps {} seen {}\n{}",
                m0.steps,
                m0.prompt,
                screen_text(&m0.tvram, &font)
            );
            eprintln!(
                "m1 steps {} seen {} replaced {}\n{}",
                m1.boot.steps,
                m1.boot.prompt,
                m1.replaced,
                screen_text(&m1.boot.tvram, &font)
            );
        }
        assert_eq!(m0.fault, None);
        assert_eq!(m1.boot.fault, None);
        assert!(m0.prompt, "m0 steps {} pc {:08X}", m0.steps, m0.pc);
        assert!(
            m1.boot.prompt,
            "m1 steps {} pc {:08X} replaced {}",
            m1.boot.steps, m1.boot.pc, m1.replaced
        );
        assert_eq!(m1.replaced, 7, "replaced {}", m1.replaced);
        assert_eq!(differing(&m0.tvram, &m1.boot.tvram), 0);
    }

    /// VER-002 for `$23`: the ROM and M1 start from the same registers and the
    /// same cursor work, and end with the same ones.
    #[test]
    fn replaced_locate_matches_the_rom_around_the_call() {
        let Some((ipl, _, _)) = reference_images() else {
            eprintln!("skip: reference images are not present");
            return;
        };
        let mut seed = 0x2545_F491u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let (mut erased, mut refused) = (0, 0);
        for round in 0..600 {
            // Small limits put the arguments on both sides of them.
            let limits = ((next() % 100) << 16) | (next() % 33);
            let state = [
                next() as u8 & 1,
                if next() & 1 == 0 { 0 } else { 0xFF },
                u8::from(next() % 4 == 0),
            ];
            // With the cursor on the screen the ROM draws at the position, and a
            // wild one leaves the text VRAM. Any position is tried without it.
            let position = if round % 7 == 0 && state[0] == 0 {
                next()
            } else {
                next() & 0x3F_001F
            };
            let d1 = match next() % 6 {
                0 => next() | 0xFFFF,
                1 => next(),
                _ => (next() & 0xFFFF_0000) | (next() % 110),
            };
            let d2 = if next() % 8 == 0 { next() } else { next() % 36 };
            let ccr = next() as u16 & 0x1F;
            let plant = || {
                let (mut cpu, mut bus) = plant_fntadr(&ipl, d1, d2);
                cpu.set_d(0, 0x23);
                cpu.set_sr(0x2700 | ccr);
                bus.write_long(GuestAddr(0x400 + 0x23 * 4), 0x00FF_75A6)
                    .unwrap();
                bus.write_long(GuestAddr(0x970), limits).unwrap();
                bus.write_long(GuestAddr(0x974), position).unwrap();
                for (index, value) in state.iter().enumerate() {
                    bus.write_byte(GuestAddr(0x991 + index as u32), *value)
                        .unwrap();
                }
                (cpu, bus)
            };
            let what = format!(
                "round {round} d1 {d1:X} d2 {d2:X} limits {limits:X} at {position:X} {state:X?}"
            );
            let (mut cpu, mut bus) = plant();
            let mut steps = 0;
            while cpu.pc().0 != 0x2002 {
                steps += 1;
                assert!(steps < 400, "{what}");
                if let RunExit::Gateway(call) = cpu.step(&mut bus) {
                    enter_guest(&mut cpu, &mut bus, call);
                }
            }
            let rom = finish(&mut bus, &cpu, steps, false);

            let (mut cpu, mut bus) = plant();
            let target = M1Target {
                entry: Some(0x00FF_1E10),
                table: 0x400,
                fn_slot: 0x0A0E,
                secondary: reference_secondary(0x23),
            };
            let mut count = 0;
            m1_turn(
                &mut cpu,
                &mut bus,
                &mut M1Service::new(),
                target,
                &mut 0,
                &mut count,
            );
            assert_eq!(count, 1, "{what}");
            erased += u32::from(state[0] != 0 && state[2] == 0);
            let m1 = finish(&mut bus, &cpu, 1, false);
            refused += u32::from(m1.d[0] == 0xFFFF_FFFF && position != 0xFFFF_FFFF);
            assert_eq!(
                (m1.pc, m1.sr, m1.d, m1.a),
                (rom.pc, rom.sr, rom.d, rom.a),
                "{what}"
            );
            assert_eq!((m1.fault, rom.fault), (None, None), "{what}");
            assert!(m1.tvram == rom.tvram, "{what}");
            let ram: Vec<usize> = (0..rom.ram.len())
                .filter(|at| rom.ram[*at] != m1.ram[*at] && !(0x7FC0..0x8000).contains(at))
                .collect();
            assert!(ram.is_empty(), "{what} ram {ram:X?}");
        }
        assert!(erased > 100 && refused > 50);
    }

    /// The CCR shows when a guest hook calls the old secondary itself.
    #[test]
    fn replaced_locate_leaves_the_rom_flags_at_its_rts() {
        let Some((ipl, _, _)) = reference_images() else {
            eprintln!("skip: reference images are not present");
            return;
        };
        for (d1, position) in [
            (0xFFFFu32, 0x0003_0004u32),
            (200, 0x0003_0004),
            (5, 0x0003_0004),
            (5, 0),
            (5, 0x8000_0000),
        ] {
            let run = |native: bool| {
                let (mut cpu, mut bus) = plant_fntadr(&ipl, d1, 6);
                bus.write_long(GuestAddr(0x970), 0x005F_001E).unwrap();
                bus.write_long(GuestAddr(0x974), position).unwrap();
                bus.write_long(GuestAddr(0x7FFC), 0x2002).unwrap();
                cpu.set_d(0, 0x23);
                cpu.set_a(7, 0x7FFC);
                cpu.set_sr(0x2710);
                cpu.set_pc(GuestAddr(0x00FF_75A6));
                let target = M1Target {
                    entry: Some(0x00FF_1E10),
                    table: 0x400,
                    fn_slot: 0x0A0E,
                    secondary: reference_secondary(0x23),
                };
                for _ in 0..100 {
                    if cpu.pc().0 == 0x2002 {
                        break;
                    }
                    if native {
                        let turn = arrive_m1(&mut cpu, &mut bus, &mut M1Service::new(), target);
                        assert_eq!(turn, M1Arrival::Returned);
                    } else {
                        cpu.step(&mut bus);
                    }
                }
                assert_eq!(cpu.pc().0, 0x2002);
                (cpu.regs().d, cpu.regs().a, cpu.regs().sr)
            };
            assert_eq!(run(true), run(false), "d1 {d1:X} at {position:X}");
        }
    }

    /// T-STATE-001: the guest rewrites the IOCS work, and the next replaced
    /// call uses it. The expected lines are what the oracle printed.
    #[test]
    fn replaced_locate_follows_the_work_the_guest_rewrote() {
        let Some((ipl, disk, cgrom)) = reference_images() else {
            eprintln!("skip: reference images are not present");
            return;
        };
        let program = include_bytes!("../../../tests/guest/locate/locp.x");
        let image = disk_without_iocs(&disk, program, "LOCP").expect("IOCS.X line");
        let limit = 24_000_000;
        let end = b"LOCEND";
        let m0 = boot_m0_until(ipl.clone(), image.clone(), cgrom.clone(), limit, end).unwrap();
        let m1 = boot_m1_until(ipl, image, cgrom.clone(), limit, end).unwrap();
        assert!(
            m0.prompt && m1.boot.prompt,
            "{}",
            screen_text(&m0.tvram, &cgrom)
        );
        assert_eq!(m0.fault, None);
        assert_eq!(m1.boot.fault, None);
        // `screen_text` draws the space glyph as `#`.
        let screen = screen_text(&m1.boot.tvram, &cgrom).replace('#', " ");
        // Four words for each call: D0, the position, the state, the CCR.
        let words: Vec<&str> = screen
            .lines()
            .skip_while(|line| !line.contains(" FF00 1B "))
            .flat_map(str::split_whitespace)
            .take_while(|word| *word != "LOCEND")
            .collect();
        let shown: Vec<String> = words.chunks(4).map(|call| call.join(" ")).collect();
        let expected = [
            "0000001A 000A0005 FF00 1B",
            "000A0005 000A0005 FF00 1B",
            "00140007 00140007 FF00 1B",
            "00140007 00030004 FF00 1B",
            "FFFFFFFF 00030004 FF00 1B",
            "FFFFFFFF 00030004 FF00 1B",
            "00030004 001E000A FF00 1B",
            "001E000A 001F000B FF00 1B",
            "001F000B 00010002 0001 1B",
            "00010002 00020003 FF00 1B",
            "00020003 0000001A FF00 1B",
        ];
        assert_eq!(shown.len(), expected.len(), "{screen}");
        // The first D0 and the last position are the row the program started on.
        // The oracle typed the command, and this boot runs it from a batch file.
        assert_eq!(shown[1..10], expected[1..10], "{screen}");
        assert_eq!(shown[0][9..], expected[0][9..], "{screen}");
        assert_eq!(shown[10][..9], expected[10][..9], "{screen}");
        assert_eq!(shown[10][17..], expected[10][17..], "{screen}");
        assert_eq!(differing(&m0.tvram, &m1.boot.tvram), 0, "{screen}");
        assert!(m1.replaced >= 11, "replaced {}", m1.replaced);
    }

    fn screen_text(tvram: &[u8], cgrom: &[u8]) -> String {
        let mut glyphs = [[0u8; 16]; 128];
        for (code, glyph) in glyphs.iter_mut().enumerate() {
            let start = 0x3A800 + code * 16;
            if start + 16 <= cgrom.len() {
                glyph.copy_from_slice(&cgrom[start..start + 16]);
            }
        }
        let mut out = String::new();
        for row in 0..40u16 {
            for col in 0..80u16 {
                let here = cell(tvram, col, row);
                let ch = glyphs.iter().position(|glyph| *glyph == here);
                let drawn = match ch {
                    Some(code) if (0x20..0x7F).contains(&code) => code as u8 as char,
                    Some(_) => '#',
                    None if here == [0u8; 16] => ' ',
                    None => '.',
                };
                out.push(drawn);
            }
            out.push('\n');
        }
        out
    }

    struct Stamp;

    impl Service for Stamp {
        fn serve(
            &mut self,
            cpu: &mut M68kCpu,
            _bus: &mut RamBus,
            _entry: &xnr_abi::Entry,
        ) -> Option<xnr_abi::ServiceOutcome> {
            cpu.set_d(0, 0x42);
            Some(xnr_abi::ServiceOutcome::Return { cost: 0 })
        }
    }

    #[test]
    fn rom_secondary_differs_from_the_resident_snapshot() {
        let (table, slot) = iocs_gate_layout();
        assert_eq!(table, 0x400);
        assert_eq!(slot, 0x0A0E);
        assert_eq!(reference_secondary(0x16), Some(0x00FF_6D76));
        assert_eq!(reference_secondary(0x20), Some(0x00FF_755C));
        assert_eq!(reference_secondary(0x21), Some(0x00FF_756C));
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../reports/raw/regbase/run1_ram.bin");
        let Ok(ram) = std::fs::read(path) else {
            eprintln!("skip: prompt RAM is not present");
            return;
        };
        let trap = u32::from_be_bytes(ram[0xBC..0xC0].try_into().unwrap());
        assert_eq!(trap & 0x00FF_FFFF, 0x05AD80);
        for (function, address) in [(0x16u32, 0x058F98u32), (0x20, 0x057D80), (0x21, 0x057D8E)] {
            let at = (0x400 + function * 4) as usize;
            let value = u32::from_be_bytes(ram[at..at + 4].try_into().unwrap());
            assert_eq!(value & 0x00FF_FFFF, address, "{function:02X}");
            assert_ne!(reference_secondary(function), Some(address));
        }
    }

    #[test]
    fn m1_hook_chains_through_the_real_dispatcher() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keropi/IPLROMXV.DAT");
        let Ok(image) = std::fs::read(path) else {
            eprintln!("skip: IPL image is not present");
            return;
        };
        let mut bus = RamBus::xvi();
        bus.install_ipl(image).unwrap();
        bus.write_word(GuestAddr(0x1000), 0x4E4F).unwrap();
        bus.write_word(GuestAddr(0x1002), 0x4E71).unwrap();
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        bus.write_long(GuestAddr(0x480), 0x5000).unwrap();
        let hook = [
            0x13u8, 0xFC, 0x00, 0x01, 0x00, 0x00, 0x51, 0x00, 0x4E, 0xF9, 0x00, 0x00, 0x60, 0x00,
        ];
        for (index, byte) in hook.iter().enumerate() {
            bus.write_byte(GuestAddr(0x5000 + index as u32), *byte)
                .unwrap();
        }
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x8000);
        cpu.set_a(0, 0x1111_2222);
        cpu.set_d(0, 0x20);
        cpu.set_pc(GuestAddr(0x1000));
        let target = M1Target {
            entry: Some(0x00FF_1E10),
            table: 0x400,
            fn_slot: 0x0A0E,
            secondary: Some(0x6000),
        };
        let mut service = Stamp;
        for _ in 0..80 {
            if cpu.pc().0 == 0x1002 {
                break;
            }
            m1_turn(&mut cpu, &mut bus, &mut service, target, &mut 0, &mut 0);
        }
        assert_eq!(cpu.pc().0, 0x1002, "pc {:08X}", cpu.pc().0);
        assert_eq!(bus.read_byte(GuestAddr(0x5100)).unwrap(), 1);
        assert_eq!(cpu.regs().d[0], 0x42);
        assert_eq!(cpu.regs().a[0], 0x1111_2222);
        assert_eq!(cpu.regs().a[7], 0x8000);
        assert_eq!(bus.read_word(GuestAddr(0x0A0E)).unwrap(), 0xFFFF);
    }

    #[test]
    fn m1_trap_hook_runs_and_the_old_entry_returns() {
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        bus.write_word(GuestAddr(0x1000), 0x4E4F).unwrap();
        bus.write_long(GuestAddr(47 * 4), 0x5000).unwrap();
        bus.write_long(GuestAddr(0x480), 0x6000).unwrap();
        let hook = [
            0x13u8, 0xFC, 0x00, 0x01, 0x00, 0x00, 0x51, 0x00, 0x4E, 0xF9, 0x00, 0x00, 0x18, 0x00,
        ];
        for (index, byte) in hook.iter().enumerate() {
            bus.write_byte(GuestAddr(0x5000 + index as u32), *byte)
                .unwrap();
        }
        bus.write_word(GuestAddr(0x1800), 0x7201).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x8000);
        cpu.set_d(0, 0x20);
        cpu.set_pc(GuestAddr(0x1000));
        let target = M1Target {
            entry: Some(0x1800),
            table: 0x400,
            fn_slot: 0x0A0E,
            secondary: Some(0x6000),
        };
        let mut service = Stamp;
        for _ in 0..8 {
            if cpu.pc().0 == 0x1002 {
                break;
            }
            m1_turn(&mut cpu, &mut bus, &mut service, target, &mut 0, &mut 0);
        }
        assert_eq!(cpu.pc().0, 0x1002, "pc {:08X}", cpu.pc().0);
        assert_eq!(bus.read_byte(GuestAddr(0x5100)).unwrap(), 1);
        assert_eq!(cpu.regs().d[0], 0x42);
        assert_eq!(cpu.regs().a[7], 0x8000);
    }

    #[test]
    fn a_rewritten_ram_handler_runs_instead_of_the_service() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keropi/IPLROMXV.DAT");
        let Ok(image) = std::fs::read(path) else {
            eprintln!("skip: IPL image is not present");
            return;
        };
        let mut bus = RamBus::xvi();
        bus.install_ipl(image).unwrap();
        bus.write_word(GuestAddr(0x1000), 0x4E4F).unwrap();
        bus.write_word(GuestAddr(0x1002), 0x4E71).unwrap();
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        bus.write_long(GuestAddr(0x480), 0x5000).unwrap();
        let hook = [0x13u8, 0xFC, 0x00, 0x01, 0x00, 0x00, 0x51, 0x00, 0x4E, 0x75];
        for (index, byte) in hook.iter().enumerate() {
            bus.write_byte(GuestAddr(0x5000 + index as u32), *byte)
                .unwrap();
        }
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x8000);
        cpu.set_d(0, 0x20);
        cpu.set_pc(GuestAddr(0x1000));
        let target = M1Target {
            entry: Some(0x00FF_1E10),
            table: 0x400,
            fn_slot: 0x0A0E,
            secondary: Some(0x00FF_755C),
        };
        let mut service = Stamp;
        for _ in 0..80 {
            if cpu.pc().0 == 0x1002 {
                break;
            }
            m1_turn(&mut cpu, &mut bus, &mut service, target, &mut 0, &mut 0);
        }
        assert_eq!(cpu.pc().0, 0x1002, "pc {:08X}", cpu.pc().0);
        assert_eq!(bus.read_byte(GuestAddr(0x5100)).unwrap(), 1);
        assert_eq!(cpu.regs().d[0], 0x20);
    }

    #[test]
    fn code_at_057d80_with_d0_20_is_not_taken() {
        let mut bus = RamBus::new(0x8_0000, xnr_types::AddressMask::MC68000);
        let mark = [0x13u8, 0xFC, 0x00, 0x01, 0x00, 0x00, 0x51, 0x00];
        for (index, byte) in mark.iter().enumerate() {
            bus.write_byte(GuestAddr(0x057D80 + index as u32), *byte)
                .unwrap();
        }
        bus.write_long(GuestAddr(47 * 4), 0x00FF_1E10).unwrap();
        bus.write_long(GuestAddr(0x480), 0x00FF_755C).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x7000);
        cpu.set_d(0, 0x20);
        cpu.set_pc(GuestAddr(0x057D80));
        let target = M1Target {
            entry: Some(0x00FF_1E10),
            table: 0x400,
            fn_slot: 0x0A0E,
            secondary: Some(0x00FF_755C),
        };
        let mut service = Stamp;
        m1_turn(&mut cpu, &mut bus, &mut service, target, &mut 0, &mut 0);
        assert_eq!(bus.read_byte(GuestAddr(0x5100)).unwrap(), 1);
        assert_eq!(cpu.regs().d[0], 0x20);
        assert_eq!(cpu.pc().0, 0x057D88);
    }

    #[test]
    fn a_resident_trap_vector_runs_on_the_guest_path() {
        let mut bus = RamBus::new(0x8_0000, xnr_types::AddressMask::MC68000);
        bus.write_word(GuestAddr(0x1000), 0x4E4F).unwrap();
        bus.write_word(GuestAddr(0x1002), 0x4E71).unwrap();
        bus.write_long(GuestAddr(47 * 4), 0x05AD80).unwrap();
        bus.write_long(GuestAddr(0x480), 0x00FF_755C).unwrap();
        let hook = [0x13u8, 0xFC, 0x00, 0x01, 0x00, 0x00, 0x51, 0x00, 0x4E, 0x73];
        for (index, byte) in hook.iter().enumerate() {
            bus.write_byte(GuestAddr(0x05AD80 + index as u32), *byte)
                .unwrap();
        }
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x7000);
        cpu.set_d(0, 0x20);
        cpu.set_pc(GuestAddr(0x1000));
        let target = M1Target {
            entry: Some(0x00FF_1E10),
            table: 0x400,
            fn_slot: 0x0A0E,
            secondary: Some(0x00FF_755C),
        };
        let mut service = Stamp;
        for _ in 0..8 {
            if cpu.pc().0 == 0x1002 {
                break;
            }
            m1_turn(&mut cpu, &mut bus, &mut service, target, &mut 0, &mut 0);
        }
        assert_eq!(cpu.pc().0, 0x1002, "pc {:08X}", cpu.pc().0);
        assert_eq!(bus.read_byte(GuestAddr(0x5100)).unwrap(), 1);
        assert_eq!(cpu.regs().d[0], 0x20);
    }

    #[test]
    fn m1_unrecognized_exceptions_enter_the_guest_vector() {
        let target = M1Target {
            entry: None,
            table: 0x400,
            fn_slot: 0x0A0E,
            secondary: None,
        };
        let mut service = Unimplemented;
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        bus.write_long(GuestAddr(0), 0x8000).unwrap();
        bus.write_long(GuestAddr(4), 0x400).unwrap();
        bus.write_word(GuestAddr(0x400), 0x4E70).unwrap();
        bus.write_long(GuestAddr(0x20), 0x3000).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.reset(&mut bus);
        cpu.set_sr(0);
        m1_turn(&mut cpu, &mut bus, &mut service, target, &mut 0, &mut 0);
        assert_eq!(cpu.pc(), GuestAddr(0x3000));

        bus.write_word(GuestAddr(0x400), 0x3010).unwrap();
        bus.write_long(GuestAddr(0x0C), 0x3100).unwrap();
        cpu.set_sr(0x2700);
        cpu.set_a(0, 0x2001);
        cpu.set_a(7, 0x8000);
        cpu.set_pc(GuestAddr(0x400));
        m1_turn(&mut cpu, &mut bus, &mut service, target, &mut 0, &mut 0);
        assert_eq!(cpu.pc(), GuestAddr(0x3100));

        bus.write_word(GuestAddr(0x400), 0xF000).unwrap();
        bus.write_long(GuestAddr(0x2C), 0x3200).unwrap();
        cpu.set_pc(GuestAddr(0x400));
        m1_turn(&mut cpu, &mut bus, &mut service, target, &mut 0, &mut 0);
        assert_eq!(cpu.pc(), GuestAddr(0x3200));
    }

    #[test]
    fn a_corrupt_iocs_work_stays_inside_the_step_budget() {
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        bus.write_word(GuestAddr(0x1000), 0x4E4F).unwrap();
        bus.write_long(GuestAddr(47 * 4), 0x2000).unwrap();
        bus.write_word(GuestAddr(0x2000), 0x60FE).unwrap();
        bus.write_long(GuestAddr(0x480), 0xFFFF_FFFF).unwrap();
        bus.write_word(GuestAddr(0x0A0E), 0xABCD).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_a(7, 0x8000);
        cpu.set_d(0, 0x20);
        cpu.set_pc(GuestAddr(0x1000));
        let target = M1Target {
            entry: Some(0x00FF_1E10),
            table: 0x00FF_0000,
            fn_slot: 0x0A0E,
            secondary: Some(0x00FF_755C),
        };
        let mut service = Unimplemented;
        let mut stopped = false;
        for _ in 0..32 {
            if cpu.pc().0 == 0x2000 {
                stopped = true;
            }
            let arrival = m1_turn(&mut cpu, &mut bus, &mut service, target, &mut 0, &mut 0);
            assert!(matches!(arrival, M1Arrival::Continue));
        }
        assert!(stopped);
        assert_eq!(cpu.pc().0, 0x2000);
        assert_eq!(cpu.regs().a[7], 0x7FFA);
        assert_eq!(bus.read_word(GuestAddr(0x0A0E)).unwrap(), 0xABCD);
    }

    /// Boot M0 with `program` in `AUTOEXEC.BAT` until it writes `marker` at
    /// `$FE0`.
    fn bus_at_marker(program: &[u8], keep_iocs: bool, marker: &[u8; 4]) -> Option<RamBus> {
        bus_after_events(program, keep_iocs, marker, "")
    }

    /// The guest asks for a line of `events` by its number, from 1, at `$FEC`.
    /// Run the guest on M0 and on M1 and return M0's bus. M1 must leave the
    /// same results: the guest's table, or the text VRAM when it has none.
    fn bus_after_events(
        program: &[u8],
        keep_iocs: bool,
        marker: &[u8; 4],
        events: &str,
    ) -> Option<RamBus> {
        let mut m0 = machine_at_marker(program, keep_iocs, marker, events, false)?;
        let mut m1 = machine_at_marker(program, keep_iocs, marker, events, true)?;
        let results = |bus: &mut RamBus| -> Vec<u8> {
            let at = bus.read_long(GuestAddr(0xFE4)).unwrap() as usize;
            let length = bus.read_long(GuestAddr(0xFE8)).unwrap() as usize;
            if length == 0 {
                return bus.tvram_mut().unwrap().to_vec();
            }
            bus.ram()[at..at + length].to_vec()
        };
        assert!(
            results(&mut m0) == results(&mut m1),
            "M1 differs from M0, IOCS.X {keep_iocs}"
        );
        Some(m0)
    }

    fn machine_at_marker(
        program: &[u8],
        keep_iocs: bool,
        marker: &[u8; 4],
        events: &str,
        m1: bool,
    ) -> Option<RamBus> {
        let events = crate::input::parse_events(events).unwrap();
        let mut done = 0;
        let (ipl, disk, cgrom) = reference_images()?;
        let mut image = disk_without_iocs(&disk, program, "GUES")?;
        if keep_iocs {
            let line = b"*EVICE    = \\SYS\\IOCS.X";
            let at = image.windows(line.len()).position(|w| w == line)?;
            image[at] = b'D';
        }
        let mut machine = Machine::new((ipl, image, cgrom), m1).ok()?;
        for step in 0..400_000_000u64 {
            machine_turn(&mut machine);
            let bus = &mut machine.bus;
            if step % 10_000 == 0 {
                let asked = bus.read_long(GuestAddr(0xFEC)).ok()? as usize;
                while done < asked.min(events.len()) {
                    events[done].act(bus);
                    done += 1;
                }
            }
            if step % 10_000 == 0
                && bus.read_long(GuestAddr(0xFE0)).ok()? == u32::from_be_bytes(*marker)
            {
                return Some(machine.bus);
            }
        }
        panic!("no marker, pc {:08X}", machine.cpu.pc().0);
    }

    /// The hashes are the oracle's text VRAM (`tools/oracle/text_vram.py`).
    /// The bytes hold CGROM glyphs, so they are not in the repository.
    #[test]
    fn m0_text_vram_matches_the_oracle_after_scrolling() {
        let program = include_bytes!("../../../tests/guest/text/scroll.x");
        for (keep_iocs, oracle) in [
            (
                false,
                "91a2c26958f128564e0a40da3cfa72e610d6fb23fe801b2536f2a394bebbe213",
            ),
            (
                true,
                "c3c7445b1585fcd6686e49f8d18a209fdde9f8eee8d73a27f15efd5b7555488c",
            ),
        ] {
            let Some(mut bus) = bus_at_marker(program, keep_iocs, b"TEXT") else {
                eprintln!("skip: reference images are not present");
                return;
            };
            let tvram = bus.tvram_mut().unwrap().to_vec();
            if let Ok(dir) = std::env::var("XNR_DUMP_TVRAM") {
                let name = format!("{dir}/scroll-iocs-{keep_iocs}.bin");
                std::fs::write(name, &tvram).unwrap();
            }
            assert_eq!(xnr_iocs::sha256_hex(&tvram), oracle, "IOCS.X {keep_iocs}");
        }
    }

    /// The table `mode.c` fills: call results, IOCS work, and video registers.
    #[test]
    fn m0_screen_modes_and_palettes_match_the_oracle() {
        let program = include_bytes!("../../../tests/guest/text/mode.x");
        for (keep_iocs, oracle) in [
            (
                false,
                "489958091debf8cd78fb431018a0dbc0884fd913cc789d069290cfb1e0474cd1",
            ),
            (
                true,
                "489958091debf8cd78fb431018a0dbc0884fd913cc789d069290cfb1e0474cd1",
            ),
        ] {
            let Some(mut bus) = bus_at_marker(program, keep_iocs, b"MODE") else {
                eprintln!("skip: reference images are not present");
                return;
            };
            let at = bus.read_long(GuestAddr(0xFE4)).unwrap() as usize;
            let length = bus.read_long(GuestAddr(0xFE8)).unwrap() as usize;
            let table = bus.ram()[at..at + length].to_vec();
            if let Ok(dir) = std::env::var("XNR_DUMP_TVRAM") {
                std::fs::write(format!("{dir}/mode-iocs-{keep_iocs}.bin"), &table).unwrap();
            }
            assert_eq!(xnr_iocs::sha256_hex(&table), oracle, "IOCS.X {keep_iocs}");
        }
    }

    /// The table `draw.c` fills: graphic and text drawing in every depth.
    #[test]
    fn m0_drawing_matches_the_oracle() {
        let program = include_bytes!("../../../tests/guest/graphic/draw.x");
        for (keep_iocs, oracle) in [
            (
                false,
                // Matches M3 and XEiJ real-hardware CRTC fast clear.
                "6a76c938e91a75741b687330ad6603bce8c7c23350532387e928718df24a0487", // see `run.rs`
            ),
            (
                true,
                // Matches real-hardware / XEiJ CRTC fast clear with IOCS.X.
                "8fc2050d2febc639e74d490eba78d146a2676546803a67cc60df330b821d0b8a", // see `run.rs`
            ),
        ] {
            let Some(mut bus) = bus_at_marker(program, keep_iocs, b"DRAW") else {
                eprintln!("skip: reference images are not present");
                return;
            };
            let at = bus.read_long(GuestAddr(0xFE4)).unwrap() as usize;
            let length = bus.read_long(GuestAddr(0xFE8)).unwrap() as usize;
            let table = bus.ram()[at..at + length].to_vec();
            if let Ok(dir) = std::env::var("XNR_DUMP_TVRAM") {
                std::fs::write(format!("{dir}/draw-iocs-{keep_iocs}.bin"), &table).unwrap();
            }
            assert_eq!(xnr_iocs::sha256_hex(&table), oracle, "IOCS.X {keep_iocs}");
        }
    }

    #[test]
    fn m0_input_matches_the_oracle() {
        let program = include_bytes!("../../../tests/guest/input/input.x");
        let events = include_str!("../../../tests/guest/input/events.txt");
        // IOCS.X makes no difference to these calls.
        let oracle = "3fc9311ad601a70d13a7f0a15394a9b417b186a63d00f5ac249797156ba2a520";
        for keep_iocs in [false, true] {
            let Some(mut bus) = bus_after_events(program, keep_iocs, b"INPT", events) else {
                eprintln!("skip: reference images are not present");
                return;
            };
            let at = bus.read_long(GuestAddr(0xFE4)).unwrap() as usize;
            let length = bus.read_long(GuestAddr(0xFE8)).unwrap() as usize;
            let table = bus.ram()[at..at + length].to_vec();
            if let Ok(dir) = std::env::var("XNR_DUMP_TVRAM") {
                std::fs::write(format!("{dir}/input-iocs-{keep_iocs}.bin"), &table).unwrap();
            }
            let at = bus.read_long(GuestAddr(0xFF0)).unwrap() as usize;
            let length = bus.read_long(GuestAddr(0xFF4)).unwrap() as usize;
            let own = bus.ram()[at..at + length].to_vec();
            assert_eq!(own, crate::input::CLOCK_READINGS, "IOCS.X {keep_iocs}");
            assert_eq!(xnr_iocs::sha256_hex(&table), oracle, "IOCS.X {keep_iocs}");
        }
    }
}
