//! What has changed in the hub, for those who show it and do not want to ask
//! again and again.
//!
//! This is no log: who waits learns which topics have changed since it looked,
//! and reads them anew. So nothing is lost, however much happens meanwhile.

use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::jobs::lock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Topic {
    /// Which machines there are, which of them run, and which are busy.
    Vms,
    Jobs,
    /// Services and their lifecycle, and with them the tools of MCP.
    Services,
    /// Something has moved a machine, so its screen can be another one.
    Screens,
    Audit,
    /// What software there is to choose from.
    Software,
    /// What persons did and kept.
    Recordings,
}

impl Topic {
    pub const ALL: [Self; 7] = [
        Self::Vms,
        Self::Jobs,
        Self::Services,
        Self::Screens,
        Self::Audit,
        Self::Software,
        Self::Recordings,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Vms => "vms",
            Self::Jobs => "jobs",
            Self::Services => "services",
            Self::Screens => "screens",
            Self::Audit => "audit",
            Self::Software => "software",
            Self::Recordings => "recordings",
        }
    }
}

pub struct Events {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    now: u64,
    /// When each topic changed last.
    last: [u64; Topic::ALL.len()],
}

impl Default for Events {
    /// To who has seen nothing yet, all is new.
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                now: 1,
                last: [1; Topic::ALL.len()],
            }),
            changed: Condvar::new(),
        }
    }
}

impl Events {
    /// To be called after the change can be seen.
    pub fn tell(&self, topic: Topic) {
        let mut state = lock(&self.state);
        state.now += 1;
        state.last[topic as usize] = state.now;
        self.changed.notify_all();
    }

    /// Those of the topics that changed after the moment `after`, and the moment to
    /// ask from the next time. Waits for a change, but no longer than `limit`.
    pub fn wait(&self, after: u64, topics: &[Topic], limit: Duration) -> (u64, Vec<Topic>) {
        let began = Instant::now();
        let mut state = lock(&self.state);
        loop {
            // A later moment than now is one of another hub.
            let after = if after > state.now { 0 } else { after };
            let changed: Vec<Topic> = topics
                .iter()
                .copied()
                .filter(|topic| state.last[*topic as usize] > after)
                .collect();
            let left = limit.saturating_sub(began.elapsed());
            if !changed.is_empty() || left.is_zero() {
                return (state.now, changed);
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;

    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn who_waits_learns_what_changed_since_it_looked() {
        let events = Arc::new(Events::default());
        let (seen, all) = events.wait(0, &Topic::ALL, LONG);
        assert_eq!(all, Topic::ALL);
        // Nothing has changed, and others say nothing about what was asked for.
        events.tell(Topic::Audit);
        let short = Duration::from_millis(20);
        let (_, none) = events.wait(seen, &[Topic::Vms], short);
        assert_eq!(none, []);

        let waiter = {
            let events = Arc::clone(&events);
            thread::spawn(move || events.wait(seen, &[Topic::Vms, Topic::Jobs], LONG))
        };
        events.tell(Topic::Jobs);
        assert_eq!(waiter.join().unwrap().1, [Topic::Jobs]);
        // What happened between two looks is not lost, and comes once.
        events.tell(Topic::Vms);
        events.tell(Topic::Vms);
        let (now, changed) = events.wait(seen, &Topic::ALL, LONG);
        assert_eq!(changed, [Topic::Vms, Topic::Jobs, Topic::Audit]);
        assert_eq!(events.wait(now, &Topic::ALL, short), (now, vec![]));
        assert_eq!(events.wait(now + 9, &Topic::ALL, LONG).1, Topic::ALL);
    }
}
