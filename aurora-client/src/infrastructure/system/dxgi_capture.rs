//! Windows DXGI Desktop Duplication 持续采集后端（对应 Java 工程中的 `infrastructure.system` 层）。
//!
//! - 替代 Windows Graphics Capture (WGC)，彻底避免 Windows 10/11（含管理员提权运行）
//!   下被控端屏幕外圈出现黄色采集边框；
//! - 绑定到目标显示器所属的真实 GPU 适配器创建 D3D11 设备，避免跨卡拷贝；
//! - 后台采集线程通过 `IDXGIOutputDuplication::AcquireNextFrame` 事件驱动等待新帧，
//!   在 GPU 端直接 `CopyResource` 到内部纹理后立即 `ReleaseFrame`，不阻塞 DWM；
//! - 优先使用 GPU `D3D11VideoProcessor` 把 BGRA 纹理转为 BT.709 limited-range NV12，
//!   回读体积减少 62.5% 且零 CPU 色彩/通道重排开销；若驱动不支持或显示器旋转则自动回退 RGBA 回读；
//! - 当显示器处于旋转模式（90/180/270）时自动对 RGBA 画面做反向旋转矫正。

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

use anyhow::{anyhow, Context, Result};
use image::RgbaImage;
use parking_lot::Mutex;
use windows::{
    core::{BOOL, Interface},
    Win32::{
        Foundation::{HMODULE, LPARAM, RECT, TRUE},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_UNKNOWN},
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
                IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT,
                DXGI_OUTDUPL_FRAME_INFO,
            },
            Gdi::{EnumDisplayMonitors, HDC, HMONITOR},
        },
    },
};

const ACQUIRE_TIMEOUT_MS: u32 = 50;

pub(crate) enum DxgiFrame {
    Rgba(Arc<RgbaImage>),
    Nv12 {
        width: u32,
        height: u32,
        data: Arc<Vec<u8>>,
    },
}

struct Nv12GpuConverter {
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    nv12_rt: ID3D11Texture2D,
    nv12_staging: ID3D11Texture2D,
    output_view: ID3D11VideoProcessorOutputView,
    width: u32,
    height: u32,
}

impl Nv12GpuConverter {
    fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let even_w = width & !1;
        let even_h = height & !1;
        if even_w < 2 || even_h < 2 {
            return Err(anyhow!("NV12 尺寸过小: {width}x{height}"));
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
                Anonymous: windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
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
                enumerator,
                processor,
                nv12_rt,
                nv12_staging,
                output_view,
                width: even_w,
                height: even_h,
            })
        }
    }

    fn convert_and_readback(
        &self,
        context: &ID3D11DeviceContext,
        source: &ID3D11Texture2D,
    ) -> Result<Vec<u8>> {
        unsafe {
            let src_res: ID3D11Resource = source.cast().context("转换源纹理资源失败")?;
            let in_view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            };
            let mut input_view: Option<ID3D11VideoProcessorInputView> = None;
            self.video_device
                .CreateVideoProcessorInputView(
                    &src_res,
                    &self.enumerator,
                    &in_view_desc,
                    Some(&mut input_view),
                )
                .context("创建 VideoProcessor 输入视图失败")?;
            let input_view = input_view.ok_or_else(|| anyhow!("VideoProcessor 输入视图为空"))?;

            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: TRUE,
                OutputIndex: 0,
                InputFrameOrField: 0,
                PastFrames: 0,
                FutureFrames: 0,
                ppPastSurfaces: std::ptr::null_mut(),
                pInputSurface: core::mem::ManuallyDrop::new(Some(input_view)),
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
            // 在 VideoProcessorBlt 调用结束后显式释放 ManuallyDrop 输入视图。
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

            let w = self.width as usize;
            let h = self.height as usize;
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

struct GpuState {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    latest_bgra: Option<(ID3D11Texture2D, u32, u32, DXGI_FORMAT)>,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    nv12_converter: Option<Nv12GpuConverter>,
    nv12_supported: bool,
}

// D3D11 多线程设备与立即上下文在 `Mutex<GpuState>` 互斥保护下跨线程访问是安全的；
// `ID3D11Device` / `ID3D11DeviceContext` / `ID3D11Texture2D` 等 COM 指针均支持自由线程。
unsafe impl Send for GpuState {}

struct SendDuplication(IDXGIOutputDuplication);
// `IDXGIOutputDuplication` 创建后仅被移交至单个后台采集线程独占使用，直至该线程退出并释放。
unsafe impl Send for SendDuplication {}

struct ReleaseFrameGuard<'a>(&'a IDXGIOutputDuplication);

impl Drop for ReleaseFrameGuard<'_> {
    fn drop(&mut self) {
        let _ = unsafe { self.0.ReleaseFrame() };
    }
}

