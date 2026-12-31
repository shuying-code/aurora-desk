//! FFmpeg 查找与硬件编解码能力探测服务（对应 Java 工程中的 `com.aurora.client.service` 包）。

//! FFmpeg 与 GPU 硬件编解码后端探测实现。

use std::{ // 引入模块 std::
    collections::{HashMap, HashSet}, // 字段/参数 collections
    env, // 传入或列举 env
    path::{Path, PathBuf}, // 字段/参数 path
    process::{Command, Stdio}, // 字段/参数 process
    sync::{Mutex, OnceLock}, // 字段/参数 sync
}; // 结束代码块

use aurora_client_core::model::video_model::{DecodeBackend, EncoderBackend, Gpu, GpuKind, GpuVendor}; // 引入模块 aurora_client_core::model::video_model::

/// 缓存本机 GPU 列表。
pub fn gpus() -> &'static [Gpu] { // 定义公开函数 gpus
    static GPUS: OnceLock<Vec<Gpu>> = OnceLock::new(); // 定义静态变量 GPUS
    GPUS.get_or_init(|| { // 执行语句
        let gpus = crate::gpu_detector::enumerate(); // 绑定变量 gpus
        log::info!("detected {} GPU(s)", gpus.len()); // 字段/参数 log
        for gpu in &gpus { // 遍历循环
            log::info!("GPU: {gpu}"); // 字段/参数 log
        } // 结束代码块
        gpus // 执行语句
    }) // 结束代码块
} // 结束代码块

/// 查找 FFmpeg 可执行文件（不搜索当前工作目录）。
pub fn ffmpeg_path() -> Option<PathBuf> { // 定义公开函数 ffmpeg_path
    if !cfg!(any( // 条件判断
        target_os = "windows", // 赋值 target_os
        target_os = "linux", // 赋值 target_os
        target_os = "macos" // 赋值 target_os
    )) { // 执行语句
        return None; // 返回结果
    } // 结束代码块
    if let Some(value) = env::var_os("AURORA_FFMPEG") { // 模式匹配条件分支
        if value == "off" { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        let path = PathBuf::from(value); // 绑定变量 path
        return (path.is_absolute() && path.is_file()).then_some(path); // 返回结果
    } // 结束代码块
    let name = if cfg!(windows) { // 绑定变量 name
        "ffmpeg.exe" // 执行语句
    } else { // 否则分支
        "ffmpeg" // 执行语句
    }; // 结束代码块
    env::current_exe() // 字段/参数 env
        .ok() // 调用方法 ok
        .and_then(|exe| Some(exe.parent()?.join(name)).filter(|path| path.is_file())) // 映射转换值
        .or_else(|| { // 调用方法 or_else
            env::split_paths(&env::var_os("PATH")?) // 字段/参数 env
                .filter(|path| path.is_absolute()) // 按条件过滤
                .map(|directory| directory.join(name)) // 映射转换值
                .find(|file| file.is_file()) // 调用方法 find
        }) // 结束代码块
} // 结束代码块

pub fn ffmpeg(path: &Path) -> Command { // 定义公开函数 ffmpeg
    let mut command = Command::new(path); // 声明可变变量 command
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]); // 执行语句
    #[cfg(windows)] // 条件编译属性
    { // 开始代码块
        use std::os::windows::process::CommandExt; // 引入模块 std::os::windows::process::CommandExt
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW（执行语句）
    } // 结束代码块
    command // 执行语句
} // 结束代码块

