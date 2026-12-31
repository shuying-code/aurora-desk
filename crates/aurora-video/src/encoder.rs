//! H.264 硬件/软件视频编码器封装（对应 Java 工程中的 `infrastructure.video` 层）。

//! 低延迟 H.264 硬件编码器（支持长 GOP P 帧压缩与关键帧识别）。

use std::{ // 引入模块 std::
    io::{self, Read}, // 字段/参数 io
    path::Path, // 字段/参数 path
    sync::Arc, // 字段/参数 sync
}; // 结束代码块

use anyhow::{anyhow, bail, Context, Result}; // 引入模块 anyhow::
use aurora_client_core::{ // 引入模块 aurora_client_core::
    config::{target_bitrate, VideoEncoderConfig, MIN_BITRATE}, // 字段/参数 config
    model::{EncodedPacket, EncoderBackend, Gpu, PixelFormat}, // 字段/参数 model
}; // 结束代码块
use aurora_proto::proto::MAX_FRAME_BYTES; // 引入模块 aurora_proto::proto::MAX_FRAME_BYTES

use crate::{ // 引入模块 crate::
    frame_size, // 传入或列举 frame_size
    pipe::Pipe, // 字段/参数 pipe
    video_probe_service::{encoder_backends, ffmpeg, gpus, supports_encoder_option, vaapi_device}, // 字段/参数 video_probe_service
}; // 结束代码块

const NAL_NON_IDR: u32 = 1 << 1; // 定义常量 NAL_NON_IDR
const NAL_IDR: u32 = 1 << 5; // 定义常量 NAL_IDR
const NAL_SPS: u32 = 1 << 7; // 定义常量 NAL_SPS
const NAL_PPS: u32 = 1 << 8; // 定义常量 NAL_PPS

/// 扫描 Annex B 字节流中的 NAL 类型位掩码。
pub(crate) fn scan_nal_types(packet: &[u8]) -> u32 { // 定义公开函数 scan_nal_types
    let mut types = 0_u32; // 声明可变变量 types
    let mut i = 0; // 声明可变变量 i
    while i + 3 < packet.len() { // 条件循环
        if packet[i] == 0 && packet[i + 1] == 0 { // 条件判断
            if packet[i + 2] == 1 { // 条件判断
                types |= 1 << (packet[i + 3] & 31); // 执行语句
                i += 4; // 执行语句
                continue; // 跳过本轮继续循环
            } // 结束代码块
            if i + 4 < packet.len() && packet[i + 2] == 0 && packet[i + 3] == 1 { // 条件判断
                types |= 1 << (packet[i + 4] & 31); // 执行语句
                i += 5; // 执行语句
                continue; // 跳过本轮继续循环
            } // 结束代码块
        } // 结束代码块
        i += 1; // 执行语句
    } // 结束代码块
    types // 执行语句
} // 结束代码块

/// 校验并分类 H.264 输出帧。
///
/// - 首帧（`require_keyframe == true`）必须同时包含 IDR、SPS 和 PPS，确保解码器可独立初始化；
/// - 后续普通帧允许是 IDR 关键帧或 P 帧（non-IDR VCL slice）。
pub fn classify_h264_packet(packet: &[u8], require_keyframe: bool) -> Result<bool> { // 定义公开函数 classify_h264_packet
    let types = scan_nal_types(packet); // 绑定变量 types
    let is_keyframe = types & NAL_IDR != 0; // 绑定变量 is_keyframe
    if require_keyframe { // 条件判断
        const REQUIRED: u32 = NAL_IDR | NAL_SPS | NAL_PPS; // 定义常量 REQUIRED
        if types & REQUIRED != REQUIRED { // 条件判断
            bail!("hardware encoder returned a frame without IDR, SPS or PPS"); // 立即返回错误
        } // 结束代码块
    } else if types & (NAL_IDR | NAL_NON_IDR) == 0 { // 否则若满足条件
        bail!("hardware encoder returned a packet without VCL slice data"); // 立即返回错误
    } // 结束代码块
    Ok(is_keyframe) // 返回成功结果
} // 结束代码块

