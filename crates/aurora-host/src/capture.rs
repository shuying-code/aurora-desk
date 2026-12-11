use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{anyhow, Context, Result};
use aurora_proto::{FrameRectInfo, HostInfo, MonitorInfo};
use fast_image_resize::{
    images::{Image, ImageRef},
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
};
use image::RgbaImage;
use mozjpeg::{ColorSpace, Compress};
use parking_lot::Mutex;
use xcap::Monitor;

/// Draws the local cursor as a visible indicator onto the captured image.
///
/// A shadowed dot is drawn at the cursor position so the pointer is
/// unmissable on high-resolution monitors and across display scaling.
/// The dot size scales with the captured image resolution so that it
/// stays equally prominent after downscaling — matching the visual size
/// of the controller-side pointer. The host's hardware cursor is already
/// composited into the framebuffer by the platform; this indicator adds
/// a high-contrast accent without obscuring the real cursor shape.
#[cfg(windows)]
fn draw_cursor_indicator(image: &mut RgbaImage, monitor_x: i32, monitor_y: i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return;
    }
    let rel_x = point.x - monitor_x;
    let rel_y = point.y - monitor_y;
    let (img_w, img_h) = (image.width() as i32, image.height() as i32);
    if rel_x < 0 || rel_y < 0 || rel_x >= img_w || rel_y >= img_h {
        return;
    }
    let (cx, cy) = (rel_x as u32, rel_y as u32);
    let w = img_w as u32;
    let h = img_h as u32;
    // Scale the indicator size so a ~6 px dot on a 1920×1080 monitor
    // grows to ~12 px on a 4K panel, keeping post-downscale visibility
    // consistent with the controller-side pointer.
    let base_dim = img_w.min(img_h).max(1) as u32;
    let dot = (base_dim as f32 / 320.0).round() as u32;
    let dot = dot.max(3).min(16);
    let inner = (dot.max(2) - 2).max(1);
    let offset = (dot - inner) / 2;
    // Helper to blend a pixel with alpha
    let blend = |r: u8, g: u8, b: u8, a: u8, bg: &mut [u8; 4]| {
        let fa = a as u32;
        let fb = 255 - fa;
        bg[0] = ((r as u32 * fa + bg[0] as u32 * fb) / 255) as u8;
        bg[1] = ((g as u32 * fa + bg[1] as u32 * fb) / 255) as u8;
        bg[2] = ((b as u32 * fa + bg[2] as u32 * fb) / 255) as u8;
    };
    let mut put = |x: u32, y: u32, r: u8, g: u8, b: u8, a: u8| {
        if x < w && y < h {
            let idx = ((y * w + x) * 4) as usize;
            let px = image.as_mut();
            blend(r, g, b, a, (&mut px[idx..idx + 4]).try_into().unwrap());
        }
    };
    // Shadowed dot scaled to the frame: dark square, bright centre.
    for dy in 0..dot {
        for dx in 0..dot {
            put(cx + dx, cy + dy, 0, 0, 0, 160);
        }
    }
    for dy in 0..inner {
        for dx in 0..inner {
            put(cx + offset + dx, cy + offset + dy, 255, 255, 255, 220);
        }
    }
}

#[cfg(not(windows))]
fn draw_cursor_indicator(_image: &mut RgbaImage, _monitor_x: i32, _monitor_y: i32) {}

#[derive(Debug, Clone)]
pub struct CaptureTarget {
    pub monitor: MonitorInfo,
    pub primary: bool,
    pub name: String,
}

