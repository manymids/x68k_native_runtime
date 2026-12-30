//! 指数、対数、三角、双曲線の関数。
//!
//! 値は正しく丸めたものに合わせる。FLOAT2.X は途中の桁が少なく、下の桁が違う
//! （`reports/p7-calls.md`）。定義域の外と無限大で返る値は FLOAT2.X と同じにする。

use super::angle;
use super::pair::{add, divide, multiply, negate, product, quotient, root, series, sum, Pair};

const ONE: Pair = Pair(1.0, 0.0);
const LN_2: Pair = constant(0x3FE6_2E42_FEFA_39EF, 0x3C7A_BC9E_3B39_803F);
const LN_10: Pair = constant(0x4002_6BB1_BBB5_5516, 0xBCAF_48AD_494E_A3E9);
const HALF_PI: Pair = constant(0x3FF9_21FB_5444_2D18, 0x3C91_A626_3314_5C07);

const fn constant(high: u64, low: u64) -> Pair {
    Pair(f64::from_bits(high), f64::from_bits(low))
}

/// 答えとエラー。
type Answer = (f64, Option<Error>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// 定義域の外と、小さすぎる答え。
    Domain,
    /// 大きすぎる答え。
    Overflow,
    /// 無限大になる所。単精度の呼出しは、この無限大を非数にする。
    Pole,
}

/// 不正な引数の答え。
const INVALID: Answer = (f64::from_bits(0x7FFF_FFFF_FFFF_FFFF), Some(Error::Domain));

fn just(value: f64) -> Answer {
    (value, None)
}

/// 計算した値。無限大になっていれば大きすぎたのである。
fn reached(value: f64) -> Answer {
    (value, value.is_infinite().then_some(Error::Overflow))
}

/// 級数 x + x³/3 + x⁵/5 + …。`turn` が -1 なら符号が変わる。
fn odd_series(x: Pair, turn: f64) -> Pair {
    let square = multiply(x, x);
    let (mut power, mut total) = (x, x);
    for step in (3..80).step_by(2) {
        power = multiply(power, square);
        power = Pair(power.0 * turn, power.1 * turn);
        let term = divide(power, f64::from(step));
        total = add(total, term);
        if term.0.abs() < total.0.abs() * 1e-33 {
            break;
        }
    }
    total
}

/// 2 の `power` 乗を掛ける。どちらの数も正規化数で済む範囲で使う。
fn doubled(x: Pair, power: i32) -> Pair {
    let scale = f64::from_bits(((1023 + i64::from(power)) as u64) << 52);
    Pair(x.0 * scale, x.1 * scale)
}

/// e の x 乗を、1 に近い数と 2 の何乗かで返す。
fn exponential(x: Pair) -> (Pair, i32) {
    let turns = (x.0 / LN_2.0).round();
    let rest = add(x, negate(multiply(LN_2, Pair(turns, 0.0))));
    // 小さくしてから級数を使い、2 乗で戻す。
    let small = doubled(rest, -4);
    let (mut term, mut total) = (ONE, ONE);
    for step in 1..22 {
        term = divide(multiply(term, small), f64::from(step));
        total = add(total, term);
    }
    for _ in 0..4 {
        total = multiply(total, total);
    }
    (total, turns as i32)
}

/// `(値, 2 の何乗)` を倍精度にする。大きすぎれば無限大、小さすぎれば 0。
fn joined((value, power): (Pair, i32)) -> f64 {
    let bits = value.0.to_bits();
    let exponent = ((bits >> 52) & 0x7FF) as i32 + power;
    match exponent {
        0x7FF.. => f64::INFINITY.copysign(value.0),
        1..0x7FF => f64::from_bits((bits & !(0x7FF << 52)) | (exponent as u64) << 52),
        _ => 0.0,
    }
}

/// 正の数の自然対数を、2 の何乗かと残りの対数に分ける。
fn logarithm(x: Pair) -> (f64, Pair) {
    let bits = x.0.to_bits();
    let mut power = ((bits >> 52) & 0x7FF) as i32 - 1023;
    if f64::from_bits((bits & !(0x7FF << 52)) | 1023 << 52) > std::f64::consts::SQRT_2 {
        power += 1;
    }
    // 2 の 1024 乗の逆数は正規化数でないので、2 回に分ける。
    let part = doubled(doubled(x, -(power / 2)), -(power - power / 2));
    let ratio = quotient(add(part, Pair(-1.0, 0.0)), add(part, ONE));
    (f64::from(power), doubled(odd_series(ratio, 1.0), 1))
}

