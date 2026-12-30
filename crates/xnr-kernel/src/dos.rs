//! Human68k's file calls for M3 on its drives (DOS-001, DOS-002).
//!
//! Handles are Human68k's numbers; a host file never shows its own. The
//! current folder is in guest RAM. A search keeps its place in the guest's
//! buffer and its list on the host. Rules are in `reports/p4-vfs.md`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use xnr_machine::{BusError, RamBus};
use xnr_types::keep::{shape_of, Broken, Keep, Source};
use xnr_types::GuestAddr;

use crate::console::Console;
use crate::drive::{Drive, DriveFile};
use crate::driver;
use crate::floppy::{self, Floppies};
use crate::hook;
use crate::image::DiskImage;
use crate::layout::{write_u32, AccessError, Field, Layouts};
use crate::limits::{Allowance, Control, Limits};
use crate::memory::{self, Memory, MemoryError, MemoryResult, Placement};
use crate::process::ProcessFields;
use crate::vfs::{
    self, Create, Device, DosResult, Entry, GuestPath, HostFolder, Name, ARCHIVE, BAD_ACCESS,
    BAD_HANDLE, BAD_NAME, FOLDER, HIDDEN, NO_FILE, NO_FOLDER, READ_ONLY_FILE, SYSTEM,
    TOO_MANY_FILES, VOLUME,
};

/// Handles 0 to 4 are the console, AUX and PRN. Files take the next ones.
const FIRST_FILE: usize = 5;
/// With `FILES = 30` in the reference CONFIG.SYS, M0 gives handles up to 30.
const HANDLES: usize = 31;
/// The blocks that `_GET_FCB_ADR` tells of, one for each open file.
const BLOCKS_AT: u32 = 0x3000;
const BLOCK_SIZE: usize = 0x60;
/// `LASTDRIVE = Z`, as M0 has it.
const DRIVES_MAX: i32 = 26;
/// The drives a run can have: their current folders have their places in
/// guest RAM.
pub const DRIVES: usize = 4;
/// Extended drive limit (`A:`..=`Z:`) available only in the `x68k-ext-lab`
/// experimental profile (Phase 6 / T-09).
pub const EXT_DRIVES: usize = 26;
/// Searches a run keeps, and the entries in them. Past either, the search
/// that has rested longest goes.
const SEARCHES: usize = 1024;
const SEARCH_ENTRIES: usize = 1 << 20;

const NO_MORE_FILES: i32 = -18;
/// Where `_NAMESTS` and `_NAMECK` put the name, and `_NAMECK` the extension.
const NAME_AT: u32 = 67;
const EXTENSION_AT: u32 = 86;
/// What `_DSKFRE` says of a drive: free clusters, all clusters, sectors in a
/// cluster, bytes in a sector.
const FREE_SPACE: [u16; 4] = [0x7FFF, 0x7FFF, 32, 1024];
/// What `_GETDPB` says of a 2HD disk after the drive and its unit: the bytes of
/// a sector, the sectors of a cluster less one and their shift, the first
/// sector of the FAT, how many FATs and their sectors, the entries of the
/// root, the first sector of the data, the clusters, the first sector of the
/// root, the address of the driver, the ID of the disk, the next block, and
/// the first cluster of the current folder.
const DISK_PARAMETERS: [u16; 14] = [
    1024, 0, 1, 0x0202, 192, 11, 1224, 5, 0, 0, 0xFEFF, 0xFFFF, 0xFFFF, 0,
];
/// The same for a drive that is a folder: M3's own numbers, for a hard disk
/// (its ID is `$F7`) as large as [`FREE_SPACE`] says. It has no sectors, and
/// `_DISKRED` stays unsupported.
const FOLDER_PARAMETERS: [u16; 14] = [
    FREE_SPACE[3],
    ((FREE_SPACE[2] - 1) << 8) | FREE_SPACE[2].trailing_zeros() as u16,
    1,
    0x0240,
    512,
    145,
    FREE_SPACE[1] + 1,
    129,
    0,
    0,
    0xF7FF,
    0xFFFF,
    0xFFFF,
    0,
];
/// Which byte of these is 0 once the disk is written.
const IN_USE: usize = 23;
/// `_DRVCTRL` of a drive with a disk in it, and of one that is protected.
const DISK_IN: i32 = 2;
const PROTECTED: i32 = 8;
/// And of a hard disk, whatever is asked for.
const HARD_DISK_IN: i32 = 0x42;
/// And what its locks add.
const DISK_LOCKED: u8 = 0x50;
const LAMP_ON: u8 = 0x80;
/// `_IOCTRL` of a handle or for something that has none.
const NOT_DEVICE: i32 = -17;
/// `_IOCTRL` that asks whether a device is ready.
const NOT_READY: i32 = -1;
const BAD_ARGUMENT: i32 = -14;
/// `_BUS_ERR`: the first place cannot be read, or the second not written.
const CANNOT_READ: i32 = 2;
const CANNOT_WRITE: i32 = 1;

/// What the guest's search buffer holds before the found entry.
const SEARCH_STATE: u32 = 21;
const NAME_BYTES: u32 = 23;

type Shared = Rc<RefCell<OpenFile>>;

#[derive(Debug)]
struct OpenFile {
    file: DriveFile,
    mode: u16,
    /// Its place among the open files, the lowest free from 5 at the opening.
    /// `_DUP2` gives it for any handle on the file.
    number: usize,
    /// Date and time `_FILEDATE` set, put on the host file at close.
    time: Option<u32>,
    /// Written since it was opened or its time was set. Then the close gives
    /// the file the time of the close.
    written: bool,
}

#[derive(Debug, Clone)]
enum Handle {
    /// Writes go to the screen or away.
    Device(Open),
    File(Shared),
}

/// A device that is open: how, and by which number it was opened first.
#[derive(Debug, Clone, Copy)]
struct Open {
    device: Device,
    mode: u16,
    number: usize,
}

/// The five handles every program starts with.
fn standard(number: usize) -> Handle {
    let (device, mode) = match number {
        0 => (Device::Keyboard, 0),
        1 | 2 => (Device::Screen, 1),
        3 => (Device::Aux, 2),
        _ => (Device::Printer, 1),
    };
    Handle::Device(Open {
        device,
        mode,
        number,
    })
}

#[derive(Debug, Clone, Default)]
struct Search {
    folder: GuestPath,
    /// `None` where the guest has deleted or renamed one since.
    entries: Vec<Option<Entry>>,
    /// A pattern with `*` or `?` ends with "no file", one without with "no
    /// more files", as M0 does.
    end: i32,
    /// When it was last asked, by count.
    used: u32,
}

/// What handle 0 or 1 is to the calls that name no handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stream {
    Console,
    File,
    Nothing,
    /// A device of a driver, by its header.
    Driver(u32),
}

#[derive(Debug)]
pub struct Dos {
    /// Which process opened each handle. They share one table, and a process
    /// closes its own at its end.
    owners: [u32; HANDLES],
    /// The process that makes the call being served.
    caller: u32,
    pub(crate) fields: ProcessFields,
    /// Drive A and on.
    drives: Vec<Option<Drive>>,
    floppies: Floppies,
    current: Field,
    /// The current folders of the drives after A, one after another.
    others: Field,
    current_drive: Field,
    pub(crate) console: Console,
    break_check: Field,
    vectors: Field,
    handles: Vec<Option<Handle>>,
    pub(crate) allowance: Allowance,
    /// What `_DRVCTRL` locks of each drive, as its answer has it.
    locks: [u8; 26],
    /// What may end the run, asked while a program is looked for.
    pub(crate) control: Control,
    searches: BTreeMap<u32, Search>,
    next_search: u32,
    /// The hidden, system and archive bits that were set, by full guest path.
    /// The host cannot keep them.
    bits: BTreeMap<Vec<u8>, u8>,
    /// The machine's clock at the call, as a DOS date and time.
    pub(crate) clock_time: u32,
    pub(crate) memory: Memory,
    /// The handles `_DUP0` gave a file. They do not keep it open.
    lent: [bool; FIRST_FILE],
    /// What `_DUP0` was given for each, for when that is gone.
    numbers: [usize; FIRST_FILE],
    /// What `_VERIFY` was given last.
    verify: u16,
    /// What `_FFLUSH_SET` was given last.
    flush: u16,
    /// `_OS_PATCH` (`$FF7B` / `$FFAB`) handler addresses for modes 1..=4.
    /// Defaults to a readable zeroed RAM address so callers probing for
    /// `TwentyOne.x` signatures see it as absent without faulting.
    os_patches: [u32; 4],
    /// Where `_FATCHK` says the files of host folders are.
    places: BTreeMap<(u64, u64), u32>,
    /// The disks that drivers of the guest have.
    pub(crate) disks: Vec<DriverDisk>,
    /// Which of them a call named before its driver was asked.
    stale: Cell<Option<usize>>,
    /// The drivers that took the place of AUX and PRN, by their handles.
    replaced: [Option<u32>; FIRST_FILE],
    /// Whether a device is read and written as it is (`_IOCTRL`), by the number
    /// it was opened by.
    raw: [bool; HANDLES + 1],
    /// Virtual drive assignments set by `_ASSIGN` (`drive_index -> (mode, target_path)`).
    assigns: BTreeMap<u8, (u8, Vec<u8>)>,
    /// Opt-in virtual character device `XNRSVC` handler (disabled in base profile).
    xnrsvc: Option<XnrSvc>,
    /// Pending response bytes queued for guest `_READ` from `XNRSVC`.
    xnrsvc_rx: std::collections::VecDeque<u8>,
    /// Current folders for extended drives `E:`..=`Z:` (stored off-RAM so base
    /// oswork layout is never overwritten).
    ext_current: RefCell<BTreeMap<u8, GuestPath>>,
}

/// Callback invoked when a guest writes a request to the opt-in `XNRSVC` device.
pub type XnrSvcHandler = Box<dyn FnMut(&[u8]) -> Vec<u8>>;

struct XnrSvc(XnrSvcHandler);

impl std::fmt::Debug for XnrSvc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("XnrSvc(..)")
    }
}

fn is_xnrsvc_name(path: &[u8]) -> bool {
    let last = path
        .iter()
        .rposition(|b| matches!(*b, b'\\' | b'/' | b':'))
        .map_or(0, |i| i + 1);
    let name = path[last..].trim_ascii();
    name.eq_ignore_ascii_case(b"XNRSVC")
}

/// A drive that a driver of the guest has.
#[derive(Debug)]
pub(crate) struct DriverDisk {
    pub drive: usize,
    pub header: u32,
    pub unit: u8,
    /// Whether the copy has what is on the disk.
    pub loaded: bool,
    /// Whether the driver was asked for the call under way.
    pub checked: bool,
}

/// What a call does, beyond its D0, that the console has to do.
pub enum Answer {
    Done(i32),
    /// Bytes for the console of handle 1 or 2, then D0.
    Console(Vec<u8>, i32),
    /// The memory chain in guest RAM is broken: the run stops with this.
    Stop(&'static str),
}

fn reached<T>(result: Result<T, BusError>) -> DosResult<T> {
    result.map_err(|_| BAD_ACCESS)
}

/// Arguments on the guest's stack.
pub(crate) struct Arguments<'a> {
    pub bus: &'a mut RamBus,
    pub at: u32,
}

impl Arguments<'_> {
    pub fn word(&mut self) -> DosResult<u16> {
        let value = reached(self.bus.read_word(GuestAddr(self.at)))?;
        self.at = self.at.wrapping_add(2);
        Ok(value)
    }

    pub fn long(&mut self) -> DosResult<u32> {
        let value = reached(self.bus.read_long(GuestAddr(self.at)))?;
        self.at = self.at.wrapping_add(4);
        Ok(value)
    }

    /// A text at an address the stack gives: up to 256 bytes.
    fn text(&mut self) -> DosResult<Vec<u8>> {
        let mut at = self.long()?;
        let mut out = Vec::new();
        for _ in 0..256 {
            let byte = reached(self.bus.read_byte(GuestAddr(at)))?;
            if byte == 0 {
                return Ok(out);
            }
            out.push(byte);
            at = at.wrapping_add(1);
        }
        Err(BAD_NAME)
    }
}

fn full(folder: &GuestPath, name: &[u8]) -> Vec<u8> {
    let inner = folder.join(name).to_bytes();
    vfs::fold(&[&[folder.letter(), b':'], &inner[..]].concat())
}

/// A path taken apart.
struct Parts {
    folder: GuestPath,
    base: Vec<u8>,
    extension: Vec<u8>,
    /// Whether the name was written with a `.`.
    dot: bool,
}

impl Parts {
    /// The folder with a `\` before and after, and a 0.
    fn path(&self) -> Vec<u8> {
        let mut path = vec![b'\\'];
        for folder in &self.folder.0 {
            path.extend(folder);
            path.push(b'\\');
        }
        path.push(0);
        path
    }

    /// The name as a directory entry has it: 8 bytes, the extension, and 10
    /// bytes more of the name.
    fn entry(&self) -> Vec<u8> {
        let (first, rest) = self.base.split_at(self.base.len().min(8));
        let mut name = first.to_vec();
        name.resize(8, b' ');
        name.extend(&self.extension);
        name.resize(11, b' ');
        name.extend(rest);
        name.resize(21, 0);
        name
    }

    /// `$FF` for no name, or the number of `?` in the first 8 bytes and the
    /// extension.
    fn wild(&self) -> usize {
        if self.base.is_empty() {
            return 0xFF;
        }
        let all = self.base.iter().take(8).chain(&self.extension);
        all.filter(|byte| **byte == b'?').count()
    }
}

fn put(bus: &mut RamBus, at: u32, bytes: &[u8]) -> DosResult {
    for (offset, byte) in (0..).zip(bytes) {
        reached(bus.write_byte(GuestAddr(at.wrapping_add(offset)), *byte))?;
    }
    Ok(())
}

/// `_BUS_ERR`: copy 1, 2 or 4 bytes and say whether that can be done.
fn probe(args: &mut Arguments) -> DosResult<i32> {
    let (from, to) = (args.long()?, args.long()?);
    let size = args.word()?;
    if !matches!(size, 1 | 2 | 4) || (size != 1 && (from | to) & 1 != 0) {
        return Err(-1);
    }
    let bus = &mut *args.bus;
    let (from, to) = (GuestAddr(from), GuestAddr(to));
    let read = match size {
        1 => bus.read_byte(from).map(u32::from),
        2 => bus.read_word(from).map(u32::from),
        _ => bus.read_long(from),
    };
    let Ok(value) = read else {
        return Ok(CANNOT_READ);
    };
    let written = match size {
        1 => bus.write_byte(to, value as u8),
        2 => bus.write_word(to, value as u16),
        _ => bus.write_long(to, value),
    };
    Ok(if written.is_ok() { 0 } else { CANNOT_WRITE })
}

