//! A picture as a PNG file, with no crate for it. What it packs is what a
//! screen of dots has: runs, and lines like those above.

use std::collections::HashMap;

/// Dots of 24 bits, red first.
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub dots: Vec<[u8; 3]>,
}

pub fn encode(image: &Image) -> Vec<u8> {
    let mut palette = Vec::new();
    let mut numbers = HashMap::new();
    for dot in &image.dots {
        numbers.entry(*dot).or_insert_with(|| {
            palette.push(*dot);
            palette.len() - 1
        });
        if palette.len() > 256 {
            break;
        }
    }
    let by_number = palette.len() <= 256;
    let mut lines = Vec::new();
    for line in image.dots.chunks_exact(image.width) {
        // How the line is filtered: not at all.
        lines.push(0);
        if by_number {
            lines.extend(line.iter().map(|dot| numbers[dot] as u8));
        } else {
            lines.extend(line.iter().flatten());
        }
    }
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let sides = [image.width, image.height].map(|side| (side as u32).to_be_bytes());
    let kind = [8, if by_number { 3 } else { 2 }, 0, 0, 0];
    chunk(&mut file, b"IHDR", &[&sides.concat()[..], &kind].concat());
    if by_number {
        chunk(&mut file, b"PLTE", &palette.concat());
    }
    chunk(&mut file, b"IDAT", &pack(&lines));
    chunk(&mut file, b"IEND", &[]);
    file
}

fn chunk(file: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    file.extend((body.len() as u32).to_be_bytes());
    let from = file.len();
    file.extend(kind);
    file.extend(body);
    let mut sum = u32::MAX;
    for byte in &file[from..] {
        sum ^= u32::from(*byte);
        for _ in 0..8 {
            sum = sum >> 1 ^ (0xEDB8_8320 & (sum & 1).wrapping_neg());
        }
    }
    file.extend((!sum).to_be_bytes());
}

/// Bits, the lowest of a byte first.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    held: u32,
    count: u32,
}

impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        self.held |= value << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    /// A code of Huffman's goes with its highest bit first.
    fn code(&mut self, code: u32, count: u32) {
        self.put(code.reverse_bits() >> (32 - count), count);
    }

    /// The fixed codes of RFC 1951 for a byte, a length or the end.
    fn symbol(&mut self, symbol: u32) {
        match symbol {
            0..=143 => self.code(0x30 + symbol, 8),
            144..=255 => self.code(0x190 + symbol - 144, 9),
            256..=279 => self.code(symbol - 256, 7),
            _ => self.code(0xC0 + symbol - 280, 8),
        }
    }

    /// A number as the class it falls in and the bits behind that. Each two
    /// (or four) classes have one bit more than those before: `few` says how
    /// many bits choose among classes of one size.
    fn class(value: u32, few: u32) -> (u32, u32, u32) {
        if value < 2 << few {
            return (value, 0, 0);
        }
        let more = value.ilog2() - few;
        (
            (more << few) + (value >> more),
            value & ((1 << more) - 1),
            more,
        )
    }

    fn copy(&mut self, length: u32, distance: u32) {
        if length == 258 {
            self.symbol(285);
        } else {
            let (class, rest, count) = Self::class(length - 3, 2);
            self.symbol(257 + class);
            self.put(rest, count);
        }
        let (class, rest, count) = Self::class(distance - 1, 1);
        self.code(class, 5);
        self.put(rest, count);
    }
}

const FARTHEST: usize = 32_768;

