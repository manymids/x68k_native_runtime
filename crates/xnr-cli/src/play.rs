//! `xnr play`: a program of the drive for a person. Another program shows the
//! picture and has the keys, and starts this one with pipes.
//!
//! To standard input go lines of an input log, and some more:
//!
//! ```text
//! pause               stand still until `resume`
//! resume
//! save FILE           write the state of the machine, to go on from there later
//! load FILE           go on from there, with the program started as it was then
//! quit                the end of the input does the same
//! ```
//!
//! From standard output come messages, each with 16 bytes before it. All
//! numbers have the low byte first.
//!
//! ```text
//! "XNRP" width:u16 height:u16 frame:u32 length:u32   dots, RGB565, from the top
//! "XNRS" rate:u32 0:u32 length:u32                   sound, 16 bits, left and right
//! "XNRM" 0:u32 0:u32 length:u32                      for a MIDI instrument
//! "XNRT" 0:u32 0:u32 length:u32                      what came of `save` or `load`, UTF-8
//! "XNRE" 0:u32 0:u32 length:u32                      the last one: why it ended, UTF-8
//! ```
//!
//! "XNRT" says `saved`, `loaded`, `not saved: ` or `not loaded: ` and why, which
//! begins with a word that stays the same (`StateError`, or `host` for an error
//! with the file). After `not loaded` the program goes on as it was, but for
//! `lost`, which ends it. `--state FILE` does a `load` before the first frame.
//!
//! "XNRM" comes only with `--midi`. It has one or more messages of MIDI, each
//! whole, and before each its time, a u32 of microseconds of the machine that
//! goes round, and its length, a u16.
//!
//! Sound comes only with `--sound`. It is that of the machine's own time, so
//! there is none while it stands still.
//!
//! A picture that is the same as the one before is not sent. When the reader is
//! slow it misses pictures, and the machine does not wait for it. Sound waits for
//! half a second and is then thrown away. With `--fast` the machine goes as fast
//! as it can and the reader gets everything.

use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use xnr_kernel::{
    play, Control, InputEvent, InputLog, Messages, Picture, Running, ScriptEnd, SoundChange,
    SoundEvent, StateError,
};
use xnr_sound::{Synth, RATE};
use xnr_types::Pace;

use crate::shell::{prepare, refuse, why, TO_PLAY};

pub const USAGE: &str = "usage: xnr play [--fast] [--sound] [--midi] [--state FILE] [--path FOLDERS] [--before LINE]... [--device 'PATH ARGUMENTS']... [--mount B=PATH[:ro|:rw]] [--memory 1-12] [--clock 10-100] [--no-bus-wait] [--time-policy accelerated|fidelity] [--trace FILE] --drive FOLDER|IMAGE [--writable] [--cgrom PATH | --font compat|minimal] NAME [ARGUMENTS]";

/// What comes from standard input.
#[derive(Clone)]
enum Order {
    Event(InputEvent),
    Pause,
    Resume,
    State(StateOrder),
    Quit,
}

#[derive(Clone)]
enum StateOrder {
    Save(PathBuf),
    Load(PathBuf),
}

/// What a line says that is not of an input log.
fn own_order(line: &str) -> Option<Order> {
    match line {
        "pause" => return Some(Order::Pause),
        "resume" => return Some(Order::Resume),
        "quit" => return Some(Order::Quit),
        _ => {}
    }
    let (what, path) = line.split_once(' ')?;
    let path = PathBuf::from(path);
    match what {
        "save" => Some(Order::State(StateOrder::Save(path))),
        "load" => Some(Order::State(StateOrder::Load(path))),
        _ => None,
    }
}

/// No state is larger: it has at most all the memory of the machine.
const LARGEST_STATE: u64 = 64 << 20;

fn save(moment: &Running, path: &Path) -> Result<(), String> {
    let state = moment.save().map_err(|error| error.to_string())?;
    // What is there stays whole until the new one is.
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    let written = fs::File::create(&new).and_then(|mut file| {
        file.write_all(&state)?;
        file.sync_all()
    });
    written
        .and_then(|()| fs::rename(&new, path))
        .map_err(|error| {
            let _ = fs::remove_file(&new);
            format!("host: {error}")
        })
}

