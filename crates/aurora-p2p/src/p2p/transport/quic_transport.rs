//! 基于已打洞 UDP 的 QUIC + Noise 双重加密数据通道（对应 Java 工程中的 `transport` 传输层）。
//!
//! QUIC 在 UDP 之上提供有序、可靠的流式传输、重传、路径 MTU 探测与保活能力。
//! 每条应用消息仍使用独立的 Noise 传输会话加密封装，其握手 prologue 绑定到
//! 在中继已认证 Noise 会话内交换的 session id。TLS 证书有意不作为信任锚，
//! 仅用于满足 QUIC 的 TLS 层要求，真正的身份认证由 Noise 提供。

use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use anyhow::{bail, Context, Result};
use crate::proto::{
    decode_host, encode_host, handshake_initiator_with_prologue, handshake_responder_with_prologue,
    normalize_code, HostMessage, MessageWire, ProtoError, SecureSession,
};
use quinn::{
    crypto::rustls::{QuicClientConfig, QuicServerConfig},
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    },
    ClientConfig, Connection, Endpoint, EndpointConfig, RecvStream, SendStream, ServerConfig,
    TransportConfig,
};
use tokio::time::timeout;

use crate::{
    config::p2p_config::{PunchConfig, P2P_IDLE_TIMEOUT, P2P_KEEPALIVE_INTERVAL},
    model::p2p_model::P2pDataStats,
    p2p::service::PunchEngine,
    p2p::transport::RendezvousClient,
};

const ALPN: &[u8] = b"aurora-p2p-data/1";
const CERT_DER: &[u8] = include_bytes!("../../../certs/server.der");
const KEY_DER: &[u8] = include_bytes!("../../../certs/server-key.der");
const NOISE_PROLOGUE_PREFIX: &[u8] = b"aurora-p2p-data/v1/";
const MAX_DATA_FRAME: usize = crate::proto::MAX_WS_MESSAGE;

#[derive(Debug, Default)]
struct Counters {
    frames_sent: AtomicU64,
    frames_received: AtomicU64,
    bytes_sent: AtomicU64,
    bytes_received: AtomicU64,
}

