// Windows 下按 GUI 子系统链接，双击启动不会再带出控制台黑窗口。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // 合并后的单文件客户端同时承担 Windows 安全桌面 LocalSystem 服务与 Winlogon 助手。
    // 必须在挂接控制台或初始化 GUI 之前直接转交服务调度器。
    #[cfg(windows)]
    if args.first().map(String::as_str) == Some(aurora_host::secure::SECURE_SERVICE_FLAG) {
        std::process::exit(aurora_host::secure::service_cli_with_args(&args[1..]));
    }

    // GUI 子系统进程默认没有控制台；`host` / `probe` 子命令从终端启动时先挂回
    // 父控制台，会话码、错误提示等输出照常可见（双击启动时父进程没有控制台，
    // 挂接失败，进程保持无窗口）。
    #[cfg(windows)]
    attach_parent_console();

    // 被控端在普通权限下按需提权的输入助手进程。
    #[cfg(windows)]
    if let Some((port, token, user_sid)) = input_helper_request(&args) {
        if let Err(err) = aurora_host::elevated::run_input_helper(port, &token, user_sid.as_deref())
        {
            eprintln!("aurora-desk input helper failed: {err}");
            std::process::exit(1);
        }
        return;
    }
    // 启动即强制要求管理员权限；用户拒绝 UAC 授权时直接退出，不启动程序。
    #[cfg(windows)]
    aurora_host::elevated::ensure_elevated_or_exit();
    match args.first().map(String::as_str) {
        Some("host") => cli::run_host(args[1..].to_vec()),
        Some("probe") => cli::run_probe(args[1..].to_vec()),
        _ => match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run_gui)) {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                report_gui_failure(&format!("图形界面启动失败：{err}"));
                std::process::exit(1);
            }
            Err(_) => {
                report_gui_failure("程序遇到未捕获异常并已终止。");
                std::process::exit(1);
            }
        },
    }
}

/// 解析 `--input-helper-port <端口> --input-helper-token <令牌>`，识别被
/// UAC 提升后重新启动的本进程。
#[cfg(windows)]
fn input_helper_request(args: &[String]) -> Option<(u16, String, Option<String>)> {
    let port = args
        .iter()
        .position(|arg| arg == "--input-helper-port")
        .and_then(|index| args.get(index + 1))?
        .parse::<u16>()
        .ok()?;
    let token = args
        .iter()
        .position(|arg| arg == "--input-helper-token")
        .and_then(|index| args.get(index + 1))?
        .clone();
    let user_sid = args
        .iter()
        .position(|arg| arg == "--input-helper-user-sid")
        .and_then(|index| args.get(index + 1))
        .cloned();
    Some((port, token, user_sid))
}

/// 把进程挂到启动它的终端上，并让 stdout/stderr 指向该控制台。
#[cfg(windows)]
fn attach_parent_console() {
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        AttachConsole, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };

    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        let console: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
        let handle: HANDLE = CreateFileW(
            console.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return;
        }
        // 句柄留给进程生命周期，不关闭。
        SetStdHandle(STD_OUTPUT_HANDLE, handle);
        SetStdHandle(STD_ERROR_HANDLE, handle);
    }
}

