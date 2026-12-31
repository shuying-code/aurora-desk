//! `aurora-server` 启动入口：按 Java Spring/Netty 工程模式分层组织。
//!
//! - `config`: 环境变量与常量配置
//! - `model`: 领域模型与 HTTP/Admin DTO
//! - `repository`: 房间状态与 IP 限流仓储 (`RoomStore`)
//! - `service`: 路由与状态聚合服务 (`RelayService`)
//! - `transport`: WebSocket 接入与零热路径锁转发 (`ws_handler`)
//! - `web`: HTTP 控制器与安全头中间件 (`admin_controller`, `static_controller`)

mod config; // 声明子模块 config
mod model; // 声明子模块 model
mod repository; // 声明子模块 repository
mod service; // 声明子模块 service
mod controller; // 声明子模块 controller

use std::{net::SocketAddr, time::Duration}; // 引入模块 std::

use anyhow::Context; // 引入模块 anyhow::Context
use aurora_p2p::p2p::{RendezvousServer, ServerConfig, DEFAULT_MAX_ROOMS as P2P_MAX_ROOMS_DEFAULT, PROBE_TTL_SECS}; // 引入模块 aurora_p2p::p2p::
use axum::{ // 引入模块 axum::
    extract::DefaultBodyLimit, // 字段/参数 extract
    middleware, // 传入或列举 middleware
    routing::{get, post}, // 字段/参数 routing
    serve::ListenerExt, // 字段/参数 serve
    Router, // 构造或分支 Router
}; // 结束代码块
use tracing::{debug, info, warn}; // 引入模块 tracing::

use crate::{ // 引入模块 crate::
    service::admin_auth_service::{load_password_hash, resolve_config_path, AdminAuth}, // 字段/参数 service
    config::{ // 字段/参数 config
        allowed_origins_from_env, bind_is_loopback, default_bind, env_flag, MAX_ROOMS_DEFAULT, // 执行语句
        P2P_PORT_DEFAULT, // 构造或分支 P2P_PORT_DEFAULT
    }, // 结束代码块
    repository::RoomStore, // 字段/参数 repository
}; // 结束代码块

#[derive(Clone)] // 派生常用特征实现
pub(crate) struct AppState { // 定义结构体 AppState
    pub store: RoomStore, // 字段/参数 store
    pub trust_proxy: bool, // 字段/参数 trust_proxy
    pub p2p: Option<RendezvousServer>, // 字段/参数 p2p
    pub admin: AdminAuth, // 字段/参数 admin
    pub allowed_origins: Vec<String>, // 字段/参数 allowed_origins
} // 结束代码块

impl AppState { // 实现方法或特征
    #[cfg(test)] // 仅测试环境编译
    fn new(max_rooms: usize) -> Self { // 定义函数 new
        Self::build(max_rooms, false, None, AdminAuth::disabled(), Vec::new()) // 执行语句
    } // 结束代码块

    #[cfg(test)] // 仅测试环境编译
    fn with_p2p(max_rooms: usize, p2p: Option<RendezvousServer>) -> Self { // 定义函数 with_p2p
        Self::with_p2p_and_admin(max_rooms, p2p, AdminAuth::disabled()) // 执行语句
    } // 结束代码块

    fn with_p2p_and_admin( // 定义函数 with_p2p_and_admin
        max_rooms: usize, // 字段/参数 max_rooms
        p2p: Option<RendezvousServer>, // 字段/参数 p2p
        admin: AdminAuth, // 字段/参数 admin
    ) -> Self { // 执行语句
        Self::build( // 执行语句
            max_rooms, // 传入或列举 max_rooms
            env_flag("AURORA_TRUST_PROXY"), // 调用 env_flag
            p2p, // 传入或列举 p2p
            admin, // 传入或列举 admin
            allowed_origins_from_env(), // 调用 allowed_origins_from_env
        ) // 结束代码块
    } // 结束代码块

