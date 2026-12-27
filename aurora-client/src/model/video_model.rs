//! GPU 设备与视频编解码后端数据模型（对应 Java 工程中的 `com.aurora.client.model` 包）。

//! 视频领域模型与 DTO（对应 Java 工程中的 `model` 包）。

pub use crate::infrastructure::video::gpu_detector::{Gpu, GpuKind, GpuVendor};

/// 原始像素格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PixelFormat {
    #[default]
    Rgba,
    Nv12,
}

/// 经 GPU 适配排序后的硬件编码器后端描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncoderBackend {
    pub codec_name: &'static str,
    pub options: &'static [&'static str],
    pub device: Option<(&'static str, u32)>,
}

/// 硬件解码器调用模式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeMode {
    /// 通用 `h264` 解码器配合 `-hwaccel <accel> -hwaccel_output_format <hw_format>`。
    HwAccel {
        accel: &'static str,
        hw_format: &'static str,
        device: Option<u32>,
    },
    /// 专用硬件解码器（`-c:v <codec_name>`，如 `h264_rkmpp`、`h264_v4l2m2m`、`h264_amf`）。
    Codec {
        codec_name: &'static str,
    },
}

/// 硬件解码器后端描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeBackend {
    pub name: &'static str,
    pub mode: DecodeMode,
}

impl DecodeBackend {
    pub fn hwaccel(name: &'static str, hw_format: &'static str, device: Option<u32>) -> Self {
        Self {
            name,
            mode: DecodeMode::HwAccel {
                accel: name,
                hw_format,
                device,
            },
        }
    }

    pub fn codec(codec_name: &'static str) -> Self {
        Self {
            name: codec_name,
            mode: DecodeMode::Codec { codec_name },
        }
    }

    pub fn label(&self) -> String {
        match self.mode {
            DecodeMode::HwAccel {
                accel,
                device: Some(index),
                ..
            } => format!("{accel} (device {index})"),
            DecodeMode::HwAccel { accel, .. } => accel.to_string(),
            DecodeMode::Codec { codec_name } => codec_name.to_string(),
        }
    }
}

/// 单帧编码输出数据包。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedPacket {
    /// Annex B H.264 访问单元字节流。
    pub data: Vec<u8>,
    /// 是否包含 IDR 关键帧（NAL type 5）。
    pub is_keyframe: bool,
}
