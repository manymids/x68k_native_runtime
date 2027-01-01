//! A program of the drive that a host moves on by frames or by instructions,
//! and may look into in between (OBS-001). Looking changes nothing.

use std::collections::HashMap;

use xnr_cpu::GuestRegs;
use xnr_machine::{Access, Picture, SoundEvent, Watched};
use xnr_types::GuestAddr;

use crate::fonts::Size;
use crate::input::InputEvent;
use crate::limits::Control;
use crate::run::{run_frames, turn, Looks, Started};
use crate::scenario::ScriptEnd;
use crate::state::{self, StateError};
use crate::vfs;

/// Where a run stops inside a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// Before the instruction here.
    At(u32),
    /// After the instruction that gives one of so many bytes from here another
    /// value. Main RAM only, whoever writes.
    Change(u32, u32),
    /// After the instruction that reads (or writes, or either) one of so many
    /// bytes from here, at any address. Only the CPU's own accesses are seen;
    /// a 68000's reads of the words of its instruction and those it fetches
    /// ahead are not counted.
    Access {
        from: u32,
        length: u32,
        reads: bool,
        writes: bool,
    },
}

/// Why a run stopped inside a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The place in the list of stops.
    pub stop: usize,
    /// The instruction it is about.
    pub pc: u32,
    /// The first byte that changed, what it was and what it is.
    pub change: Option<(u32, u8, u8)>,
    /// The access that an [`Stop::Access`] saw.
    pub access: Option<Access>,
}

pub struct Running<'a> {
    machine: &'a mut Started,
    /// How the program was started, which its states have to agree with.
    about: Vec<u8>,
    shapes: Option<HashMap<Glyph, char>>,
    waited: bool,
}

/// Sixteen lines of a cell, with its left dot in the highest bit. A narrow one
/// has the low byte clear and is marked, so that no wide one is like it.
type Glyph = (bool, [u16; 16]);

/// What can be read with no effect on the machine, besides main RAM: the
/// planes of the screen, its controllers, sprites, SRAM and the ROM's place.
/// Reading a serial port or the floppy controller would take something away.
const QUIET: [(u32, u32); 4] = [
    (0xC0_0000, 0xE8_4000),
    (0xEB_0000, 0xEC_0000),
    (0xED_0000, 0xEE_0000),
    (0xF0_0000, 0x100_0000),
];

/// Bytes of a line and of a plane of the text screen.
const TEXT_LINE: usize = 128;
const TEXT_PLANE: usize = 0x2_0000;

impl<'a> Running<'a> {
    pub(crate) fn new(machine: &'a mut Started, about: Vec<u8>) -> Self {
        machine.bus.show_screen();
        Self {
            machine,
            about,
            shapes: None,
            waited: false,
        }
    }

    /// All that is needed to go on from here later, but for the ROMs and the
    /// files on the drives.
    pub fn save(&self) -> Result<Vec<u8>, StateError> {
        state::save(self.machine, &self.about)
    }

    /// Go on from a state of the same program. Whoever hears the sound calls
    /// [`Self::listen`] again: the time of the machine is another now.
    ///
    /// Whoever holds a key now is not who held one then, so all keys are let go.
    pub fn load(&mut self, state: &[u8], control: &Control) -> Result<(), StateError> {
        self.load_held(state, control)?;
        self.machine.bus.let_go();
        Ok(())
    }

    /// [`Self::load`] with the keys, the joysticks and the mouse held as they
    /// were then. [`Self::held`] says how.
    pub fn load_held(&mut self, state: &[u8], control: &Control) -> Result<(), StateError> {
        state::load(self.machine, &self.about, state)?;
        let now = self.machine.bus.elapsed();
        self.machine.service.watch(control, now);
        self.waited = false;
        Ok(())
    }

    /// The keys that are down, a bit for each, the switches of both joysticks
    /// and the buttons of the mouse.
    pub fn held(&self) -> (u128, [u8; 2], u8) {
        self.machine.bus.held()
    }

    pub fn act(&mut self, event: InputEvent) {
        event.act(&mut self.machine.bus);
    }

    /// Go on to the next frame.
    pub fn frame(&mut self, control: &Control) -> Result<(), ScriptEnd> {
        let began = self.machine.bus.elapsed();
        self.machine.key_waits = 0;
        let end = run_frames(self.machine, 1, control);
        // The rest of the frame is for interrupts, such as those of music.
        self.waited = self.machine.key_waits * 2 > self.machine.bus.elapsed() - began;
        match end {
            Ok(None) => Ok(()),
            Ok(Some(code)) => Err(ScriptEnd::Exited(code)),
            Err(error) => Err(ScriptEnd::Stopped(error)),
        }
    }

