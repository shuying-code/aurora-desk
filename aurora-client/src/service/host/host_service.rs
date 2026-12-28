//! 被控端核心会话编排服务（对应 Java 工程中的 `com.aurora.client.service.host` 包）。



pub use crate::config::host_config::{derive_p2p_endpoint, HostConfig, HostStatus};

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};


use anyhow::{anyhow, bail, Context, Result};
use crate::service::clipboard_service::{ClipboardBridge, ClipboardEvent, ClipboardImage};
use crate::service::file_service::{
    list_shared_files, IncomingTransfer, OutgoingFile, ReceivePolicy, TRANSFER_CHUNKS_PER_TICK,
    TRANSFER_TICK_INTERVAL,
};
use crate::infrastructure::network::{connect_evaluated, latest, relay_preferences, RelayChoice, RelayEndpoint};
use aurora_common::p2p::{accept_host, P2pDataStats, P2P_ACK_TIMEOUT, P2P_KEEPALIVE_INTERVAL};
use aurora_common::proto::{
    decode_control, derive_p2p_session_id, encode_host, image_chunks, redact_code,
    ClipboardImageAssembler, Codec, ControlMessage, FrameRectInfo, HostMessage, MessageWire,
    ProtoError, QualityUpdate, RelayClientMessage, RelayError, RelayServerMessage, SecureSession,
    FILE_DIGEST_PENDING, MAX_FRAME_CHUNK, MAX_PLAIN_FRAME_CHUNK, MAX_ROOM_CLIENTS,
    MAX_TEXT_CLIPBOARD, PROTOCOL_VERSION, ROOM_LIFETIME_SECS,
};
use bytes::Bytes;
use crate::infrastructure::system::capture::{
    delivery_size, downscale_region, encode_raw_jpeg, host_info, map_rect_to_delivery,
    map_to_screen, CaptureCache, CaptureTarget, CapturedImage, CapturedPixels, SharedCapture,
};
use crate::infrastructure::system::dirty_rect::{changed_region, rect_is_worth_encoding};
use futures_util::{SinkExt, StreamExt};
use crate::infrastructure::system::input_injector::InputInjector;
use crate::service::host::lockout_service::Lockout;
use parking_lot::Mutex;
use rand::Rng;
use crate::service::host::record_service::Recorder;
use crate::infrastructure::system::secure::{ScreenRect, SecureBridge, SecureEvent};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore, TryAcquireError};
use tokio_tungstenite::{tungstenite::Message, MaybeTlsStream, WebSocketStream};
use tracing::{debug, info, warn};
use zeroize::Zeroizing;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
pub const RECONNECT_BASE: Duration = Duration::from_secs(1);
pub const RECONNECT_MAX: Duration = Duration::from_secs(30);
const CONTROL_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(8);
const CONTROL_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(30);
const RELAY_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);
const RELAY_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(35);
const P2P_SETUP_TIMEOUT: Duration = Duration::from_secs(12);
const P2P_STATS_INTERVAL: Duration = Duration::from_secs(2);
const HOST_CONTROL_QUEUE: usize = 32;
/// 在更早的帧仍在写入期间允许预先编码的帧数。
/// 使用有界 FIFO（而非旧版的单个“最新”槽位）可保持 JPEG 局部帧顺序完整，
/// 避免控制端的差分基线跳过更新。
const VIDEO_QUEUE_DEPTH: usize = 2;
/// Winlogon 辅助进程每两秒会重发一次未变化的帧。若被控端超过此时长未收到安全桌面帧，
/// 说明采集线程已退出或辅助进程卡死；此时拆除输入桥接，避免留下一个黑屏但看似可交互的锁屏界面。
const SECURE_FRAME_STALE: Duration = Duration::from_secs(6);
/// 被控端采集与推流帧率的硬上限。
const MAX_TARGET_FPS: u8 = 120;
/// 由输入驱动的即时采集的最小间隔下限。高频事件流会限频到该节奏，
/// 避免上百 Hz 的鼠标事件打满单个 CPU 核心。
const INPUT_CAPTURE_MIN_INTERVAL: Duration = Duration::from_millis(2);
/// 光标元数据体积极小且独立于屏幕编码。活跃期间高频轮询，静止 500 ms 后
/// 放宽至 20 Hz 以节省 CPU。
const CURSOR_ACTIVE_INTERVAL: Duration = Duration::from_millis(8);
const CURSOR_IDLE_INTERVAL: Duration = Duration::from_millis(50);
const CURSOR_IDLE_AFTER: Duration = Duration::from_millis(500);
/// 事件驱动的 DXGI 采集会在新帧到达时立即唤醒采集；该看门狗仅在桌面完全静止时
/// 检查停滞或遗漏的通知。
const CAPTURE_IDLE_WATCHDOG: Duration = Duration::from_millis(250);
/// 至少每隔这么多个局部更新发送一次完整关键帧。下方的有序投递已确保局部补丁完整，
/// 因此周期性重同步仅用于防备解码丢失或中途加入的对端。阈值过低会迫使 4K JPEG 会话
/// 每几百毫秒就执行一次昂贵的整帧编码。
const KEYFRAME_MAX_PARTIALS: u32 = 300;
/// 若一整批帧的写入耗时占帧预算达到该比例，则说明传输缓慢而非桌面静止。
/// 如今写入器已异步运行，单个批次合理情况下可能占用约一个帧间隔；帧替换仍是主要的拥塞信号。
const DELIVERY_SLOW_BUDGET: u64 = 1800;
/// 在每个定时器 tick 上重新对静止屏幕做差分，以便立即捕获画面变化。
const IDLE_DIFF_EVERY_N: u32 = 1;

pub struct HostSession {
    code: String,
    password: Zeroizing<String>,
    status: watch::Receiver<HostStatus>,
    task: tokio::task::JoinHandle<()>,
}

impl HostSession {
    pub async fn start(config: HostConfig) -> Result<Self> {
        Self::start_on(&tokio::runtime::Handle::current(), config)
    }

    pub fn start_on(runtime: &tokio::runtime::Handle, config: HostConfig) -> Result<Self> {
        config.validate()?;
        // 启动阶段已请求过全部授权。重连时仅在此校验当前状态，绝不再弹出系统授权对话框。
        crate::infrastructure::system::platform::check_host_access(config.allow_input)?;
        let code = config.effective_code();
        let password = Zeroizing::new(config.effective_password());
        let (status_tx, status) = watch::channel(HostStatus::Starting);
        let mut task_config = config.clone();
        task_config.password = None;
        let task_code = code.clone();
        let task_password = Zeroizing::new(password.to_string());
        let task = runtime.spawn(async move {
            host_task(task_config, task_code, task_password, status_tx).await;
        });
        Ok(Self {
            code,
            password,
            status,
            task,
        })
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn password(&self) -> &str {
        self.password.as_str()
    }

    pub fn status_rx(&self) -> watch::Receiver<HostStatus> {
        self.status.clone()
    }

    pub fn abort(&self) {
        self.task.abort();
    }

    pub async fn stop(self) {
        self.task.abort();
    }
}

impl Drop for HostSession {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
type WsSink = futures_util::stream::SplitSink<Ws, Message>;
type WsStream = futures_util::stream::SplitStream<Ws>;

async fn host_task(
    config: HostConfig,
    code: String,
    password: Zeroizing<String>,
    status: watch::Sender<HostStatus>,
) {
    let mut attempt = 0_u32;
    loop {
        if attempt == 0 {
            set_status(&status, HostStatus::Starting);
        }
        match serve_once(&config, &code, password.as_str(), &status, &mut attempt).await {
            Ok(()) => {
                set_status(&status, HostStatus::Stopped);
                return;
            }
            Err(err) => {
                warn!(error = %err, "host session ended");
                attempt = attempt.saturating_add(1);
                set_status(&status, HostStatus::Error(err.to_string()));
                let delay = RECONNECT_BASE
                    .saturating_mul(1 << attempt.min(4))
                    .min(RECONNECT_MAX);
                tokio::time::sleep(delay).await;
                if attempt >= 5 {
                    set_status(&status, HostStatus::Stopped);
                    return;
                }
            }
        }
    }
}

async fn serve_once(
    config: &HostConfig,
    code: &str,
    password: &str,
    status: &watch::Sender<HostStatus>,
    attempt: &mut u32,
) -> Result<()> {
    let (host_info, targets) = tokio::task::spawn_blocking({
        let device_name = config.device_name.clone();
        let allow_input = config.allow_input;
        let elevate_input = config.elevate_input;
        move || -> Result<_> {
            let monitors = host_info(&device_name)?;
            if allow_input {
                if let Err(error) = InputInjector::new(true, elevate_input) {
                    warn!(%error, "input injection unavailable; continuing in view-only mode");
                }
            }
            Ok(monitors)
        }
    })
    .await
    .context("被控端初始化任务失败")??;
    let room = Arc::new(RoomHost {
        config: config.clone(),
        code: code.to_owned(),
        password: Zeroizing::new(password.to_owned()),
        status: status.clone(),
        targets,
        host_info,
        capture: Arc::new(SharedCapture::default()),
        gpu: Arc::new(crate::service::host::adaptive_video_service::GpuEncoders::new()),
        lockout: Mutex::new(Lockout::default()),
        active_peers: AtomicUsize::new(0),
    });
    let mut token = [0; 32];
    rand::thread_rng().fill(&mut token);
    let (mut ws, _) = connect(&config.relay_url).await?;
    send_relay(
        &mut ws,
        &RelayClientMessage::CreateShared {
            code: code.to_owned(),
            token,
        },
    )
    .await?;
    match wait_created(&mut ws).await? {
        Ok(()) => {
            *attempt = 0;
            serve_shared(room, ws, token).await
        }
        Err(RelayError::Protocol(_)) => {
            let (mut ws, _) = connect(&config.relay_url).await?;
            send_relay(
                &mut ws,
                &RelayClientMessage::Create {
                    code: code.to_owned(),
                },
            )
            .await?;
            wait_created(&mut ws)
                .await?
                .map_err(|error| anyhow!("创建房间失败: {error:?}"))?;
            room.waiting();
            *attempt = 0;
            serve_peer(&room, HostWire { ws }, true).await
        }
        Err(error) => bail!("创建房间失败: {error:?}"),
    }
}

struct RoomHost {
    config: HostConfig,
    code: String,
    password: Zeroizing<String>,
    status: watch::Sender<HostStatus>,
    targets: Vec<CaptureTarget>,
    host_info: aurora_common::proto::HostInfo,
    capture: Arc<SharedCapture>,
    gpu: Arc<crate::service::host::adaptive_video_service::GpuEncoders>,
    /// 房间内所有席位共享的在线防爆破锁定状态。
    lockout: Mutex<Lockout>,
    /// 当前已认证的活跃对端数量；降为 0 时立即释放空闲 GPU 编码器进程与采集缓存。
    active_peers: AtomicUsize,
}

struct PeerIdleGuard<'a> {
    room: &'a RoomHost,
}

impl<'a> PeerIdleGuard<'a> {
    fn enter(room: &'a RoomHost) -> Self {
        room.active_peers.fetch_add(1, Ordering::AcqRel);
        Self { room }
    }
}

impl Drop for PeerIdleGuard<'_> {
    fn drop(&mut self) {
        if self.room.active_peers.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.room.gpu.release_all();
            self.room.capture.clear();
        }
    }
}

impl RoomHost {
    fn waiting(&self) {
        set_status(
            &self.status,
            HostStatus::WaitingPeer {
                code: self.code.clone(),
            },
        );
    }
}

async fn attach_slot(room: &RoomHost, token: [u8; 32], slot: usize) -> Result<HostWire> {
    let (mut ws, _) = connect(&room.config.relay_url).await?;
    send_relay(
        &mut ws,
        &RelayClientMessage::AttachHost {
            code: room.code.clone(),
            token,
            slot,
        },
    )
    .await?;
    wait_created(&mut ws)
        .await?
        .map_err(|error| anyhow!("共享席位连接失败: {error:?}"))?;
    Ok(HostWire { ws })
}

async fn serve_shared(room: Arc<RoomHost>, ws: Ws, token: [u8; 32]) -> Result<()> {
    let mut tasks = tokio::task::JoinSet::new();
    let primary = attach_slot(&room, token, 0).await?;
    tasks.spawn(run_slot(room.clone(), token, 0, Some(primary)));
    for slot in 1..MAX_ROOM_CLIENTS {
        tasks.spawn(run_slot(room.clone(), token, slot, None));
    }
    room.waiting();
    let mut wire = HostWire { ws };
    wait_peer(&mut wire, true).await
}

async fn run_slot(room: Arc<RoomHost>, token: [u8; 32], slot: usize, mut first: Option<HostWire>) {
    let primary = slot == 0;
    loop {
        let attached = match first.take() {
            Some(wire) => Ok(wire),
            None => attach_slot(&room, token, slot).await,
        };
        let delay = match attached {
            Ok(wire) => {
                if primary {
                    room.waiting();
                }
                if let Err(error) = serve_peer(&room, wire, primary).await {
                    debug!(slot, %error, "host client session ended");
                }
                Duration::from_millis(150)
            }
            Err(error) => {
                debug!(slot, %error, "host slot reconnecting");
                RECONNECT_BASE
            }
        };
        tokio::time::sleep(delay).await;
    }
}

/// 通过 `Hello.client_os` 后缀通告的能力。后缀从后往前解析，因此无论组合顺序如何都能生效。
#[derive(Default)]
struct ClientCaps {
    h264: bool,
    plain_video: bool,
    cursor_meta: bool,
}

fn client_caps(client_os: &str) -> ClientCaps {
    let cursor_meta = client_os.ends_with(aurora_common::proto::CURSOR_META_HELLO_SUFFIX);
    let without_cursor = cursor_meta
        .then(|| client_os.strip_suffix(aurora_common::proto::CURSOR_META_HELLO_SUFFIX))
        .flatten()
        .unwrap_or(client_os);
    let plain_video = without_cursor.ends_with(aurora_common::proto::PLAIN_VIDEO_HELLO_SUFFIX);
    let without_plain = plain_video
        .then(|| without_cursor.strip_suffix(aurora_common::proto::PLAIN_VIDEO_HELLO_SUFFIX))
        .flatten()
        .unwrap_or(without_cursor);
    let h264 = without_plain.ends_with(aurora_common::proto::H264_HELLO_SUFFIX);
    ClientCaps {
        h264,
        plain_video,
        cursor_meta,
    }
}

fn secure_video_forced() -> bool {
    matches!(
        std::env::var("AURORA_SECURE_VIDEO")
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1") | Some("true") | Some("on")
    )
}

