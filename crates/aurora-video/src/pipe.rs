//! FFmpeg 子进程异步读写管道封装（对应 Java 工程中的 `infrastructure.video` 层）。

use std::{ // 引入模块 std::
    io::{self, BufReader, BufWriter, Read, Write}, // 字段/参数 io
    process::{Child, Command, Stdio}, // 字段/参数 process
    sync::{mpsc, Mutex}, // 字段/参数 sync
    thread, // 传入或列举 thread
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use anyhow::{anyhow, Context, Result}; // 引入模块 anyhow::

use aurora_client_core::config::{ // 引入模块 aurora_client_core::config::
    FRAME_TIMEOUT, PREROLL_DRAIN, STARTUP_PRIME_WAIT, START_TIMEOUT, STEADY_PRIME_WAIT, // 构造或分支 FRAME_TIMEOUT
}; // 结束代码块

const MAX_STUCK_FFMPEG_TRACKED: usize = 8; // 定义常量 MAX_STUCK_FFMPEG_TRACKED
const MAX_STUCK_BEFORE_BLOCK: usize = 2; // 定义常量 MAX_STUCK_BEFORE_BLOCK
const GRACEFUL_EOF_TIMEOUT: Duration = Duration::from_millis(800); // 定义常量 GRACEFUL_EOF_TIMEOUT
const FORCE_KILL_TIMEOUT: Duration = Duration::from_secs(2); // 定义常量 FORCE_KILL_TIMEOUT

trait Reapable { // 定义特征 Reapable
    fn pid(&self) -> u32; // 定义函数 pid
    fn is_exited(&mut self) -> bool; // 定义函数 is_exited
} // 结束代码块

impl Reapable for Child { // 实现方法或特征
    fn pid(&self) -> u32 { // 定义函数 pid
        self.id() // 调用 id
    } // 结束代码块

    fn is_exited(&mut self) -> bool { // 定义函数 is_exited
        !matches!(self.try_wait(), Ok(None)) // 执行语句
    } // 结束代码块
} // 结束代码块

struct StuckFfmpegTracker<T> { // 定义结构体 StuckFfmpegTracker
    entries: Vec<T>, // 字段/参数 entries
} // 结束代码块

impl<T: Reapable> StuckFfmpegTracker<T> { // 实现方法或特征
    const fn new() -> Self { // 定义常量 fn
        Self { // 构造或分支 Self
            entries: Vec::new(), // 字段/参数 entries
        } // 结束代码块
    } // 结束代码块

    fn reap(&mut self) { // 定义函数 reap
        self.entries.retain_mut(|item| !item.is_exited()); // 执行语句
    } // 结束代码块

    fn record(&mut self, child: T) { // 定义函数 record
        self.reap(); // 调用 reap
        if self.entries.len() >= MAX_STUCK_FFMPEG_TRACKED { // 条件判断
            self.entries.remove(0); // 执行语句
        } // 结束代码块
        self.entries.push(child); // 执行语句
    } // 结束代码块

    fn check_can_spawn(&mut self) -> Result<()> { // 定义函数 check_can_spawn
        self.reap(); // 调用 reap
        if self.entries.len() < MAX_STUCK_BEFORE_BLOCK { // 条件判断
            return Ok(()); // 返回结果
        } // 结束代码块
        let pids = self // 绑定变量 pids
            .entries // 调用方法 entries
            .iter() // 调用方法 iter
            .map(|c| c.pid().to_string()) // 映射转换值
            .collect::<Vec<_>>() // 收集为集合
            .join(", "); // 调用方法 join
        Err(anyhow!( // 返回错误结果
            "检测到 {} 个 FFmpeg 子进程未能退出（PID: {pids}），疑似显卡驱动异常；\
             已暂停新建视频编码管线，回退 JPEG 模式以防僵尸进程堆积", // 执行语句
            self.entries.len() // 执行语句
        )) // 执行语句
    } // 结束代码块
} // 结束代码块

static STUCK_FFMPEG: Mutex<StuckFfmpegTracker<Child>> = Mutex::new(StuckFfmpegTracker::new()); // 定义静态变量 STUCK_FFMPEG

fn check_can_spawn_ffmpeg() -> Result<()> { // 定义函数 check_can_spawn_ffmpeg
    if let Ok(mut tracker) = STUCK_FFMPEG.lock() { // 模式匹配条件分支
        tracker.check_can_spawn()?; // 错误向上传播
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn wait_child_bounded(child: &mut Child, timeout: Duration) -> bool { // 定义函数 wait_child_bounded
    let deadline = Instant::now() + timeout; // 绑定变量 deadline
    while Instant::now() < deadline { // 条件循环
        match child.try_wait() { // 模式匹配分支
            Ok(Some(_)) | Err(_) => return true, // 返回成功结果
            Ok(None) => thread::sleep(Duration::from_millis(25)), // 返回成功结果
        } // 结束代码块
    } // 结束代码块
    !matches!(child.try_wait(), Ok(None)) // 执行语句
} // 结束代码块

#[cfg(windows)] // 条件编译属性
fn assign_to_kill_on_close_job(child: &Child) { // 定义函数 assign_to_kill_on_close_job
    use std::ffi::c_void; // 引入模块 std::ffi::c_void
    use std::os::windows::io::AsRawHandle; // 引入模块 std::os::windows::io::AsRawHandle
    use std::sync::OnceLock; // 引入模块 std::sync::OnceLock
    use windows_sys::Win32::System::JobObjects::{ // 引入模块 windows_sys::Win32::System::JobObjects::
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, // 构造或分支 AssignProcessToJobObject
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, // 构造或分支 SetInformationJobObject
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, // 构造或分支 JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    }; // 结束代码块

    static JOB: OnceLock<Option<isize>> = OnceLock::new(); // 定义静态变量 JOB
    let job_handle = JOB.get_or_init(|| unsafe { // 绑定变量 job_handle
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null()); // 绑定变量 job
        if job.is_null() { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed(); // 声明可变变量 info
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE; // 赋值 info.BasicLimitInform...
        let ok = SetInformationJobObject( // 绑定变量 ok
            job, // 传入或列举 job
            JobObjectExtendedLimitInformation, // 构造或分支 JobObjectExtendedLimitInformation
            &info as *const _ as *const c_void, // 执行语句
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32, // 字段/参数 std
        ); // 执行语句
        if ok == 0 { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        Some(job as isize) // 构造有值选项
    }); // 结束代码块
    if let Some(job) = *job_handle { // 模式匹配条件分支
        unsafe { // 不安全代码块
            let _ = AssignProcessToJobObject(job as _, child.as_raw_handle() as _); // 绑定变量 _
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(not(windows))] // 条件编译属性
fn assign_to_kill_on_close_job(_child: &Child) {} // 定义函数 assign_to_kill_on_close_job

pub(crate) struct Pipe<I> { // 定义结构体 Pipe
    child: Option<Child>, // 字段/参数 child
    input: Option<mpsc::SyncSender<I>>, // 字段/参数 input
    output: mpsc::Receiver<io::Result<Vec<u8>>>, // 字段/参数 output
    pending: Option<usize>, // 字段/参数 pending
    started: bool, // 字段/参数 started
    in_flight: usize, // 字段/参数 in_flight
} // 结束代码块

impl<I: Clone + Send + 'static> Pipe<I> { // 实现方法或特征
    pub(crate) fn new( // 定义公开函数 new
        command: &mut Command, // 字段/参数 command
        write: impl FnMut(&mut dyn Write, I) -> io::Result<()> + Send + 'static, // 字段/参数 write
        mut read: impl FnMut(&mut dyn Read) -> io::Result<Vec<u8>> + Send + 'static, // 执行语句
    ) -> Result<Self> { // 执行语句
        check_can_spawn_ffmpeg()?; // 调用 check_can_spawn_ffmpeg
        let mut child = command // 声明可变变量 child
            .stdin(Stdio::piped()) // 调用方法 stdin
            .stdout(Stdio::piped()) // 调用方法 stdout
            .stderr(Stdio::null()) // 调用方法 stderr
            .spawn() // 调用方法 spawn
            .context("launching FFmpeg")?; // 错误处理与转换
        assign_to_kill_on_close_job(&child); // 调用 assign_to_kill_on_close_job
        let mut stdin = // 声明可变变量 stdin
            BufWriter::with_capacity(2 * 1024 * 1024, child.stdin.take().expect("piped stdin")); // 执行语句
        let mut stdout = // 声明可变变量 stdout
            BufReader::with_capacity(2 * 1024 * 1024, child.stdout.take().expect("piped stdout")); // 执行语句
        let (input, submitted) = mpsc::sync_channel(4); // 解构绑定变量
        let (completed, output) = mpsc::sync_channel(4); // 解构绑定变量
        let pipe = Self { // 绑定变量 pipe
            child: Some(child), // 字段/参数 child
            input: Some(input), // 字段/参数 input
            output, // 传入或列举 output
            pending: None, // 字段/参数 pending
            started: false, // 字段/参数 started
            in_flight: 0, // 字段/参数 in_flight
        }; // 结束代码块
        let mut write = write; // 声明可变变量 write
        thread::Builder::new() // 字段/参数 thread
            .name("aurora-video-input".into()) // 调用方法 name
            .spawn(move || { // 调用方法 spawn
                while let Ok(frame) = submitted.recv() { // 模式匹配循环
                    if write(&mut stdin, frame).is_err() || stdin.flush().is_err() { // 条件判断
                        break; // 跳出循环
                    } // 结束代码块
                } // 结束代码块
            })?; // 错误向上传播
        thread::Builder::new() // 字段/参数 thread
            .name("aurora-video-output".into()) // 调用方法 name
            .spawn(move || loop { // 调用方法 spawn
                let packet = read(&mut stdout); // 绑定变量 packet
                let failed = packet.is_err(); // 绑定变量 failed
                if completed.send(packet).is_err() || failed { // 条件判断
                    break; // 跳出循环
                } // 结束代码块
            })?; // 错误向上传播
        Ok(pipe) // 返回成功结果
    } // 结束代码块

    pub(crate) fn in_flight(&self) -> usize { // 定义公开函数 in_flight
        self.in_flight // 执行语句
    } // 结束代码块

    fn send_input(&self, frame: I) -> Result<()> { // 定义函数 send_input
        let input = self // 绑定变量 input
            .input // 调用方法 input
            .as_ref() // 调用方法 as_ref
            .ok_or_else(|| anyhow!("FFmpeg input queue stopped"))?; // 错误处理与转换
        input // 执行语句
            .try_send(frame) // 调用方法 try_send
            .map_err(|_| anyhow!("FFmpeg input queue stopped")) // 错误处理与转换
    } // 结束代码块

    /// 流式编码通道（绝不丢弃任何输出包，避免长 GOP P 帧 `frame_num` 断层）。
    ///
    /// 当硬件编码器（如 4K 下的 `h264_amf`）因单帧耗时超过 FFmpeg `QueryOutput` 轮询窗口
    /// 而返回 `EAGAIN` 并阻塞等待下一帧输入时，按需自动预热（prime）最多 `max_in_flight` 帧；
    /// 720p/1080p/1440p 等快帧路径下 `in_flight` 始终保持 `0`，零额外延迟。
    pub(crate) fn process_stream(&mut self, frame: I, max_in_flight: usize) -> Result<Vec<u8>> { // 定义公开函数 process_stream
        let startup = !self.started; // 绑定变量 startup
        let full_timeout = if startup { // 绑定变量 full_timeout
            START_TIMEOUT // 执行语句
        } else { // 否则分支
            FRAME_TIMEOUT // 执行语句
        }; // 结束代码块
        let prime_wait = if startup { // 绑定变量 prime_wait
            STARTUP_PRIME_WAIT // 执行语句
        } else { // 否则分支
            STEADY_PRIME_WAIT // 执行语句
        } // 结束代码块
        .min(full_timeout); // 调用方法 min

        self.send_input(frame.clone())?; // 调用 send_input

        loop { // 持续循环
            let can_prime = self.in_flight < max_in_flight; // 绑定变量 can_prime
            let wait = if can_prime { prime_wait } else { full_timeout }; // 绑定变量 wait
            match self.output.recv_timeout(wait) { // 模式匹配分支
                Ok(result) => { // 返回成功结果
                    self.started = true; // 赋值 self.started
                    return Ok(result?); // 返回结果
                } // 结束代码块
                Err(mpsc::RecvTimeoutError::Timeout) if can_prime => { // 返回错误结果
                    self.in_flight += 1; // 执行语句
                    self.send_input(frame.clone())?; // 调用 send_input
                } // 结束代码块
                Err(error) => return Err(error.into()), // 返回错误结果
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn process(&mut self, frame: I, preroll: usize) -> Result<Vec<u8>> { // 定义公开函数 process
        let startup = self.pending.is_none(); // 绑定变量 startup
        // 部分硬件编解码器启动时会缓冲少量帧；喂入副本让静态桌面也能出首帧。
        let count = self.pending.map_or(preroll.max(1), |pending| pending + 1); // 绑定变量 count
        for _ in 0..count { // 遍历循环
            self.send_input(frame.clone())?; // 调用 send_input
        } // 结束代码块
        let mut packet = self.output.recv_timeout(if startup { // 声明可变变量 packet
            START_TIMEOUT // 执行语句
        } else { // 否则分支
            FRAME_TIMEOUT // 执行语句
        })??; // 错误向上传播
        for remaining in (0..count - 1).rev() { // 遍历循环
            match self.output.recv_timeout(if startup { // 模式匹配分支
                PREROLL_DRAIN // 执行语句
            } else { // 否则分支
                FRAME_TIMEOUT // 执行语句
            }) { // 执行语句
                Ok(result) => { // 返回成功结果
                    let drained = result?; // 绑定变量 drained
                    // 启动阶段喂入的是首帧副本：保留第 1 个包（IDR+SPS+PPS），
                    // 避免在长 GOP（P 帧）模式下被后续副本的 P 帧覆盖。
                    if !startup { // 条件判断
                        packet = drained; // 赋值 packet
                    } // 结束代码块
                } // 结束代码块
                Err(mpsc::RecvTimeoutError::Timeout) if startup => { // 返回错误结果
                    self.pending = Some(remaining + 1); // 赋值 self.pending
                    return Ok(packet); // 返回结果
                } // 结束代码块
                Err(error) => return Err(error.into()), // 返回错误结果
            } // 结束代码块
        } // 结束代码块
        self.pending.get_or_insert(0); // 执行语句
        Ok(packet) // 返回成功结果
    } // 结束代码块
} // 结束代码块

impl<I> Drop for Pipe<I> { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        // 先关闭输入通道让输入线程释放 stdin，通知 FFmpeg 优雅刷新并释放 GPU 编码上下文。
        drop(self.input.take()); // 调用 drop
        let Some(mut child) = self.child.take() else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        let pid = child.id(); // 绑定变量 pid
        if !wait_child_bounded(&mut child, GRACEFUL_EOF_TIMEOUT) { // 条件判断
            tracing::debug!(pid, "FFmpeg 未在优雅 EOF 窗口内退出，尝试强制结束"); // 记录运行日志
            let _ = child.kill(); // 绑定变量 _
            if !wait_child_bounded(&mut child, FORCE_KILL_TIMEOUT) { // 条件判断
                tracing::warn!(pid, "FFmpeg 强制结束后仍未退出（疑似卡在显卡驱动/内核态）"); // 记录运行日志
                if let Ok(mut tracker) = STUCK_FFMPEG.lock() { // 模式匹配条件分支
                    tracker.record(child); // 执行语句
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use std::sync::Arc; // 引入模块 std::sync::Arc

    struct FakeProc { // 定义结构体 FakeProc
        pid: u32, // 字段/参数 pid
        exited: Arc<Mutex<bool>>, // 字段/参数 exited
    } // 结束代码块

    impl Reapable for FakeProc { // 实现方法或特征
        fn pid(&self) -> u32 { // 定义函数 pid
            self.pid // 执行语句
        } // 结束代码块

        fn is_exited(&mut self) -> bool { // 定义函数 is_exited
            *self.exited.lock().unwrap() // 执行语句
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn stuck_ffmpeg_tracker_reaps_and_circuit_breaks_at_threshold() { // 定义函数 stuck_ffmpeg_tracker_reaps_and_circuit_breaks_at_threshold
        let mut tracker = StuckFfmpegTracker::new(); // 声明可变变量 tracker
        assert!(tracker.check_can_spawn().is_ok()); // 断言校验结果

        let exited_one = Arc::new(Mutex::new(false)); // 绑定变量 exited_one
        tracker.record(FakeProc { // 执行语句
            pid: 101, // 字段/参数 pid
            exited: Arc::clone(&exited_one), // 字段/参数 exited
        }); // 结束代码块
        // 允许 1 个硬件 FFmpeg 卡死后回退软编。
        assert!(tracker.check_can_spawn().is_ok()); // 断言校验结果

        let exited_two = Arc::new(Mutex::new(false)); // 绑定变量 exited_two
        tracker.record(FakeProc { // 执行语句
            pid: 102, // 字段/参数 pid
            exited: Arc::clone(&exited_two), // 字段/参数 exited
        }); // 结束代码块
        let err = tracker.check_can_spawn().unwrap_err().to_string(); // 绑定变量 err
        assert!(err.contains("101") && err.contains("102"), "got: {err}"); // 断言校验结果

        *exited_one.lock().unwrap() = true; // 赋值 *exited_one.lock().un...
        assert!(tracker.check_can_spawn().is_ok()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn wait_child_bounded_returns_promptly_for_exited_child() { // 定义函数 wait_child_bounded_returns_promptly_for_exited_child
        #[cfg(windows)] // 条件编译属性
        let mut child = Command::new("cmd").args(["/C", "exit 0"]).spawn().unwrap(); // 声明可变变量 child
        #[cfg(not(windows))] // 条件编译属性
        let mut child = Command::new("true").spawn().unwrap(); // 声明可变变量 child
        assert!(wait_child_bounded(&mut child, Duration::from_secs(2))); // 断言校验结果
    } // 结束代码块
} // 结束代码块