/// Whether a key of [`full`] is of a folder or of something in it.
fn is_at_or_below(key: &[u8], folder: &[u8]) -> bool {
    matches!(key.strip_prefix(folder), Some([] | [b'\\', ..]))
}

impl Dos {
    pub fn new(layouts: &Layouts, drives: Vec<Option<Drive>>) -> Result<Self, AccessError> {
        let work = &layouts.oswork;
        let mut handles = vec![None; HANDLES];
        for (number, handle) in handles.iter_mut().enumerate().take(FIRST_FILE) {
            *handle = Some(standard(number));
        }
        Ok(Self {
            drives,
            floppies: Floppies::default(),
            current: work.get("m3_current_folder")?.clone(),
            others: work.get("m3_other_folders")?.clone(),
            current_drive: work.get("m3_current_drive")?.clone(),
            console: Console::new(layouts)?,
            break_check: work.get("m3_break_check")?.clone(),
            vectors: work.get("dos_vectors")?.clone(),
            handles,
            allowance: Allowance::new(Limits::default()),
            locks: [0; 26],
            control: Control::default(),
            searches: BTreeMap::new(),
            next_search: 0,
            bits: BTreeMap::new(),
            clock_time: 0,
            memory: Memory::new(layouts)?,
            lent: [false; FIRST_FILE],
            numbers: [0, 1, 2, 3, 4],
            verify: 0,
            flush: 1,
            os_patches: [0x0000_0100; 4],
            places: BTreeMap::new(),
            disks: Vec::new(),
            stale: Cell::new(None),
            replaced: [None; FIRST_FILE],
            raw: [false; HANDLES + 1],
            assigns: BTreeMap::new(),
            xnrsvc: None,
            xnrsvc_rx: std::collections::VecDeque::new(),
            ext_current: RefCell::new(BTreeMap::new()),
            owners: [0; HANDLES],
            caller: 0,
            fields: ProcessFields::new(layouts)?,
        })
    }

    /// Drive A is the current one, and every drive is at its root.
    pub fn start(&self, bus: &mut RamBus) -> Result<(), AccessError> {
        let wide = |field: &Field| (field.offset, field.width.unwrap_or(0));
        for (at, width) in [
            &self.current,
            &self.others,
            &self.current_drive,
            &self.break_check,
        ]
        .map(wide)
        {
            for offset in 0..width {
                bus.write_byte(GuestAddr(at + offset), 0)
                    .map_err(|_| AccessError::Range)?;
            }
        }
        if self.vectors.offset != hook::TABLE {
            return Err(AccessError::Range);
        }
        hook::publish(bus).ok_or(AccessError::Range)?;
        self.console.start(bus)
    }

    /// Where the current folder of a drive is, and its room.
    fn folder_field(&self, drive: u8) -> (u32, u32) {
        let width = self.current.width.unwrap_or(66);
        match drive.checked_sub(1) {
            None => (self.current.offset, width),
            Some(index) => (self.others.offset + u32::from(index) * width, width),
        }
    }

    /// The current drive. The guest may have written anything here; what is no
    /// drive of the run is A.
    pub(crate) fn current_drive(&self, bus: &mut RamBus) -> DosResult<u8> {
        let drive = reached(bus.read_word(GuestAddr(self.current_drive.offset)))?;
        let known = self
            .drives
            .get(usize::from(drive))
            .is_some_and(Option::is_some);
        Ok(if known { drive as u8 } else { 0 })
    }

    /// The current folder of the current drive.
    pub(crate) fn current(&self, bus: &mut RamBus) -> DosResult<GuestPath> {
        let drive = self.current_drive(bus)?;
        self.current_of(bus, drive)
    }

    fn current_of(&self, bus: &mut RamBus, drive: u8) -> DosResult<GuestPath> {
        if usize::from(drive) >= DRIVES {
            return Ok(self
                .ext_current
                .borrow()
                .get(&drive)
                .cloned()
                .unwrap_or_else(|| GuestPath(Vec::new(), drive)));
        }
        let (at, width) = self.folder_field(drive);
        let mut text = Vec::new();
        for index in 0..width.saturating_sub(1) {
            let byte = reached(bus.read_byte(GuestAddr(at + index)))?;
            if byte == 0 {
                break;
            }
            text.push(byte);
        }
        // The guest may have written anything here. What is no path is the root.
        let root = GuestPath(Vec::new(), drive);
        let (folder, last) =
            vfs::resolve(&text, &root, false).unwrap_or_else(|_| (root.clone(), Vec::new()));
        if folder.0.iter().any(|name| vfs::is_pattern(name)) {
            return Ok(root);
        }
        Ok(if last.is_empty() {
            folder
        } else {
            folder.join(&last)
        })
    }

    fn set_current(&self, bus: &mut RamBus, path: &GuestPath) -> DosResult {
        if usize::from(path.1) >= DRIVES {
            self.ext_current.borrow_mut().insert(path.1, path.clone());
            return Ok(());
        }
        let (at, width) = self.folder_field(path.1);
        let mut text = path.to_bytes();
        text.push(0);
        // Never past the field, whatever the path.
        if text.len() > width as usize {
            return Err(BAD_NAME);
        }
        for (index, byte) in (0..).zip(text) {
            reached(bus.write_byte(GuestAddr(at + index), byte))?;
        }
        Ok(())
    }

    /// `_CHGDRV`: 26, the drives there can be; for one of these that is not
    /// there, its own number, and nothing changes.
    pub(crate) fn change_drive(&self, bus: &mut RamBus, drive: u16) -> DosResult<i32> {
        if self
            .drives
            .get(usize::from(drive))
            .is_none_or(Option::is_none)
        {
            return Ok(i32::from(drive).min(DRIVES_MAX));
        }
        reached(bus.write_word(GuestAddr(self.current_drive.offset), drive))?;
        Ok(DRIVES_MAX)
    }

    pub(crate) fn drive(&self, path: &GuestPath) -> DosResult<&Drive> {
        let drive = self.drives.get(usize::from(path.1));
        let drive = drive.and_then(Option::as_ref).ok_or(vfs::BAD_DRIVE)?;
        let of = |disk: &DriverDisk| disk.drive == usize::from(path.1);
        if let Some(index) = self.disks.iter().position(of) {
            if !self.disks[index].checked {
                self.stale.set(Some(index));
                return Err(vfs::PENDING);
            }
        }
        Ok(drive)
    }

    // ---- Drivers of the guest ----

    /// A new call of DOS: each driver is to be asked again.
    pub(crate) fn uncheck(&mut self) {
        self.stale.set(None);
        for disk in &mut self.disks {
            disk.checked = false;
        }
    }

    pub(crate) fn take_stale(&self) -> Option<usize> {
        self.stale.take()
    }

    pub(crate) fn disk_image(&self, index: usize) -> Option<&DiskImage> {
        let disk = self.disks.get(index)?;
        self.drives.get(disk.drive)?.as_ref()?.image()
    }

    /// The number the next drive gets.
    pub(crate) fn next_drive(&self) -> usize {
        let last = self.drives.iter().rposition(Option::is_some);
        last.map_or(0, |last| last + 1)
    }

    /// `false` when a run can have no more drives.
    pub(crate) fn add_disk(&mut self, image: DiskImage, header: u32, unit: u8) -> bool {
        let drive = self.next_drive();
        if drive >= DRIVES {
            return false;
        }
        if self.drives.len() <= drive {
            self.drives.resize_with(drive + 1, || None);
        }
        self.drives[drive] = Some(image.into());
        self.disks.push(DriverDisk {
            drive,
            header,
            unit,
            loaded: false,
            checked: false,
        });
        true
    }

    /// Whether the drive of this letter is the disk of a driver.
    pub(crate) fn is_of_driver(&self, letter: u8) -> bool {
        let drive = usize::from(letter.to_ascii_uppercase().wrapping_sub(b'A'));
        self.disks.iter().any(|disk| disk.drive == drive)
    }

    /// The last driver of this name in the list of devices, which is in guest
    /// RAM. The name is as a path has it: 8 characters, and any extension.
    pub(crate) fn driver_named(bus: &mut RamBus, path: &[u8]) -> Option<u32> {
        let mut name = &path[vfs::last_part(path)..];
        let dot = name.iter().position(|byte| *byte == b'.');
        name = &name[..dot.unwrap_or(name.len())];
        while let [rest @ .., b' '] = name {
            name = rest;
        }
        if name.is_empty() || name.len() > 8 {
            return None;
        }
        let mut wanted = [b' '; 8];
        wanted[..name.len()].copy_from_slice(&vfs::fold(name));
        let mut found = None;
        let mut at = driver::DEVICES_AT;
        for _ in 0..driver::MOST_DEVICES {
            let next = bus.read_long(GuestAddr(at)).ok()?;
            if at != driver::DEVICES_AT {
                let kind = bus.read_word(GuestAddr(at.wrapping_add(4))).ok()?;
                let there = driver::name_at(bus, at)?;
                if kind & driver::CHARACTER != 0 && there == wanted {
                    found = Some(at);
                }
            }
            if next == u32::MAX || next & 1 != 0 {
                break;
            }
            at = next;
        }
        found
    }

    /// A driver takes the place of AUX or PRN.
    pub(crate) fn replace_standard(&mut self, number: usize, header: u32) {
        self.replaced[number] = Some(header);
        self.handles[number] = Some(self.standard(number));
    }

    /// One of the five handles every program starts with.
    fn standard(&self, number: usize) -> Handle {
        let mut handle = standard(number);
        if let (Some(header), Handle::Device(open)) = (self.replaced[number], &mut handle) {
            open.device = Device::Driver(header);
        }
        handle
    }

