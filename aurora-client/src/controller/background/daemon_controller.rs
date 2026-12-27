//! 后台驻留与本地 Web 控制面调度控制器（对应 Java 工程中的 `com.aurora.client.controller.background` 包）。
//!
//! 桌面客户端后台运行时：在原生窗口隐藏时保持进程存活，提供仅限本机回环的
//! 浏览器 UI，并管理全局显隐热键。刻意不依赖 `crate::app`，以便生命周期逻辑
//! 能独立于 egui UI 代码进行单元测试与评审。


use std::{
    collections::VecDeque,
    process::Command,
    sync::{Arc, Mutex},
};

use bytes::Bytes;
use serde::{Deserialize, Serialize};

pub const DEFAULT_WEB_UI_PORT: u16 = 17865;
pub const DEFAULT_GLOBAL_HOTKEY: &str = "Ctrl+Alt+Shift+A";

/// 控制后台生命周期的持久化设置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundConfig {
    /// 为 `true` 时关闭原生窗口会将其隐藏；为 `false` 时关闭窗口会弹出
    /// 显式确认而非直接终止进程。无论哪种情况，仅显式“退出”操作会结束进程。
    pub run_in_background: bool,
    /// 在本机回环地址上提供浏览器 UI 服务。
    pub web_ui_enabled: bool,
    /// 本机回环浏览器 UI 的 TCP 端口。`0` 表示由操作系统分配空闲端口。
    pub web_ui_port: u16,
    /// 用于切换原生窗口显隐的全局热键，例如 `Ctrl+Alt+Shift+A`。
    pub global_hotkey: String,
}

impl Default for BackgroundConfig {
    fn default() -> Self {
        Self {
            // 远程桌面被控端在窗口隐藏后仍应继续提供服务。显式“彻底退出”仍是
            // 唯一会终止后台进程的操作。
            run_in_background: true,
            web_ui_enabled: true,
            web_ui_port: DEFAULT_WEB_UI_PORT,
            global_hotkey: DEFAULT_GLOBAL_HOTKEY.into(),
        }
    }
}

impl BackgroundConfig {
    pub fn from_settings(settings: &crate::repository::settings_repository::Settings) -> Self {
        Self {
            run_in_background: settings.run_in_background,
            web_ui_enabled: settings.web_ui_enabled,
            web_ui_port: settings.web_ui_port,
            global_hotkey: settings.global_hotkey.clone(),
        }
        .normalized()
    }

