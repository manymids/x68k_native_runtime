//! A drive that is a disk image: a 2HD floppy of 1,232 sectors of 1,024 bytes
//! with Human68k's FAT12 on it, or a part of a SASI or SCSI hard disk, whose
//! FAT mostly has 16 bits (FS-001, FS-005).
//!
//! The bytes of the image are the only truth. The files, `_DISKRED` and the
//! sector calls of IOCS all read and write those. So whatever one writes, the
//! others see at once. What is here of a file of the host is a copy of some of
//! its bytes, and what is written goes to the host's file first. Rules are in
//! `reports/p5-disk-image.md` and `reports/p8-hard-disk.md`, each as
//! `tests/guest/disk` measured it on M0.
//!
//! A disk can also be one that a driver of the guest has (`crate::driver`). It
//! has its own [`Shape`], and what is here of it is a copy, read whole before a
//! call uses it. What a call has written goes to the driver at its end.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use crate::vfs::{
    plain_name, same_name, Create, DosResult, Entry, GuestPath, Name, ARCHIVE, BAD_ACCESS,
    BAD_PARAMETER, CANNOT_SEEK, DISK_FULL, FILE_EXISTS, FOLDER, FOLDER_EXISTS, IS_FOLDER,
    NAME_TAKEN, NOT_EMPTY, NO_FILE, NO_FOLDER, READ_ONLY, READ_ONLY_FILE, VOLUME,
};

pub const SECTOR: usize = 1024;
pub const SECTORS: usize = 1232;
const SIZE: usize = SECTOR * SECTORS;
const FAT_ID: u8 = 0xFE;
/// The number of the first cluster.
const FIRST: u16 = 2;
/// With more clusters than this the FAT has 16 bits for each.
const MOST_NARROW: usize = 0xFF5;
/// The numbers after these are no clusters.
const MOST_CLUSTERS: usize = 0xFFF5;

/// How a disk is divided. Places are in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    pub sector: usize,
    pub sectors: usize,
    /// Sectors of a cluster.
    pub cluster: usize,
    pub fats: u8,
    pub fat_sectors: u8,
    pub entries: u16,
    pub media: u8,
    /// The first FAT. Human68k reads and writes this one only.
    fat: usize,
    root: Range<usize>,
    data: usize,
    pub clusters: usize,
    /// Whether the FAT has 16 bits for each cluster, the high byte first.
    wide: bool,
}

impl Shape {
    fn floppy() -> Self {
        Self {
            sector: SECTOR,
            sectors: SECTORS,
            cluster: 1,
            fats: 2,
            fat_sectors: 2,
            entries: 192,
            media: FAT_ID,
            fat: SECTOR,
            root: 5 * SECTOR..11 * SECTOR,
            data: 11 * SECTOR,
            clusters: SECTORS - 11,
            wide: false,
        }
    }

    /// From the table a driver gives for its disk, or why not.
    pub fn of_driver(table: &[u8; 16]) -> Result<Self, &'static str> {
        let shape = Self::of_table(table)?;
        if shape.sectors.saturating_mul(shape.sector) > MOST_BYTES {
            return Err("its disk is larger than 16 MiB");
        }
        if shape.wide {
            return Err("its disk has a FAT of 16 bits");
        }
        Ok(shape)
    }

    /// From the table of a disk (the BPB), or why not.
    fn of_table(table: &[u8; 16]) -> Result<Self, &'static str> {
        let word = |at: usize| usize::from(u16::from_be_bytes([table[at], table[at + 1]]));
        let (sector, cluster) = (word(0), usize::from(table[2]));
        let sectors = match word(8) {
            0 => word(12) << 16 | word(14),
            sectors => sectors,
        };
        if !matches!(sector, 256 | 512 | 1024) || !cluster.is_power_of_two() {
            return Err("its disk has sectors or clusters of a size XNR does not know");
        }
        let total_bytes = sectors
            .checked_mul(sector)
            .ok_or("the table of its disk does not fit together")?;
        let fat = word(4) * sector;
        let root = fat + usize::from(table[3]) * usize::from(table[11]) * sector;
        let data = root + (word(6) * ENTRY).next_multiple_of(sector);
        let clusters = total_bytes.saturating_sub(data) / (cluster * sector);
        if clusters == 0 || clusters > MOST_CLUSTERS || table[3] == 0 {
            return Err("the table of its disk does not fit together");
        }
        let wide = clusters > MOST_NARROW;
        let fat_bytes = usize::from(table[11]) * sector;
        let links = (clusters + 2) * if wide { 4 } else { 3 } / 2 + usize::from(!wide);
        if fat_bytes < links {
            return Err("the table of its disk does not fit together");
        }
        Ok(Self {
            sector,
            sectors,
            cluster,
            fats: table[3],
            fat_sectors: table[11],
            entries: word(6) as u16,
            media: table[10],
            fat,
            root: root..root + word(6) * ENTRY,
            data,
            clusters,
            wide,
        })
    }

    /// The first sectors of the FAT, the root and the data.
    pub fn parts(&self) -> [usize; 3] {
        [self.fat, self.root.start, self.data].map(|at| at / self.sector)
    }

    fn cluster_bytes(&self) -> usize {
        self.cluster * self.sector
    }

    fn fat_range(&self) -> Range<usize> {
        self.fat..self.fat + usize::from(self.fat_sectors) * self.sector
    }

    /// What the FAT has for the last cluster of a chain.
    fn end(&self) -> u16 {
        if self.wide {
            0xFFFF
        } else {
            0xFFF
        }
    }

    /// Whether a link is the end of a chain.
    fn is_end(&self, link: u16) -> bool {
        link >= self.end() & 0xFFF8
    }

    fn last(&self) -> u16 {
        FIRST + self.clusters as u16 - 1
    }

    fn of_cluster(&self, cluster: u16) -> Range<usize> {
        let at = self.data + usize::from(cluster - FIRST) * self.cluster_bytes();
        at..at + self.cluster_bytes()
    }
}

/// The largest disk of a driver. No memory for more is in the machine.
const MOST_BYTES: usize = 16 << 20;

const ENTRY: usize = 32;
const DELETED: u8 = 0xE5;
/// What stands for a first byte of a name that is `DELETED`.
const FIRST_E5: u8 = 0x05;
const NO_ROOM: i32 = -24;

/// A piece of the file of an image, and how many of them are kept.
const PAGE: usize = 4096;
const PAGES: usize = 64;

/// A disk in a file of the host. The file has the truth.
#[derive(Debug)]
struct Part {
    /// Held so that it stays what it is. The parts of one disk share it.
    file: Rc<File>,
    /// Where in the file the disk is.
    start: u64,
    size: usize,
    /// The first FAT, which almost every call looks at.
    fat: Vec<u8>,
    /// Pieces that were read last, each at the place its number gives.
    pages: RefCell<Vec<(usize, Vec<u8>)>>,
}

impl Part {
    fn new(file: Rc<File>, start: u64, size: usize, shape: &Shape) -> std::io::Result<Self> {
        let mut part = Self {
            file,
            start,
            size,
            fat: vec![0; shape.fat_range().len()],
            pages: RefCell::new(vec![(usize::MAX, Vec::new()); PAGES]),
        };
        let mut fat = std::mem::take(&mut part.fat);
        part.load(shape.fat, &mut fat)?;
        part.fat = fat;
        Ok(part)
    }

    fn load(&self, at: usize, out: &mut [u8]) -> std::io::Result<()> {
        let mut file = &*self.file;
        file.seek(SeekFrom::Start(self.start + at as u64))?;
        file.read_exact(out)
    }

    /// The range is inside.
    fn read(&self, mut at: usize, mut out: &mut [u8]) -> std::io::Result<()> {
        if out.len() >= 4 * PAGE {
            return self.load(at, out);
        }
        let mut pages = self.pages.borrow_mut();
        while !out.is_empty() {
            let number = at / PAGE;
            let (known, page) = &mut pages[number % PAGES];
            if *known != number {
                *known = usize::MAX;
                page.resize(PAGE.min(self.size - number * PAGE), 0);
                self.load(number * PAGE, page)?;
                *known = number;
            }
            let from = &page[at % PAGE..];
            let count = from.len().min(out.len());
            let (now, later) = out.split_at_mut(count);
            now.copy_from_slice(&from[..count]);
            (at, out) = (at + count, later);
        }
        Ok(())
    }