    /// The driver behind a handle, the mode it was opened with, and the number
    /// for [`Self::is_raw`].
    pub(crate) fn driver_of(&self, number: u16) -> Option<(u32, u16, usize)> {
        match self.handle(number) {
            Ok(Handle::Device(open)) => match open.device {
                Device::Driver(header) => Some((header, open.mode, open.number)),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn is_raw(&self, number: usize) -> bool {
        self.raw.get(number) == Some(&true)
    }

    pub(crate) fn set_raw(&mut self, number: usize, raw: bool) {
        if let Some(there) = self.raw.get_mut(number) {
            *there = raw;
        }
    }

    pub(crate) fn verifies(&self) -> bool {
        self.verify != 0
    }

    /// The disk of a driver that a drive number names: 0 is the current drive.
    pub(crate) fn disk_of(&self, bus: &mut RamBus, number: u8) -> Option<&DriverDisk> {
        let drive = match number.checked_sub(1) {
            None => self.current_drive(bus).ok()?,
            Some(drive) => drive,
        };
        self.disks
            .iter()
            .find(|disk| disk.drive == usize::from(drive))
    }

    /// The whole file of a driver, by its path on a drive.
    pub(crate) fn driver_file(
        &self,
        bus: &mut RamBus,
        text: &[u8],
    ) -> DosResult<(GuestPath, Name, Vec<u8>)> {
        let (folder, name) = self.place(bus, text)?;
        let mut file = self
            .drive(&folder)?
            .open(&folder, &name, false, Create::No, 0)?;
        let size = file.seek(0, 2)?;
        if size as usize > bus.ram().len() {
            return Err(crate::process::NO_MEMORY);
        }
        file.seek(0, 0)?;
        let mut bytes = vec![0; size as usize];
        let count = file.read(&mut bytes)?;
        bytes.truncate(count);
        Ok((folder, name, bytes))
    }

    /// The folder and the last part a path names. A drive has its own current
    /// folder.
    fn resolve(&self, bus: &mut RamBus, text: &[u8], wild: bool) -> DosResult<(GuestPath, Name)> {
        let (mut folder, last) = self.resolve_text(bus, text, wild)?;
        self.find_folders(&mut folder)?;
        Ok((folder, last))
    }

    /// The same with any pattern in the folder as it is written.
    fn resolve_text(
        &self,
        bus: &mut RamBus,
        text: &[u8],
        wild: bool,
    ) -> DosResult<(GuestPath, Name)> {
        let mut expanded;
        let text = {
            let explicit = vfs::drive_of(text);
            let drive = match explicit {
                Some(d) => d,
                None => self.current_drive(bus)?,
            };
            if let Some((_, target)) = self.assigns.get(&drive) {
                let tail = if explicit.is_some() { &text[2..] } else { text };
                let tail = tail
                    .strip_prefix(b"\\")
                    .or_else(|| tail.strip_prefix(b"/"))
                    .unwrap_or(tail);
                expanded = target.clone();
                if !tail.is_empty() {
                    if !expanded.ends_with(b"\\") && !expanded.ends_with(b"/") {
                        expanded.push(b'\\');
                    }
                    expanded.extend_from_slice(tail);
                }
                &expanded[..]
            } else {
                text
            }
        };
        let current = match vfs::drive_of(text) {
            Some(drive) => {
                self.drive(&GuestPath(Vec::new(), drive))?;
                self.current_of(bus, drive)?
            }
            None => {
                let current = self.current(bus)?;
                // Before the call has done anything, as above.
                if let Err(vfs::PENDING) = self.drive(&current) {
                    return Err(vfs::PENDING);
                }
                current
            }
        };
        vfs::resolve(text, &current, wild)
    }

    /// Put names in place of the patterns in a path. The first entry that one
    /// takes is the one, also `.`, and also when it is no folder.
    fn find_folders(&self, path: &mut GuestPath) -> DosResult {
        if !path.0.iter().any(|name| vfs::is_pattern(name)) {
            return Ok(());
        }
        let mut found = GuestPath(Vec::new(), path.1);
        for name in std::mem::take(&mut path.0) {
            if !vfs::is_pattern(&name) {
                found.0.push(name);
                continue;
            }
            let entry = self
                .drive(&found)?
                .entries(&found, |_| None)?
                .into_iter()
                .find(|entry| vfs::matches(&name, &entry.name))
                .filter(|entry| entry.attributes & FOLDER != 0)
                .ok_or(NO_FOLDER)?;
            match &entry.name[..] {
                b"." => {}
                b".." => {
                    found.0.pop();
                }
                _ => found.0.push(entry.name),
            }
        }
        if vfs::path_length(&found.0) > vfs::PATH_MAX {
            return Err(BAD_NAME);
        }
        *path = found;
        Ok(())
    }

    /// A path to a file or folder: the folder it is in and its name.
    pub(crate) fn place(&self, bus: &mut RamBus, text: &[u8]) -> DosResult<(GuestPath, Name)> {
        let (folder, name) = self.resolve(bus, text, false)?;
        if name.is_empty() || Self::driver_named(bus, &name).is_some() {
            return Err(BAD_NAME);
        }
        Ok((folder, name))
    }

    fn handle(&self, number: u16) -> DosResult<&Handle> {
        self.handles
            .get(usize::from(number))
            .and_then(Option::as_ref)
            .ok_or(BAD_HANDLE)
    }

    /// `None` is a device, which has no place in it and no date.
    fn file(&self, number: u16) -> DosResult<Option<Shared>> {
        match self.handle(number)? {
            Handle::File(file) => Ok(Some(file.clone())),
            Handle::Device(_) => Ok(None),
        }
    }

    /// Like [`Self::handle`], for the calls that say 4 of a number past the table.
    fn known(&self, number: u16) -> DosResult<&Handle> {
        if usize::from(number) >= HANDLES {
            return Err(TOO_MANY_FILES);
        }
        self.handle(number)
    }

    fn free_handle(&self) -> DosResult<usize> {
        (FIRST_FILE..HANDLES)
            .find(|number| self.handles[*number].is_none())
            .ok_or(TOO_MANY_FILES)
    }

    /// The lowest number from 5 that nothing open was opened by.
    fn opening_number(&self) -> usize {
        let taken: Vec<usize> = self
            .handles
            .iter()
            .flatten()
            .map(|handle| match handle {
                Handle::File(file) => file.borrow().number,
                Handle::Device(open) => open.number,
            })
            .collect();
        (FIRST_FILE..)
            .find(|number| !taken.contains(number))
            .unwrap_or(FIRST_FILE)
    }

    fn opened(&mut self, file: DriveFile, mode: u16) -> DosResult<i32> {
        let number = self.free_handle()?;
        let open = OpenFile {
            file,
            mode,
            number: self.opening_number(),
            time: None,
            written: false,
        };
        self.handles[number] = Some(Handle::File(Rc::new(RefCell::new(open))));
        self.owners[number] = self.caller;
        Ok(number as i32)
    }

    /// At the end of a program, the handles it opened are closed. Those it was
    /// given stay, unless it closed them itself.
    pub(crate) fn close_owned(&mut self, process: u32) {
        for number in FIRST_FILE..HANDLES {
            if self.owners[number] == process {
                let _ = self.close(number as u16);
            }
        }
    }

    /// The handles of a program that stays are open until somebody closes them,
    /// even after its memory has gone to another.
    pub(crate) fn leave_open(&mut self, process: u32) {
        for owner in &mut self.owners {
            if *owner == process {
                *owner = 0;
            }
        }
    }

    /// The last handle on a file closes it: its time is set then.
    fn close(&mut self, number: u16) -> DosResult<i32> {
        // Past the table Human68k answers as if it were full.
        if usize::from(number) >= HANDLES {
            return Err(TOO_MANY_FILES);
        }
        self.handle(number)?;
        let number = usize::from(number);
        let handle = self.handles[number].take();
        // The first five go back to their devices.
        if number < FIRST_FILE {
            self.handles[number] = Some(self.standard(number));
            self.lent[number] = false;
        }
        self.end_loans();
        // What was written is settled also when a copy stays open.
        if let Some(Handle::File(shared)) = handle {
            let mut open = shared.borrow_mut();
            let written = std::mem::take(&mut open.written);
            let time = written.then(|| self.now()).or(open.time.take());
            if let Some(time) = time {
                let _ = open.file.set_modified(time);
            }
        }
        Ok(0)
    }

    /// The files the guest has open that `takes` takes, each once.
    fn open_where(&self, takes: impl Fn(&DriveFile) -> bool) -> Vec<Shared> {
        let mut found: Vec<Shared> = Vec::new();
        for handle in self.handles.iter().flatten() {
            if let Handle::File(shared) = handle {
                let seen = found.iter().any(|known| Rc::ptr_eq(known, shared));
                if !seen && takes(&shared.borrow().file) {
                    found.push(shared.clone());
                }
            }
        }
        found
    }

    /// Put a file of the host's in place of the keyboard, as `<` does. It is on
    /// no drive of the guest, and `now` is its time: the one it has on the host
    /// is the host's clock.
    pub(crate) fn set_xnrsvc(&mut self, handler: XnrSvcHandler) {
        self.xnrsvc = Some(XnrSvc(handler));
        self.xnrsvc_rx.clear();
    }

    pub(crate) fn set_input(&mut self, folder: &HostFolder, name: &[u8], now: u32) -> DosResult {
        let mut file = folder.open(&GuestPath::default(), name, false, Create::No, now)?;
        file.show_modified(now);
        let open = OpenFile {
            file: DriveFile::Host(file),
            mode: 0,
            number: FIRST_FILE,
            time: None,
            written: false,
        };
        self.handles[0] = Some(Handle::File(Rc::new(RefCell::new(open))));
        Ok(())
    }

    /// Where `_GETCHAR` and the calls like it read.
    pub(crate) fn input(&self) -> Stream {
        match self.handles.first() {
            Some(Some(Handle::File(_))) => Stream::File,
            Some(Some(Handle::Device(open))) => match open.device {
                Device::Driver(header) => Stream::Driver(header),
                Device::Nothing => Stream::Nothing,
                _ => Stream::Console,
            },
            _ => Stream::Console,
        }
    }

    /// Where `_PUTCHAR`, `_PRINT` and every echo go.
    pub(crate) fn output(&self) -> Stream {
        match self.handles.get(1) {
            Some(Some(Handle::File(_))) => Stream::File,
            Some(Some(Handle::Device(open))) => match open.device {
                Device::Driver(header) => Stream::Driver(header),
                Device::Nothing | Device::Aux | Device::Printer | Device::XnrSvc => Stream::Nothing,
                Device::Keyboard | Device::Screen | Device::Console => Stream::Console,
            },
            _ => Stream::Console,
        }
    }

    /// The next byte of handle 0, which is a file, or `None` at its end.
    pub fn input_byte(&mut self) -> Option<u8> {
        let Some(Some(Handle::File(shared))) = self.handles.first() else {
            return None;
        };
        let mut byte = [0];
        let read = shared.borrow_mut().file.read(&mut byte);
        matches!(read, Ok(1)).then_some(byte[0])
    }

    /// What `_PRINT` and `_PUTCHAR` write, when handle 1 is a file.
    pub fn output_bytes(&mut self, bytes: &[u8]) {
        let Some(Some(Handle::File(shared))) = self.handles.get(1) else {
            return;
        };
        let mut open = shared.borrow_mut();
        let written = self.allowance.write(bytes.len()) && open.file.write(bytes).is_ok();
        open.written |= written;
    }

    /// The time of the machine's clock, which is the run's virtual time.
    fn now(&self) -> u32 {
        self.clock_time
    }

    /// One DOS call by its opcode, or `None` when it is no file call.
    pub fn call(&mut self, opcode: u16, bus: &mut RamBus, sp: u32, now: u32) -> Option<Answer> {
        self.clock_time = now;
        self.caller = self.memory.current(bus).unwrap_or(0);
        if let Some(answer) = self.memory_call(opcode, bus, sp) {
            return Some(match answer {
                Ok(d0) => Answer::Done(d0),
                Err(MemoryError::Code(code)) => Answer::Done(code),
                Err(MemoryError::Broken(reason)) => Answer::Stop(reason),
            });
        }
        let result = self.serve(opcode, bus, sp)?;
        Some(match result {
            Ok(answer) => answer,
            Err(code) => Answer::Done(code),
        })
    }

    /// The calls on memory blocks, or `None` for others.
    fn memory_call(&mut self, opcode: u16, bus: &mut RamBus, sp: u32) -> Option<MemoryResult> {
        if !matches!(
            opcode,
            0xFF48..=0xFF4A | 0xFF50 | 0xFF51 | 0xFF58 | 0xFF7D | 0xFF7E
        ) {
            return None;
        }
        Some(self.memory_answer(opcode, &mut Arguments { bus, at: sp }))
    }

    fn memory_answer(&mut self, opcode: u16, args: &mut Arguments) -> MemoryResult {
        let bad = |_| MemoryError::Code(BAD_ACCESS);
        let memory = &self.memory;
        match opcode {
            0xFF48 => {
                let size = args.long().map_err(bad)?;
                let owner = memory.current(args.bus)?;
                memory
                    .allocate(args.bus, size, Placement::Lowest, owner)
                    .map(|address| address as i32)
            }
            0xFF49 | 0xFF7E => {
                let address = args.long().map_err(bad)?;
                memory.free(args.bus, address)
            }
            0xFF4A => {
                let address = args.long().map_err(bad)?;
                let size = args.long().map_err(bad)?;
                memory.resize(args.bus, address, size)
            }
            0xFF50 => {
                let process = args.long().map_err(bad)?;
                let before = memory.current(args.bus)?;
                memory.set_current(args.bus, process.wrapping_sub(memory::HEADER))?;
                Ok(before.wrapping_add(memory::HEADER) as i32)
            }
            0xFF51 => Ok(memory.current(args.bus)?.wrapping_add(memory::HEADER) as i32),
            // `_MALLOC2`. `_S_MALLOC` and `_S_MFREE` are the same as the plain
            // calls until `_S_PROCESS` divides a program's memory, which is
            // not here.
            _ => {
                let mode = args.word().map_err(bad)?;
                let how = memory::placement(mode)?;
                let size = args.long().map_err(bad)?;
                let owner = if mode & 0x8000 != 0 {
                    args.long().map_err(bad)?
                } else {
                    memory.current(args.bus)?
                };
                memory
                    .allocate(args.bus, size, how, owner)
                    .map(|address| address as i32)
            }
        }
    }

    fn serve(&mut self, opcode: u16, bus: &mut RamBus, sp: u32) -> Option<DosResult<Answer>> {
        let mut args = Arguments { bus, at: sp };
        let done = |result: DosResult<i32>| result.map(Answer::Done);
        Some(match opcode {
            0xFF0D => Ok(Answer::Done(0)),
            0xFF0E => {
                let drive = args.word();
                done(drive.and_then(|drive| self.change_drive(args.bus, drive)))
            }
            0xFF0F => return self.drive_control(&mut args).transpose().map(done),
            0xFF1F => {
                self.close_owned(self.caller);
                Ok(Answer::Done(0))
            }
            // Whether the screen, the printer, AUX for reading and AUX for
            // writing are ready. No printer is there, and nothing comes from AUX.
            0xFF10 | 0xFF13 => Ok(Answer::Done(0xFF)),
            0xFF11 | 0xFF12 => Ok(Answer::Done(0)),
            0xFF17 => done(self.sectors_of(&mut args)),
            0xFF1B => return self.get_byte(&mut args).transpose().map(done),
            0xFF1C => return self.get_line(&mut args).transpose().map(done),
            0xFF1D => self.put_byte(&mut args),
            0xFF1E => self.put_text(&mut args),
            0xFF2E => args.word().map(|how| {
                self.verify = how;
                // M0 leaves the number of the call.
                Answer::Done(0x2E)
            }),
            0xFF2F => done(self.lend(&mut args)),
            0xFF34 => return self.exchange_drives(&mut args).transpose().map(done),
            0xFF54 => Ok(Answer::Done(i32::from(self.verify))),
            0xFF55 => done(self.common(&mut args)),
            0xFF5A => done(self.make_temporary(&mut args)),
            0xFF5C => done(self.lock(&mut args)),
            0xFF5F => done(self.assign(&mut args)),
            0xFF7A => done(args.word().map(|how| match how {
                0xFFFF => i32::from(self.flush),
                _ => i32::from(std::mem::replace(&mut self.flush, how)),
            })),
            // `_OS_PATCH` (`$FF7B` / `$FFAB`): modes 1..=4 swap and return the
            // previous patch address; other modes return `BAD_PARAMETER` (-14).
            0xFF7B => done((|| {
                let mode = args.word()?;
                let adr = args.long()?;
                if !(1..=4).contains(&mode) {
                    return Err(crate::vfs::BAD_PARAMETER);
                }
                let slot = &mut self.os_patches[usize::from(mode - 1)];
                let prev = *slot;
                *slot = adr;
                Ok(prev as i32)
            })()),
            // `_GET_PR`: no program was started as a task of its own.
            0xFFFA => Err(-1),
            0xFF25 => done(self.vector(&mut args, true)),
            0xFF33 => done(self.break_check(&mut args)),
            0xFF35 => done(self.vector(&mut args, false)),
            0xFFF7 => done(probe(&mut args)),
            // `_CHANGE_PR`: there is no other task to go to.
            0xFFFF => Err(-1),
            0xFF19 => done(self.current_drive(args.bus).map(i32::from)),
            0xFF29 => done(self.name_parts(&mut args)),
            0xFF32 => done(self.drive_parameters(&mut args)),
            0xFFF3 | 0xFFF4 => {
                return self
                    .disk_sectors(&mut args, opcode == 0xFFF4)
                    .transpose()
                    .map(done)
            }
            0xFF36 => done(self.free_space(&mut args)),
            0xFF37 => done(self.name_check(&mut args)),
            0xFF52 => done(self.set_variable(&mut args)),
            0xFF53 => done(self.variable(&mut args)),
            0xFF39 => done(self.make_folder(&mut args)),
            0xFF3A => done(self.remove_folder(&mut args)),
            0xFF3B => done(self.change_folder(&mut args)),
            0xFF3C => done(self.create(&mut args, Create::Always)),
            0xFF5B => done(self.create(&mut args, Create::New)),
            0xFF3D => done(self.open(&mut args)),
            0xFF3E => done(args.word().and_then(|number| self.close(number))),
            // What is typed is read elsewhere. Nothing comes from AUX.
            0xFF3F if self.reads_nowhere(&mut args) => return None,
            0xFF3F => done(self.read(&mut args)),
            0xFF40 => self.write(&mut args),
            0xFF41 => done(self.delete(&mut args)),
            0xFF42 => done(self.seek(&mut args)),
            0xFF43 => done(self.attributes(&mut args)),
            0xFF44 => done(self.device(&mut args)),
            0xFF45 => done(self.duplicate(&mut args)),
            0xFF46 => done(self.duplicate_to(&mut args)),
            0xFF47 => done(self.folder_name(&mut args)),
            0xFF4E => done(self.first(&mut args)),
            0xFF4F => done(self.next(&mut args)),
            0xFF56 => done(self.rename(&mut args)),
            0xFF57 => done(self.file_date(&mut args)),
            0xFF7C => done(self.control_block(&mut args)),
            _ => return None,
        })
    }

    /// `_INTVCS` and `_INTVCG`: vectors of the CPU, of IOCS from `$100` and of
    /// DOS from `$FF00`. Of these, `$FFF0` to `$FFF2` are of the running process,
    /// and its PSP has them too.
    fn vector(&self, args: &mut Arguments, set: bool) -> DosResult<i32> {
        let number = args.word()?;
        let at = match number {
            ..=0x1FF => u32::from(number) * 4,
            0xFF00.. => self.vectors.offset + u32::from(number & 0xFF) * 4,
            _ => return Err(BAD_ARGUMENT),
        };
        let before = reached(args.bus.read_long(GuestAddr(at)))?;
        if set {
            let handler = args.long()?;
            reached(args.bus.write_long(GuestAddr(at), handler))?;
            if let 0xFFF0..=0xFFF2 = number {
                let current = self.memory.current(args.bus).map_err(|_| BAD_ACCESS)?;
                // One set for CTRL+C is for the errors too, until those get
                // their own.
                let last = if number == 0xFFF1 { 0xFFF2 } else { number };
                for number in number..=last {
                    let at = self.vectors.offset + u32::from(number & 0xFF) * 4;
                    reached(args.bus.write_long(GuestAddr(at), handler))?;
                    let field = self.fields.ends()[usize::from(number - 0xFFF0)];
                    write_u32(args.bus, GuestAddr(current), field, handler)
                        .map_err(|_| BAD_ACCESS)?;
                }
            }
        }
        Ok(before as i32)
    }

    /// Whether the calls of the console look for CTRL+C and CTRL+S.
    pub(crate) fn looks_for_breaks(&self, bus: &mut RamBus) -> bool {
        bus.read_byte(GuestAddr(self.break_check.offset)) != Ok(2)
    }

    /// `_BREAKCK`: when to look for BREAK, 2 for never. M0 shows no difference
    /// between 0 and 1 in the calls that were measured.
    fn break_check(&self, args: &mut Arguments) -> DosResult<i32> {
        let how = args.word()?;
        let at = GuestAddr(self.break_check.offset);
        match how {
            0..=2 => reached(args.bus.write_byte(at, how as u8))?,
            0xFFFF => {}
            _ => return Err(BAD_ARGUMENT),
        }
        reached(args.bus.read_byte(at)).map(i32::from)
    }

    fn make_folder(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let text = args.text()?;
        let (folder, name) = self.place(args.bus, &text)?;
        // The new folder must be one a `_CHDIR` can reach.
        if vfs::path_length(&[folder.0.clone(), vec![name.clone()]].concat()) > vfs::PATH_MAX {
            return Err(BAD_NAME);
        }
        if !self.allowance.create() {
            return Err(vfs::DISK_FULL);
        }
        self.drive(&folder)?
            .make_folder(&folder, &name, self.now())?;
        Ok(0)
    }

    fn remove_folder(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let text = args.text()?;
        let (folder, name) = self.place(args.bus, &text)?;
        let inner = folder.join(&name);
        if self.current_of(args.bus, inner.1)?.is(&inner) {
            return Err(vfs::IS_CURRENT);
        }
        if let Err(code) = self.not_system(&folder, &name) {
            // What is in it is the first thing M0 says. `.` and `..` are 2.
            let full = self.drive(&inner)?.entries(&inner, |_| None)?.len() > 2;
            return Err(if full { vfs::NOT_EMPTY } else { code });
        }
        self.drive(&folder)?.remove_folder(&folder, &name)?;
        let gone = full(&folder, &name);
        self.bits.retain(|key, _| !is_at_or_below(key, &gone));
        self.forget_entry(&folder, &name);
        Ok(0)
    }

    fn change_folder(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let text = args.text()?;
        self.change_to(args.bus, &text)
    }

    pub(crate) fn change_to(&mut self, bus: &mut RamBus, text: &[u8]) -> DosResult<i32> {
        let (mut folder, last) = self.resolve(bus, text, false)?;
        if !last.is_empty() {
            folder.0.push(last);
        }
        if vfs::path_length(&folder.0) > vfs::PATH_MAX {
            return Err(BAD_NAME);
        }
        if !self.drive(&folder)?.exists_folder(&folder) {
            return Err(NO_FOLDER);
        }
        self.set_current(bus, &folder)?;
        Ok(0)
    }

    fn create(&mut self, args: &mut Arguments, create: Create) -> DosResult<i32> {
        let text = args.text()?;
        let attributes = args.word()? as u8;
        let (folder, name) = self.place(args.bus, &text)?;
        let names_disk = attributes & VOLUME != 0 && self.drive(&folder)?.image().is_some();
        if attributes & FOLDER != 0 || attributes & VOLUME != 0 && !names_disk {
            return Err(BAD_ACCESS);
        }
        // With no handle free, nothing is made or emptied.
        self.free_handle()?;
        self.not_system(&folder, &name)?;
        if !self.allowance.create() {
            return Err(vfs::DISK_FULL);
        }
        let file = {
            let (drive, now) = (self.drive(&folder)?, self.now());
            match drive.image().filter(|_| names_disk) {
                Some(image) => {
                    DriveFile::Image(image.make_volume(&folder, &name, attributes, now)?)
                }
                None => drive.open(&folder, &name, true, create, now)?,
            }
        };
        let kept = if attributes == 0 { ARCHIVE } else { attributes };
        self.bits.insert(full(&folder, &name), kept);
        let number = self.opened(file, 2)?;
        let on_disk = self.drive(&folder)?.image().is_some();
        if on_disk || attributes & READ_ONLY_FILE != 0 {
            if let Err(code) = self.drive(&folder)?.set_attributes(&folder, &name, kept) {
                self.close(number as u16)?;
                return Err(code);
            }
        }
        Ok(number)
    }

    fn open(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let text = args.text()?;
        let mode = args.word()?;
        // M0 takes the sharing in the high bits only with SHARE in CONFIG.SYS.
        if mode > 2 {
            return Err(BAD_ACCESS);
        }
        let driver = Self::driver_named(args.bus, &text).map(Device::Driver);
        let xnrsvc = (self.xnrsvc.is_some() && is_xnrsvc_name(&text)).then_some(Device::XnrSvc);
        if let Some(device) = driver.or(xnrsvc).map(Some).or_else(|| vfs::device(&text)) {
            let device = device.ok_or(NO_FILE)?;
            // The folder need not be there, but the drive has to.
            if let [letter, b':', ..] = text[..] {
                self.resolve(args.bus, &[letter, b':', b'X'], false)?;
            }
            let at = self.free_handle()?;
            let number = self.opening_number();
            self.handles[at] = Some(Handle::Device(Open {
                device,
                mode,
                number,
            }));
            self.set_raw(number, false);
            self.owners[at] = self.caller;
            return Ok(at as i32);
        }
        let (folder, name) = self.place(args.bus, &text)?;
        self.free_handle()?;
        let write = mode != 0;
        if write {
            self.not_system(&folder, &name)?;
        }
        let file = self
            .drive(&folder)?
            .open(&folder, &name, write, Create::No, self.now())?;
        self.opened(file, mode)
    }

    /// Whether a `_READ` is of a device that would wait for what M3 has not.
    fn reads_nowhere(&self, args: &mut Arguments) -> bool {
        let before = args.at;
        let number = args.word();
        args.at = before;
        let handle = number.and_then(|number| self.handle(number));
        matches!(
            handle,
            Ok(Handle::Device(open))
                if open.mode != 1 && !matches!(open.device, Device::Nothing | Device::XnrSvc)
        )
    }

    fn read(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let number = args.word()?;
        let at = args.long()?;
        let length = args.long()?;
        let shared = match self.handle(number)? {
            Handle::File(shared) => shared.clone(),
            Handle::Device(open) if open.device == Device::Nothing => return Ok(0),
            Handle::Device(open) if open.device == Device::XnrSvc => {
                let count = (length as usize).min(self.xnrsvc_rx.len());
                for offset in 0..count {
                    let byte = self.xnrsvc_rx.pop_front().unwrap_or(0);
                    reached(
                        args.bus
                            .write_byte(GuestAddr(at.wrapping_add(offset as u32)), byte),
                    )?;
                }
                return Ok(count as i32);
            }
            Handle::Device(_) => return Err(BAD_ACCESS),
        };
        let mut open = shared.borrow_mut();
        let length = length.min(0x00FF_FFFF) as usize;
        let mut buffer = vec![0; length];
        let count = open.file.read(&mut buffer)?;
        for (offset, byte) in (0..).zip(&buffer[..count]) {
            reached(
                args.bus
                    .write_byte(GuestAddr(at.wrapping_add(offset)), *byte),
            )?;
        }
        Ok(count as i32)
    }

    fn write(&mut self, args: &mut Arguments) -> DosResult<Answer> {
        let number = args.word()?;
        self.known(number)?;
        let at = args.long()?;
        let length = args.long()?.min(0x00FF_FFFF);
        let mut data = Vec::with_capacity(length as usize);
        for offset in 0..length {
            data.push(reached(
                args.bus.read_byte(GuestAddr(at.wrapping_add(offset))),
            )?);
        }
        // Writing nothing ends the file where it stands, as M0 does.
        if data.is_empty() {
            if let Handle::File(shared) = self.handle(number)? {
                let mut open = shared.borrow_mut();
                if open.mode == 0 {
                    return Err(BAD_ACCESS);
                }
                open.file.truncate_here()?;
                open.written = true;
                return Ok(Answer::Done(0));
            }
        }
        self.write_to(number, data)
    }

    fn write_to(&mut self, number: u16, data: Vec<u8>) -> DosResult<Answer> {
        let length = data.len() as i32;
        match self.handle(number)?.clone() {
            Handle::Device(open) if open.mode == 0 => Err(BAD_ACCESS),
            Handle::Device(open) => Ok(match open.device {
                Device::Screen | Device::Console => Answer::Console(data, length),
                Device::XnrSvc => {
                    if let Some(svc) = self.xnrsvc.as_mut() {
                        let reply = (svc.0)(&data);
                        self.xnrsvc_rx.extend(reply);
                    }
                    Answer::Done(length)
                }
                _ => Answer::Done(length),
            }),
            Handle::File(shared) => {
                let mut open = shared.borrow_mut();
                if open.mode == 0 {
                    return Err(BAD_ACCESS);
                }
                if data.is_empty() {
                    return Ok(Answer::Done(0));
                }
                if !self.allowance.write(data.len()) {
                    return Err(vfs::DISK_FULL);
                }
                let count = open.file.write(&data)?;
                open.written = true;
                Ok(Answer::Done(count as i32))
            }
        }
    }

    fn delete(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let text = args.text()?;
        let (folder, name) = self.place(args.bus, &text)?;
        self.not_system(&folder, &name)?;
        // Human68k lets a program delete a file it has open, and go on using
        // it. Its handles let the name go, and have none after.
        let drive = self.drive(&folder)?;
        let identity = drive.identity_at(&folder, &name).ok();
        let open = self.open_where(|file| identity.is_some() && file.identity() == identity);
        for shared in &open {
            shared.borrow_mut().file.unpin();
        }
        let deleted = drive.delete(&folder, &name);
        for shared in &open {
            let file = &mut shared.borrow_mut().file;
            match deleted {
                Ok(()) => file.forget_name(),
                Err(_) => file.settle(drive, folder.clone(), name.clone(), None),
            }
        }
        deleted?;
        self.bits.remove(&full(&folder, &name));
        self.forget_entry(&folder, &name);
        Ok(0)
    }

    /// A system file or folder is kept from change as a read-only file is. So
    /// is a read-only folder, a bit the host does not keep for folders.
    fn not_system(&self, folder: &GuestPath, name: &[u8]) -> DosResult {
        let key = full(folder, name);
        let drive = self.drive(folder)?;
        let bits = self.bits.get(&key).copied();
        if bits.is_none() && drive.image().is_none() {
            return Ok(());
        }
        let (bits, kept) = match drive.stat(folder, name, bits) {
            Ok(entry) if entry.attributes & FOLDER != 0 => {
                (entry.attributes, SYSTEM | READ_ONLY_FILE)
            }
            Ok(entry) => (entry.attributes, SYSTEM),
            Err(_) => (0, 0),
        };
        if bits & kept != 0 {
            return Err(vfs::READ_ONLY);
        }
        Ok(())
    }

    fn seek(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let number = args.word()?;
        let offset = args.long()? as i32;
        let from = args.word()?;
        let Some(shared) = self.file(number)? else {
            return Ok(0);
        };
        let mut open = shared.borrow_mut();
        open.file.seek(offset, from).map(|place| place as i32)
    }

    /// `_CHMOD`: `$FFFF` asks. The host keeps read-only; the rest is kept here.
    fn attributes(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let text = args.text()?;
        let wanted = args.word()?;
        let (folder, name) = self.place(args.bus, &text)?;
        let key = full(&folder, &name);
        let bits = self.bits.get(&key).copied();
        let entry = self.drive(&folder)?.stat(&folder, &name, bits)?;
        if wanted == 0xFFFF {
            return Ok(i32::from(entry.attributes));
        }
        let wanted = wanted as u8;
        // An image takes all, and a file can become a folder.
        let on_disk = self.drive(&folder)?.image().is_some();
        if !on_disk
            && (wanted & VOLUME != 0 || (wanted & FOLDER != 0) != (entry.attributes & FOLDER != 0))
        {
            return Err(BAD_ACCESS);
        }
        self.drive(&folder)?
            .set_attributes(&folder, &name, wanted)?;
        self.bits.insert(key, wanted);
        Ok(0)
    }

    /// `_IOCTRL`. Mode 0 says what a handle is.
    /// The values are what M0 gives with no driver for AUX and PRN but its own.
    fn device(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let mode = args.word()?;
        let number = args.word()?;
        let handle = self.handle(number)?;
        match (mode, handle) {
            (0, _) => {}
            // Control data of a file: there is none, and nobody says so.
            (2 | 3, Handle::File(_)) => return Ok(0),
            (6 | 7, Handle::Device(open)) if open.device == Device::Printer => return Ok(0),
            (6 | 7, _) => return Err(NOT_READY),
            (8, _) => return Err(BAD_ARGUMENT),
            _ => return Err(NOT_DEVICE),
        }
        match handle {
            Handle::Device(open) => Ok(match open.device {
                Device::Keyboard => 0x80C1,
                Device::Screen => 0x80C2,
                Device::Aux | Device::Printer | Device::Driver(_) | Device::XnrSvc => 0x80C0,
                Device::Nothing => 0x80E4,
                Device::Console => 0x80C3,
            }),
            // Its drive, with a bit for what is not settled yet.
            Handle::File(shared) => {
                let open = shared.borrow();
                let settled = if open.written { 0x4040 } else { 0x4000 };
                Ok(settled | i32::from(open.file.drive()))
            }
        }
    }

    /// `_GET_FCB_ADR`: what the OS keeps of an open file, written anew at each
    /// call. Handles on the same file have the same place. The host has its own
    /// books, so what the guest changes there does nothing.
    fn control_block(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let number = args.word()?;
        let handle = self.known(number)?.clone();
        let mine = Self::number_of(&handle);
        let users = self.handles.iter().flatten();
        let users = users.filter(|other| Self::number_of(other) == mine).count();
        let mut block = [0; BLOCK_SIZE];
        block[0] = users as u8;
        block[0x24..0x2C].fill(b' ');
        let drivers_name;
        match &handle {
            Handle::Device(open) => {
                let (kind, name): (u8, &[u8]) = match open.device {
                    Device::Keyboard => (0xC1, b"CON"),
                    Device::Screen => (0xC2, b"CON"),
                    Device::Console => (0xC3, b"CON"),
                    Device::Aux => (0xC0, b"AUX"),
                    Device::Printer => (0xC0, b"PRN"),
                    Device::Nothing => (0xE4, b"NUL"),
                    Device::XnrSvc => (0xC0, b"XNRSVC"),
                    Device::Driver(header) => {
                        drivers_name = driver::name_at(args.bus, header).unwrap_or([b' '; 8]);
                        (0xC0, &drivers_name)
                    }
                };
                block[1] = kind;
                // The error output is open for both ways there.
                block[0xE] = if open.number == 2 { 2 } else { open.mode as u8 };
                block[0x24..0x24 + name.len()].copy_from_slice(name);
            }
            Handle::File(shared) => {
                let mut open = shared.borrow_mut();
                let time = match open.time {
                    Some(time) => time,
                    None => open.file.modified()?,
                };
                let place = open.file.seek(0, 1)?;
                let length = open.file.seek(0, 2)?;
                open.file.seek(place as i32, 0)?;
                block[1] = open.file.drive() | if open.written { 0x40 } else { 0 };
                block[6..10].copy_from_slice(&place.to_be_bytes());
                block[0xE] = open.mode as u8;
                if let Some((_, name)) = open.file.place() {
                    block[0x2C..0x2F].fill(b' ');
                    // No second byte of a character is a dot.
                    let dot = name.iter().rposition(|byte| *byte == b'.');
                    let (stem, kind) = name.split_at(dot.unwrap_or(name.len()));
                    let (first, more) = stem.split_at(stem.len().min(8));
                    for (at, text) in [
                        (0x24, first),
                        (0x2C, kind.get(1..).unwrap_or(&[])),
                        (0x30, more),
                    ] {
                        // The names of a host folder may have other lengths.
                        let room = if at == 0x2C { 3 } else { 10 };
                        let text = &text[..text.len().min(room)];
                        block[at..at + text.len()].copy_from_slice(text);
                    }
                }
                block[0x2F] = 0x20;
                block[0x3A..0x3C].copy_from_slice(&(time as u16).to_be_bytes());
                block[0x3C..0x3E].copy_from_slice(&((time >> 16) as u16).to_be_bytes());
                block[0x40..0x44].copy_from_slice(&length.to_be_bytes());
            }
        }
        let at = BLOCKS_AT + mine as u32 * BLOCK_SIZE as u32;
        for (at, byte) in (at..).zip(block) {
            reached(args.bus.write_byte(GuestAddr(at), byte))?;
        }
        Ok(at as i32)
    }

    fn duplicate(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let number = args.word()?;
        let handle = self.handle(number)?.clone();
        let new = self.free_handle()?;
        self.handles[new] = Some(handle);
        self.owners[new] = self.caller;
        Ok(new as i32)
    }

    fn duplicate_to(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let number = args.word()?;
        let new = usize::from(args.word()?);
        let handle = self.handle(number)?.clone();
        if new >= HANDLES {
            return Err(BAD_HANDLE);
        }
        if self.handles[new].is_some() {
            self.close(new as u16)?;
        }
        self.handles[new] = Some(handle);
        self.owners[new] = self.caller;
        if let Some(lent) = self.lent.get_mut(new) {
            *lent = false;
        }
        // The number the copy was first opened by.
        Ok(match &self.handles[new] {
            Some(Handle::File(shared)) => shared.borrow().number as i32,
            Some(Handle::Device(open)) => open.number as i32,
            None => i32::from(number),
        })
    }

    /// The number a handle was first opened by.
    fn number_of(handle: &Handle) -> usize {
        match handle {
            Handle::File(shared) => shared.borrow().number,
            Handle::Device(open) => open.number,
        }
    }

    /// What `_DUP0` gave is gone when nobody else has it open.
    fn end_loans(&mut self) {
        for number in 0..FIRST_FILE {
            let Some(Handle::File(lent)) = &self.handles[number] else {
                continue;
            };
            let kept = self.handles.iter().enumerate().any(|(other, handle)| {
                let owns = self.lent.get(other) != Some(&true);
                owns && matches!(handle, Some(Handle::File(file)) if Rc::ptr_eq(file, lent))
            });
            if self.lent[number] && !kept {
                self.handles[number] = None;
            }
        }
    }

    /// `_DUP0`: one of the first five handles becomes what was opened by a
    /// number, which need not be there. Gives the number it had.
    fn lend(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let number = usize::from(args.word()?);
        let to = usize::from(args.word()?);
        if to >= FIRST_FILE {
            return Err(TOO_MANY_FILES);
        }
        let handle = self
            .handles
            .iter()
            .flatten()
            .find(|handle| Self::number_of(handle) == number)
            .cloned()
            .or_else(|| (number < FIRST_FILE).then(|| self.standard(number)));
        let lost = std::mem::replace(&mut self.numbers[to], number);
        let before = self.handles[to].as_ref().map_or(lost, Self::number_of);
        self.lent[to] = matches!(handle, Some(Handle::File(_)));
        self.handles[to] = handle;
        Ok(before as i32)
    }

    /// `_LOCK`, as without SHARE in CONFIG.SYS.
    fn lock(&self, args: &mut Arguments) -> DosResult<i32> {
        let _how = args.word()?;
        self.known(args.word()?)?;
        Err(BAD_ARGUMENT)
    }

    /// `_COMMON`, as with no room for it in CONFIG.SYS: nothing is ever there.
    fn common(&self, args: &mut Arguments) -> DosResult<i32> {
        let how = args.word()?;
        let _name = args.long()?;
        match how {
            2 if args.long()? == 0 => Err(-8),
            2 | 6.. => Err(BAD_ARGUMENT),
            _ => Err(-1),
        }
    }

    /// `_MAKETMP`: a new file whose number takes the place of the `?`. The name
    /// is changed where it stands.
    fn make_temporary(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let at = args.at;
        let mut text = args.text()?;
        let buffer = reached(args.bus.read_long(GuestAddr(at)))?;
        // The name in the buffer is lost with the first digit in it. When the
        // disk is one to ask a driver about, this call comes again.
        if let Err(vfs::PENDING) = self.place(args.bus, &text) {
            return Err(vfs::PENDING);
        }
        // A `?` in the folder is a pattern and stays.
        let name = vfs::last_part(&text);
        let digits: Vec<usize> = (name..text.len()).filter(|at| text[*at] == b'?').collect();
        for digit in digits {
            text[digit] = b'0';
        }
        // All digits of the name are one number, wherever they come from.
        let digits: Vec<usize> = (name..text.len())
            .filter(|at| text[*at].is_ascii_digit())
            .collect();
        if text.is_empty() || text.contains(&b'*') {
            put(args.bus, buffer, &text)?;
            return Err(BAD_NAME);
        }
        loop {
            put(args.bus, buffer, &text)?;
            let taken = {
                let (folder, name) = self.place(args.bus, &text)?;
                let bits = self.bits.get(&full(&folder, &name)).copied();
                self.drive(&folder)?.stat(&folder, &name, bits).is_ok()
            };
            if !taken {
                args.at = at;
                return self.create(args, Create::New);
            }
            // The next number, from the last digit on.
            let mut carried = true;
            for digit in digits.iter().rev() {
                carried = text[*digit] == b'9';
                text[*digit] = if carried { b'0' } else { text[*digit] + 1 };
                if !carried {
                    break;
                }
            }
            // All of them can be there, and there can be very many.
            if carried || self.control.ended().is_some() {
                put(args.bus, buffer, &text)?;
                return Err(vfs::FILE_EXISTS);
            }
        }
    }

    /// `_FATCHK`: the drive of a file, and its runs of sectors with a 0 after
    /// them. With the top bit of the buffer the numbers are long ones, and the
    /// room is given. A folder of the host has no sectors: each of its files
    /// gets a number of its own, since programs ask this to tell files apart.
    fn sectors_of(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let text = args.text()?;
        let buffer = args.long()?;
        let long = buffer & 0x8000_0000 != 0;
        let buffer = buffer & 0x7FFF_FFFF;
        let (folder, name) = self.place(args.bus, &text)?;
        if vfs::is_pattern(&name) || vfs::names_device(&name) {
            return Err(BAD_NAME);
        }
        self.drive(&folder)?;
        let room = if long {
            u32::from(args.word()?)
        } else {
            u32::MAX
        };
        if room < 2 {
            return Err(BAD_ARGUMENT);
        }
        let number = u16::from(folder.1) + 1;
        put(args.bus, buffer, &number.to_be_bytes())?;
        let drive = self.drive(&folder)?;
        let mut runs = match drive.image() {
            Some(image) => image.runs(&folder, &name)?,
            None => {
                let bits = self.bits.get(&full(&folder, &name)).copied();
                drive.stat(&folder, &name, bits)?;
                let identity = drive.identity_at(&folder, &name)?;
                let next = 11 + self.places.len() as u32;
                vec![(*self.places.entry(identity).or_insert(next), 1)]
            }
        };
        runs.push((0, 0));
        let mut at = 2;
        for (first, count) in runs {
            // Each number is written before it is seen that it had no room.
            for value in [first, count] {
                let bytes = value.to_be_bytes();
                let bytes = if long { &bytes[..] } else { &bytes[2..] };
                put(args.bus, buffer.wrapping_add(at), bytes)?;
                at += bytes.len() as u32;
                if at > room {
                    return Err(BAD_ARGUMENT);
                }
                if first == 0 {
                    break;
                }
            }
        }
        Ok(at as i32)
    }

    /// `_DRVXCHG`: exchange two existing drives and their current folders.
    fn exchange_drives(&mut self, args: &mut Arguments) -> DosResult<Option<i32>> {
        let mut drives = [0; 2];
        for drive in &mut drives {
            let number = args.word()?;
            *drive = match number.checked_sub(1) {
                None => self.current_drive(args.bus)?,
                Some(index) => u8::try_from(index).map_err(|_| vfs::BAD_DRIVE)?,
            };
            self.drive(&GuestPath(Vec::new(), *drive))?;
        }
        let (a, b) = (drives[0], drives[1]);
        if a != b {
            let folder_a = self.current_of(args.bus, a)?;
            let folder_b = self.current_of(args.bus, b)?;
            self.drives.swap(usize::from(a), usize::from(b));
            self.set_current(args.bus, &GuestPath(folder_b.0, a))?;
            self.set_current(args.bus, &GuestPath(folder_a.0, b))?;
        }
        Ok(Some(0))
    }

    /// `_ASSIGN` (`$FF5F` / `$FF8F`): query (mode 0), set (mode 1), or clear (mode 4)
    /// virtual drive assignments.
    fn assign(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let mode = args.word()?;
        let name = args.text()?;
        let parse_drive = |text: &[u8]| -> DosResult<u8> {
            let &[letter, b':'] = text else {
                return Err(vfs::BAD_PARAMETER);
            };
            if !letter.is_ascii_alphabetic() {
                return Err(vfs::BAD_PARAMETER);
            }
            Ok(letter.to_ascii_uppercase() - b'A')
        };
        match mode {
            0 => {
                let buf = args.long()?;
                let drive = parse_drive(&name)?;
                let (text, kind) = if let Some((assign_mode, target)) = self.assigns.get(&drive) {
                    (target.clone(), i32::from(*assign_mode))
                } else {
                    let exists = self
                        .drives
                        .get(usize::from(drive))
                        .is_some_and(Option::is_some);
                    (
                        vec![b'A' + drive, b':', b'\\'],
                        if exists { 0x40 } else { 0x00 },
                    )
                };
                for (index, byte) in text.iter().copied().chain([0]).enumerate() {
                    reached(
                        args.bus
                            .write_byte(GuestAddr(buf.wrapping_add(index as u32)), byte),
                    )?;
                }
                Ok(kind)
            }
            1 => {
                let mut target = args.text()?;
                let assign_mode = args.word()?;
                let drive = parse_drive(&name)?;
                if target.len() < 2 || target[1] != b':' || !target[0].is_ascii_alphabetic() {
                    return Err(vfs::BAD_PARAMETER);
                }
                target[0] = target[0].to_ascii_uppercase();
                self.assigns.insert(drive, (assign_mode as u8, target));
                Ok(0)
            }
            4 => {
                let drive = parse_drive(&name)?;
                self.assigns.remove(&drive);
                Ok(0)
            }
            _ => Err(vfs::BAD_PARAMETER),
        }
    }

    /// IOCS `$F5` (`_SCSIDRV`): handle core SCSI-2 block commands against the
    /// first mounted SCSI disk image (exposed at SCSI ID 0).
    pub(crate) fn scsi_call(&mut self, bus: &mut RamBus, regs: [u32; 6]) -> Option<u32> {
        let [d1, d2, d3, d4, d5, a1] = regs;
        let func = (d1 & 0xFF) as u8;
        if func == 0x00 {
            return Some(0);
        }
        let id = d4 & 7;
        let scsi = if id == 0 {
            self.drives
                .iter()
                .flatten()
                .find_map(|drive| drive.image().filter(|img| img.scsi()))
        } else {
            None
        };
        let Some(disk) = scsi else {
            return matches!(
                func,
                0x20 | 0x21 | 0x22 | 0x24 | 0x25 | 0x26 | 0x27 | 0x2B | 0x2C
            )
            .then_some(u32::MAX);
        };
        let sector_size = match d5 & 3 {
            0 => 256u64,
            1 => 512u64,
            _ => 1024u64,
        };
        match func {
            // S_INQUIRY
            0x20 => {
                let mut data = [0u8; 36];
                data[2] = 0x02; // SCSI-2
                data[3] = 0x02;
                data[4] = 31; // additional length
                data[8..36].copy_from_slice(b"XNR     SCSI HARD DISK  1.00");
                let count = usize::try_from(d3 & 0xFF).unwrap_or(0).min(data.len());
                for (i, &byte) in data[..count].iter().enumerate() {
                    bus.write_byte(GuestAddr(a1.wrapping_add(i as u32)), byte)
                        .ok()?;
                }
                Some(0)
            }
            // S_READ (6-byte CDB) / S_READEXT (10-byte CDB)
            0x21 | 0x26 => {
                let lba = if func == 0x21 {
                    u64::from(d2 & 0x001F_FFFF)
                } else {
                    u64::from(d2)
                };
                let blocks = if func == 0x21 {
                    u64::from(d3 & 0xFF)
                } else {
                    u64::from(d3 & 0xFFFF)
                };
                let total = blocks.checked_mul(sector_size)?;
                if total > 4 << 20 {
                    return Some(u32::MAX);
                }
                let Some(offset) = lba.checked_mul(sector_size) else {
                    return Some(u32::MAX);
                };
                let mut buf = vec![0u8; total as usize];
                if disk.raw_scsi_read(offset, &mut buf).is_err() {
                    return Some(u32::MAX);
                }
                for (i, &byte) in buf.iter().enumerate() {
                    bus.write_byte(GuestAddr(a1.wrapping_add(i as u32)), byte)
                        .ok()?;
                }
                Some(0)
            }
            // S_WRITE (6-byte CDB) / S_WRITEEXT (10-byte CDB)
            0x22 | 0x27 => {
                let lba = if func == 0x22 {
                    u64::from(d2 & 0x001F_FFFF)
                } else {
                    u64::from(d2)
                };
                let blocks = if func == 0x22 {
                    u64::from(d3 & 0xFF)
                } else {
                    u64::from(d3 & 0xFFFF)
                };
                let total = blocks.checked_mul(sector_size)?;
                if total > 4 << 20 {
                    return Some(u32::MAX);
                }
                let Some(offset) = lba.checked_mul(sector_size) else {
                    return Some(u32::MAX);
                };
                let mut buf = vec![0u8; total as usize];
                for (i, slot) in buf.iter_mut().enumerate() {
                    *slot = bus.read_byte(GuestAddr(a1.wrapping_add(i as u32))).ok()?;
                }
                if disk.raw_scsi_write(offset, &buf).is_err() {
                    return Some(u32::MAX);
                }
                Some(0)
            }
            // S_TESTUNIT / S_REZEROUNIT
            0x24 | 0x2B => Some(0),
            // S_READCAP
            0x25 => {
                let len = disk.raw_scsi_len().unwrap_or(0);
                let last_lba = (len / 1024).saturating_sub(1) as u32;
                let mut cap = [0u8; 8];
                cap[0..4].copy_from_slice(&last_lba.to_be_bytes());
                cap[4..8].copy_from_slice(&1024u32.to_be_bytes());
                for (i, &byte) in cap.iter().enumerate() {
                    bus.write_byte(GuestAddr(a1.wrapping_add(i as u32)), byte)
                        .ok()?;
                }
                Some(0)
            }
            // S_REQUEST (Request Sense)
            0x2C => {
                let count = usize::try_from(d3 & 0xFF).unwrap_or(0).min(18);
                for i in 0..count {
                    bus.write_byte(GuestAddr(a1.wrapping_add(i as u32)), 0)
                        .ok()?;
                }
                Some(0)
            }
            _ => None,
        }
    }

    /// Whether what is read from a handle is typed at the keyboard.
    pub(crate) fn is_typed(&self, number: u16) -> bool {
        let Ok(Handle::Device(open)) = self.handle(number) else {
            return false;
        };
        matches!(open.device, Device::Keyboard | Device::Console) && open.mode != 1
    }

    /// The next byte of a file, or `None` at its end and on NUL.
    fn byte_of(&self, number: u16) -> Option<DosResult<Option<u8>>> {
        Some(match self.known(number) {
            Err(code) => Err(code),
            Ok(Handle::File(shared)) => {
                let mut byte = [0];
                let read = shared.borrow_mut().file.read(&mut byte);
                read.map(|count| (count == 1).then_some(byte[0]))
            }
            Ok(Handle::Device(open)) if open.device == Device::Nothing => Ok(None),
            Ok(Handle::Device(open)) if open.mode == 1 => Err(BAD_ACCESS),
            // Nothing ever comes from AUX.
            Ok(Handle::Device(_)) => return None,
        })
    }

    /// `_FGETC` of what is not the keyboard.
    fn get_byte(&self, args: &mut Arguments) -> DosResult<Option<i32>> {
        let number = args.word()?;
        let byte = self.byte_of(number).transpose()?;
        Ok(byte.map(|byte| byte.map_or(-1, i32::from)))
    }

    /// `_FGETS` of what is not the keyboard: up to LF or `$1A`, or as much as
    /// has room. CR is passed over.
    fn get_line(&self, args: &mut Arguments) -> DosResult<Option<i32>> {
        let buffer = args.long()?;
        let number = args.word()?;
        self.known(number)?;
        let room = usize::from(reached(args.bus.read_byte(GuestAddr(buffer)))?);
        let mut line = Vec::new();
        let mut ended = false;
        while line.len() < room {
            // A file can have any number of CR.
            if self.control.ended().is_some() {
                break;
            }
            let Some(byte) = self.byte_of(number).transpose()? else {
                return Ok(None);
            };
            match byte {
                None => {
                    ended = line.is_empty();
                    break;
                }
                Some(b'\n') => break,
                Some(b'\r') => {}
                Some(byte) => {
                    line.push(byte);
                    if byte == 0x1A {
                        break;
                    }
                }
            }
        }
        let count = if ended { -1 } else { line.len() as i32 };
        line.insert(0, count as u8);
        line.push(0);
        put(args.bus, buffer.wrapping_add(1), &line)?;
        Ok(Some(count))
    }

    /// `_FPUTC`.
    fn put_byte(&mut self, args: &mut Arguments) -> DosResult<Answer> {
        let byte = args.word()? as u8;
        let number = args.word()?;
        self.known(number)?;
        self.write_to(number, vec![byte])
    }

    /// `_FPUTS`.
    fn put_text(&mut self, args: &mut Arguments) -> DosResult<Answer> {
        let mut at = args.long()?;
        let number = args.word()?;
        self.known(number)?;
        let mut text = Vec::new();
        // No text is longer than what can be reached.
        while text.len() < 0x0100_0000 {
            let byte = reached(args.bus.read_byte(GuestAddr(at)))?;
            if byte == 0 {
                break;
            }
            text.push(byte);
            at = at.wrapping_add(1);
        }
        self.write_to(number, text)
    }

    /// `_CURDIR`: drive 0 is the current one, 1 is A.
    fn folder_name(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let drive = args.word()?;
        let at = args.long()?;
        let drive = match drive.checked_sub(1) {
            None => self.current_drive(args.bus)?,
            Some(drive) => u8::try_from(drive).map_err(|_| vfs::BAD_DRIVE)?,
        };
        self.drive(&GuestPath(Vec::new(), drive))?;
        let mut text = self.current_of(args.bus, drive)?.to_bytes();
        text.push(0);
        for (offset, byte) in (0..).zip(text) {
            reached(
                args.bus
                    .write_byte(GuestAddr(at.wrapping_add(offset)), byte),
            )?;
        }
        Ok(0)
    }

    /// The entries of a folder a pattern and an attribute take.
    fn matching(&self, folder: &GuestPath, pattern: &[u8], wanted: u8) -> DosResult<Vec<Entry>> {
        let entries = self
            .drive(folder)?
            .entries(folder, |name| self.bits.get(&full(folder, name)).copied())?;
        Ok(entries
            .into_iter()
            .filter(|entry| vfs::matches(pattern, &entry.name))
            // One without any attribute counts as a plain file.
            .filter(|entry| match entry.attributes {
                0 => wanted & ARCHIVE != 0,
                attributes => attributes & wanted != 0,
            })
            .collect())
    }

    /// For the shell: the current drive and its folder.
    pub(crate) fn folder_text(&self, bus: &mut RamBus) -> DosResult<Vec<u8>> {
        let current = self.current(bus)?;
        Ok([&[current.letter(), b':', b'\\'], &current.to_bytes()[..]].concat())
    }

    /// For the shell: what a pattern takes, or what is in a folder.
    pub(crate) fn folder_list(&self, bus: &mut RamBus, text: &[u8]) -> DosResult<Vec<Entry>> {
        let (mut folder, mut pattern) = self.resolve(bus, text, true)?;
        let mut inner = folder.clone();
        inner.0.push(pattern.clone());
        if !pattern.is_empty() && self.drive(&inner)?.exists_folder(&inner) {
            folder = inner;
            pattern.clear();
        }
        if pattern.is_empty() {
            pattern = b"*.*".to_vec();
        }
        let mut found = self.matching(&folder, &pattern, 0x3F)?;
        found.retain(|entry| entry.attributes & (HIDDEN | SYSTEM | VOLUME) == 0);
        if found.is_empty() && pattern != b"*.*" {
            return Err(NO_FILE);
        }
        Ok(found)
    }

    #[cfg(test)]
    pub(crate) fn open_files(&self) -> usize {
        self.handles[FIRST_FILE..].iter().flatten().count()
    }

    /// For the shell: the folder each drive is in, the current drive last.
    pub(crate) fn places(&self, bus: &mut RamBus) -> DosResult<Vec<Vec<u8>>> {
        let current = self.current_drive(bus)?;
        let there = |drive: &u8| self.drives[usize::from(*drive)].is_some();
        let mut drives: Vec<u8> = (0..self.drives.len() as u8).filter(there).collect();
        drives.sort_by_key(|drive| *drive == current);
        let text = |drive| {
            let folder = self.current_of(bus, drive)?;
            Ok([&[folder.letter(), b':', b'\\'], &folder.to_bytes()[..]].concat())
        };
        drives.into_iter().map(text).collect()
    }

    /// For the shell: make the drive of a letter the current one.
    pub(crate) fn go_to_drive(&self, bus: &mut RamBus, letter: u8) -> DosResult {
        let drive = letter.to_ascii_uppercase().wrapping_sub(b'A');
        self.drive(&GuestPath(Vec::new(), drive))?;
        self.change_drive(bus, u16::from(drive)).map(|_| ())
    }

    pub(crate) fn take_drives(&mut self) -> Vec<Option<Drive>> {
        // Those of drivers go with the machine.
        for disk in self.disks.drain(..) {
            self.drives[disk.drive] = None;
        }
        std::mem::take(&mut self.drives)
    }

    /// `_DRVCTRL`: a drive that is there has a disk in it. Nothing can be
    /// ejected or locked.
    ///
    /// The high byte locks the disk (2, 3) or puts the lamp of an empty drive
    /// on (4, 5). M3 keeps these for who asks. It has no way to take a disk
    /// out (1), which a folder does not need.
    fn drive_control(&mut self, args: &mut Arguments) -> DosResult<Option<i32>> {
        let [how, number] = args.word()?.to_be_bytes();
        let drive = match number.checked_sub(1) {
            None => self.current_drive(args.bus)?,
            Some(drive) => drive,
        };
        let image = self.drive(&GuestPath(Vec::new(), drive))?.image();
        let protected = image.is_some_and(|image| !image.writable());
        // A hard disk has no lock, no lamp and nothing to take out.
        if image.is_some_and(|image| image.hard().is_some()) {
            return match how {
                6..=8 => Err(BAD_ARGUMENT),
                // The driver of a SCSI disk, seen on XEiJ, knows no more.
                9.. if image.is_some_and(DiskImage::scsi) => Ok(Some(0xFF)),
                _ => Ok(Some(HARD_DISK_IN | (i32::from(protected) * PROTECTED))),
            };
        }
        if how == 1 && image.is_some() {
            return Ok(None);
        }
        let locks = self
            .locks
            .get_mut(usize::from(drive))
            .ok_or(vfs::BAD_DRIVE)?;
        match how {
            2 => *locks |= DISK_LOCKED,
            3 => *locks &= !DISK_LOCKED,
            4 => *locks |= LAMP_ON,
            5 => *locks &= !LAMP_ON,
            6..=8 => return Err(BAD_ARGUMENT),
            _ => {}
        }
        Ok(Some(
            DISK_IN | (i32::from(protected) * PROTECTED) | i32::from(*locks),
        ))
    }

    /// `_DSKFRE`: how much of a drive is free. A folder has no size of its
    /// own, and the host's is not for a guest to know, so such a drive says it
    /// has 1 GiB free. When the host is full, or the run may write no more,
    /// the write fails.
    fn free_space(&self, args: &mut Arguments) -> DosResult<i32> {
        let number = args.word()?;
        let buffer = args.long()?;
        let drive = match number {
            0 => self.current_drive(args.bus)?,
            // M0 looks at the low byte.
            _ => (number as u8).checked_sub(1).ok_or(vfs::BAD_DRIVE)?,
        };
        let image = self.drive(&GuestPath(Vec::new(), drive))?.image();
        let space = match image {
            None => FREE_SPACE,
            Some(image) => {
                let shape = image.shape();
                let sizes = [image.free()?, shape.clusters, shape.cluster, shape.sector];
                sizes.map(|size| size as u16)
            }
        };
        for (at, word) in (0..).step_by(2).zip(space) {
            reached(
                args.bus
                    .write_word(GuestAddr(buffer.wrapping_add(at)), word),
            )?;
        }
        let [free, _, sectors, bytes] = space.map(i32::from);
        // Beyond 2 GB there is no number for it.
        Ok(free.saturating_mul(sectors * bytes))
    }

    /// The disk image a drive number names: 0 is the current drive, 1 is A.
    /// `None` is a drive that is a folder, which has no sectors.
    fn image_of(&self, bus: &mut RamBus, number: u16) -> DosResult<Option<(u8, &DiskImage)>> {
        let drive = match number.checked_sub(1) {
            None => self.current_drive(bus)?,
            Some(drive) => u8::try_from(drive).map_err(|_| vfs::BAD_DRIVE)?,
        };
        let image = self.drive(&GuestPath(Vec::new(), drive))?.image();
        Ok(image.map(|image| (drive, image)))
    }

    /// `_GETDPB` of a disk. M3 has no driver that the address in it could name.
    fn drive_parameters(&self, args: &mut Arguments) -> DosResult<i32> {
        let number = args.word()?;
        let buffer = args.long()?;
        let found = self.image_of(args.bus, number)?;
        let (drive, words) = match found {
            Some((drive, _)) => (drive, DISK_PARAMETERS),
            None if number == 0 => (self.current_drive(args.bus)?, FOLDER_PARAMETERS),
            None => ((number - 1) as u8, FOLDER_PARAMETERS),
        };
        let mut block = vec![drive, drive];
        for word in words {
            block.extend(word.to_be_bytes());
        }
        let driver = self
            .disks
            .iter()
            .find(|disk| disk.drive == usize::from(drive));
        // Its number at the driver, and where that is.
        let place = match (driver, found.and_then(|(_, image)| image.hard())) {
            (Some(disk), _) => Some((disk.unit, disk.header)),
            (None, part) => part.map(|part| (part, 0)),
        };
        if let Some((unit, header)) = place {
            let shape = found.map(|(_, image)| image.shape());
            let shape = shape.ok_or(BAD_ACCESS)?;
            let [fat, root, data] = shape.parts().map(|at| at as u16);
            block[1] = unit;
            for (at, word) in [
                (2, shape.sector as u16),
                (
                    4,
                    ((shape.cluster - 1) << 8) as u16 | shape.cluster.trailing_zeros() as u16,
                ),
                (6, fat),
                (8, u16::from_be_bytes([shape.fats, shape.fat_sectors])),
                (10, shape.entries),
                (12, data),
                (14, (shape.clusters as u16).wrapping_add(3)),
                (16, root),
                (18, (header >> 16) as u16),
                (20, header as u16),
            ] {
                block[at..at + 2].copy_from_slice(&word.to_be_bytes());
            }
            block[22] = shape.media;
        }
        if found.is_some_and(|(_, image)| image.in_use()) {
            block[IN_USE] = 0;
        }
        block.push(b'\\');
        block.extend(self.current_of(args.bus, drive)?.to_bytes());
        block.push(0);
        put(args.bus, buffer, &block)?;
        Ok(0)
    }

    /// `_DISKRED` and `_DISKWRT`: sectors below the files. Where M0 asks on the
    /// screen what to do about an error, M3 gives the error.
    fn disk_sectors(&mut self, args: &mut Arguments, write: bool) -> DosResult<Option<i32>> {
        let buffer = args.long()?;
        let number = args.word()?;
        // With bit 31 the sector and the count are long words.
        let (first, count) = if buffer >> 31 == 0 {
            (u32::from(args.word()?), u32::from(args.word()?))
        } else {
            (args.long()?, args.long()?)
        };
        let (first, count) = (first as usize, count as usize);
        let Some((_, image)) = self.image_of(args.bus, number)? else {
            return Ok(None);
        };
        // More than there are addresses for.
        if count > (16 << 20) / image.shape().sector {
            return Err(BAD_ACCESS);
        }
        let now = image.sectors(first, count)?;
        if !write {
            put(args.bus, buffer, &now)?;
            return Ok(Some(0));
        }
        if !image.writable() {
            return Err(vfs::READ_ONLY);
        }
        let mut data = Vec::with_capacity(now.len());
        for offset in 0..now.len() as u32 {
            data.push(reached(
                args.bus.read_byte(GuestAddr(buffer.wrapping_add(offset))),
            )?);
        }
        if !self.allowance.write(data.len()) {
            return Err(vfs::DISK_FULL);
        }
        if let Some((_, image)) = self.image_of(args.bus, number)? {
            image.write_sectors(first, &data)?;
            image.use_it();
        }
        Ok(Some(0))
    }

    /// A sector call of IOCS, when it is for a floppy drive.
    pub(crate) fn floppy_call(
        &mut self,
        function: u16,
        bus: &mut RamBus,
        registers: (u32, u32, u32, u32),
    ) -> Option<floppy::Answer> {
        let unit = Floppies::unit(registers.0)?;
        let drive = self.drives.get(unit).and_then(Option::as_ref);
        let allowance = &mut self.allowance;
        self.floppies.call(
            function,
            bus,
            registers,
            // The disk of a driver is in no floppy drive, and no hard disk is.
            drive
                .and_then(Drive::image)
                .filter(|image| !image.is_copy() && image.hard().is_none()),
            |bytes| allowance.write(bytes),
        )
    }

    /// What `_NAMESTS` and `_NAMECK` say of a path: its drive and folder, the
    /// two parts of its name with `*` written out, and how many `?` it has.
    /// Neither looks whether anything is there.
    fn taken_apart(&self, bus: &mut RamBus, text: &[u8]) -> DosResult<Parts> {
        let end = vfs::last_part(text);
        // A device is a name too, with any extension.
        let mut name = &text[end..];
        while let [b' ', rest @ ..] | [rest @ .., b' '] = name {
            name = rest;
        }
        let (folder, last) = if vfs::names_device(name) {
            let (folder, _) = self.resolve_text(bus, &[&text[..end], b"X"].concat(), true)?;
            (folder, name.to_vec())
        } else {
            self.resolve_text(bus, text, true)?
        };
        let dot = last.iter().rposition(|byte| *byte == b'.');
        let (base, extension) = last.split_at(dot.unwrap_or(last.len()));
        let written = |part: &[u8], size: usize| match part.split_last() {
            Some((b'*', before)) => {
                let mut all = before.to_vec();
                all.resize(size.max(before.len()), b'?');
                all
            }
            _ => part.to_vec(),
        };
        Ok(Parts {
            base: written(base, 18),
            dot: text[end..].contains(&b'.') && !last.is_empty(),
            extension: written(extension.get(1..).unwrap_or_default(), 3),
            folder,
        })
    }

    /// `_NAMESTS`: the count of `?`, the drive, the folder, and the name as a
    /// directory entry has it.
    fn name_parts(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let text = args.text()?;
        let buffer = args.long()?;
        let parts = self.taken_apart(args.bus, &text)?;
        let mut out = vec![parts.wild() as u8, parts.folder.1];
        out.extend(parts.path());
        put(args.bus, buffer, &out)?;
        put(args.bus, buffer.wrapping_add(NAME_AT), &parts.entry())?;
        Ok(0)
    }

    /// `_NAMECK`: the drive and folder, the name and the extension, as text.
    /// They go over the name as `_NAMESTS` gives it, as on M0.
    fn name_check(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let text = args.text()?;
        let buffer = args.long()?;
        let parts = self.taken_apart(args.bus, &text)?;
        let mut out = vec![parts.folder.letter(), b':'];
        out.extend(parts.path());
        put(args.bus, buffer, &out)?;
        let name = buffer.wrapping_add(NAME_AT);
        put(args.bus, name, &parts.entry())?;
        put(args.bus, name, &[&parts.base[..], &[0]].concat())?;
        let dot: &[u8] = if parts.dot { b"." } else { b"" };
        let extension = [dot, &parts.extension, &[0]].concat();
        put(args.bus, buffer.wrapping_add(EXTENSION_AT), &extension)?;
        Ok(parts.wild() as i32)
    }

    /// `_GETENV`: the value of a variable, or -1. Address 0 is the process's
    /// own environment.
    fn variable(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let name = args.text()?;
        let env = args.long()?;
        let buffer = args.long()?;
        let wanted = [&name[..], b"="].concat();
        let found = self
            .environment(args.bus, env)?
            .split(|byte| *byte == 0)
            .take_while(|variable| !variable.is_empty())
            .find_map(|variable| Some(variable.strip_prefix(&wanted[..])?.to_vec()));
        let value = found.filter(|_| !name.is_empty() && !name.contains(&b'='));
        let mut value = value.ok_or(-1)?;
        value.push(0);
        put(args.bus, buffer, &value)?;
        Ok(0)
    }

    /// `_SETENV`: a variable goes away and, with a value, comes back as the
    /// last. When it has no room it stays away, as on M0.
    fn set_variable(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let name = args.text()?;
        let env = args.long()?;
        let value = match args.long()? {
            0 => Vec::new(),
            at => crate::process::read_text(args.bus, at)?,
        };
        let env = self.environment_at(args.bus, env)?;
        let size = reached(args.bus.read_long(GuestAddr(env)))? as usize;
        let start = [&name[..], b"="].concat();
        let mut kept = Vec::new();
        for variable in self
            .environment(args.bus, env)?
            .split(|byte| *byte == 0)
            .take_while(|variable| !variable.is_empty())
            .filter(|variable| !variable.starts_with(&start))
        {
            kept.extend_from_slice(variable);
            kept.push(0);
        }
        let mut answer = Ok(0);
        if !value.is_empty() {
            // The 0 that ends them all may be just past the size.
            if 4 + kept.len() + start.len() + value.len() < size {
                kept.extend([&start[..], &value, &[0]].concat());
            } else {
                answer = Err(-1);
            }
        }
        kept.push(0);
        put(args.bus, env.wrapping_add(4), &kept)?;
        answer
    }

    /// `_FILES`: the buffer keeps which search it is and the next place.
    fn first(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let buffer = args.long()?;
        let text = args.text()?;
        let wanted = args.word()?;
        // With 1 in the high byte, and nothing else there, a name that is
        // written without an extension is for all of them.
        let every = wanted >> 8 == 1;
        let wanted = wanted as u8;
        reached(args.bus.write_byte(GuestAddr(buffer), wanted))?;
        let driver = Self::driver_named(args.bus, &text).is_some();
        if driver || vfs::device(&text).is_some() {
            // A device is in no folder, but the folder has to be there.
            let folder = [&text[..vfs::last_part(&text)], b"*.*"].concat();
            let (folder, _) = self.resolve(args.bus, &folder, true)?;
            self.matching(&folder, b"*.*", wanted)?;
            return Err(NO_FILE);
        }
        let (start, last) = text.split_at(vfs::last_part(&text));
        let no_name = last.is_empty() || last[0] == b'.' && last != b"..";
        let name = if last == b"." {
            b"*.*".to_vec()
        } else if every && last == b".." {
            b"..\\*.*".to_vec()
        } else if no_name {
            [b"*", last].concat()
        } else {
            last.to_vec()
        };
        let all = if every && !last.contains(&b'.') {
            &b".*"[..]
        } else {
            b""
        };
        let (folder, pattern) = self.resolve(args.bus, &[start, &name, all].concat(), true)?;
        let found = self.matching(&folder, &pattern, wanted)?;
        if pattern.is_empty() || no_name && !every {
            return Err(NO_FILE);
        }
        if found.is_empty() {
            return Err(NO_FILE);
        }
        let end = if name.iter().any(|byte| matches!(byte, b'*' | b'?')) {
            NO_FILE
        } else {
            NO_MORE_FILES
        };
        // 0 is no search: a buffer the guest has cleared finds none.
        self.next_search = self.next_search.checked_add(1).unwrap_or(1);
        let index = self.next_search;
        let search = Search {
            folder,
            entries: found.into_iter().map(Some).collect(),
            end,
            used: index,
        };
        self.searches.insert(index, search);
        self.forget_searches(index);
        let bus = &mut *args.bus;
        reached(bus.write_byte(GuestAddr(buffer.wrapping_add(1)), 0))?;
        reached(bus.write_long(GuestAddr(buffer.wrapping_add(2)), index))?;
        reached(bus.write_long(GuestAddr(buffer.wrapping_add(6)), 0))?;
        self.show(bus, buffer)
    }

    /// A search goes on without what the guest has taken away.
    fn forget_entry(&mut self, folder: &GuestPath, name: &[u8]) {
        let gone = full(folder, name);
        for search in self.searches.values_mut() {
            if !search.folder.is(folder) {
                continue;
            }
            let folder = &search.folder;
            for entry in &mut search.entries {
                if entry
                    .as_ref()
                    .is_some_and(|entry| full(folder, &entry.name) == gone)
                {
                    *entry = None;
                }
            }
        }
    }

    /// Keep within the limits: finished searches go first, then the one that
    /// has not been asked for longest.
    fn forget_searches(&mut self, newest: u32) {
        let mut entries: usize = self.searches.values().map(|s| s.entries.len()).sum();
        while self.searches.len() > SEARCHES || entries > SEARCH_ENTRIES {
            let oldest = self
                .searches
                .iter()
                .filter(|(index, _)| **index != newest)
                .min_by_key(|(_, search)| (!search.entries.is_empty(), search.used))
                .map(|(index, _)| *index);
            let Some(search) = oldest.and_then(|index| self.searches.remove(&index)) else {
                return;
            };
            entries -= search.entries.len();
        }
    }

    fn next(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let buffer = args.long()?;
        self.show(args.bus, buffer)
    }

    /// Write the next entry of a search to its buffer.
    fn show(&mut self, bus: &mut RamBus, buffer: u32) -> DosResult<i32> {
        let index = reached(bus.read_long(GuestAddr(buffer.wrapping_add(2))))?;
        let place = reached(bus.read_long(GuestAddr(buffer.wrapping_add(6))))?;
        let now = self.next_search;
        let search = self.searches.get_mut(&index).ok_or(NO_MORE_FILES)?;
        search.used = now;
        let rest = search.entries.get(place as usize..).unwrap_or_default();
        let next = rest.iter().position(Option::is_some);
        let Some((skipped, entry)) = next.and_then(|at| Some((at as u32, rest[at].clone()?)))
        else {
            // It stays, empty. Asked again, there are no more files.
            search.entries = Vec::new();
            return Err(std::mem::replace(&mut search.end, NO_MORE_FILES));
        };
        reached(bus.write_long(GuestAddr(buffer.wrapping_add(6)), place + skipped + 1))?;
        let at = |offset: u32| GuestAddr(buffer.wrapping_add(SEARCH_STATE + offset));
        reached(bus.write_byte(at(0), entry.attributes))?;
        reached(bus.write_word(at(1), entry.time as u16))?;
        reached(bus.write_word(at(3), (entry.time >> 16) as u16))?;
        reached(bus.write_long(at(5), entry.size))?;
        // The name and its 0. Human68k leaves the rest of the field as it was.
        let mut name = entry.name.clone();
        name.truncate(NAME_BYTES as usize - 1);
        name.push(0);
        for (offset, byte) in (9..).zip(name) {
            reached(bus.write_byte(at(offset), byte))?;
        }
        Ok(0)
    }

    fn rename(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let from = args.text()?;
        let to = args.text()?;
        let (from_folder, from_name) = self.place(args.bus, &from)?;
        let (to_folder, to_name) = self.place(args.bus, &to)?;
        self.not_system(&from_folder, &from_name)?;
        if from_folder.1 != to_folder.1 {
            return Err(vfs::BAD_DRIVE);
        }
        let drive = self.drive(&from_folder)?;
        let identity = drive.identity_at(&from_folder, &from_name).ok();
        let old = from_folder.join(&from_name);
        let new = to_folder.join(&to_name);
        let depth = old.0.len();
        let is_below = |folder: &GuestPath| {
            let above = folder.0.get(..depth);
            above.is_some_and(|above| GuestPath(above.to_vec(), folder.1).is(&old))
        };
        // Windows renames nothing that is pinned, and no folder with an open
        // file in it. The handles let go and take hold again after.
        let open: Vec<(Shared, Option<u64>)> = self
            .open_where(|file| {
                let below = file.place().is_some_and(|(folder, _)| is_below(folder));
                below || identity.is_some() && file.identity() == identity
            })
            .into_iter()
            .map(|shared| {
                let file = &mut shared.borrow_mut().file;
                let below = file.place().is_some_and(|(folder, _)| is_below(folder));
                let stood = below.then(|| file.suspend()).flatten();
                file.unpin();
                (shared.clone(), stood)
            })
            .collect();
        let renamed = drive.rename((&from_folder, &from_name), (&to_folder, &to_name));
        for (shared, stood) in open {
            let file = &mut shared.borrow_mut().file;
            let Some((folder, name)) = file.place().map(|(f, n)| (f.clone(), n.clone())) else {
                continue;
            };
            let (folder, name) = match (renamed, stood) {
                (Err(_), _) => (folder, name),
                (Ok(()), None) => (to_folder.clone(), to_name.clone()),
                (Ok(()), Some(_)) => (
                    GuestPath([new.0.clone(), folder.0[depth..].to_vec()].concat(), new.1),
                    name,
                ),
            };
            file.settle(drive, folder, name, stood);
        }
        renamed?;
        self.forget_entry(&from_folder, &from_name);
        // The current folder may be it, or below it.
        let current = self.current_of(args.bus, old.1)?;
        if is_below(&current) {
            let rest = current.0[depth..].to_vec();
            self.set_current(args.bus, &GuestPath([new.0.clone(), rest].concat(), new.1))?;
        }
        // What was set on it, and on what is below it, goes with it.
        let (old, new) = (full(&from_folder, &from_name), full(&to_folder, &to_name));
        self.bits = std::mem::take(&mut self.bits)
            .into_iter()
            .map(|(key, bits)| {
                if is_at_or_below(&key, &old) {
                    ([&new, &key[old.len()..]].concat(), bits)
                } else {
                    (key, bits)
                }
            })
            .collect();
        Ok(0)
    }

    /// `_FILEDATE`: 0 asks. A set time is put on the file when it closes.
    fn file_date(&mut self, args: &mut Arguments) -> DosResult<i32> {
        let number = args.word()?;
        let time = args.long()?;
        let Some(shared) = self.file(number)? else {
            return Ok(0);
        };
        let mut open = shared.borrow_mut();
        if time == 0 {
            let known = match open.time {
                Some(time) => time,
                None => open.file.modified()?,
            };
            return Ok(known as i32);
        }
        if open.mode == 0 {
            return Err(BAD_ACCESS);
        }
        open.time = Some(time);
        open.written = false;
        Ok(0)
    }
}

/// What a state has of a file that is open, to open it again.
#[derive(Debug, Default)]
struct Reopened {
    folder: GuestPath,
    name: Name,
    mode: u16,
    number: usize,
    time: Option<u32>,
    /// Where the next byte is read.
    stands: u32,
    /// How the drive had it.
    entry: Entry,
}
xnr_types::keep!(Reopened {
    folder,
    name,
    mode,
    number,
    time,
    stands,
    entry
});

/// A handle in a state: its kind, which is nothing, a device or a file, the
/// device, and the place among the files.
type KeptHandle = (u8, KeptDevice, usize);

#[derive(Debug)]
struct KeptDevice(Open);

impl Default for KeptDevice {
    fn default() -> Self {
        Self(Open {
            device: Device::Nothing,
            mode: 0,
            number: 0,
        })
    }
}

impl Keep for KeptDevice {
    fn store(&self, out: &mut Vec<u8>) {
        self.0.device.store(out);
        (self.0.mode, self.0.number).store(out);
    }

    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        self.0.device.restore(from)?;
        (self.0.mode, self.0.number) = from.read()?;
        Ok(())
    }

    fn shape(&self) -> u64 {
        shape_of("Open", &[self.0.device.shape(), (0u16, 0usize).shape()])
    }
}

/// The files of a state, read and looked at.
pub(crate) struct Files {
    handles: Vec<KeptHandle>,
    files: Vec<Reopened>,
}

xnr_types::keep!(Search {
    folder,
    entries,
    end,
    used
});

// The books of DOS that are not in guest RAM. The files have their own way
// ([`Dos::put_files`]).
xnr_types::keep!(Dos {
    owners, caller, floppies, locks, searches, next_search, bits, clock_time, lent, numbers,
    verify, flush, os_patches, places, replaced, raw, assigns,
} but {
    fields, drives, current, others, current_drive, console, break_check, vectors, handles,
    allowance, control, memory, disks, stale, xnrsvc, xnrsvc_rx, ext_current,
});

/// What a state cannot be written or taken back for, with the name of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileTrouble {
    /// It was written since it was opened.
    Written(Vec<u8>),
    /// It was deleted, or it is on no drive.
    Nameless,
    /// It is not there, or it is another now.
    Changed(Vec<u8>),
    /// The disk of a driver has a file open, or has not got everything yet.
    Driver,
}

impl Dos {
    /// The shape of what [`Self::put_files`] writes.
    pub(crate) fn shape_of_files(&self) -> u64 {
        (Vec::<KeptHandle>::new(), Vec::<Reopened>::new()).shape()
    }

