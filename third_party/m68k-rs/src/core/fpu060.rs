//! XNR: the FPU of the 68060 on a 060turbo board.
//!
//! Which instructions it has, the exceptions (which vector and which
//! frame), the FSAVE/FRESTORE frames and the pending FP exceptions follow the
//! 68060 FPU of the Musashi 4.60 extension in windows_x68k_mcp
//! (`fpu060_helper`, `core.c` and `transfers.inc`, by manymids,
//! GPL-2.0-or-later). The instructions the 68060 does not have (FSIN, FETOX,
//! FMOVECR, packed decimal, FScc/FDBcc/FTRAPcc, ...) and the data it does not
//! take (denormals, unnormals) raise the exceptions that the FPSP of the
//! board's driver handles. Rewritten in Rust from goose_sharp_x68000's
//! `m60_fpu.goose` (same author). Under the GPL-3.0-or-later of XNR.
//!
//! The arithmetic is `fx80.rs`, which carries the SoftFloat-2a notice.
//!
//! With `emulate_unimplemented_060` (as XNR runs a 060turbo, with no driver
//! to load) the instructions the FPSP would emulate go to the FPU of
//! m68k-rs instead of raising those exceptions.

use super::cpu::{CpuCore, SFLAG_SET};
use super::ea::AddressingMode;
use super::fx80::{self, Fx80, Sf};
use super::memory::AddressBus;
use super::types::Size;

const FPCC_N: u32 = 0x0800_0000;
const FPCC_Z: u32 = 0x0400_0000;
const FPCC_I: u32 = 0x0200_0000;
const FPCC_NAN: u32 = 0x0100_0000;

/// What the 68060's FPU keeps that no register shows: what FSAVE writes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Fpu060 {
    /// 0 NULL, 1 IDLE, 2 EXCP.
    pub frame: i32,
    /// The FP exception to take at the next FP instruction (0 none).
    pub pend: i32,
    /// An unsupported data type exception to take at the next FP instruction.
    pub pend_dt: bool,
    /// The first long of the frame (the operand's exponent in its top half).
    pub fs0: u32,
    /// The second long (the significand's high half).
    pub fs1: u32,
    /// The third long (the significand's low half).
    pub fs2: u32,
    /// The low 3 bits of the vector of an EXCP frame.
    pub latch: u32,
}

impl Fpu060 {
    /// Whether nothing is kept (the state after reset).
    pub fn is_reset(&self) -> bool {
        *self == Fpu060::default()
    }
}

/// An exception to raise: vector, frame format, stacked PC, the address.
#[derive(Clone, Copy)]
struct Fx {
    v: u32,
    fmt: u32,
    pc: u32,
    ea: u32,
}

/// What an FP instruction ended in.
enum Done {
    Ok,
    /// A bus error or an MMU fault has been taken already.
    Faulted,
    Raise(Fx),
    /// The FPSP would emulate it: XNR has no FPSP to load, so the FPU of
    /// m68k-rs runs the instruction from its start.
    Emulate,
}
use Done::{Emulate, Faulted, Ok as Fine, Raise};

fn fx(v: u32, fmt: u32, pc: u32, ea: u32) -> Done {
    Raise(Fx { v, fmt, pc, ea })
}

/// 1 the 68060 has it, 2 the FPSP emulates it, 4 reserved (illegal),
/// 8 nonexistent (F-line).
fn op_flags(op: u32) -> u32 {
    match op {
        0x00 | 0x01 | 0x03 | 0x04 | 0x18 | 0x1A | 0x20 | 0x22 | 0x23 | 0x24 | 0x27 | 0x28
        | 0x38 | 0x3A | 0x40 | 0x41 | 0x44 | 0x45 | 0x58 | 0x5A | 0x5C | 0x5E | 0x60 | 0x62
        | 0x63 | 0x64 | 0x66 | 0x67 | 0x68 | 0x6C => return 1,
        _ => {}
    }
    if op >= 0x78 {
        return 4;
    }
    match op {
        0x05
        | 0x07
        | 0x0B
        | 0x13
        | 0x17
        | 0x1B
        | 0x29..=0x2F
        | 0x39
        | 0x3B..=0x3F
        | 0x42
        | 0x43
        | 0x46..=0x57
        | 0x59
        | 0x5B
        | 0x5D
        | 0x5F
        | 0x61
        | 0x65
        | 0x69..=0x6B
        | 0x6D..=0x77 => 8,
        _ => 2,
    }
}

/// The vector of the highest FP exception in the exception byte.
fn exc_vector(bits: u32) -> u32 {
    const VS: [u32; 8] = [49, 49, 50, 51, 53, 52, 54, 48];
    for i in (0..8).rev() {
        if bits & (0x100 << i) != 0 {
            return VS[i];
        }
    }
    0
}

/// Denormals and unnormals, which the 68060 does not take (vector 55).
fn unsupported(a: Fx80) -> bool {
    let e = a.hi & 0x7FFF;
    e < 0x7FFF && (a.lo & 0x8000_0000_0000_0000) == 0 && a.lo != 0
}

fn rounding(fpcr: u32) -> Sf {
    let p = fpcr & 0xC0;
    Sf {
        round: ((fpcr >> 4) & 3) as i32,
        prec: if p == 0 {
            80
        } else if p == 0x40 {
            32
        } else {
            64
        },
        flags: 0,
        sig_only: false,
    }
}

/// Round again to the precision (FMOVE, FABS, FNEG, ...).
fn round(sf: &mut Sf, b: Fx80) -> Fx80 {
    if fx80::is_nan(b) {
        return sf.propagate_nan(b, b);
    }
    if fx80::is_inf(b) || b.lo == 0 {
        return b;
    }
    let (e, s) = fx80::normalize((b.hi & 0x7FFF) as i32, b.lo);
    sf.round_pack((b.hi >> 15) & 1, e, s, 0)
}

