//! Jobs, and how to cancel what is under way.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use xnr_platform::{JobId, JobRecord, JobStatus};

use crate::events::{Events, Topic};

/// Jobs that are over and can still be asked for.
const FINISHED_KEPT: usize = 256;
/// How often who waits looks whether it was cancelled itself.
pub const LOOK: Duration = Duration::from_millis(50);

/// The job of a person who plays. It is no service that anybody can call.
pub const LIVE: &str = "vm.live";

/// One thread that panicked must not stop the others.
pub fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a call was cancelled. A call that another one made is cancelled
/// together with it.
#[derive(Default)]
pub struct Cancel {
    set: AtomicBool,
    by: Mutex<Option<String>>,
    parent: Option<Arc<Cancel>>,
}

impl Cancel {
    pub fn within(parent: &Arc<Cancel>) -> Arc<Self> {
        Arc::new(Self {
            parent: Some(Arc::clone(parent)),
            ..Self::default()
        })
    }

    pub fn set(&self, by: &str) {
        lock(&self.by).get_or_insert_with(|| by.to_string());
        self.set.store(true, Ordering::SeqCst);
    }

    fn line(&self) -> impl Iterator<Item = &Cancel> {
        std::iter::successors(Some(self), |one| one.parent.as_deref())
    }

    pub fn is_set(&self) -> bool {
        self.line().any(|one| one.set.load(Ordering::SeqCst))
    }

    pub fn by(&self) -> String {
        self.line()
            .find_map(|one| lock(&one.by).clone())
            .unwrap_or_else(|| "the hub".into())
    }

    /// Whether this is `other`, or was called by it.
    pub fn is_within(&self, other: &Cancel) -> bool {
        self.line().any(|one| std::ptr::eq(one, other))
    }
}

pub struct Job {
    pub id: JobId,
    pub cancel: Arc<Cancel>,
    /// There is no way to end some things but to wait for their timeout.
    pub can_cancel: bool,
    record: Mutex<JobRecord>,
    changed: Condvar,
    events: Arc<Events>,
}

impl Job {
    pub fn record(&self) -> JobRecord {
        lock(&self.record).clone()
    }

    /// Whether a person plays with it. Only a person ends that.
    pub fn is_live(&self) -> bool {
        lock(&self.record).service_id.as_str() == LIVE
    }

    pub fn started(&self, now_ms: u64) {
        let mut record = lock(&self.record);
        record.status = JobStatus::Running;
        record.started_at_ms = Some(now_ms);
        drop(record);
        self.events.tell(Topic::Jobs);
    }

    /// How far the VM is.
    pub fn at(&self, body: &Value) {
        let mut record = lock(&self.record);
        record.vm_virtual_cycles = body["vm_virtual_cycles"].as_u64();
        record.vm_frame = body["vm_frame"].as_u64();
    }

    fn finish(&self, status: JobStatus, result: Option<Value>, error: Option<String>, now_ms: u64) {
        let mut record = lock(&self.record);
        record.status = status;
        record.result = result;
        record.error = error;
        record.finished_at_ms = Some(now_ms);
        self.changed.notify_all();
    }

