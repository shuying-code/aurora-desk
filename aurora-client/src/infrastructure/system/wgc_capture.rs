//! Windows Graphics Capture (WGC) 持续采集后端（对应 Java 工程中的 `infrastructure.system` 层）。

//! Windows Graphics Capture (WGC) 持续采集器。
//!
//! - 绑定到目标显示器所属的真实 GPU 适配器创建 D3D11 设备，避免跨卡拷贝；
//! - `FrameArrived` 回调中彻底排空 `TryGetNextFrame()`，只保留最新帧并立即 `.Close()` 旧帧；
//! - 使用 3 缓冲帧池（1 帧暂存在 `pending` 中，2 槽供 DWM 写入）；
//! - 优先使用 GPU `D3D11VideoProcessor` 把 BGRA 纹理转为 BT.709 limited-range NV12，
//!   回读体积减少 62.5% 且零 CPU 色彩/通道重排开销；若驱动不支持则自动回退 RGBA 回读。

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use anyhow::{anyhow, Context, Result};
use image::RgbaImage;
use parking_lot::Mutex;
use windows::{
    core::{factory, BOOL, IInspectable, Interface},
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HMODULE, LPARAM, RECT, TRUE},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN},
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource,
                ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor,
                ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
                ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ,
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
                Common::{DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC},
                CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
            },
            Gdi::{EnumDisplayMonitors, HDC, HMONITOR},
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
};

const FRAME_POOL_BUFFERS: i32 = 3;

pub(crate) enum WgcFrame {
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

struct FrameGuard(Option<Direct3D11CaptureFrame>);

impl FrameGuard {
    fn new(frame: Direct3D11CaptureFrame) -> Self {
        Self(Some(frame))
    }

    fn get(&self) -> &Direct3D11CaptureFrame {
        self.0.as_ref().expect("frame present")
    }
}

impl Drop for FrameGuard {
    fn drop(&mut self) {
        if let Some(frame) = self.0.take() {
            let _ = frame.Close();
        }
    }
}

pub(crate) struct WgcMonitorRecorder {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    _item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    nv12_converter: Option<Nv12GpuConverter>,
    nv12_supported: bool,
    pending: Arc<Mutex<Option<Direct3D11CaptureFrame>>>,
    _frame_notify: Option<Arc<tokio::sync::Notify>>,
    closed: Arc<AtomicBool>,
    item_closed_token: i64,
    frame_arrived_token: i64,
}

impl WgcMonitorRecorder {
    pub(crate) fn start(
        monitor_id: u32,
        frame_notify: Option<Arc<tokio::sync::Notify>>,
    ) -> Result<Self> {
        let h_monitor = find_hmonitor(monitor_id)
            .ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?;

        let (device, context) =
            create_d3d_device_for_monitor(h_monitor).context("创建 D3D11 采集设备失败")?;
        let dxgi_device: IDXGIDevice = device.cast().context("获取 IDXGIDevice 失败")?;
        let winrt_device: IDirect3DDevice = unsafe {
            CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
                .context("创建 WinRT Direct3D 设备失败")?
        }
        .cast()
        .context("转换 IDirect3DDevice 失败")?;

        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .context("获取 GraphicsCaptureItem interop 失败")?;
        let item: GraphicsCaptureItem = unsafe {
            interop
                .CreateForMonitor(h_monitor)
                .context("为显示器创建 GraphicsCaptureItem 失败")?
        };
        let item_size = item.Size().context("读取显示器捕获尺寸失败")?;
        if item_size.Width <= 0 || item_size.Height <= 0 {
            return Err(anyhow!("显示器捕获尺寸无效: {}x{}", item_size.Width, item_size.Height));
        }

        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            FRAME_POOL_BUFFERS,
            item_size,
        )
        .context("创建 WGC 自由线程帧池失败")?;

        let pending: Arc<Mutex<Option<Direct3D11CaptureFrame>>> = Arc::new(Mutex::new(None));
        let closed = Arc::new(AtomicBool::new(false));

