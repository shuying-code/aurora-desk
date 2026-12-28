//! 桌面与 Android 主界面控制器（AuroraApp）（对应 Java 工程中的 `com.aurora.client.controller.gui` 包）。

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

#[cfg(not(target_os = "android"))]
use crate::service::host::{HostConfig, HostSession, HostStatus};
use aurora_common::proto::{
    generate_password, generate_session_code, KeyEvent, MouseButton, MouseEventKind, QualityUpdate,
};
use bytes::Bytes;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, NumExt, Rect,
    RichText, Sense, Stroke, Vec2,
};
use zeroize::Zeroize;

use crate::controller::background::{
    self, BackgroundConfig, BackgroundRuntime, ControllerSnapshot, FrameImage, FramePacket,
    MonitorSnapshot, NoticeSnapshot, ShareSnapshot, UiCommand, UiSnapshot,
};
use crate::controller::gui::input_mapper::{key_event_from_key, modifier_events, shortcut_modifier_active};
use crate::service::controller_service::{
    ControllerCommand, ControllerConfig, ControllerEvent, ControllerSession, ControllerStatus,
    CursorState, FileDirection, RemoteFrame, RouteInfo, TransportStats,
};
use crate::repository::settings_repository::{Settings, UiMaterial, UiSkin};
use crate::controller::gui::theme;
use crate::controller::gui::ui::{
    background::{FrostGlassBackground, StarMistBackground},
    glass, icons, widgets,
};

#[derive(Debug, Clone, PartialEq)]
enum RelayStatus {
    NotConfigured,
    Connected,
    Disconnected(String),
    Checking,
}

impl std::fmt::Display for RelayStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured => write!(f, "未配置中继"),
            Self::Connected => write!(f, "中继已连接"),
            Self::Disconnected(reason) => write!(f, "{}", reason),
            Self::Checking => write!(f, "正在检测中继…"),
        }
    }
}

// 由 build.rs 生成：docs/USER_GUIDE.md 与 docs/DEPLOYMENT.md 的完整内容。
include!(concat!(env!("OUT_DIR"), "/embedded_docs.rs"));

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Connect,
    Settings,
    Help,
}

struct RemoteNv12Frame {
    seq: u64,
    width: u32,
    height: u32,
    data: std::sync::Arc<Vec<u8>>,
}

struct RemoteView {
    texture: Option<egui::TextureHandle>,
    nv12: Option<RemoteNv12Frame>,
    size: [usize; 2],
    /// 纹理镜像所对应的合成 RGBA 画布。局部更新会先写入此处，
    /// 再仅将变更区域重新上传至 GPU。
    canvas: Vec<u8>,
    canvas_size: Option<[usize; 2]>,
    last_seq: u64,
    last_frame_at: Option<Instant>,
    jpeg_bytes: usize,
    fps_estimate: f32,
    bandwidth_kbps: f32,
    latency_ms: Option<u32>,
    command_monitor: u32,
    displayed_monitor: Option<u32>,
    remote_monitors: Vec<aurora_common::proto::MonitorInfo>,
    cursor: Option<CursorState>,
    cursor_shapes: HashMap<u64, CursorSprite>,
    last_cursor_shape_hash: Option<u64>,
    cursor_shape_req: Option<(u64, Instant)>,
    resync_requested_at: Option<Instant>,
    resync_due: bool,
    /// 被控端正处于 Windows Winlogon 安全桌面。除非受信任的服务助手处于
    /// 活跃状态，否则常规画面捕获与输入注入无法跨越该会话边界。
    secure_desktop: bool,
    secure_interactive: bool,
    secure_reason: String,
    /// 局部补丁无法恢复因丢帧或解码失败而丢失的像素。
    /// 在下一个完整关键帧到达前，保持保留画布不变。
    awaiting_keyframe: bool,
    /// 最近一次把合成画面同步给本机浏览器 UI 的时间。局部帧也同步，
    /// 但按节流上限合并，避免回环编码占用过多 CPU。
    last_browser_publish: Option<Instant>,
}

/// 已解码的光标字形及其（按需惰性上传的）GPU 纹理。
struct CursorSprite {
    width: u16,
    height: u16,
    hotspot_x: u16,
    hotspot_y: u16,
    rgba: Vec<u8>,
    texture: Option<egui::TextureHandle>,
}

#[derive(Clone)]
struct FileOfferView {
    transfer_id: u32,
    name: String,
    size: u64,
}

#[derive(Clone)]
struct FileTransferView {
    transfer_id: u32,
    direction: FileDirection,
    name: String,
    transferred: u64,
    total: u64,
    status: String,
    path: Option<std::path::PathBuf>,
}

struct NoticeView {
    id: u64,
    at: Instant,
    text: String,
    color: Color32,
}

impl RemoteView {
    fn has_picture(&self) -> bool {
        self.nv12.is_some() || self.texture.is_some()
    }

    fn picture_size(&self) -> Option<Vec2> {
        if let Some(nv12) = &self.nv12 {
            Some(Vec2::new(nv12.width as f32, nv12.height as f32))
        } else {
            self.texture.as_ref().map(|texture| texture.size_vec2())
        }
    }
}

impl Default for RemoteView {
    fn default() -> Self {
        Self {
            texture: None,
            nv12: None,
            size: [0, 0],
            canvas: Vec::new(),
            canvas_size: None,
            last_seq: 0,
            last_frame_at: None,
            jpeg_bytes: 0,
            fps_estimate: 0.0,
            bandwidth_kbps: 0.0,
            latency_ms: None,
            command_monitor: 0,
            displayed_monitor: None,
            remote_monitors: Vec::new(),
            cursor: None,
            cursor_shapes: HashMap::new(),
            last_cursor_shape_hash: None,
            cursor_shape_req: None,
            resync_requested_at: None,
            resync_due: false,
            secure_desktop: false,
            secure_interactive: false,
            secure_reason: String::new(),
            awaiting_keyframe: true,
            last_browser_publish: None,
        }
    }
}

/// 将已解码的局部补丁（RGBA8，patch_width x patch_height）复制到保留画布中
/// 对应的画布空间偏移处。越界或尺寸不足的补丁会被直接拒绝，避免污染画布。
fn blit_rgba(
    canvas: &mut [u8],
    canvas_size: [usize; 2],
    x: u32,
    y: u32,
    patch_width: u32,
    patch_height: u32,
    patch: &[u8],
) -> bool {
    let [canvas_width, canvas_height] = canvas_size;
    let (x, y) = (x as usize, y as usize);
    let (patch_width, patch_height) = (patch_width as usize, patch_height as usize);
    let row_bytes = patch_width.saturating_mul(4);
    if patch_width == 0
        || patch_height == 0
        || patch.len() < row_bytes.saturating_mul(patch_height)
        || x.saturating_add(patch_width) > canvas_width
        || y.saturating_add(patch_height) > canvas_height
    {
        log::warn!(
            "remote patch out of canvas bounds; dropped \
             (canvas {}x{} patch at {x},{y} size {patch_width}x{patch_height})",
            canvas_width,
            canvas_height,
        );
        return false;
    }
    for row in 0..patch_height {
        let source = row * row_bytes;
        let target = (y + row) * canvas_width * 4 + x * 4;
        canvas[target..target + row_bytes].copy_from_slice(&patch[source..source + row_bytes]);
    }
    true
}

/// 从一次事件排空批次里选最终要上屏的帧序列。
///
/// 中继与 P2P 两条路径的到达顺序不保证，关键帧重建整块画布、局部帧
/// 只补一个区域：以最新关键帧为基准，保留其后的全部局部帧并按序号
/// 排序。任一局部帧都不能丢，否则对应区域会一直保留陈旧像素直到下次
/// 关键帧。序号不大于关键帧的局部帧内容已被覆盖，不再上屏。
fn select_batch_frames(
    best_full: Option<RemoteFrame>,
    mut partials: Vec<RemoteFrame>,
) -> Vec<RemoteFrame> {
    let base_seq = best_full.as_ref().map(|frame| frame.seq);
    partials.retain(|frame| base_seq.is_none_or(|seq| frame.seq > seq));
    partials.sort_by_key(|frame| frame.seq);
    partials.dedup_by_key(|frame| frame.seq);

    let mut pending = Vec::with_capacity(partials.len() + usize::from(best_full.is_some()));
    if let Some(frame) = best_full {
        pending.push(frame);
    }
    pending.extend(partials);
    pending
}

/// 判断是否允许将局部帧合成到保留画布上。
///
/// 仅靠序号连续性并不足够：在发生队列溢出或解码失败后，客户端会刻意
/// 停止应用局部帧，直到完整的下一关键帧重建基准画布。
fn partial_patch_can_apply(
    last_seq: u64,
    seq: u64,
    has_canvas: bool,
    awaiting_keyframe: bool,
) -> bool {
    has_canvas
        && !awaiting_keyframe
        && last_seq != 0
        && crate::service::controller_service::partial_frame_is_contiguous(last_seq, seq)
}

pub struct AuroraApp {
    runtime: tokio::runtime::Handle,
    page: Page,
    settings: Settings,
    settings_dirty_since: Option<Instant>,
    code_input: String,
    password_input: String,
    show_password: bool,
    connect_error: Option<String>,
    connect_started_at: Option<Instant>,
    show_share_password: bool,
    session: Option<ControllerSession>,
    repaint_ctx: egui::Context,
    status: ControllerStatus,
    transport: Option<TransportStats>,
    route: Option<RouteInfo>,
    remote: RemoteView,
    remote_fullscreen: bool,
    /// 最近一次记忆的当前显示器逻辑尺寸，用于跨显示器拖动时的窗口适配。
    monitor_size: Option<Vec2>,
    /// 首个可见帧后完成一次窗口尺寸适配，避免与用户手动缩放打架。
    window_fit_done: bool,
    share_code: String,
    share_password: String,
    share_password_draft: String,
    share_running: bool,
    share_message: String,
    #[cfg(not(target_os = "android"))]
    host_session: Option<HostSession>,
    #[cfg(not(target_os = "android"))]
    host_status: Option<HostStatus>,
    mask_secrets: bool,
    notices: Vec<NoticeView>,
    notice_seq: u64,
    last_modifiers: egui::Modifiers,
    last_pointer_sent: Option<(u32, f64, f64)>,
    last_pointer_sent_at: Option<Instant>,
    pending_pointer_move: Option<(u32, f64, f64)>,
    pressed_mouse: [bool; 3],
    held_keys: HashSet<egui::Key>,
    file_window_open: bool,
    file_upload_path: String,
    file_offers: Vec<FileOfferView>,
    file_transfers: Vec<FileTransferView>,
    star_mist_background: StarMistBackground,
    frost_background: FrostGlassBackground,
    window_hwnd: Option<isize>,
    native_cursor: crate::infrastructure::cursor::native_cursor::NativeCursorManager,
    native_cursor_used_this_frame: bool,
    native_cursor_used_prev_frame: bool,
    applied_material: UiMaterial,
    applied_skin: UiSkin,
    background_runtime: BackgroundRuntime,
    background_config: BackgroundConfig,
    #[cfg(not(target_os = "android"))]
    tray: Option<crate::controller::background::tray::Tray>,
    window_hidden: bool,
    window_hidden_since: Option<Instant>,
    quit_requested: bool,
    quit_confirm_open: bool,
    last_snapshot_at: Instant,
    relay_setup_needed: bool,
    relay_setup_url: String,
    relay_setup_testing: bool,
    relay_setup_error: Option<String>,
    relay_test_rx: Option<tokio::sync::oneshot::Receiver<Result<(), String>>>,
    relay_status: RelayStatus,
    relay_health_rx: Option<tokio::sync::oneshot::Receiver<Result<(), String>>>,
    relay_health_retry_at: Option<Instant>,
    relay_health_attempt: u32,
    #[cfg(not(target_os = "android"))]
    wgpu_nv12_enabled: bool,
    #[allow(dead_code)]
    gpu_adapter_label: Option<String>,
}