fn read_state(path: &Path) -> io::Result<Vec<u8>> {
    let mut state = Vec::new();
    let file = fs::File::open(path)?;
    file.take(LARGEST_STATE).read_to_end(&mut state)?;
    Ok(state)
}

/// Go on from a state, and say so. `Err` has why the machine is of no use any
/// more, and `false` is a state that was not taken.
fn load(moment: &mut Running, path: &Path, slot: &Slot) -> Result<bool, String> {
    let (reason, lost) = match read_state(path) {
        Err(error) => (format!("host: {error}"), false),
        Ok(state) => match moment.load(&state, &Control::default()) {
            Ok(()) => {
                slot.say("loaded");
                return Ok(true);
            }
            Err(error) => (error.to_string(), error == StateError::Lost),
        },
    };
    slot.say(&format!("not loaded: {reason}"));
    if lost {
        Err(reason)
    } else {
        Ok(false)
    }
}

fn orders() -> Receiver<Order> {
    let (sender, orders) = mpsc::channel();
    thread::spawn(move || {
        let mut log = InputLog::default();
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let line = line.trim();
            let order = match (own_order(line), log.line(line)) {
                (Some(order), _) => order,
                (None, Ok(Some(event))) => Order::Event(event),
                (None, Ok(None)) => continue,
                (None, Err(_)) => {
                    note!("xnr: no such input: {line}");
                    continue;
                }
            };
            if sender.send(order).is_err() {
                return;
            }
        }
        let _ = sender.send(Order::Quit);
    });
    orders
}

/// Bytes of sound that may wait: half a second.
const SOUND_WAITS: usize = RATE as usize * 4 / 2;

/// And of messages of MIDI, which are few: this is some minutes of them.
const MIDI_WAITS: usize = 1 << 20;

/// Frames whose sound may wait to be made. With `--fast` the machine is ahead of
/// everything, so there it waits early.
fn frames_ahead(fast: bool) -> usize {
    if fast {
        4
    } else {
        64
    }
}

/// What was done to the sound chips up to a moment of the machine.
type Heard = (Vec<SoundEvent>, u64);

/// What the host wants to hear.
#[derive(Clone, Copy)]
struct Wanted {
    sound: bool,
    midi: bool,
    /// All of it, however long the reader takes.
    all: bool,
}

/// CPU cycles for a byte of MIDI on the wire, and for a microsecond.
const MIDI_BYTE: u64 = 3_200;
const MICROSECOND: u64 = 10;

/// Puts what is for the instrument into records of whole messages.
#[derive(Default)]
struct Score {
    messages: Messages,
    /// When the last message was over.
    over: u64,
}

impl Score {
    /// What an instrument was told before is told again in no time, so it is
    /// given that of the wire here.
    fn write(&mut self, events: &[SoundEvent], out: &mut Vec<u8>) {
        for event in events {
            let SoundChange::Midi(byte) = event.change else {
                continue;
            };
            // Nothing receives here, and an instrument that has heard this once
            // falls silent when it does not come in time.
            let Some(message) = self.messages.take(byte).filter(|one| one != &[0xFE]) else {
                continue;
            };
            let wire = (message.len() as u64 - 1) * MIDI_BYTE;
            self.over = event.at.max(self.over + wire);
            out.extend(((self.over / MICROSECOND) as u32).to_le_bytes());
            out.extend((message.len() as u16).to_le_bytes());
            out.extend(message);
        }
    }
}

/// All notes of all channels end, and the controllers go back.
fn silence(now: u64) -> Vec<SoundEvent> {
    let bytes = (0xB0..=0xBF).flat_map(|status| [status, 120, 0, 123, 0, 121, 0]);
    bytes
        .map(|byte| SoundEvent {
            at: now,
            change: SoundChange::Midi(byte),
        })
        .collect()
}

