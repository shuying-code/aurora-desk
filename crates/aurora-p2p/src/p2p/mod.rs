//! P2P 直连传输门面（对应 Java 工程中的 com.aurora.common.p2p 包）。
//!
//! 分层结构：
//! - service: 连通性探测 (probe_service) 与并发双向 UDP 打洞引擎 (punch_service)
//! - 	ransport: 会合信令客户端/服务端与 QUIC + Noise 双重加密数据通道

pub mod service;
pub mod transport;

pub use crate::config::p2p_config::{
    default_server as default_p2p_data_server, derive_p2p_endpoint, PunchConfig, ServerConfig,
    DEFAULT_MAX_ROOMS, DEFAULT_P2P_DATA_TIMEOUT, DEFAULT_P2P_PORT, MAGIC, P2P_ACK_TIMEOUT,
    P2P_IDLE_TIMEOUT, P2P_KEEPALIVE_INTERVAL, PROBE_INTERVAL, PROBE_TTL_SECS, PUNCH_MAGIC,
};
pub use crate::model::p2p_model::{ObservedPeer, P2pDataStats, Probe, Reply, ServerStats};
pub use service::{run_probe, PunchEngine};
pub use transport::{accept_host, connect_controller, P2pSession, RendezvousClient, RendezvousServer};

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::proto::Role;

    use super::*;

    #[test]
    fn probe_round_trips_and_rejects_bad_frames() {
        let probe = Probe::new("123 456 789", Role::Host, 42).unwrap();
        let encoded = probe.encode();
        assert_eq!(encoded.len(), 29);
        assert_eq!(Probe::decode(&encoded), Some(probe));

        let v4_local: std::net::SocketAddr = "192.168.1.50:54321".parse().unwrap();
        let probe_v4 = Probe::with_local("123 456 789", Role::Controller, 99, Some(v4_local)).unwrap();
        let encoded_v4 = probe_v4.encode();
        assert_eq!(encoded_v4.len(), 36);
        assert_eq!(Probe::decode(&encoded_v4), Some(probe_v4));

        let v6_local: std::net::SocketAddr = "[::1]:54322".parse().unwrap();
        let probe_v6 = Probe::with_local("123 456 789", Role::Host, 7, Some(v6_local)).unwrap();
        let encoded_v6 = probe_v6.encode();
        assert_eq!(encoded_v6.len(), 48);
        assert_eq!(Probe::decode(&encoded_v6), Some(probe_v6));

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
        let (send_a, send_b) = tokio::join!(a.punch(b_addr), b.punch(a_addr));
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

        assert!(a
            .rendezvous("ABC-DEF-GHJ", Role::Host, Duration::from_millis(700))
            .await
            .is_err());
        let source = a.wait_punch(Duration::from_secs(1)).await.unwrap();
        assert_eq!(source, blaster_addr);
        sender.await.unwrap();
    }
}
