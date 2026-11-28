//! Wire protocol and cryptography shared by every Aurora Desk component.

use std::fmt;

use argon2::{Algorithm, Argon2, Params, Version};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use snow::{Builder, TransportState};
use thiserror::Error;
use zeroize::Zeroizing;

pub const PROTOCOL_VERSION: u16 = 1;
pub const MAX_CONTROL_MESSAGE: usize = 16 * 1024;
pub const MAX_WS_MESSAGE: usize = 2 * 1024 * 1024;
pub const MAX_WIRE_PAYLOAD: usize = 60 * 1024;
pub const MAX_FRAME_CHUNK: usize = 60 * 1024;
pub const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_INFLIGHT_FRAMES: usize = 4;
pub const MAX_FILE_CHUNK: usize = 64 * 1024;
pub const MAX_FILE_SIZE: u64 = 4 * 1024 * 1024 * 1024;
pub const MAX_TEXT_CLIPBOARD: usize = 1024 * 1024;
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
pub const CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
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
            quality: 72,
            max_width: 1600,
            target_fps: 20,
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
    },
    RequestKeyframe,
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
    ClipboardImage {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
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
    Ping {
        sequence: u64,
    },
    Bye,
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
    FrameChunk {
        seq: u64,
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
    ClipboardText {
        text: String,
    },
    ClipboardImage {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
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
    format!("{}-{}-{}", &raw[0..3], &raw[3..6], &raw[6..9])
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
    Ok(format!(
        "{}-{}-{}",
        &clean[0..3],
        &clean[3..6],
        &clean[6..9]
    ))
}

pub fn validate_password(password: &str) -> Result<(), ProtoError> {
    let count = password.chars().count();
    if count < PASSWORD_MIN_LEN || count > PASSWORD_MAX_LEN {
        return Err(ProtoError::InvalidPassword);
    }
    if password.chars().all(|c| c.is_ascii_digit())
        || password
            .chars()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            < 3
    {
        return Err(ProtoError::InvalidPassword);
    }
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
        if plaintext.len() + 16 > 65_535 {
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
        let mut out = vec![0_u8; ciphertext.len().saturating_sub(16)];
        let len = self
            .transport
            .read_message(ciphertext, &mut out)
            .map_err(|err| ProtoError::Crypto(err.to_string()))?;
        out.truncate(len);
        Ok(out)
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
    let psk = derive_psk(password, code)?;
    let params = NOISE_PARAMS
        .parse()
        .map_err(|err: snow::Error| ProtoError::Crypto(err.to_string()))?;
    let builder = Builder::new(params);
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
    wire.send(buf[..len].to_vec()).await?;
    let reply = wire.recv().await?;
    noise
        .read_message(&reply, &mut buf)
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;
    let len = noise
        .write_message(&[], &mut buf)
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;
    wire.send(buf[..len].to_vec()).await?;
    let transport = noise
        .into_transport_mode()
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;
    Ok(SecureSession::new(transport))
}

pub async fn handshake_responder<W: MessageWire>(
    password: &str,
    code: &str,
    wire: &mut W,
) -> Result<SecureSession, ProtoError> {
    let psk = derive_psk(password, code)?;
    let params = NOISE_PARAMS
        .parse()
        .map_err(|err: snow::Error| ProtoError::Crypto(err.to_string()))?;
    let builder = Builder::new(params);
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
    noise
        .read_message(&third, &mut buf)
        .map_err(|err| ProtoError::Crypto(err.to_string()))?;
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
    pub width: u32,
    pub height: u32,
    pub timestamp_ms: u64,
    pub keyframe: bool,
    pub data: Vec<u8>,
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
        let HostMessage::FrameChunk {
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
        } = message
        else {
            return Err(ProtoError::Protocol("not a frame chunk".into()));
        };
        let total_len = total_len as usize;
        if total_len == 0 || total_len > MAX_FRAME_BYTES || data.len() > MAX_FRAME_CHUNK {
            return Err(ProtoError::TooLarge);
        }
        if offset as usize > total_len || offset as usize + data.len() > total_len {
            return Err(ProtoError::Protocol("chunk outside frame bounds".into()));
        }
        if !self.frames.iter().any(|(id, _)| *id == seq) {
            if self.frames.len() >= MAX_INFLIGHT_FRAMES {
                let oldest = self
                    .frames
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, (_, frame))| frame.started_ms)
                    .map(|(index, _)| index)
                    .unwrap_or(0);
                self.frames.remove(oldest);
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
                    data: Vec::with_capacity(total_len.min(MAX_FRAME_BYTES)),
                    started_ms: now_ms,
                },
            ));
        }
        let index = self
            .frames
            .iter()
            .position(|(id, _)| *id == seq)
            .ok_or_else(|| ProtoError::Protocol("frame disappeared".into()))?;
        let frame = &mut self.frames[index].1;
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
        }))
    }

    pub fn sweep(&mut self, now_ms: u64, max_age_ms: u64) {
        self.frames
            .retain(|(_, frame)| now_ms.saturating_sub(frame.started_ms) <= max_age_ms);
    }

    pub fn clear(&mut self) {
        self.frames.clear();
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
        assert_eq!(code.len(), 11);
        let normalized = normalize_code(&code.to_lowercase()).unwrap();
        assert_eq!(normalized, code);
        let compact = code.replace('-', "");
        assert_eq!(normalize_code(&compact).unwrap(), code);
        assert!(normalize_code("ABC").is_err());
        assert!(normalize_code("000-000-000").is_err());
        assert!(normalize_code("ABCD-EFG-HIJ").is_err());
    }

    #[test]
    fn generated_passwords_have_expected_entropy_shape() {
        let password = generate_password();
        assert_eq!(password.len(), PASSWORD_LEN);
        assert!(password.chars().any(|c| c.is_ascii_lowercase()));
        assert!(password.chars().any(|c| c.is_ascii_uppercase()));
        assert!(password.chars().any(|c| c.is_ascii_digit()));
        assert!(validate_password(&password).is_ok());
        assert!(validate_password("short").is_err());
        assert!(validate_password("123456789012").is_err());
        assert!(validate_password("aaaaaaaaaaaa").is_err());
        assert!(validate_password("correct horse battery").is_ok());
        assert_ne!(generate_password(), generate_password());
    }

    #[test]
    fn password_derivation_is_stable_and_salt_bound() {
        let first = derive_psk("correct horse battery", "ABC-DEF-GHJ").unwrap();
        let second = derive_psk("correct horse battery", "ABC-DEF-GHJ").unwrap();
        let other = derive_psk("correct horse battery!", "ABC-DEF-GHJ").unwrap();
        let other_room = derive_psk("correct horse battery", "ABC-DEF-GHK").unwrap();
        assert_eq!(first.as_ref(), second.as_ref());
        assert_ne!(first.as_ref(), other.as_ref());
        assert_ne!(first.as_ref(), other_room.as_ref());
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
        let a = room_id_for_code("ABC-DEF-GHJ").unwrap();
        let b = room_id_for_code("abc def ghj").unwrap();
        let c = room_id_for_code("ABC-DEF-GHK").unwrap();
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
    fn oversized_control_message_is_rejected() {
        let message = ControlMessage::ClipboardText {
            text: "x".repeat(MAX_CONTROL_MESSAGE + 32),
        };
        assert!(matches!(
            encode_control(&message),
            Err(ProtoError::TooLarge)
        ));
    }

    #[tokio::test]
    async fn matching_passwords_complete_a_handshake() {
        let (a_tx, a_rx) = mpsc::unbounded_channel();
        let (b_tx, b_rx) = mpsc::unbounded_channel();
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx };
        let mut host = MemoryWire { tx: b_tx, rx: a_rx };
        let (controller_session, host_session) = tokio::join!(
            handshake_initiator("correct horse battery", "ABC-DEF-GHJ", &mut controller),
            handshake_responder("correct horse battery", "ABC-DEF-GHJ", &mut host)
        );
        let mut controller_session = controller_session.unwrap();
        let mut host_session = host_session.unwrap();
        let sealed = controller_session.seal(b"hello aurora").unwrap();
        assert_ne!(&sealed, b"hello aurora");
        assert_eq!(host_session.open(&sealed).unwrap(), b"hello aurora");
    }

    #[tokio::test]
    async fn wrong_password_fails_the_handshake() {
        let (a_tx, a_rx) = mpsc::unbounded_channel();
        let (b_tx, b_rx) = mpsc::unbounded_channel();
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx };
        let mut host = MemoryWire { tx: b_tx, rx: a_rx };
        let (controller_result, host_result) = tokio::join!(
            handshake_initiator("wrong password", "ABC-DEF-GHJ", &mut controller),
            handshake_responder("correct horse battery", "ABC-DEF-GHJ", &mut host)
        );
        assert!(controller_result.is_err() || host_result.is_err());
    }

    #[test]
    fn frame_assembler_reassembles_chunks_and_rejects_bad_offsets() {
        let mut assembler = FrameAssembler::new();
        let chunk = |offset: u32, data: &[u8]| HostMessage::FrameChunk {
            seq: 7,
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
    fn frame_assembler_bound_is_enforced() {
        let mut assembler = FrameAssembler::new();
        for seq in 0..(MAX_INFLIGHT_FRAMES as u64 + 2) {
            let message = HostMessage::FrameChunk {
                seq,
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
}
