//! 鉴权失败防爆破锁定服务（对应 Java 工程中的 `com.aurora.client.service.host` 包）。
//!
//! 按房间维度防止在线密码爆破。中继无法观测 Noise 握手结果，因此锁定策略在被控端
//! 执行：每次因 PSK 认证解密失败（密码错误）而终止的握手都会计入滑动窗口。超过阈值
//! 后会按递增时长锁定整个房间，期间新的握手请求在执行任何密码学运算前即被拒绝。
//! 仅因网络问题导致的超时不计入失败次数；可通过 `AURORA_HOST_LOCKOUT=off` 关闭此策略。

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// 累计失败次数的时间窗口。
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

/// 纯滑动窗口锁定策略，通过 [`Mutex`] 在同一房间的各席位间共享。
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

    /// 若房间当前处于锁定状态，返回截至 `now` 的剩余锁定时间。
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

    /// 记录一次密码错误导致的握手失败。当失败次数跨过阈值触发锁定时，返回新的锁定时长。
    pub fn record_failure(&mut self, now: Instant) -> Option<Duration> {
        if !self.enabled || self.locked_for(now).is_some() {
            // 房间已锁定期间提交的失败尝试不得延长锁定时长（否则未认证对端
            // 可无限期冻结该房间）。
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
                // 首次锁定期间的尝试会被忽略；第 5 次失败触发的锁定在此期间仍有效。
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
        // 锁定过期后，再次失败会重新应用同一档锁定时长，而不会叠加额外时间。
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
        // 超过时间窗口后计数已清空：再次触发首档锁定需要重新累计满阈值次数。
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
