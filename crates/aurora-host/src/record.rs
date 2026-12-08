//! Local session recording (host side).
//!
//! The recorder composites the exact delivered JPEG stream — full frames and
//! partial `FrameRect` updates — onto a retained canvas and writes MJPEG
//! frames plus a JSONL index (`frames.jsonl`) into the session directory. A
//! `recording.json` summary is finalized when the session ends. Recording
//! only supports the JPEG codec; H.264 sessions are skipped with a warning.
//!
//! All pixel work (JPEG decode, canvas compositing, re-encode, disk I/O) runs
//! on a dedicated worker thread fed by a bounded queue. `push` never blocks
//! the session loop — when the queue is full the newest frame is dropped
//! (logged at a throttled rate) instead of stalling the live stream.

use std::{
    fs::{File, OpenOptions},
    io::{BufWriter, Write},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender},
        Arc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[cfg(test)]
use std::path::PathBuf;

use aurora_proto::{Codec, FrameRectInfo};
use mozjpeg::{ColorSpace, Compress};
use tracing::{debug, warn};

const RECORDING_JPEG_QUALITY: u8 = 88;
/// Bounded work queue between the session loop and the recording worker.
const RECORD_QUEUE: usize = 64;
const ERROR_LOG_INTERVAL: Duration = Duration::from_secs(5);
#[cfg(test)]
const FLUSH_TIMEOUT: Duration = Duration::from_secs(5);

enum Job {
    Frame {
        codec: Codec,
        width: u32,
        height: u32,
        jpeg: Vec<u8>,
        rect: Option<FrameRectInfo>,
        timestamp_ms: u64,
    },
    /// Barrier used by tests: the worker replies with the number of frames
    /// recorded so far once every earlier job is done.
    #[cfg(test)]
    Flush(SyncSender<u64>),
    Stop,
}

pub struct Recorder {
    sender: Option<SyncSender<Job>>,
    worker: Option<JoinHandle<()>>,
    index: Arc<AtomicU64>,
    last_error_at: Option<Instant>,
}

impl Recorder {
    pub fn new(dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("frames.jsonl"))?;
        let (sender, receiver) = sync_channel::<Job>(RECORD_QUEUE);
        let worker_dir = dir.to_path_buf();
        let index = Arc::new(AtomicU64::new(0));
        let worker_index = index.clone();
        let worker = std::thread::Builder::new()
            .name("aurora-record".into())
            .spawn(move || record_worker(&worker_dir, receiver, &worker_index))?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
            index,
            last_error_at: None,
        })
    }

    /// Queues one delivered frame for recording. Never blocks: when the
    /// worker cannot keep up the frame is dropped and a throttled warning is
    /// logged. Recording errors never disturb the live session.
    pub fn push(
        &mut self,
        codec: Codec,
        width: u32,
        height: u32,
        jpeg: &[u8],
        rect: Option<FrameRectInfo>,
        timestamp_ms: u64,
    ) {
        if codec != Codec::Jpeg {
            self.warn_once("本地录屏需要 JPEG 视频流：H.264 会话跳过录制");
            return;
        }
        let Some(sender) = self.sender.as_ref() else {
            return;
        };
        let job = Job::Frame {
            codec,
            width,
            height,
            jpeg: jpeg.to_vec(),
            rect,
            timestamp_ms,
        };
        if sender.try_send(job).is_err() {
            self.warn_once("录屏写入速度跟不上，帧已丢弃");
        }
    }

    /// Blocks until every previously queued frame has been processed.
    #[cfg(test)]
    pub fn flush(&self) -> u64 {
        let Some(sender) = self.sender.as_ref() else {
            return self.frame_count();
        };
        let (ack, done) = sync_channel(1);
        if sender.send(Job::Flush(ack)).is_err() {
            return self.frame_count();
        }
        match done.recv_timeout(FLUSH_TIMEOUT) {
            Ok(count) => count,
            Err(_) => {
                warn!("录屏 worker 未在限定时间内完成冲刷");
                self.frame_count()
            }
        }
    }

    pub fn frame_count(&self) -> u64 {
        self.index.load(Ordering::Relaxed)
    }

    fn warn_once(&mut self, message: &str) {
        let now = Instant::now();
        if self
            .last_error_at
            .is_none_or(|at| now.saturating_duration_since(at) >= ERROR_LOG_INTERVAL)
        {
            warn!(message);
            self.last_error_at = Some(now);
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(Job::Stop);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        debug!(frames = self.frame_count(), "session recording stopped");
    }
}

