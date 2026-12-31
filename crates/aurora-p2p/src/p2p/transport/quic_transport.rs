//! 基于已打洞 UDP 的 QUIC + Noise 双重加密数据通道（对应 Java 工程中的 `transport` 传输层）。
//!
//! QUIC 在 UDP 之上提供有序、可靠的流式传输、重传、路径 MTU 探测与保活能力。
//! 每条应用消息仍使用独立的 Noise 传输会话加密封装，其握手 prologue 绑定到
//! 在中继已认证 Noise 会话内交换的 session id。TLS 证书有意不作为信任锚，
//! 仅用于满足 QUIC 的 TLS 层要求，真正的身份认证由 Noise 提供。

use std::{ // 引入模块 std::
    net::SocketAddr, // 字段/参数 net
    sync::{ // 字段/参数 sync
        atomic::{AtomicBool, AtomicU64, Ordering}, // 字段/参数 atomic
        Arc, // 构造或分支 Arc
    }, // 结束代码块
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use anyhow::{bail, Context, Result}; // 引入模块 anyhow::
use crate::proto::{ // 引入模块 crate::proto::
    decode_host, encode_host, handshake_initiator_with_prologue, handshake_responder_with_prologue, // 执行语句
    normalize_code, HostMessage, MessageWire, ProtoError, SecureSession, // 执行语句
}; // 结束代码块
use quinn::{ // 引入模块 quinn::
    crypto::rustls::{QuicClientConfig, QuicServerConfig}, // 字段/参数 crypto
    rustls::{ // 字段/参数 rustls
        self, // 传入或列举 self
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime}, // 字段/参数 pki_types
    }, // 结束代码块
    ClientConfig, Connection, Endpoint, EndpointConfig, RecvStream, SendStream, ServerConfig, // 构造或分支 ClientConfig
    TransportConfig, // 构造或分支 TransportConfig
}; // 结束代码块
use tokio::time::timeout; // 引入模块 tokio::time::timeout

use crate::{ // 引入模块 crate::
    config::p2p_config::{PunchConfig, P2P_IDLE_TIMEOUT, P2P_KEEPALIVE_INTERVAL}, // 字段/参数 config
    model::p2p_model::P2pDataStats, // 字段/参数 model
    p2p::service::PunchEngine, // 字段/参数 p2p
    p2p::transport::RendezvousClient, // 字段/参数 p2p
}; // 结束代码块

const ALPN: &[u8] = b"aurora-p2p-data/1"; // 定义常量 ALPN
const CERT_DER: &[u8] = include_bytes!("../../../certs/server.der"); // 定义常量 CERT_DER
const KEY_DER: &[u8] = include_bytes!("../../../certs/server-key.der"); // 定义常量 KEY_DER
const NOISE_PROLOGUE_PREFIX: &[u8] = b"aurora-p2p-data/v1/"; // 定义常量 NOISE_PROLOGUE_PREFIX
const MAX_DATA_FRAME: usize = crate::proto::MAX_WS_MESSAGE; // 定义常量 MAX_DATA_FRAME

#[derive(Debug, Default)] // 派生常用特征实现
struct Counters { // 定义结构体 Counters
    frames_sent: AtomicU64, // 字段/参数 frames_sent
    frames_received: AtomicU64, // 字段/参数 frames_received
    bytes_sent: AtomicU64, // 字段/参数 bytes_sent
    bytes_received: AtomicU64, // 字段/参数 bytes_received
} // 结束代码块

impl Counters { // 实现方法或特征
    fn sent(&self, bytes: usize) { // 定义函数 sent
        self.frames_sent.fetch_add(1, Ordering::Relaxed); // 执行语句
        self.bytes_sent.fetch_add(bytes as u64, Ordering::Relaxed); // 执行语句
    } // 结束代码块

    fn received(&self, bytes: usize) { // 定义函数 received
        self.frames_received.fetch_add(1, Ordering::Relaxed); // 执行语句
        self.bytes_received // 执行语句
            .fetch_add(bytes as u64, Ordering::Relaxed); // 调用方法 fetch_add
    } // 结束代码块
} // 结束代码块

/// 存活中的 P2P 数据通道。丢弃该实例会关闭 QUIC 连接及其端点；
/// 调用方必须将其视为强制回退中继的信号。
pub struct P2pSession { // 定义结构体 P2pSession
    generation: u32, // 字段/参数 generation
    local: SocketAddr, // 字段/参数 local
    remote: SocketAddr, // 字段/参数 remote
    connection: Connection, // 字段/参数 connection
    wire: DataWire, // 字段/参数 wire
    noise: SecureSession, // 字段/参数 noise
    plain_video: Arc<AtomicBool>, // 字段/参数 plain_video
    counters: Arc<Counters>, // 字段/参数 counters
    _endpoint: Endpoint, // 字段/参数 _endpoint
} // 结束代码块

