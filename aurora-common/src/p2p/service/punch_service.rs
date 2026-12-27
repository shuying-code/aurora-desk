//! 并发双向 UDP 打洞引擎（对应 Java 工程中的 service 业务层）。

//! 并发双向多候选打洞引擎（`PunchEngine`）。
//!
//! V2.1 升级：同时对**公网反射地址 (`observed.peer`)** 与**局域网候选地址 (`observed.peer_local`)**
//! 并发打洞，解决同一路由器/同机双端在缺乏 NAT Hairpinning 时的直连失败问题；
//! 哪个候选先回包就立即向该真实来源回发 `ack_burst` 个确认包并将同一 UDP socket 移交给 Quinn QUIC。

use std::{
    io::ErrorKind,
    net::SocketAddr,
    time::{Duration, Instant},
};

use anyhow::{bail, Context, Result};

use crate::config::p2p_config::{PunchConfig, PUNCH_MAGIC};
use crate::p2p::transport::RendezvousClient;

pub struct PunchEngine;

impl PunchEngine {
    /// 构建去重后的候选列表（局域网候选优先发送，公网候选同步探测）。
    pub fn build_candidates(peer: SocketAddr, peer_local: Option<SocketAddr>) -> Vec<SocketAddr> {
        let mut out = Vec::with_capacity(2);
        if let Some(local) = peer_local {
            if local != peer && local.is_ipv4() == peer.is_ipv4() {
                out.push(local);
            }
        }
        out.push(peer);
        out
    }

