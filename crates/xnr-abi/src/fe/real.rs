//! 1 つの数を調べる、丸める、分ける呼出しと、数学の関数の入り口。
//!
//! 規則は FLOAT2.X の測定による（`reports/p7-calls.md`）。値はどれも FLOAT2.X と
//! 同じにしてある。違うのは、`curve` と `angle` の関数の下の桁だけである。
//! CCR は、C（エラー）を FLOAT2.X と同じにする。N と Z は、`_DTST`、`_DNEG`、`_DABS` と
//! その単精度版が同じで、ほかは答えの符号と 0 を表す。FLOAT2.X のそれらは途中の計算の
//! 残りで、意味が無い。

use super::{curve, double, dtof, fadd, fmul, ftod, C, N, V, X, Z};

const SIGN: u64 = 1 << 63;
const PI: u64 = 0x4009_21FB_5444_2D18;
const ONE: u64 = 0x3FF0_0000_0000_0000;
const NAN: u64 = !SIGN;
const EXPONENT: u64 = 0x7FF << 52;

const SINGLE_SIGN: u32 = 1 << 31;
const SINGLE_NAN: u32 = !SINGLE_SIGN;
const SINGLE_PI: u32 = 0x4049_0FDB;
const SINGLE_ONE: u32 = 0x3F80_0000;
const SINGLE_EXPONENT: u32 = 0xFF << 23;

/// 答えのビット列と CCR。`_DFREXP` では指数も。
struct Real {
    bits: u64,
    ccr: u16,
    exponent: Option<u32>,
}

struct Single {
    bits: u32,
    ccr: u16,
    exponent: Option<u32>,
}

fn real(bits: u64, ccr: u16) -> Real {
    Real {
        bits,
        ccr,
        exponent: None,
    }
}

fn single(bits: u32, ccr: u16) -> Single {
    Single {
        bits,
        ccr,
        exponent: None,
    }
}

/// 答えの符号と 0 から作る CCR。
fn seen(bits: u64) -> Real {
    let sign = if bits & SIGN != 0 { N } else { 0 };
    let zero = if bits & !SIGN == 0 { Z } else { 0 };
    real(bits, sign | zero)
}

fn seen_single(bits: u32) -> Single {
    let sign = if bits & SINGLE_SIGN != 0 { N } else { 0 };
    let zero = if bits & !SINGLE_SIGN == 0 { Z } else { 0 };
    single(bits, sign | zero)
}

fn refused() -> Real {
    real(NAN, C)
}

fn is_nan(bits: u64) -> bool {
    bits & !SIGN > EXPONENT
}

/// 符号を変えた後の CCR。元の数の符号で決まる。
fn by_sign(negative: bool, if_negative: u16, if_positive: u16) -> u16 {
    if negative {
        if_negative
    } else {
        if_positive
    }
}

/// 0 に向けて切り捨てる。非数と無限大はそのまま。0 の符号は消える。
fn cut(bits: u64) -> u64 {
    let value = f64::from_bits(bits);
    if !value.is_finite() {
        return bits;
    }
    let whole = value.trunc();
    if whole == 0.0 {
        0
    } else {
        whole.to_bits()
    }
}

fn fraction(bits: u64) -> u64 {
    let value = f64::from_bits(bits);
    let part = if value.is_finite() {
        value - value.trunc()
    } else {
        0.0
    };
    part.copysign(value).to_bits()
}

/// `_DLDEXP`。指数が 0〜0x7FF の外に出れば何もしない。
fn load_exponent(bits: u64, by: u32) -> Real {
    if bits & !SIGN == 0 {
        return real(0, Z);
    }
    let by = by as i32;
    let sum = ((bits >> 52) & 0x7FF) as i32 + by;
    if by.unsigned_abs() > 0x7FFF || !(0..=0x7FF).contains(&sum) {
        return real(bits, C);
    }
    seen((bits & !EXPONENT) | (sum as u64) << 52)
}

fn remainder(left: u64, right: u64) -> Real {
    let (a, b) = (f64::from_bits(left), f64::from_bits(right));
    if !a.is_finite() {
        return refused();
    }
    if a == 0.0 {
        return real(0, Z);
    }
    // 非正規化数は、どちらの側でも 0 とみなす。
    if left & EXPONENT == 0 {
        return real(0, 0);
    }
    if right & EXPONENT == 0 {
        return real(NAN, C | Z);
    }
    if !b.is_finite() {
        return seen(left);
    }
    seen((a % b).to_bits())
}