/// FINT / FINTRZ.
fn fint(sf: &mut Sf, b: Fx80, mode: i32) -> Fx80 {
    if fx80::is_nan(b) {
        return sf.propagate_nan(b, b);
    }
    if fx80::is_inf(b) || b.lo == 0 {
        return b;
    }
    let sign = (b.hi >> 15) & 1;
    let (e, s) = fx80::normalize((b.hi & 0x7FFF) as i32, b.lo);
    if e >= 0x3FFF + 63 {
        return fx80::pack(sign, e, s);
    }
    let (mut ip, frac): (u64, u64) = if e < 0x3FFF {
        let sh = 0x3FFF - 1 - e;
        let frac = if sh == 0 {
            s
        } else if sh >= 64 {
            1
        } else {
            (s >> sh) | u64::from((s << (64 - sh)) != 0)
        };
        (0, frac)
    } else {
        let sh = 0x3FFF + 63 - e;
        (s >> sh, if sh == 0 { 0 } else { s << (64 - sh) })
    };
    if frac != 0 {
        sf.flags |= fx80::FL_INEX;
        let half: u64 = 0x8000_0000_0000_0000;
        let up = match mode {
            fx80::ROUND_RN => frac > half || (frac == half && (ip & 1) != 0),
            fx80::ROUND_RM => sign != 0,
            fx80::ROUND_RP => sign == 0,
            _ => false,
        };
        if up {
            ip = ip.wrapping_add(1);
        }
    }
    if ip == 0 {
        return fx80::zero(sign);
    }
    let lz = fx80::clz64(ip);
    fx80::pack(sign, 0x3FFF + 63 - lz, ip << lz)
}

/// The significand of a normalized number cut to its top 24 bits (FSGLMUL).
fn sgl(hi: u32, e: i32, s: u64) -> Fx80 {
    let t = s & 0xFFFF_FF00_0000_0000;
    if e >= 1 {
        return Fx80 {
            hi: (hi & 0x8000) | (e as u32),
            lo: t,
        };
    }
    Fx80 {
        hi: hi & 0x8000,
        lo: t >> (-e),
    }
}

/// FCMP: only the order, as +1, -1 or 0 (fpu060_helper's floatx80_cmp).
fn cmp(sf: &mut Sf, a: Fx80, b: Fx80) -> Fx80 {
    if fx80::is_nan(a) || fx80::is_nan(b) {
        return sf.propagate_nan(
            Fx80 {
                hi: a.hi & 0x7FFF,
                lo: a.lo,
            },
            Fx80 {
                hi: b.hi & 0x7FFF,
                lo: b.lo,
            },
        );
    }
    let sa = (a.hi >> 15) & 1;
    let sb = (b.hi >> 15) & 1;
    let ea = a.hi & 0x7FFF;
    let eb = b.hi & 0x7FFF;
    let one: u64 = 0x8000_0000_0000_0000;
    if eb < ea {
        return fx80::pack(sa, 0x3FFF, one);
    }
    if ea < eb {
        return fx80::pack(sb ^ 1, 0x3FFF, one);
    }
    if ea == 0x7FFF {
        if sa == sb {
            return fx80::zero(sa);
        }
        return fx80::pack(sa, 0x3FFF, one);
    }
    if b.lo < a.lo {
        return fx80::pack(sa, 0x3FFF, one);
    }
    if a.lo < b.lo {
        return fx80::pack(sb ^ 1, 0x3FFF, one);
    }
    if a.lo == 0 {
        return fx80::zero(sa);
    }
    if sa == sb {
        return fx80::zero(0);
    }
    fx80::pack(sa, 0x3FFF, one)
}

/// The FPSR exception byte of the flags of an operation.
fn exc_bits(f: u32) -> u32 {
    let mut exc = 0;
    if f & fx80::FL_SNAN != 0 {
        exc |= 0x4000;
    }
    if f & fx80::FL_INV != 0 {
        exc |= 0x2000;
    }
    if f & fx80::FL_OVFL != 0 {
        exc |= 0x1000;
    }
    if f & fx80::FL_UNFL != 0 {
        exc |= 0x0800;
    }
    if f & fx80::FL_DZ != 0 {
        exc |= 0x0400;
    }
    if f & fx80::FL_INEX != 0 {
        exc |= 0x0200;
    }
    exc
}

/// The accrued byte that an exception byte adds.
fn accrued(exc: u32) -> u32 {
    let mut acc = 0;
    if exc & 0xE000 != 0 {
        acc |= 0x80;
    }
    if exc & 0x1000 != 0 {
        acc |= 0x40;
    }
    if exc & 0x0A00 == 0x0A00 {
        acc |= 0x20;
    }
    if exc & 0x0400 != 0 {
        acc |= 0x10;
    }
    if exc & 0x1300 != 0 {
        acc |= 0x08;
    }
    acc
}

fn f32_raw(b: u32) -> Fx80 {
    let e = (b >> 23) & 0xFF;
    let f = u64::from(b & 0x7F_FFFF);
    if e == 0 && f != 0 {
        return Fx80 {
            hi: ((b >> 31) << 15) | (0x3FFF - 126),
            lo: f << 40,
        };
    }
    if e == 0xFF {
        return Fx80 {
            hi: ((b >> 31) << 15) | 0x7FFF,
            lo: f << 40,
        };
    }
    fx80::from_f32(b)
}

fn f64_raw(b: u64) -> Fx80 {
    let e = ((b >> 52) & 0x7FF) as u32;
    let f = b & 0xF_FFFF_FFFF_FFFF;
    let s = ((b >> 63) as u32) << 15;
    if e == 0 && f != 0 {
        return Fx80 {
            hi: s | (0x3FFF - 1022),
            lo: f << 11,
        };
    }
    if e == 0x7FF {
        return Fx80 {
            hi: s | 0x7FFF,
            lo: f << 11,
        };
    }
    fx80::from_f64(b)
}