async fn serve_peer(room: &RoomHost, mut wire: HostWire, primary: bool) -> Result<()> {
    let code = room.code.as_str();
    let password = room.password.as_str();
    let config = &room.config;
    let selected = config
        .monitor_id
        .and_then(|id| room.targets.iter().find(|target| target.monitor.id == id))
        .unwrap_or(&room.targets[0])
        .clone();
    wait_peer(&mut wire, false).await?;
    if let Some(remaining) = room.lockout.lock().locked_for(Instant::now()) {
        let remaining_secs = remaining.as_secs().max(1);
        warn!(
            code = %redact_code(code),
            remaining_secs,
            "room locked after repeated password failures"
        );
        set_status(&room.status, HostStatus::Locked { remaining_secs });
        bail!("房间已因多次密码错误暂时锁定，请在 {remaining_secs} 秒后重试");
    }
    let mut session = match tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        aurora_common::proto::handshake_responder(password, code, &mut wire),
    )
    .await
    {
        Err(_) => bail!("加密握手超时"),
        Ok(Err(ProtoError::AuthFailed)) => {
            match room.lockout.lock().record_failure(Instant::now()) {
                Some(lock) => {
                    let seconds = lock.as_secs();
                    warn!(
                        code = %redact_code(code),
                        seconds,
                        "wrong-password failures crossed a threshold; room locked"
                    );
                    set_status(
                        &room.status,
                        HostStatus::Locked {
                            remaining_secs: seconds,
                        },
                    );
                }
                None => warn!(
                    code = %redact_code(code),
                    "password authentication failed"
                ),
            }
            bail!("认证失败：密码错误或客户端不兼容");
        }
        Ok(Err(error)) => bail!("加密握手失败: {error}"),
        Ok(Ok(session)) => session,
    };

    let hello = tokio::time::timeout(HANDSHAKE_TIMEOUT, recv_control(&mut session, &mut wire))
        .await
        .context("等待控制端 Hello 超时")??;
    let ControlMessage::Hello {
        version,
        client_name,
        client_os,
        app_version,
    } = hello
    else {
        bail!("客户端未发送 Hello");
    };
    if version != PROTOCOL_VERSION {
        let msg = format!(
            "版本不一致，请使用 aurora-desk v{} 版本（协议 v{}），当前客户端协议版本为 v{}",
            env!("CARGO_PKG_VERSION"),
            PROTOCOL_VERSION,
            version
        );
        let _ = send_host(
            &mut session,
            &mut wire,
            &HostMessage::Bye {
                reason: msg.clone(),
            },
        )
        .await;
        bail!("{msg}");
    }
    if app_version != env!("CARGO_PKG_VERSION") {
        let _ = send_host(
            &mut session,
            &mut wire,
            &HostMessage::Notice {
                level: aurora_common::proto::NoticeLevel::Warning,
                text: format!(
                    "版本提示：控制端版本为 v{}，本机版本为 v{}，建议使用相同版本",
                    app_version,
                    env!("CARGO_PKG_VERSION")
                ),
            },
        )
        .await;
    }
    send_host(
        &mut session,
        &mut wire,
        &HostMessage::Welcome {
            version: PROTOCOL_VERSION,
            host: room.host_info.clone(),
            session_code: code.to_string(),
        },
    )
    .await?;
    let caps = client_caps(&client_os);
    // `AURORA_SECURE_VIDEO=1` 会恢复全密文视频传输，适用于必须对中继与网络保密屏幕内容的部署。
    let plain_video = caps.plain_video && !secure_video_forced();
    if primary {
        set_status(
            &room.status,
            HostStatus::Connected {
                peer: client_name.clone(),
            },
        );
    } else {
        send_host(
            &mut session,
            &mut wire,
            &HostMessage::Notice {
                level: aurora_common::proto::NoticeLevel::Info,
                text: "当前为只读观看，主控制端可操作键鼠。".into(),
            },
        )
        .await?;
    }
    info!(code = %redact_code(code), peer = %client_name, primary, "controller authenticated");
    let _peer_guard = PeerIdleGuard::enter(room);

    let client_h264 = caps.h264;
    let codec = if room.gpu.available() && client_h264 {
        Codec::H264
    } else {
        Codec::Jpeg
    };
    let injector = if primary && config.allow_input {
        let elevate_input = config.elevate_input;
        let built =
            tokio::task::spawn_blocking(move || InputInjector::new(true, elevate_input)).await;
        match built {
            Ok(Ok(injector)) => Some(injector),
            Ok(Err(error)) => {
                warn!(%error, "input injection unavailable; controller input will be ignored");
                None
            }
            Err(error) => {
                warn!(%error, "input injector task failed; controller input will be ignored");
                None
            }
        }
    } else {
        None
    };
    if primary && config.allow_input && injector.is_none() {
        send_host(
            &mut session,
            &mut wire,
            &HostMessage::Notice {
                level: aurora_common::proto::NoticeLevel::Warning,
                text: "输入注入不可用，本次会话为只读模式".into(),
            },
        )
        .await?;
    }
    let secure_target = room
        .targets
        .iter()
        .find(|target| target.primary)
        .cloned()
        .unwrap_or_else(|| selected.clone());
    let mut shared = SharedState {
        targets: room.targets.clone(),
        target: selected,
        secure_target,
        quality: QualityUpdate {
            quality: 95,
            max_width: 7680,
            target_fps: config.target_fps.clamp(30, MAX_TARGET_FPS),
            monitor_id: None,
        },
        secure_capture: primary,
        secure_input: primary && config.allow_input,
        injector,
        allow_clipboard: primary && config.allow_clipboard,
    };
    let p2p_server = if primary {
        config.p2p_endpoint()?
    } else {
        None
    };
    if plain_video {
        // 在进入 HostLink 前立即发出，确保此后每条 host->controller 载荷都携带 1 字节线路标签。
        send_host(&mut session, &mut wire, &HostMessage::PlainVideoEnabled).await?;
    }
    let mut link = HostLink::new(wire, session, plain_video);
    let mut recorder = primary
        .then(|| config.record_dir.as_deref())
        .flatten()
        .and_then(|dir| match Recorder::new(dir) {
            Ok(recorder) => {
                info!(dir = %dir.display(), "local session recording started");
                Some(recorder)
            }
            Err(error) => {
                warn!(dir = %dir.display(), %error, "session recording disabled");
                None
            }
        });
    stream_loop(
        &mut link,
        &mut shared,
        p2p_server,
        code,
        password,
        primary.then(|| config.file_receive_dir.clone()).flatten(),
        primary.then(|| config.file_share_dir.clone()).flatten(),
        config.file_receive_quota_bytes,
        room.capture.clone(),
        room.gpu.clone(),
        codec,
        client_h264,
        plain_video,
        caps.cursor_meta,
        recorder.take(),
    )
    .await
}

struct SharedState {
    targets: Vec<CaptureTarget>,
    target: CaptureTarget,
    /// Winlogon 将登录界面渲染在主显示器上。固定使用该目标，避免选中副屏时
    /// 合法的背景采集反而遮住了 PIN 或密码输入框。
    secure_target: CaptureTarget,
    quality: QualityUpdate,
    injector: Option<InputInjector>,
    /// 仅主控制端接入单辅助进程的安全桌面服务，确保只读观看端不会干扰它。
    secure_capture: bool,
    /// 仅开启远程输入的主控制端可将键鼠事件转发给安全桌面辅助进程。
    secure_input: bool,
    allow_clipboard: bool,
}

enum CaptureEvent {
    Frame(CapturedFrame),
    Error(String),
}

enum CursorEvent {
    /// 光标位置或可见性变化；坐标为显示器本地物理像素。
    Pos(CursorPosUpdate),
    /// 光标形状变化并已渲染为 PNG。
    Shape(crate::infrastructure::system::host_cursor::CursorShapeData),
}

struct CursorPosUpdate {
    monitor_id: u32,
    x: i32,
    y: i32,
    visible: bool,
    hash: u64,
}

struct CapturedFrame {
    monitor_id: u32,
    timestamp_ms: u64,
    width: u32,
    height: u32,
    data: Arc<Vec<u8>>,
    codec: Codec,
    #[allow(dead_code)]
    capture_ms: u64,
    #[allow(dead_code)]
    encode_ms: u64,
    /// 该编码耗时是否代表稳态工作。首帧、关键帧重同步与编码切换属于一次性整帧编码，
    /// 不得驱动自适应控制器。
    #[allow(dead_code)]
    produce_probe: bool,
    /// `Some` 表示局部区域载荷，其 JPEG 恰好覆盖 `frame_width` x `frame_height` 画布中的
    /// 矩形区域；`None` 表示整帧载荷。
    rect: Option<FrameRectInfo>,
    /// 持续持有直到该帧全部分片写入所选传输通道。小型许可池允许采集与编码
    /// 与一两笔在途写入重叠，同时不打乱 JPEG 补丁顺序。
    delivery_permit: Option<OwnedSemaphorePermit>,
    /// Winlogon 安全桌面帧绝不得走协商后的明文视频通道。
    sensitive: bool,
    /// 该帧是否为自包含关键帧（H.264 为 IDR，JPEG 为整帧）时为 true。
    is_keyframe: bool,
}

/// 从采集阶段移交给编码阶段的待处理帧。
struct PendingEncode {
    monitor_id: u32,
    timestamp_ms: u64,
    /// 投递分辨率画布（直接硬编 H.264 时为 NV12，JPEG / 局部差分 / 回退路径为 RGBA）。
    pixels: CapturedImage,
    codec: Codec,
    quality: QualityUpdate,
    capture_ms: u64,
    rect: Option<FrameRectInfo>,
    produce_probe: bool,
    delivery_permit: Option<OwnedSemaphorePermit>,
    force_keyframe: bool,
    bypass_cache: bool,
}

enum P2pHostEvent {
    Ready {
        generation: u32,
        local: SocketAddr,
        remote: SocketAddr,
    },
    Stats(P2pDataStats),
    Failed(String),
    Ended(String),
}

struct P2pSender {
    tx: mpsc::Sender<FrameBatch>,
    task: tokio::task::JoinHandle<()>,
}

/// 单个完整的视频帧及其在途采集许可。
struct FrameBatch {
    messages: Vec<HostMessage>,
    force_sealed: bool,
    permit: Option<OwnedSemaphorePermit>,
}

#[derive(Default)]
struct HostP2p {
    sender: Option<P2pSender>,
    attempted: bool,
    active: bool,
    generation: u32,
    last_ack: Option<Instant>,
    stats: P2pDataStats,
    frames_sent: u64,
    relay_frames_sent: u64,
    frames_dropped: u64,
    rect_frames_sent: u64,
}

fn spawn_p2p_host(
    server: SocketAddr,
    code: String,
    password: String,
    session_id: [u8; 32],
    generation: u32,
    plain_video: bool,
    mut frames: mpsc::Receiver<FrameBatch>,
    events: mpsc::Sender<P2pHostEvent>,
    delivery_stats: Arc<Mutex<DeliveryStats>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut p2p = match accept_host(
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
                    .send(P2pHostEvent::Failed(format!("{error:#}")))
                    .await;
                return;
            }
        };
        if events
            .send(P2pHostEvent::Ready {
                generation,
                local: p2p.local_addr(),
                remote: p2p.remote_addr(),
            })
            .await
            .is_err()
        {
            return;
        }
        let mut heartbeat =
            tokio::time::interval(P2P_KEEPALIVE_INTERVAL.max(Duration::from_secs(2)));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        heartbeat.tick().await;
        let mut stats_tick = tokio::time::interval(P2P_STATS_INTERVAL);
        stats_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        stats_tick.tick().await;
        let mut heartbeat_seq = 0_u64;
        loop {
            tokio::select! {
                batch = frames.recv() => {
                    let Some(batch) = batch else {
                        p2p.close("host session ended");
                        let _ = events
                            .send(P2pHostEvent::Ended("host session ended".into()))
                            .await;
                        return;
                    };
                    let FrameBatch {
                        messages,
                        force_sealed: _,
                        permit,
                    } = batch;
                    let _permit = permit;
                    let started = Instant::now();
                    for message in messages {
                        if let Err(error) = p2p.send_message(&message).await {
                            let _ = events.send(P2pHostEvent::Failed(format!("{error:#}"))).await;
                            return;
                        }
                    }
                    delivery_stats.lock().record(started.elapsed());
                }
                _ = heartbeat.tick() => {
                    heartbeat_seq = heartbeat_seq.wrapping_add(1);
                    let message = HostMessage::P2pHeartbeat {
                        generation,
                        seq: heartbeat_seq,
                    };
                    if let Err(error) = p2p.send_message(&message).await {
                        let _ = events.send(P2pHostEvent::Failed(format!("{error:#}"))).await;
                        return;
                    }
                }
                _ = stats_tick.tick() => {
                    if events.send(P2pHostEvent::Stats(p2p.stats())).await.is_err() {
                        return;
                    }
                }
            }
        }
    })
}

async fn recv_p2p_event(events: &mut Option<mpsc::Receiver<P2pHostEvent>>) -> Option<P2pHostEvent> {
    match events {
        Some(events) => events.recv().await,
        None => std::future::pending().await,
    }
}

/// 在收到控制端输入事件后请求立即采集，并做限频处理，避免高频输入流卡死采集流水线。
fn nudge_capture(nudge: &watch::Sender<()>, last: &mut Option<Instant>) {
    let now = Instant::now();
    if last.is_none_or(|at| now.saturating_duration_since(at) >= INPUT_CAPTURE_MIN_INTERVAL) {
        *last = Some(now);
        let _ = nudge.send_replace(());
    }
}

async fn fallback_host_p2p(
    link: &HostLink,
    force_full: &watch::Sender<()>,
    p2p: &mut HostP2p,
    reason: &str,
) -> Result<()> {
    if let Some(sender) = p2p.sender.take() {
        sender.task.abort();
    }
    p2p.last_ack = None;
    let was_active = p2p.active;
    p2p.active = false;
    if was_active {
        p2p.generation = p2p.generation.saturating_add(1);
    }
    let status = HostMessage::P2pStatus {
        generation: p2p.generation,
        active: false,
        reason: reason.to_string(),
    };
    link.send_host(status).await?;
    // 路径切换瞬间可能有在途补丁丢失，要求采集阶段重新发送完整关键帧。
    let _ = force_full.send_replace(());
    warn!(
        generation = p2p.generation,
        reason, "P2P data path fell back to relay"
    );
    Ok(())
}

struct SecureConnection {
    bridge: SecureBridge,
    events: mpsc::Receiver<SecureEvent>,
}

fn spawn_secure_connection(rect: ScreenRect, fps: u8) -> mpsc::Receiver<Result<SecureConnection>> {
    let (result_tx, result_rx) = mpsc::channel(1);
    drop(tokio::task::spawn_blocking(move || {
        let (event_tx, event_rx) = mpsc::channel(4);
        let result = SecureBridge::connect(rect, fps, event_tx).map(|bridge| SecureConnection {
            bridge,
            events: event_rx,
        });
        let _ = result_tx.blocking_send(result);
    }));
    result_rx
}

