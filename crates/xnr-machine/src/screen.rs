//! The picture: what the video controller makes of text, graphics, sprites and
//! backgrounds, one line at a time.
//!
//! A line is made in three steps. Each screen gives a row of colour numbers, the
//! palettes make colours of 16 bits out of those, and the priorities pick one
//! colour for each dot. A colour of 0 is transparent. Where each rule comes from
//! is written in `docs/device-sources.md`, under the fourth rewriting.

use crate::crtc::{Crtc, Rows};

/// The most dots of a row, and the most rows.
const SIDE: usize = 1024;

/// The devices that a line is made from.
pub struct Devices<'a> {
    pub crtc: &'a Crtc,
    /// `$E82000` to `$E827FF`: two palettes and the registers.
    pub video: &'a [u8],
    /// `$EB0000` to `$EB081F`, and then `$EB8000` to `$EBFFFF`.
    pub sprite: &'a [u8],
    pub graphic: &'a [u8],
    pub text: &'a [u8],
    /// 0 to 15.
    pub contrast: u8,
}

/// A frame. The dots are RGB565.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u16>,
}

#[derive(Debug, Clone, Default)]
pub struct Screen {
    /// Rows of `SIDE` dots, or nothing before the first line.
    dots: Vec<u16>,
    size: (usize, usize),
    /// What each colour looks like with the contrast that is written here too.
    looks: Vec<u16>,
    contrast: u8,
}

impl Screen {
    /// The beam has passed a line of the frame.
    pub fn pass_line(&mut self, line: i32, devices: &Devices) {
        let raster = devices.crtc.raster();
        if !(raster.top..raster.bottom).contains(&line) {
            return;
        }
        let size = devices.crtc.size();
        if self.dots.is_empty() || self.size != size {
            self.size = size;
            self.dots.clear();
            self.dots.resize(SIDE * SIDE, 0);
        }
        if self.looks.is_empty() || self.contrast != devices.contrast {
            self.contrast = devices.contrast;
            self.looks.clear();
            let contrast = u32::from(devices.contrast.min(15));
            self.looks
                .extend((0..=u16::MAX).map(|color| look(color, contrast)));
        }
        let (width, height) = size;
        let line = (line - raster.top) as usize;
        // Both rows of an interlaced line are made in every frame.
        let (first, count) = match devices.crtc.rows() {
            Rows::Twice if line % 2 == 1 => return,
            Rows::Twice => (line / 2, 1),
            Rows::Once => (line, 1),
            Rows::Interlaced => (line * 2, 2),
        };
        for field in 0..count {
            let row = first + field;
            if row >= height {
                return;
            }
            let mut colors = [0; SIDE];
            draw(devices, line, row, field, &mut colors[..width]);
            let dots = &mut self.dots[row * SIDE..][..width];
            for (dot, color) in dots.iter_mut().zip(&colors) {
                *dot = self.looks[usize::from(*color)];
            }
        }
    }

    /// All rows as they were drawn last.
    pub fn picture(&mut self, crtc: &Crtc) -> Picture {
        let (width, height) = crtc.size();
        let pixels = if self.dots.is_empty() || self.size != (width, height) {
            vec![0; width * height]
        } else {
            let rows = self.dots.as_chunks::<SIDE>().0.iter().take(height);
            rows.flat_map(|row| &row[..width]).copied().collect()
        };
        Picture {
            width,
            height,
            pixels,
        }
    }
}

/// 5 bits each of green, red and blue, and a lowest bit for all three.
fn look(color: u16, contrast: u32) -> u16 {
    let part = |shift: u32| {
        let part = u32::from(color >> shift & 31) << 1 | u32::from(color & 1);
        (part * contrast / 15) as u16
    };
    let (green, red, blue) = (part(11), part(6), part(1));
    red >> 1 << 11 | green << 5 | blue >> 1
}

fn word(bytes: &[u8], at: usize) -> u16 {
    match bytes.get(at..at + 2) {
        Some(pair) => u16::from_be_bytes([pair[0], pair[1]]),
        None => 0,
    }
}

fn palette(video: &[u8], from: usize) -> [u16; 256] {
    let mut colors = [0; 256];
    let words = video.get(from..).unwrap_or_default().as_chunks::<2>().0;
    for (color, word) in colors.iter_mut().zip(words) {
        *color = u16::from_be_bytes(*word);
    }
    colors
}

/// The registers of the video controller.
struct Video {
    /// 1024 by 1024 dots, else 512 by 512.
    large: bool,
    /// Nibbles of a colour number: 1, 2 or 4.
    depth: usize,
    /// From the front, which block of the memory gives a nibble, and whether it
    /// is shown.
    blocks: [(usize, bool); 4],
    /// Lower is nearer. No two are the same.
    sprite_place: u8,
    text_place: u8,
    graphic_place: u8,
    special: u16,
    sprites: bool,
    text: bool,
}

/// Bits of the third register that make a dot special.
const WITH_BACK: u16 = 0x4000;
const SPECIAL: u16 = 0x1000;
const MIXED: u16 = 0x0800;
const BY_DOT: u16 = 0x0400;
const WITH_PAGE: u16 = 0x0200;
const WITH_TEXT: u16 = 0x0100;

impl Video {
    fn new(video: &[u8]) -> Self {
        let [mode, order, shown] = [0x400, 0x500, 0x600].map(|at| word(video, at));
        let large = mode & 4 != 0;
        let depth = match mode & 3 {
            _ if large => 1,
            0 => 1,
            1 => 2,
            _ => 4,
        };
        // Programs may not use a place twice. If one does, sprites are in front
        // of text and text is in front of graphics.
        let place = |shift: u16, last: u8| (order >> shift & 3) as u8 * 3 + last;
        Self {
            large,
            depth,
            blocks: [0, 1, 2, 3].map(|at| {
                let on = if large { 0x10 } else { 1 << at };
                (usize::from(order >> (at * 2) & 3), shown & on != 0)
            }),
            sprite_place: place(12, 0),
            text_place: place(10, 1),
            graphic_place: place(8, 2),
            special: shown & 0xFF00,
            sprites: shown & 0x40 != 0,
            text: shown & 0x20 != 0,
        }
    }

