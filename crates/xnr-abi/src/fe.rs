//! FLOAT 2.03 の命令効果。値はホストの浮動小数点ではなく、M0 と一致したビット操作。
//! 一致を確認していない `$FE` 番号は false を返し、レジスタを変えない。

mod angle;
mod curve;
mod digits;
mod double;
mod pair;
mod random;
mod real;
mod text;

const C: u16 = 1;
const V: u16 = 2;
const Z: u16 = 4;
const N: u16 = 8;
const X: u16 = 0x10;

struct Flags {
    ccr: u16,
}

impl Flags {
    fn new() -> Self {
        Self { ccr: 0 }
    }

    fn has(&self, bit: u16) -> bool {
        self.ccr & bit != 0
    }

    fn put(&mut self, n: u32, z: bool, v: bool, c: bool, x: Option<bool>) {
        let old_x = self.ccr & X;
        let xbit = match x {
            Some(true) => X,
            Some(false) => 0,
            None => old_x,
        };
        self.ccr = (if n != 0 { N } else { 0 })
            | (if z { Z } else { 0 })
            | (if v { V } else { 0 })
            | (if c { C } else { 0 })
            | xbit;
    }
}

fn add(a: u32, b: u32, f: &mut Flags) -> u32 {
    let (s, c) = a.overflowing_add(b);
    let v = (a ^ s) & (b ^ s) & 0x8000_0000 != 0;
    f.put(s >> 31, s == 0, v, c, Some(c));
    s
}

fn sub(a: u32, b: u32, f: &mut Flags) -> u32 {
    let (s, c) = a.overflowing_sub(b);
    let v = (a ^ b) & (a ^ s) & 0x8000_0000 != 0;
    f.put(s >> 31, s == 0, v, c, Some(c));
    s
}

fn cmp(a: u32, b: u32, f: &mut Flags) {
    let (s, c) = a.overflowing_sub(b);
    let v = (a ^ b) & (a ^ s) & 0x8000_0000 != 0;
    f.put(s >> 31, s == 0, v, c, None);
}

fn neg(a: u32, f: &mut Flags) -> u32 {
    sub(0, a, f)
}

fn tst(a: u32, f: &mut Flags) {
    f.put(a >> 31, a == 0, false, false, None);
}

fn clr(f: &mut Flags) {
    f.put(0, true, false, false, None);
}

fn lsl1(a: u32, f: &mut Flags) -> u32 {
    let c = a >> 31 != 0;
    let s = a << 1;
    f.put(s >> 31, s == 0, false, c, Some(c));
    s
}

fn roxl1(a: u32, f: &mut Flags) -> u32 {
    let c = a >> 31 != 0;
    let s = (a << 1) | u32::from(f.has(X));
    f.put(s >> 31, s == 0, false, c, Some(c));
    s
}

fn bset0(a: u32, f: &mut Flags) -> u32 {
    f.put(
        u32::from(f.has(N)),
        a & 1 == 0,
        f.has(V),
        f.has(C),
        Some(f.has(X)),
    );
    a | 1
}

fn mulu(a: u32, b: u32, f: &mut Flags) -> u32 {
    let r = (a & 0xFFFF) * (b & 0xFFFF);
    f.put(r >> 31, r == 0, false, false, None);
    r
}

fn andi_fe(f: &mut Flags) {
    f.ccr &= 0x1E;
}

fn ori_c(f: &mut Flags) {
    f.ccr |= C;
}

fn move_ccr(f: &mut Flags, value: u16) {
    f.ccr = value & 0x1F;
}

fn move_flags(value: u32, f: &mut Flags) {
    f.put(value >> 31, value == 0, false, false, None);
}

fn swap32(v: u32) -> u32 {
    v.rotate_left(16)
}

fn mul32(d0: u32, d1: u32, f: &mut Flags) -> (u32, u32) {
    let mut d2 = mulu(d0, d1 & 0xFFFF, f);
    let mut below = d2;
    clr(f);
    let mut top = 0u32;
    d2 = swap32(d0);
    d2 = mulu(d1, d2 & 0xFFFF, f);
    let mut blob = (u64::from(top) << 32) | u64::from(below);
    let mid = ((blob >> 16) & 0xFFFF_FFFF) as u32;
    let mid2 = add(mid, d2, f);
    blob = (blob & !0xFFFF_FFFF_0000) | (u64::from(mid2) << 16);
    if f.has(C) {
        blob += 1 << 48;
    }
    top = (blob >> 32) as u32;
    below = blob as u32;
    d2 = swap32(d1);
    d2 = mulu(d0, d2 & 0xFFFF, f);
    blob = (u64::from(top) << 32) | u64::from(below);
    let mid = ((blob >> 16) & 0xFFFF_FFFF) as u32;
    let mid2 = add(mid, d2, f);
    blob = (blob & !0xFFFF_FFFF_0000) | (u64::from(mid2) << 16);
    if f.has(C) {
        blob += 1 << 48;
    }
    top = (blob >> 32) as u32;
    below = blob as u32;
    let high_a = swap32(d0);
    let high_b = swap32(d1);
    let prod = mulu(high_b, high_a & 0xFFFF, f);
    let high = add(prod, top, f);
    move_flags(below, f);
    (high, below)
}

fn div_loop(mut d0: u32, d1: u32, f: &mut Flags) -> (u32, u32) {
    let mut d2 = 0u32;
    for _ in 0..32 {
        d0 = lsl1(d0, f);
        d2 = roxl1(d2, f);
        cmp(d2, d1, f);
        if !f.has(C) {
            d0 = bset0(d0, f);
            d2 = sub(d2, d1, f);
        }
    }
    (d0, d2)
}

fn lmul(d0_in: u32, d1_in: u32) -> (u32, u16) {
    let mut f = Flags::new();
    let mut d0 = d0_in;
    let mut d1 = d1_in;
    let mut d7 = d0;
    if d0 == 0 {
        clr(&mut f);
        return (0, f.ccr);
    }
    if d0 & 0x8000_0000 != 0 {
        d0 = neg(d0, &mut f);
    }
    d7 ^= d1;
    if d1 == 0 {
        clr(&mut f);
        return (0, f.ccr);
    }
    if d1 & 0x8000_0000 != 0 {
        d1 = neg(d1, &mut f);
    }
    if (d0 | d1) >> 16 == 0 {
        d0 = mulu(d1, d0, &mut f);
    } else {
        let (high, low) = mul32(d0, d1, &mut f);
        tst(high, &mut f);
        if high != 0 {
            move_ccr(&mut f, 3);
            return (high, f.ccr);
        }
        d0 = low;
    }
    tst(d7, &mut f);
    if d7 & 0x8000_0000 != 0 {
        cmp(d0, 0x8000_0000, &mut f);
        if d0 > 0x8000_0000 {
            move_ccr(&mut f, 3);
            return (d0, f.ccr);
        }
        d0 = neg(d0, &mut f);
        andi_fe(&mut f);
        return (d0, f.ccr);
    }
    tst(d0, &mut f);
    if d0 & 0x8000_0000 != 0 {
        move_ccr(&mut f, 3);
        return (d0, f.ccr);
    }
    andi_fe(&mut f);
    (d0, f.ccr)
}

fn ldiv(d0_in: u32, orig_d1: u32) -> (u32, u16) {
    let mut f = Flags::new();
    let mut d0 = d0_in;
    let mut d7 = d0;
    if d0 == 0 {
        cmp(d0, 0x8000_0000, &mut f);
        andi_fe(&mut f);
        return (d0, f.ccr);
    }
    if d0 & 0x8000_0000 != 0 {
        d0 = neg(d0, &mut f);
    }
    d7 ^= orig_d1;
    tst(orig_d1, &mut f);
    if orig_d1 == 0 {
        ori_c(&mut f);
        return (d0, f.ccr);
    }
    let d1 = if orig_d1 & 0x8000_0000 != 0 {
        neg(orig_d1, &mut f)
    } else {
        orig_d1
    };
    if d1 < 0x1_0000 {
        let d2 = d0;
        let high = (d0 >> 16) & 0xFFFF;
        cmp(high, d1 & 0xFFFF, &mut f);
        if f.has(C) {
            let q = d2 / d1;
            d0 = q & 0xFFFF;
            f.put((q >> 15) & 1, q == 0, false, false, None);
        } else {
            let (q1, r1) = (high / d1, high % d1);
            let dividend2 = (r1 << 16) | (d2 & 0xFFFF);
            let q2 = dividend2 / d1;
            d0 = (q1 << 16) | (q2 & 0xFFFF);
            f.put((q2 >> 15) & 1, q2 & 0xFFFF == 0, false, false, None);
        }
    } else {
        d0 = div_loop(d0, d1, &mut f).0;
    }
    tst(d7, &mut f);
    if d7 & 0x8000_0000 != 0 {
        d0 = neg(d0, &mut f);
        andi_fe(&mut f);
        return (d0, f.ccr);
    }
    cmp(d0, 0x8000_0000, &mut f);
    if d0 == 0x8000_0000 {
        d0 = d0.wrapping_sub(1);
        move_ccr(&mut f, 3);
        return (d0, f.ccr);
    }
    andi_fe(&mut f);
    (d0, f.ccr)
}

