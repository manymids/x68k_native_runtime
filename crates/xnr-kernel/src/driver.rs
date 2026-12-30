//! Device drivers of the guest (DOS-007): `.SYS` files, and what a program that
//! stays has put in the list of devices.
//!
//! A driver runs as guest code. Its header names two routines. The first gets
//! the address of a request in A5, and the second does what it says. XNR calls
//! both in the middle of the call of DOS that needs them, and the call goes on
//! when they are back. How requests look is in `reports/p6-drivers.md`, as
//! `tests/guest/driver` measured it on M0.

use xnr_abi::ServiceOutcome;
use xnr_cpu::M68kCpu;
use xnr_machine::RamBus;
use xnr_types::GuestAddr;

use crate::dos::{Arguments, Dos};
use crate::hook::{self, Kept};
use crate::image::{DiskImage, Shape};
use crate::load::{load, Kind};
use crate::run::{run_driver, RunError};
use crate::service::P1Service;
use crate::shell::to_guest;
use crate::vfs::{self, DosResult, BAD_ACCESS};

/// The list of devices starts with `NUL`, here.
pub(crate) const DEVICES_AT: u32 = 0x6900;
/// The guest can make the list as long as it likes, or a ring.
pub(crate) const MOST_DEVICES: usize = 64;
pub(crate) const CHARACTER: u16 = 0x8000;
/// It takes and gives control data.
const CONTROLS: u16 = 0x4000;

/// XNR's own place for requests (`m3_driver_work`): the request, one byte, the
/// arguments of INIT, and a sector.
const PACKET: u32 = 0x2900;
const BYTE: u32 = PACKET + 0x20;
const WORDS: u32 = PACKET + 0x30;
const WORDS_SIZE: usize = 0x130;
const SECTOR: u32 = PACKET + 0x200;

const INIT_LENGTH: u8 = 22;
const LENGTH: u8 = 26;

const MEDIA: u8 = 1;
const CONTROL_IN: u8 = 3;
const INPUT: u8 = 4;
const SENSE: u8 = 5;
const INPUT_READY: u8 = 6;
const INPUT_FORGET: u8 = 7;
const OUTPUT: u8 = 8;
const OUTPUT_CHECKED: u8 = 9;
const OUTPUT_READY: u8 = 10;
const CONTROL_OUT: u8 = 12;
/// What +14 has when another disk is in the drive.
const CHANGED: u8 = 0xFF;

/// A driver may call DOS, and DOS a driver. So deep and no deeper.
const DEEPEST: u8 = 8;
/// How many drivers a run can have.
pub const DRIVERS_MAX: usize = 16;

const MEMORY_END: GuestAddr = GuestAddr(0x1C00);

/// These change the inside of Human68k, which M3 has not, or take the place of
/// the console, which M3 answers itself.
const REFUSED: [(&[u8; 8], &str); 5] = [
    (
        b"FAST:IOB",
        "it changes the inside of Human68k, which M3 has not",
    ),
    (
        b"FAST:DIR",
        "it changes the inside of Human68k, which M3 has not",
    ),
    (
        b"FAST:FAT",
        "it changes the inside of Human68k, which M3 has not",
    ),
    (
        b"FDDEV*/*",
        "it changes the inside of Human68k, which M3 has not",
    ),
    (
        b"CON     ",
        "it takes the place of the console, which M3 answers itself",
    ),
];

/// Why a machine with drivers did not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    Run(RunError),
    /// A driver, as it was asked for, and what is wrong with it.
    Driver(String, String),
}

impl From<RunError> for StartError {
    fn from(error: RunError) -> Self {
        Self::Run(error)
    }
}

/// What was asked of a driver.
#[derive(Clone, Copy, Default)]
struct Request {
    unit: u8,
    command: u8,
    /// The byte at +13.
    how: u8,
    address: u32,
    count: u32,
    first: u32,
}

/// What it answered.
#[derive(Clone, Copy)]
struct Answered {
    error: u16,
    /// The bytes at +13 and +14.
    how: u8,
    media: u8,
}

pub(crate) fn name_at(bus: &mut RamBus, header: u32) -> Option<[u8; 8]> {
    let mut name = [0; 8];
    for (at, byte) in (14..).zip(&mut name) {
        *byte = bus.read_byte(GuestAddr(header.wrapping_add(at))).ok()?;
    }
    Some(name)
}

