/// A line of standard output. When nobody reads it the command is over, with
/// an exit code that says so; `println!` would panic.
macro_rules! say {
    ($($text:tt)*) => {
        $crate::write_out(&format!("{}\n", format_args!($($text)*)))
    };
}

/// A line for a person on standard error. It is no loss when nobody reads it.
macro_rules! note {
    ($($text:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), $($text)*);
    }};
}

mod mcp;
mod play;
mod result;
mod service;
mod shell;
mod tape;
mod trace;
mod worker;

use std::env;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::thread;

use serde_json::Value;
use xnr_iocs::{cells_from_stdout, font_log_line, font_window, load_user_cgrom, FontSource};
use xnr_kernel::{
    boot_m0, boot_m1, compare, run_program_on, run_scenario, Cells, FaultKind, GuestMemory, Kind,
    M0Error, Observation, Picture, RunError, Snapshot, Snapshots, DRIVES, M0_STEP_LIMIT, REGIONS,
};

/// The machine is some hundred KB, and more than the first thread of Windows has
/// (1 MB) when it is not optimized.
const STACK: usize = 8 << 20;

fn main() -> ExitCode {
    let work = thread::Builder::new()
        .name("xnr".into())
        .stack_size(STACK)
        .spawn(command);
    match work {
        // A panic has said what it was. 101 is what it ends the first thread with.
        Ok(work) => work.join().unwrap_or(ExitCode::from(101)),
        Err(error) => {
            note!("xnr: {error}");
            ExitCode::from(2)
        }
    }
}

