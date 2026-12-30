//! The sector calls of IOCS on the floppy drives (`$40` to `$4E`), for drives
//! that are disk images. Rules are in `reports/p5-disk-image.md`, as
//! `tests/guest/disk/sectors.c` measured them on M0.

use xnr_machine::RamBus;
use xnr_types::GuestAddr;

use crate::image::{DiskImage, SECTOR, SECTORS};

/// The first of the four floppy drives, in bits 8 to 15 of D1.
const UNITS: u32 = 0x90;
const CYLINDERS: u32 = 77;
const RECORDS: u32 = 8;
/// A sector of 1,024 bytes, as its ID says it.
const LENGTH: u32 = 3;

// The first byte of the answer: what the controller's ST0 has.
const HEAD: u32 = 4;
const NOT_READY: u32 = 8;
const SEEK_END: u32 = 0x20;
const FAILED: u32 = 0x40;
// The second and the third.
const NO_SECTOR: u32 = 0x04_0000;
const PROTECTED: u32 = 0x02_0000;
const SCAN_EQUAL: u32 = 0x0800;
const SCAN_NOT: u32 = 0x0400;

/// What a call leaves in the registers.
pub struct Answer {
    pub d0: u32,
    pub d2: u32,
    pub a1: u32,
}

#[derive(Debug, Default)]
pub struct Floppies {
    /// Where the head of each drive is.
    cylinders: [u8; 4],
    /// The last three bytes of the last answer that had any.
    last: u32,
}

/// A place on a disk, as D2 has it.
#[derive(Clone, Copy)]
struct Place {
    length: u32,
    cylinder: u32,
    head: u32,
    record: u32,
}

impl Place {
    fn of(d2: u32) -> Self {
        Self {
            length: d2 >> 24,
            cylinder: d2 >> 16 & 0xFF,
            head: d2 >> 8 & 0xFF,
            record: d2 & 0xFF,
        }
    }

    fn id(self) -> u32 {
        self.length << 24 | self.cylinder << 16 | self.head << 8 | self.record
    }

    fn sector(self) -> usize {
        ((self.cylinder * 2 + self.head) * RECORDS + self.record - 1) as usize
    }

    fn next(self) -> Self {
        let mut next = self;
        next.record += 1;
        if next.record > RECORDS {
            next.record = 1;
            next.head ^= 1;
            next.cylinder += 1 - next.head;
        }
        next
    }
}

impl Floppies {
    /// The drive a call is for, if it is for a floppy drive.
    pub fn unit(d1: u32) -> Option<usize> {
        let unit = (d1 >> 8 & 0xFF).wrapping_sub(UNITS);
        (unit < 4).then_some(unit as usize)
    }

    /// One call, or `None` for one M3 does not have. `may_write` is asked for
    /// the bytes that would be written.
    #[allow(clippy::too_many_arguments)]
    pub fn call(
        &mut self,
        function: u16,
        bus: &mut RamBus,
        (d1, d2, d3, a1): (u32, u32, u32, u32),
        image: Option<&DiskImage>,
        may_write: impl FnOnce(usize) -> bool,
    ) -> Option<Answer> {
        let unit = Self::unit(d1)?;
        let drive = unit as u32;
        let stays = |d0| Some(Answer { d0, d2, a1 });
        // `_B_DRVCHK`: whether there is a disk. Other modes are not known.
        if function == 0x4E {
            return match (d2 as u16, image) {
                (0, None) => stays(0x0C),
                (0, Some(image)) => stays(if image.writable() { 0x02 } else { 0x0A }),
                _ => None,
            };
        }
        let Some(image) = image else {
            return stays((FAILED | NOT_READY | drive) << 24);
        };
        let place = Place::of(d2);
        let side = |head: u32| ((head & 1) * HEAD) | drive;
        match function {
            // `_B_SEEK`
            0x40 => {
                self.go(unit, place.cylinder);
                stays((SEEK_END | side(place.head)) << 24 | self.last)
            }
            // `_B_RECALI`
            0x47 => {
                self.cylinders[unit] = 0;
                stays((SEEK_END | drive) << 24 | self.last)
            }
            // `_B_DRVSNS`: ready, at the first cylinder, protected.
            0x44 => {
                let first = u32::from(self.cylinders[unit] == 0) * 0x10;
                let protected = u32::from(!image.writable()) * 0x40;
                stays((0x20 | first | protected | drive) << 24)
            }
            // `_B_READID`
            0x4A => {
                self.go(unit, place.cylinder);
                if place.cylinder >= CYLINDERS || place.head > 1 {
                    return stays(self.fail(unit, side(place.head), NO_SECTOR));
                }
                let first = Place {
                    length: LENGTH,
                    record: 1,
                    ..place
                };
                Some(Answer {
                    d0: self.answer(unit, side(place.head), 0),
                    d2: first.id(),
                    a1,
                })
            }
            // `_B_VERIFY`, `_B_WRITE`, `_B_READ`. No length at all is not known.
            0x41 | 0x45 | 0x46 if d3 != 0 => {
                self.transfer(function, bus, (unit, place, d3, a1), image, may_write)
            }
            _ => None,
        }
    }

