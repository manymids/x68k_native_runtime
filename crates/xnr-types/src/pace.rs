//! Real time for a machine that a person plays on.

use std::time::{Duration, Instant};

/// Who is this late does not catch up any more.
const LATE: Duration = Duration::from_millis(100);
/// The record names no more moments than this.
const MOMENTS: usize = 500;
/// About how long a picture stays on the screen.
pub const FRAME: Duration = Duration::from_millis(18);

/// Keeps the machine at the pace of the host's clock.
pub struct Pace {
    /// A moment of the host, and the machine's cycles then.
    began: Option<(Instant, u64)>,
    pub late: u64,
    /// The late ones that were late by a frame or more, which can be seen.
    pub dropped: u64,
    /// When the first of those were, from `made` on.
    moments: Vec<Duration>,
    made: Instant,
    pub worst: Duration,
    /// When the host last let the machine go on.
    pub went: Instant,
}

impl Default for Pace {
    fn default() -> Self {
        Self::new()
    }
}

impl Pace {
    pub fn new() -> Self {
        Self {
            began: None,
            late: 0,
            dropped: 0,
            moments: Vec::new(),
            made: Instant::now(),
            worst: Duration::ZERO,
            went: Instant::now(),
        }
    }

    /// How long to wait, `now` that the machine has got to `cycles`.
    pub fn wait(&mut self, now: Instant, cycles: u64) -> Duration {
        let (began, from) = *self.began.get_or_insert((now, cycles));
        let due = began + Duration::from_nanos((cycles - from) * 100);
        self.worst = self.worst.max(now.saturating_duration_since(self.went));
        if now > due {
            self.late += 1;
            if now - due >= FRAME {
                self.dropped += 1;
                if self.moments.len() < MOMENTS {
                    self.moments.push(now.saturating_duration_since(self.made));
                }
            }
            if now - due > LATE {
                self.began = Some((now, cycles));
            }
        }
        due.saturating_duration_since(now)
    }

    /// When frames were late by a frame or more, in seconds.
    /// It stands still, or its time is another one: count from the next frame on.
    pub fn begin_anew(&mut self) {
        self.began = None;
    }

    pub fn is_begun(&self) -> bool {
        self.began.is_some()
    }

    pub fn moments(&self) -> String {
        let moments = self.moments.iter();
        moments
            .map(|moment| format!(" {:.2}", moment.as_secs_f64()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pace_is_that_of_the_machine_and_a_long_delay_is_let_go() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut pace = Pace {
            began: None,
            late: 0,
            dropped: 0,
            moments: Vec::new(),
            made: start,
            worst: Duration::ZERO,
            went: start,
        };
        let ms = Duration::from_millis;
        assert_eq!(pace.wait(at(0), 5_000), ms(0));
        // 20 ms of the machine in 5 ms.
        assert_eq!(pace.wait(at(5), 205_000), ms(15));
        // Late by a little: no wait until that is made up.
        assert_eq!(pace.wait(at(60), 405_000), ms(0));
        assert_eq!(pace.wait(at(61), 805_000), ms(19));
        assert_eq!((pace.late, pace.dropped), (1, 1));
        // Late by much: the clock starts anew.
        assert_eq!(pace.wait(at(500), 1_005_000), ms(0));
        assert_eq!(pace.wait(at(501), 1_205_000), ms(19));
        // Late by less than a frame, which is hardly seen.
        assert_eq!(pace.wait(at(525), 1_225_000), ms(0));
        assert_eq!((pace.late, pace.dropped), (3, 2));
        assert_eq!(pace.moments(), " 0.06 0.50");
    }
}
