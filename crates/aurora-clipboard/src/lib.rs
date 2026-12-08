use std::{
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

use aurora_proto::{MAX_IMAGE_CLIPBOARD, MAX_IMAGE_CLIPBOARD_PIXELS, MAX_TEXT_CLIPBOARD};
use image::ImageEncoder;
use tokio::sync::mpsc::{self as tokio_mpsc, error::TrySendError};
use tracing::{debug, warn};

const POLL_INTERVAL: Duration = Duration::from_millis(700);
const EVENT_QUEUE: usize = 4;
const COMMAND_QUEUE: usize = 4;
/// Images below this side are never downscaled further; when a pathological
/// payload still exceeds the byte cap the image is dropped.
const DOWNSCALE_MIN_SIDE: u32 = 64;
const DOWNSCALE_FACTOR: f32 = 0.75;

/// A clipboard bitmap in a platform-independent form: RGBA pixels encoded as
/// PNG. Lossless PNG keeps the bridge independent of platform bitmap
/// conventions (DIB/BMP on Windows, NSImage on macOS, PNG targets on X11).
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

/// Bridges the OS clipboard to an async session.
///
/// `arboard::Clipboard` is kept on a dedicated blocking thread so Windows
/// clipboard ownership and Linux selection ownership are not tied to a
/// tokio worker that may be rescheduled at any await point.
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
            // A remote peer can update the clipboard faster than the OS can
            // apply it. Drop the newest update instead of growing an
            // unbounded queue; the next poll will offer a fresher value.
            let _ = commands.try_send(Command::SetText(text));
        }
    }

    /// Queues a PNG-encoded RGBA image for writing to the OS clipboard. The
    /// worker validates and converts the payload; invalid images are dropped.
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
    // Treat the current clipboard as the baseline so enabling sync does not
    // immediately send a secret that was copied before the session started.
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

/// Validates raw RGBA pixels, encodes them as PNG and, when the payload
/// exceeds the wire cap, iteratively downscales until it fits.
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

/// Decodes a peer-provided PNG back to the RGBA bytes that `arboard` wants.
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
        // Xorshift noise defeats PNG compression, so a raw 6.8 MiB frame
        // stays above the 4 MiB cap until the downscale path kicks in.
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
