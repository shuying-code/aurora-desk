//! Windows DXGI Desktop Duplication 持续采集后端（对应 Java 工程中的 `infrastructure.system` 层）。
//!
//! - 替代 Windows Graphics Capture (WGC)，彻底避免 Windows 10/11（含管理员提权运行）
//!   下被控端屏幕外圈出现黄色采集边框；
//! - 所有 COM / D3D11 / DXGI 对象严格归属于单个后台采集线程 `aurora-dxgi-capture`，
//!   杜绝跨线程并发调用 `ID3D11DeviceContext` 与 `IDXGIOutputDuplication`；
//! - 消费者与后台线程仅通过纯 CPU 帧槽位、原子标志与背压条件变量通信；
//! - 在 `ReleaseFrame()` 归还桌面共享表面之前强制 `context.Flush()` 并释放源纹理，
//!   防止在旧版集显驱动上出现 `Map` 失败、显存耗尽或 TDR 设备移除。

use std::{ // 引入模块 std::
    sync::{ // 字段/参数 sync
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering}, // 字段/参数 atomic
        mpsc, Arc, // 执行语句
    }, // 结束代码块
    thread::{self, JoinHandle}, // 字段/参数 thread
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use anyhow::{anyhow, Context, Result}; // 引入模块 anyhow::
use image::RgbaImage; // 引入模块 image::RgbaImage
use parking_lot::{Condvar, Mutex}; // 引入模块 parking_lot::
use windows::{ // 引入模块 windows::
    core::{BOOL, Interface}, // 字段/参数 core
    Win32::{ // 执行语句
        Foundation::{HMODULE, LPARAM, RECT, TRUE}, // 执行语句
        Graphics::{ // 执行语句
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN, // 执行语句
            Direct3D11::{ // 执行语句
                D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource, // 构造或分支 D3D11CreateDevice
                ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor, // 构造或分支 ID3D11Texture2D
                ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView, // 构造或分支 ID3D11VideoProcessorEnumerator
                ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET, // 构造或分支 ID3D11VideoProcessorOutputView
                D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, // 构造或分支 D3D11_BIND_SHADER_RESOURCE
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, // 构造或分支 D3D11_CREATE_DEVICE_BGRA_SUPPORT
                D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION, // 构造或分支 D3D11_MAPPED_SUBRESOURCE
                D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, // 构造或分支 D3D11_TEX2D_VPIV
                D3D11_USAGE_STAGING, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, // 构造或分支 D3D11_USAGE_STAGING
                D3D11_VIDEO_PROCESSOR_COLOR_SPACE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC, // 构造或分支 D3D11_VIDEO_PROCESSOR_COLOR_SPACE
                D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, // 构造或分支 D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC
                D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_OPTIMAL_SPEED, // 构造或分支 D3D11_VIDEO_PROCESSOR_STREAM
                D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D, // 构造或分支 D3D11_VPIV_DIMENSION_TEXTURE2D
            }, // 结束代码块
            Dxgi::{ // 执行语句
                Common::{ // 执行语句
                    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, // 构造或分支 DXGI_FORMAT
                    DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_IDENTITY, // 构造或分支 DXGI_MODE_ROTATION
                    DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270, // 构造或分支 DXGI_MODE_ROTATION_ROTATE180
                    DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_RATIONAL, // 构造或分支 DXGI_MODE_ROTATION_ROTATE90
                    DXGI_SAMPLE_DESC, // 构造或分支 DXGI_SAMPLE_DESC
                }, // 结束代码块
                CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, // 构造或分支 CreateDXGIFactory1
                IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST, // 构造或分支 IDXGIOutputDuplication
                DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, // 构造或分支 DXGI_ERROR_WAIT_TIMEOUT
            }, // 结束代码块
            Gdi::{EnumDisplayMonitors, HDC, HMONITOR}, // 执行语句
        }, // 结束代码块
    }, // 结束代码块
}; // 结束代码块

const ACQUIRE_TIMEOUT_MS: u32 = 50; // 定义常量 ACQUIRE_TIMEOUT_MS
const BACKPRESSURE_WAIT: Duration = Duration::from_millis(20); // 定义常量 BACKPRESSURE_WAIT
const DEFAULT_MIN_INTERVAL_US: u64 = 16_666; // 定义常量 DEFAULT_MIN_INTERVAL_US
const MIN_INTERVAL_FLOOR_US: u64 = 8_000; // 定义常量 MIN_INTERVAL_FLOOR_US
const MIN_INTERVAL_CEIL_US: u64 = 100_000; // 定义常量 MIN_INTERVAL_CEIL_US
const MAX_UNREAD_OVERWRITES: u32 = 2; // 定义常量 MAX_UNREAD_OVERWRITES
const DUPLICATE_OUTPUT_RETRY_LIMIT: u32 = 3; // 定义常量 DUPLICATE_OUTPUT_RETRY_LIMIT
const DUPLICATE_OUTPUT_RETRY_DELAY: Duration = Duration::from_millis(100); // 定义常量 DUPLICATE_OUTPUT_RETRY_DELAY
const HRESULT_E_ACCESSDENIED: u32 = 0x8007_0005; // 定义常量 HRESULT_E_ACCESSDENIED
const HRESULT_DXGI_ERROR_NOT_CURRENTLY_AVAILABLE: u32 = 0x887A_0022; // 定义常量 HRESULT_DXGI_ERROR_NOT_CURRENTLY_AVAILABLE
const HRESULT_DXGI_ERROR_ACCESS_LOST: u32 = 0x887A_0026; // 定义常量 HRESULT_DXGI_ERROR_ACCESS_LOST

fn clamp_min_interval_us(interval: Duration) -> u64 { // 定义函数 clamp_min_interval_us
    (interval.as_micros().min(u128::from(u64::MAX)) as u64) // 执行语句
        .clamp(MIN_INTERVAL_FLOOR_US, MIN_INTERVAL_CEIL_US) // 调用方法 clamp
} // 结束代码块

fn is_transient_duplicate_output_error(hresult: u32) -> bool { // 定义函数 is_transient_duplicate_output_error
    matches!( // 执行语句
        hresult, // 传入或列举 hresult
        HRESULT_E_ACCESSDENIED // 执行语句
            | HRESULT_DXGI_ERROR_NOT_CURRENTLY_AVAILABLE // 执行语句
            | HRESULT_DXGI_ERROR_ACCESS_LOST // 执行语句
    ) // 结束代码块
} // 结束代码块

pub(crate) enum DxgiFrame { // 定义枚举 DxgiFrame
    Rgba(Arc<RgbaImage>), // 调用 Rgba
    Nv12 { // 构造或分支 Nv12
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        data: Arc<Vec<u8>>, // 字段/参数 data
    }, // 结束代码块
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub(crate) struct DxgiFailure { // 定义结构体 DxgiFailure
    pub(crate) recoverable: bool, // 字段/参数 recoverable
    pub(crate) message: String, // 字段/参数 message
} // 结束代码块

struct SharedSlot { // 定义结构体 SharedSlot
    frame: Mutex<Option<DxgiFrame>>, // 字段/参数 frame
    consumed: Condvar, // 字段/参数 consumed
    prefer_nv12: AtomicBool, // 字段/参数 prefer_nv12
    has_pending: AtomicBool, // 字段/参数 has_pending
    closed: AtomicBool, // 字段/参数 closed
    failure: Mutex<Option<DxgiFailure>>, // 字段/参数 failure
    stop: AtomicBool, // 字段/参数 stop
    min_interval_us: AtomicU64, // 字段/参数 min_interval_us
    unread_overwrites: AtomicU32, // 字段/参数 unread_overwrites
} // 结束代码块

impl SharedSlot { // 实现方法或特征
    fn new(initial_prefer_nv12: bool) -> Self { // 定义函数 new
        Self { // 构造或分支 Self
            frame: Mutex::new(None), // 字段/参数 frame
            consumed: Condvar::new(), // 字段/参数 consumed
            prefer_nv12: AtomicBool::new(initial_prefer_nv12), // 字段/参数 prefer_nv12
            has_pending: AtomicBool::new(false), // 字段/参数 has_pending
            closed: AtomicBool::new(false), // 字段/参数 closed
            failure: Mutex::new(None), // 字段/参数 failure
            stop: AtomicBool::new(false), // 字段/参数 stop
            min_interval_us: AtomicU64::new(DEFAULT_MIN_INTERVAL_US), // 字段/参数 min_interval_us
            unread_overwrites: AtomicU32::new(0), // 字段/参数 unread_overwrites
        } // 结束代码块
    } // 结束代码块

