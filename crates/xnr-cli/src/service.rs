//! `xnr describe` and `xnr invoke`: the contract for other programs (spec
//! 11.4, `spec/service`).
//!
//! Whoever starts XNR names a configuration, and is trusted. The request comes
//! from someone who is not: it names programs and folders by the identifiers
//! of the configuration, and may only ask for less than that allows. No path
//! of the host goes into a result.

use std::cell::Cell;
use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::BuildHasher;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use xnr_iocs::FontSource;
use xnr_kernel::{
    guest_text, Control, DiskImage, Drive, GuestMemory, HostFolder, Kept, Limits, Reply, RunError,
    Session, StartError, Usage, DRIVERS_MAX, DRIVES, ENVIRONMENT_ROOM, LINE_MAX,
};

use crate::shell::reason;
use crate::{describe as describe_error, emit, result};

const MODE: &str = "app-only";
const PROFILE: &str = "xvi-human302";
const TIME_POLICY: &str = "deterministic-test";
const SCHEMA_VERSION: u64 = 1;
/// The file a request's input is in, in a folder that is no drive.
const INPUT_NAME: &str = "STDIN";
/// Room for a cancel after the request.
const CANCEL_BYTES: u64 = 64 << 10;
/// The most values and names a request may have. Each takes far more memory than
/// its text, so that the bytes alone are no limit on memory.
const REQUEST_PARTS: u64 = 10_000;

/// The limits a request may lower: the name and what a configuration that
/// says nothing has.
const LIMITS: [(&str, u64); 6] = [
    ("wall_ms", 60_000),
    ("guest_cycles", 100_000_000_000),
    ("output_bytes", 4 << 20),
    ("written_bytes", 64 << 20),
    ("created_files", 1_000),
    ("artifact_bytes", 16 << 20),
];
const REQUEST_BYTES: u64 = 16 << 20;

// ---- Reading closed objects ----

/// Why a request is refused: a code, and words for a person.
type Refusal = (&'static str, String);

fn malformed(what: impl Into<String>) -> Refusal {
    ("malformed", what.into())
}

fn unrepresentable(what: &str) -> Refusal {
    ("unrepresentable", what.to_string())
}

/// An object with no other keys than these.
fn closed<'a>(
    value: &'a Value,
    what: &str,
    keys: &[&str],
) -> Result<&'a Map<String, Value>, Refusal> {
    let object = value
        .as_object()
        .ok_or_else(|| malformed(format!("{what} is no object")))?;
    if object.keys().all(|key| keys.contains(&key.as_str())) {
        Ok(object)
    } else {
        let words = format!("{what} has a field that is not known");
        Err(("unknown_field", words))
    }
}

fn text<'a>(object: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a str, Refusal> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| malformed(format!("{what} needs the text {key}")))
}

fn is_identifier(text: &str) -> bool {
    let fits = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
    (1..=128).contains(&text.len()) && text.bytes().all(fits)
}

fn drive_number(letter: &str) -> Result<usize, Refusal> {
    let number = match letter.as_bytes() {
        [letter @ b'A'..=b'Z'] => usize::from(letter - b'A'),
        _ => DRIVES,
    };
    if number < DRIVES {
        Ok(number)
    } else {
        Err(malformed("a drive is a letter from A to D"))
    }
}

fn letter(drive: usize) -> char {
    char::from(b'A' + drive as u8)
}

/// Text with no control characters, in the guest's bytes.
fn printable(text: &str) -> Option<Vec<u8>> {
    let plain = text.chars().all(|char| !char.is_control());
    plain.then(|| guest_text(text)).flatten()
}

/// Variables, each as `NAME=value` in the guest's bytes.
fn variables(value: Option<&Value>) -> Result<Vec<(String, Vec<u8>)>, Refusal> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let object = value
        .as_object()
        .ok_or_else(|| malformed("env is no object"))?;
    let mut found = Vec::new();
    for (name, value) in object {
        let fits = |byte: u8| byte.is_ascii_graphic() && byte != b'=';
        if name.is_empty() || !name.bytes().all(fits) {
            return Err(unrepresentable("a variable has a name it cannot have"));
        }
        let value = value
            .as_str()
            .ok_or_else(|| malformed("a variable is no text"))?;
        let bytes = printable(value)
            .ok_or_else(|| unrepresentable("a variable has a character the guest has not"))?;
        found.push((name.clone(), [name.as_bytes(), b"=", &bytes].concat()));
    }
    Ok(found)
}

