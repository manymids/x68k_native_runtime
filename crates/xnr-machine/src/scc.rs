//! The Z8530 serial controller (`$E98000`–`$E98007`). Channel B has the mouse,
//! channel A has nothing on its RS-232C connector.
//!
//! Written from the technical manual of the Z8530 and "Inside X68000". What
//! comes from where, and what they leave open, is in `docs/device-sources.md`.

use std::collections::VecDeque;

/// A byte of the mouse, 11 bits at 4,800 bps, in cycles of 10 MHz.
const MOUSE_CYCLES: i32 = 22_917;

const A: usize = 0;
const B: usize = 1;

/// Characters the receiver holds.
const DEPTH: usize = 3;

// Write register 9, one for both channels.
const WITH_STATUS: u8 = 0x01;
const NO_VECTOR: u8 = 0x02;
const MASTER_ENABLE: u8 = 0x08;
const STATUS_HIGH: u8 = 0x10;

// Write registers 3 and 5.
const RECEIVES: u8 = 0x01;
const READY_TO_SEND: u8 = 0x02;
const SENDS: u8 = 0x08;

// Read register 0.
const AVAILABLE: u8 = 0x01;
const ROOM: u8 = 0x04;
const UNDERRUN: u8 = 0x40;

/// Read register 1 with nothing wrong: all is sent, and the residue code of a
/// line without frames.
const SENT_ALL: u8 = 0x07;
const OVERRUN: u8 = 0x20;

/// Causes of an interrupt in channel B. Those of channel A are 4 more.
const SEND_EMPTY: u8 = 0;
const CHARACTER: u8 = 2;
const SPECIAL: u8 = 3;
/// What the vector says when nothing asks.
const NOTHING: u8 = 3;

#[derive(Debug, Clone, Default)]
struct Channel {
    /// As written. Registers 2 and 9 are in `Scc`.
    registers: [u8; 16],
    /// Characters, and whether each took the place of a lost one.
    received: VecDeque<(u8, bool)>,
    last: u8,
    /// Kept until the program resets it.
    overrun: bool,
    /// The next character asks, in the mode for a first one.
    waits_for_first: bool,
    /// A byte is in the send buffer.
    holds_byte: bool,
    /// The send buffer has become empty.
    send_asks: bool,
}

xnr_types::keep!(Channel {
    registers,
    received,
    last,
    overrun,
    waits_for_first,
    holds_byte,
    send_asks,
});

impl Channel {
    fn reset(&mut self) {
        // The time constant stays.
        let (low, high) = (self.registers[12], self.registers[13]);
        *self = Self {
            waits_for_first: true,
            ..Self::default()
        };
        self.registers[12] = low;
        self.registers[13] = high;
        self.registers[15] = 0xF8;
    }

    fn is_special(&self) -> bool {
        self.overrun || self.received.front().is_some_and(|(_, lost)| *lost)
    }

    /// The cause for the receiver, if it asks.
    fn receive_cause(&self) -> Option<u8> {
        let there = !self.received.is_empty();
        let special = self.is_special();
        let asks = match self.registers[1] >> 3 & 3 {
            0 => false,
            1 => there && self.waits_for_first || special,
            2 => there,
            _ => special,
        };
        asks.then_some(if special { SPECIAL } else { CHARACTER })
    }

    fn cause(&self) -> Option<u8> {
        self.receive_cause()
            .or_else(|| self.send_asks.then_some(SEND_EMPTY))
    }

    fn receive(&mut self, byte: u8) {
        if self.registers[3] & RECEIVES == 0 {
            return;
        }
        if self.received.len() < DEPTH {
            self.received.push_back((byte, false));
        } else if let Some(newest) = self.received.back_mut() {
            *newest = (byte, true);
        }
    }

    fn take(&mut self) -> u8 {
        if let Some((byte, lost)) = self.received.pop_front() {
            self.last = byte;
            self.overrun |= lost;
            self.waits_for_first = false;
        }
        self.last
    }

    /// Nothing listens at the other end, so a byte leaves at once.
    fn send(&mut self) {
        if self.holds_byte && self.registers[5] & SENDS != 0 {
            self.holds_byte = false;
            self.send_asks = self.registers[1] & 2 != 0;
        }
    }