/// To an integer of `bits` bits. Out of range and NaN are OPERR.
fn to_int(sf: &mut Sf, a: Fx80, bits: u32) -> u32 {
    let max: i64 = (1i64 << (bits - 1)) - 1;
    let min: i64 = -max - 1;
    if fx80::is_nan(a) {
        let q = a.lo | 0x4000_0000_0000_0000;
        if q != a.lo {
            sf.flags |= fx80::FL_SNAN;
        }
        if q == a.lo || bits == 16 {
            sf.flags |= fx80::FL_INV;
        }
        return (q >> (64 - bits)) as u32;
    }
    if fx80::is_inf(a) {
        sf.flags |= fx80::FL_INV;
        return (if a.hi & 0x8000 != 0 { min } else { max }) as u32;
    }
    let mode = sf.round;
    let r = fint(sf, a, mode);
    let sign = (r.hi >> 15) & 1;
    let e = (r.hi & 0x7FFF) as i32;
    let mut v: i64 = 0;
    let mut big = false;
    if r.lo != 0 {
        if e > 0x3FFF + 62 {
            big = true;
        } else {
            v = (r.lo >> (0x3FFF + 63 - e)) as i64;
        }
    }
    if sign != 0 {
        v = v.wrapping_neg();
    }
    if big || v > max || v < min {
        sf.flags &= !fx80::FL_INEX;
        sf.flags |= fx80::FL_INV;
        return (if sign != 0 { min } else { max }) as u32;
    }
    v as u32
}

const SIZES: [u32; 8] = [4, 4, 12, 12, 2, 8, 1, 0];

impl CpuCore {
    fn fp_get(&self, i: usize) -> Fx80 {
        Fx80 {
            hi: u32::from(self.fpr[i].sign_exp),
            lo: self.fpr[i].mantissa,
        }
    }

    fn fp_set(&mut self, i: usize, v: Fx80) {
        self.fpr[i].sign_exp = v.hi as u16;
        self.fpr[i].mantissa = v.lo;
    }

    fn fpu060_off(&self) -> bool {
        self.pcr & 0x10002 != 0
    }

    fn fp060_test(&self, cond: u32) -> bool {
        let n = self.fpsr & FPCC_N != 0;
        let z = self.fpsr & FPCC_Z != 0;
        let nan = self.fpsr & FPCC_NAN != 0;
        if cond >= 0x20 {
            return false;
        }
        match cond & 15 {
            0 => false,
            1 => z,
            2 => !(nan || z || n),
            3 => z || !(nan || n),
            4 => n && !(nan || z),
            5 => z || (n && !nan),
            6 => !nan && !z,
            7 => !nan,
            8 => nan,
            9 => nan || z,
            10 => nan || !(n || z),
            11 => nan || z || !n,
            12 => nan || (n && !z),
            13 => nan || z || n,
            14 => !z,
            _ => true,
        }
    }

    fn set_ctl060(&mut self, i: usize, v: u32) {
        match i {
            0 => self.fpcr = v & 0xFFF0,
            1 => self.fpsr = v & 0x0FFF_FFF8,
            _ => self.fpiar = v,
        }
    }

    /// The address of a memory operand: An for modes 2-4 (An unchanged),
    /// the extension words for 5-7.
    fn fp060_ea_addr<B: AddressBus>(&mut self, bus: &mut B, mode: u32, reg: u32) -> u32 {
        if mode <= 4 {
            return self.a(reg as usize);
        }
        match AddressingMode::decode(mode as u8, reg as u8) {
            Some(m) => self.get_ea_address(bus, m, Size::Long),
            None => 0,
        }
    }

    /// An F-line word of cpID 1 on a 060turbo. Returns cycles (the 68060
    /// tables replace them) or the F-line sentinel.
    pub(crate) fn exec_fpu060<B: AddressBus>(&mut self, bus: &mut B, op: u16) -> i32 {
        let op16 = op;
        let op = u32::from(op);
        let ipc = self.ppc;
        let saved = (
            self.dar,
            self.pc,
            self.fpcr,
            self.fpsr,
            self.fpiar,
            self.fpu060,
        );
        self.fpcr &= 0xFFF0;
        self.fpsr &= 0x0FFF_FFF8;
        let done = if op & 0xFF80 == 0xF280 {
            let w1 = u32::from(self.read_imm_16(bus));
            let w2 = if op & 0x40 != 0 {
                u32::from(self.read_imm_16(bus))
            } else {
                0
            };
            if self.faulted() {
                return 4;
            }
            self.fp060_fbcc(op, w1, w2, ipc)
        } else if op & 0xFF80 == 0xF300 {
            self.fp060_frame(bus, op, ipc)
        } else if op & 0xFFC0 == 0xF200 || op & 0xFFC0 == 0xF240 {
            let w1 = u32::from(self.read_imm_16(bus));
            let mut w2 = 0;
            if op & 0xFFF8 == 0xF248 {
                w2 = u32::from(self.read_imm_16(bus));
            } else if op == 0xF27A || op == 0xF27B {
                w2 = u32::from(self.read_imm_16(bus));
                if op == 0xF27B {
                    self.read_imm_16(bus);
                }
            }
            if self.faulted() {
                return 4;
            }
            if op & 0xFFC0 == 0xF240 {
                self.fp060_ccond(op, w1, w2, ipc, bus)
            } else {
                self.fp060_general(bus, op, w1, ipc)
            }
        } else {
            return super::decode::FLINE_TRAP_SENTINEL;
        };
        match done {
            Fine | Faulted => 4,
            Raise(f) => {
                self.fp060_raise(bus, f);
                4
            }
            Emulate => {
                (
                    self.dar,
                    self.pc,
                    self.fpcr,
                    self.fpsr,
                    self.fpiar,
                    self.fpu060,
                ) = saved;
                self.exec_fpu_op0(bus, op16)
            }
        }
    }

