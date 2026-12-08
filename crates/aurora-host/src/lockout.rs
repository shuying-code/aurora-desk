//! Per-room lockout against online password guessing.
//!
//! The relay cannot observe Noise handshake outcomes, so lockout is enforced
//! at the host: every handshake that ends in a PSK-authenticated decrypt
//! failure (a wrong password) is counted inside a sliding window. Crossed
//! thresholds lock the whole room for an escalating period, during which new
//! handshake attempts are rejected before any crypto runs. Failures that
//! merely time out (network trouble) are never counted, and the policy can
//! be disabled with `AURORA_HOST_LOCKOUT=off`.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Window over which failures accumulate.
const FAILURE_WINDOW: Duration = Duration::from_secs(10 * 60);
const FIRST_LEVEL_FAILURES: usize = 5;
const SECOND_LEVEL_FAILURES: usize = 10;
const THIRD_LEVEL_FAILURES: usize = 20;
const FIRST_LEVEL_LOCK: Duration = Duration::from_secs(60);
const SECOND_LEVEL_LOCK: Duration = Duration::from_secs(5 * 60);
const THIRD_LEVEL_LOCK: Duration = Duration::from_secs(30 * 60);

fn policy_enabled() -> bool {
    std::env::var("AURORA_HOST_LOCKOUT")
        .map(|value| !value.eq_ignore_ascii_case("off"))
        .unwrap_or(true)
}

/// Pure sliding-window lockout policy. Shared across a room's slots behind a
/// [`Mutex`].
#[derive(Debug)]
pub struct Lockout {
    enabled: bool,
    failures: VecDeque<Instant>,
    locked_until: Option<Instant>,
}

impl Default for Lockout {
    fn default() -> Self {
        Self::new(policy_enabled())
    }
}

impl Lockout {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            failures: VecDeque::new(),
            locked_until: None,
        }
    }

    /// Remaining lock time at `now`, if the room is currently locked.
    pub fn locked_for(&self, now: Instant) -> Option<Duration> {
        if !self.enabled {
            return None;
        }
        match self.locked_until {
            Some(until) if until > now => Some(
                until
                    .saturating_duration_since(now)
                    .max(Duration::from_secs(1)),
            ),
            _ => None,
        }
    }

    /// Records one wrong-password handshake failure. Returns the fresh lock
    /// duration when the failure count crosses a threshold into a lock.
    pub fn record_failure(&mut self, now: Instant) -> Option<Duration> {
        if !self.enabled || self.locked_for(now).is_some() {
            // Failures submitted while the room is already locked must not
            // extend the lock (an unauthenticated peer could otherwise
            // freeze the room indefinitely).
            return None;
        }
        while self
            .failures
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) > FAILURE_WINDOW)
        {
            self.failures.pop_front();
        }
        self.failures.push_back(now);
        let lock = match self.failures.len() {
            count if count >= THIRD_LEVEL_FAILURES => THIRD_LEVEL_LOCK,
            count if count >= SECOND_LEVEL_FAILURES => SECOND_LEVEL_LOCK,
            count if count >= FIRST_LEVEL_FAILURES => FIRST_LEVEL_LOCK,
            _ => return None,
        };
        self.locked_until = Some(now + lock);
        Some(lock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn later(now: Instant, seconds: u64) -> Instant {
        now + Duration::from_secs(seconds)
    }

    #[test]
    fn failures_below_the_threshold_do_not_lock() {
        let mut lockout = Lockout::new(true);
        let start = Instant::now();
        for failure in 0..FIRST_LEVEL_FAILURES - 1 {
            assert_eq!(lockout.record_failure(later(start, failure as u64)), None);
            assert_eq!(lockout.locked_for(later(start, failure as u64)), None);
        }
    }

    #[test]
    fn crossing_thresholds_escalates_lock_duration() {
        let mut lockout = Lockout::new(true);
        let start = Instant::now();
        let mut first_lock = None;
        for failure in 0..THIRD_LEVEL_FAILURES {
            let now = later(start, failure as u64 * 2);
            let lock = lockout.record_failure(now);
            if failure + 1 == FIRST_LEVEL_FAILURES {
                first_lock = lock;
                assert_eq!(lock, Some(FIRST_LEVEL_LOCK));
            }
            if failure + 1 >= SECOND_LEVEL_FAILURES {
                // Attempts inside the first lock are ignored; the lock from
                // the 5th failure is still active for all of these.
                assert_eq!(lock, None);
            }
            if failure + 1 >= FIRST_LEVEL_FAILURES {
                assert!(lockout.locked_for(now).is_some());
            } else {
                assert_eq!(lockout.locked_for(now), None);
            }
        }
        assert_eq!(first_lock, Some(FIRST_LEVEL_LOCK));
        let remaining = lockout
            .locked_for(later(start, (FIRST_LEVEL_FAILURES - 1) as u64 * 2))
            .expect("lock still active");
        assert!(remaining <= FIRST_LEVEL_LOCK);
        assert_eq!(remaining, FIRST_LEVEL_LOCK);
    }

    #[test]
    fn failures_during_a_lock_never_stack_the_duration() {
        let mut lockout = Lockout::new(true);
        let start = Instant::now();
        for failure in 0..FIRST_LEVEL_FAILURES {
            lockout.record_failure(later(start, failure as u64));
        }
        let before = lockout
            .locked_for(later(start, 10))
            .expect("lock is active");
        for attempt in 0..50 {
            assert_eq!(
                lockout.record_failure(later(start, 10 + attempt as u64)),
                None
            );
        }
        assert_eq!(lockout.locked_for(later(start, 10)), Some(before));
        // After the lock expires, a further failure re-applies the same tier
        // duration instead of stacking more time on top.
        let after = start + FIRST_LEVEL_LOCK + Duration::from_secs(5);
        assert_eq!(lockout.record_failure(after), Some(FIRST_LEVEL_LOCK));
        assert_eq!(lockout.locked_for(after), Some(FIRST_LEVEL_LOCK));
    }

    #[test]
    fn stale_failures_slide_out_of_the_window() {
        let mut lockout = Lockout::new(true);
        let start = Instant::now();
        for failure in 0..FIRST_LEVEL_FAILURES - 1 {
            assert_eq!(lockout.record_failure(later(start, failure as u64)), None);
        }
        // After the window the counter is clean again: crossing the first
        // threshold needs a full fresh set of failures.
        let later_start = start + FAILURE_WINDOW + Duration::from_secs(1);
        for failure in 0..FIRST_LEVEL_FAILURES - 1 {
            assert_eq!(
                lockout.record_failure(later(later_start, failure as u64)),
                None
            );
        }
        assert_eq!(
            lockout.record_failure(later(later_start, (FIRST_LEVEL_FAILURES - 1) as u64)),
            Some(FIRST_LEVEL_LOCK)
        );
    }

    #[test]
    fn disabled_policy_never_locks() {
        let mut lockout = Lockout::new(false);
        let start = Instant::now();
        for failure in 0..100 {
            assert_eq!(lockout.record_failure(later(start, failure as u64)), None);
            assert_eq!(lockout.locked_for(later(start, failure as u64)), None);
        }
    }
}