/// Makes the sound beside the machine. It ends when nothing more can come.
fn sound(slot: &Slot, wanted: Wanted, now: u64, heard: &Receiver<Heard>) {
    let mut synth = Synth::new(now);
    let mut score = Score::default();
    let (mut samples, mut records) = (Vec::new(), Vec::new());
    for (events, until) in heard {
        if wanted.midi {
            score.write(&events, &mut records);
        }
        if wanted.sound {
            synth.play(&events, until, &mut samples);
        }
        if !samples.is_empty() || !records.is_empty() {
            slot.put_sound(&samples, &records, wanted.all);
        }
        samples.clear();
        records.clear();
    }
}

/// The thread that makes the sound, and the way to it.
type Ear = (SyncSender<Heard>, JoinHandle<()>);

/// Hear the machine from now on.
fn ear(moment: &mut Running, slot: &Arc<Slot>, wanted: Wanted) -> Ear {
    moment.listen(true);
    let (slot, now) = (Arc::clone(slot), moment.elapsed());
    let (sender, heard) = mpsc::sync_channel(frames_ahead(wanted.all));
    (
        sender,
        thread::spawn(move || sound(&slot, wanted, now, &heard)),
    )
}

/// The last message goes after all the sound.
fn finish(slot: &Slot, ear: Option<Ear>, said: &str) {
    if let Some((sender, maker)) = ear {
        drop(sender);
        let _ = maker.join();
    }
    slot.put(message(b"XNRE", [0; 4], 0, said.bytes()), true, true);
}

/// The message that waits to be written. A newer picture takes the place of
/// one that is still here.
#[derive(Default)]
struct Slot {
    state: Mutex<Waiting>,
    changed: Condvar,
}

#[derive(Default)]
struct Waiting {
    message: Option<Vec<u8>>,
    /// It goes out before the message.
    sound: Vec<u8>,
    /// Records for the instrument, which go out after the sound.
    midi: Vec<u8>,
    /// What came of `save` and `load`, whole messages. They go out between.
    said: Vec<u8>,
    /// Nothing comes after what is there.
    last: bool,
    /// Nobody reads any more.
    broken: bool,
    missed: u64,
    /// Bytes of sound that were thrown away.
    silenced: usize,
}

impl Slot {
    /// `false` when nobody reads. With `wait` what is there goes out first.
    fn put(&self, message: Vec<u8>, wait: bool, last: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        if wait {
            state = self
                .changed
                .wait_while(state, |state| state.message.is_some() && !state.broken)
                .unwrap();
        }
        state.last = last;
        if state.message.replace(message).is_some() {
            state.missed += 1;
        }
        self.changed.notify_all();
        !state.broken
    }

    fn put_sound(&self, samples: &[[i16; 2]], midi: &[u8], wait: bool) {
        let mut state = self.state.lock().unwrap();
        if wait {
            state = self
                .changed
                .wait_while(state, |state| {
                    (state.sound.len() > SOUND_WAITS || state.midi.len() > MIDI_WAITS)
                        && !state.broken
                })
                .unwrap();
        }
        if state.broken {
            return;
        }
        if !wait && state.sound.len() > SOUND_WAITS {
            state.silenced += state.sound.len();
            state.sound.clear();
        }
        let bytes = samples.iter().flatten().flat_map(|half| half.to_le_bytes());
        state.sound.extend(bytes);
        if state.midi.len() > MIDI_WAITS {
            state.midi.clear();
        }
        state.midi.extend(midi);
        self.changed.notify_all();
    }

    /// Nothing takes the place of this.
    fn say(&self, text: &str) {
        let mut state = self.state.lock().unwrap();
        let said = message(b"XNRT", [0; 4], 0, text.bytes());
        state.said.extend(said);
        self.changed.notify_all();
    }

    fn is_broken(&self) -> bool {
        self.state.lock().unwrap().broken
    }

