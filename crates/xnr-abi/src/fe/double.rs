//! 倍精度四則 `_DADD` `_DSUB` `_DMUL` `_DDIV`。
//!
//! 仮数は 53 ビットの整数で扱い、ホストの浮動小数点は使わない。
//! IEEE 754 の最近接丸めとは次の点が違う。根拠は `reports/p2-fe.md`。
//!
//! - 加算は、桁合わせで捨てる最上位ビットを足す。桁上がりで 1 ビット縮めるときは切り捨てる。
//! - 減算は保護ビットを 1 つだけ残し、縮めるときは切り捨てる。
//! - 乗算は部分積の下位を捨ててから丸める。
//! - 除算は 16 ビットずつ商を立て、最後の桁は近似のまま丸める。ちょうど半分は切り捨てる。
//! - 非正規化数の結果は作らず 0 にする。非正規化数の入力は、除算の左辺のほかは 0 と同じ扱いである。

use super::{C, N, V, X, Z};

/// 結果のビット列と CCR。
type Outcome = (u64, u16);

const BIAS: i32 = 1023;
/// 指数欄がすべて 1。無限大か非数。
const SPECIAL: i32 = 0x7FF;
const HIDDEN: u64 = 1 << 52;
const FRACTION: u64 = HIDDEN - 1;
const SIGN: u64 = 1 << 63;
const INFINITY: u64 = 0x7FF << 52;
/// 不正な演算（∞−∞、0×∞、0÷0、∞÷∞）の結果。
const INVALID: Outcome = (!SIGN, C);

fn negative(bits: u64) -> bool {
    bits & SIGN != 0
}

fn exponent(bits: u64) -> i32 {
    ((bits >> 52) & 0x7FF) as i32
}

fn significand(bits: u64) -> u64 {
    (bits & FRACTION) | HIDDEN
}

fn is_infinite(bits: u64) -> bool {
    bits & !SIGN == INFINITY
}

fn is_nan(bits: u64) -> bool {
    bits & !SIGN > INFINITY
}

fn n_flag(bits: u64) -> u16 {
    if negative(bits) {
        N
    } else {
        0
    }
}

fn overflow(sign: u64) -> Outcome {
    (sign | INFINITY, C | V)
}

/// 正規化済みの有限値を詰める。指数が範囲を超えたら無限大。
fn pack(sign: u64, exp: i32, sig: u64) -> u64 {
    sign | ((exp as u64) << 52) | (sig & FRACTION)
}

// ---- 加算と減算 ----

/// 加減算の非数の判定は下位 32 ビットだけを見る。
/// 下位が 0 の非数（`7FF80000:00000000` など）は無限大として扱われる。
fn low_word_nan(bits: u64) -> bool {
    bits as u32 != 0
}

/// 指数欄が 1 で埋まった入力を、加減算がそのまま返すときの値。
fn propagate(bits: u64) -> Outcome {
    let sign = bits & SIGN;
    if low_word_nan(bits) {
        (sign | !SIGN, 0)
    } else {
        (sign | INFINITY, 0)
    }
}

fn zero_operand_flags(result: u64, zero_is_negative: bool) -> u16 {
    let z = if result >> 32 == 0 { Z } else { 0 };
    let x = if zero_is_negative { X } else { 0 };
    n_flag(result) | z | x
}

fn signed_result(sign: u64, exp: i32, sig: u64) -> Outcome {
    if exp >= SPECIAL {
        return overflow(sign);
    }
    let bits = pack(sign, exp, sig);
    (bits, n_flag(bits))
}

/// 同符号の和。`large` の指数は `small` 以上であること。
fn add_magnitudes(sign: u64, large: u64, small: u64) -> Outcome {
    let mut exp = exponent(large);
    let shift = exp - exponent(small);
    let mut sum = significand(large);
    if shift == 0 {
        sum += significand(small);
    } else if shift <= 53 {
        let aligned = significand(small);
        sum += (aligned >> shift) + ((aligned >> (shift - 1)) & 1);
    }
    if sum >= HIDDEN << 1 {
        sum >>= 1;
        exp += 1;
    }
    signed_result(sign, exp, sum)
}

/// 異符号の和。`large` の絶対値は `small` 以上であること。
fn subtract_magnitudes(sign: u64, large: u64, small: u64) -> Outcome {
    let mut exp = exponent(large);
    let shift = exp - exponent(small);
    if shift > 53 {
        return signed_result(sign, exp, significand(large));
    }
    // 保護ビットを 1 つ付けて引く。小さい側がさらに落とす桁は四捨五入する。
    let small = significand(small) << 1;
    let aligned = match shift {
        0 | 1 => small >> shift,
        _ => (small >> shift) + ((small >> (shift - 1)) & 1),
    };
    let difference = (significand(large) << 1) - aligned;
    if difference == 0 {
        return (0, Z);
    }
    if difference >= HIDDEN << 1 {
        return signed_result(sign, exp, difference >> 1);
    }
    let up = difference.leading_zeros() as i32 - 11;
    exp -= up + 1;
    if exp <= 0 {
        return (sign, C);
    }
    signed_result(sign, exp, difference << up)
}

