//! 跨平台 GPU 枚举与厂商识别（对应 Java 工程中的 `infrastructure.video` 层）。
//!
//! 供客户端与被控端视频路径共享的 GPU 枚举模块。
//! 该列表驱动硬件编解码器自适应：按实际存在的 GPU 顺序探测后端，
//! 并通过适配器专属选项让 FFmpeg 指向驱动主显示器的 GPU。

/// 用于分类显示适配器的 PCI 厂商标识。
const PCI_VENDOR_AMD: u32 = 0x1002;
const PCI_VENDOR_NVIDIA: u32 = 0x10DE;
const PCI_VENDOR_INTEL: u32 = 0x8086;
const PCI_VENDOR_APPLE: u32 = 0x106B;
const PCI_VENDOR_QUALCOMM_PCI: u32 = 0x5143;
const PCI_VENDOR_QUALCOMM_ACPI: u32 = 0x4D4F;
const PCI_VENDOR_ARM: u32 = 0x13B5;
const PCI_VENDOR_MICROSOFT: u32 = 0x1414;
const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 0x2;
const INTEGRATED_VRAM_THRESHOLD: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuVendor {
    Amd,
    Nvidia,
    Intel,
    Apple,
    Qualcomm,
    Arm,
    Rockchip,
    Amlogic,
    Broadcom,
    Allwinner,
    MediaTek,
    PowerVr,
    Other,
}

impl GpuVendor {
    pub fn from_pci_vendor(id: u32) -> Self {
        match id {
            PCI_VENDOR_AMD => Self::Amd,
            PCI_VENDOR_NVIDIA => Self::Nvidia,
            PCI_VENDOR_INTEL => Self::Intel,
            PCI_VENDOR_APPLE => Self::Apple,
            PCI_VENDOR_QUALCOMM_PCI | PCI_VENDOR_QUALCOMM_ACPI => Self::Qualcomm,
            PCI_VENDOR_ARM => Self::Arm,
            _ => Self::Other,
        }
    }

    pub fn from_hint(raw: &str) -> Self {
        let lower = raw.to_ascii_lowercase();
        if lower.contains("rockchip") || lower.contains("rkvdec") || lower.contains("rkvenc") {
            Self::Rockchip
        } else if lower.contains("amlogic") || lower.contains("meson") {
            Self::Amlogic
        } else if lower.contains("allwinner") || lower.contains("sun4i") || lower.contains("sunxi") || lower.contains("cedrus") {
            Self::Allwinner
        } else if lower.contains("broadcom") || lower.contains("vc4") || lower.contains("v3d") || lower.contains("bcm") {
            Self::Broadcom
        } else if lower.contains("qualcomm") || lower.contains("adreno") || lower.contains("msm") || lower.contains("qcom") {
            Self::Qualcomm
        } else if lower.contains("mediatek") || lower.contains("mtk") {
            Self::MediaTek
        } else if lower.contains("mali") || lower.contains("panfrost") || lower.contains("panthor") || lower.contains("lima") {
            Self::Arm
        } else if lower.contains("powervr") || lower.contains("pvrsrvkm") || lower.contains("pvr") {
            Self::PowerVr
        } else if lower.contains("amd") || lower.contains("radeon") || lower.contains("amdgpu") {
            Self::Amd
        } else if lower.contains("nvidia") || lower.contains("geforce") || lower.contains("quadro") || lower.contains("nouveau") {
            Self::Nvidia
        } else if lower.contains("intel") || lower.contains("i915") || lower.contains("xe") {
            Self::Intel
        } else if lower.contains("apple") {
            Self::Apple
        } else {
            Self::Other
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Amd => "AMD",
            Self::Nvidia => "NVIDIA",
            Self::Intel => "Intel",
            Self::Apple => "Apple",
            Self::Qualcomm => "Qualcomm",
            Self::Arm => "ARM",
            Self::Rockchip => "Rockchip",
            Self::Amlogic => "Amlogic",
            Self::Broadcom => "Broadcom",
            Self::Allwinner => "Allwinner",
            Self::MediaTek => "MediaTek",
            Self::PowerVr => "PowerVR",
            Self::Other => "Other",
        }
    }