fn record_worker(dir: &Path, receiver: Receiver<Job>, index: &AtomicU64) {
    let frames = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("frames.jsonl"));
    let mut frames = match frames {
        Ok(file) => Some(BufWriter::new(file)),
        Err(error) => {
            warn!(%error, "录屏索引打不开，录制未开始");
            None
        }
    };
    let mut canvas: Vec<u8> = Vec::new();
    let mut canvas_size: Option<(u32, u32)> = None;
    let mut recorded = 0_u64;
    let mut last_error_at: Option<Instant> = None;

    for job in receiver.iter() {
        match job {
            Job::Frame {
                codec,
                width,
                height,
                jpeg,
                rect,
                timestamp_ms,
            } => {
                match record_frame(
                    dir,
                    codec,
                    width,
                    height,
                    &jpeg,
                    rect,
                    timestamp_ms,
                    &mut canvas,
                    &mut canvas_size,
                    frames.as_mut(),
                    recorded,
                    &mut last_error_at,
                ) {
                    Ok(recorded_one) => {
                        if recorded_one {
                            recorded = recorded.saturating_add(1);
                            index.store(recorded, Ordering::Relaxed);
                        }
                    }
                    Err(error) => warn_throttled(&mut last_error_at, &error),
                }
            }
            #[cfg(test)]
            Job::Flush(ack) => {
                if let Some(frames) = frames.as_mut() {
                    if let Err(error) = frames.flush() {
                        warn!(%error, "录屏索引冲刷失败");
                    }
                }
                let _ = ack.send(index.load(Ordering::Relaxed));
            }
            Job::Stop => break,
        }
    }

    let summary = serde_json::json!({
        "format": 1,
        "codec": "jpeg",
        "frames": recorded,
        "width": canvas_size.map(|(width, _)| width),
        "height": canvas_size.map(|(_, height)| height),
    });
    let write = std::fs::write(dir.join("recording.json"), summary.to_string()).and_then(|()| {
        frames
            .as_mut()
            .map(|frames| frames.flush())
            .unwrap_or(Ok(()))
    });
    if let Err(error) = write {
        debug!(%error, "recording summary flush failed");
    }
}

#[allow(clippy::too_many_arguments)]
fn record_frame(
    dir: &Path,
    codec: Codec,
    width: u32,
    height: u32,
    jpeg: &[u8],
    rect: Option<FrameRectInfo>,
    timestamp_ms: u64,
    canvas: &mut Vec<u8>,
    canvas_size: &mut Option<(u32, u32)>,
    frames: Option<&mut BufWriter<File>>,
    recorded: u64,
    last_error_at: &mut Option<Instant>,
) -> Result<bool, String> {
    if codec != Codec::Jpeg {
        warn_throttled(
            last_error_at,
            "本地录屏需要 JPEG 视频流：H.264 会话跳过录制",
        );
        return Ok(false);
    }
    let encoded = match rect {
        None => {
            *canvas = decode_rgba(jpeg, width, height)?;
            *canvas_size = Some((width, height));
            jpeg.to_vec()
        }
        Some(rect) => {
            let Some((canvas_width, canvas_height)) = *canvas_size else {
                warn_throttled(last_error_at, "录屏尚未收到整帧，局部帧已跳过");
                return Ok(false);
            };
            if canvas_width != rect.frame_width
                || canvas_height != rect.frame_height
                || width != rect.width
                || height != rect.height
            {
                canvas.clear();
                *canvas_size = None;
                warn_throttled(last_error_at, "录屏画布尺寸变化，等待下一个整帧");
                return Ok(false);
            }
            let patch = decode_rgba(jpeg, width, height)?;
            if !blit(
                canvas,
                canvas_width,
                canvas_height,
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                &patch,
            ) {
                warn_throttled(last_error_at, "录屏局部帧越界，已跳过");
                return Ok(false);
            }
            encode_jpeg(canvas, canvas_width, canvas_height, RECORDING_JPEG_QUALITY)?
        }
    };
    let name = format!("{:08}.jpg", recorded + 1);
    std::fs::write(dir.join(&name), encoded)
        .map_err(|error| format!("写入 {name} 失败: {error}"))?;
    if let Some(frames) = frames {
        writeln!(
            frames,
            "{}",
            serde_json::json!({
                "seq": recorded + 1,
                "ts_ms": timestamp_ms,
                "file": name,
            })
        )
        .map_err(|error| format!("写入索引失败: {error}"))?;
    }
    *last_error_at = None;
    Ok(true)
}