    fn write_all(&self, out: &mut impl Write) {
        loop {
            let state = self.state.lock().unwrap();
            let mut state = self
                .changed
                .wait_while(state, |state| {
                    state.message.is_none()
                        && state.sound.is_empty()
                        && state.midi.is_empty()
                        && state.said.is_empty()
                })
                .unwrap();
            let sound = std::mem::take(&mut state.sound);
            let midi = std::mem::take(&mut state.midi);
            let said = std::mem::take(&mut state.said);
            let (message, last) = (state.message.take(), state.last);
            self.changed.notify_all();
            drop(state);
            let sound = if sound.is_empty() {
                sound
            } else {
                sound_message(sound.into_iter())
            };
            let midi = if midi.is_empty() {
                midi
            } else {
                self::message(b"XNRM", [0; 4], 0, midi.into_iter())
            };
            let written = out
                .write_all(&sound)
                .and_then(|()| out.write_all(&midi))
                .and_then(|()| out.write_all(&said))
                .and_then(|()| out.write_all(&message.unwrap_or_default()))
                .and_then(|()| out.flush());
            if written.is_err() {
                self.state.lock().unwrap().broken = true;
                self.changed.notify_all();
                return;
            }
            if last {
                return;
            }
        }
    }
}

fn message(kind: &[u8; 4], first: [u8; 4], second: u32, body: impl Iterator<Item = u8>) -> Vec<u8> {
    let mut message = [&kind[..], &first, &second.to_le_bytes(), &[0; 4]].concat();
    message.extend(body);
    let length = (message.len() - 16) as u32;
    message[12..16].copy_from_slice(&length.to_le_bytes());
    message
}

/// `samples` have 16 bits, left and right, the low byte first.
pub fn sound_message(samples: impl Iterator<Item = u8>) -> Vec<u8> {
    message(b"XNRS", RATE.to_le_bytes(), 0, samples)
}

pub fn picture_message(picture: &Picture, frame: u64) -> Vec<u8> {
    let [wide, high] = [picture.width, picture.height].map(|side| (side as u16).to_le_bytes());
    let dots = picture.pixels.iter().flat_map(|dot| dot.to_le_bytes());
    message(
        b"XNRP",
        [wide[0], wide[1], high[0], high[1]],
        frame as u32,
        dots,
    )
}

