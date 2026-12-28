//! Windows DXGI Desktop Duplication 持续采集后端（对应 Java 工程中的 `infrastructure.system` 层）。
//!
//! - 替代 Windows Graphics Capture (WGC)，彻底避免 Windows 10/11（含管理员提权运行）
//!   下被控端屏幕外圈出现黄色采集边框；
//! - 所有 COM / D3D11 / DXGI 对象严格归属于单个后台采集线程 `aurora-dxgi-capture`，
//!   杜绝跨线程并发调用 `ID3D11DeviceContext` 与 `IDXGIOutputDuplication`；
//! - 消费者与后台线程仅通过纯 CPU 帧槽位、原子标志与背压条件变量通信；
//! - 在 `ReleaseFrame()` 归还桌面共享表面之前强制 `context.Flush()` 并释放源纹理，
//!   防止在旧版集显驱动上出现 `Map` 失败、显存耗尽或 TDR 设备移除。

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::{anyhow, Context, Result};
use image::RgbaImage;
use parking_lot::{Condvar, Mutex};
use windows::{
    core::{BOOL, Interface},
    Win32::{
        Foundation::{HMODULE, LPARAM, RECT, TRUE},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource,
                ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor,
                ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
                ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET,
                D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
                D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
                D3D11_USAGE_STAGING, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                D3D11_VIDEO_PROCESSOR_COLOR_SPACE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
                D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
                D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
                D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D,
            },
            Dxgi::{
                Common::{
                    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12,
                    DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_IDENTITY,
                    DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270,
                    DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_RATIONAL,
                    DXGI_SAMPLE_DESC,
                },
                CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1,
                IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST,
                DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
            },
            Gdi::{EnumDisplayMonitors, HDC, HMONITOR},
        },
    },
};

const ACQUIRE_TIMEOUT_MS: u32 = 50;
const BACKPRESSURE_WAIT: Duration = Duration::from_millis(20);
const DEFAULT_MIN_INTERVAL_US: u64 = 16_666;
const MIN_INTERVAL_FLOOR_US: u64 = 8_000;
const MIN_INTERVAL_CEIL_US: u64 = 100_000;
const MAX_UNREAD_OVERWRITES: u32 = 2;
const DUPLICATE_OUTPUT_RETRY_LIMIT: u32 = 3;
const DUPLICATE_OUTPUT_RETRY_DELAY: Duration = Duration::from_millis(100);
const HRESULT_E_ACCESSDENIED: u32 = 0x8007_0005;
const HRESULT_DXGI_ERROR_NOT_CURRENTLY_AVAILABLE: u32 = 0x887A_0022;
const HRESULT_DXGI_ERROR_ACCESS_LOST: u32 = 0x887A_0026;

fn clamp_min_interval_us(interval: Duration) -> u64 {
    (interval.as_micros().min(u128::from(u64::MAX)) as u64)
        .clamp(MIN_INTERVAL_FLOOR_US, MIN_INTERVAL_CEIL_US)
}

fn is_transient_duplicate_output_error(hresult: u32) -> bool {
    matches!(
        hresult,
        HRESULT_E_ACCESSDENIED
            | HRESULT_DXGI_ERROR_NOT_CURRENTLY_AVAILABLE
            | HRESULT_DXGI_ERROR_ACCESS_LOST
    )
}

