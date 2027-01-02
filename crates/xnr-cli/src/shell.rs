//! `xnr shell`, and `xnr run --mode app-only`: programs from a drive.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, BufRead, IsTerminal};
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use xnr_iocs::{cells_from_stdout, font_log_line, font_window, load_user_cgrom, FontSource};
use xnr_kernel::{
    guest_text, run_scenario_m3, Control, CpuModel, Display, Drive, GuestMemory, Hardware, Reply,
    ScriptEnd, Session, StartError, TimePolicy, Typed, Watcher, DRIVES, EXT_DRIVES,
};

use crate::trace::{Trace, Wanted};
use crate::{describe, emit, result, save_snapshots, write_out};

/// The options both commands have, and what follows them.
struct Options {
    font: FontSource,
    drives: Vec<Option<Drive>>,
    policy: TimePolicy,
    memory: Option<GuestMemory>,
    /// `None` is the clock of the processor.
    clock_mhz: Option<u32>,
    hardware: Hardware,
    devices: Vec<String>,
    trace: Trace,
    /// Somebody who wants to know the calls when there is no trace.
    watcher: Option<(Watcher, bool)>,
    rest: Vec<String>,
}

/// Standard input, for the shell and for the programs it starts. The shell
/// takes lines, and a program one character at a time when it has none, so
/// that what it does not take is left for the shell.
struct Input {
    lines: Receiver<io::Result<Vec<u8>>>,
    /// What is left of the line that came last.
    rest: VecDeque<char>,
    /// The character a program was given last, and its bytes still to come.
    given: Option<char>,
    bytes: VecDeque<u8>,
    ended: bool,
    failed: bool,
}

impl Input {
    /// A thread reads, since a program that only looks for a key goes on.
    fn open() -> Self {
        let (sender, lines) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut input = io::stdin().lock();
            loop {
                let mut line = Vec::new();
                let read = input.read_until(b'\n', &mut line).map(|_| line);
                let last = !matches!(&read, Ok(line) if !line.is_empty());
                if sender.send(read).is_err() || last {
                    return;
                }
            }
        });
        Self {
            lines,
            rest: VecDeque::new(),
            given: None,
            bytes: VecDeque::new(),
            ended: false,
            failed: false,
        }
    }

    /// Whether there is a character, after waiting so long for one.
    fn fill(&mut self, patience: Option<Duration>) -> bool {
        while self.rest.is_empty() && !self.ended {
            let next = match patience {
                Some(patience) => match self.lines.recv_timeout(patience) {
                    Err(RecvTimeoutError::Timeout) => return false,
                    next => next.ok(),
                },
                None => self.lines.recv().ok(),
            };
            match next {
                Some(Ok(line)) if !line.is_empty() => match String::from_utf8(line) {
                    Ok(line) => self.rest.extend(line.chars()),
                    Err(_) => note!("the line is not UTF-8"),
                },
                other => {
                    self.ended = true;
                    self.failed = matches!(other, Some(Err(_)));
                }
            }
        }
        !self.rest.is_empty()
    }

    /// A line, or what a program has left of one; `None` at the end.
    fn line(&mut self) -> Result<Option<String>, ()> {
        self.bytes.clear();
        self.given = None;
        if !self.fill(None) {
            return if self.failed { Err(()) } else { Ok(None) };
        }
        let end = self.rest.iter().position(|char| *char == '\n');
        let end = end.map_or(self.rest.len(), |end| end + 1);
        Ok(Some(self.rest.drain(..end).collect()))
    }

    /// The next byte for a program that waits for a key, or looks for one.
    fn typed(&mut self, waits: bool) -> Typed {
        let patience = Duration::from_millis(if waits { 50 } else { 10 });
        loop {
            if let Some(byte) = self.bytes.pop_front() {
                return Typed::Byte(byte);
            }
            if !self.fill(Some(patience)) {
                return if self.ended {
                    Typed::Over
                } else {
                    Typed::NotYet
                };
            }
            self.given = self.rest.pop_front();
            match self.given {
                None | Some('\r') => {}
                Some('\n') => self.bytes.push_back(b'\r'),
                Some(char) => match guest_text(char.encode_utf8(&mut [0; 4])) {
                    Some(bytes) => self.bytes.extend(bytes),
                    None => note!("Human68k has no character for `{char}`"),
                },
            }
        }
    }

    /// The last byte was not taken. A character of which a program has taken
    /// the first byte is gone.
    fn take_back(&mut self) {
        if let Some(char) = self.given.take() {
            let whole = guest_text(char.encode_utf8(&mut [0; 4])).map_or(0, |bytes| bytes.len());
            if self.bytes.len() + 1 == whole {
                self.rest.push_front(char);
            }
        }
    }
}