/// Replace some limits by those of an object, each found by its name.
fn whole_numbers(
    object: &Map<String, Value>,
    mut set: impl FnMut(&str, u64) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    for (name, value) in object {
        let value = value.as_u64().filter(|value| *value > 0);
        let value = value.ok_or_else(|| malformed("a limit is no whole number above 0"))?;
        set(name, value)?;
    }
    Ok(())
}

fn version(object: &Map<String, Value>) -> Result<(), Refusal> {
    if object.get("schema_version").and_then(Value::as_u64) == Some(SCHEMA_VERSION) {
        Ok(())
    } else {
        Err(malformed("schema_version is 1"))
    }
}

// ---- The configuration ----

enum Place {
    /// A folder or a disk image of the host.
    Kept {
        image: bool,
        path: PathBuf,
        writable: bool,
    },
    /// A new folder for each run, whose files are its artifacts.
    Work,
}

struct Application {
    drive: usize,
    mount: String,
    program: String,
    variables: Vec<(String, Vec<u8>)>,
    /// The device drivers loaded before it, as `DEVICE =` has them.
    devices: Vec<String>,
    /// The mounts a request for it may name.
    allowed: Vec<String>,
}

struct Config {
    work_root: PathBuf,
    font: FontSource,
    memory: GuestMemory,
    applications: Vec<(String, Application)>,
    mounts: Vec<(String, Place)>,
    limits: [u64; LIMITS.len()],
    request_bytes: u64,
}

fn find<'a, T>(list: &'a [(String, T)], id: &str) -> Option<&'a T> {
    let found = list.iter().find(|(known, _)| known == id);
    found.map(|(_, one)| one)
}

fn read_config(path: &Path) -> Result<Config, String> {
    let bytes = fs::read(path).map_err(|_| "the configuration could not be read".to_string())?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| "the configuration is no JSON".to_string())?;
    let base = path.parent().unwrap_or(Path::new("."));
    config(&value, base).map_err(|(_, message)| format!("the configuration: {message}"))
}

fn config(value: &Value, base: &Path) -> Result<Config, Refusal> {
    let keys = [
        "schema_version",
        "work_root",
        "font",
        "memory_megabytes",
        "applications",
        "mounts",
        "limits",
    ];
    let top = closed(value, "it", &keys)?;
    version(top)?;
    let font = match top.get("font").map(Value::as_str) {
        None | Some(Some("compat")) => FontSource::Compatible,
        Some(Some("minimal")) => FontSource::Minimal,
        Some(_) => return Err(malformed("font is compat or minimal")),
    };
    let memory = match top.get("memory_megabytes") {
        None => GuestMemory::default(),
        Some(number) => {
            let number = number
                .as_u64()
                .and_then(|number| u32::try_from(number).ok());
            let memory = number.and_then(GuestMemory::megabytes);
            memory.ok_or_else(|| malformed("memory_megabytes is from 1 to 12"))?
        }
    };
    let entries = |key: &str| {
        let object = top.get(key).and_then(Value::as_object);
        let object = object.ok_or_else(|| malformed(format!("{key} is no object")))?;
        match object.keys().find(|id| !is_identifier(id)) {
            Some(id) => Err(malformed(format!("{id} is no identifier"))),
            None => Ok(object),
        }
    };
    let mut mounts = Vec::new();
    for (id, value) in entries("mounts")? {
        mounts.push((id.clone(), place(id, value, base)?));
    }
    let mut applications = Vec::new();
    for (id, value) in entries("applications")? {
        applications.push((id.clone(), application(id, value, &mounts)?));
    }
    let mut limits = LIMITS.map(|(_, usual)| usual);
    let mut request_bytes = REQUEST_BYTES;
    if let Some(value) = top.get("limits") {
        let mut keys = LIMITS.map(|(name, _)| name).to_vec();
        keys.push("request_bytes");
        whole_numbers(closed(value, "limits", &keys)?, |name, value| {
            match LIMITS.iter().position(|(known, _)| *known == name) {
                Some(index) => limits[index] = value,
                None => request_bytes = value,
            }
            Ok(())
        })?;
    }
    let work_root = base.join(text(top, "work_root", "it")?);
    if !work_root.is_dir() {
        return Err(malformed("work_root is no folder"));
    }
    Ok(Config {
        work_root,
        font,
        memory,
        applications,
        mounts,
        limits,
        request_bytes,
    })
}