impl AuroraApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        runtime: tokio::runtime::Handle,
        start_hidden: bool,
    ) -> Self {
        let settings = Settings::load();
        // 在被控端启动前统一收集全部系统权限。运行期重连与首次远控输入
        // 绝不能再弹出新的授权对话框。
        #[cfg(not(target_os = "android"))]
        crate::service::host::permission_service::request_startup_permissions(
            true,
            settings.allow_input,
            settings.allow_input && settings.elevate_input,
        );
        let relay_setup_needed = settings.relay_url.trim().is_empty();
        theme::apply(&cc.egui_ctx, settings.ui_skin);
        let window_hwnd = theme::apply_window_material(cc, settings.ui_material, settings.ui_skin);
        let mut native_cursor = crate::infrastructure::cursor::native_cursor::NativeCursorManager::default();
        if let Some(hwnd) = window_hwnd {
            native_cursor.attach(hwnd);
        }
        let applied_material = settings.ui_material;
        let applied_skin = settings.ui_skin;
        let background_config = BackgroundConfig::from_settings(&settings);
        let repaint_ctx = cc.egui_ctx.clone();
        let background = BackgroundRuntime::start(background_config.clone(), move || {
            repaint_ctx.request_repaint();
        });
        let share_code = if settings.keep_share_session && !settings.share_code.is_empty() {
            settings.share_code.clone()
        } else {
            generate_session_code()
        };
        let share_password = if settings.keep_share_session && !settings.share_code.is_empty() {
            settings.share_password.clone()
        } else {
            generate_password()
        };
        let share_password_draft = share_password.clone();
        #[cfg(not(target_os = "android"))]
        let tray_repaint_ctx = cc.egui_ctx.clone();
        #[cfg(not(target_os = "android"))]
        let tray = settings
            .tray_enabled
            .then(|| crate::controller::background::tray::Tray::create(move || tray_repaint_ctx.request_repaint()))
            .flatten();
        #[cfg(not(target_os = "android"))]
        let (wgpu_nv12_enabled, gpu_adapter_label) = match cc.wgpu_render_state.as_ref() {
            Some(wgpu_state) => {
                let info = wgpu_state.adapter.get_info();
                let label = format!("{} ({:?}, {:?})", info.name, info.device_type, info.backend);
                log::info!("active wgpu renderer: {label}");
                wgpu_state
                    .renderer
                    .write()
                    .callback_resources
                    .insert(crate::infrastructure::video::gpu_renderer::Nv12GpuRenderer::new(
                        &wgpu_state.device,
                        wgpu_state.target_format,
                    ));
                (true, Some(label))
            }
            None => (false, None),
        };
        #[cfg(target_os = "android")]
        let gpu_adapter_label: Option<String> = None;
        let mut app = Self {
            runtime,
            page: initial_page(),
            settings,
            settings_dirty_since: None,
            code_input: String::new(),
            password_input: String::new(),
            show_password: false,
            connect_error: None,
            connect_started_at: None,
            show_share_password: false,
            session: None,
            repaint_ctx: cc.egui_ctx.clone(),
            status: ControllerStatus::Stopped("尚未连接".into()),
            transport: None,
            route: None,
            remote: RemoteView::default(),
            remote_fullscreen: false,
            monitor_size: None,
            window_fit_done: false,
            share_code,
            share_password,
            share_password_draft,
            share_running: false,
            share_message: "被控端正在启动，启动完成后把会话码和密码发给对方。".into(),
            #[cfg(not(target_os = "android"))]
            host_session: None,
            #[cfg(not(target_os = "android"))]
            host_status: None,
            mask_secrets: std::env::var_os("AURORA_MASK_SECRETS").is_some(),
            notices: Vec::new(),
            notice_seq: 0,
            last_modifiers: egui::Modifiers::default(),
            last_pointer_sent: None,
            last_pointer_sent_at: None,
            pending_pointer_move: None,
            pressed_mouse: [false; 3],
            held_keys: HashSet::new(),
            file_window_open: false,
            file_upload_path: String::new(),
            file_offers: Vec::new(),
            file_transfers: Vec::new(),
            star_mist_background: StarMistBackground::default(),
            frost_background: FrostGlassBackground::default(),
            window_hwnd,
            native_cursor,
            native_cursor_used_this_frame: false,
            native_cursor_used_prev_frame: false,
            applied_material,
            applied_skin,
            background_runtime: background,
            background_config,
            #[cfg(not(target_os = "android"))]
            tray,
            window_hidden: start_hidden,
            window_hidden_since: None,
            quit_requested: false,
            quit_confirm_open: false,
            last_snapshot_at: Instant::now() - Duration::from_secs(1),
            relay_setup_needed,
            relay_setup_url: String::new(),
            relay_setup_testing: false,
            relay_setup_error: None,
            relay_test_rx: None,
            relay_status: RelayStatus::NotConfigured,
            relay_health_rx: None,
            relay_health_retry_at: None,
            relay_health_attempt: 0,
            #[cfg(not(target_os = "android"))]
            wgpu_nv12_enabled,
            gpu_adapter_label,
        };
        if app.settings.keep_share_session && app.settings.share_code.is_empty() {
            app.settings.share_code = app.share_code.clone();
            app.settings.share_password = app.share_password.clone();
            app.schedule_save();
        }
        if start_hidden {
            // 以后台工作进程启动：最小化占用且不显示任务栏按钮。使用最小化
            // （而非 SW_HIDE）可保持 egui 的重绘循环存活，使热键和浏览器命令
            // 仍能正常送达应用。
            background::set_native_taskbar_visibility(app.window_hwnd, false);
            cc.egui_ctx
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            app.window_hidden_since = Some(Instant::now());
        }
        // "允许被控"默认开启：随客户端一同启动被控引擎，使本机在应用就绪后
        // 即可被连接。
        #[cfg(not(target_os = "android"))]
        app.start_host();
        app
    }

    #[cfg(not(target_os = "android"))]
    fn poll_host(&mut self) {
        let Some(session) = self.host_session.as_ref() else {
            // 被控端不再运行中，尝试自动重新启动
            if self.share_running && !self.quit_requested {
                self.start_host();
            }
            return;
        };
        let mut status = session.status_rx();
        if status.has_changed().unwrap_or(false) {
            let current = status.borrow_and_update().clone();
            self.share_message = match &current {
                HostStatus::Starting => "正在启动被控端…".into(),
                HostStatus::WaitingPeer { .. } => "被控端已就绪，正在等待主控端连接。".into(),
                HostStatus::Connected { peer } => {
                    format!("主控端 {peer} 已连接，正在共享屏幕。")
                }
                HostStatus::Locked { remaining_secs } => {
                    format!("被控端已因多次密码错误锁定，{remaining_secs} 秒后重试。")
                }
                HostStatus::Error(error) => format!("被控端错误：{error}"),
                HostStatus::Stopped => {
                    // 被控端意外停止，自动重新启动
                    if !self.quit_requested {
                        self.host_session = None;
                        self.start_host();
                    }
                    return;
                }
            };
            self.host_status = Some(current);
        }
    }

    #[cfg(not(target_os = "android"))]
    fn start_host(&mut self) {
        if self.settings.relay_url.trim().is_empty() {
            self.relay_setup_needed = true;
            return;
        }
        let config = HostConfig {
            relay_url: self.settings.relay_url.clone(),
            code: Some(self.share_code.clone()),
            password: Some(self.share_password.clone()),
            device_name: self.settings.display_name.clone(),
            monitor_id: None,
            quality: self.settings.quality,
            max_width: self.settings.max_width,
            target_fps: self.settings.target_fps,
            allow_input: self.settings.allow_input,
            elevate_input: self.settings.elevate_input,
            allow_clipboard: self.settings.allow_clipboard_text
                || self.settings.allow_clipboard_image,
            record_dir: None,
            file_receive_dir: self
                .settings
                .allow_file_transfer
                .then(|| std::path::PathBuf::from(self.settings.file_download_dir.clone())),
            file_share_dir: self
                .settings
                .allow_file_transfer
                .then(|| std::path::PathBuf::from(self.settings.file_share_dir.clone()))
                .filter(|path| !path.as_os_str().is_empty()),
            // 接收文件不限总量。
            file_receive_quota_bytes: None,
            p2p_server: self.derive_p2p(),
        };
        match HostSession::start_on(&self.runtime, config) {
            Ok(session) => {
                self.share_code = session.code().to_string();
                replace_secret(&mut self.share_password, session.password().to_string());
                replace_secret(&mut self.share_password_draft, self.share_password.clone());
                self.host_status = Some(HostStatus::Starting);
                self.share_running = true;
                self.share_message = "被控引擎已启动，正在注册房间…".into();
                self.host_session = Some(session);
            }
            Err(error) => {
                self.share_running = false;
                self.share_message = format!("无法启动被控端：{error}");
                self.host_status = Some(HostStatus::Error(error.to_string()));
            }
        }
    }

    fn set_keep_share_session(&mut self, keep: bool) {
        self.settings.keep_share_session = keep;
        if keep {
            self.settings.share_code = self.share_code.clone();
            self.settings.share_password = self.share_password.clone();
            self.push_notice("会话码和密码将长期保持不变".into(), theme::success());
        } else {
            self.settings.share_code.clear();
            self.settings.share_password.clear();
            self.push_notice(
                "会话码和密码将在下次生成或重启后更新".into(),
                theme::text_low(),
            );
        }
        self.save_settings_now();
    }

    fn apply_share_password(&mut self, new_password: String) {
        replace_secret(&mut self.share_password, new_password);
        replace_secret(&mut self.share_password_draft, self.share_password.clone());
        if self.settings.keep_share_session {
            self.settings.share_code = self.share_code.clone();
            self.settings.share_password = self.share_password.clone();
            self.save_settings_now();
        }
        #[cfg(not(target_os = "android"))]
        if self.host_session.is_some() || self.share_running {
            self.host_session = None;
            self.start_host();
        }
        if self.share_password.is_empty() {
            self.push_notice("已清空被控端密码（当前为无密码模式）".into(), theme::success());
        } else {
            self.push_notice("被控端密码已修改并生效".into(), theme::success());
        }
    }

    fn regenerate_share_code(&mut self) -> bool {
        if self.settings.keep_share_session {
            self.push_notice(
                "已勾选长期不变，请先取消勾选再重新生成".into(),
                theme::warning(),
            );
            return false;
        }
        self.share_code = generate_session_code();
        replace_secret(&mut self.share_password, generate_password());
        replace_secret(&mut self.share_password_draft, self.share_password.clone());
        self.settings.share_code.clear();
        self.settings.share_password.clear();
        self.share_message = "已生成新会话码，被控端仍在运行。".into();
        #[cfg(not(target_os = "android"))]
        if self.host_session.is_some() || self.share_running {
            self.host_session = None;
            self.start_host();
        }
        true
    }

    fn share_password_row(&mut self, ui: &mut egui::Ui, show_keep_toggle: bool) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("密码").size(11.5).color(theme::text_mid()));
            if show_keep_toggle {
                self.share_credentials_keep_toggle(ui);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::icon_button(ui, icons::Icon::Copy, 28.0)
                    .on_hover_text("复制会话码与密码")
                    .clicked()
                {
                    self.copy_share_pair(ui.ctx());
                }
                if widgets::icon_button(ui, icons::Icon::Eye, 28.0)
                    .on_hover_text("显示 / 隐藏密码")
                    .clicked()
                {
                    self.show_share_password = !self.show_share_password;
                }
            });
        });
        ui.add_space(4.0);
        let masked = self.mask_secrets || !self.show_share_password;
        let dirty = self.share_password_draft != self.share_password;
        let mut apply_now = false;
        ui.horizontal(|ui| {
            let apply_w = 56.0;
            let input_w = (ui.available_width() - apply_w - ui.spacing().item_spacing.x).max(120.0);
            let response = widgets::text_input(
                ui,
                &mut self.share_password_draft,
                "留空表示无密码",
                input_w,
                FontId::monospace(16.0),
                masked,
            );
            if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                apply_now = true;
            }
            if widgets::secondary_button_enabled(ui, "应用", apply_w, 34.0, dirty)
                .on_hover_text("修改并立即生效（支持任意字符或留空无密码）")
                .clicked()
            {
                apply_now = true;
            }
        });
        if apply_now {
            let next = self.share_password_draft.clone();
            self.apply_share_password(next);
        }
    }

    fn share_credentials_keep_toggle(&mut self, ui: &mut egui::Ui) {
        let mut keep = self.settings.keep_share_session;
        let response = ui
            .add(egui::Checkbox::new(
                &mut keep,
                RichText::new("长期不变").size(9.5).color(theme::text_low()),
            ))
            .on_hover_text("勾选后会话码和密码保存在本机并保持不变，重新生成按钮将不可用");
        if response.changed() {
            self.set_keep_share_session(keep);
        }
    }

    #[cfg(not(target_os = "android"))]
    fn stop_host(&mut self) {
        if let Some(session) = self.host_session.take() {
            session.abort();
        }
        // 被控端永远保持运行，只有彻底退出程序时才停止
        // self.share_running = false;
        // self.host_status = None;
        // self.share_message = "已停止共享。".into();
    }

    fn copy_share_pair(&mut self, ctx: &egui::Context) {
        ctx.copy_text(combined_share_text(&self.share_code, &self.share_password));
        self.push_notice("会话码与密码已复制".into(), theme::success());
    }

    fn connect(&mut self) {
        let code = self.code_input.clone();
        let password = self.password_input.clone();
        self.connect_with(&code, &password);
    }

    fn connect_with(&mut self, code_input: &str, password_input: &str) {
        self.connect_error = None;
        if self.settings.relay_url.trim().is_empty() {
            self.relay_setup_needed = true;
            return;
        }
        let mut code_input = code_input.trim().to_string();
        let mut password_input = password_input.to_string();
        // 允许直接把「会话码 + 密码」粘贴到会话码输入框。
        if password_input.trim().is_empty() {
            if let Some((code, password)) = parse_share_pair(&code_input) {
                code_input = code;
                password_input = password;
                self.code_input = code_input.clone();
                replace_secret(&mut self.password_input, password_input.clone());
            }
        }
        let code = aurora_common::proto::normalize_code(&code_input);
        if code.is_err() {
            self.connect_error = Some("会话码应为 9 位数字".into());
            return;
        }
        self.settings.clamp();
        self.disconnect();
        let config = ControllerConfig {
            relay_url: self.settings.relay_url.clone(),
            code: code.expect("validated"),
            password: password_input,
            client_name: self.settings.display_name.clone(),
            quality: self.settings.quality,
            max_width: self.settings.max_width,
            target_fps: self.settings.target_fps,
            input_enabled: true,
            allow_clipboard: self.settings.allow_clipboard_text,
            allow_clipboard_image: self.settings.allow_clipboard_image,
            auto_reconnect: self.settings.auto_reconnect,
            download_dir: self
                .settings
                .allow_file_transfer
                .then(|| std::path::PathBuf::from(self.settings.file_download_dir.clone())),
            p2p_server: self.derive_p2p(),
            #[cfg(not(target_os = "android"))]
            prefer_nv12: self.wgpu_nv12_enabled,
            #[cfg(target_os = "android")]
            prefer_nv12: false,
        };
        let ctx = self.repaint_ctx.clone();
        self.session = Some(ControllerSession::connect_with_repaint(
            &self.runtime,
            config,
            move || {
                ctx.request_repaint();
            },
        ));
        self.status = ControllerStatus::Connecting;
        self.connect_started_at = Some(Instant::now());
        self.remote = RemoteView::default();
    }

    fn disconnect(&mut self) {
        self.connect_started_at = None;
        if let Some(mut session) = self.session.take() {
            session.stop();
        }
        self.background_runtime.clear_frame();
        self.password_input.zeroize();
        self.transport = None;
        self.route = None;
        self.last_pointer_sent = None;
        self.last_pointer_sent_at = None;
        self.pending_pointer_move = None;
        self.native_cursor.clear_cache();
        self.native_cursor_used_this_frame = false;
        self.native_cursor_used_prev_frame = false;
        if !matches!(self.status, ControllerStatus::Stopped(_)) {
            self.status = ControllerStatus::Stopped("已断开远程会话".into());
        }
    }

    fn enforce_connect_timeout(&mut self) {
        const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
        let busy = matches!(
            self.status,
            ControllerStatus::Connecting
                | ControllerStatus::WaitingPeer
                | ControllerStatus::Authenticating
                | ControllerStatus::Reconnecting { .. }
        );
        if !busy {
            return;
        }
        let Some(started) = self.connect_started_at else {
            return;
        };
        if started.elapsed() < CONNECT_TIMEOUT {
            return;
        }
        self.connect_started_at = None;
        self.disconnect();
        self.status = ControllerStatus::Stopped("连接超时，已断开远程会话".into());
        self.connect_error = Some("10 秒内未连接成功，已退出会话连接".into());
        self.push_notice("连接超时，已退出会话连接".into(), theme::warning());
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        // 一个处理批次可能同时包含关键帧和局部帧（两条传输路径到达
        // 顺序不保证）。关键帧重建整块画布，局部帧只更新一个区域：
        // 先选最新关键帧，再按序叠加其后的全部局部帧；漏掉任何一个
        // 局部帧都会让对应区域一直缺块到下一次关键帧。
        let mut best_full: Option<RemoteFrame> = None;
        let mut partials = Vec::new();
        let mut notices = Vec::new();
        let mut clipboard_notice = None;
        let mut events = Vec::new();
        if let Some(session) = self.session.as_mut() {
            while let Ok(event) = session.events.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            match event {
                ControllerEvent::Status(status) => {
                    if status.session_id() != self.status.session_id() {
                        best_full = None;
                        partials.clear();
                        self.background_runtime.clear_frame();
                    }
                    if matches!(
                        &status,
                        ControllerStatus::Connected { .. }
                            | ControllerStatus::AuthFailed(_)
                            | ControllerStatus::Stopped(_)
                    ) {
                        self.connect_started_at = None;
                    }
                    if let ControllerStatus::Connected { monitors, .. } = &status {
                        self.remote = RemoteView::default();
                        self.route = None;
                        self.last_pointer_sent = None;
                        self.last_pointer_sent_at = None;
                        self.pending_pointer_move = None;
                        self.native_cursor.clear_cache();
                        self.native_cursor_used_this_frame = false;
                        self.native_cursor_used_prev_frame = false;
                        self.pressed_mouse = [false; 3];
                        self.held_keys.clear();
                        self.last_modifiers = egui::Modifiers::default();
                        self.remote.remote_monitors = monitors.clone();
                        if let Some(first) = monitors.first() {
                            self.remote.command_monitor = first.id;
                        }
                    }
                    self.status = status;
                }
                ControllerEvent::Frame(frame) => {
                    if self.status.session_id() == Some(frame.session_id) {
                        if frame.is_full() {
                            if best_full
                                .as_ref()
                                .is_none_or(|current| frame.seq > current.seq)
                            {
                                best_full = Some(frame);
                            }
                        } else {
                            partials.push(frame);
                        }
                    }
                }
                ControllerEvent::FrameDecodeFailed(error) => {
                    self.remote.awaiting_keyframe = true;
                    self.remote.resync_due = true;
                    notices.push((error, theme::warning()));
                    ctx.request_repaint();
                }
                ControllerEvent::Cursor(cursor) => {
                    let prev = self.remote.cursor;
                    self.remote.cursor = Some(cursor);
                    let meta_changed = prev.is_none_or(|p| {
                        p.hash != cursor.hash
                            || p.visible != cursor.visible
                            || p.monitor_id != cursor.monitor_id
                    });
                    if meta_changed || !self.native_cursor_used_prev_frame {
                        ctx.request_repaint();
                    }
                }
                ControllerEvent::CursorShape(shape) => {
                    self.remote.cursor_shape_req = None;
                    if !self.remote.cursor_shapes.contains_key(&shape.hash) {
                        if let Ok(dynamic) = image::load_from_memory(&shape.png) {
                            let rgba = dynamic.to_rgba8();
                            self.remote.cursor_shapes.insert(
                                shape.hash,
                                CursorSprite {
                                    width: shape.width,
                                    height: shape.height,
                                    hotspot_x: shape.hotspot_x,
                                    hotspot_y: shape.hotspot_y,
                                    rgba: rgba.into_raw(),
                                    texture: None,
                                },
                            );
                        }
                    }
                    ctx.request_repaint();
                }
                ControllerEvent::PlainVideoEnabled => {}
                ControllerEvent::Latency(ms) => {
                    self.remote.latency_ms = Some(ms);
                }
                ControllerEvent::Notice(level, text) => {
                    let color = match level {
                        aurora_common::proto::NoticeLevel::Info => theme::accent(),
                        aurora_common::proto::NoticeLevel::Warning => theme::warning(),
                        aurora_common::proto::NoticeLevel::Error => theme::danger(),
                    };
                    notices.push((text, color));
                }
                ControllerEvent::SecureDesktop {
                    active,
                    interactive,
                    reason,
                } => {
                    if active != self.remote.secure_desktop
                        || interactive != self.remote.secure_interactive
                    {
                        if active && interactive {
                            notices.push((
                                "已接入 Windows 安全桌面，画面与键鼠可正常操作。".into(),
                                theme::success(),
                            ));
                        } else if active {
                            if !reason.is_empty() && !reason.starts_with("正在") {
                                notices.push((reason.clone(), theme::warning()));
                            }
                        } else {
                            notices.push((
                                "已返回常规桌面，正在恢复远程画面。".into(),
                                theme::success(),
                            ));
                        }
                    }
                    self.remote.secure_desktop = active;
                    self.remote.secure_interactive = active && interactive;
                    self.remote.secure_reason = reason;
                    if active {
                        self.held_keys.clear();
                        self.pressed_mouse = [false; 3];
                        self.last_pointer_sent = None;
                        self.last_pointer_sent_at = None;
                        self.pending_pointer_move = None;
                        self.native_cursor.clear_active();
                    } else {
                        // 清除安全桌面期间的 hash=0 光标占位，避免退出后误请求形态 0。
                        if self.remote.cursor.is_some_and(|c| c.hash == 0) {
                            self.remote.cursor = None;
                        }
                        self.remote.awaiting_keyframe = true;
                        self.remote.resync_due = true;
                    }
                    ctx.request_repaint();
                }
                ControllerEvent::ClipboardText(text) => {
                    clipboard_notice =
                        Some(format!("对端剪贴板更新（{} 字符）", text.chars().count()));
                }
                ControllerEvent::Transport(stats) => {
                    self.transport = Some(stats);
                }
                ControllerEvent::Route(route) => {
                    self.route = Some(route);
                }
                ControllerEvent::FileOffer {
                    transfer_id,
                    name,
                    size,
                    ..
                } => {
                    if !self
                        .file_offers
                        .iter()
                        .any(|offer| offer.transfer_id == transfer_id)
                    {
                        self.file_offers.push(FileOfferView {
                            transfer_id,
                            name,
                            size,
                        });
                    }
                }
                ControllerEvent::FileProgress {
                    transfer_id,
                    direction,
                    name,
                    transferred,
                    total,
                } => {
                    self.upsert_file_transfer(
                        transfer_id,
                        direction,
                        name,
                        transferred,
                        total,
                        "传输中".into(),
                        None,
                    );
                }
                ControllerEvent::FileCompleted {
                    transfer_id,
                    direction,
                    name,
                    path,
                    ..
                } => {
                    self.upsert_file_transfer(
                        transfer_id,
                        direction,
                        name.clone(),
                        1,
                        1,
                        "已完成".into(),
                        Some(path.clone()),
                    );
                    self.file_offers
                        .retain(|offer| offer.transfer_id != transfer_id);
                    self.push_notice(
                        format!("文件传输完成: {name} → {}", path.display()),
                        theme::success(),
                    );
                }
                ControllerEvent::FileFailed {
                    transfer_id,
                    direction,
                    name,
                    error,
                } => {
                    self.upsert_file_transfer(
                        transfer_id,
                        direction,
                        name.clone(),
                        0,
                        1,
                        format!("失败: {error}"),
                        None,
                    );
                    self.file_offers
                        .retain(|offer| offer.transfer_id != transfer_id);
                    self.push_notice(format!("文件传输失败: {name} · {error}"), theme::danger());
                }
            }
        }
        for (text, color) in notices {
            self.push_notice(text, color);
        }
        if let Some(text) = clipboard_notice {
            self.push_notice(text, theme::text_mid());
        }
        let publish_web =
            self.background_config.web_ui_enabled && self.background_runtime.has_active_web_viewer();
        for (batch_index, mut frame) in select_batch_frames(best_full, partials)
            .into_iter()
            .enumerate()
        {
            if crate::service::controller_service::accepts_frame(self.remote.last_seq, frame.seq) {
                let full = frame.is_full();
                let canvas_size = [frame.frame_width as usize, frame.frame_height as usize];
                let needs_base = self.remote.canvas_size != Some(canvas_size);
                if !full
                    && !partial_patch_can_apply(
                        self.remote.last_seq,
                        frame.seq,
                        !needs_base && self.remote.has_picture(),
                        self.remote.awaiting_keyframe,
                    )
                {
                    // 缺失的局部帧会在完整关键帧重建保留画布前留下陈旧区域。
                    // 不要将此补丁应用到旧画布上：否则可能残留上一帧像素的残影，
                    // 并一直延续到后续每个补丁。
                    self.remote.awaiting_keyframe = true;
                    self.remote.resync_due = true;
                    self.remote.last_seq = frame.seq;
                    self.remote.displayed_monitor = Some(frame.monitor_id);
                    continue;
                }
                self.remote.awaiting_keyframe = false;
                self.remote.last_seq = frame.seq;
                self.remote.displayed_monitor = Some(frame.monitor_id);
                self.remote.size = canvas_size;
                self.remote.jpeg_bytes = frame.jpeg_bytes;
                if full {
                    if let Some(nv12_data) = frame.nv12.take() {
                        // GPU 直通 NV12 路径：原样保留各平面并释放旧的 RGBA 纹理。
                        self.remote.texture = None;
                        self.remote.canvas_size = Some(canvas_size);
                        self.remote.nv12 = Some(RemoteNv12Frame {
                            seq: frame.seq,
                            width: frame.frame_width,
                            height: frame.frame_height,
                            data: nv12_data.clone(),
                        });
                        if publish_web {
                            if let Ok(rgba) = crate::infrastructure::video::nv12_to_rgba(
                                &nv12_data,
                                frame.frame_width,
                                frame.frame_height,
                            ) {
                                self.remote.last_browser_publish = Some(Instant::now());
                                self.background_runtime.publish_frame(FramePacket {
                                    session_id: frame.session_id,
                                    seq: frame.seq,
                                    width: frame.frame_width,
                                    height: frame.frame_height,
                                    image: FrameImage::Rgba(std::sync::Arc::new(rgba)),
                                });
                            }
                        }
                    } else {
                        self.remote.nv12 = None;
                        // H.264 整帧直接上传 GPU 纹理，避免 4K 每帧拷贝 33MB 到 retained canvas；
                        // 仅在启用且存在活跃本地 Web UI 查看者时发布帧副本。
                        let is_h264 = matches!(frame.codec, aurora_common::proto::Codec::H264);
                        let image = if is_h264 {
                            self.remote.canvas_size = Some(canvas_size);
                            egui::ColorImage::from_rgba_premultiplied(canvas_size, &frame.rgba)
                        } else {
                            self.remote.canvas = std::mem::take(&mut frame.rgba);
                            self.remote.canvas_size = Some(canvas_size);
                            egui::ColorImage::from_rgba_premultiplied(
                                canvas_size,
                                &self.remote.canvas,
                            )
                        };
                        if let Some(texture) = self.remote.texture.as_mut() {
                            texture.set(image, egui::TextureOptions::LINEAR);
                        } else {
                            self.remote.texture = Some(ctx.load_texture(
                                "remote-frame",
                                image,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                    }
                } else if let Some(texture) = self.remote.texture.as_mut() {
                    let applied = blit_rgba(
                        &mut self.remote.canvas,
                        canvas_size,
                        frame.x,
                        frame.y,
                        frame.width,
                        frame.height,
                        &frame.rgba,
                    );
                    if !applied {
                        // 局部补丁与保留画布尺寸不匹配：
                        // 基准画布已失步，请求被控端重新同步。
                        self.remote.awaiting_keyframe = true;
                        self.remote.resync_due = true;
                    } else {
                        // JPEG 的 alpha 恒为 255；使用预乘模式可跳过逐像素除法。
                        let patch = egui::ColorImage::from_rgba_premultiplied(
                            [frame.width as usize, frame.height as usize],
                            &frame.rgba,
                        );
                        texture.set_partial(
                            [frame.x as usize, frame.y as usize],
                            patch,
                            egui::TextureOptions::LINEAR,
                        );
                        // 本机回环浏览器 UI 仅绘制完整帧，因此也需要将新合成的画布
                        // 同步过去（已节流：按需在每次轮询时重新编码）。
                        if publish_web {
                            let now = Instant::now();
                            let due = self
                                .remote
                                .last_browser_publish
                                .map(|at| now.duration_since(at) >= Duration::from_millis(40))
                                .unwrap_or(true)
                                // 同批里的"关键帧后局部帧"必须立即同步，
                                // 否则浏览器画面会停在关键帧那一刻。
                                || batch_index > 0;
                            if due {
                                self.remote.last_browser_publish = Some(now);
                                self.background_runtime.publish_frame(FramePacket {
                                    session_id: frame.session_id,
                                    seq: frame.seq,
                                    width: frame.frame_width,
                                    height: frame.frame_height,
                                    image: FrameImage::Rgba(std::sync::Arc::new(
                                        self.remote.canvas.clone(),
                                    )),
                                });
                            }
                        }
                    }
                }
                if let Some(previous) = self.remote.last_frame_at {
                    let delta = frame.received_at.duration_since(previous).as_secs_f32();
                    if delta > 0.001 {
                        let instant = 1.0 / delta;
                        self.remote.fps_estimate = self.remote.fps_estimate * 0.8 + instant * 0.2;
                    }
                }
                self.remote.bandwidth_kbps =
                    self.remote.jpeg_bytes as f32 * 8.0 * self.remote.fps_estimate / 1000.0;
                self.remote.last_frame_at = Some(frame.received_at);
                // 本轮纹理已更新：立即触发重绘，使最新画面无需等待周期性 HUD
                // 定时器即可上屏。
                ctx.request_repaint();
                if full && publish_web && self.remote.nv12.is_none() {
                    self.remote.last_browser_publish = Some(Instant::now());
                    self.background_runtime.publish_frame(FramePacket {
                        session_id: frame.session_id,
                        seq: frame.seq,
                        width: frame.frame_width,
                        height: frame.frame_height,
                        image: match frame.codec {
                            aurora_common::proto::Codec::Jpeg => {
                                FrameImage::Jpeg(Bytes::from(std::mem::take(&mut frame.jpeg)))
                            }
                            aurora_common::proto::Codec::H264 => FrameImage::Rgba(std::sync::Arc::new(
                                std::mem::take(&mut frame.rgba),
                            )),
                        },
                    });
                }
            }
        }
        // 丢帧自愈：通过新关键帧请求（限速）修复保留画布，并拉取未知的
        // 光标字形。
        let now = Instant::now();
        if self.status.is_live() && !self.remote.secure_desktop {
            let need_initial = self.remote.resync_due
                && self
                    .remote
                    .resync_requested_at
                    .map(|at| now.duration_since(at) >= Duration::from_secs(1))
                    .unwrap_or(true);
            let need_retry = self.remote.awaiting_keyframe
                && self
                    .remote
                    .resync_requested_at
                    .is_some_and(|at| now.duration_since(at) >= Duration::from_secs(2));
            if (need_initial || need_retry) && self.command(ControllerCommand::RequestKeyframe) {
                self.remote.resync_requested_at = Some(now);
                self.remote.awaiting_keyframe = true;
                self.remote.resync_due = false;
            }
        }
        if let Some(cursor) = self.remote.cursor {
            if cursor_shape_request_needed(
                cursor,
                &self.remote.cursor_shapes,
                self.remote.cursor_shape_req,
                now,
            ) && self.command(ControllerCommand::RequestCursorShape { hash: cursor.hash })
            {
                self.remote.cursor_shape_req = Some((cursor.hash, now));
            }
        }
    }

    /// 解析当前最佳可用的光标形态哈希（优先精确匹配，其次回退到最近已知值）。
    fn choose_cursor_shape(&self, cursor: CursorState) -> (Option<u64>, bool) {
        let exact_hash = (cursor.hash != 0 && self.remote.cursor_shapes.contains_key(&cursor.hash))
            .then_some(cursor.hash);
        let fallback_hash = self
            .remote
            .last_cursor_shape_hash
            .filter(|hash| self.remote.cursor_shapes.contains_key(hash));
        (exact_hash.or(fallback_hash), exact_hash.is_some())
    }

    fn cursor_physical_size(&self, monitor_id: u32) -> (f32, f32) {
        let [frame_w, frame_h] = self.remote.size;
        let monitor = self
            .remote
            .remote_monitors
            .iter()
            .find(|monitor| monitor.id == monitor_id)
            .copied();
        match monitor {
            Some(monitor) if monitor.width > 0 && monitor.height > 0 => {
                (monitor.width as f32, monitor.height as f32)
            }
            _ => (frame_w as f32, frame_h as f32),
        }
    }

    fn paint_remote_picture(&self, ui: &egui::Ui, canvas: Rect, allow_upscale: bool) -> Option<Rect> {
        let size = self.remote.picture_size()?;
        if size.x <= 0.0 || size.y <= 0.0 {
            return None;
        }
        let fit = (canvas.width() / size.x).min(canvas.height() / size.y);
        let scale = if allow_upscale { fit } else { fit.min(1.0) };
        let display = size * scale;
        let rect = Rect::from_center_size(canvas.center(), display);
        #[cfg(not(target_os = "android"))]
        if self.wgpu_nv12_enabled {
            if let Some(nv12) = &self.remote.nv12 {
                let callback = eframe::egui_wgpu::Callback::new_paint_callback(
                    rect,
                    crate::infrastructure::video::gpu_renderer::Nv12PaintCallback {
                        seq: nv12.seq,
                        width: nv12.width,
                        height: nv12.height,
                        data: nv12.data.clone(),
                    },
                );
                ui.painter().add(callback);
                return Some(rect);
            }
        }
        if let Some(texture) = &self.remote.texture {
            ui.painter().image(
                texture.id(),
                rect,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            return Some(rect);
        }
        None
    }

    fn current_cursor_mode(&self, in_active_picture: bool) -> RemoteCursorMode {
        let has_remote_cursor_meta = self.remote.cursor.is_some();
        let remote_cursor_visible = self.remote.cursor.is_some_and(|c| c.visible);
        resolve_remote_cursor_mode(
            self.status.is_live(),
            self.remote.has_picture(),
            in_active_picture,
            self.remote.secure_desktop,
            self.remote.secure_interactive,
            has_remote_cursor_meta,
            remote_cursor_visible,
            self.native_cursor.is_supported(),
        )
    }

    /// 在 HUD 控件后方绘制软件光标叠加层：
    /// - `LocalTrackedSprite`（非 Windows 回退）：在本地实时 `pointer_pos` 处绘制。
    /// - `PassiveRemote`：指针位于画面外时，在被控端最近上报的位置处绘制。
    /// - `NativeHardware` / `HiddenByHost` / `BurnedIn`：不绘制任何叠加光标。
    fn paint_remote_cursor_layer(
        &mut self,
        ui: &egui::Ui,
        image_rect: Rect,
        pointer_pos: Option<egui::Pos2>,
        mode: RemoteCursorMode,
    ) {
        if self.remote.secure_desktop {
            return;
        }
        let [frame_w, frame_h] = self.remote.size;
        if frame_w == 0 || frame_h == 0 || image_rect.width() <= 0.0 || image_rect.height() <= 0.0 {
            return;
        }
        let Some(cursor) = self.remote.cursor else {
            return;
        };
        match mode {
            RemoteCursorMode::LocalTrackedSprite => {
                if let Some(hotspot) = pointer_pos {
                    self.paint_cursor_sprite_at(ui, cursor, image_rect, hotspot, true);
                }
            }
            RemoteCursorMode::PassiveRemote => {
                if !cursor.visible || self.remote.displayed_monitor != Some(cursor.monitor_id) {
                    return;
                }
                let monitor = self
                    .remote
                    .remote_monitors
                    .iter()
                    .find(|monitor| monitor.id == cursor.monitor_id)
                    .copied();
                if let Some(hotspot) =
                    remote_cursor_screen_pos(cursor, monitor, self.remote.size, image_rect)
                {
                    self.paint_cursor_sprite_at(ui, cursor, image_rect, hotspot, false);
                }
            }
            RemoteCursorMode::NativeHardware
            | RemoteCursorMode::HiddenByHost
            | RemoteCursorMode::BurnedIn => {}
        }
    }

    fn paint_cursor_sprite_at(
        &mut self,
        ui: &egui::Ui,
        cursor: CursorState,
        image_rect: Rect,
        hotspot: egui::Pos2,
        show_fallback: bool,
    ) {
        let (physical_w, physical_h) = self.cursor_physical_size(cursor.monitor_id);
        let (chosen_hash, is_exact) = self.choose_cursor_shape(cursor);
        if let Some(shape_hash) = chosen_hash {
            if let Some(sprite) = self.remote.cursor_shapes.get_mut(&shape_hash) {
                if sprite.texture.is_none() {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [sprite.width as usize, sprite.height as usize],
                        &sprite.rgba,
                    );
                    sprite.texture = Some(ui.ctx().load_texture(
                        format!("remote-cursor-{shape_hash}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                let sprite_rect = remote_cursor_sprite_rect(
                    hotspot,
                    sprite.width,
                    sprite.height,
                    sprite.hotspot_x,
                    sprite.hotspot_y,
                    physical_w,
                    physical_h,
                    image_rect,
                );
                if let Some(texture) = &sprite.texture {
                    ui.painter().image(
                        texture.id(),
                        sprite_rect,
                        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    if is_exact {
                        self.remote.last_cursor_shape_hash = Some(shape_hash);
                    }
                    return;
                }
            }
        }
        if show_fallback {
            paint_fallback_cursor(ui.painter(), hotspot);
        }
    }

    /// 在 HUD 控件有机会设置自身悬停光标（如 `PointingHand`）之后，
    /// 再应用系统硬件光标形态与 egui 光标图标。
    fn apply_remote_cursor_icon(
        &mut self,
        ctx: &egui::Context,
        image_rect: Rect,
        mode: RemoteCursorMode,
        canvas_hovered: bool,
    ) {
        match mode {
            RemoteCursorMode::NativeHardware => {
                let applied = if let Some(cursor) = self.remote.cursor {
                    let (physical_w, physical_h) = self.cursor_physical_size(cursor.monitor_id);
                    let ppp = ctx.pixels_per_point();
                    let scale_x = image_rect.width() * ppp / physical_w.max(1.0);
                    let scale_y = image_rect.height() * ppp / physical_h.max(1.0);
                    let (chosen_hash, is_exact) = self.choose_cursor_shape(cursor);
                    if let Some(shape_hash) = chosen_hash {
                        if let Some(sprite) = self.remote.cursor_shapes.get(&shape_hash) {
                            let ok = self.native_cursor.set_shape(
                                shape_hash,
                                &sprite.rgba,
                                sprite.width,
                                sprite.height,
                                sprite.hotspot_x,
                                sprite.hotspot_y,
                                scale_x,
                                scale_y,
                            );
                            if ok && is_exact {
                                self.remote.last_cursor_shape_hash = Some(shape_hash);
                            }
                            ok
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };
                if applied {
                    self.native_cursor_used_this_frame = true;
                } else {
                    self.native_cursor.clear_active();
                }
                ctx.set_cursor_icon(egui::CursorIcon::Default);
            }
            RemoteCursorMode::LocalTrackedSprite
            | RemoteCursorMode::HiddenByHost
            | RemoteCursorMode::BurnedIn => {
                self.native_cursor.clear_active();
                ctx.set_cursor_icon(egui::CursorIcon::None);
            }
            RemoteCursorMode::PassiveRemote => {
                self.native_cursor.clear_active();
                if canvas_hovered {
                    ctx.set_cursor_icon(egui::CursorIcon::Default);
                }
            }
        }
    }

    fn push_notice(&mut self, text: String, color: Color32) {
        self.notice_seq = self.notice_seq.wrapping_add(1);
        self.notices.push(NoticeView {
            id: self.notice_seq,
            at: Instant::now(),
            text,
            color,
        });
        if self.notices.len() > 6 {
            self.notices.remove(0);
        }
    }

    fn upsert_file_transfer(
        &mut self,
        transfer_id: u32,
        direction: FileDirection,
        name: String,
        transferred: u64,
        total: u64,
        status: String,
        path: Option<std::path::PathBuf>,
    ) {
        if let Some(existing) = self
            .file_transfers
            .iter_mut()
            .find(|transfer| transfer.transfer_id == transfer_id && transfer.direction == direction)
        {
            existing.transferred = transferred;
            existing.total = total;
            existing.status = status;
            if path.is_some() {
                existing.path = path;
            }
        } else {
            self.file_transfers.push(FileTransferView {
                transfer_id,
                direction,
                name,
                transferred,
                total,
                status,
                path,
            });
        }
        if self.file_transfers.len() > 12 {
            self.file_transfers.remove(0);
        }
    }

    fn current_monitor(&self) -> Option<aurora_common::proto::MonitorInfo> {
        self.remote
            .remote_monitors
            .iter()
            .find(|monitor| monitor.id == self.remote.command_monitor)
            .copied()
            .or_else(|| self.remote.remote_monitors.first().copied())
    }

    fn displayed_monitor(&self) -> Option<aurora_common::proto::MonitorInfo> {
        self.remote
            .remote_monitors
            .iter()
            .find(|monitor| Some(monitor.id) == self.remote.displayed_monitor)
            .copied()
    }

    fn handle_input(&mut self, ctx: &egui::Context, image_rect: Rect, blocked: &[Rect]) {
        if self.remote.secure_desktop && !self.remote.secure_interactive {
            return;
        }
        if !self.status.is_live() {
            return;
        }
        let Some(monitor) = self.displayed_monitor() else {
            return;
        };
        let modifiers = ctx.input(|input| input.modifiers);
        let modifier_events = modifier_events(self.last_modifiers, modifiers);
        // 本地文本框可能在修饰键按下与松开之间抢占键盘焦点；若丢弃
        // 该松开事件，会导致被控端的 Ctrl/Shift/Alt 卡死在按下状态。
        // 因此所有松开事件始终透传。
        let wants_local_keyboard = ctx.wants_keyboard_input();
        for event in modifier_events {
            if !wants_local_keyboard || matches!(event, KeyEvent::Up { .. }) {
                self.send_key(event);
            }
        }
        self.last_modifiers = modifiers;

        let (pointer, scroll, mouse_events) = ctx.input(|input| {
            let mouse_events = input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        ..
                    } => Some((*pos, *button, *pressed)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            (
                input.pointer.hover_pos(),
                input.smooth_scroll_delta,
                mouse_events,
            )
        });
        let contains =
            |pos| image_rect.contains(pos) && !blocked.iter().any(|rect| rect.contains(pos));
        let normalize = |pos: egui::Pos2| {
            (
                ((pos.x - image_rect.left()) / image_rect.width()).clamp(0.0, 1.0) as f64,
                ((pos.y - image_rect.top()) / image_rect.height()).clamp(0.0, 1.0) as f64,
            )
        };
        let pointer_in_image = pointer.filter(|pos| image_rect.contains(*pos));
        let hovered = pointer.filter(|&pos| contains(pos)).map(normalize);
        for (pos, button, pressed) in mouse_events {
            let (index, button) = match button {
                egui::PointerButton::Primary => (0, MouseButton::Left),
                egui::PointerButton::Secondary => (1, MouseButton::Right),
                egui::PointerButton::Middle => (2, MouseButton::Middle),
                _ => continue,
            };
            let action = match pressed {
                true if contains(pos) => MouseEventKind::Down,
                false if self.pressed_mouse[index] => MouseEventKind::Up,
                _ => continue,
            };
            if contains(pos) {
                let (x, y) = normalize(pos);
                if self.try_command(ControllerCommand::MouseButtonAt {
                    monitor_id: monitor.id,
                    x,
                    y,
                    button,
                    action,
                }) {
                    self.last_pointer_sent = Some((monitor.id, x, y));
                    self.last_pointer_sent_at = Some(Instant::now());
                    self.pending_pointer_move = None;
                    self.pressed_mouse[index] = pressed;
                }
            } else if !pressed {
                // 画面外的鼠标释放不能把远端光标拉到画面边缘；改为原地释放。
                if self.try_command(ControllerCommand::MouseButton { button, action }) {
                    self.pressed_mouse[index] = false;
                }
            }
        }
        // 自愈机制：egui 维护权威的按键状态。指针捕获在窗口外结束时会发出
        // PointerGone 而没有释放事件，且命令队列可能丢弃单个事件；
        // 通过对账修正任意不一致，避免远端按键卡死。
        let (press_origin, buttons_down) = ctx.input(|input| {
            (
                input.pointer.press_origin(),
                [
                    input.pointer.button_down(egui::PointerButton::Primary),
                    input.pointer.button_down(egui::PointerButton::Secondary),
                    input.pointer.button_down(egui::PointerButton::Middle),
                ],
            )
        });
        for (index, down) in buttons_down.into_iter().enumerate() {
            if down == self.pressed_mouse[index] {
                continue;
            }
            let button = [MouseButton::Left, MouseButton::Right, MouseButton::Middle][index];
            let action = if down {
                MouseEventKind::Down
            } else {
                MouseEventKind::Up
            };
            if down {
                // 仅补发确实起始于远端画面内的漏掉按下事件；从控件拖入不应触发点击。
                let Some((x, y)) = press_origin.filter(|pos| contains(*pos)).map(normalize) else {
                    continue;
                };
                if self.try_command(ControllerCommand::MouseButtonAt {
                    monitor_id: monitor.id,
                    x,
                    y,
                    button,
                    action,
                }) {
                    self.last_pointer_sent = Some((monitor.id, x, y));
                    self.last_pointer_sent_at = Some(Instant::now());
                    self.pending_pointer_move = None;
                    self.pressed_mouse[index] = true;
                }
            } else if self.try_command(ControllerCommand::MouseButton { button, action }) {
                self.pressed_mouse[index] = false;
            }
        }

        #[cfg(windows)]
        {
            // egui 0.31 在 PointerGone 时会清空指针位置，但保留按键状态且不会
            // 合成释放事件，导致窗口外释放的按键可能永远卡在按下状态。向 Windows
            // 查询物理按键状态，并释放所有实际已松开的按键。
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
            const BUTTONS: [(i32, usize); 3] = [(0x01, 0), (0x02, 1), (0x04, 2)]; // 左键 / 右键 / 中键（VK_LBUTTON / VK_RBUTTON / VK_MBUTTON）
            for (vk, index) in BUTTONS {
                if !self.pressed_mouse[index] {
                    continue;
                }
                let physically_down = unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0;
                if physically_down {
                    continue;
                }
                if self.try_command(ControllerCommand::MouseButton {
                    button: [MouseButton::Left, MouseButton::Right, MouseButton::Middle][index],
                    action: MouseEventKind::Up,
                }) {
                    self.pressed_mouse[index] = false;
                }
            }
        }
        let now = Instant::now();
        if let Some((x, y)) = hovered {
            if self.last_pointer_sent != Some((monitor.id, x, y)) {
                match pointer_move_wait(self.last_pointer_sent_at, now, POINTER_SEND_INTERVAL) {
                    None => {
                        if self.try_command(ControllerCommand::PointerMove {
                            monitor_id: monitor.id,
                            x,
                            y,
                        }) {
                            self.last_pointer_sent = Some((monitor.id, x, y));
                            self.last_pointer_sent_at = Some(now);
                            self.pending_pointer_move = None;
                        }
                    }
                    Some(remaining) => {
                        self.pending_pointer_move = Some((monitor.id, x, y));
                        ctx.request_repaint_after(remaining);
                    }
                }
            }
        }
        if let Some((pending_monitor, px, py)) = self.pending_pointer_move {
            if self.last_pointer_sent == Some((pending_monitor, px, py)) {
                self.pending_pointer_move = None;
            } else {
                match pointer_move_wait(self.last_pointer_sent_at, now, POINTER_SEND_INTERVAL) {
                    None => {
                        if self.try_command(ControllerCommand::PointerMove {
                            monitor_id: pending_monitor,
                            x: px,
                            y: py,
                        }) {
                            self.last_pointer_sent = Some((pending_monitor, px, py));
                            self.last_pointer_sent_at = Some(now);
                            self.pending_pointer_move = None;
                        }
                    }
                    Some(remaining) => {
                        ctx.request_repaint_after(remaining);
                    }
                }
            }
        }

        if hovered.is_some() && scroll != Vec2::ZERO {
            if let Some((pending_monitor, px, py)) = self.pending_pointer_move.take() {
                if self.try_command(ControllerCommand::PointerMove {
                    monitor_id: pending_monitor,
                    x: px,
                    y: py,
                }) {
                    self.last_pointer_sent = Some((pending_monitor, px, py));
                    self.last_pointer_sent_at = Some(now);
                }
            }
            let horizontal = (-scroll.x / 40.0).round() as i32;
            let vertical = (-scroll.y / 40.0).round() as i32;
            if horizontal != 0 || vertical != 0 {
                self.command(ControllerCommand::Wheel {
                    horizontal,
                    vertical,
                });
            }
        }

        let wants_remote_keys = pointer_in_image.is_some() && !ctx.wants_keyboard_input();
        let mut key_events = Vec::new();
        ctx.input(|input| {
            for event in &input.events {
                match event {
                    egui::Event::Text(text)
                        if !text.is_empty() && !shortcut_modifier_active(modifiers) =>
                    {
                        if wants_remote_keys {
                            key_events.push(KeyEvent::Text { text: text.clone() });
                        }
                    }
                    egui::Event::Key {
                        key,
                        pressed,
                        repeat,
                        ..
                    } => {
                        if *repeat {
                            continue;
                        }
                        if let Some(event) = key_event_from_key(*key, *pressed, modifiers) {
                            if *pressed {
                                if !wants_remote_keys {
                                    continue;
                                }
                                self.held_keys.insert(*key);
                            } else if !self.held_keys.remove(key) {
                                continue;
                            }
                            key_events.push(event);
                        }
                    }
                    _ => {}
                }
            }
        });
        for event in key_events {
            self.send_key(event);
        }
    }

    fn send_key(&mut self, event: aurora_common::proto::KeyEvent) {
        self.command(ControllerCommand::Key(event));
    }

    fn command(&mut self, command: ControllerCommand) -> bool {
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.try_command(command))
        {
            true
        } else {
            log::debug!("controller command queue is full");
            false
        }
    }

    fn try_command(&self, command: ControllerCommand) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.try_command(command))
    }

    fn schedule_save(&mut self) {
        self.settings_dirty_since = Some(Instant::now());
    }

    fn sync_quality(&mut self) {
        self.settings.clamp();
        self.command(ControllerCommand::SetQuality(aurora_common::proto::QualityUpdate {
            quality: self.settings.quality,
            max_width: self.settings.max_width,
            target_fps: self.settings.target_fps,
            monitor_id: self
                .remote
                .remote_monitors
                .first()
                .map(|monitor| monitor.id),
        }));
    }

    fn sync_background_runtime(&mut self) {
        let config = BackgroundConfig::from_settings(&self.settings);
        if config != self.background_config {
            self.background_runtime.apply(config.clone());
            self.background_config = config;
        }
    }

    fn save_settings_now(&mut self) {
        let old_relay = self.settings.relay_url.clone();
        self.settings.clamp();
        self.settings.normalize_relay_host();
        self.settings.save();
        self.settings_dirty_since = None;
        self.sync_background_runtime();
        if self.settings.relay_url != old_relay {
            self.restart_relay_health();
        }
    }

    fn native_window_visible(&self) -> bool {
        if self.window_hidden {
            false
        } else if self.window_hwnd.is_some() {
            background::is_native_window_visible(self.window_hwnd)
                && !background::is_native_window_minimized(self.window_hwnd)
        } else {
            true
        }
    }

    /// 实时状态栏的紧凑路由摘要：当前活跃地址族及其 RTT，
    /// 若已探测到备选地址族则一并展示。
    fn route_label(&self) -> Option<String> {
        let route = self.route.as_ref()?;
        match (route.rtt_ms, route.alt_rtt_ms) {
            (Some(current), Some(alt)) => Some(format!(
                "{} {current}ms · 备用 {} {alt}ms",
                route.family, route.alt_family
            )),
            (Some(current), None) => Some(format!("{} {current}ms", route.family)),
            (None, Some(alt)) => Some(format!(
                "{} · 备用 {} {alt}ms",
                route.family, route.alt_family
            )),
            (None, None) => Some(route.family.clone()),
        }
    }

    fn sync_window_state(&mut self) {
        let Some(hidden_since) = self.window_hidden_since else {
            return;
        };
        if hidden_since.elapsed() < Duration::from_millis(400) {
            return;
        }
        if self.window_hwnd.is_some()
            && background::is_native_window_visible(self.window_hwnd)
            && !background::is_native_window_minimized(self.window_hwnd)
        {
            background::set_native_taskbar_visibility(self.window_hwnd, true);
            self.window_hidden = false;
            self.window_hidden_since = None;
        }
    }

    /// 让窗口适配当前显示器：首帧与跨屏拖动时把初始尺寸和最小尺寸
    /// 同时收紧到显示器可用范围内，避免高 DPI 小屏上窗口超出屏幕。
    #[cfg(not(target_os = "android"))]
    fn fit_window_to_monitor(&mut self, ctx: &egui::Context) {
        if self.remote_fullscreen || self.quit_requested {
            return;
        }
        let Some(monitor) = ctx.input(|input| input.viewport().monitor_size) else {
            return;
        };
        if monitor.x < 120.0 || monitor.y < 120.0 {
            return;
        }
        let changed = self.monitor_size != Some(monitor);
        self.monitor_size = Some(monitor);
        if self.window_fit_done && !changed {
            return;
        }
        self.window_fit_done = true;
        // `monitor_size` 不含任务栏等系统占用，预留边距后作为可用工作区。
        let work = (monitor - Vec2::new(0.0, 48.0)).at_least(Vec2::new(480.0, 320.0));
        let min = Vec2::new(560.0, 420.0).min(work);
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min));
        // 只有当当前窗口确实超出该显示器工作区时才收缩；用户保存的
        // 窗口尺寸只要放得下就保留，不每次启动强制回默认尺寸。
        let overflows = ctx
            .input(|input| input.viewport().inner_rect)
            .map(|rect| rect.width() > work.x || rect.height() > work.y)
            .unwrap_or(true);
        if changed && overflows {
            let target = Vec2::new(1100.0, 700.0).min(work);
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target));
        }
    }

    fn show_native_window(&mut self, ctx: &egui::Context) {
        background::set_native_taskbar_visibility(self.window_hwnd, true);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.window_hidden = false;
        self.window_hidden_since = None;
        log::debug!("native window show requested");
    }

    fn hide_native_window(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        background::set_native_taskbar_visibility(self.window_hwnd, false);
        self.window_hidden = true;
        self.window_hidden_since = Some(Instant::now());
        log::debug!("native window hide requested");
    }

    fn toggle_native_window(&mut self, ctx: &egui::Context) {
        let actual_visible = if self.window_hwnd.is_some() {
            background::is_native_window_visible(self.window_hwnd)
                && !background::is_native_window_minimized(self.window_hwnd)
        } else {
            !self.window_hidden
        };
        if actual_visible {
            self.hide_native_window(ctx);
        } else {
            self.show_native_window(ctx);
        }
    }

    /// 进入或退出沉浸式远程控制。原生窗口将切换为真实全屏，并隐藏应用
    /// 外框，使远端画布占满屏幕的每一个像素。
    fn set_remote_fullscreen(&mut self, ctx: &egui::Context, enabled: bool) {
        if self.remote_fullscreen == enabled {
            return;
        }
        self.remote_fullscreen = enabled;
        if enabled && self.window_hidden {
            self.show_native_window(ctx);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(enabled));
        ctx.request_repaint();
        log::debug!("remote fullscreen toggled: {enabled}");
    }

    fn toggle_remote_fullscreen(&mut self, ctx: &egui::Context) {
        self.set_remote_fullscreen(ctx, !self.remote_fullscreen);
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if self.quit_requested || !ctx.input(|input| input.viewport().close_requested()) {
            return;
        }
        // 绝不允许关闭窗口时静默终止会话。启用后台模式时改为隐藏窗口；
        // 否则向用户弹出显式退出确认。关闭浏览器标签页与原生进程无关，
        // 完全由浏览器自行处理。
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        if self.settings.run_in_background {
            self.hide_native_window(ctx);
        } else {
            self.quit_confirm_open = true;
        }
    }

    fn request_quit(&mut self, ctx: &egui::Context) {
        if self.quit_requested {
            return;
        }
        log::info!("Aurora Desk explicit quit requested");
        self.quit_requested = true;
        self.quit_confirm_open = false;
        self.settings.clamp();
        self.settings.save();
        self.disconnect();
        #[cfg(not(target_os = "android"))]
        self.stop_host();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn open_browser_ui(&mut self) {
        let status = self.background_runtime.status();
        if let Some(url) = status.web_ui_url {
            if let Err(err) = background::open_url(&url) {
                self.push_notice(format!("无法打开浏览器 UI：{err}"), theme::danger());
            }
            return;
        }
        let reason = status
            .web_ui_error
            .unwrap_or_else(|| "浏览器 UI 已关闭，请先在后台设置中启用。".into());
        self.push_notice(reason, theme::warning());
    }

    fn apply_browser_settings(&mut self, value: serde_json::Value) {
        let old_relay = self.settings.relay_url.clone();
        match serde_json::from_value::<Settings>(value) {
            Ok(mut settings) => {
                settings.clamp();
                settings.normalize_relay_host();
                self.settings = settings;
                self.settings_dirty_since = None;
                self.settings.save();
                self.sync_background_runtime();
                self.sync_quality();
                self.push_notice("浏览器 UI 设置已保存并生效".into(), theme::success());
                if self.settings.relay_url != old_relay {
                    self.restart_relay_health();
                }
            }
            Err(err) => {
                self.push_notice(format!("浏览器 UI 设置无效：{err}"), theme::danger());
            }
        }
    }

    fn drain_background_commands(&mut self, ctx: &egui::Context) {
        let commands = self.background_runtime.take_commands();
        if commands.is_empty() {
            return;
        }
        for command in commands {
            log::debug!("background command: {}", ui_command_name(&command));
            self.handle_ui_command(ctx, command);
            if self.quit_requested {
                break;
            }
        }
        if !self.quit_requested {
            self.publish_ui_snapshot(true);
        }
    }

    #[cfg(not(target_os = "android"))]
    fn poll_tray_events(&mut self, ctx: &egui::Context) {
        let Some(tray) = self.tray.as_ref() else {
            return;
        };
        let mut actions = Vec::new();
        loop {
            match tray.try_recv() {
                Some(action) => actions.push(action),
                None => break,
            }
        }
        for action in actions {
            self.handle_tray_action(ctx, action);
        }
    }

    #[cfg(not(target_os = "android"))]
    fn handle_tray_action(&mut self, ctx: &egui::Context, action: crate::controller::background::tray::TrayAction) {
        match action {
            crate::controller::background::tray::TrayAction::ShowWindow => self.show_native_window(ctx),
            crate::controller::background::tray::TrayAction::HideWindow => self.hide_native_window(ctx),
            crate::controller::background::tray::TrayAction::ToggleWindow => self.toggle_native_window(ctx),
            crate::controller::background::tray::TrayAction::ShareStart => {
                self.show_native_window(ctx);
                // 被控端始终运行，尝试重新启动（如果因权限等原因停止了）
                if !self.share_running {
                    self.start_host();
                }
                self.page = Page::Connect;
            }
            crate::controller::background::tray::TrayAction::ShareStop => {
                // 被控端始终运行，托盘停止操作无效
                self.push_notice(
                    "被控端始终运行，关闭程序才会停止共享。".into(),
                    theme::warning(),
                );
            }
            crate::controller::background::tray::TrayAction::ShareRegenerate => {
                // 共享始终运行，重新生成会话码
                if self.regenerate_share_code() {
                    self.push_notice("托盘：已生成新会话码".into(), theme::accent());
                }
            }
            crate::controller::background::tray::TrayAction::Quit => {
                self.show_native_window(ctx);
                self.request_quit(ctx);
            }
        }
    }

    fn handle_ui_command(&mut self, ctx: &egui::Context, command: UiCommand) {
        match command {
            UiCommand::ShowWindow => self.show_native_window(ctx),
            UiCommand::HideWindow => self.hide_native_window(ctx),
            UiCommand::ToggleWindow => self.toggle_native_window(ctx),
            UiCommand::Quit => self.request_quit(ctx),
            UiCommand::SaveSettings { settings } => self.apply_browser_settings(settings),
            UiCommand::ShareStart =>
            {
                #[cfg(not(target_os = "android"))]
                if !self.share_running {
                    self.start_host();
                }
            }
            UiCommand::ShareStop => {
                // 被控端始终运行，浏览器界面停止操作无效
                self.push_notice(
                    "被控端始终运行，关闭程序才会停止共享。".into(),
                    theme::warning(),
                );
            }
            UiCommand::ShareRegenerate => {
                // 共享始终运行，重新生成会话码
                self.regenerate_share_code();
            }
            UiCommand::Connect { code, password } => {
                let code = code.trim().to_string();
                self.code_input = code.clone();
                replace_secret(&mut self.password_input, password.clone());
                self.connect_with(&code, &password);
            }
            UiCommand::Disconnect => self.disconnect(),
            UiCommand::SelectMonitor { id } => self.select_monitor(id),
            UiCommand::RequestKeyframe => {
                self.command(ControllerCommand::RequestKeyframe);
            }
            UiCommand::PointerMove { x, y } => {
                if let Some(monitor) = self.displayed_monitor() {
                    self.command(ControllerCommand::PointerMove {
                        monitor_id: monitor.id,
                        x: x.clamp(0.0, 1.0),
                        y: y.clamp(0.0, 1.0),
                    });
                }
            }
            UiCommand::MouseButton {
                button,
                action,
                x,
                y,
            } => {
                if let (Some(button), Some(action)) =
                    (parse_mouse_button(&button), parse_mouse_action(&action))
                {
                    if let (Some(monitor), Some(x), Some(y)) = (self.displayed_monitor(), x, y) {
                        self.command(ControllerCommand::MouseButtonAt {
                            monitor_id: monitor.id,
                            x: x.clamp(0.0, 1.0),
                            y: y.clamp(0.0, 1.0),
                            button,
                            action,
                        });
                    } else {
                        self.command(ControllerCommand::MouseButton { button, action });
                    }
                }
            }
            UiCommand::Wheel {
                horizontal,
                vertical,
            } => {
                self.command(ControllerCommand::Wheel {
                    horizontal: horizontal.clamp(-20, 20),
                    vertical: vertical.clamp(-20, 20),
                });
            }
            UiCommand::Key { action, code } => {
                if code.is_empty() || code.len() > 32 {
                    return;
                }
                let event = match action.as_str() {
                    "down" => KeyEvent::Down { key: code },
                    "up" => KeyEvent::Up { key: code },
                    _ => return,
                };
                self.send_key(event);
            }
            UiCommand::TextInput { text } => {
                if !text.is_empty() && text.len() <= 64 * 1024 {
                    self.send_key(KeyEvent::Text { text });
                }
            }
        }
    }

    fn select_monitor(&mut self, monitor_id: u32) {
        if !self
            .remote
            .remote_monitors
            .iter()
            .any(|monitor| monitor.id == monitor_id)
        {
            return;
        }
        self.remote.command_monitor = monitor_id;
        self.command(ControllerCommand::SetQuality(QualityUpdate {
            quality: self.settings.quality,
            max_width: self.settings.max_width,
            target_fps: self.settings.target_fps,
            monitor_id: Some(monitor_id),
        }));
    }

    fn build_ui_snapshot(&self) -> UiSnapshot {
        let (host, os, status_error) = match &self.status {
            ControllerStatus::Connected { host, os, .. } => (host.clone(), os.clone(), None),
            ControllerStatus::AuthFailed(reason) => {
                (String::new(), String::new(), Some(reason.clone()))
            }
            ControllerStatus::Stopped(reason) if reason != "尚未连接" => {
                (String::new(), String::new(), Some(reason.clone()))
            }
            _ => (String::new(), String::new(), None),
        };
        #[cfg(not(target_os = "android"))]
        let (share_status, share_peer) = match &self.host_status {
            Some(HostStatus::Starting) => ("starting", String::new()),
            Some(HostStatus::WaitingPeer { .. }) => ("waiting_peer", String::new()),
            Some(HostStatus::Connected { peer }) => ("connected", peer.clone()),
            Some(HostStatus::Locked { .. }) => ("locked", String::new()),
            Some(HostStatus::Error(_)) => ("error", String::new()),
            Some(HostStatus::Stopped) => ("stopped", String::new()),
            None if self.share_running => ("starting", String::new()),
            None => ("stopped", String::new()),
        };
        #[cfg(target_os = "android")]
        let (share_status, share_peer) = ("unsupported", String::new());
        let monitors = self
            .remote
            .remote_monitors
            .iter()
            .map(|monitor| MonitorSnapshot {
                id: monitor.id,
                width: monitor.width,
                height: monitor.height,
            })
            .collect();
        let selected_monitor = if self.remote.command_monitor != 0 {
            self.remote.command_monitor
        } else {
            self.remote
                .remote_monitors
                .first()
                .map(|monitor| monitor.id)
                .unwrap_or(0)
        };
        let transport = self.transport.as_ref();
        let route = self.route.as_ref();
        let controller = ControllerSnapshot {
            status: self.status.label(),
            live: self.status.is_live(),
            session_id: self.status.session_id(),
            host,
            os,
            relay_family: route.map(|route| route.family.clone()),
            relay_remote: route.map(|route| route.remote.clone()),
            relay_rtt_ms: route.and_then(|route| route.rtt_ms),
            relay_alt_family: route.map(|route| route.alt_family.clone()),
            relay_alt_rtt_ms: route.and_then(|route| route.alt_rtt_ms),
            fps: self.remote.fps_estimate,
            bandwidth_kbps: self.remote.bandwidth_kbps,
            jpeg_bytes: self.remote.jpeg_bytes,
            latency_ms: self.remote.latency_ms,
            monitors,
            selected_monitor,
            frame_seq: self.remote.last_seq,
            frame_width: self.remote.size[0] as u32,
            frame_height: self.remote.size[1] as u32,
            p2p_active: transport.map(|stats| stats.p2p_active).unwrap_or(false),
            fallback_reason: transport.and_then(|stats| stats.fallback_reason.clone()),
            error: self.connect_error.clone().or(status_error),
            relay_status: self.relay_status.to_string(),
        };
        let share = ShareSnapshot {
            running: self.share_running,
            code: self.share_code.clone(),
            password: if self.mask_secrets {
                "••••••••••••".into()
            } else {
                self.share_password.clone()
            },
            message: self.share_message.clone(),
            status: share_status.into(),
            peer: share_peer,
        };
        let notices = self
            .notices
            .iter()
            .map(|notice| NoticeSnapshot {
                id: notice.id,
                age_ms: notice.at.elapsed().as_millis() as u64,
                level: if notice.color == theme::danger() {
                    "error".into()
                } else if notice.color == theme::warning() {
                    "warning".into()
                } else if notice.color == theme::success() {
                    "success".into()
                } else {
                    "info".into()
                },
                text: notice.text.clone(),
            })
            .collect();
        UiSnapshot {
            version: env!("CARGO_PKG_VERSION").into(),
            protocol: aurora_common::proto::PROTOCOL_VERSION,
            settings: serde_json::to_value(&self.settings).unwrap_or(serde_json::Value::Null),
            share,
            controller,
            notices,
            ui: Default::default(),
        }
    }

    fn publish_ui_snapshot(&mut self, force: bool) {
        if !force && self.last_snapshot_at.elapsed() < Duration::from_millis(250) {
            return;
        }
        let snapshot = self.build_ui_snapshot();
        let visible = self.native_window_visible();
        self.background_runtime.publish(snapshot, visible);
        self.last_snapshot_at = Instant::now();
    }

    fn quit_dialog(&mut self, ctx: &egui::Context) {
        if !self.quit_confirm_open {
            return;
        }
        let mut open = true;
        let mut quit = false;
        let mut cancel = false;
        egui::Window::new("彻底退出 Aurora Desk")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(
                    RichText::new(
                        "远程会话、屏幕共享和本地浏览器 UI 都会停止。仅点击「彻底退出」才会结束后台进程。",
                    )
                    .size(13.0)
                    .color(theme::text_mid()),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if widgets::secondary_button(ui, "取消", 92.0, 34.0).clicked() {
                        cancel = true;
                    }
                    if widgets::danger_button(ui, "彻底退出", 108.0, 34.0).clicked() {
                        quit = true;
                    }
                });
            });
        if quit {
            self.request_quit(ctx);
        } else if cancel || !open {
            self.quit_confirm_open = false;
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let bar_rect = ui.max_rect();
        let compact = ui.available_width() < 900.0;
        ui.horizontal(|ui| {
            ui.add_space(2.0);
            let (logo_rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
            theme::paint_gradient_rounded_rect(
                ui.painter(),
                logo_rect,
                11.0,
                Color32::from_rgba_unmultiplied(
                    theme::accent().r(),
                    theme::accent().g(),
                    theme::accent().b(),
                    42,
                ),
                Color32::from_rgba_unmultiplied(
                    theme::accent_violet().r(),
                    theme::accent_violet().g(),
                    theme::accent_violet().b(),
                    32,
                ),
            );
            ui.painter().rect_stroke(
                logo_rect,
                11.0,
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(
                        theme::accent_ice().r(),
                        theme::accent_ice().g(),
                        theme::accent_ice().b(),
                        38,
                    ),
                ),
                egui::StrokeKind::Inside,
            );
            icons::paint_logo(ui, logo_rect);

            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.add_space(1.0);
                ui.label(RichText::new("Aurora Desk").size(16.5).strong());
                ui.label(
                    RichText::new("端到端加密 · 远程桌面")
                        .size(10.0)
                        .color(theme::text_low()),
                );
            });
            ui.add_space(22.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (page, icon, label) in [
                    (Page::Connect, icons::Icon::Link, "连接远程"),
                    (Page::Settings, icons::Icon::Sliders, "设置"),
                    (Page::Help, icons::Icon::Info, "帮助"),
                ] {
                    if widgets::nav_tab(ui, icon, label, self.page == page).clicked() {
                        self.page = page;
                    }
                }
            });
            ui.add_space(6.0);
            if !compact {
                if widgets::skin_selector(ui, &mut self.settings.ui_skin, true) {
                    self.schedule_save();
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !compact {
                    security_badge(ui);
                }
            });
        });
        ui.painter().line_segment(
            [
                egui::pos2(bar_rect.left(), bar_rect.bottom() - 0.5),
                egui::pos2(bar_rect.right(), bar_rect.bottom() - 0.5),
            ],
            Stroke::new(
                1.0_f32,
                if self.settings.ui_skin == UiSkin::FrostGlass {
                    Color32::from_rgba_unmultiplied(
                        theme::accent().r(),
                        theme::accent().g(),
                        theme::accent().b(),
                        54,
                    )
                } else {
                    Color32::from_rgba_unmultiplied(210, 236, 255, 20)
                },
            ),
        );
    }

    #[allow(dead_code)]
    fn connect_page_legacy(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.status.is_live() {
            self.remote_session_page(ui, ctx);
            return;
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("连接远程设备").size(28.0).strong());
                ui.add_space(4.0);
                ui.label(
                    RichText::new("输入对方屏幕上的会话码与密码，建立加密直连。")
                        .size(13.0)
                        .color(theme::text_mid()),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("Noise XX · ChaCha20-Poly1305")
                        .size(11.0)
                        .color(theme::success()),
                );
            });
        });
        ui.add_space(22.0);
        ui.columns(2, |columns| {
            Frame::new()
                .fill(theme::panel())
                .stroke(Stroke::new(1.0_f32, theme::border()))
                .corner_radius(16)
                .inner_margin(24)
                .show(&mut columns[0], |ui| {
                    ui.label(RichText::new("会话码").size(12.0).color(theme::text_mid()));
                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.code_input)
                            .hint_text("123456789")
                            .font(FontId::monospace(23.0))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("密码").size(12.0).color(theme::text_mid()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let label = if self.show_password { "隐藏" } else { "显示" };
                            if ui.small_button(label).clicked() {
                                self.show_password = !self.show_password;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.password_input)
                            .hint_text("可留空（无密码）或输入对方密码")
                            .password(!self.show_password)
                            .font(FontId::monospace(18.0))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(20.0);
                    let button = egui::Button::new(
                        RichText::new("连接").size(15.0).strong().color(Color32::WHITE),
                    )
                    .fill(theme::accent())
                    .corner_radius(10)
                    .min_size(Vec2::new(column_width(ui), 44.0));
                    if ui.add(button).clicked() {
                        self.connect();
                    }
                    if let Some(error) = &self.connect_error {
                        ui.add_space(8.0);
                        ui.colored_label(theme::danger(), error);
                    }
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("密码只用于本地派生密钥，绝不会发送到中继。")
                            .size(11.0)
                            .color(theme::text_mid()),
                    );
                });
            let right = &mut columns[1];
            Frame::new()
                .fill(theme::panel())
                .stroke(Stroke::new(1.0_f32, theme::border()))
                .corner_radius(16)
                .inner_margin(22)
                .show(right, |ui| {
                    ui.label(RichText::new("连接状态").size(12.0).color(theme::text_mid()));
                    ui.add_space(10.0);
                    let (color, detail) = self.status_panel();
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 5.0, color);
                        ui.label(RichText::new(self.status.label()).size(15.0).strong());
                    });
                    ui.add_space(8.0);
                    ui.label(RichText::new(detail).size(12.0).color(theme::text_mid()));
                    ui.add_space(18.0);
                    for (label, value) in [
                        ("中继", self.settings.relay_url.clone()),
                        ("画质", "原画 · 原始分辨率".to_string()),
                        ("帧率", format!("目标 {} fps", self.settings.target_fps)),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(label).size(11.0).color(theme::text_mid()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(value).size(11.0));
                            });
                        });
                        ui.add_space(3.0);
                    }
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("连接建立后，鼠标与键盘将直接控制远端。按 Ctrl+Alt+Shift+Q 可快速断开。")
                            .size(11.0)
                            .color(theme::text_mid()),
                    );
                });
            let _ = columns;
        });
        ui.add_space(18.0);
        self.notice_list(ui);
    }

    fn status_panel(&self) -> (Color32, String) {
        match &self.status {
            ControllerStatus::Connecting => {
                (theme::warning(), "正在通过 WebSocket 连接中继".into())
            }
            ControllerStatus::WaitingPeer => (theme::warning(), "被控端尚未加入房间".into()),
            ControllerStatus::Authenticating => {
                (theme::warning(), "正在进行 Noise 握手与密码校验".into())
            }
            ControllerStatus::Connected { .. } => (theme::success(), "端到端加密已建立".into()),
            ControllerStatus::Reconnecting { attempt, .. } => {
                (theme::warning(), format!("第 {attempt} 次自动重连"))
            }
            ControllerStatus::AuthFailed(reason) => (theme::danger(), reason.clone()),
            ControllerStatus::Stopped(reason) => (
                theme::text_mid(),
                if reason == "尚未连接" {
                    "输入会话码与密码，建立加密直连。".into()
                } else {
                    reason.clone()
                },
            ),
        }
    }

    fn poll_relay_test(&mut self) {
        if let Some(rx) = &mut self.relay_test_rx {
            if let Ok(result) = rx.try_recv() {
                self.relay_setup_testing = false;
                match result {
                    Ok(()) => {
                        self.settings.relay_url =
                            crate::infrastructure::network::session_transport::relay_host(&self.relay_setup_url)
                                .unwrap_or_else(|_| self.relay_setup_url.trim().to_string());
                        self.settings.normalize_relay_host();
                        self.settings.save();
                        self.relay_setup_needed = false;
                        self.relay_setup_error = None;
                        self.restart_relay_health();
                        #[cfg(not(target_os = "android"))]
                        self.start_host();
                    }
                    Err(err) => {
                        self.relay_setup_error = Some(err);
                    }
                }
                self.relay_test_rx = None;
            }
        }
    }

    fn start_relay_test(&mut self) {
        let url = self.relay_setup_url.trim().to_string();
        if url.is_empty() {
            self.relay_setup_error = Some("请输入中继服务器 IP".into());
            return;
        }
        self.relay_setup_testing = true;
        self.relay_setup_error = None;
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.relay_test_rx = Some(rx);
        let handle = self.runtime.clone();
        handle.spawn(async move {
            let result = match crate::infrastructure::network::session_transport::connect_relay(&url).await {
                Ok((_ws, choice, _endpoint)) => {
                    log::info!(
                        "relay test OK: {} rtt={:?}",
                        choice.family.as_str(),
                        choice.rtt_ms
                    );
                    Ok(())
                }
                Err(err) => Err(format!("连接失败: {err}")),
            };
            let _ = tx.send(result);
        });
    }

    fn start_relay_health_check(&mut self) {
        if self.relay_health_rx.is_some() {
            return; // 已在检查中
        }
        let url = self.settings.relay_url.trim().to_string();
        if url.is_empty() {
            self.relay_status = RelayStatus::NotConfigured;
            return;
        }
        self.relay_status = RelayStatus::Checking;
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.relay_health_rx = Some(rx);
        let handle = self.runtime.clone();
        handle.spawn(async move {
            let result = match crate::infrastructure::network::session_transport::connect_relay(&url).await {
                Ok((_ws, choice, _endpoint)) => {
                    drop(_ws);
                    log::info!(
                        "relay health OK: {} rtt={:?}",
                        choice.family.as_str(),
                        choice.rtt_ms
                    );
                    Ok(())
                }
                Err(err) => {
                    log::warn!("relay health FAIL: {err}");
                    Err(format!("中继无法连接: {err}"))
                }
            };
            let _ = tx.send(result);
        });
    }

    fn poll_relay_health(&mut self) {
        if let Some(rx) = &mut self.relay_health_rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.relay_health_rx = None;
                    match result {
                        Ok(()) => {
                            self.relay_health_attempt = 0;
                            self.relay_status = RelayStatus::Connected;
                            // 安排 60 秒后进行下一次周期性检查
                            self.relay_health_retry_at =
                                Some(Instant::now() + Duration::from_secs(60));
                        }
                        Err(reason) => {
                            self.relay_health_attempt += 1;
                            self.relay_status = RelayStatus::Disconnected(reason);
                            let delay = Duration::from_secs(
                                2u64.saturating_pow(self.relay_health_attempt.min(4)),
                            )
                            .min(Duration::from_secs(30));
                            self.relay_health_retry_at = Some(Instant::now() + delay);
                        }
                    }
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                    // 任务发生 panic 或被丢弃，视为失败
                    self.relay_health_rx = None;
                    self.relay_health_attempt += 1;
                    self.relay_status = RelayStatus::Disconnected("中继检测任务异常".into());
                    let delay =
                        Duration::from_secs(2u64.saturating_pow(self.relay_health_attempt.min(4)))
                            .min(Duration::from_secs(30));
                    self.relay_health_retry_at = Some(Instant::now() + delay);
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    // 仍在等待结果
                }
            }
        }
        // 若已到时间且当前未在检查中，则发起一次检查
        if self.relay_health_rx.is_none() && !self.settings.relay_url.trim().is_empty() {
            let should_check = match self.relay_health_retry_at {
                Some(retry_at) => Instant::now() >= retry_at,
                None => {
                    self.relay_health_attempt = 0;
                    true
                }
            };
            if should_check {
                self.start_relay_health_check();
            }
        }
    }

    fn restart_relay_health(&mut self) {
        self.relay_health_rx = None;
        self.relay_health_retry_at = None;
        self.relay_health_attempt = 0;
        self.relay_status = RelayStatus::NotConfigured;
        if !self.settings.relay_url.trim().is_empty() {
            self.start_relay_health_check();
        }
    }

    fn show_relay_setup_dialog(&mut self, ctx: &egui::Context) {
        // 首次运行阻塞门控：在中继握手成功前隐藏其余界面。将卡片在视口中居中，
        // 并按可用空间计算尺寸以适配任意窗口大小。
        let card_width = (ctx.screen_rect().width() - 48.0).clamp(260.0, 520.0);
        let card_height = (ctx.screen_rect().height() - 64.0).clamp(340.0, 380.0);
        let title_size = if card_width < 380.0 { 22.0 } else { 28.0 };

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin::same(0)),
            )
            .show(ctx, |ui| {
                let center = ui.max_rect().center();
                let card_rect = Rect::from_center_size(center, Vec2::new(card_width, card_height));
                ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                    // 允许卡片阴影延伸至卡片矩形之外。
                    ui.set_clip_rect(ui.ctx().screen_rect());
                    glass::panel(ui, false, |ui| {
                        ui.set_min_height(ui.available_height());
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("欢迎使用 Aurora Desk")
                                    .size(title_size)
                                    .strong()
                                    .color(theme::text_hi()),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("端到端加密远程桌面 · 请先连接中继服务器")
                                    .size(12.0)
                                    .color(theme::text_low()),
                            );
                        });
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            icons::icon(ui, icons::Icon::Globe, 14.0, theme::accent());
                            ui.label(RichText::new("中继服务器 IP").size(14.0).strong());
                        });
                        ui.add_space(6.0);
                        widgets::divider(ui);
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(
                                "只填中继服务器 IP，端口自动使用 8765（与服务端默认一致）。\n\
                                 例如: 192.168.1.10",
                            )
                            .size(10.5)
                            .color(theme::text_low()),
                        );
                        ui.add_space(10.0);
                        widgets::text_input(
                            ui,
                            &mut self.relay_setup_url,
                            "192.168.1.10",
                            ui.available_width(),
                            FontId::monospace(14.0),
                            false,
                        );
                        ui.add_space(14.0);

                        let can_connect =
                            !self.relay_setup_testing && !self.relay_setup_url.trim().is_empty();
                        let label = if self.relay_setup_testing {
                            "正在连接…"
                        } else {
                            "连接"
                        };
                        let enter_pressed = ui.input(|input| input.key_pressed(egui::Key::Enter));
                        let clicked =
                            widgets::primary_button(ui, label, 0.0, 44.0, can_connect).clicked();
                        if clicked || (enter_pressed && can_connect) {
                            self.start_relay_test();
                        }

                        if self.relay_setup_testing {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(16.0));
                                ui.label(
                                    RichText::new("正在连接中继服务器…")
                                        .size(11.0)
                                        .color(theme::text_low()),
                                );
                            });
                        }

                        if let Some(error) = &self.relay_setup_error {
                            ui.add_space(8.0);
                            ui.label(RichText::new(error).size(11.0).color(theme::danger()));
                        }

                        // 将提示信息固定在居中卡片的底部边缘。
                        let footer_gap = ui.available_height() - 16.0;
                        if footer_gap > 0.0 {
                            ui.add_space(footer_gap);
                        }
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("连接成功后才能开始使用客户端")
                                    .size(10.5)
                                    .color(theme::text_low()),
                            );
                        });
                    });
                });
            });
    }

    fn derive_p2p(&self) -> Option<String> {
        let relay = self.settings.relay_url.trim();
        if relay.is_empty() {
            return None;
        }
        let ws_url = crate::infrastructure::network::session_transport::websocket_url(relay).ok()?;
        let stripped = ws_url
            .trim_start_matches("wss://")
            .trim_start_matches("ws://")
            .trim_end_matches("/ws")
            .trim_end_matches('/');
        if stripped.is_empty() {
            return None;
        }
        if stripped.contains(':') {
            Some(stripped.to_string())
        } else {
            Some(format!("{stripped}:{}", aurora_common::proto::DEFAULT_PORT))
        }
    }

    fn notice_list(&mut self, ui: &mut egui::Ui) {
        self.notices
            .retain(|notice| notice.at.elapsed() < Duration::from_secs(12));
        for notice in &self.notices {
            Frame::new()
                .fill(theme::card())
                .stroke(Stroke::new(1.0_f32, theme::border()))
                .corner_radius(8)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.label(RichText::new(&notice.text).size(12.0).color(notice.color));
                });
            ui.add_space(5.0);
        }
    }

    fn connect_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.status.is_live() {
            self.remote_session_page(ui, ctx);
            return;
        }
        // 常规窗口使用一屏可见、四周留白的双栏布局；窄窗口/小屏退回
        // 单栏纵向布局（内容较多时允许整体滚动）。
        #[cfg(not(target_os = "android"))]
        {
            if ui.available_width() >= 940.0 && ui.available_height() >= 580.0 {
                self.connect_page_wide(ui);
                return;
            }
        }
        self.connect_page_column(ui);
    }

    /// 窄窗口回退布局。卡片内容与双栏版 `connect_page_wide` 需要同步维护。
    fn connect_page_column(&mut self, ui: &mut egui::Ui) {
        ui.add_space(2.0);
        widgets::section_label(ui, "SECURE ACCESS · 安全接入");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("连接远程设备")
                        .size(30.0)
                        .strong()
                        .color(theme::text_hi()),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("输入对方屏幕上的会话码与密码，建立端到端加密直连。")
                        .size(13.0)
                        .color(theme::text_low()),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                security_badge(ui);
            });
        });
        ui.add_space(18.0);

        let busy = matches!(
            self.status,
            ControllerStatus::Connecting
                | ControllerStatus::WaitingPeer
                | ControllerStatus::Authenticating
                | ControllerStatus::Reconnecting { .. }
        );
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(ui.available_width());
                    glass::panel(ui, false, |ui| {
                        ui.set_min_height(338.0);
                        ui.horizontal(|ui| {
                            widgets::step_badge(ui, "01");
                            ui.add_space(2.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new("会话接入").size(15.0).strong());
                                ui.label(
                                    RichText::new("会话码由被控端生成，密码不经过中继")
                                        .size(10.5)
                                        .color(theme::text_low()),
                                );
                            });
                        });
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("会话码").size(11.5).color(theme::text_mid()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new("会话码 + 密码可直接粘贴 · Ctrl+V")
                                        .size(8.5)
                                        .color(theme::text_disabled()),
                                );
                            });
                        });
                        ui.add_space(5.0);
                        let input_width = ui.available_width();
                        let code_response = widgets::text_input(
                            ui,
                            &mut self.code_input,
                            "123456789",
                            input_width,
                            FontId::monospace(21.0),
                            false,
                        );
                        if code_response.changed()
                            && ui.input(|input| {
                                input
                                    .events
                                    .iter()
                                    .any(|event| matches!(event, egui::Event::Paste(_)))
                            })
                        {
                            if let Some((code, password)) = parse_share_pair(&self.code_input) {
                                replace_secret(&mut self.password_input, password);
                                self.code_input = code;
                                self.connect_error = None;
                                self.push_notice("已自动识别会话码与密码".into(), theme::success());
                            }
                        }
                        ui.add_space(13.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("密码").size(11.5).color(theme::text_mid()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(if self.show_password {
                                                "隐藏"
                                            } else {
                                                "显示"
                                            })
                                            .size(9.5)
                                            .color(theme::text_low()),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    self.show_password = !self.show_password;
                                }
                                icons::icon(ui, icons::Icon::Eye, 13.0, theme::text_low());
                            });
                        });
                        ui.add_space(5.0);
                        widgets::text_input(
                            ui,
                            &mut self.password_input,
                            "可留空（无密码）或输入对方密码",
                            input_width,
                            FontId::monospace(17.0),
                            !self.show_password,
                        );
                        ui.add_space(18.0);
                        let can_connect = !busy;
                        let label = if busy {
                            "正在建立安全连接…"
                        } else {
                            "建立安全连接"
                        };
                        let enter_pressed = ui.input(|input| input.key_pressed(egui::Key::Enter));
                        if widgets::primary_button(ui, label, 0.0, 46.0, can_connect).clicked()
                            || (enter_pressed && can_connect)
                        {
                            self.connect();
                        }
                        if let Some(error) = &self.connect_error {
                            ui.add_space(7.0);
                            ui.label(RichText::new(error).size(11.0).color(theme::danger()));
                        }
                        if busy {
                            ui.add_space(7.0);
                            if widgets::danger_button(ui, "退出连接", ui.available_width(), 36.0)
                                .clicked()
                            {
                                self.disconnect();
                            }
                        }
                        ui.add_space(11.0);
                        ui.horizontal(|ui| {
                            icons::icon(ui, icons::Icon::Lock, 12.0, theme::success());
                            ui.label(
                                RichText::new("密码仅用于本地密钥派生，不会发送到中继。")
                                    .size(10.0)
                                    .color(theme::text_low()),
                            );
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            for (index, text) in
                                ["端到端加密", "P2P 优先", "多显示器"].iter().enumerate()
                            {
                                if index > 0 {
                                    ui.label(
                                        RichText::new("·").size(9.0).color(theme::text_disabled()),
                                    );
                                }
                                ui.label(
                                    RichText::new(*text).size(9.0).color(theme::text_disabled()),
                                );
                            }
                        });
                    });
                },
            );
        });
        ui.add_space(14.0);
        let chip_gap = 12.0;
        let chip_width = ((ui.available_width() - chip_gap * 2.0) / 3.0).max(120.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = chip_gap;
            widgets::capability_chip(
                ui,
                icons::Icon::Lock,
                "端到端私密通道",
                "Noise XX · ChaCha20-Poly1305",
                chip_width,
            );
            widgets::capability_chip(
                ui,
                icons::Icon::Network,
                "直连优先",
                "P2P 可用时自动绕过中继",
                chip_width,
            );
            widgets::capability_chip(
                ui,
                icons::Icon::Spark,
                match self.settings.ui_skin {
                    UiSkin::StarMist => "星雾玻璃界面",
                    UiSkin::FrostGlass => "霜镜科技界面",
                },
                match self.settings.ui_skin {
                    UiSkin::StarMist => "可切换云母与纯色回退",
                    UiSkin::FrostGlass => "透明磨砂 · 精密网格 · 可切回星雾",
                },
                chip_width,
            );
        });
        if !self.notices.is_empty() {
            ui.add_space(10.0);
            self.notice_list(ui);
        }

        // ── 本机共享（被控端） ──
        #[cfg(not(target_os = "android"))]
        {
            ui.add_space(28.0);
            widgets::section_label(ui, "HOST SESSION · 本机共享");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("共享本机屏幕")
                            .size(30.0)
                            .strong()
                            .color(theme::text_hi()),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("Aurora Desk 启动后始终处于被控状态，关闭程序才会停止共享。")
                            .size(13.0)
                            .color(theme::text_low()),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (color, text) = {
                        let connected =
                            matches!(self.host_status, Some(HostStatus::Connected { .. }));
                        if connected {
                            (theme::success(), "正在被控")
                        } else {
                            (theme::success(), "被控端运行中")
                        }
                    };
                    widgets::pill(ui, text, color, true);
                });
            });
            ui.add_space(18.0);

            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(ui.available_width());
                        glass::panel(ui, false, |ui| {
                            ui.set_min_height(392.0);
                            ui.horizontal(|ui| {
                                widgets::step_badge(ui, "02");
                                ui.add_space(2.0);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new("本次会话").size(15.0).strong());
                                    let share_subtitle = if self.settings.keep_share_session {
                                        "会话码和密码长期保存，重新打开保持不变"
                                    } else {
                                        "会话码和密码只对本次共享有效"
                                    };
                                    ui.label(
                                        RichText::new(share_subtitle)
                                            .size(10.5)
                                            .color(theme::text_low()),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let (color, text) = {
                                        let connected = matches!(
                                            self.host_status,
                                            Some(HostStatus::Connected { .. })
                                        );
                                        if connected {
                                            (theme::success(), "正在被控")
                                        } else {
                                            (theme::success(), "被控端运行中")
                                        }
                                    };
                                    widgets::pill(ui, text, color, true);
                                });
                            });
                            ui.add_space(18.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("会话码").size(11.5).color(theme::text_mid()),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::icon_button(ui, icons::Icon::Copy, 28.0)
                                        .on_hover_text("复制会话码与密码")
                                        .clicked()
                                    {
                                        self.copy_share_pair(ui.ctx());
                                    }
                                    ui.label(
                                        RichText::new("SHARE THIS CODE")
                                            .size(8.5)
                                            .color(theme::text_disabled()),
                                    );
                                });
                            });
                            ui.add_space(6.0);
                            let groups = code_groups(&self.share_code);
                            let code_gap = 10.0;
                            let block_w = ((ui.available_width() - code_gap * 2.0) / 3.0).max(80.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = code_gap;
                                for (index, group) in groups.iter().enumerate() {
                                    let (rect, response) = ui.allocate_exact_size(
                                        Vec2::new(block_w, 58.0),
                                        Sense::click(),
                                    );
                                    if response.on_hover_text("点击复制会话码与密码").clicked()
                                    {
                                        self.copy_share_pair(ui.ctx());
                                    }
                                    ui.painter().rect_filled(rect, 12.0, theme::input_fill());
                                    ui.painter().rect_stroke(
                                        rect,
                                        12.0,
                                        Stroke::new(
                                            1.0_f32,
                                            Color32::from_rgba_unmultiplied(
                                                theme::success().r(),
                                                theme::success().g(),
                                                theme::success().b(),
                                                55,
                                            ),
                                        ),
                                        egui::StrokeKind::Inside,
                                    );
                                    ui.painter().text(
                                        rect.center(),
                                        Align2::CENTER_CENTER,
                                        group,
                                        FontId::monospace(21.0),
                                        theme::accent_ice(),
                                    );
                                    if index + 1 < groups.len() {
                                        // 间距由控件项间距（item spacing）统一处理
                                    }
                                }
                            });
                            ui.add_space(13.0);
                            self.share_password_row(ui, true);
                            ui.add_space(18.0);
                            ui.horizontal(|ui| {
                                let available = ui.available_width();
                                let button_gap = 2.0;
                                ui.spacing_mut().item_spacing.x = button_gap;
                                let primary_width = (available - button_gap) * 0.62;
                                // 被控端始终运行，显示运行状态
                                let status_label = match &self.host_status {
                                    Some(HostStatus::Connected { peer }) => {
                                        format!("主控端 {peer} 已连接")
                                    }
                                    Some(HostStatus::Starting) => "被控端启动中…".into(),
                                    Some(HostStatus::WaitingPeer { .. }) => {
                                        "等待主控端连接…".into()
                                    }
                                    _ => "被控端运行中".into(),
                                };
                                widgets::primary_button(
                                    ui,
                                    &status_label,
                                    primary_width,
                                    42.0,
                                    false,
                                )
                                .clicked();
                                let secondary_width =
                                    (available - primary_width - button_gap).max(80.0);
                                let can_regenerate = !self.settings.keep_share_session;
                                if widgets::secondary_button_enabled(
                                    ui,
                                    "重新生成",
                                    secondary_width,
                                    42.0,
                                    can_regenerate,
                                )
                                .on_hover_text(if can_regenerate {
                                    "生成一组新的会话码和密码"
                                } else {
                                    "已勾选长期不变，取消勾选后才能重新生成"
                                })
                                .clicked()
                                {
                                    self.regenerate_share_code();
                                }
                            });
                            ui.add_space(14.0);
                            paint_path_visual(ui, self.share_running);
                            ui.add_space(8.0);
                            let keep_hint = if self.settings.keep_share_session {
                                "已启用长期不变；取消勾选后才能重新生成会话码和密码。"
                            } else {
                                "被控端始终运行。重新生成会话码后，已连接的主控端会被断开。"
                            };
                            ui.label(
                                RichText::new(keep_hint)
                                    .size(9.5)
                                    .color(theme::text_disabled()),
                            );
                        });
                    },
                );
            });
            ui.add_space(14.0);
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(
                    theme::warning().r(),
                    theme::warning().g(),
                    theme::warning().b(),
                    14,
                ))
                .stroke(Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(
                        theme::warning().r(),
                        theme::warning().g(),
                        theme::warning().b(),
                        34,
                    ),
                ))
                .corner_radius(10)
                .inner_margin(Margin::symmetric(11, 9))
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        icons::icon(ui, icons::Icon::Info, 13.0, theme::warning());
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Aurora Desk 启动后始终处于被控状态，主控端可随时连接。任务栏与系统通知可能被对方看到，请先整理桌面。",
                                )
                                .size(9.5)
                                .color(theme::warning()),
                            )
                            .wrap(),
                        );
                    });
                });
        }
    }

    /// 宽窗口「连接远程」双栏布局：左栏远程接入、右栏本机共享，一屏展示
    /// 且四周留白。内容与 `connect_page_column` 的对应卡片保持同步。
    #[cfg(not(target_os = "android"))]
    fn connect_page_wide(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 18,
                right: 18,
                top: 6,
                bottom: 12,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                Self::connect_page_compact_header(ui);
                ui.add_space(12.0);
                let gap = 18.0;
                let total = (ui.available_width() - gap).max(0.0);
                let left_w = (total * 0.555).max(430.0);
                let right_w = (total - left_w).max(0.0);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, 452.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(left_w);
                            self.connect_card_wide(ui);
                            ui.add_space(12.0);
                            self.connect_capability_chips_wide(ui);
                        },
                    );
                    ui.add_space(gap);
                    ui.allocate_ui_with_layout(
                        Vec2::new(right_w, 452.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(right_w);
                            self.share_card_wide(ui);
                            ui.add_space(12.0);
                            Self::share_warning_box(ui);
                        },
                    );
                });
                if !self.notices.is_empty() {
                    ui.add_space(10.0);
                    self.notice_list(ui);
                }
            });
    }

    #[cfg(not(target_os = "android"))]
    fn connect_page_compact_header(ui: &mut egui::Ui) {
        widgets::section_label(ui, "AURORA ACCESS · 安全接入");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("连接远程")
                        .size(24.0)
                        .strong()
                        .color(theme::text_hi()),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("输入会话码与密码建立端到端加密直连，本机共享随时待命。")
                        .size(11.5)
                        .color(theme::text_low()),
                );
            });
        });
    }

    #[cfg(not(target_os = "android"))]
    fn connect_card_wide(&mut self, ui: &mut egui::Ui) {
        let busy = matches!(
            self.status,
            ControllerStatus::Connecting
                | ControllerStatus::WaitingPeer
                | ControllerStatus::Authenticating
                | ControllerStatus::Reconnecting { .. }
        );
        glass::panel(ui, false, |ui| {
            ui.set_min_height(320.0);
            ui.horizontal(|ui| {
                widgets::step_badge(ui, "01");
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("会话接入").size(15.0).strong());
                    ui.label(
                        RichText::new("会话码由被控端生成，密码不经过中继")
                            .size(10.5)
                            .color(theme::text_low()),
                    );
                });
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("会话码").size(11.5).color(theme::text_mid()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("会话码 + 密码可直接粘贴 · Ctrl+V")
                            .size(8.5)
                            .color(theme::text_disabled()),
                    );
                });
            });
            ui.add_space(5.0);
            let input_width = ui.available_width();
            let code_response = widgets::text_input(
                ui,
                &mut self.code_input,
                "123456789",
                input_width,
                FontId::monospace(21.0),
                false,
            );
            if code_response.changed()
                && ui.input(|input| {
                    input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::Paste(_)))
                })
            {
                if let Some((code, password)) = parse_share_pair(&self.code_input) {
                    replace_secret(&mut self.password_input, password);
                    self.code_input = code;
                    self.connect_error = None;
                    self.push_notice("已自动识别会话码与密码".into(), theme::success());
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("密码").size(11.5).color(theme::text_mid()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(if self.show_password {
                                    "隐藏"
                                } else {
                                    "显示"
                                })
                                .size(9.5)
                                .color(theme::text_low()),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        self.show_password = !self.show_password;
                    }
                    icons::icon(ui, icons::Icon::Eye, 13.0, theme::text_low());
                });
            });
            ui.add_space(5.0);
            widgets::text_input(
                ui,
                &mut self.password_input,
                "至少 12 位，由对方提供",
                input_width,
                FontId::monospace(17.0),
                !self.show_password,
            );
            ui.add_space(12.0);
            let can_connect = !busy;
            let label = if busy {
                "正在建立安全连接…"
            } else {
                "建立安全连接"
            };
            let enter_pressed = ui.input(|input| input.key_pressed(egui::Key::Enter));
            if widgets::primary_button(ui, label, 0.0, 42.0, can_connect).clicked()
                || (enter_pressed && can_connect)
            {
                self.connect();
            }
            if let Some(error) = &self.connect_error {
                ui.add_space(6.0);
                ui.label(RichText::new(error).size(11.0).color(theme::danger()));
            }
            if busy {
                ui.add_space(6.0);
                if widgets::danger_button(ui, "退出连接", ui.available_width(), 34.0).clicked()
                {
                    self.disconnect();
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                icons::icon(ui, icons::Icon::Lock, 12.0, theme::success());
                ui.label(
                    RichText::new("密码仅用于本地密钥派生，不会发送到中继。")
                        .size(10.0)
                        .color(theme::text_low()),
                );
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for (index, text) in ["端到端加密", "P2P 优先", "多显示器"].iter().enumerate()
                {
                    if index > 0 {
                        ui.label(RichText::new("·").size(9.0).color(theme::text_disabled()));
                    }
                    ui.label(RichText::new(*text).size(9.0).color(theme::text_disabled()));
                }
            });
        });
    }

    #[cfg(not(target_os = "android"))]
    fn connect_capability_chips_wide(&mut self, ui: &mut egui::Ui) {
        let chip_gap = 12.0;
        let chip_width = ((ui.available_width() - chip_gap * 2.0) / 3.0).max(140.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = chip_gap;
            widgets::capability_chip(
                ui,
                icons::Icon::Lock,
                "端到端私密通道",
                "Noise XX · ChaCha20-Poly1305",
                chip_width,
            );
            widgets::capability_chip(
                ui,
                icons::Icon::Network,
                "直连优先",
                "P2P 可用时自动绕过中继",
                chip_width,
            );
            widgets::capability_chip(
                ui,
                icons::Icon::Spark,
                match self.settings.ui_skin {
                    UiSkin::StarMist => "星雾玻璃界面",
                    UiSkin::FrostGlass => "霜镜科技界面",
                },
                match self.settings.ui_skin {
                    UiSkin::StarMist => "可切换云母与纯色回退",
                    UiSkin::FrostGlass => "透明磨砂 · 精密网格 · 可切回星雾",
                },
                chip_width,
            );
        });
    }

    #[cfg(not(target_os = "android"))]
    fn share_card_wide(&mut self, ui: &mut egui::Ui) {
        glass::panel(ui, false, |ui| {
            ui.set_min_height(340.0);
            ui.horizontal(|ui| {
                widgets::step_badge(ui, "02");
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("本次会话").size(15.0).strong());
                    let share_subtitle = if self.settings.keep_share_session {
                        "会话码和密码长期保存，重新打开保持不变"
                    } else {
                        "会话码和密码只对本次共享有效"
                    };
                    ui.label(
                        RichText::new(share_subtitle)
                            .size(10.5)
                            .color(theme::text_low()),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (color, text) = {
                        let connected =
                            matches!(self.host_status, Some(HostStatus::Connected { .. }));
                        if connected {
                            (theme::success(), "正在被控")
                        } else {
                            (theme::success(), "被控端运行中")
                        }
                    };
                    widgets::pill(ui, text, color, true);
                });
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("会话码").size(11.5).color(theme::text_mid()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button(ui, icons::Icon::Copy, 28.0)
                        .on_hover_text("复制会话码与密码")
                        .clicked()
                    {
                        self.copy_share_pair(ui.ctx());
                    }
                    ui.label(
                        RichText::new("SHARE THIS CODE")
                            .size(8.5)
                            .color(theme::text_disabled()),
                    );
                });
            });
            ui.add_space(5.0);
            let groups = code_groups(&self.share_code);
            let code_gap = 10.0;
            let block_w = ((ui.available_width() - code_gap * 2.0) / 3.0).max(80.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = code_gap;
                for group in groups.iter() {
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(block_w, 54.0), Sense::click());
                    if response.on_hover_text("点击复制会话码与密码").clicked() {
                        self.copy_share_pair(ui.ctx());
                    }
                    ui.painter().rect_filled(rect, 12.0, theme::input_fill());
                    ui.painter().rect_stroke(
                        rect,
                        12.0,
                        Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(
                                theme::success().r(),
                                theme::success().g(),
                                theme::success().b(),
                                55,
                            ),
                        ),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        group,
                        FontId::monospace(21.0),
                        theme::accent_ice(),
                    );
                }
            });
            ui.add_space(10.0);
            self.share_password_row(ui, true);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let available = ui.available_width();
                let button_gap = 2.0;
                ui.spacing_mut().item_spacing.x = button_gap;
                let primary_width = (available - button_gap) * 0.62;
                let status_label = match &self.host_status {
                    Some(HostStatus::Connected { peer }) => format!("主控端 {peer} 已连接"),
                    Some(HostStatus::Starting) => "被控端启动中…".into(),
                    Some(HostStatus::WaitingPeer { .. }) => "等待主控端连接…".into(),
                    _ => "被控端运行中".into(),
                };
                widgets::primary_button(ui, &status_label, primary_width, 42.0, false).clicked();
                let secondary_width = (available - primary_width - button_gap).max(80.0);
                let can_regenerate = !self.settings.keep_share_session;
                if widgets::secondary_button_enabled(
                    ui,
                    "重新生成",
                    secondary_width,
                    42.0,
                    can_regenerate,
                )
                .on_hover_text(if can_regenerate {
                    "生成一组新的会话码和密码"
                } else {
                    "已勾选长期不变，取消勾选后才能重新生成"
                })
                .clicked()
                {
                    self.regenerate_share_code();
                }
            });
            ui.add_space(10.0);
            paint_path_visual(ui, self.share_running);
            ui.add_space(6.0);
            let keep_hint = if self.settings.keep_share_session {
                "已启用长期不变；取消勾选后才能重新生成会话码和密码。"
            } else {
                "被控端始终运行。重新生成会话码后，已连接的主控端会被断开。"
            };
            ui.label(
                RichText::new(keep_hint)
                    .size(9.5)
                    .color(theme::text_disabled()),
            );
        });
    }

    #[cfg(not(target_os = "android"))]
    fn share_warning_box(ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(
                theme::warning().r(),
                theme::warning().g(),
                theme::warning().b(),
                14,
            ))
            .stroke(Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(
                    theme::warning().r(),
                    theme::warning().g(),
                    theme::warning().b(),
                    34,
                ),
            ))
            .corner_radius(10)
            .inner_margin(Margin::symmetric(11, 9))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    icons::icon(ui, icons::Icon::Info, 13.0, theme::warning());
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Aurora Desk 启动后始终处于被控状态，主控端可随时连接。任务栏与系统通知可能被对方看到，请先整理桌面。",
                            )
                            .size(9.5)
                            .color(theme::warning()),
                        )
                        .wrap(),
                    );
                });
            });
    }

    #[allow(dead_code)]
    #[cfg(not(target_os = "android"))]
    fn share_page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(2.0);
        widgets::section_label(ui, "HOST SESSION · 本机共享");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("共享本机屏幕")
                        .size(30.0)
                        .strong()
                        .color(theme::text_hi()),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("Aurora Desk 启动后始终处于被控状态，关闭程序才会停止共享。")
                        .size(13.0)
                        .color(theme::text_low()),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (color, text) = {
                    let connected = matches!(self.host_status, Some(HostStatus::Connected { .. }));
                    if connected {
                        (theme::success(), "正在被控")
                    } else {
                        (theme::success(), "被控端运行中")
                    }
                };
                widgets::pill(ui, text, color, true);
            });
        });
        ui.add_space(18.0);

        let total = ui.available_width();
        let gap = 18.0;
        let left_w = ((total - gap) * 0.56).max(360.0);
        let right_w = (total - gap - left_w).max(300.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    glass::panel(ui, false, |ui| {
                        ui.set_min_height(392.0);
                        ui.horizontal(|ui| {
                            widgets::step_badge(ui, "01");
                            ui.add_space(2.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new("本次会话").size(15.0).strong());
                                ui.label(
                                    RichText::new("会话码和密码只对本次共享有效")
                                        .size(10.5)
                                        .color(theme::text_low()),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (color, text) = {
                                    let connected = matches!(self.host_status, Some(HostStatus::Connected { .. }));
                                    if connected {
                                        (theme::success(), "正在被控")
                                    } else {
                                        (theme::success(), "被控端运行中")
                                    }
                                };
                                widgets::pill(ui, text, color, true);
                            });
                        });
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("会话码").size(11.5).color(theme::text_mid()),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::icon_button(ui, icons::Icon::Copy, 28.0)
                                    .on_hover_text("复制会话码与密码")
                                    .clicked()
                                {
                                    self.copy_share_pair(ui.ctx());
                                }
                                ui.label(
                                    RichText::new("SHARE THIS CODE")
                                        .size(8.5)
                                        .color(theme::text_disabled()),
                                );
                            });
                        });
                        ui.add_space(6.0);
                        let groups = code_groups(&self.share_code);
                        let code_gap = 10.0;
                        let block_w =
                            ((ui.available_width() - code_gap * 2.0) / 3.0).max(80.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = code_gap;
                            for (index, group) in groups.iter().enumerate() {
                                let (rect, response) = ui.allocate_exact_size(
                                    Vec2::new(block_w, 58.0),
                                    Sense::click(),
                                );
                                if response
                                    .on_hover_text("点击复制会话码与密码")
                                    .clicked()
                                {
                                    self.copy_share_pair(ui.ctx());
                                }
                                ui.painter().rect_filled(
                                    rect,
                                    12.0,
                                        theme::input_fill(),
                                );
                                ui.painter().rect_stroke(
                                    rect,
                                    12.0,
                                    Stroke::new(
                                        1.0_f32,
                                        if self.share_running {
                                            Color32::from_rgba_unmultiplied(
                                                theme::success().r(),
                                                theme::success().g(),
                                                theme::success().b(),
                                                55,
                                            )
                                        } else {
                                            theme::glass_stroke()
                                        },
                                    ),
                                    egui::StrokeKind::Inside,
                                );
                                ui.painter().text(
                                    rect.center(),
                                    Align2::CENTER_CENTER,
                                    group,
                                    FontId::monospace(21.0),
                                    theme::accent_ice(),
                                );
                                if index + 1 < groups.len() {
                                    // 间距由控件项间距（item spacing）统一处理
                                }
                            }
                        });
                        ui.add_space(13.0);
                        self.share_password_row(ui, false);
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            let available = ui.available_width();
                            let primary_width = available * 0.62;
                            // 被控端始终运行，显示运行状态
                            let status_label = match &self.host_status {
                                Some(HostStatus::Connected { peer }) => format!("主控端 {peer} 已连接"),
                                Some(HostStatus::Starting) => "被控端启动中…".into(),
                                Some(HostStatus::WaitingPeer { .. }) => "等待主控端连接…".into(),
                                _ => "被控端运行中".into(),
                            };
                            widgets::primary_button(
                                ui,
                                &status_label,
                                primary_width,
                                42.0,
                                false,
                            )
                            .clicked();
                            ui.add_space(2.0);
                            if widgets::secondary_button(
                                ui,
                                "重新生成",
                                ui.available_width(),
                                42.0,
                            )
                            .clicked()
                            {
                                // 共享始终运行，重新生成只需更新会话码
                                self.regenerate_share_code();
                            }
                        });
                        ui.add_space(14.0);
                        paint_path_visual(ui, self.share_running);
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(
                                "被控端始终运行。重新生成会话码后，已连接的主控端会被断开。",
                            )
                            .size(9.5)
                            .color(theme::text_disabled()),
                        );
                    });
                },
            );
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    glass::panel(ui, true, |ui| {
                        ui.set_min_height(392.0);
                        ui.horizontal(|ui| {
                            icons::icon(
                                ui,
                                icons::Icon::Sliders,
                                14.0,
                                theme::accent(),
                            );
                            ui.label(RichText::new("共享选项").size(15.0).strong());
                        });
                        ui.add_space(14.0);
                        if widgets::option_row(
                            ui,
                            "允许远程键鼠",
                            "对方可操作鼠标与键盘",
                            &mut self.settings.allow_input,
                        ) {
                            self.schedule_save();
                        }
                        ui.add_space(8.0);
                        if widgets::option_row(
                            ui,
                            "剪贴板文本同步",
                            "仅 UTF-8 文本，单次上限 12 KiB（默认开启）",
                            &mut self.settings.allow_clipboard_text,
                        ) {
                            self.schedule_save();
                        }
                        ui.add_space(8.0);
                        if widgets::option_row(
                            ui,
                            "剪贴板图片同步",
                            "PNG 编码、最高 4096×4096，压缩后上限 4 MiB（默认开启）",
                            &mut self.settings.allow_clipboard_image,
                        ) {
                            self.schedule_save();
                        }
                        ui.add_space(8.0);
                        if widgets::option_row(
                            ui,
                            "允许文件互传",
                            "仅在本次会话内生效（默认开启）",
                            &mut self.settings.allow_file_transfer,
                        ) {
                            self.schedule_save();
                        }
                        ui.add_space(8.0);
                    ui.add_space(8.0);
                        widgets::divider(ui);
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new("平台提示")
                                .size(9.5)
                                .color(theme::text_disabled()),
                        );
                        for line in platform_notes() {
                            ui.label(
                                RichText::new(format!("· {line}"))
                                    .size(9.5)
                                    .color(theme::text_low()),
                            );
                        }
                        ui.add_space(8.0);
                        let state_color = match self.host_status {
                            Some(HostStatus::Connected { .. }) => theme::success(),
                            Some(HostStatus::Error(_)) => theme::danger(),
                            _ => theme::warning(),
                        };
                        ui.label(
                            RichText::new(&self.share_message)
                                .size(10.0)
                                .color(state_color),
                        );
                        ui.add_space(10.0);
                        egui::Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(
                                theme::warning().r(),
                                theme::warning().g(),
                                theme::warning().b(),
                                14,
                            ))
                            .stroke(Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    theme::warning().r(),
                                    theme::warning().g(),
                                    theme::warning().b(),
                                    34,
                                ),
                            ))
                            .corner_radius(10)
                            .inner_margin(Margin::symmetric(11, 9))
                            .show(ui, |ui| {
                                ui.horizontal_top(|ui| {
                                    icons::icon(
                                        ui,
                                        icons::Icon::Info,
                                        13.0,
                                        theme::warning(),
                                    );
                                    ui.label(
                                        RichText::new(
                                            "Aurora Desk 启动后始终处于被控状态，主控端可随时连接。任务栏与系统通知可能被对方看到，请先整理桌面。",
                                        )
                                        .size(9.5)
                                        .color(theme::warning()),
                                    );
                                });
                            });
                    });
                },
            );
        });
        ui.add_space(14.0);
        egui::Frame::new()
            .fill(theme::glass_fill(false))
            .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft()))
            .corner_radius(12)
            .inner_margin(Margin::symmetric(14, 9))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    icons::icon(ui, icons::Icon::Shield, 14.0, theme::accent());
                    ui.label(
                        RichText::new(
                            "共享默认全开启：键鼠、剪贴板与文件互传默认开启，可在上方逐项关闭；所有改动在下次启动共享时生效。",
                        )
                        .size(10.0)
                        .color(theme::text_low()),
                    );
                });
            });
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(2.0);
        ui.vertical(|ui| {
            ui.label(
                RichText::new("设置")
                    .size(30.0)
                    .strong()
                    .color(theme::text_hi()),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("这些设置只保存在本机，不会上传。")
                    .size(13.0)
                    .color(theme::text_low()),
            );
        });
        ui.add_space(14.0);
        let content_height = (ui.available_height() - 52.0).max(240.0);
        egui::ScrollArea::vertical()
            .max_height(content_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let total = ui.available_width();
                let gap = 16.0;
                let left_w = ((total - gap) * 0.52).max(360.0);
                let right_w = (total - gap - left_w).max(300.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(left_w);
                            settings_group(ui, "网络与中继", icons::Icon::Globe, |ui| {
                                if settings_text_row(
                                    ui,
                                    "中继服务器 IP",
                                    "只填服务端 IP，端口默认 8765（与服务端同步）",
                                    &mut self.settings.relay_url,
                                    "192.168.1.10",
                                    232.0,
                                ) {
                                    self.schedule_save();
                                }
                                if settings_text_row(
                                    ui,
                                    "设备名称",
                                    "显示给对方的名称",
                                    &mut self.settings.display_name,
                                    "DESKTOP-AURORA",
                                    232.0,
                                ) {
                                    self.schedule_save();
                                }
                            });
                            ui.add_space(10.0);
                            settings_group(ui, "显示与性能", icons::Icon::Monitor, |ui| {
                                settings_row(ui, "清晰度", "固定为原画质，无其他档位", |ui| {
                                    ui.label(
                                        RichText::new("原画 · 原始分辨率")
                                            .color(theme::text_mid()),
                                    );
                                    false
                                });
                                if settings_row(
                                    ui,
                                    "目标帧率",
                                    "远端画面的刷新上限",
                                    |ui| {
                                        ui.spacing_mut().slider_width = 138.0;
                                        ui.add(
                                            egui::Slider::new(
                                                &mut self.settings.target_fps,
                                                crate::repository::settings_repository::MIN_TARGET_FPS
                                                    ..=crate::repository::settings_repository::MAX_TARGET_FPS,
                                            )
                                            .suffix(" fps"),
                                        )
                                        .changed()
                                    },
                                ) {
                                    self.schedule_save();
                                    self.sync_quality();
                                }
                            });
                        },
                    );
                    ui.allocate_ui_with_layout(
                        Vec2::new(right_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(right_w);
                            settings_group(ui, "界面与系统", icons::Icon::Spark, |ui| {
                                if settings_row(
                                    ui,
                                    "界面风格",
                                    "星雾玻璃 / 霜镜科技",
                                    |ui| {
                                        widgets::skin_selector(
                                            ui,
                                            &mut self.settings.ui_skin,
                                            false,
                                        )
                                    },
                                ) {
                                    self.schedule_save();
                                }
                                if settings_row(
                                    ui,
                                    "窗口材质",
                                    "星雾 / 云母 / 纯色",
                                    |ui| {
                                        widgets::material_selector(
                                            ui,
                                            &mut self.settings.ui_material,
                                        )
                                    },
                                ) {
                                    self.schedule_save();
                                }
                                if settings_row(
                                    ui,
                                    "断线重连",
                                    "连接中断后自动重试",
                                    |ui| {
                                        widgets::toggle(ui, &mut self.settings.auto_reconnect)
                                            .changed()
                                    },
                                ) {
                                    self.schedule_save();
                                }
                            });
                            ui.add_space(10.0);
                            settings_group(ui, "后台与窗口", icons::Icon::Globe, |ui| {
                                if settings_row(
                                    ui,
                                    "后台运行",
                                    "关闭窗口时隐藏到后台；关闭此选项则关闭窗口时先确认",
                                    |ui| {
                                        widgets::toggle(ui, &mut self.settings.run_in_background)
                                            .changed()
                                    },
                                ) {
                                    self.schedule_save();
                                    self.sync_background_runtime();
                                }
                                if settings_row(
                                    ui,
                                    "浏览器 UI",
                                    "仅监听 127.0.0.1，可不用客户端窗口直接使用",
                                    |ui| {
                                        widgets::toggle(ui, &mut self.settings.web_ui_enabled)
                                            .changed()
                                    },
                                ) {
                                    self.schedule_save();
                                    self.sync_background_runtime();
                                }
                                if settings_row(
                                    ui,
                                    "浏览器端口",
                                    "修改后自动重启本地浏览器服务",
                                    |ui| {
                                        ui.add(
                                            egui::DragValue::new(&mut self.settings.web_ui_port)
                                                .range(1024..=65535)
                                                .speed(1.0),
                                        )
                                        .changed()
                                    },
                                ) {
                                    self.schedule_save();
                                }
                                if settings_row(
                                    ui,
                                    "系统托盘",
                                    "托盘图标：显示/隐藏窗口、查看被控状态、彻底退出",
                                    |ui| {
                                        widgets::toggle(ui, &mut self.settings.tray_enabled)
                                            .changed()
                                    },
                                ) {
                                    self.schedule_save();
                                }
                                if settings_row(
                                    ui,
                                    "开机自启",
                                    "登录后以后台模式启动（静默进入托盘）",
                                    |ui| {
                                        widgets::toggle(ui, &mut self.settings.launch_at_login)
                                            .changed()
                                    },
                                ) {
                                    self.schedule_save();
                                    #[cfg(not(target_os = "android"))]
                                    match crate::controller::background::autostart::apply(self.settings.launch_at_login) {
                                        Ok(()) => {}
                                        Err(error) => self.push_notice(
                                            format!("开机自启设置失败：{error}"),
                                            theme::danger(),
                                        ),
                                    }
                                }
                                if settings_text_row(
                                    ui,
                                    "召唤快捷键",
                                    "全局显示或隐藏客户端窗口",
                                    &mut self.settings.global_hotkey,
                                    "Ctrl+Alt+Shift+A",
                                    138.0,
                                ) {
                                    self.schedule_save();
                                }
                                let runtime = self.background_runtime.status();
                                ui.add_space(5.0);
                                let web_state = if let Some(url) = &runtime.web_ui_url {
                                    format!("浏览器 UI 可用：{url}")
                                } else if let Some(error) = &runtime.web_ui_error {
                                    format!("浏览器 UI 未启动：{error}")
                                } else {
                                    "浏览器 UI 已关闭".into()
                                };
                                ui.label(
                                    RichText::new(web_state)
                                        .size(9.0)
                                        .color(theme::text_low()),
                                );
                                if let Some(error) = &runtime.hotkey_error {
                                    ui.label(
                                        RichText::new(format!("快捷键：{error}"))
                                            .size(9.0)
                                            .color(theme::warning()),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new(format!(
                                            "快捷键已生效：{}",
                                            runtime.global_hotkey
                                        ))
                                        .size(9.0)
                                        .color(theme::text_low()),
                                    );
                                }
                                ui.add_space(4.0);
                                let button_width =
                                    ((ui.available_width() - 8.0) / 2.0).max(96.0);
                                ui.horizontal(|ui| {
                                    if widgets::secondary_button(
                                        ui,
                                        "打开浏览器 UI",
                                        button_width,
                                        32.0,
                                    )
                                    .clicked()
                                    {
                                        self.open_browser_ui();
                                    }
                                    if widgets::secondary_button(
                                        ui,
                                        "隐藏到后台",
                                        button_width,
                                        32.0,
                                    )
                                    .clicked()
                                    {
                                        self.hide_native_window(ui.ctx());
                                    }
                                });
                                ui.add_space(4.0);
                                if widgets::danger_button(
                                    ui,
                                    "彻底退出 Aurora Desk",
                                    0.0,
                                    32.0,
                                )
                                .clicked()
                                {
                                    self.quit_confirm_open = true;
                                }
                                ui.label(
                                    RichText::new(
                                        "关闭标签页或隐藏窗口都不会结束进程；只有这里的彻底退出或浏览器 UI 的彻底退出会结束进程。",
                                    )
                                    .size(8.5)
                                    .color(theme::text_disabled()),
                                );
                            });
                        },
                    );
                });
            });
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(theme::top_bar_fill())
            .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft()))
            .corner_radius(11)
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (dot, text) = if self.settings_dirty_since.is_some() {
                        (theme::warning(), "正在自动保存…")
                    } else {
                        (theme::success(), "所有更改已自动保存")
                    };
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                    ui.painter().circle_filled(rect.center(), 3.0, dot);
                    ui.label(RichText::new(text).size(10.0).color(theme::text_low()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::primary_button(ui, "保存设置", 130.0, 36.0, true).clicked()
                        {
                            self.save_settings_now();
                            self.push_notice("设置已保存".into(), theme::success());
                        }
                        ui.label(
                            RichText::new(format!(
                                "设置仅保存在本机 · v{} · 协议 v{}",
                                env!("CARGO_PKG_VERSION"),
                                aurora_common::proto::PROTOCOL_VERSION
                            ))
                            .size(9.0)
                            .color(theme::text_disabled()),
                        );
                    });
                });
            });
    }

    fn help_page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(2.0);
        ui.label(
            RichText::new("帮助与文档")
                .size(30.0)
                .strong()
                .color(theme::text_hi()),
        );
        ui.add_space(2.0);
        ui.label(
            RichText::new(
                "用户操作手册与服务端部署文档已内嵌到客户端，完全离线可用；完整内容见下方折叠区。",
            )
            .size(12.5)
            .color(theme::text_low()),
        );
        ui.add_space(16.0);

        // 三张快速上手卡片：被控 / 主控 / 服务端部署
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let card_w = ((ui.available_width() - 28.0) / 3.0).max(240.0);
            glass::panel(ui, false, |ui| {
                ui.set_width(card_w);
                ui.label(RichText::new("被控端").size(14.0).strong());
                ui.label(
                    RichText::new("让这台电脑被远程控制")
                        .size(10.5)
                        .color(theme::text_mid()),
                );
                ui.add_space(6.0);
                for (index, step) in [
                    "「设置 → 网络与中继」填服务端 IP（公网可填 wss:// 域名）",
                    "「允许被控」查看会话码 — 启动后已自动共享",
                    "把会话码与密码通过可信渠道发给对方",
                ]
                .iter()
                .enumerate()
                {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{} ", index + 1))
                                .monospace()
                                .size(10.5)
                                .color(theme::accent()),
                        );
                        ui.label(RichText::new(*step).size(11.0).color(theme::text_hi()));
                    });
                    ui.add_space(2.0);
                }
            });
            glass::panel(ui, true, |ui| {
                ui.set_width(card_w);
                ui.label(RichText::new("控制端").size(14.0).strong());
                ui.label(
                    RichText::new("远程操作对方电脑")
                        .size(10.5)
                        .color(theme::text_mid()),
                );
                ui.add_space(6.0);
                for (index, step) in [
                    "「设置 → 网络与中继」填与对方一致的中继服务器 IP",
                    "「连接远程」填会话码与密码，回车建立安全连接",
                    "画面内直接键鼠操作；Ctrl+Alt+Shift+Q 快速断开",
                ]
                .iter()
                .enumerate()
                {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{} ", index + 1))
                                .monospace()
                                .size(10.5)
                                .color(theme::accent()),
                        );
                        ui.label(RichText::new(*step).size(11.0).color(theme::text_hi()));
                    });
                    ui.add_space(2.0);
                }
            });
            glass::panel(ui, false, |ui| {
                ui.set_width(card_w);
                ui.label(RichText::new("服务端").size(14.0).strong());
                ui.label(
                    RichText::new("部署 relay + TLS 反向代理")
                        .size(10.5)
                        .color(theme::text_mid()),
                );
                ui.add_space(6.0);
                for (index, step) in [
                    "取得 relay 产物（Docker 镜像 / Release 包 / 本地编译）",
                    "启动 relay（公网设 AURORA_BIND=127.0.0.1:8765）并配置 Caddy/Nginx 反代",
                    "放行 80/443 TCP；可选 UDP 8766 启用 P2P 打洞",
                ]
                .iter()
                .enumerate()
                {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{} ", index + 1))
                                .monospace()
                                .size(10.5)
                                .color(theme::accent()),
                        );
                        ui.label(RichText::new(*step).size(11.0).color(theme::text_hi()));
                    });
                    ui.add_space(2.0);
                }
                ui.add_space(6.0);
                for (label, url) in [
                    (
                        "打开部署文档",
                        "https://github.com/shuying-code/aurora-desk/blob/main/docs/DEPLOYMENT.md",
                    ),
                    (
                        "打开操作手册",
                        "https://github.com/shuying-code/aurora-desk/blob/main/docs/USER_GUIDE.md",
                    ),
                ] {
                    if widgets::secondary_button(ui, label, 148.0, 28.0).clicked() {
                        if let Err(error) = background::open_url(url) {
                            self.push_notice(format!("无法打开文档链接：{error}"), theme::danger());
                        }
                    }
                }
            });
        });

        ui.add_space(14.0);
        egui::CollapsingHeader::new(
            RichText::new("用户操作手册 · 完整内容（客户端用法 / 文件 / 剪贴板 / 常见问题）")
                .size(14.0)
                .strong(),
        )
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(4.0);
            md_view(ui, DOC_USER_GUIDE);
        });
        egui::CollapsingHeader::new(
            RichText::new("服务端部署文档 · 完整内容（拓扑 / Caddy / Nginx / Docker / 验收）")
                .size(14.0)
                .strong(),
        )
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(4.0);
            md_view(ui, DOC_DEPLOYMENT);
        });
    }

    fn remote_session_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let immersive = self.remote_fullscreen;
        if !immersive {
            ui.add_space(2.0);
        }
        let (host, os) = match &self.status {
            ControllerStatus::Connected { host, os, .. } => (host.clone(), os.clone()),
            _ => ("远端设备".to_string(), String::new()),
        };
        if !immersive {
            egui::Frame::new()
                .fill(theme::top_bar_fill())
                .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft()))
                .corner_radius(12)
                .inner_margin(Margin::symmetric(14, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_height(30.0);
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter()
                            .circle_filled(dot.center(), 4.0, theme::success());
                        ui.label(
                            RichText::new("远端会话")
                                .size(12.5)
                                .strong()
                                .color(theme::text_hi()),
                        );
                        ui.label(
                            RichText::new(format!("{host} · {os}"))
                                .size(10.5)
                                .color(theme::text_low()),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::danger_button(ui, "退出连接", 92.0, 30.0).clicked() {
                                self.disconnect();
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{}×{} · {:.0} fps",
                                    self.remote.size[0],
                                    self.remote.size[1],
                                    self.remote.fps_estimate,
                                ))
                                .font(FontId::monospace(10.0))
                                .color(theme::text_mid()),
                            );
                            if !self.remote.remote_monitors.is_empty() {
                                let current = self
                                    .current_monitor()
                                    .map(|monitor| format!("显示器 {}", monitor.id))
                                    .unwrap_or_else(|| "显示器".into());
                                egui::ComboBox::from_id_salt("top-monitor-picker")
                                    .selected_text(RichText::new(current).size(10.0))
                                    .width(94.0)
                                    .show_ui(ui, |ui| {
                                        let monitors = self.remote.remote_monitors.clone();
                                        for monitor in monitors {
                                            let label = format!(
                                                "显示器 {} · {}×{}",
                                                monitor.id, monitor.width, monitor.height
                                            );
                                            if ui
                                                .selectable_label(
                                                    self.remote.command_monitor == monitor.id,
                                                    label,
                                                )
                                                .clicked()
                                            {
                                                self.remote.command_monitor = monitor.id;
                                                let update = aurora_common::proto::QualityUpdate {
                                                    quality: self.settings.quality,
                                                    max_width: self.settings.max_width,
                                                    target_fps: self.settings.target_fps,
                                                    monitor_id: Some(monitor.id),
                                                };
                                                self.command(ControllerCommand::SetQuality(update));
                                            }
                                        }
                                    });
                            }
                        });
                    });
                });
            ui.add_space(8.0);
        }
        let (canvas, response) = if immersive {
            let rect = ui.max_rect();
            (rect, ui.allocate_rect(rect, Sense::click_and_drag()))
        } else {
            let available = ui.available_size();
            let canvas_size = Vec2::new(available.x, (available.y - 6.0).max(200.0));
            ui.allocate_exact_size(canvas_size, Sense::click_and_drag())
        };
        let canvas_radius = if immersive { 0.0 } else { 14.0 };
        ui.painter().rect_filled(
            canvas,
            canvas_radius,
            if immersive {
                Color32::BLACK
            } else {
                theme::tokens().space_base
            },
        );
        if !immersive {
            ui.painter().rect_stroke(
                canvas,
                canvas_radius,
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(
                        theme::accent().r(),
                        theme::accent().g(),
                        theme::accent().b(),
                        26,
                    ),
                ),
                egui::StrokeKind::Inside,
            );
        }
        let image_rect = if let Some(rect) = self.paint_remote_picture(ui, canvas, immersive) {
            rect
        } else {
            let center = canvas.center();
            ui.painter()
                .circle_stroke(center, 32.0, Stroke::new(1.5_f32, theme::accent_dark()));
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                "等待远端画面…",
                FontId::proportional(14.0),
                theme::text_low(),
            );
            canvas
        };
        if self.remote.secure_desktop
            && !self.remote.secure_interactive
            && !self.remote.secure_reason.is_empty()
        {
            let overlay = canvas.intersect(image_rect);
            let pill_width = (overlay.width() - 32.0).clamp(240.0, 560.0);
            let banner = Rect::from_min_size(
                egui::pos2(overlay.center().x - pill_width * 0.5, overlay.top() + 12.0),
                Vec2::new(pill_width, 32.0),
            );
            ui.painter().rect_filled(
                banner,
                9.0,
                Color32::from_rgba_unmultiplied(12, 16, 24, 210),
            );
            ui.painter().text(
                banner.center(),
                Align2::CENTER_CENTER,
                self.remote.secure_reason.as_str(),
                FontId::proportional(11.0),
                theme::warning(),
            );
        }
        let hud_left = Rect::from_min_size(
            canvas.left_top() + Vec2::new(14.0, 14.0),
            Vec2::new(238.0, 52.0),
        );
        let hud_center = (canvas.width() >= 620.0).then(|| {
            let hud_center_width = 120.0_f32;
            Rect::from_min_size(
                egui::pos2(
                    canvas.center().x - hud_center_width * 0.5,
                    canvas.top() + 14.0,
                ),
                Vec2::new(hud_center_width, 52.0),
            )
        });
        let dock_width = (canvas.width() - 60.0).min(880.0);
        let dock = Rect::from_center_size(
            egui::pos2(canvas.center().x, canvas.bottom() - 34.0),
            Vec2::new(dock_width, 44.0),
        );
        let mut blocked_rects = vec![hud_left];
        if let Some(hud_center) = hud_center {
            blocked_rects.push(hud_center);
        }
        blocked_rects.push(dock);
        let pointer_pos =
            ctx.input(|input| input.pointer.hover_pos().or_else(|| input.pointer.interact_pos()));
        let in_active_picture = (response.hovered() || response.dragged())
            && self.remote.has_picture()
            && !ctx.memory(|memory| memory.any_popup_open())
            && pointer_pos.is_some_and(|pos| {
                image_rect.contains(pos) && !blocked_rects.iter().any(|rect| rect.contains(pos))
            });
        let cursor_mode = self.current_cursor_mode(in_active_picture);
        self.paint_remote_cursor_layer(ui, image_rect, pointer_pos, cursor_mode);

        paint_hud_panel(ui, hud_left);

        // 窄窗口时顶部中间 HUD 会和左侧状态 HUD 重叠，改为只靠底部
        // 工具栏里的全屏按钮。
        if let Some(hud_center) = hud_center {
            paint_hud_panel(ui, hud_center);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(hud_center.shrink2(Vec2::new(6.0, 8.0)))
                    .layout(Layout::left_to_right(Align::Center)),
                |ui| {
                    let (fullscreen_icon, fullscreen_label) = if immersive {
                        (icons::Icon::FullscreenExit, "退出全屏")
                    } else {
                        (icons::Icon::Fullscreen, "全屏")
                    };
                    if widgets::icon_text_button(ui, fullscreen_icon, fullscreen_label, 30.0)
                        .clicked()
                    {
                        self.toggle_remote_fullscreen(ctx);
                    }
                },
            );
        }

        icons::paint(
            ui.painter(),
            Rect::from_min_size(
                hud_left.left_top() + Vec2::new(12.0, 16.0),
                Vec2::splat(15.0),
            ),
            icons::Icon::Keyboard,
            theme::accent(),
            1.4,
        );
        ui.painter().text(
            hud_left.left_top() + Vec2::new(34.0, 11.0),
            Align2::LEFT_TOP,
            "键鼠已接管",
            FontId::proportional(11.0),
            theme::text_hi(),
        );
        ui.painter().text(
            hud_left.left_top() + Vec2::new(34.0, 28.0),
            Align2::LEFT_TOP,
            if immersive {
                "Ctrl+Alt+Shift+F 退出全屏"
            } else {
                "Ctrl+Alt+Shift+Q 快速断开"
            },
            FontId::proportional(9.0),
            theme::text_low(),
        );
        paint_hud_panel(ui, dock);
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(dock.shrink2(Vec2::new(10.0, 6.0)))
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                if !self.remote.remote_monitors.is_empty() {
                    let current = self
                        .current_monitor()
                        .map(|monitor| format!("显示器 {}", monitor.id))
                        .unwrap_or_else(|| "显示器".into());
                    egui::ComboBox::from_id_salt("dock-monitor-picker")
                        .selected_text(RichText::new(current).size(10.0))
                        .width(88.0)
                        .show_ui(ui, |ui| {
                            let monitors = self.remote.remote_monitors.clone();
                            for monitor in monitors {
                                let label = format!(
                                    "显示器 {} · {}×{}",
                                    monitor.id, monitor.width, monitor.height
                                );
                                if ui
                                    .selectable_label(
                                        self.remote.command_monitor == monitor.id,
                                        label,
                                    )
                                    .clicked()
                                {
                                    self.remote.command_monitor = monitor.id;
                                    let update = aurora_common::proto::QualityUpdate {
                                        quality: self.settings.quality,
                                        max_width: self.settings.max_width,
                                        target_fps: self.settings.target_fps,
                                        monitor_id: Some(monitor.id),
                                    };
                                    self.command(ControllerCommand::SetQuality(update));
                                }
                            }
                        });
                }
                ui.label(
                    RichText::new("清晰度 · 原画")
                        .size(10.0)
                        .color(theme::text_mid()),
                );
                if widgets::icon_text_button(ui, icons::Icon::Keyboard, "键鼠", 30.0).clicked() {
                    self.push_notice("键鼠已由当前窗口接管".into(), theme::success());
                }
                if widgets::icon_text_button(ui, icons::Icon::Clipboard, "剪贴板", 30.0).clicked()
                {
                    self.push_notice(
                        if self.settings.allow_clipboard_text {
                            "剪贴板文本同步已开启".into()
                        } else {
                            "剪贴板同步已在设置中关闭".into()
                        },
                        if self.settings.allow_clipboard_text {
                            theme::success()
                        } else {
                            theme::warning()
                        },
                    );
                }
                if widgets::icon_text_button(ui, icons::Icon::File, "文件", 30.0).clicked() {
                    self.file_window_open = true;
                }
                if widgets::icon_text_button(ui, icons::Icon::Refresh, "关键帧", 30.0).clicked()
                {
                    self.command(ControllerCommand::RequestKeyframe);
                }
                let (fullscreen_icon, fullscreen_label) = if immersive {
                    (icons::Icon::FullscreenExit, "退出全屏")
                } else {
                    (icons::Icon::Fullscreen, "全屏")
                };
                if widgets::icon_text_button(ui, fullscreen_icon, fullscreen_label, 30.0).clicked()
                {
                    self.toggle_remote_fullscreen(ctx);
                }
                if widgets::icon_text_button(ui, icons::Icon::Sliders, "设置", 30.0).clicked() {
                    self.page = Page::Settings;
                }
            },
        );
        let over_hud = pointer_pos.is_some_and(|pos| blocked_rects.iter().any(|rect| rect.contains(pos)));
        self.apply_remote_cursor_icon(ctx, image_rect, cursor_mode, response.hovered() && !over_hud);
        self.handle_input(ctx, image_rect, &blocked_rects);
    }

    fn file_window(&mut self, ctx: &egui::Context) {
        if !self.status.is_live() {
            self.file_window_open = false;
            return;
        }
        let mut open = self.file_window_open;
        let frame = Frame::new()
            .fill(theme::modal_fill())
            .stroke(Stroke::new(1.0_f32, theme::glass_stroke()))
            .corner_radius(theme::radius_modal())
            .inner_margin(Margin::same(18))
            .shadow(egui::epaint::Shadow {
                offset: [0, 30],
                blur: 100,
                spread: 0,
                color: Color32::from_black_alpha(168),
            });
        egui::Window::new("文件传输")
            .open(&mut open)
            .default_width(600.0)
            .min_width(520.0)
            .resizable(true)
            .frame(frame)
            .show(ctx, |ui| {
                if !self.settings.allow_file_transfer {
                    ui.label(
                        RichText::new("文件传输已在「设置」中关闭；启用后重连生效。")
                            .size(11.0)
                            .color(theme::warning()),
                    );
                    return;
                }
                ui.horizontal(|ui| {
                    icons::icon(ui, icons::Icon::Lock, 13.0, theme::success());
                    ui.label(
                        RichText::new(
                            "文件内容经当前 Noise 会话加密，单文件上限 4 GiB；被控端需启用接收或共享目录。",
                        )
                        .size(10.0)
                        .color(theme::text_low()),
                    );
                });
                ui.add_space(12.0);
                ui.label(RichText::new("发送本机文件").size(13.0).strong());
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(theme::input_fill())
                    .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft()))
                    .corner_radius(12)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 94.0).max(240.0);
                            widgets::text_input(
                                ui,
                                &mut self.file_upload_path,
                                "本机文件完整路径",
                                width,
                                FontId::proportional(11.5),
                                false,
                            );
                            if widgets::primary_button(
                                ui,
                                "发送",
                                84.0,
                                36.0,
                                !self.file_upload_path.trim().is_empty(),
                            )
                            .clicked()
                            {
                                self.command(ControllerCommand::FileUpload(
                                    std::path::PathBuf::from(self.file_upload_path.trim()),
                                ));
                            }
                        });
                    });
                ui.add_space(14.0);
                ui.label(RichText::new("来自被控端的文件").size(13.0).strong());
                ui.add_space(4.0);
                if self.file_offers.is_empty() {
                    ui.label(
                        RichText::new(
                            "暂无文件提议。被控端以 --share-dir 启动后，文件会出现在这里。",
                        )
                        .size(10.0)
                        .color(theme::text_low()),
                    );
                } else {
                    let offers = self.file_offers.clone();
                    for offer in offers {
                        egui::Frame::new()
                            .fill(theme::glass_fill(false))
                            .corner_radius(9)
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    icons::icon(
                                        ui,
                                        icons::Icon::File,
                                        13.0,
                                        theme::text_low(),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "{} · {}",
                                            offer.name,
                                            human_size(offer.size)
                                        ))
                                        .size(11.0),
                                    );
                                    ui.with_layout(
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            if widgets::secondary_button(
                                                ui, "拒绝", 54.0, 26.0,
                                            )
                                            .clicked()
                                            {
                                                self.command(
                                                    ControllerCommand::FileCancel {
                                                        transfer_id: offer.transfer_id,
                                                    },
                                                );
                                                self.file_offers.retain(|item| {
                                                    item.transfer_id != offer.transfer_id
                                                });
                                            }
                                            if widgets::primary_button(
                                                ui, "接收", 64.0, 26.0, true,
                                            )
                                            .clicked()
                                            {
                                                self.command(
                                                    ControllerCommand::FileAccept {
                                                        transfer_id: offer.transfer_id,
                                                    },
                                                );
                                                self.file_offers.retain(|item| {
                                                    item.transfer_id != offer.transfer_id
                                                });
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(4.0);
                    }
                }
                ui.add_space(12.0);
                ui.label(RichText::new("传输记录").size(13.0).strong());
                if self.file_transfers.is_empty() {
                    ui.label(
                        RichText::new("暂无传输")
                            .size(10.0)
                            .color(theme::text_low()),
                    );
                }
                for transfer in &self.file_transfers {
                    let arrow = match transfer.direction {
                        FileDirection::Upload => "↑ 发送",
                        FileDirection::Download => "↓ 接收",
                    };
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{} {}", arrow, transfer.name))
                                .size(11.0),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let color = if transfer.status == "已完成" {
                                theme::success()
                            } else if transfer.status.starts_with("失败") {
                                theme::danger()
                            } else {
                                theme::text_mid()
                            };
                            ui.label(
                                RichText::new(&transfer.status).size(10.0).color(color),
                            );
                        });
                    });
                    if transfer.total > 0 {
                        let fraction =
                            (transfer.transferred as f32 / transfer.total as f32)
                                .clamp(0.0, 1.0);
                        let (rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 14.0),
                            Sense::hover(),
                        );
                        let bar = Rect::from_min_size(
                            egui::pos2(rect.left(), rect.center().y - 2.0),
                            Vec2::new(rect.width(), 4.0),
                        );
                        ui.painter().rect_filled(
                            bar,
                            99.0,
                            theme::glass_fill(true),
                        );
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                bar.left_top(),
                                Vec2::new(bar.width() * fraction, 4.0),
                            ),
                            99.0,
                            theme::accent(),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} / {}",
                                human_size(transfer.transferred),
                                human_size(transfer.total)
                            ))
                            .font(FontId::monospace(9.0))
                            .color(theme::text_low()),
                        );
                    }
                }
                ui.add_space(10.0);
                widgets::divider(ui);
                ui.add_space(6.0);
                ui.label(
                    RichText::new("文件与剪贴板数据始终通过端到端加密通道传输。")
                        .size(9.0)
                        .color(theme::text_disabled()),
                );
            });
        self.file_window_open = open;
    }

    #[allow(dead_code)]
    fn remote_session_page_legacy(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(self.status.label()).size(15.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let disconnect =
                    egui::Button::new(RichText::new("断开").size(13.0).color(theme::danger()))
                        .fill(Color32::from_rgb(42, 24, 30))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(86, 44, 52)))
                        .corner_radius(8);
                if ui.add(disconnect).clicked() {
                    self.disconnect();
                }
                if !self.remote.remote_monitors.is_empty() {
                    let current = self
                        .current_monitor()
                        .map(|monitor| format!("显示器 {}", monitor.id))
                        .unwrap_or_else(|| "显示器".into());
                    egui::ComboBox::from_id_salt("monitor-picker")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            let monitors = self.remote.remote_monitors.clone();
                            for monitor in monitors {
                                let label = format!(
                                    "显示器 {} · {}×{}",
                                    monitor.id, monitor.width, monitor.height
                                );
                                if ui
                                    .selectable_label(
                                        self.remote.command_monitor == monitor.id,
                                        label,
                                    )
                                    .clicked()
                                {
                                    self.remote.command_monitor = monitor.id;
                                    let update = aurora_common::proto::QualityUpdate {
                                        quality: self.settings.quality,
                                        max_width: self.settings.max_width,
                                        target_fps: self.settings.target_fps,
                                        monitor_id: Some(monitor.id),
                                    };
                                    self.command(ControllerCommand::SetQuality(update));
                                }
                            }
                        });
                }
                ui.label(
                    RichText::new(format!(
                        "{}×{} · {:.0} fps · {}",
                        self.remote.size[0],
                        self.remote.size[1],
                        self.remote.fps_estimate,
                        self.remote
                            .latency_ms
                            .map(|ms| {
                                let mut text = format!("{ms} ms");
                                if let Some(route) = self.route_label() {
                                    text.push_str(" · ");
                                    text.push_str(&route);
                                }
                                text
                            })
                            .unwrap_or_else(|| "-- ms".into())
                    ))
                    .size(11.0)
                    .color(theme::text_mid()),
                );
            });
        });
        ui.add_space(8.0);
        let available = ui.available_size();
        let (canvas, response) = ui.allocate_exact_size(
            Vec2::new(available.x, (available.y - 42.0).max(200.0)),
            Sense::click_and_drag(),
        );
        ui.painter()
            .rect_filled(canvas, CornerRadius::same(12), Color32::from_rgb(6, 8, 12));
        let image_rect = if let Some(rect) = self.paint_remote_picture(ui, canvas, false) {
            rect
        } else {
            let center = canvas.center();
            ui.painter()
                .circle_stroke(center, 30.0, Stroke::new(2.0_f32, theme::accent_dark()));
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                "等待画面…",
                FontId::proportional(15.0),
                theme::text_mid(),
            );
            canvas
        };
        let pointer_pos =
            ctx.input(|input| input.pointer.hover_pos().or_else(|| input.pointer.interact_pos()));
        let in_active_picture = (response.hovered() || response.dragged())
            && self.remote.has_picture()
            && !ctx.memory(|memory| memory.any_popup_open())
            && pointer_pos.is_some_and(|pos| image_rect.contains(pos));
        let cursor_mode = self.current_cursor_mode(in_active_picture);
        self.paint_remote_cursor_layer(ui, image_rect, pointer_pos, cursor_mode);
        self.apply_remote_cursor_icon(ctx, image_rect, cursor_mode, response.hovered());
        self.handle_input(ctx, image_rect, &[]);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "JPEG {} KiB · {:.1} Mbps",
                    self.remote.jpeg_bytes / 1024,
                    self.remote.bandwidth_kbps / 1000.0
                ))
                .size(11.0)
                .color(theme::text_mid()),
            );
            ui.separator();
            ui.label(
                RichText::new("鼠标/键盘已接管")
                    .size(11.0)
                    .color(theme::success()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("请求关键帧").clicked() {
                    self.command(ControllerCommand::RequestKeyframe);
                }
                if ui.small_button("文件传输").clicked() {
                    self.file_window_open = true;
                }
            });
        });
    }

    #[allow(dead_code)]
    fn file_window_legacy(&mut self, ctx: &egui::Context) {
        if !self.status.is_live() {
            self.file_window_open = false;
            return;
        }
        let mut open = self.file_window_open;
        egui::Window::new("文件传输")
            .open(&mut open)
            .default_width(520.0)
            .resizable(true)
            .show(ctx, |ui| {
                if !self.settings.allow_file_transfer {
                    ui.label(
                        RichText::new("文件传输已在「设置」中关闭；启用后重连生效。")
                            .size(12.0)
                            .color(theme::warning()),
                    );
                    return;
                }
                ui.label(
                    RichText::new(
                        "文件内容经当前 Noise 会话加密，单文件上限 4 GiB；被控端需启用文件接收或共享目录。",
                    )
                    .size(11.0)
                    .color(theme::text_mid()),
                );
                ui.add_space(8.0);
                ui.label(RichText::new("发送本机文件").size(13.0).strong());
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.file_upload_path)
                            .hint_text("本机文件完整路径")
                            .desired_width(360.0),
                    );
                    let send = egui::Button::new("发送");
                    if ui
                        .add_enabled(!self.file_upload_path.trim().is_empty(), send)
                        .clicked()
                    {
                        self.command(ControllerCommand::FileUpload(std::path::PathBuf::from(
                            self.file_upload_path.trim(),
                        )));
                    }
                });
                ui.add_space(10.0);
                ui.separator();
                ui.label(RichText::new("来自被控端的文件").size(13.0).strong());
                if self.file_offers.is_empty() {
                    ui.label(
                        RichText::new(
                            "暂无文件提议。被控端以 --share-dir 启动后，文件会出现在这里。",
                        )
                        .size(11.0)
                        .color(theme::text_mid()),
                    );
                } else {
                    let offers = self.file_offers.clone();
                    for offer in offers {
                        ui.horizontal(|ui| {
                            ui.label(format!("{} · {}", offer.name, human_size(offer.size)));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("拒绝").clicked() {
                                    self.command(ControllerCommand::FileCancel {
                                        transfer_id: offer.transfer_id,
                                    });
                                    self.file_offers
                                        .retain(|item| item.transfer_id != offer.transfer_id);
                                }
                                if ui.small_button("接收").clicked() {
                                    self.command(ControllerCommand::FileAccept {
                                        transfer_id: offer.transfer_id,
                                    });
                                    self.file_offers
                                        .retain(|item| item.transfer_id != offer.transfer_id);
                                }
                            });
                        });
                    }
                }
                ui.add_space(10.0);
                ui.separator();
                ui.label(RichText::new("传输记录").size(13.0).strong());
                if self.file_transfers.is_empty() {
                    ui.label(RichText::new("暂无传输").size(11.0).color(theme::text_mid()));
                }
                for transfer in &self.file_transfers {
                    let arrow = match transfer.direction {
                        FileDirection::Upload => "↑ 发送",
                        FileDirection::Download => "↓ 接收",
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} {}", arrow, transfer.name)).size(12.0));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let color = if transfer.status == "已完成" {
                                theme::success()
                            } else if transfer.status.starts_with("失败") {
                                theme::danger()
                            } else {
                                theme::text_mid()
                            };
                            ui.label(RichText::new(&transfer.status).size(11.0).color(color));
                        });
                    });
                    if transfer.total > 0 {
                        let fraction =
                            (transfer.transferred as f32 / transfer.total as f32).clamp(0.0, 1.0);
                        ui.add(
                            egui::ProgressBar::new(fraction)
                                .text(format!(
                                    "{} / {}",
                                    human_size(transfer.transferred),
                                    human_size(transfer.total)
                                ))
                                .desired_width(f32::INFINITY),
                        );
                    }
                }
            });
        self.file_window_open = open;
    }

    #[allow(dead_code)]
    #[cfg(not(target_os = "android"))]
    fn share_page_legacy(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        ui.label(RichText::new("允许远程控制").size(28.0).strong());
        ui.add_space(4.0);
        ui.label(
            RichText::new("启动后可让另一台设备通过会话码和密码查看并控制本机屏幕。")
                .size(13.0)
                .color(theme::text_mid()),
        );
        ui.add_space(20.0);
        ui.columns(2, |columns| {
            Frame::new()
                .fill(theme::panel())
                .stroke(Stroke::new(1.0_f32, theme::border()))
                .corner_radius(16)
                .inner_margin(24)
                .show(&mut columns[0], |ui| {
                    ui.label(
                        RichText::new("本次会话")
                            .size(12.0)
                            .color(theme::text_mid()),
                    );
                    ui.add_space(10.0);
                    ui.label(RichText::new("会话码").size(11.0).color(theme::text_mid()));
                    ui.label(
                        RichText::new(&self.share_code)
                            .font(FontId::monospace(30.0))
                            .color(theme::text_hi()),
                    );
                    ui.add_space(14.0);
                    ui.label(RichText::new("密码").size(11.0).color(theme::text_mid()));
                    let password_display = if self.mask_secrets {
                        "••••••••••••".to_string()
                    } else {
                        self.share_password.clone()
                    };
                    ui.label(
                        RichText::new(password_display)
                            .font(FontId::monospace(22.0))
                            .color(theme::success()),
                    );
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        if ui.button("复制配对信息").clicked() {
                            let text = format!(
                                "Aurora Desk\n会话码：{}\n密码：{}\n中继：{}",
                                self.share_code, self.share_password, self.settings.relay_url
                            );
                            ui.ctx().copy_text(text);
                            self.push_notice("配对信息已复制".into(), theme::success());
                        }
                        if ui.button("重新生成").clicked() {
                            // 共享始终运行，仅更新会话码
                            self.regenerate_share_code();
                        }
                    });
                });
            Frame::new()
                .fill(theme::panel())
                .stroke(Stroke::new(1.0_f32, theme::border()))
                .corner_radius(16)
                .inner_margin(24)
                .show(&mut columns[1], |ui| {
                    ui.label(
                        RichText::new("共享选项")
                            .size(12.0)
                            .color(theme::text_mid()),
                    );
                    ui.add_space(10.0);
                    if ui
                        .checkbox(&mut self.settings.allow_input, "允许远程键鼠")
                        .changed()
                    {
                        self.schedule_save();
                    }
                    #[cfg(target_os = "windows")]
                    if ui
                        .add(egui::Checkbox::new(
                            &mut self.settings.elevate_input,
                            "控制锁屏与管理员窗口（启动 UAC）",
                        ))
                        .on_hover_text(
                            "程序启动时请求一次 UAC 授权：安装 LocalSystem 安全桌面服务，\
                             并预启动管理员输入助手。授权后可完整显示并远程操作 Win+L 锁屏、\
                             UAC 安全桌面及任务管理器等管理员窗口。拒绝则保持普通权限",
                        )
                        .changed()
                    {
                        self.schedule_save();
                    }
                    if ui
                        .add(egui::Checkbox::new(
                            &mut self.settings.allow_clipboard_text,
                            "允许剪贴板文本同步（默认开启）",
                        ))
                        .on_hover_text("仅同步 UTF-8 文本，单次上限 12 KiB；图片剪贴板见下方开关")
                        .changed()
                    {
                        self.schedule_save();
                    }
                    if ui
                        .add(egui::Checkbox::new(
                            &mut self.settings.allow_clipboard_image,
                            "允许剪贴板图片同步（默认开启）",
                        ))
                        .on_hover_text(
                            "同步本机剪贴板图片（PNG，最高 4096×4096，压缩后上限 4 MiB）；双向生效",
                        )
                        .changed()
                    {
                        self.schedule_save();
                    }
                    ui.label(
                        RichText::new("剪贴板同步默认开启；重连生效，双向读写本机剪贴板。")
                            .size(11.0)
                            .color(theme::text_mid()),
                    );
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("平台提示")
                            .size(11.0)
                            .color(theme::text_mid()),
                    );
                    for line in platform_notes() {
                        ui.label(
                            RichText::new(format!("· {line}"))
                                .size(11.0)
                                .color(theme::text_mid()),
                        );
                    }
                    ui.add_space(14.0);
                    let state_color = match self.host_status {
                        Some(HostStatus::Connected { .. }) => theme::success(),
                        Some(HostStatus::Error(_)) => theme::danger(),
                        _ => theme::warning(),
                    };
                    ui.label(
                        RichText::new(&self.share_message)
                            .size(11.0)
                            .color(state_color),
                    );
                });
        });
        ui.add_space(16.0);
        // 被控端始终运行，显示运行状态
        let text = match &self.host_status {
            Some(HostStatus::Connected { peer }) => format!("主控端 {peer} 已连接"),
            Some(HostStatus::Starting) => "被控端启动中…".into(),
            Some(HostStatus::WaitingPeer { .. }) => "等待主控端连接…".into(),
            _ => "被控端运行中".into(),
        };
        let button = egui::Button::new(RichText::new(text).size(14.0).strong())
            .fill(theme::accent_dark())
            .corner_radius(10)
            .sense(Sense::hover())
            .min_size(Vec2::new(220.0, 42.0));
        ui.add(button);
    }

    #[allow(dead_code)]
    fn settings_page_legacy(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        ui.label(RichText::new("设置").size(28.0).strong());
        ui.add_space(4.0);
        ui.label(
            RichText::new("这些设置只保存在本机，不会上传。")
                .size(13.0)
                .color(theme::text_mid()),
        );
        ui.add_space(20.0);
        Frame::new()
            .fill(theme::panel())
            .stroke(Stroke::new(1.0_f32, theme::border()))
            .corner_radius(16)
            .inner_margin(24)
            .show(ui, |ui| {
                egui::Grid::new("settings-grid")
                    .num_columns(2)
                    .spacing([28.0, 16.0])
                    .show(ui, |ui| {
                        ui.label("中继服务器 IP");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.settings.relay_url)
                                    .desired_width(360.0),
                            )
                            .changed()
                        {
                            self.schedule_save();
                        }
                        ui.end_row();
                        ui.label("设备名称");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.settings.display_name)
                                    .desired_width(360.0),
                            )
                            .changed()
                        {
                            self.schedule_save();
                        }
                        ui.end_row();
                        ui.label("目标帧率");
                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut self.settings.target_fps,
                                    crate::repository::settings_repository::MIN_TARGET_FPS
                                        ..=crate::repository::settings_repository::MAX_TARGET_FPS,
                                )
                                .suffix(" fps"),
                            )
                            .changed()
                        {
                            self.schedule_save();
                            self.sync_quality();
                        }
                        ui.end_row();
                        ui.label("断线重连");
                        if ui
                            .checkbox(&mut self.settings.auto_reconnect, "连接中断后自动重试")
                            .changed()
                        {
                            self.schedule_save();
                        }
                        ui.end_row();
                        ui.label("文件传输");
                        if ui
                            .checkbox(
                                &mut self.settings.allow_file_transfer,
                                "允许与被控端互传文件（默认开启）",
                            )
                            .changed()
                        {
                            self.schedule_save();
                        }
                        ui.end_row();
                        ui.label("文件目录");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.settings.file_download_dir)
                                    .hint_text("接收文件保存目录")
                                    .desired_width(360.0),
                            )
                            .changed()
                        {
                            self.schedule_save();
                        }
                        ui.end_row();
                        ui.label("共享目录");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.settings.file_share_dir)
                                    .hint_text("被控时可被下载的目录，留空则不下发文件")
                                    .desired_width(360.0),
                            )
                            .changed()
                        {
                            self.schedule_save();
                        }
                        ui.end_row();
                        ui.label("接收配额");
                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut self.settings.file_receive_quota_gb,
                                    1..=1024,
                                )
                                .suffix(" GB"),
                            )
                            .on_hover_text(
                                "被控端接收文件目录的总量上限；同时始终保留至少 512 MiB 磁盘空间。",
                            )
                            .changed()
                        {
                            self.schedule_save();
                        }
                        ui.end_row();
                    });
            });
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if widgets::primary_button(ui, "保存设置", 130.0, 36.0, true).clicked() {
                self.settings.clamp();
                self.settings.save();
                self.push_notice("设置已保存".into(), theme::success());
            }
            ui.label(
                RichText::new(format!(
                    "版本 {} · 协议 v{}",
                    env!("CARGO_PKG_VERSION"),
                    aurora_common::proto::PROTOCOL_VERSION
                ))
                .size(11.0)
                .color(theme::text_mid()),
            );
        });
    }
}