pub fn host_info(device_name: &str) -> Result<(HostInfo, Vec<CaptureTarget>)> {
    // Enumerating monitors and injecting the pointer later must use the same
    // coordinate space (see `platform::become_dpi_aware`).
    crate::platform::become_dpi_aware();
    let monitors = Monitor::all().context("无法枚举显示器")?;
    if monitors.is_empty() {
        return Err(anyhow!("没有可用的显示器"));
    }
    let mut targets = Vec::with_capacity(monitors.len());
    for monitor in monitors {
        let primary = monitor.is_primary().unwrap_or(false);
        let info = MonitorInfo {
            id: monitor.id().context("读取显示器 ID 失败")?,
            x: monitor.x().unwrap_or(0),
            y: monitor.y().unwrap_or(0),
            width: monitor.width().context("读取显示器宽度失败")?,
            height: monitor.height().context("读取显示器高度失败")?,
            scale_factor: monitor.scale_factor().unwrap_or(1.0),
        };
        // macOS friendly_name uses AppKit, but host_info runs on a worker thread.
        #[cfg(target_os = "macos")]
        let name = monitor.name();
        #[cfg(not(target_os = "macos"))]
        let name = monitor.friendly_name().or_else(|_| monitor.name());
        let name = name.unwrap_or_else(|_| format!("Monitor {}", info.id));
        targets.push(CaptureTarget {
            monitor: info,
            primary,
            name,
        });
    }
    let primary = targets
        .iter()
        .find(|target| target.primary)
        .or_else(|| targets.first())
        .map(|target| target.monitor)
        .ok_or_else(|| anyhow!("没有主显示器"))?;
    let preferred = targets
        .iter()
        .position(|target| target.monitor.id == primary.id)
        .unwrap_or(0);
    if preferred != 0 {
        targets.rotate_left(preferred);
    }
    let host = HostInfo {
        device_name: device_name.to_string(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        monitors: targets.iter().map(|target| target.monitor).collect(),
    };
    Ok((host, targets))
}

pub fn capture_jpeg(
    target: &CaptureTarget,
    max_width: u32,
    quality: u8,
) -> Result<(Vec<u8>, u32, u32)> {
    let (rgba, width, height) = capture_rgba(target)?;
    encode_jpeg(&rgba, width, height, max_width, quality)
}

/// Caches platform monitor handles for the lifetime of the capture worker.
///
/// `Monitor::all()` is relatively expensive and was previously called for
/// every frame. Keeping the handles avoids that repeated enumeration; the
/// cache refreshes only when a display disappears or a requested id is not
/// present.
pub struct CaptureCache {
    monitors: Vec<(u32, Monitor)>,
}

impl CaptureCache {
    pub fn new() -> Result<Self> {
        let mut cache = Self {
            monitors: Vec::new(),
        };
        cache.refresh()?;
        Ok(cache)
    }

    pub fn capture_jpeg(
        &mut self,
        monitor_id: u32,
        max_width: u32,
        quality: u8,
    ) -> Result<(Vec<u8>, u32, u32)> {
        let rgba = self.capture_rgba(monitor_id)?;
        encode_jpeg(&rgba, rgba.width(), rgba.height(), max_width, quality)
    }

    pub fn capture_rgba(&mut self, monitor_id: u32) -> Result<RgbaImage> {
        let monitor = match self.find(monitor_id) {
            Some(monitor) => monitor,
            None => {
                self.refresh()?;
                self.find(monitor_id)
                    .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?
            }
        };
        let (mx, my) = (monitor.x().unwrap_or(0), monitor.y().unwrap_or(0));
        let mut rgba = match monitor.capture_image() {
            Ok(image) => image,
            Err(first_error) => {
                // A monitor can be re-plugged while sharing. Refresh once and
                // retry with the new platform handle before failing the frame.
                self.refresh()?;
                let monitor = self
                    .find(monitor_id)
                    .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?;
                monitor
                    .capture_image()
                    .with_context(|| format!("屏幕采集失败: {first_error}"))?
            }
        };
        draw_cursor_indicator(&mut rgba, mx, my);
        let (width, height) = (rgba.width(), rgba.height());
        if width == 0 || height == 0 {
            return Err(anyhow!("采集到空画面"));
        }
        Ok(rgba)
    }

    fn find(&self, monitor_id: u32) -> Option<&Monitor> {
        self.monitors
            .iter()
            .find(|(id, _)| *id == monitor_id)
            .map(|(_, monitor)| monitor)
    }

    fn refresh(&mut self) -> Result<()> {
        self.monitors = Monitor::all()
            .context("无法重新枚举显示器")?
            .into_iter()
            .filter_map(|monitor| Some((monitor.id().ok()?, monitor)))
            .collect();
        Ok(())
    }
}

/// Recent captures are shared between sessions watching the same monitor.
#[derive(Default)]
pub(crate) struct SharedCapture {
    monitors: Mutex<HashMap<u32, Arc<Mutex<MonitorCapture>>>>,
}

type MonitorCapture = Option<Arc<CapturedPixels>>;

pub(crate) struct CapturedPixels {
    pub(crate) pixels: Arc<RgbaImage>,
    pub(crate) timestamp_ms: u64,
    captured_at: Instant,
    scaled: Mutex<HashMap<u32, Arc<RgbaImage>>>,
}

impl SharedCapture {
    pub(crate) fn sample(
        &self,
        source: &mut CaptureCache,
        monitor_id: u32,
    ) -> Result<Arc<CapturedPixels>> {
        let slot = self.monitors.lock().entry(monitor_id).or_default().clone();
        let mut latest = slot.lock();
        if let Some(sample) = latest
            .as_ref()
            .filter(|sample| sample.captured_at.elapsed() < Duration::from_millis(8))
        {
            return Ok(sample.clone());
        }
        let timestamp_ms = aurora_proto::now_ms();
        let pixels = Arc::new(source.capture_rgba(monitor_id)?);
        let sample = Arc::new(CapturedPixels {
            pixels,
            timestamp_ms,
            captured_at: Instant::now(),
            scaled: Mutex::default(),
        });
        *latest = Some(sample.clone());
        Ok(sample)
    }
}

impl CapturedPixels {
    pub(crate) fn delivery(&self, max_width: u32) -> Arc<RgbaImage> {
        if self.pixels.width() <= max_width {
            return self.pixels.clone();
        }
        self.scaled
            .lock()
            .entry(max_width)
            .or_insert_with(|| Arc::new(downscale(&self.pixels, max_width).0))
            .clone()
    }
}

pub fn capture_rgba(target: &CaptureTarget) -> Result<(RgbaImage, u32, u32)> {
    let monitors = Monitor::all().context("无法重新枚举显示器")?;
    let monitor = monitors
        .into_iter()
        .find(|monitor| monitor.id().ok() == Some(target.monitor.id))
        .ok_or_else(|| anyhow!("显示器 {} 已断开", target.monitor.id))?;
    let mut image = monitor.capture_image().context("屏幕采集失败")?;
    let (mx, my) = (monitor.x().unwrap_or(0), monitor.y().unwrap_or(0));
    draw_cursor_indicator(&mut image, mx, my);
    let width = image.width();
    let height = image.height();
    if width == 0 || height == 0 {
        return Err(anyhow!("采集到空画面"));
    }
    Ok((image, width, height))
}

pub fn encode_jpeg(
    rgba: &RgbaImage,
    width: u32,
    height: u32,
    max_width: u32,
    quality: u8,
) -> Result<(Vec<u8>, u32, u32)> {
    let (target_width, target_height) = delivery_size(width, height, max_width);
    let resized;
    let pixels = if target_width != width || target_height != height {
        resized = resize_rgba(rgba, target_width, target_height).unwrap_or_else(|| {
            image::imageops::resize(
                rgba,
                target_width,
                target_height,
                image::imageops::FilterType::Triangle,
            )
        });
        &resized
    } else {
        rgba
    };
    let data = encode_raw_jpeg(pixels, quality)?;
    Ok((data, pixels.width(), pixels.height()))
}

/// Computes the delivery frame size for a captured frame, keeping the exact
/// sizing rules used since the first JPEG path: clamp the target width to at
/// least 320 px, downscale proportionally, and round the height to the
/// nearest pixel.
pub fn delivery_size(width: u32, height: u32, max_width: u32) -> (u32, u32) {
    let max_width = max_width.max(320);
    if width > max_width {
        let ratio = max_width as f32 / width as f32;
        (max_width, ((height as f32 * ratio).round() as u32).max(1))
    } else {
        (width, height)
    }
}

/// Downscales a captured frame to its delivery size. Returns the original
/// pixels unchanged (cloned) when they already fit.
pub fn downscale(rgba: &RgbaImage, max_width: u32) -> (RgbaImage, u32, u32) {
    let (target_width, target_height) = delivery_size(rgba.width(), rgba.height(), max_width);
    if target_width != rgba.width() || target_height != rgba.height() {
        (
            resize_rgba(rgba, target_width, target_height).unwrap_or_else(|| {
                image::imageops::resize(
                    rgba,
                    target_width,
                    target_height,
                    image::imageops::FilterType::Triangle,
                )
            }),
            target_width,
            target_height,
        )
    } else {
        (rgba.clone(), target_width, target_height)
    }
}

/// Maps a full-resolution, tile-aligned rectangle to delivery-frame
/// coordinates. The scale is uniform per axis so the mapped box stays aligned
/// with the downscaled canvas.
pub fn map_rect_to_delivery(
    rect: FrameRectInfo,
    full_width: u32,
    full_height: u32,
    delivery_width: u32,
    delivery_height: u32,
) -> FrameRectInfo {
    let sx = delivery_width as f64 / full_width as f64;
    let sy = delivery_height as f64 / full_height as f64;
    let x = (rect.x as f64 * sx).round() as u32;
    let y = (rect.y as f64 * sy).round() as u32;
    let x1 = ((rect.x + rect.width) as f64 * sx).round() as u32;
    let y1 = ((rect.y + rect.height) as f64 * sy).round() as u32;
    FrameRectInfo {
        frame_width: delivery_width,
        frame_height: delivery_height,
        x,
        y,
        width: x1.saturating_sub(x).max(1),
        height: y1.saturating_sub(y).max(1),
    }
}

/// Downscales only the dirty region of a full-resolution capture to its
/// delivery size. The crop is expanded by a small margin so the bilinear
/// filter samples real neighbouring pixels instead of clamping at the region
/// edge, which would otherwise leave a visible seam on the controller canvas.
pub fn downscale_region(
    full: &RgbaImage,
    rect: FrameRectInfo,
    delivery_width: u32,
    delivery_height: u32,
) -> (RgbaImage, FrameRectInfo) {
    const MARGIN: u32 = 16;
    let x0 = rect.x.saturating_sub(MARGIN);
    let y0 = rect.y.saturating_sub(MARGIN);
    let x1 = (rect.x + rect.width)
        .saturating_add(MARGIN)
        .min(full.width());
    let y1 = (rect.y + rect.height)
        .saturating_add(MARGIN)
        .min(full.height());
    let crop_width = x1 - x0;
    let crop_height = y1 - y0;
    let cropped = image::imageops::crop_imm(full, x0, y0, crop_width, crop_height).to_image();
    let sx = delivery_width as f64 / full.width() as f64;
    let sy = delivery_height as f64 / full.height() as f64;
    let dx = (x0 as f64 * sx).round() as u32;
    let dy = (y0 as f64 * sy).round() as u32;
    let target_width = ((x1 as f64 * sx).round() as u32).saturating_sub(dx).max(1);
    let target_height = ((y1 as f64 * sy).round() as u32).saturating_sub(dy).max(1);
    let patch = resize_rgba(&cropped, target_width, target_height).unwrap_or_else(|| {
        image::imageops::resize(
            &cropped,
            target_width,
            target_height,
            image::imageops::FilterType::Triangle,
        )
    });
    let rect = FrameRectInfo {
        frame_width: delivery_width,
        frame_height: delivery_height,
        x: dx,
        y: dy,
        width: patch.width(),
        height: patch.height(),
    };
    (patch, rect)
}

/// SIMD downscale via `fast_image_resize` (bilinear convolution) used on the
/// hot capture path; 4K captures reach delivery size several times faster
/// than the `image` crate's scalar triangle filter.
fn resize_rgba(rgba: &RgbaImage, target_width: u32, target_height: u32) -> Option<RgbaImage> {
    let src = ImageRef::new(rgba.width(), rgba.height(), rgba.as_raw(), PixelType::U8x4).ok()?;
    let mut dst = Image::new(target_width, target_height, PixelType::U8x4);
    let mut resizer = Resizer::new();
    resizer
        .resize(
            &src,
            &mut dst,
            &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)),
        )
        .ok()?;
    RgbaImage::from_raw(target_width, target_height, dst.into_vec())
}

