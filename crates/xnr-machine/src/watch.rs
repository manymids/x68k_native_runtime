//! Places of memory whose reads or writes by the CPU a host looks for, for the
//! read and access breakpoints of a debugger. Nothing is looked at while there
//! are none, and looking changes nothing.
//!
//! Only the accesses of the CPU are seen: not the DMA controller, and not what
//! the host's own answers to DOS and IOCS calls read or write. A 68000 fetches
//! the words of its instructions ahead with reads that look like any other, so
//! whoever looks tells those apart by where the program counter is.

/// A place to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watched {
    /// What the host calls it.
    pub id: usize,
    pub from: u32,
    pub length: u32,
    pub reads: bool,
    pub writes: bool,
}

/// Accesses that are kept until the host takes them, and the rest is lost.
const KEPT: usize = 16;

/// An access that was seen at one of the places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access {
    /// The [`Watched::id`] of the place.
    pub id: usize,
    pub address: u32,
    /// Bytes: 1, 2 or 4.
    pub size: u8,
    pub value: u32,
    pub is_write: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Watch {
    places: Vec<Watched>,
    seen: Vec<Access>,
}

impl Watch {
    pub(crate) fn new(places: Vec<Watched>) -> Self {
        Self {
            places,
            seen: Vec::new(),
        }
    }

    pub(crate) fn take(&mut self) -> Vec<Access> {
        std::mem::take(&mut self.seen)
    }

    /// An access of `size` bytes from `address`, of 24 bits.
    pub(crate) fn note(&mut self, address: u32, size: u8, value: u32, is_write: bool) {
        if self.seen.len() == KEPT {
            return;
        }
        let address = address & 0x00FF_FFFF;
        let end = u64::from(address) + u64::from(size);
        let hits = |place: &&Watched| {
            (if is_write { place.writes } else { place.reads })
                && u64::from(address) < u64::from(place.from) + u64::from(place.length)
                && u64::from(place.from) < end
        };
        if let Some(place) = self.places.iter().find(hits) {
            self.seen.push(Access {
                id: place.id,
                address,
                size,
                value,
                is_write,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_access_is_seen_where_it_touches_a_place_of_its_kind() {
        let place = |id, reads, writes| Watched {
            id,
            from: 0x1000,
            length: 4,
            reads,
            writes,
        };
        let mut watch = Watch::new(vec![place(7, true, false), place(8, false, true)]);
        watch.note(0x0FFE, 2, 0x1234, false);
        assert_eq!(watch.take(), []);
        watch.note(0x0100_0FFF, 2, 0x1234, false);
        let seen = watch.take();
        assert_eq!((seen[0].id, seen[0].address, seen[0].size), (7, 0x0FFF, 2));
        watch.note(0x1004, 4, 0, true);
        assert_eq!(watch.take(), []);
        watch.note(0x1003, 1, 0x5A, true);
        watch.note(0x1000, 1, 0x00, false);
        let seen = watch.take();
        assert_eq!(
            (seen[0].id, seen[0].value, seen[0].is_write),
            (8, 0x5A, true)
        );
        assert_eq!((seen[1].id, seen[1].is_write), (7, false));
        for _ in 0..20 {
            watch.note(0x1000, 1, 0, false);
        }
        assert_eq!(watch.take().len(), KEPT);
    }
}
