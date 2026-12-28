//! 跨平台屏幕采集引擎（对应 Java 工程中的 `infrastructure.system` 层）。

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{anyhow, Context, Result};
use aurora_common::proto::{FrameRectInfo, HostInfo, MonitorInfo};
use fast_image_resize::{
    images::{Image, ImageRef},
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
};
use image::RgbaImage;
use mozjpeg::{ColorSpace, Compress};
use parking_lot::Mutex;
use xcap::Monitor;

#[derive(Debug, Clone)]
pub struct CaptureTarget {
    pub monitor: MonitorInfo,
    pub primary: bool,
    pub name: String,
}

pub fn host_info(device_name: &str) -> Result<(HostInfo, Vec<CaptureTarget>)> {
    // 枚举显示器与后续注入指针必须使用同一套坐标空间（见 `platform::become_dpi_aware`）。
    crate::infrastructure::system::platform::become_dpi_aware();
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
        // macOS 的 friendly_name 依赖 AppKit，而 host_info 运行在工作线程上。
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

/// 在采集工作线程生命周期内缓存平台显示器句柄。
///
/// `Monitor::all()` 开销较高，此前每帧都会调用。保留句柄可避免重复枚举，
/// 仅在显示器断开或请求的 ID 不存在时才刷新缓存。
pub struct CaptureCache {
    monitors: Vec<CachedMonitor>,
    frame_notify: Option<Arc<tokio::sync::Notify>>,
    #[cfg(windows)]
    recorder: Option<RecorderState>,
    #[cfg(windows)]
    recorder_retry_at: Option<Instant>,
    #[cfg(windows)]
    last_reconnect_at: Option<Instant>,
    #[cfg(windows)]
    consecutive_recorder_failures: u32,
    #[cfg(windows)]
    desktop_transition_until: Option<Instant>,
}

/// 平台显示器句柄及其物理像素原点，缓存后光标叠加层无需每帧重新读取 DEVMODE。
struct CachedMonitor {
    id: u32,
    monitor: Monitor,
    x: i32,
    y: i32,
}

/// 统一的采集图像容器，同时支持零重排 GPU NV12 帧与用于 JPEG/局部差分路径的标准 RGBA 帧。
#[derive(Clone)]
pub(crate) enum CapturedImage {
    Rgba(Arc<RgbaImage>),
    Nv12 {
        width: u32,
        height: u32,
        data: Arc<Vec<u8>>,
    },
}

impl CapturedImage {
    pub(crate) fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Rgba(img) => img.dimensions(),
            Self::Nv12 { width, height, .. } => (*width, *height),
        }
    }

    pub(crate) fn width(&self) -> u32 {
        self.dimensions().0
    }

    pub(crate) fn pixel_format(&self) -> crate::infrastructure::video::PixelFormat {
        match self {
            Self::Rgba(_) => crate::infrastructure::video::PixelFormat::Rgba,
            Self::Nv12 { .. } => crate::infrastructure::video::PixelFormat::Nv12,
        }
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Rgba(img) => img.as_raw(),
            Self::Nv12 { data, .. } => data.as_slice(),
        }
    }

    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Rgba(a), Self::Rgba(b)) => Arc::ptr_eq(a, b),
            (
                Self::Nv12 { data: a, .. },
                Self::Nv12 { data: b, .. },
            ) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    pub(crate) fn bytes_eq(&self, other: &Self) -> bool {
        self.pixel_format() == other.pixel_format()
            && self.dimensions() == other.dimensions()
            && self.as_bytes() == other.as_bytes()
    }

    pub(crate) fn as_rgba(&self) -> Option<&Arc<RgbaImage>> {
        match self {
            Self::Rgba(img) => Some(img),
            Self::Nv12 { .. } => None,
        }
    }

    pub(crate) fn to_rgba(&self) -> Result<Arc<RgbaImage>> {
        match self {
            Self::Rgba(img) => Ok(img.clone()),
            Self::Nv12 {
                width,
                height,
                data,
            } => {
                let raw = crate::infrastructure::video::nv12_to_rgba(data, *width, *height)?;
                let img = RgbaImage::from_raw(*width, *height, raw)
                    .ok_or_else(|| anyhow!("构造 RGBA 画面失败"))?;
                Ok(Arc::new(img))
            }
        }
    }
}

