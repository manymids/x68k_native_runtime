//! The DMA controller, an HD63450 (`$E84000`–`$E840FF`).
//!
//! Written from the data sheet of the compatible MC68450 and "Inside X68000".
//! What comes from where, and what they leave open, is in
//! `docs/device-sources.md`.

/// The bus as the controller sees it.
pub trait DmaPort {
    /// `None` is a bus error.
    fn load(&mut self, address: u32) -> Option<u8>;
    /// The bytes of one bus cycle. `false` is a bus error.
    fn store(&mut self, address: u32, value: &[u8]) -> bool;
    /// Whether the device on `channel` asks for an operand.
    fn requests(&self, channel: usize) -> bool;
}

const CHANNELS: usize = 4;
/// The one register of the whole chip, in the space of the last channel.
const GENERAL: u32 = 0xFF;

// Registers of a channel.
const STATUS: u32 = 0x00;
const ERROR: u32 = 0x01;
const DEVICE: u32 = 0x04;
const OPERATION: u32 = 0x05;
const SEQUENCE: u32 = 0x06;
const CONTROL: u32 = 0x07;
const COUNT: u32 = 0x0A;
const MEMORY_AT: u32 = 0x0C;
const DEVICE_AT: u32 = 0x14;
const BASE_COUNT: u32 = 0x1A;
const BASE_AT: u32 = 0x1C;
const NORMAL_VECTOR: u32 = 0x25;
const ERROR_VECTOR: u32 = 0x27;
const MEMORY_FUNCTION: u32 = 0x29;
const PRIORITY: u32 = 0x2D;
const DEVICE_FUNCTION: u32 = 0x31;
const BASE_FUNCTION: u32 = 0x39;

// The status register.
const COMPLETE: u8 = 0x80;
const BLOCK_COMPLETE: u8 = 0x40;
const DEVICE_ENDED: u8 = 0x20;
const FAILED: u8 = 0x10;
const ACTIVE: u8 = 0x08;
/// What asks for an interrupt, and has to be cleared before a start.
const ENDED: u8 = COMPLETE | BLOCK_COMPLETE | DEVICE_ENDED | FAILED;

// The control register.
const START: u8 = 0x80;
const CONTINUE: u8 = 0x40;
const HALT: u8 = 0x20;
const ABORT: u8 = 0x10;
const INTERRUPT: u8 = 0x08;

// Causes of an error. The last three name a register pair as well.
const BAD_SETTING: u8 = 0x01;
const BAD_TIMING: u8 = 0x02;
const ADDRESS_ERROR: u8 = 0x04;
const BUS_ERROR: u8 = 0x08;
const COUNT_ERROR: u8 = 0x0C;
const ABORTED: u8 = 0x11;
const OF_MEMORY: u8 = 1;
const OF_DEVICE: u8 = 2;
const OF_BASE: u8 = 3;

// Bits 3 and 2 of the operation register.
const ARRAY: u8 = 2;
const LINKED: u8 = 3;

// Bits 1 and 0 of it: what asks for an operand.
const LIMITED: u8 = 0;
const UNLIMITED: u8 = 1;
const OUTSIDE: u8 = 2;

/// The clocks between two turns of a channel that asks by itself.
const TURN: i32 = 200;
/// Clocks of a bus cycle.
const READ_CLOCKS: i32 = 4;
const WRITE_CLOCKS: i32 = 5;
/// The most operands in one turn. A block always ends, and a chain that is a
/// ring comes back too.
const MOST: u64 = 0x1_0000;

/// Where one side of a transfer goes next.
#[derive(Clone, Copy)]
struct Side {
    at: u32,
    /// From one byte of an operand to the next: 2 for an 8-bit device.
    apart: u32,
    /// Bytes in a bus cycle.
    width: usize,
    /// The way to the next operand: 0, 1 or -1.
    way: i32,
    name: u8,
}

impl Side {
    /// Where byte `index` of the operand is.
    fn place(self, index: usize) -> u32 {
        self.at.wrapping_add(index as u32 * self.apart) & 0x00FF_FFFF
    }

    fn past(self, bytes: usize) -> u32 {
        let step = bytes as i32 * self.apart as i32;
        self.at.wrapping_add_signed(self.way * step)
    }

    fn cycles(self, bytes: usize) -> i32 {
        bytes.div_ceil(self.width) as i32
    }
}

#[derive(Debug, Clone, Default)]
struct Channel {
    status: u8,
    error: u8,
    device: u8,
    operation: u8,
    sequence: u8,
    /// `CONTINUE`, `HALT` and `INTERRUPT` only.
    control: u8,
    count: u16,
    base_count: u16,
    memory_at: u32,
    device_at: u32,
    base_at: u32,
    normal_vector: u8,
    error_vector: u8,
    memory_function: u8,
    device_function: u8,
    base_function: u8,
    priority: u8,
    /// No operand has moved since the start.
    fresh: bool,
    /// Clocks that a limited channel may still use, below 0 for too many.
    clocks: i32,
    /// When it was last acknowledged.
    served: u64,
}

