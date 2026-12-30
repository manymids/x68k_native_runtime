//! Sylvia, the sprite engine of X68030 Serenity at `$EB7000`: up to 256
//! RGB565 pictures, scaled, turned and mirrored, blended over the finished
//! frame in the order of their Z.
//!
//! Written from `Sylvia_Sprite_Engine_Spec.md` 1.3.0 (2026-10-25, the
//! specification of manymids for its own extension), without the source of any
//! emulator. Where the specification leaves a choice, the choice is noted here:
//!
//! - A new slot is filled with its transparent colour.
//! - An explicit `CTRL_FLUSH_QUEUE` is drawn at the end of that frame, as the
//!   specification has it for the hardware (§2.4), and not at once.
//! - The angle is `angle × 2π / 65535`, as the specification says px68k has it.
//! - The register file is only the first `$30` bytes; the rest of the 4 KiB
//!   reads as 0 and takes no writes.

use xnr_types::keep;

/// Offsets of the registers.
const CONTROL: usize = 0x000;
const SPRITE_ID: usize = 0x002;
const X_POS: usize = 0x004;
const Y_POS: usize = 0x006;
const SCALE_X: usize = 0x008;
const SCALE_Y: usize = 0x00A;
const ANGLE: usize = 0x00C;
const CENTER_X: usize = 0x00E;
const CENTER_Y: usize = 0x010;
const FLAGS: usize = 0x012;
const ALPHA: usize = 0x014;
const DATA_ADDR: usize = 0x018;
const DATA_WIDTH: usize = 0x01C;
const DATA_HEIGHT: usize = 0x01E;
const TRANSPARENT: usize = 0x020;
const Z_ORDER: usize = 0x024;
const BLEND_MODE: usize = 0x02A;
const STATUS: usize = 0x02C;
/// Bytes of the register file.
const REGISTERS: usize = 0x30;

const CREATE: u8 = 0x01;
const DESTROY: u8 = 0x02;
const UPDATE: u8 = 0x04;
const DRAW: u8 = 0x08;
const CLEAR_ALL: u8 = 0x10;
const FLUSH: u8 = 0x20;
const PRESENT: u8 = 0x40;

const FLIP_X: u8 = 0x01;
const FLIP_Y: u8 = 0x02;
const ENABLE: u8 = 0x04;

const SLOTS: usize = 256;
const QUEUE: usize = 256;
const MOST_SIDE: u16 = 512;
/// The pictures come from main RAM below graphic VRAM.
const RAM_END: u32 = 0x00C0_0000;

/// One picture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Slot {
    width: u16,
    height: u16,
    transparent: u16,
    pixels: Vec<u16>,
}

keep!(Slot {
    width,
    height,
    transparent,
    pixels
});

/// A picture to be drawn, with the registers as they were.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Draw {
    id: u8,
    x: u16,
    y: u16,
    scale_x: u16,
    scale_y: u16,
    angle: u16,
    center_x: u16,
    center_y: u16,
    flags: u8,
    alpha: u8,
    blend: u8,
    z: u16,
}

keep!(Draw {
    id,
    x,
    y,
    scale_x,
    scale_y,
    angle,
    center_x,
    center_y,
    flags,
    alpha,
    blend,
    z,
});

#[derive(Debug, Clone, Default)]
pub(crate) struct Sylvia {
    registers: Vec<u8>,
    slots: Vec<Option<Slot>>,
    queue: Vec<Draw>,
    /// What `CTRL_FLUSH_QUEUE` sent to the end of this frame.
    flushed: Vec<Draw>,
    presented: Vec<Draw>,
    /// Since the first `CTRL_PRESENT`.
    presents: bool,
    /// What is drawn over the frame that ended last.
    shown: Vec<Draw>,
    /// The slot of the last `CTRL_CREATE_SPRITE`, if it was made.
    created: Option<u8>,
}

keep!(Sylvia {
    registers,
    slots,
    queue,
    flushed,
    presented,
    presents,
    shown,
    created,
});

