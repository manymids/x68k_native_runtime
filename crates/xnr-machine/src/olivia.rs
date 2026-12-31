//! Olivia, the 3D engine of X68030 Serenity at `$EB5000`. The guest leaves
//! models, matrices and lists in its RAM and gives their addresses; Olivia
//! moves, lights, clips and fills the polygons over the finished frame, under
//! Sylvia's sprites.
//!
//! Written from part 1 of `Olivia_Polygon_Engine_Spec.md` 3.1.0 (2026-10-25,
//! the specification of manymids for its own extension), without the source of
//! any emulator. Where the specification leaves a choice, the choice is noted
//! here:
//!
//! - The sine table has 4,096 entries of `sin × 65536`, rounded.
//! - The rotations are the usual right-handed ones: `Rx` turns Y towards Z,
//!   `Ry` turns Z towards X, `Rz` turns X towards Y.
//! - Fog moves each channel `t / 255` of the way to the fog colour.
//! - The depth of a span is in 16.16, with a step of `Δdepth × 65536 / Δx`.
//! - `REG_TIME_US` is the virtual time of the machine, not frames counted.
//! - An explicit `FLUSH` draws nothing at once: the frame is drawn at its end.
//! - The bounding boxes of `REG_DEBUG` bit 1 are not drawn.
//! - The Z buffer is as large as the frame, not a fixed 800 × 600.

use xnr_types::keep;

const CMD: usize = 0x000;
const STATUS: usize = 0x002;
const ARG_ADDR: usize = 0x004;
const ARG_COUNT: usize = 0x008;
const MODEL_ID: usize = 0x00A;
const MAT_DST: usize = 0x00C;
const MAT_SRC: usize = 0x00D;
const ANGLE_X: usize = 0x00E;
const TX: usize = 0x014;
const SCALE: usize = 0x020;
const VP_CX: usize = 0x022;
const VP_CY: usize = 0x024;
const VP_DIST: usize = 0x026;
const VP_W: usize = 0x028;
const VP_H: usize = 0x02A;
const NEAR: usize = 0x02C;
const FAR: usize = 0x030;
const LIGHT_X: usize = 0x034;
const LIGHT_AMB: usize = 0x03A;
const FOG_COLOR: usize = 0x03C;
const CLEAR_COLOR: usize = 0x03E;
const FLAGS: usize = 0x040;
const GLOBAL_ALPHA: usize = 0x042;
const BLEND_MODE: usize = 0x043;
const POLY_COUNT: usize = 0x044;
const PIXEL_COUNT: usize = 0x048;
const VP_X: usize = 0x04C;
const VP_Y: usize = 0x04E;
const COLOR_MOD: usize = 0x050;
const FOG_NEAR: usize = 0x054;
const ARG_ADDR2: usize = 0x058;
const TIME_US: usize = 0x05C;
const DEBUG: usize = 0x060;
const REGISTERS: usize = 0x1000;

const OK: u16 = 0x0001;
const OVERFLOW: u16 = 0x0002;
const BADARG: u16 = 0x0004;

/// Bits of `REG_FLAGS`.
const Z_ON: u16 = 0x0002;
const ALL_WIRE: u16 = 0x0008;

/// Bits of a polygon in the queue.
const ADD: u8 = 0x01;
const WIRE: u8 = 0x02;
const NO_Z_TEST: u8 = 0x04;
const NO_Z_WRITE: u8 = 0x08;

const MODELS: usize = 128;
const MOST_VERTICES: u16 = 1024;
const MOST_FACES: u16 = 1024;
const MATRICES: usize = 16;
const QUEUE: usize = 2048;
const MOST_POINTS: u16 = 2048;
/// Vertices of a polygon after the near plane has cut it.
const CORNERS: usize = 8;
const MODEL_MAGIC: u32 = 0x4E33_444D;
const RAM_END: u32 = 0x00C0_0000;
const ONE: i32 = 1 << 16;
const DEEPEST: u32 = (1 << 24) - 1;
/// Projected dots stop at ±2^20.
const FAR_DOT: i64 = 1 << 20;
/// What `XFORM_POINTS` gives stops at ±16000.
const FAR_POINT: i64 = 16_000;

/// A 3×4 matrix of 16.16, by rows: the turn, then the move.
type Matrix = [i32; 12];

const IDENTITY: Matrix = [ONE, 0, 0, 0, 0, ONE, 0, 0, 0, 0, ONE, 0];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Face {
    corners: u8,
    flags: u8,
    color: u16,
    index: [u16; 4],
}

keep!(Face {
    corners,
    flags,
    color,
    index
});

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Model {
    /// x, y and z of each vertex, in whole units of the model.
    vertices: Vec<i32>,
    faces: Vec<Face>,
    /// Bit 0: both sides are seen.
    flags: u16,
}

keep!(Model {
    vertices,
    faces,
    flags
});

/// A polygon on the screen, ready to be filled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Poly {
    count: u8,
    x: [i32; CORNERS],
    y: [i32; CORNERS],
    depth: [u32; CORNERS],
    color: u16,
    alpha: u8,
    flags: u8,
}

keep!(Poly {
    count,
    x,
    y,
    depth,
    color,
    alpha,
    flags
});

/// What a frame draws.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Frame {
    polys: Vec<Poly>,
    /// x, y, width and height.
    viewport: [i32; 4],
    /// The colour of a `CLEAR`, if the frame began with one.
    clear: Option<u16>,
    z: bool,
}

keep!(Frame {
    polys,
    viewport,
    clear,
    z
});

/// The settings that shape what is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Scene {
    matrices: [Matrix; MATRICES],
    view: u8,
    center: [i32; 2],
    /// 8.8 dots.
    distance: u32,
    /// 16.16.
    near: i32,
    /// Q1.14, as given; made of length 1 when used.
    light: [i32; 3],
    ambient: u8,
    fog_color: u16,
    fog_near: i32,
    fog_far: i32,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            matrices: [IDENTITY; MATRICES],
            view: 0,
            center: [128, 128],
            distance: 256,
            near: ONE,
            light: [0, -11585, -11585],
            ambient: 80,
            fog_color: 0,
            fog_near: 0,
            fog_far: 0,
        }
    }
}

keep!(Scene {
    matrices,
    view,
    center,
    distance,
    near,
    light,
    ambient,
    fog_color,
    fog_near,
    fog_far,
});