    fn has_graphics(&self) -> bool {
        self.blocks.iter().any(|(_, shown)| *shown)
    }

    fn is_special(&self) -> bool {
        self.special & WITH_BACK != 0 || self.chooses()
    }

    /// Whether the front page says which of its dots are special.
    fn chooses(&self) -> bool {
        self.special & (WITH_BACK | SPECIAL | BY_DOT) == SPECIAL | BY_DOT
    }

    /// Where the nibbles of the front page and of the next one begin, of those
    /// that are shown.
    fn pages(&self) -> (usize, Option<usize>) {
        if self.large {
            return (0, None);
        }
        let mut pages = (0..4).step_by(self.depth).filter(|first| {
            let blocks = &self.blocks[*first..][..self.depth];
            blocks.iter().any(|(_, shown)| *shown)
        });
        (pages.next().unwrap_or(0), pages.next())
    }

    /// The colour of a dot of text and sprites, which share a palette, and whether
    /// its screen is before the graphics.
    fn shared(&self, colors: &[u16; 256], sprite: u8, text: u8) -> (bool, u16) {
        let sprite = (self.sprite_place, self.sprites, sprite);
        let text = (self.text_place, self.text, text);
        let screens = if self.sprite_place < self.text_place {
            [sprite, text]
        } else {
            [text, sprite]
        };
        let shown = screens.iter().filter(|(_, on, _)| *on);
        let near = shown.clone().find(|(_, _, code)| *code != 0);
        let picked = near.or_else(|| shown.clone().next_back());
        picked.map_or((false, 0), |(place, _, code)| {
            (*place < self.graphic_place, colors[usize::from(*code)])
        })
    }
}

/// `row` is of the picture. The sprite controller counts lines by itself, from
/// `line`, and `field` tells the rows of an interlaced line apart.
fn draw(devices: &Devices, line: usize, row: usize, field: usize, out: &mut [u16]) {
    let video = Video::new(devices.video);
    let colors = palette(devices.video, 0x200);
    let mut text = [0; SIDE];
    let mut sprites = [0; SIDE];
    let mut graphic = [0; SIDE];
    let width = out.len();
    if video.text {
        draw_text(devices, row, &mut text[..width]);
    }
    // They may be on and have nothing to show.
    let control = word(devices.sprite, 0x808);
    if video.sprites && control & 0x200 != 0 && devices.crtc.has_sprites() {
        draw_sprites(devices, control, line, field, &mut sprites[..width]);
    }
    if !video.has_graphics() {
        let near = |(sprite, text): (&u8, &u8)| if *sprite != 0 { *sprite } else { *text };
        if !video.text && !video.sprites {
            return;
        }
        let (front, back) = if video.sprite_place < video.text_place {
            (&sprites, &text)
        } else {
            (&text, &sprites)
        };
        for (out, codes) in out.iter_mut().zip(front.iter().zip(back)) {
            *out = colors[usize::from(near(codes))];
        }
        return;
    }
    let mut nibbles = [[0; SIDE]; 4];
    let mut chosen = [0; SIDE];
    if !video.is_special() && draw_deep(devices, &video, row, &mut graphic[..width]) {
        lay(&video, &colors, [&sprites, &text], &graphic, out);
        return;
    }
    fetch_graphics(devices, &video, row, width, &mut nibbles);
    let pages = video.pages();
    if video.chooses() {
        // The lowest bit says which dots are meant, and no longer which colour.
        for (nibble, chosen) in nibbles[pages.0].iter_mut().zip(&mut chosen) {
            *chosen = *nibble & 1;
            *nibble &= !1;
        }
    }
    color_graphics(devices.video, &video, &nibbles, &mut graphic[..width]);
    if video.special & WITH_BACK != 0 {
        for graphic in &mut graphic[..width] {
            *graphic = mix(*graphic, colors[0]);
        }
    }
    lay(&video, &colors, [&sprites, &text], &graphic, out);
    if !video.chooses() {
        return;
    }
    let graphics = palette(devices.video, 0);
    let color_of = |first: usize, at: usize, lowest: u8| {
        let value = nibbles[first..][..video.depth].iter().rev();
        let value = value.fold(0, |all, nibble| all << 4 | u16::from(nibble[at]));
        let value = value | u16::from(lowest);
        match (video.depth, devices.video.first_chunk()) {
            (4, Some(memory)) => deep_color(memory, value),
            _ => graphics[usize::from(value & 0xFF)],
        }
    };
    for (at, out) in out.iter_mut().enumerate() {
        if chosen[at] == 0 {
            continue;
        }
        let graphic = graphic[at];
        let (in_front, color) = video.shared(&colors, sprites[at], text[at]);
        if video.special & MIXED == 0 {
            *out = if graphic != 0 { graphic } else { color };
            continue;
        }
        let mut mixed = graphic;
        if let Some(second) = pages.1.filter(|_| video.special & WITH_PAGE != 0) {
            mixed = mix(color_of(pages.0, at, 0), color_of(second, at, 1));
        }
        *out = match (in_front, color) {
            (true, 1..) => color,
            (false, _) if video.special & WITH_TEXT != 0 && (video.text || video.sprites) => {
                mix(mixed, color)
            }
            _ if mixed != 0 => mixed,
            _ => color,
        };
    }
}

