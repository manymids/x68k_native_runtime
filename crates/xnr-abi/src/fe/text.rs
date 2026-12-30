//! 数と文字列の変換 `$FE10`–`$FE13`、`$FE22`、`$FE23`。
//!
//! 規則は M0 の測定（`tests/guest/screen/text.c`、`reports/p4-s2.md`）による。
//! 文字列を倍精度にするときは、FLOAT と同じ四則で 10 倍と 1/10 を繰り返す。
//! 倍精度を文字列にするときは、正確な値を 14 桁に丸める。

use xnr_cpu::M68kCpu;
use xnr_machine::RamBus;
use xnr_types::GuestAddr;

use super::{double, C, N, V, Z};

/// 数でない文字に当たった。
pub(super) const NOT_A_NUMBER: u16 = N | C;
pub(super) const TOO_LARGE: u16 = C | V;
const TOO_SMALL: u16 = C;

const TEN: u64 = 0x4024_0000_0000_0000;
const INFINITY: u64 = 0x7FF0_0000_0000_0000;
const NAN: u64 = 0x7FFF_FFFF_FFFF_FFFF;
const SIGN: u64 = 1 << 63;

/// 仮数として数える桁。残りは位だけを数える。
const DIGITS: u32 = 18;
/// 指数がこの値に達した後の数字は読まずに終わる。
const EXPONENT_END: i32 = 1000;

/// ゲストの文字列と、読んでいる場所。
pub(super) struct Text<'a> {
    pub bus: &'a mut RamBus,
    pub at: u32,
}

impl Text<'_> {
    /// 今の文字。読めない番地なら `None`。
    pub fn look(&mut self) -> Option<u8> {
        self.bus.read_byte(GuestAddr(self.at)).ok()
    }

    pub fn step(&mut self) {
        self.at = self.at.wrapping_add(1);
    }

    pub fn skip_spaces(&mut self) -> Option<()> {
        while matches!(self.look()?, b' ' | b'\t') {
            self.step();
        }
        Some(())
    }

    /// 符号があれば読み、負かどうかを返す。
    fn sign(&mut self) -> Option<bool> {
        let byte = self.look()?;
        if matches!(byte, b'+' | b'-') {
            self.step();
        }
        Some(byte == b'-')
    }
}

/// `_STOL`: D0 と CCR。
fn read_decimal(text: &mut Text) -> Option<(u32, u16)> {
    text.skip_spaces()?;
    let negative = text.sign()?;
    let first = text.look()?;
    if !first.is_ascii_digit() {
        return Some((u32::from(first), NOT_A_NUMBER));
    }
    let mut value = 0u32;
    loop {
        let byte = text.look()?;
        if !byte.is_ascii_digit() {
            break;
        }
        let digit = u32::from(byte - b'0');
        match value.checked_mul(10).and_then(|v| v.checked_add(digit)) {
            Some(next) => value = next,
            None => return Some((digit, TOO_LARGE)),
        }
        text.step();
    }
    if value > 0x7FFF_FFFF + u32::from(negative) {
        return Some((0, TOO_LARGE));
    }
    let value = if negative {
        value.wrapping_neg()
    } else {
        value
    };
    Some((value, 0))
}

/// `_STOH`: 空白も符号も読まない。
fn read_hexadecimal(text: &mut Text) -> Option<(u32, u16)> {
    let first = text.look()?;
    if !first.is_ascii_hexdigit() {
        return Some((u32::from(first), NOT_A_NUMBER));
    }
    let mut value = 0u32;
    loop {
        let byte = text.look()?;
        let Some(digit) = char::from(byte).to_digit(16) else {
            return Some((value, 0));
        };
        if value >> 28 != 0 {
            return Some((u32::from(byte), TOO_LARGE));
        }
        value = value << 4 | digit;
        text.step();
    }
}

/// `_STOD` の結果。整数なら `integer` にその値がある。
pub(super) struct Number {
    pub bits: u64,
    pub integer: Option<i32>,
}

/// `Err` は D0:D1 と CCR。
pub(super) type Reading = Result<Number, (u64, u16)>;

pub(super) fn read_double(text: &mut Text) -> Option<Reading> {
    text.skip_spaces()?;
    let negative = text.sign()?;
    let refused = Some(Err((0, NOT_A_NUMBER)));
    if text.look()? == b'#' {
        let start = text.at;
        let mut name = [0; 4];
        for byte in &mut name {
            *byte = text.look()?;
            text.step();
        }
        let bits = match &name {
            b"#INF" => INFINITY,
            b"#NAN" => NAN,
            _ => {
                text.at = start;
                return refused;
            }
        };
        return Some(Ok(Number {
            bits,
            integer: None,
        }));
    }

    let mut value = 0u64;
    let mut whole = 0u64;
    let mut scale = 0i32;
    let (mut digits, mut any, mut point) = (0, false, false);
    loop {
        let byte = text.look()?;
        match byte {
            b'0'..=b'9' => {
                any = true;
                let digit = byte - b'0';
                whole = whole.saturating_mul(10).saturating_add(digit.into());
                if digits < DIGITS {
                    value = double::plus(double::times(value, TEN), small(digit));
                    digits += u32::from(value != 0);
                } else {
                    scale = scale.saturating_add(1);
                }
                if point {
                    scale = scale.saturating_sub(1);
                }
            }
            b'.' if point => return refused,
            b'.' => point = true,
            _ => break,
        }
        text.step();
    }
    if !any {
        return refused;
    }
    let mut exponent = 0i32;
    let powered = matches!(text.look()?, b'e' | b'E');
    if powered {
        text.step();
        let down = text.sign()?;
        if !text.look()?.is_ascii_digit() {
            return refused;
        }
        while let byte @ b'0'..=b'9' = text.look()? {
            exponent = exponent * 10 + i32::from(byte - b'0');
            if exponent >= EXPONENT_END {
                return Some(Err(if down {
                    (0, TOO_SMALL)
                } else {
                    (signed(INFINITY, negative), TOO_LARGE)
                }));
            }
            text.step();
        }
        if down {
            exponent = -exponent;
        }
    }
    let bits = match scaled(value, scale.saturating_add(exponent)) {
        0 if value != 0 => return Some(Err((0, TOO_SMALL))),
        INFINITY => return Some(Err((signed(INFINITY, negative), TOO_LARGE))),
        0 => 0,
        bits => signed(bits, negative),
    };
    let integer = i64::try_from(whole)
        .ok()
        .map(|whole| if negative { -whole } else { whole })
        .and_then(|whole| i32::try_from(whole).ok())
        .filter(|_| !point && !powered);
    Some(Ok(Number { bits, integer }))
}