#[derive(Debug, Clone, Default)]
pub(crate) struct Olivia {
    registers: Vec<u8>,
    scene: Scene,
    models: Vec<Option<Model>>,
    /// The frame that is being made.
    making: Frame,
    presented: Frame,
    presents: bool,
    /// What is drawn over the frame that ended last.
    shown: Option<Frame>,
}

keep!(Olivia {
    registers,
    scene,
    models,
    making,
    presented,
    presents,
    shown
});

/// Guest RAM, as the engine reads and writes it.
pub(crate) struct Memory<'a> {
    pub ram: &'a mut [u8],
    /// Virtual microseconds since the machine began.
    pub now_us: u64,
}

impl Memory<'_> {
    /// Whether `count` bytes from `address` are all in main RAM.
    fn holds(&self, address: u32, count: u32) -> bool {
        address & 1 == 0
            && address
                .checked_add(count)
                .is_some_and(|end| end <= RAM_END && end as usize <= self.ram.len())
    }

    fn u16(&self, address: u32) -> u16 {
        let at = address as usize;
        u16::from_be_bytes([self.ram[at], self.ram[at + 1]])
    }

    fn i16(&self, address: u32) -> i32 {
        i32::from(self.u16(address) as i16)
    }

    fn u32(&self, address: u32) -> u32 {
        u32::from(self.u16(address)) << 16 | u32::from(self.u16(address + 2))
    }

    fn i32(&self, address: u32) -> i32 {
        self.u32(address) as i32
    }

    fn put_u16(&mut self, address: u32, value: u16) {
        let at = address as usize;
        self.ram[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }

    fn put_u32(&mut self, address: u32, value: u32) {
        let at = address as usize;
        self.ram[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }
}

impl Olivia {
    pub(crate) fn new() -> Self {
        let mut olivia = Self {
            registers: vec![0; REGISTERS],
            models: vec![None; MODELS],
            ..Self::default()
        };
        olivia.set_word(VP_W, 256);
        olivia.set_word(VP_H, 256);
        olivia.set_word(COLOR_MOD, 0xFFFF);
        olivia.set_word(FLAGS, Z_ON);
        olivia.making.viewport = [0, 0, 256, 256];
        olivia.making.z = true;
        olivia.presented = olivia.making.clone();
        olivia
    }

    fn byte(&self, at: usize) -> u8 {
        self.registers[at]
    }

    fn word(&self, at: usize) -> u16 {
        u16::from_be_bytes([self.registers[at], self.registers[at + 1]])
    }

    fn long(&self, at: usize) -> u32 {
        u32::from(self.word(at)) << 16 | u32::from(self.word(at + 2))
    }

    fn set_word(&mut self, at: usize, value: u16) {
        self.registers[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }

    fn set_long(&mut self, at: usize, value: u32) {
        self.registers[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn status(&mut self, value: u16) {
        self.set_word(STATUS, value);
    }

    pub(crate) fn read(&self, offset: u32) -> u8 {
        self.registers.get(offset as usize).copied().unwrap_or(0xFF)
    }

    pub(crate) fn write(&mut self, offset: u32, value: u8, memory: &mut Memory) {
        let at = offset as usize;
        let read_only = (STATUS..STATUS + 2).contains(&at)
            || (POLY_COUNT..PIXEL_COUNT + 4).contains(&at)
            || (TIME_US..TIME_US + 4).contains(&at);
        if at >= REGISTERS || read_only {
            return;
        }
        self.registers[at] = value;
        if at == CMD {
            self.command(value, memory);
            self.registers[CMD] = 0;
        }
    }

    fn command(&mut self, command: u8, memory: &mut Memory) {
        let dst = usize::from(self.byte(MAT_DST));
        match command {
            0x00 => {}
            0x01 => self.upload(memory),
            0x02 => {
                let id = usize::from(self.byte(MODEL_ID));
                if let Some(model) = self.models.get_mut(id) {
                    *model = None;
                }
            }
            0x10 => {
                if let Some(matrix) = self.scene.matrices.get_mut(dst) {
                    *matrix = IDENTITY;
                }
            }
            0x11 => {
                let address = self.long(ARG_ADDR);
                if dst < MATRICES && memory.holds(address, 48) {
                    let matrix = &mut self.scene.matrices[dst];
                    for (index, cell) in matrix.iter_mut().enumerate() {
                        *cell = memory.i32(address + index as u32 * 4);
                    }
                    self.status(OK);
                } else {
                    self.status(BADARG);
                }
            }
            0x12 => {
                let address = self.long(ARG_ADDR);
                if dst < MATRICES && memory.holds(address, 48) {
                    for (index, cell) in self.scene.matrices[dst].iter().enumerate() {
                        memory.put_u32(address + index as u32 * 4, *cell as u32);
                    }
                    self.status(OK);
                } else {
                    self.status(BADARG);
                }
            }
            0x13 => {
                let src = usize::from(self.byte(MAT_SRC));
                if dst < MATRICES && src < MATRICES {
                    let matrices = &mut self.scene.matrices;
                    matrices[dst] = multiply(&matrices[dst], &matrices[src]);
                }
            }
            0x14 => {
                let angles = [0, 2, 4].map(|step| self.word(ANGLE_X + step));
                let moved = [0, 4, 8].map(|step| self.long(TX + step) as i32);
                let scale = self.word(SCALE);
                if let Some(matrix) = self.scene.matrices.get_mut(dst) {
                    *matrix = trs(angles, moved, scale);
                }
                self.status(OK);
            }
            0x15 => {
                let address = self.long(ARG_ADDR);
                if dst < MATRICES && memory.holds(address, 36) {
                    let at = |index: u32| f64::from(memory.i32(address + index * 4)) / 65536.0;
                    let points = [0, 3, 6].map(|first| [at(first), at(first + 1), at(first + 2)]);
                    self.scene.matrices[dst] = look_at(points[0], points[1], points[2]);
                    self.status(OK);
                } else {
                    self.status(BADARG);
                }
            }
            0x16 => {
                if dst < MATRICES {
                    self.scene.view = dst as u8;
                }
            }
            0x17 => {
                let center = [VP_CX, VP_CY].map(|at| i32::from(self.word(at)));
                let distance = match self.word(VP_DIST) {
                    0 => 256,
                    distance => u32::from(distance),
                };
                let near = (self.long(NEAR) as i32).max(1);
                let scene = &mut self.scene;
                (scene.center, scene.distance, scene.near) = (center, distance, near);
                self.status(OK);
            }
            0x18 => {
                self.scene.light =
                    [0, 2, 4].map(|step| i32::from(self.word(LIGHT_X + step) as i16));
                self.scene.ambient = self.byte(LIGHT_AMB);
                self.status(OK);
            }
            0x19 => {
                self.scene.fog_color = self.word(FOG_COLOR);
                self.scene.fog_near = self.long(FOG_NEAR) as i32;
                self.scene.fog_far = self.long(FAR) as i32;
                self.status(OK);
            }
            0x20 => self.transform_points(memory),
            0x30 => {
                let matrix = self.scene.matrices.get(dst).copied().unwrap_or(IDENTITY);
                let style = self.style(self.word(COLOR_MOD), 0, 0);
                let full = self.draw_model(usize::from(self.byte(MODEL_ID)), &matrix, style);
                self.status(if full { OVERFLOW } else { OK });
            }
            0x31 => self.draw_list(memory),
            0x32 => self.draw_prims(memory),
            0x40 => {
                let viewport = [VP_X, VP_Y, VP_W, VP_H].map(|at| i32::from(self.word(at)));
                self.making = Frame {
                    polys: Vec::new(),
                    viewport,
                    clear: Some(self.word(CLEAR_COLOR)),
                    z: self.word(FLAGS) & Z_ON != 0,
                };
                self.status(OK);
            }
            0x41 => {
                self.presented = self.making.clone();
                self.making.polys.clear();
                self.making.clear = None;
                self.presents = true;
                self.status(OK);
            }
            0x42 => {}
            0x43 => {
                let now = memory.now_us as u32;
                self.set_long(TIME_US, now);
            }
            _ => self.status(BADARG),
        }
    }

    fn upload(&mut self, memory: &Memory) {
        let id = usize::from(self.byte(MODEL_ID));
        if id >= MODELS {
            return;
        }
        match read_model(memory, self.long(ARG_ADDR)) {
            Some(model) => {
                self.models[id] = Some(model);
                self.status(OK);
            }
            None => self.status(BADARG),
        }
    }

    /// The flags, colour and alpha of what is drawn, from the registers and
    /// what an item adds.
    fn style(&self, color_mod: u16, alpha: u8, flags: u8) -> Style {
        let global = match self.byte(GLOBAL_ALPHA) {
            0 => 255,
            alpha => alpha,
        };
        let mut bits = flags;
        if self.byte(BLEND_MODE) == 1 {
            bits |= ADD;
        }
        if self.word(FLAGS) & ALL_WIRE != 0 || self.word(DEBUG) & 1 != 0 {
            bits |= WIRE;
        }
        Style {
            color_mod,
            alpha: if alpha == 0 { global } else { alpha },
            flags: bits,
        }
    }

    /// Whether the queue was full before the list ended.
    fn draw_list(&mut self, memory: &Memory) {
        let (address, count) = (self.long(ARG_ADDR), u32::from(self.word(ARG_COUNT)));
        if !memory.holds(address, count * 28) {
            self.status(BADARG);
            return;
        }
        for index in 0..count {
            let at = address + index * 28;
            let flags = memory.u16(at + 2);
            if flags & 1 == 0 {
                continue;
            }
            if self.making.polys.len() >= QUEUE {
                self.status(OVERFLOW);
                return;
            }
            let angles = [4, 6, 8].map(|step| memory.u16(at + step));
            let moved = [12, 16, 20].map(|step| memory.i32(at + step));
            let matrix = trs(angles, moved, memory.u16(at + 10));
            let mut bits = 0;
            if flags & 0x04 != 0 {
                bits |= ADD;
            }
            if flags & 0x08 != 0 {
                bits |= WIRE;
            }
            let alpha = memory.ram[at as usize + 26];
            let style = self.style(memory.u16(at + 24), alpha, bits);
            self.draw_model(usize::from(memory.u16(at)), &matrix, style);
        }
        self.status(OK);
    }

    fn draw_prims(&mut self, memory: &Memory) {
        let (address, count) = (self.long(ARG_ADDR), u32::from(self.word(ARG_COUNT)));
        if !memory.holds(address, count * 24) {
            self.status(BADARG);
            return;
        }
        for index in 0..count {
            let at = address + index * 24;
            let byte = |offset: u32| memory.ram[(at + offset) as usize];
            let corners = byte(1);
            if !(2..=4).contains(&corners) {
                continue;
            }
            if self.making.polys.len() >= QUEUE {
                self.status(OVERFLOW);
                return;
            }
            let given = byte(4);
            let mut flags = 0;
            if given & 0x02 != 0 {
                flags |= ADD;
            }
            if given & 0x04 != 0 || byte(0) == 1 {
                flags |= WIRE;
            }
            if given & 0x10 != 0 {
                flags |= NO_Z_TEST;
            }
            if given & 0x20 != 0 {
                flags |= NO_Z_WRITE;
            }
            let z = u32::from(memory.u16(at + 6));
            if z == 0 {
                flags |= NO_Z_TEST | NO_Z_WRITE;
            }
            let depth = z << 8 | z >> 8;
            let mut poly = Poly {
                count: corners,
                color: memory.u16(at + 2),
                alpha: byte(5),
                flags,
                ..Poly::default()
            };
            for corner in 0..usize::from(corners) {
                poly.x[corner] = memory.i16(at + 8 + corner as u32 * 2);
                poly.y[corner] = memory.i16(at + 16 + corner as u32 * 2);
                poly.depth[corner] = depth;
            }
            self.making.polys.push(poly);
        }
        self.status(OK);
    }

    fn transform_points(&mut self, memory: &mut Memory) {
        let count = self.word(ARG_COUNT);
        let (from, to) = (self.long(ARG_ADDR), self.long(ARG_ADDR2));
        let n = u32::from(count);
        if count > MOST_POINTS || !memory.holds(from, n * 12) || !memory.holds(to, n * 6) {
            self.status(BADARG);
            return;
        }
        let view = self.scene.matrices[usize::from(self.scene.view)];
        for index in 0..n {
            let point = [0, 4, 8].map(|step| i64::from(memory.i32(from + index * 12 + step)));
            let cam = apply(&view, point, 16);
            let (x, y, depth) = match self.project(cam) {
                Some((x, y, key)) => (
                    x.clamp(-FAR_POINT, FAR_POINT),
                    y.clamp(-FAR_POINT, FAR_POINT),
                    ((key >> 8) as u16).max(1),
                ),
                None => (0, 0, 0),
            };
            let out = to + index * 6;
            memory.put_u16(out, x as i16 as u16);
            memory.put_u16(out + 2, y as i16 as u16);
            memory.put_u16(out + 4, depth);
        }
        self.status(OK);
    }

    /// A dot and its depth key, or `None` in front of the near plane.
    fn project(&self, cam: [i32; 3]) -> Option<(i64, i64, u32)> {
        let near = self.scene.near;
        if cam[2] < near {
            return None;
        }
        let distance = i64::from(self.scene.distance);
        let z = i64::from(cam[2]) * 256;
        let along = |value: i32, center: i32| {
            let moved = i64::from(value) * distance / z;
            (i64::from(center) + moved).clamp(-FAR_DOT, FAR_DOT)
        };
        let key = if cam[2] <= near {
            DEEPEST
        } else {
            ((u64::from(DEEPEST) * near as u64 / cam[2] as u64) as u32).max(1)
        };
        Some((
            along(cam[0], self.scene.center[0]),
            along(cam[1], self.scene.center[1]),
            key,
        ))
    }

    /// Put the faces of a model into the queue. True when it filled up.
    fn draw_model(&mut self, id: usize, matrix: &Matrix, style: Style) -> bool {
        let Some(Some(model)) = self.models.get(id) else {
            return false;
        };
        let model = model.clone();
        let view = self.scene.matrices[usize::from(self.scene.view)];
        let modelview = multiply(&view, matrix);
        let cams: Vec<[i32; 3]> = model
            .vertices
            .chunks(3)
            .map(|v| apply(&modelview, [v[0], v[1], v[2]].map(i64::from), 0))
            .collect();
        for face in &model.faces {
            if self.making.polys.len() >= QUEUE {
                return true;
            }
            let corners: Vec<[i32; 3]> = face.index[..usize::from(face.corners)]
                .iter()
                .map(|index| cams[usize::from(*index)])
                .collect();
            if let Some(poly) = self.face(&corners, face, model.flags & 1 != 0, style) {
                self.making.polys.push(poly);
            }
        }
        false
    }

    fn face(&self, corners: &[[i32; 3]], face: &Face, both: bool, style: Style) -> Option<Poly> {
        let near = self.scene.near;
        let seen = corners.iter().filter(|cam| cam[2] >= near).count();
        if seen == 0 {
            return None;
        }
        let cut = if seen == corners.len() {
            corners.to_vec()
        } else {
            clip_near(corners, near)
        };
        if cut.len() < 3 {
            return None;
        }
        let mut poly = Poly {
            count: cut.len().min(CORNERS) as u8,
            ..Poly::default()
        };
        for (corner, cam) in cut.iter().take(CORNERS).enumerate() {
            let (x, y, key) = self.project(*cam)?;
            poly.x[corner] = x as i32;
            poly.y[corner] = y as i32;
            poly.depth[corner] = key;
        }
        let mut flags = style.flags;
        if face.flags & 0x02 != 0 {
            flags |= ADD;
        }
        if face.flags & 0x04 != 0 {
            flags |= WIRE;
        }
        let area = area2(&poly);
        if area == 0 || (flags & WIRE == 0 && !both && area > 0) {
            return None;
        }
        let bright = if face.flags & 0x01 != 0 {
            255
        } else {
            self.brightness(&cut)
        };
        let base = if style.color_mod == 0xFFFF {
            face.color
        } else {
            style.color_mod
        };
        let mut color = shade(base, bright);
        if self.scene.fog_far > self.scene.fog_near {
            let sum: i64 = cut.iter().map(|cam| i64::from(cam[2] >> 8)).sum();
            let average = (sum / cut.len() as i64) << 8;
            let fog_near = i64::from(self.scene.fog_near);
            if average > fog_near {
                let span = i64::from(self.scene.fog_far) - fog_near;
                let t = ((average - fog_near) * 255 / span).min(255) as u32;
                color = mix(color, self.scene.fog_color, t);
            }
        }
        if flags & ADD != 0 || style.alpha < 255 {
            flags |= NO_Z_WRITE;
        }
        poly.color = color;
        poly.alpha = style.alpha;
        poly.flags = flags;
        Some(poly)
    }

    /// The light on a face, from 0 to 255: Newell's normal turned to the eye.
    fn brightness(&self, cams: &[[i32; 3]]) -> u32 {
        let point = |cam: &[i32; 3]| cam.map(|value| f64::from(value) / 65536.0);
        let mut normal = [0.0f64; 3];
        for index in 0..cams.len() {
            let a = point(&cams[index]);
            let b = point(&cams[(index + 1) % cams.len()]);
            normal[0] += (a[1] - b[1]) * (a[2] + b[2]);
            normal[1] += (a[2] - b[2]) * (a[0] + b[0]);
            normal[2] += (a[0] - b[0]) * (a[1] + b[1]);
        }
        let length = normal.iter().map(|part| part * part).sum::<f64>().sqrt();
        let ambient = f64::from(self.scene.ambient);
        if length == 0.0 {
            return ambient as u32;
        }
        let first = point(&cams[0]);
        if dot(first, normal) > 0.0 {
            normal = normal.map(|part| -part);
        }
        let normal = normal.map(|part| part / length);
        let light = self.light();
        let d = (-dot(normal, light)).max(0.0);
        (ambient + (255.0 - ambient) * d).min(255.0) as u32
    }

    fn light(&self) -> [f64; 3] {
        let light = self.scene.light.map(f64::from);
        let length = light.iter().map(|part| part * part).sum::<f64>().sqrt();
        if length == 0.0 {
            [0.0, 0.0, -1.0]
        } else {
            light.map(|part| part / length)
        }
    }

    /// The beam has finished a frame: draw it over `pixels`, a frame of
    /// `width` by `height` RGB565 dots. Gives whether anything was drawn.
    pub(crate) fn end_frame(&mut self, pixels: &mut [u16], width: usize, height: usize) -> bool {
        let frame = if self.presents {
            self.presented.clone()
        } else {
            let frame = self.making.clone();
            self.making.polys.clear();
            self.making.clear = None;
            frame
        };
        let drew = frame.clear.is_some() || !frame.polys.is_empty();
        let (polys, dots) = if drew {
            draw_frame(&frame, pixels, width, height)
        } else {
            (0, 0)
        };
        self.set_long(POLY_COUNT, polys);
        self.set_long(PIXEL_COUNT, dots);
        self.shown = drew.then_some(frame);
        drew
    }
}

#[derive(Debug, Clone, Copy)]
struct Style {
    color_mod: u16,
    alpha: u8,
    flags: u8,
}

fn read_model(memory: &Memory, address: u32) -> Option<Model> {
    if !memory.holds(address, 16) || memory.u32(address) != MODEL_MAGIC {
        return None;
    }
    let (vertices, faces) = (memory.u16(address + 4), memory.u16(address + 6));
    if !(1..=MOST_VERTICES).contains(&vertices) || !(1..=MOST_FACES).contains(&faces) {
        return None;
    }
    let flags = memory.u16(address + 10);
    let (nv, nf) = (u32::from(vertices), u32::from(faces));
    if !memory.holds(address, 16 + nv * 6 + nf * 18) {
        return None;
    }
    let first = address + 16;
    let vertices: Vec<i32> = (0..nv * 3)
        .map(|index| memory.i16(first + index * 2))
        .collect();
    let mut list = Vec::new();
    let faces_at = first + nv * 6;
    for index in 0..nf {
        let at = faces_at + index * 18;
        let corners = memory.ram[at as usize];
        if !(3..=4).contains(&corners) {
            return None;
        }
        let index = [0, 1, 2, 3].map(|n| memory.u16(at + 10 + n * 2));
        if index[..usize::from(corners)]
            .iter()
            .any(|i| u32::from(*i) >= nv)
        {
            return None;
        }
        list.push(Face {
            corners,
            flags: memory.ram[at as usize + 1],
            color: memory.u16(at + 2),
            index,
        });
    }
    Some(Model {
        vertices,
        faces: list,
        flags,
    })
}

fn saturate(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// `left ∘ right`: `right` first.
fn multiply(left: &Matrix, right: &Matrix) -> Matrix {
    let mut out = [0; 12];
    for row in 0..3 {
        for col in 0..4 {
            let mut sum: i64 = (0..3)
                .map(|k| i64::from(left[row * 4 + k]) * i64::from(right[k * 4 + col]))
                .sum::<i64>()
                >> 16;
            if col == 3 {
                sum += i64::from(left[row * 4 + 3]);
            }
            out[row * 4 + col] = saturate(sum);
        }
    }
    out
}

/// The matrix on a point. `shift` is 16 for a point in 16.16 and 0 for whole
/// units; the answer is in 16.16.
fn apply(matrix: &Matrix, point: [i64; 3], shift: u32) -> [i32; 3] {
    [0, 1, 2].map(|row| {
        let sum: i64 = (0..3)
            .map(|k| i64::from(matrix[row * 4 + k]) * point[k])
            .sum::<i64>()
            >> shift;
        saturate(sum + i64::from(matrix[row * 4 + 3]))
    })
}

/// sin of a 16-bit angle in 16.16, from a table of 4,096.
fn sine(angle: u16) -> i32 {
    let index = f64::from(angle >> 4);
    ((index * std::f64::consts::TAU / 4096.0).sin() * 65536.0).round() as i32
}

fn cosine(angle: u16) -> i32 {
    sine(angle.wrapping_add(0x4000))
}

/// `Rz · Ry · Rx`, times the scale, then the move.
fn trs(angles: [u16; 3], moved: [i32; 3], scale: u16) -> Matrix {
    let [sx, sy, sz] = angles.map(sine);
    let [cx, cy, cz] = angles.map(cosine);
    let rx: Matrix = [ONE, 0, 0, 0, 0, cx, -sx, 0, 0, sx, cx, 0];
    let ry: Matrix = [cy, 0, sy, 0, 0, ONE, 0, 0, -sy, 0, cy, 0];
    let rz: Matrix = [cz, -sz, 0, 0, sz, cz, 0, 0, 0, 0, ONE, 0];
    let mut out = multiply(&multiply(&rz, &ry), &rx);
    let scale = i64::from(if scale == 0 { 256 } else { scale }) << 8;
    for row in 0..3 {
        for col in 0..3 {
            let at = row * 4 + col;
            out[at] = saturate((i64::from(out[at]) * scale) >> 16);
        }
        out[row * 4 + 3] = moved[row];
    }
    out
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f64; 3]) -> [f64; 3] {
    let length = dot(v, v).sqrt();
    if length == 0.0 {
        v
    } else {
        v.map(|part| part / length)
    }
}

fn look_at(eye: [f64; 3], at: [f64; 3], up: [f64; 3]) -> Matrix {
    let f = normalize([at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]]);
    let r = normalize(cross(up, f));
    let u = cross(f, r);
    let fixed = |value: f64| saturate((value * 65536.0).round() as i64);
    let mut out = [0; 12];
    for (row, axis) in [r, u, f].iter().enumerate() {
        for col in 0..3 {
            out[row * 4 + col] = fixed(axis[col]);
        }
        out[row * 4 + 3] = fixed(-dot(*axis, eye));
    }
    out
}

/// Cut a polygon in the camera's space at the near plane.
fn clip_near(corners: &[[i32; 3]], near: i32) -> Vec<[i32; 3]> {
    let mut out = Vec::new();
    for index in 0..corners.len() {
        let a = corners[index];
        let b = corners[(index + 1) % corners.len()];
        let (a_in, b_in) = (a[2] >= near, b[2] >= near);
        if a_in {
            out.push(a);
        }
        if a_in != b_in {
            let t = f64::from(near - a[2]) / f64::from(b[2] - a[2]);
            let along = |k: usize| a[k] + (f64::from(b[k] - a[k]) * t).round() as i32;
            out.push([along(0), along(1), near]);
        }
    }
    out
}

/// Twice the signed area, by the shoelace formula.
fn area2(poly: &Poly) -> i64 {
    let n = usize::from(poly.count);
    (0..n)
        .map(|i| {
            let j = (i + 1) % n;
            i64::from(poly.x[i]) * i64::from(poly.y[j])
                - i64::from(poly.x[j]) * i64::from(poly.y[i])
        })
        .sum()
}

/// Each channel `× bright / 255`.
fn shade(color: u16, bright: u32) -> u16 {
    let channel =
        |shift: u32, most: u32| ((u32::from(color) >> shift & most) * bright / 255) << shift;
    (channel(11, 31) | channel(5, 63) | channel(0, 31)) as u16
}

/// `t / 255` of the way from `color` to `to`.
fn mix(color: u16, to: u16, t: u32) -> u16 {
    let channel = |shift: u32, most: u32| {
        let (a, b) = (
            u32::from(color) >> shift & most,
            u32::from(to) >> shift & most,
        );
        ((a * (255 - t) + b * t) / 255) << shift
    };
    (channel(11, 31) | channel(5, 63) | channel(0, 31)) as u16
}

fn blend(src: u16, dst: u16, alpha: u8, add: bool) -> u16 {
    if !add && alpha == 255 {
        return src;
    }
    if alpha == 0 {
        return dst;
    }
    let alpha = u32::from(alpha);
    let channel = |shift: u32, most: u32| {
        let (s, d) = (
            u32::from(src) >> shift & most,
            u32::from(dst) >> shift & most,
        );
        let out = if add {
            (d + s * alpha / 255).min(most)
        } else {
            (s * alpha + d * (255 - alpha)) / 255
        };
        out << shift
    };
    (channel(11, 31) | channel(5, 63) | channel(0, 31)) as u16
}

/// The rectangle that is drawn, inside the frame: x0, y0, x1, y1, the ends
/// not included.
fn inside(viewport: [i32; 4], width: usize, height: usize) -> [i64; 4] {
    let [x, y, w, h] = viewport.map(i64::from);
    let (width, height) = (width as i64, height as i64);
    [
        x.clamp(0, width),
        y.clamp(0, height),
        (x + w).clamp(0, width),
        (y + h).clamp(0, height),
    ]
}

/// Draw one frame: gives the polygons and the dots that were drawn.
fn draw_frame(frame: &Frame, pixels: &mut [u16], width: usize, height: usize) -> (u32, u32) {
    let rect = inside(frame.viewport, width, height);
    let mut depth = vec![0u32; width * height];
    if let Some(color) = frame.clear {
        for y in rect[1]..rect[3] {
            for x in rect[0]..rect[2] {
                pixels[y as usize * width + x as usize] = color;
            }
        }
    }
    let mut canvas = Canvas {
        pixels,
        depth: &mut depth,
        width,
        rect,
        z: frame.z,
        dots: 0,
    };
    let mut polys = 0;
    for poly in &frame.polys {
        if poly.alpha == 0 {
            continue;
        }
        polys += 1;
        if poly.flags & WIRE != 0 {
            canvas.outline(poly);
        } else {
            canvas.fill(poly);
        }
    }
    (polys, canvas.dots)
}

struct Canvas<'a> {
    pixels: &'a mut [u16],
    depth: &'a mut [u32],
    width: usize,
    rect: [i64; 4],
    z: bool,
    dots: u32,
}

impl Canvas<'_> {
    fn put(&mut self, x: i64, y: i64, color: u16, alpha: u8, add: bool) {
        let at = y as usize * self.width + x as usize;
        self.pixels[at] = blend(color, self.pixels[at], alpha, add);
        self.dots += 1;
    }

    fn fill(&mut self, poly: &Poly) {
        let n = usize::from(poly.count);
        let clamp = |value: i32| i64::from(value).clamp(-FAR_DOT, FAR_DOT);
        let xs: Vec<i64> = poly.x[..n].iter().map(|x| clamp(*x)).collect();
        let ys: Vec<i64> = poly.y[..n].iter().map(|y| clamp(*y)).collect();
        let zs: Vec<i64> = poly.depth[..n].iter().map(|z| i64::from(*z)).collect();
        let top = ys.iter().copied().min().unwrap_or(0).max(self.rect[1]);
        let bottom = ys.iter().copied().max().unwrap_or(0).min(self.rect[3]);
        let add = poly.flags & ADD != 0;
        let test = self.z && poly.flags & NO_Z_TEST == 0;
        let write = poly.flags & NO_Z_WRITE == 0;
        for y in top..bottom {
            let mut left: Option<(i64, i64)> = None;
            let mut right: Option<(i64, i64)> = None;
            for i in 0..n {
                let j = (i + 1) % n;
                let (mut a, mut b) = (i, j);
                if ys[a] == ys[b] {
                    continue;
                }
                if ys[a] > ys[b] {
                    std::mem::swap(&mut a, &mut b);
                }
                if !(ys[a]..ys[b]).contains(&y) {
                    continue;
                }
                let along = 2 * (y - ys[a]) + 1;
                let span = 2 * (ys[b] - ys[a]);
                let x = (xs[a] << 16) + ((xs[b] - xs[a]) << 16) * along / span;
                let z = (zs[a] << 16) + ((zs[b] - zs[a]) << 16) * along / span;
                if left.is_none_or(|(lx, _)| x < lx) {
                    left = Some((x, z));
                }
                if right.is_none_or(|(rx, _)| x > rx) {
                    right = Some((x, z));
                }
            }
            let (Some((xl, zl)), Some((xr, zr))) = (left, right) else {
                continue;
            };
            if xr <= xl {
                continue;
            }
            let half = 1 << 15;
            let ceil = |value: i64| (value + 0xFFFF) >> 16;
            let x0 = ceil(xl - half).max(self.rect[0]);
            let x1 = (ceil(xr - half) - 1).min(self.rect[2] - 1);
            let step = (zr - zl) * 65536 / (xr - xl);
            let mut z = zl + (zr - zl) * ((x0 << 16) + half - xl) / (xr - xl);
            for x in x0..=x1 {
                let key = (z >> 16).max(0) as u32;
                if test {
                    let at = y as usize * self.width + x as usize;
                    if key > self.depth[at] {
                        self.put(x, y, poly.color, poly.alpha, add);
                        if write {
                            self.depth[at] = key;
                        }
                    }
                } else {
                    self.put(x, y, poly.color, poly.alpha, add);
                }
                z += step;
            }
        }
    }

    fn outline(&mut self, poly: &Poly) {
        let n = usize::from(poly.count);
        let add = poly.flags & ADD != 0;
        // A line of two corners is drawn once.
        let edges = if n == 2 { 1 } else { n };
        for i in 0..edges {
            let j = (i + 1) % n;
            let a = (f64::from(poly.x[i]), f64::from(poly.y[i]));
            let b = (f64::from(poly.x[j]), f64::from(poly.y[j]));
            if let Some((a, b)) = self.clip_line(a, b) {
                self.line(a, b, poly.color, poly.alpha, add);
            }
        }
    }

    /// Liang–Barsky against the rectangle, with its last dots inside.
    fn clip_line(&self, a: (f64, f64), b: (f64, f64)) -> Option<((i64, i64), (i64, i64))> {
        let [x0, y0, x1, y1] = self.rect.map(|value| value as f64);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let (mut t0, mut t1) = (0.0f64, 1.0f64);
        for (p, q) in [
            (-dx, a.0 - x0),
            (dx, x1 - 1.0 - a.0),
            (-dy, a.1 - y0),
            (dy, y1 - 1.0 - a.1),
        ] {
            if p == 0.0 {
                if q < 0.0 {
                    return None;
                }
            } else {
                let r = q / p;
                if p < 0.0 {
                    t0 = t0.max(r);
                } else {
                    t1 = t1.min(r);
                }
            }
        }
        if t0 > t1 {
            return None;
        }
        let at = |t: f64| ((a.0 + dx * t).round() as i64, (a.1 + dy * t).round() as i64);
        Some((at(t0), at(t1)))
    }

    fn line(&mut self, a: (i64, i64), b: (i64, i64), color: u16, alpha: u8, add: bool) {
        let (mut x, mut y) = a;
        let (dx, dy) = ((b.0 - a.0).abs(), -(b.1 - a.1).abs());
        let (sx, sy) = ((b.0 - a.0).signum(), (b.1 - a.1).signum());
        let mut error = dx + dy;
        loop {
            let [x0, y0, x1, y1] = self.rect;
            if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
                self.put(x, y, color, alpha, add);
            }
            if (x, y) == b {
                break;
            }
            let twice = 2 * error;
            if twice >= dy {
                error += dy;
                x += sx;
            }
            if twice <= dx {
                error += dx;
                y += sy;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(ram: &mut [u8], at: usize, value: u16) {
        ram[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }

    fn long(ram: &mut [u8], at: usize, value: u32) {
        ram[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn set_word(olivia: &mut Olivia, at: usize, value: u16, ram: &mut [u8]) {
        let [high, low] = value.to_be_bytes();
        let mut memory = Memory { ram, now_us: 0 };
        olivia.write(at as u32, high, &mut memory);
        olivia.write(at as u32 + 1, low, &mut memory);
    }

    fn set_long(olivia: &mut Olivia, at: usize, value: u32, ram: &mut [u8]) {
        set_word(olivia, at, (value >> 16) as u16, ram);
        set_word(olivia, at + 2, value as u16, ram);
    }

    fn run(olivia: &mut Olivia, command: u8, ram: &mut [u8]) -> u16 {
        let mut memory = Memory { ram, now_us: 1_234 };
        olivia.write(CMD as u32, command, &mut memory);
        olivia.word(STATUS)
    }

    #[test]
    fn the_registers_start_as_the_specification_says() {
        let olivia = Olivia::new();
        assert_eq!(olivia.word(VP_W), 256);
        assert_eq!(olivia.word(COLOR_MOD), 0xFFFF);
        assert_eq!(olivia.word(FLAGS), Z_ON);
        assert_eq!(olivia.read(0x0FFF), 0);
        assert_eq!(olivia.read(0x1000), 0xFF);
    }

    #[test]
    fn an_unknown_command_is_a_bad_argument_and_status_is_read_only() {
        let mut olivia = Olivia::new();
        let mut ram = vec![0; 0x1_0000];
        assert_eq!(run(&mut olivia, 0x77, &mut ram), BADARG);
        set_word(&mut olivia, STATUS, 0, &mut ram);
        assert_eq!(olivia.word(STATUS), BADARG);
        assert_eq!(run(&mut olivia, 0x10, &mut ram), BADARG);
        assert_eq!(run(&mut olivia, 0x43, &mut ram), BADARG);
        assert_eq!(olivia.long(TIME_US), 1_234);
    }

    #[test]
    fn a_square_of_prims_fills_its_dots_once() {
        let mut olivia = Olivia::new();
        let mut ram = vec![0; 0x1_0000];
        // A square from (2, 2) to (6, 6), colour $F800, alpha 255, no Z.
        let at = 0x1000;
        ram[at] = 0;
        ram[at + 1] = 4;
        word(&mut ram, at + 2, 0xF800);
        ram[at + 5] = 255;
        for (n, (x, y)) in [(2, 2), (2, 6), (6, 6), (6, 2)].iter().enumerate() {
            word(&mut ram, at + 8 + n * 2, *x);
            word(&mut ram, at + 16 + n * 2, *y);
        }
        set_long(&mut olivia, ARG_ADDR, at as u32, &mut ram);
        set_word(&mut olivia, ARG_COUNT, 1, &mut ram);
        assert_eq!(run(&mut olivia, 0x32, &mut ram), OK);
        let mut frame = vec![0u16; 8 * 8];
        assert!(olivia.end_frame(&mut frame, 8, 8));
        let filled = frame.iter().filter(|dot| **dot == 0xF800).count();
        assert_eq!(filled, 16, "{frame:04X?}");
        assert_eq!(frame[2 * 8 + 2], 0xF800);
        assert_eq!(frame[6 * 8 + 6], 0);
        assert_eq!(olivia.long(PIXEL_COUNT), 16);
        assert_eq!(olivia.long(POLY_COUNT), 1);
        // Without PRESENT the queue went with the frame.
        assert!(!olivia.end_frame(&mut frame, 8, 8));
    }

    /// A triangle model, faced to the camera, 16 units in front of it.
    fn triangle(ram: &mut [u8], at: usize) {
        long(ram, at, MODEL_MAGIC);
        word(ram, at + 4, 3);
        word(ram, at + 6, 1);
        let vertices = [(-8i16, -8i16, 0i16), (8, -8, 0), (0, 8, 0)];
        for (n, (x, y, z)) in vertices.iter().enumerate() {
            word(ram, at + 16 + n * 6, *x as u16);
            word(ram, at + 18 + n * 6, *y as u16);
            word(ram, at + 20 + n * 6, *z as u16);
        }
        let face = at + 16 + 18;
        ram[face] = 3;
        ram[face + 1] = 1; // it shines by itself
        word(ram, face + 2, 0x07E0);
        for (n, index) in [0u16, 2, 1].iter().enumerate() {
            word(ram, face + 10 + n * 2, *index);
        }
    }

    #[test]
    fn a_model_is_moved_projected_and_filled() {
        let mut olivia = Olivia::new();
        let mut ram = vec![0; 0x1_0000];
        triangle(&mut ram, 0x2000);
        set_word(&mut olivia, MODEL_ID, 5, &mut ram);
        set_long(&mut olivia, ARG_ADDR, 0x2000, &mut ram);
        assert_eq!(run(&mut olivia, 0x01, &mut ram), OK);
        // Centre (32, 32), 32 dots of focal length, near 1.0.
        set_word(&mut olivia, VP_CX, 32, &mut ram);
        set_word(&mut olivia, VP_CY, 32, &mut ram);
        set_word(&mut olivia, VP_DIST, 32 * 256, &mut ram);
        set_long(&mut olivia, NEAR, 0x1_0000, &mut ram);
        assert_eq!(run(&mut olivia, 0x17, &mut ram), OK);
        set_long(&mut olivia, TX + 8, 16 << 16, &mut ram);
        olivia.registers[MAT_DST] = 3;
        assert_eq!(run(&mut olivia, 0x14, &mut ram), OK);
        set_word(&mut olivia, VP_W, 64, &mut ram);
        set_word(&mut olivia, VP_H, 64, &mut ram);
        assert_eq!(run(&mut olivia, 0x40, &mut ram), OK);
        assert_eq!(run(&mut olivia, 0x30, &mut ram), OK);
        assert_eq!(olivia.making.polys.len(), 1);
        let poly = olivia.making.polys[0];
        // -8 at 16 deep, 32 dots: 16 dots left of the centre.
        assert_eq!((poly.x[0], poly.y[0]), (16, 16));
        assert_eq!(run(&mut olivia, 0x41, &mut ram), OK);
        let mut frame = vec![0u16; 64 * 64];
        assert!(olivia.end_frame(&mut frame, 64, 64));
        assert_eq!(frame[40 * 64 + 32], 0x07E0);
        assert_eq!(frame[2 * 64 + 2], 0);
        // PRESENT keeps it for the next frame.
        let mut again = vec![0u16; 64 * 64];
        assert!(olivia.end_frame(&mut again, 64, 64));
        assert_eq!(frame, again);
    }

    #[test]
    fn the_back_of_a_one_sided_face_is_not_drawn() {
        let mut olivia = Olivia::new();
        let mut ram = vec![0; 0x1_0000];
        triangle(&mut ram, 0x2000);
        // The other way round.
        let face = 0x2000 + 16 + 18;
        for (n, index) in [0u16, 1, 2].iter().enumerate() {
            word(&mut ram, face + 10 + n * 2, *index);
        }
        set_long(&mut olivia, ARG_ADDR, 0x2000, &mut ram);
        assert_eq!(run(&mut olivia, 0x01, &mut ram), OK);
        set_long(&mut olivia, TX + 8, 16 << 16, &mut ram);
        run(&mut olivia, 0x14, &mut ram);
        run(&mut olivia, 0x30, &mut ram);
        assert!(olivia.making.polys.is_empty());
    }

    #[test]
    fn a_bad_model_is_refused() {
        let mut olivia = Olivia::new();
        let mut ram = vec![0; 0x1_0000];
        triangle(&mut ram, 0x2000);
        word(&mut ram, 0x2000 + 16 + 18 + 14, 9);
        set_long(&mut olivia, ARG_ADDR, 0x2000, &mut ram);
        assert_eq!(run(&mut olivia, 0x01, &mut ram), BADARG);
        set_long(&mut olivia, ARG_ADDR, 0x2001, &mut ram);
        assert_eq!(run(&mut olivia, 0x01, &mut ram), BADARG);
    }

    #[test]
    fn matrices_go_to_ram_and_back() {
        let mut olivia = Olivia::new();
        let mut ram = vec![0; 0x1_0000];
        set_word(&mut olivia, ANGLE_X + 4, 0x4000, &mut ram);
        set_long(&mut olivia, TX, 3 << 16, &mut ram);
        olivia.registers[MAT_DST] = 2;
        run(&mut olivia, 0x14, &mut ram);
        set_long(&mut olivia, ARG_ADDR, 0x3000, &mut ram);
        assert_eq!(run(&mut olivia, 0x12, &mut ram), OK);
        let m =
            |n: usize| i32::from_be_bytes(ram[0x3000 + n * 4..0x3004 + n * 4].try_into().unwrap());
        // A quarter turn about Z: X goes to Y.
        assert_eq!([m(0), m(4), m(3)], [0, ONE, 3 << 16]);
        olivia.registers[MAT_DST] = 7;
        assert_eq!(run(&mut olivia, 0x11, &mut ram), OK);
        assert_eq!(olivia.scene.matrices[7], olivia.scene.matrices[2]);
    }

    #[test]
    fn points_are_put_on_the_screen() {
        let mut olivia = Olivia::new();
        let mut ram = vec![0; 0x1_0000];
        // (16, 0, 32) seen from the origin, centre (128, 128), 128 dots.
        long(&mut ram, 0x4000, 16 << 16);
        long(&mut ram, 0x4008, 32 << 16);
        // Behind the camera.
        long(&mut ram, 0x4014, (-5i32 << 16) as u32);
        set_word(&mut olivia, VP_DIST, 128 * 256, &mut ram);
        set_word(&mut olivia, VP_CX, 128, &mut ram);
        set_word(&mut olivia, VP_CY, 128, &mut ram);
        run(&mut olivia, 0x17, &mut ram);
        set_long(&mut olivia, ARG_ADDR, 0x4000, &mut ram);
        set_long(&mut olivia, ARG_ADDR2, 0x5000, &mut ram);
        set_word(&mut olivia, ARG_COUNT, 2, &mut ram);
        assert_eq!(run(&mut olivia, 0x20, &mut ram), OK);
        let w = |at: usize| u16::from_be_bytes([ram[at], ram[at + 1]]);
        assert_eq!((w(0x5000), w(0x5002)), (192, 128));
        assert!(w(0x5004) >= 1);
        assert_eq!(w(0x500A), 0);
    }

    #[test]
    fn the_near_plane_cuts_a_face() {
        let cut = clip_near(&[[0, 0, 0], [0, 0, 4 * ONE], [ONE, 0, 4 * ONE]], ONE);
        assert!(cut.iter().all(|corner| corner[2] >= ONE));
        assert_eq!(cut.len(), 4);
    }

    #[test]
    fn blends_follow_the_table() {
        assert_eq!(blend(0xF800, 0x001F, 255, false), 0xF800);
        assert_eq!(blend(0xF800, 0x001F, 0, false), 0x001F);
        assert_eq!(blend(0x0800, 0xF000, 255, true), 0xF800);
        assert_eq!(blend(0xF800, 0x0000, 128, false) >> 11, 15);
    }
}
