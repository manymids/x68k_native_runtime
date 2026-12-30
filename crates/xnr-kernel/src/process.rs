//! Parents and children: `_EXEC`, `_EXIT`, `_EXIT2`, `_KEEPPR` and `_WAIT`
//! for M3 (DOS-004).
//!
//! What a parent needs to go on is in guest RAM, in its child's PSP, where
//! Human68k has it: where to go on, both stack pointers and the SR. The host
//! keeps no list of processes. The rules are those M0 shows
//! (`tests/guest/exec/exec.c`, reports/p4-process.md).
//!
//! A parent does not get its registers back. D2 to D7 and A2 to A4 are as the
//! child left them, and the OS's own work shows in A0, A1, A5 and A6.

use xnr_cpu::M68kCpu;
use xnr_machine::RamBus;
use xnr_types::GuestAddr;

use crate::dos::{Arguments, Dos};
use crate::hook;
use crate::layout::{read_u16, read_u32, write_u16, write_u32, AccessError, Field, Layouts};
use crate::load::{load, module, module_named, wants, Kind, LoadError};
use crate::memory::{Block, Memory, MemoryError, Placement, HEADER};
use crate::vfs::{self, Create, DosResult, GuestPath, Name, BAD_NAME, FOLDER, NO_FILE};

const PSP_SIZE: u32 = 0x100;
/// User mode with Z set, as a program starts on M0.
const ENTRY_SR: u16 = 0x0004;
const SUPERVISOR: u16 = 0x2000;
/// In the owner of a block whose program stays after its end.
const STAYS: u32 = 0xFF00_0000;
/// In what `_EXEC` and `_WAIT` give for such a program.
const STAYED: u32 = 0x0001_0000;
/// The codes of a program that CTRL+C or an error has ended, as COMMAND.X
/// gives them on M0.
const BROKEN_OFF: u16 = 0x200;
const GIVEN_UP: u16 = 0x3C8;
pub(crate) const NO_MEMORY: i32 = -8;
/// What `_PSPSET` empties in a PSP: which files are open, a bit each, whether it
/// is the OS's own, and the process it has started.
const EMPTIED: [u32; 5] = [0x24, 0x28, 0x2C, 0x60, CHILD];
/// The process that a process has started.
const CHILD: u32 = 0x68;
/// Behind the SR a process ends to, M0 has always had 8.
const ABORT_SR: (u32, u16) = (0x46, 8);
/// How a `.Z` file starts, a kind that is not loaded yet.
const NOT_A_PROGRAM: i32 = -11;
/// No program file is read past this: it is all a 68000 can reach.
const FILE_MAX: i32 = 0x0100_0000;
/// `TRAP #10` to `#14`, which a child's PSP keeps.
const KEPT_VECTORS: u32 = 0xA8;
const ENVIRONMENT_MAX: u32 = 0x1_0000;

/// How a process call ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Process {
    /// The CPU stands where the guest goes on, in this process or another.
    Goes,
    /// The program the host started has ended.
    Ended(i32),
    /// Guest RAM does not hold what the call needs.
    Stop(&'static str),
    /// A kind of program M3 does not start yet.
    Unsupported,
}

/// A program's file: where it is, and all of it.
struct Program {
    folder: GuestPath,
    name: Name,
    bytes: Vec<u8>,
    kind: Kind,
}

type Step<T> = Result<T, Process>;

/// Where the PSP and the OS work keep what this needs.
#[derive(Debug, Clone)]
pub struct ProcessFields {
    last_exec: Field,
    exit_code: Field,
    env: Field,
    exit_pc: Field,
    ctrl_c: Field,
    abort: Field,
    cmdline: Field,
    bss: Field,
    heap: Field,
    stack: Field,
    usp: Field,
    ssp: Field,
    sr: Field,
    abort_ssp: Field,
    traps: Field,
    path: Field,
    name: Field,
}

impl ProcessFields {
    pub fn new(layouts: &Layouts) -> Result<Self, AccessError> {
        let psp = |name| layouts.psp.get(name).cloned();
        Ok(Self {
            last_exec: layouts.oswork.get("last_exec_psp")?.clone(),
            exit_code: layouts.oswork.get("m3_exit_code")?.clone(),
            env: psp("env_ptr")?,
            exit_pc: psp("exit_pc")?,
            ctrl_c: psp("ctrl_c_pc")?,
            abort: psp("abort_pc")?,
            cmdline: psp("cmdline_ptr")?,
            bss: psp("bss_ptr")?,
            heap: psp("heap_ptr")?,
            stack: psp("stack_ptr")?,
            usp: psp("parent_usp")?,
            ssp: psp("parent_ssp")?,
            sr: psp("parent_sr")?,
            abort_ssp: psp("abort_ssp")?,
            traps: psp("trap_vectors")?,
            path: psp("exefile_path")?,
            name: psp("exefile_name")?,
        })
    }

    /// Where a process ends to, and goes at CTRL+C and at an error that is
    /// given up: `$FFF0` to `$FFF2` in the table of DOS.
    pub(crate) fn ends(&self) -> [&Field; 3] {
        [&self.exit_pc, &self.ctrl_c, &self.abort]
    }
}

