//! Human68k `.X` and `.R` loader (LOAD-001 to LOAD-003).
//!
//! An `.R` file is its image, from its first byte. An `.X` file has a header,
//! which may say that it was linked for another place than 0 and that it wants
//! the top of memory.
//!
//! The header and the relocation walk follow run68x `load.c` (`xfile_cnv`,
//! `xrelocate`, commit `0ae44696`). Symbols are not loaded. A file made by BIND
//! has several programs, each with a header of its own, and [`module`] picks
//! one. Every check finishes before the first guest
//! store, and a store that still fails is restored.
//!
//! Copyright (C) 2026 TcbnErik, with masamic and yfujii as contributors
//! run68x is licensed under the GNU General Public License, version 2 or (at
//! your option) any later version. This file was written in Rust for XNR in
//! 2026 and is under version 3 or later. See `THIRD_PARTY_NOTICES.md`.

use xnr_machine::{BusError, RamBus};
use xnr_types::{GuestAddr, GuestLen};

const HEADER_LEN: usize = 0x40;
const OFF_MODE: usize = 0x03;
const OFF_BASE: usize = 0x04;
const OFF_ENTRY: usize = 0x08;
const OFF_TEXT: usize = 0x0C;
const OFF_DATA: usize = 0x10;
const OFF_BSS: usize = 0x14;
const OFF_RELOC: usize = 0x18;
const OFF_BIND: usize = 0x3C;
const MAGIC: u16 = 0x4855;

const Z_HEADER_LEN: usize = 0x1C;
const Z_MAGIC: u16 = 0x601A;
const Z_OFF_TEXT: usize = 0x02;
const Z_OFF_DATA: usize = 0x06;
const Z_OFF_BSS: usize = 0x0A;
const Z_OFF_FLAG: usize = 0x1A;

/// One entry of the list a bound file has at [`OFF_BIND`]: a name as a
/// directory has it, and where the program starts.
const MODULE_LEN: usize = 32;
const MODULE_NAME: usize = 11;
const MODULE_AT: usize = 28;
const MODULES_MAX: usize = 0x100;

/// Why a file was not published into guest RAM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadError {
    /// The file is shorter than the header, or shorter than text, data and reloc.
    Truncated,
    /// The first word is not `HU`.
    Magic,
    /// A size, displacement or address overflowed.
    Size,
    /// The entry offset is odd, or the load address is odd.
    Align,
    /// A relocation does not land on a word or long inside text+data.
    Reloc,
    /// The image does not fit in the caller's range, or the bus rejected a byte.
    Range,
}

/// One successful load. Addresses are guest addresses of this placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loaded {
    pub entry: GuestAddr,
    /// First byte after text, data and BSS.
    pub image_end: GuestAddr,
    pub text_data: u32,
    pub bss: u32,
}

/// The kinds of program file. The extension says which.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    X,
    R,
    Z,
}

/// What a file wants, from its size and its header alone. Nothing else of it
/// has been checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wants {
    /// Text, data and BSS.
    pub size: u32,
    /// Bit 1 of the load mode: the top of memory, and no more than the size.
    pub top: bool,
}

pub fn wants(file: &[u8], kind: Kind) -> Result<Wants, LoadError> {
    match kind {
        Kind::R => Ok(Wants {
            size: u32::try_from(file.len()).map_err(|_| LoadError::Size)?,
            top: false,
        }),
        Kind::X => {
            if file.len() < HEADER_LEN {
                return Err(LoadError::Truncated);
            }
            if file[..2] != MAGIC.to_be_bytes() {
                return Err(LoadError::Magic);
            }
            let mut size = 0u32;
            for offset in [OFF_TEXT, OFF_DATA, OFF_BSS] {
                size = size.saturating_add(be_u32(file, offset)?);
            }
            Ok(Wants {
                size,
                top: file[OFF_MODE] & 2 != 0,
            })
        }
        Kind::Z => {
            if file.len() < Z_HEADER_LEN {
                return Err(LoadError::Truncated);
            }
            if file[..2] != Z_MAGIC.to_be_bytes() {
                return Err(LoadError::Magic);
            }
            if u16::from_be_bytes([file[Z_OFF_FLAG], file[Z_OFF_FLAG + 1]]) == 0 {
                return Err(LoadError::Magic);
            }
            let mut size = 0u32;
            for offset in [Z_OFF_TEXT, Z_OFF_DATA, Z_OFF_BSS] {
                size = size.saturating_add(be_u32(file, offset)?);
            }
            Ok(Wants { size, top: false })
        }
    }
}

