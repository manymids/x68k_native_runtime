//! One thread for each VM, and nobody else speaks to its worker.
//!
//! What moves the time of the machine for long (`vm.app.run`, `vm.run_frames`,
//! `vm.wait_until`) is done in slices of some hundredths of a second. Between
//! them the thread does what else was asked: it shows the screen, takes keys,
//! saves the state, cancels. The slices make no difference to the guest.
//!
//! `vm.act` ([`Act`]) is many calls to the worker, a slice for each. No keys of
//! others come between them.
//!
//! When it is worth going on from where the machine is ([`Actor::autosave`]), that is
//! kept: when a person pauses, when the machine is stopped, and when it has stood
//! still for a while. Never in the middle of a play, as it takes some frames of time.
//!
//! When a person plays ([`Play`]) a slice is one frame, and the next one waits for
//! the clock of the host. What services type or tap then goes at that pace too.
//!
//! What a machine is told can be recorded ([`Actor::record`]), by whom it may be. The
//! worker notes it, and it goes on until a person ends it, another program or state
//! takes the place of this one, or it is full. A replay is a job of its own, or a play
//! that a person ends by doing something. Nothing else is told to the machine then.
//!
//! A guest can call services itself, through `XNRSVC`. Its machine stands still
//! until the answer is there, and so does this thread. That two machines wait for
//! each other for ever is prevented in [`Vm::may_ask`].

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use xnr_platform::{AuditActor, AuditActorKind, CorrelationId, JobStatus, ServiceId, VmId, VmSpec};
use xnr_types::Pace;

use crate::act::{has_key, Plan, Step, Text};
use crate::autosave::{self, About};
use crate::events::{Events, Topic};
use crate::hub::{now_ms, Call, Caller, Hub};
use crate::jobs::{lock, Job, LOOK};
use crate::recordings::{self, Record, Shelf};
use crate::stage::{Played, Stage, Viewer};
use crate::vm_client::{CallError, Drives, VmClient};

type Body = Map<String, Value>;

/// How long a slice should take.
const SLICE: Duration = Duration::from_millis(50);
/// Other things in a row before the program goes on again.
const BETWEEN: usize = 16;
const STOP_WAIT: Duration = Duration::from_secs(5);
/// While a person plays, how long the thread sleeps before it looks for orders.
/// To wait for these with a timeout would be simpler, but Windows ends such a wait
/// only at its next tick, which can be 15 ms late.
const TURN: Duration = Duration::from_millis(1);
/// Nobody plays when nobody has looked on for this long.
const ALONE: Duration = Duration::from_secs(10);
/// A machine that has stood still for this long is saved.
const STILL: Duration = Duration::from_secs(30);

/// What a worker needs to start.
pub struct Setup {
    pub hub: Weak<Hub>,
    pub events: Arc<Events>,
    pub xnr_exe: PathBuf,
    pub spec: VmSpec,
    pub drives: Drives,
    pub out_dir: PathBuf,
    /// Where it is kept where the machine was.
    pub auto_file: PathBuf,
    pub log_file: PathBuf,
    pub recordings: Arc<Shelf>,
    pub call_seconds: u64,
}

/// What moves the time of a VM. There is one at a time.
struct Driver {
    name: String,
    job: Option<Arc<Job>>,
}

struct Shared {
    events: Arc<Events>,
    running: AtomicBool,
    /// The guest waits for a service that it called.
    waits: AtomicBool,
    driver: Mutex<Option<Driver>>,
    stage: Arc<Stage>,
    kept: Mutex<Kept>,
}

/// What there is to go on from.
#[derive(Clone, Default)]
pub struct Kept {
    pub about: Option<About>,
    /// Why what came after it could not be saved, or why it is of no use.
    pub trouble: Option<String>,
}

/// Whether to save a machine before it is stopped.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Or else it is not stopped.
    Must,
    IfItCan,
    No,
}

pub struct Stopped {
    pub was_running: bool,
    /// Whether it can go on from where it was.
    pub saved: bool,
}

impl Driver {
    fn is_live(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.is_live())
    }
}

/// The way to the thread of a VM. The thread ends with it.
pub struct Vm {
    id: VmId,
    shared: Arc<Shared>,
    orders: Sender<Order>,
}

impl Shared {
    fn set_running(&self, now: bool) {
        if self.running.swap(now, Ordering::SeqCst) != now {
            self.stage.set_running(now);
            self.events.tell(Topic::Vms);
        }
    }
}

/// The right to move the time of a VM.
pub struct Wheel(Arc<Shared>);

impl Drop for Wheel {
    fn drop(&mut self) {
        *lock(&self.0.driver) = None;
        self.0.events.tell(Topic::Vms);
    }
}

type Task = Box<dyn FnOnce(&mut Actor) + Send>;

enum Order {
    Do(Task),
    Input(Input),
    Drive(Drive),
    Play(Play),
    /// What persons do, for a machine that somebody plays on.
    Acts(Vec<Value>),
    /// Somebody new looks on.
    Show,
}

/// How a job on a VM ended.
pub struct Ended {
    pub status: JobStatus,
    pub body: Value,
}

impl Vm {
    pub fn start(setup: Setup) -> Arc<Self> {
        let kept = match autosave::read(&setup.auto_file) {
            Ok(about) => Kept {
                about,
                trouble: None,
            },
            Err(why) => Kept {
                about: None,
                trouble: Some(why),
            },
        };
        let shared = Arc::new(Shared {
            events: Arc::clone(&setup.events),
            running: AtomicBool::new(false),
            waits: AtomicBool::new(false),
            driver: Mutex::default(),
            stage: Arc::default(),
            kept: Mutex::new(kept),
        });
        let (orders, taken) = mpsc::channel();
        let id = setup.spec.vm_id.clone();
        let mut actor = Actor {
            setup,
            shared: Arc::clone(&shared),
            client: None,
            closed: false,
            inputs: VecDeque::new(),
            drive: None,
            play: None,
            acts: Vec::new(),
            cycles: 0,
            alive: false,
            unsaved: false,
            moved: None,
            unshown: false,
            shown_at: Instant::now(),
            frame: Duration::from_millis(5),
            taping: None,
            tape: Value::Null,
            replays: false,
        };
        thread::spawn(move || actor.work(&taken));
        Arc::new(Self { id, shared, orders })
    }

    pub fn is_running(&self) -> bool {
        self.shared.running.load(Ordering::SeqCst)
    }

    pub fn kept(&self) -> Kept {
        lock(&self.shared.kept).clone()
    }

    /// Goes on from where the machine was when it was saved last. Who calls has the
    /// wheel.
    pub fn resume(&self, caller: &Caller) -> Result<Value, String> {
        let who = caller.clone();
        self.ask(caller, move |actor| actor.resume(&who))?
    }

    /// Has a person who plays pause, and saves the machine.
    pub fn save(&self, caller: &Caller) -> Result<(), String> {
        self.pause(caller);
        self.ask(caller, Actor::autosave)?
    }

    /// The job that moves the time now.
    pub fn driver(&self) -> Option<String> {
        lock(&self.shared.driver).as_ref().map(|d| d.name.clone())
    }

    /// The right to move the time, or who has it.
    pub fn take_wheel(
        &self,
        caller: &Caller,
        name: &str,
        job: Option<Arc<Job>>,
    ) -> Result<Wheel, String> {
        self.may_ask(caller)?;
        let mut driver = lock(&self.shared.driver);
        if let Some(now) = driver.as_ref() {
            if now.is_live() {
                return Err(format!(
                    "a person plays on vm `{}` in real time; its screen can be read and keys can be sent, and all else goes on when they pause",
                    self.id
                ));
            }
            return Err(format!(
                "vm `{}` is busy with {}; wait for it with job.wait or end it with job.cancel",
                self.id, now.name
            ));
        }
        *driver = Some(Driver {
            name: name.to_string(),
            job,
        });
        drop(driver);
        self.shared.events.tell(Topic::Vms);
        Ok(Wheel(Arc::clone(&self.shared)))
    }

