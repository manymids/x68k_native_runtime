//! XNR: the 68060 with no FPU, or with PCR.DFP set (an EC/LC060, or the
//! FPU switched off). Which F-line words reach the floating-point disabled
//! exception (vector 11, format $4) and which take the plain F-line
//! exception, and what the frame holds.
//!
//! The decoding follows the 68060 extension of Musashi 4.60 in
//! windows_x68k_mcp (`m68k060_fpu.h`, `m68ki_060_fpu_disabled`, by manymids,
//! GPL-2.0-or-later, cross-checked there against Hatari's fpp.c and
//! MC68060UM 8.2.4). This file is a Rust rewrite of it and is under the
//! GPL-3.0-or-later of XNR.

use super::cpu::{CpuCore, SFLAG_SET};
use super::memory::AddressBus;

/// Bytes of the operand of each FP size field: L, S, X, P, W, D, B, (none).
const SIZES: [u32; 8] = [4, 4, 12, 12, 2, 8, 1, 0];

/// The F-line words that the 68060's dispatch sends to the disabled path.
/// Every other word of cpID 1 is a plain F-line.
pub(crate) fn fp060_decoded(op: u16) -> bool {
    matches!(op,
        0xF200..=0xF23C
        | 0xF240..=0xF27C
        | 0xF280..=0xF2FF
        | 0xF310..=0xF317
        | 0xF320..=0xF339
        | 0xF350..=0xF35F
        | 0xF368..=0xF37B)
}

/// 0 recognized, 11 nonexistent, 4 a reserved encoding that is an illegal
/// instruction (the group `$78`-`$7F`).
fn opmode_class(op: u16) -> u32 {
    if op >= 0x78 {
        return 4;
    }
    match op {
        0x05
        | 0x07
        | 0x0b
        | 0x13
        | 0x17
        | 0x1b
        | 0x29..=0x2f
        | 0x39
        | 0x3b..=0x3f
        | 0x42
        | 0x43
        | 0x46..=0x57
        | 0x59
        | 0x5b
        | 0x5d
        | 0x5f
        | 0x61
        | 0x65
        | 0x69..=0x6b
        | 0x6d..=0x77 => 11,
        _ => 0,
    }
}

enum Outcome {
    Disabled(u32),
    Fline,
    Illegal,
}

impl CpuCore {
    /// The effective address of the FP instruction in `ir`, as the disabled
    /// frame shows it. No address register changes: a predecrement only
    /// lowers the address by `dec`. `None` where no memory address fits.
    fn fp060_ea<B: AddressBus>(&mut self, bus: &mut B, dec: u32) -> Option<u32> {
        let reg = (self.ir & 7) as usize;
        Some(match (self.ir >> 3) & 7 {
            2 | 3 => self.a(reg),
            4 => self.a(reg).wrapping_sub(dec),
            5 => {
                let disp = self.read_imm_16(bus) as i16 as i32;
                self.a(reg).wrapping_add(disp as u32)
            }
            6 => {
                let ext = self.read_imm_16(bus);
                self.compute_index(self.a(reg), ext, bus)
            }
            7 => match reg {
                0 => self.read_imm_16(bus) as i16 as i32 as u32,
                1 => self.read_imm_32(bus),
                2 => {
                    let pc = self.pc;
                    let disp = self.read_imm_16(bus) as i16 as i32;
                    pc.wrapping_add(disp as u32)
                }
                3 => {
                    let pc = self.pc;
                    let ext = self.read_imm_16(bus);
                    self.compute_index(pc, ext, bus)
                }
                _ => return None,
            },
            _ => return None,
        })
    }

