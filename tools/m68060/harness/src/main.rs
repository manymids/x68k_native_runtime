//! One test a line: read a state, run one instruction on the m68k-rs core,
//! and write the result in the form of the Musashi060 oracle
//! (`tools/m68060/oracle/harness.c`), so that `tools/m68060/t_m60.py` can
//! compare the two.
//!
//! `--m60` is a 68060 with no FPU and no MMU (an MC68EC060), `--m60f` the
//! 060turbo (FPU and MMU). `--emulate` runs what the 68060 dropped from
//! silicon natively, as XNR does, instead of taking the traps. `--m30` and
//! `--m40` run the 68030 and 68040 of the core, to see that a changed core
//! still does what the old one did (compare two builds of this harness).
//!
//! Memory is what the oracle has: a value made from the seed at every
//! address, the code over it, and what the instruction writes. `$BEEFxxxx`
//! is a bus error, `$BEEBxxxx` a bus error on a write only.

use m68k::core::memory::{BusFault, BusFaultKind};
use m68k::{AddressBus, CpuCore, CpuType, CycleBatchControl, CycleBatchExit};
use std::collections::HashMap;
use std::io::{BufRead, Write};

struct TestBus {
    seed: u32,
    code: HashMap<u32, u8>,
    written: HashMap<u32, u8>,
    order: Vec<u32>,
    faults: u32,
    skip: bool,
    vector: u32,
}

impl TestBus {
    fn fill(&self, a: u32) -> u8 {
        let mut x = a.wrapping_mul(0x9E37_79B1) ^ self.seed;
        x ^= x >> 15;
        x = x.wrapping_mul(0x85EB_CA77);
        x ^= x >> 13;
        x = x.wrapping_mul(0xC2B2_AE3D);
        x ^= x >> 16;
        (x & 0xFF) as u8
    }

    fn check(&mut self, a: u32, write: bool) -> Result<(), BusFault> {
        let window = a >> 16;
        let fails = window == 0xBEEF || (window == 0xBEEB && write);
        if fails {
            self.faults += 1;
            if self.faults > 4 {
                self.skip = true;
            }
            return Err(BusFault {
                kind: BusFaultKind::BusError,
                address: a,
            });
        }
        Ok(())
    }

    fn rd(&mut self, a: u32) -> Result<u8, BusFault> {
        self.check(a, false)?;
        if let Some(v) = self.written.get(&a) {
            return Ok(*v);
        }
        if let Some(v) = self.code.get(&a) {
            return Ok(*v);
        }
        Ok(self.fill(a))
    }

    fn wr(&mut self, a: u32, v: u8) -> Result<(), BusFault> {
        self.check(a, true)?;
        if self.written.insert(a, v).is_none() {
            self.order.push(a);
        }
        Ok(())
    }

    fn peek(&self, a: u32) -> u8 {
        self.written[&a]
    }
}

