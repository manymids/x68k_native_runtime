//! Read-only environment policy (`env.yaml` / JSON) loaded at `xnr-hub` startup.
//!
//! Supports both JSON (a strict subset of YAML 1.2) and a clean, dependency-free
//! block YAML subset so operators can author human-friendly `env.yaml` files
//! without adding external crates.

use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::id::{Capability, EnvId, VmId};
use crate::SCHEMA_VERSION;

/// Capabilities that a trailing wildcard such as `vm.*` does not grant; an env
/// names them itself. `vm.arcl` reaches every tool of an ARCL server (memory
/// writes included), so an env that grants `vm.*` does not get it by accident.
pub const EXPLICIT_ONLY_CAPABILITIES: &[&str] = &["vm.arcl"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VmProfile {
    #[serde(rename = "x68k-10mhz-base")]
    X68k10MhzBase,
    #[serde(rename = "x68k-play-12mb")]
    X68kPlay12Mb,
    #[serde(rename = "x68k-ext-lab")]
    X68kExtLab,
}

impl VmProfile {
    pub const fn allows_xnrsvc(self) -> bool {
        matches!(self, Self::X68kExtLab)
    }

    pub const fn default_memory_mb(self) -> u32 {
        match self {
            Self::X68k10MhzBase => 2,
            Self::X68kPlay12Mb | Self::X68kExtLab => 12,
        }
    }

    pub const fn default_clock_mhz(self) -> u32 {
        10
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveAccess {
    Ro,
    Rw,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedDriveSpec {
    pub id: EnvId,
    pub relative_path: String,
    pub access: DriveAccess,
}

/// A drive of a machine that was made for some software: a file or folder of its
/// own, by its plain name in the folder `disks` of the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoftwareDrive {
    pub letter: char,
    pub file: String,
    pub access: DriveAccess,
}

/// What a machine was made for, and how that is started. It is all there is to
/// know, so the machine stays as it is when the software is changed or gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoftwareSpec {
    pub id: String,
    /// The command line to start it with `vm.app.run`.
    pub program: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<String>,
    /// `--cpu` and `--ext` of the worker, each followed by its value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machine: Vec<String>,
    pub drives: Vec<SoftwareDrive>,
    /// Whether `disks` has the user's own font too.
    #[serde(default)]
    pub own_font: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmSpec {
    pub vm_id: VmId,
    pub profile: VmProfile,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock_mhz: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub writable: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_mounts: Vec<EnvId>,
    /// Only for machines that `env.vm.create` made, as it copies the disks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub software: Option<SoftwareSpec>,
    /// What runs the machine: an `xnr worker` (the default), or any ARCL v0.6
    /// MCP server that the hub starts as a child.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<VmBackend>,
}

/// The kind of [`VmBackend`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    /// `xnr worker`, as the hub has always started it.
    Worker,
    /// An ARCL v0.6 MCP server on standard input and output.
    Arcl,
}

/// How the hub starts the program behind a VM. In `command`, `cwd` and the
/// values of `env`, `{work}` is the VM's work folder, `{out}` its folder of
/// snapshots and `{vm}` its id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmBackend {
    pub kind: BackendKind,
    /// The program and its arguments; for `arcl` only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// The folder it runs in: absolute, or from the VM's work folder on (the
    /// default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Added to the environment of the hub.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub env: std::collections::BTreeMap<String, String>,
}

impl VmSpec {
    /// The ARCL server behind the machine, if that is what runs it.
    pub fn arcl(&self) -> Option<&VmBackend> {
        self.backend
            .as_ref()
            .filter(|backend| backend.kind == BackendKind::Arcl)
    }
}

impl VmSpec {
    /// The letters of the shared drives, from D: down so that they do not depend
    /// on what else there is, without those that the software has.
    pub fn shared_letters(&self) -> impl Iterator<Item = (char, &EnvId)> {
        let own = |letter: &char| {
            let mut drives = self.software.iter().flat_map(|software| &software.drives);
            drives.any(|drive| drive.letter == *letter)
        };
        let free = ['D', 'C', 'B'].into_iter().filter(move |one| !own(one));
        free.zip(&self.shared_mounts)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvLimits {
    pub max_vms: u32,
    pub job_timeout_seconds: u64,
    pub macro_timeout_seconds: u64,
    pub max_artifact_bytes: u64,
    pub max_bus_messages: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvPolicy {
    pub schema_version: u32,
    pub env_id: EnvId,
    pub workspace_root: String,
    pub default_profile: VmProfile,
    pub limits: EnvLimits,
    pub capabilities_allowed: Vec<Capability>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_drives: Vec<SharedDriveSpec>,
    /// Folders with software, besides `software` of the environment. They are
    /// folders of the host, absolute or from that of the environment on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub software_dirs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vms: Vec<VmSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    Parse(String),
    UnsupportedSchemaVersion(u32),
    InvalidLimit(&'static str),
    InvalidRelativePath(String),
    UnknownSharedDrive(String),
    DuplicateVmId(String),
    DuplicateSharedDrive(String),
    VmLimitExceeded { count: usize, max: u32 },
    InvalidVmParameter(&'static str),
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(msg) => write!(f, "env policy parse error: {msg}"),
            Self::UnsupportedSchemaVersion(v) => write!(f, "unsupported schema_version {v}"),
            Self::InvalidLimit(msg) => write!(f, "invalid limit: {msg}"),
            Self::InvalidRelativePath(p) => {
                write!(f, "path escapes workspace_root or is not relative: {p}")
            }
            Self::UnknownSharedDrive(id) => write!(f, "unknown shared drive id: {id}"),
            Self::DuplicateVmId(id) => write!(f, "duplicate vm_id: {id}"),
            Self::DuplicateSharedDrive(id) => write!(f, "duplicate shared drive id: {id}"),
            Self::VmLimitExceeded { count, max } => {
                write!(f, "declared vms ({count}) exceed limits.max_vms ({max})")
            }
            Self::InvalidVmParameter(msg) => write!(f, "invalid vm parameter: {msg}"),
        }
    }
}

impl std::error::Error for PolicyError {}

impl EnvPolicy {
    /// Parses `env.yaml` (JSON or simple block YAML) and validates all
    /// invariants including `workspace_root` relative path containment.
    pub fn parse_str(input: &str) -> Result<Self, PolicyError> {
        let trimmed = input.trim_start();
        let value: Value = if trimmed.starts_with('{') {
            serde_json::from_str(trimmed).map_err(|e| PolicyError::Parse(e.to_string()))?
        } else {
            parse_simple_yaml(input).map_err(PolicyError::Parse)?
        };
        let policy: Self =
            serde_json::from_value(value).map_err(|e| PolicyError::Parse(e.to_string()))?;
        policy.validate()?;
        Ok(policy)
    }

    pub fn validate(&self) -> Result<(), PolicyError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(PolicyError::UnsupportedSchemaVersion(self.schema_version));
        }
        if self.workspace_root.trim().is_empty() {
            return Err(PolicyError::InvalidRelativePath(
                "workspace_root is empty".into(),
            ));
        }
        if !(1..=64).contains(&self.limits.max_vms) {
            return Err(PolicyError::InvalidLimit("max_vms must be in 1..=64"));
        }
        if !(1..=3600).contains(&self.limits.job_timeout_seconds) {
            return Err(PolicyError::InvalidLimit(
                "job_timeout_seconds must be in 1..=3600",
            ));
        }
        if !(1..=600).contains(&self.limits.macro_timeout_seconds) {
            return Err(PolicyError::InvalidLimit(
                "macro_timeout_seconds must be in 1..=600",
            ));
        }
        if !(1024..=1_073_741_824).contains(&self.limits.max_artifact_bytes) {
            return Err(PolicyError::InvalidLimit(
                "max_artifact_bytes must be in 1024..=1GiB",
            ));
        }
        if !(1..=65536).contains(&self.limits.max_bus_messages) {
            return Err(PolicyError::InvalidLimit(
                "max_bus_messages must be in 1..=65536",
            ));
        }

        let mut drive_ids = Vec::new();
        for drive in &self.shared_drives {
            if drive_ids.contains(&drive.id) {
                return Err(PolicyError::DuplicateSharedDrive(drive.id.to_string()));
            }
            validate_safe_relative_path(&drive.relative_path)?;
            drive_ids.push(drive.id.clone());
        }

        if self.vms.len() > self.limits.max_vms as usize {
            return Err(PolicyError::VmLimitExceeded {
                count: self.vms.len(),
                max: self.limits.max_vms,
            });
        }

        if self.software_dirs.iter().any(|dir| dir.trim().is_empty()) {
            return Err(PolicyError::InvalidRelativePath(
                "an entry of software_dirs is empty".into(),
            ));
        }

        let mut vm_ids = Vec::new();
        for vm in &self.vms {
            if vm_ids.contains(&vm.vm_id) {
                return Err(PolicyError::DuplicateVmId(vm.vm_id.to_string()));
            }
            if vm.software.is_some() {
                return Err(PolicyError::InvalidVmParameter(
                    "software is for machines made with env.vm.create, not for env.yaml",
                ));
            }
            self.validate_vm(vm)?;
            vm_ids.push(vm.vm_id.clone());
        }
        Ok(())
    }

    /// Whether a machine can be as it says.
    pub fn validate_vm(&self, vm: &VmSpec) -> Result<(), PolicyError> {
        if vm.memory_mb.is_some_and(|mb| !(1..=12).contains(&mb)) {
            return Err(PolicyError::InvalidVmParameter(
                "memory_mb must be in 1..=12",
            ));
        }
        if vm.clock_mhz.is_some_and(|mhz| !(10..=100).contains(&mhz)) {
            return Err(PolicyError::InvalidVmParameter(
                "clock_mhz must be in 10..=100",
            ));
        }
        for mount in &vm.shared_mounts {
            if !self.shared_drives.iter().any(|d| d.id == *mount) {
                return Err(PolicyError::UnknownSharedDrive(mount.to_string()));
            }
        }
        if vm.shared_letters().count() < vm.shared_mounts.len() {
            return Err(PolicyError::InvalidVmParameter(
                "a machine has the drives A: to D:, so there is no room for all shared_mounts",
            ));
        }
        if let Some(backend) = &vm.backend {
            match backend.kind {
                BackendKind::Worker if !backend.command.is_empty() => {
                    return Err(PolicyError::InvalidVmParameter(
                        "a backend of kind worker takes no command",
                    ))
                }
                BackendKind::Arcl if backend.command.first().is_none_or(|one| one.is_empty()) => {
                    return Err(PolicyError::InvalidVmParameter(
                        "a backend of kind arcl needs a command: the program and its arguments",
                    ))
                }
                BackendKind::Arcl
                    if vm.memory_mb.is_some()
                        || vm.clock_mhz.is_some()
                        || vm.writable.is_some()
                        || !vm.shared_mounts.is_empty()
                        || vm.software.is_some() =>
                {
                    return Err(PolicyError::InvalidVmParameter(
                        "memory_mb, clock_mhz, writable, shared_mounts and software are for an xnr worker; the command line of an arcl backend says what its machine is",
                    ))
                }
                _ => {}
            }
            let names = backend.env.keys();
            if names
                .into_iter()
                .any(|name| name.is_empty() || name.contains(['=', '\0']))
            {
                return Err(PolicyError::InvalidVmParameter(
                    "a name in the env of a backend is empty or has = in it",
                ));
            }
        }
        let Some(software) = &vm.software else {
            return Ok(());
        };
        let mut letters: Vec<char> = software.drives.iter().map(|one| one.letter).collect();
        letters.sort_unstable();
        letters.dedup();
        let good = letters.len() == software.drives.len()
            && letters.first() == Some(&'A')
            && letters.iter().all(|letter| ('A'..='D').contains(letter));
        if !good {
            return Err(PolicyError::InvalidVmParameter(
                "the software must have a drive A:, and each of A: to D: once at most",
            ));
        }
        if !software.drives.iter().all(|one| is_plain_name(&one.file)) {
            return Err(PolicyError::InvalidVmParameter(
                "a drive of the software must be a plain file name",
            ));
        }
        Ok(())
    }

    /// Checks whether a required capability is granted by `capabilities_allowed`.
    /// Supports trailing wildcard segments such as `vm.*` matching `vm.exec`.
    /// A capability in [`EXPLICIT_ONLY_CAPABILITIES`] is not covered by such a
    /// wildcard (only by itself, or by `*` alone).
    pub fn allows_capability(&self, required: &Capability) -> bool {
        let req_parts: Vec<&str> = required.as_str().split('.').collect();
        let explicit_only = EXPLICIT_ONLY_CAPABILITIES.contains(&required.as_str());
        self.capabilities_allowed.iter().any(|allowed| {
            let allow_parts: Vec<&str> = allowed.as_str().split('.').collect();
            if allow_parts.len() == 1 && allow_parts[0] == "*" {
                return true;
            }
            for (i, seg) in allow_parts.iter().enumerate() {
                if *seg == "*" && i + 1 == allow_parts.len() {
                    return !explicit_only && req_parts.len() >= allow_parts.len();
                }
                if req_parts.get(i) != Some(seg) {
                    return false;
                }
            }
            req_parts.len() == allow_parts.len()
        })
    }

    /// Resolves a relative path strictly inside `workspace_root`, rejecting
    /// absolute paths, drive prefixes, and `..` traversal components.
    pub fn resolve_under_workspace(&self, relative: &str) -> Result<PathBuf, PolicyError> {
        let clean = validate_safe_relative_path(relative)?;
        Ok(Path::new(&self.workspace_root).join(clean))
    }
}

/// Whether a name leads to something in a folder itself and nowhere else.
pub fn is_plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    let one = matches!(parts.next(), Some(Component::Normal(part)) if part == name);
    one && parts.next().is_none() && !name.contains(['/', '\\', ':'])
}

fn validate_safe_relative_path(relative: &str) -> Result<PathBuf, PolicyError> {
    if relative.is_empty() || relative.contains(':') || relative.starts_with(['/', '\\']) {
        return Err(PolicyError::InvalidRelativePath(relative.to_string()));
    }
    let mut out = PathBuf::new();
    for comp in Path::new(relative).components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(PolicyError::InvalidRelativePath(relative.to_string()));
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err(PolicyError::InvalidRelativePath(relative.to_string()));
    }
    Ok(out)
}

