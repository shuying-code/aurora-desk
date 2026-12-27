//! FFmpeg 查找与硬件编解码能力探测服务（对应 Java 工程中的 `com.aurora.client.service` 包）。

//! FFmpeg 与 GPU 硬件编解码后端探测实现。

use std::{
    collections::{HashMap, HashSet},
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
};

use crate::model::video_model::{DecodeBackend, EncoderBackend, Gpu, GpuKind, GpuVendor};

/// 缓存本机 GPU 列表。
pub fn gpus() -> &'static [Gpu] {
    static GPUS: OnceLock<Vec<Gpu>> = OnceLock::new();
    GPUS.get_or_init(|| {
        let gpus = crate::infrastructure::video::gpu_detector::enumerate();
        log::info!("detected {} GPU(s)", gpus.len());
        for gpu in &gpus {
            log::info!("GPU: {gpu}");
        }
        gpus
    })
}

/// 查找 FFmpeg 可执行文件（不搜索当前工作目录）。
pub fn ffmpeg_path() -> Option<PathBuf> {
    if !cfg!(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "macos"
    )) {
        return None;
    }
    if let Some(value) = env::var_os("AURORA_FFMPEG") {
        if value == "off" {
            return None;
        }
        let path = PathBuf::from(value);
        return (path.is_absolute() && path.is_file()).then_some(path);
    }
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(name)).filter(|path| path.is_file()))
        .or_else(|| {
            env::split_paths(&env::var_os("PATH")?)
                .filter(|path| path.is_absolute())
                .map(|directory| directory.join(name))
                .find(|file| file.is_file())
        })
}

