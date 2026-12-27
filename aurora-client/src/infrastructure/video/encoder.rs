//! H.264 硬件/软件视频编码器封装（对应 Java 工程中的 `infrastructure.video` 层）。

//! 低延迟 H.264 硬件编码器（支持长 GOP P 帧压缩与关键帧识别）。

use std::{
    io::{self, Read},
    path::Path,
    sync::Arc,
};

use anyhow::{anyhow, bail, Context, Result};
use aurora_common::proto::MAX_FRAME_BYTES;

use crate::{
    infrastructure::video::{frame_size, pipe::Pipe},
    config::{target_bitrate, VideoEncoderConfig, MIN_BITRATE},
    model::{EncodedPacket, EncoderBackend, Gpu, PixelFormat},
    service::video_probe_service::{encoder_backends, ffmpeg, gpus, supports_encoder_option, vaapi_device},
};

const NAL_NON_IDR: u32 = 1 << 1;
const NAL_IDR: u32 = 1 << 5;
const NAL_SPS: u32 = 1 << 7;
const NAL_PPS: u32 = 1 << 8;

/// 扫描 Annex B 字节流中的 NAL 类型位掩码。
pub(crate) fn scan_nal_types(packet: &[u8]) -> u32 {
    let mut types = 0_u32;
    let mut i = 0;
    while i + 3 < packet.len() {
        if packet[i] == 0 && packet[i + 1] == 0 {
            if packet[i + 2] == 1 {
                types |= 1 << (packet[i + 3] & 31);
                i += 4;
                continue;
            }
            if i + 4 < packet.len() && packet[i + 2] == 0 && packet[i + 3] == 1 {
                types |= 1 << (packet[i + 4] & 31);
                i += 5;
                continue;
            }
        }
        i += 1;
    }
    types
}

/// 校验并分类 H.264 输出帧。
///
/// - 首帧（`require_keyframe == true`）必须同时包含 IDR、SPS 和 PPS，确保解码器可独立初始化；
/// - 后续普通帧允许是 IDR 关键帧或 P 帧（non-IDR VCL slice）。
pub fn classify_h264_packet(packet: &[u8], require_keyframe: bool) -> Result<bool> {
    let types = scan_nal_types(packet);
    let is_keyframe = types & NAL_IDR != 0;
    if require_keyframe {
        const REQUIRED: u32 = NAL_IDR | NAL_SPS | NAL_PPS;
        if types & REQUIRED != REQUIRED {
            bail!("hardware encoder returned a frame without IDR, SPS or PPS");
        }
    } else if types & (NAL_IDR | NAL_NON_IDR) == 0 {
        bail!("hardware encoder returned a packet without VCL slice data");
    }
    Ok(is_keyframe)
}

/// 构造编码器核心参数（抽离纯函数便于单元测试断言 GOP / low_delay / NV12 参数）。
pub(crate) fn build_encoder_args(
    width: u32,
    height: u32,
    quality: u8,
    codec_name: &str,
    config: &VideoEncoderConfig,
    has_maxrate: bool,
) -> Vec<String> {
    let size = format!("{width}x{height}");
    let bitrate = target_bitrate(width, height, quality, config.max_bitrate);
    let input_pix_fmt = match config.input_format {
        PixelFormat::Rgba => "rgba",
        PixelFormat::Nv12 => "nv12",
    };
    let vf: Option<&'static str> = match (config.input_format, codec_name) {
        (PixelFormat::Nv12, "h264_vaapi" | "h264_d3d12va") => Some("hwupload"),
        // NV12 直通主流硬件编码器（AMF/NVENC/QSV/MF/VideoToolbox/RKMPP/V4L2M2M/OMX）：
        // 零 CPU swscale 开销。
        (PixelFormat::Nv12, _) => None,
        (PixelFormat::Rgba, "h264_vaapi" | "h264_d3d12va") => Some(
            "crop=trunc(iw/2)*2:trunc(ih/2)*2,scale=in_range=full:out_color_matrix=bt709:out_range=tv,format=nv12,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv,hwupload",
        ),
        (PixelFormat::Rgba, _) => Some(
            "crop=trunc(iw/2)*2:trunc(ih/2)*2,scale=in_range=full:out_color_matrix=bt709:out_range=tv,format=nv12,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
        ),
    };
    let mut args: Vec<String> = [
        "-f",
        "rawvideo",
        "-pixel_format",
        input_pix_fmt,
        "-video_size",
        &size,
        "-framerate",
        "60",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    // 标注输入 NV12 为 BT.709 limited-range：必须在 `-i` 之前声明，避免 AMD AMF
    // 把未标注的 NV12 误判为 BT.601 并二次转换导致亮度/色度偏移。
    if config.input_format == PixelFormat::Nv12 {
        args.extend([
            "-color_primaries".into(),
            "bt709".into(),
            "-color_trc".into(),
            "bt709".into(),
            "-colorspace".into(),
            "bt709".into(),
            "-color_range".into(),
            "tv".into(),
        ]);
    }
    args.extend(["-i".into(), "pipe:0".into(), "-an".into()]);
    if let Some(vf) = vf {
        if config.input_format == PixelFormat::Rgba {
            args.extend(["-filter_threads".into(), "2".into()]);
        }
        args.extend(["-vf".into(), vf.into()]);
    }
    args.extend([
        "-c:v".into(),
        codec_name.into(),
        "-threads".into(),
        "1".into(),
        "-g".into(),
        config.gop_size.max(1).to_string(),
        "-bf".into(),
        "0".into(),
        "-flags".into(),
        "+low_delay".into(),
        "-b:v".into(),
        bitrate.to_string(),
    ]);
    if has_maxrate {
        args.extend([
            "-maxrate".into(),
            bitrate
                .saturating_mul(2)
                .min(config.max_bitrate.max(bitrate))
                .to_string(),
            "-bufsize".into(),
            bitrate.max(MIN_BITRATE).to_string(),
        ]);
    }
    args
}