fn place(id: &str, value: &Value, base: &Path) -> Result<Place, Refusal> {
    let mount = closed(value, id, &["kind", "path", "access"])?;
    match text(mount, "kind", id)? {
        "work" if mount.len() == 1 => Ok(Place::Work),
        kind @ ("folder" | "image") => Ok(Place::Kept {
            image: kind == "image",
            path: {
                let path = base.join(text(mount, "path", id)?);
                // Whether another program has it open shows only at a run.
                let there = if kind == "image" {
                    DiskImage::is_one(&path)
                } else {
                    path.is_dir()
                };
                if !there {
                    return Err(malformed(format!("{id}: there is no such {kind}")));
                }
                path
            },
            writable: match text(mount, "access", id)? {
                "ro" => false,
                "rw" => true,
                _ => return Err(malformed(format!("{id}: access is ro or rw"))),
            },
        }),
        _ => Err(malformed(format!(
            "{id}: kind is folder or image, or work with nothing else"
        ))),
    }
}

fn application(
    id: &str,
    value: &Value,
    mounts: &[(String, Place)],
) -> Result<Application, Refusal> {
    let one = closed(
        value,
        id,
        &["drive", "mount", "program", "env", "mounts", "devices"],
    )?;
    let mount = text(one, "mount", id)?.to_string();
    if !matches!(find(mounts, &mount), Some(Place::Kept { .. })) {
        return Err(malformed(format!(
            "{id}: its mount is no folder and no image"
        )));
    }
    let program = text(one, "program", id)?.to_string();
    let fits = printable(&program).is_some() && !program.contains([' ', ':', '"', '\'']);
    if program.is_empty() || !fits {
        return Err(malformed(format!(
            "{id}: the program is a path on its drive, with no space"
        )));
    }
    let texts = |key| match one.get(key) {
        None => Some(Vec::new()),
        Some(Value::Array(ids)) => ids
            .iter()
            .map(|id| Some(id.as_str()?.to_string()))
            .collect::<Option<Vec<String>>>(),
        Some(_) => None,
    };
    let devices = texts("devices").filter(|lines| {
        let fits = |line: &String| guest_text(line).is_some() && !line.trim().is_empty();
        lines.len() <= DRIVERS_MAX && lines.iter().all(fits)
    });
    let devices = devices.ok_or_else(|| {
        malformed(format!(
            "{id}: devices is a list of at most {DRIVERS_MAX} drivers, each a path on a drive and its arguments"
        ))
    })?;
    let ids = texts("mounts");
    let allowed: Vec<String> =
        ids.ok_or_else(|| malformed(format!("{id}: mounts is a list of mounts")))?;
    if let Some(missing) = allowed.iter().find(|id| find(mounts, id).is_none()) {
        return Err(malformed(format!("{id}: there is no mount {missing}")));
    }
    Ok(Application {
        drive: drive_number(text(one, "drive", id)?)?,
        mount,
        program,
        variables: variables(one.get("env"))?,
        devices,
        allowed,
    })
}

// ---- describe ----

fn description(config: &Config) -> Value {
    let application = |(id, one): &(String, Application)| {
        let names: Vec<&String> = one.variables.iter().map(|(name, _)| name).collect();
        json!({
            "id": id,
            "drive": letter(one.drive).to_string(),
            "mounts": one.allowed,
            "fixed_env": names,
        })
    };
    let mount = |(id, place): &(String, Place)| {
        let is_work = matches!(place, Place::Work);
        let writable = !matches!(
            place,
            Place::Kept {
                writable: false,
                ..
            }
        );
        json!({
            "id": id,
            "access": if writable { "rw" } else { "ro" },
            "persistent": !is_work,
            "artifacts": is_work,
        })
    };
    let mut limits = Map::new();
    for ((name, _), value) in LIMITS.iter().zip(config.limits) {
        limits.insert(name.to_string(), json!(value));
    }
    limits.insert("request_bytes".to_string(), json!(config.request_bytes));
    let numbers = |calls: Vec<u32>| -> Vec<String> {
        let text = |number| format!("{number:02X}");
        calls.into_iter().map(text).collect()
    };
    json!({
        "schema_version": SCHEMA_VERSION,
        "runtime": {"name": "xnr", "version": env!("CARGO_PKG_VERSION")},
        "operations": ["describe", "invoke", "cancel"],
        "modes": [MODE],
        "profiles": [PROFILE],
        "time_policies": [TIME_POLICY],
        "encodings": {
            "guest": "shift_jis",
            "args": "joined-by-one-space",
            "streams": "base64",
        },
        "output": {
            "stderr": "merged-into-stdout",
            "artifacts": "files-of-work-mounts",
            "observation": [],
        },
        "guest_memory_bytes": config.memory.bytes(),
        "limits": limits,
        "request_parts": REQUEST_PARTS,
        "line_bytes": LINE_MAX,
        "env_bytes": ENVIRONMENT_ROOM,
        "calls": {
            "dos": numbers(xnr_kernel::dos_calls()),
            "iocs": numbers(xnr_kernel::iocs_calls()),
            "fe": numbers(xnr_kernel::fe_calls()),
        },
        "not_offered": [
            "modes with a ROM",
            "keys and mouse events",
            "sound",
            "network",
            "host commands",
        ],
        "applications": config.applications.iter().map(application).collect::<Vec<_>>(),
        "mounts": config.mounts.iter().map(mount).collect::<Vec<_>>(),
    })
}

