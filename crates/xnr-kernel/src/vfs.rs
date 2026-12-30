//! A host folder as a Human68k drive (FS-001 to FS-004, ADR-005).
//!
//! The guest names files in Shift_JIS bytes; the host in Unicode. Only names
//! that both can say are seen: a host file whose name has no Shift_JIS form, or
//! is too long for Human68k, is not in the drive.
//!
//! The folder is read-only unless the run says otherwise. A guest path never
//! leaves it: `..` stops at its top, and links, junctions and other reparse
//! points are refused. On Windows each folder on the way is held open without
//! the right to delete or rename it, so that it cannot be swapped for a link
//! between the check and the use. Elsewhere links are refused by looking.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use xnr_types::keep::{shape_of, Broken, Keep, Source};

use crate::sjis_table::JIS_X_0208;

// Error codes of Human68k's DOS calls, as D0 has them.
pub const NO_FILE: i32 = -2;
pub const NO_FOLDER: i32 = -3;
pub const TOO_MANY_FILES: i32 = -4;
pub const IS_FOLDER: i32 = -5;
pub const BAD_HANDLE: i32 = -6;
pub const BAD_ACCESS: i32 = -12;
pub const BAD_NAME: i32 = -13;
pub const BAD_PARAMETER: i32 = -14;
pub const BAD_DRIVE: i32 = -15;
/// The folder to remove is the current one.
pub const IS_CURRENT: i32 = -16;
pub const READ_ONLY: i32 = -19;
pub const FOLDER_EXISTS: i32 = -20;
pub const NOT_EMPTY: i32 = -21;
pub const DISK_FULL: i32 = -23;
pub const CANNOT_SEEK: i32 = -25;
pub const FILE_EXISTS: i32 = -80;
/// `_RENAME` to a name that is there.
pub const NAME_TAKEN: i32 = -22;
/// No answer of DOS: a call names the drive of a driver of the guest, which has
/// to be asked first. The call is made again then, and no guest sees this.
pub const PENDING: i32 = i32::MIN;

pub type DosResult<T = ()> = Result<T, i32>;

/// The longest name and extension Human68k 3.02 takes.
const NAME_MAX: usize = 18;
const EXTENSION_MAX: usize = 3;
/// The longest folder path below the root, as `_CURDIR` writes it. With
/// `A:\` before it and `\` after, it fills Human68k's 64 bytes. M0 gives
/// this limit (`tests/guest/dos/files.c`).
pub const PATH_MAX: usize = 60;

pub const READ_ONLY_FILE: u8 = 0x01;
pub const HIDDEN: u8 = 0x02;
pub const SYSTEM: u8 = 0x04;
pub const VOLUME: u8 = 0x08;
pub const FOLDER: u8 = 0x10;
pub const ARCHIVE: u8 = 0x20;

/// A name in a folder, as the guest writes it.
pub type Name = Vec<u8>;

// ---- Names ----

pub fn is_lead(byte: u8) -> bool {
    matches!(byte, 0x81..=0x9F | 0xE0..=0xFC)
}

/// Characters a name may not have, as M0 refuses them
/// (`tests/guest/dos/names.c`). A space may only end a part.
fn forbidden(byte: u8) -> bool {
    byte <= 0x20 || br#""'*+,/:;<=>?[\]|"#.contains(&byte)
}

/// What a handle may be on other than a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// Handle 0, and handles 1 and 2.
    Keyboard,
    Screen,
    Aux,
    Printer,
    Nothing,
    Console,
    /// A driver of the guest, by the address of its header.
    Driver(u32),
    /// Opt-in virtual character device `XNRSVC` for HLE platform calls (Phase 3 / T-12).
    XnrSvc,
}

/// Names of devices: Human68k's, and those Windows keeps for its own. Neither
/// can be a file, with or without an extension.
fn is_device(name: &[u8]) -> bool {
    let base = name.split(|byte| *byte == b'.').next().unwrap_or_default();
    let base = base.to_ascii_uppercase();
    let numbered = |prefix: &[u8]| {
        base.len() == prefix.len() + 1
            && base.starts_with(prefix)
            && base[prefix.len()].is_ascii_digit()
    };
    matches!(
        &base[..],
        b"CON" | b"AUX" | b"PRN" | b"NUL" | b"CLOCK$" | b"CONIN$" | b"CONOUT$"
    ) || numbered(b"COM")
        || numbered(b"LPT")
        || (base.len() == 4 && base.starts_with(b"AUX") && base[3].is_ascii_digit())
}

/// A name as Human68k keeps it: up to 18 bytes, a dot, up to 3 more. Spaces
/// at the end of either part, and a dot with nothing after it, are dropped.
pub fn plain_name(name: &[u8]) -> DosResult<Name> {
    tidy(name, false)
}

/// The device of Human68k a path names, whatever its folder and extension.
/// The names only Windows keeps are not there for a guest.
pub fn device(path: &[u8]) -> Option<Option<Device>> {
    let mut name = &path[last_part(path)..];
    while let [b' ', rest @ ..] | [rest @ .., b' '] = name {
        name = rest;
    }
    let dot = name.iter().position(|byte| *byte == b'.');
    let (mut base, extension) = name.split_at(dot.unwrap_or(name.len()));
    while let [rest @ .., b' '] = base {
        base = rest;
    }
    names_device(&[base, extension].concat()).then(|| match &base.to_ascii_uppercase()[..] {
        b"AUX" => Some(Device::Aux),
        b"PRN" => Some(Device::Printer),
        b"NUL" => Some(Device::Nothing),
        b"CON" => Some(Device::Console),
        _ => None,
    })
}

/// Whether a name is that of a device, with an extension or without.
pub fn names_device(name: &[u8]) -> bool {
    let mut parts = name.split(|byte| *byte == b'.');
    let base = parts.next().unwrap_or_default();
    is_device(base)
        && parts
            .next()
            .is_none_or(|extension| extension.len() <= EXTENSION_MAX)
        && parts.next().is_none()
}

/// [`plain_name`], and with `wild` a pattern: `*` ends its part.
fn tidy(name: &[u8], wild: bool) -> DosResult<Name> {
    let mut parts = [Vec::new(), Vec::new()];
    let mut part = 0;
    let mut at = 0;
    while at < name.len() {
        let size = 1 + usize::from(is_lead(name[at]));
        let char = name.get(at..at + size).ok_or(BAD_NAME)?;
        at += size;
        if char == b"." {
            part += 1;
            if part > 1 {
                return Err(BAD_NAME);
            }
            continue;
        }
        parts[part].extend_from_slice(char);
    }
    for part in &mut parts {
        while part.last() == Some(&b' ') {
            part.pop();
        }
        let mut at = 0;
        while at < part.len() {
            let byte = part[at];
            let star = wild && byte == b'*' && at + 1 == part.len();
            if forbidden(byte) && !star && !(wild && byte == b'?') {
                return Err(BAD_NAME);
            }
            at += 1 + usize::from(is_lead(byte));
        }
    }
    let [mut base, extension] = parts;
    if base.is_empty()
        || base[0] == b'-'
        || base.len() > NAME_MAX
        || extension.len() > EXTENSION_MAX
        || is_device(&base)
    {
        return Err(BAD_NAME);
    }
    if !extension.is_empty() {
        base.push(b'.');
        base.extend(extension);
    }
    Ok(base)
}

/// A name with its ASCII letters in upper case. The second byte of a
/// two-byte character is no letter and stays.
pub fn fold(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(name.len());
    let mut at = 0;
    while at < name.len() {
        if is_lead(name[at]) && at + 1 < name.len() {
            out.extend_from_slice(&name[at..at + 2]);
            at += 2;
        } else {
            out.push(name[at].to_ascii_uppercase());
            at += 1;
        }
    }
    out
}

/// ASCII letters in either case are the same letter. Bytes of a kanji are not
/// letters.
pub(crate) fn same_name(left: &[u8], right: &[u8]) -> bool {
    fold(left) == fold(right)
}

/// A folder path's length as `_CURDIR` writes it.
pub fn path_length(folders: &[Name]) -> usize {
    folders
        .iter()
        .map(|name| name.len() + 1)
        .sum::<usize>()
        .saturating_sub(1)
}

/// Shift_JIS of a host name, or `None` when it has a character Shift_JIS lacks.
pub fn to_shift_jis(text: &str) -> Option<Name> {
    let mut out = Vec::new();
    for char in text.chars() {
        match char as u32 {
            code @ 0x20..=0x7E if char != '\\' => out.push(code as u8),
            code @ 0xFF61..=0xFF9F => out.push((code - 0xFF61 + 0xA1) as u8),
            code => {
                let cell = JIS_X_0208
                    .iter()
                    .position(|value| u32::from(*value) == code)?;
                let (row, cell) = (cell / 94 + 1, cell % 94 + 1);
                let high = row.div_ceil(2) + if row < 63 { 0x80 } else { 0xC0 };
                let low = if row % 2 == 1 {
                    cell + if cell < 64 { 0x3F } else { 0x40 }
                } else {
                    cell + 0x9E
                };
                out.push(high as u8);
                out.push(low as u8);
            }
        }
    }
    Some(out)
}

/// The host name of a guest name. Shift_JIS that is not JIS X 0208 has none.
pub fn to_host(name: &[u8]) -> DosResult<String> {
    let mut out = String::new();
    let mut at = 0;
    while at < name.len() {
        let byte = name[at];
        let char = match byte {
            0x20..=0x7E => char::from(byte),
            0xA1..=0xDF => char::from_u32(0xFF61 + u32::from(byte) - 0xA1).ok_or(BAD_NAME)?,
            _ if is_lead(byte) => {
                let low = *name.get(at + 1).ok_or(BAD_NAME)?;
                at += 1;
                let pair = usize::from(if byte < 0xA0 {
                    byte - 0x81
                } else {
                    byte - 0xC1
                });
                let cell = usize::from(low)
                    .checked_sub(0x40)
                    .filter(|_| low != 0x7F && low <= 0xFC)
                    .ok_or(BAD_NAME)?
                    - usize::from(low > 0x7F);
                let index = (pair * 2 + cell / 94) * 94 + cell % 94;
                let code = *JIS_X_0208.get(index).ok_or(BAD_NAME)?;
                char::from_u32(u32::from(code))
                    .filter(|_| code != 0)
                    .ok_or(BAD_NAME)?
            }
            _ => return Err(BAD_NAME),
        };
        out.push(char);
        at += 1;
    }
    Ok(out)
}

