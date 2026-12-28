//! 控制端远程会话编排服务（对应 Java 工程中的 `com.aurora.client.service` 包）。

use std::{
    collections::HashMap,
    fmt,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use anyhow::{anyhow, bail, Result};
use crate::service::clipboard_service::{ClipboardBridge, ClipboardEvent, ClipboardImage};
use crate::service::file_service::{
    FileOfferInfo, IncomingTransfer, OutgoingFile, TRANSFER_CHUNKS_PER_TICK, TRANSFER_TICK_INTERVAL,
};
use crate::infrastructure::network::{relay_preferences, IpFamily, RelayChoice, RelayEndpoint};
use aurora_common::p2p::{connect_controller, P2pDataStats};
use aurora_common::proto::{
    decode_host, derive_p2p_session_id, encode_control, image_chunks, normalize_code, now_ms,
    AssembledFrame, ClipboardImageAssembler, Codec, ControlMessage, FrameAssembler, FrameGate,
    HostInfo, HostMessage, KeyEvent, MessageWire, MouseButton, MouseEventKind, NoticeLevel,
    ProtoError, QualityUpdate, RelayServerMessage, SecureSession,
    FILE_DIGEST_PENDING, MAX_WS_MESSAGE, PROTOCOL_VERSION,
};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use rand::Rng;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::infrastructure::network::session_transport::{
    connect_relay_with_preference, join_room, RelayWire, Ws,
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const COMMAND_QUEUE: usize = 64;
const EVENT_QUEUE: usize = 128;
const FRAME_EVENT_QUEUE: usize = 3;
const FRAME_DECODE_QUEUE: usize = 3;
const RECONNECT_BASE: Duration = Duration::from_secs(1);
const RECONNECT_MAX: Duration = Duration::from_secs(20);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(8);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(30);
const FRAME_REASSEMBLY_TIMEOUT_MS: u64 = 2_000;
const P2P_SETUP_TIMEOUT: Duration = Duration::from_secs(12);
const P2P_DATA_TIMEOUT: Duration = Duration::from_secs(5);
const P2P_STATS_INTERVAL: Duration = Duration::from_secs(2);
const P2P_EVENT_QUEUE: usize = 64;
const FILE_PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const FILE_UPLOAD_ACCEPT_TIMEOUT: Duration = Duration::from_secs(30);
const ROUTE_PROBE_INTERVAL: Duration = Duration::from_secs(45);
const ROUTE_PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const ROUTE_SWITCH_VOTES: u32 = 2;
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);
/// 上传传输 ID 位于高半区，确保永远不会与被控端提供的下载 ID（从 1 开始）
/// 发生冲突。
const FILE_UPLOAD_ID_BASE: u32 = 0x8000_0000;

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
    /// 保存被控端所提供文件的目录。为 `None` 时拒绝所有下载。
    pub download_dir: Option<PathBuf>,
    /// 可选的 UDP 打洞会合地址。为空或 `None` 时保持仅走中继。
    pub p2p_server: Option<String>,
    /// 请求硬件 H.264 解码器输出 NV12，以便 GPU 着色器直接渲染
    /// （跳过 CPU 的 NV12->RGBA 转换，并将管道 I/O 减少 62.5%）。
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
            relay_url: crate::infrastructure::network::session_transport::default_relay(),
            code: String::new(),
            password: String::new(),
            client_name: format!("Aurora Desk ({})", std::env::consts::OS),
            quality: crate::repository::settings_repository::ORIGINAL_QUALITY,
            max_width: crate::repository::settings_repository::ORIGINAL_MAX_WIDTH,
            target_fps: 60,
            input_enabled: true,
            allow_clipboard: false,
            allow_clipboard_image: false,
            auto_reconnect: true,
            download_dir: Some(crate::service::file_service::default_download_dir()),
            p2p_server: None,
            prefer_nv12: false,
        }
    }
}