impl AddressBus for TestBus {
    fn read_byte(&mut self, a: u32) -> u8 {
        self.try_read_byte(a).unwrap_or(0xFF)
    }
    fn read_word(&mut self, a: u32) -> u16 {
        self.try_read_word(a).unwrap_or(0xFFFF)
    }
    fn read_long(&mut self, a: u32) -> u32 {
        self.try_read_long(a).unwrap_or(0xFFFF_FFFF)
    }
    fn write_byte(&mut self, a: u32, v: u8) {
        let _ = self.try_write_byte(a, v);
    }
    fn write_word(&mut self, a: u32, v: u16) {
        let _ = self.try_write_word(a, v);
    }
    fn write_long(&mut self, a: u32, v: u32) {
        let _ = self.try_write_long(a, v);
    }
    fn try_read_byte(&mut self, a: u32) -> Result<u8, BusFault> {
        self.rd(a)
    }
    fn try_read_word(&mut self, a: u32) -> Result<u16, BusFault> {
        let hi = self.rd(a)?;
        let lo = self.rd(a.wrapping_add(1))?;
        Ok(u16::from(hi) << 8 | u16::from(lo))
    }
    fn try_read_long(&mut self, a: u32) -> Result<u32, BusFault> {
        let hi = self.try_read_word(a)?;
        let lo = self.try_read_word(a.wrapping_add(2))?;
        Ok(u32::from(hi) << 16 | u32::from(lo))
    }
    fn try_write_byte(&mut self, a: u32, v: u8) -> Result<(), BusFault> {
        self.wr(a, v)
    }
    fn try_write_word(&mut self, a: u32, v: u16) -> Result<(), BusFault> {
        self.wr(a, (v >> 8) as u8)?;
        self.wr(a.wrapping_add(1), v as u8)
    }
    fn try_write_long(&mut self, a: u32, v: u32) -> Result<(), BusFault> {
        self.try_write_word(a, (v >> 16) as u16)?;
        self.try_write_word(a.wrapping_add(2), v as u16)
    }
    fn interrupt_acknowledge(&mut self, _level: u8) -> u32 {
        if self.vector == 0 {
            0xFFFF_FFFF
        } else {
            self.vector
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Model {
    M30,
    M40,
    M60,
    M60F,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let model = if has("--m60f") {
        Model::M60F
    } else if has("--m60") {
        Model::M60
    } else if has("--m40") {
        Model::M40
    } else {
        Model::M30
    };
    let m60 = matches!(model, Model::M60 | Model::M60F);
    let wide = model != Model::M30;
    let x = if m60 {
        36
    } else if wide {
        34
    } else {
        0
    };
    let mut cpu = CpuCore::new();
    cpu.set_cpu_type(match model {
        Model::M30 => CpuType::M68030,
        Model::M40 => CpuType::M68040,
        _ => CpuType::M68060,
    });
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let v: Vec<u32> = line
            .split_whitespace()
            .map_while(|w| u32::from_str_radix(w, 16).ok())
            .collect();
        if v.len() < 38 + x {
            continue;
        }
        let pc = v[20];
        let mut bus = TestBus {
            seed: v[0],
            code: HashMap::new(),
            written: HashMap::new(),
            order: Vec::new(),
            faults: 0,
            skip: false,
            vector: v[27],
        };
        let ncode = v[37 + x] as usize;
        for i in 0..ncode {
            let Some(&w) = v.get(38 + x + i) else { break };
            let a = pc.wrapping_add(2 * i as u32);
            bus.code.insert(a, (w >> 8) as u8);
            bus.code.insert(a.wrapping_add(1), w as u8);
        }

        cpu.reset_soft();
        cpu.reset_cycles = 0;
        cpu.address_mask = 0xFFFF_FFFF;
        cpu.emulate_unimplemented_060 = has("--emulate");
        match model {
            Model::M60 => {
                cpu.fpu_present = false;
                cpu.has_pmmu = false;
            }
            Model::M60F => {
                cpu.fpu_present = true;
                cpu.has_pmmu = true;
            }
            Model::M40 => {
                cpu.fpu_present = true;
                cpu.has_pmmu = true;
            }
            Model::M30 => {
                cpu.fpu_present = true;
                cpu.has_pmmu = true;
            }
        }
        for i in 0..8 {
            cpu.dar[i] = v[1 + i];
        }
        for i in 0..7 {
            cpu.dar[8 + i] = v[9 + i];
        }
        let sr = v[19] as u16;
        cpu.set_sr_noint_nosp(sr);
        let sr = cpu.get_sr();
        let (s, m) = (sr & 0x2000 != 0, sr & 0x1000 != 0);
        cpu.sp[0] = v[16];
        cpu.sp[4] = v[17];
        cpu.sp[6] = v[18];
        cpu.dar[15] = if !s {
            v[16]
        } else if m {
            v[18]
        } else {
            v[17]
        };
        if m60 && s {
            // One supervisor stack: the bank that the core backs A7 into.
            cpu.sp[4] = cpu.dar[15];
        }
        cpu.pc = pc;
        cpu.vbr = v[21];
        cpu.sfc = v[22] & 7;
        cpu.dfc = v[23] & 7;
        cpu.cacr = v[24];
        cpu.caar = v[25];
        cpu.mmu_tc = v[28];
        cpu.mmu_crp_limit = v[29];
        cpu.mmu_crp_aptr = v[30];
        cpu.mmu_srp_limit = v[31];
        cpu.mmu_srp_aptr = v[32];
        cpu.mmu_tt0 = v[33];
        cpu.mmu_tt1 = v[34];
        cpu.mmu_sr = v[35];
        cpu.pmmu_enabled = v[36] != 0;
        if wide {
            cpu.mmu_crp_aptr = v[37];
            cpu.mmu_srp_aptr = v[38];
            cpu.itt0 = v[39];
            cpu.itt1 = v[40];
            cpu.dtt0 = v[41];
            cpu.dtt1 = v[42];
            cpu.mmu_sr = v[43];
            cpu.fpcr = v[44];
            // The FPU's own state (what FSAVE writes) starts empty in every
            // test, as the oracle resets its FPU.
            cpu.fpu060 = Default::default();
            cpu.fpsr = v[45];
            cpu.fpiar = v[46];
            for i in 0..8 {
                cpu.fpr[i].sign_exp = v[47 + 3 * i] as u16;
                cpu.fpr[i].mantissa = u64::from(v[48 + 3 * i]) << 32 | u64::from(v[49 + 3 * i]);
            }
            cpu.pmmu_enabled = cpu.has_pmmu && cpu.mmu_tc & 0x8000 != 0;
        }
        if m60 {
            let base: u32 = if model == Model::M60F {
                0x0430_0100
            } else {
                0x0431_0102
            };
            let writable = 0x83;
            let mut pcr = (base & !writable) | (v[71] & writable);
            if model == Model::M60 {
                pcr |= 2;
            }
            cpu.pcr = pcr;
            cpu.buscr = v[72] & 0xA000_0000;
            cpu.pmmu_enabled = cpu.has_pmmu && cpu.mmu_tc & 0x8000 != 0;
        }
        cpu.atc.flush_all();
        cpu.atc060 = Default::default();
        cpu.ppc = pc;
        cpu.dar_save = cpu.dar;
        cpu.sr_save = cpu.get_sr();
        cpu.ir = 0;
        cpu.set_irq(v[26] as u8);

        // The entry that XNR's adapter uses: up to the first boundary, an
        // instruction or the entry of an interrupt. A trap comes back before
        // its vector, and is taken here as the host does.
        let batch = cpu.run_for_cycles_with_boundary_hook(&mut bus, 1_000_000, |_c, _b, _e| {
            CycleBatchControl::Return
        });
        let mut cyc = batch.cycles;
        cyc += match batch.exit {
            CycleBatchExit::AlineTrap { .. } => cpu.take_aline_exception(&mut bus),
            CycleBatchExit::FlineTrap { .. } => cpu.take_fline_exception(&mut bus),
            CycleBatchExit::TrapInstruction { trap_num } => {
                cpu.take_trap_exception(&mut bus, trap_num)
            }
            CycleBatchExit::Breakpoint { .. } => cpu.take_bkpt_exception(&mut bus),
            CycleBatchExit::IllegalInstruction { .. } => cpu.take_illegal_exception(&mut bus),
            _ => 0,
        };
        if bus.skip {
            let _ = writeln!(out, "skip");
            continue;
        }
        let sr = cpu.get_sr();
        let s = sr & 0x2000 != 0;
        let mut f: Vec<String> = cpu.dar.iter().map(|r| format!("{r:x}")).collect();
        let isp = if s && (m60 || sr & 0x1000 == 0) {
            cpu.dar[15]
        } else {
            cpu.sp[4]
        };
        let msp = if s && sr & 0x1000 != 0 && !m60 {
            cpu.dar[15]
        } else {
            cpu.sp[6]
        };
        for r in [
            cpu.get_usp(),
            isp,
            msp,
            u32::from(sr),
            cpu.pc,
            cpu.vbr,
            cpu.sfc,
            cpu.dfc,
            cpu.cacr,
            cpu.caar,
        ] {
            f.push(format!("{r:x}"));
        }
        f.push(format!("{cyc}"));
        f.push(format!("{}", bus.order.len()));
        let mmu030 = if wide {
            [
                v[28],
                v[29],
                v[30],
                v[31],
                v[32],
                v[33],
                v[34],
                v[35] & 0xFFFF,
            ]
        } else {
            [
                cpu.mmu_tc,
                cpu.mmu_crp_limit,
                cpu.mmu_crp_aptr,
                cpu.mmu_srp_limit,
                cpu.mmu_srp_aptr,
                cpu.mmu_tt0,
                cpu.mmu_tt1,
                cpu.mmu_sr & 0xFFFF,
            ]
        };
        for (k, r) in mmu030.iter().enumerate() {
            // TC is the 040/060 register in the wide forms.
            let r = if k == 0 { cpu.mmu_tc } else { *r };
            f.push(format!("{r:x}"));
        }
        let pmmu = if m60 { false } else { cpu.pmmu_enabled };
        f.push(format!("{}", u8::from(pmmu)));
        if wide {
            for r in [
                cpu.mmu_crp_aptr,
                cpu.mmu_srp_aptr,
                cpu.itt0,
                cpu.itt1,
                cpu.dtt0,
                cpu.dtt1,
                cpu.mmu_sr,
                cpu.fpcr,
                cpu.fpsr,
                cpu.fpiar,
            ] {
                f.push(format!("{r:x}"));
            }
            for r in cpu.fpr.iter() {
                f.push(format!("{:x}", r.sign_exp));
                f.push(format!("{:x}", (r.mantissa >> 32) as u32));
                f.push(format!("{:x}", r.mantissa as u32));
            }
        }
        if m60 {
            f.push(format!("{:x}", cpu.pcr));
            f.push(format!("{:x}", cpu.buscr));
        }
        if cpu.is_halted() {
            f.push("halt".to_string());
        }
        let mut order = bus.order.clone();
        order.sort_unstable();
        for a in order {
            f.push(format!("{a:x}:{:x}", bus.peek(a)));
        }
        let _ = writeln!(out, "{}", f.join(" "));
    }
}
