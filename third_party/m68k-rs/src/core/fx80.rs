//! XNR: 80-bit extended arithmetic of the 68060 FPU of a 060turbo board, as
//! the SoftFloat of windows_x68k_mcp's `fpu060_helper` does it (its
//! `SOFTFLOAT_68K` code): the rounding precision of FPCR, the exception
//! flags, the 68K NaN, the exponent ranges of single and double precision,
//! and FSGLMUL/FSGLDIV rounding only the significand.
//!
//! Rewritten in Rust from goose_sharp_x68000's `m40_softfloat.goose` (by
//! manymids, GPL-2.0-or-later), keeping only its 68060 paths. Under the
//! GPL-3.0-or-later of XNR.
//!
//! The rounding (`round_pack_68k`, `overflow_68k`), the 68K NaN and the flag
//! handling are derivative work: they follow the SOFTFLOAT_68K code of the
//! SoftFloat in fpu060_helper (QEMU / Hatari SoftFloat, derived from SoftFloat
//! Release 2a by John R. Hauser). Notice for those parts:
//!
//!   This work is derived from the SoftFloat IEC/IEEE Floating-point
//!   Arithmetic Package, Release 2a, written by John R. Hauser.
//!   THIS SOFTWARE IS DISTRIBUTED AS IS, FOR FREE. Although reasonable effort
//!   has been made to avoid it, THIS SOFTWARE MAY CONTAIN FAULTS THAT WILL AT
//!   TIMES RESULT IN INCORRECT BEHAVIOR. USE OF THIS SOFTWARE IS RESTRICTED TO
//!   PERSONS AND ORGANIZATIONS WHO CAN AND WILL TAKE FULL RESPONSIBILITY FOR
//!   ANY AND ALL LOSSES, COSTS, OR OTHER PROBLEMS ARISING FROM ITS USE.
//!   Derivative works are acceptable, even for commercial purposes, so long
//!   as (1) they include prominent notice that the work is derivative, and
//!   (2) they include prominent notice akin to these four paragraphs for
//!   those parts of this code that are retained.
//!
//! No other model uses this file: the 68881/68882/68040 arithmetic of
//! m68k-rs is unchanged.

/// An extended number: `hi` holds the sign (bit 15) and the biased exponent,
/// `lo` the significand with its explicit integer bit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Fx80 {
    pub hi: u32,
    pub lo: u64,
}

pub(crate) const FL_INEX: u32 = 1;
pub(crate) const FL_UNFL: u32 = 2;
pub(crate) const FL_OVFL: u32 = 4;
pub(crate) const FL_DZ: u32 = 8;
pub(crate) const FL_INV: u32 = 16;
pub(crate) const FL_SNAN: u32 = 32;

pub(crate) const ROUND_RN: i32 = 0;
pub(crate) const ROUND_RZ: i32 = 1;
pub(crate) const ROUND_RM: i32 = 2;
pub(crate) const ROUND_RP: i32 = 3;

const INT_BIT: u64 = 0x8000_0000_0000_0000;

/// The rounding state of one operation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sf {
    pub round: i32,
    /// 80, 64 or 32 bits of significand.
    pub prec: i32,
    pub flags: u32,
    /// Round the significand to single precision and keep the extended
    /// exponent range (FSGLMUL, FSGLDIV).
    pub sig_only: bool,
}

impl Default for Sf {
    fn default() -> Self {
        Sf {
            round: ROUND_RN,
            prec: 80,
            flags: 0,
            sig_only: false,
        }
    }
}

pub(crate) fn pack(sign: u32, exp: i32, sig: u64) -> Fx80 {
    Fx80 {
        hi: ((sign & 1) << 15) | ((exp as u32) & 0x7FFF),
        lo: sig,
    }
}
pub(crate) fn zero(sign: u32) -> Fx80 {
    pack(sign, 0, 0)
}
pub(crate) fn inf(sign: u32) -> Fx80 {
    pack(sign, 0x7FFF, INT_BIT)
}
pub(crate) fn qnan() -> Fx80 {
    Fx80 {
        hi: 0x7FFF,
        lo: u64::MAX,
    }
}
fn sign_of(a: Fx80) -> u32 {
    (a.hi >> 15) & 1
}
fn exp_of(a: Fx80) -> i32 {
    (a.hi & 0x7FFF) as i32
}
pub(crate) fn is_nan(a: Fx80) -> bool {
    (a.hi & 0x7FFF) == 0x7FFF && (a.lo << 1) != 0
}
pub(crate) fn is_inf(a: Fx80) -> bool {
    (a.hi & 0x7FFF) == 0x7FFF && (a.lo << 1) == 0
}
fn is_snan(a: Fx80) -> bool {
    is_nan(a) && (a.lo & 0x4000_0000_0000_0000) == 0
}