    fn fp060_decode<B: AddressBus>(&mut self, bus: &mut B, op: u16) -> Outcome {
        use Outcome::*;
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        if op & 0xFF80 == 0xF300 {
            // FSAVE / FRESTORE: the privilege is checked before this.
            return match self.fp060_ea(bus, 0) {
                Some(ea) => Disabled(ea),
                None => Fline,
            };
        }
        if op & 0xFF80 == 0xF280 {
            // FBcc with a word or long displacement.
            if op & 0x40 != 0 {
                self.read_imm_32(bus);
            } else {
                self.read_imm_16(bus);
            }
            return Disabled(0);
        }
        let extra = self.read_imm_16(bus);
        if op & 0xFFF8 == 0xF248 {
            // FDBcc: the condition and the displacement as they are.
            let disp = self.read_imm_16(bus);
            return Disabled(u32::from(extra) << 16 | u32::from(disp));
        }
        if (0xF27A..=0xF27C).contains(&op) {
            // FTRAPcc
            if op == 0xF27A {
                self.read_imm_16(bus);
            } else if op == 0xF27B {
                self.read_imm_32(bus);
            }
            return Disabled(0);
        }
        if op & 0xFFC0 == 0xF240 {
            // FScc
            if mode == 0 {
                return Disabled(0);
            }
            return match self.fp060_ea(bus, if reg == 7 { 2 } else { 1 }) {
                Some(ea) => Disabled(ea),
                None => Fline,
            };
        }
        let cls = extra >> 13;
        let size = usize::from((extra >> 10) & 7);
        match cls {
            1 => return Fline,
            0 | 2 => {
                if extra & 0xFC00 == 0x5C00 {
                    return Disabled(0); // FMOVECR
                }
                match opmode_class(extra & 0x7F) {
                    4 => return Illegal,
                    0 => {}
                    _ => return Fline,
                }
                if extra & 0x4000 == 0 {
                    return Disabled(0); // FP register source
                }
                if mode == 0 {
                    return if size == 3 { Fline } else { Disabled(0) };
                }
                if mode == 1 {
                    return Disabled(0);
                }
                if mode == 7 && reg == 4 {
                    // The immediate is read.
                    let mut count = SIZES[size];
                    if count == 1 {
                        count = 2;
                    }
                    while count > 0 {
                        self.read_imm_16(bus);
                        count = count.saturating_sub(2);
                    }
                    return Disabled(0);
                }
            }
            3 => {
                if mode == 0 {
                    return if matches!(size, 0 | 1 | 4 | 6) {
                        Disabled(0)
                    } else {
                        Fline
                    };
                }
                if mode == 1 || (mode == 7 && reg >= 2) {
                    return Fline;
                }
            }
            4 | 5 => {
                // FMOVE(M) of the control registers.
                if mode <= 1 {
                    return Disabled(0);
                }
                if mode == 7 && reg == 4 {
                    if cls == 5 {
                        return Fline;
                    }
                    let mut count = ((extra >> 12) & 1) + ((extra >> 11) & 1) + ((extra >> 10) & 1);
                    if count == 0 {
                        count = 1;
                    }
                    for _ in 0..count {
                        self.read_imm_32(bus);
                    }
                    return Disabled(0);
                }
                return match self.fp060_ea(bus, 0) {
                    Some(ea) => Disabled(ea),
                    None => Fline,
                };
            }
            _ => {
                // FMOVEM of FP registers: no address register changes.
                return match self.fp060_ea(bus, 0) {
                    Some(ea) => Disabled(ea),
                    None => Fline,
                };
            }
        }
        // An operand in memory. The extended and packed sizes go down by 4
        // only, and size 7 of a store by -8 (An + 8), as the reference does.
        let mut count = SIZES[size];
        if reg == 7 && count == 1 {
            count = 2;
        }
        if SIZES[size] == 12 || (cls == 3 && size == 7) {
            count = count.wrapping_sub(8);
        }
        match self.fp060_ea(bus, count) {
            Some(ea) => Disabled(ea),
            None => Fline,
        }
    }

    /// An F-line word of cpID 1 on a 68060 whose FPU is absent or disabled.
    /// Returns the cycles, or the F-line sentinel for the host.
    pub(crate) fn exec_fp060_off<B: AddressBus>(&mut self, bus: &mut B, op: u16) -> i32 {
        if !fp060_decoded(op) {
            return super::decode::FLINE_TRAP_SENTINEL;
        }
        if op & 0xFF80 == 0xF300 && !self.is_supervisor() {
            return self.exception_privilege(bus);
        }
        match self.fp060_decode(bus, op) {
            Outcome::Fline => super::decode::FLINE_TRAP_SENTINEL,
            Outcome::Illegal => {
                // Vector 4, format 0, with the PC after the extension word.
                let sr = self.get_sr();
                self.set_s_flag(SFLAG_SET);
                self.t1_flag = 0;
                self.t0_flag = 0;
                self.push_16(bus, 4 << 2);
                self.push_32(bus, self.pc);
                self.push_16(bus, sr);
                self.jump_vector(bus, 4);
                34
            }
            Outcome::Disabled(ea) => {
                // Format 4: the PC after the instruction, the effective
                // address, and the PC of the instruction, which FPIAR gets.
                let sr = self.get_sr();
                self.set_s_flag(SFLAG_SET);
                self.t1_flag = 0;
                self.t0_flag = 0;
                self.fpiar = self.ppc;
                self.push_32(bus, self.ppc);
                self.push_32(bus, ea);
                self.push_16(bus, 0x4000 | (11 << 2));
                self.push_32(bus, self.pc);
                self.push_16(bus, sr);
                self.jump_vector(bus, 11);
                34
            }
        }
    }
}