/// Program `number` of a file. 0 is the file itself, bound or not.
pub fn module(file: &[u8], number: u8) -> Option<&[u8]> {
    if number == 0 {
        return Some(file);
    }
    let entry = modules(file).nth(usize::from(number))?;
    let at = be_u32(entry, MODULE_AT).ok()?;
    file.get(at as usize..)
}

/// The number of the program a name or a pattern stands for: the last that
/// fits. Only programs whose extension starts with X are found, for M0 takes
/// the first character of the extension asked for as X, whatever it is.
pub fn module_named(file: &[u8], name: &[u8]) -> Option<u8> {
    let name = match name {
        [_, b':', rest @ ..] => rest,
        _ => name,
    };
    let mut parts = name.trim_ascii().split(|byte| *byte == b'.');
    let stem = parts.next()?.trim_ascii_end();
    let mut kind = parts.next().unwrap_or_default().to_vec();
    if parts.next().is_some() {
        return None;
    }
    match kind.first_mut() {
        // It stands for the first character too.
        Some(b'*') => kind.insert(0, b'X'),
        Some(first) => *first = b'X',
        None => kind.push(b'X'),
    }
    let found = modules(file).collect::<Vec<_>>();
    let found = found
        .iter()
        .rposition(|entry| fits(&entry[..8], stem) && fits(&entry[8..MODULE_NAME], &kind))?;
    u8::try_from(found).ok()
}

/// Whether a field filled up with spaces is what a pattern asks for.
fn fits(field: &[u8], pattern: &[u8]) -> bool {
    let (pattern, open) = match pattern.iter().position(|byte| *byte == b'*') {
        Some(star) => (&pattern[..star], true),
        None => (pattern, false),
    };
    pattern.len() <= field.len()
        && field.iter().enumerate().all(|(at, byte)| {
            pattern.get(at).map_or(open || *byte == b' ', |wanted| {
                *wanted == b'?' || wanted.eq_ignore_ascii_case(byte)
            })
        })
}

/// The list of a bound file, up to the end of the file.
fn modules(file: &[u8]) -> impl Iterator<Item = &[u8]> {
    let at = match be_u32(file, OFF_BIND) {
        Ok(at @ 1..) if file.starts_with(&MAGIC.to_be_bytes()) => at as usize,
        _ => file.len(),
    };
    let list = file.get(at..).unwrap_or_default();
    let (list, _) = list.as_chunks::<MODULE_LEN>();
    list.iter()
        .map(<[u8; MODULE_LEN]>::as_slice)
        .take(MODULES_MAX)
}

struct Image<'a> {
    /// Where the file was linked to run. Relocation takes it away again.
    linked_at: u32,
    entry_offset: u32,
    text_data: &'a [u8],
    bss: u32,
    reloc: &'a [u8],
}

/// Load `file` at `base`. Bytes from `base` up to but not including `limit`
/// are the only range that may change. On `Err`, that range is unchanged.
pub fn load_x(
    bus: &mut RamBus,
    file: &[u8],
    base: GuestAddr,
    limit: GuestAddr,
) -> Result<Loaded, LoadError> {
    load(bus, file, Kind::X, base, limit)
}

/// [`load_x`] for either kind.
pub fn load(
    bus: &mut RamBus,
    file: &[u8],
    kind: Kind,
    base: GuestAddr,
    limit: GuestAddr,
) -> Result<Loaded, LoadError> {
    let image = match kind {
        Kind::X => parse(file)?,
        Kind::R if file.is_empty() => return Err(LoadError::Truncated),
        Kind::R => Image {
            linked_at: 0,
            entry_offset: 0,
            text_data: file,
            bss: 0,
            reloc: &[],
        },
        Kind::Z => parse_z(file)?,
    };
    if base.0 & 1 != 0 || image.entry_offset & 1 != 0 {
        return Err(LoadError::Align);
    }
    let span = image
        .text_data
        .len()
        .checked_add(image.bss as usize)
        .ok_or(LoadError::Size)?;
    let span_u32 = u32::try_from(span).map_err(|_| LoadError::Size)?;
    if image.entry_offset > image.text_data.len() as u32 {
        return Err(LoadError::Size);
    }
    let end = base
        .checked_add(GuestLen(span_u32))
        .ok_or(LoadError::Size)?;
    // Whatever the guest says of the size of memory, an image is in RAM.
    let limit = GuestAddr(limit.0.min(bus.ram().len() as u32));
    if base.0 > limit.0 || end.0 > limit.0 {
        return Err(LoadError::Range);
    }
    check_relocs(image.reloc, image.text_data.len() as u32)?;
    if span_u32 > 0 {
        bus.read_byte(GuestAddr(end.0 - 1)).map_err(range)?;
    }

    let saved = snapshot(bus, base, span_u32)?;
    if let Err(err) = write_image(bus, base, &image) {
        restore(bus, base, &saved);
        return Err(err);
    }
    Ok(Loaded {
        entry: GuestAddr(base.0 + image.entry_offset),
        image_end: end,
        text_data: image.text_data.len() as u32,
        bss: image.bss,
    })
}

