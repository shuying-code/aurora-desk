use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Context;
use aurora_p2p::{
    RendezvousServer, ServerConfig, DEFAULT_MAX_ROOMS as P2P_MAX_ROOMS_DEFAULT, PROBE_TTL_SECS,
};
use aurora_proto::{
    normalize_code, redact_code, RelayClientMessage, RelayError, RelayHttpInfo, RelayServerMessage,
    DEFAULT_PORT, MAX_WS_MESSAGE, PROTOCOL_VERSION, ROOM_LIFETIME_SECS, SESSION_IDLE_SECS,
};
use axum::{
    extract::{
        connect_info::ConnectInfo,
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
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
const JOIN_ATTEMPTS_WINDOW: Duration = Duration::from_secs(60);
const JOIN_ATTEMPTS_LIMIT: usize = 10;
// Per-source-IP abuse controls. A single public NAT can legitimately host a
// few rooms, so keep the active-room cap separate from the attempt window.
const IP_CREATE_WINDOW: Duration = Duration::from_secs(10 * 60);
const IP_CREATE_LIMIT: usize = 20;
const IP_ACTIVE_ROOMS_LIMIT: usize = 8;
const IP_JOIN_WINDOW: Duration = Duration::from_secs(60);
const IP_JOIN_LIMIT: usize = 60;

#[derive(Debug, Clone)]
struct Room {
    host: Option<PeerHandle>,
    controller: Option<PeerHandle>,
    created_at: Instant,
    last_activity: Instant,
    join_attempts: VecDeque<Instant>,
    creator_ip: IpAddr,
}

#[derive(Debug, Default)]
struct IpWindow {
    create_attempts: VecDeque<Instant>,
    join_attempts: VecDeque<Instant>,
    active_rooms: usize,
}

impl IpWindow {
    fn prune(&mut self, now: Instant) {
        retain_recent(&mut self.create_attempts, now, IP_CREATE_WINDOW);
        retain_recent(&mut self.join_attempts, now, IP_JOIN_WINDOW);
    }

    fn is_empty(&self) -> bool {
        self.active_rooms == 0 && self.create_attempts.is_empty() && self.join_attempts.is_empty()
    }
}

fn retain_recent(attempts: &mut VecDeque<Instant>, now: Instant, window: Duration) {
    while let Some(attempt) = attempts.front() {
        if now.duration_since(*attempt) >= window {
            attempts.pop_front();
        } else {
            break;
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

#[derive(Debug)]
struct RelayState {
    rooms: HashMap<String, Room>,
    ip_windows: HashMap<IpAddr, IpWindow>,
    next_peer: u64,
    max_rooms: usize,
    started_at: Instant,
}

impl RelayState {
    fn new(max_rooms: usize) -> Self {
        Self {
            rooms: HashMap::new(),
            ip_windows: HashMap::new(),
            next_peer: 1,
            max_rooms,
            started_at: Instant::now(),
        }
    }
}

#[derive(Clone)]
struct AppState {
    inner: Arc<Mutex<RelayState>>,
    trust_proxy: bool,
    p2p: Option<RendezvousServer>,
}

impl AppState {
    #[cfg(test)]
    fn new(max_rooms: usize) -> Self {
        Self::build(max_rooms, false, None)
    }

    fn with_p2p(max_rooms: usize, p2p: Option<RendezvousServer>) -> Self {
        Self::build(max_rooms, env_flag("AURORA_TRUST_PROXY"), p2p)
    }

    fn build(max_rooms: usize, trust_proxy: bool, p2p: Option<RendezvousServer>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(RelayState::new(max_rooms))),
            trust_proxy,
            p2p,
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

    let bind = std::env::var("AURORA_BIND").unwrap_or_else(|_| default_bind());
    match bind_is_loopback(&bind) {
        Some(true) => {}
        Some(false) => warn!(
            %bind,
            "relay is listening on a non-loopback plaintext address; terminate TLS at a reverse proxy and restrict access"
        ),
        None => warn!(
            %bind,
            "AURORA_BIND is not a literal IP socket address; verify it resolves to a loopback or private interface"
        ),
    }
    let max_rooms = std::env::var("AURORA_MAX_ROOMS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(MAX_ROOMS_DEFAULT);
    let p2p = start_p2p().await?;
    let state = AppState::with_p2p(max_rooms, p2p);
    spawn_janitor(state.clone());

    let app = router(state);
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    info!(%bind, max_rooms, "Aurora relay listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

async fn start_p2p() -> anyhow::Result<Option<RendezvousServer>> {
    let Some(bind) = std::env::var("AURORA_P2P_BIND")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let bind: SocketAddr = bind
        .parse()
        .context("AURORA_P2P_BIND must be a literal IP:PORT")?;
    let max_rooms = std::env::var("AURORA_P2P_MAX_ROOMS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(P2P_MAX_ROOMS_DEFAULT);
    let room_ttl = std::env::var("AURORA_P2P_ROOM_TTL_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .map(Duration::from_secs)
        .unwrap_or_else(|| Duration::from_secs(PROBE_TTL_SECS));
    let config = ServerConfig {
        max_rooms,
        room_ttl,
        ..ServerConfig::default()
    };
    let server = RendezvousServer::bind(bind, config).await?;
    let local = server.local_addr()?;
    info!(%local, max_rooms, room_ttl_secs = room_ttl.as_secs(), "Aurora P2P rendezvous listening");
    let runner = server.clone();
    tokio::spawn(async move {
        if let Err(error) = runner.run().await {
            warn!(%error, "Aurora P2P rendezvous stopped");
        }
    });
    Ok(Some(server))
}

fn default_bind() -> String {
    format!("127.0.0.1:{DEFAULT_PORT}")
}

/// Returns `Some(true)` for a literal loopback socket address, `Some(false)`
/// for a non-loopback one, and `None` when the value is not a literal address.
fn bind_is_loopback(bind: &str) -> Option<bool> {
    bind.parse::<SocketAddr>()
        .ok()
        .map(|addr| addr.ip().is_loopback())
}

fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(admin_page))
        .route("/admin", get(admin_page))
        .route("/app", get(browser_app))
        .route("/api/info", get(root))
        .route("/api/status", get(status))
        .route("/assets/{name}", get(asset))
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

const ADMIN_HTML: &str = include_str!("../assets/admin.html");
const APP_HTML: &str = include_str!("../assets/app.html");
const APP_JS: &str = include_str!("../assets/app.js");
const APP_CSS: &str = include_str!("../assets/app.css");
const WEB_CORE_WASM: &[u8] = include_bytes!("../assets/aurora_core.wasm");

async fn admin_page() -> Html<&'static str> {
    Html(ADMIN_HTML)
}

async fn browser_app() -> Html<&'static str> {
    Html(APP_HTML)
}

async fn asset(
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Result<Response, StatusCode> {
    let (content_type, body): (&'static str, &'static [u8]) = match name.as_str() {
        "app.js" => ("application/javascript; charset=utf-8", APP_JS.as_bytes()),
        "app.css" => ("text/css; charset=utf-8", APP_CSS.as_bytes()),
        "aurora_core.wasm" => ("application/wasm", WEB_CORE_WASM),
        _ => return Err(StatusCode::NOT_FOUND),
    };
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-store, must-revalidate"),
    );
    Ok((headers, body).into_response())
}

#[derive(Serialize)]
struct StatusResponse {
    service: &'static str,
    version: &'static str,
    protocol: u16,
    uptime_secs: u64,
    rooms: usize,
    max_rooms: usize,
    hosts: usize,
    controllers: usize,
    /// Seconds since the last relay activity, or `null` when no room has
    /// carried payload traffic yet. Never includes room codes or secrets.
    last_activity_secs: Option<u64>,
    p2p: P2pStatusInfo,
}

#[derive(Serialize)]
struct P2pStatusInfo {
    enabled: bool,
    rooms: usize,
    max_rooms: usize,
    probes: u64,
    rejected: u64,
    rate_limited: u64,
}

async fn status(State(state): State<AppState>) -> Result<Json<StatusResponse>, Response> {
    let guard = state
        .inner
        .lock()
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "relay lock poisoned").into_response())?;
    let now = Instant::now();
    let hosts = guard
        .rooms
        .values()
        .filter(|room| room.host.is_some())
        .count();
    let controllers = guard
        .rooms
        .values()
        .filter(|room| room.controller.is_some())
        .count();
    let last_activity_secs = guard
        .rooms
        .values()
        .map(|room| room.last_activity)
        .max()
        .map(|last| now.saturating_duration_since(last).as_secs());
    let p2p = match state.p2p.as_ref() {
        Some(server) => {
            let stats = server.stats();
            P2pStatusInfo {
                enabled: true,
                rooms: stats.rooms,
                max_rooms: stats.max_rooms,
                probes: stats.probes,
                rejected: stats.rejected,
                rate_limited: stats.rate_limited,
            }
        }
        None => P2pStatusInfo {
            enabled: false,
            rooms: 0,
            max_rooms: 0,
            probes: 0,
            rejected: 0,
            rate_limited: 0,
        },
    };
    Ok(Json(StatusResponse {
        service: "aurora-desk-relay",
        version: env!("CARGO_PKG_VERSION"),
        protocol: PROTOCOL_VERSION,
        uptime_secs: now.saturating_duration_since(guard.started_at).as_secs(),
        rooms: guard.rooms.len(),
        max_rooms: guard.max_rooms,
        hosts,
        controllers,
        last_activity_secs,
        p2p,
    }))
}

#[derive(Serialize)]
struct HealthResponse {
    #[serde(flatten)]
    relay: RelayHttpInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    p2p: Option<P2pHealthInfo>,
}

#[derive(Serialize)]
struct P2pHealthInfo {
    enabled: bool,
    rooms: usize,
    max_rooms: usize,
    probes: u64,
    rejected: u64,
    rate_limited: u64,
}

async fn health(State(state): State<AppState>) -> Result<Json<HealthResponse>, Response> {
    let guard = state
        .inner
        .lock()
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "relay lock poisoned").into_response())?;
    let p2p = state.p2p.as_ref().map(|server| {
        let stats = server.stats();
        P2pHealthInfo {
            enabled: true,
            rooms: stats.rooms,
            max_rooms: stats.max_rooms,
            probes: stats.probes,
            rejected: stats.rejected,
            rate_limited: stats.rate_limited,
        }
    });
    Ok(Json(HealthResponse {
        relay: RelayHttpInfo {
            service: "aurora-desk-relay".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            protocol: PROTOCOL_VERSION,
            rooms: guard.rooms.len(),
            max_rooms: guard.max_rooms,
        },
        p2p,
    }))
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    State(state): State<AppState>,
) -> Response {
    let peer_ip = resolve_client_ip(peer.ip(), &headers, state.trust_proxy);
    ws.max_message_size(MAX_WS_MESSAGE)
        .max_frame_size(MAX_WS_MESSAGE)
        .on_upgrade(move |socket| handle_socket(socket, state, peer_ip))
}

/// Behind a trusted reverse proxy, the socket peer is the proxy itself.
/// Only honor forwarding headers when explicitly opted in.
fn resolve_client_ip(peer: IpAddr, headers: &HeaderMap, trust_proxy: bool) -> IpAddr {
    if !trust_proxy {
        return peer;
    }
    if let Some(value) = headers
        .get("x-real-ip")
        .and_then(|value| value.to_str().ok())
    {
        if let Some(ip) = parse_forwarded_ip(value) {
            return ip;
        }
    }
    if let Some(value) = headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
    {
        // A trusted proxy appends the real peer address. Taking the first
        // entry would let a client spoof its own address through Nginx-style
        // `$proxy_add_x_forwarded_for`.
        let candidate = value.rsplit(',').next().unwrap_or(value).trim();
        if let Some(ip) = parse_forwarded_ip(candidate) {
            return ip;
        }
    }
    peer
}

fn parse_forwarded_ip(value: &str) -> Option<IpAddr> {
    let value = value.trim().trim_matches('"');
    if let Ok(ip) = value.parse::<IpAddr>() {
        return Some(ip);
    }
    value.parse::<SocketAddr>().ok().map(|addr| addr.ip())
}

fn env_flag(name: &str) -> bool {
    matches!(
        std::env::var(name).as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes") | Ok("on")
    )
}

async fn handle_socket(socket: WebSocket, state: AppState, peer_ip: IpAddr) {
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
        RelayClientMessage::Create { code } => match create_room(&state, &code, &tx, peer_ip) {
            Ok((code, peer)) => {
                let created = RelayServerMessage::Created {
                    code: code.clone(),
                    expires_in_secs: ROOM_LIFETIME_SECS,
                };
                if tx.send(created).await.is_err() {
                    leave_room(&state, &code, Role::Host, peer.id);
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
        RelayClientMessage::Join { code } => match join_room(&state, &code, &tx, peer_ip) {
            Ok((code, peer)) => {
                let joined = RelayServerMessage::Joined { code: code.clone() };
                if tx.send(joined).await.is_err() {
                    leave_room(&state, &code, Role::Controller, peer.id);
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
    info!(code = %redact_code(&code), role = role.as_str(), ip = %peer_ip, "peer joined room");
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
    peer_ip: IpAddr,
) -> Result<(String, PeerHandle), RelayError> {
    let mut guard = state.inner.lock().map_err(|_| RelayError::Conflict)?;
    let now = Instant::now();
    let window = guard.ip_windows.entry(peer_ip).or_default();
    window.prune(now);
    if window.create_attempts.len() >= IP_CREATE_LIMIT
        || window.active_rooms >= IP_ACTIVE_ROOMS_LIMIT
    {
        return Err(RelayError::RateLimited);
    }
    window.create_attempts.push_back(now);

    let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?;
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
    guard.rooms.insert(
        code.clone(),
        Room {
            host: Some(peer.clone()),
            controller: None,
            created_at: now,
            last_activity: now,
            join_attempts: VecDeque::new(),
            creator_ip: peer_ip,
        },
    );
    if let Some(window) = guard.ip_windows.get_mut(&peer_ip) {
        window.active_rooms += 1;
    }
    Ok((code, peer))
}

fn join_room(
    state: &AppState,
    code: &str,
    tx: &mpsc::Sender<RelayServerMessage>,
    peer_ip: IpAddr,
) -> Result<(String, PeerHandle), RelayError> {
    let mut guard = state.inner.lock().map_err(|_| RelayError::Conflict)?;
    let now = Instant::now();
    let window = guard.ip_windows.entry(peer_ip).or_default();
    window.prune(now);
    if window.join_attempts.len() >= IP_JOIN_LIMIT {
        return Err(RelayError::RateLimited);
    }
    window.join_attempts.push_back(now);

    let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?;
    let next_peer = guard.next_peer;
    {
        let Some(room) = guard.rooms.get_mut(&code) else {
            return Err(RelayError::RoomMissing);
        };
        if room.controller.is_some() {
            return Err(RelayError::RoomFull);
        }
        retain_recent(&mut room.join_attempts, now, JOIN_ATTEMPTS_WINDOW);
        if room.join_attempts.len() >= JOIN_ATTEMPTS_LIMIT {
            return Err(RelayError::RateLimited);
        }
        room.join_attempts.push_back(now);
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
        }
        Role::Controller => {
            room.controller = None;
            if let Some(host) = room.host.as_ref() {
                let _ = host.tx.try_send(RelayServerMessage::PeerLeft);
            }
            return;
        }
    }
    remove_room(&mut guard, code);
}

fn remove_room(state: &mut RelayState, code: &str) -> Option<Room> {
    let room = state.rooms.remove(code)?;
    if let Some(window) = state.ip_windows.get_mut(&room.creator_ip) {
        window.active_rooms = window.active_rooms.saturating_sub(1);
    }
    Some(room)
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
            let expired: Vec<String> = guard
                .rooms
                .iter()
                .filter(|(_, room)| {
                    now.duration_since(room.created_at).as_secs() >= ROOM_LIFETIME_SECS
                        || (room.controller.is_none()
                            && now.duration_since(room.last_activity).as_secs()
                                >= SESSION_IDLE_SECS)
                })
                .map(|(code, _)| code.clone())
                .collect();
            for code in expired {
                debug!(code = %redact_code(&code), "expiring room");
                remove_room(&mut guard, &code);
            }
            guard.ip_windows.retain(|_, window| {
                window.prune(now);
                !window.is_empty()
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

    #[test]
    fn default_bind_is_loopback_and_non_loopback_is_flagged() {
        assert_eq!(default_bind(), "127.0.0.1:8765");
        assert_eq!(bind_is_loopback(&default_bind()), Some(true));
        assert_eq!(bind_is_loopback("127.0.0.1:18765"), Some(true));
        assert_eq!(bind_is_loopback("[::1]:8765"), Some(true));
        assert_eq!(bind_is_loopback("0.0.0.0:8765"), Some(false));
        assert_eq!(bind_is_loopback("192.168.1.10:8765"), Some(false));
        assert_eq!(bind_is_loopback("localhost:8765"), None);
    }

    #[tokio::test]
    async fn create_join_and_room_limits() {
        let state = AppState::new(2);
        let (host_tx, mut host_rx) = mpsc::channel(8);
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8);
        let ip = "127.0.0.1".parse().unwrap();
        let (host, _) = create_room(&state, "ABC-DEF-GHJ", &host_tx, ip).unwrap();
        assert_eq!(host, "ABC-DEF-GHJ");
        assert!(matches!(
            create_room(&state, "ABC-DEF-GHJ", &host_tx, ip),
            Err(RelayError::Conflict)
        ));
        let (code, peer) = join_room(&state, "ABC-DEF-GHJ", &ctrl_tx, ip).unwrap();
        assert_eq!(code, "ABC-DEF-GHJ");
        assert_eq!(peer.id, 2);
        notify_peer(&state, &code, Role::Host, RelayServerMessage::PeerJoined).await;
        assert_eq!(
            host_rx.recv().await.unwrap(),
            RelayServerMessage::PeerJoined
        );
        assert!(matches!(
            join_room(&state, "ABC-DEF-GHJ", &ctrl_tx, ip),
            Err(RelayError::RoomFull)
        ));
    }

    #[test]
    fn repeated_join_attempts_are_rate_limited_per_room() {
        let state = AppState::new(2);
        let (host_tx, _host_rx) = mpsc::channel(16);
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8);
        let ip = "127.0.0.1".parse().unwrap();
        create_room(&state, "ABC-DEF-GHJ", &host_tx, ip).unwrap();
        for _ in 0..JOIN_ATTEMPTS_LIMIT {
            let (_, peer) = join_room(&state, "ABC-DEF-GHJ", &ctrl_tx, ip).unwrap();
            leave_room(&state, "ABC-DEF-GHJ", Role::Controller, peer.id);
        }
        assert!(matches!(
            join_room(&state, "ABC-DEF-GHJ", &ctrl_tx, ip),
            Err(RelayError::RateLimited)
        ));
    }

    #[test]
    fn join_attempts_are_rate_limited_per_source_ip_across_rooms() {
        let state = AppState::new(4);
        let (tx, _rx) = mpsc::channel(8);
        let attacker: IpAddr = "203.0.113.9".parse().unwrap();
        for _ in 0..IP_JOIN_LIMIT {
            assert!(matches!(
                join_room(&state, "ABC-DEF-GHJ", &tx, attacker),
                Err(RelayError::RoomMissing)
            ));
        }
        assert!(matches!(
            join_room(&state, "ABC-DEF-GHJ", &tx, attacker),
            Err(RelayError::RateLimited)
        ));
        let other: IpAddr = "198.51.100.7".parse().unwrap();
        assert!(matches!(
            join_room(&state, "ABC-DEF-GHJ", &tx, other),
            Err(RelayError::RoomMissing)
        ));
    }

    #[test]
    fn active_room_quota_is_enforced_per_source_ip() {
        let state = AppState::new(64);
        let (tx, _rx) = mpsc::channel(8);
        let ip: IpAddr = "203.0.113.10".parse().unwrap();
        let mut peers = Vec::new();
        for index in 0..IP_ACTIVE_ROOMS_LIMIT {
            let digit = (b'2' + index as u8) as char;
            let code = format!("ABC-DEF-G{digit}{digit}");
            let (_, peer) = create_room(&state, &code, &tx, ip).unwrap();
            peers.push((code, peer));
        }
        assert!(matches!(
            create_room(&state, "ABC-DEF-G92", &tx, ip),
            Err(RelayError::RateLimited)
        ));
        let (code, peer) = peers.pop().unwrap();
        leave_room(&state, &code, Role::Host, peer.id);
        assert!(create_room(&state, "ABC-DEF-G92", &tx, ip).is_ok());
    }

    #[test]
    fn create_attempt_window_is_enforced_per_source_ip() {
        let state = AppState::new(64);
        let (tx, _rx) = mpsc::channel(8);
        let ip: IpAddr = "203.0.113.11".parse().unwrap();
        for index in 0..IP_CREATE_LIMIT {
            let letter = aurora_proto::CODE_ALPHABET[index] as char;
            let code = format!("AB{letter}-DEF-G22");
            let (_, peer) = create_room(&state, &code, &tx, ip).unwrap();
            leave_room(&state, &code, Role::Host, peer.id);
        }
        assert!(matches!(
            create_room(&state, "ABC-DEF-G92", &tx, ip),
            Err(RelayError::RateLimited)
        ));
    }

    #[test]
    fn forwarded_for_is_ignored_unless_proxy_is_trusted() {
        use axum::http::{HeaderName, HeaderValue};
        let peer: IpAddr = "127.0.0.1".parse().unwrap();
        let headers: HeaderMap = [(
            HeaderName::from_static("x-forwarded-for"),
            HeaderValue::from_static("203.0.113.5, 10.0.0.2"),
        )]
        .into_iter()
        .collect();
        assert_eq!(resolve_client_ip(peer, &headers, false), peer);
        assert_eq!(
            resolve_client_ip(peer, &headers, true),
            "10.0.0.2".parse::<IpAddr>().unwrap()
        );
        let real_ip: HeaderMap = [(
            HeaderName::from_static("x-real-ip"),
            HeaderValue::from_static("198.51.100.8"),
        )]
        .into_iter()
        .collect();
        assert_eq!(
            resolve_client_ip(peer, &real_ip, true),
            "198.51.100.8".parse::<IpAddr>().unwrap()
        );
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
            create_room(&state, "ABC", &tx, "127.0.0.1".parse().unwrap()),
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
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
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
    async fn health_reports_optional_p2p_rendezvous() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let p2p = RendezvousServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            ServerConfig {
                max_rooms: 7,
                ..ServerConfig::default()
            },
        )
        .await
        .unwrap();
        let app = router(AppState::with_p2p(4, Some(p2p)));
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });

        let body: serde_json::Value = reqwest::get(format!("http://{addr}/health"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(body["service"], "aurora-desk-relay");
        assert_eq!(body["p2p"]["enabled"], true);
        assert_eq!(body["p2p"]["max_rooms"], 7);
        assert_eq!(body["p2p"]["rooms"], 0);
        server.abort();
    }

    #[tokio::test]
    async fn websocket_rejects_missing_room_and_third_participant() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(AppState::new(4));
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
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
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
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

    async fn spawn_http_server(state: AppState) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(state);
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        (addr, server)
    }

    #[tokio::test]
    async fn web_console_and_browser_assets_are_served_same_origin() {
        let (addr, server) = spawn_http_server(AppState::new(4)).await;

        for path in ["/", "/admin", "/app"] {
            let response = reqwest::get(format!("http://{addr}{path}")).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert!(response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .starts_with("text/html"));
            let body = response.text().await.unwrap();
            assert!(body.contains("Aurora Desk"));
            if path == "/app" {
                assert!(body.contains("Firefox"));
                assert!(body.contains("Safari 未实机"));
            }
        }

        let css = reqwest::get(format!("http://{addr}/assets/app.css"))
            .await
            .unwrap();
        assert!(css
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .starts_with("text/css"));
        let css = css.text().await.unwrap();
        assert!(!css.contains("@import"));
        assert!(css.contains("[hidden]"));
        assert!(css.contains("display: none !important"));

        let js = reqwest::get(format!("http://{addr}/assets/app.js"))
            .await
            .unwrap();
        assert!(js
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .starts_with("application/javascript"));
        let js = js.text().await.unwrap();
        assert!(js.contains("aurora_core.wasm"));
        assert!(js.contains("textContent") || js.contains("textContent"));
        assert!(!js.contains("innerHTML"));
        assert!(js.contains("expectedCode"));
        assert!(js.contains("session_code"));

        let wasm = reqwest::get(format!("http://{addr}/assets/aurora_core.wasm"))
            .await
            .unwrap();
        assert_eq!(
            wasm.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/wasm")
        );
        let wasm = wasm.bytes().await.unwrap();
        assert!(wasm.len() > 100_000);
        assert_eq!(&wasm[..4], b"\0asm");

        let missing = reqwest::get(format!("http://{addr}/assets/..%2Fsecret"))
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        server.abort();
    }

    #[tokio::test]
    async fn status_endpoint_reports_counts_without_room_codes_or_secrets() {
        let state = AppState::new(4);
        let (host_tx, _host_rx) = mpsc::channel(8);
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8);
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        create_room(&state, "ABC-DEF-GHJ", &host_tx, ip).unwrap();
        join_room(&state, "ABC-DEF-GHJ", &ctrl_tx, ip).unwrap();
        let (addr, server) = spawn_http_server(state).await;

        let response = reqwest::get(format!("http://{addr}/api/status"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.text().await.unwrap();
        assert!(!body.contains("ABC-DEF-GHJ"));
        assert!(!body.to_lowercase().contains("password"));
        assert!(!body.to_lowercase().contains("psk"));
        let status: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(status["service"], "aurora-desk-relay");
        assert_eq!(status["protocol"], PROTOCOL_VERSION);
        assert_eq!(status["rooms"], 1);
        assert_eq!(status["max_rooms"], 4);
        assert_eq!(status["hosts"], 1);
        assert_eq!(status["controllers"], 1);
        assert_eq!(status["p2p"]["enabled"], false);
        assert!(status["uptime_secs"].as_u64().is_some());
        assert!(status["last_activity_secs"].as_u64().is_some());

        let info: serde_json::Value = reqwest::get(format!("http://{addr}/api/info"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(info["service"], "aurora-desk-relay");
        assert_eq!(info["protocol"], PROTOCOL_VERSION);

        server.abort();
    }

    #[tokio::test]
    async fn concurrent_status_requests_are_independent() {
        let state = AppState::new(8);
        let (host_tx, _host_rx) = mpsc::channel(8);
        create_room(
            &state,
            "ABC-DEF-GHJ",
            &host_tx,
            "127.0.0.1".parse().unwrap(),
        )
        .unwrap();
        let (addr, server) = spawn_http_server(state).await;
        let mut tasks = Vec::new();
        for _ in 0..12 {
            tasks.push(tokio::spawn(async move {
                let response = reqwest::get(format!("http://{addr}/api/status"))
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                let value: serde_json::Value = response.json().await.unwrap();
                assert_eq!(value["rooms"], 1);
                assert_eq!(value["protocol"], PROTOCOL_VERSION);
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        server.abort();
    }
}
