//! `aurora-ui` 与平台运行时（Viewer / Host / Video / P2P / 后台守护 / 托盘）之间的最小依赖倒置契约。
//!
//! 让 `aurora-ui` 仅依赖 `aurora-proto` + `aurora-client-core` + `eframe`/`egui`，
//! 无需等待 `aurora-viewer` / `aurora-host` / `aurora-video` / `aurora-p2p` 即可并行编译。

use std::sync::{mpsc, Arc}; // 引入模块 std::sync::

use aurora_client_core::contract::{ // 引入模块 aurora_client_core::contract::
    BackgroundConfig, BackgroundStatus, ControllerCommand, ControllerConfig, ControllerEvent, // 构造或分支 BackgroundConfig
    FramePacket, TrayAction, UiCommand, UiSnapshot, // 构造或分支 FramePacket
}; // 结束代码块
use aurora_client_core::config::host_config::{HostConfig, HostStatus}; // 引入模块 aurora_client_core::config::host_conf...
use eframe::egui; // 引入模块 eframe::egui

/// 控制端会话句柄。
pub trait ControllerHandle: Send { // 定义特征 ControllerHandle
    fn try_recv_event(&mut self) -> Option<ControllerEvent>; // 定义函数 try_recv_event
    fn try_command(&self, command: ControllerCommand) -> bool; // 定义函数 try_command
    fn set_native_cursor_active(&self, active: bool); // 定义函数 set_native_cursor_active
    fn stop(&mut self); // 定义函数 stop
} // 结束代码块

/// 被控端会话句柄（Android 端不使用）。
pub trait HostHandle: Send { // 定义特征 HostHandle
    fn code(&self) -> &str; // 定义函数 code
    fn password(&self) -> &str; // 定义函数 password
    fn poll_status(&mut self) -> Option<HostStatus>; // 定义函数 poll_status
    fn stop(&mut self); // 定义函数 stop
} // 结束代码块

/// 本地 Web UI 与全局热键后台运行时句柄。
pub trait BackgroundHandle: Send { // 定义特征 BackgroundHandle
    fn apply(&self, config: BackgroundConfig); // 定义函数 apply
    fn publish(&self, snapshot: UiSnapshot, window_visible: bool); // 定义函数 publish
    fn publish_frame(&self, frame: FramePacket); // 定义函数 publish_frame
    fn clear_frame(&self); // 定义函数 clear_frame
    fn has_active_web_viewer(&self) -> bool; // 定义函数 has_active_web_viewer
    fn take_commands(&self) -> Vec<UiCommand>; // 定义函数 take_commands
    fn status(&self) -> BackgroundStatus; // 定义函数 status
} // 结束代码块

/// 系统托盘菜单句柄（平台托盘对象绑定主 UI 线程，不要求 `Send`）。
pub trait TrayHandle { // 定义特征 TrayHandle
    fn try_recv(&self) -> Option<TrayAction>; // 定义函数 try_recv
} // 结束代码块

/// 操作系统原生硬件光标句柄。
pub trait NativeCursorHandle: Send { // 定义特征 NativeCursorHandle
    fn is_supported(&self) -> bool; // 定义函数 is_supported
    fn attach(&mut self, hwnd: isize); // 定义函数 attach
    #[allow(clippy::too_many_arguments)] // 忽略指定编译警告
    fn set_shape( // 定义函数 set_shape
        &mut self, // 执行语句
        hash: u64, // 字段/参数 hash
        rgba: &[u8], // 字段/参数 rgba
        width: u16, // 字段/参数 width
        height: u16, // 字段/参数 height
        hotspot_x: u16, // 字段/参数 hotspot_x
        hotspot_y: u16, // 字段/参数 hotspot_y
        scale_x: f32, // 字段/参数 scale_x
        scale_y: f32, // 字段/参数 scale_y
    ) -> bool; // 执行语句
    fn clear_active(&mut self); // 定义函数 clear_active
    fn clear_cache(&mut self); // 定义函数 clear_cache
} // 结束代码块

