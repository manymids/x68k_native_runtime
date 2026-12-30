//! `_SIN` と `_COS`。
//!
//! 値は正しく丸めた正弦と余弦である。M0 の FLOAT2.X は途中の桁が少なく、下の桁が
//! 違うことがある（`reports/p5-dma-sound.md`）。ホストの数学関数は
//! 機種で結果が変わるので使わず、2 つの倍精度の和で計算する。

use super::pair::{add, multiply, negate, product, quotient, series, Pair};

/// これより大きい角は、整数の計算で縮める。小さい角は四分円の数が 32 ビットに収まり、
/// 4 つに分けた π/2 を引けば正しく縮む。
const LARGEST: f64 = 4_398_046_511_104.0;

const HALF_PI_NEAR: f64 = std::f64::consts::FRAC_PI_2;

/// π/2 を 33 ビットずつに分けたものと、その残り。
const HALF_PI: [f64; 4] = [
    f64::from_bits(0x3FF9_21FB_5440_0000),
    f64::from_bits(0x3DD0_B461_1A60_0000),
    f64::from_bits(0x3BA3_198A_2E00_0000),
    f64::from_bits(0x397B_839A_2520_49C1),
];

/// π/2 を 2 つの倍精度の和で表したもの。
const HALF_PI_PAIR: Pair = Pair(HALF_PI_NEAR, f64::from_bits(0x3C91_A626_3314_5C07));

/// 2/π の小数点から下の 1,280 ビット。
const TWO_OVER_PI: [u64; 20] = [
    0xA2F9_836E_4E44_1529,
    0xFC27_57D1_F534_DDC0,
    0xDB62_9599_3C43_9041,
    0xFE51_63AB_DEBB_C561,
    0xB724_6E3A_424D_D2E0,
    0x0649_2EEA_09D1_921C,
    0xFE1D_EB1C_B129_A73E,
    0xE882_35F5_2EBB_4484,
    0xE99C_7026_B45F_7E41,
    0x3991_D639_8353_39F4,
    0x9C84_5F8B_BDF9_283B,
    0x1FF8_97FF_DE05_980F,
    0xEF2F_118B_5A0A_6D1F,
    0x6D36_7ECF_27CB_09B7,
    0x4F46_3F66_9E5F_EA2D,
    0x7527_BAC7_EBE5_F17B,
    0x3D07_39F7_8A52_92EA,
    0x6BFB_5FB1_1F8D_5D08,
    0x5603_3046_FC7B_6BAB,
    0xF0CF_BC20_9AF4_361D,
];

/// 角を π/4 までに縮めたものと、四分円をいくつ過ぎたか。
fn reduce(x: f64) -> (Pair, i64) {
    if x.abs() > LARGEST {
        let (rest, turns) = reduce_large(x.to_bits());
        return if x < 0.0 {
            (negate(rest), -turns)
        } else {
            (rest, turns)
        };
    }
    let turns = (x / HALF_PI_NEAR).round();
    let rest = HALF_PI.iter().fold(Pair(x, 0.0), |rest, part| {
        add(rest, negate(product(turns, *part)))
    });
    (rest, turns as i64)
}

/// 大きな角の絶対値に 2/π を掛け、4 で割った余りの四分円の数と、残りの角にする。
///
/// 角は `whole × 2^up` なので、2/π のうち 4 の倍数にしかならない上の桁は要らない。
/// その下の 256 ビットだけを掛ける。
fn reduce_large(bits: u64) -> (Pair, i64) {
    let whole = bits & ((1 << 52) - 1) | 1 << 52;
    let up = (bits >> 52 & 0x7FF) as usize + 64 - 1075;
    // 点から上に `up` 桁動かしたとき、点の上に 2 ビット以上残る所から取る。先頭に 0 の
    // 64 ビットを足して数えるので、`up` は 64 だけ大きい。
    let first = up - 2;
    let bit = |at: usize| match at / 64 {
        0 => 0,
        word => TWO_OVER_PI.get(word - 1).copied().unwrap_or(0),
    };
    let word = |index: usize| {
        let at = first + index * 64;
        let (left, right) = (bit(at), bit(at + 64));
        if at.is_multiple_of(64) {
            left
        } else {
            left << (at % 64) | right >> (64 - at % 64)
        }
    };
    // 積の下の 256 ビット。上の 2 ビットが四分円の数、残りが小数になる。
    let mut product = [0u64; 4];
    let mut carry = 0u128;
    for index in (0..4).rev() {
        let part = u128::from(word(index)) * u128::from(whole) + carry;
        product[index] = part as u64;
        carry = part >> 64;
    }
    let mut turns = (product[0] >> 62) as i64;
    let mut parts: [u64; 4] = std::array::from_fn(|index| {
        product[index] << 2 | product.get(index + 1).map_or(0, |next| next >> 62)
    });
    // 半分を超えたら、次の四分円から引いた残りにする。
    let over = parts[0] >> 63 != 0;
    if over {
        turns += 1;
        let mut carry = true;
        for part in parts.iter_mut().rev() {
            (*part, carry) = (!*part).overflowing_add(u64::from(carry));
        }
    }
    // 32 ビットずつなら、どれも倍精度にそのまま入る。
    let mut fraction = Pair(0.0, 0.0);
    let mut scale = 1.0;
    for part in parts {
        for half in [part >> 32, part & 0xFFFF_FFFF] {
            scale /= 4_294_967_296.0;
            fraction = add(fraction, Pair(half as f64 * scale, 0.0));
        }
    }
    let rest = multiply(fraction, HALF_PI_PAIR);
    (if over { negate(rest) } else { rest }, turns)
}

