//! P2P 会合信令客户端（对应 Java 工程中的 	ransport 传输层）。

//! UDP rendezvous 客户端。

use std::{ // 引入模块 std::
    io::ErrorKind, // 字段/参数 io
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr}, // 字段/参数 net
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use anyhow::{bail, Context, Result}; // 引入模块 anyhow::
use crate::proto::Role; // 引入模块 crate::proto::Role

use crate::{ // 引入模块 crate::
    config::{PROBE_INTERVAL, PUNCH_MAGIC}, // 字段/参数 config
    model::{ObservedPeer, Probe, Reply}, // 字段/参数 model
}; // 结束代码块

pub struct RendezvousClient { // 定义结构体 RendezvousClient
    socket: tokio::net::UdpSocket, // 字段/参数 socket
    server: SocketAddr, // 字段/参数 server
    nonce: u64, // 字段/参数 nonce
    local_ip: IpAddr, // 字段/参数 local_ip
    pending_punch: std::sync::Mutex<Option<SocketAddr>>, // 字段/参数 pending_punch
} // 结束代码块

impl RendezvousClient { // 实现方法或特征
    pub async fn bind(server: SocketAddr) -> Result<Self> { // 定义公开异步函数 bind
        let wildcard = if server.is_ipv4() { // 绑定变量 wildcard
            "0.0.0.0:0" // 执行语句
        } else { // 否则分支
            "[::]:0" // 执行语句
        }; // 结束代码块
        let socket = tokio::net::UdpSocket::bind(wildcard) // 绑定变量 socket
            .await // 等待异步操作完成
            .context("bind punch socket")?; // 错误处理与转换
        let local_ip = discover_local_ip(server).await.unwrap_or_else(|| { // 绑定变量 local_ip
            if server.is_ipv4() { // 条件判断
                IpAddr::V4(Ipv4Addr::LOCALHOST) // 执行语句
            } else { // 否则分支
                IpAddr::V6(Ipv6Addr::LOCALHOST) // 执行语句
            } // 结束代码块
        }); // 结束代码块
        Ok(Self { // 返回成功结果
            socket, // 传入或列举 socket
            server, // 传入或列举 server
            nonce: rand_nonce(), // 字段/参数 nonce
            local_ip, // 传入或列举 local_ip
            pending_punch: std::sync::Mutex::new(None), // 字段/参数 pending_punch
        }) // 结束代码块
    } // 结束代码块

    pub fn local_addr(&self) -> Result<SocketAddr> { // 定义公开函数 local_addr
        let port = self // 绑定变量 port
            .socket // 调用方法 socket
            .local_addr() // 调用方法 local_addr
            .context("local punch address")? // 错误处理与转换
            .port(); // 调用方法 port
        Ok(SocketAddr::new(self.local_ip, port)) // 返回成功结果
    } // 结束代码块

    pub(crate) fn socket_ref(&self) -> &tokio::net::UdpSocket { // 定义公开函数 socket_ref
        &self.socket // 执行语句
    } // 结束代码块

    pub(crate) fn take_pending_punch(&self) -> Option<SocketAddr> { // 定义公开函数 take_pending_punch
        self.pending_punch.lock().ok().and_then(|mut p| p.take()) // 执行语句
    } // 结束代码块

