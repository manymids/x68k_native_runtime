//! Graphic VRAM: four blocks of 512 by 512 dots with 4 bits each.
//!
//! The chips keep the four blocks side by side in a word, block 0 lowest. What a
//! program sees at `$C00000` depends on the mode of the CRT controller. Where each
//! rule comes from is written in `docs/device-sources.md`, under the fourth
//! rewriting.

pub const GVRAM_BASE: u32 = 0x00C0_0000;
pub const GVRAM_END: u32 = 0x00E0_0000;

/// Bytes of the four blocks, and of a page as the CPU sees it.
const SIZE: usize = 0x8_0000;

/// How a program sees the memory. A dot is a word in each of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Four pages of 16 colours.
    Nibbles,
    /// Two pages of 256 colours.
    Bytes,
    /// The number of colours that the controller does not have.
    Doubled,
    /// A page of 65536 colours.
    Words,
    /// A page of 16 colours and 1024 by 1024 dots.
    Large,
    /// No screen: plain memory.
    Storage,
}

/// What a fast clear reaches, in dots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClearArea {
    /// The screen has 1024 by 1024 dots, and `blocks` counts for nothing.
    pub large: bool,
    pub blocks: u8,
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// A byte of the memory, and the bits of it that a program sees there: how far
/// they are to the left, and which they are before that.
struct Place {
    at: usize,
    shift: u32,
    bits: u8,
}

#[derive(Debug, Clone)]
pub struct Gvram {
    words: Vec<u8>,
}

xnr_types::keep!(Gvram { words });

impl Default for Gvram {
    fn default() -> Self {
        Self::new()
    }
}

impl Gvram {
    pub fn new() -> Self {
        Self {
            words: vec![0; SIZE],
        }
    }

    /// Words of 512 by 512 dots, the high byte first. Bits 0 to 3 are block 0.
    pub fn words(&self) -> &[u8] {
        &self.words
    }

    fn place(view: View, address: u32) -> Option<Place> {
        let offset = address.wrapping_sub(GVRAM_BASE) as usize;
        let low = offset % 2 == 1;
        let nibble = |block: usize, word: usize| Place {
            at: word * 2 + usize::from(block < 2),
            shift: block as u32 % 2 * 4,
            bits: 0x0F,
        };
        match view {
            _ if offset >= SIZE * 4 => None,
            View::Nibbles => low.then(|| nibble(offset / SIZE, offset % SIZE / 2)),
            View::Large => low.then(|| {
                let (x, y) = (offset / 2 % 1024, offset / 2048);
                nibble(y / 512 * 2 + x / 512, y % 512 * 512 + x % 512)
            }),
            View::Bytes => (low && offset < SIZE * 2).then(|| Place {
                at: offset % SIZE - offset / SIZE,
                shift: 0,
                bits: 0xFF,
            }),
            View::Doubled | View::Words | View::Storage => (offset < SIZE).then_some(Place {
                at: offset,
                shift: 0,
                bits: 0xFF,
            }),
        }
    }

    pub fn read(&self, view: View, address: u32) -> u8 {
        if view == View::Doubled && address.is_multiple_of(2) {
            return 0;
        }
        Self::place(view, address)
            .map_or(0, |place| self.words[place.at] >> place.shift & place.bits)
    }

    pub fn write(&mut self, view: View, address: u32, value: u8) {
        let Some(place) = Self::place(view, address) else {
            return;
        };
        let bits = place.bits << place.shift;
        let byte = &mut self.words[place.at];
        *byte = *byte & !bits | value << place.shift & bits;
        // The high byte of a word came before, and the low one takes its place.
        if view == View::Doubled && place.at % 2 == 1 {
            self.words[place.at - 1] = value;
        }
    }