fn lmod(d0_in: u32, orig_d1: u32) -> (u32, u16) {
    let mut f = Flags::new();
    let mut d0 = d0_in;
    let d7 = d0;
    if d0 == 0 {
        cmp(d0, 0x8000_0000, &mut f);
        andi_fe(&mut f);
        return (0, f.ccr);
    }
    if d0 & 0x8000_0000 != 0 {
        d0 = neg(d0, &mut f);
    }
    tst(orig_d1, &mut f);
    if orig_d1 == 0 {
        ori_c(&mut f);
        return (d0, f.ccr);
    }
    let d1 = if orig_d1 & 0x8000_0000 != 0 {
        neg(orig_d1, &mut f)
    } else {
        orig_d1
    };
    let mut rem = div_loop(d0, d1, &mut f).1;
    tst(d7, &mut f);
    if d7 & 0x8000_0000 != 0 {
        rem = neg(rem, &mut f);
    }
    move_flags(rem, &mut f);
    (rem, f.ccr)
}

fn umul(d0: u32, d1: u32) -> (u32, u16) {
    let mut f = Flags::new();
    if (d0 | d1) >> 16 == 0 {
        return (mulu(d1, d0, &mut f), f.ccr);
    }
    let (high, low) = mul32(d0, d1, &mut f);
    tst(high, &mut f);
    if high != 0 {
        move_ccr(&mut f, 3);
        return (high, f.ccr);
    }
    move_flags(low, &mut f);
    (low, f.ccr)
}

fn udiv(d0: u32, d1: u32) -> (u32, u16) {
    let mut f = Flags::new();
    tst(d0, &mut f);
    if d0 == 0 {
        return (d0, f.ccr);
    }
    tst(d1, &mut f);
    if d1 == 0 {
        ori_c(&mut f);
        return (d0, f.ccr);
    }
    if d1 < 0x1_0000 {
        let high = d0 >> 16;
        cmp(high, d1 & 0xFFFF, &mut f);
        if !f.has(C) {
            let (q1, r1) = (high / d1, high % d1);
            let dividend2 = (r1 << 16) | (d0 & 0xFFFF);
            let q2 = dividend2 / d1;
            let mut g = Flags::new();
            g.put((q1 >> 15) & 1, q1 & 0xFFFF == 0, false, false, Some(false));
            andi_fe(&mut g);
            return ((q1 << 16) | (q2 & 0xFFFF), g.ccr);
        }
        let q = d0 / d1;
        let mut g = Flags::new();
        g.put((q >> 15) & 1, q == 0, false, false, Some(false));
        andi_fe(&mut g);
        return (q & 0xFFFF, g.ccr);
    }
    let q = div_loop(d0, d1, &mut f).0;
    andi_fe(&mut f);
    (q, f.ccr)
}

fn umod(d0: u32, d1: u32) -> (u32, u16) {
    let mut f = Flags::new();
    if d0 == 0 {
        move_flags(0, &mut f);
        return (0, f.ccr);
    }
    tst(d1, &mut f);
    if d1 == 0 {
        clr(&mut f);
        ori_c(&mut f);
        return (0, f.ccr);
    }
    let rem = div_loop(d0, d1, &mut f).1;
    move_flags(rem, &mut f);
    (rem, f.ccr)
}

fn imul(d0: u32, d1: u32, d2: u32) -> (u32, u32, u16) {
    let mut f = Flags::new();
    let (high, low) = mul32(d0, d1, &mut f);
    move_flags(d2, &mut f);
    (high, low, f.ccr)
}

fn idiv(d0: u32, d1: u32) -> (u32, u32, u16) {
    let mut f = Flags::new();
    tst(d1, &mut f);
    if d1 == 0 {
        ori_c(&mut f);
        return (d0, d1, f.ccr);
    }
    let (q, rem) = div_loop(d0, d1, &mut f);
    move_flags(rem, &mut f);
    (q, rem, f.ccr)
}

fn unpack(bits: u32) -> (u32, u32, u32) {
    (
        bits & 0x8000_0000,
        (bits >> 23) & 0xFF,
        (bits & 0x7F_FFFF) | 0x80_0000,
    )
}

fn pack(sign: u32, exp: u32, sig: u32) -> u32 {
    (sign & 0x8000_0000) | ((exp & 0xFF) << 23) | (sig & 0x7F_FFFF)
}

fn fadd_inf(d0: u32, d1: u32) -> (u32, u16) {
    let d6 = 0x7F80_0000;
    if d0 & 0x7FFF_FFFF != d6 {
        return (d0, 0);
    }
    let d4 = d1 & 0x7FFF_FFFF;
    if d4 < d6 {
        return (d0, 0);
    }
    if d4 != d6 {
        return (d1, 0);
    }
    if d0 == d1 {
        return (d0, 0);
    }
    (0x7FFF_FFFF, C)
}

fn fadd_diff(a: u32, b: u32) -> (u32, u16) {
    let (mut sa, mut ea, mut ma) = unpack(a);
    let (mut sb, mut eb, mut mb) = unpack(b);
    if eb > ea {
        std::mem::swap(&mut sa, &mut sb);
        std::mem::swap(&mut ea, &mut eb);
        std::mem::swap(&mut ma, &mut mb);
    }
    let diff = ea - eb;
    if diff >= 0x19 {
        mb = 0;
    } else if diff != 0 {
        ea = (ea - 2) & 0xFFFF;
        ma <<= 2;
        mb <<= 2;
        mb >>= diff;
    }
    if ma == mb {
        return (0, 0);
    }
    if mb > ma {
        sa = sb;
        ea = eb;
        std::mem::swap(&mut ma, &mut mb);
    }
    let mut sm = ma.wrapping_sub(mb);
    loop {
        if sm >= 0x100_0000 {
            sm >>= 1;
            ea = (ea + 1) & 0xFFFF;
            continue;
        }
        if sm >= 0x80_0000 {
            break;
        }
        sm <<= 1;
        ea = (ea - 1) & 0xFFFF;
        if ea == 0 {
            return (0, 0);
        }
    }
    if ea >= 0xFF {
        return ((sa & 0x8000_0000) | 0x7F80_0000, 3);
    }
    (pack(sa, ea, sm), 0)
}

fn fadd_same(a: u32, b: u32) -> (u32, u16) {
    let (mut sa, mut ea, mut ma) = unpack(a);
    let (mut sb, mut eb, mut mb) = unpack(b);
    if eb > ea {
        std::mem::swap(&mut sa, &mut sb);
        std::mem::swap(&mut ea, &mut eb);
        std::mem::swap(&mut ma, &mut mb);
    }
    let diff = ea - eb;
    let mut sm = if diff >= 0x19 {
        ma
    } else if diff == 0 {
        let added = ma.wrapping_add(mb);
        let bit = added & 1;
        ea = (ea + 1) & 0xFFFF;
        (added >> 1) + bit
    } else {
        let bit = (mb >> (diff - 1)) & 1;
        ma.wrapping_add(mb >> diff).wrapping_add(bit)
    };
    if sm >= 0x100_0000 {
        sm >>= 1;
        ea = (ea + 1) & 0xFFFF;
    }
    if ea >= 0xFF {
        return (0x7F80_0000, 3);
    }
    (pack(sa, ea, sm), 0)
}

