use std::time::{Duration, Instant};

use aurora_host::{HostConfig, HostSession, HostStatus};
use aurora_proto::{generate_password, generate_session_code, MouseButton, MouseEventKind};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Rect, RichText,
    Sense, Stroke, Vec2,
};
use zeroize::Zeroize;

use crate::input::{key_event_from_key, modifier_events, shortcut_modifier_active};
use crate::session::{
    ControllerCommand, ControllerConfig, ControllerEvent, ControllerSession, ControllerStatus,
    FileDirection, TransportStats,
};
use crate::settings::Settings;
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Connect,
    Share,
    Settings,
}

struct RemoteView {
    texture: Option<egui::TextureHandle>,
    size: [usize; 2],
    last_seq: u64,
    last_frame_at: Option<Instant>,
    jpeg_bytes: usize,
    fps_estimate: f32,
    bandwidth_kbps: f32,
    latency_ms: Option<u32>,
    command_monitor: u32,
    remote_monitors: Vec<aurora_proto::MonitorInfo>,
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

impl Default for RemoteView {
    fn default() -> Self {
        Self {
            texture: None,
            size: [0, 0],
            last_seq: 0,
            last_frame_at: None,
            jpeg_bytes: 0,
            fps_estimate: 0.0,
            bandwidth_kbps: 0.0,
            latency_ms: None,
            command_monitor: 0,
            remote_monitors: Vec::new(),
        }
    }
}

impl RemoteView {
    fn begin_session(&mut self) {
        self.last_seq = 0;
        self.last_frame_at = None;
        self.fps_estimate = 0.0;
        self.bandwidth_kbps = 0.0;
    }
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
    session: Option<ControllerSession>,
    status: ControllerStatus,
    transport: Option<TransportStats>,
    remote: RemoteView,
    share_code: String,
    share_password: String,
    share_running: bool,
    share_message: String,
    host_session: Option<HostSession>,
    host_status: Option<HostStatus>,
    mask_secrets: bool,
    notices: Vec<(Instant, String, Color32)>,
    last_modifiers: egui::Modifiers,
    last_pointer_sent: Option<Instant>,
    pending_pointer: Option<(u32, f64, f64)>,
    file_window_open: bool,
    file_upload_path: String,
    file_offers: Vec<FileOfferView>,
    file_transfers: Vec<FileTransferView>,
}

impl AuroraApp {
    pub fn new(cc: &eframe::CreationContext<'_>, runtime: tokio::runtime::Handle) -> Self {
        theme::apply(&cc.egui_ctx);
        let settings = Settings::load();
        Self {
            runtime,
            page: initial_page(),
            settings,
            settings_dirty_since: None,
            code_input: String::new(),
            password_input: String::new(),
            show_password: false,
            connect_error: None,
            session: None,
            status: ControllerStatus::Stopped("尚未连接".into()),
            transport: None,
            remote: RemoteView::default(),
            share_code: generate_session_code(),
            share_password: generate_password(),
            share_running: false,
            share_message: "启动后，把会话码和密码发给对方。".into(),
            host_session: None,
            host_status: None,
            mask_secrets: std::env::var_os("AURORA_MASK_SECRETS").is_some(),
            notices: Vec::new(),
            last_modifiers: egui::Modifiers::default(),
            last_pointer_sent: None,
            pending_pointer: None,
            file_window_open: false,
            file_upload_path: String::new(),
            file_offers: Vec::new(),
            file_transfers: Vec::new(),
        }
    }

    fn poll_host(&mut self) {
        let Some(session) = self.host_session.as_ref() else {
            return;
        };
        let mut status = session.status_rx();
        if status.has_changed().unwrap_or(false) {
            let current = status.borrow_and_update().clone();
            self.share_message = match &current {
                HostStatus::Starting => "正在启动被控端…".into(),
                HostStatus::WaitingPeer { .. } => "被控端已就绪，正在等待主控端连接。".into(),
                HostStatus::Connected { peer } => {
                    format!("主控端 {peer} 已连接，屏幕与键鼠已授权。")
                }
                HostStatus::Error(error) => format!("被控端错误：{error}"),
                HostStatus::Stopped => "被控端已停止。".into(),
            };
            self.host_status = Some(current);
        }
    }

