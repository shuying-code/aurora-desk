//! Aurora Desk 客户端程序入口（对应 Java Spring Boot 主启动类）。

// Windows 下按 GUI 子系统链接，双击启动不会再带出控制台黑窗口。
#![cfg_attr(windows, windows_subsystem = "windows")] // 包级条件属性设置

mod controller; // 声明子模块 controller
mod desktop_backend; // 声明子模块 desktop_backend

#[cfg(not(target_os = "android"))] // 条件编译属性
fn main() { // 定义函数 main
    let args: Vec<String> = std::env::args().skip(1).collect(); // 绑定变量 args
    // 合并后的单文件客户端同时承担 Windows 安全桌面 LocalSystem 服务与 Winlogon 助手。
    // 必须在挂接控制台或初始化 GUI 之前直接转交服务调度器。
    #[cfg(windows)] // 条件编译属性
    if args.first().map(String::as_str) == Some(aurora_host::system::secure::SECURE_SERVICE_FLAG) { // 条件判断
        std::process::exit(aurora_host::system::secure::service_cli_with_args(&args[1..])); // 字段/参数 std
    } // 结束代码块

    // GUI 子系统进程默认没有控制台；`host` / `probe` 子命令从终端启动时先挂回
    // 父控制台，会话码、错误提示等输出照常可见（双击启动时父进程没有控制台，
    // 挂接失败，进程保持无窗口）。
    #[cfg(windows)] // 条件编译属性
    attach_parent_console(); // 调用 attach_parent_console

    // 被控端在普通权限下按需提权的输入助手进程。
    #[cfg(windows)] // 条件编译属性
    if let Some((port, token, user_sid)) = input_helper_request(&args) { // 模式匹配条件分支
        if let Err(err) = aurora_host::system::elevated::run_input_helper(port, &token, user_sid.as_deref()) // 模式匹配条件分支
        { // 开始代码块
            eprintln!("aurora-client input helper failed: {err}"); // 输出控制台信息
            std::process::exit(1); // 字段/参数 std
        } // 结束代码块
        return; // 返回结果
    } // 结束代码块
    // 启动即强制要求管理员权限；用户拒绝 UAC 授权时直接退出，不启动程序。
    #[cfg(windows)] // 条件编译属性
    aurora_host::system::elevated::ensure_elevated_or_exit(); // 字段/参数 aurora_host
    match args.first().map(String::as_str) { // 模式匹配分支
        Some("host") => cli::run_host(args[1..].to_vec()), // 构造有值选项
        Some("probe") => cli::run_probe(args[1..].to_vec()), // 构造有值选项
        _ => match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run_gui)) { // 匹配分支处理
            Ok(Ok(())) => {} // 返回成功结果
            Ok(Err(err)) => { // 返回成功结果
                report_gui_failure(&format!("图形界面启动失败：{err}")); // 调用 report_gui_failure
                std::process::exit(1); // 字段/参数 std
            } // 结束代码块
            Err(_) => { // 返回错误结果
                report_gui_failure("程序遇到未捕获异常并已终止。"); // 调用 report_gui_failure
                std::process::exit(1); // 字段/参数 std
            } // 结束代码块
        }, // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 解析 `--input-helper-port <端口> --input-helper-token <令牌>`，识别被
/// UAC 提升后重新启动的本进程。
#[cfg(windows)] // 条件编译属性
fn input_helper_request(args: &[String]) -> Option<(u16, String, Option<String>)> { // 定义函数 input_helper_request
    let port = args // 绑定变量 port
        .iter() // 调用方法 iter
        .position(|arg| arg == "--input-helper-port") // 调用方法 position
        .and_then(|index| args.get(index + 1))? // 映射转换值
        .parse::<u16>() // 调用方法 parse
        .ok()?; // 调用方法 ok
    let token = args // 绑定变量 token
        .iter() // 调用方法 iter
        .position(|arg| arg == "--input-helper-token") // 调用方法 position
        .and_then(|index| args.get(index + 1))? // 映射转换值
        .clone(); // 克隆数据
    let user_sid = args // 绑定变量 user_sid
        .iter() // 调用方法 iter
        .position(|arg| arg == "--input-helper-user-sid") // 调用方法 position
        .and_then(|index| args.get(index + 1)) // 映射转换值
        .cloned(); // 调用方法 cloned
    Some((port, token, user_sid)) // 构造有值选项
} // 结束代码块