/// 构造编码器核心参数（抽离纯函数便于单元测试断言 GOP / low_delay / NV12 参数）。
pub(crate) fn build_encoder_args( // 定义公开函数 build_encoder_args
    width: u32, // 字段/参数 width
    height: u32, // 字段/参数 height
    quality: u8, // 字段/参数 quality
    codec_name: &str, // 字段/参数 codec_name
    config: &VideoEncoderConfig, // 字段/参数 config
    has_maxrate: bool, // 字段/参数 has_maxrate
) -> Vec<String> { // 执行语句
    let size = format!("{width}x{height}"); // 绑定变量 size
    let bitrate = target_bitrate(width, height, quality, config.max_bitrate); // 绑定变量 bitrate
    let input_pix_fmt = match config.input_format { // 绑定变量 input_pix_fmt
        PixelFormat::Rgba => "rgba", // 匹配分支处理
        PixelFormat::Nv12 => "nv12", // 匹配分支处理
    }; // 结束代码块
    let vf: Option<&'static str> = match (config.input_format, codec_name) { // 绑定变量 vf
        (PixelFormat::Nv12, "h264_vaapi" | "h264_d3d12va") => Some("hwupload"), // 匹配分支处理
        // NV12 直通主流硬件编码器（AMF/NVENC/QSV/MF/VideoToolbox/RKMPP/V4L2M2M/OMX）：
        // 零 CPU swscale 开销。
        (PixelFormat::Nv12, _) => None, // 匹配分支处理
        (PixelFormat::Rgba, "h264_vaapi" | "h264_d3d12va") => Some( // 匹配分支处理
            "crop=trunc(iw/2)*2:trunc(ih/2)*2,scale=in_range=full:out_color_matrix=bt709:out_range=tv,format=nv12,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv,hwupload", // 执行语句
        ), // 结束代码块
        (PixelFormat::Rgba, _) => Some( // 匹配分支处理
            "crop=trunc(iw/2)*2:trunc(ih/2)*2,scale=in_range=full:out_color_matrix=bt709:out_range=tv,format=nv12,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv", // 执行语句
        ), // 结束代码块
    }; // 结束代码块
    let mut args: Vec<String> = [ // 声明可变变量 args
        "-f", // 执行语句
        "rawvideo", // 执行语句
        "-pixel_format", // 执行语句
        input_pix_fmt, // 传入或列举 input_pix_fmt
        "-video_size", // 执行语句
        &size, // 执行语句
        "-framerate", // 执行语句
        "60", // 执行语句
    ] // 结束代码块
    .into_iter() // 调用方法 into_iter
    .map(String::from) // 映射转换值
    .collect(); // 收集为集合
    // 标注输入 NV12 为 BT.709 limited-range：必须在 `-i` 之前声明，避免 AMD AMF
    // 把未标注的 NV12 误判为 BT.601 并二次转换导致亮度/色度偏移。
    if config.input_format == PixelFormat::Nv12 { // 条件判断
        args.extend([ // 执行语句
            "-color_primaries".into(), // 执行语句
            "bt709".into(), // 执行语句
            "-color_trc".into(), // 执行语句
            "bt709".into(), // 执行语句
            "-colorspace".into(), // 执行语句
            "bt709".into(), // 执行语句
            "-color_range".into(), // 执行语句
            "tv".into(), // 执行语句
        ]); // 执行语句
    } // 结束代码块
    args.extend(["-i".into(), "pipe:0".into(), "-an".into()]); // 执行语句
    if let Some(vf) = vf { // 模式匹配条件分支
        if config.input_format == PixelFormat::Rgba { // 条件判断
            args.extend(["-filter_threads".into(), "2".into()]); // 执行语句
        } // 结束代码块
        args.extend(["-vf".into(), vf.into()]); // 执行语句
    } // 结束代码块
    args.extend([ // 执行语句
        "-c:v".into(), // 执行语句
        codec_name.into(), // 执行语句
        "-threads".into(), // 执行语句
        "1".into(), // 执行语句
        "-g".into(), // 执行语句
        config.gop_size.max(1).to_string(), // 执行语句
        "-bf".into(), // 执行语句
        "0".into(), // 执行语句
        "-flags".into(), // 执行语句
        "+low_delay".into(), // 执行语句
        "-b:v".into(), // 执行语句
        bitrate.to_string(), // 执行语句
    ]); // 执行语句
    if has_maxrate { // 条件判断
        args.extend([ // 执行语句
            "-maxrate".into(), // 执行语句
            bitrate // 执行语句
                .saturating_mul(2) // 调用方法 saturating_mul
                .min(config.max_bitrate.max(bitrate)) // 调用方法 min
                .to_string(), // 类型/字符串转换
            "-bufsize".into(), // 执行语句
            bitrate.max(MIN_BITRATE).to_string(), // 执行语句
        ]); // 执行语句
    } // 结束代码块
    args // 执行语句
} // 结束代码块

