//! 被控端 GPU 编码器池与自适应码率服务（对应 Java 工程中的 `com.aurora.client.service.host` 包）。

use std::{ // 引入模块 std::
    collections::HashMap, // 字段/参数 collections
    path::PathBuf, // 字段/参数 path
    sync::{Arc, Weak}, // 字段/参数 sync
}; // 结束代码块

use aurora_video::{Encoder, PixelFormat}; // 引入模块 aurora_video::
use image::RgbaImage; // 引入模块 image::RgbaImage
use parking_lot::Mutex; // 引入模块 parking_lot::Mutex

use std::time::{Duration, Instant}; // 引入模块 std::time::

use aurora_proto::proto::QualityUpdate; // 引入模块 aurora_proto::proto::QualityUpdate

use crate::system::capture::CapturedImage; // 引入模块 crate::system::capture::CapturedImage

struct EncoderPixels(CapturedImage); // 定义结构体 EncoderPixels

impl AsRef<[u8]> for EncoderPixels { // 实现方法或特征
    fn as_ref(&self) -> &[u8] { // 定义函数 as_ref
        self.0.as_bytes() // 执行语句
    } // 结束代码块
} // 结束代码块

enum WeakPixels { // 定义枚举 WeakPixels
    Rgba(Weak<RgbaImage>), // 调用 Rgba
    Nv12(Weak<Vec<u8>>), // 调用 Nv12
} // 结束代码块

