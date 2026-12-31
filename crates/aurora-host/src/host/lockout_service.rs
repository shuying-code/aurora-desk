//! 鉴权失败防爆破锁定服务（对应 Java 工程中的 `com.aurora.client.service.host` 包）。
//!
//! 按房间维度防止在线密码爆破。中继无法观测 Noise 握手结果，因此锁定策略在被控端
//! 执行：每次因 PSK 认证解密失败（密码错误）而终止的握手都会计入滑动窗口。超过阈值
//! 后会按递增时长锁定整个房间，期间新的握手请求在执行任何密码学运算前即被拒绝。
//! 仅因网络问题导致的超时不计入失败次数；可通过 `AURORA_HOST_LOCKOUT=off` 关闭此策略。

use std::collections::VecDeque; // 引入模块 std::collections::VecDeque
use std::time::{Duration, Instant}; // 引入模块 std::time::

/// 累计失败次数的时间窗口。
const FAILURE_WINDOW: Duration = Duration::from_secs(10 * 60); // 定义常量 FAILURE_WINDOW
const FIRST_LEVEL_FAILURES: usize = 5; // 定义常量 FIRST_LEVEL_FAILURES
const SECOND_LEVEL_FAILURES: usize = 10; // 定义常量 SECOND_LEVEL_FAILURES
const THIRD_LEVEL_FAILURES: usize = 20; // 定义常量 THIRD_LEVEL_FAILURES
const FIRST_LEVEL_LOCK: Duration = Duration::from_secs(60); // 定义常量 FIRST_LEVEL_LOCK
const SECOND_LEVEL_LOCK: Duration = Duration::from_secs(5 * 60); // 定义常量 SECOND_LEVEL_LOCK
const THIRD_LEVEL_LOCK: Duration = Duration::from_secs(30 * 60); // 定义常量 THIRD_LEVEL_LOCK

fn policy_enabled() -> bool { // 定义函数 policy_enabled
    std::env::var("AURORA_HOST_LOCKOUT") // 字段/参数 std
        .map(|value| !value.eq_ignore_ascii_case("off")) // 映射转换值
        .unwrap_or(true) // 调用方法 unwrap_or
} // 结束代码块

/// 纯滑动窗口锁定策略，通过 [`Mutex`] 在同一房间的各席位间共享。
#[derive(Debug)] // 派生常用特征实现
pub struct Lockout { // 定义结构体 Lockout
    enabled: bool, // 字段/参数 enabled
    failures: VecDeque<Instant>, // 字段/参数 failures
    locked_until: Option<Instant>, // 字段/参数 locked_until
} // 结束代码块

impl Default for Lockout { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self::new(policy_enabled()) // 执行语句
    } // 结束代码块
} // 结束代码块

impl Lockout { // 实现方法或特征
    pub fn new(enabled: bool) -> Self { // 定义公开函数 new
        Self { // 构造或分支 Self
            enabled, // 传入或列举 enabled
            failures: VecDeque::new(), // 字段/参数 failures
            locked_until: None, // 字段/参数 locked_until
        } // 结束代码块
    } // 结束代码块