/// The work is in guest RAM below 64 KB, which is always there.
fn put(bus: &mut RamBus, at: u32, bytes: &[u8]) -> Result<(), RunError> {
    for (at, byte) in (at..).zip(bytes) {
        bus.write_byte(GuestAddr(at), *byte).map_err(|_| lost())?;
    }
    Ok(())
}

fn lost() -> RunError {
    RunError::Broken {
        pc: 0,
        reason: "a driver has a header or a stack outside guest RAM",
    }
}

fn long(bus: &mut RamBus, at: u32) -> Result<u32, RunError> {
    bus.read_long(GuestAddr(at)).map_err(|_| lost())
}

/// Call both routines of a driver, with the request at [`PACKET`]. The caller
/// finds its registers as they were.
fn call(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    header: u32,
) -> Result<(), RunError> {
    if service.depth >= DEEPEST {
        return Err(RunError::Broken {
            pc: header,
            reason: "drivers and DOS call each other without end",
        });
    }
    let strategy = long(bus, header.wrapping_add(6))?;
    let interrupt = long(bus, header.wrapping_add(10))?;
    let kept = Kept::of(cpu);
    cpu.set_sr(cpu.regs().sr & 0x0700 | 0x2000);
    let stack = cpu.a(7);
    service.depth += 1;
    hook::count_in(bus, 0, 0);
    let mut ended = Ok(());
    for routine in [strategy, interrupt] {
        let sp = stack.wrapping_sub(4);
        if bus.write_long(GuestAddr(sp), hook::DRIVER_RETURN).is_err() {
            ended = Err(lost());
            break;
        }
        cpu.set_a(7, sp);
        cpu.set_a(1, header);
        cpu.set_a(4, interrupt);
        cpu.set_a(5, PACKET);
        cpu.set_pc(GuestAddr(routine));
        ended = run_driver(cpu, bus, service, stack);
        if ended.is_err() {
            break;
        }
    }
    service.depth -= 1;
    hook::count_out(bus);
    // Both stacks: this one, and that of the caller.
    cpu.set_sr(0x2700);
    cpu.set_a(7, stack);
    kept.put_back(cpu);
    ended
}

fn ask(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    header: u32,
    request: Request,
) -> Result<Answered, RunError> {
    // One driver may be called while another has its request.
    let before: Vec<u32> = (0..8)
        .map(|index| long(bus, PACKET + index * 4))
        .collect::<Result<_, _>>()?;
    let mut packet = [0; 32];
    packet[0] = LENGTH;
    packet[1] = request.unit;
    packet[2] = request.command;
    packet[13] = request.how;
    packet[14..18].copy_from_slice(&request.address.to_be_bytes());
    packet[18..22].copy_from_slice(&request.count.to_be_bytes());
    packet[22..26].copy_from_slice(&request.first.to_be_bytes());
    put(bus, PACKET, &packet)?;
    call(service, cpu, bus, header)?;
    let mut byte = |at| bus.read_byte(GuestAddr(PACKET + at)).map_err(|_| lost());
    let answered = Answered {
        error: u16::from_be_bytes([byte(4)?, byte(3)?]),
        how: byte(13)?,
        media: byte(14)?,
    };
    for (index, value) in (0..).zip(before) {
        put(bus, PACKET + index * 4, &value.to_be_bytes())?;
    }
    Ok(answered)
}

// ---- Disks ----

/// Ask a driver whether its disk is still the one that is here, and read it
/// when it is not. A sector that cannot be read is an error for who needs it.
pub(crate) fn refresh(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    index: usize,
) -> Result<(), RunError> {
    let Some(disk) = service.dos_mut().and_then(|dos| dos.disks.get_mut(index)) else {
        return Ok(());
    };
    disk.checked = true;
    let (header, unit, loaded) = (disk.header, disk.unit, disk.loaded);
    let request = Request {
        unit,
        command: MEDIA,
        ..Request::default()
    };
    let answered = ask(service, cpu, bus, header, request)?;
    if loaded && (answered.error != 0 || answered.media != CHANGED) {
        return Ok(());
    }
    let shape = service.dos_mut().and_then(|dos| {
        let image = dos.disk_image(index)?;
        image.forget();
        Some(image.shape())
    });
    let Some(shape) = shape else {
        return Ok(());
    };
    for sector in 0..shape.sectors {
        let request = Request {
            unit,
            command: INPUT,
            address: SECTOR,
            count: 1,
            first: sector as u32,
            ..Request::default()
        };
        if ask(service, cpu, bus, header, request)?.error != 0 {
            continue;
        }
        let at = SECTOR as usize;
        let data = bus.ram()[at..at + shape.sector].to_vec();
        if let Some(image) = service.dos_mut().and_then(|dos| dos.disk_image(index)) {
            image.fill(sector, &data);
        }
    }
    if let Some(disk) = service.dos_mut().and_then(|dos| dos.disks.get_mut(index)) {
        disk.loaded = true;
    }
    Ok(())
}