/// A path from the root of a drive, folder by folder, and the drive, 0 for A.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GuestPath(pub Vec<Name>, pub u8);

/// The last drive a guest may name.
const LAST_LETTER: u8 = b'Z';

impl GuestPath {
    /// As `_CURDIR` writes it: no drive, no leading `\`.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.join(&b'\\')
    }

    /// The path of an entry of this folder.
    pub fn join(&self, name: &[u8]) -> GuestPath {
        let mut inner = self.clone();
        inner.0.push(name.to_vec());
        inner
    }

    /// Whether two paths are of one folder.
    pub fn is(&self, other: &GuestPath) -> bool {
        self.1 == other.1 && fold(&self.to_bytes()) == fold(&other.to_bytes())
    }

    /// The letter of the drive.
    pub fn letter(&self) -> u8 {
        b'A' + self.1
    }
}

/// Where the last part of a path starts: after its last separator or colon.
/// The second byte of a two-byte character may be a `\`, and is none.
pub fn last_part(text: &[u8]) -> usize {
    let (mut at, mut start) = (0, 0);
    while at < text.len() {
        if is_lead(text[at]) {
            at += 2;
            continue;
        }
        at += 1;
        if matches!(text[at - 1], b'\\' | b'/' | b':') {
            start = at;
        }
    }
    start
}

/// The drive a path names, if it names one.
pub fn drive_of(text: &[u8]) -> Option<u8> {
    let start = text.iter().position(|byte| *byte != b' ')?;
    match text[start..] {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => {
            Some(letter.to_ascii_uppercase().min(LAST_LETTER) - b'A')
        }
        _ => None,
    }
}

/// Split a guest path into folders and a last part, from `current`, which is
/// on the drive the path is of. `..` cannot pass the root.
pub fn resolve(text: &[u8], current: &GuestPath, wildcards: bool) -> DosResult<(GuestPath, Name)> {
    let mut text = text;
    // Trailing spaces belong to no name.
    while let [rest @ .., b' '] = text {
        text = rest;
    }
    // Those before a path are skipped, as M0 does for a folder of `path`.
    while let [b' ', rest @ ..] = text {
        text = rest;
    }
    if let [letter, b':', rest @ ..] = text {
        if letter.to_ascii_uppercase() != current.letter() {
            return Err(BAD_DRIVE);
        }
        text = rest;
    }
    let (mut folders, rest) = match text {
        [b'\\' | b'/', rest @ ..] => (Vec::new(), rest),
        _ => (current.0.clone(), text),
    };
    let mut parts = Vec::new();
    let mut part = Vec::new();
    let mut at = 0;
    while at < rest.len() {
        let byte = rest[at];
        if is_lead(byte) && at + 1 < rest.len() {
            part.extend_from_slice(&rest[at..at + 2]);
            at += 2;
            continue;
        }
        if byte == b'\\' || byte == b'/' {
            parts.push(std::mem::take(&mut part));
        } else {
            part.push(byte);
        }
        at += 1;
    }
    parts.push(part);
    let last = parts.pop().unwrap_or_default();
    for part in parts {
        match &part[..] {
            b"" => return Err(BAD_NAME),
            b"." => {}
            b".." => {
                folders.pop().ok_or(BAD_NAME)?;
            }
            // A device is no folder, and there can be none of its name.
            _ if is_device(&part) => return Err(NO_FOLDER),
            _ => folders.push(tidy(&part, true)?),
        }
    }
    match &last[..] {
        b"." => return Ok((GuestPath(folders, current.1), Vec::new())),
        b".." => {
            folders.pop().ok_or(BAD_NAME)?;
            return Ok((GuestPath(folders, current.1), Vec::new()));
        }
        _ => {}
    }
    let last = if last.is_empty() {
        last
    } else {
        tidy(&last, wildcards)?
    };
    if path_length(&folders) > PATH_MAX {
        return Err(BAD_NAME);
    }
    Ok((GuestPath(folders, current.1), last))
}

/// Whether a name of a path stands for others.
pub fn is_pattern(name: &[u8]) -> bool {
    let mut at = 0;
    while at < name.len() {
        if matches!(name[at], b'*' | b'?') {
            return true;
        }
        at += 1 + usize::from(is_lead(name[at]));
    }
    false
}

/// A search pattern: `*` fills the rest of its part with `?`.
pub fn matches(pattern: &[u8], name: &[u8]) -> bool {
    let split = |text: &[u8]| -> (Vec<u8>, Vec<u8>) {
        match text.iter().rposition(|byte| *byte == b'.') {
            // The entry `..` has no extension.
            Some(dot) if dot > 0 && text != b".." => {
                (text[..dot].to_vec(), text[dot + 1..].to_vec())
            }
            _ => (text.to_vec(), Vec::new()),
        }
    };
    let field = |pattern: &[u8], name: &[u8], size: usize| -> bool {
        let mut wanted = Vec::new();
        for byte in pattern {
            if *byte == b'*' {
                wanted.resize(size, b'?');
                break;
            }
            wanted.push(*byte);
        }
        wanted.resize(size, b' ');
        let wanted = fold(&wanted);
        let mut have = fold(name);
        have.resize(size, b' ');
        wanted
            .iter()
            .zip(&have)
            .all(|(want, got)| *want == b'?' || want == got)
    };
    let (base, extension) = split(pattern);
    let (name_base, name_extension) = split(name);
    name_base.len() <= NAME_MAX
        && field(&base, &name_base, NAME_MAX)
        && field(&extension, &name_extension, EXTENSION_MAX)
}

// ---- Dates ----

/// DOS date and time of a host time, read as UTC: date in the high word.
pub fn dos_time(time: SystemTime) -> u32 {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64);
    let days = seconds.div_euclid(86_400);
    let of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil(days);
    if !(1980..=2107).contains(&year) {
        return 0;
    }
    let date = ((year - 1980) << 9 | month << 5 | day) as u32;
    let time = ((of_day / 3600) << 11) | ((of_day / 60 % 60) << 5) | ((of_day % 60) / 2);
    date << 16 | time as u32
}

pub fn host_time(dos: u32) -> SystemTime {
    let (date, time) = (dos >> 16, dos & 0xFFFF);
    let days = days_from_civil(
        i64::from(date >> 9) + 1980,
        i64::from(date >> 5 & 15),
        i64::from(date & 31),
    );
    let seconds = days * 86_400
        + i64::from(time >> 11) * 3600
        + i64::from(time >> 5 & 63) * 60
        + i64::from(time & 31) * 2;
    UNIX_EPOCH + Duration::from_secs(seconds.max(0) as u64)
}

fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// ---- The host folder ----

/// What a search sees of one entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    pub name: Name,
    pub attributes: u8,
    /// Date in the high word, time in the low one.
    pub time: u32,
    pub size: u32,
}

/// The folders on the way to one, held while an operation lasts.
///
/// Windows lets anyone who may write to a folder turn it into a junction in
/// place, even while it is held open, but only while it is empty. So no path
/// is trusted for what it names. Whatever is read or changed through a handle
/// is asked where it really is ([`sits_at`]). And before a name is made,
/// deleted or changed, which only a path can do, a file is put in the folder
/// that cannot be deleted ([`Held::guard`]): when that file really is there,
/// neither the folder nor one above it can be emptied, renamed or turned.
///
/// Elsewhere a folder can always be moved. There names are made, deleted and
/// changed in the folder that is held, wherever it is by now ([`Held::at`]).
struct Held {
    folders: Vec<File>,
    path: PathBuf,
    guard: Option<File>,
    /// When the folder was last changed. `None` for the root, which the guest
    /// has no entry of.
    stamp: Option<SystemTime>,
    changed: bool,
}

/// Human68k gives a folder its time when it is made. What comes and goes in it
/// does not change that, so the time of the host is put back.
impl Drop for Held {
    fn drop(&mut self) {
        // This file is in the folder too.
        self.guard = None;
        if let Some(stamp) = self.stamp.filter(|_| self.changed) {
            let folder = open_attributes(&self.path, true).ok();
            if let Some(folder) = folder.filter(|it| identity(it) == identity(self.last())) {
                let _ = folder.set_modified(stamp);
            }
        }
    }
}

impl Held {
    fn last(&self) -> &File {
        // The root is always there.
        &self.folders[self.folders.len() - 1]
    }

    /// A name in this folder, to change it.
    #[cfg(windows)]
    fn at(&self, name: &OsStr) -> PathBuf {
        self.path.join(name)
    }

    #[cfg(not(windows))]
    fn at(&self, name: &OsStr) -> PathBuf {
        use std::os::fd::AsRawFd;
        PathBuf::from(format!("/proc/self/fd/{}", self.last().as_raw_fd())).join(name)
    }