    /// Which drives there are, and which of them drivers have.
    pub(crate) fn drives_there(&self) -> Vec<u8> {
        let mut out: Vec<u8> = self.drives.iter().map(|one| one.is_some().into()).collect();
        for disk in &self.disks {
            (disk.drive, disk.header, disk.unit).store(&mut out);
        }
        out
    }

    /// The files that are open. One that is being written is not whole on the
    /// host, so there is no state then.
    pub(crate) fn put_files(&self, out: &mut Vec<u8>) -> Result<(), FileTrouble> {
        let changed = |image: &DiskImage| image.next_change().is_some();
        if (0..self.disks.len()).any(|index| self.disk_image(index).is_some_and(changed)) {
            return Err(FileTrouble::Driver);
        }
        let open = self.open_where(|_| true);
        let mut files = Vec::new();
        for shared in &open {
            let mut one = shared.borrow_mut();
            let (folder, name) = one.file.place().ok_or(FileTrouble::Nameless)?;
            let (folder, name) = (folder.clone(), name.clone());
            if one.written {
                return Err(FileTrouble::Written(name));
            }
            if self
                .disks
                .iter()
                .any(|disk| disk.drive == usize::from(folder.1))
            {
                return Err(FileTrouble::Driver);
            }
            let stands = one.file.seek(0, 1).map_err(|_| FileTrouble::Nameless)?;
            let entry = self.entry_of(&folder, &name);
            files.push(Reopened {
                entry: entry.ok_or(FileTrouble::Nameless)?,
                folder,
                name,
                mode: one.mode,
                number: one.number,
                time: one.time,
                stands,
            });
        }
        let handles = self.handles.iter().map(|handle| match handle {
            None => (0, KeptDevice::default(), 0),
            Some(Handle::Device(open)) => (1, KeptDevice(*open), 0),
            Some(Handle::File(shared)) => {
                let place = open.iter().position(|known| Rc::ptr_eq(known, shared));
                (2, KeptDevice::default(), place.unwrap_or(0))
            }
        });
        handles.collect::<Vec<KeptHandle>>().store(out);
        files.store(out);
        Ok(())
    }

