//! P2P 会合信令服务端与 STUN 反射服务（对应 Java 工程中的 `transport` 传输层）。
//!
//! 面向 NAT 打洞的 UDP 会合服务：从探测包的源地址学习各对端的公网 UDP 端点，
//! 并将其通告给同一房间中的另一角色。该服务绝不接触屏幕内容、密码或 Noise 密钥。

use std::{ // 引入模块 std::
    collections::HashMap, // 字段/参数 collections
    io::ErrorKind, // 字段/参数 io
    net::{IpAddr, SocketAddr}, // 字段/参数 net
    sync::{Arc, Mutex}, // 字段/参数 sync
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use anyhow::{Context, Result}; // 引入模块 anyhow::
use crate::proto::{redact_code, Role}; // 引入模块 crate::proto::
use tokio::net::UdpSocket; // 引入模块 tokio::net::UdpSocket
use tracing::{debug, warn}; // 引入模块 tracing::

use crate::{ // 引入模块 crate::
    config::ServerConfig, // 字段/参数 config
    model::{Probe, Reply, ServerStats}, // 字段/参数 model
}; // 结束代码块
// UDP 载荷最大可达 65,507 字节。保留完整大小的接收缓冲区，避免单个超大
// 数据报在 Windows 上导致 `recv_from` 返回 WSAEMSGSIZE 并终止服务。
const MAX_DATAGRAM: usize = 65_535; // 定义常量 MAX_DATAGRAM
const CLEANUP_INTERVAL: Duration = Duration::from_secs(10); // 定义常量 CLEANUP_INTERVAL
const IP_WINDOW_IDLE: Duration = Duration::from_secs(10 * 60); // 定义常量 IP_WINDOW_IDLE
/// 源地址可能被伪造，因此需限制按 IP 维度记录的限流窗口表上限。
/// 表满时任意淘汰一个条目；被限流的客户端在下一次探测时会自动重新插入。
const MAX_IP_WINDOWS: usize = 16_384; // 定义常量 MAX_IP_WINDOWS
const STUN_HEADER_LEN: usize = 20; // 定义常量 STUN_HEADER_LEN
const STUN_BINDING_REQUEST: u16 = 0x0001; // 定义常量 STUN_BINDING_REQUEST
const STUN_BINDING_SUCCESS: u16 = 0x0101; // 定义常量 STUN_BINDING_SUCCESS
const STUN_MAGIC_COOKIE: u32 = 0x2112_a442; // 定义常量 STUN_MAGIC_COOKIE
const STUN_ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020; // 定义常量 STUN_ATTR_XOR_MAPPED_ADDRESS

#[derive(Debug, Clone, Copy)] // 派生常用特征实现
struct Endpoint { // 定义结构体 Endpoint
    addr: SocketAddr, // 字段/参数 addr
    local: Option<SocketAddr>, // 字段/参数 local
    nonce: u64, // 字段/参数 nonce
} // 结束代码块

#[derive(Debug)] // 派生常用特征实现
struct Room { // 定义结构体 Room
    host: Option<Endpoint>, // 字段/参数 host
    controller: Option<Endpoint>, // 字段/参数 controller
    last_seen: Instant, // 字段/参数 last_seen
} // 结束代码块

impl Default for Room { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            host: None, // 字段/参数 host
            controller: None, // 字段/参数 controller
            last_seen: Instant::now(), // 字段/参数 last_seen
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl Room { // 实现方法或特征
    fn endpoint(&self, role: Role) -> Option<Endpoint> { // 定义函数 endpoint
        match role { // 模式匹配分支
            Role::Host => self.host, // 匹配分支处理
            Role::Controller => self.controller, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    fn set_endpoint(&mut self, role: Role, endpoint: Endpoint) { // 定义函数 set_endpoint
        match role { // 模式匹配分支
            Role::Host => self.host = Some(endpoint), // 匹配分支处理
            Role::Controller => self.controller = Some(endpoint), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    fn clear_role(&mut self, role: Role) { // 定义函数 clear_role
        match role { // 模式匹配分支
            Role::Host => self.host = None, // 匹配分支处理
            Role::Controller => self.controller = None, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    fn peer(&self, role: Role) -> Option<Endpoint> { // 定义函数 peer
        match role { // 模式匹配分支
            Role::Host => self.controller, // 匹配分支处理
            Role::Controller => self.host, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Debug)] // 派生常用特征实现
struct RateWindow { // 定义结构体 RateWindow
    tokens: f64, // 字段/参数 tokens
    last: Instant, // 字段/参数 last
} // 结束代码块

impl RateWindow { // 实现方法或特征
    fn new(now: Instant, burst: f64) -> Self { // 定义函数 new
        Self { // 构造或分支 Self
            tokens: burst, // 字段/参数 tokens
            last: now, // 字段/参数 last
        } // 结束代码块
    } // 结束代码块

    fn allow(&mut self, now: Instant, burst: f64, rate: f64) -> bool { // 定义函数 allow
        let elapsed = now.duration_since(self.last).as_secs_f64(); // 绑定变量 elapsed
        self.last = now; // 赋值 self.last
        self.tokens = (self.tokens + elapsed * rate).min(burst); // 赋值 self.tokens
        if self.tokens >= 1.0 { // 条件判断
            self.tokens -= 1.0; // 执行语句
            true // 布尔常量值
        } else { // 否则分支
            false // 布尔常量值
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Debug)] // 派生常用特征实现
struct ServerState { // 定义结构体 ServerState
    rooms: HashMap<String, Room>, // 字段/参数 rooms
    ip_windows: HashMap<IpAddr, RateWindow>, // 字段/参数 ip_windows
    config: ServerConfig, // 字段/参数 config
    probes: u64, // 字段/参数 probes
    rejected: u64, // 字段/参数 rejected
    rate_limited: u64, // 字段/参数 rate_limited
    expired_rooms: u64, // 字段/参数 expired_rooms
} // 结束代码块

impl ServerState { // 实现方法或特征
    fn new(config: ServerConfig) -> Self { // 定义函数 new
        Self { // 构造或分支 Self
            rooms: HashMap::new(), // 字段/参数 rooms
            ip_windows: HashMap::new(), // 字段/参数 ip_windows
            config, // 传入或列举 config
            probes: 0, // 字段/参数 probes
            rejected: 0, // 字段/参数 rejected
            rate_limited: 0, // 字段/参数 rate_limited
            expired_rooms: 0, // 字段/参数 expired_rooms
        } // 结束代码块
    } // 结束代码块

    fn rate_allow(&mut self, ip: IpAddr, now: Instant) -> bool { // 定义函数 rate_allow
        let config = &self.config; // 绑定变量 config
        if !self.ip_windows.contains_key(&ip) && self.ip_windows.len() >= MAX_IP_WINDOWS { // 条件判断
            if let Some(victim) = self.ip_windows.keys().next().copied() { // 模式匹配条件分支
                self.ip_windows.remove(&victim); // 执行语句
            } // 结束代码块
        } // 结束代码块
        let window = self // 绑定变量 window
            .ip_windows // 调用方法 ip_windows
            .entry(ip) // 调用方法 entry
            .or_insert_with(|| RateWindow::new(now, config.probe_burst)); // 调用方法 or_insert_with
        window.allow(now, config.probe_burst, config.probe_rate_per_second) // 执行语句
    } // 结束代码块

    /// 记录合法探测包并返回待发送的应答（若有）。
    fn accept_probe(&mut self, probe: &Probe, from: SocketAddr, now: Instant) -> Option<Reply> { // 定义函数 accept_probe
        self.probes += 1; // 执行语句
        if self // 条件判断
            .rooms // 调用方法 rooms
            .get(&probe.code) // 调用方法 get
            .is_some_and(|room| now.duration_since(room.last_seen) >= self.config.room_ttl) // 调用方法 is_some_and
        { // 开始代码块
            self.rooms.remove(&probe.code); // 执行语句
            self.expired_rooms = self.expired_rooms.saturating_add(1); // 赋值 self.expired_rooms
        } // 结束代码块
        if !self.rooms.contains_key(&probe.code) { // 条件判断
            if self.rooms.len() >= self.config.max_rooms { // 条件判断
                self.rejected += 1; // 执行语句
                return None; // 返回结果
            } // 结束代码块
            self.rooms.insert(probe.code.clone(), Room::default()); // 执行语句
        } // 结束代码块
        let room = self.rooms.get_mut(&probe.code).expect("room exists"); // 绑定变量 room

        // 重启后的对端沿用同一房间号但会生成新的 nonce。丢弃旧的对端端点，
        // 以便两个全新启动的客户端可以重新配对。
        if let Some(existing) = room.endpoint(probe.role) { // 模式匹配条件分支
            if existing.nonce != probe.nonce { // 条件判断
                room.clear_role(peer_role(probe.role)); // 执行语句
            } // 结束代码块
        } // 结束代码块
        room.set_endpoint( // 执行语句
            probe.role, // 执行语句
            Endpoint { // 构造或分支 Endpoint
                addr: from, // 字段/参数 addr
                local: probe.local, // 字段/参数 local
                nonce: probe.nonce, // 字段/参数 nonce
            }, // 结束代码块
        ); // 执行语句
        room.last_seen = now; // 赋值 room.last_seen

        let peer_endpoint = room // 绑定变量 peer_endpoint
            .peer(probe.role) // 调用方法 peer
            .filter(|endpoint| endpoint.addr.is_ipv4() == from.is_ipv4()); // 按条件过滤
        let peer = peer_endpoint.map(|endpoint| endpoint.addr.to_string()); // 绑定变量 peer
        let peer_local = peer_endpoint // 绑定变量 peer_local
            .and_then(|endpoint| endpoint.local) // 映射转换值
            .filter(|addr| addr.is_ipv4() == from.is_ipv4()) // 按条件过滤
            .map(|addr| addr.to_string()); // 映射转换值
        Some(Reply { // 构造有值选项
            observed: from.to_string(), // 字段/参数 observed
            role: probe.role.as_str().to_string(), // 字段/参数 role
            peer, // 传入或列举 peer
            peer_local, // 传入或列举 peer_local
            expires_in_secs: self.config.room_ttl.as_secs().max(1), // 字段/参数 expires_in_secs
            nonce: probe.nonce, // 字段/参数 nonce
        }) // 结束代码块
    } // 结束代码块

    fn prune(&mut self, now: Instant) { // 定义函数 prune
        let ttl = self.config.room_ttl; // 绑定变量 ttl
        let expired: Vec<String> = self // 绑定变量 expired
            .rooms // 调用方法 rooms
            .iter() // 调用方法 iter
            .filter(|(_, room)| now.duration_since(room.last_seen) >= ttl) // 按条件过滤
            .map(|(code, _)| code.clone()) // 映射转换值
            .collect(); // 收集为集合
        for code in &expired { // 遍历循环
            debug!(code = %redact_code(code), "expiring p2p room"); // 记录运行日志
            self.rooms.remove(code); // 执行语句
        } // 结束代码块
        self.expired_rooms = self.expired_rooms.saturating_add(expired.len() as u64); // 赋值 self.expired_rooms
        self.ip_windows // 执行语句
            .retain(|_, window| now.duration_since(window.last) < IP_WINDOW_IDLE); // 调用方法 retain
    } // 结束代码块

    fn stats(&self) -> ServerStats { // 定义函数 stats
        ServerStats { // 构造或分支 ServerStats
            rooms: self.rooms.len(), // 字段/参数 rooms
            max_rooms: self.config.max_rooms, // 字段/参数 max_rooms
            probes: self.probes, // 字段/参数 probes
            rejected: self.rejected, // 字段/参数 rejected
            rate_limited: self.rate_limited, // 字段/参数 rate_limited
            expired_rooms: self.expired_rooms, // 字段/参数 expired_rooms
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn peer_role(role: Role) -> Role { // 定义函数 peer_role
    match role { // 模式匹配分支
        Role::Host => Role::Controller, // 匹配分支处理
        Role::Controller => Role::Host, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

/// 以 XOR-MAPPED-ADDRESS 响应未认证的 RFC 5389 Binding Request。
/// 使普通 STUN 客户端能够复用 Aurora 探测协议的同一端口来发现公网 UDP 映射。
fn stun_binding_response(data: &[u8], from: SocketAddr) -> Option<Vec<u8>> { // 定义函数 stun_binding_response
    if data.len() < STUN_HEADER_LEN || data[0] & 0xc0 != 0 { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let message_type = u16::from_be_bytes([data[0], data[1]]); // 绑定变量 message_type
    if message_type != STUN_BINDING_REQUEST { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let message_len = u16::from_be_bytes([data[2], data[3]]) as usize; // 绑定变量 message_len
    if message_len % 4 != 0 || data.len() < STUN_HEADER_LEN + message_len { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let cookie = u32::from_be_bytes([data[4], data[5], data[6], data[7]]); // 绑定变量 cookie
    if cookie != STUN_MAGIC_COOKIE { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let transaction_id = &data[8..20]; // 绑定变量 transaction_id

    let mut response = Vec::with_capacity(STUN_HEADER_LEN + 12); // 声明可变变量 response
    response.extend_from_slice(&STUN_BINDING_SUCCESS.to_be_bytes()); // 执行语句
    response.extend_from_slice(&0_u16.to_be_bytes()); // 执行语句
    response.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes()); // 执行语句
    response.extend_from_slice(transaction_id); // 执行语句
    response.extend_from_slice(&STUN_ATTR_XOR_MAPPED_ADDRESS.to_be_bytes()); // 执行语句
    response.extend_from_slice(&8_u16.to_be_bytes()); // 执行语句
    response.push(0); // 执行语句
    match from.ip() { // 模式匹配分支
        IpAddr::V4(ip) => { // 匹配分支处理
            response.push(0x01); // 执行语句
            let port = from.port() ^ ((STUN_MAGIC_COOKIE >> 16) as u16); // 绑定变量 port
            response.extend_from_slice(&port.to_be_bytes()); // 执行语句
            let cookie_bytes = STUN_MAGIC_COOKIE.to_be_bytes(); // 绑定变量 cookie_bytes
            for (octet, mask) in ip.octets().iter().zip(cookie_bytes.iter()) { // 遍历循环
                response.push(octet ^ mask); // 执行语句
            } // 结束代码块
        } // 结束代码块
        IpAddr::V6(ip) => { // 匹配分支处理
            response.push(0x02); // 执行语句
            let port = from.port() ^ ((STUN_MAGIC_COOKIE >> 16) as u16); // 绑定变量 port
            response.extend_from_slice(&port.to_be_bytes()); // 执行语句
            let mut mask = [0_u8; 16]; // 声明可变变量 mask
            mask[..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes()); // 执行语句
            mask[4..].copy_from_slice(transaction_id); // 执行语句
            for (octet, mask) in ip.octets().iter().zip(mask.iter()) { // 遍历循环
                response.push(octet ^ mask); // 执行语句
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    let attribute_len = (response.len() - STUN_HEADER_LEN) as u16; // 绑定变量 attribute_len
    response[2..4].copy_from_slice(&attribute_len.to_be_bytes()); // 执行语句
    Some(response) // 构造有值选项
} // 结束代码块

/// UDP 会合服务。
///
/// 克隆该句柄成本极低，且共享已绑定的套接字和房间表，因此 HTTP 健康检查端点
/// 可以在 [`run`](Self::run) 持有接收循环的同时读取 [`ServerStats`]。
#[derive(Clone)] // 派生常用特征实现
pub struct RendezvousServer { // 定义结构体 RendezvousServer
    socket: Arc<UdpSocket>, // 字段/参数 socket
    state: Arc<Mutex<ServerState>>, // 字段/参数 state
} // 结束代码块

impl RendezvousServer { // 实现方法或特征
    pub async fn bind(bind: SocketAddr, config: ServerConfig) -> Result<Self> { // 定义公开异步函数 bind
        config.validate()?; // 错误向上传播
        let socket = UdpSocket::bind(bind) // 绑定变量 socket
            .await // 等待异步操作完成
            .with_context(|| format!("bind p2p rendezvous on {bind}"))?; // 错误处理与转换
        Ok(Self { // 返回成功结果
            socket: Arc::new(socket), // 字段/参数 socket
            state: Arc::new(Mutex::new(ServerState::new(config))), // 字段/参数 state
        }) // 结束代码块
    } // 结束代码块

    pub fn local_addr(&self) -> Result<SocketAddr> { // 定义公开函数 local_addr
        self.socket // 执行语句
            .local_addr() // 调用方法 local_addr
            .context("p2p rendezvous local address") // 错误处理与转换
    } // 结束代码块

    pub fn stats(&self) -> ServerStats { // 定义公开函数 stats
        let Ok(state) = self.state.lock() else { // 绑定变量 Ok
            return ServerStats::default(); // 返回结果
        }; // 结束代码块
        state.stats() // 执行语句
    } // 结束代码块

    /// 持续运行（直到任务被中止或套接字出错）。
    pub async fn run(self) -> Result<()> { // 定义公开异步函数 run
        let mut buffer = vec![0_u8; MAX_DATAGRAM]; // 声明可变变量 buffer
        let mut cleanup = tokio::time::interval(CLEANUP_INTERVAL); // 声明可变变量 cleanup
        cleanup.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip); // 执行语句
        loop { // 持续循环
            tokio::select! { // 字段/参数 tokio
                _ = cleanup.tick() => self.prune(), // 匹配分支处理
                received = self.socket.recv_from(&mut buffer) => { // 匹配分支处理
                    match received { // 模式匹配分支
                        Ok((len, from)) => self.handle_datagram(&buffer[..len], from).await, // 返回成功结果
                        // Windows 会将此前回复触发的 ICMP 端口不可达在下次 recv_from
                        // 时报告为连接重置。
                        Err(error) // 返回错误结果
                            if matches!( // 条件判断
                                error.kind(), // 执行语句
                                ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused // 执行语句
                            ) => {} // 匹配分支处理
                        Err(error) => return Err(error).context("receive p2p probe"), // 返回错误结果
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    async fn handle_datagram(&self, data: &[u8], from: SocketAddr) { // 定义异步函数 handle_datagram
        let now = Instant::now(); // 绑定变量 now
        { // 开始代码块
            let Ok(mut state) = self.state.lock() else { // 绑定变量 Ok
                return; // 返回结果
            }; // 结束代码块
            if !state.rate_allow(from.ip(), now) { // 条件判断
                state.rate_limited = state.rate_limited.saturating_add(1); // 赋值 state.rate_limited
                return; // 返回结果
            } // 结束代码块
        } // 结束代码块
        if let Some(response) = stun_binding_response(data, from) { // 模式匹配条件分支
            if let Ok(mut state) = self.state.lock() { // 模式匹配条件分支
                state.probes = state.probes.saturating_add(1); // 赋值 state.probes
            } // 结束代码块
            let _ = self.socket.send_to(&response, from).await; // 绑定变量 _
            return; // 返回结果
        } // 结束代码块
        let Some(probe) = Probe::decode(data) else { // 绑定变量 Some
            self.reject(|stats| stats.rejected += 1); // 调用 reject
            return; // 返回结果
        }; // 结束代码块
        let reply = { // 绑定变量 reply
            let Ok(mut state) = self.state.lock() else { // 绑定变量 Ok
                return; // 返回结果
            }; // 结束代码块
            state.accept_probe(&probe, from, now) // 执行语句
        }; // 结束代码块
        let Some(reply) = reply else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        let Ok(payload) = serde_json::to_vec(&reply) else { // 绑定变量 Ok
            warn!("could not encode p2p rendezvous reply"); // 记录运行日志
            return; // 返回结果
        }; // 结束代码块
        if let Err(error) = self.socket.send_to(&payload, from).await { // 模式匹配条件分支
            debug!(%error, "could not send p2p rendezvous reply"); // 记录运行日志
        } // 结束代码块
    } // 结束代码块

    fn reject(&self, update: impl FnOnce(&mut ServerState)) { // 定义函数 reject
        if let Ok(mut state) = self.state.lock() { // 模式匹配条件分支
            update(&mut state); // 调用 update
        } // 结束代码块
    } // 结束代码块

    fn prune(&self) { // 定义函数 prune
        if let Ok(mut state) = self.state.lock() { // 模式匹配条件分支
            state.prune(Instant::now()); // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use crate::p2p::transport::RendezvousClient; // 引入模块 crate::p2p::transport::RendezvousClient

    fn test_config() -> ServerConfig { // 定义函数 test_config
        ServerConfig { // 构造或分支 ServerConfig
            max_rooms: 8, // 字段/参数 max_rooms
            room_ttl: Duration::from_secs(30), // 字段/参数 room_ttl
            ..ServerConfig::default() // 链式调用
        } // 结束代码块
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn two_clients_get_peered_and_can_punch() { // 定义异步函数 two_clients_get_peered_and_can_punch
        let server = RendezvousServer::bind("127.0.0.1:0".parse().unwrap(), test_config()) // 绑定变量 server
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let server_addr = server.local_addr().unwrap(); // 绑定变量 server_addr
        let stats_handle = server.clone(); // 绑定变量 stats_handle
        let task = tokio::spawn(server.run()); // 绑定变量 task

        let host = RendezvousClient::bind(server_addr).await.unwrap(); // 绑定变量 host
        let controller = RendezvousClient::bind(server_addr).await.unwrap(); // 绑定变量 controller
        let timeout = Duration::from_secs(3); // 绑定变量 timeout
        let (host_peer, controller_peer) = tokio::join!( // 解构绑定变量
            host.rendezvous("123-456-789", Role::Host, timeout), // 执行语句
            controller.rendezvous("123-456-789", Role::Controller, timeout), // 执行语句
        ); // 执行语句
        let host_peer = host_peer.unwrap(); // 绑定变量 host_peer
        let controller_peer = controller_peer.unwrap(); // 绑定变量 controller_peer
        assert_eq!(host_peer.local, host.local_addr().unwrap()); // 断言校验结果
        assert_eq!(controller_peer.local, controller.local_addr().unwrap()); // 断言校验结果
        assert_eq!(host_peer.peer, controller_peer.local); // 断言校验结果
        assert_eq!(controller_peer.peer, host_peer.local); // 断言校验结果

        let (send_host, send_controller) = tokio::join!( // 解构绑定变量
            host.punch(host_peer.peer), // 执行语句
            controller.punch(controller_peer.peer), // 执行语句
        ); // 执行语句
        send_host.unwrap(); // 执行语句
        send_controller.unwrap(); // 执行语句
        let (recv_host, recv_controller) = // 解构绑定变量
            tokio::join!(host.wait_punch(timeout), controller.wait_punch(timeout),); // 字段/参数 tokio
        assert_eq!(recv_host.unwrap(), controller_peer.local); // 断言校验结果
        assert_eq!(recv_controller.unwrap(), host_peer.local); // 断言校验结果

        let stats = stats_handle.stats(); // 绑定变量 stats
        assert_eq!(stats.rooms, 1); // 断言校验结果
        assert!(stats.probes >= 2); // 断言校验结果
        task.abort(); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn room_state_pairs_roles_and_rotates_on_new_nonce() { // 定义函数 room_state_pairs_roles_and_rotates_on_new_nonce
        let now = Instant::now(); // 绑定变量 now
        let mut state = ServerState::new(test_config()); // 声明可变变量 state
        let host_addr: SocketAddr = "203.0.113.10:4000".parse().unwrap(); // 绑定变量 host_addr
        let controller_addr: SocketAddr = "203.0.113.20:5000".parse().unwrap(); // 绑定变量 controller_addr

        let host = Probe::new("123-456-789", Role::Host, 1).unwrap(); // 绑定变量 host
        let reply = state.accept_probe(&host, host_addr, now).unwrap(); // 绑定变量 reply
        assert_eq!(reply.peer, None); // 断言校验结果
        assert_eq!(reply.nonce, 1); // 断言校验结果

        let controller = Probe::new("123-456-789", Role::Controller, 2).unwrap(); // 绑定变量 controller
        let reply = state // 绑定变量 reply
            .accept_probe(&controller, controller_addr, now) // 调用方法 accept_probe
            .unwrap(); // 提取结果值
        assert_eq!(reply.peer.as_deref(), Some(host_addr.to_string().as_str())); // 断言校验结果
        assert_eq!(state.rooms.len(), 1); // 断言校验结果

        let new_host = Probe::new("123-456-789", Role::Host, 3).unwrap(); // 绑定变量 new_host
        let reply = state.accept_probe(&new_host, host_addr, now).unwrap(); // 绑定变量 reply
        assert_eq!( // 断言校验结果
            reply.peer, None, // 执行语句
            "a new host generation clears the old controller" // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn expired_rooms_are_pruned_and_stats_count_them() { // 定义函数 expired_rooms_are_pruned_and_stats_count_them
        let now = Instant::now(); // 绑定变量 now
        let config = test_config(); // 绑定变量 config
        let ttl = config.room_ttl; // 绑定变量 ttl
        let mut state = ServerState::new(config); // 声明可变变量 state
        let probe = Probe::new("123-456-789", Role::Host, 1).unwrap(); // 绑定变量 probe
        state.accept_probe(&probe, "203.0.113.10:4000".parse().unwrap(), now); // 执行语句
        state.prune(now + ttl + Duration::from_secs(1)); // 执行语句
        assert!(state.rooms.is_empty()); // 断言校验结果
        assert_eq!(state.stats().expired_rooms, 1); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn room_limit_is_enforced() { // 定义函数 room_limit_is_enforced
        let now = Instant::now(); // 绑定变量 now
        let mut config = test_config(); // 声明可变变量 config
        config.max_rooms = 1; // 赋值 config.max_rooms
        let mut state = ServerState::new(config); // 声明可变变量 state
        state.accept_probe( // 执行语句
            &Probe::new("123-456-789", Role::Host, 1).unwrap(), // 执行语句
            "203.0.113.10:4000".parse().unwrap(), // 执行语句
            now, // 传入或列举 now
        ); // 执行语句
        let reply = state.accept_probe( // 绑定变量 reply
            &Probe::new("123-456-782", Role::Host, 1).unwrap(), // 执行语句
            "203.0.113.10:4001".parse().unwrap(), // 执行语句
            now, // 传入或列举 now
        ); // 执行语句
        assert!(reply.is_none()); // 断言校验结果
        assert_eq!(state.stats().rejected, 1); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn per_ip_rate_limit_drops_burst_overflow() { // 定义函数 per_ip_rate_limit_drops_burst_overflow
        let now = Instant::now(); // 绑定变量 now
        let mut config = test_config(); // 声明可变变量 config
        config.probe_burst = 2.0; // 赋值 config.probe_burst
        config.probe_rate_per_second = 1.0; // 赋值 config.probe_rate_per...
        let mut state = ServerState::new(config); // 声明可变变量 state
        let ip: IpAddr = "203.0.113.10".parse().unwrap(); // 绑定变量 ip
        assert!(state.rate_allow(ip, now)); // 断言校验结果
        assert!(state.rate_allow(ip, now)); // 断言校验结果
        assert!(!state.rate_allow(ip, now)); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn malformed_datagrams_are_rejected_without_killing_service() { // 定义异步函数 malformed_datagrams_are_rejected_without_killing_service
        let server = RendezvousServer::bind("127.0.0.1:0".parse().unwrap(), test_config()) // 绑定变量 server
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let server_addr = server.local_addr().unwrap(); // 绑定变量 server_addr
        let stats_handle = server.clone(); // 绑定变量 stats_handle
        let task = tokio::spawn(server.run()); // 绑定变量 task

        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 socket
        socket.send_to(b"not-a-probe", server_addr).await.unwrap(); // 执行语句

        let probe = Probe::new("123-456-789", Role::Host, 9).unwrap().encode(); // 绑定变量 probe
        socket.send_to(&probe, server_addr).await.unwrap(); // 执行语句
        let mut buffer = [0_u8; 512]; // 声明可变变量 buffer
        let (len, from) = // 解构绑定变量
            tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut buffer)) // 字段/参数 tokio
                .await // 等待异步操作完成
                .unwrap() // 提取结果值
                .unwrap(); // 提取结果值
        assert_eq!(from, server_addr); // 断言校验结果
        let reply: Reply = serde_json::from_slice(&buffer[..len]).unwrap(); // 绑定变量 reply
        assert_eq!(reply.nonce, 9); // 断言校验结果
        assert_eq!(reply.peer, None); // 断言校验结果
        assert!(stats_handle.stats().rejected >= 1); // 断言校验结果
        task.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn oversized_datagram_does_not_kill_the_service() { // 定义异步函数 oversized_datagram_does_not_kill_the_service
        let server = RendezvousServer::bind("127.0.0.1:0".parse().unwrap(), test_config()) // 绑定变量 server
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let server_addr = server.local_addr().unwrap(); // 绑定变量 server_addr
        let stats_handle = server.clone(); // 绑定变量 stats_handle
        let task = tokio::spawn(server.run()); // 绑定变量 task

        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 socket
        socket // 执行语句
            .send_to(&vec![0x58_u8; 3000], server_addr) // 调用方法 send_to
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let probe = Probe::new("123-456-789", Role::Host, 11).unwrap().encode(); // 绑定变量 probe
        socket.send_to(&probe, server_addr).await.unwrap(); // 执行语句
        let mut buffer = [0_u8; 512]; // 声明可变变量 buffer
        let (len, from) = // 解构绑定变量
            tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut buffer)) // 字段/参数 tokio
                .await // 等待异步操作完成
                .unwrap() // 提取结果值
                .unwrap(); // 提取结果值
        assert_eq!(from, server_addr); // 断言校验结果
        let reply: Reply = serde_json::from_slice(&buffer[..len]).unwrap(); // 绑定变量 reply
        assert_eq!(reply.nonce, 11); // 断言校验结果
        assert!(stats_handle.stats().rejected >= 1); // 断言校验结果
        task.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn malformed_datagrams_consume_rate_limit_tokens() { // 定义异步函数 malformed_datagrams_consume_rate_limit_tokens
        let mut config = test_config(); // 声明可变变量 config
        config.probe_burst = 1.0; // 赋值 config.probe_burst
        config.probe_rate_per_second = 0.0001; // 赋值 config.probe_rate_per...
        let server = RendezvousServer::bind("127.0.0.1:0".parse().unwrap(), config) // 绑定变量 server
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let server_addr = server.local_addr().unwrap(); // 绑定变量 server_addr
        let stats_handle = server.clone(); // 绑定变量 stats_handle
        let task = tokio::spawn(server.run()); // 绑定变量 task

        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 socket
        socket.send_to(b"not-a-probe", server_addr).await.unwrap(); // 执行语句
        tokio::time::sleep(Duration::from_millis(50)).await; // 字段/参数 tokio

        let probe = Probe::new("123-456-789", Role::Host, 13).unwrap().encode(); // 绑定变量 probe
        socket.send_to(&probe, server_addr).await.unwrap(); // 执行语句
        let mut buffer = [0_u8; 512]; // 声明可变变量 buffer
        let reply = // 绑定变量 reply
            tokio::time::timeout(Duration::from_millis(300), socket.recv_from(&mut buffer)).await; // 字段/参数 tokio
        assert!( // 断言校验结果
            reply.is_err(), // 执行语句
            "a malformed datagram must consume the IP rate-limit token" // 执行语句
        ); // 执行语句
        let stats = stats_handle.stats(); // 绑定变量 stats
        assert!(stats.rejected >= 1); // 断言校验结果
        assert!(stats.rate_limited >= 1); // 断言校验结果
        task.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn stun_binding_request_returns_xor_mapped_address() { // 定义异步函数 stun_binding_request_returns_xor_mapped_address
        let server = RendezvousServer::bind("127.0.0.1:0".parse().unwrap(), test_config()) // 绑定变量 server
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let server_addr = server.local_addr().unwrap(); // 绑定变量 server_addr
        let task = tokio::spawn(server.run()); // 绑定变量 task

        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 socket
        let local = socket.local_addr().unwrap(); // 绑定变量 local
        let transaction = [0x5a_u8; 12]; // 绑定变量 transaction
        let mut request = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42]; // 声明可变变量 request
        request.extend_from_slice(&transaction); // 执行语句
        socket.send_to(&request, server_addr).await.unwrap(); // 执行语句

        let mut buffer = [0_u8; 128]; // 声明可变变量 buffer
        let (len, from) = // 解构绑定变量
            tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut buffer)) // 字段/参数 tokio
                .await // 等待异步操作完成
                .unwrap() // 提取结果值
                .unwrap(); // 提取结果值
        assert_eq!(from, server_addr); // 断言校验结果
        let response = &buffer[..len]; // 绑定变量 response
        assert_eq!(&response[0..2], &[0x01, 0x01]); // 断言校验结果
        assert_eq!(u16::from_be_bytes([response[2], response[3]]), 12); // 断言校验结果
        assert_eq!(&response[8..20], &transaction); // 断言校验结果
        assert_eq!( // 断言校验结果
            u16::from_be_bytes([response[20], response[21]]), // 字段/参数 u16
            STUN_ATTR_XOR_MAPPED_ADDRESS // 执行语句
        ); // 执行语句
        assert_eq!(u16::from_be_bytes([response[22], response[23]]), 8); // 断言校验结果
        assert_eq!(response[24], 0); // 断言校验结果
        assert_eq!(response[25], 0x01); // 断言校验结果
        let xor_port = u16::from_be_bytes([response[26], response[27]]); // 绑定变量 xor_port
        assert_eq!(xor_port ^ 0x2112, local.port()); // 断言校验结果
        let cookie = STUN_MAGIC_COOKIE.to_be_bytes(); // 绑定变量 cookie
        let ip = std::net::Ipv4Addr::new( // 绑定变量 ip
            response[28] ^ cookie[0], // 执行语句
            response[29] ^ cookie[1], // 执行语句
            response[30] ^ cookie[2], // 执行语句
            response[31] ^ cookie[3], // 执行语句
        ); // 执行语句
        assert_eq!(ip, std::net::Ipv4Addr::LOCALHOST); // 断言校验结果
        task.abort(); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn stun_ipv6_response_has_the_correct_attribute_length() { // 定义函数 stun_ipv6_response_has_the_correct_attribute_length
        let transaction = [0x33_u8; 12]; // 绑定变量 transaction
        let mut request = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42]; // 声明可变变量 request
        request.extend_from_slice(&transaction); // 执行语句
        let from: SocketAddr = "[::1]:62000".parse().unwrap(); // 绑定变量 from
        let response = stun_binding_response(&request, from).unwrap(); // 绑定变量 response
        assert_eq!(u16::from_be_bytes([response[2], response[3]]), 24); // 断言校验结果
        assert_eq!(response[25], 0x02); // 断言校验结果
        assert_eq!(response.len(), 44); // 断言校验结果
    } // 结束代码块
} // 结束代码块