impl Counters {
    fn sent(&self, bytes: usize) {
        self.frames_sent.fetch_add(1, Ordering::Relaxed);
        self.bytes_sent.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    fn received(&self, bytes: usize) {
        self.frames_received.fetch_add(1, Ordering::Relaxed);
        self.bytes_received
            .fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

/// 存活中的 P2P 数据通道。丢弃该实例会关闭 QUIC 连接及其端点；
/// 调用方必须将其视为强制回退中继的信号。
pub struct P2pSession {
    generation: u32,
    local: SocketAddr,
    remote: SocketAddr,
    connection: Connection,
    wire: DataWire,
    noise: SecureSession,
    plain_video: Arc<AtomicBool>,
    counters: Arc<Counters>,
    _endpoint: Endpoint,
}

impl std::fmt::Debug for P2pSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("P2pSession")
            .field("generation", &self.generation)
            .field("local", &self.local)
            .field("remote", &self.remote)
            .finish_non_exhaustive()
    }
}

impl P2pSession {
    pub fn generation(&self) -> u32 {
        self.generation
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    pub fn remote_addr(&self) -> SocketAddr {
        self.remote
    }

    pub fn stats(&self) -> P2pDataStats {
        let quic = self.connection.stats();
        P2pDataStats {
            frames_sent: self.counters.frames_sent.load(Ordering::Relaxed),
            frames_received: self.counters.frames_received.load(Ordering::Relaxed),
            bytes_sent: self.counters.bytes_sent.load(Ordering::Relaxed),
            bytes_received: self.counters.bytes_received.load(Ordering::Relaxed),
            udp_datagrams_sent: quic.udp_tx.datagrams,
            udp_datagrams_received: quic.udp_rx.datagrams,
            udp_bytes_sent: quic.udp_tx.bytes,
            udp_bytes_received: quic.udp_rx.bytes,
            rtt_ms: quic.path.rtt.as_millis().min(u64::MAX as u128) as u64,
        }
    }

    pub async fn send_message(&mut self, message: &HostMessage) -> Result<()> {
        let plain = encode_host(message)?;
        let plain_video = self.plain_video.load(Ordering::Relaxed);
        let payload = if plain_video && message.is_video() {
            tagged(crate::proto::WIRE_PLAIN_TAG, &plain)
        } else if plain_video {
            tagged(crate::proto::WIRE_SEALED_TAG, &self.noise.seal(&plain)?)
        } else {
            self.noise.seal(&plain)?
        };
        let len = payload.len();
        self.wire.send(payload).await?;
        self.counters.sent(len);
        Ok(())
    }

    pub async fn recv_message(&mut self) -> Result<HostMessage> {
        let payload = self.wire.recv().await?;
        let len = payload.len();
        let plain = if self.plain_video.load(Ordering::Relaxed) {
            let Some((tag, body)) = payload.split_first() else {
                bail!("P2P 消息为空");
            };
            if *tag == crate::proto::WIRE_PLAIN_TAG {
                body.to_vec()
            } else {
                self.noise
                    .open(body)
                    .map_err(|_| anyhow::anyhow!("P2P 密文校验失败"))?
            }
        } else {
            self.noise
                .open(&payload)
                .map_err(|_| anyhow::anyhow!("P2P 密文校验失败"))?
        };
        let message = decode_host(&plain)?;
        self.counters.received(len);
        Ok(message)
    }

    pub fn close(&self, reason: &str) {
        self.connection
            .close(quinn::VarInt::from_u32(0), reason.as_bytes());
    }
}

fn tagged(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 1);
    out.push(tag);
    out.extend_from_slice(body);
    out
}

struct DataWire {
    send: SendStream,
    recv: RecvStream,
}

#[async_trait::async_trait]
impl MessageWire for DataWire {
    async fn send(&mut self, data: Vec<u8>) -> Result<(), ProtoError> {
        if data.is_empty() || data.len() > MAX_DATA_FRAME {
            return Err(ProtoError::TooLarge);
        }
        let len = u32::try_from(data.len()).map_err(|_| ProtoError::TooLarge)?;
        let mut buf = Vec::with_capacity(4 + data.len());
        buf.extend_from_slice(&len.to_be_bytes());
        buf.extend_from_slice(&data);
        self.send
            .write_all(&buf)
            .await
            .map_err(|err| ProtoError::Protocol(format!("P2P 写数据失败: {err}")))?;
        Ok(())
    }

