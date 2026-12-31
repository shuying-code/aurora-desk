//! 跨层纯数据契约：控制端会话、后台运行时、托盘动作与共享工具函数。

use std::{ // 引入模块 std::
    fmt, // 传入或列举 fmt
    path::PathBuf, // 字段/参数 path
    sync::Arc, // 字段/参数 sync
    time::Instant, // 字段/参数 time
}; // 结束代码块

use aurora_proto::proto::{ // 引入模块 aurora_proto::proto::
    Codec, KeyEvent, MonitorInfo, MouseButton, MouseEventKind, NoticeLevel, QualityUpdate, // 构造或分支 Codec
    DEFAULT_PORT, // 构造或分支 DEFAULT_PORT
}; // 结束代码块
use bytes::Bytes; // 引入模块 bytes::Bytes
use serde::{Deserialize, Serialize}; // 引入模块 serde::

use crate::repository::settings_repository::{Settings, ORIGINAL_MAX_WIDTH, ORIGINAL_QUALITY}; // 引入模块 crate::repository::settings_repository::

pub const DEFAULT_WEB_UI_PORT: u16 = 17865; // 定义常量 DEFAULT_WEB_UI_PORT
pub const DEFAULT_GLOBAL_HOTKEY: &str = "Ctrl+Alt+Shift+A"; // 定义常量 DEFAULT_GLOBAL_HOTKEY

/// 控制端默认下载目录。
pub fn default_download_dir() -> PathBuf { // 定义公开函数 default_download_dir
    #[cfg(target_os = "windows")] // 条件编译属性
    { // 开始代码块
        if let Some(profile) = std::env::var_os("USERPROFILE") { // 模式匹配条件分支
            return PathBuf::from(profile).join("Downloads").join("Aurora Desk"); // 返回结果
        } // 结束代码块
    } // 结束代码块
    #[cfg(not(target_os = "windows"))] // 条件编译属性
    { // 开始代码块
        if let Some(home) = std::env::var_os("HOME") { // 模式匹配条件分支
            return PathBuf::from(home).join("Downloads").join("Aurora Desk"); // 返回结果
        } // 结束代码块
    } // 结束代码块
    std::env::temp_dir().join("aurora-desk-downloads") // 字段/参数 std
} // 结束代码块

/// 纯字符串解析：从用户输入中提取裸中继主机名（IP 或域名），供 `Settings::normalize_relay_host` 使用。
pub fn relay_host_only(input: &str) -> String { // 定义公开函数 relay_host_only
    let trimmed = input.trim(); // 绑定变量 trimmed
    if trimmed.is_empty() { // 条件判断
        return String::new(); // 返回结果
    } // 结束代码块
    let without_scheme = trimmed // 绑定变量 without_scheme
        .strip_prefix("wss://") // 调用方法 strip_prefix
        .or_else(|| trimmed.strip_prefix("ws://")) // 调用方法 or_else
        .or_else(|| trimmed.strip_prefix("https://")) // 调用方法 or_else
        .or_else(|| trimmed.strip_prefix("http://")) // 调用方法 or_else
        .unwrap_or(trimmed); // 调用方法 unwrap_or
    let authority = without_scheme // 绑定变量 authority
        .split(['/', '?', '#']) // 调用方法 split
        .next() // 调用方法 next
        .unwrap_or(without_scheme); // 调用方法 unwrap_or
    if let Some(rest) = authority.strip_prefix('[') { // 模式匹配条件分支
        if let Some((host, _)) = rest.split_once(']') { // 模式匹配条件分支
            return format!("[{host}]"); // 返回结果
        } // 结束代码块
    } // 结束代码块
    if authority.parse::<std::net::Ipv6Addr>().is_ok() { // 条件判断
        return authority.to_string(); // 返回结果
    } // 结束代码块
    if let Some((host, port)) = authority.rsplit_once(':') { // 模式匹配条件分支
        if !host.is_empty() && port.chars().all(|c| c.is_ascii_digit()) { // 条件判断
            return host.to_string(); // 返回结果
        } // 结束代码块
    } // 结束代码块
    authority.to_string() // 执行语句
} // 结束代码块

