//! The mouse for M3: the mouse interrupt and IOCS `$70`–`$7D`.
//!
//! The place, the limits, the shapes and what is under the cursor are in the
//! guest's IOCS work. The cursor is drawn on text planes 2 and 3 as the ROM
//! draws it.

use xnr_machine::{BusError, RamBus, TVRAM_BASE, TVRAM_LEN, TVRAM_PLANE};
use xnr_types::GuestAddr;

use crate::layout::{
    read_u16, read_u32, read_u8, write_u16, write_u32, write_u8, AccessError, Field, Layout,
};

const WORK: GuestAddr = GuestAddr(0);

const CURSOR_PLANE: u32 = TVRAM_BASE + 3 * TVRAM_PLANE;
const MASK_PLANE: u32 = TVRAM_BASE + 2 * TVRAM_PLANE;

const ACCESS_MODE: GuestAddr = GuestAddr(0x00E8_002A);
/// Bit that makes a text write reach several planes.
const JOINED_PLANES: u16 = 0x0100;

// The serial chip the mouse is on. Registers are chosen through the control
// port, and channel A holds what both channels share.
const SERIAL_A: GuestAddr = GuestAddr(0x00E9_8005);
const SERIAL_B: GuestAddr = GuestAddr(0x00E9_8001);
const SERIAL_DATA: GuestAddr = GuestAddr(0x00E9_8003);

/// The mark that the routine for a packet runs.
const HANDLING: u8 = 0x80;
/// Where the host's own routine for a packet stands, a `NOP` and an `RTS`.
pub(crate) const OWN_ROUTINE: u32 = 0x00FF_107C;
const PACKET_BYTES: u16 = 3;
// Stages of asking for a packet, in the guest's work. Below them it counts.
const ASK: u8 = 0x80;
const ANSWERED: u8 = 0x40;

const LINE_BYTES: u32 = 128;
/// Dots on a side of the text VRAM.
const SIDE: i32 = 1024;
const SIZE: i32 = 16;
const SHAPES: u16 = 16;
/// Shapes an animation can have.
const FRAMES: u32 = 6;

/// Places past these are refused as limits.
const LIMIT_X: u16 = 1024;
const LIMIT_Y: u16 = 1008;

const REFUSED: u32 = 0xFFFF_FFFF;

type Step<T = ()> = Result<T, AccessError>;

fn reached<T>(result: Result<T, BusError>) -> Step<T> {
    result.map_err(|_| AccessError::Range)
}

fn word(bus: &mut RamBus, at: u32) -> Step<u16> {
    reached(bus.read_word(GuestAddr(at)))
}

fn set_word(bus: &mut RamBus, at: u32, value: u16) -> Step {
    reached(bus.write_word(GuestAddr(at), value))
}

/// Which call of the guest waits: its address, its stack and whose stack that
/// is. A call made from an interrupt routine is another one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caller {
    pub pc: u32,
    pub sp: u32,
    pub supervisor: bool,
}

/// Calls to `_MS_OFFTM` and `_MS_ONTM` that wait, the innermost last. It is the
/// continuation of TIME-005 and no IOCS state.
pub type Watches = Vec<Watch>;

/// Calls inside calls that are followed. A guest that leaves its interrupt
/// routines by a jump loses the oldest.
const DEEPEST: usize = 16;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Watch {
    caller: Caller,
    began: u64,
    x: u16,
    y: u16,
}

/// CPU cycles of one unit of those waits, measured on the oracle at 10 MHz.
const WATCH_CYCLES: u64 = 19_100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Done(u32),
    /// Nothing has happened yet. The call has to be made again.
    Wait,
}