    /// The record when the job is over, or as it is when `limit` is, or when
    /// who asks is cancelled.
    pub fn wait(&self, limit: Option<Duration>, asker: &Cancel) -> JobRecord {
        let began = Instant::now();
        let mut record = lock(&self.record);
        loop {
            let left = limit.map_or(LOOK, |limit| limit.saturating_sub(began.elapsed()));
            if record.status.is_terminal() || left.is_zero() || asker.is_set() {
                return record.clone();
            }
            record = self
                .changed
                .wait_timeout(record, left.min(LOOK))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

#[derive(Default)]
pub struct JobTable {
    events: Arc<Events>,
    jobs: Mutex<Jobs>,
}

#[derive(Default)]
struct Jobs {
    all: HashMap<JobId, Arc<Job>>,
    finished: VecDeque<JobId>,
}

impl JobTable {
    pub fn new(events: Arc<Events>) -> Self {
        Self {
            events,
            jobs: Mutex::default(),
        }
    }

    pub fn add(&self, record: JobRecord, cancel: Arc<Cancel>, can_cancel: bool) -> Arc<Job> {
        let job = Arc::new(Job {
            id: record.job_id.clone(),
            cancel,
            can_cancel,
            record: Mutex::new(record),
            changed: Condvar::new(),
            events: Arc::clone(&self.events),
        });
        lock(&self.jobs)
            .all
            .insert(job.id.clone(), Arc::clone(&job));
        self.events.tell(Topic::Jobs);
        job
    }

    pub fn get(&self, id: &JobId) -> Option<Arc<Job>> {
        lock(&self.jobs).all.get(id).cloned()
    }

    pub fn finish(
        &self,
        job: &Job,
        status: JobStatus,
        result: Option<Value>,
        error: Option<String>,
        now_ms: u64,
    ) {
        job.finish(status, result, error, now_ms);
        let mut jobs = lock(&self.jobs);
        jobs.finished.push_back(job.id.clone());
        if jobs.finished.len() > FINISHED_KEPT {
            if let Some(oldest) = jobs.finished.pop_front() {
                jobs.all.remove(&oldest);
            }
        }
        drop(jobs);
        self.events.tell(Topic::Jobs);
    }

    pub fn cancel_all(&self, by: &str) {
        for job in lock(&self.jobs).all.values() {
            job.cancel.set(by);
        }
    }

    /// Jobs that are not over.
    pub fn under_way(&self) -> usize {
        let jobs = lock(&self.jobs);
        jobs.all.len() - jobs.finished.len()
    }
}

/// Places for things that may only be so many at one time.
pub struct Places {
    free: Mutex<usize>,
    changed: Condvar,
}

pub struct Place<'a>(&'a Places);

impl Places {
    pub fn new(count: usize) -> Self {
        Self {
            free: Mutex::new(count),
            changed: Condvar::new(),
        }
    }

    /// A place, if there is one or `wait` and there comes to be one.
    pub fn take(&self, wait: bool, asker: &Cancel) -> Option<Place<'_>> {
        let mut free = lock(&self.free);
        while *free == 0 {
            if !wait || asker.is_set() {
                return None;
            }
            free = self
                .changed
                .wait_timeout(free, LOOK)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *free -= 1;
        Some(Place(self))
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        *lock(&self.0.free) += 1;
        self.0.changed.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use xnr_platform::{ClockKind, CorrelationId, SemVer, ServiceId, TimeoutSpec};

    use super::*;

    fn record(name: usize) -> JobRecord {
        JobRecord::new_queued(
            JobId::new(format!("job-{name}")).unwrap(),
            ServiceId::new("vm.app.run").unwrap(),
            SemVer::new(1, 0, 0),
            None,
            CorrelationId::new("c").unwrap(),
            TimeoutSpec::new(ClockKind::Real, 1.0).unwrap(),
        )
    }

    #[test]
    fn what_a_cancelled_call_made_is_cancelled_and_nothing_else() {
        let root = Arc::new(Cancel::default());
        let (child, other) = (Cancel::within(&root), Cancel::within(&root));
        let grandchild = Cancel::within(&child);
        child.set("someone");
        assert!(child.is_set() && grandchild.is_set());
        assert!(!root.is_set() && !other.is_set());
        assert_eq!(grandchild.by(), "someone");
        assert!(grandchild.is_within(&root) && !root.is_within(&child));
    }

    #[test]
    fn who_waits_gets_the_end_of_a_job_or_the_time_limit() {
        let table = Arc::new(JobTable::default());
        let job = table.add(record(0), Arc::default(), true);
        let nobody = Cancel::default();
        let early = job.wait(Some(Duration::from_millis(20)), &nobody);
        assert_eq!(early.status, JobStatus::Queued);

        let waiter = {
            let job = Arc::clone(&job);
            std::thread::spawn(move || job.wait(None, &Cancel::default()))
        };
        table.finish(&job, JobStatus::Succeeded, Some(json!({"a": 1})), None, 5);
        let record = waiter.join().unwrap();
        assert_eq!(record.status, JobStatus::Succeeded);
        assert_eq!(record.result, Some(json!({"a": 1})));
    }

    #[test]
    fn only_the_latest_finished_jobs_are_kept_but_all_that_go_on() {
        let table = JobTable::default();
        let on = table.add(record(0), Arc::default(), true);
        for name in 1..=FINISHED_KEPT + 3 {
            let job = table.add(record(name), Arc::default(), true);
            table.finish(&job, JobStatus::Succeeded, None, None, 0);
        }
        assert!(table.get(&on.id).is_some());
        assert_eq!(table.under_way(), 1);
        assert!(table.get(&JobId::new("job-3").unwrap()).is_none());
        assert!(table.get(&JobId::new("job-4").unwrap()).is_some());
    }

    #[test]
    fn a_place_is_free_again_after_its_use() {
        let places = Places::new(1);
        let nobody = Cancel::default();
        let first = places.take(false, &nobody);
        assert!(first.is_some());
        assert!(places.take(false, &nobody).is_none());
        drop(first);
        assert!(places.take(true, &nobody).is_some());
    }
}