fn fadd(d0: u32, mut d1: u32, neg_right: bool) -> (u32, u16) {
    if neg_right {
        d1 ^= 0x8000_0000;
    }
    let d6 = 0x7F80_0000;
    if d0 & d6 == 0 {
        if d1 == 0x8000_0000 {
            return (0, 0);
        }
        return (d1, 0);
    }
    if d0 & d6 == d6 {
        return fadd_inf(d0, d1);
    }
    if d1 & d6 == 0 {
        if d0 == 0x8000_0000 {
            return (0, 0);
        }
        return (d0, 0);
    }
    if d1 & d6 == d6 {
        return (d1, 0);
    }
    if (d0 ^ d1) & 0x8000_0000 != 0 {
        return fadd_diff(d0, d1);
    }
    fadd_same(d0, d1)
}

fn fmul(left: u32, right: u32) -> (u32, u16) {
    let sign = (left ^ right) & 0x8000_0000;
    let exp_mask = 0x7F80_0000u32;
    let le = left & exp_mask;
    let re = right & exp_mask;
    if le == 0 {
        if re != exp_mask {
            return (0, 0);
        }
        if right & 0x7F_FFFF == 0 {
            return (sign | 0x7FFF_FFFF, C);
        }
        return (right, 0);
    }
    if le == exp_mask {
        if re == exp_mask {
            if left & 0x7F_FFFF != 0 {
                return (left, 0);
            }
            return (right, 0);
        }
        if left & 0x7F_FFFF != 0 {
            return (left, 0);
        }
        if re == 0 {
            return (sign | 0x7FFF_FFFF, C);
        }
        return (sign | exp_mask, 0);
    }
    if re == 0 {
        return (0, 0);
    }
    if re == exp_mask {
        if right & 0x7F_FFFF == 0 {
            return (sign | exp_mask, 0);
        }
        return (right, 0);
    }
    let mut a = swap32(left << 6);
    let mut b = swap32(right << 6);
    a = (a & 0xFFFF_0000) | (a & 0x1FFF) | 0x2000;
    b = (b & 0xFFFF_0000) | (b & 0x1FFF) | 0x2000;
    let (a2, b2) = (a, b);
    a = swap32(a);
    b = swap32(b);
    let low = (a2 & 0xFFFF) * (b2 & 0xFFFF);
    let cross_b = (a2 & 0xFFFF) * (b & 0xFFFF);
    let cross_a = (b2 & 0xFFFF) * (a & 0xFFFF);
    let total = u64::from(cross_a) + u64::from(cross_b);
    let carry = u32::from(total > 0xFFFF_FFFF);
    let mut acc = swap32((total as u32) & 0xFFFF_0000);
    acc = acc.wrapping_add(low);
    acc = acc.wrapping_add(swap32(carry));
    acc >>= 2;
    let mut bump = 0u32;
    if acc >= 0x200_0000 {
        acc >>= 1;
        bump = 0x80_0000;
    }
    acc = acc.wrapping_add(1);
    acc >>= 1;
    let frac = acc & 0x7F_FFFF;
    let sum = u64::from(le) + u64::from(bump) + u64::from(re);
    let exp = (sum.wrapping_sub(0x3F80_0000)) as u32;
    if exp == 0 || sum < 0x3F80_0000 {
        return (0, C);
    }
    if exp >= exp_mask {
        return (sign | exp_mask, 3);
    }
    (sign | exp | frac, 0)
}

fn divu_low(dividend: u32, divisor: u32) -> Option<u32> {
    if divisor == 0 {
        return None;
    }
    let q = dividend / divisor;
    if q > 0xFFFF {
        return None;
    }
    let r = dividend % divisor;
    Some((r << 16) | (q & 0xFFFF))
}

fn fdiv(left: u32, right: u32) -> (u32, u16) {
    let sign = (left ^ right) & 0x8000_0000;
    let em = 0x7F80_0000u32;
    let le = left & em;
    let re = right & em;
    if le == 0 {
        if re == em {
            if right & 0x7F_FFFF == 0 {
                return (0, 0);
            }
            return (right, 0);
        }
        if re != 0 {
            return (0, 0);
        }
        return (sign | 0x7FFF_FFFF, C);
    }
    if le == em {
        if re == em {
            let both_clear = left & 0x7F_FFFF == 0 && right & 0x7F_FFFF == 0;
            if both_clear {
                return (sign | 0x7FFF_FFFF, C);
            }
            if left & 0x7F_FFFF != 0 {
                return (left, 0);
            }
            return (right, 0);
        }
        if left & 0x7F_FFFF != 0 {
            return (left, 0);
        }
        return (sign | em, 0);
    }
    if re == 0 {
        return (sign | em, C | Z);
    }
    if re == em {
        if right & 0x7F_FFFF == 0 {
            return (0, 0);
        }
        return (right, 0);
    }
    let mut d0s = ((left & 0x7F_FFFF) | 0x80_0000) << 4;
    let mut d1s = swap32((right << 8) | 0x8000_0000);
    let mut d2 = d0s;
    if let Some(divided) = divu_low(d2, d1s & 0xFFFF) {
        d2 = divided;
    }
    let mut d3 = d2 & 0xFFFF;
    let mut d4 = (d2 & 0xFFFF).wrapping_mul(d1s & 0xFFFF);
    d1s = swap32(d1s);
    let mut d7 = (d2 & 0xFFFF).wrapping_mul(d1s & 0xFFFF);
    d7 = swap32(d7 & 0xFFFF_0000);
    d4 = d4.wrapping_add(d7);
    let borrowed = d0s < d4;
    d0s = d0s.wrapping_sub(d4);
    if borrowed {
        d7 = swap32(d1s & 0xFFFF_0000);
        for _ in 0..64 {
            d3 = d3.wrapping_sub(1) & 0xFFFF;
            let total = u64::from(d0s) + u64::from(d7);
            d0s = total as u32;
            if total > 0xFFFF_FFFF {
                break;
            }
        }
    }
    d3 = swap32(d3) & 0xFFFF_0000;
    d0s = swap32(d0s) & 0xFFFF_0000;
    d1s = swap32(d1s);
    let low_q = divu_low(d0s, d1s & 0xFFFF).map_or(0xFFFF, |v| v & 0xFFFF);
    d3 |= low_q;
    let mut acc = d3;
    let mut exp = le;
    while acc >= 0x1000_0000 {
        acc >>= 1;
        exp = exp.wrapping_add(0x80_0000);
    }
    acc = acc.wrapping_add(7);
    acc >>= 4;
    let frac = acc & 0x7F_FFFF;
    let total = exp.wrapping_add(0x3F00_0000);
    if total <= re {
        return (0, C);
    }
    exp = total.wrapping_sub(re);
    if exp >= em {
        return (sign | em, 3);
    }
    (sign | exp | frac, 0)
}

fn fcmp(d0: u32, d1: u32) -> u16 {
    if d0 & 0x8000_0000 != 0 {
        if d1 & 0x8000_0000 == 0 {
            return 9;
        }
        let diff = d0.wrapping_sub(d1);
        if d0 < d1 {
            return 0;
        }
        if diff != 0 {
            return 9;
        }
        return 4;
    }
    if d1 & 0x8000_0000 != 0 {
        return 0;
    }
    if d0 < d1 {
        return 9;
    }
    if d0 != d1 {
        return 0;
    }
    4
}

fn ftol(d0_in: u32) -> (u32, u16) {
    if d0_in == 0x4F00_0000 {
        return (0x7FFF_FFFF, C);
    }
    let exp = (d0_in >> 23) & 0xFF;
    if exp == 0xFF {
        if d0_in.wrapping_add(d0_in) == 0xFF00_0000 {
            let out = if d0_in & 0x8000_0000 != 0 {
                0x8000_0000
            } else {
                0x7FFF_FFFF
            };
            return (out, C);
        }
        return (0x7FFF_FF00, C);
    }
    if exp < 0x7F {
        return (0, X | Z);
    }
    let sig = (d0_in & 0x7F_FFFF) | 0x80_0000;
    if exp > 0x9E || (exp == 0x9E && sig != 0x80_0000) {
        let out = if d0_in & 0x8000_0000 != 0 {
            0x8000_0000
        } else {
            0x7FFF_FFFF
        };
        return (out, C);
    }
    if exp == 0x9E {
        return (0x8000_0000, N);
    }
    let mut sig = sig;
    if exp < 0x96 {
        sig >>= 0x17 - (exp - 0x7F);
    } else if exp > 0x96 {
        sig <<= exp - 0x7F - 0x17;
    }
    if d0_in & 0x8000_0000 != 0 {
        sig = 0u32.wrapping_sub(sig);
    }
    (sig, 0)
}

fn ror32(v: u32, n: u32) -> u32 {
    v.rotate_right(n & 31)
}

