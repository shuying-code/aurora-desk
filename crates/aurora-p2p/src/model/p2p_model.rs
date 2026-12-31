//! P2P 数据模型与统计 DTO（对应 Java 工程中的 model.dto）。

//! P2P 领域模型与 DTO（对应 Java 工程中的 `model` 包）。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr}; // 引入模块 std::net::

use anyhow::Result; // 引入模块 anyhow::Result
use crate::proto::{normalize_code, Role}; // 引入模块 crate::proto::
use serde::{Deserialize, Serialize}; // 引入模块 serde::

use crate::config::p2p_config::{MAGIC, PROBE_LEN}; // 引入模块 crate::config::p2p_config::

/// 可选附加的局域网候选地址格式（向后兼容 29 字节旧探测包）：
/// - 旧版：29 字节（无 `local`）
/// - IPv4 扩展：29 + 1(tag=4) + 4(ip) + 2(port_be) = 36 字节
/// - IPv6 扩展：29 + 1(tag=6) + 16(ip) + 2(port_be) = 48 字节
const LOCAL_V4_TAG: u8 = 4; // 定义常量 LOCAL_V4_TAG
const LOCAL_V6_TAG: u8 = 6; // 定义常量 LOCAL_V6_TAG
const PROBE_LEN_V4: usize = PROBE_LEN + 1 + 4 + 2; // 定义常量 PROBE_LEN_V4
const PROBE_LEN_V6: usize = PROBE_LEN + 1 + 16 + 2; // 定义常量 PROBE_LEN_V6

#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub struct Probe { // 定义结构体 Probe
    pub code: String, // 字段/参数 code
    pub role: Role, // 字段/参数 role
    pub nonce: u64, // 字段/参数 nonce
    pub local: Option<SocketAddr>, // 字段/参数 local
} // 结束代码块

impl Probe { // 实现方法或特征
    pub fn new(code: &str, role: Role, nonce: u64) -> Result<Self> { // 定义公开函数 new
        Self::with_local(code, role, nonce, None) // 执行语句
    } // 结束代码块

    pub fn with_local( // 定义公开函数 with_local
        code: &str, // 字段/参数 code
        role: Role, // 字段/参数 role
        nonce: u64, // 字段/参数 nonce
        local: Option<SocketAddr>, // 字段/参数 local
    ) -> Result<Self> { // 执行语句
        Ok(Self { // 返回成功结果
            code: normalize_code(code).map_err(|_| anyhow::anyhow!("invalid session code"))?, // 字段/参数 code
            role, // 传入或列举 role
            nonce, // 传入或列举 nonce
            local, // 传入或列举 local
        }) // 结束代码块
    } // 结束代码块

    pub fn encode(&self) -> Vec<u8> { // 定义公开函数 encode
        let compact: Vec<u8> = self // 绑定变量 compact
            .code // 调用方法 code
            .bytes() // 调用方法 bytes
            .filter(|byte| byte.is_ascii_alphanumeric()) // 按条件过滤
            .collect(); // 收集为集合
        let extra = match self.local { // 绑定变量 extra
            Some(SocketAddr::V4(_)) => 7, // 构造有值选项
            Some(SocketAddr::V6(_)) => 19, // 构造有值选项
            None => 0, // 匹配分支处理
        }; // 结束代码块
        let mut out = Vec::with_capacity(PROBE_LEN + extra); // 声明可变变量 out
        out.extend_from_slice(MAGIC); // 执行语句
        out.extend_from_slice(&compact); // 执行语句
        out.push(role_byte(self.role)); // 执行语句
        out.extend_from_slice(&self.nonce.to_be_bytes()); // 执行语句
        match self.local { // 模式匹配分支
            Some(SocketAddr::V4(addr)) => { // 构造有值选项
                out.push(LOCAL_V4_TAG); // 执行语句
                out.extend_from_slice(&addr.ip().octets()); // 执行语句
                out.extend_from_slice(&addr.port().to_be_bytes()); // 执行语句
            } // 结束代码块
            Some(SocketAddr::V6(addr)) => { // 构造有值选项
                out.push(LOCAL_V6_TAG); // 执行语句
                out.extend_from_slice(&addr.ip().octets()); // 执行语句
                out.extend_from_slice(&addr.port().to_be_bytes()); // 执行语句
            } // 结束代码块
            None => {} // 匹配分支处理
        } // 结束代码块
        out // 执行语句
    } // 结束代码块