    /// Raise an exception: read the vector, then push the frame. A fault
    /// there halts
    /// (Musashi060's m68060_fpu_execute).
    fn fp060_raise<B: AddressBus>(&mut self, bus: &mut B, f: Fx) {
        let sr = self.get_sr();
        self.set_s_flag(SFLAG_SET);
        self.t1_flag = 0;
        self.t0_flag = 0;
        let was = self.exception_processing;
        self.exception_processing = true;
        self.frame060 = true;
        let target = self.read_32(bus, (f.v << 2).wrapping_add(self.vbr));
        if self.stopped != 0 {
            self.exception_processing = was;
            self.frame060 = false;
            return;
        }
        if f.fmt == 4 {
            self.push_32(bus, self.ppc);
            self.push_32(bus, f.ea);
        } else if f.fmt == 2 || f.fmt == 3 {
            self.push_32(bus, f.ea);
        }
        if self.stopped == 0 {
            self.push_16(bus, ((f.fmt << 12) | (f.v << 2)) as u16);
        }
        if self.stopped == 0 {
            self.push_32(bus, f.pc);
        }
        if self.stopped == 0 {
            self.push_16(bus, sr);
        }
        self.exception_processing = was;
        self.frame060 = false;
        if self.stopped == 0 {
            self.jump_vector_to(bus, f.v, target);
        }
    }

    fn fp060_deliver(&mut self, ipc: u32) -> Option<Done> {
        if self.fpu060.pend != 0 {
            let v = self.fpu060.pend as u32;
            self.fpu060.pend = 0;
            return Some(fx(v, 0, ipc, ipc));
        }
        if self.fpu060.pend_dt {
            self.fpu060.pend_dt = false;
            return Some(fx(55, 0, ipc, ipc));
        }
        None
    }

    fn fp060_general<B: AddressBus>(&mut self, bus: &mut B, op: u32, w1: u32, ipc: u32) -> Done {
        let cls = w1 >> 13;
        if self.fpu060.frame == 0 {
            self.fpu060.frame = 1;
        }
        if let Some(d) = self.fp060_deliver(ipc) {
            return d;
        }
        if cls == 1 {
            return fx(11, 0, ipc, ipc);
        }
        if cls == 0 {
            let fl = op_flags(w1 & 0x7F);
            if fl & 4 != 0 {
                return fx(4, 0, self.pc, ipc);
            }
            if fl & 8 != 0 {
                return fx(11, 0, ipc, ipc);
            }
            let src = self.fp_get(((w1 >> 10) & 7) as usize);
            return self.fp060_arith(w1 & 0x7F, ((w1 >> 7) & 7) as usize, src, 0, ipc);
        }
        if cls == 4 || cls == 5 {
            return self.fp060_control(bus, op, w1, ipc);
        }
        if cls >= 6 {
            return self.fp060_movem(bus, op, w1, ipc);
        }
        self.fp060_operand(bus, op, w1, ipc, cls == 3)
    }

