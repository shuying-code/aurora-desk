//! 公共状态与管理员控制台 API 控制器（对应 Java Spring `@RestController`）。

use std::{ // 引入模块 std::
    net::{IpAddr, SocketAddr}, // 字段/参数 net
    time::Instant, // 字段/参数 time
}; // 结束代码块

use aurora_proto::proto::{RelayHttpInfo, PROTOCOL_VERSION}; // 引入模块 aurora_proto::proto::
use axum::{ // 引入模块 axum::
    extract::{connect_info::ConnectInfo, State}, // 字段/参数 extract
    http::{header, HeaderMap, HeaderValue, StatusCode}, // 字段/参数 http
    response::{IntoResponse, Response}, // 字段/参数 response
    Json, // 构造或分支 Json
}; // 结束代码块
use serde::Serialize; // 引入模块 serde::Serialize
use tracing::{info, warn}; // 引入模块 tracing::

use crate::{ // 引入模块 crate::
    service::admin_auth_service::{self as admin, AdminLoginError, ChangePasswordError}, // 字段/参数 service
    config::ADMIN_COOKIE_NAME, // 字段/参数 config
    model::{ // 字段/参数 model
        AdminChangePasswordRequest, AdminLoginRequest, AdminLoginResponse, AdminOverviewResponse, // 构造或分支 AdminChangePasswordRequest
        AdminPeerInfo, AdminSessionInfo, AdminSessionResponse, HealthResponse, P2pHealthInfo, // 构造或分支 AdminPeerInfo
        RootInfo, StatusResponse, // 构造或分支 RootInfo
    }, // 结束代码块
    service::build_status, // 字段/参数 service
    AppState, // 构造或分支 AppState
}; // 结束代码块

pub async fn root() -> Json<RootInfo> { // 定义公开异步函数 root
    Json(RootInfo { // 调用 Json
        service: "aurora-server", // 字段/参数 service
        protocol: PROTOCOL_VERSION, // 字段/参数 protocol
        websocket: "/ws", // 字段/参数 websocket
    }) // 结束代码块
} // 结束代码块

pub async fn status(State(state): State<AppState>) -> Result<Json<StatusResponse>, Response> { // 定义公开异步函数 status
    let guard = state // 绑定变量 guard
        .store // 调用方法 store
        .inner // 调用方法 inner
        .lock() // 调用方法 lock
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "relay lock poisoned").into_response())?; // 错误处理与转换
    Ok(Json(build_status(state.p2p.as_ref(), &guard, Instant::now()))) // 返回成功结果
} // 结束代码块

pub async fn health(State(state): State<AppState>) -> Result<Json<HealthResponse>, Response> { // 定义公开异步函数 health
    let guard = state // 绑定变量 guard
        .store // 调用方法 store
        .inner // 调用方法 inner
        .lock() // 调用方法 lock
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "relay lock poisoned").into_response())?; // 错误处理与转换
    let p2p = state.p2p.as_ref().map(|server| { // 绑定变量 p2p
        let stats = server.stats(); // 绑定变量 stats
        P2pHealthInfo { // 构造或分支 P2pHealthInfo
            enabled: true, // 字段/参数 enabled
            rooms: stats.rooms, // 字段/参数 rooms
            max_rooms: stats.max_rooms, // 字段/参数 max_rooms
            probes: stats.probes, // 字段/参数 probes
            rejected: stats.rejected, // 字段/参数 rejected
            rate_limited: stats.rate_limited, // 字段/参数 rate_limited
        } // 结束代码块
    }); // 结束代码块
    Ok(Json(HealthResponse { // 返回成功结果
        relay: RelayHttpInfo { // 字段/参数 relay
            service: "aurora-server".into(), // 字段/参数 service
            version: env!("CARGO_PKG_VERSION").into(), // 字段/参数 version
            protocol: PROTOCOL_VERSION, // 字段/参数 protocol
            rooms: guard.rooms.len(), // 字段/参数 rooms
            max_rooms: guard.max_rooms, // 字段/参数 max_rooms
        }, // 结束代码块
        p2p, // 传入或列举 p2p
    })) // 执行语句
} // 结束代码块

