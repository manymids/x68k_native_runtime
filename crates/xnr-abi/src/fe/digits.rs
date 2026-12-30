//! 数を桁や書式で文字列にする呼出しと、8 進、2 進、`&H` の付く数の読み取り。
//!
//! 規則は FLOAT2.X の測定による（`reports/p7-calls.md`）。倍精度は初めに 14 桁に
//! 丸め、求められた桁数でもう一度丸める。15 桁目から先は 0 になる。

use xnr_cpu::M68kCpu;
use xnr_machine::RamBus;

use super::text::{read_double, write, Text, NOT_A_NUMBER, TOO_LARGE};
use super::{dtof, ftod, ltod, Z};

const SIGN: u64 = 1 << 63;
/// これより長い文字列は作らない。
const LONGEST: i32 = 0x4000;

/// 桁の並びと小数点の位置。0.1234 なら位置は 0。
pub(super) struct Digits {
    pub negative: bool,
    pub digits: Vec<u8>,
    pub point: i32,
    /// 数でなければ、0 を続けない。
    number: bool,
}

impl Digits {
    /// 14 桁に丸めた数。
    pub fn new(bits: u64) -> Self {
        let value = f64::from_bits(bits);
        let negative = bits & SIGN != 0;
        if !value.is_finite() {
            let name: &[u8] = if value.is_nan() { b"#NAN" } else { b"#INF" };
            return Self {
                negative,
                digits: name.to_vec(),
                point: 4,
                number: false,
            };
        }
        if value == 0.0 {
            return Self {
                negative,
                digits: b"0".to_vec(),
                point: 0,
                number: true,
            };
        }
        // FLOAT2.X と同じく、先に 10 の冪を掛けて 1 桁の数にし、倍精度に丸めてから
        // 14 桁に四捨五入する。15 桁目がちょうど半分に近い数は、この丸めで上下が決まる。
        let (_, exponent) = decimal(value.abs());
        let near = match format!("1e{}", -exponent).parse::<f64>() {
            Ok(power) if exponent != 0 && power.is_normal() => value.abs() * power,
            _ => value.abs(),
        };
        let scaled = if near == value.abs() { 0 } else { exponent };
        let (text, exponent) = decimal(near);
        let mut digits = Self {
            negative,
            digits: text,
            point: exponent + scaled + 1,
            number: true,
        };
        if digits.round(14) {
            digits.digits.truncate(14);
        }
        digits
    }

    pub fn is_zero(&self) -> bool {
        self.digits == b"0"
    }

    /// `count` 桁にする。桁が上がれば小数点の位置が進み、`true` を返す。
    fn round(&mut self, count: usize) -> bool {
        let up = self.digits.get(count).is_some_and(|digit| *digit >= b'5');
        self.digits.truncate(count);
        if self.number {
            self.digits.resize(count, b'0');
        }
        if !up {
            return false;
        }
        for digit in self.digits.iter_mut().rev() {
            *digit += 1;
            if *digit <= b'9' || *digit == b'#' + 1 {
                return false;
            }
            *digit = b'0';
        }
        self.digits.insert(0, b'1');
        self.point += 1;
        true
    }

    /// 小数点から後を `count` 桁にする。
    fn round_after_point(&mut self, count: i32) {
        match usize::try_from(self.point.saturating_add(count)) {
            Ok(count) => {
                self.round(count);
            }
            Err(_) => self.digits.clear(),
        }
    }
}

/// 正の数の 41 桁と、最初の桁の 10 の冪。
fn decimal(value: f64) -> (Vec<u8>, i32) {
    let text = format!("{value:.40e}");
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits = mantissa.bytes().filter(|byte| *byte != b'.').collect();
    (digits, exponent.parse().unwrap_or(0))
}

/// `_ECVT`。
fn by_count(bits: u64, count: usize) -> Digits {
    let mut digits = Digits::new(bits);
    if digits.round(count) {
        digits.digits.truncate(count);
    }
    digits
}