pub(crate) fn clz64(x: u64) -> i32 {
    x.leading_zeros() as i32
}

fn rshift_sticky(v: u64, shift: i32) -> u64 {
    if shift <= 0 {
        return v;
    }
    if shift >= 64 {
        return u64::from(v != 0);
    }
    let lost = v << (64 - shift);
    (v >> shift) | u64::from(lost != 0)
}

fn jam64(a: u64, count: i32) -> u64 {
    if count == 0 {
        return a;
    }
    if count < 64 {
        return (a >> count) | u64::from((a << (64 - count)) != 0);
    }
    u64::from(a != 0)
}

/// Normalize a finite non-zero number so that bit 63 is set. An exponent of
/// 0 stays 0 here (SOFTFLOAT_68K's normalizeFloatx80Subnormal).
pub(crate) fn normalize(exp: i32, sig: u64) -> (i32, u64) {
    if sig == 0 {
        return (0, 0);
    }
    let lz = clz64(sig);
    (exp - lz, sig << lz)
}

fn should_round_up(sign: u32, lsb: u64, extra: u64, mode: i32) -> bool {
    if extra == 0 {
        return false;
    }
    match mode {
        ROUND_RN => {
            if extra > INT_BIT {
                true
            } else if extra < INT_BIT {
                false
            } else {
                (lsb & 1) != 0
            }
        }
        ROUND_RZ => false,
        ROUND_RM => sign != 0,
        _ => sign == 0,
    }
}

