//! P2P 配置与常量定义（对应 Java 工程中的 config 配置包）。

//! P2P 配置与常量（对应 Java 工程中的 `config` 包）。

use std::{ // 引入模块 std::
    net::{IpAddr, SocketAddr}, // 字段/参数 net
    time::Duration, // 字段/参数 time
}; // 结束代码块

use anyhow::{anyhow, bail, Result}; // 引入模块 anyhow::
use crate::proto::DEFAULT_PORT; // 引入模块 crate::proto::DEFAULT_PORT

/// 独立 P2P rendezvous 服务的历史默认端口；内嵌在 `aurora-relay` 时默认复用 relay 端口（8765）。
pub const DEFAULT_P2P_PORT: u16 = 8766; // 定义常量 DEFAULT_P2P_PORT
pub const DEFAULT_MAX_ROOMS: usize = 1024; // 定义常量 DEFAULT_MAX_ROOMS
pub const PROBE_TTL_SECS: u64 = 120; // 定义常量 PROBE_TTL_SECS
pub const PROBE_INTERVAL: Duration = Duration::from_millis(250); // 定义常量 PROBE_INTERVAL

pub const MAGIC: &[u8; 11] = b"AURORA-P2P1"; // 定义常量 MAGIC
pub const PUNCH_MAGIC: &[u8; 13] = b"AURORA-PUNCH1"; // 定义常量 PUNCH_MAGIC
pub(crate) const PROBE_LEN: usize = MAGIC.len() + 9 + 1 + 8; // 定义常量 PROBE_LEN

pub const DEFAULT_P2P_DATA_TIMEOUT: Duration = Duration::from_secs(12); // 定义常量 DEFAULT_P2P_DATA_TIMEOUT
pub const P2P_IDLE_TIMEOUT: Duration = Duration::from_secs(6); // 定义常量 P2P_IDLE_TIMEOUT
pub const P2P_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(1); // 定义常量 P2P_KEEPALIVE_INTERVAL
pub const P2P_ACK_TIMEOUT: Duration = Duration::from_secs(4); // 定义常量 P2P_ACK_TIMEOUT

/// 并发双向打洞引擎配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
pub struct PunchConfig { // 定义结构体 PunchConfig
    /// 周期性发送打洞包的间隔（原实现只发 3 个包 120ms 即放弃）。
    pub punch_interval: Duration, // 字段/参数 punch_interval
    /// 单次打洞最大等待时间。
    pub punch_timeout: Duration, // 字段/参数 punch_timeout
    /// 收到对端有效打洞包后立即回发的确认 burst 数量。
    pub ack_burst: usize, // 字段/参数 ack_burst
} // 结束代码块