xnr_types::keep!(Channel {
    status,
    error,
    device,
    operation,
    sequence,
    control,
    count,
    base_count,
    memory_at,
    device_at,
    base_at,
    normal_vector,
    error_vector,
    memory_function,
    device_function,
    base_function,
    priority,
    fresh,
    clocks,
    served,
});

fn byte_of(value: u32, offset: u32) -> u8 {
    value.to_be_bytes()[offset as usize & 3]
}

fn put_byte(value: &mut u32, offset: u32, byte: u8) {
    let mut bytes = value.to_be_bytes();
    bytes[offset as usize & 3] = byte;
    *value = u32::from_be_bytes(bytes);
}

fn put_half(value: &mut u16, offset: u32, byte: u8) {
    let mut bytes = value.to_be_bytes();
    bytes[offset as usize & 1] = byte;
    *value = u16::from_be_bytes(bytes);
}

fn load_word(port: &mut (impl DmaPort + ?Sized), at: u32) -> Option<u16> {
    let high = port.load(at & 0x00FF_FFFF)?;
    let low = port.load(at.wrapping_add(1) & 0x00FF_FFFF)?;
    Some(u16::from_be_bytes([high, low]))
}

impl Channel {
    fn read(&self, register: u32) -> u8 {
        match register {
            STATUS => self.status,
            ERROR => self.error,
            DEVICE => self.device,
            OPERATION => self.operation,
            SEQUENCE => self.sequence,
            CONTROL => self.control,
            0x0A..=0x0B => self.count.to_be_bytes()[(register - COUNT) as usize],
            0x0C..=0x0F => byte_of(self.memory_at, register - MEMORY_AT),
            0x14..=0x17 => byte_of(self.device_at, register - DEVICE_AT),
            0x1A..=0x1B => self.base_count.to_be_bytes()[(register - BASE_COUNT) as usize],
            0x1C..=0x1F => byte_of(self.base_at, register - BASE_AT),
            NORMAL_VECTOR => self.normal_vector,
            ERROR_VECTOR => self.error_vector,
            MEMORY_FUNCTION => self.memory_function,
            PRIORITY => self.priority,
            DEVICE_FUNCTION => self.device_function,
            BASE_FUNCTION => self.base_function,
            _ => 0,
        }
    }

    /// `true` when the channel has to start.
    fn write(&mut self, register: u32, value: u8) -> bool {
        let describes = matches!(
            register,
            DEVICE | OPERATION | SEQUENCE | 0x0A..=0x0F | 0x14..=0x17 | MEMORY_FUNCTION
                | DEVICE_FUNCTION
        );
        if describes && self.is_active() {
            self.fail(BAD_TIMING);
            return false;
        }
        match register {
            STATUS => {
                self.status &= !(value & !ACTIVE);
                if self.status & FAILED == 0 {
                    self.error = 0;
                }
            }
            DEVICE => self.device = value,
            OPERATION => self.operation = value,
            SEQUENCE => self.sequence = value & 0x0F,
            CONTROL => return self.steer(value),
            0x0A..=0x0B => put_half(&mut self.count, register - COUNT, value),
            0x0C..=0x0F => put_byte(&mut self.memory_at, register - MEMORY_AT, value),
            0x14..=0x17 => put_byte(&mut self.device_at, register - DEVICE_AT, value),
            0x1A..=0x1B => put_half(&mut self.base_count, register - BASE_COUNT, value),
            0x1C..=0x1F => put_byte(&mut self.base_at, register - BASE_AT, value),
            NORMAL_VECTOR => self.normal_vector = value,
            ERROR_VECTOR => self.error_vector = value,
            MEMORY_FUNCTION => self.memory_function = value & 0x0F,
            PRIORITY => self.priority = value & 3,
            DEVICE_FUNCTION => self.device_function = value & 0x0F,
            BASE_FUNCTION => self.base_function = value & 0x0F,
            _ => {}
        }
        false
    }

    fn steer(&mut self, value: u8) -> bool {
        self.control = self.control & CONTINUE | value & (HALT | INTERRUPT);
        if value & ABORT != 0 {
            if self.is_active() {
                self.fail(ABORTED);
            }
            return false;
        }
        if value & START != 0 {
            if self.status & (ENDED | ACTIVE) != 0 {
                self.fail(BAD_TIMING);
                return false;
            }
            self.control |= value & CONTINUE;
            return true;
        }
        if value & CONTINUE != 0 {
            if self.is_active() && self.status & BLOCK_COMPLETE == 0 {
                self.control |= CONTINUE;
            } else {
                self.fail(BAD_TIMING);
            }
        }
        false
    }

    fn is_active(&self) -> bool {
        self.status & ACTIVE != 0
    }

    fn asks(&self) -> bool {
        self.control & INTERRUPT != 0 && self.status & ENDED != 0
    }

