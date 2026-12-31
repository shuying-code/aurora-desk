//! `aurora-ui` 与平台运行时（Viewer / Host / Video / P2P / 后台守护 / 托盘）之间的最小依赖倒置契约。
//!
//! 让 `aurora-ui` 仅依赖 `aurora-proto` + `aurora-client-core` + `eframe`/`egui`，
//! 无需等待 `aurora-viewer` / `aurora-host` / `aurora-video` / `aurora-p2p` 即可并行编译。

use std::sync::{mpsc, Arc};

use aurora_client_core::contract::{
    BackgroundConfig, BackgroundStatus, ControllerCommand, ControllerConfig, ControllerEvent,
    FramePacket, TrayAction, UiCommand, UiSnapshot,
};
use aurora_client_core::config::host_config::{HostConfig, HostStatus};
use eframe::egui;

/// 控制端会话句柄。
pub trait ControllerHandle: Send {
    fn try_recv_event(&mut self) -> Option<ControllerEvent>;
    fn try_command(&self, command: ControllerCommand) -> bool;
    fn set_native_cursor_active(&self, active: bool);
    fn stop(&mut self);
}

/// 被控端会话句柄（Android 端不使用）。
pub trait HostHandle: Send {
    fn code(&self) -> &str;
    fn password(&self) -> &str;
    fn poll_status(&mut self) -> Option<HostStatus>;
    fn stop(&mut self);
}

/// 本地 Web UI 与全局热键后台运行时句柄。
pub trait BackgroundHandle: Send {
    fn apply(&self, config: BackgroundConfig);
    fn publish(&self, snapshot: UiSnapshot, window_visible: bool);
    fn publish_frame(&self, frame: FramePacket);
    fn clear_frame(&self);
    fn has_active_web_viewer(&self) -> bool;
    fn take_commands(&self) -> Vec<UiCommand>;
    fn status(&self) -> BackgroundStatus;
}

/// 系统托盘菜单句柄（平台托盘对象绑定主 UI 线程，不要求 `Send`）。
pub trait TrayHandle {
    fn try_recv(&self) -> Option<TrayAction>;
}

/// 操作系统原生硬件光标句柄。
pub trait NativeCursorHandle: Send {
    fn is_supported(&self) -> bool;
    fn attach(&mut self, hwnd: isize);
    #[allow(clippy::too_many_arguments)]
    fn set_shape(
        &mut self,
        hash: u64,
        rgba: &[u8],
        width: u16,
        height: u16,
        hotspot_x: u16,
        hotspot_y: u16,
        scale_x: f32,
        scale_y: f32,
    ) -> bool;
    fn clear_active(&mut self);
    fn clear_cache(&mut self);
}

/// 平台运行时服务门面，由 `aurora-client`（桌面）与 `aurora-android`（Android）分别实现。
pub trait AuroraBackend: Send + Sync + 'static {
    /// 启动时集中申请系统权限（桌面端按需调用）。
    fn request_startup_permissions(&self, _screen_capture: bool, _input_control: bool, _elevate_input: bool) {}

    /// 注册或取消登录自启动（桌面端按需实现）。
    fn apply_autostart(&self, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    /// 创建系统托盘（Android 返回 `None`）。
    fn create_tray(&self, _repaint: Arc<dyn Fn() + Send + Sync>) -> Option<Box<dyn TrayHandle>> {
        None
    }

    /// 创建原生光标管理器。
    fn create_native_cursor(&self) -> Box<dyn NativeCursorHandle> {
        Box::new(NoopNativeCursor)
    }

    /// 启动后台 Web UI 与全局热键运行时。
    fn start_background(
        &self,
        _config: BackgroundConfig,
        _repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Box<dyn BackgroundHandle> {
        Box::new(NoopBackground)
    }

    /// 启动控制端会话。
    fn connect_controller(
        &self,
        config: ControllerConfig,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Box<dyn ControllerHandle>;

    /// 启动被控端会话（Android 返回错误）。
    fn start_host(&self, _config: HostConfig) -> Result<Box<dyn HostHandle>, String> {
        Err("当前平台不支持被控端共享".into())
    }

    /// 异步检测中继服务器可达性。
    fn test_relay(&self, url: String) -> mpsc::Receiver<Result<(), String>>;

    /// 从用户输入提取裸中继主机名。
    fn relay_host(&self, input: &str) -> Result<String, String>;

    /// 推导中继 WebSocket URL。
    fn websocket_url(&self, input: &str) -> Result<String, String>;

    /// 初始化 wgpu NV12 直渲染器（支持时返回 `true` 并返回适配器描述）。
    fn init_nv12_renderer(&self, _cc: &eframe::CreationContext<'_>) -> (bool, Option<String>) {
        (false, None)
    }

    /// 使用 wgpu NV12 直渲染器绘制一帧。
    fn paint_nv12(
        &self,
        _ui: &egui::Ui,
        _rect: egui::Rect,
        _seq: u64,
        _width: u32,
        _height: u32,
        _data: Arc<Vec<u8>>,
    ) {
    }

    /// 软件转换 NV12 -> RGBA8（用于将 NV12 帧回发布给本地 Web UI）。
    fn nv12_to_rgba(&self, _nv12: &[u8], _width: u32, _height: u32) -> Result<Vec<u8>, String> {
        Err("NV12 conversion unavailable".into())
    }

    /// 切换原生窗口在任务栏 / Alt-Tab 的可见性（保留 egui 重绘循环）。
    fn set_native_taskbar_visibility(&self, _hwnd: Option<isize>, _visible: bool) {}

    /// 判断原生窗口当前是否可见。
    fn is_native_window_visible(&self, _hwnd: Option<isize>) -> bool {
        true
    }

    /// 判断原生窗口当前是否最小化。
    fn is_native_window_minimized(&self, _hwnd: Option<isize>) -> bool {
        false
    }

    /// 用系统默认浏览器打开 URL。
    fn open_url(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }
}

/// 空后台运行时（用于 Android）。
pub struct NoopBackground;

impl BackgroundHandle for NoopBackground {
    fn apply(&self, _config: BackgroundConfig) {}
    fn publish(&self, _snapshot: UiSnapshot, _window_visible: bool) {}
    fn publish_frame(&self, _frame: FramePacket) {}
    fn clear_frame(&self) {}
    fn has_active_web_viewer(&self) -> bool {
        false
    }
    fn take_commands(&self) -> Vec<UiCommand> {
        Vec::new()
    }
    fn status(&self) -> BackgroundStatus {
        BackgroundStatus::default()
    }
}

/// 空原生光标实现（用于 Android 或无原生光标平台）。
pub struct NoopNativeCursor;

impl NativeCursorHandle for NoopNativeCursor {
    fn is_supported(&self) -> bool {
        false
    }
    fn attach(&mut self, _hwnd: isize) {}
    fn set_shape(
        &mut self,
        _hash: u64,
        _rgba: &[u8],
        _width: u16,
        _height: u16,
        _hotspot_x: u16,
        _hotspot_y: u16,
        _scale_x: f32,
        _scale_y: f32,
    ) -> bool {
        false
    }
    fn clear_active(&mut self) {}
    fn clear_cache(&mut self) {}
}
