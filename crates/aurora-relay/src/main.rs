use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use aurora_proto::{
    normalize_code, redact_code, RelayClientMessage, RelayError, RelayHttpInfo, RelayServerMessage,
    MAX_WS_MESSAGE, PROTOCOL_VERSION, ROOM_LIFETIME_SECS, SESSION_IDLE_SECS,
};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

const MAX_ROOMS_DEFAULT: usize = 512;
const MAX_PAYLOAD_BYTES: usize = 768 * 1024;
// Frame chunks dominate traffic; count bytes, not messages, so a 20 fps
// 1600x900 stream does not trip the limiter. This is ~16 MiB/s sustained.
const RATE_BYTES_PER_SECOND: f64 = 16.0 * 1024.0 * 1024.0;
const RATE_BYTE_BURST: f64 = 24.0 * 1024.0 * 1024.0;
const OUTBOUND_QUEUE: usize = 256;

#[derive(Debug, Clone)]
struct Room {
    host: Option<PeerHandle>,
    controller: Option<PeerHandle>,
    created_at: Instant,
    last_activity: Instant,
}

impl Default for Room {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            host: None,
            controller: None,
            created_at: now,
            last_activity: now,
        }
    }
}

#[derive(Debug, Clone)]
struct PeerHandle {
    id: u64,
    tx: mpsc::Sender<RelayServerMessage>,
}

impl PeerHandle {
    async fn send(&self, message: RelayServerMessage) -> anyhow::Result<()> {
        self.tx
            .send(message)
            .await
            .map_err(|_| anyhow::anyhow!("peer write queue closed"))
    }
}

impl Default for PeerHandle {
    fn default() -> Self {
        unreachable!()
    }
}

#[derive(Debug, Default)]
struct RelayState {
    rooms: HashMap<String, Room>,
    next_peer: u64,
    max_rooms: usize,
}

impl RelayState {
    fn new(max_rooms: usize) -> Self {
        Self {
            rooms: HashMap::new(),
            next_peer: 1,
            max_rooms,
        }
    }
}

#[derive(Clone)]
struct AppState {
    inner: Arc<Mutex<RelayState>>,
}

impl AppState {
    fn new(max_rooms: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(RelayState::new(max_rooms))),
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aurora_relay=info,warn".into()),
        )
        .init();

    let bind = std::env::var("AURORA_BIND").unwrap_or_else(|_| "0.0.0.0:8765".into());
    let max_rooms = std::env::var("AURORA_MAX_ROOMS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(MAX_ROOMS_DEFAULT);
    let state = AppState::new(max_rooms);
    spawn_janitor(state.clone());

    let app = router(state);
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    info!(%bind, max_rooms, "Aurora relay listening");
    axum::serve(listener, app).await?;
    Ok(())
}

fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(root))
        .route("/health", get(health))
        .route("/ws", get(ws_handler))
        .with_state(state)
}

#[derive(Serialize)]
struct RootInfo {
    service: &'static str,
    protocol: u16,
    websocket: &'static str,
}

async fn root() -> Json<RootInfo> {
    Json(RootInfo {
        service: "aurora-desk-relay",
        protocol: PROTOCOL_VERSION,
        websocket: "/ws",
    })
}

