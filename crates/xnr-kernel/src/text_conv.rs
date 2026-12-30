//! IOCS character code conversion calls (`$A0` `_SFTJIS`, `$A1` `_JISSFT`,
//! `$A2` `_AKCONV`, `$A3` `_RMACNV`, `$A4` `_DAKJOB`, `$A5` `_HANJOB`),
//! verified against M0 (IPLROM 1.1).

use xnr_machine::RamBus;
use xnr_types::GuestAddr;

const SFTJIS_BAD: u32 = 0xFFFF_2228;
const JISSFT_BAD: u32 = 0xFFFF_81A6;

/// ASCII `0x20..=0x7E` to full-width Shift-JIS (95 entries).
const ASCII_WIDE: [u16; 95] = [
    0x8140, 0x8149, 0x8168, 0x8194, 0x8190, 0x8193, 0x8195, 0x8166, 0x8169, 0x816A, 0x8196, 0x817B,
    0x8143, 0x817C, 0x8144, 0x815E, 0x824F, 0x8250, 0x8251, 0x8252, 0x8253, 0x8254, 0x8255, 0x8256,
    0x8257, 0x8258, 0x8146, 0x8147, 0x8183, 0x8181, 0x8184, 0x8148, 0x8197, 0x8260, 0x8261, 0x8262,
    0x8263, 0x8264, 0x8265, 0x8266, 0x8267, 0x8268, 0x8269, 0x826A, 0x826B, 0x826C, 0x826D, 0x826E,
    0x826F, 0x8270, 0x8271, 0x8272, 0x8273, 0x8274, 0x8275, 0x8276, 0x8277, 0x8278, 0x8279, 0x816D,
    0x818F, 0x816E, 0x814F, 0x8151, 0x814D, 0x8281, 0x8282, 0x8283, 0x8284, 0x8285, 0x8286, 0x8287,
    0x8288, 0x8289, 0x828A, 0x828B, 0x828C, 0x828D, 0x828E, 0x828F, 0x8290, 0x8291, 0x8292, 0x8293,
    0x8294, 0x8295, 0x8296, 0x8297, 0x8298, 0x8299, 0x829A, 0x816F, 0x8162, 0x8170, 0x8160,
];

/// Half-width kana `0xA0..=0xDF` to full-width Hiragana (mode 0).
const KANA_HIRA: [u16; 64] = [
    0x8140, 0x8142, 0x8175, 0x8176, 0x8141, 0x8145, 0x82F0, 0x829F, 0x82A1, 0x82A3, 0x82A5, 0x82A7,
    0x82E1, 0x82E3, 0x82E5, 0x82C1, 0x815B, 0x82A0, 0x82A2, 0x82A4, 0x82A6, 0x82A8, 0x82A9, 0x82AB,
    0x82AD, 0x82AF, 0x82B1, 0x82B3, 0x82B5, 0x82B7, 0x82B9, 0x82BB, 0x82BD, 0x82BF, 0x82C2, 0x82C4,
    0x82C6, 0x82C8, 0x82C9, 0x82CA, 0x82CB, 0x82CC, 0x82CD, 0x82D0, 0x82D3, 0x82D6, 0x82D9, 0x82DC,
    0x82DD, 0x82DE, 0x82DF, 0x82E0, 0x82E2, 0x82E4, 0x82E6, 0x82E7, 0x82E8, 0x82E9, 0x82EA, 0x82EB,
    0x82ED, 0x82F1, 0x814A, 0x814B,
];

/// Half-width kana `0xA0..=0xDF` to full-width Katakana (mode != 0).
const KANA_KATA: [u16; 64] = [
    0x8140, 0x8142, 0x8175, 0x8176, 0x8141, 0x8145, 0x8392, 0x8340, 0x8342, 0x8344, 0x8346, 0x8348,
    0x8383, 0x8385, 0x8387, 0x8362, 0x815B, 0x8341, 0x8343, 0x8345, 0x8347, 0x8349, 0x834A, 0x834C,
    0x834E, 0x8350, 0x8352, 0x8354, 0x8356, 0x8358, 0x835A, 0x835C, 0x835E, 0x8360, 0x8363, 0x8365,
    0x8367, 0x8369, 0x836A, 0x836B, 0x836C, 0x836D, 0x836E, 0x8371, 0x8374, 0x8377, 0x837A, 0x837D,
    0x837E, 0x8380, 0x8381, 0x8382, 0x8384, 0x8386, 0x8388, 0x8389, 0x838A, 0x838B, 0x838C, 0x838D,
    0x838F, 0x8393, 0x814A, 0x814B,
];