pub(crate) enum DxgiFrame {
    Rgba(Arc<RgbaImage>),
    Nv12 {
        width: u32,
        height: u32,
        data: Arc<Vec<u8>>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct DxgiFailure {
    pub(crate) recoverable: bool,
    pub(crate) message: String,
}

struct SharedSlot {
    frame: Mutex<Option<DxgiFrame>>,
    consumed: Condvar,
    prefer_nv12: AtomicBool,
    has_pending: AtomicBool,
    closed: AtomicBool,
    failure: Mutex<Option<DxgiFailure>>,
    stop: AtomicBool,
    min_interval_us: AtomicU64,
    unread_overwrites: AtomicU32,
}

impl SharedSlot {
    fn new(initial_prefer_nv12: bool) -> Self {
        Self {
            frame: Mutex::new(None),
            consumed: Condvar::new(),
            prefer_nv12: AtomicBool::new(initial_prefer_nv12),
            has_pending: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            failure: Mutex::new(None),
            stop: AtomicBool::new(false),
            min_interval_us: AtomicU64::new(DEFAULT_MIN_INTERVAL_US),
            unread_overwrites: AtomicU32::new(0),
        }
    }

    fn set_min_interval(&self, interval: Duration) {
        self.min_interval_us
            .store(clamp_min_interval_us(interval), Ordering::Release);
    }

    fn min_interval(&self) -> Duration {
        Duration::from_micros(
            self.min_interval_us
                .load(Ordering::Acquire)
                .clamp(MIN_INTERVAL_FLOOR_US, MIN_INTERVAL_CEIL_US),
        )
    }

    fn record_failure(&self, failure: DxgiFailure, notify: Option<&Arc<tokio::sync::Notify>>) {
        *self.failure.lock() = Some(failure);
        self.closed.store(true, Ordering::Release);
        self.consumed.notify_all();
        if let Some(notify) = notify {
            notify.notify_one();
        }
    }

    fn publish_frame(&self, frame: DxgiFrame, notify: Option<&Arc<tokio::sync::Notify>>) {
        let replaced = {
            let mut guard = self.frame.lock();
            guard.replace(frame).is_some()
        };
        if replaced {
            self.unread_overwrites.fetch_add(1, Ordering::AcqRel);
        }
        self.has_pending.store(true, Ordering::Release);
        if let Some(notify) = notify {
            notify.notify_one();
        }
    }

    fn take_latest(&self) -> Option<DxgiFrame> {
        let frame = self.frame.lock().take();
        if frame.is_some() {
            self.unread_overwrites.store(0, Ordering::Release);
            self.has_pending.store(false, Ordering::Release);
            self.consumed.notify_one();
        }
        frame
    }

    #[cfg(test)]
    fn needs_backpressure(&self) -> bool {
        self.has_pending.load(Ordering::Acquire)
            && self.unread_overwrites.load(Ordering::Acquire) >= MAX_UNREAD_OVERWRITES
    }
}

struct RgbaStaging {
    texture: ID3D11Texture2D,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
}

struct Nv12GpuConverter {
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    _enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    bgra_in: ID3D11Texture2D,
    input_view: ID3D11VideoProcessorInputView,
    nv12_rt: ID3D11Texture2D,
    nv12_staging: ID3D11Texture2D,
    output_view: ID3D11VideoProcessorOutputView,
    src_width: u32,
    src_height: u32,
    nv12_width: u32,
    nv12_height: u32,
}

impl Nv12GpuConverter {
    fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src_width: u32,
        src_height: u32,
    ) -> Result<Self> {
        let even_w = src_width & !1;
        let even_h = src_height & !1;
        if even_w < 2 || even_h < 2 {
            return Err(anyhow!("NV12 尺寸过小: {src_width}x{src_height}"));
        }
        unsafe {
            let video_device: ID3D11VideoDevice =
                device.cast().context("设备不支持 ID3D11VideoDevice")?;
            let video_context: ID3D11VideoContext =
                context.cast().context("上下文不支持 ID3D11VideoContext")?;

            let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL {
                    Numerator: 60,
                    Denominator: 1,
                },
                InputWidth: even_w,
                InputHeight: even_h,
                OutputFrameRate: DXGI_RATIONAL {
                    Numerator: 60,
                    Denominator: 1,
                },
                OutputWidth: even_w,
                OutputHeight: even_h,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            };
            let enumerator = video_device
                .CreateVideoProcessorEnumerator(&content_desc)
                .context("创建 VideoProcessorEnumerator 失败")?;
            let processor = video_device
                .CreateVideoProcessor(&enumerator, 0)
                .context("创建 VideoProcessor 失败")?;

            // 输入为 full-range RGB (Nominal_Range=2)；输出为 BT.709 limited-range YCbCr (YCbCr_Matrix=1, Nominal_Range=1)。
            let input_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 2 << 4 };
            let output_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (1 << 4),
            };
            video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &input_cs);
            video_context.VideoProcessorSetOutputColorSpace(&processor, &output_cs);

            let rect = RECT {
                left: 0,
                top: 0,
                right: even_w as i32,
                bottom: even_h as i32,
            };
            video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&rect));
            video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&rect));
            video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&rect));

            let bgra_desc = D3D11_TEXTURE2D_DESC {
                Width: src_width,
                Height: src_height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut bgra_in = None;
            device
                .CreateTexture2D(&bgra_desc, None, Some(&mut bgra_in))
                .context("创建 NV12 BGRA 输入纹理失败")?;
            let bgra_in = bgra_in.ok_or_else(|| anyhow!("NV12 BGRA 输入纹理为空"))?;

            let in_view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous:
                    windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV {
                            MipSlice: 0,
                            ArraySlice: 0,
                        },
                    },
            };
            let bgra_res: ID3D11Resource = bgra_in.cast().context("转换 BGRA 输入资源失败")?;
            let mut input_view: Option<ID3D11VideoProcessorInputView> = None;
            video_device
                .CreateVideoProcessorInputView(
                    &bgra_res,
                    &enumerator,
                    &in_view_desc,
                    Some(&mut input_view),
                )
                .context("创建 VideoProcessor 输入视图失败")?;
            let input_view = input_view.ok_or_else(|| anyhow!("VideoProcessor 输入视图为空"))?;

            let rt_desc = D3D11_TEXTURE2D_DESC {
                Width: even_w,
                Height: even_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut nv12_rt = None;
            device
                .CreateTexture2D(&rt_desc, None, Some(&mut nv12_rt))
                .context("创建 NV12 RT 纹理失败")?;
            let nv12_rt = nv12_rt.ok_or_else(|| anyhow!("NV12 RT 纹理为空"))?;

            let mut staging_desc = rt_desc;
            staging_desc.Usage = D3D11_USAGE_STAGING;
            staging_desc.BindFlags = 0;
            staging_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut nv12_staging = None;
            device
                .CreateTexture2D(&staging_desc, None, Some(&mut nv12_staging))
                .context("创建 NV12 staging 纹理失败")?;
            let nv12_staging = nv12_staging.ok_or_else(|| anyhow!("NV12 staging 纹理为空"))?;

            let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous:
                    windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                    },
            };
            let rt_res: ID3D11Resource = nv12_rt.cast().context("转换 NV12 RT 资源失败")?;
            let mut output_view: Option<ID3D11VideoProcessorOutputView> = None;
            video_device
                .CreateVideoProcessorOutputView(
                    &rt_res,
                    &enumerator,
                    &out_view_desc,
                    Some(&mut output_view),
                )
                .context("创建 NV12 输出视图失败")?;
            let output_view = output_view.ok_or_else(|| anyhow!("NV12 输出视图为空"))?;

            Ok(Self {
                video_device,
                video_context,
                _enumerator: enumerator,
                processor,
                bgra_in,
                input_view,
                nv12_rt,
                nv12_staging,
                output_view,
                src_width,
                src_height,
                nv12_width: even_w,
                nv12_height: even_h,
            })
        }
    }

    fn convert_and_readback(&self, context: &ID3D11DeviceContext) -> Result<Vec<u8>> {
        let _ = &self.video_device;
        unsafe {
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: TRUE,
                OutputIndex: 0,
                InputFrameOrField: 0,
                PastFrames: 0,
                FutureFrames: 0,
                ppPastSurfaces: std::ptr::null_mut(),
                pInputSurface: core::mem::ManuallyDrop::new(Some(self.input_view.clone())),
                ppFutureSurfaces: std::ptr::null_mut(),
                ppPastSurfacesRight: std::ptr::null_mut(),
                pInputSurfaceRight: core::mem::ManuallyDrop::new(None),
                ppFutureSurfacesRight: std::ptr::null_mut(),
            };
            let blt_res = self.video_context.VideoProcessorBlt(
                &self.processor,
                &self.output_view,
                0,
                std::slice::from_ref(&stream),
            );
            // 无论 Blt 成功或失败都立即释放临时 COM 引用，防止泄漏。
            let _ = core::mem::ManuallyDrop::take(&mut stream.pInputSurface);
            blt_res.context("D3D11 VideoProcessorBlt BGRA->NV12 失败")?;

            let staging_res: ID3D11Resource =
                self.nv12_staging.cast().context("转换 NV12 staging 失败")?;
            let rt_res: ID3D11Resource = self.nv12_rt.cast().context("转换 NV12 RT 失败")?;
            context.CopyResource(Some(&staging_res), Some(&rt_res));

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(Some(&staging_res), 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .context("映射 NV12 staging 纹理失败")?;

            let w = self.nv12_width as usize;
            let h = self.nv12_height as usize;
            let pitch = mapped.RowPitch as usize;
            let src_ptr = mapped.pData as *const u8;
            if src_ptr.is_null() || pitch < w {
                context.Unmap(Some(&staging_res), 0);
                return Err(anyhow!("NV12 映射内存无效"));
            }

            let y_bytes = w * h;
            let uv_bytes = y_bytes / 2;
            let mut out = vec![0u8; y_bytes + uv_bytes];
            for row in 0..h {
                let src = std::slice::from_raw_parts(src_ptr.add(row * pitch), w);
                out[row * w..(row + 1) * w].copy_from_slice(src);
            }
            let uv_src_base = src_ptr.add(h * pitch);
            for row in 0..(h / 2) {
                let src = std::slice::from_raw_parts(uv_src_base.add(row * pitch), w);
                out[y_bytes + row * w..y_bytes + (row + 1) * w].copy_from_slice(src);
            }
            context.Unmap(Some(&staging_res), 0);
            Ok(out)
        }
    }
}

