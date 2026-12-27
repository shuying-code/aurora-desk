//! 加密握手与身份密钥派生模块（对应 Java 工程中的 protocol.crypto）。
//!
//! 负责会话码与密码的生成/归一化校验、Argon2id PSK 派生、Noise_XXpsk3 握手状态机
//! 以及传输层 AEAD 加密会话 [SecureSession]，同时承载原协议模块全部单元测试。

use std::fmt;

use argon2::{Algorithm, Argon2, Params, Version};
use sha2::{Digest, Sha256};
use snow::{Builder, HandshakeState, TransportState};
use zeroize::Zeroizing;

use crate::config::protocol_config::{
    ARGON2_ITERATIONS, ARGON2_LANES, ARGON2_MEMORY_KIB, CODE_ALPHABET, MAX_WIRE_PAYLOAD,
    NOISE_PARAMS, PASSWORD_ALPHABET, PASSWORD_LEN,
    SESSION_CODE_LEN,
};
use crate::model::error::ProtoError;
use crate::protocol::codec::MessageWire;

pub fn generate_session_code() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let mut raw = String::with_capacity(12);
    for _ in 0..SESSION_CODE_LEN {
        let idx = rng.gen_range(0..CODE_ALPHABET.len());
        raw.push(CODE_ALPHABET[idx] as char);
    }
    raw
}

pub fn generate_password() -> String {
    use rand::{seq::SliceRandom, Rng};
    let mut rng = rand::thread_rng();
    let lower: Vec<u8> = PASSWORD_ALPHABET
        .iter()
        .copied()
        .filter(|b| b.is_ascii_lowercase())
        .collect();
    let upper: Vec<u8> = PASSWORD_ALPHABET
        .iter()
        .copied()
        .filter(|b| b.is_ascii_uppercase())
        .collect();
    let digits: Vec<u8> = PASSWORD_ALPHABET
        .iter()
        .copied()
        .filter(|b| b.is_ascii_digit())
        .collect();
    let mut chars = Vec::with_capacity(PASSWORD_LEN);
    chars.push(lower[rng.gen_range(0..lower.len())]);
    chars.push(upper[rng.gen_range(0..upper.len())]);
    chars.push(digits[rng.gen_range(0..digits.len())]);
    while chars.len() < PASSWORD_LEN {
        chars.push(PASSWORD_ALPHABET[rng.gen_range(0..PASSWORD_ALPHABET.len())]);
    }
    chars.shuffle(&mut rng);
    chars.into_iter().map(char::from).collect()
}

pub fn normalize_code(input: &str) -> Result<String, ProtoError> {
    let clean: String = input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase();
    if clean.len() != SESSION_CODE_LEN || !clean.bytes().all(|b| CODE_ALPHABET.contains(&b)) {
        return Err(ProtoError::InvalidCode);
    }
    Ok(clean)
}

pub fn validate_password(_password: &str) -> Result<(), ProtoError> {
    Ok(())
}

/// 根据明文密码和房间号派生 32 字节 Noise PSK。
/// 公开盐值是房间号经域分离后的哈希，绝不直接使用房间号本身。
pub fn derive_psk(password: &str, code: &str) -> Result<Zeroizing<[u8; 32]>, ProtoError> {
    validate_password(password)?;
    let code = normalize_code(code)?;
    let params = Params::new(ARGON2_MEMORY_KIB, ARGON2_ITERATIONS, ARGON2_LANES, Some(32))
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = Zeroizing::new([0_u8; 32]);
    let digest = Sha256::digest(format!("aurora-desk/psk-salt/v1/{code}").as_bytes());
    let salt = &digest[..16];
    argon
        .hash_password_into(password.as_bytes(), salt, out.as_mut())
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;
    Ok(out)
}

pub fn room_id_for_code(code: &str) -> Result<[u8; 16], ProtoError> {
    let normalized = normalize_code(code)?;
    let digest = Sha256::digest(format!("aurora-room/{normalized}").as_bytes());
    let mut id = [0_u8; 16];
    id.copy_from_slice(&digest[..16]);
    Ok(id)
}

/// 将 P2P 数据通道绑定到单个已认证的中继会话。两个令牌均在中继 Noise 会话内
/// 交换；没有密码的攻击者无法使双方在此值上达成一致。
pub fn derive_p2p_session_id(
    code: &str,
    client_token: &[u8; 32],
    host_token: &[u8; 32],
) -> Result<[u8; 32], ProtoError> {
    let normalized = normalize_code(code)?;
    let mut hasher = Sha256::new();
    hasher.update(b"aurora-desk/p2p-session/v1");
    hasher.update(normalized.as_bytes());
    hasher.update(client_token);
    hasher.update(host_token);
    let digest = hasher.finalize();
    let mut session_id = [0_u8; 32];
    session_id.copy_from_slice(&digest);
    Ok(session_id)
}