    /// Go on to the next frame or to the first of `stops`, but by one
    /// instruction at least.
    pub fn frame_until(
        &mut self,
        stops: &[Stop],
        control: &Control,
    ) -> Result<Option<Hit>, ScriptEnd> {
        let places: Vec<Watched> = stops
            .iter()
            .enumerate()
            .filter_map(|(id, stop)| match *stop {
                Stop::Access {
                    from,
                    length,
                    reads,
                    writes,
                } => Some(Watched {
                    id,
                    from,
                    length,
                    reads,
                    writes,
                }),
                _ => None,
            })
            .collect();
        let watching = !places.is_empty();
        if watching {
            self.machine.bus.watch(places);
        }
        let hit = self.until(stops, watching, control);
        if watching {
            self.machine.bus.watch(Vec::new());
        }
        hit
    }

    fn until(
        &mut self,
        stops: &[Stop],
        watching: bool,
        control: &Control,
    ) -> Result<Option<Hit>, ScriptEnd> {
        let frame = self.frames();
        let mut looks = Looks::default();
        let before: Vec<Vec<u8>> = stops
            .iter()
            .map(|stop| self.watched(stop).to_vec())
            .collect();
        while self.frames() == frame {
            let pc = self.pc();
            self.turn(&mut looks, control)?;
            let now = self.pc();
            if watching {
                let accesses = self.machine.bus.take_accesses();
                let fetch = |access: &Access| {
                    let near = |from: u32, bytes: u32| {
                        access.address.wrapping_sub(from) & 0x00FF_FFFF < bytes
                    };
                    !access.is_write && access.size == 2 && (near(pc, 14) || near(now, 4))
                };
                if let Some(access) = accesses.into_iter().find(|access| !fetch(access)) {
                    return Ok(Some(Hit {
                        stop: access.id,
                        pc,
                        change: None,
                        access: Some(access),
                    }));
                }
            }
            for (index, stop) in stops.iter().enumerate() {
                match stop {
                    Stop::At(at) if *at == now => {
                        return Ok(Some(Hit {
                            stop: index,
                            pc: now,
                            change: None,
                            access: None,
                        }));
                    }
                    Stop::At(_) | Stop::Access { .. } => {}
                    Stop::Change(from, _) => {
                        let after = self.watched(stop);
                        if *before[index] == *after {
                            continue;
                        }
                        let mut pairs = before[index].iter().zip(after);
                        if let Some(offset) = pairs.position(|(was, is)| was != is) {
                            let change =
                                (from + offset as u32, before[index][offset], after[offset]);
                            return Ok(Some(Hit {
                                stop: index,
                                pc,
                                change: Some(change),
                                access: None,
                            }));
                        }
                    }
                }
            }
        }
        Ok(None)
    }

    /// One instruction, or one call of DOS or IOCS as a whole.
    pub fn step(&mut self, control: &Control) -> Result<(), ScriptEnd> {
        self.turn(&mut Looks::default(), control)
    }

    fn turn(&mut self, looks: &mut Looks, control: &Control) -> Result<(), ScriptEnd> {
        match turn(self.machine, looks, control) {
            Ok(None) => Ok(()),
            Ok(Some(code)) => Err(ScriptEnd::Exited(code)),
            Err(error) => Err(ScriptEnd::Stopped(error)),
        }
    }

    fn watched(&self, stop: &Stop) -> &[u8] {
        let Stop::Change(from, length) = stop else {
            return &[];
        };
        let ram = self.machine.bus.ram();
        let from = (*from as usize).min(ram.len());
        &ram[from..(from + *length as usize).min(ram.len())]
    }

    /// Frames of the machine since it began.
    pub fn frames(&self) -> u64 {
        self.machine.bus.frames()
    }

    /// Cycles of the machine's 10 MHz since it began.
    pub fn elapsed(&self) -> u64 {
        self.machine.bus.elapsed()
    }

    pub fn picture(&mut self) -> Option<Picture> {
        self.machine.bus.picture()
    }

    /// Whether the program spent the last frame waiting in a call for a key. One
    /// that looks for keys again and again and does not wait is not seen.
    pub fn waits_for_key(&self) -> bool {
        self.waited
    }

    /// The picture without the cell of the text cursor, and where that is. So a
    /// cursor that blinks changes nothing, and one that moves does.
    pub fn picture_but_cursor(&mut self) -> Option<(Picture, Option<(usize, usize)>)> {
        let mut picture = self.picture()?;
        let Started { bus, service, .. } = &mut *self.machine;
        let place = service.screen.cursor_cell(bus).and_then(|(offset, _)| {
            let (left, top) = bus.text_scroll();
            let at = offset as usize % TEXT_PLANE;
            let x = (at % TEXT_LINE * 8 + 1024 - left % 1024) % 1024;
            let y = (at / TEXT_LINE + 1024 - top % 1024) % 1024;
            (x < picture.width && y < picture.height).then_some((x, y))
        });
        if let Some((x, y)) = place {
            let right = (x + 8).min(picture.width);
            for line in y..(y + 16).min(picture.height) {
                picture.pixels[line * picture.width..][x..right].fill(0);
            }
        }
        Some((picture, place))
    }