impl eframe::App for AuroraApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.settings.ui_skin == UiSkin::FrostGlass {
            // 允许 Win11 Acrylic 背景材质透过磨砂纹理显现。
            [0.0, 0.0, 0.0, 0.0]
        } else {
            Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32()
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.native_cursor_used_prev_frame = self.native_cursor_used_this_frame;
        self.native_cursor_used_this_frame = false;
        self.sync_window_state();
        #[cfg(not(target_os = "android"))]
        self.fit_window_to_monitor(ctx);
        self.handle_close_request(ctx);
        self.drain_background_commands(ctx);
        self.poll_relay_test();
        self.poll_relay_health();
        #[cfg(not(target_os = "android"))]
        self.poll_tray_events(ctx);
        if self.quit_requested {
            self.native_cursor.clear_active();
            return;
        }
        if self.relay_setup_needed {
            self.native_cursor.clear_active();
            self.show_relay_setup_dialog(ctx);
            return;
        }
        let mut appearance_changed = false;
        if self.settings.ui_skin != self.applied_skin {
            self.applied_skin = self.settings.ui_skin;
            theme::set_active_skin_and_refresh(ctx, self.applied_skin);
            self.schedule_save();
            appearance_changed = true;
        }
        if self.settings.ui_material != self.applied_material {
            self.applied_material = self.settings.ui_material;
            self.schedule_save();
            appearance_changed = true;
        }
        if appearance_changed {
            if let Some(hwnd) = self.window_hwnd {
                theme::set_window_material(hwnd, self.applied_material, self.applied_skin);
            }
        }
        self.drain_events(ctx);
        #[cfg(not(target_os = "android"))]
        self.poll_host();
        self.enforce_connect_timeout();
        if let Some(dirty) = self.settings_dirty_since {
            if dirty.elapsed() > Duration::from_millis(700) {
                self.save_settings_now();
            }
        }
        if ctx.input(|input| {
            input.modifiers.ctrl
                && input.modifiers.alt
                && input.modifiers.shift
                && input.key_pressed(egui::Key::Q)
        }) {
            self.disconnect();
        }

        let remote_live = self.page == Page::Connect && self.status.is_live();
        // 会话结束（断开、远端关机、超时）时，绝不能让操作者滞留在无边框
        // 全屏窗口中。
        if self.remote_fullscreen && !remote_live {
            self.set_remote_fullscreen(ctx, false);
        }
        if remote_live
            && ctx.input(|input| {
                input.modifiers.ctrl
                    && input.modifiers.alt
                    && input.modifiers.shift
                    && input.key_pressed(egui::Key::F)
            })
        {
            self.toggle_remote_fullscreen(ctx);
        }
        let immersive = self.remote_fullscreen && remote_live;

        if !immersive {
            match self.settings.ui_skin {
                UiSkin::StarMist => self
                    .star_mist_background
                    .paint(ctx, self.settings.ui_material),
                UiSkin::FrostGlass => self.frost_background.paint(ctx, self.settings.ui_material),
            }
        }

        if !immersive {
            egui::TopBottomPanel::top("top-bar")
                .exact_height(64.0)
                .frame(
                    Frame::new()
                        .fill(theme::top_bar_fill())
                        .inner_margin(Margin::symmetric(22, 10)),
                )
                .show(ctx, |ui| self.top_bar(ui));
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(if immersive {
                        Color32::BLACK
                    } else {
                        Color32::TRANSPARENT
                    })
                    .inner_margin(if immersive {
                        Margin::ZERO
                    } else {
                        Margin {
                            left: 30,
                            right: 30,
                            top: 10,
                            bottom: 10,
                        }
                    }),
            )
            .show(ctx, |ui| {
                // 小窗/小屏时连接与帮助页整体滚动；设置页自身带滚动区，
                // 不套外层滚动，避免嵌套滚动冲突。
                let scrollable =
                    !remote_live && self.page != Page::Settings && ui.available_height() < 620.0;
                if scrollable {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| match self.page {
                            Page::Connect => self.connect_page(ui, ctx),
                            Page::Settings => self.settings_page(ui),
                            Page::Help => self.help_page(ui),
                        });
                } else {
                    match self.page {
                        Page::Connect => self.connect_page(ui, ctx),
                        Page::Settings => self.settings_page(ui),
                        Page::Help => self.help_page(ui),
                    }
                }
            });
        self.file_window(ctx);
        self.quit_dialog(ctx);
        self.publish_ui_snapshot(false);

        let hidden = !self.native_window_visible();
        let refresh_ms = if self.status.is_live() {
            // 解码后的帧本身已会请求重绘；周期性定时器仅在远端画面静止时刷新
            // 空闲 HUD 数值（帧率/延迟读数），因此实时会话不再按目标帧率
            // 空转重绘而白白消耗 CPU。
            if hidden {
                500
            } else {
                250
            }
        } else if matches!(
            self.status,
            ControllerStatus::Connecting
                | ControllerStatus::WaitingPeer
                | ControllerStatus::Authenticating
                | ControllerStatus::Reconnecting { .. }
        ) {
            120
        } else if hidden || self.background_config.web_ui_enabled {
            350
        } else {
            1000
        };
        if !self.native_cursor_used_this_frame {
            self.native_cursor.clear_active();
        }
        if let Some(session) = self.session.as_ref() {
            session.set_native_cursor_active(self.native_cursor_used_this_frame);
        }
        ctx.request_repaint_after(Duration::from_millis(refresh_ms));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.native_cursor.clear_cache();
        self.disconnect();
        #[cfg(not(target_os = "android"))]
        self.stop_host();
        self.settings.save();
    }
}