#[derive(Debug, Clone)]
pub struct Mouse {
    cursor_plane: Field,
    mask_plane: Field,
    still: Field,
    frame_length: Field,
    left: Field,
    top: Field,
    right: Field,
    bottom: Field,
    shown: Field,
    frames: Field,
    frame: Field,
    frame_ticks: Field,
    animated: Field,
    left_button: Field,
    right_button: Field,
    moved_x: Field,
    moved_y: Field,
    x: Field,
    y: Field,
    hot_x: Field,
    hot_y: Field,
    busy: Field,
    under_mask: Field,
    under_cursor: Field,
    shapes: Field,
    packet: Field,
    packet_at: Field,
    packet_left: Field,
    routine: Field,
    every: Field,
    wait: Field,
    whole_packet: Field,
    handling: Field,
    request: Field,
    screen_right: Field,
    screen_bottom: Field,
}

impl Mouse {
    pub fn new(work: &Layout) -> Step<Self> {
        let field = |name| work.get(name).cloned();
        Ok(Self {
            cursor_plane: field("mouse_cursor_plane")?,
            mask_plane: field("mouse_mask_plane")?,
            still: field("mouse_still")?,
            frame_length: field("mouse_frame_length")?,
            left: field("mouse_left")?,
            top: field("mouse_top")?,
            right: field("mouse_right")?,
            bottom: field("mouse_bottom")?,
            shown: field("mouse_shown")?,
            frames: field("mouse_frames")?,
            frame: field("mouse_frame")?,
            frame_ticks: field("mouse_frame_ticks")?,
            animated: field("mouse_animated")?,
            left_button: field("mouse_left_button")?,
            right_button: field("mouse_right_button")?,
            moved_x: field("mouse_moved_x")?,
            moved_y: field("mouse_moved_y")?,
            x: field("mouse_x")?,
            y: field("mouse_y")?,
            hot_x: field("mouse_hot_x")?,
            hot_y: field("mouse_hot_y")?,
            busy: field("mouse_busy")?,
            under_mask: field("mouse_under_mask")?,
            under_cursor: field("mouse_under_cursor")?,
            shapes: field("mouse_shapes")?,
            packet: field("mouse_packet")?,
            packet_at: field("mouse_packet_at")?,
            packet_left: field("mouse_packet_left")?,
            routine: field("mouse_routine")?,
            every: field("mouse_every")?,
            wait: field("mouse_wait")?,
            whole_packet: field("mouse_whole_packet")?,
            handling: field("mouse_handling")?,
            request: field("mouse_request")?,
            screen_right: field("graphic_right")?,
            screen_bottom: field("graphic_bottom")?,
        })
    }

    /// Set the serial chip up as the ROM does. `arrow` is a shape in guest RAM.
    pub fn start(&self, bus: &mut RamBus, arrow: u32) -> Step {
        for (port, register, value) in [
            (SERIAL_A, 2, 0x50),
            (SERIAL_A, 9, 0x09),
            (SERIAL_B, 3, 0xC1),
            (SERIAL_B, 1, 0x10),
        ] {
            reached(bus.write_byte(port, register))?;
            reached(bus.write_byte(port, value))?;
        }
        self.expect_packet(bus)?;
        write_u8(bus, WORK, &self.request, ASK)?;
        self.give_to(bus, 0, 0)?;
        self.reset(bus, arrow)
    }

    /// `_MS_INIT`, less the shapes of the ROM: all 16 are the one arrow.
    fn reset(&self, bus: &mut RamBus, arrow: u32) -> Step {
        write_u32(bus, WORK, &self.cursor_plane, CURSOR_PLANE)?;
        write_u32(bus, WORK, &self.mask_plane, MASK_PLANE)?;
        write_u16(bus, WORK, &self.still, 5)?;
        write_u16(bus, WORK, &self.frame_length, 4)?;
        for shape in 0..u32::from(SHAPES) {
            let at = GuestAddr(self.shapes.offset + shape * 4);
            reached(bus.write_long(at, arrow))?;
        }
        self.use_hot_spot(bus, arrow)?;
        reached(bus.write_long(GuestAddr(self.frames.offset), arrow + 4))?;
        for field in [&self.left, &self.top, &self.x, &self.y] {
            write_u16(bus, WORK, field, 2)?;
        }
        let right = read_u16(bus, WORK, &self.screen_right)?.wrapping_sub(2);
        write_u16(bus, WORK, &self.right, right)?;
        let bottom = read_u16(bus, WORK, &self.screen_bottom)?;
        write_u16(bus, WORK, &self.bottom, bottom)?;
        write_u16(bus, WORK, &self.frame, 0)?;
        for field in [&self.busy, &self.shown, &self.animated] {
            write_u8(bus, WORK, field, 0)?;
        }
        Ok(())
    }