    /// Refuses what could wait for ever: a machine that waits for this call, and
    /// for a machine any other one that waits. Each says that it waits before it
    /// looks at the other, so of two that call each other one is refused.
    fn may_ask(&self, caller: &Caller) -> Result<(), String> {
        if caller.waiting.contains(&self.id) {
            return Err(format!("vm `{}` is waiting for this very call", self.id));
        }
        if !caller.waiting.is_empty() && self.shared.waits.load(Ordering::SeqCst) {
            return Err(format!(
                "vm `{}` is waiting for a service itself; try again",
                self.id
            ));
        }
        Ok(())
    }

    fn order(&self, order: Order) -> Result<(), String> {
        self.orders
            .send(order)
            .map_err(|_| format!("vm `{}` is gone", self.id))
    }

    fn answer<T>(&self, answers: &Receiver<T>, caller: &Caller) -> Result<T, String> {
        loop {
            match answers.recv_timeout(LOOK) {
                Ok(answer) => return Ok(answer),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!("vm `{}` is gone", self.id))
                }
                Err(RecvTimeoutError::Timeout) if caller.cancel.is_set() => {
                    return Err(format!("cancelled by {}", caller.cancel.by()))
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Has the thread do something between two slices, and waits for it.
    pub fn ask<T: Send + 'static>(
        &self,
        caller: &Caller,
        task: impl FnOnce(&mut Actor) -> T + Send + 'static,
    ) -> Result<T, String> {
        self.may_ask(caller)?;
        let (sender, answers) = mpsc::channel();
        self.order(Order::Do(Box::new(move |actor| {
            let _ = sender.send(task(actor));
        })))?;
        self.answer(&answers, caller)
    }

    /// Calls the worker.
    pub fn call(&self, caller: &Caller, method: &str, params: Value) -> Result<Value, String> {
        let (who, method) = (caller.clone(), method.to_string());
        self.ask(caller, move |actor| actor.call(&who, &method, params))?
    }

    pub fn input(&self, caller: &Caller, method: &str, params: Body) -> Result<Value, String> {
        self.may_ask(caller)?;
        let (sender, answers) = mpsc::channel();
        self.order(Order::Input(Input {
            caller: caller.clone(),
            method: method.to_string(),
            params,
            done: Progress::New,
            answer: sender,
        }))?;
        self.answer(&answers, caller)?
    }

    /// Runs a job to its end. Who calls has the wheel. A cancelled job ends by
    /// itself, so there is nothing to look for while this waits.
    pub fn drive(
        &self,
        caller: &Caller,
        job: &Arc<Job>,
        method: &str,
        params: Body,
        limit: Duration,
    ) -> Result<Ended, String> {
        self.may_ask(caller)?;
        let act = match method {
            "vm.act" => Some(Act::new(Plan::new(&params)?)),
            _ => None,
        };
        let (sender, answers) = mpsc::channel();
        self.order(Order::Drive(Drive {
            act,
            caller: caller.clone(),
            job: Arc::clone(job),
            method: method.to_string(),
            params,
            limit,
            began: None,
            frames: 0,
            answer: sender,
        }))?;
        answers
            .recv()
            .map_err(|_| format!("vm `{}` is gone", self.id))?
    }

    /// Whether a person plays on it.
    pub fn is_live(&self) -> bool {
        let driver = lock(&self.shared.driver);
        driver.as_ref().is_some_and(Driver::is_live)
    }

    /// Goes on in real time until the job is cancelled, the program ends or nobody
    /// looks on. Who calls has the wheel.
    pub fn play(
        &self,
        caller: &Caller,
        job: &Arc<Job>,
        begin: Begin,
        limit: Duration,
    ) -> Result<Receiver<Result<Ended, String>>, String> {
        let (answer, answers) = mpsc::channel();
        self.shared.stage.set_live(true);
        self.order(Order::Play(Play {
            caller: caller.clone(),
            job: Arc::clone(job),
            begin,
            limit,
            frames: 0,
            inputs: 0,
            pace: Pace::new(),
            due: Instant::now(),
            answer,
        }))?;
        Ok(answers)
    }

    /// Ends the play, if there is one, and waits for that.
    pub fn pause(&self, caller: &Caller) -> bool {
        let job = {
            let driver = lock(&self.shared.driver);
            let driver = driver.as_ref().filter(|driver| driver.is_live());
            driver.and_then(|driver| driver.job.clone())
        };
        let Some(job) = job else { return false };
        job.cancel.set(&caller.name());
        job.wait(Some(STOP_WAIT), &caller.cancel);
        true
    }

    pub fn watch(self: &Arc<Self>) -> Result<Viewer, String> {
        let viewer = self.shared.stage.enter(Arc::downgrade(self))?;
        self.order(Order::Show)?;
        Ok(viewer)
    }

    /// What somebody who looks on did, as the worker takes it but for who it was.
    pub fn act(&self, viewer: u64, events: Vec<Value>) -> Result<(), String> {
        if !self.is_live() {
            return Err(format!("nobody plays on vm `{}` now", self.id));
        }
        if !self.shared.stage.has(viewer) {
            return Err("who does this does not look on".into());
        }
        let from = Value::from(viewer.to_string());
        let named = events.into_iter().filter_map(|event| match event {
            Value::Array(event) => Some([vec![from.clone()], event].concat().into()),
            _ => None,
        });
        self.order(Order::Acts(named.collect()))
    }

    pub fn leaves(&self, viewer: u64) {
        let _ = self.order(Order::Acts(vec![json!([viewer.to_string(), "gone"])]));
    }

    /// Ends the job that is on the machine, and then its worker.
    pub fn stop(&self, caller: &Caller, keep: Keep) -> Result<Stopped, String> {
        self.may_ask(caller)?;
        let job = lock(&self.shared.driver)
            .as_ref()
            .and_then(|d| d.job.clone());
        if let Some(job) = &job {
            job.cancel.set(&caller.name());
        }
        let stopped = self.ask(caller, move |actor| {
            actor.end_drive_for_stop();
            let result = match keep {
                Keep::No => Ok(()),
                _ => actor.autosave(),
            };
            // One that is lost has nothing more to lose.
            let still = actor.has_worker();
            if let (Keep::Must, Err(why), true) = (keep, result, still) {
                return Err(format!(
                    "vm `{}` still runs, as it can not be saved now ({why}); let it go on for some frames first, or stop it with `force`, and where it is will be lost",
                    actor.setup.spec.vm_id
                ));
            }
            let saved = actor.alive && !actor.unsaved;
            let was_running = actor.end_worker();
            Ok(Stopped { was_running, saved })
        })?;
        if let Some(job) = &job {
            // Until then it has the wheel, and the next job would be refused.
            job.wait(Some(STOP_WAIT), &caller.cancel);
        }
        stopped
    }

    /// Never starts a worker again, unless there is one now. Says whether it is so.
    pub fn close(&self, caller: &Caller) -> Result<bool, String> {
        self.ask(caller, |actor| {
            actor.closed = !actor.has_worker();
            actor.closed
        })
    }
}

/// `vm.act`, and how far it is.
struct Act {
    plan: Plan,
    /// The step that is next, or under way.
    at: usize,
    part: Part,
    stopped_by: String,
    matched_line: Value,
}

/// How far a step is.
#[derive(Clone, Copy)]
enum Part {
    New,
    /// So many characters are typed.
    Typed(usize),
    /// So many frames are left, with something held.
    Holding(u64),
    /// So many frames are left.
    Left(u64),
    Waiting,
}

impl Act {
    fn new(plan: Plan) -> Self {
        Self {
            plan,
            at: 0,
            part: Part::New,
            stopped_by: "steps".into(),
            matched_line: Value::Null,
        }
    }