    fn entry_of(&self, folder: &GuestPath, name: &[u8]) -> Option<Entry> {
        let drive = self.drives.get(usize::from(folder.1))?.as_ref()?;
        drive.stat(folder, name, None).ok()
    }

    /// What [`Self::put_files`] has written. Nothing changes yet. A file that
    /// is only read has to be the one it was. One that is written too may have
    /// changed since, as on the disk of a real machine.
    pub(crate) fn read_files(
        &self,
        from: &mut Source,
    ) -> Result<Result<Files, FileTrouble>, Broken> {
        let (handles, files): (Vec<KeptHandle>, Vec<Reopened>) = from.read()?;
        let known = |(kind, _, place): &KeptHandle| match kind {
            0 | 1 => true,
            2 => *place < files.len(),
            _ => false,
        };
        if handles.len() != self.handles.len() || !handles.iter().all(known) {
            return Err(Broken);
        }
        for file in &files {
            let now = self.entry_of(&file.folder, &file.name);
            let same = now.is_some_and(|now| match file.mode {
                0 => now == file.entry,
                _ => file.stands <= now.size,
            });
            if !same {
                return Ok(Err(FileTrouble::Changed(file.name.clone())));
            }
        }
        Ok(Ok(Files { handles, files }))
    }

    /// Before a state is taken back: what was written gets its size and time.
    pub(crate) fn close_files(&mut self) {
        for number in 0..HANDLES {
            if matches!(self.handles[number], Some(Handle::File(_))) {
                let _ = self.close(number as u16);
            }
        }
    }