fn lost(_: AccessError) -> Process {
    Process::Stop("a process's PSP is outside guest RAM")
}

fn broken(error: MemoryError) -> Process {
    match error {
        MemoryError::Broken(reason) => Process::Stop(reason),
        MemoryError::Code(_) => Process::Stop("a process's block is not in the chain"),
    }
}

/// Both stack pointers. The CPU shows only the one in use.
fn stacks(cpu: &mut M68kCpu) -> (u32, u32) {
    let sr = cpu.regs().sr;
    cpu.set_sr(sr | SUPERVISOR);
    let ssp = cpu.regs().a[7];
    cpu.set_sr(sr & !SUPERVISOR);
    let usp = cpu.regs().a[7];
    cpu.set_sr(sr);
    (usp, ssp)
}

/// A line of `_EXEC` mode 2: the name, and the arguments. The name ends at a
/// space, or where `/`, `-` or `"` starts an argument. `Err` has what comes
/// before a character no name has.
fn split_line(line: &[u8]) -> Result<(&[u8], &[u8]), &[u8]> {
    let space = |byte: &u8| matches!(byte, b' ' | b'\t');
    let start = line.iter().position(|b| !space(b)).unwrap_or(line.len());
    let line = &line[start..];
    let mut end = 0;
    while end < line.len() && !matches!(line[end], b' ' | b'\t' | b'/' | b'-' | b'"') {
        if matches!(line[end], b'?' | b'*') {
            return Err(&line[..end]);
        }
        end += 1 + usize::from(vfs::is_lead(line[end]));
    }
    let (name, rest) = line.split_at(end.min(line.len()));
    let start = rest.iter().position(|b| !space(b)).unwrap_or(rest.len());
    Ok((name, &rest[start..]))
}

/// The letters after the last dot of a path's last part.
fn extension(name: &[u8]) -> Option<Vec<u8>> {
    let last = &name[vfs::last_part(name)..];
    let dot = last.iter().rposition(|byte| *byte == b'.')?;
    Some(last[dot + 1..].to_ascii_uppercase())
}

impl Dos {
    /// The calls about processes, or `None` for others.
    pub fn process_call(
        &mut self,
        opcode: u16,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        sp: u32,
        now: u32,
    ) -> Option<Process> {
        if !matches!(
            opcode,
            0xFF00 | 0xFF26 | 0xFF31 | 0xFF4B..=0xFF4D | 0xFFF1 | 0xFFF2
        ) {
            return None;
        }
        self.clock_time = now;
        let done = match opcode {
            0xFF26 => self.make_process(cpu, bus, sp),
            0xFF4B => self.exec(cpu, bus, sp),
            0xFF4D => read_u32(bus, GuestAddr(0), &self.fields.exit_code)
                .map_err(lost)
                .map(|code| {
                    cpu.set_d(0, code);
                    Process::Goes
                }),
            _ => self.end(opcode, cpu, bus, sp),
        };
        Some(done.unwrap_or_else(|stop| stop))
    }

    fn exec(&mut self, cpu: &mut M68kCpu, bus: &mut RamBus, sp: u32) -> Step<Process> {
        let mut args = Arguments { bus, at: sp };
        let unreadable = |_| Process::Stop("the arguments of _EXEC are outside guest RAM");
        // In front of the mode: which program of a bound file.
        let [number, mode] = args.word().map_err(unreadable)?.to_be_bytes();
        if number != 0 && !matches!(mode, 0 | 1 | 3) {
            return Err(Process::Unsupported);
        }
        // Before anything is changed: there is a process to be the parent.
        if matches!(mode, 0 | 1 | 4) {
            let current = self.memory.current(args.bus).map_err(broken)?;
            let chain = self.memory.chain(args.bus).map_err(broken)?;
            if !chain.iter().any(|block| block.at == current) {
                return Err(Process::Stop("the running process has no block"));
            }
        }
        let first = args.long().map_err(unreadable)?;
        if mode == 4 {
            let child = self.memory.current(bus).map_err(broken)?;
            return self.enter(cpu, bus, child, first);
        }
        let second = args.long().map_err(unreadable)?;
        let third = args.long().map_err(unreadable)?;
        let d0 = match mode {
            0 | 1 => match self.load_child(cpu, bus, (first, number), second, third)? {
                Ok((child, entry)) if mode == 0 => return self.enter(cpu, bus, child, entry),
                Ok((_, entry)) => entry as i32,
                Err(code) => code,
            },
            2 => self
                .find_program(bus, first, second, third)
                .unwrap_or_else(|code| code),
            3 => self.load_at(bus, (first, number), second, third)?,
            5 => self.module_number(bus, first, second)?,
            // What Human68k adds to modes.
            _ => return Err(Process::Unsupported),
        };
        cpu.set_d(0, d0 as u32);
        Ok(Process::Goes)
    }