    /// Goes on to the next step.
    fn next(&mut self) {
        self.at += 1;
        self.part = Part::New;
        self.stopped_by = "steps".into();
        self.matched_line = Value::Null;
    }
}

/// `vm.app.run`, `vm.run_frames`, `vm.wait_until` or `vm.act`.
struct Drive {
    act: Option<Act>,
    caller: Caller,
    job: Arc<Job>,
    method: String,
    params: Body,
    limit: Duration,
    began: Option<Instant>,
    /// Those of keys that were typed meanwhile too.
    frames: u64,
    answer: Sender<Result<Ended, String>>,
}

/// What a person who plays wants first.
pub enum Begin {
    /// To go on with what is there.
    Now,
    Program(String),
    /// The program, with all that is done from its start on.
    Record(String),
    /// What [`recordings::for_worker`] says.
    Replay(Body),
}

/// A person plays.
struct Play {
    caller: Caller,
    job: Arc<Job>,
    begin: Begin,
    /// For what the guest calls in a frame.
    limit: Duration,
    frames: u64,
    inputs: u64,
    pace: Pace,
    /// When the next frame is.
    due: Instant,
    answer: Sender<Result<Ended, String>>,
}

impl Play {
    fn body(&self) -> Value {
        json!({
            "frames_used": self.frames,
            "inputs": self.inputs,
            "late_frames": self.pace.dropped,
            "longest_ms": self.pace.worst.as_millis() as u64,
        })
    }
}

struct Input {
    caller: Caller,
    method: String,
    params: Body,
    done: Progress,
    answer: Sender<Result<Value, String>>,
}

/// What is noted now.
struct Taping {
    folder: PathBuf,
    record: Record,
}

/// How far an input is that takes more than a slice.
enum Progress {
    New,
    Typing {
        left: Vec<char>,
        typed: u64,
        frames: u64,
    },
    Holding {
        left: u64,
        frames: u64,
    },
}

pub struct Actor {
    setup: Setup,
    shared: Arc<Shared>,
    client: Option<VmClient>,
    closed: bool,
    inputs: VecDeque<Input>,
    drive: Option<Drive>,
    /// Never together with a drive: there is one wheel.
    play: Option<Play>,
    /// What persons did since the last frame.
    acts: Vec<Value>,
    /// The time of the machine after the last call.
    cycles: u64,
    /// Whether a program runs that has not ended.
    alive: bool,
    /// The machine has gone on since it was saved.
    unsaved: bool,
    /// When it did so last. `None` when it was tried to save it since then.
    moved: Option<Instant>,
    /// The screen may be another one than those who look on have seen.
    unshown: bool,
    shown_at: Instant,
    /// How long a frame takes to do.
    frame: Duration,
    taping: Option<Taping>,
    /// How far the worker is with a recording or a replay, as it said last.
    tape: Value,
    replays: bool,
}

impl Actor {
    fn work(&mut self, orders: &Receiver<Order>) {
        loop {
            if self.taping.is_some() && self.tape["over"].is_string() {
                let _ = self.end_recording("over");
            }
            if self.drive.is_none() && self.play.is_none() && self.inputs.is_empty() {
                self.show();
                let left = self.moved.filter(|_| self.alive && self.unsaved);
                let order = match left.map(|moved| STILL.saturating_sub(moved.elapsed())) {
                    Some(Duration::ZERO) => {
                        // Why not is in the list of machines.
                        let _ = self.autosave();
                        continue;
                    }
                    Some(left) => match orders.recv_timeout(left) {
                        Err(RecvTimeoutError::Timeout) => continue,
                        order => order.ok(),
                    },
                    None => orders.recv().ok(),
                };
                let Some(order) = order else { break };
                self.take(order);
            }
            let mut gone = false;
            for _ in 0..BETWEEN {
                match orders.try_recv() {
                    Ok(order) => self.take(order),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        gone = true;
                        break;
                    }
                }
            }
            if gone {
                break;
            }
            if let Some(play) = &self.play {
                let ends = play.job.cancel.is_set() || self.shared.stage.alone() >= ALONE;
                let left = play.due.saturating_duration_since(Instant::now());
                if !ends && !left.is_zero() {
                    thread::sleep(left.min(TURN));
                    continue;
                }
                if ends || self.inputs.is_empty() {
                    self.play_slice(ends);
                    continue;
                }
            }
            if let Some(input) = self.inputs.pop_front() {
                self.before_input();
                self.input_slice(input);
                self.keep_pace();
                self.show();
            } else if let Some(drive) = self.drive.take() {
                self.drive_slice(drive);
                if self.shown_at.elapsed() >= SLICE {
                    self.show();
                }
            }
        }
        self.end_worker();
        self.shared.stage.close();
    }

    /// Shows the screen as it is now to those who look on.
    fn show(&mut self) {
        if !self.unshown || self.client.is_none() || !self.shared.stage.is_watched() {
            return;
        }
        // An ARCL server sends no pictures as a worker does; the page shows what
        // vm.screen.capture gives.
        if self.client.as_ref().is_some_and(VmClient::is_arcl) {
            self.unshown = false;
            return;
        }
        let nobody = system_caller();
        // What a service has just done in a play is heard as well.
        let sound = self.play.is_some();
        let ask = json!({"frames": 0, "live": {"picture": true, "sound": sound}});
        // Why not would be told to nobody, and is told by the next call.
        let _ = self.call_live(&nobody, ask);
    }

    /// `vm.run_frames` with `live`, whose picture and sound go to those who look on.
    fn call_live(&mut self, caller: &Caller, params: Value) -> Result<Value, String> {
        let looked = params["live"]["picture"] == true;
        let body = self.call(caller, "vm.run_frames", params)?;
        let shown = self.client.as_mut().map(VmClient::take_body);
        if looked {
            self.unshown = false;
            self.shown_at = Instant::now();
        }
        if let Some(mut sound) = shown {
            let length = body["sound_bytes"].as_u64().unwrap_or(0) as usize;
            let picture = sound.split_off(length.min(sound.len()));
            self.shared.stage.show(sound, picture);
        }
        Ok(body)
    }

    /// The keys that persons pressed come before those of a service, which are in
    /// frames of their own.
    fn before_input(&mut self) {
        let Some(play) = &mut self.play else { return };
        play.pace.went = Instant::now();
        let caller = play.caller.within(play.limit);
        let events = std::mem::take(&mut self.acts);
        play.inputs += events.len() as u64;
        if !events.is_empty() {
            let live = json!({"events": events, "sound": true});
            let _ = self.call_live(&caller, json!({"frames": 0, "live": live}));
        }
    }

    /// Counts the frame that was, and says when the next one is.
    fn keep_pace(&mut self) {
        let Some(play) = &mut self.play else { return };
        let now = Instant::now();
        play.due = now + play.pace.wait(now, self.cycles);
        self.shared.stage.played(Played {
            frames: play.frames,
            late: play.pace.dropped,
            worst: play.pace.worst,
        });
    }