/// D0:D1 と D2:D3 を取る倍精度の呼出し。
fn double_call(opcode: u16, bits: u64, other: u64) -> Option<Real> {
    let negative = bits & SIGN != 0;
    let value = f64::from_bits(bits);
    // 0 かどうかを、上位の 32 ビットだけで決める番号がある。
    let high_is_zero = bits >> 32 == 0;
    Some(match opcode {
        0xFE28 => {
            let sign = if negative { N } else { 0 };
            real(bits, sign | if bits == 0 { Z } else { 0 })
        }
        0xFE2A if high_is_zero => real(bits, Z),
        0xFE2A => real(bits ^ SIGN, by_sign(negative, N, Z)),
        0xFE2F => remainder(bits, other),
        0xFE30 => real(bits & !SIGN, by_sign(negative, 0, Z)),
        0xFE31 => {
            let whole = cut(bits);
            let up = !negative && fraction(bits) != 0;
            seen(if up { double::plus(whole, ONE) } else { whole })
        }
        0xFE32 => seen(cut(bits)),
        0xFE33 => {
            // FLOAT2.X の `_DFLOOR` は、-0 を -1 にする。
            let whole = cut(bits);
            let down = negative && (bits == SIGN || fraction(bits) & !SIGN != 0);
            seen(if down {
                double::less(whole, ONE)
            } else {
                whole
            })
        }
        0xFE34 => seen(fraction(bits)),
        0xFE35 => seen(if bits & !SIGN == 0 {
            0
        } else {
            (bits & SIGN) | ONE
        }),
        0xFE3C => match value {
            _ if is_nan(bits) || negative && bits & EXPONENT == 0 => real(bits, 0),
            _ if negative => refused(),
            // `FLOAT2.X` は、ここから正規化数までは大きく違う値を返す。それには合わせない。
            _ if bits >> 48 == 0 => real(0, Z),
            _ => seen(value.sqrt().to_bits()),
        },
        0xFE3D => real(PI, 0),
        0xFE3E => outcome(double::multiply(bits, PI)),
        0xFE49 => {
            let exponent = ((bits >> 52) & 0x7FF) as u32;
            let zero = bits & !SIGN == 0;
            let mut answer = seen(if zero { 0 } else { (bits & !EXPONENT) | ONE });
            answer.exponent = Some(if zero { 0 } else { exponent.wrapping_sub(1023) });
            answer
        }
        0xFE4A => load_exponent(bits, (other >> 32) as u32),
        0xFE4B => outcome(double::add(bits, ONE)),
        0xFE4C => outcome(double::subtract(bits, ONE)),
        0xFE4D => match (bits >> 52) & 0x7FF {
            _ if high_is_zero => real(bits, Z),
            0..=1 => real(0, Z | C),
            0x7FF => real(bits, Z),
            _ => real(bits - (1 << 52), 0),
        },
        // 内部の形は IEEE と同じである。
        0xFE4E | 0xFE4F => real(bits, 0),
        0xFE36..=0xFE48 => {
            let (value, error) = curve::call(opcode, value, f64::from_bits(other))?;
            let mut answer = seen(value.to_bits());
            if opcode == 0xFE36 && answer.ccr & N != 0 {
                // `_SIN` tells the sign of -0, not that it is 0.
                answer.ccr = N;
            }
            match error {
                Some(curve::Error::Domain) => answer.ccr = C,
                Some(curve::Error::Overflow) => answer.ccr = C | V,
                Some(curve::Error::Pole) => answer.ccr = C | Z,
                None => {}
            }
            answer
        }
        _ => return None,
    })
}

fn outcome((bits, ccr): (u64, u16)) -> Real {
    real(bits, ccr & !X)
}

fn widen(bits: u32) -> u64 {
    let (high, low, _) = ftod(bits);
    u64::from(high) << 32 | u64::from(low)
}

fn narrow(bits: u64) -> u32 {
    dtof((bits >> 32) as u32, bits as u32).0
}

/// 単精度の平方根。FLOAT2.X は丸めずに下を捨てる。
fn cut_root(root: u64, of: u32) -> u32 {
    let near = narrow(root);
    let back = f64::from_bits(widen(near));
    // 24 ビットの数の 2 乗は、倍精度で誤差なく表せる。
    if back.is_finite() && back * back > f64::from_bits(widen(of)) {
        near - 1
    } else {
        near
    }
}