/// 平台运行时服务门面，由 `aurora-client`（桌面）与 `aurora-android`（Android）分别实现。
pub trait AuroraBackend: Send + Sync + 'static { // 定义特征 AuroraBackend
    /// 启动时集中申请系统权限（桌面端按需调用）。
    fn request_startup_permissions(&self, _screen_capture: bool, _input_control: bool, _elevate_input: bool) {} // 定义函数 request_startup_permissions

    /// 注册或取消登录自启动（桌面端按需实现）。
    fn apply_autostart(&self, _enabled: bool) -> Result<(), String> { // 定义函数 apply_autostart
        Ok(()) // 返回成功结果
    } // 结束代码块

    /// 创建系统托盘（Android 返回 `None`）。
    fn create_tray(&self, _repaint: Arc<dyn Fn() + Send + Sync>) -> Option<Box<dyn TrayHandle>> { // 定义函数 create_tray
        None // 空选项值
    } // 结束代码块

    /// 创建原生光标管理器。
    fn create_native_cursor(&self) -> Box<dyn NativeCursorHandle> { // 定义函数 create_native_cursor
        Box::new(NoopNativeCursor) // 执行语句
    } // 结束代码块

    /// 启动后台 Web UI 与全局热键运行时。
    fn start_background( // 定义函数 start_background
        &self, // 执行语句
        _config: BackgroundConfig, // 字段/参数 _config
        _repaint: Arc<dyn Fn() + Send + Sync>, // 字段/参数 _repaint
    ) -> Box<dyn BackgroundHandle> { // 执行语句
        Box::new(NoopBackground) // 执行语句
    } // 结束代码块

    /// 启动控制端会话。
    fn connect_controller( // 定义函数 connect_controller
        &self, // 执行语句
        config: ControllerConfig, // 字段/参数 config
        repaint: Arc<dyn Fn() + Send + Sync>, // 字段/参数 repaint
    ) -> Box<dyn ControllerHandle>; // 执行语句

    /// 启动被控端会话（Android 返回错误）。
    fn start_host(&self, _config: HostConfig) -> Result<Box<dyn HostHandle>, String> { // 定义函数 start_host
        Err("当前平台不支持被控端共享".into()) // 返回错误结果
    } // 结束代码块

    /// 异步检测中继服务器可达性。
    fn test_relay(&self, url: String) -> mpsc::Receiver<Result<(), String>>; // 定义函数 test_relay

    /// 从用户输入提取裸中继主机名。
    fn relay_host(&self, input: &str) -> Result<String, String>; // 定义函数 relay_host

    /// 推导中继 WebSocket URL。
    fn websocket_url(&self, input: &str) -> Result<String, String>; // 定义函数 websocket_url

    /// 初始化 wgpu NV12 直渲染器（支持时返回 `true` 并返回适配器描述）。
    fn init_nv12_renderer(&self, _cc: &eframe::CreationContext<'_>) -> (bool, Option<String>) { // 定义函数 init_nv12_renderer
        (false, None) // 执行语句
    } // 结束代码块

    /// 使用 wgpu NV12 直渲染器绘制一帧。
    fn paint_nv12( // 定义函数 paint_nv12
        &self, // 执行语句
        _ui: &egui::Ui, // 字段/参数 _ui
        _rect: egui::Rect, // 字段/参数 _rect
        _seq: u64, // 字段/参数 _seq
        _width: u32, // 字段/参数 _width
        _height: u32, // 字段/参数 _height
        _data: Arc<Vec<u8>>, // 字段/参数 _data
    ) { // 执行语句
    } // 结束代码块

    /// 软件转换 NV12 -> RGBA8（用于将 NV12 帧回发布给本地 Web UI）。
    fn nv12_to_rgba(&self, _nv12: &[u8], _width: u32, _height: u32) -> Result<Vec<u8>, String> { // 定义函数 nv12_to_rgba
        Err("NV12 conversion unavailable".into()) // 返回错误结果
    } // 结束代码块

    /// 切换原生窗口在任务栏 / Alt-Tab 的可见性（保留 egui 重绘循环）。
    fn set_native_taskbar_visibility(&self, _hwnd: Option<isize>, _visible: bool) {} // 定义函数 set_native_taskbar_visibility

    /// 判断原生窗口当前是否可见。
    fn is_native_window_visible(&self, _hwnd: Option<isize>) -> bool { // 定义函数 is_native_window_visible
        true // 布尔常量值
    } // 结束代码块

    /// 判断原生窗口当前是否最小化。
    fn is_native_window_minimized(&self, _hwnd: Option<isize>) -> bool { // 定义函数 is_native_window_minimized
        false // 布尔常量值
    } // 结束代码块

    /// 用系统默认浏览器打开 URL。
    fn open_url(&self, _url: &str) -> Result<(), String> { // 定义函数 open_url
        Ok(()) // 返回成功结果
    } // 结束代码块
} // 结束代码块

/// 空后台运行时（用于 Android）。
pub struct NoopBackground; // 定义结构体 NoopBackground

impl BackgroundHandle for NoopBackground { // 实现方法或特征
    fn apply(&self, _config: BackgroundConfig) {} // 定义函数 apply
    fn publish(&self, _snapshot: UiSnapshot, _window_visible: bool) {} // 定义函数 publish
    fn publish_frame(&self, _frame: FramePacket) {} // 定义函数 publish_frame
    fn clear_frame(&self) {} // 定义函数 clear_frame
    fn has_active_web_viewer(&self) -> bool { // 定义函数 has_active_web_viewer
        false // 布尔常量值
    } // 结束代码块
    fn take_commands(&self) -> Vec<UiCommand> { // 定义函数 take_commands
        Vec::new() // 执行语句
    } // 结束代码块
    fn status(&self) -> BackgroundStatus { // 定义函数 status
        BackgroundStatus::default() // 执行语句
    } // 结束代码块
} // 结束代码块

/// 空原生光标实现（用于 Android 或无原生光标平台）。
pub struct NoopNativeCursor; // 定义结构体 NoopNativeCursor

impl NativeCursorHandle for NoopNativeCursor { // 实现方法或特征
    fn is_supported(&self) -> bool { // 定义函数 is_supported
        false // 布尔常量值
    } // 结束代码块
    fn attach(&mut self, _hwnd: isize) {} // 定义函数 attach
    fn set_shape( // 定义函数 set_shape
        &mut self, // 执行语句
        _hash: u64, // 字段/参数 _hash
        _rgba: &[u8], // 字段/参数 _rgba
        _width: u16, // 字段/参数 _width
        _height: u16, // 字段/参数 _height
        _hotspot_x: u16, // 字段/参数 _hotspot_x
        _hotspot_y: u16, // 字段/参数 _hotspot_y
        _scale_x: f32, // 字段/参数 _scale_x
        _scale_y: f32, // 字段/参数 _scale_y
    ) -> bool { // 执行语句
        false // 布尔常量值
    } // 结束代码块
    fn clear_active(&mut self) {} // 定义函数 clear_active
    fn clear_cache(&mut self) {} // 定义函数 clear_cache
} // 结束代码块
