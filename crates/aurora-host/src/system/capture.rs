//! 跨平台屏幕采集引擎（对应 Java 工程中的 `infrastructure.system` 层）。

use std::{ // 引入模块 std::
    collections::HashMap, // 字段/参数 collections
    sync::Arc, // 字段/参数 sync
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use anyhow::{anyhow, Context, Result}; // 引入模块 anyhow::
use aurora_proto::proto::{FrameRectInfo, HostInfo, MonitorInfo}; // 引入模块 aurora_proto::proto::
use fast_image_resize::{ // 引入模块 fast_image_resize::
    images::{Image, ImageRef}, // 字段/参数 images
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer, // 构造或分支 FilterType
}; // 结束代码块
use image::RgbaImage; // 引入模块 image::RgbaImage
use mozjpeg::{ColorSpace, Compress}; // 引入模块 mozjpeg::
use parking_lot::Mutex; // 引入模块 parking_lot::Mutex
use xcap::Monitor; // 引入模块 xcap::Monitor

#[derive(Debug, Clone)] // 派生常用特征实现
pub struct CaptureTarget { // 定义结构体 CaptureTarget
    pub monitor: MonitorInfo, // 字段/参数 monitor
    pub primary: bool, // 字段/参数 primary
    pub name: String, // 字段/参数 name
} // 结束代码块

pub fn host_info(device_name: &str) -> Result<(HostInfo, Vec<CaptureTarget>)> { // 定义公开函数 host_info
    // 枚举显示器与后续注入指针必须使用同一套坐标空间（见 `platform::become_dpi_aware`）。
    crate::system::platform::become_dpi_aware(); // 字段/参数 crate
    let monitors = Monitor::all().context("无法枚举显示器")?; // 绑定变量 monitors
    if monitors.is_empty() { // 条件判断
        return Err(anyhow!("没有可用的显示器")); // 返回结果
    } // 结束代码块
    let mut targets = Vec::with_capacity(monitors.len()); // 声明可变变量 targets
    for monitor in monitors { // 遍历循环
        let primary = monitor.is_primary().unwrap_or(false); // 绑定变量 primary
        let info = MonitorInfo { // 绑定变量 info
            id: monitor.id().context("读取显示器 ID 失败")?, // 字段/参数 id
            x: monitor.x().unwrap_or(0), // 字段/参数 x
            y: monitor.y().unwrap_or(0), // 字段/参数 y
            width: monitor.width().context("读取显示器宽度失败")?, // 字段/参数 width
            height: monitor.height().context("读取显示器高度失败")?, // 字段/参数 height
            scale_factor: monitor.scale_factor().unwrap_or(1.0), // 字段/参数 scale_factor
        }; // 结束代码块
        // macOS 的 friendly_name 依赖 AppKit，而 host_info 运行在工作线程上。
        #[cfg(target_os = "macos")] // 条件编译属性
        let name = monitor.name(); // 绑定变量 name
        #[cfg(not(target_os = "macos"))] // 条件编译属性
        let name = monitor.friendly_name().or_else(|_| monitor.name()); // 绑定变量 name
        let name = name.unwrap_or_else(|_| format!("Monitor {}", info.id)); // 绑定变量 name
        targets.push(CaptureTarget { // 执行语句
            monitor: info, // 字段/参数 monitor
            primary, // 传入或列举 primary
            name, // 传入或列举 name
        }); // 结束代码块
    } // 结束代码块
    let primary = targets // 绑定变量 primary
        .iter() // 调用方法 iter
        .find(|target| target.primary) // 调用方法 find
        .or_else(|| targets.first()) // 调用方法 or_else
        .map(|target| target.monitor) // 映射转换值
        .ok_or_else(|| anyhow!("没有主显示器"))?; // 错误处理与转换
    let preferred = targets // 绑定变量 preferred
        .iter() // 调用方法 iter
        .position(|target| target.monitor.id == primary.id) // 调用方法 position
        .unwrap_or(0); // 调用方法 unwrap_or
    if preferred != 0 { // 条件判断
        targets.rotate_left(preferred); // 执行语句
    } // 结束代码块
    let host = HostInfo { // 绑定变量 host
        device_name: device_name.to_string(), // 字段/参数 device_name
        os: std::env::consts::OS.into(), // 字段/参数 os
        arch: std::env::consts::ARCH.into(), // 字段/参数 arch
        app_version: env!("CARGO_PKG_VERSION").into(), // 字段/参数 app_version
        monitors: targets.iter().map(|target| target.monitor).collect(), // 字段/参数 monitors
    }; // 结束代码块
    Ok((host, targets)) // 返回成功结果
} // 结束代码块

pub fn capture_jpeg( // 定义公开函数 capture_jpeg
    target: &CaptureTarget, // 字段/参数 target
    max_width: u32, // 字段/参数 max_width
    quality: u8, // 字段/参数 quality
) -> Result<(Vec<u8>, u32, u32)> { // 执行语句
    let (rgba, width, height) = capture_rgba(target)?; // 解构绑定变量
    encode_jpeg(&rgba, width, height, max_width, quality) // 调用 encode_jpeg
} // 结束代码块

/// 在采集工作线程生命周期内缓存平台显示器句柄。
///
/// `Monitor::all()` 开销较高，此前每帧都会调用。保留句柄可避免重复枚举，
/// 仅在显示器断开或请求的 ID 不存在时才刷新缓存。
pub struct CaptureCache { // 定义结构体 CaptureCache
    monitors: Vec<CachedMonitor>, // 字段/参数 monitors
    frame_notify: Option<Arc<tokio::sync::Notify>>, // 字段/参数 frame_notify
    #[cfg(windows)] // 条件编译属性
    recorder: Option<RecorderState>, // 字段/参数 recorder
    #[cfg(windows)] // 条件编译属性
    recorder_retry_at: Option<Instant>, // 字段/参数 recorder_retry_at
    #[cfg(windows)] // 条件编译属性
    last_reconnect_at: Option<Instant>, // 字段/参数 last_reconnect_at
    #[cfg(windows)] // 条件编译属性
    consecutive_recorder_failures: u32, // 字段/参数 consecutive_recorder_failures
    #[cfg(windows)] // 条件编译属性
    desktop_transition_until: Option<Instant>, // 字段/参数 desktop_transition_until
} // 结束代码块

/// 平台显示器句柄及其物理像素原点，缓存后光标叠加层无需每帧重新读取 DEVMODE。
struct CachedMonitor { // 定义结构体 CachedMonitor
    id: u32, // 字段/参数 id
    monitor: Monitor, // 字段/参数 monitor
    x: i32, // 字段/参数 x
    y: i32, // 字段/参数 y
} // 结束代码块

/// 统一的采集图像容器，同时支持零重排 GPU NV12 帧与用于 JPEG/局部差分路径的标准 RGBA 帧。
#[derive(Clone)] // 派生常用特征实现
pub(crate) enum CapturedImage { // 定义枚举 CapturedImage
    Rgba(Arc<RgbaImage>), // 调用 Rgba
    Nv12 { // 构造或分支 Nv12
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        data: Arc<Vec<u8>>, // 字段/参数 data
    }, // 结束代码块
} // 结束代码块

impl CapturedImage { // 实现方法或特征
    pub(crate) fn dimensions(&self) -> (u32, u32) { // 定义公开函数 dimensions
        match self { // 模式匹配分支
            Self::Rgba(img) => img.dimensions(), // 匹配分支处理
            Self::Nv12 { width, height, .. } => (*width, *height), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn width(&self) -> u32 { // 定义公开函数 width
        self.dimensions().0 // 调用 dimensions
    } // 结束代码块

    pub(crate) fn pixel_format(&self) -> aurora_video::PixelFormat { // 定义公开函数 pixel_format
        match self { // 模式匹配分支
            Self::Rgba(_) => aurora_video::PixelFormat::Rgba, // 匹配分支处理
            Self::Nv12 { .. } => aurora_video::PixelFormat::Nv12, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn as_bytes(&self) -> &[u8] { // 定义公开函数 as_bytes
        match self { // 模式匹配分支
            Self::Rgba(img) => img.as_raw(), // 匹配分支处理
            Self::Nv12 { data, .. } => data.as_slice(), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn ptr_eq(&self, other: &Self) -> bool { // 定义公开函数 ptr_eq
        match (self, other) { // 模式匹配分支
            (Self::Rgba(a), Self::Rgba(b)) => Arc::ptr_eq(a, b), // 匹配分支处理
            ( // 开始代码块
                Self::Nv12 { data: a, .. }, // 执行语句
                Self::Nv12 { data: b, .. }, // 执行语句
            ) => Arc::ptr_eq(a, b), // 匹配分支处理
            _ => false, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn bytes_eq(&self, other: &Self) -> bool { // 定义公开函数 bytes_eq
        self.pixel_format() == other.pixel_format() // 调用 pixel_format
            && self.dimensions() == other.dimensions() // 执行语句
            && self.as_bytes() == other.as_bytes() // 执行语句
    } // 结束代码块

    pub(crate) fn as_rgba(&self) -> Option<&Arc<RgbaImage>> { // 定义公开函数 as_rgba
        match self { // 模式匹配分支
            Self::Rgba(img) => Some(img), // 匹配分支处理
            Self::Nv12 { .. } => None, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn to_rgba(&self) -> Result<Arc<RgbaImage>> { // 定义公开函数 to_rgba
        match self { // 模式匹配分支
            Self::Rgba(img) => Ok(img.clone()), // 匹配分支处理
            Self::Nv12 { // 执行语句
                width, // 传入或列举 width
                height, // 传入或列举 height
                data, // 传入或列举 data
            } => { // 匹配分支处理
                let raw = aurora_video::nv12_to_rgba(data, *width, *height)?; // 绑定变量 raw
                let img = RgbaImage::from_raw(*width, *height, raw) // 绑定变量 img
                    .ok_or_else(|| anyhow!("构造 RGBA 画面失败"))?; // 错误处理与转换
                Ok(Arc::new(img)) // 返回成功结果
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(windows)] // 条件编译属性
struct RecorderState { // 定义结构体 RecorderState
    monitor_id: u32, // 字段/参数 monitor_id
    recorder: crate::system::dxgi_capture::DxgiMonitorRecorder, // 字段/参数 recorder
    last: Option<CapturedImage>, // 字段/参数 last
    delivered_dxgi_frame: bool, // 字段/参数 delivered_dxgi_frame
} // 结束代码块

#[cfg(any(windows, test))] // 条件编译属性
const DESKTOP_TRANSITION_GRACE: Duration = Duration::from_secs(3); // 定义常量 DESKTOP_TRANSITION_GRACE
#[cfg(windows)] // 条件编译属性
const SECURE_DESKTOP_RETRY_DELAY: Duration = Duration::from_millis(250); // 定义常量 SECURE_DESKTOP_RETRY_DELAY
#[cfg(windows)] // 条件编译属性
const TRANSITION_RETRY_DELAY: Duration = Duration::from_millis(400); // 定义常量 TRANSITION_RETRY_DELAY

#[cfg(any(windows, test))] // 条件编译属性
fn in_desktop_transition(until: Option<Instant>, now: Instant) -> bool { // 定义函数 in_desktop_transition
    until.is_some_and(|deadline| now < deadline) // 执行语句
} // 结束代码块

#[cfg(any(windows, test))] // 条件编译属性
fn recorder_backoff_duration(failures: u32) -> Duration { // 定义函数 recorder_backoff_duration
    match failures { // 模式匹配分支
        0 | 1 => Duration::from_secs(15), // 匹配分支处理
        2 => Duration::from_secs(60), // 匹配分支处理
        _ => Duration::from_secs(300), // 匹配分支处理
    } // 结束代码块
} // 结束代码块

impl CaptureCache { // 实现方法或特征
    pub fn new() -> Result<Self> { // 定义公开函数 new
        let mut cache = Self { // 声明可变变量 cache
            monitors: Vec::new(), // 字段/参数 monitors
            frame_notify: None, // 字段/参数 frame_notify
            #[cfg(windows)] // 条件编译属性
            recorder: None, // 字段/参数 recorder
            #[cfg(windows)] // 条件编译属性
            recorder_retry_at: None, // 字段/参数 recorder_retry_at
            #[cfg(windows)] // 条件编译属性
            last_reconnect_at: None, // 字段/参数 last_reconnect_at
            #[cfg(windows)] // 条件编译属性
            consecutive_recorder_failures: 0, // 字段/参数 consecutive_recorder_failures
            #[cfg(windows)] // 条件编译属性
            desktop_transition_until: None, // 字段/参数 desktop_transition_until
        }; // 结束代码块
        cache.refresh()?; // 错误向上传播
        Ok(cache) // 返回成功结果
    } // 结束代码块

    pub(crate) fn set_frame_notify(&mut self, notify: Arc<tokio::sync::Notify>) { // 定义公开函数 set_frame_notify
        self.frame_notify = Some(notify); // 赋值 self.frame_notify
    } // 结束代码块

    pub(crate) fn set_target_fps(&self, fps: u8) { // 定义公开函数 set_target_fps
        #[cfg(windows)] // 条件编译属性
        if let Some(state) = self.recorder.as_ref() { // 模式匹配条件分支
            let interval = Duration::from_secs_f64(1.0 / f64::from(fps.clamp(1, 120))); // 绑定变量 interval
            state.recorder.set_min_interval(interval); // 执行语句
        } // 结束代码块
        #[cfg(not(windows))] // 条件编译属性
        let _ = fps; // 绑定变量 _
    } // 结束代码块

    pub(crate) fn mark_desktop_transition(&mut self) { // 定义公开函数 mark_desktop_transition
        #[cfg(windows)] // 条件编译属性
        { // 开始代码块
            self.desktop_transition_until = Some(Instant::now() + DESKTOP_TRANSITION_GRACE); // 赋值 self.desktop_transiti...
            self.recorder_retry_at = None; // 赋值 self.recorder_retry_at
        } // 结束代码块
    } // 结束代码块

    pub fn capture_jpeg( // 定义公开函数 capture_jpeg
        &mut self, // 执行语句
        monitor_id: u32, // 字段/参数 monitor_id
        max_width: u32, // 字段/参数 max_width
        quality: u8, // 字段/参数 quality
    ) -> Result<(Vec<u8>, u32, u32)> { // 执行语句
        let rgba = self.capture_rgba(monitor_id)?; // 绑定变量 rgba
        encode_jpeg(&rgba, rgba.width(), rgba.height(), max_width, quality) // 调用 encode_jpeg
    } // 结束代码块

    pub fn capture_rgba(&mut self, monitor_id: u32) -> Result<RgbaImage> { // 定义公开函数 capture_rgba
        self.capture_rgba_with_cursor(monitor_id, true) // 调用 capture_rgba_with_cursor
    } // 结束代码块

    /// 与 [`Self::capture_rgba`] 类似，但仅在控制端无法自行合成光标时才将物理光标烧录进像素。
    pub fn capture_rgba_with_cursor( // 定义公开函数 capture_rgba_with_cursor
        &mut self, // 执行语句
        monitor_id: u32, // 字段/参数 monitor_id
        overlay_cursor: bool, // 字段/参数 overlay_cursor
    ) -> Result<RgbaImage> { // 执行语句
        self.capture_shared(monitor_id, overlay_cursor) // 调用 capture_shared
            .map(|pixels| (*pixels).clone()) // 映射转换值
    } // 结束代码块

    pub(crate) fn capture_shared( // 定义公开函数 capture_shared
        &mut self, // 执行语句
        monitor_id: u32, // 字段/参数 monitor_id
        overlay_cursor: bool, // 字段/参数 overlay_cursor
    ) -> Result<Arc<RgbaImage>> { // 执行语句
        self.capture_shared_ex(monitor_id, overlay_cursor, false)? // 调用 capture_shared_ex
            .to_rgba() // 调用方法 to_rgba
    } // 结束代码块

    pub(crate) fn capture_shared_ex( // 定义公开函数 capture_shared_ex
        &mut self, // 执行语句
        monitor_id: u32, // 字段/参数 monitor_id
        overlay_cursor: bool, // 字段/参数 overlay_cursor
        prefer_nv12: bool, // 字段/参数 prefer_nv12
    ) -> Result<CapturedImage> { // 执行语句
        if self.find(monitor_id).is_none() { // 条件判断
            self.refresh()?; // 调用 refresh
        } // 结束代码块
        let want_nv12 = prefer_nv12 && !overlay_cursor; // 绑定变量 want_nv12
        #[cfg(windows)] // 条件编译属性
        if self.recorder_retry_at.is_none_or(|at| Instant::now() >= at) { // 条件判断
            match self.capture_from_recorder(monitor_id, overlay_cursor, want_nv12) { // 模式匹配分支
                Ok(pixels) => return Ok(pixels), // 返回成功结果
                Err(error) => { // 返回错误结果
                    let now = Instant::now(); // 绑定变量 now
                    let secure_now = // 绑定变量 secure_now
                        crate::system::platform::secure_desktop_active() // 字段/参数 crate
                            == Some(true); // 执行语句
                    let transitioning = in_desktop_transition(self.desktop_transition_until, now); // 绑定变量 transitioning
                    if secure_now { // 条件判断
                        tracing::debug!( // 记录运行日志
                            error = %format!("{error:#}"), // 赋值 error
                            "DXGI 采集因安全桌面切换中断，保持低延迟重试" // 执行语句
                        ); // 执行语句
                        self.stop_recorder(); // 调用 stop_recorder
                        self.recorder_retry_at = Some(now + SECURE_DESKTOP_RETRY_DELAY); // 赋值 self.recorder_retry_at
                    } else if transitioning { // 否则若满足条件
                        tracing::debug!( // 记录运行日志
                            error = %format!("{error:#}"), // 赋值 error
                            "DXGI 采集处于桌面切换宽限期，跳过长退避" // 执行语句
                        ); // 执行语句
                        self.stop_recorder(); // 调用 stop_recorder
                        self.recorder_retry_at = Some(now + TRANSITION_RETRY_DELAY); // 赋值 self.recorder_retry_at
                    } else { // 否则分支
                        self.consecutive_recorder_failures = // 赋值 self.consecutive_reco...
                            self.consecutive_recorder_failures.saturating_add(1); // 执行语句
                        let backoff = recorder_backoff_duration(self.consecutive_recorder_failures); // 绑定变量 backoff
                        tracing::warn!( // 记录运行日志
                            error = %format!("{error:#}"), // 赋值 error
                            failures = self.consecutive_recorder_failures, // 赋值 failures
                            backoff_secs = backoff.as_secs(), // 赋值 backoff_secs
                            "persistent screen capture unavailable; using fallback" // 执行语句
                        ); // 执行语句
                        self.stop_recorder(); // 调用 stop_recorder
                        self.recorder_retry_at = Some(now + backoff); // 赋值 self.recorder_retry_at
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        let _ = want_nv12; // 绑定变量 _
        self.capture_single(monitor_id, overlay_cursor) // 调用 capture_single
            .map(CapturedImage::Rgba) // 映射转换值
    } // 结束代码块

    pub(crate) fn is_event_driven(&self, monitor_id: u32) -> bool { // 定义公开函数 is_event_driven
        #[cfg(windows)] // 条件编译属性
        { // 开始代码块
            return self.recorder.as_ref().is_some_and(|state| { // 返回结果
                state.monitor_id == monitor_id && state.last.is_some() // 执行语句
            }); // 结束代码块
        } // 结束代码块
        #[cfg(not(windows))] // 条件编译属性
        { // 开始代码块
            let _ = monitor_id; // 绑定变量 _
            false // 布尔常量值
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn has_pending_frame(&self, monitor_id: u32) -> bool { // 定义公开函数 has_pending_frame
        #[cfg(windows)] // 条件编译属性
        { // 开始代码块
            return self.recorder.as_ref().is_some_and(|state| { // 返回结果
                state.monitor_id == monitor_id && state.recorder.has_pending_frame() // 执行语句
            }); // 结束代码块
        } // 结束代码块
        #[cfg(not(windows))] // 条件编译属性
        { // 开始代码块
            let _ = monitor_id; // 绑定变量 _
            false // 布尔常量值
        } // 结束代码块
    } // 结束代码块

    fn capture_single(&mut self, monitor_id: u32, overlay_cursor: bool) -> Result<Arc<RgbaImage>> { // 定义函数 capture_single
        let mut rgba = match self // 声明可变变量 rgba
            .find(monitor_id) // 调用方法 find
            .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))? // 错误处理与转换
            .monitor // 调用方法 monitor
            .capture_image() // 调用方法 capture_image
        { // 开始代码块
            Ok(image) => image, // 返回成功结果
            Err(first_error) => { // 返回错误结果
                // 共享期间显示器可能发生重新插拔。在判定帧失败前先刷新一次并用新句柄重试。
                self.refresh()?; // 调用 refresh
                self.find(monitor_id) // 调用 find
                    .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))? // 错误处理与转换
                    .monitor // 调用方法 monitor
                    .capture_image() // 调用方法 capture_image
                    .with_context(|| format!("屏幕采集失败: {first_error}"))? // 错误处理与转换
            } // 结束代码块
        }; // 结束代码块
        let (width, height) = (rgba.width(), rgba.height()); // 解构绑定变量
        if width == 0 || height == 0 { // 条件判断
            return Err(anyhow!("采集到空画面")); // 返回结果
        } // 结束代码块
        let cached = self // 绑定变量 cached
            .find(monitor_id) // 调用方法 find
            .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?; // 错误处理与转换
        if overlay_cursor { // 条件判断
            crate::system::host_cursor::overlay(&mut rgba, cached.x, cached.y); // 字段/参数 crate
        } // 结束代码块
        Ok(Arc::new(rgba)) // 返回成功结果
    } // 结束代码块

    #[cfg(windows)] // 条件编译属性
    fn capture_from_recorder( // 定义函数 capture_from_recorder
        &mut self, // 执行语句
        monitor_id: u32, // 字段/参数 monitor_id
        overlay_cursor: bool, // 字段/参数 overlay_cursor
        prefer_nv12: bool, // 字段/参数 prefer_nv12
    ) -> Result<CapturedImage> { // 执行语句
        let mut retried_reconnect = false; // 声明可变变量 retried_reconnect
        loop { // 持续循环
            if self // 条件判断
                .recorder // 调用方法 recorder
                .as_ref() // 调用方法 as_ref
                .is_none_or(|state| state.monitor_id != monitor_id) // 调用方法 is_none_or
            { // 开始代码块
                self.stop_recorder(); // 调用 stop_recorder
                let recorder = crate::system::dxgi_capture::DxgiMonitorRecorder::start( // 绑定变量 recorder
                    monitor_id, // 传入或列举 monitor_id
                    self.frame_notify.clone(), // 执行语句
                    prefer_nv12, // 传入或列举 prefer_nv12
                )?; // 错误向上传播
                self.recorder = Some(RecorderState { // 赋值 self.recorder
                    monitor_id, // 传入或列举 monitor_id
                    recorder, // 传入或列举 recorder
                    last: None, // 字段/参数 last
                    delivered_dxgi_frame: false, // 字段/参数 delivered_dxgi_frame
                }); // 结束代码块
            } // 结束代码块
            let (origin_x, origin_y) = self // 解构绑定变量
                .origin(monitor_id) // 调用方法 origin
                .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?; // 错误处理与转换
            let wrap = |frame: crate::system::dxgi_capture::DxgiFrame| match frame { // 绑定变量 wrap
                crate::system::dxgi_capture::DxgiFrame::Rgba(img) => { // 匹配分支处理
                    CapturedImage::Rgba(img) // 执行语句
                } // 结束代码块
                crate::system::dxgi_capture::DxgiFrame::Nv12 { // 字段/参数 crate
                    width, // 传入或列举 width
                    height, // 传入或列举 height
                    data, // 传入或列举 data
                } => CapturedImage::Nv12 { // 匹配分支处理
                    width, // 传入或列举 width
                    height, // 传入或列举 height
                    data, // 传入或列举 data
                }, // 结束代码块
            }; // 结束代码块
            let mut got_dxgi_frame = false; // 声明可变变量 got_dxgi_frame
            let take_res = { // 绑定变量 take_res
                let state = self // 绑定变量 state
                    .recorder // 调用方法 recorder
                    .as_mut() // 调用方法 as_mut
                    .ok_or_else(|| anyhow!("持续屏幕采集器未初始化"))?; // 错误处理与转换
                let had_last = state.last.is_some(); // 绑定变量 had_last
                match state.recorder.try_take_latest(prefer_nv12) { // 模式匹配分支
                    Ok(Some(frame)) => { // 返回成功结果
                        state.last = Some(wrap(frame)); // 赋值 state.last
                        state.delivered_dxgi_frame = true; // 赋值 state.delivered_dxgi_...
                        got_dxgi_frame = true; // 赋值 got_dxgi_frame
                        Ok(None) // 返回成功结果
                    } // 结束代码块
                    Ok(None) if had_last => Ok(None), // 返回成功结果
                    Ok(None) => { // 返回成功结果
                        let deadline = Instant::now() + Duration::from_millis(250); // 绑定变量 deadline
                        loop { // 持续循环
                            match state.recorder.try_take_latest(prefer_nv12) { // 模式匹配分支
                                Ok(Some(frame)) => { // 返回成功结果
                                    state.last = Some(wrap(frame)); // 赋值 state.last
                                    state.delivered_dxgi_frame = true; // 赋值 state.delivered_dxgi_...
                                    got_dxgi_frame = true; // 赋值 got_dxgi_frame
                                    break Ok(None); // 跳出循环
                                } // 结束代码块
                                Ok(None) => { // 返回成功结果
                                    if Instant::now() >= deadline { // 条件判断
                                        // 桌面完全静止时 DXGI 不会主动产生新呈现帧；
                                        // 保留健康的 DXGI 会话，先借一次 GDI 静态帧作为初始画面。
                                        break Ok(Some(())); // 跳出循环
                                    } // 结束代码块
                                    std::thread::sleep(Duration::from_millis(5)); // 字段/参数 std
                                } // 结束代码块
                                Err(err) => break Err(err), // 返回错误结果
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    Err(err) => Err(err), // 返回错误结果
                } // 结束代码块
            }; // 结束代码块
            if got_dxgi_frame { // 条件判断
                self.consecutive_recorder_failures = 0; // 赋值 self.consecutive_reco...
            } // 结束代码块
            match take_res { // 模式匹配分支
                Ok(None) => { // 返回成功结果
                    let pixels = self // 绑定变量 pixels
                        .recorder // 调用方法 recorder
                        .as_ref() // 调用方法 as_ref
                        .and_then(|state| state.last.clone()) // 映射转换值
                        .ok_or_else(|| anyhow!("持续屏幕采集没有可用帧"))?; // 错误处理与转换
                    if overlay_cursor { // 条件判断
                        let mut overlaid = (*pixels.to_rgba()?).clone(); // 声明可变变量 overlaid
                        crate::system::host_cursor::overlay( // 字段/参数 crate
                            &mut overlaid, // 执行语句
                            origin_x, // 传入或列举 origin_x
                            origin_y, // 传入或列举 origin_y
                        ); // 执行语句
                        return Ok(CapturedImage::Rgba(Arc::new(overlaid))); // 返回结果
                    } // 结束代码块
                    return Ok(pixels); // 返回结果
                } // 结束代码块
                Ok(Some(())) => { // 返回成功结果
                    let gdi_frame = self.capture_single(monitor_id, false)?; // 绑定变量 gdi_frame
                    if let Some(state) = self.recorder.as_mut() { // 模式匹配条件分支
                        state.last = Some(CapturedImage::Rgba(gdi_frame.clone())); // 赋值 state.last
                    } // 结束代码块
                    if overlay_cursor { // 条件判断
                        let mut overlaid = (*gdi_frame).clone(); // 声明可变变量 overlaid
                        crate::system::host_cursor::overlay( // 字段/参数 crate
                            &mut overlaid, // 执行语句
                            origin_x, // 传入或列举 origin_x
                            origin_y, // 传入或列举 origin_y
                        ); // 执行语句
                        return Ok(CapturedImage::Rgba(Arc::new(overlaid))); // 返回结果
                    } // 结束代码块
                    return Ok(CapturedImage::Rgba(gdi_frame)); // 返回结果
                } // 结束代码块
                Err(err) => { // 返回错误结果
                    let delivered = self // 绑定变量 delivered
                        .recorder // 调用方法 recorder
                        .as_ref() // 调用方法 as_ref
                        .is_some_and(|state| state.delivered_dxgi_frame); // 调用方法 is_some_and
                    self.stop_recorder(); // 调用 stop_recorder
                    let can_reconnect = err.recoverable // 绑定变量 can_reconnect
                        && delivered // 执行语句
                        && !retried_reconnect // 执行语句
                        && self // 执行语句
                            .last_reconnect_at // 调用方法 last_reconnect_at
                            .is_none_or(|t| t.elapsed() >= Duration::from_secs(3)); // 调用方法 is_none_or
                    if can_reconnect { // 条件判断
                        tracing::info!(error = %err.message, "DXGI 采集会话中断，尝试立即重建"); // 记录运行日志
                        self.last_reconnect_at = Some(Instant::now()); // 赋值 self.last_reconnect_at
                        retried_reconnect = true; // 赋值 retried_reconnect
                        continue; // 跳过本轮继续循环
                    } // 结束代码块
                    return Err(anyhow!("{}", err.message)); // 返回结果
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    #[cfg(windows)] // 条件编译属性
    fn stop_recorder(&mut self) { // 定义函数 stop_recorder
        let _ = self.recorder.take(); // 绑定变量 _
    } // 结束代码块

    pub(crate) fn reset_recorder(&mut self) { // 定义公开函数 reset_recorder
        #[cfg(windows)] // 条件编译属性
        { // 开始代码块
            self.stop_recorder(); // 调用 stop_recorder
            self.recorder_retry_at = None; // 赋值 self.recorder_retry_at
            self.last_reconnect_at = None; // 赋值 self.last_reconnect_at
            self.consecutive_recorder_failures = 0; // 赋值 self.consecutive_reco...
        } // 结束代码块
    } // 结束代码块

    pub fn origin(&self, monitor_id: u32) -> Option<(i32, i32)> { // 定义公开函数 origin
        self.find(monitor_id).map(|cached| (cached.x, cached.y)) // 调用 find
    } // 结束代码块

    fn find(&self, monitor_id: u32) -> Option<&CachedMonitor> { // 定义函数 find
        self.monitors.iter().find(|cached| cached.id == monitor_id) // 执行语句
    } // 结束代码块

    fn refresh(&mut self) -> Result<()> { // 定义函数 refresh
        #[cfg(windows)] // 条件编译属性
        self.stop_recorder(); // 调用 stop_recorder
        self.monitors = Monitor::all() // 赋值 self.monitors
            .context("无法重新枚举显示器")? // 错误处理与转换
            .into_iter() // 调用方法 into_iter
            .filter_map(|monitor| { // 调用方法 filter_map
                let id = monitor.id().ok()?; // 绑定变量 id
                let x = monitor.x().unwrap_or(0); // 绑定变量 x
                let y = monitor.y().unwrap_or(0); // 绑定变量 y
                Some(CachedMonitor { id, monitor, x, y }) // 构造有值选项
            }) // 结束代码块
            .collect(); // 收集为集合
        Ok(()) // 返回成功结果
    } // 结束代码块
} // 结束代码块

impl Drop for CaptureCache { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        #[cfg(windows)] // 条件编译属性
        self.stop_recorder(); // 调用 stop_recorder
    } // 结束代码块
} // 结束代码块

/// 观看同一显示器的多个会话会共享最近的采集帧。
#[derive(Default)] // 派生常用特征实现
pub(crate) struct SharedCapture { // 定义结构体 SharedCapture
    monitors: Mutex<HashMap<(u32, bool, bool), Arc<Mutex<MonitorCapture>>>>, // 字段/参数 monitors
} // 结束代码块

type MonitorCapture = Option<Arc<CapturedPixels>>; // 定义类型别名 MonitorCapture

pub(crate) struct CapturedPixels { // 定义结构体 CapturedPixels
    pub(crate) pixels: CapturedImage, // 字段/参数 pixels
    pub(crate) timestamp_ms: u64, // 字段/参数 timestamp_ms
    captured_at: Instant, // 字段/参数 captured_at
    scaled: Mutex<HashMap<u32, Arc<RgbaImage>>>, // 字段/参数 scaled
} // 结束代码块

impl SharedCapture { // 实现方法或特征
    pub(crate) fn sample_ex( // 定义公开函数 sample_ex
        &self, // 执行语句
        source: &mut CaptureCache, // 字段/参数 source
        cursor_cache: &mut crate::system::host_cursor::CursorGeometryCache, // 字段/参数 cursor_cache
        monitor_id: u32, // 字段/参数 monitor_id
        overlay_cursor: bool, // 字段/参数 overlay_cursor
        prefer_nv12: bool, // 字段/参数 prefer_nv12
    ) -> Result<(Arc<CapturedPixels>, Option<crate::system::host_cursor::CursorSample>)> { // 执行语句
        let cursor = match source.origin(monitor_id) { // 绑定变量 cursor
            Some((x, y)) => crate::system::host_cursor::sample(x, y, cursor_cache), // 构造有值选项
            None => None, // 匹配分支处理
        }; // 结束代码块
        let want_nv12 = prefer_nv12 && !overlay_cursor; // 绑定变量 want_nv12
        let key = (monitor_id, overlay_cursor, want_nv12); // 绑定变量 key
        let slot = self.monitors.lock().entry(key).or_default().clone(); // 绑定变量 slot
        let mut latest = slot.lock(); // 声明可变变量 latest
        if let Some(sample) = latest // 模式匹配条件分支
            .as_ref() // 调用方法 as_ref
            .filter(|sample| sample.captured_at.elapsed() < Duration::from_millis(2)) // 按条件过滤
        { // 开始代码块
            return Ok((sample.clone(), cursor)); // 返回结果
        } // 结束代码块
        let timestamp_ms = aurora_proto::proto::now_ms(); // 绑定变量 timestamp_ms
        let pixels = source.capture_shared_ex(monitor_id, overlay_cursor, want_nv12)?; // 绑定变量 pixels
        let sample = Arc::new(CapturedPixels { // 绑定变量 sample
            pixels, // 传入或列举 pixels
            timestamp_ms, // 传入或列举 timestamp_ms
            captured_at: Instant::now(), // 字段/参数 captured_at
            scaled: Mutex::default(), // 字段/参数 scaled
        }); // 结束代码块
        *latest = Some(sample.clone()); // 赋值 *latest
        Ok((sample, cursor)) // 返回成功结果
    } // 结束代码块

    pub(crate) fn clear(&self) { // 定义公开函数 clear
        self.monitors.lock().clear(); // 执行语句
    } // 结束代码块
} // 结束代码块

impl CapturedPixels { // 实现方法或特征
    pub(crate) fn delivery(&self, max_width: u32) -> CapturedImage { // 定义公开函数 delivery
        if self.pixels.width() <= max_width { // 条件判断
            return self.pixels.clone(); // 返回结果
        } // 结束代码块
        match &self.pixels { // 模式匹配分支
            CapturedImage::Rgba(rgba) => CapturedImage::Rgba( // 匹配分支处理
                self.scaled // 执行语句
                    .lock() // 调用方法 lock
                    .entry(max_width) // 调用方法 entry
                    .or_insert_with(|| Arc::new(downscale(rgba, max_width).0)) // 调用方法 or_insert_with
                    .clone(), // 克隆数据
            ), // 结束代码块
            // 原画质下 max_width=7680，此分支不会走入；直接透传 NV12。
            CapturedImage::Nv12 { .. } => self.pixels.clone(), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

pub fn capture_rgba(target: &CaptureTarget) -> Result<(RgbaImage, u32, u32)> { // 定义公开函数 capture_rgba
    let monitors = Monitor::all().context("无法重新枚举显示器")?; // 绑定变量 monitors
    let monitor = monitors // 绑定变量 monitor
        .into_iter() // 调用方法 into_iter
        .find(|monitor| monitor.id().ok() == Some(target.monitor.id)) // 调用方法 find
        .ok_or_else(|| anyhow!("显示器 {} 已断开", target.monitor.id))?; // 错误处理与转换
    let mut image = monitor.capture_image().context("屏幕采集失败")?; // 声明可变变量 image
    crate::system::host_cursor::overlay( // 字段/参数 crate
        &mut image, // 执行语句
        monitor.x().unwrap_or(0), // 执行语句
        monitor.y().unwrap_or(0), // 执行语句
    ); // 执行语句
    let width = image.width(); // 绑定变量 width
    let height = image.height(); // 绑定变量 height
    if width == 0 || height == 0 { // 条件判断
        return Err(anyhow!("采集到空画面")); // 返回结果
    } // 结束代码块
    Ok((image, width, height)) // 返回成功结果
} // 结束代码块

pub fn encode_jpeg( // 定义公开函数 encode_jpeg
    rgba: &RgbaImage, // 字段/参数 rgba
    width: u32, // 字段/参数 width
    height: u32, // 字段/参数 height
    max_width: u32, // 字段/参数 max_width
    quality: u8, // 字段/参数 quality
) -> Result<(Vec<u8>, u32, u32)> { // 执行语句
    let (target_width, target_height) = delivery_size(width, height, max_width); // 解构绑定变量
    let resized; // 绑定变量 resized
    let pixels = if target_width != width || target_height != height { // 绑定变量 pixels
        resized = resize_rgba(rgba, target_width, target_height).unwrap_or_else(|| { // 赋值 resized
            image::imageops::resize( // 字段/参数 image
                rgba, // 传入或列举 rgba
                target_width, // 传入或列举 target_width
                target_height, // 传入或列举 target_height
                image::imageops::FilterType::Triangle, // 字段/参数 image
            ) // 结束代码块
        }); // 结束代码块
        &resized // 执行语句
    } else { // 否则分支
        rgba // 执行语句
    }; // 结束代码块
    let data = encode_raw_jpeg(pixels, quality)?; // 绑定变量 data
    Ok((data, pixels.width(), pixels.height())) // 返回成功结果
} // 结束代码块

/// 计算采集帧的传输尺寸，保持与最初 JPEG 路径完全一致的规则：
/// 目标宽度下限钳制为 320 px，按比例缩放，并将高度四舍五入到最近像素。
pub fn delivery_size(width: u32, height: u32, max_width: u32) -> (u32, u32) { // 定义公开函数 delivery_size
    let max_width = max_width.max(320); // 绑定变量 max_width
    if width > max_width { // 条件判断
        let ratio = max_width as f32 / width as f32; // 绑定变量 ratio
        (max_width, ((height as f32 * ratio).round() as u32).max(1)) // 执行语句
    } else { // 否则分支
        (width, height) // 执行语句
    } // 结束代码块
} // 结束代码块

/// 将采集帧缩放到传输尺寸；若原图已符合尺寸要求，则返回原像素的克隆。
pub fn downscale(rgba: &RgbaImage, max_width: u32) -> (RgbaImage, u32, u32) { // 定义公开函数 downscale
    let (target_width, target_height) = delivery_size(rgba.width(), rgba.height(), max_width); // 解构绑定变量
    if target_width != rgba.width() || target_height != rgba.height() { // 条件判断
        ( // 开始代码块
            resize_rgba(rgba, target_width, target_height).unwrap_or_else(|| { // 调用 resize_rgba
                image::imageops::resize( // 字段/参数 image
                    rgba, // 传入或列举 rgba
                    target_width, // 传入或列举 target_width
                    target_height, // 传入或列举 target_height
                    image::imageops::FilterType::Triangle, // 字段/参数 image
                ) // 结束代码块
            }), // 执行语句
            target_width, // 传入或列举 target_width
            target_height, // 传入或列举 target_height
        ) // 结束代码块
    } else { // 否则分支
        (rgba.clone(), target_width, target_height) // 执行语句
    } // 结束代码块
} // 结束代码块

/// 将全分辨率、按图块对齐的矩形映射到传输帧坐标。
/// 各轴采用统一缩放比例，使映射后的矩形与缩放画布保持对齐。
pub fn map_rect_to_delivery( // 定义公开函数 map_rect_to_delivery
    rect: FrameRectInfo, // 字段/参数 rect
    full_width: u32, // 字段/参数 full_width
    full_height: u32, // 字段/参数 full_height
    delivery_width: u32, // 字段/参数 delivery_width
    delivery_height: u32, // 字段/参数 delivery_height
) -> FrameRectInfo { // 执行语句
    let sx = delivery_width as f64 / full_width as f64; // 绑定变量 sx
    let sy = delivery_height as f64 / full_height as f64; // 绑定变量 sy
    let x = (rect.x as f64 * sx).round() as u32; // 绑定变量 x
    let y = (rect.y as f64 * sy).round() as u32; // 绑定变量 y
    let x1 = ((rect.x + rect.width) as f64 * sx).round() as u32; // 绑定变量 x1
    let y1 = ((rect.y + rect.height) as f64 * sy).round() as u32; // 绑定变量 y1
    FrameRectInfo { // 构造或分支 FrameRectInfo
        frame_width: delivery_width, // 字段/参数 frame_width
        frame_height: delivery_height, // 字段/参数 frame_height
        x, // 传入或列举 x
        y, // 传入或列举 y
        width: x1.saturating_sub(x).max(1), // 字段/参数 width
        height: y1.saturating_sub(y).max(1), // 字段/参数 height
    } // 结束代码块
} // 结束代码块

/// 仅将全分辨率采集画面中的脏区域缩放到传输尺寸。
/// 裁剪时向外扩展少量边距，使双线性滤波能够采样真实的邻近像素，
/// 而不是在区域边缘截断，从而避免控制端画布上出现可见接缝。
pub fn downscale_region( // 定义公开函数 downscale_region
    full: &RgbaImage, // 字段/参数 full
    rect: FrameRectInfo, // 字段/参数 rect
    delivery_width: u32, // 字段/参数 delivery_width
    delivery_height: u32, // 字段/参数 delivery_height
) -> (RgbaImage, FrameRectInfo) { // 执行语句
    const MARGIN: u32 = 16; // 定义常量 MARGIN
    let x0 = rect.x.saturating_sub(MARGIN); // 绑定变量 x0
    let y0 = rect.y.saturating_sub(MARGIN); // 绑定变量 y0
    let x1 = (rect.x + rect.width) // 绑定变量 x1
        .saturating_add(MARGIN) // 调用方法 saturating_add
        .min(full.width()); // 调用方法 min
    let y1 = (rect.y + rect.height) // 绑定变量 y1
        .saturating_add(MARGIN) // 调用方法 saturating_add
        .min(full.height()); // 调用方法 min
    let crop_width = x1 - x0; // 绑定变量 crop_width
    let crop_height = y1 - y0; // 绑定变量 crop_height
    let cropped = image::imageops::crop_imm(full, x0, y0, crop_width, crop_height).to_image(); // 绑定变量 cropped
    let sx = delivery_width as f64 / full.width() as f64; // 绑定变量 sx
    let sy = delivery_height as f64 / full.height() as f64; // 绑定变量 sy
    let dx = (x0 as f64 * sx).round() as u32; // 绑定变量 dx
    let dy = (y0 as f64 * sy).round() as u32; // 绑定变量 dy
    let target_width = ((x1 as f64 * sx).round() as u32).saturating_sub(dx).max(1); // 绑定变量 target_width
    let target_height = ((y1 as f64 * sy).round() as u32).saturating_sub(dy).max(1); // 绑定变量 target_height
    let patch = resize_rgba(&cropped, target_width, target_height).unwrap_or_else(|| { // 绑定变量 patch
        image::imageops::resize( // 字段/参数 image
            &cropped, // 执行语句
            target_width, // 传入或列举 target_width
            target_height, // 传入或列举 target_height
            image::imageops::FilterType::Triangle, // 字段/参数 image
        ) // 结束代码块
    }); // 结束代码块
    let rect = FrameRectInfo { // 绑定变量 rect
        frame_width: delivery_width, // 字段/参数 frame_width
        frame_height: delivery_height, // 字段/参数 frame_height
        x: dx, // 字段/参数 x
        y: dy, // 字段/参数 y
        width: patch.width(), // 字段/参数 width
        height: patch.height(), // 字段/参数 height
    }; // 结束代码块
    (patch, rect) // 执行语句
} // 结束代码块

/// 采集热路径上使用的 `fast_image_resize` SIMD 缩放（双线性卷积）；
/// 将 4K 画面缩放到传输尺寸的速度比 `image` crate 的标量三角滤波快数倍。
fn resize_rgba(rgba: &RgbaImage, target_width: u32, target_height: u32) -> Option<RgbaImage> { // 定义函数 resize_rgba
    let src = ImageRef::new(rgba.width(), rgba.height(), rgba.as_raw(), PixelType::U8x4).ok()?; // 绑定变量 src
    let mut dst = Image::new(target_width, target_height, PixelType::U8x4); // 声明可变变量 dst
    let mut resizer = Resizer::new(); // 声明可变变量 resizer
    resizer // 执行语句
        .resize( // 调用方法 resize
            &src, // 执行语句
            &mut dst, // 执行语句
            &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)), // 执行语句
        ) // 结束代码块
        .ok()?; // 调用方法 ok
    RgbaImage::from_raw(target_width, target_height, dst.into_vec()) // 执行语句
} // 结束代码块

/// 在不调整尺寸的情况下将图像编码为 JPEG。
///
/// 编码通过 `mozjpeg` 调用 libjpeg-turbo 的 SIMD 4:2:0 路径完成。
/// MozJPEG 默认的 trellis/scan 优化面向归档压缩，在参考主机上每帧 1080p 需 100–160 ms；
/// 而 libjpeg-v6 快速配置在保持 q92 视觉质量基本一致的同时，将单帧耗时降至约 10 ms。
/// 这是实时远程桌面路径，编码延迟比节省百分之几的体积更重要。
pub fn encode_raw_jpeg(pixels: &RgbaImage, quality: u8) -> Result<Vec<u8>> { // 定义公开函数 encode_raw_jpeg
    let (width, height) = (pixels.width() as usize, pixels.height() as usize); // 解构绑定变量
    if width == 0 || height == 0 { // 条件判断
        return Err(anyhow!("JPEG 编码失败：空画面")); // 返回结果
    } // 结束代码块
    let mut data = Vec::new(); // 声明可变变量 data
    let mut encoder = Compress::new(ColorSpace::JCS_EXT_RGBA); // 声明可变变量 encoder
    encoder.set_fastest_defaults(); // 执行语句
    encoder.set_optimize_coding(false); // 执行语句
    encoder.set_optimize_scans(false); // 执行语句
    encoder.set_size(width, height); // 执行语句
    encoder.set_quality(f32::from(quality.clamp(1, 100))); // 执行语句
    let mut started = encoder // 声明可变变量 started
        .start_compress(&mut data) // 调用方法 start_compress
        .map_err(|err| anyhow!("JPEG 编码失败: {err}"))?; // 错误处理与转换
    started // 执行语句
        .write_scanlines(pixels.as_raw()) // 调用方法 write_scanlines
        .map_err(|err| anyhow!("JPEG 编码失败: {err}"))?; // 错误处理与转换
    started // 执行语句
        .finish() // 调用方法 finish
        .map_err(|err| anyhow!("JPEG 编码失败: {err}"))?; // 错误处理与转换
    Ok(data) // 返回成功结果
} // 结束代码块

/// 将采集帧中的归一化坐标映射为 enigo 使用的被控端桌面坐标。
/// 缩放后的 JPEG 仍沿用同一映射关系。
pub fn map_to_screen( // 定义公开函数 map_to_screen
    monitor: &MonitorInfo, // 字段/参数 monitor
    frame_width: u32, // 字段/参数 frame_width
    frame_height: u32, // 字段/参数 frame_height
    x: f64, // 字段/参数 x
    y: f64, // 字段/参数 y
) -> (i32, i32) { // 执行语句
    if monitor.width == 0 || monitor.height == 0 { // 条件判断
        return (monitor.x, monitor.y); // 返回结果
    } // 结束代码块
    let expected_ratio = monitor.width as f64 / monitor.height as f64; // 绑定变量 expected_ratio
    if frame_width != 0 && frame_height != 0 { // 条件判断
        let actual_ratio = frame_width as f64 / frame_height as f64; // 绑定变量 actual_ratio
        if (actual_ratio - expected_ratio).abs() > 0.02 { // 条件判断
            log::warn!( // 字段/参数 log
                "captured frame {}x{} differs in aspect ratio from monitor {}x{}", // 执行语句
                frame_width, // 传入或列举 frame_width
                frame_height, // 传入或列举 frame_height
                monitor.width, // 执行语句
                monitor.height // 执行语句
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块
    map_to_input_bounds(monitor, x, y, std::env::consts::OS) // 调用 map_to_input_bounds
} // 结束代码块

fn map_to_input_bounds(monitor: &MonitorInfo, x: f64, y: f64, os: &str) -> (i32, i32) { // 定义函数 map_to_input_bounds
    let scale = if monitor.scale_factor.is_finite() && monitor.scale_factor > 0.0 { // 绑定变量 scale
        monitor.scale_factor as f64 // 执行语句
    } else { // 否则分支
        1.0 // 执行语句
    }; // 结束代码块
    let factor = match os { // 绑定变量 factor
        // xcap 返回物理像素边界。被控端在枚举显示器前已启用每显示器 DPI 感知，
        // 因此 SetCursorPos 等 Win32 指针 API 也使用同一套物理像素坐标。
        "windows" => 1.0, // 匹配分支处理
        // xcap 会将 RandR 边界除以 Xft DPI，而 XTest 使用的是 X server 像素坐标。
        "linux" => scale, // 匹配分支处理
        // 在 macOS 上，xcap 与 Quartz 鼠标事件均使用桌面逻辑点。
        _ => 1.0, // 匹配分支处理
    }; // 结束代码块
    let width = (monitor.width as f64 * factor).round().max(1.0) as i32; // 绑定变量 width
    let height = (monitor.height as f64 * factor).round().max(1.0) as i32; // 绑定变量 height
    let origin_x = (monitor.x as f64 * factor).round() as i32; // 绑定变量 origin_x
    let origin_y = (monitor.y as f64 * factor).round() as i32; // 绑定变量 origin_y
    let px = (x.clamp(0.0, 1.0) * (width - 1) as f64).round() as i32; // 绑定变量 px
    let py = (y.clamp(0.0, 1.0) * (height - 1) as f64).round() as i32; // 绑定变量 py
    (origin_x.saturating_add(px), origin_y.saturating_add(py)) // 执行语句
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use aurora_proto::proto::MonitorInfo; // 引入模块 aurora_proto::proto::MonitorInfo
    use image::{Rgba, RgbaImage}; // 引入模块 image::

    #[test] // 单元测试用例标记
    fn coordinate_mapping_accounts_for_monitor_offset() { // 定义函数 coordinate_mapping_accounts_for_monitor_offset
        let monitor = MonitorInfo { // 绑定变量 monitor
            id: 1, // 字段/参数 id
            x: 1920, // 字段/参数 x
            y: 200, // 字段/参数 y
            width: 1920, // 字段/参数 width
            height: 1080, // 字段/参数 height
            scale_factor: 1.0, // 字段/参数 scale_factor
        }; // 结束代码块
        assert_eq!(map_to_screen(&monitor, 1280, 720, 0.0, 0.0), (1920, 200)); // 断言校验结果
        assert_eq!( // 断言校验结果
            map_to_screen(&monitor, 1280, 720, 1.0, 1.0), // 调用 map_to_screen
            (1920 + 1919, 200 + 1079) // 执行语句
        ); // 执行语句
        assert_eq!(map_to_screen(&monitor, 1, 1, -2.0, 4.0), (1920, 200 + 1079)); // 断言校验结果
        let negative = MonitorInfo { y: -200, ..monitor }; // 绑定变量 negative
        assert_eq!(map_to_screen(&negative, 1280, 720, 0.0, 0.0), (1920, -200)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn windows_coordinates_use_physical_pixels() { // 定义函数 windows_coordinates_use_physical_pixels
        let monitor = MonitorInfo { // 绑定变量 monitor
            id: 2, // 字段/参数 id
            x: 0, // 字段/参数 x
            y: 0, // 字段/参数 y
            width: 3840, // 字段/参数 width
            height: 2160, // 字段/参数 height
            scale_factor: 1.5, // 字段/参数 scale_factor
        }; // 结束代码块
        assert_eq!( // 断言校验结果
            map_to_input_bounds(&monitor, 0.96, 0.93, "windows"), // 调用 map_to_input_bounds
            (3685, 2008) // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            map_to_input_bounds(&monitor, 1.0, 1.0, "windows"), // 调用 map_to_input_bounds
            (3839, 2159) // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn windows_secondary_monitor_keeps_its_physical_offset() { // 定义函数 windows_secondary_monitor_keeps_its_physical_offset
        let monitor = MonitorInfo { // 绑定变量 monitor
            id: 3, // 字段/参数 id
            x: 3840, // 字段/参数 x
            y: -200, // 字段/参数 y
            width: 1920, // 字段/参数 width
            height: 1080, // 字段/参数 height
            scale_factor: 1.25, // 字段/参数 scale_factor
        }; // 结束代码块
        assert_eq!( // 断言校验结果
            map_to_input_bounds(&monitor, 0.5, 0.5, "windows"), // 调用 map_to_input_bounds
            (3840 + 960, -200 + 540) // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn macos_and_x11_use_the_desktop_bounds_expected_by_their_input_backend() { // 定义函数 macos_and_x11_use_the_desktop_bounds_expected_by_their_input_backend
        let monitor = MonitorInfo { // 绑定变量 monitor
            id: 2, // 字段/参数 id
            x: -1280, // 字段/参数 x
            y: 80, // 字段/参数 y
            width: 1280, // 字段/参数 width
            height: 720, // 字段/参数 height
            scale_factor: 1.5, // 字段/参数 scale_factor
        }; // 结束代码块
        assert_eq!( // 断言校验结果
            map_to_input_bounds(&monitor, 0.0, 0.0, "macos"), // 调用 map_to_input_bounds
            (-1280, 80) // 执行语句
        ); // 执行语句
        assert_eq!(map_to_input_bounds(&monitor, 1.0, 1.0, "macos"), (-1, 799)); // 断言校验结果
        assert_eq!( // 断言校验结果
            map_to_input_bounds(&monitor, 0.0, 0.0, "linux"), // 调用 map_to_input_bounds
            (-1920, 120) // 执行语句
        ); // 执行语句
        assert_eq!(map_to_input_bounds(&monitor, 1.0, 1.0, "linux"), (-1, 1199)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn jpeg_is_downscaled_and_nonempty() { // 定义函数 jpeg_is_downscaled_and_nonempty
        let image = RgbaImage::from_pixel(1920, 1080, Rgba([20, 80, 160, 255])); // 绑定变量 image
        let (data, width, height) = encode_jpeg(&image, 1920, 1080, 960, 70).unwrap(); // 解构绑定变量
        assert_eq!(width, 960); // 断言校验结果
        assert_eq!(height, 540); // 断言校验结果
        assert!(data.starts_with(&[0xFF, 0xD8])); // 断言校验结果
        assert!(data.len() > 100); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn delivery_size_matches_the_legacy_scaling_math() { // 定义函数 delivery_size_matches_the_legacy_scaling_math
        assert_eq!(delivery_size(1920, 1080, 960), (960, 540)); // 断言校验结果
        assert_eq!(delivery_size(1920, 1080, 1920), (1920, 1080)); // 断言校验结果
        assert_eq!(delivery_size(3840, 2160, 1280), (1280, 720)); // 断言校验结果
        assert_eq!(delivery_size(800, 600, 1600), (800, 600)); // 断言校验结果
        assert_eq!(delivery_size(3840, 2160, 0), (320, 180)); // 断言校验结果
        assert_eq!(delivery_size(200, 100, 999), (200, 100)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn downscale_resizes_and_passes_through_small_frames() { // 定义函数 downscale_resizes_and_passes_through_small_frames
        let image = RgbaImage::from_pixel(1920, 1080, Rgba([20, 80, 160, 255])); // 绑定变量 image
        let (scaled, width, height) = downscale(&image, 960); // 解构绑定变量
        assert_eq!((width, height), (960, 540)); // 断言校验结果
        assert_eq!(scaled.dimensions(), (960, 540)); // 断言校验结果
        let (same, width, height) = downscale(&scaled, 1600); // 解构绑定变量
        assert_eq!((width, height), (960, 540)); // 断言校验结果
        assert_eq!(same.dimensions(), (960, 540)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn raw_jpeg_encoding_never_resizes() { // 定义函数 raw_jpeg_encoding_never_resizes
        let image = RgbaImage::from_pixel(960, 540, Rgba([20, 80, 160, 255])); // 绑定变量 image
        let data = encode_raw_jpeg(&image, 70).unwrap(); // 绑定变量 data
        assert!(data.starts_with(&[0xFF, 0xD8])); // 断言校验结果
        let decoded = image::load_from_memory_with_format(&data, image::ImageFormat::Jpeg).unwrap(); // 绑定变量 decoded
        assert_eq!(decoded.width(), 960); // 断言校验结果
        assert_eq!(decoded.height(), 540); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn resize_rgba_preserves_constant_colors_and_hits_the_target_size() { // 定义函数 resize_rgba_preserves_constant_colors_and_hits_the_target_size
        let image = RgbaImage::from_pixel(3840, 2160, Rgba([40, 120, 200, 255])); // 绑定变量 image
        let scaled = resize_rgba(&image, 1280, 720).unwrap(); // 绑定变量 scaled
        assert_eq!(scaled.dimensions(), (1280, 720)); // 断言校验结果
        assert!(scaled // 断言校验结果
            .pixels() // 调用方法 pixels
            .all(|pixel| *pixel == Rgba([40, 120, 200, 255]))); // 调用方法 all
        let same = resize_rgba(&image, 3840, 2160).unwrap(); // 绑定变量 same
        assert_eq!(same.dimensions(), (3840, 2160)); // 断言校验结果
        assert!(same // 断言校验结果
            .pixels() // 调用方法 pixels
            .all(|pixel| *pixel == Rgba([40, 120, 200, 255]))); // 调用方法 all
    } // 结束代码块

    #[test] // 单元测试用例标记
    #[ignore = "manual micro-benchmark for the capture hot path"] // 默认忽略此测试
    fn benchmark_hot_path() { // 定义函数 benchmark_hot_path
        use std::time::Instant; // 引入模块 std::time::Instant
        // 模拟将 4K 采集画面缩放到 1600x900 后再进行 JPEG 编码。
        let full = RgbaImage::from_pixel(3840, 2160, Rgba([120, 80, 40, 255])); // 绑定变量 full
        let mut noisy = full.clone(); // 声明可变变量 noisy
        for y in (0..2160).step_by(7) { // 遍历循环
            for x in (0..3840).step_by(7) { // 遍历循环
                noisy.put_pixel(x, y, Rgba([(x % 256) as u8, (y % 256) as u8, 200, 255])); // 执行语句
            } // 结束代码块
        } // 结束代码块
        let rounds = 10; // 绑定变量 rounds
        let mut downscale_ms = 0_u128; // 声明可变变量 downscale_ms
        let mut region_ms = 0_u128; // 声明可变变量 region_ms
        let mut encode_ms = 0_u128; // 声明可变变量 encode_ms
        let mut dirty_ms = 0_u128; // 声明可变变量 dirty_ms
        let mut delivery = None; // 声明可变变量 delivery
        for _ in 0..rounds { // 遍历循环
            let t = Instant::now(); // 绑定变量 t
            let d = downscale(&noisy, 1600).0; // 绑定变量 d
            downscale_ms += t.elapsed().as_millis(); // 执行语句
            delivery = Some(d); // 赋值 delivery
        } // 结束代码块
        let delivery = delivery.unwrap(); // 绑定变量 delivery
        let cursor_rect = FrameRectInfo { // 绑定变量 cursor_rect
            frame_width: 3840, // 字段/参数 frame_width
            frame_height: 2160, // 字段/参数 frame_height
            x: 1600, // 字段/参数 x
            y: 900, // 字段/参数 y
            width: 128, // 字段/参数 width
            height: 128, // 字段/参数 height
        }; // 结束代码块
        for _ in 0..rounds { // 遍历循环
            let t = Instant::now(); // 绑定变量 t
            let _ = downscale_region(&noisy, cursor_rect, 1600, 900); // 绑定变量 _
            region_ms += t.elapsed().as_millis(); // 执行语句
        } // 结束代码块
        for _ in 0..rounds { // 遍历循环
            let t = Instant::now(); // 绑定变量 t
            let _ = encode_raw_jpeg(&delivery, 72).unwrap(); // 绑定变量 _
            encode_ms += t.elapsed().as_millis(); // 执行语句
        } // 结束代码块
        let mut prev = delivery.clone(); // 声明可变变量 prev
        for y in (0..900).step_by(3) { // 遍历循环
            for x in (0..1600).step_by(3) { // 遍历循环
                prev.put_pixel(x, y, Rgba([0, 0, 0, 255])); // 执行语句
            } // 结束代码块
        } // 结束代码块
        for _ in 0..rounds { // 遍历循环
            let t = Instant::now(); // 绑定变量 t
            let _ = crate::system::dirty_rect::changed_region(Some(&prev), &delivery); // 绑定变量 _
            dirty_ms += t.elapsed().as_millis(); // 执行语句
        } // 结束代码块
        println!( // 输出控制台信息
            "downscale 3840x2160->1600x900: {} ms/iter; region downscale (128x128): {} ms/iter; jpeg encode 1600x900 q72: {} ms/iter; dirty detect: {} ms/iter", // 执行语句
            downscale_ms / rounds, // 执行语句
            region_ms / rounds, // 执行语句
            encode_ms / rounds, // 执行语句
            dirty_ms / rounds // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    #[ignore = "manual micro-benchmark for JPEG encoder choices"] // 默认忽略此测试
    fn benchmark_jpeg_encoders() { // 定义函数 benchmark_jpeg_encoders
        use std::time::Instant; // 引入模块 std::time::Instant
        fn mozjpeg_fast(pixels: &RgbaImage, quality: u8) -> Vec<u8> { // 定义函数 mozjpeg_fast
            let mut data = Vec::new(); // 声明可变变量 data
            let mut encoder = Compress::new(ColorSpace::JCS_EXT_RGBA); // 声明可变变量 encoder
            encoder.set_fastest_defaults(); // 执行语句
            encoder.set_optimize_coding(false); // 执行语句
            encoder.set_optimize_scans(false); // 执行语句
            encoder.set_size(pixels.width() as usize, pixels.height() as usize); // 执行语句
            encoder.set_quality(f32::from(quality.clamp(1, 95))); // 执行语句
            let mut started = encoder.start_compress(&mut data).unwrap(); // 声明可变变量 started
            started.write_scanlines(pixels.as_raw()).unwrap(); // 执行语句
            started.finish().unwrap(); // 执行语句
            data // 执行语句
        } // 结束代码块
        let mut image = RgbaImage::from_pixel(1920, 1080, Rgba([120, 80, 40, 255])); // 声明可变变量 image
        for y in (0..1080).step_by(5) { // 遍历循环
            for x in (0..1920).step_by(5) { // 遍历循环
                image.put_pixel(x, y, Rgba([(x % 256) as u8, (y % 256) as u8, 200, 255])); // 执行语句
            } // 结束代码块
        } // 结束代码块
        for quality in [72, 82, 92] { // 遍历循环
            let rounds = 5; // 绑定变量 rounds
            let mut mozjpeg_ms = 0_u128; // 声明可变变量 mozjpeg_ms
            let mut mozjpeg_fast_ms = 0_u128; // 声明可变变量 mozjpeg_fast_ms
            let mut image_ms = 0_u128; // 声明可变变量 image_ms
            for _ in 0..rounds { // 遍历循环
                let started = Instant::now(); // 绑定变量 started
                let _ = encode_raw_jpeg(&image, quality).unwrap(); // 绑定变量 _
                mozjpeg_ms += started.elapsed().as_millis(); // 执行语句

                let started = Instant::now(); // 绑定变量 started
                let _ = mozjpeg_fast(&image, quality); // 绑定变量 _
                mozjpeg_fast_ms += started.elapsed().as_millis(); // 执行语句

                let started = Instant::now(); // 绑定变量 started
                let rgb = image::RgbImage::from_fn(image.width(), image.height(), |x, y| { // 绑定变量 rgb
                    let pixel = image.get_pixel(x, y); // 绑定变量 pixel
                    image::Rgb([pixel[0], pixel[1], pixel[2]]) // 字段/参数 image
                }); // 结束代码块
                let mut jpeg = Vec::new(); // 声明可变变量 jpeg
                let mut encoder = // 声明可变变量 encoder
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality); // 字段/参数 image
                encoder // 执行语句
                    .encode( // 调用方法 encode
                        rgb.as_raw(), // 执行语句
                        rgb.width(), // 执行语句
                        rgb.height(), // 执行语句
                        image::ExtendedColorType::Rgb8, // 字段/参数 image
                    ) // 结束代码块
                    .unwrap(); // 提取结果值
                image_ms += started.elapsed().as_millis(); // 执行语句
            } // 结束代码块
            println!( // 输出控制台信息
                "1920x1080 q{quality}: mozjpeg {} ms/iter; mozjpeg-fast {} ms/iter; image/zune {} ms/iter", // 执行语句
                mozjpeg_ms / rounds, // 执行语句
                mozjpeg_fast_ms / rounds, // 执行语句
                image_ms / rounds // 执行语句
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    #[ignore = "manual benchmark; captures the real desktop"] // 默认忽略此测试
    fn benchmark_persistent_capture() { // 定义函数 benchmark_persistent_capture
        use std::time::Instant; // 引入模块 std::time::Instant

        let mut cache = CaptureCache::new().unwrap(); // 声明可变变量 cache
        let monitor_id = cache.monitors.first().expect("monitor").id; // 绑定变量 monitor_id
        let mut samples = Vec::new(); // 声明可变变量 samples
        for _ in 0..30 { // 遍历循环
            let started = Instant::now(); // 绑定变量 started
            let image = cache.capture_rgba_with_cursor(monitor_id, false).unwrap(); // 绑定变量 image
            assert!(!image.is_empty()); // 断言校验结果
            samples.push(started.elapsed().as_millis()); // 执行语句
        } // 结束代码块
        samples.sort_unstable(); // 执行语句
        println!( // 输出控制台信息
            "persistent_capture p50_ms={} p90_ms={} max_ms={}", // 执行语句
            samples[samples.len() / 2], // 执行语句
            samples[samples.len() * 9 / 10], // 执行语句
            samples.last().unwrap() // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn map_rect_to_delivery_scales_each_axis() { // 定义函数 map_rect_to_delivery_scales_each_axis
        let rect = FrameRectInfo { // 绑定变量 rect
            frame_width: 1280, // 字段/参数 frame_width
            frame_height: 720, // 字段/参数 frame_height
            x: 128, // 字段/参数 x
            y: 64, // 字段/参数 y
            width: 256, // 字段/参数 width
            height: 128, // 字段/参数 height
        }; // 结束代码块
        let mapped = map_rect_to_delivery(rect, 1280, 720, 640, 360); // 绑定变量 mapped
        assert_eq!( // 断言校验结果
            ( // 开始代码块
                mapped.frame_width, // 执行语句
                mapped.frame_height, // 执行语句
                mapped.x, // 执行语句
                mapped.y, // 执行语句
                mapped.width, // 执行语句
                mapped.height // 执行语句
            ), // 结束代码块
            (640, 360, 64, 32, 128, 64) // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn downscale_region_crops_with_margin_and_preserves_content() { // 定义函数 downscale_region_crops_with_margin_and_preserves_content
        let full = RgbaImage::from_pixel(1280, 720, Rgba([10, 20, 30, 255])); // 绑定变量 full
        let rect = FrameRectInfo { // 绑定变量 rect
            frame_width: 1280, // 字段/参数 frame_width
            frame_height: 720, // 字段/参数 frame_height
            x: 128, // 字段/参数 x
            y: 64, // 字段/参数 y
            width: 256, // 字段/参数 width
            height: 128, // 字段/参数 height
        }; // 结束代码块
        let (patch, patch_rect) = downscale_region(&full, rect, 640, 360); // 解构绑定变量
        assert_eq!(patch_rect.frame_width, 640); // 断言校验结果
        assert_eq!(patch_rect.frame_height, 360); // 断言校验结果
        assert_eq!(patch.dimensions(), (patch_rect.width, patch_rect.height)); // 断言校验结果
        assert!(patch_rect.width > 0 && patch_rect.height > 0); // 断言校验结果
        // 纯色源图像在缩放后应保持纯色。
        assert!(patch // 断言校验结果
            .pixels() // 调用方法 pixels
            .all(|pixel| *pixel == Rgba([10, 20, 30, 255]))); // 调用方法 all
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn recorder_backoff_scales_and_caps() { // 定义函数 recorder_backoff_scales_and_caps
        assert_eq!(recorder_backoff_duration(0), Duration::from_secs(15)); // 断言校验结果
        assert_eq!(recorder_backoff_duration(1), Duration::from_secs(15)); // 断言校验结果
        assert_eq!(recorder_backoff_duration(2), Duration::from_secs(60)); // 断言校验结果
        assert_eq!(recorder_backoff_duration(3), Duration::from_secs(300)); // 断言校验结果
        assert_eq!(recorder_backoff_duration(10), Duration::from_secs(300)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn desktop_transition_grace_window_expires_cleanly() { // 定义函数 desktop_transition_grace_window_expires_cleanly
        let now = Instant::now(); // 绑定变量 now
        assert!(!in_desktop_transition(None, now)); // 断言校验结果
        assert!(in_desktop_transition( // 断言校验结果
            Some(now + DESKTOP_TRANSITION_GRACE), // 构造有值选项
            now // 执行语句
        )); // 执行语句
        assert!(!in_desktop_transition( // 断言校验结果
            Some(now + Duration::from_millis(10)), // 构造有值选项
            now + Duration::from_millis(10) // 执行语句
        )); // 执行语句
        assert!(!in_desktop_transition( // 断言校验结果
            Some(now - Duration::from_millis(1)), // 构造有值选项
            now // 执行语句
        )); // 执行语句
    } // 结束代码块
} // 结束代码块