    fn put(&mut self) {
        self.holds_byte = true;
        self.send_asks = false;
        self.send();
    }

    fn command(&mut self, command: u8) {
        match command {
            4 => self.waits_for_first = true,
            5 => self.send_asks = false,
            6 => self.overrun = false,
            // External conditions do not change here, and nothing is marked as
            // in service.
            _ => {}
        }
    }

    fn write(&mut self, register: usize, value: u8) {
        self.registers[register] = value;
        match register {
            1 if value & 2 == 0 => self.send_asks = false,
            5 => self.send(),
            _ => {}
        }
    }

    fn state(&self) -> u8 {
        UNDERRUN
            | if self.received.is_empty() {
                0
            } else {
                AVAILABLE
            }
            | if self.holds_byte { 0 } else { ROOM }
    }
}

#[derive(Debug, Clone)]
pub struct Scc {
    channels: [Channel; 2],
    /// The register that the next access to a command port is for.
    pointer: u8,
    vector: u8,
    control: u8,
    /// How far the mouse went since it last began to send.
    across: i32,
    down: i32,
    buttons: u8,
    /// What the mouse still has to send.
    packet: VecDeque<u8>,
    /// Cycles until the first byte of `packet` is here.
    packet_left: i32,
}

xnr_types::keep!(Scc {
    channels,
    pointer,
    vector,
    control,
    across,
    down,
    buttons,
    packet,
    packet_left,
});

impl Default for Scc {
    fn default() -> Self {
        Self::new()
    }
}

/// The byte for a distance, and the bits for one that is too far: bit 0 above,
/// bit 1 below.
fn distance(moved: i32) -> (u8, u8) {
    let near = moved.clamp(-128, 127);
    (
        near as u8,
        u8::from(moved > near) | u8::from(moved < near) << 1,
    )
}

impl Scc {
    #[must_use]
    pub fn new() -> Self {
        let mut scc = Self {
            channels: std::array::from_fn(|_| Channel::default()),
            pointer: 0,
            vector: 0,
            control: 0,
            across: 0,
            down: 0,
            buttons: 0,
            packet: VecDeque::new(),
            packet_left: 0,
        };
        scc.channels.iter_mut().for_each(Channel::reset);
        scc
    }

    pub fn move_mouse(&mut self, across: i32, down: i32) {
        self.across = self.across.saturating_add(across);
        self.down = self.down.saturating_add(down);
    }

    /// Bit 0 is the left button, bit 1 the right one.
    pub fn press_mouse(&mut self, buttons: u8) {
        self.buttons = buttons & 3;
    }

    #[must_use]
    pub fn buttons(&self) -> u8 {
        self.buttons
    }

    /// Let the mouse send for `cycles`.
    pub fn pass(&mut self, cycles: i32) {
        if self.packet.is_empty() {
            return;
        }
        self.packet_left -= cycles.max(0);
        while self.packet_left <= 0 {
            let Some(byte) = self.packet.pop_front() else {
                break;
            };
            self.channels[B].receive(byte);
            self.packet_left += MOUSE_CYCLES;
        }
    }

    /// The mouse begins when its control line falls. What comes while it sends
    /// is not heard.
    fn call_mouse(&mut self) {
        if !self.packet.is_empty() {
            return;
        }
        let (across, far_across) = distance(std::mem::take(&mut self.across));
        let (down, far_down) = distance(std::mem::take(&mut self.down));
        let state = self.buttons | far_across << 4 | far_down << 6;
        self.packet.extend([state, across, down]);
        self.packet_left = MOUSE_CYCLES;
    }

    pub fn read(&mut self, address: u32) -> u8 {
        match address & 0xFF {
            1 => self.read_register(B),
            3 => self.channels[B].take(),
            5 => self.read_register(A),
            7 => self.channels[A].take(),
            _ => 0,
        }
    }

