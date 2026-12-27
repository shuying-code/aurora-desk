//! 线协议数据模型与 DTO 定义（对应 Java 工程中的 model.dto）。
//!
//! 包含角色枚举、视频编码格式、显示器/主机信息、键鼠事件、画质参数以及
//! 控制端/被控端/中继服务端之间流转的所有报文结构体。

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::protocol::codec::base64_vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Host,
    Controller,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Controller => "controller",
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Codec {
    Jpeg,
    H264,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct MonitorInfo {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostInfo {
    pub device_name: String,
    pub os: String,
    pub arch: String,
    pub app_version: String,
    pub monitors: Vec<MonitorInfo>,
}

impl Default for HostInfo {
    fn default() -> Self {
        Self {
            device_name: "Aurora Desk".into(),
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            monitors: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseEventKind {
    Down,
    Up,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyEvent {
    Text { text: String },
    Down { key: String },
    Up { key: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct QualityUpdate {
    pub quality: u8,
    pub max_width: u32,
    pub target_fps: u8,
    pub monitor_id: Option<u32>,
}

impl Default for QualityUpdate {
    fn default() -> Self {
        Self {
            // 全链路固定原画质：最高 JPEG 质量 + 原始分辨率上限。
            quality: 95,
            max_width: 7680,
            target_fps: 60,
            monitor_id: None,
        }
    }
}

/// 由控制端发送给被控端的消息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlMessage {
    Hello {
        version: u16,
        client_name: String,
        client_os: String,
        app_version: String,
    },
    RequestKeyframe,
    /// 控制端丢失了光标字形（或收到了尚未见过形状的光标位置），
    /// 请求被控端重新发送该光标形状。
    RequestCursorShape {
        hash: u64,
    },
    SetQuality(QualityUpdate),
    PointerMove {
        monitor_id: u32,
        x: f64,
        y: f64,
    },
    MouseButton {
        button: MouseButton,
        action: MouseEventKind,
    },
    Wheel {
        horizontal: i32,
        vertical: i32,
    },
    Key(KeyEvent),
    ClipboardText {
        text: String,
    },
    /// 编码后剪贴板图片的一个分片。`width`/`height` 表示解码后的图片尺寸，
    /// `total_len` 是编码后 PNG 的总大小，`data` 是按顺序排列的单个 PNG 分片，
    /// 最大不超过 [`CLIPBOARD_IMAGE_CHUNK`] 字节。
    ClipboardImage {
        width: u32,
        height: u32,
        total_len: u32,
        offset: u32,
        data: Vec<u8>,
    },
    /// 控制端请求被控端尝试建立直连 P2P 数据通道。该令牌仅在中继 Noise 会话内
    /// 交换，并绑定到 P2P 握手的 prologue 中。
    P2pRequest {
        client_token: [u8; 32],
    },
    /// 确认已接收某个 P2P 数据帧。通过可靠的中继控制通道发送，
    /// 以便被控端检测静默失效的 UDP 路径。
    P2pAck {
        generation: u32,
        seq: u64,
    },
    FileOffer {
        transfer_id: u32,
        name: String,
        size: u64,
        sha256: [u8; 32],
    },
    FileAccept {
        transfer_id: u32,
    },
    FileChunk {
        transfer_id: u32,
        offset: u64,
        data: Vec<u8>,
    },
    FileComplete {
        transfer_id: u32,
    },
    FileCancel {
        transfer_id: u32,
    },
    /// Offer 中使用了全零摘要哨兵的文件所对应的 SHA-256。
    /// 控制端完成上传时，由被控端校验该摘要。
    FileDigest {
        transfer_id: u32,
        sha256: [u8; 32],
    },
    Ping {
        sequence: u64,
    },
    Bye,
    SetVideoCodec(Codec),
}

/// 由被控端发送给控制端的消息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostMessage {
    Welcome {
        version: u16,
        host: HostInfo,
        session_code: String,
    },
    /// 被控桌面当前处于 Windows 安全桌面（Win+L 锁屏或 UAC 授权提示）。
    /// 当受信任的 LocalSystem 辅助进程正在采集画面且控制端输入会路由到该桌面时，
    /// `interactive` 为 `true`。
    SecureDesktop {
        active: bool,
        interactive: bool,
        reason: String,
    },
    /// 被控端接受了 P2P 请求。`host_token` 将 P2P 握手绑定到当前中继会话。
    P2pAccept {
        generation: u32,
        host_token: [u8; 32],
    },
    P2pReject {
        reason: String,
    },
    /// 通告数据面切换。回退到中继绝不会静默进行。
    P2pStatus {
        generation: u32,
        active: bool,
        reason: String,
    },
    /// 即使画面静止，也保持 P2P 链路的可观测性。
    P2pHeartbeat {
        generation: u32,
        seq: u64,
    },
    /// 当控制端协商启用明文视频时，紧随 `Welcome` 之后发送。
    /// 自此消息起，每一条被控端发往控制端的载荷都携带一个单字节线协议标签。
    PlainVideoEnabled,
    FrameChunk {
        seq: u64,
        /// 会话内单调递增的数据面代次。`0` 表示中继，
        /// 后续值在每次 P2P 激活或回退时变化。
        generation: u32,
        monitor_id: u32,
        codec: Codec,
        width: u32,
        height: u32,
        timestamp_ms: u64,
        keyframe: bool,
        total_len: u32,
        offset: u32,
        data: Vec<u8>,
    },
    /// 局部区域更新：JPEG 载荷仅覆盖 `frame_width` × `frame_height` 画布内的
    /// `x/y/width/height` 矩形区域。控制端将解码后的补丁拼接到保留的画布上，
    /// 而非重新解码整帧。完整帧仍使用 [`Self::FrameChunk`]。
    FrameRect {
        seq: u64,
        generation: u32,
        monitor_id: u32,
        codec: Codec,
        frame_width: u32,
        frame_height: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        timestamp_ms: u64,
        keyframe: bool,
        total_len: u32,
        offset: u32,
        data: Vec<u8>,
    },
    /// 由被控端在每次光标形状变化时渲染一次的真实系统光标字形。
    /// 采用非预乘（straight）Alpha 的 RGBA PNG 格式。
    CursorShape {
        hash: u64,
        width: u16,
        height: u16,
        hotspot_x: u16,
        hotspot_y: u16,
        png: Vec<u8>,
    },
    /// 被控端当前光标位置。`x`/`y` 为显示器本地物理像素坐标下的热点位置；
    /// 控制端按与画面像素相同的方式将其缩放到传输分辨率画布中。
    CursorPos {
        monitor_id: u32,
        x: i32,
        y: i32,
        visible: bool,
        hash: u64,
    },
    ClipboardText {
        text: String,
    },
    /// 编码后剪贴板图片的一个分片，结构与控制端
    /// [`ControlMessage::ClipboardImage`] 保持一致。
    ClipboardImage {
        width: u32,
        height: u32,
        total_len: u32,
        offset: u32,
        data: Vec<u8>,
    },
    FileOffer {
        transfer_id: u32,
        name: String,
        size: u64,
        sha256: [u8; 32],
    },
    FileAccept {
        transfer_id: u32,
    },
    FileChunk {
        transfer_id: u32,
        offset: u64,
        data: Vec<u8>,
    },
    FileComplete {
        transfer_id: u32,
    },
    FileCancel {
        transfer_id: u32,
    },
    /// Offer 中使用了全零摘要哨兵的共享文件所对应的 SHA-256。
    /// 在最后一个分片之后、`FileComplete` 之前发送。
    FileDigest {
        transfer_id: u32,
        sha256: [u8; 32],
    },
    Pong {
        sequence: u64,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
    Bye {
        reason: String,
    },
}

impl HostMessage {
    /// 当控制端协商启用明文通道时，视频类消息可走带标签的明文通道；
    /// 其余消息仍保持 Noise 加密封装。
    pub fn is_video(&self) -> bool {
        matches!(
            self,
            Self::FrameChunk { .. } | Self::FrameRect { .. } | Self::CursorPos { .. }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayError {
    InvalidCode,
    RoomFull,
    RoomMissing,
    RateLimited,
    Conflict,
    Protocol(String),
    Unauthorized,
}

/// 与中继服务交换的 JSON 控制帧。`payload` 为不透明的 Noise 加密数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum RelayClientMessage {
    CreateShared {
        code: String,
        token: [u8; 32],
    },
    AttachHost {
        code: String,
        token: [u8; 32],
        slot: usize,
    },
    Create {
        code: String,
    },
    Join {
        code: String,
    },
    Payload {
        #[serde(with = "base64_vec")]
        data: Vec<u8>,
    },
    Leave,
    Ping,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum RelayServerMessage {
    Created {
        code: String,
        expires_in_secs: u64,
    },
    Joined {
        code: String,
    },
    PeerJoined,
    PeerLeft,
    Payload {
        #[serde(with = "base64_vec")]
        data: Vec<u8>,
    },
    Error {
        error: RelayError,
    },
    Pong,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct RelayHttpInfo {
    pub service: String,
    pub version: String,
    pub protocol: u16,
    pub rooms: usize,
    pub max_rooms: usize,
}

