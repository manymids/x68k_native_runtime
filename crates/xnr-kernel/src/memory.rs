//! Human68k's memory blocks for M3 (DOS-003, MEM-004).
//!
//! The chain in guest RAM is the only record: from the root block at
//! `root_psp`, each block's header names the one before, the process that
//! owns it, its end, and the next. Free memory is what lies between one
//! block's end and the next block. Nothing about it is kept on the host.
//!
//! The rules are those M0 shows (`tests/guest/mem/mem.c`, reports/p4-memory.md):
//! a new block goes in the first room from the bottom, the smallest room, or
//! the top of the last fitting room; its header is on a 16-byte boundary after
//! the end of the block before.
//!
//! The guest may write anything into the chain. Every walk checks each header
//! before it is used: inside memory, after the one before, linked back to it,
//! and within a step limit that the size of memory sets. A chain that fails
//! is not changed, and the call stops the run with the reason.
//!
//! The rules were also read in run68x `dos_memory.c` (commit `0ae44696`).
//!
//! Copyright (C) 2025 TcbnErik
//! run68x is licensed under the GNU General Public License, version 2 or (at
//! your option) any later version. This file was written in Rust for XNR in
//! 2026 and is under version 3 or later. See `THIRD_PARTY_NOTICES.md`.

use std::collections::HashMap;

use xnr_machine::RamBus;
use xnr_types::GuestAddr;

use crate::layout::{read_u32, write_u32, AccessError, Field, Layouts};

pub const HEADER: u32 = 16;
/// The largest size `_MALLOC` and `_SETBLOCK` take.
const MAX_SIZE: u32 = 0x00FF_FFFF;
/// "No room": with the largest size that would fit, or none at all.
const NO_ROOM: u32 = 0x8100_0000;
const NO_ROOM_AT_ALL: u32 = 0x8200_0000;
/// Not a block of the chain.
pub const BAD_BLOCK: i32 = -9;
const BAD_PARAMETER: i32 = -14;

/// Why a call did not do what was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryError {
    /// What D0 says to the guest.
    Code(i32),
    /// The chain in guest RAM is broken. The run stops.
    Broken(&'static str),
}

pub type MemoryResult<T = i32> = Result<T, MemoryError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Lowest,
    Smallest,
    Highest,
}

/// One header as the chain has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub at: u32,
    pub prev: u32,
    pub owner: u32,
    pub end: u32,
    pub next: u32,
}

#[derive(Debug, Clone)]
pub struct Memory {
    memory_end: Field,
    root: Field,
    current: Field,
    prev: Field,
    owner: Field,
    end: Field,
    next: Field,
}

fn broken(_: AccessError) -> MemoryError {
    MemoryError::Broken("a block header is outside guest RAM")
}

fn align(address: u32) -> Option<u32> {
    address.checked_add(15).map(|value| value & !15)
}

impl Memory {
    pub fn new(layouts: &Layouts) -> Result<Self, AccessError> {
        Ok(Self {
            memory_end: layouts.oswork.get("memory_end")?.clone(),
            root: layouts.oswork.get("root_psp")?.clone(),
            current: layouts.oswork.get("m3_current_psp")?.clone(),
            prev: layouts.memblk.get("prev")?.clone(),
            owner: layouts.memblk.get("parent")?.clone(),
            end: layouts.memblk.get("end")?.clone(),
            next: layouts.memblk.get("next")?.clone(),
        })
    }

    fn get(&self, bus: &mut RamBus, field: &Field) -> MemoryResult<u32> {
        read_u32(bus, GuestAddr(0), field).map_err(broken)
    }

    pub fn memory_end(&self, bus: &mut RamBus) -> MemoryResult<u32> {
        self.get(bus, &self.memory_end)
    }

    /// The running process's block.
    pub fn current(&self, bus: &mut RamBus) -> MemoryResult<u32> {
        self.get(bus, &self.current)
    }

    pub fn set_current(&self, bus: &mut RamBus, block: u32) -> MemoryResult<()> {
        write_u32(bus, GuestAddr(0), &self.current, block).map_err(broken)
    }