fn ftod(d0: u32) -> (u32, u32, u16) {
    if d0 == 0 || d0 == 0x8000_0000 {
        return (d0, 0, Z);
    }
    if d0 & 0x7FFF_FFFF == 0x7F80_0000 {
        let high = (d0 & 0x8000_0000) | 0x7FF0_0000;
        return (high, 0, if high & 0x8000_0000 != 0 { N } else { 0 });
    }
    if d0 & 0x7FFF_FFFF > 0x7F80_0000 {
        let high = d0 | 0x7FFF_FFFF;
        return (
            high,
            0xFFFF_FFFF,
            if high & 0x8000_0000 != 0 { N } else { 0 },
        );
    }
    let low = ror32(d0 & 0xFFFF, 3) & 0xFFFF_0000;
    let bias = if d0 & 0x8000_0000 != 0 {
        0xA800_0000
    } else {
        0x3800_0000
    };
    let high = (d0 >> 3).wrapping_add(bias);
    (high, low, if high & 0x8000_0000 != 0 { N } else { 0 })
}

fn add_sized(a: u32, b: u32, f: &mut Flags, mask: u32, nbit: u32) -> u32 {
    let total = u64::from(a & mask) + u64::from(b & mask);
    let res = (total as u32) & mask;
    let carry = total > u64::from(mask);
    let sa = a & nbit != 0;
    let sb = b & nbit != 0;
    let ss = res & nbit != 0;
    let overflow = sa == sb && sa != ss;
    f.ccr = (if carry { X | C } else { 0 })
        | (if ss { N } else { 0 })
        | (if res == 0 { Z } else { 0 })
        | (if overflow { V } else { 0 });
    res
}

fn dbcs(d1: u32, f: &Flags) -> (u32, bool) {
    if f.has(C) {
        return (d1, false);
    }
    let low = d1.wrapping_sub(1) & 0xFFFF;
    ((d1 & 0xFFFF_0000) | low, low != 0xFFFF)
}

fn bchg31(d0: u32, f: &mut Flags) -> u32 {
    let z = if d0 & 0x8000_0000 == 0 { Z } else { 0 };
    f.ccr = (f.ccr & !Z) | z;
    d0 ^ 0x8000_0000
}

fn logic_flags(f: &mut Flags, value: u32, nbit: u32) {
    let width = nbit | nbit.wrapping_sub(1);
    f.ccr = (if f.has(X) { X } else { 0 })
        | (if value & nbit != 0 { N } else { 0 })
        | (if value & width == 0 { Z } else { 0 });
}

fn rol_keep_x(mut d: u32, n: u32, f: &mut Flags) -> u32 {
    let mut carry = false;
    for _ in 0..n {
        carry = d & 0x8000_0000 != 0;
        d = (d << 1) | u32::from(carry);
    }
    f.ccr = (if f.has(X) { X } else { 0 })
        | (if d & 0x8000_0000 != 0 { N } else { 0 })
        | (if d == 0 { Z } else { 0 })
        | (if carry { C } else { 0 });
    d
}

fn ror_keep_x(mut d: u32, n: u32, f: &mut Flags) -> u32 {
    let mut carry = false;
    for _ in 0..n {
        carry = d & 1 != 0;
        d = (d >> 1) | if carry { 0x8000_0000 } else { 0 };
    }
    f.ccr = (if f.has(X) { X } else { 0 })
        | (if d & 0x8000_0000 != 0 { N } else { 0 })
        | (if d == 0 { Z } else { 0 })
        | (if carry { C } else { 0 });
    d
}

fn asl_n(mut d: u32, n: u32, f: &mut Flags) -> u32 {
    let mut carry = false;
    let mut overflow = false;
    for _ in 0..n {
        carry = d & 0x8000_0000 != 0;
        let new = d << 1;
        if (d & 0x8000_0000) != (new & 0x8000_0000) {
            overflow = true;
        }
        d = new;
    }
    f.ccr = (if carry { X | C } else { 0 })
        | (if d & 0x8000_0000 != 0 { N } else { 0 })
        | (if d == 0 { Z } else { 0 })
        | (if overflow { V } else { 0 });
    d
}

fn negx_w(d: u32, f: &mut Flags) -> u32 {
    let x = u32::from(f.has(X));
    let low = d & 0xFFFF;
    let res = 0u32.wrapping_sub(low).wrapping_sub(x) & 0xFFFF;
    let borrow = low + x != 0;
    let true_v = -i64::from(low) - i64::from(x);
    let overflow = !(-32768..=32767).contains(&true_v);
    let z = if res != 0 {
        0
    } else if f.has(Z) {
        Z
    } else {
        0
    };
    f.ccr = (if borrow { X | C } else { 0 })
        | (if res & 0x8000 != 0 { N } else { 0 })
        | z
        | (if overflow { V } else { 0 });
    (d & 0xFFFF_0000) | res
}

fn neg_w(d: u32, f: &mut Flags) -> u32 {
    let low = d & 0xFFFF;
    let res = 0u32.wrapping_sub(low) & 0xFFFF;
    let borrow = low != 0;
    f.ccr = (if borrow { X | C } else { 0 })
        | (if res & 0x8000 != 0 { N } else { 0 })
        | (if res == 0 { Z } else { 0 })
        | (if low == 0x8000 { V } else { 0 });
    (d & 0xFFFF_0000) | res
}

fn ltof_pos(mut d0: u32, d1_in: u32, f: &mut Flags) -> u32 {
    let mut d1 = d1_in;
    if d0 < 0x1_0000 {
        d1 = (d1 & 0xFFFF_0000) | 0x8E;
        loop {
            let low = add_sized(d0 & 0xFFFF, d0 & 0xFFFF, f, 0xFFFF, 0x8000);
            d0 = (d0 & 0xFFFF_0000) | low;
            let (next, branch) = dbcs(d1, f);
            d1 = next;
            if !branch {
                break;
            }
        }
        d0 = swap32(d0);
        d0 = (d0 & 0xFFFF_0000) | (d1 & 0xFFFF);
        logic_flags(f, d1 & 0xFFFF, 0x8000);
        d0 = rol_keep_x(d0, 7, f);
        d0 = swap32(d0);
        logic_flags(f, d0, 0x8000_0000);
        return d0;
    }
    d1 = (d1 & 0xFFFF_0000) | 0x9E;
    loop {
        d0 = add_sized(d0, d0, f, 0xFFFF_FFFF, 0x8000_0000);
        let (next, branch) = dbcs(d1, f);
        d1 = next;
        if !branch {
            break;
        }
    }
    d0 = add_sized(d0, 0x100, f, 0xFFFF_FFFF, 0x8000_0000);
    d1 = negx_w(d1, f);
    d1 = neg_w(d1, f);
    d0 = (d0 & 0xFFFF_FF00) | (d1 & 0xFF);
    logic_flags(f, d1 & 0xFF, 0x80);
    d0 = ror_keep_x(d0, 8, f);
    let carry = d0 & 1 != 0;
    d0 >>= 1;
    f.ccr = (if carry { X | C } else { 0 }) | (if d0 == 0 { Z } else { 0 });
    d0
}

fn ltof(d0_in: u32, d1_in: u32) -> (u32, u16) {
    let mut f = Flags::new();
    if d0_in == 0 {
        return (0, Z);
    }
    let negative = d0_in & 0x8000_0000 != 0;
    let mut d0 = if negative {
        d0_in.wrapping_neg()
    } else {
        d0_in
    };
    d0 = ltof_pos(d0, d1_in, &mut f);
    if negative {
        d0 = bchg31(d0, &mut f);
    }
    (d0, f.ccr)
}

fn keep_xz(f: &mut Flags, negative: bool, zero: bool) {
    f.ccr = (f.ccr & X) | (if negative { N } else { 0 }) | (if zero { Z } else { 0 });
}