    /// Keep this folder what it is until this is dropped. The file goes when
    /// it is closed, also when the process is killed. The guest cannot see its
    /// name, and nobody can tell it before.
    #[cfg(windows)]
    fn guard(&mut self) -> DosResult {
        use std::hash::{BuildHasher, RandomState};
        use std::os::windows::fs::OpenOptionsExt;
        const WRITE_AND_DELETE: u32 = 0x4000_0000 | 0x0001_0000;
        const SHARE_READ_WRITE: u32 = 0x1 | 0x2;
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;
        self.changed = true;
        let name = format!(".xnr-{:016x}", RandomState::new().hash_one(0));
        let path = self.path.join(name);
        let file = OpenOptions::new()
            .write(true)
            .access_mode(WRITE_AND_DELETE)
            .create_new(true)
            .share_mode(SHARE_READ_WRITE)
            .custom_flags(DELETE_ON_CLOSE)
            .open(&path)
            .map_err(|_| BAD_ACCESS)?;
        if !sits_at(&file, &path) {
            return Err(BAD_ACCESS);
        }
        self.guard = Some(file);
        Ok(())
    }

    #[cfg(not(windows))]
    fn guard(&mut self) -> DosResult {
        self.guard = None;
        self.changed = true;
        Ok(())
    }

    /// Every host name here. They may come from elsewhere, so each is only
    /// something to look for.
    fn names(&self) -> DosResult<Vec<String>> {
        let entries = fs::read_dir(&self.path).map_err(|_| NO_FOLDER)?;
        Ok(entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect())
    }

    /// The host's name for a guest's.
    fn host_name(&self, name: &[u8]) -> DosResult<Option<String>> {
        Ok(self
            .names()?
            .into_iter()
            .find(|host| guest_name(host).is_some_and(|guest| same_name(&guest, name))))
    }
}

/// What the guest sees a host name as, if it does.
fn guest_name(host: &str) -> Option<Name> {
    let guest = to_shift_jis(host)?;
    (plain_name(&guest).ok()? == guest).then_some(guest)
}

/// Whether an open file or folder really is at a path, however it was reached.
///
/// Windows says where the file of a handle is, with every junction on the way
/// resolved. The standard library has that only in what `Debug` shows of a
/// `File`. The toolchain is fixed, a test looks that it is there, and if it
/// ever is not, nothing is at any path and the drive refuses everything.
#[cfg(windows)]
fn sits_at(file: &File, path: &Path) -> bool {
    format!("{file:?}").ends_with(&format!(", path: {path:?} }}"))
}

/// Linux and Android say the same in `/proc`, with every link on the way
/// resolved. Without `/proc` nothing is at any path.
#[cfg(not(windows))]
fn sits_at(file: &File, path: &Path) -> bool {
    use std::os::fd::AsRawFd;
    fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).is_ok_and(|seen| seen == path)
}

/// Do not follow a link in the last part of a path, and do not wait for the
/// other end of a pipe. The numbers are those of the kernel; the standard
/// library does not have them.
#[cfg(not(windows))]
pub(crate) const PLAINLY: i32 = {
    const NO_FOLLOW: i32 = if cfg!(any(target_arch = "arm", target_arch = "aarch64")) {
        0o100_000
    } else {
        0o400_000
    };
    const NO_WAIT: i32 = 0o4_000;
    NO_FOLLOW | NO_WAIT
};

/// An entry of the drive, as a handle on it showed it.
struct Found {
    path: PathBuf,
    metadata: Metadata,
    identity: Option<(u64, u64)>,
}

impl Found {
    fn name(&self) -> &OsStr {
        self.path.file_name().unwrap_or_default()
    }
}

#[derive(Debug)]
pub struct HostFolder {
    root: PathBuf,
    /// The folder, open for the whole run. On Windows nothing may delete or
    /// rename it, or a folder above it, while it is open, so the path keeps
    /// naming this folder.
    held: File,
    /// Which folder `held` is, to check that the path still names it.
    identity: (u64, u64),
    writable: bool,
}

/// A file or folder that nobody may delete or rename while it is open.
#[cfg(windows)]
fn open_held(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const SHARE_READ_WRITE: u32 = 0x1 | 0x2;
    OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ_WRITE)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .open(path)
}

/// Elsewhere it can be, and [`sits_at`] sees it afterwards.
#[cfg(not(windows))]
fn open_held(path: &Path) -> std::io::Result<File> {
    open_attributes(path, false)
}

/// Which file a handle is, and how many names it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Facts {
    volume: u64,
    index: u64,
    links: u64,
}

#[cfg(windows)]
fn facts(file: &File) -> std::io::Result<Facts> {
    let information = winapi_util::file::information(file)?;
    Ok(Facts {
        volume: information.volume_serial_number(),
        index: information.file_index(),
        links: information.number_of_links(),
    })
}

#[cfg(not(windows))]
fn facts(file: &File) -> std::io::Result<Facts> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok(Facts {
        volume: metadata.dev(),
        index: metadata.ino(),
        links: metadata.nlink(),
    })
}

/// A file or folder opened only to read its attributes, and to set them when
/// `change`, without following a link.
#[cfg(windows)]
fn open_attributes(path: &Path, change: bool) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const READ_ATTRIBUTES: u32 = 0x80;
    const WRITE_ATTRIBUTES: u32 = 0x100;
    const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    OpenOptions::new()
        .access_mode(READ_ATTRIBUTES | if change { WRITE_ATTRIBUTES } else { 0 })
        .share_mode(SHARE_ALL)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(windows))]
fn open_attributes(path: &Path, _change: bool) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .custom_flags(PLAINLY)
        .open(path)
}

/// Which file a handle is: its volume and its number there.
fn identity(file: &File) -> Option<(u64, u64)> {
    facts(file).ok().map(|facts| (facts.volume, facts.index))
}

/// What the guest may see of an entry: no link, and no file with a second
/// name, which may be outside the drive. Folders have one name.
fn visible(file: &File) -> Option<Metadata> {
    let metadata = file.metadata().ok()?;
    let alone = metadata.is_dir() || facts(file).is_ok_and(|facts| facts.links == 1);
    (alone && !leads_elsewhere(&metadata)).then_some(metadata)
}

/// A link, a junction, or anything else that leads elsewhere.
fn leads_elsewhere(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            return true;
        }
    }
    // Nor is a pipe, a socket or a device a file of the drive.
    !metadata.is_file() && !metadata.is_dir()
}

/// A file a run left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// Its folders and name, with `\` between them.
    pub name: String,
    pub bytes: Vec<u8>,
}

impl HostFolder {
    /// The folder must exist and be no link itself.
    pub fn new(root: &Path, writable: bool) -> std::io::Result<Self> {
        let refused = || std::io::Error::from(std::io::ErrorKind::InvalidInput);
        let metadata = fs::symlink_metadata(root)?;
        if leads_elsewhere(&metadata) || !metadata.is_dir() {
            return Err(refused());
        }
        let root = fs::canonicalize(root)?;
        let held = open_held(&root)?;
        let metadata = held.metadata()?;
        if leads_elsewhere(&metadata) || !metadata.is_dir() {
            return Err(refused());
        }
        Ok(Self {
            root,
            identity: identity(&held).ok_or_else(refused)?,
            held,
            writable,
        })
    }

    pub fn writable(&self) -> bool {
        self.writable
    }

    /// Walk to a folder, holding each one.
    fn folder(&self, path: &GuestPath) -> DosResult<Held> {
        // The held folder must still be a plain folder.
        let top = self.held.metadata().map_err(|_| NO_FOLDER)?;
        if leads_elsewhere(&top) || !top.is_dir() {
            return Err(NO_FOLDER);
        }
        let top = open_held(&self.root).map_err(|_| NO_FOLDER)?;
        if identity(&top) != Some(self.identity) {
            return Err(NO_FOLDER);
        }
        if !sits_at(&top, &self.root) {
            return Err(NO_FOLDER);
        }
        let mut held = Held {
            folders: vec![top],
            path: self.root.clone(),
            guard: None,
            stamp: None,
            changed: false,
        };
        for name in &path.0 {
            let host = held.host_name(name)?.ok_or(NO_FOLDER)?;
            let path = held.path.join(host);
            // Another program may have it open so that it cannot be held.
            let entry = open_held(&path).or_else(|_| open_attributes(&path, false));
            let entry = entry.map_err(|_| NO_FOLDER)?;
            let metadata = visible(&entry).filter(Metadata::is_dir);
            let metadata = metadata.filter(|_| sits_at(&entry, &path));
            held.stamp = metadata.ok_or(NO_FOLDER)?.modified().ok();
            held.path = path;
            held.folders.push(entry);
        }
        Ok(held)
    }

    /// An entry of a folder, if it is there and leads nowhere else.
    fn find(&self, held: &Held, name: &[u8]) -> DosResult<Option<Found>> {
        let Some(host) = held.host_name(name)? else {
            return Ok(None);
        };
        let path = held.path.join(host);
        let Ok(file) = open_attributes(&path, false) else {
            return Ok(None);
        };
        Ok(visible(&file)
            .filter(|_| sits_at(&file, &path))
            .map(|metadata| Found {
                path,
                metadata,
                identity: identity(&file),
            }))
    }

    /// `bits` are the attributes the host does not keep, if they were set.
    fn entry(name: Name, metadata: &Metadata, bits: Option<u8>) -> Entry {
        let mut attributes = if metadata.is_dir() {
            FOLDER | bits.unwrap_or(0) & (READ_ONLY_FILE | HIDDEN | SYSTEM | ARCHIVE)
        } else {
            bits.unwrap_or(ARCHIVE) & !(READ_ONLY_FILE | VOLUME | FOLDER)
        };
        if metadata.permissions().readonly() && !metadata.is_dir() {
            attributes |= READ_ONLY_FILE;
        }
        Entry {
            name,
            attributes,
            time: metadata.modified().map_or(0, dos_time),
            size: if metadata.is_dir() {
                0
            } else {
                metadata.len().min(u64::from(u32::MAX)) as u32
            },
        }
    }

    /// Which file a name in the drive is.
    pub fn identity_at(&self, path: &GuestPath, name: &[u8]) -> DosResult<(u64, u64)> {
        let held = self.folder(path)?;
        let found = self.find(&held, name)?.ok_or(NO_FILE)?;
        found.identity.ok_or(NO_FILE)
    }

