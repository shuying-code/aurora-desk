//! 操作系统平台能力与环境适配（对应 Java 工程中的 `infrastructure.system` 层）。

use anyhow::Result; // 引入模块 anyhow::Result

/// 指针注入与屏幕采集必须使用统一的坐标空间。
/// xcap 以物理像素返回显示器边界，启用每显示器 DPI 感知的进程在 Win32 指针 API 中也使用物理像素。
///
/// GUI 入口由 winit 自动开启 DPI 感知，但无界面被控端（以及客户端的 `host` 子命令）没有窗口，
/// 否则会停留在非 DPI 感知状态，导致 Windows 将注入坐标解释为逻辑像素。
/// 在枚举显示器或创建注入器之前调用本函数，可使所有被控端入口保持在同一物理像素网格上。
#[cfg(windows)] // 条件编译属性
pub(crate) fn become_dpi_aware() { // 定义公开函数 become_dpi_aware
    use std::sync::Once; // 引入模块 std::sync::Once
    use windows_sys::Win32::UI::HiDpi::{ // 引入模块 windows_sys::Win32::UI::HiDpi::
        SetProcessDpiAwareness, SetProcessDpiAwarenessContext, // 构造或分支 SetProcessDpiAwareness
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, PROCESS_PER_MONITOR_DPI_AWARE, // 构造或分支 DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
    }; // 结束代码块
    use windows_sys::Win32::UI::WindowsAndMessaging::SetProcessDPIAware; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...

    static ONCE: Once = Once::new(); // 定义静态变量 ONCE
    ONCE.call_once(|| unsafe { // 执行语句
        // 若进程已设置过 DPI 感知（例如由 winit 设置），此处返回 false。
        // 随后的旧版回退调用同样会失败，这是无害的。
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 { // 条件判断
            return; // 返回结果
        } // 结束代码块
        if SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE) == 0 { // 条件判断
            return; // 返回结果
        } // 结束代码块
        SetProcessDPIAware(); // 调用 SetProcessDPIAware
    }); // 结束代码块
} // 结束代码块

#[cfg(not(windows))] // 条件编译属性
pub(crate) fn become_dpi_aware() {} // 定义公开函数 become_dpi_aware