impl ControllerConfig {
    pub fn p2p_endpoint(&self) -> Result<Option<SocketAddr>> {
        aurora_common::p2p::derive_p2p_endpoint(&self.relay_url, self.p2p_server.as_deref())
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
        monitors: Vec<aurora_common::proto::MonitorInfo>,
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

    pub(crate) fn session_id(&self) -> Option<u64> {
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
    /// 该帧捕获时的被控端墙钟时间戳（Unix 毫秒）。
    pub timestamp_ms: u64,
    pub monitor_id: u32,
    /// 该载荷所在画布的宽度。整帧时等于 `width`。
    pub frame_width: u32,
    /// 该载荷所在画布的高度。整帧时等于 `height`。
    pub frame_height: u32,
    /// 局部更新在画布空间中的 X 偏移；整帧时为 `0,0`。
    pub x: u32,
    /// 局部更新在画布空间中的 Y 偏移；整帧时为 `0,0`。
    pub y: u32,
    /// 载荷（整幅图像或局部补丁）的像素宽度。
    pub width: u32,
    /// 载荷（整幅图像或局部补丁）的像素高度。
    pub height: u32,
    pub rgba: Vec<u8>,
    /// 启用 `prefer_nv12` 时的可选 BT.709 有限范围 NV12 平面数据。
    pub nv12: Option<Arc<Vec<u8>>>,
    pub codec: Codec,
    /// 原始 JPEG 载荷，保留以便本地浏览器 UI 直接传输已编码帧，
    /// 无需对解码后的 RGBA 缓冲重新编码。
    pub jpeg: Vec<u8>,
    pub received_at: Instant,
    /// 已编码载荷长度（协商启用时包括 H.264）。
    pub jpeg_bytes: usize,
    /// 当该帧由经认证的 UDP P2P 路径重组而成时为 `true`。
    pub via_p2p: bool,
}

impl RemoteFrame {
    /// 指示该载荷是否重定义了整个远端画布。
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

/// 被控端光标在显示器局部物理像素坐标下的真实位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorState {
    pub monitor_id: u32,
    pub x: i32,
    pub y: i32,
    pub visible: bool,
    pub hash: u64,
}

/// 由被控端渲染的光标字形，仅在光标形态变化时下发一次。
#[derive(Debug, Clone)]
pub struct CursorShapeInfo {
    pub hash: u64,
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
    pub png: Vec<u8>,
}

/// 会话当前使用的中继地址族及备选地址族的测量结果，
/// 由会话内地址族监视器定期刷新。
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

pub struct ControllerSession {
    pub commands: mpsc::Sender<ControllerCommand>,
    pub events: ControllerEvents,
    native_cursor_active: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

pub struct ControllerEvents {
    control: mpsc::Receiver<ControllerEvent>,
    cursor: crate::infrastructure::network::latest::Receiver<CursorState>,
    frames: mpsc::Receiver<RemoteFrame>,
}

impl ControllerEvents {
    pub async fn recv(&mut self) -> Option<ControllerEvent> {
        tokio::select! {
            biased;
            Some(event) = self.control.recv() => Some(event),
            Some(cursor) = self.cursor.recv() => Some(ControllerEvent::Cursor(cursor)),
            Some(frame) = self.frames.recv() => Some(ControllerEvent::Frame(frame)),
            else => None,
        }
    }

    pub fn try_recv(&mut self) -> Result<ControllerEvent, mpsc::error::TryRecvError> {
        match self.control.try_recv() {
            Ok(event) => Ok(event),
            Err(control_state) => match self.cursor.try_recv() {
                Ok(cursor) => Ok(ControllerEvent::Cursor(cursor)),
                Err(_) => match self.frames.try_recv() {
                    Ok(frame) => Ok(ControllerEvent::Frame(frame)),
                    Err(mpsc::error::TryRecvError::Empty) => Err(mpsc::error::TryRecvError::Empty),
                    Err(mpsc::error::TryRecvError::Disconnected) => Err(control_state),
                },
            },
        }
    }
}

#[derive(Clone)]
struct FrameOutput {
    tx: mpsc::Sender<RemoteFrame>,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

impl ControllerSession {
    pub fn connect(runtime: &tokio::runtime::Handle, config: ControllerConfig) -> Self {
        Self::connect_with_repaint(runtime, config, || {})
    }

    pub(crate) fn connect_with_repaint(
        runtime: &tokio::runtime::Handle,
        config: ControllerConfig,
        repaint: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel(COMMAND_QUEUE);
        let (event_tx, event_rx) = mpsc::channel(EVENT_QUEUE);
        let (cursor_tx, cursor_rx) = crate::infrastructure::network::latest::channel();
        let (frame_tx, frame_rx) = mpsc::channel(FRAME_EVENT_QUEUE);
        let native_cursor_active = Arc::new(AtomicBool::new(false));
        let task_native_cursor = native_cursor_active.clone();
        let output = FrameOutput {
            tx: frame_tx,
            repaint: Arc::new(repaint),
        };
        let task = runtime.spawn(async move {
            run_controller(
                config,
                cmd_rx,
                event_tx,
                cursor_tx,
                output,
                task_native_cursor,
            )
            .await;
        });
        Self {
            commands: cmd_tx,
            events: ControllerEvents {
                control: event_rx,
                cursor: cursor_rx,
                frames: frame_rx,
            },
            native_cursor_active,
            task,
        }
    }

    pub fn set_native_cursor_active(&self, active: bool) {
        self.native_cursor_active.store(active, Ordering::Relaxed);
    }

    pub fn try_command(&self, command: ControllerCommand) -> bool {
        if matches!(command, ControllerCommand::PointerMove { .. }) && self.commands.capacity() <= 8
        {
            return false;
        }
        self.commands.try_send(command).is_ok()
    }

    pub fn stop(&mut self) {
        let _ = self.commands.try_send(ControllerCommand::Stop);
        self.task.abort();
    }
}

impl Drop for ControllerSession {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// 新的被控端会话会将帧序号重置为 0，因此控制端在接受新帧前
/// 必须清除上一会话的高水位标记。
pub(crate) fn accepts_frame(last_seq: u64, seq: u64) -> bool {
    seq > last_seq
}

/// 判断局部更新是否可以应用到保留画布上。
///
/// 会话的首帧没有可比较的基准。此后，局部补丁必须紧接上一已应用序号；
/// 否则缺失的补丁会留下陈旧区域，调用方应请求完整关键帧。
pub(crate) fn partial_frame_is_contiguous(last_seq: u64, seq: u64) -> bool {
    last_seq == 0 || last_seq.checked_add(1) == Some(seq)
}

/// 解包一个被控端载荷。被控端发送 `PlainVideoEnabled` 后，每个载荷都携带
/// 一个 1 字节的线路标签：`WIRE_PLAIN_TAG` 标识明文 bincode 视频，
/// `WIRE_SEALED_TAG` 标识 Noise 密文。在此之前（或对接旧版被控端时），
/// 载荷为无标签密文并按密文解包；绝不将未知字节当作明文信任。
fn open_host_payload(
    session: &mut SecureSession,
    payload: &[u8],
    plain_video: bool,
) -> Result<HostMessage, ProtoError> {
    if plain_video {
        if let [aurora_common::proto::WIRE_PLAIN_TAG, rest @ ..] = payload {
            return decode_host(rest);
        }
        if let [aurora_common::proto::WIRE_SEALED_TAG, rest @ ..] = payload {
            let opened = session
                .open(rest)
                .map_err(|_| ProtoError::Crypto("会话密文校验失败".into()))?;
            return decode_host(&opened);
        }
    }
    let opened = session
        .open(payload)
        .map_err(|_| ProtoError::Crypto("会话密文校验失败".into()))?;
    decode_host(&opened)
}

fn heartbeat_expired(last_inbound: Instant, now: Instant, timeout: Duration) -> bool {
    now.saturating_duration_since(last_inbound) > timeout
}

#[derive(Default)]
struct ReconnectState {
    attempt: u32,
    preferred: Option<IpFamily>,
}

async fn run_controller(
    mut config: ControllerConfig,
    mut commands: mpsc::Receiver<ControllerCommand>,
    events: mpsc::Sender<ControllerEvent>,
    cursor_tx: crate::infrastructure::network::latest::Sender<CursorState>,
    frames: FrameOutput,
    native_cursor_active: Arc<AtomicBool>,
) {
    let mut reconnect = ReconnectState::default();
    loop {
        if reconnect.attempt == 0 {
            emit_status(&events, ControllerStatus::Connecting);
        }
        let reason = match connect_once(
            &config,
            &mut commands,
            &events,
            &cursor_tx,
            &frames,
            &native_cursor_active,
            &mut reconnect,
        )
        .await
        {
                Ok(()) => {
                    emit_status(&events, ControllerStatus::Stopped("远程会话已结束".into()));
                    return;
                }
                Err(Failure::Auth(reason)) => {
                    emit_status(&events, ControllerStatus::AuthFailed(reason));
                    return;
                }
                Err(Failure::Stopped) => {
                    emit_status(&events, ControllerStatus::Stopped("已断开远程会话".into()));
                    return;
                }
                Err(Failure::Network(reason)) => reason,
                Err(Failure::RouteSwitch { family, reason }) => {
                    reconnect.preferred = Some(family);
                    reason
                }
            };
        if !config.auto_reconnect {
            emit_status(&events, ControllerStatus::Stopped(reason));
            return;
        }
        reconnect.attempt = reconnect.attempt.saturating_add(1);
        let attempt = reconnect.attempt;
        emit_status(&events, ControllerStatus::Reconnecting { attempt, reason });
        let delay = RECONNECT_BASE
            .saturating_mul(1 << attempt.min(4))
            .min(RECONNECT_MAX);
        tokio::time::sleep(delay).await;
        while let Ok(command) = commands.try_recv() {
            match command {
                ControllerCommand::Stop => {
                    emit_status(&events, ControllerStatus::Stopped("已断开远程会话".into()));
                    return;
                }
                ControllerCommand::SetQuality(update) => {
                    config.quality = crate::repository::settings_repository::ORIGINAL_QUALITY;
                    config.max_width = crate::repository::settings_repository::ORIGINAL_MAX_WIDTH;
                    config.target_fps = update.target_fps.clamp(
                        crate::repository::settings_repository::MIN_TARGET_FPS,
                        crate::repository::settings_repository::MAX_TARGET_FPS,
                    );
                }
                _ => {}
            }
        }
    }
}

enum Failure {
    Network(String),
    RouteSwitch { family: IpFamily, reason: String },
    Auth(String),
    Stopped,
}

impl From<anyhow::Error> for Failure {
    fn from(value: anyhow::Error) -> Self {
        Self::Network(value.to_string())
    }
}

impl Failure {
    fn on_relay_loss(fallback: Option<IpFamily>, reason: String) -> Self {
        match fallback {
            Some(family) => Self::RouteSwitch { family, reason },
            None => Self::Network(reason),
        }
    }
}

async fn connect_once(
    config: &ControllerConfig,
    commands: &mut mpsc::Receiver<ControllerCommand>,
    events: &mpsc::Sender<ControllerEvent>,
    cursor_tx: &crate::infrastructure::network::latest::Sender<CursorState>,
    frames: &FrameOutput,
    native_cursor_active: &Arc<AtomicBool>,
    reconnect: &mut ReconnectState,
) -> Result<(), Failure> {
    let code =
        normalize_code(&config.code).map_err(|_| Failure::Auth("会话码格式不正确".into()))?;
    aurora_common::proto::validate_password(&config.password)
        .map_err(|_| Failure::Auth("密码至少 12 位，且不能是纯数字".into()))?;
    let p2p_server = config
        .p2p_endpoint()
        .map_err(|err| Failure::Network(err.to_string()))?;

    let (mut ws, route, endpoint) =
        connect_relay_with_preference(&config.relay_url, reconnect.preferred).await?;
    reconnect.preferred = reconnect.preferred.filter(|&family| family == route.family);
    let fallback = (!endpoint.is_ip_literal()).then_some(route.family.other());
    join_room(&mut ws, &code)
        .await
        .map_err(|err| Failure::Network(err.to_string()))?;
    emit_status(events, ControllerStatus::Authenticating);
    let mut wire = RelayWire::new(ws);
    let mut session = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        aurora_common::proto::handshake_initiator(&config.password, &code, &mut wire),
    )
    .await
    .map_err(|_| Failure::Auth("加密握手超时".into()))?
    .map_err(|err| {
        if wire.connection_failed() {
            Failure::on_relay_loss(fallback, err.to_string())
        } else {
            Failure::Auth("密码错误或对端未响应".into())
        }
    })?;

    let ffmpeg = crate::infrastructure::video::ffmpeg_path();
    let mut client_os = std::env::consts::OS.to_string();
    if ffmpeg.is_some() {
        client_os.push_str(aurora_common::proto::H264_HELLO_SUFFIX);
    }
    // 桌面控制端声明：接受明文画面（低延迟）与独立光标通道（被控端省资源）。
    client_os.push_str(aurora_common::proto::PLAIN_VIDEO_HELLO_SUFFIX);
    client_os.push_str(aurora_common::proto::CURSOR_META_HELLO_SUFFIX);
    let hello = ControlMessage::Hello {
        version: aurora_common::proto::PROTOCOL_VERSION,
        client_name: config.client_name.clone(),
        client_os,
        app_version: env!("CARGO_PKG_VERSION").into(),
    };
    send_control(&mut session, &mut wire, &hello)
        .await
        .map_err(|err| Failure::Network(err.to_string()))?;

    let (welcome_version, welcome, welcome_code) = wait_welcome(&mut session, &mut wire)
        .await
        .map_err(|err| Failure::Network(err.to_string()))?;
    validate_welcome(welcome_version, &welcome.app_version, &welcome_code, &code)
        .map_err(Failure::Auth)?;
    if welcome.app_version != env!("CARGO_PKG_VERSION") {
        let _ = events
            .send(ControllerEvent::Notice(
                NoticeLevel::Warning,
                format!(
                    "版本提示：被控端版本为 v{}，本机版本为 v{}，建议使用相同版本",
                    welcome.app_version,
                    env!("CARGO_PKG_VERSION")
                ),
            ))
            .await;
    }
    *reconnect = ReconnectState::default();
    let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
    events
        .send(ControllerEvent::Status(ControllerStatus::Connected {
            session_id,
            host: welcome.device_name.clone(),
            os: welcome.os.clone(),
            monitors: welcome.monitors.clone(),
        }))
        .await
        .map_err(|_| Failure::Stopped)?;

    let link = ControllerLink::new(wire, session);
    let writer_failed = link.writer_failed.clone();
    match connected_loop(
        config,
        link,
        commands,
        events,
        cursor_tx,
        frames,
        native_cursor_active,
        p2p_server,
        &code,
        route,
        endpoint,
        session_id,
        ffmpeg,
    )
    .await
    {
        Err(Failure::Network(reason)) if writer_failed.load(Ordering::Acquire) => {
            Err(Failure::on_relay_loss(fallback, reason))
        }
        result => result,
    }
}

fn validate_welcome(
    version: u16,
    host_version: &str,
    session_code: &str,
    expected_code: &str,
) -> std::result::Result<(), String> {
    if version != PROTOCOL_VERSION {
        return Err(format!(
            "协议版本不一致：被控端协议 v{}，当前客户端协议 v{}，请使用相同版本的 aurora-desk",
            version, PROTOCOL_VERSION
        ));
    }
    if session_code != expected_code {
        return Err("被控端会话码不匹配".into());
    }
    if host_version != env!("CARGO_PKG_VERSION") {
        log::warn!(
            "app version mismatch: host_version={host_version}, local_version={}",
            env!("CARGO_PKG_VERSION")
        );
    }
    Ok(())
}

async fn wait_welcome(
    session: &mut SecureSession,
    wire: &mut RelayWire,
) -> Result<(u16, HostInfo, String)> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let payload = tokio::time::timeout_at(deadline, wire.recv_payload())
            .await
            .map_err(|_| anyhow!("等待被控端信息超时"))??;
        let message = open_host_payload(session, &payload, false)?;
        match message {
            HostMessage::Welcome {
                version,
                host,
                session_code,
            } => return Ok((version, host, session_code)),
            HostMessage::Notice { level, text } => {
                if matches!(level, aurora_common::proto::NoticeLevel::Error) {
                    bail!("被控端拒绝会话: {text}");
                }
                log::warn!("handshake notice: level={level:?}, text={text}");
            }
            HostMessage::Bye { reason } => bail!("被控端关闭会话: {reason}"),
            _ => {}
        }
    }
}

enum P2pClientEvent {
    Ready {
        generation: u32,
        local: SocketAddr,
        remote: SocketAddr,
    },
    Frame {
        generation: u32,
        message: HostMessage,
    },
    Heartbeat {
        generation: u32,
        seq: u64,
    },
    Cursor(CursorState),
    CursorShape(CursorShapeInfo),
    Stats(P2pDataStats),
    Failed(String),
}

struct FrameDecodeJob {
    frame: AssembledFrame,
    via_p2p: bool,
    received_at: Instant,
}

fn emit_route(events: &mpsc::Sender<ControllerEvent>, route: &RelayChoice) {
    let _ = events.try_send(ControllerEvent::Route(RouteInfo {
        family: route.family.as_str().to_string(),
        remote: route.remote.to_string(),
        rtt_ms: route.rtt_ms,
        alt_family: route.family.other().as_str().to_string(),
        alt_rtt_ms: route.alternative_rtt_ms,
        reason: route.reason.clone(),
    }));
}

fn route_improvement(active: Option<u64>, alternative: Option<u64>) -> Option<(u64, u64)> {
    let (active, alternative) = (active?, alternative?);
    let improvement = active.saturating_sub(alternative);
    (improvement >= 25 && improvement * 100 >= active * 30).then_some((active, alternative))
}

struct ClientP2p {
    attempted: bool,
    requested_at: Option<Instant>,
    client_token: Option<[u8; 32]>,
    events: Option<mpsc::Receiver<P2pClientEvent>>,
    task: Option<tokio::task::JoinHandle<()>>,
    active: bool,
    generation: u32,
    last_activity: Instant,
    p2p_frames: u64,
    relay_frames: u64,
    stats: P2pDataStats,
    fallback_reason: Option<String>,
}

impl Default for ClientP2p {
    fn default() -> Self {
        Self {
            attempted: false,
            requested_at: None,
            client_token: None,
            events: None,
            task: None,
            active: false,
            generation: 0,
            last_activity: Instant::now(),
            p2p_frames: 0,
            relay_frames: 0,
            stats: P2pDataStats::default(),
            fallback_reason: None,
        }
    }
}

impl ClientP2p {
    fn transport_stats(&self) -> TransportStats {
        TransportStats {
            p2p_active: self.active,
            generation: self.generation,
            p2p_frames: self.p2p_frames,
            relay_frames: self.relay_frames,
            p2p_udp_datagrams_sent: self.stats.udp_datagrams_sent,
            p2p_udp_datagrams_received: self.stats.udp_datagrams_received,
            p2p_bytes_received: self.stats.bytes_received,
            fallback_reason: self.fallback_reason.clone(),
        }
    }

    fn deactivate(&mut self, reason: &str) {
        if self.active {
            self.generation = self.generation.saturating_add(1);
        }
        self.active = false;
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.events = None;
        self.fallback_reason = Some(reason.to_string());
    }
}

fn spawn_p2p_client(
    server: SocketAddr,
    code: String,
    password: String,
    session_id: [u8; 32],
    generation: u32,
    plain_video: Arc<AtomicBool>,
    events: mpsc::Sender<P2pClientEvent>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut p2p = match connect_controller(
            server,
            &code,
            &password,
            &session_id,
            generation,
            plain_video,
            P2P_SETUP_TIMEOUT,
        )
        .await
        {
            Ok(p2p) => p2p,
            Err(error) => {
                let _ = events
                    .send(P2pClientEvent::Failed(format!("{error:#}")))
                    .await;
                return;
            }
        };
        if events
            .send(P2pClientEvent::Ready {
                generation,
                local: p2p.local_addr(),
                remote: p2p.remote_addr(),
            })
            .await
            .is_err()
        {
            return;
        }
        let mut received_since_stats = 0_u64;
        loop {
            match p2p.recv_message().await {
                Ok(
                    message @ (HostMessage::FrameChunk { generation, .. }
                    | HostMessage::FrameRect { generation, .. }),
                ) => {
                    received_since_stats = received_since_stats.saturating_add(1);
                    if events
                        .send(P2pClientEvent::Frame {
                            generation,
                            message,
                        })
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(HostMessage::P2pHeartbeat { generation, seq }) => {
                    if events
                        .send(P2pClientEvent::Heartbeat { generation, seq })
                        .await
                        .is_err()
                    {
                        return;
                    }
                    // 即使画面静止，心跳也是天然的 2 秒时钟；借此保持 UDP 计数器刷新。
                    if events
                        .send(P2pClientEvent::Stats(p2p.stats()))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(HostMessage::Bye { reason }) => {
                    let _ = events
                        .send(P2pClientEvent::Failed(format!("被控端结束 P2P: {reason}")))
                        .await;
                    return;
                }
                Ok(HostMessage::CursorPos {
                    monitor_id,
                    x,
                    y,
                    visible,
                    hash,
                }) => {
                    if events
                        .send(P2pClientEvent::Cursor(CursorState {
                            monitor_id,
                            x,
                            y,
                            visible,
                            hash,
                        }))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(HostMessage::CursorShape {
                    hash,
                    width,
                    height,
                    hotspot_x,
                    hotspot_y,
                    png,
                }) => {
                    if events
                        .send(P2pClientEvent::CursorShape(CursorShapeInfo {
                            hash,
                            width,
                            height,
                            hotspot_x,
                            hotspot_y,
                            png,
                        }))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    let _ = events
                        .send(P2pClientEvent::Failed(format!("{error:#}")))
                        .await;
                    return;
                }
            }
            if received_since_stats >= 20 {
                received_since_stats = 0;
                if events
                    .send(P2pClientEvent::Stats(p2p.stats()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }
    })
}

type WsSink = futures_util::stream::SplitSink<Ws, Message>;
type WsStream = futures_util::stream::SplitStream<Ws>;

const CONTROLLER_CONTROL_QUEUE: usize = 64;

enum ControllerOutbound {
    Control(ControlMessage),
    MouseButtonAt {
        monitor_id: u32,
        x: f64,
        y: f64,
        button: MouseButton,
        action: MouseEventKind,
    },
    FlushPointerThen(ControlMessage),
    Raw(Message),
}

struct ControllerLink {
    session: Arc<parking_lot::Mutex<SecureSession>>,
    control_tx: mpsc::Sender<ControllerOutbound>,
    pointer_tx: crate::infrastructure::network::latest::Sender<(u32, f64, f64)>,
    incoming: WsStream,
    writer_failed: Arc<AtomicBool>,
    writer: tokio::task::JoinHandle<()>,
}

impl ControllerLink {
    fn new(wire: RelayWire, session: SecureSession) -> Self {
        let (sink, incoming) = wire.ws.split();
        let session = Arc::new(parking_lot::Mutex::new(session));
        let (control_tx, control_rx) = mpsc::channel(CONTROLLER_CONTROL_QUEUE);
        let (pointer_tx, pointer_rx) = crate::infrastructure::network::latest::channel();
        let writer_failed = Arc::new(AtomicBool::new(false));
        let writer = spawn_controller_writer(
            sink,
            session.clone(),
            control_rx,
            pointer_rx,
            writer_failed.clone(),
        );
        Self {
            session,
            control_tx,
            pointer_tx,
            incoming,
            writer_failed,
            writer,
        }
    }

    fn connection_failed(&self) -> bool {
        self.writer_failed.load(Ordering::Acquire)
    }

    async fn send_control(&self, message: ControlMessage) -> Result<()> {
        self.control_tx
            .send(ControllerOutbound::Control(message))
            .await
            .map_err(|_| anyhow!("中继写队列已关闭"))
    }

    async fn send_mouse_button_at(
        &self,
        monitor_id: u32,
        x: f64,
        y: f64,
        button: MouseButton,
        action: MouseEventKind,
    ) -> Result<()> {
        self.control_tx
            .send(ControllerOutbound::MouseButtonAt {
                monitor_id,
                x,
                y,
                button,
                action,
            })
            .await
            .map_err(|_| anyhow!("中继写队列已关闭"))
    }

    async fn send_flush_pointer_then(&self, message: ControlMessage) -> Result<()> {
        self.control_tx
            .send(ControllerOutbound::FlushPointerThen(message))
            .await
            .map_err(|_| anyhow!("中继写队列已关闭"))
    }

    fn queue_pointer(&self, monitor_id: u32, x: f64, y: f64) -> Result<()> {
        self.pointer_tx
            .replace((monitor_id, x, y))
            .map(|_| ())
            .map_err(|_| anyhow!("中继指针写队列已关闭"))
    }

    async fn send_raw(&self, message: Message) -> Result<()> {
        self.control_tx
            .send(ControllerOutbound::Raw(message))
            .await
            .map_err(|_| anyhow!("中继写队列已关闭"))
    }

    async fn recv_payload(&mut self) -> Result<Vec<u8>> {
        loop {
            let message = self
                .incoming
                .next()
                .await
                .ok_or_else(|| {
                    self.writer_failed.store(true, Ordering::Release);
                    anyhow!("中继连接已关闭")
                })?
                .inspect_err(|_| {
                    self.writer_failed.store(true, Ordering::Release);
                })?;
            match message {
                Message::Text(text) => {
                    let parsed: RelayServerMessage =
                        serde_json::from_str(text.as_str()).map_err(|err| {
                            anyhow!("中继消息格式错误: {err}")
                        })?;
                    match parsed {
                        RelayServerMessage::Payload { data } => return Ok(data),
                        RelayServerMessage::Error { error } => {
                            bail!("中继拒绝: {error:?}");
                        }
                        RelayServerMessage::PeerLeft => {
                            bail!("对端已离开房间");
                        }
                        RelayServerMessage::Pong => {}
                        _ => {}
                    }
                }
                Message::Binary(data) => {
                    if data.len() > MAX_WS_MESSAGE {
                        bail!("中继消息过大");
                    }
                    return Ok(data.to_vec());
                }
                Message::Ping(data) => {
                    self.send_raw(Message::Pong(data)).await?;
                }
                Message::Pong(_) | Message::Frame(_) => {}
                Message::Close(frame) => {
                    self.writer_failed.store(true, Ordering::Release);
                    let reason = frame
                        .map(|f| f.reason.to_string())
                        .unwrap_or_else(|| "对端关闭".into());
                    bail!("中继连接关闭: {reason}");
                }
            }
        }
    }

    fn open_host(&self, payload: &[u8], plain_video: bool) -> Result<HostMessage, ProtoError> {
        let mut guard = self.session.lock();
        open_host_payload(&mut guard, payload, plain_video)
    }
}

impl Drop for ControllerLink {
    fn drop(&mut self) {
        self.writer.abort();
    }
}

fn spawn_controller_writer(
    mut sink: WsSink,
    session: Arc<parking_lot::Mutex<SecureSession>>,
    mut control_rx: mpsc::Receiver<ControllerOutbound>,
    mut pointer_rx: crate::infrastructure::network::latest::Receiver<(u32, f64, f64)>,
    writer_failed: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                outbound = control_rx.recv() => {
                    let Some(outbound) = outbound else {
                        return;
                    };
                    if feed_controller_outbound(&mut sink, &session, &mut pointer_rx, outbound)
                        .await
                        .is_err()
                    {
                        writer_failed.store(true, Ordering::Release);
                        return;
                    }
                    for _ in 0..15 {
                        match control_rx.try_recv() {
                            Ok(next) => {
                                if feed_controller_outbound(&mut sink, &session, &mut pointer_rx, next)
                                    .await
                                    .is_err()
                                {
                                    writer_failed.store(true, Ordering::Release);
                                    return;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    if sink.flush().await.is_err() {
                        writer_failed.store(true, Ordering::Release);
                        return;
                    }
                }
                pos = pointer_rx.recv() => {
                    let Some((monitor_id, x, y)) = pos else {
                        return;
                    };
                    if feed_control_msg(
                        &mut sink,
                        &session,
                        &ControlMessage::PointerMove { monitor_id, x, y },
                    )
                    .await
                    .is_err()
                        || sink.flush().await.is_err()
                    {
                        writer_failed.store(true, Ordering::Release);
                        return;
                    }
                }
            }
        }
    })
}

async fn feed_controller_outbound(
    sink: &mut WsSink,
    session: &parking_lot::Mutex<SecureSession>,
    pointer_rx: &mut crate::infrastructure::network::latest::Receiver<(u32, f64, f64)>,
    outbound: ControllerOutbound,
) -> Result<()> {
    match outbound {
        ControllerOutbound::Control(message) => feed_control_msg(sink, session, &message).await,
        ControllerOutbound::MouseButtonAt {
            monitor_id,
            x,
            y,
            button,
            action,
        } => {
            // 点击携带最新权威坐标，丢弃先前尚未发出的过期移动。
            while pointer_rx.try_recv().is_ok() {}
            feed_control_msg(
                sink,
                session,
                &ControlMessage::PointerMove { monitor_id, x, y },
            )
            .await?;
            feed_control_msg(sink, session, &ControlMessage::MouseButton { button, action }).await
        }
        ControllerOutbound::FlushPointerThen(message) => {
            if let Ok((monitor_id, x, y)) = pointer_rx.try_recv() {
                feed_control_msg(
                    sink,
                    session,
                    &ControlMessage::PointerMove { monitor_id, x, y },
                )
                .await?;
            }
            feed_control_msg(sink, session, &message).await
        }
        ControllerOutbound::Raw(message) => {
            sink.feed(message).await?;
            Ok(())
        }
    }
}

async fn feed_control_msg(
    sink: &mut WsSink,
    session: &parking_lot::Mutex<SecureSession>,
    message: &ControlMessage,
) -> Result<()> {
    let plain = encode_control(message)?;
    // 在 await socket 之前释放锁，保证 Noise nonce 严格按实际发送顺序递增且不阻塞读解密。
    let sealed = session.lock().seal(&plain)?;
    if sealed.len() > MAX_WS_MESSAGE {
        bail!("中继消息过大");
    }
    sink.feed(Message::Binary(Bytes::from(sealed))).await?;
    Ok(())
}

fn cursor_meta_changed(prev: Option<(u32, bool, u64)>, next: CursorState) -> bool {
    prev != Some((next.monitor_id, next.visible, next.hash))
}

async fn connected_loop(
    config: &ControllerConfig,
    mut link: ControllerLink,
    commands: &mut mpsc::Receiver<ControllerCommand>,
    events: &mpsc::Sender<ControllerEvent>,
    cursor_tx: &crate::infrastructure::network::latest::Sender<CursorState>,
    frames: &FrameOutput,
    native_cursor_active: &Arc<AtomicBool>,
    p2p_server: Option<SocketAddr>,
    code: &str,
    mut route: RelayChoice,
    endpoint: RelayEndpoint,
    session_id: u64,
    ffmpeg: Option<std::path::PathBuf>,
) -> Result<(), Failure> {
    emit_route(events, &route);
    let can_switch_family = !endpoint.is_ip_literal();
    let alt_family = route.family.other();
    let mut switch_votes = 0_u32;
    let relay_key = endpoint.key();

    // 两个探测任务均测量客户端到中继的 RTT。该任务归会话所有，
    // 因此会话在探测或等待定时器期间被丢弃时也会随之停止。
    let (probe_tx, mut probe_rx) = mpsc::channel(1);
    let mut route_monitor = tokio::task::JoinSet::new();
    if can_switch_family {
        let active_addr = route.remote;
        route_monitor.spawn(async move {
            let mut ticker = tokio::time::interval(ROUTE_PROBE_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                let measurements = tokio::join!(
                    endpoint.probe_address(active_addr, ROUTE_PROBE_TIMEOUT),
                    endpoint.probe(alt_family, None, ROUTE_PROBE_TIMEOUT),
                );
                if probe_tx.send(measurements).await.is_err() {
                    return;
                }
            }
        });
    }

    let initial = QualityUpdate {
        quality: config.quality,
        max_width: config.max_width,
        target_fps: config.target_fps,
        monitor_id: None,
    };
    link.send_control(ControlMessage::SetQuality(initial))
        .await
        .map_err(|err| Failure::Network(err.to_string()))?;
    link.send_control(ControlMessage::RequestKeyframe)
        .await
        .map_err(|err| Failure::Network(err.to_string()))?;
    // 解码器可用时主动请求 H.264：即使握手回落到 JPEG，也能在会话内
    // 恢复硬件编码，避免 4K 原画长期走 JPEG 拥塞链路。
    if ffmpeg.is_some() {
        link.send_control(ControlMessage::SetVideoCodec(Codec::H264))
            .await
            .map_err(|err| Failure::Network(err.to_string()))?;
    }

    let (decode_tx, decode_rx) = mpsc::channel(FRAME_DECODE_QUEUE);
    let (fallback_tx, mut fallback_rx) = tokio::sync::oneshot::channel();
    let frame_output_lagged = Arc::new(AtomicBool::new(false));
    let mut decoder = tokio::task::JoinSet::new();
    decoder.spawn(run_frame_decoder(
        decode_rx,
        events.clone(),
        frames.clone(),
        frame_output_lagged.clone(),
        session_id,
        NativeDecoder {
            ffmpeg,
            h264: None,
            last_h264_seq: None,
            fallback: Some(fallback_tx),
            h264_retry_at: None,
            prefer_nv12: config.prefer_nv12,
        },
    ));
    let mut fallback_pending = true;
    let mut assembler = FrameAssembler::new();
    let mut gate = FrameGate::new();
    let mut p2p = ClientP2p::default();
    if p2p_server.is_some() {
        let mut client_token = [0_u8; 32];
        rand::thread_rng().fill(&mut client_token);
        p2p.attempted = true;
        p2p.requested_at = Some(Instant::now());
        p2p.client_token = Some(client_token);
        link.send_control(ControlMessage::P2pRequest { client_token })
            .await
            .map_err(|err| Failure::Network(err.to_string()))?;
    }
    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut sweep = tokio::time::interval(Duration::from_millis(100));
    sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut p2p_watchdog = tokio::time::interval(Duration::from_secs(1));
    p2p_watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut transport_tick = tokio::time::interval(P2P_STATS_INTERVAL);
    transport_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ping_seq = 0_u64;
    let mut last_ping: Option<(u64, Instant)> = None;
    let mut last_p2p_ack: Option<Instant> = None;
    let mut last_inbound = Instant::now();
    let mut last_cursor_meta: Option<(u32, bool, u64)> = None;
    let mut clipboard =
        ClipboardBridge::start(config.allow_clipboard || config.allow_clipboard_image);
    let mut clipboard_images = ClipboardImageAssembler::new();
    let mut download_offers: HashMap<u32, FileOfferInfo> = HashMap::new();
    let mut incoming_download: Option<IncomingTransfer> = None;
    let mut pending_upload: Option<(OutgoingFile, Instant)> = None;
    let mut active_upload: Option<OutgoingFile> = None;
    let mut upload_ack: Option<(FileOfferInfo, PathBuf)> = None;
    let mut next_upload_id = FILE_UPLOAD_ID_BASE;
    let mut last_file_progress: Option<Instant> = None;
    let mut file_tick = tokio::time::interval(TRANSFER_TICK_INTERVAL);
    file_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // 明文视频标记用于切换被控端载荷的线路标签解析。
    let plain_video = Arc::new(AtomicBool::new(false));
    // 一旦检测到补丁丢失便置位此标志；随后的扫描节拍会向被控端请求
    // 完整关键帧（限速），避免保留画布漂移出残影区域。
    let mut resync_due = false;
    let mut last_resync_request: Option<Instant> = None;

    loop {
        if link.connection_failed() {
            return Err(Failure::Network("中继连接已中断".into()));
        }
        tokio::select! {
            biased;
            fallback = &mut fallback_rx, if fallback_pending => {
                fallback_pending = false;
                if fallback.is_ok() {
                    link.send_control(ControlMessage::SetVideoCodec(Codec::Jpeg))
                        .await.map_err(|error| Failure::Network(error.to_string()))?;
                }
            }
            command = commands.recv() => {
                let Some(command) = command else {
                    return Err(Failure::Stopped);
                };
                match command {
                    ControllerCommand::Stop => {
                        let _ = link.send_control(ControlMessage::Bye).await;
                        let _ = aurora_common::proto::RelayClientMessage::Leave;
                        if let Some(task) = p2p.task.take() {
                            task.abort();
                        }
                        return Err(Failure::Stopped);
                    }
                    ControllerCommand::PointerMove { monitor_id, x, y } => {
                        link.queue_pointer(monitor_id, x, y)
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::MouseButtonAt { monitor_id, x, y, button, action } => {
                        link.send_mouse_button_at(monitor_id, x, y, button, action)
                            .await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::MouseButton { button, action } => {
                        link.send_control(ControlMessage::MouseButton { button, action })
                            .await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::Wheel { horizontal, vertical } => {
                        link.send_flush_pointer_then(ControlMessage::Wheel { horizontal, vertical })
                            .await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::Key(key) => {
                        link.send_flush_pointer_then(ControlMessage::Key(key))
                            .await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::SetQuality(update) => {
                        link.send_control(ControlMessage::SetQuality(update))
                            .await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::RequestKeyframe => {
                        link.send_control(ControlMessage::RequestKeyframe)
                            .await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::RequestCursorShape { hash } => {
                        link.send_control(ControlMessage::RequestCursorShape { hash })
                            .await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::ClipboardText(text) => {
                        if text.len() <= aurora_common::proto::MAX_TEXT_CLIPBOARD {
                            link.send_control(ControlMessage::ClipboardText { text })
                                .await
                                .map_err(|err| Failure::Network(err.to_string()))?;
                        }
                    }
                    ControllerCommand::FileUpload(path) => {
                        if pending_upload.is_some()
                            || active_upload.is_some()
                            || upload_ack.is_some()
                        {
                            let _ = events.try_send(ControllerEvent::FileFailed {
                                transfer_id: next_upload_id,
                                direction: FileDirection::Upload,
                                name: path
                                    .file_name()
                                    .map(|value| value.to_string_lossy().to_string())
                                    .unwrap_or_default(),
                                error: "已有文件上传任务".into(),
                            });
                        } else {
                            match OutgoingFile::open(next_upload_id, &path) {
                                Ok(file) => {
                                    let offer = file.offer().clone();
                                    let message = ControlMessage::FileOffer {
                                        transfer_id: offer.transfer_id,
                                        name: offer.name.clone(),
                                        size: offer.size,
                                        sha256: offer.sha256.unwrap_or(FILE_DIGEST_PENDING),
                                    };
                                    link.send_control(message)
                                        .await
                                        .map_err(|err| Failure::Network(err.to_string()))?;
                                    let _ = events.try_send(ControllerEvent::FileProgress {
                                        transfer_id: offer.transfer_id,
                                        direction: FileDirection::Upload,
                                        name: offer.name.clone(),
                                        transferred: 0,
                                        total: offer.size,
                                    });
                                    pending_upload = Some((file, Instant::now()));
                                    next_upload_id = next_upload_id.wrapping_add(1).max(1);
                                }
                                Err(err) => {
                                    let _ = events.try_send(ControllerEvent::FileFailed {
                                        transfer_id: next_upload_id,
                                        direction: FileDirection::Upload,
                                        name: path
                                            .file_name()
                                            .map(|value| value.to_string_lossy().to_string())
                                            .unwrap_or_default(),
                                        error: err.to_string(),
                                    });
                                }
                            }
                        }
                    }
                    ControllerCommand::FileAccept { transfer_id } => {
                        if incoming_download.is_some() {
                            let _ = events.try_send(ControllerEvent::Notice(
                                NoticeLevel::Warning,
                                "已有文件下载任务".into(),
                            ));
                        } else if let Some(offer) = download_offers.remove(&transfer_id) {
                            if config.download_dir.is_none() {
                                let _ = link
                                    .send_control(ControlMessage::FileCancel { transfer_id })
                                    .await;
                                let _ = events.try_send(ControllerEvent::Notice(
                                    NoticeLevel::Warning,
                                    "未配置下载目录，已拒绝文件".into(),
                                ));
                            } else {
                                let dir = config.download_dir.as_deref().expect("checked above");
                                match IncomingTransfer::begin(
                                transfer_id,
                                &offer.name,
                                offer.size,
                                offer.sha256.unwrap_or(FILE_DIGEST_PENDING),
                                dir,
                            ) {
                                Ok(transfer) => {
                                    link.send_control(ControlMessage::FileAccept { transfer_id })
                                        .await
                                        .map_err(|err| Failure::Network(err.to_string()))?;
                                    incoming_download = Some(transfer);
                                    let _ = events.try_send(ControllerEvent::FileProgress {
                                        transfer_id,
                                        direction: FileDirection::Download,
                                        name: offer.name.clone(),
                                        transferred: 0,
                                        total: offer.size,
                                    });
                                }
                                Err(err) => {
                                    let _ = link
                                        .send_control(ControlMessage::FileCancel { transfer_id })
                                        .await;
                                    let _ = events.try_send(ControllerEvent::FileFailed {
                                        transfer_id,
                                        direction: FileDirection::Download,
                                        name: offer.name.clone(),
                                        error: err.to_string(),
                                    });
                                }
                            }
                            }
                        }
                    }
                    ControllerCommand::FileCancel { transfer_id } => {
                        let mut handled = false;
                        if incoming_download
                            .as_ref()
                            .map(|transfer| transfer.transfer_id() == transfer_id)
                            .unwrap_or(false)
                        {
                            let transfer = incoming_download.take().expect("checked above");
                            let name = transfer.name().to_string();
                            transfer.cancel();
                            let _ = link
                                .send_control(ControlMessage::FileCancel { transfer_id })
                                .await;
                            let _ = events.try_send(ControllerEvent::FileFailed {
                                transfer_id,
                                direction: FileDirection::Download,
                                name,
                                error: "已取消".into(),
                            });
                            handled = true;
                        }
                        if let Some((file, _)) = pending_upload.as_ref() {
                            if file.offer().transfer_id == transfer_id {
                                let name = file.offer().name.clone();
                                pending_upload = None;
                                let _ = link
                                    .send_control(ControlMessage::FileCancel { transfer_id })
                                    .await;
                                let _ = events.try_send(ControllerEvent::FileFailed {
                                    transfer_id,
                                    direction: FileDirection::Upload,
                                    name,
                                    error: "已取消".into(),
                                });
                                handled = true;
                            }
                        }
                        if active_upload
                            .as_ref()
                            .map(|file| file.offer().transfer_id == transfer_id)
                            .unwrap_or(false)
                        {
                            let file = active_upload.take().expect("checked above");
                            let name = file.offer().name.clone();
                            let _ = link
                                .send_control(ControlMessage::FileCancel { transfer_id })
                                .await;
                            let _ = events.try_send(ControllerEvent::FileFailed {
                                transfer_id,
                                direction: FileDirection::Upload,
                                name,
                                error: "已取消".into(),
                            });
                            handled = true;
                        }
                        if let Some((info, _)) = upload_ack.as_ref() {
                            if info.transfer_id == transfer_id {
                                let info = info.clone();
                                upload_ack = None;
                                let _ = events.try_send(ControllerEvent::FileFailed {
                                    transfer_id,
                                    direction: FileDirection::Upload,
                                    name: info.name,
                                    error: "被控端已取消".into(),
                                });
                                handled = true;
                            }
                        }
                        if !handled {
                            let _ = link
                                .send_control(ControlMessage::FileCancel { transfer_id })
                                .await;
                        }
                    }
                    ControllerCommand::Ping => {
                        ping_seq += 1;
                        last_ping = Some((ping_seq, Instant::now()));
                        link.send_control(ControlMessage::Ping { sequence: ping_seq })
                            .await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                }
            }
            payload = link.recv_payload() => {
                let payload = payload.map_err(|err| Failure::Network(err.to_string()))?;
                last_inbound = Instant::now();
                let message = link
                    .open_host(&payload, plain_video.load(Ordering::Relaxed))
                    .map_err(|err| Failure::Network(format!("被控端消息无效: {err}")))?;
                match message {
                    HostMessage::PlainVideoEnabled => {
                        plain_video.store(true, Ordering::Relaxed);
                        let _ = events.try_send(ControllerEvent::PlainVideoEnabled);
                    }
                    message @ (HostMessage::FrameChunk { .. } | HostMessage::FrameRect { .. }) => {
                        if let Some(frame) = accept_frame(&mut gate, &mut assembler, message)? {
                            p2p.relay_frames = p2p.relay_frames.saturating_add(1);
                            match decode_tx.try_send(FrameDecodeJob {
                                    frame,
                                    via_p2p: false,
                                    received_at: Instant::now(),
                                }) {
                                Ok(()) => {}
                                Err(mpsc::error::TrySendError::Full(_)) => resync_due = true,
                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                    return Err(Failure::Network("画面解码任务已结束".into()));
                                }
                            }
                        }
                        if gate.take_missed() {
                            resync_due = true;
                        }
                    }
                    HostMessage::CursorPos {
                        monitor_id,
                        x,
                        y,
                        visible,
                        hash,
                    } => {
                        let cursor = CursorState {
                            monitor_id,
                            x,
                            y,
                            visible,
                            hash,
                        };
                        let meta_changed = cursor_meta_changed(last_cursor_meta, cursor);
                        last_cursor_meta = Some((monitor_id, visible, hash));
                        if cursor_tx.replace(cursor).is_ok()
                            && (meta_changed || !native_cursor_active.load(Ordering::Relaxed))
                        {
                            (frames.repaint)();
                        }
                    }
                    HostMessage::CursorShape {
                        hash,
                        width,
                        height,
                        hotspot_x,
                        hotspot_y,
                        png,
                    } => {
                        if events
                            .try_send(ControllerEvent::CursorShape(CursorShapeInfo {
                                hash,
                                width,
                                height,
                                hotspot_x,
                                hotspot_y,
                                png,
                            }))
                            .is_ok()
                        {
                            (frames.repaint)();
                        }
                    }
                    HostMessage::P2pAccept {
                        generation,
                        host_token,
                    } => {
                        if let (Some(server), Some(client_token)) =
                            (p2p_server, p2p.client_token)
                        {
                            if p2p.task.is_none() {
                                match derive_p2p_session_id(code, &client_token, &host_token) {
                                    Ok(session_id) => {
                                        let (event_tx, event_rx) = mpsc::channel(P2P_EVENT_QUEUE);
                                        let task = spawn_p2p_client(
                                            server,
                                            code.to_string(),
                                            config.password.clone(),
                                            session_id,
                                            generation,
                                            plain_video.clone(),
                                            event_tx,
                                        );
                                        p2p.events = Some(event_rx);
                                        p2p.task = Some(task);
                                        p2p.requested_at = None;
                                        log::info!("P2P client setup started generation={generation}");
                                    }
                                    Err(error) => {
                                        p2p.deactivate(&format!("P2P 会话绑定失败: {error}"));
                                        let _ = events.try_send(ControllerEvent::Notice(
                                            NoticeLevel::Warning,
                                            "P2P 会话绑定失败，继续使用中继".into(),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    HostMessage::P2pReject { reason } => {
                        p2p.requested_at = None;
                        p2p.fallback_reason = Some(reason.clone());
                        let _ = events.try_send(ControllerEvent::Notice(
                            NoticeLevel::Info,
                            format!("P2P 不可用，继续使用中继: {reason}"),
                        ));
                        let _ =
                            events.try_send(ControllerEvent::Transport(p2p.transport_stats()));
                    }
                    HostMessage::P2pStatus {
                        generation,
                        active,
                        reason,
                    } => {
                        if active {
                            p2p.active = true;
                            p2p.generation = generation;
                            p2p.last_activity = Instant::now();
                            p2p.fallback_reason = None;
                        } else {
                            let was_active = p2p.active;
                            p2p.deactivate(&reason);
                            p2p.generation = generation;
                            if was_active {
                                let _ = events.try_send(ControllerEvent::Notice(
                                    NoticeLevel::Warning,
                                    format!("P2P 已回退中继: {reason}"),
                                ));
                            }
                        }
                        let _ =
                            events.try_send(ControllerEvent::Transport(p2p.transport_stats()));
                    }
                    HostMessage::Pong { sequence } => {
                        if let Some((seq, started)) = last_ping {
                            if seq == sequence {
                                let rtt_ms = started.elapsed().as_millis().min(u32::MAX as u128) as u32;
                                let _ =
                                    events.try_send(ControllerEvent::Latency(rtt_ms));
                            }
                        }
                    }
                    HostMessage::Notice { level, text } => {
                        let _ = events.try_send(ControllerEvent::Notice(level, text));
                    }
                    HostMessage::SecureDesktop {
                        active,
                        interactive,
                        reason,
                    } => {
                        if events
                            .try_send(ControllerEvent::SecureDesktop {
                                active,
                                interactive,
                                reason,
                            })
                            .is_ok()
                        {
                            (frames.repaint)();
                        }
                    }
                    HostMessage::ClipboardText { text } => {
                        if config.allow_clipboard && crate::service::clipboard_service::is_syncable(&text) {
                            clipboard.set_text(text.clone());
                        }
                        let _ = events.try_send(ControllerEvent::ClipboardText(text));
                    }
                    HostMessage::ClipboardImage {
                        width,
                        height,
                        total_len,
                        offset,
                        data,
                    } => {
                        if config.allow_clipboard_image {
                            match clipboard_images.push(
                                width,
                                height,
                                total_len,
                                offset,
                                data,
                                now_ms(),
                            ) {
                                Ok(Some(image)) => {
                                    clipboard.set_image(ClipboardImage {
                                        width: image.width,
                                        height: image.height,
                                        png: image.png.clone(),
                                    });
                                    let _ = events.try_send(ControllerEvent::Notice(
                                        NoticeLevel::Info,
                                        format!(
                                            "已读取远端剪贴板图片（{}×{}）",
                                            image.width, image.height
                                        ),
                                    ));
                                }
                                Ok(None) => {}
                                Err(error) => {
                                    log::warn!("clipboard image chunk rejected: {error}");
                                    clipboard_images.clear();
                                }
                            }
                        } else {
                            clipboard_images.clear();
                        }
                    }
                    HostMessage::FileOffer {
                        transfer_id,
                        name,
                        size,
                        sha256,
                    } => {
                        if download_offers.contains_key(&transfer_id) {
                            continue;
                        }
                        download_offers.insert(
                            transfer_id,
                            FileOfferInfo {
                                transfer_id,
                                name: name.clone(),
                                size,
                                sha256: (sha256 != FILE_DIGEST_PENDING).then_some(sha256),
                            },
                        );
                        let _ = events.try_send(ControllerEvent::FileOffer {
                            transfer_id,
                            name: name.clone(),
                            size,
                            sha256: (sha256 != FILE_DIGEST_PENDING).then_some(sha256),
                        });
                        if config.download_dir.is_none() {
                            let _ = link
                                .send_control(ControlMessage::FileCancel { transfer_id })
                                .await;
                            let _ = events.try_send(ControllerEvent::Notice(
                                NoticeLevel::Info,
                                format!("收到文件提议 {name}，但未配置下载目录"),
                            ));
                        }
                    }
                    HostMessage::FileAccept { transfer_id } => {
                        if let Some((file, requested_at)) = pending_upload.take() {
                            if file.offer().transfer_id == transfer_id {
                                log::info!(
                                    "file upload accepted by host: transfer_id={} name={}",
                                    transfer_id,
                                    file.offer().name
                                );
                                active_upload = Some(file);
                            } else {
                                pending_upload = Some((file, requested_at));
                            }
                        }
                    }
                    HostMessage::FileChunk {
                        transfer_id,
                        offset,
                        data,
                    } => {
                        let matches = incoming_download
                            .as_ref()
                            .map(|transfer| transfer.transfer_id() == transfer_id)
                            .unwrap_or(false);
                        if matches {
                            let result = incoming_download
                                .as_mut()
                                .expect("checked above")
                                .write_chunk(offset, &data);
                            match result {
                                Ok(_) => {
                                    let transfer =
                                        incoming_download.as_ref().expect("checked above");
                                    let should_emit = last_file_progress
                                        .map(|at| at.elapsed() >= FILE_PROGRESS_INTERVAL)
                                        .unwrap_or(true);
                                    if should_emit {
                                        last_file_progress = Some(Instant::now());
                                        let _ = events.try_send(ControllerEvent::FileProgress {
                                            transfer_id,
                                            direction: FileDirection::Download,
                                            name: transfer.name().to_string(),
                                            transferred: transfer.received(),
                                            total: transfer.size(),
                                        });
                                    }
                                }
                                Err(err) => {
                                    let name = incoming_download
                                        .as_ref()
                                        .map(|transfer| transfer.name().to_string())
                                        .unwrap_or_else(|| "文件".into());
                                    incoming_download = None;
                                    let _ = link
                                        .send_control(ControlMessage::FileCancel { transfer_id })
                                        .await;
                                    let _ = events.try_send(ControllerEvent::FileFailed {
                                        transfer_id,
                                        direction: FileDirection::Download,
                                        name,
                                        error: err.to_string(),
                                    });
                                }
                            }
                        }
                    }
                    HostMessage::FileComplete { transfer_id } => {
                        let matches_download = incoming_download
                            .as_ref()
                            .map(|transfer| transfer.transfer_id() == transfer_id)
                            .unwrap_or(false);
                        if matches_download {
                            let transfer = incoming_download.take().expect("checked above");
                            let name = transfer.name().to_string();
                            let sha256 = transfer.sha256().unwrap_or(FILE_DIGEST_PENDING);
                            match transfer.finish() {
                                Ok(path) => {
                                    log::info!(
                                        "file download saved: transfer_id={} path={}",
                                        transfer_id,
                                        path.display()
                                    );
                                    let _ = events.try_send(ControllerEvent::FileCompleted {
                                        transfer_id,
                                        direction: FileDirection::Download,
                                        name,
                                        path,
                                        sha256,
                                    });
                                }
                                Err(err) => {
                                    let _ = events.try_send(ControllerEvent::FileFailed {
                                        transfer_id,
                                        direction: FileDirection::Download,
                                        name,
                                        error: err.to_string(),
                                    });
                                }
                            }
                        }
                        if let Some((info, path)) = upload_ack.as_ref() {
                            if info.transfer_id == transfer_id {
                                let info = info.clone();
                                let path = path.clone();
                                upload_ack = None;
                                let _ = events.try_send(ControllerEvent::FileCompleted {
                                    transfer_id,
                                    direction: FileDirection::Upload,
                                    name: info.name,
                                    path,
                                    sha256: info.sha256.unwrap_or(FILE_DIGEST_PENDING),
                                });
                            }
                        }
                    }
                    HostMessage::FileDigest {
                        transfer_id,
                        sha256,
                    } => {
                        let matches = incoming_download
                            .as_ref()
                            .map(|transfer| transfer.transfer_id() == transfer_id)
                            .unwrap_or(false);
                        if matches {
                            let result = incoming_download
                                .as_mut()
                                .expect("checked above")
                                .set_sha256(sha256);
                            if let Err(err) = result {
                                let name = incoming_download
                                    .as_ref()
                                    .map(|transfer| transfer.name().to_string())
                                    .unwrap_or_else(|| "文件".into());
                                incoming_download = None;
                                let _ = link
                                    .send_control(ControlMessage::FileCancel { transfer_id })
                                    .await;
                                let _ = events.try_send(ControllerEvent::FileFailed {
                                    transfer_id,
                                    direction: FileDirection::Download,
                                    name,
                                    error: format!("文件摘要无效: {err}"),
                                });
                            }
                        }
                    }
                    HostMessage::FileCancel { transfer_id } => {
                        let matches = incoming_download
                            .as_ref()
                            .map(|transfer| transfer.transfer_id() == transfer_id)
                            .unwrap_or(false);
                        if matches {
                            let transfer = incoming_download.take().expect("checked above");
                            let name = transfer.name().to_string();
                            transfer.cancel();
                            let _ = events.try_send(ControllerEvent::FileFailed {
                                transfer_id,
                                direction: FileDirection::Download,
                                name,
                                error: "被控端已取消".into(),
                            });
                        }
                        if let Some((file, _)) = pending_upload.as_ref() {
                            if file.offer().transfer_id == transfer_id {
                                let name = file.offer().name.clone();
                                pending_upload = None;
                                let _ = events.try_send(ControllerEvent::FileFailed {
                                    transfer_id,
                                    direction: FileDirection::Upload,
                                    name,
                                    error: "被控端拒绝或取消".into(),
                                });
                            }
                        }
                        if active_upload
                            .as_ref()
                            .map(|file| file.offer().transfer_id == transfer_id)
                            .unwrap_or(false)
                        {
                            let name = active_upload
                                .take()
                                .expect("checked above")
                                .offer()
                                .name
                                .clone();
                            let _ = events.try_send(ControllerEvent::FileFailed {
                                transfer_id,
                                direction: FileDirection::Upload,
                                name,
                                error: "被控端已取消".into(),
                            });
                        }
                        if let Some((info, _)) = upload_ack.as_ref() {
                            if info.transfer_id == transfer_id {
                                let name = info.name.clone();
                                upload_ack = None;
                                let _ = events.try_send(ControllerEvent::FileFailed {
                                    transfer_id,
                                    direction: FileDirection::Upload,
                                    name,
                                    error: "被控端校验失败".into(),
                                });
                            }
                        }
                    }
                    HostMessage::Bye { reason } => {
                        return Err(Failure::Network(format!("被控端结束会话: {reason}")));
                    }
                    _ => {}
                }
            }
            event = recv_p2p_client_event(&mut p2p.events) => {
                match event {
                    Some(P2pClientEvent::Ready {
                        generation,
                        local,
                        remote,
                    }) => {
                        p2p.active = true;
                        p2p.generation = generation;
                        p2p.last_activity = Instant::now();
                        p2p.fallback_reason = None;
                        log::info!(
                            "P2P data path active generation={generation} local={local} remote={remote}"
                        );
                        let _ = events.try_send(ControllerEvent::Notice(
                            NoticeLevel::Info,
                            "P2P 直连已建立，屏幕数据走 UDP".into(),
                        ));
                        let _ =
                            events.try_send(ControllerEvent::Transport(p2p.transport_stats()));
                    }
                    Some(P2pClientEvent::Frame {
                        generation,
                        message,
                    }) => {
                        if p2p.active && generation >= p2p.generation {
                            p2p.last_activity = Instant::now();
                            if let Some(frame) =
                                accept_frame(&mut gate, &mut assembler, message)?
                            {
                                let seq = frame.seq;
                                p2p.p2p_frames = p2p.p2p_frames.saturating_add(1);
                                match decode_tx.try_send(FrameDecodeJob {
                                        frame,
                                        via_p2p: true,
                                        received_at: Instant::now(),
                                    }) {
                                    Ok(()) => {}
                                    Err(mpsc::error::TrySendError::Full(_)) => resync_due = true,
                                    Err(mpsc::error::TrySendError::Closed(_)) => {
                                        return Err(Failure::Network("画面解码任务已结束".into()));
                                    }
                                }
                                // 将逐帧 P2P ACK 节流至最多每 250ms 一次，同时在首帧 P2P 到达时
                                // 立即发送；画面静止时由心跳维持被控端看门狗活性。
                                if last_p2p_ack
                                    .is_none_or(|at| at.elapsed() >= Duration::from_millis(250))
                                {
                                    last_p2p_ack = Some(Instant::now());
                                    let _ = link
                                        .send_control(ControlMessage::P2pAck { generation, seq })
                                        .await;
                                }
                            }
                            if gate.take_missed() {
                                resync_due = true;
                            }
                        }
                    }
                    Some(P2pClientEvent::Cursor(cursor)) => {
                        let meta_changed = cursor_meta_changed(last_cursor_meta, cursor);
                        last_cursor_meta = Some((cursor.monitor_id, cursor.visible, cursor.hash));
                        if cursor_tx.replace(cursor).is_ok()
                            && (meta_changed || !native_cursor_active.load(Ordering::Relaxed))
                        {
                            (frames.repaint)();
                        }
                    }
                    Some(P2pClientEvent::CursorShape(shape)) => {
                        if events
                            .try_send(ControllerEvent::CursorShape(shape))
                            .is_ok()
                        {
                            (frames.repaint)();
                        }
                    }
                    Some(P2pClientEvent::Heartbeat { generation, seq }) => {
                        if p2p.active && generation >= p2p.generation {
                            p2p.last_activity = Instant::now();
                            let _ = link
                                .send_control(ControlMessage::P2pAck { generation, seq })
                                .await;
                        }
                    }
                    Some(P2pClientEvent::Stats(stats)) => {
                        p2p.stats = stats;
                        let _ =
                            events.try_send(ControllerEvent::Transport(p2p.transport_stats()));
                    }
                    Some(P2pClientEvent::Failed(reason)) => {
                        let was_active = p2p.active;
                        p2p.deactivate(&reason);
                        if was_active {
                            let _ = events.try_send(ControllerEvent::Notice(
                                NoticeLevel::Warning,
                                format!("P2P 数据通道失败，已回退中继: {reason}"),
                            ));
                        }
                        let _ =
                            events.try_send(ControllerEvent::Transport(p2p.transport_stats()));
                    }
                    None => {
                        p2p.events = None;
                        if p2p.active {
                            p2p.deactivate("P2P 事件通道关闭");
                            let _ = events.try_send(ControllerEvent::Transport(
                                p2p.transport_stats(),
                            ));
                        }
                    }
                }
            }
            Some((active, alternative)) = probe_rx.recv() => {
                route.rtt_ms = active;
                route.alternative_rtt_ms = alternative;
                emit_route(events, &route);
                let transfers_idle = pending_upload.is_none()
                    && active_upload.is_none()
                    && upload_ack.is_none()
                    && incoming_download.is_none();
                let Some((active, alternative)) = route_improvement(active, alternative)
                    .filter(|_| !p2p.active && transfers_idle)
                else {
                    switch_votes = 0;
                    continue;
                };
                switch_votes = switch_votes.saturating_add(1);
                if switch_votes >= ROUTE_SWITCH_VOTES && config.auto_reconnect
                    && relay_preferences().switches_allowed(&relay_key)
                {
                    let _ = events.try_send(ControllerEvent::Notice(
                        NoticeLevel::Info,
                        format!(
                            "检测到 {} 线路更流畅（{}ms vs {}ms），正在切换",
                            alt_family.as_str(),
                            alternative,
                            active,
                        ),
                    ));
                    return Err(Failure::RouteSwitch {
                        family: alt_family,
                        reason: format!("切换至更流畅的 {} 线路", alt_family.as_str()),
                    });
                }
            }
            _ = heartbeat.tick() => {
                if heartbeat_expired(last_inbound, Instant::now(), HEARTBEAT_TIMEOUT) {
                    return Err(Failure::on_relay_loss(
                        can_switch_family.then_some(alt_family),
                        "心跳超时：30 秒未收到被控端消息".into(),
                    ));
                }
                ping_seq += 1;
                last_ping = Some((ping_seq, Instant::now()));
                link.send_control(ControlMessage::Ping { sequence: ping_seq })
                    .await
                    .map_err(|err| Failure::Network(err.to_string()))?;
            }
            _ = sweep.tick() => {
                if frame_output_lagged.swap(false, Ordering::Relaxed) {
                    resync_due = true;
                }
                let swept = assembler.sweep(now_ms(), FRAME_REASSEMBLY_TIMEOUT_MS);
                if swept > 0 {
                    // 不完整帧已超时；这些像素永远不会进入保留画布。
                    resync_due = true;
                }
                if resync_due
                    && last_resync_request
                        .map(|at| at.elapsed() >= Duration::from_millis(500))
                        .unwrap_or(true)
                {
                    resync_due = false;
                    last_resync_request = Some(Instant::now());
                    link.send_control(ControlMessage::RequestKeyframe)
                        .await
                        .map_err(|err| Failure::Network(err.to_string()))?;
                }
                if let Some((file, requested_at)) = pending_upload.as_ref() {
                    if requested_at.elapsed() > FILE_UPLOAD_ACCEPT_TIMEOUT {
                        let transfer_id = file.offer().transfer_id;
                        let name = file.offer().name.clone();
                        pending_upload = None;
                        let _ = link
                            .send_control(ControlMessage::FileCancel { transfer_id })
                            .await;
                        let _ = events.try_send(ControllerEvent::FileFailed {
                            transfer_id,
                            direction: FileDirection::Upload,
                            name,
                            error: "等待被控端接受文件超时".into(),
                        });
                    }
                }
            }
            _ = p2p_watchdog.tick() => {
                if let Some(requested_at) = p2p.requested_at {
                    if requested_at.elapsed() > Duration::from_secs(6) {
                        p2p.requested_at = None;
                        p2p.fallback_reason = Some("P2P 协商超时".into());
                        let _ = events.try_send(ControllerEvent::Notice(
                            NoticeLevel::Info,
                            "P2P 协商超时，继续使用中继".into(),
                        ));
                        let _ = events.try_send(ControllerEvent::Transport(
                            p2p.transport_stats(),
                        ));
                    }
                }
                if p2p.active && p2p_data_expired(p2p.last_activity, Instant::now()) {
                    p2p.deactivate("P2P 数据通道 5 秒无数据");
                    let _ = events.try_send(ControllerEvent::Notice(
                        NoticeLevel::Warning,
                        "P2P 数据通道 5 秒无数据，已回退中继".into(),
                    ));
                    let _ = events.try_send(ControllerEvent::Transport(
                        p2p.transport_stats(),
                    ));
                }
            }
            _ = transport_tick.tick() => {
                let _ = events.try_send(ControllerEvent::Transport(p2p.transport_stats()));
            }
            _ = file_tick.tick(), if active_upload.is_some() && commands.is_empty() => {
                let mut file = active_upload.take().expect("guard checked");
                let offer = file.offer().clone();
                let mut finished = false;
                let mut failed: Option<String> = None;
                for _ in 0..TRANSFER_CHUNKS_PER_TICK {
                    match file.next_chunk() {
                        Ok(Some((offset, data))) => {
                            let transferred = offset.saturating_add(data.len() as u64);
                            if let Err(err) = link
                                .send_control(ControlMessage::FileChunk {
                                    transfer_id: offer.transfer_id,
                                    offset,
                                    data,
                                })
                                .await
                            {
                                failed = Some(err.to_string());
                                break;
                            }
                            let should_emit = last_file_progress
                                .map(|at| at.elapsed() >= FILE_PROGRESS_INTERVAL)
                                .unwrap_or(true);
                            if should_emit {
                                last_file_progress = Some(Instant::now());
                                let _ = events.try_send(ControllerEvent::FileProgress {
                                    transfer_id: offer.transfer_id,
                                    direction: FileDirection::Upload,
                                    name: offer.name.clone(),
                                    transferred,
                                    total: offer.size,
                                });
                            }
                        }
                        Ok(None) => {
                            let Some(digest) = file.digest() else {
                                failed = Some("文件摘要未能生成".into());
                                break;
                            };
                            if let Err(err) = link
                                .send_control(ControlMessage::FileDigest {
                                    transfer_id: offer.transfer_id,
                                    sha256: digest,
                                })
                                .await
                            {
                                failed = Some(err.to_string());
                                break;
                            }
                            match link
                                .send_control(ControlMessage::FileComplete {
                                    transfer_id: offer.transfer_id,
                                })
                                .await
                            {
                                Ok(()) => {
                                    let mut completed_offer = offer.clone();
                                    completed_offer.sha256 = Some(digest);
                                    upload_ack =
                                        Some((completed_offer, file.path().to_path_buf()));
                                    finished = true;
                                }
                                Err(err) => failed = Some(err.to_string()),
                            }
                            break;
                        }
                        Err(err) => {
                            failed = Some(err.to_string());
                            break;
                        }
                    }
                }
                if let Some(error) = failed {
                    let _ = link
                        .send_control(ControlMessage::FileCancel {
                            transfer_id: offer.transfer_id,
                        })
                        .await;
                    let _ = events.try_send(ControllerEvent::FileFailed {
                        transfer_id: offer.transfer_id,
                        direction: FileDirection::Upload,
                        name: offer.name,
                        error,
                    });
                } else if !finished {
                    active_upload = Some(file);
                }
            }
            clipboard_event = clipboard.recv(), if clipboard.is_enabled() => {
                match clipboard_event {
                    Some(ClipboardEvent::Text(text)) => {
                        if config.allow_clipboard {
                            link.send_control(ControlMessage::ClipboardText { text })
                                .await
                                .map_err(|err| Failure::Network(err.to_string()))?;
                        }
                    }
                    Some(ClipboardEvent::Image(image)) => {
                        if config.allow_clipboard_image {
                            match image_chunks(&image.png) {
                                Ok(chunks) => {
                                    let total_len = image.png.len() as u32;
                                    for (offset, data) in chunks {
                                        link.send_control(ControlMessage::ClipboardImage {
                                            width: image.width,
                                            height: image.height,
                                            total_len,
                                            offset,
                                            data,
                                        })
                                        .await
                                        .map_err(|err| Failure::Network(err.to_string()))?;
                                    }
                                    log::info!(
                                        "clipboard image sent: {}x{}",
                                        image.width,
                                        image.height
                                    );
                                }
                                Err(error) => {
                                    log::warn!("clipboard image skipped: {error}");
                                }
                            }
                        }
                    }
                    None => clipboard.shutdown(),
                }
            }
        }
    }
}

async fn recv_p2p_client_event(
    events: &mut Option<mpsc::Receiver<P2pClientEvent>>,
) -> Option<P2pClientEvent> {
    match events {
        Some(events) => events.recv().await,
        None => std::future::pending().await,
    }
}

fn accept_frame(
    gate: &mut FrameGate,
    assembler: &mut FrameAssembler,
    message: HostMessage,
) -> Result<Option<AssembledFrame>, Failure> {
    match &message {
        HostMessage::FrameChunk {
            generation,
            seq,
            offset,
            total_len,
            data,
            ..
        }
        | HostMessage::FrameRect {
            generation,
            seq,
            offset,
            total_len,
            data,
            ..
        } => {
            if !gate.accepts(*generation, *seq, *offset, *total_len, data.len()) {
                return Ok(None);
            }
        }
        _ => {}
    }
    assembler
        .push(message, now_ms())
        .map_err(|err| Failure::Network(format!("画面分片无效: {err}")))
}

fn p2p_data_expired(last_activity: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last_activity) > P2P_DATA_TIMEOUT
}

fn send_control<'a>(
    session: &'a mut SecureSession,
    wire: &'a mut RelayWire,
    message: &'a ControlMessage,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
    Box::pin(async move {
        let plain = encode_control(message)?;
        let sealed = session.seal(&plain)?;
        wire.send_payload(sealed).await
    })
}

/// 单帧解码任务的执行结果。
enum DecodeOutcome {
    Frame(RemoteFrame),
    /// 载荷无法解码。
    Skipped,
    /// 阻塞线程池任务本身失败；解码器无法继续工作。
    TaskFailed,
}

async fn decode_job(
    job: FrameDecodeJob,
    session_id: u64,
    events: &mpsc::Sender<ControllerEvent>,
    output_lagged: &AtomicBool,
    decoder: &Arc<std::sync::Mutex<NativeDecoder>>,
) -> DecodeOutcome {
    let decoder = decoder.clone();
    match tokio::task::spawn_blocking(move || {
        decoder
            .lock()
            .expect("video decoder mutex")
            .decode(job, session_id)
    })
    .await
    {
        Ok(Ok(frame)) => DecodeOutcome::Frame(frame),
        Ok(Err(error)) if error == "等待 H.264 关键帧" => {
            // 仅断帧等待下一个 IDR 时静默触发重同步，不弹警告干扰用户。
            output_lagged.store(true, Ordering::Relaxed);
            DecodeOutcome::Skipped
        }
        Ok(Err(error)) => {
            let _ = events.try_send(ControllerEvent::FrameDecodeFailed(format!(
                "画面解码失败，正在重建关键帧: {error}"
            )));
            DecodeOutcome::Skipped
        }
        Err(_) => DecodeOutcome::TaskFailed,
    }
}

/// 将解码后的帧发布给 UI 并请求重绘。
///
/// 当 UI 队列已满时丢弃此帧，而非永久阻塞解码器。
/// 调用方的重同步标志随后会请求关键帧以重建画布。
/// 仅当帧输出通道已关闭时返回 `false`。
fn show_frame(frames: &FrameOutput, frame: RemoteFrame, lagged: &AtomicBool) -> bool {
    match frames.tx.try_send(frame) {
        Ok(()) => (frames.repaint)(),
        Err(mpsc::error::TrySendError::Full(_)) => {
            lagged.store(true, Ordering::Relaxed);
        }
        Err(mpsc::error::TrySendError::Closed(_)) => return false,
    }
    true
}

/// 按到达顺序解码并向 UI 发布每一帧。
/// 解码期间若多帧堆积，则直接跳至最新可独立解码的关键帧（JPEG 整帧或
/// H.264 IDR），并按精确顺序保留后续增量帧/P 帧，防止延迟累积。
async fn run_frame_decoder(
    mut jobs: mpsc::Receiver<FrameDecodeJob>,
    events: mpsc::Sender<ControllerEvent>,
    frames: FrameOutput,
    output_lagged: Arc<AtomicBool>,
    session_id: u64,
    decoder: NativeDecoder,
) {
    let decoder = Arc::new(std::sync::Mutex::new(decoder));
    let mut pending = std::collections::VecDeque::new();
    loop {
        if pending.is_empty() {
            let Some(job) = jobs.recv().await else {
                return;
            };
            pending.push_back(job);
        }
        while let Ok(job) = jobs.try_recv() {
            pending.push_back(job);
        }
        if pending.len() > 1 {
            if let Some(latest_kf) = pending.iter().rposition(|job| {
                (job.frame.codec == Codec::Jpeg && job.frame.is_full_frame())
                    || (job.frame.codec == Codec::H264 && job.frame.keyframe)
            }) {
                pending.drain(..latest_kf);
            }
        }
        let Some(job) = pending.pop_front() else {
            continue;
        };
        match decode_job(job, session_id, &events, &output_lagged, &decoder).await {
            DecodeOutcome::Frame(frame) => {
                if !show_frame(&frames, frame, &output_lagged) {
                    return;
                }
            }
            DecodeOutcome::Skipped => {}
            DecodeOutcome::TaskFailed => return,
        }
    }
}

struct NativeDecoder {
    ffmpeg: Option<std::path::PathBuf>,
    h264: Option<crate::infrastructure::video::Decoder>,
    last_h264_seq: Option<u64>,
    fallback: Option<tokio::sync::oneshot::Sender<()>>,
    h264_retry_at: Option<Instant>,
    prefer_nv12: bool,
}

impl NativeDecoder {
    fn decode(&mut self, job: FrameDecodeJob, session_id: u64) -> Result<RemoteFrame, String> {
        let FrameDecodeJob {
            mut frame,
            via_p2p,
            received_at,
        } = job;
        if frame.width == 0 || frame.height == 0 || frame.data.len() > aurora_common::proto::MAX_FRAME_BYTES
        {
            return Err("被控端画面尺寸无效".into());
        }
        let jpeg_bytes = frame.data.len();
        let (rgba, nv12, width, height) = match frame.codec {
            Codec::Jpeg => {
                self.h264.take();
                self.last_h264_seq = None;
                let (rgba, width, height) = decode_jpeg_rgba(&frame.data)?;
                (rgba, None, width, height)
            }
            Codec::H264 => {
                // 解码后端故障后按 10 秒节流重试：被控端编码器自愈回到
                // H.264 时仍能恢复画面，而不是永远卡在 JPEG。
                if let Some(at) = self.h264_retry_at {
                    if Instant::now() < at {
                        return Err("H.264 解码重试冷却中".into());
                    }
                }
                let (width, height) = (frame.width, frame.height);
                let decoder_ready = self
                    .h264
                    .as_ref()
                    .is_some_and(|decoder| (decoder.width, decoder.height) == (width, height));
                let seq_gap = self
                    .last_h264_seq
                    .is_some_and(|prev| frame.seq != prev.saturating_add(1));
                if !frame.keyframe && (!decoder_ready || seq_gap) {
                    // 分辨率未变仅发生断帧时保留已预热的 H.264 解码进程，等待下一个 IDR
                    // 即可毫秒级恢复（编码端带 dump_extra=freq=keyframe），避免杀进程重启卡顿。
                    if !decoder_ready {
                        self.h264.take();
                    }
                    self.last_h264_seq = None;
                    return Err("等待 H.264 关键帧".into());
                }
                let packet = Arc::new(std::mem::take(&mut frame.data));
                match self.decode_h264(width, height, packet) {
                    Ok(decoded) => {
                        self.h264_retry_at = None;
                        self.last_h264_seq = Some(frame.seq);
                        if self.prefer_nv12 {
                            (Vec::new(), Some(Arc::new(decoded)), width, height)
                        } else {
                            (decoded, None, width, height)
                        }
                    }
                    Err(error) => {
                        self.h264.take();
                        self.last_h264_seq = None;
                        self.h264_retry_at = Some(Instant::now() + Duration::from_secs(10));
                        if let Some(fallback) = self.fallback.take() {
                            let _ = fallback.send(());
                        }
                        return Err(format!("H.264 硬件解码不可用: {error}"));
                    }
                }
            }
        };
        let (frame_width, frame_height, x, y) = match frame.rect {
            None => (width, height, 0, 0),
            Some(rect) => {
                if width != rect.width || height != rect.height {
                    return Err("局部画面尺寸与声明矩形不一致".into());
                }
                (rect.frame_width, rect.frame_height, rect.x, rect.y)
            }
        };
        Ok(RemoteFrame {
            session_id,
            seq: frame.seq,
            timestamp_ms: frame.timestamp_ms,
            monitor_id: frame.monitor_id,
            frame_width,
            frame_height,
            x,
            y,
            width,
            height,
            rgba,
            nv12,
            codec: frame.codec,
            jpeg: frame.data,
            received_at,
            jpeg_bytes,
            via_p2p,
        })
    }

    fn decode_h264(
        &mut self,
        width: u32,
        height: u32,
        packet: Arc<Vec<u8>>,
    ) -> anyhow::Result<Vec<u8>> {
        if let Some(decoder) = self
            .h264
            .as_mut()
            .filter(|decoder| (decoder.width, decoder.height) == (width, height))
        {
            return decoder.decode(packet);
        }
        self.h264.take();
        let path = self
            .ffmpeg
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("FFmpeg unavailable"))?;
        let (decoder, pixels) = if self.prefer_nv12 {
            crate::infrastructure::video::Decoder::open_nv12(path, width, height, packet)?
        } else {
            crate::infrastructure::video::Decoder::open(path, width, height, packet)?
        };
        self.h264 = Some(decoder);
        Ok(pixels)
    }
}

/// 将 JPEG 载荷直接解码为 RGBA8。`zune-jpeg` 直接写出 RGBA，省去独立的 RGB
/// 转换步骤，相比通用 `image` 解码器将解码延迟降低数倍，这对移动端和
/// 低端控制端的轮询帧路径尤为关键。
fn decode_jpeg_rgba(data: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    if data.len() < 4 {
        return Err("JPEG 画面无效".into());
    }
    use zune_jpeg::zune_core::{colorspace::ColorSpace, options::DecoderOptions};
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(data, options);
    let rgba = decoder
        .decode()
        .map_err(|_| "JPEG 画面解码失败".to_string())?;
    let (width, height) = decoder
        .dimensions()
        .ok_or_else(|| "JPEG 画面尺寸无效".to_string())?;
    let rgba = match rgba.len() {
        len if len == width * height * 4 => rgba,
        // 对于灰度 JPEG，`zune-jpeg` 仅保留单通道输出。
        len if len == width * height => rgba.into_iter().flat_map(|v| [v, v, v, 255]).collect(),
        _ => return Err("JPEG 画面颜色格式无效".into()),
    };
    Ok((rgba, width as u32, height as u32))
}

fn emit_status(events: &mpsc::Sender<ControllerEvent>, status: ControllerStatus) {
    if events.try_send(ControllerEvent::Status(status)).is_err() {
        log::debug!("controller event queue full; status dropped");
    }
}

#[async_trait::async_trait]
impl MessageWire for RelayWire {
    async fn send(&mut self, data: Vec<u8>) -> Result<(), ProtoError> {
        self.send_payload(data)
            .await
            .map_err(|err| ProtoError::Protocol(err.to_string()))
    }

    async fn recv(&mut self) -> Result<Vec<u8>, ProtoError> {
        self.recv_payload()
            .await
            .map_err(|err| ProtoError::Protocol(err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_frame(seq: u64) -> RemoteFrame {
        RemoteFrame {
            session_id: 1,
            seq,
            timestamp_ms: seq,
            monitor_id: 7,
            frame_width: 1280,
            frame_height: 720,
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            rgba: vec![0; 64],
            nv12: None,
            jpeg: Vec::new(),
            received_at: Instant::now(),
            codec: Codec::Jpeg,
            jpeg_bytes: 0,
            via_p2p: false,
        }
    }

    #[test]
    fn zune_decode_is_faithful_to_the_image_decoder() {
        let source = image::RgbaImage::from_fn(64, 48, |x, y| {
            image::Rgba([(x * 4) as u8, (y * 5) as u8, ((x + y) * 2) as u8, 255])
        });
        let mut jpeg = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 82);
        encoder.encode_image(&source).unwrap();
        let (rgba, width, height) = decode_jpeg_rgba(&jpeg).unwrap();
        assert_eq!((width, height), (64, 48));
        let reference = image::load_from_memory(&jpeg).unwrap().into_rgba8();
        let mut max_diff = 0_u8;
        for (actual, expected) in rgba.iter().zip(reference.as_raw()) {
            max_diff = max_diff.max(actual.abs_diff(*expected));
        }
        assert!(max_diff <= 3, "最大通道差异 {max_diff} 超出容忍值");
        assert!(decode_jpeg_rgba(b"not jpeg").is_err());
        assert!(decode_jpeg_rgba(&[0xFF]).is_err());
    }

    #[test]
    fn remote_frame_classifies_full_payloads_and_partial_patches() {
        let frame = test_frame(3);
        assert!(frame.is_full());
        let patch = RemoteFrame {
            x: 320,
            y: 240,
            width: 64,
            height: 64,
            ..frame
        };
        assert!(!patch.is_full());
    }

    #[test]
    fn status_is_terminal_only_for_fatal_states() {
        assert!(!ControllerStatus::Connecting.is_terminal());
        assert!(ControllerStatus::AuthFailed("x".into()).is_terminal());
        assert!(ControllerStatus::Connected {
            session_id: 1,
            host: "pc".into(),
            os: "windows".into(),
            monitors: Vec::new()
        }
        .is_live());
    }

    #[test]
    fn reconnected_session_accepts_frame_sequence_restart() {
        assert!(!accepts_frame(1200, 1));
        assert!(accepts_frame(0, 1));
    }

    #[test]
    fn partial_patches_require_an_exact_sequence_after_the_first_frame() {
        assert!(partial_frame_is_contiguous(0, 7));
        assert!(partial_frame_is_contiguous(7, 8));
        assert!(!partial_frame_is_contiguous(7, 9));
        assert!(!partial_frame_is_contiguous(7, 7));
        assert!(!partial_frame_is_contiguous(u64::MAX, 0));
    }

    #[tokio::test]
    async fn controller_events_preserve_every_queued_frame_in_order() {
        let (control_tx, control_rx) = mpsc::channel(1);
        drop(control_tx);
        let (cursor_tx, cursor_rx) = crate::infrastructure::network::latest::channel();
        drop(cursor_tx);
        let (frame_tx, frame_rx) = mpsc::channel(FRAME_EVENT_QUEUE);
        let mut events = ControllerEvents {
            control: control_rx,
            cursor: cursor_rx,
            frames: frame_rx,
        };

        for seq in 1..=FRAME_EVENT_QUEUE as u64 {
            frame_tx.send(test_frame(seq)).await.unwrap();
        }
        drop(frame_tx);
        for seq in 1..=FRAME_EVENT_QUEUE as u64 {
            let Some(ControllerEvent::Frame(frame)) = events.recv().await else {
                panic!("frame event queue closed early");
            };
            assert_eq!(frame.seq, seq);
        }
        assert!(events.recv().await.is_none());
    }

    #[test]
    fn cursor_updates_coalesce_without_filling_control_event_queue() {
        let (control_tx, control_rx) = mpsc::channel(4);
        let (cursor_tx, cursor_rx) = crate::infrastructure::network::latest::channel();
        let (_frame_tx, frame_rx) = mpsc::channel(FRAME_EVENT_QUEUE);
        let mut events = ControllerEvents {
            control: control_rx,
            cursor: cursor_rx,
            frames: frame_rx,
        };

        for i in 0..500_i32 {
            assert!(cursor_tx
                .replace(CursorState {
                    monitor_id: 1,
                    x: i,
                    y: i * 2,
                    visible: true,
                    hash: 42,
                })
                .is_ok());
        }
        control_tx
            .try_send(ControllerEvent::CursorShape(CursorShapeInfo {
                hash: 42,
                width: 16,
                height: 16,
                hotspot_x: 0,
                hotspot_y: 0,
                png: vec![1, 2, 3],
            }))
            .expect("control queue must remain unaffected by cursor bursts");

        assert!(matches!(
            events.try_recv(),
            Ok(ControllerEvent::CursorShape(shape)) if shape.hash == 42
        ));
        assert!(matches!(
            events.try_recv(),
            Ok(ControllerEvent::Cursor(cursor)) if cursor.x == 499 && cursor.y == 998
        ));
        assert!(matches!(
            events.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
    }

    #[test]
    fn route_switch_requires_a_clear_win_between_two_relay_measurements() {
        assert_eq!(route_improvement(Some(140), Some(55)), Some((140, 55)));
        assert_eq!(route_improvement(Some(140), Some(103)), None);
        assert_eq!(route_improvement(Some(30), Some(6)), None);
        assert_eq!(route_improvement(Some(55), Some(140)), None);
        assert_eq!(route_improvement(None, Some(10)), None);
        assert_eq!(route_improvement(Some(140), None), None);
    }

    #[test]
    fn heartbeat_times_out_only_after_grace_period() {
        let now = Instant::now();
        let last = now.checked_sub(Duration::from_secs(20)).unwrap();
        assert!(!heartbeat_expired(last, now, Duration::from_secs(30)));
        let stale = now.checked_sub(Duration::from_secs(31)).unwrap();
        assert!(heartbeat_expired(stale, now, Duration::from_secs(30)));
    }

    #[test]
    fn welcome_requires_matching_protocol_and_session_code() {
        assert!(validate_welcome(
            PROTOCOL_VERSION,
            env!("CARGO_PKG_VERSION"),
            "ABC-DEF-GHJ",
            "ABC-DEF-GHJ"
        )
        .is_ok());
        assert!(
            validate_welcome(PROTOCOL_VERSION + 1, "0.2.0", "ABC-DEF-GHJ", "ABC-DEF-GHJ").is_err()
        );
        assert!(validate_welcome(
            PROTOCOL_VERSION,
            env!("CARGO_PKG_VERSION"),
            "ABC-DEF-GHK",
            "ABC-DEF-GHJ"
        )
        .is_err());
    }

    #[test]
    fn p2p_failure_keeps_relay_frames_flowing() {
        let mut p2p = ClientP2p::default();
        p2p.active = true;
        p2p.generation = 4;
        p2p.deactivate("P2P 握手失败");
        assert!(!p2p.active);
        assert_eq!(p2p.generation, 5);
        assert_eq!(p2p.fallback_reason.as_deref(), Some("P2P 握手失败"));

        // 中继帧使用新世代号，仍必须通过门控校验。
        let mut gate = FrameGate::new();
        assert!(gate.accepts(p2p.generation, 21, 0, 8, 4));
        assert!(gate.accepts(p2p.generation, 21, 4, 8, 4));
    }

    #[test]
    fn p2p_timeout_falls_back_to_relay_after_five_seconds() {
        let now = Instant::now();
        let fresh = now.checked_sub(Duration::from_secs(4)).unwrap();
        let stale = now.checked_sub(Duration::from_secs(6)).unwrap();
        assert!(!p2p_data_expired(fresh, now));
        assert!(p2p_data_expired(stale, now));

        let mut p2p = ClientP2p::default();
        p2p.active = true;
        p2p.generation = 7;
        p2p.last_activity = stale;
        if p2p_data_expired(p2p.last_activity, now) {
            p2p.deactivate("P2P 数据通道 5 秒无数据");
        }
        assert!(!p2p.active);
        assert_eq!(p2p.generation, 8);
        assert_eq!(
            p2p.fallback_reason.as_deref(),
            Some("P2P 数据通道 5 秒无数据")
        );
    }

    #[test]
    fn relay_and_p2p_duplicates_are_dropped_by_generation_gate() {
        let mut gate = FrameGate::new();
        // 第 2 世代的 P2P 帧应且仅应被接受一次。
        assert!(gate.accepts(2, 30, 0, 8, 4));
        assert!(gate.accepts(2, 30, 4, 8, 4));
        assert!(!gate.accepts(2, 30, 0, 8, 4));
        // 来自上一世代的延迟中继副本已过期。
        assert!(!gate.accepts(0, 30, 0, 8, 4));
        // 帧重组完成后到达的重复 P2P 分片同样应被拒绝。
        assert!(!gate.accepts(2, 30, 4, 8, 4));
    }

    #[test]
    fn controller_config_debug_redacts_password() {
        let config = ControllerConfig {
            password: "correct horse battery".into(),
            ..ControllerConfig::default()
        };
        let output = format!("{config:?}");
        assert!(!output.contains("correct horse battery"));
        assert!(output.contains("<redacted>"));
    }

    #[test]
    fn h264_p_frame_without_keyframe_waits_without_fallback_or_cooldown() {
        let (fallback_tx, mut fallback_rx) = tokio::sync::oneshot::channel();
        let mut decoder = NativeDecoder {
            ffmpeg: None,
            h264: None,
            last_h264_seq: None,
            fallback: Some(fallback_tx),
            h264_retry_at: None,
            prefer_nv12: false,
        };
        let p_frame = FrameDecodeJob {
            frame: AssembledFrame {
                seq: 5,
                monitor_id: 1,
                codec: Codec::H264,
                width: 1280,
                height: 720,
                timestamp_ms: 100,
                keyframe: false,
                data: vec![0, 0, 0, 1, 0x41, 0x9a],
                rect: None,
            },
            via_p2p: false,
            received_at: Instant::now(),
        };
        let err = decoder.decode(p_frame, 1).unwrap_err();
        assert_eq!(err, "等待 H.264 关键帧");
        assert!(decoder.fallback.is_some());
        assert!(decoder.h264_retry_at.is_none());
        assert!(fallback_rx.try_recv().is_err());

        // 模拟已有 H.264 历史序列号但发生断帧后的 P 帧，同样不能触发回退或冷却。
        decoder.last_h264_seq = Some(10);
        let gapped_p = FrameDecodeJob {
            frame: AssembledFrame {
                seq: 12,
                monitor_id: 1,
                codec: Codec::H264,
                width: 1280,
                height: 720,
                timestamp_ms: 120,
                keyframe: false,
                data: vec![0, 0, 0, 1, 0x41, 0x9a],
                rect: None,
            },
            via_p2p: false,
            received_at: Instant::now(),
        };
        assert_eq!(
            decoder.decode(gapped_p, 1).unwrap_err(),
            "等待 H.264 关键帧"
        );
        assert!(decoder.last_h264_seq.is_none());
        assert!(decoder.fallback.is_some());
        assert!(decoder.h264_retry_at.is_none());
    }

    #[test]
    fn cursor_meta_change_ignores_pure_position_updates() {
        let base = CursorState {
            monitor_id: 1,
            x: 100,
            y: 200,
            visible: true,
            hash: 99,
        };
        assert!(cursor_meta_changed(None, base));
        let prev = Some((base.monitor_id, base.visible, base.hash));
        let moved = CursorState {
            x: 500,
            y: 600,
            ..base
        };
        assert!(!cursor_meta_changed(prev, moved));
        assert!(cursor_meta_changed(
            prev,
            CursorState {
                hash: 100,
                ..moved
            }
        ));
        assert!(cursor_meta_changed(
            prev,
            CursorState {
                visible: false,
                ..moved
            }
        ));
        assert!(cursor_meta_changed(
            prev,
            CursorState {
                monitor_id: 2,
                ..moved
            }
        ));
    }
}