/// 正規化数どうしの `left + right`。`right` の符号は呼び出し側が決める。
fn add_finite(left: u64, right: u64) -> Outcome {
    let (large, small) = if right & !SIGN > left & !SIGN {
        (right, left)
    } else {
        (left, right)
    };
    if negative(left) == negative(right) {
        add_magnitudes(large & SIGN, large, small)
    } else {
        subtract_magnitudes(large & SIGN, large, small)
    }
}

fn dadd(left: u64, right: u64) -> Outcome {
    if exponent(left) == 0 {
        return (right, zero_operand_flags(right, negative(left)));
    }
    if exponent(left) == SPECIAL {
        if low_word_nan(left) || exponent(right) != SPECIAL {
            return propagate(left);
        }
        if !low_word_nan(right) && negative(left) != negative(right) {
            return INVALID;
        }
        return propagate(right);
    }
    if exponent(right) == 0 {
        return (left, n_flag(left));
    }
    if exponent(right) == SPECIAL {
        return propagate(right);
    }
    add_finite(left, right)
}

fn dsub(left: u64, right: u64) -> Outcome {
    if exponent(right) == 0 {
        return (left, zero_operand_flags(left, negative(right)));
    }
    if exponent(left) == SPECIAL && (low_word_nan(left) || exponent(right) != SPECIAL) {
        return propagate(left);
    }
    if exponent(right) == SPECIAL {
        // 非数の符号は反転しない。無限大は反転する。
        if low_word_nan(right) {
            return propagate(right);
        }
        if exponent(left) == SPECIAL && negative(left) == negative(right) {
            return INVALID;
        }
        return propagate(right ^ SIGN);
    }
    let negated = right ^ SIGN;
    if exponent(left) == 0 {
        return (negated, n_flag(negated));
    }
    add_finite(left, negated)
}

// ---- 乗算と除算 ----

/// 乗除算の有限の結果。CCR に符号は出ない。あふれは無限大、下ばけは正の 0。
fn scaled_result(sign: u64, mut exp: i32, mut sig: u64) -> Outcome {
    if sig >= HIDDEN << 1 {
        sig >>= 1;
        exp += 1;
    }
    if exp <= 0 {
        return (0, C);
    }
    if exp >= SPECIAL {
        return overflow(sign);
    }
    (pack(sign, exp, sig), 0)
}

/// `(value * digit) / 2^16`。16 ビット 1 桁ぶんの部分積で、端数は捨てる。
fn partial(value: u64, digit: u64) -> u64 {
    ((u128::from(value) * u128::from(digit)) >> 16) as u64
}

/// 仮数の積の `2^48` より上。下位の桁ほど、掛ける前に被乗数の下位を捨てる。
fn product_window(left: u64, right: u64) -> u64 {
    // 左辺の下位 32 ビットが 0 なら入れ替える。下位どうしの積を省ける。
    let (wide, by) = if left as u32 == 0 {
        (right, left)
    } else {
        (left, right)
    };
    let digit = |index: u32| (by >> (16 * index)) & 0xFFFF;
    let mut window = wide * digit(3) + partial(wide, digit(2));
    if by as u32 != 0 {
        // 捨てた端数の見込みとして 2 を足す。
        window += partial(wide >> 16, digit(1)) + partial(wide >> 32, digit(0)) + 2;
    }
    window
}

/// 下位 `bits` ビットを落とす最近接丸め。ちょうど半分は偶数へ。
fn round_to_even(value: u64, bits: u32) -> u64 {
    let half = 1 << (bits - 1);
    let rest = value & ((1 << bits) - 1);
    let kept = value >> bits;
    if rest > half || (rest == half && kept & 1 == 1) {
        kept + 1
    } else {
        kept
    }
}

fn dmul(left: u64, right: u64) -> Outcome {
    let sign = (left ^ right) & SIGN;
    if is_nan(left) {
        return (left, 0);
    }
    if is_nan(right) {
        return (right, 0);
    }
    let has_zero = exponent(left) == 0 || exponent(right) == 0;
    if is_infinite(left) || is_infinite(right) {
        return if has_zero {
            INVALID
        } else {
            (sign | INFINITY, 0)
        };
    }
    if has_zero {
        return (0, 0);
    }
    let window = product_window(significand(left), significand(right));
    let exp = exponent(left) + exponent(right) - BIAS;
    if window >> 57 != 0 {
        scaled_result(sign, exp + 1, round_to_even(window, 5))
    } else {
        scaled_result(sign, exp, round_to_even(window, 4))
    }
}

