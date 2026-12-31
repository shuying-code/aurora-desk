//! 视频编解码与 GPU 渲染基础设施门面（对应 Java 工程中的 infrastructure.video 层）。
//!
//! 聚合跨平台 GPU 检测 (gpu_detector)、wgpu 渲染器 (gpu_renderer)、
//! FFmpeg 子进程管道 (pipe)、H.264 编解码器 (encoder / decoder)，并对外
//! 统一导出模型与探测服务常用符号。

pub mod decoder;
pub mod encoder;
pub mod gpu_detector;
pub mod gpu_renderer;
pub mod pipe;
pub mod video_probe_service;

pub use aurora_client_core::config::video_config::{
    VideoEncoderConfig, DEFAULT_DECODER_PREROLL, DEFAULT_ENCODER_PREROLL, DEFAULT_GOP_SIZE,
    DEFAULT_MAX_BITRATE,
};
pub use aurora_client_core::model::video_model::{
    DecodeBackend, DecodeMode, EncodedPacket, EncoderBackend, Gpu, GpuKind, GpuVendor, PixelFormat,
};
pub use decoder::Decoder;
pub use encoder::{classify_h264_packet, Encoder};
pub use video_probe_service::{decoder_backends, encoder_backends, ffmpeg_path, gpus};

use anyhow::{bail, Result};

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
            // BT.709 有限范围整数近似转换系数（放大 256 倍）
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::encoder::build_encoder_args;
    use crate::video_probe_service::{
        linux_decoder_backends, linux_encoder_backends, parse_option_names, ranked_gpus,
        windows_decoder_backends, windows_encoder_backends,
    };

    fn test_gpu(vendor: GpuVendor, kind: GpuKind, index: u32, has_display: bool, primary: bool) -> Gpu {
        Gpu {
            vendor,
            kind,
            name: format!("gpu {index}"),
            index,
            has_display,
            primary,
        }
    }

    #[test]
    fn encoder_args_use_long_gop_and_low_delay() {
        let cfg = VideoEncoderConfig {
            gop_size: DEFAULT_GOP_SIZE,
            max_bitrate: DEFAULT_MAX_BITRATE,
            preroll: DEFAULT_ENCODER_PREROLL,
            input_format: PixelFormat::Rgba,
        };
        let args = build_encoder_args(1920, 1080, 92, "h264_nvenc", &cfg, true);
        let gop_pos = args.iter().position(|a| a == "-g").unwrap();
        assert_eq!(args[gop_pos + 1], "120");
        assert!(args.windows(2).any(|w| w == ["-bf", "0"]));
        assert!(args.windows(2).any(|w| w == ["-flags", "+low_delay"]));
        assert!(args
            .iter()
            .any(|a| a.contains("out_color_matrix=bt709") && a.contains("setparams=")));
        assert_eq!(DEFAULT_MAX_BITRATE, 100_000_000);
        assert_eq!(DEFAULT_ENCODER_PREROLL, 1);
        assert_eq!(DEFAULT_DECODER_PREROLL, 1);
    }

    #[test]
    fn nv12_encoder_args_bypass_swscale_on_direct_backends() {
        let cfg = VideoEncoderConfig {
            input_format: PixelFormat::Nv12,
            ..VideoEncoderConfig::default()
        };
        let amf_args = build_encoder_args(1920, 1080, 95, "h264_amf", &cfg, true);
        assert!(amf_args.windows(2).any(|w| w == ["-pixel_format", "nv12"]));
        assert!(!amf_args.iter().any(|a| a == "-vf"));

        let d3d12_args = build_encoder_args(1920, 1080, 95, "h264_d3d12va", &cfg, true);
        assert!(d3d12_args.windows(2).any(|w| w == ["-vf", "hwupload"]));
    }

    #[test]
    fn nv12_to_rgba_converts_bt709_colors_accurately() {
        // 4x2 BT.709 有限范围黑白测试图样。
        let mut nv12 = vec![16u8; 4 * 2];
        nv12[2..4].fill(235);
        nv12[6..8].fill(235);
        nv12.extend(vec![128u8; 4]);
        let rgba = nv12_to_rgba(&nv12, 4, 2).unwrap();
        assert_eq!(&rgba[0..4], &[0, 0, 0, 255]);
        assert!(rgba[8] >= 250 && rgba[9] >= 250 && rgba[10] >= 250 && rgba[11] == 255);
    }

    #[test]
    fn classify_h264_accepts_p_frame_after_keyframe_and_detects_idr() {
        let idr_packet = [
            0, 0, 0, 1, 0x67, 0x42, // SPS (7)
            0, 0, 0, 1, 0x68, 0xce, // PPS (8)
            0, 0, 0, 1, 0x65, 0x88, // IDR (5)
        ];
        assert!(classify_h264_packet(&idr_packet, true).unwrap());
        assert!(classify_h264_packet(&idr_packet, false).unwrap());

        let p_frame_packet = [0, 0, 0, 1, 0x41, 0x9a]; // non-IDR slice (1)
        assert!(classify_h264_packet(&p_frame_packet, true).is_err());
        assert!(!classify_h264_packet(&p_frame_packet, false).unwrap());

        let empty_sei = [0, 0, 0, 1, 0x06, 0x00]; // SEI (6)
        assert!(classify_h264_packet(&empty_sei, false).is_err());
    }

    #[test]
    fn backend_lists_are_nonempty_and_prefer_hardware() {
        let encoders = encoder_backends(&[]);
        let decoders = decoder_backends(&[]);
        assert!(!encoders.is_empty(), "every platform must try an encoder");
        assert!(!decoders.is_empty(), "every platform must try a decoder");
        assert!(encoders
            .iter()
            .all(|backend| backend.codec_name.starts_with("h264_")));
        assert!(decoders.iter().all(|backend| !backend.name.is_empty()));
    }

    #[test]
    fn linux_backends_cover_arm_and_embedded_encoders() {
        let names: Vec<&str> = linux_encoder_backends(&[])
            .iter()
            .map(|backend| backend.codec_name)
            .collect();
        assert!(names.contains(&"h264_vaapi"));
        assert!(names.contains(&"h264_nvenc"));
        assert!(names.contains(&"h264_v4l2m2m"));
        assert!(names.contains(&"h264_rkmpp"));
        assert!(names.contains(&"h264_omx"));

        let rk_gpus = vec![test_gpu(GpuVendor::Rockchip, GpuKind::Embedded, 0, true, true)];
        let rk_enc: Vec<&str> = linux_encoder_backends(&rk_gpus)
            .iter()
            .map(|b| b.codec_name)
            .collect();
        assert_eq!(rk_enc[0], "h264_rkmpp");
        assert_eq!(linux_decoder_backends(&rk_gpus)[0].name, "h264_rkmpp");

        let aml_gpus = vec![test_gpu(GpuVendor::Amlogic, GpuKind::Embedded, 0, true, true)];
        let aml_enc: Vec<&str> = linux_encoder_backends(&aml_gpus)
            .iter()
            .map(|b| b.codec_name)
            .collect();
        assert!(aml_enc[0] == "h264_v4l2m2m" || aml_enc[0] == "h264_rkmpp");
        assert_eq!(linux_decoder_backends(&aml_gpus)[0].name, "h264_v4l2m2m");
    }

    #[test]
    fn decoder_backends_cover_intel_nvidia_and_arm() {
        let win_names: Vec<&str> = windows_decoder_backends(&[])
            .iter()
            .map(|backend| backend.name)
            .collect();
        assert!(win_names.contains(&"d3d11va"));
        assert!(win_names.contains(&"qsv"));
        assert!(win_names.contains(&"cuda"));
        assert!(win_names.contains(&"h264_amf"));
        assert!(win_names.contains(&"d3d12va"));

        let linux_names: Vec<&str> = linux_decoder_backends(&[])
            .iter()
            .map(|backend| backend.name)
            .collect();
        assert!(linux_names.contains(&"vaapi"));
        assert!(linux_names.contains(&"qsv"));
        assert!(linux_names.contains(&"cuda"));
        assert!(linux_names.contains(&"h264_v4l2m2m"));
        assert!(linux_names.contains(&"h264_rkmpp"));
    }

    #[test]
    fn windows_encoder_plan_prefers_the_primary_gpu_vendor() {
        let gpus = vec![
            test_gpu(GpuVendor::Other, GpuKind::Software, 0, true, false),
            test_gpu(GpuVendor::Amd, GpuKind::Discrete, 1, true, true),
        ];
        let plan = windows_encoder_backends(&gpus);
        let names: Vec<&str> = plan.iter().map(|backend| backend.codec_name).collect();
        assert_eq!(
            names,
            ["h264_amf", "h264_qsv", "h264_nvenc", "h264_d3d12va", "h264_mf"]
        );
        assert_eq!(plan[0].device, Some(("device", 1)));
    }

    #[test]
    fn windows_decoder_plan_binds_displaced_primary_adapter() {
        let gpus = vec![
            test_gpu(GpuVendor::Other, GpuKind::Software, 0, true, false),
            test_gpu(GpuVendor::Amd, GpuKind::Discrete, 1, true, true),
        ];
        let plan = windows_decoder_backends(&gpus);
        assert_eq!(plan[0].label(), "d3d11va (device 1)");
        assert!(plan.iter().any(|b| b.name == "h264_amf"));
    }

    #[test]
    fn displaced_amd_gpu_gets_an_adapter_option() {
        let gpus = vec![
            test_gpu(GpuVendor::Intel, GpuKind::Integrated, 0, true, true),
            test_gpu(GpuVendor::Amd, GpuKind::Discrete, 2, false, false),
        ];
        let plan = windows_encoder_backends(&gpus);
        let amd = plan
            .iter()
            .find(|backend| backend.codec_name == "h264_amf")
            .unwrap();
        assert_eq!(amd.device, Some(("device", 2)));
    }

    #[test]
    fn encoder_plan_without_gpus_keeps_canonical_order() {
        let names: Vec<&str> = windows_encoder_backends(&[])
            .iter()
            .map(|backend| backend.codec_name)
            .collect();
        assert_eq!(
            names,
            ["h264_qsv", "h264_nvenc", "h264_amf", "h264_d3d12va", "h264_mf"]
        );
    }

    #[test]
    fn windows_qualcomm_promotes_d3d12va_and_mf() {
        let gpus = vec![test_gpu(
            GpuVendor::Qualcomm,
            GpuKind::Integrated,
            0,
            true,
            true,
        )];
        let names: Vec<&str> = windows_encoder_backends(&gpus)
            .iter()
            .map(|backend| backend.codec_name)
            .collect();
        assert_eq!(names[0], "h264_d3d12va");
        assert_eq!(names[1], "h264_mf");
    }

    #[test]
    fn linux_plan_promotes_nvenc_when_nvidia_owns_the_display() {
        let gpus = vec![test_gpu(GpuVendor::Nvidia, GpuKind::Discrete, 0, true, true)];
        let names: Vec<&str> = linux_encoder_backends(&gpus)
            .iter()
            .map(|backend| backend.codec_name)
            .collect();
        assert_eq!(names[0], "h264_nvenc");
        assert_eq!(names[1], "h264_vaapi");
    }

    #[test]
    fn ranked_gpus_put_display_adapters_first() {
        let gpus = vec![
            test_gpu(GpuVendor::Amd, GpuKind::Discrete, 2, false, false),
            test_gpu(GpuVendor::Other, GpuKind::Software, 0, true, false),
            test_gpu(GpuVendor::Amd, GpuKind::Discrete, 1, true, true),
        ];
        let ranked = ranked_gpus(&gpus);
        assert_eq!(ranked[0].index, 1, "primary display adapter wins");
        assert_eq!(ranked[1].index, 2, "other vendor GPUs follow in order");
        assert!(!ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Other));
    }

    #[test]
    fn encoder_help_parses_avoptions() {
        let help = "\
Encoder h264_amf [AMD AMF H.264 / AVC]:
    General capabilities: dr1 delay hardware
    Threading capabilities: none
h264_amf AVOptions:
  -usage             <int>        E..V...... Set the encoding usage (from 0 to 3)
  -quality           <int>        E..V...... Set the encoding quality (from 0 to 10)
  -device            <int>        E..V...... D3D11 adapter index (default 0)
";
        let names = parse_option_names(help);
        assert!(names.contains("usage"));
        assert!(names.contains("quality"));
        assert!(names.contains("device"));
        assert!(!names.contains("capabilities"));
    }

    #[test]
    fn decoder_plan_promotes_matching_vendor_before_d3d12va() {
        let gpus = vec![test_gpu(GpuVendor::Nvidia, GpuKind::Discrete, 0, true, true)];
        let backends = windows_decoder_backends(&gpus);
        let cuda = backends
            .iter()
            .position(|backend| backend.name == "cuda")
            .unwrap();
        let d3d12 = backends
            .iter()
            .position(|backend| backend.name == "d3d12va")
            .unwrap();
        assert!(cuda < d3d12);
    }

    #[test]
    #[ignore = "requires FFmpeg and a working hardware encoder and decoder"]
    fn hardware_round_trip() {
        let path = ffmpeg_path().expect("set AURORA_FFMPEG to FFmpeg");
        let (width, height) = (1280, 720);
        let sample = |red| Arc::new([red, 100, 200, 255].repeat((width * height) as usize));
        let started = std::time::Instant::now();
        let (mut encoder, first) = Encoder::open(&path, width, height, 72, sample(20)).unwrap();
        let encode_start = started.elapsed();
        let (mut decoder, decoded) = Decoder::open(&path, width, height, Arc::new(first)).unwrap();
        println!(
            "encoder={} decoder={} encode_start={encode_start:?} round_trip_start={:?}",
            encoder.codec_name,
            decoder.backend_name,
            started.elapsed()
        );
        assert!(decoded[0].abs_diff(20) <= 8, "{:?}", &decoded[..4]);
        for red in [80, 140, 30, 200] {
            let started = std::time::Instant::now();
            let coded = encoder.encode(sample(red)).unwrap();
            let size = coded.len();
            let decoded = decoder.decode(Arc::new(coded)).unwrap();
            println!("steady_state={:?} bytes={size}", started.elapsed());
            assert!(decoded[0].abs_diff(red) <= 8, "{:?}", &decoded[..4]);
        }
    }

    #[test]
    #[ignore = "requires FFmpeg and a working hardware encoder and decoder"]
    fn hardware_nv12_round_trip() {
        let path = ffmpeg_path().expect("set AURORA_FFMPEG to FFmpeg");
        let (width, height) = (1280, 720);
        let make_nv12 = |y_val: u8, cb: u8, cr: u8| {
            let w = width as usize;
            let h = height as usize;
            let mut buf = vec![y_val; w * h + (w * h / 2)];
            for chunk in buf[w * h..].chunks_exact_mut(2) {
                chunk[0] = cb;
                chunk[1] = cr;
            }
            Arc::new(buf)
        };
        let cfg = VideoEncoderConfig {
            input_format: PixelFormat::Nv12,
            ..VideoEncoderConfig::default()
        };
        let started = std::time::Instant::now();
        let (mut encoder, first) =
            Encoder::open_with_config(&path, width, height, 92, cfg, make_nv12(40, 180, 100))
                .unwrap();
        let encode_start = started.elapsed();
        let (mut decoder, decoded_nv12) =
            Decoder::open_nv12(&path, width, height, Arc::new(first.data)).unwrap();
        println!(
            "NV12 encoder={} decoder={} encode_start={encode_start:?} round_trip_start={:?}",
            encoder.codec_name,
            decoder.backend_name,
            started.elapsed()
        );
        let expected_rgba = nv12_to_rgba(&make_nv12(40, 180, 100), width, height).unwrap();
        let actual_rgba = nv12_to_rgba(&decoded_nv12, width, height).unwrap();
        assert!(
            actual_rgba[0].abs_diff(expected_rgba[0]) <= 8
                && actual_rgba[1].abs_diff(expected_rgba[1]) <= 8
                && actual_rgba[2].abs_diff(expected_rgba[2]) <= 8,
            "actual={:?} expected={:?}",
            &actual_rgba[..4],
            &expected_rgba[..4]
        );
        for (y_val, cb, cr) in [(80, 100, 190), (140, 128, 128), (200, 90, 210)] {
            let started = std::time::Instant::now();
            let input = make_nv12(y_val, cb, cr);
            let coded = encoder.encode_packet(input.clone()).unwrap();
            let size = coded.data.len();
            let out_nv12 = decoder.decode(Arc::new(coded.data)).unwrap();
            let y_len = (width * height) as usize;
            println!(
                "nv12_steady_state={:?} bytes={size} in=({y_val},{cb},{cr}) out=({},{},{})",
                started.elapsed(),
                out_nv12[0],
                out_nv12[y_len],
                out_nv12[y_len + 1]
            );
            let exp = nv12_to_rgba(&input, width, height).unwrap();
            let act = nv12_to_rgba(&out_nv12, width, height).unwrap();
            assert!(
                act[0].abs_diff(exp[0]) <= 8
                    && act[1].abs_diff(exp[1]) <= 8
                    && act[2].abs_diff(exp[2]) <= 8,
                "actual={:?} expected={:?}",
                &act[..4],
                &exp[..4]
            );
        }
    }
}