    /// A frame for a person, or the end.
    fn play_slice(&mut self, ends: bool) {
        let Some(mut play) = self.play.take() else {
            return;
        };
        match self.play_on(&mut play, ends) {
            Ok(None) => {
                self.play = Some(play);
                self.keep_pace();
            }
            Ok(Some(ended)) => self.play_ends(&play, Ok(ended), true),
            Err(why) => {
                self.shared.stage.replay_ended(json!({"error": why}));
                self.play_ends(&play, Err(why), false);
            }
        }
    }

    fn play_ends(&mut self, play: &Play, mut result: Result<Ended, String>, save: bool) {
        self.acts.clear();
        if self.client.is_some() {
            // At once: who goes on from here must not find a key that is held.
            let ask = json!({"frames": 0, "live": {"release": true, "picture": true}});
            let _ = self.call_live(&play.caller, ask);
        }
        if self.replays {
            if let Ok(ended) = &mut result {
                let how = self.replay_so_far();
                let reason = ended.body["stop_reason"].clone();
                ended.body["replay"] = how.clone();
                self.shared
                    .stage
                    .replay_ended(json!({"stop_reason": reason, "how": how}));
            }
            self.end_replay(&play.caller);
        }
        self.shared.stage.set_live(false);
        if let (true, Ok(ended)) = (save, &mut result) {
            match self.autosave() {
                Ok(()) => ended.body["saved"] = (self.alive && !self.unsaved).into(),
                Err(why) => ended.body["not_saved"] = why.into(),
            }
        }
        let _ = play.answer.send(result);
    }

    /// Keeps where the machine is, if that is not yet done and a program runs.
    pub fn autosave(&mut self) -> Result<(), String> {
        if !self.alive || !self.unsaved || self.client.is_none() {
            return Ok(());
        }
        self.moved = None;
        let result = self.write_state();
        let mut kept = lock(&self.shared.kept);
        let result = match result {
            Ok(about) => {
                self.unsaved = false;
                kept.about = Some(about);
                kept.trouble = None;
                Ok(())
            }
            Err(why) => {
                kept.trouble = Some(why.clone());
                Err(why)
            }
        };
        drop(kept);
        self.shared.events.tell(Topic::Vms);
        result
    }

    fn write_state(&mut self) -> Result<About, String> {
        let (about, state) = self.state()?;
        autosave::write(&self.setup.auto_file, &about, &state)?;
        Ok(about)
    }

    fn state(&mut self) -> Result<(About, Vec<u8>), String> {
        let body = self.call(&system_caller(), "worker.state", json!({}))?;
        let state = self.client.as_mut().map(VmClient::take_body);
        let state = state.filter(|state| !state.is_empty());
        let state = state.ok_or("the worker gave no state")?;
        let program = body["program"].as_str().ok_or("no program is running")?;
        let time = |name: &str| body[name].as_u64().unwrap_or(0);
        let about = About::new(
            &self.setup.spec,
            program,
            now_ms(),
            time("vm_frame"),
            time("vm_virtual_cycles"),
        );
        Ok((about, state))
    }

    /// Notes from now on what the machine is told, or starts `program` and does so
    /// from there. Whether the caller may ask for that is for the hub to know.
    pub fn record(&mut self, caller: &Caller, program: Option<&str>) -> Result<Value, String> {
        let vm_id = self.setup.spec.vm_id.clone();
        if self.taping.is_some() {
            return Err(format!("vm `{vm_id}` is recorded already"));
        }
        if self.replays {
            return Err(format!("vm `{vm_id}` does a recording again now"));
        }
        if program.is_none() && !self.alive {
            return Err(format!("vm `{vm_id}` runs nothing that could be recorded"));
        }
        let from_state = program.is_none();
        let folder = self.setup.recordings.begin(&vm_id)?;
        let begun = match program {
            Some(path) => self
                .call(caller, "worker.record", json!({"path": path}))
                .map(|body| (path.to_string(), body)),
            None => self.record_scene(caller, &folder),
        };
        let (program, body) = begun.inspect_err(|_| Shelf::give_up(&folder))?;
        let record = Record::new(&self.setup.spec, &program, from_state, now_ms());
        self.taping = Some(Taping { folder, record });
        Ok(body)
    }

    fn record_scene(&mut self, caller: &Caller, folder: &Path) -> Result<(String, Value), String> {
        let (about, state) = self.state()?;
        autosave::write(&folder.join(recordings::START), &about, &state)?;
        let body = self.call(caller, "worker.record", json!({}))?;
        Ok((about.program, body))
    }

    /// Keeps what was noted, for a person to name it. `why` is for the log.
    pub fn end_recording(&mut self, why: &str) -> Result<Value, String> {
        let mut taping = self.taping.take().ok_or("nothing is recorded")?;
        let ended = self
            .call(&system_caller(), "worker.record_end", json!({}))
            .and_then(|mut body| {
                let events = self.client.as_mut().map(VmClient::take_body);
                taping.record.tape = body["tape"].take();
                let events = events.unwrap_or_default();
                Shelf::finish(&taping.folder, &taping.record, &events)
            });
        self.set_tape(Value::Null);
        let result = match ended {
            Ok(()) => Ok(json!({
                "frames": taping.record.frames(),
                "events": taping.record.events(),
                "ended_by": match taping.record.tape["over"].as_str() {
                    Some(over) if over != "asked" => over,
                    _ => why,
                },
            })),
            Err(why) => {
                Shelf::give_up(&taping.folder);
                Err(why)
            }
        };
        self.note_recording(&result);
        result
    }

    fn note_recording(&self, result: &Result<Value, String>) {
        if let Some(hub) = self.setup.hub.upgrade() {
            let caller = system_caller();
            hub.note_recording(
                &caller.actor,
                "recording.end",
                Some(&self.setup.spec.vm_id),
                result,
            );
        }
    }

    fn set_tape(&mut self, now: Value) {
        self.tape = now.clone();
        self.shared.stage.set_tape(now);
    }

    /// Puts the machine where a recording begins, to do the same from there.
    fn start_replay(&mut self, caller: &Caller, asked: &Body) -> Result<Value, String> {
        let before = (self.alive, self.cycles);
        let ask = Value::Object(asked.clone());
        match self.try_call(caller, "worker.replay", ask) {
            Ok(body) => {
                self.replays = true;
                Ok(body)
            }
            Err(error) => {
                // The program may be at its beginning now, where nobody wants it.
                if before != (self.alive, self.cycles) {
                    self.end_worker();
                }
                let why = match error {
                    CallError::Refused(why) | CallError::Lost(why) => why,
                };
                let name = asked["recording"].as_str().unwrap_or_default();
                Err(format!("recording `{name}` can not be done again: {why}"))
            }
        }
    }

    fn replay_so_far(&self) -> Value {
        json!({
            "frame": self.tape["replayed"],
            "frames_recorded": self.tape["of"],
            "same_until_frame": self.tape["same_until"],
            "differs_in": self.tape["differs_in"],
            "state_checked": self.tape["state_checked"],
        })
    }

    /// Nothing stays down of what it held.
    fn end_replay(&mut self, caller: &Caller) {
        self.replays = false;
        if self.client.is_some() {
            let _ = self.call(caller, "worker.replay_end", json!({}));
        }
    }

