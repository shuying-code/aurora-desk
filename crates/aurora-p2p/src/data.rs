//! Authenticated QUIC data channel carried over the punched UDP socket.
//!
//! QUIC provides ordered, reliable stream delivery, retransmission, path-MTU
//! discovery and keep-alive on top of UDP. Every application message is still
//! sealed with a dedicated Noise transport session whose handshake prologue is
//! bound to a session id exchanged inside the relay's authenticated Noise
//! session. TLS certificates are intentionally not used as a trust anchor;
//! they only satisfy QUIC's TLS layer, while Noise provides authentication.

use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use anyhow::{bail, Context, Result};
use aurora_proto::{
    decode_host, encode_host, handshake_initiator_with_prologue, handshake_responder_with_prologue,
    normalize_code, HostMessage, MessageWire, ProtoError, SecureSession, MAX_WIRE_PAYLOAD,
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

use crate::{RendezvousClient, DEFAULT_P2P_PORT};

pub const DEFAULT_P2P_DATA_TIMEOUT: Duration = Duration::from_secs(12);
pub const P2P_IDLE_TIMEOUT: Duration = Duration::from_secs(5);
pub const P2P_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(1);
pub const P2P_ACK_TIMEOUT: Duration = Duration::from_secs(4);

const ALPN: &[u8] = b"aurora-p2p-data/1";
const CERT_DER: &[u8] = include_bytes!("../certs/server.der");
const KEY_DER: &[u8] = include_bytes!("../certs/server-key.der");
const NOISE_PROLOGUE_PREFIX: &[u8] = b"aurora-p2p-data/v1/";
const MAX_DATA_FRAME: usize = MAX_WIRE_PAYLOAD + 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct P2pDataStats {
    pub frames_sent: u64,
    pub frames_received: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub udp_datagrams_sent: u64,
    pub udp_datagrams_received: u64,
    pub udp_bytes_sent: u64,
    pub udp_bytes_received: u64,
    pub rtt_ms: u64,
}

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

/// A live P2P data channel. Dropping it closes the QUIC connection and its
/// endpoint; callers must treat that as a hard fallback signal.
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
            tagged(aurora_proto::WIRE_PLAIN_TAG, &plain)
        } else if plain_video {
            tagged(aurora_proto::WIRE_SEALED_TAG, &self.noise.seal(&plain)?)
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
            if *tag == aurora_proto::WIRE_PLAIN_TAG {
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
        self.send
            .write_all(&len.to_be_bytes())
            .await
            .map_err(|err| ProtoError::Protocol(format!("P2P 写长度失败: {err}")))?;
        self.send
            .write_all(&data)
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

/// Host side: rendezvous, punch, then accept one QUIC connection and run the
/// Noise responder over its first bidirectional stream.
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
    let (socket, peer) = punch_until(server, code, aurora_proto::Role::Host, deadline).await?;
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
        if incoming.remote_address() != peer {
            tracing::debug!(
                expected = %peer,
                actual = %incoming.remote_address(),
                "ignoring P2P QUIC connection from unexpected address"
            );
            continue;
        }
        let connection = timeout(remaining(deadline)?, incoming)
            .await
            .map_err(|_| anyhow::anyhow!("P2P QUIC 握手超时"))?
            .context("P2P QUIC 连接失败")?;
        if connection.remote_address() != peer {
            bail!(
                "P2P QUIC 来源地址不匹配: expected {peer}, got {}",
                connection.remote_address()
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

/// Controller side: rendezvous, punch, connect QUIC and run the Noise
/// initiator. The host's certificate is not a trust anchor; the Noise
/// handshake is bound to the relay session id and refuses stale sessions.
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
        punch_until(server, code, aurora_proto::Role::Controller, deadline).await?;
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
    role: aurora_proto::Role,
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
    client.punch(observed.peer).await?;
    let source = timeout(
        remaining(deadline)?,
        client.wait_punch(Duration::from_secs(3)),
    )
    .await
    .map_err(|_| anyhow::anyhow!("P2P 等待打洞包超时"))??;
    if source != observed.peer {
        bail!(
            "P2P 打洞来源与 rendezvous 不一致: expected {}, got {}",
            observed.peer,
            source
        );
    }
    let socket = client.into_std_socket()?;
    Ok((socket, observed.peer))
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
    // Screen frames are already split into <= 60 KiB chunks. QUIC handles
    // segmentation and path-MTU discovery internally; give the stream enough
    // room for one frame chunk plus Noise/TLS overhead.
    transport.stream_receive_window((MAX_DATA_FRAME as u64 * 4).try_into()?);
    transport.receive_window((MAX_DATA_FRAME as u64 * 16).try_into()?);
    // Keep slow paths from accepting megabytes of video before backpressure
    // reaches the host's replaceable frame slot.
    transport.send_window(MAX_DATA_FRAME as u64 * 8);
    Ok(transport)
}

/// QUIC still performs a TLS 1.3 handshake, but Aurora does not trust the
/// certificate. The inner Noise handshake authenticates both peers and binds
/// the session id; this verifier only avoids a second, unused PKI dependency.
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

pub fn default_server(port: u16) -> SocketAddr {
    SocketAddr::from((
        [127, 0, 0, 1],
        if port == 0 { DEFAULT_P2P_PORT } else { port },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RendezvousServer, ServerConfig};
    use aurora_proto::PROTOCOL_VERSION;

    async fn start_rendezvous() -> (RendezvousServer, SocketAddr, tokio::task::JoinHandle<()>) {
        let server = RendezvousServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            ServerConfig {
                max_rooms: 16,
                ..ServerConfig::default()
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
        let code = "ABC-DEF-GHJ";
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
        let code = "ABC-DEF-GHJ";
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
        let data = vec![0xA5_u8; aurora_proto::MAX_FRAME_CHUNK];
        let message = HostMessage::FrameChunk {
            seq: 11,
            generation: 3,
            monitor_id: 1,
            codec: aurora_proto::Codec::Jpeg,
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
        let code = "ABC-DEF-GHJ";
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
    fn protocol_version_is_four_and_default_server_is_loopback() {
        assert_eq!(PROTOCOL_VERSION, 5);
        assert_eq!(default_server(0), "127.0.0.1:8766".parse().unwrap());
    }

    #[test]
    fn chunk_size_leaves_room_for_noise_overhead() {
        assert!(aurora_proto::MAX_FRAME_CHUNK + 64 < MAX_WIRE_PAYLOAD);
    }
}