    /// 持续发送探测包直到 rendezvous 服务端返回对端地址或超时。
    pub async fn rendezvous( // 定义公开异步函数 rendezvous
        &self, // 执行语句
        code: &str, // 字段/参数 code
        role: Role, // 字段/参数 role
        timeout: Duration, // 字段/参数 timeout
    ) -> Result<ObservedPeer> { // 执行语句
        let deadline = Instant::now() + timeout; // 绑定变量 deadline
        let local = self.local_addr().ok(); // 绑定变量 local
        let probe = Probe::with_local(code, role, self.nonce, local)?; // 绑定变量 probe
        let encoded = probe.encode(); // 绑定变量 encoded
        if let Ok(mut pending) = self.pending_punch.lock() { // 模式匹配条件分支
            *pending = None; // 赋值 *pending
        } // 结束代码块
        loop { // 持续循环
            self.socket // 执行语句
                .send_to(&encoded, self.server) // 调用方法 send_to
                .await // 等待异步操作完成
                .context("send rendezvous probe")?; // 错误处理与转换
            let mut buffer = [0_u8; 512]; // 声明可变变量 buffer
            if let Ok(Ok((len, from))) = tokio::time::timeout( // 模式匹配条件分支
                Duration::from_millis(350), // 执行语句
                self.socket.recv_from(&mut buffer), // 执行语句
            ) // 结束代码块
            .await // 等待异步操作完成
            { // 开始代码块
                if from == self.server { // 条件判断
                    if let Ok(reply) = serde_json::from_slice::<Reply>(&buffer[..len]) { // 模式匹配条件分支
                        if reply.nonce == self.nonce // 条件判断
                            && reply.role == role.as_str() // 执行语句
                            && reply.expires_in_secs > 0 // 执行语句
                        { // 开始代码块
                            let Some(peer) = reply.peer else { // 绑定变量 Some
                                tokio::time::sleep(PROBE_INTERVAL).await; // 字段/参数 tokio
                                if Instant::now() >= deadline { // 条件判断
                                    bail!("rendezvous timed out waiting for peer"); // 立即返回错误
                                } // 结束代码块
                                continue; // 跳过本轮继续循环
                            }; // 结束代码块
                            let peer_local = reply // 绑定变量 peer_local
                                .peer_local // 调用方法 peer_local
                                .as_deref() // 调用方法 as_deref
                                .and_then(|s| s.parse::<SocketAddr>().ok()); // 映射转换值
                            return Ok(ObservedPeer { // 返回结果
                                local: self.local_addr()?, // 字段/参数 local
                                observed: reply // 字段/参数 observed
                                    .observed // 调用方法 observed
                                    .parse() // 调用方法 parse
                                    .context("invalid observed address")?, // 错误处理与转换
                                peer: peer.parse().context("invalid peer address")?, // 字段/参数 peer
                                peer_local, // 传入或列举 peer_local
                            }); // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                } else if len == PUNCH_MAGIC.len() && &buffer[..len] == PUNCH_MAGIC { // 否则若满足条件
                    if let Ok(mut pending) = self.pending_punch.lock() { // 模式匹配条件分支
                        *pending = Some(from); // 赋值 *pending
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            if Instant::now() >= deadline { // 条件判断
                bail!("rendezvous timed out waiting for peer"); // 立即返回错误
            } // 结束代码块
            tokio::time::sleep(PROBE_INTERVAL).await; // 字段/参数 tokio
        } // 结束代码块
    } // 结束代码块

    /// 兼容旧接口 / probe 工具：发送一组打洞包。
    pub async fn punch(&self, peer: SocketAddr) -> Result<()> { // 定义公开异步函数 punch
        for _ in 0..3 { // 遍历循环
            tracing::trace!(%peer, "sending punch packet"); // 记录运行日志
            self.socket // 执行语句
                .send_to(PUNCH_MAGIC, peer) // 调用方法 send_to
                .await // 等待异步操作完成
                .context("send punch packet")?; // 错误处理与转换
            tokio::time::sleep(Duration::from_millis(40)).await; // 字段/参数 tokio
        } // 结束代码块
        Ok(()) // 返回成功结果
    } // 结束代码块

    /// 兼容旧接口 / probe 工具：等待对端打洞包。
    pub async fn wait_punch(&self, timeout: Duration) -> Result<SocketAddr> { // 定义公开异步函数 wait_punch
        if let Some(source) = self.take_pending_punch() { // 模式匹配条件分支
            return Ok(source); // 返回结果
        } // 结束代码块
        let deadline = Instant::now() + timeout; // 绑定变量 deadline
        let mut buffer = [0_u8; 2048]; // 声明可变变量 buffer
        loop { // 持续循环
            let remaining = deadline.saturating_duration_since(Instant::now()); // 绑定变量 remaining
            if remaining.is_zero() { // 条件判断
                bail!("timed out waiting for punch packet"); // 立即返回错误
            } // 结束代码块
            match tokio::time::timeout(remaining, self.socket.recv_from(&mut buffer)) // 模式匹配分支
                .await // 等待异步操作完成
                .context("wait punch packet")? // 错误处理与转换
            { // 开始代码块
                Ok((len, from)) => { // 返回成功结果
                    tracing::trace!(len, %from, "received datagram while waiting for punch"); // 记录运行日志
                    if len == PUNCH_MAGIC.len() && &buffer[..len] == PUNCH_MAGIC { // 条件判断
                        return Ok(from); // 返回结果
                    } // 结束代码块
                } // 结束代码块
                Err(error) // 返回错误结果
                    if matches!( // 条件判断
                        error.kind(), // 执行语句
                        ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused // 执行语句
                    ) => // 匹配分支处理
                { // 开始代码块
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                Err(error) => return Err(error).context("receive punch packet"), // 返回错误结果
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    /// 将已打洞 UDP socket 直接移交给 Quinn（保持同一本地端口映射）。
    pub fn into_std_socket(self) -> Result<std::net::UdpSocket> { // 定义公开函数 into_std_socket
        self.socket // 执行语句
            .into_std() // 调用方法 into_std
            .context("convert punch socket for QUIC") // 错误处理与转换
    } // 结束代码块
} // 结束代码块

fn rand_nonce() -> u64 { // 定义函数 rand_nonce
    use rand::Rng; // 引入模块 rand::Rng
    rand::thread_rng().gen() // 字段/参数 rand
} // 结束代码块

async fn discover_local_ip(server: SocketAddr) -> Option<IpAddr> { // 定义异步函数 discover_local_ip
    let wildcard = if server.is_ipv4() { // 绑定变量 wildcard
        "0.0.0.0:0" // 执行语句
    } else { // 否则分支
        "[::]:0" // 执行语句
    }; // 结束代码块
    let probe = tokio::net::UdpSocket::bind(wildcard).await.ok()?; // 绑定变量 probe
    probe.connect(server).await.ok()?; // 错误向上传播
    Some(probe.local_addr().ok()?.ip()) // 构造有值选项
} // 结束代码块
