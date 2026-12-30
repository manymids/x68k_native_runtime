//! What persons see of a VM while it runs, and who they are.
//!
//! There is one picture, the newest, and the sound of the last half second. Each who
//! looks on takes them when it can, so who is slow misses some and makes neither the
//! machine nor anybody else wait.

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::jobs::lock;
use crate::vm_actor::Vm;

/// Those who look at one VM at one time.
const MOST: usize = 8;

/// Bytes of sound that wait for who is slow: half a second.
const SOUND_WAITS: usize = 62_500 * 4 / 2;

/// The time of a machine that a person plays on.
#[derive(Clone, Copy, Default)]
pub struct Played {
    pub frames: u64,
    /// Frames that came late by a frame or more.
    pub late: u64,
    pub worst: Duration,
}

#[derive(Default)]
struct State {
    /// A message of `xnr play`, and how many there were with it.
    picture: Option<Arc<Vec<u8>>>,
    pictures: u64,
    /// Messages too, the newest last, and how many there were with these.
    sound: VecDeque<Arc<Vec<u8>>>,
    sounds: u64,
    /// Counts what is worth being told at once.
    changes: u64,
    running: bool,
    live: bool,
    played: Played,
    /// How far a recording or a replay is, or null, and how the last replay ended,
    /// or why the last play could not go on.
    tape: Value,
    replay_end: Value,
    viewers: BTreeSet<u64>,
    last_viewer: u64,
    /// Since when nobody looks, or since a play began.
    left: Option<Instant>,
    over: bool,
}

#[derive(Default)]
pub struct Stage {
    state: Mutex<State>,
    changed: Condvar,
}

/// Something new for who looks on.
pub struct Seen {
    /// JSON, if there is a change or nothing came for long.
    pub status: Option<String>,
    pub sound: Vec<Arc<Vec<u8>>>,
    pub picture: Option<Arc<Vec<u8>>>,
}

impl Stage {
    fn change(&self, how: impl FnOnce(&mut State)) {
        let mut state = lock(&self.state);
        how(&mut state);
        state.changes += 1;
        self.changed.notify_all();
    }

    /// What came with a frame. Either may be empty, which is nothing new.
    pub fn show(&self, sound: Vec<u8>, picture: Vec<u8>) {
        if sound.is_empty() && picture.is_empty() {
            return;
        }
        let mut state = lock(&self.state);
        if !picture.is_empty() {
            state.picture = Some(Arc::new(picture));
            state.pictures += 1;
        }
        if !sound.is_empty() {
            state.sound.push_back(Arc::new(sound));
            state.sounds += 1;
            let mut waits: usize = state.sound.iter().map(|one| one.len()).sum();
            while waits > SOUND_WAITS && state.sound.len() > 1 {
                waits -= state.sound.pop_front().map_or(0, |one| one.len());
            }
        }
        self.changed.notify_all();
    }

    pub fn set_running(&self, now: bool) {
        self.change(|state| {
            state.running = now;
            if !now {
                state.picture = None;
            }
        });
    }

    pub fn set_live(&self, now: bool) {
        self.change(|state| {
            state.live = now;
            // What nobody has heard yet is of a time that is over.
            state.sound.clear();
            if now {
                state.played = Played::default();
                state.replay_end = Value::Null;
                state.left = Some(Instant::now());
            }
        });
    }

    pub fn played(&self, played: Played) {
        lock(&self.state).played = played;
    }

    /// Told at once when it begins or ends, and else when something is told.
    pub fn set_tape(&self, now: Value) {
        let mut state = lock(&self.state);
        if state.tape.is_null() != now.is_null() {
            state.changes += 1;
            self.changed.notify_all();
        }
        state.tape = now;
    }

    pub fn replay_ended(&self, how: Value) {
        self.change(|state| state.replay_end = how);
    }

    /// The machine is gone for ever.
    pub fn close(&self) {
        self.change(|state| state.over = true);
    }

    pub fn is_watched(&self) -> bool {
        !lock(&self.state).viewers.is_empty()
    }

    /// How long nobody has looked on.
    pub fn alone(&self) -> Duration {
        let state = lock(&self.state);
        match state.left {
            Some(left) if state.viewers.is_empty() => left.elapsed(),
            _ => Duration::ZERO,
        }
    }

    pub fn has(&self, viewer: u64) -> bool {
        lock(&self.state).viewers.contains(&viewer)
    }

    pub fn enter(self: &Arc<Self>, vm: Weak<Vm>) -> Result<Viewer, String> {
        let mut state = lock(&self.state);
        if state.viewers.len() >= MOST {
            return Err(format!("{MOST} pages already show this vm"));
        }
        state.last_viewer += 1;
        let id = state.last_viewer;
        state.viewers.insert(id);
        Ok(Viewer {
            id,
            stage: Arc::clone(self),
            vm,
            pictures: 0,
            sounds: state.sounds,
            changes: None,
            told: Instant::now(),
        })
    }
}