/// `dividend / divisor * 2^64` を 16 ビットずつ 4 桁立てる。
///
/// 各桁は除数の上位 16 ビットで見積もり、引きすぎたら 1 ずつ戻す。桁が進むほど
/// 除数を短くするので、商は厳密ではない。`divisor` は最上位ビットが 1 であること。
fn quotient(dividend: u64, divisor: u64) -> u64 {
    let top = divisor >> 48;
    if divisor == top << 48 {
        return ((u128::from(dividend) << 16) / u128::from(top)) as u64;
    }
    let mut rest = dividend as i64;
    let mut digits = 0;
    for step in 0..3 {
        let shorter = divisor >> (16 * step);
        let window = rest as u64 >> (32 - 16 * step);
        let mut digit = (window / top).min(0xFFFF);
        rest -= partial(shorter, digit) as i64;
        while rest < 0 {
            digit -= 1;
            rest += (shorter >> 16) as i64;
        }
        digits = (digits << 16) | digit;
    }
    // 最後の桁だけは、桁を送る前の余りと比べて 1 戻すかを決める。
    let mut digit = (((rest as u64 & 0xFFFF) << 16) / top).min(0xFFFF);
    if digit * top > rest as u64 {
        digit -= 1;
    }
    (digits << 16) | digit
}

/// 下位 `bits` ビットを落とす最近接丸め。ちょうど半分は切り捨てる。
fn round_half_down(value: u64, bits: u32) -> u64 {
    let half = 1 << (bits - 1);
    let rest = value & ((1 << bits) - 1);
    (value >> bits) + u64::from(rest > half)
}

fn ddiv(left: u64, right: u64) -> Outcome {
    let sign = (left ^ right) & SIGN;
    if is_nan(left) {
        return (left, 0);
    }
    if is_nan(right) {
        return (right, 0);
    }
    let left_is_zero = left & !SIGN == 0;
    if is_infinite(left) {
        return if is_infinite(right) {
            INVALID
        } else {
            (sign | INFINITY, 0)
        };
    }
    if exponent(right) == 0 {
        if left_is_zero {
            return INVALID;
        }
        // 非正規化数を割るときは符号が落ちる。
        let sign = if exponent(left) == 0 { 0 } else { sign };
        return (sign | INFINITY, C | Z);
    }
    if is_infinite(right) || left_is_zero {
        return (0, 0);
    }
    let (sign, left_exp, dividend) = if exponent(left) == 0 {
        let fraction = left & FRACTION;
        let up = fraction.leading_zeros() as i32 - 11;
        (0, 1 - up, fraction << up)
    } else {
        (sign, exponent(left), significand(left))
    };
    let exp = left_exp - exponent(right) + BIAS;
    let quotient = quotient(dividend << 6, significand(right) << 11);
    if quotient >> 59 != 0 {
        scaled_result(sign, exp, round_half_down(quotient, 7))
    } else {
        scaled_result(sign, exp - 1, round_half_down(quotient, 6))
    }
}

/// 文字列の変換が使う四則。フラグは要らない。
pub(super) fn plus(left: u64, right: u64) -> u64 {
    dadd(left, right).0
}

pub(super) fn times(left: u64, right: u64) -> u64 {
    dmul(left, right).0
}

pub(super) fn less(left: u64, right: u64) -> u64 {
    dsub(left, right).0
}

/// CCR も要る呼出しが使う。
pub(super) fn add(left: u64, right: u64) -> (u64, u16) {
    dadd(left, right)
}

pub(super) fn subtract(left: u64, right: u64) -> (u64, u16) {
    dsub(left, right)
}

pub(super) fn multiply(left: u64, right: u64) -> (u64, u16) {
    dmul(left, right)
}

pub(super) fn over(left: u64, right: u64) -> u64 {
    ddiv(left, right).0
}

/// `$FE2B`–`$FE2E`。結果の上位、下位、CCR を返す。
pub(super) fn double_op(
    opcode: u16,
    left_hi: u32,
    left_lo: u32,
    right_hi: u32,
    right_lo: u32,
) -> (u32, u32, u16) {
    let join = |hi: u32, lo: u32| (u64::from(hi) << 32) | u64::from(lo);
    let left = join(left_hi, left_lo);
    let right = join(right_hi, right_lo);
    let (bits, ccr) = match opcode {
        0xFE2B => dadd(left, right),
        0xFE2C => dsub(left, right),
        0xFE2D => dmul(left, right),
        _ => ddiv(left, right),
    };
    ((bits >> 32) as u32, bits as u32, ccr)
}
