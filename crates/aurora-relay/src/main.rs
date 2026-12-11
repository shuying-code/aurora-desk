mod admin;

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
    DEFAULT_PORT, MAX_WIRE_PAYLOAD, MAX_WS_MESSAGE, PROTOCOL_VERSION, ROOM_LIFETIME_SECS,
    SESSION_IDLE_SECS,
};
use axum::{
    extract::{
        connect_info::ConnectInfo,
        ws::{Message, WebSocket, WebSocketUpgrade},
        DefaultBodyLimit, State,
    },
    http::{header, uri::Authority, HeaderMap, HeaderValue, StatusCode, Uri},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    serve::ListenerExt,
    Json, Router,
};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::admin::{AdminAuth, AdminLoginError};
use crate::admin::{ChangePasswordError, load_password_hash, resolve_config_path};

const MAX_ROOMS_DEFAULT: usize = 512;
const P2P_PORT_DEFAULT: u16 = aurora_proto::DEFAULT_PORT;
/// Every relay payload is one complete Noise transport message, so the wire
/// limit is 65,535 bytes including the 16-byte AEAD tag.
const MAX_PAYLOAD_BYTES: usize = MAX_WIRE_PAYLOAD + 16;
// Frame chunks dominate traffic; count bytes, not messages, so a 20 fps
// 1600x900 stream does not trip the limiter. This is ~16 MiB/s sustained.
const RATE_BYTES_PER_SECOND: f64 = 16.0 * 1024.0 * 1024.0;
const RATE_BYTE_BURST: f64 = 24.0 * 1024.0 * 1024.0;
// Keep relay buffering bounded so a slow client cannot accumulate hundreds of
// encrypted frame chunks in memory. A short queue (~0.8s of video at 20 fps
// worst-case, never exceeding 16 x ~65 KiB per peer) absorbs transient TCP
// stalls as brief, recoverable latency instead of relay-forced frame drops;
// beyond this limit the sender's socket stops being read, so backpressure
// still applies instead of queueing seconds of stale screen data.
const OUTBOUND_QUEUE: usize = 16;
const JOIN_ATTEMPTS_WINDOW: Duration = Duration::from_secs(60);
const JOIN_ATTEMPTS_LIMIT: usize = 10;
// Per-source-IP abuse controls. A single public NAT can legitimately host a
// few rooms, so keep the active-room cap separate from the attempt window.
const IP_CREATE_WINDOW: Duration = Duration::from_secs(10 * 60);
const IP_CREATE_LIMIT: usize = 20;
const IP_ACTIVE_ROOMS_LIMIT: usize = 8;
const IP_JOIN_WINDOW: Duration = Duration::from_secs(60);
const IP_JOIN_LIMIT: usize = 60;
const ADMIN_COOKIE_NAME: &str = "aurora_admin_session";

#[derive(Debug, Clone)]
struct Room {
    shared: Option<SharedRoom>,
    host: Option<PeerHandle>,
    controller: Option<PeerHandle>,
    created_at: Instant,
    last_activity: Instant,
    join_attempts: VecDeque<Instant>,
    creator_ip: IpAddr,
}

#[derive(Clone)]
struct SharedRoom {
    token: [u8; 32],
    slots: [Option<HostSlot>; aurora_proto::MAX_ROOM_CLIENTS],
}

impl std::fmt::Debug for SharedRoom {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SharedRoom")
            .field("slots", &self.slots)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
struct HostSlot {
    host: PeerHandle,
    controller: Option<PeerHandle>,
}

impl Room {
    fn controller_count(&self) -> usize {
        match &self.shared {
            Some(shared) => shared
                .slots
                .iter()
                .flatten()
                .filter(|slot| slot.controller.is_some())
                .count(),
            None => usize::from(self.controller.is_some()),
        }
    }

    fn primary_controller(&self) -> Option<&PeerHandle> {
        match &self.shared {
            Some(shared) => shared.slots[0].as_ref()?.controller.as_ref(),
            None => self.controller.as_ref(),
        }
    }

    fn can_control(&self) -> bool {
        match &self.shared {
            Some(shared) => shared.slots[0]
                .as_ref()
                .is_some_and(|slot| slot.controller.is_none()),
            None => self.host.is_some() && self.controller.is_none(),
        }
    }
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
enum PeerOutbound {
    Json(RelayServerMessage),
    Payload(Bytes),
}

#[derive(Debug, Clone)]
struct PeerHandle {
    id: u64,
    tx: mpsc::Sender<PeerOutbound>,
    ip: IpAddr,
    connected_at: Instant,
}

impl PeerHandle {
    async fn send(&self, message: RelayServerMessage) -> anyhow::Result<()> {
        self.tx
            .send(PeerOutbound::Json(message))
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
    admin: AdminAuth,
    rate_limit_bps: f64,
    rate_burst_bytes: f64,
    /// Extra browser origins allowed to open `/ws`. Empty keeps the secure
    /// same-origin default for `/app`; native clients send no Origin header.
    allowed_origins: Vec<String>,
}

impl AppState {
    #[cfg(test)]
    fn new(max_rooms: usize) -> Self {
        Self::build(
            max_rooms,
            false,
            None,
            AdminAuth::disabled(),
            Vec::new(),
            RATE_BYTES_PER_SECOND,
            RATE_BYTE_BURST,
        )
    }

    #[cfg(test)]
    fn with_p2p(max_rooms: usize, p2p: Option<RendezvousServer>) -> Self {
        Self::with_p2p_and_admin(max_rooms, p2p, AdminAuth::disabled())
    }

    fn with_p2p_and_admin(
        max_rooms: usize,
        p2p: Option<RendezvousServer>,
        admin: AdminAuth,
    ) -> Self {
        Self::build(
            max_rooms,
            env_flag("AURORA_TRUST_PROXY"),
            p2p,
            admin,
            allowed_origins_from_env(),
            env_positive_number("AURORA_RELAY_RATE_LIMIT_BPS").unwrap_or(RATE_BYTES_PER_SECOND),
            env_positive_number("AURORA_RELAY_RATE_BURST_BYTES").unwrap_or(RATE_BYTE_BURST),
        )
    }

