//! `aurora-server` 启动入口：按 Java Spring/Netty 工程模式分层组织。
//!
//! - `config`: 环境变量与常量配置
//! - `model`: 领域模型与 HTTP/Admin DTO
//! - `repository`: 房间状态与 IP 限流仓储 (`RoomStore`)
//! - `service`: 路由与状态聚合服务 (`RelayService`)
//! - `transport`: WebSocket 接入与零热路径锁转发 (`ws_handler`)
//! - `web`: HTTP 控制器与安全头中间件 (`admin_controller`, `static_controller`)

mod config;
mod model;
mod repository;
mod service;
mod controller;

use std::{net::SocketAddr, time::Duration};

use anyhow::Context;
use aurora_common::p2p::{RendezvousServer, ServerConfig, DEFAULT_MAX_ROOMS as P2P_MAX_ROOMS_DEFAULT, PROBE_TTL_SECS};
use axum::{
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
    serve::ListenerExt,
    Router,
};
use tracing::{debug, info, warn};

use crate::{
    service::admin_auth_service::{load_password_hash, resolve_config_path, AdminAuth},
    config::{
        allowed_origins_from_env, bind_is_loopback, default_bind, env_flag, MAX_ROOMS_DEFAULT,
        P2P_PORT_DEFAULT,
    },
    repository::RoomStore,
};

#[derive(Clone)]
pub(crate) struct AppState {
    pub store: RoomStore,
    pub trust_proxy: bool,
    pub p2p: Option<RendezvousServer>,
    pub admin: AdminAuth,
    pub allowed_origins: Vec<String>,
}

impl AppState {
    #[cfg(test)]
    fn new(max_rooms: usize) -> Self {
        Self::build(max_rooms, false, None, AdminAuth::disabled(), Vec::new())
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
        )
    }

    #[cfg(test)]
    fn with_admin(max_rooms: usize, admin: AdminAuth) -> Self {
        Self::build(max_rooms, false, None, admin, Vec::new())
    }

    pub(crate) fn build(
        max_rooms: usize,
        trust_proxy: bool,
        p2p: Option<RendezvousServer>,
        admin: AdminAuth,
        allowed_origins: Vec<String>,
    ) -> Self {
        Self {
            store: RoomStore::new(max_rooms),
            trust_proxy,
            p2p,
            admin,
            allowed_origins,
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("probe") {
        tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "aurora_common=warn".into()),
            )
            .init();
        return run_probe_cli(&args[1..]).await;
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aurora_server=info,warn".into()),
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
    let admin = load_admin_auth()?;
    if admin.is_enabled() {
        if admin.password_change_required() {
            warn!(
                "using built-in default password ({}); administrator must change password on first login",
                service::admin_auth_service::DEFAULT_PASSWORD
            );
        } else {
            info!("administrator console authentication enabled");
        }
    }
    let p2p = start_p2p().await?;
    let state = AppState::with_p2p_and_admin(max_rooms, p2p, admin);
    state.store.spawn_janitor();

    let app = router(state);
    let listener = tokio::net::TcpListener::bind(&bind)
        .await?
        .tap_io(|stream| {
            if let Err(error) = stream.set_nodelay(true) {
                debug!(%error, "could not set TCP_NODELAY");
            }
        });
    info!(%bind, max_rooms, "Aurora server listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum ProbeAction {
    Help,
    Run {
        server: SocketAddr,
        code: String,
        role: aurora_common::proto::Role,
        timeout: Duration,
    },
}

fn parse_probe_args(args: &[String]) -> anyhow::Result<ProbeAction> {
    let mut server = None;
    let mut code = None;
    let mut role = None;
    let mut timeout = Duration::from_secs(15);
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut next_value = |name: &str| {
            iter.next()
                .map(String::as_str)
                .ok_or_else(|| anyhow::anyhow!("{name} 缺少参数值"))
        };
        match arg.as_str() {
            "--server" => server = Some(next_value("--server")?.to_string()),
            "--code" => code = Some(next_value("--code")?.to_string()),
            "--role" => {
                role = Some(match next_value("--role")? {
                    "host" => aurora_common::proto::Role::Host,
                    "controller" => aurora_common::proto::Role::Controller,
                    other => anyhow::bail!("未知角色: {other}"),
                })
            }
            "--timeout" => {
                timeout = Duration::from_secs(
                    next_value("--timeout")?
                        .parse::<u64>()
                        .map_err(|_| anyhow::anyhow!("--timeout 必须是秒数"))?
                        .max(1),
                )
            }
            "-h" | "--help" => return Ok(ProbeAction::Help),
            other => anyhow::bail!("未知参数: {other}"),
        }
    }
    let server: SocketAddr = server
        .ok_or_else(|| anyhow::anyhow!("缺少 --server"))?
        .parse()
        .map_err(|_| anyhow::anyhow!("--server 必须为 IP:PORT"))?;
    let code = code.ok_or_else(|| anyhow::anyhow!("缺少 --code"))?;
    let role = role.ok_or_else(|| anyhow::anyhow!("缺少 --role"))?;
    Ok(ProbeAction::Run {
        server,
        code,
        role,
        timeout,
    })
}