/// 默认中继 WebSocket URL。
pub fn default_relay_url() -> String { // 定义公开函数 default_relay_url
    format!("ws://127.0.0.1:{DEFAULT_PORT}") // 格式化字符串
} // 结束代码块

/// 系统托盘菜单动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
pub enum TrayAction { // 定义枚举 TrayAction
    ShowWindow, // 构造或分支 ShowWindow
    HideWindow, // 构造或分支 HideWindow
    ToggleWindow, // 构造或分支 ToggleWindow
    ShareStart, // 构造或分支 ShareStart
    ShareStop, // 构造或分支 ShareStop
    ShareRegenerate, // 构造或分支 ShareRegenerate
    Quit, // 构造或分支 Quit
} // 结束代码块

/// 控制后台生命周期的持久化设置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(default)] // 序列化/反序列化属性
pub struct BackgroundConfig { // 定义结构体 BackgroundConfig
    pub run_in_background: bool, // 字段/参数 run_in_background
    pub web_ui_enabled: bool, // 字段/参数 web_ui_enabled
    pub web_ui_port: u16, // 字段/参数 web_ui_port
    pub global_hotkey: String, // 字段/参数 global_hotkey
} // 结束代码块

impl Default for BackgroundConfig { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            run_in_background: true, // 字段/参数 run_in_background
            web_ui_enabled: true, // 字段/参数 web_ui_enabled
            web_ui_port: DEFAULT_WEB_UI_PORT, // 字段/参数 web_ui_port
            global_hotkey: DEFAULT_GLOBAL_HOTKEY.into(), // 字段/参数 global_hotkey
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl BackgroundConfig { // 实现方法或特征
    pub fn from_settings(settings: &Settings) -> Self { // 定义公开函数 from_settings
        Self { // 构造或分支 Self
            run_in_background: settings.run_in_background, // 字段/参数 run_in_background
            web_ui_enabled: settings.web_ui_enabled, // 字段/参数 web_ui_enabled
            web_ui_port: settings.web_ui_port, // 字段/参数 web_ui_port
            global_hotkey: settings.global_hotkey.clone(), // 字段/参数 global_hotkey
        } // 结束代码块
        .normalized() // 调用方法 normalized
    } // 结束代码块

    pub fn normalized(mut self) -> Self { // 定义公开函数 normalized
        if self.web_ui_port != 0 { // 条件判断
            self.web_ui_port = self.web_ui_port.clamp(1024, 65535); // 赋值 self.web_ui_port
        } // 结束代码块
        self.global_hotkey = self.global_hotkey.trim().to_string(); // 赋值 self.global_hotkey
        if self.global_hotkey.is_empty() { // 条件判断
            self.global_hotkey = DEFAULT_GLOBAL_HOTKEY.into(); // 赋值 self.global_hotkey
        } // 结束代码块
        self // 执行语句
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone, Default, Serialize)] // 派生常用特征实现
pub struct ShareSnapshot { // 定义结构体 ShareSnapshot
    pub running: bool, // 字段/参数 running
    pub code: String, // 字段/参数 code
    pub password: String, // 字段/参数 password
    pub message: String, // 字段/参数 message
    pub status: String, // 字段/参数 status
    pub peer: String, // 字段/参数 peer
} // 结束代码块

#[derive(Debug, Clone, Default, Serialize)] // 派生常用特征实现
pub struct MonitorSnapshot { // 定义结构体 MonitorSnapshot
    pub id: u32, // 字段/参数 id
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
} // 结束代码块

#[derive(Debug, Clone, Default, Serialize)] // 派生常用特征实现
pub struct ControllerSnapshot { // 定义结构体 ControllerSnapshot
    pub status: String, // 字段/参数 status
    pub live: bool, // 字段/参数 live
    pub session_id: Option<u64>, // 字段/参数 session_id
    pub host: String, // 字段/参数 host
    pub os: String, // 字段/参数 os
    pub relay_family: Option<String>, // 字段/参数 relay_family
    pub relay_remote: Option<String>, // 字段/参数 relay_remote
    pub relay_rtt_ms: Option<u64>, // 字段/参数 relay_rtt_ms
    pub relay_alt_family: Option<String>, // 字段/参数 relay_alt_family
    pub relay_alt_rtt_ms: Option<u64>, // 字段/参数 relay_alt_rtt_ms
    pub fps: f32, // 字段/参数 fps
    pub bandwidth_kbps: f32, // 字段/参数 bandwidth_kbps
    pub jpeg_bytes: usize, // 字段/参数 jpeg_bytes
    pub latency_ms: Option<u32>, // 字段/参数 latency_ms
    pub monitors: Vec<MonitorSnapshot>, // 字段/参数 monitors
    pub selected_monitor: u32, // 字段/参数 selected_monitor
    pub frame_seq: u64, // 字段/参数 frame_seq
    pub frame_width: u32, // 字段/参数 frame_width
    pub frame_height: u32, // 字段/参数 frame_height
    pub p2p_active: bool, // 字段/参数 p2p_active
    pub fallback_reason: Option<String>, // 字段/参数 fallback_reason
    pub error: Option<String>, // 字段/参数 error
    pub relay_status: String, // 字段/参数 relay_status
} // 结束代码块

#[derive(Debug, Clone, Default, Serialize)] // 派生常用特征实现
pub struct NoticeSnapshot { // 定义结构体 NoticeSnapshot
    pub id: u64, // 字段/参数 id
    pub age_ms: u64, // 字段/参数 age_ms
    pub level: String, // 字段/参数 level
    pub text: String, // 字段/参数 text
} // 结束代码块

#[derive(Debug, Clone, Default, Serialize)] // 派生常用特征实现
pub struct UiRuntimeSnapshot { // 定义结构体 UiRuntimeSnapshot
    pub web_ui_url: Option<String>, // 字段/参数 web_ui_url
    pub web_ui_error: Option<String>, // 字段/参数 web_ui_error
    pub web_ui_enabled: bool, // 字段/参数 web_ui_enabled
    pub web_ui_port: u16, // 字段/参数 web_ui_port
    pub global_hotkey: String, // 字段/参数 global_hotkey
    pub hotkey_active: bool, // 字段/参数 hotkey_active
    pub hotkey_error: Option<String>, // 字段/参数 hotkey_error
    pub run_in_background: bool, // 字段/参数 run_in_background
    pub window_visible: bool, // 字段/参数 window_visible
} // 结束代码块

/// 浏览器 UI 单次刷新所需的全部数据。
#[derive(Debug, Clone, Default, Serialize)] // 派生常用特征实现
pub struct UiSnapshot { // 定义结构体 UiSnapshot
    pub version: String, // 字段/参数 version
    pub protocol: u16, // 字段/参数 protocol
    pub settings: serde_json::Value, // 字段/参数 settings
    pub share: ShareSnapshot, // 字段/参数 share
    pub controller: ControllerSnapshot, // 字段/参数 controller
    pub notices: Vec<NoticeSnapshot>, // 字段/参数 notices
    pub ui: UiRuntimeSnapshot, // 字段/参数 ui
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub struct FramePacket { // 定义结构体 FramePacket
    pub session_id: u64, // 字段/参数 session_id
    pub seq: u64, // 字段/参数 seq
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
    pub image: FrameImage, // 字段/参数 image
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub enum FrameImage { // 定义枚举 FrameImage
    Jpeg(Bytes), // 调用 Jpeg
    Rgba(Arc<Vec<u8>>), // 调用 Rgba
} // 结束代码块

/// 从浏览器 UI / 全局热键回传至原生应用的命令。
#[derive(Debug, Clone, Serialize, Deserialize)] // 派生常用特征实现
#[serde(tag = "type", rename_all = "snake_case")] // 序列化/反序列化属性
pub enum UiCommand { // 定义枚举 UiCommand
    ShowWindow, // 构造或分支 ShowWindow
    HideWindow, // 构造或分支 HideWindow
    ToggleWindow, // 构造或分支 ToggleWindow
    Quit, // 构造或分支 Quit
    SaveSettings { // 构造或分支 SaveSettings
        settings: serde_json::Value, // 字段/参数 settings
    }, // 结束代码块
    ShareStart, // 构造或分支 ShareStart
    ShareStop, // 构造或分支 ShareStop
    ShareRegenerate, // 构造或分支 ShareRegenerate
    Connect { // 构造或分支 Connect
        code: String, // 字段/参数 code
        password: String, // 字段/参数 password
    }, // 结束代码块
    Disconnect, // 构造或分支 Disconnect
    SelectMonitor { // 构造或分支 SelectMonitor
        id: u32, // 字段/参数 id
    }, // 结束代码块
    RequestKeyframe, // 构造或分支 RequestKeyframe
    PointerMove { // 构造或分支 PointerMove
        x: f64, // 字段/参数 x
        y: f64, // 字段/参数 y
    }, // 结束代码块
    MouseButton { // 构造或分支 MouseButton
        button: String, // 字段/参数 button
        action: String, // 字段/参数 action
        x: Option<f64>, // 字段/参数 x
        y: Option<f64>, // 字段/参数 y
    }, // 结束代码块
    Wheel { // 构造或分支 Wheel
        horizontal: i32, // 字段/参数 horizontal
        vertical: i32, // 字段/参数 vertical
    }, // 结束代码块
    Key { // 构造或分支 Key
        action: String, // 字段/参数 action
        code: String, // 字段/参数 code
    }, // 结束代码块
    TextInput { // 构造或分支 TextInput
        text: String, // 字段/参数 text
    }, // 结束代码块
} // 结束代码块

#[derive(Debug, Clone, Default)] // 派生常用特征实现
pub struct BackgroundStatus { // 定义结构体 BackgroundStatus
    pub web_ui_url: Option<String>, // 字段/参数 web_ui_url
    pub web_ui_error: Option<String>, // 字段/参数 web_ui_error
    pub global_hotkey: String, // 字段/参数 global_hotkey
    pub hotkey_active: bool, // 字段/参数 hotkey_active
    pub hotkey_error: Option<String>, // 字段/参数 hotkey_error
} // 结束代码块

/// 控制端会话配置。
#[derive(Clone, PartialEq)] // 派生常用特征实现
pub struct ControllerConfig { // 定义结构体 ControllerConfig
    pub relay_url: String, // 字段/参数 relay_url
    pub code: String, // 字段/参数 code
    pub password: String, // 字段/参数 password
    pub client_name: String, // 字段/参数 client_name
    pub quality: u8, // 字段/参数 quality
    pub max_width: u32, // 字段/参数 max_width
    pub target_fps: u8, // 字段/参数 target_fps
    pub input_enabled: bool, // 字段/参数 input_enabled
    pub allow_clipboard: bool, // 字段/参数 allow_clipboard
    pub allow_clipboard_image: bool, // 字段/参数 allow_clipboard_image
    pub auto_reconnect: bool, // 字段/参数 auto_reconnect
    pub download_dir: Option<PathBuf>, // 字段/参数 download_dir
    pub p2p_server: Option<String>, // 字段/参数 p2p_server
    pub prefer_nv12: bool, // 字段/参数 prefer_nv12
} // 结束代码块

impl fmt::Debug for ControllerConfig { // 实现方法或特征
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { // 定义函数 fmt
        f.debug_struct("ControllerConfig") // 执行语句
            .field("relay_url", &self.relay_url) // 调用方法 field
            .field("code", &self.code) // 调用方法 field
            .field("password", &"<redacted>") // 调用方法 field
            .field("client_name", &self.client_name) // 调用方法 field
            .field("quality", &self.quality) // 调用方法 field
            .field("max_width", &self.max_width) // 调用方法 field
            .field("target_fps", &self.target_fps) // 调用方法 field
            .field("input_enabled", &self.input_enabled) // 调用方法 field
            .field("allow_clipboard", &self.allow_clipboard) // 调用方法 field
            .field("allow_clipboard_image", &self.allow_clipboard_image) // 调用方法 field
            .field("auto_reconnect", &self.auto_reconnect) // 调用方法 field
            .field("download_dir", &self.download_dir) // 调用方法 field
            .field("p2p_server", &self.p2p_server) // 调用方法 field
            .finish() // 调用方法 finish
    } // 结束代码块
} // 结束代码块

impl Default for ControllerConfig { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            relay_url: default_relay_url(), // 字段/参数 relay_url
            code: String::new(), // 字段/参数 code
            password: String::new(), // 字段/参数 password
            client_name: format!("Aurora Desk ({})", std::env::consts::OS), // 字段/参数 client_name
            quality: ORIGINAL_QUALITY, // 字段/参数 quality
            max_width: ORIGINAL_MAX_WIDTH, // 字段/参数 max_width
            target_fps: 60, // 字段/参数 target_fps
            input_enabled: true, // 字段/参数 input_enabled
            allow_clipboard: false, // 字段/参数 allow_clipboard
            allow_clipboard_image: false, // 字段/参数 allow_clipboard_image
            auto_reconnect: true, // 字段/参数 auto_reconnect
            download_dir: Some(default_download_dir()), // 字段/参数 download_dir
            p2p_server: None, // 字段/参数 p2p_server
            prefer_nv12: false, // 字段/参数 prefer_nv12
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone, PartialEq)] // 派生常用特征实现
pub enum ControllerStatus { // 定义枚举 ControllerStatus
    Connecting, // 构造或分支 Connecting
    WaitingPeer, // 构造或分支 WaitingPeer
    Authenticating, // 构造或分支 Authenticating
    Connected { // 构造或分支 Connected
        session_id: u64, // 字段/参数 session_id
        host: String, // 字段/参数 host
        os: String, // 字段/参数 os
        monitors: Vec<MonitorInfo>, // 字段/参数 monitors
    }, // 结束代码块
    Reconnecting { // 构造或分支 Reconnecting
        attempt: u32, // 字段/参数 attempt
        reason: String, // 字段/参数 reason
    }, // 结束代码块
    AuthFailed(String), // 调用 AuthFailed
    Stopped(String), // 调用 Stopped
} // 结束代码块

impl ControllerStatus { // 实现方法或特征
    pub fn label(&self) -> String { // 定义公开函数 label
        match self { // 模式匹配分支
            Self::Connecting => "正在连接中继…".into(), // 匹配分支处理
            Self::WaitingPeer => "已连接中继，正在等待被控端…".into(), // 匹配分支处理
            Self::Authenticating => "正在建立端到端加密…".into(), // 匹配分支处理
            Self::Connected { host, os, .. } => format!("已连接 {host} · {os}"), // 匹配分支处理
            Self::Reconnecting { attempt, reason } => { // 匹配分支处理
                format!("连接中断，第 {attempt} 次重连 · {reason}") // 格式化字符串
            } // 结束代码块
            Self::AuthFailed(reason) => format!("认证失败 · {reason}"), // 匹配分支处理
            Self::Stopped(reason) => reason.clone(), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn is_live(&self) -> bool { // 定义公开函数 is_live
        matches!(self, Self::Connected { .. }) // 执行语句
    } // 结束代码块

    pub fn session_id(&self) -> Option<u64> { // 定义公开函数 session_id
        match self { // 模式匹配分支
            Self::Connected { session_id, .. } => Some(*session_id), // 匹配分支处理
            _ => None, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn is_terminal(&self) -> bool { // 定义公开函数 is_terminal
        matches!(self, Self::AuthFailed(_) | Self::Stopped(_)) // 执行语句
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub struct RemoteFrame { // 定义结构体 RemoteFrame
    pub session_id: u64, // 字段/参数 session_id
    pub seq: u64, // 字段/参数 seq
    pub timestamp_ms: u64, // 字段/参数 timestamp_ms
    pub monitor_id: u32, // 字段/参数 monitor_id
    pub frame_width: u32, // 字段/参数 frame_width
    pub frame_height: u32, // 字段/参数 frame_height
    pub x: u32, // 字段/参数 x
    pub y: u32, // 字段/参数 y
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
    pub rgba: Vec<u8>, // 字段/参数 rgba
    pub nv12: Option<Arc<Vec<u8>>>, // 字段/参数 nv12
    pub codec: Codec, // 字段/参数 codec
    pub jpeg: Vec<u8>, // 字段/参数 jpeg
    pub received_at: Instant, // 字段/参数 received_at
    pub jpeg_bytes: usize, // 字段/参数 jpeg_bytes
    pub via_p2p: bool, // 字段/参数 via_p2p
} // 结束代码块

impl RemoteFrame { // 实现方法或特征
    pub fn is_full(&self) -> bool { // 定义公开函数 is_full
        self.x == 0 // 执行语句
            && self.y == 0 // 执行语句
            && self.width == self.frame_width // 执行语句
            && self.height == self.frame_height // 执行语句
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub enum ControllerEvent { // 定义枚举 ControllerEvent
    Status(ControllerStatus), // 调用 Status
    Frame(RemoteFrame), // 调用 Frame
    FrameDecodeFailed(String), // 调用 FrameDecodeFailed
    Cursor(CursorState), // 调用 Cursor
    CursorShape(CursorShapeInfo), // 调用 CursorShape
    PlainVideoEnabled, // 构造或分支 PlainVideoEnabled
    Latency(u32), // 调用 Latency
    Route(RouteInfo), // 调用 Route
    Notice(NoticeLevel, String), // 调用 Notice
    SecureDesktop { // 构造或分支 SecureDesktop
        active: bool, // 字段/参数 active
        interactive: bool, // 字段/参数 interactive
        reason: String, // 字段/参数 reason
    }, // 结束代码块
    ClipboardText(String), // 调用 ClipboardText
    Transport(TransportStats), // 调用 Transport
    FileOffer { // 构造或分支 FileOffer
        transfer_id: u32, // 字段/参数 transfer_id
        name: String, // 字段/参数 name
        size: u64, // 字段/参数 size
        sha256: Option<[u8; 32]>, // 字段/参数 sha256
    }, // 结束代码块
    FileProgress { // 构造或分支 FileProgress
        transfer_id: u32, // 字段/参数 transfer_id
        direction: FileDirection, // 字段/参数 direction
        name: String, // 字段/参数 name
        transferred: u64, // 字段/参数 transferred
        total: u64, // 字段/参数 total
    }, // 结束代码块
    FileCompleted { // 构造或分支 FileCompleted
        transfer_id: u32, // 字段/参数 transfer_id
        direction: FileDirection, // 字段/参数 direction
        name: String, // 字段/参数 name
        path: PathBuf, // 字段/参数 path
        sha256: [u8; 32], // 字段/参数 sha256
    }, // 结束代码块
    FileFailed { // 构造或分支 FileFailed
        transfer_id: u32, // 字段/参数 transfer_id
        direction: FileDirection, // 字段/参数 direction
        name: String, // 字段/参数 name
        error: String, // 字段/参数 error
    }, // 结束代码块
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
pub struct CursorState { // 定义结构体 CursorState
    pub monitor_id: u32, // 字段/参数 monitor_id
    pub x: i32, // 字段/参数 x
    pub y: i32, // 字段/参数 y
    pub visible: bool, // 字段/参数 visible
    pub hash: u64, // 字段/参数 hash
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub struct CursorShapeInfo { // 定义结构体 CursorShapeInfo
    pub hash: u64, // 字段/参数 hash
    pub width: u16, // 字段/参数 width
    pub height: u16, // 字段/参数 height
    pub hotspot_x: u16, // 字段/参数 hotspot_x
    pub hotspot_y: u16, // 字段/参数 hotspot_y
    pub png: Vec<u8>, // 字段/参数 png
} // 结束代码块

#[derive(Debug, Clone, Default, PartialEq, Eq)] // 派生常用特征实现
pub struct RouteInfo { // 定义结构体 RouteInfo
    pub family: String, // 字段/参数 family
    pub remote: String, // 字段/参数 remote
    pub rtt_ms: Option<u64>, // 字段/参数 rtt_ms
    pub alt_family: String, // 字段/参数 alt_family
    pub alt_rtt_ms: Option<u64>, // 字段/参数 alt_rtt_ms
    pub reason: String, // 字段/参数 reason
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
pub enum FileDirection { // 定义枚举 FileDirection
    Upload, // 构造或分支 Upload
    Download, // 构造或分支 Download
} // 结束代码块

#[derive(Debug, Clone, Default, PartialEq)] // 派生常用特征实现
pub struct TransportStats { // 定义结构体 TransportStats
    pub p2p_active: bool, // 字段/参数 p2p_active
    pub generation: u32, // 字段/参数 generation
    pub p2p_frames: u64, // 字段/参数 p2p_frames
    pub relay_frames: u64, // 字段/参数 relay_frames
    pub p2p_udp_datagrams_sent: u64, // 字段/参数 p2p_udp_datagrams_sent
    pub p2p_udp_datagrams_received: u64, // 字段/参数 p2p_udp_datagrams_received
    pub p2p_bytes_received: u64, // 字段/参数 p2p_bytes_received
    pub fallback_reason: Option<String>, // 字段/参数 fallback_reason
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub enum ControllerCommand { // 定义枚举 ControllerCommand
    PointerMove { // 构造或分支 PointerMove
        monitor_id: u32, // 字段/参数 monitor_id
        x: f64, // 字段/参数 x
        y: f64, // 字段/参数 y
    }, // 结束代码块
    MouseButton { // 构造或分支 MouseButton
        button: MouseButton, // 字段/参数 button
        action: MouseEventKind, // 字段/参数 action
    }, // 结束代码块
    MouseButtonAt { // 构造或分支 MouseButtonAt
        monitor_id: u32, // 字段/参数 monitor_id
        x: f64, // 字段/参数 x
        y: f64, // 字段/参数 y
        button: MouseButton, // 字段/参数 button
        action: MouseEventKind, // 字段/参数 action
    }, // 结束代码块
    Wheel { // 构造或分支 Wheel
        horizontal: i32, // 字段/参数 horizontal
        vertical: i32, // 字段/参数 vertical
    }, // 结束代码块
    Key(KeyEvent), // 调用 Key
    SetQuality(QualityUpdate), // 调用 SetQuality
    RequestKeyframe, // 构造或分支 RequestKeyframe
    RequestCursorShape { // 构造或分支 RequestCursorShape
        hash: u64, // 字段/参数 hash
    }, // 结束代码块
    ClipboardText(String), // 调用 ClipboardText
    FileUpload(PathBuf), // 调用 FileUpload
    FileAccept { // 构造或分支 FileAccept
        transfer_id: u32, // 字段/参数 transfer_id
    }, // 结束代码块
    FileCancel { // 构造或分支 FileCancel
        transfer_id: u32, // 字段/参数 transfer_id
    }, // 结束代码块
    Ping, // 构造或分支 Ping
    Stop, // 构造或分支 Stop
} // 结束代码块

pub fn accepts_frame(last_seq: u64, seq: u64) -> bool { // 定义公开函数 accepts_frame
    seq > last_seq // 执行语句
} // 结束代码块

/// 判断局部更新是否可以应用到保留画布上。
pub fn partial_frame_is_contiguous(last_seq: u64, seq: u64) -> bool { // 定义公开函数 partial_frame_is_contiguous
    last_seq == 0 || last_seq.checked_add(1) == Some(seq) // 执行语句
} // 结束代码块
