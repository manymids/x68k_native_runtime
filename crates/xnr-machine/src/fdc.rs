//! NEC μPD72065 floppy disk controller (`$E94000`–`$E940FF`) and the registers
//! for the drives beside it.
//!
//! Written from NEC's data sheets of the μPD765 family and "Inside X68000".
//! What comes from where, and what they leave open, is in
//! `docs/device-sources.md`. No operation takes time: heads arrive at once, and
//! the controller waits for whoever moves the data.

const SECTOR_BYTES: usize = 1024;
/// The code of that length in an ID.
const SECTOR_CODE: u8 = 3;
const SECTORS: u8 = 8;
const SIDES: usize = 2;
const CYLINDERS: u8 = 77;
const DISK_SECTORS: usize = CYLINDERS as usize * SIDES * SECTORS as usize;
/// The drives in the machine. The second never has a disk.
const DRIVES: usize = 2;

// Main status register.
const RQM: u8 = 0x80;
const TO_HOST: u8 = 0x40;
const NON_DMA: u8 = 0x20;
const BUSY: u8 = 0x10;

// Status register 0.
const ABNORMAL: u8 = 0x40;
const INVALID: u8 = 0x80;
const SEEK_END: u8 = 0x20;
const EQUIPMENT_CHECK: u8 = 0x10;
const NOT_READY: u8 = 0x08;

// Status register 1.
const END_OF_CYLINDER: u8 = 0x80;
const NO_DATA: u8 = 0x04;
const NOT_WRITABLE: u8 = 0x02;
const MISSING_MARK: u8 = 0x01;

// Status register 2.
const CONTROL_MARK: u8 = 0x40;
const WRONG_CYLINDER: u8 = 0x10;
const SCAN_EQUAL: u8 = 0x08;
const SCAN_FAILED: u8 = 0x04;

// Status register 3.
const READY: u8 = 0x20;
const TRACK_0: u8 = 0x10;

// The first byte of a command.
const MULTI_TRACK: u8 = 0x80;
const MFM: u8 = 0x40;
const SKIP: u8 = 0x20;

/// `$E94007`: the motor runs and the drive is selected.
const SELECT: u8 = 0x80;
/// `$E94005` when written.
const EJECT: u8 = 0x20;
/// `$E94005` when read.
const DISK_IN: u8 = 0x80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Read { deleted: bool },
    Write { deleted: bool },
    ReadTrack,
    ReadId,
    Format,
    Scan(Scan),
    Recalibrate,
    SenseInterrupt,
    Specify,
    SenseDrive,
    Seek,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scan {
    Equal,
    LowOrEqual,
    HighOrEqual,
}

impl Command {
    fn of(byte: u8) -> Self {
        // The bits above the code that a command may have set.
        let (command, options) = match byte & 0x1F {
            0x02 => (Self::ReadTrack, MFM | SKIP),
            0x03 => (Self::Specify, 0),
            0x04 => (Self::SenseDrive, 0),
            0x05 => (Self::Write { deleted: false }, MULTI_TRACK | MFM),
            0x06 => (Self::Read { deleted: false }, MULTI_TRACK | MFM | SKIP),
            0x07 => (Self::Recalibrate, 0),
            0x08 => (Self::SenseInterrupt, 0),
            0x09 => (Self::Write { deleted: true }, MULTI_TRACK | MFM),
            0x0A => (Self::ReadId, MFM),
            0x0C => (Self::Read { deleted: true }, MULTI_TRACK | MFM | SKIP),
            0x0D => (Self::Format, MFM),
            0x0F => (Self::Seek, 0),
            0x11 => (Self::Scan(Scan::Equal), MULTI_TRACK | MFM | SKIP),
            0x19 => (Self::Scan(Scan::LowOrEqual), MULTI_TRACK | MFM | SKIP),
            0x1D => (Self::Scan(Scan::HighOrEqual), MULTI_TRACK | MFM | SKIP),
            _ => return Self::Invalid,
        };
        if byte & 0xE0 & !options == 0 {
            command
        } else {
            Self::Invalid
        }
    }

    /// The bytes that the host writes before anything happens.
    fn length(self) -> usize {
        match self {
            Self::SenseInterrupt | Self::Invalid => 1,
            Self::ReadId | Self::Recalibrate | Self::SenseDrive => 2,
            Self::Specify | Self::Seek => 3,
            Self::Format => 6,
            Self::Read { .. } | Self::Write { .. } | Self::ReadTrack | Self::Scan(_) => 9,
        }
    }

    fn sends_to_host(self) -> bool {
        matches!(self, Self::Read { .. } | Self::ReadTrack)
    }
}

/// The ID field of a sector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Id {
    cylinder: u8,
    head: u8,
    record: u8,
    length: u8,
}

xnr_types::keep!(Id {
    cylinder,
    head,
    record,
    length,
});

#[derive(Debug, Clone, Default)]
pub struct Fdc {
    /// The disk in drive 0, sector by sector as in an XDF.
    disk: Option<Vec<u8>>,
    /// Which sectors have the mark of deleted data. An XDF does not say it.
    deleted: Vec<bool>,
    force_ready: bool,
    /// What was last written to `$E94005`.
    option: u8,
    /// What was last written to `$E94007`.
    access: u8,
    /// Where the head of each drive is.
    heads: [u8; DRIVES],
    /// Where the controller thinks that the head of each unit is.
    cylinders: [u8; 4],
    /// Status register 0 of each unit whose seek nobody has asked about yet.
    /// It has [`SEEK_END`] set, so 0 is none.
    seeks: [u8; 4],
    non_dma: bool,
    /// The bytes of the command, and after them the IDs of a format.
    command: Vec<u8>,
    /// What is left of the result, the next byte last.
    result: Vec<u8>,
    interrupt: bool,
    /// Whether a command moves data.
    moving: bool,
    id: Id,
    side: u8,
    /// Bytes of the sector that have been moved.
    done: usize,
    /// Sectors that have been moved.
    sectors: u8,
    /// All of the sector has been moved, and it is still open whether the
    /// transfer ends here.
    between: bool,
    status_1: u8,
    status_2: u8,
}