pub fn ffmpeg(path: &Path) -> Command {
    let mut command = Command::new(path);
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

const NVENC: (&str, &[&str]) = (
    "h264_nvenc",
    &[
        "-preset",
        "p1",
        "-tune",
        "ull",
        "-zerolatency",
        "1",
        "-delay",
        "0",
        "-rc-lookahead",
        "0",
        "-profile:v",
        "high",
    ],
);
// V2 优化：移除 `-forced_idr 1 -idr_interval 0`，允许 QSV 输出 P 帧大幅降低带宽。
const QSV: (&str, &[&str]) = (
    "h264_qsv",
    &[
        "-preset",
        "veryfast",
        "-async_depth",
        "1",
        "-look_ahead",
        "0",
        "-profile:v",
        "high",
    ],
);
const AMF: (&str, &[&str]) = (
    "h264_amf",
    &[
        "-usage",
        "ultralowlatency",
        "-quality",
        "speed",
        "-profile:v",
        "high",
        "-frame_skipping",
        "false",
        "-enforce_hrd",
        "false",
    ],
);
const D3D12VA: (&str, &[&str]) = (
    "h264_d3d12va",
    &["-async_depth", "1", "-profile", "high"],
);
const MEDIA_FOUNDATION: (&str, &[&str]) = (
    "h264_mf",
    &[
        "-hw_encoding",
        "1",
        "-scenario",
        "display_remoting",
        "-profile:v",
        "100",
    ],
);
const VIDEO_TOOLBOX: (&str, &[&str]) = (
    "h264_videotoolbox",
    &["-realtime", "1", "-allow_sw", "0", "-profile:v", "high"],
);
const VAAPI: (&str, &[&str]) = (
    "h264_vaapi",
    &["-async_depth", "1", "-profile:v", "high"],
);
const V4L2M2M: (&str, &[&str]) = ("h264_v4l2m2m", &[]);
const RKMPP: (&str, &[&str]) = ("h264_rkmpp", &[]);
const OMX: (&str, &[&str]) = ("h264_omx", &[]);

fn backend(
    codec: (&'static str, &'static [&'static str]),
    device: Option<(&'static str, u32)>,
) -> EncoderBackend {
    EncoderBackend {
        codec_name: codec.0,
        options: codec.1,
        device,
    }
}

pub(crate) fn ranked_gpus(gpus: &[Gpu]) -> Vec<&Gpu> {
    let mut ranked: Vec<&Gpu> = gpus
        .iter()
        .filter(|gpu| gpu.is_hardware() && gpu.vendor != GpuVendor::Other)
        .collect();
    ranked.sort_by_key(|gpu| {
        (
            !gpu.primary,
            !gpu.has_display,
            matches!(gpu.kind, GpuKind::Software),
            gpu.index,
        )
    });
    ranked
}

pub(crate) fn windows_encoder_backends(gpus: &[Gpu]) -> Vec<EncoderBackend> {
    let canonical = [QSV, NVENC, AMF];
    let mut added = [false; 3];
    let mut plan = Vec::new();
    let mut nvidia_rank = 0u32;
    let ranked = ranked_gpus(gpus);
    let primary_is_qualcomm = ranked
        .first()
        .is_some_and(|gpu| gpu.vendor == GpuVendor::Qualcomm);
    let primary_index = ranked.first().map(|gpu| gpu.index);

    if primary_is_qualcomm {
        let device = primary_index.filter(|&idx| idx > 0).map(|idx| ("device", idx));
        plan.push(backend(D3D12VA, device));
        plan.push(backend(MEDIA_FOUNDATION, None));
    }

    for gpu in ranked {
        match gpu.vendor {
            GpuVendor::Intel => {
                added[0] = true;
                let device = (gpu.index > 0).then_some(("device", gpu.index));
                plan.push(backend(QSV, device));
            }
            GpuVendor::Nvidia => {
                added[1] = true;
                let device = (nvidia_rank > 0).then_some(("gpu", nvidia_rank));
                nvidia_rank += 1;
                plan.push(backend(NVENC, device));
            }
            GpuVendor::Amd => {
                added[2] = true;
                let device = (gpu.index > 0).then_some(("device", gpu.index));
                plan.push(backend(AMF, device));
            }
            _ => {}
        }
    }
    for (slot, codec) in canonical.into_iter().enumerate() {
        if !added[slot] {
            plan.push(backend(codec, None));
        }
    }
    if !primary_is_qualcomm {
        let device = primary_index.filter(|&idx| idx > 0).map(|idx| ("device", idx));
        plan.push(backend(D3D12VA, device));
        plan.push(backend(MEDIA_FOUNDATION, None));
    }
    plan
}

pub(crate) fn linux_encoder_backends(gpus: &[Gpu]) -> Vec<EncoderBackend> {
    let ranked = ranked_gpus(gpus);
    let primary = ranked.first().map(|gpu| gpu.vendor);
    let has_mpp = Path::new("/dev/mpp_service").exists();
    let mut plan = Vec::new();
    match primary {
        Some(GpuVendor::Rockchip) => {
            plan.push(backend(RKMPP, None));
            plan.push(backend(V4L2M2M, None));
            plan.push(backend(VAAPI, None));
            plan.push(backend(OMX, None));
        }
        Some(
            GpuVendor::Amlogic
            | GpuVendor::Allwinner
            | GpuVendor::Broadcom
            | GpuVendor::Qualcomm
            | GpuVendor::Arm
            | GpuVendor::MediaTek
            | GpuVendor::PowerVr,
        ) => {
            if has_mpp {
                plan.push(backend(RKMPP, None));
            }
            plan.push(backend(V4L2M2M, None));
            if !has_mpp {
                plan.push(backend(RKMPP, None));
            }
            plan.push(backend(OMX, None));
            plan.push(backend(VAAPI, None));
        }
        Some(GpuVendor::Nvidia) => {
            plan.push(backend(NVENC, None));
            plan.push(backend(VAAPI, None));
            plan.push(backend(QSV, None));
            plan.push(backend(AMF, None));
            plan.push(backend(V4L2M2M, None));
            plan.push(backend(RKMPP, None));
            plan.push(backend(OMX, None));
        }
        _ => {
            if has_mpp {
                plan.push(backend(RKMPP, None));
            }
            plan.push(backend(VAAPI, None));
            if primary == Some(GpuVendor::Amd) {
                plan.push(backend(AMF, None));
                plan.push(backend(QSV, None));
                plan.push(backend(NVENC, None));
            } else if primary == Some(GpuVendor::Intel) {
                plan.push(backend(QSV, None));
                plan.push(backend(NVENC, None));
                plan.push(backend(AMF, None));
            } else {
                plan.push(backend(NVENC, None));
                plan.push(backend(QSV, None));
                plan.push(backend(AMF, None));
            }
            plan.push(backend(V4L2M2M, None));
            if !has_mpp {
                plan.push(backend(RKMPP, None));
            }
            plan.push(backend(OMX, None));
        }
    }
    plan
}

/// 根据本机 GPU 列表生成硬件编码器探测顺序。
pub fn encoder_backends(gpus: &[Gpu]) -> Vec<EncoderBackend> {
    if cfg!(windows) {
        windows_encoder_backends(gpus)
    } else if cfg!(target_os = "macos") {
        vec![backend(VIDEO_TOOLBOX, None)]
    } else if cfg!(target_os = "android") {
        vec![backend(("h264_mediacodec", &[]), None)]
    } else {
        linux_encoder_backends(gpus)
    }
}

pub(crate) fn windows_decoder_backends(gpus: &[Gpu]) -> Vec<DecodeBackend> {
    let ranked = ranked_gpus(gpus);
    let primary = ranked.first().copied();
    let primary_device = primary.map(|gpu| gpu.index).filter(|&idx| idx > 0);
    let has_intel = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Intel);
    let has_nvidia = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Nvidia);
    let has_amd = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Amd);

    let mut plan = Vec::new();
    if let Some(dev) = primary_device {
        plan.push(DecodeBackend::hwaccel("d3d11va", "d3d11", Some(dev)));
    }
    plan.push(DecodeBackend::hwaccel("d3d11va", "d3d11", None));
    plan.push(DecodeBackend::hwaccel("dxva2", "dxva2_vld", None));
    if has_intel {
        plan.push(DecodeBackend::hwaccel("qsv", "qsv", None));
    }
    if has_nvidia {
        plan.push(DecodeBackend::hwaccel("cuda", "cuda", None));
    }
    if has_amd {
        plan.push(DecodeBackend::codec("h264_amf"));
    }
    plan.push(DecodeBackend::hwaccel("d3d12va", "d3d12", primary_device));
    if !has_intel {
        plan.push(DecodeBackend::hwaccel("qsv", "qsv", None));
    }
    if !has_nvidia {
        plan.push(DecodeBackend::hwaccel("cuda", "cuda", None));
    }
    if !has_amd {
        plan.push(DecodeBackend::codec("h264_amf"));
    }
    plan
}

pub(crate) fn linux_decoder_backends(gpus: &[Gpu]) -> Vec<DecodeBackend> {
    let ranked = ranked_gpus(gpus);
    let primary = ranked.first().map(|gpu| gpu.vendor);
    match primary {
        Some(GpuVendor::Rockchip) => vec![
            DecodeBackend::codec("h264_rkmpp"),
            DecodeBackend::codec("h264_v4l2m2m"),
            DecodeBackend::hwaccel("vaapi", "vaapi", None),
            DecodeBackend::hwaccel("vulkan", "vulkan", None),
        ],
        Some(
            GpuVendor::Amlogic
            | GpuVendor::Allwinner
            | GpuVendor::Broadcom
            | GpuVendor::Qualcomm
            | GpuVendor::Arm
            | GpuVendor::MediaTek
            | GpuVendor::PowerVr,
        ) => vec![
            DecodeBackend::codec("h264_v4l2m2m"),
            DecodeBackend::codec("h264_rkmpp"),
            DecodeBackend::hwaccel("vaapi", "vaapi", None),
            DecodeBackend::hwaccel("vulkan", "vulkan", None),
        ],
        _ => {
            let has_intel = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Intel);
            let mut plan = vec![DecodeBackend::hwaccel("vaapi", "vaapi", None)];
            if has_intel {
                plan.push(DecodeBackend::hwaccel("qsv", "qsv", None));
                plan.push(DecodeBackend::hwaccel("cuda", "cuda", None));
            } else {
                plan.push(DecodeBackend::hwaccel("cuda", "cuda", None));
                plan.push(DecodeBackend::hwaccel("qsv", "qsv", None));
            }
            plan.push(DecodeBackend::hwaccel("vulkan", "vulkan", None));
            plan.push(DecodeBackend::codec("h264_v4l2m2m"));
            plan.push(DecodeBackend::codec("h264_rkmpp"));
            plan
        }
    }
}

