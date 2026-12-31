//! 视频编解码参数配置（对应 Java 工程中的 `com.aurora.client.config` 包）。

//! 视频编解码配置（对应 Java 工程中的 `config` 包）。

use std::{env, sync::OnceLock, time::Duration}; // 引入模块 std::

pub const MAX_PIXELS: usize = 7680 * 4320; // 定义常量 MAX_PIXELS
pub const MIN_BITRATE: u64 = 400_000; // 定义常量 MIN_BITRATE
/// 默认 H.264 码率上限（100 Mbps）：取消低码率限制，保留高画质细节；
/// 可通过 `AURORA_H264_MAX_BITRATE`（bps）覆盖。
pub const DEFAULT_MAX_BITRATE: u64 = 100_000_000; // 定义常量 DEFAULT_MAX_BITRATE
/// 默认 GOP 长度：约 2 秒（60fps 下为 120 帧）一个关键帧。
pub const DEFAULT_GOP_SIZE: u32 = 120; // 定义常量 DEFAULT_GOP_SIZE
pub const DEFAULT_ENCODER_PREROLL: usize = 1; // 定义常量 DEFAULT_ENCODER_PREROLL
pub const DEFAULT_DECODER_PREROLL: usize = 1; // 定义常量 DEFAULT_DECODER_PREROLL

pub const START_TIMEOUT: Duration = Duration::from_secs(2); // 定义常量 START_TIMEOUT
pub const FRAME_TIMEOUT: Duration = Duration::from_millis(800); // 定义常量 FRAME_TIMEOUT
pub const PREROLL_DRAIN: Duration = Duration::from_millis(250); // 定义常量 PREROLL_DRAIN
pub const STARTUP_PRIME_WAIT: Duration = Duration::from_millis(350); // 定义常量 STARTUP_PRIME_WAIT
pub const STEADY_PRIME_WAIT: Duration = Duration::from_millis(120); // 定义常量 STEADY_PRIME_WAIT

use crate::model::PixelFormat; // 引入模块 crate::model::PixelFormat

/// 视频编码器运行时配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
pub struct VideoEncoderConfig { // 定义结构体 VideoEncoderConfig
    /// 关键帧间隔（帧数）。大于 1 时启用 P 帧帧间预测压缩。
    pub gop_size: u32, // 字段/参数 gop_size
    /// 最大码率上限（bps）。
    pub max_bitrate: u64, // 字段/参数 max_bitrate
    /// 启动阶段预热帧数，越小首帧延迟越低。
    pub preroll: usize, // 字段/参数 preroll
    /// 输入像素格式；NV12 可直接送入硬件编码器，绕过 CPU 色彩转换。
    pub input_format: PixelFormat, // 字段/参数 input_format
} // 结束代码块

impl Default for VideoEncoderConfig { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            gop_size: gop_size(), // 字段/参数 gop_size
            max_bitrate: max_bitrate(), // 字段/参数 max_bitrate
            preroll: DEFAULT_ENCODER_PREROLL, // 字段/参数 preroll
            input_format: PixelFormat::Rgba, // 字段/参数 input_format
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

pub fn max_bitrate() -> u64 { // 定义公开函数 max_bitrate
    static CAP: OnceLock<u64> = OnceLock::new(); // 定义静态变量 CAP
    *CAP.get_or_init(|| { // 执行语句
        env::var("AURORA_H264_MAX_BITRATE") // 字段/参数 env
            .ok() // 调用方法 ok
            .and_then(|value| value.parse::<u64>().ok()) // 映射转换值
            .filter(|value| *value >= MIN_BITRATE) // 按条件过滤
            .unwrap_or(DEFAULT_MAX_BITRATE) // 调用方法 unwrap_or
    }) // 结束代码块
} // 结束代码块

pub fn gop_size() -> u32 { // 定义公开函数 gop_size
    static GOP: OnceLock<u32> = OnceLock::new(); // 定义静态变量 GOP
    *GOP.get_or_init(|| { // 执行语句
        env::var("AURORA_H264_GOP") // 字段/参数 env
            .ok() // 调用方法 ok
            .and_then(|value| value.parse::<u32>().ok()) // 映射转换值
            .filter(|value| *value >= 1) // 按条件过滤
            .unwrap_or(DEFAULT_GOP_SIZE) // 调用方法 unwrap_or
    }) // 结束代码块
} // 结束代码块

/// 根据分辨率和质量计算目标码率。
pub fn target_bitrate(width: u32, height: u32, quality: u8, cap: u64) -> u64 { // 定义公开函数 target_bitrate
    (u64::from(width) * u64::from(height) * u64::from(quality.clamp(20, 100)) / 12) // 执行语句
        .clamp(MIN_BITRATE, cap.max(MIN_BITRATE)) // 调用方法 clamp
} // 结束代码块