// ---- Lightweight, dependency-free block YAML subset parser ----

#[derive(Debug)]
struct Line<'a> {
    indent: usize,
    text: &'a str,
    line_no: usize,
}

fn strip_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single => in_double = !in_double,
            b'#' if !in_single && !in_double && (i == 0 || bytes[i - 1].is_ascii_whitespace()) => {
                return &line[..i];
            }
            _ => {}
        }
    }
    line
}

fn parse_simple_yaml(input: &str) -> Result<Value, String> {
    let mut lines = Vec::new();
    for (idx, raw) in input.lines().enumerate() {
        let no_comment = strip_comment(raw).trim_end();
        if no_comment.trim().is_empty() {
            continue;
        }
        let indent = no_comment.bytes().take_while(|b| *b == b' ').count();
        if no_comment[indent..].starts_with('\t') {
            return Err(format!("line {}: tabs are not allowed in YAML", idx + 1));
        }
        lines.push(Line {
            indent,
            text: &no_comment[indent..],
            line_no: idx + 1,
        });
    }
    if lines.is_empty() {
        return Err("empty YAML document".into());
    }
    let mut pos = 0;
    let value = parse_block(&lines, &mut pos, lines[0].indent)?;
    if pos != lines.len() {
        return Err(format!(
            "line {}: unexpected trailing content",
            lines[pos].line_no
        ));
    }
    Ok(value)
}