    fn header(&self, bus: &mut RamBus, at: u32) -> MemoryResult<Block> {
        let base = GuestAddr(at);
        Ok(Block {
            at,
            prev: read_u32(bus, base, &self.prev).map_err(broken)?,
            owner: read_u32(bus, base, &self.owner).map_err(broken)?,
            end: read_u32(bus, base, &self.end).map_err(broken)?,
            next: read_u32(bus, base, &self.next).map_err(broken)?,
        })
    }

    pub fn write_header(&self, bus: &mut RamBus, block: Block) -> MemoryResult<()> {
        let base = GuestAddr(block.at);
        write_u32(bus, base, &self.prev, block.prev).map_err(broken)?;
        write_u32(bus, base, &self.owner, block.owner).map_err(broken)?;
        write_u32(bus, base, &self.end, block.end).map_err(broken)?;
        write_u32(bus, base, &self.next, block.next).map_err(broken)
    }

    fn set(&self, bus: &mut RamBus, at: u32, field: &Field, value: u32) -> MemoryResult<()> {
        write_u32(bus, GuestAddr(at), field, value).map_err(broken)
    }

    /// The whole chain, checked. The walk stops after as many blocks as
    /// memory has room for headers.
    pub fn chain(&self, bus: &mut RamBus) -> MemoryResult<Vec<Block>> {
        let top = self.memory_end(bus)?;
        if top > bus.ram().len() as u32 {
            return Err(MemoryError::Broken("the end of memory is past guest RAM"));
        }
        let limit = top / HEADER + 1;
        let mut blocks: Vec<Block> = Vec::new();
        let mut at = self.get(bus, &self.root)?;
        let mut before = 0;
        while at != 0 {
            if blocks.len() as u32 >= limit {
                return Err(MemoryError::Broken("the chain does not end"));
            }
            if at & 1 != 0 || at.checked_add(HEADER).is_none_or(|after| after > top) {
                return Err(MemoryError::Broken("a block is outside memory"));
            }
            if let Some(last) = blocks.last() {
                if at <= last.at {
                    return Err(MemoryError::Broken("the chain goes back"));
                }
                if at < last.end {
                    return Err(MemoryError::Broken("a block overlaps the one before"));
                }
            }
            let block = self.header(bus, at)?;
            if block.prev != before {
                return Err(MemoryError::Broken("a block does not name the one before"));
            }
            if block.end < at + HEADER || block.end > top {
                return Err(MemoryError::Broken("a block has a wrong end"));
            }
            before = at;
            at = block.next;
            blocks.push(block);
        }
        if blocks.is_empty() {
            return Err(MemoryError::Broken("there is no root block"));
        }
        Ok(blocks)
    }

    /// `_MALLOC` and `_MALLOC2`. Gives the address after the new header.
    pub fn allocate(
        &self,
        bus: &mut RamBus,
        size: u32,
        how: Placement,
        owner: u32,
    ) -> MemoryResult<u32> {
        let top = self.memory_end(bus)?;
        let chain = self.chain(bus)?;
        // A size past the largest is a question: how much is there?
        let wanted = if size > MAX_SIZE {
            u32::MAX
        } else {
            size + HEADER
        };
        let mut chosen: Option<(usize, u32, u32)> = None;
        let mut largest = 0;
        for (index, block) in chain.iter().enumerate() {
            let Some(from) = align(block.end) else {
                continue;
            };
            let to = if block.next == 0 { top } else { block.next };
            let room = to.saturating_sub(from);
            if room < wanted {
                largest = largest.max(room);
                continue;
            }
            match how {
                Placement::Lowest => {
                    chosen = Some((index, from, to));
                    break;
                }
                Placement::Smallest => {
                    if chosen.is_none_or(|(_, f, t)| room < t - f) {
                        chosen = Some((index, from, to));
                    }
                }
                Placement::Highest => chosen = Some((index, from, to)),
            }
        }
        let Some((index, from, to)) = chosen else {
            if largest <= HEADER {
                return Ok(NO_ROOM_AT_ALL);
            }
            return Ok(NO_ROOM | (largest - HEADER).min(MAX_SIZE));
        };
        let at = match how {
            Placement::Highest => (to - wanted) & !15,
            _ => from,
        };
        let before = chain[index];
        let block = Block {
            at,
            prev: before.at,
            owner,
            end: at + wanted,
            next: before.next,
        };
        self.write_header(bus, block)?;
        self.set(bus, before.at, &self.next, at)?;
        if before.next != 0 {
            self.set(bus, before.next, &self.prev, at)?;
        }
        Ok(at + HEADER)
    }