/// 縮めた角の正弦と余弦。
fn both(rest: Pair) -> (Pair, Pair) {
    let square = multiply(rest, rest);
    (series(rest, square, 2), series(Pair(1.0, 0.0), square, 1))
}

/// `quarter` は余弦なら 1。
fn wave(x: f64, quarter: i64) -> f64 {
    let (rest, turns) = reduce(x);
    let (sine, cosine) = both(rest);
    let turns = turns + quarter;
    let value = if turns & 1 == 0 { sine.0 } else { cosine.0 };
    if turns & 2 == 0 {
        value
    } else {
        -value
    }
}

/// 有限の角の正弦。
pub fn sine(x: f64) -> f64 {
    if x.abs() < 1e-150 {
        return x;
    }
    wave(x, 0)
}

pub fn cosine(x: f64) -> f64 {
    wave(x, 1)
}

pub fn tangent(x: f64) -> f64 {
    if x.abs() < 1e-150 {
        return x;
    }
    let (rest, turns) = reduce(x);
    let (sine, cosine) = both(rest);
    if turns & 1 == 0 {
        quotient(sine, cosine).0
    } else {
        -quotient(cosine, sine).0
    }
}

#[cfg(test)]
mod tests {
    use super::{cosine, sine};

    fn call(x: u64, of_cosine: bool) -> u64 {
        let x = f64::from_bits(x);
        if of_cosine { cosine(x) } else { sine(x) }.to_bits()
    }

    #[test]
    fn well_known_angles() {
        let pi = std::f64::consts::PI;
        for (x, cosine, expected) in [
            (0.0, true, 1.0),
            (pi / 6.0, false, 0.5 - f64::EPSILON / 4.0),
            (pi / 2.0, false, 1.0),
            (pi / 2.0, true, 6.123_233_995_736_766e-17),
            (pi, false, 1.224_646_799_147_353_2e-16),
            (-pi, true, -1.0),
            (100_000.0, false, 0.035_748_797_972_016_51),
        ] {
            let got = f64::from_bits(call(f64::to_bits(x), cosine));
            assert_eq!(got, expected, "{x} {cosine}");
        }
    }

    /// 角と余弦かどうかと、90 桁で計算して丸めた値。前の 4 つは級数を短く、後の
    /// 2 つは π/2 を粗くすると、最後のビットが変わる。
    #[test]
    fn angles_that_need_every_digit() {
        for (x, cosine, expected) in [
            (0xBFE6_B310_5656_90E0, true, 0x3FE8_47EC_E4D0_224C),
            (0xC0DB_B1F7_675A_3700, true, 0xBFE8_4AE8_7FC9_8025),
            (0x410F_332E_4AE4_F040, true, 0xBFE7_0A7F_7C0F_A190),
            (0xC003_851D_2766_ECB8, true, 0xBFE8_7128_8912_3BA6),
            (0x4123_9AF6_D8BA_D3B1, false, 0x3EFA_0FBA_DC93_C876),
            (0x4121_B22D_3612_1001, false, 0xBEF7_85FA_BD9F_1340),
        ] {
            assert_eq!(call(x, cosine), expected, "{x:X} {cosine}");
        }
    }
}