pub struct SecureSession {
    transport: TransportState,
}

impl fmt::Debug for SecureSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecureSession(<noise transport>)")
    }
}

impl SecureSession {
    pub fn new(transport: TransportState) -> Self {
        Self { transport }
    }

    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, ProtoError> {
        if plaintext.len() > MAX_WIRE_PAYLOAD {
            return Err(ProtoError::TooLarge);
        }
        let mut out = vec![0_u8; plaintext.len() + 16 + 64];
        let len = self
            .transport
            .write_message(plaintext, &mut out)
            .map_err(|err| ProtoError::Crypto(err.to_string()))?;
        out.truncate(len);
        Ok(out)
    }

    pub fn open(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, ProtoError> {
        // Noise 传输消息在链路上限制为 65,535 字节（含 16 字节 AEAD 标签）。
        // 在为明文缓冲区分配内存之前先拒绝超大的中继载荷。
        if ciphertext.len() < 16 || ciphertext.len() > MAX_WIRE_PAYLOAD + 16 {
            return Err(ProtoError::TooLarge);
        }
        let mut out = vec![0_u8; ciphertext.len().saturating_sub(16)];
        let len = self
            .transport
            .read_message(ciphertext, &mut out)
            .map_err(|err| ProtoError::Crypto(err.to_string()))?;
        out.truncate(len);
        Ok(out)
    }
}

/// 供浏览器/WASM 客户端使用的同步 Noise 发起端。
///
/// 该实现有意与 [`handshake_initiator_with_prologue`] 保持完全一致：
/// 相同的参数字符串、相同的位于位置 3 的 Argon2id 派生 PSK 以及相同的 prologue 绑定。
pub struct NoiseInitiator {
    noise: HandshakeState,
}

impl fmt::Debug for NoiseInitiator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NoiseInitiator(<noise handshake>)")
    }
}

impl NoiseInitiator {
    pub fn start(
        password: &str,
        code: &str,
        prologue: &[u8],
    ) -> Result<(Self, Vec<u8>), ProtoError> {
        let psk = derive_psk(password, code)?;
        let params = NOISE_PARAMS
            .parse()
            .map_err(|err: snow::Error| ProtoError::Crypto(err.to_string()))?;
        let builder = Builder::new(params)
            .prologue(prologue)
            .map_err(|err: snow::Error| ProtoError::Crypto(err.to_string()))?;
        let keypair = builder
            .generate_keypair()
            .map_err(|err| ProtoError::Crypto(err.to_string()))?;
        let mut noise = builder
            .local_private_key(&keypair.private)
            .map_err(|err| ProtoError::Crypto(err.to_string()))?
            .psk(3, &psk)
            .map_err(|err| ProtoError::Crypto(err.to_string()))?
            .build_initiator()
            .map_err(|err| ProtoError::Crypto(err.to_string()))?;
        let mut buf = vec![0_u8; 4096];
        let len = noise
            .write_message(&[], &mut buf)
            .map_err(|err| ProtoError::Crypto(err.to_string()))?;
        Ok((Self { noise }, buf[..len].to_vec()))
    }

    /// 消费响应端的第二条握手消息，返回发起端的第三条消息以及就绪的传输会话。
    pub fn finish(mut self, msg2: &[u8]) -> Result<(SecureSession, Vec<u8>), ProtoError> {
        let mut buf = vec![0_u8; 4096];
        self.noise
            .read_message(msg2, &mut buf)
            .map_err(|err| ProtoError::Crypto(err.to_string()))?;
        let len = self
            .noise
            .write_message(&[], &mut buf)
            .map_err(|err| ProtoError::Crypto(err.to_string()))?;
        let msg3 = buf[..len].to_vec();
        let transport = self
            .noise
            .into_transport_mode()
            .map_err(|err| ProtoError::Crypto(err.to_string()))?;
        Ok((SecureSession::new(transport), msg3))
    }
}


/// 控制端作为发起端，负责发送第 1 条消息。
pub async fn handshake_initiator<W: MessageWire>(
    password: &str,
    code: &str,
    wire: &mut W,
) -> Result<SecureSession, ProtoError> {
    handshake_initiator_with_prologue(password, code, &[], wire).await
}

/// 与 [`handshake_initiator`] 相同，但会将应用层 prologue 绑定到 Noise 握手哈希中。
/// P2P 数据通道使用此机制绑定到特定的已认证中继会话。
pub async fn handshake_initiator_with_prologue<W: MessageWire>(
    password: &str,
    code: &str,
    prologue: &[u8],
    wire: &mut W,
) -> Result<SecureSession, ProtoError> {
    let (initiator, msg1) = NoiseInitiator::start(password, code, prologue)?;
    wire.send(msg1).await?;
    let reply = wire.recv().await?;
    let (session, msg3) = initiator.finish(&reply)?;
    wire.send(msg3).await?;
    Ok(session)
}