    async fn recv(&mut self) -> Result<Vec<u8>, ProtoError> {
        let mut header = [0_u8; 4];
        self.recv
            .read_exact(&mut header)
            .await
            .map_err(|err| ProtoError::Protocol(format!("P2P 读长度失败: {err}")))?;
        let len = u32::from_be_bytes(header) as usize;
        if len == 0 || len > MAX_DATA_FRAME {
            return Err(ProtoError::Protocol("P2P 帧长度无效".into()));
        }
        let mut data = vec![0_u8; len];
        self.recv
            .read_exact(&mut data)
            .await
            .map_err(|err| ProtoError::Protocol(format!("P2P 读数据失败: {err}")))?;
        Ok(data)
    }
}

/// 被控端流程：会合、打洞，然后接受一条 QUIC 连接，并在其首个双向流上运行 Noise 响应端。
pub async fn accept_host(
    server: SocketAddr,
    code: &str,
    password: &str,
    session_id: &[u8; 32],
    generation: u32,
    plain_video: bool,
    overall_timeout: Duration,
) -> Result<P2pSession> {
    let deadline = Instant::now() + overall_timeout;
    let (socket, peer) = punch_until(server, code, crate::proto::Role::Host, deadline).await?;
    let local = socket.local_addr().context("P2P local address")?;
    let runtime = quinn::default_runtime().context("QUIC runtime unavailable")?;
    let endpoint = Endpoint::new(
        EndpointConfig::default(),
        Some(server_config()?),
        socket,
        runtime,
    )
    .context("创建 P2P QUIC 服务端")?;
    let connection = loop {
        let incoming = timeout(remaining(deadline)?, endpoint.accept())
            .await
            .map_err(|_| anyhow::anyhow!("P2P QUIC 等待连接超时"))?
            .context("P2P QUIC 服务端已关闭")?;
        if incoming.remote_address().ip() != peer.ip() {
            tracing::debug!(
                expected = %peer,
                actual = %incoming.remote_address(),
                "ignoring P2P QUIC connection from unexpected IP"
            );
            continue;
        }
        let connection = timeout(remaining(deadline)?, incoming)
            .await
            .map_err(|_| anyhow::anyhow!("P2P QUIC 握手超时"))?
            .context("P2P QUIC 连接失败")?;
        if connection.remote_address().ip() != peer.ip() {
            bail!(
                "P2P QUIC 来源 IP 不匹配: expected {}, got {}",
                peer.ip(),
                connection.remote_address().ip()
            );
        }
        break connection;
    };
    let (send, recv) = timeout(remaining(deadline)?, connection.accept_bi())
        .await
        .map_err(|_| anyhow::anyhow!("P2P 等待数据流超时"))?
        .context("P2P 数据流打开失败")?;
    let mut wire = DataWire { send, recv };
    let prologue = prologue(session_id);
    let noise = timeout(
        remaining(deadline)?,
        handshake_responder_with_prologue(password, code, &prologue, &mut wire),
    )
    .await
    .map_err(|_| anyhow::anyhow!("P2P Noise 握手超时"))?
    .map_err(|err| anyhow::anyhow!("P2P Noise 握手失败: {err}"))?;
    let remote = connection.remote_address();
    Ok(P2pSession {
        generation,
        local,
        remote,
        connection,
        wire,
        noise,
        plain_video: Arc::new(AtomicBool::new(plain_video)),
        counters: Arc::new(Counters::default()),
        _endpoint: endpoint,
    })
}

/// 控制端流程：会合、打洞、建立 QUIC 连接并运行 Noise 发起端。
/// 被控端证书不作为信任锚；Noise 握手会绑定到中继会话 id 并拒绝陈旧会话。
pub async fn connect_controller(
    server: SocketAddr,
    code: &str,
    password: &str,
    session_id: &[u8; 32],
    generation: u32,
    plain_video: Arc<AtomicBool>,
    overall_timeout: Duration,
) -> Result<P2pSession> {
    let deadline = Instant::now() + overall_timeout;
    let (socket, peer) =
        punch_until(server, code, crate::proto::Role::Controller, deadline).await?;
    let local = socket.local_addr().context("P2P local address")?;
    let runtime = quinn::default_runtime().context("QUIC runtime unavailable")?;
    let mut endpoint = Endpoint::new(EndpointConfig::default(), None, socket, runtime)
        .context("创建 P2P QUIC 客户端")?;
    endpoint.set_default_client_config(client_config()?);
    let connecting = endpoint
        .connect(peer, "aurora-desk-p2p.invalid")
        .context("发起 P2P QUIC 连接")?;
    let connection = timeout(remaining(deadline)?, connecting)
        .await
        .map_err(|_| anyhow::anyhow!("P2P QUIC 连接超时"))?
        .context("P2P QUIC 连接失败")?;
    let (send, recv) = timeout(remaining(deadline)?, connection.open_bi())
        .await
        .map_err(|_| anyhow::anyhow!("P2P 打开数据流超时"))?
        .context("P2P 数据流打开失败")?;
    let mut wire = DataWire { send, recv };
    let prologue = prologue(session_id);
    let noise = timeout(
        remaining(deadline)?,
        handshake_initiator_with_prologue(password, code, &prologue, &mut wire),
    )
    .await
    .map_err(|_| anyhow::anyhow!("P2P Noise 握手超时"))?
    .map_err(|err| anyhow::anyhow!("P2P Noise 握手失败: {err}"))?;
    let remote = connection.remote_address();
    Ok(P2pSession {
        generation,
        local,
        remote,
        connection,
        wire,
        noise,
        plain_video,
        counters: Arc::new(Counters::default()),
        _endpoint: endpoint,
    })
}

async fn punch_until(
    server: SocketAddr,
    code: &str,
    role: crate::proto::Role,
    deadline: Instant,
) -> Result<(std::net::UdpSocket, SocketAddr)> {
    let normalized = normalize_code(code)?;
    let client = RendezvousClient::bind(server).await?;
    let observed = timeout(
        remaining(deadline)?,
        client.rendezvous(&normalized, role, remaining(deadline)?),
    )
    .await
    .map_err(|_| anyhow::anyhow!("P2P rendezvous 超时"))??;
    let candidates = PunchEngine::build_candidates(observed.peer, observed.peer_local);
    tracing::debug!(
        observed_peer = %observed.peer,
        peer_local = ?observed.peer_local,
        ?candidates,
        "starting multi-candidate P2P punch"
    );
    PunchEngine::punch_until_any(client, &candidates, PunchConfig::default(), deadline).await
}

fn remaining(deadline: Instant) -> Result<Duration> {
    let now = Instant::now();
    if now >= deadline {
        bail!("P2P 建连总超时");
    }
    Ok(deadline.saturating_duration_since(now))
}

fn prologue(session_id: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(NOISE_PROLOGUE_PREFIX.len() + session_id.len());
    out.extend_from_slice(NOISE_PROLOGUE_PREFIX);
    out.extend_from_slice(session_id);
    out
}

fn install_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn server_config() -> Result<ServerConfig> {
    install_crypto_provider();
    let cert = CertificateDer::from(CERT_DER.to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(KEY_DER.to_vec()));
    let mut tls = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .context("加载 P2P TLS 证书")?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let mut config = ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?));
    config.transport = Arc::new(transport_config()?);
    Ok(config)
}