    /// Open the files of a state, when the rest of it is taken back. The disks
    /// of drivers are in guest RAM, so what is known of them is out of date.
    pub(crate) fn reopen(&mut self, state: Files) -> DosResult {
        let mut files = Vec::new();
        for file in state.files {
            let drive = self.drives.get(usize::from(file.folder.1));
            let drive = drive.and_then(Option::as_ref).ok_or(NO_FILE)?;
            let write = file.mode != 0;
            let mut opened = drive.open(&file.folder, &file.name, write, Create::No, self.now())?;
            opened.seek(file.stands as i32, 0)?;
            files.push(Rc::new(RefCell::new(OpenFile {
                file: opened,
                mode: file.mode,
                number: file.number,
                time: file.time,
                written: false,
            })));
        }
        let handles = state.handles.into_iter();
        self.handles = handles
            .map(|(kind, device, place)| match kind {
                0 => None,
                1 => Some(Handle::Device(device.0)),
                _ => files.get(place).cloned().map(Handle::File),
            })
            .collect();
        for disk in &mut self.disks {
            (disk.loaded, disk.checked) = (false, false);
        }
        self.stale.set(None);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `_S_MALLOC` and `_S_MFREE` give what `_MALLOC2` and `_MFREE` do in a
    /// program that has not divided its memory, as they do on M0.
    #[test]
    fn a_program_s_own_memory_calls_are_the_plain_ones() {
        let layouts = crate::Layouts::builtin().unwrap();
        let answers = |allocate: u16, free: u16| {
            let mut bus = RamBus::new(0x10_0000, xnr_types::AddressMask::MC68000);
            let mut dos = Dos::new(&layouts, Vec::new()).unwrap();
            for (name, value) in [("memory_end", 0x10_0000), ("root_psp", 0x2000)] {
                let at = layouts.oswork.get(name).unwrap().offset;
                bus.write_long(GuestAddr(at), value).unwrap();
            }
            let root = memory::Block {
                at: 0x2000,
                prev: 0,
                owner: 0,
                end: 0x2100,
                next: 0,
            };
            dos.memory.write_header(&mut bus, root).unwrap();
            dos.memory.set_current(&mut bus, 0x2000).unwrap();
            let mut answers = Vec::new();
            for (mode, size) in [(0, 0x100), (2, 0x33), (1, 1), (3, 8), (0, 0xFF_FFFF)] {
                bus.write_word(GuestAddr(0x9100), mode).unwrap();
                bus.write_long(GuestAddr(0x9102), size).unwrap();
                let got = dos.memory_call(allocate, &mut bus, 0x9100).unwrap();
                answers.push(format!("{got:X?}"));
                let block = got.map_or(0, |address| address as u32);
                bus.write_long(GuestAddr(0x9100), block).unwrap();
                for _ in 0..2 {
                    let got = dos.memory_call(free, &mut bus, 0x9100).unwrap();
                    answers.push(format!("{got:X?}"));
                }
            }
            answers
        };
        assert_eq!(answers(0xFF7D, 0xFF7E), answers(0xFF58, 0xFF49));
    }

    #[test]
    fn os_patch_swaps_slots_and_rejects_bad_mode() {
        let layouts = Layouts::builtin().unwrap();
        let mut bus = RamBus::xvi();
        crate::synthetic_boot(&mut bus, &layouts).unwrap();
        let mut dos = Dos::new(&layouts, Vec::new()).unwrap();
        let mut call = |mode: u16, adr: u32| -> i32 {
            let sp = 0x4000u32;
            bus.write_word(GuestAddr(sp), mode).unwrap();
            bus.write_long(GuestAddr(sp + 2), adr).unwrap();
            match dos.serve(0xFF7B, &mut bus, sp).unwrap() {
                Ok(Answer::Done(v)) => v,
                Err(code) => code,
                _ => panic!("unexpected answer"),
            }
        };
        assert_eq!(call(0, 0), crate::vfs::BAD_PARAMETER);
        assert_eq!(call(5, 0), crate::vfs::BAD_PARAMETER);
        let orig = call(1, 0x0001_2344) as u32;
        assert_eq!(orig, 0x0000_0100);
        assert_eq!(call(1, orig) as u32, 0x0001_2344);
        assert_eq!(call(1, 0xFFFF_FFFF) as u32, orig);
    }
}