xnr_types::keep!(Fdc {
    disk,
    deleted,
    force_ready,
    option,
    access,
    heads,
    cylinders,
    seeks,
    non_dma,
    command,
    result,
    interrupt,
    moving,
    id,
    side,
    done,
    sectors,
    between,
    status_1,
    status_2,
});

impl Fdc {
    pub fn new() -> Self {
        Self::default()
    }

    /// Puts a disk in drive 0. A sector that is not wholly in the image is not
    /// on the disk.
    pub fn insert_xdf(&mut self, image: Vec<u8>) {
        self.disk = Some(image);
        self.deleted = vec![false; DISK_SECTORS];
    }

    /// The sound chip can hold the READY pin high.
    pub fn set_force_ready(&mut self, ready: bool) {
        self.force_ready = ready;
    }

    pub fn read(&mut self, address: u32) -> u8 {
        match address & 7 {
            1 => {
                self.go_on();
                self.main_status()
            }
            3 => {
                self.go_on();
                self.read_data()
            }
            5 if self.option & 1 != 0 && self.disk.is_some() => DISK_IN,
            _ => 0,
        }
    }

    pub fn write(&mut self, address: u32, value: u8) {
        match address & 7 {
            1 => self.auxiliary(value),
            3 => {
                self.go_on();
                self.write_data(value);
            }
            5 => {
                let released = self.option & !value;
                if value & EJECT != 0 && released & 1 != 0 {
                    self.disk = None;
                }
                self.option = value;
            }
            7 => self.access = value,
            _ => {}
        }
    }

    /// Whether a byte waits for the DMA controller.
    pub fn wants_data(&self) -> bool {
        self.moving && !self.non_dma && !self.between
    }

    /// The DMA controller has moved its last byte.
    pub fn terminal_count(&mut self) {
        if !self.moving {
            return;
        }
        match self.kind() {
            Command::Format => return self.end_format(),
            Command::Write { .. } if !self.between => {
                let done = self.done;
                if let Some(sector) = self.sector_mut() {
                    sector[done..].fill(0);
                }
            }
            _ => {}
        }
        self.id_after();
        self.finish(0);
    }

    /// Whether the interrupt pin has gone high since the last call.
    pub fn take_interrupt(&mut self) -> bool {
        self.go_on();
        std::mem::take(&mut self.interrupt)
    }

    fn kind(&self) -> Command {
        self.command
            .first()
            .map_or(Command::Invalid, |byte| Command::of(*byte))
    }

    fn unit(&self) -> usize {
        usize::from(self.command.get(1).map_or(0, |byte| byte & 3))
    }

    /// The drive that `$E94007` selects. The unit in a command does not.
    fn drive(&self) -> Option<usize> {
        let drive = usize::from(self.access & 3);
        (self.access & SELECT != 0 && drive < DRIVES).then_some(drive)
    }

    /// The disk under the heads, and the cylinder they are on.
    fn track(&self) -> Option<(&Vec<u8>, u8)> {
        let disk = self.disk.as_ref().filter(|_| self.drive() == Some(0))?;
        Some((disk, self.heads[0]))
    }

    fn ready(&self) -> bool {
        self.force_ready || self.track().is_some()
    }

    fn main_status(&self) -> u8 {
        let seeking = (0..4).filter(|unit| self.seeks[*unit] != 0);
        let seeking = seeking.fold(0, |bits, unit| bits | 1 << unit);
        seeking
            | if self.moving {
                let direction = if self.kind().sends_to_host() {
                    TO_HOST
                } else {
                    0
                };
                let polled = if self.non_dma { RQM | NON_DMA } else { 0 };
                BUSY | direction | polled
            } else if !self.result.is_empty() {
                RQM | TO_HOST | BUSY
            } else if !self.command.is_empty() {
                RQM | BUSY
            } else {
                RQM
            }
    }

    /// The commands of the μPD72065 that go to the status register.
    fn auxiliary(&mut self, value: u8) {
        match value {
            // Software reset. What SPECIFY has set stays.
            0x36 => {
                self.command.clear();
                self.result.clear();
                self.seeks = [0; 4];
                self.interrupt = false;
                self.moving = false;
                self.between = false;
            }
            // Reset standby answers like an invalid command.
            0x34 if !self.moving && self.command.is_empty() && self.result.is_empty() => {
                self.result.push(INVALID);
            }
            _ => {}
        }
    }

    fn read_data(&mut self) -> u8 {
        if !self.moving {
            return self.result.pop().unwrap_or(0);
        }
        if !self.kind().sends_to_host() {
            return 0;
        }
        let done = self.done;
        let byte = self.sector_mut().map_or(0, |sector| sector[done]);
        self.moved();
        byte
    }

    fn write_data(&mut self, value: u8) {
        if !self.moving {
            if self.result.is_empty() {
                self.command.push(value);
                if self.command.len() == self.kind().length() {
                    self.start();
                }
            }
            return;
        }
        let done = self.done;
        match self.kind() {
            Command::Write { .. } => {
                if let Some(sector) = self.sector_mut() {
                    sector[done] = value;
                }
                self.moved();
            }
            Command::Scan(scan) => {
                let disk = self.sector_mut().map_or(0, |sector| sector[done]);
                self.compare(scan, disk, value);
                self.moved();
                if self.between && self.status_2 & SCAN_FAILED == 0 {
                    self.finish(0);
                }
            }
            Command::Format => {
                self.command.push(value);
                self.interrupt |= self.non_dma;
                if self.command.len() == Command::Format.length() + 4 * usize::from(SECTORS) {
                    self.end_format();
                }
            }
            _ => {}
        }
    }