impl WeakPixels { // 实现方法或特征
    fn from_image(image: &CapturedImage) -> Self { // 定义函数 from_image
        match image { // 模式匹配分支
            CapturedImage::Rgba(rgba) => Self::Rgba(Arc::downgrade(rgba)), // 匹配分支处理
            CapturedImage::Nv12 { data, .. } => Self::Nv12(Arc::downgrade(data)), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    fn matches(&self, image: &CapturedImage) -> bool { // 定义函数 matches
        match (self, image) { // 模式匹配分支
            (Self::Rgba(prev), CapturedImage::Rgba(curr)) => prev // 匹配分支处理
                .upgrade() // 调用方法 upgrade
                .is_some_and(|prev| Arc::ptr_eq(&prev, curr)), // 调用方法 is_some_and
            (Self::Nv12(prev), CapturedImage::Nv12 { data, .. }) => prev // 匹配分支处理
                .upgrade() // 调用方法 upgrade
                .is_some_and(|prev| Arc::ptr_eq(&prev, data)), // 调用方法 is_some_and
            _ => false, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

type EncodeProfile = (u32, u32, u8, PixelFormat); // 定义类型别名 EncodeProfile
type HardwareFrame = (u32, u32, Arc<Vec<u8>>); // 定义类型别名 HardwareFrame

pub(crate) struct GpuEncoders { // 定义结构体 GpuEncoders
    ffmpeg: Option<PathBuf>, // 字段/参数 ffmpeg
    slots: Mutex<HashMap<EncodeProfile, Arc<Mutex<EncoderSlot>>>>, // 字段/参数 slots
} // 结束代码块

const KEYFRAME_RESET_COOLDOWN: Duration = Duration::from_secs(2); // 定义常量 KEYFRAME_RESET_COOLDOWN

struct EncoderSlot { // 定义结构体 EncoderSlot
    touched: Instant, // 字段/参数 touched
    encoder: Option<Encoder<EncoderPixels>>, // 字段/参数 encoder
    last: Option<(WeakPixels, HardwareFrame)>, // 字段/参数 last
    retry_at: Option<Instant>, // 字段/参数 retry_at
    last_reset: Option<Instant>, // 字段/参数 last_reset
} // 结束代码块

pub(crate) struct EncodedGpuFrame { // 定义结构体 EncodedGpuFrame
    pub(crate) width: u32, // 字段/参数 width
    pub(crate) height: u32, // 字段/参数 height
    pub(crate) data: Arc<Vec<u8>>, // 字段/参数 data
    pub(crate) fresh: bool, // 字段/参数 fresh
    pub(crate) is_keyframe: bool, // 字段/参数 is_keyframe
    pub(crate) in_flight: usize, // 字段/参数 in_flight
} // 结束代码块

impl GpuEncoders { // 实现方法或特征
    pub(crate) fn new() -> Self { // 定义公开函数 new
        Self { // 构造或分支 Self
            ffmpeg: aurora_video::ffmpeg_path(), // 字段/参数 ffmpeg
            slots: Mutex::default(), // 字段/参数 slots
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn available(&self) -> bool { // 定义公开函数 available
        self.ffmpeg.is_some() // 执行语句
    } // 结束代码块

    /// 立即释放全部硬件编码器进程与 GPU 会话（如最后一个控制端断开后调用）。
    pub(crate) fn release_all(&self) { // 定义公开函数 release_all
        let count = { // 绑定变量 count
            let mut slots = self.slots.lock(); // 声明可变变量 slots
            let n = slots.len(); // 绑定变量 n
            slots.clear(); // 执行语句
            n // 执行语句
        }; // 结束代码块
        if count > 0 { // 条件判断
            tracing::info!(released = count, "released idle hardware encoder slot(s)"); // 记录运行日志
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn encode( // 定义公开函数 encode
        &self, // 执行语句
        pixels: CapturedImage, // 字段/参数 pixels
        quality: u8, // 字段/参数 quality
        force_keyframe: bool, // 字段/参数 force_keyframe
        bypass_cache: bool, // 字段/参数 bypass_cache
    ) -> anyhow::Result<EncodedGpuFrame> { // 执行语句
        let path = self // 绑定变量 path
            .ffmpeg // 调用方法 ffmpeg
            .as_deref() // 调用方法 as_deref
            .ok_or_else(|| anyhow::anyhow!("FFmpeg unavailable"))?; // 错误处理与转换
        let (width, height) = pixels.dimensions(); // 解构绑定变量
        let format = pixels.pixel_format(); // 绑定变量 format
        let slot = { // 绑定变量 slot
            let mut slots = self.slots.lock(); // 声明可变变量 slots
            let key = (width, height, quality, format); // 绑定变量 key
            if !slots.contains_key(&key) { // 条件判断
                // 主动释放闲置的旧分辨率/格式硬件编码器槽位，避免 GPU（如 RX 580）
                // 因并行编码会话数耗尽而退回到慢速 h264_mf 或 JPEG。
                let idle_keys: Vec<EncodeProfile> = slots // 绑定变量 idle_keys
                    .iter() // 调用方法 iter
                    .filter(|(k, s)| **k != key && Arc::strong_count(s) == 1) // 按条件过滤
                    .map(|(k, _)| *k) // 映射转换值
                    .collect(); // 收集为集合
                for idle_key in idle_keys { // 遍历循环
                    slots.remove(&idle_key); // 执行语句
                } // 结束代码块
            } // 结束代码块
            if !slots.contains_key(&key) && slots.len() >= aurora_proto::proto::MAX_ROOM_CLIENTS { // 条件判断
                anyhow::bail!("all hardware encoders are busy"); // 立即返回错误
            } // 结束代码块
            slots // 执行语句
                .entry(key) // 调用方法 entry
                .or_insert_with(|| { // 调用方法 or_insert_with
                    Arc::new(Mutex::new(EncoderSlot { // 执行语句
                        touched: Instant::now(), // 字段/参数 touched
                        encoder: None, // 字段/参数 encoder
                        last: None, // 字段/参数 last
                        retry_at: None, // 字段/参数 retry_at
                        last_reset: None, // 字段/参数 last_reset
                    })) // 执行语句
                }) // 结束代码块
                .clone() // 克隆数据
        }; // 结束代码块
        let mut slot = slot.lock(); // 声明可变变量 slot
        slot.touched = Instant::now(); // 赋值 slot.touched
        let mut reset_applied = false; // 声明可变变量 reset_applied
        if force_keyframe // 条件判断
            && slot.encoder.is_some() // 执行语句
            && slot // 执行语句
                .last_reset // 调用方法 last_reset
                .is_none_or(|at| at.elapsed() >= KEYFRAME_RESET_COOLDOWN) // 调用方法 is_none_or
        { // 开始代码块
            // 长 GOP（P 帧）模式下，关键帧请求触发编码器重置；加 2 秒冷却防止连续重启 FFmpeg 进程。
            slot.encoder = None; // 赋值 slot.encoder
            slot.last = None; // 赋值 slot.last
            reset_applied = true; // 赋值 reset_applied
        } // 结束代码块
        if !reset_applied && !bypass_cache { // 条件判断
            if let Some((previous, frame)) = &slot.last { // 模式匹配条件分支
                if previous.matches(&pixels) { // 条件判断
                    let in_flight = slot.encoder.as_ref().map_or(0, Encoder::in_flight); // 绑定变量 in_flight
                    return Ok(EncodedGpuFrame { // 返回结果
                        width: frame.0, // 字段/参数 width
                        height: frame.1, // 字段/参数 height
                        data: frame.2.clone(), // 字段/参数 data
                        fresh: false, // 字段/参数 fresh
                        is_keyframe: false, // 字段/参数 is_keyframe
                        in_flight, // 传入或列举 in_flight
                    }); // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        if slot.retry_at.is_some_and(|at| Instant::now() < at) { // 条件判断
            anyhow::bail!("hardware encoding unavailable for this resolution"); // 立即返回错误
        } // 结束代码块
        let raw = Arc::new(EncoderPixels(pixels.clone())); // 绑定变量 raw
        let fresh = slot.encoder.is_none(); // 绑定变量 fresh
        let encoded = if let Some(encoder) = &mut slot.encoder { // 绑定变量 encoded
            encoder.encode_packet(raw).map(|packet| { // 执行语句
                ( // 开始代码块
                    encoder.width, // 执行语句
                    encoder.height, // 执行语句
                    Arc::new(packet.data), // 执行语句
                    packet.is_keyframe, // 执行语句
                    encoder.in_flight(), // 执行语句
                ) // 结束代码块
            }) // 结束代码块
        } else { // 否则分支
            let cfg = aurora_video::VideoEncoderConfig { // 绑定变量 cfg
                input_format: format, // 字段/参数 input_format
                ..aurora_video::VideoEncoderConfig::default() // 链式调用
            }; // 结束代码块
            Encoder::open_with_config(path, width, height, quality, cfg, raw).map( // 执行语句
                |(encoder, packet)| { // 执行语句
                    let result = ( // 绑定变量 result
                        encoder.width, // 执行语句
                        encoder.height, // 执行语句
                        Arc::new(packet.data), // 执行语句
                        packet.is_keyframe, // 执行语句
                        encoder.in_flight(), // 执行语句
                    ); // 执行语句
                    slot.encoder = Some(encoder); // 赋值 slot.encoder
                    slot.last_reset = Some(Instant::now()); // 赋值 slot.last_reset
                    result // 执行语句
                }, // 结束代码块
            ) // 结束代码块
        }; // 结束代码块
        match encoded { // 模式匹配分支
            Ok((w, h, data, is_keyframe, in_flight)) => { // 返回成功结果
                let frame = (w, h, data); // 绑定变量 frame
                slot.last = Some((WeakPixels::from_image(&pixels), frame.clone())); // 赋值 slot.last
                Ok(EncodedGpuFrame { // 返回成功结果
                    width: frame.0, // 字段/参数 width
                    height: frame.1, // 字段/参数 height
                    data: frame.2, // 字段/参数 data
                    fresh, // 传入或列举 fresh
                    is_keyframe, // 传入或列举 is_keyframe
                    in_flight, // 传入或列举 in_flight
                }) // 结束代码块
            } // 结束代码块
            Err(error) => { // 返回错误结果
                slot.encoder = None; // 赋值 slot.encoder
                slot.last = None; // 赋值 slot.last
                slot.retry_at = Some(Instant::now() + Duration::from_secs(15)); // 赋值 slot.retry_at
                Err(error) // 返回错误结果
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

const PRESSURE_WINDOW: Duration = Duration::from_secs(2); // 定义常量 PRESSURE_WINDOW
/// 此窗口内出现两次拥塞带宽报告，即可确认链路排空速度低于当前参数需求。
const BANDWIDTH_WINDOW: Duration = Duration::from_secs(2); // 定义常量 BANDWIDTH_WINDOW
/// 每次自适应调整之间保留该最小间隔，避免分辨率切换频率快于硬件编码器启动耗时。
const CHANGE_STEP: Duration = Duration::from_millis(1500); // 定义常量 CHANGE_STEP
const RECOVERY_INTERVAL: Duration = Duration::from_secs(5); // 定义常量 RECOVERY_INTERVAL
/// 恢复分辨率必须有连续多次快速编码支撑，而非两帧高耗时之间偶发的单次安静样本。
const PRODUCE_FAST_FRAMES: u8 = 8; // 定义常量 PRODUCE_FAST_FRAMES
const MAX_LEVEL: u8 = 5; // 定义常量 MAX_LEVEL
const WIDTH_PERCENT: [u32; 6] = [100, 85, 70, 55, 42, 32]; // 定义常量 WIDTH_PERCENT
const QUALITY_STEP: [u8; 6] = [0, 7, 17, 27, 37, 47]; // 定义常量 QUALITY_STEP
/// 自适应降档允许临时低于界面上的 30 fps 下限。若把下限锁死在 30 fps，
/// 用户设为 30 fps 时将无法再降低帧率，拥塞便永远无法恢复。
const MIN_ADAPTIVE_FPS: u32 = 15; // 定义常量 MIN_ADAPTIVE_FPS

pub(crate) struct AdaptiveVideo { // 定义结构体 AdaptiveVideo
    level: u8, // 字段/参数 level
    last_replaced: Option<Instant>, // 字段/参数 last_replaced
    last_slow: Option<Instant>, // 字段/参数 last_slow
    last_congested: Option<Instant>, // 字段/参数 last_congested
    last_change: Instant, // 字段/参数 last_change
    fast_streak: u8, // 字段/参数 fast_streak
} // 结束代码块

impl AdaptiveVideo { // 实现方法或特征
    pub(crate) fn new(now: Instant) -> Self { // 定义公开函数 new
        Self { // 构造或分支 Self
            level: 0, // 字段/参数 level
            last_replaced: None, // 字段/参数 last_replaced
            last_slow: None, // 字段/参数 last_slow
            last_congested: None, // 字段/参数 last_congested
            last_change: now, // 字段/参数 last_change
            fast_streak: 0, // 字段/参数 fast_streak
        } // 结束代码块
    } // 结束代码块

    /// 所有拥塞信号都必须在完整的恢复间隔内保持安静，流才会逐步升回偏好设置。
    fn settled(&self, now: Instant) -> bool { // 定义函数 settled
        [self.last_replaced, self.last_slow, self.last_congested] // 执行语句
            .iter() // 调用方法 iter
            .flatten() // 调用方法 flatten
            .all(|at| now.duration_since(*at) >= RECOVERY_INTERVAL) // 调用方法 all
    } // 结束代码块

    fn level_down(&mut self, now: Instant) -> bool { // 定义函数 level_down
        if self.level >= MAX_LEVEL || now.duration_since(self.last_change) < CHANGE_STEP { // 条件判断
            return false; // 返回结果
        } // 结束代码块
        self.level += 1; // 执行语句
        self.last_change = now; // 赋值 self.last_change
        self.fast_streak = 0; // 赋值 self.fast_streak
        true // 布尔常量值
    } // 结束代码块

    /// 在单次调用中消费同一帧的全部压力信号。每次最多降一档，
    /// 避免同时出现慢编码与慢发送时跳过档位。
    pub(crate) fn observe_pressure( // 定义公开函数 observe_pressure
        &mut self, // 执行语句
        replaced: bool, // 字段/参数 replaced
        slow_encode: bool, // 字段/参数 slow_encode
        slow_delivery: bool, // 字段/参数 slow_delivery
        now: Instant, // 字段/参数 now
    ) -> bool { // 执行语句
        let mut changed = false; // 声明可变变量 changed
        if replaced { // 条件判断
            let previous = self.last_replaced.replace(now); // 绑定变量 previous
            if previous.is_some_and(|at| now.duration_since(at) <= PRESSURE_WINDOW) { // 条件判断
                changed |= self.level_down(now); // 执行语句
            } // 结束代码块
        } // 结束代码块
        if slow_encode { // 条件判断
            // 与 replaced / slow_delivery 一致：要求窗口内连续 2 次慢编码再降档，
            // 避免单帧偶发抖动直接把 4K 硬件编码器推入降档重建风暴。
            let previous = self.last_slow.replace(now); // 绑定变量 previous
            if previous.is_some_and(|at| now.duration_since(at) <= PRESSURE_WINDOW) { // 条件判断
                changed |= self.level_down(now); // 执行语句
            } // 结束代码块
        } // 结束代码块
        if slow_delivery { // 条件判断
            let previous = self.last_congested.replace(now); // 绑定变量 previous
            if previous.is_some_and(|at| now.duration_since(at) <= BANDWIDTH_WINDOW) { // 条件判断
                changed |= self.level_down(now); // 执行语句
            } // 结束代码块
        } // 结束代码块
        if replaced || slow_encode || slow_delivery { // 条件判断
            self.fast_streak = 0; // 赋值 self.fast_streak
        } // 结束代码块
        changed // 执行语句
    } // 结束代码块

    /// 一次性的整帧重同步不能反映稳态编码开销，因此会清零当前的连续快速编码计数。
    pub(crate) fn note_resync(&mut self) { // 定义公开函数 note_resync
        self.fast_streak = 0; // 赋值 self.fast_streak
    } // 结束代码块

    /// 升档恢复需要真实的编码余量、持续的快速编码计数以及平稳的压力历史。
    /// 该操作是独立动作，绝不会在某个压力信号观测到无压力样本时作为副作用触发。
    pub(crate) fn recover(&mut self, fast_encode: bool, now: Instant) -> bool { // 定义公开函数 recover
        if self.level == 0 || !fast_encode { // 条件判断
            self.fast_streak = 0; // 赋值 self.fast_streak
            return false; // 返回结果
        } // 结束代码块
        self.fast_streak = self.fast_streak.saturating_add(1); // 赋值 self.fast_streak
        if self.fast_streak < PRODUCE_FAST_FRAMES // 条件判断
            || now.duration_since(self.last_change) < RECOVERY_INTERVAL // 执行语句
            || !self.settled(now) // 执行语句
        { // 开始代码块
            return false; // 返回结果
        } // 结束代码块
        self.level -= 1; // 执行语句
        self.last_change = now; // 赋值 self.last_change
        self.fast_streak = 0; // 赋值 self.fast_streak
        true // 布尔常量值
    } // 结束代码块

    pub(crate) fn settings(&self, preferred: &QualityUpdate) -> QualityUpdate { // 定义公开函数 settings
        let level = usize::from(self.level).min(MAX_LEVEL as usize); // 绑定变量 level
        // 界面上仍只展示一个“原画质”偏好。但在持续压力下，该偏好也必须同时让步
        // 分辨率与 JPEG 质量：仅降低帧率时每个 4K 关键帧依然很昂贵，编码器会保持
        // 饱和，控制端只能看到个位数 fps。这些档位最终会恢复到精确的偏好值。
        let width = preferred.max_width * WIDTH_PERCENT[level] / 100; // 绑定变量 width
        let quality = preferred // 绑定变量 quality
            .quality // 调用方法 quality
            .saturating_sub(QUALITY_STEP[level]) // 调用方法 saturating_sub
            .max(24); // 调用方法 max
        let fps = u32::from(preferred.target_fps) * (100 - u32::from(self.level) * 10) / 100; // 绑定变量 fps
        QualityUpdate { // 构造或分支 QualityUpdate
            quality, // 传入或列举 quality
            max_width: width.max(preferred.max_width.min(480)), // 字段/参数 max_width
            target_fps: fps.max(MIN_ADAPTIVE_FPS) as u8, // 字段/参数 target_fps
            monitor_id: preferred.monitor_id, // 字段/参数 monitor_id
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn repeated_pressure_reduces_video_and_recovery_is_gradual() { // 定义函数 repeated_pressure_reduces_video_and_recovery_is_gradual
        let start = Instant::now(); // 绑定变量 start
        let mut video = AdaptiveVideo::new(start); // 声明可变变量 video
        let preferred = QualityUpdate { // 绑定变量 preferred
            quality: 92, // 字段/参数 quality
            max_width: 3840, // 字段/参数 max_width
            target_fps: 60, // 字段/参数 target_fps
            monitor_id: Some(2), // 字段/参数 monitor_id
        }; // 结束代码块
        assert!(!video.observe_pressure(true, false, false, start + Duration::from_secs(2))); // 断言校验结果
        assert!(video.observe_pressure(true, false, false, start + Duration::from_millis(2100))); // 断言校验结果
        let reduced = video.settings(&preferred); // 绑定变量 reduced
        assert!(reduced.max_width < preferred.max_width); // 断言校验结果
        assert!(reduced.quality < preferred.quality); // 断言校验结果
        assert!(reduced.target_fps < preferred.target_fps); // 断言校验结果
        assert_eq!(reduced.monitor_id, preferred.monitor_id); // 断言校验结果
        assert!(!video.observe_pressure(false, false, false, start + Duration::from_millis(6500))); // 断言校验结果
        let mut now = start + Duration::from_secs(8); // 声明可变变量 now
        let mut recovered = false; // 声明可变变量 recovered
        for _ in 0..PRODUCE_FAST_FRAMES { // 遍历循环
            recovered |= video.recover(true, now); // 执行语句
            now += Duration::from_millis(20); // 执行语句
        } // 结束代码块
        assert!(recovered); // 断言校验结果
        assert_eq!(video.settings(&preferred), preferred); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn repeated_slow_produce_ticks_reduce_video_and_sustained_fast_produce_recovers() { // 定义函数 repeated_slow_produce_ticks_reduce_video_and_sustained_fast_produce_recovers
        let start = Instant::now(); // 绑定变量 start
        let mut video = AdaptiveVideo::new(start); // 声明可变变量 video
        let preferred = QualityUpdate { // 绑定变量 preferred
            quality: 92, // 字段/参数 quality
            max_width: 3840, // 字段/参数 max_width
            target_fps: 60, // 字段/参数 target_fps
            monitor_id: Some(2), // 字段/参数 monitor_id
        }; // 结束代码块
        // 单次慢帧抖动不误降档，窗口内第 2 次确认才降档。
        assert!(!video.observe_pressure(false, true, false, start + Duration::from_secs(2))); // 断言校验结果
        assert!(video.observe_pressure(false, true, false, start + Duration::from_millis(2500))); // 断言校验结果
        let reduced = video.settings(&preferred); // 绑定变量 reduced
        assert!(reduced.max_width < preferred.max_width); // 断言校验结果
        assert!(reduced.quality < preferred.quality); // 断言校验结果
        assert!(reduced.target_fps < preferred.target_fps); // 断言校验结果
        let mut now = start + Duration::from_secs(8); // 声明可变变量 now
        for _ in 1..PRODUCE_FAST_FRAMES { // 遍历循环
            assert!(!video.recover(true, now)); // 断言校验结果
            now += Duration::from_millis(20); // 执行语句
        } // 结束代码块
        assert!(video.recover(true, now)); // 断言校验结果
        assert_eq!(video.settings(&preferred), preferred); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn produce_recovery_requires_encode_headroom() { // 定义函数 produce_recovery_requires_encode_headroom
        let start = Instant::now(); // 绑定变量 start
        let mut video = AdaptiveVideo::new(start); // 声明可变变量 video
        let preferred = QualityUpdate::default(); // 绑定变量 preferred
        assert!(!video.observe_pressure(false, true, false, start + Duration::from_secs(2))); // 断言校验结果
        assert!(video.observe_pressure(false, true, false, start + Duration::from_millis(2500))); // 断言校验结果
        let reduced = video.settings(&preferred); // 绑定变量 reduced
        assert!(reduced.max_width < preferred.max_width); // 断言校验结果
        assert!(!video.observe_pressure(false, false, false, start + Duration::from_secs(9))); // 断言校验结果
        assert!(!video.recover(false, start + Duration::from_secs(9))); // 断言校验结果
        assert_eq!(video.settings(&preferred).max_width, reduced.max_width); // 断言校验结果
        let mut now = start + Duration::from_secs(10); // 声明可变变量 now
        for _ in 1..PRODUCE_FAST_FRAMES { // 遍历循环
            assert!(!video.recover(true, now)); // 断言校验结果
            now += Duration::from_millis(20); // 执行语句
        } // 结束代码块
        assert!(video.recover(true, now)); // 断言校验结果
        assert_eq!(video.settings(&preferred), preferred); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn resync_frames_break_the_fast_recovery_streak() { // 定义函数 resync_frames_break_the_fast_recovery_streak
        let start = Instant::now(); // 绑定变量 start
        let mut video = AdaptiveVideo::new(start); // 声明可变变量 video
        let preferred = QualityUpdate::default(); // 绑定变量 preferred
        assert!(!video.observe_pressure(false, true, false, start + Duration::from_secs(2))); // 断言校验结果
        assert!(video.observe_pressure(false, true, false, start + Duration::from_millis(2500))); // 断言校验结果
        let reduced = video.settings(&preferred); // 绑定变量 reduced
        assert!(reduced.max_width < preferred.max_width); // 断言校验结果

        let mut now = start + Duration::from_secs(9); // 声明可变变量 now
        for _ in 1..PRODUCE_FAST_FRAMES { // 遍历循环
            assert!(!video.recover(true, now)); // 断言校验结果
            now += Duration::from_millis(20); // 执行语句
        } // 结束代码块
        // 缩放后的关键帧不能作为稳态编码余量的证据。
        video.note_resync(); // 执行语句
        for _ in 1..PRODUCE_FAST_FRAMES { // 遍历循环
            assert!(!video.recover(true, now)); // 断言校验结果
            now += Duration::from_millis(20); // 执行语句
        } // 结束代码块
        assert!(video.recover(true, now)); // 断言校验结果
        assert_eq!(video.settings(&preferred), preferred); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn sustained_low_bandwidth_reduces_video_and_recovers() { // 定义函数 sustained_low_bandwidth_reduces_video_and_recovers
        let start = Instant::now(); // 绑定变量 start
        let mut video = AdaptiveVideo::new(start); // 声明可变变量 video
        let preferred = QualityUpdate { // 绑定变量 preferred
            quality: 92, // 字段/参数 quality
            max_width: 3840, // 字段/参数 max_width
            target_fps: 60, // 字段/参数 target_fps
            monitor_id: Some(2), // 字段/参数 monitor_id
        }; // 结束代码块
        assert!(!video.observe_pressure(false, false, true, start + Duration::from_secs(1))); // 断言校验结果
        assert!(video.observe_pressure(false, false, true, start + Duration::from_millis(1500))); // 断言校验结果
        let reduced = video.settings(&preferred); // 绑定变量 reduced
        assert!(reduced.max_width < preferred.max_width); // 断言校验结果
        assert!(reduced.quality < preferred.quality); // 断言校验结果
        assert!(reduced.target_fps < preferred.target_fps); // 断言校验结果
        let mut now = start + Duration::from_secs(7); // 声明可变变量 now
        let mut recovered = false; // 声明可变变量 recovered
        for _ in 0..PRODUCE_FAST_FRAMES { // 遍历循环
            recovered |= video.recover(true, now); // 执行语句
            now += Duration::from_millis(20); // 执行语句
        } // 结束代码块
        assert!(recovered); // 断言校验结果
        assert_eq!(video.settings(&preferred), preferred); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn recovery_waits_for_every_congestion_signal() { // 定义函数 recovery_waits_for_every_congestion_signal
        let start = Instant::now(); // 绑定变量 start
        let mut video = AdaptiveVideo::new(start); // 声明可变变量 video
        assert!(!video.observe_pressure(false, false, true, start + Duration::from_secs(1))); // 断言校验结果
        assert!(video.observe_pressure(false, false, true, start + Duration::from_millis(1500))); // 断言校验结果
        assert!(!video.observe_pressure(true, false, false, start + Duration::from_secs(3))); // 断言校验结果
        // 带宽已恢复，但近期的写入压力仍将档位锁在低处。
        let mut now = start + Duration::from_secs(7); // 声明可变变量 now
        let mut recovered = false; // 声明可变变量 recovered
        for _ in 0..PRODUCE_FAST_FRAMES { // 遍历循环
            recovered |= video.recover(true, now); // 执行语句
            now += Duration::from_millis(20); // 执行语句
        } // 结束代码块
        assert!(!recovered); // 断言校验结果
        assert_eq!(video.settings(&QualityUpdate::default()).max_width, 6528); // 断言校验结果
        let mut recovered = false; // 声明可变变量 recovered
        now = start + Duration::from_secs(9); // 赋值 now
        for _ in 0..PRODUCE_FAST_FRAMES { // 遍历循环
            recovered |= video.recover(true, now); // 执行语句
            now += Duration::from_millis(20); // 执行语句
        } // 结束代码块
        assert!(recovered); // 断言校验结果
        assert_eq!( // 断言校验结果
            video.settings(&QualityUpdate::default()), // 执行语句
            QualityUpdate::default() // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn non_original_preference_still_adapts_resolution_and_quality() { // 定义函数 non_original_preference_still_adapts_resolution_and_quality
        let start = Instant::now(); // 绑定变量 start
        let mut video = AdaptiveVideo::new(start); // 声明可变变量 video
        let preferred = QualityUpdate { // 绑定变量 preferred
            quality: 80, // 字段/参数 quality
            max_width: 1920, // 字段/参数 max_width
            target_fps: 60, // 字段/参数 target_fps
            monitor_id: None, // 字段/参数 monitor_id
        }; // 结束代码块
        assert!(!video.observe_pressure(true, false, false, start + Duration::from_secs(2))); // 断言校验结果
        assert!(video.observe_pressure(true, false, false, start + Duration::from_millis(2100))); // 断言校验结果
        let reduced = video.settings(&preferred); // 绑定变量 reduced
        assert!(reduced.max_width < preferred.max_width); // 断言校验结果
        assert!(reduced.quality < preferred.quality); // 断言校验结果
        assert!(reduced.target_fps < preferred.target_fps); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn thirty_fps_preference_can_reduce_below_the_ui_minimum() { // 定义函数 thirty_fps_preference_can_reduce_below_the_ui_minimum
        let start = Instant::now(); // 绑定变量 start
        let mut video = AdaptiveVideo::new(start); // 声明可变变量 video
        let preferred = QualityUpdate { // 绑定变量 preferred
            quality: 92, // 字段/参数 quality
            max_width: 3840, // 字段/参数 max_width
            target_fps: 30, // 字段/参数 target_fps
            monitor_id: None, // 字段/参数 monitor_id
        }; // 结束代码块
        assert!(!video.observe_pressure(false, false, true, start + Duration::from_secs(1))); // 断言校验结果
        assert!(video.observe_pressure(false, false, true, start + Duration::from_millis(1500))); // 断言校验结果
        let reduced = video.settings(&preferred); // 绑定变量 reduced
        assert!(reduced.target_fps < preferred.target_fps); // 断言校验结果
        assert!(reduced.target_fps >= MIN_ADAPTIVE_FPS as u8); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn repeated_produce_pressure_can_reach_a_low_latency_4k_delivery_size() { // 定义函数 repeated_produce_pressure_can_reach_a_low_latency_4k_delivery_size
        let start = Instant::now(); // 绑定变量 start
        let mut video = AdaptiveVideo::new(start); // 声明可变变量 video
        let preferred = QualityUpdate { // 绑定变量 preferred
            quality: 92, // 字段/参数 quality
            max_width: 3840, // 字段/参数 max_width
            target_fps: 30, // 字段/参数 target_fps
            monitor_id: None, // 字段/参数 monitor_id
        }; // 结束代码块
        // 初始预热需要至少 1 次确认 + 间隔 CHANGE_STEP(1.5s) 后逐级降档。
        let mut t = start + Duration::from_millis(1600); // 声明可变变量 t
        assert!(!video.observe_pressure(false, true, false, t)); // 断言校验结果
        for _ in 0..MAX_LEVEL { // 遍历循环
            t += Duration::from_millis(1600); // 执行语句
            assert!(video.observe_pressure(false, true, false, t)); // 断言校验结果
        } // 结束代码块
        let reduced = video.settings(&preferred); // 绑定变量 reduced
        assert_eq!(reduced.max_width, 1228); // 断言校验结果
        assert_eq!(reduced.quality, 45); // 断言校验结果
        assert_eq!(reduced.target_fps, MIN_ADAPTIVE_FPS as u8); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn release_all_clears_idle_encoder_slots() { // 定义函数 release_all_clears_idle_encoder_slots
        let encoders = GpuEncoders::new(); // 绑定变量 encoders
        encoders.slots.lock().insert( // 执行语句
            (1920, 1080, 95, PixelFormat::Nv12), // 执行语句
            Arc::new(Mutex::new(EncoderSlot { // 执行语句
                touched: Instant::now(), // 字段/参数 touched
                encoder: None, // 字段/参数 encoder
                last: None, // 字段/参数 last
                retry_at: None, // 字段/参数 retry_at
                last_reset: None, // 字段/参数 last_reset
            })), // 执行语句
        ); // 执行语句
        assert_eq!(encoders.slots.lock().len(), 1); // 断言校验结果
        encoders.release_all(); // 执行语句
        assert!(encoders.slots.lock().is_empty()); // 断言校验结果
    } // 结束代码块
} // 结束代码块