/// Give the drivers what a call has written. `false` when one did not take it.
pub(crate) fn flush(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
) -> Result<bool, RunError> {
    let count = service.dos_mut().map_or(0, |dos| dos.disks.len());
    let mut written = true;
    for index in 0..count {
        while let Some(dos) = service.dos_mut() {
            let next = dos.disk_image(index).and_then(DiskImage::next_change);
            let Some((sector, data)) = next else {
                break;
            };
            let (disk, checks) = (&dos.disks[index], dos.verifies());
            let (header, unit) = (disk.header, disk.unit);
            put(bus, SECTOR, &data)?;
            let request = Request {
                unit,
                command: if checks { OUTPUT_CHECKED } else { OUTPUT },
                address: SECTOR,
                count: 1,
                first: sector as u32,
                ..Request::default()
            };
            let failed = ask(service, cpu, bus, header, request)?.error != 0;
            let Some(dos) = service.dos_mut() else {
                break;
            };
            if failed {
                // What is here is not what the driver has.
                written = false;
                dos.disks[index].loaded = false;
            }
            if let Some(image) = dos.disk_image(index) {
                if failed {
                    image.forget();
                } else {
                    image.is_written(sector);
                }
            }
        }
    }
    Ok(written)
}

/// Before the host itself looks at the drives: all of them.
pub(crate) fn refresh_all(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
) -> Result<(), RunError> {
    let count = service.dos_mut().map_or(0, |dos| dos.disks.len());
    for index in 0..count {
        refresh(service, cpu, bus, index)?;
    }
    Ok(())
}

// ---- Characters ----

/// A call of DOS about a driver of characters, or about the drive of one.
/// `None` when it is about neither.
pub(crate) fn device_call(
    service: &mut P1Service,
    opcode: u16,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    sp: u32,
) -> Result<Option<i32>, RunError> {
    let Some(dos) = service.dos_mut() else {
        return Ok(None);
    };
    let word = |bus: &mut RamBus, at: u32| bus.read_word(GuestAddr(sp.wrapping_add(at))).ok();
    if opcode == 0xFF0F {
        let how = word(bus, 0).unwrap_or(0).to_be_bytes();
        let disk = dos
            .disk_of(bus, how[1])
            .map(|disk| (disk.header, disk.unit));
        let Some((header, unit)) = disk.filter(|_| !matches!(how[0], 1 | 6..=8)) else {
            return Ok(None);
        };
        let request = Request {
            unit,
            command: SENSE,
            how: 9,
            ..Request::default()
        };
        let answered = ask(service, cpu, bus, header, request)?;
        return Ok(Some(i32::from(answered.how)));
    }
    // `_DISKRED` and `_DISKWRT` go to the driver as they are.
    if let 0xFFF3 | 0xFFF4 = opcode {
        let mut args = Arguments { bus, at: sp };
        let read = |args: &mut Arguments| -> DosResult<(u32, u16, u32, u32)> {
            let (address, number) = (args.long()?, args.word()?);
            // With bit 31 the sector and the count are long words.
            let (first, count) = if address >> 31 == 0 {
                (u32::from(args.word()?), u32::from(args.word()?))
            } else {
                (args.long()?, args.long()?)
            };
            Ok((address & 0x7FFF_FFFF, number, first, count))
        };
        let Ok((address, number, first, count)) = read(&mut args) else {
            return Ok(None);
        };
        let Some(disk) = dos.disk_of(bus, number as u8) else {
            return Ok(None);
        };
        let (header, unit) = (disk.header, disk.unit);
        let writes = opcode == 0xFFF4;
        let request = Request {
            unit,
            command: if writes { OUTPUT } else { INPUT },
            address,
            count,
            first,
            ..Request::default()
        };
        let answered = ask(service, cpu, bus, header, request)?;
        if writes {
            // What is here is behind.
            let disks = service.dos_mut().map(|dos| dos.disks.iter_mut());
            for disk in disks.into_iter().flatten() {
                disk.loaded &= disk.header != header || disk.unit != unit;
            }
        }
        return Ok(Some(if answered.error == 0 { 0 } else { BAD_ACCESS }));
    }
    let number = match opcode {
        0xFF03 | 0xFF04 | 0xFF12 | 0xFF13 => Some(3),
        0xFF05 | 0xFF11 => Some(4),
        0xFF3F | 0xFF40 | 0xFF42 | 0xFF57 => word(bus, 0),
        0xFF1B => word(bus, 0),
        0xFF1D | 0xFF44 => word(bus, 2),
        0xFF1C | 0xFF1E => word(bus, 4),
        _ => None,
    };
    let Some((header, mode, opened)) = number.and_then(|number| dos.driver_of(number)) else {
        return Ok(None);
    };
    let raw = dos.is_raw(opened);
    let mut device = Characters {
        service,
        cpu,
        bus,
        header,
        raw,
    };
    let done = device.serve(opcode, sp, mode, opened)?;
    Ok(Some(done.unwrap_or_else(|code| code)))
}