struct ReleaseFrameGuard<'a>(Option<&'a IDXGIOutputDuplication>);

impl<'a> ReleaseFrameGuard<'a> {
    fn new(duplication: &'a IDXGIOutputDuplication) -> Self {
        Self(Some(duplication))
    }

    fn release(mut self) {
        if let Some(duplication) = self.0.take() {
            let _ = unsafe { duplication.ReleaseFrame() };
        }
    }
}

impl Drop for ReleaseFrameGuard<'_> {
    fn drop(&mut self) {
        if let Some(duplication) = self.0.take() {
            let _ = unsafe { duplication.ReleaseFrame() };
        }
    }
}

pub(crate) struct DxgiMonitorRecorder {
    shared: Arc<SharedSlot>,
    worker: Option<JoinHandle<()>>,
    _frame_notify: Option<Arc<tokio::sync::Notify>>,
}

impl DxgiMonitorRecorder {
    pub(crate) fn start(
        monitor_id: u32,
        frame_notify: Option<Arc<tokio::sync::Notify>>,
        initial_prefer_nv12: bool,
    ) -> Result<Self> {
        let shared = Arc::new(SharedSlot::new(initial_prefer_nv12));
        let worker_shared = shared.clone();
        let worker_notify = frame_notify.clone();
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<()>>(1);

        let worker = thread::Builder::new()
            .name("aurora-dxgi-capture".into())
            .spawn(move || {
                capture_thread(monitor_id, worker_shared, worker_notify, init_tx);
            })
            .context("创建 DXGI 采集线程失败")?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                shared,
                worker: Some(worker),
                _frame_notify: frame_notify,
            }),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(_) => {
                let _ = worker.join();
                Err(anyhow!("DXGI 采集线程初始化时意外退出"))
            }
        }
    }

    pub(crate) fn has_pending_frame(&self) -> bool {
        self.shared.has_pending.load(Ordering::Acquire)
    }

    pub(crate) fn set_min_interval(&self, interval: Duration) {
        self.shared.set_min_interval(interval);
    }

    pub(crate) fn try_take_latest(
        &mut self,
        prefer_nv12: bool,
    ) -> std::result::Result<Option<DxgiFrame>, DxgiFailure> {
        self.shared.prefer_nv12.store(prefer_nv12, Ordering::Release);

        if let Some(frame) = self.shared.take_latest() {
            return Ok(Some(frame));
        }

        if self.shared.closed.load(Ordering::Acquire) {
            let failure = self.shared.failure.lock().clone().unwrap_or_else(|| DxgiFailure {
                recoverable: false,
                message: "DXGI 桌面复制会话已中断".into(),
            });
            return Err(failure);
        }

        Ok(None)
    }
}

