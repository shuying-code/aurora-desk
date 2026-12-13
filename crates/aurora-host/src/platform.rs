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

/// Reports whether the current interactive session is on the Windows secure
/// desktop used by Win+L. The normal host process cannot capture this desktop
/// or inject input into it; callers use this flag to explain the limitation
/// instead of streaming a black frame.
#[cfg(windows)]
pub(crate) fn session_is_locked() -> Option<bool> {
    use std::mem::size_of;
    use windows_sys::Win32::System::RemoteDesktop::{
        WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW,
        WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNKNOWN,
        WTS_SESSIONSTATE_UNLOCK,
    };

    unsafe {
        let mut buffer: *mut u16 = std::ptr::null_mut();
        let mut bytes = 0u32;
        if WTSQuerySessionInformationW(
            std::ptr::null_mut(),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut bytes,
        ) == 0
        {
            return None;
        }
        if buffer.is_null() || bytes < size_of::<WTSINFOEXW>() as u32 {
            if !buffer.is_null() {
                WTSFreeMemory(buffer.cast());
            }
            return None;
        }
        let info = &*(buffer.cast::<WTSINFOEXW>());
        let flags = if info.Level == 1 {
            info.Data.WTSInfoExLevel1.SessionFlags as u32
        } else {
            WTS_SESSIONSTATE_UNKNOWN
        };
        WTSFreeMemory(buffer.cast());
        match flags {
            WTS_SESSIONSTATE_LOCK => Some(true),
            WTS_SESSIONSTATE_UNLOCK => Some(false),
            _ => None,
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn session_is_locked() -> Option<bool> {
    None
}

/// Reports whether either the WTS lock flag or the current input desktop says
/// the session is on `Winlogon`. The desktop probe also catches UAC consent
/// prompts, which do not always set the WTS lock flag.
#[cfg(windows)]
pub(crate) fn secure_desktop_active() -> Option<bool> {
    let locked = session_is_locked();
    let winlogon = input_desktop_is_winlogon();
    match (locked, winlogon) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        // A visible Default desktop is enough to prove the secure desktop is
        // gone even when the WTS state query failed.
        (None, Some(false)) => Some(false),
        // An inaccessible input desktop while WTS says "unlocked" is most
        // likely UAC/Winlogon. ACCESS_DENIED is mapped to `Some(true)` above;
        // any other failure is unknown, so keep the previous state instead of
        // failing open.
        (Some(false), None) | (None, None) => None,
    }
}

#[cfg(not(windows))]
pub(crate) fn secure_desktop_active() -> Option<bool> {
    None
}

#[cfg(windows)]
fn input_desktop_is_winlogon() -> Option<bool> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_READOBJECTS, UOI_NAME,
    };

    unsafe {
        // DESKTOP_SWITCHDESKTOP is denied for standard users on the Winlogon
        // desktop. Read-only access is enough to identify it and keeps UAC
        // detection working without elevation.
        let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desktop.is_null() {
            if GetLastError() == ERROR_ACCESS_DENIED {
                return Some(true);
            }
            return None;
        }
        let mut needed = 0u32;
        GetUserObjectInformationW(desktop, UOI_NAME, std::ptr::null_mut(), 0, &mut needed);
        if needed < 2 {
            CloseDesktop(desktop);
            return None;
        }
        let mut buffer = vec![0u16; (needed as usize).div_ceil(2)];
        let ok = GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        );
        CloseDesktop(desktop);
        if ok == 0 {
            return None;
        }
        let length = buffer
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..length]).eq_ignore_ascii_case("Winlogon"))
    }
}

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
            anyhow::bail!("请在「系统设置 → 隐私与安全性 → 辅助功能」授权，然后重启 Aurora Desk");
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