pub async fn handshake_responder<W: MessageWire>(
    password: &str,
    code: &str,
    wire: &mut W,
) -> Result<SecureSession, ProtoError> {
    handshake_responder_with_prologue(password, code, &[], wire).await
}

/// [`handshake_initiator_with_prologue`] 对应的响应端实现。
pub async fn handshake_responder_with_prologue<W: MessageWire>(
    password: &str,
    code: &str,
    prologue: &[u8],
    wire: &mut W,
) -> Result<SecureSession, ProtoError> {
    let psk = derive_psk(password, code)?;
    let params = NOISE_PARAMS
        .parse()
        .map_err(|err: snow::Error| ProtoError::Crypto(err.to_string()))?;
    let builder = Builder::new(params)
        .prologue(prologue)
        .map_err(|err: snow::Error| ProtoError::Crypto(err.to_string()))?;
    let keypair = builder
        .generate_keypair()
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;
    let mut noise = builder
        .local_private_key(&keypair.private)
        .map_err(|err| ProtoError::Crypto(err.to_string()))?
        .psk(3, &psk)
        .map_err(|err| ProtoError::Crypto(err.to_string()))?
        .build_responder()
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;

    let mut buf = vec![0_u8; 4096];
    let first = wire.recv().await?;
    noise
        .read_message(&first, &mut buf)
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;
    let len = noise
        .write_message(&[], &mut buf)
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;
    wire.send(buf[..len].to_vec()).await?;
    let third = wire.recv().await?;
    // 第三条消息的载荷使用基于 PSK 派生的密钥进行认证，因此此处的解密失败
    // 意味着对端使用了错误密码（或刻意篡改了握手记录）。将其单独报告为
    // AuthFailed，以便被控端执行按房间维度的锁定策略。
    noise
        .read_message(&third, &mut buf)
        .map_err(|err| match err {
            snow::Error::Decrypt => ProtoError::AuthFailed,
            other => ProtoError::Crypto(other.to_string()),
        })?;
    let transport = noise
        .into_transport_mode()
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;
    Ok(SecureSession::new(transport))
}


