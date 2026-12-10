//! UDP rendezvous and NAT hole-punching primitives.
//!
//! The rendezvous service only learns public UDP endpoints and forwards the
//! peer endpoint. Screen data is never sent to this service.
//! It also answers basic RFC 5389 STUN Binding requests on the same socket.

use std::{
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::{Duration, Instant},
};

use anyhow::{bail, Context, Result};
use aurora_proto::{normalize_code, Role};
use serde::{Deserialize, Serialize};

mod data;
mod server;
mod probe;

pub use data::{
    accept_host, connect_controller, default_server as default_p2p_data_server, P2pDataStats,
    P2pSession, DEFAULT_P2P_DATA_TIMEOUT, P2P_ACK_TIMEOUT, P2P_IDLE_TIMEOUT,
    P2P_KEEPALIVE_INTERVAL,
};
pub use server::{
    RendezvousServer, ServerConfig, ServerStats, DEFAULT_MAX_ROOMS, DEFAULT_P2P_PORT,
};
pub use probe::run as run_probe;

pub const MAGIC: &[u8; 11] = b"AURORA-P2P1";
pub const PUNCH_MAGIC: &[u8; 13] = b"AURORA-PUNCH1";
pub const PROBE_TTL_SECS: u64 = 120;
pub const PROBE_INTERVAL: Duration = Duration::from_millis(350);

const PROBE_LEN: usize = MAGIC.len() + 9 + 1 + 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub code: String,
    pub role: Role,
    pub nonce: u64,
}