impl Sf {
    /// SOFTFLOAT_68K's roundAndPackFloatx80.
    pub(crate) fn round_pack(&mut self, sign: u32, exp_in: i32, sig0: u64, sig1: u64) -> Fx80 {
        let mut zexp = exp_in;
        let mut z0 = sig0;
        let mut z1 = sig1;
        let rne = self.round == ROUND_RN;
        if self.sig_only || self.prec == 32 || self.prec == 64 {
            let (mut rinc, mut rmask): (u64, u64) = if !self.sig_only && self.prec == 64 {
                (0x400, 0x7FF)
            } else {
                (0x80_0000_0000, 0xFF_FFFF_FFFF)
            };
            if z1 != 0 {
                z0 |= 1;
            }
            if self.round == ROUND_RZ {
                rinc = 0;
            } else if self.round == ROUND_RP {
                rinc = if sign != 0 { 0 } else { rmask };
            } else if self.round == ROUND_RM {
                rinc = if sign != 0 { rmask } else { 0 };
            }
            let mut rbits = z0 & rmask;
            if self.sig_only {
                if zexp >= 0x7FFE || zexp < 0 {
                    if zexp > 0x7FFE || (zexp == 0x7FFE && z0.wrapping_add(rinc) < z0) {
                        self.flags |= FL_OVFL;
                        if (z0 & rmask) != 0 {
                            self.flags |= FL_INEX;
                        }
                        if self.round == ROUND_RZ
                            || (sign != 0 && self.round == ROUND_RP)
                            || (sign == 0 && self.round == ROUND_RM)
                        {
                            return pack(sign, 0x7FFE, u64::MAX);
                        }
                        return pack(sign, 0x7FFF, 0);
                    }
                    if zexp < 0 {
                        self.flags |= FL_UNFL;
                        z0 = jam64(z0, -zexp);
                        zexp = 0;
                        rbits = z0 & rmask;
                        if rbits != 0 {
                            self.flags |= FL_INEX;
                        }
                        z0 = z0.wrapping_add(rinc);
                        if rne && rbits == rinc {
                            rmask |= rinc << 1;
                        }
                        z0 &= !rmask;
                        return pack(sign, zexp, z0);
                    }
                }
            } else {
                let off: i32 = if self.prec == 64 { 0x3C00 } else { 0x3F80 };
                if (0x7FFE - off) < zexp || (zexp == 0x7FFE - off && z0.wrapping_add(rinc) < z0) {
                    self.flags |= FL_OVFL;
                    if (z0 & rmask) != 0 {
                        self.flags |= FL_INEX;
                    }
                    if self.round == ROUND_RZ
                        || (sign != 0 && self.round == ROUND_RP)
                        || (sign == 0 && self.round == ROUND_RM)
                    {
                        return pack(sign, 0x7FFE - off, !rmask);
                    }
                    return pack(sign, 0x7FFF, 0);
                }
                if zexp < off + 1 {
                    // The smallest exponent of the format, the significand
                    // shifted right and not normalized.
                    self.flags |= FL_UNFL;
                    z0 = jam64(z0, off + 1 - zexp);
                    zexp = off + 1;
                    rbits = z0 & rmask;
                    if rbits != 0 {
                        self.flags |= FL_INEX;
                    }
                    z0 = z0.wrapping_add(rinc);
                    let ri = rmask.wrapping_add(1);
                    if rne && (rbits << 1) == ri {
                        rmask |= ri;
                    }
                    z0 &= !rmask;
                    return pack(sign, zexp, z0);
                }
            }
            if rbits != 0 {
                self.flags |= FL_INEX;
            }
            z0 = z0.wrapping_add(rinc);
            if z0 < rinc {
                zexp += 1;
                z0 = INT_BIT;
            }
            let ri = rmask.wrapping_add(1);
            if rne && (rbits << 1) == ri {
                rmask |= ri;
            }
            z0 &= !rmask;
            if z0 == 0 {
                zexp = 0;
            }
            return pack(sign, zexp, z0);
        }
        let inc_of = |z1: u64, round: i32| -> bool {
            match round {
                ROUND_RN => (z1 & INT_BIT) != 0,
                ROUND_RP => sign == 0 && z1 != 0,
                ROUND_RM => sign != 0 && z1 != 0,
                _ => false,
            }
        };
        let mut inc = inc_of(z1, self.round);
        if zexp >= 0x7FFE || zexp < 0 {
            if zexp > 0x7FFE || (zexp == 0x7FFE && z0 == u64::MAX && inc) {
                return self.overflow(sign, z0, z1);
            }
            if zexp < 0 {
                self.flags |= FL_UNFL;
                let c = -zexp;
                if c < 64 {
                    z1 = (z0 << (64 - c)) | u64::from(z1 != 0);
                    z0 >>= c;
                } else if c == 64 {
                    z1 = z0 | u64::from(z1 != 0);
                    z0 = 0;
                } else {
                    z1 = u64::from((z0 | z1) != 0);
                    z0 = 0;
                }
                zexp = 0;
                if z1 != 0 {
                    self.flags |= FL_INEX;
                }
                inc = inc_of(z1, self.round);
                if inc {
                    z0 = z0.wrapping_add(1);
                    if (z1 << 1) == 0 && rne {
                        z0 &= !1;
                    }
                }
                return pack(sign, zexp, z0);
            }
        }
        if z1 != 0 {
            self.flags |= FL_INEX;
        }
        if inc {
            z0 = z0.wrapping_add(1);
            if z0 == 0 {
                zexp += 1;
                z0 = INT_BIT;
            } else if (z1 << 1) == 0 && rne {
                z0 &= !1;
            }
        } else if z0 == 0 {
            zexp = 0;
        }
        pack(sign, zexp, z0)
    }

    fn overflow(&mut self, sign: u32, _z0: u64, z1: u64) -> Fx80 {
        self.flags |= FL_OVFL;
        if z1 != 0 {
            self.flags |= FL_INEX;
        }
        if self.round == ROUND_RZ
            || (sign != 0 && self.round == ROUND_RP)
            || (sign == 0 && self.round == ROUND_RM)
        {
            return pack(sign, 0x7FFE, u64::MAX);
        }
        pack(sign, 0x7FFF, 0)
    }

