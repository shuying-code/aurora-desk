//! 协议编解码、帧分片重组、剪贴板图片重组与安全文件名工具（对应 Java 工程中的 protocol.codec）。

use async_trait::async_trait; // 引入模块 async_trait::async_trait
use serde::{Deserialize, Serialize}; // 引入模块 serde::
use sha2::{Digest, Sha256}; // 引入模块 sha2::

use crate::config::protocol_config::{ // 引入模块 crate::config::protocol_config::
    CLIPBOARD_IMAGE_CHUNK, CLIPBOARD_IMAGE_TIMEOUT_MS, MAX_CONTROL_MESSAGE, MAX_FRAME_BYTES, // 构造或分支 CLIPBOARD_IMAGE_CHUNK
    MAX_IMAGE_CLIPBOARD, MAX_IMAGE_CLIPBOARD_PIXELS, MAX_INFLIGHT_FRAMES, // 构造或分支 MAX_IMAGE_CLIPBOARD
    MAX_INFLIGHT_FRAME_BYTES, MAX_PLAIN_FRAME_CHUNK, // 构造或分支 MAX_INFLIGHT_FRAME_BYTES
}; // 结束代码块
use crate::model::error::ProtoError; // 引入模块 crate::model::error::ProtoError
use crate::model::protocol_dto::{Codec, ControlMessage, HostMessage}; // 引入模块 crate::model::protocol_dto::

pub fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, ProtoError> { // 定义公开函数 encode
    bincode::serialize(value).map_err(|err| ProtoError::Codec(err.to_string())) // 字段/参数 bincode
} // 结束代码块

pub fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, ProtoError> { // 定义公开函数 decode
    bincode::deserialize(bytes).map_err(|err| ProtoError::Codec(err.to_string())) // 字段/参数 bincode
} // 结束代码块

pub fn encode_control(message: &ControlMessage) -> Result<Vec<u8>, ProtoError> { // 定义公开函数 encode_control
    let bytes = encode(message)?; // 绑定变量 bytes
    if bytes.len() > MAX_CONTROL_MESSAGE { // 条件判断
        return Err(ProtoError::TooLarge); // 返回结果
    } // 结束代码块
    Ok(bytes) // 返回成功结果
} // 结束代码块

pub fn encode_host(message: &HostMessage) -> Result<Vec<u8>, ProtoError> { // 定义公开函数 encode_host
    encode(message) // 调用 encode
} // 结束代码块

pub fn decode_control(bytes: &[u8]) -> Result<ControlMessage, ProtoError> { // 定义公开函数 decode_control
    if bytes.len() > MAX_CONTROL_MESSAGE { // 条件判断
        return Err(ProtoError::TooLarge); // 返回结果
    } // 结束代码块
    decode(bytes) // 调用 decode
} // 结束代码块

pub fn decode_host(bytes: &[u8]) -> Result<HostMessage, ProtoError> { // 定义公开函数 decode_host
    decode(bytes) // 调用 decode
} // 结束代码块


#[async_trait] // 启用异步特征支持
pub trait MessageWire: Send { // 定义特征 MessageWire
    async fn send(&mut self, data: Vec<u8>) -> Result<(), ProtoError>; // 定义异步函数 send
    async fn recv(&mut self) -> Result<Vec<u8>, ProtoError>; // 定义异步函数 recv
} // 结束代码块

/// 在面向消息的双工链路上运行 Noise XXpsk3 握手。

#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub struct AssembledFrame { // 定义结构体 AssembledFrame
    pub seq: u64, // 字段/参数 seq
    pub monitor_id: u32, // 字段/参数 monitor_id
    pub codec: Codec, // 字段/参数 codec
    /// 此帧所携带载荷的解码后图像宽度。完整帧时等于画布宽度；
    /// 局部更新时等于 `rect.width`。
    pub width: u32, // 字段/参数 width
    /// 此帧所携带载荷的解码后图像高度。
    pub height: u32, // 字段/参数 height
    pub timestamp_ms: u64, // 字段/参数 timestamp_ms
    pub keyframe: bool, // 字段/参数 keyframe
    pub data: Vec<u8>, // 字段/参数 data
    /// `None` 表示完整帧载荷；`Some` 表示局部更新，画布边界为 `rect.frame_width` × `rect.frame_height`。
    pub rect: Option<FrameRectInfo>, // 字段/参数 rect
} // 结束代码块

