//! 中继服务配置层（对应 Java 工程中的 `config` 包）。

use std::{net::SocketAddr, time::Duration};

use aurora_common::proto::{DEFAULT_PORT, MAX_WS_MESSAGE};

pub const MAX_ROOMS_DEFAULT: usize = 4096;
pub const P2P_PORT_DEFAULT: u16 = DEFAULT_PORT;
/// 每条 relay 二进制载荷上限与 WebSocket 帧上限一致（支持明文视频大包单帧直发）。
pub const MAX_PAYLOAD_BYTES: usize = MAX_WS_MESSAGE;
/// 低延迟有界背压队列：放大至 128 以容纳突发关键帧与多路分片不阻塞。
pub const OUTBOUND_QUEUE: usize = 128;
/// 活跃时间更新节流间隔，避免视频帧热路径反复争抢全局写锁。
pub const TOUCH_THROTTLE: Duration = Duration::from_secs(2);

pub const JOIN_ATTEMPTS_WINDOW: Duration = Duration::from_secs(60);
pub const JOIN_ATTEMPTS_LIMIT: usize = 10;
pub const IP_CREATE_WINDOW: Duration = Duration::from_secs(10 * 60);
pub const IP_CREATE_LIMIT: usize = 20;
pub const IP_ACTIVE_ROOMS_LIMIT: usize = 8;
pub const IP_JOIN_WINDOW: Duration = Duration::from_secs(60);
pub const IP_JOIN_LIMIT: usize = 60;
pub const ADMIN_COOKIE_NAME: &str = "aurora_admin_session";

pub fn default_bind() -> String {
    format!("0.0.0.0:{DEFAULT_PORT}")
}

/// 判断绑定地址是否为回环地址。
pub fn bind_is_loopback(bind: &str) -> Option<bool> {
    bind.parse::<SocketAddr>()
        .ok()
        .map(|addr| addr.ip().is_loopback())
}

pub fn env_flag(name: &str) -> bool {
    matches!(
        std::env::var(name).as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes") | Ok("on")
    )
}

pub fn allowed_origins_from_env() -> Vec<String> {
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