#[cfg(target_os = "android")]
fn main() {
    if let Err(err) = run_gui() {
        eprintln!("aurora-desk error: {err}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "android"))]
mod cli;

fn run_gui() -> eframe::Result {
    // 桌面端日志统一落文件（位置见 `--log-file` / `AURORA_LOG_DIR`），不再依赖控制台。
    #[cfg(not(target_os = "android"))]
    aurora_client_lib::logging::install_panic_hook();
    #[cfg(not(target_os = "android"))]
    if let Some(path) = aurora_client_lib::logging::init() {
        log::info!("日志文件: {}", path.display());
    }
    for gpu in aurora_video::gpus() {
        log::info!("GPU: {gpu}");
    }

    // `--hidden` starts the process as a pure background worker: the browser
    // UI stays usable without the native window ever appearing. The global
    // hotkey and the browser UI's "召唤客户端" can still bring it up.
    let start_hidden = std::env::args().any(|arg| arg == "--hidden" || arg == "--background");

    let renderer = desktop_renderer();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let _guard = runtime.enter();

    let options = eframe::NativeOptions {
        renderer,
        hardware_acceleration: eframe::HardwareAcceleration::Preferred,
        vsync: false,
        #[cfg(not(target_os = "android"))]
        wgpu_options: build_wgpu_options(),
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Aurora Desk")
            .with_inner_size([1100.0, 700.0])
            // 最小尺寸保持小屏可用：窄显示器（含高 DPI 缩放的笔记本）不再
            // 因为硬编码的 820x560 而把窗口撑出屏幕，实际限制由首帧按
            // 当前显示器尺寸再收紧一次（见 `fit_window_to_monitor`）。
            .with_min_inner_size([560.0, 420.0])
            .with_clamp_size_to_monitor_size(true)
            // The D3D12 wgpu surface is opaque. The client paints its own
            // background, so requesting alpha would only add a warning.
            .with_transparent(matches!(renderer, eframe::Renderer::Glow))
            .with_app_id("aurora-desk"),
        ..Default::default()
    };
    eframe::run_native(
        "Aurora Desk",
        options,
        Box::new(|cc| {
            Ok(Box::new(aurora_client_lib::AuroraApp::new(
                cc,
                runtime.handle().clone(),
                start_hidden,
            )))
        }),
    )
}

fn desktop_renderer() -> eframe::Renderer {
    // The legacy AMD OpenGL driver (atio6axx.dll) has crashed inside WGL on
    // some RX 580 systems. Default to wgpu (D3D12/Vulkan on Windows, Vulkan/GL
    // on Linux, Metal on macOS) and keep OpenGL only as an explicit escape hatch.
    let renderer = match std::env::var("AURORA_RENDERER") {
        Ok(value) if matches!(value.to_ascii_lowercase().as_str(), "glow" | "opengl") => {
            log::warn!("使用 OpenGL 兼容渲染器（AURORA_RENDERER={value}）");
            eframe::Renderer::Glow
        }
        _ => eframe::Renderer::Wgpu,
    };
    if matches!(renderer, eframe::Renderer::Wgpu) {
        log::info!("GUI 渲染器: wgpu (GPU 优先)");
    }
    renderer
}

#[cfg(not(target_os = "android"))]
fn build_wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::wgpu;

    let backends = wgpu::Backends::from_env().unwrap_or_else(|| {
        if cfg!(windows) {
            // DX12 first with Vulkan fallback for older/non-DX12 adapters; avoids crashing atio6axx OpenGL.
            wgpu::Backends::DX12 | wgpu::Backends::VULKAN
        } else if cfg!(target_os = "macos") {
            wgpu::Backends::METAL
        } else {
            // Linux / ARM SBC / TV box: Vulkan first, GL/GLES fallback.
            wgpu::Backends::VULKAN | wgpu::Backends::GL
        }
    });

    let primary_vendor = aurora_client_lib::gpu_video::primary_hardware_vendor(aurora_video::gpus());
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::default();
    setup.instance_descriptor.backends = backends;
    setup.power_preference = wgpu::PowerPreference::HighPerformance;
    setup.native_adapter_selector = Some(std::sync::Arc::new(move |adapters, surface| {
        let candidates: Vec<&wgpu::Adapter> = adapters
            .iter()
            .filter(|adapter| surface.is_none_or(|surf| adapter.is_surface_supported(surf)))
            .collect();
        let pool = if candidates.is_empty() {
            adapters.iter().collect()
        } else {
            candidates
        };
        let best = pool
            .into_iter()
            .max_by_key(|adapter| {
                aurora_client_lib::gpu_video::score_adapter(&adapter.get_info(), primary_vendor)
            })
            .cloned()
            .ok_or_else(|| "no compatible wgpu adapter found".to_string())?;
        let info = best.get_info();
        log::info!(
            "wgpu GPU selected: {} (vendor=0x{:04X}, type={:?}, backend={:?})",
            info.name,
            info.vendor,
            info.device_type,
            info.backend,
        );
        Ok(best)
    }));

    eframe::egui_wgpu::WgpuConfiguration {
        present_mode: wgpu::PresentMode::AutoNoVsync,
        desired_maximum_frame_latency: Some(1),
        wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(setup),
        ..Default::default()
    }
}

#[cfg(not(target_os = "android"))]
fn report_gui_failure(message: &str) {
    let log = aurora_client_lib::logging::resolve_log_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "<未配置>".into());
    let crash = aurora_client_lib::logging::crash_log_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "<未配置>".into());
    let details = format!(
        "{message}\n\n\
         日志：{log}\n\
         崩溃记录：{crash}\n\n\
         若提示图形初始化失败，可尝试兼容渲染：\n\
         set AURORA_RENDERER=glow\n\
         然后重新启动 Aurora Desk。"
    );
    log::error!("{details}");
    eprintln!("aurora-desk error: {message}");
    show_error_dialog("Aurora Desk", &details);
}

#[cfg(windows)]
fn show_error_dialog(title: &str, message: &str) {
    use std::ptr;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    let title: Vec<u16> = format!("{title}\0").encode_utf16().collect();
    let message: Vec<u16> = format!("{message}\0").encode_utf16().collect();
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn show_error_dialog(_title: &str, _message: &str) {}