fn client_config() -> Result<ClientConfig> {
    install_crypto_provider();
    let mut tls = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(SkipServerVerification::new())
        .with_no_client_auth();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let mut config = ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
    config.transport_config(Arc::new(transport_config()?));
    Ok(config)
}

fn transport_config() -> Result<TransportConfig> {
    let mut transport = TransportConfig::default();
    transport.max_idle_timeout(Some(
        P2P_IDLE_TIMEOUT
            .try_into()
            .context("invalid P2P idle timeout")?,
    ));
    transport.keep_alive_interval(Some(P2P_KEEPALIVE_INTERVAL));
    // 调大接收窗口以容纳 4K/8K 关键帧突发分片，避免 QUIC 流控阻塞导致卡顿。
    transport.stream_receive_window((16 * 1024 * 1024_u64).try_into()?);
    transport.receive_window((32 * 1024 * 1024_u64).try_into()?);
    transport.send_window(16 * 1024 * 1024);
    transport.datagram_send_buffer_size(4 * 1024 * 1024);
    transport.initial_rtt(Duration::from_millis(20));
    Ok(transport)
}

/// QUIC 仍会执行 TLS 1.3 握手，但 Aurora 不信任该证书。
/// 内层 Noise 握手负责双向认证并绑定会话 id；此校验器仅用于避免引入另一套
/// 无实际用途的 PKI 依赖。
#[derive(Debug)]
struct SkipServerVerification(Arc<rustls::crypto::CryptoProvider>);

impl SkipServerVerification {
    fn new() -> Arc<Self> {
        Arc::new(Self(Arc::new(rustls::crypto::ring::default_provider())))
    }
}

