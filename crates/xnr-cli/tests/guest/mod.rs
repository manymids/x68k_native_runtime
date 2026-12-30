//! Small guest programs, put together by hand.
//! Not each of the tests has a use for all of it.
#![allow(dead_code)]

use std::collections::HashMap;

/// Words of a guest program with names for places.
#[derive(Default)]
pub struct Code {
    words: Vec<u16>,
    places: HashMap<&'static str, usize>,
    wanted: Vec<(usize, &'static str)>,
}

impl Code {
    pub fn put(mut self, words: &[u16]) -> Self {
        self.words.extend(words);
        self
    }

    /// An instruction whose second word is the distance to a place.
    pub fn to(mut self, opcode: u16, place: &'static str) -> Self {
        self.wanted.push((self.words.len() + 1, place));
        self.put(&[opcode, 0])
    }

    pub fn at(mut self, place: &'static str) -> Self {
        self.places.insert(place, self.words.len());
        self
    }

    /// With a zero after it, in the code of the guest.
    pub fn text(self, text: impl AsRef<[u8]>) -> Self {
        let mut bytes = [text.as_ref(), &[0, 0]].concat();
        bytes.truncate(bytes.len() / 2 * 2);
        let words: Vec<_> = bytes
            .chunks(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        self.put(&words)
    }

    /// The address of a place, as a log has it.
    pub fn address(&self, place: &str) -> String {
        format!("{:06X}", 0x2_0000 + self.places[place] * 2)
    }

    pub fn file(&self) -> Vec<u8> {
        let mut words = self.words.clone();
        for (at, place) in &self.wanted {
            words[*at] = ((self.places[place] as i32 - *at as i32) * 2) as u16;
        }
        let mut file = b"HU\0\0".to_vec();
        for long in [0, 0, words.len() as u32 * 2, 0, 0, 0, 0] {
            file.extend(long.to_be_bytes());
        }
        file.resize(64, 0);
        file.extend(words.iter().flat_map(|word| word.to_be_bytes()));
        file
    }
}

pub const PEA: u16 = 0x487A;
const EXIT2: [u16; 2] = [0x3F3C, 0xFF4C];

pub fn exit(code: Code, with: u16) -> Code {
    code.put(&[EXIT2[0], with, EXIT2[1]])
}

/// Ends with the MB there are: where its own block ends, which has all memory.
/// The last byte is there, and `more` can look on from it, which `(a1)` is after.
pub fn size_of_memory(more: &[u16]) -> Code {
    Code::default()
        // movea.l 8(a0),a1 ; tst.b -1(a1)
        .put(&[0x2268, 8, 0x4A29, 0xFFFF])
        .put(more)
        // move.l a1,d0 ; swap d0 ; lsr.w #4,d0 ; move.w d0,-(sp) ; _EXIT2
        .put(&[0x2009, 0x4840, 0xE848, 0x3F00, 0xFF4C])
}
