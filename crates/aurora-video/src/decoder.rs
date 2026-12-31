//! H.264 硬件/软件视频解码器封装（对应 Java 工程中的 `infrastructure.video` 层）。

//! 低延迟 H.264 硬件解码器（支持 RGBA 与 NV12 零转换输出）。

use std::{path::Path, sync::Arc}; // 引入模块 std::

use anyhow::{anyhow, bail, Context, Result}; // 引入模块 anyhow::
use aurora_client_core::{ // 引入模块 aurora_client_core::
    config::{DEFAULT_DECODER_PREROLL, MAX_PIXELS}, // 字段/参数 config
    model::{DecodeBackend, DecodeMode, Gpu, PixelFormat}, // 字段/参数 model
}; // 结束代码块
use aurora_proto::proto::MAX_FRAME_BYTES; // 引入模块 aurora_proto::proto::MAX_FRAME_BYTES

use crate::{ // 引入模块 crate::
    frame_size, // 传入或列举 frame_size
    pipe::Pipe, // 字段/参数 pipe
    video_probe_service::{decoder_backends, ffmpeg, gpus, vaapi_device}, // 字段/参数 video_probe_service
}; // 结束代码块

pub struct Decoder { // 定义结构体 Decoder
    pipe: Pipe<Arc<Vec<u8>>>, // 字段/参数 pipe
    pub backend_name: &'static str, // 字段/参数 backend_name
    pub output_format: PixelFormat, // 字段/参数 output_format
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
} // 结束代码块

impl Decoder { // 实现方法或特征
    pub fn open( // 定义公开函数 open
        path: &Path, // 字段/参数 path
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        first: Arc<Vec<u8>>, // 字段/参数 first
    ) -> Result<(Self, Vec<u8>)> { // 执行语句
        Self::open_with_format(path, width, height, PixelFormat::Rgba, first) // 执行语句
    } // 结束代码块

    pub fn open_nv12( // 定义公开函数 open_nv12
        path: &Path, // 字段/参数 path
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        first: Arc<Vec<u8>>, // 字段/参数 first
    ) -> Result<(Self, Vec<u8>)> { // 执行语句
        Self::open_with_format(path, width, height, PixelFormat::Nv12, first) // 执行语句
    } // 结束代码块