pub(crate) struct DxgiMonitorRecorder {
    gpu: Arc<Mutex<GpuState>>,
    rotation: DXGI_MODE_ROTATION,
    has_pending: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    _frame_notify: Option<Arc<tokio::sync::Notify>>,
}

impl DxgiMonitorRecorder {
    pub(crate) fn start(
        monitor_id: u32,
        frame_notify: Option<Arc<tokio::sync::Notify>>,
    ) -> Result<Self> {
        let h_monitor = find_hmonitor(monitor_id)
            .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?;
        let (adapter, output1) = find_adapter_and_output_for_monitor(h_monitor)
            .ok_or_else(|| anyhow!("未找到显示器 {monitor_id} 对应的 DXGI 输出"))?;
        let (device, context) =
            create_d3d_device_for_adapter(&adapter).context("创建 D3D11 采集设备失败")?;
        let duplication = unsafe {
            output1
                .DuplicateOutput(&device)
                .context("创建 DXGI Desktop Duplication 失败")?
        };
        let rotation = unsafe { duplication.GetDesc() }.Rotation;
        let is_identity_rotation = is_identity_rotation(rotation);

        let gpu = Arc::new(Mutex::new(GpuState {
            device,
            context,
            latest_bgra: None,
            staging: None,
            nv12_converter: None,
            nv12_supported: is_identity_rotation,
        }));
        let has_pending = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));

        let send_dupl = SendDuplication(duplication);
        let worker_gpu = gpu.clone();
        let worker_pending = has_pending.clone();
        let worker_closed = closed.clone();
        let worker_stop = stop.clone();
        let worker_notify = frame_notify.clone();
        let worker = thread::Builder::new()
            .name("aurora-dxgi-capture".into())
            .spawn(move || {
                capture_loop(
                    send_dupl,
                    worker_gpu,
                    worker_pending,
                    worker_closed,
                    worker_stop,
                    worker_notify,
                );
            })
            .context("创建 DXGI 采集线程失败")?;

        Ok(Self {
            gpu,
            rotation,
            has_pending,
            closed,
            stop,
            worker: Some(worker),
            _frame_notify: frame_notify,
        })
    }

    pub(crate) fn has_pending_frame(&self) -> bool {
        self.has_pending.load(Ordering::Acquire)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub(crate) fn try_take_latest(&mut self, prefer_nv12: bool) -> Result<Option<DxgiFrame>> {
        if self.closed.load(Ordering::Acquire) {
            return Err(anyhow!("DXGI 桌面复制会话已中断"));
        }
        if !self.has_pending.swap(false, Ordering::AcqRel) {
            return Ok(None);
        }

        let mut state = self.gpu.lock();
        let Some((source_texture, _width, _height, format)) = state.latest_bgra.clone() else {
            return Ok(None);
        };

        let can_nv12 = prefer_nv12
            && state.nv12_supported
            && is_identity_rotation(self.rotation)
            && format == DXGI_FORMAT_B8G8R8A8_UNORM;
        if can_nv12 {
            match copy_texture_to_nv12(&mut state, &source_texture) {
                Ok((width, height, data)) => {
                    return Ok(Some(DxgiFrame::Nv12 {
                        width,
                        height,
                        data: Arc::new(data),
                    }));
                }
                Err(error) => {
                    tracing::warn!(%error, "GPU BGRA->NV12 转换不可用，回退 RGBA 回读");
                    state.nv12_converter = None;
                    state.nv12_supported = false;
                }
            }
        }

        let image = copy_texture_to_rgba(&mut state, &source_texture)?;
        let image = apply_rotation(image, self.rotation);
        Ok(Some(DxgiFrame::Rgba(Arc::new(image))))
    }
}