    /// The block whose data starts at `address`, if it is one of the chain.
    fn find(&self, chain: &[Block], address: u32) -> Option<usize> {
        let at = address.checked_sub(HEADER)?;
        chain.iter().position(|block| block.at == at)
    }

    fn unlink(&self, bus: &mut RamBus, block: Block) -> MemoryResult<()> {
        self.set(bus, block.prev, &self.next, block.next)?;
        if block.next != 0 {
            self.set(bus, block.next, &self.prev, block.prev)?;
        }
        Ok(())
    }

    /// `_MFREE`. Address 0 frees every block of the running process, and
    /// every block those own in turn.
    pub fn free(&self, bus: &mut RamBus, address: u32) -> MemoryResult {
        let chain = self.chain(bus)?;
        if address == 0 {
            let current = self.current(bus)?;
            let blocks = self.owned(&chain, current);
            self.release(bus, &blocks)?;
            return Ok(0);
        }
        let index = self
            .find(&chain, address)
            .ok_or(MemoryError::Code(BAD_BLOCK))?;
        if index == 0 {
            return Err(MemoryError::Code(BAD_BLOCK));
        }
        self.unlink(bus, chain[index])?;
        Ok(0)
    }

    /// The blocks `owner` owns, and theirs, from the bottom up.
    pub fn owned(&self, chain: &[Block], owner: u32) -> Vec<Block> {
        let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
        for (index, block) in chain.iter().enumerate().skip(1) {
            children.entry(block.owner).or_default().push(index);
        }
        let mut owners = vec![owner];
        let mut found = Vec::new();
        while let Some(owner) = owners.pop() {
            // Each owner's list is taken once, so a ring of owners ends.
            for index in children.remove(&owner).unwrap_or_default() {
                found.push(index);
                owners.push(chain[index].at);
            }
        }
        found.sort_unstable();
        found.into_iter().map(|index| chain[index]).collect()
    }

    /// Free blocks of the chain.
    pub fn release(&self, bus: &mut RamBus, blocks: &[Block]) -> MemoryResult<()> {
        // From the top down, with its neighbours as the chain now has them.
        for block in blocks.iter().rev() {
            let block = self.header(bus, block.at)?;
            self.unlink(bus, block)?;
        }
        Ok(())
    }

    /// `_SETBLOCK`.
    pub fn resize(&self, bus: &mut RamBus, address: u32, size: u32) -> MemoryResult {
        let top = self.memory_end(bus)?;
        let chain = self.chain(bus)?;
        let index = self
            .find(&chain, address)
            .ok_or(MemoryError::Code(BAD_BLOCK))?;
        let block = chain[index];
        let limit = if block.next == 0 { top } else { block.next };
        let room = limit - block.at;
        let wanted = if size > MAX_SIZE {
            u32::MAX
        } else {
            size + HEADER
        };
        if room < wanted {
            if room <= HEADER {
                return Ok(NO_ROOM_AT_ALL as i32);
            }
            return Ok((NO_ROOM | (room - HEADER).min(MAX_SIZE)) as i32);
        }
        self.set(bus, block.at, &self.end, address + size)?;
        Ok(0)
    }
}

