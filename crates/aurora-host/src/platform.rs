use anyhow::Result;

/// Pointer injection and screen capture must agree on one coordinate space.
/// xcap reports the monitor bounds in physical pixels, and a per-monitor DPI
/// aware process receives physical pixels from the Win32 pointer APIs as well.
///
/// The GUI entry point is made DPI aware by winit, but the headless host (and
/// the `host` sub-command of the client) has no window, so it would otherwise
/// stay DPI unaware and Windows would interpret the injected coordinates as
/// logical pixels. Doing this before enumerating monitors or creating the
/// injector keeps every host entry point on the same physical grid.
#[cfg(windows)]
pub(crate) fn become_dpi_aware() {
    use std::sync::Once;
    use windows_sys::Win32::UI::HiDpi::{
        SetProcessDpiAwareness, SetProcessDpiAwarenessContext,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, PROCESS_PER_MONITOR_DPI_AWARE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SetProcessDPIAware;

    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        // Returns false when awareness was already set (for example by winit).
        // The legacy fallbacks then fail as well, which is harmless.
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 {
            return;
        }
        if SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE) == 0 {
            return;
        }
        SetProcessDPIAware();
    });
}

#[cfg(not(windows))]
pub(crate) fn become_dpi_aware() {}

/// Windows 下判断当前进程是否以提升的管理员令牌运行。管理员权限的输入
/// 注入可以作用于任务管理器等受 UIPI 保护的窗口；普通权限进程需要借助
/// [`crate::elevated`] 里在启动阶段预热的提权子进程。
#[cfg(windows)]
pub(crate) fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut returned = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        );
        CloseHandle(token);
        ok != 0
            && returned as usize >= std::mem::size_of::<TOKEN_ELEVATION>()
            && elevation.TokenIsElevated != 0
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn request_startup_access(screen_capture: bool, input_control: bool) {
    macos_access::request(screen_capture, input_control);
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn request_startup_access(_screen_capture: bool, _input_control: bool) {}

#[cfg(target_os = "macos")]
pub(crate) fn check_host_access(allow_input: bool) -> Result<()> {
    macos_access::check(allow_input)
}

#[cfg(target_os = "linux")]
pub(crate) fn check_host_access(allow_input: bool) -> Result<()> {
    let wayland = std::env::var("XDG_SESSION_TYPE")
        .is_ok_and(|session| session.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty());
    if wayland && allow_input {
        anyhow::bail!("Wayland 会话暂不支持远程键鼠。请登录 X11 会话，或关闭「允许远程键鼠」");
    }
    if !wayland && std::env::var_os("DISPLAY").is_none_or(|value| value.is_empty()) {
        anyhow::bail!("未找到 X11 显示器（DISPLAY）。请在图形桌面会话中启动 Aurora Desk");
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn check_host_access(_allow_input: bool) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "macos")]
mod macos_access {
    use anyhow::Result;
    use core_foundation_sys::base::{kCFAllocatorDefault, CFRelease, CFTypeRef};
    use core_foundation_sys::dictionary::{
        kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks, CFDictionaryCreate,
        CFDictionaryRef,
    };
    use core_foundation_sys::number::kCFBooleanTrue;
    use core_foundation_sys::string::CFStringRef;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        static kAXTrustedCheckOptionPrompt: CFStringRef;
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
    }

    pub(super) fn request(screen_capture: bool, input_control: bool) {
        if screen_capture {
            if unsafe { CGPreflightScreenCaptureAccess() } {
                log::info!("macOS screen recording permission already granted");
            } else {
                let granted = unsafe { CGRequestScreenCaptureAccess() };
                log::info!("requested macOS screen recording permission (granted={granted})");
            }
        }
        if input_control {
            if unsafe { AXIsProcessTrusted() } {
                log::info!("macOS accessibility permission already granted");
            } else {
                // `WithOptions` with the prompt flag is what asks macOS to
                // show the accessibility consent dialog instead of only
                // reporting the current trust state.
                let trusted = unsafe { request_accessibility() };
                log::info!("requested macOS accessibility permission (trusted={trusted})");
            }
        }
    }

    pub(super) fn check(allow_input: bool) -> Result<()> {
        if !unsafe { CGPreflightScreenCaptureAccess() } {
            anyhow::bail!("请在「系统设置 → 隐私与安全性 → 屏幕录制」授权，然后重启 Aurora Desk");
        }
        if allow_input && !unsafe { AXIsProcessTrusted() } {
            anyhow::bail!(
                "请在「系统设置 → 隐私与安全性 → 辅助功能」授权，然后重启 Aurora Desk"
            );
        }
        Ok(())
    }

    unsafe fn request_accessibility() -> bool {
        let key: CFTypeRef = kAXTrustedCheckOptionPrompt as CFTypeRef;
        let value: CFTypeRef = kCFBooleanTrue as CFTypeRef;
        let options = CFDictionaryCreate(
            kCFAllocatorDefault,
            &key,
            &value,
            1,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        if options.is_null() {
            return false;
        }
        let trusted = AXIsProcessTrustedWithOptions(options);
        CFRelease(options as CFTypeRef);
        trusted
    }
}