    fn write(&mut self, at: usize, data: &[u8], fat_at: usize) -> std::io::Result<()> {
        // Should it fail, nobody knows what of it is in the file.
        for (known, _) in self.pages.get_mut() {
            if (at / PAGE..(at + data.len()).div_ceil(PAGE)).contains(known) {
                *known = usize::MAX;
            }
        }
        let mut file = &*self.file;
        file.seek(SeekFrom::Start(self.start + at as u64))?;
        file.write_all(data)?;
        let (from, to) = (
            at.max(fat_at),
            (at + data.len()).min(fat_at + self.fat.len()),
        );
        if from < to {
            self.fat[from - fat_at..to - fat_at].copy_from_slice(&data[from - at..to - at]);
        }
        Ok(())
    }
}

#[derive(Debug)]
enum Body {
    Part(Part),
    /// The disk of a driver.
    Copy(Vec<u8>, Copy),
}

#[derive(Debug)]
struct Store {
    shape: Shape,
    body: Body,
    /// Which part of a hard disk it is, from 0, and whether that is of SCSI.
    hard: Option<(u8, bool)>,
    writable: bool,
    /// The cluster taken last, where the next free one is looked for.
    next: u16,
    /// What DOS wrote of its own has reached the disk, as `_GETDPB` tells.
    in_use: bool,
    /// Another number whenever the FAT may have changed.
    links: Cell<u64>,
}

/// What is here of the disk of a driver, by sectors.
#[derive(Debug)]
struct Copy {
    known: Vec<bool>,
    /// Changed here, and not written to the driver yet.
    changed: BTreeSet<usize>,
}

/// Where a folder is: the root, or its first cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Root,
    Cluster(u16),
}

/// What an entry of a folder holds.
#[derive(Debug, Clone, Copy)]
struct Raw {
    /// Where it is in the image.
    at: usize,
    attributes: u8,
    /// Date in the high word.
    time: u32,
    first: u16,
    size: u32,
}

impl Store {
    /// Bytes as they stand on the disk. Not all may be there.
    fn read(&self, at: usize, out: &mut [u8]) -> DosResult {
        let range = at..at.checked_add(out.len()).ok_or(BAD_ACCESS)?;
        match &self.body {
            Body::Part(part) if range.end <= part.size => {
                part.read(at, out).map_err(|_| BAD_ACCESS)?;
            }
            Body::Part(_) => return Err(BAD_ACCESS),
            Body::Copy(bytes, _) => {
                self.need(range.clone())?;
                out.copy_from_slice(bytes.get(range).ok_or(BAD_ACCESS)?);
            }
        }
        Ok(())
    }

    fn get(&self, range: Range<usize>) -> DosResult<Vec<u8>> {
        let mut bytes = vec![0; range.len()];
        self.read(range.start, &mut bytes)?;
        Ok(bytes)
    }

    fn links_changed(&self) {
        self.links.set(self.links.get() + 1);
    }

    fn writable(&self) -> DosResult {
        if self.writable {
            Ok(())
        } else {
            Err(READ_ONLY)
        }
    }

    /// The one way to change the image.
    fn put(&mut self, at: usize, data: &[u8]) -> DosResult {
        self.writable()?;
        let range = at..at.checked_add(data.len()).ok_or(BAD_ACCESS)?;
        let (fat, sector) = (self.shape.fat_range(), self.shape.sector);
        match &mut self.body {
            Body::Part(part) => {
                if range.end > part.size {
                    return Err(BAD_ACCESS);
                }
                part.write(at, data, fat.start).map_err(|_| BAD_ACCESS)?;
            }
            Body::Copy(bytes, copy) => {
                let place = bytes.get_mut(range.clone()).ok_or(BAD_ACCESS)?;
                let sectors = sectors_of(&range, sector);
                let whole = range.start.is_multiple_of(sector) && range.end.is_multiple_of(sector);
                if !whole && !copy.known[sectors.clone()].iter().all(|known| *known) {
                    return Err(BAD_ACCESS);
                }
                copy.known[sectors.clone()].fill(true);
                copy.changed.extend(sectors);
                place.copy_from_slice(data);
            }
        }
        if range.start < fat.end && fat.start < range.end {
            self.links_changed();
        }
        Ok(())
    }

    /// Whether these bytes are here. A sector that the driver could not read
    /// is not.
    fn need(&self, range: Range<usize>) -> DosResult {
        let Body::Copy(_, copy) = &self.body else {
            return Ok(());
        };
        let mut sectors = sectors_of(&range, self.shape.sector);
        if sectors.all(|sector| copy.known.get(sector) != Some(&false)) {
            Ok(())
        } else {
            Err(BAD_ACCESS)
        }
    }

    /// The FAT and the root, which every call may look at.
    fn ready(&self) -> DosResult {
        self.need(self.shape.fat_range())?;
        self.need(self.shape.root.clone())
    }

    // ---- The FAT ----

    fn fat(&self) -> &[u8] {
        match &self.body {
            Body::Part(part) => &part.fat,
            Body::Copy(bytes, _) => &bytes[self.shape.fat_range()],
        }
    }

    fn link(&self, cluster: u16) -> u16 {
        let fat = self.fat();
        let cluster = usize::from(cluster);
        if self.shape.wide {
            return u16::from_be_bytes([fat[cluster * 2], fat[cluster * 2 + 1]]);
        }
        let at = cluster * 3 / 2;
        let pair = u16::from_le_bytes([fat[at], fat[at + 1]]);
        if cluster & 1 == 0 {
            pair & 0xFFF
        } else {
            pair >> 4
        }
    }

    fn set_link(&mut self, cluster: u16, to: u16) -> DosResult {
        let place = usize::from(cluster);
        if self.shape.wide {
            return self.put(self.shape.fat + place * 2, &to.to_be_bytes());
        }
        let at = place * 3 / 2;
        let pair = u16::from_le_bytes([self.fat()[at], self.fat()[at + 1]]);
        let pair = if cluster & 1 == 0 {
            pair & 0xF000 | to
        } else {
            pair & 0x000F | to << 4
        };
        self.put(self.shape.fat + at, &pair.to_le_bytes())
    }

    /// The clusters from one on. A chain that leads to no cluster, or back to
    /// itself, is broken.
    fn chain(&self, first: u16) -> DosResult<Vec<u16>> {
        let mut chain = Vec::new();
        let mut cluster = first;
        while !self.shape.is_end(cluster) {
            if !self.is_cluster(cluster) || chain.len() == self.shape.clusters {
                return Err(BAD_ACCESS);
            }
            chain.push(cluster);
            cluster = self.link(cluster);
        }
        Ok(chain)
    }

    /// Those of a file, which may have none.
    fn chain_of(&self, first: u16) -> DosResult<Vec<u16>> {
        if first == 0 {
            return Ok(Vec::new());
        }
        self.chain(first)
    }

    /// The clusters to read a file from, as far as there are any, and where in
    /// them it goes on when the last one leads back. Human68k follows that.
    fn walk(&self, first: u16) -> (Vec<u16>, Option<usize>) {
        let mut chain = Vec::new();
        let mut places = vec![None; usize::from(self.shape.last()) + 1];
        let mut cluster = first;
        while self.is_cluster(cluster) {
            let place = &mut places[usize::from(cluster)];
            if place.is_some() {
                return (chain, *place);
            }
            *place = Some(chain.len());
            chain.push(cluster);
            cluster = self.link(cluster);
        }
        (chain, None)
    }

    fn is_cluster(&self, cluster: u16) -> bool {
        (FIRST..=self.shape.last()).contains(&cluster)
    }

    fn free(&self) -> usize {
        (FIRST..=self.shape.last())
            .filter(|at| self.link(*at) == 0)
            .count()
    }