    /// One byte of the sector has been moved.
    fn moved(&mut self) {
        self.done += 1;
        self.between = self.done == SECTOR_BYTES;
        self.interrupt |= self.non_dma && !self.between;
    }

    fn compare(&mut self, scan: Scan, disk: u8, host: u8) {
        if disk == host || host == 0xFF {
            return;
        }
        self.status_2 &= !SCAN_EQUAL;
        let holds = match scan {
            Scan::Equal => false,
            Scan::LowOrEqual => disk < host,
            Scan::HighOrEqual => disk > host,
        };
        if !holds {
            self.status_2 |= SCAN_FAILED;
        }
    }

    fn start(&mut self) {
        self.status_1 = 0;
        self.status_2 = 0;
        self.side = self.command.get(1).map_or(0, |byte| byte >> 2 & 1);
        let unit = self.unit();
        let address = self.side << 2 | unit as u8;
        match self.kind() {
            Command::Invalid => self.answer(&[INVALID]),
            Command::Specify => {
                self.non_dma = self.command[2] & 1 != 0;
                self.command.clear();
            }
            Command::SenseDrive => {
                let ready = if self.ready() { READY } else { 0 };
                let home = self.drive().is_some_and(|drive| self.heads[drive] == 0);
                let track_0 = if home { TRACK_0 } else { 0 };
                self.answer(&[ready | track_0 | address]);
            }
            Command::SenseInterrupt => match self.seeks.iter().position(|seek| *seek != 0) {
                Some(unit) => {
                    let status = std::mem::take(&mut self.seeks[unit]);
                    self.answer(&[status, self.cylinders[unit]]);
                    // The pin goes high again for the next one.
                    self.interrupt = self.seeks.iter().any(|seek| *seek != 0);
                }
                None => self.answer(&[INVALID]),
            },
            Command::Recalibrate => {
                self.cylinders[unit] = 0;
                let failed = match self.drive() {
                    _ if !self.ready() => ABNORMAL | NOT_READY,
                    Some(drive) => {
                        self.heads[drive] = 0;
                        0
                    }
                    // No drive says that its head is on track 0.
                    None => ABNORMAL | EQUIPMENT_CHECK,
                };
                self.end_seek(unit, failed | unit as u8);
            }
            Command::Seek => {
                let failed = if self.ready() {
                    self.seek(unit, self.command[2]);
                    0
                } else {
                    ABNORMAL | NOT_READY
                };
                self.end_seek(unit, failed | address);
            }
            Command::ReadId => self.read_id(),
            Command::Format => self.start_format(),
            Command::Read { .. }
            | Command::Write { .. }
            | Command::ReadTrack
            | Command::Scan(_) => {
                self.id = Id {
                    cylinder: self.command[2],
                    head: self.command[3],
                    record: self.command[4],
                    length: self.command[5],
                };
                self.sectors = 0;
                if self.ready() {
                    self.moving = true;
                    self.open();
                } else {
                    self.finish(ABNORMAL | NOT_READY);
                }
            }
        }
    }

    /// The result of a command that raises no interrupt.
    fn answer(&mut self, bytes: &[u8]) {
        self.command.clear();
        self.result = bytes.iter().rev().copied().collect();
    }

    /// The controller sends as many steps as it thinks the way is long.
    fn seek(&mut self, unit: usize, to: u8) {
        let from = std::mem::replace(&mut self.cylinders[unit], to);
        if let Some(drive) = self.drive() {
            let at = i32::from(self.heads[drive]) + i32::from(to) - i32::from(from);
            self.heads[drive] = at.clamp(0, i32::from(CYLINDERS) - 1) as u8;
        }
    }

    fn end_seek(&mut self, unit: usize, status: u8) {
        self.command.clear();
        self.seeks[unit] = SEEK_END | status;
        self.interrupt = true;
    }

    /// Ends a command with the seven bytes of its result.
    fn finish(&mut self, status_0: u8) {
        let status_0 = status_0 | self.side << 2 | self.unit() as u8;
        let Id {
            cylinder,
            head,
            record,
            length,
        } = self.id;
        self.moving = false;
        self.between = false;
        self.answer(&[
            status_0,
            self.status_1,
            self.status_2,
            cylinder,
            head,
            record,
            length,
        ]);
        self.interrupt = true;
    }

    /// Where a sector of the track under the heads is in the image.
    fn place(&self, record: u8) -> Option<usize> {
        let (disk, cylinder) = self.track()?;
        if !(1..=SECTORS).contains(&record) {
            return None;
        }
        let track = usize::from(cylinder) * SIDES + usize::from(self.side);
        let place = track * usize::from(SECTORS) + usize::from(record) - 1;
        ((place + 1) * SECTOR_BYTES <= disk.len()).then_some(place)
    }

    /// The sector that passes while `sectors` others have passed since the
    /// index, or that has the ID.
    fn current(&self) -> u8 {
        if self.kind() == Command::ReadTrack {
            self.sectors % SECTORS + 1
        } else {
            self.id.record
        }
    }

    fn sector_mut(&mut self) -> Option<&mut [u8]> {
        let start = self.place(self.current())? * SECTOR_BYTES;
        self.disk.as_mut()?.get_mut(start..start + SECTOR_BYTES)
    }