const NVENC: (&str, &[&str]) = ( // 定义常量 NVENC
    "h264_nvenc", // 执行语句
    &[ // 执行语句
        "-preset", // 执行语句
        "p1", // 执行语句
        "-tune", // 执行语句
        "ull", // 执行语句
        "-zerolatency", // 执行语句
        "1", // 执行语句
        "-delay", // 执行语句
        "0", // 执行语句
        "-rc-lookahead", // 执行语句
        "0", // 执行语句
        "-profile:v", // 执行语句
        "high", // 执行语句
    ], // 结束代码块
); // 执行语句
// V2 优化：移除 `-forced_idr 1 -idr_interval 0`，允许 QSV 输出 P 帧大幅降低带宽。
const QSV: (&str, &[&str]) = ( // 定义常量 QSV
    "h264_qsv", // 执行语句
    &[ // 执行语句
        "-preset", // 执行语句
        "veryfast", // 执行语句
        "-async_depth", // 执行语句
        "1", // 执行语句
        "-look_ahead", // 执行语句
        "0", // 执行语句
        "-profile:v", // 执行语句
        "high", // 执行语句
    ], // 结束代码块
); // 执行语句
const AMF: (&str, &[&str]) = ( // 定义常量 AMF
    "h264_amf", // 执行语句
    &[ // 执行语句
        "-usage", // 执行语句
        "ultralowlatency", // 执行语句
        "-quality", // 执行语句
        "speed", // 执行语句
        "-profile:v", // 执行语句
        "high", // 执行语句
        "-frame_skipping", // 执行语句
        "false", // 执行语句
        "-enforce_hrd", // 执行语句
        "false", // 执行语句
    ], // 结束代码块
); // 执行语句
const D3D12VA: (&str, &[&str]) = ( // 定义常量 D3D12VA
    "h264_d3d12va", // 执行语句
    &["-async_depth", "1", "-profile", "high"], // 执行语句
); // 执行语句
const MEDIA_FOUNDATION: (&str, &[&str]) = ( // 定义常量 MEDIA_FOUNDATION
    "h264_mf", // 执行语句
    &[ // 执行语句
        "-hw_encoding", // 执行语句
        "1", // 执行语句
        "-scenario", // 执行语句
        "display_remoting", // 执行语句
        "-profile:v", // 执行语句
        "100", // 执行语句
    ], // 结束代码块
); // 执行语句
const VIDEO_TOOLBOX: (&str, &[&str]) = ( // 定义常量 VIDEO_TOOLBOX
    "h264_videotoolbox", // 执行语句
    &["-realtime", "1", "-allow_sw", "0", "-profile:v", "high"], // 执行语句
); // 执行语句
const VAAPI: (&str, &[&str]) = ( // 定义常量 VAAPI
    "h264_vaapi", // 执行语句
    &["-async_depth", "1", "-profile:v", "high"], // 执行语句
); // 执行语句
const V4L2M2M: (&str, &[&str]) = ("h264_v4l2m2m", &[]); // 定义常量 V4L2M2M
const RKMPP: (&str, &[&str]) = ("h264_rkmpp", &[]); // 定义常量 RKMPP
const OMX: (&str, &[&str]) = ("h264_omx", &[]); // 定义常量 OMX

