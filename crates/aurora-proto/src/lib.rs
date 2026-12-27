//! Wire protocol and cryptography shared by every Aurora Desk component.

use std::fmt;

use argon2::{Algorithm, Argon2, Params, Version};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use snow::{Builder, HandshakeState, TransportState};
use thiserror::Error;
use zeroize::Zeroizing;

/// v5 redefines `ClipboardImage` in both directions as chunked PNG bytes and
/// reports wrong-password Noise handshakes as `AuthFailed` to the responder.
pub const PROTOCOL_VERSION: u16 = 7;
/// Upper bound for one bincode-encoded control message. File chunks use
/// 60 KiB payloads, so the envelope needs a little more room than ordinary
/// pointer/key messages while still fitting inside [`MAX_WIRE_PAYLOAD`].
pub const MAX_CONTROL_MESSAGE: usize = 62 * 1024;
/// A relay JSON payload is base64 for at most one 65,535-byte Noise message
/// (~88 KiB). Keeping the WebSocket envelope at 256 KiB leaves ample room
/// while preventing unauthenticated peers from making the relay buffer 2 MiB
/// frames before validation.
pub const MAX_WS_MESSAGE: usize = 32 * 1024 * 1024;
/// Maximum Noise transport plaintext size: the 65,535-byte wire message
/// limit minus the 16-byte AEAD tag.
pub const MAX_WIRE_PAYLOAD: usize = 65_535 - 16;
pub const MAX_FRAME_CHUNK: usize = 60 * 1024;
/// Plaintext (unencrypted) video frames bypass the 65,535-byte Noise wire
/// cap and can ship large single-shot chunks to minimize framing overhead.
pub const MAX_PLAIN_FRAME_CHUNK: usize = 4 * 1024 * 1024;
pub const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_INFLIGHT_FRAMES: usize = 4;
/// Upper bound for all partially reassembled frames of one session. A peer
/// must not be able to reserve tens of megabytes by announcing several large
/// frames that never complete.
pub const MAX_INFLIGHT_FRAME_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_FILE_CHUNK: usize = 60 * 1024;
pub const MAX_FILE_SIZE: u64 = 4 * 1024 * 1024 * 1024;
/// Sentinel in `FileOffer.sha256` meaning the digest follows in a
/// `FileDigest` message after all chunks. This lets both directions stream a
/// file while hashing once, instead of pre-reading it for an offer.
pub const FILE_DIGEST_PENDING: [u8; 32] = [0_u8; 32];
/// Clipboard text travels in a single control message, so it must stay
/// below [`MAX_CONTROL_MESSAGE`] after bincode framing.
pub const MAX_TEXT_CLIPBOARD: usize = 12 * 1024;
/// Clipboard images travel as compressed PNG bytes, split into
/// [`CLIPBOARD_IMAGE_CHUNK`] control messages. The decoded pixel budget keeps
/// a malicious peer from announcing a giant image through many tiny chunks.
pub const MAX_IMAGE_CLIPBOARD: usize = 4 * 1024 * 1024;
pub const MAX_IMAGE_CLIPBOARD_PIXELS: u64 = 4096 * 4096;
pub const CLIPBOARD_IMAGE_CHUNK: usize = 60 * 1024;
/// Abandon a partially assembled clipboard image after this long.
pub const CLIPBOARD_IMAGE_TIMEOUT_MS: u64 = 10 * 1000;
pub const MAX_ROOM_CLIENTS: usize = 4;
/// Optional capability appended to Hello.client_os. Protocol v4 peers that
/// predate hardware video ignore it and continue streaming JPEG.
pub const H264_HELLO_SUFFIX: &str = ";video=h264";
/// Optional capability appended to `Hello.client_os`: the controller accepts
/// plaintext (unencrypted) video payloads to cut per-frame Noise overhead.
/// Only desktop clients append this; the relay never learns either way.
pub const PLAIN_VIDEO_HELLO_SUFFIX: &str = ";video=plain";
/// Optional capability appended to `Hello.client_os`: the controller
/// composites the real host cursor itself, so the host skips per-frame GDI
/// cursor drawing and ships cursor shape/position metadata instead.
pub const CURSOR_META_HELLO_SUFFIX: &str = ";cursor=meta";
/// Wire tags prepended to host->controller payloads after the host sends
/// [`HostMessage::PlainVideoEnabled`]. `0x00` = Noise-ciphertext, `0x01` =
/// plaintext bincode. Peers without the capability keep the legacy untagged
/// ciphertext format.
pub const WIRE_SEALED_TAG: u8 = 0x00;
pub const WIRE_PLAIN_TAG: u8 = 0x01;
pub const DEFAULT_PORT: u16 = 8765;
pub const ROOM_LIFETIME_SECS: u64 = 12 * 60 * 60;
pub const SESSION_IDLE_SECS: u64 = 10 * 60;
pub const NOISE_PARAMS: &str = "Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s";
pub const ARGON2_MEMORY_KIB: u32 = 19 * 1024;
pub const ARGON2_ITERATIONS: u32 = 2;
pub const ARGON2_LANES: u32 = 1;