    pub fn exists_folder(&self, path: &GuestPath) -> bool {
        self.folder(path).is_ok()
    }

    /// One entry. `bits` are those the host cannot keep.
    pub fn stat(&self, path: &GuestPath, name: &[u8], bits: Option<u8>) -> DosResult<Entry> {
        let held = self.folder(path)?;
        let found = self.find(&held, name)?.ok_or(NO_FILE)?;
        Ok(Self::entry(name.to_vec(), &found.metadata, bits))
    }

    /// The entries of a folder, `.` and `..` first below the root.
    pub fn entries(
        &self,
        path: &GuestPath,
        bits: impl Fn(&[u8]) -> Option<u8>,
    ) -> DosResult<Vec<Entry>> {
        let held = self.folder(path)?;
        let mut entries = Vec::new();
        if !path.0.is_empty() {
            let metadata = held.last().metadata().map_err(|_| NO_FOLDER)?;
            for dots in [&b"."[..], b".."] {
                entries.push(Self::entry(dots.to_vec(), &metadata, None));
            }
        }
        let mut names: Vec<(Name, String)> = held
            .names()?
            .into_iter()
            .filter_map(|host| Some((guest_name(&host)?, host)))
            .collect();
        names.sort();
        for (guest, host) in names {
            let path = held.path.join(host);
            let Ok(file) = open_attributes(&path, false) else {
                continue;
            };
            if let Some(metadata) = visible(&file).filter(|_| sits_at(&file, &path)) {
                let bits = bits(&guest);
                entries.push(Self::entry(guest, &metadata, bits));
            }
        }
        Ok(entries)
    }

    /// Every file below the folder, as the guest names it from the top, in the
    /// order of the folders. `None` when they are more than `limit` bytes.
    ///
    /// Each folder is listed once and its files are opened by the names of that
    /// list, so that the time grows with their number and not its square.
    pub fn collect(&self, limit: u64) -> DosResult<Option<Vec<Kept>>> {
        let mut found = Vec::new();
        let mut left = limit;
        let mut folders = vec![GuestPath::default()];
        while let Some(folder) = folders.pop() {
            let held = self.folder(&folder)?;
            for host in held.names()? {
                let Some(name) = guest_name(&host) else {
                    continue;
                };
                let place = folder.join(&name);
                let path = held.path.join(host);
                // What is not plainly in the folder is not there, as for the
                // guest.
                let Some(metadata) = open_attributes(&path, false)
                    .ok()
                    .filter(|file| sits_at(file, &path))
                    .and_then(|file| visible(&file))
                else {
                    continue;
                };
                if metadata.is_dir() {
                    folders.push(place);
                    continue;
                }
                if metadata.len() > left {
                    return Ok(None);
                }
                let mut file = HostFile {
                    file: None,
                    pin: None,
                    identity: None,
                    folder: folder.clone(),
                    name: Some(name),
                    path,
                    write: false,
                    stamp: UNIX_EPOCH,
                };
                file.take_hold(None)?;
                let mut bytes = vec![0; metadata.len() as usize];
                let count = read(&mut file, &mut bytes)?;
                bytes.truncate(count);
                left -= count as u64;
                found.push(Kept {
                    name: to_host(&place.to_bytes())?,
                    bytes,
                });
            }
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Some(found))
    }

    fn need_writable(&self) -> DosResult {
        if self.writable {
            Ok(())
        } else {
            Err(READ_ONLY)
        }
    }

    /// Open a file. `create` makes it, empty, first, and `now` is its time then.
    pub fn open(
        &self,
        path: &GuestPath,
        name: &[u8],
        write: bool,
        create: Create,
        now: u32,
    ) -> DosResult<HostFile> {
        let mut held = self.folder(path)?;
        let found = self.find(&held, name)?;
        if let Some(Found { metadata, .. }) = &found {
            match create {
                Create::New => return Err(FILE_EXISTS),
                Create::Always if metadata.is_dir() => return Err(READ_ONLY),
                _ if metadata.is_dir() => return Err(IS_FOLDER),
                _ => {}
            }
        } else if create == Create::No {
            return Err(NO_FILE);
        }
        let write = write || create != Create::No;
        if write {
            self.need_writable()?;
        }
        let (host, new) = match found {
            Some(found) => {
                if write && found.metadata.permissions().readonly() {
                    return Err(READ_ONLY);
                }
                (found.path, false)
            }
            None => {
                held.guard()?;
                (held.path.join(to_host(name)?), true)
            }
        };
        // The host may take two names for one that the guest tells apart. Then
        // a new file is not made, and the file that is there is not touched.
        let mut open = HostFile {
            file: None,
            pin: None,
            identity: None,
            folder: path.clone(),
            name: Some(name.to_vec()),
            path: host,
            write,
            stamp: UNIX_EPOCH,
        };
        let way = held.at(open.path.file_name().unwrap_or_default());
        open.take_hold(new.then_some(way.as_path()))?;
        if create != Create::No {
            open.check()?.set_len(0).map_err(|_| DISK_FULL)?;
            let _ = open.set_modified(now);
        } else {
            let metadata = open.check()?.metadata().map_err(|_| BAD_ACCESS)?;
            open.stamp = metadata.modified().unwrap_or(UNIX_EPOCH);
        }
        Ok(open)
    }

    /// `now` is the time it gets.
    pub fn make_folder(&self, path: &GuestPath, name: &[u8], now: u32) -> DosResult {
        let mut held = self.folder(path)?;
        if self.find(&held, name)?.is_some() {
            return Err(FOLDER_EXISTS);
        }
        self.need_writable()?;
        held.guard()?;
        let made = held.at(to_host(name)?.as_ref());
        fs::create_dir(&made).map_err(|_| FOLDER_EXISTS)?;
        let made = open_attributes(&made, true).ok();
        if let Some(made) = made.filter(|made| visible(made).is_some()) {
            let _ = made.set_modified(host_time(now));
        }
        Ok(())
    }

    pub fn remove_folder(&self, path: &GuestPath, name: &[u8]) -> DosResult {
        let mut held = self.folder(path)?;
        // A name that is not there is "no file", as M0 says.
        let found = self.find(&held, name)?.ok_or(NO_FILE)?;
        if !found.metadata.is_dir() {
            return Err(NO_FOLDER);
        }
        self.need_writable()?;
        held.guard()?;
        // It may have become a junction now. Then the junction goes.
        fs::remove_dir(held.at(found.name())).map_err(|_| NOT_EMPTY)
    }

    /// A handle that pins the file has to be let go before.
    pub fn delete(&self, path: &GuestPath, name: &[u8]) -> DosResult {
        let mut held = self.folder(path)?;
        let found = self.find(&held, name)?.ok_or(NO_FILE)?;
        if found.metadata.is_dir() || found.metadata.permissions().readonly() {
            return Err(READ_ONLY);
        }
        self.need_writable()?;
        held.guard()?;
        fs::remove_file(held.at(found.name())).map_err(|_| BAD_ACCESS)
    }

    /// Handles that pin the file, or any file below the folder, have to be let
    /// go before.
    pub fn rename(&self, from: (&GuestPath, &[u8]), to: (&GuestPath, &[u8])) -> DosResult {
        let mut source = self.folder(from.0)?;
        let found = self.find(&source, from.1)?.ok_or(NO_FILE)?;
        let is_folder = found.metadata.is_dir();
        if !is_folder && found.metadata.permissions().readonly() {
            return Err(READ_ONLY);
        }
        let mut target = self.folder(to.0)?;
        // Human68k does not move a folder into another.
        if is_folder && identity(source.last()) != identity(target.last()) {
            return Err(READ_ONLY);
        }
        if let Some(there) = self.find(&target, to.1)? {
            // A name for itself changes nothing.
            return if there.identity == found.identity {
                Ok(())
            } else {
                Err(NAME_TAKEN)
            };
        }
        self.need_writable()?;
        let to_name = to_host(to.1)?;
        source.guard()?;
        target.guard()?;
        let to_path = target.at(to_name.as_ref());
        // A name the guest cannot see, such as a link, or one the host takes
        // for this, is not replaced either.
        if fs::symlink_metadata(&to_path).is_ok() {
            return Err(NAME_TAKEN);
        }
        fs::rename(source.at(found.name()), to_path).map_err(|_| BAD_ACCESS)
    }

    /// Set the read-only bit. The others are the caller's.
    pub fn set_read_only(&self, path: &GuestPath, name: &[u8], read_only: bool) -> DosResult {
        let held = self.folder(path)?;
        let found = self.find(&held, name)?.ok_or(NO_FILE)?;
        if found.metadata.is_dir() || found.metadata.permissions().readonly() == read_only {
            return Ok(());
        }
        self.need_writable()?;
        mark_read_only(&found.path, read_only)
    }
}

/// Through a handle, so that the file that is looked at is the one changed.
fn mark_read_only(path: &Path, read_only: bool) -> DosResult {
    let file = open_attributes(path, true).map_err(|_| BAD_ACCESS)?;
    let metadata = visible(&file)
        .filter(|_| sits_at(&file, path))
        .ok_or(BAD_ACCESS)?;
    let mut permissions = metadata.permissions();
    #[cfg(windows)]
    permissions.set_readonly(read_only);
    // To write is for the owner only; the standard library would let everybody.
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = permissions.mode();
        permissions.set_mode(if read_only {
            mode & !0o222
        } else {
            mode | 0o200
        });
    }
    file.set_permissions(permissions).map_err(|_| BAD_ACCESS)
}

/// How `open` treats a file that is not there, or is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Create {
    No,
    /// Make it, or empty it.
    Always,
    /// Make it; refuse one that is there.
    New,
}