fn parse(file: &[u8]) -> Result<Image<'_>, LoadError> {
    if file.len() < HEADER_LEN {
        return Err(LoadError::Truncated);
    }
    if u16::from_be_bytes([file[0], file[1]]) != MAGIC {
        return Err(LoadError::Magic);
    }
    let linked_at = be_u32(file, OFF_BASE)?;
    let entry_offset = be_u32(file, OFF_ENTRY)?
        .checked_sub(linked_at)
        .ok_or(LoadError::Size)?;
    let text = be_u32(file, OFF_TEXT)?;
    let data = be_u32(file, OFF_DATA)?;
    let bss = be_u32(file, OFF_BSS)?;
    let reloc = be_u32(file, OFF_RELOC)?;
    let text_data = text.checked_add(data).ok_or(LoadError::Size)?;
    let body = text_data.checked_add(reloc).ok_or(LoadError::Size)?;
    let body_end = (HEADER_LEN as u32)
        .checked_add(body)
        .ok_or(LoadError::Size)?;
    if file.len() < body_end as usize {
        return Err(LoadError::Truncated);
    }
    let start = HEADER_LEN;
    let text_end = start + text_data as usize;
    let reloc_end = text_end + reloc as usize;
    Ok(Image {
        linked_at,
        entry_offset,
        text_data: &file[start..text_end],
        bss,
        reloc: &file[text_end..reloc_end],
    })
}

fn parse_z(file: &[u8]) -> Result<Image<'_>, LoadError> {
    if file.len() < Z_HEADER_LEN {
        return Err(LoadError::Truncated);
    }
    if u16::from_be_bytes([file[0], file[1]]) != Z_MAGIC {
        return Err(LoadError::Magic);
    }
    if u16::from_be_bytes([file[Z_OFF_FLAG], file[Z_OFF_FLAG + 1]]) == 0 {
        return Err(LoadError::Magic);
    }
    let text = be_u32(file, Z_OFF_TEXT)?;
    let data = be_u32(file, Z_OFF_DATA)?;
    let bss = be_u32(file, Z_OFF_BSS)?;
    let text_data = text.checked_add(data).ok_or(LoadError::Size)?;
    let body_end = (Z_HEADER_LEN as u32)
        .checked_add(text_data)
        .ok_or(LoadError::Size)?;
    if file.len() < body_end as usize {
        return Err(LoadError::Truncated);
    }
    Ok(Image {
        linked_at: 0,
        entry_offset: 0,
        text_data: &file[Z_HEADER_LEN..body_end as usize],
        bss,
        reloc: &[],
    })
}

fn be_u32(file: &[u8], offset: usize) -> Result<u32, LoadError> {
    let bytes: [u8; 4] = file
        .get(offset..offset + 4)
        .ok_or(LoadError::Truncated)?
        .try_into()
        .map_err(|_| LoadError::Truncated)?;
    Ok(u32::from_be_bytes(bytes))
}

/// Walk the relocation table without touching guest RAM.
fn check_relocs(reloc: &[u8], text_data: u32) -> Result<(), LoadError> {
    let mut cursor: u32 = 0;
    let mut index = 0;
    while index < reloc.len() {
        if index + 2 > reloc.len() {
            return Err(LoadError::Reloc);
        }
        let mut disp = u32::from(u16::from_be_bytes([reloc[index], reloc[index + 1]]));
        index += 2;
        if disp == 1 {
            if index + 4 > reloc.len() {
                return Err(LoadError::Reloc);
            }
            disp = u32::from_be_bytes([
                reloc[index],
                reloc[index + 1],
                reloc[index + 2],
                reloc[index + 3],
            ]);
            index += 4;
        }
        let (at, width) = if disp & 1 == 1 {
            (cursor.checked_add(disp & !1).ok_or(LoadError::Size)?, 2)
        } else {
            (cursor.checked_add(disp).ok_or(LoadError::Size)?, 4)
        };
        let last = at.checked_add(width).ok_or(LoadError::Size)?;
        if at & 1 != 0 || last > text_data {
            return Err(LoadError::Reloc);
        }
        cursor = at;
    }
    Ok(())
}