    pub fn is_embedded_soc(self) -> bool {
        matches!(
            self,
            Self::Rockchip
                | Self::Amlogic
                | Self::Broadcom
                | Self::Allwinner
                | Self::MediaTek
                | Self::Arm
                | Self::PowerVr
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuKind {
    Discrete,
    Integrated,
    Embedded,
    Software,
    Unknown,
}

impl GpuKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Discrete => "discrete",
            Self::Integrated => "integrated",
            Self::Embedded => "embedded",
            Self::Software => "software",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    pub vendor: GpuVendor,
    pub kind: GpuKind,
    pub name: String,
    /// 按平台顺序排列的适配器编号（DXGI 适配器索引或 DRM 卡号）；硬件后端据此显式选择设备。
    pub index: u32,
    /// 已连接显示器（或平台无法判断且该 GPU 为唯一设备）。
    pub has_display: bool,
    /// 该适配器驱动桌面主显示器。
    pub primary: bool,
}

impl Gpu {
    pub fn is_hardware(&self) -> bool {
        !matches!(self.kind, GpuKind::Software)
    }
}

impl std::fmt::Display for Gpu {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut flags = vec![self.kind.name()];
        if self.has_display {
            flags.push("display");
        }
        if self.primary {
            flags.push("primary");
        }
        write!(
            formatter,
            "{} {} (adapter {}, {})",
            self.vendor.name(),
            self.name,
            self.index,
            flags.join(", "),
        )
    }
}

/// 枚举本机 GPU。列表按平台顺序排列并标注显示器连接状态，同时标记桌面主 GPU。
pub(crate) fn enumerate() -> Vec<Gpu> {
    let mut gpus = platform::enumerate();
    mark_primary(&mut gpus);
    gpus
}

fn is_software_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "basic render",
        "basic display",
        "microsoft basic",
        "基本显示",
        "idd",
        "virtual",
        "indirect display",
        "llvmpipe",
        "vgem",
        "vkms",
        "simpledrm",
        "swiftshader",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

#[cfg(any(target_os = "windows", test))]
fn classify_windows_adapter(
    vendor_id: u32,
    name: &str,
    dedicated_video_memory: usize,
    flags: u32,
) -> (GpuVendor, GpuKind) {
    let vendor = GpuVendor::from_pci_vendor(vendor_id);
    if (flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0
        || vendor_id == PCI_VENDOR_MICROSOFT
        || is_software_name(name)
    {
        return (vendor, GpuKind::Software);
    }
    let lower = name.to_ascii_lowercase();
    let integrated_hint = [
        "uhd",
        "iris",
        "hd graphics",
        "radeon(tm) graphics",
        "radeon graphics",
        "adreno",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    let kind = match vendor {
        GpuVendor::Intel | GpuVendor::Amd | GpuVendor::Qualcomm => {
            if dedicated_video_memory < INTEGRATED_VRAM_THRESHOLD || integrated_hint {
                GpuKind::Integrated
            } else {
                GpuKind::Discrete
            }
        }
        GpuVendor::Nvidia => GpuKind::Discrete,
        GpuVendor::Apple | GpuVendor::Arm => GpuKind::Integrated,
        GpuVendor::Rockchip
        | GpuVendor::Amlogic
        | GpuVendor::Broadcom
        | GpuVendor::Allwinner
        | GpuVendor::MediaTek
        | GpuVendor::PowerVr => GpuKind::Embedded,
        GpuVendor::Other => GpuKind::Unknown,
    };
    (vendor, kind)
}

fn mark_primary(gpus: &mut [Gpu]) {
    if gpus.is_empty() {
        return;
    }
    // 若已知的真实硬件 GPU 已驱动主显示器，则清除所有软件/虚拟显示适配器的主显标记。
    let has_real_primary = gpus
        .iter()
        .any(|gpu| gpu.primary && gpu.is_hardware() && gpu.vendor != GpuVendor::Other);
    if has_real_primary {
        for gpu in gpus.iter_mut() {
            if !gpu.is_hardware() {
                gpu.primary = false;
            }
        }
        return;
    }
    // 挑选最佳候选适配器，避免虚拟显示驱动（例如位于桌面原点 0,0 的 OrayIddDriver）抢占主显地位。
    let target = gpus
        .iter()
        .position(|gpu| gpu.is_hardware() && gpu.vendor != GpuVendor::Other && gpu.has_display)
        .or_else(|| {
            gpus.iter()
                .position(|gpu| gpu.is_hardware() && gpu.vendor != GpuVendor::Other)
        })
        .or_else(|| {
            gpus.iter()
                .position(|gpu| gpu.primary && gpu.is_hardware())
        })
        .or_else(|| gpus.iter().position(|gpu| gpu.is_hardware() && gpu.has_display))
        .or_else(|| gpus.iter().position(Gpu::is_hardware))
        .or_else(|| gpus.iter().position(|gpu| gpu.primary))
        .or_else(|| gpus.iter().position(|gpu| gpu.has_display))
        .unwrap_or(0);
    for (idx, gpu) in gpus.iter_mut().enumerate() {
        gpu.primary = idx == target;
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{classify_windows_adapter, Gpu};
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    type Hr = i32;
    const S_OK: Hr = 0;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const IID_IDXGI_FACTORY1: Guid = Guid {
        data1: 0x770A_AE78,
        data2: 0xF26F,
        data3: 0x4DBA,
        data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
    };

    /// 对应 `DXGI_ADAPTER_DESC1`；`#[repr(C)]` 保证字段偏移与 C 定义一致（包括末尾 `Flags` 字段）。
    #[repr(C)]
    struct AdapterDesc1 {
        description: [u16; 128],
        vendor_id: u32,
        device_id: u32,
        sub_sys_id: u32,
        revision: u32,
        dedicated_video_memory: usize,
        dedicated_system_memory: usize,
        shared_system_memory: usize,
        adapter_luid: u64,
        flags: u32,
    }

    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    /// 对应 `DXGI_OUTPUT_DESC`。
    #[repr(C)]
    struct OutputDesc {
        device_name: [u16; 32],
        desktop_coordinates: Rect,
        attached_to_desktop: i32,
        rotation: u32,
        monitor: *mut c_void,
    }

    #[repr(C)]
    struct UnknownVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hr,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    /// `IDXGIFactory1` 虚函数表；未使用的槽位用于保持内存布局稳定。
    #[repr(C)]
    struct FactoryVtbl {
        unknown: UnknownVtbl,
        object: [usize; 4],
        enum_adapters: usize,
        make_window_association: usize,
        get_window_association: usize,
        create_swap_chain: usize,
        create_software_adapter: usize,
        enum_adapters1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hr,
        is_current: usize,
    }

    /// `IDXGIAdapter1` 虚函数表。
    #[repr(C)]
    struct AdapterVtbl {
        unknown: UnknownVtbl,
        object: [usize; 4],
        enum_outputs: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hr,
        get_desc: usize,
        check_interface_support: usize,
        get_desc1: unsafe extern "system" fn(*mut c_void, *mut AdapterDesc1) -> Hr,
    }

    /// `IDXGIOutput` 虚函数表；仅调用 `GetDesc`。
    #[repr(C)]
    struct OutputVtbl {
        unknown: UnknownVtbl,
        object: [usize; 4],
        get_desc: unsafe extern "system" fn(*mut c_void, *mut OutputDesc) -> Hr,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, proc_name: *const i8) -> *mut c_void;
    }

    /// 动态加载，避免本 crate 对 `dxgi.lib` 产生链接期依赖。
    fn load_dxgi() -> *mut c_void {
        let name: Vec<u16> = std::ffi::OsStr::new("dxgi.dll")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe { LoadLibraryW(name.as_ptr()) }
    }

    fn create_factory(module: *mut c_void) -> Option<Factory> {
        type Create = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> Hr;
        let address = unsafe { GetProcAddress(module, c"CreateDXGIFactory1".as_ptr()) };
        if address.is_null() {
            return None;
        }
        let create: Create = unsafe { std::mem::transmute(address) };
        let mut factory = ptr::null_mut();
        if unsafe { create(&IID_IDXGI_FACTORY1, &mut factory) } != S_OK || factory.is_null() {
            return None;
        }
        Some(Factory(factory))
    }

    /// 在 Drop 时自动释放的 COM 接口指针。
    struct Factory(*mut c_void);

    impl Drop for Factory {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: 该指针持有 CreateDXGIFactory1 返回的一个引用计数。
                unsafe {
                    let vtbl = *(self.0 as *const *const UnknownVtbl);
                    ((*vtbl).release)(self.0);
                }
            }
        }
    }

    impl Factory {
        fn enum_adapters1(&self, index: u32) -> Option<Adapter> {
            // SAFETY: factory 对象拥有有效的 IDXGIFactory1 虚函数表。
            let fn_ptr = unsafe { (*(*(self.0 as *const *const FactoryVtbl))).enum_adapters1 };
            let mut out = ptr::null_mut();
            let hr = unsafe { fn_ptr(self.0, index, &mut out) };
            if hr == S_OK && !out.is_null() {
                Some(Adapter(out))
            } else {
                None
            }
        }
    }

    struct Adapter(*mut c_void);

    impl Drop for Adapter {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: 该指针持有 EnumAdapters1 返回的一个引用计数。
                unsafe {
                    let vtbl = *(self.0 as *const *const UnknownVtbl);
                    ((*vtbl).release)(self.0);
                }
            }
        }
    }

    impl Adapter {
        fn desc1(&self) -> Option<AdapterDesc1> {
            // SAFETY: adapter 对象拥有有效的 IDXGIAdapter1 虚函数表，且输出指针指向完整的 AdapterDesc1。
            let fn_ptr = unsafe { (*(*(self.0 as *const *const AdapterVtbl))).get_desc1 };
            let mut desc = std::mem::MaybeUninit::<AdapterDesc1>::zeroed();
            let hr = unsafe { fn_ptr(self.0, desc.as_mut_ptr()) };
            (hr == S_OK).then(|| unsafe { desc.assume_init() })
        }

        /// 返回该适配器的 `(has_display, is_primary_display)` 状态。
        fn display_state(&self) -> (bool, bool) {
            // SAFETY: adapter 对象拥有有效的 IDXGIAdapter1 虚函数表。
            let enum_outputs = unsafe { (*(*(self.0 as *const *const AdapterVtbl))).enum_outputs };
            let mut has_display = false;
            let mut primary = false;
            for index in 0..16 {
                let mut out = ptr::null_mut();
                let hr = unsafe { enum_outputs(self.0, index, &mut out) };
                if hr != S_OK || out.is_null() {
                    // DXGI_ERROR_NOT_FOUND（或任意其他失败）标志输出列表结束；继续探测只会重复报错。
                    break;
                }
                let output = Output(out);
                if let Some(desc) = output.desc() {
                    let attached = desc.attached_to_desktop != 0;
                    let width = desc.desktop_coordinates.right - desc.desktop_coordinates.left;
                    let height = desc.desktop_coordinates.bottom - desc.desktop_coordinates.top;
                    if attached && width > 0 && height > 0 {
                        has_display = true;
                        let top_left =
                            (desc.desktop_coordinates.left, desc.desktop_coordinates.top);
                        if top_left == (0, 0) {
                            primary = true;
                        }
                    }
                }
            }
            (has_display, primary)
        }
    }

    struct Output(*mut c_void);

    impl Drop for Output {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: 该指针持有 EnumOutputs 返回的一个引用计数。
                unsafe {
                    let vtbl = *(self.0 as *const *const UnknownVtbl);
                    ((*vtbl).release)(self.0);
                }
            }
        }
    }

    impl Output {
        fn desc(&self) -> Option<OutputDesc> {
            // SAFETY: output 对象拥有有效的 IDXGIOutput 虚函数表，且输出指针指向完整的 OutputDesc。
            let fn_ptr = unsafe { (*(*(self.0 as *const *const OutputVtbl))).get_desc };
            let mut desc = std::mem::MaybeUninit::<OutputDesc>::zeroed();
            let hr = unsafe { fn_ptr(self.0, desc.as_mut_ptr()) };
            (hr == S_OK).then(|| unsafe { desc.assume_init() })
        }
    }

    pub(crate) fn enumerate() -> Vec<Gpu> {
        let module = load_dxgi();
        if module.is_null() {
            return Vec::new();
        }
        let Some(factory) = create_factory(module) else {
            return Vec::new();
        };
        let mut gpus = Vec::new();
        let mut adapter_index = 0u32;
        while let Some(adapter) = factory.enum_adapters1(adapter_index) {
            if let Some(desc) = adapter.desc1() {
                let raw_name = String::from_utf16_lossy(&desc.description);
                let raw_name = raw_name.trim_end_matches('\0').trim().to_string();
                let name = if raw_name.is_empty() {
                    format!("adapter {adapter_index}")
                } else {
                    raw_name
                };
                let (vendor, kind) = classify_windows_adapter(
                    desc.vendor_id,
                    &name,
                    desc.dedicated_video_memory,
                    desc.flags,
                );
                let (has_display, primary) = adapter.display_state();
                gpus.push(Gpu {
                    vendor,
                    kind,
                    name,
                    index: adapter_index,
                    has_display,
                    primary,
                });
            }
            adapter_index += 1;
            if adapter_index >= 64 {
                break;
            }
        }
        gpus
    }
}