    /// The arithmetic (fpu060_helper's fpu060_eval and execute_arithmetic).
    fn fp060_arith(&mut self, opmode: u32, dst: usize, source_in: Fx80, ea: u32, ipc: u32) -> Done {
        self.fpsr &= 0x0FFF_00F8;
        self.fpiar = ipc;
        if self.fpu060_off() {
            return fx(11, 4, self.pc, 0);
        }
        if self.fpu060.frame == 0 {
            self.fpu060.frame = 1;
        }
        let fl = op_flags(opmode);
        if fl & 2 != 0 {
            if self.emulate_unimplemented_060 {
                return Emulate;
            }
            self.fpu060.frame = 1;
            self.fpu060.fs0 = 0;
            self.fpu060.fs1 = 0;
            self.fpu060.fs2 = 0;
            self.fpu060.latch = 0;
            return fx(11, 2, self.pc, ea);
        }
        let mut source = source_in;
        let mut dest = self.fp_get(dst);
        if (source.hi & 0x7FFF) < 0x7FFF && source.lo == 0 {
            source.hi &= 0x8000;
        }
        if (dest.hi & 0x7FFF) < 0x7FFF && dest.lo == 0 {
            dest.hi &= 0x8000;
        }
        if unsupported(source) || (((opmode & 0x30) == 0x20 || opmode == 0x38) && unsupported(dest))
        {
            if self.emulate_unimplemented_060 {
                return Emulate;
            }
            self.fpu060.frame = 2;
            self.fpu060.latch = 7;
            self.fpu060.fs0 = (source.hi << 16) | 0xE007;
            self.fpu060.fs1 = (source.lo >> 32) as u32;
            self.fpu060.fs2 = source.lo as u32;
            return fx(55, 3, self.pc, ea);
        }
        let mut sf = rounding(self.fpcr);
        if opmode >= 0x40 {
            sf.prec = if opmode & 4 != 0 { 64 } else { 32 };
        }
        let base = if opmode < 0x40 {
            opmode
        } else if opmode == 0x41 || opmode == 0x45 {
            4
        } else if opmode == 0x40 || opmode == 0x44 {
            0
        } else {
            opmode & 0x3B
        };
        let mut z = match base {
            0x00 => round(&mut sf, source),
            0x01 => {
                let m = sf.round;
                fint(&mut sf, source, m)
            }
            0x03 => fint(&mut sf, source, fx80::ROUND_RZ),
            0x04 => {
                let ex = source.hi & 0x7FFF;
                if ((source.lo & 0x8000_0000_0000_0000) == 0 && ex != 0 && ex != 0x7FFF)
                    || (fx80::is_inf(source) && source.hi & 0x8000 != 0)
                {
                    sf.flags |= fx80::FL_INV;
                    fx80::qnan()
                } else {
                    sf.sqrt(source)
                }
            }
            0x18 => {
                if fx80::is_nan(source) {
                    round(&mut sf, source)
                } else {
                    round(
                        &mut sf,
                        Fx80 {
                            hi: source.hi & 0x7FFF,
                            lo: source.lo,
                        },
                    )
                }
            }
            0x1A => {
                if fx80::is_nan(source) {
                    round(&mut sf, source)
                } else {
                    round(
                        &mut sf,
                        Fx80 {
                            hi: source.hi ^ 0x8000,
                            lo: source.lo,
                        },
                    )
                }
            }
            0x20 => sf.div(dest, source),
            0x22 => sf.add(dest, source),
            0x23 => sf.mul(dest, source),
            0x24 => {
                sf.sig_only = true;
                let z = sf.div(dest, source);
                sf.sig_only = false;
                z
            }
            0x27 => {
                // FSGLMUL cuts both significands to 24 bits first.
                let mut a = dest;
                let mut b = source;
                if (a.hi & 0x7FFF) != 0x7FFF && a.lo != 0 {
                    let (e, s) = fx80::normalize((a.hi & 0x7FFF) as i32, a.lo);
                    a = sgl(a.hi, e, s);
                }
                if (b.hi & 0x7FFF) != 0x7FFF && b.lo != 0 {
                    let (e, s) = fx80::normalize((b.hi & 0x7FFF) as i32, b.lo);
                    b = sgl(b.hi, e, s);
                }
                sf.sig_only = true;
                let z = sf.mul(a, b);
                sf.sig_only = false;
                z
            }
            0x28 => sf.sub(dest, source),
            0x38 => cmp(&mut sf, dest, source),
            _ => {
                if fx80::is_nan(source) {
                    sf.propagate_nan(source, source)
                } else {
                    source
                }
            }
        };
        // The 68060's infinity has a zero significand.
        if fx80::is_inf(z) {
            z.lo = 0;
        }
        if (z.hi & 0x7FFF) < 0x7FFF && z.lo == 0 {
            z.hi &= 0x8000;
        }
        let exc = exc_bits(sf.flags);
        let acc = accrued(exc);
        let mut cc = 0;
        if z.hi & 0x8000 != 0 {
            cc |= FPCC_N;
        }
        if (z.hi & 0x7FFF) < 0x7FFF && z.lo == 0 {
            cc |= FPCC_Z;
        }
        if (z.hi & 0x7FFF) == 0x7FFF && (z.lo & 0x7FFF_FFFF_FFFF_FFFF) == 0 {
            cc |= FPCC_I;
        }
        if fx80::is_nan(z) {
            cc |= FPCC_NAN;
        }
        self.fpsr = (self.fpsr & !(0x0F00_FF00 | acc)) | cc | exc | acc;
        if opmode != 0x38
            && opmode != 0x3A
            && (exc & self.fpcr & 0x6400) == 0
            && (exc & 0x1800) == 0
        {
            self.fp_set(dst, z);
        }
        let enabled = self.fpsr & self.fpcr & 0xFF00;
        let v = exc_vector(enabled | (self.fpsr & 0x1800));
        if v != 0 {
            self.fpu060.frame = 2;
            self.fpu060.pend = v as i32;
            self.fpu060.latch = v & 7;
            self.fpu060.fs0 = (source.hi << 16) | 0xE000 | (v & 7);
            self.fpu060.fs1 = (source.lo >> 32) as u32;
            self.fpu060.fs2 = source.lo as u32;
            if v != exc_vector(enabled) {
                self.fpu060.pend = 0;
                return fx(v, 3, self.pc, ea);
            }
        }
        Fine
    }

    fn fp060_control<B: AddressBus>(&mut self, bus: &mut B, op: u32, w1: u32, ipc: u32) -> Done {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let mut mask = (w1 >> 10) & 7;
        let write = w1 & 0x2000 != 0;
        if mode < 2 {
            if self.fpu060_off() {
                self.fpiar = ipc;
                return fx(11, 4, self.pc, 0);
            }
            if mode == 0 && mask != 0 && mask != 1 && mask != 2 && mask != 4 {
                return Fine;
            }
            if mode == 1 && mask != 1 {
                if mask != 0 {
                    return Fine;
                }
                return fx(11, 0, ipc, ipc);
            }
            let i = if mask & 4 != 0 {
                0
            } else if mask & 2 != 0 {
                1
            } else {
                2
            };
            let rr = if mode == 1 { 8 } else { 0 } + reg as usize;
            if write {
                let v = [self.fpcr, self.fpsr, self.fpiar][i];
                self.dar[rr] = v;
            } else {
                let v = self.dar[rr];
                self.set_ctl060(i, v);
            }
            return Fine;
        }
        if mask == 0 {
            mask = 1;
        }
        let count = mask.count_ones();
        if mode == 7 && reg == 4 {
            if write {
                return fx(11, 0, ipc, ipc);
            }
            if count > 1 && self.pcr & 0x10000 == 0 {
                return fx(60, 0, ipc, ipc);
            }
            let mut vals = [0u32; 3];
            for (i, v) in vals.iter_mut().enumerate() {
                if mask & (4 >> i) != 0 {
                    *v = self.read_imm_32(bus);
                }
            }
            if self.faulted() {
                return Faulted;
            }
            if self.fpu060_off() {
                self.fpiar = ipc;
                return fx(11, 4, self.pc, 0);
            }
            for (i, v) in vals.iter().enumerate() {
                if mask & (4 >> i) != 0 {
                    self.set_ctl060(i, *v);
                }
            }
            return Fine;
        }
        if mode == 7 && reg > 3 {
            return fx(11, 0, ipc, ipc);
        }
        let mut address = self.fp060_ea_addr(bus, mode, reg);
        if self.faulted() {
            return Faulted;
        }
        if self.fpu060_off() {
            self.fpiar = ipc;
            return fx(11, 4, self.pc, address);
        }
        if write && mode == 7 && reg >= 2 {
            return fx(11, 0, ipc, ipc);
        }
        if mode == 4 {
            address = address.wrapping_sub(count * 4);
        }
        let start = address;
        for i in 0..3 {
            if mask & (4 >> i) == 0 {
                continue;
            }
            if write {
                let v = [self.fpcr, self.fpsr, self.fpiar][i];
                self.write_32(bus, address, v);
            } else {
                let v = self.read_32(bus, address);
                if self.faulted() {
                    return Faulted;
                }
                self.set_ctl060(i, v);
            }
            if self.faulted() {
                return Faulted;
            }
            address = address.wrapping_add(4);
        }
        if mode == 3 {
            self.set_a(reg as usize, address);
        }
        if mode == 4 {
            self.set_a(reg as usize, start);
        }
        Fine
    }