/// 把进程挂到启动它的终端上，并让 stdout/stderr 指向该控制台。
#[cfg(windows)] // 条件编译属性
fn attach_parent_console() { // 定义函数 attach_parent_console
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE}; // 引入模块 windows_sys::Win32::Foundation::
    use windows_sys::Win32::Storage::FileSystem::{ // 引入模块 windows_sys::Win32::Storage::FileSyst...
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, // 构造或分支 CreateFileW
    }; // 结束代码块
    use windows_sys::Win32::System::Console::{ // 引入模块 windows_sys::Win32::System::Console::
        AttachConsole, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, // 构造或分支 AttachConsole
    }; // 结束代码块

    unsafe { // 不安全代码块
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let console: Vec<u16> = "CONOUT$\0".encode_utf16().collect(); // 绑定变量 console
        let handle: HANDLE = CreateFileW( // 绑定变量 handle
            console.as_ptr(), // 执行语句
            GENERIC_WRITE, // 构造或分支 GENERIC_WRITE
            FILE_SHARE_READ | FILE_SHARE_WRITE, // 执行语句
            std::ptr::null(), // 字段/参数 std
            OPEN_EXISTING, // 构造或分支 OPEN_EXISTING
            0, // 执行语句
            std::ptr::null_mut(), // 字段/参数 std
        ); // 执行语句
        if handle == INVALID_HANDLE_VALUE { // 条件判断
            return; // 返回结果
        } // 结束代码块
        // 句柄留给进程生命周期，不关闭。
        SetStdHandle(STD_OUTPUT_HANDLE, handle); // 调用 SetStdHandle
        SetStdHandle(STD_ERROR_HANDLE, handle); // 调用 SetStdHandle
    } // 结束代码块
} // 结束代码块