impl Sylvia {
    pub(crate) fn new() -> Self {
        Self {
            registers: vec![0; REGISTERS],
            slots: vec![None; SLOTS],
            ..Self::default()
        }
    }

    fn byte(&self, at: usize) -> u8 {
        self.registers[at]
    }

    fn word(&self, at: usize) -> u16 {
        u16::from_be_bytes([self.registers[at], self.registers[at + 1]])
    }

    pub(crate) fn read(&self, offset: u32) -> u8 {
        let at = offset as usize;
        match at {
            STATUS => self.status(),
            _ if at < REGISTERS => self.registers[at],
            _ => 0,
        }
    }

    fn status(&self) -> u8 {
        let made = self
            .created
            .is_some_and(|id| self.slots[usize::from(id)].is_some());
        u8::from(made)
    }

    /// A byte from the guest. A write to `CONTROL` runs its commands, which
    /// read main RAM.
    pub(crate) fn write(&mut self, offset: u32, value: u8, ram: &[u8]) {
        let at = offset as usize;
        if at >= REGISTERS || at == STATUS {
            return;
        }
        self.registers[at] = value;
        if at == CONTROL {
            self.command(value, ram);
            self.registers[CONTROL] = 0;
        }
    }

    fn command(&mut self, bits: u8, ram: &[u8]) {
        let id = self.byte(SPRITE_ID);
        if bits & CREATE != 0 {
            self.create(id);
        }
        if bits & DESTROY != 0 {
            self.slots[usize::from(id)] = None;
        }
        if bits & UPDATE != 0 {
            self.update(id, ram);
        }
        if bits & DRAW != 0 {
            self.draw(id);
        }
        if bits & PRESENT != 0 {
            let mut queue = std::mem::take(&mut self.queue);
            queue.sort_by_key(|draw| draw.z);
            self.presented = queue;
            self.presents = true;
        }
        if bits & FLUSH != 0 && !self.presents {
            let queue = std::mem::take(&mut self.queue);
            self.flushed.extend(queue);
        }
        if bits & CLEAR_ALL != 0 {
            *self = Self {
                shown: std::mem::take(&mut self.shown),
                ..Self::new()
            };
        }
    }

    fn size(&self) -> Option<(u16, u16)> {
        let (width, height) = (self.word(DATA_WIDTH), self.word(DATA_HEIGHT));
        let fits = |side: u16| (1..=MOST_SIDE).contains(&side);
        (fits(width) && fits(height)).then_some((width, height))
    }

    fn create(&mut self, id: u8) {
        let Some((width, height)) = self.size() else {
            self.created = None;
            return;
        };
        let transparent = self.word(TRANSPARENT);
        let slot = &mut self.slots[usize::from(id)];
        match slot {
            Some(old) if (old.width, old.height) == (width, height) => {
                old.transparent = transparent;
            }
            _ => *slot = Some(blank(width, height, transparent)),
        }
        self.created = Some(id);
    }

    fn update(&mut self, id: u8, ram: &[u8]) {
        let Some((width, height)) = self.size() else {
            return;
        };
        let Some(slot) = self.slots[usize::from(id)].as_mut() else {
            return;
        };
        let address = u32::from_be_bytes([
            0,
            self.registers[DATA_ADDR],
            self.registers[DATA_ADDR + 1],
            self.registers[DATA_ADDR + 2],
        ]);
        let bytes = u32::from(width) * u32::from(height) * 2;
        if address & 1 != 0 || address + bytes > RAM_END {
            return;
        }
        if (slot.width, slot.height) != (width, height) {
            *slot = blank(width, height, slot.transparent);
        }
        let start = address as usize;
        for (index, pixel) in slot.pixels.iter_mut().enumerate() {
            let at = start + index * 2;
            let pair = ram.get(at..at + 2).unwrap_or(&[0, 0]);
            *pixel = u16::from_be_bytes([pair[0], pair[1]]);
        }
    }