async fn stream_loop(
    link: &mut HostLink,
    state: &mut SharedState,
    p2p_server: Option<SocketAddr>,
    code: &str,
    password: &str,
    file_receive_dir: Option<PathBuf>,
    file_share_dir: Option<PathBuf>,
    file_receive_quota_bytes: Option<u64>,
    shared_capture: Arc<SharedCapture>,
    gpu: Arc<crate::service::host::adaptive_video_service::GpuEncoders>,
    initial_codec: Codec,
    client_h264: bool,
    plain_video: bool,
    cursor_meta: bool,
    mut recorder: Option<Recorder>,
) -> Result<()> {
    // 桌面探测失败不得在会话仍处于 Winlogon 时重新启用普通输入注入。
    // Windows 上将未知状态视为已锁定，直到后续轮询证实并非安全桌面。
    #[cfg(windows)]
    let mut secure_active = crate::infrastructure::system::platform::secure_desktop_active().unwrap_or(true);
    #[cfg(not(windows))]
    let mut secure_active = crate::infrastructure::system::platform::secure_desktop_active().unwrap_or(false);
    if secure_active {
        if let Some(injector) = state.injector.as_mut() {
            injector.set_enabled(false);
        }
        let reason = if !state.secure_capture {
            "当前为只读观看，主控端正在处理安全桌面。"
        } else if state.secure_input {
            "正在连接 Windows 安全桌面画面与键鼠通道…"
        } else {
            "正在连接 Windows 安全桌面画面通道…"
        };
        link.send_host(HostMessage::SecureDesktop {
            active: true,
            interactive: false,
            reason: reason.into(),
        })
        .await?;
    }
    let (secure_tx, secure_rx) = watch::channel(secure_active);
    let (capture_tx, mut capture_rx) = tokio::sync::mpsc::channel::<CaptureEvent>(1);
    let (cursor_tx, mut cursor_rx) = tokio::sync::mpsc::channel::<CursorEvent>(32);
    let (settings_tx, settings_rx) = watch::channel(state.quality.clone());
    let (nudge_tx, nudge_rx) = watch::channel(());
    let (force_tx, force_rx) = watch::channel(());
    let (codec_tx, codec_rx) = watch::channel(initial_codec);
    let jpeg_requested = Arc::new(AtomicBool::new(false));
    let h264_in_flight = Arc::new(AtomicUsize::new(0));
    // 开启录屏时仍将光标合入像素，使保存的 MJPEG 与旧版会话一致，
    // 同时关闭独立光标元数据通道以避免出现双光标。
    let cursor_meta_active = cursor_meta && recorder.is_none();
    let overlay_cursor = !cursor_meta_active;
    let shapes = Arc::new(parking_lot::Mutex::new(HashMap::<
        u64,
        crate::infrastructure::system::host_cursor::CursorShapeData,
    >::new()));
    let rendering_shapes: Arc<parking_lot::Mutex<HashSet<u64>>> =
        Arc::new(parking_lot::Mutex::new(HashSet::new()));
    let mut adaptive =
        crate::service::host::adaptive_video_service::AdaptiveVideo::new(Instant::now());
    let capture_initial = state.target.monitor.id;
    let (pending_tx, pending_rx) = mpsc::channel::<PendingEncode>(1);
    let delivery_gate = Arc::new(Semaphore::new(VIDEO_QUEUE_DEPTH));
    let encode_tx = capture_tx.clone();
    let capture_shapes = shapes.clone();
    let capture_delivery_gate = delivery_gate.clone();
    let capture_in_flight = h264_in_flight.clone();
    let capture_shared = shared_capture.clone();
    let capture_task = tokio::task::spawn_blocking(move || {
        capture_stage(
            capture_initial,
            capture_shared,
            codec_rx,
            settings_rx,
            nudge_rx,
            force_rx,
            secure_rx,
            capture_tx,
            cursor_tx,
            pending_tx,
            capture_delivery_gate,
            overlay_cursor,
            cursor_meta_active,
            capture_shapes,
            capture_in_flight,
        );
    });
    let encoder_codec = codec_tx.clone();
    let encoder_gpu = gpu.clone();
    let encode_no_jpeg = jpeg_requested.clone();
    let encode_in_flight = h264_in_flight.clone();
    let encode_task = tokio::task::spawn_blocking(move || {
        encode_stage(
            pending_rx,
            encode_tx,
            &encoder_codec,
            &encoder_gpu,
            client_h264,
            &encode_no_jpeg,
            &encode_in_flight,
        );
    });
    let mut seq = 0_u64;
    let mut last_input_nudge: Option<Instant> = None;
    let mut last_capture_error: Option<Instant> = None;
    // 对整帧重同步请求做限频，避免拥塞链路让采集/编码流水线以满采集帧率持续产出关键帧而活锁。
    let mut last_force_full: Option<Instant> = None;
    let mut pending_resync = false;
    let mut last_control = Instant::now();
    let mut liveness = tokio::time::interval(CONTROL_HEARTBEAT_INTERVAL);
    liveness.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut lock_tick = tokio::time::interval(Duration::from_millis(100));
    lock_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut inline_cursor_cache = crate::infrastructure::system::host_cursor::CursorGeometryCache::default();
    let mut p2p = HostP2p::default();
    let mut p2p_events: Option<mpsc::Receiver<P2pHostEvent>> = None;
    let mut p2p_watchdog = tokio::time::interval(Duration::from_secs(1));
    p2p_watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut clipboard = ClipboardBridge::start(state.allow_clipboard);
    let mut clipboard_images = ClipboardImageAssembler::new();
    let mut incoming_upload: Option<IncomingTransfer> = None;
    let mut offered_files: HashMap<u32, OutgoingFile> = HashMap::new();
    let mut active_download: Option<OutgoingFile> = None;
    let mut file_tick = tokio::time::interval(TRANSFER_TICK_INTERVAL);
    file_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut secure_bridge: Option<SecureBridge> = None;
    let mut secure_events: Option<mpsc::Receiver<SecureEvent>> = None;
    let mut secure_connect: Option<mpsc::Receiver<Result<SecureConnection>>> = None;
    let mut secure_retry_at = Some(Instant::now());
    let mut last_secure_frame: Option<Instant> = None;

    if let Some(share_dir) = file_share_dir.clone() {
        let prepared = tokio::task::spawn_blocking(move || {
            let paths = list_shared_files(&share_dir, 16).map_err(|err| err.to_string())?;
            let mut files = Vec::new();
            for (index, path) in paths.into_iter().enumerate() {
                let transfer_id = u32::try_from(index + 1).unwrap_or(u32::MAX);
                match OutgoingFile::open(transfer_id, &path) {
                    Ok(file) => files.push(file),
                    Err(err) => warn!(path = %path.display(), error = %err, "shared file skipped"),
                }
            }
            Ok::<_, String>(files)
        })
        .await;
        match prepared {
            Ok(Ok(files)) => {
                for file in files {
                    let offer = file.offer().clone();
                    link.send_host(HostMessage::FileOffer {
                        transfer_id: offer.transfer_id,
                        name: offer.name.clone(),
                        size: offer.size,
                        sha256: offer.sha256.unwrap_or(FILE_DIGEST_PENDING),
                    })
                    .await?;
                    offered_files.insert(offer.transfer_id, file);
                }
                if !offered_files.is_empty() {
                    info!(count = offered_files.len(), "file offers announced");
                }
            }
            Ok(Err(err)) => warn!(error = %err, "share directory scan failed"),
            Err(err) => warn!(error = %err, "share directory task failed"),
        }
    }

    if secure_active && state.secure_capture {
        let monitor = state.secure_target.monitor;
        secure_connect = Some(spawn_secure_connection(
            ScreenRect {
                left: monitor.x,
                top: monitor.y,
                width: monitor.width,
                height: monitor.height,
            },
            20,
        ));
    }

    loop {
        tokio::select! {
            _ = lock_tick.tick() => {
                if !secure_active && pending_resync {
                    maybe_force_full(&force_tx, &mut last_force_full);
                }
                let Some(active) = crate::infrastructure::system::platform::secure_desktop_active() else {
                    continue;
                };
                let now = Instant::now();
                if secure_bridge.is_some()
                    && last_secure_frame.is_some_and(|at| now.duration_since(at) > SECURE_FRAME_STALE)
                {
                    warn!("Windows 安全桌面画面超时，关闭通道并重连");
                    secure_bridge = None;
                    secure_events = None;
                    secure_connect = None;
                    last_secure_frame = None;
                    secure_retry_at = Some(now + Duration::from_secs(2));
                    let _ = link
                        .send_host(HostMessage::SecureDesktop {
                            active: true,
                            interactive: false,
                            reason: "正在重新连接 Windows 安全桌面通道…".into(),
                        })
                        .await;
                    continue;
                }
                if active == secure_active {
                    if active
                        && state.secure_capture
                        && secure_bridge.is_none()
                        && secure_connect.is_none()
                        && secure_retry_at.is_none_or(|at| now >= at)
                    {
                        let monitor = state.secure_target.monitor;
                        secure_retry_at = None;
                        secure_connect = Some(spawn_secure_connection(
                            ScreenRect {
                                left: monitor.x,
                                top: monitor.y,
                                width: monitor.width,
                                height: monitor.height,
                            },
                            20,
                        ));
                    }
                    continue;
                }
                secure_active = active;
                secure_tx.send_replace(active);
                if let Some(injector) = state.injector.as_mut() {
                    injector.set_enabled(!active);
                }
                secure_bridge = None;
                secure_events = None;
                secure_connect = None;
                last_secure_frame = None;
                if active {
                    let monitor = state.secure_target.monitor;
                    let reason = if !state.secure_capture {
                        "当前为只读观看，主控端正在处理安全桌面。"
                    } else if state.secure_input {
                        "正在切换至 Windows 安全桌面画面与键鼠通道…"
                    } else {
                        "正在切换至 Windows 安全桌面画面通道…"
                    };
                    link.send_host(HostMessage::SecureDesktop {
                        active: true,
                        interactive: false,
                        reason: reason.into(),
                    })
                    .await?;
                    if state.secure_capture {
                        secure_retry_at = None;
                        secure_connect = Some(spawn_secure_connection(
                            ScreenRect {
                                left: monitor.x,
                                top: monitor.y,
                                width: monitor.width,
                                height: monitor.height,
                            },
                            20,
                        ));
                    } else {
                        secure_retry_at = None;
                    }
                } else {
                    secure_retry_at = None;
                    shared_capture.clear();
                    link.send_host(HostMessage::SecureDesktop {
                        active: false,
                        interactive: false,
                        reason: String::new(),
                    })
                    .await?;
                    let _ = force_tx.send_replace(());
                    last_force_full = Some(Instant::now());
                }
            }
            connection = async {
                match secure_connect.as_mut() {
                    Some(receiver) => {
                        tokio::time::timeout(Duration::from_secs(25), receiver.recv())
                            .await
                            .ok()
                            .flatten()
                    }
                    None => std::future::pending().await,
                }
            } => {
                secure_connect = None;
                if !secure_active {
                    continue;
                }
                let Some(result) = connection else {
                    secure_retry_at = Some(Instant::now() + Duration::from_secs(2));
                    continue;
                };
                match result {
                    Ok(connection) => {
                        if !secure_active || !state.secure_capture {
                            secure_retry_at = Some(Instant::now() + Duration::from_secs(2));
                            continue;
                        }
                        info!("Windows 安全桌面采集与输入通道已就绪");
                        secure_bridge = Some(connection.bridge);
                        secure_events = Some(connection.events);
                        last_secure_frame = Some(Instant::now());
                        secure_retry_at = None;
                        link.send_host(HostMessage::SecureDesktop {
                            active: true,
                            interactive: state.secure_input,
                            reason: if state.secure_input {
                                "Windows 安全桌面已就绪，画面与键鼠可正常操作。".into()
                            } else {
                                "Windows 安全桌面画面已就绪（只读模式）。".into()
                            },
                        })
                        .await?;
                    }
                    Err(error) => {
                        warn!(%error, "Windows 安全桌面通道建立失败");
                        last_secure_frame = None;
                        secure_retry_at = Some(Instant::now() + Duration::from_secs(2));
                        let reason = format!("安全桌面服务通道不可用：{error}");
                        let _ = link
                            .send_host(HostMessage::SecureDesktop {
                                active: true,
                                interactive: false,
                                reason,
                            })
                            .await;
                    }
                }
            }
            event = async {
                match secure_events.as_mut() {
                    Some(receiver) => receiver.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(event) = event else {
                    secure_events = None;
                    secure_bridge = None;
                    last_secure_frame = None;
                    secure_retry_at = Some(Instant::now() + Duration::from_secs(2));
                    if secure_active && crate::infrastructure::system::platform::secure_desktop_active() != Some(false) {
                        let _ = link
                            .send_host(HostMessage::SecureDesktop {
                                active: true,
                                interactive: false,
                                reason: "正在重新连接 Windows 安全桌面画面通道…".into(),
                            })
                            .await;
                    }
                    continue;
                };
                if !secure_active || secure_bridge.is_none() {
                    continue;
                }
                match event {
                    SecureEvent::Frame {
                        timestamp_ms,
                        width,
                        height,
                        jpeg,
                    } => {
                        let mut latest_frame = (timestamp_ms, width, height, jpeg);
                        let mut deferred_error: Option<String> = None;
                        if let Some(receiver) = secure_events.as_mut() {
                            while let Ok(next) = receiver.try_recv() {
                                match next {
                                    SecureEvent::Frame {
                                        timestamp_ms,
                                        width,
                                        height,
                                        jpeg,
                                    } => {
                                        latest_frame = (timestamp_ms, width, height, jpeg);
                                    }
                                    SecureEvent::Cursor { x, y, visible } => {
                                        if cursor_meta_active {
                                            let _ = link.queue_cursor(vec![HostMessage::CursorPos {
                                                monitor_id: state.secure_target.monitor.id,
                                                x,
                                                y,
                                                visible,
                                                hash: 0,
                                            }]);
                                        }
                                    }
                                    SecureEvent::Error(error) => {
                                        deferred_error = Some(error);
                                        break;
                                    }
                                }
                            }
                        }
                        last_secure_frame = Some(Instant::now());
                        let (timestamp_ms, width, height, jpeg) = latest_frame;
                        let next_seq = seq.wrapping_add(1);
                        let frame = CapturedFrame {
                            monitor_id: state.secure_target.monitor.id,
                            timestamp_ms,
                            width,
                            height,
                            data: Arc::new(jpeg),
                            codec: Codec::Jpeg,
                            capture_ms: 0,
                            encode_ms: 0,
                            produce_probe: false,
                            rect: None,
                            delivery_permit: None,
                            sensitive: true,
                            is_keyframe: true,
                        };
                        let replaced =
                            send_frame(link, &force_tx, &mut p2p, next_seq, frame, plain_video)
                                .await?;
                        if !replaced {
                            seq = next_seq;
                        }
                        if let Some(error) = deferred_error {
                            warn!(%error, "Windows 安全桌面画面通道失败");
                            secure_events = None;
                            secure_bridge = None;
                            last_secure_frame = None;
                            secure_retry_at = Some(Instant::now() + Duration::from_secs(2));
                            let _ = link
                                .send_host(HostMessage::SecureDesktop {
                                    active: true,
                                    interactive: false,
                                    reason: format!("安全桌面画面通道失败：{error}"),
                                })
                                .await;
                        }
                    }
                    SecureEvent::Cursor { x, y, visible } => {
                        if cursor_meta_active {
                            let _ = link.queue_cursor(vec![HostMessage::CursorPos {
                                monitor_id: state.secure_target.monitor.id,
                                x,
                                y,
                                visible,
                                hash: 0,
                            }]);
                        }
                    }
                    SecureEvent::Error(error) => {
                        warn!(%error, "Windows 安全桌面画面通道失败");
                        secure_events = None;
                        secure_bridge = None;
                        last_secure_frame = None;
                        secure_retry_at = Some(Instant::now() + Duration::from_secs(2));
                        let _ = link
                            .send_host(HostMessage::SecureDesktop {
                                active: true,
                                interactive: false,
                                reason: format!("安全桌面画面通道失败：{error}"),
                            })
                            .await;
                    }
                }
            }
            capture = capture_rx.recv() => {
                match capture {
                    Some(_) if secure_active => continue,
                    Some(CaptureEvent::Frame(frame)) => {
                        if frame.monitor_id != state.target.monitor.id {
                            continue;
                        }
                        let frame_rect = frame.rect;
                        let frame_is_full_keyframe = frame.rect.is_none() && frame.is_keyframe;
                        let capture_ms = frame.capture_ms;
                        let encode_ms = frame.encode_ms;
                        let produce_probe = frame.produce_probe;
                        if let Some(recorder) = recorder.as_mut() {
                            recorder.push(
                                frame.codec,
                                frame.width,
                                frame.height,
                                &frame.data,
                                frame.rect,
                                frame.timestamp_ms,
                            );
                        }
                        let next_seq = seq.wrapping_add(1);
                        let replaced =
                            send_frame(link, &force_tx, &mut p2p, next_seq, frame, plain_video)
                                .await?;
                        if !replaced {
                            seq = next_seq;
                            if let Some(rect) = frame_rect {
                                debug!(
                                    seq,
                                    x = rect.x,
                                    y = rect.y,
                                    width = rect.width,
                                    height = rect.height,
                                    "partial region frame sent"
                                );
                            }
                        }
                        if update_resync_state(&mut pending_resync, replaced, frame_is_full_keyframe)
                        {
                            // 无论是局部补丁、JPEG 整帧还是 H.264 帧被发送队列丢弃，
                            // capture_stage 的 prev_raw 均已推进；必须要求重发关键帧，
                            // 否则桌面转入静止后控制端会永久停在旧画面。
                            maybe_force_full(&force_tx, &mut last_force_full);
                        }
                        let now = Instant::now();
                        let current_fps =
                            u32::from(effective_quality(&state.quality, &adaptive).target_fps.max(1));
                        let slow_delivery = link.delivery_stats.lock().take_slow(now, current_fps);
                        let frame_budget_ms = 1000_u64 / u64::from(current_fps);
                        let produce_ms = capture_ms.saturating_add(encode_ms);
                        let slow_encode =
                            produce_probe && produce_ms >= frame_budget_ms.saturating_mul(85) / 100;
                        let fast_encode = produce_probe
                            && !replaced
                            && !slow_delivery
                            && produce_ms <= frame_budget_ms.saturating_mul(55) / 100;
                        if !produce_probe {
                            adaptive.note_resync();
                        }
                        let mut changed =
                            adaptive.observe_pressure(replaced, slow_encode, slow_delivery, now);
                        if !changed && !replaced && !slow_encode && !slow_delivery {
                            changed |= adaptive.recover(fast_encode, now);
                        }
                        if changed {
                            let next_quality = effective_quality(&state.quality, &adaptive);
                            debug!(
                                max_width = next_quality.max_width,
                                quality = next_quality.quality,
                                target_fps = next_quality.target_fps,
                                replaced,
                                slow_encode,
                                slow_delivery,
                                produce_ms,
                                "adaptive video profile updated"
                            );
                            settings_tx.send_if_modified(|current| {
                                let diff = *current != next_quality;
                                *current = next_quality;
                                diff
                            });
                        }
                    }
                    Some(CaptureEvent::Error(err)) => {
                        // 采集/编码阶段可能已在未投递帧的情况下推进了差分基线；
                        // 从完整基线重建下一帧，避免后续局部补丁应用到控制端未见过的画布上。
                        let _ = force_tx.send_replace(());
                        if last_capture_error
                            .map(|at| at.elapsed() > Duration::from_secs(3))
                            .unwrap_or(true)
                        {
                            warn!(error = %err, "screen capture failed");
                            last_capture_error = Some(Instant::now());
                            let _ = link
                                .send_host(HostMessage::Notice {
                                    level: aurora_common::proto::NoticeLevel::Warning,
                                    text: "屏幕采集暂时失败，正在重试".into(),
                                })
                            .await;
                        }
                    }
                    None => {
                        capture_task.abort();
                        encode_task.abort();
                        return Err(anyhow!("屏幕采集线程已退出"));
                    }
                }
            }
            cursor_event = cursor_rx.recv(), if cursor_meta_active => {
                match cursor_event {
                    Some(CursorEvent::Pos(cursor)) => {
                        let replacement = link.queue_cursor(vec![HostMessage::CursorPos {
                            monitor_id: cursor.monitor_id,
                            x: cursor.x,
                            y: cursor.y,
                            visible: cursor.visible,
                            hash: cursor.hash,
                        }])?;
                        debug!(replaced = replacement, "cursor position queued");
                    }
                    Some(CursorEvent::Shape(shape)) => {
                        let _ = link
                            .send_host(HostMessage::CursorShape {
                                hash: shape.hash,
                                width: shape.width,
                                height: shape.height,
                                hotspot_x: shape.hotspot_x,
                                hotspot_y: shape.hotspot_y,
                                png: shape.png,
                            })
                            .await;
                    }
                    None => {}
                }
            }
            message = link.recv_control() => {
                let message = message?;
                last_control = Instant::now();
                match message {
                    ControlMessage::P2pRequest { client_token } => {
                        if p2p.attempted {
                            let _ = link
                                .send_host(HostMessage::P2pReject {
                                    reason: "本次会话已尝试过 P2P".into(),
                                })
                            .await;
                        } else if let Some(server) = p2p_server {
                            p2p.attempted = true;
                            let mut host_token = [0_u8; 32];
                            rand::thread_rng().fill(&mut host_token);
                            let session_id =
                                derive_p2p_session_id(code, &client_token, &host_token)?;
                            let generation = p2p.generation.saturating_add(1).max(1);
                            link.send_host(HostMessage::P2pAccept {
                                    generation,
                                    host_token,
                                })
                            .await?;
                            let (frame_tx, frame_rx) = mpsc::channel(VIDEO_QUEUE_DEPTH);
                            let (event_tx, event_rx) = mpsc::channel(16);
                            let task = spawn_p2p_host(
                                server,
                                code.to_string(),
                                password.to_string(),
                                session_id,
                                generation,
                                plain_video,
                                frame_rx,
                                event_tx,
                                link.delivery_stats.clone(),
                            );
                            p2p.sender = Some(P2pSender {
                                tx: frame_tx,
                                task,
                            });
                            p2p_events = Some(event_rx);
                            p2p.last_ack = None;
                            info!(generation, "P2P setup started");
                        } else {
                            p2p.attempted = true;
                            link.send_host(HostMessage::P2pReject {
                                    reason: "被控端未配置 P2P 服务".into(),
                                })
                            .await?;
                        }
                    }
                    ControlMessage::P2pAck { generation, .. } => {
                        if p2p.active && generation == p2p.generation {
                            p2p.last_ack = Some(Instant::now());
                        }
                    }
                    ControlMessage::SetVideoCodec(Codec::Jpeg) => {
                        jpeg_requested.store(true, Ordering::Relaxed);
                        codec_tx.send_if_modified(|codec| {
                            let changed = *codec != Codec::Jpeg;
                            *codec = Codec::Jpeg;
                            changed
                        });
                    }
                    ControlMessage::SetVideoCodec(Codec::H264) => {
                        // 会话中途升级请求：握手协商之外再补一条恢复路径。
                        if client_h264 && gpu.available() {
                            jpeg_requested.store(false, Ordering::Relaxed);
                            codec_tx.send_if_modified(|codec| {
                                let changed = *codec != Codec::H264;
                                *codec = Codec::H264;
                                changed
                            });
                        } else {
                            let _ = link
                                .send_host(HostMessage::Notice {
                                    level: aurora_common::proto::NoticeLevel::Info,
                                    text: "被控端未配置 FFmpeg，无法启用 H.264 硬件编码".into(),
                                })
                                .await;
                        }
                    }
                    ControlMessage::RequestKeyframe => {
                        let _ = force_tx.send_replace(());
                    }
                    ControlMessage::RequestCursorShape { hash } => {
                        if hash == 0 {
                            continue;
                        }
                        let cached = shapes.lock().get(&hash).cloned();
                        if let Some(shape) = cached {
                            let _ = link
                                .send_host(HostMessage::CursorShape {
                                    hash: shape.hash,
                                    width: shape.width,
                                    height: shape.height,
                                    hotspot_x: shape.hotspot_x,
                                    hotspot_y: shape.hotspot_y,
                                    png: shape.png,
                                })
                                .await;
                        } else {
                            // 形状尚未渲染：强制触发一轮采集，让采集阶段采样并渲染该光标。
                            let _ = force_tx.send_replace(());
                        }
                    }
                    ControlMessage::SetQuality(update) => {
                        apply_quality(state, update);
                        let quality = effective_quality(&state.quality, &adaptive);
                        settings_tx.send_if_modified(|current| {
                            let changed = *current != quality;
                            *current = quality;
                            changed
                        });
                    }
                    ControlMessage::PointerMove { monitor_id, x, y } => {
                        let target = if secure_active {
                            Some(&state.secure_target)
                        } else {
                            state
                                .targets
                                .iter()
                                .find(|target| target.monitor.id == monitor_id)
                        };
                        if !x.is_finite() || !y.is_finite() {
                            warn!(monitor_id, "pointer rejected: non-finite coordinate");
                        } else if let Some(target) = target {
                            let (px, py) = map_to_screen(&target.monitor, 0, 0, x, y);
                            if secure_active {
                                if state.secure_input {
                                    if let Some(bridge) = secure_bridge.as_ref() {
                                        if bridge.pointer(px, py) {
                                            debug!(
                                                monitor_id,
                                                x,
                                                y,
                                                px,
                                                py,
                                                "secure pointer injected"
                                            );
                                        } else {
                                            warn!("安全桌面指针通道已关闭");
                                        }
                                    } else {
                                        debug!("secure pointer ignored: helper not ready");
                                    }
                                }
                            } else if let Some(injector) = state.injector.as_mut() {
                                let result = if injector.is_direct_pointer() {
                                    injector.pointer(px, py)
                                } else {
                                    tokio::task::block_in_place(|| injector.pointer(px, py))
                                };
                                if let Err(err) = result {
                                    warn!(error = %err, "pointer injection failed");
                                } else {
                                    debug!(monitor_id, x, y, px, py, "pointer injected");
                                    if cursor_meta_active {
                                        if let Some(cursor) = crate::infrastructure::system::host_cursor::sample(
                                            target.monitor.x,
                                            target.monitor.y,
                                            &mut inline_cursor_cache,
                                        ) {
                                            let hash = cursor.hash();
                                            if hash != 0
                                                && !shapes.lock().contains_key(&hash)
                                                && rendering_shapes.lock().insert(hash)
                                            {
                                                let shapes = shapes.clone();
                                                let rendering_shapes = rendering_shapes.clone();
                                                let control_tx = link.control_tx.clone();
                                                tokio::task::spawn_blocking(move || {
                                                    if let Some(shape) =
                                                        crate::infrastructure::system::host_cursor::render(&cursor)
                                                    {
                                                        shapes
                                                            .lock()
                                                            .insert(shape.hash, shape.clone());
                                                        let _ = control_tx.try_send(
                                                            HostOutbound::Message(
                                                                HostMessage::CursorShape {
                                                                    hash: shape.hash,
                                                                    width: shape.width,
                                                                    height: shape.height,
                                                                    hotspot_x: shape.hotspot_x,
                                                                    hotspot_y: shape.hotspot_y,
                                                                    png: shape.png,
                                                                },
                                                            ),
                                                        );
                                                    }
                                                    rendering_shapes.lock().remove(&hash);
                                                });
                                            }
                                            let _ = link.queue_cursor(vec![HostMessage::CursorPos {
                                                monitor_id: target.monitor.id,
                                                x: cursor.x,
                                                y: cursor.y,
                                                visible: cursor.visible,
                                                hash,
                                            }]);
                                        }
                                    }
                                    nudge_capture(&nudge_tx, &mut last_input_nudge);
                                }
                            } else {
                                debug!("pointer ignored: input disabled");
                            }
                        } else {
                            warn!(monitor_id, "pointer rejected: unknown monitor");
                        }
                    }
                    ControlMessage::MouseButton { button, action } => {
                        if secure_active {
                            if state.secure_input {
                                if let Some(bridge) = secure_bridge.as_ref() {
                                    if bridge.button(button, action) {
                                        info!(?button, ?action, "secure mouse button injected");
                                    } else {
                                        warn!("安全桌面鼠标通道已关闭");
                                    }
                                }
                            }
                        } else if let Some(injector) = state.injector.as_mut() {
                            let result = tokio::task::block_in_place(|| injector.button(button, action));
                            if let Err(err) = result {
                                warn!(error = %err, "button injection failed");
                            } else {
                                info!(?button, ?action, "mouse button injected");
                                nudge_capture(&nudge_tx, &mut last_input_nudge);
                            }
                        } else {
                            debug!("mouse button ignored: input disabled");
                        }
                    }
                    ControlMessage::Wheel { horizontal, vertical } => {
                        if secure_active {
                            if state.secure_input {
                                if let Some(bridge) = secure_bridge.as_ref() {
                                    if bridge.wheel(horizontal, vertical) {
                                        info!(horizontal, vertical, "secure wheel injected");
                                    } else {
                                        warn!("安全桌面滚轮通道已关闭");
                                    }
                                }
                            }
                        } else if let Some(injector) = state.injector.as_mut() {
                            let result = tokio::task::block_in_place(|| injector.wheel(horizontal, vertical));
                            if let Err(err) = result {
                                warn!(error = %err, "wheel injection failed");
                            } else {
                                info!(horizontal, vertical, "wheel injected");
                                nudge_capture(&nudge_tx, &mut last_input_nudge);
                            }
                        } else {
                            debug!("wheel ignored: input disabled");
                        }
                    }
                    ControlMessage::Key(event) => {
                        if secure_active {
                            if state.secure_input {
                                if let Some(bridge) = secure_bridge.as_ref() {
                                    if bridge.key(&event) {
                                        let (kind, chars) = key_event_log_fields(&event);
                                        info!(kind, chars, "secure key injected");
                                    } else {
                                        warn!("安全桌面键盘通道已关闭");
                                    }
                                }
                            }
                        } else if let Some(injector) = state.injector.as_mut() {
                            let result = tokio::task::block_in_place(|| injector.key(&event));
                            if let Err(err) = result {
                                warn!(error = %err, "key injection failed");
                            } else {
                                let (kind, chars) = key_event_log_fields(&event);
                                info!(kind, chars, "key injected");
                                nudge_capture(&nudge_tx, &mut last_input_nudge);
                            }
                        } else {
                            debug!("key ignored: input disabled");
                        }
                    }
                    ControlMessage::ClipboardText { text } => {
                        if state.allow_clipboard && text.len() <= MAX_TEXT_CLIPBOARD {
                            clipboard.set_text(text);
                        }
                    }
                    ControlMessage::ClipboardImage {
                        width,
                        height,
                        total_len,
                        offset,
                        data,
                    } => {
                        if state.allow_clipboard {
                            match clipboard_images.push(
                                width,
                                height,
                                total_len,
                                offset,
                                data,
                                aurora_common::proto::now_ms(),
                            ) {
                                Ok(Some(image)) => clipboard.set_image(ClipboardImage {
                                    width: image.width,
                                    height: image.height,
                                    png: image.png,
                                }),
                                Ok(None) => {}
                                Err(error) => {
                                    warn!(%error, "clipboard image chunk rejected");
                                    clipboard_images.clear();
                                }
                            }
                        }
                    }
                    ControlMessage::FileOffer {
                        transfer_id,
                        name,
                        size,
                        sha256,
                    } => {
                        if incoming_upload.is_some() {
                            let _ = link
                                .send_host(HostMessage::FileCancel { transfer_id })
                            .await;
                            let _ = link
                                .send_host(HostMessage::Notice {
                                    level: aurora_common::proto::NoticeLevel::Warning,
                                    text: "已有文件上传任务，请等待完成".into(),
                                })
                            .await;
                        } else if let Some(dir) = file_receive_dir.as_deref() {
                            let policy = ReceivePolicy {
                                max_total_bytes: file_receive_quota_bytes,
                                ..ReceivePolicy::default()
                            };
                            match IncomingTransfer::begin_with_policy(
                                transfer_id, &name, size, sha256, dir, policy,
                            ) {
                                Ok(transfer) => {
                                    info!(
                                        transfer_id,
                                        name = %transfer.name(),
                                        size,
                                        "file upload accepted"
                                    );
                                    incoming_upload = Some(transfer);
                                    link.send_host(HostMessage::FileAccept { transfer_id })
                                    .await?;
                                }
                                Err(err) => {
                                    let _ = link
                                        .send_host(HostMessage::FileCancel { transfer_id })
                                    .await;
                                    let _ = link
                                        .send_host(HostMessage::Notice {
                                            level: aurora_common::proto::NoticeLevel::Warning,
                                            text: format!("文件被拒绝: {err}"),
                                        })
                                    .await;
                                }
                            }
                        } else {
                            let _ = link
                                .send_host(HostMessage::FileCancel { transfer_id })
                            .await;
                            let _ = link
                                .send_host(HostMessage::Notice {
                                    level: aurora_common::proto::NoticeLevel::Info,
                                    text: "被控端未启用文件接收".into(),
                                })
                            .await;
                        }
                    }
                    ControlMessage::FileAccept { transfer_id } => {
                        if let Some(file) = offered_files.remove(&transfer_id) {
                            if active_download.is_some() {
                                let _ = link
                                    .send_host(HostMessage::FileCancel { transfer_id })
                                .await;
                                let _ = link
                                    .send_host(HostMessage::Notice {
                                        level: aurora_common::proto::NoticeLevel::Warning,
                                        text: "已有文件下载任务，请等待完成".into(),
                                    })
                                .await;
                            } else {
                                info!(
                                    transfer_id,
                                    name = %file.offer().name,
                                    size = file.offer().size,
                                    "file download accepted"
                                );
                                active_download = Some(file);
                            }
                        }
                    }
                    ControlMessage::FileChunk {
                        transfer_id,
                        offset,
                        data,
                    } => {
                        let matches = incoming_upload
                            .as_ref()
                            .map(|transfer| transfer.transfer_id() == transfer_id)
                            .unwrap_or(false);
                        if matches {
                            let result = incoming_upload
                                .as_mut()
                                .expect("checked above")
                                .write_chunk(offset, &data);
                            if let Err(err) = result {
                                let name = incoming_upload
                                    .as_ref()
                                    .map(|transfer| transfer.name().to_string())
                                    .unwrap_or_else(|| "文件".into());
                                incoming_upload = None;
                                let _ = link
                                    .send_host(HostMessage::FileCancel { transfer_id })
                                .await;
                                let _ = link
                                    .send_host(HostMessage::Notice {
                                        level: aurora_common::proto::NoticeLevel::Error,
                                        text: format!("{name} 接收失败: {err}"),
                                    })
                                .await;
                            }
                        }
                    }
                    ControlMessage::FileComplete { transfer_id } => {
                        let matches = incoming_upload
                            .as_ref()
                            .map(|transfer| transfer.transfer_id() == transfer_id)
                            .unwrap_or(false);
                        if matches {
                            let transfer = incoming_upload.take().expect("checked above");
                            let name = transfer.name().to_string();
                            let size = transfer.size();
                            match transfer.finish() {
                                Ok(path) => {
                                    info!(
                                        transfer_id,
                                        path = %path.display(),
                                        size,
                                        "file upload saved"
                                    );
                                    link.send_host(HostMessage::FileComplete { transfer_id })
                                    .await?;
                                    let _ = link
                                        .send_host(HostMessage::Notice {
                                            level: aurora_common::proto::NoticeLevel::Info,
                                            text: format!("已接收文件 {name}（{size} 字节）"),
                                        })
                                    .await;
                                }
                                Err(err) => {
                                    let _ = link
                                        .send_host(HostMessage::FileCancel { transfer_id })
                                    .await;
                                    let _ = link
                                        .send_host(HostMessage::Notice {
                                            level: aurora_common::proto::NoticeLevel::Error,
                                            text: format!("{name} 校验失败: {err}"),
                                        })
                                    .await;
                                }
                            }
                        }
                    }
                    ControlMessage::FileDigest {
                        transfer_id,
                        sha256,
                    } => {
                        let matches = incoming_upload
                            .as_ref()
                            .map(|transfer| transfer.transfer_id() == transfer_id)
                            .unwrap_or(false);
                        if matches {
                            let result = incoming_upload
                                .as_mut()
                                .expect("checked above")
                                .set_sha256(sha256);
                            if let Err(err) = result {
                                let name = incoming_upload
                                    .as_ref()
                                    .map(|transfer| transfer.name().to_string())
                                    .unwrap_or_else(|| "文件".into());
                                incoming_upload = None;
                                let _ = link
                                    .send_host(HostMessage::FileCancel { transfer_id })
                                .await;
                                let _ = link
                                    .send_host(HostMessage::Notice {
                                        level: aurora_common::proto::NoticeLevel::Warning,
                                        text: format!("{name} 摘要无效: {err}"),
                                    })
                                .await;
                            }
                        }
                    }
                    ControlMessage::FileCancel { transfer_id } => {
                        let matches = incoming_upload
                            .as_ref()
                            .map(|transfer| transfer.transfer_id() == transfer_id)
                            .unwrap_or(false);
                        if matches {
                            let transfer = incoming_upload.take().expect("checked above");
                            let name = transfer.name().to_string();
                            transfer.cancel();
                            let _ = link
                                .send_host(HostMessage::Notice {
                                    level: aurora_common::proto::NoticeLevel::Info,
                                    text: format!("文件上传已取消: {name}"),
                                })
                            .await;
                        }
                        if active_download
                            .as_ref()
                            .map(|file| file.offer().transfer_id == transfer_id)
                            .unwrap_or(false)
                        {
                            active_download = None;
                            info!(transfer_id, "file download cancelled by controller");
                        }
                    }
                    ControlMessage::Ping { sequence } => {
                        link.send_host(HostMessage::Pong { sequence }).await?;
                    }
                    ControlMessage::Bye => {
                        let _ = link
                            .send_host(HostMessage::Bye {
                                reason: "控制端已断开".into(),
                            })
                        .await;
                        return Ok(());
                    }
                    ControlMessage::Hello { .. } => {}
                }
            }
            event = recv_p2p_event(&mut p2p_events) => {
                match event {
                    Some(P2pHostEvent::Ready {
                        generation,
                        local,
                        remote,
                    }) => {
                        p2p.active = true;
                        p2p.generation = generation;
                        p2p.last_ack = Some(Instant::now());
                        link.send_host(HostMessage::P2pStatus {
                                generation,
                                active: true,
                                reason: String::new(),
                            })
                        .await?;
                        // 直连通道建立期间中继路径可能漏掉部分补丁；用完整关键帧重新同步控制端画布。
                        let _ = force_tx.send_replace(());
                        info!(generation, %local, %remote, "P2P data path active");
                    }
                    Some(P2pHostEvent::Stats(stats)) => {
                        p2p.stats = stats;
                        info!(
                            generation = p2p.generation,
                            p2p_frames_sent = p2p.frames_sent,
                            p2p_frames_dropped = p2p.frames_dropped,
                            relay_frames_sent = p2p.relay_frames_sent,
                            rect_frames_sent = p2p.rect_frames_sent,
                            p2p_app_frames = stats.frames_sent,
                            p2p_app_bytes = stats.bytes_sent,
                            p2p_udp_datagrams_sent = stats.udp_datagrams_sent,
                            p2p_udp_datagrams_received = stats.udp_datagrams_received,
                            "P2P data stats"
                        );
                    }
                    Some(P2pHostEvent::Failed(reason)) => {
                        fallback_host_p2p(link, &force_tx, &mut p2p, &reason).await?;
                    }
                    Some(P2pHostEvent::Ended(reason)) => {
                        fallback_host_p2p(link, &force_tx, &mut p2p, &reason).await?;
                    }
                    None => {
                        p2p_events = None;
                        if p2p.active || p2p.sender.is_some() {
                            fallback_host_p2p(link, &force_tx, &mut p2p, "P2P 数据通道已关闭")
                                .await?;
                        }
                    }
                }
            }
            _ = p2p_watchdog.tick() => {
                if p2p.active && p2p_ack_expired(p2p.last_ack, Instant::now()) {
                    fallback_host_p2p(link, &force_tx, &mut p2p, "P2P 数据通道 4 秒无确认")
                        .await?;
                }
            }
            _ = file_tick.tick(), if active_download.is_some()
                && link.control_tx.capacity() == HOST_CONTROL_QUEUE => {
                let mut file = active_download.take().expect("guard checked");
                let transfer_id = file.offer().transfer_id;
                let mut finished = false;
                let mut failed: Option<String> = None;
                for _ in 0..TRANSFER_CHUNKS_PER_TICK {
                    match file.next_chunk() {
                        Ok(Some((offset, data))) => {
                            if let Err(err) = link
                                .send_host(HostMessage::FileChunk {
                                    transfer_id,
                                    offset,
                                    data,
                                })
                            .await
                            {
                                failed = Some(err.to_string());
                                break;
                            }
                        }
                        Ok(None) => {
                            let Some(digest) = file.digest() else {
                                failed = Some("文件摘要未能生成".into());
                                break;
                            };
                            if let Err(err) = link
                                .send_host(HostMessage::FileDigest {
                                    transfer_id,
                                    sha256: digest,
                                })
                            .await
                            {
                                failed = Some(err.to_string());
                                break;
                            }
                            match link
                                .send_host(HostMessage::FileComplete { transfer_id })
                            .await
                            {
                                Ok(()) => finished = true,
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
                    warn!(transfer_id, %error, "file download failed");
                    let _ = link
                        .send_host(HostMessage::FileCancel { transfer_id })
                    .await;
                } else if finished {
                    info!(transfer_id, "file download finished");
                } else {
                    active_download = Some(file);
                }
            }
            _ = liveness.tick() => {
                if last_control.elapsed() > CONTROL_HEARTBEAT_TIMEOUT {
                    return Err(anyhow!("控制端心跳超时：30 秒未收到控制消息"));
                }
            }
            clipboard_event = clipboard.recv(), if clipboard.is_enabled() => {
                match clipboard_event {
                    Some(ClipboardEvent::Text(text)) => {
                        link.send_host(HostMessage::ClipboardText { text }).await?;
                    }
                    Some(ClipboardEvent::Image(image)) => {
                        match image_chunks(&image.png) {
                            Ok(chunks) => {
                                let total_len = image.png.len() as u32;
                                for (offset, data) in chunks {
                                    link.send_host(HostMessage::ClipboardImage {
                                        width: image.width,
                                        height: image.height,
                                        total_len,
                                        offset,
                                        data,
                                    })
                                    .await?;
                                }
                                debug!(
                                    width = image.width,
                                    height = image.height,
                                    "clipboard image sent"
                                );
                            }
                            Err(error) => warn!(%error, "clipboard image skipped"),
                        }
                    }
                    None => clipboard.shutdown(),
                }
            }
        }
    }
}

fn effective_quality(
    preferred: &QualityUpdate,
    adaptive: &crate::service::host::adaptive_video_service::AdaptiveVideo,
) -> QualityUpdate {
    adaptive.settings(preferred)
}

fn apply_quality(state: &mut SharedState, update: QualityUpdate) {
    // 忽略控制端下发的质量与分辨率：全链路固定原画质。
    state.quality.quality = 95;
    state.quality.max_width = 7680;
    state.quality.target_fps = update.target_fps.clamp(30, MAX_TARGET_FPS);
    if let Some(id) = update.monitor_id {
        if let Some(target) = state.targets.iter().find(|target| target.monitor.id == id) {
            state.target = target.clone();
            state.quality.monitor_id = Some(id);
        } else {
            warn!(monitor_id = id, "quality update rejected: unknown monitor");
        }
    }
}

/// 本轮采集节拍被唤醒的原因。
#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureWake {
    Timer,
    Input,
    Keyframe,
    Settings,
    Codec,
    Cursor,
    SecureDesktop,
}

/// 采集阶段：按目标帧率节拍抓取显示器像素，并将有变化的帧交给编码阶段。
/// 单槽编码队列采用背压而非覆盖已有任务：编码器忙碌期间直接跳过采集节拍且不推进
/// 差分基线，因此所有脏区域都会合并进下一个编码补丁，既保证画布正确，又不会把每次
/// 丢弃都升级为整帧编码。
///
/// 像素完全相同的采集帧会直接跳过缩放与分块差分。有变化的帧仅缩放一次至投递尺寸，
/// 并与上一张已投递画布按分块网格差分：较小的脏矩形作为局部更新发送，其余区域保留
/// 在控制端的持久画布上。完整关键帧用于重新同步整张画布。
fn capture_stage(
    initial_monitor_id: u32,
    shared_capture: Arc<SharedCapture>,
    mut codec: watch::Receiver<Codec>,
    mut settings: watch::Receiver<QualityUpdate>,
    mut nudge: watch::Receiver<()>,
    mut force_full: watch::Receiver<()>,
    mut secure: watch::Receiver<bool>,
    events: mpsc::Sender<CaptureEvent>,
    cursor_events: mpsc::Sender<CursorEvent>,
    pending: mpsc::Sender<PendingEncode>,
    delivery_gate: Arc<Semaphore>,
    overlay_cursor: bool,
    cursor_meta: bool,
    shapes: Arc<parking_lot::Mutex<HashMap<u64, crate::infrastructure::system::host_cursor::CursorShapeData>>>,
    h264_in_flight: Arc<AtomicUsize>,
) {
    let mut source = match CaptureCache::new() {
        Ok(source) => source,
        Err(err) => {
            let _ = events.try_send(CaptureEvent::Error(err.to_string()));
            return;
        }
    };
    let frame_notify = Arc::new(tokio::sync::Notify::new());
    source.set_frame_notify(frame_notify.clone());
    let runtime = tokio::runtime::Handle::current();
    let mut cursor_cache = crate::infrastructure::system::host_cursor::CursorGeometryCache::default();
    let mut last_shape_hash: Option<u64> = None;
    let mut last_cursor: Option<(i32, i32, bool, u64)> = None;
    let mut last_cursor_change = Instant::now();
    let mut prev_raw: Option<Arc<CapturedPixels>> = None;
    let mut prev_delivery_size: Option<(u32, u32)> = None;
    let mut last_codec: Option<Codec> = None;
    let mut monitor_id = initial_monitor_id;
    let mut partials_since_full: u32 = 0;
    let mut idle_ticks: u32 = 0;
    let mut deferred_full = false;
    let mut was_secure = false;
    let mut h264_flush_left: usize = 0;
    let mut last_capture_at: Option<tokio::time::Instant> = None;
    let mut next_slot = Some(tokio::time::Instant::now());
    let mut next_cursor = cursor_meta.then(|| tokio::time::Instant::now() + CURSOR_ACTIVE_INTERVAL);
    loop {
        let wake = runtime.block_on(async {
            tokio::select! {
                biased;
                changed = codec.changed() => changed.ok().map(|()| CaptureWake::Codec),
                changed = settings.changed() => changed.ok().map(|()| CaptureWake::Settings),
                changed = force_full.changed() => changed.ok().map(|()| CaptureWake::Keyframe),
                changed = nudge.changed() => changed.ok().map(|()| CaptureWake::Input),
                changed = secure.changed() => changed.ok().map(|()| CaptureWake::SecureDesktop),
                _ = events.closed() => return None,
                _ = frame_notify.notified() => Some(CaptureWake::Timer),
                _ = async {
                    match next_cursor {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => Some(CaptureWake::Cursor),
                _ = async {
                    match next_slot {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => Some(CaptureWake::Timer),
            }
        });
        let Some(wake) = wake else {
            return;
        };
        if *secure.borrow_and_update() {
            // 普通用户会话采集路径无法读取 Winlogon。此标志置位期间由 stream_loop
            // 的 LocalSystem 辅助进程负责画面与输入投递；同时释放持续采集器，以便解锁后
            // 重建干净的新会话而非停留在冻结画面。
            if !was_secure {
                was_secure = true;
                source.reset_recorder();
            }
            next_slot = Some(tokio::time::Instant::now() + Duration::from_millis(250));
            if cursor_meta {
                next_cursor = Some(tokio::time::Instant::now() + Duration::from_millis(250));
            }
            continue;
        }
        if was_secure {
            was_secure = false;
            source.reset_recorder();
            source.mark_desktop_transition();
            shared_capture.clear();
            prev_raw = None;
            prev_delivery_size = None;
            partials_since_full = 0;
            idle_ticks = 0;
            deferred_full = true;
            h264_flush_left = 0;
            last_shape_hash = None;
            last_cursor = None;
        }
        let codec = *codec.borrow_and_update();
        let codec_changed = last_codec.replace(codec) != Some(codec);
        if codec != Codec::H264 {
            h264_flush_left = 0;
        }
        let quality = settings.borrow_and_update().clone();
        let requested = quality.monitor_id.unwrap_or(initial_monitor_id);
        if requested != monitor_id {
            monitor_id = requested;
            prev_raw = None;
            prev_delivery_size = None;
            partials_since_full = 0;
            idle_ticks = 0;
            h264_flush_left = 0;
            last_shape_hash = None;
            last_cursor = None;
        }
        let capped_fps = quality.target_fps.clamp(1, MAX_TARGET_FPS);
        source.set_target_fps(capped_fps);
        let interval = Duration::from_secs_f64(1.0 / f64::from(capped_fps));
        let now = tokio::time::Instant::now();
        // 事件驱动采集：新帧到达或输入唤醒时若已满足最小帧间隔则立即采集，
        // 否则把 `next_slot` 排到 `last_capture_at + interval`，避免超过目标帧率（上限 120 FPS）。
        if matches!(wake, CaptureWake::Timer | CaptureWake::Input) {
            if let Some(last) = last_capture_at {
                let due = last + interval;
                if now < due {
                    next_slot = Some(due);
                    continue;
                }
            }
        }
        // 始终按目标帧率节拍采样，不做空闲降频：画面动作与输入唤醒最多延迟
        // 一帧间隔即可被捕捉；静止画面仍由差分跳过编码，保持零视频流量。
        let paced = interval;
        let tick_start = now;
        let event_driven_idle = source.is_event_driven(monitor_id)
            && prev_raw.is_some()
            && !deferred_full
            && h264_flush_left == 0
            && !source.has_pending_frame(monitor_id);
        if !matches!(wake, CaptureWake::Cursor) {
            next_slot = Some(
                tick_start
                    + if event_driven_idle {
                        CAPTURE_IDLE_WATCHDOG
                    } else {
                        paced
                    },
            );
        }
        if matches!(wake, CaptureWake::Input) {
            last_cursor_change = Instant::now();
        }
        if cursor_meta {
            let cursor_interval = if last_cursor_change.elapsed() >= CURSOR_IDLE_AFTER {
                CURSOR_IDLE_INTERVAL
            } else {
                CURSOR_ACTIVE_INTERVAL
            };
            next_cursor = Some(tokio::time::Instant::now() + cursor_interval);
        }
        if matches!(wake, CaptureWake::Cursor) {
            if let Some((origin_x, origin_y)) = source.origin(monitor_id) {
                if let Some(cursor) = crate::infrastructure::system::host_cursor::sample(origin_x, origin_y, &mut cursor_cache) {
                    if emit_cursor_update(
                        &cursor_events,
                        &shapes,
                        monitor_id,
                        cursor,
                        &mut last_shape_hash,
                        &mut last_cursor,
                    ) {
                        last_cursor_change = Instant::now();
                        next_cursor = Some(tokio::time::Instant::now() + CURSOR_ACTIVE_INTERVAL);
                    }
                }
            }
            continue;
        }
        last_capture_at = Some(tick_start);
        let started = Instant::now();
        let prefer_nv12 = codec == Codec::H264 && !overlay_cursor;
        let captured = shared_capture.sample_ex(
            &mut source,
            &mut cursor_cache,
            monitor_id,
            overlay_cursor,
            prefer_nv12,
        );
        let capture_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let (sample, cursor) = match captured {
            Ok(pair) => pair,
            Err(err) => {
                let _ = events.try_send(CaptureEvent::Error(err.to_string()));
                continue;
            }
        };
        if cursor_meta {
            if let Some(cursor) = cursor {
                if emit_cursor_update(
                    &cursor_events,
                    &shapes,
                    monitor_id,
                    cursor,
                    &mut last_shape_hash,
                    &mut last_cursor,
                ) {
                    last_cursor_change = Instant::now();
                }
            }
        }
        // 只有编码切换与监控器切换需要整帧重同步；帧率档位调整不再触发。
        let keyframe_requested = partials_since_full >= KEYFRAME_MAX_PARTIALS
            || deferred_full
            || codec_changed
            || matches!(wake, CaptureWake::Keyframe | CaptureWake::Codec);
        let (full_width, full_height) = sample.pixels.dimensions();
        let (delivery_width, delivery_height) =
            delivery_size(full_width, full_height, quality.max_width);
        let canvas_changed = prev_delivery_size
            .is_none_or(|(width, height)| width != delivery_width || height != delivery_height);
        let full_frame = codec == Codec::H264 || keyframe_requested || canvas_changed;
        let produce_probe = !keyframe_requested && !canvas_changed;
        let pixels_unchanged = prev_raw
            .as_ref()
            .is_some_and(|previous| previous.pixels.ptr_eq(&sample.pixels));
        let mut h264_flush = false;
        if codec == Codec::H264 && pixels_unchanged && !keyframe_requested && !canvas_changed {
            if h264_flush_left > 0 {
                h264_flush = true;
            } else {
                continue;
            }
        }
        // 静止屏幕节拍：一旦某个 tick 未检测到变化，仅每 IDLE_DIFF_EVERY_N 个
        // 定时器 tick 执行一次差分。跳过期间不推进上一帧参考，因此期间发生的画面
        // 变动仍会在下一次差分时被捕获。
        let skip_diff = !full_frame
            && idle_ticks > 0
            && idle_ticks % IDLE_DIFF_EVERY_N != 0
            && matches!(wake, CaptureWake::Timer);
        let previous = prev_raw.as_ref().cloned();
        // H.264 无需包围盒坐标，直接短路比较原始字节即可在微秒级检测变化
        //（NV12 体积仅为 RGBA 的 37.5%，对比速度更快）。
        let mut h264_has_change = false;
        let full_dirty = if skip_diff || h264_flush {
            None
        } else if codec == Codec::H264 {
            h264_has_change = match previous.as_ref() {
                Some(previous) if !previous.pixels.ptr_eq(&sample.pixels) => {
                    !previous.pixels.bytes_eq(&sample.pixels)
                }
                _ => false,
            };
            None
        } else {
            match (
                previous.as_ref().and_then(|p| p.pixels.as_rgba()),
                sample.pixels.as_rgba(),
            ) {
                (Some(prev_rgba), Some(curr_rgba)) if !Arc::ptr_eq(prev_rgba, curr_rgba) => {
                    changed_region(Some(prev_rgba), curr_rgba)
                }
                _ => None,
            }
        };
        // H.264 无法携带 JPEG 式的局部矩形，但也无需为静止桌面发送新的 IDR。
        // 即便每个像素完全一致，采集后端也可能返回新的 Arc，因此仅靠上方指针比较不够；
        // 这里使用快速字节比较跳过静止帧。
        if codec == Codec::H264
            && previous.is_some()
            && !keyframe_requested
            && !canvas_changed
            && !h264_has_change
        {
            if h264_flush_left > 0 {
                h264_flush = true;
            } else {
                continue;
            }
        }
        if full_dirty.is_some() || h264_has_change || !matches!(wake, CaptureWake::Timer) {
            idle_ticks = 0;
        } else if !full_frame {
            idle_ticks = idle_ticks.saturating_add(1);
        }
        let (delivery, rect) = if full_frame {
            (sample.delivery(quality.max_width), None)
        } else {
            match full_dirty {
                None => {
                    let size_changed = previous.as_ref().is_some_and(|previous| {
                        previous.pixels.dimensions() != sample.pixels.dimensions()
                    });
                    if previous.is_none() || size_changed {
                        (sample.delivery(quality.max_width), None)
                    } else {
                        continue;
                    }
                }
                Some(full_rect) => {
                    let delivery_rect = map_rect_to_delivery(
                        full_rect,
                        full_width,
                        full_height,
                        delivery_width,
                        delivery_height,
                    );
                    if !rect_is_worth_encoding(delivery_width, delivery_height, delivery_rect) {
                        (sample.delivery(quality.max_width), None)
                    } else if let Some(rgba) = sample.pixels.as_rgba() {
                        let (patch, patch_rect) = downscale_region(
                            rgba,
                            full_rect,
                            delivery_width,
                            delivery_height,
                        );
                        (CapturedImage::Rgba(Arc::new(patch)), Some(patch_rect))
                    } else {
                        (sample.delivery(quality.max_width), None)
                    }
                }
            }
        };
        // 两种编码如今在网络写入器中都使用有界 FIFO。限制可在写入器前方预先编码的帧数，
        // 避免慢链路下被控端把时间耗在注定被丢弃的 4K 关键帧上。JPEG 局部补丁还依赖
        // 有序投递来维护共享差分基线；许可会持有到对应批次完成写入。
        let delivery_permit = match delivery_gate.clone().try_acquire_owned() {
            Ok(permit) => Some(permit),
            Err(TryAcquireError::NoPermits) => {
                if matches!(wake, CaptureWake::Keyframe | CaptureWake::Codec) {
                    deferred_full = true;
                }
                continue;
            }
            Err(TryAcquireError::Closed) => return,
        };
        let pending_permit = match pending.try_reserve() {
            Ok(permit) => permit,
            Err(mpsc::error::TrySendError::Full(())) => {
                if matches!(wake, CaptureWake::Keyframe | CaptureWake::Codec) {
                    deferred_full = true;
                }
                continue;
            }
            Err(mpsc::error::TrySendError::Closed(())) => return,
        };
        pending_permit.send(PendingEncode {
            monitor_id,
            timestamp_ms: sample.timestamp_ms,
            pixels: delivery.clone(),
            codec,
            quality: quality.clone(),
            capture_ms,
            rect,
            produce_probe: produce_probe && !h264_flush,
            delivery_permit,
            force_keyframe: !h264_flush && (keyframe_requested || canvas_changed),
            bypass_cache: h264_flush,
        });
        if codec == Codec::H264 {
            if h264_flush {
                h264_flush_left = h264_flush_left.saturating_sub(1);
            } else {
                h264_flush_left = h264_in_flight.load(Ordering::Relaxed);
            }
        }
        prev_raw = Some(sample);
        deferred_full = false;
        prev_delivery_size = Some((delivery_width, delivery_height));
        partials_since_full = if rect.is_some() {
            partials_since_full.saturating_add(1)
        } else {
            0
        };
        // 超出时间槽的采集轮次否则会立即唤醒（`tick_start + paced` 已在过去）
        // 并忙等空转；这里为下一轮留出最小间隔。
        if next_slot.is_some_and(|at| at <= tokio::time::Instant::now()) {
            next_slot = Some(tokio::time::Instant::now() + Duration::from_millis(1));
        }
    }
}

fn emit_cursor_update(
    events: &mpsc::Sender<CursorEvent>,
    shapes: &parking_lot::Mutex<HashMap<u64, crate::infrastructure::system::host_cursor::CursorShapeData>>,
    monitor_id: u32,
    cursor: crate::infrastructure::system::host_cursor::CursorSample,
    last_shape_hash: &mut Option<u64>,
    last_cursor: &mut Option<(i32, i32, bool, u64)>,
) -> bool {
    let hash = cursor.hash();
    let mut changed = false;
    if *last_shape_hash != Some(hash) {
        if let Some(shape) = crate::infrastructure::system::host_cursor::render(&cursor) {
            shapes.lock().insert(shape.hash, shape.clone());
            let _ = events.try_send(CursorEvent::Shape(shape));
        }
        *last_shape_hash = Some(hash);
        changed = true;
    }
    let position = (cursor.x, cursor.y, cursor.visible, hash);
    if *last_cursor != Some(position)
        && events
            .try_send(CursorEvent::Pos(CursorPosUpdate {
                monitor_id,
                x: cursor.x,
                y: cursor.y,
                visible: cursor.visible,
                hash,
            }))
            .is_ok()
    {
        *last_cursor = Some(position);
        changed = true;
    }
    changed
}

/// 编码阶段：对下一帧待编码采集数据执行编码并遵守背压许可推入会话循环。
/// 采集阶段已将局部更新裁剪为目标矩形，因此编码器只需压缩控制端缺失的像素。
fn encode_stage(
    mut pending: mpsc::Receiver<PendingEncode>,
    events: mpsc::Sender<CaptureEvent>,
    codec: &watch::Sender<Codec>,
    gpu: &crate::service::host::adaptive_video_service::GpuEncoders,
    client_h264: bool,
    jpeg_requested: &AtomicBool,
    h264_in_flight: &AtomicUsize,
) {
    let runtime = tokio::runtime::Handle::current();
    while let Some(job) = runtime.block_on(pending.recv()) {
        let outcome = encode_job(job, codec, gpu, client_h264, jpeg_requested, h264_in_flight)
            .map_err(|error| error.to_string());
        match runtime.block_on(events.reserve()) {
            Ok(permit) => match outcome {
                Ok(frame) => permit.send(CaptureEvent::Frame(frame)),
                Err(err) => permit.send(CaptureEvent::Error(err)),
            },
            Err(_) => return,
        }
    }
}

fn encode_job(
    job: PendingEncode,
    selected: &watch::Sender<Codec>,
    gpu: &crate::service::host::adaptive_video_service::GpuEncoders,
    client_h264: bool,
    jpeg_requested: &AtomicBool,
    h264_in_flight: &AtomicUsize,
) -> Result<CapturedFrame> {
    let started = Instant::now();
    let rect = job.rect;
    let mut recovery_attempted = false;
    let mut hardware = if job.codec == Codec::H264 && *selected.borrow() == Codec::H264 {
        match gpu.encode(
            job.pixels.clone(),
            job.quality.quality,
            job.force_keyframe,
            job.bypass_cache,
        ) {
            Ok(hardware) => Some(hardware),
            Err(error) => {
                tracing::warn!(%error, "hardware encoding unavailable; switching to JPEG");
                h264_in_flight.store(0, Ordering::Relaxed);
                select_codec(selected, Codec::Jpeg);
                None
            }
        }
    } else if client_h264
        && job.rect.is_none()
        && gpu.available()
        && !jpeg_requested.load(Ordering::Relaxed)
    {
        recovery_attempted = true;
        // 自愈探测：编码故障降级到 JPEG 后，用整帧重试同一硬件槽位
        //（槽位自带 15 秒重试间隔）。成功即切回 H.264，失败继续 JPEG。
        match gpu.encode(job.pixels.clone(), job.quality.quality, true, true) {
            Ok(hardware) => Some(hardware),
            Err(_) => None,
        }
    } else {
        None
    };
    // 阻塞硬件编码运行期间可能收到 JPEG 请求。控制端因无法解码 H.264 而显式
    // 要求切换为 JPEG，因此丢弃硬件编码结果并将编码保持为 JPEG。
    if hardware.is_some() && jpeg_requested.load(Ordering::Relaxed) {
        hardware = None;
        h264_in_flight.store(0, Ordering::Relaxed);
        select_codec(selected, Codec::Jpeg);
    } else if let Some(hw) = hardware.as_ref() {
        h264_in_flight.store(hw.in_flight, Ordering::Relaxed);
        if recovery_attempted {
            tracing::info!("hardware encoder recovered; returning to H.264");
        }
        select_codec(selected, Codec::H264);
    } else {
        h264_in_flight.store(0, Ordering::Relaxed);
    }
    let steady_state = hardware.as_ref().is_none_or(|hw| !hw.fresh);
    let (codec, width, height, data, is_keyframe) = match hardware {
        Some(hw) => (Codec::H264, hw.width, hw.height, hw.data, hw.is_keyframe),
        None => {
            let rgba = job.pixels.to_rgba()?;
            let data = Arc::new(encode_raw_jpeg(&rgba, job.quality.quality)?);
            (
                Codec::Jpeg,
                rgba.width(),
                rgba.height(),
                data,
                rect.is_none(),
            )
        }
    };
    Ok(CapturedFrame {
        monitor_id: job.monitor_id,
        timestamp_ms: job.timestamp_ms,
        width,
        height,
        data,
        codec,
        capture_ms: job.capture_ms,
        encode_ms: if steady_state {
            started.elapsed().as_millis().max(1) as u64
        } else {
            0
        },
        produce_probe: job.produce_probe && !recovery_attempted && codec == job.codec,
        rect,
        delivery_permit: job.delivery_permit,
        sensitive: false,
        is_keyframe,
    })
}

fn select_codec(selected: &watch::Sender<Codec>, codec: Codec) {
    selected.send_if_modified(|current| {
        if *current == codec {
            false
        } else {
            *current = codec;
            true
        }
    });
}

async fn send_frame(
    link: &HostLink,
    force_full: &watch::Sender<()>,
    p2p: &mut HostP2p,
    seq: u64,
    mut frame: CapturedFrame,
    plain_video: bool,
) -> Result<bool> {
    if frame.sensitive {
        // 锁屏/UAC 像素可能包含密码字符，必须绕过明文视频优化及任何 P2P 视频队列；
        // 但仍走可丢弃的 frame_tx（标记 force_sealed=true），绝不塞满 control_tx 阻塞输入与退出通知。
        let batch = FrameBatch {
            messages: frame_chunks(seq, p2p.generation, &frame, false)?,
            force_sealed: true,
            permit: None,
        };
        return link.queue_frame(batch);
    }
    let is_rect = frame.rect.is_some();
    let mut delivery_permit = frame.delivery_permit.take();
    if p2p.active {
        if let Some(sender) = p2p.sender.as_ref() {
            let batch = FrameBatch {
                messages: frame_chunks(seq, p2p.generation, &frame, plain_video)?,
                force_sealed: false,
                permit: delivery_permit.take(),
            };
            match sender.tx.try_send(batch) {
                Ok(()) => {
                    p2p.frames_sent = p2p.frames_sent.saturating_add(1);
                    p2p.rect_frames_sent = p2p.rect_frames_sent.saturating_add(u64::from(is_rect));
                    return Ok(false);
                }
                Err(mpsc::error::TrySendError::Full(batch)) => {
                    // 直接丢弃当前帧而非积压陈旧的有序队列。JPEG 局部帧会触发关键帧重同步。
                    drop(batch);
                    p2p.frames_dropped = p2p.frames_dropped.saturating_add(1);
                    return Ok(true);
                }
                Err(mpsc::error::TrySendError::Closed(batch)) => {
                    // P2P 接收端已关闭，队列中尚未发送的批次随任务一并丢失；回退关键帧会恢复画布。
                    drop(batch);
                    fallback_host_p2p(link, force_full, p2p, "P2P 发送队列已关闭").await?;
                }
            }
        } else {
            fallback_host_p2p(link, force_full, p2p, "P2P 发送任务已结束").await?;
        }
    }
    let batch = FrameBatch {
        messages: frame_chunks(seq, p2p.generation, &frame, plain_video)?,
        force_sealed: false,
        permit: delivery_permit,
    };
    let replaced = link.queue_frame(batch)?;
    p2p.frames_dropped = p2p.frames_dropped.saturating_add(u64::from(replaced));
    p2p.relay_frames_sent = p2p.relay_frames_sent.saturating_add(u64::from(!replaced));
    p2p.rect_frames_sent = p2p
        .rect_frames_sent
        .saturating_add(u64::from(is_rect && !replaced));
    Ok(replaced)
}

/// 更新丢帧重同步标志，返回本次是否需要立即触发 `maybe_force_full`。
fn update_resync_state(pending_resync: &mut bool, replaced: bool, full_keyframe: bool) -> bool {
    if replaced {
        *pending_resync = true;
        true
    } else {
        if full_keyframe {
            *pending_resync = false;
        }
        false
    }
}

/// 触发采集阶段进行一次完整关键帧重同步，并做限频，避免拥塞链路让每次采集都变成整帧编码。
fn maybe_force_full(force_full: &watch::Sender<()>, last: &mut Option<Instant>) {
    if last.is_none_or(|at| at.elapsed() >= Duration::from_millis(500)) {
        force_full.send_replace(());
        *last = Some(Instant::now());
    }
}

fn p2p_ack_expired(last_ack: Option<Instant>, now: Instant) -> bool {
    last_ack
        .map(|at| now.saturating_duration_since(at) > P2P_ACK_TIMEOUT)
        .unwrap_or(true)
}

fn frame_chunks(
    seq: u64,
    generation: u32,
    frame: &CapturedFrame,
    plain_video: bool,
) -> Result<Vec<HostMessage>> {
    let data = &frame.data;
    let total = u32::try_from(data.len()).context("帧过大")?;
    let chunk_size = if plain_video && !frame.sensitive {
        MAX_PLAIN_FRAME_CHUNK
    } else {
        MAX_FRAME_CHUNK
    };
    let mut offset = 0_usize;
    let mut chunks = Vec::new();
    while offset < data.len() {
        let end = (offset + chunk_size).min(data.len());
        let data = data[offset..end].to_vec();
        chunks.push(match frame.rect {
            None => HostMessage::FrameChunk {
                seq,
                generation,
                monitor_id: frame.monitor_id,
                codec: frame.codec,
                width: frame.width,
                height: frame.height,
                timestamp_ms: frame.timestamp_ms,
                keyframe: frame.is_keyframe,
                total_len: total,
                offset: offset as u32,
                data,
            },
            Some(rect) => HostMessage::FrameRect {
                seq,
                generation,
                monitor_id: frame.monitor_id,
                codec: frame.codec,
                frame_width: rect.frame_width,
                frame_height: rect.frame_height,
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
                timestamp_ms: frame.timestamp_ms,
                keyframe: false,
                total_len: total,
                offset: offset as u32,
                data,
            },
        });
        offset = end;
    }
    Ok(chunks)
}

async fn send_host(
    session: &mut SecureSession,
    wire: &mut HostWire,
    message: &HostMessage,
) -> Result<()> {
    let plain = encode_host(message)?;
    let sealed = session.seal(&plain)?;
    wire.send_payload(sealed).await
}

async fn recv_control(session: &mut SecureSession, wire: &mut HostWire) -> Result<ControlMessage> {
    let payload = wire.recv_payload().await?;
    let plain = session
        .open(&payload)
        .map_err(|_| anyhow!("客户端消息解密失败"))?;
    decode_control(&plain).map_err(Into::into)
}

async fn connect(url: &str) -> Result<(Ws, RelayChoice)> {
    let ws_url = websocket_url(url)?;
    let (request, endpoint) =
        RelayEndpoint::from_url(&ws_url).with_context(|| format!("无效的中继地址: {ws_url}"))?;
    let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(aurora_common::proto::MAX_WS_MESSAGE))
        .max_frame_size(Some(aurora_common::proto::MAX_WS_MESSAGE))
        .read_buffer_size(1024 * 1024)
        .write_buffer_size(512 * 1024)
        .max_write_buffer_size(16 * 1024 * 1024);
    let (ws, choice) = connect_evaluated(
        &endpoint,
        Some(config),
        request,
        CONNECT_TIMEOUT,
        Some(relay_preferences()),
    )
    .await?;
    let _ = ws.get_ref().get_ref().set_nodelay(true);
    info!(
        family = %choice.family.as_str(),
        remote = %choice.remote,
        rtt_ms = ?choice.rtt_ms,
        alt_rtt_ms = ?choice.alternative_rtt_ms,
        reason = %choice.reason,
        "relay route chosen",
    );
    Ok((ws, choice))
}

fn websocket_url(input: &str) -> Result<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        bail!("中继地址不能为空");
    }
    let base = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        trimmed.to_string()
    } else {
        // 裸地址：直接填服务端 IP/域名（可带端口），不带端口时补默认 8765。
        // 裸 IPv6 字面量（如 `::1`）需要补方括号才能成为合法 authority。
        let bare = if trimmed.starts_with('[') && trimmed.ends_with(']') {
            format!("{trimmed}:{}", aurora_common::proto::DEFAULT_PORT)
        } else if trimmed.parse::<std::net::Ipv6Addr>().is_ok() {
            format!("[{trimmed}]:{}", aurora_common::proto::DEFAULT_PORT)
        } else if trimmed.contains(':') {
            trimmed.to_string()
        } else {
            format!("{trimmed}:{}", aurora_common::proto::DEFAULT_PORT)
        };
        format!("ws://{bare}")
    };
    let mut url = base.trim_end_matches('/').to_string();
    if !url.contains("/ws") {
        url.push_str("/ws");
    }
    Ok(url)
}

async fn send_relay(ws: &mut Ws, message: &RelayClientMessage) -> Result<()> {
    ws.send(Message::text(serde_json::to_string(message)?))
        .await?;
    Ok(())
}

async fn wait_created(ws: &mut Ws) -> Result<Result<(), RelayError>> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let message = tokio::time::timeout_at(deadline, next_relay(ws))
            .await
            .map_err(|_| anyhow!("创建房间超时"))??;
        match message {
            RelayServerMessage::Created { .. } => return Ok(Ok(())),
            RelayServerMessage::Error { error } => return Ok(Err(error)),
            _ => {}
        }
    }
}

async fn wait_peer(wire: &mut HostWire, supervisor: bool) -> Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(ROOM_LIFETIME_SECS);
    let mut last_inbound = tokio::time::Instant::now();
    let mut heartbeat = tokio::time::interval(RELAY_HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    loop {
        tokio::select! {
            message = wire.recv_event() => {
                last_inbound = tokio::time::Instant::now();
                match message? {
                    RelayServerMessage::PeerJoined if !supervisor => return Ok(()),
                    RelayServerMessage::PeerLeft => bail!("控制端已离开"),
                    RelayServerMessage::Error { error } => bail!("中继错误: {error:?}"),
                    _ => {}
                }
            }
            _ = heartbeat.tick() => {
                tokio::time::timeout(CONTROL_HEARTBEAT_INTERVAL, wire.send_ping())
                    .await.context("发送中继心跳超时")??;
            }
            _ = tokio::time::sleep_until(last_inbound + RELAY_HEARTBEAT_TIMEOUT) => {
                bail!("等待控制端时中继心跳超时");
            }
            _ = tokio::time::sleep_until(deadline) => {
                bail!("等待控制端超时");
            }
        }
    }
}

async fn next_relay(ws: &mut Ws) -> Result<RelayServerMessage> {
    loop {
        let message = ws.next().await.ok_or_else(|| anyhow!("中继连接已关闭"))??;
        match message {
            Message::Text(text) => {
                return serde_json::from_str(text.as_str()).context("中继消息格式错误")
            }
            Message::Binary(data) => {
                if data.len() > aurora_common::proto::MAX_WS_MESSAGE {
                    bail!("中继消息过大");
                }
                return Ok(RelayServerMessage::Payload {
                    data: data.to_vec(),
                });
            }
            Message::Ping(data) => {
                ws.send(Message::Pong(data)).await?;
            }
            Message::Pong(_) => {}
            Message::Close(_) => bail!("中继连接关闭"),
            Message::Frame(_) => {}
        }
    }
}

struct HostWire {
    ws: Ws,
}

impl HostWire {
    async fn send_ping(&mut self) -> Result<()> {
        let text = serde_json::to_string(&RelayClientMessage::Ping)?;
        self.ws.send(Message::text(text)).await?;
        Ok(())
    }

    async fn send_payload(&mut self, data: Vec<u8>) -> Result<()> {
        if data.len() > aurora_common::proto::MAX_WS_MESSAGE {
            bail!("中继消息过大");
        }
        self.ws.send(Message::Binary(Bytes::from(data))).await?;
        Ok(())
    }

    async fn recv_event(&mut self) -> Result<RelayServerMessage> {
        next_relay(&mut self.ws).await
    }

    async fn recv_payload(&mut self) -> Result<Vec<u8>> {
        loop {
            match next_relay(&mut self.ws).await? {
                RelayServerMessage::Payload { data } => return Ok(data),
                RelayServerMessage::PeerLeft => bail!("控制端已离开"),
                RelayServerMessage::Error { error } => bail!("中继错误: {error:?}"),
                _ => {}
            }
        }
    }
}

enum HostOutbound {
    Message(HostMessage),
    /// 即使会话对普通帧协商了明文视频，也必须经由 Noise 加密的视频消息。
    SealedVideo(HostMessage),
    Raw(Message),
}

/// 握手后带有独立网络写入器的中继链路。
///
/// 控制消息、光标更新与帧批次共享同一 Noise 传输状态，但使用各自独立的队列。
/// 写入器按序封装消息并在 await 套接字前释放会话锁，因此输入处理绝不会等待整帧
/// 刷盘。协商启用明文视频时，视频类消息会完全绕过 Noise，且每条 host->controller
/// 载荷都会携带 1 字节线路标签。
struct HostLink {
    session: Arc<Mutex<SecureSession>>,
    control_tx: mpsc::Sender<HostOutbound>,
    frame_tx: mpsc::Sender<FrameBatch>,
    cursor_tx: latest::Sender<Vec<HostMessage>>,
    delivery_stats: Arc<Mutex<DeliveryStats>>,
    incoming: WsStream,
    writer: tokio::task::JoinHandle<()>,
}

/// 最近一次已完成的帧批次写入耗时。由产生帧的同一线程采样给自适应控制器，
/// 避免额外启动线程或任务。
#[derive(Default)]
struct DeliveryStats {
    sequence: u64,
    consumed_sequence: u64,
    last: Option<(Instant, u64)>,
}

impl DeliveryStats {
    fn record(&mut self, elapsed: Duration) {
        self.sequence = self.sequence.wrapping_add(1);
        self.last = Some((
            Instant::now(),
            elapsed.as_millis().min(u64::MAX as u128) as u64,
        ));
    }

    /// 每个已完成的批次最多消费一次。若在整个新鲜度窗口内反复保留同一条慢样本，
    /// 单次中继卡顿就会连续拉低多个自适应档位。
    fn take_slow(&mut self, now: Instant, frames_per_second: u32) -> bool {
        if self.sequence == self.consumed_sequence {
            return false;
        }
        self.consumed_sequence = self.sequence;
        let Some((written_at, elapsed_ms)) = self.last else {
            return false;
        };
        now.duration_since(written_at) <= Duration::from_secs(2)
            && elapsed_ms.saturating_mul(u64::from(frames_per_second.max(1)))
                >= DELIVERY_SLOW_BUDGET
    }
}

impl HostLink {
    fn new(wire: HostWire, session: SecureSession, plain_video: bool) -> Self {
        let (sink, incoming) = wire.ws.split();
        let session = Arc::new(Mutex::new(session));
        let (control_tx, control_rx) = mpsc::channel(HOST_CONTROL_QUEUE);
        let (frame_tx, frame_rx) = mpsc::channel(VIDEO_QUEUE_DEPTH);
        let (cursor_tx, cursor_rx) = latest::channel();
        let delivery_stats = Arc::new(Mutex::new(DeliveryStats::default()));
        let writer = spawn_host_writer(
            sink,
            session.clone(),
            control_rx,
            cursor_rx,
            frame_rx,
            delivery_stats.clone(),
            plain_video,
        );
        Self {
            session,
            control_tx,
            frame_tx,
            cursor_tx,
            delivery_stats,
            incoming,
            writer,
        }
    }

    async fn send_host(&self, message: HostMessage) -> Result<()> {
        self.control_tx
            .send(HostOutbound::Message(message))
            .await
            .map_err(|_| anyhow!("中继写队列已关闭"))
    }

    async fn send_raw(&self, message: Message) -> Result<()> {
        self.control_tx
            .send(HostOutbound::Raw(message))
            .await
            .map_err(|_| anyhow!("中继写队列已关闭"))
    }

    fn queue_frame(&self, batch: FrameBatch) -> Result<bool> {
        match self.frame_tx.try_send(batch) {
            Ok(()) => Ok(false),
            Err(mpsc::error::TrySendError::Full(_)) => Ok(true),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(anyhow!("中继帧写队列已关闭")),
        }
    }

    /// 光标位置按设计可丢弃：在写入器排空前已被新位置覆盖的旧位置不值得重发。
    fn queue_cursor(&self, messages: Vec<HostMessage>) -> Result<bool> {
        self.cursor_tx
            .replace(messages)
            .map_err(|_| anyhow!("中继光标队列已关闭"))
    }

    async fn recv_payload(&mut self) -> Result<Vec<u8>> {
        loop {
            let message = self
                .incoming
                .next()
                .await
                .ok_or_else(|| anyhow!("中继连接已关闭"))??;
            match message {
                Message::Text(text) => {
                    let parsed: RelayServerMessage =
                        serde_json::from_str(text.as_str()).context("中继消息格式错误")?;
                    match parsed {
                        RelayServerMessage::Payload { data } => return Ok(data),
                        RelayServerMessage::PeerLeft => bail!("控制端已离开"),
                        RelayServerMessage::Error { error } => bail!("中继错误: {error:?}"),
                        _ => {}
                    }
                }
                Message::Binary(data) => {
                    if data.len() > aurora_common::proto::MAX_WS_MESSAGE {
                        bail!("中继消息过大");
                    }
                    return Ok(data.to_vec());
                }
                Message::Ping(data) => self.send_raw(Message::Pong(data)).await?,
                Message::Pong(_) | Message::Frame(_) => {}
                Message::Close(_) => bail!("中继连接关闭"),
            }
        }
    }

    async fn recv_control(&mut self) -> Result<ControlMessage> {
        let payload = self.recv_payload().await?;
        let plain = self
            .session
            .lock()
            .open(&payload)
            .map_err(|_| anyhow!("客户端消息解密失败"))?;
        decode_control(&plain).map_err(Into::into)
    }
}

impl Drop for HostLink {
    fn drop(&mut self) {
        self.writer.abort();
    }
}

fn spawn_host_writer(
    mut sink: WsSink,
    session: Arc<Mutex<SecureSession>>,
    mut control_rx: mpsc::Receiver<HostOutbound>,
    mut cursor_rx: latest::Receiver<Vec<HostMessage>>,
    mut frame_rx: mpsc::Receiver<FrameBatch>,
    delivery_stats: Arc<Mutex<DeliveryStats>>,
    plain_video: bool,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                outbound = control_rx.recv() => {
                    let Some(outbound) = outbound else {
                        return;
                    };
                    if write_host_outbound(&mut sink, &session, outbound, plain_video)
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                batch = cursor_rx.recv() => {
                    let Some(batch) = batch else {
                        return;
                    };
                    for message in batch {
                        if write_host_outbound(
                            &mut sink,
                            &session,
                            HostOutbound::Message(message),
                            plain_video,
                        )
                        .await
                        .is_err()
                        {
                            return;
                        }
                    }
                }
                batch = frame_rx.recv() => {
                    let Some(batch) = batch else {
                        return;
                    };
                    let FrameBatch {
                        messages,
                        force_sealed,
                        permit,
                    } = batch;
                    let _permit = permit;
                    let started = Instant::now();
                    for message in messages {
                        // 必须在加密前确定顺序；Noise 要求严格按 nonce 顺序投递。
                        if let Ok(control) = control_rx.try_recv() {
                            if feed_host_outbound(&mut sink, &session, control, plain_video)
                                .await
                                .is_err()
                            {
                                return;
                            }
                            if sink.flush().await.is_err() {
                                return;
                            }
                        }
                        if let Ok(cursor_batch) = cursor_rx.try_recv() {
                            for cursor_msg in cursor_batch {
                                if feed_host_outbound(
                                    &mut sink,
                                    &session,
                                    HostOutbound::Message(cursor_msg),
                                    plain_video,
                                )
                                .await
                                .is_err()
                                {
                                    return;
                                }
                            }
                            if sink.flush().await.is_err() {
                                return;
                            }
                        }
                        let outbound = if force_sealed {
                            HostOutbound::SealedVideo(message)
                        } else {
                            HostOutbound::Message(message)
                        };
                        if feed_host_outbound(&mut sink, &session, outbound, plain_video)
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    if sink.flush().await.is_err() {
                        return;
                    }
                    delivery_stats.lock().record(started.elapsed());
                }
            }
        }
    })
}