    fn set_min_interval(&self, interval: Duration) { // 定义函数 set_min_interval
        self.min_interval_us // 执行语句
            .store(clamp_min_interval_us(interval), Ordering::Release); // 调用方法 store
    } // 结束代码块

    fn min_interval(&self) -> Duration { // 定义函数 min_interval
        Duration::from_micros( // 执行语句
            self.min_interval_us // 执行语句
                .load(Ordering::Acquire) // 调用方法 load
                .clamp(MIN_INTERVAL_FLOOR_US, MIN_INTERVAL_CEIL_US), // 调用方法 clamp
        ) // 结束代码块
    } // 结束代码块

    fn record_failure(&self, failure: DxgiFailure, notify: Option<&Arc<tokio::sync::Notify>>) { // 定义函数 record_failure
        *self.failure.lock() = Some(failure); // 赋值 *self.failure.lock()
        self.closed.store(true, Ordering::Release); // 执行语句
        self.consumed.notify_all(); // 执行语句
        if let Some(notify) = notify { // 模式匹配条件分支
            notify.notify_one(); // 执行语句
        } // 结束代码块
    } // 结束代码块

    fn publish_frame(&self, frame: DxgiFrame, notify: Option<&Arc<tokio::sync::Notify>>) { // 定义函数 publish_frame
        let replaced = { // 绑定变量 replaced
            let mut guard = self.frame.lock(); // 声明可变变量 guard
            guard.replace(frame).is_some() // 执行语句
        }; // 结束代码块
        if replaced { // 条件判断
            self.unread_overwrites.fetch_add(1, Ordering::AcqRel); // 执行语句
        } // 结束代码块
        self.has_pending.store(true, Ordering::Release); // 执行语句
        if let Some(notify) = notify { // 模式匹配条件分支
            notify.notify_one(); // 执行语句
        } // 结束代码块
    } // 结束代码块

    fn take_latest(&self) -> Option<DxgiFrame> { // 定义函数 take_latest
        let frame = self.frame.lock().take(); // 绑定变量 frame
        if frame.is_some() { // 条件判断
            self.unread_overwrites.store(0, Ordering::Release); // 执行语句
            self.has_pending.store(false, Ordering::Release); // 执行语句
            self.consumed.notify_one(); // 执行语句
        } // 结束代码块
        frame // 执行语句
    } // 结束代码块

    #[cfg(test)] // 仅测试环境编译
    fn needs_backpressure(&self) -> bool { // 定义函数 needs_backpressure
        self.has_pending.load(Ordering::Acquire) // 执行语句
            && self.unread_overwrites.load(Ordering::Acquire) >= MAX_UNREAD_OVERWRITES // 执行语句
    } // 结束代码块
} // 结束代码块

struct RgbaStaging { // 定义结构体 RgbaStaging
    texture: ID3D11Texture2D, // 字段/参数 texture
    width: u32, // 字段/参数 width
    height: u32, // 字段/参数 height
    format: DXGI_FORMAT, // 字段/参数 format
} // 结束代码块

struct Nv12GpuConverter { // 定义结构体 Nv12GpuConverter
    video_device: ID3D11VideoDevice, // 字段/参数 video_device
    video_context: ID3D11VideoContext, // 字段/参数 video_context
    _enumerator: ID3D11VideoProcessorEnumerator, // 字段/参数 _enumerator
    processor: ID3D11VideoProcessor, // 字段/参数 processor
    bgra_in: ID3D11Texture2D, // 字段/参数 bgra_in
    input_view: ID3D11VideoProcessorInputView, // 字段/参数 input_view
    nv12_rt: ID3D11Texture2D, // 字段/参数 nv12_rt
    nv12_staging: ID3D11Texture2D, // 字段/参数 nv12_staging
    output_view: ID3D11VideoProcessorOutputView, // 字段/参数 output_view
    src_width: u32, // 字段/参数 src_width
    src_height: u32, // 字段/参数 src_height
    nv12_width: u32, // 字段/参数 nv12_width
    nv12_height: u32, // 字段/参数 nv12_height
} // 结束代码块

impl Nv12GpuConverter { // 实现方法或特征
    fn new( // 定义函数 new
        device: &ID3D11Device, // 字段/参数 device
        context: &ID3D11DeviceContext, // 字段/参数 context
        src_width: u32, // 字段/参数 src_width
        src_height: u32, // 字段/参数 src_height
    ) -> Result<Self> { // 执行语句
        let even_w = src_width & !1; // 绑定变量 even_w
        let even_h = src_height & !1; // 绑定变量 even_h
        if even_w < 2 || even_h < 2 { // 条件判断
            return Err(anyhow!("NV12 尺寸过小: {src_width}x{src_height}")); // 返回结果
        } // 结束代码块
        unsafe { // 不安全代码块
            let video_device: ID3D11VideoDevice = // 绑定变量 video_device
                device.cast().context("设备不支持 ID3D11VideoDevice")?; // 错误向上传播
            let video_context: ID3D11VideoContext = // 绑定变量 video_context
                context.cast().context("上下文不支持 ID3D11VideoContext")?; // 错误向上传播

            let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC { // 绑定变量 content_desc
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, // 执行语句
                InputFrameRate: DXGI_RATIONAL { // 执行语句
                    Numerator: 60, // 执行语句
                    Denominator: 1, // 执行语句
                }, // 结束代码块
                InputWidth: even_w, // 执行语句
                InputHeight: even_h, // 执行语句
                OutputFrameRate: DXGI_RATIONAL { // 执行语句
                    Numerator: 60, // 执行语句
                    Denominator: 1, // 执行语句
                }, // 结束代码块
                OutputWidth: even_w, // 执行语句
                OutputHeight: even_h, // 执行语句
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED, // 执行语句
            }; // 结束代码块
            let enumerator = video_device // 绑定变量 enumerator
                .CreateVideoProcessorEnumerator(&content_desc) // 调用方法 CreateVideoProcessorEnumerator
                .context("创建 VideoProcessorEnumerator 失败")?; // 错误处理与转换
            let processor = video_device // 绑定变量 processor
                .CreateVideoProcessor(&enumerator, 0) // 调用方法 CreateVideoProcessor
                .context("创建 VideoProcessor 失败")?; // 错误处理与转换

            // 输入为 full-range RGB (Nominal_Range=2)；输出为 BT.709 limited-range YCbCr (YCbCr_Matrix=1, Nominal_Range=1)。
            let input_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 2 << 4 }; // 绑定变量 input_cs
            let output_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { // 绑定变量 output_cs
                _bitfield: (1 << 2) | (1 << 4), // 字段/参数 _bitfield
            }; // 结束代码块
            video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &input_cs); // 执行语句
            video_context.VideoProcessorSetOutputColorSpace(&processor, &output_cs); // 执行语句