    /// The limits that `_CRTMOD` sets: the whole screen.
    pub fn fit_screen(&self, bus: &mut RamBus) -> Step {
        let right = read_u16(bus, WORK, &self.screen_right)?;
        let bottom = read_u16(bus, WORK, &self.screen_bottom)?;
        self.set_limits(bus, (0, 0), (right, bottom)).map(|_| ())
    }

    // ---- The device ----

    fn expect_packet(&self, bus: &mut RamBus) -> Step {
        write_u16(bus, WORK, &self.packet_left, PACKET_BYTES)?;
        write_u32(bus, WORK, &self.packet_at, self.packet.offset)
    }

    /// Raise the line that asks the mouse for a packet, or let it down.
    fn ask(&self, bus: &mut RamBus, raised: bool) -> Step {
        reached(bus.write_byte(SERIAL_B, 5))?;
        reached(bus.write_byte(SERIAL_B, if raised { 0x62 } else { 0x60 }))
    }

    /// One timer interrupt. A packet is asked for at every second one: the
    /// first lets the mouse see that the line is down. A mouse that does not
    /// answer is asked again after four.
    pub fn tick(&self, bus: &mut RamBus) -> Step {
        let wait = read_u16(bus, WORK, &self.wait)?.wrapping_sub(1);
        if wait != 0 {
            return write_u16(bus, WORK, &self.wait, wait);
        }
        let every = read_u16(bus, WORK, &self.every)?;
        write_u16(bus, WORK, &self.wait, every)?;
        let request = read_u8(bus, WORK, &self.request)?;
        if request & ASK != 0 {
            // Not while the routine for the last packet runs.
            if read_u8(bus, WORK, &self.handling)? & HANDLING != 0 {
                return Ok(());
            }
            write_u8(bus, WORK, &self.request, 0)?;
            self.expect_packet(bus)?;
            return self.ask(bus, true);
        }
        let waited = request.wrapping_add(1);
        if request & ANSWERED != 0 {
            write_u8(bus, WORK, &self.request, ASK)
        } else if waited < 4 {
            write_u8(bus, WORK, &self.request, waited)
        } else {
            write_u8(bus, WORK, &self.request, ASK)?;
            self.ask(bus, false)
        }
    }

    /// IOCS `$36`: the routine that gets each packet, and at which timer
    /// interrupts the mouse is looked after. No routine is the host's own.
    pub fn give_to(&self, bus: &mut RamBus, routine: u32, every: u16) -> Step {
        let (routine, every) = match routine {
            0 => (OWN_ROUTINE, 1),
            _ => (routine, every),
        };
        write_u32(bus, WORK, &self.routine, routine)?;
        write_u16(bus, WORK, &self.every, every)?;
        write_u16(bus, WORK, &self.wait, every)
    }