    /// Immediately composite all scanlines of the current frame without
    /// advancing guest execution (ensures short programs that exit before frame
    /// 1 still appear on captured screens).
    pub fn flush_screen(&mut self) {
        self.machine.bus.flush_screen();
    }

    /// The same without what is left of earlier frames: from here on the pictures
    /// depend on the state alone, which has none.
    pub fn renew_screen(&mut self) {
        self.machine.bus.renew_screen();
    }

    /// Write down from now on what is done to the sound chips, or no more.
    pub fn listen(&mut self, on: bool) {
        if on {
            self.machine.bus.listen();
        } else {
            self.machine.bus.stop_listening();
        }
    }

    /// What was done to them since the last time.
    pub fn sound(&mut self) -> Vec<SoundEvent> {
        self.machine.bus.take_sound()
    }

    pub fn pc(&self) -> u32 {
        self.machine.cpu.pc().0 & 0x00FF_FFFF
    }

    /// Frames a second of the real machine with the CRTC as it is set now.
    pub fn fps(&self) -> f64 {
        10_000_000.0 / f64::from(self.machine.bus.frame_cycles().max(1))
    }

    /// The clock of the processor in MHz.
    pub fn clock_mhz(&self) -> u32 {
        self.machine.bus.clock_mhz()
    }

    pub fn regs(&self) -> GuestRegs {
        self.machine.cpu.regs()
    }

    pub fn usp(&self) -> u32 {
        self.machine.cpu.usp()
    }

    /// Write one register as a debugger does: `d0`-`d7`, `a0`-`a7` (a7 is the
    /// stack pointer in use), `sr` (whose supervisor bit swaps a7 and the
    /// stack pointer of the user) or `pc`. Whether the name is one of these.
    pub fn set_register(&mut self, name: &str, value: u32) -> bool {
        let cpu = &mut self.machine.cpu;
        let number = |prefix: char| {
            name.strip_prefix(prefix)
                .and_then(|digit| digit.parse::<usize>().ok())
                .filter(|number| *number < 8 && name.len() == 2)
        };
        match name {
            "pc" => cpu.set_pc(GuestAddr(value & 0x00FF_FFFF)),
            "sr" => cpu.set_sr(value as u16),
            _ => match (number('d'), number('a')) {
                (Some(reg), _) => cpu.set_d(reg, value),
                (_, Some(reg)) => cpu.set_a(reg, value),
                _ => return false,
            },
        }
        true
    }

    pub fn ram_len(&self) -> u32 {
        self.machine.bus.ram_len()
    }

    fn is_quiet(&self, address: u32) -> bool {
        address < self.ram_len()
            || QUIET
                .iter()
                .any(|(from, to)| (*from..*to).contains(&address))
    }

    /// `Err` has the first address where there is nothing, or where reading
    /// would do something to a device.
    pub fn read(&mut self, address: u32, length: u32) -> Result<Vec<u8>, u32> {
        (0..length)
            .map(|offset| {
                let at = address.checked_add(offset).ok_or(address)?;
                if !self.is_quiet(at) {
                    return Err(at);
                }
                let byte = self.machine.bus.read_byte(GuestAddr(at));
                byte.map_err(|_| at)
            })
            .collect()
    }

    /// The same places but the ROM's. `Err` has the first address that cannot
    /// be written; nothing is written then unless the place itself refuses.
    pub fn write(&mut self, address: u32, bytes: &[u8]) -> Result<(), u32> {
        let end = address.checked_add(bytes.len() as u32).ok_or(address)?;
        if let Some(at) = (address..end).find(|at| *at >= 0xF0_0000 || !self.is_quiet(*at)) {
            return Err(at);
        }
        for (at, byte) in (address..end).zip(bytes) {
            let written = self.machine.bus.write_byte(GuestAddr(at), *byte);
            written.map_err(|_| at)?;
        }
        Ok(())
    }

    /// How many rows of the console went out at the top since the machine began,
    /// and which lines of [`Self::text`] those of the console are.
    pub fn rolled(&mut self) -> (u64, std::ops::Range<usize>) {
        let Started { bus, service, .. } = &mut *self.machine;
        let Some((rolled, first, rows)) = service.screen.rolled(bus) else {
            return (0, 0..0);
        };
        let first = (first as usize).saturating_sub(bus.text_scroll().1 / 16);
        (rolled, first..first + rows as usize)
    }

