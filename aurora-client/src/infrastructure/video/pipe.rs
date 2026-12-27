//! FFmpeg 子进程异步读写管道封装（对应 Java 工程中的 `infrastructure.video` 层）。

//! FFmpeg 子进程流式管道封装。

use std::{
    io::{self, BufReader, BufWriter, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
};

use anyhow::{anyhow, Context, Result};

use crate::config::{
    FRAME_TIMEOUT, PREROLL_DRAIN, STARTUP_PRIME_WAIT, START_TIMEOUT, STEADY_PRIME_WAIT,
};

pub(crate) struct Pipe<I> {
    child: Child,
    input: mpsc::SyncSender<I>,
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
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("launching FFmpeg")?;
        let mut stdin = BufWriter::with_capacity(2 * 1024 * 1024, child.stdin.take().expect("piped stdin"));
        let mut stdout = BufReader::with_capacity(2 * 1024 * 1024, child.stdout.take().expect("piped stdout"));
        let (input, submitted) = mpsc::sync_channel(4);
        let (completed, output) = mpsc::sync_channel(4);
        let pipe = Self {
            child,
            input,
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

        self.input
            .try_send(frame.clone())
            .map_err(|_| anyhow!("FFmpeg input queue stopped"))?;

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
                    self.input
                        .try_send(frame.clone())
                        .map_err(|_| anyhow!("FFmpeg input queue stopped"))?;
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
            self.input
                .try_send(frame.clone())
                .map_err(|_| anyhow!("FFmpeg input queue stopped"))?;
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
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
