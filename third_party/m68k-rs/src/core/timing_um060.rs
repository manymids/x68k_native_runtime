//! XNR: 68060 cycle counts from the tables of the MC68060 User's Manual
//! (M68060UM/AD Rev. 1, 1994), section 10, as goose_sharp_x68000 counts them.
//!
//! The tables assume one instruction at a time (no superscalar pairing),
//! cache and ATC hits, no change/use stalls and aligned operands; branches
//! take the "not predicted" column, because no branch cache is modeled. The
//! base value of each opcode word is in `um060_cycles.bin`, written by
//! `tools/m68060/gen_m60_cycles.py` of XNR from the handler names of manymids's
//! Musashi060. What only execution shows is added here: the full-format
//! extension word, branches taken, the number of MOVEM registers, a bit field
//! over five bytes, the control register of MOVEC, CINV/CPUSH, the FPU and
//! the exceptions (table 10-26, which includes the instruction's own time).
//!
//! This file and `um060_cycles.bin` are derived from goose_sharp_x68000
//! (manymids, GPL-2.0-or-later) and are under the GPL-3.0-or-later of XNR.

use super::cpu::CpuCore;
use super::types::CpuType;

/// Table values of each opcode word (255 = RESET, whose 520 is added here).
static BASE: &[u8; 0x10000] = include_bytes!("um060_cycles.bin");

/// Table 10-26: exception processing, including the instruction's own time.
pub(crate) fn exception_cycles_060(vector: u32) -> i32 {
    match vector {
        0 | 1 => 45,
        5 | 6 => 20,   // zero divide, CHK
        14 => 23,      // format error
        24..=31 => 23, // spurious and autovectored interrupts
        48 => 21,      // FP branch or set on unordered
        64.. => 23,    // vectored interrupts
        _ => 19,
    }
}

/// Table 10-24: what MOVEC adds for a control register. SFC, DFC, USP,
/// VBR and PCR add nothing; the others 3.
fn movec_extra(ctrl: u16) -> i32 {
    match ctrl & 0xFFF {
        0x000 | 0x001 | 0x800 | 0x801 | 0x808 => 0,
        _ => 3,
    }
}

/// Table 10-25: an FPU instruction of the general form (`op` F200-F23F,
/// `w1` its command word). Columns: FPn | Dn | (An) (An)+ -(An) (d16) |
/// (d8,Xi) | (bd,Xi) | (xxx) | #imm; (bd,Xi) is counted as (d8,Xi).
/// Memory B/W/L adds 3, extended 2, a double immediate 1 (the notes).
fn fpu_cycles(op: u16, w1: u16) -> i32 {
    let cls = w1 >> 13;
    let mode = (op >> 3) & 7;
    let reg = op & 7;
    let col = if mode <= 5 {
        1
    } else if mode == 6 {
        2
    } else {
        match reg {
            2 => 1,
            3 => 2,
            4 => 4,
            _ => 3,
        }
    };
    let mem = mode >= 2;
    let fmt = (w1 >> 10) & 7;
    let mut ext = 0;
    if mem && (cls == 2 || cls == 3) {
        ext = match fmt {
            0 | 4 | 6 => 3,
            2 => 2,
            5 if col == 4 => 1,
            _ => 0,
        };
    }
    let ea_add = if mode == 0 || col == 2 || col == 3 || col == 4 {
        if mode == 0 { 2 } else { 1 }
    } else {
        0
    };
    match cls {
        0 | 2 => {
            let opm = w1 & 0x7F;
            let b = if opm < 0x40 {
                opm
            } else if opm == 0x41 || opm == 0x45 {
                4
            } else if opm == 0x40 || opm == 0x44 {
                0
            } else {
                opm & 0x3B
            };
            let mut base = 1;
            let mut imm_add = 1;
            if b == 0x20 || b == 0x24 {
                base = 37;
            } else if b == 0x04 {
                base = 68;
            } else if matches!(b, 0x22 | 0x23 | 0x27 | 0x28) {
                base = 3;
            } else if b == 0x01 || b == 0x03 {
                // FINT / FINTRZ as printed: Dn 4, the rest 3.
                return 3 + i32::from(mode == 0 && cls == 2) + ext;
            }
            if matches!(b, 0x00 | 0x3A | 0x28) {
                imm_add = 0;
            }
            if cls == 0 {
                return base;
            }
            base + if col == 4 { imm_add } else { ea_add } + ext
        }
        3 => {
            if mode == 0 {
                3
            } else {
                1 + ea_add + ext
            }
        }
        4 | 5 => {
            let n = ((w1 >> 10) & 7).count_ones();
            if cls == 4 {
                if mode <= 1 {
                    8
                } else if n > 1 {
                    7
                } else {
                    6 + i32::from(matches!(col, 2..=4))
                }
            } else if mode <= 1 {
                4
            } else if n > 1 {
                5
            } else {
                2 + i32::from(matches!(col, 2 | 3))
            }
        }
        _ => {
            // FMOVEM of data registers: 1 + 3n, 2 + 3n for (d8,Xi) and (xxx).
            let k = (w1 & 0xFF).count_ones() as i32;
            if col == 2 || col == 3 {
                2 + 3 * k
            } else {
                1 + 3 * k
            }
        }
    }
}