    /// The mouse interrupt: one byte of the buttons, the way moved across and
    /// the way down. The third one completes the packet.
    /// `true` when a routine of the guest is to get it.
    pub fn interrupt(&self, bus: &mut RamBus) -> Step<bool> {
        let byte = reached(bus.read_byte(SERIAL_DATA))?;
        let at = read_u32(bus, WORK, &self.packet_at)?.wrapping_sub(self.packet.offset);
        let place = |index: u32| GuestAddr(self.packet.offset + index % u32::from(PACKET_BYTES));
        reached(bus.write_byte(place(at), byte))?;
        let next = self.packet.offset.wrapping_add(at).wrapping_add(1);
        write_u32(bus, WORK, &self.packet_at, next)?;
        let left = read_u16(bus, WORK, &self.packet_left)?.wrapping_sub(1);
        write_u16(bus, WORK, &self.packet_left, left)?;
        if left != 0 {
            return Ok(false);
        }
        self.expect_packet(bus)?;
        let handling = read_u8(bus, WORK, &self.handling)?;
        if handling & HANDLING != 0 {
            return Ok(false);
        }
        write_u8(bus, WORK, &self.request, ANSWERED)?;
        self.ask(bus, false)?;
        let whole = self.whole_packet.offset;
        for index in 0..u32::from(PACKET_BYTES) {
            let byte = reached(bus.read_byte(place(index)))?;
            reached(bus.write_byte(GuestAddr(whole + index), byte))?;
        }
        if read_u32(bus, WORK, &self.routine)? != OWN_ROUTINE {
            // The way back from the routine takes the mark away.
            write_u8(bus, WORK, &self.handling, handling | HANDLING)?;
            return Ok(true);
        }
        self.take(bus, whole)?;
        Ok(false)
    }

    /// What the host's own routine does with the packet at this address.
    pub fn take(&self, bus: &mut RamBus, packet: u32) -> Step {
        let mut bytes = [0; 3];
        for (index, byte) in (0..).zip(&mut bytes) {
            *byte = reached(bus.read_byte(GuestAddr(packet.wrapping_add(index))))?;
        }
        self.accept(bus, bytes)
    }

    fn accept(&self, bus: &mut RamBus, packet: [u8; 3]) -> Step {
        if read_u8(bus, WORK, &self.busy)? != 0 {
            return Ok(());
        }
        let [buttons, across, down] = packet;
        let pressed = |bit: u8| if buttons & bit != 0 { 0xFFFF } else { 0 };
        write_u16(bus, WORK, &self.left_button, pressed(1))?;
        write_u16(bus, WORK, &self.right_button, pressed(2))?;
        let [across, down] = [across, down].map(|dots| i16::from(dots as i8));
        write_u16(bus, WORK, &self.moved_x, across as u16)?;
        write_u16(bus, WORK, &self.moved_y, down as u16)?;
        let turned = self.next_frame(bus)?;
        if !turned && across == 0 && down == 0 {
            return Ok(());
        }
        let x = self.moved(bus, &self.x, across, (&self.left, &self.right))?;
        let y = self.moved(bus, &self.y, down, (&self.top, &self.bottom))?;
        self.while_hidden(bus, |bus| self.set_place(bus, x, y))
    }

    /// Step the animation. `true` when the shape has changed.
    fn next_frame(&self, bus: &mut RamBus) -> Step<bool> {
        if read_u8(bus, WORK, &self.animated)? == 0 {
            return Ok(false);
        }
        let ticks = read_u16(bus, WORK, &self.frame_ticks)?.wrapping_add(1);
        if ticks != read_u16(bus, WORK, &self.frame_length)? {
            write_u16(bus, WORK, &self.frame_ticks, ticks)?;
            return Ok(false);
        }
        write_u16(bus, WORK, &self.frame_ticks, 0)?;
        let mut frame = read_u16(bus, WORK, &self.frame)?.wrapping_add(1);
        if u32::from(frame) > FRAMES
            || word(bus, self.frame_at(frame))? == 0 && word(bus, self.frame_at(frame) + 2)? == 0
        {
            frame = 0;
        }
        write_u16(bus, WORK, &self.frame, frame)?;
        Ok(true)
    }

    fn frame_at(&self, frame: u16) -> u32 {
        self.frames.offset + u32::from(frame) * 4
    }