    /// The characters of the text screen that is shown, line by line, read by
    /// their shapes. `?` is a shape of no character. The cursor is left out.
    pub fn text(&mut self) -> Vec<String> {
        let Some(size) = self.picture() else {
            return Vec::new();
        };
        if self.shapes.is_none() {
            self.shapes = Some(shapes(self.machine));
        }
        let Started { bus, service, .. } = &mut *self.machine;
        let cursor = service.screen.cursor_cell(bus);
        let cursor = cursor.and_then(|(offset, drawn)| drawn.then_some(offset as usize));
        let (left, top) = bus.text_scroll();
        let (Some(shapes), Some(text)) = (&self.shapes, bus.tvram_mut()) else {
            return Vec::new();
        };
        let text = Text {
            planes: text,
            cursor,
        };
        let columns = size.width / 8;
        (0..size.height / 16)
            .map(|row| line(shapes, &text, (left, top + row * 16), columns))
            .collect()
    }
}

struct Text<'a> {
    planes: &'a [u8],
    /// Where a cell is inverted that is not so for the program.
    cursor: Option<usize>,
}

/// Sixteen lines of two cells, from the first two planes.
fn cell(text: &Text, x: usize, y: usize) -> [u16; 16] {
    std::array::from_fn(|line| {
        let start = (y + line) % 1024 * TEXT_LINE;
        let byte = |index: usize| {
            let at = start + (x / 8 + index) % TEXT_LINE;
            let from = text
                .cursor
                .map(|cursor| (at + TEXT_PLANE - cursor % TEXT_PLANE) % TEXT_PLANE);
            let inverted = from.is_some_and(|from| from % TEXT_LINE == 0 && from < 16 * TEXT_LINE);
            let turn = if inverted { 0xFF } else { 0 };
            u32::from((text.planes[at] ^ turn) | (text.planes[TEXT_PLANE + at] ^ turn))
        };
        let dots = byte(0) << 16 | byte(1) << 8 | byte(2);
        (dots >> (8 - x % 8)) as u16
    })
}

fn line(
    shapes: &HashMap<Glyph, char>,
    text: &Text,
    (x, y): (usize, usize),
    columns: usize,
) -> String {
    let mut out = String::new();
    let mut column = 0;
    while column < columns {
        let two = cell(text, x + column * 8, y);
        let one = two.map(|line| line & 0xFF00);
        // White on black, and black on white.
        let wide = [two, two.map(|line| !line)];
        let wide = wide.iter().find_map(|dots| shapes.get(&(true, *dots)));
        if let Some(char) = wide.filter(|_| column + 1 < columns) {
            out.push(*char);
            column += 2;
            continue;
        }
        let narrow = [one, one.map(|line| line ^ 0xFF00)];
        let narrow = narrow.iter().find_map(|dots| shapes.get(&(false, *dots)));
        out.push(*narrow.unwrap_or(&'?'));
        column += 1;
    }
    out.truncate(out.trim_end().len());
    out
}

/// The character of each shape of 16 lines that the fonts have. A shape that
/// several have goes to the first of them, and full blocks, which stand for
/// what a font does not have, to none.
fn shapes(machine: &mut Started) -> HashMap<Glyph, char> {
    let mut found = HashMap::new();
    let narrow = (0x20..=0x7E).chain(0xA1..=0xDF);
    let wide = (0x81..=0x9F).chain(0xE0..=0xEA);
    let wide = wide.flat_map(|high: u16| (0x40..=0xFC).map(move |low| high << 8 | low));
    for code in narrow.chain(wide) {
        let is_wide = code > 0xFF;
        let bytes = code.to_be_bytes();
        let name = vfs::to_host(&bytes[usize::from(!is_wide)..]);
        let Some(char) = name.ok().and_then(|name| name.chars().next()) else {
            continue;
        };
        let fonts = machine.service.fonts();
        let Some(shape) = fonts.own_shape(&mut machine.bus, code, Size::Medium) else {
            continue;
        };
        let mut lines = [0; 16];
        for (line, dots) in (0..).zip(&mut lines) {
            *dots = shape
                .line(&mut machine.bus, line)
                .map_or(0, |dots| (dots >> 16) as u16);
        }
        let nothing = lines.iter().all(|dots| *dots == 0);
        let full = if is_wide { 0xFFFF } else { 0xFF00 };
        if lines.iter().all(|dots| *dots == full) || (nothing && code != 0x20) {
            continue;
        }
        found.entry((is_wide, lines)).or_insert(char);
    }
    found
}
