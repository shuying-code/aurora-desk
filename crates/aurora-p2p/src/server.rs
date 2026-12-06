//! UDP rendezvous service for NAT hole punching.
//!
//! The service learns each peer's public UDP endpoint from the source address
//! of its probe and tells the other role in the same room about it. It never
//! sees screen contents, passwords, or Noise keys.

use std::{
    collections::HashMap,
    io::ErrorKind,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{bail, Context, Result};
use aurora_proto::{redact_code, Role};
use tokio::net::UdpSocket;
use tracing::{debug, warn};

use crate::{Probe, Reply, PROBE_TTL_SECS};

pub const DEFAULT_P2P_PORT: u16 = 8766;
pub const DEFAULT_MAX_ROOMS: usize = 1024;
// UDP payload can be up to 65,507 bytes. Keep a full-size receive buffer so a
// single oversized datagram cannot make `recv_from` fail with WSAEMSGSIZE on
// Windows and terminate the service.
const MAX_DATAGRAM: usize = 65_535;
const CLEANUP_INTERVAL: Duration = Duration::from_secs(10);
const IP_WINDOW_IDLE: Duration = Duration::from_secs(10 * 60);
/// Source addresses can be spoofed, so keep the per-IP bucket map bounded.
/// When it is full, drop an arbitrary entry; rate-limited clients will simply
/// reinsert themselves on their next probe.
const MAX_IP_WINDOWS: usize = 16_384;
const STUN_HEADER_LEN: usize = 20;
const STUN_BINDING_REQUEST: u16 = 0x0001;
const STUN_BINDING_SUCCESS: u16 = 0x0101;
const STUN_MAGIC_COOKIE: u32 = 0x2112_a442;
const STUN_ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;

/// Runtime knobs for the rendezvous service.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub max_rooms: usize,
    pub room_ttl: Duration,
    /// Token bucket burst per source IP. One desktop client probes a few times
    /// per second; the default leaves room for several clients behind one NAT.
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
    fn validate(&self) -> Result<()> {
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

/// Snapshot suitable for `/health` and tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServerStats {
    pub rooms: usize,
    pub max_rooms: usize,
    pub probes: u64,
    pub rejected: u64,
    pub rate_limited: u64,
    pub expired_rooms: u64,
}

#[derive(Debug, Clone, Copy)]
struct Endpoint {
    addr: SocketAddr,
    nonce: u64,
}

#[derive(Debug)]
struct Room {
    host: Option<Endpoint>,
    controller: Option<Endpoint>,
    last_seen: Instant,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            host: None,
            controller: None,
            last_seen: Instant::now(),
        }
    }
}

impl Room {
    fn endpoint(&self, role: Role) -> Option<Endpoint> {
        match role {
            Role::Host => self.host,
            Role::Controller => self.controller,
        }
    }

    fn set_endpoint(&mut self, role: Role, endpoint: Endpoint) {
        match role {
            Role::Host => self.host = Some(endpoint),
            Role::Controller => self.controller = Some(endpoint),
        }
    }

    fn clear_role(&mut self, role: Role) {
        match role {
            Role::Host => self.host = None,
            Role::Controller => self.controller = None,
        }
    }

    fn peer(&self, role: Role) -> Option<Endpoint> {
        match role {
            Role::Host => self.controller,
            Role::Controller => self.host,
        }
    }
}

#[derive(Debug)]
struct RateWindow {
    tokens: f64,
    last: Instant,
}

impl RateWindow {
    fn new(now: Instant, burst: f64) -> Self {
        Self {
            tokens: burst,
            last: now,
        }
    }

    fn allow(&mut self, now: Instant, burst: f64, rate: f64) -> bool {
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * rate).min(burst);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[derive(Debug)]
struct ServerState {
    rooms: HashMap<String, Room>,
    ip_windows: HashMap<IpAddr, RateWindow>,
    config: ServerConfig,
    probes: u64,
    rejected: u64,
    rate_limited: u64,
    expired_rooms: u64,
}

impl ServerState {
    fn new(config: ServerConfig) -> Self {
        Self {
            rooms: HashMap::new(),
            ip_windows: HashMap::new(),
            config,
            probes: 0,
            rejected: 0,
            rate_limited: 0,
            expired_rooms: 0,
        }
    }

    fn rate_allow(&mut self, ip: IpAddr, now: Instant) -> bool {
        let config = &self.config;
        if !self.ip_windows.contains_key(&ip) && self.ip_windows.len() >= MAX_IP_WINDOWS {
            if let Some(victim) = self.ip_windows.keys().next().copied() {
                self.ip_windows.remove(&victim);
            }
        }
        let window = self
            .ip_windows
            .entry(ip)
            .or_insert_with(|| RateWindow::new(now, config.probe_burst));
        window.allow(now, config.probe_burst, config.probe_rate_per_second)
    }