    fn go(&mut self, unit: usize, cylinder: u32) {
        if cylinder < CYLINDERS {
            self.cylinders[unit] = cylinder as u8;
        }
    }

    fn answer(&mut self, unit: usize, first: u32, rest: u32) -> u32 {
        self.last = rest | u32::from(self.cylinders[unit]);
        first << 24 | self.last
    }

    fn fail(&mut self, unit: usize, side: u32, why: u32) -> u32 {
        self.answer(unit, FAILED | side, why)
    }

    /// Whole sectors, one after another, over both sides and on to the next
    /// cylinder. D2 is the last of them.
    fn transfer(
        &mut self,
        function: u16,
        bus: &mut RamBus,
        (unit, first, length, a1): (usize, Place, u32, u32),
        image: &DiskImage,
        may_write: impl FnOnce(usize) -> bool,
    ) -> Option<Answer> {
        let count = length.div_ceil(SECTOR as u32);
        let writes = function == 0x45;
        let (mut place, mut last, mut at) = (first, first, a1);
        let mut allowed = !writes;
        let mut may_write = Some(may_write);
        for _ in 0..count {
            let side = (place.head * HEAD) | unit as u32;
            let done = |d0| {
                Some(Answer {
                    d0,
                    d2: place.id(),
                    a1: at,
                })
            };
            if !(1..=RECORDS).contains(&place.record) {
                return done(u32::MAX);
            }
            self.go(unit, place.cylinder);
            let there = place.length == LENGTH && place.head < 2 && place.cylinder < CYLINDERS;
            if !there {
                // A cylinder that is not there leaves the one of the answer
                // before.
                if place.cylinder >= CYLINDERS {
                    self.last = NO_SECTOR | self.last & 0xFF;
                    return done((FAILED | side & 7) << 24 | self.last);
                }
                return done(self.fail(unit, side & 7, NO_SECTOR));
            }
            let sector = image.sectors(place.sector(), 1).ok()?;
            let given = |bus: &mut RamBus| -> Option<Vec<u8>> {
                (0..SECTOR as u32)
                    .map(|offset| bus.read_byte(GuestAddr(at.wrapping_add(offset))).ok())
                    .collect()
            };
            match function {
                0x46 => {
                    for (offset, byte) in (0..).zip(&sector) {
                        bus.write_byte(GuestAddr(at.wrapping_add(offset)), *byte)
                            .ok()?;
                    }
                }
                0x45 => {
                    if let Some(may_write) = may_write.take() {
                        allowed = image.writable()
                            && may_write(count.min(SECTORS as u32) as usize * SECTOR);
                    }
                    let data = given(bus)?;
                    if !allowed || image.write_sectors(place.sector(), &data).is_err() {
                        return done(self.fail(unit, side, PROTECTED));
                    }
                }
                _ => {
                    if given(bus)? != sector {
                        return done(self.fail(unit, side, SCAN_NOT));
                    }
                }
            }
            at = at.wrapping_add(SECTOR as u32);
            last = place;
            place = place.next();
        }
        let equal = if function == 0x41 { SCAN_EQUAL } else { 0 };
        Some(Answer {
            d0: self.answer(unit, (last.head * HEAD) | unit as u32, equal),
            d2: last.id(),
            a1: at,
        })
    }
}

xnr_types::keep!(Floppies { cylinders, last });