impl CpuCore {
    /// The cycles of the 68060 instruction that just retired (or of the
    /// exception it took).
    pub(crate) fn cycles_um060(&mut self) -> i32 {
        let extra = std::mem::take(&mut self.um060_extra);
        if let Some(vector) = self.instruction_exception_vector {
            return exception_cycles_060(vector);
        }
        let op = self.ir as u16;
        let w1 = self.um060_w1;
        let mut cycles = i32::from(BASE[usize::from(op)]) + extra;
        let pc = self.pc;
        let ppc = self.ppc;
        match op {
            0x4E70 => cycles += 520 - 255,
            // MOVEC: 11 or 14 from the control register, 12 or 15 into it.
            0x4E7A => cycles += movec_extra(w1),
            0x4E7B => cycles += 1 + movec_extra(w1),
            // MOVEM: the registers (table 10-20).
            0x4880..=0x48FF | 0x4C80..=0x4CFF if (op >> 3) & 7 >= 2 => {
                cycles += w1.count_ones() as i32
            }
            // Bcc (table 10-17): 1 not taken, 7 taken forward, 3 backward.
            0x6200..=0x6FFF => {
                let len = match op & 0xFF {
                    0 => 4,
                    0xFF => 6,
                    _ => 2,
                };
                if pc != ppc.wrapping_add(len) {
                    cycles += if pc < ppc.wrapping_add(2) { 2 } else { 6 };
                }
            }
            // DBcc: 3 when it branches; 8 when it falls through, 7 for DBF.
            _ if op & 0xF0F8 == 0x50C8 => {
                cycles += if pc != ppc.wrapping_add(4) {
                    3
                } else if op & 0x0F00 == 0x0100 {
                    7
                } else {
                    8
                };
            }
            // Bit fields over five bytes (table 10-16).
            0xE8C0..=0xEFFF if (op >> 3) & 7 >= 2 && self.bitfield_mem_wide_span => {
                cycles += match (op >> 8) & 7 {
                    7 => 0,
                    2 | 4 | 6 => 4,
                    _ => 2,
                };
            }
            // CINV / CPUSH: the table's maximum for the scope (table 10-24).
            0xF400..=0xF4FF => {
                let scope = (op >> 3) & 3;
                let t = if op & 0x20 == 0 {
                    match scope {
                        1 => 18,
                        2 => 274,
                        _ => 17,
                    }
                } else {
                    match scope {
                        1 => 26,
                        2 => 2838,
                        _ => 5394,
                    }
                };
                cycles = t;
            }
            0xF200..=0xF23F => cycles = fpu_cycles(op, w1),
            // FBcc: 2 not taken, 8 taken.
            0xF280..=0xF2FF => {
                let len = if op & 0x40 != 0 { 6 } else { 4 };
                cycles = if pc != ppc.wrapping_add(len) { 8 } else { 2 };
            }
            // FSAVE 3, FRESTORE 6.
            0xF300..=0xF37F => cycles = if op & 0x40 == 0 { 3 } else { 6 },
            _ => {}
        }
        // A word that the tables give no time (FScc, FDBcc, ...) still
        // takes a clock, so that a loop of them lets time go on.
        cycles.max(1)
    }

    /// Note the first extension word of a 68060 instruction.
    #[inline]
    pub(crate) fn note_um060_word(&mut self, word: u16) {
        if self.cpu_type == CpuType::M68060 && self.pc == self.ppc.wrapping_add(2) {
            self.um060_w1 = word;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fpu_rows_of_table_10_25() {
        assert_eq!(fpu_cycles(0xF200, 0x0422), 3); // FADD.X FP1,FP0
        assert_eq!(fpu_cycles(0xF200, 0x0820), 37); // FDIV.X FP2,FP0
        assert_eq!(fpu_cycles(0xF200, 0x0904), 68); // FSQRT.X FP2,FP2
        assert_eq!(fpu_cycles(0xF200, 0x4000), 3); // FMOVE.L D0,FP0
    }
}