    /// `_PSPSET`: fill a PSP the program has made room for, and go on as that
    /// process. A debugger does this for what it has loaded.
    fn make_process(&mut self, cpu: &mut M68kCpu, bus: &mut RamBus, sp: u32) -> Step<Process> {
        let given = Arguments { bus, at: sp }
            .long()
            .map_err(|_| Process::Stop("the arguments of _PSPSET are outside guest RAM"))?;
        let child = given.wrapping_sub(HEADER);
        let parent = self.memory.current(bus).map_err(broken)?;
        let f = self.fields.clone();
        let (here, up) = (GuestAddr(child), GuestAddr(parent));
        let long = |bus: &mut RamBus, at: GuestAddr, value| {
            bus.write_long(at, value)
                .map_err(|_| lost(AccessError::Range))
        };
        let end = child.wrapping_add(PSP_SIZE);
        // Before anything is changed: both processes are in guest RAM.
        for at in [
            child,
            end.wrapping_sub(4),
            parent,
            parent.wrapping_add(CHILD),
        ] {
            bus.read_long(GuestAddr(at))
                .map_err(|_| lost(AccessError::Range))?;
        }
        // The place of the image is not known here: M0 names the end of the PSP.
        let empty = [
            (&f.bss, end),
            (&f.heap, end),
            (&f.stack, end),
            (&f.cmdline, 0),
        ];
        for (field, value) in empty {
            write_u32(bus, here, field, value).map_err(lost)?;
        }
        for field in [&f.env, &f.ctrl_c, &f.abort] {
            let value = read_u32(bus, up, field).map_err(lost)?;
            write_u32(bus, here, field, value).map_err(lost)?;
        }
        for offset in EMPTIED {
            long(bus, GuestAddr(child.wrapping_add(offset)), 0)?;
        }
        let (offset, value) = ABORT_SR;
        bus.write_word(GuestAddr(child.wrapping_add(offset)), value)
            .map_err(|_| lost(AccessError::Range))?;
        long(bus, GuestAddr(parent.wrapping_add(CHILD)), child)?;
        self.keep_vectors(bus, child)?;
        self.keep_return(cpu, bus, child)?;
        self.memory.set_current(bus, child).map_err(broken)?;
        self.show_ends(bus, child)?;
        cpu.set_d(0, 0);
        Ok(Process::Goes)
    }

    /// The vectors a child finds are kept in its PSP.
    fn keep_vectors(&self, bus: &mut RamBus, child: u32) -> Step<()> {
        let traps = &self.fields.traps;
        for offset in (0..traps.width.unwrap_or(0)).step_by(4) {
            let vector = bus.read_long(GuestAddr(KEPT_VECTORS + offset));
            let at = child.wrapping_add(traps.offset + offset);
            vector
                .and_then(|value| bus.write_long(GuestAddr(at), value))
                .map_err(|_| lost(AccessError::Range))?;
        }
        Ok(())
    }