async fn health(State(state): State<AppState>) -> Result<Json<RelayHttpInfo>, Response> {
    let guard = state
        .inner
        .lock()
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "relay lock poisoned").into_response())?;
    Ok(Json(RelayHttpInfo {
        service: "aurora-desk-relay".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        protocol: PROTOCOL_VERSION,
        rooms: guard.rooms.len(),
        max_rooms: guard.max_rooms,
    }))
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    ws.max_message_size(MAX_WS_MESSAGE)
        .max_frame_size(MAX_WS_MESSAGE)
        .on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();
    let (tx, rx) = mpsc::channel::<RelayServerMessage>(OUTBOUND_QUEUE);
    let writer = tokio::spawn(async move {
        let mut rx = rx;
        while let Some(message) = rx.recv().await {
            let Ok(text) = serde_json::to_string(&message) else {
                continue;
            };
            if sender.send(Message::text(text)).await.is_err() {
                break;
            }
        }
    });

    let first = match next_json(&mut receiver, Duration::from_secs(15)).await {
        Ok(message) => message,
        Err(reason) => {
            debug!(reason, "closing relay client before create/join");
            let _ = tx
                .send(RelayServerMessage::Error {
                    error: RelayError::Protocol(reason),
                })
                .await;
            drop(tx);
            let _ = writer.await;
            return;
        }
    };

    let (code, peer, role) = match first {
        RelayClientMessage::Create { code } => match create_room(&state, &code, &tx) {
            Ok((code, peer)) => {
                let created = RelayServerMessage::Created {
                    code: code.clone(),
                    expires_in_secs: ROOM_LIFETIME_SECS,
                };
                if tx.send(created).await.is_err() {
                    drop(tx);
                    let _ = writer.await;
                    return;
                }
                (code, peer, Role::Host)
            }
            Err(error) => {
                let _ = tx.send(RelayServerMessage::Error { error }).await;
                drop(tx);
                let _ = writer.await;
                return;
            }
        },
        RelayClientMessage::Join { code } => match join_room(&state, &code, &tx) {
            Ok((code, peer)) => {
                let joined = RelayServerMessage::Joined { code: code.clone() };
                if tx.send(joined).await.is_err() {
                    drop(tx);
                    let _ = writer.await;
                    return;
                }
                (code, peer, Role::Controller)
            }
            Err(error) => {
                let _ = tx.send(RelayServerMessage::Error { error }).await;
                drop(tx);
                let _ = writer.await;
                return;
            }
        },
        _ => {
            let _ = tx
                .send(RelayServerMessage::Error {
                    error: RelayError::Protocol("first message must be create or join".into()),
                })
                .await;
            drop(tx);
            let _ = writer.await;
            return;
        }
    };

    let peer_id = peer.id;
    info!(code = %redact_code(&code), role = role.as_str(), "peer joined room");
    if matches!(role, Role::Controller) {
        notify_peer(&state, &code, Role::Host, RelayServerMessage::PeerJoined).await;
    }

    let result = run_peer(&state, &code, peer_id, role, &tx, &mut receiver).await;
    leave_room(&state, &code, role, peer_id);
    if let Err(error) = result {
        debug!(code = %redact_code(&code), %error, "relay peer ended with error");
    }
    drop(peer);
    drop(tx);
    let _ = writer.await;
    info!(code = %redact_code(&code), role = role.as_str(), "peer left room");
}

#[derive(Clone, Copy)]
enum Role {
    Host,
    Controller,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Controller => "controller",
        }
    }
}

fn create_room(
    state: &AppState,
    code: &str,
    tx: &mpsc::Sender<RelayServerMessage>,
) -> Result<(String, PeerHandle), RelayError> {
    let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?;
    let mut guard = state.inner.lock().map_err(|_| RelayError::Conflict)?;
    if guard.rooms.len() >= guard.max_rooms {
        return Err(RelayError::RateLimited);
    }
    if guard.rooms.contains_key(&code) {
        return Err(RelayError::Conflict);
    }
    let peer = PeerHandle {
        id: guard.next_peer,
        tx: tx.clone(),
    };
    guard.next_peer = guard.next_peer.wrapping_add(1);
    let now = Instant::now();
    guard.rooms.insert(
        code.clone(),
        Room {
            host: Some(peer.clone()),
            controller: None,
            created_at: now,
            last_activity: now,
        },
    );
    Ok((code, peer))
}

fn join_room(
    state: &AppState,
    code: &str,
    tx: &mpsc::Sender<RelayServerMessage>,
) -> Result<(String, PeerHandle), RelayError> {
    let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?;
    let mut guard = state.inner.lock().map_err(|_| RelayError::Conflict)?;
    let next_peer = guard.next_peer;
    {
        let Some(room) = guard.rooms.get_mut(&code) else {
            return Err(RelayError::RoomMissing);
        };
        if room.controller.is_some() {
            return Err(RelayError::RoomFull);
        }
    }
    let peer = PeerHandle {
        id: next_peer,
        tx: tx.clone(),
    };
    guard.next_peer = next_peer.wrapping_add(1);
    if let Some(room) = guard.rooms.get_mut(&code) {
        room.controller = Some(peer.clone());
        room.last_activity = Instant::now();
    } else {
        return Err(RelayError::RoomMissing);
    }
    Ok((code, peer))
}