    /// Take the first free cluster from the one taken last on, as the end of a
    /// chain.
    fn take(&mut self) -> DosResult<u16> {
        let found = (self.next..=self.shape.last())
            .chain(FIRST..self.next)
            .find(|at| self.link(*at) == 0)
            .ok_or(DISK_FULL)?;
        self.set_link(found, self.shape.end())?;
        self.next = found;
        if let Body::Copy(_, copy) = &mut self.body {
            // What was in it before is nobody's.
            let range = self.shape.of_cluster(found);
            copy.known[sectors_of(&range, self.shape.sector)].fill(true);
        }
        Ok(found)
    }

    fn release(&mut self, clusters: &[u16]) -> DosResult {
        for cluster in clusters {
            self.set_link(*cluster, 0)?;
        }
        Ok(())
    }

    // ---- Folders ----

    /// The parts of the image a folder is in. Every call with a path comes
    /// here before it looks at the FAT or the root.
    fn parts(&self, folder: Place) -> DosResult<Vec<Range<usize>>> {
        self.ready()?;
        Ok(match folder {
            Place::Root => vec![self.shape.root.clone()],
            Place::Cluster(first) => {
                let chain = self.chain(first).map_err(|_| NO_FOLDER)?;
                let parts = chain.into_iter().map(|at| self.shape.of_cluster(at));
                let parts: Vec<_> = parts.collect();
                for part in &parts {
                    self.need(part.clone())?;
                }
                parts
            }
        })
    }

    /// The entries of a folder in their order, each with its place.
    fn list(&self, folder: Place) -> DosResult<Vec<(Name, Raw)>> {
        let mut found = Vec::new();
        'parts: for part in self.parts(folder)? {
            let table = self.get(part.clone())?;
            for (at, entry) in part.step_by(ENTRY).zip(table.as_chunks::<ENTRY>().0) {
                match entry[0] {
                    0 => break 'parts,
                    DELETED => {}
                    _ => found.extend(name_of(entry).map(|name| (name, Raw::of(at, entry)))),
                }
            }
        }
        Ok(found)
    }

    fn find(&self, folder: Place, name: &[u8]) -> DosResult<Option<Raw>> {
        let found = self.list(folder)?.into_iter();
        let mut found = found.filter(|(known, _)| same_name(known, name));
        Ok(found.next().map(|(_, raw)| raw))
    }

    fn folder(&self, path: &GuestPath) -> DosResult<Place> {
        let mut place = Place::Root;
        for name in &path.0 {
            let found = self.find(place, name)?.ok_or(NO_FOLDER)?;
            if found.attributes & FOLDER == 0 || found.first < FIRST {
                return Err(NO_FOLDER);
            }
            place = Place::Cluster(found.first);
        }
        // What is no chain is no folder either.
        self.parts(place)?;
        Ok(place)
    }

    /// Where a new entry can stand. A folder below the root grows for it.
    fn room(&mut self, folder: Place) -> DosResult<usize> {
        let parts = self.parts(folder)?;
        for part in parts {
            let table = self.get(part.clone())?;
            let mut entries = part.step_by(ENTRY).zip(table.as_chunks::<ENTRY>().0);
            if let Some((at, _)) = entries.find(|(_, entry)| matches!(entry[0], 0 | DELETED)) {
                return Ok(at);
            }
        }
        let Place::Cluster(first) = folder else {
            return Err(NO_ROOM);
        };
        let last = self.chain(first)?.pop().ok_or(NO_FOLDER)?;
        let more = self.take()?;
        let place = self.shape.of_cluster(more);
        self.put(place.start, &vec![0; place.len()])?;
        self.set_link(last, more)?;
        Ok(place.start)
    }

    /// Write an entry, its name at `at` and the rest.
    fn enter(&mut self, name: &[u8], raw: Raw) -> DosResult {
        let mut entry = [0; ENTRY];
        entry[..11].copy_from_slice(&[b' '; 11]);
        entry[..22].copy_from_slice(&name_field(name, raw.attributes));
        entry[22..24].copy_from_slice(&(raw.time as u16).to_le_bytes());
        entry[24..26].copy_from_slice(&((raw.time >> 16) as u16).to_le_bytes());
        entry[26..28].copy_from_slice(&raw.first.to_le_bytes());
        entry[28..32].copy_from_slice(&raw.size.to_le_bytes());
        self.put(raw.at, &entry)
    }

    /// Whether a folder has an entry besides `.` and `..`.
    fn is_full(&self, folder: Place) -> DosResult<bool> {
        let mut found = self.list(folder)?.into_iter();
        Ok(found.any(|(name, _)| name != b"." && name != b".."))
    }
}

impl Raw {
    fn of(at: usize, entry: &[u8]) -> Self {
        let word = |at: usize| u16::from_le_bytes([entry[at], entry[at + 1]]);
        Self {
            at,
            attributes: entry[11],
            time: u32::from(word(24)) << 16 | u32::from(word(22)),
            first: word(26),
            size: u32::from(word(30)) << 16 | u32::from(word(28)),
        }
    }
}

/// The name of an entry, or `None` for one that is no name of the guest's.
fn name_of(entry: &[u8]) -> Option<Name> {
    let mut name = entry[..8].to_vec();
    if name[0] == FIRST_E5 {
        name[0] = DELETED;
    }
    name.extend(entry[12..22].iter().take_while(|byte| **byte != 0));
    let trim = |text: &[u8]| {
        let end = text.iter().rposition(|byte| *byte != b' ');
        text[..end.map_or(0, |end| end + 1)].to_vec()
    };
    let mut name = trim(&name);
    let extension = trim(&entry[8..11]);
    if !extension.is_empty() {
        name.push(b'.');
        name.extend(extension);
    }
    let dots = name == b"." || name == b"..";
    (dots || plain_name(&name).is_ok_and(|plain| plain == name)).then_some(name)
}

/// The name and the attributes as an entry has them, 22 bytes: 8 of the name,
/// the extension, the attributes and 10 more of the name.
fn name_field(name: &[u8], attributes: u8) -> [u8; 22] {
    let dots = name == b"." || name == b"..";
    let dot = name.iter().rposition(|byte| *byte == b'.' && !dots);
    let (base, extension) = match dot {
        Some(at) => (&name[..at], &name[at + 1..]),
        None => (name, &[][..]),
    };
    let mut field = [b' '; 22];
    field[12..].fill(0);
    let (short, rest) = base.split_at(base.len().min(8));
    field[..short.len()].copy_from_slice(short);
    let rest = &rest[..rest.len().min(10)];
    field[12..12 + rest.len()].copy_from_slice(rest);
    let extension = &extension[..extension.len().min(3)];
    field[8..8 + extension.len()].copy_from_slice(extension);
    if field[0] == DELETED {
        field[0] = FIRST_E5;
    }
    field[11] = attributes;
    field
}

fn sectors_of(range: &Range<usize>, sector: usize) -> Range<usize> {
    range.start / sector..range.end.div_ceil(sector)
}

#[derive(Debug)]
pub struct DiskImage {
    store: Rc<RefCell<Store>>,
}

/// Open the host's file. Nobody else may write to it as long as it is open,
/// and nobody may read it while the guest may write.
fn open_alone(path: &Path, writable: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(writable);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const SHARE_READ: u32 = 0x1;
        options.share_mode(if writable { 0 } else { SHARE_READ });
        options.custom_flags(OPEN_REPARSE_POINT);
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(crate::vfs::PLAINLY);
    }
    let file = options.open(path)?;
    // Elsewhere this keeps only programs away that ask, such as another XNR.
    #[cfg(not(windows))]
    if writable {
        file.try_lock()?;
    } else {
        file.try_lock_shared()?;
    }
    Ok(file)
}

/// The parts of a hard disk that are for Human68k.
struct Parts {
    scsi: bool,
    /// Where each is in the file and how long it is.
    places: Vec<(u64, u64)>,
}