fn backend( // 定义函数 backend
    codec: (&'static str, &'static [&'static str]), // 字段/参数 codec
    device: Option<(&'static str, u32)>, // 字段/参数 device
) -> EncoderBackend { // 执行语句
    EncoderBackend { // 构造或分支 EncoderBackend
        codec_name: codec.0, // 字段/参数 codec_name
        options: codec.1, // 字段/参数 options
        device, // 传入或列举 device
    } // 结束代码块
} // 结束代码块

pub(crate) fn ranked_gpus(gpus: &[Gpu]) -> Vec<&Gpu> { // 定义公开函数 ranked_gpus
    let mut ranked: Vec<&Gpu> = gpus // 声明可变变量 ranked
        .iter() // 调用方法 iter
        .filter(|gpu| gpu.is_hardware() && gpu.vendor != GpuVendor::Other) // 按条件过滤
        .collect(); // 收集为集合
    ranked.sort_by_key(|gpu| { // 执行语句
        ( // 开始代码块
            !gpu.primary, // 执行语句
            !gpu.has_display, // 执行语句
            matches!(gpu.kind, GpuKind::Software), // 执行语句
            gpu.index, // 执行语句
        ) // 结束代码块
    }); // 结束代码块
    ranked // 执行语句
} // 结束代码块

pub(crate) fn windows_encoder_backends(gpus: &[Gpu]) -> Vec<EncoderBackend> { // 定义公开函数 windows_encoder_backends
    let canonical = [QSV, NVENC, AMF]; // 绑定变量 canonical
    let mut added = [false; 3]; // 声明可变变量 added
    let mut plan = Vec::new(); // 声明可变变量 plan
    let mut nvidia_rank = 0u32; // 声明可变变量 nvidia_rank
    let ranked = ranked_gpus(gpus); // 绑定变量 ranked
    let primary_is_qualcomm = ranked // 绑定变量 primary_is_qualcomm
        .first() // 调用方法 first
        .is_some_and(|gpu| gpu.vendor == GpuVendor::Qualcomm); // 调用方法 is_some_and
    let primary_index = ranked.first().map(|gpu| gpu.index); // 绑定变量 primary_index

    if primary_is_qualcomm { // 条件判断
        let device = primary_index.filter(|&idx| idx > 0).map(|idx| ("device", idx)); // 绑定变量 device
        plan.push(backend(D3D12VA, device)); // 执行语句
        plan.push(backend(MEDIA_FOUNDATION, None)); // 执行语句
    } // 结束代码块

    for gpu in ranked { // 遍历循环
        match gpu.vendor { // 模式匹配分支
            GpuVendor::Intel => { // 匹配分支处理
                added[0] = true; // 赋值 added[0]
                let device = (gpu.index > 0).then_some(("device", gpu.index)); // 绑定变量 device
                plan.push(backend(QSV, device)); // 执行语句
            } // 结束代码块
            GpuVendor::Nvidia => { // 匹配分支处理
                added[1] = true; // 赋值 added[1]
                let device = (nvidia_rank > 0).then_some(("gpu", nvidia_rank)); // 绑定变量 device
                nvidia_rank += 1; // 执行语句
                plan.push(backend(NVENC, device)); // 执行语句
            } // 结束代码块
            GpuVendor::Amd => { // 匹配分支处理
                added[2] = true; // 赋值 added[2]
                let device = (gpu.index > 0).then_some(("device", gpu.index)); // 绑定变量 device
                plan.push(backend(AMF, device)); // 执行语句
            } // 结束代码块
            _ => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
    for (slot, codec) in canonical.into_iter().enumerate() { // 遍历循环
        if !added[slot] { // 条件判断
            plan.push(backend(codec, None)); // 执行语句
        } // 结束代码块
    } // 结束代码块
    if !primary_is_qualcomm { // 条件判断
        let device = primary_index.filter(|&idx| idx > 0).map(|idx| ("device", idx)); // 绑定变量 device
        plan.push(backend(D3D12VA, device)); // 执行语句
        plan.push(backend(MEDIA_FOUNDATION, None)); // 执行语句
    } // 结束代码块
    plan // 执行语句
} // 结束代码块

pub(crate) fn linux_encoder_backends(gpus: &[Gpu]) -> Vec<EncoderBackend> { // 定义公开函数 linux_encoder_backends
    let ranked = ranked_gpus(gpus); // 绑定变量 ranked
    let primary = ranked.first().map(|gpu| gpu.vendor); // 绑定变量 primary
    let has_mpp = Path::new("/dev/mpp_service").exists(); // 绑定变量 has_mpp
    let mut plan = Vec::new(); // 声明可变变量 plan
    match primary { // 模式匹配分支
        Some(GpuVendor::Rockchip) => { // 构造有值选项
            plan.push(backend(RKMPP, None)); // 执行语句
            plan.push(backend(V4L2M2M, None)); // 执行语句
            plan.push(backend(VAAPI, None)); // 执行语句
            plan.push(backend(OMX, None)); // 执行语句
        } // 结束代码块
        Some( // 构造有值选项
            GpuVendor::Amlogic // 执行语句
            | GpuVendor::Allwinner // 执行语句
            | GpuVendor::Broadcom // 执行语句
            | GpuVendor::Qualcomm // 执行语句
            | GpuVendor::Arm // 执行语句
            | GpuVendor::MediaTek // 执行语句
            | GpuVendor::PowerVr, // 执行语句
        ) => { // 匹配分支处理
            if has_mpp { // 条件判断
                plan.push(backend(RKMPP, None)); // 执行语句
            } // 结束代码块
            plan.push(backend(V4L2M2M, None)); // 执行语句
            if !has_mpp { // 条件判断
                plan.push(backend(RKMPP, None)); // 执行语句
            } // 结束代码块
            plan.push(backend(OMX, None)); // 执行语句
            plan.push(backend(VAAPI, None)); // 执行语句
        } // 结束代码块
        Some(GpuVendor::Nvidia) => { // 构造有值选项
            plan.push(backend(NVENC, None)); // 执行语句
            plan.push(backend(VAAPI, None)); // 执行语句
            plan.push(backend(QSV, None)); // 执行语句
            plan.push(backend(AMF, None)); // 执行语句
            plan.push(backend(V4L2M2M, None)); // 执行语句
            plan.push(backend(RKMPP, None)); // 执行语句
            plan.push(backend(OMX, None)); // 执行语句
        } // 结束代码块
        _ => { // 匹配分支处理
            if has_mpp { // 条件判断
                plan.push(backend(RKMPP, None)); // 执行语句
            } // 结束代码块
            plan.push(backend(VAAPI, None)); // 执行语句
            if primary == Some(GpuVendor::Amd) { // 条件判断
                plan.push(backend(AMF, None)); // 执行语句
                plan.push(backend(QSV, None)); // 执行语句
                plan.push(backend(NVENC, None)); // 执行语句
            } else if primary == Some(GpuVendor::Intel) { // 否则若满足条件
                plan.push(backend(QSV, None)); // 执行语句
                plan.push(backend(NVENC, None)); // 执行语句
                plan.push(backend(AMF, None)); // 执行语句
            } else { // 否则分支
                plan.push(backend(NVENC, None)); // 执行语句
                plan.push(backend(QSV, None)); // 执行语句
                plan.push(backend(AMF, None)); // 执行语句
            } // 结束代码块
            plan.push(backend(V4L2M2M, None)); // 执行语句
            if !has_mpp { // 条件判断
                plan.push(backend(RKMPP, None)); // 执行语句
            } // 结束代码块
            plan.push(backend(OMX, None)); // 执行语句
        } // 结束代码块
    } // 结束代码块
    plan // 执行语句
} // 结束代码块

/// 根据本机 GPU 列表生成硬件编码器探测顺序。
pub fn encoder_backends(gpus: &[Gpu]) -> Vec<EncoderBackend> { // 定义公开函数 encoder_backends
    if cfg!(windows) { // 条件判断
        windows_encoder_backends(gpus) // 调用 windows_encoder_backends
    } else if cfg!(target_os = "macos") { // 否则若满足条件
        vec![backend(VIDEO_TOOLBOX, None)] // 执行语句
    } else if cfg!(target_os = "android") { // 否则若满足条件
        vec![backend(("h264_mediacodec", &[]), None)] // 执行语句
    } else { // 否则分支
        linux_encoder_backends(gpus) // 调用 linux_encoder_backends
    } // 结束代码块
} // 结束代码块

pub(crate) fn windows_decoder_backends(gpus: &[Gpu]) -> Vec<DecodeBackend> { // 定义公开函数 windows_decoder_backends
    let ranked = ranked_gpus(gpus); // 绑定变量 ranked
    let primary = ranked.first().copied(); // 绑定变量 primary
    let primary_device = primary.map(|gpu| gpu.index).filter(|&idx| idx > 0); // 绑定变量 primary_device
    let has_intel = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Intel); // 绑定变量 has_intel
    let has_nvidia = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Nvidia); // 绑定变量 has_nvidia
    let has_amd = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Amd); // 绑定变量 has_amd

    let mut plan = Vec::new(); // 声明可变变量 plan
    if let Some(dev) = primary_device { // 模式匹配条件分支
        plan.push(DecodeBackend::hwaccel("d3d11va", "d3d11", Some(dev))); // 执行语句
    } // 结束代码块
    plan.push(DecodeBackend::hwaccel("d3d11va", "d3d11", None)); // 执行语句
    plan.push(DecodeBackend::hwaccel("dxva2", "dxva2_vld", None)); // 执行语句
    if has_intel { // 条件判断
        plan.push(DecodeBackend::hwaccel("qsv", "qsv", None)); // 执行语句
    } // 结束代码块
    if has_nvidia { // 条件判断
        plan.push(DecodeBackend::hwaccel("cuda", "cuda", None)); // 执行语句
    } // 结束代码块
    if has_amd { // 条件判断
        plan.push(DecodeBackend::codec("h264_amf")); // 执行语句
    } // 结束代码块
    plan.push(DecodeBackend::hwaccel("d3d12va", "d3d12", primary_device)); // 执行语句
    if !has_intel { // 条件判断
        plan.push(DecodeBackend::hwaccel("qsv", "qsv", None)); // 执行语句
    } // 结束代码块
    if !has_nvidia { // 条件判断
        plan.push(DecodeBackend::hwaccel("cuda", "cuda", None)); // 执行语句
    } // 结束代码块
    if !has_amd { // 条件判断
        plan.push(DecodeBackend::codec("h264_amf")); // 执行语句
    } // 结束代码块
    plan // 执行语句
} // 结束代码块

pub(crate) fn linux_decoder_backends(gpus: &[Gpu]) -> Vec<DecodeBackend> { // 定义公开函数 linux_decoder_backends
    let ranked = ranked_gpus(gpus); // 绑定变量 ranked
    let primary = ranked.first().map(|gpu| gpu.vendor); // 绑定变量 primary
    match primary { // 模式匹配分支
        Some(GpuVendor::Rockchip) => vec![ // 构造有值选项
            DecodeBackend::codec("h264_rkmpp"), // 执行语句
            DecodeBackend::codec("h264_v4l2m2m"), // 执行语句
            DecodeBackend::hwaccel("vaapi", "vaapi", None), // 执行语句
            DecodeBackend::hwaccel("vulkan", "vulkan", None), // 执行语句
        ], // 结束代码块
        Some( // 构造有值选项
            GpuVendor::Amlogic // 执行语句
            | GpuVendor::Allwinner // 执行语句
            | GpuVendor::Broadcom // 执行语句
            | GpuVendor::Qualcomm // 执行语句
            | GpuVendor::Arm // 执行语句
            | GpuVendor::MediaTek // 执行语句
            | GpuVendor::PowerVr, // 执行语句
        ) => vec![ // 匹配分支处理
            DecodeBackend::codec("h264_v4l2m2m"), // 执行语句
            DecodeBackend::codec("h264_rkmpp"), // 执行语句
            DecodeBackend::hwaccel("vaapi", "vaapi", None), // 执行语句
            DecodeBackend::hwaccel("vulkan", "vulkan", None), // 执行语句
        ], // 结束代码块
        _ => { // 匹配分支处理
            let has_intel = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Intel); // 绑定变量 has_intel
            let mut plan = vec![DecodeBackend::hwaccel("vaapi", "vaapi", None)]; // 声明可变变量 plan
            if has_intel { // 条件判断
                plan.push(DecodeBackend::hwaccel("qsv", "qsv", None)); // 执行语句
                plan.push(DecodeBackend::hwaccel("cuda", "cuda", None)); // 执行语句
            } else { // 否则分支
                plan.push(DecodeBackend::hwaccel("cuda", "cuda", None)); // 执行语句
                plan.push(DecodeBackend::hwaccel("qsv", "qsv", None)); // 执行语句
            } // 结束代码块
            plan.push(DecodeBackend::hwaccel("vulkan", "vulkan", None)); // 执行语句
            plan.push(DecodeBackend::codec("h264_v4l2m2m")); // 执行语句
            plan.push(DecodeBackend::codec("h264_rkmpp")); // 执行语句
            plan // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 根据本机 GPU 列表生成硬件解码器探测顺序。
pub fn decoder_backends(gpus: &[Gpu]) -> Vec<DecodeBackend> { // 定义公开函数 decoder_backends
    if cfg!(windows) { // 条件判断
        windows_decoder_backends(gpus) // 调用 windows_decoder_backends
    } else if cfg!(target_os = "macos") { // 否则若满足条件
        vec![DecodeBackend::hwaccel("videotoolbox", "videotoolbox_vld", None)] // 执行语句
    } else if cfg!(target_os = "android") { // 否则若满足条件
        vec![DecodeBackend::codec("h264_mediacodec")] // 执行语句
    } else { // 否则分支
        linux_decoder_backends(gpus) // 调用 linux_decoder_backends
    } // 结束代码块
} // 结束代码块

type EncoderOptionNames = Option<HashSet<String>>; // 定义类型别名 EncoderOptionNames

static ENCODER_OPTIONS: OnceLock<Mutex<HashMap<&'static str, EncoderOptionNames>>> = // 定义静态变量 ENCODER_OPTIONS
    OnceLock::new(); // 执行语句

fn read_encoder_options(path: &Path, codec: &str) -> Option<HashSet<String>> { // 定义函数 read_encoder_options
    let mut command = ffmpeg(path); // 声明可变变量 command
    command // 执行语句
        .arg("-h") // 调用方法 arg
        .arg(format!("encoder={codec}")) // 调用方法 arg
        .stdin(Stdio::null()) // 调用方法 stdin
        .stdout(Stdio::piped()) // 调用方法 stdout
        .stderr(Stdio::null()); // 调用方法 stderr
    let output = command.output().ok()?; // 绑定变量 output
    if !output.status.success() { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    Some(parse_option_names(&String::from_utf8_lossy(&output.stdout))) // 构造有值选项
} // 结束代码块

pub(crate) fn parse_option_names(stdout: &str) -> HashSet<String> { // 定义公开函数 parse_option_names
    let mut names = HashSet::new(); // 声明可变变量 names
    for line in stdout.lines() { // 遍历循环
        let Some(rest) = line.trim_start().strip_prefix('-') else { // 绑定变量 Some
            continue; // 跳过本轮继续循环
        }; // 结束代码块
        let name: String = rest // 绑定变量 name
            .chars() // 调用方法 chars
            .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_') // 调用方法 take_while
            .collect(); // 收集为集合
        if !name.is_empty() { // 条件判断
            names.insert(name); // 执行语句
        } // 结束代码块
    } // 结束代码块
    names // 执行语句
} // 结束代码块

fn encoder_option_names(path: &Path, codec: &'static str) -> Option<HashSet<String>> { // 定义函数 encoder_option_names
    let cache = ENCODER_OPTIONS.get_or_init(|| Mutex::new(HashMap::new())); // 绑定变量 cache
    let mut guard = cache // 声明可变变量 guard
        .lock() // 调用方法 lock
        .unwrap_or_else(|poisoned| poisoned.into_inner()); // 调用方法 unwrap_or_else
    if let Some(names) = guard.get(codec) { // 模式匹配条件分支
        return names.clone(); // 返回结果
    } // 结束代码块
    let names = read_encoder_options(path, codec); // 绑定变量 names
    guard.insert(codec, names.clone()); // 执行语句
    names // 执行语句
} // 结束代码块

/// 检查当前 FFmpeg 的指定编码器是否支持某个 AVOption。
pub fn supports_encoder_option(path: &Path, codec: &'static str, option: &'static str) -> bool { // 定义公开函数 supports_encoder_option
    encoder_option_names(path, codec).is_some_and(|names| names.contains(option)) // 调用 encoder_option_names
} // 结束代码块

/// 为 VAAPI 选择渲染节点，优先主显示 GPU。
pub fn vaapi_device(_gpus: &[Gpu]) -> Option<PathBuf> { // 定义公开函数 vaapi_device
    #[cfg(target_os = "linux")] // 条件编译属性
    for gpu in ranked_gpus(_gpus) { // 遍历循环
        if let Some(node) = crate::gpu_detector::render_node(gpu.index) { // 模式匹配条件分支
            return Some(node); // 返回结果
        } // 结束代码块
    } // 结束代码块
    std::fs::read_dir("/dev/dri") // 字段/参数 std
        .ok()? // 调用方法 ok
        .flatten() // 调用方法 flatten
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD")) // 按条件过滤
        .map(|entry| entry.path()) // 映射转换值
        .min() // 调用方法 min
} // 结束代码块