    /// 对多个候选地址执行并发持续打洞并返回 `(udp_socket, actual_peer_addr)`。
    pub async fn punch_until_any(
        client: RendezvousClient,
        candidates: &[SocketAddr],
        config: PunchConfig,
        deadline: Instant,
    ) -> Result<(std::net::UdpSocket, SocketAddr)> {
        if candidates.is_empty() {
            bail!("P2P 打洞候选地址为空");
        }
        let punch_deadline = deadline.min(Instant::now() + config.punch_timeout);
        let socket = client.socket_ref();

        // 若 rendezvous 阶段已经提前收到对端打洞包（命中任意候选 IP），立刻回发 ACK burst 并完成打洞。
        if let Some(source) = client.take_pending_punch() {
            if candidates.iter().any(|c| c.ip() == source.ip()) {
                send_ack_burst(socket, source, config.ack_burst).await;
                for &candidate in candidates {
                    if candidate != source {
                        let _ = socket.send_to(PUNCH_MAGIC, candidate).await;
                    }
                }
                return Ok((client.into_std_socket()?, source));
            }
        }

        // 首轮立即并发向全部候选地址发送打洞包。
        send_to_all(socket, candidates).await;
        let mut interval = tokio::time::interval(config.punch_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut buffer = [0_u8; 2048];

        loop {
            let now = Instant::now();
            if now >= punch_deadline {
                bail!("P2P 并发打洞超时（未收到对端穿透包）");
            }
            let remaining = punch_deadline.saturating_duration_since(now);
            tokio::select! {
                _ = interval.tick() => {
                    for &candidate in candidates {
                        if let Err(err) = socket.send_to(PUNCH_MAGIC, candidate).await {
                            if !matches!(
                                err.kind(),
                                ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused
                            ) {
                                tracing::debug!(%candidate, %err, "periodic punch send failed");
                            }
                        }
                    }
                }
                recv = tokio::time::timeout(remaining, socket.recv_from(&mut buffer)) => {
                    match recv {
                        Ok(Ok((len, from))) => {
                            if len == PUNCH_MAGIC.len()
                                && &buffer[..len] == PUNCH_MAGIC
                                && candidates.iter().any(|c| c.ip() == from.ip())
                            {
                                send_ack_burst(socket, from, config.ack_burst).await;
                                tracing::debug!(%from, ?candidates, "P2P punch succeeded");
                                return Ok((client.into_std_socket()?, from));
                            }
                        }
                        Ok(Err(error))
                            if matches!(
                                error.kind(),
                                ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused
                            ) =>
                        {
                            continue;
                        }
                        Ok(Err(error)) => {
                            return Err(error).context("receive punch packet");
                        }
                        Err(_) => {
                            bail!("P2P 并发打洞超时（未收到对端穿透包）");
                        }
                    }
                }
            }
        }
    }

    /// 兼容单候选签名。
    pub async fn punch_until(
        client: RendezvousClient,
        expected_peer: SocketAddr,
        config: PunchConfig,
        deadline: Instant,
    ) -> Result<(std::net::UdpSocket, SocketAddr)> {
        Self::punch_until_any(client, &[expected_peer], config, deadline).await
    }
}

async fn send_to_all(socket: &tokio::net::UdpSocket, candidates: &[SocketAddr]) {
    for &candidate in candidates {
        let _ = socket.send_to(PUNCH_MAGIC, candidate).await;
    }
}

async fn send_ack_burst(socket: &tokio::net::UdpSocket, peer: SocketAddr, count: usize) {
    for i in 0..count {
        let _ = socket.send_to(PUNCH_MAGIC, peer).await;
        if i + 1 < count {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::p2p::transport::RendezvousClient;

    #[tokio::test]
    async fn concurrent_punch_succeeds_when_one_peer_starts_late() {
        let a = RendezvousClient::bind("127.0.0.1:1".parse().unwrap())
            .await
            .unwrap();
        let b = RendezvousClient::bind("127.0.0.1:1".parse().unwrap())
            .await
            .unwrap();
        let a_addr = a.local_addr().unwrap();
        let b_addr = b.local_addr().unwrap();
        let cfg = PunchConfig::default();

        let task_a = tokio::spawn(async move {
            PunchEngine::punch_until(a, b_addr, cfg, Instant::now() + Duration::from_secs(3)).await
        });
        let task_b = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            PunchEngine::punch_until(b, a_addr, cfg, Instant::now() + Duration::from_secs(3)).await
        });

        let (res_a, res_b) = tokio::join!(task_a, task_b);
        let (_, peer_a) = res_a.unwrap().unwrap();
        let (_, peer_b) = res_b.unwrap().unwrap();
        assert_eq!(peer_a, b_addr);
        assert_eq!(peer_b, a_addr);
    }

    #[tokio::test]
    async fn dual_candidate_punch_wins_via_lan_when_public_unreachable() {
        let a = RendezvousClient::bind("127.0.0.1:1".parse().unwrap())
            .await
            .unwrap();
        let b = RendezvousClient::bind("127.0.0.1:1".parse().unwrap())
            .await
            .unwrap();
        let a_local = a.local_addr().unwrap();
        let b_local = b.local_addr().unwrap();
        // 模拟无 NAT Hairpinning：公网候选地址完全不可达。
        let fake_public: SocketAddr = "203.0.113.250:55555".parse().unwrap();
        let cfg = PunchConfig::default();
        let cands_a = PunchEngine::build_candidates(fake_public, Some(b_local));
        let cands_b = PunchEngine::build_candidates(fake_public, Some(a_local));

        let task_a = tokio::spawn(async move {
            PunchEngine::punch_until_any(a, &cands_a, cfg, Instant::now() + Duration::from_secs(3))
                .await
        });
        let task_b = tokio::spawn(async move {
            PunchEngine::punch_until_any(b, &cands_b, cfg, Instant::now() + Duration::from_secs(3))
                .await
        });

        let (res_a, res_b) = tokio::join!(task_a, task_b);
        let (_, peer_a) = res_a.unwrap().unwrap();
        let (_, peer_b) = res_b.unwrap().unwrap();
        assert_eq!(peer_a, b_local);
        assert_eq!(peer_b, a_local);
    }
}