/// 某张显卡对应的 DRM 渲染节点，供编解码路径中的 VAAPI 设备选择使用。
#[cfg(target_os = "linux")]
pub(super) fn render_node(card_index: u32) -> Option<std::path::PathBuf> {
    platform::render_node(card_index)
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{is_software_name, Gpu, GpuKind, GpuVendor};
    use std::path::PathBuf;

    fn read_trim(path: &str) -> Option<String> {
        std::fs::read_to_string(path)
            .ok()
            .map(|text| text.trim().trim_end_matches('\0').to_string())
    }

    fn card_pci_vendor(name: &str) -> Option<GpuVendor> {
        read_trim(&format!("/sys/class/drm/{name}/device/vendor")).and_then(|raw| {
            u32::from_str_radix(raw.trim_start_matches("0x"), 16)
                .ok()
                .map(GpuVendor::from_pci_vendor)
        })
    }

    fn card_driver_name(name: &str) -> Option<String> {
        std::fs::read_link(format!("/sys/class/drm/{name}/device/driver"))
            .ok()
            .and_then(|path| {
                path.file_name()
                    .map(|driver| driver.to_string_lossy().into_owned())
            })
    }

    fn card_name(name: &str) -> String {
        card_driver_name(name).unwrap_or_else(|| name.to_string())
    }

    fn card_vendor_and_kind(name: &str, driver_name: &str) -> Option<(GpuVendor, GpuKind)> {
        let modalias = read_trim(&format!("/sys/class/drm/{name}/device/modalias"))
            .unwrap_or_default();
        let compatible = read_trim(&format!(
            "/sys/class/drm/{name}/device/of_node/compatible"
        ))
        .unwrap_or_default();
        let combined_hint = format!("{driver_name} {modalias} {compatible}");
        if is_software_name(driver_name) || is_software_name(&modalias) {
            return Some((GpuVendor::Other, GpuKind::Software));
        }
        if let Some(vendor) = card_pci_vendor(name) {
            let kind = match vendor {
                GpuVendor::Intel => GpuKind::Integrated,
                GpuVendor::Amd | GpuVendor::Nvidia => GpuKind::Discrete,
                GpuVendor::Apple | GpuVendor::Arm | GpuVendor::Qualcomm => GpuKind::Integrated,
                GpuVendor::Rockchip
                | GpuVendor::Amlogic
                | GpuVendor::Broadcom
                | GpuVendor::Allwinner
                | GpuVendor::MediaTek
                | GpuVendor::PowerVr => GpuKind::Embedded,
                GpuVendor::Other => GpuKind::Unknown,
            };
            return Some((vendor, kind));
        }
        let hinted = GpuVendor::from_hint(&combined_hint);
        if hinted != GpuVendor::Other {
            let kind = if hinted.is_embedded_soc() || hinted == GpuVendor::Qualcomm {
                GpuKind::Embedded
            } else {
                GpuKind::Integrated
            };
            return Some((hinted, kind));
        }
        // 针对非 PCI 的 ARM/电视盒子 DRM 驱动的回退识别，它们仍代表显示 GPU。
        if !driver_name.is_empty() && modalias.starts_with("platform:") {
            return Some((GpuVendor::Other, GpuKind::Embedded));
        }
        None
    }

    fn card_connected(name: &str) -> bool {
        let Ok(entries) = std::fs::read_dir(format!("/sys/class/drm/{name}")) else {
            return false;
        };
        entries.flatten().any(|entry| {
            read_trim(&format!("{}/status", entry.path().display()))
                .is_some_and(|status| status == "connected")
        })
    }

    pub(crate) fn enumerate() -> Vec<Gpu> {
        let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
            return Vec::new();
        };
        let mut gpus: Vec<(u32, Gpu)> = entries
            .flatten()
            .filter_map(|entry| {
                let raw = entry.file_name().to_string_lossy().into_owned();
                let suffix = raw.strip_prefix("card")?;
                if !suffix.chars().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                let index: u32 = suffix.parse().ok()?;
                Some((index, raw))
            })
            .filter_map(|(index, name)| {
                let driver = card_name(&name);
                let (vendor, kind) = card_vendor_and_kind(&name, &driver)?;
                Some((
                    index,
                    Gpu {
                        vendor,
                        kind,
                        name: driver,
                        index,
                        has_display: card_connected(&name),
                        primary: false,
                    },
                ))
            })
            .collect();
        gpus.sort_by_key(|(index, _)| *index);
        gpus.into_iter().map(|(_, gpu)| gpu).collect()
    }

    /// 指定显卡对应的渲染节点，用于 VAAPI 设备选择。
    pub(super) fn render_node(card_index: u32) -> Option<PathBuf> {
        let card_target =
            std::fs::canonicalize(format!("/sys/class/drm/card{card_index}/device")).ok()?;
        let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
            return None;
        };
        entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("renderD"))
            .filter_map(|name| {
                std::fs::canonicalize(format!("/sys/class/drm/{name}/device"))
                    .ok()
                    .filter(|target| *target == card_target)
                    .map(|_| PathBuf::from("/dev/dri").join(name))
            })
            .min()
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{Gpu, GpuKind, GpuVendor};

    pub(crate) fn enumerate() -> Vec<Gpu> {
        vec![Gpu {
            vendor: GpuVendor::Apple,
            kind: GpuKind::Integrated,
            name: "Apple GPU (VideoToolbox)".into(),
            index: 0,
            has_display: true,
            primary: true,
        }]
    }
}

