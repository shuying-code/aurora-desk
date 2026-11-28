pub mod capture;
pub mod input;

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use aurora_proto::{
    decode_control, encode_host, generate_password, generate_session_code, normalize_code, now_ms,
    redact_code, ControlMessage, HostMessage, MessageWire, MonitorInfo, ProtoError, QualityUpdate,
    RelayClientMessage, RelayServerMessage, SecureSession, MAX_FRAME_CHUNK, MAX_TEXT_CLIPBOARD,
    PROTOCOL_VERSION, ROOM_LIFETIME_SECS,
};
use capture::{capture_jpeg, host_info, map_to_screen, CaptureTarget};
use futures_util::{SinkExt, StreamExt};
use input::InputInjector;
use tokio::sync::watch;
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{client::IntoClientRequest, Message},
    MaybeTlsStream, WebSocketStream,
};
use tracing::{debug, info, warn};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
pub const RECONNECT_BASE: Duration = Duration::from_secs(1);
pub const RECONNECT_MAX: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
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
        Ok(())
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
    password: String,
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
        let password = config.effective_password();
        let (status_tx, status) = watch::channel(HostStatus::Starting);
        let task_config = config.clone();
        let task_code = code.clone();
        let task_password = password.clone();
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
        &self.password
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

async fn host_task(
    config: HostConfig,
    code: String,
    password: String,
    status: watch::Sender<HostStatus>,
) {
    let mut attempt = 0_u32;
    loop {
        if attempt == 0 {
            set_status(&status, HostStatus::Starting);
        }
        match serve_once(&config, &code, &password, &status).await {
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

    let mut ws = connect(&config.relay_url).await?;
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
    };
    stream_loop(&mut session, &mut wire, &mut shared).await
}

struct SharedState {
    targets: Vec<CaptureTarget>,
    target: CaptureTarget,
    quality: QualityUpdate,
    allow_input: bool,
}

enum CaptureEvent {
    Frame {
        width: u32,
        height: u32,
        data: Vec<u8>,
    },
    Error(String),
}

async fn stream_loop(
    session: &mut SecureSession,
    wire: &mut HostWire,
    state: &mut SharedState,
) -> Result<()> {
    let mut injector = {
        let allow = state.allow_input;
        tokio::task::spawn_blocking(move || InputInjector::new(allow))
            .await
            .context("输入初始化任务失败")??
    };
    let (capture_tx, mut capture_rx) = tokio::sync::mpsc::channel::<CaptureEvent>(2);
    let (settings_tx, settings_rx) = watch::channel(state.quality.clone());
    let capture_targets = state.targets.clone();
    let capture_initial = state.target.clone();
    let capture_task = tokio::task::spawn_blocking(move || {
        capture_worker(capture_initial, capture_targets, settings_rx, capture_tx);
    });
    let mut seq = 0_u64;
    let mut last_capture_error: Option<Instant> = None;
    loop {
        tokio::select! {
            capture = capture_rx.recv() => {
                match capture {
                    Some(CaptureEvent::Frame { width, height, data }) => {
                        seq = seq.wrapping_add(1);
                        send_frame(session, wire, seq, &state.target.monitor, width, height, data).await?;
                    }
                    Some(CaptureEvent::Error(err)) => {
                        if last_capture_error
                            .map(|at| at.elapsed() > Duration::from_secs(3))
                            .unwrap_or(true)
                        {
                            warn!(error = %err, "screen capture failed");
                            last_capture_error = Some(Instant::now());
                            let _ = send_host(
                                session,
                                wire,
                                &HostMessage::Notice {
                                    level: aurora_proto::NoticeLevel::Warning,
                                    text: "屏幕采集暂时失败，正在重试".into(),
                                },
                            )
                            .await;
                        }
                    }
                    None => {
                        capture_task.abort();
                        return Err(anyhow!("屏幕采集线程已退出"));
                    }
                }
            }
            payload = wire.recv_payload() => {
                let payload = payload?;
                let plain = session.open(&payload)
                    .map_err(|_| anyhow!("会话密文校验失败"))?;
                let message = decode_control(&plain)?;
                match message {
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
                                .cloned()
                                .unwrap_or_else(|| state.target.clone());
                            let (px, py) = map_to_screen(&target.monitor, 0, 0, x, y);
                            let injector = &mut injector;
                            let result = tokio::task::block_in_place(|| injector.pointer(px, py));
                            if let Err(err) = result {
                                warn!(error = %err, "pointer injection failed");
                            } else {
                                debug!(
                                    monitor_id,
                                    x,
                                    y,
                                    px,
                                    py,
                                    "pointer injected"
                                );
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
                        if state.allow_input && text.len() <= MAX_TEXT_CLIPBOARD {
                            let _ = text;
                        }
                    }
                    ControlMessage::ClipboardImage { .. } => {}
                    ControlMessage::FileOffer { .. }
                    | ControlMessage::FileAccept { .. }
                    | ControlMessage::FileChunk { .. }
                    | ControlMessage::FileComplete { .. }
                    | ControlMessage::FileCancel { .. } => {
                        let _ = send_host(
                            session,
                            wire,
                            &HostMessage::Notice {
                                level: aurora_proto::NoticeLevel::Info,
                                text: "文件传输尚未启用".into(),
                            },
                        )
                        .await;
                    }
                    ControlMessage::Ping { sequence } => {
                        send_host(session, wire, &HostMessage::Pong { sequence }).await?;
                    }
                    ControlMessage::Bye => {
                        let _ = send_host(
                            session,
                            wire,
                            &HostMessage::Bye {
                                reason: "控制端已断开".into(),
                            },
                        )
                        .await;
                        return Ok(());
                    }
                    ControlMessage::Hello { .. } => {}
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
    loop {
        let quality = settings.borrow().clone();
        if let Some(id) = quality.monitor_id {
            if let Some(target) = targets.iter().find(|target| target.monitor.id == id) {
                current = target.clone();
            }
        }
        let started = Instant::now();
        match capture_jpeg(&current, quality.max_width, quality.quality) {
            Ok((data, width, height)) => {
                if events
                    .blocking_send(CaptureEvent::Frame {
                        width,
                        height,
                        data,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Err(err) => {
                if events
                    .blocking_send(CaptureEvent::Error(err.to_string()))
                    .is_err()
                {
                    return;
                }
            }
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
    session: &mut SecureSession,
    wire: &mut HostWire,
    seq: u64,
    monitor: &MonitorInfo,
    width: u32,
    height: u32,
    data: Vec<u8>,
) -> Result<()> {
    let total = u32::try_from(data.len()).context("帧过大")?;
    let mut offset = 0_usize;
    while offset < data.len() {
        let end = (offset + MAX_FRAME_CHUNK).min(data.len());
        let message = HostMessage::FrameChunk {
            seq,
            monitor_id: monitor.id,
            codec: aurora_proto::Codec::Jpeg,
            width,
            height,
            timestamp_ms: now_ms(),
            keyframe: true,
            total_len: total,
            offset: offset as u32,
            data: data[offset..end].to_vec(),
        };
        send_host(session, wire, &message).await?;
        offset = end;
        tokio::task::yield_now().await;
    }
    Ok(())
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

async fn connect(url: &str) -> Result<Ws> {
    let ws_url = websocket_url(url)?;
    let request = ws_url
        .as_str()
        .into_client_request()
        .with_context(|| format!("无效的中继地址: {ws_url}"))?;
    let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(aurora_proto::MAX_WS_MESSAGE))
        .max_frame_size(Some(aurora_proto::MAX_WS_MESSAGE))
        .read_buffer_size(256 * 1024)
        .write_buffer_size(64 * 1024)
        .max_write_buffer_size(2 * 1024 * 1024);
    let (ws, _) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        connect_async_with_config(request, Some(config), true),
    )
    .await
    .map_err(|_| anyhow!("连接中继超时"))??;
    Ok(ws)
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
    let mut heartbeat = tokio::time::interval(Duration::from_secs(30));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    loop {
        tokio::select! {
            message = tokio::time::timeout_at(deadline, wire.recv_event()) => {
                let message = message.map_err(|_| anyhow!("等待控制端超时"))??;
                match message {
                    RelayServerMessage::PeerJoined => return Ok(()),
                    RelayServerMessage::PeerLeft => continue,
                    RelayServerMessage::Error { error } => bail!("中继错误: {error:?}"),
                    _ => {}
                }
            }
            _ = heartbeat.tick() => {
                wire.send_ping().await?;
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
                return serde_json::from_slice(&data).context("中继消息格式错误")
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
        let text = serde_json::to_string(&RelayClientMessage::Payload { data })?;
        self.ws.send(Message::text(text)).await?;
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
}
