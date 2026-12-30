//! What persons did on a machine, kept to be done again.
//!
//! `recordings/<name>/` has `record.json` (of which machine it is, and what there is
//! to check), `events.jsonl` (`[frame, event]`, as the machine heard them) and
//! `start.xnr`, the state that it goes on from, or none when it is from the start of
//! a program. Until a person has given it a name it is in `.new-<vm>`, and no client
//! hears of it. `record.json` comes last: without it there is no recording.
//!
//! All that was typed is in there, so clients never get to read the events.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use xnr_platform::{replace_file, VmId, VmSpec};

use crate::software::{is_good_id, same_name};

const FORMAT: u32 = 1;
const RECORD: &str = "record.json";
const EVENTS: &str = "events.jsonl";
pub const START: &str = "start.xnr";
const UNNAMED: &str = ".new-";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    pub format: u32,
    pub made_at_ms: u64,
    pub xnr_version: String,
    /// With its arguments, as it was started.
    pub program: String,
    pub spec: VmSpec,
    /// Whether it goes on from `start.xnr`.
    pub from_state: bool,
    /// What the worker has to say of it, and reads again.
    pub tape: Value,
}

impl Record {
    pub fn new(spec: &VmSpec, program: &str, from_state: bool, now_ms: u64) -> Self {
        Self {
            format: FORMAT,
            made_at_ms: now_ms,
            xnr_version: VERSION.into(),
            program: program.into(),
            spec: spec.clone(),
            from_state,
            tape: Value::Null,
        }
    }

    pub fn frames(&self) -> u64 {
        self.tape["frames"].as_u64().unwrap_or(0)
    }

    pub fn events(&self) -> u64 {
        self.tape["events"].as_u64().unwrap_or(0)
    }

    /// Whether a machine is like the one that it was made on.
    pub fn fits(&self, spec: &VmSpec) -> Result<(), String> {
        let (was, is) = (&self.spec, spec);
        let same = [
            ("profile", was.profile == is.profile),
            ("memory_mb", was.memory_mb == is.memory_mb),
            ("clock_mhz", was.clock_mhz == is.clock_mhz),
            ("writable", was.writable == is.writable),
            ("shared_mounts", was.shared_mounts == is.shared_mounts),
            ("software", was.software == is.software),
        ];
        let others: Vec<&str> = same.iter().filter(|one| !one.1).map(|one| one.0).collect();
        if others.is_empty() {
            return Ok(());
        }
        Err(format!(
            "it was made on a vm with another {}",
            others.join(" and ")
        ))
    }

    fn describe(&self) -> Value {
        json!({
            "made_at_ms": self.made_at_ms,
            "program": self.program,
            "software": self.spec.software.as_ref().map(|one| &one.id),
            "from": if self.from_state { "scene" } else { "program" },
            "frames": self.frames(),
            "events": self.events(),
            "xnr_version": self.xnr_version,
        })
    }
}

pub struct Shelf {
    folder: PathBuf,
}

impl Shelf {
    pub fn new(env_dir: &Path) -> Self {
        Self {
            folder: env_dir.join("recordings"),
        }
    }

    fn unnamed(&self, vm_id: &VmId) -> PathBuf {
        self.folder.join(format!("{UNNAMED}{vm_id}"))
    }

    /// Whether something new can be made on a machine.
    pub fn has_room(&self, vm_id: &VmId) -> Result<(), String> {
        if self.unnamed(vm_id).join(RECORD).exists() {
            return Err(format!(
                "the last recording of vm `{vm_id}` has no name yet; name it or throw it away first"
            ));
        }
        Ok(())
    }

    /// An empty folder for what is made on a machine now.
    pub fn begin(&self, vm_id: &VmId) -> Result<PathBuf, String> {
        self.has_room(vm_id)?;
        let folder = self.unnamed(vm_id);
        // What was not finished is of no use.
        clear(&folder)
            .and_then(|()| fs::create_dir_all(&folder))
            .map_err(|e| format!("make a folder for the recording: {e}"))?;
        Ok(folder)
    }

    pub fn finish(folder: &Path, record: &Record, events: &[u8]) -> Result<(), String> {
        let text = serde_json::to_vec(record).map_err(|e| e.to_string())?;
        fs::write(folder.join(EVENTS), events)
            .and_then(|()| replace_file(&folder.join(RECORD), &text))
            .map_err(|e| format!("write the recording: {e}"))
    }

    pub fn give_up(folder: &Path) {
        let _ = clear(folder);
    }