    pub fn clear(&mut self, area: ClearArea) {
        let bits = |blocks: u8| {
            (0..4)
                .filter(|block| blocks & 1 << block != 0)
                .fold(0u16, |all, block| all | 0x0F << (block * 4))
        };
        let rows = if area.large { 1024 } else { 512 };
        for y in (area.y..).take(area.height.min(rows)) {
            // Blocks 0 and 1 are side by side, and so are 2 and 3 below them. The
            // same dots of both go at once, which is why a narrow screen of 1024
            // dots loses the dots that are 512 beside it.
            let blocks = match (area.large, y / 512 % 2) {
                (false, _) => area.blocks,
                (true, 0) => 0b0011,
                (true, _) => 0b1100,
            };
            let [high, low] = (!bits(blocks)).to_be_bytes();
            let row = &mut self.words[y % 512 * 1024..][..1024];
            for x in (area.x..).take(area.width.min(512)) {
                let at = x % 512 * 2;
                row[at] &= high;
                row[at + 1] &= low;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(gvram: &mut Gvram, view: View, address: u32, value: u16) {
        let [high, low] = value.to_be_bytes();
        gvram.write(view, address, high);
        gvram.write(view, address + 1, low);
    }

    fn get(gvram: &Gvram, view: View, address: u32) -> u16 {
        u16::from_be_bytes([gvram.read(view, address), gvram.read(view, address + 1)])
    }

    #[test]
    fn sixteen_colours_have_four_pages() {
        let mut gvram = Gvram::new();
        for page in 0..4u16 {
            let at = 0x00C0_0402 + u32::from(page) * 0x8_0000;
            put(&mut gvram, View::Nibbles, at, 0xFFA0 + page + 1);
            assert_eq!(get(&gvram, View::Nibbles, at), page + 1);
        }
        assert_eq!(get(&gvram, View::Words, 0x00C0_0402), 0x4321);
    }

    #[test]
    fn colours_of_eight_bits_have_two_pages() {
        let mut gvram = Gvram::new();
        put(&mut gvram, View::Bytes, 0x00C0_0002, 0xFF21);
        put(&mut gvram, View::Bytes, 0x00C8_0002, 0xFF43);
        assert_eq!(get(&gvram, View::Bytes, 0x00C0_0002), 0x21);
        assert_eq!(get(&gvram, View::Bytes, 0x00C8_0002), 0x43);
        assert_eq!(get(&gvram, View::Words, 0x00C0_0002), 0x4321);
        put(&mut gvram, View::Bytes, 0x00D0_0002, 0xFFFF);
        assert_eq!(get(&gvram, View::Bytes, 0x00D0_0002), 0);
        assert_eq!(get(&gvram, View::Words, 0x00C0_0002), 0x4321);
    }

    #[test]
    fn the_large_screen_is_made_of_the_four_blocks() {
        let mut gvram = Gvram::new();
        for (x, y, value) in [(1, 2, 1), (513, 2, 2), (1, 514, 3), (513, 514, 4)] {
            let at = 0x00C0_0000 + y * 2048 + x * 2;
            put(&mut gvram, View::Large, at, value);
            assert_eq!(get(&gvram, View::Large, at), value);
        }
        assert_eq!(get(&gvram, View::Words, 0x00C0_0000 + 2 * 1024 + 2), 0x4321);
    }

    #[test]
    fn no_address_is_out_of_range() {
        let mut gvram = Gvram::new();
        for view in [
            View::Nibbles,
            View::Bytes,
            View::Doubled,
            View::Words,
            View::Large,
            View::Storage,
        ] {
            for address in (GVRAM_BASE..GVRAM_END).step_by(0x3FFFF) {
                gvram.write(view, address, 0xFF);
                gvram.read(view, address);
            }
            for address in [0, GVRAM_BASE - 1, GVRAM_END - 1, GVRAM_END, u32::MAX] {
                gvram.write(view, address, 0xFF);
                gvram.read(view, address);
            }
        }
    }

    #[test]
    fn the_undefined_number_of_colours_doubles_the_low_byte() {
        let mut gvram = Gvram::new();
        put(&mut gvram, View::Doubled, 0x00C0_0010, 0x1234);
        assert_eq!(get(&gvram, View::Words, 0x00C0_0010), 0x3434);
        assert_eq!(get(&gvram, View::Doubled, 0x00C0_0010), 0x0034);
        gvram.write(View::Doubled, 0x00C0_0010, 0x56);
        assert_eq!(get(&gvram, View::Words, 0x00C0_0010), 0x5634);
    }

    fn full() -> Gvram {
        Gvram {
            words: vec![0xFF; SIZE],
        }
    }

    #[test]
    fn a_clear_takes_the_chosen_pages_and_goes_round() {
        let mut gvram = full();
        gvram.clear(ClearArea {
            large: false,
            blocks: 0b0101,
            x: 510,
            y: 511,
            width: 4,
            height: 2,
        });
        let word = |x: u32, y: u32| get(&gvram, View::Words, 0x00C0_0000 + y * 1024 + x * 2);
        for (x, y) in [(510, 511), (511, 511), (0, 511), (1, 0)] {
            assert_eq!(word(x, y), 0xF0F0);
        }
        for (x, y) in [(509, 511), (2, 511), (1, 1), (511, 510)] {
            assert_eq!(word(x, y), 0xFFFF);
        }
    }

    #[test]
    fn a_large_clear_is_whole_or_has_a_gap() {
        let mut area = ClearArea {
            large: true,
            blocks: 0,
            x: 100,
            y: 500,
            width: 256,
            height: 256,
        };
        let mut gvram = full();
        gvram.clear(area);
        let dot = |gvram: &Gvram, x: u32, y: u32| {
            get(gvram, View::Large, 0x00C0_0000 + y * 2048 + x * 2) == 0
        };
        for y in [500, 511, 512, 755] {
            let cleared: Vec<_> = (0..1024).filter(|x| dot(&gvram, *x, y)).collect();
            let expected: Vec<_> = (100..356).chain(612..868).collect();
            assert_eq!(cleared, expected);
        }
        assert!(!dot(&gvram, 100, 499) && !dot(&gvram, 100, 756));
        area.width = 768;
        let mut gvram = full();
        gvram.clear(area);
        assert!((0..1024).all(|x| dot(&gvram, x, 500) && !dot(&gvram, x, 756)));
    }
}