    fn moved(
        &self,
        bus: &mut RamBus,
        place: &Field,
        dots: i16,
        (low, high): (&Field, &Field),
    ) -> Step<u16> {
        let now = read_u16(bus, WORK, place)? as i16;
        let low = read_u16(bus, WORK, low)? as i16;
        let high = read_u16(bus, WORK, high)? as i16;
        // Not `clamp`: a guest may have put the limits the wrong way round.
        Ok(now.wrapping_add(faster(dots)).max(low).min(high) as u16)
    }

    // ---- Drawing ----

    /// Take the cursor off the screen for `action` and show it again.
    fn while_hidden<T>(
        &self,
        bus: &mut RamBus,
        action: impl FnOnce(&mut RamBus) -> Step<T>,
    ) -> Step<T> {
        let shown = read_u8(bus, WORK, &self.shown)? != 0;
        self.hide(bus)?;
        let done = action(bus)?;
        if shown {
            self.show(bus)?;
        }
        Ok(done)
    }

    fn show(&self, bus: &mut RamBus) -> Step {
        if read_u8(bus, WORK, &self.shown)? != 0 {
            return Ok(());
        }
        one_plane(bus, |bus| {
            self.keep(bus, &self.mask_plane, &self.under_mask, false)?;
            self.keep(bus, &self.cursor_plane, &self.under_cursor, false)?;
            self.paint(bus)
        })?;
        write_u8(bus, WORK, &self.shown, 0xFF)
    }

    fn hide(&self, bus: &mut RamBus) -> Step {
        if read_u8(bus, WORK, &self.shown)? == 0 {
            return Ok(());
        }
        write_u8(bus, WORK, &self.shown, 0)?;
        one_plane(bus, |bus| {
            self.keep(bus, &self.mask_plane, &self.under_mask, true)?;
            self.keep(bus, &self.cursor_plane, &self.under_cursor, true)
        })
    }

    /// The dot of the screen that the top left of the shape is on.
    fn corner(&self, bus: &mut RamBus) -> Step<(i32, i32)> {
        let mut away = |place: &Field, hot: &Field| -> Step<i32> {
            let place = read_u16(bus, WORK, place)?;
            let hot = read_u16(bus, WORK, hot)?;
            Ok(i32::from(place.wrapping_sub(hot) as i16))
        };
        Ok((away(&self.x, &self.hot_x)?, away(&self.y, &self.hot_y)?))
    }

    /// Copy what is under the cursor to the work, or back. The area is 16
    /// lines of two words, or of one word at the right edge.
    fn keep(&self, bus: &mut RamBus, plane: &Field, under: &Field, back: bool) -> Step {
        let plane = read_u32(bus, WORK, plane)?;
        let (x, y) = self.corner(bus)?;
        let column = x.max(0) as u32 / 16 * 2;
        let top = y.max(0);
        let words = if column >= LINE_BYTES - 2 { 1 } else { 2 };
        let mut kept = under.offset;
        for line in top..(top + SIZE).min(SIDE) {
            for word_at in 0..words {
                let screen = on_screen(plane, line as u32 * LINE_BYTES + column + word_at * 2);
                let (from, to) = if back { (kept, screen) } else { (screen, kept) };
                let value = word(bus, from)?;
                set_word(bus, to, value)?;
                kept += 2;
            }
        }
        Ok(())
    }