/// `None` for a file that is no hard disk.
fn parts_of(mut file: &File) -> std::io::Result<Option<Parts>> {
    let mut head = Vec::new();
    file.seek(SeekFrom::Start(0))?;
    file.take(0x900).read_to_end(&mut head)?;
    let scsi = head.starts_with(b"X68SCSI");
    let (table, unit) = if scsi { (0x800, 1024) } else { (0x400, 256) };
    let Some(table) = head.get(table..table + 0x100) else {
        return Ok(None);
    };
    if !table.starts_with(b"X68K") {
        return Ok(None);
    }
    let long = |entry: &[u8], at: usize| {
        u64::from(u32::from_be_bytes([
            entry[at],
            entry[at + 1],
            entry[at + 2],
            entry[at + 3],
        ]))
    };
    let parts = table[16..].as_chunks::<16>().0.iter();
    // The first byte of where it starts is 1 for a part that is not to be used.
    let used = parts.filter(|entry| entry.starts_with(b"Human68k") && entry[8] != 1);
    let places = used.map(|entry| ((long(entry, 8) & 0xFF_FFFF) * unit, long(entry, 12) * unit));
    let places = places.collect();
    Ok(Some(Parts { scsi, places }))
}

fn refused() -> std::io::Error {
    std::io::Error::from(std::io::ErrorKind::InvalidInput)
}

impl DiskImage {
    /// The first disk of [`DiskImage::open_all`].
    pub fn new(path: &Path, writable: bool) -> std::io::Result<Self> {
        let mut disks = Self::open_all(path, writable)?;
        if disks.is_empty() {
            return Err(refused());
        }
        Ok(disks.swap_remove(0))
    }