/// The drives that a folder or a disk image is: a hard disk can be several.
pub fn open_drives(path: &str, writable: bool) -> Result<Vec<Drive>, &'static str> {
    Drive::open_all(Path::new(path), writable).map_err(|_| {
        "a drive is missing or a link, or is a file that is no 2HD disk image and no SASI or SCSI hard disk image; or another program has it open"
    })
}

/// `B=PATH`, `B=PATH:ro` or `B=PATH:rw`. The path is a folder or a disk image.
fn mount(text: &str, max_drives: usize) -> Result<(usize, String, bool), String> {
    let wrong = || {
        format!("--mount takes a letter from A and a folder or disk image, as B=PATH:ro: {text}")
    };
    let (letter, path) = text.split_once('=').ok_or_else(wrong)?;
    let drive = match letter.as_bytes() {
        [letter] => usize::from(letter.to_ascii_uppercase()).checked_sub(usize::from(b'A')),
        _ => None,
    };
    let drive = drive
        .filter(|drive| *drive < max_drives)
        .ok_or_else(wrong)?;
    let (folder, writable) = match path.rsplit_once(':') {
        Some((folder, "ro")) => (folder, false),
        Some((folder, "rw")) => (folder, true),
        _ => (path, false),
    };
    Ok((drive, folder.to_string(), writable))
}

/// The memory of a machine to play on, unless it is said. A machine that is
/// compared with a real one has the 2 MB of that one.
pub const TO_PLAY: GuestMemory = GuestMemory::MOST;

/// What `--memory` has: how much the guest has, in MB.
pub fn megabytes(text: &str) -> Result<GuestMemory, String> {
    let memory = text.parse().ok().and_then(GuestMemory::megabytes);
    memory.ok_or_else(|| "--memory takes a number of megabytes from 1 to 12".to_string())
}

/// What `--clock` has: CPU operating clock in MHz (10..=100).
pub fn clock_mhz(text: &str) -> Result<u32, String> {
    match text.parse::<u32>() {
        Ok(mhz) if (10..=100).contains(&mhz) => Ok(mhz),
        _ => Err("--clock takes a frequency in MHz from 10 to 100".to_string()),
    }
}

/// What `--cpu` has: the processor of the machine.
pub fn cpu_model(text: &str) -> Result<CpuModel, String> {
    CpuModel::from_name(text).ok_or_else(|| {
        let names: Vec<_> = CpuModel::ALL.iter().map(|model| model.name()).collect();
        format!("--cpu takes one of {}", names.join(", "))
    })
}

/// What `--local-mem` has: MiB of the local memory of a 060turbo board.
pub fn local_mib(text: &str) -> Result<u32, String> {
    match text.parse::<u32>() {
        Ok(mib) if xnr_types::LOCAL_MEMORY_SIZES.contains(&mib) => Ok(mib),
        _ => Err("--local-mem takes 16, 32, 64 or 128 (MiB of a 060turbo board)".to_string()),
    }
}

/// What `--ext` has: the engines of X68030 Serenity, `sylvia` and `olivia`, and
/// the Mercury Unit, `mercury`, apart by commas.
pub fn extensions(text: &str, hardware: &mut Hardware) -> Result<(), String> {
    for name in text
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        match name.to_ascii_lowercase().as_str() {
            "sylvia" => hardware.sylvia = true,
            "olivia" => hardware.olivia = true,
            "mercury" => hardware.mercury = true,
            _ => {
                return Err(format!(
                    "--ext takes sylvia, olivia and mercury, not {name}"
                ))
            }
        }
    }
    Ok(())
}

