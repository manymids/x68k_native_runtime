//! XNR: the MMU of the 68060 on a 060turbo board.
//!
//! On a 060turbo (a 68060 with its FPU and MMU) every CPU read and write
//! goes through here, whether TC.E is set or not (with it clear, only the
//! transparent translation registers and TC's default write protection
//! apply). The table walk, the ATC (16 sets of 4 ways, instruction and data
//! apart, MC68060UM 4.3), the fault status long word and the access error
//! follow `m68k060_mmu.c` and `m68k060_mmu_access.h` of the Musashi 4.60
//! extension in windows_x68k_mcp (by manymids, GPL-2.0-or-later), by way of
//! goose_sharp_x68000's `m60_mmu.goose` (same author). Under the
//! GPL-3.0-or-later of XNR.
//!
//! A fault ends the instruction: the registers and SR go back to their
//! values before it, and a format 4 access error (vector 2, with the fault
//! address and the FSLW) restarts it. Writes already done stay done. The
//! vector is read before the frame is pushed; a fault while the access error
//! itself is pushed halts the CPU. Reads and writes of the instructions that
//! read and write back (RMW, locked RMW) carry those bits in the FSLW, from
//! the table `RMW060`.

use super::cpu::{CpuCore, SFLAG_SET};
use super::memory::AddressBus;

/// The ATC: 2 (instruction, data) x 16 sets x 4 ways.
#[derive(Debug, Clone)]
pub struct Atc060 {
    tag: [u32; 128],
    desc: [u32; 128],
    valid: [bool; 128],
    last_way: [u32; 2],
    repl: u32,
}

impl Default for Atc060 {
    fn default() -> Self {
        Atc060 {
            tag: [0; 128],
            desc: [0; 128],
            valid: [false; 128],
            last_way: [0; 2],
            repl: 0,
        }
    }
}

