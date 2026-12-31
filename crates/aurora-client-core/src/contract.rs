//! 跨层纯数据契约：控制端会话、后台运行时、托盘动作与共享工具函数。

use std::{
    fmt,
    path::PathBuf,
    sync::Arc,
    time::Instant,
};

use aurora_proto::proto::{
    Codec, KeyEvent, MonitorInfo, MouseButton, MouseEventKind, NoticeLevel, QualityUpdate,
    DEFAULT_PORT,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::repository::settings_repository::{Settings, ORIGINAL_MAX_WIDTH, ORIGINAL_QUALITY};

pub const DEFAULT_WEB_UI_PORT: u16 = 17865;
pub const DEFAULT_GLOBAL_HOTKEY: &str = "Ctrl+Alt+Shift+A";

/// 控制端默认下载目录。
pub fn default_download_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(profile).join("Downloads").join("Aurora Desk");
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join("Downloads").join("Aurora Desk");
        }
    }
    std::env::temp_dir().join("aurora-desk-downloads")
}

/// 纯字符串解析：从用户输入中提取裸中继主机名（IP 或域名），供 `Settings::normalize_relay_host` 使用。
pub fn relay_host_only(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let without_scheme = trimmed
        .strip_prefix("wss://")
        .or_else(|| trimmed.strip_prefix("ws://"))
        .or_else(|| trimmed.strip_prefix("https://"))
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme);
    if let Some(rest) = authority.strip_prefix('[') {
        if let Some((host, _)) = rest.split_once(']') {
            return format!("[{host}]");
        }
    }
    if authority.parse::<std::net::Ipv6Addr>().is_ok() {
        return authority.to_string();
    }
    if let Some((host, port)) = authority.rsplit_once(':') {
        if !host.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            return host.to_string();
        }
    }
    authority.to_string()
}

/// 默认中继 WebSocket URL。
pub fn default_relay_url() -> String {
    format!("ws://127.0.0.1:{DEFAULT_PORT}")
}

/// 系统托盘菜单动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    HideWindow,
    ToggleWindow,
    ShareStart,
    ShareStop,
    ShareRegenerate,
    Quit,
}

/// 控制后台生命周期的持久化设置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundConfig {
    pub run_in_background: bool,
    pub web_ui_enabled: bool,
    pub web_ui_port: u16,
    pub global_hotkey: String,
}

impl Default for BackgroundConfig {
    fn default() -> Self {
        Self {
            run_in_background: true,
            web_ui_enabled: true,
            web_ui_port: DEFAULT_WEB_UI_PORT,
            global_hotkey: DEFAULT_GLOBAL_HOTKEY.into(),
        }
    }
}

impl BackgroundConfig {
    pub fn from_settings(settings: &Settings) -> Self {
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

/// 浏览器 UI 单次刷新所需的全部数据。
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
    Rgba(Arc<Vec<u8>>),
}

/// 从浏览器 UI / 全局热键回传至原生应用的命令。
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

#[derive(Debug, Clone, Default)]
pub struct BackgroundStatus {
    pub web_ui_url: Option<String>,
    pub web_ui_error: Option<String>,
    pub global_hotkey: String,
    pub hotkey_active: bool,
    pub hotkey_error: Option<String>,
}

/// 控制端会话配置。
#[derive(Clone, PartialEq)]
pub struct ControllerConfig {
    pub relay_url: String,
    pub code: String,
    pub password: String,
    pub client_name: String,
    pub quality: u8,
    pub max_width: u32,
    pub target_fps: u8,
    pub input_enabled: bool,
    pub allow_clipboard: bool,
    pub allow_clipboard_image: bool,
    pub auto_reconnect: bool,
    pub download_dir: Option<PathBuf>,
    pub p2p_server: Option<String>,
    pub prefer_nv12: bool,
}

impl fmt::Debug for ControllerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControllerConfig")
            .field("relay_url", &self.relay_url)
            .field("code", &self.code)
            .field("password", &"<redacted>")
            .field("client_name", &self.client_name)
            .field("quality", &self.quality)
            .field("max_width", &self.max_width)
            .field("target_fps", &self.target_fps)
            .field("input_enabled", &self.input_enabled)
            .field("allow_clipboard", &self.allow_clipboard)
            .field("allow_clipboard_image", &self.allow_clipboard_image)
            .field("auto_reconnect", &self.auto_reconnect)
            .field("download_dir", &self.download_dir)
            .field("p2p_server", &self.p2p_server)
            .finish()
    }
}