impl std::fmt::Debug for P2pSession { // 实现方法或特征
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { // 定义函数 fmt
        f.debug_struct("P2pSession") // 执行语句
            .field("generation", &self.generation) // 调用方法 field
            .field("local", &self.local) // 调用方法 field
            .field("remote", &self.remote) // 调用方法 field
            .finish_non_exhaustive() // 调用方法 finish_non_exhaustive
    } // 结束代码块
} // 结束代码块

impl P2pSession { // 实现方法或特征
    pub fn generation(&self) -> u32 { // 定义公开函数 generation
        self.generation // 执行语句
    } // 结束代码块

    pub fn local_addr(&self) -> SocketAddr { // 定义公开函数 local_addr
        self.local // 执行语句
    } // 结束代码块

    pub fn remote_addr(&self) -> SocketAddr { // 定义公开函数 remote_addr
        self.remote // 执行语句
    } // 结束代码块

    pub fn stats(&self) -> P2pDataStats { // 定义公开函数 stats
        let quic = self.connection.stats(); // 绑定变量 quic
        P2pDataStats { // 构造或分支 P2pDataStats
            frames_sent: self.counters.frames_sent.load(Ordering::Relaxed), // 字段/参数 frames_sent
            frames_received: self.counters.frames_received.load(Ordering::Relaxed), // 字段/参数 frames_received
            bytes_sent: self.counters.bytes_sent.load(Ordering::Relaxed), // 字段/参数 bytes_sent
            bytes_received: self.counters.bytes_received.load(Ordering::Relaxed), // 字段/参数 bytes_received
            udp_datagrams_sent: quic.udp_tx.datagrams, // 字段/参数 udp_datagrams_sent
            udp_datagrams_received: quic.udp_rx.datagrams, // 字段/参数 udp_datagrams_received
            udp_bytes_sent: quic.udp_tx.bytes, // 字段/参数 udp_bytes_sent
            udp_bytes_received: quic.udp_rx.bytes, // 字段/参数 udp_bytes_received
            rtt_ms: quic.path.rtt.as_millis().min(u64::MAX as u128) as u64, // 字段/参数 rtt_ms
        } // 结束代码块
    } // 结束代码块

    pub async fn send_message(&mut self, message: &HostMessage) -> Result<()> { // 定义公开异步函数 send_message
        let plain = encode_host(message)?; // 绑定变量 plain
        let plain_video = self.plain_video.load(Ordering::Relaxed); // 绑定变量 plain_video
        let payload = if plain_video && message.is_video() { // 绑定变量 payload
            tagged(crate::proto::WIRE_PLAIN_TAG, &plain) // 调用 tagged
        } else if plain_video { // 否则若满足条件
            tagged(crate::proto::WIRE_SEALED_TAG, &self.noise.seal(&plain)?) // 调用 tagged
        } else { // 否则分支
            self.noise.seal(&plain)? // 错误向上传播
        }; // 结束代码块
        let len = payload.len(); // 绑定变量 len
        self.wire.send(payload).await?; // 错误向上传播
        self.counters.sent(len); // 执行语句
        Ok(()) // 返回成功结果
    } // 结束代码块

    pub async fn recv_message(&mut self) -> Result<HostMessage> { // 定义公开异步函数 recv_message
        let payload = self.wire.recv().await?; // 绑定变量 payload
        let len = payload.len(); // 绑定变量 len
        let plain = if self.plain_video.load(Ordering::Relaxed) { // 绑定变量 plain
            let Some((tag, body)) = payload.split_first() else { // 绑定变量 Some
                bail!("P2P 消息为空"); // 立即返回错误
            }; // 结束代码块
            if *tag == crate::proto::WIRE_PLAIN_TAG { // 条件判断
                body.to_vec() // 执行语句
            } else { // 否则分支
                self.noise // 执行语句
                    .open(body) // 调用方法 open
                    .map_err(|_| anyhow::anyhow!("P2P 密文校验失败"))? // 错误处理与转换
            } // 结束代码块
        } else { // 否则分支
            self.noise // 执行语句
                .open(&payload) // 调用方法 open
                .map_err(|_| anyhow::anyhow!("P2P 密文校验失败"))? // 错误处理与转换
        }; // 结束代码块
        let message = decode_host(&plain)?; // 绑定变量 message
        self.counters.received(len); // 执行语句
        Ok(message) // 返回成功结果
    } // 结束代码块

    pub fn close(&self, reason: &str) { // 定义公开函数 close
        self.connection // 执行语句
            .close(quinn::VarInt::from_u32(0), reason.as_bytes()); // 调用方法 close
    } // 结束代码块
} // 结束代码块