fn ltod_pos(mut d0: u32, f: &mut Flags) -> (u32, u32) {
    if d0 >= 0x1_0000 {
        let mut d1 = 0x41E;
        loop {
            d0 = add_sized(d0, d0, f, 0xFFFF_FFFF, 0x8000_0000);
            let (next, branch) = dbcs(d1, f);
            d1 = next;
            if !branch {
                break;
            }
        }
        let saved = d0 & 0xFFFF;
        d0 = (d0 & 0xFFFF_0000) | (d0 & 0xF000);
        logic_flags(f, d0 & 0xFFFF, 0x8000);
        d0 = (d0 & 0xFFFF_0000) | ((d0 | (d1 & 0xFFFF)) & 0xFFFF);
        logic_flags(f, d0 & 0xFFFF, 0x8000);
        d1 = saved;
        logic_flags(f, d1, 0x8000);
        d1 <<= 16;
        keep_xz(f, d1 & 0x8000_0000 != 0, d1 == 0);
        d1 = asl_n(d1, 4, f);
        d0 = swap32(d0);
        keep_xz(f, d0 & 0x8000_0000 != 0, d0 == 0);
        d0 = rol_keep_x(d0, 4, f);
        return (d0, d1);
    }
    let mut d1 = 0x40E;
    loop {
        let low = add_sized(d0 & 0xFFFF, d0 & 0xFFFF, f, 0xFFFF, 0x8000);
        d0 = (d0 & 0xFFFF_0000) | low;
        let (next, branch) = dbcs(d1, f);
        d1 = next;
        if !branch {
            break;
        }
    }
    d1 = swap32(d1);
    keep_xz(f, d1 & 0x8000_0000 != 0, d1 == 0);
    d0 |= d1;
    keep_xz(f, d0 & 0x8000_0000 != 0, d0 == 0);
    f.ccr = (f.ccr & X) | Z;
    d0 = rol_keep_x(d0, 4, f);
    (d0, 0)
}

fn ltod(d0_in: u32) -> (u32, u32, u16) {
    let mut f = Flags::new();
    if d0_in == 0 {
        return (0, 0, Z);
    }
    let negative = d0_in & 0x8000_0000 != 0;
    let magnitude = if negative {
        d0_in.wrapping_neg()
    } else {
        d0_in
    };
    let (mut d0, d1) = ltod_pos(magnitude, &mut f);
    if negative {
        d0 = bchg31(d0, &mut f);
    }
    (d0, d1, f.ccr)
}

fn sub_cc(a: u32, b: u32, f: &mut Flags) -> u32 {
    let res = a.wrapping_sub(b);
    let carry = a < b;
    let sa = a & 0x8000_0000 != 0;
    let sb = b & 0x8000_0000 != 0;
    let ss = res & 0x8000_0000 != 0;
    let overflow = sa != sb && sa != ss;
    f.ccr = (if carry { X | C } else { 0 })
        | (if ss { N } else { 0 })
        | (if res == 0 { Z } else { 0 })
        | (if overflow { V } else { 0 });
    res
}

fn neg_cc(d: u32, f: &mut Flags) -> u32 {
    let res = d.wrapping_neg();
    let carry = d != 0;
    f.ccr = (if carry { X | C } else { 0 })
        | (if res & 0x8000_0000 != 0 { N } else { 0 })
        | (if res == 0 { Z } else { 0 })
        | (if d == 0x8000_0000 { V } else { 0 });
    res
}

fn negx_l(d: u32, f: &mut Flags) -> u32 {
    let x = u32::from(f.has(X));
    let res = d.wrapping_neg().wrapping_sub(x);
    let borrow = u64::from(d) + u64::from(x) != 0;
    let true_v = -(i64::from(d)) - i64::from(x);
    let overflow = true_v < i64::from(i32::MIN) || true_v > i64::from(i32::MAX);
    let z = if res != 0 {
        0
    } else if f.has(Z) {
        Z
    } else {
        0
    };
    f.ccr = (if borrow { X | C } else { 0 })
        | (if res & 0x8000_0000 != 0 { N } else { 0 })
        | z
        | (if overflow { V } else { 0 });
    res
}

fn lsl3(mut d: u32, f: &mut Flags) -> u32 {
    let mut carry = false;
    for _ in 0..3 {
        carry = d & 0x8000_0000 != 0;
        d <<= 1;
    }
    f.ccr = (if carry { X | C } else { 0 })
        | (if d & 0x8000_0000 != 0 { N } else { 0 })
        | (if d == 0 { Z } else { 0 });
    d
}

fn narrow_finite(mut d0: u32, mut d1: u32, bias: u32, f: &mut Flags) -> u32 {
    d0 = sub_cc(d0, bias, f);
    if f.has(C) || f.has(Z) {
        return 0;
    }
    d1 = add_sized(d1, 0x1000_0000, f, 0xFFFF_FFFF, 0x8000_0000);
    d0 = negx_l(d0, f);
    d0 = neg_cc(d0, f);
    d1 = (d1 & 0xFFFF_0000) | (d0 & 0xFFFF);
    d0 = lsl3(d0, f);
    d1 = rol_keep_x(d1, 3, f);
    (d0 & 0xFFFF_0000) | (d1 & 0xFFFF)
}

fn dtof(d0: u32, d1: u32) -> (u32, u16) {
    let mut f = Flags::new();
    if d0 == 0 {
        return (0, 0);
    }
    if d0 < 0x47F0_0000 {
        let out = narrow_finite(d0, d1, 0x3800_0000, &mut f);
        if out == 0 && (f.has(C) || f.has(Z)) {
            return (0, 0);
        }
        if out == 0x7F80_0000 {
            return (out, 3);
        }
        return (out, 0);
    }
    if d0 & 0x8000_0000 == 0 {
        if d0 == 0x7FF0_0000 {
            return (d0 & 0xFF80_0000, 0);
        }
        if d0 > 0x7FF0_0000 {
            return (d0 | 0x7FFF_FFFF, 0);
        }
        return (0x7F80_0000, 3);
    }
    if d0 == 0x8000_0000 {
        return (d0, 0);
    }
    if d0 >= 0xC7F0_0000 {
        if d0 == 0xFFF0_0000 {
            return (d0 & 0xFF80_0000, 0);
        }
        if d0 > 0xFFF0_0000 {
            return (d0 | 0x7FFF_FFFF, 0);
        }
        return (0xFF80_0000, 3);
    }
    let out = narrow_finite(d0, d1, 0xB800_0000, &mut f);
    if out == 0 && (f.has(C) || f.has(Z)) {
        return (0, 0);
    }
    if out == 0xFF80_0000 {
        return (out, 3);
    }
    (out | 0x8000_0000, 0)
}

fn shift_count(mut d: u32, count: u32, f: &mut Flags, left: bool) -> u32 {
    let count = count & 63;
    if count == 0 {
        return d;
    }
    let mut carry = false;
    for _ in 0..count {
        if left {
            carry = d & 0x8000_0000 != 0;
            d <<= 1;
        } else {
            carry = d & 1 != 0;
            d >>= 1;
        }
    }
    f.ccr = (if carry { X | C } else { 0 })
        | (if d & 0x8000_0000 != 0 { N } else { 0 })
        | (if d == 0 { Z } else { 0 });
    d
}

fn dtol(d0_in: u32, d1_in: u32) -> (u32, u16) {
    let d2 = d0_in;
    let mut d0 = swap32(d0_in);
    let mut d4 = ((d0 & 0xFFFF) >> 4) & 0x7FF;
    if d4 == 0x7FF {
        let sign = if d1_in != 0 { 0 } else { d2 };
        let out = if sign & 0x8000_0000 != 0 {
            0x8000_0000
        } else {
            0x7FFF_FFFF
        };
        return (out, C);
    }
    d4 = d4.wrapping_sub(0x3FF) & 0xFFFF;
    if d4 & 0x8000 != 0 {
        return (0, 0);
    }
    d0 = (d0 & 0xFFFF_0000) | (d0 & 0xF) | 0x10;
    d0 = swap32(d0);
    if d4 >= 0x1F {
        if d4 == 0x1F && d2 == 0xC1E0_0000 && d1_in == 0 {
            return (0x8000_0000, 0);
        }
        let out = if d2 & 0x8000_0000 != 0 {
            0x8000_0000
        } else {
            0x7FFF_FFFF
        };
        return (out, C);
    }
    let mut f = Flags::new();
    if d4 < 0x14 {
        d0 = shift_count(d0, 0x14 - d4, &mut f, false);
    } else if d4 > 0x14 {
        let count = d4 - 0x14;
        let mut d3 = (d1_in & 0xFFFF_0000) | (d0 & 0xFFFF);
        d0 = shift_count(d0, count, &mut f, true);
        shift_count(d1_in, count, &mut f, true);
        d3 = rol_keep_x(d3, count, &mut f);
        d0 = (d0 & 0xFFFF_0000) | (d3 & 0xFFFF);
    }
    if d2 & 0x8000_0000 != 0 {
        d0 = d0.wrapping_neg();
    }
    (d0, 0)
}