impl Default for ControllerConfig {
    fn default() -> Self {
        Self {
            relay_url: default_relay_url(),
            code: String::new(),
            password: String::new(),
            client_name: format!("Aurora Desk ({})", std::env::consts::OS),
            quality: ORIGINAL_QUALITY,
            max_width: ORIGINAL_MAX_WIDTH,
            target_fps: 60,
            input_enabled: true,
            allow_clipboard: false,
            allow_clipboard_image: false,
            auto_reconnect: true,
            download_dir: Some(default_download_dir()),
            p2p_server: None,
            prefer_nv12: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControllerStatus {
    Connecting,
    WaitingPeer,
    Authenticating,
    Connected {
        session_id: u64,
        host: String,
        os: String,
        monitors: Vec<MonitorInfo>,
    },
    Reconnecting {
        attempt: u32,
        reason: String,
    },
    AuthFailed(String),
    Stopped(String),
}

impl ControllerStatus {
    pub fn label(&self) -> String {
        match self {
            Self::Connecting => "正在连接中继…".into(),
            Self::WaitingPeer => "已连接中继，正在等待被控端…".into(),
            Self::Authenticating => "正在建立端到端加密…".into(),
            Self::Connected { host, os, .. } => format!("已连接 {host} · {os}"),
            Self::Reconnecting { attempt, reason } => {
                format!("连接中断，第 {attempt} 次重连 · {reason}")
            }
            Self::AuthFailed(reason) => format!("认证失败 · {reason}"),
            Self::Stopped(reason) => reason.clone(),
        }
    }

    pub fn is_live(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }

    pub fn session_id(&self) -> Option<u64> {
        match self {
            Self::Connected { session_id, .. } => Some(*session_id),
            _ => None,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::AuthFailed(_) | Self::Stopped(_))
    }
}

#[derive(Debug, Clone)]
pub struct RemoteFrame {
    pub session_id: u64,
    pub seq: u64,
    pub timestamp_ms: u64,
    pub monitor_id: u32,
    pub frame_width: u32,
    pub frame_height: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub nv12: Option<Arc<Vec<u8>>>,
    pub codec: Codec,
    pub jpeg: Vec<u8>,
    pub received_at: Instant,
    pub jpeg_bytes: usize,
    pub via_p2p: bool,
}

impl RemoteFrame {
    pub fn is_full(&self) -> bool {
        self.x == 0
            && self.y == 0
            && self.width == self.frame_width
            && self.height == self.frame_height
    }
}

#[derive(Debug, Clone)]
pub enum ControllerEvent {
    Status(ControllerStatus),
    Frame(RemoteFrame),
    FrameDecodeFailed(String),
    Cursor(CursorState),
    CursorShape(CursorShapeInfo),
    PlainVideoEnabled,
    Latency(u32),
    Route(RouteInfo),
    Notice(NoticeLevel, String),
    SecureDesktop {
        active: bool,
        interactive: bool,
        reason: String,
    },
    ClipboardText(String),
    Transport(TransportStats),
    FileOffer {
        transfer_id: u32,
        name: String,
        size: u64,
        sha256: Option<[u8; 32]>,
    },
    FileProgress {
        transfer_id: u32,
        direction: FileDirection,
        name: String,
        transferred: u64,
        total: u64,
    },
    FileCompleted {
        transfer_id: u32,
        direction: FileDirection,
        name: String,
        path: PathBuf,
        sha256: [u8; 32],
    },
    FileFailed {
        transfer_id: u32,
        direction: FileDirection,
        name: String,
        error: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorState {
    pub monitor_id: u32,
    pub x: i32,
    pub y: i32,
    pub visible: bool,
    pub hash: u64,
}

#[derive(Debug, Clone)]
pub struct CursorShapeInfo {
    pub hash: u64,
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
    pub png: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteInfo {
    pub family: String,
    pub remote: String,
    pub rtt_ms: Option<u64>,
    pub alt_family: String,
    pub alt_rtt_ms: Option<u64>,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TransportStats {
    pub p2p_active: bool,
    pub generation: u32,
    pub p2p_frames: u64,
    pub relay_frames: u64,
    pub p2p_udp_datagrams_sent: u64,
    pub p2p_udp_datagrams_received: u64,
    pub p2p_bytes_received: u64,
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ControllerCommand {
    PointerMove {
        monitor_id: u32,
        x: f64,
        y: f64,
    },
    MouseButton {
        button: MouseButton,
        action: MouseEventKind,
    },
    MouseButtonAt {
        monitor_id: u32,
        x: f64,
        y: f64,
        button: MouseButton,
        action: MouseEventKind,
    },
    Wheel {
        horizontal: i32,
        vertical: i32,
    },
    Key(KeyEvent),
    SetQuality(QualityUpdate),
    RequestKeyframe,
    RequestCursorShape {
        hash: u64,
    },
    ClipboardText(String),
    FileUpload(PathBuf),
    FileAccept {
        transfer_id: u32,
    },
    FileCancel {
        transfer_id: u32,
    },
    Ping,
    Stop,
}

pub fn accepts_frame(last_seq: u64, seq: u64) -> bool {
    seq > last_seq
}

/// 判断局部更新是否可以应用到保留画布上。
pub fn partial_frame_is_contiguous(last_seq: u64, seq: u64) -> bool {
    last_seq == 0 || last_seq.checked_add(1) == Some(seq)
}