    /// A shape is 16 words of dots to leave alone and 16 words of dots to set.
    fn paint(&self, bus: &mut RamBus) -> Step {
        let cursor = read_u32(bus, WORK, &self.cursor_plane)?;
        let mask = read_u32(bus, WORK, &self.mask_plane)?;
        let frame = read_u16(bus, WORK, &self.frame)?;
        let shape = reached(bus.read_long(GuestAddr(self.frame_at(frame))))?;
        let (x, y) = self.corner(bus)?;
        for line in 0..SIZE {
            if !(0..SIDE).contains(&(y + line)) {
                continue;
            }
            let at = shape.wrapping_add(line as u32 * 2);
            let cover = !word(bus, at)?;
            let dots = word(bus, at.wrapping_add(32))?;
            let row = (y + line) as u32 * LINE_BYTES;
            for column in [x.div_euclid(16), x.div_euclid(16) + 1] {
                if !(0..SIDE / 16).contains(&column) {
                    continue;
                }
                // The part of the shape that falls into this word.
                let shift = x - column * 16;
                let part = |value: u16| match shift {
                    0..=15 => value >> shift,
                    -15..=-1 => value << -shift,
                    _ => 0,
                };
                let at = row + column as u32 * 2;
                let on_mask = on_screen(mask, at);
                let on_cursor = on_screen(cursor, at);
                let old = word(bus, on_cursor)?;
                set_word(bus, on_cursor, old & !part(cover) | part(dots))?;
                let old = word(bus, on_mask)?;
                set_word(bus, on_mask, old | part(cover))?;
            }
        }
        Ok(())
    }

    // ---- Calls ----

    fn set_place(&self, bus: &mut RamBus, x: u16, y: u16) -> Step {
        write_u16(bus, WORK, &self.x, x)?;
        write_u16(bus, WORK, &self.y, y)
    }

    fn place(&self, bus: &mut RamBus) -> Step<(u16, u16)> {
        Ok((read_u16(bus, WORK, &self.x)?, read_u16(bus, WORK, &self.y)?))
    }

    /// `_MS_GETDT`: the last packet.
    fn last_packet(&self, bus: &mut RamBus) -> Step<u32> {
        let mut bytes = [0; 4];
        for (byte, field) in bytes.iter_mut().zip([
            &self.moved_x,
            &self.moved_y,
            &self.left_button,
            &self.right_button,
        ]) {
            *byte = read_u16(bus, WORK, field)? as u8;
        }
        Ok(u32::from_be_bytes(bytes))
    }

    /// `_MS_CURST`. A place outside the limits is refused.
    fn jump(&self, bus: &mut RamBus, x: u16, y: u16) -> Step<u32> {
        let mut inside = |place: u16, low: &Field, high: &Field| -> Step<bool> {
            let low = read_u16(bus, WORK, low)?;
            let high = read_u16(bus, WORK, high)?;
            Ok(place.wrapping_sub(low) <= high.wrapping_sub(low))
        };
        if !inside(y, &self.top, &self.bottom)? || !inside(x, &self.left, &self.right)? {
            return Ok(REFUSED);
        }
        self.while_hidden(bus, |bus| self.set_place(bus, x, y))?;
        Ok(0)
    }

    /// `_MS_LIMIT`. The cursor moves inside.
    fn set_limits(
        &self,
        bus: &mut RamBus,
        (left, top): (u16, u16),
        (right, bottom): (u16, u16),
    ) -> Step<u32> {
        if left >= right || right >= LIMIT_X || top >= bottom || bottom >= LIMIT_Y {
            return Ok(REFUSED);
        }
        self.while_hidden(bus, |bus| {
            for (field, value) in [
                (&self.left, left),
                (&self.top, top),
                (&self.right, right),
                (&self.bottom, bottom),
            ] {
                write_u16(bus, WORK, field, value)?;
            }
            let (x, y) = self.place(bus)?;
            let inside = |place: u16, low: u16, high: u16| {
                (place as i16).max(low as i16).min(high as i16) as u16
            };
            self.set_place(bus, inside(x, left, right), inside(y, top, bottom))
        })?;
        Ok(0)
    }

    fn shape(&self, bus: &mut RamBus, number: u16) -> Step<u32> {
        let at = self.shapes.offset + u32::from(number % SHAPES) * 4;
        reached(bus.read_long(GuestAddr(at)))
    }