    pub fn decode(data: &[u8]) -> Option<Self> { // 定义公开函数 decode
        if !matches!(data.len(), PROBE_LEN | PROBE_LEN_V4 | PROBE_LEN_V6) // 条件判断
            || &data[..MAGIC.len()] != MAGIC // 执行语句
        { // 开始代码块
            return None; // 返回结果
        } // 结束代码块
        let code = std::str::from_utf8(&data[MAGIC.len()..MAGIC.len() + 9]).ok()?; // 绑定变量 code
        let role = role_from_byte(data[MAGIC.len() + 9])?; // 绑定变量 role
        let nonce = u64::from_be_bytes(data[MAGIC.len() + 10..PROBE_LEN].try_into().ok()?); // 绑定变量 nonce
        let local = match data.len() { // 绑定变量 local
            PROBE_LEN => None, // 匹配分支处理
            PROBE_LEN_V4 if data[PROBE_LEN] == LOCAL_V4_TAG => { // 匹配分支处理
                let ip = Ipv4Addr::new( // 绑定变量 ip
                    data[PROBE_LEN + 1], // 执行语句
                    data[PROBE_LEN + 2], // 执行语句
                    data[PROBE_LEN + 3], // 执行语句
                    data[PROBE_LEN + 4], // 执行语句
                ); // 执行语句
                let port = u16::from_be_bytes([data[PROBE_LEN + 5], data[PROBE_LEN + 6]]); // 绑定变量 port
                (port > 0).then_some(SocketAddr::new(IpAddr::V4(ip), port)) // 执行语句
            } // 结束代码块
            PROBE_LEN_V6 if data[PROBE_LEN] == LOCAL_V6_TAG => { // 匹配分支处理
                let octets: [u8; 16] = data[PROBE_LEN + 1..PROBE_LEN + 17].try_into().ok()?; // 绑定变量 octets
                let port = u16::from_be_bytes([data[PROBE_LEN + 17], data[PROBE_LEN + 18]]); // 绑定变量 port
                (port > 0).then_some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port)) // 执行语句
            } // 结束代码块
            _ => return None, // 匹配分支处理
        }; // 结束代码块
        Some(Self { // 构造有值选项
            code: normalize_code(code).ok()?, // 字段/参数 code
            role, // 传入或列举 role
            nonce, // 传入或列举 nonce
            local, // 传入或列举 local
        }) // 结束代码块
    } // 结束代码块
} // 结束代码块

fn role_byte(role: Role) -> u8 { // 定义函数 role_byte
    match role { // 模式匹配分支
        Role::Host => 1, // 匹配分支处理
        Role::Controller => 2, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

fn role_from_byte(value: u8) -> Option<Role> { // 定义函数 role_from_byte
    match value { // 模式匹配分支
        1 => Some(Role::Host), // 匹配分支处理
        2 => Some(Role::Controller), // 匹配分支处理
        _ => None, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone, Serialize, Deserialize)] // 派生常用特征实现
pub struct Reply { // 定义结构体 Reply
    pub observed: String, // 字段/参数 observed
    pub role: String, // 字段/参数 role
    pub peer: Option<String>, // 字段/参数 peer
    #[serde(default, skip_serializing_if = "Option::is_none")] // 序列化/反序列化属性
    pub peer_local: Option<String>, // 字段/参数 peer_local
    pub expires_in_secs: u64, // 字段/参数 expires_in_secs
    #[serde(default)] // 序列化/反序列化属性
    pub nonce: u64, // 字段/参数 nonce
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
pub struct ObservedPeer { // 定义结构体 ObservedPeer
    pub local: SocketAddr, // 字段/参数 local
    pub observed: SocketAddr, // 字段/参数 observed
    pub peer: SocketAddr, // 字段/参数 peer
    /// 对端在探测器中上报的局域网候选地址（用于解决同 NAT 无 Hairpinning 场景）。
    pub peer_local: Option<SocketAddr>, // 字段/参数 peer_local
} // 结束代码块

/// P2P 数据面统计快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)] // 派生常用特征实现
pub struct P2pDataStats { // 定义结构体 P2pDataStats
    pub frames_sent: u64, // 字段/参数 frames_sent
    pub frames_received: u64, // 字段/参数 frames_received
    pub bytes_sent: u64, // 字段/参数 bytes_sent
    pub bytes_received: u64, // 字段/参数 bytes_received
    pub udp_datagrams_sent: u64, // 字段/参数 udp_datagrams_sent
    pub udp_datagrams_received: u64, // 字段/参数 udp_datagrams_received
    pub udp_bytes_sent: u64, // 字段/参数 udp_bytes_sent
    pub udp_bytes_received: u64, // 字段/参数 udp_bytes_received
    pub rtt_ms: u64, // 字段/参数 rtt_ms
} // 结束代码块

/// Rendezvous 服务端统计快照（用于 `/health` 与测试）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)] // 派生常用特征实现
pub struct ServerStats { // 定义结构体 ServerStats
    pub rooms: usize, // 字段/参数 rooms
    pub max_rooms: usize, // 字段/参数 max_rooms
    pub probes: u64, // 字段/参数 probes
    pub rejected: u64, // 字段/参数 rejected
    pub rate_limited: u64, // 字段/参数 rate_limited
    pub expired_rooms: u64, // 字段/参数 expired_rooms
} // 结束代码块