fn tagged(tag: u8, body: &[u8]) -> Vec<u8> { // 定义函数 tagged
    let mut out = Vec::with_capacity(body.len() + 1); // 声明可变变量 out
    out.push(tag); // 执行语句
    out.extend_from_slice(body); // 执行语句
    out // 执行语句
} // 结束代码块

struct DataWire { // 定义结构体 DataWire
    send: SendStream, // 字段/参数 send
    recv: RecvStream, // 字段/参数 recv
} // 结束代码块

#[async_trait::async_trait] // 启用异步特征支持
impl MessageWire for DataWire { // 实现方法或特征
    async fn send(&mut self, data: Vec<u8>) -> Result<(), ProtoError> { // 定义异步函数 send
        if data.is_empty() || data.len() > MAX_DATA_FRAME { // 条件判断
            return Err(ProtoError::TooLarge); // 返回结果
        } // 结束代码块
        let len = u32::try_from(data.len()).map_err(|_| ProtoError::TooLarge)?; // 绑定变量 len
        let mut buf = Vec::with_capacity(4 + data.len()); // 声明可变变量 buf
        buf.extend_from_slice(&len.to_be_bytes()); // 执行语句
        buf.extend_from_slice(&data); // 执行语句
        self.send // 执行语句
            .write_all(&buf) // 调用方法 write_all
            .await // 等待异步操作完成
            .map_err(|err| ProtoError::Protocol(format!("P2P 写数据失败: {err}")))?; // 错误处理与转换
        Ok(()) // 返回成功结果
    } // 结束代码块

    async fn recv(&mut self) -> Result<Vec<u8>, ProtoError> { // 定义异步函数 recv
        let mut header = [0_u8; 4]; // 声明可变变量 header
        self.recv // 执行语句
            .read_exact(&mut header) // 调用方法 read_exact
            .await // 等待异步操作完成
            .map_err(|err| ProtoError::Protocol(format!("P2P 读长度失败: {err}")))?; // 错误处理与转换
        let len = u32::from_be_bytes(header) as usize; // 绑定变量 len
        if len == 0 || len > MAX_DATA_FRAME { // 条件判断
            return Err(ProtoError::Protocol("P2P 帧长度无效".into())); // 返回结果
        } // 结束代码块
        let mut data = vec![0_u8; len]; // 声明可变变量 data
        self.recv // 执行语句
            .read_exact(&mut data) // 调用方法 read_exact
            .await // 等待异步操作完成
            .map_err(|err| ProtoError::Protocol(format!("P2P 读数据失败: {err}")))?; // 错误处理与转换
        Ok(data) // 返回成功结果
    } // 结束代码块
} // 结束代码块