async fn feed_host_outbound(
    sink: &mut WsSink,
    session: &Mutex<SecureSession>,
    outbound: HostOutbound,
    plain_video: bool,
) -> Result<()> {
    let (message, force_sealed) = match outbound {
        HostOutbound::SealedVideo(message) => (message, true),
        HostOutbound::Message(message) => (message, false),
        HostOutbound::Raw(message) => {
            sink.feed(message).await?;
            return Ok(());
        }
    };
    let plain = encode_host(&message)?;
    let wire = if plain_video {
        if message.is_video() && !force_sealed {
            tagged_payload(aurora_common::proto::WIRE_PLAIN_TAG, &plain)
        } else {
            tagged_payload(aurora_common::proto::WIRE_SEALED_TAG, &session.lock().seal(&plain)?)
        }
    } else {
        // 旧版对端与之前一致，接收不带标签的密文。
        session.lock().seal(&plain)?
    };
    sink.feed(Message::Binary(Bytes::from(wire))).await?;
    Ok(())
}

async fn write_host_outbound(
    sink: &mut WsSink,
    session: &Mutex<SecureSession>,
    outbound: HostOutbound,
    plain_video: bool,
) -> Result<()> {
    feed_host_outbound(sink, session, outbound, plain_video).await?;
    sink.flush().await?;
    Ok(())
}

