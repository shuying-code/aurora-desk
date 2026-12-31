//! 线协议数据模型与 DTO 定义（对应 Java 工程中的 model.dto）。
//!
//! 包含角色枚举、视频编码格式、显示器/主机信息、键鼠事件、画质参数以及
//! 控制端/被控端/中继服务端之间流转的所有报文结构体。

use std::fmt; // 引入模块 std::fmt

use serde::{Deserialize, Serialize}; // 引入模块 serde::

use crate::protocol::codec::base64_vec; // 引入模块 crate::protocol::codec::base64_vec

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum Role { // 定义枚举 Role
    Host, // 构造或分支 Host
    Controller, // 构造或分支 Controller
} // 结束代码块

impl Role { // 实现方法或特征
    pub fn as_str(self) -> &'static str { // 定义公开函数 as_str
        match self { // 模式匹配分支
            Self::Host => "host", // 匹配分支处理
            Self::Controller => "controller", // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl fmt::Display for Role { // 实现方法或特征
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { // 定义函数 fmt
        f.write_str(self.as_str()) // 执行语句
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum Codec { // 定义枚举 Codec
    Jpeg, // 构造或分支 Jpeg
    H264, // 构造或分支 H264
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)] // 派生常用特征实现
pub struct MonitorInfo { // 定义结构体 MonitorInfo
    pub id: u32, // 字段/参数 id
    pub x: i32, // 字段/参数 x
    pub y: i32, // 字段/参数 y
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
    pub scale_factor: f32, // 字段/参数 scale_factor
} // 结束代码块

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] // 派生常用特征实现
pub struct HostInfo { // 定义结构体 HostInfo
    pub device_name: String, // 字段/参数 device_name
    pub os: String, // 字段/参数 os
    pub arch: String, // 字段/参数 arch
    pub app_version: String, // 字段/参数 app_version
    pub monitors: Vec<MonitorInfo>, // 字段/参数 monitors
} // 结束代码块

impl Default for HostInfo { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            device_name: "Aurora Desk".into(), // 字段/参数 device_name
            os: std::env::consts::OS.into(), // 字段/参数 os
            arch: std::env::consts::ARCH.into(), // 字段/参数 arch
            app_version: env!("CARGO_PKG_VERSION").into(), // 字段/参数 app_version
            monitors: Vec::new(), // 字段/参数 monitors
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum MouseButton { // 定义枚举 MouseButton
    Left, // 构造或分支 Left
    Right, // 构造或分支 Right
    Middle, // 构造或分支 Middle
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum MouseEventKind { // 定义枚举 MouseEventKind
    Down, // 构造或分支 Down
    Up, // 构造或分支 Up
} // 结束代码块

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum KeyEvent { // 定义枚举 KeyEvent
    Text { text: String }, // 构造或分支 Text
    Down { key: String }, // 构造或分支 Down
    Up { key: String }, // 构造或分支 Up
} // 结束代码块

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub struct QualityUpdate { // 定义结构体 QualityUpdate
    pub quality: u8, // 字段/参数 quality
    pub max_width: u32, // 字段/参数 max_width
    pub target_fps: u8, // 字段/参数 target_fps
    pub monitor_id: Option<u32>, // 字段/参数 monitor_id
} // 结束代码块

impl Default for QualityUpdate { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            // 全链路固定原画质：最高 JPEG 质量 + 原始分辨率上限。
            quality: 95, // 字段/参数 quality
            max_width: 7680, // 字段/参数 max_width
            target_fps: 60, // 字段/参数 target_fps
            monitor_id: None, // 字段/参数 monitor_id
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 由控制端发送给被控端的消息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum ControlMessage { // 定义枚举 ControlMessage
    Hello { // 构造或分支 Hello
        version: u16, // 字段/参数 version
        client_name: String, // 字段/参数 client_name
        client_os: String, // 字段/参数 client_os
        app_version: String, // 字段/参数 app_version
    }, // 结束代码块
    RequestKeyframe, // 构造或分支 RequestKeyframe
    /// 控制端丢失了光标字形（或收到了尚未见过形状的光标位置），
    /// 请求被控端重新发送该光标形状。
    RequestCursorShape { // 构造或分支 RequestCursorShape
        hash: u64, // 字段/参数 hash
    }, // 结束代码块
    SetQuality(QualityUpdate), // 调用 SetQuality
    PointerMove { // 构造或分支 PointerMove
        monitor_id: u32, // 字段/参数 monitor_id
        x: f64, // 字段/参数 x
        y: f64, // 字段/参数 y
    }, // 结束代码块
    MouseButton { // 构造或分支 MouseButton
        button: MouseButton, // 字段/参数 button
        action: MouseEventKind, // 字段/参数 action
    }, // 结束代码块
    Wheel { // 构造或分支 Wheel
        horizontal: i32, // 字段/参数 horizontal
        vertical: i32, // 字段/参数 vertical
    }, // 结束代码块
    Key(KeyEvent), // 调用 Key
    ClipboardText { // 构造或分支 ClipboardText
        text: String, // 字段/参数 text
    }, // 结束代码块
    /// 编码后剪贴板图片的一个分片。`width`/`height` 表示解码后的图片尺寸，
    /// `total_len` 是编码后 PNG 的总大小，`data` 是按顺序排列的单个 PNG 分片，
    /// 最大不超过 [`CLIPBOARD_IMAGE_CHUNK`] 字节。
    ClipboardImage { // 构造或分支 ClipboardImage
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        total_len: u32, // 字段/参数 total_len
        offset: u32, // 字段/参数 offset
        data: Vec<u8>, // 字段/参数 data
    }, // 结束代码块
    /// 控制端请求被控端尝试建立直连 P2P 数据通道。该令牌仅在中继 Noise 会话内
    /// 交换，并绑定到 P2P 握手的 prologue 中。
    P2pRequest { // 构造或分支 P2pRequest
        client_token: [u8; 32], // 字段/参数 client_token
    }, // 结束代码块
    /// 确认已接收某个 P2P 数据帧。通过可靠的中继控制通道发送，
    /// 以便被控端检测静默失效的 UDP 路径。
    P2pAck { // 构造或分支 P2pAck
        generation: u32, // 字段/参数 generation
        seq: u64, // 字段/参数 seq
    }, // 结束代码块
    FileOffer { // 构造或分支 FileOffer
        transfer_id: u32, // 字段/参数 transfer_id
        name: String, // 字段/参数 name
        size: u64, // 字段/参数 size
        sha256: [u8; 32], // 字段/参数 sha256
    }, // 结束代码块
    FileAccept { // 构造或分支 FileAccept
        transfer_id: u32, // 字段/参数 transfer_id
    }, // 结束代码块
    FileChunk { // 构造或分支 FileChunk
        transfer_id: u32, // 字段/参数 transfer_id
        offset: u64, // 字段/参数 offset
        data: Vec<u8>, // 字段/参数 data
    }, // 结束代码块
    FileComplete { // 构造或分支 FileComplete
        transfer_id: u32, // 字段/参数 transfer_id
    }, // 结束代码块
    FileCancel { // 构造或分支 FileCancel
        transfer_id: u32, // 字段/参数 transfer_id
    }, // 结束代码块
    /// Offer 中使用了全零摘要哨兵的文件所对应的 SHA-256。
    /// 控制端完成上传时，由被控端校验该摘要。
    FileDigest { // 构造或分支 FileDigest
        transfer_id: u32, // 字段/参数 transfer_id
        sha256: [u8; 32], // 字段/参数 sha256
    }, // 结束代码块
    Ping { // 构造或分支 Ping
        sequence: u64, // 字段/参数 sequence
    }, // 结束代码块
    Bye, // 构造或分支 Bye
    SetVideoCodec(Codec), // 调用 SetVideoCodec
} // 结束代码块

/// 由被控端发送给控制端的消息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum HostMessage { // 定义枚举 HostMessage
    Welcome { // 构造或分支 Welcome
        version: u16, // 字段/参数 version
        host: HostInfo, // 字段/参数 host
        session_code: String, // 字段/参数 session_code
    }, // 结束代码块
    /// 被控桌面当前处于 Windows 安全桌面（Win+L 锁屏或 UAC 授权提示）。
    /// 当受信任的 LocalSystem 辅助进程正在采集画面且控制端输入会路由到该桌面时，
    /// `interactive` 为 `true`。
    SecureDesktop { // 构造或分支 SecureDesktop
        active: bool, // 字段/参数 active
        interactive: bool, // 字段/参数 interactive
        reason: String, // 字段/参数 reason
    }, // 结束代码块
    /// 被控端接受了 P2P 请求。`host_token` 将 P2P 握手绑定到当前中继会话。
    P2pAccept { // 构造或分支 P2pAccept
        generation: u32, // 字段/参数 generation
        host_token: [u8; 32], // 字段/参数 host_token
    }, // 结束代码块
    P2pReject { // 构造或分支 P2pReject
        reason: String, // 字段/参数 reason
    }, // 结束代码块
    /// 通告数据面切换。回退到中继绝不会静默进行。
    P2pStatus { // 构造或分支 P2pStatus
        generation: u32, // 字段/参数 generation
        active: bool, // 字段/参数 active
        reason: String, // 字段/参数 reason
    }, // 结束代码块
    /// 即使画面静止，也保持 P2P 链路的可观测性。
    P2pHeartbeat { // 构造或分支 P2pHeartbeat
        generation: u32, // 字段/参数 generation
        seq: u64, // 字段/参数 seq
    }, // 结束代码块
    /// 当控制端协商启用明文视频时，紧随 `Welcome` 之后发送。
    /// 自此消息起，每一条被控端发往控制端的载荷都携带一个单字节线协议标签。
    PlainVideoEnabled, // 构造或分支 PlainVideoEnabled
    FrameChunk { // 构造或分支 FrameChunk
        seq: u64, // 字段/参数 seq
        /// 会话内单调递增的数据面代次。`0` 表示中继，
        /// 后续值在每次 P2P 激活或回退时变化。
        generation: u32, // 字段/参数 generation
        monitor_id: u32, // 字段/参数 monitor_id
        codec: Codec, // 字段/参数 codec
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        timestamp_ms: u64, // 字段/参数 timestamp_ms
        keyframe: bool, // 字段/参数 keyframe
        total_len: u32, // 字段/参数 total_len
        offset: u32, // 字段/参数 offset
        data: Vec<u8>, // 字段/参数 data
    }, // 结束代码块
    /// 局部区域更新：JPEG 载荷仅覆盖 `frame_width` × `frame_height` 画布内的
    /// `x/y/width/height` 矩形区域。控制端将解码后的补丁拼接到保留的画布上，
    /// 而非重新解码整帧。完整帧仍使用 [`Self::FrameChunk`]。
    FrameRect { // 构造或分支 FrameRect
        seq: u64, // 字段/参数 seq
        generation: u32, // 字段/参数 generation
        monitor_id: u32, // 字段/参数 monitor_id
        codec: Codec, // 字段/参数 codec
        frame_width: u32, // 字段/参数 frame_width
        frame_height: u32, // 字段/参数 frame_height
        x: u32, // 字段/参数 x
        y: u32, // 字段/参数 y
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        timestamp_ms: u64, // 字段/参数 timestamp_ms
        keyframe: bool, // 字段/参数 keyframe
        total_len: u32, // 字段/参数 total_len
        offset: u32, // 字段/参数 offset
        data: Vec<u8>, // 字段/参数 data
    }, // 结束代码块
    /// 由被控端在每次光标形状变化时渲染一次的真实系统光标字形。
    /// 采用非预乘（straight）Alpha 的 RGBA PNG 格式。
    CursorShape { // 构造或分支 CursorShape
        hash: u64, // 字段/参数 hash
        width: u16, // 字段/参数 width
        height: u16, // 字段/参数 height
        hotspot_x: u16, // 字段/参数 hotspot_x
        hotspot_y: u16, // 字段/参数 hotspot_y
        png: Vec<u8>, // 字段/参数 png
    }, // 结束代码块
    /// 被控端当前光标位置。`x`/`y` 为显示器本地物理像素坐标下的热点位置；
    /// 控制端按与画面像素相同的方式将其缩放到传输分辨率画布中。
    CursorPos { // 构造或分支 CursorPos
        monitor_id: u32, // 字段/参数 monitor_id
        x: i32, // 字段/参数 x
        y: i32, // 字段/参数 y
        visible: bool, // 字段/参数 visible
        hash: u64, // 字段/参数 hash
    }, // 结束代码块
    ClipboardText { // 构造或分支 ClipboardText
        text: String, // 字段/参数 text
    }, // 结束代码块
    /// 编码后剪贴板图片的一个分片，结构与控制端
    /// [`ControlMessage::ClipboardImage`] 保持一致。
    ClipboardImage { // 构造或分支 ClipboardImage
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        total_len: u32, // 字段/参数 total_len
        offset: u32, // 字段/参数 offset
        data: Vec<u8>, // 字段/参数 data
    }, // 结束代码块
    FileOffer { // 构造或分支 FileOffer
        transfer_id: u32, // 字段/参数 transfer_id
        name: String, // 字段/参数 name
        size: u64, // 字段/参数 size
        sha256: [u8; 32], // 字段/参数 sha256
    }, // 结束代码块
    FileAccept { // 构造或分支 FileAccept
        transfer_id: u32, // 字段/参数 transfer_id
    }, // 结束代码块
    FileChunk { // 构造或分支 FileChunk
        transfer_id: u32, // 字段/参数 transfer_id
        offset: u64, // 字段/参数 offset
        data: Vec<u8>, // 字段/参数 data
    }, // 结束代码块
    FileComplete { // 构造或分支 FileComplete
        transfer_id: u32, // 字段/参数 transfer_id
    }, // 结束代码块
    FileCancel { // 构造或分支 FileCancel
        transfer_id: u32, // 字段/参数 transfer_id
    }, // 结束代码块
    /// Offer 中使用了全零摘要哨兵的共享文件所对应的 SHA-256。
    /// 在最后一个分片之后、`FileComplete` 之前发送。
    FileDigest { // 构造或分支 FileDigest
        transfer_id: u32, // 字段/参数 transfer_id
        sha256: [u8; 32], // 字段/参数 sha256
    }, // 结束代码块
    Pong { // 构造或分支 Pong
        sequence: u64, // 字段/参数 sequence
    }, // 结束代码块
    Notice { // 构造或分支 Notice
        level: NoticeLevel, // 字段/参数 level
        text: String, // 字段/参数 text
    }, // 结束代码块
    Bye { // 构造或分支 Bye
        reason: String, // 字段/参数 reason
    }, // 结束代码块
} // 结束代码块

impl HostMessage { // 实现方法或特征
    /// 当控制端协商启用明文通道时，视频类消息可走带标签的明文通道；
    /// 其余消息仍保持 Noise 加密封装。
    pub fn is_video(&self) -> bool { // 定义公开函数 is_video
        matches!( // 执行语句
            self, // 传入或列举 self
            Self::FrameChunk { .. } | Self::FrameRect { .. } | Self::CursorPos { .. } // 执行语句
        ) // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum NoticeLevel { // 定义枚举 NoticeLevel
    Info, // 构造或分支 Info
    Warning, // 构造或分支 Warning
    Error, // 构造或分支 Error
} // 结束代码块

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum RelayError { // 定义枚举 RelayError
    InvalidCode, // 构造或分支 InvalidCode
    RoomFull, // 构造或分支 RoomFull
    RoomMissing, // 构造或分支 RoomMissing
    RateLimited, // 构造或分支 RateLimited
    Conflict, // 构造或分支 Conflict
    Protocol(String), // 调用 Protocol
    Unauthorized, // 构造或分支 Unauthorized
} // 结束代码块

/// 与中继服务交换的 JSON 控制帧。`payload` 为不透明的 Noise 加密数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case", tag = "type")] // 序列化/反序列化属性
pub enum RelayClientMessage { // 定义枚举 RelayClientMessage
    CreateShared { // 构造或分支 CreateShared
        code: String, // 字段/参数 code
        token: [u8; 32], // 字段/参数 token
    }, // 结束代码块
    AttachHost { // 构造或分支 AttachHost
        code: String, // 字段/参数 code
        token: [u8; 32], // 字段/参数 token
        slot: usize, // 字段/参数 slot
    }, // 结束代码块
    Create { // 构造或分支 Create
        code: String, // 字段/参数 code
    }, // 结束代码块
    Join { // 构造或分支 Join
        code: String, // 字段/参数 code
    }, // 结束代码块
    Payload { // 构造或分支 Payload
        #[serde(with = "base64_vec")] // 序列化/反序列化属性
        data: Vec<u8>, // 字段/参数 data
    }, // 结束代码块
    Leave, // 构造或分支 Leave
    Ping, // 构造或分支 Ping
} // 结束代码块

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case", tag = "type")] // 序列化/反序列化属性
pub enum RelayServerMessage { // 定义枚举 RelayServerMessage
    Created { // 构造或分支 Created
        code: String, // 字段/参数 code
        expires_in_secs: u64, // 字段/参数 expires_in_secs
    }, // 结束代码块
    Joined { // 构造或分支 Joined
        code: String, // 字段/参数 code
    }, // 结束代码块
    PeerJoined, // 构造或分支 PeerJoined
    PeerLeft, // 构造或分支 PeerLeft
    Payload { // 构造或分支 Payload
        #[serde(with = "base64_vec")] // 序列化/反序列化属性
        data: Vec<u8>, // 字段/参数 data
    }, // 结束代码块
    Error { // 构造或分支 Error
        error: RelayError, // 字段/参数 error
    }, // 结束代码块
    Pong, // 构造或分支 Pong
} // 结束代码块

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub struct RelayHttpInfo { // 定义结构体 RelayHttpInfo
    pub service: String, // 字段/参数 service
    pub version: String, // 字段/参数 version
    pub protocol: u16, // 字段/参数 protocol
    pub rooms: usize, // 字段/参数 rooms
    pub max_rooms: usize, // 字段/参数 max_rooms
} // 结束代码块