            let rect = RECT { // 绑定变量 rect
                left: 0, // 字段/参数 left
                top: 0, // 字段/参数 top
                right: even_w as i32, // 字段/参数 right
                bottom: even_h as i32, // 字段/参数 bottom
            }; // 结束代码块
            video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&rect)); // 执行语句
            video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&rect)); // 执行语句
            video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&rect)); // 执行语句

            let bgra_desc = D3D11_TEXTURE2D_DESC { // 绑定变量 bgra_desc
                Width: src_width, // 执行语句
                Height: src_height, // 执行语句
                MipLevels: 1, // 执行语句
                ArraySize: 1, // 执行语句
                Format: DXGI_FORMAT_B8G8R8A8_UNORM, // 执行语句
                SampleDesc: DXGI_SAMPLE_DESC { // 执行语句
                    Count: 1, // 执行语句
                    Quality: 0, // 执行语句
                }, // 结束代码块
                Usage: D3D11_USAGE_DEFAULT, // 执行语句
                BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32, // 执行语句
                CPUAccessFlags: 0, // 执行语句
                MiscFlags: 0, // 执行语句
            }; // 结束代码块
            let mut bgra_in = None; // 声明可变变量 bgra_in
            device // 执行语句
                .CreateTexture2D(&bgra_desc, None, Some(&mut bgra_in)) // 调用方法 CreateTexture2D
                .context("创建 NV12 BGRA 输入纹理失败")?; // 错误处理与转换
            let bgra_in = bgra_in.ok_or_else(|| anyhow!("NV12 BGRA 输入纹理为空"))?; // 绑定变量 bgra_in

            let in_view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { // 绑定变量 in_view_desc
                FourCC: 0, // 执行语句
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, // 执行语句
                Anonymous: // 执行语句
                    windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { // 字段/参数 windows
                        Texture2D: D3D11_TEX2D_VPIV { // 执行语句
                            MipSlice: 0, // 执行语句
                            ArraySlice: 0, // 执行语句
                        }, // 结束代码块
                    }, // 结束代码块
            }; // 结束代码块
            let bgra_res: ID3D11Resource = bgra_in.cast().context("转换 BGRA 输入资源失败")?; // 绑定变量 bgra_res
            let mut input_view: Option<ID3D11VideoProcessorInputView> = None; // 声明可变变量 input_view
            video_device // 执行语句
                .CreateVideoProcessorInputView( // 调用方法 CreateVideoProcessorInputView
                    &bgra_res, // 执行语句
                    &enumerator, // 执行语句
                    &in_view_desc, // 执行语句
                    Some(&mut input_view), // 构造有值选项
                ) // 结束代码块
                .context("创建 VideoProcessor 输入视图失败")?; // 错误处理与转换
            let input_view = input_view.ok_or_else(|| anyhow!("VideoProcessor 输入视图为空"))?; // 绑定变量 input_view

            let rt_desc = D3D11_TEXTURE2D_DESC { // 绑定变量 rt_desc
                Width: even_w, // 执行语句
                Height: even_h, // 执行语句
                MipLevels: 1, // 执行语句
                ArraySize: 1, // 执行语句
                Format: DXGI_FORMAT_NV12, // 执行语句
                SampleDesc: DXGI_SAMPLE_DESC { // 执行语句
                    Count: 1, // 执行语句
                    Quality: 0, // 执行语句
                }, // 结束代码块
                Usage: D3D11_USAGE_DEFAULT, // 执行语句
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, // 执行语句
                CPUAccessFlags: 0, // 执行语句
                MiscFlags: 0, // 执行语句
            }; // 结束代码块
            let mut nv12_rt = None; // 声明可变变量 nv12_rt
            device // 执行语句
                .CreateTexture2D(&rt_desc, None, Some(&mut nv12_rt)) // 调用方法 CreateTexture2D
                .context("创建 NV12 RT 纹理失败")?; // 错误处理与转换
            let nv12_rt = nv12_rt.ok_or_else(|| anyhow!("NV12 RT 纹理为空"))?; // 绑定变量 nv12_rt

            let mut staging_desc = rt_desc; // 声明可变变量 staging_desc
            staging_desc.Usage = D3D11_USAGE_STAGING; // 赋值 staging_desc.Usage
            staging_desc.BindFlags = 0; // 赋值 staging_desc.BindFlags
            staging_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32; // 赋值 staging_desc.CPUAcces...
            let mut nv12_staging = None; // 声明可变变量 nv12_staging
            device // 执行语句
                .CreateTexture2D(&staging_desc, None, Some(&mut nv12_staging)) // 调用方法 CreateTexture2D
                .context("创建 NV12 staging 纹理失败")?; // 错误处理与转换
            let nv12_staging = nv12_staging.ok_or_else(|| anyhow!("NV12 staging 纹理为空"))?; // 绑定变量 nv12_staging

            let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { // 绑定变量 out_view_desc
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, // 执行语句
                Anonymous: // 执行语句
                    windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { // 字段/参数 windows
                        Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 }, // 执行语句
                    }, // 结束代码块
            }; // 结束代码块
            let rt_res: ID3D11Resource = nv12_rt.cast().context("转换 NV12 RT 资源失败")?; // 绑定变量 rt_res
            let mut output_view: Option<ID3D11VideoProcessorOutputView> = None; // 声明可变变量 output_view
            video_device // 执行语句
                .CreateVideoProcessorOutputView( // 调用方法 CreateVideoProcessorOutputView
                    &rt_res, // 执行语句
                    &enumerator, // 执行语句
                    &out_view_desc, // 执行语句
                    Some(&mut output_view), // 构造有值选项
                ) // 结束代码块
                .context("创建 NV12 输出视图失败")?; // 错误处理与转换
            let output_view = output_view.ok_or_else(|| anyhow!("NV12 输出视图为空"))?; // 绑定变量 output_view

            Ok(Self { // 返回成功结果
                video_device, // 传入或列举 video_device
                video_context, // 传入或列举 video_context
                _enumerator: enumerator, // 字段/参数 _enumerator
                processor, // 传入或列举 processor
                bgra_in, // 传入或列举 bgra_in
                input_view, // 传入或列举 input_view
                nv12_rt, // 传入或列举 nv12_rt
                nv12_staging, // 传入或列举 nv12_staging
                output_view, // 传入或列举 output_view
                src_width, // 传入或列举 src_width
                src_height, // 传入或列举 src_height
                nv12_width: even_w, // 字段/参数 nv12_width
                nv12_height: even_h, // 字段/参数 nv12_height
            }) // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn convert_and_readback(&self, context: &ID3D11DeviceContext) -> Result<Vec<u8>> { // 定义函数 convert_and_readback
        let _ = &self.video_device; // 绑定变量 _
        unsafe { // 不安全代码块
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM { // 声明可变变量 stream
                Enable: TRUE, // 执行语句
                OutputIndex: 0, // 执行语句
                InputFrameOrField: 0, // 执行语句
                PastFrames: 0, // 执行语句
                FutureFrames: 0, // 执行语句
                ppPastSurfaces: std::ptr::null_mut(), // 执行语句
                pInputSurface: core::mem::ManuallyDrop::new(Some(self.input_view.clone())), // 执行语句
                ppFutureSurfaces: std::ptr::null_mut(), // 执行语句
                ppPastSurfacesRight: std::ptr::null_mut(), // 执行语句
                pInputSurfaceRight: core::mem::ManuallyDrop::new(None), // 执行语句
                ppFutureSurfacesRight: std::ptr::null_mut(), // 执行语句
            }; // 结束代码块
            let blt_res = self.video_context.VideoProcessorBlt( // 绑定变量 blt_res
                &self.processor, // 执行语句
                &self.output_view, // 执行语句
                0, // 执行语句
                std::slice::from_ref(&stream), // 字段/参数 std
            ); // 执行语句
            // 无论 Blt 成功或失败都立即释放临时 COM 引用，防止泄漏。
            let _ = core::mem::ManuallyDrop::take(&mut stream.pInputSurface); // 绑定变量 _
            blt_res.context("D3D11 VideoProcessorBlt BGRA->NV12 失败")?; // 错误向上传播

            let staging_res: ID3D11Resource = // 绑定变量 staging_res
                self.nv12_staging.cast().context("转换 NV12 staging 失败")?; // 错误向上传播
            let rt_res: ID3D11Resource = self.nv12_rt.cast().context("转换 NV12 RT 失败")?; // 绑定变量 rt_res
            context.CopyResource(Some(&staging_res), Some(&rt_res)); // 执行语句

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default(); // 声明可变变量 mapped
            context // 执行语句
                .Map(Some(&staging_res), 0, D3D11_MAP_READ, 0, Some(&mut mapped)) // 调用方法 Map
                .context("映射 NV12 staging 纹理失败")?; // 错误处理与转换

            let w = self.nv12_width as usize; // 绑定变量 w
            let h = self.nv12_height as usize; // 绑定变量 h
            let pitch = mapped.RowPitch as usize; // 绑定变量 pitch
            let src_ptr = mapped.pData as *const u8; // 绑定变量 src_ptr
            if src_ptr.is_null() || pitch < w { // 条件判断
                context.Unmap(Some(&staging_res), 0); // 执行语句
                return Err(anyhow!("NV12 映射内存无效")); // 返回结果
            } // 结束代码块

            let y_bytes = w * h; // 绑定变量 y_bytes
            let uv_bytes = y_bytes / 2; // 绑定变量 uv_bytes
            let mut out = vec![0u8; y_bytes + uv_bytes]; // 声明可变变量 out
            for row in 0..h { // 遍历循环
                let src = std::slice::from_raw_parts(src_ptr.add(row * pitch), w); // 绑定变量 src
                out[row * w..(row + 1) * w].copy_from_slice(src); // 执行语句
            } // 结束代码块
            let uv_src_base = src_ptr.add(h * pitch); // 绑定变量 uv_src_base
            for row in 0..(h / 2) { // 遍历循环
                let src = std::slice::from_raw_parts(uv_src_base.add(row * pitch), w); // 绑定变量 src
                out[y_bytes + row * w..y_bytes + (row + 1) * w].copy_from_slice(src); // 执行语句
            } // 结束代码块
            context.Unmap(Some(&staging_res), 0); // 执行语句
            Ok(out) // 返回成功结果
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

struct ReleaseFrameGuard<'a>(Option<&'a IDXGIOutputDuplication>); // 定义结构体 ReleaseFrameGuard

