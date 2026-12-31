//! 协议编解码、帧分片重组、剪贴板图片重组与安全文件名工具（对应 Java 工程中的 protocol.codec）。

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::protocol_config::{
    CLIPBOARD_IMAGE_CHUNK, CLIPBOARD_IMAGE_TIMEOUT_MS, MAX_CONTROL_MESSAGE, MAX_FRAME_BYTES,
    MAX_IMAGE_CLIPBOARD, MAX_IMAGE_CLIPBOARD_PIXELS, MAX_INFLIGHT_FRAMES,
    MAX_INFLIGHT_FRAME_BYTES, MAX_PLAIN_FRAME_CHUNK,
};
use crate::model::error::ProtoError;
use crate::model::protocol_dto::{Codec, ControlMessage, HostMessage};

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


#[async_trait]
pub trait MessageWire: Send {
    async fn send(&mut self, data: Vec<u8>) -> Result<(), ProtoError>;
    async fn recv(&mut self) -> Result<Vec<u8>, ProtoError>;
}

/// 在面向消息的双工链路上运行 Noise XXpsk3 握手。

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledFrame {
    pub seq: u64,
    pub monitor_id: u32,
    pub codec: Codec,
    /// 此帧所携带载荷的解码后图像宽度。完整帧时等于画布宽度；
    /// 局部更新时等于 `rect.width`。
    pub width: u32,
    /// 此帧所携带载荷的解码后图像高度。
    pub height: u32,
    pub timestamp_ms: u64,
    pub keyframe: bool,
    pub data: Vec<u8>,
    /// `None` 表示完整帧载荷；`Some` 表示局部更新，画布边界为 `rect.frame_width` × `rect.frame_height`。
    pub rect: Option<FrameRectInfo>,
}

impl AssembledFrame {
    /// 能够重定义整个画布的载荷：既可能是完整帧，也可能是恰好覆盖
    /// 整个画布的局部更新。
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

/// 单个局部区域帧载荷对应的画布边界与放置位置。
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
pub(crate) struct InflightFrame {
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
    pub(crate) frames: Vec<(u64, InflightFrame)>,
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
                    // 随实际到达的分片按需增长。通告 8 MiB 的帧时
                    // 不能立即预分配 8 MiB 内存。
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

    /// 移除停留时间超过 `max_age_ms` 的帧，并返回被丢弃的未完成帧数量，
    /// 以便调用方请求关键帧。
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

/// 已完整重组的剪贴板图片：包含编码后的 PNG 字节以及解码后的图像尺寸。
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

/// 在双向重组分片后的 `ClipboardImage` 消息。
///
/// 分片必须按顺序到达（与文件分片一致），且重组完成的载荷必须以 PNG 签名开头，
/// 以防对端诱导接收方将任意字节交给图像解码器处理。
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
            // 新图片可以从偏移 0 覆盖陈旧图片；
            // 除此之外的情况均视为重复分片或协议违规。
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

/// 将编码后的剪贴板图片拆分为有序分片，每个分片标记其字节偏移。
/// 载荷大小必须不超过 [`MAX_IMAGE_CLIPBOARD`]。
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

/// 在到达 [`FrameAssembler`] 之前丢弃重复或过期的帧分片。
///
/// 单帧可能被拆分为多个分片，因此门控器会跟踪当前正在接收的帧。
/// 已完成帧构成高水位线：低于或等于该序号的任何分片都视为重复。
/// 当数据面代次推进时，即使序列号看起来是新的，也会拒绝来自旧代次的分片。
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
            // 路径切换可能会丢失在途分片；被控端随后会补发完整关键帧，
            // 但主动请求重同步是低成本的保险措施。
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
                // 上一帧尚未收齐，下一帧便已开始；其剩余分片已丢失。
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

    /// 自上次调用以来是否丢失过分片。返回 `true` 时，调用方应向被控端
    /// 请求完整关键帧重同步。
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

/// 将对端提供的文件名清洗为单个安全的路径分量。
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

/// 在 `dir` 内选择一个不冲突的目标路径。绝不跟随符号链接。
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