    /// The error register keeps the first cause until it is cleared.
    fn fail(&mut self, cause: u8) {
        if self.status & FAILED == 0 {
            self.error = cause;
        }
        self.control &= !CONTINUE;
        self.status = self.status & !ACTIVE | COMPLETE | FAILED;
    }

    /// Only a limited channel looks at them, so the others may use any number.
    fn use_clocks(&mut self, clocks: i32) {
        self.clocks = self.clocks.saturating_sub(clocks);
    }

    fn finish(&mut self) {
        self.status = self.status & !ACTIVE | COMPLETE;
    }

    fn chain(&self) -> u8 {
        self.operation >> 2 & 3
    }

    fn chains(&self) -> bool {
        matches!(self.chain(), ARRAY | LINKED)
    }

    fn request(&self) -> u8 {
        self.operation & 3
    }

    fn is_narrow(&self) -> bool {
        self.device & 0x08 == 0
    }

    fn setting_is_wrong(&self) -> bool {
        let lone = self.operation & 0x30 == 0x00;
        let unpacked = self.operation & 0x30 == 0x30;
        // No device of this machine answers in the one bus cycle of the other
        // kind of transfer.
        let one_address = self.device & 0x20 != 0;
        self.device >> 6 == 1
            || self.chain() == 1
            || self.sequence & 0x03 == 0x03
            || self.sequence & 0x0C == 0x0C
            || one_address
            || self.chains() && self.control & CONTINUE != 0
            || lone && !self.is_narrow() && self.request() >= OUTSIDE
            || unpacked && !self.is_narrow()
    }

    /// Returns the operands that this took.
    fn start(&mut self, port: &mut (impl DmaPort + ?Sized)) -> u64 {
        if self.setting_is_wrong() {
            self.fail(BAD_SETTING);
            return 0;
        }
        if self.chain() == ARRAY && self.base_count == 0 {
            self.fail(COUNT_ERROR | OF_BASE);
            return 0;
        }
        if !self.chains() && self.count == 0 {
            self.fail(COUNT_ERROR | OF_MEMORY);
            return 0;
        }
        self.status |= ACTIVE;
        self.fresh = true;
        self.clocks = 0;
        if self.chains() {
            self.next_of_chain(port);
            1
        } else {
            0
        }
    }

    /// Read the next entry of the table: where a block is, how long it is and,
    /// in a linked one, where the next entry is.
    fn next_of_chain(&mut self, port: &mut (impl DmaPort + ?Sized)) {
        let linked = self.chain() == LINKED;
        if self.base_at & 1 != 0 {
            return self.fail(ADDRESS_ERROR | OF_BASE);
        }
        let mut entry = [0u16; 5];
        let words = if linked { 5 } else { 3 };
        for (index, word) in entry[..words].iter_mut().enumerate() {
            let Some(read) = load_word(port, self.base_at.wrapping_add(index as u32 * 2)) else {
                return self.fail(BUS_ERROR | OF_BASE);
            };
            *word = read;
        }
        let long = |high: u16, low: u16| u32::from(high) << 16 | u32::from(low);
        self.use_clocks(READ_CLOCKS * words as i32);
        if entry[2] == 0 {
            return self.fail(COUNT_ERROR | OF_MEMORY);
        }
        self.memory_at = long(entry[0], entry[1]);
        self.count = entry[2];
        self.memory_function = self.base_function;
        if linked {
            self.base_at = long(entry[3], entry[4]);
        } else {
            self.base_at = self.base_at.wrapping_add(6);
            self.base_count -= 1;
        }
    }

    /// A block has gone. Returns the operands that finding the next one took.
    fn end_block(&mut self, port: &mut (impl DmaPort + ?Sized)) -> u64 {
        let more = match self.chain() {
            ARRAY => self.base_count != 0,
            LINKED => self.base_at != 0,
            _ => {
                if self.control & CONTINUE == 0 {
                    self.finish();
                } else if self.base_count == 0 {
                    self.fail(COUNT_ERROR | OF_BASE);
                } else {
                    self.memory_at = self.base_at;
                    self.count = self.base_count;
                    self.memory_function = self.base_function;
                    self.control &= !CONTINUE;
                    self.status |= BLOCK_COMPLETE;
                }
                return 0;
            }
        };
        if more {
            self.next_of_chain(port);
            1
        } else {
            self.finish();
            0
        }
    }

