//! A small shell of XNR's own, and programs started from the drive without
//! one (DOS-005).
//!
//! The shell is the root process. What it starts goes through `_EXEC`'s own
//! path, so a program sees what it would see from a parent. It knows `DIR`,
//! `CD` and `EXIT`; everything else is a program. It is not COMMAND.X.

use xnr_cpu::M68kCpu;
use xnr_iocs::FontSource;
use xnr_machine::{GuestMemory, Hardware, TimePolicy};
use xnr_types::{CpuModel, GuestAddr};

use crate::dos::Dos;
use crate::drive::Drive;
use crate::driver::{self, StartError};
use crate::layout::AccessError;
use crate::limits::{Control, Usage};
use crate::run::{follow, load_drivers, start_empty, Output, RunError, Started, Typist};
use crate::running::Running;
use crate::scenario::ScriptEnd;
use crate::vfs::{self, DosResult, Entry, HostFolder, FOLDER};
use crate::watch::{Watch, Watcher};

/// Where the shell keeps a line, inside the root block.
const LINE_AT: u32 = 0x9200;
const CMDLINE_AT: u32 = 0x9000;
pub const LINE_MAX: usize = 255;
/// Where the shell looks for programs: the environment a session has when none is given.
pub const PATH: &[u8] = b"path=\\;\\SYS;\\BIN";

/// What became of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// The shell's own answer.
    Text(String),
    /// A program ran to its end.
    Ran { exit_code: i32, steps: u64 },
    /// What was asked for is not there, or is no program: the DOS error.
    Refused(i32),
    /// A program was stopped. The machine has started afresh; the folder is
    /// as it was.
    Stopped(RunError),
    /// `EXIT`.
    Leave(i32),
}

pub struct Session {
    machine: Started,
    font: FontSource,
    memory: GuestMemory,
    /// The processor and the engines, which a machine made afresh has again.
    hardware: Hardware,
    /// The clock that the host chose, which a machine made afresh has again.
    clock_mhz: Option<u32>,
    variables: Vec<Vec<u8>>,
    drivers: Vec<String>,
    /// The drivers that did not want to stay, and what all of them wrote.
    gone: Vec<String>,
    greeting: Vec<u8>,
    /// They are loaded again before the next use.
    unloaded: bool,
    /// What drivers took since the last program.
    spent: Usage,
    /// Where characters for programs come from, when nobody is at the keys.
    typist: Option<Typist>,
}

/// Host text as the guest's bytes, or `None` when a character has none.
pub fn to_guest(line: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for char in line.chars() {
        if char.is_ascii() {
            out.push(char as u8);
        } else {
            out.extend(vfs::to_shift_jis(char.encode_utf8(&mut [0; 4]))?);
        }
    }
    Some(out)
}

/// Guest text for a host terminal. Escape sequences and other controls do not
/// reach the terminal, and a character cut in two waits for its rest.
#[derive(Debug, Default)]
pub struct Display {
    held: Vec<u8>,
}

impl Display {
    pub fn show(&mut self, bytes: &[u8]) -> String {
        self.held.extend_from_slice(bytes);
        let mut out = String::new();
        let mut at = 0;
        while at < self.held.len() {
            let rest = &self.held[at..];
            let taken = match rest {
                [0x1B] | [0x1B, b'['] => break,
                [0x1B, b'[', tail @ ..] => {
                    match tail.iter().position(|byte| (0x40..0x7F).contains(byte)) {
                        Some(end) => end + 3,
                        // Numbers without an end are no sequence.
                        None if tail.len() > 32 => 2,
                        None => break,
                    }
                }
                [0x1B, ..] => 2,
                [0x81..=0x9F | 0xE0..=0xFC] => break,
                [0x81..=0x9F | 0xE0..=0xFC, _, ..] => {
                    match vfs::to_host(&rest[..2]) {
                        Ok(text) => out.push_str(&text),
                        Err(_) => out.push('\u{FFFD}'),
                    }
                    2
                }
                [byte, ..] => {
                    match byte {
                        b'\r' | b'\n' | b'\t' | 0x20..=0x7E => out.push(char::from(*byte)),
                        0xA1..=0xDF => out.push_str(&vfs::to_host(&[*byte]).unwrap_or_default()),
                        _ => {}
                    }
                    1
                }
                [] => break,
            };
            at += taken;
        }
        self.held.drain(..at);
        out
    }
}

/// Split a line at the first space: the command, and the rest without the
/// spaces around it.
fn split(line: &str) -> (&str, &str) {
    let line = line.trim();
    match line.split_once([' ', '\t']) {
        Some((command, rest)) => (command, rest.trim()),
        None => (line, ""),
    }
}

impl Session {
    pub fn new(font: FontSource, drives: Vec<Option<Drive>>) -> Result<Self, RunError> {
        Self::with_variables(font, drives, vec![PATH.to_vec()])
    }

    /// With an environment of its own, each variable as `NAME=value` in the
    /// guest's bytes.
    pub fn with_variables(
        font: FontSource,
        drives: Vec<Option<Drive>>,
        variables: Vec<Vec<u8>>,
    ) -> Result<Self, RunError> {
        let control = Control::default();
        let made = Self::with_drivers(font, drives, variables, Vec::new(), &control);
        made.map_err(|error| match error {
            StartError::Run(error) => error,
            // There are none.
            StartError::Driver(..) => RunError::Boot(AccessError::Range),
        })
    }

    /// With device drivers of the guest, as `DEVICE =` in CONFIG.SYS has them:
    /// each a path on a drive and its arguments. What a driver keeps in memory,
    /// such as a RAM disk, is lost when a program is stopped.
    pub fn with_drivers(
        font: FontSource,
        drives: Vec<Option<Drive>>,
        variables: Vec<Vec<u8>>,
        drivers: Vec<String>,
        control: &Control,
    ) -> Result<Self, StartError> {
        let memory = GuestMemory::default();
        Self::watched(font, drives, variables, drivers, control, None, memory)
    }