impl Drop for AuroraApp {
    fn drop(&mut self) {
        self.password_input.zeroize();
        self.share_password.zeroize();
        self.share_password_draft.zeroize();
    }
}

fn replace_secret(target: &mut String, next: String) {
    target.zeroize();
    *target = next;
}

fn parse_mouse_button(name: &str) -> Option<MouseButton> {
    match name.to_ascii_lowercase().as_str() {
        "left" => Some(MouseButton::Left),
        "right" => Some(MouseButton::Right),
        "middle" => Some(MouseButton::Middle),
        _ => None,
    }
}

fn parse_mouse_action(name: &str) -> Option<MouseEventKind> {
    match name.to_ascii_lowercase().as_str() {
        "down" => Some(MouseEventKind::Down),
        "up" => Some(MouseEventKind::Up),
        _ => None,
    }
}

fn combined_share_text(code: &str, password: &str) -> String {
    format!("会话码：{code}\n密码：{password}")
}

/// 从粘贴的共享卡片文本中提取会话码与密码。支持 [`combined_share_text`] 生成
/// 的格式、旧版"配对信息"格式，以及纯 "CODE PASSWORD" 组合。
fn parse_share_pair(text: &str) -> Option<(String, String)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut code = labeled_pair_value(text, &["会话码", "session code", "code"])
        .and_then(|value| aurora_common::proto::normalize_code(&value).ok());
    let mut password = labeled_pair_raw_value(text, &["密码", "password", "pass"]);
    if code.is_none() || password.is_none() {
        let tokens: Vec<&str> = text
            .split(|c: char| {
                c.is_whitespace()
                    || matches!(c, '，' | ',' | '；' | ';' | '|' | '/' | '\\' | '：' | ':')
            })
            .filter(|token| !token.is_empty())
            .collect();
        if code.is_none() {
            code = tokens
                .iter()
                .find_map(|token| aurora_common::proto::normalize_code(token).ok());
        }
        if password.is_none() {
            if let Some(code_value) = code.as_deref() {
                if let Some(idx) = tokens
                    .iter()
                    .position(|token| aurora_common::proto::normalize_code(token).ok().as_deref() == Some(code_value))
                {
                    if idx + 1 < tokens.len() {
                        password = Some(tokens[idx + 1..].join(" "));
                    }
                }
            }
        }
    }
    let code = code?;
    let password = password?;
    if aurora_common::proto::normalize_code(&password).ok().as_deref() == Some(code.as_str())
        && password.len() <= 16
    {
        return None;
    }
    Some((code, password))
}