/// 被控端流程：会合、打洞，然后接受一条 QUIC 连接，并在其首个双向流上运行 Noise 响应端。
pub async fn accept_host( // 定义公开异步函数 accept_host
    server: SocketAddr, // 字段/参数 server
    code: &str, // 字段/参数 code
    password: &str, // 字段/参数 password
    session_id: &[u8; 32], // 字段/参数 session_id
    generation: u32, // 字段/参数 generation
    plain_video: bool, // 字段/参数 plain_video
    overall_timeout: Duration, // 字段/参数 overall_timeout
) -> Result<P2pSession> { // 执行语句
    let deadline = Instant::now() + overall_timeout; // 绑定变量 deadline
    let (socket, peer) = punch_until(server, code, crate::proto::Role::Host, deadline).await?; // 解构绑定变量
    let local = socket.local_addr().context("P2P local address")?; // 绑定变量 local
    let runtime = quinn::default_runtime().context("QUIC runtime unavailable")?; // 绑定变量 runtime
    let endpoint = Endpoint::new( // 绑定变量 endpoint
        EndpointConfig::default(), // 执行语句
        Some(server_config()?), // 构造有值选项
        socket, // 传入或列举 socket
        runtime, // 传入或列举 runtime
    ) // 结束代码块
    .context("创建 P2P QUIC 服务端")?; // 错误处理与转换
    let connection = loop { // 绑定变量 connection
        let incoming = timeout(remaining(deadline)?, endpoint.accept()) // 绑定变量 incoming
            .await // 等待异步操作完成
            .map_err(|_| anyhow::anyhow!("P2P QUIC 等待连接超时"))? // 错误处理与转换
            .context("P2P QUIC 服务端已关闭")?; // 错误处理与转换
        if incoming.remote_address().ip() != peer.ip() { // 条件判断
            tracing::debug!( // 记录运行日志
                expected = %peer, // 赋值 expected
                actual = %incoming.remote_address(), // 赋值 actual
                "ignoring P2P QUIC connection from unexpected IP" // 执行语句
            ); // 执行语句
            continue; // 跳过本轮继续循环
        } // 结束代码块
        let connection = timeout(remaining(deadline)?, incoming) // 绑定变量 connection
            .await // 等待异步操作完成
            .map_err(|_| anyhow::anyhow!("P2P QUIC 握手超时"))? // 错误处理与转换
            .context("P2P QUIC 连接失败")?; // 错误处理与转换
        if connection.remote_address().ip() != peer.ip() { // 条件判断
            bail!( // 立即返回错误
                "P2P QUIC 来源 IP 不匹配: expected {}, got {}", // 执行语句
                peer.ip(), // 执行语句
                connection.remote_address().ip() // 执行语句
            ); // 执行语句
        } // 结束代码块
        break connection; // 跳出循环
    }; // 结束代码块
    let (send, recv) = timeout(remaining(deadline)?, connection.accept_bi()) // 解构绑定变量
        .await // 等待异步操作完成
        .map_err(|_| anyhow::anyhow!("P2P 等待数据流超时"))? // 错误处理与转换
        .context("P2P 数据流打开失败")?; // 错误处理与转换
    let mut wire = DataWire { send, recv }; // 声明可变变量 wire
    let prologue = prologue(session_id); // 绑定变量 prologue
    let noise = timeout( // 绑定变量 noise
        remaining(deadline)?, // 调用 remaining
        handshake_responder_with_prologue(password, code, &prologue, &mut wire), // 调用 handshake_responder_with_prologue
    ) // 结束代码块
    .await // 等待异步操作完成
    .map_err(|_| anyhow::anyhow!("P2P Noise 握手超时"))? // 错误处理与转换
    .map_err(|err| anyhow::anyhow!("P2P Noise 握手失败: {err}"))?; // 错误处理与转换
    let remote = connection.remote_address(); // 绑定变量 remote
    Ok(P2pSession { // 返回成功结果
        generation, // 传入或列举 generation
        local, // 传入或列举 local
        remote, // 传入或列举 remote
        connection, // 传入或列举 connection
        wire, // 传入或列举 wire
        noise, // 传入或列举 noise
        plain_video: Arc::new(AtomicBool::new(plain_video)), // 字段/参数 plain_video
        counters: Arc::new(Counters::default()), // 字段/参数 counters
        _endpoint: endpoint, // 字段/参数 _endpoint
    }) // 结束代码块
} // 结束代码块

/// 控制端流程：会合、打洞、建立 QUIC 连接并运行 Noise 发起端。
/// 被控端证书不作为信任锚；Noise 握手会绑定到中继会话 id 并拒绝陈旧会话。
pub async fn connect_controller( // 定义公开异步函数 connect_controller
    server: SocketAddr, // 字段/参数 server
    code: &str, // 字段/参数 code
    password: &str, // 字段/参数 password
    session_id: &[u8; 32], // 字段/参数 session_id
    generation: u32, // 字段/参数 generation
    plain_video: Arc<AtomicBool>, // 字段/参数 plain_video
    overall_timeout: Duration, // 字段/参数 overall_timeout
) -> Result<P2pSession> { // 执行语句
    let deadline = Instant::now() + overall_timeout; // 绑定变量 deadline
    let (socket, peer) = // 解构绑定变量
        punch_until(server, code, crate::proto::Role::Controller, deadline).await?; // 调用 punch_until
    let local = socket.local_addr().context("P2P local address")?; // 绑定变量 local
    let runtime = quinn::default_runtime().context("QUIC runtime unavailable")?; // 绑定变量 runtime
    let mut endpoint = Endpoint::new(EndpointConfig::default(), None, socket, runtime) // 声明可变变量 endpoint
        .context("创建 P2P QUIC 客户端")?; // 错误处理与转换
    endpoint.set_default_client_config(client_config()?); // 执行语句
    let connecting = endpoint // 绑定变量 connecting
        .connect(peer, "aurora-desk-p2p.invalid") // 调用方法 connect
        .context("发起 P2P QUIC 连接")?; // 错误处理与转换
    let connection = timeout(remaining(deadline)?, connecting) // 绑定变量 connection
        .await // 等待异步操作完成
        .map_err(|_| anyhow::anyhow!("P2P QUIC 连接超时"))? // 错误处理与转换
        .context("P2P QUIC 连接失败")?; // 错误处理与转换
    let (send, recv) = timeout(remaining(deadline)?, connection.open_bi()) // 解构绑定变量
        .await // 等待异步操作完成
        .map_err(|_| anyhow::anyhow!("P2P 打开数据流超时"))? // 错误处理与转换
        .context("P2P 数据流打开失败")?; // 错误处理与转换
    let mut wire = DataWire { send, recv }; // 声明可变变量 wire
    let prologue = prologue(session_id); // 绑定变量 prologue
    let noise = timeout( // 绑定变量 noise
        remaining(deadline)?, // 调用 remaining
        handshake_initiator_with_prologue(password, code, &prologue, &mut wire), // 调用 handshake_initiator_with_prologue
    ) // 结束代码块
    .await // 等待异步操作完成
    .map_err(|_| anyhow::anyhow!("P2P Noise 握手超时"))? // 错误处理与转换
    .map_err(|err| anyhow::anyhow!("P2P Noise 握手失败: {err}"))?; // 错误处理与转换
    let remote = connection.remote_address(); // 绑定变量 remote
    Ok(P2pSession { // 返回成功结果
        generation, // 传入或列举 generation
        local, // 传入或列举 local
        remote, // 传入或列举 remote
        connection, // 传入或列举 connection
        wire, // 传入或列举 wire
        noise, // 传入或列举 noise
        plain_video, // 传入或列举 plain_video
        counters: Arc::new(Counters::default()), // 字段/参数 counters
        _endpoint: endpoint, // 字段/参数 _endpoint
    }) // 结束代码块
} // 结束代码块