pub struct Encoder<T: AsRef<[u8]> + Send + Sync + 'static> {
    pipe: Pipe<Arc<T>>,
    config: VideoEncoderConfig,
    emitted_keyframe: bool,
    pub codec_name: &'static str,
    pub width: u32,
    pub height: u32,
}

impl<T: AsRef<[u8]> + Send + Sync + 'static> Encoder<T> {
    /// 打开编码器并编码首帧（使用默认低延迟长 GOP 配置）。
    pub fn open(
        path: &Path,
        width: u32,
        height: u32,
        quality: u8,
        first: Arc<T>,
    ) -> Result<(Self, Vec<u8>)> {
        let (encoder, packet) = Self::open_with_config(
            path,
            width,
            height,
            quality,
            VideoEncoderConfig::default(),
            first,
        )?;
        Ok((encoder, packet.data))
    }

    /// 使用自定义配置打开编码器并返回首帧 [`EncodedPacket`]。
    pub fn open_with_config(
        path: &Path,
        width: u32,
        height: u32,
        quality: u8,
        config: VideoEncoderConfig,
        first: Arc<T>,
    ) -> Result<(Self, EncodedPacket)> {
        let input_len = frame_size(width, height, config.input_format)?;
        if first.as_ref().as_ref().len() != input_len {
            bail!("invalid encoder input size");
        }
        let gpus = gpus();
        let backends = encoder_backends(gpus);
        let mut last_error = None;
        for backend in &backends {
            let codec_name = backend.codec_name;
            match Self::start(path, width, height, quality, config, backend, gpus)
                .and_then(|mut encoder| Ok((encoder.encode_packet(first.clone())?, encoder)))
            {
                Ok((packet, encoder)) => {
                    log::info!(
                        "H.264 hardware encoder: {codec_name} {}x{} fmt={:?} gop={} bitrate_cap={} preroll={}",
                        encoder.width,
                        encoder.height,
                        config.input_format,
                        config.gop_size,
                        config.max_bitrate,
                        config.preroll,
                    );
                    return Ok((encoder, packet));
                }
                Err(error) => {
                    log::debug!("H.264 encoder {codec_name} unavailable: {error:#}");
                    last_error = Some(error);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("no hardware encoder")))
    }

    fn start(
        path: &Path,
        width: u32,
        height: u32,
        quality: u8,
        config: VideoEncoderConfig,
        backend: &EncoderBackend,
        gpus: &[Gpu],
    ) -> Result<Self> {
        let codec_name = backend.codec_name;
        let mut command = ffmpeg(path);
        if codec_name == "h264_vaapi" {
            command
                .arg("-vaapi_device")
                .arg(vaapi_device(gpus).context("VAAPI render node unavailable")?);
        } else if codec_name == "h264_d3d12va" {
            let init = match backend.device {
                Some((_, adapter)) if adapter > 0 => format!("d3d12va=d3d12:{adapter}"),
                _ => "d3d12va=d3d12".to_string(),
            };
            command
                .arg("-init_hw_device")
                .arg(init)
                .args(["-filter_hw_device", "d3d12"]);
        }
        let has_maxrate = supports_encoder_option(path, codec_name, "maxrate");
        command.args(build_encoder_args(
            width,
            height,
            quality,
            codec_name,
            &config,
            has_maxrate,
        ));
        if codec_name != "h264_d3d12va" {
            if let Some((option_name, adapter)) = backend.device {
                if adapter > 0 && supports_encoder_option(path, codec_name, option_name) {
                    command
                        .arg(format!("-{option_name}"))
                        .arg(adapter.to_string());
                }
            }
        }
        command.args(backend.options);
        if codec_name == "h264_amf" {
            for (opt, val) in [
                ("async_depth", "1"),
                ("preanalysis", "0"),
                ("vbaq", "0"),
            ] {
                if supports_encoder_option(path, codec_name, opt) {
                    command.args([format!("-{opt}"), val.to_string()]);
                }
            }
        } else if codec_name == "h264_mf" && supports_encoder_option(path, codec_name, "rate_control")
        {
            command.args(["-rate_control", "ld_vbr"]);
        }
        command.args([
            "-bsf:v",
            "dump_extra=freq=keyframe",
            "-fps_mode",
            "passthrough",
            "-f",
            "avi",
            "-flush_packets",
            "1",
            "pipe:1",
        ]);
        let mut started = false;
        let pipe = Pipe::new(
            &mut command,
            |input, rgba: Arc<T>| input.write_all(rgba.as_ref().as_ref()),
            move |output| read_avi_packet(output, &mut started),
        )?;
        Ok(Self {
            pipe,
            config,
            emitted_keyframe: false,
            codec_name,
            width: width & !1,
            height: height & !1,
        })
    }

    pub fn in_flight(&self) -> usize {
        self.pipe.in_flight()
    }

    /// 兼容旧签名：编码一帧并返回字节流。
    pub fn encode(&mut self, rgba: Arc<T>) -> Result<Vec<u8>> {
        Ok(self.encode_packet(rgba)?.data)
    }

    /// 编码一帧并返回携带关键帧标志的 [`EncodedPacket`]。
    pub fn encode_packet(&mut self, rgba: Arc<T>) -> Result<EncodedPacket> {
        let max_in_flight = self.config.preroll.max(2);
        let mut packet = self.pipe.process_stream(rgba.clone(), max_in_flight)?;
        let require_keyframe = !self.emitted_keyframe;
        if !require_keyframe && classify_h264_packet(&packet, false).is_err() {
            // 部分硬件编码器（如 h264_mf）在分辨率切换后偶发先输出 AUD/SEI 非 VCL 包；
            // 最多再读 2 个包跳过纯元数据帧，避免误判硬件编码失败回退 JPEG。
            for _ in 0..2 {
                let next = self.pipe.process_stream(rgba.clone(), max_in_flight)?;
                if let Ok(is_keyframe) = classify_h264_packet(&next, false) {
                    packet.extend_from_slice(&next);
                    if is_keyframe {
                        self.emitted_keyframe = true;
                    }
                    return Ok(EncodedPacket {
                        data: packet,
                        is_keyframe,
                    });
                }
                packet.extend_from_slice(&next);
            }
        }
        let is_keyframe = classify_h264_packet(&packet, require_keyframe)?;
        if is_keyframe {
            self.emitted_keyframe = true;
        }
        Ok(EncodedPacket {
            data: packet,
            is_keyframe,
        })
    }
}