fn warn_throttled(last_error_at: &mut Option<Instant>, message: &str) {
    let now = Instant::now();
    if last_error_at.is_none_or(|at| now.saturating_duration_since(at) >= ERROR_LOG_INTERVAL) {
        warn!(message);
        *last_error_at = Some(now);
    }
}

fn decode_rgba(jpeg: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let image = image::load_from_memory(jpeg).map_err(|error| error.to_string())?;
    if image.width() != width || image.height() != height {
        return Err(format!(
            "解码尺寸不符: 期望 {width}x{height} 实际 {}x{}",
            image.width(),
            image.height()
        ));
    }
    Ok(image.to_rgba8().into_raw())
}

fn encode_jpeg(rgba: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>, String> {
    if rgba.len() != width as usize * height as usize * 4 {
        return Err("画布字节数与尺寸不符".into());
    }
    let mut bytes = Vec::new();
    let mut encoder = Compress::new(ColorSpace::JCS_EXT_RGBA);
    encoder.set_size(width as usize, height as usize);
    encoder.set_quality(f32::from(quality));
    // 4:4:4 色度采样：录屏画布由整帧与局部帧拼接而成，默认的色度子采样会让小块区域的
    // 饱和色与背景互相串色，重编码后出现明显的偏色。
    for component in encoder.components_mut() {
        component.h_samp_factor = 1;
        component.v_samp_factor = 1;
    }
    let mut started = encoder
        .start_compress(&mut bytes)
        .map_err(|error| format!("JPEG 编码失败: {error}"))?;
    started
        .write_scanlines(rgba)
        .map_err(|error| format!("JPEG 编码失败: {error}"))?;
    started
        .finish()
        .map_err(|error| format!("JPEG 编码失败: {error}"))?;
    Ok(bytes)
}

/// Blits an RGBA patch into a retained canvas. Returns false when the patch
/// does not fit inside the canvas.
fn blit(
    canvas: &mut [u8],
    canvas_width: u32,
    canvas_height: u32,
    x: u32,
    y: u32,
    patch_width: u32,
    patch_height: u32,
    patch: &[u8],
) -> bool {
    let (canvas_width, canvas_height) = (canvas_width as usize, canvas_height as usize);
    let (x, y) = (x as usize, y as usize);
    let (patch_width, patch_height) = (patch_width as usize, patch_height as usize);
    if canvas_width == 0
        || canvas_height == 0
        || patch_width == 0
        || patch_height == 0
        || canvas.len() != canvas_width * canvas_height * 4
        || patch.len() < patch_width * patch_height * 4
        || x + patch_width > canvas_width
        || y + patch_height > canvas_height
    {
        return false;
    }
    for row in 0..patch_height {
        let source = row * patch_width * 4;
        let target = (y + row) * canvas_width * 4 + x * 4;
        canvas[target..target + patch_width * 4]
            .copy_from_slice(&patch[source..source + patch_width * 4]);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("aurora-record-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn rgb(canvas: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
        let index = (y * width + x) as usize * 4;
        [canvas[index], canvas[index + 1], canvas[index + 2]]
    }

    fn near(actual: [u8; 3], expected: [u8; 3]) -> bool {
        actual
            .into_iter()
            .zip(expected)
            .all(|(actual, expected)| actual.abs_diff(expected) <= 30)
    }

    fn wait(recorder: &Recorder) {
        let _ = recorder.flush();
    }

    #[test]
    fn full_frames_and_patches_compose_into_recorded_frames() {
        let dir = TestDir::new("compose");
        let mut recorder = Recorder::new(&dir.0).unwrap();

        // 16x16 canvas, blue everywhere. The 8x8 patch interior stays far
        // from chroma-subsampling artifacts so colors survive the re-encode.
        const CANVAS: u32 = 16;
        let mut full = vec![0_u8; (CANVAS * CANVAS * 4) as usize];
        for pixel in full.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[10, 20, 240, 255]);
        }
        let full_jpeg = encode_jpeg(&full, CANVAS, CANVAS, 90).unwrap();
        recorder.push(Codec::Jpeg, CANVAS, CANVAS, &full_jpeg, None, 1_000);
        wait(&recorder);
        assert_eq!(recorder.frame_count(), 1);

        // 8x8 red patch at (4, 4).
        let mut patch = vec![0_u8; 8 * 8 * 4];
        for pixel in patch.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[240, 10, 10, 255]);
        }
        let patch_jpeg = encode_jpeg(&patch, 8, 8, 90).unwrap();
        recorder.push(
            Codec::Jpeg,
            8,
            8,
            &patch_jpeg,
            Some(FrameRectInfo {
                frame_width: CANVAS,
                frame_height: CANVAS,
                x: 4,
                y: 4,
                width: 8,
                height: 8,
            }),
            2_000,
        );
        wait(&recorder);
        assert_eq!(recorder.frame_count(), 2);

        let composed = image::open(dir.path("00000002.jpg"))
            .unwrap()
            .to_rgba8()
            .into_raw();
        assert!(near(rgb(&composed, CANVAS, 1, 1), [10, 20, 240]));
        assert!(near(rgb(&composed, CANVAS, 3, 3), [10, 20, 240]));
        assert!(near(rgb(&composed, CANVAS, 5, 5), [240, 10, 10]));
        assert!(near(rgb(&composed, CANVAS, 8, 8), [240, 10, 10]));
        assert!(near(rgb(&composed, CANVAS, 15, 0), [10, 20, 240]));

        let index = std::fs::read_to_string(dir.path("frames.jsonl")).unwrap();
        assert_eq!(index.lines().count(), 2);
        assert!(index.contains(r#""file":"00000001.jpg""#));
        assert!(index.contains(r#""file":"00000002.jpg""#));

        drop(recorder);
        let summary = std::fs::read_to_string(dir.path("recording.json")).unwrap();
        let summary: serde_json::Value = serde_json::from_str(&summary).unwrap();
        assert_eq!(summary["frames"], 2);
        assert_eq!(summary["width"], CANVAS);
        assert_eq!(summary["height"], CANVAS);
    }

    #[test]
    fn patches_before_any_full_frame_are_skipped() {
        let dir = TestDir::new("premature");
        let mut recorder = Recorder::new(&dir.0).unwrap();
        let patch_jpeg = encode_jpeg(&[0; 2 * 2 * 4], 2, 2, 90).unwrap();
        recorder.push(
            Codec::Jpeg,
            2,
            2,
            &patch_jpeg,
            Some(FrameRectInfo {
                frame_width: 4,
                frame_height: 4,
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            }),
            1_000,
        );
        wait(&recorder);
        assert_eq!(recorder.frame_count(), 0);
    }

    #[test]
    fn mismatched_canvas_resets_and_h264_is_ignored() {
        let dir = TestDir::new("mismatch");
        let mut recorder = Recorder::new(&dir.0).unwrap();
        let full_jpeg = encode_jpeg(&[0; 4 * 4 * 4], 4, 4, 90).unwrap();
        recorder.push(Codec::Jpeg, 4, 4, &full_jpeg, None, 1_000);
        wait(&recorder);
        assert_eq!(recorder.frame_count(), 1);

        let patch_jpeg = encode_jpeg(&[0; 2 * 2 * 4], 2, 2, 90).unwrap();
        recorder.push(
            Codec::Jpeg,
            2,
            2,
            &patch_jpeg,
            Some(FrameRectInfo {
                frame_width: 8,
                frame_height: 8,
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            }),
            2_000,
        );
        wait(&recorder);
        assert_eq!(recorder.frame_count(), 1, "mismatched patch is dropped");

        recorder.push(Codec::H264, 4, 4, b"not jpeg", None, 3_000);
        wait(&recorder);
        assert_eq!(recorder.frame_count(), 1, "H.264 never reaches disk");
    }

    #[test]
    fn out_of_bounds_patches_never_corrupt_the_canvas() {
        let mut canvas = vec![7_u8; 8 * 8 * 4];
        assert!(blit(&mut canvas, 8, 8, 6, 6, 2, 2, &[0; 2 * 2 * 4]));
        assert!(!blit(&mut canvas, 8, 8, 7, 0, 2, 2, &[0; 2 * 2 * 4]));
        assert!(!blit(&mut canvas, 8, 8, 0, 7, 2, 2, &[0; 2 * 2 * 4]));
        assert!(!blit(&mut canvas, 8, 8, 0, 0, 2, 2, &[0; 1]));
        assert!(canvas.iter().all(|byte| *byte == 7 || *byte == 0));
    }
}