#[cfg(windows)]
struct RecorderState {
    monitor_id: u32,
    recorder: crate::infrastructure::system::dxgi_capture::DxgiMonitorRecorder,
    last: Option<CapturedImage>,
    delivered_dxgi_frame: bool,
}

#[cfg(any(windows, test))]
const DESKTOP_TRANSITION_GRACE: Duration = Duration::from_secs(3);
#[cfg(windows)]
const SECURE_DESKTOP_RETRY_DELAY: Duration = Duration::from_millis(250);
#[cfg(windows)]
const TRANSITION_RETRY_DELAY: Duration = Duration::from_millis(400);

#[cfg(any(windows, test))]
fn in_desktop_transition(until: Option<Instant>, now: Instant) -> bool {
    until.is_some_and(|deadline| now < deadline)
}

#[cfg(any(windows, test))]
fn recorder_backoff_duration(failures: u32) -> Duration {
    match failures {
        0 | 1 => Duration::from_secs(15),
        2 => Duration::from_secs(60),
        _ => Duration::from_secs(300),
    }
}

impl CaptureCache {
    pub fn new() -> Result<Self> {
        let mut cache = Self {
            monitors: Vec::new(),
            frame_notify: None,
            #[cfg(windows)]
            recorder: None,
            #[cfg(windows)]
            recorder_retry_at: None,
            #[cfg(windows)]
            last_reconnect_at: None,
            #[cfg(windows)]
            consecutive_recorder_failures: 0,
            #[cfg(windows)]
            desktop_transition_until: None,
        };
        cache.refresh()?;
        Ok(cache)
    }

    pub(crate) fn set_frame_notify(&mut self, notify: Arc<tokio::sync::Notify>) {
        self.frame_notify = Some(notify);
    }

    pub(crate) fn set_target_fps(&self, fps: u8) {
        #[cfg(windows)]
        if let Some(state) = self.recorder.as_ref() {
            let interval = Duration::from_secs_f64(1.0 / f64::from(fps.clamp(1, 120)));
            state.recorder.set_min_interval(interval);
        }
        #[cfg(not(windows))]
        let _ = fps;
    }

    pub(crate) fn mark_desktop_transition(&mut self) {
        #[cfg(windows)]
        {
            self.desktop_transition_until = Some(Instant::now() + DESKTOP_TRANSITION_GRACE);
            self.recorder_retry_at = None;
        }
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
        self.capture_rgba_with_cursor(monitor_id, true)
    }

    /// 与 [`Self::capture_rgba`] 类似，但仅在控制端无法自行合成光标时才将物理光标烧录进像素。
    pub fn capture_rgba_with_cursor(
        &mut self,
        monitor_id: u32,
        overlay_cursor: bool,
    ) -> Result<RgbaImage> {
        self.capture_shared(monitor_id, overlay_cursor)
            .map(|pixels| (*pixels).clone())
    }

    pub(crate) fn capture_shared(
        &mut self,
        monitor_id: u32,
        overlay_cursor: bool,
    ) -> Result<Arc<RgbaImage>> {
        self.capture_shared_ex(monitor_id, overlay_cursor, false)?
            .to_rgba()
    }