/// `_FCVT`。
fn by_places(bits: u64, places: i32) -> Digits {
    let mut digits = Digits::new(bits);
    digits.round_after_point(places);
    digits
}

fn exponent(value: i32) -> String {
    let sign = if value < 0 { '-' } else { '+' };
    format!("E{sign}{:03}", value.abs())
}

/// `_GCVT` の文字列と D0。D0 は小数点の前の桁数で、指数が付けば最後の文字が残る。
fn shortest(bits: u64, count: usize) -> (Vec<u8>, u32) {
    let mut digits = by_count(bits, count);
    let mut out = Vec::new();
    if digits.negative {
        out.push(b'-');
    }
    if Digits::new(bits).is_zero() {
        out.extend(b"0.");
        return (out, 0);
    }
    while digits.digits.last() == Some(&b'0') {
        digits.digits.pop();
    }
    let (point, length, count) = (digits.point, digits.digits.len() as i32, count as i32);
    let digits = digits.digits;
    if (1..=count).contains(&point) {
        let point = point as usize;
        out.extend(digits.iter().chain(b"0".iter().cycle()).take(point));
        if point < count as usize {
            out.push(b'.');
            out.extend(digits.iter().skip(point));
        }
    } else if point == 0 || (point < 0 && length - point <= count - 2) {
        out.extend(b"0.");
        out.extend(vec![b'0'; point.unsigned_abs() as usize]);
        out.extend(digits);
        return (out, 0);
    } else {
        out.push(digits.first().copied().unwrap_or(0));
        out.push(b'.');
        out.extend(digits.iter().skip(1));
        out.extend(exponent(point - 1).bytes());
        let last = out.last().copied().unwrap_or(0);
        return (out, last.into());
    }
    (out, point as u32)
}

/// `_USING` の書式の印。
mod style {
    pub const STARS: u32 = 1;
    pub const YEN: u32 = 2;
    pub const COMMAS: u32 = 4;
    pub const EXPONENT: u32 = 8;
    pub const SIGN_BEFORE: u32 = 0x10;
    pub const SIGN_AFTER: u32 = 0x20;
    pub const MINUS_AFTER: u32 = 0x40;
}

/// `_USING`。`wide` は小数点の前の桁数、`places` は後の桁数。文字列と D0 を返す。
/// D0 は、`wide` からはみ出した字数か、書いた指数である。
fn formatted(bits: u64, wide: i32, places: i32, how: u32) -> (Vec<u8>, u32) {
    let has = |mark: u32| how & mark != 0;
    let zero = bits == 0;
    let places = places.max(-1);
    let after = places.max(0);
    let sign_apart = has(style::SIGN_BEFORE | style::SIGN_AFTER | style::MINUS_AFTER);

    let scaled = has(style::EXPONENT) && !zero;
    let (digits, shown, power) = if scaled {
        let whole = (wide - i32::from(!sign_apart)).max(0);
        let digits = by_count(bits, (whole + after) as usize);
        let power = digits.point - whole;
        (digits, whole, power)
    } else {
        let digits = by_places(bits, after);
        let shown = digits.point;
        (digits, shown, 0)
    };

    // 小数点の前。
    let split = (shown.max(0) as usize).min(digits.digits.len());
    let (before, rest) = digits.digits.split_at(split);
    let mut whole = before.to_vec();
    let own_sign = i32::from(digits.negative && !sign_apart);
    if whole.is_empty() && wide > own_sign {
        whole.push(b'0');
    }
    if has(style::COMMAS) && !scaled {
        for at in (1..whole.len())
            .rev()
            .filter(|at| (before.len() - at).is_multiple_of(3))
        {
            whole.insert(at, b',');
        }
    }
    let mut mark = Vec::new();
    if has(style::SIGN_BEFORE) {
        mark.push(if digits.negative { b'-' } else { b'+' });
    } else if digits.negative && !sign_apart {
        mark.push(b'-');
    }
    if has(style::YEN) && !scaled {
        mark.push(b'\\');
    }
    let room = wide + i32::from(has(style::SIGN_BEFORE));
    let taken = (mark.len() + whole.len()) as i32;
    let fill = if has(style::STARS) && !scaled {
        b'*'
    } else {
        b' '
    };

    let mut out = vec![fill; (room - taken).max(0) as usize];
    out.extend(mark);
    out.extend(whole);
    if places >= 0 {
        out.push(b'.');
        if digits.number {
            out.extend(vec![b'0'; (after - rest.len() as i32).max(0) as usize]);
        }
        out.extend(rest);
    }
    if has(style::EXPONENT) {
        out.extend(exponent(power).bytes());
    }
    if !has(style::SIGN_BEFORE) && sign_apart {
        let plus = if has(style::SIGN_AFTER) { b'+' } else { b' ' };
        out.push(if digits.negative { b'-' } else { plus });
    }
    let left = if scaled { power } else { (taken - room).max(0) };
    (out, left as u32)
}