fn labeled_pair_raw_value(text: &str, labels: &[&str]) -> Option<String> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        for label in labels {
            let needle = label.to_ascii_lowercase();
            let Some(index) = lower.find(&needle) else {
                continue;
            };
            let rest = &line[index + label.len()..];
            let rest = rest.trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, ':' | '：' | '=' | '＝')
            });
            return Some(rest.trim().to_string());
        }
    }
    None
}

fn labeled_pair_value(text: &str, labels: &[&str]) -> Option<String> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        for label in labels {
            let needle = label.to_ascii_lowercase();
            let Some(index) = lower.find(&needle) else {
                continue;
            };
            let rest = &line[index + label.len()..];
            let rest = rest.trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, ':' | '：' | '=' | '＝')
            });
            let value = rest
                .split(|c: char| c.is_whitespace() || matches!(c, '，' | ',' | '；' | ';'))
                .next()
                .unwrap_or("")
                .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn ui_command_name(command: &UiCommand) -> &'static str {
    match command {
        UiCommand::ShowWindow => "show_window",
        UiCommand::HideWindow => "hide_window",
        UiCommand::ToggleWindow => "toggle_window",
        UiCommand::Quit => "quit",
        UiCommand::SaveSettings { .. } => "save_settings",
        UiCommand::ShareStart => "share_start",
        UiCommand::ShareStop => "share_stop",
        UiCommand::ShareRegenerate => "share_regenerate",
        UiCommand::Connect { .. } => "connect",
        UiCommand::Disconnect => "disconnect",
        UiCommand::SelectMonitor { .. } => "select_monitor",
        UiCommand::RequestKeyframe => "request_keyframe",
        UiCommand::PointerMove { .. } => "pointer_move",
        UiCommand::MouseButton { .. } => "mouse_button",
        UiCommand::Wheel { .. } => "wheel",
        UiCommand::Key { .. } => "key",
        UiCommand::TextInput { .. } => "text_input",
    }
}

