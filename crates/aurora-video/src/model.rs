//! 视频领域模型与 DTO（对应 Java 工程中的 `model` 包）。

pub use crate::gpu::{Gpu, GpuVendor};

/// 经 GPU 适配排序后的硬件编码器后端描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncoderBackend {
    pub codec_name: &'static str,
    pub options: &'static [&'static str],
    pub device: Option<(&'static str, u32)>,
}

/// 硬件解码器后端描述：`(hwaccel_name, hwaccel_output_format)`。
pub type DecodeBackend = (&'static str, &'static str);

/// 单帧编码输出数据包。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedPacket {
    /// Annex B H.264 访问单元字节流。
    pub data: Vec<u8>,
    /// 是否包含 IDR 关键帧（NAL type 5）。
    pub is_keyframe: bool,
}