    /// The NaN of two operands, made quiet (the 68K way: bit 62 only).
    pub(crate) fn propagate_nan(&mut self, a: Fx80, b: Fx80) -> Fx80 {
        if is_snan(a) || is_snan(b) {
            self.flags |= FL_SNAN;
        }
        let q: u64 = 0x4000_0000_0000_0000;
        if is_nan(a) {
            return Fx80 {
                hi: a.hi,
                lo: a.lo | q,
            };
        }
        if is_nan(b) {
            return Fx80 {
                hi: b.hi,
                lo: b.lo | q,
            };
        }
        self.flags |= FL_INV;
        qnan()
    }

    pub(crate) fn to_f32(&mut self, a: Fx80) -> u32 {
        let sign = sign_of(a);
        let exp = exp_of(a);
        let sig = a.lo;
        if exp == 0x7FFF {
            if (sig << 1) != 0 {
                if (sig & 0x4000_0000_0000_0000) == 0 {
                    self.flags |= FL_SNAN;
                }
                let payload = ((sig >> 40) as u32) & 0x7F_FFFF;
                return (sign << 31) | 0x7FC0_0000 | payload;
            }
            return (sign << 31) | 0x7F80_0000;
        }
        if sig == 0 {
            return sign << 31;
        }
        let (e, nsig) = normalize(exp, sig);
        let mut fexp = e - 0x3FFF + 127;
        if fexp <= 0 {
            let shifted = rshift_sticky(nsig, 1 - fexp);
            let mut res = (shifted >> 40) as u32;
            let extra = shifted << 24;
            if extra != 0 {
                self.flags |= FL_INEX | FL_UNFL;
            }
            if should_round_up(sign, u64::from(res & 1), extra, self.round) {
                res = res.wrapping_add(1);
            }
            return (sign << 31) | res;
        }
        let mut mant = ((nsig >> 40) as u32) & 0x7F_FFFF;
        let extra = nsig << 24;
        if extra != 0 {
            self.flags |= FL_INEX;
        }
        if should_round_up(sign, u64::from(mant & 1), extra, self.round) {
            mant += 1;
            if mant >= 0x80_0000 {
                mant = 0;
                fexp += 1;
            }
        }
        if fexp >= 0xFF {
            self.flags |= FL_OVFL | FL_INEX;
            if self.round == ROUND_RZ
                || (self.round == ROUND_RM && sign == 0)
                || (self.round == ROUND_RP && sign != 0)
            {
                return (sign << 31) | 0x7F7F_FFFF;
            }
            return (sign << 31) | 0x7F80_0000;
        }
        (sign << 31) | ((fexp as u32) << 23) | mant
    }

    pub(crate) fn to_f64(&mut self, a: Fx80) -> u64 {
        let sign = u64::from(sign_of(a));
        let exp = exp_of(a);
        let sig = a.lo;
        if exp == 0x7FFF {
            if (sig << 1) != 0 {
                if (sig & 0x4000_0000_0000_0000) == 0 {
                    self.flags |= FL_SNAN;
                }
                let payload = (sig >> 11) & 0x000F_FFFF_FFFF_FFFF;
                return (sign << 63) | 0x7FF8_0000_0000_0000 | payload;
            }
            return (sign << 63) | 0x7FF0_0000_0000_0000;
        }
        if sig == 0 {
            return sign << 63;
        }
        let (e, nsig) = normalize(exp, sig);
        let mut dexp = e - 0x3FFF + 1023;
        if dexp <= 0 {
            let shifted = rshift_sticky(nsig, 1 - dexp);
            let mut mant = shifted >> 11;
            let extra = shifted << 53;
            if extra != 0 {
                self.flags |= FL_INEX | FL_UNFL;
            }
            if should_round_up(sign as u32, mant & 1, extra, self.round) {
                mant = mant.wrapping_add(1);
            }
            return (sign << 63) | mant;
        }
        let mut mant = (nsig >> 11) & 0x000F_FFFF_FFFF_FFFF;
        let extra = nsig << 53;
        if extra != 0 {
            self.flags |= FL_INEX;
        }
        if should_round_up(sign as u32, mant & 1, extra, self.round) {
            mant += 1;
            if mant >= 0x0010_0000_0000_0000 {
                mant = 0;
                dexp += 1;
            }
        }
        if dexp >= 0x7FF {
            self.flags |= FL_OVFL | FL_INEX;
            if self.round == ROUND_RZ
                || (self.round == ROUND_RM && sign == 0)
                || (self.round == ROUND_RP && sign != 0)
            {
                return (sign << 63) | 0x7FEF_FFFF_FFFF_FFFF;
            }
            return (sign << 63) | 0x7FF0_0000_0000_0000;
        }
        (sign << 63) | ((dexp as u64) << 52) | mant
    }