impl Drop for DxgiMonitorRecorder {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.consumed.notify_all();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn capture_thread(
    monitor_id: u32,
    shared: Arc<SharedSlot>,
    frame_notify: Option<Arc<tokio::sync::Notify>>,
    init_tx: mpsc::SyncSender<Result<()>>,
) {
    // 严格按依赖顺序声明所有 COM 对象，确保线程退出时按逆序释放：
    // nv12_converter / rgba_staging -> duplication -> context -> device。
    let (device, context, duplication, rotation) = match init_dxgi_on_thread(monitor_id) {
        Ok(tuple) => tuple,
        Err(err) => {
            let _ = init_tx.send(Err(err));
            return;
        }
    };
    let _ = init_tx.send(Ok(()));

    let mut rgba_staging: Option<RgbaStaging> = None;
    let mut nv12_converter: Option<Nv12GpuConverter> = None;
    let mut nv12_supported = is_identity_rotation(rotation);
    let mut last_publish_at: Option<Instant> = None;

    while !shared.stop.load(Ordering::Acquire) {
        // 先按最小帧间隔等待，再调用 AcquireNextFrame，让 DWM 自动合并高频中间帧；
        // 桌面静止超过间隔后有动作时 remaining 为 0，立即抓帧。
        if let Some(last) = last_publish_at {
            let remaining = shared.min_interval().saturating_sub(last.elapsed());
            if !remaining.is_zero() {
                let mut guard = shared.frame.lock();
                shared.consumed.wait_for(&mut guard, remaining);
            }
        }
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
        // 允许覆写陈旧未读帧，仅在连续覆写达到上限时背压等待消费者，
        // 既确保慢消费端拿到最新画面，又防止彻底卡死时无限提交 GPU 拷贝。
        {
            let mut guard = shared.frame.lock();
            while guard.is_some()
                && shared.unread_overwrites.load(Ordering::Acquire) >= MAX_UNREAD_OVERWRITES
                && !shared.stop.load(Ordering::Acquire)
            {
                shared.consumed.wait_for(&mut guard, BACKPRESSURE_WAIT);
            }
        }
        if shared.stop.load(Ordering::Acquire) {
            break;
        }

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let acquire_res = unsafe {
            duplication.AcquireNextFrame(ACQUIRE_TIMEOUT_MS, &mut frame_info, &mut resource)
        };
        if let Err(err) = acquire_res {
            if err.code() == DXGI_ERROR_WAIT_TIMEOUT {
                continue;
            }
            if err.code() == DXGI_ERROR_ACCESS_LOST {
                let message = "DXGI 桌面复制会话失效 (DXGI_ERROR_ACCESS_LOST)".to_string();
                tracing::warn!("{message}");
                shared.record_failure(
                    DxgiFailure {
                        recoverable: true,
                        message,
                    },
                    frame_notify.as_ref(),
                );
                break;
            }
            let message = format_device_error(&device, "DXGI AcquireNextFrame 失败", &err);
            tracing::warn!("{message}");
            shared.record_failure(
                DxgiFailure {
                    recoverable: false,
                    message,
                },
                frame_notify.as_ref(),
            );
            break;
        }
        let guard = ReleaseFrameGuard::new(&duplication);

        let has_image_update = frame_info.LastPresentTime != 0 || frame_info.AccumulatedFrames > 0;
        if !has_image_update {
            continue;
        }
        let Some(resource) = resource else {
            continue;
        };
        let Ok(source_texture) = resource.cast::<ID3D11Texture2D>() else {
            continue;
        };

        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            source_texture.GetDesc(&mut src_desc);
        }
        if src_desc.Width == 0 || src_desc.Height == 0 {
            continue;
        }
        if src_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            let message = format!(
                "DXGI 桌面纹理格式不受支持 (format={}), 回退 GDI 采集",
                src_desc.Format.0
            );
            tracing::warn!("{message}");
            shared.record_failure(
                DxgiFailure {
                    recoverable: false,
                    message,
                },
                frame_notify.as_ref(),
            );
            break;
        }