/// What follows the options goes to `check` before the file of a trace is made.
/// `logs` is whether the command has a log of its own instead of that file.
fn options<'a>(
    mut args: impl Iterator<Item = String>,
    check: &dyn Fn(&[String]) -> Result<(), &'a str>,
    logs: bool,
) -> Result<Options, String> {
    let mut font = None;
    let mut policy = TimePolicy::default();
    let mut memory = None;
    let mut clock = None;
    let mut hardware = Hardware::default();
    let mut drive = None;
    let mut writable = false;
    let mut ext_drives = false;
    let mut raw_mounts = Vec::new();
    let mut devices = Vec::new();
    let mut trace = Wanted::default();
    let mut rest = Vec::new();
    while let Some(flag) = args.next() {
        if !flag.starts_with("--") {
            rest.push(flag);
            rest.extend(args);
            break;
        }
        if flag == "--writable" {
            writable = true;
            continue;
        }
        if flag == "--ext-drives" {
            ext_drives = true;
            continue;
        }
        if flag == "--no-bus-wait" {
            hardware.no_bus_waits = true;
            continue;
        }
        if trace.takes(&flag) {
            continue;
        }
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        if trace.takes_with(&flag, &value)? {
            continue;
        }
        let chosen = match (flag.as_str(), value.as_str()) {
            ("--drive", _) => {
                drive = Some(value);
                continue;
            }
            ("--mount", _) => {
                raw_mounts.push(value);
                continue;
            }
            ("--device", _) => {
                devices.push(value);
                continue;
            }
            ("--memory", number) => {
                memory = Some(megabytes(number)?);
                continue;
            }
            ("--clock", number) => {
                clock = Some(clock_mhz(number)?);
                continue;
            }
            ("--cpu", name) => {
                hardware.cpu = cpu_model(name)?;
                continue;
            }
            ("--local-mem", number) => {
                hardware.local_mib = local_mib(number)?;
                continue;
            }
            ("--ext", names) => {
                extensions(names, &mut hardware)?;
                continue;
            }
            ("--time-policy", name) => {
                policy = match name {
                    "accelerated" => TimePolicy::Accelerated,
                    "fidelity" => TimePolicy::Fidelity,
                    _ => return Err("--time-policy takes accelerated or fidelity".to_string()),
                };
                continue;
            }
            ("--font", "compat") => FontSource::Compatible,
            ("--font", "minimal") => FontSource::Minimal,
            ("--cgrom", path) => {
                let image = load_user_cgrom(Path::new(path));
                FontSource::User(image.map_err(|_| "the CGROM image could not be read")?)
            }
            _ => return Err(format!("unsupported option: {flag} {value}")),
        };
        if font.replace(chosen).is_some() {
            return Err("two fonts are named".to_string());
        }
    }
    let max_drives = if ext_drives { EXT_DRIVES } else { DRIVES };
    let mut mounts = Vec::new();
    for raw in raw_mounts {
        mounts.push(mount(&raw, max_drives)?);
    }
    if let Some(folder) = drive {
        mounts.push((0, folder, writable));
    } else if writable {
        return Err("--writable needs --drive".to_string());
    }
    let mut drives: Vec<Option<Drive>> = (0..max_drives).map(|_| None).collect();
    for (drive, folder, writable) in mounts {
        let opened = open_drives(&folder, writable)?;
        for (part, opened) in opened.into_iter().enumerate() {
            let Some(place) = drives.get_mut(drive + part) else {
                note!("xnr: there are only {max_drives} drives; the parts of the disk after them are left out");
                break;
            };
            if place.replace(opened).is_some() {
                return Err("a drive is given twice; each part of a hard disk is one".to_string());
            }
        }
    }
    if logs && trace.is_wanted() {
        return Err("this command keeps the calls itself, and has no --trace".to_string());
    }
    if drives[0].is_none() {
        return Err(
            "--drive or --mount A= names the folder or disk image that is drive A".to_string(),
        );
    }
    check(&rest)?;
    Ok(Options {
        font: font.unwrap_or_default(),
        drives,
        policy,
        memory,
        clock_mhz: clock,
        hardware,
        devices,
        trace: trace.open()?,
        watcher: None,
        rest,
    })
}