/// 2 の `shift` 乗を底とする数。空白も符号も読まない。
fn read_power(text: &mut Text, shift: u32) -> Option<(u32, u16)> {
    let digit = |byte: u8| char::from(byte).to_digit(1 << shift);
    let first = text.look()?;
    if digit(first).is_none() {
        return Some((first.into(), NOT_A_NUMBER));
    }
    let mut value = 0u32;
    loop {
        let byte = text.look()?;
        let Some(digit) = digit(byte) else {
            return Some((value, 0));
        };
        if value >> (32 - shift) != 0 {
            return Some((byte.into(), TOO_LARGE));
        }
        value = value << shift | digit;
        text.step();
    }
}

/// `_VAL` と `_FVAL` と `_STOF` の答え。
struct Value {
    bits: u64,
    ccr: u16,
    /// D2 と D3。整数でなければ 0 で、`&` の付く数とエラーでは変えない。
    whole: Option<(u32, u32)>,
    /// 読めなかった文字。
    refused: Option<u32>,
}

fn read_value(text: &mut Text, prefixes: bool) -> Option<Value> {
    if prefixes {
        text.skip_spaces()?;
        if text.look()? == b'&' {
            text.step();
            let kind = text.look()?;
            text.step();
            let (value, ccr) = match kind.to_ascii_uppercase() {
                b'H' => read_power(text, 4)?,
                b'O' => read_power(text, 3)?,
                b'B' => read_power(text, 1)?,
                _ => (kind.into(), NOT_A_NUMBER),
            };
            let (high, low, _) = ltod(value);
            return Some(Value {
                bits: u64::from(high) << 32 | u64::from(low),
                ccr,
                whole: None,
                refused: (ccr != 0).then_some(value),
            });
        }
    }
    Some(match read_double(text)? {
        Ok(number) => Value {
            bits: number.bits,
            ccr: 0,
            whole: Some(match number.integer {
                Some(value) => (0xFFFF, value as u32),
                None => (0, 0),
            }),
            refused: None,
        },
        Err((bits, ccr)) => Value {
            bits,
            ccr,
            whole: None,
            refused: None,
        },
    })
}

/// 単精度にする。読み取りの呼出しは、丸めずに下を捨てる。
fn cut_to_single(bits: u64) -> u32 {
    let near = dtof((bits >> 32) as u32, bits as u32).0;
    let (high, low, _) = ftod(near);
    let back = f64::from_bits(u64::from(high) << 32 | u64::from(low));
    let value = f64::from_bits(bits);
    if value.is_finite() && back.is_finite() && back.abs() > value.abs() {
        near - 1
    } else {
        near
    }
}