        let want_nv12 = shared.prefer_nv12.load(Ordering::Acquire)
            && nv12_supported
            && is_identity_rotation(rotation);

        if want_nv12 {
            // 切到 NV12 路径时释放 RGBA staging 以节约集显共享内存。
            rgba_staging = None;
            let needs_new = !matches!(
                &nv12_converter,
                Some(conv) if conv.src_width == src_desc.Width && conv.src_height == src_desc.Height
            );
            if needs_new {
                nv12_converter = None;
                match Nv12GpuConverter::new(&device, &context, src_desc.Width, src_desc.Height) {
                    Ok(conv) => nv12_converter = Some(conv),
                    Err(error) => {
                        tracing::warn!(error = %format!("{error:#}"), "GPU BGRA->NV12 转换不可用，回退 RGBA 回读");
                        nv12_supported = false;
                    }
                }
            }

            if let Some(conv) = nv12_converter.as_ref() {
                unsafe {
                    if let (Ok(dst_res), Ok(src_res)) = (
                        conv.bgra_in.cast::<ID3D11Resource>(),
                        source_texture.cast::<ID3D11Resource>(),
                    ) {
                        context.CopyResource(Some(&dst_res), Some(&src_res));
                        context.Flush();
                    }
                }
                // 先释放源纹理引用并归还桌面帧，再执行可能阻塞的 GPU Blt 与 Map。
                drop(source_texture);
                drop(resource);
                guard.release();

                match conv.convert_and_readback(&context) {
                    Ok(data) => {
                        shared.publish_frame(
                            DxgiFrame::Nv12 {
                                width: conv.nv12_width,
                                height: conv.nv12_height,
                                data: Arc::new(data),
                            },
                            frame_notify.as_ref(),
                        );
                        last_publish_at = Some(Instant::now());
                        continue;
                    }
                    Err(error) => {
                        if let Some(reason) = device_removed_reason(&device) {
                            let message = format!(
                                "GPU BGRA->NV12 转换失败且设备已移除: {error:#}; {reason}"
                            );
                            tracing::warn!("{message}");
                            shared.record_failure(
                                DxgiFailure {
                                    recoverable: false,
                                    message,
                                },
                                frame_notify.as_ref(),
                            );
                            break;
                        }
                        tracing::warn!(error = %format!("{error:#}"), "GPU BGRA->NV12 转换失败，回退 RGBA 回读");
                        let fallback_bgra = conv.bgra_in.clone();
                        nv12_converter = None;
                        nv12_supported = false;

                        match copy_texture_to_rgba_via_staging(
                            &device,
                            &context,
                            &mut rgba_staging,
                            &fallback_bgra,
                            src_desc,
                            rotation,
                        ) {
                            Ok(image) => {
                                shared.publish_frame(
                                    DxgiFrame::Rgba(Arc::new(image)),
                                    frame_notify.as_ref(),
                                );
                                last_publish_at = Some(Instant::now());
                            }
                            Err(rgba_err) => {
                                let message = format_device_error_anyhow(
                                    &device,
                                    "NV12 回退 RGBA 拷贝/映射失败",
                                    &rgba_err,
                                );
                                tracing::warn!("{message}");
                                shared.record_failure(
                                    DxgiFailure {
                                        recoverable: false,
                                        message,
                                    },
                                    frame_notify.as_ref(),
                                );
                                break;
                            }
                        }
                        continue;
                    }
                }
            }
        }

