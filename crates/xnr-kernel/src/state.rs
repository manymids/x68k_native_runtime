//! The state of a program that runs, as bytes that a host keeps in a file, to
//! go on from there later.
//!
//! Nearly all of it is guest RAM and the registers of the devices. The ROMs, the
//! fonts and the files on the drives are not in it. So it is taken back by a
//! machine that was started in the same way, and what the program has written to
//! its disks since then stays written, as on a real machine.

use xnr_types::keep::{shape_of, sum, Broken, Keep, Source};

use crate::dos::FileTrouble;
use crate::run::Started;
use crate::vfs;

/// What the bytes begin with. A sum of all that follows it comes next.
const MAGIC: &[u8; 8] = b"XNRSTATE";
/// Another one when the same fields mean something else.
const FORMAT: u32 = 1;

/// Why there is no state now, or why one is not taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    /// The program is writing this file.
    Writing(String),
    /// A file is open that has no name any more, or that is on the disk of a
    /// driver.
    Files,
    /// These bytes are no state, or not all of one.
    Damaged,
    /// It is of another version of XNR.
    Version,
    /// It is of another program, or of a machine with other memory, fonts or
    /// drives.
    Other,
    /// A file that was open is gone, or it is another now.
    Changed(String),
    /// It broke off in the middle. The machine cannot go on.
    Lost,
}

/// The first word is for a program that has its own words for these.
impl std::fmt::Display for StateError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Writing(name) => write!(out, "writing: the program is writing {name}"),
            Self::Files => write!(out, "files: a file is open that cannot be opened again"),
            Self::Damaged => write!(out, "damaged: this is not a whole state"),
            Self::Version => write!(out, "version: the state is of another version of XNR"),
            Self::Other => write!(out, "other: the state is of another program or machine"),
            Self::Changed(name) => write!(out, "changed: {name} is gone, or another file now"),
            Self::Lost => write!(out, "lost: the state broke off in the middle"),
        }
    }
}

impl From<FileTrouble> for StateError {
    fn from(trouble: FileTrouble) -> Self {
        let text = |name: Vec<u8>| vfs::to_host(&name).unwrap_or_default();
        match trouble {
            FileTrouble::Written(name) => Self::Writing(text(name)),
            FileTrouble::Nameless | FileTrouble::Driver => Self::Files,
            FileTrouble::Changed(name) => Self::Changed(text(name)),
        }
    }
}

fn shape(machine: &Started) -> u64 {
    let dos = machine.service.dos();
    let parts = [
        u64::from(FORMAT),
        machine.cpu.shape(),
        machine.bus.shape(),
        machine.service.shape(),
        dos.map_or(0, Keep::shape),
        dos.map_or(0, |dos| dos.shape_of_files()),
    ];
    // A 060turbo board's local memory, by its size. Other machines have none
    // and their states are as before.
    if let Some(local) = machine.bus.local_memory() {
        let mut parts = parts.to_vec();
        parts.push(local.len() as u64);
        return shape_of("state 060turbo", &parts);
    }
    shape_of("state", &parts)
}

/// `about` is how the program was started.
fn origin(machine: &Started, about: &[u8]) -> u64 {
    let roms = machine.bus.sum_of_roms().to_le_bytes();
    let memory = machine.bus.ram_len().to_le_bytes();
    let dos = machine.service.dos();
    let drives = dos.map(|dos| dos.drives_there()).unwrap_or_default();
    sum(&[about, &roms, &memory, &drives])
}

pub(crate) fn save(machine: &Started, about: &[u8]) -> Result<Vec<u8>, StateError> {
    let mut out = MAGIC.to_vec();
    0u64.store(&mut out);
    let start = out.len();
    (shape(machine), origin(machine, about)).store(&mut out);
    let dos = machine.service.dos().ok_or(StateError::Files)?;
    dos.put_files(&mut out)?;
    machine.cpu.store(&mut out);
    machine.bus.store(&mut out);
    if let Some(local) = machine.bus.local_memory() {
        out.extend_from_slice(local);
    }
    machine.service.store(&mut out);
    dos.store(&mut out);
    let whole = sum(&[&out[start..]]).to_le_bytes();
    out[MAGIC.len()..start].copy_from_slice(&whole);
    Ok(out)
}