/// One colour for each dot, as the priorities want it.
fn lay(
    video: &Video,
    colors: &[u16; 256],
    [sprites, text]: [&[u8; SIDE]; 2],
    graphic: &[u16; SIDE],
    out: &mut [u16],
) {
    // The front one of the two screens that share a palette.
    let ((front, front_place, front_on), (back, back_place, back_on)) = {
        let sprites = (sprites, video.sprite_place, video.sprites);
        let text = (text, video.text_place, video.text);
        if video.sprite_place < video.text_place {
            (sprites, text)
        } else {
            (text, sprites)
        }
    };
    if !front_on && !back_on {
        out.copy_from_slice(&graphic[..out.len()]);
        return;
    }
    let codes = front.iter().zip(back).zip(graphic);
    let split = front_on
        && back_on
        && front_place < video.graphic_place
        && video.graphic_place < back_place;
    if split {
        for (out, ((front, back), graphic)) in out.iter_mut().zip(codes) {
            let color = colors[usize::from(if *front != 0 { *front } else { *back })];
            *out = match (*front != 0, *graphic) {
                (false, 1..) => *graphic,
                (_, _) if color != 0 => color,
                _ => *graphic,
            };
        }
        return;
    }
    // With one of the two, its place is what counts.
    let place = if back_on { back_place } else { front_place };
    let before = place < video.graphic_place;
    for (out, ((front, back), graphic)) in out.iter_mut().zip(codes) {
        let color = colors[usize::from(if *front != 0 { *front } else { *back })];
        let (near, far) = if before {
            (color, *graphic)
        } else {
            (*graphic, color)
        };
        *out = if near != 0 { near } else { far };
    }
}

/// Eight dots of a plane, the leftmost in the lowest byte.
const SPREAD: [u64; 256] = {
    let mut spread = [0; 256];
    let mut value = 0;
    while value < 256 {
        let mut dot = 0;
        while dot < 8 {
            if value & 0x80 >> dot != 0 {
                spread[value] |= 1 << (dot * 8);
            }
            dot += 1;
        }
        value += 1;
    }
    spread
};

fn draw_text(devices: &Devices, row: usize, out: &mut [u8]) {
    const PLANE: usize = 0x2_0000;
    let left = devices.crtc.pair(0x14) as usize;
    let y = (devices.crtc.pair(0x16) as usize + row) % 1024;
    if devices.text.len() < 4 * PLANE {
        return;
    }
    let planes = [0, 1, 2, 3].map(|plane| &devices.text[plane * PLANE + y * 128..][..128]);
    let eight = |column: usize| {
        let column = column % 128;
        let dots = (0..4).fold(0, |all, plane: usize| {
            all | SPREAD[usize::from(planes[plane][column])] << plane
        });
        dots.to_le_bytes()
    };
    let (mut column, skipped) = (left / 8, left % 8);
    let head = out.len().min(8 - skipped);
    let (first, rest) = out.split_at_mut(head);
    first.copy_from_slice(&eight(column)[skipped..][..head]);
    for dots in rest.chunks_mut(8) {
        column += 1;
        dots.copy_from_slice(&eight(column)[..dots.len()]);
    }
}

/// The nibble of each place, or zeros where a place is not shown.
fn fetch_graphics(
    devices: &Devices,
    video: &Video,
    row: usize,
    width: usize,
    nibbles: &mut [[u8; SIDE]; 4],
) {
    let scroll = |register: usize| devices.crtc.pair(0x18 + register as i32 * 2) as usize;
    let line = |y: usize| {
        let row = devices.graphic.get(y % 512 * 1024..)?;
        row.first_chunk::<1024>()
    };
    let fetch = |block: usize, row: &[u8; 1024], from: usize, out: &mut [u8]| {
        let (byte, shift) = (usize::from(block < 2), block % 2 * 4);
        for (out, x) in out.iter_mut().zip(from..) {
            *out = row[x % 512 * 2 + byte] >> shift & 15;
        }
    };
    if video.large {
        let (left, y) = (scroll(0), (scroll(1) + row) % 1024);
        let Some(row) = line(y) else { return };
        let mut done = 0;
        while done < width {
            let x = (left + done) % 1024;
            let count = (512 - x % 512).min(width - done);
            let block = video.blocks[y / 512 * 2 + x / 512].0;
            fetch(block, row, x, &mut nibbles[0][done..][..count]);
            done += count;
        }
        return;
    }
    for ((block, shown), out) in video.blocks.iter().zip(nibbles) {
        let (left, y) = (scroll(block * 2), scroll(block * 2 + 1) + row);
        if let Some(row) = line(y).filter(|_| *shown) {
            fetch(*block, row, left, &mut out[..width]);
        }
    }
}

/// A value of 16 bits has a palette for each of its bytes.
fn deep_color(memory: &[u8; 512], value: u16) -> u16 {
    let [high, low] = value.to_be_bytes().map(usize::from);
    let half = |from: usize, value: usize| memory[from + value / 2 * 4 + value % 2];
    u16::from_be_bytes([half(2, high), half(0, low)])
}

/// A page of 65536 colours as nearly every program has it: all of it is shown,
/// and its blocks scroll together. Says whether it was so.
fn draw_deep(devices: &Devices, video: &Video, row: usize, out: &mut [u16]) -> bool {
    let scroll = |block: i32| {
        let at = 0x18 + block * 4;
        (devices.crtc.pair(at), devices.crtc.pair(at + 2))
    };
    // The first registers have a bit more than the others.
    let (left, top) = (scroll(0).0 & 511, scroll(0).1 & 511);
    let together = (1..4).all(|block| scroll(block) == (left, top));
    let whole = (0..4).all(|place| video.blocks[place] == (place, true));
    if video.depth != 4 || !together || !whole {
        return false;
    }
    let line = devices.graphic.get((top as usize + row) % 512 * 1024..);
    let line = line.and_then(|line| line.first_chunk::<1024>());
    let (Some(line), Some(memory)) = (line, devices.video.first_chunk()) else {
        return false;
    };
    let words = line.as_chunks::<2>().0;
    let words = words.iter().cycle().skip(left as usize);
    for (out, word) in out.iter_mut().zip(words) {
        *out = deep_color(memory, u16::from_be_bytes(*word));
    }
    true
}