fn command() -> ExitCode {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("--version") | Some("-V") => {
            say!("xnr {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("run") => run_command(args),
        Some("play") => play::play_command(args),
        Some("mcp") => mcp::mcp_command(args),
        Some("worker") => worker::worker_command(args),
        Some("shell") => shell::shell_command(args),
        Some("describe") => service::describe_command(args),
        Some("invoke") => service::invoke_command(args),
        Some("boot") => boot_command(args),
        Some("diff") => diff_command(args),
        Some("scenario") => scenario_command(args),
        Some(other) => {
            note!("xnr: unsupported command: {other}");
            note!(
                "usage: xnr --version | xnr run FILE [--memory 1-12] [--cpu MODEL] [--ext sylvia,olivia,mercury] [--cgrom PATH | --font compat|minimal] [--drive FOLDER|IMAGE [--writable]] [--trace FILE [--trace-id NAME] [--trace-limit MEGABYTES] [--trace-time]] | xnr run --mode app-only --drive FOLDER|IMAGE [--writable] [--mount B=PATH[:ro|:rw]] [--device 'PATH ARGUMENTS']... [--memory 1-12] [--time-policy accelerated|fidelity] [--cgrom PATH | --font compat|minimal] [--trace FILE] NAME [ARGUMENTS] | xnr shell --drive FOLDER|IMAGE [--writable] [--mount B=PATH[:ro|:rw]] [--device 'PATH ARGUMENTS']... [--memory 1-12] [--cpu 68000|68ec030|68ec030+fpu|68030|68040|68060|060turbo] [--local-mem 16|32|64|128] [--ext sylvia,olivia,mercury] [--clock 10-100] [--no-bus-wait] [--time-policy accelerated|fidelity] [--cgrom PATH | --font compat|minimal] [--trace FILE] | xnr play [--fast] [--memory 1-12] [--cpu MODEL] [--ext sylvia,olivia,mercury] [--clock 10-100] [--no-bus-wait] [--path FOLDERS] [--before LINE]... [--trace FILE] --drive FOLDER|IMAGE [--writable] NAME [ARGUMENTS] | xnr mcp [--layers l0,l1,l2] [--allow-write] [--out FOLDER] [--call-seconds N] [--memory 1-12] [--path FOLDERS] [--before LINE]... --drive FOLDER|IMAGE [--writable] NAME [ARGUMENTS] | xnr describe --config FILE | xnr invoke --config FILE [--request FILE] | xnr boot --ipl PATH --disk PATH --cgrom PATH [--m1] [--dump-ram PATH] [--dump-tvram PATH] | xnr diff LEFT RIGHT | xnr scenario --ipl PATH --disk PATH --cgrom PATH --script PATH --out DIR [--picture] [--m1] | xnr scenario --m3 --script PATH --out DIR [--picture] [--memory 1-12] [--path FOLDERS] [--before LINE]... [--device 'PATH ARGUMENTS']... [--trace FILE] --drive FOLDER|IMAGE [--writable] NAME [ARGS]"
            );
            ExitCode::from(2)
        }
        None => {
            note!(
                "usage: xnr --version | xnr run FILE [--memory 1-12] [--cpu MODEL] [--ext sylvia,olivia,mercury] [--cgrom PATH | --font compat|minimal] [--drive FOLDER|IMAGE [--writable]] [--trace FILE [--trace-id NAME] [--trace-limit MEGABYTES] [--trace-time]] | xnr run --mode app-only --drive FOLDER|IMAGE [--writable] [--mount B=PATH[:ro|:rw]] [--device 'PATH ARGUMENTS']... [--memory 1-12] [--time-policy accelerated|fidelity] [--cgrom PATH | --font compat|minimal] [--trace FILE] NAME [ARGUMENTS] | xnr shell --drive FOLDER|IMAGE [--writable] [--mount B=PATH[:ro|:rw]] [--device 'PATH ARGUMENTS']... [--memory 1-12] [--cpu 68000|68ec030|68ec030+fpu|68030|68040|68060|060turbo] [--local-mem 16|32|64|128] [--ext sylvia,olivia,mercury] [--clock 10-100] [--no-bus-wait] [--time-policy accelerated|fidelity] [--cgrom PATH | --font compat|minimal] [--trace FILE] | xnr play [--fast] [--memory 1-12] [--cpu MODEL] [--ext sylvia,olivia,mercury] [--clock 10-100] [--no-bus-wait] [--path FOLDERS] [--before LINE]... [--trace FILE] --drive FOLDER|IMAGE [--writable] NAME [ARGUMENTS] | xnr mcp [--layers l0,l1,l2] [--allow-write] [--out FOLDER] [--call-seconds N] [--memory 1-12] [--path FOLDERS] [--before LINE]... --drive FOLDER|IMAGE [--writable] NAME [ARGUMENTS] | xnr describe --config FILE | xnr invoke --config FILE [--request FILE] | xnr boot --ipl PATH --disk PATH --cgrom PATH [--m1] [--dump-ram PATH] [--dump-tvram PATH] | xnr diff LEFT RIGHT | xnr scenario --ipl PATH --disk PATH --cgrom PATH --script PATH --out DIR [--picture] [--m1] | xnr scenario --m3 --script PATH --out DIR [--picture] [--memory 1-12] [--path FOLDERS] [--before LINE]... [--device 'PATH ARGUMENTS']... [--trace FILE] --drive FOLDER|IMAGE [--writable] NAME [ARGS]"
            );
            ExitCode::from(2)
        }
    }
}

fn boot_command(mut args: impl Iterator<Item = String>) -> ExitCode {
    let mut ipl = None;
    let mut disk = None;
    let mut cgrom = None;
    let mut limit = M0_STEP_LIMIT;
    let mut dump_ram = None;
    let mut dump_tvram = None;
    let mut m1 = false;
    while let Some(flag) = args.next() {
        if flag == "--m1" {
            m1 = true;
            continue;
        }
        let Some(value) = args.next() else {
            note!(
                "usage: xnr boot --ipl PATH --disk PATH --cgrom PATH [--m1] [--steps N] [--dump-ram PATH] [--dump-tvram PATH]"
            );
            return ExitCode::from(2);
        };
        match flag.as_str() {
            "--ipl" => ipl = Some(value),
            "--disk" => disk = Some(value),
            "--cgrom" => cgrom = Some(value),
            "--steps" => match value.parse::<u64>() {
                Ok(parsed) => limit = parsed,
                Err(_) => {
                    note!("xnr: --steps needs a number");
                    return ExitCode::from(2);
                }
            },
            "--dump-ram" => dump_ram = Some(value),
            "--dump-tvram" => dump_tvram = Some(value),
            other => {
                note!("xnr: unsupported option: {other}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(ipl_path), Some(disk_path), Some(cgrom_path)) = (ipl, disk, cgrom) else {
        note!(
            "usage: xnr boot --ipl PATH --disk PATH --cgrom PATH [--m1] [--steps N] [--dump-ram PATH] [--dump-tvram PATH]"
        );
        return ExitCode::from(2);
    };
    let read = |path: &str| fs::read(path);
    let (Ok(ipl), Ok(disk), Ok(cgrom)) = (read(&ipl_path), read(&disk_path), read(&cgrom_path))
    else {
        note!("xnr: a boot image could not be read");
        return ExitCode::from(1);
    };
    let (stop, iocs_entry) = if m1 {
        match boot_m1(ipl, disk, cgrom, limit) {
            Ok(stop) => (stop.boot, stop.iocs_entry),
            Err(error) => return boot_error(error),
        }
    } else {
        match boot_m0(ipl, disk, cgrom, limit) {
            Ok(stop) => (stop, None),
            Err(error) => return boot_error(error),
        }
    };
    if stop.prompt && stop.fault.is_none() {
        if let Some(code) = write_dumps(&stop, dump_ram.as_deref(), dump_tvram.as_deref()) {
            return code;
        }
        let entry = match iocs_entry {
            Some(address) => format!(" iocs {address:08X}"),
            None if m1 => " iocs none".to_string(),
            None => String::new(),
        };
        note!(
            "steps {} pc {:08X} sr {:04X} a7 {:08X}{entry}",
            stop.steps,
            stop.pc,
            stop.sr,
            stop.a7
        );
        say!("A>");
        ExitCode::SUCCESS
    } else {
        note!(
            "xnr: prompt not reached steps {} pc {:08X} fault {}",
            stop.steps,
            stop.pc,
            stop.fault
                .map(|addr| format!("{addr:06X}"))
                .unwrap_or_else(|| "none".to_string())
        );
        ExitCode::from(1)
    }
}

fn boot_error(error: M0Error) -> ExitCode {
    match error {
        M0Error::Ipl => note!("xnr: the IPL image was rejected"),
        M0Error::Cgrom => note!("xnr: the CGROM image was rejected"),
    }
    ExitCode::from(1)
}

fn write_dumps(
    stop: &xnr_kernel::M0Stop,
    ram: Option<&str>,
    tvram: Option<&str>,
) -> Option<ExitCode> {
    if let Some(path) = ram {
        if fs::write(path, &stop.ram).is_err() {
            note!("xnr: the RAM dump could not be written");
            return Some(ExitCode::from(1));
        }
    }
    if let Some(path) = tvram {
        if fs::write(path, &stop.tvram).is_err() {
            note!("xnr: the text VRAM dump could not be written");
            return Some(ExitCode::from(1));
        }
    }
    None
}

fn run_command(mut args: impl Iterator<Item = String>) -> ExitCode {
    let first = args.next();
    if first.as_deref() == Some("--mode") {
        return match args.next().as_deref() {
            Some("app-only") => shell::app_command(args),
            _ => {
                note!("xnr: --mode takes app-only");
                ExitCode::from(2)
            }
        };
    }
    let Some(file) = first else {
        note!("usage: xnr run FILE [--memory 1-12] [--cpu MODEL] [--ext sylvia,olivia,mercury] [--cgrom PATH | --font compat|minimal] [--drive FOLDER|IMAGE [--writable]] [--trace FILE [--trace-id NAME] [--trace-limit MEGABYTES] [--trace-time]]");
        return ExitCode::from(2);
    };
    let mut cgrom = None;
    let mut font = None;
    let mut drive = None;
    let mut memory = GuestMemory::default();
    let mut hardware = xnr_kernel::Hardware::default();
    let mut steps: u64 = 2_000_000;
    let mut writable = false;
    let mut trace = trace::Wanted::default();
    while let Some(flag) = args.next() {
        if flag == "--writable" {
            writable = true;
            continue;
        }
        if flag == "--no-bus-wait" {
            hardware.no_bus_waits = true;
            continue;
        }
        if trace.takes(&flag) {
            continue;
        }
        let value = args.next();
        if flag.starts_with("--trace") {
            let taken = match &value {
                Some(value) => trace.takes_with(&flag, value),
                None => Err(format!("{flag} needs a value")),
            };
            match taken {
                Ok(true) => continue,
                Ok(false) => {}
                Err(message) => return shell::refuse(&message),
            }
        }
        match (flag.as_str(), value) {
            ("--drive", Some(path)) => drive = Some(path),
            ("--memory", Some(number)) => match shell::megabytes(&number) {
                Ok(size) => memory = size,
                Err(message) => return shell::refuse(&message),
            },
            ("--cpu", Some(name)) => match shell::cpu_model(&name) {
                Ok(model) => hardware.cpu = model,
                Err(message) => return shell::refuse(&message),
            },
            ("--local-mem", Some(number)) => match shell::local_mib(&number) {
                Ok(mib) => hardware.local_mib = mib,
                Err(message) => return shell::refuse(&message),
            },
            ("--ext", Some(names)) => {
                if let Err(message) = shell::extensions(&names, &mut hardware) {
                    return shell::refuse(&message);
                }
            }
            ("--steps", Some(number)) => match number.parse::<u64>().ok().filter(|n| *n > 0) {
                Some(limit) => steps = limit,
                None => return shell::refuse("--steps takes a positive integer"),
            },
            ("--cgrom", Some(path)) => cgrom = Some(path),
            ("--font", Some(name)) if name == "compat" => font = Some(FontSource::Compatible),
            ("--font", Some(name)) if name == "minimal" => font = Some(FontSource::Minimal),
            (
                "--cgrom" | "--font" | "--drive" | "--memory" | "--cpu" | "--local-mem" | "--ext"
                | "--steps",
                _,
            ) => {
                note!("usage: xnr run FILE [--memory 1-12] [--cpu MODEL] [--ext sylvia,olivia,mercury] [--steps N] [--cgrom PATH | --font compat|minimal] [--drive FOLDER|IMAGE [--writable]] [--trace FILE [--trace-id NAME] [--trace-limit MEGABYTES] [--trace-time]]");
                return ExitCode::from(2);
            }
            _ => {
                note!("xnr: unsupported option: {flag}");
                return ExitCode::from(2);
            }
        }
    }
    if cgrom.is_some() && font.is_some() {
        note!("xnr: --cgrom and --font name two fonts");
        return ExitCode::from(2);
    }
    if writable && drive.is_none() {
        note!("xnr: --writable needs --drive");
        return ExitCode::from(2);
    }
    let request_id = Path::new(&file)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("run");
    let bytes = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(_) => {
            emit(&result::document(
                request_id,
                "host_error",
                None,
                &[],
                None,
                0,
                &[("host_error", "the program file could not be read")],
            ));
            return ExitCode::from(1);
        }
    };
    let font = match cgrom.as_deref() {
        None => font.unwrap_or_default(),
        Some(path) => match load_user_cgrom(Path::new(path)) {
            Ok(image) => FontSource::User(image),
            Err(_) => {
                emit(&result::document(
                    request_id,
                    "host_error",
                    None,
                    &[],
                    None,
                    0,
                    &[("host_error", "the CGROM image could not be read")],
                ));
                return ExitCode::from(1);
            }
        },
    };
    note!("{}", font_log_line(&font, &font_window(font.clone())));
    // Drive A is a folder or a disk image, read-only unless the run says otherwise (FS-002).
    let drives = drive.map_or(Ok(Vec::new()), |path| shell::open_drives(&path, writable));
    let drives = match drives {
        Ok(drives) => drives.into_iter().take(DRIVES).map(Some).collect(),
        Err(message) => {
            emit(&result::document(
                request_id,
                "host_error",
                None,
                &[],
                None,
                0,
                &[("host_error", message)],
            ));
            return ExitCode::from(1);
        }
    };
    let kind = match Path::new(&file).extension().and_then(|e| e.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("r") => Kind::R,
        Some(ext) if ext.eq_ignore_ascii_case("z") => Kind::Z,
        _ => Kind::X,
    };
    let trace = match trace.open() {
        Ok(trace) => trace,
        Err(message) => return shell::refuse(&message),
    };
    trace.program(request_id);
    let ran = run_program_on(
        &bytes,
        kind,
        font,
        &[],
        drives,
        trace.watcher(),
        (memory, hardware),
        steps,
    );
    match &ran {
        Ok(output) => trace.exited(output.exit_code),
        Err(error) => trace.stopped(error),
    }
    match ran {
        Ok(output) => {
            for missing in &output.missing_font {
                note!(
                    "font missing code={:04X} height={}",
                    missing.code,
                    missing.height
                );
            }
            let cells = cells_from_stdout(&output.tvram, &output.stdout);
            emit(&result::document(
                request_id,
                "exited",
                Some(output.exit_code),
                &output.stdout,
                Some(&cells),
                output.steps,
                &[],
            ));
        }
        Err(error) => {
            let (status, code, message) = describe(&error);
            emit(&result::document(
                request_id,
                status,
                None,
                &[],
                None,
                0,
                &[(code, &message)],
            ));
        }
    }
    trace.finish(ExitCode::SUCCESS)
}

fn describe(error: &RunError) -> (&'static str, &'static str, String) {
    match error {
        RunError::Unsupported { pc, detail, opcode } => (
            "unsupported",
            "unsupported",
            format!(
                "pc={pc:08X} d0={detail:08X}{}",
                match opcode {
                    0 => String::new(),
                    0x4E4F => format!(" IOCS ${:02X}", detail & 0xFF),
                    0xFF00.. => format!(" DOS ${opcode:04X}"),
                    _ => format!(" FLOAT ${opcode:04X}"),
                }
            ),
        ),
        RunError::Fault { pc, kind } => (
            "guest_fault",
            "guest_fault",
            format!("pc={pc:08X} {}", fault_kind(*kind)),
        ),
        RunError::Broken { pc, reason } => (
            "guest_fault",
            "guest_fault",
            format!("pc={pc:08X} {reason}"),
        ),
        RunError::Budget => (
            "resource_limit",
            "resource_limit",
            "the step budget was exhausted".to_string(),
        ),
        RunError::Output => (
            "resource_limit",
            "resource_limit",
            "the program wrote too much".to_string(),
        ),
        RunError::Cycles => (
            "resource_limit",
            "resource_limit",
            "the program ran for more than its cycles".to_string(),
        ),
        RunError::Files => (
            "resource_limit",
            "resource_limit",
            "the program wrote more to files, or made more, than it may".to_string(),
        ),
        RunError::Late => (
            "timeout",
            "timeout",
            "the time of the run is over".to_string(),
        ),
        RunError::Cancelled => (
            "cancelled",
            "cancelled",
            "the run was cancelled".to_string(),
        ),
        // The status the schema has for a run that cannot go on.
        RunError::NoInput => (
            "resource_limit",
            "resource_limit",
            "the program waits for input, or for the end of a picture or a transfer, and it does not come"
                .to_string(),
        ),
        RunError::Boot(_) | RunError::Load(_) | RunError::Entry(_) => (
            "host_error",
            "host_error",
            "the program did not start".to_string(),
        ),
    }
}

fn fault_kind(kind: FaultKind) -> String {
    match kind {
        FaultKind::Vector(vector) => format!("vector={vector}"),
        FaultKind::Trap(number) => format!("trap={number}"),
        FaultKind::Aline(opcode) => format!("aline={opcode:04X}"),
        FaultKind::Illegal(opcode) => format!("illegal={opcode:04X}"),
        FaultKind::Fline(opcode) => format!("fline={opcode:04X}"),
        FaultKind::Breakpoint(number) => format!("breakpoint={number}"),
        FaultKind::Stop => "stop".to_string(),
    }
}

fn diff_command(mut args: impl Iterator<Item = String>) -> ExitCode {
    let (Some(left), Some(right)) = (args.next(), args.next()) else {
        note!("usage: xnr diff LEFT RIGHT");
        return ExitCode::from(2);
    };
    if args.next().is_some() {
        note!("usage: xnr diff LEFT RIGHT");
        return ExitCode::from(2);
    }
    let left = match load_observation(&left) {
        Ok(value) => value,
        Err(message) => {
            note!("xnr: {message}");
            return ExitCode::from(2);
        }
    };
    let right = match load_observation(&right) {
        Ok(value) => value,
        Err(message) => {
            note!("xnr: {message}");
            return ExitCode::from(2);
        }
    };
    let found = compare(&left, &right);
    say!("stdout {}", mark(found.stdout_equal));
    say!("exit {}", mark(found.exit_equal));
    match &found.cells {
        Cells::Equal => say!("cells equal"),
        Cells::Differ => say!("cells differ"),
        Cells::Uncaptured { reason } => say!("cells uncaptured: {reason}"),
    }
    if found.same() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn mark(equal: bool) -> &'static str {
    if equal {
        "equal"
    } else {
        "differ"
    }
}

fn load_observation(path: &str) -> Result<Observation, String> {
    let text = fs::read_to_string(path).map_err(|_| format!("could not read {path}"))?;
    let value: Value = serde_json::from_str(&text).map_err(|_| format!("{path} is not json"))?;
    result::observation(&value).map_err(|message| format!("{path}: {message}"))
}

/// Write to standard output, or end the process when nobody reads it.
fn write_out(text: &str) {
    write_out_with(text, &[]);
}

/// The same with bytes after it.
fn write_out_with(text: &str, body: &[u8]) {
    let mut out = std::io::stdout().lock();
    let written = out
        .write_all(text.as_bytes())
        .and_then(|()| out.write_all(body))
        .and_then(|()| out.flush());
    if written.is_err() {
        std::process::exit(1);
    }
}

/// Write the one document of a command.
fn emit(value: &Value) {
    say!("{value}");
}

/// Run a script of input on M0 or M1 and write each snapshot's regions as
/// `NAME-REGION.bin` in the output folder.
fn scenario_command(args: impl Iterator<Item = String>) -> ExitCode {
    const USAGE: &str =
        "usage: xnr scenario --ipl PATH --disk PATH --cgrom PATH --script PATH --out DIR [--picture] [--m1] | xnr scenario --m3 --script PATH --out DIR [--picture] [--memory 1-12] [--path FOLDERS] [--before LINE]... [--device 'PATH ARGUMENTS']... [--memory 1-12] [--time-policy accelerated|fidelity] --drive FOLDER|IMAGE [--writable] [--cgrom PATH | --font compat|minimal] NAME [ARGUMENTS]";
    let mut args = args.peekable();
    if args.next_if(|flag| flag == "--m3").is_some() {
        return shell::scenario_m3_command(args, USAGE);
    }
    let (mut ipl, mut disk, mut cgrom, mut script, mut out) = (None, None, None, None, None);
    let (mut m1, mut pictures) = (false, false);
    while let Some(flag) = args.next() {
        if flag == "--m1" {
            m1 = true;
            continue;
        }
        if flag == "--picture" {
            pictures = true;
            continue;
        }
        let slot = match flag.as_str() {
            "--ipl" => &mut ipl,
            "--disk" => &mut disk,
            "--cgrom" => &mut cgrom,
            "--script" => &mut script,
            "--out" => &mut out,
            _ => {
                note!("{USAGE}");
                return ExitCode::from(2);
            }
        };
        *slot = args.next();
    }
    let (Some(ipl), Some(disk), Some(cgrom), Some(script), Some(out)) =
        (ipl, disk, cgrom, script, out)
    else {
        note!("{USAGE}");
        return ExitCode::from(2);
    };
    let read = |path: &str| fs::read(path);
    let (Ok(ipl), Ok(disk), Ok(cgrom), Ok(script)) = (
        read(&ipl),
        read(&disk),
        read(&cgrom),
        fs::read_to_string(&script),
    ) else {
        note!("xnr: an input file could not be read");
        return ExitCode::from(1);
    };
    match run_scenario((ipl, disk, cgrom), m1, &script, pictures) {
        Ok(snapshots) => save_snapshots(snapshots, Path::new(&out)),
        Err(error) => {
            note!("xnr: the scenario stopped: {error:?}");
            ExitCode::from(1)
        }
    }
}

fn save_snapshots(snapshots: Snapshots, out: &Path) -> ExitCode {
    for Snapshot {
        name,
        parts,
        picture,
    } in snapshots
    {
        for ((region, _, _), bytes) in REGIONS.iter().zip(parts) {
            let path = out.join(format!("{name}-{region}.bin"));
            if fs::write(&path, bytes).is_err() {
                note!("xnr: {} could not be written", path.display());
                return ExitCode::from(1);
            }
        }
        if let Some(picture) = picture {
            let path = out.join(format!("{name}-picture.bmp"));
            if fs::write(&path, bitmap(&picture)).is_err() {
                note!("xnr: {} could not be written", path.display());
                return ExitCode::from(1);
            }
        }
    }
    ExitCode::SUCCESS
}

/// A Windows bitmap of 16 bits a dot, red five, green six and blue five.
fn bitmap(picture: &Picture) -> Vec<u8> {
    const HEAD: u32 = 14 + 40 + 12;
    let row = (picture.width * 2).next_multiple_of(4);
    let size = (row * picture.height) as u32;
    let mut file = b"BM".to_vec();
    let mut put = |value: u32| file.extend(value.to_le_bytes());
    put(HEAD + size);
    put(0);
    put(HEAD);
    put(40);
    put(picture.width as u32);
    // Below zero: the top line comes first.
    put((picture.height as u32).wrapping_neg());
    put(16 << 16 | 1);
    // The three masks at the end say where the parts are.
    for value in [3, size, 0, 0, 0, 0, 0xF800, 0x07E0, 0x001F] {
        put(value);
    }
    for line in picture.pixels.chunks_exact(picture.width) {
        file.extend(line.iter().flat_map(|dot| dot.to_le_bytes()));
        file.extend(&[0; 2][..row - picture.width * 2]);
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitmap_has_its_lines_from_the_top_and_full_words() {
        let file = bitmap(&Picture {
            width: 3,
            height: 2,
            pixels: vec![1, 2, 3, 4, 5, 0x1234],
        });
        assert_eq!(file.len(), 66 + 2 * 8);
        assert_eq!(file[2], 82);
        assert_eq!(file[22..26], (-2i32).to_le_bytes());
        assert_eq!(file[66..74], [1, 0, 2, 0, 3, 0, 0, 0]);
        assert_eq!(file[74..], [4, 0, 5, 0, 0x34, 0x12, 0, 0]);
    }

    #[test]
    fn boot_without_images_is_rejected() {
        assert_eq!(boot_command(std::iter::empty()), ExitCode::from(2));
        assert_eq!(
            boot_command(std::iter::once("--m1".to_string())),
            ExitCode::from(2)
        );
    }
}