// ---- The request ----

struct Request {
    id: String,
    /// The mount of each drive, and whether it may be written.
    drives: Vec<Option<(String, bool)>>,
    /// The drive the program stands on.
    stands: usize,
    line: String,
    variables: Vec<Vec<u8>>,
    devices: Vec<String>,
    input: Option<Vec<u8>>,
    limits: [u64; LIMITS.len()],
}

/// The identifier of a request, as far as it has one.
fn request_id(value: &Value) -> Option<&str> {
    let id = value.get("request_id").and_then(Value::as_str);
    id.filter(|id| is_identifier(id))
}

fn list<'a>(top: &'a Map<String, Value>, key: &str) -> Result<&'a [Value], Refusal> {
    match top.get(key) {
        None => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(malformed(format!("{key} is no list"))),
    }
}

fn request(value: &Value, config: &Config) -> Result<Request, Refusal> {
    const WHAT: &str = "the request";
    let keys = [
        "schema_version",
        "request_id",
        "application",
        "mode",
        "profile",
        "args",
        "env",
        "stdin_base64",
        "mounts",
        "limits",
        "time_policy",
    ];
    let top = closed(value, WHAT, &keys)?;
    version(top)?;
    let id = request_id(value).ok_or_else(|| {
        malformed("request_id is 1 to 128 letters, digits, dots, hyphens or underscores")
    })?;
    for (key, offered) in [
        ("mode", MODE),
        ("profile", PROFILE),
        ("time_policy", TIME_POLICY),
    ] {
        if text(top, key, WHAT)? != offered {
            return Err(("unsupported", format!("this {key} is not offered")));
        }
    }
    let unknown = |what: &str| ("unknown_reference", what.to_string());
    let one = find(&config.applications, text(top, "application", WHAT)?)
        .ok_or_else(|| unknown("there is no such application"))?;
    let drives = request_drives(list(top, "mounts")?, one, config)?;
    // The first drive of the request is where the program stands; without one,
    // it is the program's own.
    let given = |(index, drive): (usize, &Option<_>)| drive.is_some() && index != one.drive;
    let stands = drives.iter().enumerate().position(given);
    let line = command_line(one, list(top, "args")?)?;

    let asked = variables(top.get("env"))?;
    let is_fixed = |name: &String| one.variables.iter().any(|(fixed, _)| fixed == name);
    if asked.iter().any(|(name, _)| is_fixed(name)) {
        let words = "a variable is fixed for this application".to_string();
        return Err(("not_permitted", words));
    }
    let all = one.variables.iter().chain(&asked);
    let variables: Vec<Vec<u8>> = all.map(|(_, text)| text.clone()).collect();
    let size: usize = variables.iter().map(|text| text.len() + 1).sum();
    if size > ENVIRONMENT_ROOM {
        return Err(unrepresentable(
            "the environment is too large for the guest",
        ));
    }

    let input = match top.get("stdin_base64") {
        None => None,
        Some(Value::String(text)) => {
            let bytes = result::decode(text);
            Some(bytes.map_err(|_| malformed("stdin_base64 is not base64"))?)
        }
        Some(_) => return Err(malformed("stdin_base64 is no text")),
    };
    let mut limits = config.limits;
    if let Some(value) = top.get("limits") {
        let keys = LIMITS.map(|(name, _)| name);
        whole_numbers(closed(value, "limits", &keys)?, |name, value| {
            let index = keys.iter().position(|known| *known == name);
            let limit = &mut limits[index.unwrap_or_default()];
            if value > *limit {
                let words = format!("{name} is above what this host allows");
                return Err(("not_permitted", words));
            }
            *limit = value;
            Ok(())
        })?;
    }
    Ok(Request {
        id: id.to_string(),
        drives,
        devices: one.devices.clone(),
        stands: stands.unwrap_or(one.drive),
        line,
        variables,
        input,
        limits,
    })
}