    /// Move one operand. One that fails leaves the addresses and the count as
    /// they were.
    fn move_operand(&mut self, port: &mut (impl DmaPort + ?Sized)) -> Result<(), u8> {
        let size = match self.operation >> 4 & 3 {
            1 => 2,
            2 => 4,
            _ => 1,
        };
        let way = |bits: u8| match bits & 3 {
            1 => 1,
            2 => -1,
            _ => 0,
        };
        let memory = Side {
            at: self.memory_at,
            apart: 1,
            width: size.min(2),
            way: way(self.sequence >> 2),
            name: OF_MEMORY,
        };
        let narrow = self.is_narrow();
        let device = Side {
            at: self.device_at,
            apart: if narrow { 2 } else { 1 },
            width: if narrow { 1 } else { size.min(2) },
            way: way(self.sequence),
            name: OF_DEVICE,
        };
        for side in [memory, device] {
            if side.width == 2 && side.at & 1 != 0 {
                return Err(ADDRESS_ERROR | side.name);
            }
        }
        let (from, to) = if self.operation & 0x80 == 0 {
            (memory, device)
        } else {
            (device, memory)
        };

        let mut data = [0u8; 4];
        for (index, byte) in data[..size].iter_mut().enumerate() {
            *byte = port.load(from.place(index)).ok_or(BUS_ERROR | from.name)?;
        }
        for (index, part) in data[..size].chunks(to.width).enumerate() {
            if !port.store(to.place(index * to.width), part) {
                return Err(BUS_ERROR | to.name);
            }
        }
        self.memory_at = memory.past(size);
        self.device_at = device.past(size);
        self.count -= 1;
        self.use_clocks(READ_CLOCKS * from.cycles(size) + WRITE_CLOCKS * to.cycles(size));
        self.fresh = false;
        Ok(())
    }

    /// One operand, and what its end brings.
    fn step(&mut self, port: &mut (impl DmaPort + ?Sized)) -> u64 {
        match self.move_operand(port) {
            Ok(()) if self.count == 0 => 1 + self.end_block(port),
            Ok(()) => 1,
            Err(cause) => {
                self.fail(cause);
                0
            }
        }
    }

    fn turn(&mut self, number: usize, rate: u8, port: &mut (impl DmaPort + ?Sized)) -> u64 {
        if !self.is_active() || self.control & HALT != 0 {
            return 0;
        }
        let mut moved = 0;
        match self.request() {
            LIMITED => {
                // What was not used is not saved for later.
                self.clocks = self.clocks.min(0) + (TURN >> ((rate & 3) + 1));
                while self.is_active() && self.clocks > 0 {
                    moved += self.step(port);
                }
            }
            UNLIMITED => {
                while self.is_active() && moved < MOST {
                    moved += self.step(port);
                }
            }
            request => {
                if request != OUTSIDE && self.fresh || port.requests(number) {
                    moved = self.step(port);
                }
            }
        }
        moved
    }
}

#[derive(Debug, Clone)]
pub struct Dmac {
    channels: [Channel; CHANNELS],
    /// The share of the bus for the channels that ask by themselves.
    general: u8,
    operands: u64,
    acknowledged: u64,
}

xnr_types::keep!(Dmac {
    channels,
    general,
    operands,
    acknowledged,
});

impl Default for Dmac {
    fn default() -> Self {
        Self::new()
    }
}

impl Dmac {
    #[must_use]
    pub fn new() -> Self {
        Self {
            channels: std::array::from_fn(|_| Channel {
                normal_vector: 0x0F,
                error_vector: 0x0F,
                ..Channel::default()
            }),
            general: 0,
            operands: 0,
            acknowledged: 0,
        }
    }

    #[must_use]
    pub fn read(&self, address: u32) -> u8 {
        let offset = address & 0xFF;
        if offset == GENERAL {
            return self.general;
        }
        self.channels[(offset >> 6) as usize].read(offset & 0x3F)
    }

    /// A write can start a transfer. One at the full rate holds the bus until
    /// it is done, so the program finds it done.
    pub fn write(&mut self, address: u32, value: u8, port: &mut (impl DmaPort + ?Sized)) {
        let offset = address & 0xFF;
        if offset == GENERAL {
            self.general = value & 0x0F;
            return;
        }
        let number = (offset >> 6) as usize;
        let channel = &mut self.channels[number];
        if channel.write(offset & 0x3F, value) {
            self.operands += channel.start(port);
            if matches!(channel.request(), UNLIMITED | 3) {
                self.turn(number, port);
            }
        }
    }

    /// One turn of `channel` on the bus. `true` when anything has moved.
    pub fn turn(&mut self, channel: usize, port: &mut (impl DmaPort + ?Sized)) -> bool {
        let rate = self.general;
        let moved = self
            .channels
            .get_mut(channel)
            .map_or(0, |at_work| at_work.turn(channel, rate, port));
        self.operands += moved;
        moved != 0
    }

    /// The last transfer of `channel` went to its end.
    #[must_use]
    pub fn is_done(&self, channel: usize) -> bool {
        self.channels
            .get(channel)
            .is_some_and(|channel| channel.status & (COMPLETE | FAILED) == COMPLETE)
    }

    #[must_use]
    pub fn has_interrupt(&self) -> bool {
        self.channels.iter().any(Channel::asks)
    }

    /// The vector of the channel that comes first. It goes on asking until the
    /// program clears its status.
    pub fn acknowledge(&mut self) -> Option<u8> {
        let channel = self
            .channels
            .iter_mut()
            .filter(|channel| channel.asks())
            .min_by_key(|channel| (channel.priority, channel.served))?;
        self.acknowledged += 1;
        channel.served = self.acknowledged;
        Some(if channel.status & FAILED == 0 {
            channel.normal_vector
        } else {
            channel.error_vector
        })
    }