async fn run_probe_cli(args: &[String]) -> anyhow::Result<()> {
    match parse_probe_args(args)? {
        ProbeAction::Help => {
            println!(
                "aurora-server probe --server IP:PORT --code CODE --role host|controller \
                 [--timeout SECS]"
            );
            Ok(())
        }
        ProbeAction::Run {
            server,
            code,
            role,
            timeout,
        } => aurora_common::p2p::run_probe(server, code, role, timeout)
            .await
            .map_err(|err| anyhow::anyhow!("aurora-server probe failed: {err}")),
    }
}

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

pub(crate) fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(controller::admin_page))
        .route("/admin", get(controller::admin_page))
        .route("/app", get(controller::browser_app))
        .route("/api/info", get(controller::root))
        .route("/api/status", get(controller::status))
        .route("/api/admin/session", get(controller::admin_session))
        .route("/api/admin/login", post(controller::admin_login))
        .route("/api/admin/logout", post(controller::admin_logout))
        .route("/api/admin/change-password", post(controller::admin_change_password))
        .route("/api/admin/overview", get(controller::admin_overview))
        .route("/assets/{name}", get(controller::asset))
        .route("/assets/icons/{name}", get(controller::icon))
        .route("/manifest.webmanifest", get(controller::web_manifest))
        .route("/sw.js", get(controller::service_worker))
        .route("/favicon.ico", get(controller::favicon))
        .route("/health", get(controller::admin_controller::health))
        .route("/ws", get(controller::ws_handler))
        .layer(DefaultBodyLimit::max(8 * 1024))
        .layer(middleware::from_fn(controller::security_headers))
        .with_state(state)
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
            if !(1..=128).contains(&password_len) {
                anyhow::bail!("AURORA_ADMIN_PASSWORD must contain between 1 and 128 characters");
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
            info!("using built-in default administrator password; change required on first login");
            Ok(AdminAuth::with_default_password(username, config_path))
        }
        Err(std::env::VarError::NotUnicode(_)) => {
            anyhow::bail!("AURORA_ADMIN_PASSWORD must be valid Unicode")
        }
    }
}

#[cfg(test)]
mod test_shims {
    pub(crate) use std::net::IpAddr;
    #[allow(unused_imports)]
    pub(crate) use std::{net::SocketAddr, time::Duration};

    pub(crate) use aurora_common::proto::{
        RelayClientMessage, RelayError, RelayServerMessage, PROTOCOL_VERSION,
    };
    pub(crate) use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
    pub(crate) use bytes::Bytes;
    pub(crate) use tokio::sync::mpsc;

    #[allow(unused_imports)]
    pub(crate) use crate::{
        config::{
            bind_is_loopback, default_bind, IP_ACTIVE_ROOMS_LIMIT, IP_CREATE_LIMIT, IP_JOIN_LIMIT,
            JOIN_ATTEMPTS_LIMIT,
        },
        model::{PeerHandle, PeerOutbound, Role},
        router,
        controller::ws_controller::websocket_origin_allowed,
        controller::admin_controller::resolve_client_ip,
        AdminAuth, AppState,
    };