/// Move one character by way of XNR's own byte. `None` is an error of the
/// driver. A driver inside a driver leaves the byte of the outer one alone.
fn one(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    header: u32,
    (command, byte): (u8, u8),
) -> Result<Option<u8>, RunError> {
    let before = long(bus, BYTE)?;
    put(bus, BYTE, &[byte])?;
    let request = Request {
        command,
        address: BYTE,
        count: 1,
        ..Request::default()
    };
    let answered = ask(service, cpu, bus, header, request)?;
    let byte = bus.read_byte(GuestAddr(BYTE)).map_err(|_| lost())?;
    put(bus, BYTE, &before.to_be_bytes())?;
    Ok((answered.error == 0).then_some(byte))
}

pub(crate) fn take(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    header: u32,
) -> Result<Option<u8>, RunError> {
    one(service, cpu, bus, header, (INPUT, 0))
}

/// `false` when the driver did not take it.
pub(crate) fn give(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    header: u32,
    byte: u8,
) -> Result<bool, RunError> {
    Ok(one(service, cpu, bus, header, (OUTPUT, byte))?.is_some())
}

/// The next character, which stays there. 0 is that there is none yet, and
/// `None` an error of the driver.
pub(crate) fn look(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    header: u32,
) -> Result<Option<u8>, RunError> {
    let request = Request {
        command: SENSE,
        ..Request::default()
    };
    let answered = ask(service, cpu, bus, header, request)?;
    Ok((answered.error == 0).then_some(answered.how))
}

/// Let the driver forget what it has for a reader.
pub(crate) fn forget(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    header: u32,
) -> Result<(), RunError> {
    let request = Request {
        command: INPUT_FORGET,
        ..Request::default()
    };
    ask(service, cpu, bus, header, request).map(|_| ())
}

struct Characters<'a> {
    service: &'a mut P1Service,
    cpu: &'a mut M68kCpu,
    bus: &'a mut RamBus,
    header: u32,
    raw: bool,
}

type Served<T> = Result<DosResult<T>, RunError>;

/// Give a DOS error to the guest, and go on with the value otherwise.
macro_rules! dos_try {
    ($value:expr) => {
        match $value {
            Ok(value) => value,
            Err(code) => return Ok(Err(code)),
        }
    };
}

