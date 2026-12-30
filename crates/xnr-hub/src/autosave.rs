//! Where a machine was last, so that it can go on from there with the next hub.
//!
//! There is one file for each machine, `instances/<vm>/auto/state.xnr`: a line of
//! JSON about it ([`About`]), and then the state as the worker gave it. As it is one
//! file, which takes the place of the last one when it is whole, the two always
//! belong together, also when the process ends in the middle.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};
use xnr_platform::{replace_file, VmSpec};

/// Of the line. That of the state is for the worker to know.
const FORMAT: u32 = 1;
/// The line is a program, its arguments and the definition of a machine.
const LONGEST_LINE: u64 = 1 << 20;

#[derive(Clone, Serialize, Deserialize)]
pub struct About {
    pub format: u32,
    /// The program with its arguments, as it was started.
    pub program: String,
    pub saved_at_ms: u64,
    pub vm_frame: u64,
    pub vm_virtual_cycles: u64,
    pub spec: VmSpec,
}

impl About {
    pub fn new(spec: &VmSpec, program: &str, now_ms: u64, frame: u64, cycles: u64) -> Self {
        Self {
            format: FORMAT,
            program: program.to_string(),
            saved_at_ms: now_ms,
            vm_frame: frame,
            vm_virtual_cycles: cycles,
            spec: spec.clone(),
        }
    }

    /// Whether the machine is still the one that it is of.
    pub fn fits(&self, spec: &VmSpec) -> Result<(), String> {
        if self.format != FORMAT {
            return Err("version: the state is of another version of XNR".into());
        }
        if self.spec != *spec {
            return Err("other: the vm was defined in another way when it was saved".into());
        }
        Ok(())
    }
}

pub fn write(path: &Path, about: &About, state: &[u8]) -> Result<(), String> {
    let why = |error| format!("host: {error}");
    let mut whole = serde_json::to_vec(about).map_err(|e| e.to_string())?;
    whole.push(b'\n');
    whole.extend(state);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(why)?;
    }
    replace_file(path, &whole).map_err(why)
}

/// `None` when there is none.
pub fn read(path: &Path) -> Result<Option<About>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("host: {error}")),
    };
    let mut line = Vec::new();
    let mut from = BufReader::new(file).take(LONGEST_LINE);
    from.read_until(b'\n', &mut line)
        .map_err(|error| format!("host: {error}"))?;
    let about = serde_json::from_slice(&line);
    about
        .map(Some)
        .map_err(|_| "damaged: this is not a whole state".into())
}
