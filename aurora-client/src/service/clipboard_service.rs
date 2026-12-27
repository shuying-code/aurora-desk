//! 跨平台剪贴板文本与图片同步服务（对应 Java 工程中的 `com.aurora.client.service` 包）。

use std::{
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

use aurora_common::proto::{MAX_IMAGE_CLIPBOARD, MAX_IMAGE_CLIPBOARD_PIXELS, MAX_TEXT_CLIPBOARD};
use image::ImageEncoder;
use tokio::sync::mpsc::{self as tokio_mpsc, error::TrySendError};
use tracing::{debug, warn};

const POLL_INTERVAL: Duration = Duration::from_millis(700);
const EVENT_QUEUE: usize = 4;
const COMMAND_QUEUE: usize = 4;
/// 小于此边长的图片不再继续缩放；若畸形载荷仍超过字节上限，则直接丢弃。
const DOWNSCALE_MIN_SIDE: u32 = 64;
const DOWNSCALE_FACTOR: f32 = 0.75;

/// 平台无关格式的剪贴板位图：编码为 PNG 的 RGBA 像素。无损 PNG 使桥接层
/// 不依赖各平台的位图约定（Windows 的 DIB/BMP、macOS 的 NSImage、X11 的 PNG 目标）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardImage {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardEvent {
    Text(String),
    Image(ClipboardImage),
}

enum Command {
    SetText(String),
    SetImage(ClipboardImage),
}

/// 将操作系统剪贴板桥接到异步会话。
///
/// `arboard::Clipboard` 运行在独立的阻塞线程上，避免 Windows 剪贴板所有权和
/// Linux 选区所有权绑定到可能随时在 await 点被重新调度的 tokio 工作线程。
pub struct ClipboardBridge {
    commands: Option<mpsc::SyncSender<Command>>,
    events: Option<tokio_mpsc::Receiver<ClipboardEvent>>,
}