        // RGBA 单跳直拷路径：释放 NV12 转换器节约显存，不再维护额外的 latest_bgra 默认纹理。
        nv12_converter = None;
        let staging_res = match ensure_rgba_staging(
            &device,
            &mut rgba_staging,
            src_desc.Width,
            src_desc.Height,
            src_desc.Format,
        ) {
            Ok(res) => res,
            Err(error) => {
                let message =
                    format_device_error_anyhow(&device, "创建 DXGI staging 纹理失败", &error);
                tracing::warn!("{message}");
                shared.record_failure(
                    DxgiFailure {
                        recoverable: false,
                        message,
                    },
                    frame_notify.as_ref(),
                );
                break;
            }
        };

        let src_res = match source_texture.cast::<ID3D11Resource>() {
            Ok(res) => res,
            Err(err) => {
                let message = format_device_error(&device, "转换 DXGI 源纹理资源失败", &err);
                tracing::warn!("{message}");
                shared.record_failure(
                    DxgiFailure {
                        recoverable: false,
                        message,
                    },
                    frame_notify.as_ref(),
                );
                break;
            }
        };

        unsafe {
            context.CopyResource(Some(&staging_res), Some(&src_res));
            context.Flush();
        }
        // 在 CPU 等待 GPU Map 前先释放源纹理并归还 DWM 桌面帧。
        drop(src_res);
        drop(source_texture);
        drop(resource);
        guard.release();

        match map_staging_to_rgba(&context, &staging_res, src_desc.Width, src_desc.Height) {
            Ok(image) => {
                let image = apply_rotation(image, rotation);
                shared.publish_frame(DxgiFrame::Rgba(Arc::new(image)), frame_notify.as_ref());
                last_publish_at = Some(Instant::now());
            }
            Err(error) => {
                let message =
                    format_device_error_anyhow(&device, "映射 DXGI staging 纹理失败", &error);
                tracing::warn!("{message}");
                shared.record_failure(
                    DxgiFailure {
                        recoverable: false,
                        message,
                    },
                    frame_notify.as_ref(),
                );
                break;
            }
        }
    }
}

fn init_dxgi_on_thread(
    monitor_id: u32,
) -> Result<(ID3D11Device, ID3D11DeviceContext, IDXGIOutputDuplication, DXGI_MODE_ROTATION)> {
    let h_monitor = find_hmonitor(monitor_id).ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?;
    let (adapter, output1) = find_adapter_and_output_for_monitor(h_monitor)
        .ok_or_else(|| anyhow!("未找到显示器 {monitor_id} 对应的 DXGI 输出"))?;
    let (device, context) =
        create_d3d_device_for_adapter(&adapter).context("创建 D3D11 采集设备失败")?;
    let mut last_err = None;
    for attempt in 0..=DUPLICATE_OUTPUT_RETRY_LIMIT {
        match unsafe { output1.DuplicateOutput(&device) } {
            Ok(duplication) => {
                let rotation = unsafe { duplication.GetDesc() }.Rotation;
                return Ok((device, context, duplication, rotation));
            }
            Err(err) => {
                let code = err.code().0 as u32;
                let secure_now =
                    crate::infrastructure::system::platform::secure_desktop_active() == Some(true);
                let should_retry = attempt < DUPLICATE_OUTPUT_RETRY_LIMIT
                    && !secure_now
                    && is_transient_duplicate_output_error(code);
                last_err = Some(err);
                if !should_retry {
                    break;
                }
                tracing::debug!(
                    attempt = attempt + 1,
                    hresult = format_args!("0x{code:08X}"),
                    "DuplicateOutput 遇到桌面切换瞬态错误，短暂等待后重试"
                );
                thread::sleep(DUPLICATE_OUTPUT_RETRY_DELAY);
            }
        }
    }
    Err(last_err.expect("at least one DuplicateOutput attempt"))
        .context("创建 DXGI Desktop Duplication 失败")
}