fn request_drives(
    mounts: &[Value],
    one: &Application,
    config: &Config,
) -> Result<Vec<Option<(String, bool)>>, Refusal> {
    const WHAT: &str = "a mount";
    let mut drives: Vec<Option<(String, bool)>> = (0..DRIVES).map(|_| None).collect();
    drives[one.drive] = Some((one.mount.clone(), false));
    for mount in mounts {
        let mount = closed(mount, WHAT, &["drive", "ref", "access"])?;
        let drive = drive_number(text(mount, "drive", WHAT)?)?;
        let writable = match text(mount, "access", WHAT)? {
            "ro" => false,
            "rw" => true,
            _ => return Err(malformed("access is ro or rw")),
        };
        let id = text(mount, "ref", WHAT)?;
        // One that is there but not for this program is no different from one
        // that is not.
        let place = find(&config.mounts, id).filter(|_| one.allowed.iter().any(|one| one == id));
        let Some(place) = place else {
            let words = "there is no such mount for this application".to_string();
            return Err(("unknown_reference", words));
        };
        let read_only = matches!(
            place,
            Place::Kept {
                writable: false,
                ..
            }
        );
        if writable && read_only {
            return Err(("not_permitted", "this mount can only be read".to_string()));
        }
        if drives[drive].is_some() {
            return Err(malformed(
                "a drive is named twice, or is that of the application",
            ));
        }
        drives[drive] = Some((id.to_string(), writable));
    }
    Ok(drives)
}

/// The guest has one line, not a list of arguments. An argument that the line
/// would not keep in one piece is refused.
fn command_line(one: &Application, args: &[Value]) -> Result<String, Refusal> {
    let program = one.program.trim_start_matches('\\');
    let mut line = format!("{}:\\{program}", letter(one.drive));
    for arg in args {
        let arg = arg
            .as_str()
            .ok_or_else(|| malformed("an argument is no text"))?;
        if !is_one_word(arg) {
            return Err(unrepresentable(
                "an argument is empty, or has a space outside quotes",
            ));
        }
        line.push(' ');
        line.push_str(arg);
    }
    let bytes = printable(&line)
        .ok_or_else(|| unrepresentable("an argument has a character the guest has not"))?;
    if bytes.len() > LINE_MAX {
        return Err(unrepresentable(
            "the arguments are longer than a line of the guest",
        ));
    }
    Ok(line)
}

/// No space but between quotes, which are the program's own to read.
fn is_one_word(arg: &str) -> bool {
    let mut quote = None;
    for char in arg.chars() {
        match quote {
            Some(open) if open == char => quote = None,
            Some(_) => {}
            None if char == '"' || char == '\'' => quote = Some(char),
            None if char == ' ' => return false,
            None => {}
        }
    }
    !arg.is_empty() && (quote.is_none() || !arg.contains(' '))
}

// ---- The run ----

/// The folder of one run. It goes with the run, however that ends.
struct WorkFolder(PathBuf);

impl WorkFolder {
    fn new(root: &Path) -> Option<Self> {
        let number = RandomState::new().hash_one(0);
        let name = format!("run-{}-{number:016x}", std::process::id());
        let path = root.join(name);
        fs::create_dir(&path).ok()?;
        Some(Self(path))
    }

    fn folder(&self, name: &str) -> Option<PathBuf> {
        let path = self.0.join(name);
        fs::create_dir(&path).ok()?;
        Some(path)
    }

    fn remove(&self) -> bool {
        fs::remove_dir_all(&self.0).is_ok()
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        self.remove();
    }
}

/// What a run comes to, before it is written as a result.
#[derive(Default)]
struct Outcome {
    status: &'static str,
    exit_code: Option<i32>,
    stdout: Vec<u8>,
    artifacts: Vec<Kept>,
    notes: Vec<(&'static str, String)>,
    usage: Usage,
}

impl Outcome {
    fn failed(status: &'static str, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            notes: vec![(code, message.into())],
            ..Self::default()
        }
    }

    fn broken(message: impl Into<String>) -> Self {
        Self::failed("host_error", "host_error", message)
    }

    /// The run may have ended well, but what it made is not all here, and
    /// nobody must take it for all.
    fn without_files(mut self, status: &'static str, code: &'static str, message: &str) -> Self {
        self.status = status;
        self.exit_code = None;
        self.artifacts.clear();
        self.notes.push((code, message.to_string()));
        self
    }
}

