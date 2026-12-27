//! H.264 硬件/软件视频解码器封装（对应 Java 工程中的 `infrastructure.video` 层）。

//! 低延迟 H.264 硬件解码器（支持 RGBA 与 NV12 零转换输出）。

use std::{path::Path, sync::Arc};

use anyhow::{anyhow, bail, Context, Result};
use aurora_common::proto::MAX_FRAME_BYTES;

use crate::{
    infrastructure::video::{frame_size, pipe::Pipe},
    config::{DEFAULT_DECODER_PREROLL, MAX_PIXELS},
    model::{DecodeBackend, DecodeMode, Gpu, PixelFormat},
    service::video_probe_service::{decoder_backends, ffmpeg, gpus, vaapi_device},
};

pub struct Decoder {
    pipe: Pipe<Arc<Vec<u8>>>,
    pub backend_name: &'static str,
    pub output_format: PixelFormat,
    pub width: u32,
    pub height: u32,
}

impl Decoder {
    pub fn open(
        path: &Path,
        width: u32,
        height: u32,
        first: Arc<Vec<u8>>,
    ) -> Result<(Self, Vec<u8>)> {
        Self::open_with_format(path, width, height, PixelFormat::Rgba, first)
    }

    pub fn open_nv12(
        path: &Path,
        width: u32,
        height: u32,
        first: Arc<Vec<u8>>,
    ) -> Result<(Self, Vec<u8>)> {
        Self::open_with_format(path, width, height, PixelFormat::Nv12, first)
    }