impl<'a> ReleaseFrameGuard<'a> { // 实现方法或特征
    fn new(duplication: &'a IDXGIOutputDuplication) -> Self { // 定义函数 new
        Self(Some(duplication)) // 调用 Self
    } // 结束代码块

    fn release(mut self) { // 定义函数 release
        if let Some(duplication) = self.0.take() { // 模式匹配条件分支
            let _ = unsafe { duplication.ReleaseFrame() }; // 绑定变量 _
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl Drop for ReleaseFrameGuard<'_> { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        if let Some(duplication) = self.0.take() { // 模式匹配条件分支
            let _ = unsafe { duplication.ReleaseFrame() }; // 绑定变量 _
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

pub(crate) struct DxgiMonitorRecorder { // 定义结构体 DxgiMonitorRecorder
    shared: Arc<SharedSlot>, // 字段/参数 shared
    worker: Option<JoinHandle<()>>, // 字段/参数 worker
    _frame_notify: Option<Arc<tokio::sync::Notify>>, // 字段/参数 _frame_notify
} // 结束代码块

impl DxgiMonitorRecorder { // 实现方法或特征
    pub(crate) fn start( // 定义公开函数 start
        monitor_id: u32, // 字段/参数 monitor_id
        frame_notify: Option<Arc<tokio::sync::Notify>>, // 字段/参数 frame_notify
        initial_prefer_nv12: bool, // 字段/参数 initial_prefer_nv12
    ) -> Result<Self> { // 执行语句
        let shared = Arc::new(SharedSlot::new(initial_prefer_nv12)); // 绑定变量 shared
        let worker_shared = shared.clone(); // 绑定变量 worker_shared
        let worker_notify = frame_notify.clone(); // 绑定变量 worker_notify
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<()>>(1); // 解构绑定变量

        let worker = thread::Builder::new() // 绑定变量 worker
            .name("aurora-dxgi-capture".into()) // 调用方法 name
            .spawn(move || { // 调用方法 spawn
                capture_thread(monitor_id, worker_shared, worker_notify, init_tx); // 调用 capture_thread
            }) // 结束代码块
            .context("创建 DXGI 采集线程失败")?; // 错误处理与转换

        match init_rx.recv() { // 模式匹配分支
            Ok(Ok(())) => Ok(Self { // 返回成功结果
                shared, // 传入或列举 shared
                worker: Some(worker), // 字段/参数 worker
                _frame_notify: frame_notify, // 字段/参数 _frame_notify
            }), // 执行语句
            Ok(Err(err)) => { // 返回成功结果
                let _ = worker.join(); // 绑定变量 _
                Err(err) // 返回错误结果
            } // 结束代码块
            Err(_) => { // 返回错误结果
                let _ = worker.join(); // 绑定变量 _
                Err(anyhow!("DXGI 采集线程初始化时意外退出")) // 返回错误结果
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn has_pending_frame(&self) -> bool { // 定义公开函数 has_pending_frame
        self.shared.has_pending.load(Ordering::Acquire) // 执行语句
    } // 结束代码块

    pub(crate) fn set_min_interval(&self, interval: Duration) { // 定义公开函数 set_min_interval
        self.shared.set_min_interval(interval); // 执行语句
    } // 结束代码块

    pub(crate) fn try_take_latest( // 定义公开函数 try_take_latest
        &mut self, // 执行语句
        prefer_nv12: bool, // 字段/参数 prefer_nv12
    ) -> std::result::Result<Option<DxgiFrame>, DxgiFailure> { // 执行语句
        self.shared.prefer_nv12.store(prefer_nv12, Ordering::Release); // 执行语句

        if let Some(frame) = self.shared.take_latest() { // 模式匹配条件分支
            return Ok(Some(frame)); // 返回结果
        } // 结束代码块

        if self.shared.closed.load(Ordering::Acquire) { // 条件判断
            let failure = self.shared.failure.lock().clone().unwrap_or_else(|| DxgiFailure { // 绑定变量 failure
                recoverable: false, // 字段/参数 recoverable
                message: "DXGI 桌面复制会话已中断".into(), // 字段/参数 message
            }); // 结束代码块
            return Err(failure); // 返回结果
        } // 结束代码块

        Ok(None) // 返回成功结果
    } // 结束代码块
} // 结束代码块

impl Drop for DxgiMonitorRecorder { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        self.shared.stop.store(true, Ordering::Release); // 执行语句
        self.shared.consumed.notify_all(); // 执行语句
        if let Some(worker) = self.worker.take() { // 模式匹配条件分支
            let _ = worker.join(); // 绑定变量 _
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn capture_thread( // 定义函数 capture_thread
    monitor_id: u32, // 字段/参数 monitor_id
    shared: Arc<SharedSlot>, // 字段/参数 shared
    frame_notify: Option<Arc<tokio::sync::Notify>>, // 字段/参数 frame_notify
    init_tx: mpsc::SyncSender<Result<()>>, // 字段/参数 init_tx
) { // 执行语句
    // 严格按依赖顺序声明所有 COM 对象，确保线程退出时按逆序释放：
    // nv12_converter / rgba_staging -> duplication -> context -> device。（中文说明）
    let (device, context, duplication, rotation) = match init_dxgi_on_thread(monitor_id) { // 解构绑定变量
        Ok(tuple) => tuple, // 返回成功结果
        Err(err) => { // 返回错误结果
            let _ = init_tx.send(Err(err)); // 绑定变量 _
            return; // 返回结果
        } // 结束代码块
    }; // 结束代码块
    let _ = init_tx.send(Ok(())); // 绑定变量 _

    let mut rgba_staging: Option<RgbaStaging> = None; // 声明可变变量 rgba_staging
    let mut nv12_converter: Option<Nv12GpuConverter> = None; // 声明可变变量 nv12_converter
    let mut nv12_supported = is_identity_rotation(rotation); // 声明可变变量 nv12_supported
    let mut last_publish_at: Option<Instant> = None; // 声明可变变量 last_publish_at

    while !shared.stop.load(Ordering::Acquire) { // 条件循环
        // 先按最小帧间隔等待，再调用 AcquireNextFrame，让 DWM 自动合并高频中间帧；
        // 桌面静止超过间隔后有动作时 remaining 为 0，立即抓帧。
        if let Some(last) = last_publish_at { // 模式匹配条件分支
            let remaining = shared.min_interval().saturating_sub(last.elapsed()); // 绑定变量 remaining
            if !remaining.is_zero() { // 条件判断
                let mut guard = shared.frame.lock(); // 声明可变变量 guard
                shared.consumed.wait_for(&mut guard, remaining); // 执行语句
            } // 结束代码块
        } // 结束代码块
        if shared.stop.load(Ordering::Acquire) { // 条件判断
            break; // 跳出循环
        } // 结束代码块
        // 允许覆写陈旧未读帧，仅在连续覆写达到上限时背压等待消费者，
        // 既确保慢消费端拿到最新画面，又防止彻底卡死时无限提交 GPU 拷贝。
        { // 开始代码块
            let mut guard = shared.frame.lock(); // 声明可变变量 guard
            while guard.is_some() // 条件循环
                && shared.unread_overwrites.load(Ordering::Acquire) >= MAX_UNREAD_OVERWRITES // 执行语句
                && !shared.stop.load(Ordering::Acquire) // 执行语句
            { // 开始代码块
                shared.consumed.wait_for(&mut guard, BACKPRESSURE_WAIT); // 执行语句
            } // 结束代码块
        } // 结束代码块
        if shared.stop.load(Ordering::Acquire) { // 条件判断
            break; // 跳出循环
        } // 结束代码块

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default(); // 声明可变变量 frame_info
        let mut resource: Option<IDXGIResource> = None; // 声明可变变量 resource
        let acquire_res = unsafe { // 绑定变量 acquire_res
            duplication.AcquireNextFrame(ACQUIRE_TIMEOUT_MS, &mut frame_info, &mut resource) // 执行语句
        }; // 结束代码块
        if let Err(err) = acquire_res { // 模式匹配条件分支
            if err.code() == DXGI_ERROR_WAIT_TIMEOUT { // 条件判断
                continue; // 跳过本轮继续循环
            } // 结束代码块
            if err.code() == DXGI_ERROR_ACCESS_LOST { // 条件判断
                let message = "DXGI 桌面复制会话失效 (DXGI_ERROR_ACCESS_LOST)".to_string(); // 绑定变量 message
                tracing::warn!("{message}"); // 记录运行日志
                shared.record_failure( // 执行语句
                    DxgiFailure { // 构造或分支 DxgiFailure
                        recoverable: true, // 字段/参数 recoverable
                        message, // 传入或列举 message
                    }, // 结束代码块
                    frame_notify.as_ref(), // 执行语句
                ); // 执行语句
                break; // 跳出循环
            } // 结束代码块
            let message = format_device_error(&device, "DXGI AcquireNextFrame 失败", &err); // 绑定变量 message
            tracing::warn!("{message}"); // 记录运行日志
            shared.record_failure( // 执行语句
                DxgiFailure { // 构造或分支 DxgiFailure
                    recoverable: false, // 字段/参数 recoverable
                    message, // 传入或列举 message
                }, // 结束代码块
                frame_notify.as_ref(), // 执行语句
            ); // 执行语句
            break; // 跳出循环
        } // 结束代码块
        let guard = ReleaseFrameGuard::new(&duplication); // 绑定变量 guard

        let has_image_update = frame_info.LastPresentTime != 0 || frame_info.AccumulatedFrames > 0; // 绑定变量 has_image_update
        if !has_image_update { // 条件判断
            continue; // 跳过本轮继续循环
        } // 结束代码块
        let Some(resource) = resource else { // 绑定变量 Some
            continue; // 跳过本轮继续循环
        }; // 结束代码块
        let Ok(source_texture) = resource.cast::<ID3D11Texture2D>() else { // 绑定变量 Ok
            continue; // 跳过本轮继续循环
        }; // 结束代码块

        let mut src_desc = D3D11_TEXTURE2D_DESC::default(); // 声明可变变量 src_desc
        unsafe { // 不安全代码块
            source_texture.GetDesc(&mut src_desc); // 执行语句
        } // 结束代码块
        if src_desc.Width == 0 || src_desc.Height == 0 { // 条件判断
            continue; // 跳过本轮继续循环
        } // 结束代码块
        if src_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM { // 条件判断
            let message = format!( // 绑定变量 message
                "DXGI 桌面纹理格式不受支持 (format={}), 回退 GDI 采集", // 执行语句
                src_desc.Format.0 // 执行语句
            ); // 执行语句
            tracing::warn!("{message}"); // 记录运行日志
            shared.record_failure( // 执行语句
                DxgiFailure { // 构造或分支 DxgiFailure
                    recoverable: false, // 字段/参数 recoverable
                    message, // 传入或列举 message
                }, // 结束代码块
                frame_notify.as_ref(), // 执行语句
            ); // 执行语句
            break; // 跳出循环
        } // 结束代码块

        let want_nv12 = shared.prefer_nv12.load(Ordering::Acquire) // 绑定变量 want_nv12
            && nv12_supported // 执行语句
            && is_identity_rotation(rotation); // 执行语句

        if want_nv12 { // 条件判断
            // 切到 NV12 路径时释放 RGBA staging 以节约集显共享内存。
            rgba_staging = None; // 赋值 rgba_staging
            let needs_new = !matches!( // 绑定变量 needs_new
                &nv12_converter, // 执行语句
                Some(conv) if conv.src_width == src_desc.Width && conv.src_height == src_desc.Height // 构造有值选项
            ); // 执行语句
            if needs_new { // 条件判断
                nv12_converter = None; // 赋值 nv12_converter
                match Nv12GpuConverter::new(&device, &context, src_desc.Width, src_desc.Height) { // 模式匹配分支
                    Ok(conv) => nv12_converter = Some(conv), // 返回成功结果
                    Err(error) => { // 返回错误结果
                        tracing::warn!(error = %format!("{error:#}"), "GPU BGRA->NV12 转换不可用，回退 RGBA 回读"); // 记录运行日志
                        nv12_supported = false; // 赋值 nv12_supported
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块

            if let Some(conv) = nv12_converter.as_ref() { // 模式匹配条件分支
                unsafe { // 不安全代码块
                    if let (Ok(dst_res), Ok(src_res)) = ( // 模式匹配条件分支
                        conv.bgra_in.cast::<ID3D11Resource>(), // 执行语句
                        source_texture.cast::<ID3D11Resource>(), // 执行语句
                    ) { // 执行语句
                        context.CopyResource(Some(&dst_res), Some(&src_res)); // 执行语句
                        context.Flush(); // 执行语句
                    } // 结束代码块
                } // 结束代码块
                // 先释放源纹理引用并归还桌面帧，再执行可能阻塞的 GPU Blt 与 Map。
                drop(source_texture); // 调用 drop
                drop(resource); // 调用 drop
                guard.release(); // 执行语句

                match conv.convert_and_readback(&context) { // 模式匹配分支
                    Ok(data) => { // 返回成功结果
                        shared.publish_frame( // 执行语句
                            DxgiFrame::Nv12 { // 执行语句
                                width: conv.nv12_width, // 字段/参数 width
                                height: conv.nv12_height, // 字段/参数 height
                                data: Arc::new(data), // 字段/参数 data
                            }, // 结束代码块
                            frame_notify.as_ref(), // 执行语句
                        ); // 执行语句
                        last_publish_at = Some(Instant::now()); // 赋值 last_publish_at
                        continue; // 跳过本轮继续循环
                    } // 结束代码块
                    Err(error) => { // 返回错误结果
                        if let Some(reason) = device_removed_reason(&device) { // 模式匹配条件分支
                            let message = format!( // 绑定变量 message
                                "GPU BGRA->NV12 转换失败且设备已移除: {error:#}; {reason}" // 执行语句
                            ); // 执行语句
                            tracing::warn!("{message}"); // 记录运行日志
                            shared.record_failure( // 执行语句
                                DxgiFailure { // 构造或分支 DxgiFailure
                                    recoverable: false, // 字段/参数 recoverable
                                    message, // 传入或列举 message
                                }, // 结束代码块
                                frame_notify.as_ref(), // 执行语句
                            ); // 执行语句
                            break; // 跳出循环
                        } // 结束代码块
                        tracing::warn!(error = %format!("{error:#}"), "GPU BGRA->NV12 转换失败，回退 RGBA 回读"); // 记录运行日志
                        let fallback_bgra = conv.bgra_in.clone(); // 绑定变量 fallback_bgra
                        nv12_converter = None; // 赋值 nv12_converter
                        nv12_supported = false; // 赋值 nv12_supported

                        match copy_texture_to_rgba_via_staging( // 模式匹配分支
                            &device, // 执行语句
                            &context, // 执行语句
                            &mut rgba_staging, // 执行语句
                            &fallback_bgra, // 执行语句
                            src_desc, // 传入或列举 src_desc
                            rotation, // 传入或列举 rotation
                        ) { // 执行语句
                            Ok(image) => { // 返回成功结果
                                shared.publish_frame( // 执行语句
                                    DxgiFrame::Rgba(Arc::new(image)), // 执行语句
                                    frame_notify.as_ref(), // 执行语句
                                ); // 执行语句
                                last_publish_at = Some(Instant::now()); // 赋值 last_publish_at
                            } // 结束代码块
                            Err(rgba_err) => { // 返回错误结果
                                let message = format_device_error_anyhow( // 绑定变量 message
                                    &device, // 执行语句
                                    "NV12 回退 RGBA 拷贝/映射失败", // 执行语句
                                    &rgba_err, // 执行语句
                                ); // 执行语句
                                tracing::warn!("{message}"); // 记录运行日志
                                shared.record_failure( // 执行语句
                                    DxgiFailure { // 构造或分支 DxgiFailure
                                        recoverable: false, // 字段/参数 recoverable
                                        message, // 传入或列举 message
                                    }, // 结束代码块
                                    frame_notify.as_ref(), // 执行语句
                                ); // 执行语句
                                break; // 跳出循环
                            } // 结束代码块
                        } // 结束代码块
                        continue; // 跳过本轮继续循环
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块

        // RGBA 单跳直拷路径：释放 NV12 转换器节约显存，不再维护额外的 latest_bgra 默认纹理。
        nv12_converter = None; // 赋值 nv12_converter
        let staging_res = match ensure_rgba_staging( // 绑定变量 staging_res
            &device, // 执行语句
            &mut rgba_staging, // 执行语句
            src_desc.Width, // 执行语句
            src_desc.Height, // 执行语句
            src_desc.Format, // 执行语句
        ) { // 执行语句
            Ok(res) => res, // 返回成功结果
            Err(error) => { // 返回错误结果
                let message = // 绑定变量 message
                    format_device_error_anyhow(&device, "创建 DXGI staging 纹理失败", &error); // 调用 format_device_error_anyhow
                tracing::warn!("{message}"); // 记录运行日志
                shared.record_failure( // 执行语句
                    DxgiFailure { // 构造或分支 DxgiFailure
                        recoverable: false, // 字段/参数 recoverable
                        message, // 传入或列举 message
                    }, // 结束代码块
                    frame_notify.as_ref(), // 执行语句
                ); // 执行语句
                break; // 跳出循环
            } // 结束代码块
        }; // 结束代码块

        let src_res = match source_texture.cast::<ID3D11Resource>() { // 绑定变量 src_res
            Ok(res) => res, // 返回成功结果
            Err(err) => { // 返回错误结果
                let message = format_device_error(&device, "转换 DXGI 源纹理资源失败", &err); // 绑定变量 message
                tracing::warn!("{message}"); // 记录运行日志
                shared.record_failure( // 执行语句
                    DxgiFailure { // 构造或分支 DxgiFailure
                        recoverable: false, // 字段/参数 recoverable
                        message, // 传入或列举 message
                    }, // 结束代码块
                    frame_notify.as_ref(), // 执行语句
                ); // 执行语句
                break; // 跳出循环
            } // 结束代码块
        }; // 结束代码块

        unsafe { // 不安全代码块
            context.CopyResource(Some(&staging_res), Some(&src_res)); // 执行语句
            context.Flush(); // 执行语句
        } // 结束代码块
        // 在 CPU 等待 GPU Map 前先释放源纹理并归还 DWM 桌面帧。
        drop(src_res); // 调用 drop
        drop(source_texture); // 调用 drop
        drop(resource); // 调用 drop
        guard.release(); // 执行语句

        match map_staging_to_rgba(&context, &staging_res, src_desc.Width, src_desc.Height) { // 模式匹配分支
            Ok(image) => { // 返回成功结果
                let image = apply_rotation(image, rotation); // 绑定变量 image
                shared.publish_frame(DxgiFrame::Rgba(Arc::new(image)), frame_notify.as_ref()); // 执行语句
                last_publish_at = Some(Instant::now()); // 赋值 last_publish_at
            } // 结束代码块
            Err(error) => { // 返回错误结果
                let message = // 绑定变量 message
                    format_device_error_anyhow(&device, "映射 DXGI staging 纹理失败", &error); // 调用 format_device_error_anyhow
                tracing::warn!("{message}"); // 记录运行日志
                shared.record_failure( // 执行语句
                    DxgiFailure { // 构造或分支 DxgiFailure
                        recoverable: false, // 字段/参数 recoverable
                        message, // 传入或列举 message
                    }, // 结束代码块
                    frame_notify.as_ref(), // 执行语句
                ); // 执行语句
                break; // 跳出循环
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn init_dxgi_on_thread( // 定义函数 init_dxgi_on_thread
    monitor_id: u32, // 字段/参数 monitor_id
) -> Result<(ID3D11Device, ID3D11DeviceContext, IDXGIOutputDuplication, DXGI_MODE_ROTATION)> { // 执行语句
    let h_monitor = find_hmonitor(monitor_id).ok_or_else(|| anyhow!("显示器 {monitor_id} 已断开"))?; // 绑定变量 h_monitor
    let (adapter, output1) = find_adapter_and_output_for_monitor(h_monitor) // 解构绑定变量
        .ok_or_else(|| anyhow!("未找到显示器 {monitor_id} 对应的 DXGI 输出"))?; // 错误处理与转换
    let (device, context) = // 解构绑定变量
        create_d3d_device_for_adapter(&adapter).context("创建 D3D11 采集设备失败")?; // 调用 create_d3d_device_for_adapter
    let mut last_err = None; // 声明可变变量 last_err
    for attempt in 0..=DUPLICATE_OUTPUT_RETRY_LIMIT { // 遍历循环
        match unsafe { output1.DuplicateOutput(&device) } { // 模式匹配分支
            Ok(duplication) => { // 返回成功结果
                let rotation = unsafe { duplication.GetDesc() }.Rotation; // 绑定变量 rotation
                return Ok((device, context, duplication, rotation)); // 返回结果
            } // 结束代码块
            Err(err) => { // 返回错误结果
                let code = err.code().0 as u32; // 绑定变量 code
                let secure_now = // 绑定变量 secure_now
                    crate::system::platform::secure_desktop_active() == Some(true); // 字段/参数 crate
                let should_retry = attempt < DUPLICATE_OUTPUT_RETRY_LIMIT // 绑定变量 should_retry
                    && !secure_now // 执行语句
                    && is_transient_duplicate_output_error(code); // 执行语句
                last_err = Some(err); // 赋值 last_err
                if !should_retry { // 条件判断
                    break; // 跳出循环
                } // 结束代码块
                tracing::debug!( // 记录运行日志
                    attempt = attempt + 1, // 赋值 attempt
                    hresult = format_args!("0x{code:08X}"), // 赋值 hresult
                    "DuplicateOutput 遇到桌面切换瞬态错误，短暂等待后重试" // 执行语句
                ); // 执行语句
                thread::sleep(DUPLICATE_OUTPUT_RETRY_DELAY); // 字段/参数 thread
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    Err(last_err.expect("at least one DuplicateOutput attempt")) // 返回错误结果
        .context("创建 DXGI Desktop Duplication 失败") // 错误处理与转换
} // 结束代码块

fn copy_texture_to_rgba_via_staging( // 定义函数 copy_texture_to_rgba_via_staging
    device: &ID3D11Device, // 字段/参数 device
    context: &ID3D11DeviceContext, // 字段/参数 context
    rgba_staging: &mut Option<RgbaStaging>, // 字段/参数 rgba_staging
    source: &ID3D11Texture2D, // 字段/参数 source
    src_desc: D3D11_TEXTURE2D_DESC, // 字段/参数 src_desc
    rotation: DXGI_MODE_ROTATION, // 字段/参数 rotation
) -> Result<RgbaImage> { // 执行语句
    let staging_res = // 绑定变量 staging_res
        ensure_rgba_staging(device, rgba_staging, src_desc.Width, src_desc.Height, src_desc.Format)?; // 调用 ensure_rgba_staging
    let src_res: ID3D11Resource = source.cast().context("转换源纹理资源失败")?; // 绑定变量 src_res
    unsafe { // 不安全代码块
        context.CopyResource(Some(&staging_res), Some(&src_res)); // 执行语句
        context.Flush(); // 执行语句
    } // 结束代码块
    let image = map_staging_to_rgba(context, &staging_res, src_desc.Width, src_desc.Height)?; // 绑定变量 image
    Ok(apply_rotation(image, rotation)) // 返回成功结果
} // 结束代码块

fn ensure_rgba_staging( // 定义函数 ensure_rgba_staging
    device: &ID3D11Device, // 字段/参数 device
    slot: &mut Option<RgbaStaging>, // 字段/参数 slot
    width: u32, // 字段/参数 width
    height: u32, // 字段/参数 height
    format: DXGI_FORMAT, // 字段/参数 format
) -> Result<ID3D11Resource> { // 执行语句
    let needs_new = !matches!( // 绑定变量 needs_new
        slot.as_ref(), // 执行语句
        Some(st) if st.width == width && st.height == height && st.format == format // 构造有值选项
    ); // 执行语句
    if needs_new { // 条件判断
        let staging_desc = D3D11_TEXTURE2D_DESC { // 绑定变量 staging_desc
            Width: width, // 执行语句
            Height: height, // 执行语句
            MipLevels: 1, // 执行语句
            ArraySize: 1, // 执行语句
            Format: format, // 执行语句
            SampleDesc: DXGI_SAMPLE_DESC { // 执行语句
                Count: 1, // 执行语句
                Quality: 0, // 执行语句
            }, // 结束代码块
            Usage: D3D11_USAGE_STAGING, // 执行语句
            BindFlags: 0, // 执行语句
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, // 执行语句
            MiscFlags: 0, // 执行语句
        }; // 结束代码块
        let mut staging = None; // 声明可变变量 staging
        unsafe { // 不安全代码块
            device // 执行语句
                .CreateTexture2D(&staging_desc, None, Some(&mut staging)) // 调用方法 CreateTexture2D
                .context("创建 DXGI staging 纹理失败")?; // 错误处理与转换
        } // 结束代码块
        let texture = staging.ok_or_else(|| anyhow!("CreateTexture2D 返回空"))?; // 绑定变量 texture
        *slot = Some(RgbaStaging { // 赋值 *slot
            texture, // 传入或列举 texture
            width, // 传入或列举 width
            height, // 传入或列举 height
            format, // 传入或列举 format
        }); // 结束代码块
    } // 结束代码块
    slot.as_ref() // 执行语句
        .expect("staging ready") // 提取结果值
        .texture // 调用方法 texture
        .cast::<ID3D11Resource>() // 调用方法 cast
        .context("转换 staging 资源失败") // 错误处理与转换
} // 结束代码块

fn map_staging_to_rgba( // 定义函数 map_staging_to_rgba
    context: &ID3D11DeviceContext, // 字段/参数 context
    staging_res: &ID3D11Resource, // 字段/参数 staging_res
    width: u32, // 字段/参数 width
    height: u32, // 字段/参数 height
) -> Result<RgbaImage> { // 执行语句
    unsafe { // 不安全代码块
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default(); // 声明可变变量 mapped
        context // 执行语句
            .Map(Some(staging_res), 0, D3D11_MAP_READ, 0, Some(&mut mapped)) // 调用方法 Map
            .context("Map(D3D11_MAP_READ) 失败")?; // 错误处理与转换

        let row_bytes = (width as usize) // 绑定变量 row_bytes
            .checked_mul(4) // 调用方法 checked_mul
            .ok_or_else(|| { // 错误处理与转换
                context.Unmap(Some(staging_res), 0); // 执行语句
                anyhow!("DXGI 纹理宽度溢出") // 执行语句
            })?; // 错误向上传播
        let total_bytes = row_bytes // 绑定变量 total_bytes
            .checked_mul(height as usize) // 调用方法 checked_mul
            .ok_or_else(|| { // 错误处理与转换
                context.Unmap(Some(staging_res), 0); // 执行语句
                anyhow!("DXGI 纹理大小溢出") // 执行语句
            })?; // 错误向上传播
        let src_ptr = mapped.pData as *const u8; // 绑定变量 src_ptr
        let row_pitch = mapped.RowPitch as usize; // 绑定变量 row_pitch

        if src_ptr.is_null() || row_pitch < row_bytes { // 条件判断
            context.Unmap(Some(staging_res), 0); // 执行语句
            return Err(anyhow!("DXGI 映射内存无效")); // 返回结果
        } // 结束代码块

        let mut rgba = vec![0u8; total_bytes]; // 声明可变变量 rgba
        for row in 0..height as usize { // 遍历循环
            let src_row = std::slice::from_raw_parts(src_ptr.add(row * row_pitch), row_bytes); // 绑定变量 src_row
            let dst_row = &mut rgba[row * row_bytes..(row + 1) * row_bytes]; // 绑定变量 dst_row
            // 小端序 BGRA (0xAA_RR_GG_BB) -> RGBA (0xFF_BB_GG_RR)，便于 LLVM 自动向量化。
            for (src, dst) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) { // 遍历循环
                let px = u32::from_ne_bytes([src[0], src[1], src[2], src[3]]); // 绑定变量 px
                let rgba_px = (px & 0x0000_FF00) // 绑定变量 rgba_px
                    | ((px & 0x00FF_0000) >> 16) // 执行语句
                    | ((px & 0x0000_00FF) << 16) // 执行语句
                    | 0xFF00_0000; // 执行语句
                dst.copy_from_slice(&rgba_px.to_ne_bytes()); // 执行语句
            } // 结束代码块
        } // 结束代码块

        context.Unmap(Some(staging_res), 0); // 执行语句
        RgbaImage::from_raw(width, height, rgba).ok_or_else(|| anyhow!("构造 DXGI RgbaImage 失败")) // 执行语句
    } // 结束代码块
} // 结束代码块

fn device_removed_reason(device: &ID3D11Device) -> Option<String> { // 定义函数 device_removed_reason
    match unsafe { device.GetDeviceRemovedReason() } { // 模式匹配分支
        Ok(()) => None, // 返回成功结果
        Err(err) => Some(format!( // 返回错误结果
            "DeviceRemovedReason=0x{:08X} ({})", // 执行语句
            err.code().0 as u32, // 执行语句
            err.message() // 执行语句
        )), // 执行语句
    } // 结束代码块
} // 结束代码块

fn format_device_error(device: &ID3D11Device, prefix: &str, err: &windows::core::Error) -> String { // 定义函数 format_device_error
    let base = format!( // 绑定变量 base
        "{prefix}: 0x{:08X} ({})", // 执行语句
        err.code().0 as u32, // 执行语句
        err.message() // 执行语句
    ); // 执行语句
    match device_removed_reason(device) { // 模式匹配分支
        Some(reason) => format!("{base}; {reason}"), // 构造有值选项
        None => base, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

fn format_device_error_anyhow(device: &ID3D11Device, prefix: &str, err: &anyhow::Error) -> String { // 定义函数 format_device_error_anyhow
    let base = format!("{prefix}: {err:#}"); // 绑定变量 base
    match device_removed_reason(device) { // 模式匹配分支
        Some(reason) => format!("{base}; {reason}"), // 构造有值选项
        None => base, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

fn is_identity_rotation(rotation: DXGI_MODE_ROTATION) -> bool { // 定义函数 is_identity_rotation
    rotation == DXGI_MODE_ROTATION_IDENTITY || rotation == DXGI_MODE_ROTATION_UNSPECIFIED // 执行语句
} // 结束代码块

fn apply_rotation(image: RgbaImage, rotation: DXGI_MODE_ROTATION) -> RgbaImage { // 定义函数 apply_rotation
    if rotation == DXGI_MODE_ROTATION_ROTATE90 { // 条件判断
        image::imageops::rotate270(&image) // 字段/参数 image
    } else if rotation == DXGI_MODE_ROTATION_ROTATE180 { // 否则若满足条件
        image::imageops::rotate180(&image) // 字段/参数 image
    } else if rotation == DXGI_MODE_ROTATION_ROTATE270 { // 否则若满足条件
        image::imageops::rotate90(&image) // 字段/参数 image
    } else { // 否则分支
        image // 执行语句
    } // 结束代码块
} // 结束代码块

fn find_adapter_and_output_for_monitor(h_monitor: HMONITOR) -> Option<(IDXGIAdapter1, IDXGIOutput1)> { // 定义函数 find_adapter_and_output_for_monitor
    unsafe { // 不安全代码块
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?; // 绑定变量 factory
        let mut adapter_index = 0u32; // 声明可变变量 adapter_index
        while let Ok(adapter) = factory.EnumAdapters1(adapter_index) { // 模式匹配循环
            let mut output_index = 0u32; // 声明可变变量 output_index
            while let Ok(output) = adapter.EnumOutputs(output_index) { // 模式匹配循环
                if let Ok(desc) = output.GetDesc() { // 模式匹配条件分支
                    if desc.Monitor == h_monitor { // 条件判断
                        if let Ok(output1) = output.cast::<IDXGIOutput1>() { // 模式匹配条件分支
                            return Some((adapter, output1)); // 返回结果
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
                output_index += 1; // 执行语句
                if output_index >= 16 { // 条件判断
                    break; // 跳出循环
                } // 结束代码块
            } // 结束代码块
            adapter_index += 1; // 执行语句
            if adapter_index >= 64 { // 条件判断
                break; // 跳出循环
            } // 结束代码块
        } // 结束代码块
        None // 空选项值
    } // 结束代码块
} // 结束代码块

fn create_d3d_device_for_adapter( // 定义函数 create_d3d_device_for_adapter
    adapter: &IDXGIAdapter1, // 字段/参数 adapter
) -> Result<(ID3D11Device, ID3D11DeviceContext)> { // 执行语句
    let flags_candidates = [ // 绑定变量 flags_candidates
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, // 执行语句
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, // 构造或分支 D3D11_CREATE_DEVICE_BGRA_SUPPORT
    ]; // 执行语句
    unsafe { // 不安全代码块
        for flags in flags_candidates { // 遍历循环
            let mut device = None; // 声明可变变量 device
            let mut context = None; // 声明可变变量 context
            let result = D3D11CreateDevice( // 绑定变量 result
                adapter, // 传入或列举 adapter
                D3D_DRIVER_TYPE_UNKNOWN, // 构造或分支 D3D_DRIVER_TYPE_UNKNOWN
                HMODULE::default(), // 执行语句
                flags, // 传入或列举 flags
                None, // 空选项值
                D3D11_SDK_VERSION, // 构造或分支 D3D11_SDK_VERSION
                Some(&mut device), // 构造有值选项
                None, // 空选项值
                Some(&mut context), // 构造有值选项
            ); // 执行语句
            if result.is_ok() { // 条件判断
                if let (Some(device), Some(context)) = (device, context) { // 模式匹配条件分支
                    return Ok((device, context)); // 返回结果
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        Err(anyhow!("D3D11CreateDevice 未能在目标适配器上创建硬件设备")) // 返回错误结果
    } // 结束代码块
} // 结束代码块

extern "system" fn monitor_enum_proc( // 定义函数 monitor_enum_proc
    h_monitor: HMONITOR, // 字段/参数 h_monitor
    _: HDC, // 字段/参数 _
    _: *mut RECT, // 字段/参数 _
    state: LPARAM, // 字段/参数 state
) -> BOOL { // 执行语句
    unsafe { // 不安全代码块
        let monitors = &mut *(state.0 as *mut Vec<HMONITOR>); // 绑定变量 monitors
        monitors.push(h_monitor); // 执行语句
        TRUE // 执行语句
    } // 结束代码块
} // 结束代码块

fn find_hmonitor(monitor_id: u32) -> Option<HMONITOR> { // 定义函数 find_hmonitor
    let mut monitors: Vec<HMONITOR> = Vec::new(); // 声明可变变量 monitors
    let ok = unsafe { // 绑定变量 ok
        EnumDisplayMonitors( // 调用 EnumDisplayMonitors
            None, // 空选项值
            None, // 空选项值
            Some(monitor_enum_proc), // 构造有值选项
            LPARAM((&mut monitors as *mut Vec<HMONITOR>) as isize), // 调用 LPARAM
        ) // 结束代码块
    }; // 结束代码块
    if !ok.as_bool() { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    monitors // 执行语句
        .into_iter() // 调用方法 into_iter
        .find(|h_monitor| (h_monitor.0 as u32) == monitor_id) // 调用方法 find
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    fn test_rgba_frame(tag: u8) -> DxgiFrame { // 定义函数 test_rgba_frame
        DxgiFrame::Rgba(Arc::new(RgbaImage::from_pixel( // 执行语句
            2, // 执行语句
            2, // 执行语句
            image::Rgba([tag, tag, tag, 255]), // 字段/参数 image
        ))) // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn shared_slot_clamps_min_interval_and_tracks_unread_overwrites() { // 定义函数 shared_slot_clamps_min_interval_and_tracks_unread_overwrites
        let slot = SharedSlot::new(false); // 绑定变量 slot
        assert_eq!(slot.min_interval(), Duration::from_micros(DEFAULT_MIN_INTERVAL_US)); // 断言校验结果

        slot.set_min_interval(Duration::from_millis(1)); // 执行语句
        assert_eq!(slot.min_interval(), Duration::from_micros(MIN_INTERVAL_FLOOR_US)); // 断言校验结果
        slot.set_min_interval(Duration::from_secs(1)); // 执行语句
        assert_eq!(slot.min_interval(), Duration::from_micros(MIN_INTERVAL_CEIL_US)); // 断言校验结果
        slot.set_min_interval(Duration::from_millis(33)); // 执行语句
        assert_eq!(slot.min_interval(), Duration::from_millis(33)); // 断言校验结果

        assert!(!slot.needs_backpressure()); // 断言校验结果
        slot.publish_frame(test_rgba_frame(1), None); // 执行语句
        assert!(slot.has_pending.load(Ordering::Acquire)); // 断言校验结果
        assert_eq!(slot.unread_overwrites.load(Ordering::Acquire), 0); // 断言校验结果
        assert!(!slot.needs_backpressure()); // 断言校验结果

        slot.publish_frame(test_rgba_frame(2), None); // 执行语句
        assert_eq!(slot.unread_overwrites.load(Ordering::Acquire), 1); // 断言校验结果
        assert!(!slot.needs_backpressure()); // 断言校验结果

        slot.publish_frame(test_rgba_frame(3), None); // 执行语句
        assert_eq!(slot.unread_overwrites.load(Ordering::Acquire), 2); // 断言校验结果
        assert!(slot.needs_backpressure()); // 断言校验结果

        let latest = slot.take_latest().expect("latest frame must exist"); // 绑定变量 latest
        match latest { // 模式匹配分支
            DxgiFrame::Rgba(img) => assert_eq!(img.get_pixel(0, 0).0[0], 3), // 匹配分支处理
            DxgiFrame::Nv12 { .. } => panic!("expected RGBA frame"), // 匹配分支处理
        } // 结束代码块
        assert_eq!(slot.unread_overwrites.load(Ordering::Acquire), 0); // 断言校验结果
        assert!(!slot.has_pending.load(Ordering::Acquire)); // 断言校验结果
        assert!(!slot.needs_backpressure()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn transient_duplicate_output_error_matches_desktop_transition_codes() { // 定义函数 transient_duplicate_output_error_matches_desktop_transition_codes
        assert!(is_transient_duplicate_output_error(HRESULT_E_ACCESSDENIED)); // 断言校验结果
        assert!(is_transient_duplicate_output_error( // 断言校验结果
            HRESULT_DXGI_ERROR_NOT_CURRENTLY_AVAILABLE // 执行语句
        )); // 执行语句
        assert!(is_transient_duplicate_output_error( // 断言校验结果
            HRESULT_DXGI_ERROR_ACCESS_LOST // 执行语句
        )); // 执行语句
        assert!(!is_transient_duplicate_output_error(0x8007_000E)); // 断言校验结果
    } // 结束代码块
} // 结束代码块