    fn fp060_movem<B: AddressBus>(&mut self, bus: &mut B, op: u32, w1: u32, ipc: u32) -> Done {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let write = w1 & 0x2000 != 0;
        let list = w1 & 0xFF;
        if mode < 2 || (mode == 7 && reg > 3) {
            return fx(11, 0, ipc, ipc);
        }
        let mut address = self.fp060_ea_addr(bus, mode, reg);
        if self.faulted() {
            return Faulted;
        }
        if self.fpu060_off() {
            self.fpiar = ipc;
            return fx(11, 4, self.pc, address);
        }
        if (write && (mode == 3 || (mode == 7 && reg >= 2))) || (!write && mode == 4) {
            return fx(11, 0, ipc, ipc);
        }
        if w1 & 0x800 != 0 {
            return fx(60, 0, ipc, ipc);
        }
        for i in 0..8usize {
            if list & (0x80 >> i) == 0 {
                continue;
            }
            let fp = if mode == 4 { 7 - i } else { i };
            if mode == 4 {
                address = address.wrapping_sub(12);
            }
            if write {
                let v = self.fp_get(fp);
                self.write_32(bus, address, v.hi << 16);
                self.write_32(bus, address.wrapping_add(4), (v.lo >> 32) as u32);
                self.write_32(bus, address.wrapping_add(8), v.lo as u32);
            } else {
                let a0 = self.read_32(bus, address);
                let a1 = self.read_32(bus, address.wrapping_add(4));
                let a2 = self.read_32(bus, address.wrapping_add(8));
                if self.faulted() {
                    return Faulted;
                }
                self.fp_set(
                    fp,
                    Fx80 {
                        hi: a0 >> 16,
                        lo: (u64::from(a1) << 32) | u64::from(a2),
                    },
                );
            }
            if self.faulted() {
                return Faulted;
            }
            if mode != 4 {
                address = address.wrapping_add(12);
            }
        }
        if mode == 3 || mode == 4 {
            self.set_a(reg as usize, address);
        }
        Fine
    }

    fn fp060_datatype(&mut self, operand: Fx80, ea: u32, packed: bool, ipc: u32) -> Done {
        self.fpiar = ipc;
        let f = &mut self.fpu060;
        f.frame = if packed { 1 } else { 2 };
        f.latch = if packed { 0 } else { 7 };
        f.fs0 = if packed { 0 } else { operand.hi << 16 };
        f.fs1 = if packed { 0 } else { (operand.lo >> 32) as u32 };
        f.fs2 = if packed { 0 } else { operand.lo as u32 };
        fx(55, if packed { 2 } else { 3 }, self.pc, ea)
    }

