//! 桌面端 `aurora_ui::AuroraBackend` 实现：装配 `aurora-viewer`、`aurora-host`、`aurora-video`、
//! `aurora-p2p` 与本机后台守护（托盘 / 自启动 / 本地 Web UI / 全局热键）。

use std::sync::{mpsc, Arc}; // 引入模块 std::sync::

use aurora_client_core::{ // 引入模块 aurora_client_core::
    config::host_config::{HostConfig, HostStatus}, // 字段/参数 config
    contract::{ // 字段/参数 contract
        BackgroundConfig, BackgroundStatus, ControllerCommand, ControllerConfig, ControllerEvent, // 构造或分支 BackgroundConfig
        FramePacket, TrayAction, UiCommand, UiSnapshot, // 构造或分支 FramePacket
    }, // 结束代码块
}; // 结束代码块
use aurora_host::{host::permission_service, HostSession}; // 引入模块 aurora_host::
use aurora_ui::{ // 引入模块 aurora_ui::
    AuroraBackend, BackgroundHandle, ControllerHandle, HostHandle, NativeCursorHandle, TrayHandle, // 构造或分支 AuroraBackend
}; // 结束代码块
use aurora_viewer::{ControllerSession, NativeCursorManager}; // 引入模块 aurora_viewer::
use eframe::egui; // 引入模块 eframe::egui

use crate::controller::background::{self, autostart, tray::Tray, BackgroundRuntime}; // 引入模块 crate::controller::background::

pub struct DesktopBackend { // 定义结构体 DesktopBackend
    runtime: tokio::runtime::Handle, // 字段/参数 runtime
} // 结束代码块

impl DesktopBackend { // 实现方法或特征
    pub fn new(runtime: tokio::runtime::Handle) -> Self { // 定义公开函数 new
        Self { runtime } // 构造或分支 Self
    } // 结束代码块
} // 结束代码块

struct DesktopController(ControllerSession); // 定义结构体 DesktopController

impl ControllerHandle for DesktopController { // 实现方法或特征
    fn try_recv_event(&mut self) -> Option<ControllerEvent> { // 定义函数 try_recv_event
        self.0.events.try_recv().ok() // 执行语句
    } // 结束代码块

    fn try_command(&self, command: ControllerCommand) -> bool { // 定义函数 try_command
        self.0.try_command(command) // 执行语句
    } // 结束代码块

    fn set_native_cursor_active(&self, active: bool) { // 定义函数 set_native_cursor_active
        self.0.set_native_cursor_active(active); // 执行语句
    } // 结束代码块

    fn stop(&mut self) { // 定义函数 stop
        self.0.stop(); // 执行语句
    } // 结束代码块
} // 结束代码块

struct DesktopHost { // 定义结构体 DesktopHost
    session: HostSession, // 字段/参数 session
    status: tokio::sync::watch::Receiver<HostStatus>, // 字段/参数 status
} // 结束代码块

impl HostHandle for DesktopHost { // 实现方法或特征
    fn code(&self) -> &str { // 定义函数 code
        self.session.code() // 执行语句
    } // 结束代码块

    fn password(&self) -> &str { // 定义函数 password
        self.session.password() // 执行语句
    } // 结束代码块

    fn poll_status(&mut self) -> Option<HostStatus> { // 定义函数 poll_status
        if self.status.has_changed().unwrap_or(false) { // 条件判断
            Some(self.status.borrow_and_update().clone()) // 构造有值选项
        } else { // 否则分支
            None // 空选项值
        } // 结束代码块
    } // 结束代码块

    fn stop(&mut self) { // 定义函数 stop
        self.session.abort(); // 执行语句
    } // 结束代码块
} // 结束代码块

struct DesktopBackground(BackgroundRuntime); // 定义结构体 DesktopBackground

impl BackgroundHandle for DesktopBackground { // 实现方法或特征
    fn apply(&self, config: BackgroundConfig) { // 定义函数 apply
        self.0.apply(config); // 执行语句
    } // 结束代码块

    fn publish(&self, snapshot: UiSnapshot, window_visible: bool) { // 定义函数 publish
        self.0.publish(snapshot, window_visible); // 执行语句
    } // 结束代码块

    fn publish_frame(&self, frame: FramePacket) { // 定义函数 publish_frame
        self.0.publish_frame(frame); // 执行语句
    } // 结束代码块

    fn clear_frame(&self) { // 定义函数 clear_frame
        self.0.clear_frame(); // 执行语句
    } // 结束代码块

    fn has_active_web_viewer(&self) -> bool { // 定义函数 has_active_web_viewer
        self.0.has_active_web_viewer() // 执行语句
    } // 结束代码块