fn run(request: &Request, config: &Config, cancel: &Arc<AtomicBool>, start: Instant) -> Outcome {
    let is_work = |id: &str| matches!(find(&config.mounts, id), Some(Place::Work));
    let has_work = request.drives.iter().flatten().any(|(id, _)| is_work(id));
    if !has_work && request.input.is_none() {
        return run_in(request, config, None, cancel, start);
    }
    let Some(work) = WorkFolder::new(&config.work_root) else {
        return Outcome::broken("there is no place for the files of a run");
    };
    let mut outcome = run_in(request, config, Some(&work), cancel, start);
    if !work.remove() {
        let words = "the files of the run could not all be removed".to_string();
        outcome.notes.push(("cleanup_failed", words));
    }
    // It is gone, or cannot go.
    std::mem::forget(work);
    outcome
}

fn run_in(
    request: &Request,
    config: &Config,
    work: Option<&WorkFolder>,
    cancel: &Arc<AtomicBool>,
    start: Instant,
) -> Outcome {
    let mut drives: Vec<Option<Drive>> = Vec::new();
    drives.resize_with(DRIVES, || None);
    let mut kept = Vec::new();
    for (index, drive) in request.drives.iter().enumerate() {
        let Some((id, writable)) = drive else {
            continue;
        };
        let (image, path) = match find(&config.mounts, id) {
            Some(Place::Kept { image, path, .. }) => (*image, Some(path.clone())),
            _ => {
                let made = work.and_then(|work| work.folder(&letter(index).to_string()));
                kept.extend(made.iter().map(|path| (index, path.clone())));
                (false, made)
            }
        };
        // Each kind is only what it says.
        let opened = path.and_then(|path| {
            if image {
                let disks = DiskImage::open_all(&path, *writable).ok()?;
                Some(disks.into_iter().map(Drive::from).collect())
            } else {
                let folder = HostFolder::new(&path, *writable).ok()?;
                Some(vec![Drive::from(folder)])
            }
        });
        let Some(opened) = opened else {
            return Outcome::broken(format!("the mount {id} cannot be used"));
        };
        // Each part of a hard disk has a letter, as on the machine.
        for (part, opened) in opened.into_iter().enumerate() {
            let taken = |at| matches!(request.drives.get(at), Some(Some(_)));
            match drives.get_mut(index + part) {
                Some(place) if place.is_none() && (part == 0 || !taken(index + part)) => {
                    *place = Some(opened);
                }
                _ => {
                    let words = format!("the disk {id} has more parts than there are free drives");
                    return Outcome::broken(words);
                }
            }
        }
    }
    let [wall_ms, cycles, output, written, created, artifact_bytes] = request.limits;
    let control = Control {
        limits: Limits {
            // Every instruction takes cycles, so that those are the limit.
            steps: u64::MAX,
            cycles,
            output: usize::try_from(output).unwrap_or(usize::MAX),
            written,
            created,
        },
        deadline: start.checked_add(Duration::from_millis(wall_ms)),
        cancel: Some(cancel.clone()),
    };
    let (variables, devices) = (request.variables.clone(), request.devices.clone());
    let font = config.font.clone();
    let mut session = match Session::watched(
        font,
        drives,
        variables,
        devices,
        &control,
        None,
        config.memory,
    ) {
        Ok(session) if session.drivers_gone().is_empty() => session,
        // Their names are the host's own matter.
        Ok(_) => return Outcome::broken("a device driver did not want to stay"),
        Err(StartError::Driver(..)) => return Outcome::broken("a device driver was not loaded"),
        Err(StartError::Run(RunError::Boot(_))) => {
            return Outcome::broken("the machine did not start")
        }
        Err(StartError::Run(error)) => {
            let (status, code, message) = describe_error(&error);
            return Outcome::failed(status, code, message);
        }
    };
    if let Some(bytes) = &request.input {
        let given = work.and_then(|work| work.folder("input")).and_then(|path| {
            fs::write(path.join(INPUT_NAME), bytes).ok()?;
            let folder = HostFolder::new(&path, false).ok()?;
            session.set_input(&folder, INPUT_NAME).ok()
        });
        if given.is_none() {
            return Outcome::broken("the input could not be given to the program");
        }
    }
    let stands = format!("{}:", letter(request.stands));
    if let Reply::Stopped(error) = session.line_with(&stands, &control, &mut |_| {}) {
        let (status, code, message) = describe_error(&error);
        return Outcome::failed(status, code, message);
    }

    let mut stdout = Vec::new();
    let (reply, usage) = session.launch_with(&request.line, &control, &mut |bytes| {
        stdout.extend_from_slice(bytes);
    });
    drop(session);
    let outcome = match reply {
        Reply::Ran { exit_code, .. } => Outcome {
            status: "exited",
            exit_code: Some(exit_code),
            stdout,
            usage,
            ..Outcome::default()
        },
        Reply::Refused(code) => {
            Outcome::broken(format!("the program did not start: {}", reason(code)))
        }
        Reply::Stopped(error) => {
            let (status, code, message) = describe_error(&error);
            Outcome {
                stdout,
                usage,
                ..Outcome::failed(status, code, message)
            }
        }
        Reply::Text(_) | Reply::Leave(_) => unreachable!("launch starts programs only"),
    };
    with_files(outcome, kept, artifact_bytes)
}

