//! 桌面端 `aurora_ui::AuroraBackend` 实现：装配 `aurora-viewer`、`aurora-host`、`aurora-video`、
//! `aurora-p2p` 与本机后台守护（托盘 / 自启动 / 本地 Web UI / 全局热键）。

use std::sync::{mpsc, Arc};

use aurora_client_core::{
    config::host_config::{HostConfig, HostStatus},
    contract::{
        BackgroundConfig, BackgroundStatus, ControllerCommand, ControllerConfig, ControllerEvent,
        FramePacket, TrayAction, UiCommand, UiSnapshot,
    },
};
use aurora_host::{host::permission_service, HostSession};
use aurora_ui::{
    AuroraBackend, BackgroundHandle, ControllerHandle, HostHandle, NativeCursorHandle, TrayHandle,
};
use aurora_viewer::{ControllerSession, NativeCursorManager};
use eframe::egui;

use crate::controller::background::{self, autostart, tray::Tray, BackgroundRuntime};

pub struct DesktopBackend {
    runtime: tokio::runtime::Handle,
}

impl DesktopBackend {
    pub fn new(runtime: tokio::runtime::Handle) -> Self {
        Self { runtime }
    }
}

struct DesktopController(ControllerSession);

impl ControllerHandle for DesktopController {
    fn try_recv_event(&mut self) -> Option<ControllerEvent> {
        self.0.events.try_recv().ok()
    }

    fn try_command(&self, command: ControllerCommand) -> bool {
        self.0.try_command(command)
    }

    fn set_native_cursor_active(&self, active: bool) {
        self.0.set_native_cursor_active(active);
    }

    fn stop(&mut self) {
        self.0.stop();
    }
}

struct DesktopHost {
    session: HostSession,
    status: tokio::sync::watch::Receiver<HostStatus>,
}

impl HostHandle for DesktopHost {
    fn code(&self) -> &str {
        self.session.code()
    }

    fn password(&self) -> &str {
        self.session.password()
    }

    fn poll_status(&mut self) -> Option<HostStatus> {
        if self.status.has_changed().unwrap_or(false) {
            Some(self.status.borrow_and_update().clone())
        } else {
            None
        }
    }

    fn stop(&mut self) {
        self.session.abort();
    }
}

struct DesktopBackground(BackgroundRuntime);

impl BackgroundHandle for DesktopBackground {
    fn apply(&self, config: BackgroundConfig) {
        self.0.apply(config);
    }

    fn publish(&self, snapshot: UiSnapshot, window_visible: bool) {
        self.0.publish(snapshot, window_visible);
    }

    fn publish_frame(&self, frame: FramePacket) {
        self.0.publish_frame(frame);
    }

    fn clear_frame(&self) {
        self.0.clear_frame();
    }

    fn has_active_web_viewer(&self) -> bool {
        self.0.has_active_web_viewer()
    }

    fn take_commands(&self) -> Vec<UiCommand> {
        self.0.take_commands().into()
    }

    fn status(&self) -> BackgroundStatus {
        self.0.status()
    }
}

struct DesktopTray(Tray);

impl TrayHandle for DesktopTray {
    fn try_recv(&self) -> Option<TrayAction> {
        self.0.try_recv()
    }
}

struct DesktopCursor(NativeCursorManager);

impl NativeCursorHandle for DesktopCursor {
    fn is_supported(&self) -> bool {
        self.0.is_supported()
    }

    fn attach(&mut self, hwnd: isize) {
        self.0.attach(hwnd);
    }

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
    ) -> bool {
        self.0
            .set_shape(hash, rgba, width, height, hotspot_x, hotspot_y, scale_x, scale_y)
    }

    fn clear_active(&mut self) {
        self.0.clear_active();
    }

    fn clear_cache(&mut self) {
        self.0.clear_cache();
    }
}

impl AuroraBackend for DesktopBackend {
    fn request_startup_permissions(
        &self,
        screen_capture: bool,
        input_control: bool,
        elevate_input: bool,
    ) {
        permission_service::request_startup_permissions(
            screen_capture,
            input_control,
            elevate_input,
        );
    }