/// IOCS `$A0` `_SFTJIS`: Shift-JIS 16-bit code to JIS.
pub fn sftjis(d1: u32) -> u32 {
    let hi = ((d1 >> 8) & 0xFF) as u8;
    let lo = (d1 & 0xFF) as u8;
    let base = match hi {
        0x81..=0x9F => hi - 0x81,
        0xE0..=0xEF => hi - 0xC1,
        _ => return SFTJIS_BAD,
    };
    let (jis_hi, jis_lo) = match lo {
        0x40..=0x7E => (base * 2 + 0x21, lo - 0x1F),
        0x80..=0x9E => (base * 2 + 0x21, lo - 0x20),
        0x9F..=0xFC => (base * 2 + 0x22, lo - 0x7E),
        _ => return SFTJIS_BAD,
    };
    (u32::from(jis_hi) << 8) | u32::from(jis_lo)
}

/// IOCS `$A1` `_JISSFT`: JIS 16-bit code to Shift-JIS.
pub fn jissft(d1: u32) -> u32 {
    let hi = ((d1 >> 8) & 0xFF) as u8;
    let lo = (d1 & 0xFF) as u8;
    if !(0x21..=0x7E).contains(&hi) || !(0x21..=0x7E).contains(&lo) {
        return JISSFT_BAD;
    }
    let half = (hi - 0x21) >> 1;
    let sjis_hi = if half < 0x1F {
        half + 0x81
    } else {
        half + 0xC1
    };
    let sjis_lo = if (hi & 1) != 0 {
        if lo < 0x60 {
            lo + 0x1F
        } else {
            lo + 0x20
        }
    } else {
        lo + 0x7E
    };
    (u32::from(sjis_hi) << 8) | u32::from(sjis_lo)
}

/// IOCS `$A2` `_AKCONV`: ANK byte (low 8 bits of D1) to full-width Shift-JIS.
/// Upper word of D1 == 0 selects Hiragana, non-zero selects Katakana.
pub fn akconv(d1: u32) -> u32 {
    let ch = (d1 & 0xFF) as u8;
    let kata = (d1 >> 16) != 0;
    match ch {
        0x00..=0x1F => 0x8140,
        0x20..=0x7E => u32::from(ASCII_WIDE[usize::from(ch - 0x20)]),
        0xA0..=0xDF => {
            let table = if kata { &KANA_KATA } else { &KANA_HIRA };
            u32::from(table[usize::from(ch - 0xA0)])
        }
        _ => JISSFT_BAD,
    }
}

/// Voiced (dakuten) conversion of a full-width Shift-JIS character.
fn apply_dakuten(code: u16) -> Option<u16> {
    match code {
        // Hiragana か..と (unvoiced) and は..ほ
        0x82A9 | 0x82AB | 0x82AD | 0x82AF | 0x82B1 | 0x82B3 | 0x82B5 | 0x82B7 | 0x82B9 | 0x82BB
        | 0x82BD | 0x82BF | 0x82C2 | 0x82C4 | 0x82C6 | 0x82CD | 0x82D0 | 0x82D3 | 0x82D6
        | 0x82D9 => Some(code + 1),
        // Katakana ウ -> ヴ
        0x8345 => Some(0x8394),
        // Katakana カ..ト (unvoiced) and ハ..ホ
        0x834A | 0x834C | 0x834E | 0x8350 | 0x8352 | 0x8354 | 0x8356 | 0x8358 | 0x835A | 0x835C
        | 0x835E | 0x8360 | 0x8363 | 0x8365 | 0x8367 | 0x836E | 0x8371 | 0x8374 | 0x8377
        | 0x837A => Some(code + 1),
        _ => None,
    }
}