/// Add the files of the work folders.
fn with_files(mut outcome: Outcome, kept: Vec<(usize, PathBuf)>, limit: u64) -> Outcome {
    let mut left = limit;
    for (index, path) in kept {
        let folder = HostFolder::new(&path, false).ok();
        let files = match folder.and_then(|folder| folder.collect(left).ok()) {
            Some(Some(files)) => files,
            Some(None) => {
                let words = "the files are more than artifact_bytes; none are given";
                return outcome.without_files("resource_limit", "artifact_limit", words);
            }
            None => {
                let words = "the files of the run could not be read";
                return outcome.without_files("host_error", "host_error", words);
            }
        };
        for file in files {
            left -= file.bytes.len() as u64;
            outcome.artifacts.push(Kept {
                name: format!("{}:\\{}", letter(index), file.name),
                bytes: file.bytes,
            });
        }
    }
    if outcome.status != "exited" && !outcome.artifacts.is_empty() {
        let words = "the files are as the run left them when it was stopped".to_string();
        outcome.notes.push(("partial_artifacts", words));
    }
    outcome
}

fn document(id: &str, outcome: &Outcome, start: Instant) -> Value {
    let note = |(code, text): &'_ (&'static str, String)| (*code, text.clone());
    let notes: Vec<(&str, String)> = outcome.notes.iter().map(note).collect();
    let notes: Vec<(&str, &str)> = notes
        .iter()
        .map(|(code, text)| (*code, text.as_str()))
        .collect();
    let mut value = result::document(
        id,
        outcome.status,
        outcome.exit_code,
        &outcome.stdout,
        None,
        outcome.usage.steps,
        &notes,
    );
    let artifact = |file: &Kept| {
        json!({
            "name": file.name,
            "media_type": "application/octet-stream",
            "body_base64": result::encode(&file.bytes),
        })
    };
    value["artifacts"] = outcome.artifacts.iter().map(artifact).collect();
    let usage = &outcome.usage;
    value["usage"] = json!({
        "guest_steps": usage.steps,
        "guest_cycles": usage.cycles,
        "output_bytes": usage.output,
        "written_bytes": usage.written,
        "created_files": usage.created,
        "wall_ns": u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX),
    });
    value
}

// ---- The commands ----

/// What may still be read, shared with the one who reads.
struct Room {
    bytes: Cell<u64>,
    parts: Cell<u64>,
}

impl Room {
    fn new(bytes: u64) -> Rc<Self> {
        let parts = Cell::new(REQUEST_PARTS);
        let bytes = Cell::new(bytes);
        Rc::new(Self { bytes, parts })
    }

    fn set(&self, bytes: u64) {
        self.bytes.set(bytes);
        self.parts.set(REQUEST_PARTS);
    }
}

/// JSON that ends after so many bytes, and is an error after so many parts.
/// Those are counted before the parser makes anything of them: each value
/// after the first comes behind one of `,`, `:`, `[` and `{` outside a string.
/// The parser stops at the first thing that is no JSON, so that both have the
/// same idea of what a string is.
struct Limited<R> {
    inner: R,
    room: Rc<Room>,
    in_string: bool,
    escaped: bool,
}

impl<R: Read> Limited<R> {
    fn new(inner: R, room: Rc<Room>) -> Self {
        Self {
            inner,
            room,
            in_string: false,
            escaped: false,
        }
    }

    fn parts(&mut self, bytes: &[u8]) -> u64 {
        let mut parts = 0;
        for byte in bytes {
            match byte {
                _ if self.escaped => self.escaped = false,
                b'\\' if self.in_string => self.escaped = true,
                b'"' => self.in_string = !self.in_string,
                b',' | b':' | b'[' | b'{' if !self.in_string => parts += 1,
                _ => {}
            }
        }
        parts
    }
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self.room.bytes.get();
        let room = buffer
            .len()
            .min(usize::try_from(left).unwrap_or(usize::MAX));
        let count = self.inner.read(&mut buffer[..room])?;
        self.room.bytes.set(left - count as u64);
        let parts = self.parts(&buffer[..count]);
        let left = self.room.parts.get();
        if parts > left {
            return Err(io::Error::other("too many parts"));
        }
        self.room.parts.set(left - parts);
        Ok(count)
    }
}