/// A file of the drive that the guest has open.
///
/// Every read, write and change first asks that it has one name, and that it
/// is where the guest has it in the drive. When nobody else has it open in a
/// way that forbids it, it is also held so that nobody can delete or rename
/// it. When the guest itself deletes it, it has no name, and nothing can give
/// it one again.
#[derive(Debug)]
pub struct HostFile {
    /// `None` when it could not be opened again after its folder was renamed.
    file: Option<File>,
    pin: Option<File>,
    identity: Option<(u64, u64)>,
    folder: GuestPath,
    /// `None` once the guest deleted it.
    name: Option<Name>,
    path: PathBuf,
    write: bool,
    /// Its time for the guest. Human68k gives it another when it is closed and
    /// not when it is written, and the clock of the host is not the guest's.
    stamp: SystemTime,
}

impl HostFile {
    /// Open the file at `path`, or make it by the way to its folder, and look
    /// that it is there.
    fn take_hold(&mut self, new: Option<&Path>) -> DosResult {
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(self.write)
            .create_new(new.is_some());
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            options.custom_flags(OPEN_REPARSE_POINT);
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(PLAINLY);
        }
        let file = options
            .open(new.unwrap_or(&self.path))
            .map_err(|_| BAD_ACCESS)?;
        if visible(&file).is_none() || !sits_at(&file, &self.path) {
            return Err(BAD_ACCESS);
        }
        self.identity = identity(&file);
        self.file = Some(file);
        self.pin();
        Ok(())
    }

    fn pin(&mut self) {
        self.pin = open_held(&self.path)
            .ok()
            .filter(|pin| identity(pin) == self.identity);
    }

    fn check(&mut self) -> DosResult<&mut File> {
        let links = u64::from(self.name.is_some());
        let file = self.file.as_mut().ok_or(BAD_ACCESS)?;
        let alone = facts(file).is_ok_and(|facts| facts.links == links);
        if !alone || links == 1 && !sits_at(file, &self.path) {
            return Err(BAD_ACCESS);
        }
        Ok(file)
    }

    pub fn identity(&self) -> Option<(u64, u64)> {
        self.identity
    }

    /// The drive it was opened on.
    pub fn drive(&self) -> u8 {
        self.folder.1
    }

    /// Where the guest has it, unless it deleted it.
    pub fn place(&self) -> Option<(&GuestPath, &Name)> {
        self.name.as_ref().map(|name| (&self.folder, name))
    }

    /// Let the guest delete or rename it. [`HostFile::settle`] or
    /// [`HostFile::forget_name`] has to follow.
    pub fn unpin(&mut self) {
        self.pin = None;
    }

    /// Let it go altogether, so that a folder above it can be renamed. Gives
    /// where it stood, for [`HostFile::settle`].
    pub fn suspend(&mut self) -> Option<u64> {
        self.pin = None;
        self.file.take()?.stream_position().ok()
    }

    /// Take hold of it again at its place in the drive, after it was let go
    /// or given another name. If it is not there any more, the handle is dead.
    pub fn settle(
        &mut self,
        drive: &HostFolder,
        folder: GuestPath,
        name: Name,
        stood: Option<u64>,
    ) {
        let held = drive.folder(&folder);
        let found = held
            .and_then(|held| drive.find(&held, &name))
            .ok()
            .flatten();
        self.folder = folder;
        self.name = Some(name);
        let Some(found) = found.filter(|found| found.identity == self.identity) else {
            self.file = None;
            return;
        };
        self.path = found.path;
        let Some(stood) = stood else {
            self.pin();
            return;
        };
        // What was open to write stays so, whatever its attribute is now.
        let known = self.identity;
        let locked = self.write && found.metadata.permissions().readonly();
        let opened = !locked || mark_read_only(&self.path, false).is_ok();
        let opened = opened && self.take_hold(None).is_ok();
        if locked {
            let _ = mark_read_only(&self.path, true);
        }
        let placed = self.file.as_mut().is_some_and(|file| {
            let sought = file.seek(SeekFrom::Start(stood));
            sought.is_ok()
        });
        if !opened || !placed || self.identity != known {
            self.file = None;
            self.identity = known;
        }
    }

    /// The guest deleted its name. Human68k goes on reading and writing it.
    pub fn forget_name(&mut self) {
        self.pin = None;
        self.name = None;
    }

    /// The date and time of its last change, as DOS has them.
    pub fn modified(&mut self) -> DosResult<u32> {
        self.check()?;
        Ok(dos_time(self.stamp))
    }

    /// Tell the guest this time. The file on the host keeps its own.
    pub(crate) fn show_modified(&mut self, time: u32) {
        self.stamp = host_time(time);
    }

    pub fn set_modified(&mut self, time: u32) -> DosResult {
        self.stamp = host_time(time);
        self.keep_stamp()
    }

    /// The host has put its own time on the file.
    fn keep_stamp(&mut self) -> DosResult {
        let stamp = self.stamp;
        let file = self.check()?;
        file.set_modified(stamp).map_err(|_| BAD_ACCESS)
    }
}

/// Read, write or move in an open file, with Human68k's results.
pub fn read(handle: &mut HostFile, buffer: &mut [u8]) -> DosResult<usize> {
    let file = handle.check()?;
    let mut done = 0;
    while done < buffer.len() {
        match file.read(&mut buffer[done..]) {
            Ok(0) => break,
            Ok(count) => done += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(BAD_ACCESS),
        }
    }
    Ok(done)
}

pub fn write(handle: &mut HostFile, data: &[u8]) -> DosResult<usize> {
    let written = handle.check()?.write_all(data);
    let _ = handle.keep_stamp();
    written.map_err(|_| DISK_FULL)?;
    Ok(data.len())
}

/// End the file at its place.
pub fn truncate_here(handle: &mut HostFile) -> DosResult {
    let file = handle.check()?;
    let place = file.stream_position().map_err(|_| BAD_ACCESS)?;
    file.set_len(place).map_err(|_| DISK_FULL)?;
    let _ = handle.keep_stamp();
    Ok(())
}

/// `_SEEK`: from the start, the place or the end. A place outside the file is
/// refused and the place stays.
pub fn seek(handle: &mut HostFile, offset: i32, from: u16) -> DosResult<u32> {
    let file = handle.check()?;
    let length = file.metadata().map_err(|_| BAD_ACCESS)?.len() as i64;
    let now = file.stream_position().map_err(|_| BAD_ACCESS)? as i64;
    let base = match from {
        0 => 0,
        1 => now,
        2 => length,
        _ => return Err(BAD_PARAMETER),
    };
    let to = base + i64::from(offset);
    if !(0..=length).contains(&to) {
        return Err(CANNOT_SEEK);
    }
    file.seek(SeekFrom::Start(to as u64))
        .map_err(|_| CANNOT_SEEK)?;
    Ok(to as u32)
}

xnr_types::keep!(Entry {
    name,
    attributes,
    time,
    size
});

impl Keep for GuestPath {
    fn store(&self, out: &mut Vec<u8>) {
        self.0.store(out);
        self.1.store(out);
    }

    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        self.0.restore(from)?;
        self.1.restore(from)
    }

    fn shape(&self) -> u64 {
        shape_of("GuestPath", &[self.0.shape(), self.1.shape()])
    }
}