impl Characters<'_> {
    /// Move bytes, and say whether the driver did.
    fn moves(&mut self, command: u8, address: u32, count: u32) -> Served<()> {
        let request = Request {
            command,
            address,
            count,
            ..Request::default()
        };
        let answered = ask(self.service, self.cpu, self.bus, self.header, request)?;
        Ok(if answered.error == 0 {
            Ok(())
        } else {
            Err(BAD_ACCESS)
        })
    }

    fn is_ready(&mut self, command: u8) -> Result<bool, RunError> {
        self.moves(command, 0, 0).map(|answer| answer.is_ok())
    }

    fn byte(&mut self, at: u32) -> DosResult<u8> {
        let byte = self.bus.read_byte(GuestAddr(at));
        byte.map_err(|_| BAD_ACCESS)
    }

    /// One character that goes to no buffer of the guest.
    fn get(&mut self) -> Served<i32> {
        let got = take(self.service, self.cpu, self.bus, self.header)?;
        Ok(got.map(i32::from).ok_or(BAD_ACCESS))
    }

    fn give(&mut self, byte: u8) -> Served<i32> {
        let taken = give(self.service, self.cpu, self.bus, self.header, byte)?;
        Ok(if taken { Ok(1) } else { Err(BAD_ACCESS) })
    }

    fn serve(&mut self, opcode: u16, sp: u32, mode: u16, opened: usize) -> Served<i32> {
        let mut args = Arguments {
            bus: self.bus,
            at: sp,
        };
        // One that was opened to be written can be read, as on M0.
        let writes = mode != 0;
        match opcode {
            0xFF12 => Ok(Ok(if self.is_ready(SENSE)? { 0xFF } else { 0 })),
            0xFF11 | 0xFF13 => Ok(Ok(if self.is_ready(OUTPUT_READY)? {
                0xFF
            } else {
                0
            })),
            0xFF03 => {
                // As long as there is none, somebody else may have the time.
                if !self.is_ready(SENSE)? {
                    return Ok(Err(vfs::PENDING));
                }
                self.get()
            }
            0xFF04 | 0xFF05 => {
                let byte = dos_try!(args.word()) as u8;
                if !self.is_ready(OUTPUT_READY)? {
                    return Ok(Err(vfs::PENDING));
                }
                self.give(byte)
            }
            0xFF42 | 0xFF57 => Ok(Ok(0)),
            0xFF1B => self.get(),
            0xFF1D => {
                let byte = dos_try!(args.word()) as u8;
                if !writes {
                    return Ok(Err(BAD_ACCESS));
                }
                self.give(byte)
            }
            0xFF1C => {
                let buffer = dos_try!(args.long());
                self.line(buffer)
            }
            0xFF1E => {
                let text = dos_try!(args.long());
                if !writes {
                    return Ok(Err(BAD_ACCESS));
                }
                let mut length = 0;
                while dos_try!(self.byte(text.wrapping_add(length))) != 0 {
                    length += 1;
                }
                if length != 0 {
                    dos_try!(self.moves(OUTPUT, text, length)?);
                }
                Ok(Ok(length as i32))
            }
            0xFF3F | 0xFF40 => {
                args.at = args.at.wrapping_add(2);
                let address = dos_try!(args.long());
                let length = dos_try!(args.long()).min(0x00FF_FFFF);
                let output = opcode == 0xFF40;
                if output && !writes {
                    return Ok(Err(BAD_ACCESS));
                }
                self.transfer(output, address, length)
            }
            _ => {
                let how = dos_try!(args.word());
                let rest = args.at.wrapping_add(2);
                self.control(how, rest, opened)
            }
        }
    }

    /// All at once when the device is raw. Otherwise byte by byte, and what is
    /// read ends after LF and after `$1A`.
    fn transfer(&mut self, output: bool, address: u32, length: u32) -> Served<i32> {
        let command = if output { OUTPUT } else { INPUT };
        if length == 0 {
            return Ok(Ok(0));
        }
        if self.raw {
            dos_try!(self.moves(command, address, length)?);
            return Ok(Ok(length as i32));
        }
        for done in 0..length {
            let at = address.wrapping_add(done);
            dos_try!(self.moves(command, at, 1)?);
            if !output && matches!(dos_try!(self.byte(at)), b'\n' | 0x1A) {
                return Ok(Ok(done as i32 + 1));
            }
        }
        Ok(Ok(length as i32))
    }

    /// `_FGETS`: CR is passed over, and the next byte goes in its place.
    fn line(&mut self, buffer: u32) -> Served<i32> {
        let room = dos_try!(self.byte(buffer));
        let mut count = 0;
        while count < room {
            let at = buffer.wrapping_add(2 + u32::from(count));
            dos_try!(self.moves(INPUT, at, 1)?);
            match dos_try!(self.byte(at)) {
                b'\n' => break,
                b'\r' => {}
                byte => {
                    count += 1;
                    if byte == 0x1A {
                        break;
                    }
                }
            }
        }
        let end = buffer.wrapping_add(2 + u32::from(count));
        for (at, byte) in [(end, 0), (buffer.wrapping_add(1), count)] {
            let written = self.bus.write_byte(GuestAddr(at), byte);
            dos_try!(written.map_err(|_| BAD_ACCESS));
        }
        Ok(Ok(i32::from(count)))
    }

    /// `_IOCTRL`.
    fn control(&mut self, how: u16, at: u32, opened: usize) -> Served<i32> {
        const NOT_DEVICE: i32 = -17;
        const RAW: u16 = 0x20;
        let kind = self.bus.read_word(GuestAddr(self.header.wrapping_add(4)));
        let kind = dos_try!(kind.map_err(|_| BAD_ACCESS));
        let mut args = Arguments { bus: self.bus, at };
        match how {
            0 => {
                let raw = if self.raw { RAW } else { 0 };
                Ok(Ok(i32::from(kind & 0xFF00 | 0xC0 | raw)))
            }
            1 => {
                let raw = dos_try!(args.word()) & RAW;
                if let Some(dos) = self.service.dos_mut() {
                    dos.set_raw(opened, raw != 0);
                }
                Ok(Ok(i32::from(0xC0 | raw)))
            }
            2 | 3 if kind & CONTROLS != 0 => {
                let address = dos_try!(args.long());
                let length = dos_try!(args.long());
                let command = if how == 2 { CONTROL_IN } else { CONTROL_OUT };
                Ok(self.moves(command, address, length)?.map(|()| 0))
            }
            6 | 7 => {
                let command = if how == 6 { INPUT_READY } else { OUTPUT_READY };
                Ok(Ok(if self.is_ready(command)? { -1 } else { 0 }))
            }
            _ => Ok(Err(NOT_DEVICE)),
        }
    }
}