    pub(crate) fn capture_shared_ex(
        &mut self,
        monitor_id: u32,
        overlay_cursor: bool,
        prefer_nv12: bool,
    ) -> Result<CapturedImage> {
        if self.find(monitor_id).is_none() {
            self.refresh()?;
        }
        let want_nv12 = prefer_nv12 && !overlay_cursor;
        #[cfg(windows)]
        if self.recorder_retry_at.is_none_or(|at| Instant::now() >= at) {
            match self.capture_from_recorder(monitor_id, overlay_cursor, want_nv12) {
                Ok(pixels) => return Ok(pixels),
                Err(error) => {
                    let now = Instant::now();
                    let secure_now =
                        crate::infrastructure::system::platform::secure_desktop_active()
                            == Some(true);
                    let transitioning = in_desktop_transition(self.desktop_transition_until, now);
                    if secure_now {
                        tracing::debug!(
                            error = %format!("{error:#}"),
                            "DXGI 采集因安全桌面切换中断，保持低延迟重试"
                        );
                        self.stop_recorder();
                        self.recorder_retry_at = Some(now + SECURE_DESKTOP_RETRY_DELAY);
                    } else if transitioning {
                        tracing::debug!(
                            error = %format!("{error:#}"),
                            "DXGI 采集处于桌面切换宽限期，跳过长退避"
                        );
                        self.stop_recorder();
                        self.recorder_retry_at = Some(now + TRANSITION_RETRY_DELAY);
                    } else {
                        self.consecutive_recorder_failures =
                            self.consecutive_recorder_failures.saturating_add(1);
                        let backoff = recorder_backoff_duration(self.consecutive_recorder_failures);
                        tracing::warn!(
                            error = %format!("{error:#}"),
                            failures = self.consecutive_recorder_failures,
                            backoff_secs = backoff.as_secs(),
                            "persistent screen capture unavailable; using fallback"
                        );
                        self.stop_recorder();
                        self.recorder_retry_at = Some(now + backoff);
                    }
                }
            }
        }
        let _ = want_nv12;
        self.capture_single(monitor_id, overlay_cursor)
            .map(CapturedImage::Rgba)
    }

    pub(crate) fn is_event_driven(&self, monitor_id: u32) -> bool {
        #[cfg(windows)]
        {
            return self.recorder.as_ref().is_some_and(|state| {
                state.monitor_id == monitor_id && state.last.is_some()
            });
        }
        #[cfg(not(windows))]
        {
            let _ = monitor_id;
            false
        }
    }

    pub(crate) fn has_pending_frame(&self, monitor_id: u32) -> bool {
        #[cfg(windows)]
        {
            return self.recorder.as_ref().is_some_and(|state| {
                state.monitor_id == monitor_id && state.recorder.has_pending_frame()
            });
        }
        #[cfg(not(windows))]
        {
            let _ = monitor_id;
            false
        }
    }

    fn capture_single(&mut self, monitor_id: u32, overlay_cursor: bool) -> Result<Arc<RgbaImage>> {
        let mut rgba = match self
            .find(monitor_id)
            .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?
            .monitor
            .capture_image()
        {
            Ok(image) => image,
            Err(first_error) => {
                // 共享期间显示器可能发生重新插拔。在判定帧失败前先刷新一次并用新句柄重试。
                self.refresh()?;
                self.find(monitor_id)
                    .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?
                    .monitor
                    .capture_image()
                    .with_context(|| format!("屏幕采集失败: {first_error}"))?
            }
        };
        let (width, height) = (rgba.width(), rgba.height());
        if width == 0 || height == 0 {
            return Err(anyhow!("采集到空画面"));
        }
        let cached = self
            .find(monitor_id)
            .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?;
        if overlay_cursor {
            crate::infrastructure::system::host_cursor::overlay(&mut rgba, cached.x, cached.y);
        }
        Ok(Arc::new(rgba))
    }