/// 番号がここのものでないか、文字列が読み書きできなければ `None`。
pub(super) fn call(cpu: &mut M68kCpu, bus: &mut RamBus, opcode: u16) -> Option<()> {
    let regs = cpu.regs();
    let d = regs.d;
    let is_single = opcode >= 0xFE50;
    let bits = if is_single {
        let (high, low, _) = ftod(d[0]);
        u64::from(high) << 32 | u64::from(low)
    } else {
        u64::from(d[0]) << 32 | u64::from(d[1])
    };
    let count = d[2] as i32;
    let ccr = match opcode {
        0xFE14 | 0xFE16 => {
            let mut text = Text { bus, at: regs.a[0] };
            let (d0, ccr) = read_power(&mut text, if opcode == 0xFE14 { 3 } else { 1 })?;
            cpu.set_a(0, text.at);
            cpu.set_d(0, d0);
            ccr
        }
        0xFE15 => {
            write(cpu, bus, format!("{:o}", d[0]).as_bytes())?;
            Z
        }
        0xFE17 => {
            write(cpu, bus, format!("{:b}", d[0]).as_bytes())?;
            Z
        }
        0xFE18 => {
            let wide = usize::try_from(d[1] as i8).unwrap_or(0);
            write(cpu, bus, format!("{:>wide$}", d[0] as i32).as_bytes())?;
            Z
        }
        0xFE20 | 0xFE50 | 0xFE52 => {
            let mut text = Text { bus, at: regs.a[0] };
            let value = read_value(&mut text, opcode != 0xFE52)?;
            cpu.set_a(0, text.at);
            let (high, low) = ((value.bits >> 32) as u32, value.bits as u32);
            if is_single {
                let narrow = match value.refused {
                    Some(byte) if value.ccr != TOO_LARGE => byte,
                    Some(_) => 0x7F80_0000,
                    None => cut_to_single(value.bits),
                };
                cpu.set_d(0, narrow);
            } else if let Some(byte) = value.refused {
                cpu.set_d(0, byte);
            } else {
                cpu.set_d(0, high);
                cpu.set_d(1, low);
            }
            if let Some((d2, d3)) = value.whole {
                cpu.set_d(2, d2);
                cpu.set_d(3, d3);
            }
            value.ccr
        }
        0xFE24 | 0xFE25 | 0xFE54 | 0xFE55 => {
            let digits = match opcode & 1 {
                0 if count <= LONGEST => by_count(bits, count.max(0) as usize),
                1 if count <= LONGEST => by_places(bits, count),
                _ => return None,
            };
            let start = regs.a[0];
            write(cpu, bus, &digits.digits)?;
            cpu.set_a(0, start);
            cpu.set_d(0, digits.point as u32);
            cpu.set_d(1, digits.negative.into());
            by_sign(digits.negative)
        }
        0xFE26 | 0xFE56 => {
            if count > LONGEST {
                return None;
            }
            let (text, left) = shortest(bits, count.max(0) as usize);
            write(cpu, bus, &text)?;
            cpu.set_d(0, left);
            Z
        }
        0xFE21 | 0xFE51 => {
            let (places, how) = (d[3] as i32, d[4]);
            if count > LONGEST || places > LONGEST {
                return None;
            }
            let start = regs.a[0];
            let (text, left) = formatted(bits, count.max(0), places, how);
            write(cpu, bus, &text)?;
            cpu.set_a(0, start);
            if is_single {
                // `_FUSING` は、負の指数の印だけを D0 に残す。
                cpu.set_d(0, if (left as i32) < 0 { u32::MAX } else { 0 });
                Z
            } else {
                cpu.set_d(0, left);
                cpu.set_d(1, (bits & SIGN != 0).into());
                by_sign(bits & SIGN != 0)
            }
        }
        0xFE53 => {
            // `_FTOS` は倍精度にしてから `_DTOS` と同じに書く。
            let (text, _) = super::text::written_double(bits);
            write(cpu, bus, &text)?;
            cpu.set_d(0, 0);
            cpu.set_d(2, 14);
            Z
        }
        _ => return None,
    };
    cpu.set_sr((regs.sr & 0xFF00) | ccr);
    Some(())
}

fn by_sign(negative: bool) -> u16 {
    if negative {
        0
    } else {
        Z
    }
}
