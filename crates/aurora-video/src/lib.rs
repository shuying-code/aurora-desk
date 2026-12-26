//! `aurora-video` 门面（Facade）：按 Java 工程模式划分 `config` / `model` / `service` / `codec`。

pub mod codec;
pub mod config;
mod gpu;
pub mod model;
pub mod service;

pub use codec::{classify_h264_packet, Decoder, Encoder};
pub use config::{
    VideoEncoderConfig, DEFAULT_DECODER_PREROLL, DEFAULT_ENCODER_PREROLL, DEFAULT_GOP_SIZE,
    DEFAULT_MAX_BITRATE,
};
pub use model::{DecodeBackend, EncodedPacket, EncoderBackend, Gpu, GpuVendor};
pub use service::{decoder_backends, encoder_backends, ffmpeg_path, gpus};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::codec::build_encoder_args;
    use crate::service::{
        linux_encoder_backends, parse_option_names, ranked_gpus, windows_encoder_backends,
    };

    fn test_gpu(vendor: GpuVendor, index: u32, has_display: bool, primary: bool) -> Gpu {
        Gpu {
            vendor,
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
        };
        let args = build_encoder_args(1920, 1080, 92, "h264_nvenc", &cfg, true);
        let gop_pos = args.iter().position(|a| a == "-g").unwrap();
        assert_eq!(args[gop_pos + 1], "120");
        assert!(args.windows(2).any(|w| w == ["-bf", "0"]));
        assert!(args.windows(2).any(|w| w == ["-flags", "+low_delay"]));
        assert_eq!(DEFAULT_MAX_BITRATE, 100_000_000);
        assert_eq!(DEFAULT_ENCODER_PREROLL, 1);
        assert_eq!(DEFAULT_DECODER_PREROLL, 1);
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
        assert!(decoders.iter().all(|(accel, _)| !accel.is_empty()));
    }

    #[test]
    fn linux_backends_cover_arm_and_embedded_encoders() {
        if cfg!(target_os = "linux") {
            let names: Vec<&str> = encoder_backends(&[])
                .iter()
                .map(|backend| backend.codec_name)
                .collect();
            assert!(names.contains(&"h264_vaapi"));
            assert!(names.contains(&"h264_nvenc"));
            assert!(names.contains(&"h264_v4l2m2m"));
            assert!(names.contains(&"h264_rkmpp"));
            assert!(names.contains(&"h264_omx"));
        }
    }

    #[test]
    fn decoder_backends_cover_intel_nvidia_and_arm() {
        let accels: Vec<&str> = decoder_backends(&[])
            .iter()
            .map(|(accel, _)| *accel)
            .collect();
        if cfg!(windows) {
            assert!(accels.contains(&"d3d11va"));
            assert!(accels.contains(&"qsv"));
            assert!(accels.contains(&"cuda"));
        } else if cfg!(target_os = "linux") {
            assert!(accels.contains(&"vaapi"));
            assert!(accels.contains(&"qsv"));
            assert!(accels.contains(&"cuda"));
            assert!(accels.contains(&"v4l2m2m"));
        }
    }

    #[test]
    fn windows_encoder_plan_prefers_the_primary_gpu_vendor() {
        let gpus = vec![
            test_gpu(GpuVendor::Other, 0, true, false),
            test_gpu(GpuVendor::Amd, 1, true, true),
        ];
        let plan = windows_encoder_backends(&gpus);
        let names: Vec<&str> = plan.iter().map(|backend| backend.codec_name).collect();
        assert_eq!(names, ["h264_amf", "h264_qsv", "h264_nvenc", "h264_mf"]);
        assert_eq!(plan[0].device, Some(("device", 1)));
    }

    #[test]
    fn displaced_amd_gpu_gets_an_adapter_option() {
        let gpus = vec![
            test_gpu(GpuVendor::Intel, 0, true, true),
            test_gpu(GpuVendor::Amd, 2, false, false),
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
        assert_eq!(names, ["h264_qsv", "h264_nvenc", "h264_amf", "h264_mf"]);
    }

    #[test]
    fn linux_plan_promotes_nvenc_when_nvidia_owns_the_display() {
        let gpus = vec![test_gpu(GpuVendor::Nvidia, 0, true, true)];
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
            test_gpu(GpuVendor::Amd, 2, false, false),
            test_gpu(GpuVendor::Other, 0, true, false),
            test_gpu(GpuVendor::Amd, 1, true, true),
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

    #[cfg(windows)]
    #[test]
    fn decoder_plan_promotes_matching_vendor_before_d3d12va() {
        let gpus = vec![test_gpu(GpuVendor::Nvidia, 0, true, true)];
        let backends = decoder_backends(&gpus);
        let cuda = backends
            .iter()
            .position(|(accel, _)| *accel == "cuda")
            .unwrap();
        let d3d12 = backends
            .iter()
            .position(|(accel, _)| *accel == "d3d12va")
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
            "encoder={} encode_start={encode_start:?} round_trip_start={:?}",
            encoder.codec_name,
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
}