    /// Looks for the sector to move next, or ends the command.
    fn open(&mut self) {
        loop {
            self.done = 0;
            self.between = false;
            let cylinder = self.track().map(|(_, cylinder)| cylinder);
            let Some(cylinder) = cylinder.filter(|_| self.place(1).is_some()) else {
                self.status_1 |= MISSING_MARK;
                return self.finish(ABNORMAL);
            };
            let record = self.current();
            let found = Id {
                cylinder,
                head: self.side,
                record,
                length: SECTOR_CODE,
            };
            let place = self.place(record);
            let kind = self.kind();
            if kind == Command::ReadTrack {
                if place.is_none() {
                    self.status_1 |= MISSING_MARK;
                    return self.finish(ABNORMAL);
                }
                if found != self.id {
                    self.status_1 |= NO_DATA;
                }
                self.interrupt |= self.non_dma;
                return;
            }
            let Some(place) = place.filter(|_| found == self.id) else {
                self.status_1 |= NO_DATA;
                if self.id.cylinder != cylinder {
                    self.status_2 |= WRONG_CYLINDER;
                }
                return self.finish(ABNORMAL);
            };
            let wanted = match kind {
                Command::Write { deleted } => {
                    self.deleted[place] = deleted;
                    deleted
                }
                Command::Read { deleted } => deleted,
                _ => false,
            };
            if self.deleted[place] != wanted {
                if self.command[0] & SKIP != 0 {
                    if self.next() {
                        continue;
                    }
                    return;
                }
                self.status_2 |= CONTROL_MARK;
            }
            if let Command::Scan(_) = kind {
                self.status_2 = self.status_2 & !SCAN_FAILED | SCAN_EQUAL;
            }
            self.interrupt |= self.non_dma;
            return;
        }
    }

    /// Goes on after a sector that no terminal count has ended.
    fn go_on(&mut self) {
        if !self.between {
            return;
        }
        if self.kind() != Command::ReadTrack && self.status_2 & CONTROL_MARK != 0 {
            self.id_after();
            self.finish(0);
        } else if self.next() {
            self.open();
        }
    }

    /// Moves to the next sector, or ends the command at the last one.
    fn next(&mut self) -> bool {
        let last = self.command[6];
        let step = match self.kind() {
            Command::ReadTrack => {
                self.sectors = self.sectors.wrapping_add(1);
                if self.sectors >= last {
                    self.finish(0);
                    return false;
                }
                self.id.record = self.id.record.wrapping_add(1);
                return true;
            }
            // Every sector, or every other one.
            Command::Scan(_) if self.command[8] == 2 => 2,
            _ => 1,
        };
        let left = last.checked_sub(self.id.record);
        if left.is_none_or(|left| left >= step) {
            self.id.record = self.id.record.wrapping_add(step);
            return true;
        }
        if self.command[0] & MULTI_TRACK != 0 && self.side == 0 {
            self.side = 1;
            self.id.head ^= 1;
            self.id.record = 1;
            return true;
        }
        if let Command::Scan(_) = self.kind() {
            self.finish(0);
        } else {
            self.status_1 |= END_OF_CYLINDER;
            self.finish(ABNORMAL);
        }
        false
    }

    /// The ID in the result after a terminal count: of the sector that follows.
    fn id_after(&mut self) {
        if self.id.record != self.command[6] {
            self.id.record = self.id.record.wrapping_add(1);
            return;
        }
        self.id.record = 1;
        let both = self.command[0] & MULTI_TRACK != 0;
        if both {
            self.id.head ^= 1;
        }
        if !both || self.side == 1 {
            self.id.cylinder = self.id.cylinder.wrapping_add(1);
        }
    }

    fn read_id(&mut self) {
        self.id = Id::default();
        if !self.ready() {
            return self.finish(ABNORMAL | NOT_READY);
        }
        match self.track().filter(|_| self.place(1).is_some()) {
            Some((_, cylinder)) => {
                self.id = Id {
                    cylinder,
                    head: self.side,
                    record: 1,
                    length: SECTOR_CODE,
                };
                self.finish(0);
            }
            None => {
                self.status_1 = MISSING_MARK | NO_DATA;
                self.finish(ABNORMAL);
            }
        }
    }

    /// An image holds one format only. Another is refused as on a disk that
    /// cannot be written.
    fn start_format(&mut self) {
        self.id = Id {
            length: self.command[2],
            ..Id::default()
        };
        if !self.ready() {
            self.finish(ABNORMAL | NOT_READY);
        } else if self.track().is_none() {
            self.status_1 = MISSING_MARK;
            self.finish(ABNORMAL);
        } else if self.command[2..4] != [SECTOR_CODE, SECTORS] {
            self.status_1 = NOT_WRITABLE;
            self.finish(ABNORMAL);
        } else {
            self.moving = true;
            self.interrupt |= self.non_dma;
        }
    }