pub fn play_command(mut args: impl Iterator<Item = String>) -> ExitCode {
    let (mut path, mut before, mut rest) = (None, Vec::new(), Vec::new());
    let (mut fast, mut loud, mut midi, mut first) = (false, false, false, None);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--fast" => fast = true,
            "--sound" => loud = true,
            "--midi" => midi = true,
            "--state" => first = args.next().map(PathBuf::from),
            "--path" => path = args.next(),
            "--before" => before.extend(args.next()),
            // The other options are read later, and these may stand among them.
            "--no-bus-wait" => rest.push(flag),
            "--memory" | "--clock" | "--cpu" | "--local-mem" | "--ext" => {
                rest.extend([flag].into_iter().chain(args.next()))
            }
            _ => {
                rest.push(flag);
                rest.extend(args);
                break;
            }
        }
    }
    let (mut session, line, trace) = match prepare(rest, path, &before, USAGE, TO_PLAY) {
        Ok(made) => made,
        Err(message) => return refuse(&message),
    };
    let slot = Arc::new(Slot::default());
    let writer = {
        let slot = Arc::clone(&slot);
        thread::spawn(move || slot.write_all(&mut io::stdout().lock()))
    };
    let mut orders = Orders {
        coming: orders(),
        kept: None,
    };
    let mut shown = None;
    let (mut frames, mut sent) = (0, 0);
    let mut pace = Pace::new();
    let mut heard: Option<Ear> = None;
    let wanted = Wanted {
        sound: loud,
        midi,
        all: fast,
    };
    // Why the machine is of no use any more.
    let mut lost: Option<String> = None;
    let mut between = |moment: &mut Running| {
        if let Some(path) = first.take() {
            if let Err(reason) = load(moment, &path, &slot) {
                lost = Some(reason);
                return None;
            }
        }
        if loud || midi {
            let (sender, _) = heard.get_or_insert_with(|| ear(moment, &slot, wanted));
            let _ = sender.send((moment.sound(), moment.elapsed()));
        }
        if slot.is_broken() {
            return None;
        }
        let picture = moment.picture();
        if picture != shown {
            if let Some(picture) = &picture {
                sent += 1;
                if !slot.put(picture_message(picture, moment.frames()), fast, false) {
                    return None;
                }
            }
            shown = picture;
        }
        frames += 1;
        if !fast {
            thread::sleep(pace.wait(Instant::now(), moment.elapsed()));
        }
        let events = orders.since_last(&mut pace, &mut |order| match order {
            StateOrder::Save(path) => {
                match save(moment, path) {
                    Ok(()) => slot.say("saved"),
                    Err(error) => slot.say(&format!("not saved: {error}")),
                }
                true
            }
            StateOrder::Load(path) => match load(moment, path, &slot) {
                Ok(false) => true,
                Ok(true) => {
                    shown = None;
                    // Its time is another, so the sound begins anew.
                    if let Some((sender, maker)) = heard.take() {
                        drop(sender);
                        let _ = maker.join();
                        let (sender, maker) = ear(moment, &slot, wanted);
                        let now = moment.elapsed();
                        let _ = sender.send((silence(now), now));
                        heard = Some((sender, maker));
                    }
                    true
                }
                Err(reason) => {
                    lost = Some(reason);
                    false
                }
            },
        });
        pace.went = Instant::now();
        events
    };
    let end = play(&mut session, &line, &Control::default(), &mut between);
    trace.script_end(end.as_ref(), ("told_to_stop", "told to stop"));
    let (said, code) = match &end {
        None if lost.is_some() => (lost.unwrap_or_default(), ExitCode::from(1)),
        None => ("told to stop".to_string(), ExitCode::SUCCESS),
        Some(end @ ScriptEnd::Exited(_)) => (why(end), ExitCode::SUCCESS),
        Some(end) => (why(end), ExitCode::from(1)),
    };
    finish(&slot, heard, &said);
    let _ = writer.join();
    note!("xnr: {said}");
    let state = slot.state.lock().unwrap();
    if state.silenced > 0 {
        note!(
            "xnr: {} ms of sound thrown away",
            state.silenced / (RATE as usize * 4 / 1000)
        );
    }
    note!(
        "xnr: {frames} frames, {sent} pictures, {} not read in time; {} frames late, {} of them by a frame or more, the longest {:.1} ms",
        state.missed,
        pace.late,
        pace.dropped,
        pace.worst.as_secs_f64() * 1000.0
    );
    if pace.dropped > 0 {
        note!("xnr: late by a frame or more at{} (s)", pace.moments());
    }
    trace.finish(code)
}

struct Orders {
    coming: Receiver<Order>,
    /// The first one for the next frame.
    kept: Option<Order>,
}

impl Orders {
    /// What was done since the last frame, or `None` to stop. While it is
    /// paused, wait here. `state` does what is to be done with the state of the
    /// machine, and gives `false` to stop.
    fn since_last(
        &mut self,
        pace: &mut Pace,
        state: &mut dyn FnMut(&StateOrder) -> bool,
    ) -> Option<Vec<InputEvent>> {
        let mut events = Vec::new();
        let mut paused = false;
        loop {
            let order = match self.kept.take() {
                Some(order) => order,
                None if paused => self.coming.recv().ok()?,
                None => match self.coming.try_recv() {
                    Ok(order) => order,
                    Err(TryRecvError::Empty) => return Some(events),
                    Err(TryRecvError::Disconnected) => return None,
                },
            };
            match order {
                Order::Event(event) if !paused && undoes(event, &events) => {
                    self.kept = Some(order);
                    return Some(events);
                }
                Order::Event(event) => events.push(event),
                Order::Pause => {
                    paused = true;
                    pace.begin_anew();
                }
                Order::Resume => paused = false,
                Order::State(order) => {
                    // The keys were for the machine as it was.
                    if matches!(order, StateOrder::Load(_)) {
                        events.clear();
                    }
                    if !state(&order) {
                        return None;
                    }
                    pace.begin_anew();
                }
                Order::Quit => return None,
            }
        }
    }
}