    /// The image must be a formatted 2HD disk, or a hard disk whose parts are
    /// formatted, and no link. Each part of a hard disk is a disk of its own.
    pub fn open_all(path: &Path, writable: bool) -> std::io::Result<Vec<Self>> {
        if !fs::symlink_metadata(path)?.is_file() {
            return Err(refused());
        }
        let file = open_alone(path, writable)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(refused());
        }
        let length = metadata.len();
        let file = Rc::new(file);
        if length == SIZE as u64 {
            let disk = Self::of_part(file, 0, SIZE, Shape::floppy(), writable, None)?;
            return Ok(vec![disk]);
        }
        let parts = parts_of(&file)?.filter(|parts| !parts.places.is_empty());
        let Parts { scsi, places } = parts.ok_or_else(refused)?;
        let mut disks = Vec::new();
        for (number, (start, size)) in (0..).zip(places) {
            let mut head = [0; 0x22];
            let mut source = &*file;
            source.seek(SeekFrom::Start(start))?;
            source.read_exact(&mut head)?;
            let table = head[0x12..].try_into().map_err(|_| refused())?;
            let shape = Shape::of_table(table).map_err(|_| refused())?;
            // What the file has not is not there, and nothing is outside the
            // part.
            let there = usize::try_from(size.min(length - start)).map_err(|_| refused())?;
            let whole = shape.sectors.checked_mul(shape.sector);
            if whole.is_none_or(|whole| whole as u64 > size) || shape.data > there {
                return Err(refused());
            }
            let there = there.min(shape.sectors * shape.sector);
            let part = Rc::clone(&file);
            disks.push(Self::of_part(
                part,
                start,
                there,
                shape,
                writable,
                Some((number, scsi)),
            )?);
        }
        Ok(disks)
    }

    fn of_part(
        file: Rc<File>,
        start: u64,
        size: usize,
        shape: Shape,
        writable: bool,
        hard: Option<(u8, bool)>,
    ) -> std::io::Result<Self> {
        let part = Part::new(file, start, size, &shape)?;
        if part.fat[0] != shape.media {
            return Err(refused());
        }
        Ok(Self {
            store: Rc::new(RefCell::new(Store {
                shape,
                body: Body::Part(part),
                hard,
                writable,
                next: FIRST,
                in_use: false,
                links: Cell::new(0),
            })),
        })
    }

    /// A disk that a driver of the guest has. Nothing of it is known yet.
    pub fn of_driver(shape: Shape) -> Self {
        let copy = Copy {
            known: vec![false; shape.sectors],
            changed: BTreeSet::new(),
        };
        Self {
            store: Rc::new(RefCell::new(Store {
                body: Body::Copy(vec![0; shape.sectors * shape.sector], copy),
                shape,
                hard: None,
                writable: true,
                next: FIRST,
                in_use: false,
                links: Cell::new(0),
            })),
        }
    }

    /// Which part of a hard disk it is, from 0, if it is one.
    pub fn hard(&self) -> Option<u8> {
        self.store.borrow().hard.map(|(part, _)| part)
    }

    /// Whether it is on a SCSI disk.
    pub fn scsi(&self) -> bool {
        self.store.borrow().hard.is_some_and(|(_, scsi)| scsi)
    }

    /// Total byte length of the underlying SCSI disk image file.
    pub fn raw_scsi_len(&self) -> Option<u64> {
        let store = self.store.borrow();
        if !store.hard.is_some_and(|(_, scsi)| scsi) {
            return None;
        }
        let Body::Part(part) = &store.body else {
            return None;
        };
        part.file.metadata().ok().map(|meta| meta.len())
    }

    /// Read raw bytes from the underlying SCSI disk image file (for IOCS `_SCSIDRV`).
    pub fn raw_scsi_read(&self, offset: u64, out: &mut [u8]) -> DosResult {
        let store = self.store.borrow();
        if !store.hard.is_some_and(|(_, scsi)| scsi) {
            return Err(BAD_ACCESS);
        }
        let Body::Part(part) = &store.body else {
            return Err(BAD_ACCESS);
        };
        let mut file = &*part.file;
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(out))
            .map_err(|_| BAD_ACCESS)
    }

    /// Write raw bytes to the underlying SCSI disk image file (for IOCS `_SCSIDRV`).
    pub fn raw_scsi_write(&self, offset: u64, data: &[u8]) -> DosResult {
        let mut store = self.store.borrow_mut();
        store.writable()?;
        if !store.hard.is_some_and(|(_, scsi)| scsi) {
            return Err(BAD_ACCESS);
        }
        let fat_at = store.shape.fat;
        let Body::Part(part) = &mut store.body else {
            return Err(BAD_ACCESS);
        };
        for (known, _) in part.pages.get_mut() {
            *known = usize::MAX;
        }
        let mut file = &*part.file;
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.write_all(data))
            .map_err(|_| BAD_ACCESS)?;
        let mut fat = std::mem::take(&mut part.fat);
        let _ = part.load(fat_at, &mut fat);
        part.fat = fat;
        store.links_changed();
        Ok(())
    }

    pub fn shape(&self) -> Shape {
        self.store.borrow().shape.clone()
    }

    // ---- The disk of a driver ----

    pub fn is_copy(&self) -> bool {
        matches!(self.store.borrow().body, Body::Copy(..))
    }

    /// The driver says that another disk is there, or a sector was not
    /// written: what is here is worth nothing.
    pub fn forget(&self) {
        let mut store = self.store.borrow_mut();
        store.links_changed();
        if let Body::Copy(_, copy) = &mut store.body {
            copy.known.fill(false);
            copy.changed.clear();
        }
    }

    /// A sector has come.
    pub fn fill(&self, sector: usize, data: &[u8]) {
        let store = &mut *self.store.borrow_mut();
        store.links_changed();
        let size = store.shape.sector;
        let at = sector * size;
        if let Body::Copy(bytes, copy) = &mut store.body {
            if let Some(place) = bytes.get_mut(at..at + size) {
                place.copy_from_slice(&data[..size]);
                copy.known[sector] = true;
            }
        }
    }

    /// The first sector that has to go to the driver, and what is in it.
    pub fn next_change(&self) -> Option<(usize, Vec<u8>)> {
        let store = self.store.borrow();
        let Body::Copy(bytes, copy) = &store.body else {
            return None;
        };
        let sector = *copy.changed.first()?;
        let at = sector * store.shape.sector;
        Some((sector, bytes[at..at + store.shape.sector].to_vec()))
    }

    /// The driver has it.
    pub fn is_written(&self, sector: usize) {
        if let Body::Copy(_, copy) = &mut self.store.borrow_mut().body {
            copy.changed.remove(&sector);
        }
    }

    /// Whether a file can be a disk image: it has the size of a 2HD disk, or
    /// starts as a hard disk does.
    pub fn is_one(path: &Path) -> bool {
        let Ok(metadata) = fs::symlink_metadata(path) else {
            return false;
        };
        // One that another program has open shows itself at a run.
        let hard = || match open_alone(path, false) {
            Ok(file) => matches!(parts_of(&file), Ok(Some(parts)) if !parts.places.is_empty()),
            Err(_) => true,
        };
        metadata.is_file() && (metadata.len() == SIZE as u64 || hard())
    }

    pub fn writable(&self) -> bool {
        self.store.borrow().writable
    }

    pub fn in_use(&self) -> bool {
        self.store.borrow().in_use
    }

    pub fn use_it(&self) {
        self.store.borrow_mut().in_use = true;
    }

    pub fn free(&self) -> DosResult<usize> {
        let store = self.store.borrow();
        store.ready()?;
        Ok(store.free())
    }

    /// Sectors as they stand on the disk. Not all may be there.
    pub fn sectors(&self, first: usize, count: usize) -> DosResult<Vec<u8>> {
        let store = self.store.borrow();
        let place = |sector: Option<usize>| sector?.checked_mul(store.shape.sector);
        let range = place(Some(first)).zip(place(first.checked_add(count)));
        let range = range.map(|(from, to)| from..to).ok_or(BAD_ACCESS)?;
        // Before there is room for them.
        if first + count > store.shape.sectors {
            return Err(BAD_ACCESS);
        }
        store.get(range)
    }

    pub fn write_sectors(&self, first: usize, data: &[u8]) -> DosResult {
        let mut store = self.store.borrow_mut();
        let at = first.checked_mul(store.shape.sector).ok_or(BAD_ACCESS)?;
        store.put(at, data)
    }

    /// Which file an entry is, among those of all drives.
    fn identity(&self, at: usize) -> (u64, u64) {
        (Rc::as_ptr(&self.store) as u64 | 1 << 63, at as u64)
    }

    pub fn identity_at(&self, path: &GuestPath, name: &[u8]) -> DosResult<(u64, u64)> {
        let store = self.store.borrow();
        let found = store.find(store.folder(path)?, name)?.ok_or(NO_FILE)?;
        Ok(self.identity(found.at))
    }

    /// Where a file or folder is: its runs of sectors, each the first and how many.
    pub fn runs(&self, path: &GuestPath, name: &[u8]) -> DosResult<Vec<(u32, u32)>> {
        let store = self.store.borrow();
        let found = store.find(store.folder(path)?, name)?.ok_or(NO_FILE)?;
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for cluster in store.walk(found.first).0 {
            let sector = (store.shape.of_cluster(cluster).start / store.shape.sector) as u32;
            let size = store.shape.cluster as u32;
            match runs.last_mut() {
                Some((first, count)) if *first + *count == sector => *count += size,
                _ => runs.push((sector, size)),
            }
        }
        Ok(runs)
    }

    pub fn exists_folder(&self, path: &GuestPath) -> bool {
        self.store.borrow().folder(path).is_ok()
    }

    fn entry(name: Name, raw: Raw) -> Entry {
        Entry {
            name,
            attributes: raw.attributes,
            time: raw.time,
            size: raw.size,
        }
    }

    pub fn stat(&self, path: &GuestPath, name: &[u8]) -> DosResult<Entry> {
        let store = self.store.borrow();
        let found = store.find(store.folder(path)?, name)?.ok_or(NO_FILE)?;
        Ok(Self::entry(name.to_vec(), found))
    }

    /// The entries of a folder in the order of the disk.
    pub fn entries(&self, path: &GuestPath) -> DosResult<Vec<Entry>> {
        let store = self.store.borrow();
        let found = store.list(store.folder(path)?)?.into_iter();
        Ok(found.map(|(name, raw)| Self::entry(name, raw)).collect())
    }

    pub fn open(
        &self,
        path: &GuestPath,
        name: &[u8],
        write: bool,
        create: Create,
        now: u32,
    ) -> DosResult<ImageFile> {
        let mut store = self.store.borrow_mut();
        let folder = store.folder(path)?;
        let found = store.find(folder, name)?;
        match (&found, create) {
            (Some(_), Create::New) => return Err(FILE_EXISTS),
            (Some(raw), Create::Always) if raw.attributes & (FOLDER | VOLUME) != 0 => {
                return Err(READ_ONLY)
            }
            (Some(raw), _) if raw.attributes & (FOLDER | VOLUME) != 0 => return Err(IS_FOLDER),
            (None, Create::No) => return Err(NO_FILE),
            _ => {}
        }
        let write = write || create != Create::No;
        if write {
            store.writable()?;
        }
        let raw = match found {
            Some(raw) if write && raw.attributes & READ_ONLY_FILE != 0 => return Err(READ_ONLY),
            Some(raw) if create == Create::No => raw,
            found => {
                // The old one goes first, with its entry before its clusters:
                // a host that is stopped in between leaves clusters that nobody
                // has, and not two files in one. The new one has the first
                // entry that is free, which need not be that of the old one.
                if let Some(old) = found {
                    let chain = store.chain_of(old.first)?;
                    store.put(old.at, &[DELETED])?;
                    store.release(&chain)?;
                }
                let raw = Raw {
                    at: store.room(folder)?,
                    attributes: ARCHIVE,
                    time: now,
                    first: store.take()?,
                    size: 0,
                };
                store.enter(name, raw)?;
                raw
            }
        };
        Ok(self.opened(path, name, raw))
    }

    fn opened(&self, path: &GuestPath, name: &[u8], raw: Raw) -> ImageFile {
        ImageFile {
            store: self.store.clone(),
            identity: self.identity(raw.at),
            folder: path.clone(),
            name: Some(name.to_vec()),
            raw,
            stands: 0,
            clusters: Known::default(),
        }
    }

    /// Make the name of the disk, an entry with no cluster.
    pub fn make_volume(
        &self,
        path: &GuestPath,
        name: &[u8],
        bits: u8,
        now: u32,
    ) -> DosResult<ImageFile> {
        let mut store = self.store.borrow_mut();
        let folder = store.folder(path)?;
        if store.find(folder, name)?.is_some() {
            return Err(BAD_ACCESS);
        }
        store.writable()?;
        let raw = Raw {
            at: store.room(folder)?,
            attributes: bits,
            time: now,
            first: 0,
            size: 0,
        };
        store.enter(name, raw)?;
        Ok(self.opened(path, name, raw))
    }

    pub fn make_folder(&self, path: &GuestPath, name: &[u8], now: u32) -> DosResult {
        let mut store = self.store.borrow_mut();
        let folder = store.folder(path)?;
        if store.find(folder, name)?.is_some() {
            return Err(FOLDER_EXISTS);
        }
        store.writable()?;
        let at = store.room(folder)?;
        let first = store.take()?;
        let place = store.shape.of_cluster(first);
        let start = place.start;
        store.put(start, &vec![0; place.len()])?;
        store.in_use = true;
        let raw = Raw {
            at,
            attributes: FOLDER,
            time: now,
            first,
            size: 0,
        };
        store.enter(b".", Raw { at: start, ..raw })?;
        let above = match folder {
            Place::Root => 0,
            Place::Cluster(first) => first,
        };
        let up = Raw {
            at: start + ENTRY,
            first: above,
            ..raw
        };
        store.enter(b"..", up)?;
        store.enter(name, raw)
    }

    pub fn remove_folder(&self, path: &GuestPath, name: &[u8]) -> DosResult {
        let mut store = self.store.borrow_mut();
        let found = store.find(store.folder(path)?, name)?.ok_or(NO_FILE)?;
        if found.attributes & FOLDER == 0 {
            return Err(NO_FOLDER);
        }
        store.writable()?;
        if store.is_full(Place::Cluster(found.first))? {
            return Err(NOT_EMPTY);
        }
        let chain = store.chain(found.first)?;
        store.put(found.at, &[DELETED])?;
        store.release(&chain)
    }

    pub fn delete(&self, path: &GuestPath, name: &[u8]) -> DosResult {
        let mut store = self.store.borrow_mut();
        let found = store.find(store.folder(path)?, name)?.ok_or(NO_FILE)?;
        if found.attributes & (FOLDER | VOLUME | READ_ONLY_FILE) != 0 {
            return Err(READ_ONLY);
        }
        store.writable()?;
        let chain = store.chain_of(found.first)?;
        store.put(found.at, &[DELETED])?;
        store.release(&chain)
    }

    pub fn rename(&self, from: (&GuestPath, &[u8]), to: (&GuestPath, &[u8])) -> DosResult {
        let mut store = self.store.borrow_mut();
        let source = store.folder(from.0)?;
        let found = store.find(source, from.1)?.ok_or(NO_FILE)?;
        let is_folder = found.attributes & FOLDER != 0;
        if !is_folder && found.attributes & READ_ONLY_FILE != 0 {
            return Err(READ_ONLY);
        }
        let target = store.folder(to.0)?;
        // Human68k does not move a folder into another.
        if is_folder && source != target {
            return Err(READ_ONLY);
        }
        if let Some(there) = store.find(target, to.1)? {
            return if there.at == found.at {
                Ok(())
            } else {
                Err(NAME_TAKEN)
            };
        }
        store.writable()?;
        if source == target {
            return store.enter(to.1, found);
        }
        let at = store.room(target)?;
        store.enter(to.1, Raw { at, ..found })?;
        store.put(found.at, &[DELETED])
    }

    pub fn set_attributes(&self, path: &GuestPath, name: &[u8], bits: u8) -> DosResult {
        let mut store = self.store.borrow_mut();
        let found = store.find(store.folder(path)?, name)?.ok_or(NO_FILE)?;
        store.put(found.at + 11, &[bits])
    }
}