    #[cfg(test)]
    fn with_admin(max_rooms: usize, admin: AdminAuth) -> Self {
        Self::build(
            max_rooms,
            false,
            None,
            admin,
            Vec::new(),
            RATE_BYTES_PER_SECOND,
            RATE_BYTE_BURST,
        )
    }

    fn build(
        max_rooms: usize,
        trust_proxy: bool,
        p2p: Option<RendezvousServer>,
        admin: AdminAuth,
        allowed_origins: Vec<String>,
        rate_limit_bps: f64,
        rate_burst_bytes: f64,
    ) -> Self {
        Self {
            inner: Arc::new(Mutex::new(RelayState::new(max_rooms))),
            trust_proxy,
            p2p,
            admin,
            allowed_origins,
            rate_limit_bps,
            rate_burst_bytes,
        }
    }
}

/// Parses a strictly positive finite number from an environment variable;
/// `None` keeps the built-in default. A present-but-invalid value is reported
/// by the caller so operators notice configuration mistakes.
fn env_positive_number(name: &str) -> Option<f64> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
}

fn env_set_nonempty(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| !value.trim().is_empty())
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
    if env_set_nonempty("AURORA_RELAY_RATE_LIMIT_BPS")
        && env_positive_number("AURORA_RELAY_RATE_LIMIT_BPS").is_none()
    {
        warn!("AURORA_RELAY_RATE_LIMIT_BPS is set but not a positive number of bytes per second; using the default");
    }
    if env_set_nonempty("AURORA_RELAY_RATE_BURST_BYTES")
        && env_positive_number("AURORA_RELAY_RATE_BURST_BYTES").is_none()
    {
        warn!("AURORA_RELAY_RATE_BURST_BYTES is set but not a positive number of bytes; using the default");
    }
    let admin = load_admin_auth()?;
    if admin.is_enabled() {
        if admin.password_change_required() {
            warn!(
                "using built-in default password ({}); administrator must change password on first login",
                admin::DEFAULT_PASSWORD
            );
        } else {
            info!("administrator console authentication enabled");
        }
    }
    let p2p = start_p2p().await?;
    let state = AppState::with_p2p_and_admin(max_rooms, p2p, admin);
    spawn_janitor(state.clone());