    fn add_mags(&mut self, sign: u32, ea: i32, sa: u64, eb: i32, sb: u64) -> Fx80 {
        let (ea, sa, eb, sb) = if ea < eb {
            (eb, sb, ea, sa)
        } else {
            (ea, sa, eb, sb)
        };
        let diff = ea - eb;
        let (sb_hi, sb_lo) = if diff == 0 {
            (sb, 0)
        } else if diff < 64 {
            (sb >> diff, sb << (64 - diff))
        } else if diff == 64 {
            (0, sb)
        } else {
            (0, u64::from(sb != 0))
        };
        let sum = sa.wrapping_add(sb_hi);
        if sum < sa {
            let extra = (sum << 63) | (sb_lo >> 1) | (sb_lo & 1);
            let sig = INT_BIT | (sum >> 1);
            return self.round_pack(sign, ea + 1, sig, extra);
        }
        self.round_pack(sign, ea, sum, sb_lo)
    }

    fn sub_mags(&mut self, sign_a: u32, ea: i32, sa: u64, eb: i32, sb: u64) -> Fx80 {
        let mut sign = sign_a;
        let (ea, sa, eb, sb) = if ea < eb || (ea == eb && sa < sb) {
            sign ^= 1;
            (eb, sb, ea, sa)
        } else {
            (ea, sa, eb, sb)
        };
        if ea == eb && sa == sb {
            return zero(u32::from(self.round == ROUND_RM));
        }
        let diff = ea - eb;
        let (sb_hi, sb_lo) = if diff == 0 {
            (sb, 0)
        } else if diff < 64 {
            (sb >> diff, sb << (64 - diff))
        } else if diff == 64 {
            (0, sb)
        } else {
            (0, u64::from(sb != 0))
        };
        let (mut res_lo, borrow) = if sb_lo != 0 {
            (0u64.wrapping_sub(sb_lo), 1)
        } else {
            (0, 0)
        };
        let mut res_hi = sa.wrapping_sub(sb_hi).wrapping_sub(borrow);
        let mut exp = ea;
        if res_hi == 0 {
            if res_lo == 0 {
                return zero(u32::from(self.round == ROUND_RM));
            }
            let lz = clz64(res_lo);
            res_hi = res_lo << lz;
            res_lo = 0;
            exp -= 64 + lz;
        } else {
            let lz = clz64(res_hi);
            if lz > 0 {
                res_hi = (res_hi << lz) | (res_lo >> (64 - lz));
                res_lo <<= lz;
                exp -= lz;
            }
        }
        self.round_pack(sign, exp, res_hi, res_lo)
    }

    fn add_signed(&mut self, a: Fx80, b: Fx80, flip_b: u32) -> Fx80 {
        if is_nan(a) || is_nan(b) {
            return self.propagate_nan(a, b);
        }
        let sa = sign_of(a);
        let sb = sign_of(b) ^ flip_b;
        if is_inf(a) {
            if is_inf(b) && sa != sb {
                self.flags |= FL_INV;
                return qnan();
            }
            return inf(sa);
        }
        if is_inf(b) {
            return inf(sb);
        }
        let za = a.lo == 0;
        let zb = b.lo == 0;
        if za && zb {
            let zsign = if sa == sb {
                sa
            } else {
                u32::from(self.round == ROUND_RM)
            };
            return zero(zsign);
        }
        // Adding 0 still rounds the other to the precision.
        if za {
            let (e, m) = normalize(exp_of(b), b.lo);
            return self.round_pack(sb, e, m, 0);
        }
        if zb {
            let (e, m) = normalize(exp_of(a), a.lo);
            return self.round_pack(sa, e, m, 0);
        }
        let (ea, ma) = normalize(exp_of(a), a.lo);
        let (eb, mb) = normalize(exp_of(b), b.lo);
        if sa == sb {
            self.add_mags(sa, ea, ma, eb, mb)
        } else {
            self.sub_mags(sa, ea, ma, eb, mb)
        }
    }