/// Somebody who looks on. What they hold is let go of when they leave.
pub struct Viewer {
    pub id: u64,
    stage: Arc<Stage>,
    vm: Weak<Vm>,
    pictures: u64,
    sounds: u64,
    changes: Option<u64>,
    told: Instant,
}

impl Viewer {
    /// Waits for something new. The status comes when `limit` is over in any case,
    /// also between pictures. `None` is the end.
    pub fn next(&mut self, limit: Duration) -> Option<Seen> {
        let left = limit.saturating_sub(self.told.elapsed());
        let state = lock(&self.stage.state);
        let nothing = |state: &mut State| {
            !state.over
                && self.changes == Some(state.changes)
                && self.pictures == state.pictures
                && self.sounds == state.sounds
        };
        let (state, _) = self
            .stage
            .changed
            .wait_timeout_while(state, left, nothing)
            .unwrap_or_else(PoisonError::into_inner);
        if state.over {
            return None;
        }
        let told = self.changes != Some(state.changes) || self.told.elapsed() >= limit;
        let picture = match &state.picture {
            Some(picture) if self.pictures != state.pictures => Some(Arc::clone(picture)),
            _ => None,
        };
        // Who has missed some goes on with the newest, or it would stay behind.
        let new = (state.sounds - self.sounds) as usize;
        let kept = state.sound.len();
        let from = kept - if new > kept { kept.min(1) } else { new };
        let sound = state.sound.range(from..).cloned().collect();
        self.sounds = state.sounds;
        self.changes = Some(state.changes);
        self.pictures = state.pictures;
        if told {
            self.told = Instant::now();
        }
        let status = told.then(|| self.status(&state).to_string());
        Some(Seen {
            status,
            sound,
            picture,
        })
    }

    fn status(&self, state: &State) -> Value {
        json!({
            "viewer": self.id,
            "running": state.running,
            "live": state.live,
            "frames": state.played.frames,
            "late": state.played.late,
            "worst_ms": state.played.worst.as_millis() as u64,
            "tape": state.tape,
            "replay_end": state.replay_end,
        })
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        let mut state = lock(&self.stage.state);
        state.viewers.remove(&self.id);
        state.left = Some(Instant::now());
        drop(state);
        if let Some(vm) = self.vm.upgrade() {
            vm.leaves(self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn who_is_slow_sees_the_newest_picture_and_who_comes_late_sees_it_too() {
        let stage = Arc::new(Stage::default());
        let mut first = stage.enter(Weak::new()).unwrap();
        let told = first.next(LONG).unwrap();
        assert!(told.status.unwrap().contains("\"live\":false") && told.picture.is_none());
        for dots in 0..3 {
            stage.show(Vec::new(), vec![dots]);
        }
        let seen = first.next(LONG).unwrap();
        assert_eq!((seen.status, seen.picture), (None, Some(Arc::new(vec![2]))));
        // Nothing new: only that it is still there.
        let quiet = first.next(Duration::from_millis(5)).unwrap();
        assert!(quiet.status.is_some() && quiet.picture.is_none());
        let mut second = stage.enter(Weak::new()).unwrap();
        assert_eq!(*second.next(LONG).unwrap().picture.unwrap(), [2]);

        stage.set_running(false);
        assert!(second.next(LONG).unwrap().picture.is_none());
        let mut others: Vec<_> = (2..MOST)
            .map(|_| stage.enter(Weak::new()).unwrap())
            .collect();
        assert!(stage.enter(Weak::new()).is_err());
        others.push(second);
        assert_eq!(stage.alone(), Duration::ZERO);
        drop(others);
        assert!(stage.is_watched());
        stage.close();
        assert!(first.next(LONG).is_none());
        drop(first);
        assert!(!stage.is_watched());
    }

    #[test]
    fn who_is_slow_hears_the_newest_sound_and_nobody_that_of_before() {
        let stage = Arc::new(Stage::default());
        stage.show(vec![9], Vec::new());
        let mut one = stage.enter(Weak::new()).unwrap();
        assert!(one.next(LONG).unwrap().sound.is_empty());
        let heard = |one: &mut Viewer| -> Vec<u8> {
            let seen = one.next(LONG).unwrap();
            seen.sound.iter().map(|sound| sound[0]).collect()
        };
        stage.show(vec![1], Vec::new());
        stage.show(vec![2], vec![0]);
        assert_eq!(heard(&mut one), [1, 2]);
        // A tenth of a second at a time: more than waits for anybody.
        for tenth in 0..10 {
            stage.show(vec![tenth; SOUND_WAITS / 5], Vec::new());
        }
        assert_eq!(heard(&mut one), [9]);
        for tenth in 0..5 {
            stage.show(vec![tenth; SOUND_WAITS / 5], Vec::new());
        }
        assert_eq!(heard(&mut one), [0, 1, 2, 3, 4]);
        // The play is over, and what was left of it with it.
        stage.show(vec![7], Vec::new());
        stage.set_live(false);
        assert!(heard(&mut one).is_empty());
        stage.show(vec![8], Vec::new());
        assert_eq!(heard(&mut one), [8]);
    }
}