fn write_image(bus: &mut RamBus, base: GuestAddr, image: &Image<'_>) -> Result<(), LoadError> {
    for (i, byte) in image.text_data.iter().enumerate() {
        bus.write_byte(GuestAddr(base.0 + i as u32), *byte)
            .map_err(range)?;
    }
    let distance = base.0.wrapping_sub(image.linked_at);
    apply_relocs(bus, base, distance, image.reloc)?;
    let bss_at = base.0 + image.text_data.len() as u32;
    for i in 0..image.bss {
        bus.write_byte(GuestAddr(bss_at + i), 0).map_err(range)?;
    }
    Ok(())
}

fn apply_relocs(
    bus: &mut RamBus,
    base: GuestAddr,
    distance: u32,
    reloc: &[u8],
) -> Result<(), LoadError> {
    let mut cursor = base.0;
    let mut index = 0;
    while index < reloc.len() {
        let mut disp = u32::from(u16::from_be_bytes([reloc[index], reloc[index + 1]]));
        index += 2;
        if disp == 1 {
            disp = u32::from_be_bytes([
                reloc[index],
                reloc[index + 1],
                reloc[index + 2],
                reloc[index + 3],
            ]);
            index += 4;
        }
        let word = disp & 1 == 1;
        cursor = cursor.wrapping_add(disp & !1);
        if word {
            let at = GuestAddr(cursor);
            let value = bus.read_word(at).map_err(range)?;
            bus.write_word(at, value.wrapping_add(distance as u16))
                .map_err(range)?;
        } else {
            let at = GuestAddr(cursor);
            let value = bus.read_long(at).map_err(range)?;
            bus.write_long(at, value.wrapping_add(distance))
                .map_err(range)?;
        }
    }
    Ok(())
}

fn snapshot(bus: &mut RamBus, base: GuestAddr, len: u32) -> Result<Vec<u8>, LoadError> {
    let mut saved = Vec::with_capacity(len as usize);
    for i in 0..len {
        saved.push(bus.read_byte(GuestAddr(base.0 + i)).map_err(range)?);
    }
    Ok(saved)
}

fn restore(bus: &mut RamBus, base: GuestAddr, saved: &[u8]) {
    for (i, byte) in saved.iter().enumerate() {
        let _ = bus.write_byte(GuestAddr(base.0 + i as u32), *byte);
    }
}