fn dcmp(d0: u32, d1: u32, d2: u32, d3: u32) -> u16 {
    if d0 & 0x8000_0000 == 0 {
        if d2 & 0x8000_0000 != 0 {
            return 0;
        }
        if d0 < d2 || (d0 == d2 && d1 < d3) {
            return 9;
        }
        if d0 == d2 && d1 == d3 {
            return 4;
        }
        return 0;
    }
    if d2 & 0x8000_0000 == 0 {
        return 9;
    }
    if d0 < d2 || (d0 == d2 && d1 < d3) {
        return 0;
    }
    if d0 == d2 && d1 == d3 {
        return 4;
    }
    9
}

/// `$FE` の呼出し 1 つ。答えられない番号と、読み書きできない文字列は false。
pub fn call_fe(cpu: &mut xnr_cpu::M68kCpu, bus: &mut xnr_machine::RamBus, opcode: u16) -> bool {
    apply_fe(cpu, opcode)
        || apply_real(cpu, opcode)
        || on_stack(cpu, bus, opcode).is_some()
        || chance(cpu, bus, opcode).is_some()
        || text::call(cpu, bus, opcode).is_some()
        || digits::call(cpu, bus, opcode).is_some()
}

/// 数を調べる呼出しと数学の関数。
fn apply_real(cpu: &mut xnr_cpu::M68kCpu, opcode: u16) -> bool {
    let regs = cpu.regs();
    let given = [regs.d[0], regs.d[1], regs.d[2], regs.d[3]];
    let Some((d0, d1, d2, ccr)) = real::call(opcode, given) else {
        return false;
    };
    cpu.set_d(0, d0);
    for (index, value) in [(1, d1), (2, d2)] {
        if let Some(value) = value {
            cpu.set_d(index, value);
        }
    }
    cpu.set_sr((regs.sr & 0xFF00) | ccr);
    true
}

/// `_RANDOMIZE`、`_SRAND`、`_RAND`、`_RND`、`_FRND`。
fn chance(cpu: &mut xnr_cpu::M68kCpu, bus: &mut xnr_machine::RamBus, opcode: u16) -> Option<()> {
    let (d0, d1, ccr) = match opcode {
        0xFE0C => {
            let seed = cpu.regs().d[0];
            random::randomize(bus, seed)?;
            (0, None, Z)
        }
        0xFE0D => {
            let seed = cpu.regs().d[0];
            random::seed(bus, seed)?;
            (0, None, Z)
        }
        0xFE0E => (u32::from(random::random(bus)?), None, 0),
        0xFE40 => {
            let (hi, lo) = random::rnd_double(bus)?;
            (hi, Some(lo), 0)
        }
        0xFE70 => {
            let (hi, lo) = random::rnd_double(bus)?;
            let (single, _, _, _) = compute(0xFE1E, [hi, lo, 0, 0])?;
            (single, None, 0)
        }
        _ => return None,
    };
    cpu.set_d(0, d0);
    if let Some(d1) = d1 {
        cpu.set_d(1, d1);
    }
    cpu.set_sr((cpu.regs().sr & 0xFF00) | ccr);
    Some(())
}

/// `$FEE0`–`$FEFD`: 引数をスタックに積む形。計算は引数がレジスターの番号と同じ。
/// 結果は引数のあった場所に返り、D0 と D1 は変わらない。
fn on_stack(cpu: &mut xnr_cpu::M68kCpu, bus: &mut xnr_machine::RamBus, opcode: u16) -> Option<()> {
    const SAME: [u16; 30] = [
        0xFE00, 0xFE01, 0xFE02, 0xFE04, 0xFE05, 0xFE06, 0xFE1A, 0xFE1B, 0xFE1C, 0xFE1D, 0xFE1E,
        0xFE1F, 0xFE29, 0xFE2B, 0xFE2C, 0xFE2D, 0xFE2E, 0xFE2F, 0xFE59, 0xFE5B, 0xFE5C, 0xFE5D,
        0xFE5E, 0xFE5F, 0xFE28, 0xFE58, 0xFE4B, 0xFE7B, 0xFE4C, 0xFE7C,
    ];
    let same = *SAME.get(usize::from(opcode.checked_sub(0xFEE0)?))?;
    let regs = cpu.regs();
    let mut given = [0; 4];
    for (index, value) in (0..).zip(&mut given) {
        let at = regs.a[7].wrapping_add(index * 4);
        *value = bus.read_long(xnr_types::GuestAddr(at)).ok()?;
    }
    let (out0, out1, ccr) = match compute(same, given) {
        Some((out0, out1, ccr, write_d1)) => (out0, write_d1.then_some(out1), ccr),
        None => {
            let (out0, out1, _, ccr) = real::call(same, given)?;
            (out0, out1, ccr)
        }
    };
    let at = regs.a[7];
    bus.write_long(xnr_types::GuestAddr(at), out0).ok()?;
    if let Some(out1) = out1 {
        bus.write_long(xnr_types::GuestAddr(at.wrapping_add(4)), out1)
            .ok()?;
    }
    cpu.set_sr((regs.sr & 0xFF00) | ccr);
    Some(())
}

/// 一致済みの `$FE` 番号のうち、メモリを使わないもの。D2 と D3 は変えない。
fn apply_fe(cpu: &mut xnr_cpu::M68kCpu, opcode: u16) -> bool {
    let regs = cpu.regs();
    let given = [regs.d[0], regs.d[1], regs.d[2], regs.d[3]];
    let Some((out0, out1, ccr, write_d1)) = compute(opcode, given) else {
        return false;
    };
    cpu.set_d(0, out0);
    if write_d1 {
        cpu.set_d(1, out1);
    }
    cpu.set_sr((regs.sr & 0xFF00) | ccr);
    true
}

