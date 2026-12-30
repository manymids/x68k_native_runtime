//! Reference drawing for T-FONT-002 (FONT-003).
//!
//! It runs the script of `tests/guest/font/ref.c` on a screen of single dots
//! and shares no code with the IOCS calls it checks: not the glyph lookup, not
//! the planes, not the clipping. Only the glyph data is the same.
//!
//! Its own rules are checked by running it with the CGROM, where M0 and the
//! oracle have the right answer.

const SIDE: usize = 1024;
/// Text columns and rows that `_CRTMOD` gives mode 16.
const COLUMNS: usize = 96;
const ROWS: usize = 32;

/// The graphic window that `_G_CLR_ON` leaves in mode 16.
const GRAPHIC_WIDTH: i32 = 768;
const GRAPHIC_HEIGHT: i32 = 512;

/// Dots of one character, by line.
type Dots = Vec<Vec<bool>>;

pub struct Reference<'a> {
    font: &'a [u8],
    pub text: [Vec<bool>; 4],
    pub graphic: Vec<u8>,
    /// What the calls return, as `ref.c` stores it.
    pub results: Vec<u32>,
    color: u16,
    column: usize,
    row: usize,
}

/// Dots that are stored line by line, each line from a whole byte on.
fn stored(font: &[u8], at: usize, width: usize, height: usize) -> Dots {
    let line_bytes = width.div_ceil(8);
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| font[at + y * line_bytes + x / 8] & (0x80 >> (x % 8)) != 0)
                .collect()
        })
        .collect()
}

fn half_size(dots: &Dots) -> Dots {
    (0..dots.len() / 2)
        .map(|y| {
            (0..dots[0].len() / 2)
                .map(|x| {
                    dots[y * 2][x * 2]
                        || dots[y * 2][x * 2 + 1]
                        || dots[y * 2 + 1][x * 2]
                        || dots[y * 2 + 1][x * 2 + 1]
                })
                .collect()
        })
        .collect()
}

/// Row and cell of JIS X 0208, both from 1.
fn place_of(code: u16) -> (usize, usize) {
    let (high, low) = (usize::from(code >> 8), usize::from(code & 0xFF));
    if high < 0x80 {
        return (high - 0x20, low - 0x20);
    }
    // Shift_JIS puts two rows behind one first byte, 188 cells in order. The
    // second byte skips $7F, and the first one skips $A0 to $DF.
    let pair = if high < 0xA0 {
        high - 0x81
    } else {
        high - 0xC1
    };
    let cell = low - 0x40 - usize::from(low > 0x7F);
    (pair * 2 + cell / 94 + 1, cell % 94 + 1)
}

/// Katakana and hiragana of one byte stand 32 codes apart.
fn other_kana(code: usize) -> usize {
    match code {
        0xA6..=0xBF => code - 0x20,
        0xC0..=0xDD => code + 0x20,
        _ => code,
    }
}

impl<'a> Reference<'a> {
    pub fn new(font: &'a [u8]) -> Self {
        Self {
            font,
            text: std::array::from_fn(|_| vec![false; SIDE * SIDE]),
            graphic: vec![0; SIDE * SIDE],
            results: Vec::new(),
            color: 3,
            column: 0,
            row: 0,
        }
    }