    fn folders(&self) -> Vec<(String, PathBuf)> {
        let inside = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let mut found: Vec<_> = inside
            .filter_map(|one| Some((one.file_name().into_string().ok()?, one.path())))
            .filter(|(_, folder)| folder.join(RECORD).is_file())
            .collect();
        found.sort();
        found
    }

    /// Those with a name, and why what can not be read is of no use.
    pub fn named(&self) -> Vec<(String, Result<Record, String>)> {
        let all = self.folders().into_iter();
        all.filter(|(name, _)| !name.starts_with('.'))
            .map(|(name, folder)| (name, read(&folder)))
            .collect()
    }

    pub fn describe_unnamed(&self) -> Vec<Value> {
        let all = self.folders().into_iter();
        all.filter_map(|(name, folder)| {
            let mut item = read(&folder).ok()?.describe();
            item["vm_id"] = name.strip_prefix(UNNAMED)?.into();
            Some(item)
        })
        .collect()
    }

    pub fn find(&self, name: &str) -> Result<(PathBuf, Record), String> {
        let mut all = self.folders().into_iter();
        let (_, folder) = all
            .find(|(one, _)| one == name && !one.starts_with('.'))
            .ok_or_else(|| {
                format!("unknown recording `{name}`; recording.list has all there is")
            })?;
        let record = read(&folder).map_err(|why| format!("recording `{name}`: {why}"))?;
        Ok((folder, record))
    }

    /// Gives that of a machine its name.
    pub fn keep(&self, vm_id: &VmId, name: &str) -> Result<Record, String> {
        let folder = self.unnamed(vm_id);
        let record = read(&folder)?;
        let name = name.trim();
        if !is_good_id(name) {
            return Err(format!("`{name}` can not be the name of a recording"));
        }
        let inside = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let mut names = inside.filter_map(|one| one.file_name().into_string().ok());
        if names.any(|one| same_name(&one, name)) {
            return Err(format!("there is a recording `{name}` already"));
        }
        fs::rename(&folder, self.folder.join(name)).map_err(|e| format!("name it: {e}"))?;
        Ok(record)
    }

    pub fn discard(&self, vm_id: &VmId) -> Result<(), String> {
        let folder = self.unnamed(vm_id);
        if !folder.join(RECORD).is_file() {
            return Err(format!(
                "there is no recording of vm `{vm_id}` without a name"
            ));
        }
        clear(&folder).map_err(|e| format!("throw the recording away: {e}"))
    }

    pub fn remove(&self, name: &str) -> Result<(), String> {
        let mut all = self.folders().into_iter();
        let (_, folder) = all
            .find(|(one, _)| one == name && !one.starts_with('.'))
            .ok_or_else(|| format!("unknown recording `{name}`"))?;
        clear(&folder).map_err(|e| format!("remove the recording: {e}"))
    }

    /// For a person only.
    pub fn events(&self, name: &str) -> Result<String, String> {
        let (folder, _) = self.find(name)?;
        fs::read_to_string(folder.join(EVENTS)).map_err(|e| format!("read the recording: {e}"))
    }
}

/// How a client sees one: `vms` are those that can do it again.
pub fn describe(name: &str, record: &Result<Record, String>, vms: &[VmSpec]) -> Value {
    let mut item = match record {
        Ok(record) => {
            let mut item = record.describe();
            let fit = vms.iter().filter(|spec| record.fits(spec).is_ok());
            item["vms"] = fit.map(|spec| json!(spec.vm_id)).collect();
            item
        }
        Err(why) => json!({"why": why}),
    };
    item["usable"] = record.is_ok().into();
    item["name"] = name.into();
    item
}

/// What the worker needs to do one again.
pub fn for_worker(name: &str, folder: &Path, record: &Record) -> Map<String, Value> {
    let mut ask = Map::new();
    ask.insert("recording".into(), name.into());
    ask.insert("path".into(), record.program.as_str().into());
    ask.insert("folder".into(), json!(folder));
    if record.from_state {
        ask.insert("file".into(), json!(folder.join(START)));
    }
    if record.xnr_version != VERSION {
        ask.insert("recorded_with".into(), record.xnr_version.as_str().into());
    }
    ask
}

fn read(folder: &Path) -> Result<Record, String> {
    let text = fs::read(folder.join(RECORD)).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "there is no recording to name".to_string(),
        _ => format!("host: {e}"),
    })?;
    let record: Record = serde_json::from_slice(&text)
        .map_err(|_| "damaged: this is not a whole recording".to_string())?;
    if record.format != FORMAT {
        return Err("version: the recording is of another version of XNR".into());
    }
    Ok(record)
}

fn clear(folder: &Path) -> std::io::Result<()> {
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    Ok(())
}