    pub(crate) fn add(&mut self, a: Fx80, b: Fx80) -> Fx80 {
        self.add_signed(a, b, 0)
    }
    pub(crate) fn sub(&mut self, a: Fx80, b: Fx80) -> Fx80 {
        self.add_signed(a, b, 1)
    }

    pub(crate) fn mul(&mut self, a: Fx80, b: Fx80) -> Fx80 {
        if is_nan(a) || is_nan(b) {
            return self.propagate_nan(a, b);
        }
        let sign = sign_of(a) ^ sign_of(b);
        if is_inf(a) || is_inf(b) {
            // The 68060's infinity has a zero significand: look at the
            // exponent too.
            let za = a.lo == 0 && !is_inf(a);
            let zb = b.lo == 0 && !is_inf(b);
            if za || zb {
                self.flags |= FL_INV;
                return qnan();
            }
            return inf(sign);
        }
        if a.lo == 0 || b.lo == 0 {
            return zero(sign);
        }
        let (ea, ma) = normalize(exp_of(a), a.lo);
        let (eb, mb) = normalize(exp_of(b), b.lo);
        let mut exp = ea + eb - 0x3FFF;
        let p = u128::from(ma) * u128::from(mb);
        let mut hi = (p >> 64) as u64;
        let mut lo = p as u64;
        if (hi & INT_BIT) != 0 {
            exp += 1;
        } else {
            hi = (hi << 1) | (lo >> 63);
            lo <<= 1;
        }
        self.round_pack(sign, exp, hi, lo)
    }

    pub(crate) fn div(&mut self, a: Fx80, b: Fx80) -> Fx80 {
        if is_nan(a) || is_nan(b) {
            return self.propagate_nan(a, b);
        }
        let sign = sign_of(a) ^ sign_of(b);
        if is_inf(a) {
            if is_inf(b) {
                self.flags |= FL_INV;
                return qnan();
            }
            return inf(sign);
        }
        if is_inf(b) {
            return zero(sign);
        }
        if b.lo == 0 {
            if a.lo == 0 {
                self.flags |= FL_INV;
                return qnan();
            }
            self.flags |= FL_DZ;
            return inf(sign);
        }
        if a.lo == 0 {
            return zero(sign);
        }
        let (ea, ma) = normalize(exp_of(a), a.lo);
        let (eb, mb) = normalize(exp_of(b), b.lo);
        let mut exp = ea - eb + 0x3FFF;
        let mut rem_hi: u64 = 0;
        let mut rem_lo: u64;
        if ma >= mb {
            rem_lo = ma - mb;
        } else {
            exp -= 1;
            rem_hi = ma >> 63;
            rem_lo = ma << 1;
            let under = rem_lo < mb;
            rem_lo = rem_lo.wrapping_sub(mb);
            if under {
                rem_hi = rem_hi.wrapping_sub(1);
            }
        }
        let mut q: u64 = INT_BIT;
        let mut bit: u64 = INT_BIT >> 1;
        for _ in 0..63 {
            rem_hi = (rem_hi << 1) | (rem_lo >> 63);
            rem_lo <<= 1;
            if rem_hi > 0 || rem_lo >= mb {
                let under = rem_lo < mb;
                rem_lo = rem_lo.wrapping_sub(mb);
                if under {
                    rem_hi = rem_hi.wrapping_sub(1);
                }
                q |= bit;
            }
            bit >>= 1;
        }
        rem_hi = (rem_hi << 1) | (rem_lo >> 63);
        rem_lo <<= 1;
        let mut extra: u64 = 0;
        if rem_hi > 0 || rem_lo >= mb {
            let under = rem_lo < mb;
            rem_lo = rem_lo.wrapping_sub(mb);
            if under {
                rem_hi = rem_hi.wrapping_sub(1);
            }
            extra = INT_BIT;
        }
        if rem_hi != 0 || rem_lo != 0 {
            extra |= 1;
        }
        self.round_pack(sign, exp, q, extra)
    }

