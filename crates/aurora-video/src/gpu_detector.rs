//! 跨平台 GPU 枚举与厂商识别（对应 Java 工程中的 `infrastructure.video` 层）。
//!
//! 供客户端与被控端视频路径共享的 GPU 枚举模块。
//! 该列表驱动硬件编解码器自适应：按实际存在的 GPU 顺序探测后端，
//! 并通过适配器专属选项让 FFmpeg 指向驱动主显示器的 GPU。

pub use aurora_client_core::model::video_model::{Gpu, GpuKind, GpuVendor}; // 引入模块 aurora_client_core::model::video_model::

const PCI_VENDOR_MICROSOFT: u32 = 0x1414; // 定义常量 PCI_VENDOR_MICROSOFT
const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 0x2; // 定义常量 DXGI_ADAPTER_FLAG_SOFTWARE
const INTEGRATED_VRAM_THRESHOLD: usize = 512 * 1024 * 1024; // 定义常量 INTEGRATED_VRAM_THRESHOLD

/// 枚举本机 GPU。列表按平台顺序排列并标注显示器连接状态，同时标记桌面主 GPU。
pub(crate) fn enumerate() -> Vec<Gpu> { // 定义公开函数 enumerate
    let mut gpus = platform::enumerate(); // 声明可变变量 gpus
    mark_primary(&mut gpus); // 调用 mark_primary
    gpus // 执行语句
} // 结束代码块

fn is_software_name(name: &str) -> bool { // 定义函数 is_software_name
    let lower = name.to_ascii_lowercase(); // 绑定变量 lower
    [ // 开始代码块
        "basic render", // 执行语句
        "basic display", // 执行语句
        "microsoft basic", // 执行语句
        "基本显示", // 执行语句
        "idd", // 执行语句
        "virtual", // 执行语句
        "indirect display", // 执行语句
        "llvmpipe", // 执行语句
        "vgem", // 执行语句
        "vkms", // 执行语句
        "simpledrm", // 执行语句
        "swiftshader", // 执行语句
    ] // 结束代码块
    .iter() // 调用方法 iter
    .any(|needle| lower.contains(needle)) // 调用方法 any
} // 结束代码块