#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use crate::config::protocol_config::*;
    use crate::model::error::ProtoError;
    use crate::model::protocol_dto::*;
    use crate::protocol::codec::*;
        use std::time::Duration;
    use tokio::sync::mpsc;

    struct MemoryWire {
        tx: mpsc::UnboundedSender<Vec<u8>>,
        rx: mpsc::UnboundedReceiver<Vec<u8>>,
    }

    #[async_trait]
    impl MessageWire for MemoryWire {
        async fn send(&mut self, data: Vec<u8>) -> Result<(), ProtoError> {
            self.tx.send(data).map_err(|_| {
                ProtoError::Io(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "peer gone",
                ))
            })
        }

        async fn recv(&mut self) -> Result<Vec<u8>, ProtoError> {
            self.rx.recv().await.ok_or_else(|| {
                ProtoError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "peer gone",
                ))
            })
        }
    }

    #[test]
    fn session_codes_are_normalized_and_validated() {
        let code = generate_session_code();
        assert_eq!(code.len(), 9);
        let normalized = normalize_code(&code.to_lowercase()).unwrap();
        assert_eq!(normalized, code);
        assert_eq!(normalize_code(&code).unwrap(), code);
        assert!(normalize_code("ABC").is_err());
        assert!(normalize_code("00-000-000").is_err());
        assert!(normalize_code("ABC-DEF-GHI").is_err());
    }

    #[test]
    fn generated_passwords_have_expected_entropy_shape() {
        let password = generate_password();
        assert_eq!(password.len(), PASSWORD_LEN);
        assert!(password.chars().any(|c| c.is_ascii_lowercase()));
        assert!(password.chars().any(|c| c.is_ascii_uppercase()));
        assert!(password.chars().any(|c| c.is_ascii_digit()));
        assert!(validate_password(&password).is_ok());
        assert!(validate_password("").is_ok());
        assert!(validate_password("short").is_ok());
        assert!(validate_password("123456789012").is_ok());
        assert!(validate_password("aaaaaaaaaaaa").is_ok());
        assert!(validate_password("correct horse battery").is_ok());
        assert_ne!(generate_password(), generate_password());
    }

    #[test]
    fn password_derivation_is_stable_and_salt_bound() {
        let first = derive_psk("correct horse battery", "123456789").unwrap();
        let second = derive_psk("correct horse battery", "123456789").unwrap();
        let other = derive_psk("correct horse battery!", "123456789").unwrap();
        let other_room = derive_psk("correct horse battery", "123456780").unwrap();
        let empty = derive_psk("", "123456789").unwrap();
        assert_eq!(first.as_ref(), second.as_ref());
        assert_ne!(first.as_ref(), other.as_ref());
        assert_ne!(first.as_ref(), other_room.as_ref());
        assert_ne!(empty.as_ref(), first.as_ref());
    }

    #[test]
    fn safe_file_names_reject_traversal_and_reserved_names() {
        assert_eq!(safe_file_name("report.pdf").unwrap(), "report.pdf");
        assert!(safe_file_name("../escape.txt").is_err());
        assert!(safe_file_name("..\\escape.txt").is_err());
        assert!(safe_file_name("/etc/passwd").is_err());
        assert!(safe_file_name("CON.txt").is_err());
        assert!(safe_file_name("bad\0name").is_err());
        assert_eq!(safe_file_name("a:b?.txt").unwrap(), "a_b_.txt");
        assert_eq!(safe_file_name("trailing. ").unwrap(), "trailing");
        assert!(safe_file_name("..").is_err());
        assert!(safe_file_name("...").is_err());
        assert_eq!(safe_file_name("foo.").unwrap(), "foo");
        assert_eq!(safe_file_name("foo ").unwrap(), "foo");
        assert!(safe_file_name("con.txt").is_err());
        assert!(safe_file_name("CON").is_err());
    }

    #[test]
    fn destination_never_escapes_directory() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("photo.png");
        std::fs::write(&existing, b"x").unwrap();
        let next = safe_destination(dir.path(), "photo.png").unwrap();
        assert_eq!(next, dir.path().join("photo (1).png"));
        assert!(next.starts_with(dir.path()));
        assert!(safe_destination(dir.path(), "../oops").is_err());
    }

    #[test]
    fn relay_payloads_are_explicitly_opaque() {
        let msg = RelayClientMessage::Payload {
            data: vec![1, 2, 3],
        };
        let text = serde_json::to_string(&msg).unwrap();
        assert!(text.contains("\"type\":\"payload\""));
        assert!(!text.contains("password"));
        assert!(text.contains("\"data\":\"AQID\""));
    }

    #[test]
    fn relay_error_frames_are_valid_json_without_duplicate_keys() {
        let frames = [
            RelayServerMessage::Error {
                error: RelayError::RoomFull,
            },
            RelayServerMessage::Error {
                error: RelayError::Protocol("bad frame".into()),
            },
            RelayServerMessage::Created {
                code: "ABC-DEF-GHJ".into(),
                expires_in_secs: 60,
            },
            RelayServerMessage::Pong,
        ];
        for frame in frames {
            let text = serde_json::to_string(&frame).unwrap();
            assert_eq!(text.matches("\"type\"").count(), 1, "{text}");
            let decoded: RelayServerMessage = serde_json::from_str(&text).unwrap();
            assert_eq!(decoded, frame);
        }
        assert_eq!(
            serde_json::to_value(RelayServerMessage::Error {
                error: RelayError::RoomFull
            })
            .unwrap(),
            serde_json::json!({"type": "error", "error": "room_full"})
        );
        assert_eq!(
            serde_json::to_value(RelayServerMessage::Error {
                error: RelayError::Protocol("bad frame".into())
            })
            .unwrap(),
            serde_json::json!({"type": "error", "error": {"protocol": "bad frame"}})
        );
    }

    #[test]
    fn code_room_ids_are_stable_and_distinct() {
        let a = room_id_for_code("123456789").unwrap();
        let b = room_id_for_code("123 456 789").unwrap();
        let c = room_id_for_code("123456780").unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn control_messages_round_trip() {
        let original = ControlMessage::PointerMove {
            monitor_id: 2,
            x: 0.25,
            y: 0.75,
        };
        let bytes = encode_control(&original).unwrap();
        assert_eq!(decode_control(&bytes).unwrap(), original);
    }

    #[test]
    fn file_digest_messages_round_trip() {
        let control = ControlMessage::FileDigest {
            transfer_id: 7,
            sha256: [0x42; 32],
        };
        let bytes = encode_control(&control).unwrap();
        assert_eq!(decode_control(&bytes).unwrap(), control);

        let host = HostMessage::FileDigest {
            transfer_id: 8,
            sha256: [0x24; 32],
        };
        let bytes = encode_host(&host).unwrap();
        assert_eq!(decode_host(&bytes).unwrap(), host);
    }

    #[test]
    fn secure_desktop_round_trips_interactive_flag() {
        let host = HostMessage::SecureDesktop {
            active: true,
            interactive: true,
            reason: "lock screen helper ready".into(),
        };
        let bytes = encode_host(&host).unwrap();
        assert_eq!(decode_host(&bytes).unwrap(), host);
    }

    #[test]
    fn oversized_control_message_is_rejected() {
        let message = ControlMessage::ClipboardText {
            text: "x".repeat(MAX_CONTROL_MESSAGE + 32),
        };
        assert!(matches!(
            encode_control(&message),
            Err(ProtoError::TooLarge)
        ));
    }

    #[test]
    fn maximum_file_chunk_fits_control_and_wire_limits() {
        let message = ControlMessage::FileChunk {
            transfer_id: 1,
            offset: 0,
            data: vec![0x5A; MAX_FILE_CHUNK],
        };
        let encoded = encode_control(&message).unwrap();
        assert!(encoded.len() <= MAX_CONTROL_MESSAGE);
        assert!(encoded.len() + 16 <= MAX_WIRE_PAYLOAD);
        assert_eq!(decode_control(&encoded).unwrap(), message);
    }

    #[tokio::test]
    async fn matching_passwords_complete_a_handshake() {
        let (a_tx, a_rx) = mpsc::unbounded_channel();
        let (b_tx, b_rx) = mpsc::unbounded_channel();
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx };
        let mut host = MemoryWire { tx: b_tx, rx: a_rx };
        let (controller_session, host_session) = tokio::join!(
            handshake_initiator("correct horse battery", "123456789", &mut controller),
            handshake_responder("correct horse battery", "123456789", &mut host)
        );
        let mut controller_session = controller_session.unwrap();
        let mut host_session = host_session.unwrap();
        let sealed = controller_session.seal(b"hello aurora").unwrap();
        assert_ne!(&sealed, b"hello aurora");
        assert_eq!(host_session.open(&sealed).unwrap(), b"hello aurora");
    }

    #[tokio::test]
    async fn empty_passwords_complete_a_handshake() {
        let (a_tx, a_rx) = mpsc::unbounded_channel();
        let (b_tx, b_rx) = mpsc::unbounded_channel();
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx };
        let mut host = MemoryWire { tx: b_tx, rx: a_rx };
        let (controller_session, host_session) = tokio::join!(
            handshake_initiator("", "123456789", &mut controller),
            handshake_responder("", "123456789", &mut host)
        );
        let mut controller_session = controller_session.unwrap();
        let mut host_session = host_session.unwrap();
        let sealed = controller_session.seal(b"hello empty").unwrap();
        assert_eq!(host_session.open(&sealed).unwrap(), b"hello empty");
    }

    #[tokio::test]
    async fn wrong_password_fails_the_handshake() {
        let (a_tx, a_rx) = mpsc::unbounded_channel();
        let (b_tx, b_rx) = mpsc::unbounded_channel();
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx };
        let mut host = MemoryWire { tx: b_tx, rx: a_rx };
        let (controller_result, host_result) = tokio::join!(
            handshake_initiator("wrong password", "123456789", &mut controller),
            handshake_responder("correct horse battery", "123456789", &mut host)
        );
        assert!(controller_result.is_err() || host_result.is_err());
    }

    #[tokio::test]
    async fn wrong_password_is_reported_to_the_host_as_auth_failed() {
        let (a_tx, a_rx) = mpsc::unbounded_channel();
        let (b_tx, b_rx) = mpsc::unbounded_channel();
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx };
        let mut host = MemoryWire { tx: b_tx, rx: a_rx };
        // XXpsk3 的发起端半程不包含绑定 PSK 的载荷，
        // 因此密码错误仅在响应端可见。
        let (_, host_result) = tokio::join!(
            handshake_initiator("wrong password", "123456789", &mut controller),
            handshake_responder("correct horse battery", "123456789", &mut host)
        );
        assert!(matches!(host_result, Err(ProtoError::AuthFailed)));
    }

    #[test]
    fn clipboard_image_chunks_round_trip_through_the_assembler() {
        let mut png = vec![0_u8; 8];
        png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend((0..250_000_u32).map(|byte| (byte % 251) as u8));
        let total_len = png.len() as u32;
        let chunks = image_chunks(&png).unwrap();
        assert!(chunks.len() > 1);
        assert!(chunks
            .iter()
            .all(|(_, chunk)| !chunk.is_empty() && chunk.len() <= CLIPBOARD_IMAGE_CHUNK));

        let chunk_count = chunks.len();
        let mut assembler = ClipboardImageAssembler::new();
        let mut completed = None;
        for (index, (offset, chunk)) in chunks.into_iter().enumerate() {
            let result = assembler.push(640, 480, total_len, offset, chunk, index as u64);
            assert!(result.is_ok());
            if index + 1 < chunk_count {
                assert!(result.unwrap().is_none());
            } else {
                completed = result.unwrap();
            }
        }
        let image = completed.expect("final chunk completes the image");
        assert_eq!(image.width, 640);
        assert_eq!(image.height, 480);
        assert_eq!(image.png, png);
    }

    #[test]
    fn clipboard_image_assembler_enforces_bounds_and_order() {
        let mut assembler = ClipboardImageAssembler::new();
        assert!(matches!(
            assembler.push(0, 10, 10, 0, vec![1; 10], 0),
            Err(ProtoError::Protocol(_))
        ));
        assert!(matches!(
            assembler.push(70000, 70000, 10, 0, vec![1; 10], 0),
            Err(ProtoError::Protocol(_))
        ));
        assert!(matches!(
            assembler.push(
                10,
                10,
                (MAX_IMAGE_CLIPBOARD + 1024) as u32,
                0,
                vec![1; 10],
                0
            ),
            Err(ProtoError::TooLarge)
        ));
        assert!(matches!(
            assembler.push(10, 10, 20, 0, vec![1; CLIPBOARD_IMAGE_CHUNK + 1], 0),
            Err(ProtoError::TooLarge)
        ));
        assembler.push(10, 10, 30, 0, vec![1; 10], 0).unwrap();
        assert!(matches!(
            assembler.push(10, 10, 30, 10, vec![2; 10], 0),
            Ok(None)
        ));
        assert!(matches!(
            assembler.push(10, 10, 30, 5, vec![3; 10], 0),
            Err(ProtoError::Protocol(_))
        ));
    }

    #[test]
    fn clipboard_image_assembler_completion_requires_a_png_signature() {
        let mut assembler = ClipboardImageAssembler::new();
        assert!(assembler.push(4, 4, 8, 0, b"notapng!".to_vec(), 0).is_err());
        let mut png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        png.resize(8, 0);
        let len = png.len() as u32;
        assert!(assembler.push(4, 4, len, 0, png, 0).unwrap().is_some());
    }

    #[test]
    fn clipboard_image_assembler_sweeps_stale_transfers() {
        let mut assembler = ClipboardImageAssembler::new();
        let mut png = b"\x89PNG\r\n\x1a\nabc".to_vec();
        png.resize(12, 0);
        assembler
            .push(2, 2, png.len() as u32, 0, png[..6].to_vec(), 5_000)
            .unwrap();
        assembler.sweep(5_000 + CLIPBOARD_IMAGE_TIMEOUT_MS + 1);
        assert!(assembler
            .push(2, 2, png.len() as u32, 0, png[..4].to_vec(), 20_000)
            .unwrap()
            .is_none());
    }

    #[test]
    fn image_chunks_reject_payloads_outside_the_cap() {
        assert!(matches!(image_chunks(&[]), Err(ProtoError::TooLarge)));
        assert!(matches!(
            image_chunks(&vec![0; MAX_IMAGE_CLIPBOARD + 1]),
            Err(ProtoError::TooLarge)
        ));
    }

    #[test]
    fn frame_assembler_reassembles_chunks_and_rejects_bad_offsets() {
        let mut assembler = FrameAssembler::new();
        let chunk = |offset: u32, data: &[u8]| HostMessage::FrameChunk {
            seq: 7,
            generation: 0,
            monitor_id: 1,
            codec: Codec::Jpeg,
            width: 1280,
            height: 720,
            timestamp_ms: 42,
            keyframe: true,
            total_len: 6,
            offset,
            data: data.to_vec(),
        };
        assert!(assembler.push(chunk(0, b"abc"), 100).unwrap().is_none());
        assert!(assembler.push(chunk(1, b"def"), 100).is_err());
        let frame = assembler.push(chunk(3, b"def"), 100).unwrap().unwrap();
        assert_eq!(frame.data, b"abcdef");
        assert_eq!(frame.width, 1280);
        assert!(assembler.push(chunk(0, b"zzzzzzz"), 101).is_err());
    }

    #[test]
    fn frame_assembler_accepts_large_single_chunk_plain_frame() {
        let mut assembler = FrameAssembler::new();
        let payload = vec![0x5Au8; 200 * 1024];
        let message = HostMessage::FrameChunk {
            seq: 1,
            generation: 0,
            monitor_id: 1,
            codec: Codec::H264,
            width: 3840,
            height: 2160,
            timestamp_ms: 42,
            keyframe: true,
            total_len: payload.len() as u32,
            offset: 0,
            data: payload.clone(),
        };
        let frame = assembler.push(message, 100).unwrap().unwrap();
        assert_eq!(frame.data, payload);
        assert!(frame.is_full_frame());
    }

    #[test]
    fn frame_assembler_reassembles_partial_rect_updates() {
        let mut assembler = FrameAssembler::new();
        let rect = |offset: u32, data: &[u8]| HostMessage::FrameRect {
            seq: 11,
            generation: 0,
            monitor_id: 1,
            codec: Codec::Jpeg,
            frame_width: 1280,
            frame_height: 720,
            x: 320,
            y: 240,
            width: 128,
            height: 128,
            timestamp_ms: 43,
            keyframe: false,
            total_len: 6,
            offset,
            data: data.to_vec(),
        };
        assert!(assembler.push(rect(0, b"abc"), 100).unwrap().is_none());
        let frame = assembler.push(rect(3, b"def"), 100).unwrap().unwrap();
        assert_eq!(frame.data, b"abcdef");
        assert_eq!(frame.width, 128);
        assert_eq!(frame.height, 128);
        let info = frame.rect.expect("partial update carries rect info");
        assert_eq!(info.frame_width, 1280);
        assert_eq!(info.frame_height, 720);
        assert_eq!(
            (info.x, info.y, info.width, info.height),
            (320, 240, 128, 128)
        );
        assert!(!frame.is_full_frame());
    }

    #[test]
    fn frame_assembler_rejects_rect_payloads_outside_the_canvas() {
        let mut assembler = FrameAssembler::new();
        for (x, y, width, height) in [
            (1280, 0, 64, 64),
            (0, 720, 64, 64),
            (1260, 660, 64, 64),
            (0, 0, 0, 64),
            (0, 0, 64, 0),
        ] {
            let message = HostMessage::FrameRect {
                seq: 5,
                generation: 0,
                monitor_id: 0,
                codec: Codec::Jpeg,
                frame_width: 1280,
                frame_height: 720,
                x,
                y,
                width,
                height,
                timestamp_ms: 0,
                keyframe: false,
                total_len: 2,
                offset: 0,
                data: vec![0],
            };
            assert!(
                assembler.push(message, 0).is_err(),
                "rect {x},{y} {width}x{height}"
            );
        }
    }

    #[test]
    fn frame_assembler_treats_full_canvas_rect_as_full_frame() {
        let mut assembler = FrameAssembler::new();
        let message = HostMessage::FrameRect {
            seq: 5,
            generation: 0,
            monitor_id: 0,
            codec: Codec::Jpeg,
            frame_width: 1280,
            frame_height: 720,
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            timestamp_ms: 0,
            keyframe: false,
            total_len: 1,
            offset: 0,
            data: vec![0x7E],
        };
        let frame = assembler.push(message, 0).unwrap().unwrap();
        assert!(frame.is_full_frame());
    }

    #[test]
    fn frame_assembler_rejects_inconsistent_chunk_metadata() {
        let mut assembler = FrameAssembler::new();
        let first = HostMessage::FrameChunk {
            seq: 9,
            generation: 0,
            monitor_id: 1,
            codec: Codec::Jpeg,
            width: 1280,
            height: 720,
            timestamp_ms: 42,
            keyframe: true,
            total_len: 8,
            offset: 0,
            data: b"aaaa".to_vec(),
        };
        assert!(assembler.push(first, 100).unwrap().is_none());

        for mismatch in [
            HostMessage::FrameChunk {
                seq: 9,
                generation: 0,
                monitor_id: 2,
                codec: Codec::Jpeg,
                width: 1280,
                height: 720,
                timestamp_ms: 42,
                keyframe: true,
                total_len: 8,
                offset: 4,
                data: b"bbbb".to_vec(),
            },
            HostMessage::FrameChunk {
                seq: 9,
                generation: 0,
                monitor_id: 1,
                codec: Codec::Jpeg,
                width: 640,
                height: 720,
                timestamp_ms: 42,
                keyframe: true,
                total_len: 8,
                offset: 4,
                data: b"bbbb".to_vec(),
            },
            HostMessage::FrameChunk {
                seq: 9,
                generation: 0,
                monitor_id: 1,
                codec: Codec::Jpeg,
                width: 1280,
                height: 720,
                timestamp_ms: 43,
                keyframe: true,
                total_len: 8,
                offset: 4,
                data: b"bbbb".to_vec(),
            },
        ] {
            assert!(matches!(
                assembler.push(mismatch, 101),
                Err(ProtoError::Protocol(_))
            ));
        }
    }

    #[test]
    fn frame_assembler_rejects_empty_and_zero_total_chunks() {
        let mut assembler = FrameAssembler::new();
        let chunk = |total_len: u32, data: &[u8]| HostMessage::FrameChunk {
            seq: 3,
            generation: 0,
            monitor_id: 0,
            codec: Codec::Jpeg,
            width: 1,
            height: 1,
            timestamp_ms: 0,
            keyframe: false,
            total_len,
            offset: 0,
            data: data.to_vec(),
        };
        assert!(assembler.push(chunk(0, b""), 0).is_err());
        assert!(assembler.push(chunk(4, b""), 0).is_err());
    }

    #[test]
    fn frame_assembler_bound_is_enforced() {
        let mut assembler = FrameAssembler::new();
        for seq in 0..(MAX_INFLIGHT_FRAMES as u64 + 2) {
            let message = HostMessage::FrameChunk {
                seq,
                generation: 0,
                monitor_id: 0,
                codec: Codec::Jpeg,
                width: 1,
                height: 1,
                timestamp_ms: seq,
                keyframe: false,
                total_len: 2,
                offset: 0,
                data: vec![0],
            };
            assembler.push(message, seq).unwrap();
        }
        assert!(assembler.frames.len() <= MAX_INFLIGHT_FRAMES);
        assembler.sweep(10_000, 1_000);
        assert!(assembler.frames.is_empty());
    }

    #[test]
    fn p2p_session_id_binds_both_tokens_and_code() {
        let client = [0x11_u8; 32];
        let host = [0x22_u8; 32];
        let first = derive_p2p_session_id("123456789", &client, &host).unwrap();
        let second = derive_p2p_session_id("123 456 789", &client, &host).unwrap();
        assert_eq!(first, second);
        assert_ne!(
            first,
            derive_p2p_session_id("123456780", &client, &host).unwrap()
        );
        let mut other_client = client;
        other_client[0] ^= 1;
        assert_ne!(
            first,
            derive_p2p_session_id("123456789", &other_client, &host).unwrap()
        );
        let mut other_host = host;
        other_host[0] ^= 1;
        assert_ne!(
            first,
            derive_p2p_session_id("123456789", &client, &other_host).unwrap()
        );
    }

    #[test]
    fn frame_gate_drops_duplicates_and_stale_generations() {
        let mut gate = FrameGate::new();
        assert!(gate.accepts(1, 5, 0, 4, 4));
        assert!(!gate.accepts(1, 5, 4, 8, 4), "duplicate completed frame");
        assert!(gate.accepts(1, 6, 0, 8, 4));
        assert!(gate.accepts(1, 6, 4, 8, 4));
        assert!(gate.accepts(2, 7, 0, 4, 4));
        assert!(
            !gate.accepts(1, 8, 0, 4, 4),
            "older generation must not appear after fallback"
        );
        assert!(gate.accepts(2, 8, 0, 4, 4));
    }

    #[test]
    fn frame_gate_rejects_out_of_order_and_empty_chunks() {
        let mut gate = FrameGate::new();
        assert!(gate.accepts(0, 4, 0, 8, 4));
        assert!(!gate.accepts(0, 3, 0, 4, 4), "older in-flight frame");
        assert!(gate.accepts(0, 5, 0, 8, 4), "newer frame supersedes");
        assert!(!gate.accepts(0, 4, 4, 8, 4), "abandoned frame chunk");
        assert!(!gate.accepts(0, 6, 0, 0, 0));
    }

    #[test]
    fn frame_gate_reports_lost_chunks_as_missed() {
        let mut gate = FrameGate::new();
        assert!(!gate.take_missed());
        // 在半接收帧之上开始的新帧意味着中间分片已丢失。
        assert!(gate.accepts(0, 10, 0, 100, 50));
        assert!(gate.accepts(0, 11, 0, 4, 4));
        assert!(gate.take_missed());
        assert!(!gate.take_missed(), "flag clears after being taken");
        // 代次递增同样是潜在的丢包点。
        assert!(gate.accepts(3, 12, 0, 4, 4));
        assert!(gate.take_missed());
    }

    #[test]
    fn cursor_messages_round_trip_and_classify_as_video() {
        let shape = HostMessage::CursorShape {
            hash: 0x1234,
            width: 32,
            height: 32,
            hotspot_x: 3,
            hotspot_y: 5,
            png: vec![1, 2, 3],
        };
        let shape_again = decode_host(&encode_host(&shape).unwrap()).unwrap();
        assert_eq!(shape, shape_again);
        assert!(
            !shape.is_video(),
            "cursor glyph travels on the control path"
        );
        let pos = HostMessage::CursorPos {
            monitor_id: 7,
            x: 320,
            y: 240,
            visible: true,
            hash: 0x1234,
        };
        let pos_again = decode_host(&encode_host(&pos).unwrap()).unwrap();
        assert_eq!(pos, pos_again);
        assert!(pos.is_video(), "cursor position rides the video channel");
        let marker = HostMessage::PlainVideoEnabled;
        assert_eq!(decode_host(&encode_host(&marker).unwrap()).unwrap(), marker);
        assert!(!marker.is_video());
    }

    #[tokio::test]
    async fn mismatched_p2p_prologue_fails_handshake() {
        let (a_tx, a_rx) = mpsc::unbounded_channel();
        let (b_tx, b_rx) = mpsc::unbounded_channel();
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx };
        let mut host = MemoryWire { tx: b_tx, rx: a_rx };
        let result = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(
                handshake_initiator_with_prologue(
                    "correct horse battery",
                    "ABC-DEF-GHJ",
                    b"session-a",
                    &mut controller,
                ),
                handshake_responder_with_prologue(
                    "correct horse battery",
                    "ABC-DEF-GHJ",
                    b"session-b",
                    &mut host,
                )
            )
        })
        .await;
        match result {
            Ok((controller_result, host_result)) => {
                assert!(controller_result.is_err() || host_result.is_err());
            }
            Err(_) => {
                // 发起端会拒绝响应端的第二条握手消息且不会发送第三条消息。
                // 即使响应端仍阻塞等待第三条消息，这同样属于握手失败。
            }
        }
    }
}