fn parse_block(lines: &[Line<'_>], pos: &mut usize, indent: usize) -> Result<Value, String> {
    if *pos >= lines.len() {
        return Ok(Value::Null);
    }
    if lines[*pos].text.starts_with("- ") || lines[*pos].text == "-" {
        parse_seq(lines, pos, indent)
    } else {
        parse_map(lines, pos, indent)
    }
}

fn parse_seq(lines: &[Line<'_>], pos: &mut usize, indent: usize) -> Result<Value, String> {
    let mut items = Vec::new();
    while *pos < lines.len() && lines[*pos].indent == indent {
        let line = &lines[*pos];
        let Some(rest) = line
            .text
            .strip_prefix("- ")
            .or_else(|| (line.text == "-").then_some(""))
        else {
            break;
        };
        let item_line_no = line.line_no;
        *pos += 1;
        let rest = rest.trim();
        if rest.is_empty() {
            if *pos < lines.len() && lines[*pos].indent > indent {
                let child_indent = lines[*pos].indent;
                items.push(parse_block(lines, pos, child_indent)?);
            } else {
                items.push(Value::Null);
            }
        } else if let Some((k, v)) = split_key_value(rest) {
            let mut map = Map::new();
            let val = if v.is_empty() {
                if *pos < lines.len() && lines[*pos].indent > indent + 2 {
                    let child_indent = lines[*pos].indent;
                    parse_block(lines, pos, child_indent)?
                } else {
                    Value::Null
                }
            } else {
                parse_scalar_or_inline(v, item_line_no)?
            };
            map.insert(k.to_string(), val);
            // Continuation keys aligned with `k` (indent + 2 or deeper)
            let cont_indent = indent + 2;
            while *pos < lines.len() && lines[*pos].indent >= cont_indent {
                let cur = &lines[*pos];
                if cur.indent != cont_indent {
                    return Err(format!("line {}: inconsistent indentation", cur.line_no));
                }
                let Some((ck, cv)) = split_key_value(cur.text) else {
                    return Err(format!("line {}: expected key: value", cur.line_no));
                };
                let cur_line_no = cur.line_no;
                *pos += 1;
                let cval = if cv.is_empty() {
                    if *pos < lines.len() && lines[*pos].indent > cont_indent {
                        let child_indent = lines[*pos].indent;
                        parse_block(lines, pos, child_indent)?
                    } else {
                        Value::Array(Vec::new())
                    }
                } else {
                    parse_scalar_or_inline(cv, cur_line_no)?
                };
                map.insert(ck.to_string(), cval);
            }
            items.push(Value::Object(map));
        } else {
            items.push(parse_scalar_or_inline(rest, item_line_no)?);
        }
    }
    Ok(Value::Array(items))
}

fn parse_map(lines: &[Line<'_>], pos: &mut usize, indent: usize) -> Result<Value, String> {
    let mut map = Map::new();
    while *pos < lines.len() && lines[*pos].indent == indent {
        let line = &lines[*pos];
        if line.text.starts_with("- ") || line.text == "-" {
            break;
        }
        let Some((key, val_str)) = split_key_value(line.text) else {
            return Err(format!("line {}: expected `key: value`", line.line_no));
        };
        let line_no = line.line_no;
        *pos += 1;
        let value = if val_str.is_empty() {
            if *pos < lines.len() && lines[*pos].indent > indent {
                let child_indent = lines[*pos].indent;
                parse_block(lines, pos, child_indent)?
            } else {
                Value::Array(Vec::new())
            }
        } else {
            parse_scalar_or_inline(val_str, line_no)?
        };
        map.insert(key.to_string(), value);
    }
    Ok(Value::Object(map))
}

fn split_key_value(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single => in_double = !in_double,
            b':' if !in_single && !in_double => {
                let at_end = i + 1 == bytes.len();
                let followed_by_space = !at_end && bytes[i + 1].is_ascii_whitespace();
                if at_end || followed_by_space {
                    let key = s[..i].trim().trim_matches(['"', '\'']);
                    let val = s[i + 1..].trim();
                    return (!key.is_empty()).then_some((key, val));
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_scalar_or_inline(raw: &str, line_no: usize) -> Result<Value, String> {
    if raw.starts_with('[') && raw.ends_with(']') {
        let inner = raw[1..raw.len() - 1].trim();
        if inner.is_empty() {
            return Ok(Value::Array(Vec::new()));
        }
        let mut items = Vec::new();
        for part in inner.split(',') {
            items.push(parse_scalar(part.trim(), line_no)?);
        }
        return Ok(Value::Array(items));
    }
    parse_scalar(raw, line_no)
}

fn parse_scalar(raw: &str, line_no: usize) -> Result<Value, String> {
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        return serde_json::from_str::<String>(raw)
            .map(Value::String)
            .map_err(|e| format!("line {line_no}: invalid double-quoted string: {e}"));
    }
    if raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2 {
        return Ok(Value::String(raw[1..raw.len() - 1].replace("''", "'")));
    }
    match raw {
        "true" => Ok(Value::Bool(true)),
        "false" => Ok(Value::Bool(false)),
        "null" | "~" => Ok(Value::Null),
        _ => {
            if let Ok(i) = raw.parse::<i64>() {
                Ok(Value::Number(i.into()))
            } else if let Ok(f) = raw.parse::<f64>() {
                serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .ok_or_else(|| format!("line {line_no}: non-finite number"))
            } else {
                Ok(Value::String(raw.to_string()))
            }
        }
    }
}