#[cfg(any(target_os = "windows", test))] // 条件编译属性
fn classify_windows_adapter( // 定义函数 classify_windows_adapter
    vendor_id: u32, // 字段/参数 vendor_id
    name: &str, // 字段/参数 name
    dedicated_video_memory: usize, // 字段/参数 dedicated_video_memory
    flags: u32, // 字段/参数 flags
) -> (GpuVendor, GpuKind) { // 执行语句
    let vendor = GpuVendor::from_pci_vendor(vendor_id); // 绑定变量 vendor
    if (flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0 // 条件判断
        || vendor_id == PCI_VENDOR_MICROSOFT // 执行语句
        || is_software_name(name) // 执行语句
    { // 开始代码块
        return (vendor, GpuKind::Software); // 返回结果
    } // 结束代码块
    let lower = name.to_ascii_lowercase(); // 绑定变量 lower
    let integrated_hint = [ // 绑定变量 integrated_hint
        "uhd", // 执行语句
        "iris", // 执行语句
        "hd graphics", // 执行语句
        "radeon(tm) graphics", // 执行语句
        "radeon graphics", // 执行语句
        "adreno", // 执行语句
    ] // 结束代码块
    .iter() // 调用方法 iter
    .any(|needle| lower.contains(needle)); // 调用方法 any
    let kind = match vendor { // 绑定变量 kind
        GpuVendor::Intel | GpuVendor::Amd | GpuVendor::Qualcomm => { // 匹配分支处理
            if dedicated_video_memory < INTEGRATED_VRAM_THRESHOLD || integrated_hint { // 条件判断
                GpuKind::Integrated // 执行语句
            } else { // 否则分支
                GpuKind::Discrete // 执行语句
            } // 结束代码块
        } // 结束代码块
        GpuVendor::Nvidia => GpuKind::Discrete, // 匹配分支处理
        GpuVendor::Apple | GpuVendor::Arm => GpuKind::Integrated, // 匹配分支处理
        GpuVendor::Rockchip // 执行语句
        | GpuVendor::Amlogic // 执行语句
        | GpuVendor::Broadcom // 执行语句
        | GpuVendor::Allwinner // 执行语句
        | GpuVendor::MediaTek // 执行语句
        | GpuVendor::PowerVr => GpuKind::Embedded, // 匹配分支处理
        GpuVendor::Other => GpuKind::Unknown, // 匹配分支处理
    }; // 结束代码块
    (vendor, kind) // 执行语句
} // 结束代码块

fn mark_primary(gpus: &mut [Gpu]) { // 定义函数 mark_primary
    if gpus.is_empty() { // 条件判断
        return; // 返回结果
    } // 结束代码块
    // 若已知的真实硬件 GPU 已驱动主显示器，则清除所有软件/虚拟显示适配器的主显标记。
    let has_real_primary = gpus // 绑定变量 has_real_primary
        .iter() // 调用方法 iter
        .any(|gpu| gpu.primary && gpu.is_hardware() && gpu.vendor != GpuVendor::Other); // 调用方法 any
    if has_real_primary { // 条件判断
        for gpu in gpus.iter_mut() { // 遍历循环
            if !gpu.is_hardware() { // 条件判断
                gpu.primary = false; // 赋值 gpu.primary
            } // 结束代码块
        } // 结束代码块
        return; // 返回结果
    } // 结束代码块
    // 挑选最佳候选适配器，避免虚拟显示驱动（例如位于桌面原点 0,0 的 OrayIddDriver）抢占主显地位。
    let target = gpus // 绑定变量 target
        .iter() // 调用方法 iter
        .position(|gpu| gpu.is_hardware() && gpu.vendor != GpuVendor::Other && gpu.has_display) // 调用方法 position
        .or_else(|| { // 调用方法 or_else
            gpus.iter() // 执行语句
                .position(|gpu| gpu.is_hardware() && gpu.vendor != GpuVendor::Other) // 调用方法 position
        }) // 结束代码块
        .or_else(|| { // 调用方法 or_else
            gpus.iter() // 执行语句
                .position(|gpu| gpu.primary && gpu.is_hardware()) // 调用方法 position
        }) // 结束代码块
        .or_else(|| gpus.iter().position(|gpu| gpu.is_hardware() && gpu.has_display)) // 调用方法 or_else
        .or_else(|| gpus.iter().position(Gpu::is_hardware)) // 调用方法 or_else
        .or_else(|| gpus.iter().position(|gpu| gpu.primary)) // 调用方法 or_else
        .or_else(|| gpus.iter().position(|gpu| gpu.has_display)) // 调用方法 or_else
        .unwrap_or(0); // 调用方法 unwrap_or
    for (idx, gpu) in gpus.iter_mut().enumerate() { // 遍历循环
        gpu.primary = idx == target; // 赋值 gpu.primary
    } // 结束代码块
} // 结束代码块

#[cfg(target_os = "windows")] // 条件编译属性
mod platform { // 声明子模块 platform
    use super::{classify_windows_adapter, Gpu}; // 引入模块 super::
    use std::ffi::c_void; // 引入模块 std::ffi::c_void
    use std::os::windows::ffi::OsStrExt; // 引入模块 std::os::windows::ffi::OsStrExt
    use std::ptr; // 引入模块 std::ptr

    type Hr = i32; // 定义类型别名 Hr
    const S_OK: Hr = 0; // 定义常量 S_OK

    #[repr(C)] // 指定内存布局方式
    struct Guid { // 定义结构体 Guid
        data1: u32, // 字段/参数 data1
        data2: u16, // 字段/参数 data2
        data3: u16, // 字段/参数 data3
        data4: [u8; 8], // 字段/参数 data4
    } // 结束代码块

    const IID_IDXGI_FACTORY1: Guid = Guid { // 定义常量 IID_IDXGI_FACTORY1
        data1: 0x770A_AE78, // 字段/参数 data1
        data2: 0xF26F, // 字段/参数 data2
        data3: 0x4DBA, // 字段/参数 data3
        data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87], // 字段/参数 data4
    }; // 结束代码块

    /// 对应 `DXGI_ADAPTER_DESC1`；`#[repr(C)]` 保证字段偏移与 C 定义一致（包括末尾 `Flags` 字段）。
    #[repr(C)] // 指定内存布局方式
    struct AdapterDesc1 { // 定义结构体 AdapterDesc1
        description: [u16; 128], // 字段/参数 description
        vendor_id: u32, // 字段/参数 vendor_id
        device_id: u32, // 字段/参数 device_id
        sub_sys_id: u32, // 字段/参数 sub_sys_id
        revision: u32, // 字段/参数 revision
        dedicated_video_memory: usize, // 字段/参数 dedicated_video_memory
        dedicated_system_memory: usize, // 字段/参数 dedicated_system_memory
        shared_system_memory: usize, // 字段/参数 shared_system_memory
        adapter_luid: u64, // 字段/参数 adapter_luid
        flags: u32, // 字段/参数 flags
    } // 结束代码块

    #[repr(C)] // 指定内存布局方式
    struct Rect { // 定义结构体 Rect
        left: i32, // 字段/参数 left
        top: i32, // 字段/参数 top
        right: i32, // 字段/参数 right
        bottom: i32, // 字段/参数 bottom
    } // 结束代码块

    /// 对应 `DXGI_OUTPUT_DESC`。
    #[repr(C)] // 指定内存布局方式
    struct OutputDesc { // 定义结构体 OutputDesc
        device_name: [u16; 32], // 字段/参数 device_name
        desktop_coordinates: Rect, // 字段/参数 desktop_coordinates
        attached_to_desktop: i32, // 字段/参数 attached_to_desktop
        rotation: u32, // 字段/参数 rotation
        monitor: *mut c_void, // 字段/参数 monitor
    } // 结束代码块

    #[repr(C)] // 指定内存布局方式
    struct UnknownVtbl { // 定义结构体 UnknownVtbl
        query_interface: // 执行语句
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hr, // 不安全代码块
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32, // 字段/参数 add_ref
        release: unsafe extern "system" fn(*mut c_void) -> u32, // 字段/参数 release
    } // 结束代码块

    /// `IDXGIFactory1` 虚函数表；未使用的槽位用于保持内存布局稳定。
    #[repr(C)] // 指定内存布局方式
    struct FactoryVtbl { // 定义结构体 FactoryVtbl
        unknown: UnknownVtbl, // 字段/参数 unknown
        object: [usize; 4], // 字段/参数 object
        enum_adapters: usize, // 字段/参数 enum_adapters
        make_window_association: usize, // 字段/参数 make_window_association
        get_window_association: usize, // 字段/参数 get_window_association
        create_swap_chain: usize, // 字段/参数 create_swap_chain
        create_software_adapter: usize, // 字段/参数 create_software_adapter
        enum_adapters1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hr, // 字段/参数 enum_adapters1
        is_current: usize, // 字段/参数 is_current
    } // 结束代码块

    /// `IDXGIAdapter1` 虚函数表。
    #[repr(C)] // 指定内存布局方式
    struct AdapterVtbl { // 定义结构体 AdapterVtbl
        unknown: UnknownVtbl, // 字段/参数 unknown
        object: [usize; 4], // 字段/参数 object
        enum_outputs: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hr, // 字段/参数 enum_outputs
        get_desc: usize, // 字段/参数 get_desc
        check_interface_support: usize, // 字段/参数 check_interface_support
        get_desc1: unsafe extern "system" fn(*mut c_void, *mut AdapterDesc1) -> Hr, // 字段/参数 get_desc1
    } // 结束代码块

    /// `IDXGIOutput` 虚函数表；仅调用 `GetDesc`。
    #[repr(C)] // 指定内存布局方式
    struct OutputVtbl { // 定义结构体 OutputVtbl
        unknown: UnknownVtbl, // 字段/参数 unknown
        object: [usize; 4], // 字段/参数 object
        get_desc: unsafe extern "system" fn(*mut c_void, *mut OutputDesc) -> Hr, // 字段/参数 get_desc
    } // 结束代码块

    #[link(name = "kernel32")] // 编译属性配置
    extern "system" { // 执行语句
        fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void; // 定义函数 LoadLibraryW
        fn GetProcAddress(module: *mut c_void, proc_name: *const i8) -> *mut c_void; // 定义函数 GetProcAddress
    } // 结束代码块

    /// 动态加载，避免本 crate 对 `dxgi.lib` 产生链接期依赖。
    fn load_dxgi() -> *mut c_void { // 定义函数 load_dxgi
        let name: Vec<u16> = std::ffi::OsStr::new("dxgi.dll") // 绑定变量 name
            .encode_wide() // 调用方法 encode_wide
            .chain(std::iter::once(0)) // 调用方法 chain
            .collect(); // 收集为集合
        unsafe { LoadLibraryW(name.as_ptr()) } // 不安全代码块
    } // 结束代码块

    fn create_factory(module: *mut c_void) -> Option<Factory> { // 定义函数 create_factory
        type Create = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> Hr; // 定义类型别名 Create
        let address = unsafe { GetProcAddress(module, c"CreateDXGIFactory1".as_ptr()) }; // 绑定变量 address
        if address.is_null() { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        let create: Create = unsafe { std::mem::transmute(address) }; // 绑定变量 create
        let mut factory = ptr::null_mut(); // 声明可变变量 factory
        if unsafe { create(&IID_IDXGI_FACTORY1, &mut factory) } != S_OK || factory.is_null() { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        Some(Factory(factory)) // 构造有值选项
    } // 结束代码块

    /// 在 Drop 时自动释放的 COM 接口指针。
    struct Factory(*mut c_void); // 定义结构体 Factory

    impl Drop for Factory { // 实现方法或特征
        fn drop(&mut self) { // 定义函数 drop
            if !self.0.is_null() { // 条件判断
                // SAFETY: 该指针持有 CreateDXGIFactory1 返回的一个引用计数。
                unsafe { // 不安全代码块
                    let vtbl = *(self.0 as *const *const UnknownVtbl); // 绑定变量 vtbl
                    ((*vtbl).release)(self.0); // 执行语句
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    impl Factory { // 实现方法或特征
        fn enum_adapters1(&self, index: u32) -> Option<Adapter> { // 定义函数 enum_adapters1
            // SAFETY: factory 对象拥有有效的 IDXGIFactory1 虚函数表。
            let fn_ptr = unsafe { (*(*(self.0 as *const *const FactoryVtbl))).enum_adapters1 }; // 绑定变量 fn_ptr
            let mut out = ptr::null_mut(); // 声明可变变量 out
            let hr = unsafe { fn_ptr(self.0, index, &mut out) }; // 绑定变量 hr
            if hr == S_OK && !out.is_null() { // 条件判断
                Some(Adapter(out)) // 构造有值选项
            } else { // 否则分支
                None // 空选项值
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    struct Adapter(*mut c_void); // 定义结构体 Adapter

    impl Drop for Adapter { // 实现方法或特征
        fn drop(&mut self) { // 定义函数 drop
            if !self.0.is_null() { // 条件判断
                // SAFETY: 该指针持有 EnumAdapters1 返回的一个引用计数。
                unsafe { // 不安全代码块
                    let vtbl = *(self.0 as *const *const UnknownVtbl); // 绑定变量 vtbl
                    ((*vtbl).release)(self.0); // 执行语句
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    impl Adapter { // 实现方法或特征
        fn desc1(&self) -> Option<AdapterDesc1> { // 定义函数 desc1
            // SAFETY: adapter 对象拥有有效的 IDXGIAdapter1 虚函数表，且输出指针指向完整的 AdapterDesc1。
            let fn_ptr = unsafe { (*(*(self.0 as *const *const AdapterVtbl))).get_desc1 }; // 绑定变量 fn_ptr
            let mut desc = std::mem::MaybeUninit::<AdapterDesc1>::zeroed(); // 声明可变变量 desc
            let hr = unsafe { fn_ptr(self.0, desc.as_mut_ptr()) }; // 绑定变量 hr
            (hr == S_OK).then(|| unsafe { desc.assume_init() }) // 执行语句
        } // 结束代码块

        /// 返回该适配器的 `(has_display, is_primary_display)` 状态。
        fn display_state(&self) -> (bool, bool) { // 定义函数 display_state
            // SAFETY: adapter 对象拥有有效的 IDXGIAdapter1 虚函数表。
            let enum_outputs = unsafe { (*(*(self.0 as *const *const AdapterVtbl))).enum_outputs }; // 绑定变量 enum_outputs
            let mut has_display = false; // 声明可变变量 has_display
            let mut primary = false; // 声明可变变量 primary
            for index in 0..16 { // 遍历循环
                let mut out = ptr::null_mut(); // 声明可变变量 out
                let hr = unsafe { enum_outputs(self.0, index, &mut out) }; // 绑定变量 hr
                if hr != S_OK || out.is_null() { // 条件判断
                    // DXGI_ERROR_NOT_FOUND（或任意其他失败）标志输出列表结束；继续探测只会重复报错。
                    break; // 跳出循环
                } // 结束代码块
                let output = Output(out); // 绑定变量 output
                if let Some(desc) = output.desc() { // 模式匹配条件分支
                    let attached = desc.attached_to_desktop != 0; // 绑定变量 attached
                    let width = desc.desktop_coordinates.right - desc.desktop_coordinates.left; // 绑定变量 width
                    let height = desc.desktop_coordinates.bottom - desc.desktop_coordinates.top; // 绑定变量 height
                    if attached && width > 0 && height > 0 { // 条件判断
                        has_display = true; // 赋值 has_display
                        let top_left = // 绑定变量 top_left
                            (desc.desktop_coordinates.left, desc.desktop_coordinates.top); // 执行语句
                        if top_left == (0, 0) { // 条件判断
                            primary = true; // 赋值 primary
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            (has_display, primary) // 执行语句
        } // 结束代码块
    } // 结束代码块

    struct Output(*mut c_void); // 定义结构体 Output

    impl Drop for Output { // 实现方法或特征
        fn drop(&mut self) { // 定义函数 drop
            if !self.0.is_null() { // 条件判断
                // SAFETY: 该指针持有 EnumOutputs 返回的一个引用计数。
                unsafe { // 不安全代码块
                    let vtbl = *(self.0 as *const *const UnknownVtbl); // 绑定变量 vtbl
                    ((*vtbl).release)(self.0); // 执行语句
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    impl Output { // 实现方法或特征
        fn desc(&self) -> Option<OutputDesc> { // 定义函数 desc
            // SAFETY: output 对象拥有有效的 IDXGIOutput 虚函数表，且输出指针指向完整的 OutputDesc。
            let fn_ptr = unsafe { (*(*(self.0 as *const *const OutputVtbl))).get_desc }; // 绑定变量 fn_ptr
            let mut desc = std::mem::MaybeUninit::<OutputDesc>::zeroed(); // 声明可变变量 desc
            let hr = unsafe { fn_ptr(self.0, desc.as_mut_ptr()) }; // 绑定变量 hr
            (hr == S_OK).then(|| unsafe { desc.assume_init() }) // 执行语句
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn enumerate() -> Vec<Gpu> { // 定义公开函数 enumerate
        let module = load_dxgi(); // 绑定变量 module
        if module.is_null() { // 条件判断
            return Vec::new(); // 返回结果
        } // 结束代码块
        let Some(factory) = create_factory(module) else { // 绑定变量 Some
            return Vec::new(); // 返回结果
        }; // 结束代码块
        let mut gpus = Vec::new(); // 声明可变变量 gpus
        let mut adapter_index = 0u32; // 声明可变变量 adapter_index
        while let Some(adapter) = factory.enum_adapters1(adapter_index) { // 模式匹配循环
            if let Some(desc) = adapter.desc1() { // 模式匹配条件分支
                let raw_name = String::from_utf16_lossy(&desc.description); // 绑定变量 raw_name
                let raw_name = raw_name.trim_end_matches('\0').trim().to_string(); // 绑定变量 raw_name
                let name = if raw_name.is_empty() { // 绑定变量 name
                    format!("adapter {adapter_index}") // 格式化字符串
                } else { // 否则分支
                    raw_name // 执行语句
                }; // 结束代码块
                let (vendor, kind) = classify_windows_adapter( // 解构绑定变量
                    desc.vendor_id, // 执行语句
                    &name, // 执行语句
                    desc.dedicated_video_memory, // 执行语句
                    desc.flags, // 执行语句
                ); // 执行语句
                let (has_display, primary) = adapter.display_state(); // 解构绑定变量
                gpus.push(Gpu { // 执行语句
                    vendor, // 传入或列举 vendor
                    kind, // 传入或列举 kind
                    name, // 传入或列举 name
                    index: adapter_index, // 字段/参数 index
                    has_display, // 传入或列举 has_display
                    primary, // 传入或列举 primary
                }); // 结束代码块
            } // 结束代码块
            adapter_index += 1; // 执行语句
            if adapter_index >= 64 { // 条件判断
                break; // 跳出循环
            } // 结束代码块
        } // 结束代码块
        gpus // 执行语句
    } // 结束代码块
} // 结束代码块

/// 某张显卡对应的 DRM 渲染节点，供编解码路径中的 VAAPI 设备选择使用。
#[cfg(target_os = "linux")] // 条件编译属性
pub(crate) fn render_node(card_index: u32) -> Option<std::path::PathBuf> { // 定义公开函数 render_node
    platform::render_node(card_index) // 字段/参数 platform
} // 结束代码块

#[cfg(target_os = "linux")] // 条件编译属性
mod platform { // 声明子模块 platform
    use super::{is_software_name, Gpu, GpuKind, GpuVendor}; // 引入模块 super::
    use std::path::PathBuf; // 引入模块 std::path::PathBuf

    fn read_trim(path: &str) -> Option<String> { // 定义函数 read_trim
        std::fs::read_to_string(path) // 字段/参数 std
            .ok() // 调用方法 ok
            .map(|text| text.trim().trim_end_matches('\0').to_string()) // 映射转换值
    } // 结束代码块

    fn card_pci_vendor(name: &str) -> Option<GpuVendor> { // 定义函数 card_pci_vendor
        read_trim(&format!("/sys/class/drm/{name}/device/vendor")).and_then(|raw| { // 调用 read_trim
            u32::from_str_radix(raw.trim_start_matches("0x"), 16) // 字段/参数 u32
                .ok() // 调用方法 ok
                .map(GpuVendor::from_pci_vendor) // 映射转换值
        }) // 结束代码块
    } // 结束代码块

    fn card_driver_name(name: &str) -> Option<String> { // 定义函数 card_driver_name
        std::fs::read_link(format!("/sys/class/drm/{name}/device/driver")) // 字段/参数 std
            .ok() // 调用方法 ok
            .and_then(|path| { // 映射转换值
                path.file_name() // 执行语句
                    .map(|driver| driver.to_string_lossy().into_owned()) // 映射转换值
            }) // 结束代码块
    } // 结束代码块

    fn card_name(name: &str) -> String { // 定义函数 card_name
        card_driver_name(name).unwrap_or_else(|| name.to_string()) // 调用 card_driver_name
    } // 结束代码块

    fn card_vendor_and_kind(name: &str, driver_name: &str) -> Option<(GpuVendor, GpuKind)> { // 定义函数 card_vendor_and_kind
        let modalias = read_trim(&format!("/sys/class/drm/{name}/device/modalias")) // 绑定变量 modalias
            .unwrap_or_default(); // 调用方法 unwrap_or_default
        let compatible = read_trim(&format!( // 绑定变量 compatible
            "/sys/class/drm/{name}/device/of_node/compatible" // 执行语句
        )) // 执行语句
        .unwrap_or_default(); // 调用方法 unwrap_or_default
        let combined_hint = format!("{driver_name} {modalias} {compatible}"); // 绑定变量 combined_hint
        if is_software_name(driver_name) || is_software_name(&modalias) { // 条件判断
            return Some((GpuVendor::Other, GpuKind::Software)); // 返回结果
        } // 结束代码块
        if let Some(vendor) = card_pci_vendor(name) { // 模式匹配条件分支
            let kind = match vendor { // 绑定变量 kind
                GpuVendor::Intel => GpuKind::Integrated, // 匹配分支处理
                GpuVendor::Amd | GpuVendor::Nvidia => GpuKind::Discrete, // 匹配分支处理
                GpuVendor::Apple | GpuVendor::Arm | GpuVendor::Qualcomm => GpuKind::Integrated, // 匹配分支处理
                GpuVendor::Rockchip // 执行语句
                | GpuVendor::Amlogic // 执行语句
                | GpuVendor::Broadcom // 执行语句
                | GpuVendor::Allwinner // 执行语句
                | GpuVendor::MediaTek // 执行语句
                | GpuVendor::PowerVr => GpuKind::Embedded, // 匹配分支处理
                GpuVendor::Other => GpuKind::Unknown, // 匹配分支处理
            }; // 结束代码块
            return Some((vendor, kind)); // 返回结果
        } // 结束代码块
        let hinted = GpuVendor::from_hint(&combined_hint); // 绑定变量 hinted
        if hinted != GpuVendor::Other { // 条件判断
            let kind = if hinted.is_embedded_soc() || hinted == GpuVendor::Qualcomm { // 绑定变量 kind
                GpuKind::Embedded // 执行语句
            } else { // 否则分支
                GpuKind::Integrated // 执行语句
            }; // 结束代码块
            return Some((hinted, kind)); // 返回结果
        } // 结束代码块
        // 针对非 PCI 的 ARM/电视盒子 DRM 驱动的回退识别，它们仍代表显示 GPU。
        if !driver_name.is_empty() && modalias.starts_with("platform:") { // 条件判断
            return Some((GpuVendor::Other, GpuKind::Embedded)); // 返回结果
        } // 结束代码块
        None // 空选项值
    } // 结束代码块

    fn card_connected(name: &str) -> bool { // 定义函数 card_connected
        let Ok(entries) = std::fs::read_dir(format!("/sys/class/drm/{name}")) else { // 绑定变量 Ok
            return false; // 返回结果
        }; // 结束代码块
        entries.flatten().any(|entry| { // 执行语句
            read_trim(&format!("{}/status", entry.path().display())) // 调用 read_trim
                .is_some_and(|status| status == "connected") // 调用方法 is_some_and
        }) // 结束代码块
    } // 结束代码块

    pub(crate) fn enumerate() -> Vec<Gpu> { // 定义公开函数 enumerate
        let Ok(entries) = std::fs::read_dir("/sys/class/drm") else { // 绑定变量 Ok
            return Vec::new(); // 返回结果
        }; // 结束代码块
        let mut gpus: Vec<(u32, Gpu)> = entries // 声明可变变量 gpus
            .flatten() // 调用方法 flatten
            .filter_map(|entry| { // 调用方法 filter_map
                let raw = entry.file_name().to_string_lossy().into_owned(); // 绑定变量 raw
                let suffix = raw.strip_prefix("card")?; // 绑定变量 suffix
                if !suffix.chars().all(|c| c.is_ascii_digit()) { // 条件判断
                    return None; // 返回结果
                } // 结束代码块
                let index: u32 = suffix.parse().ok()?; // 绑定变量 index
                Some((index, raw)) // 构造有值选项
            }) // 结束代码块
            .filter_map(|(index, name)| { // 调用方法 filter_map
                let driver = card_name(&name); // 绑定变量 driver
                let (vendor, kind) = card_vendor_and_kind(&name, &driver)?; // 解构绑定变量
                Some(( // 构造有值选项
                    index, // 传入或列举 index
                    Gpu { // 构造或分支 Gpu
                        vendor, // 传入或列举 vendor
                        kind, // 传入或列举 kind
                        name: driver, // 字段/参数 name
                        index, // 传入或列举 index
                        has_display: card_connected(&name), // 字段/参数 has_display
                        primary: false, // 字段/参数 primary
                    }, // 结束代码块
                )) // 执行语句
            }) // 结束代码块
            .collect(); // 收集为集合
        gpus.sort_by_key(|(index, _)| *index); // 执行语句
        gpus.into_iter().map(|(_, gpu)| gpu).collect() // 执行语句
    } // 结束代码块

    /// 指定显卡对应的渲染节点，用于 VAAPI 设备选择。
    pub(super) fn render_node(card_index: u32) -> Option<PathBuf> { // 定义公开函数 render_node
        let card_target = // 绑定变量 card_target
            std::fs::canonicalize(format!("/sys/class/drm/card{card_index}/device")).ok()?; // 字段/参数 std
        let Ok(entries) = std::fs::read_dir("/sys/class/drm") else { // 绑定变量 Ok
            return None; // 返回结果
        }; // 结束代码块
        entries // 执行语句
            .flatten() // 调用方法 flatten
            .map(|entry| entry.file_name().to_string_lossy().into_owned()) // 映射转换值
            .filter(|name| name.starts_with("renderD")) // 按条件过滤
            .filter_map(|name| { // 调用方法 filter_map
                std::fs::canonicalize(format!("/sys/class/drm/{name}/device")) // 字段/参数 std
                    .ok() // 调用方法 ok
                    .filter(|target| *target == card_target) // 按条件过滤
                    .map(|_| PathBuf::from("/dev/dri").join(name)) // 映射转换值
            }) // 结束代码块
            .min() // 调用方法 min
    } // 结束代码块
} // 结束代码块

#[cfg(target_os = "macos")] // 条件编译属性
mod platform { // 声明子模块 platform
    use super::{Gpu, GpuKind, GpuVendor}; // 引入模块 super::

    pub(crate) fn enumerate() -> Vec<Gpu> { // 定义公开函数 enumerate
        vec![Gpu { // 执行语句
            vendor: GpuVendor::Apple, // 字段/参数 vendor
            kind: GpuKind::Integrated, // 字段/参数 kind
            name: "Apple GPU (VideoToolbox)".into(), // 字段/参数 name
            index: 0, // 字段/参数 index
            has_display: true, // 字段/参数 has_display
            primary: true, // 字段/参数 primary
        }] // 执行语句
    } // 结束代码块
} // 结束代码块

#[cfg(target_os = "android")] // 条件编译属性
mod platform { // 声明子模块 platform
    use super::{Gpu, GpuKind, GpuVendor}; // 引入模块 super::

    pub(crate) fn enumerate() -> Vec<Gpu> { // 定义公开函数 enumerate
        if let Ok(model) = std::fs::read_to_string("/sys/class/kgsl/kgsl-3d0/gpu_model") { // 模式匹配条件分支
            let trimmed = model.trim(); // 绑定变量 trimmed
            if !trimmed.is_empty() { // 条件判断
                return vec![Gpu { // 返回结果
                    vendor: GpuVendor::Qualcomm, // 字段/参数 vendor
                    kind: GpuKind::Embedded, // 字段/参数 kind
                    name: trimmed.to_string(), // 字段/参数 name
                    index: 0, // 字段/参数 index
                    has_display: true, // 字段/参数 has_display
                    primary: true, // 字段/参数 primary
                }]; // 执行语句
            } // 结束代码块
        } // 结束代码块
        vec![Gpu { // 执行语句
            vendor: GpuVendor::Other, // 字段/参数 vendor
            kind: GpuKind::Embedded, // 字段/参数 kind
            name: "Android GPU (GLES / MediaCodec)".into(), // 字段/参数 name
            index: 0, // 字段/参数 index
            has_display: true, // 字段/参数 has_display
            primary: true, // 字段/参数 primary
        }] // 执行语句
    } // 结束代码块
} // 结束代码块

#[cfg(not(any( // 条件编译属性
    target_os = "windows", // 赋值 target_os
    target_os = "linux", // 赋值 target_os
    target_os = "macos", // 赋值 target_os
    target_os = "android" // 赋值 target_os
)))] // 执行语句
mod platform { // 声明子模块 platform
    use super::Gpu; // 引入模块 super::Gpu

    pub(crate) fn enumerate() -> Vec<Gpu> { // 定义公开函数 enumerate
        Vec::new() // 执行语句
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    fn gpu(vendor: GpuVendor, kind: GpuKind, index: u32, has_display: bool, primary: bool) -> Gpu { // 定义函数 gpu
        Gpu { // 构造或分支 Gpu
            vendor, // 传入或列举 vendor
            kind, // 传入或列举 kind
            name: format!("gpu {index}"), // 字段/参数 name
            index, // 传入或列举 index
            has_display, // 传入或列举 has_display
            primary, // 传入或列举 primary
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn pci_vendor_ids_map_to_known_vendors() { // 定义函数 pci_vendor_ids_map_to_known_vendors
        assert_eq!(GpuVendor::from_pci_vendor(0x1002), GpuVendor::Amd); // 断言校验结果
        assert_eq!(GpuVendor::from_pci_vendor(0x10DE), GpuVendor::Nvidia); // 断言校验结果
        assert_eq!(GpuVendor::from_pci_vendor(0x8086), GpuVendor::Intel); // 断言校验结果
        assert_eq!(GpuVendor::from_pci_vendor(0x106B), GpuVendor::Apple); // 断言校验结果
        assert_eq!(GpuVendor::from_pci_vendor(0x5143), GpuVendor::Qualcomm); // 断言校验结果
        assert_eq!(GpuVendor::from_pci_vendor(0x4D4F), GpuVendor::Qualcomm); // 断言校验结果
        assert_eq!(GpuVendor::from_pci_vendor(0x13B5), GpuVendor::Arm); // 断言校验结果
        assert_eq!(GpuVendor::from_pci_vendor(0x1234), GpuVendor::Other); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn soc_vendor_hints_cover_tv_boxes_and_mobile() { // 定义函数 soc_vendor_hints_cover_tv_boxes_and_mobile
        assert_eq!(GpuVendor::from_hint("rockchip,rk3588"), GpuVendor::Rockchip); // 断言校验结果
        assert_eq!(GpuVendor::from_hint("amlogic,meson-g12a"), GpuVendor::Amlogic); // 断言校验结果
        assert_eq!(GpuVendor::from_hint("allwinner,sun50i-h6"), GpuVendor::Allwinner); // 断言校验结果
        assert_eq!(GpuVendor::from_hint("brcm,vc4"), GpuVendor::Broadcom); // 断言校验结果
        assert_eq!(GpuVendor::from_hint("qcom,adreno"), GpuVendor::Qualcomm); // 断言校验结果
        assert_eq!(GpuVendor::from_hint("mediatek,mt8188"), GpuVendor::MediaTek); // 断言校验结果
        assert_eq!(GpuVendor::from_hint("panfrost-mali"), GpuVendor::Arm); // 断言校验结果
        assert_eq!(GpuVendor::from_hint("pvrsrvkm"), GpuVendor::PowerVr); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn windows_adapter_classification_separates_virtual_integrated_and_discrete() { // 定义函数 windows_adapter_classification_separates_virtual_integrated_and_discrete
        let (v, k) = classify_windows_adapter(0x1414, "Microsoft Basic Render Driver", 0, 2); // 解构绑定变量
        assert_eq!(k, GpuKind::Software); // 断言校验结果
        assert_eq!(v, GpuVendor::Other); // 断言校验结果

        let (_, k) = classify_windows_adapter(0x1002, "OrayIddDriver Device", 0, 0); // 解构绑定变量
        assert_eq!(k, GpuKind::Software); // 断言校验结果

        let (v, k) = classify_windows_adapter(0x1002, "Radeon RX 580 Series", 8 * 1024 * 1024 * 1024, 0); // 解构绑定变量
        assert_eq!((v, k), (GpuVendor::Amd, GpuKind::Discrete)); // 断言校验结果

        let (v, k) = classify_windows_adapter(0x8086, "Intel(R) UHD Graphics 770", 128 * 1024 * 1024, 0); // 解构绑定变量
        assert_eq!((v, k), (GpuVendor::Intel, GpuKind::Integrated)); // 断言校验结果

        let (v, k) = classify_windows_adapter(0x5143, "Qualcomm(R) Adreno(TM) X1-85", 0, 0); // 解构绑定变量
        assert_eq!((v, k), (GpuVendor::Qualcomm, GpuKind::Integrated)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn missing_primary_falls_back_to_hardware_then_display_then_first_gpu() { // 定义函数 missing_primary_falls_back_to_hardware_then_display_then_first_gpu
        let mut gpus = vec![ // 声明可变变量 gpus
            gpu(GpuVendor::Other, GpuKind::Software, 0, true, true), // 调用 gpu
            gpu(GpuVendor::Amd, GpuKind::Discrete, 1, false, false), // 调用 gpu
            gpu(GpuVendor::Other, GpuKind::Software, 2, false, false), // 调用 gpu
        ]; // 执行语句
        mark_primary(&mut gpus); // 调用 mark_primary
        assert!(!gpus[0].primary); // 断言校验结果
        assert!(gpus[1].primary); // 断言校验结果
        assert!(!gpus[2].primary); // 断言校验结果

        let mut headless = vec![gpu(GpuVendor::Amd, GpuKind::Discrete, 0, false, false)]; // 声明可变变量 headless
        mark_primary(&mut headless); // 调用 mark_primary
        assert!(headless[0].primary); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn explicit_real_hardware_primary_is_kept() { // 定义函数 explicit_real_hardware_primary_is_kept
        let mut gpus = vec![ // 声明可变变量 gpus
            gpu(GpuVendor::Other, GpuKind::Software, 0, true, true), // 调用 gpu
            gpu(GpuVendor::Amd, GpuKind::Discrete, 1, true, true), // 调用 gpu
        ]; // 执行语句
        mark_primary(&mut gpus); // 调用 mark_primary
        assert!(!gpus[0].primary); // 断言校验结果
        assert!(gpus[1].primary); // 断言校验结果
    } // 结束代码块
} // 结束代码块