        let closed_flag = closed.clone();
        let item_closed_token = item
            .Closed(&TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(
                move |_, _| {
                    closed_flag.store(true, Ordering::Release);
                    Ok(())
                },
            ))
            .context("注册 WGC Closed 回调失败")?;

        let pending_slot = pending.clone();
        let notify_slot = frame_notify.clone();
        let frame_arrived_token = frame_pool
            .FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                move |pool, _| {
                    let Some(pool) = pool.as_ref() else {
                        return Ok(());
                    };
                    // 彻底排空帧池，只保留本轮最新的一帧，杜绝旧帧滞留或槽位占满停摆。
                    let mut newest: Option<Direct3D11CaptureFrame> = None;
                    while let Ok(frame) = pool.TryGetNextFrame() {
                        if let Some(prev) = newest.replace(frame) {
                            let _ = prev.Close();
                        }
                    }
                    if let Some(frame) = newest {
                        let replaced = pending_slot.lock().replace(frame);
                        if let Some(old) = replaced {
                            let _ = old.Close();
                        }
                        if let Some(notify) = notify_slot.as_ref() {
                            notify.notify_one();
                        }
                    }
                    Ok(())
                },
            ))
            .context("注册 WGC FrameArrived 回调失败")?;

        let session = frame_pool
            .CreateCaptureSession(&item)
            .context("创建 WGC CaptureSession 失败")?;
        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetIsCursorCaptureEnabled(false);
        session.StartCapture().context("启动 WGC 采集失败")?;

        Ok(Self {
            device,
            context,
            winrt_device,
            _item: item,
            frame_pool,
            session,
            pool_size: item_size,
            staging: None,
            nv12_converter: None,
            nv12_supported: true,
            pending,
            _frame_notify: frame_notify,
            closed,
            item_closed_token,
            frame_arrived_token,
        })
    }

    pub(crate) fn has_pending_frame(&self) -> bool {
        self.pending.lock().is_some()
    }

    pub(crate) fn try_take_latest(&mut self, prefer_nv12: bool) -> Result<Option<WgcFrame>> {
        if self.closed.load(Ordering::Acquire) {
            return Err(anyhow!("WGC 采集目标已关闭"));
        }
        let Some(frame) = self.pending.lock().take() else {
            return Ok(None);
        };
        let frame = FrameGuard::new(frame);
        let content_size = frame.get().ContentSize().context("读取 WGC 帧尺寸失败")?;
        if content_size.Width <= 0 || content_size.Height <= 0 {
            return Ok(None);
        }
        if content_size.Width != self.pool_size.Width
            || content_size.Height != self.pool_size.Height
        {
            self.frame_pool
                .Recreate(
                    &self.winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    FRAME_POOL_BUFFERS,
                    content_size,
                )
                .context("重建 WGC 帧池失败")?;
            self.pool_size = content_size;
            self.staging = None;
            self.nv12_converter = None;
        }

        let surface = frame.get().Surface().context("获取 WGC 帧表面失败")?;
        let access: IDirect3DDxgiInterfaceAccess =
            surface.cast().context("获取 DXGI 接口访问器失败")?;
        let source_texture: ID3D11Texture2D =
            unsafe { access.GetInterface().context("获取 D3D11 纹理失败")? };

        if prefer_nv12 && self.nv12_supported {
            match self.copy_texture_to_nv12(&source_texture) {
                Ok((width, height, data)) => {
                    return Ok(Some(WgcFrame::Nv12 {
                        width,
                        height,
                        data: Arc::new(data),
                    }));
                }
                Err(error) => {
                    tracing::warn!(%error, "GPU BGRA->NV12 转换不可用，回退 RGBA 回读");
                    self.nv12_converter = None;
                    self.nv12_supported = false;
                }
            }
        }

        let image = self.copy_texture_to_rgba(&source_texture)?;
        Ok(Some(WgcFrame::Rgba(Arc::new(image))))
    }

    fn copy_texture_to_nv12(&mut self, source: &ID3D11Texture2D) -> Result<(u32, u32, Vec<u8>)> {
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            source.GetDesc(&mut src_desc);
        }
        let even_w = src_desc.Width & !1;
        let even_h = src_desc.Height & !1;
        if even_w < 2 || even_h < 2 {
            return Err(anyhow!("WGC NV12 纹理尺寸无效"));
        }
        let needs_new = !matches!(
            &self.nv12_converter,
            Some(conv) if conv.width == even_w && conv.height == even_h
        );
        if needs_new {
            let conv = Nv12GpuConverter::new(&self.device, &self.context, even_w, even_h)?;
            self.nv12_converter = Some(conv);
        }
        let conv = self.nv12_converter.as_ref().expect("nv12 converter ready");
        let data = conv.convert_and_readback(&self.context, source)?;
        Ok((conv.width, conv.height, data))
    }

    fn copy_texture_to_rgba(&mut self, source: &ID3D11Texture2D) -> Result<RgbaImage> {
        unsafe {
            let mut src_desc = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&mut src_desc);
            let width = src_desc.Width;
            let height = src_desc.Height;
            if width == 0 || height == 0 {
                return Err(anyhow!("WGC 纹理尺寸为空"));
            }

            let needs_staging = !matches!(
                &self.staging,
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
                self.device
                    .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                    .context("创建 WGC staging 纹理失败")?;
                let staging = staging.ok_or_else(|| anyhow!("CreateTexture2D 返回空"))?;
                self.staging = Some((staging, width, height));
            }

            let staging = &self.staging.as_ref().expect("staging ready").0;
            let dst_resource: ID3D11Resource = staging.cast().context("转换 staging 资源失败")?;
            let src_resource: ID3D11Resource = source.cast().context("转换 source 资源失败")?;
            self.context.CopyResource(Some(&dst_resource), Some(&src_resource));

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(Some(&dst_resource), 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .context("映射 WGC staging 纹理失败")?;

            let row_bytes = (width as usize)
                .checked_mul(4)
                .ok_or_else(|| anyhow!("WGC 纹理宽度溢出"))?;
            let total_bytes = row_bytes
                .checked_mul(height as usize)
                .ok_or_else(|| anyhow!("WGC 纹理大小溢出"))?;
            let mut rgba = vec![0u8; total_bytes];
            let src_ptr = mapped.pData as *const u8;
            let row_pitch = mapped.RowPitch as usize;

            if src_ptr.is_null() || row_pitch < row_bytes {
                self.context.Unmap(Some(&dst_resource), 0);
                return Err(anyhow!("WGC 映射内存无效"));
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

            self.context.Unmap(Some(&dst_resource), 0);
            RgbaImage::from_raw(width, height, rgba)
                .ok_or_else(|| anyhow!("构造 WGC RgbaImage 失败"))
        }
    }
}

impl Drop for WgcMonitorRecorder {
    fn drop(&mut self) {
        let _ = self._item.RemoveClosed(self.item_closed_token);
        let _ = self.frame_pool.RemoveFrameArrived(self.frame_arrived_token);
        if let Some(frame) = self.pending.lock().take() {
            let _ = frame.Close();
        }
        let _ = self.session.Close();
        let _ = self.frame_pool.Close();
    }
}

fn find_adapter_for_monitor(h_monitor: HMONITOR) -> Option<IDXGIAdapter1> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut adapter_index = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
            let mut output_index = 0u32;
            while let Ok(output) = adapter.EnumOutputs(output_index) {
                if let Ok(desc) = output.GetDesc() {
                    if desc.Monitor == h_monitor {
                        return Some(adapter);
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

fn create_d3d_device_for_monitor(h_monitor: HMONITOR) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let adapter = find_adapter_for_monitor(h_monitor);
    let flags_candidates = [
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    ];
    unsafe {
        if let Some(ref adapter) = adapter {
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
        }
        for flags in flags_candidates {
            let mut device = None;
            let mut context = None;
            let result = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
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
        Err(anyhow!("D3D11CreateDevice 未能创建硬件设备"))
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