/// Whether a program that looks once a frame would miss one of `events` if this
/// came in the same frame.
pub fn undoes(event: InputEvent, events: &[InputEvent]) -> bool {
    events.iter().any(|before| match (before, event) {
        (InputEvent::Key(before), InputEvent::Key(now)) => before ^ now == 0x80,
        (InputEvent::Joystick(before, _), InputEvent::Joystick(now, _)) => *before == now,
        (InputEvent::Buttons(_), InputEvent::Buttons(_)) => true,
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const EVERYTHING: Wanted = Wanted {
        sound: true,
        midi: true,
        all: true,
    };

    #[test]
    fn messages_of_midi_have_their_time() {
        let at = |at, byte| SoundEvent {
            at,
            change: SoundChange::Midi(byte),
        };
        let mut score = Score::default();
        let mut out = Vec::new();
        let first = [
            at(100, 0x90),
            at(3_300, 60),
            at(5_000, 0xFE),
            at(6_500, 100),
        ];
        score.write(&first, &mut out);
        assert_eq!(out, [0x8A, 2, 0, 0, 3, 0, 0x90, 60, 100]);
        out.clear();
        // Two that come at once take their time, and the time goes round.
        let late = (u64::from(u32::MAX) + 1) * 10;
        for byte in [0xC1, 5, 6] {
            score.write(&[at(late, byte)], &mut out);
        }
        assert_eq!(
            out,
            [0, 0, 0, 0, 2, 0, 0xC1, 5, 0x40, 1, 0, 0, 2, 0, 0xC1, 6]
        );
        out.clear();
        score.write(&silence(late), &mut out);
        assert_eq!(out.len(), 16 * 3 * 9);
    }

    #[test]
    fn a_picture_has_its_size_and_place_before_it() {
        let picture = Picture {
            width: 2,
            height: 1,
            pixels: vec![0x1234, 0xF800],
        };
        let message = picture_message(&picture, 7);
        assert_eq!(message[..4], *b"XNRP");
        assert_eq!(message[4..16], [2, 0, 1, 0, 7, 0, 0, 0, 4, 0, 0, 0]);
        assert_eq!(message[16..], [0x34, 0x12, 0x00, 0xF8]);
    }

    #[test]
    fn sound_goes_before_the_picture_and_all_of_it_before_the_end() {
        let slot = Arc::new(Slot::default());
        slot.put_sound(&[[1, -2], [3, 4]], &[7, 8], false);
        slot.put(message(b"XNRP", [0; 4], 0, [9].into_iter()), false, false);
        let mut written = Vec::new();
        let (sender, heard) = mpsc::sync_channel(100);
        // A tenth of a second at a time, which is a while to make.
        for tenth in 1..=20 {
            sender.send((Vec::new(), tenth * 1_000_000)).unwrap();
        }
        let maker = {
            let slot = Arc::clone(&slot);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                sound(&slot, EVERYTHING, 0, &heard);
            })
        };
        let writer = {
            let slot = Arc::clone(&slot);
            thread::spawn(move || {
                slot.write_all(&mut written);
                written
            })
        };
        finish(&slot, Some((sender, maker)), "over");
        let written = writer.join().unwrap();
        assert_eq!(written[..4], *b"XNRS");
        assert_eq!(written[4..8], 62_500u32.to_le_bytes());
        assert_eq!(written[12..16], 8u32.to_le_bytes());
        assert_eq!(written[16..24], [1, 0, 0xFE, 0xFF, 3, 0, 4, 0]);
        assert_eq!(written[24..28], *b"XNRM");
        assert_eq!(written[40..46], *b"\x07\x08XNRP");
        let (mut at, mut samples) = (59, 0);
        while written[at..at + 4] == *b"XNRS" {
            let length = u32::from_le_bytes(written[at + 12..at + 16].try_into().unwrap());
            samples += length / 4;
            at += 16 + length as usize;
        }
        assert_eq!(samples, 125_000);
        assert_eq!(written[at..at + 4], *b"XNRE");
        assert_eq!(written[at + 16..], *b"over");
    }

    #[test]
    fn sound_that_nobody_reads_is_thrown_away_after_half_a_second() {
        let slot = Slot::default();
        let tenth = [[5, 5]; RATE as usize / 10];
        for _ in 0..100 {
            slot.put_sound(&tenth, &[], false);
            let waits = slot.state.lock().unwrap().sound.len();
            assert!(waits <= SOUND_WAITS + tenth.len() * 4, "{waits}");
        }
        let state = slot.state.lock().unwrap();
        assert_eq!(
            state.silenced + state.sound.len(),
            1_000 * tenth.len() * 4 / 10
        );
        drop(state);
        // With nobody there it does not wait and keeps nothing more.
        slot.state.lock().unwrap().broken = true;
        let before = slot.state.lock().unwrap().sound.len();
        for wait in [false, true] {
            for _ in 0..10 {
                slot.put_sound(&tenth, &[], wait);
            }
        }
        assert_eq!(slot.state.lock().unwrap().sound.len(), before);
    }

    #[test]
    fn a_reader_that_goes_away_is_noticed() {
        struct Gone;
        impl Write for Gone {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let slot = Slot::default();
        slot.put_sound(&[[1, 1]], &[], true);
        assert!(!slot.is_broken());
        slot.write_all(&mut Gone);
        assert!(slot.is_broken());
    }

    #[test]
    fn a_short_press_lasts_for_a_frame_and_a_pause_waits() {
        let (sender, coming) = mpsc::channel();
        let mut orders = Orders { coming, kept: None };
        let mut pace = Pace::new();
        pace.wait(Instant::now(), 0);
        let (press, release) = (InputEvent::Key(0x35), InputEvent::Key(0xB5));
        let (held, free) = (InputEvent::Joystick(0, 1), InputEvent::Joystick(0, 0));
        for event in [press, held, free, release] {
            sender.send(Order::Event(event)).unwrap();
        }
        assert_eq!(
            orders.since_last(&mut pace, &mut |_| true),
            Some(vec![press, held])
        );
        assert_eq!(
            orders.since_last(&mut pace, &mut |_| true),
            Some(vec![free, release])
        );
        assert_eq!(orders.since_last(&mut pace, &mut |_| true), Some(vec![]));
        assert!(pace.is_begun());
        for order in [
            Order::Pause,
            Order::Event(press),
            Order::Resume,
            Order::Quit,
        ] {
            sender.send(order).unwrap();
        }
        assert_eq!(orders.since_last(&mut pace, &mut |_| true), None);
        assert!(!pace.is_begun());
    }

    /// Keys from before a `load` are not for the machine it brings. A state is
    /// also written while it is paused.
    #[test]
    fn a_state_is_taken_between_the_keys() {
        let (sender, coming) = mpsc::channel();
        let mut orders = Orders { coming, kept: None };
        let mut pace = Pace::new();
        let key = |code| Order::Event(InputEvent::Key(code));
        let path = PathBuf::from("a b");
        for order in [
            key(1),
            Order::State(StateOrder::Save(path.clone())),
            key(2),
            Order::State(StateOrder::Load(path)),
            key(3),
            Order::Pause,
            Order::State(StateOrder::Save("c".into())),
            Order::Resume,
        ] {
            sender.send(order).unwrap();
        }
        pace.wait(Instant::now(), 0);
        let mut seen = Vec::new();
        let events = orders.since_last(&mut pace, &mut |order| {
            seen.push(match order {
                StateOrder::Save(path) => format!("save {}", path.display()),
                StateOrder::Load(path) => format!("load {}", path.display()),
            });
            true
        });
        assert_eq!(events, Some(vec![InputEvent::Key(3)]));
        assert_eq!(seen, ["save a b", "load a b", "save c"]);
        assert!(!pace.is_begun());
        sender
            .send(Order::State(StateOrder::Load("lost".into())))
            .unwrap();
        assert_eq!(orders.since_last(&mut pace, &mut |_| false), None);
    }

    #[test]
    fn a_new_picture_takes_the_place_of_one_not_read() {
        let slot = Slot::default();
        assert!(slot.put(vec![1], false, false));
        assert!(slot.put(vec![2], false, false));
        let state = slot.state.lock().unwrap();
        assert_eq!(
            (state.message.as_deref(), state.missed),
            (Some(&[2][..]), 1)
        );
    }
}