    /// Records a valid probe and returns the reply to send, if any.
    fn accept_probe(&mut self, probe: &Probe, from: SocketAddr, now: Instant) -> Option<Reply> {
        self.probes += 1;
        if self
            .rooms
            .get(&probe.code)
            .is_some_and(|room| now.duration_since(room.last_seen) >= self.config.room_ttl)
        {
            self.rooms.remove(&probe.code);
            self.expired_rooms = self.expired_rooms.saturating_add(1);
        }
        if !self.rooms.contains_key(&probe.code) {
            if self.rooms.len() >= self.config.max_rooms {
                self.rejected += 1;
                return None;
            }
            self.rooms.insert(probe.code.clone(), Room::default());
        }
        let room = self.rooms.get_mut(&probe.code).expect("room exists");

        // A restarted peer keeps the same room code but gets a new nonce. Drop
        // the previous peer endpoint so the two fresh clients can pair again.
        if let Some(existing) = room.endpoint(probe.role) {
            if existing.nonce != probe.nonce {
                room.clear_role(peer_role(probe.role));
            }
        }
        room.set_endpoint(
            probe.role,
            Endpoint {
                addr: from,
                nonce: probe.nonce,
            },
        );
        room.last_seen = now;

        let peer = room
            .peer(probe.role)
            .filter(|endpoint| endpoint.addr.is_ipv4() == from.is_ipv4())
            .map(|endpoint| endpoint.addr.to_string());
        Some(Reply {
            observed: from.to_string(),
            role: probe.role.as_str().to_string(),
            peer,
            expires_in_secs: self.config.room_ttl.as_secs().max(1),
            nonce: probe.nonce,
        })
    }

    fn prune(&mut self, now: Instant) {
        let ttl = self.config.room_ttl;
        let expired: Vec<String> = self
            .rooms
            .iter()
            .filter(|(_, room)| now.duration_since(room.last_seen) >= ttl)
            .map(|(code, _)| code.clone())
            .collect();
        for code in &expired {
            debug!(code = %redact_code(code), "expiring p2p room");
            self.rooms.remove(code);
        }
        self.expired_rooms = self.expired_rooms.saturating_add(expired.len() as u64);
        self.ip_windows
            .retain(|_, window| now.duration_since(window.last) < IP_WINDOW_IDLE);
    }