    fn draw(&mut self, id: u8) {
        let enabled = self.byte(FLAGS) & ENABLE != 0;
        let made = self.slots[usize::from(id)].is_some();
        if !enabled || !made || self.queue.len() >= QUEUE {
            return;
        }
        self.queue.push(Draw {
            id,
            x: self.word(X_POS),
            y: self.word(Y_POS),
            scale_x: self.word(SCALE_X),
            scale_y: self.word(SCALE_Y),
            angle: self.word(ANGLE),
            center_x: self.word(CENTER_X),
            center_y: self.word(CENTER_Y),
            flags: self.byte(FLAGS),
            alpha: self.byte(ALPHA),
            blend: self.byte(BLEND_MODE),
            z: self.word(Z_ORDER),
        });
    }

    /// The beam has finished a frame: what is drawn over it from now on.
    pub(crate) fn end_frame(&mut self) {
        self.shown = if self.presents {
            self.flushed.clear();
            self.presented.clone()
        } else {
            let mut shown = std::mem::take(&mut self.flushed);
            shown.append(&mut self.queue);
            // Stable: the same Z in the order of the requests.
            shown.sort_by_key(|draw| draw.z);
            shown
        };
    }

    /// Whether anything is drawn over the frame.
    pub(crate) fn shows(&self) -> bool {
        !self.shown.is_empty()
    }

    /// Draw over a frame of `width` by `height` RGB565 dots.
    pub(crate) fn paint(&self, pixels: &mut [u16], width: usize, height: usize) {
        for draw in &self.shown {
            if let Some(slot) = &self.slots[usize::from(draw.id)] {
                paint_one(draw, slot, pixels, width, height);
            }
        }
    }
}

fn blank(width: u16, height: u16, transparent: u16) -> Slot {
    Slot {
        width,
        height,
        transparent,
        pixels: vec![transparent; usize::from(width) * usize::from(height)],
    }
}

/// 8.8 fixed point, with 0 as 1.0.
fn scale(raw: u16) -> f32 {
    if raw == 0 {
        1.0
    } else {
        f32::from(raw) / 256.0
    }
}