    /// FMOVE in and out, and arithmetic with an operand in memory
    /// (fpu060_helper's execute_operand).
    fn fp060_operand<B: AddressBus>(
        &mut self,
        bus: &mut B,
        op: u32,
        w1: u32,
        ipc: u32,
        write: bool,
    ) -> Done {
        let format = ((w1 >> 10) & 7) as usize;
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let regu = reg as usize;
        let dst = ((w1 >> 7) & 7) as usize;
        let immediate = mode == 7 && reg == 4;
        let update = mode == 3 || mode == 4;
        let opmode = w1 & 0x7F;
        let fl = if w1 & 0xFC00 == 0x5C00 {
            2
        } else {
            op_flags(opmode)
        };
        let mut words = [0u32; 3];
        let mut address = 0u32;
        let mut original = 0u32;
        let sz = SIZES[format];
        if !write && fl & 12 != 0 {
            if fl & 4 != 0 {
                return fx(4, 0, self.pc, ipc);
            }
            return fx(11, 0, ipc, ipc);
        }
        if !write {
            if w1 & 0xFC00 != 0x5C00 {
                self.fpsr &= 0x0FFF_00F8;
            }
            self.fpiar = ipc;
        } else {
            self.fpsr &= 0x0FFF_00F8;
        }
        let fmovecr = !write && w1 & 0xFC00 == 0x5C00;
        if fmovecr && !self.emulate_unimplemented_060 {
            let f = &mut self.fpu060;
            f.fs0 = 0;
            f.fs1 = 0;
            f.fs2 = 0;
            f.latch = 0;
            return fx(11, 2, self.pc, 0);
        }
        if fmovecr {
            return Emulate;
        }
        let operand = self.fp_get(dst);
        if mode == 0 {
            if format != 0 && format != 1 && format != 4 && format != 6 {
                if !write && format != 3 && self.fpu060_off() {
                    self.fpiar = ipc;
                    return fx(11, 4, self.pc, 0);
                }
                if format == 3 || (write && format == 7) {
                    return self.fp060_datatype(operand, 0, true, ipc);
                }
                if !write && fl & 2 != 0 {
                    if self.emulate_unimplemented_060 {
                        return Emulate;
                    }
                    return fx(11, 2, self.pc, 0);
                }
                return fx(11, 0, ipc, ipc);
            }
            if self.fpu060_off() {
                self.fpiar = ipc;
                return fx(11, 4, self.pc, 0);
            }
            if !write {
                words[0] = self.d(regu);
            }
        } else {
            if mode == 1 && !write && self.fpu060_off() {
                self.fpiar = ipc;
                return fx(11, 4, self.pc, 0);
            }
            if mode == 1 || (mode == 7 && reg > if write { 1 } else { 4 }) {
                return fx(11, 0, ipc, ipc);
            }
            if immediate {
                if (format == 2 || format == 3) && self.pcr & 0x10000 == 0 {
                    return fx(60, 0, ipc, ipc);
                }
                let n = if sz > 4 { sz / 4 } else { 1 } as usize;
                for w in words.iter_mut().take(n) {
                    *w = if sz < 4 {
                        u32::from(self.read_imm_16(bus))
                    } else {
                        self.read_imm_32(bus)
                    };
                }
                if self.faulted() {
                    return Faulted;
                }
            } else {
                address = self.fp060_ea_addr(bus, mode, reg);
                if self.faulted() {
                    return Faulted;
                }
                original = address;
                if mode == 4 {
                    address = address.wrapping_sub(if reg == 7 && sz == 1 { 2 } else { sz });
                }
                if mode == 4
                    && (format == 3 || (write && format == 7) || (self.fpu060_off() && sz == 12))
                {
                    address = address.wrapping_add(8);
                }
            }
            if self.fpu060_off() {
                self.fpiar = ipc;
                return fx(11, 4, self.pc, address);
            }
            if !write && fl & 1 == 0 && !self.emulate_unimplemented_060 {
                let f = &mut self.fpu060;
                f.fs0 = 0;
                f.fs1 = 0;
                f.fs2 = 0;
                f.latch = 0;
                return fx(11, 2, self.pc, address);
            }
            if update {
                let step = if reg == 7 && sz == 1 { 2 } else { sz };
                self.set_a(
                    regu,
                    if mode == 3 {
                        original.wrapping_add(step)
                    } else {
                        original.wrapping_sub(step)
                    },
                );
            }
            if format == 3 || (write && format == 7) {
                if update {
                    self.set_a(regu, original);
                }
                if self.emulate_unimplemented_060 {
                    return Emulate;
                }
                return self.fp060_datatype(operand, address, true, ipc);
            }
            if format == 7 {
                return fx(11, 0, ipc, ipc);
            }
            if !write && !immediate {
                let n = if sz > 4 { sz / 4 } else { 1 } as usize;
                let width = if sz > 4 { 4 } else { sz };
                for (i, w) in words.iter_mut().enumerate().take(n) {
                    let a = address.wrapping_add(4 * i as u32);
                    *w = match width {
                        4 => self.read_32(bus, a),
                        2 => u32::from(self.read_16(bus, a)),
                        _ => u32::from(self.read_8(bus, a)),
                    };
                }
                if self.faulted() {
                    return Faulted;
                }
            }
        }
        if !write {
            let number = match format {
                0 => fx80::from_i32(words[0] as i32),
                4 => fx80::from_i32(i32::from(words[0] as u16 as i16)),
                6 => fx80::from_i32(i32::from(words[0] as u8 as i8)),
                1 => f32_raw(words[0]),
                5 => f64_raw((u64::from(words[0]) << 32) | u64::from(words[1])),
                _ => Fx80 {
                    hi: words[0] >> 16,
                    lo: (u64::from(words[1]) << 32) | u64::from(words[2]),
                },
            };
            let done = self.fp060_arith(opmode, dst, number, address, ipc);
            if let Raise(f) = done
                && update
                && (f.v == 55 || (f.v == 11 && f.fmt == 2))
            {
                self.set_a(regu, original);
            }
            return done;
        }
        if unsupported(operand) {
            if self.emulate_unimplemented_060 {
                return Emulate;
            }
            if update {
                self.set_a(regu, original);
            }
            return self.fp060_datatype(operand, address, false, ipc);
        }
        let mut number = operand;
        if (number.hi & 0x7FFF) < 0x7FFF && number.lo == 0 {
            number.hi &= 0x8000;
        }
        let mut sf = rounding(self.fpcr);
        sf.prec = 80;
        match format {
            0 => words[0] = to_int(&mut sf, number, 32),
            4 => words[0] = to_int(&mut sf, number, 16) & 0xFFFF,
            6 => words[0] = to_int(&mut sf, number, 8) & 0xFF,
            1 => words[0] = sf.to_f32(number),
            5 => {
                let v = sf.to_f64(number);
                words[0] = (v >> 32) as u32;
                words[1] = v as u32;
            }
            _ => {
                if fx80::is_nan(number) {
                    number = sf.propagate_nan(number, number);
                } else if (number.hi & 0x7FFF) == 0 && number.lo != 0 {
                    // A number of exponent 0 is rounded to the precision
                    // again (floatx80_to_floatx80).
                    let mut r = rounding(self.fpcr);
                    let (e, s) = fx80::normalize(0, number.lo);
                    number = r.round_pack((number.hi >> 15) & 1, e, s, 0);
                    sf.flags |= r.flags;
                }
                words[0] = number.hi << 16;
                words[1] = (number.lo >> 32) as u32;
                words[2] = number.lo as u32;
            }
        }
        if mode == 0 {
            let mut v = words[0];
            if format == 4 {
                v = (self.d(regu) & 0xFFFF_0000) | (v & 0xFFFF);
            }
            if format == 6 {
                v = (self.d(regu) & 0xFFFF_FF00) | (v & 0xFF);
            }
            self.set_d(regu, v);
        } else {
            let n = if sz > 4 { sz / 4 } else { 1 } as usize;
            let width = if sz > 4 { 4 } else { sz };
            for (i, w) in words.iter().enumerate().take(n) {
                let a = address.wrapping_add(4 * i as u32);
                match width {
                    4 => self.write_32(bus, a, *w),
                    2 => self.write_16(bus, a, *w as u16),
                    _ => self.write_8(bus, a, *w as u8),
                }
                if self.faulted() {
                    return Faulted;
                }
            }
        }
        self.fpiar = ipc;
        let exc = exc_bits(sf.flags);
        self.fpsr |= exc | accrued(exc);
        let v = exc_vector((exc & self.fpcr) | (exc & 0x1800));
        if v != 0 {
            let f = &mut self.fpu060;
            f.frame = 2;
            f.latch = v & 7;
            f.fs0 = operand.hi << 16;
            f.fs1 = (operand.lo >> 32) as u32;
            f.fs2 = operand.lo as u32;
            return fx(v, 3, self.pc, address);
        }
        Fine
    }