impl Atc060 {
    /// PFLUSHA / PFLUSHAN, and any write to TC (with `global`).
    pub fn flush_all(&mut self, global: bool) {
        for i in 0..128 {
            if global || (self.desc[i] & 0x400) == 0 {
                self.valid[i] = false;
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Req {
    logical: u32,
    sup: bool,
    inst: bool,
    write: bool,
    size: u32,
    ext: bool,
    rmw: bool,
    locked: bool,
}

#[derive(Clone, Copy, Default)]
struct Res {
    phys: u32,
    fslw: u32,
    fault: bool,
    desc: u32,
    resident: bool,
}

fn fault_meta(q: &Req) -> u32 {
    let mut v: u32 = if q.write { 0x0080_0000 } else { 0x0100_0000 };
    v |= ((if q.sup { 4 } else { 0 }) | (if q.inst { 2 } else { 1 })) << 16;
    if q.size == 1 {
        v |= 0x0020_0000;
    } else if q.size == 2 {
        v |= 0x0040_0000;
    }
    if q.size == 16 {
        v |= 0x0068_0000;
    }
    if q.inst {
        v |= 0x8000 | if q.ext { 0x0800_0000 } else { 0 };
    }
    if q.rmw {
        v |= 0x0180_0000;
    }
    if q.locked {
        v |= 0x0200_0000;
    }
    v
}

fn fail(q: &Req, status: u32) -> Res {
    Res {
        fslw: status | fault_meta(q),
        fault: true,
        ..Res::default()
    }
}

fn ttr_match(ttr: u32, addr: u32, sup: bool) -> bool {
    let diff = (addr ^ ttr) >> 24;
    let mask = (ttr >> 16) & 255;
    (ttr & 0x8000) != 0
        && (diff & !mask) == 0
        && ((ttr & 0x4000) != 0 || (((ttr >> 13) & 1) != 0) == sup)
}

fn atc_tag(tc: u32, logical: u32, sup: bool) -> u32 {
    ((if sup { 0x8000_0000 } else { 0 }) | (logical >> 1))
        & if (tc & 0x4000) != 0 {
            0xFFFF_0000
        } else {
            0xFFFF_8000
        }
}

fn atc_index(tc: u32, logical: u32) -> u32 {
    (logical >> if (tc & 0x4000) != 0 { 13 } else { 12 }) & 15
}

impl CpuCore {
    /// A 060turbo: the 68060 with its FPU and MMU, whose reads and writes go
    /// through this MMU.
    #[inline]
    pub(crate) fn turbo060(&self) -> bool {
        self.cpu_type == super::types::CpuType::M68060 && self.fpu_present && self.has_pmmu
    }

    fn walk_rd<B: AddressBus>(bus: &mut B, a: u32) -> Option<u32> {
        bus.try_read_long(a).ok()
    }

    fn walk_wr<B: AddressBus>(bus: &mut B, a: u32, v: u32) -> bool {
        bus.try_write_long(a, v).is_ok()
    }

    /// The table walk (m68k060_mmu_walk).
    fn walk060<B: AddressBus>(&mut self, bus: &mut B, q: &Req) -> Res {
        let tc = self.mmu_tc;
        let mut out = Res {
            phys: q.logical,
            ..Res::default()
        };
        let pmask: u32 = if (tc & 0x4000) != 0 { 0x1FFF } else { 0xFFF };
        let (t0, t1) = if q.inst {
            (self.itt0, self.itt1)
        } else {
            (self.dtt0, self.dtt1)
        };
        let wr = q.write || q.rmw;
        for ttr in [t0, t1] {
            if ttr_match(ttr, q.logical, q.sup) {
                if wr && (ttr & 4) != 0 {
                    return fail(q, 8);
                }
                return out;
            }
        }
        if (tc & 0x8000) == 0 {
            if wr && (tc & 0x20) != 0 {
                return fail(q, 8);
            }
            return out;
        }
        let mut wp: u32 = 0;
        let root = if q.sup {
            self.mmu_srp_aptr
        } else {
            self.mmu_crp_aptr
        };
        let mut at = (root & 0xFFFF_FE00) | ((q.logical >> 23) & 0x1FC);
        let Some(mut desc) = Self::walk_rd(bus, at) else {
            return fail(q, 0x0200_0040);
        };
        if (desc & 2) == 0 {
            return fail(q, 0x1000);
        }
        if wr && (desc & 4) != 0 {
            return fail(q, 0x80);
        }
        wp |= desc;
        if (desc & 8) == 0 && !Self::walk_wr(bus, at, desc | 8) {
            return fail(q, 0x0200_0040);
        }
        at = (desc & 0xFFFF_FE00) | ((q.logical >> 16) & 0x1FC);
        let Some(d) = Self::walk_rd(bus, at) else {
            return fail(q, 0x0200_0040);
        };
        desc = d;
        if (desc & 2) == 0 {
            return fail(q, 0x800);
        }
        if wr && (desc & 4) != 0 {
            return fail(q, 0x80);
        }
        wp |= desc;
        if (desc & 8) == 0 && !Self::walk_wr(bus, at, desc | 8) {
            return fail(q, 0x0200_0040);
        }
        at = if (tc & 0x4000) != 0 {
            (desc & 0xFFFF_FF80).wrapping_add((q.logical >> 11) & 0x7C)
        } else {
            (desc & 0xFFFF_FF00).wrapping_add((q.logical >> 10) & 0xFC)
        };
        let Some(d) = Self::walk_rd(bus, at) else {
            return fail(q, 0x0200_0040);
        };
        desc = d;
        if (desc & 3) == 2 {
            // An indirect descriptor.
            at = desc & 0xFFFF_FFFC;
            let Some(d) = Self::walk_rd(bus, at) else {
                return fail(q, 0x0200_0040);
            };
            desc = d;
        }
        if (desc & 1) == 0 {
            return fail(q, if (desc & 3) == 2 { 0x400 } else { 0x200 });
        }
        if wr && (desc & 4) != 0 && (q.sup || (desc & 0x80) == 0) {
            return fail(q, 0x80);
        }
        wp |= desc;
        let mut updated = desc | 8;
        if q.write && (wp & 4) == 0 && ((desc & 0x80) == 0 || q.sup) {
            updated |= 16;
        }
        if updated != desc && !Self::walk_wr(bus, at, updated) {
            return fail(q, 0x0200_0040);
        }
        desc = updated | (wp & 4);
        out.desc = desc;
        out.resident = true;
        if !q.sup && (desc & 0x80) != 0 {
            let mut f = fail(q, 0x100);
            f.desc = desc;
            f.resident = true;
            return f;
        }
        if q.write && (desc & 4) != 0 {
            let mut f = fail(q, 0x80);
            f.desc = desc;
            f.resident = true;
            return f;
        }
        out.phys = (desc & !pmask) | (q.logical & pmask);
        out
    }

    fn atc060_flush_page(&mut self, logical: u32, sup: bool, global: bool) {
        let tc = self.mmu_tc;
        let s = atc_index(tc, logical) as usize;
        let tag = atc_tag(tc, logical, sup);
        let atc = &mut self.atc060;
        for t in 0..2 {
            for w in 0..4 {
                let k = t * 64 + s * 4 + w;
                if atc.tag[k] == tag && (global || (atc.desc[k] & 0x400) == 0) {
                    atc.valid[k] = false;
                }
            }
        }
    }

    /// m68k060_mmu_translate: the transparent translation comes before the
    /// ATC; a hit is served from the ATC, a miss walks the tables.
    fn translate060<B: AddressBus>(&mut self, bus: &mut B, q: &Req) -> Res {
        let tc = self.mmu_tc;
        let t: usize = usize::from(q.inst);
        let s = atc_index(tc, q.logical) as usize;
        let mut w = self.atc060.last_way[t] as usize;
        let mut replace: usize = 4;
        let tag = atc_tag(tc, q.logical, q.sup);
        let mask: u32 = if (tc & 0x4000) != 0 { 0x1FFF } else { 0xFFF };
        let (t0, t1) = if q.inst {
            (self.itt0, self.itt1)
        } else {
            (self.dtt0, self.dtt1)
        };
        if (tc & 0x8000) == 0 || ttr_match(t0, q.logical, q.sup) || ttr_match(t1, q.logical, q.sup)
        {
            return self.walk060(bus, q);
        }
        self.atc060.repl = self.atc060.repl.wrapping_add(1);
        for _ in 0..4 {
            let k = t * 64 + s * 4 + w;
            if self.atc060.valid[k] {
                if self.atc060.tag[k] != tag {
                    replace = w;
                } else {
                    let d = self.atc060.desc[k];
                    let mut out = Res {
                        phys: (d & !mask) | (q.logical & mask),
                        desc: d,
                        resident: true,
                        ..Res::default()
                    };
                    if !q.sup && (d & 0x80) != 0 {
                        out.fslw |= 0x100;
                    }
                    if (q.write || q.rmw) && (d & 4) != 0 {
                        out.fslw |= 0x80;
                    }
                    if out.fslw != 0 {
                        out.fslw |= fault_meta(q);
                        out.fault = true;
                        out.phys = 0;
                        return out;
                    }
                    if q.write && (d & 16) == 0 {
                        replace = w;
                        break;
                    }
                    self.atc060.last_way[t] = w as u32;
                    return out;
                }
            }
            w = (w + 1) & 3;
        }
        self.atc060.repl &= 3;
        let w = if replace < 4 {
            replace
        } else {
            self.atc060.repl as usize
        };
        let out = self.walk060(bus, q);
        let k = t * 64 + s * 4 + w;
        self.atc060.valid[k] = out.resident;
        if out.resident {
            self.atc060.tag[k] = tag;
            self.atc060.desc[k] = out.desc;
        }
        if !out.fault {
            self.atc060.repl = self.atc060.repl.wrapping_add(1);
            self.atc060.last_way[t] = w as u32;
        }
        out
    }

    /// The function code of a data access in the current mode.
    #[inline]
    pub(crate) fn dfc060(&self) -> u32 {
        if self.is_supervisor() { 5 } else { 1 }
    }

    /// The function code of an instruction fetch in the current mode.
    #[inline]
    pub(crate) fn pfc060(&self) -> u32 {
        if self.is_supervisor() { 6 } else { 2 }
    }

    /// A CPU read or write on a 060turbo (m68ki_060_access). `fc` is the
    /// function code, `fetch` an instruction fetch, `moves` a MOVES cycle.
    /// Returns the value read (0 after a fault).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn acc060<B: AddressBus>(
        &mut self,
        bus: &mut B,
        address: u32,
        fc_in: u32,
        size: u32,
        value: u32,
        write: bool,
        fetch: bool,
        moves: bool,
    ) -> u32 {
        if self.faulted() {
            return 0;
        }
        self.flush_sync(bus);
        let mut fc = fc_in;
        let alternate = moves && ((fc & 3) == 0 || (fc & 3) == 3);
        let pmask: u32 = if (self.mmu_tc & 0x4000) != 0 {
            0x1FFF
        } else {
            0xFFF
        };
        if moves && (fc & 3) == 2 {
            fc = (fc & 4) | 1;
        }
        let mut q = Req {
            sup: (fc & 4) != 0,
            inst: fetch && !moves,
            write,
            size,
            ext: fetch && address != self.ppc,
            ..Req::default()
        };
        if !fetch && !moves && self.rmw060 != 0 {
            if self.rmw060 == 2 {
                q.locked = true;
                q.write = true;
            } else if self.rmw060 == 3 && !write {
                // ADDX and its kind: the first read (the source) is a plain
                // read; the ones after it are RMW.
                self.rmw060 = 1;
            } else {
                q.rmw = true;
            }
        }
        let mut chunk = size;
        if (address & pmask) + size > pmask + 1 {
            chunk = if size == 4 && (address & 1) == 0 {
                2
            } else {
                1
            };
        }
        let mut done: u32 = 0;
        let mut rv: u32 = 0;
        while done < size {
            q.logical = address.wrapping_add(done);
            let r = if alternate {
                Res {
                    phys: q.logical,
                    ..Res::default()
                }
            } else {
                self.translate060(bus, &q)
            };
            let mut status: u32 = 0;
            let mut part: u32 = 0;
            if !r.fault {
                let phys = self.address(r.phys);
                let ok = if write {
                    part = value >> ((size - done - chunk) * 8);
                    if chunk < 4 {
                        part &= (1u32 << (chunk * 8)) - 1;
                    }
                    match chunk {
                        1 => bus.try_write_byte(phys, part as u8).is_ok(),
                        2 => bus.try_write_word(phys, part as u16).is_ok(),
                        _ => bus.try_write_long(phys, part).is_ok(),
                    }
                } else {
                    let res = match (chunk, fetch) {
                        (1, _) => bus.try_read_byte(phys).map(u32::from),
                        (2, true) => bus.try_read_immediate_word(phys).map(u32::from),
                        (2, false) => bus.try_read_word(phys).map(u32::from),
                        (_, true) => bus.try_read_immediate_long(phys),
                        (_, false) => bus.try_read_long(phys),
                    };
                    match res {
                        Ok(v) => {
                            part = v;
                            true
                        }
                        Err(_) => false,
                    }
                };
                if !ok {
                    status = if write { 0x10 } else { 0x20 };
                }
            }
            if r.fault || status != 0 {
                let mut fslw = if r.fault {
                    r.fslw
                } else {
                    status | fault_meta(&q)
                };
                if alternate {
                    fslw = (fslw & !0x0007_0000) | ((fc & 7) << 16) | 0x0010_0000;
                }
                if done != 0 {
                    fslw |= 0x0800_0000;
                }
                self.raise060(bus, &q, address, fslw, fetch && !moves, size);
                return 0;
            }
            if !write {
                rv = if chunk == 4 {
                    part
                } else {
                    (rv << (chunk * 8)) | part
                };
            }
            done += chunk;
        }
        rv
    }

    /// A fault of an access (m68ki_060_access_raise): the access error with
    /// the PC that Musashi060 has at that point.
    fn raise060<B: AddressBus>(
        &mut self,
        bus: &mut B,
        q: &Req,
        address: u32,
        fslw: u32,
        fetch: bool,
        size: u32,
    ) {
        // Musashi advances the PC before it reads an instruction word, so the
        // PC at the fault is past the word.
        let fault_pc = if fetch {
            self.pc.wrapping_add(size)
        } else {
            self.exc_pc060.unwrap_or(self.pc)
        };
        let addr = if q.inst { self.ppc } else { address };
        self.access_fault060(bus, addr, fslw, fault_pc);
    }

    /// MOVE16 on a 060turbo: one 16-byte read and one 16-byte write, each
    /// translated once (a line transfer, SIZE 3 in the FSLW).
    pub(crate) fn move16_060<B: AddressBus>(&mut self, bus: &mut B, src: u32, dst: u32) {
        if self.faulted() {
            return;
        }
        self.flush_sync(bus);
        let sup = self.is_supervisor();
        let mut v = [0u32; 4];
        for (write, line) in [(false, src), (true, dst)] {
            let q = Req {
                logical: line,
                sup,
                write,
                size: 16,
                ..Req::default()
            };
            let r = self.translate060(bus, &q);
            let mut fslw = r.fslw;
            if !r.fault {
                let phys = self.address(r.phys);
                let mut ok = true;
                for (i, slot) in v.iter_mut().enumerate() {
                    let a = phys.wrapping_add(4 * i as u32);
                    if write {
                        ok &= bus.try_write_long(a, *slot).is_ok();
                    } else {
                        match bus.try_read_long(a) {
                            Ok(x) => *slot = x,
                            Err(_) => ok = false,
                        }
                    }
                }
                if ok {
                    continue;
                }
                fslw = (if write { 0x10 } else { 0x20 }) | fault_meta(&q);
            }
            self.raise060(bus, &q, line, fslw, false, 16);
            return;
        }
    }

    /// The access error (m68ki_060_access_raise and
    /// m68ki_060_mmu_access_fault): the registers and SR go back to their
    /// values before the instruction, and a format 4 frame with the
    /// instruction's PC, the fault address and the FSLW is pushed. The
    /// vector is read first. A fault while reading it or pushing the frame
    /// (or any frame that halts, `frame060`) halts the CPU where it is.
    pub(crate) fn access_fault060<B: AddressBus>(
        &mut self,
        bus: &mut B,
        addr: u32,
        fslw: u32,
        fault_pc: u32,
    ) {
        self.mmu_fc_override = None;
        if self.frame060 {
            self.halt060();
            return;
        }
        // The A7 at the fault goes to the stack pointer of the mode at the
        // fault; the SR and the registers go back to their values before the
        // instruction.
        self.backup_sp();
        self.set_sr_noint_nosp(self.sr_save);
        self.dar = self.dar_save;
        self.pc = fault_pc;
        let sr = self.get_sr();
        self.set_s_flag(SFLAG_SET);
        self.t1_flag = 0;
        self.t0_flag = 0;
        let was = self.exception_processing;
        self.exception_processing = true;
        self.frame060 = true;
        let target = self.read_32(bus, self.vbr.wrapping_add(2 << 2));
        let ppc = self.ppc;
        if !self.faulted() {
            self.push_32(bus, fslw);
        }
        if !self.faulted() {
            self.push_32(bus, addr);
        }
        if !self.faulted() {
            self.push_16(bus, 0x4000 | (2 << 2));
        }
        if !self.faulted() {
            self.push_32(bus, ppc);
        }
        if !self.faulted() {
            self.push_16(bus, sr);
        }
        self.frame060 = false;
        self.exception_processing = was;
        if self.faulted() {
            return;
        }
        self.jump_vector_to(bus, 2, target);
        self.fault_resume = Some((self.pc, self.get_sr(), self.dar));
        self.run_mode = super::execute::RUN_MODE_BERR_AERR_RESET;
    }

    /// A double fault: the CPU halts with the PC and the registers as they
    /// are now.
    pub(crate) fn halt060(&mut self) {
        self.stopped = 1;
        self.fault_resume = Some((self.pc, self.get_sr(), self.dar));
        self.run_mode = super::execute::RUN_MODE_BERR_AERR_RESET;
    }

    /// PFLUSH (the ATC) and PLPAR / PLPAW (a logical address to a physical
    /// one) on a 060turbo. The caller has checked the privilege.
    pub(crate) fn exec_pmmu060<B: AddressBus>(&mut self, bus: &mut B, op: u16) -> i32 {
        let an = 8 + (op & 7) as usize;
        if (op & 0xFFE0) == 0xF500 {
            let global = (op & 8) != 0;
            if (op & 16) != 0 {
                self.atc060.flush_all(global);
            } else {
                let a = self.dar[an];
                let sup = (self.dfc & 4) != 0;
                self.atc060_flush_page(a, sup, global);
            }
            return 4;
        }
        if (op & 0xFFB8) == 0xF588 {
            let q = Req {
                logical: self.dar[an],
                sup: (self.dfc & 4) != 0,
                inst: (self.dfc & 3) == 2,
                write: (op & 0x40) == 0,
                size: 2,
                ext: true,
                ..Req::default()
            };
            self.flush_sync(bus);
            let r = self.translate060(bus, &q);
            if r.fault {
                let addr = if q.inst { self.ppc } else { q.logical };
                let pc = self.pc;
                self.access_fault060(bus, addr, r.fslw, pc);
            } else {
                self.dar[an] = r.phys;
            }
            return 4;
        }
        super::decode::FLINE_TRAP_SENTINEL
    }
}

/// The RMW kind of each opcode (rmw060.rs), as a table.
fn rmw_table() -> &'static [u8; 65536] {
    static TABLE: std::sync::OnceLock<Box<[u8; 65536]>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = Box::new([0u8; 65536]);
        for &(first, count, kind) in super::rmw060::RMW060_RUNS.iter() {
            for op in first..first + count {
                t[op as usize] = kind;
            }
        }
        t
    })
}