impl ClipboardBridge {
    pub fn start(enabled: bool) -> Self {
        #[cfg(target_os = "android")]
        {
            // Android 上 arboard 无系统剪贴板后端，且本地权限模型不允许
            // 后台轮询系统剪贴板。桥接保持"已禁用"状态：不派发、不接收。
            let _ = enabled;
            return Self {
                commands: None,
                events: None,
            };
        }
        #[cfg(not(target_os = "android"))]
        {
            if !enabled {
                return Self {
                    commands: None,
                    events: None,
                };
            }
            let (command_tx, command_rx) = mpsc::sync_channel(COMMAND_QUEUE);
            let (event_tx, event_rx) = tokio_mpsc::channel(EVENT_QUEUE);
            match thread::Builder::new()
                .name("aurora-clipboard".into())
                .spawn(move || clipboard_worker(command_rx, event_tx))
            {
                Ok(_) => Self {
                    commands: Some(command_tx),
                    events: Some(event_rx),
                },
                Err(error) => {
                    warn!(%error, "clipboard thread failed to start");
                    Self {
                        commands: None,
                        events: None,
                    }
                }
            }
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.events.is_some()
    }

    pub async fn recv(&mut self) -> Option<ClipboardEvent> {
        match self.events.as_mut() {
            Some(events) => events.recv().await,
            None => std::future::pending::<Option<ClipboardEvent>>().await,
        }
    }

    pub fn set_text(&self, text: String) {
        if !is_syncable(&text) {
            return;
        }
        if let Some(commands) = &self.commands {
            // 远端更新剪贴板的速度可能快于操作系统应用速度。此时丢弃最新更新
            // 而非让队列无限增长；下次轮询会带来更新的值。
            let _ = commands.try_send(Command::SetText(text));
        }
    }

    /// 将 PNG 编码的 RGBA 图片入队写入操作系统剪贴板。工作线程会校验并转换
    /// 载荷；无效图片将被丢弃。
    pub fn set_image(&self, image: ClipboardImage) {
        if image.png.is_empty() || image.png.len() > MAX_IMAGE_CLIPBOARD {
            return;
        }
        if let Some(commands) = &self.commands {
            let _ = commands.try_send(Command::SetImage(image));
        }
    }

    pub fn shutdown(&mut self) {
        self.commands = None;
        self.events = None;
    }
}

#[cfg(not(target_os = "android"))]
fn clipboard_worker(commands: mpsc::Receiver<Command>, events: tokio_mpsc::Sender<ClipboardEvent>) {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(error) => {
            warn!(%error, "clipboard unavailable");
            return;
        }
    };
    // 将当前剪贴板内容作为基线，避免开启同步时立刻发送会话开始前已复制的敏感内容。
    let mut last_text = clipboard.get_text().ok().filter(|text| is_syncable(text));
    let mut last_image = clipboard
        .get_image()
        .ok()
        .and_then(|image| encode_image(image.width, image.height, &image.bytes))
        .map(|image| image.png);
    loop {
        match commands.recv_timeout(POLL_INTERVAL) {
            Ok(Command::SetText(text)) => {
                if !is_syncable(&text) {
                    continue;
                }
                match clipboard.set_text(text.clone()) {
                    Ok(()) => {
                        last_text = Some(text);
                        last_image = None;
                    }
                    Err(error) => debug!(%error, "clipboard set failed"),
                }
            }
            Ok(Command::SetImage(image)) => match decode_image(&image) {
                Ok(rgba) => {
                    let data = arboard::ImageData {
                        width: image.width as usize,
                        height: image.height as usize,
                        bytes: rgba.into(),
                    };
                    match clipboard.set_image(data) {
                        Ok(()) => {
                            last_image = Some(image.png);
                            last_text = None;
                        }
                        Err(error) => debug!(%error, "clipboard image set failed"),
                    }
                }
                Err(error) => debug!(%error, "remote clipboard image rejected"),
            },
            Err(RecvTimeoutError::Timeout) => {
                let Ok(text) = clipboard.get_text() else {
                    continue;
                };
                if is_syncable(&text) && last_text.as_deref() != Some(text.as_str()) {
                    match events.try_send(ClipboardEvent::Text(text.clone())) {
                        Ok(()) => {
                            last_text = Some(text);
                            last_image = None;
                        }
                        Err(TrySendError::Full(_)) => {}
                        Err(TrySendError::Closed(_)) => return,
                    }
                    continue;
                }
                let Ok(raw) = clipboard.get_image() else {
                    continue;
                };
                let Some(image) = encode_image(raw.width, raw.height, &raw.bytes) else {
                    continue;
                };
                if last_image.as_deref() == Some(image.png.as_slice()) {
                    continue;
                }
                match events.try_send(ClipboardEvent::Image(image.clone())) {
                    Ok(()) => {
                        last_image = Some(image.png);
                        last_text = None;
                    }
                    Err(TrySendError::Full(_)) => {}
                    Err(TrySendError::Closed(_)) => return,
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// 校验原始 RGBA 像素并编码为 PNG；若载荷超过传输上限，则逐步缩小直到符合要求。
#[cfg(not(target_os = "android"))]
fn encode_image(width: usize, height: usize, rgba: &[u8]) -> Option<ClipboardImage> {
    let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
    if width == 0
        || height == 0
        || u64::from(width) * u64::from(height) > MAX_IMAGE_CLIPBOARD_PIXELS
        || rgba.len() != width as usize * height as usize * 4
    {
        return None;
    }
    let mut image = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    let mut png = encode_png(&image)?;
    while png.len() > MAX_IMAGE_CLIPBOARD {
        let new_width = (image.width() as f32 * DOWNSCALE_FACTOR).floor().max(1.0) as u32;
        let new_height = (image.height() as f32 * DOWNSCALE_FACTOR).floor().max(1.0) as u32;
        if new_width < DOWNSCALE_MIN_SIDE && new_height < DOWNSCALE_MIN_SIDE {
            warn!(
                width,
                height, "clipboard image exceeds the byte cap after downscaling"
            );
            return None;
        }
        image = image::imageops::resize(
            &image,
            new_width,
            new_height,
            image::imageops::FilterType::Triangle,
        );
        png = encode_png(&image)?;
    }
    Some(ClipboardImage {
        width: image.width(),
        height: image.height(),
        png,
    })
}

#[cfg(not(target_os = "android"))]
fn encode_png(image: &image::RgbaImage) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut bytes,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    encoder
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(bytes)
}

/// 将对端提供的 PNG 解码回 `arboard` 所需的 RGBA 字节。
#[cfg(not(target_os = "android"))]
fn decode_image(image: &ClipboardImage) -> Result<Vec<u8>, String> {
    if image.width == 0
        || image.height == 0
        || u64::from(image.width) * u64::from(image.height) > MAX_IMAGE_CLIPBOARD_PIXELS
    {
        return Err("out-of-range dimensions".into());
    }
    let decoded = image::load_from_memory(&image.png).map_err(|err| err.to_string())?;
    if decoded.width() != image.width || decoded.height() != image.height {
        return Err("dimension mismatch".into());
    }
    Ok(decoded.to_rgba8().into_raw())
}

pub fn is_syncable(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_TEXT_CLIPBOARD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_text_limits_reject_empty_and_oversized_values() {
        assert!(!is_syncable(""));
        assert!(is_syncable("hello"));
        assert!(is_syncable(&"x".repeat(MAX_TEXT_CLIPBOARD)));
        assert!(!is_syncable(&"x".repeat(MAX_TEXT_CLIPBOARD + 1)));
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn image_round_trip_is_lossless_png() {
        let mut rgba = vec![0_u8; 64 * 64 * 4];
        for y in 0..64_u32 {
            for x in 0..64_u32 {
                let index = (y * 64 + x) as usize * 4;
                rgba[index] = x as u8 * 4;
                rgba[index + 1] = y as u8 * 4;
                rgba[index + 2] = 128;
                rgba[index + 3] = 255;
            }
        }
        let encoded = encode_image(64, 64, &rgba).expect("encodes");
        assert_eq!(encoded.width, 64);
        assert_eq!(encoded.height, 64);
        assert!(!encoded.png.is_empty());
        assert!(encoded.png.len() <= MAX_IMAGE_CLIPBOARD);
        let decoded = decode_image(&encoded).expect("decodes");
        assert_eq!(decoded, rgba);
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn oversized_images_are_downscaled_under_the_cap() {
        // Xorshift 噪声会使 PNG 难以压缩，因此原始 6.8 MiB 帧在触发缩放前
        // 仍会高于 4 MiB 上限。
        const SIDE: usize = 1300;
        let mut state = 0x9E3779B9_u32;
        let mut rgba = vec![0_u8; SIDE * SIDE * 4];
        for byte in rgba.iter_mut() {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *byte = state as u8;
        }
        let image = encode_image(SIDE, SIDE, &rgba).expect("encode succeeds");
        assert!(image.png.len() <= MAX_IMAGE_CLIPBOARD);
        assert!(image.width < SIDE as u32 && image.height < SIDE as u32);
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn malformed_images_are_rejected_on_both_sides() {
        assert!(encode_image(0, 10, &[]).is_none());
        assert!(encode_image(10, 10, &[0; 10]).is_none());
        assert!(encode_image(70000, 70000, &[0; 8]).is_none());
        assert!(decode_image(&ClipboardImage {
            width: 1,
            height: 1,
            png: b"not really a png".to_vec(),
        })
        .is_err());
        assert!(decode_image(&ClipboardImage {
            width: 640,
            height: 480,
            png: vec![0; 8],
        })
        .is_err());
    }
}