type Opened = (Session, Vec<String>, Trace);

/// `program` is whether the command has one after its options.
fn open(args: impl Iterator<Item = String>, program: bool) -> Result<Opened, String> {
    let options = options(
        args,
        &|rest| match (rest.is_empty(), program) {
            (true, true) => Err("app-only needs the name of a program on the drive"),
            (false, false) => Err("shell takes no program; type its name in the shell"),
            _ => Ok(()),
        },
        false,
    )?;
    let window = font_window(options.font.clone());
    note!("{}", font_log_line(&options.font, &window));
    session(options, xnr_kernel::PATH.to_vec())
}

/// The machine, with its drivers loaded, and what is left of the options.
/// What the drivers say goes to standard error.
fn session(options: Options, path: Vec<u8>) -> Result<Opened, String> {
    let (font, drives, devices) = (options.font, options.drives, options.devices);
    let (trace, control) = (options.trace, Control::default());
    let watcher = trace.watcher().or(options.watcher);
    let memory = options.memory.unwrap_or_default();
    let hardware = (memory, options.hardware);
    let made = Session::watched_on(
        font,
        drives,
        vec![path],
        devices,
        &control,
        watcher,
        hardware,
    );
    let mut session = made.map_err(|error| {
        let message = start_error(&error);
        trace.end("host_error", &message);
        let _ = trace.finish(ExitCode::FAILURE);
        message
    })?;
    let greeting = Display::default().show(session.greeting());
    if !greeting.is_empty() {
        note!("{}", greeting.trim_end());
    }
    for gone in session.drivers_gone() {
        note!("xnr: the driver did not want to stay: {gone}");
    }
    session.set_time_policy(options.policy);
    if let Some(mhz) = options.clock_mhz {
        session.set_clock_mhz(mhz);
    }
    Ok((session, options.rest, trace))
}

fn start_error(error: &StartError) -> String {
    match error {
        StartError::Run(_) => "the machine did not start".to_string(),
        StartError::Driver(line, reason) => format!("the driver {line} was not loaded: {reason}"),
    }
}

/// What a DOS error says to a person.
pub fn reason(code: i32) -> &'static str {
    match code {
        -2 => "no such file",
        -3 => "no such folder",
        -8 => "not enough memory",
        -11 => "not a program",
        -13 => "not a name",
        -15 => "no such drive",
        _ if code < -0x0100_0000 => "not enough memory",
        _ => "refused",
    }
}

/// Read lines until `EXIT` or the end of the input. What programs write goes
/// to standard output.
pub fn shell_command(args: impl Iterator<Item = String>) -> ExitCode {
    let (mut session, trace) = match open(args, false) {
        Ok((session, _, trace)) => (session, trace),
        Err(message) => return refuse(&message),
    };
    let code = shell(&mut session, &trace);
    trace.finish(code)
}

fn shell(session: &mut Session, trace: &Trace) -> ExitCode {
    let prompts = io::stdin().is_terminal();
    let input = Rc::new(RefCell::new(Input::open()));
    let source = Rc::clone(&input);
    session.set_typist(Box::new(move |waits| source.borrow_mut().typed(waits)));
    loop {
        if prompts {
            write_out(&format!("{}>", session.folder()));
        }
        let next = input.borrow_mut().line();
        let line = match next {
            Ok(Some(line)) => line,
            Ok(None) => return ExitCode::SUCCESS,
            Err(()) => {
                note!("xnr: the input could not be read");
                return ExitCode::FAILURE;
            }
        };
        let mut display = Display::default();
        let reply = session.line(&line, &mut |bytes| write_out(&display.show(bytes)));
        if input.borrow().given.is_some() && session.take_back_typed() {
            input.borrow_mut().take_back();
        }
        trace.reply(&reply);
        match reply {
            Reply::Text(text) => write_out(&text),
            Reply::Ran { exit_code: 0, .. } => {}
            Reply::Ran { exit_code, .. } => note!("exit code {exit_code}"),
            Reply::Refused(code) => note!("{} ({code})", reason(code)),
            Reply::Stopped(error) => {
                let (_, code, message) = describe(&error);
                note!("stopped: {code}: {message}");
            }
            // The host keeps one byte of it.
            Reply::Leave(code) => return ExitCode::from(code as u8),
        }
    }
}