fn read_avi_packet(read: &mut dyn Read, started: &mut bool) -> io::Result<Vec<u8>> {
    fn invalid() -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, "unexpected AVI stream")
    }
    if !*started {
        let mut header = [0; 12];
        read.read_exact(&mut header)?;
        if &header[..4] != b"RIFF" || &header[8..] != b"AVI " {
            return Err(invalid());
        }
    }
    loop {
        let mut header = [0; 8];
        read.read_exact(&mut header)?;
        let mut len = u32::from_le_bytes(header[4..].try_into().expect("four bytes")) as usize;
        let pad = len % 2;
        if &header[..4] == b"LIST" {
            let mut kind = [0; 4];
            read.read_exact(&mut kind)?;
            if &kind == b"movi" {
                *started = true;
                continue;
            }
            len = len.checked_sub(4).ok_or_else(invalid)?;
        }
        if len > MAX_FRAME_BYTES {
            return Err(invalid());
        }
        if *started && &header[..4] == b"00dc" && len > 0 {
            let mut data = vec![0; len];
            read.read_exact(&mut data)?;
            if pad != 0 {
                read.read_exact(&mut [0])?;
            }
            return Ok(data);
        }
        let skipped = io::copy(&mut read.take((len + pad) as u64), &mut io::sink())?;
        if skipped != (len + pad) as u64 {
            return Err(invalid());
        }
    }
}
