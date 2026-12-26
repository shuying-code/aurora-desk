//! 编解码器实现层（对应 Java 工程中的 `codec` 包）。

mod decoder;
mod encoder;
mod pipe;

pub use decoder::Decoder;
pub use encoder::{classify_h264_packet, Encoder};
#[cfg(test)]
pub(crate) use encoder::build_encoder_args;

use anyhow::{bail, Result};

pub(crate) fn raw_size(width: u32, height: u32) -> Result<usize> {
    if !(2..=3840).contains(&width) || !(2..=4320).contains(&height) {
        bail!("unsupported H.264 dimensions {width}x{height}");
    }
    Ok(width as usize * height as usize * 4)
}