/// Every error but [`StateError::Lost`] leaves the machine as it was.
pub(crate) fn load(machine: &mut Started, about: &[u8], state: &[u8]) -> Result<(), StateError> {
    let damaged = |_: Broken| StateError::Damaged;
    let mut from = Source(state);
    if from.take(MAGIC.len()).map_err(damaged)? != MAGIC {
        return Err(StateError::Damaged);
    }
    let whole: u64 = from.read().map_err(damaged)?;
    if whole != sum(&[from.0]) {
        return Err(StateError::Damaged);
    }
    let made: (u64, u64) = from.read().map_err(damaged)?;
    if made.0 != shape(machine) {
        return Err(StateError::Version);
    }
    if made.1 != origin(machine, about) {
        return Err(StateError::Other);
    }
    let dos = machine.service.dos_mut().ok_or(StateError::Files)?;
    let files = dos.read_files(&mut from).map_err(damaged)??;
    dos.close_files();
    take(machine, &mut from).map_err(|_| StateError::Lost)?;
    let dos = machine.service.dos_mut().ok_or(StateError::Lost)?;
    dos.reopen(files).map_err(|_| StateError::Lost)?;
    Ok(())
}

fn take(machine: &mut Started, from: &mut Source) -> Result<(), Broken> {
    machine.cpu.restore(from)?;
    machine.bus.take_back(from)?;
    if let Some(local) = machine.bus.local_memory_mut() {
        local.copy_from_slice(from.take(local.len())?);
    }
    machine.service.restore(from)?;
    machine.service.output.clear();
    machine.service.dos_mut().ok_or(Broken)?.restore(from)?;
    if from.0.is_empty() {
        Ok(())
    } else {
        Err(Broken)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use super::*;
    use crate::scenario::{parse, Step};
    use crate::{Control, Drive, GuestMemory, HostFolder, InputEvent, Running, Session};
    use xnr_iocs::FontSource;

    /// Opens `IN.DAT` and reads it for ever, one byte after another, and makes a
    /// number of them.
    const READER: &[u16] = &[
        0x4267, 0x487A, 0x0024, 0xFF3D, 0x5C8F, 0x3E00, 0x4878, 0x0001, 0x487A, 0x001E, 0x3F07,
        0xFF3F, 0x4FEF, 0x000A, 0xDC3A, 0x0012, 0xE79E, 0x5285, 0x6000, 0xFFE6, 0x494E, 0x2E44,
        0x4154, 0x0000, 0x0000,
    ];

    struct Place(PathBuf);

    impl Place {
        fn new(name: &str, program: &[u16]) -> Self {
            let root =
                std::env::temp_dir().join(format!("xnr-state-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            let words: Vec<u8> = program.iter().flat_map(|word| word.to_be_bytes()).collect();
            std::fs::write(root.join("GO.R"), &words).unwrap();
            std::fs::write(root.join("OTHER.R"), &words).unwrap();
            let bytes: Vec<u8> = (0..1_000_000u32)
                .map(|at| (at.wrapping_mul(at) >> 7) as u8)
                .collect();
            std::fs::write(root.join("IN.DAT"), bytes).unwrap();
            Self(root)
        }

        fn session(&self) -> Session {
            let drive = HostFolder::new(&self.0, true).unwrap();
            Session::new(FontSource::Minimal, vec![Some(drive.into())]).unwrap()
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn session_with(
        drives: Vec<Option<Drive>>,
        variables: Vec<Vec<u8>>,
        megabytes: u32,
    ) -> Session {
        let memory = GuestMemory::megabytes(megabytes).unwrap();
        let control = Control::default();
        let font = FontSource::Compatible;
        Session::watched(font, drives, variables, vec![], &control, None, memory).unwrap()
    }

    fn go(running: &mut Running, frames: u32) {
        for _ in 0..frames {
            running.frame(&Control::default()).unwrap();
        }
    }

    #[test]
    fn a_program_goes_on_from_a_state_as_if_nothing_had_been() {
        let place = Place::new("goes", READER);
        let control = Control::default();
        let mut first = place.session();
        let mut running = first.start("GO").unwrap();
        go(&mut running, 6);
        let state = running.save().unwrap();
        assert_eq!(running.save().unwrap(), state);
        go(&mut running, 6);
        let (later, picture) = (running.save().unwrap(), running.picture());
        assert_ne!(state, later);
        // The same machine again.
        running.load(&state, &control).unwrap();
        assert_eq!(running.save().unwrap(), state);
        go(&mut running, 6);
        assert_eq!(running.save().unwrap(), later);
        assert_eq!(running.picture(), picture);
        // One that was only just started.
        let mut second = place.session();
        let mut running = second.start("GO").unwrap();
        running.load(&state, &control).unwrap();
        go(&mut running, 6);
        assert_eq!(running.save().unwrap(), later);
        assert_eq!(running.picture(), picture);
    }

    /// What was refused has changed nothing.
    #[test]
    fn what_does_not_fit_is_refused() {
        let place = Place::new("refused", READER);
        let control = Control::default();
        let mut session = place.session();
        let mut running = session.start("GO").unwrap();
        go(&mut running, 5);
        let state = running.save().unwrap();
        for length in [0, 7, 8, 40, state.len() - 1] {
            assert_eq!(
                running.load(&state[..length], &control),
                Err(StateError::Damaged)
            );
        }
        for at in [0, 9, 20, state.len() / 2, state.len() - 1] {
            let mut bad = state.clone();
            bad[at] ^= 1;
            assert_eq!(running.load(&bad, &control), Err(StateError::Damaged));
        }
        // Whole, but of another shape or of another machine.
        for (at, error) in [(16, StateError::Version), (24, StateError::Other)] {
            let mut bad = state.clone();
            bad[at] ^= 1;
            let whole = sum(&[&bad[16..]]).to_le_bytes();
            bad[8..16].copy_from_slice(&whole);
            assert_eq!(running.load(&bad, &control), Err(error));
        }
        assert_eq!(running.save().unwrap(), state);
        drop(running);
        let mut others = place.session();
        let mut running = others.start("OTHER").unwrap();
        assert_eq!(running.load(&state, &control), Err(StateError::Other));
        drop(running);
        let drive = HostFolder::new(&place.0, true).unwrap();
        let mut more = session_with(vec![Some(drive.into())], vec![], 4);
        let mut running = more.start("GO").unwrap();
        assert_eq!(running.load(&state, &control), Err(StateError::Other));
    }

    #[test]
    fn a_file_that_is_open_has_to_be_the_one_it_was() {
        let place = Place::new("files", READER);
        let control = Control::default();
        let mut session = place.session();
        let mut running = session.start("GO").unwrap();
        go(&mut running, 5);
        let state = running.save().unwrap();
        drop(session);
        std::fs::write(place.0.join("IN.DAT"), [1; 1000]).unwrap();
        let changed = Err(StateError::Changed("IN.DAT".to_string()));
        for _ in 0..2 {
            let mut session = place.session();
            let mut running = session.start("GO").unwrap();
            go(&mut running, 1);
            let before = running.save();
            assert_eq!(running.load(&state, &control), changed);
            assert_eq!(running.save(), before);
            drop(session);
            let _ = std::fs::remove_file(place.0.join("IN.DAT"));
        }
    }

    /// `_CREATE` "IN.DAT", write a byte and stand still.
    #[test]
    fn while_a_file_is_written_there_is_no_state() {
        const WRITER: &[u16] = &[
            0x3F3C, 0x0020, 0x487A, 0x0016, 0xFF3C, 0x5C8F, 0x3E00, 0x4878, 0x0001, 0x487A, 0x0008,
            0x3F07, 0xFF40, 0x60FE, 0x494E, 0x2E44, 0x4154, 0x0000,
        ];
        let place = Place::new("writes", WRITER);
        let mut session = place.session();
        let mut running = session.start("GO").unwrap();
        go(&mut running, 3);
        assert_eq!(
            running.save(),
            Err(StateError::Writing("IN.DAT".to_string()))
        );
    }

    #[test]
    fn a_key_that_was_held_is_let_go() {
        let place = Place::new("keys", READER);
        let control = Control::default();
        let mut session = place.session();
        let mut running = session.start("GO").unwrap();
        go(&mut running, 5);
        // The shift key, whose bit is in the work of IOCS.
        let held = |running: &mut Running| running.read(0x80E, 1).unwrap()[0] & 1;
        running.act(InputEvent::Key(0x70));
        running.act(InputEvent::Joystick(0, 1));
        go(&mut running, 5);
        assert_eq!(held(&mut running), 1);
        let state = running.save().unwrap();
        running.load(&state, &control).unwrap();
        go(&mut running, 5);
        assert_eq!(held(&mut running), 0);
        // Who says so holds it again.
        running.load_held(&state, &control).unwrap();
        let (keys, sticks, buttons) = running.held();
        assert_eq!((keys, sticks, buttons), (1 << 0x70, [1, 0], 0));
        go(&mut running, 5);
        assert_eq!(held(&mut running), 1);
    }

    /// `XNR_GAMES` is a folder as an app has it: for each game a folder with
    /// `game.txt` and `disk`. Each is played as its script in `XNR_SCRIPTS`
    /// says, then goes on twice from there.
    #[test]
    #[ignore = "needs games"]
    fn games_go_on_from_a_state() {
        let games = PathBuf::from(std::env::var("XNR_GAMES").unwrap());
        let wanted = std::env::var("XNR_GAME").unwrap();
        for name in wanted.split(',') {
            game(&games.join(name), name);
        }
    }

    fn game(folder: &Path, name: &str) {
        let control = Control::default();
        let text = std::fs::read_to_string(folder.join("game.txt")).unwrap();
        let mut words = text.lines().filter(|line| !line.is_empty());
        let (mut path, mut before, mut line) = (String::new(), Vec::new(), "");
        while let Some(word) = words.next() {
            match word {
                "--path" => path = words.next().unwrap().to_string(),
                "--before" => before.push(words.next().unwrap()),
                _ => line = word,
            }
        }
        let begin = || {
            let drive = HostFolder::new(&folder.join("disk"), false).unwrap();
            let variables = vec![format!("path={path}").into_bytes()];
            let mut session = session_with(vec![Some(drive.into())], variables, 12);
            for line in &before {
                let _ = session.line(line, &mut |_| {});
            }
            session
        };
        let script =
            PathBuf::from(std::env::var("XNR_SCRIPTS").unwrap()).join(format!("{name}.txt"));
        let steps = parse(&std::fs::read_to_string(script).unwrap()).unwrap();
        let mut first = begin();
        let mut running = first.start(line).unwrap();
        for step in steps {
            match step {
                Step::Run(frames) => go(&mut running, frames as u32),
                Step::Event(event) => running.act(event),
                Step::Snap(_) => {}
            }
        }
        // While a file is being written there is none yet.
        let mut waited = 0;
        let state = loop {
            match running.save() {
                Ok(state) => break state,
                Err(error) => {
                    assert!(waited < 600, "{name}: {error}");
                    waited += 1;
                    go(&mut running, 1);
                }
            }
        };
        let on = |running: &mut Running| {
            for _ in 0..10 {
                for held in [0, 1, 0x40, 8] {
                    running.act(InputEvent::Joystick(0, held));
                    go(running, 15);
                }
            }
            (
                running.save().map_err(|error| error.to_string()),
                running.picture(),
            )
        };
        running.load(&state, &control).unwrap();
        let wanted = on(&mut running);
        let began = Instant::now();
        running.load(&state, &control).unwrap();
        let took = began.elapsed();
        assert!(on(&mut running) == wanted, "{name}: the same machine");
        let mut second = begin();
        let mut running = second.start(line).unwrap();
        running.load(&state, &control).unwrap();
        assert!(on(&mut running) == wanted, "{name}: a new machine");
        println!(
            "{name}: {} KB, {waited} frames waited, {took:?} to load, then {:?}",
            state.len() / 1024,
            wanted.0.map(|state| state.len())
        );
    }
}
