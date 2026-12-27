//! WebSocket 传输接入层（对应 Java Netty Handler）。
//!
//! V2 低延迟核心优化：
//! 1. 连接本地缓存 `cached_target: Option<PeerHandle>`，转发热路径不再每分片抢全局锁查表；
//! 2. `touch_room` 按 `TOUCH_THROTTLE`（2s）节流，避免高频视频分片争抢写锁；
//! 3. `OUTBOUND_QUEUE = 16` 控制单连接缓冲区水位，减少 Bufferbloat。

use std::{net::SocketAddr, time::{Duration, Instant}};

use aurora_common::proto::{
    redact_code, RelayClientMessage, RelayError, RelayServerMessage, MAX_WS_MESSAGE,
};
use axum::{
    extract::{
        connect_info::ConnectInfo,
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::{header, uri::Authority, HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tracing::{debug, info};

use crate::{
    config::{MAX_PAYLOAD_BYTES, OUTBOUND_QUEUE, TOUCH_THROTTLE},
    model::{PeerHandle, PeerOutbound, Role},
    repository::created,
    service::{notify_host_joined, refresh_target},
    controller::admin_controller::resolve_client_ip,
    AppState,
};

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    State(state): State<AppState>,
) -> Response {
    if !websocket_origin_allowed(&headers, &state.allowed_origins) {
        return (
            StatusCode::FORBIDDEN,
            "cross-origin WebSocket connections are not allowed",
        )
            .into_response();
    }
    let peer_ip = resolve_client_ip(peer.ip(), &headers, state.trust_proxy);
    ws.max_message_size(MAX_WS_MESSAGE)
        .max_frame_size(MAX_WS_MESSAGE)
        .on_upgrade(move |socket| handle_socket(socket, state, peer_ip))
}

pub fn websocket_origin_allowed(headers: &HeaderMap, allowed_origins: &[String]) -> bool {
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return true;
    };
    let normalized_origin = origin.trim_end_matches('/');
    if allowed_origins.iter().any(|allowed| {
        allowed
            .trim_end_matches('/')
            .eq_ignore_ascii_case(normalized_origin)
    }) {
        return true;
    }
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    origin_matches_host(normalized_origin, host)
}

fn origin_matches_host(origin: &str, host: &str) -> bool {
    let Ok(origin_uri) = origin.parse::<Uri>() else {
        return false;
    };
    let (Some(scheme), Some(origin_host)) = (origin_uri.scheme_str(), origin_uri.host()) else {
        return false;
    };
    let origin_port = origin_uri
        .port_u16()
        .or_else(|| default_port_for_scheme(scheme));
    let Ok(authority) = host.parse::<Authority>() else {
        return false;
    };
    let host_name = trim_host_brackets(authority.host());
    if !host_name.eq_ignore_ascii_case(trim_host_brackets(origin_host)) {
        return false;
    }
    let host_port = authority
        .port_u16()
        .or_else(|| default_port_for_scheme(scheme));
    host_port == origin_port
}

fn trim_host_brackets(host: &str) -> &str {
    host.trim_matches(['[', ']'])
}

fn default_port_for_scheme(scheme: &str) -> Option<u16> {
    if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("wss") {
        Some(443)
    } else if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("ws") {
        Some(80)
    } else {
        None
    }
}

async fn handle_socket(socket: WebSocket, state: AppState, peer_ip: std::net::IpAddr) {
    let (mut sender, mut receiver) = socket.split();
    let (tx, rx) = mpsc::channel::<PeerOutbound>(OUTBOUND_QUEUE);
    let mut writer = tokio::spawn(async move {
        let mut rx = rx;
        while let Some(first) = rx.recv().await {
            let sent = tokio::time::timeout(Duration::from_secs(5), async {
                feed_peer_outbound(&mut sender, first).await?;
                for _ in 0..31 {
                    match rx.try_recv() {
                        Ok(next) => feed_peer_outbound(&mut sender, next).await?,
                        Err(_) => break,
                    }
                }
                sender.flush().await
            })
            .await;
            if !matches!(sent, Ok(Ok(()))) {
                break;
            }
        }
    });

    let first = match next_json(&mut receiver, Duration::from_secs(15)).await {
        Ok(message) => message,
        Err(reason) => {
            debug!(reason, "closing relay client before create/join");
            let _ = tx
                .send(PeerOutbound::Json(RelayServerMessage::Error {
                    error: RelayError::Protocol(reason),
                }))
                .await;
            drop(tx);
            let _ = writer.await;
            return;
        }
    };

    let registered = match first {
        RelayClientMessage::Create { code } => state
            .store
            .create_room(&code, &tx, peer_ip, None)
            .map(|(code, peer)| (code, peer, Role::Host, true)),
        RelayClientMessage::CreateShared { code, token } => state
            .store
            .create_room(&code, &tx, peer_ip, Some(token))
            .map(|(code, peer)| (code, peer, Role::Host, true)),
        RelayClientMessage::AttachHost { code, token, slot } => state
            .store
            .attach_host(&code, &tx, peer_ip, &token, slot)
            .map(|(code, peer)| (code, peer, Role::Host, false)),
        RelayClientMessage::Join { code } => state
            .store
            .join_room(&code, &tx, peer_ip)
            .map(|(code, peer)| (code, peer, Role::Controller, true)),
        _ => Err(RelayError::Protocol(
            "first message must register or join a room".into(),
        )),
    };
    let (code, peer, role, needs_ack) = match registered {
        Ok(registered) => registered,
        Err(error) => {
            let _ = tx
                .send(PeerOutbound::Json(RelayServerMessage::Error { error }))
                .await;
            drop(tx);
            let _ = writer.await;
            return;
        }
    };
    if needs_ack {
        let ack = match role {
            Role::Host => created(&code),
            Role::Controller => RelayServerMessage::Joined { code: code.clone() },
        };
        if tx.send(PeerOutbound::Json(ack)).await.is_err() {
            state.store.leave_room(&code, role, peer.id);
            return;
        }
    }

    let peer_id = peer.id;
    info!(code = %redact_code(&code), role = role.as_str(), ip = %peer_ip, "peer joined room");
    if matches!(role, Role::Controller) {
        notify_host_joined(&state.store, &code, peer_id).await;
    }

    let result = tokio::select! {
        result = run_peer(&state, &code, peer_id, role, &tx, &mut receiver) => result,
        _ = &mut writer => {
            state.store.leave_room(&code, role, peer_id);
            return;
        }
    };
    state.store.leave_room(&code, role, peer_id);
    if let Err(error) = result {
        debug!(code = %redact_code(&code), %error, "relay peer ended with error");
    }
    drop(peer);
    drop(tx);
    let _ = writer.await;
    info!(code = %redact_code(&code), role = role.as_str(), "peer left room");
}

async fn run_peer(
    state: &AppState,
    code: &str,
    peer_id: u64,
    role: Role,
    tx: &mpsc::Sender<PeerOutbound>,
    receiver: &mut futures_util::stream::SplitStream<WebSocket>,
) -> anyhow::Result<()> {
    let mut cached_target: Option<PeerHandle> = None;
    let mut last_touch = Instant::now();
    loop {
        let message = match next_peer_message(receiver, Duration::from_secs(120)).await {
            Ok(message) => message,
            Err(_) => return Ok(()),
        };
        match message {
            PeerInput::Payload(data) => {
                if data.len() > MAX_PAYLOAD_BYTES {
                    let _ = tx
                        .send(PeerOutbound::Json(RelayServerMessage::Error {
                            error: RelayError::Protocol("payload too large".into()),
                        }))
                        .await;
                    return Ok(());
                }
                forward_fast(
                    state,
                    code,
                    peer_id,
                    role,
                    &mut cached_target,
                    PeerOutbound::Payload(data),
                )
                .await?;
                if last_touch.elapsed() >= TOUCH_THROTTLE {
                    state.store.touch_room(code);
                    last_touch = Instant::now();
                }
            }
            PeerInput::Json(message) => match message {
                RelayClientMessage::Payload { data } => {
                    if data.len() > MAX_PAYLOAD_BYTES {
                        let _ = tx
                            .send(PeerOutbound::Json(RelayServerMessage::Error {
                                error: RelayError::Protocol("payload too large".into()),
                            }))
                            .await;
                        return Ok(());
                    }
                    forward_fast(
                        state,
                        code,
                        peer_id,
                        role,
                        &mut cached_target,
                        PeerOutbound::Json(RelayServerMessage::Payload { data }),
                    )
                    .await?;
                    if last_touch.elapsed() >= TOUCH_THROTTLE {
                        state.store.touch_room(code);
                        last_touch = Instant::now();
                    }
                }
                RelayClientMessage::Ping => {
                    let _ = tx.send(PeerOutbound::Json(RelayServerMessage::Pong)).await;
                    if !state.store.peer_is_present(code, role, peer_id) {
                        return Ok(());
                    }
                }
                RelayClientMessage::Leave => return Ok(()),
                RelayClientMessage::Create { .. }
                | RelayClientMessage::Join { .. }
                | RelayClientMessage::CreateShared { .. }
                | RelayClientMessage::AttachHost { .. } => {
                    let _ = tx
                        .send(PeerOutbound::Json(RelayServerMessage::Error {
                            error: RelayError::Protocol("already in a room".into()),
                        }))
                        .await;
                }
            },
        }
    }
}

/// 零热路径锁转发：优先复用本地缓存的对端句柄；发送失败时刷新一次缓存并校验房间存活。
async fn forward_fast(
    state: &AppState,
    code: &str,
    peer_id: u64,
    role: Role,
    cached_target: &mut Option<PeerHandle>,
    message: PeerOutbound,
) -> anyhow::Result<()> {
    if let Some(target) = cached_target.as_ref() {
        match target.tx.send(message.clone()).await {
            Ok(()) => return Ok(()),
            Err(_) => {
                *cached_target = None;
            }
        }
    }
    if !state.store.peer_is_present(code, role, peer_id) {
        anyhow::bail!("peer removed from room");
    }
    let Some(fresh) = refresh_target(&state.store, code, role, peer_id) else {
        return Ok(());
    };
    let send_res = fresh.tx.send(message).await;
    if send_res.is_ok() {
        *cached_target = Some(fresh);
        Ok(())
    } else {
        anyhow::bail!("target peer left the room")
    }
}

async fn feed_peer_outbound(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    message: PeerOutbound,
) -> Result<(), axum::Error> {
    match message {
        PeerOutbound::Json(message) => {
            let Ok(text) = serde_json::to_string(&message) else {
                return Ok(());
            };
            sender.feed(Message::text(text)).await
        }
        PeerOutbound::Payload(data) => sender.feed(Message::Binary(data)).await,
    }
}

async fn next_json(
    receiver: &mut futures_util::stream::SplitStream<WebSocket>,
    timeout: Duration,
) -> Result<RelayClientMessage, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let message = tokio::time::timeout_at(deadline, receiver.next())
            .await
            .map_err(|_| "idle timeout".to_string())?
            .ok_or_else(|| "socket closed".to_string())?
            .map_err(|_| "websocket error".to_string())?;
        match message {
            Message::Text(text) => {
                if text.len() > MAX_WS_MESSAGE {
                    return Err("message too large".into());
                }
                return serde_json::from_str(text.as_str())
                    .map_err(|_| "invalid relay message".into());
            }
            Message::Binary(data) => {
                if data.len() > MAX_WS_MESSAGE {
                    return Err("message too large".into());
                }
                return serde_json::from_slice(&data).map_err(|_| "invalid relay message".into());
            }
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(_) => return Err("closed".into()),
        }
    }
}

enum PeerInput {
    Json(RelayClientMessage),
    Payload(Bytes),
}

async fn next_peer_message(
    receiver: &mut futures_util::stream::SplitStream<WebSocket>,
    timeout: Duration,
) -> Result<PeerInput, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let message = tokio::time::timeout_at(deadline, receiver.next())
            .await
            .map_err(|_| "idle timeout".to_string())?
            .ok_or_else(|| "socket closed".to_string())?
            .map_err(|_| "websocket error".to_string())?;
        match message {
            Message::Text(text) => {
                if text.len() > MAX_WS_MESSAGE {
                    return Err("message too large".into());
                }
                return serde_json::from_str(text.as_str())
                    .map(PeerInput::Json)
                    .map_err(|_| "invalid relay message".into());
            }
            Message::Binary(data) => {
                if data.len() > MAX_PAYLOAD_BYTES {
                    return Err("payload too large".into());
                }
                return Ok(PeerInput::Payload(data));
            }
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(_) => return Err("closed".into()),
        }
    }
}