pub struct Encoder<T: AsRef<[u8]> + Send + Sync + 'static> { // 定义结构体 Encoder
    pipe: Pipe<Arc<T>>, // 字段/参数 pipe
    config: VideoEncoderConfig, // 字段/参数 config
    emitted_keyframe: bool, // 字段/参数 emitted_keyframe
    pub codec_name: &'static str, // 字段/参数 codec_name
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
} // 结束代码块

impl<T: AsRef<[u8]> + Send + Sync + 'static> Encoder<T> { // 实现方法或特征
    /// 打开编码器并编码首帧（使用默认低延迟长 GOP 配置）。
    pub fn open( // 定义公开函数 open
        path: &Path, // 字段/参数 path
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        quality: u8, // 字段/参数 quality
        first: Arc<T>, // 字段/参数 first
    ) -> Result<(Self, Vec<u8>)> { // 执行语句
        let (encoder, packet) = Self::open_with_config( // 解构绑定变量
            path, // 传入或列举 path
            width, // 传入或列举 width
            height, // 传入或列举 height
            quality, // 传入或列举 quality
            VideoEncoderConfig::default(), // 执行语句
            first, // 传入或列举 first
        )?; // 错误向上传播
        Ok((encoder, packet.data)) // 返回成功结果
    } // 结束代码块

    /// 使用自定义配置打开编码器并返回首帧 [`EncodedPacket`]。
    pub fn open_with_config( // 定义公开函数 open_with_config
        path: &Path, // 字段/参数 path
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        quality: u8, // 字段/参数 quality
        config: VideoEncoderConfig, // 字段/参数 config
        first: Arc<T>, // 字段/参数 first
    ) -> Result<(Self, EncodedPacket)> { // 执行语句
        let input_len = frame_size(width, height, config.input_format)?; // 绑定变量 input_len
        if first.as_ref().as_ref().len() != input_len { // 条件判断
            bail!("invalid encoder input size"); // 立即返回错误
        } // 结束代码块
        let gpus = gpus(); // 绑定变量 gpus
        let backends = encoder_backends(gpus); // 绑定变量 backends
        let mut last_error = None; // 声明可变变量 last_error
        for backend in &backends { // 遍历循环
            let codec_name = backend.codec_name; // 绑定变量 codec_name
            match Self::start(path, width, height, quality, config, backend, gpus) // 模式匹配分支
                .and_then(|mut encoder| Ok((encoder.encode_packet(first.clone())?, encoder))) // 映射转换值
            { // 开始代码块
                Ok((packet, encoder)) => { // 返回成功结果
                    log::info!( // 字段/参数 log
                        "H.264 hardware encoder: {codec_name} {}x{} fmt={:?} gop={} bitrate_cap={} preroll={}", // 执行语句
                        encoder.width, // 执行语句
                        encoder.height, // 执行语句
                        config.input_format, // 执行语句
                        config.gop_size, // 执行语句
                        config.max_bitrate, // 执行语句
                        config.preroll, // 执行语句
                    ); // 执行语句
                    return Ok((encoder, packet)); // 返回结果
                } // 结束代码块
                Err(error) => { // 返回错误结果
                    log::debug!("H.264 encoder {codec_name} unavailable: {error:#}"); // 字段/参数 log
                    last_error = Some(error); // 赋值 last_error
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        Err(last_error.unwrap_or_else(|| anyhow!("no hardware encoder"))) // 返回错误结果
    } // 结束代码块

    fn start( // 定义函数 start
        path: &Path, // 字段/参数 path
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        quality: u8, // 字段/参数 quality
        config: VideoEncoderConfig, // 字段/参数 config
        backend: &EncoderBackend, // 字段/参数 backend
        gpus: &[Gpu], // 字段/参数 gpus
    ) -> Result<Self> { // 执行语句
        let codec_name = backend.codec_name; // 绑定变量 codec_name
        let mut command = ffmpeg(path); // 声明可变变量 command
        if codec_name == "h264_vaapi" { // 条件判断
            command // 执行语句
                .arg("-vaapi_device") // 调用方法 arg
                .arg(vaapi_device(gpus).context("VAAPI render node unavailable")?); // 调用方法 arg
        } else if codec_name == "h264_d3d12va" { // 否则若满足条件
            let init = match backend.device { // 绑定变量 init
                Some((_, adapter)) if adapter > 0 => format!("d3d12va=d3d12:{adapter}"), // 构造有值选项
                _ => "d3d12va=d3d12".to_string(), // 匹配分支处理
            }; // 结束代码块
            command // 执行语句
                .arg("-init_hw_device") // 调用方法 arg
                .arg(init) // 调用方法 arg
                .args(["-filter_hw_device", "d3d12"]); // 调用方法 args
        } // 结束代码块
        let has_maxrate = supports_encoder_option(path, codec_name, "maxrate"); // 绑定变量 has_maxrate
        command.args(build_encoder_args( // 执行语句
            width, // 传入或列举 width
            height, // 传入或列举 height
            quality, // 传入或列举 quality
            codec_name, // 传入或列举 codec_name
            &config, // 执行语句
            has_maxrate, // 传入或列举 has_maxrate
        )); // 执行语句
        if codec_name != "h264_d3d12va" { // 条件判断
            if let Some((option_name, adapter)) = backend.device { // 模式匹配条件分支
                if adapter > 0 && supports_encoder_option(path, codec_name, option_name) { // 条件判断
                    command // 执行语句
                        .arg(format!("-{option_name}")) // 调用方法 arg
                        .arg(adapter.to_string()); // 调用方法 arg
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        command.args(backend.options); // 执行语句
        if codec_name == "h264_amf" { // 条件判断
            for (opt, val) in [ // 遍历循环
                ("async_depth", "1"), // 执行语句
                ("preanalysis", "0"), // 执行语句
                ("vbaq", "0"), // 执行语句
            ] { // 执行语句
                if supports_encoder_option(path, codec_name, opt) { // 条件判断
                    command.args([format!("-{opt}"), val.to_string()]); // 执行语句
                } // 结束代码块
            } // 结束代码块
        } else if codec_name == "h264_mf" && supports_encoder_option(path, codec_name, "rate_control") // 否则若满足条件
        { // 开始代码块
            command.args(["-rate_control", "ld_vbr"]); // 执行语句
        } // 结束代码块
        command.args([ // 执行语句
            "-bsf:v", // 执行语句
            "dump_extra=freq=keyframe", // 执行语句
            "-fps_mode", // 执行语句
            "passthrough", // 执行语句
            "-f", // 执行语句
            "avi", // 执行语句
            "-flush_packets", // 执行语句
            "1", // 执行语句
            "pipe:1", // 执行语句
        ]); // 执行语句
        let mut started = false; // 声明可变变量 started
        let pipe = Pipe::new( // 绑定变量 pipe
            &mut command, // 执行语句
            |input, rgba: Arc<T>| input.write_all(rgba.as_ref().as_ref()), // 执行语句
            move |output| read_avi_packet(output, &mut started), // 执行语句
        )?; // 错误向上传播
        Ok(Self { // 返回成功结果
            pipe, // 传入或列举 pipe
            config, // 传入或列举 config
            emitted_keyframe: false, // 字段/参数 emitted_keyframe
            codec_name, // 传入或列举 codec_name
            width: width & !1, // 字段/参数 width
            height: height & !1, // 字段/参数 height
        }) // 结束代码块
    } // 结束代码块

    pub fn in_flight(&self) -> usize { // 定义公开函数 in_flight
        self.pipe.in_flight() // 执行语句
    } // 结束代码块

    /// 兼容旧签名：编码一帧并返回字节流。
    pub fn encode(&mut self, rgba: Arc<T>) -> Result<Vec<u8>> { // 定义公开函数 encode
        Ok(self.encode_packet(rgba)?.data) // 返回成功结果
    } // 结束代码块

    /// 编码一帧并返回携带关键帧标志的 [`EncodedPacket`]。
    pub fn encode_packet(&mut self, rgba: Arc<T>) -> Result<EncodedPacket> { // 定义公开函数 encode_packet
        let max_in_flight = self.config.preroll.max(2); // 绑定变量 max_in_flight
        let mut packet = self.pipe.process_stream(rgba.clone(), max_in_flight)?; // 声明可变变量 packet
        let require_keyframe = !self.emitted_keyframe; // 绑定变量 require_keyframe
        if !require_keyframe && classify_h264_packet(&packet, false).is_err() { // 条件判断
            // 部分硬件编码器（如 h264_mf）在分辨率切换后偶发先输出 AUD/SEI 非 VCL 包；
            // 最多再读 2 个包跳过纯元数据帧，避免误判硬件编码失败回退 JPEG。
            for _ in 0..2 { // 遍历循环
                let next = self.pipe.process_stream(rgba.clone(), max_in_flight)?; // 绑定变量 next
                if let Ok(is_keyframe) = classify_h264_packet(&next, false) { // 模式匹配条件分支
                    packet.extend_from_slice(&next); // 执行语句
                    if is_keyframe { // 条件判断
                        self.emitted_keyframe = true; // 赋值 self.emitted_keyframe
                    } // 结束代码块
                    return Ok(EncodedPacket { // 返回结果
                        data: packet, // 字段/参数 data
                        is_keyframe, // 传入或列举 is_keyframe
                    }); // 结束代码块
                } // 结束代码块
                packet.extend_from_slice(&next); // 执行语句
            } // 结束代码块
        } // 结束代码块
        let is_keyframe = classify_h264_packet(&packet, require_keyframe)?; // 绑定变量 is_keyframe
        if is_keyframe { // 条件判断
            self.emitted_keyframe = true; // 赋值 self.emitted_keyframe
        } // 结束代码块
        Ok(EncodedPacket { // 返回成功结果
            data: packet, // 字段/参数 data
            is_keyframe, // 传入或列举 is_keyframe
        }) // 结束代码块
    } // 结束代码块
} // 结束代码块

fn read_avi_packet(read: &mut dyn Read, started: &mut bool) -> io::Result<Vec<u8>> { // 定义函数 read_avi_packet
    fn invalid() -> io::Error { // 定义函数 invalid
        io::Error::new(io::ErrorKind::InvalidData, "unexpected AVI stream") // 字段/参数 io
    } // 结束代码块
    if !*started { // 条件判断
        let mut header = [0; 12]; // 声明可变变量 header
        read.read_exact(&mut header)?; // 错误向上传播
        if &header[..4] != b"RIFF" || &header[8..] != b"AVI " { // 条件判断
            return Err(invalid()); // 返回结果
        } // 结束代码块
    } // 结束代码块
    loop { // 持续循环
        let mut header = [0; 8]; // 声明可变变量 header
        read.read_exact(&mut header)?; // 错误向上传播
        let mut len = u32::from_le_bytes(header[4..].try_into().expect("four bytes")) as usize; // 声明可变变量 len
        let pad = len % 2; // 绑定变量 pad
        if &header[..4] == b"LIST" { // 条件判断
            let mut kind = [0; 4]; // 声明可变变量 kind
            read.read_exact(&mut kind)?; // 错误向上传播
            if &kind == b"movi" { // 条件判断
                *started = true; // 赋值 *started
                continue; // 跳过本轮继续循环
            } // 结束代码块
            len = len.checked_sub(4).ok_or_else(invalid)?; // 赋值 len
        } // 结束代码块
        if len > MAX_FRAME_BYTES { // 条件判断
            return Err(invalid()); // 返回结果
        } // 结束代码块
        if *started && &header[..4] == b"00dc" && len > 0 { // 条件判断
            let mut data = vec![0; len]; // 声明可变变量 data
            read.read_exact(&mut data)?; // 错误向上传播
            if pad != 0 { // 条件判断
                read.read_exact(&mut [0])?; // 错误向上传播
            } // 结束代码块
            return Ok(data); // 返回结果
        } // 结束代码块
        let skipped = io::copy(&mut read.take((len + pad) as u64), &mut io::sink())?; // 绑定变量 skipped
        if skipped != (len + pad) as u64 { // 条件判断
            return Err(invalid()); // 返回结果
        } // 结束代码块
    } // 结束代码块
} // 结束代码块