    fn start_host(&mut self) {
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
            allow_clipboard: self.settings.allow_clipboard_text,
            file_receive_dir: self
                .settings
                .allow_file_transfer
                .then(|| std::path::PathBuf::from(self.settings.file_download_dir.clone())),
            file_share_dir: self
                .settings
                .allow_file_transfer
                .then(|| std::path::PathBuf::from(self.settings.file_share_dir.clone()))
                .filter(|path| !path.as_os_str().is_empty()),
            file_receive_quota_bytes: self
                .settings
                .allow_file_transfer
                .then_some(self.settings.file_receive_quota_gb as u64 * 1024 * 1024 * 1024),
            p2p_server: Some(self.settings.p2p_server.clone()).filter(|v| !v.trim().is_empty()),
        };
        match HostSession::start_on(&self.runtime, config) {
            Ok(session) => {
                self.share_code = session.code().to_string();
                replace_secret(&mut self.share_password, session.password().to_string());
                self.host_status = Some(HostStatus::Starting);
                self.share_running = true;
                self.share_message = "被控引擎已启动，正在注册房间…".into();
                self.host_session = Some(session);
            }
            Err(error) => {
                self.share_running = false;
                self.share_message = format!("无法启动被控端：{error}");
            }
        }
    }

    fn stop_host(&mut self) {
        if let Some(session) = self.host_session.take() {
            session.abort();
        }
        self.share_running = false;
        self.host_status = None;
        self.share_message = "已停止共享。".into();
    }

    fn connect(&mut self) {
        self.connect_error = None;
        let code = aurora_proto::normalize_code(&self.code_input);
        if code.is_err() {
            self.connect_error = Some("会话码应为 XXX-XXX-XXX 格式".into());
            return;
        }
        if let Err(err) = aurora_proto::validate_password(&self.password_input) {
            self.connect_error = Some(match err {
                aurora_proto::ProtoError::InvalidPassword => {
                    "密码至少 12 位，且需包含多种字符".into()
                }
                other => other.to_string(),
            });
            return;
        }
        self.settings.clamp();
        self.disconnect();
        let config = ControllerConfig {
            relay_url: self.settings.relay_url.clone(),
            code: code.expect("validated"),
            password: self.password_input.clone(),
            client_name: self.settings.display_name.clone(),
            quality: self.settings.quality,
            max_width: self.settings.max_width,
            target_fps: self.settings.target_fps,
            input_enabled: true,
            allow_clipboard: self.settings.allow_clipboard_text,
            auto_reconnect: self.settings.auto_reconnect,
            download_dir: self
                .settings
                .allow_file_transfer
                .then(|| std::path::PathBuf::from(self.settings.file_download_dir.clone())),
            p2p_server: Some(self.settings.p2p_server.clone()).filter(|v| !v.trim().is_empty()),
        };
        self.session = Some(ControllerSession::connect(&self.runtime, config));
        self.status = ControllerStatus::Connecting;
        self.remote = RemoteView::default();
    }