/// What a call about a driver comes to. [`vfs::PENDING`] is a call that waits.
pub(crate) fn outcome(cpu: &mut M68kCpu, d0: i32) -> ServiceOutcome {
    if d0 == vfs::PENDING {
        return ServiceOutcome::Block;
    }
    cpu.set_d(0, d0 as u32);
    ServiceOutcome::Return { cost: 0 }
}

// ---- The start ----

/// Load the drivers from `at` on, one after another, and let each make itself
/// ready. Gives the end of the last, and those that did not want to stay.
pub(crate) fn load_all(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    mut at: u32,
    lines: &[String],
) -> Result<(u32, Vec<String>), StartError> {
    let mut gone = Vec::new();
    if lines.len() > DRIVERS_MAX {
        let reason = format!("a run can have {DRIVERS_MAX} drivers");
        return Err(StartError::Driver(lines[DRIVERS_MAX].clone(), reason));
    }
    for line in lines {
        let refuse = |reason: &str| StartError::Driver(line.clone(), reason.to_string());
        match load_one(service, cpu, bus, at, line) {
            Ok(Some(end)) => at = end,
            Ok(None) => gone.push(line.clone()),
            Err(Trouble::Is(reason)) => return Err(refuse(&reason)),
            // A limit of the run, or somebody wants it to stop.
            Err(Trouble::Run(
                error
                @ (RunError::Budget | RunError::Cycles | RunError::Late | RunError::Cancelled),
            )) => return Err(error.into()),
            Err(Trouble::Run(error)) => {
                return Err(refuse(&format!("it stopped at its start: {error:X?}")))
            }
        }
    }
    Ok((at, gone))
}

enum Trouble {
    Is(String),
    Run(RunError),
}

impl From<RunError> for Trouble {
    fn from(error: RunError) -> Self {
        Self::Run(error)
    }
}

impl From<&str> for Trouble {
    fn from(reason: &str) -> Self {
        Self::Is(reason.to_string())
    }
}