/// One program of the drive, with no shell and no screen: the result is the
/// same document `xnr run FILE` gives.
pub fn app_command(args: impl Iterator<Item = String>) -> ExitCode {
    let (mut session, words, trace) = match open(args, true) {
        Ok(opened) => opened,
        Err(message) => return refuse(&message),
    };
    let name = words[0].rsplit(['\\', '/', ':']).next().unwrap_or("run");
    let request = name.split('.').next().unwrap_or("run").to_string();
    let mut stdout = Vec::new();
    let reply = session.launch(&words.join(" "), &mut |bytes| {
        stdout.extend_from_slice(bytes);
    });
    trace.reply(&reply);
    let failed = |status: &str, code: &str, message: &str| {
        let notes = [(code, message)];
        emit(&result::document(
            &request, status, None, &stdout, None, 0, &notes,
        ));
    };
    match reply {
        Reply::Ran { exit_code, steps } => {
            for missing in session.service().missing_font() {
                note!(
                    "font missing code={:04X} height={}",
                    missing.code,
                    missing.height
                );
            }
            let cells = cells_from_stdout(&session.text_vram(), &stdout);
            emit(&result::document(
                &request,
                "exited",
                Some(exit_code),
                &stdout,
                Some(&cells),
                steps,
                &[],
            ));
        }
        Reply::Refused(code) => {
            failed("host_error", "host_error", reason(code));
            return trace.finish(ExitCode::from(1));
        }
        Reply::Stopped(error) => {
            let (status, code, message) = describe(&error);
            failed(status, code, &message);
        }
        Reply::Text(_) | Reply::Leave(_) => unreachable!("launch starts programs only"),
    }
    trace.finish(ExitCode::SUCCESS)
}

/// `xnr scenario --m3`: a script of input for a program of the drive.
pub fn scenario_m3_command(mut args: impl Iterator<Item = String>, usage: &str) -> ExitCode {
    let (mut script, mut out, mut path) = (None, None, None);
    let (mut rest, mut before) = (Vec::new(), Vec::new());
    let mut pictures = false;
    while let Some(flag) = args.next() {
        let slot = match flag.as_str() {
            "--script" => &mut script,
            "--out" => &mut out,
            "--path" => &mut path,
            "--picture" => {
                pictures = true;
                continue;
            }
            "--before" => {
                before.extend(args.next());
                continue;
            }
            // The other options are read later, and these may stand among them.
            "--no-bus-wait" => {
                rest.push(flag);
                continue;
            }
            "--memory" | "--clock" | "--cpu" | "--local-mem" | "--ext" => {
                rest.extend([flag].into_iter().chain(args.next()));
                continue;
            }
            _ => {
                rest.push(flag);
                rest.extend(args);
                break;
            }
        };
        *slot = args.next();
    }
    let (Some(script), Some(out)) = (script, out) else {
        return refuse(usage);
    };
    let Ok(script) = std::fs::read_to_string(&script) else {
        return refuse("the script could not be read");
    };
    let (mut session, line, trace) =
        match prepare(rest, path, &before, usage, GuestMemory::default()) {
            Ok(made) => made,
            Err(message) => return refuse(&message),
        };
    let control = Control::default();
    let (snapshots, end) = match run_scenario_m3(&mut session, &line, &script, pictures, &control) {
        Ok(done) => done,
        Err(error) => {
            let message = format!("the scenario stopped: {error:?}");
            trace.end("host_error", &message);
            return trace.finish(refuse(&message));
        }
    };
    trace.script_end(end.as_ref(), ("script_over", "the script is over"));
    let saved = save_snapshots(snapshots, Path::new(&out));
    let Some(end) = end else {
        return trace.finish(saved);
    };
    note!("xnr: the scenario stopped: {}", why(&end));
    trace.finish(ExitCode::from(1))
}