fn natural(x: Pair) -> Pair {
    let (power, rest) = logarithm(x);
    add(multiply(LN_2, Pair(power, 0.0)), rest)
}

/// 対数の共通の形。`base` は底の自然対数。
fn log(x: f64, base: Option<Pair>) -> Answer {
    if x.is_nan() {
        return just(x);
    }
    if x.abs() < f64::MIN_POSITIVE {
        return (f64::NEG_INFINITY, Some(Error::Domain));
    }
    if x < 0.0 {
        return INVALID;
    }
    if x.is_infinite() {
        return just(x);
    }
    let (power, rest) = logarithm(Pair(x, 0.0));
    just(match base {
        Some(base) if base.0 == LN_2.0 => add(Pair(power, 0.0), quotient(rest, base)).0,
        Some(base) => quotient(natural(Pair(x, 0.0)), base).0,
        None => natural(Pair(x, 0.0)).0,
    })
}

fn exp(x: f64) -> Answer {
    if x.is_nan() {
        return just(x);
    }
    if x == f64::INFINITY {
        return just(x);
    }
    if x > 710.0 {
        return reached(f64::INFINITY);
    }
    if x < -746.0 {
        return just(0.0);
    }
    reached(joined(exponential(Pair(x, 0.0))))
}

fn power(x: f64, y: f64) -> Answer {
    if x.is_nan() || y.is_nan() {
        return just(if x.is_nan() { x } else { y });
    }
    if y == 0.0 || y.is_subnormal() {
        return just(1.0);
    }
    let nothing = x == 0.0 || x.is_subnormal();
    if y.is_infinite() && (nothing || (x < 0.0 && y < 0.0)) {
        return INVALID;
    }
    if x.abs() < f64::MIN_POSITIVE {
        return just(0.0);
    }
    if y.is_infinite() {
        return just(if y < 0.0 { 0.0 } else { y.copysign(x) });
    }
    let odd = if x < 0.0 {
        if y != y.trunc() || y.abs() >= 65_536.0 {
            return INVALID;
        }
        y as i64 & 1 != 0
    } else {
        false
    };
    if x.is_infinite() {
        let sign = if odd { -1.0 } else { 1.0 };
        return just(if y > 0.0 { sign * f64::INFINITY } else { 0.0 });
    }
    let scaled = multiply(natural(Pair(x.abs(), 0.0)), Pair(y, 0.0));
    if scaled.0 > 710.0 {
        return reached(f64::INFINITY);
    }
    let value = if scaled.0 < -746.0 {
        0.0
    } else {
        joined(exponential(scaled))
    };
    if value == 0.0 {
        // FLOAT2.X は、掛け算を繰り返して求める整数の乗数の時だけエラーにする。
        let repeated = y == y.trunc() && y.abs() < 65_536.0;
        return (0.0, repeated.then_some(Error::Domain));
    }
    if value.is_infinite() {
        return reached(value);
    }
    just(if odd { -value } else { value })
}

/// 双曲線の正弦と余弦。大きさは 710 まで。
fn hyperbolic(x: f64) -> (Pair, Pair) {
    let (up, power) = exponential(Pair(x.abs(), 0.0));
    // 途中であふれないように、初めから半分にする。
    let up = doubled(doubled(up, power / 2), power - power / 2 - 1);
    // 大きければ逆数は桁の外で、割り算の途中があふれる。
    let down = if x.abs() > 40.0 {
        Pair(0.0, 0.0)
    } else {
        quotient(Pair(0.25, 0.0), up)
    };
    let cosh = add(up, down);
    let sinh = if x.abs() < 0.3 {
        let square = product(x, x);
        series(Pair(x.abs(), 0.0), Pair(-square.0, -square.1), 2)
    } else {
        add(up, negate(down))
    };
    (sinh, cosh)
}

fn sinh(x: f64) -> Answer {
    match x {
        _ if x.is_nan() => INVALID,
        _ if x == f64::INFINITY => just(x),
        // FLOAT2.X は負であふれても正の無限大を返す。
        _ if x < -710.4 => (f64::INFINITY, Some(Error::Pole)),
        _ if x > 710.4 => reached(f64::INFINITY),
        _ if x.abs() < 1e-150 => just(if x.abs() < 1e-155 { 0.0 } else { x }),
        _ => {
            let value = hyperbolic(x).0 .0;
            reached(value.copysign(x))
        }
    }
}

fn cosh(x: f64) -> Answer {
    if x.is_nan() || x == f64::INFINITY {
        return just(f64::INFINITY);
    }
    if x < -710.4 {
        return (f64::INFINITY, Some(Error::Pole));
    }
    if x > 710.4 {
        return reached(f64::INFINITY);
    }
    reached(hyperbolic(x).1 .0)
}