/// JPEG-encodes an image at its current size without any resizing.
///
/// Encoding goes through libjpeg-turbo (via `mozjpeg`) with its SIMD 4:2:0
/// paths. The pure-Rust encoder in the `image` crate was the hottest spot in
/// the capture pipeline (tens of milliseconds per 1600×900 frame) and forced
/// the adaptive quality logic to degrade more often than necessary.
pub fn encode_raw_jpeg(pixels: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
    let (width, height) = (pixels.width() as usize, pixels.height() as usize);
    if width == 0 || height == 0 {
        return Err(anyhow!("JPEG 编码失败：空画面"));
    }
    let mut data = Vec::new();
    let mut encoder = Compress::new(ColorSpace::JCS_EXT_RGBA);
    encoder.set_size(width, height);
    encoder.set_quality(f32::from(quality.clamp(1, 95)));
    let mut started = encoder
        .start_compress(&mut data)
        .map_err(|err| anyhow!("JPEG 编码失败: {err}"))?;
    started
        .write_scanlines(pixels.as_raw())
        .map_err(|err| anyhow!("JPEG 编码失败: {err}"))?;
    started
        .finish()
        .map_err(|err| anyhow!("JPEG 编码失败: {err}"))?;
    Ok(data)
}

/// Maps a normalized position in the captured frame to the host desktop
/// coordinates used by enigo. A downscaled JPEG keeps the same mapping.
pub fn map_to_screen(
    monitor: &MonitorInfo,
    frame_width: u32,
    frame_height: u32,
    x: f64,
    y: f64,
) -> (i32, i32) {
    if monitor.width == 0 || monitor.height == 0 {
        return (monitor.x, monitor.y);
    }
    let expected_ratio = monitor.width as f64 / monitor.height as f64;
    if frame_width != 0 && frame_height != 0 {
        let actual_ratio = frame_width as f64 / frame_height as f64;
        if (actual_ratio - expected_ratio).abs() > 0.02 {
            log::warn!(
                "captured frame {}x{} differs in aspect ratio from monitor {}x{}",
                frame_width,
                frame_height,
                monitor.width,
                monitor.height
            );
        }
    }
    map_to_input_bounds(monitor, x, y, std::env::consts::OS)
}