async fn punch_until( // 定义异步函数 punch_until
    server: SocketAddr, // 字段/参数 server
    code: &str, // 字段/参数 code
    role: crate::proto::Role, // 字段/参数 role
    deadline: Instant, // 字段/参数 deadline
) -> Result<(std::net::UdpSocket, SocketAddr)> { // 执行语句
    let normalized = normalize_code(code)?; // 绑定变量 normalized
    let client = RendezvousClient::bind(server).await?; // 绑定变量 client
    let observed = timeout( // 绑定变量 observed
        remaining(deadline)?, // 调用 remaining
        client.rendezvous(&normalized, role, remaining(deadline)?), // 执行语句
    ) // 结束代码块
    .await // 等待异步操作完成
    .map_err(|_| anyhow::anyhow!("P2P rendezvous 超时"))??; // 错误处理与转换
    let candidates = PunchEngine::build_candidates(observed.peer, observed.peer_local); // 绑定变量 candidates
    tracing::debug!( // 记录运行日志
        observed_peer = %observed.peer, // 赋值 observed_peer
        peer_local = ?observed.peer_local, // 赋值 peer_local
        ?candidates, // 执行语句
        "starting multi-candidate P2P punch" // 执行语句
    ); // 执行语句
    PunchEngine::punch_until_any(client, &candidates, PunchConfig::default(), deadline).await // 执行语句
} // 结束代码块

fn remaining(deadline: Instant) -> Result<Duration> { // 定义函数 remaining
    let now = Instant::now(); // 绑定变量 now
    if now >= deadline { // 条件判断
        bail!("P2P 建连总超时"); // 立即返回错误
    } // 结束代码块
    Ok(deadline.saturating_duration_since(now)) // 返回成功结果
} // 结束代码块

fn prologue(session_id: &[u8; 32]) -> Vec<u8> { // 定义函数 prologue
    let mut out = Vec::with_capacity(NOISE_PROLOGUE_PREFIX.len() + session_id.len()); // 声明可变变量 out
    out.extend_from_slice(NOISE_PROLOGUE_PREFIX); // 执行语句
    out.extend_from_slice(session_id); // 执行语句
    out // 执行语句
} // 结束代码块

fn install_crypto_provider() { // 定义函数 install_crypto_provider
    let _ = rustls::crypto::ring::default_provider().install_default(); // 绑定变量 _
} // 结束代码块

fn server_config() -> Result<ServerConfig> { // 定义函数 server_config
    install_crypto_provider(); // 调用 install_crypto_provider
    let cert = CertificateDer::from(CERT_DER.to_vec()); // 绑定变量 cert
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(KEY_DER.to_vec())); // 绑定变量 key
    let mut tls = rustls::ServerConfig::builder() // 声明可变变量 tls
        .with_no_client_auth() // 调用方法 with_no_client_auth
        .with_single_cert(vec![cert], key) // 调用方法 with_single_cert
        .context("加载 P2P TLS 证书")?; // 错误处理与转换
    tls.alpn_protocols = vec![ALPN.to_vec()]; // 赋值 tls.alpn_protocols
    let mut config = ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?)); // 声明可变变量 config
    config.transport = Arc::new(transport_config()?); // 赋值 config.transport
    Ok(config) // 返回成功结果
} // 结束代码块