fn copy_texture_to_rgba_via_staging(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    rgba_staging: &mut Option<RgbaStaging>,
    source: &ID3D11Texture2D,
    src_desc: D3D11_TEXTURE2D_DESC,
    rotation: DXGI_MODE_ROTATION,
) -> Result<RgbaImage> {
    let staging_res =
        ensure_rgba_staging(device, rgba_staging, src_desc.Width, src_desc.Height, src_desc.Format)?;
    let src_res: ID3D11Resource = source.cast().context("转换源纹理资源失败")?;
    unsafe {
        context.CopyResource(Some(&staging_res), Some(&src_res));
        context.Flush();
    }
    let image = map_staging_to_rgba(context, &staging_res, src_desc.Width, src_desc.Height)?;
    Ok(apply_rotation(image, rotation))
}

fn ensure_rgba_staging(
    device: &ID3D11Device,
    slot: &mut Option<RgbaStaging>,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<ID3D11Resource> {
    let needs_new = !matches!(
        slot.as_ref(),
        Some(st) if st.width == width && st.height == height && st.format == format
    );
    if needs_new {
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging = None;
        unsafe {
            device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .context("创建 DXGI staging 纹理失败")?;
        }
        let texture = staging.ok_or_else(|| anyhow!("CreateTexture2D 返回空"))?;
        *slot = Some(RgbaStaging {
            texture,
            width,
            height,
            format,
        });
    }
    slot.as_ref()
        .expect("staging ready")
        .texture
        .cast::<ID3D11Resource>()
        .context("转换 staging 资源失败")
}

fn map_staging_to_rgba(
    context: &ID3D11DeviceContext,
    staging_res: &ID3D11Resource,
    width: u32,
    height: u32,
) -> Result<RgbaImage> {
    unsafe {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(Some(staging_res), 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .context("Map(D3D11_MAP_READ) 失败")?;

        let row_bytes = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| {
                context.Unmap(Some(staging_res), 0);
                anyhow!("DXGI 纹理宽度溢出")
            })?;
        let total_bytes = row_bytes
            .checked_mul(height as usize)
            .ok_or_else(|| {
                context.Unmap(Some(staging_res), 0);
                anyhow!("DXGI 纹理大小溢出")
            })?;
        let src_ptr = mapped.pData as *const u8;
        let row_pitch = mapped.RowPitch as usize;

        if src_ptr.is_null() || row_pitch < row_bytes {
            context.Unmap(Some(staging_res), 0);
            return Err(anyhow!("DXGI 映射内存无效"));
        }

        let mut rgba = vec![0u8; total_bytes];
        for row in 0..height as usize {
            let src_row = std::slice::from_raw_parts(src_ptr.add(row * row_pitch), row_bytes);
            let dst_row = &mut rgba[row * row_bytes..(row + 1) * row_bytes];
            // 小端序 BGRA (0xAA_RR_GG_BB) -> RGBA (0xFF_BB_GG_RR)，便于 LLVM 自动向量化。
            for (src, dst) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
                let px = u32::from_ne_bytes([src[0], src[1], src[2], src[3]]);
                let rgba_px = (px & 0x0000_FF00)
                    | ((px & 0x00FF_0000) >> 16)
                    | ((px & 0x0000_00FF) << 16)
                    | 0xFF00_0000;
                dst.copy_from_slice(&rgba_px.to_ne_bytes());
            }
        }

        context.Unmap(Some(staging_res), 0);
        RgbaImage::from_raw(width, height, rgba).ok_or_else(|| anyhow!("构造 DXGI RgbaImage 失败"))
    }
}

fn device_removed_reason(device: &ID3D11Device) -> Option<String> {
    match unsafe { device.GetDeviceRemovedReason() } {
        Ok(()) => None,
        Err(err) => Some(format!(
            "DeviceRemovedReason=0x{:08X} ({})",
            err.code().0 as u32,
            err.message()
        )),
    }
}

fn format_device_error(device: &ID3D11Device, prefix: &str, err: &windows::core::Error) -> String {
    let base = format!(
        "{prefix}: 0x{:08X} ({})",
        err.code().0 as u32,
        err.message()
    );
    match device_removed_reason(device) {
        Some(reason) => format!("{base}; {reason}"),
        None => base,
    }
}

fn format_device_error_anyhow(device: &ID3D11Device, prefix: &str, err: &anyhow::Error) -> String {
    let base = format!("{prefix}: {err:#}");
    match device_removed_reason(device) {
        Some(reason) => format!("{base}; {reason}"),
        None => base,
    }
}

fn is_identity_rotation(rotation: DXGI_MODE_ROTATION) -> bool {
    rotation == DXGI_MODE_ROTATION_IDENTITY || rotation == DXGI_MODE_ROTATION_UNSPECIFIED
}

fn apply_rotation(image: RgbaImage, rotation: DXGI_MODE_ROTATION) -> RgbaImage {
    if rotation == DXGI_MODE_ROTATION_ROTATE90 {
        image::imageops::rotate270(&image)
    } else if rotation == DXGI_MODE_ROTATION_ROTATE180 {
        image::imageops::rotate180(&image)
    } else if rotation == DXGI_MODE_ROTATION_ROTATE270 {
        image::imageops::rotate90(&image)
    } else {
        image
    }
}