/// Semi-voiced (handakuten) conversion of a full-width Shift-JIS character.
fn apply_handakuten(code: u16) -> Option<u16> {
    match code {
        0x82CD | 0x82D0 | 0x82D3 | 0x82D6 | 0x82D9 | 0x836E | 0x8371 | 0x8374 | 0x8377 | 0x837A => {
            Some(code + 2)
        }
        _ => None,
    }
}

fn rma_punct(ch: u8) -> u8 {
    match ch {
        b',' => 0xA4,
        b'-' => 0xB0,
        b'.' => 0xA1,
        b'/' => 0xA5,
        b'@' => 0xDE,
        b'[' => 0xA2,
        b']' => 0xA3,
        b'`' => 0xDF,
        _ => ch,
    }
}

fn vowel_index(ch: u8) -> Option<usize> {
    match ch.to_ascii_uppercase() {
        b'A' => Some(0),
        b'I' => Some(1),
        b'U' => Some(2),
        b'E' => Some(3),
        b'O' => Some(4),
        _ => None,
    }
}

fn rma_two(c1: u8, ch: u8) -> Option<&'static [u8]> {
    let v = vowel_index(ch)?;
    let lower = ch.is_ascii_lowercase();
    let table: &[&[u8]; 5] = match c1 {
        b'B' => &[
            &[0xCA, 0xDE],
            &[0xCB, 0xDE],
            &[0xCC, 0xDE],
            &[0xCD, 0xDE],
            &[0xCE, 0xDE],
        ],
        b'C' => &[&[0xB6], &[0xBC], &[0xB8], &[0xBE], &[0xBA]],
        b'D' => &[
            &[0xC0, 0xDE],
            &[0xC1, 0xDE],
            &[0xC2, 0xDE],
            &[0xC3, 0xDE],
            &[0xC4, 0xDE],
        ],
        b'F' => &[
            &[0xCC, 0xA7],
            &[0xCC, 0xA8],
            &[0xCC],
            &[0xCC, 0xAA],
            &[0xCC, 0xAB],
        ],
        b'G' => &[
            &[0xB6, 0xDE],
            &[0xB7, 0xDE],
            &[0xB8, 0xDE],
            &[0xB9, 0xDE],
            &[0xBA, 0xDE],
        ],
        b'H' => &[&[0xCA], &[0xCB], &[0xCC], &[0xCD], &[0xCE]],
        b'J' => &[
            &[0xBC, 0xDE, 0xAC],
            &[0xBC, 0xDE],
            &[0xBC, 0xDE, 0xAD],
            &[0xBC, 0xDE, 0xAA],
            &[0xBC, 0xDE, 0xAE],
        ],
        b'K' => &[&[0xB6], &[0xB7], &[0xB8], &[0xB9], &[0xBA]],
        b'L' | b'R' => &[&[0xD7], &[0xD8], &[0xD9], &[0xDA], &[0xDB]],
        b'M' => &[&[0xCF], &[0xD0], &[0xD1], &[0xD2], &[0xD3]],
        b'N' => &[&[0xC5], &[0xC6], &[0xC7], &[0xC8], &[0xC9]],
        b'P' => &[
            &[0xCA, 0xDF],
            &[0xCB, 0xDF],
            &[0xCC, 0xDF],
            &[0xCD, 0xDF],
            &[0xCE, 0xDF],
        ],
        b'Q' => &[
            &[0xB8, 0xA7],
            &[0xB8, 0xA8],
            &[0xB8],
            &[0xB8, 0xAA],
            &[0xB8, 0xAB],
        ],
        b'S' => &[&[0xBB], &[0xBC], &[0xBD], &[0xBE], &[0xBF]],
        b'T' => {
            if v == 2 && lower {
                return Some(&[0xAF]);
            }
            &[&[0xC0], &[0xC1], &[0xC2], &[0xC3], &[0xC4]]
        }
        b'V' => &[
            &[0xB3, 0xDE, 0xA7],
            &[0xB3, 0xDE, 0xA8],
            &[0xB3, 0xDE],
            &[0xB3, 0xDE, 0xAA],
            &[0xB3, 0xDE, 0xAB],
        ],
        b'W' => &[&[0xDC], &[0xB3, 0xA8], &[0xB3], &[0xB3, 0xAA], &[0xA6]],
        b'Y' => {
            if lower {
                &[&[0xAC], &[0xA8], &[0xAD], &[0xAA], &[0xAE]]
            } else {
                &[&[0xD4], &[0xA8], &[0xD5], &[0xAA], &[0xD6]]
            }
        }
        b'Z' => &[
            &[0xBB, 0xDE],
            &[0xBC, 0xDE],
            &[0xBD, 0xDE],
            &[0xBE, 0xDE],
            &[0xBF, 0xDE],
        ],
        _ => return None,
    };
    Some(table[v])
}