impl Default for PunchConfig { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            punch_interval: Duration::from_millis(80), // 字段/参数 punch_interval
            punch_timeout: Duration::from_secs(4), // 字段/参数 punch_timeout
            ack_burst: 3, // 字段/参数 ack_burst
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// Rendezvous 服务端运行时配置。
#[derive(Debug, Clone)] // 派生常用特征实现
pub struct ServerConfig { // 定义结构体 ServerConfig
    pub max_rooms: usize, // 字段/参数 max_rooms
    pub room_ttl: Duration, // 字段/参数 room_ttl
    pub probe_burst: f64, // 字段/参数 probe_burst
    pub probe_rate_per_second: f64, // 字段/参数 probe_rate_per_second
} // 结束代码块

impl Default for ServerConfig { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            max_rooms: DEFAULT_MAX_ROOMS, // 字段/参数 max_rooms
            room_ttl: Duration::from_secs(PROBE_TTL_SECS), // 字段/参数 room_ttl
            probe_burst: 40.0, // 字段/参数 probe_burst
            probe_rate_per_second: 20.0, // 字段/参数 probe_rate_per_second
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl ServerConfig { // 实现方法或特征
    pub(crate) fn validate(&self) -> Result<()> { // 定义公开函数 validate
        if self.max_rooms == 0 { // 条件判断
            bail!("p2p max_rooms must be greater than zero"); // 立即返回错误
        } // 结束代码块
        if self.room_ttl.is_zero() { // 条件判断
            bail!("p2p room_ttl must be greater than zero"); // 立即返回错误
        } // 结束代码块
        if self.probe_burst < 1.0 || self.probe_rate_per_second <= 0.0 { // 条件判断
            bail!("p2p probe rate limits must be positive"); // 立即返回错误
        } // 结束代码块
        Ok(()) // 返回成功结果
    } // 结束代码块
} // 结束代码块

pub fn default_server(port: u16) -> SocketAddr { // 定义公开函数 default_server
    SocketAddr::from(( // 执行语句
        [127, 0, 0, 1], // 执行语句
        if port == 0 { DEFAULT_P2P_PORT } else { port }, // 条件判断
    )) // 执行语句
} // 结束代码块

/// 推导 P2P rendezvous UDP 地址。
///
/// 规则：
/// 1. 显式配置了非空 `configured` 时严格按 `SocketAddr` 解析；
/// 2. 未配置且 `AURORA_AUTO_P2P` 未设为 `0`/`false`/`off` 时，从 `relay_url` 提取
///    host 与端口（支持 `ws://` / `wss://` / `http://` / `https://` / 裸 `ip:port`）；
///    仅当 host 是有效 IP 字面量且端口有效时返回同主机同端口（对应 `aurora-relay`
///    默认内嵌的 UDP 端口），域名或无法解析的 URL 返回 `Ok(None)` 并走中继回退。
pub fn derive_p2p_endpoint(relay_url: &str, configured: Option<&str>) -> Result<Option<SocketAddr>> { // 定义公开函数 derive_p2p_endpoint
    if let Some(server) = configured.map(str::trim).filter(|s| !s.is_empty()) { // 模式匹配条件分支
        return server // 返回结果
            .parse::<SocketAddr>() // 调用方法 parse
            .map(Some) // 映射转换值
            .map_err(|_| anyhow!("P2P 服务地址必须是 IP:PORT")); // 错误处理与转换
    } // 结束代码块
    if auto_p2p_disabled() { // 条件判断
        return Ok(None); // 返回结果
    } // 结束代码块
    Ok(parse_ip_socket_from_relay_url(relay_url)) // 返回成功结果
} // 结束代码块

fn auto_p2p_disabled() -> bool { // 定义函数 auto_p2p_disabled
    matches!( // 执行语句
        std::env::var("AURORA_AUTO_P2P") // 字段/参数 std
            .ok() // 调用方法 ok
            .as_deref() // 调用方法 as_deref
            .map(|v| v.trim().to_ascii_lowercase()) // 映射转换值
            .as_deref(), // 调用方法 as_deref
        Some("0") | Some("false") | Some("off") // 构造有值选项
    ) // 结束代码块
} // 结束代码块

fn parse_ip_socket_from_relay_url(relay_url: &str) -> Option<SocketAddr> { // 定义函数 parse_ip_socket_from_relay_url
    let trimmed = relay_url.trim(); // 绑定变量 trimmed
    if trimmed.is_empty() { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let (default_port, rest) = if let Some(r) = trimmed.strip_prefix("wss://") { // 解构绑定变量
        (443_u16, r) // 执行语句
    } else if let Some(r) = trimmed.strip_prefix("https://") { // 否则若满足条件
        (443_u16, r) // 执行语句
    } else if let Some(r) = trimmed.strip_prefix("ws://") { // 否则若满足条件
        (80_u16, r) // 执行语句
    } else if let Some(r) = trimmed.strip_prefix("http://") { // 否则若满足条件
        (80_u16, r) // 执行语句
    } else if trimmed.contains("://") { // 否则若满足条件
        return None; // 返回结果
    } else { // 否则分支
        (DEFAULT_PORT, trimmed) // 执行语句
    }; // 结束代码块
    let authority = rest.split(['/', '?', '#']).next()?.trim(); // 绑定变量 authority
    if authority.is_empty() { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    if let Ok(addr) = authority.parse::<SocketAddr>() { // 模式匹配条件分支
        return Some(addr); // 返回结果
    } // 结束代码块
    if let Some(inner) = authority.strip_prefix('[').and_then(|s| s.strip_suffix(']')) { // 模式匹配条件分支
        let ip = inner.parse::<IpAddr>().ok()?; // 绑定变量 ip
        return Some(SocketAddr::new(ip, default_port)); // 返回结果
    } // 结束代码块
    if let Ok(ip) = authority.parse::<IpAddr>() { // 模式匹配条件分支
        return Some(SocketAddr::new(ip, default_port)); // 返回结果
    } // 结束代码块
    None // 空选项值
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn explicit_p2p_server_wins_and_validates() { // 定义函数 explicit_p2p_server_wins_and_validates
        assert_eq!( // 断言校验结果
            derive_p2p_endpoint("ws://10.0.0.1:8765/ws", Some("203.0.113.5:8766")).unwrap(), // 调用 derive_p2p_endpoint
            Some("203.0.113.5:8766".parse().unwrap()) // 构造有值选项
        ); // 执行语句
        assert!(derive_p2p_endpoint("ws://10.0.0.1:8765", Some("bad-addr")).is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn derives_ip_socket_from_relay_url_variants() { // 定义函数 derives_ip_socket_from_relay_url_variants
        assert_eq!( // 断言校验结果
            derive_p2p_endpoint("ws://192.168.1.10:8765/ws", None).unwrap(), // 调用 derive_p2p_endpoint
            Some("192.168.1.10:8765".parse().unwrap()) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            derive_p2p_endpoint("192.168.1.10:9000", None).unwrap(), // 调用 derive_p2p_endpoint
            Some("192.168.1.10:9000".parse().unwrap()) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            derive_p2p_endpoint("192.168.1.10", None).unwrap(), // 调用 derive_p2p_endpoint
            Some("192.168.1.10:8765".parse().unwrap()) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            derive_p2p_endpoint("wss://[::1]:8765/ws", None).unwrap(), // 调用 derive_p2p_endpoint
            Some("[::1]:8765".parse().unwrap()) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            derive_p2p_endpoint("wss://relay.example.com/ws", None).unwrap(), // 调用 derive_p2p_endpoint
            None // 空选项值
        ); // 执行语句
    } // 结束代码块
} // 结束代码块