fn initial_page() -> Page {
    match std::env::var("AURORA_START_PAGE").as_deref() {
        Ok("settings") => Page::Settings,
        _ => Page::Connect,
    }
}

#[allow(dead_code)]
fn column_width(ui: &egui::Ui) -> f32 {
    (ui.available_width() - 4.0).max(80.0)
}

fn human_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let value = bytes as f64;
    if value >= GIB {
        format!("{:.2} GiB", value / GIB)
    } else if value >= MIB {
        format!("{:.1} MiB", value / MIB)
    } else if value >= KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn platform_notes() -> Vec<&'static str> {
    if cfg!(target_os = "windows") {
        vec![
            "Windows 采集通常无需额外授权",
            "程序启动时通过 UAC 安装 LocalSystem 安全桌面服务",
            "Win+L 锁屏、UAC 安全桌面与管理员窗口均可完整显示和远程键鼠操作",
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            "程序启动时统一请求「屏幕录制」与「辅助功能」权限",
            "运行期间不会再次请求这两项授权；变更后请重启应用",
        ]
    } else {
        vec![
            "远程键鼠需要从图形桌面登录到 X11 会话",
            "Wayland 的屏幕采集取决于合成器",
        ]
    }
}

fn security_badge(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(148.0, 32.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 99.0, theme::glass_fill(false));
    ui.painter().rect_stroke(
        rect,
        99.0,
        Stroke::new(1.0_f32, theme::glass_stroke_soft()),
        egui::StrokeKind::Inside,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            egui::pos2(rect.left() + 18.0, rect.center().y),
            Vec2::splat(13.0),
        ),
        icons::Icon::Shield,
        theme::success(),
        1.4,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 31.0, rect.top() + 7.0),
        Align2::LEFT_TOP,
        "NOISE XX",
        FontId::proportional(8.5),
        theme::success(),
    );
    ui.painter().text(
        egui::pos2(rect.left() + 31.0, rect.top() + 18.0),
        Align2::LEFT_TOP,
        "ChaCha20-Poly1305",
        FontId::proportional(8.0),
        theme::text_low(),
    );
}