    /// Operands moved since the machine began, entries of tables included.
    #[must_use]
    pub fn operands(&self) -> u64 {
        self.operands
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Memory {
        bytes: Vec<u8>,
        /// Address and length of each store.
        stores: Vec<(u32, usize)>,
        asks: bool,
    }

    impl DmaPort for Memory {
        fn load(&mut self, address: u32) -> Option<u8> {
            self.bytes.get(address as usize).copied()
        }

        fn store(&mut self, address: u32, value: &[u8]) -> bool {
            self.stores.push((address, value.len()));
            let at = address as usize;
            let Some(room) = self.bytes.get_mut(at..at + value.len()) else {
                return false;
            };
            room.copy_from_slice(value);
            true
        }

        fn requests(&self, _channel: usize) -> bool {
            self.asks
        }
    }

    /// Byte `n` holds `n`, and the last address is `$FFF`.
    fn memory() -> Memory {
        Memory {
            bytes: (0..0x1000).map(|at| at as u8).collect(),
            stores: Vec::new(),
            asks: true,
        }
    }

    const UP: u8 = 0x05;

    fn put(dmac: &mut Dmac, port: &mut Memory, register: u32, value: &[u8]) {
        for (at, byte) in (register..).zip(value) {
            dmac.write(0x00E8_4000 + at, *byte, port);
        }
    }

    fn long(dmac: &mut Dmac, port: &mut Memory, register: u32, value: u32) {
        put(dmac, port, register, &value.to_be_bytes());
    }

    fn half(dmac: &mut Dmac, port: &mut Memory, register: u32, value: u16) {
        put(dmac, port, register, &value.to_be_bytes());
    }

    /// Channel 0 with a 16-bit device, `$100` to `$800`, not yet started.
    fn ready(operation: u8, count: u16) -> (Dmac, Memory) {
        let (mut dmac, mut port) = (Dmac::new(), memory());
        put(&mut dmac, &mut port, DEVICE, &[0x08, operation, UP]);
        half(&mut dmac, &mut port, COUNT, count);
        long(&mut dmac, &mut port, MEMORY_AT, 0x100);
        long(&mut dmac, &mut port, DEVICE_AT, 0x800);
        (dmac, port)
    }

    fn start(dmac: &mut Dmac, port: &mut Memory) {
        put(dmac, port, CONTROL, &[START]);
    }

    fn outcome(dmac: &Dmac) -> (u8, u8) {
        (dmac.read(STATUS), dmac.read(ERROR))
    }

    #[test]
    fn the_registers_keep_what_they_have_and_the_rest_reads_0() {
        let (mut dmac, mut port) = (Dmac::new(), memory());
        assert_eq!((dmac.read(0x25), dmac.read(0xE7)), (0x0F, 0x0F));
        for at in 0..0x100 {
            if at & 0x3F != CONTROL {
                dmac.write(at, 0xFF, &mut port);
            }
        }
        for (at, value) in [
            (0x00, 0),
            (0x02, 0),
            (0x04, 0xFF),
            (0x06, 0x0F),
            (0x07, 0),
            (0x0C, 0xFF),
            (0x10, 0),
            (0x29, 0x0F),
            (0x2D, 3),
            (0x3F, 0),
            (0xFF, 0x0F),
        ] {
            assert_eq!(dmac.read(at), value, "{at:02X}");
        }
    }

    #[test]
    fn the_full_rate_is_done_when_the_program_goes_on() {
        let (mut dmac, mut port) = ready(0x21, 4);
        start(&mut dmac, &mut port);
        assert_eq!(port.bytes[0x800..0x810], port.bytes[0x100..0x110]);
        assert_eq!(outcome(&dmac), (COMPLETE, 0));
        assert!(dmac.is_done(0));
        assert_eq!(port.stores.len(), 8);
        assert_eq!(dmac.read(MEMORY_AT + 3), 0x10);
        assert_eq!(dmac.read(DEVICE_AT + 2), 0x08);
        assert_eq!(dmac.operands(), 4);
    }

    #[test]
    fn lone_bytes_go_one_by_one_from_any_address() {
        let (mut dmac, mut port) = ready(0x01, 3);
        long(&mut dmac, &mut port, MEMORY_AT, 0x101);
        start(&mut dmac, &mut port);
        assert_eq!(port.stores, [(0x800, 1), (0x801, 1), (0x802, 1)]);
        assert_eq!(port.bytes[0x800..0x803], [1, 2, 3]);
        let (mut dmac, mut port) = ready(0x01, 2);
        put(&mut dmac, &mut port, SEQUENCE, &[0x04]);
        start(&mut dmac, &mut port);
        assert_eq!(port.stores, [(0x800, 1), (0x800, 1)]);
        assert_eq!(port.bytes[0x800], 1);
    }

    #[test]
    fn a_narrow_device_has_every_second_address() {
        let (mut dmac, mut port) = ready(0x21, 2);
        put(&mut dmac, &mut port, DEVICE, &[0x00]);
        long(&mut dmac, &mut port, DEVICE_AT, 0x801);
        start(&mut dmac, &mut port);
        let places: Vec<_> = (0..8).map(|index| (0x801 + index * 2, 1)).collect();
        assert_eq!(port.stores, places);
        assert_eq!(dmac.read(DEVICE_AT + 3), 0x11);
        // One that stands still starts each operand at the same place.
        let (mut dmac, mut port) = ready(0x11, 2);
        put(&mut dmac, &mut port, DEVICE, &[0x00]);
        put(&mut dmac, &mut port, SEQUENCE, &[0x04]);
        start(&mut dmac, &mut port);
        assert_eq!(
            port.stores,
            [(0x800, 1), (0x802, 1), (0x800, 1), (0x802, 1)]
        );
    }

    #[test]
    fn addresses_go_down_by_the_size_of_an_operand() {
        let (mut dmac, mut port) = ready(0x91, 2);
        put(&mut dmac, &mut port, SEQUENCE, &[0x0A]);
        start(&mut dmac, &mut port);
        // From the device at $800 to the memory at $100.
        assert_eq!(port.stores, [(0x100, 2), (0xFE, 2)]);
        assert_eq!(dmac.read(DEVICE_AT + 3), 0xFC);
        assert_eq!(outcome(&dmac), (COMPLETE, 0));
        let (mut dmac, mut port) = ready(0x01, 2);
        put(&mut dmac, &mut port, SEQUENCE, &[0x0A]);
        start(&mut dmac, &mut port);
        assert_eq!(port.stores, [(0x800, 1), (0x7FF, 1)]);
        assert_eq!(port.bytes[0x7FF..0x801], [0xFF, 0x00]);
    }

    #[test]
    fn a_device_gets_one_operand_for_each_request() {
        let (mut dmac, mut port) = ready(0x32, 2);
        put(&mut dmac, &mut port, DEVICE, &[0x80]);
        port.asks = false;
        start(&mut dmac, &mut port);
        assert!(!dmac.turn(0, &mut port));
        port.asks = true;
        assert!(dmac.turn(0, &mut port));
        assert_eq!(outcome(&dmac), (ACTIVE, 0));
        assert!(dmac.turn(0, &mut port));
        assert!(!dmac.turn(0, &mut port));
        assert!(dmac.is_done(0));
        // The other kind does not wait with the first one.
        let (mut dmac, mut port) = ready(0x33, 2);
        put(&mut dmac, &mut port, DEVICE, &[0x80]);
        port.asks = false;
        start(&mut dmac, &mut port);
        assert_eq!(port.stores.len(), 1);
        assert!(!dmac.turn(0, &mut port));
    }

    #[test]
    fn a_limited_channel_uses_its_share_of_the_bus() {
        let moved = |rate: u8| {
            let (mut dmac, mut port) = ready(0x10, 0x200);
            put(&mut dmac, &mut port, GENERAL, &[rate]);
            start(&mut dmac, &mut port);
            assert!(port.stores.is_empty());
            for _ in 0..36 {
                dmac.turn(0, &mut port);
            }
            port.stores.len()
        };
        // 7,200 clocks, 9 for each word.
        assert_eq!([moved(0), moved(1), moved(2)], [400, 200, 100]);
        // 12 whole clocks in each turn.
        assert_eq!(moved(3), 48);
    }

    #[test]
    fn a_block_can_be_continued_by_another() {
        let (mut dmac, mut port) = ready(0x12, 1);
        half(&mut dmac, &mut port, BASE_COUNT, 2);
        long(&mut dmac, &mut port, BASE_AT, 0x200);
        put(&mut dmac, &mut port, CONTROL, &[START | CONTINUE]);
        dmac.turn(0, &mut port);
        assert_eq!(outcome(&dmac), (BLOCK_COMPLETE | ACTIVE, 0));
        assert_eq!(dmac.read(CONTROL), 0);
        assert_eq!((dmac.read(COUNT + 1), dmac.read(MEMORY_AT + 2)), (2, 2));
        // The next one, once the program has seen this.
        put(&mut dmac, &mut port, STATUS, &[BLOCK_COMPLETE]);
        put(&mut dmac, &mut port, CONTROL, &[CONTINUE]);
        assert_eq!(dmac.read(CONTROL), CONTINUE);
        put(&mut dmac, &mut port, CONTROL, &[0]);
        assert_eq!(dmac.read(CONTROL), CONTINUE);
        half(&mut dmac, &mut port, BASE_COUNT, 0);
        dmac.turn(0, &mut port);
        dmac.turn(0, &mut port);
        assert_eq!(outcome(&dmac), (COMPLETE | FAILED, 0x0F));
    }

    #[test]
    fn an_array_chain_ends_with_its_count() {
        let (mut dmac, mut port) = ready(0x19, 0);
        port.bytes[0x400..0x40C].copy_from_slice(&[0, 0, 0x01, 0x10, 0, 1, 0, 0, 0x01, 0x20, 0, 2]);
        long(&mut dmac, &mut port, BASE_AT, 0x400);
        half(&mut dmac, &mut port, BASE_COUNT, 2);
        start(&mut dmac, &mut port);
        assert_eq!(outcome(&dmac), (COMPLETE, 0));
        assert_eq!(
            port.bytes[0x800..0x806],
            [0x10, 0x11, 0x20, 0x21, 0x22, 0x23]
        );
        assert_eq!(
            (dmac.read(BASE_COUNT + 1), dmac.read(BASE_AT + 3)),
            (0, 0x0C)
        );
        assert_eq!(dmac.operands(), 5);
        put(&mut dmac, &mut port, STATUS, &[0xFF]);
        start(&mut dmac, &mut port);
        assert_eq!(outcome(&dmac), (COMPLETE | FAILED, 0x0F));
    }

    #[test]
    fn a_linked_chain_ends_at_address_0_and_a_ring_comes_back() {
        let entry = [0, 0, 0x01, 0x10, 0, 1, 0, 0, 0x04, 0x20];
        let last = [0, 0, 0x01, 0x20, 0, 1, 0, 0, 0, 0];
        let (mut dmac, mut port) = ready(0x1D, 0);
        port.bytes[0x400..0x40A].copy_from_slice(&entry);
        port.bytes[0x420..0x42A].copy_from_slice(&last);
        long(&mut dmac, &mut port, BASE_AT, 0x400);
        start(&mut dmac, &mut port);
        assert_eq!(outcome(&dmac), (COMPLETE, 0));
        assert_eq!(port.bytes[0x800..0x804], [0x10, 0x11, 0x20, 0x21]);

        let (mut dmac, mut port) = ready(0x1D, 0);
        put(&mut dmac, &mut port, SEQUENCE, &[0x04]);
        port.bytes[0x420..0x42A].copy_from_slice(&entry);
        long(&mut dmac, &mut port, BASE_AT, 0x420);
        start(&mut dmac, &mut port);
        assert_eq!(outcome(&dmac), (ACTIVE, 0));
        assert!(dmac.operands() < 2 * MOST);
        put(&mut dmac, &mut port, CONTROL, &[ABORT]);
        assert_eq!(outcome(&dmac), (COMPLETE | FAILED, ABORTED));
    }

    #[test]
    fn a_table_can_be_wrong() {
        for (at, cause) in [(0x401, 0x07), (0x2000, 0x0B), (0x400, 0x0D)] {
            let (mut dmac, mut port) = ready(0x1D, 0);
            port.bytes[0x400..0x40A].fill(0);
            long(&mut dmac, &mut port, BASE_AT, at);
            start(&mut dmac, &mut port);
            assert_eq!(outcome(&dmac), (COMPLETE | FAILED, cause));
            assert_eq!(dmac.read(BASE_AT + 3), at as u8);
        }
    }

    #[test]
    fn a_failed_operand_changes_no_address() {
        for (operation, memory_at, device_at, cause) in [
            (0x11, 0x101, 0x800, 0x05),
            (0x21, 0x100, 0x801, 0x06),
            (0x11, 0x2000, 0x800, 0x09),
            (0x11, 0x100, 0x2000, 0x0A),
        ] {
            let (mut dmac, mut port) = ready(operation, 3);
            long(&mut dmac, &mut port, MEMORY_AT, memory_at);
            long(&mut dmac, &mut port, DEVICE_AT, device_at);
            start(&mut dmac, &mut port);
            assert_eq!(outcome(&dmac), (COMPLETE | FAILED, cause));
            assert!(!dmac.is_done(0));
            assert_eq!(dmac.read(COUNT + 1), 3);
            assert_eq!(dmac.read(MEMORY_AT + 3), memory_at as u8);
            assert_eq!(dmac.read(DEVICE_AT + 3), device_at as u8);
        }
    }

    #[test]
    fn a_wrong_setting_does_not_start() {
        for (device, operation, sequence, control) in [
            (0x48, 0x11, UP, START),
            (0x08, 0x15, UP, START),
            (0x08, 0x11, 0x07, START),
            (0x08, 0x11, 0x0D, START),
            (0x28, 0x11, UP, START),
            (0x08, 0x19, UP, START | CONTINUE),
            (0x08, 0x02, UP, START),
            (0x08, 0x31, UP, START),
        ] {
            let (mut dmac, mut port) = ready(0x11, 1);
            put(&mut dmac, &mut port, DEVICE, &[device, operation, sequence]);
            put(&mut dmac, &mut port, CONTROL, &[control]);
            assert_eq!(outcome(&dmac), (COMPLETE | FAILED, BAD_SETTING));
            assert!(port.stores.is_empty());
        }
        let (mut dmac, mut port) = ready(0x11, 0);
        start(&mut dmac, &mut port);
        assert_eq!(outcome(&dmac), (COMPLETE | FAILED, 0x0D));
    }

    #[test]
    fn some_writes_come_at_the_wrong_time() {
        // A start with the last end still to be seen.
        let (mut dmac, mut port) = ready(0x11, 1);
        start(&mut dmac, &mut port);
        start(&mut dmac, &mut port);
        assert_eq!(outcome(&dmac), (COMPLETE | FAILED, BAD_TIMING));
        put(&mut dmac, &mut port, STATUS, &[FAILED]);
        assert_eq!(outcome(&dmac), (COMPLETE, 0));
        // Going on without a start.
        let (mut dmac, mut port) = ready(0x11, 1);
        put(&mut dmac, &mut port, CONTROL, &[CONTINUE]);
        assert_eq!(outcome(&dmac), (COMPLETE | FAILED, BAD_TIMING));
        // What describes a transfer, while it runs.
        for register in [DEVICE, OPERATION, SEQUENCE, COUNT, 0x0F, 0x14, 0x29, 0x31] {
            let (mut dmac, mut port) = ready(0x12, 1);
            start(&mut dmac, &mut port);
            let before = dmac.read(register);
            put(&mut dmac, &mut port, register, &[!before]);
            assert_eq!(outcome(&dmac), (COMPLETE | FAILED, BAD_TIMING));
            assert_eq!(dmac.read(register), before);
        }
        for register in [BASE_COUNT, BASE_AT, NORMAL_VECTOR, PRIORITY, BASE_FUNCTION] {
            let (mut dmac, mut port) = ready(0x12, 1);
            start(&mut dmac, &mut port);
            put(&mut dmac, &mut port, register, &[1]);
            assert_eq!(outcome(&dmac), (ACTIVE, 0));
        }
    }

    #[test]
    fn a_channel_can_rest_and_be_stopped() {
        let (mut dmac, mut port) = ready(0x12, 2);
        start(&mut dmac, &mut port);
        put(&mut dmac, &mut port, CONTROL, &[HALT]);
        assert!(!dmac.turn(0, &mut port));
        assert_eq!(outcome(&dmac), (ACTIVE, 0));
        put(&mut dmac, &mut port, CONTROL, &[0]);
        assert!(dmac.turn(0, &mut port));
        put(&mut dmac, &mut port, CONTROL, &[ABORT]);
        assert_eq!(outcome(&dmac), (COMPLETE | FAILED, ABORTED));
        assert_eq!(dmac.read(CONTROL), 0);
        // There is nothing to stop in one that does not run.
        let (mut dmac, mut port) = ready(0x12, 2);
        put(&mut dmac, &mut port, CONTROL, &[ABORT]);
        assert_eq!(outcome(&dmac), (0, 0));
    }

    #[test]
    fn interrupts_come_by_priority_and_then_in_turn() {
        let (mut dmac, mut port) = (Dmac::new(), memory());
        assert_eq!(dmac.acknowledge(), None);
        for channel in 0..4u32 {
            let base = channel * 0x40;
            let vector = 0x60 + channel as u8 * 2;
            put(
                &mut dmac,
                &mut port,
                base + NORMAL_VECTOR,
                &[vector, 0, vector + 1],
            );
            put(
                &mut dmac,
                &mut port,
                base + PRIORITY,
                &[u8::from(channel == 0)],
            );
            put(&mut dmac, &mut port, base + DEVICE, &[0x08, 0x11, UP]);
            half(&mut dmac, &mut port, base + COUNT, 1);
            // Channel 3 fails.
            long(&mut dmac, &mut port, base + MEMORY_AT, 0x100 + channel / 3);
            long(&mut dmac, &mut port, base + DEVICE_AT, 0x800);
            put(&mut dmac, &mut port, base + CONTROL, &[START | INTERRUPT]);
        }
        let order: Vec<_> = (0..4).map(|_| dmac.acknowledge().unwrap()).collect();
        assert_eq!(order, [0x62, 0x64, 0x67, 0x62]);
        for base in [0x40, 0x80, 0xC0] {
            put(&mut dmac, &mut port, base, &[0xFF]);
        }
        assert_eq!(dmac.acknowledge(), Some(0x60));
        put(&mut dmac, &mut port, CONTROL, &[0]);
        assert!(!dmac.has_interrupt());
    }

    #[test]
    fn no_write_stops_the_host() {
        let (mut dmac, mut port) = (Dmac::new(), memory());
        let mut value = 1u32;
        for _ in 0..20_000 {
            value = value.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            dmac.write(value >> 8 & 0xFF, (value >> 20) as u8, &mut port);
            dmac.turn((value >> 28) as usize & 7, &mut port);
            port.stores.clear();
        }
        assert!(!dmac.turn(9, &mut port));
        assert!(!dmac.is_done(9));
    }
}