fn find_adapter_and_output_for_monitor(h_monitor: HMONITOR) -> Option<(IDXGIAdapter1, IDXGIOutput1)> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut adapter_index = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
            let mut output_index = 0u32;
            while let Ok(output) = adapter.EnumOutputs(output_index) {
                if let Ok(desc) = output.GetDesc() {
                    if desc.Monitor == h_monitor {
                        if let Ok(output1) = output.cast::<IDXGIOutput1>() {
                            return Some((adapter, output1));
                        }
                    }
                }
                output_index += 1;
                if output_index >= 16 {
                    break;
                }
            }
            adapter_index += 1;
            if adapter_index >= 64 {
                break;
            }
        }
        None
    }
}

fn create_d3d_device_for_adapter(
    adapter: &IDXGIAdapter1,
) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let flags_candidates = [
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    ];
    unsafe {
        for flags in flags_candidates {
            let mut device = None;
            let mut context = None;
            let result = D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            );
            if result.is_ok() {
                if let (Some(device), Some(context)) = (device, context) {
                    return Ok((device, context));
                }
            }
        }
        Err(anyhow!("D3D11CreateDevice 未能在目标适配器上创建硬件设备"))
    }
}

extern "system" fn monitor_enum_proc(
    h_monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    state: LPARAM,
) -> BOOL {
    unsafe {
        let monitors = &mut *(state.0 as *mut Vec<HMONITOR>);
        monitors.push(h_monitor);
        TRUE
    }
}

fn find_hmonitor(monitor_id: u32) -> Option<HMONITOR> {
    let mut monitors: Vec<HMONITOR> = Vec::new();
    let ok = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(monitor_enum_proc),
            LPARAM((&mut monitors as *mut Vec<HMONITOR>) as isize),
        )
    };
    if !ok.as_bool() {
        return None;
    }
    monitors
        .into_iter()
        .find(|h_monitor| (h_monitor.0 as u32) == monitor_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_rgba_frame(tag: u8) -> DxgiFrame {
        DxgiFrame::Rgba(Arc::new(RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([tag, tag, tag, 255]),
        )))
    }

    #[test]
    fn shared_slot_clamps_min_interval_and_tracks_unread_overwrites() {
        let slot = SharedSlot::new(false);
        assert_eq!(slot.min_interval(), Duration::from_micros(DEFAULT_MIN_INTERVAL_US));

        slot.set_min_interval(Duration::from_millis(1));
        assert_eq!(slot.min_interval(), Duration::from_micros(MIN_INTERVAL_FLOOR_US));
        slot.set_min_interval(Duration::from_secs(1));
        assert_eq!(slot.min_interval(), Duration::from_micros(MIN_INTERVAL_CEIL_US));
        slot.set_min_interval(Duration::from_millis(33));
        assert_eq!(slot.min_interval(), Duration::from_millis(33));

        assert!(!slot.needs_backpressure());
        slot.publish_frame(test_rgba_frame(1), None);
        assert!(slot.has_pending.load(Ordering::Acquire));
        assert_eq!(slot.unread_overwrites.load(Ordering::Acquire), 0);
        assert!(!slot.needs_backpressure());

        slot.publish_frame(test_rgba_frame(2), None);
        assert_eq!(slot.unread_overwrites.load(Ordering::Acquire), 1);
        assert!(!slot.needs_backpressure());

        slot.publish_frame(test_rgba_frame(3), None);
        assert_eq!(slot.unread_overwrites.load(Ordering::Acquire), 2);
        assert!(slot.needs_backpressure());

        let latest = slot.take_latest().expect("latest frame must exist");
        match latest {
            DxgiFrame::Rgba(img) => assert_eq!(img.get_pixel(0, 0).0[0], 3),
            DxgiFrame::Nv12 { .. } => panic!("expected RGBA frame"),
        }
        assert_eq!(slot.unread_overwrites.load(Ordering::Acquire), 0);
        assert!(!slot.has_pending.load(Ordering::Acquire));
        assert!(!slot.needs_backpressure());
    }

    #[test]
    fn transient_duplicate_output_error_matches_desktop_transition_codes() {
        assert!(is_transient_duplicate_output_error(HRESULT_E_ACCESSDENIED));
        assert!(is_transient_duplicate_output_error(
            HRESULT_DXGI_ERROR_NOT_CURRENTLY_AVAILABLE
        ));
        assert!(is_transient_duplicate_output_error(
            HRESULT_DXGI_ERROR_ACCESS_LOST
        ));
        assert!(!is_transient_duplicate_output_error(0x8007_000E));
    }
}