/// 根据本机 GPU 列表生成硬件解码器探测顺序。
pub fn decoder_backends(gpus: &[Gpu]) -> Vec<DecodeBackend> {
    if cfg!(windows) {
        windows_decoder_backends(gpus)
    } else if cfg!(target_os = "macos") {
        vec![DecodeBackend::hwaccel("videotoolbox", "videotoolbox_vld", None)]
    } else if cfg!(target_os = "android") {
        vec![DecodeBackend::codec("h264_mediacodec")]
    } else {
        linux_decoder_backends(gpus)
    }
}

type EncoderOptionNames = Option<HashSet<String>>;

static ENCODER_OPTIONS: OnceLock<Mutex<HashMap<&'static str, EncoderOptionNames>>> =
    OnceLock::new();

fn read_encoder_options(path: &Path, codec: &str) -> Option<HashSet<String>> {
    let mut command = ffmpeg(path);
    command
        .arg("-h")
        .arg(format!("encoder={codec}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(parse_option_names(&String::from_utf8_lossy(&output.stdout)))
}

pub(crate) fn parse_option_names(stdout: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    for line in stdout.lines() {
        let Some(rest) = line.trim_start().strip_prefix('-') else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
            .collect();
        if !name.is_empty() {
            names.insert(name);
        }
    }
    names
}

fn encoder_option_names(path: &Path, codec: &'static str) -> Option<HashSet<String>> {
    let cache = ENCODER_OPTIONS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(names) = guard.get(codec) {
        return names.clone();
    }
    let names = read_encoder_options(path, codec);
    guard.insert(codec, names.clone());
    names
}

/// 检查当前 FFmpeg 的指定编码器是否支持某个 AVOption。
pub fn supports_encoder_option(path: &Path, codec: &'static str, option: &'static str) -> bool {
    encoder_option_names(path, codec).is_some_and(|names| names.contains(option))
}

/// 为 VAAPI 选择渲染节点，优先主显示 GPU。
pub fn vaapi_device(_gpus: &[Gpu]) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    for gpu in ranked_gpus(_gpus) {
        if let Some(node) = crate::infrastructure::video::gpu_detector::render_node(gpu.index) {
            return Some(node);
        }
    }
    std::fs::read_dir("/dev/dri")
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
        .map(|entry| entry.path())
        .min()
}
