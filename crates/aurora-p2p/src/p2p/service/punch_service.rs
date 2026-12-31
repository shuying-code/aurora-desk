//! 并发双向 UDP 打洞引擎（对应 Java 工程中的 service 业务层）。

//! 并发双向多候选打洞引擎（`PunchEngine`）。
//!
//! V2.1 升级：同时对**公网反射地址 (`observed.peer`)** 与**局域网候选地址 (`observed.peer_local`)**
//! 并发打洞，解决同一路由器/同机双端在缺乏 NAT Hairpinning 时的直连失败问题；
//! 哪个候选先回包就立即向该真实来源回发 `ack_burst` 个确认包并将同一 UDP socket 移交给 Quinn QUIC。

use std::{ // 引入模块 std::
    io::ErrorKind, // 字段/参数 io
    net::SocketAddr, // 字段/参数 net
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use anyhow::{bail, Context, Result}; // 引入模块 anyhow::

use crate::config::p2p_config::{PunchConfig, PUNCH_MAGIC}; // 引入模块 crate::config::p2p_config::
use crate::p2p::transport::RendezvousClient; // 引入模块 crate::p2p::transport::RendezvousClient

pub struct PunchEngine; // 定义结构体 PunchEngine

impl PunchEngine { // 实现方法或特征
    /// 构建去重后的候选列表（局域网候选优先发送，公网候选同步探测）。
    pub fn build_candidates(peer: SocketAddr, peer_local: Option<SocketAddr>) -> Vec<SocketAddr> { // 定义公开函数 build_candidates
        let mut out = Vec::with_capacity(2); // 声明可变变量 out
        if let Some(local) = peer_local { // 模式匹配条件分支
            if local != peer && local.is_ipv4() == peer.is_ipv4() { // 条件判断
                out.push(local); // 执行语句
            } // 结束代码块
        } // 结束代码块
        out.push(peer); // 执行语句
        out // 执行语句
    } // 结束代码块

    /// 对多个候选地址执行并发持续打洞并返回 `(udp_socket, actual_peer_addr)`。
    pub async fn punch_until_any( // 定义公开异步函数 punch_until_any
        client: RendezvousClient, // 字段/参数 client
        candidates: &[SocketAddr], // 字段/参数 candidates
        config: PunchConfig, // 字段/参数 config
        deadline: Instant, // 字段/参数 deadline
    ) -> Result<(std::net::UdpSocket, SocketAddr)> { // 执行语句
        if candidates.is_empty() { // 条件判断
            bail!("P2P 打洞候选地址为空"); // 立即返回错误
        } // 结束代码块
        let punch_deadline = deadline.min(Instant::now() + config.punch_timeout); // 绑定变量 punch_deadline
        let socket = client.socket_ref(); // 绑定变量 socket

        // 若 rendezvous 阶段已经提前收到对端打洞包（命中任意候选 IP），立刻回发 ACK burst 并完成打洞。
        if let Some(source) = client.take_pending_punch() { // 模式匹配条件分支
            if candidates.iter().any(|c| c.ip() == source.ip()) { // 条件判断
                send_ack_burst(socket, source, config.ack_burst).await; // 调用 send_ack_burst
                for &candidate in candidates { // 遍历循环
                    if candidate != source { // 条件判断
                        let _ = socket.send_to(PUNCH_MAGIC, candidate).await; // 绑定变量 _
                    } // 结束代码块
                } // 结束代码块
                return Ok((client.into_std_socket()?, source)); // 返回结果
            } // 结束代码块
        } // 结束代码块

        // 首轮立即并发向全部候选地址发送打洞包。
        send_to_all(socket, candidates).await; // 调用 send_to_all
        let mut interval = tokio::time::interval(config.punch_interval); // 声明可变变量 interval
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
        let mut buffer = [0_u8; 2048]; // 声明可变变量 buffer

        loop { // 持续循环
            let now = Instant::now(); // 绑定变量 now
            if now >= punch_deadline { // 条件判断
                bail!("P2P 并发打洞超时（未收到对端穿透包）"); // 立即返回错误
            } // 结束代码块
            let remaining = punch_deadline.saturating_duration_since(now); // 绑定变量 remaining
            tokio::select! { // 字段/参数 tokio
                _ = interval.tick() => { // 匹配分支处理
                    for &candidate in candidates { // 遍历循环
                        if let Err(err) = socket.send_to(PUNCH_MAGIC, candidate).await { // 模式匹配条件分支
                            if !matches!( // 条件判断
                                err.kind(), // 执行语句
                                ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused // 执行语句
                            ) { // 执行语句
                                tracing::debug!(%candidate, %err, "periodic punch send failed"); // 记录运行日志
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
                recv = tokio::time::timeout(remaining, socket.recv_from(&mut buffer)) => { // 匹配分支处理
                    match recv { // 模式匹配分支
                        Ok(Ok((len, from))) => { // 返回成功结果
                            if len == PUNCH_MAGIC.len() // 条件判断
                                && &buffer[..len] == PUNCH_MAGIC // 执行语句
                                && candidates.iter().any(|c| c.ip() == from.ip()) // 执行语句
                            { // 开始代码块
                                send_ack_burst(socket, from, config.ack_burst).await; // 调用 send_ack_burst
                                tracing::debug!(%from, ?candidates, "P2P punch succeeded"); // 记录运行日志
                                return Ok((client.into_std_socket()?, from)); // 返回结果
                            } // 结束代码块
                        } // 结束代码块
                        Ok(Err(error)) // 返回成功结果
                            if matches!( // 条件判断
                                error.kind(), // 执行语句
                                ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused // 执行语句
                            ) => // 匹配分支处理
                        { // 开始代码块
                            continue; // 跳过本轮继续循环
                        } // 结束代码块
                        Ok(Err(error)) => { // 返回成功结果
                            return Err(error).context("receive punch packet"); // 返回结果
                        } // 结束代码块
                        Err(_) => { // 返回错误结果
                            bail!("P2P 并发打洞超时（未收到对端穿透包）"); // 立即返回错误
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    /// 兼容单候选签名。
    pub async fn punch_until( // 定义公开异步函数 punch_until
        client: RendezvousClient, // 字段/参数 client
        expected_peer: SocketAddr, // 字段/参数 expected_peer
        config: PunchConfig, // 字段/参数 config
        deadline: Instant, // 字段/参数 deadline
    ) -> Result<(std::net::UdpSocket, SocketAddr)> { // 执行语句
        Self::punch_until_any(client, &[expected_peer], config, deadline).await // 执行语句
    } // 结束代码块
} // 结束代码块

async fn send_to_all(socket: &tokio::net::UdpSocket, candidates: &[SocketAddr]) { // 定义异步函数 send_to_all
    for &candidate in candidates { // 遍历循环
        let _ = socket.send_to(PUNCH_MAGIC, candidate).await; // 绑定变量 _
    } // 结束代码块
} // 结束代码块

async fn send_ack_burst(socket: &tokio::net::UdpSocket, peer: SocketAddr, count: usize) { // 定义异步函数 send_ack_burst
    for i in 0..count { // 遍历循环
        let _ = socket.send_to(PUNCH_MAGIC, peer).await; // 绑定变量 _
        if i + 1 < count { // 条件判断
            tokio::time::sleep(Duration::from_millis(15)).await; // 字段/参数 tokio
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use crate::p2p::transport::RendezvousClient; // 引入模块 crate::p2p::transport::RendezvousClient

    #[tokio::test] // 异步单元测试标记
    async fn concurrent_punch_succeeds_when_one_peer_starts_late() { // 定义异步函数 concurrent_punch_succeeds_when_one_peer_starts_late
        let a = RendezvousClient::bind("127.0.0.1:1".parse().unwrap()) // 绑定变量 a
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let b = RendezvousClient::bind("127.0.0.1:1".parse().unwrap()) // 绑定变量 b
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let a_addr = a.local_addr().unwrap(); // 绑定变量 a_addr
        let b_addr = b.local_addr().unwrap(); // 绑定变量 b_addr
        let cfg = PunchConfig::default(); // 绑定变量 cfg

        let task_a = tokio::spawn(async move { // 绑定变量 task_a
            PunchEngine::punch_until(a, b_addr, cfg, Instant::now() + Duration::from_secs(3)).await // 执行语句
        }); // 结束代码块
        let task_b = tokio::spawn(async move { // 绑定变量 task_b
            tokio::time::sleep(Duration::from_millis(500)).await; // 字段/参数 tokio
            PunchEngine::punch_until(b, a_addr, cfg, Instant::now() + Duration::from_secs(3)).await // 执行语句
        }); // 结束代码块

        let (res_a, res_b) = tokio::join!(task_a, task_b); // 解构绑定变量
        let (_, peer_a) = res_a.unwrap().unwrap(); // 解构绑定变量
        let (_, peer_b) = res_b.unwrap().unwrap(); // 解构绑定变量
        assert_eq!(peer_a, b_addr); // 断言校验结果
        assert_eq!(peer_b, a_addr); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn dual_candidate_punch_wins_via_lan_when_public_unreachable() { // 定义异步函数 dual_candidate_punch_wins_via_lan_when_public_unreachable
        let a = RendezvousClient::bind("127.0.0.1:1".parse().unwrap()) // 绑定变量 a
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let b = RendezvousClient::bind("127.0.0.1:1".parse().unwrap()) // 绑定变量 b
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let a_local = a.local_addr().unwrap(); // 绑定变量 a_local
        let b_local = b.local_addr().unwrap(); // 绑定变量 b_local
        // 模拟无 NAT Hairpinning：公网候选地址完全不可达。
        let fake_public: SocketAddr = "203.0.113.250:55555".parse().unwrap(); // 绑定变量 fake_public
        let cfg = PunchConfig::default(); // 绑定变量 cfg
        let cands_a = PunchEngine::build_candidates(fake_public, Some(b_local)); // 绑定变量 cands_a
        let cands_b = PunchEngine::build_candidates(fake_public, Some(a_local)); // 绑定变量 cands_b

        let task_a = tokio::spawn(async move { // 绑定变量 task_a
            PunchEngine::punch_until_any(a, &cands_a, cfg, Instant::now() + Duration::from_secs(3)) // 执行语句
                .await // 等待异步操作完成
        }); // 结束代码块
        let task_b = tokio::spawn(async move { // 绑定变量 task_b
            PunchEngine::punch_until_any(b, &cands_b, cfg, Instant::now() + Duration::from_secs(3)) // 执行语句
                .await // 等待异步操作完成
        }); // 结束代码块

        let (res_a, res_b) = tokio::join!(task_a, task_b); // 解构绑定变量
        let (_, peer_a) = res_a.unwrap().unwrap(); // 解构绑定变量
        let (_, peer_b) = res_b.unwrap().unwrap(); // 解构绑定变量
        assert_eq!(peer_a, b_local); // 断言校验结果
        assert_eq!(peer_b, a_local); // 断言校验结果
    } // 结束代码块
} // 结束代码块
