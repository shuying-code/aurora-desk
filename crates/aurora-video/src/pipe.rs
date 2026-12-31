//! FFmpeg 子进程异步读写管道封装（对应 Java 工程中的 `infrastructure.video` 层）。

use std::{
    io::{self, BufReader, BufWriter, Read, Write},
    process::{Child, Command, Stdio},
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant},
};

use anyhow::{anyhow, Context, Result};

use aurora_client_core::config::{
    FRAME_TIMEOUT, PREROLL_DRAIN, STARTUP_PRIME_WAIT, START_TIMEOUT, STEADY_PRIME_WAIT,
};

const MAX_STUCK_FFMPEG_TRACKED: usize = 8;
const MAX_STUCK_BEFORE_BLOCK: usize = 2;
const GRACEFUL_EOF_TIMEOUT: Duration = Duration::from_millis(800);
const FORCE_KILL_TIMEOUT: Duration = Duration::from_secs(2);

trait Reapable {
    fn pid(&self) -> u32;
    fn is_exited(&mut self) -> bool;
}

impl Reapable for Child {
    fn pid(&self) -> u32 {
        self.id()
    }

    fn is_exited(&mut self) -> bool {
        !matches!(self.try_wait(), Ok(None))
    }
}

struct StuckFfmpegTracker<T> {
    entries: Vec<T>,
}

impl<T: Reapable> StuckFfmpegTracker<T> {
    const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    fn reap(&mut self) {
        self.entries.retain_mut(|item| !item.is_exited());
    }

    fn record(&mut self, child: T) {
        self.reap();
        if self.entries.len() >= MAX_STUCK_FFMPEG_TRACKED {
            self.entries.remove(0);
        }
        self.entries.push(child);
    }

    fn check_can_spawn(&mut self) -> Result<()> {
        self.reap();
        if self.entries.len() < MAX_STUCK_BEFORE_BLOCK {
            return Ok(());
        }
        let pids = self
            .entries
            .iter()
            .map(|c| c.pid().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        Err(anyhow!(
            "检测到 {} 个 FFmpeg 子进程未能退出（PID: {pids}），疑似显卡驱动异常；\
             已暂停新建视频编码管线，回退 JPEG 模式以防僵尸进程堆积",
            self.entries.len()
        ))
    }
}

static STUCK_FFMPEG: Mutex<StuckFfmpegTracker<Child>> = Mutex::new(StuckFfmpegTracker::new());

fn check_can_spawn_ffmpeg() -> Result<()> {
    if let Ok(mut tracker) = STUCK_FFMPEG.lock() {
        tracker.check_can_spawn()?;
    }
    Ok(())
}

fn wait_child_bounded(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return true,
            Ok(None) => thread::sleep(Duration::from_millis(25)),
        }
    }
    !matches!(child.try_wait(), Ok(None))
}

#[cfg(windows)]
fn assign_to_kill_on_close_job(child: &Child) {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    static JOB: OnceLock<Option<isize>> = OnceLock::new();
    let job_handle = JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 {
            return None;
        }
        Some(job as isize)
    });
    if let Some(job) = *job_handle {
        unsafe {
            let _ = AssignProcessToJobObject(job as _, child.as_raw_handle() as _);
        }
    }
}

#[cfg(not(windows))]
fn assign_to_kill_on_close_job(_child: &Child) {}

pub(crate) struct Pipe<I> {
    child: Option<Child>,
    input: Option<mpsc::SyncSender<I>>,
    output: mpsc::Receiver<io::Result<Vec<u8>>>,
    pending: Option<usize>,
    started: bool,
    in_flight: usize,
}