    /// FBcc (fpu060_helper's execute_conditional).
    fn fp060_fbcc(&mut self, op: u32, w1: u32, w2: u32, ipc: u32) -> Done {
        if self.fpu060.frame == 0 {
            self.fpu060.frame = 1;
        }
        if let Some(d) = self.fp060_deliver(ipc) {
            return d;
        }
        self.fpiar = ipc;
        if self.fpu060_off() {
            return fx(11, 4, self.pc, 0);
        }
        let cond = op & 63;
        if cond & 0x10 != 0 && self.fpsr & FPCC_NAN != 0 {
            self.fpsr |= 0x8080;
            if self.fpcr & 0x8000 != 0 {
                return fx(48, 0, ipc, ipc);
            }
        }
        if self.fp060_test(cond & 15) {
            let disp = if op & 0x40 != 0 {
                (w1 << 16) | w2
            } else {
                w1 as u16 as i16 as i32 as u32
            };
            self.pc = ipc.wrapping_add(2).wrapping_add(disp);
            self.change_of_flow = true;
        }
        Fine
    }

    /// FScc / FDBcc / FTRAPcc, which the 68060 does not have: vector 11,
    /// format 2, the operand not read.
    fn fp060_ccond<B: AddressBus>(
        &mut self,
        op: u32,
        w1: u32,
        w2: u32,
        ipc: u32,
        bus: &mut B,
    ) -> Done {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let db = op & 0xFFF8 == 0xF248;
        let trap = (0xF27A..=0xF27C).contains(&op);
        if !db && !trap && mode != 0 && (mode == 1 || (mode == 7 && reg > 1)) {
            return fx(11, 0, ipc, ipc);
        }
        if self.fpu060.frame == 0 {
            self.fpu060.frame = 1;
        }
        if let Some(d) = self.fp060_deliver(ipc) {
            return d;
        }
        if self.emulate_unimplemented_060 && !self.fpu060_off() {
            return Emulate;
        }
        let mut raw = 0;
        if db {
            raw = (w1 << 16) | w2;
        } else if !trap && mode != 0 {
            let mut a = self.fp060_ea_addr(bus, mode, reg);
            if self.faulted() {
                return Faulted;
            }
            if mode == 4 {
                a = a.wrapping_sub(if reg == 7 { 2 } else { 1 });
            }
            raw = a;
        }
        self.fpiar = ipc;
        if self.fpu060_off() {
            return fx(11, 4, self.pc, raw);
        }
        fx(11, 2, self.pc, raw)
    }

    /// FSAVE / FRESTORE (fpu060_helper's execute_frame): three longs.
    fn fp060_frame<B: AddressBus>(&mut self, bus: &mut B, op: u32, ipc: u32) -> Done {
        let restore = op & 0x40 != 0;
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        if !self.is_supervisor() {
            return fx(8, 0, ipc, ipc);
        }
        if mode < 2
            || (if restore { mode == 4 } else { mode == 3 })
            || (mode == 7 && reg > if restore { 3 } else { 1 })
        {
            return fx(11, 0, ipc, ipc);
        }
        let mut address = self.fp060_ea_addr(bus, mode, reg);
        if self.faulted() {
            return Faulted;
        }
        if self.fpu060_off() {
            self.fpiar = ipc;
            return fx(11, 4, self.pc, address);
        }
        if mode == 4 {
            address = address.wrapping_sub(12);
        }
        let f = self.fpu060;
        let words = [
            (f.fs0 & 0xFFFF_0000)
                | if f.frame == 2 {
                    0xE000 | (f.latch & 7)
                } else if f.frame != 0 {
                    0x6000
                } else {
                    0
                },
            f.fs1,
            f.fs2,
        ];
        let mut got = [0u32; 3];
        for (i, g) in got.iter_mut().enumerate() {
            let a = address.wrapping_add(4 * i as u32);
            if restore {
                *g = self.read_32(bus, a);
            } else {
                self.write_32(bus, a, words[i]);
            }
            if self.faulted() {
                return Faulted;
            }
        }
        if restore {
            let f = &mut self.fpu060;
            f.fs0 = got[0] & 0xFFFF_0000;
            f.fs1 = got[1];
            f.fs2 = got[2];
            f.pend = 0;
            let ff = (got[0] >> 8) & 0xFF;
            let v = got[0] & 7;
            if ff == 0x60 {
                f.frame = 1;
            } else if ff == 0xE0 {
                f.frame = 2;
                if v == 7 {
                    f.pend_dt = true;
                } else {
                    f.pend = 48 + v as i32;
                }
            } else if ff != 0 {
                return fx(14, 0, self.pc, ipc);
            } else {
                self.fpcr = 0;
                self.fpsr = 0;
                self.fpiar = 0;
                for i in 0..8 {
                    self.fp_set(
                        i,
                        Fx80 {
                            hi: 0x7FFF,
                            lo: u64::MAX,
                        },
                    );
                }
                self.fpu060.frame = 0;
            }
        }
        if restore && mode == 3 {
            self.set_a(reg as usize, address.wrapping_add(12));
        }
        if !restore && mode == 4 {
            self.set_a(reg as usize, address);
        }
        if !restore {
            let f = &mut self.fpu060;
            f.frame = i32::from(f.frame != 0);
            f.pend = 0;
        }
        Fine
    }
}