    fn use_hot_spot(&self, bus: &mut RamBus, shape: u32) -> Step {
        for (field, at) in [(&self.hot_x, shape), (&self.hot_y, shape.wrapping_add(2))] {
            let dots = word(bus, at)?;
            let dots = if dots < SIZE as u16 { dots } else { 0 };
            write_u16(bus, WORK, field, dots)?;
        }
        Ok(())
    }

    /// `_MS_PATST`.
    fn define(&self, bus: &mut RamBus, number: u16, shape: u32) -> Step {
        if number >= SHAPES {
            return Ok(());
        }
        let at = self.shapes.offset + u32::from(number) * 4;
        self.while_hidden(bus, |bus| reached(bus.write_long(GuestAddr(at), shape)))
    }

    /// `_MS_SEL` with one shape and `_MS_SEL2` with a list that turns.
    fn select(&self, bus: &mut RamBus, numbers: &[u16], turns: bool) -> Step {
        self.while_hidden(bus, |bus| {
            for (frame, number) in (0..).zip(numbers) {
                let shape = self.shape(bus, *number)?;
                if frame == 0 {
                    self.use_hot_spot(bus, shape)?;
                }
                let at = GuestAddr(self.frame_at(frame));
                reached(bus.write_long(at, shape.wrapping_add(4)))?;
            }
            if turns {
                let end = GuestAddr(self.frame_at(numbers.len() as u16));
                reached(bus.write_long(end, 0))?;
            }
            write_u16(bus, WORK, &self.frame, 0)?;
            write_u16(bus, WORK, &self.frame_ticks, 0)?;
            write_u8(bus, WORK, &self.animated, if turns { 0xFF } else { 0 })
        })
    }

    fn select_list(&self, bus: &mut RamBus, list: u32) -> Step {
        let mut numbers = Vec::new();
        for index in 0..FRAMES {
            match word(bus, list.wrapping_add(index * 2))? {
                0xFFFF => break,
                number => numbers.push(number),
            }
        }
        self.select(bus, &numbers, true)
    }

    /// `_MS_OFFTM` and `_MS_ONTM`: how long until the button is up or down.
    /// 0 means that the mouse moved, and -1 that the time ran out.
    fn watch(
        &self,
        bus: &mut RamBus,
        watches: &mut Watches,
        caller: Caller,
        (right, until_down): (bool, bool),
        limit: u16,
    ) -> Step<Answer> {
        let (x, y) = self.place(bus)?;
        let known = watches.iter().rposition(|watch| watch.caller == caller);
        let index = known.unwrap_or_else(|| {
            if watches.len() == DEEPEST {
                watches.remove(0);
            }
            watches.push(Watch {
                caller,
                began: bus.elapsed(),
                x,
                y,
            });
            watches.len() - 1
        });
        let since = watches[index];
        let still = read_u16(bus, WORK, &self.still)? as i16;
        let far = |now: u16, then: u16| {
            let dots = now.wrapping_sub(then) as i16;
            dots > still || dots.wrapping_neg() > still
        };
        let button = if right {
            &self.right_button
        } else {
            &self.left_button
        };
        let down = read_u16(bus, WORK, button)? != 0;
        let units = 1 + bus.elapsed().saturating_sub(since.began) / WATCH_CYCLES;
        let answer = if far(x, since.x) || far(y, since.y) {
            0
        } else if down == until_down {
            units.min(0xFFFF) as u32
        } else if limit > 1 && units >= u64::from(limit) {
            0xFFFF
        } else {
            return Ok(Answer::Wait);
        };
        // Whatever waited inside this call is over too.
        watches.truncate(index);
        Ok(Answer::Done(answer))
    }