fn tanh(x: f64) -> f64 {
    if x.is_nan() {
        return 1.0;
    }
    if x.abs() > 40.0 {
        return 1.0f64.copysign(x);
    }
    if x.abs() < 1e-150 {
        return if x.abs() < 1e-155 { 0.0 } else { x };
    }
    let (sinh, cosh) = hyperbolic(x);
    quotient(sinh, cosh).0.copysign(x)
}

fn atanh(x: f64) -> Answer {
    match x.abs() {
        _ if x == 1.0 => (x / 0.0, Some(Error::Pole)),
        _ if x == -1.0 => (x / 0.0, Some(Error::Domain)),
        size if size < 1e-150 => just(if size < 1e-155 { 0.0 } else { x }),
        size if size < 0.15 => just(odd_series(Pair(x, 0.0), 1.0).0),
        size if size < 1.0 => {
            let ratio = quotient(sum(1.0, size), sum(1.0, -size));
            just(natural(ratio).0.copysign(x) / 2.0)
        }
        _ => INVALID,
    }
}

/// 正の数の逆正接。
fn arc(x: Pair) -> Pair {
    if x.0 > 1.0 {
        return add(HALF_PI, negate(arc(quotient(ONE, x))));
    }
    // 角を 3 回半分にする。
    let mut small = x;
    for _ in 0..3 {
        let slope = root(add(ONE, multiply(small, small)));
        small = quotient(small, add(ONE, slope));
    }
    doubled(odd_series(small, -1.0), 3)
}

fn atan(x: f64) -> f64 {
    match x.abs() {
        _ if x.is_nan() => x,
        size if size < f64::MIN_POSITIVE => 0.0,
        size if size < 1e-100 => x,
        size if size > 1e100 => HALF_PI.0.copysign(x),
        size => arc(Pair(size, 0.0)).0.copysign(x),
    }
}

fn asin(x: f64) -> Answer {
    match x.abs() {
        _ if x.is_nan() => just(x),
        1.0 => just(HALF_PI.0.copysign(x)),
        size if size > 1.0 => INVALID,
        size if size < f64::MIN_POSITIVE => just(0.0),
        size if size < 1e-100 => just(x),
        size => {
            let other = root(multiply(sum(1.0, size), sum(1.0, -size)));
            just(arc(quotient(Pair(size, 0.0), other)).0.copysign(x))
        }
    }
}

fn acos(x: f64) -> Answer {
    if x.is_nan() {
        return just(f64::NEG_INFINITY);
    }
    if x.abs() > 1.0 {
        return INVALID;
    }
    if x == -1.0 {
        return just(2.0 * HALF_PI.0);
    }
    let ratio = quotient(sum(1.0, -x), sum(1.0, x));
    just(2.0 * arc(root(ratio)).0)
}

/// 0xFE36 から 0xFE48 の、1 つの引数の関数と `_POWER`。番号は倍精度のもの。
pub fn call(opcode: u16, x: f64, y: f64) -> Option<Answer> {
    Some(match opcode {
        0xFE36..=0xFE38 if x.is_infinite() => INVALID,
        0xFE36..=0xFE38 if x.is_nan() => just(x),
        0xFE36 => just(angle::sine(x)),
        0xFE37 => just(angle::cosine(x)),
        0xFE38 if x.abs() < f64::MIN_POSITIVE => just(0.0),
        0xFE38 => just(angle::tangent(x)),
        0xFE39 => just(atan(x)),
        0xFE3A => log(x, None),
        0xFE3B => exp(x),
        0xFE3F => power(x, y),
        0xFE41 => sinh(x),
        0xFE42 => cosh(x),
        0xFE43 => just(tanh(x)),
        0xFE44 => atanh(x),
        0xFE45 => asin(x),
        0xFE46 => acos(x),
        0xFE47 => log(x, Some(LN_10)),
        0xFE48 => log(x, Some(LN_2)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::call;

    /// 番号、引数、80 桁で計算して丸めた値。
    #[test]
    fn values_worked_out_with_eighty_digits() {
        for row in include_str!("curve.txt").lines() {
            let mut parts = row
                .split(' ')
                .map(|word| u64::from_str_radix(word, 16).unwrap());
            let mut next = || parts.next().unwrap();
            let (opcode, x, y, expected) = (next() as u16, next(), next(), next());
            let (got, _) = call(opcode, f64::from_bits(x), f64::from_bits(y)).unwrap();
            assert_eq!(got.to_bits(), expected, "{row}");
        }
    }
}
