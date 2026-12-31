//! 视频编解码与 GPU 渲染基础设施门面（对应 Java 工程中的 infrastructure.video 层）。
//!
//! 聚合跨平台 GPU 检测 (gpu_detector)、wgpu 渲染器 (gpu_renderer)、
//! FFmpeg 子进程管道 (pipe)、H.264 编解码器 (encoder / decoder)，并对外
//! 统一导出模型与探测服务常用符号。

pub mod decoder; // 声明子模块 decoder
pub mod encoder; // 声明子模块 encoder
pub mod gpu_detector; // 声明子模块 gpu_detector
pub mod gpu_renderer; // 声明子模块 gpu_renderer
pub mod pipe; // 声明子模块 pipe
pub mod video_probe_service; // 声明子模块 video_probe_service

pub use aurora_client_core::config::video_config::{ // 引入模块 aurora_client_core::config::video_con...
    VideoEncoderConfig, DEFAULT_DECODER_PREROLL, DEFAULT_ENCODER_PREROLL, DEFAULT_GOP_SIZE, // 构造或分支 VideoEncoderConfig
    DEFAULT_MAX_BITRATE, // 构造或分支 DEFAULT_MAX_BITRATE
}; // 结束代码块
pub use aurora_client_core::model::video_model::{ // 引入模块 aurora_client_core::model::video_model::
    DecodeBackend, DecodeMode, EncodedPacket, EncoderBackend, Gpu, GpuKind, GpuVendor, PixelFormat, // 构造或分支 DecodeBackend
}; // 结束代码块
pub use decoder::Decoder; // 引入模块 decoder::Decoder
pub use encoder::{classify_h264_packet, Encoder}; // 引入模块 encoder::
pub use video_probe_service::{decoder_backends, encoder_backends, ffmpeg_path, gpus}; // 引入模块 video_probe_service::

use anyhow::{bail, Result}; // 引入模块 anyhow::

pub(crate) fn raw_size(width: u32, height: u32) -> Result<usize> { // 定义公开函数 raw_size
    if !(2..=4096).contains(&width) || !(2..=4320).contains(&height) { // 条件判断
        bail!("unsupported H.264 dimensions {width}x{height}"); // 立即返回错误
    } // 结束代码块
    Ok(width as usize * height as usize * 4) // 返回成功结果
} // 结束代码块

pub(crate) fn nv12_size(width: u32, height: u32) -> Result<usize> { // 定义公开函数 nv12_size
    if !(2..=4096).contains(&width) // 条件判断
        || !(2..=4320).contains(&height) // 执行语句
        || width % 2 != 0 // 执行语句
        || height % 2 != 0 // 执行语句
    { // 开始代码块
        bail!("unsupported NV12 dimensions {width}x{height}"); // 立即返回错误
    } // 结束代码块
    Ok(width as usize * height as usize * 3 / 2) // 返回成功结果
} // 结束代码块

pub(crate) fn frame_size(width: u32, height: u32, format: PixelFormat) -> Result<usize> { // 定义公开函数 frame_size
    match format { // 模式匹配分支
        PixelFormat::Rgba => raw_size(width, height), // 匹配分支处理
        PixelFormat::Nv12 => nv12_size(width, height), // 匹配分支处理
    } // 结束代码块
} // 结束代码块