    let app = router(state);
    let listener = tokio::net::TcpListener::bind(&bind)
        .await?
        .tap_io(|stream| {
            if let Err(error) = stream.set_nodelay(true) {
                debug!(%error, "could not set TCP_NODELAY");
            }
        });
    info!(%bind, max_rooms, "Aurora relay listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

/// Start the P2P rendezvous service. Enabled by default; set
/// `AURORA_P2P_ENABLED=0` to disable. The bind address defaults to
/// `0.0.0.0:8765` (same port as the relay) and can be overridden via `AURORA_P2P_BIND`.
async fn start_p2p() -> anyhow::Result<Option<RendezvousServer>> {
    if let Ok(value) = std::env::var("AURORA_P2P_ENABLED") {
        if matches!(value.trim().to_lowercase().as_str(), "0" | "false" | "off") {
            info!("P2P rendezvous disabled via AURORA_P2P_ENABLED");
            return Ok(None);
        }
    }
    let bind: SocketAddr = std::env::var("AURORA_P2P_BIND")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("0.0.0.0:{P2P_PORT_DEFAULT}"))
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
    // Listen on every interface so LAN clients can reach the relay by IP.
    // Operators exposing the relay to the internet should still terminate TLS
    // at a reverse proxy bound to a private/loopback interface.
    format!("0.0.0.0:{DEFAULT_PORT}")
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
        .route("/api/admin/session", get(admin_session))
        .route("/api/admin/login", post(admin_login))
        .route("/api/admin/logout", post(admin_logout))
        .route("/api/admin/change-password", post(admin_change_password))
        .route("/api/admin/overview", get(admin_overview))
        .route("/assets/{name}", get(asset))
        .route("/assets/icons/{name}", get(icon))
        .route("/manifest.webmanifest", get(web_manifest))
        .route("/sw.js", get(service_worker))
        .route("/favicon.ico", get(favicon))
        .route("/health", get(health))
        .route("/ws", get(ws_handler))
        .layer(DefaultBodyLimit::max(8 * 1024))
        .layer(middleware::from_fn(security_headers))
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
const ADMIN_JS: &str = include_str!("../assets/admin.js");
const APP_HTML: &str = include_str!("../assets/app.html");
const APP_JS: &str = include_str!("../assets/app.js");
const APP_CSS: &str = include_str!("../assets/app.css");
const WEB_CORE_WASM: &[u8] = include_bytes!("../assets/aurora_core.wasm");
const APP_MANIFEST: &str = include_str!("../assets/manifest.webmanifest");
const SERVICE_WORKER_JS: &str = include_str!("../assets/sw.js");
const ICON_192: &[u8] = include_bytes!("../assets/icons/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../assets/icons/icon-512.png");
const ICON_MASKABLE_512: &[u8] = include_bytes!("../assets/icons/icon-maskable-512.png");
const APPLE_TOUCH_ICON: &[u8] = include_bytes!("../assets/icons/apple-touch-icon-180.png");

async fn admin_page() -> Response {
    html_response(ADMIN_HTML)
}

async fn browser_app() -> Response {
    html_response(APP_HTML)
}

fn html_response(body: &'static str) -> Response {
    let mut response = Html(body).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn security_headers(request: axum::extract::Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'self'; img-src 'self' data: blob:; script-src 'self' 'wasm-unsafe-eval'; \
             style-src 'self'; connect-src 'self' ws: wss:; object-src 'none'; \
             frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        ),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=(), usb=()"),
    );
    response
}

async fn asset(
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Result<Response, StatusCode> {
    let (content_type, body): (&'static str, &'static [u8]) = match name.as_str() {
        "admin.js" => ("application/javascript; charset=utf-8", ADMIN_JS.as_bytes()),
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

async fn web_manifest() -> Response {
    static_response(
        "application/manifest+json; charset=utf-8",
        APP_MANIFEST.as_bytes(),
    )
}

async fn service_worker() -> Response {
    static_response(
        "text/javascript; charset=utf-8",
        SERVICE_WORKER_JS.as_bytes(),
    )
}

async fn favicon() -> Response {
    static_response("image/png", ICON_192)
}

async fn icon(
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Result<Response, StatusCode> {
    let body: &'static [u8] = match name.as_str() {
        "icon-192.png" => ICON_192,
        "icon-512.png" => ICON_512,
        "icon-maskable-512.png" => ICON_MASKABLE_512,
        "apple-touch-icon-180.png" => APPLE_TOUCH_ICON,
        _ => return Err(StatusCode::NOT_FOUND),
    };
    Ok(static_response("image/png", body))
}

fn static_response(content_type: &'static str, body: &'static [u8]) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-store, must-revalidate"),
    );
    (headers, body).into_response()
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
    sessions: Vec<SessionInfo>,
}

#[derive(Serialize)]
struct SessionInfo {
    host_ip: Option<String>,
    controller_ip: Option<String>,
    host_name: Option<String>,
    controller_name: Option<String>,
    connected_secs: u64,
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
    Ok(Json(build_status(&state, &guard, Instant::now())))
}

fn build_status(state: &AppState, guard: &RelayState, now: Instant) -> StatusResponse {
    let hosts = guard
        .rooms
        .values()
        .filter(|room| room.host.is_some())
        .count();
    let controllers = guard.rooms.values().map(Room::controller_count).sum();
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
    let sessions: Vec<SessionInfo> = guard
        .rooms
        .values()
        .filter_map(|room| {
            let host = room.host.as_ref()?;
            Some(SessionInfo {
                host_ip: Some(host.ip.to_string()),
                controller_ip: room.controller.as_ref().map(|c| c.ip.to_string()),
                host_name: None,
                controller_name: None,
                connected_secs: now
                    .saturating_duration_since(host.connected_at)
                    .as_secs(),
            })
        })
        .collect();
    StatusResponse {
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
        sessions,
    }
}

#[derive(Serialize)]
struct AdminOverviewResponse {
    status: StatusResponse,
    sessions: Vec<AdminSessionInfo>,
}

#[derive(Serialize)]
struct AdminSessionInfo {
    session_code: String,
    phase: &'static str,
    can_control: bool,
    clients: usize,
    created_secs_ago: u64,
    idle_secs: u64,
    host: Option<AdminPeerInfo>,
    controller: Option<AdminPeerInfo>,
}

#[derive(Serialize)]
struct AdminPeerInfo {
    ip: String,
    connected_secs: u64,
}

#[derive(Serialize)]
struct AdminSessionResponse {
    enabled: bool,
    authenticated: bool,
    username: Option<String>,
    idle_timeout_secs: u64,
    password_change_required: bool,
}

#[derive(Deserialize)]
struct AdminLoginRequest {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct AdminLoginResponse {
    authenticated: bool,
    username: String,
    idle_timeout_secs: u64,
    password_change_required: bool,
}

#[derive(Deserialize)]
struct AdminChangePasswordRequest {
    old_password: String,
    new_password: String,
}

async fn admin_session(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let enabled = state.admin.is_enabled();
    let token = admin_cookie_token(&headers);
    let authenticated = token
        .as_deref()
        .is_some_and(|token| state.admin.validate(token));
    let cookie = if authenticated {
        token
            .as_deref()
            .map(|token| admin_session_cookie(token, request_is_https(&headers, state.trust_proxy)))
    } else if token.is_some() {
        Some(clear_admin_session_cookie(request_is_https(
            &headers,
            state.trust_proxy,
        )))
    } else {
        None
    };
    admin_json(
        AdminSessionResponse {
            enabled,
            authenticated,
            username: authenticated.then(|| state.admin.username().unwrap_or_default().to_string()),
            idle_timeout_secs: admin::SESSION_IDLE.as_secs(),
            password_change_required: state.admin.password_change_required(),
        },
        cookie,
    )
}

async fn admin_login(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(request): Json<AdminLoginRequest>,
) -> Response {
    let peer_ip = resolve_client_ip(peer.ip(), &headers, state.trust_proxy);
    if request.username.chars().count() > 64 || request.password.chars().count() > 128 {
        return admin_error(StatusCode::UNAUTHORIZED, "用户名或密码错误");
    }
    match state
        .admin
        .login(&request.username, &request.password, peer_ip)
    {
        Ok(result) => {
            info!(ip = %peer_ip, "administrator signed in");
            let secure = request_is_https(&headers, state.trust_proxy);
            admin_json(
                AdminLoginResponse {
                    authenticated: true,
                    username: state.admin.username().unwrap_or_default().to_string(),
                    idle_timeout_secs: admin::SESSION_IDLE.as_secs(),
                    password_change_required: result.password_change_required,
                },
                Some(admin_session_cookie(&result.token, secure)),
            )
        }
        Err(AdminLoginError::Disabled) => admin_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "管理员登录尚未配置，请设置 AURORA_ADMIN_PASSWORD",
        ),
        Err(AdminLoginError::RateLimited) => {
            warn!(ip = %peer_ip, "administrator login rate limited");
            admin_error(StatusCode::TOO_MANY_REQUESTS, "登录尝试过多，请稍后再试")
        }
        Err(AdminLoginError::InvalidCredentials) => {
            warn!(ip = %peer_ip, "administrator login failed");
            admin_error(StatusCode::UNAUTHORIZED, "用户名或密码错误")
        }
        Err(AdminLoginError::Unavailable) => {
            admin_error(StatusCode::INTERNAL_SERVER_ERROR, "管理员登录暂不可用")
        }
    }
}

async fn admin_logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = admin_cookie_token(&headers) {
        state.admin.logout(&token);
    }
    admin_json(
        serde_json::json!({ "ok": true }),
        Some(clear_admin_session_cookie(request_is_https(
            &headers,
            state.trust_proxy,
        ))),
    )
}

async fn admin_change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<AdminChangePasswordRequest>,
) -> Response {
    let token = match admin_cookie_token(&headers) {
        Some(token) if state.admin.validate(&token) => token,
        _ => return admin_error(StatusCode::UNAUTHORIZED, "请先登录"),
    };
    if request.old_password.chars().count() > 128 || request.new_password.chars().count() > 128 {
        return admin_error(StatusCode::BAD_REQUEST, "密码长度无效");
    }
    match state
        .admin
        .change_password(&request.old_password, &request.new_password)
    {
        Ok(()) => {
            info!("administrator password changed");
            // Refresh the session cookie after a successful password change
            let secure = request_is_https(&headers, state.trust_proxy);
            admin_json(
                serde_json::json!({ "ok": true }),
                Some(admin_session_cookie(&token, secure)),
            )
        }
        Err(ChangePasswordError::InvalidOldPassword) => {
            warn!("administrator password change failed: wrong old password");
            admin_error(StatusCode::UNAUTHORIZED, "原密码错误")
        }
        Err(ChangePasswordError::InvalidNewPassword) => {
            admin_error(StatusCode::BAD_REQUEST, "新密码长度必须为 12–128 个字符")
        }
        Err(ChangePasswordError::Unavailable) => {
            admin_error(StatusCode::INTERNAL_SERVER_ERROR, "修改密码暂不可用")
        }
        Err(ChangePasswordError::IoError) => {
            warn!("administrator password change failed: could not persist hash file");
            admin_error(StatusCode::INTERNAL_SERVER_ERROR, "无法保存新密码，请检查磁盘权限")
        }
    }
}

async fn admin_overview(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(token) = admin_cookie_token(&headers) else {
        return admin_error(StatusCode::UNAUTHORIZED, "请先登录管理员控制台");
    };
    if !state.admin.validate(&token) {
        return admin_error(StatusCode::UNAUTHORIZED, "登录已过期，请重新登录");
    }
    let guard = match state.inner.lock() {
        Ok(guard) => guard,
        Err(_) => {
            return admin_error(StatusCode::INTERNAL_SERVER_ERROR, "relay lock poisoned");
        }
    };
    let now = Instant::now();
    let status = build_status(&state, &guard, now);
    let mut rooms: Vec<_> = guard.rooms.iter().collect();
    rooms.sort_by(|(_, left), (_, right)| right.created_at.cmp(&left.created_at));
    let sessions = rooms
        .into_iter()
        .map(|(code, room)| AdminSessionInfo {
            session_code: code.clone(),
            phase: if room.controller_count() != 0 {
                "connected"
            } else {
                "waiting"
            },
            can_control: room.can_control(),
            clients: room.controller_count(),
            created_secs_ago: now.saturating_duration_since(room.created_at).as_secs(),
            idle_secs: now.saturating_duration_since(room.last_activity).as_secs(),
            host: room.host.as_ref().map(|peer| AdminPeerInfo {
                ip: peer.ip.to_string(),
                connected_secs: now.saturating_duration_since(peer.connected_at).as_secs(),
            }),
            controller: room.primary_controller().map(|peer| AdminPeerInfo {
                ip: peer.ip.to_string(),
                connected_secs: now.saturating_duration_since(peer.connected_at).as_secs(),
            }),
        })
        .collect();
    drop(guard);
    let secure = request_is_https(&headers, state.trust_proxy);
    admin_json(
        AdminOverviewResponse { status, sessions },
        Some(admin_session_cookie(&token, secure)),
    )
}

fn admin_json<T: Serialize>(value: T, cookie: Option<String>) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, private"),
    );
    if let Some(cookie) = cookie {
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            headers.insert(header::SET_COOKIE, value);
        }
    }
    (headers, Json(value)).into_response()
}