/// The zlib form of RFC 1950, as one block with the fixed codes.
fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut bits = Bits {
        out: vec![0x78, 0x01],
        ..Bits::default()
    };
    bits.put(0b011, 3);
    // Where each four bytes were seen last, by a hash of them.
    let mut seen = vec![usize::MAX; 1 << 15];
    let hash = |at: usize| {
        let four = bytes[at..at + 4].try_into().map_or(0, u32::from_le_bytes);
        (four.wrapping_mul(0x9E37_79B1) >> 17) as usize
    };
    let mut at = 0;
    while at < bytes.len() {
        let mut length = 0;
        let mut from = usize::MAX;
        if at + 4 <= bytes.len() {
            from = std::mem::replace(&mut seen[hash(at)], at);
            if from != usize::MAX && at - from <= FARTHEST {
                let pairs = bytes[from..].iter().zip(&bytes[at..]).take(258);
                length = pairs.take_while(|(was, is)| was == is).count();
            }
        }
        if length < 4 {
            bits.symbol(bytes[at].into());
            at += 1;
            continue;
        }
        bits.copy(length as u32, (at - from) as u32);
        for inside in at + 1..(at + length).min(bytes.len().saturating_sub(3)) {
            seen[hash(inside)] = inside;
        }
        at += length;
    }
    bits.symbol(256);
    bits.put(0, 7);
    let mut out = bits.out;
    let (mut low, mut high) = (1u32, 0u32);
    for byte in bytes {
        low = (low + u32::from(*byte)) % 65_521;
        high = (high + low) % 65_521;
    }
    out.extend((high << 16 | low).to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Undoes [`pack`], by the text of RFC 1951 and not by the code above.
    fn unpack(packed: &[u8]) -> Vec<u8> {
        const LENGTHS: [usize; 29] = [
            3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99,
            115, 131, 163, 195, 227, 258,
        ];
        const DISTANCES: [usize; 30] = [
            1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025,
            1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
        ];
        let mut at = 16;
        let mut bit = || {
            at += 1;
            usize::from(packed[(at - 1) / 8] >> ((at - 1) % 8) & 1)
        };
        assert_eq!([bit(), bit(), bit()], [1, 1, 0]);
        let mut out = Vec::new();
        loop {
            let mut code = (0..7).fold(0, |code, _| code << 1 | bit());
            let symbol = if code < 24 {
                256 + code
            } else {
                code = code << 1 | bit();
                match code {
                    0x30..=0xBF => code - 0x30,
                    0xC0..=0xC7 => 280 + code - 0xC0,
                    _ => 144 + (code << 1 | bit()) - 0x190,
                }
            };
            if symbol < 256 {
                out.push(symbol as u8);
                continue;
            }
            if symbol == 256 {
                break;
            }
            let class = symbol - 257;
            let more = if (8..28).contains(&class) {
                class / 4 - 1
            } else {
                0
            };
            let length = LENGTHS[class] + (0..more).map(|place| bit() << place).sum::<usize>();
            let class = (0..5).fold(0, |code, _| code << 1 | bit());
            let more = (class / 2usize).saturating_sub(1);
            let distance = DISTANCES[class] + (0..more).map(|place| bit() << place).sum::<usize>();
            for _ in 0..length {
                out.push(out[out.len() - distance]);
            }
        }
        out
    }

    #[test]
    fn what_was_packed_comes_out_again() {
        let mut noise = 1u32;
        let mut random = |most: u32| {
            noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (noise >> 16) % most
        };
        let noisy: Vec<u8> = (0..70_000).map(|_| random(256) as u8).collect();
        let mut runs = Vec::new();
        while runs.len() < 200_000 {
            let byte = random(200) as u8;
            runs.extend(vec![byte; random(700) as usize]);
        }
        let far = [&noisy[..32_768], &noisy[..32_768], &noisy[..500]].concat();
        for bytes in [&[][..], b"abc", b"abcabcabcabcabc", &noisy, &runs, &far] {
            let packed = pack(bytes);
            assert_eq!(unpack(&packed), bytes);
        }
        assert!(pack(&runs).len() < runs.len() / 50);
        assert!(pack(&far).len() < 40_000);
        // The sum of RFC 1950 for a known text.
        assert_eq!(
            pack(b"Wikipedia")[..].last_chunk(),
            Some(&[0x11, 0xE6, 0x03, 0x98])
        );
    }

    #[test]
    fn a_file_has_its_parts_with_their_sums() {
        let image = Image {
            width: 2,
            height: 1,
            dots: vec![[1, 2, 3], [255, 0, 0]],
        };
        let file = encode(&image);
        assert_eq!(
            file[8..33],
            *b"\0\0\0\x0DIHDR\0\0\0\x02\0\0\0\x01\x08\x03\0\0\0\xC3\xFC\x8F\xB8"
        );
        assert_eq!(file[37..47], *b"PLTE\x01\x02\x03\xFF\0\0");
        assert!(file.ends_with(b"\0\0\0\0IEND\xAE\x42\x60\x82"));
        let many = Image {
            width: 257,
            height: 1,
            dots: (0..257u32).map(|n| [n as u8, (n >> 8) as u8, 0]).collect(),
        };
        assert_eq!(encode(&many)[25], 2);
    }
}