fn rma_is_two_prefix(c1: u8, c2: u8) -> bool {
    matches!(
        (c1, c2),
        (b'B', b'W' | b'Y')
            | (b'C', b'H' | b'Y')
            | (b'D', b'H' | b'W' | b'Y')
            | (b'F', b'Y')
            | (b'G', b'W' | b'Y')
            | (b'H', b'W' | b'Y')
            | (b'J', b'Y')
            | (b'K', b'W' | b'Y')
            | (b'L', b'Y')
            | (b'M', b'Y')
            | (b'N', b'Y')
            | (b'P', b'W' | b'Y')
            | (b'R', b'Y')
            | (b'S', b'H' | b'W' | b'Y')
            | (b'T', b'H' | b'S' | b'W' | b'Y')
            | (b'Z', b'W' | b'Y')
    )
}

fn rma_three(c1: u8, c2: u8, ch: u8) -> Option<&'static [u8]> {
    let v = vowel_index(ch)?;
    let lower = ch.is_ascii_lowercase();
    let table: &[&[u8]; 5] = match (c1, c2) {
        (b'B', b'W') => &[
            &[0xCC, 0xDE, 0xA7],
            &[0xCC, 0xDE, 0xA8],
            &[0xCC, 0xDE, 0xA9],
            &[0xCC, 0xDE, 0xAA],
            &[0xCC, 0xDE, 0xAB],
        ],
        (b'B', b'Y') => &[
            &[0xCB, 0xDE, 0xAC],
            &[0xCB, 0xDE, 0xA8],
            &[0xCB, 0xDE, 0xAD],
            &[0xCB, 0xDE, 0xAA],
            &[0xCB, 0xDE, 0xAE],
        ],
        (b'C', b'H') => &[
            &[0xC1, 0xAC],
            &[0xC1],
            &[0xC1, 0xAD],
            &[0xC1, 0xAA],
            &[0xC1, 0xAE],
        ],
        (b'C', b'Y') | (b'T', b'Y') => &[
            &[0xC1, 0xAC],
            &[0xC1, 0xA8],
            &[0xC1, 0xAD],
            &[0xC1, 0xAA],
            &[0xC1, 0xAE],
        ],
        (b'D', b'H') => &[
            &[0xC3, 0xDE, 0xAC],
            &[0xC3, 0xDE, 0xA8],
            &[0xC3, 0xDE, 0xAD],
            &[0xC3, 0xDE, 0xAA],
            &[0xC3, 0xDE, 0xAE],
        ],
        (b'D', b'W') => &[
            &[0xC2, 0xDE, 0xA7],
            &[0xC2, 0xDE, 0xA8],
            &[0xC2, 0xDE, 0xA9],
            &[0xC2, 0xDE, 0xAA],
            &[0xC2, 0xDE, 0xAB],
        ],
        (b'D', b'Y') => &[
            &[0xC1, 0xDE, 0xAC],
            &[0xC1, 0xDE, 0xA8],
            &[0xC1, 0xDE, 0xAD],
            &[0xC1, 0xDE, 0xAA],
            &[0xC1, 0xDE, 0xAE],
        ],
        (b'F', b'Y') => &[
            &[0xCC, 0xAC],
            &[0xCC, 0xA8],
            &[0xCC, 0xAD],
            &[0xCC, 0xAA],
            &[0xCC, 0xAE],
        ],
        (b'G', b'W') => &[
            &[0xB8, 0xDE, 0xA7],
            &[0xB8, 0xDE, 0xA8],
            &[0xB8, 0xDE, 0xA9],
            &[0xB8, 0xDE, 0xAA],
            &[0xB8, 0xDE, 0xAB],
        ],
        (b'G', b'Y') => &[
            &[0xB7, 0xDE, 0xAC],
            &[0xB7, 0xDE, 0xA8],
            &[0xB7, 0xDE, 0xAD],
            &[0xB7, 0xDE, 0xAA],
            &[0xB7, 0xDE, 0xAE],
        ],
        (b'H', b'W') => &[
            &[0xCC, 0xA7],
            &[0xCC, 0xA8],
            &[0xCC, 0xA9],
            &[0xCC, 0xAA],
            &[0xCC, 0xAB],
        ],
        (b'H', b'Y') => &[
            &[0xCB, 0xAC],
            &[0xCB, 0xA8],
            &[0xCB, 0xAD],
            &[0xCB, 0xAA],
            &[0xCB, 0xAE],
        ],
        (b'J', b'Y') | (b'Z', b'Y') => &[
            &[0xBC, 0xDE, 0xAC],
            &[0xBC, 0xDE, 0xA8],
            &[0xBC, 0xDE, 0xAD],
            &[0xBC, 0xDE, 0xAA],
            &[0xBC, 0xDE, 0xAE],
        ],
        (b'K', b'W') => &[
            &[0xB8, 0xA7],
            &[0xB8, 0xA8],
            &[0xB8, 0xA9],
            &[0xB8, 0xAA],
            &[0xB8, 0xAB],
        ],
        (b'K', b'Y') => &[
            &[0xB7, 0xAC],
            &[0xB7, 0xA8],
            &[0xB7, 0xAD],
            &[0xB7, 0xAA],
            &[0xB7, 0xAE],
        ],
        (b'L', b'Y') | (b'R', b'Y') => &[
            &[0xD8, 0xAC],
            &[0xD8, 0xA8],
            &[0xD8, 0xAD],
            &[0xD8, 0xAA],
            &[0xD8, 0xAE],
        ],
        (b'M', b'Y') => &[
            &[0xD0, 0xAC],
            &[0xD0, 0xA8],
            &[0xD0, 0xAD],
            &[0xD0, 0xAA],
            &[0xD0, 0xAE],
        ],
        (b'N', b'Y') => &[
            &[0xC6, 0xAC],
            &[0xC6, 0xA8],
            &[0xC6, 0xAD],
            &[0xC6, 0xAA],
            &[0xC6, 0xAE],
        ],
        (b'P', b'W') => &[
            &[0xCC, 0xDF, 0xA7],
            &[0xCC, 0xDF, 0xA8],
            &[0xCC, 0xDF, 0xA9],
            &[0xCC, 0xDF, 0xAA],
            &[0xCC, 0xDF, 0xAB],
        ],
        (b'P', b'Y') => &[
            &[0xCB, 0xDF, 0xAC],
            &[0xCB, 0xDF, 0xA8],
            &[0xCB, 0xDF, 0xAD],
            &[0xCB, 0xDF, 0xAA],
            &[0xCB, 0xDF, 0xAE],
        ],
        (b'S', b'H') => &[
            &[0xBC, 0xAC],
            &[0xBC],
            &[0xBC, 0xAD],
            &[0xBC, 0xAA],
            &[0xBC, 0xAE],
        ],
        (b'S', b'W') => &[
            &[0xBD, 0xA7],
            &[0xBD, 0xA8],
            &[0xBD, 0xA9],
            &[0xBD, 0xAA],
            &[0xBD, 0xAB],
        ],
        (b'S', b'Y') => &[
            &[0xBC, 0xAC],
            &[0xBC, 0xA8],
            &[0xBC, 0xAD],
            &[0xBC, 0xAA],
            &[0xBC, 0xAE],
        ],
        (b'T', b'H') => &[
            &[0xC3, 0xAC],
            &[0xC3, 0xA8],
            &[0xC3, 0xAD],
            &[0xC3, 0xAA],
            &[0xC3, 0xAE],
        ],
        (b'T', b'S') => {
            if v == 2 && lower {
                return Some(&[0xAF]);
            }
            &[
                &[0xC2, 0xA7],
                &[0xC2, 0xA8],
                &[0xC2],
                &[0xC2, 0xAA],
                &[0xC2, 0xAB],
            ]
        }
        (b'T', b'W') => &[
            &[0xC2, 0xA7],
            &[0xC2, 0xA8],
            &[0xC2, 0xA9],
            &[0xC2, 0xAA],
            &[0xC2, 0xAB],
        ],
        (b'Z', b'W') => &[
            &[0xBD, 0xDE, 0xA7],
            &[0xBD, 0xDE, 0xA8],
            &[0xBD, 0xDE, 0xA9],
            &[0xBD, 0xDE, 0xAA],
            &[0xBD, 0xDE, 0xAB],
        ],
        _ => return None,
    };
    Some(table[v])
}