fn color_graphics(
    memory: &[u8],
    video: &Video,
    [first, second, third, fourth]: &[[u8; SIDE]; 4],
    out: &mut [u16],
) {
    let places = first.iter().zip(second).zip(third).zip(fourth);
    let places = out.iter_mut().zip(places);
    if let (4, Some(memory)) = (video.depth, memory.first_chunk()) {
        for (out, (((a, b), c), d)) in places {
            *out = deep_color(memory, u16::from_be_bytes([d << 4 | c, b << 4 | a]));
        }
        return;
    }
    let colors = palette(memory, 0);
    if video.depth == 2 {
        for (out, (((a, b), c), d)) in places {
            let (near, far) = (b << 4 | a, d << 4 | c);
            *out = colors[usize::from(if near != 0 { near } else { far })];
        }
        return;
    }
    for (out, (((a, b), c), d)) in places {
        let near = if *a != 0 { a } else { b };
        let far = if *c != 0 { c } else { d };
        *out = colors[usize::from(if *near != 0 { *near } else { *far })];
    }
}

/// Half of each. The lowest bit is that of `other`.
fn mix(base: u16, other: u16) -> u16 {
    let half = |part: u16| {
        let sum = u32::from(base & part) + u32::from(other & part);
        (sum >> 1) as u16 & part
    };
    half(0xF800) | half(0x07C0) | half(0x003E) | other & 1
}

/// Sprites and the two backgrounds, as one row of colour numbers.
fn draw_sprites(devices: &Devices, control: u16, line: usize, field: usize, out: &mut [u8]) {
    let registers = |at: usize| usize::from(word(devices.sprite, at));
    let patterns = devices.sprite.get(0x820..).unwrap_or_default();
    let mode = registers(0x810);
    // The controller has its own start of the display. The registers are shorter
    // than those of the CRT controller, so only the nearest difference counts.
    let near = |difference: i32, range: i32| (difference + range / 2).rem_euclid(range) - range / 2;
    let across = near(registers(0x80C) as i32 - 4 - devices.crtc.pair(0x04), 64) * 8;
    let down = near(registers(0x80E) as i32 - devices.crtc.pair(0x0C), 256);
    let line = line as i32 - down;
    let y = match (mode & 0x10 != 0, mode >> 2 & 3) {
        (true, 0) => line.div_euclid(2),
        (true, _) | (false, 0) => line,
        (false, _) => line * 2 + field as i32,
    };
    if y < 0 {
        return;
    }
    let y = y as usize;
    let skipped = (across.max(0) as usize).min(out.len());
    let lost = across.min(0).unsigned_abs() as usize;
    let out = &mut out[skipped..];
    let large = mode & 3 != 0;

    let mut backgrounds = [[0; SIDE]; 2];
    let settings = [(0x800, 0), (0x804, 3)];
    for (background, (place, shift)) in backgrounds.iter_mut().zip(settings) {
        let setting = control >> shift;
        if setting & 1 == 0 || large && shift != 0 {
            continue;
        }
        let area = 0x4000 + usize::from(setting >> 1 & 1) * 0x2000;
        let left = registers(place) + lost;
        let y = registers(place + 2) + y;
        let out = &mut background[..out.len()];
        draw_background(patterns, area, large, left, y, out);
    }

    let mut sprites = [0; SIDE];
    let mut places = [0; SIDE];
    let mut drawn = 0;
    for sprite in devices.sprite.as_chunks::<8>().0.iter().take(128) {
        let [x, top, look, place] =
            [0, 2, 4, 6].map(|at| u16::from_be_bytes([sprite[at], sprite[at + 1]]));
        let place = place as u8 & 3;
        let inside = (y + 16).wrapping_sub(usize::from(top & 0x3FF));
        if place == 0 || inside >= 16 {
            continue;
        }
        // From the left border, which is 16 dots into the space of the sprites.
        let x = i32::from(x & 0x3FF) - 16 - lost as i32;
        if x <= -16 || x >= out.len() as i32 {
            continue;
        }
        if drawn == 32 {
            break;
        }
        drawn += 1;
        let codes = pattern(patterns, look, true, inside);
        for (at, code) in (x..).zip(codes) {
            let Ok(at) = usize::try_from(at) else {
                continue;
            };
            // The first sprite with a dot here has it.
            if at < out.len() && code != 0 && sprites[at] == 0 {
                sprites[at] = code;
                places[at] = place;
            }
        }
    }
    let [near, far] = &backgrounds;
    let backgrounds = near.iter().zip(far);
    let sprites = sprites.iter().zip(&places);
    for (out, ((near, far), (sprite, place))) in out.iter_mut().zip(backgrounds.zip(sprites)) {
        *out = match place {
            3 => *sprite,
            _ if *near != 0 => *near,
            2 => *sprite,
            _ if *far != 0 => *far,
            _ => *sprite,
        };
    }
}

/// A row of 16 or 8 dots of a pattern: colour numbers, or 0 for a dot that is
/// transparent. A small one has only the first 8.
fn pattern(patterns: &[u8], look: u16, large: bool, y: usize) -> [u8; 16] {
    let number = usize::from(look & 0xFF);
    let color = (look >> 4 & 0xF0) as u8;
    let last = if large { 15 } else { 7 };
    let y = if look & 0x8000 != 0 { last - y } else { y };
    // The left half of a large one is 16 rows, and then comes the right half.
    let at = if large { number * 128 } else { number * 32 } + y * 4;
    let half = |at: usize| match patterns.get(at..at + 4) {
        Some(bytes) => u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        None => 0,
    };
    let mut row = u64::from(half(at)) << 32;
    if large {
        row |= u64::from(half(at + 64));
    }
    let mut codes = [0; 16];
    if row == 0 {
        return codes;
    }
    for (code, x) in codes.iter_mut().zip(0..=last) {
        let x = if look & 0x4000 != 0 { last - x } else { x };
        let value = (row >> (60 - x * 4)) as u8 & 15;
        *code = if value != 0 { color | value } else { 0 };
    }
    codes
}