    fn take_commands(&self) -> Vec<UiCommand> { // 定义函数 take_commands
        self.0.take_commands().into() // 执行语句
    } // 结束代码块

    fn status(&self) -> BackgroundStatus { // 定义函数 status
        self.0.status() // 执行语句
    } // 结束代码块
} // 结束代码块

struct DesktopTray(Tray); // 定义结构体 DesktopTray

impl TrayHandle for DesktopTray { // 实现方法或特征
    fn try_recv(&self) -> Option<TrayAction> { // 定义函数 try_recv
        self.0.try_recv() // 执行语句
    } // 结束代码块
} // 结束代码块

struct DesktopCursor(NativeCursorManager); // 定义结构体 DesktopCursor

impl NativeCursorHandle for DesktopCursor { // 实现方法或特征
    fn is_supported(&self) -> bool { // 定义函数 is_supported
        self.0.is_supported() // 执行语句
    } // 结束代码块

    fn attach(&mut self, hwnd: isize) { // 定义函数 attach
        self.0.attach(hwnd); // 执行语句
    } // 结束代码块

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
    ) -> bool { // 执行语句
        self.0 // 执行语句
            .set_shape(hash, rgba, width, height, hotspot_x, hotspot_y, scale_x, scale_y) // 调用方法 set_shape
    } // 结束代码块

    fn clear_active(&mut self) { // 定义函数 clear_active
        self.0.clear_active(); // 执行语句
    } // 结束代码块

    fn clear_cache(&mut self) { // 定义函数 clear_cache
        self.0.clear_cache(); // 执行语句
    } // 结束代码块
} // 结束代码块

impl AuroraBackend for DesktopBackend { // 实现方法或特征
    fn request_startup_permissions( // 定义函数 request_startup_permissions
        &self, // 执行语句
        screen_capture: bool, // 字段/参数 screen_capture
        input_control: bool, // 字段/参数 input_control
        elevate_input: bool, // 字段/参数 elevate_input
    ) { // 执行语句
        permission_service::request_startup_permissions( // 字段/参数 permission_service
            screen_capture, // 传入或列举 screen_capture
            input_control, // 传入或列举 input_control
            elevate_input, // 传入或列举 elevate_input
        ); // 执行语句
    } // 结束代码块

    fn apply_autostart(&self, enabled: bool) -> Result<(), String> { // 定义函数 apply_autostart
        autostart::apply(enabled).map_err(|err| err.to_string()) // 字段/参数 autostart
    } // 结束代码块

    fn create_tray(&self, repaint: Arc<dyn Fn() + Send + Sync>) -> Option<Box<dyn TrayHandle>> { // 定义函数 create_tray
        Tray::create(move || repaint()).map(|tray| Box::new(DesktopTray(tray)) as Box<dyn TrayHandle>) // 执行语句
    } // 结束代码块

    fn create_native_cursor(&self) -> Box<dyn NativeCursorHandle> { // 定义函数 create_native_cursor
        Box::new(DesktopCursor(NativeCursorManager::default())) // 执行语句
    } // 结束代码块

    fn start_background( // 定义函数 start_background
        &self, // 执行语句
        config: BackgroundConfig, // 字段/参数 config
        repaint: Arc<dyn Fn() + Send + Sync>, // 字段/参数 repaint
    ) -> Box<dyn BackgroundHandle> { // 执行语句
        Box::new(DesktopBackground(BackgroundRuntime::start( // 执行语句
            config, // 传入或列举 config
            move || repaint(), // 执行语句
        ))) // 执行语句
    } // 结束代码块

    fn connect_controller( // 定义函数 connect_controller
        &self, // 执行语句
        config: ControllerConfig, // 字段/参数 config
        repaint: Arc<dyn Fn() + Send + Sync>, // 字段/参数 repaint
    ) -> Box<dyn ControllerHandle> { // 执行语句
        Box::new(DesktopController(ControllerSession::connect_with_repaint( // 执行语句
            &self.runtime, // 执行语句
            config, // 传入或列举 config
            move || repaint(), // 执行语句
        ))) // 执行语句
    } // 结束代码块

    fn start_host(&self, config: HostConfig) -> Result<Box<dyn HostHandle>, String> { // 定义函数 start_host
        let session = HostSession::start_on(&self.runtime, config).map_err(|e| e.to_string())?; // 绑定变量 session
        let status = session.status_rx(); // 绑定变量 status
        Ok(Box::new(DesktopHost { session, status })) // 返回成功结果
    } // 结束代码块