fn client_config() -> Result<ClientConfig> { // 定义函数 client_config
    install_crypto_provider(); // 调用 install_crypto_provider
    let mut tls = rustls::ClientConfig::builder() // 声明可变变量 tls
        .dangerous() // 调用方法 dangerous
        .with_custom_certificate_verifier(SkipServerVerification::new()) // 调用方法 with_custom_certificate_verifier
        .with_no_client_auth(); // 调用方法 with_no_client_auth
    tls.alpn_protocols = vec![ALPN.to_vec()]; // 赋值 tls.alpn_protocols
    let mut config = ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?)); // 声明可变变量 config
    config.transport_config(Arc::new(transport_config()?)); // 执行语句
    Ok(config) // 返回成功结果
} // 结束代码块

fn transport_config() -> Result<TransportConfig> { // 定义函数 transport_config
    let mut transport = TransportConfig::default(); // 声明可变变量 transport
    transport.max_idle_timeout(Some( // 执行语句
        P2P_IDLE_TIMEOUT // 执行语句
            .try_into() // 调用方法 try_into
            .context("invalid P2P idle timeout")?, // 错误处理与转换
    )); // 执行语句
    transport.keep_alive_interval(Some(P2P_KEEPALIVE_INTERVAL)); // 执行语句
    // 调大接收窗口以容纳 4K/8K 关键帧突发分片，避免 QUIC 流控阻塞导致卡顿。
    transport.stream_receive_window((16 * 1024 * 1024_u64).try_into()?); // 执行语句
    transport.receive_window((32 * 1024 * 1024_u64).try_into()?); // 执行语句
    transport.send_window(16 * 1024 * 1024); // 执行语句
    transport.datagram_send_buffer_size(4 * 1024 * 1024); // 执行语句
    transport.initial_rtt(Duration::from_millis(20)); // 执行语句
    Ok(transport) // 返回成功结果
} // 结束代码块

/// QUIC 仍会执行 TLS 1.3 握手，但 Aurora 不信任该证书。
/// 内层 Noise 握手负责双向认证并绑定会话 id；此校验器仅用于避免引入另一套
/// 无实际用途的 PKI 依赖。
#[derive(Debug)] // 派生常用特征实现
struct SkipServerVerification(Arc<rustls::crypto::CryptoProvider>); // 定义结构体 SkipServerVerification

impl SkipServerVerification { // 实现方法或特征
    fn new() -> Arc<Self> { // 定义函数 new
        Arc::new(Self(Arc::new(rustls::crypto::ring::default_provider()))) // 执行语句
    } // 结束代码块
} // 结束代码块

