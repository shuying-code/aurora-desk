//! 编解码器实现层（对应 Java 工程中的 `codec` 包）。

mod decoder;
mod encoder;
mod pipe;

pub use decoder::Decoder;
pub use encoder::{classify_h264_packet, Encoder};
#[cfg(test)]
pub(crate) use encoder::build_encoder_args;

use anyhow::{bail, Result};

use crate::model::PixelFormat;

pub(crate) fn raw_size(width: u32, height: u32) -> Result<usize> {
    if !(2..=4096).contains(&width) || !(2..=4320).contains(&height) {
        bail!("unsupported H.264 dimensions {width}x{height}");
    }
    Ok(width as usize * height as usize * 4)
}

pub(crate) fn nv12_size(width: u32, height: u32) -> Result<usize> {
    if !(2..=4096).contains(&width)
        || !(2..=4320).contains(&height)
        || width % 2 != 0
        || height % 2 != 0
    {
        bail!("unsupported NV12 dimensions {width}x{height}");
    }
    Ok(width as usize * height as usize * 3 / 2)
}

pub(crate) fn frame_size(width: u32, height: u32, format: PixelFormat) -> Result<usize> {
    match format {
        PixelFormat::Rgba => raw_size(width, height),
        PixelFormat::Nv12 => nv12_size(width, height),
    }
}

/// 将 BT.709 limited-range NV12 转换为 RGBA8（alpha 固定 255）。
pub fn nv12_to_rgba(nv12: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let expected = nv12_size(width, height)?;
    if nv12.len() != expected {
        bail!("invalid NV12 buffer size: got {}, expected {expected}", nv12.len());
    }
    let w = width as usize;
    let h = height as usize;
    let y_plane = &nv12[..w * h];
    let uv_plane = &nv12[w * h..];
    let mut rgba = vec![255u8; w * h * 4];
    for row in 0..h {
        let y_row = &y_plane[row * w..(row + 1) * w];
        let uv_row = &uv_plane[(row / 2) * w..((row / 2) + 1) * w];
        let out_row = &mut rgba[row * w * 4..(row + 1) * w * 4];
        for col_pair in 0..(w / 2) {
            let cb = i32::from(uv_row[col_pair * 2]) - 128;
            let cr = i32::from(uv_row[col_pair * 2 + 1]) - 128;
            // BT.709 limited range integer approximation (scaled by 256)
            let r_delta = (459 * cr) >> 8;
            let g_delta = (-54 * cb - 136 * cr) >> 8;
            let b_delta = (541 * cb) >> 8;

            for dx in 0..2 {
                let x = col_pair * 2 + dx;
                let y = (i32::from(y_row[x]) - 16).max(0);
                let c = (298 * y) >> 8;
                let dst = &mut out_row[x * 4..x * 4 + 4];
                dst[0] = (c + r_delta).clamp(0, 255) as u8;
                dst[1] = (c + g_delta).clamp(0, 255) as u8;
                dst[2] = (c + b_delta).clamp(0, 255) as u8;
                dst[3] = 255;
            }
        }
    }
    Ok(rgba)
}
