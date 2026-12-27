//! P2P 会合信令客户端（对应 Java 工程中的 	ransport 传输层）。

//! UDP rendezvous 客户端。

use std::{
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::{Duration, Instant},
};

use anyhow::{bail, Context, Result};
use crate::proto::Role;

use crate::{
    config::{PROBE_INTERVAL, PUNCH_MAGIC},
    model::{ObservedPeer, Probe, Reply},
};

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

    pub(crate) fn socket_ref(&self) -> &tokio::net::UdpSocket {
        &self.socket
    }

    pub(crate) fn take_pending_punch(&self) -> Option<SocketAddr> {
        self.pending_punch.lock().ok().and_then(|mut p| p.take())
    }

    /// 持续发送探测包直到 rendezvous 服务端返回对端地址或超时。
    pub async fn rendezvous(
        &self,
        code: &str,
        role: Role,
        timeout: Duration,
    ) -> Result<ObservedPeer> {
        let deadline = Instant::now() + timeout;
        let local = self.local_addr().ok();
        let probe = Probe::with_local(code, role, self.nonce, local)?;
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
                Duration::from_millis(350),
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
                            let peer_local = reply
                                .peer_local
                                .as_deref()
                                .and_then(|s| s.parse::<SocketAddr>().ok());
                            return Ok(ObservedPeer {
                                local: self.local_addr()?,
                                observed: reply
                                    .observed
                                    .parse()
                                    .context("invalid observed address")?,
                                peer: peer.parse().context("invalid peer address")?,
                                peer_local,
                            });
                        }
                    }
                } else if len == PUNCH_MAGIC.len() && &buffer[..len] == PUNCH_MAGIC {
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

    /// 兼容旧接口 / probe 工具：发送一组打洞包。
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

    /// 兼容旧接口 / probe 工具：等待对端打洞包。
    pub async fn wait_punch(&self, timeout: Duration) -> Result<SocketAddr> {
        if let Some(source) = self.take_pending_punch() {
            return Ok(source);
        }
        let deadline = Instant::now() + timeout;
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

    /// 将已打洞 UDP socket 直接移交给 Quinn（保持同一本地端口映射）。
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
