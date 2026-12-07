pub mod capture;
pub mod input;

use std::{
    collections::HashMap,
    fmt,
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{anyhow, bail, Context, Result};
use aurora_clipboard::ClipboardBridge;
use aurora_file::{
    list_shared_files, IncomingTransfer, OutgoingFile, ReceivePolicy, TRANSFER_CHUNKS_PER_TICK,
    TRANSFER_TICK_INTERVAL,
};
use aurora_net::{connect_evaluated, relay_preferences, RelayChoice, RelayEndpoint};
use aurora_p2p::{accept_host, P2pDataStats, P2P_ACK_TIMEOUT, P2P_KEEPALIVE_INTERVAL};
use aurora_proto::{
    decode_control, derive_p2p_session_id, encode_host, generate_password, generate_session_code,
    normalize_code, now_ms, redact_code, ControlMessage, HostMessage, MessageWire, MonitorInfo,
    ProtoError, QualityUpdate, RelayClientMessage, RelayServerMessage, SecureSession,
    FILE_DIGEST_PENDING, MAX_FRAME_CHUNK, MAX_TEXT_CLIPBOARD, PROTOCOL_VERSION, ROOM_LIFETIME_SECS,
};
use bytes::Bytes;
use capture::{host_info, map_to_screen, CaptureCache, CaptureTarget};
use futures_util::{SinkExt, StreamExt};
use input::InputInjector;
use parking_lot::Mutex;
use rand::Rng;
use tokio::sync::{mpsc, watch};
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

#[derive(Clone)]
pub struct HostConfig {
    pub relay_url: String,
    pub code: Option<String>,
    pub password: Option<String>,
    pub device_name: String,
    pub monitor_id: Option<u32>,
    pub quality: u8,
    pub max_width: u32,
    pub target_fps: u8,
    pub allow_input: bool,
    pub allow_clipboard: bool,
    /// Directory where controller-uploaded files are written. `None` disables
    /// incoming file transfer.
    pub file_receive_dir: Option<PathBuf>,
    /// Directory whose top-level regular files are offered to the controller.
    /// `None` disables outgoing file transfer.
    pub file_share_dir: Option<PathBuf>,
    /// Maximum total bytes of regular files allowed in `file_receive_dir`.
    /// `None` disables the total quota (the free-space reserve still applies).
    pub file_receive_quota_bytes: Option<u64>,
    /// Optional UDP rendezvous address. Empty/None keeps the relay-only path.
    pub p2p_server: Option<String>,
}

impl fmt::Debug for HostConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostConfig")
            .field("relay_url", &self.relay_url)
            .field("code", &self.code)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("device_name", &self.device_name)
            .field("monitor_id", &self.monitor_id)
            .field("quality", &self.quality)
            .field("max_width", &self.max_width)
            .field("target_fps", &self.target_fps)
            .field("allow_input", &self.allow_input)
            .field("allow_clipboard", &self.allow_clipboard)
            .field("file_receive_dir", &self.file_receive_dir)
            .field("file_share_dir", &self.file_share_dir)
            .field("file_receive_quota_bytes", &self.file_receive_quota_bytes)
            .field("p2p_server", &self.p2p_server)
            .finish()
    }
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            relay_url: format!("ws://127.0.0.1:{}", aurora_proto::DEFAULT_PORT),
            code: None,
            password: None,
            device_name: default_device_name(),
            monitor_id: None,
            quality: 72,
            max_width: 1600,
            target_fps: 20,
            allow_input: true,
            allow_clipboard: false,
            file_receive_dir: None,
            file_share_dir: None,
            file_receive_quota_bytes: Some(16 * 1024 * 1024 * 1024),
            p2p_server: None,
        }
    }
}

impl HostConfig {
    pub fn validate(&self) -> Result<()> {
        if self.relay_url.trim().is_empty() {
            bail!("中继地址不能为空");
        }
        if let Some(code) = &self.code {
            normalize_code(code).map_err(|_| anyhow!("会话码格式不正确"))?;
        }
        if let Some(password) = &self.password {
            aurora_proto::validate_password(password)
                .map_err(|_| anyhow!("密码至少 12 位，且不能全是数字或重复字符"))?;
        }
        if let Some(server) = self.p2p_server.as_deref().map(str::trim) {
            if !server.is_empty() {
                server
                    .parse::<SocketAddr>()
                    .map_err(|_| anyhow!("P2P 服务地址必须是 IP:PORT"))?;
            }
        }
        Ok(())
    }