    #[cfg(windows)]
    fn capture_from_recorder(
        &mut self,
        monitor_id: u32,
        overlay_cursor: bool,
        prefer_nv12: bool,
    ) -> Result<CapturedImage> {
        let mut retried_reconnect = false;
        loop {
            if self
                .recorder
                .as_ref()
                .is_none_or(|state| state.monitor_id != monitor_id)
            {
                self.stop_recorder();
                let recorder = crate::infrastructure::system::dxgi_capture::DxgiMonitorRecorder::start(
                    monitor_id,
                    self.frame_notify.clone(),
                    prefer_nv12,
                )?;
                self.recorder = Some(RecorderState {
                    monitor_id,
                    recorder,
                    last: None,
                    delivered_dxgi_frame: false,
                });
            }
            let (origin_x, origin_y) = self
                .origin(monitor_id)
                .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?;
            let wrap = |frame: crate::infrastructure::system::dxgi_capture::DxgiFrame| match frame {
                crate::infrastructure::system::dxgi_capture::DxgiFrame::Rgba(img) => {
                    CapturedImage::Rgba(img)
                }
                crate::infrastructure::system::dxgi_capture::DxgiFrame::Nv12 {
                    width,
                    height,
                    data,
                } => CapturedImage::Nv12 {
                    width,
                    height,
                    data,
                },
            };
            let mut got_dxgi_frame = false;
            let take_res = {
                let state = self
                    .recorder
                    .as_mut()
                    .ok_or_else(|| anyhow!("持续屏幕采集器未初始化"))?;
                let had_last = state.last.is_some();
                match state.recorder.try_take_latest(prefer_nv12) {
                    Ok(Some(frame)) => {
                        state.last = Some(wrap(frame));
                        state.delivered_dxgi_frame = true;
                        got_dxgi_frame = true;
                        Ok(None)
                    }
                    Ok(None) if had_last => Ok(None),
                    Ok(None) => {
                        let deadline = Instant::now() + Duration::from_millis(250);
                        loop {
                            match state.recorder.try_take_latest(prefer_nv12) {
                                Ok(Some(frame)) => {
                                    state.last = Some(wrap(frame));
                                    state.delivered_dxgi_frame = true;
                                    got_dxgi_frame = true;
                                    break Ok(None);
                                }
                                Ok(None) => {
                                    if Instant::now() >= deadline {
                                        // 桌面完全静止时 DXGI 不会主动产生新呈现帧；
                                        // 保留健康的 DXGI 会话，先借一次 GDI 静态帧作为初始画面。
                                        break Ok(Some(()));
                                    }
                                    std::thread::sleep(Duration::from_millis(5));
                                }
                                Err(err) => break Err(err),
                            }
                        }
                    }
                    Err(err) => Err(err),
                }
            };
            if got_dxgi_frame {
                self.consecutive_recorder_failures = 0;
            }
            match take_res {
                Ok(None) => {
                    let pixels = self
                        .recorder
                        .as_ref()
                        .and_then(|state| state.last.clone())
                        .ok_or_else(|| anyhow!("持续屏幕采集没有可用帧"))?;
                    if overlay_cursor {
                        let mut overlaid = (*pixels.to_rgba()?).clone();
                        crate::infrastructure::system::host_cursor::overlay(
                            &mut overlaid,
                            origin_x,
                            origin_y,
                        );
                        return Ok(CapturedImage::Rgba(Arc::new(overlaid)));
                    }
                    return Ok(pixels);
                }
                Ok(Some(())) => {
                    let gdi_frame = self.capture_single(monitor_id, false)?;
                    if let Some(state) = self.recorder.as_mut() {
                        state.last = Some(CapturedImage::Rgba(gdi_frame.clone()));
                    }
                    if overlay_cursor {
                        let mut overlaid = (*gdi_frame).clone();
                        crate::infrastructure::system::host_cursor::overlay(
                            &mut overlaid,
                            origin_x,
                            origin_y,
                        );
                        return Ok(CapturedImage::Rgba(Arc::new(overlaid)));
                    }
                    return Ok(CapturedImage::Rgba(gdi_frame));
                }
                Err(err) => {
                    let delivered = self
                        .recorder
                        .as_ref()
                        .is_some_and(|state| state.delivered_dxgi_frame);
                    self.stop_recorder();
                    let can_reconnect = err.recoverable
                        && delivered
                        && !retried_reconnect
                        && self
                            .last_reconnect_at
                            .is_none_or(|t| t.elapsed() >= Duration::from_secs(3));
                    if can_reconnect {
                        tracing::info!(error = %err.message, "DXGI 采集会话中断，尝试立即重建");
                        self.last_reconnect_at = Some(Instant::now());
                        retried_reconnect = true;
                        continue;
                    }
                    return Err(anyhow!("{}", err.message));
                }
            }
        }
    }

    #[cfg(windows)]
    fn stop_recorder(&mut self) {
        let _ = self.recorder.take();
    }

    pub(crate) fn reset_recorder(&mut self) {
        #[cfg(windows)]
        {
            self.stop_recorder();
            self.recorder_retry_at = None;
            self.last_reconnect_at = None;
            self.consecutive_recorder_failures = 0;
        }
    }