    pub fn open_with_format(
        path: &Path,
        width: u32,
        height: u32,
        output_format: PixelFormat,
        first: Arc<Vec<u8>>,
    ) -> Result<(Self, Vec<u8>)> {
        let out_bytes = frame_size(width, height, output_format)?;
        let gpus = gpus();
        let backends = decoder_backends(gpus);
        let mut last_error = None;
        for backend in &backends {
            let label = backend.label();
            match Self::start(path, width, height, out_bytes, output_format, backend, gpus)
                .and_then(|mut decoder| Ok((decoder.decode(first.clone())?, decoder)))
            {
                Ok((pixels, decoder)) => {
                    log::info!(
                        "H.264 hardware decoder: {label} {width}x{height} ({output_format:?})"
                    );
                    return Ok((decoder, pixels));
                }
                Err(error) => {
                    log::debug!("H.264 decoder {label} unavailable: {error:#}");
                    last_error = Some(error);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("no hardware decoder")))
    }

    fn start(
        path: &Path,
        width: u32,
        height: u32,
        out_bytes: usize,
        output_format: PixelFormat,
        backend: &DecodeBackend,
        gpus: &[Gpu],
    ) -> Result<Self> {
        let mut command = ffmpeg(path);
        command.args([
            "-nofind_stream_info",
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-fflags",
            "+nobuffer+noparse+nofillin",
        ]);
        match backend.mode {
            DecodeMode::HwAccel {
                accel,
                hw_format,
                device,
            } => {
                command.args([
                    "-hwaccel",
                    accel,
                    "-hwaccel_output_format",
                    hw_format,
                ]);
                if accel == "vaapi" {
                    command
                        .arg("-hwaccel_device")
                        .arg(vaapi_device(gpus).context("VAAPI render node unavailable")?);
                } else if let Some(idx) = device {
                    if matches!(accel, "d3d11va" | "d3d12va") {
                        command.arg("-hwaccel_device").arg(idx.to_string());
                    }
                }
            }
            DecodeMode::Codec { codec_name } => {
                command.args(["-c:v", codec_name]);
            }
        }
        command.args([
            "-f",
            "avi",
            "-threads",
            "1",
            "-flags",
            "+low_delay",
            "-max_pixels",
            &MAX_PIXELS.to_string(),
            "-i",
            "pipe:0",
            "-map",
            "0:v:0",
            "-an",
        ]);
        match (backend.mode.clone(), output_format) {
            (DecodeMode::HwAccel { .. }, PixelFormat::Nv12) => {
                command.args(["-vf", "hwdownload,format=nv12", "-pix_fmt", "nv12"]);
            }
            (DecodeMode::HwAccel { .. }, PixelFormat::Rgba) => {
                let filter = format!(
                    "hwdownload,format=nv12,scale={width}:{height}:in_color_matrix=bt709:in_range=tv:out_range=full:flags=fast_bilinear,format=rgba"
                );
                command.args(["-filter_threads", "2", "-vf", &filter, "-pix_fmt", "rgba"]);
            }
            (DecodeMode::Codec { .. }, PixelFormat::Nv12) => {
                command.args(["-pix_fmt", "nv12"]);
            }
            (DecodeMode::Codec { .. }, PixelFormat::Rgba) => {
                let filter = format!(
                    "scale={width}:{height}:in_color_matrix=bt709:in_range=tv:out_range=full:flags=fast_bilinear,format=rgba"
                );
                command.args(["-filter_threads", "2", "-vf", &filter, "-pix_fmt", "rgba"]);
            }
        }
        command.args([
            "-threads",
            "1",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-flush_packets",
            "1",
            "pipe:1",
        ]);
        let mut header = Some(avi_header(width, height));
        let pipe = Pipe::new(
            &mut command,
            move |input, packet: Arc<Vec<u8>>| {
                if let Some(header) = header.take() {
                    input.write_all(&header)?;
                }
                input.write_all(b"00dc")?;
                input.write_all(&(packet.len() as u32).to_le_bytes())?;
                input.write_all(&packet)?;
                if packet.len() % 2 != 0 {
                    input.write_all(&[0])?;
                }
                Ok(())
            },
            move |output| {
                let mut pixels = vec![0; out_bytes];
                output.read_exact(&mut pixels)?;
                Ok(pixels)
            },
        )?;
        Ok(Self {
            pipe,
            backend_name: backend.name,
            output_format,
            width,
            height,
        })
    }

    pub fn decode(&mut self, packet: Arc<Vec<u8>>) -> Result<Vec<u8>> {
        if packet.is_empty() || packet.len() > MAX_FRAME_BYTES {
            bail!("invalid H.264 packet size");
        }
        self.pipe.process(packet, DEFAULT_DECODER_PREROLL)
    }
}

/// 最小流式 RIFF AVI 头，为本地 FFmpeg 管道提供显式包边界。
fn avi_header(width: u32, height: u32) -> Vec<u8> {
    fn number(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(tag);
        number(out, payload.len() as u32);
        out.extend_from_slice(payload);
    }
    let mut main = Vec::from(*b"hdrl");
    let mut avi = Vec::new();
    for value in [16_666, 0, 0, 0, 0, 0, 1, 0, width, height, 0, 0, 0, 0] {
        number(&mut avi, value);
    }
    chunk(&mut main, b"avih", &avi);
    let mut stream = Vec::from(*b"strl");
    let mut video = Vec::from(*b"vidsH264");
    for value in [0, 0, 0, 1, 60, 0, 0, 0, u32::MAX, 0, 0, 0] {
        number(&mut video, value);
    }
    chunk(&mut stream, b"strh", &video);
    let mut bitmap = Vec::new();
    for value in [
        40,
        width,
        height,
        1 | 24 << 16,
        u32::from_le_bytes(*b"H264"),
        0,
        0,
        0,
        0,
        0,
    ] {
        number(&mut bitmap, value);
    }
    chunk(&mut stream, b"strf", &bitmap);
    chunk(&mut main, b"LIST", &stream);
    let mut header = Vec::from(*b"RIFF\xff\xff\xff\xffAVI ");
    chunk(&mut header, b"LIST", &main);
    header.extend_from_slice(b"LIST\xff\xff\xff\xffmovi");
    header
}