    fn stats(&self) -> ServerStats {
        ServerStats {
            rooms: self.rooms.len(),
            max_rooms: self.config.max_rooms,
            probes: self.probes,
            rejected: self.rejected,
            rate_limited: self.rate_limited,
            expired_rooms: self.expired_rooms,
        }
    }
}

fn peer_role(role: Role) -> Role {
    match role {
        Role::Host => Role::Controller,
        Role::Controller => Role::Host,
    }
}

/// Answers an unauthenticated RFC 5389 Binding Request with a
/// XOR-MAPPED-ADDRESS. This lets ordinary STUN clients discover their public
/// UDP mapping from the same port used by the Aurora probe protocol.
fn stun_binding_response(data: &[u8], from: SocketAddr) -> Option<Vec<u8>> {
    if data.len() < STUN_HEADER_LEN || data[0] & 0xc0 != 0 {
        return None;
    }
    let message_type = u16::from_be_bytes([data[0], data[1]]);
    if message_type != STUN_BINDING_REQUEST {
        return None;
    }
    let message_len = u16::from_be_bytes([data[2], data[3]]) as usize;
    if message_len % 4 != 0 || data.len() < STUN_HEADER_LEN + message_len {
        return None;
    }
    let cookie = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
    if cookie != STUN_MAGIC_COOKIE {
        return None;
    }
    let transaction_id = &data[8..20];

    let mut response = Vec::with_capacity(STUN_HEADER_LEN + 12);
    response.extend_from_slice(&STUN_BINDING_SUCCESS.to_be_bytes());
    response.extend_from_slice(&0_u16.to_be_bytes());
    response.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    response.extend_from_slice(transaction_id);
    response.extend_from_slice(&STUN_ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
    response.extend_from_slice(&8_u16.to_be_bytes());
    response.push(0);
    match from.ip() {
        IpAddr::V4(ip) => {
            response.push(0x01);
            let port = from.port() ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
            response.extend_from_slice(&port.to_be_bytes());
            let cookie_bytes = STUN_MAGIC_COOKIE.to_be_bytes();
            for (octet, mask) in ip.octets().iter().zip(cookie_bytes.iter()) {
                response.push(octet ^ mask);
            }
        }
        IpAddr::V6(ip) => {
            response.push(0x02);
            let port = from.port() ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
            response.extend_from_slice(&port.to_be_bytes());
            let mut mask = [0_u8; 16];
            mask[..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
            mask[4..].copy_from_slice(transaction_id);
            for (octet, mask) in ip.octets().iter().zip(mask.iter()) {
                response.push(octet ^ mask);
            }
        }
    }
    let attribute_len = (response.len() - STUN_HEADER_LEN) as u16;
    response[2..4].copy_from_slice(&attribute_len.to_be_bytes());
    Some(response)
}

/// A UDP rendezvous service.
///
/// Cloning the handle is cheap and shares the bound socket and room table, so
/// an HTTP health endpoint can read [`ServerStats`] while [`run`](Self::run)
/// owns the receive loop.
#[derive(Clone)]
pub struct RendezvousServer {
    socket: Arc<UdpSocket>,
    state: Arc<Mutex<ServerState>>,
}

impl RendezvousServer {
    pub async fn bind(bind: SocketAddr, config: ServerConfig) -> Result<Self> {
        config.validate()?;
        let socket = UdpSocket::bind(bind)
            .await
            .with_context(|| format!("bind p2p rendezvous on {bind}"))?;
        Ok(Self {
            socket: Arc::new(socket),
            state: Arc::new(Mutex::new(ServerState::new(config))),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.socket
            .local_addr()
            .context("p2p rendezvous local address")
    }

    pub fn stats(&self) -> ServerStats {
        let Ok(state) = self.state.lock() else {
            return ServerStats::default();
        };
        state.stats()
    }

    /// Runs forever (until the task is aborted or the socket fails).
    pub async fn run(self) -> Result<()> {
        let mut buffer = vec![0_u8; MAX_DATAGRAM];
        let mut cleanup = tokio::time::interval(CLEANUP_INTERVAL);
        cleanup.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = cleanup.tick() => self.prune(),
                received = self.socket.recv_from(&mut buffer) => {
                    match received {
                        Ok((len, from)) => self.handle_datagram(&buffer[..len], from).await,
                        // Windows reports ICMP port-unreachable from an earlier
                        // reply as a connection reset on the next recv_from.
                        Err(error)
                            if matches!(
                                error.kind(),
                                ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused
                            ) => {}
                        Err(error) => return Err(error).context("receive p2p probe"),
                    }
                }
            }
        }
    }

    async fn handle_datagram(&self, data: &[u8], from: SocketAddr) {
        let now = Instant::now();
        {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if !state.rate_allow(from.ip(), now) {
                state.rate_limited = state.rate_limited.saturating_add(1);
                return;
            }
        }
        if let Some(response) = stun_binding_response(data, from) {
            if let Ok(mut state) = self.state.lock() {
                state.probes = state.probes.saturating_add(1);
            }
            let _ = self.socket.send_to(&response, from).await;
            return;
        }
        let Some(probe) = Probe::decode(data) else {
            self.reject(|stats| stats.rejected += 1);
            return;
        };
        let reply = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            state.accept_probe(&probe, from, now)
        };
        let Some(reply) = reply else {
            return;
        };
        let Ok(payload) = serde_json::to_vec(&reply) else {
            warn!("could not encode p2p rendezvous reply");
            return;
        };
        if let Err(error) = self.socket.send_to(&payload, from).await {
            debug!(%error, "could not send p2p rendezvous reply");
        }
    }

    fn reject(&self, update: impl FnOnce(&mut ServerState)) {
        if let Ok(mut state) = self.state.lock() {
            update(&mut state);
        }
    }

    fn prune(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.prune(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RendezvousClient;

    fn test_config() -> ServerConfig {
        ServerConfig {
            max_rooms: 8,
            room_ttl: Duration::from_secs(30),
            ..ServerConfig::default()
        }
    }

    #[tokio::test]
    async fn two_clients_get_peered_and_can_punch() {
        let server = RendezvousServer::bind("127.0.0.1:0".parse().unwrap(), test_config())
            .await
            .unwrap();
        let server_addr = server.local_addr().unwrap();
        let stats_handle = server.clone();
        let task = tokio::spawn(server.run());

        let host = RendezvousClient::bind(server_addr).await.unwrap();
        let controller = RendezvousClient::bind(server_addr).await.unwrap();
        let timeout = Duration::from_secs(3);
        let (host_peer, controller_peer) = tokio::join!(
            host.rendezvous("ABC-DEF-GHJ", Role::Host, timeout),
            controller.rendezvous("ABC-DEF-GHJ", Role::Controller, timeout),
        );
        let host_peer = host_peer.unwrap();
        let controller_peer = controller_peer.unwrap();
        assert_eq!(host_peer.local, host.local_addr().unwrap());
        assert_eq!(controller_peer.local, controller.local_addr().unwrap());
        assert_eq!(host_peer.peer, controller_peer.local);
        assert_eq!(controller_peer.peer, host_peer.local);

        let (send_host, send_controller) = tokio::join!(
            host.punch(host_peer.peer),
            controller.punch(controller_peer.peer),
        );
        send_host.unwrap();
        send_controller.unwrap();
        let (recv_host, recv_controller) =
            tokio::join!(host.wait_punch(timeout), controller.wait_punch(timeout),);
        assert_eq!(recv_host.unwrap(), controller_peer.local);
        assert_eq!(recv_controller.unwrap(), host_peer.local);

        let stats = stats_handle.stats();
        assert_eq!(stats.rooms, 1);
        assert!(stats.probes >= 2);
        task.abort();
    }

    #[test]
    fn room_state_pairs_roles_and_rotates_on_new_nonce() {
        let now = Instant::now();
        let mut state = ServerState::new(test_config());
        let host_addr: SocketAddr = "203.0.113.10:4000".parse().unwrap();
        let controller_addr: SocketAddr = "203.0.113.20:5000".parse().unwrap();

        let host = Probe::new("ABC-DEF-GHJ", Role::Host, 1).unwrap();
        let reply = state.accept_probe(&host, host_addr, now).unwrap();
        assert_eq!(reply.peer, None);
        assert_eq!(reply.nonce, 1);

        let controller = Probe::new("ABC-DEF-GHJ", Role::Controller, 2).unwrap();
        let reply = state
            .accept_probe(&controller, controller_addr, now)
            .unwrap();
        assert_eq!(reply.peer.as_deref(), Some(host_addr.to_string().as_str()));
        assert_eq!(state.rooms.len(), 1);

        let new_host = Probe::new("ABC-DEF-GHJ", Role::Host, 3).unwrap();
        let reply = state.accept_probe(&new_host, host_addr, now).unwrap();
        assert_eq!(
            reply.peer, None,
            "a new host generation clears the old controller"
        );
    }

    #[test]
    fn expired_rooms_are_pruned_and_stats_count_them() {
        let now = Instant::now();
        let config = test_config();
        let ttl = config.room_ttl;
        let mut state = ServerState::new(config);
        let probe = Probe::new("ABC-DEF-GHJ", Role::Host, 1).unwrap();
        state.accept_probe(&probe, "203.0.113.10:4000".parse().unwrap(), now);
        state.prune(now + ttl + Duration::from_secs(1));
        assert!(state.rooms.is_empty());
        assert_eq!(state.stats().expired_rooms, 1);
    }

    #[test]
    fn room_limit_is_enforced() {
        let now = Instant::now();
        let mut config = test_config();
        config.max_rooms = 1;
        let mut state = ServerState::new(config);
        state.accept_probe(
            &Probe::new("ABC-DEF-GHJ", Role::Host, 1).unwrap(),
            "203.0.113.10:4000".parse().unwrap(),
            now,
        );
        let reply = state.accept_probe(
            &Probe::new("ABC-DEF-GH2", Role::Host, 1).unwrap(),
            "203.0.113.10:4001".parse().unwrap(),
            now,
        );
        assert!(reply.is_none());
        assert_eq!(state.stats().rejected, 1);
    }

    #[test]
    fn per_ip_rate_limit_drops_burst_overflow() {
        let now = Instant::now();
        let mut config = test_config();
        config.probe_burst = 2.0;
        config.probe_rate_per_second = 1.0;
        let mut state = ServerState::new(config);
        let ip: IpAddr = "203.0.113.10".parse().unwrap();
        assert!(state.rate_allow(ip, now));
        assert!(state.rate_allow(ip, now));
        assert!(!state.rate_allow(ip, now));
    }

    #[tokio::test]
    async fn malformed_datagrams_are_rejected_without_killing_service() {
        let server = RendezvousServer::bind("127.0.0.1:0".parse().unwrap(), test_config())
            .await
            .unwrap();
        let server_addr = server.local_addr().unwrap();
        let stats_handle = server.clone();
        let task = tokio::spawn(server.run());

        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.send_to(b"not-a-probe", server_addr).await.unwrap();

        let probe = Probe::new("ABC-DEF-GHJ", Role::Host, 9).unwrap().encode();
        socket.send_to(&probe, server_addr).await.unwrap();
        let mut buffer = [0_u8; 512];
        let (len, from) =
            tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(from, server_addr);
        let reply: Reply = serde_json::from_slice(&buffer[..len]).unwrap();
        assert_eq!(reply.nonce, 9);
        assert_eq!(reply.peer, None);
        assert!(stats_handle.stats().rejected >= 1);
        task.abort();
    }

    #[tokio::test]
    async fn oversized_datagram_does_not_kill_the_service() {
        let server = RendezvousServer::bind("127.0.0.1:0".parse().unwrap(), test_config())
            .await
            .unwrap();
        let server_addr = server.local_addr().unwrap();
        let stats_handle = server.clone();
        let task = tokio::spawn(server.run());

        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket
            .send_to(&vec![0x58_u8; 3000], server_addr)
            .await
            .unwrap();
        let probe = Probe::new("ABC-DEF-GHJ", Role::Host, 11).unwrap().encode();
        socket.send_to(&probe, server_addr).await.unwrap();
        let mut buffer = [0_u8; 512];
        let (len, from) =
            tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(from, server_addr);
        let reply: Reply = serde_json::from_slice(&buffer[..len]).unwrap();
        assert_eq!(reply.nonce, 11);
        assert!(stats_handle.stats().rejected >= 1);
        task.abort();
    }

    #[tokio::test]
    async fn malformed_datagrams_consume_rate_limit_tokens() {
        let mut config = test_config();
        config.probe_burst = 1.0;
        config.probe_rate_per_second = 0.0001;
        let server = RendezvousServer::bind("127.0.0.1:0".parse().unwrap(), config)
            .await
            .unwrap();
        let server_addr = server.local_addr().unwrap();
        let stats_handle = server.clone();
        let task = tokio::spawn(server.run());

        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.send_to(b"not-a-probe", server_addr).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;

        let probe = Probe::new("ABC-DEF-GHJ", Role::Host, 13).unwrap().encode();
        socket.send_to(&probe, server_addr).await.unwrap();
        let mut buffer = [0_u8; 512];
        let reply =
            tokio::time::timeout(Duration::from_millis(300), socket.recv_from(&mut buffer)).await;
        assert!(
            reply.is_err(),
            "a malformed datagram must consume the IP rate-limit token"
        );
        let stats = stats_handle.stats();
        assert!(stats.rejected >= 1);
        assert!(stats.rate_limited >= 1);
        task.abort();
    }

    #[tokio::test]
    async fn stun_binding_request_returns_xor_mapped_address() {
        let server = RendezvousServer::bind("127.0.0.1:0".parse().unwrap(), test_config())
            .await
            .unwrap();
        let server_addr = server.local_addr().unwrap();
        let task = tokio::spawn(server.run());

        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local = socket.local_addr().unwrap();
        let transaction = [0x5a_u8; 12];
        let mut request = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42];
        request.extend_from_slice(&transaction);
        socket.send_to(&request, server_addr).await.unwrap();

        let mut buffer = [0_u8; 128];
        let (len, from) =
            tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut buffer))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(from, server_addr);
        let response = &buffer[..len];
        assert_eq!(&response[0..2], &[0x01, 0x01]);
        assert_eq!(u16::from_be_bytes([response[2], response[3]]), 12);
        assert_eq!(&response[8..20], &transaction);
        assert_eq!(
            u16::from_be_bytes([response[20], response[21]]),
            STUN_ATTR_XOR_MAPPED_ADDRESS
        );
        assert_eq!(u16::from_be_bytes([response[22], response[23]]), 8);
        assert_eq!(response[24], 0);
        assert_eq!(response[25], 0x01);
        let xor_port = u16::from_be_bytes([response[26], response[27]]);
        assert_eq!(xor_port ^ 0x2112, local.port());
        let cookie = STUN_MAGIC_COOKIE.to_be_bytes();
        let ip = std::net::Ipv4Addr::new(
            response[28] ^ cookie[0],
            response[29] ^ cookie[1],
            response[30] ^ cookie[2],
            response[31] ^ cookie[3],
        );
        assert_eq!(ip, std::net::Ipv4Addr::LOCALHOST);
        task.abort();
    }

    #[test]
    fn stun_ipv6_response_has_the_correct_attribute_length() {
        let transaction = [0x33_u8; 12];
        let mut request = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42];
        request.extend_from_slice(&transaction);
        let from: SocketAddr = "[::1]:62000".parse().unwrap();
        let response = stun_binding_response(&request, from).unwrap();
        assert_eq!(u16::from_be_bytes([response[2], response[3]]), 24);
        assert_eq!(response[25], 0x02);
        assert_eq!(response.len(), 44);
    }
}