    /// One slice of `vm.replay`, and the end if that was it.
    fn replay_on(&mut self, drive: &mut Drive) -> Result<Option<Ended>, String> {
        let Some(began) = drive.began else {
            drive.began = Some(Instant::now());
            drive.caller = drive.caller.within(drive.limit);
            drive.job.started(now_ms());
            if !drive.job.cancel.is_set() {
                self.start_replay(&drive.caller, &drive.params)?;
            }
            return Ok(None);
        };
        let cancelled = drive.job.cancel.is_set();
        let (status, reason, mut body) = if cancelled || began.elapsed() >= drive.limit {
            let body = self.call(&drive.caller, "worker.status", json!({}))?;
            match cancelled {
                true => (JobStatus::Cancelled, "cancelled".to_string(), body),
                false => (JobStatus::TimedOut, "time_limit".to_string(), body),
            }
        } else {
            let ask = json!({"frames": self.slice(), "slice_ms": SLICE.as_millis() as u64});
            let body = self.act_part(drive, "vm.run_frames", ask)?;
            match body["stop_reason"].as_str().unwrap_or("") {
                "slice" | "frames" | "time_limit" => return Ok(None),
                reason => (JobStatus::Succeeded, reason.to_string(), body),
            }
        };
        if self.replays {
            if let (Value::Object(body), Value::Object(how)) = (&mut body, self.replay_so_far()) {
                body.extend(how.into_iter().filter(|(_, value)| !value.is_null()));
            }
        }
        body["recording"] = drive.params["recording"].clone();
        body["same"] = (reason != "differs").into();
        body["frames_used"] = drive.frames.into();
        body["stop_reason"] = reason.into();
        if let Some(version) = drive.params.get("recorded_with") {
            body["recorded_with"] = version.clone();
        }
        let who = drive.caller.clone();
        self.end_replay(&who);
        Ok(Some(Ended { status, body }))
    }

    fn resume(&mut self, caller: &Caller) -> Result<Value, String> {
        let vm_id = self.setup.spec.vm_id.clone();
        if self.alive {
            return Err(format!(
                "vm `{vm_id}` runs a program; it goes on with vm.run_frames, or call env.vm.stop first"
            ));
        }
        let refused = |why: String| {
            format!("vm `{vm_id}` can not go on from where it was saved ({why}); the saved state is still there")
        };
        let about = autosave::read(&self.setup.auto_file).map_err(refused)?;
        let about = about.ok_or_else(|| format!("nothing is saved of vm `{vm_id}`"))?;
        about.fits(&self.setup.spec).map_err(refused)?;
        let ask = json!({"path": about.program, "file": self.setup.auto_file});
        let body = match self.try_call(caller, "worker.resume", ask) {
            Ok(body) => body,
            Err(error) => {
                // The program may be at its beginning now, where nobody wants it.
                self.end_worker();
                return Err(refused(match error {
                    CallError::Refused(why) | CallError::Lost(why) => why,
                }));
            }
        };
        self.unsaved = false;
        lock(&self.shared.kept).trouble = None;
        Ok(json!({
            "vm_id": vm_id,
            "running": true,
            "program": about.program,
            "saved_at_ms": about.saved_at_ms,
            "vm_frame": body["vm_frame"],
            "vm_virtual_cycles": body["vm_virtual_cycles"],
            "console": body["console"],
            "untrusted_data": true,
        }))
    }

    fn play_on(&mut self, play: &mut Play, ends: bool) -> Result<Option<Ended>, String> {
        let over = |play: &Play, reason: &str, at: &Value| {
            let mut body = play.body();
            body["stop_reason"] = reason.into();
            for time in ["vm_virtual_cycles", "vm_frame", "end", "exit_code"] {
                if !at[time].is_null() {
                    body[time] = at[time].clone();
                }
            }
            let status = JobStatus::Succeeded;
            Ok(Some(Ended { status, body }))
        };
        if ends {
            let cancelled = play.job.cancel.is_set();
            let reason = if cancelled { "paused" } else { "nobody_looks" };
            let at = match self.client {
                Some(_) => self.call(&play.caller, "worker.status", json!({}))?,
                None => Value::Null,
            };
            return over(play, reason, &at);
        }
        let caller = play.caller.within(play.limit);
        play.pace.went = Instant::now();
        let first = match std::mem::replace(&mut play.begin, Begin::Now) {
            Begin::Now => None,
            Begin::Program(program) => {
                let run = json!({"path": program, "max_frames": 1});
                Some(self.call(&caller, "vm.app.run", run)?)
            }
            Begin::Record(program) => Some(self.record(&caller, Some(&program))?),
            Begin::Replay(asked) => Some(self.start_replay(&caller, &asked)?),
        };
        let body = if let Some(body) = first {
            // It took as long as it took, and the time of the machine is another.
            play.pace.begin_anew();
            play.pace.went = Instant::now();
            body
        } else {
            let events = std::mem::take(&mut self.acts);
            play.inputs += events.len() as u64;
            if self.replays && events.iter().any(is_press) {
                // From here on it is theirs.
                self.end_replay(&caller);
            }
            let picture = self.shared.stage.is_watched();
            let live = json!({"events": events, "picture": picture, "sound": true});
            self.call_live(&caller, json!({"frames": 1, "live": live}))?
        };
        if play.job.record().status == JobStatus::Queued {
            play.job.started(now_ms());
        }
        play.frames += body["frames_used"].as_u64().unwrap_or(0);
        play.job.at(&body);
        if body["state"] == "ended" {
            let reason = body["stop_reason"].as_str().filter(|_| self.replays);
            return over(play, reason.unwrap_or("ended"), &body);
        }
        if self.replays && !matches!(body["stop_reason"].as_str(), None | Some("frames")) {
            let reason = body["stop_reason"].as_str().unwrap_or_default().to_string();
            return over(play, &reason, &body);
        }
        Ok(None)
    }

    fn take(&mut self, order: Order) {
        match order {
            Order::Do(task) => task(self),
            Order::Input(input) if self.drive.as_ref().is_some_and(|d| d.act.is_some()) => {
                let _ = input.answer.send(Err(format!(
                    "vm `{}` is busy with vm.act, and other keys do not come between those of it; wait for it",
                    self.setup.spec.vm_id
                )));
            }
            Order::Input(input) if self.replays || self.waits_for_replay() => {
                let _ = input.answer.send(Err(format!(
                    "vm `{}` does a recording again, and other keys do not come between those of it; wait for the end",
                    self.setup.spec.vm_id
                )));
            }
            Order::Input(input) => self.inputs.push_back(input),
            Order::Drive(drive) => self.drive = Some(drive),
            Order::Play(play) => {
                self.acts.clear();
                self.play = Some(play);
            }
            Order::Acts(acts) if self.play.is_some() => self.acts.extend(acts),
            Order::Acts(_) => {}
            Order::Show => self.unshown = true,
        }
    }

    /// A replay has been asked for, and begins with the next slice.
    fn waits_for_replay(&self) -> bool {
        let drive = self.drive.as_ref().map(|drive| drive.method.as_str());
        let play = self.play.as_ref().map(|play| &play.begin);
        drive == Some("vm.replay") || matches!(play, Some(Begin::Replay(_)))
    }

    pub fn has_worker(&self) -> bool {
        self.client.is_some()
    }

    pub fn end_worker(&mut self) -> bool {
        if self.client.is_some() && self.taping.is_some() {
            // Why not is in the log.
            let _ = self.end_recording("stopped");
        }
        self.replays = false;
        self.set_tape(Value::Null);
        let client = self.client.take();
        (self.alive, self.unsaved) = (false, false);
        self.shared.set_running(false);
        client.map(VmClient::shutdown).is_some()
    }

    fn end_drive_for_stop(&mut self) {
        if let Some(drive) = self.drive.take() {
            let body = json!({"frames_used": drive.frames, "stop_reason": "cancelled"});
            let _ = drive.answer.send(Ok(Ended {
                status: JobStatus::Cancelled,
                body,
            }));
        }
        if let Some(play) = self.play.take() {
            let mut body = play.body();
            body["stop_reason"] = "stopped".into();
            let status = JobStatus::Cancelled;
            self.play_ends(&play, Ok(Ended { status, body }), false);
        }
        for input in self.inputs.drain(..) {
            let _ = input.answer.send(Err("the vm was stopped".into()));
        }
    }