impl<I: Clone + Send + 'static> Pipe<I> {
    pub(crate) fn new(
        command: &mut Command,
        write: impl FnMut(&mut dyn Write, I) -> io::Result<()> + Send + 'static,
        mut read: impl FnMut(&mut dyn Read) -> io::Result<Vec<u8>> + Send + 'static,
    ) -> Result<Self> {
        check_can_spawn_ffmpeg()?;
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("launching FFmpeg")?;
        assign_to_kill_on_close_job(&child);
        let mut stdin =
            BufWriter::with_capacity(2 * 1024 * 1024, child.stdin.take().expect("piped stdin"));
        let mut stdout =
            BufReader::with_capacity(2 * 1024 * 1024, child.stdout.take().expect("piped stdout"));
        let (input, submitted) = mpsc::sync_channel(4);
        let (completed, output) = mpsc::sync_channel(4);
        let pipe = Self {
            child: Some(child),
            input: Some(input),
            output,
            pending: None,
            started: false,
            in_flight: 0,
        };
        let mut write = write;
        thread::Builder::new()
            .name("aurora-video-input".into())
            .spawn(move || {
                while let Ok(frame) = submitted.recv() {
                    if write(&mut stdin, frame).is_err() || stdin.flush().is_err() {
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("aurora-video-output".into())
            .spawn(move || loop {
                let packet = read(&mut stdout);
                let failed = packet.is_err();
                if completed.send(packet).is_err() || failed {
                    break;
                }
            })?;
        Ok(pipe)
    }

    pub(crate) fn in_flight(&self) -> usize {
        self.in_flight
    }

    fn send_input(&self, frame: I) -> Result<()> {
        let input = self
            .input
            .as_ref()
            .ok_or_else(|| anyhow!("FFmpeg input queue stopped"))?;
        input
            .try_send(frame)
            .map_err(|_| anyhow!("FFmpeg input queue stopped"))
    }

    /// 流式编码通道（绝不丢弃任何输出包，避免长 GOP P 帧 `frame_num` 断层）。
    ///
    /// 当硬件编码器（如 4K 下的 `h264_amf`）因单帧耗时超过 FFmpeg `QueryOutput` 轮询窗口
    /// 而返回 `EAGAIN` 并阻塞等待下一帧输入时，按需自动预热（prime）最多 `max_in_flight` 帧；
    /// 720p/1080p/1440p 等快帧路径下 `in_flight` 始终保持 `0`，零额外延迟。
    pub(crate) fn process_stream(&mut self, frame: I, max_in_flight: usize) -> Result<Vec<u8>> {
        let startup = !self.started;
        let full_timeout = if startup {
            START_TIMEOUT
        } else {
            FRAME_TIMEOUT
        };
        let prime_wait = if startup {
            STARTUP_PRIME_WAIT
        } else {
            STEADY_PRIME_WAIT
        }
        .min(full_timeout);

        self.send_input(frame.clone())?;

        loop {
            let can_prime = self.in_flight < max_in_flight;
            let wait = if can_prime { prime_wait } else { full_timeout };
            match self.output.recv_timeout(wait) {
                Ok(result) => {
                    self.started = true;
                    return Ok(result?);
                }
                Err(mpsc::RecvTimeoutError::Timeout) if can_prime => {
                    self.in_flight += 1;
                    self.send_input(frame.clone())?;
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    pub(crate) fn process(&mut self, frame: I, preroll: usize) -> Result<Vec<u8>> {
        let startup = self.pending.is_none();
        // 部分硬件编解码器启动时会缓冲少量帧；喂入副本让静态桌面也能出首帧。
        let count = self.pending.map_or(preroll.max(1), |pending| pending + 1);
        for _ in 0..count {
            self.send_input(frame.clone())?;
        }
        let mut packet = self.output.recv_timeout(if startup {
            START_TIMEOUT
        } else {
            FRAME_TIMEOUT
        })??;
        for remaining in (0..count - 1).rev() {
            match self.output.recv_timeout(if startup {
                PREROLL_DRAIN
            } else {
                FRAME_TIMEOUT
            }) {
                Ok(result) => {
                    let drained = result?;
                    // 启动阶段喂入的是首帧副本：保留第 1 个包（IDR+SPS+PPS），
                    // 避免在长 GOP（P 帧）模式下被后续副本的 P 帧覆盖。
                    if !startup {
                        packet = drained;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) if startup => {
                    self.pending = Some(remaining + 1);
                    return Ok(packet);
                }
                Err(error) => return Err(error.into()),
            }
        }
        self.pending.get_or_insert(0);
        Ok(packet)
    }
}

impl<I> Drop for Pipe<I> {
    fn drop(&mut self) {
        // 先关闭输入通道让输入线程释放 stdin，通知 FFmpeg 优雅刷新并释放 GPU 编码上下文。
        drop(self.input.take());
        let Some(mut child) = self.child.take() else {
            return;
        };
        let pid = child.id();
        if !wait_child_bounded(&mut child, GRACEFUL_EOF_TIMEOUT) {
            tracing::debug!(pid, "FFmpeg 未在优雅 EOF 窗口内退出，尝试强制结束");
            let _ = child.kill();
            if !wait_child_bounded(&mut child, FORCE_KILL_TIMEOUT) {
                tracing::warn!(pid, "FFmpeg 强制结束后仍未退出（疑似卡在显卡驱动/内核态）");
                if let Ok(mut tracker) = STUCK_FFMPEG.lock() {
                    tracker.record(child);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct FakeProc {
        pid: u32,
        exited: Arc<Mutex<bool>>,
    }

    impl Reapable for FakeProc {
        fn pid(&self) -> u32 {
            self.pid
        }

        fn is_exited(&mut self) -> bool {
            *self.exited.lock().unwrap()
        }
    }

    #[test]
    fn stuck_ffmpeg_tracker_reaps_and_circuit_breaks_at_threshold() {
        let mut tracker = StuckFfmpegTracker::new();
        assert!(tracker.check_can_spawn().is_ok());

        let exited_one = Arc::new(Mutex::new(false));
        tracker.record(FakeProc {
            pid: 101,
            exited: Arc::clone(&exited_one),
        });
        // 允许 1 个硬件 FFmpeg 卡死后回退软编。
        assert!(tracker.check_can_spawn().is_ok());

        let exited_two = Arc::new(Mutex::new(false));
        tracker.record(FakeProc {
            pid: 102,
            exited: Arc::clone(&exited_two),
        });
        let err = tracker.check_can_spawn().unwrap_err().to_string();
        assert!(err.contains("101") && err.contains("102"), "got: {err}");

        *exited_one.lock().unwrap() = true;
        assert!(tracker.check_can_spawn().is_ok());
    }

    #[test]
    fn wait_child_bounded_returns_promptly_for_exited_child() {
        #[cfg(windows)]
        let mut child = Command::new("cmd").args(["/C", "exit 0"]).spawn().unwrap();
        #[cfg(not(windows))]
        let mut child = Command::new("true").spawn().unwrap();
        assert!(wait_child_bounded(&mut child, Duration::from_secs(2)));
    }
}