/// 64 by 64 patterns, round and round.
fn draw_background(
    patterns: &[u8],
    area: usize,
    large: bool,
    left: usize,
    y: usize,
    out: &mut [u8],
) {
    let side = if large { 16 } else { 8 };
    let row = area + y / side % 64 * 128;
    let (mut column, mut inside) = (left / side, left % side);
    let mut rest = out;
    while !rest.is_empty() {
        let look = word(patterns, row + column % 64 * 2);
        let codes = pattern(patterns, look, large, y % side);
        let count = (side - inside).min(rest.len());
        let (now, later) = rest.split_at_mut(count);
        now.copy_from_slice(&codes[inside..][..count]);
        (rest, inside) = (later, 0);
        column += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gvram::{Gvram, View};

    const WHITE: u16 = 0xFFFF;
    const RED: u16 = 0x07C0;
    const GREEN: u16 = 0xF800;
    const BLUE: u16 = 0x003E;

    /// Front to back: sprites, text, graphics, as the IOCS has it.
    const USUAL: u16 = 0x06E4;

    struct Machine {
        crtc: Crtc,
        video: Vec<u8>,
        sprite: Vec<u8>,
        graphic: Gvram,
        text: Vec<u8>,
        contrast: u8,
    }

    fn put(bytes: &mut [u8], at: usize, value: u16) {
        bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }

    impl Machine {
        /// 256 by 512 dots at 31.5 kHz, with a row on each line.
        fn new() -> Self {
            let mut machine = Self {
                crtc: Crtc::new(),
                video: vec![0; 0x800],
                sprite: vec![0; 0x8820],
                graphic: Gvram::new(),
                text: vec![0; 0x8_0000],
                contrast: 15,
            };
            for (register, value) in (0..).zip([45, 4, 6, 38, 567, 5, 40, 552, 27]) {
                machine.crtc(register, value);
            }
            machine.crtc(20, 0x14);
            put(&mut machine.sprite, 0x80C, 10);
            put(&mut machine.sprite, 0x80E, 40);
            put(&mut machine.sprite, 0x810, 0x14);
            machine.video(0x500, USUAL);
            machine
        }

        fn crtc(&mut self, register: u32, value: u16) {
            let at = 0x00E8_0000 + register * 2;
            for (at, byte) in (at..).zip(value.to_be_bytes()) {
                self.crtc.write(at, byte);
            }
        }

        fn video(&mut self, at: usize, value: u16) {
            put(&mut self.video, at, value);
        }

        fn graphic_color(&mut self, number: usize, color: u16) {
            self.video(number * 2, color);
        }

        fn text_color(&mut self, number: usize, color: u16) {
            self.video(0x200 + number * 2, color);
        }

        fn sprite(&mut self, at: usize, value: u16) {
            put(&mut self.sprite, at, value);
        }

        /// A word of the memory of patterns and backgrounds, from `$EB8000`.
        fn pattern(&mut self, at: usize, value: u16) {
            put(&mut self.sprite, 0x820 + at, value);
        }

        fn place(&mut self, number: usize, words: [u16; 4]) {
            for (at, value) in words.into_iter().enumerate() {
                self.sprite(number * 8 + at * 2, value);
            }
        }

        fn graphic(&mut self, view: View, at: u32, value: u16) {
            for (at, byte) in (0x00C0_0000 + at..).zip(value.to_be_bytes()) {
                self.graphic.write(view, at, byte);
            }
        }

        /// Colour 1 to 15 at a dot of the text screen.
        fn text(&mut self, x: usize, y: usize, code: u8) {
            for plane in 0..4 {
                let byte = &mut self.text[plane * 0x2_0000 + y * 128 + x / 8];
                let bit = 0x80 >> (x % 8);
                *byte = if code >> plane & 1 != 0 {
                    *byte | bit
                } else {
                    *byte & !bit
                };
            }
        }

        fn picture(&self) -> Picture {
            let mut screen = Screen::default();
            let devices = Devices {
                crtc: &self.crtc,
                video: &self.video,
                sprite: &self.sprite,
                graphic: self.graphic.words(),
                text: &self.text,
                contrast: self.contrast,
            };
            for line in -1..self.crtc.raster().lines + 1 {
                screen.pass_line(line, &devices);
            }
            screen.picture(&self.crtc)
        }

        /// The colours of dots, as they are in a palette.
        fn dots<const N: usize>(&self, places: [(usize, usize); N]) -> [u16; N] {
            let picture = self.picture();
            places.map(|(x, y)| {
                let dot = picture.pixels[y * picture.width + x];
                dot >> 11 << 6 | (dot >> 6 & 31) << 11 | (dot & 31) << 1 | dot >> 5 & 1
            })
        }
    }

    #[test]
    fn colors_have_a_common_lowest_bit_and_the_contrast_is_even() {
        assert_eq!(look(0xFFFF, 15), 0xFFFF);
        assert_eq!(look(GREEN, 15), 62 << 5);
        assert_eq!(look(RED, 15), 0xF800);
        assert_eq!(look(BLUE, 15), 0x001F);
        assert_eq!(look(1, 15), 1 << 5);
        assert_eq!(look(0xFFFF, 0), 0);
        assert_eq!(look(0xFFFF, 5), 10 << 11 | 21 << 5 | 10);
    }

    #[test]
    fn nothing_on_is_black_and_one_empty_screen_has_its_first_color() {
        let mut machine = Machine::new();
        machine.text_color(0, BLUE);
        machine.graphic_color(0, RED);
        assert_eq!(machine.dots([(0, 0)]), [0]);
        machine.video(0x600, 0x20);
        assert_eq!(machine.dots([(0, 0)]), [BLUE]);
        machine.video(0x600, 0x01);
        assert_eq!(machine.dots([(255, 511)]), [RED]);
        // Text is in front, and its first colour hides what is behind.
        machine.video(0x600, 0x21);
        assert_eq!(machine.dots([(0, 0)]), [BLUE]);
        machine.text_color(0, 0);
        assert_eq!(machine.dots([(0, 0)]), [RED]);
    }

    #[test]
    fn text_scrolls_by_dots_and_goes_round() {
        let mut machine = Machine::new();
        machine.video(0x600, 0x20);
        machine.text_color(9, GREEN);
        machine.text_color(6, RED);
        machine.text(0, 0, 9);
        machine.text(1023, 1023, 6);
        assert_eq!(machine.dots([(0, 0), (1, 0)]), [GREEN, 0]);
        for left in 1016..1024 {
            machine.crtc(10, left);
            machine.crtc(11, 1020);
            let x = 1024 - usize::from(left);
            assert_eq!(machine.dots([(x, 4), (x - 1, 3), (x, 3)]), [GREEN, RED, 0]);
        }
    }

    #[test]
    fn rows_are_doubled_or_interlaced() {
        let mut machine = Machine::new();
        machine.video(0x600, 0x20);
        machine.text_color(1, RED);
        machine.text(0, 100, 1);
        for (mode, height) in [(0x10, 256), (0x14, 512), (0x18, 1024)] {
            machine.crtc(20, mode);
            let picture = machine.picture();
            assert_eq!((picture.width, picture.height), (256, height));
            let red = picture.pixels.iter().position(|dot| *dot != 0);
            assert_eq!(red, Some(100 * 256));
        }
    }

    #[test]
    fn four_pages_follow_their_places_and_their_own_scrolling() {
        let mut machine = Machine::new();
        for (number, color) in [(1, RED), (2, GREEN), (3, BLUE), (4, WHITE)] {
            machine.graphic_color(number, color);
        }
        for page in 0..4 {
            machine.graphic(View::Nibbles, page * 0x8_0000, page as u16 + 1);
        }
        machine.video(0x600, 0x0F);
        assert_eq!(machine.dots([(0, 0)]), [RED]);
        // Page 2 is in front, and switching the front place off takes it away.
        machine.video(0x500, 0x0600 | 0b11_00_01_10);
        assert_eq!(machine.dots([(0, 0)]), [BLUE]);
        machine.video(0x600, 0x0E);
        assert_eq!(machine.dots([(0, 0)]), [GREEN]);
        machine.video(0x600, 0x0F);
        machine.crtc(16, 509);
        machine.crtc(17, 511);
        assert_eq!(machine.dots([(0, 0), (3, 1)]), [GREEN, BLUE]);
    }

    #[test]
    fn a_page_of_eight_bits_is_two_blocks() {
        let mut machine = Machine::new();
        machine.video(0x400, 1);
        machine.graphic_color(0x12, RED);
        machine.graphic_color(0x34, GREEN);
        machine.graphic_color(0x10, BLUE);
        machine.graphic(View::Bytes, 0, 0x12);
        machine.graphic(View::Bytes, 0x8_0000, 0x34);
        machine.graphic(View::Bytes, 0x8_0002, 0x34);
        machine.video(0x600, 0x0F);
        assert_eq!(machine.dots([(0, 0), (1, 0)]), [RED, GREEN]);
        machine.video(0x500, 0x064E);
        assert_eq!(machine.dots([(0, 0), (1, 0)]), [GREEN, GREEN]);
        machine.video(0x600, 0x0C);
        assert_eq!(machine.dots([(0, 0), (1, 0)]), [RED, 0]);
        // Each block scrolls by itself.
        machine.video(0x500, USUAL);
        machine.video(0x600, 0x03);
        machine.crtc(12, 1);
        assert_eq!(machine.dots([(0, 0)]), [BLUE]);
    }

    /// The example of the data book: a value of `$0101`.
    #[test]
    fn a_page_of_sixteen_bits_has_a_palette_for_each_byte() {
        let mut machine = Machine::new();
        machine.video(0x400, 3);
        machine.video(0x000, 0x3521);
        machine.video(0x002, 0x4CFF);
        machine.graphic(View::Words, 0, 0x0101);
        machine.video(0x600, 0x0F);
        assert_eq!(
            deep_color(machine.video.first_chunk().unwrap(), 0x0101),
            0xFF21
        );
        assert_eq!(
            deep_color(machine.video.first_chunk().unwrap(), 0x0001),
            0x4C21
        );
        assert_eq!(machine.dots([(0, 0), (1, 0)]), [0xFF21, 0x4C35]);
    }

    #[test]
    fn the_large_page_is_four_quarters() {
        let mut machine = Machine::new();
        machine.video(0x400, 4);
        machine.video(0x600, 0x10);
        for (number, color) in [(1, RED), (2, GREEN), (3, BLUE), (4, WHITE)] {
            machine.graphic_color(number, color);
        }
        let quarters = [(511, 511), (512, 511), (511, 512), (512, 512)];
        for (value, (x, y)) in (1..).zip(quarters) {
            machine.graphic(View::Large, y * 2048 + x * 2, value);
        }
        machine.graphic(View::Large, 0, 4);
        machine.crtc(12, 510);
        machine.crtc(13, 510);
        let near = [(1, 1), (2, 1), (1, 2), (2, 2)];
        assert_eq!(machine.dots(near), [RED, GREEN, BLUE, WHITE]);
        machine.crtc(12, 1023);
        machine.crtc(13, 1023);
        assert_eq!(machine.dots([(1, 1), (0, 0)]), [WHITE, 0]);
        machine.video(0x600, 0x0F);
        assert_eq!(machine.dots([(1, 1)]), [0]);
    }

    /// Text red, sprite green, graphics blue, all in the dot (0, 0).
    fn three_screens() -> Machine {
        let mut machine = Machine::new();
        machine.text_color(1, RED);
        machine.text_color(0x23, GREEN);
        machine.graphic_color(2, BLUE);
        machine.text(0, 0, 1);
        machine.graphic(View::Nibbles, 0, 2);
        machine.pattern(0, 0x3000);
        machine.place(0, [16, 16, 0x0200, 3]);
        machine.sprite(0x808, 0x200);
        machine.video(0x600, 0x6F);
        machine
    }

    #[test]
    fn places_order_the_three_screens() {
        let mut machine = three_screens();
        for (order, colors) in [
            (0b00_01_10, [GREEN, RED, BLUE]),
            (0b01_00_10, [RED, GREEN, BLUE]),
            (0b01_10_00, [BLUE, GREEN, RED]),
            (0b00_10_01, [GREEN, BLUE, RED]),
            (0b10_00_01, [RED, BLUE, GREEN]),
            (0b10_01_00, [BLUE, RED, GREEN]),
        ] {
            machine.video(0x500, order << 8 | 0xE4);
            let mut shown = 0x6F;
            for color in colors {
                machine.video(0x600, shown);
                assert_eq!(machine.dots([(0, 0)]), [color], "{order:06b} {shown:02X}");
                // The same by the way that looks at each dot.
                machine.video(0x600, shown | SPECIAL | BY_DOT);
                assert_eq!(machine.dots([(0, 0)]), [color]);
                shown &= match color {
                    RED => !0x20,
                    GREEN => !0x40,
                    _ => !0x0F,
                };
            }
        }
    }

    #[test]
    fn a_number_with_a_transparent_color_hides_what_shares_its_palette() {
        let mut machine = three_screens();
        machine.text_color(0x23, 0);
        // Sprites, text, graphics: the text is skipped.
        assert_eq!(machine.dots([(0, 0)]), [BLUE]);
        machine.video(0x500, 0b00_10_01 << 8 | 0xE4);
        machine.graphic_color(2, 0);
        assert_eq!(machine.dots([(0, 0)]), [0]);
        machine.video(0x600, 0x2F);
        assert_eq!(machine.dots([(0, 0)]), [RED]);
    }

    #[test]
    fn some_dots_of_the_graphics_go_to_the_front() {
        let mut machine = three_screens();
        machine.graphic(View::Nibbles, 0, 3);
        machine.graphic(View::Nibbles, 2, 2);
        machine.text(1, 0, 1);
        machine.video(0x600, 0x146F);
        // The number loses its lowest bit.
        assert_eq!(machine.dots([(0, 0), (1, 0)]), [BLUE, RED]);
        machine.video(0x600, 0x106F);
        machine.graphic_color(3, WHITE);
        assert_eq!(machine.dots([(0, 0), (1, 0)]), [GREEN, RED]);
    }

    #[test]
    fn halves_are_added_and_the_partner_has_the_lowest_bit() {
        assert_eq!(mix(0xFFFE, 0), 0x7BDE);
        assert_eq!(mix(1, 0), 0);
        assert_eq!(mix(0, 1), 1);
        assert_eq!(mix(RED, GREEN), 15 << 11 | 15 << 6);
        assert_eq!(mix(0xFFFF, 0xFFFF), 0xFFFF);
    }

    #[test]
    fn graphics_mix_with_the_text_behind_them() {
        let mut machine = three_screens();
        machine.graphic(View::Nibbles, 0, 3);
        machine.graphic(View::Nibbles, 2, 2);
        machine.text(1, 0, 1);
        machine.video(0x500, 0b10_01_00 << 8 | 0xE4);
        machine.video(0x600, 0x1D6F);
        let half = 15 << 1 | 15 << 6;
        assert_eq!(machine.dots([(0, 0), (1, 0)]), [half, BLUE]);
        // A screen before the graphics stays as it is.
        machine.video(0x500, 0b00_10_01 << 8 | 0xE4);
        assert_eq!(machine.dots([(0, 0), (1, 0)]), [GREEN, BLUE]);
        // Without a partner nothing is mixed.
        machine.video(0x500, 0b10_01_00 << 8 | 0xE4);
        machine.video(0x600, 0x1C6F);
        assert_eq!(machine.dots([(0, 0)]), [BLUE]);
    }

    #[test]
    fn two_pages_mix_with_even_and_odd_colors() {
        let mut machine = Machine::new();
        machine.graphic_color(2, BLUE);
        machine.graphic_color(4, WHITE);
        machine.graphic_color(5, RED);
        machine.graphic(View::Nibbles, 0, 3);
        machine.graphic(View::Nibbles, 0x8_0000, 4);
        machine.video(0x600, 0x1E0F);
        assert_eq!(machine.dots([(0, 0)]), [15 << 1 | 15 << 6]);
        // And then with the text.
        machine.text_color(1, GREEN);
        machine.text(0, 0, 1);
        machine.video(0x500, 0b10_01_00 << 8 | 0xE4);
        machine.video(0x600, 0x1F2F);
        assert_eq!(machine.dots([(0, 0)]), [7 << 1 | 7 << 6 | 15 << 11]);
    }

    #[test]
    fn all_graphics_mix_with_the_first_text_color() {
        let mut machine = Machine::new();
        machine.graphic_color(2, BLUE);
        machine.graphic(View::Nibbles, 0, 2);
        machine.text_color(0, RED);
        machine.video(0x600, 0x440F);
        assert_eq!(machine.dots([(0, 0), (1, 0)]), [15 << 1 | 15 << 6, 15 << 6]);
    }

    /// Pattern 1 has its number of the row in the first dot, and 15 in the last.
    fn one_sprite(look: u16) -> Machine {
        let mut machine = Machine::new();
        for color in 1..16 {
            machine.text_color(0x30 + color, color as u16 * 2);
        }
        for row in 0..16 {
            machine.pattern(0x80 + row * 4, (row as u16) << 12);
            machine.pattern(0x80 + 0x42 + row * 4, 0x000F);
        }
        machine.place(5, [16 + 10, 16 + 20, look, 3]);
        machine.sprite(0x808, 0x200);
        machine.video(0x600, 0x40);
        machine
    }

    #[test]
    fn a_sprite_is_four_blocks_and_turns_round() {
        let machine = one_sprite(0x0301);
        let places = [(10, 21), (10, 35), (25, 20), (26, 20), (10, 36), (25, 36)];
        assert_eq!(machine.dots(places), [2, 30, 30, 0, 0, 0]);
        let machine = one_sprite(0x4301);
        assert_eq!(machine.dots([(25, 21), (10, 20)]), [2, 30]);
        let machine = one_sprite(0x8301);
        assert_eq!(machine.dots([(10, 34), (10, 20), (25, 20)]), [2, 30, 30]);
        // Doubled lines are the business of the sprite controller itself.
        let mut machine = one_sprite(0x0301);
        machine.sprite(0x810, 0x10);
        assert_eq!(machine.dots([(10, 42), (10, 43), (10, 44)]), [2, 2, 4]);
        // Its display may start at another place.
        let mut machine = one_sprite(0x0301);
        machine.sprite(0x80C, 11);
        machine.sprite(0x80E, 42);
        assert_eq!(machine.dots([(18, 23)]), [2]);
        machine.sprite(0x80C, 9);
        machine.sprite(0x80E, 39);
        assert_eq!(machine.dots([(2, 20)]), [2]);
        machine.sprite(0x808, 0);
        assert_eq!(machine.dots([(2, 20)]), [0]);
    }

    #[test]
    fn a_wide_dot_clock_has_no_sprites() {
        let mut machine = one_sprite(0x0301);
        machine.crtc(20, 0x16);
        assert!(machine.picture().pixels.iter().all(|dot| *dot == 0));
    }

    #[test]
    fn sprites_leave_the_borders_and_32_are_the_most() {
        let mut machine = one_sprite(0x0301);
        for number in 0..128 {
            machine.place(number, [16 + number as u16 * 4, 16, 0x0301, 3]);
        }
        // The last dot of number n is at 4n + 15.
        let places = [(4 * 31 + 15, 0), (4 * 32 + 15, 0)];
        assert_eq!(machine.dots(places), [30, 0]);
        // One that is out of sight does not count.
        machine.place(0, [0, 16, 0x0301, 3]);
        machine.place(1, [16 + 256, 16, 0x0301, 3]);
        assert_eq!(machine.dots([(4 * 33 + 15, 0), (4 * 34 + 15, 0)]), [30, 0]);
        machine.place(2, [1, 16, 0x0301, 3]);
        assert_eq!(machine.dots([(0, 0)]), [30]);
    }

    /// Backgrounds of red and blue, and a sprite in green, everywhere.
    fn two_backgrounds() -> Machine {
        let mut machine = Machine::new();
        machine.text_color(0x11, RED);
        machine.text_color(0x21, BLUE);
        machine.text_color(0x31, GREEN);
        for at in (0..0x80).step_by(2) {
            machine.pattern(0x80 + at, 0x1111);
        }
        for at in (0..0x2000).step_by(2) {
            machine.pattern(0x4000 + at, 0x0104);
            machine.pattern(0x6000 + at, 0x0204);
        }
        machine.place(0, [16, 16, 0x0301, 0]);
        // Background 1 takes the second area.
        machine.sprite(0x808, 0x0219);
        machine.video(0x600, 0x40);
        machine
    }

    #[test]
    fn a_sprite_goes_between_the_backgrounds() {
        let mut machine = two_backgrounds();
        for (place, both, second, none) in [
            (0, RED, BLUE, 0),
            (1, RED, BLUE, GREEN),
            (2, RED, GREEN, GREEN),
            (3, GREEN, GREEN, GREEN),
        ] {
            machine.place(0, [16, 16, 0x0301, place]);
            for (control, color) in [(0x0219, both), (0x0218, second), (0x0200, none)] {
                machine.sprite(0x808, control);
                assert_eq!(machine.dots([(0, 0)]), [color], "{place} {control:04X}");
            }
        }
    }

    #[test]
    fn the_first_sprite_has_the_dot() {
        let mut machine = two_backgrounds();
        machine.text_color(0x41, WHITE);
        machine.place(1, [16, 16, 0x0401, 3]);
        machine.place(0, [24, 16, 0x0301, 3]);
        assert_eq!(machine.dots([(0, 0), (8, 0)]), [WHITE, GREEN]);
    }

    #[test]
    fn backgrounds_are_small_or_large_patterns() {
        let mut machine = Machine::new();
        machine.text_color(0x51, RED);
        // Pattern 6 of the small ones is the upper right of pattern 1.
        machine.pattern(6 * 32 + 4, 0x1000);
        machine.pattern(0x4000 + 128 + 2, 0x0506);
        machine.pattern(0x4000 + 128 + 4, 0x0501);
        machine.sprite(0x808, 0x0201);
        machine.video(0x600, 0x40);
        assert_eq!(machine.dots([(8, 9), (16, 9), (8, 8)]), [RED, 0, 0]);
        machine.sprite(0x800, 507);
        machine.sprite(0x802, 510);
        assert_eq!(machine.dots([(13, 11)]), [RED]);
        // Large ones: the second background is not shown, and a side has 1024.
        machine.sprite(0x810, 0x15);
        assert_eq!(machine.dots([(13, 11)]), [0]);
        machine.sprite(0x800, 1020);
        machine.sprite(0x802, 1023);
        assert_eq!(machine.dots([(4 + 32 + 8, 1 + 16 + 1)]), [RED]);
        machine.sprite(0x808, 0x0208);
        assert_eq!(machine.dots([(4 + 32 + 8, 1 + 16 + 1)]), [0]);
    }

    /// Numbers that no program would write do no harm.
    #[test]
    fn any_registers_draw_something() {
        let mut seed = 1u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u16
        };
        let mut machine = Machine::new();
        for at in (0..0x8820).step_by(2) {
            machine.sprite(at, next());
        }
        for at in (0..0x600).step_by(2) {
            machine.video(at, next());
        }
        for round in 0..60 {
            for register in 0..22 {
                let value = if round % 3 == 0 { 0xFFFF } else { next() };
                machine.crtc(register, value);
            }
            // Few lines, so that the test is short.
            machine.crtc(4, 60);
            machine.crtc(6, next() % 30);
            for at in [0x400, 0x500, 0x600] {
                machine.video(at, next());
            }
            for at in (0x800..0x812).step_by(2) {
                machine.sprite(at, next());
            }
            let picture = machine.picture();
            assert_eq!(picture.pixels.len(), picture.width * picture.height);
        }
    }
}
