//! Single virtual clock (TIME-004 / TIME-005, P1 range).
//!
//! Host wall time never enters [`VirtualClock`]. A step is opened once and
//! committed once, so the cycles of that step — whether they came from the
//! CPU or from an HLE cost — cannot be added twice. `Block` is not part of
//! this clock; the first blocking call introduces it later.

/// How a run is allowed to spend virtual time. No policy reads the host clock.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimePolicy {
    /// Interactive default. Device-wait order still has to be respected.
    #[default]
    Accelerated,
    /// Diff and CI default. The event order is the caller's fixed log.
    DeterministicTest,
    /// The calls the host answers take the time they take on the real machine
    /// (TIME-002).
    Fidelity,
}

/// Why the clock refused to move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeError {
    /// [`VirtualClock::stop`] was already requested.
    Stopped,
    /// A step is open. Commit or cancel it before opening another.
    StepOpen,
    /// No step is open, or this id was already committed.
    NotOpen,
    /// The budget was already used up. Time did not move.
    Budget,
}

/// Result of a successful commit that also exhausted the budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockStop {
    /// `cycles` were added and the remaining budget is now zero.
    BudgetExhausted { now: u64 },
}

/// Monotonic virtual time in CPU cycles. One commit moves it at most once.
#[derive(Debug, Clone)]
pub struct VirtualClock {
    policy: TimePolicy,
    now: u64,
    budget_left: u64,
    stopped: bool,
    open: Option<u64>,
    next_id: u64,
}

impl VirtualClock {
    pub fn new(policy: TimePolicy, budget: u64) -> Self {
        Self {
            policy,
            now: 0,
            budget_left: budget,
            stopped: false,
            open: None,
            next_id: 1,
        }
    }

    pub fn policy(&self) -> TimePolicy {
        self.policy
    }

    pub fn now(&self) -> u64 {
        self.now
    }

    pub fn budget_left(&self) -> u64 {
        self.budget_left
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Freeze the clock. Further opens and commits leave `now` unchanged.
    pub fn stop(&mut self) {
        self.stopped = true;
        self.open = None;
    }

    /// Start the only step that may commit. The id is not a second clock.
    pub fn open_step(&mut self) -> Result<u64, ChargeError> {
        if self.stopped {
            return Err(ChargeError::Stopped);
        }
        if self.budget_left == 0 {
            return Err(ChargeError::Budget);
        }
        if self.open.is_some() {
            return Err(ChargeError::StepOpen);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.open = Some(id);
        Ok(id)
    }

    /// Add `cycles` for `id` and close the step. A second commit does not add.
    ///
    /// When the charge is larger than the budget, only the remaining budget is
    /// added and the clock then reports the budget as exhausted.
    pub fn commit(&mut self, id: u64, cycles: u64) -> Result<Option<ClockStop>, ChargeError> {
        if self.stopped {
            return Err(ChargeError::Stopped);
        }
        match self.open {
            Some(open) if open == id => {}
            _ => return Err(ChargeError::NotOpen),
        }
        self.open = None;
        if self.budget_left == 0 {
            return Err(ChargeError::Budget);
        }
        let applied = cycles.min(self.budget_left);
        self.now += applied;
        self.budget_left -= applied;
        if self.budget_left == 0 {
            Ok(Some(ClockStop::BudgetExhausted { now: self.now }))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_increases_once_per_commit_and_stays_monotonic() {
        let mut clock = VirtualClock::new(TimePolicy::DeterministicTest, 100);
        let first = clock.open_step().unwrap();
        assert_eq!(clock.commit(first, 4).unwrap(), None);
        assert_eq!(clock.commit(first, 4), Err(ChargeError::NotOpen));
        assert_eq!(clock.now(), 4);
        let second = clock.open_step().unwrap();
        clock.commit(second, 6).unwrap();
        assert_eq!(clock.now(), 10);
    }

    #[test]
    fn an_open_step_cannot_be_charged_as_both_cpu_and_hle() {
        let mut clock = VirtualClock::new(TimePolicy::Accelerated, 100);
        let id = clock.open_step().unwrap();
        clock.commit(id, 8).unwrap();
        assert_eq!(clock.commit(id, 8), Err(ChargeError::NotOpen));
        assert_eq!(clock.now(), 8);
    }

    #[test]
    fn stop_freezes_time() {
        let mut clock = VirtualClock::new(TimePolicy::Accelerated, 100);
        let id = clock.open_step().unwrap();
        clock.commit(id, 5).unwrap();
        clock.stop();
        assert_eq!(clock.open_step(), Err(ChargeError::Stopped));
        assert_eq!(clock.commit(id, 5), Err(ChargeError::Stopped));
        assert_eq!(clock.now(), 5);
    }

    #[test]
    fn budget_stops_without_passing_the_limit_or_adding_again() {
        let mut clock = VirtualClock::new(TimePolicy::DeterministicTest, 10);
        let id = clock.open_step().unwrap();
        assert_eq!(
            clock.commit(id, 40).unwrap(),
            Some(ClockStop::BudgetExhausted { now: 10 })
        );
        assert_eq!(clock.now(), 10);
        assert_eq!(clock.open_step(), Err(ChargeError::Budget));
        assert_eq!(clock.now(), 10);
    }

    #[test]
    fn policy_does_not_change_the_virtual_advance() {
        for policy in [TimePolicy::Accelerated, TimePolicy::DeterministicTest] {
            let mut clock = VirtualClock::new(policy, 50);
            let id = clock.open_step().unwrap();
            clock.commit(id, 3).unwrap();
            assert_eq!(clock.now(), 3);
        }
    }
}