    pub fn p2p_endpoint(&self) -> Result<Option<SocketAddr>> {
        let Some(server) = self.p2p_server.as_deref().map(str::trim) else {
            return Ok(None);
        };
        if server.is_empty() {
            return Ok(None);
        }
        server
            .parse()
            .map(Some)
            .map_err(|_| anyhow!("P2P 服务地址必须是 IP:PORT"))
    }

    pub fn effective_code(&self) -> String {
        self.code
            .as_deref()
            .and_then(|code| normalize_code(code).ok())
            .unwrap_or_else(generate_session_code)
    }

    pub fn effective_password(&self) -> String {
        self.password
            .clone()
            .filter(|password| aurora_proto::validate_password(password).is_ok())
            .unwrap_or_else(generate_password)
    }
}

#[derive(Debug, Clone)]
pub enum HostStatus {
    Starting,
    WaitingPeer { code: String },
    Connected { peer: String },
    Error(String),
    Stopped,
}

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
    let (mut host_info, targets) = tokio::task::spawn_blocking({
        let device_name = config.device_name.clone();
        move || host_info(&device_name)
    })
    .await
    .context("采集初始化任务失败")??;
    if targets.is_empty() {
        bail!("没有可共享的显示器");
    }
    let selected = config
        .monitor_id
        .and_then(|id| targets.iter().find(|target| target.monitor.id == id))
        .cloned()
        .unwrap_or_else(|| targets[0].clone());
    host_info.monitors = targets.iter().map(|target| target.monitor).collect();

    let (mut ws, _route) = connect(&config.relay_url).await?;
    ws.send(Message::text(serde_json::to_string(
        &RelayClientMessage::Create {
            code: code.to_string(),
        },
    )?))
    .await?;
    wait_created(&mut ws, code).await?;
    set_status(
        status,
        HostStatus::WaitingPeer {
            code: code.to_string(),
        },
    );
    info!(code = %redact_code(code), "host waiting for controller");

    let mut wire = HostWire { ws };
    wait_peer(&mut wire).await?;
    let mut session = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        aurora_proto::handshake_responder(password, code, &mut wire),
    )
    .await
    .map_err(|_| anyhow!("加密握手超时"))?
    .map_err(|_| anyhow!("认证失败：密码错误或客户端不兼容"))?;

    let hello = recv_control(&mut session, &mut wire).await?;
    let ControlMessage::Hello {
        version,
        client_name,
        ..
    } = hello
    else {
        bail!("客户端未发送 Hello");
    };
    if version != PROTOCOL_VERSION {
        bail!("协议版本不兼容: {version}");
    }
    send_host(
        &mut session,
        &mut wire,
        &HostMessage::Welcome {
            version: PROTOCOL_VERSION,
            host: host_info,
            session_code: code.to_string(),
        },
    )
    .await?;
    *attempt = 0;
    set_status(
        status,
        HostStatus::Connected {
            peer: client_name.clone(),
        },
    );
    info!(code = %redact_code(code), peer = %client_name, "controller authenticated");

    let mut shared = SharedState {
        targets,
        target: selected,
        quality: QualityUpdate {
            quality: config.quality.clamp(20, 92),
            max_width: config.max_width.clamp(480, 3840),
            target_fps: config.target_fps.clamp(1, 30),
            monitor_id: None,
        },
        allow_input: config.allow_input,
        allow_clipboard: config.allow_clipboard,
    };
    let p2p_server = config.p2p_endpoint()?;
    let mut link = HostLink::new(wire, session);
    stream_loop(
        &mut link,
        &mut shared,
        p2p_server,
        code,
        password,
        config.file_receive_dir.clone(),
        config.file_share_dir.clone(),
        config.file_receive_quota_bytes,
    )
    .await
}

struct SharedState {
    targets: Vec<CaptureTarget>,
    target: CaptureTarget,
    quality: QualityUpdate,
    allow_input: bool,
    allow_clipboard: bool,
}

enum CaptureEvent {
    Frame {
        width: u32,
        height: u32,
        data: Vec<u8>,
    },
    Error(String),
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
    tx: mpsc::Sender<Vec<HostMessage>>,
    task: tokio::task::JoinHandle<()>,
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
}

