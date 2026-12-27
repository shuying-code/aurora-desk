//! P2P 配置与常量定义（对应 Java 工程中的 config 配置包）。

//! P2P 配置与常量（对应 Java 工程中的 `config` 包）。

use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use anyhow::{anyhow, bail, Result};
use crate::proto::DEFAULT_PORT;

/// 独立 P2P rendezvous 服务的历史默认端口；内嵌在 `aurora-relay` 时默认复用 relay 端口（8765）。
pub const DEFAULT_P2P_PORT: u16 = 8766;
pub const DEFAULT_MAX_ROOMS: usize = 1024;
pub const PROBE_TTL_SECS: u64 = 120;
pub const PROBE_INTERVAL: Duration = Duration::from_millis(250);

pub const MAGIC: &[u8; 11] = b"AURORA-P2P1";
pub const PUNCH_MAGIC: &[u8; 13] = b"AURORA-PUNCH1";
pub(crate) const PROBE_LEN: usize = MAGIC.len() + 9 + 1 + 8;

pub const DEFAULT_P2P_DATA_TIMEOUT: Duration = Duration::from_secs(12);
pub const P2P_IDLE_TIMEOUT: Duration = Duration::from_secs(6);
pub const P2P_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(1);
pub const P2P_ACK_TIMEOUT: Duration = Duration::from_secs(4);

/// 并发双向打洞引擎配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PunchConfig {
    /// 周期性发送打洞包的间隔（原实现只发 3 个包 120ms 即放弃）。
    pub punch_interval: Duration,
    /// 单次打洞最大等待时间。
    pub punch_timeout: Duration,
    /// 收到对端有效打洞包后立即回发的确认 burst 数量。
    pub ack_burst: usize,
}

impl Default for PunchConfig {
    fn default() -> Self {
        Self {
            punch_interval: Duration::from_millis(80),
            punch_timeout: Duration::from_secs(4),
            ack_burst: 3,
        }
    }
}

/// Rendezvous 服务端运行时配置。
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub max_rooms: usize,
    pub room_ttl: Duration,
    pub probe_burst: f64,
    pub probe_rate_per_second: f64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            max_rooms: DEFAULT_MAX_ROOMS,
            room_ttl: Duration::from_secs(PROBE_TTL_SECS),
            probe_burst: 40.0,
            probe_rate_per_second: 20.0,
        }
    }
}

impl ServerConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.max_rooms == 0 {
            bail!("p2p max_rooms must be greater than zero");
        }
        if self.room_ttl.is_zero() {
            bail!("p2p room_ttl must be greater than zero");
        }
        if self.probe_burst < 1.0 || self.probe_rate_per_second <= 0.0 {
            bail!("p2p probe rate limits must be positive");
        }
        Ok(())
    }
}

pub fn default_server(port: u16) -> SocketAddr {
    SocketAddr::from((
        [127, 0, 0, 1],
        if port == 0 { DEFAULT_P2P_PORT } else { port },
    ))
}

/// 推导 P2P rendezvous UDP 地址。
///
/// 规则：
/// 1. 显式配置了非空 `configured` 时严格按 `SocketAddr` 解析；
/// 2. 未配置且 `AURORA_AUTO_P2P` 未设为 `0`/`false`/`off` 时，从 `relay_url` 提取
///    host 与端口（支持 `ws://` / `wss://` / `http://` / `https://` / 裸 `ip:port`）；
///    仅当 host 是有效 IP 字面量且端口有效时返回同主机同端口（对应 `aurora-relay`
///    默认内嵌的 UDP 端口），域名或无法解析的 URL 返回 `Ok(None)` 并走中继回退。
pub fn derive_p2p_endpoint(relay_url: &str, configured: Option<&str>) -> Result<Option<SocketAddr>> {
    if let Some(server) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        return server
            .parse::<SocketAddr>()
            .map(Some)
            .map_err(|_| anyhow!("P2P 服务地址必须是 IP:PORT"));
    }
    if auto_p2p_disabled() {
        return Ok(None);
    }
    Ok(parse_ip_socket_from_relay_url(relay_url))
}

fn auto_p2p_disabled() -> bool {
    matches!(
        std::env::var("AURORA_AUTO_P2P")
            .ok()
            .as_deref()
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref(),
        Some("0") | Some("false") | Some("off")
    )
}

fn parse_ip_socket_from_relay_url(relay_url: &str) -> Option<SocketAddr> {
    let trimmed = relay_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (default_port, rest) = if let Some(r) = trimmed.strip_prefix("wss://") {
        (443_u16, r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        (443_u16, r)
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        (80_u16, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (80_u16, r)
    } else if trimmed.contains("://") {
        return None;
    } else {
        (DEFAULT_PORT, trimmed)
    };
    let authority = rest.split(['/', '?', '#']).next()?.trim();
    if authority.is_empty() {
        return None;
    }
    if let Ok(addr) = authority.parse::<SocketAddr>() {
        return Some(addr);
    }
    if let Some(inner) = authority.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let ip = inner.parse::<IpAddr>().ok()?;
        return Some(SocketAddr::new(ip, default_port));
    }
    if let Ok(ip) = authority.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, default_port));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_p2p_server_wins_and_validates() {
        assert_eq!(
            derive_p2p_endpoint("ws://10.0.0.1:8765/ws", Some("203.0.113.5:8766")).unwrap(),
            Some("203.0.113.5:8766".parse().unwrap())
        );
        assert!(derive_p2p_endpoint("ws://10.0.0.1:8765", Some("bad-addr")).is_err());
    }

    #[test]
    fn derives_ip_socket_from_relay_url_variants() {
        assert_eq!(
            derive_p2p_endpoint("ws://192.168.1.10:8765/ws", None).unwrap(),
            Some("192.168.1.10:8765".parse().unwrap())
        );
        assert_eq!(
            derive_p2p_endpoint("192.168.1.10:9000", None).unwrap(),
            Some("192.168.1.10:9000".parse().unwrap())
        );
        assert_eq!(
            derive_p2p_endpoint("192.168.1.10", None).unwrap(),
            Some("192.168.1.10:8765".parse().unwrap())
        );
        assert_eq!(
            derive_p2p_endpoint("wss://[::1]:8765/ws", None).unwrap(),
            Some("[::1]:8765".parse().unwrap())
        );
        assert_eq!(
            derive_p2p_endpoint("wss://relay.example.com/ws", None).unwrap(),
            None
        );
    }
}