    /// 若房间当前处于锁定状态，返回截至 `now` 的剩余锁定时间。
    pub fn locked_for(&self, now: Instant) -> Option<Duration> { // 定义公开函数 locked_for
        if !self.enabled { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        match self.locked_until { // 模式匹配分支
            Some(until) if until > now => Some( // 构造有值选项
                until // 执行语句
                    .saturating_duration_since(now) // 调用方法 saturating_duration_since
                    .max(Duration::from_secs(1)), // 调用方法 max
            ), // 结束代码块
            _ => None, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    /// 记录一次密码错误导致的握手失败。当失败次数跨过阈值触发锁定时，返回新的锁定时长。
    pub fn record_failure(&mut self, now: Instant) -> Option<Duration> { // 定义公开函数 record_failure
        if !self.enabled || self.locked_for(now).is_some() { // 条件判断
            // 房间已锁定期间提交的失败尝试不得延长锁定时长（否则未认证对端
            // 可无限期冻结该房间）。
            return None; // 返回结果
        } // 结束代码块
        while self // 条件循环
            .failures // 调用方法 failures
            .front() // 调用方法 front
            .is_some_and(|at| now.saturating_duration_since(*at) > FAILURE_WINDOW) // 调用方法 is_some_and
        { // 开始代码块
            self.failures.pop_front(); // 执行语句
        } // 结束代码块
        self.failures.push_back(now); // 执行语句
        let lock = match self.failures.len() { // 绑定变量 lock
            count if count >= THIRD_LEVEL_FAILURES => THIRD_LEVEL_LOCK, // 匹配分支处理
            count if count >= SECOND_LEVEL_FAILURES => SECOND_LEVEL_LOCK, // 匹配分支处理
            count if count >= FIRST_LEVEL_FAILURES => FIRST_LEVEL_LOCK, // 匹配分支处理
            _ => return None, // 匹配分支处理
        }; // 结束代码块
        self.locked_until = Some(now + lock); // 赋值 self.locked_until
        Some(lock) // 构造有值选项
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    fn later(now: Instant, seconds: u64) -> Instant { // 定义函数 later
        now + Duration::from_secs(seconds) // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn failures_below_the_threshold_do_not_lock() { // 定义函数 failures_below_the_threshold_do_not_lock
        let mut lockout = Lockout::new(true); // 声明可变变量 lockout
        let start = Instant::now(); // 绑定变量 start
        for failure in 0..FIRST_LEVEL_FAILURES - 1 { // 遍历循环
            assert_eq!(lockout.record_failure(later(start, failure as u64)), None); // 断言校验结果
            assert_eq!(lockout.locked_for(later(start, failure as u64)), None); // 断言校验结果
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn crossing_thresholds_escalates_lock_duration() { // 定义函数 crossing_thresholds_escalates_lock_duration
        let mut lockout = Lockout::new(true); // 声明可变变量 lockout
        let start = Instant::now(); // 绑定变量 start
        let mut first_lock = None; // 声明可变变量 first_lock
        for failure in 0..THIRD_LEVEL_FAILURES { // 遍历循环
            let now = later(start, failure as u64 * 2); // 绑定变量 now
            let lock = lockout.record_failure(now); // 绑定变量 lock
            if failure + 1 == FIRST_LEVEL_FAILURES { // 条件判断
                first_lock = lock; // 赋值 first_lock
                assert_eq!(lock, Some(FIRST_LEVEL_LOCK)); // 断言校验结果
            } // 结束代码块
            if failure + 1 >= SECOND_LEVEL_FAILURES { // 条件判断
                // 首次锁定期间的尝试会被忽略；第 5 次失败触发的锁定在此期间仍有效。
                assert_eq!(lock, None); // 断言校验结果
            } // 结束代码块
            if failure + 1 >= FIRST_LEVEL_FAILURES { // 条件判断
                assert!(lockout.locked_for(now).is_some()); // 断言校验结果
            } else { // 否则分支
                assert_eq!(lockout.locked_for(now), None); // 断言校验结果
            } // 结束代码块
        } // 结束代码块
        assert_eq!(first_lock, Some(FIRST_LEVEL_LOCK)); // 断言校验结果
        let remaining = lockout // 绑定变量 remaining
            .locked_for(later(start, (FIRST_LEVEL_FAILURES - 1) as u64 * 2)) // 调用方法 locked_for
            .expect("lock still active"); // 提取结果值
        assert!(remaining <= FIRST_LEVEL_LOCK); // 断言校验结果
        assert_eq!(remaining, FIRST_LEVEL_LOCK); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn failures_during_a_lock_never_stack_the_duration() { // 定义函数 failures_during_a_lock_never_stack_the_duration
        let mut lockout = Lockout::new(true); // 声明可变变量 lockout
        let start = Instant::now(); // 绑定变量 start
        for failure in 0..FIRST_LEVEL_FAILURES { // 遍历循环
            lockout.record_failure(later(start, failure as u64)); // 执行语句
        } // 结束代码块
        let before = lockout // 绑定变量 before
            .locked_for(later(start, 10)) // 调用方法 locked_for
            .expect("lock is active"); // 提取结果值
        for attempt in 0..50 { // 遍历循环
            assert_eq!( // 断言校验结果
                lockout.record_failure(later(start, 10 + attempt as u64)), // 执行语句
                None // 空选项值
            ); // 执行语句
        } // 结束代码块
        assert_eq!(lockout.locked_for(later(start, 10)), Some(before)); // 断言校验结果
        // 锁定过期后，再次失败会重新应用同一档锁定时长，而不会叠加额外时间。
        let after = start + FIRST_LEVEL_LOCK + Duration::from_secs(5); // 绑定变量 after
        assert_eq!(lockout.record_failure(after), Some(FIRST_LEVEL_LOCK)); // 断言校验结果
        assert_eq!(lockout.locked_for(after), Some(FIRST_LEVEL_LOCK)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn stale_failures_slide_out_of_the_window() { // 定义函数 stale_failures_slide_out_of_the_window
        let mut lockout = Lockout::new(true); // 声明可变变量 lockout
        let start = Instant::now(); // 绑定变量 start
        for failure in 0..FIRST_LEVEL_FAILURES - 1 { // 遍历循环
            assert_eq!(lockout.record_failure(later(start, failure as u64)), None); // 断言校验结果
        } // 结束代码块
        // 超过时间窗口后计数已清空：再次触发首档锁定需要重新累计满阈值次数。
        let later_start = start + FAILURE_WINDOW + Duration::from_secs(1); // 绑定变量 later_start
        for failure in 0..FIRST_LEVEL_FAILURES - 1 { // 遍历循环
            assert_eq!( // 断言校验结果
                lockout.record_failure(later(later_start, failure as u64)), // 执行语句
                None // 空选项值
            ); // 执行语句
        } // 结束代码块
        assert_eq!( // 断言校验结果
            lockout.record_failure(later(later_start, (FIRST_LEVEL_FAILURES - 1) as u64)), // 执行语句
            Some(FIRST_LEVEL_LOCK) // 构造有值选项
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn disabled_policy_never_locks() { // 定义函数 disabled_policy_never_locks
        let mut lockout = Lockout::new(false); // 声明可变变量 lockout
        let start = Instant::now(); // 绑定变量 start
        for failure in 0..100 { // 遍历循环
            assert_eq!(lockout.record_failure(later(start, failure as u64)), None); // 断言校验结果
            assert_eq!(lockout.locked_for(later(start, failure as u64)), None); // 断言校验结果
        } // 结束代码块
    } // 结束代码块
} // 结束代码块
