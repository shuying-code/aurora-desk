//! 远程会话本地录屏服务（被控端，对应 Java 工程中的 `com.aurora.client.service.host` 包）。
//!
//! 录屏器会将实际下发的 JPEG 视频流（整帧与局部 `FrameRect` 更新）合成到持久画布上，
//! 并将 MJPEG 帧与 JSONL 索引（`frames.jsonl`）写入会话目录；会话结束时生成汇总文件
//! `recording.json`。录屏仅支持 JPEG 编码；H.264 会话会记录告警并跳过录制。
//!
//! 所有像素处理（JPEG 解码、画布合成、重编码、磁盘 I/O）均在独立工作线程中执行，
//! 由有界队列投递任务。`push` 绝不阻塞会话循环——当队列已满时直接丢弃最新帧（限频记录
//! 告警），避免拖慢实时画面。

use std::{ // 引入模块 std::
    fs::{File, OpenOptions}, // 字段/参数 fs
    io::{BufWriter, Write}, // 字段/参数 io
    path::Path, // 字段/参数 path
    sync::{ // 字段/参数 sync
        atomic::{AtomicU64, Ordering}, // 字段/参数 atomic
        mpsc::{sync_channel, Receiver, SyncSender}, // 字段/参数 mpsc
        Arc, // 构造或分支 Arc
    }, // 结束代码块
    thread::JoinHandle, // 字段/参数 thread
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

#[cfg(test)] // 仅测试环境编译
use std::path::PathBuf; // 引入模块 std::path::PathBuf

use aurora_proto::proto::{Codec, FrameRectInfo}; // 引入模块 aurora_proto::proto::
use mozjpeg::{ColorSpace, Compress}; // 引入模块 mozjpeg::
use tracing::{debug, warn}; // 引入模块 tracing::

const RECORDING_JPEG_QUALITY: u8 = 88; // 定义常量 RECORDING_JPEG_QUALITY
/// 会话循环与录屏工作线程之间的有界任务队列容量。
const RECORD_QUEUE: usize = 64; // 定义常量 RECORD_QUEUE
const ERROR_LOG_INTERVAL: Duration = Duration::from_secs(5); // 定义常量 ERROR_LOG_INTERVAL
#[cfg(test)] // 仅测试环境编译
const FLUSH_TIMEOUT: Duration = Duration::from_secs(5); // 定义常量 FLUSH_TIMEOUT

enum Job { // 定义枚举 Job
    Frame { // 构造或分支 Frame
        codec: Codec, // 字段/参数 codec
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        jpeg: Vec<u8>, // 字段/参数 jpeg
        rect: Option<FrameRectInfo>, // 字段/参数 rect
        timestamp_ms: u64, // 字段/参数 timestamp_ms
    }, // 结束代码块
    /// 测试用同步屏障：工作线程处理完所有更早任务后，回复截至当前的已录制帧数。
    #[cfg(test)] // 仅测试环境编译
    Flush(SyncSender<u64>), // 调用 Flush
    Stop, // 构造或分支 Stop
} // 结束代码块

pub struct Recorder { // 定义结构体 Recorder
    sender: Option<SyncSender<Job>>, // 字段/参数 sender
    worker: Option<JoinHandle<()>>, // 字段/参数 worker
    index: Arc<AtomicU64>, // 字段/参数 index
    last_error_at: Option<Instant>, // 字段/参数 last_error_at
} // 结束代码块

impl Recorder { // 实现方法或特征
    pub fn new(dir: &Path) -> std::io::Result<Self> { // 定义公开函数 new
        std::fs::create_dir_all(dir)?; // 字段/参数 std
        OpenOptions::new() // 执行语句
            .create(true) // 调用方法 create
            .append(true) // 调用方法 append
            .open(dir.join("frames.jsonl"))?; // 调用方法 open
        let (sender, receiver) = sync_channel::<Job>(RECORD_QUEUE); // 解构绑定变量
        let worker_dir = dir.to_path_buf(); // 绑定变量 worker_dir
        let index = Arc::new(AtomicU64::new(0)); // 绑定变量 index
        let worker_index = index.clone(); // 绑定变量 worker_index
        let worker = std::thread::Builder::new() // 绑定变量 worker
            .name("aurora-record".into()) // 调用方法 name
            .spawn(move || record_worker(&worker_dir, receiver, &worker_index))?; // 调用方法 spawn
        Ok(Self { // 返回成功结果
            sender: Some(sender), // 字段/参数 sender
            worker: Some(worker), // 字段/参数 worker
            index, // 传入或列举 index
            last_error_at: None, // 字段/参数 last_error_at
        }) // 结束代码块
    } // 结束代码块

    /// 将一帧已下发的画面加入录屏队列。绝不阻塞：工作线程来不及处理时直接丢弃该帧
    /// 并限频输出告警。录屏错误不会影响实时会话。
    pub fn push( // 定义公开函数 push
        &mut self, // 执行语句
        codec: Codec, // 字段/参数 codec
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        jpeg: &[u8], // 字段/参数 jpeg
        rect: Option<FrameRectInfo>, // 字段/参数 rect
        timestamp_ms: u64, // 字段/参数 timestamp_ms
    ) { // 执行语句
        if codec != Codec::Jpeg { // 条件判断
            self.warn_once("本地录屏需要 JPEG 视频流：H.264 会话跳过录制"); // 调用 warn_once
            return; // 返回结果
        } // 结束代码块
        let Some(sender) = self.sender.as_ref() else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        let job = Job::Frame { // 绑定变量 job
            codec, // 传入或列举 codec
            width, // 传入或列举 width
            height, // 传入或列举 height
            jpeg: jpeg.to_vec(), // 字段/参数 jpeg
            rect, // 传入或列举 rect
            timestamp_ms, // 传入或列举 timestamp_ms
        }; // 结束代码块
        if sender.try_send(job).is_err() { // 条件判断
            self.warn_once("录屏写入速度跟不上，帧已丢弃"); // 调用 warn_once
        } // 结束代码块
    } // 结束代码块

    /// 阻塞直到此前入队的所有帧都已处理完毕。
    #[cfg(test)] // 仅测试环境编译
    pub fn flush(&self) -> u64 { // 定义公开函数 flush
        let Some(sender) = self.sender.as_ref() else { // 绑定变量 Some
            return self.frame_count(); // 返回结果
        }; // 结束代码块
        let (ack, done) = sync_channel(1); // 解构绑定变量
        if sender.send(Job::Flush(ack)).is_err() { // 条件判断
            return self.frame_count(); // 返回结果
        } // 结束代码块
        match done.recv_timeout(FLUSH_TIMEOUT) { // 模式匹配分支
            Ok(count) => count, // 返回成功结果
            Err(_) => { // 返回错误结果
                warn!("录屏 worker 未在限定时间内完成冲刷"); // 记录运行日志
                self.frame_count() // 调用 frame_count
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    pub fn frame_count(&self) -> u64 { // 定义公开函数 frame_count
        self.index.load(Ordering::Relaxed) // 执行语句
    } // 结束代码块

    fn warn_once(&mut self, message: &str) { // 定义函数 warn_once
        let now = Instant::now(); // 绑定变量 now
        if self // 条件判断
            .last_error_at // 调用方法 last_error_at
            .is_none_or(|at| now.saturating_duration_since(at) >= ERROR_LOG_INTERVAL) // 调用方法 is_none_or
        { // 开始代码块
            warn!(message); // 记录运行日志
            self.last_error_at = Some(now); // 赋值 self.last_error_at
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl Drop for Recorder { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        if let Some(sender) = self.sender.take() { // 模式匹配条件分支
            let _ = sender.send(Job::Stop); // 绑定变量 _
        } // 结束代码块
        if let Some(worker) = self.worker.take() { // 模式匹配条件分支
            let _ = worker.join(); // 绑定变量 _
        } // 结束代码块
        debug!(frames = self.frame_count(), "session recording stopped"); // 记录运行日志
    } // 结束代码块
} // 结束代码块

fn record_worker(dir: &Path, receiver: Receiver<Job>, index: &AtomicU64) { // 定义函数 record_worker
    let frames = OpenOptions::new() // 绑定变量 frames
        .create(true) // 调用方法 create
        .append(true) // 调用方法 append
        .open(dir.join("frames.jsonl")); // 调用方法 open
    let mut frames = match frames { // 声明可变变量 frames
        Ok(file) => Some(BufWriter::new(file)), // 返回成功结果
        Err(error) => { // 返回错误结果
            warn!(%error, "录屏索引打不开，录制未开始"); // 记录运行日志
            None // 空选项值
        } // 结束代码块
    }; // 结束代码块
    let mut canvas: Vec<u8> = Vec::new(); // 声明可变变量 canvas
    let mut canvas_size: Option<(u32, u32)> = None; // 声明可变变量 canvas_size
    let mut recorded = 0_u64; // 声明可变变量 recorded
    let mut last_error_at: Option<Instant> = None; // 声明可变变量 last_error_at

    for job in receiver.iter() { // 遍历循环
        match job { // 模式匹配分支
            Job::Frame { // 执行语句
                codec, // 传入或列举 codec
                width, // 传入或列举 width
                height, // 传入或列举 height
                jpeg, // 传入或列举 jpeg
                rect, // 传入或列举 rect
                timestamp_ms, // 传入或列举 timestamp_ms
            } => { // 匹配分支处理
                match record_frame( // 模式匹配分支
                    dir, // 传入或列举 dir
                    codec, // 传入或列举 codec
                    width, // 传入或列举 width
                    height, // 传入或列举 height
                    &jpeg, // 执行语句
                    rect, // 传入或列举 rect
                    timestamp_ms, // 传入或列举 timestamp_ms
                    &mut canvas, // 执行语句
                    &mut canvas_size, // 执行语句
                    frames.as_mut(), // 执行语句
                    recorded, // 传入或列举 recorded
                    &mut last_error_at, // 执行语句
                ) { // 执行语句
                    Ok(recorded_one) => { // 返回成功结果
                        if recorded_one { // 条件判断
                            recorded = recorded.saturating_add(1); // 赋值 recorded
                            index.store(recorded, Ordering::Relaxed); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    Err(error) => warn_throttled(&mut last_error_at, &error), // 返回错误结果
                } // 结束代码块
            } // 结束代码块
            #[cfg(test)] // 仅测试环境编译
            Job::Flush(ack) => { // 匹配分支处理
                if let Some(frames) = frames.as_mut() { // 模式匹配条件分支
                    if let Err(error) = frames.flush() { // 模式匹配条件分支
                        warn!(%error, "录屏索引冲刷失败"); // 记录运行日志
                    } // 结束代码块
                } // 结束代码块
                let _ = ack.send(index.load(Ordering::Relaxed)); // 绑定变量 _
            } // 结束代码块
            Job::Stop => break, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    let summary = serde_json::json!({ // 绑定变量 summary
        "format": 1, // 执行语句
        "codec": "jpeg", // 执行语句
        "frames": recorded, // 执行语句
        "width": canvas_size.map(|(width, _)| width), // 执行语句
        "height": canvas_size.map(|(_, height)| height), // 执行语句
    }); // 结束代码块
    let write = std::fs::write(dir.join("recording.json"), summary.to_string()).and_then(|()| { // 绑定变量 write
        frames // 执行语句
            .as_mut() // 调用方法 as_mut
            .map(|frames| frames.flush()) // 映射转换值
            .unwrap_or(Ok(())) // 调用方法 unwrap_or
    }); // 结束代码块
    if let Err(error) = write { // 模式匹配条件分支
        debug!(%error, "recording summary flush failed"); // 记录运行日志
    } // 结束代码块
} // 结束代码块

#[allow(clippy::too_many_arguments)] // 忽略指定编译警告
fn record_frame( // 定义函数 record_frame
    dir: &Path, // 字段/参数 dir
    codec: Codec, // 字段/参数 codec
    width: u32, // 字段/参数 width
    height: u32, // 字段/参数 height
    jpeg: &[u8], // 字段/参数 jpeg
    rect: Option<FrameRectInfo>, // 字段/参数 rect
    timestamp_ms: u64, // 字段/参数 timestamp_ms
    canvas: &mut Vec<u8>, // 字段/参数 canvas
    canvas_size: &mut Option<(u32, u32)>, // 字段/参数 canvas_size
    frames: Option<&mut BufWriter<File>>, // 字段/参数 frames
    recorded: u64, // 字段/参数 recorded
    last_error_at: &mut Option<Instant>, // 字段/参数 last_error_at
) -> Result<bool, String> { // 执行语句
    if codec != Codec::Jpeg { // 条件判断
        warn_throttled( // 调用 warn_throttled
            last_error_at, // 传入或列举 last_error_at
            "本地录屏需要 JPEG 视频流：H.264 会话跳过录制", // 执行语句
        ); // 执行语句
        return Ok(false); // 返回结果
    } // 结束代码块
    let encoded = match rect { // 绑定变量 encoded
        None => { // 匹配分支处理
            *canvas = decode_rgba(jpeg, width, height)?; // 赋值 *canvas
            *canvas_size = Some((width, height)); // 赋值 *canvas_size
            jpeg.to_vec() // 执行语句
        } // 结束代码块
        Some(rect) => { // 构造有值选项
            let Some((canvas_width, canvas_height)) = *canvas_size else { // 绑定变量 Some
                warn_throttled(last_error_at, "录屏尚未收到整帧，局部帧已跳过"); // 调用 warn_throttled
                return Ok(false); // 返回结果
            }; // 结束代码块
            if canvas_width != rect.frame_width // 条件判断
                || canvas_height != rect.frame_height // 执行语句
                || width != rect.width // 执行语句
                || height != rect.height // 执行语句
            { // 开始代码块
                canvas.clear(); // 执行语句
                *canvas_size = None; // 赋值 *canvas_size
                warn_throttled(last_error_at, "录屏画布尺寸变化，等待下一个整帧"); // 调用 warn_throttled
                return Ok(false); // 返回结果
            } // 结束代码块
            let patch = decode_rgba(jpeg, width, height)?; // 绑定变量 patch
            if !blit( // 条件判断
                canvas, // 传入或列举 canvas
                canvas_width, // 传入或列举 canvas_width
                canvas_height, // 传入或列举 canvas_height
                rect.x, // 执行语句
                rect.y, // 执行语句
                rect.width, // 执行语句
                rect.height, // 执行语句
                &patch, // 执行语句
            ) { // 执行语句
                warn_throttled(last_error_at, "录屏局部帧越界，已跳过"); // 调用 warn_throttled
                return Ok(false); // 返回结果
            } // 结束代码块
            encode_jpeg(canvas, canvas_width, canvas_height, RECORDING_JPEG_QUALITY)? // 调用 encode_jpeg
        } // 结束代码块
    }; // 结束代码块
    let name = format!("{:08}.jpg", recorded + 1); // 绑定变量 name
    std::fs::write(dir.join(&name), encoded) // 字段/参数 std
        .map_err(|error| format!("写入 {name} 失败: {error}"))?; // 错误处理与转换
    if let Some(frames) = frames { // 模式匹配条件分支
        writeln!( // 执行语句
            frames, // 传入或列举 frames
            "{}", // 执行语句
            serde_json::json!({ // 字段/参数 serde_json
                "seq": recorded + 1, // 执行语句
                "ts_ms": timestamp_ms, // 执行语句
                "file": name, // 执行语句
            }) // 结束代码块
        ) // 结束代码块
        .map_err(|error| format!("写入索引失败: {error}"))?; // 错误处理与转换
    } // 结束代码块
    *last_error_at = None; // 赋值 *last_error_at
    Ok(true) // 返回成功结果
} // 结束代码块

fn warn_throttled(last_error_at: &mut Option<Instant>, message: &str) { // 定义函数 warn_throttled
    let now = Instant::now(); // 绑定变量 now
    if last_error_at.is_none_or(|at| now.saturating_duration_since(at) >= ERROR_LOG_INTERVAL) { // 条件判断
        warn!(message); // 记录运行日志
        *last_error_at = Some(now); // 赋值 *last_error_at
    } // 结束代码块
} // 结束代码块

fn decode_rgba(jpeg: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> { // 定义函数 decode_rgba
    let image = image::load_from_memory(jpeg).map_err(|error| error.to_string())?; // 绑定变量 image
    if image.width() != width || image.height() != height { // 条件判断
        return Err(format!( // 返回结果
            "解码尺寸不符: 期望 {width}x{height} 实际 {}x{}", // 执行语句
            image.width(), // 执行语句
            image.height() // 执行语句
        )); // 执行语句
    } // 结束代码块
    Ok(image.to_rgba8().into_raw()) // 返回成功结果
} // 结束代码块

fn encode_jpeg(rgba: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>, String> { // 定义函数 encode_jpeg
    if rgba.len() != width as usize * height as usize * 4 { // 条件判断
        return Err("画布字节数与尺寸不符".into()); // 返回结果
    } // 结束代码块
    let mut bytes = Vec::new(); // 声明可变变量 bytes
    let mut encoder = Compress::new(ColorSpace::JCS_EXT_RGBA); // 声明可变变量 encoder
    encoder.set_size(width as usize, height as usize); // 执行语句
    encoder.set_quality(f32::from(quality)); // 执行语句
    // 4:4:4 色度采样：录屏画布由整帧与局部帧拼接而成，默认的色度子采样会让小块区域的
    // 饱和色与背景互相串色，重编码后出现明显的偏色。
    for component in encoder.components_mut() { // 遍历循环
        component.h_samp_factor = 1; // 赋值 component.h_samp_factor
        component.v_samp_factor = 1; // 赋值 component.v_samp_factor
    } // 结束代码块
    let mut started = encoder // 声明可变变量 started
        .start_compress(&mut bytes) // 调用方法 start_compress
        .map_err(|error| format!("JPEG 编码失败: {error}"))?; // 错误处理与转换
    started // 执行语句
        .write_scanlines(rgba) // 调用方法 write_scanlines
        .map_err(|error| format!("JPEG 编码失败: {error}"))?; // 错误处理与转换
    started // 执行语句
        .finish() // 调用方法 finish
        .map_err(|error| format!("JPEG 编码失败: {error}"))?; // 错误处理与转换
    Ok(bytes) // 返回成功结果
} // 结束代码块

/// 将 RGBA 局部补丁绘制到持久画布中；若补丁超出画布范围则返回 false。
fn blit( // 定义函数 blit
    canvas: &mut [u8], // 字段/参数 canvas
    canvas_width: u32, // 字段/参数 canvas_width
    canvas_height: u32, // 字段/参数 canvas_height
    x: u32, // 字段/参数 x
    y: u32, // 字段/参数 y
    patch_width: u32, // 字段/参数 patch_width
    patch_height: u32, // 字段/参数 patch_height
    patch: &[u8], // 字段/参数 patch
) -> bool { // 执行语句
    let (canvas_width, canvas_height) = (canvas_width as usize, canvas_height as usize); // 解构绑定变量
    let (x, y) = (x as usize, y as usize); // 解构绑定变量
    let (patch_width, patch_height) = (patch_width as usize, patch_height as usize); // 解构绑定变量
    if canvas_width == 0 // 条件判断
        || canvas_height == 0 // 执行语句
        || patch_width == 0 // 执行语句
        || patch_height == 0 // 执行语句
        || canvas.len() != canvas_width * canvas_height * 4 // 执行语句
        || patch.len() < patch_width * patch_height * 4 // 执行语句
        || x + patch_width > canvas_width // 执行语句
        || y + patch_height > canvas_height // 执行语句
    { // 开始代码块
        return false; // 返回结果
    } // 结束代码块
    for row in 0..patch_height { // 遍历循环
        let source = row * patch_width * 4; // 绑定变量 source
        let target = (y + row) * canvas_width * 4 + x * 4; // 绑定变量 target
        canvas[target..target + patch_width * 4] // 执行语句
            .copy_from_slice(&patch[source..source + patch_width * 4]); // 调用方法 copy_from_slice
    } // 结束代码块
    true // 布尔常量值
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    struct TestDir(PathBuf); // 定义结构体 TestDir

    impl TestDir { // 实现方法或特征
        fn new(tag: &str) -> Self { // 定义函数 new
            let dir = // 绑定变量 dir
                std::env::temp_dir().join(format!("aurora-record-{tag}-{}", std::process::id())); // 字段/参数 std
            let _ = std::fs::remove_dir_all(&dir); // 绑定变量 _
            std::fs::create_dir_all(&dir).unwrap(); // 字段/参数 std
            Self(dir) // 调用 Self
        } // 结束代码块

        fn path(&self, name: &str) -> PathBuf { // 定义函数 path
            self.0.join(name) // 执行语句
        } // 结束代码块
    } // 结束代码块

    impl Drop for TestDir { // 实现方法或特征
        fn drop(&mut self) { // 定义函数 drop
            let _ = std::fs::remove_dir_all(&self.0); // 绑定变量 _
        } // 结束代码块
    } // 结束代码块

    fn rgb(canvas: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] { // 定义函数 rgb
        let index = (y * width + x) as usize * 4; // 绑定变量 index
        [canvas[index], canvas[index + 1], canvas[index + 2]] // 执行语句
    } // 结束代码块

    fn near(actual: [u8; 3], expected: [u8; 3]) -> bool { // 定义函数 near
        actual // 执行语句
            .into_iter() // 调用方法 into_iter
            .zip(expected) // 调用方法 zip
            .all(|(actual, expected)| actual.abs_diff(expected) <= 30) // 调用方法 all
    } // 结束代码块

    fn wait(recorder: &Recorder) { // 定义函数 wait
        let _ = recorder.flush(); // 绑定变量 _
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn full_frames_and_patches_compose_into_recorded_frames() { // 定义函数 full_frames_and_patches_compose_into_recorded_frames
        let dir = TestDir::new("compose"); // 绑定变量 dir
        let mut recorder = Recorder::new(&dir.0).unwrap(); // 声明可变变量 recorder

        // 16x16 全蓝画布。8x8 局部补丁内部远离色度子采样边界，重编码后颜色不会失真。
        const CANVAS: u32 = 16; // 定义常量 CANVAS
        let mut full = vec![0_u8; (CANVAS * CANVAS * 4) as usize]; // 声明可变变量 full
        for pixel in full.chunks_exact_mut(4) { // 遍历循环
            pixel.copy_from_slice(&[10, 20, 240, 255]); // 执行语句
        } // 结束代码块
        let full_jpeg = encode_jpeg(&full, CANVAS, CANVAS, 90).unwrap(); // 绑定变量 full_jpeg
        recorder.push(Codec::Jpeg, CANVAS, CANVAS, &full_jpeg, None, 1_000); // 执行语句
        wait(&recorder); // 调用 wait
        assert_eq!(recorder.frame_count(), 1); // 断言校验结果

        // 位于 (4, 4) 的 8x8 红色补丁。
        let mut patch = vec![0_u8; 8 * 8 * 4]; // 声明可变变量 patch
        for pixel in patch.chunks_exact_mut(4) { // 遍历循环
            pixel.copy_from_slice(&[240, 10, 10, 255]); // 执行语句
        } // 结束代码块
        let patch_jpeg = encode_jpeg(&patch, 8, 8, 90).unwrap(); // 绑定变量 patch_jpeg
        recorder.push( // 执行语句
            Codec::Jpeg, // 执行语句
            8, // 执行语句
            8, // 执行语句
            &patch_jpeg, // 执行语句
            Some(FrameRectInfo { // 构造有值选项
                frame_width: CANVAS, // 字段/参数 frame_width
                frame_height: CANVAS, // 字段/参数 frame_height
                x: 4, // 字段/参数 x
                y: 4, // 字段/参数 y
                width: 8, // 字段/参数 width
                height: 8, // 字段/参数 height
            }), // 执行语句
            2_000, // 执行语句
        ); // 执行语句
        wait(&recorder); // 调用 wait
        assert_eq!(recorder.frame_count(), 2); // 断言校验结果

        let composed = image::open(dir.path("00000002.jpg")) // 绑定变量 composed
            .unwrap() // 提取结果值
            .to_rgba8() // 调用方法 to_rgba8
            .into_raw(); // 调用方法 into_raw
        assert!(near(rgb(&composed, CANVAS, 1, 1), [10, 20, 240])); // 断言校验结果
        assert!(near(rgb(&composed, CANVAS, 3, 3), [10, 20, 240])); // 断言校验结果
        assert!(near(rgb(&composed, CANVAS, 5, 5), [240, 10, 10])); // 断言校验结果
        assert!(near(rgb(&composed, CANVAS, 8, 8), [240, 10, 10])); // 断言校验结果
        assert!(near(rgb(&composed, CANVAS, 15, 0), [10, 20, 240])); // 断言校验结果

        let index = std::fs::read_to_string(dir.path("frames.jsonl")).unwrap(); // 绑定变量 index
        assert_eq!(index.lines().count(), 2); // 断言校验结果
        assert!(index.contains(r#""file":"00000001.jpg""#)); // 断言校验结果
        assert!(index.contains(r#""file":"00000002.jpg""#)); // 断言校验结果

        drop(recorder); // 调用 drop
        let summary = std::fs::read_to_string(dir.path("recording.json")).unwrap(); // 绑定变量 summary
        let summary: serde_json::Value = serde_json::from_str(&summary).unwrap(); // 绑定变量 summary
        assert_eq!(summary["frames"], 2); // 断言校验结果
        assert_eq!(summary["width"], CANVAS); // 断言校验结果
        assert_eq!(summary["height"], CANVAS); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn patches_before_any_full_frame_are_skipped() { // 定义函数 patches_before_any_full_frame_are_skipped
        let dir = TestDir::new("premature"); // 绑定变量 dir
        let mut recorder = Recorder::new(&dir.0).unwrap(); // 声明可变变量 recorder
        let patch_jpeg = encode_jpeg(&[0; 2 * 2 * 4], 2, 2, 90).unwrap(); // 绑定变量 patch_jpeg
        recorder.push( // 执行语句
            Codec::Jpeg, // 执行语句
            2, // 执行语句
            2, // 执行语句
            &patch_jpeg, // 执行语句
            Some(FrameRectInfo { // 构造有值选项
                frame_width: 4, // 字段/参数 frame_width
                frame_height: 4, // 字段/参数 frame_height
                x: 0, // 字段/参数 x
                y: 0, // 字段/参数 y
                width: 2, // 字段/参数 width
                height: 2, // 字段/参数 height
            }), // 执行语句
            1_000, // 执行语句
        ); // 执行语句
        wait(&recorder); // 调用 wait
        assert_eq!(recorder.frame_count(), 0); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn mismatched_canvas_resets_and_h264_is_ignored() { // 定义函数 mismatched_canvas_resets_and_h264_is_ignored
        let dir = TestDir::new("mismatch"); // 绑定变量 dir
        let mut recorder = Recorder::new(&dir.0).unwrap(); // 声明可变变量 recorder
        let full_jpeg = encode_jpeg(&[0; 4 * 4 * 4], 4, 4, 90).unwrap(); // 绑定变量 full_jpeg
        recorder.push(Codec::Jpeg, 4, 4, &full_jpeg, None, 1_000); // 执行语句
        wait(&recorder); // 调用 wait
        assert_eq!(recorder.frame_count(), 1); // 断言校验结果

        let patch_jpeg = encode_jpeg(&[0; 2 * 2 * 4], 2, 2, 90).unwrap(); // 绑定变量 patch_jpeg
        recorder.push( // 执行语句
            Codec::Jpeg, // 执行语句
            2, // 执行语句
            2, // 执行语句
            &patch_jpeg, // 执行语句
            Some(FrameRectInfo { // 构造有值选项
                frame_width: 8, // 字段/参数 frame_width
                frame_height: 8, // 字段/参数 frame_height
                x: 0, // 字段/参数 x
                y: 0, // 字段/参数 y
                width: 2, // 字段/参数 width
                height: 2, // 字段/参数 height
            }), // 执行语句
            2_000, // 执行语句
        ); // 执行语句
        wait(&recorder); // 调用 wait
        assert_eq!(recorder.frame_count(), 1, "mismatched patch is dropped"); // 断言校验结果

        recorder.push(Codec::H264, 4, 4, b"not jpeg", None, 3_000); // 执行语句
        wait(&recorder); // 调用 wait
        assert_eq!(recorder.frame_count(), 1, "H.264 never reaches disk"); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn out_of_bounds_patches_never_corrupt_the_canvas() { // 定义函数 out_of_bounds_patches_never_corrupt_the_canvas
        let mut canvas = vec![7_u8; 8 * 8 * 4]; // 声明可变变量 canvas
        assert!(blit(&mut canvas, 8, 8, 6, 6, 2, 2, &[0; 2 * 2 * 4])); // 断言校验结果
        assert!(!blit(&mut canvas, 8, 8, 7, 0, 2, 2, &[0; 2 * 2 * 4])); // 断言校验结果
        assert!(!blit(&mut canvas, 8, 8, 0, 7, 2, 2, &[0; 2 * 2 * 4])); // 断言校验结果
        assert!(!blit(&mut canvas, 8, 8, 0, 0, 2, 2, &[0; 1])); // 断言校验结果
        assert!(canvas.iter().all(|byte| *byte == 7 || *byte == 0)); // 断言校验结果
    } // 结束代码块
} // 结束代码块