impl rustls::client::danger::ServerCertVerifier for SkipServerVerification { // 实现方法或特征
    fn verify_server_cert( // 定义函数 verify_server_cert
        &self, // 执行语句
        _end_entity: &CertificateDer<'_>, // 字段/参数 _end_entity
        _intermediates: &[CertificateDer<'_>], // 字段/参数 _intermediates
        _server_name: &ServerName<'_>, // 字段/参数 _server_name
        _ocsp: &[u8], // 字段/参数 _ocsp
        _now: UnixTime, // 字段/参数 _now
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> { // 执行语句
        Ok(rustls::client::danger::ServerCertVerified::assertion()) // 返回成功结果
    } // 结束代码块

    fn verify_tls12_signature( // 定义函数 verify_tls12_signature
        &self, // 执行语句
        message: &[u8], // 字段/参数 message
        cert: &CertificateDer<'_>, // 字段/参数 cert
        dss: &rustls::DigitallySignedStruct, // 字段/参数 dss
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> { // 执行语句
        rustls::crypto::verify_tls12_signature( // 字段/参数 rustls
            message, // 传入或列举 message
            cert, // 传入或列举 cert
            dss, // 传入或列举 dss
            &self.0.signature_verification_algorithms, // 执行语句
        ) // 结束代码块
    } // 结束代码块

    fn verify_tls13_signature( // 定义函数 verify_tls13_signature
        &self, // 执行语句
        message: &[u8], // 字段/参数 message
        cert: &CertificateDer<'_>, // 字段/参数 cert
        dss: &rustls::DigitallySignedStruct, // 字段/参数 dss
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> { // 执行语句
        rustls::crypto::verify_tls13_signature( // 字段/参数 rustls
            message, // 传入或列举 message
            cert, // 传入或列举 cert
            dss, // 传入或列举 dss
            &self.0.signature_verification_algorithms, // 执行语句
        ) // 结束代码块
    } // 结束代码块

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> { // 定义函数 supported_verify_schemes
        self.0.signature_verification_algorithms.supported_schemes() // 执行语句
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use crate::{config::p2p_config::{default_server, ServerConfig as RendezvousServerConfig}, p2p::transport::RendezvousServer}; // 引入模块 crate::
    use crate::proto::PROTOCOL_VERSION; // 引入模块 crate::proto::PROTOCOL_VERSION

    async fn start_rendezvous() -> (RendezvousServer, SocketAddr, tokio::task::JoinHandle<()>) { // 定义异步函数 start_rendezvous
        let server = RendezvousServer::bind( // 绑定变量 server
            "127.0.0.1:0".parse().unwrap(), // 执行语句
            RendezvousServerConfig { // 构造或分支 RendezvousServerConfig
                max_rooms: 16, // 字段/参数 max_rooms
                ..RendezvousServerConfig::default() // 链式调用
            }, // 结束代码块
        ) // 结束代码块
        .await // 等待异步操作完成
        .unwrap(); // 提取结果值
        let addr = server.local_addr().unwrap(); // 绑定变量 addr
        let handle = server.clone(); // 绑定变量 handle
        let task = tokio::spawn(async move { // 绑定变量 task
            let _ = handle.run().await; // 绑定变量 _
        }); // 结束代码块
        (server, addr, task) // 执行语句
    } // 结束代码块

    async fn connect_pair( // 定义异步函数 connect_pair
        session_id: [u8; 32], // 字段/参数 session_id
        generation: u32, // 字段/参数 generation
    ) -> (P2pSession, P2pSession, tokio::task::JoinHandle<()>) { // 执行语句
        let (_server, addr, task) = start_rendezvous().await; // 解构绑定变量
        let code = "123456789"; // 绑定变量 code
        let password = "correct horse battery"; // 绑定变量 password
        let host = tokio::spawn({ // 绑定变量 host
            let code = code.to_string(); // 绑定变量 code
            let password = password.to_string(); // 绑定变量 password
            async move { // 异步代码块
                accept_host( // 调用 accept_host
                    addr, // 传入或列举 addr
                    &code, // 执行语句
                    &password, // 执行语句
                    &session_id, // 执行语句
                    generation, // 传入或列举 generation
                    false, // 布尔常量值
                    Duration::from_secs(8), // 执行语句
                ) // 结束代码块
                .await // 等待异步操作完成
            } // 结束代码块
        }); // 结束代码块
        let controller = tokio::spawn({ // 绑定变量 controller
            let code = code.to_string(); // 绑定变量 code
            let password = password.to_string(); // 绑定变量 password
            async move { // 异步代码块
                connect_controller( // 调用 connect_controller
                    addr, // 传入或列举 addr
                    &code, // 执行语句
                    &password, // 执行语句
                    &session_id, // 执行语句
                    generation, // 传入或列举 generation
                    Arc::new(AtomicBool::new(false)), // 执行语句
                    Duration::from_secs(8), // 执行语句
                ) // 结束代码块
                .await // 等待异步操作完成
            } // 结束代码块
        }); // 结束代码块
        let (host, controller) = tokio::join!(host, controller); // 解构绑定变量
        (host.unwrap().unwrap(), controller.unwrap().unwrap(), task) // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn quic_noise_channel_round_trips_frames() { // 定义异步函数 quic_noise_channel_round_trips_frames
        let (_server, addr, task) = start_rendezvous().await; // 解构绑定变量
        let code = "123456789"; // 绑定变量 code
        let password = "correct horse battery"; // 绑定变量 password
        let session_id = [0x5a_u8; 32]; // 绑定变量 session_id
        let generation = 1; // 绑定变量 generation
        let host = tokio::spawn({ // 绑定变量 host
            let code = code.to_string(); // 绑定变量 code
            let password = password.to_string(); // 绑定变量 password
            async move { // 异步代码块
                accept_host( // 调用 accept_host
                    addr, // 传入或列举 addr
                    &code, // 执行语句
                    &password, // 执行语句
                    &session_id, // 执行语句
                    generation, // 传入或列举 generation
                    false, // 布尔常量值
                    Duration::from_secs(8), // 执行语句
                ) // 结束代码块
                .await // 等待异步操作完成
            } // 结束代码块
        }); // 结束代码块
        let controller = tokio::spawn({ // 绑定变量 controller
            let code = code.to_string(); // 绑定变量 code
            let password = password.to_string(); // 绑定变量 password
            async move { // 异步代码块
                connect_controller( // 调用 connect_controller
                    addr, // 传入或列举 addr
                    &code, // 执行语句
                    &password, // 执行语句
                    &session_id, // 执行语句
                    generation, // 传入或列举 generation
                    Arc::new(AtomicBool::new(false)), // 执行语句
                    Duration::from_secs(8), // 执行语句
                ) // 结束代码块
                .await // 等待异步操作完成
            } // 结束代码块
        }); // 结束代码块
        let (host, controller) = tokio::join!(host, controller); // 解构绑定变量
        let mut host = host.unwrap().unwrap(); // 声明可变变量 host
        let mut controller = controller.unwrap().unwrap(); // 声明可变变量 controller
        let message = HostMessage::P2pHeartbeat { generation, seq: 7 }; // 绑定变量 message
        host.send_message(&message).await.unwrap(); // 执行语句
        assert_eq!(controller.recv_message().await.unwrap(), message); // 断言校验结果
        controller.send_message(&message).await.unwrap(); // 执行语句
        assert_eq!(host.recv_message().await.unwrap(), message); // 断言校验结果
        let stats = host.stats(); // 绑定变量 stats
        assert!(stats.frames_sent >= 1); // 断言校验结果
        assert!(stats.frames_received >= 1); // 断言校验结果
        assert!(stats.udp_datagrams_sent >= 1); // 断言校验结果
        task.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn quic_noise_channel_carries_a_multi_datagram_frame_chunk() { // 定义异步函数 quic_noise_channel_carries_a_multi_datagram_frame_chunk
        let (mut host, mut controller, task) = connect_pair([0x6b_u8; 32], 3).await; // 解构绑定变量
        let data = vec![0xA5_u8; crate::proto::MAX_FRAME_CHUNK]; // 绑定变量 data
        let message = HostMessage::FrameChunk { // 绑定变量 message
            seq: 11, // 字段/参数 seq
            generation: 3, // 字段/参数 generation
            monitor_id: 1, // 字段/参数 monitor_id
            codec: crate::proto::Codec::Jpeg, // 字段/参数 codec
            width: 1600, // 字段/参数 width
            height: 900, // 字段/参数 height
            timestamp_ms: 1, // 字段/参数 timestamp_ms
            keyframe: true, // 字段/参数 keyframe
            total_len: data.len() as u32, // 字段/参数 total_len
            offset: 0, // 字段/参数 offset
            data, // 传入或列举 data
        }; // 结束代码块
        host.send_message(&message).await.unwrap(); // 执行语句
        assert_eq!(controller.recv_message().await.unwrap(), message); // 断言校验结果
        let stats = host.stats(); // 绑定变量 stats
        assert_eq!(stats.frames_sent, 1); // 断言校验结果
        assert!( // 断言校验结果
            stats.udp_datagrams_sent > 1, // 执行语句
            "a 60 KiB frame chunk must span multiple QUIC/UDP datagrams" // 执行语句
        ); // 执行语句
        task.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn wrong_session_id_cannot_complete_p2p_noise() { // 定义异步函数 wrong_session_id_cannot_complete_p2p_noise
        let (_server, addr, task) = start_rendezvous().await; // 解构绑定变量
        let code = "123456789"; // 绑定变量 code
        let password = "correct horse battery"; // 绑定变量 password
        let host_session = [0x01_u8; 32]; // 绑定变量 host_session
        let controller_session = [0x02_u8; 32]; // 绑定变量 controller_session
        let host = tokio::spawn({ // 绑定变量 host
            let code = code.to_string(); // 绑定变量 code
            let password = password.to_string(); // 绑定变量 password
            async move { // 异步代码块
                accept_host( // 调用 accept_host
                    addr, // 传入或列举 addr
                    &code, // 执行语句
                    &password, // 执行语句
                    &host_session, // 执行语句
                    1, // 执行语句
                    false, // 布尔常量值
                    Duration::from_secs(4), // 执行语句
                ) // 结束代码块
                .await // 等待异步操作完成
            } // 结束代码块
        }); // 结束代码块
        let controller = tokio::spawn({ // 绑定变量 controller
            let code = code.to_string(); // 绑定变量 code
            let password = password.to_string(); // 绑定变量 password
            async move { // 异步代码块
                connect_controller( // 调用 connect_controller
                    addr, // 传入或列举 addr
                    &code, // 执行语句
                    &password, // 执行语句
                    &controller_session, // 执行语句
                    1, // 执行语句
                    Arc::new(AtomicBool::new(false)), // 执行语句
                    Duration::from_secs(4), // 执行语句
                ) // 结束代码块
                .await // 等待异步操作完成
            } // 结束代码块
        }); // 结束代码块
        let (host, controller) = tokio::join!(host, controller); // 解构绑定变量
        let host = host.unwrap(); // 绑定变量 host
        let controller = controller.unwrap(); // 绑定变量 controller
        assert!(host.is_err() || controller.is_err()); // 断言校验结果
        task.abort(); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn protocol_version_matches_current_contract() { // 定义函数 protocol_version_matches_current_contract
        assert!(PROTOCOL_VERSION >= 5); // 断言校验结果
        assert_eq!(default_server(0), "127.0.0.1:8766".parse().unwrap()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn chunk_size_leaves_room_for_noise_overhead() { // 定义函数 chunk_size_leaves_room_for_noise_overhead
        assert!(crate::proto::MAX_FRAME_CHUNK + 64 < crate::proto::MAX_WIRE_PAYLOAD); // 断言校验结果
    } // 结束代码块
} // 结束代码块