impl Probe {
    pub fn new(code: &str, role: Role, nonce: u64) -> Result<Self> {
        Ok(Self {
            code: normalize_code(code).map_err(|_| anyhow::anyhow!("invalid session code"))?,
            role,
            nonce,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let compact: Vec<u8> = self
            .code
            .bytes()
            .filter(|byte| byte.is_ascii_alphanumeric())
            .collect();
        let mut out = Vec::with_capacity(PROBE_LEN);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&compact);
        out.push(role_byte(self.role));
        out.extend_from_slice(&self.nonce.to_be_bytes());
        out
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        if data.len() != PROBE_LEN || &data[..MAGIC.len()] != MAGIC {
            return None;
        }
        let code = std::str::from_utf8(&data[MAGIC.len()..MAGIC.len() + 9]).ok()?;
        let role = role_from_byte(data[MAGIC.len() + 9])?;
        let nonce = u64::from_be_bytes(data[MAGIC.len() + 10..].try_into().ok()?);
        Some(Self {
            code: normalize_code(code).ok()?,
            role,
            nonce,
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
    pub expires_in_secs: u64,
    /// Echo of the probe nonce, so a delayed reply cannot pair a new client
    /// generation with a stale endpoint.
    #[serde(default)]
    pub nonce: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObservedPeer {
    pub local: SocketAddr,
    pub observed: SocketAddr,
    pub peer: SocketAddr,
}

pub struct RendezvousClient {
    socket: tokio::net::UdpSocket,
    server: SocketAddr,
    nonce: u64,
    local_ip: IpAddr,
    pending_punch: std::sync::Mutex<Option<SocketAddr>>,
}

impl RendezvousClient {
    pub async fn bind(server: SocketAddr) -> Result<Self> {
        let wildcard = if server.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let socket = tokio::net::UdpSocket::bind(wildcard)
            .await
            .context("bind punch socket")?;
        let local_ip = discover_local_ip(server).await.unwrap_or_else(|| {
            if server.is_ipv4() {
                IpAddr::V4(Ipv4Addr::LOCALHOST)
            } else {
                IpAddr::V6(Ipv6Addr::LOCALHOST)
            }
        });
        Ok(Self {
            socket,
            server,
            nonce: rand_nonce(),
            local_ip,
            pending_punch: std::sync::Mutex::new(None),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        let port = self
            .socket
            .local_addr()
            .context("local punch address")?
            .port();
        Ok(SocketAddr::new(self.local_ip, port))
    }

    /// Sends probes until the rendezvous service reports the other role, or
    /// the overall timeout expires.
    pub async fn rendezvous(
        &self,
        code: &str,
        role: Role,
        timeout: Duration,
    ) -> Result<ObservedPeer> {
        let deadline = Instant::now() + timeout;
        let probe = Probe::new(code, role, self.nonce)?;
        let encoded = probe.encode();
        if let Ok(mut pending) = self.pending_punch.lock() {
            *pending = None;
        }
        loop {
            self.socket
                .send_to(&encoded, self.server)
                .await
                .context("send rendezvous probe")?;
            let mut buffer = [0_u8; 512];
            if let Ok(Ok((len, from))) = tokio::time::timeout(
                Duration::from_millis(500),
                self.socket.recv_from(&mut buffer),
            )
            .await
            {
                if from == self.server {
                    if let Ok(reply) = serde_json::from_slice::<Reply>(&buffer[..len]) {
                        if reply.nonce == self.nonce
                            && reply.role == role.as_str()
                            && reply.expires_in_secs > 0
                        {
                            let Some(peer) = reply.peer else {
                                tokio::time::sleep(PROBE_INTERVAL).await;
                                if Instant::now() >= deadline {
                                    bail!("rendezvous timed out waiting for peer");
                                }
                                continue;
                            };
                            return Ok(ObservedPeer {
                                local: self.local_addr()?,
                                observed: reply
                                    .observed
                                    .parse()
                                    .context("invalid observed address")?,
                                peer: peer.parse().context("invalid peer address")?,
                            });
                        }
                    }
                } else if len == PUNCH_MAGIC.len() && &buffer[..len] == PUNCH_MAGIC {
                    // The other peer may finish its rendezvous first and punch
                    // us while we are still polling the service. Keep it for
                    // wait_punch instead of dropping the datagram.
                    if let Ok(mut pending) = self.pending_punch.lock() {
                        *pending = Some(from);
                    }
                }
            }
            if Instant::now() >= deadline {
                bail!("rendezvous timed out waiting for peer");
            }
            tokio::time::sleep(PROBE_INTERVAL).await;
        }
    }

    /// Sends a small burst of punch packets from the same socket that will be
    /// used by the direct data path.
    pub async fn punch(&self, peer: SocketAddr) -> Result<()> {
        for _ in 0..3 {
            tracing::trace!(%peer, "sending punch packet");
            self.socket
                .send_to(PUNCH_MAGIC, peer)
                .await
                .context("send punch packet")?;
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        Ok(())
    }

    pub async fn wait_punch(&self, timeout: Duration) -> Result<SocketAddr> {
        if let Ok(mut pending) = self.pending_punch.lock() {
            if let Some(source) = pending.take() {
                return Ok(source);
            }
        }
        let deadline = Instant::now() + timeout;
        // The same socket is still receiving rendezvous JSON replies while
        // both peers punch. A 64-byte buffer makes Windows return WSAEMSGSIZE
        // for those larger datagrams and aborts the punch wait.
        let mut buffer = [0_u8; 2048];
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                bail!("timed out waiting for punch packet");
            }
            match tokio::time::timeout(remaining, self.socket.recv_from(&mut buffer))
                .await
                .context("wait punch packet")?
            {
                Ok((len, from)) => {
                    tracing::trace!(len, %from, "received datagram while waiting for punch");
                    if len == PUNCH_MAGIC.len() && &buffer[..len] == PUNCH_MAGIC {
                        return Ok(from);
                    }
                }
                // Windows surfaces ICMP port-unreachable as WSAECONNRESET on
                // a later UDP recv. Punching races with the peer binding its
                // socket, so these transient errors must not end the wait.
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(error).context("receive punch packet"),
            }
        }
    }

    /// Hands the punched UDP socket to Quinn without rebinding. Keeping the
    /// same local port is essential: it is the mapping the rendezvous service
    /// and the peer just observed.
    pub fn into_std_socket(self) -> Result<std::net::UdpSocket> {
        self.socket
            .into_std()
            .context("convert punch socket for QUIC")
    }
}

fn rand_nonce() -> u64 {
    use rand::Rng;
    rand::thread_rng().gen()
}

/// Finds the interface IP the OS would use to reach the rendezvous service.
/// The rendezvous socket itself stays unconnected because punch replies arrive
/// from the peer, not from the service.
async fn discover_local_ip(server: SocketAddr) -> Option<IpAddr> {
    let wildcard = if server.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let probe = tokio::net::UdpSocket::bind(wildcard).await.ok()?;
    probe.connect(server).await.ok()?;
    Some(probe.local_addr().ok()?.ip())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_round_trips_and_rejects_bad_frames() {
        let probe = Probe::new("abc def ghj", Role::Host, 42).unwrap();
        let encoded = probe.encode();
        assert_eq!(Probe::decode(&encoded), Some(probe));
        assert!(Probe::decode(b"bad").is_none());
        let mut wrong = encoded.clone();
        wrong[0] = b'X';
        assert!(Probe::decode(&wrong).is_none());
    }

    #[tokio::test]
    async fn two_sockets_can_exchange_punch_packets() {
        let a = RendezvousClient::bind("127.0.0.1:1".parse().unwrap())
            .await
            .unwrap();
        let b = RendezvousClient::bind("127.0.0.1:1".parse().unwrap())
            .await
            .unwrap();
        let (a_addr, b_addr) = (a.local_addr().unwrap(), b.local_addr().unwrap());
        let (send_a, send_b) = tokio::join!(a.punch(b_addr), b.punch(a_addr),);
        send_a.unwrap();
        send_b.unwrap();
        let (recv_a, recv_b) = tokio::join!(
            a.wait_punch(Duration::from_secs(2)),
            b.wait_punch(Duration::from_secs(2)),
        );
        assert_eq!(recv_a.unwrap(), b_addr);
        assert_eq!(recv_b.unwrap(), a_addr);
    }

    #[tokio::test]
    async fn wait_punch_ignores_large_rendezvous_replies() {
        let a = RendezvousClient::bind("127.0.0.1:1".parse().unwrap())
            .await
            .unwrap();
        let b = RendezvousClient::bind("127.0.0.1:1".parse().unwrap())
            .await
            .unwrap();
        let blaster = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let a_local = a.local_addr().unwrap();
        let large_reply = vec![b'x'; 1000];
        blaster.send_to(&large_reply, a_local).await.unwrap();
        b.punch(a.local_addr().unwrap()).await.unwrap();
        let source = a.wait_punch(Duration::from_secs(2)).await.unwrap();
        assert_eq!(source, b.local_addr().unwrap());
    }

    #[tokio::test]
    async fn punch_packets_seen_during_rendezvous_are_reused() {
        let silent_server = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let server_addr = silent_server.local_addr().unwrap();
        let a = RendezvousClient::bind(server_addr).await.unwrap();
        let blaster = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let blaster_addr = blaster.local_addr().unwrap();
        let a_addr = a.local_addr().unwrap();
        let sender = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            blaster.send_to(PUNCH_MAGIC, a_addr).await.unwrap();
        });

        // No reply from the silent server, so rendezvous times out, but it
        // must keep the punch packet that arrived in the meantime.
        assert!(a
            .rendezvous("ABC-DEF-GHJ", Role::Host, Duration::from_millis(700))
            .await
            .is_err());
        let source = a.wait_punch(Duration::from_secs(1)).await.unwrap();
        assert_eq!(source, blaster_addr);
        sender.await.unwrap();
    }
}