pub async fn admin_session(State(state): State<AppState>, headers: HeaderMap) -> Response { // 定义公开异步函数 admin_session
    let enabled = state.admin.is_enabled(); // 绑定变量 enabled
    let token = admin_cookie_token(&headers); // 绑定变量 token
    let authenticated = token // 绑定变量 authenticated
        .as_deref() // 调用方法 as_deref
        .is_some_and(|token| state.admin.validate(token)); // 调用方法 is_some_and
    let cookie = if authenticated { // 绑定变量 cookie
        token // 执行语句
            .as_deref() // 调用方法 as_deref
            .map(|token| admin_session_cookie(token, request_is_https(&headers, state.trust_proxy))) // 映射转换值
    } else if token.is_some() { // 否则若满足条件
        Some(clear_admin_session_cookie(request_is_https( // 构造有值选项
            &headers, // 执行语句
            state.trust_proxy, // 执行语句
        ))) // 执行语句
    } else { // 否则分支
        None // 空选项值
    }; // 结束代码块
    admin_json( // 调用 admin_json
        AdminSessionResponse { // 构造或分支 AdminSessionResponse
            enabled, // 传入或列举 enabled
            authenticated, // 传入或列举 authenticated
            username: authenticated.then(|| state.admin.username().unwrap_or_default().to_string()), // 字段/参数 username
            idle_timeout_secs: admin::SESSION_IDLE.as_secs(), // 字段/参数 idle_timeout_secs
            password_change_required: state.admin.password_change_required(), // 字段/参数 password_change_required
        }, // 结束代码块
        cookie, // 传入或列举 cookie
    ) // 结束代码块
} // 结束代码块