    fn apply_autostart(&self, enabled: bool) -> Result<(), String> {
        autostart::apply(enabled).map_err(|err| err.to_string())
    }

    fn create_tray(&self, repaint: Arc<dyn Fn() + Send + Sync>) -> Option<Box<dyn TrayHandle>> {
        Tray::create(move || repaint()).map(|tray| Box::new(DesktopTray(tray)) as Box<dyn TrayHandle>)
    }

    fn create_native_cursor(&self) -> Box<dyn NativeCursorHandle> {
        Box::new(DesktopCursor(NativeCursorManager::default()))
    }

    fn start_background(
        &self,
        config: BackgroundConfig,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Box<dyn BackgroundHandle> {
        Box::new(DesktopBackground(BackgroundRuntime::start(
            config,
            move || repaint(),
        )))
    }

    fn connect_controller(
        &self,
        config: ControllerConfig,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Box<dyn ControllerHandle> {
        Box::new(DesktopController(ControllerSession::connect_with_repaint(
            &self.runtime,
            config,
            move || repaint(),
        )))
    }

    fn start_host(&self, config: HostConfig) -> Result<Box<dyn HostHandle>, String> {
        let session = HostSession::start_on(&self.runtime, config).map_err(|e| e.to_string())?;
        let status = session.status_rx();
        Ok(Box::new(DesktopHost { session, status }))
    }

    fn test_relay(&self, url: String) -> mpsc::Receiver<Result<(), String>> {
        let (tx, rx) = mpsc::channel();
        self.runtime.spawn(async move {
            let result = match aurora_p2p::network::session_transport::connect_relay(&url).await {
                Ok((ws, choice, _endpoint)) => {
                    drop(ws);
                    log::info!(
                        "relay check OK: {} rtt={:?}",
                        choice.family.as_str(),
                        choice.rtt_ms
                    );
                    Ok(())
                }
                Err(err) => Err(format!("连接失败: {err}")),
            };
            let _ = tx.send(result);
        });
        rx
    }

    fn relay_host(&self, input: &str) -> Result<String, String> {
        aurora_p2p::network::session_transport::relay_host(input).map_err(|e| e.to_string())
    }

    fn websocket_url(&self, input: &str) -> Result<String, String> {
        aurora_p2p::network::session_transport::websocket_url(input).map_err(|e| e.to_string())
    }

    fn init_nv12_renderer(&self, cc: &eframe::CreationContext<'_>) -> (bool, Option<String>) {
        match cc.wgpu_render_state.as_ref() {
            Some(wgpu_state) => {
                let info = wgpu_state.adapter.get_info();
                let label = format!("{} ({:?}, {:?})", info.name, info.device_type, info.backend);
                log::info!("active wgpu renderer: {label}");
                wgpu_state
                    .renderer
                    .write()
                    .callback_resources
                    .insert(aurora_video::gpu_renderer::Nv12GpuRenderer::new(
                        &wgpu_state.device,
                        wgpu_state.target_format,
                    ));
                (true, Some(label))
            }
            None => (false, None),
        }
    }

    fn paint_nv12(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        seq: u64,
        width: u32,
        height: u32,
        data: Arc<Vec<u8>>,
    ) {
        let callback = eframe::egui_wgpu::Callback::new_paint_callback(
            rect,
            aurora_video::gpu_renderer::Nv12PaintCallback {
                seq,
                width,
                height,
                data,
            },
        );
        ui.painter().add(callback);
    }

    fn nv12_to_rgba(&self, nv12: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
        aurora_video::nv12_to_rgba(nv12, width, height).map_err(|e| e.to_string())
    }

    fn set_native_taskbar_visibility(&self, hwnd: Option<isize>, visible: bool) {
        background::set_native_taskbar_visibility(hwnd, visible);
    }

    fn is_native_window_visible(&self, hwnd: Option<isize>) -> bool {
        background::is_native_window_visible(hwnd)
    }

    fn is_native_window_minimized(&self, hwnd: Option<isize>) -> bool {
        background::is_native_window_minimized(hwnd)
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        background::open_url(url).map_err(|e| e.to_string())
    }
}