fn paint_one(draw: &Draw, slot: &Slot, pixels: &mut [u16], width: usize, height: usize) {
    if draw.alpha == 0 {
        return;
    }
    let plain = draw.angle == 0
        && draw.flags & (FLIP_X | FLIP_Y) == 0
        && draw.alpha == 255
        && draw.blend == 0;
    let mut put = |x: i64, y: i64, src: u16| {
        if x < 0 || y < 0 || x >= width as i64 || y >= height as i64 || src == slot.transparent {
            return;
        }
        let at = y as usize * width + x as usize;
        pixels[at] = blend(src, pixels[at], draw.alpha, draw.blend);
    };
    let (sx, sy) = (scale(draw.scale_x), scale(draw.scale_y));
    let (tw, th) = (i64::from(slot.width), i64::from(slot.height));
    let (x_pos, y_pos) = (i64::from(draw.x as i16), i64::from(draw.y as i16));
    let (cx, cy) = (i64::from(draw.center_x), i64::from(draw.center_y));
    if plain {
        // The fast and the scaled paths: each axis on its own.
        let left = x_pos + cx - (cx as f32 * sx) as i64;
        let top = y_pos + cy - (cy as f32 * sy) as i64;
        let (wide, high) = ((tw as f32 * sx) as i64, (th as f32 * sy) as i64);
        if wide <= 0 || high <= 0 {
            return;
        }
        let (step_u, step_v) = ((tw << 16) / wide, (th << 16) / high);
        for row in 0..high {
            let v = ((row * step_v) >> 16).min(th - 1);
            for col in 0..wide {
                let u = ((col * step_u) >> 16).min(tw - 1);
                let src = slot.pixels[(v * tw + u) as usize];
                put(left + col, top + row, src);
            }
        }
        return;
    }
    // The full path: each dot of the screen back to the picture.
    let theta = f32::from(draw.angle) * std::f32::consts::TAU / 65535.0;
    let (sin, cos) = theta.sin_cos();
    let fx = if draw.flags & FLIP_X != 0 { -1.0 } else { 1.0 };
    let fy = if draw.flags & FLIP_Y != 0 { -1.0 } else { 1.0 };
    let (a, b) = (cos / sx * fx, sin / sx * fx);
    let (c, d) = (-sin / sy * fy, cos / sy * fy);
    if ![a, b, c, d].iter().all(|value| value.is_finite()) {
        return;
    }
    // The corners of the picture on the screen.
    let forward = |u: f32, v: f32| {
        let (du, dv) = (u - cx as f32, v - cy as f32);
        let x = cos * sx * fx * du - sin * sy * fy * dv;
        let y = sin * sx * fx * du + cos * sy * fy * dv;
        (x + (x_pos + cx) as f32, y + (y_pos + cy) as f32)
    };
    let corners = [
        forward(0.0, 0.0),
        forward(tw as f32, 0.0),
        forward(0.0, th as f32),
        forward(tw as f32, th as f32),
    ];
    let low = |pick: fn(&(f32, f32)) -> f32| {
        corners
            .iter()
            .map(pick)
            .fold(f32::INFINITY, f32::min)
            .floor() as i64
    };
    let high = |pick: fn(&(f32, f32)) -> f32| {
        corners
            .iter()
            .map(pick)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil() as i64
    };
    let x0 = low(|corner| corner.0).max(0);
    let y0 = low(|corner| corner.1).max(0);
    let x1 = high(|corner| corner.0).min(width as i64 - 1);
    let y1 = high(|corner| corner.1).min(height as i64 - 1);
    // 16.16: the first dot of each line once, then A and C a dot at a time.
    let fixed = |value: f32| (value * 65536.0) as i64;
    let (a, b, c, d) = (fixed(a), fixed(b), fixed(c), fixed(d));
    let (dx0, dy0) = (x0 - x_pos - cx, y0 - y_pos - cy);
    let u0 = a * dx0 + b * dy0 + (cx << 16);
    let v0 = c * dx0 + d * dy0 + (cy << 16);
    for y in y0..=y1 {
        let row = y - y0;
        let (mut u, mut v) = (u0 + b * row, v0 + d * row);
        for x in x0..=x1 {
            let (ui, vi) = (u >> 16, v >> 16);
            if (0..tw).contains(&ui) && (0..th).contains(&vi) {
                put(x, y, slot.pixels[(vi * tw + ui) as usize]);
            }
            u += a;
            v += c;
        }
    }
}