fn signed(bits: u64, negative: bool) -> u64 {
    if negative {
        bits | SIGN
    } else {
        bits
    }
}

/// 0 から 9 の倍精度。
fn small(digit: u8) -> u64 {
    f64::from(digit).to_bits()
}

/// 10 の `power` 乗を掛ける。0 か無限大になれば、それ以上は変わらない。
fn scaled(mut value: u64, power: i32) -> u64 {
    for _ in 0..power.unsigned_abs() {
        if value == 0 || value == INFINITY {
            break;
        }
        value = if power > 0 {
            double::times(value, TEN)
        } else {
            double::over(value, TEN)
        };
    }
    value
}

/// `_DTOS` の文字列と、D0 に残る値。
pub(super) fn written_double(bits: u64) -> (Vec<u8>, u32) {
    let value = f64::from_bits(bits);
    let sign = if bits & SIGN != 0 { "-" } else { "" };
    if !value.is_finite() {
        let name = if value.is_nan() { "#NAN" } else { "#INF" };
        return (format!("{sign}{name}").into_bytes(), 0);
    }
    let all = super::digits::Digits::new(bits);
    let exponent = if all.is_zero() { 0 } else { all.point - 1 };
    let digits: String = all.digits.iter().map(|digit| char::from(*digit)).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let count = digits.len() as i32;

    let body = if (0..14).contains(&exponent) {
        let point = exponent as usize + 1;
        if digits.len() > point {
            format!("{}.{}", &digits[..point], &digits[point..])
        } else {
            format!("{digits:0<point$}")
        }
    } else if exponent == -1 || (exponent < 0 && count - exponent <= 13) {
        format!("0.{}{digits}", "0".repeat(-exponent as usize - 1))
    } else {
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() { "" } else { "." };
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{first}{point}{rest}E{sign}{:03}", exponent.abs())
    };
    // FLOAT は小数点の次の文字を D0 に残す。
    let left = match body.split_once('.') {
        Some((_, rest)) => rest.bytes().next(),
        None => body.bytes().find(|byte| *byte == b'E'),
    };
    (
        format!("{sign}{body}").into_bytes(),
        left.unwrap_or(0).into(),
    )
}

/// 文字列と、終わりの 0 を A0 に書く。A0 は 0 を指して終わる。
pub(super) fn write(cpu: &mut M68kCpu, bus: &mut RamBus, text: &[u8]) -> Option<()> {
    let start = cpu.regs().a[0];
    for (offset, byte) in (0..).zip(text.iter().chain([&0])) {
        bus.write_byte(GuestAddr(start.wrapping_add(offset)), *byte)
            .ok()?;
    }
    cpu.set_a(0, start.wrapping_add(text.len() as u32));
    Some(())
}

/// 番号がここのものでないか、文字列が読み書きできなければ `None`。
pub(super) fn call(cpu: &mut M68kCpu, bus: &mut RamBus, opcode: u16) -> Option<()> {
    let regs = cpu.regs();
    let mut text = Text { bus, at: regs.a[0] };
    let bits = u64::from(regs.d[0]) << 32 | u64::from(regs.d[1]);
    let ccr = match opcode {
        0xFE10 | 0xFE12 => {
            let (d0, ccr) = if opcode == 0xFE10 {
                read_decimal(&mut text)?
            } else {
                read_hexadecimal(&mut text)?
            };
            cpu.set_a(0, text.at);
            cpu.set_d(0, d0);
            ccr
        }
        0xFE22 => {
            let reading = read_double(&mut text)?;
            cpu.set_a(0, text.at);
            let (bits, ccr) = match reading {
                Ok(number) => {
                    let flag = if number.integer.is_some() { 0xFFFF } else { 0 };
                    cpu.set_d(2, flag);
                    cpu.set_d(3, number.integer.unwrap_or(0) as u32);
                    (number.bits, 0)
                }
                Err(refused) => refused,
            };
            cpu.set_d(0, (bits >> 32) as u32);
            cpu.set_d(1, bits as u32);
            ccr
        }
        0xFE11 => {
            write(cpu, bus, (regs.d[0] as i32).to_string().as_bytes())?;
            Z
        }
        0xFE13 => {
            write(cpu, bus, format!("{:X}", regs.d[0]).as_bytes())?;
            Z
        }
        0xFE23 => {
            let (text, d0) = written_double(bits);
            write(cpu, bus, &text)?;
            cpu.set_d(0, d0);
            cpu.set_d(2, 14);
            Z
        }
        _ => return None,
    };
    cpu.set_sr((regs.sr & 0xFF00) | ccr);
    Some(())
}