impl Drop for DxgiMonitorRecorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn capture_loop(
    duplication: SendDuplication,
    gpu: Arc<Mutex<GpuState>>,
    has_pending: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    frame_notify: Option<Arc<tokio::sync::Notify>>,
) {
    let duplication = duplication.0;
    while !stop.load(Ordering::Acquire) {
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let acquire_res = unsafe {
            duplication.AcquireNextFrame(ACQUIRE_TIMEOUT_MS, &mut frame_info, &mut resource)
        };
        if let Err(err) = acquire_res {
            if err.code() == DXGI_ERROR_WAIT_TIMEOUT {
                continue;
            }
            tracing::warn!(%err, "DXGI AcquireNextFrame 失败，采集会话将重连");
            closed.store(true, Ordering::Release);
            if let Some(notify) = frame_notify.as_ref() {
                notify.notify_one();
            }
            return;
        }
        let _guard = ReleaseFrameGuard(&duplication);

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

        let copy_ok = {
            let mut state = gpu.lock();
            let needs_new = !matches!(
                &state.latest_bgra,
                Some((_, w, h, fmt))
                    if *w == src_desc.Width && *h == src_desc.Height && *fmt == src_desc.Format
            );
            let ready = if needs_new {
                let dst_desc = D3D11_TEXTURE2D_DESC {
                    Width: src_desc.Width,
                    Height: src_desc.Height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: src_desc.Format,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut tex = None;
                let created =
                    unsafe { state.device.CreateTexture2D(&dst_desc, None, Some(&mut tex)) };
                if created.is_err() {
                    false
                } else if let Some(tex) = tex {
                    state.latest_bgra =
                        Some((tex, src_desc.Width, src_desc.Height, src_desc.Format));
                    state.staging = None;
                    state.nv12_converter = None;
                    true
                } else {
                    false
                }
            } else {
                true
            };
            ready
                && if let Some((dst_tex, _, _, _)) = &state.latest_bgra {
                    if let (Ok(dst_res), Ok(src_res)) = (
                        dst_tex.cast::<ID3D11Resource>(),
                        source_texture.cast::<ID3D11Resource>(),
                    ) {
                        unsafe {
                            state.context.CopyResource(Some(&dst_res), Some(&src_res));
                        }
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
        };

        if copy_ok {
            has_pending.store(true, Ordering::Release);
            if let Some(notify) = frame_notify.as_ref() {
                notify.notify_one();
            }
        }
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

fn copy_texture_to_nv12(
    state: &mut GpuState,
    source: &ID3D11Texture2D,
) -> Result<(u32, u32, Vec<u8>)> {
    let mut src_desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        source.GetDesc(&mut src_desc);
    }
    let even_w = src_desc.Width & !1;
    let even_h = src_desc.Height & !1;
    if even_w < 2 || even_h < 2 {
        return Err(anyhow!("DXGI NV12 纹理尺寸无效"));
    }
    let needs_new = !matches!(
        &state.nv12_converter,
        Some(conv) if conv.width == even_w && conv.height == even_h
    );
    if needs_new {
        let conv = Nv12GpuConverter::new(&state.device, &state.context, even_w, even_h)?;
        state.nv12_converter = Some(conv);
    }
    let conv = state.nv12_converter.as_ref().expect("nv12 converter ready");
    let data = conv.convert_and_readback(&state.context, source)?;
    Ok((conv.width, conv.height, data))
}

fn copy_texture_to_rgba(state: &mut GpuState, source: &ID3D11Texture2D) -> Result<RgbaImage> {
    unsafe {
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        source.GetDesc(&mut src_desc);
        let width = src_desc.Width;
        let height = src_desc.Height;
        if width == 0 || height == 0 {
            return Err(anyhow!("DXGI 纹理尺寸为空"));
        }

        let needs_staging = !matches!(
            &state.staging,
            Some((_, cached_w, cached_h)) if *cached_w == width && *cached_h == height
        );
        if needs_staging {
            let mut staging_desc = src_desc;
            staging_desc.MipLevels = 1;
            staging_desc.ArraySize = 1;
            staging_desc.SampleDesc.Count = 1;
            staging_desc.SampleDesc.Quality = 0;
            staging_desc.BindFlags = 0;
            staging_desc.MiscFlags = 0;
            staging_desc.Usage = D3D11_USAGE_STAGING;
            staging_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;

            let mut staging = None;
            state
                .device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .context("创建 DXGI staging 纹理失败")?;
            let staging = staging.ok_or_else(|| anyhow!("CreateTexture2D 返回空"))?;
            state.staging = Some((staging, width, height));
        }

        let staging = &state.staging.as_ref().expect("staging ready").0;
        let dst_resource: ID3D11Resource = staging.cast().context("转换 staging 资源失败")?;
        let src_resource: ID3D11Resource = source.cast().context("转换 source 资源失败")?;
        state
            .context
            .CopyResource(Some(&dst_resource), Some(&src_resource));

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        state
            .context
            .Map(Some(&dst_resource), 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .context("映射 DXGI staging 纹理失败")?;

        let row_bytes = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| anyhow!("DXGI 纹理宽度溢出"))?;
        let total_bytes = row_bytes
            .checked_mul(height as usize)
            .ok_or_else(|| anyhow!("DXGI 纹理大小溢出"))?;
        let mut rgba = vec![0u8; total_bytes];
        let src_ptr = mapped.pData as *const u8;
        let row_pitch = mapped.RowPitch as usize;

        if src_ptr.is_null() || row_pitch < row_bytes {
            state.context.Unmap(Some(&dst_resource), 0);
            return Err(anyhow!("DXGI 映射内存无效"));
        }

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

        state.context.Unmap(Some(&dst_resource), 0);
        RgbaImage::from_raw(width, height, rgba)
            .ok_or_else(|| anyhow!("构造 DXGI RgbaImage 失败"))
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