/// What to tell a person of a program that did not go on.
pub fn why(end: &ScriptEnd) -> String {
    match end {
        ScriptEnd::Refused(code) => format!("{} ({code})", reason(*code)),
        ScriptEnd::Exited(code) => format!("the program ended with exit code {code}"),
        ScriptEnd::Stopped(error) => {
            let (_, code, message) = describe(error);
            format!("{code}: {message}")
        }
    }
}

/// The machine for a program and the line that starts it, after the lines of
/// `before` have run. `rest` has the options of all commands and the program,
/// and `usual` is the memory when they say none.
pub fn prepare(
    rest: Vec<String>,
    path: Option<String>,
    before: &[String],
    usage: &str,
    usual: GuestMemory,
) -> Result<(Session, String, Trace), String> {
    let path = variable(path)?;
    let mut options = options(
        rest.into_iter(),
        &|rest| (!rest.is_empty()).then_some(()).ok_or(usage),
        false,
    )?;
    options.memory.get_or_insert(usual);
    made(options, path, before)
}

fn made(
    options: Options,
    path: Vec<u8>,
    before: &[String],
) -> Result<(Session, String, Trace), String> {
    let (mut session, words, trace) = session(options, path)?;
    for line in before {
        let reply = session.line(line, &mut |_| ());
        trace.reply(&reply);
        let failed = match reply {
            Reply::Text(_) | Reply::Ran { exit_code: 0, .. } => continue,
            Reply::Ran { exit_code, .. } | Reply::Leave(exit_code) => {
                format!("exit code {exit_code}")
            }
            Reply::Refused(code) => format!("{} ({code})", reason(code)),
            Reply::Stopped(error) => describe(&error).2,
        };
        let _ = trace.finish(ExitCode::FAILURE);
        return Err(format!("`{line}` did not end well: {failed}"));
    }
    Ok((session, words.join(" "), trace))
}

/// The same for a command that keeps the calls itself, and has no `--trace`.
pub fn prepare_watched(
    rest: Vec<String>,
    path: Option<String>,
    before: &[String],
    usage: &str,
    watcher: Watcher,
) -> Result<(Session, String), String> {
    let path = variable(path)?;
    let mut options = options(
        rest.into_iter(),
        &|rest| (!rest.is_empty()).then_some(()).ok_or(usage),
        true,
    )?;
    options.memory.get_or_insert(TO_PLAY);
    options.watcher = Some((watcher, false));
    let (session, line, _) = made(options, path, before)?;
    Ok((session, line))
}

/// Same as [`prepare_watched`], except an initial guest program command line is
/// optional (used by `xnr worker`, which can launch programs later via
/// `vm.app.run`).
pub fn prepare_watched_optional(
    rest: Vec<String>,
    path: Option<String>,
    before: &[String],
    watcher: Watcher,
) -> Result<(Session, Option<String>), String> {
    let path = variable(path)?;
    let mut options = options(rest.into_iter(), &|_| Ok(()), true)?;
    options.memory.get_or_insert(TO_PLAY);
    options.watcher = Some((watcher, false));
    let (session, line, _) = made(options, path, before)?;
    let initial = (!line.is_empty()).then_some(line);
    Ok((session, initial))
}

fn variable(path: Option<String>) -> Result<Vec<u8>, String> {
    let Some(path) = path else {
        return Ok(xnr_kernel::PATH.to_vec());
    };
    let path = xnr_kernel::guest_text(&format!("path={path}"));
    path.ok_or("the path has a character that Human68k does not".to_string())
}

pub fn refuse(message: &str) -> ExitCode {
    note!("xnr: {message}");
    ExitCode::from(2)
}
