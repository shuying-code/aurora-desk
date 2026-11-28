use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use aurora_proto::{
    decode_host, encode_control, normalize_code, now_ms, AssembledFrame, ControlMessage,
    FrameAssembler, HostInfo, HostMessage, KeyEvent, MessageWire, MouseButton, MouseEventKind,
    NoticeLevel, ProtoError, QualityUpdate, SecureSession,
};
use image::ImageFormat;
use tokio::sync::mpsc;

use crate::transport::{connect_relay, join_room, RelayWire};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const COMMAND_QUEUE: usize = 64;
const EVENT_QUEUE: usize = 32;
const RECONNECT_BASE: Duration = Duration::from_secs(1);
const RECONNECT_MAX: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq)]
pub struct ControllerConfig {
    pub relay_url: String,
    pub code: String,
    pub password: String,
    pub client_name: String,
    pub quality: u8,
    pub max_width: u32,
    pub target_fps: u8,
    pub input_enabled: bool,
    pub auto_reconnect: bool,
}

impl Default for ControllerConfig {
    fn default() -> Self {
        Self {
            relay_url: crate::transport::default_relay(),
            code: String::new(),
            password: String::new(),
            client_name: format!("Aurora Desk ({})", std::env::consts::OS),
            quality: 72,
            max_width: 1600,
            target_fps: 20,
            input_enabled: true,
            auto_reconnect: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControllerStatus {
    Connecting,
    WaitingPeer,
    Authenticating,
    Connected {
        host: String,
        os: String,
        monitors: Vec<aurora_proto::MonitorInfo>,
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

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::AuthFailed(_) | Self::Stopped(_))
    }
}

#[derive(Debug, Clone)]
pub struct RemoteFrame {
    pub seq: u64,
    pub monitor_id: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub received_at: Instant,
    pub jpeg_bytes: usize,
}

#[derive(Debug, Clone)]
pub enum ControllerEvent {
    Status(ControllerStatus),
    Frame(RemoteFrame),
    Latency(u32),
    Notice(NoticeLevel, String),
    ClipboardText(String),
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
    Wheel {
        horizontal: i32,
        vertical: i32,
    },
    Key(KeyEvent),
    SetQuality(QualityUpdate),
    RequestKeyframe,
    ClipboardText(String),
    Ping,
    Stop,
}

pub struct ControllerSession {
    pub commands: mpsc::Sender<ControllerCommand>,
    pub events: mpsc::Receiver<ControllerEvent>,
    task: tokio::task::JoinHandle<()>,
}

impl ControllerSession {
    pub fn connect(runtime: &tokio::runtime::Handle, config: ControllerConfig) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel(COMMAND_QUEUE);
        let (event_tx, event_rx) = mpsc::channel(EVENT_QUEUE);
        let task = runtime.spawn(async move {
            run_controller(config, cmd_rx, event_tx).await;
        });
        Self {
            commands: cmd_tx,
            events: event_rx,
            task,
        }
    }

    pub fn try_command(&self, command: ControllerCommand) -> bool {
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

/// A new host session restarts frame sequence numbers at 0, so a controller
/// must forget the previous session's high-water mark before accepting frames.
pub(crate) fn accepts_frame(last_seq: u64, seq: u64) -> bool {
    seq > last_seq
}

async fn run_controller(
    mut config: ControllerConfig,
    mut commands: mpsc::Receiver<ControllerCommand>,
    events: mpsc::Sender<ControllerEvent>,
) {
    let mut attempt = 0_u32;
    loop {
        if attempt == 0 {
            emit_status(&events, ControllerStatus::Connecting);
        }
        match connect_once(&config, &mut commands, &events).await {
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
            Err(Failure::Network(reason)) => {
                if !config.auto_reconnect {
                    emit_status(&events, ControllerStatus::Stopped(reason));
                    return;
                }
                attempt = attempt.saturating_add(1);
                emit_status(
                    &events,
                    ControllerStatus::Reconnecting {
                        attempt,
                        reason: reason.clone(),
                    },
                );
                let delay = RECONNECT_BASE
                    .saturating_mul(1 << attempt.min(4))
                    .min(RECONNECT_MAX);
                tokio::time::sleep(delay).await;
            }
        }
        while let Ok(command) = commands.try_recv() {
            match command {
                ControllerCommand::Stop => {
                    emit_status(&events, ControllerStatus::Stopped("已断开远程会话".into()));
                    return;
                }
                ControllerCommand::SetQuality(update) => {
                    config.quality = update.quality.clamp(20, 95);
                    config.max_width = update.max_width.max(320);
                    config.target_fps = update.target_fps.clamp(1, 30);
                }
                _ => {}
            }
        }
    }
}

enum Failure {
    Network(String),
    Auth(String),
    Stopped,
}

impl From<anyhow::Error> for Failure {
    fn from(value: anyhow::Error) -> Self {
        Self::Network(value.to_string())
    }
}

async fn connect_once(
    config: &ControllerConfig,
    commands: &mut mpsc::Receiver<ControllerCommand>,
    events: &mpsc::Sender<ControllerEvent>,
) -> Result<(), Failure> {
    let code =
        normalize_code(&config.code).map_err(|_| Failure::Auth("会话码格式不正确".into()))?;
    aurora_proto::validate_password(&config.password)
        .map_err(|_| Failure::Auth("密码至少 12 位，且不能是纯数字".into()))?;

    let mut ws = tokio::time::timeout(CONNECT_TIMEOUT, connect_relay(&config.relay_url))
        .await
        .map_err(|_| Failure::Network("连接中继超时".into()))?
        .map_err(|err| Failure::Network(err.to_string()))?;
    join_room(&mut ws, &code)
        .await
        .map_err(|err| Failure::Network(err.to_string()))?;
    emit_status(events, ControllerStatus::Authenticating);
    let mut wire = RelayWire::new(ws);
    let mut session = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        aurora_proto::handshake_initiator(&config.password, &code, &mut wire),
    )
    .await
    .map_err(|_| Failure::Auth("加密握手超时".into()))?
    .map_err(|_| Failure::Auth("密码错误或对端未响应".into()))?;

    let hello = ControlMessage::Hello {
        version: aurora_proto::PROTOCOL_VERSION,
        client_name: config.client_name.clone(),
        client_os: std::env::consts::OS.into(),
    };
    send_control(&mut session, &mut wire, &hello)
        .await
        .map_err(|err| Failure::Network(err.to_string()))?;

    let welcome = wait_welcome(&mut session, &mut wire)
        .await
        .map_err(|err| Failure::Network(err.to_string()))?;
    emit_status(
        events,
        ControllerStatus::Connected {
            host: welcome.device_name.clone(),
            os: welcome.os.clone(),
            monitors: welcome.monitors.clone(),
        },
    );

    connected_loop(config, session, wire, commands, events).await
}

async fn wait_welcome(session: &mut SecureSession, wire: &mut RelayWire) -> Result<HostInfo> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let payload = tokio::time::timeout_at(deadline, wire.recv_payload())
            .await
            .map_err(|_| anyhow!("等待被控端信息超时"))??;
        let plain = session.open(&payload).context("解密失败")?;
        let message = decode_host(&plain)?;
        match message {
            HostMessage::Welcome { host, .. } => return Ok(host),
            HostMessage::Notice { level, text } => {
                let _ = level;
                bail!("被控端拒绝会话: {text}");
            }
            HostMessage::Bye { reason } => bail!("被控端关闭会话: {reason}"),
            _ => {}
        }
    }
}