impl CpuCore {
    /// How the data accesses of instruction `op` read and write back.
    #[inline]
    pub(crate) fn set_rmw060(&mut self, op: u16) {
        self.rmw060 = rmw_table()[op as usize];
    }

    /// A data read or write on a 060turbo: MOVES gives its own function code.
    #[inline]
    pub(crate) fn data060<B: AddressBus>(
        &mut self,
        bus: &mut B,
        addr: u32,
        size: u32,
        value: u32,
        write: bool,
    ) -> u32 {
        match self.mmu_fc_override {
            Some(fc) => self.acc060(bus, addr, u32::from(fc), size, value, write, false, true),
            None => {
                let fc = self.dfc060();
                self.acc060(bus, addr, fc, size, value, write, false, false)
            }
        }
    }

    /// An instruction word (`size` 2) or long (4) at PC on a 060turbo: PC
    /// advances past it.
    #[inline]
    pub(crate) fn fetch060<B: AddressBus>(&mut self, bus: &mut B, size: u32) -> u32 {
        let fc = self.pfc060();
        let pc = self.pc;
        let v = self.acc060(bus, pc, fc, size, 0, false, true, false);
        if self.faulted() {
            return 0;
        }
        if size == 2 {
            self.note_um060_word(v as u16);
        }
        self.pc = self.pc.wrapping_add(size);
        v
    }
}