fn map_to_input_bounds(monitor: &MonitorInfo, x: f64, y: f64, os: &str) -> (i32, i32) {
    let scale = if monitor.scale_factor.is_finite() && monitor.scale_factor > 0.0 {
        monitor.scale_factor as f64
    } else {
        1.0
    };
    let factor = match os {
        // xcap reports physical bounds. The host makes the process per-monitor
        // DPI aware before enumerating monitors, so SetCursorPos and the rest of
        // the Win32 pointer APIs expect those same physical pixels.
        "windows" => 1.0,
        // xcap divides RandR bounds by Xft DPI, while XTest uses X server pixels.
        "linux" => scale,
        // xcap and Quartz mouse events both use desktop points on macOS.
        _ => 1.0,
    };
    let width = (monitor.width as f64 * factor).round().max(1.0) as i32;
    let height = (monitor.height as f64 * factor).round().max(1.0) as i32;
    let origin_x = (monitor.x as f64 * factor).round() as i32;
    let origin_y = (monitor.y as f64 * factor).round() as i32;
    let px = (x.clamp(0.0, 1.0) * (width - 1) as f64).round() as i32;
    let py = (y.clamp(0.0, 1.0) * (height - 1) as f64).round() as i32;
    (origin_x.saturating_add(px), origin_y.saturating_add(py))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_proto::MonitorInfo;
    use image::{Rgba, RgbaImage};

    #[test]
    fn coordinate_mapping_accounts_for_monitor_offset() {
        let monitor = MonitorInfo {
            id: 1,
            x: 1920,
            y: 200,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
        };
        assert_eq!(map_to_screen(&monitor, 1280, 720, 0.0, 0.0), (1920, 200));
        assert_eq!(
            map_to_screen(&monitor, 1280, 720, 1.0, 1.0),
            (1920 + 1919, 200 + 1079)
        );
        assert_eq!(map_to_screen(&monitor, 1, 1, -2.0, 4.0), (1920, 200 + 1079));
        let negative = MonitorInfo { y: -200, ..monitor };
        assert_eq!(map_to_screen(&negative, 1280, 720, 0.0, 0.0), (1920, -200));
    }

    #[test]
    fn windows_coordinates_use_physical_pixels() {
        let monitor = MonitorInfo {
            id: 2,
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
            scale_factor: 1.5,
        };
        assert_eq!(
            map_to_input_bounds(&monitor, 0.96, 0.93, "windows"),
            (3685, 2008)
        );
        assert_eq!(
            map_to_input_bounds(&monitor, 1.0, 1.0, "windows"),
            (3839, 2159)
        );
    }

    #[test]
    fn windows_secondary_monitor_keeps_its_physical_offset() {
        let monitor = MonitorInfo {
            id: 3,
            x: 3840,
            y: -200,
            width: 1920,
            height: 1080,
            scale_factor: 1.25,
        };
        assert_eq!(
            map_to_input_bounds(&monitor, 0.5, 0.5, "windows"),
            (3840 + 960, -200 + 540)
        );
    }

    #[test]
    fn macos_and_x11_use_the_desktop_bounds_expected_by_their_input_backend() {
        let monitor = MonitorInfo {
            id: 2,
            x: -1280,
            y: 80,
            width: 1280,
            height: 720,
            scale_factor: 1.5,
        };
        assert_eq!(
            map_to_input_bounds(&monitor, 0.0, 0.0, "macos"),
            (-1280, 80)
        );
        assert_eq!(map_to_input_bounds(&monitor, 1.0, 1.0, "macos"), (-1, 799));
        assert_eq!(
            map_to_input_bounds(&monitor, 0.0, 0.0, "linux"),
            (-1920, 120)
        );
        assert_eq!(map_to_input_bounds(&monitor, 1.0, 1.0, "linux"), (-1, 1199));
    }

    #[test]
    fn jpeg_is_downscaled_and_nonempty() {
        let image = RgbaImage::from_pixel(1920, 1080, Rgba([20, 80, 160, 255]));
        let (data, width, height) = encode_jpeg(&image, 1920, 1080, 960, 70).unwrap();
        assert_eq!(width, 960);
        assert_eq!(height, 540);
        assert!(data.starts_with(&[0xFF, 0xD8]));
        assert!(data.len() > 100);
    }

    #[test]
    fn delivery_size_matches_the_legacy_scaling_math() {
        assert_eq!(delivery_size(1920, 1080, 960), (960, 540));
        assert_eq!(delivery_size(1920, 1080, 1920), (1920, 1080));
        assert_eq!(delivery_size(3840, 2160, 1280), (1280, 720));
        assert_eq!(delivery_size(800, 600, 1600), (800, 600));
        assert_eq!(delivery_size(3840, 2160, 0), (320, 180));
        assert_eq!(delivery_size(200, 100, 999), (200, 100));
    }

    #[test]
    fn downscale_resizes_and_passes_through_small_frames() {
        let image = RgbaImage::from_pixel(1920, 1080, Rgba([20, 80, 160, 255]));
        let (scaled, width, height) = downscale(&image, 960);
        assert_eq!((width, height), (960, 540));
        assert_eq!(scaled.dimensions(), (960, 540));
        let (same, width, height) = downscale(&scaled, 1600);
        assert_eq!((width, height), (960, 540));
        assert_eq!(same.dimensions(), (960, 540));
    }

    #[test]
    fn raw_jpeg_encoding_never_resizes() {
        let image = RgbaImage::from_pixel(960, 540, Rgba([20, 80, 160, 255]));
        let data = encode_raw_jpeg(&image, 70).unwrap();
        assert!(data.starts_with(&[0xFF, 0xD8]));
        let decoded = image::load_from_memory_with_format(&data, image::ImageFormat::Jpeg).unwrap();
        assert_eq!(decoded.width(), 960);
        assert_eq!(decoded.height(), 540);
    }

    #[test]
    fn resize_rgba_preserves_constant_colors_and_hits_the_target_size() {
        let image = RgbaImage::from_pixel(3840, 2160, Rgba([40, 120, 200, 255]));
        let scaled = resize_rgba(&image, 1280, 720).unwrap();
        assert_eq!(scaled.dimensions(), (1280, 720));
        assert!(scaled
            .pixels()
            .all(|pixel| *pixel == Rgba([40, 120, 200, 255])));
        let same = resize_rgba(&image, 3840, 2160).unwrap();
        assert_eq!(same.dimensions(), (3840, 2160));
        assert!(same
            .pixels()
            .all(|pixel| *pixel == Rgba([40, 120, 200, 255])));
    }

    #[test]
    #[ignore = "manual micro-benchmark for the capture hot path"]
    fn benchmark_hot_path() {
        use std::time::Instant;
        // Simulate a 4K capture downscaled to 1600x900, then JPEG-encoded.
        let full = RgbaImage::from_pixel(3840, 2160, Rgba([120, 80, 40, 255]));
        let mut noisy = full.clone();
        for y in (0..2160).step_by(7) {
            for x in (0..3840).step_by(7) {
                noisy.put_pixel(x, y, Rgba([(x % 256) as u8, (y % 256) as u8, 200, 255]));
            }
        }
        let rounds = 10;
        let mut downscale_ms = 0_u128;
        let mut region_ms = 0_u128;
        let mut encode_ms = 0_u128;
        let mut dirty_ms = 0_u128;
        let mut delivery = None;
        for _ in 0..rounds {
            let t = Instant::now();
            let d = downscale(&noisy, 1600).0;
            downscale_ms += t.elapsed().as_millis();
            delivery = Some(d);
        }
        let delivery = delivery.unwrap();
        let cursor_rect = FrameRectInfo {
            frame_width: 3840,
            frame_height: 2160,
            x: 1600,
            y: 900,
            width: 128,
            height: 128,
        };
        for _ in 0..rounds {
            let t = Instant::now();
            let _ = downscale_region(&noisy, cursor_rect, 1600, 900);
            region_ms += t.elapsed().as_millis();
        }
        for _ in 0..rounds {
            let t = Instant::now();
            let _ = encode_raw_jpeg(&delivery, 72).unwrap();
            encode_ms += t.elapsed().as_millis();
        }
        let mut prev = delivery.clone();
        for y in (0..900).step_by(3) {
            for x in (0..1600).step_by(3) {
                prev.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
        for _ in 0..rounds {
            let t = Instant::now();
            let _ = super::super::dirty::changed_region(Some(&prev), &delivery);
            dirty_ms += t.elapsed().as_millis();
        }
        println!(
            "downscale 3840x2160->1600x900: {} ms/iter; region downscale (128x128): {} ms/iter; jpeg encode 1600x900 q72: {} ms/iter; dirty detect: {} ms/iter",
            downscale_ms / rounds,
            region_ms / rounds,
            encode_ms / rounds,
            dirty_ms / rounds
        );
    }

    #[test]
    fn map_rect_to_delivery_scales_each_axis() {
        let rect = FrameRectInfo {
            frame_width: 1280,
            frame_height: 720,
            x: 128,
            y: 64,
            width: 256,
            height: 128,
        };
        let mapped = map_rect_to_delivery(rect, 1280, 720, 640, 360);
        assert_eq!(
            (
                mapped.frame_width,
                mapped.frame_height,
                mapped.x,
                mapped.y,
                mapped.width,
                mapped.height
            ),
            (640, 360, 64, 32, 128, 64)
        );
    }

    #[test]
    fn downscale_region_crops_with_margin_and_preserves_content() {
        let full = RgbaImage::from_pixel(1280, 720, Rgba([10, 20, 30, 255]));
        let rect = FrameRectInfo {
            frame_width: 1280,
            frame_height: 720,
            x: 128,
            y: 64,
            width: 256,
            height: 128,
        };
        let (patch, patch_rect) = downscale_region(&full, rect, 640, 360);
        assert_eq!(patch_rect.frame_width, 640);
        assert_eq!(patch_rect.frame_height, 360);
        assert_eq!(patch.dimensions(), (patch_rect.width, patch_rect.height));
        assert!(patch_rect.width > 0 && patch_rect.height > 0);
        // A solid-color source stays solid after the downscale.
        assert!(patch
            .pixels()
            .all(|pixel| *pixel == Rgba([10, 20, 30, 255])));
    }
}
