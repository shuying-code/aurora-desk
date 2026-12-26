//! Windows Graphics Capture (WGC) 持续采集器。
//!
//! 绕开 `xcap 0.9.11` 的 `wgc_video_recorder` 帧池漏消费缺陷：
//! - `FrameArrived` 回调中绝不跳过帧，循环排空 `TryGetNextFrame()` 并只保留最新帧，
//!   立即 `.Close()` 淘汰的旧帧归还缓冲槽；
//! - 使用 3 缓冲帧池（1 帧暂存在 `pending` 中，2 槽供 DWM 写入）；
//! - 回调内不做 GPU->CPU 回读，避免高刷屏下阻塞 WinRT 线程。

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
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource,
                ID3D11Texture2D, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
                D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
            },
            Dxgi::IDXGIDevice,
            Gdi::{EnumDisplayMonitors, HDC, HMONITOR},
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
};

const FRAME_POOL_BUFFERS: i32 = 3;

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

        let (device, context) = create_d3d_device().context("创建 D3D11 采集设备失败")?;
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
            pending,
            _frame_notify: frame_notify,
            closed,
            item_closed_token,
            frame_arrived_token,
        })
    }

    pub(crate) fn try_take_latest(&mut self) -> Result<Option<Arc<RgbaImage>>> {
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
        }

        let surface = frame.get().Surface().context("获取 WGC 帧表面失败")?;
        let access: IDirect3DDxgiInterfaceAccess =
            surface.cast().context("获取 DXGI 接口访问器失败")?;
        let source_texture: ID3D11Texture2D =
            unsafe { access.GetInterface().context("获取 D3D11 纹理失败")? };

        let image = self.copy_texture_to_rgba(&source_texture)?;
        Ok(Some(Arc::new(image)))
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
                // Little-endian BGRA (0xAA_RR_GG_BB) -> RGBA (0xFF_BB_GG_RR) so LLVM auto-vectorizes.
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

fn create_d3d_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    unsafe {
        let mut device = None;
        let mut context = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let device = device.ok_or_else(|| anyhow!("D3D11CreateDevice 未返回设备"))?;
        let context = context.ok_or_else(|| anyhow!("D3D11CreateDevice 未返回上下文"))?;
        Ok((device, context))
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