fn spawn_p2p_host(
    server: SocketAddr,
    code: String,
    password: String,
    session_id: [u8; 32],
    generation: u32,
    mut frames: mpsc::Receiver<Vec<HostMessage>>,
    events: mpsc::Sender<P2pHostEvent>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut p2p = match accept_host(
            server,
            &code,
            &password,
            &session_id,
            generation,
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
                    for message in batch {
                        if let Err(error) = p2p.send_message(&message).await {
                            let _ = events.send(P2pHostEvent::Failed(format!("{error:#}"))).await;
                            return;
                        }
                    }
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

async fn fallback_host_p2p(link: &HostLink, p2p: &mut HostP2p, reason: &str) -> Result<()> {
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
    warn!(
        generation = p2p.generation,
        reason, "P2P data path fell back to relay"
    );
    Ok(())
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
) -> Result<()> {
    let mut injector = {
        let allow = state.allow_input;
        tokio::task::spawn_blocking(move || InputInjector::new(allow))
            .await
            .context("输入初始化任务失败")??
    };
    let (capture_tx, mut capture_rx) = tokio::sync::mpsc::channel::<CaptureEvent>(1);
    let (settings_tx, settings_rx) = watch::channel(state.quality.clone());
    let capture_targets = state.targets.clone();
    let capture_initial = state.target.clone();
    let capture_task = tokio::task::spawn_blocking(move || {
        capture_worker(capture_initial, capture_targets, settings_rx, capture_tx);
    });
    let mut seq = 0_u64;
    let mut last_capture_error: Option<Instant> = None;
    let mut last_control = Instant::now();
    let mut liveness = tokio::time::interval(CONTROL_HEARTBEAT_INTERVAL);
    liveness.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut p2p = HostP2p::default();
    let mut p2p_events: Option<mpsc::Receiver<P2pHostEvent>> = None;
    let mut p2p_watchdog = tokio::time::interval(Duration::from_secs(1));
    p2p_watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut clipboard = ClipboardBridge::start(state.allow_clipboard);
    let mut incoming_upload: Option<IncomingTransfer> = None;
    let mut offered_files: HashMap<u32, OutgoingFile> = HashMap::new();
    let mut active_download: Option<OutgoingFile> = None;
    let mut file_tick = tokio::time::interval(TRANSFER_TICK_INTERVAL);
    file_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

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

    loop {
        tokio::select! {
            capture = capture_rx.recv() => {
                match capture {
                    Some(CaptureEvent::Frame { width, height, data }) => {
                        seq = seq.wrapping_add(1);
                        send_frame(link, &mut p2p, seq, &state.target.monitor, width, height, data).await?;
                    }
                    Some(CaptureEvent::Error(err)) => {
                        if last_capture_error
                            .map(|at| at.elapsed() > Duration::from_secs(3))
                            .unwrap_or(true)
                        {
                            warn!(error = %err, "screen capture failed");
                            last_capture_error = Some(Instant::now());
                            let _ = link
                                .send_host(HostMessage::Notice {
                                    level: aurora_proto::NoticeLevel::Warning,
                                    text: "屏幕采集暂时失败，正在重试".into(),
                                })
                            .await;
                        }
                    }
                    None => {
                        capture_task.abort();
                        return Err(anyhow!("屏幕采集线程已退出"));
                    }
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
                            let (frame_tx, frame_rx) = mpsc::channel(1);
                            let (event_tx, event_rx) = mpsc::channel(16);
                            let task = spawn_p2p_host(
                                server,
                                code.to_string(),
                                password.to_string(),
                                session_id,
                                generation,
                                frame_rx,
                                event_tx,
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
                    ControlMessage::RequestKeyframe => {}
                    ControlMessage::SetQuality(update) => {
                        apply_quality(state, &mut injector, &settings_tx, update)?;
                    }
                    ControlMessage::PointerMove { monitor_id, x, y } => {
                        if state.allow_input {
                            let target = state
                                .targets
                                .iter()
                                .find(|target| target.monitor.id == monitor_id)
                                .cloned();
                            if !x.is_finite() || !y.is_finite() {
                                warn!(monitor_id, "pointer rejected: non-finite coordinate");
                            } else if let Some(target) = target {
                                let (px, py) = map_to_screen(&target.monitor, 0, 0, x, y);
                                let injector = &mut injector;
                                let result =
                                    tokio::task::block_in_place(|| injector.pointer(px, py));
                                if let Err(err) = result {
                                    warn!(error = %err, "pointer injection failed");
                                } else {
                                    debug!(monitor_id, x, y, px, py, "pointer injected");
                                }
                            } else {
                                warn!(monitor_id, "pointer rejected: unknown monitor");
                            }
                        } else {
                            debug!("pointer ignored: input disabled");
                        }
                    }
                    ControlMessage::MouseButton { button, action } => {
                        if state.allow_input {
                            let result = tokio::task::block_in_place(|| injector.button(button, action));
                            if let Err(err) = result {
                                warn!(error = %err, "button injection failed");
                            } else {
                                info!(?button, ?action, "mouse button injected");
                            }
                        } else {
                            debug!("mouse button ignored: input disabled");
                        }
                    }
                    ControlMessage::Wheel { horizontal, vertical } => {
                        if state.allow_input {
                            let result = tokio::task::block_in_place(|| injector.wheel(horizontal, vertical));
                            if let Err(err) = result {
                                warn!(error = %err, "wheel injection failed");
                            } else {
                                info!(horizontal, vertical, "wheel injected");
                            }
                        } else {
                            debug!("wheel ignored: input disabled");
                        }
                    }
                    ControlMessage::Key(event) => {
                        if state.allow_input {
                            let result = tokio::task::block_in_place(|| injector.key(&event));
                            if let Err(err) = result {
                                warn!(error = %err, "key injection failed");
                            } else {
                                let (kind, chars) = key_event_log_fields(&event);
                                info!(kind, chars, "key injected");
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
                    ControlMessage::ClipboardImage { .. } => {}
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
                                    level: aurora_proto::NoticeLevel::Warning,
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
                                            level: aurora_proto::NoticeLevel::Warning,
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
                                    level: aurora_proto::NoticeLevel::Info,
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
                                        level: aurora_proto::NoticeLevel::Warning,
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
                                        level: aurora_proto::NoticeLevel::Error,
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
                                            level: aurora_proto::NoticeLevel::Info,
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
                                            level: aurora_proto::NoticeLevel::Error,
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
                                        level: aurora_proto::NoticeLevel::Warning,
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
                                    level: aurora_proto::NoticeLevel::Info,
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
                        info!(generation, %local, %remote, "P2P data path active");
                    }
                    Some(P2pHostEvent::Stats(stats)) => {
                        p2p.stats = stats;
                        info!(
                            generation = p2p.generation,
                            p2p_frames_sent = p2p.frames_sent,
                            p2p_frames_dropped = p2p.frames_dropped,
                            relay_frames_sent = p2p.relay_frames_sent,
                            p2p_app_frames = stats.frames_sent,
                            p2p_app_bytes = stats.bytes_sent,
                            p2p_udp_datagrams_sent = stats.udp_datagrams_sent,
                            p2p_udp_datagrams_received = stats.udp_datagrams_received,
                            "P2P data stats"
                        );
                    }
                    Some(P2pHostEvent::Failed(reason)) => {
                        fallback_host_p2p(link, &mut p2p, &reason).await?;
                    }
                    Some(P2pHostEvent::Ended(reason)) => {
                        fallback_host_p2p(link, &mut p2p, &reason).await?;
                    }
                    None => {
                        p2p_events = None;
                        if p2p.active || p2p.sender.is_some() {
                            fallback_host_p2p(link, &mut p2p, "P2P 数据通道已关闭")
                                .await?;
                        }
                    }
                }
            }
            _ = p2p_watchdog.tick() => {
                if p2p.active && p2p_ack_expired(p2p.last_ack, Instant::now()) {
                    fallback_host_p2p(link, &mut p2p, "P2P 数据通道 4 秒无确认")
                        .await?;
                }
            }
            _ = file_tick.tick(), if active_download.is_some() => {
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
                    Some(text) => {
                        link.send_host(HostMessage::ClipboardText { text }).await?;
                    }
                    None => clipboard.shutdown(),
                }
            }
        }
    }
}

fn apply_quality(
    state: &mut SharedState,
    injector: &mut InputInjector,
    settings: &watch::Sender<QualityUpdate>,
    update: QualityUpdate,
) -> Result<()> {
    state.quality.quality = update.quality.clamp(20, 92);
    state.quality.max_width = update.max_width.clamp(480, 3840);
    state.quality.target_fps = update.target_fps.clamp(1, 30);
    if let Some(id) = update.monitor_id {
        if let Some(target) = state.targets.iter().find(|target| target.monitor.id == id) {
            state.target = target.clone();
            state.quality.monitor_id = Some(id);
        } else {
            warn!(monitor_id = id, "quality update rejected: unknown monitor");
        }
    }
    injector.set_enabled(state.allow_input);
    let _ = settings.send(state.quality.clone());
    Ok(())
}

fn capture_worker(
    initial: CaptureTarget,
    targets: Vec<CaptureTarget>,
    mut settings: watch::Receiver<QualityUpdate>,
    events: tokio::sync::mpsc::Sender<CaptureEvent>,
) {
    let mut current = initial;
    let mut source = match CaptureCache::new() {
        Ok(source) => source,
        Err(err) => {
            let _ = events.try_send(CaptureEvent::Error(err.to_string()));
            return;
        }
    };
    loop {
        let quality = settings.borrow().clone();
        if let Some(id) = quality.monitor_id {
            if let Some(target) = targets.iter().find(|target| target.monitor.id == id) {
                current = target.clone();
            }
        }
        if events.capacity() == 0 {
            // The async side is still sending the previous frame. Do not
            // spend CPU capturing and encoding a frame that would immediately
            // be discarded; the next capture will be the newest one.
            std::thread::sleep(Duration::from_millis(5));
            if settings.has_changed().is_err() {
                return;
            }
            let _ = settings.borrow_and_update();
            continue;
        }
        let started = Instant::now();
        match source.capture_jpeg(current.monitor.id, quality.max_width, quality.quality) {
            Ok((data, width, height)) => {
                match events.try_send(CaptureEvent::Frame {
                    width,
                    height,
                    data,
                }) {
                    Ok(()) => {}
                    Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {}
                    Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => return,
                }
            }
            Err(err) => match events.try_send(CaptureEvent::Error(err.to_string())) {
                Ok(()) | Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {}
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => return,
            },
        }
        let fps = quality.target_fps.max(1) as u64;
        let interval = Duration::from_millis((1000 / fps).max(30));
        if let Some(remaining) = interval.checked_sub(started.elapsed()) {
            std::thread::sleep(remaining);
        }
        if settings.has_changed().is_err() {
            return;
        }
        let _ = settings.borrow_and_update();
    }
}

async fn send_frame(
    link: &HostLink,
    p2p: &mut HostP2p,
    seq: u64,
    monitor: &MonitorInfo,
    width: u32,
    height: u32,
    data: Vec<u8>,
) -> Result<()> {
    let timestamp_ms = now_ms();
    let mut messages = frame_chunks(
        seq,
        monitor,
        width,
        height,
        timestamp_ms,
        p2p.generation,
        &data,
    )?;
    if p2p.active {
        if let Some(sender) = p2p.sender.as_ref() {
            match sender.tx.try_send(messages) {
                Ok(()) => {
                    p2p.frames_sent = p2p.frames_sent.saturating_add(1);
                    return Ok(());
                }
                Err(mpsc::error::TrySendError::Full(_)) => {
                    // A saturated P2P queue means the network is slower than
                    // capture. Dropping one frame preserves low latency and
                    // keeps the established P2P path alive; the ACK watchdog
                    // still detects a genuinely dead channel.
                    p2p.frames_dropped = p2p.frames_dropped.saturating_add(1);
                    return Ok(());
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    fallback_host_p2p(link, p2p, "P2P 发送队列已关闭").await?;
                    messages = frame_chunks(
                        seq,
                        monitor,
                        width,
                        height,
                        timestamp_ms,
                        p2p.generation,
                        &data,
                    )?;
                }
            }
        } else {
            fallback_host_p2p(link, p2p, "P2P 发送任务已结束").await?;
            messages = frame_chunks(
                seq,
                monitor,
                width,
                height,
                timestamp_ms,
                p2p.generation,
                &data,
            )?;
        }
    }
    if !link.try_send_frame(messages)? {
        p2p.frames_dropped = p2p.frames_dropped.saturating_add(1);
        return Ok(());
    }
    p2p.relay_frames_sent = p2p.relay_frames_sent.saturating_add(1);
    Ok(())
}

fn p2p_ack_expired(last_ack: Option<Instant>, now: Instant) -> bool {
    last_ack
        .map(|at| now.saturating_duration_since(at) > P2P_ACK_TIMEOUT)
        .unwrap_or(true)
}

fn frame_chunks(
    seq: u64,
    monitor: &MonitorInfo,
    width: u32,
    height: u32,
    timestamp_ms: u64,
    generation: u32,
    data: &[u8],
) -> Result<Vec<HostMessage>> {
    let total = u32::try_from(data.len()).context("帧过大")?;
    let mut offset = 0_usize;
    let mut chunks = Vec::new();
    while offset < data.len() {
        let end = (offset + MAX_FRAME_CHUNK).min(data.len());
        chunks.push(HostMessage::FrameChunk {
            seq,
            generation,
            monitor_id: monitor.id,
            codec: aurora_proto::Codec::Jpeg,
            width,
            height,
            timestamp_ms,
            keyframe: true,
            total_len: total,
            offset: offset as u32,
            data: data[offset..end].to_vec(),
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
        .max_message_size(Some(aurora_proto::MAX_WS_MESSAGE))
        .max_frame_size(Some(aurora_proto::MAX_WS_MESSAGE))
        .read_buffer_size(256 * 1024)
        .write_buffer_size(64 * 1024)
        .max_write_buffer_size(2 * 1024 * 1024);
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
        format!("ws://{trimmed}")
    };
    let mut url = base.trim_end_matches('/').to_string();
    if !url.contains("/ws") {
        url.push_str("/ws");
    }
    Ok(url)
}

async fn wait_created(ws: &mut Ws, _code: &str) -> Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let message = tokio::time::timeout_at(deadline, next_relay(ws))
            .await
            .map_err(|_| anyhow!("创建房间超时"))??;
        match message {
            RelayServerMessage::Created { .. } => return Ok(()),
            RelayServerMessage::Error { error } => bail!("创建房间失败: {error:?}"),
            RelayServerMessage::Joined { .. } => return Ok(()),
            _ => {}
        }
    }
}

async fn wait_peer(wire: &mut HostWire) -> Result<()> {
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
                    RelayServerMessage::PeerJoined => return Ok(()),
                    RelayServerMessage::PeerLeft => continue,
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
                if data.len() > aurora_proto::MAX_WS_MESSAGE {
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
        if data.len() > aurora_proto::MAX_WS_MESSAGE {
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
    Raw(Message),
}

/// Post-handshake relay link with independent network writer.
///
/// Control messages and frame batches share one Noise transport state but use
/// separate queues. The writer seals messages in order, then releases the
/// session lock before awaiting the socket. Input handling therefore never
/// waits for a full frame flush.
struct HostLink {
    session: Arc<Mutex<SecureSession>>,
    control_tx: mpsc::Sender<HostOutbound>,
    frame_tx: mpsc::Sender<Vec<HostMessage>>,
    incoming: WsStream,
    writer: tokio::task::JoinHandle<()>,
}

impl HostLink {
    fn new(wire: HostWire, session: SecureSession) -> Self {
        let (sink, incoming) = wire.ws.split();
        let session = Arc::new(Mutex::new(session));
        let (control_tx, control_rx) = mpsc::channel(32);
        let (frame_tx, frame_rx) = mpsc::channel(1);
        let writer = spawn_host_writer(sink, session.clone(), control_rx, frame_rx);
        Self {
            session,
            control_tx,
            frame_tx,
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

    fn try_send_frame(&self, messages: Vec<HostMessage>) -> Result<bool> {
        match self.frame_tx.try_send(messages) {
            Ok(()) => Ok(true),
            Err(mpsc::error::TrySendError::Full(_)) => Ok(false),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(anyhow!("中继帧写队列已关闭")),
        }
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
                    if data.len() > aurora_proto::MAX_WS_MESSAGE {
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
    mut frame_rx: mpsc::Receiver<Vec<HostMessage>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                outbound = control_rx.recv() => {
                    let Some(outbound) = outbound else {
                        return;
                    };
                    let result = match outbound {
                        HostOutbound::Message(message) => {
                            let payload = seal_host_message(&session, &message);
                            match payload {
                                Ok(payload) => sink.send(Message::Binary(payload)).await,
                                Err(error) => {
                                    warn!(%error, "host control encryption failed");
                                    return;
                                }
                            }
                        }
                        HostOutbound::Raw(message) => sink.send(message).await,
                    };
                    if result.is_err() {
                        return;
                    }
                }
                batch = frame_rx.recv() => {
                    let Some(batch) = batch else {
                        return;
                    };
                    let payloads = {
                        let mut session = session.lock();
                        let mut payloads = Vec::with_capacity(batch.len());
                        let mut failed = None;
                        for message in &batch {
                            match encode_host(message).and_then(|plain| {
                                session.seal(&plain).map_err(Into::into)
                            }) {
                                Ok(sealed) => payloads.push(Bytes::from(sealed)),
                                Err(error) => {
                                    failed = Some(error);
                                    break;
                                }
                            }
                        }
                        match failed {
                            Some(error) => Err(anyhow!(error)),
                            None => Ok(payloads),
                        }
                    };
                    let payloads = match payloads {
                        Ok(payloads) => payloads,
                        Err(error) => {
                            warn!(%error, "host frame encryption failed");
                            return;
                        }
                    };
                    for payload in payloads {
                        if sink.feed(Message::Binary(payload)).await.is_err() {
                            return;
                        }
                    }
                    if sink.flush().await.is_err() {
                        return;
                    }
                }
            }
        }
    })
}

fn seal_host_message(session: &Arc<Mutex<SecureSession>>, message: &HostMessage) -> Result<Bytes> {
    let plain = encode_host(message)?;
    let sealed = session.lock().seal(&plain)?;
    Ok(Bytes::from(sealed))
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

fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Aurora Host".into())
}

fn key_event_log_fields(event: &aurora_proto::KeyEvent) -> (&'static str, usize) {
    match event {
        aurora_proto::KeyEvent::Text { text } => ("text", text.chars().count()),
        aurora_proto::KeyEvent::Down { .. } => ("down", 0),
        aurora_proto::KeyEvent::Up { .. } => ("up", 0),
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
            websocket_url("https://relay.example").unwrap(),
            "wss://relay.example/ws"
        );
        assert!(websocket_url(" ").is_err());
    }

    #[test]
    fn config_validates_code_and_password() {
        let mut config = HostConfig::default();
        config.code = Some("ABC-DEF-GHJ".into());
        config.password = Some("correct horse battery".into());
        assert!(config.validate().is_ok());
        config.password = Some("123456789012".into());
        assert!(config.validate().is_err());
        config.password = Some("x".into());
        assert!(config.validate().is_err());
    }

    #[test]
    fn missing_credentials_are_generated() {
        let config = HostConfig::default();
        let code = config.effective_code();
        let password = config.effective_password();
        assert!(normalize_code(&code).is_ok());
        assert!(aurora_proto::validate_password(&password).is_ok());
        assert_eq!(code.len(), 11);
    }

    #[test]
    fn key_logs_never_include_text_contents() {
        let secret = aurora_proto::KeyEvent::Text {
            text: "hunter2".into(),
        };
        assert_eq!(key_event_log_fields(&secret), ("text", 7));
        assert_eq!(
            key_event_log_fields(&aurora_proto::KeyEvent::Down { key: "KeyA".into() }),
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
        let monitor = MonitorInfo {
            id: 7,
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            scale_factor: 1.0,
        };
        let data = vec![0xAB; MAX_FRAME_CHUNK * 2 + 123];
        let chunks = frame_chunks(42, &monitor, 1280, 720, 123_456, 0, &data).unwrap();
        assert_eq!(chunks.len(), 3);
        let mut assembler = aurora_proto::FrameAssembler::new();
        let mut assembled = None;
        for chunk in chunks {
            if let HostMessage::FrameChunk { timestamp_ms, .. } = &chunk {
                assert_eq!(*timestamp_ms, 123_456);
            }
            if let Some(frame) = assembler.push(chunk, 0).unwrap() {
                assembled = Some(frame);
            }
        }
        assert_eq!(assembled.unwrap().data, data);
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
}