#[cfg(target_os = "android")] // 条件编译属性
fn main() { // 定义函数 main
    if let Err(err) = run_gui() { // 模式匹配条件分支
        eprintln!("aurora-client error: {err}"); // 输出控制台信息
        std::process::exit(1); // 字段/参数 std
    } // 结束代码块
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
mod cli { // 声明子模块 cli
    pub use crate::controller::cli_controller::{run_host, run_probe}; // 引入模块 crate::controller::cli_controller::
} // 结束代码块

fn run_gui() -> eframe::Result { // 定义函数 run_gui
    // 桌面端日志统一落文件（位置见 `--log-file` / `AURORA_LOG_DIR`），不再依赖控制台。
    #[cfg(not(target_os = "android"))] // 条件编译属性
    aurora_client_core::config::client_config::install_panic_hook(); // 字段/参数 aurora_client_core
    #[cfg(not(target_os = "android"))] // 条件编译属性
    if let Some(path) = aurora_client_core::config::client_config::init() { // 模式匹配条件分支
        log::info!("日志文件: {}", path.display()); // 字段/参数 log
    } // 结束代码块
    for gpu in aurora_video::gpus() { // 遍历循环
        log::info!("GPU: {gpu}"); // 字段/参数 log
    } // 结束代码块

    // `--hidden` 使进程作为纯后台工作进程启动：原生窗口不显示，但浏览器 UI
    // 保持可用。仍可通过全局热键或浏览器 UI 中的“召唤客户端”将其唤出。
    let start_hidden = std::env::args().any(|arg| arg == "--hidden" || arg == "--background"); // 绑定变量 start_hidden

    let renderer = desktop_renderer(); // 绑定变量 renderer
    let runtime = tokio::runtime::Builder::new_multi_thread() // 绑定变量 runtime
        .enable_all() // 调用方法 enable_all
        .build() // 调用方法 build
        .expect("tokio runtime"); // 提取结果值
    let _guard = runtime.enter(); // 绑定变量 _guard

    let options = eframe::NativeOptions { // 绑定变量 options
        renderer, // 传入或列举 renderer
        hardware_acceleration: eframe::HardwareAcceleration::Preferred, // 字段/参数 hardware_acceleration
        vsync: false, // 字段/参数 vsync
        #[cfg(not(target_os = "android"))] // 条件编译属性
        wgpu_options: build_wgpu_options(), // 字段/参数 wgpu_options
        viewport: eframe::egui::ViewportBuilder::default() // 字段/参数 viewport
            .with_title("Aurora Desk") // 调用方法 with_title
            .with_inner_size([1100.0, 700.0]) // 调用方法 with_inner_size
            // 最小尺寸保持小屏可用：窄显示器（含高 DPI 缩放的笔记本）不再
            // 因为硬编码的 820x560 而把窗口撑出屏幕，实际限制由首帧按
            // 当前显示器尺寸再收紧一次（见 `fit_window_to_monitor`）。
            .with_min_inner_size([560.0, 420.0]) // 调用方法 with_min_inner_size
            .with_clamp_size_to_monitor_size(true) // 调用方法 with_clamp_size_to_monitor_size
            // D3D12 的 wgpu 渲染表面是不透明的。客户端自行绘制背景，
            // 因此请求 alpha 通道只会产生多余警告。
            .with_transparent(matches!(renderer, eframe::Renderer::Glow)) // 调用方法 with_transparent
            .with_app_id("aurora-desk"), // 调用方法 with_app_id
        ..Default::default() // 链式调用
    }; // 结束代码块
    let backend = std::sync::Arc::new(desktop_backend::DesktopBackend::new(runtime.handle().clone())); // 绑定变量 backend
    eframe::run_native( // 字段/参数 eframe
        "Aurora Desk", // 执行语句
        options, // 传入或列举 options
        Box::new(move |cc| { // 执行语句
            Ok(Box::new(aurora_ui::AuroraApp::new( // 返回成功结果
                cc, // 传入或列举 cc
                backend, // 传入或列举 backend
                start_hidden, // 传入或列举 start_hidden
            ))) // 执行语句
        }), // 执行语句
    ) // 结束代码块
} // 结束代码块

fn desktop_renderer() -> eframe::Renderer { // 定义函数 desktop_renderer
    // 旧版 AMD OpenGL 驱动（atio6axx.dll）在部分 RX 580 系统上曾于 WGL 内部
    // 崩溃。因此默认使用 wgpu（Windows 为 D3D12/Vulkan，Linux 为 Vulkan/GL，
    // macOS 为 Metal），仅将 OpenGL 保留为显式回退开关。
    let renderer = match std::env::var("AURORA_RENDERER") { // 绑定变量 renderer
        Ok(value) if matches!(value.to_ascii_lowercase().as_str(), "glow" | "opengl") => { // 返回成功结果
            log::warn!("使用 OpenGL 兼容渲染器（AURORA_RENDERER={value}）"); // 字段/参数 log
            eframe::Renderer::Glow // 字段/参数 eframe
        } // 结束代码块
        _ => eframe::Renderer::Wgpu, // 匹配分支处理
    }; // 结束代码块
    if matches!(renderer, eframe::Renderer::Wgpu) { // 条件判断
        log::info!("GUI 渲染器: wgpu (GPU 优先)"); // 字段/参数 log
    } // 结束代码块
    renderer // 执行语句
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
fn build_wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration { // 定义函数 build_wgpu_options
    use eframe::wgpu; // 引入模块 eframe::wgpu

    let backends = wgpu::Backends::from_env().unwrap_or_else(|| { // 绑定变量 backends
        if cfg!(windows) { // 条件判断
            // 优先使用 DX12，旧显卡/非 DX12 适配器回退到 Vulkan；避免触发 atio6axx OpenGL 崩溃。
            wgpu::Backends::DX12 | wgpu::Backends::VULKAN // 字段/参数 wgpu
        } else if cfg!(target_os = "macos") { // 否则若满足条件
            wgpu::Backends::METAL // 字段/参数 wgpu
        } else { // 否则分支
            // Linux / ARM 单板机 / 电视盒子：优先使用 Vulkan，回退到 GL/GLES。
            wgpu::Backends::VULKAN | wgpu::Backends::GL // 字段/参数 wgpu
        } // 结束代码块
    }); // 结束代码块

    let primary_vendor = aurora_video::gpu_renderer::primary_hardware_vendor(aurora_video::gpus()); // 绑定变量 primary_vendor
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::default(); // 声明可变变量 setup
    setup.instance_descriptor.backends = backends; // 赋值 setup.instance_descri...
    setup.power_preference = wgpu::PowerPreference::HighPerformance; // 赋值 setup.power_preference
    setup.native_adapter_selector = Some(std::sync::Arc::new(move |adapters, surface| { // 赋值 setup.native_adapter_...
        let candidates: Vec<&wgpu::Adapter> = adapters // 绑定变量 candidates
            .iter() // 调用方法 iter
            .filter(|adapter| surface.is_none_or(|surf| adapter.is_surface_supported(surf))) // 按条件过滤
            .collect(); // 收集为集合
        let pool = if candidates.is_empty() { // 绑定变量 pool
            adapters.iter().collect() // 执行语句
        } else { // 否则分支
            candidates // 执行语句
        }; // 结束代码块
        let best = pool // 绑定变量 best
            .into_iter() // 调用方法 into_iter
            .max_by_key(|adapter| { // 调用方法 max_by_key
                aurora_video::gpu_renderer::score_adapter(&adapter.get_info(), primary_vendor) // 字段/参数 aurora_video
            }) // 结束代码块
            .cloned() // 调用方法 cloned
            .ok_or_else(|| "no compatible wgpu adapter found".to_string())?; // 错误处理与转换
        let info = best.get_info(); // 绑定变量 info
        log::info!( // 字段/参数 log
            "wgpu GPU selected: {} (vendor=0x{:04X}, type={:?}, backend={:?})", // 执行语句
            info.name, // 执行语句
            info.vendor, // 执行语句
            info.device_type, // 执行语句
            info.backend, // 执行语句
        ); // 执行语句
        Ok(best) // 返回成功结果
    })); // 执行语句

    setup.device_descriptor = std::sync::Arc::new(|adapter| { // 赋值 setup.device_descriptor
        let base_limits = if adapter.get_info().backend == wgpu::Backend::Gl { // 绑定变量 base_limits
            wgpu::Limits::downlevel_webgl2_defaults() // 字段/参数 wgpu
        } else { // 否则分支
            wgpu::Limits::default() // 字段/参数 wgpu
        }; // 结束代码块
        let max_texture_dimension_2d = adapter.limits().max_texture_dimension_2d.min(8192); // 绑定变量 max_texture_dimension_2d
        wgpu::DeviceDescriptor { // 字段/参数 wgpu
            label: Some("aurora wgpu device"), // 字段/参数 label
            required_features: wgpu::Features::default(), // 字段/参数 required_features
            required_limits: wgpu::Limits { // 字段/参数 required_limits
                max_texture_dimension_2d, // 传入或列举 max_texture_dimension_2d
                ..base_limits // 链式调用
            }, // 结束代码块
            // 优先控制集显共享显存占用，避免多任务/采集并存时触发 0x8007000E。
            memory_hints: wgpu::MemoryHints::MemoryUsage, // 字段/参数 memory_hints
        } // 结束代码块
    }); // 结束代码块

    let present_mode = match std::env::var("AURORA_VSYNC").ok().as_deref().map(str::trim) { // 绑定变量 present_mode
        Some("0") | Some("off") | Some("false") => wgpu::PresentMode::AutoNoVsync, // 构造有值选项
        _ => wgpu::PresentMode::AutoVsync, // 匹配分支处理
    }; // 结束代码块
    eframe::egui_wgpu::WgpuConfiguration { // 字段/参数 eframe
        present_mode, // 传入或列举 present_mode
        desired_maximum_frame_latency: Some(1), // 字段/参数 desired_maximum_frame_latency
        wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(setup), // 字段/参数 wgpu_setup
        on_surface_error: std::sync::Arc::new(|err| match err { // 字段/参数 on_surface_error
            wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated => { // 匹配分支处理
                log::warn!("wgpu surface error ({err:?}); recreating surface"); // 字段/参数 log
                eframe::egui_wgpu::SurfaceErrorAction::RecreateSurface // 字段/参数 eframe
            } // 结束代码块
            other => { // 匹配分支处理
                log::warn!("wgpu surface error ({other:?}); skipping frame"); // 字段/参数 log
                eframe::egui_wgpu::SurfaceErrorAction::SkipFrame // 字段/参数 eframe
            } // 结束代码块
        }), // 执行语句
    } // 结束代码块
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
fn report_gui_failure(message: &str) { // 定义函数 report_gui_failure
    let log = aurora_client_core::config::client_config::resolve_log_path() // 绑定变量 log
        .map(|path| path.display().to_string()) // 映射转换值
        .unwrap_or_else(|| "<未配置>".into()); // 调用方法 unwrap_or_else
    let crash = aurora_client_core::config::client_config::crash_log_path() // 绑定变量 crash
        .map(|path| path.display().to_string()) // 映射转换值
        .unwrap_or_else(|| "<未配置>".into()); // 调用方法 unwrap_or_else
    let details = format!( // 绑定变量 details
        "{message}\n\n\
         日志：{log}\n\
         崩溃记录：{crash}\n\n\
         若提示图形初始化失败，可尝试兼容渲染：\n\
         set AURORA_RENDERER=glow\n\
         然后重新启动 Aurora Desk。" // 执行语句
    ); // 执行语句
    log::error!("{details}"); // 字段/参数 log
    eprintln!("aurora-client error: {message}"); // 输出控制台信息
    show_error_dialog("Aurora Desk", &details); // 调用 show_error_dialog
} // 结束代码块

#[cfg(windows)] // 条件编译属性
fn show_error_dialog(title: &str, message: &str) { // 定义函数 show_error_dialog
    use std::ptr; // 引入模块 std::ptr
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK}; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...

    let title: Vec<u16> = format!("{title}\0").encode_utf16().collect(); // 绑定变量 title
    let message: Vec<u16> = format!("{message}\0").encode_utf16().collect(); // 绑定变量 message
    unsafe { // 不安全代码块
        MessageBoxW( // 调用 MessageBoxW
            ptr::null_mut(), // 字段/参数 ptr
            message.as_ptr(), // 执行语句
            title.as_ptr(), // 执行语句
            MB_OK | MB_ICONERROR, // 执行语句
        ); // 执行语句
    } // 结束代码块
} // 结束代码块

#[cfg(not(windows))] // 条件编译属性
fn show_error_dialog(_title: &str, _message: &str) {} // 定义函数 show_error_dialog