    fn read_register(&mut self, index: usize) -> u8 {
        let register = std::mem::take(&mut self.pointer);
        match register {
            0 | 4 => self.channels[index].state(),
            1 | 5 => {
                SENT_ALL
                    | if self.channels[index].is_special() {
                        OVERRUN
                    } else {
                        0
                    }
            }
            2 | 6 if index == A => self.vector,
            2 | 6 => self.with_cause(self.cause().unwrap_or(NOTHING)),
            3 | 7 if index == A => self.pending(),
            8 => self.channels[index].take(),
            12 | 13 => self.channels[index].registers[usize::from(register)],
            9 => self.channels[index].registers[13],
            11 | 15 => self.channels[index].registers[15] & 0xFA,
            _ => 0,
        }
    }

    pub fn write(&mut self, address: u32, value: u8) {
        match address & 0xFF {
            1 => self.write_register(B, value),
            3 => self.channels[B].put(),
            5 => self.write_register(A, value),
            7 => self.channels[A].put(),
            _ => {}
        }
    }

    fn write_register(&mut self, index: usize, value: u8) {
        match std::mem::take(&mut self.pointer) {
            0 => {
                let command = value >> 3 & 7;
                self.pointer = value & 7 | if command == 1 { 8 } else { 0 };
                self.channels[index].command(command);
            }
            2 => self.vector = value,
            8 => self.channels[index].put(),
            9 => {
                self.control = value & 0x1F;
                if value & 0x80 != 0 {
                    self.channels[A].reset();
                }
                if value & 0x40 != 0 {
                    self.channels[B].reset();
                }
            }
            register => {
                let raised = |scc: &Self| scc.channels[B].registers[5] & READY_TO_SEND != 0;
                let before = raised(self);
                self.channels[index].write(usize::from(register), value);
                if raised(self) && !before {
                    self.call_mouse();
                }
            }
        }
    }

    /// The first cause that asks. All of channel A come before channel B.
    fn cause(&self) -> Option<u8> {
        let of_a = self.channels[A].cause().map(|cause| cause + 4);
        of_a.or_else(|| self.channels[B].cause())
    }

    /// Read register 3.
    fn pending(&self) -> u8 {
        let of = |channel: &Channel| {
            u8::from(channel.receive_cause().is_some()) << 2 | u8::from(channel.send_asks) << 1
        };
        of(&self.channels[A]) << 3 | of(&self.channels[B])
    }

    /// The vector with `cause` in bits 3 to 1, or the other way round in bits
    /// 4 to 6.
    fn with_cause(&self, cause: u8) -> u8 {
        if self.control & STATUS_HIGH == 0 {
            self.vector & !0x0E | cause << 1
        } else {
            let turned = (cause & 1) << 6 | (cause & 2) << 4 | (cause & 4) << 2;
            self.vector & !0x70 | turned
        }
    }

    #[must_use]
    pub fn has_interrupt(&self) -> bool {
        self.control & MASTER_ENABLE != 0 && self.cause().is_some()
    }

