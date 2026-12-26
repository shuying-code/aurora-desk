//! 视频编解码配置（对应 Java 工程中的 `config` 包）。

use std::{env, sync::OnceLock, time::Duration};

pub const MAX_PIXELS: usize = 3840 * 4320;
pub const MIN_BITRATE: u64 = 400_000;
/// 默认 H.264 码率上限（12 Mbps）。
///
/// 原先 27 Mbps 在常见公网上行带宽下容易引发持续排队与高延迟；
/// 配合长 GOP（P 帧压缩），12 Mbps 足以支撑清晰流畅的桌面传输。
/// 高带宽局域网可通过 `AURORA_H264_MAX_BITRATE`（bps）覆盖。
pub const DEFAULT_MAX_BITRATE: u64 = 12_000_000;
/// 默认 GOP 长度：约 2 秒（60fps 下为 120 帧）一个关键帧。
pub const DEFAULT_GOP_SIZE: u32 = 120;
pub const DEFAULT_ENCODER_PREROLL: usize = 1;
pub const DEFAULT_DECODER_PREROLL: usize = 1;

pub const START_TIMEOUT: Duration = Duration::from_secs(2);
pub const FRAME_TIMEOUT: Duration = Duration::from_millis(800);
pub const PREROLL_DRAIN: Duration = Duration::from_millis(250);
pub const STARTUP_PRIME_WAIT: Duration = Duration::from_millis(350);
pub const STEADY_PRIME_WAIT: Duration = Duration::from_millis(120);

/// 视频编码器运行时配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoEncoderConfig {
    /// 关键帧间隔（帧数）。大于 1 时启用 P 帧帧间预测压缩。
    pub gop_size: u32,
    /// 最大码率上限（bps）。
    pub max_bitrate: u64,
    /// 启动阶段预热帧数，越小首帧延迟越低。
    pub preroll: usize,
}

impl Default for VideoEncoderConfig {
    fn default() -> Self {
        Self {
            gop_size: gop_size(),
            max_bitrate: max_bitrate(),
            preroll: DEFAULT_ENCODER_PREROLL,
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
    (u64::from(width) * u64::from(height) * u64::from(quality.clamp(20, 92)) / 24)
        .clamp(MIN_BITRATE, cap.max(MIN_BITRATE))
}