    /// For the host: find the program a line names and stand at its first
    /// instruction, as a child of the running process. `Err` says why
    /// nothing can be started, or nothing at all for a file of an unknown
    /// kind.
    pub(crate) fn start_program(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        line: u32,
        cmdline: u32,
        now: u32,
    ) -> Result<DosResult, Option<&'static str>> {
        self.clock_time = now;
        if let Err(code) = self.find_program(bus, line, cmdline, 0) {
            return Ok(Err(code));
        }
        let started = self.load_child(cpu, bus, (line, 0), cmdline, 0);
        let entered = match started {
            Ok(Ok((child, entry))) => self.enter(cpu, bus, child, entry).and_then(|entered| {
                self.own_ends(bus, child).map_err(lost)?;
                self.show_ends(bus, child)?;
                Ok(entered)
            }),
            Ok(Err(code)) => return Ok(Err(code)),
            Err(stop) => Err(stop),
        };
        match entered {
            Ok(_) => Ok(Ok(())),
            Err(Process::Stop(reason)) => Err(Some(reason)),
            Err(_) => Err(None),
        }
    }

    /// The file of a program, whole. Its extension says what it is. With
    /// another extension, or none, the top byte of the address does.
    fn program_file(&mut self, bus: &mut RamBus, named: u32) -> Step<Result<Program, i32>> {
        let mut read = || -> DosResult<Program> {
            let text = read_text(bus, named & 0x00FF_FFFF)?;
            let (folder, name) = self.place(bus, &text)?;
            let kind = match (extension(&name).as_deref(), named >> 24) {
                (Some(b"X"), _) => Kind::X,
                (Some(b"R"), _) => Kind::R,
                (Some(b"Z"), _) | (_, 2) => Kind::Z,
                (_, 0) => return Err(BAD_NAME),
                (_, 1) => Kind::R,
                _ => Kind::X,
            };
            let mut file = self
                .drive(&folder)?
                .open(&folder, &name, false, Create::No, 0)?;
            let size = file.seek(0, 2)?;
            if size > FILE_MAX as u32 {
                return Err(NO_MEMORY);
            }
            file.seek(0, 0)?;
            let mut bytes = vec![0; size as usize];
            let count = file.read(&mut bytes)?;
            bytes.truncate(count);
            Ok(Program {
                folder,
                name,
                bytes,
                kind,
            })
        };
        match read() {
            Ok(program) => Ok(Ok(program)),
            Err(code) => Ok(Err(code)),
        }
    }

    /// Modes 0 and 1 up to the jump: the largest room becomes the child's
    /// block, and the child becomes the running process. Nothing the guest
    /// can see has changed when this gives a code.
    fn load_child(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        (name, number): (u32, u8),
        cmdline: u32,
        env: u32,
    ) -> Step<Result<(u32, u32), i32>> {
        let program = match self.program_file(bus, name)? {
            Ok(found) => found,
            Err(code) => return Ok(Err(code)),
        };
        let Some(image) = module(&program.bytes, number) else {
            return Ok(Err(NOT_A_PROGRAM));
        };
        let parent = self.memory.current(bus).map_err(broken)?;
        // Asked for more than there can be, `_MALLOC` says how much there is.
        let room = self
            .memory
            .allocate(bus, u32::MAX, Placement::Lowest, parent)
            .map_err(broken)?;
        if room >> 24 != 0x81 {
            return Ok(Err(room as i32));
        }
        let Ok(wants) = wants(image, program.kind) else {
            return Ok(Err(NOT_A_PROGRAM));
        };
        // M0 gives what `_MALLOC` said when the program is larger.
        let needs = wants.size.saturating_add(PSP_SIZE - HEADER);
        if needs > room & 0x00FF_FFFF {
            return Ok(Err(room as i32));
        }
        let (size, how) = if wants.top {
            (needs, Placement::Highest)
        } else {
            (room & 0x00FF_FFFF, Placement::Lowest)
        };
        let data = self
            .memory
            .allocate(bus, size, how, parent)
            .map_err(broken)?;
        let child = data - HEADER;
        let base = GuestAddr(child + PSP_SIZE);
        let limit = GuestAddr(data + size);
        let loaded = match load(bus, image, program.kind, base, limit) {
            Ok(loaded) => loaded,
            Err(_) => {
                self.memory.free(bus, data).map_err(broken)?;
                return Ok(Err(NOT_A_PROGRAM));
            }
        };
        let entry = loaded.entry.0;
        let image_end = loaded.image_end.0;

        let f = self.fields.clone();
        let (here, up) = (GuestAddr(child), GuestAddr(parent));
        // Behind the ends of the names M0 leaves what was in memory.
        for offset in (HEADER..f.path.offset & !3).step_by(4) {
            bus.write_long(GuestAddr(child + offset), 0)
                .map_err(|_| lost(AccessError::Range))?;
        }
        let env = if env == 0 {
            read_u32(bus, up, &f.env).map_err(lost)?
        } else {
            env
        };
        let bss = base.0 + loaded.text_data;
        for (field, value) in [
            (&f.env, env),
            (&f.cmdline, cmdline),
            (&f.bss, bss),
            (&f.heap, bss),
            (&f.stack, image_end),
        ] {
            write_u32(bus, here, field, value).map_err(lost)?;
        }
        for field in [&f.ctrl_c, &f.abort] {
            let value = read_u32(bus, up, field).map_err(lost)?;
            write_u32(bus, here, field, value).map_err(lost)?;
        }
        self.keep_vectors(bus, child)?;
        let mut path = vec![program.folder.letter(), b':', b'\\'];
        path.extend_from_slice(&program.folder.to_bytes());
        if !program.folder.0.is_empty() {
            path.push(b'\\');
        }
        for (field, text) in [(&f.path, &path), (&f.name, &program.name)] {
            for (offset, byte) in (field.offset..).zip(text.iter().chain([&0])) {
                bus.write_byte(GuestAddr(child + offset), *byte)
                    .map_err(|_| lost(AccessError::Range))?;
            }
        }
        self.keep_return(cpu, bus, child)?;
        self.memory.set_current(bus, child).map_err(broken)?;
        self.show_ends(bus, child)?;
        write_u32(bus, GuestAddr(0), &f.last_exec, child).map_err(lost)?;
        self.show_child(cpu, bus, child, entry)?;
        Ok(Ok((child, entry)))
    }

    /// Where the parent goes on, in the child's PSP.
    fn keep_return(&self, cpu: &mut M68kCpu, bus: &mut RamBus, child: u32) -> Step<()> {
        let (usp, ssp) = stacks(cpu);
        let at = GuestAddr(child);
        let f = &self.fields;
        write_u32(bus, at, &f.exit_pc, cpu.pc().0).map_err(lost)?;
        write_u32(bus, at, &f.usp, usp).map_err(lost)?;
        write_u32(bus, at, &f.ssp, ssp).map_err(lost)?;
        write_u32(bus, at, &f.abort_ssp, ssp).map_err(lost)?;
        write_u16(bus, at, &f.sr, cpu.regs().sr).map_err(lost)
    }

    /// The table of DOS has these of the running process.
    fn show_ends(&self, bus: &mut RamBus, at: u32) -> Step<()> {
        for (index, field) in (0xF0..).zip(self.fields.ends()) {
            let value = read_u32(bus, GuestAddr(at), field).map_err(lost)?;
            bus.write_long(GuestAddr(hook::TABLE + index * 4), value)
                .map_err(|_| lost(AccessError::Range))?;
        }
        Ok(())
    }

    /// Fill them for a process the host starts, which has no parent to take
    /// them from: XNR's own places.
    pub(crate) fn own_ends(&self, bus: &mut RamBus, at: u32) -> Result<(), AccessError> {
        for (low, field) in (0xF0..).zip(self.fields.ends()) {
            write_u32(bus, GuestAddr(at), field, hook::routine(low))?;
        }
        Ok(())
    }

    /// The registers a child starts with, and a parent gets from mode 1. They
    /// come from the child's PSP.
    fn show_child(&self, cpu: &mut M68kCpu, bus: &mut RamBus, child: u32, entry: u32) -> Step<()> {
        let f = &self.fields;
        cpu.set_d(0, entry);
        cpu.set_a(0, child);
        for (register, field) in [(1, &f.stack), (2, &f.cmdline), (3, &f.env)] {
            let value = read_u32(bus, GuestAddr(child), field).map_err(lost)?;
            cpu.set_a(register, value);
        }
        cpu.set_a(4, entry);
        Ok(())
    }

    /// Jump into a child. It runs in user mode, on its parent's user stack.
    fn enter(
        &mut self,
        cpu: &mut M68kCpu,
        bus: &mut RamBus,
        child: u32,
        entry: u32,
    ) -> Step<Process> {
        self.keep_return(cpu, bus, child)?;
        self.show_ends(bus, child)?;
        self.show_child(cpu, bus, child, entry)?;
        cpu.set_sr(ENTRY_SR);
        cpu.set_pc(GuestAddr(entry));
        Ok(Process::Goes)
    }

    /// Mode 5: the number of a bound file's program, in the high byte as the
    /// mode takes it.
    fn module_number(&mut self, bus: &mut RamBus, name: u32, wanted: u32) -> Step<i32> {
        let program = match self.program_file(bus, name)? {
            Ok(found) => found,
            Err(code) => return Ok(code),
        };
        let wanted = match read_text(bus, wanted) {
            Ok(text) => text,
            Err(code) => return Ok(code),
        };
        let number = module_named(&program.bytes, &wanted);
        Ok(number.map_or(NO_FILE, |number| i32::from(number) << 8))
    }

    /// Mode 3: the image at a place, with no PSP. Gives its size.
    fn load_at(
        &mut self,
        bus: &mut RamBus,
        (name, number): (u32, u8),
        base: u32,
        limit: u32,
    ) -> Step<i32> {
        let program = match self.program_file(bus, name)? {
            Ok(found) => found,
            Err(code) => return Ok(code),
        };
        let Some(image) = module(&program.bytes, number) else {
            return Ok(NOT_A_PROGRAM);
        };
        let limit = limit.min(self.memory.memory_end(bus).map_err(broken)?);
        let (base, limit) = (GuestAddr(base), GuestAddr(limit));
        if let Ok(wants) = wants(image, program.kind) {
            if base.0.saturating_add(wants.size) > limit.0 {
                return Ok(NO_MEMORY);
            }
        }
        match load(bus, image, program.kind, base, limit) {
            Ok(loaded) => Ok((loaded.image_end.0 - base.0) as i32),
            Err(LoadError::Range | LoadError::Size) => Ok(NO_MEMORY),
            Err(_) => Ok(NOT_A_PROGRAM),
        }
    }

    /// Mode 2: a line of a name and its arguments becomes the name of a file
    /// that is there and a command line. `path` can have thousands of folders,
    /// and each is read whole, so when the run is over, the rest is left.
    fn find_program(&self, bus: &mut RamBus, name: u32, cmdline: u32, env: u32) -> DosResult<i32> {
        let line = read_text(bus, name)?;
        // M0 uses the buffer for the name first, and what is past the command
        // line stays there.
        let (wanted, rest) = match split_line(&line) {
            Ok(([], _)) => return Err(NO_FILE),
            Ok(split) => split,
            Err(before) => {
                write_bytes(bus, cmdline, before)?;
                return Err(NO_FILE);
            }
        };
        write_text(bus, cmdline, wanted)?;
        let rest = &rest[..rest.len().min(255)];
        let mut counted = vec![rest.len() as u8];
        counted.extend_from_slice(rest);
        write_text(bus, cmdline, &counted)?;

        let endings: &[&[u8]] = if extension(wanted).is_some() {
            &[b""]
        } else {
            &[b".r", b".x"]
        };
        let mut folders = vec![Vec::new()];
        if vfs::last_part(wanted) == 0 {
            folders.extend(self.search_path(bus, env)?);
        }
        for folder in folders {
            for ending in endings {
                if self.control.ended().is_some() {
                    return Err(NO_FILE);
                }
                let mut full = folder.clone();
                full.extend_from_slice(wanted);
                full.extend_from_slice(ending);
                let Ok((at, last)) = self.place(bus, &full) else {
                    continue;
                };
                let found = self.drive(&at)?.stat(&at, &last, None);
                if found.is_ok_and(|entry| entry.attributes & FOLDER == 0) {
                    write_text(bus, name, &full)?;
                    return Ok(0);
                }
            }
        }
        Err(NO_FILE)
    }

    /// Where an environment is. Address 0 is the running process's.
    pub(crate) fn environment_at(&self, bus: &mut RamBus, env: u32) -> DosResult<u32> {
        if env != 0 {
            return Ok(env);
        }
        let current = self.memory.current(bus).map_err(|_| vfs::BAD_ACCESS)?;
        read_u32(bus, GuestAddr(current), &self.fields.env).map_err(|_| vfs::BAD_ACCESS)
    }

    /// The strings of an environment up to its end, an empty one. Address 0
    /// is the running process's. The size before them is not asked, as on M0.
    pub(crate) fn environment(&self, bus: &mut RamBus, env: u32) -> DosResult<Vec<u8>> {
        let env = self.environment_at(bus, env)?;
        let mut text = vec![0];
        for offset in 4..ENVIRONMENT_MAX {
            let byte = bus.read_byte(GuestAddr(env.wrapping_add(offset)));
            text.push(byte.map_err(|_| vfs::BAD_ACCESS)?);
            if text.ends_with(&[0, 0]) {
                break;
            }
        }
        Ok(text.split_off(1))
    }

    /// The folders of `path` in an environment, each with its separator.
    fn search_path(&self, bus: &mut RamBus, env: u32) -> DosResult<Vec<Vec<u8>>> {
        let text = self.environment(bus, env)?;
        let value = text
            .split(|byte| *byte == 0)
            .take_while(|variable| !variable.is_empty())
            .find_map(|variable| variable.strip_prefix(b"path="));
        Ok(value
            .unwrap_or_default()
            .split(|byte| *byte == b';')
            .filter(|folder| !folder.is_empty())
            .map(|folder| {
                let mut folder = folder.to_vec();
                if vfs::last_part(&folder) < folder.len() {
                    folder.push(b'\\');
                }
                folder
            })
            .collect())
    }

    /// `_EXIT`, `_EXIT2` and `_KEEPPR`, and the end that CTRL+C or an error is
    /// when no program has a handler.
    fn end(&mut self, opcode: u16, cpu: &mut M68kCpu, bus: &mut RamBus, sp: u32) -> Step<Process> {
        let mut args = Arguments { bus, at: sp };
        let unreadable = |_| Process::Stop("the arguments of an exit are outside guest RAM");
        let stays = opcode == 0xFF31;
        let size = if stays {
            args.long().map_err(unreadable)?
        } else {
            0
        };
        // A6 is where Human68k reads the code from.
        let a6 = args.at;
        let code = match opcode {
            0xFF00 => 0,
            0xFFF1 => BROKEN_OFF,
            0xFFF2 => GIVEN_UP,
            _ => args.word().map_err(unreadable)?,
        };
        // COMMAND.X ends such a program with `_EXIT2`, and a hook of that sees it.
        let taken = matches!(opcode, 0xFFF1 | 0xFFF2)
            .then(|| hook::hooked(bus, 0xFF4C))
            .flatten();
        if let Some(there) = taken {
            let sp = cpu.a(7).wrapping_sub(2);
            bus.write_word(GuestAddr(sp), code)
                .map_err(|_| Process::Stop("no memory at the stack of a program that is ended"))?;
            cpu.set_a(7, sp);
            cpu.set_pc(GuestAddr(hook::routine(opcode as u8)));
            return hook::enter(cpu, bus, 0xFF4C, there)
                .map(|()| Process::Goes)
                .ok_or(Process::Stop(
                    "no memory at the supervisor stack for a hook",
                ));
        }

        let current = self.memory.current(bus).map_err(broken)?;
        let chain = self.memory.chain(bus).map_err(broken)?;
        let find = |at: u32| chain.iter().find(|block| block.at == at).copied();
        let own = find(current).ok_or(Process::Stop("the running process has no block"))?;
        // The host's own process can be left with a handler of a program that
        // has ended.
        if own.prev == 0 {
            return Ok(Process::Ended(i32::from(code as i16)));
        }
        let parent = find(own.owner)
            .filter(|parent| parent.at != current)
            .ok_or(Process::Stop("the running process has no parent"))?;

        let at = GuestAddr(current);
        let f = self.fields.clone();
        let pc = read_u32(bus, at, &f.exit_pc).map_err(lost)?;
        let usp = read_u32(bus, at, &f.usp).map_err(lost)?;
        let ssp = read_u32(bus, at, &f.ssp).map_err(lost)?;
        let sr = read_u16(bus, at, &f.sr).map_err(lost)?;

        // A program that stays keeps its blocks and its handles.
        if stays {
            let length = size.saturating_add(PSP_SIZE - HEADER);
            self.memory
                .resize(bus, current + HEADER, length)
                .map_err(broken)?;
            self.memory
                .set_owner(bus, current, own.owner | STAYS)
                .map_err(broken)?;
            self.leave_open(current);
        } else {
            let mut blocks = self.memory.owned(&chain, current);
            if blocks.iter().any(|block| block.at == parent.at) {
                return Err(Process::Stop("the running process owns its parent"));
            }
            blocks.retain(|block| block.at != current);
            self.memory.release(bus, &blocks).map_err(broken)?;
            self.memory.free(bus, current + HEADER).map_err(broken)?;
            self.close_owned(current);
        }
        self.memory.set_current(bus, parent.at).map_err(broken)?;
        let result = u32::from(code) | if stays { STAYED } else { 0 };
        write_u32(bus, GuestAddr(0), &f.exit_code, result).map_err(lost)?;

        self.show_ends(bus, parent.at)?;

        // The root process is the host: it has nothing to go on with here,
        // unless the program has said where.
        if parent.prev == 0 && pc == hook::routine(0xF0) {
            return Ok(Process::Ended(i32::from(code as i16)));
        }
        cpu.set_d(0, result);
        cpu.set_a(0, parent.at);
        if !stays {
            cpu.set_a(1, current);
        }
        cpu.set_a(5, usp);
        cpu.set_a(6, a6);
        cpu.set_sr(SUPERVISOR);
        cpu.set_a(7, ssp);
        cpu.set_sr(0);
        cpu.set_a(7, usp);
        cpu.set_sr(sr);
        cpu.set_pc(GuestAddr(pc));
        Ok(Process::Goes)
    }
}

