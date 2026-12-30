//! Run a program on M0, M1 or M3 from a script of input and save what the screen
//! devices hold at named points. `tools/oracle/scenario.py` runs the same
//! script on the oracle, so that the two can be compared (S2, G3).
//!
//! A script has one step on a line:
//!
//! ```text
//! run 120                 frames to let pass
//! press a 1e              a key: the oracle's name for it, then the X68000 key number
//! release a 1e
//! tap a 1e                press, two frames, release, two frames
//! move 20 -3              the mouse, as in an input log
//! press-button left
//! release-button left
//! snap title              save the devices under this name
//! ```

use xnr_machine::{Picture, RamBus};
use xnr_types::GuestAddr;

use crate::input::{InputEvent, InputLog};
use crate::limits::Control;
use crate::m0::{machine_turn, Machine};
use crate::run::{run_frames, RunError};
use crate::running::Running;
use crate::shell::Session;

/// Parts of the machine a snapshot holds: name, address, bytes.
pub const REGIONS: [(&str, u32, u32); 6] = [
    ("work", 0x0000_0800, 0x500),
    ("text", 0x00E0_0000, 0x8_0000),
    ("graphic", 0x00C0_0000, 0x8_0000),
    ("video", 0x00E8_2000, 0x800),
    ("sprite", 0x00EB_0000, 0x820),
    ("pcg", 0x00EB_8000, 0x8000),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    Run(u64),
    Event(InputEvent),
    Snap(String),
}

/// `Err` has the number of the first line that is not a step.
pub(crate) fn parse(script: &str) -> Result<Vec<Step>, usize> {
    let mut steps = Vec::new();
    let mut log = InputLog::default();
    for (number, line) in (1usize..).zip(script.lines()) {
        let words: Vec<_> = line.split_whitespace().collect();
        match words[..] {
            [] => {}
            [first, ..] if first.starts_with('#') => {}
            ["run", frames] => steps.push(Step::Run(frames.parse().map_err(|_| number)?)),
            ["snap", name] => steps.push(Step::Snap(name.to_string())),
            ["tap", name, code] => {
                for (action, frames) in [("press", 2), ("release", 2)] {
                    let event = log.line(&format!("{action} {name} {code}"));
                    steps.extend(event.map_err(|_| number)?.map(Step::Event));
                    steps.push(Step::Run(frames));
                }
            }
            _ => steps.extend(log.line(line).map_err(|_| number)?.map(Step::Event)),
        }
    }
    Ok(steps)
}

#[derive(Debug)]
pub enum ScenarioError {
    Script(usize),
    Machine(crate::M0Error),
    /// The guest left the machine. `frame` is when.
    Stopped {
        frame: u64,
    },
}

/// What the devices held when a step said so.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub name: String,
    /// The bytes of each of [`REGIONS`].
    pub parts: Vec<Vec<u8>>,
    /// The frame that was shown last, when pictures are wanted.
    pub picture: Option<Picture>,
}

pub type Snapshots = Vec<Snapshot>;

pub fn run_scenario(
    images: (Vec<u8>, Vec<u8>, Vec<u8>),
    m1: bool,
    script: &str,
    pictures: bool,
) -> Result<Snapshots, ScenarioError> {
    let steps = parse(script).map_err(ScenarioError::Script)?;
    let mut machine = Machine::new(images, m1).map_err(ScenarioError::Machine)?;
    if pictures {
        machine.bus.show_screen();
    }
    let mut snapshots = Snapshots::new();
    for step in steps {
        match step {
            Step::Run(frames) => {
                let until = machine.bus.frames() + frames;
                while machine.bus.frames() < until {
                    if !machine_turn(&mut machine) {
                        return Err(ScenarioError::Stopped {
                            frame: machine.bus.frames(),
                        });
                    }
                }
            }
            Step::Event(event) => event.act(&mut machine.bus),
            Step::Snap(name) => snapshots.push(snapshot(name, &mut machine.bus)),
        }
    }
    Ok(snapshots)
}

/// Why a script on M3 did not get to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptEnd {
    /// The program is not there, or is none: the DOS error.
    Refused(i32),
    /// It ended by itself, with this code.
    Exited(i32),
    Stopped(RunError),
}

/// The same script for a program of the drive, on the machine with no ROM and
/// no OS (M3). What was saved until then is there when the program stops.
pub fn run_scenario_m3(
    session: &mut Session,
    line: &str,
    script: &str,
    pictures: bool,
    control: &Control,
) -> Result<(Snapshots, Option<ScriptEnd>), ScenarioError> {
    let steps = parse(script).map_err(ScenarioError::Script)?;
    let mut snapshots = Snapshots::new();
    let machine = match session.begin_script(line) {
        Ok(Ok(machine)) => machine,
        Ok(Err(code)) => return Ok((snapshots, Some(ScriptEnd::Refused(code)))),
        Err(error) => return Ok((snapshots, Some(ScriptEnd::Stopped(error)))),
    };
    if pictures {
        machine.bus.show_screen();
    }
    for step in steps {
        match step {
            Step::Run(frames) => {
                let end = match run_frames(machine, frames, control) {
                    Ok(None) => continue,
                    Ok(Some(code)) => ScriptEnd::Exited(code),
                    Err(error) => ScriptEnd::Stopped(error),
                };
                snapshots.push(snapshot("stopped".to_string(), &mut machine.bus));
                return Ok((snapshots, Some(end)));
            }
            Step::Event(event) => event.act(&mut machine.bus),
            Step::Snap(name) => snapshots.push(snapshot(name, &mut machine.bus)),
        }
    }
    Ok((snapshots, None))
}

/// Run a program of the drive for a person: after each frame `between` says
/// what was done to the keys, or `None` to stop. Gives why the program
/// ended, or `None` when it was told to stop.
pub fn play(
    session: &mut Session,
    line: &str,
    control: &Control,
    between: &mut dyn FnMut(&mut Running) -> Option<Vec<InputEvent>>,
) -> Option<ScriptEnd> {
    let mut machine = match session.start(line) {
        Ok(machine) => machine,
        Err(end) => return Some(end),
    };
    loop {
        for event in between(&mut machine)? {
            machine.act(event);
        }
        if let Err(end) = machine.frame(control) {
            return Some(end);
        }
    }
}

fn snapshot(name: String, bus: &mut RamBus) -> Snapshot {
    let parts = REGIONS
        .iter()
        .map(|(_, start, length)| {
            (0..*length)
                .map(|offset| bus.read_byte(GuestAddr(start + offset)).unwrap_or(0xFF))
                .collect()
        })
        .collect();
    Snapshot {
        name,
        parts,
        picture: bus.picture(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_has_runs_keys_and_snaps() {
        let steps =
            parse("# x\nrun 3\ntap a 1e\nsnap one\npress-button left\nrelease-button left\n")
                .unwrap();
        assert_eq!(steps[0], Step::Run(3));
        assert_eq!(steps[1], Step::Event(InputEvent::Key(0x1E)));
        assert_eq!(steps[3], Step::Event(InputEvent::Key(0x9E)));
        assert_eq!(steps[5], Step::Snap("one".to_string()));
        assert_eq!(parse("run x"), Err(1));
    }
}