fn tagged_payload(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 1);
    out.push(tag);
    out.extend_from_slice(body);
    out
}

#[async_trait::async_trait]
impl MessageWire for HostWire {
    async fn send(&mut self, data: Vec<u8>) -> std::result::Result<(), ProtoError> {
        self.send_payload(data)
            .await
            .map_err(|err| ProtoError::Protocol(err.to_string()))
    }

    async fn recv(&mut self) -> std::result::Result<Vec<u8>, ProtoError> {
        self.recv_payload()
            .await
            .map_err(|err| ProtoError::Protocol(err.to_string()))
    }
}

fn set_status(sender: &watch::Sender<HostStatus>, status: HostStatus) {
    let _ = sender.send(status);
}

fn key_event_log_fields(event: &aurora_common::proto::KeyEvent) -> (&'static str, usize) {
    match event {
        aurora_common::proto::KeyEvent::Text { text } => ("text", text.chars().count()),
        aurora_common::proto::KeyEvent::Down { .. } => ("down", 0),
        aurora_common::proto::KeyEvent::Up { .. } => ("up", 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn websocket_urls_are_normalized() {
        assert_eq!(
            websocket_url("127.0.0.1:8765").unwrap(),
            "ws://127.0.0.1:8765/ws"
        );
        assert_eq!(
            websocket_url("192.168.1.10").unwrap(),
            "ws://192.168.1.10:8765/ws"
        );
        assert_eq!(websocket_url("::1").unwrap(), "ws://[::1]:8765/ws");
        assert_eq!(
            websocket_url("https://relay.example").unwrap(),
            "wss://relay.example/ws"
        );
        assert!(websocket_url(" ").is_err());
    }

    #[test]
    fn config_validates_code_and_password() {
        let mut config = HostConfig::default();
        config.code = Some("123456789".into());
        config.password = Some("correct horse battery".into());
        assert!(config.validate().is_ok());
        config.password = Some("123456789012".into());
        assert!(config.validate().is_ok());
        config.password = Some("x".into());
        assert!(config.validate().is_ok());
        config.password = Some("".into());
        assert!(config.validate().is_ok());
        config.code = Some("bad".into());
        assert!(config.validate().is_err());
    }

    #[test]
    fn missing_credentials_are_generated() {
        let config = HostConfig::default();
        let code = config.effective_code();
        let password = config.effective_password();
        assert!(aurora_common::proto::normalize_code(&code).is_ok());
        assert!(aurora_common::proto::validate_password(&password).is_ok());
        assert_eq!(code.len(), aurora_common::proto::SESSION_CODE_LEN);
    }

    #[test]
    fn key_logs_never_include_text_contents() {
        let secret = aurora_common::proto::KeyEvent::Text {
            text: "hunter2".into(),
        };
        assert_eq!(key_event_log_fields(&secret), ("text", 7));
        assert_eq!(
            key_event_log_fields(&aurora_common::proto::KeyEvent::Down { key: "KeyA".into() }),
            ("down", 0)
        );
    }

    #[test]
    fn host_config_debug_redacts_password() {
        let config = HostConfig {
            password: Some("correct horse battery".into()),
            ..HostConfig::default()
        };
        let output = format!("{config:?}");
        assert!(!output.contains("correct horse battery"));
        assert!(output.contains("<redacted>"));
    }

    #[test]
    fn every_chunk_of_a_frame_shares_one_timestamp() {
        let frame = CapturedFrame {
            monitor_id: 7,
            timestamp_ms: 123_456,
            width: 1280,
            height: 720,
            data: Arc::new(vec![0xAB; MAX_FRAME_CHUNK * 2 + 123]),
            codec: Codec::Jpeg,
            capture_ms: 3,
            encode_ms: 5,
            produce_probe: true,
            rect: None,
            delivery_permit: None,
            sensitive: false,
            is_keyframe: true,
        };
        let chunks = frame_chunks(42, 0, &frame, false).unwrap();
        assert_eq!(chunks.len(), 3);
        let mut assembler = aurora_common::proto::FrameAssembler::new();
        let mut assembled = None;
        for chunk in chunks {
            if let HostMessage::FrameChunk { timestamp_ms, .. } = &chunk {
                assert_eq!(*timestamp_ms, 123_456);
            }
            if let Some(frame) = assembler.push(chunk, 0).unwrap() {
                assembled = Some(frame);
            }
        }
        assert_eq!(assembled.unwrap().data.as_slice(), frame.data.as_slice());
    }

    #[test]
    fn partial_rect_frames_are_chunked_with_rect_metadata() {
        let rect = aurora_common::proto::FrameRectInfo {
            frame_width: 1280,
            frame_height: 720,
            x: 320,
            y: 256,
            width: 128,
            height: 128,
        };
        let frame = CapturedFrame {
            monitor_id: 4,
            timestamp_ms: 654_321,
            width: 128,
            height: 128,
            data: Arc::new(vec![0xCD; MAX_FRAME_CHUNK + 7]),
            codec: Codec::Jpeg,
            capture_ms: 2,
            encode_ms: 1,
            produce_probe: true,
            rect: Some(rect),
            delivery_permit: None,
            sensitive: false,
            is_keyframe: false,
        };
        let chunks = frame_chunks(9, 2, &frame, false).unwrap();
        assert_eq!(chunks.len(), 2);
        let mut assembler = aurora_common::proto::FrameAssembler::new();
        let mut assembled = None;
        for chunk in chunks {
            let HostMessage::FrameRect {
                timestamp_ms,
                keyframe,
                x,
                y,
                width,
                height,
                ..
            } = &chunk
            else {
                panic!("partial update used the whole-frame variant");
            };
            assert_eq!(*timestamp_ms, 654_321);
            assert!(!keyframe);
            assert_eq!((*x, *y, *width, *height), (320, 256, 128, 128));
            if let Some(payload) = assembler.push(chunk, 0).unwrap() {
                assembled = Some(payload);
            }
        }
        let ready = assembled.unwrap();
        assert_eq!(ready.data.as_slice(), frame.data.as_slice());
        assert_eq!(ready.width, 128);
        assert_eq!(ready.height, 128);
        assert_eq!(ready.rect, Some(rect));
    }

    #[test]
    fn plaintext_video_packs_large_frame_into_single_chunk() {
        let frame = CapturedFrame {
            monitor_id: 1,
            timestamp_ms: 99,
            width: 1920,
            height: 1080,
            data: Arc::new(vec![0x77; 200 * 1024]),
            codec: Codec::H264,
            capture_ms: 1,
            encode_ms: 2,
            produce_probe: false,
            rect: None,
            delivery_permit: None,
            sensitive: false,
            is_keyframe: true,
        };
        let chunks = frame_chunks(1, 0, &frame, true).unwrap();
        assert_eq!(chunks.len(), 1);
        let mut assembler = aurora_common::proto::FrameAssembler::new();
        let assembled = assembler
            .push(chunks.into_iter().next().unwrap(), 0)
            .unwrap()
            .unwrap();
        assert_eq!(assembled.data.as_slice(), frame.data.as_slice());

        // 敏感帧严格按 MAX_FRAME_CHUNK 分片以进行 Noise 加密封装。
        let sensitive = CapturedFrame {
            sensitive: true,
            ..frame
        };
        let sealed_chunks = frame_chunks(2, 0, &sensitive, true).unwrap();
        assert!(sealed_chunks.len() > 1);
    }

    #[test]
    fn delivery_stats_consume_each_batch_once_and_ignore_stale_samples() {
        let mut stats = DeliveryStats::default();
        let now = Instant::now();
        assert!(!stats.take_slow(now, 60));

        stats.record(Duration::from_millis(11));
        assert!(!stats.take_slow(Instant::now(), 60));
        // 同一个已完成的批次不得再次压低自适应档位。
        assert!(!stats.take_slow(Instant::now(), 60));

        stats.record(Duration::from_millis(31));
        assert!(stats.take_slow(Instant::now(), 60));
        assert!(!stats.take_slow(Instant::now(), 60));

        let slow = Instant::now();
        stats.record(Duration::from_millis(31));
        assert!(!stats.take_slow(slow + Duration::from_secs(3), 60));
    }

    #[test]
    fn p2p_ack_timeout_is_four_seconds() {
        let now = Instant::now();
        let fresh = now.checked_sub(Duration::from_secs(3)).unwrap();
        let stale = now.checked_sub(Duration::from_secs(5)).unwrap();
        assert!(!p2p_ack_expired(Some(fresh), now));
        assert!(p2p_ack_expired(Some(stale), now));
        assert!(p2p_ack_expired(None, now));
    }

    #[test]
    fn dropped_full_frame_requests_resync_until_keyframe_is_queued() {
        let mut pending_resync = false;
        // 整帧或局部帧被队列丢弃时都必须触发重同步。
        assert!(update_resync_state(&mut pending_resync, true, true));
        assert!(pending_resync);
        // 后续局部帧或非关键帧成功入队不能清除重同步标记。
        assert!(!update_resync_state(&mut pending_resync, false, false));
        assert!(pending_resync);
        // 完整关键帧成功入队后才清除重同步标记。
        assert!(!update_resync_state(&mut pending_resync, false, true));
        assert!(!pending_resync);
        // 局部帧被丢弃同样触发重同步。
        assert!(update_resync_state(&mut pending_resync, true, false));
        assert!(pending_resync);
    }
}