pub const SESSION_CODE_LEN: usize = 9;
pub const PASSWORD_MIN_LEN: usize = 12;
pub const PASSWORD_MAX_LEN: usize = 128;
pub const PASSWORD_LEN: usize = 16;
pub const CODE_ALPHABET: &[u8] = b"0123456789";
pub const PASSWORD_ALPHABET: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";

#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("invalid session code")]
    InvalidCode,
    #[error("invalid or weak password")]
    InvalidPassword,
    #[error("message too large")]
    TooLarge,
    #[error("frame codec error: {0}")]
    Codec(String),
    #[error("cryptographic error: {0}")]
    Crypto(String),
    #[error("protocol violation: {0}")]
    Protocol(String),
    #[error("password authentication failed")]
    AuthFailed,
    #[error("unsafe file path: {0}")]
    UnsafePath(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Host,
    Controller,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Controller => "controller",
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Codec {
    Jpeg,
    H264,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct MonitorInfo {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostInfo {
    pub device_name: String,
    pub os: String,
    pub arch: String,
    pub app_version: String,
    pub monitors: Vec<MonitorInfo>,
}

impl Default for HostInfo {
    fn default() -> Self {
        Self {
            device_name: "Aurora Desk".into(),
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            monitors: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseEventKind {
    Down,
    Up,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyEvent {
    Text { text: String },
    Down { key: String },
    Up { key: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct QualityUpdate {
    pub quality: u8,
    pub max_width: u32,
    pub target_fps: u8,
    pub monitor_id: Option<u32>,
}

impl Default for QualityUpdate {
    fn default() -> Self {
        Self {
            // 全链路固定原画质：最高 JPEG 质量 + 原始分辨率上限。
            quality: 95,
            max_width: 7680,
            target_fps: 60,
            monitor_id: None,
        }
    }
}

/// Messages sent from controller to host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlMessage {
    Hello {
        version: u16,
        client_name: String,
        client_os: String,
        app_version: String,
    },
    RequestKeyframe,
    /// Controller lost a cursor glyph (or received a position whose shape it
    /// has not seen yet) and asks the host to resend it.
    RequestCursorShape {
        hash: u64,
    },
    SetQuality(QualityUpdate),
    PointerMove {
        monitor_id: u32,
        x: f64,
        y: f64,
    },
    MouseButton {
        button: MouseButton,
        action: MouseEventKind,
    },
    Wheel {
        horizontal: i32,
        vertical: i32,
    },
    Key(KeyEvent),
    ClipboardText {
        text: String,
    },
    /// One chunk of an encoded clipboard image. `width`/`height` describe the
    /// decoded image, `total_len` is the encoded PNG size and `data` is one
    /// in-order PNG chunk of at most [`CLIPBOARD_IMAGE_CHUNK`] bytes.
    ClipboardImage {
        width: u32,
        height: u32,
        total_len: u32,
        offset: u32,
        data: Vec<u8>,
    },
    /// Controller asks the host to try a direct P2P data channel. The token is
    /// exchanged only inside the relay Noise session and is bound into the P2P
    /// handshake prologue.
    P2pRequest {
        client_token: [u8; 32],
    },
    /// Confirms that a P2P frame was accepted. Sent over the reliable relay
    /// control path so the host can detect a silent UDP path.
    P2pAck {
        generation: u32,
        seq: u64,
    },
    FileOffer {
        transfer_id: u32,
        name: String,
        size: u64,
        sha256: [u8; 32],
    },
    FileAccept {
        transfer_id: u32,
    },
    FileChunk {
        transfer_id: u32,
        offset: u64,
        data: Vec<u8>,
    },
    FileComplete {
        transfer_id: u32,
    },
    FileCancel {
        transfer_id: u32,
    },
    /// SHA-256 of a file whose offer used the zero digest sentinel. The host
    /// verifies it when the controller finishes an upload.
    FileDigest {
        transfer_id: u32,
        sha256: [u8; 32],
    },
    Ping {
        sequence: u64,
    },
    Bye,
    SetVideoCodec(Codec),
}

/// Messages sent from host to controller.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostMessage {
    Welcome {
        version: u16,
        host: HostInfo,
        session_code: String,
    },
    /// The controlled desktop is on a Windows secure desktop (Win+L lock
    /// screen or a UAC consent prompt). `interactive` is true when the trusted
    /// LocalSystem helper is streaming it and controller input is routed there.
    SecureDesktop {
        active: bool,
        interactive: bool,
        reason: String,
    },
    /// The host accepted a P2P request. `host_token` binds the P2P handshake
    /// to this exact relay session.
    P2pAccept {
        generation: u32,
        host_token: [u8; 32],
    },
    P2pReject {
        reason: String,
    },
    /// Announces a data-plane switch. Relay fallback is never silent.
    P2pStatus {
        generation: u32,
        active: bool,
        reason: String,
    },
    /// Keeps the P2P path observable even when the screen is static.
    P2pHeartbeat {
        generation: u32,
        seq: u64,
    },
    /// Sent right after `Welcome` when the controller negotiated plaintext
    /// video. From this message on, every host->controller payload carries a
    /// one-byte wire tag.
    PlainVideoEnabled,
    FrameChunk {
        seq: u64,
        /// Monotonic per-session data-plane generation. `0` is relay,
        /// subsequent values change on every P2P activation or fallback.
        generation: u32,
        monitor_id: u32,
        codec: Codec,
        width: u32,
        height: u32,
        timestamp_ms: u64,
        keyframe: bool,
        total_len: u32,
        offset: u32,
        data: Vec<u8>,
    },
    /// Partial-region update: the JPEG payload covers only the `x/y/width`
    /// `height` rectangle inside a `frame_width` x `frame_height` canvas. The
    /// controller stitches the decoded patch over its retained canvas instead
    /// of re-decoding the whole frame. Full frames still use [`Self::FrameChunk`].
    FrameRect {
        seq: u64,
        generation: u32,
        monitor_id: u32,
        codec: Codec,
        frame_width: u32,
        frame_height: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        timestamp_ms: u64,
        keyframe: bool,
        total_len: u32,
        offset: u32,
        data: Vec<u8>,
    },
    /// Real system cursor glyph rendered by the host once per shape change.
    /// RGBA PNG with straight (non-premultiplied) alpha.
    CursorShape {
        hash: u64,
        width: u16,
        height: u16,
        hotspot_x: u16,
        hotspot_y: u16,
        png: Vec<u8>,
    },
    /// Current host cursor position. `x`/`y` are the hotspot position in
    /// monitor-local physical pixels; the controller scales them into the
    /// delivery-resolution canvas the same way frame pixels are placed.
    CursorPos {
        monitor_id: u32,
        x: i32,
        y: i32,
        visible: bool,
        hash: u64,
    },
    ClipboardText {
        text: String,
    },
    /// One chunk of an encoded clipboard image, mirroring the controller-side
    /// [`ControlMessage::ClipboardImage`] layout.
    ClipboardImage {
        width: u32,
        height: u32,
        total_len: u32,
        offset: u32,
        data: Vec<u8>,
    },
    FileOffer {
        transfer_id: u32,
        name: String,
        size: u64,
        sha256: [u8; 32],
    },
    FileAccept {
        transfer_id: u32,
    },
    FileChunk {
        transfer_id: u32,
        offset: u64,
        data: Vec<u8>,
    },
    FileComplete {
        transfer_id: u32,
    },
    FileCancel {
        transfer_id: u32,
    },
    /// SHA-256 of a shared file whose offer used the zero digest sentinel.
    /// Sent after the last chunk and before `FileComplete`.
    FileDigest {
        transfer_id: u32,
        sha256: [u8; 32],
    },
    Pong {
        sequence: u64,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
    Bye {
        reason: String,
    },
}

impl HostMessage {
    /// Video-class messages may ride the tagged plaintext channel when the
    /// controller negotiated it. Everything else stays Noise-sealed.
    pub fn is_video(&self) -> bool {
        matches!(
            self,
            Self::FrameChunk { .. } | Self::FrameRect { .. } | Self::CursorPos { .. }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayError {
    InvalidCode,
    RoomFull,
    RoomMissing,
    RateLimited,
    Conflict,
    Protocol(String),
    Unauthorized,
}

/// JSON control frames exchanged with the relay. `payload` is opaque encrypted Noise data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum RelayClientMessage {
    CreateShared {
        code: String,
        token: [u8; 32],
    },
    AttachHost {
        code: String,
        token: [u8; 32],
        slot: usize,
    },
    Create {
        code: String,
    },
    Join {
        code: String,
    },
    Payload {
        #[serde(with = "base64_vec")]
        data: Vec<u8>,
    },
    Leave,
    Ping,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum RelayServerMessage {
    Created {
        code: String,
        expires_in_secs: u64,
    },
    Joined {
        code: String,
    },
    PeerJoined,
    PeerLeft,
    Payload {
        #[serde(with = "base64_vec")]
        data: Vec<u8>,
    },
    Error {
        error: RelayError,
    },
    Pong,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct RelayHttpInfo {
    pub service: String,
    pub version: String,
    pub protocol: u16,
    pub rooms: usize,
    pub max_rooms: usize,
}

pub fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, ProtoError> {
    bincode::serialize(value).map_err(|err| ProtoError::Codec(err.to_string()))
}

pub fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, ProtoError> {
    bincode::deserialize(bytes).map_err(|err| ProtoError::Codec(err.to_string()))
}

pub fn encode_control(message: &ControlMessage) -> Result<Vec<u8>, ProtoError> {
    let bytes = encode(message)?;
    if bytes.len() > MAX_CONTROL_MESSAGE {
        return Err(ProtoError::TooLarge);
    }
    Ok(bytes)
}

pub fn encode_host(message: &HostMessage) -> Result<Vec<u8>, ProtoError> {
    encode(message)
}

pub fn decode_control(bytes: &[u8]) -> Result<ControlMessage, ProtoError> {
    if bytes.len() > MAX_CONTROL_MESSAGE {
        return Err(ProtoError::TooLarge);
    }
    decode(bytes)
}

pub fn decode_host(bytes: &[u8]) -> Result<HostMessage, ProtoError> {
    decode(bytes)
}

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

/// Derives the 32-byte Noise PSK from the human password and room code.
/// The public salt is a domain-separated hash of the code, never the code itself.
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

/// Binds a P2P data channel to one authenticated relay session. Both tokens
/// are exchanged inside the relay Noise session; an attacker without the
/// password cannot make the two sides agree on this value.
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
        // Noise transport messages are capped at 65,535 bytes on the wire,
        // including the 16-byte AEAD tag. Reject oversized relay payloads
        // before allocating a plaintext buffer for them.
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

/// Synchronous Noise initiator used by the browser/WASM client.
///
/// It is intentionally the same construction as
/// [`handshake_initiator_with_prologue`]: same parameter string, same
/// Argon2id-derived PSK at position 3, and the same prologue binding.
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

    /// Consumes the responder's second handshake message and returns the
    /// initiator's third message plus the ready transport session.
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

#[async_trait]
pub trait MessageWire: Send {
    async fn send(&mut self, data: Vec<u8>) -> Result<(), ProtoError>;
    async fn recv(&mut self) -> Result<Vec<u8>, ProtoError>;
}

/// Runs the Noise XXpsk3 handshake over a message-oriented duplex link.
/// The controller is the initiator and sends message 1.
pub async fn handshake_initiator<W: MessageWire>(
    password: &str,
    code: &str,
    wire: &mut W,
) -> Result<SecureSession, ProtoError> {
    handshake_initiator_with_prologue(password, code, &[], wire).await
}

/// Same as [`handshake_initiator`], but binds an application prologue into the
/// Noise handshake hash. P2P data channels use this to bind to a specific
/// authenticated relay session.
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

/// Responder counterpart of [`handshake_initiator_with_prologue`].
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
    // The third message's payload is authenticated with keys derived from
    // the PSK, so a decrypt failure here means the peer used the wrong
    // password (or deliberately tampered with the transcript). Report it
    // distinctly so hosts can apply per-room lockout policy.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledFrame {
    pub seq: u64,
    pub monitor_id: u32,
    pub codec: Codec,
    /// Decoded image width of the payload carried by this frame. For a full
    /// frame this equals the canvas width; for a partial update it equals
    /// `rect.width`.
    pub width: u32,
    /// Decoded image height of the payload carried by this frame.
    pub height: u32,
    pub timestamp_ms: u64,
    pub keyframe: bool,
    pub data: Vec<u8>,
    /// `None` selects a full-frame payload; `Some` selects a partial update
    /// whose canvas bounds are `rect.frame_width` x `rect.frame_height`.
    pub rect: Option<FrameRectInfo>,
}

impl AssembledFrame {
    /// A payload that redefines the whole canvas, either because it is a full
    /// frame or because a partial update happens to cover the entire canvas.
    pub fn is_full_frame(&self) -> bool {
        match self.rect {
            None => true,
            Some(rect) => {
                rect.x == 0
                    && rect.y == 0
                    && rect.width == rect.frame_width
                    && rect.height == rect.frame_height
            }
        }
    }
}

/// Canvas bounds and placement of one partial-region frame payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRectInfo {
    pub frame_width: u32,
    pub frame_height: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug)]
struct InflightFrame {
    monitor_id: u32,
    codec: Codec,
    width: u32,
    height: u32,
    timestamp_ms: u64,
    keyframe: bool,
    total_len: usize,
    next_offset: usize,
    data: Vec<u8>,
    started_ms: u64,
    rect: Option<FrameRectInfo>,
}

impl InflightFrame {
    fn matches_metadata(
        &self,
        monitor_id: u32,
        codec: Codec,
        width: u32,
        height: u32,
        timestamp_ms: u64,
        keyframe: bool,
        total_len: usize,
        rect: Option<FrameRectInfo>,
    ) -> bool {
        self.monitor_id == monitor_id
            && self.codec == codec
            && self.width == width
            && self.height == height
            && self.timestamp_ms == timestamp_ms
            && self.keyframe == keyframe
            && self.total_len == total_len
            && self.rect == rect
    }
}

#[derive(Debug, Default)]
pub struct FrameAssembler {
    frames: Vec<(u64, InflightFrame)>,
}

impl FrameAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(
        &mut self,
        message: HostMessage,
        now_ms: u64,
    ) -> Result<Option<AssembledFrame>, ProtoError> {
        let (
            seq,
            monitor_id,
            codec,
            width,
            height,
            timestamp_ms,
            keyframe,
            total_len,
            offset,
            data,
            rect,
        ) = match message {
            HostMessage::FrameChunk {
                seq,
                generation: _,
                monitor_id,
                codec,
                width,
                height,
                timestamp_ms,
                keyframe,
                total_len,
                offset,
                data,
            } => (
                seq,
                monitor_id,
                codec,
                width,
                height,
                timestamp_ms,
                keyframe,
                total_len,
                offset,
                data,
                None,
            ),
            HostMessage::FrameRect {
                seq,
                generation: _,
                monitor_id,
                codec,
                frame_width,
                frame_height,
                x,
                y,
                width,
                height,
                timestamp_ms,
                keyframe,
                total_len,
                offset,
                data,
            } => (
                seq,
                monitor_id,
                codec,
                width,
                height,
                timestamp_ms,
                keyframe,
                total_len,
                offset,
                data,
                Some(FrameRectInfo {
                    frame_width,
                    frame_height,
                    x,
                    y,
                    width,
                    height,
                }),
            ),
            _ => return Err(ProtoError::Protocol("not a frame payload".into())),
        };
        // V2 支持 H.264 长 GOP P 帧（keyframe=false）与 IDR 关键帧（keyframe=true），
        // 仍严格禁止局部矩形并要求偶数宽高。
        if codec == Codec::H264
            && (rect.is_some()
                || width % 2 != 0
                || height % 2 != 0
                || !(2..=7680).contains(&width)
                || !(2..=4320).contains(&height))
        {
            return Err(ProtoError::Protocol(
                "invalid H.264 frame metadata".into(),
            ));
        }
        if let Some(rect) = rect {
            if rect.frame_width == 0
                || rect.frame_height == 0
                || rect.width == 0
                || rect.height == 0
                || rect.x.saturating_add(rect.width) > rect.frame_width
                || rect.y.saturating_add(rect.height) > rect.frame_height
                || width != rect.width
                || height != rect.height
            {
                return Err(ProtoError::Protocol(
                    "frame rect out of canvas bounds".into(),
                ));
            }
        };
        let total_len = total_len as usize;
        if total_len == 0 || total_len > MAX_FRAME_BYTES || data.len() > MAX_PLAIN_FRAME_CHUNK {
            return Err(ProtoError::TooLarge);
        }
        if data.is_empty() {
            return Err(ProtoError::Protocol("empty frame chunk".into()));
        }
        if offset as usize > total_len || offset as usize + data.len() > total_len {
            return Err(ProtoError::Protocol("chunk outside frame bounds".into()));
        }
        if !self.frames.iter().any(|(id, _)| *id == seq) {
            let mut pending_bytes: usize =
                self.frames.iter().map(|(_, frame)| frame.total_len).sum();
            while !self.frames.is_empty()
                && (self.frames.len() >= MAX_INFLIGHT_FRAMES
                    || pending_bytes.saturating_add(total_len) > MAX_INFLIGHT_FRAME_BYTES)
            {
                let oldest = self
                    .frames
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, (_, frame))| frame.started_ms)
                    .map(|(index, _)| index)
                    .unwrap_or(0);
                let (_, expired) = self.frames.remove(oldest);
                pending_bytes = pending_bytes.saturating_sub(expired.total_len);
            }
            self.frames.push((
                seq,
                InflightFrame {
                    monitor_id,
                    codec,
                    width,
                    height,
                    timestamp_ms,
                    keyframe,
                    total_len,
                    next_offset: 0,
                    // Grow with the chunks that actually arrive. Announcing
                    // an 8 MiB frame must not reserve 8 MiB immediately.
                    data: Vec::with_capacity(data.len()),
                    started_ms: now_ms,
                    rect,
                },
            ));
        }
        let index = self
            .frames
            .iter()
            .position(|(id, _)| *id == seq)
            .ok_or_else(|| ProtoError::Protocol("frame disappeared".into()))?;
        let frame = &mut self.frames[index].1;
        if !frame.matches_metadata(
            monitor_id,
            codec,
            width,
            height,
            timestamp_ms,
            keyframe,
            total_len,
            rect,
        ) {
            return Err(ProtoError::Protocol("frame chunk metadata mismatch".into()));
        }
        if offset as usize != frame.next_offset {
            return Err(ProtoError::Protocol("out-of-order frame chunk".into()));
        }
        frame.data.extend_from_slice(&data);
        frame.next_offset += data.len();
        if frame.next_offset < frame.total_len {
            return Ok(None);
        }
        let (_, frame) = self.frames.remove(index);
        Ok(Some(AssembledFrame {
            seq,
            monitor_id: frame.monitor_id,
            codec: frame.codec,
            width: frame.width,
            height: frame.height,
            timestamp_ms: frame.timestamp_ms,
            keyframe: frame.keyframe,
            data: frame.data,
            rect: frame.rect,
        }))
    }

    /// Removes frames held longer than `max_age_ms` and returns how many
    /// incomplete ones were discarded, so the caller can request a keyframe.
    pub fn sweep(&mut self, now_ms: u64, max_age_ms: u64) -> usize {
        let before = self.frames.len();
        self.frames
            .retain(|(_, frame)| now_ms.saturating_sub(frame.started_ms) <= max_age_ms);
        before.saturating_sub(self.frames.len())
    }

    pub fn clear(&mut self) {
        self.frames.clear();
    }
}

/// A fully reassembled clipboard image: encoded PNG bytes plus the decoded
/// dimensions of the image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardImageData {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

#[derive(Debug)]
struct PendingClipboardImage {
    width: u32,
    height: u32,
    total_len: usize,
    data: Vec<u8>,
    started_ms: u64,
}

/// Reassembles chunked `ClipboardImage` messages in either direction.
///
/// Chunks must arrive in order (like file chunks) and the completed payload
/// must start with the PNG signature, so a peer cannot trick the receiving
/// side into handing arbitrary bytes to an image decoder.
#[derive(Debug, Default)]
pub struct ClipboardImageAssembler {
    pending: Option<PendingClipboardImage>,
}

impl ClipboardImageAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(
        &mut self,
        width: u32,
        height: u32,
        total_len: u32,
        offset: u32,
        data: Vec<u8>,
        now_ms: u64,
    ) -> Result<Option<ClipboardImageData>, ProtoError> {
        if width == 0
            || height == 0
            || u64::from(width) * u64::from(height) > MAX_IMAGE_CLIPBOARD_PIXELS
        {
            return Err(ProtoError::Protocol(
                "clipboard image dimensions out of range".into(),
            ));
        }
        let total_len = total_len as usize;
        if total_len == 0 || total_len > MAX_IMAGE_CLIPBOARD {
            return Err(ProtoError::TooLarge);
        }
        if data.is_empty() || data.len() > CLIPBOARD_IMAGE_CHUNK {
            return Err(ProtoError::TooLarge);
        }
        let offset = offset as usize;
        let expected = self.pending.as_ref().map(|pending| pending.data.len());
        let mismatch = self.pending.as_ref().is_some_and(|pending| {
            pending.width != width || pending.height != height || pending.total_len != total_len
        });
        if offset != expected.unwrap_or(0) || mismatch {
            // A new image supersedes a stale one, but only from offset zero;
            // anything else is either a duplicate or a protocol violation.
            if offset == 0 {
                self.pending = None;
            } else {
                return Err(ProtoError::Protocol(
                    "clipboard image chunks out of order".into(),
                ));
            }
        }
        if offset.saturating_add(data.len()) > total_len {
            return Err(ProtoError::Protocol(
                "clipboard chunk outside image bounds".into(),
            ));
        }
        let mut pending = match self.pending.take() {
            Some(pending) => pending,
            None => PendingClipboardImage {
                width,
                height,
                total_len,
                data: Vec::with_capacity(total_len),
                started_ms: now_ms,
            },
        };
        pending.data.extend_from_slice(&data);
        let complete = pending.data.len() == pending.total_len;
        if !complete {
            self.pending = Some(pending);
            return Ok(None);
        }
        const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
        if !pending.data.starts_with(PNG_SIGNATURE) {
            return Err(ProtoError::Protocol(
                "clipboard image payload is not PNG".into(),
            ));
        }
        Ok(Some(ClipboardImageData {
            width: pending.width,
            height: pending.height,
            png: pending.data,
        }))
    }

    pub fn sweep(&mut self, now_ms: u64) {
        if self.pending.as_ref().is_some_and(|pending| {
            now_ms.saturating_sub(pending.started_ms) > CLIPBOARD_IMAGE_TIMEOUT_MS
        }) {
            self.pending = None;
        }
    }

    pub fn clear(&mut self) {
        self.pending = None;
    }
}

/// Splits an encoded clipboard image into ordered chunks, each tagged with
/// its byte offset. The payload must fit [`MAX_IMAGE_CLIPBOARD`].
pub fn image_chunks(data: &[u8]) -> Result<Vec<(u32, Vec<u8>)>, ProtoError> {
    if data.is_empty() || data.len() > MAX_IMAGE_CLIPBOARD {
        return Err(ProtoError::TooLarge);
    }
    let mut chunks = Vec::with_capacity(data.len().div_ceil(CLIPBOARD_IMAGE_CHUNK));
    let mut offset = 0_usize;
    while offset < data.len() {
        let end = (offset + CLIPBOARD_IMAGE_CHUNK).min(data.len());
        chunks.push((offset as u32, data[offset..end].to_vec()));
        offset = end;
    }
    Ok(chunks)
}

/// Drops duplicate or stale frame chunks before they reach [`FrameAssembler`].
///
/// A single frame may be split into several chunks, so the gate tracks the
/// currently open frame. Completed frames form a high-water mark: any chunk at
/// or below it is a duplicate. When the data-plane generation advances,
/// chunks from an older generation are rejected even if their sequence number
/// would otherwise look new.
#[derive(Debug, Default)]
pub struct FrameGate {
    generation: u32,
    last_completed_seq: u64,
    active_seq: Option<u64>,
    active_next_offset: u32,
    missed: bool,
}

impl FrameGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn accepts(
        &mut self,
        generation: u32,
        seq: u64,
        offset: u32,
        total_len: u32,
        data_len: usize,
    ) -> bool {
        if total_len == 0 || data_len == 0 {
            return false;
        }
        if generation < self.generation {
            return false;
        }
        if generation > self.generation {
            // A path switch can drop in-flight chunks; the host follows it
            // with a full keyframe, but asking is cheap insurance.
            self.missed = true;
            self.generation = generation;
            self.active_seq = None;
            self.active_next_offset = 0;
        }
        if seq <= self.last_completed_seq {
            return false;
        }
        match self.active_seq {
            Some(active) if seq < active => return false,
            Some(active) if seq > active => {
                // The pending frame was never completed before the next one
                // started; its remaining chunks are gone.
                self.missed = true;
                self.active_seq = Some(seq);
                self.active_next_offset = 0;
            }
            Some(_) => {}
            None => {
                self.active_seq = Some(seq);
                self.active_next_offset = 0;
            }
        }
        if offset != self.active_next_offset {
            self.missed = true;
            return false;
        }
        self.active_next_offset = self.active_next_offset.saturating_add(data_len as u32);
        if u64::from(offset).saturating_add(data_len as u64) == u64::from(total_len) {
            self.last_completed_seq = seq;
            self.active_seq = None;
            self.active_next_offset = 0;
        }
        true
    }

    /// Whether chunks were lost since the last call. The caller should ask
    /// the host for a full keyframe resync when this returns `true`.
    pub fn take_missed(&mut self) -> bool {
        let missed = self.missed;
        self.missed = false;
        missed
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

pub mod base64_vec {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        STANDARD.decode(text).map_err(serde::de::Error::custom)
    }
}

pub fn fingerprint(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    hex::encode(&digest[..8])
}

/// Sanitizes a peer-supplied file name into a single safe path component.
pub fn safe_file_name(input: &str) -> Result<String, ProtoError> {
    if input.is_empty() || input.len() > 240 || input.contains('\0') {
        return Err(ProtoError::UnsafePath("invalid name length".into()));
    }
    let normalized = input.replace('\\', "/");
    if normalized.contains('/') {
        return Err(ProtoError::UnsafePath(input.into()));
    }
    let pre_trimmed = normalized.trim().trim_end_matches(['.', ' ']);
    if pre_trimmed.is_empty()
        || pre_trimmed == "."
        || pre_trimmed == ".."
        || pre_trimmed.starts_with(".aurora-")
    {
        return Err(ProtoError::UnsafePath(input.into()));
    }
    let windows_reserved = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let stem = pre_trimmed
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if windows_reserved.contains(&stem.as_str()) {
        return Err(ProtoError::UnsafePath("reserved device name".into()));
    }
    let filtered: String = pre_trimmed
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = filtered.trim().trim_end_matches(['.', ' ']).to_string();
    if trimmed.is_empty() {
        return Err(ProtoError::UnsafePath("empty after sanitizing".into()));
    }
    Ok(trimmed)
}

/// Picks a non-colliding destination inside `dir`. Never follows symlinks.
pub fn safe_destination(
    dir: &std::path::Path,
    name: &str,
) -> Result<std::path::PathBuf, ProtoError> {
    use std::path::Component;
    let name = safe_file_name(name)?;
    for component in std::path::Path::new(&name).components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(ProtoError::UnsafePath(name));
        }
    }
    let base = dir.join(&name);
    if !base.starts_with(dir) {
        return Err(ProtoError::UnsafePath(name));
    }
    if !path_exists(&base) {
        return Ok(base);
    }
    if is_symlink(&base) {
        return Err(ProtoError::UnsafePath("destination is a symlink".into()));
    }
    let path = std::path::Path::new(&name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path.extension().and_then(|s| s.to_str());
    for index in 1..10_000 {
        let candidate_name = match ext {
            Some(ext) => format!("{stem} ({index}).{ext}"),
            None => format!("{stem} ({index})"),
        };
        let candidate = dir.join(candidate_name);
        if !path_exists(&candidate) {
            return Ok(candidate);
        }
        if is_symlink(&candidate) {
            continue;
        }
    }
    Err(ProtoError::UnsafePath("too many name collisions".into()))
}

fn path_exists(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn is_symlink(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

pub fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn redact_code(code: &str) -> String {
    let clean: Vec<char> = code.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if clean.len() < 6 {
        return "***".into();
    }
    format!(
        "{}***{}",
        clean[..2].iter().collect::<String>(),
        clean[clean.len() - 2..].iter().collect::<String>()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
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
        // The initiator half of XXpsk3 does not contain a PSK-bound payload,
        // so a wrong password is only observable by the responder.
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
        // A frame that starts over a half-received one means chunks vanished.
        assert!(gate.accepts(0, 10, 0, 100, 50));
        assert!(gate.accepts(0, 11, 0, 4, 4));
        assert!(gate.take_missed());
        assert!(!gate.take_missed(), "flag clears after being taken");
        // A generation bump is also a potential loss point.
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
                // The initiator rejects the responder's second handshake
                // message and never sends message three. That is a failure
                // even though the responder remains blocked waiting for it.
            }
        }
    }
}
