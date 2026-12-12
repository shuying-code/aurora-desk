// Windows 下按 GUI 子系统链接，双击启动不会再带出控制台黑窗口。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() {
    // GUI 子系统进程默认没有控制台；`host` / `probe` 子命令从终端启动时先挂回
    // 父控制台，会话码、错误提示等输出照常可见（双击启动时父进程没有控制台，
    // 挂接失败，进程保持无窗口）。
    #[cfg(windows)]
    attach_parent_console();

    let args: Vec<String> = std::env::args().skip(1).collect();
    // 被控端在普通权限下按需提权的输入助手进程。
    #[cfg(windows)]
    if let Some((port, token)) = input_helper_request(&args) {
        if let Err(err) = aurora_host::elevated::run_input_helper(port, &token) {
            eprintln!("aurora-desk input helper failed: {err}");
            std::process::exit(1);
        }
        return;
    }
    match args.first().map(String::as_str) {
        Some("host") => cli::run_host(args[1..].to_vec()),
        Some("probe") => cli::run_probe(args[1..].to_vec()),
        _ => {
            if let Err(err) = run_gui() {
                eprintln!("aurora-desk error: {err}");
                std::process::exit(1);
            }
        }
    }
}

/// 解析 `--input-helper-port <端口> --input-helper-token <令牌>`，识别被
/// UAC 提升后重新启动的本进程。
#[cfg(windows)]
fn input_helper_request(args: &[String]) -> Option<(u16, String)> {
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
    Some((port, token))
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
    if let Some(path) = aurora_client::logging::init() {
        log::info!("日志文件: {}", path.display());
    }
    for gpu in aurora_video::gpus() {
        log::info!("GPU: {gpu}");
    }

    // `--hidden` starts the process as a pure background worker: the browser
    // UI stays usable without the native window ever appearing. The global
    // hotkey and the browser UI's "召唤客户端" can still bring it up.
    let start_hidden = std::env::args().any(|arg| arg == "--hidden" || arg == "--background");

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let _guard = runtime.enter();

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Aurora Desk")
            .with_inner_size([1100.0, 700.0])
            // 最小尺寸保持小屏可用：窄显示器（含高 DPI 缩放的笔记本）不再
            // 因为硬编码的 820x560 而把窗口撑出屏幕，实际限制由首帧按
            // 当前显示器尺寸再收紧一次（见 `fit_window_to_monitor`）。
            .with_min_inner_size([560.0, 420.0])
            .with_clamp_size_to_monitor_size(true)
            .with_transparent(true)
            .with_app_id("aurora-desk"),
        ..Default::default()
    };
    eframe::run_native(
        "Aurora Desk",
        options,
        Box::new(|cc| {
            Ok(Box::new(aurora_client::AuroraApp::new(
                cc,
                runtime.handle().clone(),
                start_hidden,
            )))
        }),
    )
}