#[cfg(target_os = "android")]
mod platform {
    use super::{Gpu, GpuKind, GpuVendor};

    pub(crate) fn enumerate() -> Vec<Gpu> {
        if let Ok(model) = std::fs::read_to_string("/sys/class/kgsl/kgsl-3d0/gpu_model") {
            let trimmed = model.trim();
            if !trimmed.is_empty() {
                return vec![Gpu {
                    vendor: GpuVendor::Qualcomm,
                    kind: GpuKind::Embedded,
                    name: trimmed.to_string(),
                    index: 0,
                    has_display: true,
                    primary: true,
                }];
            }
        }
        vec![Gpu {
            vendor: GpuVendor::Other,
            kind: GpuKind::Embedded,
            name: "Android GPU (GLES / MediaCodec)".into(),
            index: 0,
            has_display: true,
            primary: true,
        }]
    }
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "android"
)))]
mod platform {
    use super::Gpu;

    pub(crate) fn enumerate() -> Vec<Gpu> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(vendor: GpuVendor, kind: GpuKind, index: u32, has_display: bool, primary: bool) -> Gpu {
        Gpu {
            vendor,
            kind,
            name: format!("gpu {index}"),
            index,
            has_display,
            primary,
        }
    }

    #[test]
    fn pci_vendor_ids_map_to_known_vendors() {
        assert_eq!(GpuVendor::from_pci_vendor(0x1002), GpuVendor::Amd);
        assert_eq!(GpuVendor::from_pci_vendor(0x10DE), GpuVendor::Nvidia);
        assert_eq!(GpuVendor::from_pci_vendor(0x8086), GpuVendor::Intel);
        assert_eq!(GpuVendor::from_pci_vendor(0x106B), GpuVendor::Apple);
        assert_eq!(GpuVendor::from_pci_vendor(0x5143), GpuVendor::Qualcomm);
        assert_eq!(GpuVendor::from_pci_vendor(0x4D4F), GpuVendor::Qualcomm);
        assert_eq!(GpuVendor::from_pci_vendor(0x13B5), GpuVendor::Arm);
        assert_eq!(GpuVendor::from_pci_vendor(0x1234), GpuVendor::Other);
    }