    /// `None` for another function. `watches` is kept by the caller while
    /// calls wait.
    pub fn call(
        &self,
        function: u16,
        bus: &mut RamBus,
        [d1, d2, a1]: [u32; 3],
        arrow: u32,
        (watches, caller): (&mut Watches, Caller),
    ) -> Step<Option<Answer>> {
        let pair = |value: u32| ((value >> 16) as u16, value as u16);
        let plain = |()| u32::from(function);
        let d0 = match function {
            0x70 => {
                self.hide(bus)?;
                self.reset(bus, arrow).map(plain)?
            }
            0x71 => self.show(bus).map(plain)?,
            0x72 => self.hide(bus).map(plain)?,
            0x73 => match read_u8(bus, WORK, &self.shown)? {
                0 => 0,
                _ => 0xFFFF,
            },
            0x74 => self.last_packet(bus)?,
            0x75 => {
                let (x, y) = self.place(bus)?;
                u32::from(x) << 16 | u32::from(y)
            }
            0x76 => {
                let (x, y) = pair(d1);
                self.jump(bus, x, y)?
            }
            0x77 => self.set_limits(bus, pair(d1), pair(d2))?,
            0x78 | 0x79 => {
                let what = (d1 as u16 != 0, function == 0x79);
                return self.watch(bus, watches, caller, what, d2 as u16).map(Some);
            }
            0x7A => self.define(bus, d1 as u16, a1).map(plain)?,
            0x7B => self.select(bus, &[d1 as u16], false).map(plain)?,
            0x7C => self.select_list(bus, a1).map(plain)?,
            // `_SKEY_MOD`: M3 has no on-screen keyboard, so it is always off.
            0x7D => 0,
            _ => return Ok(None),
        };
        Ok(Some(Answer::Done(d0)))
    }
}

/// Dots the cursor moves for dots of the mouse: more, the faster it goes.
fn faster(dots: i16) -> i16 {
    let way = dots.unsigned_abs();
    let quick = way * (way / 8).max(1);
    let far = (quick + quick / 4) as i16;
    if dots < 0 {
        -far
    } else {
        far
    }
}

/// Address in the text VRAM. It wraps there, so that a damaged work area cannot
/// send a write elsewhere.
fn on_screen(plane: u32, offset: u32) -> u32 {
    let offset = plane.wrapping_sub(TVRAM_BASE).wrapping_add(offset);
    (TVRAM_BASE + offset % TVRAM_LEN) & !1
}

/// Let text writes reach only the plane of their address for `action`.
fn one_plane(bus: &mut RamBus, action: impl FnOnce(&mut RamBus) -> Step) -> Step {
    let mode = reached(bus.read_word(ACCESS_MODE))?;
    reached(bus.write_word(ACCESS_MODE, mode & !JOINED_PLANES))?;
    action(bus)?;
    reached(bus.write_word(ACCESS_MODE, mode))
}

/// A pointer drawn for M3, two dots down for each dot across: the hot spot, the
/// dots to leave alone, the dots to set. The ROM's own shapes are its artwork.
pub fn arrow() -> [u16; 34] {
    let mut shape = [0; 34];
    for line in 0..16u32 {
        let width = match line {
            0..=13 => line / 2 + 2,
            _ => 3,
        };
        let left = |dots: u32| !(0xFFFFu16 >> dots);
        shape[2 + line as usize] = !left(width);
        if (1..15).contains(&line) {
            shape[18 + line as usize] = left(width - 1) & 0x7FFF;
        }
    }
    shape
}

xnr_types::keep!(Caller { pc, sp, supervisor });
xnr_types::keep!(Watch {
    caller,
    began,
    x,
    y
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fast_mouse_goes_further_the_same_way() {
        for (dots, far) in [(0, 0), (3, 3), (-4, -5), (20, 50), (-128, -2560)] {
            assert_eq!(faster(dots), far, "{dots}");
        }
    }

    #[test]
    fn the_arrow_sets_only_dots_that_it_covers() {
        let shape = arrow();
        for line in 0..16 {
            assert_eq!(shape[2 + line] & shape[18 + line], 0);
        }
    }
}