    /// [`Session::with_drivers`], with somebody who is told of all calls from
    /// the first driver on, and whether to measure how long the host takes, and
    /// with so much memory.
    pub fn watched(
        font: FontSource,
        drives: Vec<Option<Drive>>,
        variables: Vec<Vec<u8>>,
        drivers: Vec<String>,
        control: &Control,
        watcher: Option<(Watcher, bool)>,
        memory: GuestMemory,
    ) -> Result<Self, StartError> {
        let hardware = (memory, Hardware::default());
        Self::watched_on(font, drives, variables, drivers, control, watcher, hardware)
    }

    /// [`Session::watched`] on a machine with this processor. The drivers are
    /// loaded on it too.
    pub fn watched_on(
        font: FontSource,
        drives: Vec<Option<Drive>>,
        variables: Vec<Vec<u8>>,
        drivers: Vec<String>,
        control: &Control,
        watcher: Option<(Watcher, bool)>,
        (memory, hardware): (GuestMemory, Hardware),
    ) -> Result<Self, StartError> {
        let mut machine = start_empty(font.clone(), drives, &variables, memory, hardware)?;
        machine.service.watch = watcher.map(|(tell, timed)| Watch::new(tell, timed));
        let start = machine.bus.elapsed();
        machine.service.watch(control, start);
        let gone = load_drivers(&mut machine, &drivers)?;
        let spent = Usage {
            steps: std::mem::take(&mut machine.service.driver_steps),
            cycles: machine.bus.elapsed() - start,
            ..Usage::default()
        };
        Ok(Self {
            greeting: std::mem::take(&mut machine.service.output),
            machine,
            font,
            memory,
            hardware,
            clock_mhz: None,
            variables,
            drivers,
            gone,
            unloaded: false,
            spent,
            typist: None,
        })
    }

    /// The drivers whose INIT gave an error. They are not there.
    pub fn drivers_gone(&self) -> &[String] {
        &self.gone
    }

    /// What the drivers wrote when they were loaded.
    pub fn greeting(&self) -> &[u8] {
        &self.greeting
    }

    /// Give the next program a file for its handle 0.
    pub fn set_input(&mut self, folder: &HostFolder, name: &str) -> Result<(), i32> {
        let name = to_guest(name).ok_or(vfs::BAD_NAME)?;
        let now = self.machine.service.now(&mut self.machine.bus);
        self.with_dos(|dos, _| dos.set_input(folder, &name, now))
    }

    /// From now on a program that has no key gets a character from here.
    pub fn set_typist(&mut self, typist: Typist) {
        self.typist = Some(typist);
    }

    /// Whether the last character that was typed is still there for the next
    /// program. If so it is taken back.
    pub fn take_back_typed(&mut self) -> bool {
        let Started { service, bus, .. } = &mut self.machine;
        service.has_keys(bus) && service.forget_keys(bus).is_some()
    }

    /// The current folder, as a prompt has it.
    pub fn folder(&mut self) -> String {
        let bytes = self.with_dos(|dos, bus| dos.folder_text(bus));
        let text = bytes.and_then(|bytes| vfs::to_host(&bytes));
        text.unwrap_or_default()
    }

    fn with_dos<T>(
        &mut self,
        act: impl FnOnce(&mut Dos, &mut xnr_machine::RamBus) -> DosResult<T>,
    ) -> DosResult<T> {
        let dos = self.machine.service.dos_mut().ok_or(vfs::BAD_DRIVE)?;
        act(dos, &mut self.machine.bus)
    }

    /// One line: a command of the shell, or a program.
    pub fn line(&mut self, line: &str, output: Output) -> Reply {
        self.line_with(line, &Control::default(), output)
    }

    /// [`Session::line`] with limits.
    pub fn line_with(&mut self, line: &str, control: &Control, output: Output) -> Reply {
        let (command, rest) = split(line);
        let Some(argument) = to_guest(rest) else {
            return Reply::Refused(vfs::BAD_NAME);
        };
        let command = command.to_ascii_uppercase();
        let looks = match command.as_bytes() {
            [letter, b':'] => self.may_be_of_driver(*letter),
            _ => matches!(&command[..], "DIR" | "CD" | "CHDIR"),
        };
        if looks {
            if let Err(error) = self.refresh(control) {
                return self.afresh(error);
            }
        }
        let result = match command.as_str() {
            "" => Ok(String::new()),
            name if name.len() == 2 && name.ends_with(':') => self
                .with_dos(|dos, bus| dos.go_to_drive(bus, name.as_bytes()[0]))
                .map(|_| String::new()),
            "DIR" => self
                .with_dos(|dos, bus| dos.folder_list(bus, &argument))
                .map(|entries| listing(&entries)),
            "CD" | "CHDIR" if rest.is_empty() => Ok(format!("{}\n", self.folder())),
            "CD" | "CHDIR" => self
                .with_dos(|dos, bus| dos.change_to(bus, &argument))
                .map(|_| String::new()),
            "EXIT" if rest.is_empty() => return Reply::Leave(0),
            "EXIT" => {
                return rest
                    .parse()
                    .map_or(Reply::Refused(vfs::BAD_NAME), Reply::Leave)
            }
            _ => return self.launch_with(line, control, output).0,
        };
        result.map_or_else(Reply::Refused, Reply::Text)
    }

    /// Start a program by a line of its name and arguments, found as `_EXEC`
    /// mode 2 finds it, and run it to its end.
    pub fn launch(&mut self, line: &str, output: Output) -> Reply {
        self.launch_with(line, &Control::default(), output).0
    }

    /// [`Session::launch`] with limits. The use is there for a program that
    /// was stopped too. What drivers took before it, since the last program, is
    /// a part of it.
    pub fn launch_with(&mut self, line: &str, control: &Control, output: Output) -> (Reply, Usage) {
        let none = Usage::default();
        let line = match to_guest(line.trim()) {
            Some(line) if line.len() <= LINE_MAX => line,
            _ => return (Reply::Refused(vfs::BAD_NAME), none),
        };
        match self.begin(&line, control) {
            Ok(Ok(())) => {}
            Ok(Err(code)) => {
                // The search for the program ends with the run, as if it were
                // not there.
                let Some(error) = control.ended() else {
                    return (Reply::Refused(code), none);
                };
                let spent = std::mem::take(&mut self.spent);
                return (self.afresh(error), spent);
            }
            Err(error) => {
                let spent = std::mem::take(&mut self.spent);
                return (self.afresh(error), spent);
            }
        }
        let rest = self.rest_of(control);
        let spent = std::mem::take(&mut self.spent);
        let (ended, mut usage) =
            follow(&mut self.machine, &[], &rest, output, self.typist.as_mut());
        usage.steps += spent.steps;
        usage.cycles += spent.cycles;
        let steps = usage.steps;
        let reply = match ended {
            Ok(exit_code) => Reply::Ran { exit_code, steps },
            Err(error) => self.afresh(error),
        };
        (reply, usage)
    }