    pub fn normalized(mut self) -> Self {
        if self.web_ui_port != 0 {
            self.web_ui_port = self.web_ui_port.clamp(1024, 65535);
        }
        self.global_hotkey = self.global_hotkey.trim().to_string();
        if self.global_hotkey.is_empty() {
            self.global_hotkey = DEFAULT_GLOBAL_HOTKEY.into();
        }
        self
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ShareSnapshot {
    pub running: bool,
    pub code: String,
    pub password: String,
    pub message: String,
    pub status: String,
    pub peer: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MonitorSnapshot {
    pub id: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ControllerSnapshot {
    pub status: String,
    pub live: bool,
    pub session_id: Option<u64>,
    pub host: String,
    pub os: String,
    pub relay_family: Option<String>,
    pub relay_remote: Option<String>,
    pub relay_rtt_ms: Option<u64>,
    pub relay_alt_family: Option<String>,
    pub relay_alt_rtt_ms: Option<u64>,
    pub fps: f32,
    pub bandwidth_kbps: f32,
    pub jpeg_bytes: usize,
    pub latency_ms: Option<u32>,
    pub monitors: Vec<MonitorSnapshot>,
    pub selected_monitor: u32,
    pub frame_seq: u64,
    pub frame_width: u32,
    pub frame_height: u32,
    pub p2p_active: bool,
    pub fallback_reason: Option<String>,
    pub error: Option<String>,
    pub relay_status: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct NoticeSnapshot {
    pub id: u64,
    pub age_ms: u64,
    pub level: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct UiRuntimeSnapshot {
    pub web_ui_url: Option<String>,
    pub web_ui_error: Option<String>,
    pub web_ui_enabled: bool,
    pub web_ui_port: u16,
    pub global_hotkey: String,
    pub hotkey_active: bool,
    pub hotkey_error: Option<String>,
    pub run_in_background: bool,
    pub window_visible: bool,
}

/// 浏览器 UI 单次刷新所需的全部数据。由原生应用填充，Web 层仅负责序列化。
#[derive(Debug, Clone, Default, Serialize)]
pub struct UiSnapshot {
    pub version: String,
    pub protocol: u16,
    pub settings: serde_json::Value,
    pub share: ShareSnapshot,
    pub controller: ControllerSnapshot,
    pub notices: Vec<NoticeSnapshot>,
    pub ui: UiRuntimeSnapshot,
}

#[derive(Debug, Clone)]
pub struct FramePacket {
    pub session_id: u64,
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub image: FrameImage,
}

#[derive(Debug, Clone)]
pub enum FrameImage {
    Jpeg(Bytes),
    Rgba(std::sync::Arc<Vec<u8>>),
}

/// 从浏览器 UI / 全局热键回传至原生应用的命令。保持该列表显式定义，
/// 避免将任意应用内部状态暴露给 HTTP 层。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiCommand {
    ShowWindow,
    HideWindow,
    ToggleWindow,
    Quit,
    SaveSettings {
        settings: serde_json::Value,
    },
    ShareStart,
    ShareStop,
    ShareRegenerate,
    Connect {
        code: String,
        password: String,
    },
    Disconnect,
    SelectMonitor {
        id: u32,
    },
    RequestKeyframe,
    PointerMove {
        x: f64,
        y: f64,
    },
    MouseButton {
        button: String,
        action: String,
        x: Option<f64>,
        y: Option<f64>,
    },
    Wheel {
        horizontal: i32,
        vertical: i32,
    },
    Key {
        action: String,
        code: String,
    },
    TextInput {
        text: String,
    },
}

#[derive(Debug, Clone)]
pub struct BackgroundStatus {
    pub web_ui_url: Option<String>,
    pub web_ui_error: Option<String>,
    pub global_hotkey: String,
    pub hotkey_active: bool,
    pub hotkey_error: Option<String>,
}

struct RuntimeInner {
    shared: Arc<crate::controller::background::web_controller::SharedState>,
    config: BackgroundConfig,
    server: Option<crate::controller::background::web_controller::WebServer>,
    hotkey: Option<crate::controller::background::hotkey::GlobalHotkey>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    web_error: Option<String>,
}

/// 持有本地浏览器 UI 服务器与全局热键线程。
///
/// 销毁该运行时会同时停止两者。egui 应用在启动时创建一个实例，并在每帧
/// 将 `take_commands()` 的结果转发至事件循环。
pub struct BackgroundRuntime {
    inner: Mutex<RuntimeInner>,
}

impl BackgroundRuntime {
    pub fn start(config: BackgroundConfig, repaint: impl Fn() + Send + Sync + 'static) -> Self {
        let repaint = Arc::new(repaint);
        let shared = Arc::new(crate::controller::background::web_controller::SharedState::new(repaint.clone()));
        let mut inner = RuntimeInner {
            shared,
            config: BackgroundConfig::default(),
            server: None,
            hotkey: None,
            repaint,
            web_error: None,
        };
        Self::apply_inner(&mut inner, config);
        Self {
            inner: Mutex::new(inner),
        }
    }

    pub fn apply(&self, config: BackgroundConfig) {
        let mut inner = self.inner.lock().expect("background runtime poisoned");
        Self::apply_inner(&mut inner, config);
    }

    fn apply_inner(inner: &mut RuntimeInner, config: BackgroundConfig) {
        let config = config.normalized();
        let web_changed = inner.server.is_none()
            || inner.config.web_ui_enabled != config.web_ui_enabled
            || inner.config.web_ui_port != config.web_ui_port;
        let hotkey_changed =
            inner.hotkey.is_none() || inner.config.global_hotkey != config.global_hotkey;

        if web_changed {
            inner.server = None;
            inner.web_error = None;
            if config.web_ui_enabled {
                match crate::controller::background::web_controller::WebServer::start(config.web_ui_port, inner.shared.clone()) {
                    Ok(server) => inner.server = Some(server),
                    Err(error) => inner.web_error = Some(error),
                }
            }
        }

        if hotkey_changed {
            inner.hotkey = None;
            let repaint = inner.repaint.clone();
            let shared = inner.shared.clone();
            inner.hotkey = Some(crate::controller::background::hotkey::GlobalHotkey::start(
                &config.global_hotkey,
                move || {
                    shared.push_command(UiCommand::ToggleWindow);
                    repaint();
                },
            ));
        }

        inner.config = config;
    }

    pub fn status(&self) -> BackgroundStatus {
        let inner = self.inner.lock().expect("background runtime poisoned");
        let (hotkey_active, hotkey_error) = inner
            .hotkey
            .as_ref()
            .map(|hotkey| (hotkey.is_active(), hotkey.error()))
            .unwrap_or((false, Some("全局快捷键未启动".into())));
        BackgroundStatus {
            web_ui_url: inner.server.as_ref().map(crate::controller::background::web_controller::WebServer::url),
            web_ui_error: inner.web_error.clone(),
            global_hotkey: inner.config.global_hotkey.clone(),
            hotkey_active,
            hotkey_error,
        }
    }

    pub fn publish(&self, mut snapshot: UiSnapshot, window_visible: bool) {
        let inner = self.inner.lock().expect("background runtime poisoned");
        let (hotkey_active, hotkey_error) = inner
            .hotkey
            .as_ref()
            .map(|hotkey| (hotkey.is_active(), hotkey.error()))
            .unwrap_or((false, Some("全局快捷键未启动".into())));
        snapshot.ui = UiRuntimeSnapshot {
            web_ui_url: inner.server.as_ref().map(crate::controller::background::web_controller::WebServer::url),
            web_ui_error: inner.web_error.clone(),
            web_ui_enabled: inner.config.web_ui_enabled,
            web_ui_port: inner.config.web_ui_port,
            global_hotkey: inner.config.global_hotkey.clone(),
            hotkey_active,
            hotkey_error,
            run_in_background: inner.config.run_in_background,
            window_visible,
        };
        inner.shared.publish_snapshot(snapshot);
    }

    pub fn publish_frame(&self, frame: FramePacket) {
        self.inner
            .lock()
            .expect("background runtime poisoned")
            .shared
            .publish_frame(frame);
    }

    pub fn has_active_web_viewer(&self) -> bool {
        self.inner
            .lock()
            .expect("background runtime poisoned")
            .shared
            .has_active_viewer()
    }

    pub fn clear_frame(&self) {
        self.inner
            .lock()
            .expect("background runtime poisoned")
            .shared
            .clear_frame();
    }

    pub fn take_commands(&self) -> VecDeque<UiCommand> {
        self.inner
            .lock()
            .expect("background runtime poisoned")
            .shared
            .take_commands()
    }
}

/// 在系统默认浏览器中打开 URL。供“打开浏览器 UI”按钮使用。
pub fn open_url(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn().map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(url).spawn().map(|_| ())
    }
}

pub fn is_native_window_minimized(hwnd: Option<isize>) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::IsIconic;
        let Some(hwnd) = hwnd else {
            return false;
        };
        unsafe { IsIconic(hwnd as HWND) != 0 }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        false
    }
}

pub fn is_native_window_visible(hwnd: Option<isize>) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
        let Some(hwnd) = hwnd else {
            return false;
        };
        unsafe { IsWindowVisible(hwnd as HWND) != 0 }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        false
    }
}