    pub fn origin(&self, monitor_id: u32) -> Option<(i32, i32)> {
        self.find(monitor_id).map(|cached| (cached.x, cached.y))
    }

    fn find(&self, monitor_id: u32) -> Option<&CachedMonitor> {
        self.monitors.iter().find(|cached| cached.id == monitor_id)
    }

    fn refresh(&mut self) -> Result<()> {
        #[cfg(windows)]
        self.stop_recorder();
        self.monitors = Monitor::all()
            .context("无法重新枚举显示器")?
            .into_iter()
            .filter_map(|monitor| {
                let id = monitor.id().ok()?;
                let x = monitor.x().unwrap_or(0);
                let y = monitor.y().unwrap_or(0);
                Some(CachedMonitor { id, monitor, x, y })
            })
            .collect();
        Ok(())
    }
}

impl Drop for CaptureCache {
    fn drop(&mut self) {
        #[cfg(windows)]
        self.stop_recorder();
    }
}

/// 观看同一显示器的多个会话会共享最近的采集帧。
#[derive(Default)]
pub(crate) struct SharedCapture {
    monitors: Mutex<HashMap<(u32, bool, bool), Arc<Mutex<MonitorCapture>>>>,
}

type MonitorCapture = Option<Arc<CapturedPixels>>;

pub(crate) struct CapturedPixels {
    pub(crate) pixels: CapturedImage,
    pub(crate) timestamp_ms: u64,
    captured_at: Instant,
    scaled: Mutex<HashMap<u32, Arc<RgbaImage>>>,
}

impl SharedCapture {
    pub(crate) fn sample_ex(
        &self,
        source: &mut CaptureCache,
        cursor_cache: &mut crate::infrastructure::system::host_cursor::CursorGeometryCache,
        monitor_id: u32,
        overlay_cursor: bool,
        prefer_nv12: bool,
    ) -> Result<(Arc<CapturedPixels>, Option<crate::infrastructure::system::host_cursor::CursorSample>)> {
        let cursor = match source.origin(monitor_id) {
            Some((x, y)) => crate::infrastructure::system::host_cursor::sample(x, y, cursor_cache),
            None => None,
        };
        let want_nv12 = prefer_nv12 && !overlay_cursor;
        let key = (monitor_id, overlay_cursor, want_nv12);
        let slot = self.monitors.lock().entry(key).or_default().clone();
        let mut latest = slot.lock();
        if let Some(sample) = latest
            .as_ref()
            .filter(|sample| sample.captured_at.elapsed() < Duration::from_millis(2))
        {
            return Ok((sample.clone(), cursor));
        }
        let timestamp_ms = aurora_common::proto::now_ms();
        let pixels = source.capture_shared_ex(monitor_id, overlay_cursor, want_nv12)?;
        let sample = Arc::new(CapturedPixels {
            pixels,
            timestamp_ms,
            captured_at: Instant::now(),
            scaled: Mutex::default(),
        });
        *latest = Some(sample.clone());
        Ok((sample, cursor))
    }

    pub(crate) fn clear(&self) {
        self.monitors.lock().clear();
    }
}

impl CapturedPixels {
    pub(crate) fn delivery(&self, max_width: u32) -> CapturedImage {
        if self.pixels.width() <= max_width {
            return self.pixels.clone();
        }
        match &self.pixels {
            CapturedImage::Rgba(rgba) => CapturedImage::Rgba(
                self.scaled
                    .lock()
                    .entry(max_width)
                    .or_insert_with(|| Arc::new(downscale(rgba, max_width).0))
                    .clone(),
            ),
            // 原画质下 max_width=7680，此分支不会走入；直接透传 NV12。
            CapturedImage::Nv12 { .. } => self.pixels.clone(),
        }
    }
}