    /// Whether a driver has to be asked before anybody goes to this drive.
    fn may_be_of_driver(&mut self, letter: u8) -> bool {
        let unloaded = self.unloaded;
        let dos = self.machine.service.dos_mut();
        unloaded || dos.is_some_and(|dos| dos.is_of_driver(letter))
    }

    /// The limits without what drivers have taken of them.
    fn rest_of(&self, control: &Control) -> Control {
        let mut rest = control.clone();
        let limits = &mut rest.limits;
        limits.steps = limits.steps.saturating_sub(self.spent.steps);
        limits.cycles = limits.cycles.saturating_sub(self.spent.cycles);
        rest
    }

    /// The drives of drivers as they are now, for the host to look at.
    fn refresh(&mut self, control: &Control) -> Result<(), RunError> {
        if self.drivers.is_empty() {
            return Ok(());
        }
        let start = self.machine.bus.elapsed();
        let rest = self.rest_of(control);
        self.machine.service.watch(&rest, start);
        let done = self.refresh_drives();
        self.spent.steps += std::mem::take(&mut self.machine.service.driver_steps);
        self.spent.cycles += self.machine.bus.elapsed() - start;
        done
    }

    fn refresh_drives(&mut self) -> Result<(), RunError> {
        if self.unloaded {
            load_drivers(&mut self.machine, &self.drivers).map_err(|error| match error {
                StartError::Run(error) => error,
                StartError::Driver(..) => RunError::Broken {
                    pc: 0,
                    reason: "a driver could not be loaded again",
                },
            })?;
            self.unloaded = false;
        }
        let Started {
            cpu, bus, service, ..
        } = &mut self.machine;
        *cpu = M68kCpu::for_bus(bus);
        crate::run::set_stacks(cpu);
        let done = driver::refresh_all(service, cpu, bus);
        // What a driver writes here is nobody's output.
        service.output.clear();
        done
    }

    fn begin(&mut self, line: &[u8], control: &Control) -> Result<DosResult, RunError> {
        self.refresh(control)?;
        let Started {
            cpu, bus, service, ..
        } = &mut self.machine;
        for (offset, byte) in (0..).zip(line.iter().chain(&[0])) {
            bus.write_byte(GuestAddr(LINE_AT + offset), *byte)
                .map_err(|_| RunError::Boot(AccessError::Range))?;
        }
        // The stacks of the root process, as at the start.
        *cpu = M68kCpu::for_bus(bus);
        crate::run::set_stacks(cpu);
        let now = service.now(bus);
        let Some(dos) = service.dos_mut() else {
            return Ok(Err(vfs::BAD_DRIVE));
        };
        let started = dos
            .start_program(cpu, bus, LINE_AT, CMDLINE_AT, now)
            .map_err(|reason| match reason {
                Some(reason) => RunError::Broken { pc: 0, reason },
                None => RunError::Unsupported {
                    pc: 0,
                    detail: 0,
                    opcode: 0,
                },
            });
        if let (Ok(Ok(())), Some(watch)) = (&started, &mut service.watch) {
            let name = line.split(|byte| matches!(byte, b' ' | b'\t')).next();
            watch.program(&vfs::to_host(name.unwrap_or_default()).unwrap_or_default());
        }
        started
    }

    /// A stopped program may have left anything behind: a new machine, with
    /// the same drives, in the same folders.
    fn afresh(&mut self, error: RunError) -> Reply {
        let places = self.with_dos(|dos, bus| dos.places(bus));
        let drives = self.machine.service.dos_mut().map(Dos::take_drives);
        let drives = drives.unwrap_or_default();
        let policy = self.machine.service.policy;
        let watch = self.machine.service.watch.take();
        match start_empty(
            self.font.clone(),
            drives,
            &self.variables,
            self.memory,
            self.hardware,
        ) {
            Ok(mut machine) => {
                machine.service.policy = policy;
                if let Some(mhz) = self.clock_mhz {
                    machine.bus.set_clock_mhz(mhz);
                }
                machine.service.watch = watch;
                self.machine = machine;
                self.unloaded = true;
                self.spent = Usage::default();
                for folder in places.unwrap_or_default() {
                    // A folder that is gone leaves its drive at the root.
                    let _ = self.with_dos(|dos, bus| dos.change_to(bus, &folder));
                    let _ = self.with_dos(|dos, bus| dos.go_to_drive(bus, folder[0]));
                }
                Reply::Stopped(error)
            }
            Err(error) => Reply::Stopped(error),
        }
    }

    /// Start a program and leave it at its first instruction, for a script.
    pub(crate) fn begin_script(&mut self, line: &str) -> Result<DosResult<&mut Started>, RunError> {
        let Some(line) = to_guest(line).filter(|line| line.len() <= LINE_MAX) else {
            return Ok(Err(vfs::BAD_NAME));
        };
        let begun = self.begin(&line, &Control::default())?;
        Ok(begun.map(|()| &mut self.machine))
    }