/// 単精度の `_FLDEXP`。
fn load_single_exponent(bits: u32, by: u32) -> Single {
    if bits & !SINGLE_SIGN == 0 {
        return single(0, Z);
    }
    let by = by as i32;
    let sum = ((bits >> 23) & 0xFF) as i32 + by;
    if by.unsigned_abs() > 0x7FFF || !(0..=0xFF).contains(&sum) {
        return single(bits, C);
    }
    seen_single((bits & !SINGLE_EXPONENT) | (sum as u32) << 23)
}

/// D0 と D1 を取る単精度の呼出し。倍精度の番号に 0x30 を足した番号である。
fn single_call(opcode: u16, bits: u32, other: u32) -> Option<Single> {
    let negative = bits & SINGLE_SIGN != 0;
    let exponent = (bits >> 23) & 0xFF;
    let (zero, special) = (bits & !SINGLE_SIGN == 0, exponent == 0xFF);
    let not_a_number = special && bits & 0x7F_FFFF != 0;
    let joined = |(bits, ccr): (u32, u16)| single(bits, ccr & !X);
    Some(match opcode {
        0xFE58 => single(
            bits,
            by_sign(negative && !zero, N, 0) | if zero { Z } else { 0 },
        ),
        0xFE5A if bits == 0 => single(0, Z),
        0xFE5A => single(bits ^ SINGLE_SIGN, by_sign(negative, N, Z)),
        0xFE60 => single(bits & !SINGLE_SIGN, by_sign(negative, 0, Z)),
        0xFE65 => seen_single(if zero {
            0
        } else {
            (bits & SINGLE_SIGN) | SINGLE_ONE
        }),
        0xFE6D => single(SINGLE_PI, 0),
        0xFE6E => joined(fmul(bits, SINGLE_PI)),
        0xFE79 => {
            let mut answer = seen_single(if zero {
                0
            } else {
                (bits & !SINGLE_EXPONENT) | SINGLE_ONE
            });
            answer.exponent = Some(if zero { 0 } else { exponent.wrapping_sub(127) });
            answer
        }
        0xFE7A => load_single_exponent(bits, other),
        0xFE7B => joined(fadd(bits, SINGLE_ONE, false)),
        0xFE7C => joined(fadd(bits, SINGLE_ONE, true)),
        0xFE7D => match exponent {
            _ if bits == 0 => single(0, Z),
            0..=1 => single(0, Z | C),
            0xFF => single(bits, if not_a_number { 0 } else { Z }),
            _ => single(bits - (1 << 23), 0),
        },
        0xFE7E | 0xFE7F => single(bits, 0),
        0xFE64 if special => seen_single(bits & SINGLE_SIGN),
        0xFE64 if exponent == 0 && !zero => single(bits, 0),
        0xFE5F..=0xFE78 => {
            if not_a_number {
                return Some(single(SINGLE_NAN, 0));
            }
            let (left, right) = (widen(bits), widen(other));
            if opcode == 0xFE5F && zero {
                return Some(single(0, Z));
            }
            if matches!(opcode, 0xFE5F | 0xFE6F) && f64::from_bits(right).is_nan() {
                return Some(single(SINGLE_NAN, 0));
            }
            let answer = double_call(opcode - 0x30, left, right)?;
            let bits = match opcode {
                _ if answer.ccr & (C | Z) == C | Z => SINGLE_NAN,
                // 単精度で -0 を返すのは `_FFRAC` だけである。
                _ if answer.bits & !SIGN == 0 && opcode != 0xFE64 => 0,
                0xFE6C => cut_root(answer.bits, bits),
                _ => narrow(answer.bits),
            };
            let mut result = seen_single(bits);
            result.ccr |= answer.ccr & (C | V);
            let made_infinite = bits & !SINGLE_SIGN == SINGLE_EXPONENT;
            if made_infinite && f64::from_bits(answer.bits).is_finite() {
                result.ccr |= C | V;
            }
            result
        }
        _ => return None,
    })
}

/// 番号と D0〜D3 から、変わるレジスターの組 (D0, D1, D2) と CCR。
pub(super) fn call(
    opcode: u16,
    [d0, d1, d2, d3]: [u32; 4],
) -> Option<(u32, Option<u32>, Option<u32>, u16)> {
    if (0xFE50..0xFE80).contains(&opcode) {
        let answer = single_call(opcode, d0, d1)?;
        return Some((answer.bits, answer.exponent, None, answer.ccr));
    }
    let join = |high, low| u64::from(high) << 32 | u64::from(low);
    let answer = double_call(opcode, join(d0, d1), join(d2, d3))?;
    let (high, low) = ((answer.bits >> 32) as u32, answer.bits as u32);
    Some((high, Some(low), answer.exponent, answer.ccr))
}