/// 极简 Markdown 渲染：标题、列表、编号、代码块、表格行（等宽原文）与
/// 行内 `code` / **加粗**。仅服务于内嵌文档，不追求完整 Markdown 兼容。
fn md_view(ui: &mut egui::Ui, text: &str) {
    let mut fence: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim_end();
        if let Some(buffer) = &mut fence {
            if line.trim() == "```" {
                let content = std::mem::take(buffer);
                fence = None;
                md_code_block(ui, &content);
            } else {
                buffer.push('\n');
                buffer.push_str(line);
            }
            continue;
        }
        if line.trim() == "```" {
            fence = Some(String::new());
        } else if line.is_empty() {
            ui.add_space(3.0);
        } else if let Some(heading) = line.strip_prefix("### ") {
            ui.add_space(8.0);
            md_spans(ui, heading, 13.0, theme::text_hi(), true);
        } else if let Some(heading) = line.strip_prefix("## ") {
            ui.add_space(10.0);
            md_spans(ui, heading, 15.5, theme::text_hi(), true);
        } else if let Some(heading) = line.strip_prefix("# ") {
            ui.add_space(12.0);
            md_spans(ui, heading, 18.0, theme::accent_ice(), true);
        } else if let Some(body) = line.strip_prefix("- ") {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                ui.label(
                    RichText::new("· ")
                        .size(11.5)
                        .strong()
                        .color(theme::accent()),
                );
                md_spans(ui, body, 11.5, theme::text_hi(), false);
            });
        } else if line == "---" {
            ui.add_space(2.0);
            ui.separator();
            ui.add_space(2.0);
        } else if line.trim_start().starts_with('|') {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(line)
                        .monospace()
                        .size(10.0)
                        .color(theme::text_mid()),
                );
            });
        } else if let Some((number, rest)) = line.split_once(". ").filter(|(number, _)| {
            !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit())
        }) {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                ui.label(
                    RichText::new(format!("{number} "))
                        .monospace()
                        .size(11.0)
                        .color(theme::accent()),
                );
                md_spans(ui, rest, 11.5, theme::text_hi(), false);
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                md_spans(ui, line, 11.5, theme::text_hi(), false);
            });
        }
    }
    if let Some(content) = fence {
        md_code_block(ui, &content);
    }
}