pub async fn admin_login( // 定义公开异步函数 admin_login
    State(state): State<AppState>, // 调用 State
    ConnectInfo(peer): ConnectInfo<SocketAddr>, // 调用 ConnectInfo
    headers: HeaderMap, // 字段/参数 headers
    Json(request): Json<AdminLoginRequest>, // 调用 Json
) -> Response { // 执行语句
    let peer_ip = resolve_client_ip(peer.ip(), &headers, state.trust_proxy); // 绑定变量 peer_ip
    if request.username.chars().count() > 64 || request.password.chars().count() > 128 { // 条件判断
        return admin_error(StatusCode::UNAUTHORIZED, "用户名或密码错误"); // 返回结果
    } // 结束代码块
    match state // 模式匹配分支
        .admin // 调用方法 admin
        .login(&request.username, &request.password, peer_ip) // 调用方法 login
    { // 开始代码块
        Ok(result) => { // 返回成功结果
            info!(ip = %peer_ip, "administrator signed in"); // 记录运行日志
            let secure = request_is_https(&headers, state.trust_proxy); // 绑定变量 secure
            admin_json( // 调用 admin_json
                AdminLoginResponse { // 构造或分支 AdminLoginResponse
                    authenticated: true, // 字段/参数 authenticated
                    username: state.admin.username().unwrap_or_default().to_string(), // 字段/参数 username
                    idle_timeout_secs: admin::SESSION_IDLE.as_secs(), // 字段/参数 idle_timeout_secs
                    password_change_required: result.password_change_required, // 字段/参数 password_change_required
                }, // 结束代码块
                Some(admin_session_cookie(&result.token, secure)), // 构造有值选项
            ) // 结束代码块
        } // 结束代码块
        Err(AdminLoginError::Disabled) => admin_error( // 返回错误结果
            StatusCode::SERVICE_UNAVAILABLE, // 执行语句
            "管理员登录尚未配置，请设置 AURORA_ADMIN_PASSWORD", // 执行语句
        ), // 结束代码块
        Err(AdminLoginError::RateLimited) => { // 返回错误结果
            warn!(ip = %peer_ip, "administrator login rate limited"); // 记录运行日志
            admin_error(StatusCode::TOO_MANY_REQUESTS, "登录尝试过多，请稍后再试") // 调用 admin_error
        } // 结束代码块
        Err(AdminLoginError::InvalidCredentials) => { // 返回错误结果
            warn!(ip = %peer_ip, "administrator login failed"); // 记录运行日志
            admin_error(StatusCode::UNAUTHORIZED, "用户名或密码错误") // 调用 admin_error
        } // 结束代码块
        Err(AdminLoginError::Unavailable) => { // 返回错误结果
            admin_error(StatusCode::INTERNAL_SERVER_ERROR, "管理员登录暂不可用") // 调用 admin_error
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

pub async fn admin_logout(State(state): State<AppState>, headers: HeaderMap) -> Response { // 定义公开异步函数 admin_logout
    if let Some(token) = admin_cookie_token(&headers) { // 模式匹配条件分支
        state.admin.logout(&token); // 执行语句
    } // 结束代码块
    admin_json( // 调用 admin_json
        serde_json::json!({ "ok": true }), // 字段/参数 serde_json
        Some(clear_admin_session_cookie(request_is_https( // 构造有值选项
            &headers, // 执行语句
            state.trust_proxy, // 执行语句
        ))), // 执行语句
    ) // 结束代码块
} // 结束代码块

pub async fn admin_change_password( // 定义公开异步函数 admin_change_password
    State(state): State<AppState>, // 调用 State
    headers: HeaderMap, // 字段/参数 headers
    Json(request): Json<AdminChangePasswordRequest>, // 调用 Json
) -> Response { // 执行语句
    let token = match admin_cookie_token(&headers) { // 绑定变量 token
        Some(token) if state.admin.validate(&token) => token, // 构造有值选项
        _ => return admin_error(StatusCode::UNAUTHORIZED, "请先登录"), // 匹配分支处理
    }; // 结束代码块
    if request.old_password.chars().count() > 128 || request.new_password.chars().count() > 128 { // 条件判断
        return admin_error(StatusCode::BAD_REQUEST, "密码长度无效"); // 返回结果
    } // 结束代码块
    match state // 模式匹配分支
        .admin // 调用方法 admin
        .change_password(&request.old_password, &request.new_password) // 调用方法 change_password
    { // 开始代码块
        Ok(()) => { // 返回成功结果
            info!("administrator password changed"); // 记录运行日志
            let secure = request_is_https(&headers, state.trust_proxy); // 绑定变量 secure
            admin_json( // 调用 admin_json
                serde_json::json!({ "ok": true }), // 字段/参数 serde_json
                Some(admin_session_cookie(&token, secure)), // 构造有值选项
            ) // 结束代码块
        } // 结束代码块
        Err(ChangePasswordError::InvalidOldPassword) => { // 返回错误结果
            warn!("administrator password change failed: wrong old password"); // 记录运行日志
            admin_error(StatusCode::UNAUTHORIZED, "原密码错误") // 调用 admin_error
        } // 结束代码块
        Err(ChangePasswordError::InvalidNewPassword) => { // 返回错误结果
            admin_error(StatusCode::BAD_REQUEST, "新密码长度必须为 1–128 个字符") // 调用 admin_error
        } // 结束代码块
        Err(ChangePasswordError::Unavailable) => { // 返回错误结果
            admin_error(StatusCode::INTERNAL_SERVER_ERROR, "修改密码暂不可用") // 调用 admin_error
        } // 结束代码块
        Err(ChangePasswordError::IoError) => { // 返回错误结果
            warn!("administrator password change failed: could not persist hash file"); // 记录运行日志
            admin_error(StatusCode::INTERNAL_SERVER_ERROR, "无法保存新密码，请检查磁盘权限") // 调用 admin_error
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

pub async fn admin_overview(State(state): State<AppState>, headers: HeaderMap) -> Response { // 定义公开异步函数 admin_overview
    let Some(token) = admin_cookie_token(&headers) else { // 绑定变量 Some
        return admin_error(StatusCode::UNAUTHORIZED, "请先登录管理员控制台"); // 返回结果
    }; // 结束代码块
    if !state.admin.validate(&token) { // 条件判断
        return admin_error(StatusCode::UNAUTHORIZED, "登录已过期，请重新登录"); // 返回结果
    } // 结束代码块
    let guard = match state.store.inner.lock() { // 绑定变量 guard
        Ok(guard) => guard, // 返回成功结果
        Err(_) => { // 返回错误结果
            return admin_error(StatusCode::INTERNAL_SERVER_ERROR, "relay lock poisoned"); // 返回结果
        } // 结束代码块
    }; // 结束代码块
    let now = Instant::now(); // 绑定变量 now
    let status = build_status(state.p2p.as_ref(), &guard, now); // 绑定变量 status
    let mut rooms: Vec<_> = guard.rooms.iter().collect(); // 声明可变变量 rooms
    rooms.sort_by(|(_, left), (_, right)| right.created_at.cmp(&left.created_at)); // 执行语句
    let sessions = rooms // 绑定变量 sessions
        .into_iter() // 调用方法 into_iter
        .map(|(code, room)| AdminSessionInfo { // 映射转换值
            session_code: code.clone(), // 字段/参数 session_code
            phase: if room.controller_count() != 0 { // 字段/参数 phase
                "connected" // 执行语句
            } else { // 否则分支
                "waiting" // 执行语句
            }, // 结束代码块
            can_control: room.can_control(), // 字段/参数 can_control
            clients: room.controller_count(), // 字段/参数 clients
            created_secs_ago: now.saturating_duration_since(room.created_at).as_secs(), // 字段/参数 created_secs_ago
            idle_secs: now.saturating_duration_since(room.last_activity).as_secs(), // 字段/参数 idle_secs
            host: room.host.as_ref().map(|peer| AdminPeerInfo { // 字段/参数 host
                ip: peer.ip.to_string(), // 字段/参数 ip
                connected_secs: now.saturating_duration_since(peer.connected_at).as_secs(), // 字段/参数 connected_secs
            }), // 执行语句
            controller: room.primary_controller().map(|peer| AdminPeerInfo { // 字段/参数 controller
                ip: peer.ip.to_string(), // 字段/参数 ip
                connected_secs: now.saturating_duration_since(peer.connected_at).as_secs(), // 字段/参数 connected_secs
            }), // 执行语句
        }) // 结束代码块
        .collect(); // 收集为集合
    drop(guard); // 调用 drop
    let secure = request_is_https(&headers, state.trust_proxy); // 绑定变量 secure
    admin_json( // 调用 admin_json
        AdminOverviewResponse { status, sessions }, // 构造或分支 AdminOverviewResponse
        Some(admin_session_cookie(&token, secure)), // 构造有值选项
    ) // 结束代码块
} // 结束代码块

fn admin_json<T: Serialize>(value: T, cookie: Option<String>) -> Response { // 定义函数 admin_json
    let mut headers = HeaderMap::new(); // 声明可变变量 headers
    headers.insert( // 执行语句
        header::CACHE_CONTROL, // 字段/参数 header
        HeaderValue::from_static("no-store, private"), // 执行语句
    ); // 执行语句
    if let Some(cookie) = cookie { // 模式匹配条件分支
        if let Ok(value) = HeaderValue::from_str(&cookie) { // 模式匹配条件分支
            headers.insert(header::SET_COOKIE, value); // 执行语句
        } // 结束代码块
    } // 结束代码块
    (headers, Json(value)).into_response() // 执行语句
} // 结束代码块

fn admin_error(status: StatusCode, message: &'static str) -> Response { // 定义函数 admin_error
    let mut headers = HeaderMap::new(); // 声明可变变量 headers
    headers.insert( // 执行语句
        header::CACHE_CONTROL, // 字段/参数 header
        HeaderValue::from_static("no-store, private"), // 执行语句
    ); // 执行语句
    ( // 开始代码块
        status, // 传入或列举 status
        headers, // 传入或列举 headers
        Json(serde_json::json!({ "error": message })), // 调用 Json
    ) // 结束代码块
        .into_response() // 调用方法 into_response
} // 结束代码块

fn admin_cookie_token(headers: &HeaderMap) -> Option<String> { // 定义函数 admin_cookie_token
    let value = headers.get(header::COOKIE)?.to_str().ok()?; // 绑定变量 value
    value.split(';').find_map(|part| { // 执行语句
        let (name, value) = part.split_once('=')?; // 解构绑定变量
        (name.trim() == ADMIN_COOKIE_NAME).then(|| value.trim().to_string()) // 执行语句
    }) // 结束代码块
} // 结束代码块

fn admin_session_cookie(token: &str, secure: bool) -> String { // 定义函数 admin_session_cookie
    let secure = if secure { "; Secure" } else { "" }; // 绑定变量 secure
    format!( // 格式化字符串
        "{ADMIN_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{secure}", // 执行语句
        admin::SESSION_IDLE.as_secs() // 字段/参数 admin
    ) // 结束代码块
} // 结束代码块

fn clear_admin_session_cookie(secure: bool) -> String { // 定义函数 clear_admin_session_cookie
    let secure = if secure { "; Secure" } else { "" }; // 绑定变量 secure
    format!("{ADMIN_COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{secure}") // 格式化字符串
} // 结束代码块

fn request_is_https(headers: &HeaderMap, trust_proxy: bool) -> bool { // 定义函数 request_is_https
    if !trust_proxy { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    headers // 执行语句
        .get("x-forwarded-proto") // 调用方法 get
        .and_then(|value| value.to_str().ok()) // 映射转换值
        .and_then(|value| value.split(',').next()) // 映射转换值
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("https")) // 调用方法 is_some_and
} // 结束代码块

pub fn resolve_client_ip(peer: IpAddr, headers: &HeaderMap, trust_proxy: bool) -> IpAddr { // 定义公开函数 resolve_client_ip
    if !trust_proxy { // 条件判断
        return peer; // 返回结果
    } // 结束代码块
    if let Some(value) = headers // 模式匹配条件分支
        .get("x-real-ip") // 调用方法 get
        .and_then(|value| value.to_str().ok()) // 映射转换值
    { // 开始代码块
        if let Some(ip) = parse_forwarded_ip(value) { // 模式匹配条件分支
            return ip; // 返回结果
        } // 结束代码块
    } // 结束代码块
    if let Some(value) = headers // 模式匹配条件分支
        .get("x-forwarded-for") // 调用方法 get
        .and_then(|value| value.to_str().ok()) // 映射转换值
    { // 开始代码块
        let candidate = value.rsplit(',').next().unwrap_or(value).trim(); // 绑定变量 candidate
        if let Some(ip) = parse_forwarded_ip(candidate) { // 模式匹配条件分支
            return ip; // 返回结果
        } // 结束代码块
    } // 结束代码块
    peer // 执行语句
} // 结束代码块

fn parse_forwarded_ip(value: &str) -> Option<IpAddr> { // 定义函数 parse_forwarded_ip
    let value = value.trim().trim_matches('"'); // 绑定变量 value
    if let Ok(ip) = value.parse::<IpAddr>() { // 模式匹配条件分支
        return Some(ip); // 返回结果
    } // 结束代码块
    value.parse::<SocketAddr>().ok().map(|addr| addr.ip()) // 执行语句
} // 结束代码块
