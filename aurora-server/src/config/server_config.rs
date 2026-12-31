//! 中继服务配置层（对应 Java 工程中的 `config` 包）。

use std::{net::SocketAddr, time::Duration}; // 引入模块 std::

use aurora_proto::proto::{DEFAULT_PORT, MAX_WS_MESSAGE}; // 引入模块 aurora_proto::proto::

pub const MAX_ROOMS_DEFAULT: usize = 4096; // 定义常量 MAX_ROOMS_DEFAULT
pub const P2P_PORT_DEFAULT: u16 = DEFAULT_PORT; // 定义常量 P2P_PORT_DEFAULT
/// 每条 relay 二进制载荷上限与 WebSocket 帧上限一致（支持明文视频大包单帧直发）。
pub const MAX_PAYLOAD_BYTES: usize = MAX_WS_MESSAGE; // 定义常量 MAX_PAYLOAD_BYTES
/// 低延迟有界背压队列：放大至 128 以容纳突发关键帧与多路分片不阻塞。
pub const OUTBOUND_QUEUE: usize = 128; // 定义常量 OUTBOUND_QUEUE
/// 活跃时间更新节流间隔，避免视频帧热路径反复争抢全局写锁。
pub const TOUCH_THROTTLE: Duration = Duration::from_secs(2); // 定义常量 TOUCH_THROTTLE

pub const JOIN_ATTEMPTS_WINDOW: Duration = Duration::from_secs(60); // 定义常量 JOIN_ATTEMPTS_WINDOW
pub const JOIN_ATTEMPTS_LIMIT: usize = 10; // 定义常量 JOIN_ATTEMPTS_LIMIT
pub const IP_CREATE_WINDOW: Duration = Duration::from_secs(10 * 60); // 定义常量 IP_CREATE_WINDOW
pub const IP_CREATE_LIMIT: usize = 20; // 定义常量 IP_CREATE_LIMIT
pub const IP_ACTIVE_ROOMS_LIMIT: usize = 8; // 定义常量 IP_ACTIVE_ROOMS_LIMIT
pub const IP_JOIN_WINDOW: Duration = Duration::from_secs(60); // 定义常量 IP_JOIN_WINDOW
pub const IP_JOIN_LIMIT: usize = 60; // 定义常量 IP_JOIN_LIMIT
pub const ADMIN_COOKIE_NAME: &str = "aurora_admin_session"; // 定义常量 ADMIN_COOKIE_NAME

pub fn default_bind() -> String { // 定义公开函数 default_bind
    format!("0.0.0.0:{DEFAULT_PORT}") // 格式化字符串
} // 结束代码块

/// 判断绑定地址是否为回环地址。
pub fn bind_is_loopback(bind: &str) -> Option<bool> { // 定义公开函数 bind_is_loopback
    bind.parse::<SocketAddr>() // 执行语句
        .ok() // 调用方法 ok
        .map(|addr| addr.ip().is_loopback()) // 映射转换值
} // 结束代码块

pub fn env_flag(name: &str) -> bool { // 定义公开函数 env_flag
    matches!( // 执行语句
        std::env::var(name).as_deref(), // 字段/参数 std
        Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes") | Ok("on") // 返回成功结果
    ) // 结束代码块
} // 结束代码块

pub fn allowed_origins_from_env() -> Vec<String> { // 定义公开函数 allowed_origins_from_env
    std::env::var("AURORA_ALLOWED_ORIGINS") // 字段/参数 std
        .ok() // 调用方法 ok
        .map(|value| { // 映射转换值
            value // 执行语句
                .split(',') // 调用方法 split
                .map(str::trim) // 映射转换值
                .filter(|origin| !origin.is_empty()) // 按条件过滤
                .map(|origin| origin.trim_end_matches('/').to_string()) // 映射转换值
                .collect() // 收集为集合
        }) // 结束代码块
        .unwrap_or_default() // 调用方法 unwrap_or_default
} // 结束代码块