    pub(crate) fn sqrt(&mut self, a: Fx80) -> Fx80 {
        if is_nan(a) {
            return self.propagate_nan(a, a);
        }
        let sign = sign_of(a);
        if a.lo == 0 {
            return a;
        }
        if sign != 0 {
            self.flags |= FL_INV;
            return qnan();
        }
        if is_inf(a) {
            return a;
        }
        let (ea, ma) = normalize(exp_of(a), a.lo);
        let unb = ea - 0x3FFF;
        let odd = (unb & 1) != 0;
        let res_exp = (unb - i32::from(odd)) / 2 + 0x3FFF;
        let (mut in_hi, mut in_lo) = if odd { (ma, 0u64) } else { (ma >> 1, ma << 63) };
        let (mut rem_hi, mut rem_lo, mut root_hi, mut root_lo) = (0u64, 0u64, 0u64, 0u64);
        for _ in 0..65 {
            let top2 = in_hi >> 62;
            in_hi = (in_hi << 2) | (in_lo >> 62);
            in_lo <<= 2;
            rem_hi = (rem_hi << 2) | (rem_lo >> 62);
            rem_lo = (rem_lo << 2) | top2;
            let trial_hi = (root_hi << 2) | (root_lo >> 62);
            let trial_lo = (root_lo << 2) | 1;
            root_hi = (root_hi << 1) | (root_lo >> 63);
            root_lo <<= 1;
            if rem_hi > trial_hi || (rem_hi == trial_hi && rem_lo >= trial_lo) {
                let under = rem_lo < trial_lo;
                rem_lo = rem_lo.wrapping_sub(trial_lo);
                rem_hi = rem_hi.wrapping_sub(trial_hi + u64::from(under));
                root_lo |= 1;
            }
        }
        let sig = (root_hi << 63) | (root_lo >> 1);
        let mut extra: u64 = (root_lo & 1) << 63;
        if rem_hi != 0 || rem_lo != 0 {
            extra |= 1;
        }
        self.round_pack(0, res_exp, sig, extra)
    }
}

pub(crate) fn from_i32(v: i32) -> Fx80 {
    if v == 0 {
        return zero(0);
    }
    let sign = u32::from(v < 0);
    let mag = i64::from(v).unsigned_abs();
    let lz = clz64(mag);
    pack(sign, 0x3FFF + (63 - lz), mag << lz)
}

pub(crate) fn from_f32(bits: u32) -> Fx80 {
    let sign = (bits >> 31) & 1;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let frac = u64::from(bits & 0x7F_FFFF);
    if exp == 0xFF {
        if frac == 0 {
            return inf(sign);
        }
        return pack(sign, 0x7FFF, INT_BIT | 0x4000_0000_0000_0000 | (frac << 40));
    }
    if exp == 0 {
        if frac == 0 {
            return zero(sign);
        }
        let lz = clz64(frac);
        return pack(sign, 0x3FFF - 126 - (lz - 40), frac << lz);
    }
    pack(sign, exp + (0x3FFF - 127), INT_BIT | (frac << 40))
}

pub(crate) fn from_f64(bits: u64) -> Fx80 {
    let sign = ((bits >> 63) & 1) as u32;
    let exp = ((bits >> 52) & 0x7FF) as i32;
    let frac = bits & 0x000F_FFFF_FFFF_FFFF;
    if exp == 0x7FF {
        if frac == 0 {
            return inf(sign);
        }
        return pack(sign, 0x7FFF, INT_BIT | 0x4000_0000_0000_0000 | (frac << 11));
    }
    if exp == 0 {
        if frac == 0 {
            return zero(sign);
        }
        let lz = clz64(frac);
        return pack(sign, 0x3FFF - 1022 - (lz - 11), frac << lz);
    }
    pack(sign, exp + (0x3FFF - 1023), INT_BIT | (frac << 11))
}