/// One RGB565 dot over another: normal, add, subtract or multiply, and then
/// `alpha` of that over what was there. Out of range is normal.
fn blend(src: u16, dst: u16, alpha: u8, mode: u8) -> u16 {
    if alpha == 255 && mode == 0 {
        return src;
    }
    let alpha = u32::from(alpha);
    let channel = |shift: u32, most: u32| {
        let s = u32::from(src) >> shift & most;
        let d = u32::from(dst) >> shift & most;
        let made = match mode {
            1 => (s + d).min(most),
            2 => d.saturating_sub(s),
            3 => s * d / most,
            _ => s,
        };
        ((made * alpha + d * (255 - alpha)) / 255) << shift
    };
    (channel(11, 31) | channel(5, 63) | channel(0, 31)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ram_with(at: usize, pixels: &[u16]) -> Vec<u8> {
        let mut ram = vec![0; 0x2_0000];
        for (index, pixel) in pixels.iter().enumerate() {
            ram[at + index * 2..at + index * 2 + 2].copy_from_slice(&pixel.to_be_bytes());
        }
        ram
    }

    fn set_word(sylvia: &mut Sylvia, at: usize, value: u16, ram: &[u8]) {
        let [high, low] = value.to_be_bytes();
        sylvia.write(at as u32, high, ram);
        sylvia.write(at as u32 + 1, low, ram);
    }

    /// A 2×2 picture in slot 3 from `$1000`: red, green, blue, and the key.
    fn made() -> (Sylvia, Vec<u8>) {
        let ram = ram_with(0x1000, &[0xF800, 0x07E0, 0x001F, 0x1234]);
        let mut sylvia = Sylvia::new();
        sylvia.write(SPRITE_ID as u32, 3, &ram);
        set_word(&mut sylvia, DATA_WIDTH, 2, &ram);
        set_word(&mut sylvia, DATA_HEIGHT, 2, &ram);
        set_word(&mut sylvia, TRANSPARENT, 0x1234, &ram);
        sylvia.write(CONTROL as u32, CREATE, &ram);
        sylvia.write(DATA_ADDR as u32, 0x00, &ram);
        sylvia.write(DATA_ADDR as u32 + 1, 0x10, &ram);
        sylvia.write(DATA_ADDR as u32 + 2, 0x00, &ram);
        sylvia.write(CONTROL as u32, UPDATE, &ram);
        (sylvia, ram)
    }

    fn queue(sylvia: &mut Sylvia, ram: &[u8], x: u16, y: u16, alpha: u8, z: u16) {
        set_word(sylvia, X_POS, x, ram);
        set_word(sylvia, Y_POS, y, ram);
        sylvia.write(ALPHA as u32, alpha, ram);
        set_word(sylvia, Z_ORDER, z, ram);
        sylvia.write(FLAGS as u32, ENABLE, ram);
        sylvia.write(CONTROL as u32, DRAW, ram);
    }

    #[test]
    fn a_made_slot_shows_in_the_status_and_the_command_clears() {
        let (mut sylvia, ram) = made();
        assert_eq!(sylvia.read(STATUS as u32), 1);
        assert_eq!(sylvia.read(CONTROL as u32), 0);
        sylvia.write(CONTROL as u32, DESTROY, &ram);
        assert_eq!(sylvia.read(STATUS as u32), 0);
    }

    #[test]
    fn a_size_out_of_range_makes_no_slot() {
        let (mut sylvia, ram) = made();
        set_word(&mut sylvia, DATA_WIDTH, 513, &ram);
        sylvia.write(SPRITE_ID as u32, 4, &ram);
        sylvia.write(CONTROL as u32, CREATE, &ram);
        assert_eq!(sylvia.read(STATUS as u32), 0);
        assert!(sylvia.slots[4].is_none());
    }

    #[test]
    fn the_fast_path_copies_all_but_the_key() {
        let (mut sylvia, ram) = made();
        queue(&mut sylvia, &ram, 1, 1, 255, 0);
        sylvia.end_frame();
        let mut frame = vec![0x5555; 16];
        sylvia.paint(&mut frame, 4, 4);
        assert_eq!(&frame[5..7], &[0xF800, 0x07E0]);
        assert_eq!(&frame[9..11], &[0x001F, 0x5555]);
        assert_eq!(frame[0], 0x5555);
    }

    #[test]
    fn without_present_the_queue_is_drawn_once() {
        let (mut sylvia, ram) = made();
        queue(&mut sylvia, &ram, 0, 0, 255, 0);
        sylvia.end_frame();
        assert!(sylvia.shows());
        sylvia.end_frame();
        assert!(!sylvia.shows());
    }

    #[test]
    fn with_present_the_frame_comes_again_until_the_next() {
        let (mut sylvia, ram) = made();
        queue(&mut sylvia, &ram, 0, 0, 255, 0);
        sylvia.write(CONTROL as u32, PRESENT, &ram);
        sylvia.end_frame();
        sylvia.end_frame();
        assert_eq!(sylvia.shown.len(), 1);
        sylvia.write(CONTROL as u32, PRESENT, &ram);
        sylvia.end_frame();
        assert!(!sylvia.shows());
    }

    #[test]
    fn the_larger_z_is_drawn_last() {
        let (mut sylvia, ram) = made();
        queue(&mut sylvia, &ram, 0, 0, 255, 9);
        queue(&mut sylvia, &ram, 1, 0, 255, 2);
        sylvia.end_frame();
        let mut frame = vec![0; 16];
        sylvia.paint(&mut frame, 4, 4);
        // The one at z 9 covers (1, 0) with its green.
        assert_eq!(frame[1], 0x07E0);
    }

    #[test]
    fn clear_all_forgets_everything() {
        let (mut sylvia, ram) = made();
        queue(&mut sylvia, &ram, 0, 0, 255, 0);
        sylvia.write(CONTROL as u32, CLEAR_ALL, &ram);
        assert!(sylvia.slots.iter().all(Option::is_none));
        assert!(sylvia.queue.is_empty());
        assert!(sylvia.registers.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn a_mirrored_picture_takes_the_full_path() {
        let (mut sylvia, ram) = made();
        set_word(&mut sylvia, CENTER_X, 1, &ram);
        set_word(&mut sylvia, CENTER_Y, 1, &ram);
        set_word(&mut sylvia, X_POS, 0, &ram);
        set_word(&mut sylvia, Y_POS, 0, &ram);
        sylvia.write(ALPHA as u32, 255, &ram);
        sylvia.write(FLAGS as u32, ENABLE | FLIP_X, &ram);
        sylvia.write(CONTROL as u32, DRAW, &ram);
        sylvia.end_frame();
        let mut frame = vec![0; 16];
        sylvia.paint(&mut frame, 4, 4);
        // Mirrored about x = 1, each dot sampled at its top left corner: the
        // picture comes one dot to the right, green then red, the key then blue.
        assert_eq!(&frame[..3], &[0, 0x07E0, 0xF800], "{frame:04X?}");
        assert_eq!(&frame[4..7], &[0, 0, 0x001F], "{frame:04X?}");
    }

    #[test]
    fn a_half_turn_puts_red_at_the_bottom_right() {
        let (mut sylvia, ram) = made();
        set_word(&mut sylvia, CENTER_X, 1, &ram);
        set_word(&mut sylvia, CENTER_Y, 1, &ram);
        set_word(&mut sylvia, ANGLE, 0x8000, &ram);
        queue(&mut sylvia, &ram, 1, 1, 255, 0);
        sylvia.end_frame();
        let mut frame = vec![0; 16];
        sylvia.paint(&mut frame, 4, 4);
        // 0x8000 is a little more than half of 0xFFFF, so a dot that falls on
        // the edge of a texel may go either way: only where red is, is sure.
        let red: Vec<_> = (0..16).filter(|at| frame[*at] == 0xF800).collect();
        assert!(
            !red.is_empty() && red.iter().all(|at| at / 4 >= 2 && at % 4 >= 2),
            "{frame:04X?}"
        );
    }

    #[test]
    fn twice_as_large_is_four_dots_a_texel() {
        let (mut sylvia, ram) = made();
        set_word(&mut sylvia, SCALE_X, 0x200, &ram);
        set_word(&mut sylvia, SCALE_Y, 0x200, &ram);
        queue(&mut sylvia, &ram, 0, 0, 255, 0);
        sylvia.end_frame();
        let mut frame = vec![0; 16];
        sylvia.paint(&mut frame, 4, 4);
        assert_eq!(&frame[..4], &[0xF800, 0xF800, 0x07E0, 0x07E0]);
        assert_eq!(&frame[4..8], &[0xF800, 0xF800, 0x07E0, 0x07E0]);
    }

    #[test]
    fn the_blends_follow_their_formulas() {
        assert_eq!(blend(0xF800, 0x001F, 255, 0), 0xF800);
        assert_eq!(blend(0xF800, 0x0000, 0, 0), 0x0000);
        // Half of full red over black: 31 × 128 / 255 = 15.
        assert_eq!(blend(0xF800, 0x0000, 128, 0) >> 11, 15);
        assert_eq!(blend(0x8410, 0x8410, 255, 1), 31 << 11 | 63 << 5 | 31);
        assert_eq!(blend(0x8410, 0x8410, 255, 2), 0);
        assert_eq!(blend(0xFFFF, 0x8410, 255, 3), 0x8410);
    }
}