/// A file of an image that the guest has open.
///
/// It has its own first cluster and size, as each opening has on Human68k. The
/// entry of the file gets them at the close.
#[derive(Debug)]
pub struct ImageFile {
    store: Rc<RefCell<Store>>,
    identity: (u64, u64),
    folder: GuestPath,
    /// `None` once the guest deleted it.
    name: Option<Name>,
    raw: Raw,
    stands: u32,
    clusters: Known,
}

/// The clusters of a file as they were found last. A file of 60,000 clusters
/// that is read by bytes would else be followed from its first one each time.
#[derive(Debug, Default)]
struct Known {
    /// The state of the FAT it was then, and the first cluster.
    of: Option<(u64, u16)>,
    chain: Vec<u16>,
    /// Where in them it goes on, when the last one leads back.
    back: Option<usize>,
}

impl Known {
    fn find(&mut self, store: &Store, first: u16) {
        let of = Some((store.links.get(), first));
        if self.of != of {
            (self.chain, self.back) = store.walk(first);
            self.of = of;
        }
    }

    /// The clusters to write to. A broken chain has none.
    fn find_whole(&mut self, store: &Store, first: u16) -> DosResult {
        self.find(store, first);
        let ends = match self.chain.last() {
            None => first == 0 || store.shape.is_end(first),
            Some(last) => self.back.is_none() && store.shape.is_end(store.link(*last)),
        };
        if ends {
            Ok(())
        } else {
            Err(BAD_ACCESS)
        }
    }
}

impl ImageFile {
    pub fn identity(&self) -> Option<(u64, u64)> {
        self.name.as_ref().map(|_| self.identity)
    }

    pub fn drive(&self) -> u8 {
        self.folder.1
    }

    pub fn place(&self) -> Option<(&GuestPath, &Name)> {
        self.name.as_ref().map(|name| (&self.folder, name))
    }

    /// The guest gave it, or a folder above it, another name.
    pub fn settle(&mut self, drive: &DiskImage, folder: GuestPath, name: Name) {
        if let Ok((volume, at)) = drive.identity_at(&folder, &name) {
            self.identity = (volume, at);
            self.raw.at = at as usize;
        }
        self.folder = folder;
        self.name = Some(name);
    }

    /// The guest deleted it. Human68k goes on reading the clusters it had.
    pub fn forget_name(&mut self) {
        self.name = None;
    }

    pub fn stands(&self) -> u64 {
        u64::from(self.stands)
    }

    pub fn modified(&self) -> u32 {
        self.raw.time
    }

    /// Put its size, first cluster and time in its entry.
    pub fn set_modified(&mut self, time: u32) -> DosResult {
        self.raw.time = time;
        if self.name.is_none() {
            return Ok(());
        }
        let mut rest = [0; 10];
        rest[..2].copy_from_slice(&(time as u16).to_le_bytes());
        rest[2..4].copy_from_slice(&((time >> 16) as u16).to_le_bytes());
        rest[4..6].copy_from_slice(&self.raw.first.to_le_bytes());
        rest[6..].copy_from_slice(&self.raw.size.to_le_bytes());
        self.store.borrow_mut().put(self.raw.at + 22, &rest)
    }

    /// Where the clusters end before the file does, what there is comes first,
    /// and the error with the next call.
    pub fn read(&mut self, buffer: &mut [u8]) -> DosResult<usize> {
        let left = self.raw.size.saturating_sub(self.stands) as usize;
        let count = left.min(buffer.len());
        if count == 0 {
            return Ok(0);
        }
        let store = self.store.borrow();
        store.ready()?;
        let size = store.shape.cluster_bytes();
        self.clusters.find(&store, self.raw.first);
        let Known { chain, back, .. } = &self.clusters;
        let mut done = 0;
        while done < count {
            let at = self.stands as usize + done;
            let index = at / size;
            let cluster = match (chain.get(index), back) {
                (Some(cluster), _) => *cluster,
                (None, Some(back)) => chain[*back + (index - back) % (chain.len() - back)],
                (None, None) if done == 0 => return Err(BAD_ACCESS),
                (None, None) => break,
            };
            // Those that follow on the disk are read at once.
            let more = chain.get(index..).unwrap_or_default().windows(2);
            let more = more.take_while(|pair| pair[1] == pair[0] + 1).count();
            let part = (count - done).min((more + 1) * size - at % size);
            let from = store.shape.of_cluster(cluster).start + at % size;
            store.read(from, &mut buffer[done..done + part])?;
            done += part;
        }
        self.stands += done as u32;
        Ok(done)
    }

    /// As much as there is room for. A cluster that gets full has the next one
    /// taken at once.
    pub fn write(&mut self, data: &[u8]) -> DosResult<usize> {
        let mut store = self.store.borrow_mut();
        store.writable()?;
        if self.name.is_none() {
            return Err(BAD_ACCESS);
        }
        store.ready()?;
        let size = store.shape.cluster_bytes();
        self.clusters.find_whole(&store, self.raw.first)?;
        let mut done = 0;
        while done < data.len() {
            let at = self.stands as usize;
            let part = (data.len() - done).min(size - at % size);
            // A file has no byte at 4 GB, though a disk can have room for it.
            let Some(stands) = self.stands.checked_add(part as u32) else {
                break;
            };
            let cluster = match self.clusters.chain.get(at / size) {
                Some(cluster) => *cluster,
                None if at / size > self.clusters.chain.len() => return Err(BAD_ACCESS),
                None => match grow(&mut store, &mut self.clusters, &mut self.raw.first)? {
                    Some(cluster) => cluster,
                    None => break,
                },
            };
            let place = store.shape.of_cluster(cluster).start + at % size;
            store.put(place, &data[done..done + part])?;
            store.in_use = true;
            done += part;
            self.stands = stands;
            self.raw.size = self.raw.size.max(self.stands);
            if self.stands as usize == self.clusters.chain.len() * size {
                grow(&mut store, &mut self.clusters, &mut self.raw.first)?;
            }
        }
        Ok(done)
    }

    /// End the file at its place. The cluster its place is in stays.
    pub fn truncate_here(&mut self) -> DosResult {
        let mut store = self.store.borrow_mut();
        store.writable()?;
        if self.name.is_none() {
            return Err(BAD_ACCESS);
        }
        store.ready()?;
        let chain = store.chain_of(self.raw.first)?;
        let kept = (self.stands as usize / store.shape.cluster_bytes() + 1).min(chain.len());
        if let Some(last) = chain[..kept].last() {
            let end = store.shape.end();
            store.set_link(*last, end)?;
        }
        store.release(&chain[kept..])?;
        self.raw.size = self.stands;
        Ok(())
    }

    pub fn seek(&mut self, offset: i32, from: u16) -> DosResult<u32> {
        let base = match from {
            0 => 0,
            1 => self.stands,
            2 => self.raw.size,
            _ => return Err(BAD_PARAMETER),
        };
        let to = i64::from(base) + i64::from(offset);
        if !(0..=i64::from(self.raw.size)).contains(&to) {
            return Err(CANNOT_SEEK);
        }
        self.stands = to as u32;
        Ok(self.stands)
    }
}