    fn test_relay(&self, url: String) -> mpsc::Receiver<Result<(), String>> { // 定义函数 test_relay
        let (tx, rx) = mpsc::channel(); // 解构绑定变量
        self.runtime.spawn(async move { // 执行语句
            let result = match aurora_p2p::network::session_transport::connect_relay(&url).await { // 绑定变量 result
                Ok((ws, choice, _endpoint)) => { // 返回成功结果
                    drop(ws); // 调用 drop
                    log::info!( // 字段/参数 log
                        "relay check OK: {} rtt={:?}", // 执行语句
                        choice.family.as_str(), // 执行语句
                        choice.rtt_ms // 执行语句
                    ); // 执行语句
                    Ok(()) // 返回成功结果
                } // 结束代码块
                Err(err) => Err(format!("连接失败: {err}")), // 返回错误结果
            }; // 结束代码块
            let _ = tx.send(result); // 绑定变量 _
        }); // 结束代码块
        rx // 执行语句
    } // 结束代码块

    fn relay_host(&self, input: &str) -> Result<String, String> { // 定义函数 relay_host
        aurora_p2p::network::session_transport::relay_host(input).map_err(|e| e.to_string()) // 字段/参数 aurora_p2p
    } // 结束代码块

    fn websocket_url(&self, input: &str) -> Result<String, String> { // 定义函数 websocket_url
        aurora_p2p::network::session_transport::websocket_url(input).map_err(|e| e.to_string()) // 字段/参数 aurora_p2p
    } // 结束代码块

    fn init_nv12_renderer(&self, cc: &eframe::CreationContext<'_>) -> (bool, Option<String>) { // 定义函数 init_nv12_renderer
        match cc.wgpu_render_state.as_ref() { // 模式匹配分支
            Some(wgpu_state) => { // 构造有值选项
                let info = wgpu_state.adapter.get_info(); // 绑定变量 info
                let label = format!("{} ({:?}, {:?})", info.name, info.device_type, info.backend); // 绑定变量 label
                log::info!("active wgpu renderer: {label}"); // 字段/参数 log
                wgpu_state // 执行语句
                    .renderer // 调用方法 renderer
                    .write() // 调用方法 write
                    .callback_resources // 调用方法 callback_resources
                    .insert(aurora_video::gpu_renderer::Nv12GpuRenderer::new( // 插入键值元素
                        &wgpu_state.device, // 执行语句
                        wgpu_state.target_format, // 执行语句
                    )); // 执行语句
                (true, Some(label)) // 执行语句
            } // 结束代码块
            None => (false, None), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    fn paint_nv12( // 定义函数 paint_nv12
        &self, // 执行语句
        ui: &egui::Ui, // 字段/参数 ui
        rect: egui::Rect, // 字段/参数 rect
        seq: u64, // 字段/参数 seq
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        data: Arc<Vec<u8>>, // 字段/参数 data
    ) { // 执行语句
        let callback = eframe::egui_wgpu::Callback::new_paint_callback( // 绑定变量 callback
            rect, // 传入或列举 rect
            aurora_video::gpu_renderer::Nv12PaintCallback { // 字段/参数 aurora_video
                seq, // 传入或列举 seq
                width, // 传入或列举 width
                height, // 传入或列举 height
                data, // 传入或列举 data
            }, // 结束代码块
        ); // 执行语句
        ui.painter().add(callback); // 执行语句
    } // 结束代码块

    fn nv12_to_rgba(&self, nv12: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> { // 定义函数 nv12_to_rgba
        aurora_video::nv12_to_rgba(nv12, width, height).map_err(|e| e.to_string()) // 字段/参数 aurora_video
    } // 结束代码块

    fn set_native_taskbar_visibility(&self, hwnd: Option<isize>, visible: bool) { // 定义函数 set_native_taskbar_visibility
        background::set_native_taskbar_visibility(hwnd, visible); // 字段/参数 background
    } // 结束代码块

    fn is_native_window_visible(&self, hwnd: Option<isize>) -> bool { // 定义函数 is_native_window_visible
        background::is_native_window_visible(hwnd) // 字段/参数 background
    } // 结束代码块

    fn is_native_window_minimized(&self, hwnd: Option<isize>) -> bool { // 定义函数 is_native_window_minimized
        background::is_native_window_minimized(hwnd) // 字段/参数 background
    } // 结束代码块

    fn open_url(&self, url: &str) -> Result<(), String> { // 定义函数 open_url
        background::open_url(url).map_err(|e| e.to_string()) // 字段/参数 background
    } // 结束代码块
} // 结束代码块