    /// `size` is half the width of a kanji, as the calls name it.
    fn character(&self, code: u16, size: usize) -> Dots {
        let large = size != 8;
        let low = usize::from(code & 0xFF);
        let dots = match code {
            0x2121..=0x7E7E | 0x8140..=0xEFFF => {
                let (row, cell) = place_of(code);
                // The CGROM has no room for the empty rows 9 to 15.
                let block = if row > 8 { row - 8 } else { row - 1 };
                let index = block * 94 + cell - 1;
                if large {
                    stored(self.font, 0x4_0000 + index * 72, 24, 24)
                } else {
                    stored(self.font, index * 32, 16, 16)
                }
            }
            0xF000..=0xF3FF => {
                let low = if code & 0x100 != 0 {
                    other_kana(low)
                } else {
                    low
                };
                let (small, half, width) = if large {
                    (stored(self.font, 0x3_B800 + low * 24, 12, 12), 12, 12)
                } else {
                    (stored(self.font, 0x3_A000 + low * 8, 8, 8), 8, 8)
                };
                let mut dots = vec![vec![false; width]; half * 2];
                let top = if code & 0x200 != 0 { half } else { 0 };
                dots.splice(top..top + half, small);
                dots
            }
            _ => {
                let low = if code >= 0x8000 { other_kana(low) } else { low };
                if large {
                    stored(self.font, 0x3_D000 + low * 48, 12, 24)
                } else {
                    stored(self.font, 0x3_A800 + low * 16, 8, 16)
                }
            }
        };
        if size == 6 {
            half_size(&dots)
        } else {
            dots
        }
    }

    fn position(&self) -> u32 {
        (self.column as u32) << 16 | self.row as u32
    }

    /// Dots the colour leaves where nothing is written: set only in reverse.
    fn empty(&self, plane: usize) -> bool {
        self.color & 8 != 0 && self.color & (1 << plane) != 0
    }

    fn put(&mut self, code: u16) {
        let dots = self.character(code, 8);
        let width = dots[0].len();
        for plane in 0..2 {
            let on = self.color & (1 << plane) != 0;
            for (y, line) in dots.iter().enumerate() {
                for x in 0..width {
                    let bold = self.color & 4 != 0 && x > 0 && line[x - 1];
                    let ink = line[x] || bold;
                    let reverse = self.color & 8 != 0;
                    let at = (self.row * 16 + y) * SIDE + self.column * 8 + x;
                    self.text[plane][at] = on && ink != reverse;
                }
            }
        }
        // The ROM moves two columns only for Shift_JIS. A kanji that comes as
        // its JIS code is drawn whole, and the next character covers half.
        self.column += if (0x8140..=0xEFFF).contains(&code) {
            2
        } else {
            1
        };
        assert!(self.column < COLUMNS, "the script stays inside the line");
    }

    fn clear(&mut self, rows: std::ops::Range<usize>, dots: std::ops::Range<usize>) {
        for plane in 0..2 {
            let value = self.empty(plane);
            for y in rows.start * 16..rows.end * 16 {
                self.text[plane][y * SIDE + dots.start..y * SIDE + dots.end].fill(value);
            }
        }
    }

    fn erase_row(&mut self, part: u16) {
        let dots = match part {
            0 => self.column * 8..COLUMNS * 8,
            1 => 0..self.column * 8 + 8,
            _ => 0..SIDE,
        };
        self.clear(self.row..self.row + 1, dots);
    }

    fn erase_screen(&mut self, part: u16) {
        match part {
            0 => self.clear(self.row + 1..ROWS, 0..SIDE),
            1 => self.clear(0..self.row, 0..SIDE),
            _ => {
                self.clear(0..ROWS, 0..SIDE);
                (self.column, self.row) = (0, 0);
                return;
            }
        }
        self.erase_row(part);
    }

    fn line_feed(&mut self) {
        if self.row + 1 < ROWS {
            self.row += 1;
            return;
        }
        for plane in &mut self.text[..2] {
            plane.copy_within(16 * SIDE..ROWS * 16 * SIDE, 0);
        }
        self.clear(ROWS - 1..ROWS, 0..SIDE);
    }

    /// Characters of a text of bytes.
    fn codes(bytes: &[u8]) -> Vec<u16> {
        let mut codes = Vec::new();
        let mut rest = bytes.iter();
        while let Some(byte) = rest.next() {
            let first = u16::from(*byte);
            codes.push(match byte {
                0x81..=0x9F | 0xE0..=0xFC => first << 8 | u16::from(*rest.next().unwrap()),
                _ => first,
            });
        }
        codes
    }