async fn run_peer(
    state: &AppState,
    code: &str,
    peer_id: u64,
    role: Role,
    tx: &mpsc::Sender<RelayServerMessage>,
    receiver: &mut futures_util::stream::SplitStream<WebSocket>,
) -> anyhow::Result<()> {
    let mut limiter = RateLimiter::new(RATE_BYTE_BURST, RATE_BYTES_PER_SECOND);
    loop {
        let message = match next_json(receiver, Duration::from_secs(120)).await {
            Ok(message) => message,
            Err(_) => return Ok(()),
        };
        let cost = match &message {
            RelayClientMessage::Payload { data } => data.len().max(1) as f64,
            _ => 64.0,
        };
        if !limiter.allow(cost) {
            let _ = tx
                .send(RelayServerMessage::Error {
                    error: RelayError::RateLimited,
                })
                .await;
            return Ok(());
        }
        match message {
            RelayClientMessage::Payload { data } => {
                if data.len() > MAX_PAYLOAD_BYTES {
                    let _ = tx
                        .send(RelayServerMessage::Error {
                            error: RelayError::Protocol("payload too large".into()),
                        })
                        .await;
                    return Ok(());
                }
                forward_payload(state, code, role, data).await?;
                touch_room(state, code);
            }
            RelayClientMessage::Ping => {
                let _ = tx.send(RelayServerMessage::Pong).await;
            }
            RelayClientMessage::Leave => return Ok(()),
            RelayClientMessage::Create { .. } | RelayClientMessage::Join { .. } => {
                let _ = tx
                    .send(RelayServerMessage::Error {
                        error: RelayError::Protocol("already in a room".into()),
                    })
                    .await;
            }
        }
        if !peer_is_present(state, code, role, peer_id) {
            return Ok(());
        }
    }
}

async fn forward_payload(
    state: &AppState,
    code: &str,
    role: Role,
    data: Vec<u8>,
) -> anyhow::Result<()> {
    let target = {
        let guard = state
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("lock poisoned"))?;
        let room = guard
            .rooms
            .get(code)
            .ok_or_else(|| anyhow::anyhow!("room disappeared"))?;
        match role {
            Role::Host => room.controller.clone(),
            Role::Controller => room.host.clone(),
        }
    };
    if let Some(target) = target {
        target
            .send(RelayServerMessage::Payload { data })
            .await
            .map_err(|_| anyhow::anyhow!("peer write queue closed"))?;
    }
    Ok(())
}

fn peer_is_present(state: &AppState, code: &str, role: Role, peer_id: u64) -> bool {
    let Ok(guard) = state.inner.lock() else {
        return false;
    };
    let Some(room) = guard.rooms.get(code) else {
        return false;
    };
    match role {
        Role::Host => room.host.as_ref().map(|peer| peer.id) == Some(peer_id),
        Role::Controller => room.controller.as_ref().map(|peer| peer.id) == Some(peer_id),
    }
}

fn touch_room(state: &AppState, code: &str) {
    if let Ok(mut guard) = state.inner.lock() {
        if let Some(room) = guard.rooms.get_mut(code) {
            room.last_activity = Instant::now();
        }
    }
}

async fn notify_peer(state: &AppState, code: &str, role: Role, message: RelayServerMessage) {
    let target = {
        let Ok(guard) = state.inner.lock() else {
            return;
        };
        let Some(room) = guard.rooms.get(code) else {
            return;
        };
        match role {
            Role::Host => room.host.clone(),
            Role::Controller => room.controller.clone(),
        }
    };
    if let Some(peer) = target {
        if peer.send(message).await.is_err() {
            debug!("peer notification queue closed");
        }
    }
}

