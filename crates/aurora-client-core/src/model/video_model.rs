//! GPU 设备与视频编解码后端数据模型（纯 DTO，零视频后端依赖）。

/// 用于分类显示适配器的 PCI 厂商标识。
const PCI_VENDOR_AMD: u32 = 0x1002;
const PCI_VENDOR_NVIDIA: u32 = 0x10DE;
const PCI_VENDOR_INTEL: u32 = 0x8086;
const PCI_VENDOR_APPLE: u32 = 0x106B;
const PCI_VENDOR_QUALCOMM_PCI: u32 = 0x5143;
const PCI_VENDOR_QUALCOMM_ACPI: u32 = 0x4D4F;
const PCI_VENDOR_ARM: u32 = 0x13B5;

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
        } else if lower.contains("allwinner")
            || lower.contains("sun4i")
            || lower.contains("sunxi")
            || lower.contains("cedrus")
        {
            Self::Allwinner
        } else if lower.contains("broadcom")
            || lower.contains("vc4")
            || lower.contains("v3d")
            || lower.contains("bcm")
        {
            Self::Broadcom
        } else if lower.contains("qualcomm")
            || lower.contains("adreno")
            || lower.contains("msm")
            || lower.contains("qcom")
        {
            Self::Qualcomm
        } else if lower.contains("mediatek") || lower.contains("mtk") {
            Self::MediaTek
        } else if lower.contains("mali")
            || lower.contains("panfrost")
            || lower.contains("panthor")
            || lower.contains("lima")
        {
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
    pub index: u32,
    pub has_display: bool,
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

/// 原始像素格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PixelFormat {
    #[default]
    Rgba,
    Nv12,
}

/// 经 GPU 适配排序后的硬件编码器后端描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncoderBackend {
    pub codec_name: &'static str,
    pub options: &'static [&'static str],
    pub device: Option<(&'static str, u32)>,
}

/// 硬件解码器调用模式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeMode {
    HwAccel {
        accel: &'static str,
        hw_format: &'static str,
        device: Option<u32>,
    },
    Codec {
        codec_name: &'static str,
    },
}

/// 硬件解码器后端描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeBackend {
    pub name: &'static str,
    pub mode: DecodeMode,
}

impl DecodeBackend {
    pub fn hwaccel(name: &'static str, hw_format: &'static str, device: Option<u32>) -> Self {
        Self {
            name,
            mode: DecodeMode::HwAccel {
                accel: name,
                hw_format,
                device,
            },
        }
    }

    pub fn codec(codec_name: &'static str) -> Self {
        Self {
            name: codec_name,
            mode: DecodeMode::Codec { codec_name },
        }
    }

    pub fn label(&self) -> String {
        match self.mode {
            DecodeMode::HwAccel {
                accel,
                device: Some(index),
                ..
            } => format!("{accel} (device {index})"),
            DecodeMode::HwAccel { accel, .. } => accel.to_string(),
            DecodeMode::Codec { codec_name } => codec_name.to_string(),
        }
    }
}

/// 单帧编码输出数据包。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedPacket {
    pub data: Vec<u8>,
    pub is_keyframe: bool,
}