    fn symbol(&mut self, [x, y, magnification, color, kind]: [u16; 5], text: &[u8]) {
        let [wide, high] = magnification
            .to_be_bytes()
            .map(|times| i32::from(times.max(1)));
        let [size, turn] = kind.to_be_bytes();
        let size = [6, 8, 12][usize::from(size)];
        let mut start = 0;
        for code in Self::codes(text) {
            let dots = self.character(code, size);
            // Every dot of the enlarged, unturned text finds its own place.
            for (line, row) in dots.iter().enumerate() {
                for (column, _) in row.iter().enumerate().filter(|(_, dot)| **dot) {
                    for (a, b) in (0..wide).flat_map(|a| (0..high).map(move |b| (a, b))) {
                        let along = start + column as i32 * wide + a;
                        let down = line as i32 * high + b;
                        let (dx, dy) = match turn {
                            0 => (along, down),
                            1 => (down, -along),
                            2 => (-along, -down),
                            _ => (-down, along),
                        };
                        let (x, y) = (i32::from(x as i16) + dx, i32::from(y as i16) + dy);
                        if (0..GRAPHIC_WIDTH).contains(&x) && (0..GRAPHIC_HEIGHT).contains(&y) {
                            self.graphic[y as usize * SIDE + x as usize] = color as u8;
                        }
                    }
                }
            }
            start += dots[0].len() as i32 * wide;
        }
    }

    /// Write dots to some planes, set and unset ones.
    fn stamp(&mut self, dots: &Dots, x: usize, y: usize, planes: u16) {
        for plane in (0..4).filter(|plane| planes & (1 << plane) != 0) {
            for (line, row) in dots.iter().enumerate() {
                for (column, dot) in row.iter().enumerate() {
                    self.text[plane][(y + line) * SIDE + x + column] = *dot;
                }
            }
        }
    }

    pub fn run(&mut self, script: &[u8]) {
        let words: Vec<u16> = script
            .chunks(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        let mut at = 0;
        let mut next = || {
            at += 1;
            words[at - 1]
        };
        let text = |next: &mut dyn FnMut() -> u16| {
            let length = usize::from(next());
            let mut bytes: Vec<u8> = (0..length / 2 + 1)
                .flat_map(|_| next().to_be_bytes())
                .collect();
            bytes.truncate(length);
            bytes
        };
        loop {
            match next() {
                0 => break,
                1 => {
                    self.results.push(u32::from(self.color));
                    self.color = next();
                }
                2 => {
                    self.results.push(self.position());
                    self.column = usize::from(next());
                    self.row = usize::from(next());
                }
                3 => {
                    for _ in 0..next() {
                        self.put(next());
                        self.results.push(self.position());
                    }
                }
                4 => {
                    for code in Self::codes(&text(&mut next)) {
                        self.put(code);
                    }
                    self.results.push(self.position());
                }
                5 => self.erase_screen(next()),
                6 => self.erase_row(next()),
                7 => self.line_feed(),
                8 => {
                    let place = [(); 5].map(|()| next());
                    self.symbol(place, &text(&mut next));
                    self.results.push(0);
                }
                9 => {
                    let [code, size, x, y, planes] = [(); 5].map(|()| next());
                    let dots = self.character(code, size.into());
                    self.results.push((dots[0].len() << 16 | dots.len()) as u32);
                    // Of several planes the ROM takes the lowest.
                    self.stamp(&dots, x.into(), y.into(), 1 << planes.trailing_zeros());
                }
                10 => {
                    let [code, size, column, y, plane] = [(); 5].map(|()| next());
                    let mut dots = self.character(code, size.into());
                    let width = dots[0].len();
                    let bytes = width.div_ceil(8);
                    self.results.push((width << 16 | (bytes - 1)) as u32);
                    self.results.push(dots.len() as u32 - 1);
                    // The guest copies whole bytes.
                    dots.iter_mut()
                        .for_each(|line| line.resize(bytes * 8, false));
                    self.stamp(&dots, usize::from(column) * 8, y.into(), 1 << plane);
                }
                other => panic!("operation {other}"),
            }
        }
    }
}