fn write_out(bus: &mut RamBus, a2: u32, bytes: &[u8]) -> Option<u32> {
    for (i, &b) in bytes.iter().enumerate() {
        bus.write_byte(GuestAddr(a2.wrapping_add(i as u32)), b)
            .ok()?;
    }
    bus.write_byte(GuestAddr(a2.wrapping_add(bytes.len() as u32)), 0)
        .ok()?;
    Some(bytes.len() as u32)
}

/// IOCS `$A3` `_RMACNV`: incremental romaji-to-half-width-kana conversion.
/// `d1` low byte is the new input character, `a1` is the pending romaji buffer,
/// and `a2` receives the NUL-terminated output kana bytes.
/// Returns byte count written (0 if buffered, `u32::MAX` on invalid letter sequence).
pub fn rmacnv(bus: &mut RamBus, d1: u32, a1: u32, a2: u32) -> Option<u32> {
    let ch = (d1 & 0xFF) as u8;
    let w0 = bus.read_byte(GuestAddr(a1)).ok()?;
    let w1 = if w0 != 0 {
        bus.read_byte(GuestAddr(a1.wrapping_add(1))).ok()?
    } else {
        0
    };

    if w0 == 0 {
        return match ch {
            b'a' => write_out(bus, a2, &[0xA7]),
            b'i' => write_out(bus, a2, &[0xA8]),
            b'u' => write_out(bus, a2, &[0xA9]),
            b'e' => write_out(bus, a2, &[0xAA]),
            b'o' => write_out(bus, a2, &[0xAB]),
            b'A' => write_out(bus, a2, &[0xB1]),
            b'I' => write_out(bus, a2, &[0xB2]),
            b'U' => write_out(bus, a2, &[0xB3]),
            b'E' => write_out(bus, a2, &[0xB4]),
            b'O' => write_out(bus, a2, &[0xB5]),
            b'n' | b'x' | b'X' => write_out(bus, a2, &[0xDD]),
            b'z' => write_out(bus, a2, &[0xAF]),
            c if c.is_ascii_alphabetic() => {
                bus.write_byte(GuestAddr(a1), c).ok()?;
                bus.write_byte(GuestAddr(a1.wrapping_add(1)), 0).ok()?;
                Some(0)
            }
            c => write_out(bus, a2, &[rma_punct(c)]),
        };
    }

    let u1 = w0.to_ascii_uppercase();
    if w1 == 0 {
        if u1 == b'N' {
            if let Some(bytes) = rma_two(b'N', ch) {
                bus.write_byte(GuestAddr(a1), 0).ok()?;
                return write_out(bus, a2, bytes);
            }
            let u2 = ch.to_ascii_uppercase();
            if u2 == b'N' || ch == b'\'' {
                bus.write_byte(GuestAddr(a1), 0).ok()?;
                return write_out(bus, a2, &[0xDD]);
            }
            if u2 == b'Y' {
                bus.write_byte(GuestAddr(a1.wrapping_add(1)), ch).ok()?;
                bus.write_byte(GuestAddr(a1.wrapping_add(2)), 0).ok()?;
                return Some(0);
            }
            if u2 == b'W' {
                bus.write_byte(GuestAddr(a1), 0).ok()?;
                return Some(u32::MAX);
            }
            if ch.is_ascii_alphabetic() {
                bus.write_byte(GuestAddr(a1), ch).ok()?;
                bus.write_byte(GuestAddr(a1.wrapping_add(1)), 0).ok()?;
                return write_out(bus, a2, &[0xDD]);
            }
            bus.write_byte(GuestAddr(a1), 0).ok()?;
            return write_out(bus, a2, &[0xDD, rma_punct(ch)]);
        }

        if let Some(bytes) = rma_two(u1, ch) {
            bus.write_byte(GuestAddr(a1), 0).ok()?;
            return write_out(bus, a2, bytes);
        }
        let u2 = ch.to_ascii_uppercase();
        if u2 == u1 && u1.is_ascii_alphabetic() {
            bus.write_byte(GuestAddr(a1), ch).ok()?;
            bus.write_byte(GuestAddr(a1.wrapping_add(1)), 0).ok()?;
            return write_out(bus, a2, &[0xAF]);
        }
        if rma_is_two_prefix(u1, u2) {
            bus.write_byte(GuestAddr(a1.wrapping_add(1)), ch).ok()?;
            bus.write_byte(GuestAddr(a1.wrapping_add(2)), 0).ok()?;
            return Some(0);
        }
        bus.write_byte(GuestAddr(a1), 0).ok()?;
        if ch.is_ascii_alphabetic() {
            return Some(u32::MAX);
        }
        return write_out(bus, a2, &[rma_punct(ch)]);
    }

    let u2 = w1.to_ascii_uppercase();
    bus.write_byte(GuestAddr(a1), 0).ok()?;
    if let Some(bytes) = rma_three(u1, u2, ch) {
        return write_out(bus, a2, bytes);
    }
    if ch.is_ascii_alphabetic() {
        return Some(u32::MAX);
    }
    write_out(bus, a2, &[rma_punct(ch)])
}

