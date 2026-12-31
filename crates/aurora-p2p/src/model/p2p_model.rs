//! P2P 数据模型与统计 DTO（对应 Java 工程中的 model.dto）。

//! P2P 领域模型与 DTO（对应 Java 工程中的 `model` 包）。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use anyhow::Result;
use crate::proto::{normalize_code, Role};
use serde::{Deserialize, Serialize};

use crate::config::p2p_config::{MAGIC, PROBE_LEN};

/// 可选附加的局域网候选地址格式（向后兼容 29 字节旧探测包）：
/// - 旧版：29 字节（无 `local`）
/// - IPv4 扩展：29 + 1(tag=4) + 4(ip) + 2(port_be) = 36 字节
/// - IPv6 扩展：29 + 1(tag=6) + 16(ip) + 2(port_be) = 48 字节
const LOCAL_V4_TAG: u8 = 4;
const LOCAL_V6_TAG: u8 = 6;
const PROBE_LEN_V4: usize = PROBE_LEN + 1 + 4 + 2;
const PROBE_LEN_V6: usize = PROBE_LEN + 1 + 16 + 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub code: String,
    pub role: Role,
    pub nonce: u64,
    pub local: Option<SocketAddr>,
}

impl Probe {
    pub fn new(code: &str, role: Role, nonce: u64) -> Result<Self> {
        Self::with_local(code, role, nonce, None)
    }

    pub fn with_local(
        code: &str,
        role: Role,
        nonce: u64,
        local: Option<SocketAddr>,
    ) -> Result<Self> {
        Ok(Self {
            code: normalize_code(code).map_err(|_| anyhow::anyhow!("invalid session code"))?,
            role,
            nonce,
            local,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let compact: Vec<u8> = self
            .code
            .bytes()
            .filter(|byte| byte.is_ascii_alphanumeric())
            .collect();
        let extra = match self.local {
            Some(SocketAddr::V4(_)) => 7,
            Some(SocketAddr::V6(_)) => 19,
            None => 0,
        };
        let mut out = Vec::with_capacity(PROBE_LEN + extra);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&compact);
        out.push(role_byte(self.role));
        out.extend_from_slice(&self.nonce.to_be_bytes());
        match self.local {
            Some(SocketAddr::V4(addr)) => {
                out.push(LOCAL_V4_TAG);
                out.extend_from_slice(&addr.ip().octets());
                out.extend_from_slice(&addr.port().to_be_bytes());
            }
            Some(SocketAddr::V6(addr)) => {
                out.push(LOCAL_V6_TAG);
                out.extend_from_slice(&addr.ip().octets());
                out.extend_from_slice(&addr.port().to_be_bytes());
            }
            None => {}
        }
        out
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        if !matches!(data.len(), PROBE_LEN | PROBE_LEN_V4 | PROBE_LEN_V6)
            || &data[..MAGIC.len()] != MAGIC
        {
            return None;
        }
        let code = std::str::from_utf8(&data[MAGIC.len()..MAGIC.len() + 9]).ok()?;
        let role = role_from_byte(data[MAGIC.len() + 9])?;
        let nonce = u64::from_be_bytes(data[MAGIC.len() + 10..PROBE_LEN].try_into().ok()?);
        let local = match data.len() {
            PROBE_LEN => None,
            PROBE_LEN_V4 if data[PROBE_LEN] == LOCAL_V4_TAG => {
                let ip = Ipv4Addr::new(
                    data[PROBE_LEN + 1],
                    data[PROBE_LEN + 2],
                    data[PROBE_LEN + 3],
                    data[PROBE_LEN + 4],
                );
                let port = u16::from_be_bytes([data[PROBE_LEN + 5], data[PROBE_LEN + 6]]);
                (port > 0).then_some(SocketAddr::new(IpAddr::V4(ip), port))
            }
            PROBE_LEN_V6 if data[PROBE_LEN] == LOCAL_V6_TAG => {
                let octets: [u8; 16] = data[PROBE_LEN + 1..PROBE_LEN + 17].try_into().ok()?;
                let port = u16::from_be_bytes([data[PROBE_LEN + 17], data[PROBE_LEN + 18]]);
                (port > 0).then_some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port))
            }
            _ => return None,
        };
        Some(Self {
            code: normalize_code(code).ok()?,
            role,
            nonce,
            local,
        })
    }
}

fn role_byte(role: Role) -> u8 {
    match role {
        Role::Host => 1,
        Role::Controller => 2,
    }
}

fn role_from_byte(value: u8) -> Option<Role> {
    match value {
        1 => Some(Role::Host),
        2 => Some(Role::Controller),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reply {
    pub observed: String,
    pub role: String,
    pub peer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_local: Option<String>,
    pub expires_in_secs: u64,
    #[serde(default)]
    pub nonce: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObservedPeer {
    pub local: SocketAddr,
    pub observed: SocketAddr,
    pub peer: SocketAddr,
    /// 对端在探测器中上报的局域网候选地址（用于解决同 NAT 无 Hairpinning 场景）。
    pub peer_local: Option<SocketAddr>,
}

/// P2P 数据面统计快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct P2pDataStats {
    pub frames_sent: u64,
    pub frames_received: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub udp_datagrams_sent: u64,
    pub udp_datagrams_received: u64,
    pub udp_bytes_sent: u64,
    pub udp_bytes_received: u64,
    pub rtt_ms: u64,
}

/// Rendezvous 服务端统计快照（用于 `/health` 与测试）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServerStats {
    pub rooms: usize,
    pub max_rooms: usize,
    pub probes: u64,
    pub rejected: u64,
    pub rate_limited: u64,
    pub expired_rooms: u64,
}