    fn worker(&mut self) -> Result<VmClient, String> {
        if let Some(client) = self.client.take() {
            return Ok(client);
        }
        let setup = &self.setup;
        if self.closed {
            return Err(format!("vm `{}` is gone", setup.spec.vm_id));
        }
        // That of software has its disks since it was made.
        if setup.spec.software.is_none() && setup.spec.arcl().is_none() {
            fs::create_dir_all(&setup.drives.a).map_err(|e| format!("create vm work_dir: {e}"))?;
        }
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&setup.log_file)
            .map_err(|e| format!("open the log of the worker: {e}"))?;
        if let Some(backend) = setup.spec.arcl() {
            return VmClient::spawn_arcl(
                &setup.spec,
                backend,
                &setup.drives.a,
                &setup.out_dir,
                setup.call_seconds,
                log,
            );
        }
        VmClient::spawn(
            &setup.xnr_exe,
            &setup.spec,
            &setup.drives,
            &setup.out_dir,
            setup.call_seconds,
            log,
        )
    }

    /// Calls the worker, which is started if need be. What its guest calls goes
    /// through the hub like any other call.
    fn try_call(
        &mut self,
        caller: &Caller,
        method: &str,
        params: Value,
    ) -> Result<Value, CallError> {
        let starts = params.get("path").is_some() && method.starts_with("worker.");
        let other = starts || matches!(method, "vm.app.run" | "vm.state.load");
        // After these it is not the machine any more that was recorded, or it is not
        // at the beginning of a frame.
        if self.taping.is_some() && (other || method == "vm.step") {
            let _ = self.end_recording(method);
        }
        let mut client = self.worker().map_err(CallError::Refused)?;
        self.shared.set_running(true);
        let vm_id = &self.setup.spec.vm_id;
        let mut guest = caller.clone();
        guest.actor = AuditActor {
            kind: AuditActorKind::GuestXnrsvc,
            id: format!("vm:{vm_id}"),
        };
        guest.waiting.push(vm_id.clone());
        let (hub, shared) = (&self.setup.hub, &self.shared);
        let mut result = client.call_with_xnrsvc(method, params, |service_id, arguments| {
            let hub = hub.upgrade().ok_or("the hub is ending")?;
            let service_id = ServiceId::new(service_id).map_err(|e| e.to_string())?;
            shared.waits.store(true, Ordering::SeqCst);
            let answer = hub.call_service(&guest, Call::new(&service_id, arguments));
            shared.waits.store(false, Ordering::SeqCst);
            answer
        });
        // What was refused can have started, moved or ended a program all the same.
        let told = match &result {
            Err(CallError::Refused(_)) if method != "worker.state" => client
                .call_with_xnrsvc("worker.status", json!({}), |_, _| Err(String::new()))
                .ok(),
            _ => None,
        };
        if let Some(body) = told.as_ref().or(result.as_ref().ok()) {
            let cycles = body["vm_virtual_cycles"].as_u64().unwrap_or(self.cycles);
            if other || cycles != self.cycles {
                self.unsaved = true;
                self.moved = Some(Instant::now());
            }
            self.cycles = cycles;
            self.alive = body["state"] == "paused";
        }
        self.unshown = true;
        // Only a person is told that there is a recording.
        if method != "worker.record_end" {
            let told = result.as_mut().ok().and_then(Value::as_object_mut);
            if let Some(body) = told {
                let tape = body.remove("tape").unwrap_or_default();
                self.set_tape(tape);
            }
        }
        if matches!(result, Err(CallError::Lost(_))) {
            self.replays = false;
            self.set_tape(Value::Null);
            if let Some(taping) = self.taping.take() {
                Shelf::give_up(&taping.folder);
                self.note_recording(&Err("the worker ended, and the recording is lost".into()));
            }
            // The rest of it goes with the client.
            (self.alive, self.unsaved) = (false, false);
            self.shared.set_running(false);
        } else {
            self.client = Some(client);
        }
        result
    }

    pub fn call(&mut self, caller: &Caller, method: &str, params: Value) -> Result<Value, String> {
        self.try_call(caller, method, params)
            .map_err(|e| self.why(e))
    }

    fn why(&self, error: CallError) -> String {
        match error {
            CallError::Refused(why) => why,
            CallError::Lost(why) => format!(
                "vm `{}` was ended and its state is lost: {why}",
                self.setup.spec.vm_id
            ),
        }
    }

    /// Frames for a slice.
    fn slice(&self) -> u64 {
        if self.play.is_some() {
            return 1;
        }
        (SLICE.as_micros() / self.frame.as_micros().max(1)).clamp(1, 600) as u64
    }

    fn took(&mut self, time: Duration, frames: u64) {
        if let Ok(frames @ 1..) = u32::try_from(frames) {
            self.frame = (self.frame + time / frames) / 2;
        }
    }

    fn drive_slice(&mut self, mut drive: Drive) {
        let result = match drive.act.take() {
            Some(mut act) => {
                let result = self.act_on(&mut drive, &mut act);
                drive.act = Some(act);
                result
            }
            None if drive.method == "vm.replay" => {
                let result = self.replay_on(&mut drive);
                if result.is_err() && self.replays {
                    self.end_replay(&drive.caller);
                }
                result
            }
            None => self.drive_on(&mut drive),
        };
        match result {
            Ok(None) => self.drive = Some(drive),
            Ok(Some(ended)) => {
                let _ = drive.answer.send(Ok(ended));
            }
            Err(why) => {
                let _ = drive.answer.send(Err(why));
            }
        }
    }

    /// One slice of `vm.act`, and the end if that was it.
    fn act_on(&mut self, drive: &mut Drive, act: &mut Act) -> Result<Option<Ended>, String> {
        let first = drive.began.is_none();
        let began = *drive.began.get_or_insert_with(Instant::now);
        if first {
            drive.caller = drive.caller.within(drive.limit);
            drive.job.started(now_ms());
            let mark = json!({"start": true, "keys": act.plan.keys()});
            self.call(&drive.caller, "worker.mark", mark)?;
        }
        let ends = if drive.job.cancel.is_set() {
            Some((JobStatus::Cancelled, "cancelled"))
        } else if began.elapsed() >= drive.limit {
            Some((JobStatus::TimedOut, "time_limit"))
        } else {
            None
        };
        if let Some((status, reason)) = ends {
            self.act_lets_go(drive, act)?;
            act.stopped_by = reason.into();
            return self.act_over(drive, act, status).map(Some);
        }
        let done = act.at >= act.plan.steps.len();
        if done || self.act_step(drive, act)? {
            return self.act_over(drive, act, JobStatus::Succeeded).map(Some);
        }
        Ok(None)
    }

    /// A part of a step. Says whether it ends here.
    fn act_step(&mut self, drive: &mut Drive, act: &mut Act) -> Result<bool, String> {
        let left = act.plan.limit.saturating_sub(drive.frames);
        let step = act.plan.steps[act.at].clone();
        let begins = matches!(act.part, Part::New);
        // Keys are pressed only if there is time to let go of them.
        let keys = matches!(step, Step::Type { .. } | Step::Hold { .. });
        if begins && (left == 0 || (keys && step.frames() > left)) {
            act.stopped_by = "limit".into();
            return Ok(true);
        }
        let slice = self.slice();
        let body = match &step {
            Step::Start(program) => {
                let mut run = program.clone();
                // Always as many, so that the same call does the same.
                run.insert("max_frames".into(), 1.into());
                let body = self.act_part(drive, "vm.app.run", Value::Object(run))?;
                act.at += 1;
                body
            }
            Step::Type { text, hold } => {
                let typed = match act.part {
                    Part::Typed(typed) => typed,
                    _ => 0,
                };
                let before_last = text.len() - 1;
                let end = if typed == before_last {
                    // What the program says after the last key is new, but not
                    // the keys that it has shown until then.
                    self.call(&drive.caller, "worker.mark", json!({}))?;
                    text.len()
                } else {
                    let count = (slice / (hold + 1)).max(1) as usize;
                    before_last.min(typed + count)
                };
                let now: String = text[typed..end].iter().collect();
                let ask = json!({"text": now, "frames": hold});
                let body = self.act_part(drive, "vm.input.type", ask)?;
                let typed = typed + body["chars_typed"].as_u64().unwrap_or(0) as usize;
                act.part = Part::Typed(typed);
                if typed == text.len() {
                    act.next();
                }
                body
            }
            Step::Hold {
                method,
                what,
                frames,
            } => {
                let body = match act.part {
                    Part::Holding(0) => {
                        self.act_lets_go(drive, act)?;
                        // For a program that looks once in a frame.
                        let ask = json!({"frames": 1});
                        let body = self.act_part(drive, "vm.run_frames", ask)?;
                        act.next();
                        body
                    }
                    Part::Holding(left) => {
                        let ask = json!({"frames": slice.min(left)});
                        let body = self.act_part(drive, "vm.run_frames", ask)?;
                        let used = body["frames_used"].as_u64().unwrap_or(0);
                        act.part = Part::Holding(left - used.min(left));
                        body
                    }
                    _ => {
                        let mut body = self.call(&drive.caller, "worker.mark", json!({}))?;
                        // From now on they are let go of, whatever comes.
                        act.part = Part::Holding(*frames);
                        for one in what {
                            let mut press = one.clone();
                            press.insert("action".into(), "press".into());
                            body = self.call(&drive.caller, method, Value::Object(press))?;
                        }
                        body
                    }
                };
                if body["state"] == "ended" {
                    self.act_lets_go(drive, act)?;
                }
                body
            }
            Step::Frames(frames) => {
                let to_go = match act.part {
                    Part::Left(to_go) => to_go,
                    _ => *frames,
                };
                let ask = json!({"frames": slice.min(to_go).min(left)});
                let body = self.act_part(drive, "vm.run_frames", ask)?;
                let used = body["frames_used"].as_u64().unwrap_or(0);
                act.part = Part::Left(to_go - used.min(to_go));
                if used >= to_go {
                    act.next();
                }
                body
            }
            Step::Until(any) => {
                let mut ask = json!({
                    "any": any,
                    "max_frames": slice.min(left),
                    "slice_ms": SLICE.as_millis() as u64,
                });
                if !begins {
                    ask["continue"] = true.into();
                }
                act.part = Part::Waiting;
                let body = self.act_part(drive, "vm.wait_until", ask)?;
                if body["matched"] == true {
                    act.next();
                    act.stopped_by = body["stop_reason"].as_str().unwrap_or("").into();
                    act.matched_line = body["matched_line"].clone();
                    return Ok(false);
                }
                body
            }
        };
        if body["state"] == "ended" {
            act.stopped_by = "ended".into();
            return Ok(true);
        }
        let under_way = !matches!(act.part, Part::New);
        if under_way && !keys && drive.frames >= act.plan.limit {
            act.stopped_by = "limit".into();
            return Ok(true);
        }
        Ok(false)
    }

    /// Calls the worker with a part of a step, and counts its frames.
    fn act_part(
        &mut self,
        drive: &mut Drive,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        let asked = Instant::now();
        let body = self.call(&drive.caller, method, params)?;
        let frames = body["frames_used"].as_u64().unwrap_or(0);
        if method != "vm.app.run" {
            self.took(asked.elapsed(), frames);
        }
        drive.frames += frames;
        drive.job.at(&body);
        Ok(body)
    }

    /// Lets go of what a step holds now.
    fn act_lets_go(&mut self, drive: &Drive, act: &Act) -> Result<(), String> {
        let (Part::Holding(_), Some(Step::Hold { method, what, .. })) =
            (act.part, act.plan.steps.get(act.at))
        else {
            return Ok(());
        };
        for one in what {
            let mut release = one.clone();
            release.insert("action".into(), "release".into());
            self.call(&drive.caller, method, Value::Object(release))?;
        }
        Ok(())
    }

    fn act_over(&mut self, drive: &Drive, act: &Act, status: JobStatus) -> Result<Ended, String> {
        let who = &drive.caller;
        let at = self.call(who, "worker.status", json!({}))?;
        let mut body = json!({
            "stopped_by": act.stopped_by,
            "steps": act.plan.given,
            "steps_done": act.at.saturating_sub(act.plan.before).min(act.plan.given),
            "frames_used": drive.frames,
        });
        if !act.matched_line.is_null() {
            body["matched_line"] = act.matched_line.clone();
        }
        for name in ["vm_virtual_cycles", "vm_frame", "state", "end", "exit_code"] {
            if !at[name].is_null() {
                body[name] = at[name].clone();
            }
        }
        if act.plan.text != Text::None {
            let ask = json!({"new": act.plan.text == Text::New});
            body["text"] = self.call(who, "worker.text", ask)?["text"].clone();
        }
        if let Some(picture) = &act.plan.picture {
            // What was done is told, also when there is nothing to see.
            let asked = Value::Object(picture.clone());
            body["picture"] = match self.call(who, "vm.screen.capture", asked) {
                Ok(seen) => json!({
                    "width": seen["width"],
                    "height": seen["height"],
                    "png_base64": seen["png_base64"],
                }),
                Err(why) => json!({"error": why}),
            };
        }
        body["untrusted_data"] = true.into();
        Ok(Ended { status, body })
    }

    /// One slice, and the end if that was it.
    fn drive_on(&mut self, drive: &mut Drive) -> Result<Option<Ended>, String> {
        let first = drive.began.is_none();
        let began = *drive.began.get_or_insert_with(Instant::now);
        if first {
            drive.caller = drive.caller.within(drive.limit);
            drive.job.started(now_ms());
        }
        // `vm.wait_until` ends when it is over and not after some frames.
        let most = match drive.method.as_str() {
            "vm.app.run" => number(&drive.params, "max_frames").unwrap_or(600),
            "vm.run_frames" => number(&drive.params, "frames").unwrap_or(1),
            _ => u64::MAX,
        };
        let cancelled = drive.job.cancel.is_set();
        if first && cancelled {
            return self.over(drive, json!({}), JobStatus::Cancelled, "cancelled");
        }
        let left = most.saturating_sub(drive.frames);
        let late = began.elapsed() >= drive.limit;
        if !first && (left == 0 || cancelled || late) {
            // Keys that were typed took the last frames, or it ends from outside.
            let (status, reason) = match (left, cancelled) {
                (0, _) => (JobStatus::Succeeded, "frames"),
                (_, true) => (JobStatus::Cancelled, "cancelled"),
                _ => (JobStatus::TimedOut, "time_limit"),
            };
            let body = self.call(&drive.caller, "worker.status", json!({}))?;
            return self.over(drive, body, status, reason);
        }

        let frames = self.slice().min(left);
        let mut params = drive.params.clone();
        // That of real time is kept here, that of virtual time by the worker.
        if params.get("timeout").is_some_and(|t| t["clock"] == "real") {
            params.remove("timeout");
        }
        let method = match drive.method.as_str() {
            "vm.app.run" if first => {
                params.insert("max_frames".into(), frames.into());
                "vm.app.run"
            }
            "vm.app.run" | "vm.run_frames" => {
                params.retain(|name, _| name == "timeout");
                params.insert("frames".into(), frames.into());
                "vm.run_frames"
            }
            other => {
                params.insert("max_frames".into(), frames.into());
                other
            }
        };
        // Frames in which a guest calls many services take longer than others.
        params.insert("slice_ms".into(), (SLICE.as_millis() as u64).into());
        if !first {
            params.insert("continue".into(), true.into());
        }
        let asked = Instant::now();
        let body = self.call(&drive.caller, method, Value::Object(params))?;
        let used = body["frames_used"].as_u64().unwrap_or(0);
        if method != "vm.app.run" {
            self.took(asked.elapsed(), used);
        }
        drive.frames += used;
        drive.job.at(&body);
        let reason = body["stop_reason"].as_str().unwrap_or("").to_string();
        let status = match reason.as_str() {
            "slice" => return Ok(None),
            "frames" if drive.frames < most => return Ok(None),
            // A limit of the worker for one slice, which is not that of the job.
            "time_limit" if began.elapsed() < drive.limit => return Ok(None),
            "time_limit" | "virtual_time_limit" => JobStatus::TimedOut,
            _ => JobStatus::Succeeded,
        };
        self.over(drive, body, status, &reason)
    }

    /// The end of a job, as one call without slices would tell it.
    fn over(
        &mut self,
        drive: &Drive,
        mut body: Value,
        status: JobStatus,
        reason: &str,
    ) -> Result<Option<Ended>, String> {
        body["frames_used"] = drive.frames.into();
        body["stop_reason"] = reason.into();
        if drive.method == "vm.wait_until" && body["matched"].is_null() {
            body["matched"] = false.into();
        }
        if drive.method == "vm.app.run" && drive.job.record().vm_frame.is_some() {
            let console = self.call(&drive.caller, "vm.console.read", json!({}))?;
            body["console"] = console["text"].clone();
            body["untrusted_data"] = true.into();
        }
        Ok(Some(Ended { status, body }))
    }

    fn input_slice(&mut self, mut input: Input) {
        let before = self.drive.is_some();
        let result = if input.caller.cancel.is_set() {
            self.let_go(&input);
            Some(Err(format!("cancelled by {}", input.caller.cancel.by())))
        } else {
            match self.input_on(&mut input) {
                Ok(None) => None,
                Ok(Some(body)) => Some(Ok(body)),
                Err(why) => Some(Err(why)),
            }
        };
        debug_assert_eq!(before, self.drive.is_some());
        match result {
            // Before other keys, which would come between those of a word.
            None => self.inputs.push_front(input),
            Some(result) => {
                let _ = input.answer.send(result);
            }
        }
    }

    fn let_go(&mut self, input: &Input) {
        if let Progress::Holding { .. } = input.done {
            let mut release = input.params.clone();
            release.insert("action".into(), "release".into());
            release.remove("frames");
            let _ = self.call(&input.caller, &input.method, Value::Object(release));
        }
    }

    /// Calls the worker with a part of an input, and counts the frames of it.
    fn input_part(
        &mut self,
        input: &Input,
        method: &str,
        params: Value,
    ) -> Result<(Value, u64), String> {
        let asked = Instant::now();
        let body = self.call(&input.caller, method, params)?;
        let frames = body["frames_used"].as_u64().unwrap_or(0);
        self.took(asked.elapsed(), frames);
        if let Some(drive) = &mut self.drive {
            drive.frames += frames;
            drive.job.at(&body);
        }
        if let Some(play) = &mut self.play {
            play.frames += frames;
            play.job.at(&body);
        }
        Ok((body, frames))
    }

    /// A slice of an input, and what came of it if that was all.
    fn input_on(&mut self, input: &mut Input) -> Result<Option<Value>, String> {
        let slice = self.slice();
        let hold = number(&input.params, "frames").unwrap_or(2);
        if matches!(input.done, Progress::New) {
            let text = input.params.get("text").and_then(Value::as_str);
            let taps = input.params.get("action").is_some_and(|a| a == "tap");
            input.done = match text {
                // What has no key is refused by the worker before the first one.
                Some(text) if text.chars().all(has_key) => Progress::Typing {
                    left: text.chars().collect(),
                    typed: 0,
                    frames: 0,
                },
                None if taps && hold > slice => {
                    let mut press = input.params.clone();
                    press.insert("action".into(), "press".into());
                    press.remove("frames");
                    let method = input.method.clone();
                    self.input_part(input, &method, Value::Object(press))?;
                    Progress::Holding {
                        left: hold,
                        frames: 0,
                    }
                }
                _ => {
                    let (method, params) = (input.method.clone(), input.params.clone());
                    let (body, _) = self.input_part(input, &method, Value::Object(params))?;
                    return Ok(Some(body));
                }
            };
        }
        match &input.done {
            Progress::New => Ok(None),
            Progress::Typing {
                left,
                typed,
                frames,
            } => {
                let count = (slice / (hold + 1)).max(1) as usize;
                let now: String = left.iter().take(count).collect();
                let rest: Vec<char> = left.iter().skip(count).copied().collect();
                let (typed, frames) = (*typed, *frames);
                let asked = now.chars().count() as u64;
                let params = json!({"text": now, "frames": hold});
                let (mut body, used) = self.input_part(input, "vm.input.type", params)?;
                let done = body["chars_typed"].as_u64().unwrap_or(0);
                if rest.is_empty() || done < asked || body["state"] == "ended" {
                    body["chars_typed"] = (typed + done).into();
                    body["frames_used"] = (frames + used).into();
                    return Ok(Some(body));
                }
                input.done = Progress::Typing {
                    left: rest,
                    typed: typed + done,
                    frames: frames + used,
                };
                Ok(None)
            }
            Progress::Holding { left, frames } => {
                let (left, frames) = (*left, *frames);
                let ask = json!({"frames": slice.min(left)});
                let (body, used) = self.input_part(input, "vm.run_frames", ask)?;
                let left = left.saturating_sub(used);
                if left > 0 && body["state"] != "ended" {
                    input.done = Progress::Holding {
                        left,
                        frames: frames + used,
                    };
                    return Ok(None);
                }
                self.let_go(input);
                let ask = json!({"frames": 1});
                let (mut body, last) = self.input_part(input, "vm.run_frames", ask)?;
                if let Some(body) = body.as_object_mut() {
                    if body.remove("stop_reason").is_some_and(|why| why == "ended") {
                        body.insert("cut_short".into(), "ended".into());
                    }
                    let given = input.params.iter().map(|(k, v)| (k.clone(), v.clone()));
                    body.extend(given.filter(|(name, _)| name != "frames"));
                    body.insert("frames_used".into(), (frames + used + last).into());
                }
                Ok(Some(body))
            }
        }
    }
}

/// Whether somebody did something, and did not only let go.
fn is_press(event: &Value) -> bool {
    match event[1].as_str() {
        Some("k") => event[3] == true,
        Some("p") => event[3] != 0,
        Some("b") => event[2] != 0,
        what => what == Some("m"),
    }
}

/// Of what nobody asked for.
fn system_caller() -> Caller {
    let id = CorrelationId::new("screen").expect("valid correlation_id");
    Caller::new(AuditActorKind::System, "xnr-hub", id)
}

fn number(params: &Body, name: &str) -> Option<u64> {
    params.get(name).and_then(Value::as_u64)
}