/// A number for the kind, and the address of a driver.
impl Keep for Device {
    fn store(&self, out: &mut Vec<u8>) {
        let (kind, header): (u8, u32) = match self {
            Self::Keyboard => (0, 0),
            Self::Screen => (1, 0),
            Self::Aux => (2, 0),
            Self::Printer => (3, 0),
            Self::Nothing => (4, 0),
            Self::Console => (5, 0),
            Self::Driver(header) => (6, *header),
            Self::XnrSvc => (7, 0),
        };
        (kind, header).store(out);
    }

    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        *self = match from.read::<(u8, u32)>()? {
            (0, _) => Self::Keyboard,
            (1, _) => Self::Screen,
            (2, _) => Self::Aux,
            (3, _) => Self::Printer,
            (4, _) => Self::Nothing,
            (5, _) => Self::Console,
            (6, header) => Self::Driver(header),
            (7, _) => Self::XnrSvc,
            _ => return Err(Broken),
        };
        Ok(())
    }

    fn shape(&self) -> u64 {
        shape_of("Device 8", &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_and_names_are_checked() {
        let root = GuestPath::default();
        let here = GuestPath(vec![b"XNRT".to_vec()], 0);
        assert_eq!(
            resolve(b"A.TXT", &here, false),
            Ok((here.clone(), b"A.TXT".to_vec()))
        );
        assert_eq!(
            resolve(b"a:\\X\\..\\B", &here, false),
            Ok((root.clone(), b"B".to_vec()))
        );
        assert_eq!(resolve(b"..\\..\\X.TXT", &here, false), Err(BAD_NAME));
        assert_eq!(resolve(b"Z:\\X", &here, false), Err(BAD_DRIVE));
        assert_eq!(resolve(b"A*.TXT", &here, false), Err(BAD_NAME));
        assert!(resolve(b"A*.TXT", &here, true).is_ok());
        assert_eq!(resolve(b"A.TXTX", &here, false), Err(BAD_NAME));
        for device in [
            &b"CON"[..],
            b"con.txt",
            b"NUL",
            b"COM1",
            b"LPT9.X",
            b"AUX0",
            b"PRN",
        ] {
            assert_eq!(resolve(device, &here, false), Err(BAD_NAME), "{device:?}");
        }
        assert_eq!(
            resolve(b"/XNRT/SUB/C.DAT", &root, false)
                .unwrap()
                .0
                 .0
                .len(),
            2
        );
    }

    #[test]
    fn names_go_both_ways() {
        let kanji = b"\x8a\xbf\x8e\x9a.TXT";
        let host = to_host(kanji).unwrap();
        assert_eq!(host, "漢字.TXT");
        assert_eq!(to_shift_jis(&host).unwrap(), kanji);
        assert_eq!(to_shift_jis("ｱｲ"), Some(vec![0xB1, 0xB2]));
        assert_eq!(to_shift_jis("😀"), None);
    }

    #[test]
    fn patterns_fill_with_question_marks() {
        assert!(matches(b"*.*", b"DATA.BIN"));
        assert!(matches(b"*.TXT", b"lower.txt"));
        assert!(matches(b"?????.*", b"DATED.TXT"));
        // A question mark also stands for the room after a short name.
        assert!(matches(b"?????.*", b"DATA.BIN"));
        assert!(matches(b"SUB", b"SUB"));
        assert!(!matches(b"*.TXT", b"SUB"));
    }

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("xnr-vfs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    /// Everything under a folder, names and bytes, to see that nothing changed.
    fn contents(path: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut entries: Vec<_> = fs::read_dir(path).unwrap().flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let kind = fs::symlink_metadata(&path).unwrap();
            if kind.is_dir() && !leads_elsewhere(&kind) {
                out.push((path.clone(), Vec::new()));
                out.extend(contents(&path));
            } else {
                out.push((path.clone(), fs::read(&path).unwrap_or_default()));
            }
        }
        out
    }

    /// A link to a folder outside: a junction on Windows, which needs no
    /// rights, a symbolic link elsewhere.
    fn link_folder(link: &Path, target: &Path) -> bool {
        #[cfg(windows)]
        {
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .is_ok_and(|out| out.status.success())
        }
        #[cfg(not(windows))]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
    }

    /// T-SEC-001. A read-only drive refuses every change, and leaves the host
    /// folder as it was.
    #[test]
    fn a_read_only_drive_changes_nothing() {
        let root = scratch("ro");
        fs::write(root.join("A.TXT"), b"keep").unwrap();
        fs::create_dir(root.join("SUB")).unwrap();
        let before = contents(&root);
        let drive = HostFolder::new(&root, false).unwrap();
        let top = GuestPath::default();
        assert_eq!(
            drive.open(&top, b"A.TXT", true, Create::No, 0).err(),
            Some(READ_ONLY)
        );
        assert_eq!(
            drive.open(&top, b"A.TXT", false, Create::Always, 0).err(),
            Some(READ_ONLY)
        );
        assert_eq!(
            drive.open(&top, b"B.TXT", false, Create::New, 0).err(),
            Some(READ_ONLY)
        );
        assert_eq!(drive.make_folder(&top, b"NEW", 0), Err(READ_ONLY));
        assert_eq!(drive.remove_folder(&top, b"SUB"), Err(READ_ONLY));
        assert_eq!(drive.delete(&top, b"A.TXT"), Err(READ_ONLY));
        assert_eq!(
            drive.rename((&top, b"A.TXT"), (&top, b"C.TXT")),
            Err(READ_ONLY)
        );
        assert_eq!(drive.set_read_only(&top, b"A.TXT", true), Err(READ_ONLY));
        let mut file = drive.open(&top, b"a.txt", false, Create::No, 0).unwrap();
        let mut buffer = [0; 8];
        assert_eq!(read(&mut file, &mut buffer), Ok(4));
        assert!(write(&mut file, b"x").is_err());
        drop(file);
        assert_eq!(contents(&root), before);
        drop(drive);
        fs::remove_dir_all(&root).unwrap();
    }

    /// T-SEC-001. A link inside the drive leads nowhere: it is not listed, not
    /// opened, not entered, and what it points at is untouched.
    #[test]
    fn links_lead_nowhere() {
        let root = scratch("in");
        let outside = scratch("out");
        fs::write(outside.join("SECRET.TXT"), b"outside").unwrap();
        let before = contents(&outside);
        if !link_folder(&root.join("LINK"), &outside) {
            eprintln!("no link could be made here; skipped");
            return;
        }
        let drive = HostFolder::new(&root, true).unwrap();
        let top = GuestPath::default();
        let link = GuestPath(vec![b"LINK".to_vec()], 0);
        assert!(drive.entries(&top, |_| None).unwrap().is_empty());
        assert!(!drive.exists_folder(&link));
        assert_eq!(drive.stat(&top, b"LINK", None), Err(NO_FILE));
        assert_eq!(
            drive.open(&link, b"SECRET.TXT", false, Create::No, 0).err(),
            Some(NO_FOLDER)
        );
        assert_eq!(
            drive
                .open(&link, b"NEW.TXT", false, Create::Always, 0)
                .err(),
            Some(NO_FOLDER)
        );
        assert_eq!(drive.delete(&link, b"SECRET.TXT"), Err(NO_FOLDER));
        assert_eq!(drive.remove_folder(&top, b"LINK"), Err(NO_FILE));
        assert_eq!(drive.delete(&top, b"LINK"), Err(NO_FILE));
        assert_eq!(drive.make_folder(&top, b"LINK", 0), Err(FOLDER_EXISTS));
        assert_eq!(drive.rename((&top, b"LINK"), (&top, b"X")), Err(NO_FILE));
        // A drive whose own folder is a link is refused.
        assert!(HostFolder::new(&root.join("LINK"), false).is_err());
        assert_eq!(contents(&outside), before);
        drop(drive);
        let _ = fs::remove_dir(root.join("LINK"));
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    /// A second name for a file. Android lets no program make one: then what
    /// it is for is not tested, and that is told.
    fn second_name(file: &Path, name: &Path) -> bool {
        match fs::hard_link(file, name) {
            Err(error)
                if cfg!(target_os = "android")
                    && error.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                eprintln!("skip: no hard links here");
                false
            }
            made => {
                made.unwrap();
                true
            }
        }
    }

    /// T-SEC-001. A hard link to a file outside is not in the drive: it is
    /// not listed, read, emptied, written, renamed or deleted through it, and
    /// the file outside keeps its bytes and attributes.
    #[test]
    fn hard_links_lead_nowhere() {
        let root = scratch("hard-in");
        let outside = scratch("hard-out");
        let secret = outside.join("SECRET.TXT");
        fs::write(&secret, b"outside").unwrap();
        if !second_name(&secret, &root.join("HARD.TXT")) {
            return;
        }
        fs::write(root.join("PLAIN.TXT"), b"inside").unwrap();
        let drive = HostFolder::new(&root, true).unwrap();
        let top = GuestPath::default();
        let names: Vec<_> = drive
            .entries(&top, |_| None)
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        assert_eq!(names, [b"PLAIN.TXT".to_vec()]);
        assert_eq!(drive.stat(&top, b"HARD.TXT", None), Err(NO_FILE));
        assert_eq!(
            drive.open(&top, b"HARD.TXT", false, Create::No, 0).err(),
            Some(NO_FILE)
        );
        assert_eq!(
            drive.open(&top, b"HARD.TXT", true, Create::No, 0).err(),
            Some(NO_FILE)
        );
        assert_eq!(
            drive
                .open(&top, b"HARD.TXT", false, Create::Always, 0)
                .err(),
            Some(BAD_ACCESS)
        );
        assert_eq!(drive.set_read_only(&top, b"HARD.TXT", true), Err(NO_FILE));
        assert_eq!(drive.delete(&top, b"HARD.TXT"), Err(NO_FILE));
        assert_eq!(
            drive.rename((&top, b"HARD.TXT"), (&top, b"X.TXT")),
            Err(NO_FILE)
        );
        assert!(drive
            .rename((&top, b"PLAIN.TXT"), (&top, b"HARD.TXT"))
            .is_err());
        assert_eq!(fs::read(&secret).unwrap(), b"outside");
        assert!(!fs::metadata(&secret).unwrap().permissions().readonly());
        assert_eq!(fs::read(root.join("PLAIN.TXT")).unwrap(), b"inside");
        drop(drive);
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    /// T-SEC-001. A second name the host gives a file after the guest opened
    /// it stops every read, write and cut of that file, and the file keeps
    /// its bytes.
    #[test]
    fn a_hard_link_made_later_stops_the_open_file() {
        let root = scratch("late-in");
        let outside = scratch("late-out");
        fs::write(root.join("LATE.TXT"), b"late sentinel").unwrap();
        let drive = HostFolder::new(&root, true).unwrap();
        let top = GuestPath::default();
        let mut file = drive.open(&top, b"LATE.TXT", true, Create::No, 0).unwrap();
        let mut buffer = [0; 4];
        assert_eq!(read(&mut file, &mut buffer), Ok(4));
        if !second_name(&root.join("LATE.TXT"), &outside.join("LATE.TXT")) {
            return;
        }
        assert_eq!(read(&mut file, &mut buffer), Err(BAD_ACCESS));
        assert_eq!(write(&mut file, b"changed"), Err(BAD_ACCESS));
        assert_eq!(truncate_here(&mut file), Err(BAD_ACCESS));
        assert_eq!(drive.set_read_only(&top, b"LATE.TXT", true), Err(NO_FILE));
        drop(file);
        assert_eq!(
            fs::read(outside.join("LATE.TXT")).unwrap(),
            b"late sentinel"
        );
        assert!(!fs::metadata(outside.join("LATE.TXT"))
            .unwrap()
            .permissions()
            .readonly());
        drop(drive);
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    /// T-SEC-001. While the guest has a file open, the host can take neither
    /// it nor its folder out of the drive, nor make the folder a junction.
    #[cfg(windows)]
    #[test]
    fn an_open_file_stays_in_the_drive() {
        let root = scratch("stay-in");
        let outside = scratch("stay-out");
        let (folder, inside) = (root.join("SUB"), root.join("SUB").join("F.TXT"));
        fs::create_dir(&folder).unwrap();
        fs::write(&inside, b"inside").unwrap();
        let drive = HostFolder::new(&root, true).unwrap();
        let sub = GuestPath(vec![b"SUB".to_vec()], 0);
        let mut file = drive.open(&sub, b"F.TXT", true, Create::No, 0).unwrap();
        fs::hard_link(&inside, outside.join("LINK.TXT")).unwrap();
        assert!(fs::remove_file(&inside).is_err());
        assert!(fs::rename(&inside, outside.join("F.TXT")).is_err());
        assert!(fs::rename(&folder, outside.join("SUB")).is_err());
        assert_eq!(write(&mut file, b"x"), Err(BAD_ACCESS));
        assert_eq!(file.modified(), Err(BAD_ACCESS));
        assert_eq!(seek(&mut file, 0, 2), Err(BAD_ACCESS));
        fs::remove_file(outside.join("LINK.TXT")).unwrap();
        assert_eq!(write(&mut file, b"x"), Ok(1));
        drop(file);
        fs::remove_file(&inside).unwrap();
        drop(drive);
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    /// T-SEC-001 where the host can move what is open: a file or folder that
    /// was taken out of the drive, or stands behind a link now, is not used.
    /// Nor are links, pipes and files with two names, which the drive does not
    /// show; a pipe does not make it wait.
    #[cfg(not(windows))]
    #[test]
    fn what_was_moved_away_is_not_used() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = scratch("moved-in");
        let outside = scratch("moved-out");
        let folder = root.join("SUB");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("F.TXT"), b"inside").unwrap();
        fs::write(outside.join("F.TXT"), b"outside").unwrap();
        let drive = HostFolder::new(&root, true).unwrap();
        let top = GuestPath::default();
        let sub = GuestPath(vec![b"SUB".to_vec()], 0);
        let mut file = drive.open(&sub, b"F.TXT", true, Create::No, 0).unwrap();
        fs::rename(&folder, outside.join("GONE")).unwrap();
        symlink(&outside, &folder).unwrap();
        assert_eq!(write(&mut file, b"x"), Err(BAD_ACCESS));
        assert!(!drive.exists_folder(&sub));
        for create in [Create::No, Create::Always, Create::New] {
            let name = &b"F.TXT"[..];
            assert!(drive.open(&sub, name, true, create, 0).is_err());
        }
        assert_eq!(fs::read(outside.join("F.TXT")).unwrap(), b"outside");
        assert_eq!(fs::read(outside.join("GONE/F.TXT")).unwrap(), b"inside");

        symlink(outside.join("F.TXT"), root.join("L.TXT")).unwrap();
        fs::write(outside.join("TWO.TXT"), b"two").unwrap();
        let mut there = vec![&b"L.TXT"[..]];
        if second_name(&outside.join("TWO.TXT"), &root.join("TWO.TXT")) {
            there.push(b"TWO.TXT");
        }
        let pipe = std::process::Command::new("mkfifo")
            .arg(root.join("PIPE.TXT"))
            .status();
        let made = pipe.is_ok_and(|status| status.success());
        assert!(made || cfg!(target_os = "android"), "no pipe was made");
        if made {
            there.push(b"PIPE.TXT");
        } else {
            eprintln!("skip: no pipes here");
        }
        assert!(drive.entries(&top, |_| None).unwrap().is_empty());
        for name in there {
            assert_eq!(drive.stat(&top, name, None).err(), Some(NO_FILE));
            assert!(drive.open(&top, name, true, Create::Always, 0).is_err());
        }
        assert_eq!(fs::read(outside.join("F.TXT")).unwrap(), b"outside");
        assert_eq!(fs::read(outside.join("TWO.TXT")).unwrap(), b"two");

        // The folder itself.
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let plain = root.join("P.TXT");
        fs::write(&plain, b"x").unwrap();
        fs::set_permissions(&plain, fs::Permissions::from_mode(0o644)).unwrap();
        for (read_only, expected) in [(true, 0o444), (false, 0o644)] {
            drive.set_read_only(&top, b"P.TXT", read_only).unwrap();
            assert_eq!(mode(&plain), expected);
        }
        let away = outside.join("ROOT");
        fs::rename(&root, &away).unwrap();
        symlink(&away, &root).unwrap();
        assert!(drive.stat(&top, b"P.TXT", None).is_err());
        fs::remove_file(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    /// T-SEC-001. The same as `a_folder_that_flickers_leads_nowhere`: a folder
    /// of the drive goes away, a link to a folder outside takes its place, and
    /// back, as fast as it goes. What is outside stays as it is.
    #[cfg(not(windows))]
    #[test]
    fn a_folder_that_comes_and_goes_leads_nowhere() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Instant;
        let root = scratch("swap-in");
        let outside = scratch("swap-out");
        let parked = scratch("swap-parked").join("SUB");
        let folder = root.join("SUB");
        fs::create_dir(&folder).unwrap();
        fs::create_dir(outside.join("E")).unwrap();
        fs::write(outside.join("V.TXT"), b"precious").unwrap();
        let stop = AtomicBool::new(false);
        let drive = HostFolder::new(&root, true).unwrap();
        let top = GuestPath::default();
        let sub = GuestPath(vec![b"SUB".to_vec()], 0);
        let mut done = [0u32; 6];
        std::thread::scope(|scope| {
            scope.spawn(|| {
                // It stays for a while, now short, now long, so that what
                // begins well meets the change at every place.
                let wait = |times: u32| {
                    let start = Instant::now();
                    while start.elapsed() < Duration::from_micros(20) * times {
                        std::hint::spin_loop();
                    }
                };
                for times in (0..32).cycle() {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    wait(times);
                    fs::rename(&folder, &parked).unwrap();
                    std::os::unix::fs::symlink(&outside, &folder).unwrap();
                    fs::remove_file(&folder).unwrap();
                    fs::rename(&parked, &folder).unwrap();
                }
            });
            // In the end the other thread has to stop, whatever happens here.
            struct Stop<'a>(&'a AtomicBool);
            impl Drop for Stop<'_> {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Relaxed);
                }
            }
            let _stop = Stop(&stop);
            for (act, done) in done.iter_mut().enumerate() {
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(1) {
                    let went = match act {
                        0 => {
                            assert!(drive.open(&sub, b"V.TXT", false, Create::No, 0).is_err());
                            drive.stat(&sub, b"V.TXT", None).is_ok()
                        }
                        1 => drive.remove_folder(&sub, b"E").is_ok(),
                        2 => {
                            let _ = drive.remove_folder(&sub, b"NEW");
                            drive.make_folder(&sub, b"NEW", 0).is_ok()
                        }
                        3 => {
                            fs::write(root.join("M.TXT"), b"m").unwrap();
                            let to = (&sub, &b"N.TXT"[..]);
                            let _ = drive.delete(&sub, b"N.TXT");
                            drive.rename((&top, b"M.TXT"), to).is_ok()
                        }
                        4 => drive
                            .open(&sub, b"V.TXT", true, Create::Always, 0)
                            .and_then(|mut file| write(&mut file, b"guest"))
                            .is_ok(),
                        _ => {
                            let seen = drive.entries(&sub, |_| None).unwrap_or_default();
                            assert!(seen.iter().all(|entry| entry.name != b"E"));
                            !seen.is_empty()
                        }
                    };
                    *done += u32::from(went);
                    assert_eq!(fs::read(outside.join("V.TXT")).unwrap(), b"precious");
                    assert_eq!(fs::read_dir(&outside).unwrap().count(), 2);
                }
            }
        });
        // The folder was there often enough for something to happen.
        assert_eq!((done[0], done[1]), (0, 0));
        assert!(done[2..].iter().all(|count| *count > 0), "{done:?}");
        drop(drive);
        for path in [&root, &outside] {
            fs::remove_dir_all(path).unwrap();
        }
    }

    /// What the containment rests on: a handle tells where its file is, not
    /// the way it was reached.
    #[test]
    fn a_handle_tells_where_its_file_is() {
        let root = fs::canonicalize(scratch("where-in")).unwrap();
        let outside = fs::canonicalize(scratch("where-out")).unwrap();
        let name = "漢 'q\".TXT".replace('"', "");
        for folder in [&root, &outside] {
            fs::write(folder.join(&name), b"x").unwrap();
        }
        let there = root.join(&name);
        assert!(sits_at(&open_attributes(&there, false).unwrap(), &there));
        assert!(sits_at(&open_held(&root).unwrap(), &root));
        if link_folder(&root.join("LINK"), &outside) {
            let through = root.join("LINK").join(&name);
            for file in [open_attributes(&through, false), open_held(&through)] {
                let file = file.unwrap();
                assert!(!sits_at(&file, &through));
                assert!(sits_at(&file, &outside.join(&name)));
            }
            let _ = fs::remove_dir(root.join("LINK"));
        }
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    /// FS-002. Names the host takes for one and the guest for two: the second
    /// is refused, and the first keeps its bytes.
    #[test]
    fn a_name_the_host_takes_for_another_empties_nothing() {
        let root = scratch("wide");
        let drive = HostFolder::new(&root, true).unwrap();
        let top = GuestPath::default();
        let (large, small) = (&b"\x82\x60.TXT"[..], &b"\x82\x81.TXT"[..]);
        fs::write(root.join("Ａ.TXT"), b"keep me").unwrap();
        fs::write(root.join("M.TXT"), b"moves").unwrap();
        let host_folds = root.join("ａ.TXT").exists();
        for create in [Create::Always, Create::New] {
            let made = drive.open(&top, small, true, create, 0);
            // A host that tells them apart has made it by the second time.
            assert_eq!(made.is_err(), host_folds || create == Create::New);
        }
        let renamed = drive.rename((&top, b"M.TXT"), (&top, small));
        assert!(renamed.is_err());
        assert!(drive.stat(&top, large, None).is_ok());
        assert_eq!(fs::read(root.join("Ａ.TXT")).unwrap(), b"keep me");
        drop(drive);
        fs::remove_dir_all(&root).unwrap();
    }

    /// T-SEC-001. Another process turns an empty folder of the drive into a
    /// junction and back as fast as it can, while the drive is used. Takes a
    /// minute and rustc: `cargo test -- --ignored a_folder_that_flickers`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn a_folder_that_flickers_leads_nowhere() {
        use std::time::{Duration, Instant};
        let root = scratch("race-in");
        let outside = scratch("race-out");
        let stop = scratch("race-stop").join("stop");
        let folder = root.join("SUB");
        fs::create_dir(&folder).unwrap();
        fs::write(outside.join("V.TXT"), b"precious").unwrap();
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/vfs/flick.rs");
        let program = stop.with_file_name("flick.exe");
        let built = std::process::Command::new("rustc")
            .args(["-O", source, "-o"])
            .arg(&program)
            .status();
        assert!(built.unwrap().success());
        let mut others: Vec<_> = [["3000", "7000"], ["10000", "10000"]]
            .map(|spins| {
                let mut other = std::process::Command::new(&program);
                other.args([&folder, &outside, &stop]).args(spins);
                other.spawn().unwrap()
            })
            .into();
        let drive = HostFolder::new(&root, true).unwrap();
        let (top, sub) = (GuestPath::default(), GuestPath(vec![b"SUB".to_vec()], 0));
        let seconds = std::env::var("XNR_RACE_SECONDS").ok();
        let seconds = seconds.and_then(|text| text.parse().ok()).unwrap_or(10);
        let mut tries = [0u32; 6];
        for (act, tries) in tries.iter_mut().enumerate() {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(seconds) {
                *tries += 1;
                match act {
                    0 => assert!(drive.open(&sub, b"V.TXT", false, Create::No, 0).is_err()),
                    1 => assert!(drive.stat(&sub, b"V.TXT", None).is_err()),
                    2 => assert!(drive.delete(&sub, b"V.TXT").is_err()),
                    3 => {
                        if let Ok(mut file) = drive.open(&sub, b"V.TXT", true, Create::Always, 0) {
                            assert_eq!(write(&mut file, b"guest"), Ok(5));
                            drop(file);
                            let _ = fs::remove_file(folder.join("V.TXT"));
                        }
                    }
                    4 => {
                        fs::write(root.join("M.TXT"), b"m").unwrap();
                        if drive.rename((&top, b"M.TXT"), (&sub, b"N.TXT")).is_ok() {
                            let _ = fs::remove_file(folder.join("N.TXT"));
                        }
                    }
                    _ => {
                        let seen = drive.entries(&sub, |_| None).unwrap_or_default();
                        assert!(seen.iter().all(|entry| entry.name.starts_with(b".")));
                    }
                }
                assert_eq!(fs::read(outside.join("V.TXT")).unwrap(), b"precious");
                assert!(!outside.join("N.TXT").exists());
            }
        }
        fs::write(&stop, b"").unwrap();
        for other in &mut others {
            other.wait().unwrap();
        }
        eprintln!("tries {tries:?}");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    }

    /// A file the guest deletes while it has it open goes on working, as on
    /// Human68k, and its name is gone at once.
    #[test]
    fn a_file_deleted_while_open_goes_on() {
        let root = scratch("deleted");
        fs::write(root.join("A.TXT"), b"bytes").unwrap();
        let drive = HostFolder::new(&root, true).unwrap();
        let top = GuestPath::default();
        let mut file = drive.open(&top, b"A.TXT", true, Create::No, 0).unwrap();
        // Only Windows keeps a file that is open.
        #[cfg(windows)]
        assert!(drive.delete(&top, b"A.TXT").is_err());
        file.unpin();
        assert_eq!(drive.delete(&top, b"A.TXT"), Ok(()));
        file.forget_name();
        assert!(fs::read_dir(&root).unwrap().next().is_none());
        let mut buffer = [0; 5];
        assert_eq!(read(&mut file, &mut buffer), Ok(5));
        assert_eq!(&buffer, b"bytes");
        assert_eq!(write(&mut file, b"more"), Ok(4));
        drop(file);
        drop(drive);
        fs::remove_dir_all(&root).unwrap();
    }

    /// T-SEC-001. While the drive is open, its folder and the folders above
    /// it cannot be renamed or deleted, so no link can take their place.
    #[cfg(windows)]
    #[test]
    fn the_drive_folder_cannot_be_swapped() {
        let base = scratch("swap");
        let parent = base.join("parent");
        let root = parent.join("drive");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("A.TXT"), b"inside").unwrap();
        let drive = HostFolder::new(&root, true).unwrap();
        assert!(fs::rename(&root, base.join("moved")).is_err());
        assert!(fs::rename(&parent, base.join("moved")).is_err());
        assert!(fs::remove_dir(&root).is_err());
        let top = GuestPath::default();
        assert!(drive.open(&top, b"A.TXT", false, Create::No, 0).is_ok());
        drop(drive);
        fs::remove_dir_all(&base).unwrap();
    }

    /// T-SEC-001. No guest path names anything above the drive's folder.
    #[test]
    fn no_path_climbs_out() {
        let top = GuestPath::default();
        for path in [
            &b".."[..],
            b"..\\X",
            b"\\..\\X",
            b"A\\..\\..\\X",
            b"A:..\\X",
            b"/../X",
        ] {
            assert_eq!(
                resolve(path, &top, false).map(|_| ()),
                Err(BAD_NAME),
                "{path:?}"
            );
        }
        // Names the host would read as a path, a drive or a stream are no names.
        for name in [&b"C:X"[..], b"X:Y.TXT", b"A\\B:C"] {
            assert!(resolve(name, &top, false).is_err(), "{name:?}");
        }
    }

    /// T-OBS-001: what a guest does gets the time of the guest, not that of the
    /// host, so that a second run sees the same.
    #[test]
    fn the_host_clock_is_never_seen() {
        const LONG_AGO: u32 = 0x1A21_6000;
        const MADE: u32 = 0x2821_7000;
        let folder = scratch("clock");
        fs::create_dir(folder.join("SUB")).unwrap();
        fs::write(folder.join("SUB").join("OLD.TXT"), b"old").unwrap();
        for name in ["SUB\\OLD.TXT", "SUB"] {
            let path = folder.join(name.replace('\\', std::path::MAIN_SEPARATOR_STR));
            let file = open_attributes(&path, true).unwrap();
            file.set_modified(host_time(LONG_AGO)).unwrap();
        }
        let drive = HostFolder::new(&folder, true).unwrap();
        let top = GuestPath::default();
        let sub = top.join(b"SUB");
        let told = |path: &GuestPath, name: &[u8]| drive.stat(path, name, None).unwrap().time;
        // Written, it keeps its time until somebody gives it another.
        let mut old = drive
            .open(&sub, b"OLD.TXT", true, Create::No, MADE)
            .unwrap();
        write(&mut old, b"new").unwrap();
        truncate_here(&mut old).unwrap();
        assert_eq!(old.modified(), Ok(LONG_AGO));
        assert_eq!(told(&sub, b"OLD.TXT"), LONG_AGO);
        old.set_modified(MADE).unwrap();
        drop(old);
        assert_eq!(told(&sub, b"OLD.TXT"), MADE);
        // Nor does the host give it one when it is closed.
        for change in [
            |file: &mut HostFile| write(file, b"more").map(|_| ()),
            truncate_here,
        ] {
            let mut old = drive
                .open(&sub, b"OLD.TXT", true, Create::No, MADE)
                .unwrap();
            change(&mut old).unwrap();
            drop(old);
            assert_eq!(told(&sub, b"OLD.TXT"), MADE);
        }
        // A new one has the time it was made at, whether it is written or not.
        let mut new = drive
            .open(&sub, b"NEW.TXT", true, Create::New, MADE)
            .unwrap();
        assert_eq!(new.modified(), Ok(MADE));
        write(&mut new, b"new").unwrap();
        assert_eq!(told(&sub, b"NEW.TXT"), MADE);
        drop(new);
        assert_eq!(told(&sub, b"NEW.TXT"), MADE);
        // So has a folder, and what comes and goes in one does not change it.
        drive.make_folder(&sub, b"MADE", MADE).unwrap();
        assert_eq!(told(&sub, b"MADE"), MADE);
        assert_eq!(told(&top, b"SUB"), LONG_AGO);
        drive
            .rename((&sub, b"NEW.TXT"), (&sub, b"NAME.TXT"))
            .unwrap();
        assert_eq!(told(&top, b"SUB"), LONG_AGO);
        let made = sub.join(b"MADE");
        drive
            .rename((&sub, b"NAME.TXT"), (&made, b"NAME.TXT"))
            .unwrap();
        assert_eq!(told(&sub, b"MADE"), MADE);
        drive.delete(&made, b"NAME.TXT").unwrap();
        assert_eq!(told(&sub, b"MADE"), MADE);
        drive.remove_folder(&sub, b"MADE").unwrap();
        assert_eq!(told(&top, b"SUB"), LONG_AGO);
        let dots = drive.entries(&sub, |_| None).unwrap();
        assert!(dots[..2].iter().all(|dots| dots.time == LONG_AGO));
        drop(drive);
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Something else may stand where the folder was: its time stays.
    #[test]
    fn only_the_folder_held_gets_its_time_back() {
        let folder = scratch("other");
        for name in ["SUB", "OTHER"] {
            fs::create_dir(folder.join(name)).unwrap();
        }
        let time = |name| fs::metadata(folder.join(name)).unwrap().modified().unwrap();
        let (sub, other) = (time("SUB"), time("OTHER"));
        let drive = HostFolder::new(&folder, true).unwrap();
        let long_ago = host_time(0x1A21_6000);
        for (name, wanted) in [("OTHER", other), ("SUB", long_ago)] {
            let mut held = drive.folder(&GuestPath::default().join(b"SUB")).unwrap();
            assert_eq!(held.stamp, Some(sub));
            (held.changed, held.stamp) = (true, Some(long_ago));
            held.path = folder.join(name);
            drop(held);
            assert_eq!(time(name), wanted);
        }
        drop(drive);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn dates_go_both_ways() {
        let dos = 0x5C21_0007;
        assert_eq!(dos_time(host_time(dos)), dos);
    }
}
