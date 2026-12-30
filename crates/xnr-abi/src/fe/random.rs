//! 乱数 `_SRAND` と `_RAND`。
//!
//! 55 個の表を使う減算式の乱数である。M0 の出力から式を求めた。
//! 種の下位 15 ビットだけが効き、戻り値は 0〜32767。

use xnr_machine::RamBus;
use xnr_types::GuestAddr;

/// 表の置き場。次に使う場所、使えることの印、55 個の値の順に並ぶ。
/// M0 のドライバーが持つ場所とは違う（`spec/layout/oswork.yaml`）。
const TABLE: u32 = 0x2800;
const MARK: u32 = TABLE + 2;
const VALUES: u32 = TABLE + 4;
const READY: u16 = 0x524E;

const LENGTH: u16 = 55;
const LIMIT: u16 = 0x7FFF;
/// 起動した直後の表の最初の値。
const AT_START: u16 = 626;

fn step(value: u16) -> u16 {
    (u32::from(value) * 15625 + 1) as u16 & LIMIT
}

fn fill(bus: &mut RamBus, first: u16) -> Option<()> {
    let mut value = first;
    for index in 0..u32::from(LENGTH) {
        bus.write_word(GuestAddr(VALUES + index * 2), value).ok()?;
        value = step(value);
    }
    bus.write_word(GuestAddr(TABLE), 0).ok()?;
    bus.write_word(GuestAddr(MARK), READY).ok()?;
    for _ in 0..LENGTH {
        next(bus)?;
    }
    Some(())
}

fn next(bus: &mut RamBus) -> Option<u16> {
    // 表はゲストの RAM にあり、書き換えられることがある。
    let index = bus.read_word(GuestAddr(TABLE)).ok()? % LENGTH;
    let at = |index: u16| GuestAddr(VALUES + u32::from(index) * 2);
    let other = bus.read_word(at((index + 31) % LENGTH)).ok()?;
    let value = bus.read_word(at(index)).ok()?.wrapping_sub(other) & LIMIT;
    bus.write_word(at(index), value).ok()?;
    bus.write_word(GuestAddr(TABLE), (index + 1) % LENGTH)
        .ok()?;
    Some(value)
}

pub fn seed(bus: &mut RamBus, seed: u32) -> Option<()> {
    fill(bus, step(seed as u16 & LIMIT))
}

pub fn random(bus: &mut RamBus) -> Option<u16> {
    if bus.read_word(GuestAddr(MARK)).ok()? != READY {
        fill(bus, AT_START)?;
    }
    next(bus)
}

/// `_RANDOMIZE` / `_RND` / `_FRND` state in guest RAM (`0x2880..0x288C`),
/// independent of `_SRAND` / `_RAND` at `0x2800..0x2872`.
const RND_MARK: u32 = 0x2880;
const RND_STATE: u32 = 0x2884;
const RND_READY: u32 = 0x524E_4432;
const RND_DEFAULT_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn read_u64(bus: &mut RamBus, at: u32) -> Option<u64> {
    let hi = bus.read_long(GuestAddr(at)).ok()?;
    let lo = bus.read_long(GuestAddr(at + 4)).ok()?;
    Some((u64::from(hi) << 32) | u64::from(lo))
}

fn write_u64(bus: &mut RamBus, at: u32, value: u64) -> Option<()> {
    bus.write_long(GuestAddr(at), (value >> 32) as u32).ok()?;
    bus.write_long(GuestAddr(at + 4), value as u32).ok()?;
    Some(())
}

/// Seed the floating-point PRNG (`$FE0C` `_RANDOMIZE`).
pub fn randomize(bus: &mut RamBus, seed: u32) -> Option<()> {
    let state = mix64(u64::from(seed) ^ RND_DEFAULT_SEED);
    let state = if state == 0 { RND_DEFAULT_SEED } else { state };
    bus.write_long(GuestAddr(RND_MARK), RND_READY).ok()?;
    write_u64(bus, RND_STATE, state)
}

/// Next IEEE 754 double in `[0.0, 1.0)` as `(hi, lo)` without host floats.
pub fn rnd_double(bus: &mut RamBus) -> Option<(u32, u32)> {
    let mut state = if bus.read_long(GuestAddr(RND_MARK)).ok()? == RND_READY {
        read_u64(bus, RND_STATE)?
    } else {
        bus.write_long(GuestAddr(RND_MARK), RND_READY).ok()?;
        RND_DEFAULT_SEED
    };
    if state == 0 {
        state = RND_DEFAULT_SEED;
    }
    state ^= state >> 12;
    state ^= state << 25;
    state ^= state >> 27;
    write_u64(bus, RND_STATE, state)?;
    let out = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
    let m = out >> 11; // 53-bit integer in [0, 2^53)
    let bits = if m == 0 {
        0u64
    } else {
        let lz = m.leading_zeros(); // 11..=63
        let exp = u64::from(1023 - (lz - 10));
        let frac = (m << (lz - 11)) & 0x000F_FFFF_FFFF_FFFF;
        (exp << 52) | frac
    };
    Some(((bits >> 32) as u32, bits as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn randomize_and_rnd_double_are_deterministic_and_in_unit_interval() {
        let mut bus = RamBus::xvi();
        // Independent from _SRAND/_RAND
        seed(&mut bus, 7).unwrap();
        let r_before = random(&mut bus).unwrap();

        randomize(&mut bus, 12345).unwrap();
        let mut seq1 = Vec::new();
        for _ in 0..16 {
            let (hi, lo) = rnd_double(&mut bus).unwrap();
            let v = f64::from_bits((u64::from(hi) << 32) | u64::from(lo));
            assert!((0.0..1.0).contains(&v), "out of range: {v}");
            seq1.push((hi, lo));
        }
        // Re-seeding with same seed reproduces the exact stream
        randomize(&mut bus, 12345).unwrap();
        let seq2: Vec<_> = (0..16).map(|_| rnd_double(&mut bus).unwrap()).collect();
        assert_eq!(seq1, seq2);

        // Different seed produces a different stream
        randomize(&mut bus, 54321).unwrap();
        let first_other = rnd_double(&mut bus).unwrap();
        assert_ne!(first_other, seq1[0]);

        // _SRAND/_RAND state was untouched
        seed(&mut bus, 7).unwrap();
        assert_eq!(random(&mut bus).unwrap(), r_before);
    }
}