fn range(_: BusError) -> LoadError {
    LoadError::Range
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(entry: u32, text: u32, data: u32, bss: u32, reloc: u32, bind: u32) -> Vec<u8> {
        let mut file = vec![0u8; HEADER_LEN];
        file[0] = 0x48;
        file[1] = 0x55;
        file[OFF_ENTRY..OFF_ENTRY + 4].copy_from_slice(&entry.to_be_bytes());
        file[OFF_TEXT..OFF_TEXT + 4].copy_from_slice(&text.to_be_bytes());
        file[OFF_DATA..OFF_DATA + 4].copy_from_slice(&data.to_be_bytes());
        file[OFF_BSS..OFF_BSS + 4].copy_from_slice(&bss.to_be_bytes());
        file[OFF_RELOC..OFF_RELOC + 4].copy_from_slice(&reloc.to_be_bytes());
        file[OFF_BIND..OFF_BIND + 4].copy_from_slice(&bind.to_be_bytes());
        file
    }

    fn bus() -> RamBus {
        let mut bus = RamBus::new(0x1_0000, xnr_types::AddressMask::MC68000);
        for addr in 0..0x1_0000 {
            bus.write_byte(GuestAddr(addr), 0xA5).unwrap();
        }
        bus
    }

    #[test]
    fn two_bases_store_the_same_byte() {
        // MOVE.B #$42, abs.L ; TRAP #15. The absolute address is relocated.
        let mut text = vec![
            0x13, 0xFC, 0x00, 0x42, 0x00, 0x00, 0x00, 0x0C, 0x4E, 0x4F, 0x4E, 0x71,
        ];
        assert_eq!(text.len(), 12);
        let data = [0u8];
        let reloc = 4u16.to_be_bytes();
        let mut file = header(0, 12, 1, 0, 2, 0);
        file.append(&mut text);
        file.extend_from_slice(&data);
        file.extend_from_slice(&reloc);

        let mut ram = bus();
        for base in [0x2000u32, 0x3000] {
            let loaded = load_x(&mut ram, &file, GuestAddr(base), GuestAddr(0x8000)).unwrap();
            assert_eq!(loaded.entry, GuestAddr(base));
            assert_eq!(ram.read_long(GuestAddr(base + 4)).unwrap(), base + 0x0C);
            ram.write_long(GuestAddr(0), 0x0000_8000).unwrap();
            ram.write_long(GuestAddr(4), loaded.entry.0).unwrap();
            let mut cpu = xnr_cpu::M68kCpu::new();
            cpu.reset(&mut ram);
            let exit = cpu.step(&mut ram);
            assert!(matches!(exit, xnr_cpu::RunExit::Stepped { .. }));
            assert_eq!(ram.read_byte(GuestAddr(base + 0x0C)).unwrap(), 0x42);
            let exit = cpu.step(&mut ram);
            assert!(matches!(
                exit,
                xnr_cpu::RunExit::Gateway(xnr_cpu::GatewayCall::Iocs)
            ));
        }
    }

    #[test]
    fn bss_is_cleared_and_a_word_reloc_wraps_in_16_bits() {
        // Displacement 3 is a word fixup at +2. The addend is 16 bits wide.
        let mut file = header(0, 4, 0, 2, 2, 0);
        file.extend_from_slice(&[0x00, 0x00, 0x00, 0x10]);
        file.extend_from_slice(&3u16.to_be_bytes());
        let mut ram = bus();
        let loaded = load_x(&mut ram, &file, GuestAddr(0xFFF0), GuestAddr(0x1_0000)).unwrap();
        assert_eq!(
            ram.read_word(GuestAddr(0xFFF2)).unwrap(),
            0x0010u16.wrapping_add(0xFFF0)
        );
        assert_eq!(loaded.image_end, GuestAddr(0xFFF6));
        assert_eq!(ram.read_word(GuestAddr(0xFFF4)).unwrap(), 0);
    }

    #[test]
    fn long_escape_is_a_word_relocation() {
        let mut file = header(0, 4, 0, 0, 6, 0);
        file.extend_from_slice(&0x00AAu16.to_be_bytes());
        file.extend_from_slice(&0u16.to_be_bytes());
        file.extend_from_slice(&1u16.to_be_bytes());
        file.extend_from_slice(&1u32.to_be_bytes());
        let mut ram = bus();
        load_x(&mut ram, &file, GuestAddr(0x20), GuestAddr(0x100)).unwrap();
        assert_eq!(
            ram.read_word(GuestAddr(0x20)).unwrap(),
            0x00AAu16.wrapping_add(0x20)
        );
    }

    #[test]
    fn a_rejected_file_does_not_change_ram() {
        let mut ram = bus();
        let mut bad = header(0, 4, 0, 0, 2, 0);
        bad.extend_from_slice(&[0, 0, 0, 0]);
        bad.extend_from_slice(&100u16.to_be_bytes());
        assert_eq!(
            load_x(&mut ram, &bad, GuestAddr(0x400), GuestAddr(0x800)).unwrap_err(),
            LoadError::Reloc
        );
        assert_eq!(ram.read_byte(GuestAddr(0x400)).unwrap(), 0xA5);

        bad[0] = 0;
        assert_eq!(
            load_x(&mut ram, &bad, GuestAddr(0x400), GuestAddr(0x800)).unwrap_err(),
            LoadError::Magic
        );
        let bound = header(0, 0, 0, 0, 0, 1);
        // The list of a bound file is of no concern to its first program.
        assert!(load_x(&mut ram, &bound, GuestAddr(0x400), GuestAddr(0x800)).is_ok());
        assert_eq!(module(&bound, 1), None);
        assert_eq!(
            load_x(
                &mut ram,
                &header(1, 0, 0, 0, 0, 0),
                GuestAddr(0x400),
                GuestAddr(0x800)
            )
            .unwrap_err(),
            LoadError::Align
        );
        assert_eq!(ram.read_long(GuestAddr(0x400)).unwrap(), 0xA5A5_A5A5);
    }
}