/// 返回当前交互会话是否处于 Win+L 使用的 Windows 安全桌面。
/// 普通被控端进程无法采集该桌面或向其注入输入；调用方据此说明限制，而非推送黑屏帧。
#[cfg(windows)] // 条件编译属性
pub(crate) fn session_is_locked() -> Option<bool> { // 定义公开函数 session_is_locked
    use std::mem::size_of; // 引入模块 std::mem::size_of
    use windows_sys::Win32::System::RemoteDesktop::{ // 引入模块 windows_sys::Win32::System::RemoteDes...
        WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW, // 构造或分支 WTSFreeMemory
        WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNKNOWN, // 构造或分支 WTS_CURRENT_SESSION
        WTS_SESSIONSTATE_UNLOCK, // 构造或分支 WTS_SESSIONSTATE_UNLOCK
    }; // 结束代码块

    unsafe { // 不安全代码块
        let mut buffer: *mut u16 = std::ptr::null_mut(); // 声明可变变量 buffer
        let mut bytes = 0u32; // 声明可变变量 bytes
        if WTSQuerySessionInformationW( // 条件判断
            std::ptr::null_mut(), // 字段/参数 std
            WTS_CURRENT_SESSION, // 构造或分支 WTS_CURRENT_SESSION
            WTSSessionInfoEx, // 构造或分支 WTSSessionInfoEx
            &mut buffer, // 执行语句
            &mut bytes, // 执行语句
        ) == 0 // 执行语句
        { // 开始代码块
            return None; // 返回结果
        } // 结束代码块
        if buffer.is_null() || bytes < size_of::<WTSINFOEXW>() as u32 { // 条件判断
            if !buffer.is_null() { // 条件判断
                WTSFreeMemory(buffer.cast()); // 调用 WTSFreeMemory
            } // 结束代码块
            return None; // 返回结果
        } // 结束代码块
        let info = &*(buffer.cast::<WTSINFOEXW>()); // 绑定变量 info
        let flags = if info.Level == 1 { // 绑定变量 flags
            info.Data.WTSInfoExLevel1.SessionFlags as u32 // 执行语句
        } else { // 否则分支
            WTS_SESSIONSTATE_UNKNOWN // 执行语句
        }; // 结束代码块
        WTSFreeMemory(buffer.cast()); // 调用 WTSFreeMemory
        match flags { // 模式匹配分支
            WTS_SESSIONSTATE_LOCK => Some(true), // 匹配分支处理
            WTS_SESSIONSTATE_UNLOCK => Some(false), // 匹配分支处理
            _ => None, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(not(windows))] // 条件编译属性
pub(crate) fn session_is_locked() -> Option<bool> { // 定义公开函数 session_is_locked
    None // 空选项值
} // 结束代码块

/// 根据 WTS 锁屏标志或当前输入桌面判断是否处于 `Winlogon`。
/// 桌面探测还能捕获未必会设置 WTS 锁屏标志的 UAC 确认弹窗。
#[cfg(windows)] // 条件编译属性
pub(crate) fn secure_desktop_active() -> Option<bool> { // 定义公开函数 secure_desktop_active
    let locked = session_is_locked(); // 绑定变量 locked
    let winlogon = input_desktop_is_winlogon(); // 绑定变量 winlogon
    match (locked, winlogon) { // 模式匹配分支
        (Some(true), _) | (_, Some(true)) => Some(true), // 匹配分支处理
        (Some(false), Some(false)) => Some(false), // 匹配分支处理
        // 即使 WTS 状态查询失败，只要 Default 桌面可见就足以证明安全桌面已退出。
        (None, Some(false)) => Some(false), // 匹配分支处理
        // 当 WTS 报告“未锁定”但输入桌面不可访问时，很可能是 UAC/Winlogon。
        // ACCESS_DENIED 已在上面映射为 `Some(true)`；其他失败视为未知，保留先前状态而非误放行。
        (Some(false), None) | (None, None) => None, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

#[cfg(not(windows))] // 条件编译属性
pub(crate) fn secure_desktop_active() -> Option<bool> { // 定义公开函数 secure_desktop_active
    None // 空选项值
} // 结束代码块

#[cfg(windows)] // 条件编译属性
fn input_desktop_is_winlogon() -> Option<bool> { // 定义函数 input_desktop_is_winlogon
    use windows_sys::Win32::Foundation::GetLastError; // 引入模块 windows_sys::Win32::Foundation::GetLa...
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED; // 引入模块 windows_sys::Win32::Foundation::ERROR...
    use windows_sys::Win32::System::StationsAndDesktops::{ // 引入模块 windows_sys::Win32::System::StationsA...
        CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_READOBJECTS, UOI_NAME, // 构造或分支 CloseDesktop
    }; // 结束代码块

    unsafe { // 不安全代码块
        // 普通用户在 Winlogon 桌面上会被拒绝 DESKTOP_SWITCHDESKTOP 权限。
        // 只读访问权限已足够识别桌面名称，从而在无需提权的情况下完成 UAC 检测。
        let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS); // 绑定变量 desktop
        if desktop.is_null() { // 条件判断
            if GetLastError() == ERROR_ACCESS_DENIED { // 条件判断
                return Some(true); // 返回结果
            } // 结束代码块
            return None; // 返回结果
        } // 结束代码块
        let mut needed = 0u32; // 声明可变变量 needed
        GetUserObjectInformationW(desktop, UOI_NAME, std::ptr::null_mut(), 0, &mut needed); // 调用 GetUserObjectInformationW
        if needed < 2 { // 条件判断
            CloseDesktop(desktop); // 调用 CloseDesktop
            return None; // 返回结果
        } // 结束代码块
        let mut buffer = vec![0u16; (needed as usize).div_ceil(2)]; // 声明可变变量 buffer
        let ok = GetUserObjectInformationW( // 绑定变量 ok
            desktop, // 传入或列举 desktop
            UOI_NAME, // 构造或分支 UOI_NAME
            buffer.as_mut_ptr().cast(), // 执行语句
            needed, // 传入或列举 needed
            &mut needed, // 执行语句
        ); // 执行语句
        CloseDesktop(desktop); // 调用 CloseDesktop
        if ok == 0 { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        let length = buffer // 绑定变量 length
            .iter() // 调用方法 iter
            .position(|value| *value == 0) // 调用方法 position
            .unwrap_or(buffer.len()); // 调用方法 unwrap_or
        Some(String::from_utf16_lossy(&buffer[..length]).eq_ignore_ascii_case("Winlogon")) // 构造有值选项
    } // 结束代码块
} // 结束代码块

/// Windows 下判断当前进程是否以提升的管理员令牌运行。管理员权限的输入
/// 注入可以作用于任务管理器等受 UIPI 保护的窗口；普通权限进程需要借助
/// [`crate::elevated`] 里在启动阶段预热的提权子进程。
#[cfg(windows)] // 条件编译属性
pub(crate) fn is_elevated() -> bool { // 定义公开函数 is_elevated
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE}; // 引入模块 windows_sys::Win32::Foundation::
    use windows_sys::Win32::Security::{ // 引入模块 windows_sys::Win32::Security::
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY, // 构造或分支 GetTokenInformation
    }; // 结束代码块
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken}; // 引入模块 windows_sys::Win32::System::Threading::

    unsafe { // 不安全代码块
        let mut token: HANDLE = std::ptr::null_mut(); // 声明可变变量 token
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { // 条件判断
            return false; // 返回结果
        } // 结束代码块
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 }; // 声明可变变量 elevation
        let mut returned = 0u32; // 声明可变变量 returned
        let ok = GetTokenInformation( // 绑定变量 ok
            token, // 传入或列举 token
            TokenElevation, // 构造或分支 TokenElevation
            &mut elevation as *mut _ as *mut _, // 执行语句
            std::mem::size_of::<TOKEN_ELEVATION>() as u32, // 字段/参数 std
            &mut returned, // 执行语句
        ); // 执行语句
        CloseHandle(token); // 调用 CloseHandle
        ok != 0 // 执行语句
            && returned as usize >= std::mem::size_of::<TOKEN_ELEVATION>() // 执行语句
            && elevation.TokenIsElevated != 0 // 执行语句
    } // 结束代码块
} // 结束代码块

#[cfg(target_os = "macos")] // 条件编译属性
pub(crate) fn request_startup_access(screen_capture: bool, input_control: bool) { // 定义公开函数 request_startup_access
    macos_access::request(screen_capture, input_control); // 字段/参数 macos_access
} // 结束代码块

#[cfg(not(target_os = "macos"))] // 条件编译属性
pub(crate) fn request_startup_access(_screen_capture: bool, _input_control: bool) {} // 定义公开函数 request_startup_access

#[cfg(target_os = "macos")] // 条件编译属性
pub(crate) fn check_host_access(allow_input: bool) -> Result<()> { // 定义公开函数 check_host_access
    macos_access::check(allow_input) // 字段/参数 macos_access
} // 结束代码块

#[cfg(target_os = "linux")] // 条件编译属性
pub(crate) fn check_host_access(allow_input: bool) -> Result<()> { // 定义公开函数 check_host_access
    let wayland = std::env::var("XDG_SESSION_TYPE") // 绑定变量 wayland
        .is_ok_and(|session| session.eq_ignore_ascii_case("wayland")) // 调用方法 is_ok_and
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()); // 执行语句
    if wayland && allow_input { // 条件判断
        anyhow::bail!("Wayland 会话暂不支持远程键鼠。请登录 X11 会话，或关闭「允许远程键鼠」"); // 立即返回错误
    } // 结束代码块
    if !wayland && std::env::var_os("DISPLAY").is_none_or(|value| value.is_empty()) { // 条件判断
        anyhow::bail!("未找到 X11 显示器（DISPLAY）。请在图形桌面会话中启动 Aurora Desk"); // 立即返回错误
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

#[cfg(not(any(target_os = "linux", target_os = "macos")))] // 条件编译属性
pub(crate) fn check_host_access(_allow_input: bool) -> Result<()> { // 定义公开函数 check_host_access
    Ok(()) // 返回成功结果
} // 结束代码块

#[cfg(target_os = "macos")] // 条件编译属性
mod macos_access { // 声明子模块 macos_access
    use anyhow::Result; // 引入模块 anyhow::Result
    use core_foundation_sys::base::{kCFAllocatorDefault, CFRelease, CFTypeRef}; // 引入模块 core_foundation_sys::base::
    use core_foundation_sys::dictionary::{ // 引入模块 core_foundation_sys::dictionary::
        kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks, CFDictionaryCreate, // 执行语句
        CFDictionaryRef, // 构造或分支 CFDictionaryRef
    }; // 结束代码块
    use core_foundation_sys::number::kCFBooleanTrue; // 引入模块 core_foundation_sys::number::kCFBoole...
    use core_foundation_sys::string::CFStringRef; // 引入模块 core_foundation_sys::string::CFStringRef

    #[link(name = "CoreGraphics", kind = "framework")] // 编译属性配置
    extern "C" { // 执行语句
        fn CGPreflightScreenCaptureAccess() -> bool; // 定义函数 CGPreflightScreenCaptureAccess
        fn CGRequestScreenCaptureAccess() -> bool; // 定义函数 CGRequestScreenCaptureAccess
    } // 结束代码块

    #[link(name = "ApplicationServices", kind = "framework")] // 编译属性配置
    extern "C" { // 执行语句
        static kAXTrustedCheckOptionPrompt: CFStringRef; // 定义静态变量 kAXTrustedCheckOptionPrompt
        fn AXIsProcessTrusted() -> bool; // 定义函数 AXIsProcessTrusted
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool; // 定义函数 AXIsProcessTrustedWithOptions
    } // 结束代码块

    pub(super) fn request(screen_capture: bool, input_control: bool) { // 定义公开函数 request
        if screen_capture { // 条件判断
            if unsafe { CGPreflightScreenCaptureAccess() } { // 条件判断
                log::info!("macOS screen recording permission already granted"); // 字段/参数 log
            } else { // 否则分支
                let granted = unsafe { CGRequestScreenCaptureAccess() }; // 绑定变量 granted
                log::info!("requested macOS screen recording permission (granted={granted})"); // 字段/参数 log
            } // 结束代码块
        } // 结束代码块
        if input_control { // 条件判断
            if unsafe { AXIsProcessTrusted() } { // 条件判断
                log::info!("macOS accessibility permission already granted"); // 字段/参数 log
            } else { // 否则分支
                // 带提示标志的 `WithOptions` 才会触发 macOS 弹出辅助功能授权对话框，
                // 而非仅仅返回当前的信任状态。
                let trusted = unsafe { request_accessibility() }; // 绑定变量 trusted
                log::info!("requested macOS accessibility permission (trusted={trusted})"); // 字段/参数 log
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    pub(super) fn check(allow_input: bool) -> Result<()> { // 定义公开函数 check
        if !unsafe { CGPreflightScreenCaptureAccess() } { // 条件判断
            anyhow::bail!("请在「系统设置 → 隐私与安全性 → 屏幕录制」授权，然后重启 Aurora Desk"); // 立即返回错误
        } // 结束代码块
        if allow_input && !unsafe { AXIsProcessTrusted() } { // 条件判断
            anyhow::bail!("请在「系统设置 → 隐私与安全性 → 辅助功能」授权，然后重启 Aurora Desk"); // 立即返回错误
        } // 结束代码块
        Ok(()) // 返回成功结果
    } // 结束代码块

    unsafe fn request_accessibility() -> bool { // 定义函数 request_accessibility
        let key: CFTypeRef = kAXTrustedCheckOptionPrompt as CFTypeRef; // 绑定变量 key
        let value: CFTypeRef = kCFBooleanTrue as CFTypeRef; // 绑定变量 value
        let options = CFDictionaryCreate( // 绑定变量 options
            kCFAllocatorDefault, // 执行语句
            &key, // 执行语句
            &value, // 执行语句
            1, // 执行语句
            &kCFTypeDictionaryKeyCallBacks, // 执行语句
            &kCFTypeDictionaryValueCallBacks, // 执行语句
        ); // 执行语句
        if options.is_null() { // 条件判断
            return false; // 返回结果
        } // 结束代码块
        let trusted = AXIsProcessTrustedWithOptions(options); // 绑定变量 trusted
        CFRelease(options as CFTypeRef); // 调用 CFRelease
        trusted // 执行语句
    } // 结束代码块
} // 结束代码块