/// Read the request from standard input, when it comes from there, and after
/// it `{"cancel": ID}`. The end of the input cancels nothing.
fn listen(limit: Option<u64>, given: mpsc::Sender<Option<Value>>, cancels: mpsc::Sender<String>) {
    let room = Room::new(limit.unwrap_or(CANCEL_BYTES));
    let input = BufReader::new(Limited::new(io::stdin(), room.clone()));
    let mut values = serde_json::Deserializer::from_reader(input).into_iter::<Value>();
    if limit.is_some() {
        let request = values.next().and_then(Result::ok);
        let ended = request.is_none();
        room.set(CANCEL_BYTES);
        if given.send(request).is_err() || ended {
            return;
        }
    }
    while let Some(Ok(value)) = values.next() {
        let id = value.get("cancel").and_then(Value::as_str);
        if id.is_some_and(|id| cancels.send(id.to_string()).is_err()) {
            return;
        }
    }
}

struct Files {
    config: PathBuf,
    request: Option<PathBuf>,
}

fn files(mut args: impl Iterator<Item = String>, takes_request: bool) -> Result<Files, String> {
    let (mut config, mut request) = (None, None);
    while let Some(flag) = args.next() {
        let place = match flag.as_str() {
            "--config" => &mut config,
            "--request" if takes_request => &mut request,
            _ => return Err(format!("unsupported option: {flag}")),
        };
        let value = args.next().ok_or(format!("{flag} needs a file"))?;
        if place.replace(PathBuf::from(value)).is_some() {
            return Err(format!("{flag} is named twice"));
        }
    }
    Ok(Files {
        config: config.ok_or("--config names the file that says what may be run")?,
        request,
    })
}

/// A request in a file, or `None` when it is no JSON or too long.
fn request_file(path: &Path, limit: u64) -> Option<Value> {
    let file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > limit {
        return None;
    }
    let input = Limited::new(file, Room::new(limit));
    serde_json::from_reader(BufReader::new(input)).ok()
}

fn refuse(message: &str) -> ExitCode {
    note!("xnr: {message}");
    ExitCode::from(2)
}

pub fn describe_command(args: impl Iterator<Item = String>) -> ExitCode {
    match files(args, false).and_then(|files| read_config(&files.config)) {
        Ok(config) => {
            emit(&description(&config));
            ExitCode::SUCCESS
        }
        Err(message) => refuse(&message),
    }
}

/// One request, one result. The exit code is 0 whenever there is a result;
/// what became of the run is in it.
pub fn invoke_command(args: impl Iterator<Item = String>) -> ExitCode {
    let opened = files(args, true).and_then(|files| Ok((read_config(&files.config)?, files)));
    let (config, files) = match opened {
        Ok(opened) => opened,
        Err(message) => return refuse(&message),
    };
    let (given, requests) = mpsc::channel();
    let (cancels, cancelled) = mpsc::channel::<String>();
    let limit = config.request_bytes;
    let from_input = files.request.is_none().then_some(limit);
    std::thread::spawn(move || listen(from_input, given, cancels));
    let value = match &files.request {
        Some(path) => request_file(path, limit),
        None => requests.recv().ok().flatten(),
    };
    let start = Instant::now();
    let value = value
        .ok_or_else(|| malformed("the request is no JSON, is too long, or has too many parts"));
    let request = value
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|value| request(value, &config));
    let request = match request {
        Ok(request) => request,
        Err((code, message)) => {
            let status = match code {
                "unsupported" => code,
                _ => "invalid_request",
            };
            let id = value.as_ref().ok().and_then(request_id);
            let outcome = Outcome::failed(status, code, message);
            emit(&document(id.unwrap_or("unknown"), &outcome, start));
            return ExitCode::SUCCESS;
        }
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let (flag, id) = (cancel.clone(), request.id.clone());
    std::thread::spawn(move || {
        if cancelled.iter().any(|asked| asked == id) {
            flag.store(true, Ordering::Relaxed);
        }
    });
    let outcome = run(&request, &config, &cancel, start);
    emit(&document(&request.id, &outcome, start));
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_stay_in_one_piece() {
        for one in ["A.TXT", "\"cherry pear\"", "'a b'", "/k:\"x y\"z", "\"open"] {
            assert!(is_one_word(one), "{one}");
        }
        for not in ["", "a b", "\"a\" b", " ", "\"a b"] {
            assert!(!is_one_word(not), "{not}");
        }
    }
}