#[cfg(test)]
mod tests {
    use crate::fe::call_fe;
    use xnr_cpu::M68kCpu;
    use xnr_machine::RamBus;
    use xnr_types::{AddressMask, GuestAddr};

    const TEXT: u32 = 0x3000;
    const STACK: u32 = 0x4000;

    fn bytes(word: &str) -> Vec<u8> {
        // "-" is no text.
        (0..word.len() / 2 * 2)
            .step_by(2)
            .map(|at| u8::from_str_radix(&word[at..at + 2], 16).unwrap())
            .collect()
    }

    /// What FLOAT2.X on M0's CPU answered: the number, D0 to D4 and the text it was
    /// given, then the registers, V and C, and the text it left. From `$FEE0` on
    /// the first four are the stack, and D0 and D1 come after them.
    #[test]
    fn answers_are_those_of_the_driver() {
        for row in include_str!("real.txt").lines() {
            let words: Vec<&str> = row.split(' ').collect();
            let number = |at: usize| u32::from_str_radix(words[at], 16).unwrap();
            let opcode = number(0) as u16;
            let on_stack = opcode >= 0xFEE0;
            let mut cpu = M68kCpu::new();
            let mut bus = RamBus::new(0x1_0000, AddressMask::MC68000);
            cpu.set_sr(0x2000);
            cpu.set_a(7, STACK);
            for (at, byte) in (TEXT..).zip(bytes(words[6])) {
                bus.write_byte(GuestAddr(at), byte).unwrap();
            }
            cpu.set_a(0, TEXT);
            for register in 0..5 {
                if on_stack && register < 4 {
                    let at = STACK + register * 4;
                    bus.write_long(GuestAddr(at), number(1 + register as usize))
                        .unwrap();
                } else {
                    cpu.set_d(register as usize, number(1 + register as usize));
                }
            }
            if on_stack {
                cpu.set_d(0, 0x1111_1111);
                cpu.set_d(1, 0x2222_2222);
            }
            assert!(call_fe(&mut cpu, &mut bus, opcode), "{row}");

            let regs = cpu.regs();
            let mut got: Vec<u32> = Vec::new();
            if on_stack {
                for index in 0..4 {
                    got.push(bus.read_long(GuestAddr(STACK + index * 4)).unwrap());
                }
                got.extend(&regs.d[..2]);
            } else {
                got.extend(&regs.d[..5]);
                got.push(regs.a[0] - TEXT);
            }
            got.push(u32::from(regs.sr) & 3);
            let expected: Vec<u32> = (7..14).map(number).collect();
            assert_eq!(got, expected, "{row}");
            for (at, byte) in (TEXT..).zip(bytes(words[14]).iter().chain([&0])) {
                assert_eq!(bus.read_byte(GuestAddr(at)).unwrap(), *byte, "{row}");
            }
        }
    }

    /// More digits than a guest has room for are refused, not made.
    #[test]
    fn too_many_digits_are_refused() {
        for opcode in [
            0xFE21, 0xFE24, 0xFE25, 0xFE26, 0xFE51, 0xFE54, 0xFE55, 0xFE56,
        ] {
            let mut cpu = M68kCpu::new();
            let mut bus = RamBus::new(0x1_0000, AddressMask::MC68000);
            cpu.set_sr(0x2000);
            cpu.set_a(0, TEXT);
            cpu.set_d(0, 0x3FF8_0000);
            for register in 1..4 {
                cpu.set_d(register, 0x4001);
            }
            assert!(!call_fe(&mut cpu, &mut bus, opcode), "{opcode:X}");
        }
    }

    /// The list that is shown to users is the list that is answered.
    #[test]
    fn the_list_of_numbers_is_what_is_answered() {
        for low in 0..=0xFF {
            let opcode = 0xFE00 | low;
            let mut cpu = M68kCpu::new();
            let mut bus = RamBus::new(0x1_0000, AddressMask::MC68000);
            cpu.set_sr(0x2000);
            cpu.set_a(7, STACK);
            cpu.set_a(0, TEXT);
            assert_eq!(
                call_fe(&mut cpu, &mut bus, opcode),
                crate::fe_call(opcode),
                "${opcode:04X}"
            );
        }
    }
}
