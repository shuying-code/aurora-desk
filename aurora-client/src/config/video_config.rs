//! 视频编解码参数配置（对应 Java 工程中的 `com.aurora.client.config` 包）。

//! 视频编解码配置（对应 Java 工程中的 `config` 包）。

use std::{env, sync::OnceLock, time::Duration};

pub const MAX_PIXELS: usize = 7680 * 4320;
pub const MIN_BITRATE: u64 = 400_000;
/// 默认 H.264 码率上限（100 Mbps）：取消低码率限制，保留高画质细节；
/// 可通过 `AURORA_H264_MAX_BITRATE`（bps）覆盖。
pub const DEFAULT_MAX_BITRATE: u64 = 100_000_000;
/// 默认 GOP 长度：约 2 秒（60fps 下为 120 帧）一个关键帧。
pub const DEFAULT_GOP_SIZE: u32 = 120;
pub const DEFAULT_ENCODER_PREROLL: usize = 1;
pub const DEFAULT_DECODER_PREROLL: usize = 1;

pub const START_TIMEOUT: Duration = Duration::from_secs(2);
pub const FRAME_TIMEOUT: Duration = Duration::from_millis(800);
pub const PREROLL_DRAIN: Duration = Duration::from_millis(250);
pub const STARTUP_PRIME_WAIT: Duration = Duration::from_millis(350);
pub const STEADY_PRIME_WAIT: Duration = Duration::from_millis(120);

use crate::model::PixelFormat;

/// 视频编码器运行时配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoEncoderConfig {
    /// 关键帧间隔（帧数）。大于 1 时启用 P 帧帧间预测压缩。
    pub gop_size: u32,
    /// 最大码率上限（bps）。
    pub max_bitrate: u64,
    /// 启动阶段预热帧数，越小首帧延迟越低。
    pub preroll: usize,
    /// 输入像素格式；NV12 可直接送入硬件编码器，绕过 CPU 色彩转换。
    pub input_format: PixelFormat,
}

impl Default for VideoEncoderConfig {
    fn default() -> Self {
        Self {
            gop_size: gop_size(),
            max_bitrate: max_bitrate(),
            preroll: DEFAULT_ENCODER_PREROLL,
            input_format: PixelFormat::Rgba,
        }
    }
}

pub fn max_bitrate() -> u64 {
    static CAP: OnceLock<u64> = OnceLock::new();
    *CAP.get_or_init(|| {
        env::var("AURORA_H264_MAX_BITRATE")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| *value >= MIN_BITRATE)
            .unwrap_or(DEFAULT_MAX_BITRATE)
    })
}

pub fn gop_size() -> u32 {
    static GOP: OnceLock<u32> = OnceLock::new();
    *GOP.get_or_init(|| {
        env::var("AURORA_H264_GOP")
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|value| *value >= 1)
            .unwrap_or(DEFAULT_GOP_SIZE)
    })
}

/// 根据分辨率和质量计算目标码率。
pub fn target_bitrate(width: u32, height: u32, quality: u8, cap: u64) -> u64 {
    (u64::from(width) * u64::from(height) * u64::from(quality.clamp(20, 100)) / 12)
        .clamp(MIN_BITRATE, cap.max(MIN_BITRATE))
}