/// 将 BT.709 limited-range NV12 转换为 RGBA8（alpha 固定 255）。
pub fn nv12_to_rgba(nv12: &[u8], width: u32, height: u32) -> Result<Vec<u8>> { // 定义公开函数 nv12_to_rgba
    let expected = nv12_size(width, height)?; // 绑定变量 expected
    if nv12.len() != expected { // 条件判断
        bail!("invalid NV12 buffer size: got {}, expected {expected}", nv12.len()); // 立即返回错误
    } // 结束代码块
    let w = width as usize; // 绑定变量 w
    let h = height as usize; // 绑定变量 h
    let y_plane = &nv12[..w * h]; // 绑定变量 y_plane
    let uv_plane = &nv12[w * h..]; // 绑定变量 uv_plane
    let mut rgba = vec![255u8; w * h * 4]; // 声明可变变量 rgba
    for row in 0..h { // 遍历循环
        let y_row = &y_plane[row * w..(row + 1) * w]; // 绑定变量 y_row
        let uv_row = &uv_plane[(row / 2) * w..((row / 2) + 1) * w]; // 绑定变量 uv_row
        let out_row = &mut rgba[row * w * 4..(row + 1) * w * 4]; // 绑定变量 out_row
        for col_pair in 0..(w / 2) { // 遍历循环
            let cb = i32::from(uv_row[col_pair * 2]) - 128; // 绑定变量 cb
            let cr = i32::from(uv_row[col_pair * 2 + 1]) - 128; // 绑定变量 cr
            // BT.709 有限范围整数近似转换系数（放大 256 倍）
            let r_delta = (459 * cr) >> 8; // 绑定变量 r_delta
            let g_delta = (-54 * cb - 136 * cr) >> 8; // 绑定变量 g_delta
            let b_delta = (541 * cb) >> 8; // 绑定变量 b_delta

            for dx in 0..2 { // 遍历循环
                let x = col_pair * 2 + dx; // 绑定变量 x
                let y = (i32::from(y_row[x]) - 16).max(0); // 绑定变量 y
                let c = (298 * y) >> 8; // 绑定变量 c
                let dst = &mut out_row[x * 4..x * 4 + 4]; // 绑定变量 dst
                dst[0] = (c + r_delta).clamp(0, 255) as u8; // 赋值 dst[0]
                dst[1] = (c + g_delta).clamp(0, 255) as u8; // 赋值 dst[1]
                dst[2] = (c + b_delta).clamp(0, 255) as u8; // 赋值 dst[2]
                dst[3] = 255; // 赋值 dst[3]
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    Ok(rgba) // 返回成功结果
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use std::sync::Arc; // 引入模块 std::sync::Arc

    use super::*; // 引入模块 super::*
    use crate::encoder::build_encoder_args; // 引入模块 crate::encoder::build_encoder_args
    use crate::video_probe_service::{ // 引入模块 crate::video_probe_service::
        linux_decoder_backends, linux_encoder_backends, parse_option_names, ranked_gpus, // 执行语句
        windows_decoder_backends, windows_encoder_backends, // 执行语句
    }; // 结束代码块

    fn test_gpu(vendor: GpuVendor, kind: GpuKind, index: u32, has_display: bool, primary: bool) -> Gpu { // 定义函数 test_gpu
        Gpu { // 构造或分支 Gpu
            vendor, // 传入或列举 vendor
            kind, // 传入或列举 kind
            name: format!("gpu {index}"), // 字段/参数 name
            index, // 传入或列举 index
            has_display, // 传入或列举 has_display
            primary, // 传入或列举 primary
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn encoder_args_use_long_gop_and_low_delay() { // 定义函数 encoder_args_use_long_gop_and_low_delay
        let cfg = VideoEncoderConfig { // 绑定变量 cfg
            gop_size: DEFAULT_GOP_SIZE, // 字段/参数 gop_size
            max_bitrate: DEFAULT_MAX_BITRATE, // 字段/参数 max_bitrate
            preroll: DEFAULT_ENCODER_PREROLL, // 字段/参数 preroll
            input_format: PixelFormat::Rgba, // 字段/参数 input_format
        }; // 结束代码块
        let args = build_encoder_args(1920, 1080, 92, "h264_nvenc", &cfg, true); // 绑定变量 args
        let gop_pos = args.iter().position(|a| a == "-g").unwrap(); // 绑定变量 gop_pos
        assert_eq!(args[gop_pos + 1], "120"); // 断言校验结果
        assert!(args.windows(2).any(|w| w == ["-bf", "0"])); // 断言校验结果
        assert!(args.windows(2).any(|w| w == ["-flags", "+low_delay"])); // 断言校验结果
        assert!(args // 断言校验结果
            .iter() // 调用方法 iter
            .any(|a| a.contains("out_color_matrix=bt709") && a.contains("setparams="))); // 调用方法 any
        assert_eq!(DEFAULT_MAX_BITRATE, 100_000_000); // 断言校验结果
        assert_eq!(DEFAULT_ENCODER_PREROLL, 1); // 断言校验结果
        assert_eq!(DEFAULT_DECODER_PREROLL, 1); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn nv12_encoder_args_bypass_swscale_on_direct_backends() { // 定义函数 nv12_encoder_args_bypass_swscale_on_direct_backends
        let cfg = VideoEncoderConfig { // 绑定变量 cfg
            input_format: PixelFormat::Nv12, // 字段/参数 input_format
            ..VideoEncoderConfig::default() // 链式调用
        }; // 结束代码块
        let amf_args = build_encoder_args(1920, 1080, 95, "h264_amf", &cfg, true); // 绑定变量 amf_args
        assert!(amf_args.windows(2).any(|w| w == ["-pixel_format", "nv12"])); // 断言校验结果
        assert!(!amf_args.iter().any(|a| a == "-vf")); // 断言校验结果

        let d3d12_args = build_encoder_args(1920, 1080, 95, "h264_d3d12va", &cfg, true); // 绑定变量 d3d12_args
        assert!(d3d12_args.windows(2).any(|w| w == ["-vf", "hwupload"])); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn nv12_to_rgba_converts_bt709_colors_accurately() { // 定义函数 nv12_to_rgba_converts_bt709_colors_accurately
        // 4x2 BT.709 有限范围黑白测试图样。
        let mut nv12 = vec![16u8; 4 * 2]; // 声明可变变量 nv12
        nv12[2..4].fill(235); // 执行语句
        nv12[6..8].fill(235); // 执行语句
        nv12.extend(vec![128u8; 4]); // 执行语句
        let rgba = nv12_to_rgba(&nv12, 4, 2).unwrap(); // 绑定变量 rgba
        assert_eq!(&rgba[0..4], &[0, 0, 0, 255]); // 断言校验结果
        assert!(rgba[8] >= 250 && rgba[9] >= 250 && rgba[10] >= 250 && rgba[11] == 255); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn classify_h264_accepts_p_frame_after_keyframe_and_detects_idr() { // 定义函数 classify_h264_accepts_p_frame_after_keyframe_and_detects_idr
        let idr_packet = [ // 绑定变量 idr_packet
            0, 0, 0, 1, 0x67, 0x42, // SPS (7)（执行语句）
            0, 0, 0, 1, 0x68, 0xce, // PPS (8)（执行语句）
            0, 0, 0, 1, 0x65, 0x88, // IDR (5)（执行语句）
        ]; // 执行语句
        assert!(classify_h264_packet(&idr_packet, true).unwrap()); // 断言校验结果
        assert!(classify_h264_packet(&idr_packet, false).unwrap()); // 断言校验结果

        let p_frame_packet = [0, 0, 0, 1, 0x41, 0x9a]; // non-IDR slice (1)（绑定变量 p_frame_packet）
        assert!(classify_h264_packet(&p_frame_packet, true).is_err()); // 断言校验结果
        assert!(!classify_h264_packet(&p_frame_packet, false).unwrap()); // 断言校验结果

        let empty_sei = [0, 0, 0, 1, 0x06, 0x00]; // SEI (6)（绑定变量 empty_sei）
        assert!(classify_h264_packet(&empty_sei, false).is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn backend_lists_are_nonempty_and_prefer_hardware() { // 定义函数 backend_lists_are_nonempty_and_prefer_hardware
        let encoders = encoder_backends(&[]); // 绑定变量 encoders
        let decoders = decoder_backends(&[]); // 绑定变量 decoders
        assert!(!encoders.is_empty(), "every platform must try an encoder"); // 断言校验结果
        assert!(!decoders.is_empty(), "every platform must try a decoder"); // 断言校验结果
        assert!(encoders // 断言校验结果
            .iter() // 调用方法 iter
            .all(|backend| backend.codec_name.starts_with("h264_"))); // 调用方法 all
        assert!(decoders.iter().all(|backend| !backend.name.is_empty())); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn linux_backends_cover_arm_and_embedded_encoders() { // 定义函数 linux_backends_cover_arm_and_embedded_encoders
        let names: Vec<&str> = linux_encoder_backends(&[]) // 绑定变量 names
            .iter() // 调用方法 iter
            .map(|backend| backend.codec_name) // 映射转换值
            .collect(); // 收集为集合
        assert!(names.contains(&"h264_vaapi")); // 断言校验结果
        assert!(names.contains(&"h264_nvenc")); // 断言校验结果
        assert!(names.contains(&"h264_v4l2m2m")); // 断言校验结果
        assert!(names.contains(&"h264_rkmpp")); // 断言校验结果
        assert!(names.contains(&"h264_omx")); // 断言校验结果

        let rk_gpus = vec![test_gpu(GpuVendor::Rockchip, GpuKind::Embedded, 0, true, true)]; // 绑定变量 rk_gpus
        let rk_enc: Vec<&str> = linux_encoder_backends(&rk_gpus) // 绑定变量 rk_enc
            .iter() // 调用方法 iter
            .map(|b| b.codec_name) // 映射转换值
            .collect(); // 收集为集合
        assert_eq!(rk_enc[0], "h264_rkmpp"); // 断言校验结果
        assert_eq!(linux_decoder_backends(&rk_gpus)[0].name, "h264_rkmpp"); // 断言校验结果

        let aml_gpus = vec![test_gpu(GpuVendor::Amlogic, GpuKind::Embedded, 0, true, true)]; // 绑定变量 aml_gpus
        let aml_enc: Vec<&str> = linux_encoder_backends(&aml_gpus) // 绑定变量 aml_enc
            .iter() // 调用方法 iter
            .map(|b| b.codec_name) // 映射转换值
            .collect(); // 收集为集合
        assert!(aml_enc[0] == "h264_v4l2m2m" || aml_enc[0] == "h264_rkmpp"); // 断言校验结果
        assert_eq!(linux_decoder_backends(&aml_gpus)[0].name, "h264_v4l2m2m"); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn decoder_backends_cover_intel_nvidia_and_arm() { // 定义函数 decoder_backends_cover_intel_nvidia_and_arm
        let win_names: Vec<&str> = windows_decoder_backends(&[]) // 绑定变量 win_names
            .iter() // 调用方法 iter
            .map(|backend| backend.name) // 映射转换值
            .collect(); // 收集为集合
        assert!(win_names.contains(&"d3d11va")); // 断言校验结果
        assert!(win_names.contains(&"qsv")); // 断言校验结果
        assert!(win_names.contains(&"cuda")); // 断言校验结果
        assert!(win_names.contains(&"h264_amf")); // 断言校验结果
        assert!(win_names.contains(&"d3d12va")); // 断言校验结果

        let linux_names: Vec<&str> = linux_decoder_backends(&[]) // 绑定变量 linux_names
            .iter() // 调用方法 iter
            .map(|backend| backend.name) // 映射转换值
            .collect(); // 收集为集合
        assert!(linux_names.contains(&"vaapi")); // 断言校验结果
        assert!(linux_names.contains(&"qsv")); // 断言校验结果
        assert!(linux_names.contains(&"cuda")); // 断言校验结果
        assert!(linux_names.contains(&"h264_v4l2m2m")); // 断言校验结果
        assert!(linux_names.contains(&"h264_rkmpp")); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn windows_encoder_plan_prefers_the_primary_gpu_vendor() { // 定义函数 windows_encoder_plan_prefers_the_primary_gpu_vendor
        let gpus = vec![ // 绑定变量 gpus
            test_gpu(GpuVendor::Other, GpuKind::Software, 0, true, false), // 调用 test_gpu
            test_gpu(GpuVendor::Amd, GpuKind::Discrete, 1, true, true), // 调用 test_gpu
        ]; // 执行语句
        let plan = windows_encoder_backends(&gpus); // 绑定变量 plan
        let names: Vec<&str> = plan.iter().map(|backend| backend.codec_name).collect(); // 绑定变量 names
        assert_eq!( // 断言校验结果
            names, // 传入或列举 names
            ["h264_amf", "h264_qsv", "h264_nvenc", "h264_d3d12va", "h264_mf"] // 执行语句
        ); // 执行语句
        assert_eq!(plan[0].device, Some(("device", 1))); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn windows_decoder_plan_binds_displaced_primary_adapter() { // 定义函数 windows_decoder_plan_binds_displaced_primary_adapter
        let gpus = vec![ // 绑定变量 gpus
            test_gpu(GpuVendor::Other, GpuKind::Software, 0, true, false), // 调用 test_gpu
            test_gpu(GpuVendor::Amd, GpuKind::Discrete, 1, true, true), // 调用 test_gpu
        ]; // 执行语句
        let plan = windows_decoder_backends(&gpus); // 绑定变量 plan
        assert_eq!(plan[0].label(), "d3d11va (device 1)"); // 断言校验结果
        assert!(plan.iter().any(|b| b.name == "h264_amf")); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn displaced_amd_gpu_gets_an_adapter_option() { // 定义函数 displaced_amd_gpu_gets_an_adapter_option
        let gpus = vec![ // 绑定变量 gpus
            test_gpu(GpuVendor::Intel, GpuKind::Integrated, 0, true, true), // 调用 test_gpu
            test_gpu(GpuVendor::Amd, GpuKind::Discrete, 2, false, false), // 调用 test_gpu
        ]; // 执行语句
        let plan = windows_encoder_backends(&gpus); // 绑定变量 plan
        let amd = plan // 绑定变量 amd
            .iter() // 调用方法 iter
            .find(|backend| backend.codec_name == "h264_amf") // 调用方法 find
            .unwrap(); // 提取结果值
        assert_eq!(amd.device, Some(("device", 2))); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn encoder_plan_without_gpus_keeps_canonical_order() { // 定义函数 encoder_plan_without_gpus_keeps_canonical_order
        let names: Vec<&str> = windows_encoder_backends(&[]) // 绑定变量 names
            .iter() // 调用方法 iter
            .map(|backend| backend.codec_name) // 映射转换值
            .collect(); // 收集为集合
        assert_eq!( // 断言校验结果
            names, // 传入或列举 names
            ["h264_qsv", "h264_nvenc", "h264_amf", "h264_d3d12va", "h264_mf"] // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn windows_qualcomm_promotes_d3d12va_and_mf() { // 定义函数 windows_qualcomm_promotes_d3d12va_and_mf
        let gpus = vec![test_gpu( // 绑定变量 gpus
            GpuVendor::Qualcomm, // 执行语句
            GpuKind::Integrated, // 执行语句
            0, // 执行语句
            true, // 布尔常量值
            true, // 布尔常量值
        )]; // 执行语句
        let names: Vec<&str> = windows_encoder_backends(&gpus) // 绑定变量 names
            .iter() // 调用方法 iter
            .map(|backend| backend.codec_name) // 映射转换值
            .collect(); // 收集为集合
        assert_eq!(names[0], "h264_d3d12va"); // 断言校验结果
        assert_eq!(names[1], "h264_mf"); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn linux_plan_promotes_nvenc_when_nvidia_owns_the_display() { // 定义函数 linux_plan_promotes_nvenc_when_nvidia_owns_the_display
        let gpus = vec![test_gpu(GpuVendor::Nvidia, GpuKind::Discrete, 0, true, true)]; // 绑定变量 gpus
        let names: Vec<&str> = linux_encoder_backends(&gpus) // 绑定变量 names
            .iter() // 调用方法 iter
            .map(|backend| backend.codec_name) // 映射转换值
            .collect(); // 收集为集合
        assert_eq!(names[0], "h264_nvenc"); // 断言校验结果
        assert_eq!(names[1], "h264_vaapi"); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn ranked_gpus_put_display_adapters_first() { // 定义函数 ranked_gpus_put_display_adapters_first
        let gpus = vec![ // 绑定变量 gpus
            test_gpu(GpuVendor::Amd, GpuKind::Discrete, 2, false, false), // 调用 test_gpu
            test_gpu(GpuVendor::Other, GpuKind::Software, 0, true, false), // 调用 test_gpu
            test_gpu(GpuVendor::Amd, GpuKind::Discrete, 1, true, true), // 调用 test_gpu
        ]; // 执行语句
        let ranked = ranked_gpus(&gpus); // 绑定变量 ranked
        assert_eq!(ranked[0].index, 1, "primary display adapter wins"); // 断言校验结果
        assert_eq!(ranked[1].index, 2, "other vendor GPUs follow in order"); // 断言校验结果
        assert!(!ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Other)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn encoder_help_parses_avoptions() { // 定义函数 encoder_help_parses_avoptions
        let help = "\
Encoder h264_amf [AMD AMF H.264 / AVC]:
    General capabilities: dr1 delay hardware
    Threading capabilities: none
h264_amf AVOptions:
  -usage             <int>        E..V...... Set the encoding usage (from 0 to 3)
  -quality           <int>        E..V...... Set the encoding quality (from 0 to 10)
  -device            <int>        E..V...... D3D11 adapter index (default 0)
"; // 执行语句
        let names = parse_option_names(help); // 绑定变量 names
        assert!(names.contains("usage")); // 断言校验结果
        assert!(names.contains("quality")); // 断言校验结果
        assert!(names.contains("device")); // 断言校验结果
        assert!(!names.contains("capabilities")); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn decoder_plan_promotes_matching_vendor_before_d3d12va() { // 定义函数 decoder_plan_promotes_matching_vendor_before_d3d12va
        let gpus = vec![test_gpu(GpuVendor::Nvidia, GpuKind::Discrete, 0, true, true)]; // 绑定变量 gpus
        let backends = windows_decoder_backends(&gpus); // 绑定变量 backends
        let cuda = backends // 绑定变量 cuda
            .iter() // 调用方法 iter
            .position(|backend| backend.name == "cuda") // 调用方法 position
            .unwrap(); // 提取结果值
        let d3d12 = backends // 绑定变量 d3d12
            .iter() // 调用方法 iter
            .position(|backend| backend.name == "d3d12va") // 调用方法 position
            .unwrap(); // 提取结果值
        assert!(cuda < d3d12); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    #[ignore = "requires FFmpeg and a working hardware encoder and decoder"] // 默认忽略此测试
    fn hardware_round_trip() { // 定义函数 hardware_round_trip
        let path = ffmpeg_path().expect("set AURORA_FFMPEG to FFmpeg"); // 绑定变量 path
        let (width, height) = (1280, 720); // 解构绑定变量
        let sample = |red| Arc::new([red, 100, 200, 255].repeat((width * height) as usize)); // 绑定变量 sample
        let started = std::time::Instant::now(); // 绑定变量 started
        let (mut encoder, first) = Encoder::open(&path, width, height, 72, sample(20)).unwrap(); // 解构绑定变量
        let encode_start = started.elapsed(); // 绑定变量 encode_start
        let (mut decoder, decoded) = Decoder::open(&path, width, height, Arc::new(first)).unwrap(); // 解构绑定变量
        println!( // 输出控制台信息
            "encoder={} decoder={} encode_start={encode_start:?} round_trip_start={:?}", // 执行语句
            encoder.codec_name, // 执行语句
            decoder.backend_name, // 执行语句
            started.elapsed() // 执行语句
        ); // 执行语句
        assert!(decoded[0].abs_diff(20) <= 8, "{:?}", &decoded[..4]); // 断言校验结果
        for red in [80, 140, 30, 200] { // 遍历循环
            let started = std::time::Instant::now(); // 绑定变量 started
            let coded = encoder.encode(sample(red)).unwrap(); // 绑定变量 coded
            let size = coded.len(); // 绑定变量 size
            let decoded = decoder.decode(Arc::new(coded)).unwrap(); // 绑定变量 decoded
            println!("steady_state={:?} bytes={size}", started.elapsed()); // 输出控制台信息
            assert!(decoded[0].abs_diff(red) <= 8, "{:?}", &decoded[..4]); // 断言校验结果
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    #[ignore = "requires FFmpeg and a working hardware encoder and decoder"] // 默认忽略此测试
    fn hardware_nv12_round_trip() { // 定义函数 hardware_nv12_round_trip
        let path = ffmpeg_path().expect("set AURORA_FFMPEG to FFmpeg"); // 绑定变量 path
        let (width, height) = (1280, 720); // 解构绑定变量
        let make_nv12 = |y_val: u8, cb: u8, cr: u8| { // 绑定变量 make_nv12
            let w = width as usize; // 绑定变量 w
            let h = height as usize; // 绑定变量 h
            let mut buf = vec![y_val; w * h + (w * h / 2)]; // 声明可变变量 buf
            for chunk in buf[w * h..].chunks_exact_mut(2) { // 遍历循环
                chunk[0] = cb; // 赋值 chunk[0]
                chunk[1] = cr; // 赋值 chunk[1]
            } // 结束代码块
            Arc::new(buf) // 执行语句
        }; // 结束代码块
        let cfg = VideoEncoderConfig { // 绑定变量 cfg
            input_format: PixelFormat::Nv12, // 字段/参数 input_format
            ..VideoEncoderConfig::default() // 链式调用
        }; // 结束代码块
        let started = std::time::Instant::now(); // 绑定变量 started
        let (mut encoder, first) = // 解构绑定变量
            Encoder::open_with_config(&path, width, height, 92, cfg, make_nv12(40, 180, 100)) // 执行语句
                .unwrap(); // 提取结果值
        let encode_start = started.elapsed(); // 绑定变量 encode_start
        let (mut decoder, decoded_nv12) = // 解构绑定变量
            Decoder::open_nv12(&path, width, height, Arc::new(first.data)).unwrap(); // 执行语句
        println!( // 输出控制台信息
            "NV12 encoder={} decoder={} encode_start={encode_start:?} round_trip_start={:?}", // 执行语句
            encoder.codec_name, // 执行语句
            decoder.backend_name, // 执行语句
            started.elapsed() // 执行语句
        ); // 执行语句
        let expected_rgba = nv12_to_rgba(&make_nv12(40, 180, 100), width, height).unwrap(); // 绑定变量 expected_rgba
        let actual_rgba = nv12_to_rgba(&decoded_nv12, width, height).unwrap(); // 绑定变量 actual_rgba
        assert!( // 断言校验结果
            actual_rgba[0].abs_diff(expected_rgba[0]) <= 8 // 执行语句
                && actual_rgba[1].abs_diff(expected_rgba[1]) <= 8 // 执行语句
                && actual_rgba[2].abs_diff(expected_rgba[2]) <= 8, // 执行语句
            "actual={:?} expected={:?}", // 执行语句
            &actual_rgba[..4], // 执行语句
            &expected_rgba[..4] // 执行语句
        ); // 执行语句
        for (y_val, cb, cr) in [(80, 100, 190), (140, 128, 128), (200, 90, 210)] { // 遍历循环
            let started = std::time::Instant::now(); // 绑定变量 started
            let input = make_nv12(y_val, cb, cr); // 绑定变量 input
            let coded = encoder.encode_packet(input.clone()).unwrap(); // 绑定变量 coded
            let size = coded.data.len(); // 绑定变量 size
            let out_nv12 = decoder.decode(Arc::new(coded.data)).unwrap(); // 绑定变量 out_nv12
            let y_len = (width * height) as usize; // 绑定变量 y_len
            println!( // 输出控制台信息
                "nv12_steady_state={:?} bytes={size} in=({y_val},{cb},{cr}) out=({},{},{})", // 执行语句
                started.elapsed(), // 执行语句
                out_nv12[0], // 执行语句
                out_nv12[y_len], // 执行语句
                out_nv12[y_len + 1] // 执行语句
            ); // 执行语句
            let exp = nv12_to_rgba(&input, width, height).unwrap(); // 绑定变量 exp
            let act = nv12_to_rgba(&out_nv12, width, height).unwrap(); // 绑定变量 act
            assert!( // 断言校验结果
                act[0].abs_diff(exp[0]) <= 8 // 执行语句
                    && act[1].abs_diff(exp[1]) <= 8 // 执行语句
                    && act[2].abs_diff(exp[2]) <= 8, // 执行语句
                "actual={:?} expected={:?}", // 执行语句
                &act[..4], // 执行语句
                &exp[..4] // 执行语句
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