    /// Start a program and leave it at its first instruction, for a host that
    /// moves it on.
    pub fn start(&mut self, line: &str) -> Result<Running<'_>, ScriptEnd> {
        let policy = self.machine.service.policy;
        let about = format!("{line}\n{}\n{policy:?}", self.drivers.join("\n"));
        match self.begin_script(line) {
            Ok(Ok(machine)) => Ok(Running::new(machine, about.into_bytes())),
            Ok(Err(code)) => Err(ScriptEnd::Refused(code)),
            Err(error) => Err(ScriptEnd::Stopped(error)),
        }
    }

    /// How the programs spend virtual time. The default is
    /// [`TimePolicy::Accelerated`]: the calls take none.
    pub fn set_time_policy(&mut self, policy: TimePolicy) {
        self.machine.service.policy = policy;
    }

    /// Set the CPU operating clock in MHz (10..=100, default 10).
    pub fn set_clock_mhz(&mut self, mhz: u32) {
        self.clock_mhz = Some(mhz);
        self.machine.bus.set_clock_mhz(mhz);
    }

    /// The processor of the machine.
    pub fn cpu_model(&self) -> CpuModel {
        self.hardware.cpu
    }

    /// The processor and the engines of the machine.
    pub fn hardware(&self) -> Hardware {
        self.hardware
    }

    /// The clock of the machine in MHz.
    pub fn clock_mhz(&self) -> u32 {
        self.machine.bus.clock_mhz()
    }

    /// Enable the opt-in virtual character device `XNRSVC` (disabled in base profile).
    pub fn set_xnrsvc(&mut self, handler: crate::dos::XnrSvcHandler) {
        if let Some(dos) = self.machine.service.dos_mut() {
            dos.set_xnrsvc(handler);
        }
    }

    pub fn service(&self) -> &crate::service::P1Service {
        &self.machine.service
    }

    pub fn text_vram(&mut self) -> Vec<u8> {
        let tvram = self.machine.bus.tvram_mut();
        tvram.map(|bytes| bytes.to_vec()).unwrap_or_default()
    }
}