fn admin_error(status: StatusCode, message: &'static str) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, private"),
    );
    (
        status,
        headers,
        Json(serde_json::json!({ "error": message })),
    )
        .into_response()
}

fn admin_cookie_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::COOKIE)?.to_str().ok()?;
    value.split(';').find_map(|part| {
        let (name, value) = part.split_once('=')?;
        (name.trim() == ADMIN_COOKIE_NAME).then(|| value.trim().to_string())
    })
}

fn admin_session_cookie(token: &str, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!(
        "{ADMIN_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{secure}",
        admin::SESSION_IDLE.as_secs()
    )
}

fn clear_admin_session_cookie(secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{ADMIN_COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{secure}")
}

fn request_is_https(headers: &HeaderMap, trust_proxy: bool) -> bool {
    if !trust_proxy {
        return false;
    }
    headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("https"))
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

fn allowed_origins_from_env() -> Vec<String> {
    std::env::var("AURORA_ALLOWED_ORIGINS")
        .ok()
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|origin| !origin.is_empty())
                .map(|origin| origin.trim_end_matches('/').to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Native desktop clients do not send an `Origin` header. Browsers do, and a
/// browser page served by another site must not be able to use a viewer's
/// network to create or join relay rooms. Same-origin and explicitly
/// configured cross-origin deployments remain supported.
fn websocket_origin_allowed(headers: &HeaderMap, allowed_origins: &[String]) -> bool {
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

fn load_admin_auth() -> anyhow::Result<AdminAuth> {
    let username = std::env::var("AURORA_ADMIN_USERNAME").unwrap_or_else(|_| "admin".into());
    let username_len = username.chars().count();
    if !(1..=64).contains(&username_len) {
        anyhow::bail!("AURORA_ADMIN_USERNAME must contain between 1 and 64 characters");
    }
    match std::env::var("AURORA_ADMIN_PASSWORD") {
        Ok(password) => {
            let password_len = password.chars().count();
            if !(12..=128).contains(&password_len) {
                anyhow::bail!("AURORA_ADMIN_PASSWORD must contain between 12 and 128 characters");
            }
            Ok(AdminAuth::enabled(username, password))
        }
        Err(std::env::VarError::NotPresent) => {
            let config_path = resolve_config_path();
            if let Some(hash) = load_password_hash(&config_path) {
                info!(
                    path = %config_path.display(),
                    "loaded persisted administrator credentials"
                );
                return Ok(AdminAuth::with_persisted_hash(username, config_path, hash));
            }
            info!(
                "using built-in default administrator password; change required on first login"
            );
            Ok(AdminAuth::with_default_password(username, config_path))
        }
        Err(std::env::VarError::NotUnicode(_)) => {
            anyhow::bail!("AURORA_ADMIN_PASSWORD must be valid Unicode")
        }
    }
}

async fn handle_socket(socket: WebSocket, state: AppState, peer_ip: IpAddr) {
    let (mut sender, mut receiver) = socket.split();
    let (tx, rx) = mpsc::channel::<PeerOutbound>(OUTBOUND_QUEUE);
    let mut writer = tokio::spawn(async move {
        let mut rx = rx;
        while let Some(message) = rx.recv().await {
            let sent = tokio::time::timeout(Duration::from_secs(5), async {
                match message {
                    PeerOutbound::Json(message) => {
                        let Ok(text) = serde_json::to_string(&message) else {
                            return Ok(());
                        };
                        sender.send(Message::text(text)).await
                    }
                    PeerOutbound::Payload(data) => sender.send(Message::Binary(data)).await,
                }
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
        RelayClientMessage::Create { code } => create_room(&state, &code, &tx, peer_ip)
            .map(|(code, peer)| (code, peer, Role::Host, true)),
        RelayClientMessage::CreateShared { code, token } => {
            create_room_inner(&state, &code, &tx, peer_ip, Some(token))
                .map(|(code, peer)| (code, peer, Role::Host, true))
        }
        RelayClientMessage::AttachHost { code, token, slot } => {
            attach_host(&state, &code, &tx, peer_ip, &token, slot)
                .map(|(code, peer)| (code, peer, Role::Host, false))
        }
        RelayClientMessage::Join { code } => join_room(&state, &code, &tx, peer_ip)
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
            leave_room(&state, &code, role, peer.id);
            return;
        }
    }

    let peer_id = peer.id;
    info!(code = %redact_code(&code), role = role.as_str(), ip = %peer_ip, "peer joined room");
    if matches!(role, Role::Controller) {
        notify_host_joined(&state, &code, peer_id).await;
    }

    let result = tokio::select! {
        result = run_peer(&state, &code, peer_id, role, &tx, &mut receiver) => result,
        _ = &mut writer => {
            leave_room(&state, &code, role, peer_id);
            return;
        }
    };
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
    tx: &mpsc::Sender<PeerOutbound>,
    peer_ip: IpAddr,
) -> Result<(String, PeerHandle), RelayError> {
    create_room_inner(state, code, tx, peer_ip, None)
}

fn create_room_inner(
    state: &AppState,
    code: &str,
    tx: &mpsc::Sender<PeerOutbound>,
    peer_ip: IpAddr,
    token: Option<[u8; 32]>,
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
        ip: peer_ip,
        connected_at: now,
    };
    guard.next_peer = guard.next_peer.wrapping_add(1);
    guard.rooms.insert(
        code.clone(),
        Room {
            shared: token.map(|token| SharedRoom {
                token,
                slots: std::array::from_fn(|_| None),
            }),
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

fn created(code: &str) -> RelayServerMessage {
    RelayServerMessage::Created {
        code: code.to_owned(),
        expires_in_secs: ROOM_LIFETIME_SECS,
    }
}

fn attach_host(
    state: &AppState,
    code: &str,
    tx: &mpsc::Sender<PeerOutbound>,
    peer_ip: IpAddr,
    token: &[u8; 32],
    slot_index: usize,
) -> Result<(String, PeerHandle), RelayError> {
    use subtle::ConstantTimeEq;

    let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?;
    let mut guard = state.inner.lock().map_err(|_| RelayError::Conflict)?;
    let peer_id = guard.next_peer;
    let room = guard.rooms.get_mut(&code).ok_or(RelayError::RoomMissing)?;
    let shared = room.shared.as_mut().ok_or(RelayError::Unauthorized)?;
    if !bool::from(token.ct_eq(&shared.token)) {
        return Err(RelayError::Unauthorized);
    }
    let slot = shared
        .slots
        .get_mut(slot_index)
        .ok_or(RelayError::RoomFull)?;
    if slot.is_some() {
        return Err(RelayError::Conflict);
    }
    let peer = PeerHandle {
        id: peer_id,
        tx: tx.clone(),
        ip: peer_ip,
        connected_at: Instant::now(),
    };
    // Queue Created before publishing the slot, so PeerJoined cannot overtake it.
    tx.try_send(PeerOutbound::Json(created(&code)))
        .map_err(|_| RelayError::Conflict)?;
    *slot = Some(HostSlot {
        host: peer.clone(),
        controller: None,
    });
    guard.next_peer = peer_id.wrapping_add(1);
    Ok((code, peer))
}

fn join_room(
    state: &AppState,
    code: &str,
    tx: &mpsc::Sender<PeerOutbound>,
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
    let room = guard.rooms.get_mut(&code).ok_or(RelayError::RoomMissing)?;
    let destination = match &mut room.shared {
        Some(shared) => shared
            .slots
            .iter_mut()
            .flatten()
            .find(|slot| slot.controller.is_none())
            .map(|slot| &mut slot.controller)
            .ok_or(RelayError::RoomFull)?,
        None if room.controller.is_none() => &mut room.controller,
        None => return Err(RelayError::RoomFull),
    };
    retain_recent(&mut room.join_attempts, now, JOIN_ATTEMPTS_WINDOW);
    if room.join_attempts.len() >= JOIN_ATTEMPTS_LIMIT {
        return Err(RelayError::RateLimited);
    }
    room.join_attempts.push_back(now);
    let peer = PeerHandle {
        id: next_peer,
        tx: tx.clone(),
        ip: peer_ip,
        connected_at: now,
    };
    *destination = Some(peer.clone());
    room.last_activity = now;
    guard.next_peer = next_peer.wrapping_add(1);
    Ok((code, peer))
}

async fn run_peer(
    state: &AppState,
    code: &str,
    peer_id: u64,
    role: Role,
    tx: &mpsc::Sender<PeerOutbound>,
    receiver: &mut futures_util::stream::SplitStream<WebSocket>,
) -> anyhow::Result<()> {
    let mut limiter = RateLimiter::new(state.rate_burst_bytes, state.rate_limit_bps);
    loop {
        let message = match next_peer_message(receiver, Duration::from_secs(120)).await {
            Ok(message) => message,
            Err(_) => return Ok(()),
        };
        match message {
            PeerInput::Payload(data) => {
                let cost = data.len().max(1) as f64;
                if !limiter.allow(cost) {
                    let _ = tx
                        .send(PeerOutbound::Json(RelayServerMessage::Error {
                            error: RelayError::RateLimited,
                        }))
                        .await;
                    return Ok(());
                }
                if data.len() > MAX_PAYLOAD_BYTES {
                    let _ = tx
                        .send(PeerOutbound::Json(RelayServerMessage::Error {
                            error: RelayError::Protocol("payload too large".into()),
                        }))
                        .await;
                    return Ok(());
                }
                forward_to_peer(state, code, peer_id, role, PeerOutbound::Payload(data)).await?;
                touch_room(state, code);
            }
            PeerInput::Json(message) => {
                let cost = match &message {
                    RelayClientMessage::Payload { data } => data.len().max(1) as f64,
                    _ => 64.0,
                };
                if !limiter.allow(cost) {
                    let _ = tx
                        .send(PeerOutbound::Json(RelayServerMessage::Error {
                            error: RelayError::RateLimited,
                        }))
                        .await;
                    return Ok(());
                }
                match message {
                    RelayClientMessage::Payload { data } => {
                        if data.len() > MAX_PAYLOAD_BYTES {
                            let _ = tx
                                .send(PeerOutbound::Json(RelayServerMessage::Error {
                                    error: RelayError::Protocol("payload too large".into()),
                                }))
                                .await;
                            return Ok(());
                        }
                        forward_to_peer(
                            state,
                            code,
                            peer_id,
                            role,
                            PeerOutbound::Json(RelayServerMessage::Payload { data }),
                        )
                        .await?;
                        touch_room(state, code);
                    }
                    RelayClientMessage::Ping => {
                        let _ = tx.send(PeerOutbound::Json(RelayServerMessage::Pong)).await;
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
                }
            }
        }
        if !peer_is_present(state, code, role, peer_id) {
            return Ok(());
        }
    }
}

async fn forward_to_peer(
    state: &AppState,
    code: &str,
    peer_id: u64,
    role: Role,
    message: PeerOutbound,
) -> anyhow::Result<()> {
    if let Some(target) = target_peer(state, code, role, peer_id) {
        tokio::time::timeout(Duration::from_secs(5), target.tx.send(message)).await??;
    }
    Ok(())
}

fn target_peer(state: &AppState, code: &str, role: Role, id: u64) -> Option<PeerHandle> {
    let guard = state.inner.lock().ok()?;
    let room = guard.rooms.get(code)?;
    if let Some(shared) = &room.shared {
        return shared.slots.iter().flatten().find_map(|slot| match role {
            Role::Host if slot.host.id == id => slot.controller.clone(),
            Role::Controller if slot.controller.as_ref().is_some_and(|peer| peer.id == id) => {
                Some(slot.host.clone())
            }
            _ => None,
        });
    }
    match role {
        Role::Host if room.host.as_ref().is_some_and(|peer| peer.id == id) => {
            room.controller.clone()
        }
        Role::Controller if room.controller.as_ref().is_some_and(|peer| peer.id == id) => {
            room.host.clone()
        }
        _ => None,
    }
}

fn peer_is_present(state: &AppState, code: &str, role: Role, peer_id: u64) -> bool {
    let Ok(guard) = state.inner.lock() else {
        return false;
    };
    let Some(room) = guard.rooms.get(code) else {
        return false;
    };
    if let Some(shared) = &room.shared {
        return match role {
            Role::Host => {
                room.host.as_ref().is_some_and(|host| host.id == peer_id)
                    || shared
                        .slots
                        .iter()
                        .flatten()
                        .any(|slot| slot.host.id == peer_id)
            }
            Role::Controller => shared.slots.iter().flatten().any(|slot| {
                slot.controller
                    .as_ref()
                    .is_some_and(|peer| peer.id == peer_id)
            }),
        };
    }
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

async fn notify_host_joined(state: &AppState, code: &str, controller_id: u64) {
    if let Some(peer) = target_peer(state, code, Role::Controller, controller_id) {
        let _ = peer.send(RelayServerMessage::PeerJoined).await;
    }
}

fn notify_left(peer: &PeerHandle) {
    let _ = peer
        .tx
        .try_send(PeerOutbound::Json(RelayServerMessage::PeerLeft));
}

fn leave_room(state: &AppState, code: &str, role: Role, peer_id: u64) {
    let Ok(mut guard) = state.inner.lock() else {
        return;
    };
    let Some(room) = guard.rooms.get_mut(code) else {
        return;
    };
    if let Some(shared) = &mut room.shared {
        if matches!(role, Role::Host) && room.host.as_ref().is_some_and(|host| host.id == peer_id) {
            for slot in shared.slots.iter().flatten() {
                notify_left(&slot.host);
                if let Some(controller) = &slot.controller {
                    notify_left(controller);
                }
            }
            remove_room(&mut guard, code);
            return;
        }
        let matched = shared.slots.iter_mut().find(|slot| {
            slot.as_ref().is_some_and(|slot| match role {
                Role::Host => slot.host.id == peer_id,
                Role::Controller => slot
                    .controller
                    .as_ref()
                    .is_some_and(|peer| peer.id == peer_id),
            })
        });
        if let Some(slot) = matched.and_then(Option::take) {
            match role {
                Role::Host => {
                    if let Some(controller) = &slot.controller {
                        notify_left(controller);
                    }
                }
                Role::Controller => notify_left(&slot.host),
            }
        }
        return;
    }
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
                let _ = controller
                    .tx
                    .try_send(PeerOutbound::Json(RelayServerMessage::PeerLeft));
            }
        }
        Role::Controller => {
            room.controller = None;
            if let Some(host) = room.host.as_ref() {
                let _ = host
                    .tx
                    .try_send(PeerOutbound::Json(RelayServerMessage::PeerLeft));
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
                        || (room.controller_count() == 0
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
    fn default_bind_listens_on_all_interfaces() {
        assert_eq!(default_bind(), "0.0.0.0:8765");
        assert_eq!(bind_is_loopback(&default_bind()), Some(false));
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
        notify_host_joined(&state, &code, peer.id).await;
        assert!(matches!(
            host_rx.recv().await.unwrap(),
            PeerOutbound::Json(RelayServerMessage::PeerJoined)
        ));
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
    async fn shared_room_routes_each_controller_to_its_own_host_slot() {
        let state = AppState::new(4);
        let ip = "127.0.0.1".parse().unwrap();
        let token = [7; 32];
        let code = "ABC-DEF-GHJ";
        let (tx, _room_rx) = mpsc::channel(8);
        let (_, supervisor) = create_room_inner(&state, code, &tx, ip, Some(token)).unwrap();
        assert!(matches!(
            attach_host(&state, code, &tx, ip, &[9; 32], 0),
            Err(RelayError::Unauthorized)
        ));
        let mut peers = Vec::new();
        let mut sockets = Vec::new();
        for index in 0..aurora_proto::MAX_ROOM_CLIENTS {
            let (host_tx, mut host_rx) = mpsc::channel(4);
            let (_, host) = attach_host(&state, code, &host_tx, ip, &token, index).unwrap();
            assert!(matches!(
                host_rx.recv().await,
                Some(PeerOutbound::Json(RelayServerMessage::Created { .. }))
            ));
            let (client_tx, client_rx) = mpsc::channel(4);
            let (_, client) = join_room(&state, code, &client_tx, ip).unwrap();
            notify_host_joined(&state, code, client.id).await;
            assert!(matches!(
                host_rx.recv().await,
                Some(PeerOutbound::Json(RelayServerMessage::PeerJoined))
            ));
            peers.push((host, client));
            sockets.push((host_rx, client_rx));
        }
        assert!(matches!(
            join_room(&state, code, &tx, ip),
            Err(RelayError::RoomFull)
        ));
        let payload = Bytes::from_static(b"encrypted payload");
        forward_to_peer(
            &state,
            code,
            peers[1].0.id,
            Role::Host,
            PeerOutbound::Payload(payload.clone()),
        )
        .await
        .unwrap();
        assert!(
            matches!(sockets[1].1.recv().await, Some(PeerOutbound::Payload(data)) if data == payload)
        );
        assert!(matches!(
            sockets[0].1.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));

        leave_room(&state, code, Role::Controller, peers[0].1.id);
        assert!(matches!(
            sockets[0].0.recv().await,
            Some(PeerOutbound::Json(RelayServerMessage::PeerLeft))
        ));
        assert!(peer_is_present(
            &state,
            code,
            Role::Controller,
            peers[1].1.id
        ));
        assert!(target_peer(&state, code, Role::Host, peers[0].0.id).is_none());
        let (new_tx, _new_rx) = mpsc::channel(4);
        let (_, new_host) = attach_host(&state, code, &new_tx, ip, &token, 0).unwrap();
        let (_, new_client) = join_room(&state, code, &tx, ip).unwrap();
        assert_eq!(
            target_peer(&state, code, Role::Controller, new_client.id)
                .unwrap()
                .id,
            new_host.id
        );
        leave_room(&state, code, Role::Host, supervisor.id);
        assert!(matches!(
            sockets[1].1.recv().await,
            Some(PeerOutbound::Json(RelayServerMessage::PeerLeft))
        ));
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
        let chunk_len = chunk.len();
        let observer = tokio::spawn(async move {
            for _ in 0..120 {
                assert!(matches!(
                    recv_client(&mut host).await,
                    RelayServerMessage::Payload { data } if data.len() == chunk_len
                ));
            }
        });
        for _ in 0..120 {
            send_client(
                &mut controller,
                RelayClientMessage::Payload {
                    data: chunk.clone(),
                },
            )
            .await;
        }
        observer.await.unwrap();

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
            let headers = response.headers();
            assert_eq!(
                headers
                    .get("x-frame-options")
                    .and_then(|value| value.to_str().ok()),
                Some("DENY")
            );
            assert_eq!(
                headers
                    .get(header::X_CONTENT_TYPE_OPTIONS)
                    .and_then(|value| value.to_str().ok()),
                Some("nosniff")
            );
            assert!(headers
                .get("content-security-policy")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .contains("frame-ancestors 'none'"));
            assert_eq!(
                headers
                    .get(header::CACHE_CONTROL)
                    .and_then(|value| value.to_str().ok()),
                Some("no-store")
            );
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

        let admin_js = reqwest::get(format!("http://{addr}/assets/admin.js"))
            .await
            .unwrap();
        assert!(admin_js
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .starts_with("application/javascript"));
        let admin_js = admin_js.text().await.unwrap();
        assert!(admin_js.contains("/api/admin/session"));
        assert!(admin_js.contains("/api/admin/overview"));
        assert!(admin_js.contains("aurora.admin.handoff"));
        assert!(!admin_js.contains("innerHTML"));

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
    async fn pwa_manifest_service_worker_and_icons_are_served_same_origin() {
        let (addr, server) = spawn_http_server(AppState::new(4)).await;

        let manifest = reqwest::get(format!("http://{addr}/manifest.webmanifest"))
            .await
            .unwrap();
        assert_eq!(manifest.status(), StatusCode::OK);
        assert!(manifest
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .starts_with("application/manifest+json"));
        let manifest: serde_json::Value = manifest.json().await.unwrap();
        assert_eq!(manifest["name"], "Aurora Desk");
        assert_eq!(manifest["start_url"], "/app");
        assert_eq!(manifest["display"], "standalone");
        let icons = manifest["icons"].as_array().expect("icons is an array");
        assert!(icons.len() >= 2);
        assert!(icons.iter().any(|entry| entry["purpose"] == "maskable"));

        let worker = reqwest::get(format!("http://{addr}/sw.js")).await.unwrap();
        assert_eq!(worker.status(), StatusCode::OK);
        assert!(worker
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .starts_with("text/javascript"));
        let worker = worker.text().await.unwrap();
        assert!(worker.contains("aurora-web-v2"));
        assert!(worker.contains("/app"));
        assert!(worker.contains("/assets/aurora_core.wasm"));

        for name in [
            "icon-192.png",
            "icon-512.png",
            "icon-maskable-512.png",
            "apple-touch-icon-180.png",
        ] {
            let response = reqwest::get(format!("http://{addr}/assets/icons/{name}"))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "icon {name}");
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok()),
                Some("image/png"),
                "content type for icon {name}",
            );
            let bytes = response.bytes().await.unwrap();
            assert_eq!(&bytes[..4], b"\x89PNG", "PNG magic for icon {name}");
        }

        let unknown = reqwest::get(format!("http://{addr}/assets/icons/unknown.png"))
            .await
            .unwrap();
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);

        let favicon = reqwest::get(format!("http://{addr}/favicon.ico"))
            .await
            .unwrap();
        assert_eq!(favicon.status(), StatusCode::OK);
        assert_eq!(
            favicon
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("image/png"),
        );

        let app = reqwest::get(format!("http://{addr}/app")).await.unwrap();
        let html = app.text().await.unwrap();
        assert!(html.contains("manifest.webmanifest"));
        assert!(html.contains("apple-mobile-web-app-capable"));
        assert!(html.contains("apple-touch-icon"));
        assert!(html.contains("kb-button"));
        assert!(html.contains("touch-hints"));

        server.abort();
    }

    #[test]
    fn browser_websocket_origins_are_same_origin_unless_allowlisted() {
        let mut headers = HeaderMap::new();
        assert!(websocket_origin_allowed(&headers, &[]));

        headers.insert(header::HOST, HeaderValue::from_static("desk.example.com"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://desk.example.com"),
        );
        assert!(websocket_origin_allowed(&headers, &[]));

        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        assert!(!websocket_origin_allowed(&headers, &[]));
        assert!(websocket_origin_allowed(
            &headers,
            &["https://evil.example".to_string()]
        ));

        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:17965"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:17965"),
        );
        assert!(websocket_origin_allowed(&headers, &[]));

        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:18000"),
        );
        assert!(!websocket_origin_allowed(&headers, &[]));

        headers.insert(header::HOST, HeaderValue::from_static("desk.example.com"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://desk.example.com:443"),
        );
        assert!(websocket_origin_allowed(&headers, &[]));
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

    fn admin_state(max_rooms: usize) -> AppState {
        AppState::with_admin(
            max_rooms,
            AdminAuth::enabled("operator".into(), "correct horse battery staple".into()),
        )
    }

    async fn login_admin(
        client: &reqwest::Client,
        addr: SocketAddr,
        username: &str,
        password: &str,
    ) -> (StatusCode, Option<String>) {
        let response = client
            .post(format!("http://{addr}/api/admin/login"))
            .json(&serde_json::json!({
                "username": username,
                "password": password,
            }))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::to_string);
        (status, cookie)
    }

    #[tokio::test]
    async fn admin_login_protects_live_client_inventory_and_remote_handoff() {
        let state = admin_state(4);
        let (host_tx, _host_rx) = mpsc::channel(8);
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8);
        create_room(
            &state,
            "ABC-DEF-GHJ",
            &host_tx,
            "203.0.113.20".parse().unwrap(),
        )
        .unwrap();
        join_room(
            &state,
            "ABC-DEF-GHJ",
            &ctrl_tx,
            "203.0.113.21".parse().unwrap(),
        )
        .unwrap();
        let (waiting_tx, _waiting_rx) = mpsc::channel(8);
        create_room(
            &state,
            "JKL-MNP-QRS",
            &waiting_tx,
            "203.0.113.22".parse().unwrap(),
        )
        .unwrap();
        let (addr, server) = spawn_http_server(state).await;
        let client = reqwest::Client::new();

        let unauthorized = client
            .get(format!("http://{addr}/api/admin/overview"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let (status, _) = login_admin(&client, addr, "operator", "wrong password value").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, cookie) =
            login_admin(&client, addr, "operator", "correct horse battery staple").await;
        assert_eq!(status, StatusCode::OK);
        let cookie = cookie.expect("admin session cookie");
        assert!(cookie.starts_with("aurora_admin_session="));
        assert!(!cookie.to_lowercase().contains("password"));

        let overview = client
            .get(format!("http://{addr}/api/admin/overview"))
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(overview.status(), StatusCode::OK);
        assert_eq!(
            overview
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("no-store, private")
        );
        let set_cookie = overview
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .unwrap();
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        let body = overview.text().await.unwrap();
        assert!(body.contains("ABC-DEF-GHJ"));
        assert!(!body.to_lowercase().contains("password"));
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["status"]["hosts"], 2);
        assert_eq!(value["status"]["controllers"], 1);
        let sessions = value["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 2);
        let connected = sessions
            .iter()
            .find(|session| session["session_code"] == "ABC-DEF-GHJ")
            .unwrap();
        assert_eq!(connected["can_control"], false);
        assert_eq!(connected["host"]["ip"], "203.0.113.20");
        assert_eq!(connected["controller"]["ip"], "203.0.113.21");
        let waiting = sessions
            .iter()
            .find(|session| session["session_code"] == "JKL-MNP-QRS")
            .unwrap();
        assert_eq!(waiting["can_control"], true);
        assert_eq!(waiting["host"]["ip"], "203.0.113.22");
        assert!(waiting["controller"].is_null());

        let logout = client
            .post(format!("http://{addr}/api/admin/logout"))
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(logout.status(), StatusCode::OK);
        assert!(logout
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .unwrap()
            .contains("Max-Age=0"));
        let after_logout = client
            .get(format!("http://{addr}/api/admin/overview"))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);

        server.abort();
    }

    #[tokio::test]
    async fn admin_session_reports_disabled_when_password_is_not_configured() {
        let (addr, server) = spawn_http_server(AppState::new(4)).await;
        let session: serde_json::Value = reqwest::get(format!("http://{addr}/api/admin/session"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(session["enabled"], false);
        assert_eq!(session["authenticated"], false);

        let login = reqwest::Client::new()
            .post(format!("http://{addr}/api/admin/login"))
            .json(&serde_json::json!({
                "username": "admin",
                "password": "correct horse battery staple",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(login.status(), StatusCode::SERVICE_UNAVAILABLE);
        server.abort();
    }

    #[tokio::test]
    async fn admin_cookie_is_marked_secure_only_for_trusted_https_proxy() {
        let admin = AdminAuth::enabled("operator".into(), "correct horse battery staple".into());
        let state = AppState::build(
            4,
            true,
            None,
            admin,
            Vec::new(),
            RATE_BYTES_PER_SECOND,
            RATE_BYTE_BURST,
        );
        let (addr, server) = spawn_http_server(state).await;
        let client = reqwest::Client::new();
        let response = client
            .post(format!("http://{addr}/api/admin/login"))
            .header("x-forwarded-proto", "https")
            .json(&serde_json::json!({
                "username": "operator",
                "password": "correct horse battery staple",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .unwrap()
            .contains("Secure"));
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
