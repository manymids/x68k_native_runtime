//! What one run may use, and who may end it (SVC-003, OBS-003).
//!
//! The host counts; nothing of this is in guest RAM.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::run::{RunError, OUTPUT_LIMIT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Instructions.
    pub steps: u64,
    /// Virtual CPU cycles, those of waits included.
    pub cycles: u64,
    /// Bytes to the console.
    pub output: usize,
    /// Bytes to files, each write counted.
    pub written: u64,
    /// Calls that make a file, empty one, or make a folder.
    pub created: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            steps: 500_000_000,
            cycles: u64::MAX,
            output: OUTPUT_LIMIT,
            written: 1 << 30,
            created: 100_000,
        }
    }
}

/// The limits of a run, its end by the host's clock, and a flag that anyone
/// may set to end it.
#[derive(Debug, Clone, Default)]
pub struct Control {
    pub limits: Limits,
    pub deadline: Option<Instant>,
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Control {
    /// Asked after each call, every so many instructions between, and inside a
    /// call that shows text.
    pub(crate) fn ended(&self) -> Option<RunError> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Some(RunError::Cancelled);
        }
        let late = self.deadline.is_some_and(|end| Instant::now() >= end);
        late.then_some(RunError::Late)
    }
}

/// What a run used, whether it ended well or not.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub steps: u64,
    pub cycles: u64,
    pub output: u64,
    pub written: u64,
    pub created: u64,
}

/// What is left of the limits on files.
#[derive(Debug)]
pub(crate) struct Allowance {
    limits: Limits,
    pub written: u64,
    pub created: u64,
    /// Something was asked for that is over a limit, and was not done.
    pub over: bool,
}

impl Allowance {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            written: 0,
            created: 0,
            over: false,
        }
    }

    /// Whether so many bytes may be written.
    pub fn write(&mut self, bytes: usize) -> bool {
        Self::take(
            &mut self.written,
            bytes as u64,
            self.limits.written,
            &mut self.over,
        )
    }

    /// Whether one more thing may be made.
    pub fn create(&mut self) -> bool {
        Self::take(&mut self.created, 1, self.limits.created, &mut self.over)
    }

    fn take(used: &mut u64, more: u64, limit: u64, over: &mut bool) -> bool {
        let sum = used.saturating_add(more);
        if sum > limit {
            *over = true;
            return false;
        }
        *used = sum;
        true
    }
}