/// 将最小化窗口从任务栏和 Alt-Tab 中隐藏，同时保留 egui 的最小化重绘循环。
/// 使用 `SW_HIDE` 隐藏会中断重绘投递，从而导致浏览器命令也无法送达应用。
pub fn set_native_taskbar_visibility(hwnd: Option<isize>, visible: bool) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW,
            WS_EX_TOOLWINDOW,
        };
        let Some(hwnd) = hwnd else {
            return;
        };
        unsafe {
            let hwnd = hwnd as HWND;
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let style = if visible {
                (style & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW
            } else {
                (style & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW
            };
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style as isize);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, visible);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_default_keeps_process_alive_and_web_enabled() {
        let config = BackgroundConfig::default();
        assert!(config.run_in_background);
        assert!(config.web_ui_enabled);
        assert_eq!(config.web_ui_port, DEFAULT_WEB_UI_PORT);
        assert_eq!(config.global_hotkey, DEFAULT_GLOBAL_HOTKEY);
    }

    #[test]
    fn background_config_is_normalized() {
        let config = BackgroundConfig {
            web_ui_port: 80,
            global_hotkey: "  ".into(),
            ..BackgroundConfig::default()
        }
        .normalized();
        assert_eq!(config.web_ui_port, 1024);
        assert_eq!(config.global_hotkey, DEFAULT_GLOBAL_HOTKEY);
    }

    #[test]
    fn ui_commands_round_trip_through_json() {
        let command = UiCommand::PointerMove { x: 0.25, y: 0.75 };
        let json = serde_json::to_string(&command).unwrap();
        assert!(json.contains("\"type\":\"pointer_move\""));
        let back: UiCommand = serde_json::from_str(&json).unwrap();
        assert!(matches!(
            back,
            UiCommand::PointerMove { x, y } if (x - 0.25).abs() < f64::EPSILON && (y - 0.75).abs() < f64::EPSILON
        ));
    }
}
