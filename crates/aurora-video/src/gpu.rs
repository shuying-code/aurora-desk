//! GPU enumeration shared by the client and host video paths.
//!
//! The list drives hardware encoder/decoder adaptation: backends are probed
//! in the order of the GPUs actually present, and adapter-specific options
//! point FFmpeg at the GPU that owns the primary display.

/// PCI vendor identifiers used to classify adapters.
const PCI_VENDOR_AMD: u32 = 0x1002;
const PCI_VENDOR_NVIDIA: u32 = 0x10DE;
const PCI_VENDOR_INTEL: u32 = 0x8086;
const PCI_VENDOR_APPLE: u32 = 0x106B;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuVendor {
    Amd,
    Nvidia,
    Intel,
    Apple,
    Other,
}

impl GpuVendor {
    pub fn from_pci_vendor(id: u32) -> Self {
        match id {
            PCI_VENDOR_AMD => Self::Amd,
            PCI_VENDOR_NVIDIA => Self::Nvidia,
            PCI_VENDOR_INTEL => Self::Intel,
            PCI_VENDOR_APPLE => Self::Apple,
            _ => Self::Other,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Amd => "AMD",
            Self::Nvidia => "NVIDIA",
            Self::Intel => "Intel",
            Self::Apple => "Apple",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    pub vendor: GpuVendor,
    pub name: String,
    /// Adapter number in the platform order (DXGI adapter index or DRM card
    /// number). Hardware backends use it for explicit device selection.
    pub index: u32,
    /// A display is attached (or the platform cannot tell and the GPU is the
    /// only one).
    pub has_display: bool,
    /// This adapter drives the primary desktop display.
    pub primary: bool,
}

impl std::fmt::Display for Gpu {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut flags = Vec::new();
        if self.has_display {
            flags.push("display");
        }
        if self.primary {
            flags.push("primary");
        }
        write!(
            formatter,
            "{} {} (adapter {}{}{})",
            self.vendor.name(),
            self.name,
            self.index,
            if flags.is_empty() { "" } else { ", " },
            flags.join(", "),
        )
    }
}

/// Enumerate the GPUs on this machine. The list is platform ordered and
/// annotated with display attachment; the primary desktop GPU is marked.
pub(super) fn enumerate() -> Vec<Gpu> {
    let mut gpus = platform::enumerate();
    mark_primary(&mut gpus);
    gpus
}

fn mark_primary(gpus: &mut [Gpu]) {
    if gpus.iter().any(|gpu| gpu.primary) {
        return;
    }
    let target = gpus.iter().position(|gpu| gpu.has_display).unwrap_or(0);
    if let Some(first) = gpus.get_mut(target) {
        first.primary = true;
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{Gpu, GpuVendor};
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

    /// Mirrors `DXGI_ADAPTER_DESC1`; `#[repr(C)]` keeps the field offsets
    /// identical to the C definition.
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
    }

    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    /// Mirrors `DXGI_OUTPUT_DESC`.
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

    /// `IDXGIFactory1` virtual table; unused slots keep the layout stable.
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

    /// `IDXGIAdapter1` virtual table.
    #[repr(C)]
    struct AdapterVtbl {
        unknown: UnknownVtbl,
        object: [usize; 4],
        enum_outputs: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hr,
        get_desc: usize,
        check_interface_support: usize,
        get_desc1: unsafe extern "system" fn(*mut c_void, *mut AdapterDesc1) -> Hr,
    }

    /// `IDXGIOutput` virtual table; only `GetDesc` is called.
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

    /// Loaded dynamically so the crate never has a link-time dependency on
    /// `dxgi.lib`.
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

    /// A COM interface pointer released on drop.
    struct Factory(*mut c_void);

    impl Drop for Factory {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the pointer holds one reference from CreateDXGIFactory1.
                unsafe {
                    let vtbl = *(self.0 as *const *const UnknownVtbl);
                    ((*vtbl).release)(self.0);
                }
            }
        }
    }

    impl Factory {
        fn enum_adapters1(&self, index: u32) -> Option<Adapter> {
            // SAFETY: the factory object owns a valid IDXGIFactory1 vtable.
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
                // SAFETY: the pointer holds one reference from EnumAdapters1.
                unsafe {
                    let vtbl = *(self.0 as *const *const UnknownVtbl);
                    ((*vtbl).release)(self.0);
                }
            }
        }
    }

    impl Adapter {
        fn desc1(&self) -> Option<AdapterDesc1> {
            // SAFETY: the adapter object owns a valid IDXGIAdapter1 vtable and
            // the out pointer points to one full AdapterDesc1.
            let fn_ptr = unsafe { (*(*(self.0 as *const *const AdapterVtbl))).get_desc1 };
            let mut desc = std::mem::MaybeUninit::<AdapterDesc1>::zeroed();
            let hr = unsafe { fn_ptr(self.0, desc.as_mut_ptr()) };
            (hr == S_OK).then(|| unsafe { desc.assume_init() })
        }

        /// Returns `(has_display, is_primary_display)` for this adapter.
        fn display_state(&self) -> (bool, bool) {
            // SAFETY: the adapter object owns a valid IDXGIAdapter1 vtable.
            let enum_outputs = unsafe { (*(*(self.0 as *const *const AdapterVtbl))).enum_outputs };
            let mut has_display = false;
            let mut primary = false;
            for index in 0..16 {
                let mut out = ptr::null_mut();
                let hr = unsafe { enum_outputs(self.0, index, &mut out) };
                if hr != S_OK || out.is_null() {
                    // DXGI_ERROR_NOT_FOUND (or any other failure) ends the list;
                    // probing further outputs would only repeat the error.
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
                // SAFETY: the pointer holds one reference from EnumOutputs.
                unsafe {
                    let vtbl = *(self.0 as *const *const UnknownVtbl);
                    ((*vtbl).release)(self.0);
                }
            }
        }
    }

    impl Output {
        fn desc(&self) -> Option<OutputDesc> {
            // SAFETY: the output object owns a valid IDXGIOutput vtable and the
            // out pointer points to one full OutputDesc.
            let fn_ptr = unsafe { (*(*(self.0 as *const *const OutputVtbl))).get_desc };
            let mut desc = std::mem::MaybeUninit::<OutputDesc>::zeroed();
            let hr = unsafe { fn_ptr(self.0, desc.as_mut_ptr()) };
            (hr == S_OK).then(|| unsafe { desc.assume_init() })
        }
    }

    pub(super) fn enumerate() -> Vec<Gpu> {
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
                let name = String::from_utf16_lossy(&desc.description);
                let name = name.trim_end_matches('\0').trim().to_string();
                let vendor = GpuVendor::from_pci_vendor(desc.vendor_id);
                let (has_display, primary) = adapter.display_state();
                gpus.push(Gpu {
                    vendor,
                    name: if name.is_empty() {
                        format!("adapter {adapter_index}")
                    } else {
                        name
                    },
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

/// DRM render node belonging to a card, used by the VAAPI device selection
/// in the encoder and decoder paths.
#[cfg(target_os = "linux")]
pub(super) fn render_node(card_index: u32) -> Option<std::path::PathBuf> {
    platform::render_node(card_index)
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{Gpu, GpuVendor};
    use std::path::PathBuf;

    fn read_trim(path: &str) -> Option<String> {
        std::fs::read_to_string(path)
            .ok()
            .map(|text| text.trim().to_string())
    }

    fn card_vendor(name: &str) -> Option<GpuVendor> {
        read_trim(&format!("/sys/class/drm/{name}/device/vendor")).and_then(|raw| {
            u32::from_str_radix(raw.trim_start_matches("0x"), 16)
                .ok()
                .map(GpuVendor::from_pci_vendor)
        })
    }

    fn card_name(name: &str) -> String {
        std::fs::read_link(format!("/sys/class/drm/{name}/device/driver"))
            .ok()
            .and_then(|path| {
                path.file_name()
                    .map(|driver| driver.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| name.to_string())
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

    pub(super) fn enumerate() -> Vec<Gpu> {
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
                Some((
                    index,
                    Gpu {
                        vendor: card_vendor(&name)?,
                        name: card_name(&name),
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

    /// Render node belonging to the given card, for VAAPI device selection.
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
    use super::{Gpu, GpuVendor};

    pub(super) fn enumerate() -> Vec<Gpu> {
        vec![Gpu {
            vendor: GpuVendor::Apple,
            name: "Apple GPU (VideoToolbox)".into(),
            index: 0,
            has_display: true,
            primary: true,
        }]
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
mod platform {
    use super::Gpu;

    pub(super) fn enumerate() -> Vec<Gpu> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(vendor: GpuVendor, index: u32, has_display: bool, primary: bool) -> Gpu {
        Gpu {
            vendor,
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
        assert_eq!(GpuVendor::from_pci_vendor(0x1234), GpuVendor::Other);
    }

    #[test]
    fn missing_primary_falls_back_to_display_then_first_gpu() {
        let mut gpus = vec![
            gpu(GpuVendor::Other, 0, true, false),
            gpu(GpuVendor::Amd, 1, false, false),
        ];
        mark_primary(&mut gpus);
        assert!(gpus[0].primary);
        assert!(!gpus[1].primary);

        let mut headless = vec![gpu(GpuVendor::Amd, 0, false, false)];
        mark_primary(&mut headless);
        assert!(headless[0].primary);
    }

    #[test]
    fn explicit_primary_is_kept() {
        let mut gpus = vec![
            gpu(GpuVendor::Other, 0, true, false),
            gpu(GpuVendor::Amd, 1, true, true),
        ];
        mark_primary(&mut gpus);
        assert!(!gpus[0].primary);
        assert!(gpus[1].primary);
    }
}