/// One cluster more at the end of a chain, or `None` when the disk is full.
fn grow(store: &mut Store, known: &mut Known, first: &mut u16) -> DosResult<Option<u16>> {
    let more = match store.take() {
        Ok(more) => more,
        Err(DISK_FULL) => return Ok(None),
        Err(code) => return Err(code),
    };
    match known.chain.last() {
        Some(last) => store.set_link(*last, more)?,
        None => *first = more,
    }
    known.chain.push(more);
    known.of = Some((store.links.get(), *first));
    Ok(Some(more))
}

/// A formatted disk with nothing on it.
#[cfg(test)]
pub(crate) fn blank_disk() -> Vec<u8> {
    let mut disk = vec![0; SIZE];
    for fat in [SECTOR, 3 * SECTOR] {
        disk[fat..fat + 3].copy_from_slice(&[FAT_ID, 0xFF, 0xFF]);
    }
    disk
}

/// A hard disk of parts with nothing on them, each of so many sectors, as
/// FORMAT.X lays them out. A cluster has one sector on SASI, and 4 on SCSI.
#[cfg(test)]
pub(crate) fn blank_hard_disk(scsi: bool, parts: &[u16]) -> Vec<u8> {
    let (table, first, unit, cluster) = if scsi {
        (0x800, 0x8000, 1024, 4)
    } else {
        (0x400, 0x2100, 256, 1)
    };
    let mut disk = vec![0; first];
    if scsi {
        disk[..8].copy_from_slice(b"X68SCSI1");
    }
    disk[table..table + 4].copy_from_slice(b"X68K");
    for (number, sectors) in parts.iter().enumerate() {
        let sectors_in = usize::from(*sectors);
        let entry = table + 16 + number * 16;
        disk[entry..entry + 8].copy_from_slice(b"Human68k");
        let places = [disk.len() / unit, sectors_in * SECTOR / unit];
        for (at, place) in places.into_iter().enumerate() {
            let at = entry + 8 + at * 4;
            disk[at..at + 4].copy_from_slice(&(place as u32).to_be_bytes());
        }
        let wide = sectors_in / cluster > MOST_NARROW;
        let bits = if wide { 16 } else { 12 };
        let mut fat = 1;
        while ((sectors_in - 17 - 2 * fat) / cluster + 2) * bits > fat * SECTOR * 8 {
            fat += 1;
        }
        let mut part = vec![0; sectors_in * SECTOR];
        part[0x12..0x1A].copy_from_slice(&[4, 0, cluster as u8, 2, 0, 1, 2, 0]);
        part[0x1A..0x1C].copy_from_slice(&sectors.to_be_bytes());
        part[0x1C..0x1E].copy_from_slice(&[0xF8, fat as u8]);
        for at in [SECTOR, SECTOR + fat * SECTOR] {
            let used = if wide { 4 } else { 3 };
            part[at..at + used].copy_from_slice(&[0xF8, 0xFF, 0xFF, 0xFF][..used]);
        }
        disk.extend(part);
    }
    disk
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disk of the host for one test, which goes at the end.
    struct Host(std::path::PathBuf);

    impl Host {
        fn new(name: &str, disk: &[u8]) -> Self {
            let name = format!("xnr-image-{name}-{}.xdf", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::write(&path, disk).unwrap();
            Self(path)
        }

        fn open(&self, writable: bool) -> DiskImage {
            // Another test that starts a program can keep the lock of a disk
            // that is closed for a moment: until its child is that program,
            // it has every file of this process.
            #[cfg(not(windows))]
            for _ in 0..1000 {
                if let Ok(disk) = DiskImage::new(&self.0, writable) {
                    return disk;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            DiskImage::new(&self.0, writable).unwrap()
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn root() -> GuestPath {
        GuestPath::default()
    }

    fn make(disk: &DiskImage, name: &[u8], data: &[u8]) {
        let mut file = disk.open(&root(), name, true, Create::New, 1).unwrap();
        assert_eq!(file.write(data), Ok(data.len()));
        file.set_modified(2).unwrap();
    }

    #[test]
    fn only_a_formatted_disk_is_taken() {
        for (name, disk) in [
            ("short", blank_disk()[1..].to_vec()),
            ("long", [blank_disk(), vec![0]].concat()),
            ("raw", vec![0; SIZE]),
        ] {
            let host = Host::new(name, &disk);
            assert!(DiskImage::new(&host.0, true).is_err(), "{name}");
        }
        assert!(DiskImage::new(&std::env::temp_dir(), false).is_err());
    }

    #[test]
    fn only_a_formatted_hard_disk_is_taken() {
        let good = blank_hard_disk(false, &[200, 5000]);
        let with = |at: usize, bytes: &[u8]| {
            let mut disk = good.clone();
            disk[at..at + bytes.len()].copy_from_slice(bytes);
            disk
        };
        let second = 0x2100 + 200 * SECTOR;
        for (name, disk) in [
            ("hd-table", with(0x400, b"X68J")),
            ("hd-none", with(0x410, &[0; 32])),
            ("hd-outside", with(0x428, &[0, 0xFF, 0xFF, 0xFF])),
            // A part with a disk that is longer than the part.
            ("hd-small", with(0x42C, &[0, 0, 1, 0])),
            ("hd-sector", with(second + 0x12, &[2, 1])),
            ("hd-cluster", with(second + 0x14, &[3])),
            ("hd-fats", with(second + 0x15, &[0])),
            ("hd-fat", with(second + 0x1D, &[9])),
            ("hd-media", with(second + SECTOR, &[0])),
            ("hd-short", good[..second + SECTOR].to_vec()),
            // 32-bit sector count set to u32::MAX (sectors16 == 0).
            (
                "hd-huge-sectors",
                with(second + 0x1A, &[0, 0, 0xF8, 1, 0xFF, 0xFF, 0xFF, 0xFF]),
            ),
        ] {
            let host = Host::new(name, &disk);
            assert!(DiskImage::open_all(&host.0, true).is_err(), "{name}");
        }
        // One that is not to be used has no drive.
        let host = Host::new("hd-unused", &with(0x418, &[1]));
        let disks = DiskImage::open_all(&host.0, true).unwrap();
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0].shape().sectors, 5000);
    }

    #[test]
    fn each_part_of_a_hard_disk_is_a_disk() {
        for (name, scsi) in [("sasi", false), ("scsi", true)] {
            let blank = blank_hard_disk(scsi, &[300, 40000, 200]);
            let host = Host::new(name, &blank);
            assert!(DiskImage::is_one(&host.0));
            let disks = DiskImage::open_all(&host.0, true).unwrap();
            let wide: Vec<_> = disks.iter().map(|disk| disk.shape().wide).collect();
            assert_eq!(wide, [false, true, false]);
            let data: Vec<u8> = (0..300_000u32).map(|at| (at * 7 / 5) as u8).collect();
            make(&disks[1], b"A.TXT", &data);
            // By bytes, and from two files in turn.
            make(&disks[1], b"B.TXT", b"");
            let open = |name| disks[1].open(&root(), name, true, Create::No, 0).unwrap();
            let (mut from, mut to) = (open(&b"A.TXT"[..]), open(b"B.TXT"));
            let mut byte = [0; 7];
            while let Ok(count @ 1..) = from.read(&mut byte) {
                assert_eq!(to.write(&byte[..count]), Ok(count));
            }
            to.set_modified(1).unwrap();
            assert_eq!(disks[1].write_sectors(40000, &[1; SECTOR]), Err(BAD_ACCESS));
            drop((from, to, disks));
            let disks = DiskImage::open_all(&host.0, false).unwrap();
            for name in [&b"A.TXT"[..], b"B.TXT"] {
                let mut file = disks[1].open(&root(), name, false, Create::No, 0).unwrap();
                let mut back = vec![0; 300_001];
                assert_eq!(file.read(&mut back), Ok(300_000));
                assert!(back[..300_000] == data);
            }
            drop(disks);
            // The parts beside it are as they were.
            let now = fs::read(&host.0).unwrap();
            let first = if scsi { 0x8000 } else { 0x2100 };
            let part = first + 300 * SECTOR..first + 40300 * SECTOR;
            assert!(now[..part.start] == blank[..part.start]);
            assert!(now[part.end..] == blank[part.end..]);
        }
    }

    #[test]
    fn what_is_written_is_in_the_file_of_the_host() {
        let host = Host::new("kept", &blank_disk());
        let disk = host.open(true);
        let data: Vec<u8> = (0..5000u32).map(|at| at as u8).collect();
        make(&disk, b"A.TXT", &data);
        disk.make_folder(&root(), b"SUB", 3).unwrap();
        drop(disk);
        let disk = host.open(false);
        let mut file = disk.open(&root(), b"a.txt", false, Create::No, 0).unwrap();
        let mut back = vec![0; 6000];
        assert_eq!(file.read(&mut back), Ok(5000));
        assert_eq!(back[..5000], data);
        assert!(disk.exists_folder(&root().join(b"SUB")));
    }

    #[test]
    fn a_disk_to_read_is_never_changed() {
        let host = Host::new("protected", &blank_disk());
        make(&host.open(true), b"A.TXT", b"text");
        let before = fs::read(&host.0).unwrap();
        let disk = host.open(false);
        let (top, name) = (root(), &b"A.TXT"[..]);
        let refused = Err(READ_ONLY);
        assert_eq!(disk.delete(&top, name), refused);
        assert_eq!(disk.rename((&top, name), (&top, b"B.TXT")), refused);
        assert_eq!(disk.set_attributes(&top, name, 1), refused);
        assert_eq!(disk.make_folder(&top, b"SUB", 0), refused);
        assert_eq!(disk.write_sectors(20, &[1; SECTOR]), refused);
        assert!(disk.make_volume(&top, b"VOL", VOLUME, 0).is_err());
        for create in [Create::Always, Create::No] {
            assert_eq!(
                disk.open(&top, name, true, create, 0).err(),
                Some(READ_ONLY)
            );
        }
        let new = disk.open(&top, b"C.TXT", true, Create::New, 0);
        assert_eq!(new.err(), Some(READ_ONLY));
        assert_eq!(fs::read(&host.0).unwrap(), before);
    }

    #[test]
    fn nobody_else_has_a_disk_that_is_written() {
        let host = Host::new("alone", &blank_disk());
        let disk = host.open(true);
        assert!(DiskImage::new(&host.0, false).is_err());
        // Elsewhere only those who ask are kept away.
        #[cfg(windows)]
        assert!(fs::write(&host.0, b"x").is_err());
        drop(disk);
        let _one = host.open(false);
        let _two = host.open(false);
        assert!(DiskImage::new(&host.0, true).is_err());
    }

    #[test]
    fn sectors_outside_the_disk_are_not_there() {
        let host = Host::new("outside", &blank_disk());
        let disk = host.open(true);
        assert!(disk.sectors(SECTORS - 1, 1).is_ok());
        for (first, count) in [
            (SECTORS, 1),
            (SECTORS - 1, 2),
            (0, usize::MAX),
            (usize::MAX, 1),
        ] {
            assert!(disk.sectors(first, count).is_err());
        }
        assert!(disk.write_sectors(SECTORS, &[0; SECTOR]).is_err());
        assert!(disk.write_sectors(usize::MAX, &[0; SECTOR]).is_err());
    }

    /// A chain that comes back to itself or leads outside ends each call with
    /// an error, also when what names it is an entry the guest made up.
    #[test]
    fn a_broken_chain_is_an_error() {
        let host = Host::new("broken", &blank_disk());
        let disk = host.open(true);
        make(&disk, b"A.TXT", &[7; 3000]);
        for link in [2, 3, 1, 0xFF0, Shape::floppy().last() + 1, 0] {
            disk.store.borrow_mut().set_link(3, link).unwrap();
            let mut file = disk.open(&root(), b"A.TXT", true, Create::No, 0).unwrap();
            // 2 and 3 lead back, so that the file never ends too soon.
            let there = if link == 2 || link == 3 { 3000 } else { 2048 };
            assert_eq!(file.read(&mut [0; 4000]), Ok(there), "{link}");
            let rest = if there == 3000 {
                Ok(0)
            } else {
                Err(BAD_ACCESS)
            };
            assert_eq!(file.read(&mut [0; 4000]), rest, "{link}");
            assert_eq!(file.write(b"x"), Err(BAD_ACCESS), "{link}");
            assert_eq!(file.truncate_here(), Err(BAD_ACCESS), "{link}");
            assert_eq!(disk.delete(&root(), b"A.TXT"), Err(BAD_ACCESS), "{link}");
        }
        // A folder in itself is as deep as a path can be, and no deeper.
        disk.make_folder(&root(), b"SUB", 0).unwrap();
        let place = disk.store.borrow().folder(&root().join(b"SUB")).unwrap();
        let Place::Cluster(first) = place else {
            panic!("a folder has a cluster");
        };
        disk.store.borrow_mut().set_link(first, first).unwrap();
        assert!(!disk.exists_folder(&root().join(b"SUB")));
        assert_eq!(disk.remove_folder(&root(), b"SUB"), Err(NO_FOLDER));
        assert_eq!(
            disk.make_folder(&root().join(b"SUB"), b"X", 0),
            Err(NO_FOLDER)
        );
    }

    /// Disks of noise: no call panics or goes on for ever, and nothing is
    /// written outside the disk.
    #[test]
    fn noise_is_only_noise() {
        let mut seed = 0x1234_5678_u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for (name, blank) in [
            ("noise", blank_disk()),
            ("noise-sasi", blank_hard_disk(false, &[5000])),
            ("noise-scsi", blank_hard_disk(true, &[600])),
        ] {
            let host = Host::new(name, &blank);
            noise(&host, &mut random);
            assert_eq!(fs::read(&host.0).unwrap().len(), blank.len());
        }
    }

    fn noise(host: &Host, random: &mut dyn FnMut() -> u32) {
        let disk = host.open(true);
        let shape = disk.shape();
        let clean = disk.sectors(0, shape.data / SECTOR + 24).unwrap();
        for round in 0..60 {
            {
                let mut store = disk.store.borrow_mut();
                store.put(0, &clean).unwrap();
                store.next = FIRST;
            }
            for (index, name) in [&b"A.TXT"[..], b"B.TXT", b"C.TXT"].iter().enumerate() {
                make(&disk, name, &vec![1; 1500 * (index + 1)]);
            }
            disk.make_folder(&root(), b"SUB", 0).unwrap();
            let mut held = disk.open(&root(), b"B.TXT", true, Create::No, 0).unwrap();
            // Links, first clusters, sizes and attributes, then anything.
            for _ in 0..=round % 12 {
                let at = match random() % 4 {
                    0 => shape.fat + random() as usize % 24,
                    1 => {
                        shape.root.start
                            + random() as usize % 4 * ENTRY
                            + 26
                            + random() as usize % 6
                    }
                    2 => shape.root.start + random() as usize % 4 * ENTRY + 11,
                    _ => shape.fat + random() as usize % (shape.data + SECTOR * 12 - shape.fat),
                };
                disk.store.borrow_mut().put(at, &[random() as u8]).unwrap();
            }
            let sub = root().join(b"SUB");
            for name in [&b"A.TXT"[..], b"B.TXT", b"C.TXT", b"SUB"] {
                for (folder, create) in [(&root(), Create::No), (&sub, Create::Always)] {
                    let Ok(mut file) = disk.open(folder, name, true, create, 0) else {
                        continue;
                    };
                    let _ = file.seek(-1, 2);
                    let _ = file.write(&[2; 3000]);
                    let _ = file.seek(1, 0);
                    let _ = file.read(&mut [0; 5000]);
                    let _ = file.truncate_here();
                    let _ = file.set_modified(1);
                }
                let _ = disk.rename((&root(), name), (&sub, b"NEW.TXT"));
                let _ = disk.delete(&root(), name);
                let _ = disk.remove_folder(&root(), name);
                let _ = disk.entries(&sub);
            }
            held.forget_name();
            let _ = held.read(&mut [0; 5000]);
            assert!(disk.free().unwrap() <= shape.clusters);
        }
    }
}