async fn connected_loop(
    config: &ControllerConfig,
    mut session: SecureSession,
    mut wire: RelayWire,
    commands: &mut mpsc::Receiver<ControllerCommand>,
    events: &mpsc::Sender<ControllerEvent>,
) -> Result<(), Failure> {
    let initial = QualityUpdate {
        quality: config.quality,
        max_width: config.max_width,
        target_fps: config.target_fps,
        monitor_id: None,
    };
    send_control(
        &mut session,
        &mut wire,
        &ControlMessage::SetQuality(initial),
    )
    .await
    .map_err(|err| Failure::Network(err.to_string()))?;
    send_control(&mut session, &mut wire, &ControlMessage::RequestKeyframe)
        .await
        .map_err(|err| Failure::Network(err.to_string()))?;

    let mut assembler = FrameAssembler::new();
    let mut heartbeat = tokio::time::interval(Duration::from_secs(8));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ping_seq = 0_u64;
    let mut last_ping: Option<(u64, Instant)> = None;

    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else {
                    return Err(Failure::Stopped);
                };
                match command {
                    ControllerCommand::Stop => {
                        let _ = send_control(&mut session, &mut wire, &ControlMessage::Bye).await;
                        let _ = aurora_proto::RelayClientMessage::Leave;
                        return Err(Failure::Stopped);
                    }
                    ControllerCommand::PointerMove { monitor_id, x, y } => {
                        let message = ControlMessage::PointerMove { monitor_id, x, y };
                        send_control(&mut session, &mut wire, &message).await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::MouseButton { button, action } => {
                        let message = ControlMessage::MouseButton { button, action };
                        send_control(&mut session, &mut wire, &message).await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::Wheel { horizontal, vertical } => {
                        let message = ControlMessage::Wheel { horizontal, vertical };
                        send_control(&mut session, &mut wire, &message).await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::Key(key) => {
                        send_control(&mut session, &mut wire, &ControlMessage::Key(key)).await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::SetQuality(update) => {
                        send_control(&mut session, &mut wire, &ControlMessage::SetQuality(update)).await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::RequestKeyframe => {
                        send_control(&mut session, &mut wire, &ControlMessage::RequestKeyframe).await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                    ControllerCommand::ClipboardText(text) => {
                        if text.len() <= aurora_proto::MAX_TEXT_CLIPBOARD {
                            let message = ControlMessage::ClipboardText { text };
                            send_control(&mut session, &mut wire, &message).await
                                .map_err(|err| Failure::Network(err.to_string()))?;
                        }
                    }
                    ControllerCommand::Ping => {
                        ping_seq += 1;
                        last_ping = Some((ping_seq, Instant::now()));
                        let message = ControlMessage::Ping { sequence: ping_seq };
                        send_control(&mut session, &mut wire, &message).await
                            .map_err(|err| Failure::Network(err.to_string()))?;
                    }
                }
            }
            payload = wire.recv_payload() => {
                let payload = payload.map_err(|err| Failure::Network(err.to_string()))?;
                let plain = session.open(&payload)
                    .map_err(|_| Failure::Network("会话密文校验失败".into()))?;
                let message = decode_host(&plain)
                    .map_err(|err| Failure::Network(format!("被控端消息无效: {err}")))?;
                match message {
                    HostMessage::FrameChunk { .. } => {
                        if let Some(frame) = assembler.push(message, now_ms())
                            .map_err(|err| Failure::Network(format!("画面分片无效: {err}")))? {
                            let _ = events.try_send(ControllerEvent::Frame(decode_frame(frame)?));
                        }
                    }
                    HostMessage::Pong { sequence } => {
                        if let Some((seq, started)) = last_ping {
                            if seq == sequence {
                                let _ = events.try_send(ControllerEvent::Latency(
                                    started.elapsed().as_millis().min(u32::MAX as u128) as u32,
                                ));
                            }
                        }
                    }
                    HostMessage::Notice { level, text } => {
                        let _ = events.try_send(ControllerEvent::Notice(level, text));
                    }
                    HostMessage::ClipboardText { text } => {
                        let _ = events.try_send(ControllerEvent::ClipboardText(text));
                    }
                    HostMessage::Bye { reason } => {
                        return Err(Failure::Network(format!("被控端结束会话: {reason}")));
                    }
                    _ => {}
                }
            }
            _ = heartbeat.tick() => {
                ping_seq += 1;
                last_ping = Some((ping_seq, Instant::now()));
                let message = ControlMessage::Ping { sequence: ping_seq };
                send_control(&mut session, &mut wire, &message).await
                    .map_err(|err| Failure::Network(err.to_string()))?;
            }
        }
    }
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

fn decode_frame(frame: AssembledFrame) -> Result<RemoteFrame, Failure> {
    if frame.width == 0 || frame.height == 0 || frame.data.len() > aurora_proto::MAX_FRAME_BYTES {
        return Err(Failure::Network("被控端画面尺寸无效".into()));
    }
    let image = image::load_from_memory_with_format(&frame.data, ImageFormat::Jpeg)
        .map_err(|_| Failure::Network("JPEG 画面解码失败".into()))?;
    let rgba = image.to_rgba8();
    Ok(RemoteFrame {
        seq: frame.seq,
        monitor_id: frame.monitor_id,
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
        received_at: Instant::now(),
        jpeg_bytes: frame.data.len(),
    })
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

    #[test]
    fn status_is_terminal_only_for_fatal_states() {
        assert!(!ControllerStatus::Connecting.is_terminal());
        assert!(ControllerStatus::AuthFailed("x".into()).is_terminal());
        assert!(ControllerStatus::Connected {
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
}