    #[test]
    fn soc_vendor_hints_cover_tv_boxes_and_mobile() {
        assert_eq!(GpuVendor::from_hint("rockchip,rk3588"), GpuVendor::Rockchip);
        assert_eq!(GpuVendor::from_hint("amlogic,meson-g12a"), GpuVendor::Amlogic);
        assert_eq!(GpuVendor::from_hint("allwinner,sun50i-h6"), GpuVendor::Allwinner);
        assert_eq!(GpuVendor::from_hint("brcm,vc4"), GpuVendor::Broadcom);
        assert_eq!(GpuVendor::from_hint("qcom,adreno"), GpuVendor::Qualcomm);
        assert_eq!(GpuVendor::from_hint("mediatek,mt8188"), GpuVendor::MediaTek);
        assert_eq!(GpuVendor::from_hint("panfrost-mali"), GpuVendor::Arm);
        assert_eq!(GpuVendor::from_hint("pvrsrvkm"), GpuVendor::PowerVr);
    }

    #[test]
    fn windows_adapter_classification_separates_virtual_integrated_and_discrete() {
        let (v, k) = classify_windows_adapter(0x1414, "Microsoft Basic Render Driver", 0, 2);
        assert_eq!(k, GpuKind::Software);
        assert_eq!(v, GpuVendor::Other);

        let (_, k) = classify_windows_adapter(0x1002, "OrayIddDriver Device", 0, 0);
        assert_eq!(k, GpuKind::Software);

        let (v, k) = classify_windows_adapter(0x1002, "Radeon RX 580 Series", 8 * 1024 * 1024 * 1024, 0);
        assert_eq!((v, k), (GpuVendor::Amd, GpuKind::Discrete));

        let (v, k) = classify_windows_adapter(0x8086, "Intel(R) UHD Graphics 770", 128 * 1024 * 1024, 0);
        assert_eq!((v, k), (GpuVendor::Intel, GpuKind::Integrated));

        let (v, k) = classify_windows_adapter(0x5143, "Qualcomm(R) Adreno(TM) X1-85", 0, 0);
        assert_eq!((v, k), (GpuVendor::Qualcomm, GpuKind::Integrated));
    }

    #[test]
    fn missing_primary_falls_back_to_hardware_then_display_then_first_gpu() {
        let mut gpus = vec![
            gpu(GpuVendor::Other, GpuKind::Software, 0, true, true),
            gpu(GpuVendor::Amd, GpuKind::Discrete, 1, false, false),
            gpu(GpuVendor::Other, GpuKind::Software, 2, false, false),
        ];
        mark_primary(&mut gpus);
        assert!(!gpus[0].primary);
        assert!(gpus[1].primary);
        assert!(!gpus[2].primary);

        let mut headless = vec![gpu(GpuVendor::Amd, GpuKind::Discrete, 0, false, false)];
        mark_primary(&mut headless);
        assert!(headless[0].primary);
    }

    #[test]
    fn explicit_real_hardware_primary_is_kept() {
        let mut gpus = vec![
            gpu(GpuVendor::Other, GpuKind::Software, 0, true, true),
            gpu(GpuVendor::Amd, GpuKind::Discrete, 1, true, true),
        ];
        mark_primary(&mut gpus);
        assert!(!gpus[0].primary);
        assert!(gpus[1].primary);
    }
}
