//! P2P 配置与常量（对应 Java 工程中的 `config` 包）。

use std::{net::SocketAddr, time::Duration};

use anyhow::{bail, Result};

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