/// D0、D1、CCR と、D1 が結果かどうか。
fn compute(opcode: u16, [d0, d1, d2, d3]: [u32; 4]) -> Option<(u32, u32, u16, bool)> {
    Some(match opcode {
        0xFE00 => {
            let (v, c) = lmul(d0, d1);
            (v, d1, c, false)
        }
        0xFE01 => {
            let (v, c) = ldiv(d0, d1);
            (v, d1, c, false)
        }
        0xFE02 => {
            let (v, c) = lmod(d0, d1);
            (v, d1, c, false)
        }
        0xFE04 => {
            let (v, c) = umul(d0, d1);
            (v, d1, c, false)
        }
        0xFE05 => {
            let (v, c) = udiv(d0, d1);
            (v, d1, c, false)
        }
        0xFE06 => {
            let (v, c) = umod(d0, d1);
            (v, d1, c, false)
        }
        0xFE08 => {
            let (hi, lo, c) = imul(d0, d1, d2);
            (hi, lo, c, true)
        }
        0xFE09 => {
            let (q, rem, c) = idiv(d0, d1);
            (q, rem, c, true)
        }
        0xFEFE => (0x4945_4545, 0x534F_4654, 0, true),
        0xFE1A => {
            let (hi, lo, c) = ltod(d0);
            (hi, lo, c, true)
        }
        0xFE1B => {
            let (v, c) = dtol(d0, d1);
            (v, d1, c, false)
        }
        0xFE1C => {
            let (v, c) = ltof(d0, d1);
            (v, d1, c, false)
        }
        0xFE1D => {
            let (v, c) = ftol(d0);
            (v, d1, c, false)
        }
        0xFE1E => {
            let (hi, lo, c) = ftod(d0);
            (hi, lo, c, true)
        }
        0xFE1F => {
            let (v, c) = dtof(d0, d1);
            (v, d1, c, false)
        }
        0xFE29 => (d0, d1, dcmp(d0, d1, d2, d3), false),
        0xFE2B..=0xFE2E => {
            let (hi, lo, c) = double::double_op(opcode, d0, d1, d2, d3);
            (hi, lo, c, true)
        }
        0xFE59 => (d0, d1, fcmp(d0, d1), false),
        0xFE5B => {
            let (v, c) = fadd(d0, d1, false);
            (v, d1, c, false)
        }
        0xFE5C => {
            let (v, c) = fadd(d0, d1, true);
            (v, d1, c, false)
        }
        0xFE5D => {
            let (v, c) = fmul(d0, d1);
            (v, d1, c, false)
        }
        0xFE5E => {
            let (v, c) = fdiv(d0, d1);
            (v, d1, c, false)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::apply_fe;
    use xnr_cpu::M68kCpu;

    struct Row {
        op: u16,
        d0: u32,
        d1: u32,
        d2: u32,
        d3: u32,
        out0: u32,
        out1: u32,
        ccr: u16,
    }

    fn matched(op: u16) -> bool {
        matches!(
            op,
            0xFE00
                | 0xFE01
                | 0xFE02
                | 0xFE04
                | 0xFE05
                | 0xFE06
                | 0xFE08
                | 0xFE09
                | 0xFE1A
                | 0xFE1B
                | 0xFE1C
                | 0xFE1D
                | 0xFE1E
                | 0xFE1F
                | 0xFE29
                | 0xFE2B
                | 0xFE2C
                | 0xFE2D
                | 0xFE2E
                | 0xFE59
                | 0xFE5B
                | 0xFE5C
                | 0xFE5D
                | 0xFE5E
        )
    }

    fn run(row: &Row) {
        let mut cpu = M68kCpu::new();
        cpu.set_sr(0x2700);
        cpu.set_d(0, row.d0);
        cpu.set_d(1, row.d1);
        cpu.set_d(2, row.d2);
        cpu.set_d(3, row.d3);
        if !matched(row.op) {
            assert!(
                !apply_fe(&mut cpu, row.op),
                "op {:04X} is not matched",
                row.op
            );
            let regs = cpu.regs();
            assert_eq!(regs.d[0], row.d0);
            assert_eq!(regs.d[1], row.d1);
            assert_eq!(regs.sr, 0x2700);
            return;
        }
        assert!(apply_fe(&mut cpu, row.op), "op {:04X}", row.op);
        let regs = cpu.regs();
        assert_eq!(regs.d[0], row.out0, "d0 {:04X}", row.op);
        assert_eq!(regs.d[1], row.out1, "d1 {:04X}", row.op);
        assert_eq!(regs.sr, 0x2700 | row.ccr, "sr {:04X}", row.op);
    }

    #[test]
    fn measured_float_calls_match_m0() {
        let rows = [
            Row {
                op: 0xFE00,
                d0: 0x0000_3039,
                d1: 0xFFFF_FD5A,
                d2: 0,
                d3: 0,
                out0: 0xFF80_490A,
                out1: 0xFFFF_FD5A,
                ccr: 0x18,
            },
            Row {
                op: 0xFE00,
                d0: 0,
                d1: 0xFFFF_FFFF,
                d2: 0,
                d3: 0,
                out0: 0,
                out1: 0xFFFF_FFFF,
                ccr: 0x04,
            },
            Row {
                op: 0xFE00,
                d0: 0xFFFF_FFFF,
                d1: 0xFFFF_FFFF,
                d2: 0,
                d3: 0,
                out0: 1,
                out1: 0xFFFF_FFFF,
                ccr: 0x10,
            },
            Row {
                op: 0xFE01,
                d0: 0xFFFF_FF9C,
                d1: 7,
                d2: 0,
                d3: 0,
                out0: 0xFFFF_FFF2,
                out1: 7,
                ccr: 0x18,
            },
            Row {
                op: 0xFE01,
                d0: 100,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 100,
                out1: 0,
                ccr: 0x05,
            },
            Row {
                op: 0xFE01,
                d0: 0x8000_0000,
                d1: 0xFFFF_FFFF,
                d2: 0,
                d3: 0,
                out0: 0x7FFF_FFFF,
                out1: 0xFFFF_FFFF,
                ccr: 0x03,
            },
            Row {
                op: 0xFE02,
                d0: 0xFFFF_FF9C,
                d1: 7,
                d2: 0,
                d3: 0,
                out0: 0xFFFF_FFFE,
                out1: 7,
                ccr: 0x18,
            },
            Row {
                op: 0xFE02,
                d0: 5,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 5,
                out1: 0,
                ccr: 0x05,
            },
            Row {
                op: 0xFE04,
                d0: 0xFFFF_FFFF,
                d1: 2,
                d2: 0,
                d3: 0,
                out0: 1,
                out1: 2,
                ccr: 0x03,
            },
            Row {
                op: 0xFE05,
                d0: 100,
                d1: 3,
                d2: 0,
                d3: 0,
                out0: 0x21,
                out1: 3,
                ccr: 0,
            },
            Row {
                op: 0xFE05,
                d0: 1,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 1,
                out1: 0,
                ccr: 0x05,
            },
            Row {
                op: 0xFE06,
                d0: 100,
                d1: 3,
                d2: 0,
                d3: 0,
                out0: 1,
                out1: 3,
                ccr: 0,
            },
            Row {
                op: 0xFE06,
                d0: 1,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0,
                out1: 0,
                ccr: 0x05,
            },
            Row {
                op: 0xFE08,
                d0: 0x0001_0000,
                d1: 0x0001_0000,
                d2: 0,
                d3: 0,
                out0: 1,
                out1: 0,
                ccr: 0x04,
            },
            Row {
                op: 0xFE09,
                d0: 100,
                d1: 7,
                d2: 0,
                d3: 0,
                out0: 14,
                out1: 2,
                ccr: 0,
            },
            Row {
                op: 0xFE09,
                d0: 100,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 100,
                out1: 0,
                ccr: 0x05,
            },
            Row {
                op: 0xFE1C,
                d0: 0,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0,
                out1: 0,
                ccr: 0x04,
            },
            Row {
                op: 0xFE1C,
                d0: 1,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x3F80_0000,
                out1: 0,
                ccr: 0x10,
            },
            Row {
                op: 0xFE1C,
                d0: 0xFFFF_FFFF,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0xBF80_0000,
                out1: 0,
                ccr: 0x14,
            },
            Row {
                op: 0xFE1C,
                d0: 12345,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x4640_E400,
                out1: 0,
                ccr: 0x10,
            },
            Row {
                op: 0xFE1D,
                d0: 0x3F80_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 1,
                out1: 0,
                ccr: 0,
            },
            Row {
                op: 0xFE1D,
                d0: 0xBF80_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0xFFFF_FFFF,
                out1: 0,
                ccr: 0,
            },
            Row {
                op: 0xFE1D,
                d0: 0,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0,
                out1: 0,
                ccr: 0x14,
            },
            Row {
                op: 0xFE1D,
                d0: 0x8000_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0,
                out1: 0,
                ccr: 0x14,
            },
            Row {
                op: 0xFE1D,
                d0: 0x7F80_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x7FFF_FFFF,
                out1: 0,
                ccr: 0x01,
            },
            Row {
                op: 0xFE1D,
                d0: 0x7FC0_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x7FFF_FF00,
                out1: 0,
                ccr: 0x01,
            },
            Row {
                op: 0xFE1A,
                d0: 0,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0,
                out1: 0,
                ccr: 0x04,
            },
            Row {
                op: 0xFE1A,
                d0: 1,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x3FF0_0000,
                out1: 0,
                ccr: 0x10,
            },
            Row {
                op: 0xFE1A,
                d0: 0xFFFF_FFFF,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0xBFF0_0000,
                out1: 0,
                ccr: 0x14,
            },
            Row {
                op: 0xFE1B,
                d0: 0x3FF0_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 1,
                out1: 0,
                ccr: 0,
            },
            Row {
                op: 0xFE1E,
                d0: 0x3F80_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x3FF0_0000,
                out1: 0,
                ccr: 0,
            },
            Row {
                op: 0xFE1E,
                d0: 0x8000_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x8000_0000,
                out1: 0,
                ccr: 0x04,
            },
            Row {
                op: 0xFE1E,
                d0: 0x7FC0_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x7FFF_FFFF,
                out1: 0xFFFF_FFFF,
                ccr: 0,
            },
            Row {
                op: 0xFE1F,
                d0: 0x3FF0_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x3F80_0000,
                out1: 0,
                ccr: 0,
            },
            Row {
                op: 0xFE1F,
                d0: 0x7FF8_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x7FFF_FFFF,
                out1: 0,
                ccr: 0,
            },
            Row {
                op: 0xFE5B,
                d0: 0x3F80_0000,
                d1: 0x4000_0000,
                d2: 0,
                d3: 0,
                out0: 0x4040_0000,
                out1: 0x4000_0000,
                ccr: 0,
            },
            Row {
                op: 0xFE5B,
                d0: 0,
                d1: 0x8000_0000,
                d2: 0,
                d3: 0,
                out0: 0,
                out1: 0x8000_0000,
                ccr: 0,
            },
            Row {
                op: 0xFE5B,
                d0: 0x7F80_0000,
                d1: 0xFF80_0000,
                d2: 0,
                d3: 0,
                out0: 0x7FFF_FFFF,
                out1: 0xFF80_0000,
                ccr: 0x01,
            },
            Row {
                op: 0xFE5B,
                d0: 0x7FC0_0000,
                d1: 0x3F80_0000,
                d2: 0,
                d3: 0,
                out0: 0x7FC0_0000,
                out1: 0x3F80_0000,
                ccr: 0,
            },
            Row {
                op: 0xFE5C,
                d0: 0x3F80_0000,
                d1: 0x4000_0000,
                d2: 0,
                d3: 0,
                out0: 0xBF80_0000,
                out1: 0x4000_0000,
                ccr: 0,
            },
            Row {
                op: 0xFE5D,
                d0: 0x3FC0_0000,
                d1: 0x4000_0000,
                d2: 0,
                d3: 0,
                out0: 0x4040_0000,
                out1: 0x4000_0000,
                ccr: 0,
            },
            Row {
                op: 0xFE5E,
                d0: 0x3F80_0000,
                d1: 0x4000_0000,
                d2: 0,
                d3: 0,
                out0: 0x3F00_0000,
                out1: 0x4000_0000,
                ccr: 0,
            },
            Row {
                op: 0xFE5E,
                d0: 0x3F80_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x7F80_0000,
                out1: 0,
                ccr: 0x05,
            },
            Row {
                op: 0xFE5E,
                d0: 0x3F80_0000,
                d1: 0x8000_0000,
                d2: 0,
                d3: 0,
                out0: 0xFF80_0000,
                out1: 0x8000_0000,
                ccr: 0x05,
            },
            Row {
                op: 0xFE59,
                d0: 0x3F80_0000,
                d1: 0x4000_0000,
                d2: 0,
                d3: 0,
                out0: 0x3F80_0000,
                out1: 0x4000_0000,
                ccr: 0x09,
            },
            Row {
                op: 0xFE59,
                d0: 0x3F80_0000,
                d1: 0x3F80_0000,
                d2: 0,
                d3: 0,
                out0: 0x3F80_0000,
                out1: 0x3F80_0000,
                ccr: 0x04,
            },
            Row {
                op: 0xFE59,
                d0: 0,
                d1: 0x8000_0000,
                d2: 0,
                d3: 0,
                out0: 0,
                out1: 0x8000_0000,
                ccr: 0,
            },
            Row {
                op: 0xFE59,
                d0: 0x7FC0_0000,
                d1: 0x3F80_0000,
                d2: 0,
                d3: 0,
                out0: 0x7FC0_0000,
                out1: 0x3F80_0000,
                ccr: 0,
            },
            Row {
                op: 0xFE59,
                d0: 0x7F80_0000,
                d1: 0x7F80_0000,
                d2: 0,
                d3: 0,
                out0: 0x7F80_0000,
                out1: 0x7F80_0000,
                ccr: 0x04,
            },
            Row {
                op: 0xFE2B,
                d0: 0x3FF0_0000,
                d1: 0,
                d2: 0x4000_0000,
                d3: 0,
                out0: 0x4008_0000,
                out1: 0,
                ccr: 0,
            },
            Row {
                op: 0xFE2B,
                d0: 0,
                d1: 0,
                d2: 0x8000_0000,
                d3: 0,
                out0: 0x8000_0000,
                out1: 0,
                ccr: 0x08,
            },
            Row {
                op: 0xFE2E,
                d0: 0x3FF0_0000,
                d1: 0,
                d2: 0,
                d3: 0,
                out0: 0x7FF0_0000,
                out1: 0,
                ccr: 0x05,
            },
            Row {
                op: 0xFE29,
                d0: 0,
                d1: 0,
                d2: 0x8000_0000,
                d3: 0,
                out0: 0,
                out1: 0,
                ccr: 0,
            },
            Row {
                op: 0xFE29,
                d0: 0x7FF8_0000,
                d1: 0,
                d2: 0x3FF0_0000,
                d3: 0,
                out0: 0x7FF8_0000,
                out1: 0,
                ccr: 0,
            },
        ];
        for row in &rows {
            run(row);
        }
    }

    fn expect_recorded(root: &std::path::Path) {
        let cases = std::fs::read_to_string(root.join("cases.txt")).unwrap();
        let bin = std::fs::read(root.join("m0.bin")).unwrap();
        let rows: Vec<Vec<u32>> = cases
            .lines()
            .map(|line| {
                line.split_whitespace()
                    .map(|w| u32::from_str_radix(w, 16).unwrap())
                    .collect()
            })
            .collect();
        assert_eq!(bin.len(), rows.len() * 20);
        for (i, row) in rows.iter().enumerate() {
            let op = row[0] as u16;
            let base = i * 20;
            let words: Vec<u32> = (0..5)
                .map(|k| {
                    u32::from_be_bytes(bin[base + k * 4..base + k * 4 + 4].try_into().unwrap())
                })
                .collect();
            // Every recorded call preserves D2 and D3. A difference here means
            // the probe ran with other inputs than cases.txt lists.
            assert_eq!(words[2..4], row[3..5], "{op:04X} M0 input {row:?}");
            let mut cpu = M68kCpu::new();
            cpu.set_sr(0x2700);
            cpu.set_d(0, row[1]);
            cpu.set_d(1, row[2]);
            cpu.set_d(2, row[3]);
            cpu.set_d(3, row[4]);
            if !matched(op) {
                assert!(!apply_fe(&mut cpu, op), "{op:04X} must stop");
                assert_eq!(cpu.regs().d[0], row[1]);
                assert_eq!(cpu.regs().sr, 0x2700);
                continue;
            }
            assert!(apply_fe(&mut cpu, op));
            let regs = cpu.regs();
            assert_eq!(regs.d[0], words[0], "{op:04X} d0 {row:?}");
            assert_eq!(regs.d[1], words[1], "{op:04X} d1 {row:?}");
            assert_eq!(regs.d[2], words[2], "{op:04X} d2");
            assert_eq!(regs.d[3], words[3], "{op:04X} d3");
            assert_eq!(
                u32::from(regs.sr & 0x1F),
                words[4] & 0x1F,
                "{op:04X} ccr {row:?}"
            );
        }
    }

    #[test]
    fn wide_float_calls_match_m0() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fe");
        expect_recorded(&root);
        let cases = std::fs::read_to_string(root.join("cases.txt")).unwrap();
        let rows: Vec<Vec<u32>> = cases
            .lines()
            .map(|line| {
                line.split_whitespace()
                    .map(|w| u32::from_str_radix(w, 16).unwrap())
                    .collect()
            })
            .collect();
        for name in ["var_a.bin", "var_0x0.bin", "var_0xFFFFFFFF.bin"] {
            let var = std::fs::read(root.join(name)).unwrap();
            for (i, row) in rows.iter().enumerate() {
                if row[0] != 0xFE08 {
                    continue;
                }
                let base = i * 20;
                let words: Vec<u32> = (0..5)
                    .map(|k| {
                        u32::from_be_bytes(var[base + k * 4..base + k * 4 + 4].try_into().unwrap())
                    })
                    .collect();
                let mut cpu = M68kCpu::new();
                cpu.set_sr(0x2700);
                cpu.set_d(0, row[1]);
                cpu.set_d(1, row[2]);
                cpu.set_d(2, words[2]);
                cpu.set_d(3, words[3]);
                assert!(apply_fe(&mut cpu, 0xFE08));
                let regs = cpu.regs();
                assert_eq!(regs.d[0], words[0], "{name} d0");
                assert_eq!(regs.d[1], words[1], "{name} d1");
                assert_eq!(u32::from(regs.sr & 0x1F), words[4] & 0x1F, "{name} ccr");
            }
        }
    }

    #[test]
    fn extra_float_calls_match_m0() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fe2");
        expect_recorded(&root);
    }

    #[test]
    fn an_unmeasured_fe_opcode_is_left_alone() {
        let mut cpu = M68kCpu::new();
        cpu.set_d(0, 0x1111);
        cpu.set_sr(0x2700);
        assert!(!apply_fe(&mut cpu, 0xFE22));
        assert_eq!(cpu.regs().d[0], 0x1111);
        assert_eq!(cpu.regs().sr, 0x2700);
    }
}