    fn disconnect(&mut self) {
        if let Some(mut session) = self.session.take() {
            session.stop();
        }
        self.password_input.zeroize();
        self.transport = None;
        if self.status.is_live() {
            self.status = ControllerStatus::Stopped("已断开远程会话".into());
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        let mut frames = Vec::new();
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
                    if let ControllerStatus::Connected { monitors, .. } = &status {
                        self.remote.begin_session();
                        self.pending_pointer = None;
                        self.last_modifiers = egui::Modifiers::default();
                        self.remote.remote_monitors = monitors.clone();
                        if let Some(first) = monitors.first() {
                            self.remote.command_monitor = first.id;
                        }
                    }
                    self.status = status;
                }
                ControllerEvent::Frame(frame) => frames.push(frame),
                ControllerEvent::Latency(ms) => self.remote.latency_ms = Some(ms),
                ControllerEvent::Notice(level, text) => {
                    let color = match level {
                        aurora_proto::NoticeLevel::Info => theme::ACCENT,
                        aurora_proto::NoticeLevel::Warning => theme::WARN,
                        aurora_proto::NoticeLevel::Error => theme::DANGER,
                    };
                    notices.push((text, color));
                }
                ControllerEvent::ClipboardText(text) => {
                    clipboard_notice =
                        Some(format!("对端剪贴板更新（{} 字符）", text.chars().count()));
                }
                ControllerEvent::Transport(stats) => {
                    self.transport = Some(stats);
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
                        theme::TEAL,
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
                    self.push_notice(format!("文件传输失败: {name} · {error}"), theme::DANGER);
                }
            }
        }
        for (text, color) in notices {
            self.push_notice(text, color);
        }
        if let Some(text) = clipboard_notice {
            self.push_notice(text, theme::MUTED);
        }
        for frame in frames {
            if !crate::session::accepts_frame(self.remote.last_seq, frame.seq) {
                continue;
            }
            self.remote.last_seq = frame.seq;
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [frame.width as usize, frame.height as usize],
                &frame.rgba,
            );
            self.remote.size = [frame.width as usize, frame.height as usize];
            self.remote.jpeg_bytes = frame.jpeg_bytes;
            if let Some(texture) = self.remote.texture.as_mut() {
                texture.set(image, egui::TextureOptions::LINEAR);
            } else {
                self.remote.texture =
                    Some(ctx.load_texture("remote-frame", image, egui::TextureOptions::LINEAR));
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
        }
    }

    fn push_notice(&mut self, text: String, color: Color32) {
        self.notices.push((Instant::now(), text, color));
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

    fn current_monitor(&self) -> Option<aurora_proto::MonitorInfo> {
        self.remote
            .remote_monitors
            .iter()
            .find(|monitor| monitor.id == self.remote.command_monitor)
            .copied()
            .or_else(|| self.remote.remote_monitors.first().copied())
    }

    fn handle_input(&mut self, ctx: &egui::Context, image_rect: Rect) {
        if !self.status.is_live() {
            return;
        }
        let Some(monitor) = self.current_monitor() else {
            return;
        };
        let modifiers = ctx.input(|input| input.modifiers);
        let modifier_events = modifier_events(self.last_modifiers, modifiers);
        self.last_modifiers = modifiers;
        if !ctx.wants_keyboard_input() {
            for event in modifier_events {
                self.send_key(event);
            }
        }

        let (pointer, any_down, primary_down, secondary_down, middle_down, scroll) =
            ctx.input(|input| {
                (
                    input.pointer.hover_pos(),
                    input.pointer.any_down(),
                    input.pointer.primary_down(),
                    input.pointer.secondary_down(),
                    input.pointer.middle_down(),
                    input.smooth_scroll_delta,
                )
            });
        let hovered = pointer.filter(|pos| image_rect.contains(*pos)).map(|pos| {
            (
                ((pos.x - image_rect.left()) / image_rect.width()).clamp(0.0, 1.0) as f64,
                ((pos.y - image_rect.top()) / image_rect.height()).clamp(0.0, 1.0) as f64,
            )
        });
        if let Some((x, y)) = hovered {
            self.queue_pointer(monitor.id, x, y);
        }

        let _ = any_down;
        if hovered.is_some() {
            self.map_button(
                ctx,
                egui::PointerButton::Primary,
                primary_down,
                MouseButton::Left,
            );
            self.map_button(
                ctx,
                egui::PointerButton::Secondary,
                secondary_down,
                MouseButton::Right,
            );
            self.map_button(
                ctx,
                egui::PointerButton::Middle,
                middle_down,
                MouseButton::Middle,
            );
        }

        if hovered.is_some() && scroll != Vec2::ZERO {
            let horizontal = (-scroll.x / 40.0).round() as i32;
            let vertical = (-scroll.y / 40.0).round() as i32;
            if horizontal != 0 || vertical != 0 {
                self.command(ControllerCommand::Wheel {
                    horizontal,
                    vertical,
                });
            }
        }

        if hovered.is_some() && !ctx.wants_keyboard_input() {
            let mut key_events = Vec::new();
            ctx.input(|input| {
                for event in &input.events {
                    match event {
                        egui::Event::Text(text)
                            if !text.is_empty() && !shortcut_modifier_active(modifiers) =>
                        {
                            key_events.push(aurora_proto::KeyEvent::Text { text: text.clone() });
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

        if self.pending_pointer.is_some()
            && self
                .last_pointer_sent
                .map(|sent| sent.elapsed() >= Duration::from_millis(16))
                .unwrap_or(true)
        {
            if let Some((monitor_id, x, y)) = self.pending_pointer.take() {
                self.command(ControllerCommand::PointerMove { monitor_id, x, y });
                self.last_pointer_sent = Some(Instant::now());
            }
        }
    }

    fn map_button(
        &mut self,
        ctx: &egui::Context,
        egui_button: egui::PointerButton,
        now_down: bool,
        button: MouseButton,
    ) {
        let was_down = ctx.input(|input| input.pointer.button_down(egui_button));
        let clicked = ctx.input(|input| {
            input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::PointerButton { button: b, pressed, .. } if *b == egui_button && *pressed))
        });
        let released = ctx.input(|input| {
            input.events.iter().any(
                |event| matches!(event, egui::Event::PointerButton { button: b, pressed, .. } if *b == egui_button && !*pressed),
            )
        });
        let _ = (was_down, now_down);
        if clicked {
            self.command(ControllerCommand::MouseButton {
                button,
                action: MouseEventKind::Down,
            });
        }
        if released {
            self.command(ControllerCommand::MouseButton {
                button,
                action: MouseEventKind::Up,
            });
        }
    }

    fn send_key(&mut self, event: aurora_proto::KeyEvent) {
        self.command(ControllerCommand::Key(event));
    }

    fn queue_pointer(&mut self, monitor_id: u32, x: f64, y: f64) {
        self.pending_pointer = Some((monitor_id, x, y));
    }

    fn command(&mut self, command: ControllerCommand) {
        if let Some(session) = self.session.as_ref() {
            if !session.try_command(command) {
                log::debug!("controller command queue is full");
            }
        }
    }

    fn schedule_save(&mut self) {
        self.settings_dirty_since = Some(Instant::now());
    }

    fn sync_quality(&mut self) {
        self.settings.clamp();
        self.command(ControllerCommand::SetQuality(aurora_proto::QualityUpdate {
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

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, CornerRadius::same(11), theme::ACCENT);
            ui.painter().circle_filled(
                rect.center(),
                8.0,
                Color32::from_rgba_unmultiplied(255, 255, 255, 210),
            );
            ui.painter()
                .circle_filled(rect.center() + Vec2::new(6.0, -5.0), 3.0, theme::ACCENT);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("Aurora Desk").size(19.0).strong());
                ui.label(
                    RichText::new("端到端加密的远程桌面")
                        .size(11.0)
                        .color(theme::MUTED),
                );
            });
            ui.add_space(26.0);
            for (page, label) in [
                (Page::Connect, "连接远程"),
                (Page::Share, "允许被控"),
                (Page::Settings, "设置"),
            ] {
                let selected = self.page == page;
                let text = RichText::new(label).size(14.0).color(if selected {
                    theme::TEXT
                } else {
                    theme::MUTED
                });
                let response = ui.add(
                    egui::Button::new(text)
                        .frame(selected)
                        .min_size(Vec2::new(82.0, 34.0)),
                );
                if response.clicked() {
                    self.page = page;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (dot, label) = match &self.status {
                    ControllerStatus::Connected { .. } => (theme::TEAL, "安全连接"),
                    ControllerStatus::Connecting
                    | ControllerStatus::WaitingPeer
                    | ControllerStatus::Authenticating => (theme::WARN, "正在连接"),
                    ControllerStatus::Reconnecting { .. } => (theme::WARN, "正在重连"),
                    ControllerStatus::AuthFailed(_) => (theme::DANGER, "认证失败"),
                    ControllerStatus::Stopped(_) => (theme::MUTED, "未连接"),
                };
                Frame::new()
                    .fill(theme::CARD)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .corner_radius(20)
                    .inner_margin(Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (dot_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 4.0, dot);
                            ui.label(RichText::new(label).size(12.0).color(theme::MUTED));
                        });
                    });
            });
        });
    }

    fn connect_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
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
                        .color(theme::MUTED),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("Noise XX · ChaCha20-Poly1305")
                        .size(11.0)
                        .color(theme::TEAL),
                );
            });
        });
        ui.add_space(22.0);
        ui.columns(2, |columns| {
            Frame::new()
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .corner_radius(16)
                .inner_margin(24)
                .show(&mut columns[0], |ui| {
                    ui.label(RichText::new("会话码").size(12.0).color(theme::MUTED));
                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.code_input)
                            .hint_text("ABC-DEF-GHJ")
                            .font(FontId::monospace(23.0))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("密码").size(12.0).color(theme::MUTED));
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
                            .hint_text("至少 12 位，由对方提供")
                            .password(!self.show_password)
                            .font(FontId::monospace(18.0))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(20.0);
                    let button = egui::Button::new(
                        RichText::new("连接").size(15.0).strong().color(Color32::WHITE),
                    )
                    .fill(theme::ACCENT)
                    .corner_radius(10)
                    .min_size(Vec2::new(column_width(ui), 44.0));
                    if ui.add(button).clicked() {
                        self.connect();
                    }
                    if let Some(error) = &self.connect_error {
                        ui.add_space(8.0);
                        ui.colored_label(theme::DANGER, error);
                    }
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("密码只用于本地派生密钥，绝不会发送到中继。")
                            .size(11.0)
                            .color(theme::MUTED),
                    );
                });
            let right = &mut columns[1];
            Frame::new()
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .corner_radius(16)
                .inner_margin(22)
                .show(right, |ui| {
                    ui.label(RichText::new("连接状态").size(12.0).color(theme::MUTED));
                    ui.add_space(10.0);
                    let (color, detail) = self.status_panel();
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 5.0, color);
                        ui.label(RichText::new(self.status.label()).size(15.0).strong());
                    });
                    ui.add_space(8.0);
                    ui.label(RichText::new(detail).size(12.0).color(theme::MUTED));
                    ui.add_space(18.0);
                    for (label, value) in [
                        ("中继", self.settings.relay_url.clone()),
                        ("画质", format!("{}% · {}p 上限", self.settings.quality, self.settings.max_width)),
                        ("帧率", format!("目标 {} fps", self.settings.target_fps)),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(label).size(11.0).color(theme::MUTED));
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
                            .color(theme::MUTED),
                    );
                });
            let _ = columns;
        });
        ui.add_space(18.0);
        self.notice_list(ui);
    }

    fn status_panel(&self) -> (Color32, String) {
        match &self.status {
            ControllerStatus::Connecting => (theme::WARN, "正在通过 WebSocket 连接中继".into()),
            ControllerStatus::WaitingPeer => (theme::WARN, "被控端尚未加入房间".into()),
            ControllerStatus::Authenticating => {
                (theme::WARN, "正在进行 Noise 握手与密码校验".into())
            }
            ControllerStatus::Connected { .. } => (theme::TEAL, "端到端加密已建立".into()),
            ControllerStatus::Reconnecting { attempt, .. } => {
                (theme::WARN, format!("第 {attempt} 次自动重连"))
            }
            ControllerStatus::AuthFailed(reason) => (theme::DANGER, reason.clone()),
            ControllerStatus::Stopped(reason) => (theme::MUTED, reason.clone()),
        }
    }

    fn notice_list(&mut self, ui: &mut egui::Ui) {
        self.notices
            .retain(|(at, _, _)| at.elapsed() < Duration::from_secs(12));
        for (_, text, color) in &self.notices {
            Frame::new()
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .corner_radius(8)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.label(RichText::new(text).size(12.0).color(*color));
                });
            ui.add_space(5.0);
        }
    }

    fn remote_session_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(self.status.label()).size(15.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let disconnect =
                    egui::Button::new(RichText::new("断开").size(13.0).color(theme::DANGER))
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
                                    let update = aurora_proto::QualityUpdate {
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
                            .map(|ms| format!("{ms} ms"))
                            .unwrap_or_else(|| "-- ms".into())
                    ))
                    .size(11.0)
                    .color(theme::MUTED),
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
        let image_rect = if let Some(texture) = &self.remote.texture {
            let size = texture.size_vec2();
            let scale = (canvas.width() / size.x)
                .min(canvas.height() / size.y)
                .min(1.0);
            let display = size * scale;
            let rect = Rect::from_center_size(canvas.center(), display);
            ui.put(rect, egui::Image::new(texture).fit_to_exact_size(display));
            rect
        } else {
            let center = canvas.center();
            ui.painter()
                .circle_stroke(center, 30.0, Stroke::new(2.0_f32, theme::ACCENT_DARK));
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                "等待画面…",
                FontId::proportional(15.0),
                theme::MUTED,
            );
            canvas
        };
        if response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        self.handle_input(ctx, image_rect);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "JPEG {} KiB · {:.1} Mbps",
                    self.remote.jpeg_bytes / 1024,
                    self.remote.bandwidth_kbps / 1000.0
                ))
                .size(11.0)
                .color(theme::MUTED),
            );
            ui.separator();
            ui.label(
                RichText::new("鼠标/键盘已接管")
                    .size(11.0)
                    .color(theme::TEAL),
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

    fn file_window(&mut self, ctx: &egui::Context) {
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
                            .color(theme::WARN),
                    );
                    return;
                }
                ui.label(
                    RichText::new(
                        "文件内容经当前 Noise 会话加密，单文件上限 4 GiB；被控端需启用文件接收或共享目录。",
                    )
                    .size(11.0)
                    .color(theme::MUTED),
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
                        .color(theme::MUTED),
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
                    ui.label(RichText::new("暂无传输").size(11.0).color(theme::MUTED));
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
                                theme::TEAL
                            } else if transfer.status.starts_with("失败") {
                                theme::DANGER
                            } else {
                                theme::MUTED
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

    fn share_page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        ui.label(RichText::new("允许远程控制").size(28.0).strong());
        ui.add_space(4.0);
        ui.label(
            RichText::new("启动后可让另一台设备通过会话码和密码查看并控制本机屏幕。")
                .size(13.0)
                .color(theme::MUTED),
        );
        ui.add_space(20.0);
        ui.columns(2, |columns| {
            Frame::new()
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .corner_radius(16)
                .inner_margin(24)
                .show(&mut columns[0], |ui| {
                    ui.label(RichText::new("本次会话").size(12.0).color(theme::MUTED));
                    ui.add_space(10.0);
                    ui.label(RichText::new("会话码").size(11.0).color(theme::MUTED));
                    ui.label(
                        RichText::new(&self.share_code)
                            .font(FontId::monospace(30.0))
                            .color(theme::TEXT),
                    );
                    ui.add_space(14.0);
                    ui.label(RichText::new("密码").size(11.0).color(theme::MUTED));
                    let password_display = if self.mask_secrets {
                        "••••••••••••".to_string()
                    } else {
                        self.share_password.clone()
                    };
                    ui.label(
                        RichText::new(password_display)
                            .font(FontId::monospace(22.0))
                            .color(theme::TEAL),
                    );
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        if ui.button("复制配对信息").clicked() {
                            let text = format!(
                                "Aurora Desk\n会话码：{}\n密码：{}\n中继：{}",
                                self.share_code, self.share_password, self.settings.relay_url
                            );
                            ui.ctx().copy_text(text);
                            self.push_notice("配对信息已复制".into(), theme::TEAL);
                        }
                        if ui.button("重新生成").clicked() {
                            if self.share_running {
                                self.stop_host();
                            }
                            self.share_code = generate_session_code();
                            replace_secret(&mut self.share_password, generate_password());
                            self.share_message = "已生成新会话码，请重新启动共享。".into();
                        }
                    });
                });
            Frame::new()
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .corner_radius(16)
                .inner_margin(24)
                .show(&mut columns[1], |ui| {
                    ui.label(RichText::new("共享选项").size(12.0).color(theme::MUTED));
                    ui.add_space(10.0);
                    if ui
                        .checkbox(&mut self.settings.allow_input, "允许远程键鼠")
                        .changed()
                    {
                        self.schedule_save();
                    }
                    if ui
                        .add(egui::Checkbox::new(
                            &mut self.settings.allow_clipboard_text,
                            "允许剪贴板文本同步（默认关闭）",
                        ))
                        .on_hover_text(
                            "仅同步 UTF-8 文本，单次上限 12 KiB；图片剪贴板未实现，文件请用远程会话中的「文件传输」。",
                        )
                        .changed()
                    {
                        self.schedule_save();
                    }
                    ui.label(
                        RichText::new(
                            "剪贴板文本同步默认关闭；开启后重连生效，双向读写本机剪贴板。",
                        )
                        .size(11.0)
                        .color(theme::MUTED),
                    );
                    ui.add_space(12.0);
                    ui.label(RichText::new("平台提示").size(11.0).color(theme::MUTED));
                    for line in platform_notes() {
                        ui.label(
                            RichText::new(format!("· {line}"))
                                .size(11.0)
                                .color(theme::MUTED),
                        );
                    }
                    ui.add_space(14.0);
                    let state_color = match self.host_status {
                        Some(HostStatus::Connected { .. }) => theme::TEAL,
                        Some(HostStatus::Error(_)) => theme::DANGER,
                        _ => theme::WARN,
                    };
                    ui.label(
                        RichText::new(&self.share_message)
                            .size(11.0)
                            .color(state_color),
                    );
                });
        });
        ui.add_space(16.0);
        let text = if self.share_running {
            "停止共享"
        } else {
            "启动被控"
        };
        let button = egui::Button::new(RichText::new(text).size(14.0).strong())
            .fill(if self.share_running {
                theme::CARD_HOVER
            } else {
                theme::ACCENT_DARK
            })
            .corner_radius(10)
            .min_size(Vec2::new(220.0, 42.0));
        if ui.add(button).clicked() {
            if self.share_running {
                self.stop_host();
            } else {
                self.start_host();
            }
        }
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        ui.label(RichText::new("设置").size(28.0).strong());
        ui.add_space(4.0);
        ui.label(
            RichText::new("这些设置只保存在本机，不会上传。")
                .size(13.0)
                .color(theme::MUTED),
        );
        ui.add_space(20.0);
        Frame::new()
            .fill(theme::PANEL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .corner_radius(16)
            .inner_margin(24)
            .show(ui, |ui| {
                egui::Grid::new("settings-grid")
                    .num_columns(2)
                    .spacing([28.0, 16.0])
                    .show(ui, |ui| {
                        ui.label("中继地址");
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
                        ui.label("P2P 服务");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.settings.p2p_server)
                                    .hint_text("留空则仅使用中继，例如 1.2.3.4:8766")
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
                        ui.label("画质");
                        if ui
                            .add(egui::Slider::new(&mut self.settings.quality, 20..=92).suffix("%"))
                            .changed()
                        {
                            self.schedule_save();
                            self.sync_quality();
                        }
                        ui.end_row();
                        ui.label("最大宽度");
                        if ui
                            .add(
                                egui::Slider::new(&mut self.settings.max_width, 480..=3840)
                                    .suffix(" px"),
                            )
                            .changed()
                        {
                            self.schedule_save();
                            self.sync_quality();
                        }
                        ui.end_row();
                        ui.label("目标帧率");
                        if ui
                            .add(
                                egui::Slider::new(&mut self.settings.target_fps, 1..=30)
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
                                "允许与被控端互传文件（默认关闭）",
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
            if ui.button("保存设置").clicked() {
                self.settings.clamp();
                self.settings.save();
                self.push_notice("设置已保存".into(), theme::TEAL);
            }
            ui.label(
                RichText::new(format!(
                    "版本 {} · 协议 v{}",
                    env!("CARGO_PKG_VERSION"),
                    aurora_proto::PROTOCOL_VERSION
                ))
                .size(11.0)
                .color(theme::MUTED),
            );
        });
    }
}

impl eframe::App for AuroraApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        self.poll_host();
        if self.status.is_live() {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if matches!(
            self.status,
            ControllerStatus::Connecting
                | ControllerStatus::WaitingPeer
                | ControllerStatus::Authenticating
                | ControllerStatus::Reconnecting { .. }
        ) {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        if let Some(dirty) = self.settings_dirty_since {
            if dirty.elapsed() > Duration::from_millis(700) {
                self.settings.clamp();
                self.settings.save();
                self.settings_dirty_since = None;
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

        egui::TopBottomPanel::top("top-bar")
            .frame(
                Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(22, 12)),
            )
            .show(ctx, |ui| self.top_bar(ui));
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(26, 8)),
            )
            .show(ctx, |ui| match self.page {
                Page::Connect => self.connect_page(ui, ctx),
                Page::Share => self.share_page(ui),
                Page::Settings => self.settings_page(ui),
            });
        self.file_window(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.disconnect();
        self.stop_host();
        self.settings.save();
    }
}

impl Drop for AuroraApp {
    fn drop(&mut self) {
        self.password_input.zeroize();
        self.share_password.zeroize();
    }
}

fn replace_secret(target: &mut String, next: String) {
    target.zeroize();
    *target = next;
}

fn initial_page() -> Page {
    match std::env::var("AURORA_START_PAGE").as_deref() {
        Ok("share") => Page::Share,
        Ok("settings") => Page::Settings,
        _ => Page::Connect,
    }
}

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
            "Windows 采集与注入通常无需额外授权",
            "UAC 安全桌面与锁屏界面不可远程注入",
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            "需在系统设置中授予屏幕录制与辅助功能权限",
            "首次共享会触发系统授权弹窗",
        ]
    } else {
        vec![
            "X11 可采集与注入；Wayland 需 portal 且注入受限",
            "请确认桌面会话类型后再启用",
        ]
    }
}
