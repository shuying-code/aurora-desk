use anyhow::{anyhow, Context, Result};
use aurora_proto::{HostInfo, MonitorInfo};
use image::{codecs::jpeg::JpegEncoder, imageops::FilterType, RgbaImage};
use xcap::Monitor;

#[derive(Debug, Clone)]
pub struct CaptureTarget {
    pub monitor: MonitorInfo,
    pub primary: bool,
    pub name: String,
}

pub fn host_info(device_name: &str) -> Result<(HostInfo, Vec<CaptureTarget>)> {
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
        let name = monitor
            .friendly_name()
            .or_else(|_| monitor.name())
            .unwrap_or_else(|_| format!("Monitor {}", info.id));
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
    monitors: Vec<Monitor>,
}

impl CaptureCache {
    pub fn new() -> Result<Self> {
        Ok(Self {
            monitors: Monitor::all().context("无法枚举显示器")?,
        })
    }

    pub fn capture_jpeg(
        &mut self,
        monitor_id: u32,
        max_width: u32,
        quality: u8,
    ) -> Result<(Vec<u8>, u32, u32)> {
        let monitor = match self.find(monitor_id) {
            Some(monitor) => monitor,
            None => {
                self.refresh()?;
                self.find(monitor_id)
                    .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?
            }
        };
        let rgba = match monitor.capture_image() {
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
        let (width, height) = (rgba.width(), rgba.height());
        if width == 0 || height == 0 {
            return Err(anyhow!("采集到空画面"));
        }
        encode_jpeg_owned(rgba, width, height, max_width, quality)
    }

    fn find(&self, monitor_id: u32) -> Option<Monitor> {
        self.monitors
            .iter()
            .find(|monitor| monitor.id().ok() == Some(monitor_id))
            .cloned()
    }

    fn refresh(&mut self) -> Result<()> {
        self.monitors = Monitor::all().context("无法重新枚举显示器")?;
        Ok(())
    }
}

pub fn capture_rgba(target: &CaptureTarget) -> Result<(RgbaImage, u32, u32)> {
    let monitors = Monitor::all().context("无法重新枚举显示器")?;
    let monitor = monitors
        .into_iter()
        .find(|monitor| monitor.id().ok() == Some(target.monitor.id))
        .ok_or_else(|| anyhow!("显示器 {} 已断开", target.monitor.id))?;
    let image = monitor.capture_image().context("屏幕采集失败")?;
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
    encode_jpeg_owned(rgba.clone(), width, height, max_width, quality)
}

fn encode_jpeg_owned(
    rgba: RgbaImage,
    width: u32,
    height: u32,
    max_width: u32,
    quality: u8,
) -> Result<(Vec<u8>, u32, u32)> {
    let max_width = max_width.max(320);
    let (target_width, target_height) = if width > max_width {
        let ratio = max_width as f32 / width as f32;
        (max_width, ((height as f32 * ratio).round() as u32).max(1))
    } else {
        (width, height)
    };
    let resized = if target_width != width || target_height != height {
        image::imageops::resize(&rgba, target_width, target_height, FilterType::Triangle)
    } else {
        rgba
    };
    // `into_rgb8` consumes the RGBA buffer, avoiding the extra full-frame
    // clone that `to_rgb8` would otherwise make on every captured frame.
    let rgb = image::DynamicImage::ImageRgba8(resized).into_rgb8();
    let mut data = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut data, quality.clamp(1, 95));
    encoder
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .context("JPEG 编码失败")?;
    Ok((data, rgb.width(), rgb.height()))
}

/// Maps normalized coordinates inside the *captured frame* to the logical
/// desktop coordinate space expected by `enigo`.
///
/// The frame may be downscaled before JPEG encoding, so its aspect ratio must
/// match the monitor's aspect ratio rather than its pixel size. `enigo` on
/// Windows uses logical pixels (`physical / scale_factor`), while `xcap`
/// reports physical monitor bounds; this function performs that conversion.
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
    let scale = if monitor.scale_factor.is_finite() && monitor.scale_factor > 0.0 {
        monitor.scale_factor as f64
    } else {
        1.0
    };
    let logical_width = (monitor.width as f64 / scale).round().max(1.0) as i32;
    let logical_height = (monitor.height as f64 / scale).round().max(1.0) as i32;
    let logical_x = (monitor.x as f64 / scale).round() as i32;
    let logical_y = (monitor.y as f64 / scale).round() as i32;
    let nx = x.clamp(0.0, 1.0);
    let ny = y.clamp(0.0, 1.0);
    let px = (nx * (logical_width - 1) as f64).round() as i32;
    let py = (ny * (logical_height - 1) as f64).round() as i32;
    (logical_x.saturating_add(px), logical_y.saturating_add(py))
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
    fn coordinate_mapping_uses_logical_pixels() {
        let monitor = MonitorInfo {
            id: 2,
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
            scale_factor: 1.5,
        };
        assert_eq!(map_to_screen(&monitor, 1280, 720, 0.96, 0.93), (2457, 1338));
        assert_eq!(map_to_screen(&monitor, 1280, 720, 1.0, 1.0), (2559, 1439));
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
}
