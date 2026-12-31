//! P2P 直连传输门面（对应 Java 工程中的 com.aurora.common.p2p 包）。
//!
//! 分层结构：
//! - service: 连通性探测 (probe_service) 与并发双向 UDP 打洞引擎 (punch_service)
//! - 	ransport: 会合信令客户端/服务端与 QUIC + Noise 双重加密数据通道

pub mod service; // 声明子模块 service
pub mod transport; // 声明子模块 transport

pub use crate::config::p2p_config::{ // 引入模块 crate::config::p2p_config::
    default_server as default_p2p_data_server, derive_p2p_endpoint, PunchConfig, ServerConfig, // 执行语句
    DEFAULT_MAX_ROOMS, DEFAULT_P2P_DATA_TIMEOUT, DEFAULT_P2P_PORT, MAGIC, P2P_ACK_TIMEOUT, // 构造或分支 DEFAULT_MAX_ROOMS
    P2P_IDLE_TIMEOUT, P2P_KEEPALIVE_INTERVAL, PROBE_INTERVAL, PROBE_TTL_SECS, PUNCH_MAGIC, // 构造或分支 P2P_IDLE_TIMEOUT
}; // 结束代码块
pub use crate::model::p2p_model::{ObservedPeer, P2pDataStats, Probe, Reply, ServerStats}; // 引入模块 crate::model::p2p_model::
pub use service::{run_probe, PunchEngine}; // 引入模块 service::
pub use transport::{accept_host, connect_controller, P2pSession, RendezvousClient, RendezvousServer}; // 引入模块 transport::

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use std::time::Duration; // 引入模块 std::time::Duration

    use crate::proto::Role; // 引入模块 crate::proto::Role

    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn probe_round_trips_and_rejects_bad_frames() { // 定义函数 probe_round_trips_and_rejects_bad_frames
        let probe = Probe::new("123 456 789", Role::Host, 42).unwrap(); // 绑定变量 probe
        let encoded = probe.encode(); // 绑定变量 encoded
        assert_eq!(encoded.len(), 29); // 断言校验结果
        assert_eq!(Probe::decode(&encoded), Some(probe)); // 断言校验结果

        let v4_local: std::net::SocketAddr = "192.168.1.50:54321".parse().unwrap(); // 绑定变量 v4_local
        let probe_v4 = Probe::with_local("123 456 789", Role::Controller, 99, Some(v4_local)).unwrap(); // 绑定变量 probe_v4
        let encoded_v4 = probe_v4.encode(); // 绑定变量 encoded_v4
        assert_eq!(encoded_v4.len(), 36); // 断言校验结果
        assert_eq!(Probe::decode(&encoded_v4), Some(probe_v4)); // 断言校验结果

        let v6_local: std::net::SocketAddr = "[::1]:54322".parse().unwrap(); // 绑定变量 v6_local
        let probe_v6 = Probe::with_local("123 456 789", Role::Host, 7, Some(v6_local)).unwrap(); // 绑定变量 probe_v6
        let encoded_v6 = probe_v6.encode(); // 绑定变量 encoded_v6
        assert_eq!(encoded_v6.len(), 48); // 断言校验结果
        assert_eq!(Probe::decode(&encoded_v6), Some(probe_v6)); // 断言校验结果

        assert!(Probe::decode(b"bad").is_none()); // 断言校验结果
        let mut wrong = encoded.clone(); // 声明可变变量 wrong
        wrong[0] = b'X'; // 赋值 wrong[0]
        assert!(Probe::decode(&wrong).is_none()); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn two_sockets_can_exchange_punch_packets() { // 定义异步函数 two_sockets_can_exchange_punch_packets
        let a = RendezvousClient::bind("127.0.0.1:1".parse().unwrap()) // 绑定变量 a
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let b = RendezvousClient::bind("127.0.0.1:1".parse().unwrap()) // 绑定变量 b
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let (a_addr, b_addr) = (a.local_addr().unwrap(), b.local_addr().unwrap()); // 解构绑定变量
        let (send_a, send_b) = tokio::join!(a.punch(b_addr), b.punch(a_addr)); // 解构绑定变量
        send_a.unwrap(); // 执行语句
        send_b.unwrap(); // 执行语句
        let (recv_a, recv_b) = tokio::join!( // 解构绑定变量
            a.wait_punch(Duration::from_secs(2)), // 执行语句
            b.wait_punch(Duration::from_secs(2)), // 执行语句
        ); // 执行语句
        assert_eq!(recv_a.unwrap(), b_addr); // 断言校验结果
        assert_eq!(recv_b.unwrap(), a_addr); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn wait_punch_ignores_large_rendezvous_replies() { // 定义异步函数 wait_punch_ignores_large_rendezvous_replies
        let a = RendezvousClient::bind("127.0.0.1:1".parse().unwrap()) // 绑定变量 a
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let b = RendezvousClient::bind("127.0.0.1:1".parse().unwrap()) // 绑定变量 b
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let blaster = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 blaster
        let a_local = a.local_addr().unwrap(); // 绑定变量 a_local
        let large_reply = vec![b'x'; 1000]; // 绑定变量 large_reply
        blaster.send_to(&large_reply, a_local).await.unwrap(); // 执行语句
        b.punch(a.local_addr().unwrap()).await.unwrap(); // 执行语句
        let source = a.wait_punch(Duration::from_secs(2)).await.unwrap(); // 绑定变量 source
        assert_eq!(source, b.local_addr().unwrap()); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn punch_packets_seen_during_rendezvous_are_reused() { // 定义异步函数 punch_packets_seen_during_rendezvous_are_reused
        let silent_server = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 silent_server
        let server_addr = silent_server.local_addr().unwrap(); // 绑定变量 server_addr
        let a = RendezvousClient::bind(server_addr).await.unwrap(); // 绑定变量 a
        let blaster = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 blaster
        let blaster_addr = blaster.local_addr().unwrap(); // 绑定变量 blaster_addr
        let a_addr = a.local_addr().unwrap(); // 绑定变量 a_addr
        let sender = tokio::spawn(async move { // 绑定变量 sender
            tokio::time::sleep(Duration::from_millis(150)).await; // 字段/参数 tokio
            blaster.send_to(PUNCH_MAGIC, a_addr).await.unwrap(); // 执行语句
        }); // 结束代码块

        assert!(a // 断言校验结果
            .rendezvous("ABC-DEF-GHJ", Role::Host, Duration::from_millis(700)) // 调用方法 rendezvous
            .await // 等待异步操作完成
            .is_err()); // 调用方法 is_err
        let source = a.wait_punch(Duration::from_secs(1)).await.unwrap(); // 绑定变量 source
        assert_eq!(source, blaster_addr); // 断言校验结果
        sender.await.unwrap(); // 执行语句
    } // 结束代码块
} // 结束代码块