impl AssembledFrame { // 实现方法或特征
    /// 能够重定义整个画布的载荷：既可能是完整帧，也可能是恰好覆盖
    /// 整个画布的局部更新。
    pub fn is_full_frame(&self) -> bool { // 定义公开函数 is_full_frame
        match self.rect { // 模式匹配分支
            None => true, // 匹配分支处理
            Some(rect) => { // 构造有值选项
                rect.x == 0 // 执行语句
                    && rect.y == 0 // 执行语句
                    && rect.width == rect.frame_width // 执行语句
                    && rect.height == rect.frame_height // 执行语句
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 单个局部区域帧载荷对应的画布边界与放置位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
pub struct FrameRectInfo { // 定义结构体 FrameRectInfo
    pub frame_width: u32, // 字段/参数 frame_width
    pub frame_height: u32, // 字段/参数 frame_height
    pub x: u32, // 字段/参数 x
    pub y: u32, // 字段/参数 y
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
} // 结束代码块

#[derive(Debug)] // 派生常用特征实现
pub(crate) struct InflightFrame { // 定义结构体 InflightFrame
    monitor_id: u32, // 字段/参数 monitor_id
    codec: Codec, // 字段/参数 codec
    width: u32, // 字段/参数 width
    height: u32, // 字段/参数 height
    timestamp_ms: u64, // 字段/参数 timestamp_ms
    keyframe: bool, // 字段/参数 keyframe
    total_len: usize, // 字段/参数 total_len
    next_offset: usize, // 字段/参数 next_offset
    data: Vec<u8>, // 字段/参数 data
    started_ms: u64, // 字段/参数 started_ms
    rect: Option<FrameRectInfo>, // 字段/参数 rect
} // 结束代码块

impl InflightFrame { // 实现方法或特征
    fn matches_metadata( // 定义函数 matches_metadata
        &self, // 执行语句
        monitor_id: u32, // 字段/参数 monitor_id
        codec: Codec, // 字段/参数 codec
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        timestamp_ms: u64, // 字段/参数 timestamp_ms
        keyframe: bool, // 字段/参数 keyframe
        total_len: usize, // 字段/参数 total_len
        rect: Option<FrameRectInfo>, // 字段/参数 rect
    ) -> bool { // 执行语句
        self.monitor_id == monitor_id // 执行语句
            && self.codec == codec // 执行语句
            && self.width == width // 执行语句
            && self.height == height // 执行语句
            && self.timestamp_ms == timestamp_ms // 执行语句
            && self.keyframe == keyframe // 执行语句
            && self.total_len == total_len // 执行语句
            && self.rect == rect // 执行语句
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Default)] // 派生常用特征实现
pub struct FrameAssembler { // 定义结构体 FrameAssembler
    pub(crate) frames: Vec<(u64, InflightFrame)>, // 字段/参数 frames
} // 结束代码块

impl FrameAssembler { // 实现方法或特征
    pub fn new() -> Self { // 定义公开函数 new
        Self::default() // 执行语句
    } // 结束代码块

    pub fn push( // 定义公开函数 push
        &mut self, // 执行语句
        message: HostMessage, // 字段/参数 message
        now_ms: u64, // 字段/参数 now_ms
    ) -> Result<Option<AssembledFrame>, ProtoError> { // 执行语句
        let ( // 解构绑定变量
            seq, // 传入或列举 seq
            monitor_id, // 传入或列举 monitor_id
            codec, // 传入或列举 codec
            width, // 传入或列举 width
            height, // 传入或列举 height
            timestamp_ms, // 传入或列举 timestamp_ms
            keyframe, // 传入或列举 keyframe
            total_len, // 传入或列举 total_len
            offset, // 传入或列举 offset
            data, // 传入或列举 data
            rect, // 传入或列举 rect
        ) = match message { // 赋值 )
            HostMessage::FrameChunk { // 执行语句
                seq, // 传入或列举 seq
                generation: _, // 字段/参数 generation
                monitor_id, // 传入或列举 monitor_id
                codec, // 传入或列举 codec
                width, // 传入或列举 width
                height, // 传入或列举 height
                timestamp_ms, // 传入或列举 timestamp_ms
                keyframe, // 传入或列举 keyframe
                total_len, // 传入或列举 total_len
                offset, // 传入或列举 offset
                data, // 传入或列举 data
            } => ( // 匹配分支处理
                seq, // 传入或列举 seq
                monitor_id, // 传入或列举 monitor_id
                codec, // 传入或列举 codec
                width, // 传入或列举 width
                height, // 传入或列举 height
                timestamp_ms, // 传入或列举 timestamp_ms
                keyframe, // 传入或列举 keyframe
                total_len, // 传入或列举 total_len
                offset, // 传入或列举 offset
                data, // 传入或列举 data
                None, // 空选项值
            ), // 结束代码块
            HostMessage::FrameRect { // 执行语句
                seq, // 传入或列举 seq
                generation: _, // 字段/参数 generation
                monitor_id, // 传入或列举 monitor_id
                codec, // 传入或列举 codec
                frame_width, // 传入或列举 frame_width
                frame_height, // 传入或列举 frame_height
                x, // 传入或列举 x
                y, // 传入或列举 y
                width, // 传入或列举 width
                height, // 传入或列举 height
                timestamp_ms, // 传入或列举 timestamp_ms
                keyframe, // 传入或列举 keyframe
                total_len, // 传入或列举 total_len
                offset, // 传入或列举 offset
                data, // 传入或列举 data
            } => ( // 匹配分支处理
                seq, // 传入或列举 seq
                monitor_id, // 传入或列举 monitor_id
                codec, // 传入或列举 codec
                width, // 传入或列举 width
                height, // 传入或列举 height
                timestamp_ms, // 传入或列举 timestamp_ms
                keyframe, // 传入或列举 keyframe
                total_len, // 传入或列举 total_len
                offset, // 传入或列举 offset
                data, // 传入或列举 data
                Some(FrameRectInfo { // 构造有值选项
                    frame_width, // 传入或列举 frame_width
                    frame_height, // 传入或列举 frame_height
                    x, // 传入或列举 x
                    y, // 传入或列举 y
                    width, // 传入或列举 width
                    height, // 传入或列举 height
                }), // 执行语句
            ), // 结束代码块
            _ => return Err(ProtoError::Protocol("not a frame payload".into())), // 匹配分支处理
        }; // 结束代码块
        // V2 支持 H.264 长 GOP P 帧（keyframe=false）与 IDR 关键帧（keyframe=true），
        // 仍严格禁止局部矩形并要求偶数宽高。
        if codec == Codec::H264 // 条件判断
            && (rect.is_some() // 执行语句
                || width % 2 != 0 // 执行语句
                || height % 2 != 0 // 执行语句
                || !(2..=7680).contains(&width) // 执行语句
                || !(2..=4320).contains(&height)) // 执行语句
        { // 开始代码块
            return Err(ProtoError::Protocol( // 返回结果
                "invalid H.264 frame metadata".into(), // 执行语句
            )); // 执行语句
        } // 结束代码块
        if let Some(rect) = rect { // 模式匹配条件分支
            if rect.frame_width == 0 // 条件判断
                || rect.frame_height == 0 // 执行语句
                || rect.width == 0 // 执行语句
                || rect.height == 0 // 执行语句
                || rect.x.saturating_add(rect.width) > rect.frame_width // 执行语句
                || rect.y.saturating_add(rect.height) > rect.frame_height // 执行语句
                || width != rect.width // 执行语句
                || height != rect.height // 执行语句
            { // 开始代码块
                return Err(ProtoError::Protocol( // 返回结果
                    "frame rect out of canvas bounds".into(), // 执行语句
                )); // 执行语句
            } // 结束代码块
        }; // 结束代码块
        let total_len = total_len as usize; // 绑定变量 total_len
        if total_len == 0 || total_len > MAX_FRAME_BYTES || data.len() > MAX_PLAIN_FRAME_CHUNK { // 条件判断
            return Err(ProtoError::TooLarge); // 返回结果
        } // 结束代码块
        if data.is_empty() { // 条件判断
            return Err(ProtoError::Protocol("empty frame chunk".into())); // 返回结果
        } // 结束代码块
        if offset as usize > total_len || offset as usize + data.len() > total_len { // 条件判断
            return Err(ProtoError::Protocol("chunk outside frame bounds".into())); // 返回结果
        } // 结束代码块
        if !self.frames.iter().any(|(id, _)| *id == seq) { // 条件判断
            let mut pending_bytes: usize = // 声明可变变量 pending_bytes
                self.frames.iter().map(|(_, frame)| frame.total_len).sum(); // 执行语句
            while !self.frames.is_empty() // 条件循环
                && (self.frames.len() >= MAX_INFLIGHT_FRAMES // 执行语句
                    || pending_bytes.saturating_add(total_len) > MAX_INFLIGHT_FRAME_BYTES) // 执行语句
            { // 开始代码块
                let oldest = self // 绑定变量 oldest
                    .frames // 调用方法 frames
                    .iter() // 调用方法 iter
                    .enumerate() // 调用方法 enumerate
                    .min_by_key(|(_, (_, frame))| frame.started_ms) // 调用方法 min_by_key
                    .map(|(index, _)| index) // 映射转换值
                    .unwrap_or(0); // 调用方法 unwrap_or
                let (_, expired) = self.frames.remove(oldest); // 解构绑定变量
                pending_bytes = pending_bytes.saturating_sub(expired.total_len); // 赋值 pending_bytes
            } // 结束代码块
            self.frames.push(( // 执行语句
                seq, // 传入或列举 seq
                InflightFrame { // 构造或分支 InflightFrame
                    monitor_id, // 传入或列举 monitor_id
                    codec, // 传入或列举 codec
                    width, // 传入或列举 width
                    height, // 传入或列举 height
                    timestamp_ms, // 传入或列举 timestamp_ms
                    keyframe, // 传入或列举 keyframe
                    total_len, // 传入或列举 total_len
                    next_offset: 0, // 字段/参数 next_offset
                    // 随实际到达的分片按需增长。通告 8 MiB 的帧时
                    // 不能立即预分配 8 MiB 内存。
                    data: Vec::with_capacity(data.len()), // 字段/参数 data
                    started_ms: now_ms, // 字段/参数 started_ms
                    rect, // 传入或列举 rect
                }, // 结束代码块
            )); // 执行语句
        } // 结束代码块
        let index = self // 绑定变量 index
            .frames // 调用方法 frames
            .iter() // 调用方法 iter
            .position(|(id, _)| *id == seq) // 调用方法 position
            .ok_or_else(|| ProtoError::Protocol("frame disappeared".into()))?; // 错误处理与转换
        let frame = &mut self.frames[index].1; // 绑定变量 frame
        if !frame.matches_metadata( // 条件判断
            monitor_id, // 传入或列举 monitor_id
            codec, // 传入或列举 codec
            width, // 传入或列举 width
            height, // 传入或列举 height
            timestamp_ms, // 传入或列举 timestamp_ms
            keyframe, // 传入或列举 keyframe
            total_len, // 传入或列举 total_len
            rect, // 传入或列举 rect
        ) { // 执行语句
            return Err(ProtoError::Protocol("frame chunk metadata mismatch".into())); // 返回结果
        } // 结束代码块
        if offset as usize != frame.next_offset { // 条件判断
            return Err(ProtoError::Protocol("out-of-order frame chunk".into())); // 返回结果
        } // 结束代码块
        frame.data.extend_from_slice(&data); // 执行语句
        frame.next_offset += data.len(); // 执行语句
        if frame.next_offset < frame.total_len { // 条件判断
            return Ok(None); // 返回结果
        } // 结束代码块
        let (_, frame) = self.frames.remove(index); // 解构绑定变量
        Ok(Some(AssembledFrame { // 返回成功结果
            seq, // 传入或列举 seq
            monitor_id: frame.monitor_id, // 字段/参数 monitor_id
            codec: frame.codec, // 字段/参数 codec
            width: frame.width, // 字段/参数 width
            height: frame.height, // 字段/参数 height
            timestamp_ms: frame.timestamp_ms, // 字段/参数 timestamp_ms
            keyframe: frame.keyframe, // 字段/参数 keyframe
            data: frame.data, // 字段/参数 data
            rect: frame.rect, // 字段/参数 rect
        })) // 执行语句
    } // 结束代码块

    /// 移除停留时间超过 `max_age_ms` 的帧，并返回被丢弃的未完成帧数量，
    /// 以便调用方请求关键帧。
    pub fn sweep(&mut self, now_ms: u64, max_age_ms: u64) -> usize { // 定义公开函数 sweep
        let before = self.frames.len(); // 绑定变量 before
        self.frames // 执行语句
            .retain(|(_, frame)| now_ms.saturating_sub(frame.started_ms) <= max_age_ms); // 调用方法 retain
        before.saturating_sub(self.frames.len()) // 执行语句
    } // 结束代码块

    pub fn clear(&mut self) { // 定义公开函数 clear
        self.frames.clear(); // 执行语句
    } // 结束代码块
} // 结束代码块

/// 已完整重组的剪贴板图片：包含编码后的 PNG 字节以及解码后的图像尺寸。
#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub struct ClipboardImageData { // 定义结构体 ClipboardImageData
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
    pub png: Vec<u8>, // 字段/参数 png
} // 结束代码块

#[derive(Debug)] // 派生常用特征实现
struct PendingClipboardImage { // 定义结构体 PendingClipboardImage
    width: u32, // 字段/参数 width
    height: u32, // 字段/参数 height
    total_len: usize, // 字段/参数 total_len
    data: Vec<u8>, // 字段/参数 data
    started_ms: u64, // 字段/参数 started_ms
} // 结束代码块

/// 在双向重组分片后的 `ClipboardImage` 消息。
///
/// 分片必须按顺序到达（与文件分片一致），且重组完成的载荷必须以 PNG 签名开头，
/// 以防对端诱导接收方将任意字节交给图像解码器处理。
#[derive(Debug, Default)] // 派生常用特征实现
pub struct ClipboardImageAssembler { // 定义结构体 ClipboardImageAssembler
    pending: Option<PendingClipboardImage>, // 字段/参数 pending
} // 结束代码块

impl ClipboardImageAssembler { // 实现方法或特征
    pub fn new() -> Self { // 定义公开函数 new
        Self::default() // 执行语句
    } // 结束代码块

    pub fn push( // 定义公开函数 push
        &mut self, // 执行语句
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        total_len: u32, // 字段/参数 total_len
        offset: u32, // 字段/参数 offset
        data: Vec<u8>, // 字段/参数 data
        now_ms: u64, // 字段/参数 now_ms
    ) -> Result<Option<ClipboardImageData>, ProtoError> { // 执行语句
        if width == 0 // 条件判断
            || height == 0 // 执行语句
            || u64::from(width) * u64::from(height) > MAX_IMAGE_CLIPBOARD_PIXELS // 执行语句
        { // 开始代码块
            return Err(ProtoError::Protocol( // 返回结果
                "clipboard image dimensions out of range".into(), // 执行语句
            )); // 执行语句
        } // 结束代码块
        let total_len = total_len as usize; // 绑定变量 total_len
        if total_len == 0 || total_len > MAX_IMAGE_CLIPBOARD { // 条件判断
            return Err(ProtoError::TooLarge); // 返回结果
        } // 结束代码块
        if data.is_empty() || data.len() > CLIPBOARD_IMAGE_CHUNK { // 条件判断
            return Err(ProtoError::TooLarge); // 返回结果
        } // 结束代码块
        let offset = offset as usize; // 绑定变量 offset
        let expected = self.pending.as_ref().map(|pending| pending.data.len()); // 绑定变量 expected
        let mismatch = self.pending.as_ref().is_some_and(|pending| { // 绑定变量 mismatch
            pending.width != width || pending.height != height || pending.total_len != total_len // 执行语句
        }); // 结束代码块
        if offset != expected.unwrap_or(0) || mismatch { // 条件判断
            // 新图片可以从偏移 0 覆盖陈旧图片；
            // 除此之外的情况均视为重复分片或协议违规。
            if offset == 0 { // 条件判断
                self.pending = None; // 赋值 self.pending
            } else { // 否则分支
                return Err(ProtoError::Protocol( // 返回结果
                    "clipboard image chunks out of order".into(), // 执行语句
                )); // 执行语句
            } // 结束代码块
        } // 结束代码块
        if offset.saturating_add(data.len()) > total_len { // 条件判断
            return Err(ProtoError::Protocol( // 返回结果
                "clipboard chunk outside image bounds".into(), // 执行语句
            )); // 执行语句
        } // 结束代码块
        let mut pending = match self.pending.take() { // 声明可变变量 pending
            Some(pending) => pending, // 构造有值选项
            None => PendingClipboardImage { // 匹配分支处理
                width, // 传入或列举 width
                height, // 传入或列举 height
                total_len, // 传入或列举 total_len
                data: Vec::with_capacity(total_len), // 字段/参数 data
                started_ms: now_ms, // 字段/参数 started_ms
            }, // 结束代码块
        }; // 结束代码块
        pending.data.extend_from_slice(&data); // 执行语句
        let complete = pending.data.len() == pending.total_len; // 绑定变量 complete
        if !complete { // 条件判断
            self.pending = Some(pending); // 赋值 self.pending
            return Ok(None); // 返回结果
        } // 结束代码块
        const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n"; // 定义常量 PNG_SIGNATURE
        if !pending.data.starts_with(PNG_SIGNATURE) { // 条件判断
            return Err(ProtoError::Protocol( // 返回结果
                "clipboard image payload is not PNG".into(), // 执行语句
            )); // 执行语句
        } // 结束代码块
        Ok(Some(ClipboardImageData { // 返回成功结果
            width: pending.width, // 字段/参数 width
            height: pending.height, // 字段/参数 height
            png: pending.data, // 字段/参数 png
        })) // 执行语句
    } // 结束代码块

    pub fn sweep(&mut self, now_ms: u64) { // 定义公开函数 sweep
        if self.pending.as_ref().is_some_and(|pending| { // 条件判断
            now_ms.saturating_sub(pending.started_ms) > CLIPBOARD_IMAGE_TIMEOUT_MS // 执行语句
        }) { // 执行语句
            self.pending = None; // 赋值 self.pending
        } // 结束代码块
    } // 结束代码块

    pub fn clear(&mut self) { // 定义公开函数 clear
        self.pending = None; // 赋值 self.pending
    } // 结束代码块
} // 结束代码块

/// 将编码后的剪贴板图片拆分为有序分片，每个分片标记其字节偏移。
/// 载荷大小必须不超过 [`MAX_IMAGE_CLIPBOARD`]。
pub fn image_chunks(data: &[u8]) -> Result<Vec<(u32, Vec<u8>)>, ProtoError> { // 定义公开函数 image_chunks
    if data.is_empty() || data.len() > MAX_IMAGE_CLIPBOARD { // 条件判断
        return Err(ProtoError::TooLarge); // 返回结果
    } // 结束代码块
    let mut chunks = Vec::with_capacity(data.len().div_ceil(CLIPBOARD_IMAGE_CHUNK)); // 声明可变变量 chunks
    let mut offset = 0_usize; // 声明可变变量 offset
    while offset < data.len() { // 条件循环
        let end = (offset + CLIPBOARD_IMAGE_CHUNK).min(data.len()); // 绑定变量 end
        chunks.push((offset as u32, data[offset..end].to_vec())); // 执行语句
        offset = end; // 赋值 offset
    } // 结束代码块
    Ok(chunks) // 返回成功结果
} // 结束代码块

/// 在到达 [`FrameAssembler`] 之前丢弃重复或过期的帧分片。
///
/// 单帧可能被拆分为多个分片，因此门控器会跟踪当前正在接收的帧。
/// 已完成帧构成高水位线：低于或等于该序号的任何分片都视为重复。
/// 当数据面代次推进时，即使序列号看起来是新的，也会拒绝来自旧代次的分片。
#[derive(Debug, Default)] // 派生常用特征实现
pub struct FrameGate { // 定义结构体 FrameGate
    generation: u32, // 字段/参数 generation
    last_completed_seq: u64, // 字段/参数 last_completed_seq
    active_seq: Option<u64>, // 字段/参数 active_seq
    active_next_offset: u32, // 字段/参数 active_next_offset
    missed: bool, // 字段/参数 missed
} // 结束代码块

impl FrameGate { // 实现方法或特征
    pub fn new() -> Self { // 定义公开函数 new
        Self::default() // 执行语句
    } // 结束代码块

    pub fn accepts( // 定义公开函数 accepts
        &mut self, // 执行语句
        generation: u32, // 字段/参数 generation
        seq: u64, // 字段/参数 seq
        offset: u32, // 字段/参数 offset
        total_len: u32, // 字段/参数 total_len
        data_len: usize, // 字段/参数 data_len
    ) -> bool { // 执行语句
        if total_len == 0 || data_len == 0 { // 条件判断
            return false; // 返回结果
        } // 结束代码块
        if generation < self.generation { // 条件判断
            return false; // 返回结果
        } // 结束代码块
        if generation > self.generation { // 条件判断
            // 路径切换可能会丢失在途分片；被控端随后会补发完整关键帧，
            // 但主动请求重同步是低成本的保险措施。
            self.missed = true; // 赋值 self.missed
            self.generation = generation; // 赋值 self.generation
            self.active_seq = None; // 赋值 self.active_seq
            self.active_next_offset = 0; // 赋值 self.active_next_offset
        } // 结束代码块
        if seq <= self.last_completed_seq { // 条件判断
            return false; // 返回结果
        } // 结束代码块
        match self.active_seq { // 模式匹配分支
            Some(active) if seq < active => return false, // 构造有值选项
            Some(active) if seq > active => { // 构造有值选项
                // 上一帧尚未收齐，下一帧便已开始；其剩余分片已丢失。
                self.missed = true; // 赋值 self.missed
                self.active_seq = Some(seq); // 赋值 self.active_seq
                self.active_next_offset = 0; // 赋值 self.active_next_offset
            } // 结束代码块
            Some(_) => {} // 构造有值选项
            None => { // 匹配分支处理
                self.active_seq = Some(seq); // 赋值 self.active_seq
                self.active_next_offset = 0; // 赋值 self.active_next_offset
            } // 结束代码块
        } // 结束代码块
        if offset != self.active_next_offset { // 条件判断
            self.missed = true; // 赋值 self.missed
            return false; // 返回结果
        } // 结束代码块
        self.active_next_offset = self.active_next_offset.saturating_add(data_len as u32); // 赋值 self.active_next_offset
        if u64::from(offset).saturating_add(data_len as u64) == u64::from(total_len) { // 条件判断
            self.last_completed_seq = seq; // 赋值 self.last_completed_seq
            self.active_seq = None; // 赋值 self.active_seq
            self.active_next_offset = 0; // 赋值 self.active_next_offset
        } // 结束代码块
        true // 布尔常量值
    } // 结束代码块

    /// 自上次调用以来是否丢失过分片。返回 `true` 时，调用方应向被控端
    /// 请求完整关键帧重同步。
    pub fn take_missed(&mut self) -> bool { // 定义公开函数 take_missed
        let missed = self.missed; // 绑定变量 missed
        self.missed = false; // 赋值 self.missed
        missed // 执行语句
    } // 结束代码块

    pub fn reset(&mut self) { // 定义公开函数 reset
        *self = Self::default(); // 赋值 *self
    } // 结束代码块
} // 结束代码块

pub mod base64_vec { // 声明子模块 base64_vec
    use base64::{engine::general_purpose::STANDARD, Engine as _}; // 引入模块 base64::
    use serde::{Deserialize, Deserializer, Serializer}; // 引入模块 serde::

    pub fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> // 定义公开函数 serialize
    where // 泛型约束条件
        S: Serializer, // 执行语句
    { // 开始代码块
        serializer.serialize_str(&STANDARD.encode(bytes)) // 执行语句
    } // 结束代码块

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error> // 定义公开函数 deserialize
    where // 泛型约束条件
        D: Deserializer<'de>, // 执行语句
    { // 开始代码块
        let text = String::deserialize(deserializer)?; // 绑定变量 text
        STANDARD.decode(text).map_err(serde::de::Error::custom) // 执行语句
    } // 结束代码块
} // 结束代码块

pub fn fingerprint(data: &[u8]) -> String { // 定义公开函数 fingerprint
    let digest = Sha256::digest(data); // 绑定变量 digest
    hex::encode(&digest[..8]) // 字段/参数 hex
} // 结束代码块

/// 将对端提供的文件名清洗为单个安全的路径分量。
pub fn safe_file_name(input: &str) -> Result<String, ProtoError> { // 定义公开函数 safe_file_name
    if input.is_empty() || input.len() > 240 || input.contains('\0') { // 条件判断
        return Err(ProtoError::UnsafePath("invalid name length".into())); // 返回结果
    } // 结束代码块
    let normalized = input.replace('\\', "/"); // 绑定变量 normalized
    if normalized.contains('/') { // 条件判断
        return Err(ProtoError::UnsafePath(input.into())); // 返回结果
    } // 结束代码块
    let pre_trimmed = normalized.trim().trim_end_matches(['.', ' ']); // 绑定变量 pre_trimmed
    if pre_trimmed.is_empty() // 条件判断
        || pre_trimmed == "." // 执行语句
        || pre_trimmed == ".." // 执行语句
        || pre_trimmed.starts_with(".aurora-") // 执行语句
    { // 开始代码块
        return Err(ProtoError::UnsafePath(input.into())); // 返回结果
    } // 结束代码块
    let windows_reserved = [ // 绑定变量 windows_reserved
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", // 执行语句
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", // 执行语句
    ]; // 执行语句
    let stem = pre_trimmed // 绑定变量 stem
        .split('.') // 调用方法 split
        .next() // 调用方法 next
        .unwrap_or_default() // 调用方法 unwrap_or_default
        .to_ascii_uppercase(); // 调用方法 to_ascii_uppercase
    if windows_reserved.contains(&stem.as_str()) { // 条件判断
        return Err(ProtoError::UnsafePath("reserved device name".into())); // 返回结果
    } // 结束代码块
    let filtered: String = pre_trimmed // 绑定变量 filtered
        .chars() // 调用方法 chars
        .map(|c| { // 映射转换值
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { // 条件判断
                '_' // 执行语句
            } else { // 否则分支
                c // 执行语句
            } // 结束代码块
        }) // 结束代码块
        .collect(); // 收集为集合
    let trimmed = filtered.trim().trim_end_matches(['.', ' ']).to_string(); // 绑定变量 trimmed
    if trimmed.is_empty() { // 条件判断
        return Err(ProtoError::UnsafePath("empty after sanitizing".into())); // 返回结果
    } // 结束代码块
    Ok(trimmed) // 返回成功结果
} // 结束代码块

/// 在 `dir` 内选择一个不冲突的目标路径。绝不跟随符号链接。
pub fn safe_destination( // 定义公开函数 safe_destination
    dir: &std::path::Path, // 字段/参数 dir
    name: &str, // 字段/参数 name
) -> Result<std::path::PathBuf, ProtoError> { // 执行语句
    use std::path::Component; // 引入模块 std::path::Component
    let name = safe_file_name(name)?; // 绑定变量 name
    for component in std::path::Path::new(&name).components() { // 遍历循环
        if !matches!(component, Component::Normal(_)) { // 条件判断
            return Err(ProtoError::UnsafePath(name)); // 返回结果
        } // 结束代码块
    } // 结束代码块
    let base = dir.join(&name); // 绑定变量 base
    if !base.starts_with(dir) { // 条件判断
        return Err(ProtoError::UnsafePath(name)); // 返回结果
    } // 结束代码块
    if !path_exists(&base) { // 条件判断
        return Ok(base); // 返回结果
    } // 结束代码块
    if is_symlink(&base) { // 条件判断
        return Err(ProtoError::UnsafePath("destination is a symlink".into())); // 返回结果
    } // 结束代码块
    let path = std::path::Path::new(&name); // 绑定变量 path
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file"); // 绑定变量 stem
    let ext = path.extension().and_then(|s| s.to_str()); // 绑定变量 ext
    for index in 1..10_000 { // 遍历循环
        let candidate_name = match ext { // 绑定变量 candidate_name
            Some(ext) => format!("{stem} ({index}).{ext}"), // 构造有值选项
            None => format!("{stem} ({index})"), // 匹配分支处理
        }; // 结束代码块
        let candidate = dir.join(candidate_name); // 绑定变量 candidate
        if !path_exists(&candidate) { // 条件判断
            return Ok(candidate); // 返回结果
        } // 结束代码块
        if is_symlink(&candidate) { // 条件判断
            continue; // 跳过本轮继续循环
        } // 结束代码块
    } // 结束代码块
    Err(ProtoError::UnsafePath("too many name collisions".into())) // 返回错误结果
} // 结束代码块

fn path_exists(path: &std::path::Path) -> bool { // 定义函数 path_exists
    std::fs::symlink_metadata(path).is_ok() // 字段/参数 std
} // 结束代码块

fn is_symlink(path: &std::path::Path) -> bool { // 定义函数 is_symlink
    std::fs::symlink_metadata(path) // 字段/参数 std
        .map(|meta| meta.file_type().is_symlink()) // 映射转换值
        .unwrap_or(false) // 调用方法 unwrap_or
} // 结束代码块

pub fn now_ms() -> u64 { // 定义公开函数 now_ms
    use std::time::{SystemTime, UNIX_EPOCH}; // 引入模块 std::time::
    SystemTime::now() // 执行语句
        .duration_since(UNIX_EPOCH) // 调用方法 duration_since
        .unwrap_or_default() // 调用方法 unwrap_or_default
        .as_millis() as u64 // 调用方法 as_millis
} // 结束代码块

pub fn redact_code(code: &str) -> String { // 定义公开函数 redact_code
    let clean: Vec<char> = code.chars().filter(|c| c.is_ascii_alphanumeric()).collect(); // 绑定变量 clean
    if clean.len() < 6 { // 条件判断
        return "***".into(); // 返回结果
    } // 结束代码块
    format!( // 格式化字符串
        "{}***{}", // 执行语句
        clean[..2].iter().collect::<String>(), // 执行语句
        clean[clean.len() - 2..].iter().collect::<String>() // 执行语句
    ) // 结束代码块
} // 结束代码块