/// 在当前布局中逐段输出行内文本：`code`、**加粗** 与普通文本。
fn md_spans(ui: &mut egui::Ui, line: &str, size: f32, color: Color32, heading: bool) {
    ui.spacing_mut().item_spacing.x = 0.0;
    for (index, segment) in line.split('`').enumerate() {
        if index % 2 == 1 {
            ui.label(
                RichText::new(segment)
                    .monospace()
                    .size(size)
                    .color(theme::accent_ice()),
            );
            continue;
        }
        let mut rest = segment;
        loop {
            let Some(start) = rest.find("**") else {
                if !rest.is_empty() {
                    let text = RichText::new(rest).size(size).color(color);
                    ui.label(if heading { text.strong() } else { text });
                }
                break;
            };
            if !rest[..start].is_empty() {
                let text = RichText::new(&rest[..start]).size(size).color(color);
                ui.label(if heading { text.strong() } else { text });
            }
            rest = &rest[start + 2..];
            match rest.find("**") {
                Some(end) => {
                    ui.label(
                        RichText::new(&rest[..end])
                            .size(size)
                            .strong()
                            .color(theme::accent()),
                    );
                    rest = &rest[end + 2..];
                }
                None => {
                    let text = RichText::new(rest).size(size).color(color);
                    ui.label(if heading { text.strong() } else { text });
                    break;
                }
            }
        }
    }
}

fn md_code_block(ui: &mut egui::Ui, content: &str) {
    Frame::new()
        .fill(theme::panel())
        .stroke(Stroke::new(1.0_f32, theme::border()))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.label(
                RichText::new(content.trim_end())
                    .monospace()
                    .size(10.0)
                    .color(theme::text_mid()),
            );
        });
    ui.add_space(4.0);
}

#[cfg(not(target_os = "android"))]
fn code_groups(code: &str) -> Vec<String> {
    let parts: Vec<&str> = code.split('-').filter(|part| !part.is_empty()).collect();
    if parts.len() == 3 {
        return parts.into_iter().map(str::to_string).collect();
    }
    let clean: String = code
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    let chunk = clean.len().div_ceil(3).max(1);
    let mut groups = Vec::new();
    for piece in clean.as_bytes().chunks(chunk) {
        groups.push(String::from_utf8_lossy(piece).to_string());
    }
    while groups.len() < 3 {
        groups.push("—".into());
    }
    groups.truncate(3);
    groups
}

#[cfg(not(target_os = "android"))]
fn paint_path_visual(ui: &mut egui::Ui, active: bool) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 46.0), Sense::hover());
    let y = rect.top() + 15.0;
    let left = rect.left() + 34.0;
    let mid = rect.center().x;
    let right = rect.right() - 34.0;
    let line = if active {
        Color32::from_rgba_unmultiplied(
            theme::success().r(),
            theme::success().g(),
            theme::success().b(),
            105,
        )
    } else {
        theme::glass_stroke()
    };
    ui.painter().line_segment(
        [egui::pos2(left, y), egui::pos2(right, y)],
        Stroke::new(1.0_f32, line),
    );
    for (x, label) in [(left, "中继"), (mid, "Noise 加密"), (right, "本机屏幕")] {
        ui.painter().circle_filled(egui::pos2(x, y), 3.5, line);
        ui.painter()
            .circle_stroke(egui::pos2(x, y), 6.0, Stroke::new(1.0_f32, line));
        ui.painter().text(
            egui::pos2(x, y + 22.0),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(8.5),
            if active {
                theme::text_mid()
            } else {
                theme::text_disabled()
            },
        );
    }
}

fn paint_hud_panel(ui: &egui::Ui, rect: Rect) {
    ui.painter()
        .rect_filled(rect, 12.0, theme::tokens().top_bar_fill);
    ui.painter().rect_stroke(
        rect,
        12.0,
        Stroke::new(1.0_f32, theme::glass_stroke()),
        egui::StrokeKind::Inside,
    );
}

fn settings_group(
    ui: &mut egui::Ui,
    title: &str,
    icon: icons::Icon,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    glass::panel(ui, false, |ui| {
        ui.horizontal(|ui| {
            icons::icon(ui, icon, 14.0, theme::accent());
            ui.label(RichText::new(title).size(14.0).strong());
        });
        ui.add_space(6.0);
        widgets::divider(ui);
        ui.add_space(6.0);
        add_contents(ui);
    });
}

fn settings_row(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    control: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(label).size(11.5).color(theme::text_hi()));
            if !hint.is_empty() {
                ui.label(RichText::new(hint).size(9.0).color(theme::text_disabled()));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            changed = control(ui);
        });
    });
    ui.add_space(2.0);
    changed
}

fn settings_text_row(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    value: &mut String,
    placeholder: &str,
    width: f32,
) -> bool {
    settings_row(ui, label, hint, |ui| {
        widgets::text_input(
            ui,
            value,
            placeholder,
            width,
            FontId::proportional(11.0),
            false,
        )
        .changed()
    })
}

/// 将被控端物理像素光标热点坐标映射到控制端画面矩形 `image_rect`。
/// 使用 `map_to_screen` 的精确逆变换 `(physical - 1)`，避免边角 1px 累积偏差。
fn remote_cursor_screen_pos(
    cursor: CursorState,
    monitor: Option<aurora_common::proto::MonitorInfo>,
    frame_size: [usize; 2],
    image_rect: Rect,
) -> Option<egui::Pos2> {
    let [frame_w, frame_h] = frame_size;
    if frame_w == 0 || frame_h == 0 || image_rect.width() <= 0.0 || image_rect.height() <= 0.0 {
        return None;
    }
    let (physical_w, physical_h) = match monitor {
        Some(monitor) if monitor.width > 0 && monitor.height > 0 => {
            (monitor.width as f32, monitor.height as f32)
        }
        _ => (frame_w as f32, frame_h as f32),
    };
    let denom_x = (physical_w - 1.0).max(1.0);
    let denom_y = (physical_h - 1.0).max(1.0);
    let norm_x = (cursor.x as f32 / denom_x).clamp(0.0, 1.0);
    let norm_y = (cursor.y as f32 / denom_y).clamp(0.0, 1.0);
    Some(egui::pos2(
        image_rect.left() + norm_x * image_rect.width(),
        image_rect.top() + norm_y * image_rect.height(),
    ))
}

/// 按物理显示分辨率与 `image_rect` 的实际比例缩放光标精灵尺寸和热点偏移。
#[allow(clippy::too_many_arguments)]
fn remote_cursor_sprite_rect(
    hotspot: egui::Pos2,
    width: u16,
    height: u16,
    hotspot_x: u16,
    hotspot_y: u16,
    physical_w: f32,
    physical_h: f32,
    image_rect: Rect,
) -> Rect {
    let scale_x = image_rect.width() / physical_w.max(1.0);
    let scale_y = image_rect.height() / physical_h.max(1.0);
    let top_left = egui::pos2(
        hotspot.x - f32::from(hotspot_x) * scale_x,
        hotspot.y - f32::from(hotspot_y) * scale_y,
    );
    let size = Vec2::new(f32::from(width) * scale_x, f32::from(height) * scale_y);
    Rect::from_min_size(top_left, size)
}

/// 远程光标呈现模式：优先使用本地硬件光标（零网络回显延迟）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RemoteCursorMode {
    /// Windows 系统硬件光标平面 + 远端光标形态同步（零延迟）。
    NativeHardware,
    /// 非 Windows 回退：隐藏本地系统光标，在本地实时 `pointer_pos` 处绘制远端形态精灵。
    LocalTrackedSprite,
    /// 被控端明确隐藏了光标（`visible == false`），指针在画面内时隐藏。
    HiddenByHost,
    /// 画面内已烧录光标（安全桌面交互或被控端 `--record`）：仅隐藏本地光标。
    BurnedIn,
    /// 指针在画面外 / HUD / 弹窗上：正常显示本地 UI 光标，并在画面内被动显示远端光标位置。
    PassiveRemote,
}

const POINTER_SEND_INTERVAL: Duration = Duration::from_millis(8);

fn pointer_move_wait(
    last_sent_at: Option<Instant>,
    now: Instant,
    min_interval: Duration,
) -> Option<Duration> {
    let elapsed = now.saturating_duration_since(last_sent_at?);
    if elapsed >= min_interval {
        None
    } else {
        Some(min_interval - elapsed)
    }
}

fn cursor_shape_request_needed(
    cursor: CursorState,
    shapes: &HashMap<u64, CursorSprite>,
    last_req: Option<(u64, Instant)>,
    now: Instant,
) -> bool {
    if !cursor.visible || cursor.hash == 0 || shapes.contains_key(&cursor.hash) {
        return false;
    }
    last_req
        .map(|(hash, at)| hash != cursor.hash || now.duration_since(at) >= Duration::from_secs(1))
        .unwrap_or(true)
}

#[allow(clippy::too_many_arguments)]
fn resolve_remote_cursor_mode(
    live: bool,
    has_texture: bool,
    in_active_picture: bool,
    secure_desktop: bool,
    secure_interactive: bool,
    has_remote_cursor_meta: bool,
    remote_cursor_visible: bool,
    native_hardware_supported: bool,
) -> RemoteCursorMode {
    if !live || !has_texture || !in_active_picture || (secure_desktop && !secure_interactive) {
        return RemoteCursorMode::PassiveRemote;
    }
    if secure_desktop || !has_remote_cursor_meta {
        return RemoteCursorMode::BurnedIn;
    }
    if !remote_cursor_visible {
        return RemoteCursorMode::HiddenByHost;
    }
    if native_hardware_supported {
        RemoteCursorMode::NativeHardware
    } else {
        RemoteCursorMode::LocalTrackedSprite
    }
}

/// 当远端光标形态 PNG 尚未到达时在热点处绘制清晰箭头兜底，避免隐藏本地光标后指针消失。
fn paint_fallback_cursor(painter: &egui::Painter, hotspot: egui::Pos2) {
    let points = vec![
        hotspot,
        hotspot + Vec2::new(0.0, 16.0),
        hotspot + Vec2::new(4.2, 12.6),
        hotspot + Vec2::new(7.4, 18.8),
        hotspot + Vec2::new(9.8, 17.6),
        hotspot + Vec2::new(6.8, 11.4),
        hotspot + Vec2::new(11.6, 11.4),
    ];
    painter.add(egui::Shape::convex_polygon(
        points,
        Color32::WHITE,
        Stroke::new(1.2_f32, Color32::from_rgb(16, 20, 28)),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_pointer_names_are_strictly_validated() {
        assert_eq!(parse_mouse_button("left"), Some(MouseButton::Left));
        assert_eq!(parse_mouse_button("Right"), Some(MouseButton::Right));
        assert_eq!(parse_mouse_button("middle"), Some(MouseButton::Middle));
        assert_eq!(parse_mouse_button("side"), None);
        assert_eq!(parse_mouse_action("down"), Some(MouseEventKind::Down));
        assert_eq!(parse_mouse_action("UP"), Some(MouseEventKind::Up));
        assert_eq!(parse_mouse_action("move"), None);
    }

    #[test]
    fn share_pair_copy_can_be_pasted_into_the_code_field() {
        let expected = ("123456789".to_string(), "Abcdef1234567890".to_string());
        assert_eq!(
            parse_share_pair(&combined_share_text("123456789", "Abcdef1234567890")),
            Some(expected.clone())
        );
        assert_eq!(
            parse_share_pair("123456789\nAbcdef1234567890"),
            Some(expected.clone())
        );
        assert_eq!(
            parse_share_pair(
                "Aurora Desk\n会话码：123456789\n密码：Abcdef1234567890\n中继：127.0.0.1:8765"
            ),
            Some(expected)
        );
        assert_eq!(
            parse_share_pair("会话码：123456789\n密码："),
            Some(("123456789".to_string(), "".to_string()))
        );
        assert_eq!(
            parse_share_pair("会话码：123456789\n密码：123!@#"),
            Some(("123456789".to_string(), "123!@#".to_string()))
        );
        assert_eq!(parse_share_pair("123456789"), None);
    }

    fn frame(seq: u64, patch: bool) -> RemoteFrame {
        RemoteFrame {
            session_id: 1,
            seq,
            timestamp_ms: seq,
            monitor_id: 0,
            frame_width: 8,
            frame_height: 8,
            x: if patch { 4 } else { 0 },
            y: if patch { 4 } else { 0 },
            width: if patch { 4 } else { 8 },
            height: if patch { 4 } else { 8 },
            rgba: vec![0; if patch { 4 * 4 * 4 } else { 8 * 8 * 4 }],
            nv12: None,
            codec: aurora_common::proto::Codec::Jpeg,
            jpeg: Vec::new(),
            received_at: Instant::now(),
            jpeg_bytes: 0,
            via_p2p: false,
        }
    }

    #[test]
    fn batch_selection_keeps_keyframe_and_all_newer_patches_in_order() {
        // 关键帧后的每个局部帧都必须叠加，不能只留最后一个。
        let picked = select_batch_frames(
            Some(frame(10, false)),
            vec![frame(13, true), frame(11, true), frame(12, true)],
        );
        assert_eq!(
            picked
                .iter()
                .map(|frame| (frame.seq, frame.is_full()))
                .collect::<Vec<_>>(),
            vec![(10, true), (11, false), (12, false), (13, false)]
        );
    }

    #[test]
    fn batch_selection_drops_patches_older_than_keyframe() {
        let picked = select_batch_frames(
            Some(frame(10, false)),
            vec![frame(12, true), frame(9, true), frame(11, true)],
        );
        assert_eq!(
            picked.iter().map(|frame| frame.seq).collect::<Vec<_>>(),
            vec![10, 11, 12]
        );
    }

    #[test]
    fn batch_selection_without_keyframe_keeps_every_patch_in_order() {
        let picked =
            select_batch_frames(None, vec![frame(7, true), frame(5, true), frame(6, true)]);
        assert_eq!(
            picked.iter().map(|frame| frame.seq).collect::<Vec<_>>(),
            vec![5, 6, 7]
        );
    }

    #[test]
    fn batch_selection_deduplicates_patches_from_both_paths() {
        let picked = select_batch_frames(
            Some(frame(10, false)),
            vec![frame(12, true), frame(11, true), frame(12, true)],
        );
        assert_eq!(
            picked.iter().map(|frame| frame.seq).collect::<Vec<_>>(),
            vec![10, 11, 12]
        );
    }

    #[test]
    fn batch_selection_empty_batch_is_empty() {
        assert!(select_batch_frames(None, Vec::new()).is_empty());
    }

    #[test]
    fn partial_patches_wait_for_a_keyframe_after_a_gap_or_decode_failure() {
        assert!(!partial_patch_can_apply(10, 12, true, false));
        assert!(!partial_patch_can_apply(10, 11, false, false));
        assert!(!partial_patch_can_apply(10, 11, true, true));
        assert!(!partial_patch_can_apply(0, 1, true, false));
        assert!(partial_patch_can_apply(10, 11, true, false));
    }

    #[test]
    fn remote_cursor_mapping_matches_physical_inverse_and_scales_sprite() {
        let monitor = aurora_common::proto::MonitorInfo {
            id: 1,
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
            scale_factor: 1.5,
        };
        let image_rect = Rect::from_min_size(egui::pos2(100.0, 50.0), Vec2::new(1920.0, 1080.0));
        // 4K 边界热点精确落在画面矩形四角。
        let top_left = CursorState {
            monitor_id: 1,
            x: 0,
            y: 0,
            visible: true,
            hash: 1,
        };
        let bottom_right = CursorState {
            monitor_id: 1,
            x: 3839,
            y: 2159,
            visible: true,
            hash: 1,
        };
        assert_eq!(
            remote_cursor_screen_pos(top_left, Some(monitor), [1920, 1080], image_rect),
            Some(egui::pos2(100.0, 50.0))
        );
        assert_eq!(
            remote_cursor_screen_pos(bottom_right, Some(monitor), [1920, 1080], image_rect),
            Some(egui::pos2(2020.0, 1130.0))
        );
        // 精灵按物理分辨率 3840x2160 -> 1920x1080 (0.5x) 缩放，而不是投递分辨率 1.0x。
        let hotspot = egui::pos2(500.0, 300.0);
        let sprite = remote_cursor_sprite_rect(hotspot, 32, 32, 10, 8, 3840.0, 2160.0, image_rect);
        assert_eq!(sprite.min, egui::pos2(495.0, 296.0));
        assert_eq!(sprite.size(), Vec2::new(16.0, 16.0));
    }

    #[test]
    fn remote_cursor_sprite_scales_when_upscaled_in_fullscreen() {
        let image_rect = Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(2560.0, 1440.0));
        let hotspot = egui::pos2(1000.0, 500.0);
        let sprite = remote_cursor_sprite_rect(hotspot, 32, 32, 8, 8, 1280.0, 720.0, image_rect);
        assert_eq!(sprite.min, egui::pos2(984.0, 484.0));
        assert_eq!(sprite.size(), Vec2::new(64.0, 64.0));
    }

    #[test]
    fn remote_cursor_mode_covers_all_states() {
        // Windows 正常远控画面内：本地硬件光标 + 形态同步（保持 CursorIcon::Default）。
        assert_eq!(
            resolve_remote_cursor_mode(true, true, true, false, false, true, true, true),
            RemoteCursorMode::NativeHardware
        );
        // 非 Windows 正常远控画面内：本地实时精灵（隐藏系统光标）。
        assert_eq!(
            resolve_remote_cursor_mode(true, true, true, false, false, true, true, false),
            RemoteCursorMode::LocalTrackedSprite
        );
        // 被控端隐藏光标时（如全屏游戏/视频）。
        assert_eq!(
            resolve_remote_cursor_mode(true, true, true, false, false, true, false, true),
            RemoteCursorMode::HiddenByHost
        );
        // 烧录光标路径（安全桌面交互或无光标元数据，如 --record）。
        assert_eq!(
            resolve_remote_cursor_mode(true, true, true, true, true, true, true, true),
            RemoteCursorMode::BurnedIn
        );
        assert_eq!(
            resolve_remote_cursor_mode(true, true, true, false, false, false, true, true),
            RemoteCursorMode::BurnedIn
        );
        // 画面外 / 断连 / 无纹理 / 不可交互安全桌面：被动远端模式，保留正常 UI 光标。
        assert_eq!(
            resolve_remote_cursor_mode(false, true, true, false, false, true, true, true),
            RemoteCursorMode::PassiveRemote
        );
        assert_eq!(
            resolve_remote_cursor_mode(true, false, true, false, false, true, true, true),
            RemoteCursorMode::PassiveRemote
        );
        assert_eq!(
            resolve_remote_cursor_mode(true, true, false, false, false, true, true, true),
            RemoteCursorMode::PassiveRemote
        );
        assert_eq!(
            resolve_remote_cursor_mode(true, true, true, true, false, true, true, true),
            RemoteCursorMode::PassiveRemote
        );
    }

    #[test]
    fn remote_canvas_keeps_os_cursor_in_native_mode_and_hides_in_fallback_mode() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "test-remote",
            egui::ColorImage::example(),
            egui::TextureOptions::LINEAR,
        );
        let run_frame =
            |pos: Option<egui::Pos2>, native_supported: bool| -> (egui::CursorIcon, Rect, Rect) {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        Vec2::new(800.0, 600.0),
                    )),
                    ..Default::default()
                };
                if let Some(pos) = pos {
                    input.events.push(egui::Event::PointerMoved(pos));
                }
                let mut image_rect = Rect::NOTHING;
                let mut blocked = Rect::NOTHING;
                let output = ctx.run(input, |ctx| {
                    egui::CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ctx, |ui| {
                            let (canvas, response) =
                                ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
                            image_rect =
                                Rect::from_center_size(canvas.center(), Vec2::new(600.0, 400.0));
                            blocked = Rect::from_min_size(
                                image_rect.left_top() + Vec2::new(10.0, 10.0),
                                Vec2::new(120.0, 40.0),
                            );
                            ui.painter().image(
                                texture.id(),
                                image_rect,
                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                            let pointer_pos = ctx.input(|input| {
                                input
                                    .pointer
                                    .hover_pos()
                                    .or_else(|| input.pointer.interact_pos())
                            });
                            let in_active_picture = (response.hovered() || response.dragged())
                                && !ctx.memory(|memory| memory.any_popup_open())
                                && pointer_pos.is_some_and(|p| {
                                    image_rect.contains(p) && !blocked.contains(p)
                                });
                            let mode = resolve_remote_cursor_mode(
                                true,
                                true,
                                in_active_picture,
                                false,
                                false,
                                true,
                                true,
                                native_supported,
                            );
                            match mode {
                                RemoteCursorMode::NativeHardware => {
                                    ctx.set_cursor_icon(egui::CursorIcon::Default);
                                }
                                RemoteCursorMode::LocalTrackedSprite
                                | RemoteCursorMode::HiddenByHost
                                | RemoteCursorMode::BurnedIn => {
                                    ctx.set_cursor_icon(egui::CursorIcon::None);
                                }
                                RemoteCursorMode::PassiveRemote => {
                                    if response.hovered()
                                        && !pointer_pos.is_some_and(|p| blocked.contains(p))
                                    {
                                        ctx.set_cursor_icon(egui::CursorIcon::Default);
                                    }
                                }
                            }
                        });
                });
                (output.platform_output.cursor_icon, image_rect, blocked)
            };

        let (_, image_rect, blocked) = run_frame(None, false);
        let (inside_fallback, _, _) = run_frame(Some(image_rect.center()), false);
        assert_eq!(inside_fallback, egui::CursorIcon::None);

        let (inside_native, _, _) = run_frame(Some(image_rect.center()), true);
        assert_eq!(inside_native, egui::CursorIcon::Default);

        let (blocked_icon, _, _) = run_frame(Some(blocked.center()), false);
        assert_eq!(blocked_icon, egui::CursorIcon::Default);

        let outside = egui::pos2(10.0, 10.0);
        assert!(!image_rect.contains(outside));
        let (outside_icon, _, _) = run_frame(Some(outside), false);
        assert_eq!(outside_icon, egui::CursorIcon::Default);
    }

    #[test]
    fn pointer_move_throttle_returns_remaining_wait_until_interval_elapses() {
        let now = Instant::now();
        assert_eq!(pointer_move_wait(None, now, POINTER_SEND_INTERVAL), None);
        assert_eq!(
            pointer_move_wait(Some(now), now + Duration::from_millis(3), POINTER_SEND_INTERVAL),
            Some(Duration::from_millis(5))
        );
        assert_eq!(
            pointer_move_wait(Some(now), now + POINTER_SEND_INTERVAL, POINTER_SEND_INTERVAL),
            None
        );
    }

    #[test]
    fn cursor_shape_request_ignores_zero_hash_from_secure_desktop() {
        let shapes = HashMap::new();
        let now = Instant::now();
        let zero = CursorState {
            monitor_id: 1,
            x: 100,
            y: 100,
            visible: true,
            hash: 0,
        };
        assert!(!cursor_shape_request_needed(zero, &shapes, None, now));

        let real = CursorState { hash: 42, ..zero };
        assert!(cursor_shape_request_needed(real, &shapes, None, now));
        assert!(!cursor_shape_request_needed(
            real,
            &shapes,
            Some((42, now)),
            now + Duration::from_millis(500)
        ));
        assert!(cursor_shape_request_needed(
            real,
            &shapes,
            Some((42, now)),
            now + Duration::from_secs(1)
        ));
    }
}