fn leave_room(state: &AppState, code: &str, role: Role, peer_id: u64) {
    let Ok(mut guard) = state.inner.lock() else {
        return;
    };
    let Some(room) = guard.rooms.get_mut(code) else {
        return;
    };
    let was_current = match role {
        Role::Host => room.host.as_ref().map(|peer| peer.id) == Some(peer_id),
        Role::Controller => room.controller.as_ref().map(|peer| peer.id) == Some(peer_id),
    };
    if !was_current {
        return;
    }
    match role {
        Role::Host => {
            // Without a host the room cannot serve anyone; both sides will reconnect.
            if let Some(controller) = room.controller.as_ref() {
                let _ = controller.tx.try_send(RelayServerMessage::PeerLeft);
            }
            guard.rooms.remove(code);
        }
        Role::Controller => {
            room.controller = None;
            if let Some(host) = room.host.as_ref() {
                let _ = host.tx.try_send(RelayServerMessage::PeerLeft);
            }
        }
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

#[derive(Debug, Clone, Copy)]
struct RateLimiter {
    tokens: f64,
    burst: f64,
    rate: f64,
    last: Instant,
}

impl RateLimiter {
    fn new(burst: f64, rate: f64) -> Self {
        Self {
            tokens: burst,
            burst,
            rate,
            last: Instant::now(),
        }
    }

    fn allow(&mut self, cost: f64) -> bool {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * self.rate).min(self.burst);
        if self.tokens >= cost {
            self.tokens -= cost;
            true
        } else {
            false
        }
    }
}

fn spawn_janitor(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(30));
        loop {
            ticker.tick().await;
            let Ok(mut guard) = state.inner.lock() else {
                warn!("relay lock poisoned");
                return;
            };
            let now = Instant::now();
            let before = guard.rooms.len();
            guard.rooms.retain(|code, room| {
                let expired = now.duration_since(room.created_at).as_secs() >= ROOM_LIFETIME_SECS
                    || (room.controller.is_none()
                        && now.duration_since(room.last_activity).as_secs() >= SESSION_IDLE_SECS);
                if expired {
                    debug!(code = %redact_code(code), "expiring room");
                }
                !expired
            });
            if guard.rooms.len() != before {
                debug!(rooms = guard.rooms.len(), "janitor removed rooms");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{connect_async, tungstenite::Message};

    #[tokio::test]
    async fn create_join_and_room_limits() {
        let state = AppState::new(2);
        let (host_tx, mut host_rx) = mpsc::channel(8);
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8);
        let (host, _) = create_room(&state, "ABC-DEF-GHJ", &host_tx).unwrap();
        assert_eq!(host, "ABC-DEF-GHJ");
        assert!(matches!(
            create_room(&state, "ABC-DEF-GHJ", &host_tx),
            Err(RelayError::Conflict)
        ));
        let (code, peer) = join_room(&state, "ABC-DEF-GHJ", &ctrl_tx).unwrap();
        assert_eq!(code, "ABC-DEF-GHJ");
        assert_eq!(peer.id, 2);
        notify_peer(&state, &code, Role::Host, RelayServerMessage::PeerJoined).await;
        assert_eq!(
            host_rx.recv().await.unwrap(),
            RelayServerMessage::PeerJoined
        );
        assert!(matches!(
            join_room(&state, "ABC-DEF-GHJ", &ctrl_tx),
            Err(RelayError::RoomFull)
        ));
    }

    #[test]
    fn rate_limiter_has_burst_then_refills() {
        let mut limiter = RateLimiter::new(2.0, 1.0);
        assert!(limiter.allow(1.0));
        assert!(limiter.allow(1.0));
        assert!(!limiter.allow(1.0));
    }

    #[test]
    fn invalid_codes_are_rejected() {
        let state = AppState::new(1);
        let (tx, _rx) = mpsc::channel(1);
        assert!(matches!(
            create_room(&state, "ABC", &tx),
            Err(RelayError::InvalidCode)
        ));
    }

    async fn send_client(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        message: RelayClientMessage,
    ) {
        socket
            .send(Message::text(serde_json::to_string(&message).unwrap()))
            .await
            .unwrap();
    }

    async fn recv_client(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    ) -> RelayServerMessage {
        loop {
            let message = tokio::time::timeout(Duration::from_secs(3), socket.next())
                .await
                .expect("relay response timeout")
                .expect("socket closed")
                .expect("websocket error");
            if let Message::Text(text) = message {
                return serde_json::from_str(text.as_str()).unwrap();
            }
        }
    }

    async fn expect_no_message(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        window: Duration,
    ) {
        if let Ok(Some(Ok(message))) = tokio::time::timeout(window, socket.next()).await {
            panic!("unexpected relay message: {message:?}");
        }
    }

    #[tokio::test]
    async fn websocket_room_lifecycle_and_payload_forwarding() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = AppState::new(4);
        let app = router(state);
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let url = format!("ws://{addr}/ws");

        let (mut host, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut host,
            RelayClientMessage::Create {
                code: "ABC-DEF-GHJ".into(),
            },
        )
        .await;
        assert!(matches!(
            recv_client(&mut host).await,
            RelayServerMessage::Created { code, .. } if code == "ABC-DEF-GHJ"
        ));
        expect_no_message(&mut host, Duration::from_millis(120)).await;

        let (mut controller, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut controller,
            RelayClientMessage::Join {
                code: "abc def ghj".into(),
            },
        )
        .await;
        assert!(matches!(
            recv_client(&mut controller).await,
            RelayServerMessage::Joined { code } if code == "ABC-DEF-GHJ"
        ));
        expect_no_message(&mut controller, Duration::from_millis(120)).await;
        assert_eq!(recv_client(&mut host).await, RelayServerMessage::PeerJoined);
        expect_no_message(&mut host, Duration::from_millis(120)).await;

        send_client(
            &mut controller,
            RelayClientMessage::Payload {
                data: vec![1, 2, 3, 4],
            },
        )
        .await;
        assert_eq!(
            recv_client(&mut host).await,
            RelayServerMessage::Payload {
                data: vec![1, 2, 3, 4]
            }
        );
        send_client(
            &mut host,
            RelayClientMessage::Payload {
                data: vec![9, 8, 7],
            },
        )
        .await;
        assert_eq!(
            recv_client(&mut controller).await,
            RelayServerMessage::Payload {
                data: vec![9, 8, 7]
            }
        );

        server.abort();
    }

    #[tokio::test]
    async fn websocket_rejects_missing_room_and_third_participant() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(AppState::new(4));
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let url = format!("ws://{addr}/ws");

        let (mut missing, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut missing,
            RelayClientMessage::Join {
                code: "ABC-DEF-GHJ".into(),
            },
        )
        .await;
        assert_eq!(
            recv_client(&mut missing).await,
            RelayServerMessage::Error {
                error: RelayError::RoomMissing
            }
        );

        let (mut host, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut host,
            RelayClientMessage::Create {
                code: "ABC-DEF-GHJ".into(),
            },
        )
        .await;
        let _ = recv_client(&mut host).await;
        let (mut controller, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut controller,
            RelayClientMessage::Join {
                code: "ABC-DEF-GHJ".into(),
            },
        )
        .await;
        let _ = recv_client(&mut controller).await;
        let (mut third, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut third,
            RelayClientMessage::Join {
                code: "ABC-DEF-GHJ".into(),
            },
        )
        .await;
        assert_eq!(
            recv_client(&mut third).await,
            RelayServerMessage::Error {
                error: RelayError::RoomFull
            }
        );
        server.abort();
    }

    #[tokio::test]
    async fn sustained_frame_chunks_are_not_rate_limited() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(AppState::new(4));
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let url = format!("ws://{addr}/ws");

        let (mut host, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut host,
            RelayClientMessage::Create {
                code: "ABC-DEF-GHJ".into(),
            },
        )
        .await;
        assert!(matches!(
            recv_client(&mut host).await,
            RelayServerMessage::Created { .. }
        ));

        let (mut controller, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut controller,
            RelayClientMessage::Join {
                code: "ABC-DEF-GHJ".into(),
            },
        )
        .await;
        assert!(matches!(
            recv_client(&mut controller).await,
            RelayServerMessage::Joined { .. }
        ));
        assert_eq!(recv_client(&mut host).await, RelayServerMessage::PeerJoined);

        let chunk = vec![7_u8; 50 * 1024];
        for _ in 0..120 {
            send_client(
                &mut controller,
                RelayClientMessage::Payload {
                    data: chunk.clone(),
                },
            )
            .await;
        }
        for _ in 0..120 {
            assert!(matches!(
                recv_client(&mut host).await,
                RelayServerMessage::Payload { data } if data.len() == chunk.len()
            ));
        }

        server.abort();
    }
}