pub fn capture_rgba(target: &CaptureTarget) -> Result<(RgbaImage, u32, u32)> {
    let monitors = Monitor::all().context("无法重新枚举显示器")?;
    let monitor = monitors
        .into_iter()
        .find(|monitor| monitor.id().ok() == Some(target.monitor.id))
        .ok_or_else(|| anyhow!("显示器 {} 已断开", target.monitor.id))?;
    let mut image = monitor.capture_image().context("屏幕采集失败")?;
    crate::infrastructure::system::host_cursor::overlay(
        &mut image,
        monitor.x().unwrap_or(0),
        monitor.y().unwrap_or(0),
    );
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

/// 计算采集帧的传输尺寸，保持与最初 JPEG 路径完全一致的规则：
/// 目标宽度下限钳制为 320 px，按比例缩放，并将高度四舍五入到最近像素。
pub fn delivery_size(width: u32, height: u32, max_width: u32) -> (u32, u32) {
    let max_width = max_width.max(320);
    if width > max_width {
        let ratio = max_width as f32 / width as f32;
        (max_width, ((height as f32 * ratio).round() as u32).max(1))
    } else {
        (width, height)
    }
}

/// 将采集帧缩放到传输尺寸；若原图已符合尺寸要求，则返回原像素的克隆。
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

/// 将全分辨率、按图块对齐的矩形映射到传输帧坐标。
/// 各轴采用统一缩放比例，使映射后的矩形与缩放画布保持对齐。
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

/// 仅将全分辨率采集画面中的脏区域缩放到传输尺寸。
/// 裁剪时向外扩展少量边距，使双线性滤波能够采样真实的邻近像素，
/// 而不是在区域边缘截断，从而避免控制端画布上出现可见接缝。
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

/// 采集热路径上使用的 `fast_image_resize` SIMD 缩放（双线性卷积）；
/// 将 4K 画面缩放到传输尺寸的速度比 `image` crate 的标量三角滤波快数倍。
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

/// 在不调整尺寸的情况下将图像编码为 JPEG。
///
/// 编码通过 `mozjpeg` 调用 libjpeg-turbo 的 SIMD 4:2:0 路径完成。
/// MozJPEG 默认的 trellis/scan 优化面向归档压缩，在参考主机上每帧 1080p 需 100–160 ms；
/// 而 libjpeg-v6 快速配置在保持 q92 视觉质量基本一致的同时，将单帧耗时降至约 10 ms。
/// 这是实时远程桌面路径，编码延迟比节省百分之几的体积更重要。
pub fn encode_raw_jpeg(pixels: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
    let (width, height) = (pixels.width() as usize, pixels.height() as usize);
    if width == 0 || height == 0 {
        return Err(anyhow!("JPEG 编码失败：空画面"));
    }
    let mut data = Vec::new();
    let mut encoder = Compress::new(ColorSpace::JCS_EXT_RGBA);
    encoder.set_fastest_defaults();
    encoder.set_optimize_coding(false);
    encoder.set_optimize_scans(false);
    encoder.set_size(width, height);
    encoder.set_quality(f32::from(quality.clamp(1, 100)));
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

/// 将采集帧中的归一化坐标映射为 enigo 使用的被控端桌面坐标。
/// 缩放后的 JPEG 仍沿用同一映射关系。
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
        // xcap 返回物理像素边界。被控端在枚举显示器前已启用每显示器 DPI 感知，
        // 因此 SetCursorPos 等 Win32 指针 API 也使用同一套物理像素坐标。
        "windows" => 1.0,
        // xcap 会将 RandR 边界除以 Xft DPI，而 XTest 使用的是 X server 像素坐标。
        "linux" => scale,
        // 在 macOS 上，xcap 与 Quartz 鼠标事件均使用桌面逻辑点。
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
    use aurora_common::proto::MonitorInfo;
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
        // 模拟将 4K 采集画面缩放到 1600x900 后再进行 JPEG 编码。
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
            let _ = crate::infrastructure::system::dirty_rect::changed_region(Some(&prev), &delivery);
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
    #[ignore = "manual micro-benchmark for JPEG encoder choices"]
    fn benchmark_jpeg_encoders() {
        use std::time::Instant;
        fn mozjpeg_fast(pixels: &RgbaImage, quality: u8) -> Vec<u8> {
            let mut data = Vec::new();
            let mut encoder = Compress::new(ColorSpace::JCS_EXT_RGBA);
            encoder.set_fastest_defaults();
            encoder.set_optimize_coding(false);
            encoder.set_optimize_scans(false);
            encoder.set_size(pixels.width() as usize, pixels.height() as usize);
            encoder.set_quality(f32::from(quality.clamp(1, 95)));
            let mut started = encoder.start_compress(&mut data).unwrap();
            started.write_scanlines(pixels.as_raw()).unwrap();
            started.finish().unwrap();
            data
        }
        let mut image = RgbaImage::from_pixel(1920, 1080, Rgba([120, 80, 40, 255]));
        for y in (0..1080).step_by(5) {
            for x in (0..1920).step_by(5) {
                image.put_pixel(x, y, Rgba([(x % 256) as u8, (y % 256) as u8, 200, 255]));
            }
        }
        for quality in [72, 82, 92] {
            let rounds = 5;
            let mut mozjpeg_ms = 0_u128;
            let mut mozjpeg_fast_ms = 0_u128;
            let mut image_ms = 0_u128;
            for _ in 0..rounds {
                let started = Instant::now();
                let _ = encode_raw_jpeg(&image, quality).unwrap();
                mozjpeg_ms += started.elapsed().as_millis();

                let started = Instant::now();
                let _ = mozjpeg_fast(&image, quality);
                mozjpeg_fast_ms += started.elapsed().as_millis();

                let started = Instant::now();
                let rgb = image::RgbImage::from_fn(image.width(), image.height(), |x, y| {
                    let pixel = image.get_pixel(x, y);
                    image::Rgb([pixel[0], pixel[1], pixel[2]])
                });
                let mut jpeg = Vec::new();
                let mut encoder =
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality);
                encoder
                    .encode(
                        rgb.as_raw(),
                        rgb.width(),
                        rgb.height(),
                        image::ExtendedColorType::Rgb8,
                    )
                    .unwrap();
                image_ms += started.elapsed().as_millis();
            }
            println!(
                "1920x1080 q{quality}: mozjpeg {} ms/iter; mozjpeg-fast {} ms/iter; image/zune {} ms/iter",
                mozjpeg_ms / rounds,
                mozjpeg_fast_ms / rounds,
                image_ms / rounds
            );
        }
    }

    #[test]
    #[ignore = "manual benchmark; captures the real desktop"]
    fn benchmark_persistent_capture() {
        use std::time::Instant;

        let mut cache = CaptureCache::new().unwrap();
        let monitor_id = cache.monitors.first().expect("monitor").id;
        let mut samples = Vec::new();
        for _ in 0..30 {
            let started = Instant::now();
            let image = cache.capture_rgba_with_cursor(monitor_id, false).unwrap();
            assert!(!image.is_empty());
            samples.push(started.elapsed().as_millis());
        }
        samples.sort_unstable();
        println!(
            "persistent_capture p50_ms={} p90_ms={} max_ms={}",
            samples[samples.len() / 2],
            samples[samples.len() * 9 / 10],
            samples.last().unwrap()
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
        // 纯色源图像在缩放后应保持纯色。
        assert!(patch
            .pixels()
            .all(|pixel| *pixel == Rgba([10, 20, 30, 255])));
    }

    #[test]
    fn recorder_backoff_scales_and_caps() {
        assert_eq!(recorder_backoff_duration(0), Duration::from_secs(15));
        assert_eq!(recorder_backoff_duration(1), Duration::from_secs(15));
        assert_eq!(recorder_backoff_duration(2), Duration::from_secs(60));
        assert_eq!(recorder_backoff_duration(3), Duration::from_secs(300));
        assert_eq!(recorder_backoff_duration(10), Duration::from_secs(300));
    }

    #[test]
    fn desktop_transition_grace_window_expires_cleanly() {
        let now = Instant::now();
        assert!(!in_desktop_transition(None, now));
        assert!(in_desktop_transition(
            Some(now + DESKTOP_TRANSITION_GRACE),
            now
        ));
        assert!(!in_desktop_transition(
            Some(now + Duration::from_millis(10)),
            now + Duration::from_millis(10)
        ));
        assert!(!in_desktop_transition(
            Some(now - Duration::from_millis(1)),
            now
        ));
    }
}