/// `DIR`: one line for each entry.
fn listing(entries: &[Entry]) -> String {
    let mut out = String::new();
    for entry in entries {
        let name = vfs::to_host(&entry.name).unwrap_or_default();
        let size = if entry.attributes & FOLDER != 0 {
            "<dir>".to_string()
        } else {
            entry.size.to_string()
        };
        // A two-byte character is two columns wide.
        let room = 22usize.saturating_sub(entry.name.len());
        let (date, time) = (entry.time >> 16, entry.time & 0xFFFF);
        out.push_str(&format!(
            "{name}{:room$} {size:>10}  {:04}-{:02}-{:02} {:02}:{:02}\n",
            "",
            (date >> 9) + 1980,
            date >> 5 & 15,
            date & 31,
            time >> 11,
            time >> 5 & 63,
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// `_PRINT` of the command line's text, and `_EXIT2` with its length.
    const ECHO: &[u16] = &[
        0x7400, 0x141A, // moveq #0,d2 / move.b (a2)+,d2
        0x2F0A, 0xFF09, 0x588F, // move.l a2,-(sp) / _PRINT / addq.l #4,sp
        0x3F02, 0xFF4C, // move.w d2,-(sp) / _EXIT2
    ];
    /// `_KEEPPR`, with 16 bytes and code 5.
    const STAY: &[u16] = &[0x3F3C, 5, 0x4878, 0x10, 0xFF31];
    /// An illegal instruction.
    const CRASH: &[u16] = &[0x4AFC];

    fn raw(words: &[u16]) -> Vec<u8> {
        words.iter().flat_map(|word| word.to_be_bytes()).collect()
    }

    fn session(name: &str) -> (Session, PathBuf) {
        let root = std::env::temp_dir().join(format!("xnr-shell-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("BIN")).unwrap();
        std::fs::create_dir_all(root.join("漢字")).unwrap();
        for (path, words) in [
            ("BIN/ECHO.R", ECHO),
            ("STAY.R", STAY),
            ("CRASH.R", CRASH),
            ("漢字/HERE.R", ECHO),
        ] {
            std::fs::write(root.join(path), raw(words)).unwrap();
        }
        std::fs::write(root.join("TEXT.X"), [b'?'; 100]).unwrap();
        let drive = HostFolder::new(&root, false).unwrap();
        let session = Session::new(FontSource::Minimal, vec![Some(drive.into())]).unwrap();
        (session, root)
    }

    fn say(session: &mut Session, line: &str) -> (Reply, Vec<u8>) {
        let mut seen = Vec::new();
        let reply = session.line(line, &mut |bytes| seen.extend_from_slice(bytes));
        (reply, seen)
    }

    fn exit_code(reply: &Reply) -> Option<i32> {
        match reply {
            Reply::Ran { exit_code, .. } => Some(*exit_code),
            _ => None,
        }
    }

    #[test]
    fn the_input_has_the_time_of_the_machine() {
        // _FILEDATE of handle 0 / swap d0 / _EXIT2 with the date.
        const DATE: &[u16] = &[0x42A7, 0x4267, 0xFF57, 0x5C8F, 0x4840, 0x3F00, 0xFF4C];
        let (mut shell, root) = session("input");
        std::fs::write(root.join("DATE.R"), raw(DATE)).unwrap();
        // Its time on the host is another: the host has only just written it.
        std::fs::write(root.join("IN.TXT"), b"in").unwrap();
        let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(700_000_000);
        let file = std::fs::File::options()
            .write(true)
            .open(root.join("IN.TXT"));
        file.unwrap().set_modified(long_ago).unwrap();
        let folder = HostFolder::new(&root, false).unwrap();
        shell.set_input(&folder, "IN.TXT").unwrap();
        let now = shell.machine.service.now(&mut shell.machine.bus);
        let (reply, _) = say(&mut shell, "DATE");
        assert_eq!(exit_code(&reply), Some((now >> 16) as i32));
        drop((shell, folder));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn folders_and_programs() {
        let (mut shell, root) = session("use");
        let (Reply::Text(list), _) = say(&mut shell, "dir") else {
            panic!("no list");
        };
        for name in ["BIN", "STAY.R", "漢字"] {
            assert!(list.contains(name), "{list}");
        }
        let (Reply::Text(list), _) = say(&mut shell, "DIR *.R") else {
            panic!("no list");
        };
        assert_eq!(list.lines().count(), 2, "{list}");
        // Found by `path`, with its arguments, from any folder.
        for folder in ["", "cd 漢字"] {
            say(&mut shell, folder);
            let (reply, seen) = say(&mut shell, "echo  a bc");
            assert_eq!((exit_code(&reply), &seen[..]), (Some(4), &b"a bc"[..]));
        }
        assert_eq!(shell.folder(), "A:\\漢字");
        assert_eq!(exit_code(&say(&mut shell, "here.r 1").0), Some(1));
        assert_eq!(exit_code(&say(&mut shell, "stay").0), Some(5));
        say(&mut shell, "cd \\");
        assert_eq!(say(&mut shell, "cd nowhere").0, Reply::Refused(-3));
        assert_eq!(say(&mut shell, "cd ..\\..").0, Reply::Refused(-13));
        assert_eq!(say(&mut shell, "nothing").0, Reply::Refused(-2));
        assert_eq!(say(&mut shell, "text.x").0, Reply::Refused(-11));
        assert_eq!(say(&mut shell, "exit 3").0, Reply::Leave(3));
        drop(shell);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Each drive has its own current folder, and both outlive a stopped
    /// program. A drive that is not there changes nothing.
    #[test]
    fn two_drives() {
        let (shell, root) = session("drives");
        drop(shell);
        let open = |path: &std::path::Path| Some(HostFolder::new(path, false).unwrap().into());
        let drives = vec![open(&root), None, open(&root.join("BIN"))];
        let mut shell = Session::new(FontSource::Minimal, drives).unwrap();
        say(&mut shell, "cd 漢字");
        assert_eq!(say(&mut shell, "b:").0, Reply::Refused(vfs::BAD_DRIVE));
        assert_eq!(say(&mut shell, "Z:").0, Reply::Refused(vfs::BAD_DRIVE));
        assert_eq!(shell.folder(), "A:\\漢字");
        assert_eq!(say(&mut shell, "c:").0, Reply::Text(String::new()));
        assert_eq!(shell.folder(), "C:\\");
        assert_eq!(exit_code(&say(&mut shell, "echo x").0), Some(1));
        let (reply, _) = say(&mut shell, "a:\\crash.r");
        assert!(matches!(reply, Reply::Stopped(_)), "{reply:?}");
        assert_eq!(shell.folder(), "C:\\");
        say(&mut shell, "a:");
        assert_eq!(shell.folder(), "A:\\漢字");
        drop(shell);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Programs one after another leave no memory taken, but for those that
    /// stay; a stopped one leaves a machine that works, in the same folder.
    #[test]
    fn programs_do_not_wear_the_machine_out() {
        let (mut shell, root) = session("wear");
        let blocks = |shell: &mut Session| {
            shell
                .with_dos(|dos, bus| Ok(dos.memory.chain(bus).unwrap().len()))
                .unwrap()
        };
        let start = blocks(&mut shell);
        for _ in 0..50 {
            assert_eq!(exit_code(&say(&mut shell, "echo x").0), Some(1));
        }
        assert_eq!(blocks(&mut shell), start);
        assert_eq!(exit_code(&say(&mut shell, "\\stay").0), Some(5));
        assert_eq!(blocks(&mut shell), start + 1);
        say(&mut shell, "cd bin");
        let (reply, _) = say(&mut shell, "\\crash.r");
        assert!(matches!(reply, Reply::Stopped(_)), "{reply:?}");
        assert_eq!(shell.folder(), "A:\\bin");
        assert_eq!(exit_code(&say(&mut shell, "echo x").0), Some(1));
        drop(shell);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// An X file of 8 bytes of code, with one field or the tail changed.
    fn x_file(change: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut file = vec![0; 64];
        file[..2].copy_from_slice(b"HU");
        file[0x0F] = 8; // text
        file[0x17] = 4; // BSS
        file[0x1B] = 2; // relocation
        file.extend(raw(&[0xFF00, 0x4E71, 0, 0, 4]));
        change(&mut file);
        file
    }

    /// T-LOAD-003. A file that is no sound program is refused before anything
    /// is changed: the chain, the running process and all of memory but the
    /// shell's own line are as they were, and no handle is taken.
    #[test]
    fn broken_files_are_refused_and_change_nothing() {
        let (mut shell, root) = session("broken");
        let long = |at: usize, value: u32| {
            move |file: &mut Vec<u8>| file[at..at + 4].copy_from_slice(&value.to_be_bytes())
        };
        let room = -0x7F00_0000..=-0x7E00_0000;
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("empty", Vec::new()),
            ("short header", b"HU".to_vec()),
            ("no magic", x_file(|file| file[0] = 0)),
            ("cut in its code", x_file(|file| file.truncate(68))),
            ("cut in its relocation", x_file(|file| file.truncate(73))),
            ("an odd start", x_file(long(0x08, 1))),
            ("a start outside", x_file(long(0x08, 0x100))),
            ("a start below its base", x_file(long(0x04, 0x100))),
            ("a distance past the end", x_file(|file| file[73] = 8)),
            ("half a long distance", x_file(|file| file[73] = 1)),
            ("relocation past the file", x_file(long(0x18, 0x7FFF_FFFE))),
            ("text past memory", x_file(long(0x0C, 0xFFFF_FFFF))),
            ("data past memory", x_file(long(0x10, 0xFFFF_FFF8))),
            ("BSS past memory", x_file(long(0x14, 0xFFFF_FFF8))),
        ];
        std::fs::write(root.join("GOOD.X"), x_file(|_| ())).unwrap();
        assert_eq!(exit_code(&say(&mut shell, "good").0), Some(0));
        for (name, bytes) in files {
            std::fs::write(root.join("BAD.X"), bytes).unwrap();
            say(&mut shell, "bad.x");
            let before = shell.machine.bus.ram().to_vec();
            let (reply, _) = say(&mut shell, "bad.x");
            let Reply::Refused(code) = reply else {
                panic!("{name}: {reply:?}");
            };
            assert!(code == -11 || room.contains(&code), "{name}: {code}");
            assert!(shell.machine.bus.ram() == &before[..], "{name}");
            let open = shell.with_dos(|dos, _| Ok(dos.open_files())).unwrap();
            assert_eq!(open, 0, "{name}");
        }
        assert_eq!(exit_code(&say(&mut shell, "good").0), Some(0));
        drop(shell);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A program that writes without end stops at a limit, and takes no more
    /// of the host than that.
    #[test]
    fn endless_output_stops() {
        let (mut shell, root) = session("flood");
        // pea 0x10000 / pea 0x1000 / move.w #1,-(sp) / _WRITE / lea 10(sp),sp / bra
        let flood = [
            0x4879, 1, 0, 0x4878, 0x1000, 0x3F3C, 1, 0xFF40, 0x4FEF, 10, 0x60EA,
        ];
        std::fs::write(root.join("FLOOD.R"), raw(&flood)).unwrap();
        let mut seen = 0;
        let reply = shell.line("flood", &mut |bytes| seen += bytes.len());
        assert_eq!(reply, Reply::Stopped(RunError::Output));
        assert!(seen <= crate::run::OUTPUT_LIMIT + 0x1_0000, "{seen}");
        assert!(shell.service().output.is_empty());
        drop(shell);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A driver of characters with the name `SELF`, as an R file: `init` is
    /// done for INIT with the end at its end, and `other` for the rest.
    fn self_driver(name: &[u8; 8], init: &[u16], other: &[u16]) -> Vec<u8> {
        const AT: u32 = 0x1_FF00;
        let mut file = 0xFFFF_FFFFu32.to_be_bytes().to_vec();
        file.extend(0x8000u16.to_be_bytes());
        for routine in [AT + 0x20, AT + 0x22] {
            file.extend(routine.to_be_bytes());
        }
        file.extend(name);
        file.extend(b"SELF\0\0\0\0\0\0");
        // rts / tst.b 2(a5) / bne other / move.l #end,14(a5)
        let end = AT as usize + 0x30 + 2 * (init.len() + 1 + other.len() + 1);
        let skip = 0x6600 | (8 + 2 * (init.len() as u16 + 1));
        let start = [
            0x4E75,
            0x4A2D,
            2,
            skip,
            0x2B7C,
            (end >> 16) as u16,
            end as u16,
            14,
        ];
        file.extend(raw(&start));
        for part in [init, other] {
            file.extend(raw(part));
            file.extend(raw(&[0x4E75]));
        }
        file
    }

    /// Open `SELF`, whose name is in the driver, and write a character to it.
    const TO_SELF: &[u16] = &[
        0x3F3C, 1, 0x2F3C, 1, 0xFF16, 0xFF3D, 0x5C8F, // move.w #1,-(sp) / pea name / _OPEN
        0x3F00, 0x3F3C, 0x61, 0xFF1D, 0x588F, // d0 / 'a' / _FPUTC
    ];

    fn with_driver(
        name: &str,
        driver: &[u8],
        line: &str,
        control: &Control,
    ) -> (Result<Session, StartError>, PathBuf) {
        let (shell, root) = session(name);
        drop(shell);
        std::fs::write(root.join("SELF.SYS"), driver).unwrap();
        let mut write = TO_SELF.to_vec();
        write.push(0xFF00);
        std::fs::write(root.join("WRITE.R"), raw(&write)).unwrap();
        let drive = HostFolder::new(&root, true).unwrap();
        let lines = vec![line.to_string()];
        let drives = vec![Some(drive.into())];
        let made = Session::with_drivers(
            FontSource::Minimal,
            drives,
            vec![PATH.to_vec()],
            lines,
            control,
        );
        (made, root)
    }

    /// Drivers that end nowhere, or come back wrong, end what waits for them
    /// and nothing else.
    #[test]
    fn a_driver_cannot_hold_the_host() {
        let late = || Control {
            deadline: Some(std::time::Instant::now() + std::time::Duration::from_millis(200)),
            ..Control::default()
        };
        let forever = [0x60FE];
        // clr.l -(sp) / jmp $FF1078
        let stack = [0x42A7, 0x4EF9, 0x00FF, 0x1078];
        for (case, other) in [&forever[..], &stack, TO_SELF].into_iter().enumerate() {
            let name = format!("driver-{case}");
            let driver = self_driver(b"SELF    ", &[], other);
            let (made, root) = with_driver(&name, &driver, "\\self.sys", &Control::default());
            let mut shell = made.unwrap();
            // Again after the machine was made anew, with its driver.
            for _ in 0..2 {
                let start = std::time::Instant::now();
                let (reply, _) = shell.launch_with("write", &late(), &mut |_| {});
                match case {
                    0 => assert_eq!(reply, Reply::Stopped(RunError::Late)),
                    _ => assert!(
                        matches!(reply, Reply::Stopped(RunError::Broken { .. })),
                        "{case}: {reply:?}"
                    ),
                }
                assert!(start.elapsed().as_secs() < 5, "{case}");
                assert_eq!(exit_code(&say(&mut shell, "\\bin\\echo abc").0), Some(3));
            }
            drop(shell);
            std::fs::remove_dir_all(root).unwrap();
        }
        let driver = self_driver(b"SELF    ", &forever, &[]);
        let (made, root) = with_driver("driver-init", &driver, "\\self.sys", &late());
        assert_eq!(made.err(), Some(StartError::Run(RunError::Late)));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// What M3 keeps of the disk of a driver: read again when the driver says
    /// that it is another one and after `_DISKWRT`, written with the check that
    /// `_VERIFY` asks for, and lost when the driver did not take it.
    #[test]
    fn the_disk_of_a_driver_is_the_drivers() {
        // The logger: its place, where it notes requests, and its disk.
        const AT: u32 = 0x1_FF00;
        let driver = include_bytes!("../../../tests/guest/driver/blk.sys");
        let (made, root) = with_driver("driver-disk", driver, "\\self.sys", &Control::default());
        // _VERIFY 1 / _CREATE of the name behind / _EXIT2 with the answer
        let mut make = raw(&[
            0x3F3C, 1, 0xFF2E, 0x548F, 0x3F3C, 0x20, 0x487A, 10, 0xFF3C, 0x5C8F, 0x3F00, 0xFF4C,
        ]);
        make.extend(b"B:\\MADE\0");
        std::fs::write(root.join("MAKE.R"), make).unwrap();
        // _DISKWRT of what is behind to sector 1 of B, the root / _EXIT
        let mut sector = raw(&[0x3F3C, 1, 0x3F3C, 1, 0x3F3C, 2, 0x487A, 6, 0xFFF4, 0xFF00]);
        let entry = |name: &[u8; 11]| {
            let mut entry = [0; 32];
            entry[..11].copy_from_slice(name);
            entry[11] = 0x20;
            entry
        };
        sector.extend(entry(b"SECTOR     "));
        sector.extend([0; 992]);
        std::fs::write(root.join("SECTOR.R"), sector).unwrap();

        let mut shell = made.unwrap();
        let long = |shell: &mut Session, at: u32| {
            let bus = &mut shell.machine.bus;
            bus.read_long(GuestAddr(at)).unwrap()
        };
        let put = |shell: &mut Session, at: u32, bytes: &[u8]| {
            for (at, byte) in (at..).zip(bytes) {
                let bus = &mut shell.machine.bus;
                bus.write_byte(GuestAddr(at), *byte).unwrap();
            }
        };
        let list = |shell: &mut Session| match say(shell, "dir b:").0 {
            Reply::Text(text) => text,
            other => panic!("{other:?}"),
        };
        // The commands noted from the number given on.
        let commands = |shell: &mut Session, from: u32| -> Vec<u8> {
            let (log, count) = (long(shell, AT + 22), long(shell, AT + 26));
            let bus = &mut shell.machine.bus;
            let noted = (from..count).map(|number| GuestAddr(log + number * 64 + 2));
            noted.map(|at| bus.read_byte(at).unwrap()).collect()
        };
        assert_eq!(list(&mut shell), "");
        let noted = long(&mut shell, AT + 26);
        assert_eq!(exit_code(&say(&mut shell, "make").0), Some(5));
        let seen = commands(&mut shell, noted);
        assert!(seen.contains(&9) && !seen.contains(&8), "{seen:?}");
        assert!(list(&mut shell).starts_with("MADE "));

        // The next output fails with "no such sector".
        put(&mut shell, AT + 30, &0x7008u16.to_be_bytes());
        put(&mut shell, AT + 32, &9u16.to_be_bytes());
        std::fs::write(root.join("LATE.R"), {
            let mut late = std::fs::read(root.join("MAKE.R")).unwrap();
            let name = late.len() - 5;
            late[name..name + 4].copy_from_slice(b"LATE");
            late
        })
        .unwrap();
        assert_eq!(exit_code(&say(&mut shell, "late").0), Some(vfs::BAD_ACCESS));
        assert!(!list(&mut shell).contains("LATE"));

        assert_eq!(exit_code(&say(&mut shell, "sector").0), Some(0));
        assert!(list(&mut shell).starts_with("SECTOR "));

        // Another disk, first unnoticed: move.b #1,14(a5) is the answer.
        let store = long(&mut shell, AT + 264);
        put(&mut shell, store + 1024, &entry(b"OTHER      "));
        assert!(list(&mut shell).starts_with("SECTOR "));
        let ram = shell.machine.bus.ram();
        let is_answer = |bytes: &[u8]| bytes == [0x1B, 0x7C, 0, 1, 0, 14];
        let at = ram.windows(6).position(is_answer).unwrap() as u32;
        put(&mut shell, at + 3, &[0xFF]);
        assert!(list(&mut shell).starts_with("OTHER "));
        drop(shell);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// What was in a sector of the disk before is no answer when that of the
    /// new disk cannot be read.
    #[test]
    fn a_sector_that_cannot_be_read_is_an_error() {
        const AT: u32 = 0x1_FF00;
        let driver = include_bytes!("../../../tests/guest/driver/torn.sys");
        let (made, root) = with_driver("driver-torn", driver, "\\self.sys", &Control::default());
        let mut shell = made.unwrap();
        // The root of its disk, and the sector it refuses.
        let store = shell.machine.bus.read_long(GuestAddr(AT + 264)).unwrap();
        let entry = *b"HERE       \x20";
        for (at, byte) in (store + 1024..).zip(&entry) {
            shell.machine.bus.write_byte(GuestAddr(at), *byte).unwrap();
        }
        for (torn, there) in [(0xFFFF, true), (1, false), (40, true), (1, false)] {
            let bus = &mut shell.machine.bus;
            bus.write_word(GuestAddr(AT + 288), torn).unwrap();
            match say(&mut shell, "dir b:").0 {
                Reply::Text(text) => assert!(there && text.starts_with("HERE "), "{text}"),
                other => assert_eq!((there, other), (false, Reply::Refused(vfs::BAD_ACCESS))),
            }
        }
        drop(shell);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A disk that is always another one, with some ten million instructions
    /// for each of its sectors: every limit of the run ends the reading of it,
    /// also before the program has started, and what was used is told.
    #[test]
    fn the_limits_hold_inside_drivers() {
        let slow = include_bytes!("../../../tests/guest/driver/slow.sys");
        let (made, root) = with_driver("driver-slow", slow, "\\self.sys", &Control::default());
        let mut shell = made.unwrap();
        let late = || Control {
            deadline: Some(std::time::Instant::now() + std::time::Duration::from_millis(200)),
            ..Control::default()
        };
        let start = std::time::Instant::now();
        let (reply, _) = shell.launch_with("write", &late(), &mut |_| {});
        assert_eq!(reply, Reply::Stopped(RunError::Late));
        let reply = shell.line_with("dir", &late(), &mut |_| {});
        assert_eq!(reply, Reply::Stopped(RunError::Late));
        let cancelled = Control {
            cancel: Some(std::sync::Arc::new(true.into())),
            ..Control::default()
        };
        let reply = shell.line_with("dir", &cancelled, &mut |_| {});
        assert_eq!(reply, Reply::Stopped(RunError::Cancelled));
        assert!(start.elapsed().as_secs() < 5);

        // The same inside a program: a device that answers nothing.
        let driver = self_driver(b"SELF    ", &[], &[0x60FE]);
        let (made, other) = with_driver("driver-ends", &driver, "\\self.sys", &Control::default());
        let limited = |steps, cycles| Control {
            limits: crate::limits::Limits {
                steps,
                cycles,
                ..crate::limits::Limits::default()
            },
            ..Control::default()
        };
        for shell in [&mut shell, &mut made.unwrap()] {
            let control = limited(u64::MAX, 3_000_000);
            let (reply, usage) = shell.launch_with("write", &control, &mut |_| {});
            assert_eq!(reply, Reply::Stopped(RunError::Cycles));
            assert!((3_000_000..3_001_000).contains(&usage.cycles), "{usage:?}");
            assert!(usage.steps > 100_000, "{usage:?}");
            let control = limited(200_000, u64::MAX);
            let (reply, usage) = shell.launch_with("write", &control, &mut |_| {});
            assert_eq!(reply, Reply::Stopped(RunError::Budget));
            assert!((199_990..=200_010).contains(&usage.steps), "{usage:?}");
        }
        drop(shell);
        for root in [root, other] {
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    /// A run that ends before its program was found is no missing program.
    #[test]
    fn a_run_can_end_before_its_program_starts() {
        let (mut shell, root) = session("early");
        let late = Control {
            deadline: Some(std::time::Instant::now()),
            ..Control::default()
        };
        let cancelled = Control {
            cancel: Some(std::sync::Arc::new(true.into())),
            ..Control::default()
        };
        for (control, error) in [(late, RunError::Late), (cancelled, RunError::Cancelled)] {
            let (reply, _) = shell.launch_with("nothing", &control, &mut |_| {});
            assert_eq!(reply, Reply::Stopped(error));
        }
        let (reply, _) = shell.launch_with("nothing", &Control::default(), &mut |_| {});
        assert_eq!(reply, Reply::Refused(-2));
        drop(shell);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// One call can need a million short requests. None of them is long enough
    /// to look at the deadline on the way.
    #[test]
    fn the_deadline_holds_between_short_requests() {
        // move.w #1000,d0 / dbra d0,*
        let driver = self_driver(b"SELF    ", &[], &[0x303C, 1000, 0x51C8, 0xFFFE]);
        let (made, root) = with_driver("driver-short", &driver, "\\self.sys", &Control::default());
        let mut shell = made.unwrap();
        // Open it, then 1 MiB from $10000 on: a request for each character.
        let mut long = TO_SELF[..7].to_vec();
        long.extend([
            0x2F3C, 0x10, 0, 0x2F3C, 1, 0, 0x3F00, 0xFF40, 0xFF00, // d0 / _WRITE / _EXIT
        ]);
        std::fs::write(root.join("LONG.R"), raw(&long)).unwrap();
        // As in the tests of the command line, for a slow machine.
        let slowness = std::env::var("XNR_TEST_SLOWNESS").map_or(1, |text| text.parse().unwrap());
        let start = std::time::Instant::now();
        let control = Control {
            deadline: Some(start + std::time::Duration::from_millis(200) * slowness),
            ..Control::default()
        };
        let (reply, usage) = shell.launch_with("long", &control, &mut |_| {});
        assert_eq!(reply, Reply::Stopped(RunError::Late));
        assert!(
            start.elapsed().as_secs() < 3 * u64::from(slowness),
            "{usage:?}"
        );
        assert!(usage.steps > 100_000, "{usage:?}");
        drop(shell);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// What is no driver for M3 is refused with a reason before the start.
    #[test]
    fn drivers_that_cannot_work_are_refused() {
        let good = self_driver(b"SELF    ", &[], &[]);
        // move.l #$1FF00,14(a5): it ends where it starts.
        let leaves = self_driver(b"SELF    ", &[0x2B7C, 1, 0xFF00, 14], &[]);
        let outside = self_driver(b"SELF    ", &[0x2B7C, 0x7FFF, 0xFFFE, 14], &[]);
        // It has one drive, and the table of it is empty.
        let mut drive = self_driver(b"\x01DISK   ", &[0x1B7C, 1, 13, 0x42AD, 18], &[]);
        drive[4] = 0;
        let mut odd = good.clone();
        odd[..4].copy_from_slice(&0x1_FF01u32.to_be_bytes());
        let mut ring = good.clone();
        ring[..4].copy_from_slice(&0x1_FF00u32.to_be_bytes());
        let cases = [
            ("FAST:IOB", self_driver(b"FAST:IOB", &[], &[]), "Human68k"),
            ("FDDEV", self_driver(b"FDDEV*/*", &[], &[]), "Human68k"),
            ("CON", self_driver(b"CON     ", &[], &[]), "console"),
            ("leaves", leaves, "ends"),
            ("outside", outside, "ends"),
            ("a drive", drive, ""),
            ("odd", odd, "no header"),
            ("ring", ring, "do not end"),
            ("empty", vec![], ""),
            ("half", good[..12].to_vec(), ""),
        ];
        for (case, driver, word) in cases {
            let (made, root) =
                with_driver("driver-refused", &driver, "\\self.sys", &Control::default());
            let Err(StartError::Driver(line, reason)) = made else {
                panic!("{case} was taken");
            };
            assert_eq!(line, "\\self.sys");
            assert!(reason.contains(word), "{case}: {reason}");
            std::fs::remove_dir_all(root).unwrap();
        }
        for (line, word) in [
            ("\\none.sys", "read"),
            ("  ", "name"),
            ("\\self.sys あ𠮷", ""),
        ] {
            let (made, root) = with_driver("driver-line", &good, line, &Control::default());
            let Err(StartError::Driver(_, reason)) = made else {
                panic!("{line} was taken");
            };
            assert!(reason.contains(word), "{line}: {reason}");
            std::fs::remove_dir_all(root).unwrap();
        }
        // move.w #$700D,3(a5) is an error of INIT, and the run goes on.
        let error = self_driver(b"SELF    ", &[0x1B7C, 0x0D, 3], &[]);
        let (made, root) = with_driver("driver-gone", &error, "\\self.sys", &Control::default());
        let mut shell = made.unwrap();
        assert_eq!(shell.drivers_gone(), ["\\self.sys"]);
        assert_eq!(exit_code(&say(&mut shell, "\\bin\\echo abc").0), Some(3));
        drop(shell);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_terminal_gets_text_only() {
        let mut display = Display::default();
        assert_eq!(display.show(b"a\x1b[3"), "a");
        assert_eq!(display.show(b"3mb\x07\x8a"), "b");
        assert_eq!(display.show(b"\xbf\xb1\r\n"), "漢ｱ\r\n");
        assert_eq!(display.show(b"\x1b]0;x"), "0;x");
    }
}