    pub(crate) fn create_room(
        state: &AppState,
        code: &str,
        tx: &mpsc::Sender<PeerOutbound>,
        peer_ip: IpAddr,
    ) -> Result<(String, PeerHandle), RelayError> {
        state.store.create_room(code, tx, peer_ip, None)
    }

    pub(crate) fn create_room_inner(
        state: &AppState,
        code: &str,
        tx: &mpsc::Sender<PeerOutbound>,
        peer_ip: IpAddr,
        token: Option<[u8; 32]>,
    ) -> Result<(String, PeerHandle), RelayError> {
        state.store.create_room(code, tx, peer_ip, token)
    }

    pub(crate) fn attach_host(
        state: &AppState,
        code: &str,
        tx: &mpsc::Sender<PeerOutbound>,
        peer_ip: IpAddr,
        token: &[u8; 32],
        slot_index: usize,
    ) -> Result<(String, PeerHandle), RelayError> {
        state.store.attach_host(code, tx, peer_ip, token, slot_index)
    }

    pub(crate) fn join_room(
        state: &AppState,
        code: &str,
        tx: &mpsc::Sender<PeerOutbound>,
        peer_ip: IpAddr,
    ) -> Result<(String, PeerHandle), RelayError> {
        state.store.join_room(code, tx, peer_ip)
    }

    pub(crate) fn target_peer(
        state: &AppState,
        code: &str,
        role: Role,
        id: u64,
    ) -> Option<PeerHandle> {
        state.store.target_peer(code, role, id)
    }

    pub(crate) fn peer_is_present(state: &AppState, code: &str, role: Role, peer_id: u64) -> bool {
        state.store.peer_is_present(code, role, peer_id)
    }

    pub(crate) fn leave_room(state: &AppState, code: &str, role: Role, peer_id: u64) {
        state.store.leave_room(code, role, peer_id)
    }

    pub(crate) async fn notify_host_joined(state: &AppState, code: &str, controller_id: u64) {
        crate::service::notify_host_joined(&state.store, code, controller_id).await
    }

    pub(crate) async fn forward_to_peer(
        state: &AppState,
        code: &str,
        peer_id: u64,
        role: Role,
        message: PeerOutbound,
    ) -> anyhow::Result<()> {
        let Some(target) = state.store.target_peer(code, role, peer_id) else {
            return Ok(());
        };
        target
            .tx
            .send(message)
            .await
            .map_err(|_| anyhow::anyhow!("target peer left the room"))
    }
}

#[cfg(test)]
use test_shims::*;

#[cfg(test)]
mod probe_cli_tests {
    use super::*;

    #[test]
    fn parse_probe_args_supports_help_and_valid_flags() {
        assert_eq!(
            parse_probe_args(&["--help".into()]).unwrap(),
            ProbeAction::Help
        );
        assert_eq!(
            parse_probe_args(&[
                "--server".into(),
                "127.0.0.1:8765".into(),
                "--code".into(),
                "123456789".into(),
                "--role".into(),
                "host".into(),
                "--timeout".into(),
                "10".into(),
            ])
            .unwrap(),
            ProbeAction::Run {
                server: "127.0.0.1:8765".parse().unwrap(),
                code: "123456789".into(),
                role: aurora_common::proto::Role::Host,
                timeout: Duration::from_secs(10),
            }
        );
    }

    #[test]
    fn parse_probe_args_rejects_invalid_inputs() {
        assert!(parse_probe_args(&[]).is_err());
        assert!(parse_probe_args(&[
            "--server".into(),
            "not-an-addr".into(),
            "--code".into(),
            "123456789".into(),
            "--role".into(),
            "host".into(),
        ])
        .is_err());
        assert!(parse_probe_args(&[
            "--server".into(),
            "127.0.0.1:8765".into(),
            "--code".into(),
            "123456789".into(),
            "--role".into(),
            "invalid".into(),
        ])
        .is_err());
    }
}

#[cfg(test)]
include!("main_tests.rs");