    pub fn open_with_format( // 定义公开函数 open_with_format
        path: &Path, // 字段/参数 path
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        output_format: PixelFormat, // 字段/参数 output_format
        first: Arc<Vec<u8>>, // 字段/参数 first
    ) -> Result<(Self, Vec<u8>)> { // 执行语句
        let out_bytes = frame_size(width, height, output_format)?; // 绑定变量 out_bytes
        let gpus = gpus(); // 绑定变量 gpus
        let backends = decoder_backends(gpus); // 绑定变量 backends
        let mut last_error = None; // 声明可变变量 last_error
        for backend in &backends { // 遍历循环
            let label = backend.label(); // 绑定变量 label
            match Self::start(path, width, height, out_bytes, output_format, backend, gpus) // 模式匹配分支
                .and_then(|mut decoder| Ok((decoder.decode(first.clone())?, decoder))) // 映射转换值
            { // 开始代码块
                Ok((pixels, decoder)) => { // 返回成功结果
                    log::info!( // 字段/参数 log
                        "H.264 hardware decoder: {label} {width}x{height} ({output_format:?})" // 执行语句
                    ); // 执行语句
                    return Ok((decoder, pixels)); // 返回结果
                } // 结束代码块
                Err(error) => { // 返回错误结果
                    log::debug!("H.264 decoder {label} unavailable: {error:#}"); // 字段/参数 log
                    last_error = Some(error); // 赋值 last_error
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        Err(last_error.unwrap_or_else(|| anyhow!("no hardware decoder"))) // 返回错误结果
    } // 结束代码块

    fn start( // 定义函数 start
        path: &Path, // 字段/参数 path
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        out_bytes: usize, // 字段/参数 out_bytes
        output_format: PixelFormat, // 字段/参数 output_format
        backend: &DecodeBackend, // 字段/参数 backend
        gpus: &[Gpu], // 字段/参数 gpus
    ) -> Result<Self> { // 执行语句
        let mut command = ffmpeg(path); // 声明可变变量 command
        command.args([ // 执行语句
            "-nofind_stream_info", // 执行语句
            "-probesize", // 执行语句
            "32", // 执行语句
            "-analyzeduration", // 执行语句
            "0", // 执行语句
            "-fflags", // 执行语句
            "+nobuffer+noparse+nofillin", // 执行语句
        ]); // 执行语句
        match backend.mode { // 模式匹配分支
            DecodeMode::HwAccel { // 执行语句
                accel, // 传入或列举 accel
                hw_format, // 传入或列举 hw_format
                device, // 传入或列举 device
            } => { // 匹配分支处理
                command.args([ // 执行语句
                    "-hwaccel", // 执行语句
                    accel, // 传入或列举 accel
                    "-hwaccel_output_format", // 执行语句
                    hw_format, // 传入或列举 hw_format
                ]); // 执行语句
                if accel == "vaapi" { // 条件判断
                    command // 执行语句
                        .arg("-hwaccel_device") // 调用方法 arg
                        .arg(vaapi_device(gpus).context("VAAPI render node unavailable")?); // 调用方法 arg
                } else if let Some(idx) = device { // 否则若满足条件
                    if matches!(accel, "d3d11va" | "d3d12va") { // 条件判断
                        command.arg("-hwaccel_device").arg(idx.to_string()); // 执行语句
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            DecodeMode::Codec { codec_name } => { // 匹配分支处理
                command.args(["-c:v", codec_name]); // 执行语句
            } // 结束代码块
        } // 结束代码块
        command.args([ // 执行语句
            "-f", // 执行语句
            "avi", // 执行语句
            "-threads", // 执行语句
            "1", // 执行语句
            "-flags", // 执行语句
            "+low_delay", // 执行语句
            "-max_pixels", // 执行语句
            &MAX_PIXELS.to_string(), // 执行语句
            "-i", // 执行语句
            "pipe:0", // 执行语句
            "-map", // 执行语句
            "0:v:0", // 执行语句
            "-an", // 执行语句
        ]); // 执行语句
        match (backend.mode.clone(), output_format) { // 模式匹配分支
            (DecodeMode::HwAccel { .. }, PixelFormat::Nv12) => { // 匹配分支处理
                command.args(["-vf", "hwdownload,format=nv12", "-pix_fmt", "nv12"]); // 执行语句
            } // 结束代码块
            (DecodeMode::HwAccel { .. }, PixelFormat::Rgba) => { // 匹配分支处理
                let filter = format!( // 绑定变量 filter
                    "hwdownload,format=nv12,scale={width}:{height}:in_color_matrix=bt709:in_range=tv:out_range=full:flags=fast_bilinear,format=rgba" // 执行语句
                ); // 执行语句
                command.args(["-filter_threads", "2", "-vf", &filter, "-pix_fmt", "rgba"]); // 执行语句
            } // 结束代码块
            (DecodeMode::Codec { .. }, PixelFormat::Nv12) => { // 匹配分支处理
                command.args(["-pix_fmt", "nv12"]); // 执行语句
            } // 结束代码块
            (DecodeMode::Codec { .. }, PixelFormat::Rgba) => { // 匹配分支处理
                let filter = format!( // 绑定变量 filter
                    "scale={width}:{height}:in_color_matrix=bt709:in_range=tv:out_range=full:flags=fast_bilinear,format=rgba" // 执行语句
                ); // 执行语句
                command.args(["-filter_threads", "2", "-vf", &filter, "-pix_fmt", "rgba"]); // 执行语句
            } // 结束代码块
        } // 结束代码块
        command.args([ // 执行语句
            "-threads", // 执行语句
            "1", // 执行语句
            "-fps_mode", // 执行语句
            "passthrough", // 执行语句
            "-f", // 执行语句
            "rawvideo", // 执行语句
            "-flush_packets", // 执行语句
            "1", // 执行语句
            "pipe:1", // 执行语句
        ]); // 执行语句
        let mut header = Some(avi_header(width, height)); // 声明可变变量 header
        let pipe = Pipe::new( // 绑定变量 pipe
            &mut command, // 执行语句
            move |input, packet: Arc<Vec<u8>>| { // 执行语句
                if let Some(header) = header.take() { // 模式匹配条件分支
                    input.write_all(&header)?; // 错误向上传播
                } // 结束代码块
                input.write_all(b"00dc")?; // 错误向上传播
                input.write_all(&(packet.len() as u32).to_le_bytes())?; // 错误向上传播
                input.write_all(&packet)?; // 错误向上传播
                if packet.len() % 2 != 0 { // 条件判断
                    input.write_all(&[0])?; // 错误向上传播
                } // 结束代码块
                Ok(()) // 返回成功结果
            }, // 结束代码块
            move |output| { // 执行语句
                let mut pixels = vec![0; out_bytes]; // 声明可变变量 pixels
                output.read_exact(&mut pixels)?; // 错误向上传播
                Ok(pixels) // 返回成功结果
            }, // 结束代码块
        )?; // 错误向上传播
        Ok(Self { // 返回成功结果
            pipe, // 传入或列举 pipe
            backend_name: backend.name, // 字段/参数 backend_name
            output_format, // 传入或列举 output_format
            width, // 传入或列举 width
            height, // 传入或列举 height
        }) // 结束代码块
    } // 结束代码块

    pub fn decode(&mut self, packet: Arc<Vec<u8>>) -> Result<Vec<u8>> { // 定义公开函数 decode
        if packet.is_empty() || packet.len() > MAX_FRAME_BYTES { // 条件判断
            bail!("invalid H.264 packet size"); // 立即返回错误
        } // 结束代码块
        self.pipe.process(packet, DEFAULT_DECODER_PREROLL) // 执行语句
    } // 结束代码块
} // 结束代码块

/// 最小流式 RIFF AVI 头，为本地 FFmpeg 管道提供显式包边界。
fn avi_header(width: u32, height: u32) -> Vec<u8> { // 定义函数 avi_header
    fn number(out: &mut Vec<u8>, value: u32) { // 定义函数 number
        out.extend_from_slice(&value.to_le_bytes()); // 执行语句
    } // 结束代码块
    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) { // 定义函数 chunk
        out.extend_from_slice(tag); // 执行语句
        number(out, payload.len() as u32); // 调用 number
        out.extend_from_slice(payload); // 执行语句
    } // 结束代码块
    let mut main = Vec::from(*b"hdrl"); // 声明可变变量 main
    let mut avi = Vec::new(); // 声明可变变量 avi
    for value in [16_666, 0, 0, 0, 0, 0, 1, 0, width, height, 0, 0, 0, 0] { // 遍历循环
        number(&mut avi, value); // 调用 number
    } // 结束代码块
    chunk(&mut main, b"avih", &avi); // 调用 chunk
    let mut stream = Vec::from(*b"strl"); // 声明可变变量 stream
    let mut video = Vec::from(*b"vidsH264"); // 声明可变变量 video
    for value in [0, 0, 0, 1, 60, 0, 0, 0, u32::MAX, 0, 0, 0] { // 遍历循环
        number(&mut video, value); // 调用 number
    } // 结束代码块
    chunk(&mut stream, b"strh", &video); // 调用 chunk
    let mut bitmap = Vec::new(); // 声明可变变量 bitmap
    for value in [ // 遍历循环
        40, // 执行语句
        width, // 传入或列举 width
        height, // 传入或列举 height
        1 | 24 << 16, // 执行语句
        u32::from_le_bytes(*b"H264"), // 字段/参数 u32
        0, // 执行语句
        0, // 执行语句
        0, // 执行语句
        0, // 执行语句
        0, // 执行语句
    ] { // 执行语句
        number(&mut bitmap, value); // 调用 number
    } // 结束代码块
    chunk(&mut stream, b"strf", &bitmap); // 调用 chunk
    chunk(&mut main, b"LIST", &stream); // 调用 chunk
    let mut header = Vec::from(*b"RIFF\xff\xff\xff\xffAVI "); // 声明可变变量 header
    chunk(&mut header, b"LIST", &main); // 调用 chunk
    header.extend_from_slice(b"LIST\xff\xff\xff\xffmovi"); // 执行语句
    header // 执行语句
} // 结束代码块
