//! 公共状态与管理员控制台 API 控制器（对应 Java Spring `@RestController`）。

use std::{
    net::{IpAddr, SocketAddr},
    time::Instant,
};

use aurora_common::proto::{RelayHttpInfo, PROTOCOL_VERSION};
use axum::{
    extract::{connect_info::ConnectInfo, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use tracing::{info, warn};

use crate::{
    service::admin_auth_service::{self as admin, AdminLoginError, ChangePasswordError},
    config::ADMIN_COOKIE_NAME,
    model::{
        AdminChangePasswordRequest, AdminLoginRequest, AdminLoginResponse, AdminOverviewResponse,
        AdminPeerInfo, AdminSessionInfo, AdminSessionResponse, HealthResponse, P2pHealthInfo,
        RootInfo, StatusResponse,
    },
    service::build_status,
    AppState,
};

pub async fn root() -> Json<RootInfo> {
    Json(RootInfo {
        service: "aurora-server",
        protocol: PROTOCOL_VERSION,
        websocket: "/ws",
    })
}

pub async fn status(State(state): State<AppState>) -> Result<Json<StatusResponse>, Response> {
    let guard = state
        .store
        .inner
        .lock()
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "relay lock poisoned").into_response())?;
    Ok(Json(build_status(state.p2p.as_ref(), &guard, Instant::now())))
}

pub async fn health(State(state): State<AppState>) -> Result<Json<HealthResponse>, Response> {
    let guard = state
        .store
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
            service: "aurora-server".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            protocol: PROTOCOL_VERSION,
            rooms: guard.rooms.len(),
            max_rooms: guard.max_rooms,
        },
        p2p,
    }))
}

pub async fn admin_session(State(state): State<AppState>, headers: HeaderMap) -> Response {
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

pub async fn admin_login(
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

pub async fn admin_logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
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

pub async fn admin_change_password(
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
            admin_error(StatusCode::BAD_REQUEST, "新密码长度必须为 1–128 个字符")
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

pub async fn admin_overview(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(token) = admin_cookie_token(&headers) else {
        return admin_error(StatusCode::UNAUTHORIZED, "请先登录管理员控制台");
    };
    if !state.admin.validate(&token) {
        return admin_error(StatusCode::UNAUTHORIZED, "登录已过期，请重新登录");
    }
    let guard = match state.store.inner.lock() {
        Ok(guard) => guard,
        Err(_) => {
            return admin_error(StatusCode::INTERNAL_SERVER_ERROR, "relay lock poisoned");
        }
    };
    let now = Instant::now();
    let status = build_status(state.p2p.as_ref(), &guard, now);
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

pub fn resolve_client_ip(peer: IpAddr, headers: &HeaderMap, trust_proxy: bool) -> IpAddr {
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