impl Memory {
    fn set_owner(&self, bus: &mut RamBus, at: u32, owner: u32) -> Result<(), MemoryError> {
        let chain = self.chain(bus)?;
        let block = chain.iter().find(|block| block.at == at).copied();
        let block = block.ok_or(MemoryError::Broken("the running process has no block"))?;
        self.write_header(bus, Block { owner, ..block })
    }
}

pub(crate) fn read_text(bus: &mut RamBus, at: u32) -> DosResult<Vec<u8>> {
    let mut out = Vec::new();
    for offset in 0..256 {
        let byte = bus
            .read_byte(GuestAddr(at.wrapping_add(offset)))
            .map_err(|_| vfs::BAD_ACCESS)?;
        if byte == 0 {
            return Ok(out);
        }
        out.push(byte);
    }
    Err(BAD_NAME)
}

fn write_text(bus: &mut RamBus, at: u32, text: &[u8]) -> DosResult {
    write_bytes(bus, at, &[text, &[0]].concat())
}

fn write_bytes(bus: &mut RamBus, at: u32, bytes: &[u8]) -> DosResult {
    for (offset, byte) in (0..).zip(bytes) {
        bus.write_byte(GuestAddr(at.wrapping_add(offset)), *byte)
            .map_err(|_| vfs::BAD_ACCESS)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_splits_at_its_first_space() {
        for (line, name, rest) in [
            (&b"CHILD \tq r"[..], &b"CHILD"[..], &b"q r"[..]),
            (b" CHILD", b"CHILD", b""),
            (b"CHILD/a b", b"CHILD", b"/a b"),
            (b"CHILD-a", b"CHILD", b"-a"),
            (b"", b"", b""),
        ] {
            assert_eq!(split_line(line), Ok((name, rest)));
        }
        assert_eq!(split_line(b"CH?LD"), Err(&b"CH"[..]));
    }

    #[test]
    fn an_extension_belongs_to_the_last_part() {
        assert_eq!(extension(b"\\A.B\\CHILD"), None);
        assert_eq!(extension(b"A:CHILD.x"), Some(b"X".to_vec()));
    }

    const ROOT: u32 = 0x2000;
    const PARENT: u32 = 0x3000;
    const CHILD: u32 = 0x4000;
    const STACK: u32 = 0x8000;

    /// A parent in supervisor mode or not, and its child, just started.
    fn family(sr: u16) -> (M68kCpu, RamBus, Dos) {
        let layouts = Layouts::builtin().unwrap();
        let mut bus = RamBus::new(0x10_0000, xnr_types::AddressMask::MC68000);
        let mut dos = Dos::new(&layouts, Vec::new()).unwrap();
        let word = |name| layouts.oswork.get(name).unwrap().offset;
        bus.write_long(GuestAddr(word("memory_end")), 0x10_0000)
            .unwrap();
        bus.write_long(GuestAddr(word("root_psp")), ROOT).unwrap();
        for (at, prev, owner, end, next) in [
            (ROOT, 0, 0, PARENT, PARENT),
            (PARENT, ROOT, ROOT, CHILD, CHILD),
            (CHILD, PARENT, PARENT, 0x6000, 0),
        ] {
            let block = Block {
                at,
                prev,
                owner,
                end,
                next,
            };
            dos.memory.write_header(&mut bus, block).unwrap();
        }
        dos.memory.set_current(&mut bus, CHILD).unwrap();
        let mut cpu = M68kCpu::new();
        cpu.set_sr(SUPERVISOR);
        cpu.set_a(7, STACK);
        cpu.set_sr(0);
        cpu.set_a(7, STACK + 0x1000);
        cpu.set_sr(sr);
        cpu.set_pc(GuestAddr(0x3200));
        dos.enter(&mut cpu, &mut bus, CHILD, 0x4100).unwrap();
        (cpu, bus, dos)
    }

    fn exit(cpu: &mut M68kCpu, bus: &mut RamBus, dos: &mut Dos) -> Process {
        bus.write_word(GuestAddr(0x9100), 0xFFFF).unwrap();
        dos.process_call(0xFF4C, cpu, bus, 0x9100, 0).unwrap()
    }

    #[test]
    fn a_parent_goes_on_in_its_own_mode() {
        for (sr, stack) in [(0x0011, STACK + 0x1000), (0x2300, STACK)] {
            let (mut cpu, mut bus, mut dos) = family(sr);
            assert_eq!(cpu.pc().0, 0x4100);
            assert_eq!(cpu.regs().sr & SUPERVISOR, 0);
            assert_eq!(exit(&mut cpu, &mut bus, &mut dos), Process::Goes);
            let regs = cpu.regs();
            assert_eq!((cpu.pc().0, regs.sr, regs.a[7]), (0x3200, sr, stack));
            assert_eq!(regs.d[0], 0xFFFF);
            assert_eq!(dos.memory.current(&mut bus), Ok(PARENT));
            assert_eq!(dos.memory.chain(&mut bus).unwrap().len(), 2);
        }
    }

    /// T-SEC-003. An exit that cannot know where to go stops the run, and
    /// changes nothing.
    #[test]
    fn a_damaged_family_stops_and_changes_nothing() {
        let current = Layouts::builtin()
            .unwrap()
            .oswork
            .get("m3_current_psp")
            .unwrap()
            .offset;
        for (name, at, value) in [
            ("no such process", current, 0x4010),
            ("a process far away", current, 0xFFFF_FFF0),
            ("its own parent", CHILD + 4, CHILD),
            ("no such parent", CHILD + 4, 0x3010),
            ("no owner", CHILD + 4, 0),
            ("a broken chain", PARENT + 12, PARENT),
            ("a ring of owners", PARENT + 4, CHILD),
        ] {
            let (mut cpu, mut bus, mut dos) = family(0);
            bus.write_word(GuestAddr(0x9100), 0xFFFF).unwrap();
            bus.write_long(GuestAddr(at), value).unwrap();
            let before = bus.ram()[..0xA000].to_vec();
            let result = exit(&mut cpu, &mut bus, &mut dos);
            assert!(matches!(result, Process::Stop(_)), "{name}: {result:?}");
            assert!(bus.ram()[..0xA000] == before[..], "{name}");
        }
        // Nothing starts a child for a process that is not there.
        for (mode, process) in [(0, 0xFFFF_FFF0), (1, 0x00E0_0000), (4, 0x12)] {
            let (mut cpu, mut bus, mut dos) = family(0);
            bus.write_word(GuestAddr(0x9100), mode).unwrap();
            bus.write_long(GuestAddr(current), process).unwrap();
            let before = bus.ram().to_vec();
            let result = dos.process_call(0xFF4B, &mut cpu, &mut bus, 0x9100, 0);
            assert!(matches!(result, Some(Process::Stop(_))), "{result:?}");
            assert!(bus.ram() == &before[..]);
        }
    }

    /// `_PSPSET`: the fields are those M0 fills, seen from the start of the PSP.
    #[test]
    fn a_program_makes_a_process_of_its_own_memory() {
        let (mut cpu, mut bus, mut dos) = family(0);
        cpu.set_pc(GuestAddr(0x4200));
        let made = 0x5000;
        for at in (made..made + PSP_SIZE).step_by(4) {
            bus.write_long(GuestAddr(at), 0xAAAA_AAAA).unwrap();
        }
        for (at, value) in [(0x10, 0x9400), (0x18, 0x27C4), (0x1C, 0x27C8)] {
            bus.write_long(GuestAddr(CHILD + at), value).unwrap();
        }
        bus.write_long(GuestAddr(0x9100), made + HEADER).unwrap();
        let result = dos.process_call(0xFF26, &mut cpu, &mut bus, 0x9100, 0);
        assert_eq!((result, cpu.regs().d[0]), (Some(Process::Goes), 0));
        assert_eq!(dos.memory.current(&mut bus), Ok(made));
        let end = made + PSP_SIZE;
        for (at, value) in [
            (0x10, 0x9400),
            (0x14, 0x4200),
            (0x18, 0x27C4),
            (0x1C, 0x27C8),
            (0x20, 0),
            (0x24, 0),
            (0x2C, 0),
            (0x30, end),
            (0x34, end),
            (0x38, end),
            (0x3C, STACK + 0x1000),
            (0x44, 0x0004_0008),
            (0x60, 0),
            (0x64, 0xAAAA_AAAA),
            (0x68, 0),
            (0x6C, 0xAAAA_AAAA),
        ] {
            let found = bus.read_long(GuestAddr(made + at)).unwrap();
            assert_eq!(found, value, "+{at:02X}");
        }
        let link = GuestAddr(CHILD + super::CHILD);
        assert_eq!(bus.read_long(link), Ok(made));

        // One that is not in guest RAM stops the run, and changes nothing.
        for wrong in [0x5001, 0x0F_FF90, 0xFFFF_FFF0] {
            let (mut cpu, mut bus, mut dos) = family(0);
            bus.write_long(GuestAddr(0x9100), wrong).unwrap();
            let before = bus.ram().to_vec();
            let result = dos.process_call(0xFF26, &mut cpu, &mut bus, 0x9100, 0);
            assert!(matches!(result, Some(Process::Stop(_))), "{result:?}");
            assert!(bus.ram() == &before[..]);
        }
    }
}