/// `_MALLOC2`'s mode word: placement in the low byte, and bit 15 for an owner
/// given after the size.
pub fn placement(mode: u16) -> MemoryResult<Placement> {
    match mode & 0xFF {
        0 => Ok(Placement::Lowest),
        1 => Ok(Placement::Smallest),
        2 => Ok(Placement::Highest),
        _ => Err(MemoryError::Code(BAD_PARAMETER)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> (RamBus, Memory) {
        let layouts = Layouts::builtin().unwrap();
        let mut bus = RamBus::new(0x10_0000, xnr_types::AddressMask::MC68000);
        let memory = Memory::new(&layouts).unwrap();
        write_u32(&mut bus, GuestAddr(0), &memory.memory_end, 0x10_0000).unwrap();
        write_u32(&mut bus, GuestAddr(0), &memory.root, 0x2000).unwrap();
        let root = Block {
            at: 0x2000,
            prev: 0,
            owner: 0,
            end: 0x3000,
            next: 0x3000,
        };
        let program = Block {
            at: 0x3000,
            prev: 0x2000,
            owner: 0x2000,
            end: 0x4008,
            next: 0,
        };
        memory.write_header(&mut bus, root).unwrap();
        memory.write_header(&mut bus, program).unwrap();
        memory.set_current(&mut bus, 0x3000).unwrap();
        (bus, memory)
    }

    #[test]
    fn blocks_go_where_m0_puts_them() {
        let (mut bus, memory) = machine();
        let a = memory.allocate(&mut bus, 0x100, Placement::Lowest, 0x3000);
        assert_eq!(a, Ok(0x4020));
        let top = memory.allocate(&mut bus, 0x100, Placement::Highest, 0x3000);
        assert_eq!(top, Ok(0x10_0000 - 0x100));
        assert_eq!(memory.free(&mut bus, 0x4020), Ok(0));
        assert_eq!(
            memory.free(&mut bus, 0x4020),
            Err(MemoryError::Code(BAD_BLOCK))
        );
        assert_eq!(memory.free(&mut bus, 0), Ok(0));
        assert_eq!(memory.chain(&mut bus).unwrap().len(), 2);
    }

    /// MEM-004. As many blocks as memory holds, each owned by the one before,
    /// go in one call that does not take the square of their number.
    #[test]
    fn a_full_memory_is_freed_at_once() {
        let (mut bus, memory) = machine();
        let count = (0x10_0000 - 0x4010) / HEADER;
        let first = Block {
            at: 0x3000,
            prev: 0x2000,
            owner: 0x2000,
            end: 0x4008,
            next: 0x4010,
        };
        memory.write_header(&mut bus, first).unwrap();
        for index in 0..count {
            let at = 0x4010 + index * HEADER;
            let before = if index == 0 { 0x3000 } else { at - HEADER };
            let block = Block {
                at,
                prev: before,
                owner: before,
                end: at + HEADER,
                next: if index + 1 == count { 0 } else { at + HEADER },
            };
            memory.write_header(&mut bus, block).unwrap();
        }
        let start = std::time::Instant::now();
        assert_eq!(memory.free(&mut bus, 0), Ok(0));
        assert!(start.elapsed().as_secs() < 5);
        assert_eq!(memory.chain(&mut bus).unwrap().len(), 2);
    }

    /// T-SEC-003. A broken chain stops the call in bounded time and is left
    /// as it was.
    #[test]
    fn broken_chains_stop_and_change_nothing() {
        let cases: [(&str, u32, u32, u32); 6] = [
            ("a loop", 0x3000, 0x0C, 0x2000),
            ("the next out of memory", 0x3000, 0x0C, 0x20_0000),
            ("an odd next", 0x3000, 0x0C, 0x5001),
            ("a wrong prev", 0x3000, 0x00, 0x2100),
            ("an end past memory", 0x3000, 0x08, 0x20_0000),
            ("an overlap", 0x2000, 0x08, 0x3800),
        ];
        for (name, at, offset, value) in cases {
            let (mut bus, memory) = machine();
            bus.write_long(GuestAddr(at + offset), value).unwrap();
            let before = bus.ram()[..0x5000].to_vec();
            for result in [
                memory
                    .allocate(&mut bus, 0x10, Placement::Lowest, 0x3000)
                    .map(|_| ()),
                memory.free(&mut bus, 0x3010).map(|_| ()),
                memory.free(&mut bus, 0).map(|_| ()),
                memory.resize(&mut bus, 0x3010, 0x10).map(|_| ()),
            ] {
                assert!(
                    matches!(result, Err(MemoryError::Broken(_))),
                    "{name}: {result:?}"
                );
            }
            assert_eq!(&bus.ram()[..0x5000], &before[..], "{name}");
        }
    }

    /// Seen without [`Memory::chain`]: each block ends before the next, and
    /// names its neighbours.
    fn in_order(blocks: &[Block]) -> bool {
        let pairs = blocks.windows(2);
        !blocks.is_empty()
            && blocks[0].prev == 0
            && blocks.iter().all(|one| one.at + HEADER <= one.end)
            && blocks.iter().all(|one| one.end <= 0x10_0000)
            && pairs.clone().all(|two| two[0].end <= two[1].at)
            && pairs.clone().all(|two| two[0].next == two[1].at)
            && pairs.clone().all(|two| two[1].prev == two[0].at)
    }

    /// T-SEC-003. Whatever stands in the headers, a call that does not succeed
    /// changes nothing, and one that does has done what it says and no more.
    #[test]
    fn random_damage_is_never_half_done() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut below = move |limit: u32| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 20) as u32 % limit
        };
        let start = std::time::Instant::now();
        let (mut stopped, mut answered) = (0, 0);
        for round in 0..7_500 {
            let (mut bus, memory) = machine();
            let mut blocks = vec![0x2000, 0x3000];
            for _ in 0..below(8) {
                let owner = blocks[below(blocks.len() as u32) as usize];
                let place = [Placement::Lowest, Placement::Highest][below(2) as usize];
                let at = memory.allocate(&mut bus, below(0x800), place, owner);
                blocks.push(at.unwrap() - HEADER);
            }
            for _ in 0..=below(3) {
                let near = blocks[below(blocks.len() as u32) as usize];
                let value = match below(4) {
                    0 => [0, 1, 0x10_0000, 0x7FFF_FFFF, 0x8000_0000, u32::MAX][below(6) as usize],
                    1 => near,
                    2 => near.wrapping_add(below(0x40)).wrapping_sub(0x20),
                    _ => below(0x20_0000),
                };
                let at = blocks[below(blocks.len() as u32) as usize] + below(4) * 4;
                bus.write_long(GuestAddr(at), value).unwrap();
            }
            let before = bus.ram().to_vec();
            let headers = memory.chain(&mut bus).unwrap_or_default();
            let address = match below(6) {
                0 => 0,
                1 => below(0x20_0000),
                _ => blocks[below(blocks.len() as u32) as usize] + HEADER,
            };
            let size = [below(0x1000), below(0x20_0000), u32::MAX - below(0x20)][below(3) as usize];
            let call = below(4);
            let result = match call {
                0 => memory.free(&mut bus, address).map(|d0| d0 as u32),
                1 => memory.resize(&mut bus, address, size).map(|d0| d0 as u32),
                2 => memory.allocate(&mut bus, size, Placement::Lowest, 0x3000),
                _ => memory.allocate(&mut bus, size, Placement::Highest, 0x3000),
            };
            let Ok(d0) = result else {
                stopped += 1;
                assert!(bus.ram() == before, "round {round}: {result:?}");
                continue;
            };
            answered += 1;
            assert!(
                in_order(&headers),
                "round {round}: an answer from {headers:?}"
            );
            let now = memory.chain(&mut bus).unwrap();
            assert!(in_order(&now), "round {round}: {now:?}");
            // What the call has done to the blocks, but for their links.
            let bare = |block: &Block| (block.at, block.end, block.owner);
            let mut wanted: Vec<_> = headers.iter().map(bare).collect();
            let at = address.wrapping_sub(HEADER);
            match call {
                0 if address == 0 => {
                    let gone = memory.owned(&headers, 0x3000);
                    wanted.retain(|one| gone.iter().all(|block| block.at != one.0));
                    assert!(wanted.iter().skip(1).all(|one| one.2 != 0x3000));
                }
                0 => wanted.retain(|one| one.0 != at),
                1 if d0 == 0 => {
                    let one = wanted.iter_mut().find(|one| one.0 == at).unwrap();
                    one.1 = address + size;
                }
                2.. if d0 < 0x8000_0000 => {
                    wanted.push((d0 - HEADER, d0 + size, 0x3000));
                    wanted.sort_unstable();
                }
                _ => assert!(d0 >= 0x8100_0000, "round {round}: {d0:X}"),
            }
            let found: Vec<_> = now.iter().map(bare).collect();
            assert_eq!(found, wanted, "round {round}");
            let mut after = before;
            for block in headers.iter().chain(&now) {
                let header = block.at as usize..(block.at + HEADER) as usize;
                after[header.clone()].copy_from_slice(&bus.ram()[header]);
            }
            assert!(bus.ram() == after, "round {round}: more than headers");
        }
        assert!(stopped > 500 && answered > 500, "{stopped} {answered}");
        assert!(start.elapsed().as_secs() < 60);
    }
}