/// The end of the driver, or `None` when its INIT gave an error.
fn load_one(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    at: u32,
    line: &str,
) -> Result<Option<u32>, Trouble> {
    let line = to_guest(line).ok_or("it has a character that Human68k does not")?;
    let mut words = line
        .split(|byte| matches!(byte, b' ' | b'\t'))
        .filter(|word| !word.is_empty());
    let path = words.next().ok_or("it has no name")?;
    // It can be on the disk of a driver before it.
    refresh_all(service, cpu, bus)?;
    let dos = service.dos_mut().ok_or("there are no drives")?;
    let file = dos.driver_file(bus, path);
    let (folder, name, file) =
        file.map_err(|code| Trouble::Is(format!("the file could not be read ({code})")))?;

    let mut full = vec![b'\\'];
    for part in folder.0.iter().chain([&name]) {
        full.extend(vfs::fold(part));
        full.push(b'\\');
    }
    full.pop();
    let mut given = full.clone();
    given.push(0);
    for word in words {
        given.extend(word);
        given.push(0);
    }
    given.push(0);
    if given.len() > WORDS_SIZE {
        return Err("its arguments are too long".into());
    }

    let kind = if file.starts_with(b"HU") {
        Kind::X
    } else {
        Kind::R
    };
    let top = long(bus, MEMORY_END.0)?;
    let loaded = load(bus, &file, kind, GuestAddr(at), GuestAddr(top))
        .map_err(|error| Trouble::Is(format!("it is no driver, or has no room: {error:?}")))?;
    let image = at..loaded.image_end.0;

    // The headers in the file, in their order.
    let mut headers = vec![at];
    loop {
        let last = headers[headers.len() - 1];
        if last & 1 != 0 || !image.contains(&last) || !image.contains(&last.wrapping_add(21)) {
            return Err("it has no header of a driver".into());
        }
        let name = name_at(bus, last).ok_or_else(lost)?;
        if let Some((_, reason)) = REFUSED.iter().find(|(refused, _)| **refused == name) {
            return Err((*reason).into());
        }
        let next = long(bus, last)?;
        if next == u32::MAX {
            break;
        }
        if headers.len() >= MOST_DEVICES {
            return Err("its headers do not end".into());
        }
        headers.push(next);
    }

    let mut end = None;
    for header in headers {
        // The host says which did not stay.
        if let Some(its_end) = init(service, cpu, bus, (header, at), &given)? {
            end = Some(its_end);
        }
    }
    Ok(end)
}

fn init(
    service: &mut P1Service,
    cpu: &mut M68kCpu,
    bus: &mut RamBus,
    (header, base): (u32, u32),
    words: &[u8],
) -> Result<Option<u32>, Trouble> {
    let next = service.dos_mut().map_or(0, |dos| dos.next_drive());
    let mut packet = [0; 32];
    packet[0] = INIT_LENGTH;
    packet[14..18].copy_from_slice(&header.to_be_bytes());
    packet[18..22].copy_from_slice(&WORDS.to_be_bytes());
    packet[22] = next as u8;
    put(bus, WORDS, words)?;
    put(bus, PACKET, &packet)?;
    call(service, cpu, bus, header)?;

    let mut byte = |at| bus.read_byte(GuestAddr(PACKET + at)).map_err(|_| lost());
    let (error, units) = ([byte(3)?, byte(4)?], byte(13)?);
    if error != [0, 0] {
        return Ok(None);
    }
    let end = long(bus, PACKET + 14)?;
    let top = long(bus, MEMORY_END.0)?;
    if end <= base || end > top || top as usize > bus.ram().len() {
        return Err("it says that it ends where it starts, or outside memory".into());
    }
    let end = end.next_multiple_of(2);
    let kind = bus.read_word(GuestAddr(header + 4)).map_err(|_| lost())?;
    if kind & CHARACTER == 0 {
        let tables = long(bus, PACKET + 18)?;
        for unit in 0..units {
            let table = long(bus, tables.wrapping_add(u32::from(unit) * 4))?;
            let mut bytes = [0; 16];
            for (at, byte) in (0..).zip(&mut bytes) {
                let read = bus.read_byte(GuestAddr(table.wrapping_add(at)));
                *byte = read.map_err(|_| lost())?;
            }
            let image = DiskImage::of_driver(Shape::of_driver(&bytes)?);
            let dos = service.dos_mut().ok_or("there are no drives")?;
            if !dos.add_disk(image, header, unit) {
                return Err("a run can have no more drives than A to D".into());
            }
        }
    }
    link(bus, header)?;
    let standard = match &name_at(bus, header).ok_or_else(lost)? {
        b"AUX     " => Some(3),
        b"PRN     " => Some(4),
        _ => None,
    };
    if let (Some(number), Some(dos)) = (standard, service.dos_mut()) {
        dos.replace_standard(number, header);
    }
    Ok(Some(end))
}

/// Put a driver at the end of the list of devices.
fn link(bus: &mut RamBus, header: u32) -> Result<(), Trouble> {
    let mut last = DEVICES_AT;
    for _ in 0..MOST_DEVICES {
        let next = long(bus, last)?;
        if next == u32::MAX {
            put(bus, last, &header.to_be_bytes())?;
            put(bus, header, &u32::MAX.to_be_bytes())?;
            return Ok(());
        }
        last = next;
    }
    Err("the list of devices does not end".into())
}

/// Whether a call of DOS may be about a driver at all.
pub(crate) fn may_have(dos: &Dos) -> bool {
    !dos.disks.is_empty()
}