    fn end_format(&mut self) {
        let side = self.side;
        let Some(cylinder) = self.track().map(|(_, cylinder)| cylinder) else {
            self.status_1 = MISSING_MARK;
            return self.finish(ABNORMAL);
        };
        let ids = self.command.split_off(Command::Format.length());
        let (ids, _) = ids.as_chunks::<4>();
        let fits = |id: &[u8; 4]| {
            id[..2] == [cylinder, side] && (1..=SECTORS).contains(&id[2]) && id[3] == SECTOR_CODE
        };
        if !ids.iter().all(fits) {
            self.status_1 = NOT_WRITABLE;
            return self.finish(ABNORMAL);
        }
        let fill = self.command[5];
        if let Some(disk) = self.disk.as_mut() {
            // The tracks that a short image lacks come to be.
            if disk.len() < DISK_SECTORS * SECTOR_BYTES {
                disk.resize(DISK_SECTORS * SECTOR_BYTES, 0);
            }
        }
        for id in ids {
            if let Some(place) = self.place(id[2]) {
                self.deleted[place] = false;
                if let Some(disk) = self.disk.as_mut() {
                    disk[place * SECTOR_BYTES..][..SECTOR_BYTES].fill(fill);
                }
            }
        }
        self.finish(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xnr_types::keep::{Keep, Source};

    const STATUS: u32 = 0x00E9_4001;
    const DATA: u32 = 0x00E9_4003;
    const OPTION: u32 = 0x00E9_4005;
    const ACCESS: u32 = 0x00E9_4007;

    const READ: u8 = 0x46;
    const WRITE: u8 = 0x45;

    /// Every byte of a sector tells which one it is.
    fn mark(cylinder: u8, side: u8, record: u8) -> u8 {
        cylinder.wrapping_mul(19) ^ (side * 8 + record)
    }

    fn image() -> Vec<u8> {
        let mut image = Vec::new();
        for cylinder in 0..CYLINDERS {
            for side in 0..2 {
                for record in 1..=SECTORS {
                    image.extend([mark(cylinder, side, record); SECTOR_BYTES]);
                }
            }
        }
        image
    }

    /// Drive 0 is selected and has a disk.
    fn loaded() -> Fdc {
        let mut fdc = Fdc::new();
        fdc.insert_xdf(image());
        fdc.write(ACCESS, 0x80);
        fdc
    }

    fn command(fdc: &mut Fdc, bytes: &[u8]) {
        for byte in bytes {
            assert_eq!(fdc.read(STATUS) & 0xE0, RQM);
            fdc.write(DATA, *byte);
        }
    }

    fn result(fdc: &mut Fdc) -> Vec<u8> {
        let mut bytes = Vec::new();
        while fdc.read(STATUS) & 0xF0 == RQM | TO_HOST | BUSY {
            bytes.push(fdc.read(DATA));
        }
        assert_eq!(fdc.read(STATUS) & 0xF0, RQM);
        bytes
    }

    fn seek(fdc: &mut Fdc, unit: u8, cylinder: u8) {
        command(fdc, &[0x0F, unit, cylinder]);
        assert!(fdc.take_interrupt());
        command(fdc, &[0x08]);
        assert_eq!(result(fdc), [SEEK_END | unit, cylinder]);
    }

    /// Takes up to `count` bytes as the DMA controller does. The terminal count
    /// comes with the last.
    fn receive(fdc: &mut Fdc, count: usize) -> Vec<u8> {
        fdc.interrupt = false;
        let mut bytes = Vec::new();
        while bytes.len() < count && fdc.wants_data() {
            bytes.push(fdc.read(DATA));
            if bytes.len() == count {
                fdc.terminal_count();
            } else if fdc.take_interrupt() {
                fdc.interrupt = true;
                break;
            }
        }
        bytes
    }

    fn send(fdc: &mut Fdc, bytes: &[u8]) -> usize {
        for (index, byte) in bytes.iter().enumerate() {
            if !fdc.wants_data() {
                return index;
            }
            fdc.write(DATA, *byte);
            if index + 1 == bytes.len() {
                fdc.terminal_count();
            } else if fdc.take_interrupt() {
                fdc.interrupt = true;
            }
        }
        bytes.len()
    }

    #[test]
    fn specify_has_no_result_and_no_interrupt() {
        let mut fdc = loaded();
        command(&mut fdc, &[0x03, 0xDF]);
        assert_eq!(fdc.read(STATUS), RQM | BUSY);
        command(&mut fdc, &[0x02]);
        assert_eq!(fdc.read(STATUS), RQM);
        assert!(!fdc.take_interrupt());
        assert!(!fdc.non_dma);
    }

    #[test]
    fn sense_drive_status_tells_ready_and_track_0() {
        let mut fdc = loaded();
        command(&mut fdc, &[0x04, 0x04]);
        assert_eq!(result(&mut fdc), [READY | TRACK_0 | 4]);
        assert!(!fdc.take_interrupt());
        seek(&mut fdc, 0, 5);
        command(&mut fdc, &[0x04, 0]);
        assert_eq!(result(&mut fdc), [READY]);
        // Drive 1 has no disk, and its head is still on track 0.
        fdc.write(ACCESS, 0x81);
        command(&mut fdc, &[0x04, 1]);
        assert_eq!(result(&mut fdc), [TRACK_0 | 1]);
        fdc.write(ACCESS, 0);
        command(&mut fdc, &[0x04, 0]);
        assert_eq!(result(&mut fdc), [0]);
    }

    #[test]
    fn seek_and_recalibrate_wait_for_sense_interrupt() {
        let mut fdc = loaded();
        command(&mut fdc, &[0x0F, 0x04, 40]);
        assert_eq!(fdc.read(STATUS), RQM | 1);
        assert!(fdc.take_interrupt());
        assert!(!fdc.take_interrupt());
        command(&mut fdc, &[0x08]);
        assert_eq!(result(&mut fdc), [SEEK_END | 4, 40]);
        assert_eq!(fdc.read(STATUS), RQM);
        assert_eq!(fdc.heads[0], 40);
        command(&mut fdc, &[0x07, 0]);
        assert_eq!(fdc.read(STATUS), RQM | 1);
        assert!(fdc.take_interrupt());
        command(&mut fdc, &[0x08]);
        assert_eq!(result(&mut fdc), [SEEK_END, 0]);
        assert_eq!(fdc.heads[0], 0);
        // Nothing is left to ask about.
        command(&mut fdc, &[0x08]);
        assert_eq!(result(&mut fdc), [INVALID]);
        assert!(!fdc.take_interrupt());
    }

    #[test]
    fn two_seeks_are_asked_about_one_by_one() {
        let mut fdc = loaded();
        command(&mut fdc, &[0x0F, 0, 3]);
        fdc.force_ready = true;
        fdc.write(ACCESS, 0x81);
        command(&mut fdc, &[0x0F, 1, 7]);
        assert_eq!(fdc.read(STATUS), RQM | 3);
        assert!(fdc.take_interrupt());
        command(&mut fdc, &[0x08]);
        assert_eq!(result(&mut fdc), [SEEK_END, 3]);
        assert!(fdc.take_interrupt());
        command(&mut fdc, &[0x08]);
        assert_eq!(result(&mut fdc), [SEEK_END | 1, 7]);
        assert!(!fdc.take_interrupt());
        assert_eq!(fdc.heads, [3, 7]);
    }

    #[test]
    fn a_head_stops_at_the_last_cylinder() {
        let mut fdc = loaded();
        seek(&mut fdc, 0, 200);
        assert_eq!(fdc.heads[0], CYLINDERS - 1);
        seek(&mut fdc, 0, 0);
        assert_eq!(fdc.heads[0], 0);
    }

    #[test]
    fn drives_without_a_disk_and_without_a_drive() {
        let cases = [
            // An empty drive, and with the READY pin held high.
            (1, false, SEEK_END | ABNORMAL | NOT_READY),
            (1, true, SEEK_END),
            // No drive at all.
            (2, false, SEEK_END | ABNORMAL | NOT_READY),
            (2, true, SEEK_END | ABNORMAL | EQUIPMENT_CHECK),
        ];
        for (drive, forced, expected) in cases {
            let mut fdc = loaded();
            fdc.set_force_ready(forced);
            fdc.write(ACCESS, 0x80 | drive);
            command(&mut fdc, &[0x07, drive]);
            assert!(fdc.take_interrupt());
            command(&mut fdc, &[0x08]);
            assert_eq!(result(&mut fdc), [expected | drive, 0]);

            command(&mut fdc, &[READ, drive, 0, 0, 1, 3, 8, 0x74, 0xFF]);
            assert!(!fdc.wants_data());
            assert!(fdc.take_interrupt());
            let (status_0, status_1) = if forced {
                (ABNORMAL, MISSING_MARK)
            } else {
                (ABNORMAL | NOT_READY, 0)
            };
            assert_eq!(
                result(&mut fdc),
                [status_0 | drive, status_1, 0, 0, 0, 1, 3]
            );
        }
    }

    #[test]
    fn read_id_tells_where_the_head_is() {
        let mut fdc = loaded();
        seek(&mut fdc, 0, 12);
        command(&mut fdc, &[0x4A, 4]);
        assert!(fdc.take_interrupt());
        assert_eq!(result(&mut fdc), [4, 0, 0, 12, 1, 1, 3]);
        fdc.insert_xdf(Vec::new());
        command(&mut fdc, &[0x4A, 0]);
        let missing = [ABNORMAL, MISSING_MARK | NO_DATA, 0, 0, 0, 0, 0];
        assert_eq!(result(&mut fdc), missing);
    }

    #[test]
    fn read_goes_on_until_the_terminal_count() {
        let mut fdc = loaded();
        seek(&mut fdc, 0, 2);
        command(&mut fdc, &[READ, 0, 2, 0, 3, 3, 8, 0x74, 0xFF]);
        assert_eq!(fdc.read(STATUS), TO_HOST | BUSY);
        let bytes = receive(&mut fdc, 2 * SECTOR_BYTES);
        assert_eq!(bytes[..SECTOR_BYTES], [mark(2, 0, 3); SECTOR_BYTES]);
        assert_eq!(bytes[SECTOR_BYTES..], [mark(2, 0, 4); SECTOR_BYTES]);
        assert!(fdc.take_interrupt());
        assert_eq!(result(&mut fdc), [0, 0, 0, 2, 0, 5, 3]);
        // In the middle of a sector the next one is named as well.
        command(&mut fdc, &[READ, 0, 2, 0, 3, 3, 8, 0x74, 0xFF]);
        assert_eq!(receive(&mut fdc, 10).len(), 10);
        assert_eq!(result(&mut fdc), [0, 0, 0, 2, 0, 4, 3]);
    }

    #[test]
    fn the_id_after_the_last_sector() {
        // Multi-track, side, and then C, H and R of the result.
        let cases = [
            (0x00, 0, [2, 0, 1]),
            (0x00, 1, [2, 1, 1]),
            (0x80, 0, [1, 1, 1]),
            (0x80, 1, [2, 0, 1]),
        ];
        for (multi, side, [cylinder, head, record]) in cases {
            let mut fdc = loaded();
            seek(&mut fdc, 0, 1);
            command(
                &mut fdc,
                &[READ | multi, side << 2, 1, side, 8, 3, 8, 0x74, 0xFF],
            );
            assert_eq!(receive(&mut fdc, SECTOR_BYTES).len(), SECTOR_BYTES);
            assert_eq!(
                result(&mut fdc),
                [side << 2, 0, 0, cylinder, head, record, 3]
            );
        }
    }

    #[test]
    fn multi_track_goes_on_to_the_other_side() {
        let mut fdc = loaded();
        seek(&mut fdc, 0, 1);
        command(&mut fdc, &[READ | 0x80, 0, 1, 0, 8, 3, 8, 0x74, 0xFF]);
        let bytes = receive(&mut fdc, 2 * SECTOR_BYTES);
        assert_eq!(bytes[..SECTOR_BYTES], [mark(1, 0, 8); SECTOR_BYTES]);
        assert_eq!(bytes[SECTOR_BYTES..], [mark(1, 1, 1); SECTOR_BYTES]);
        assert_eq!(result(&mut fdc), [4, 0, 0, 1, 1, 2, 3]);
    }

    #[test]
    fn a_track_ends_without_a_terminal_count() {
        for (multi, count, head) in [(0, 1, 0), (0x80, 9, 1)] {
            let mut fdc = loaded();
            command(&mut fdc, &[READ | multi, 0, 0, 0, 8, 3, 8, 0x74, 0xFF]);
            let bytes = receive(&mut fdc, usize::MAX);
            assert_eq!(bytes.len(), count * SECTOR_BYTES);
            assert!(fdc.take_interrupt());
            let status_0 = ABNORMAL | head << 2;
            let expected = [status_0, END_OF_CYLINDER, 0, 0, head, 8, 3];
            assert_eq!(result(&mut fdc), expected);
        }
    }

    #[test]
    fn a_sector_that_is_not_there() {
        let cases = [
            // R, H, N and C that no sector of the track has.
            ([0, 0, 9, 3], 0),
            ([0, 1, 1, 3], 0),
            ([0, 0, 1, 2], 0),
            ([1, 0, 1, 3], WRONG_CYLINDER),
        ];
        for ([cylinder, head, record, length], status_2) in cases {
            let mut fdc = loaded();
            command(
                &mut fdc,
                &[READ, 0, cylinder, head, record, length, 8, 0x74, 0xFF],
            );
            assert!(!fdc.wants_data());
            assert!(fdc.take_interrupt());
            let expected = [ABNORMAL, NO_DATA, status_2, cylinder, head, record, length];
            assert_eq!(result(&mut fdc), expected);
        }
    }

    #[test]
    fn a_short_image_has_only_whole_sectors() {
        let mut fdc = loaded();
        fdc.insert_xdf(vec![7; SECTOR_BYTES * 2 + 100]);
        command(&mut fdc, &[READ, 0, 0, 0, 2, 3, 8, 0x74, 0xFF]);
        assert_eq!(receive(&mut fdc, usize::MAX), [7; SECTOR_BYTES]);
        assert_eq!(result(&mut fdc), [ABNORMAL, NO_DATA, 0, 0, 0, 3, 3]);
        seek(&mut fdc, 0, 76);
        command(&mut fdc, &[WRITE, 0, 76, 0, 1, 3, 8, 0x74, 0xFF]);
        assert_eq!(result(&mut fdc), [ABNORMAL, MISSING_MARK, 0, 76, 0, 1, 3]);
    }

    #[test]
    fn write_changes_its_sectors_only() {
        let mut fdc = loaded();
        seek(&mut fdc, 0, 3);
        command(&mut fdc, &[WRITE, 4, 3, 1, 7, 3, 8, 0x74, 0xFF]);
        assert_eq!(fdc.read(STATUS), BUSY);
        assert_eq!(send(&mut fdc, &[0xA5; SECTOR_BYTES + 3]), SECTOR_BYTES + 3);
        assert!(fdc.take_interrupt());
        assert_eq!(result(&mut fdc), [4, 0, 0, 4, 1, 1, 3]);
        let mut expected = image();
        let start = ((3 * 2 + 1) * 8 + 6) * SECTOR_BYTES;
        expected[start..start + SECTOR_BYTES + 3].fill(0xA5);
        // The rest of the sector is zeros.
        expected[start + SECTOR_BYTES + 3..start + 2 * SECTOR_BYTES].fill(0);
        assert!(fdc.disk == Some(expected));
    }

    #[test]
    fn a_write_past_the_last_sector_ends() {
        let mut fdc = loaded();
        command(&mut fdc, &[WRITE, 0, 0, 0, 8, 3, 8, 0x74, 0xFF]);
        assert_eq!(send(&mut fdc, &[1; 2 * SECTOR_BYTES]), SECTOR_BYTES);
        let expected = [ABNORMAL, END_OF_CYLINDER, 0, 0, 0, 8, 3];
        assert_eq!(result(&mut fdc), expected);
    }

    #[test]
    fn deleted_data_has_a_mark() {
        let mut fdc = loaded();
        command(&mut fdc, &[0x49, 0, 0, 0, 2, 3, 8, 0x74, 0xFF]);
        send(&mut fdc, &[9; SECTOR_BYTES]);
        assert_eq!(result(&mut fdc), [0, 0, 0, 0, 0, 3, 3]);
        // The transfer ends after that sector.
        command(&mut fdc, &[READ, 0, 0, 0, 1, 3, 8, 0x74, 0xFF]);
        let bytes = receive(&mut fdc, usize::MAX);
        assert_eq!(bytes.len(), 2 * SECTOR_BYTES);
        assert_eq!(result(&mut fdc), [0, 0, CONTROL_MARK, 0, 0, 3, 3]);
        // Or it is left out.
        command(&mut fdc, &[READ | SKIP, 0, 0, 0, 1, 3, 8, 0x74, 0xFF]);
        let bytes = receive(&mut fdc, 2 * SECTOR_BYTES);
        assert_eq!(bytes[SECTOR_BYTES], mark(0, 0, 3));
        assert_eq!(result(&mut fdc), [0, 0, 0, 0, 0, 4, 3]);
        command(&mut fdc, &[0x4C, 0, 0, 0, 2, 3, 8, 0x74, 0xFF]);
        assert_eq!(receive(&mut fdc, SECTOR_BYTES), [9; SECTOR_BYTES]);
        assert_eq!(result(&mut fdc), [0, 0, 0, 0, 0, 3, 3]);
    }

    #[test]
    fn read_track_starts_at_the_index() {
        let mut fdc = loaded();
        command(&mut fdc, &[0x42, 0, 0, 0, 5, 3, 3, 0x74, 0xFF]);
        let bytes = receive(&mut fdc, usize::MAX);
        assert_eq!(bytes.len(), 3 * SECTOR_BYTES);
        assert_eq!(bytes[0], mark(0, 0, 1));
        assert_eq!(bytes[2 * SECTOR_BYTES], mark(0, 0, 3));
        assert_eq!(result(&mut fdc)[..3], [0, NO_DATA, 0]);
    }

    #[test]
    fn format_fills_a_track() {
        let mut fdc = loaded();
        fdc.insert_xdf(Vec::new());
        seek(&mut fdc, 0, 1);
        command(&mut fdc, &[0x4D, 4, 3, 8, 0x74, 0xE5]);
        let ids = (1..=8).flat_map(|record| [1, 1, record, 3]);
        assert_eq!(send(&mut fdc, &ids.collect::<Vec<_>>()), 32);
        assert!(fdc.take_interrupt());
        assert_eq!(result(&mut fdc)[..3], [4, 0, 0]);
        command(&mut fdc, &[READ, 4, 1, 1, 8, 3, 8, 0x74, 0xFF]);
        assert_eq!(receive(&mut fdc, SECTOR_BYTES), [0xE5; SECTOR_BYTES]);
        assert_eq!(result(&mut fdc)[0], 4);
        // 26 sectors of 256 bytes do not fit in the image.
        command(&mut fdc, &[0x4D, 0, 1, 26, 0x36, 0xE5]);
        assert_eq!(result(&mut fdc)[..3], [ABNORMAL, NOT_WRITABLE, 0]);
    }

    #[test]
    fn scan_compares_byte_by_byte() {
        let here = mark(1, 0, 1);
        // The code, the byte of the host, and what status register 2 says.
        let cases = [
            (0x51, here, SCAN_EQUAL),
            (0x51, 0xFF, SCAN_EQUAL),
            (0x51, here + 1, SCAN_FAILED),
            (0x59, here + 1, 0),
            (0x59, here - 1, SCAN_FAILED),
            (0x5D, here - 1, 0),
            (0x5D, here + 1, SCAN_FAILED),
        ];
        for (code, byte, expected) in cases {
            let mut fdc = loaded();
            seek(&mut fdc, 0, 1);
            command(&mut fdc, &[code, 0, 1, 0, 1, 3, 1, 0x74, 1]);
            send(&mut fdc, &[byte; SECTOR_BYTES]);
            assert_eq!(result(&mut fdc)[..3], [0, 0, expected]);
        }
        // Every other sector, until one is equal.
        let mut fdc = loaded();
        command(&mut fdc, &[0x51, 0, 0, 0, 1, 3, 8, 0x74, 2]);
        let count = send(&mut fdc, &[mark(0, 0, 5); 8 * SECTOR_BYTES]);
        assert_eq!(count, 3 * SECTOR_BYTES);
        assert_eq!(result(&mut fdc), [0, 0, SCAN_EQUAL, 0, 0, 5, 3]);
    }

    #[test]
    fn invalid_commands_answer_80() {
        // VERSION, a code of nothing, and options that a command has not.
        for code in [0x10, 0x00, 0x1F, 0x27, 0x65, 0x8A] {
            let mut fdc = loaded();
            command(&mut fdc, &[code]);
            assert_eq!(result(&mut fdc), [INVALID]);
            assert!(!fdc.take_interrupt());
        }
    }

    #[test]
    fn without_dma_the_host_is_asked_for_each_byte() {
        let mut fdc = loaded();
        command(&mut fdc, &[0x03, 0xDF, 0x03]);
        command(&mut fdc, &[READ, 0, 0, 0, 8, 3, 8, 0x74, 0xFF]);
        for _ in 0..SECTOR_BYTES {
            assert!(!fdc.wants_data());
            assert!(fdc.take_interrupt());
            assert_eq!(fdc.read(STATUS), RQM | TO_HOST | NON_DMA | BUSY);
            assert_eq!(fdc.read(DATA), mark(0, 0, 8));
        }
        assert!(fdc.take_interrupt());
        assert_eq!(result(&mut fdc)[..2], [ABNORMAL, END_OF_CYLINDER]);
    }

    #[test]
    fn auxiliary_commands() {
        let mut fdc = loaded();
        command(&mut fdc, &[READ, 0, 0, 0, 1, 3, 8, 0x74, 0xFF]);
        assert!(fdc.wants_data());
        fdc.write(STATUS, 0x36);
        assert!(!fdc.wants_data());
        assert!(!fdc.take_interrupt());
        assert_eq!(fdc.read(STATUS), RQM);
        fdc.write(STATUS, 0x35);
        assert_eq!(fdc.read(STATUS), RQM);
        fdc.write(STATUS, 0x34);
        assert_eq!(result(&mut fdc), [INVALID]);
    }

    #[test]
    fn the_drive_register_tells_of_a_disk_and_ejects_it() {
        let mut fdc = loaded();
        assert_eq!(fdc.read(OPTION), 0);
        for (selected, expected) in [(1, DISK_IN), (2, 0), (3, DISK_IN), (0, 0)] {
            fdc.write(OPTION, selected);
            assert_eq!(fdc.read(OPTION), expected);
        }
        // Only the selection that is taken back acts.
        fdc.write(OPTION, 0x22);
        fdc.write(OPTION, 0x20);
        fdc.write(OPTION, 0x01);
        assert_eq!(fdc.read(OPTION), DISK_IN);
        fdc.write(OPTION, 0x23);
        fdc.write(OPTION, 0x20);
        fdc.write(OPTION, 0x01);
        assert_eq!(fdc.read(OPTION), 0);
        assert!(!fdc.ready());
    }

    #[test]
    fn registers_repeat_and_even_addresses_are_empty() {
        let mut fdc = loaded();
        assert_eq!(fdc.read(0x00E9_40F9), RQM);
        for address in [0x00E9_4000, 0x00E9_4002, 0x00E9_4004, 0x00E9_4006] {
            fdc.write(address, 0xFF);
            assert_eq!(fdc.read(address), 0);
        }
        assert_eq!(fdc.read(ACCESS), 0);
        assert_eq!(fdc.read(STATUS), RQM);
        assert!(fdc.ready());
    }

    #[test]
    fn a_kept_transfer_goes_on() {
        let mut fdc = loaded();
        command(&mut fdc, &[READ, 0, 0, 0, 8, 3, 8, 0x74, 0xFF]);
        for _ in 0..1000 {
            fdc.read(DATA);
        }
        let mut bytes = Vec::new();
        fdc.store(&mut bytes);
        let mut back: Fdc = Source(&bytes).read().unwrap();
        assert_eq!(back.shape(), fdc.shape());
        assert_eq!(receive(&mut back, usize::MAX), [mark(0, 0, 8); 24]);
        assert_eq!(result(&mut back)[..2], [ABNORMAL, END_OF_CYLINDER]);
    }
}