/// IOCS `$A4` `_DAKJOB`: combine dakuten with the character at `a1 - 2`,
/// or write `0x814A` at `a1`. Returns 0 if combined, 2 if appended.
pub fn dakjob(bus: &mut RamBus, a1: u32) -> Option<u32> {
    let prev_addr = a1.wrapping_sub(2);
    let prev = u16::from_be_bytes([
        bus.read_byte(GuestAddr(prev_addr)).ok()?,
        bus.read_byte(GuestAddr(prev_addr.wrapping_add(1))).ok()?,
    ]);
    if let Some(combined) = apply_dakuten(prev) {
        let [hi, lo] = combined.to_be_bytes();
        bus.write_byte(GuestAddr(prev_addr), hi).ok()?;
        bus.write_byte(GuestAddr(prev_addr.wrapping_add(1)), lo)
            .ok()?;
        Some(0)
    } else {
        bus.write_byte(GuestAddr(a1), 0x81).ok()?;
        bus.write_byte(GuestAddr(a1.wrapping_add(1)), 0x4A).ok()?;
        Some(2)
    }
}

/// IOCS `$A5` `_HANJOB`: combine handakuten with the character at `a1 - 2`,
/// or write `0x814B` at `a1`. Returns 0 if combined, 2 if appended.
pub fn hanjob(bus: &mut RamBus, a1: u32) -> Option<u32> {
    let prev_addr = a1.wrapping_sub(2);
    let prev = u16::from_be_bytes([
        bus.read_byte(GuestAddr(prev_addr)).ok()?,
        bus.read_byte(GuestAddr(prev_addr.wrapping_add(1))).ok()?,
    ]);
    if let Some(combined) = apply_handakuten(prev) {
        let [hi, lo] = combined.to_be_bytes();
        bus.write_byte(GuestAddr(prev_addr), hi).ok()?;
        bus.write_byte(GuestAddr(prev_addr.wrapping_add(1)), lo)
            .ok()?;
        Some(0)
    } else {
        bus.write_byte(GuestAddr(a1), 0x81).ok()?;
        bus.write_byte(GuestAddr(a1.wrapping_add(1)), 0x4B).ok()?;
        Some(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sjis_and_jis_round_trip_and_reject_invalid() {
        for (sjis, jis) in [
            (0x8140, 0x2121),
            (0x817E, 0x215F),
            (0x8180, 0x2160),
            (0x819E, 0x217E),
            (0x819F, 0x2221),
            (0x81FC, 0x227E),
            (0x9FFC, 0x5E7E),
            (0xE040, 0x5F21),
            (0xEAA4, 0x7426),
            (0xEFFC, 0x7E7E),
        ] {
            assert_eq!(sftjis(sjis), jis);
            assert_eq!(jissft(jis), sjis);
        }
        assert_eq!(sftjis(0x0041), SFTJIS_BAD);
        assert_eq!(sftjis(0x817F), SFTJIS_BAD);
        assert_eq!(jissft(0x2021), JISSFT_BAD);
        assert_eq!(jissft(0x217F), JISSFT_BAD);
    }

    #[test]
    fn akconv_matches_m0_modes() {
        assert_eq!(akconv(0x00), 0x8140);
        assert_eq!(akconv(0x41), 0x8260);
        assert_eq!(akconv(0x7F), JISSFT_BAD);
        assert_eq!(akconv(0xB6), 0x82A9); // か
        assert_eq!(akconv(0x0001_00B6), 0x834A); // カ
        assert_eq!(akconv(0x0002_00DD), 0x8393); // ン
    }

    #[test]
    fn rmacnv_matches_m0_rules() {
        let mut bus = RamBus::xvi();
        let work = 0x2000u32;
        let out = 0x2010u32;
        let mut feed = |input: &[u8]| -> Vec<(u32, Vec<u8>)> {
            bus.write_long(GuestAddr(work), 0).unwrap();
            let mut results = Vec::new();
            for &ch in input {
                let r = rmacnv(&mut bus, u32::from(ch), work, out).unwrap();
                let mut bytes = Vec::new();
                if r != u32::MAX {
                    for i in 0..r {
                        bytes.push(bus.read_byte(GuestAddr(out + i)).unwrap());
                    }
                }
                results.push((r, bytes));
            }
            results
        };

        assert_eq!(feed(b"A"), vec![(1, vec![0xB1])]);
        assert_eq!(feed(b"a"), vec![(1, vec![0xA7])]);
        assert_eq!(feed(b"ka"), vec![(0, vec![]), (1, vec![0xB6])]);
        assert_eq!(feed(b"ga"), vec![(0, vec![]), (2, vec![0xB6, 0xDE])]);
        assert_eq!(feed(b"pa"), vec![(0, vec![]), (2, vec![0xCA, 0xDF])]);
        assert_eq!(
            feed(b"sha"),
            vec![(0, vec![]), (0, vec![]), (2, vec![0xBC, 0xAC])]
        );
        assert_eq!(
            feed(b"kka"),
            vec![(0, vec![]), (1, vec![0xAF]), (1, vec![0xB6])]
        );
        assert_eq!(feed(b"NA"), vec![(0, vec![]), (1, vec![0xC5])]);
        assert_eq!(feed(b"NN"), vec![(0, vec![]), (1, vec![0xDD])]);
        assert_eq!(feed(b"NK"), vec![(0, vec![]), (1, vec![0xDD])]);
        assert_eq!(
            feed(b"TSU"),
            vec![(0, vec![]), (0, vec![]), (1, vec![0xC2])]
        );
        assert_eq!(
            feed(b"tsu"),
            vec![(0, vec![]), (0, vec![]), (1, vec![0xAF])]
        );
        assert_eq!(feed(b"KS"), vec![(0, vec![]), (u32::MAX, vec![])]);
        assert_eq!(
            feed(b"-.,"),
            vec![(1, vec![0xB0]), (1, vec![0xA1]), (1, vec![0xA4])]
        );
    }
}