    /// `None` leaves the vector to the CPU.
    #[must_use]
    pub fn interrupt_vector(&self) -> Option<u8> {
        if self.control & NO_VECTOR != 0 {
            None
        } else if self.control & WITH_STATUS == 0 {
            Some(self.vector)
        } else {
            Some(self.with_cause(self.cause().unwrap_or(NOTHING)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMAND_B: u32 = 0x00E9_8001;
    const DATA_B: u32 = 0x00E9_8003;
    const COMMAND_A: u32 = 0x00E9_8005;
    const DATA_A: u32 = 0x00E9_8007;

    fn set(scc: &mut Scc, port: u32, register: u8, value: u8) {
        scc.write(port, register);
        scc.write(port, value);
    }

    fn get(scc: &mut Scc, port: u32, register: u8) -> u8 {
        scc.write(port, register);
        scc.read(port)
    }

    /// As the system sets it for the mouse.
    fn ready() -> Scc {
        let mut scc = Scc::new();
        set(&mut scc, COMMAND_A, 2, 0x50);
        set(&mut scc, COMMAND_A, 9, 0x09);
        set(&mut scc, COMMAND_B, 3, 0xC1);
        set(&mut scc, COMMAND_B, 1, 0x10);
        scc
    }

    fn call(scc: &mut Scc) {
        set(scc, COMMAND_B, 5, 0x60);
        set(scc, COMMAND_B, 5, 0x62);
    }

    fn packet(scc: &mut Scc) -> [u8; 3] {
        call(scc);
        std::array::from_fn(|_| {
            scc.pass(MOUSE_CYCLES);
            scc.read(DATA_B)
        })
    }

    #[test]
    fn it_reads_as_after_a_reset() {
        let mut scc = Scc::new();
        for port in [COMMAND_A, COMMAND_B] {
            assert_eq!(scc.read(port), 0x44);
            assert_eq!(get(&mut scc, port, 1), 0x07);
            assert_eq!(get(&mut scc, port, 15), 0xF8);
        }
        assert_eq!((scc.read(0x00E9_8000), scc.read(0x00E9_8009)), (0, 0));
        assert!(!scc.has_interrupt());
    }

    #[test]
    fn the_pointer_is_for_one_access_and_for_both_channels() {
        let mut scc = Scc::new();
        set(&mut scc, COMMAND_A, 12, 0x1F);
        assert_eq!(get(&mut scc, COMMAND_A, 12), 0x1F);
        assert_eq!(scc.read(COMMAND_A), 0x44);
        // A data port does not touch it, and the other channel can use it.
        scc.write(COMMAND_B, 0x0C);
        scc.read(DATA_A);
        assert_eq!(scc.read(COMMAND_A), 0x1F);
        scc.write(COMMAND_A, 2);
        scc.write(COMMAND_B, 0x51);
        assert_eq!(get(&mut scc, COMMAND_A, 2), 0x51);
    }

    #[test]
    fn a_packet_takes_the_time_of_three_bytes() {
        let mut scc = ready();
        scc.move_mouse(5, -3);
        scc.press_mouse(2);
        call(&mut scc);
        scc.pass(MOUSE_CYCLES - 1);
        assert!(!scc.has_interrupt());
        for byte in [0x02, 5, 0xFD] {
            scc.pass(1);
            assert!(scc.has_interrupt());
            assert_eq!(scc.interrupt_vector(), Some(0x54));
            assert_eq!(scc.read(COMMAND_B) & AVAILABLE, AVAILABLE);
            assert_eq!(get(&mut scc, COMMAND_A, 3), 0x04);
            assert_eq!(get(&mut scc, COMMAND_B, 3), 0);
            assert_eq!(scc.read(DATA_B), byte);
            assert!(!scc.has_interrupt());
            scc.pass(MOUSE_CYCLES - 1);
        }
        scc.pass(10 * MOUSE_CYCLES);
        assert!(!scc.has_interrupt());
    }

    #[test]
    fn the_mouse_tells_what_happened_since_the_last_packet() {
        let mut scc = ready();
        scc.press_mouse(0xFF);
        assert_eq!(packet(&mut scc), [3, 0, 0]);
        scc.move_mouse(200, -300);
        assert_eq!(packet(&mut scc), [0x93, 0x7F, 0x80]);
        scc.move_mouse(-129, 128);
        assert_eq!(packet(&mut scc), [0x63, 0x80, 0x7F]);
        scc.move_mouse(i32::MAX, i32::MIN);
        scc.move_mouse(i32::MAX, i32::MIN);
        scc.press_mouse(0);
        assert_eq!(packet(&mut scc), [0x90, 0x7F, 0x80]);
        assert_eq!(packet(&mut scc), [0, 0, 0]);
    }

    #[test]
    fn only_a_change_of_the_line_calls_the_mouse() {
        let mut scc = ready();
        call(&mut scc);
        // Again while it sends, and then with no change.
        scc.move_mouse(1, 1);
        call(&mut scc);
        set(&mut scc, COMMAND_B, 5, 0x62);
        for _ in 0..3 {
            scc.pass(MOUSE_CYCLES);
            assert_eq!(scc.read(DATA_B), 0);
        }
        set(&mut scc, COMMAND_B, 5, 0x62);
        set(&mut scc, COMMAND_A, 5, 0x62);
        scc.pass(4 * MOUSE_CYCLES);
        assert!(!scc.has_interrupt());
        assert_eq!(packet(&mut scc), [0, 1, 1]);
    }

    #[test]
    fn a_receiver_that_is_off_hears_nothing() {
        let mut scc = ready();
        set(&mut scc, COMMAND_B, 3, 0xC0);
        call(&mut scc);
        scc.pass(3 * MOUSE_CYCLES);
        assert_eq!(scc.read(COMMAND_B) & AVAILABLE, 0);
    }

    #[test]
    fn a_fourth_character_takes_the_place_of_the_third() {
        let mut scc = ready();
        scc.move_mouse(1, 2);
        call(&mut scc);
        scc.pass(3 * MOUSE_CYCLES);
        scc.press_mouse(1);
        call(&mut scc);
        scc.pass(MOUSE_CYCLES);
        assert_eq!((scc.read(DATA_B), scc.interrupt_vector()), (0, Some(0x54)));
        assert_eq!((scc.read(DATA_B), scc.interrupt_vector()), (1, Some(0x56)));
        assert_eq!(scc.read(DATA_B), 1);
        assert_eq!(get(&mut scc, COMMAND_B, 1), 0x27);
        scc.write(COMMAND_B, 0x30);
        assert_eq!(get(&mut scc, COMMAND_B, 1), 0x07);
    }

    #[test]
    fn the_receiver_asks_in_its_mode() {
        for (mode, asks) in [(0x00, false), (0x08, true), (0x10, true), (0x18, false)] {
            let mut scc = ready();
            set(&mut scc, COMMAND_B, 1, mode);
            call(&mut scc);
            scc.pass(2 * MOUSE_CYCLES);
            assert_eq!(scc.has_interrupt(), asks);
            scc.read(DATA_B);
            assert_eq!(scc.has_interrupt(), mode == 0x10);
            // Ask with the next one again.
            scc.write(COMMAND_B, 0x20);
            assert_eq!(scc.has_interrupt(), asks);
        }
    }

    #[test]
    fn the_vector_can_say_why() {
        let mut scc = ready();
        assert_eq!(get(&mut scc, COMMAND_B, 2), 0x56);
        call(&mut scc);
        scc.pass(MOUSE_CYCLES);
        for (control, vector) in [(0x08, Some(0x50)), (0x0A, None), (0x19, Some(0x20))] {
            set(&mut scc, COMMAND_A, 9, control);
            assert!(scc.has_interrupt());
            assert_eq!(scc.interrupt_vector(), vector);
        }
        set(&mut scc, COMMAND_A, 9, 0x01);
        assert!(!scc.has_interrupt());
        assert_eq!(get(&mut scc, COMMAND_A, 2), 0x50);
        assert_eq!(get(&mut scc, COMMAND_B, 2), 0x54);
    }

    #[test]
    fn a_byte_that_is_sent_makes_room_at_once() {
        let mut scc = ready();
        set(&mut scc, COMMAND_A, 1, 0x02);
        assert!(!scc.has_interrupt());
        scc.write(DATA_A, 1);
        assert_eq!(scc.read(COMMAND_A), 0x40);
        set(&mut scc, COMMAND_A, 5, SENDS);
        assert_eq!(scc.read(COMMAND_A), 0x44);
        assert_eq!(scc.interrupt_vector(), Some(0x58));
        assert_eq!(get(&mut scc, COMMAND_A, 3), 0x10);
        scc.write(COMMAND_A, 0x28);
        assert!(!scc.has_interrupt());
        scc.write(DATA_A, 1);
        assert!(scc.has_interrupt());
        set(&mut scc, COMMAND_B, 9, 0x88);
        assert!(!scc.has_interrupt());
        assert_eq!(get(&mut scc, COMMAND_A, 2), 0x50);
    }

    #[test]
    fn a_reset_is_for_the_channel_it_names() {
        let mut scc = ready();
        call(&mut scc);
        scc.pass(MOUSE_CYCLES);
        set(&mut scc, COMMAND_B, 9, 0x89);
        assert!(scc.has_interrupt());
        set(&mut scc, COMMAND_B, 9, 0x49);
        assert!(!scc.has_interrupt());
        assert_eq!(scc.read(COMMAND_B), 0x44);
    }

    #[test]
    fn no_value_stops_the_host() {
        let mut scc = Scc::new();
        let mut value = 1u32;
        for _ in 0..50_000 {
            value = value.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            scc.write(value >> 8, (value >> 20) as u8);
            scc.read(value >> 9);
            scc.move_mouse(value as i32, (value << 3) as i32);
            scc.pass(value as i32);
            let _ = scc.interrupt_vector();
        }
    }
}