impl rustls::client::danger::ServerCertVerifier for SkipServerVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::p2p_config::{default_server, ServerConfig as RendezvousServerConfig}, p2p::transport::RendezvousServer};
    use crate::proto::PROTOCOL_VERSION;

    async fn start_rendezvous() -> (RendezvousServer, SocketAddr, tokio::task::JoinHandle<()>) {
        let server = RendezvousServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            RendezvousServerConfig {
                max_rooms: 16,
                ..RendezvousServerConfig::default()
            },
        )
        .await
        .unwrap();
        let addr = server.local_addr().unwrap();
        let handle = server.clone();
        let task = tokio::spawn(async move {
            let _ = handle.run().await;
        });
        (server, addr, task)
    }

    async fn connect_pair(
        session_id: [u8; 32],
        generation: u32,
    ) -> (P2pSession, P2pSession, tokio::task::JoinHandle<()>) {
        let (_server, addr, task) = start_rendezvous().await;
        let code = "123456789";
        let password = "correct horse battery";
        let host = tokio::spawn({
            let code = code.to_string();
            let password = password.to_string();
            async move {
                accept_host(
                    addr,
                    &code,
                    &password,
                    &session_id,
                    generation,
                    false,
                    Duration::from_secs(8),
                )
                .await
            }
        });
        let controller = tokio::spawn({
            let code = code.to_string();
            let password = password.to_string();
            async move {
                connect_controller(
                    addr,
                    &code,
                    &password,
                    &session_id,
                    generation,
                    Arc::new(AtomicBool::new(false)),
                    Duration::from_secs(8),
                )
                .await
            }
        });
        let (host, controller) = tokio::join!(host, controller);
        (host.unwrap().unwrap(), controller.unwrap().unwrap(), task)
    }

    #[tokio::test]
    async fn quic_noise_channel_round_trips_frames() {
        let (_server, addr, task) = start_rendezvous().await;
        let code = "123456789";
        let password = "correct horse battery";
        let session_id = [0x5a_u8; 32];
        let generation = 1;
        let host = tokio::spawn({
            let code = code.to_string();
            let password = password.to_string();
            async move {
                accept_host(
                    addr,
                    &code,
                    &password,
                    &session_id,
                    generation,
                    false,
                    Duration::from_secs(8),
                )
                .await
            }
        });
        let controller = tokio::spawn({
            let code = code.to_string();
            let password = password.to_string();
            async move {
                connect_controller(
                    addr,
                    &code,
                    &password,
                    &session_id,
                    generation,
                    Arc::new(AtomicBool::new(false)),
                    Duration::from_secs(8),
                )
                .await
            }
        });
        let (host, controller) = tokio::join!(host, controller);
        let mut host = host.unwrap().unwrap();
        let mut controller = controller.unwrap().unwrap();
        let message = HostMessage::P2pHeartbeat { generation, seq: 7 };
        host.send_message(&message).await.unwrap();
        assert_eq!(controller.recv_message().await.unwrap(), message);
        controller.send_message(&message).await.unwrap();
        assert_eq!(host.recv_message().await.unwrap(), message);
        let stats = host.stats();
        assert!(stats.frames_sent >= 1);
        assert!(stats.frames_received >= 1);
        assert!(stats.udp_datagrams_sent >= 1);
        task.abort();
    }

    #[tokio::test]
    async fn quic_noise_channel_carries_a_multi_datagram_frame_chunk() {
        let (mut host, mut controller, task) = connect_pair([0x6b_u8; 32], 3).await;
        let data = vec![0xA5_u8; crate::proto::MAX_FRAME_CHUNK];
        let message = HostMessage::FrameChunk {
            seq: 11,
            generation: 3,
            monitor_id: 1,
            codec: crate::proto::Codec::Jpeg,
            width: 1600,
            height: 900,
            timestamp_ms: 1,
            keyframe: true,
            total_len: data.len() as u32,
            offset: 0,
            data,
        };
        host.send_message(&message).await.unwrap();
        assert_eq!(controller.recv_message().await.unwrap(), message);
        let stats = host.stats();
        assert_eq!(stats.frames_sent, 1);
        assert!(
            stats.udp_datagrams_sent > 1,
            "a 60 KiB frame chunk must span multiple QUIC/UDP datagrams"
        );
        task.abort();
    }

    #[tokio::test]
    async fn wrong_session_id_cannot_complete_p2p_noise() {
        let (_server, addr, task) = start_rendezvous().await;
        let code = "123456789";
        let password = "correct horse battery";
        let host_session = [0x01_u8; 32];
        let controller_session = [0x02_u8; 32];
        let host = tokio::spawn({
            let code = code.to_string();
            let password = password.to_string();
            async move {
                accept_host(
                    addr,
                    &code,
                    &password,
                    &host_session,
                    1,
                    false,
                    Duration::from_secs(4),
                )
                .await
            }
        });
        let controller = tokio::spawn({
            let code = code.to_string();
            let password = password.to_string();
            async move {
                connect_controller(
                    addr,
                    &code,
                    &password,
                    &controller_session,
                    1,
                    Arc::new(AtomicBool::new(false)),
                    Duration::from_secs(4),
                )
                .await
            }
        });
        let (host, controller) = tokio::join!(host, controller);
        let host = host.unwrap();
        let controller = controller.unwrap();
        assert!(host.is_err() || controller.is_err());
        task.abort();
    }

    #[test]
    fn protocol_version_matches_current_contract() {
        assert!(PROTOCOL_VERSION >= 5);
        assert_eq!(default_server(0), "127.0.0.1:8766".parse().unwrap());
    }

    #[test]
    fn chunk_size_leaves_room_for_noise_overhead() {
        assert!(crate::proto::MAX_FRAME_CHUNK + 64 < crate::proto::MAX_WIRE_PAYLOAD);
    }
}