    #[cfg(test)] // 仅测试环境编译
    fn with_admin(max_rooms: usize, admin: AdminAuth) -> Self { // 定义函数 with_admin
        Self::build(max_rooms, false, None, admin, Vec::new()) // 执行语句
    } // 结束代码块

    pub(crate) fn build( // 定义公开函数 build
        max_rooms: usize, // 字段/参数 max_rooms
        trust_proxy: bool, // 字段/参数 trust_proxy
        p2p: Option<RendezvousServer>, // 字段/参数 p2p
        admin: AdminAuth, // 字段/参数 admin
        allowed_origins: Vec<String>, // 字段/参数 allowed_origins
    ) -> Self { // 执行语句
        Self { // 构造或分支 Self
            store: RoomStore::new(max_rooms), // 字段/参数 store
            trust_proxy, // 传入或列举 trust_proxy
            p2p, // 传入或列举 p2p
            admin, // 传入或列举 admin
            allowed_origins, // 传入或列举 allowed_origins
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[tokio::main] // 异步运行时主入口
async fn main() -> anyhow::Result<()> { // 定义异步函数 main
    let args: Vec<String> = std::env::args().skip(1).collect(); // 绑定变量 args
    if args.first().map(String::as_str) == Some("probe") { // 条件判断
        tracing_subscriber::fmt() // 字段/参数 tracing_subscriber
            .with_env_filter( // 调用方法 with_env_filter
                tracing_subscriber::EnvFilter::try_from_default_env() // 字段/参数 tracing_subscriber
                    .unwrap_or_else(|_| "aurora_p2p=warn".into()), // 调用方法 unwrap_or_else
            ) // 结束代码块
            .init(); // 调用方法 init
        return run_probe_cli(&args[1..]).await; // 返回结果
    } // 结束代码块

    tracing_subscriber::fmt() // 字段/参数 tracing_subscriber
        .with_env_filter( // 调用方法 with_env_filter
            tracing_subscriber::EnvFilter::try_from_default_env() // 字段/参数 tracing_subscriber
                .unwrap_or_else(|_| "aurora_server=info,warn".into()), // 调用方法 unwrap_or_else
        ) // 结束代码块
        .init(); // 调用方法 init

    let bind = std::env::var("AURORA_BIND").unwrap_or_else(|_| default_bind()); // 绑定变量 bind
    match bind_is_loopback(&bind) { // 模式匹配分支
        Some(true) => {} // 构造有值选项
        Some(false) => warn!( // 构造有值选项
            %bind, // 执行语句
            "relay is listening on a non-loopback plaintext address; terminate TLS at a reverse proxy and restrict access" // 执行语句
        ), // 结束代码块
        None => warn!( // 匹配分支处理
            %bind, // 执行语句
            "AURORA_BIND is not a literal IP socket address; verify it resolves to a loopback or private interface" // 执行语句
        ), // 结束代码块
    } // 结束代码块
    let max_rooms = std::env::var("AURORA_MAX_ROOMS") // 绑定变量 max_rooms
        .ok() // 调用方法 ok
        .and_then(|value| value.parse().ok()) // 映射转换值
        .unwrap_or(MAX_ROOMS_DEFAULT); // 调用方法 unwrap_or
    let admin = load_admin_auth()?; // 绑定变量 admin
    if admin.is_enabled() { // 条件判断
        if admin.password_change_required() { // 条件判断
            warn!( // 记录运行日志
                "using built-in default password ({}); administrator must change password on first login", // 执行语句
                service::admin_auth_service::DEFAULT_PASSWORD // 字段/参数 service
            ); // 执行语句
        } else { // 否则分支
            info!("administrator console authentication enabled"); // 记录运行日志
        } // 结束代码块
    } // 结束代码块
    let p2p = start_p2p().await?; // 绑定变量 p2p
    let state = AppState::with_p2p_and_admin(max_rooms, p2p, admin); // 绑定变量 state
    state.store.spawn_janitor(); // 执行语句

    let app = router(state); // 绑定变量 app
    let listener = tokio::net::TcpListener::bind(&bind) // 绑定变量 listener
        .await? // 等待异步操作完成
        .tap_io(|stream| { // 调用方法 tap_io
            if let Err(error) = stream.set_nodelay(true) { // 模式匹配条件分支
                debug!(%error, "could not set TCP_NODELAY"); // 记录运行日志
            } // 结束代码块
        }); // 结束代码块
    info!(%bind, max_rooms, "Aurora server listening"); // 记录运行日志
    axum::serve( // 字段/参数 axum
        listener, // 传入或列举 listener
        app.into_make_service_with_connect_info::<SocketAddr>(), // 执行语句
    ) // 结束代码块
    .await?; // 等待异步操作完成
    Ok(()) // 返回成功结果
} // 结束代码块

#[derive(Debug, PartialEq, Eq)] // 派生常用特征实现
enum ProbeAction { // 定义枚举 ProbeAction
    Help, // 构造或分支 Help
    Run { // 构造或分支 Run
        server: SocketAddr, // 字段/参数 server
        code: String, // 字段/参数 code
        role: aurora_proto::proto::Role, // 字段/参数 role
        timeout: Duration, // 字段/参数 timeout
    }, // 结束代码块
} // 结束代码块

fn parse_probe_args(args: &[String]) -> anyhow::Result<ProbeAction> { // 定义函数 parse_probe_args
    let mut server = None; // 声明可变变量 server
    let mut code = None; // 声明可变变量 code
    let mut role = None; // 声明可变变量 role
    let mut timeout = Duration::from_secs(15); // 声明可变变量 timeout
    let mut iter = args.iter(); // 声明可变变量 iter
    while let Some(arg) = iter.next() { // 模式匹配循环
        let mut next_value = |name: &str| { // 声明可变变量 next_value
            iter.next() // 执行语句
                .map(String::as_str) // 映射转换值
                .ok_or_else(|| anyhow::anyhow!("{name} 缺少参数值")) // 错误处理与转换
        }; // 结束代码块
        match arg.as_str() { // 模式匹配分支
            "--server" => server = Some(next_value("--server")?.to_string()), // 匹配分支处理
            "--code" => code = Some(next_value("--code")?.to_string()), // 匹配分支处理
            "--role" => { // 匹配分支处理
                role = Some(match next_value("--role")? { // 赋值 role
                    "host" => aurora_proto::proto::Role::Host, // 匹配分支处理
                    "controller" => aurora_proto::proto::Role::Controller, // 匹配分支处理
                    other => anyhow::bail!("未知角色: {other}"), // 匹配分支处理
                }) // 结束代码块
            } // 结束代码块
            "--timeout" => { // 匹配分支处理
                timeout = Duration::from_secs( // 赋值 timeout
                    next_value("--timeout")? // 调用 next_value
                        .parse::<u64>() // 调用方法 parse
                        .map_err(|_| anyhow::anyhow!("--timeout 必须是秒数"))? // 错误处理与转换
                        .max(1), // 调用方法 max
                ) // 结束代码块
            } // 结束代码块
            "-h" | "--help" => return Ok(ProbeAction::Help), // 匹配分支处理
            other => anyhow::bail!("未知参数: {other}"), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
    let server: SocketAddr = server // 绑定变量 server
        .ok_or_else(|| anyhow::anyhow!("缺少 --server"))? // 错误处理与转换
        .parse() // 调用方法 parse
        .map_err(|_| anyhow::anyhow!("--server 必须为 IP:PORT"))?; // 错误处理与转换
    let code = code.ok_or_else(|| anyhow::anyhow!("缺少 --code"))?; // 绑定变量 code
    let role = role.ok_or_else(|| anyhow::anyhow!("缺少 --role"))?; // 绑定变量 role
    Ok(ProbeAction::Run { // 返回成功结果
        server, // 传入或列举 server
        code, // 传入或列举 code
        role, // 传入或列举 role
        timeout, // 传入或列举 timeout
    }) // 结束代码块
} // 结束代码块

async fn run_probe_cli(args: &[String]) -> anyhow::Result<()> { // 定义异步函数 run_probe_cli
    match parse_probe_args(args)? { // 模式匹配分支
        ProbeAction::Help => { // 匹配分支处理
            println!( // 输出控制台信息
                "aurora-server probe --server IP:PORT --code CODE --role host|controller \
                 [--timeout SECS]" // 执行语句
            ); // 执行语句
            Ok(()) // 返回成功结果
        } // 结束代码块
        ProbeAction::Run { // 执行语句
            server, // 传入或列举 server
            code, // 传入或列举 code
            role, // 传入或列举 role
            timeout, // 传入或列举 timeout
        } => aurora_p2p::p2p::run_probe(server, code, role, timeout) // 匹配分支处理
            .await // 等待异步操作完成
            .map_err(|err| anyhow::anyhow!("aurora-server probe failed: {err}")), // 错误处理与转换
    } // 结束代码块
} // 结束代码块

async fn start_p2p() -> anyhow::Result<Option<RendezvousServer>> { // 定义异步函数 start_p2p
    if let Ok(value) = std::env::var("AURORA_P2P_ENABLED") { // 模式匹配条件分支
        if matches!(value.trim().to_lowercase().as_str(), "0" | "false" | "off") { // 条件判断
            info!("P2P rendezvous disabled via AURORA_P2P_ENABLED"); // 记录运行日志
            return Ok(None); // 返回结果
        } // 结束代码块
    } // 结束代码块
    let bind: SocketAddr = std::env::var("AURORA_P2P_BIND") // 绑定变量 bind
        .ok() // 调用方法 ok
        .map(|value| value.trim().to_string()) // 映射转换值
        .filter(|value| !value.is_empty()) // 按条件过滤
        .unwrap_or_else(|| format!("0.0.0.0:{P2P_PORT_DEFAULT}")) // 调用方法 unwrap_or_else
        .parse() // 调用方法 parse
        .context("AURORA_P2P_BIND must be a literal IP:PORT")?; // 错误处理与转换
    let max_rooms = std::env::var("AURORA_P2P_MAX_ROOMS") // 绑定变量 max_rooms
        .ok() // 调用方法 ok
        .and_then(|value| value.parse().ok()) // 映射转换值
        .unwrap_or(P2P_MAX_ROOMS_DEFAULT); // 调用方法 unwrap_or
    let room_ttl = std::env::var("AURORA_P2P_ROOM_TTL_SECS") // 绑定变量 room_ttl
        .ok() // 调用方法 ok
        .and_then(|value| value.parse::<u64>().ok()) // 映射转换值
        .filter(|value| *value > 0) // 按条件过滤
        .map(Duration::from_secs) // 映射转换值
        .unwrap_or_else(|| Duration::from_secs(PROBE_TTL_SECS)); // 调用方法 unwrap_or_else
    let config = ServerConfig { // 绑定变量 config
        max_rooms, // 传入或列举 max_rooms
        room_ttl, // 传入或列举 room_ttl
        ..ServerConfig::default() // 链式调用
    }; // 结束代码块
    let server = RendezvousServer::bind(bind, config).await?; // 绑定变量 server
    let local = server.local_addr()?; // 绑定变量 local
    info!(%local, max_rooms, room_ttl_secs = room_ttl.as_secs(), "Aurora P2P rendezvous listening"); // 记录运行日志
    let runner = server.clone(); // 绑定变量 runner
    tokio::spawn(async move { // 字段/参数 tokio
        if let Err(error) = runner.run().await { // 模式匹配条件分支
            warn!(%error, "Aurora P2P rendezvous stopped"); // 记录运行日志
        } // 结束代码块
    }); // 结束代码块
    Ok(Some(server)) // 返回成功结果
} // 结束代码块

pub(crate) fn router(state: AppState) -> Router { // 定义公开函数 router
    Router::new() // 执行语句
        .route("/", get(controller::admin_page)) // 调用方法 route
        .route("/admin", get(controller::admin_page)) // 调用方法 route
        .route("/app", get(controller::browser_app)) // 调用方法 route
        .route("/api/info", get(controller::root)) // 调用方法 route
        .route("/api/status", get(controller::status)) // 调用方法 route
        .route("/api/admin/session", get(controller::admin_session)) // 调用方法 route
        .route("/api/admin/login", post(controller::admin_login)) // 调用方法 route
        .route("/api/admin/logout", post(controller::admin_logout)) // 调用方法 route
        .route("/api/admin/change-password", post(controller::admin_change_password)) // 调用方法 route
        .route("/api/admin/overview", get(controller::admin_overview)) // 调用方法 route
        .route("/assets/{name}", get(controller::asset)) // 调用方法 route
        .route("/assets/icons/{name}", get(controller::icon)) // 调用方法 route
        .route("/manifest.webmanifest", get(controller::web_manifest)) // 调用方法 route
        .route("/sw.js", get(controller::service_worker)) // 调用方法 route
        .route("/favicon.ico", get(controller::favicon)) // 调用方法 route
        .route("/health", get(controller::admin_controller::health)) // 调用方法 route
        .route("/ws", get(controller::ws_handler)) // 调用方法 route
        .layer(DefaultBodyLimit::max(8 * 1024)) // 调用方法 layer
        .layer(middleware::from_fn(controller::security_headers)) // 调用方法 layer
        .with_state(state) // 调用方法 with_state
} // 结束代码块

fn load_admin_auth() -> anyhow::Result<AdminAuth> { // 定义函数 load_admin_auth
    let username = std::env::var("AURORA_ADMIN_USERNAME").unwrap_or_else(|_| "admin".into()); // 绑定变量 username
    let username_len = username.chars().count(); // 绑定变量 username_len
    if !(1..=64).contains(&username_len) { // 条件判断
        anyhow::bail!("AURORA_ADMIN_USERNAME must contain between 1 and 64 characters"); // 立即返回错误
    } // 结束代码块
    match std::env::var("AURORA_ADMIN_PASSWORD") { // 模式匹配分支
        Ok(password) => { // 返回成功结果
            let password_len = password.chars().count(); // 绑定变量 password_len
            if !(1..=128).contains(&password_len) { // 条件判断
                anyhow::bail!("AURORA_ADMIN_PASSWORD must contain between 1 and 128 characters"); // 立即返回错误
            } // 结束代码块
            Ok(AdminAuth::enabled(username, password)) // 返回成功结果
        } // 结束代码块
        Err(std::env::VarError::NotPresent) => { // 返回错误结果
            let config_path = resolve_config_path(); // 绑定变量 config_path
            if let Some(hash) = load_password_hash(&config_path) { // 模式匹配条件分支
                info!( // 记录运行日志
                    path = %config_path.display(), // 赋值 path
                    "loaded persisted administrator credentials" // 执行语句
                ); // 执行语句
                return Ok(AdminAuth::with_persisted_hash(username, config_path, hash)); // 返回结果
            } // 结束代码块
            info!("using built-in default administrator password; change required on first login"); // 记录运行日志
            Ok(AdminAuth::with_default_password(username, config_path)) // 返回成功结果
        } // 结束代码块
        Err(std::env::VarError::NotUnicode(_)) => { // 返回错误结果
            anyhow::bail!("AURORA_ADMIN_PASSWORD must be valid Unicode") // 立即返回错误
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod test_shims { // 声明子模块 test_shims
    pub(crate) use std::net::IpAddr; // 引入模块 std::net::IpAddr
    #[allow(unused_imports)] // 忽略指定编译警告
    pub(crate) use std::{net::SocketAddr, time::Duration}; // 引入模块 std::

    pub(crate) use aurora_proto::proto::{ // 引入模块 aurora_proto::proto::
        RelayClientMessage, RelayError, RelayServerMessage, PROTOCOL_VERSION, // 构造或分支 RelayClientMessage
    }; // 结束代码块
    pub(crate) use axum::http::{header, HeaderMap, HeaderValue, StatusCode}; // 引入模块 axum::http::
    pub(crate) use bytes::Bytes; // 引入模块 bytes::Bytes
    pub(crate) use tokio::sync::mpsc; // 引入模块 tokio::sync::mpsc

    #[allow(unused_imports)] // 忽略指定编译警告
    pub(crate) use crate::{ // 引入模块 crate::
        config::{ // 字段/参数 config
            bind_is_loopback, default_bind, IP_ACTIVE_ROOMS_LIMIT, IP_CREATE_LIMIT, IP_JOIN_LIMIT, // 执行语句
            JOIN_ATTEMPTS_LIMIT, // 构造或分支 JOIN_ATTEMPTS_LIMIT
        }, // 结束代码块
        model::{PeerHandle, PeerOutbound, Role}, // 字段/参数 model
        router, // 传入或列举 router
        controller::ws_controller::websocket_origin_allowed, // 字段/参数 controller
        controller::admin_controller::resolve_client_ip, // 字段/参数 controller
        AdminAuth, AppState, // 构造或分支 AdminAuth
    }; // 结束代码块

    pub(crate) fn create_room( // 定义公开函数 create_room
        state: &AppState, // 字段/参数 state
        code: &str, // 字段/参数 code
        tx: &mpsc::Sender<PeerOutbound>, // 字段/参数 tx
        peer_ip: IpAddr, // 字段/参数 peer_ip
    ) -> Result<(String, PeerHandle), RelayError> { // 执行语句
        state.store.create_room(code, tx, peer_ip, None) // 执行语句
    } // 结束代码块

    pub(crate) fn create_room_inner( // 定义公开函数 create_room_inner
        state: &AppState, // 字段/参数 state
        code: &str, // 字段/参数 code
        tx: &mpsc::Sender<PeerOutbound>, // 字段/参数 tx
        peer_ip: IpAddr, // 字段/参数 peer_ip
        token: Option<[u8; 32]>, // 字段/参数 token
    ) -> Result<(String, PeerHandle), RelayError> { // 执行语句
        state.store.create_room(code, tx, peer_ip, token) // 执行语句
    } // 结束代码块

    pub(crate) fn attach_host( // 定义公开函数 attach_host
        state: &AppState, // 字段/参数 state
        code: &str, // 字段/参数 code
        tx: &mpsc::Sender<PeerOutbound>, // 字段/参数 tx
        peer_ip: IpAddr, // 字段/参数 peer_ip
        token: &[u8; 32], // 字段/参数 token
        slot_index: usize, // 字段/参数 slot_index
    ) -> Result<(String, PeerHandle), RelayError> { // 执行语句
        state.store.attach_host(code, tx, peer_ip, token, slot_index) // 执行语句
    } // 结束代码块

    pub(crate) fn join_room( // 定义公开函数 join_room
        state: &AppState, // 字段/参数 state
        code: &str, // 字段/参数 code
        tx: &mpsc::Sender<PeerOutbound>, // 字段/参数 tx
        peer_ip: IpAddr, // 字段/参数 peer_ip
    ) -> Result<(String, PeerHandle), RelayError> { // 执行语句
        state.store.join_room(code, tx, peer_ip) // 执行语句
    } // 结束代码块

    pub(crate) fn target_peer( // 定义公开函数 target_peer
        state: &AppState, // 字段/参数 state
        code: &str, // 字段/参数 code
        role: Role, // 字段/参数 role
        id: u64, // 字段/参数 id
    ) -> Option<PeerHandle> { // 执行语句
        state.store.target_peer(code, role, id) // 执行语句
    } // 结束代码块

    pub(crate) fn peer_is_present(state: &AppState, code: &str, role: Role, peer_id: u64) -> bool { // 定义公开函数 peer_is_present
        state.store.peer_is_present(code, role, peer_id) // 执行语句
    } // 结束代码块

    pub(crate) fn leave_room(state: &AppState, code: &str, role: Role, peer_id: u64) { // 定义公开函数 leave_room
        state.store.leave_room(code, role, peer_id) // 执行语句
    } // 结束代码块

    pub(crate) async fn notify_host_joined(state: &AppState, code: &str, controller_id: u64) { // 定义公开异步函数 notify_host_joined
        crate::service::notify_host_joined(&state.store, code, controller_id).await // 字段/参数 crate
    } // 结束代码块

    pub(crate) async fn forward_to_peer( // 定义公开异步函数 forward_to_peer
        state: &AppState, // 字段/参数 state
        code: &str, // 字段/参数 code
        peer_id: u64, // 字段/参数 peer_id
        role: Role, // 字段/参数 role
        message: PeerOutbound, // 字段/参数 message
    ) -> anyhow::Result<()> { // 执行语句
        let Some(target) = state.store.target_peer(code, role, peer_id) else { // 绑定变量 Some
            return Ok(()); // 返回结果
        }; // 结束代码块
        target // 执行语句
            .tx // 调用方法 tx
            .send(message) // 调用方法 send
            .await // 等待异步操作完成
            .map_err(|_| anyhow::anyhow!("target peer left the room")) // 错误处理与转换
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
use test_shims::*; // 引入模块 test_shims::*

#[cfg(test)] // 仅测试环境编译
mod probe_cli_tests { // 声明子模块 probe_cli_tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn parse_probe_args_supports_help_and_valid_flags() { // 定义函数 parse_probe_args_supports_help_and_valid_flags
        assert_eq!( // 断言校验结果
            parse_probe_args(&["--help".into()]).unwrap(), // 调用 parse_probe_args
            ProbeAction::Help // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            parse_probe_args(&[ // 调用 parse_probe_args
                "--server".into(), // 执行语句
                "127.0.0.1:8765".into(), // 执行语句
                "--code".into(), // 执行语句
                "123456789".into(), // 执行语句
                "--role".into(), // 执行语句
                "host".into(), // 执行语句
                "--timeout".into(), // 执行语句
                "10".into(), // 执行语句
            ]) // 执行语句
            .unwrap(), // 提取结果值
            ProbeAction::Run { // 执行语句
                server: "127.0.0.1:8765".parse().unwrap(), // 字段/参数 server
                code: "123456789".into(), // 字段/参数 code
                role: aurora_proto::proto::Role::Host, // 字段/参数 role
                timeout: Duration::from_secs(10), // 字段/参数 timeout
            } // 结束代码块
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn parse_probe_args_rejects_invalid_inputs() { // 定义函数 parse_probe_args_rejects_invalid_inputs
        assert!(parse_probe_args(&[]).is_err()); // 断言校验结果
        assert!(parse_probe_args(&[ // 断言校验结果
            "--server".into(), // 执行语句
            "not-an-addr".into(), // 执行语句
            "--code".into(), // 执行语句
            "123456789".into(), // 执行语句
            "--role".into(), // 执行语句
            "host".into(), // 执行语句
        ]) // 执行语句
        .is_err()); // 调用方法 is_err
        assert!(parse_probe_args(&[ // 断言校验结果
            "--server".into(), // 执行语句
            "127.0.0.1:8765".into(), // 执行语句
            "--code".into(), // 执行语句
            "123456789".into(), // 执行语句
            "--role".into(), // 执行语句
            "invalid".into(), // 执行语句
        ]) // 执行语句
        .is_err()); // 调用方法 is_err
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
include!("main_tests.rs"); // 执行语句
