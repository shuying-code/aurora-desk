//! GPU 设备与视频编解码后端数据模型（纯 DTO，零视频后端依赖）。

/// 用于分类显示适配器的 PCI 厂商标识。
const PCI_VENDOR_AMD: u32 = 0x1002; // 定义常量 PCI_VENDOR_AMD
const PCI_VENDOR_NVIDIA: u32 = 0x10DE; // 定义常量 PCI_VENDOR_NVIDIA
const PCI_VENDOR_INTEL: u32 = 0x8086; // 定义常量 PCI_VENDOR_INTEL
const PCI_VENDOR_APPLE: u32 = 0x106B; // 定义常量 PCI_VENDOR_APPLE
const PCI_VENDOR_QUALCOMM_PCI: u32 = 0x5143; // 定义常量 PCI_VENDOR_QUALCOMM_PCI
const PCI_VENDOR_QUALCOMM_ACPI: u32 = 0x4D4F; // 定义常量 PCI_VENDOR_QUALCOMM_ACPI
const PCI_VENDOR_ARM: u32 = 0x13B5; // 定义常量 PCI_VENDOR_ARM

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] // 派生常用特征实现
pub enum GpuVendor { // 定义枚举 GpuVendor
    Amd, // 构造或分支 Amd
    Nvidia, // 构造或分支 Nvidia
    Intel, // 构造或分支 Intel
    Apple, // 构造或分支 Apple
    Qualcomm, // 构造或分支 Qualcomm
    Arm, // 构造或分支 Arm
    Rockchip, // 构造或分支 Rockchip
    Amlogic, // 构造或分支 Amlogic
    Broadcom, // 构造或分支 Broadcom
    Allwinner, // 构造或分支 Allwinner
    MediaTek, // 构造或分支 MediaTek
    PowerVr, // 构造或分支 PowerVr
    Other, // 构造或分支 Other
} // 结束代码块

impl GpuVendor { // 实现方法或特征
    pub fn from_pci_vendor(id: u32) -> Self { // 定义公开函数 from_pci_vendor
        match id { // 模式匹配分支
            PCI_VENDOR_AMD => Self::Amd, // 匹配分支处理
            PCI_VENDOR_NVIDIA => Self::Nvidia, // 匹配分支处理
            PCI_VENDOR_INTEL => Self::Intel, // 匹配分支处理
            PCI_VENDOR_APPLE => Self::Apple, // 匹配分支处理
            PCI_VENDOR_QUALCOMM_PCI | PCI_VENDOR_QUALCOMM_ACPI => Self::Qualcomm, // 匹配分支处理
            PCI_VENDOR_ARM => Self::Arm, // 匹配分支处理
            _ => Self::Other, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn from_hint(raw: &str) -> Self { // 定义公开函数 from_hint
        let lower = raw.to_ascii_lowercase(); // 绑定变量 lower
        if lower.contains("rockchip") || lower.contains("rkvdec") || lower.contains("rkvenc") { // 条件判断
            Self::Rockchip // 执行语句
        } else if lower.contains("amlogic") || lower.contains("meson") { // 否则若满足条件
            Self::Amlogic // 执行语句
        } else if lower.contains("allwinner") // 否则若满足条件
            || lower.contains("sun4i") // 执行语句
            || lower.contains("sunxi") // 执行语句
            || lower.contains("cedrus") // 执行语句
        { // 开始代码块
            Self::Allwinner // 执行语句
        } else if lower.contains("broadcom") // 否则若满足条件
            || lower.contains("vc4") // 执行语句
            || lower.contains("v3d") // 执行语句
            || lower.contains("bcm") // 执行语句
        { // 开始代码块
            Self::Broadcom // 执行语句
        } else if lower.contains("qualcomm") // 否则若满足条件
            || lower.contains("adreno") // 执行语句
            || lower.contains("msm") // 执行语句
            || lower.contains("qcom") // 执行语句
        { // 开始代码块
            Self::Qualcomm // 执行语句
        } else if lower.contains("mediatek") || lower.contains("mtk") { // 否则若满足条件
            Self::MediaTek // 执行语句
        } else if lower.contains("mali") // 否则若满足条件
            || lower.contains("panfrost") // 执行语句
            || lower.contains("panthor") // 执行语句
            || lower.contains("lima") // 执行语句
        { // 开始代码块
            Self::Arm // 执行语句
        } else if lower.contains("powervr") || lower.contains("pvrsrvkm") || lower.contains("pvr") { // 否则若满足条件
            Self::PowerVr // 执行语句
        } else if lower.contains("amd") || lower.contains("radeon") || lower.contains("amdgpu") { // 否则若满足条件
            Self::Amd // 执行语句
        } else if lower.contains("nvidia") || lower.contains("geforce") || lower.contains("quadro") || lower.contains("nouveau") { // 否则若满足条件
            Self::Nvidia // 执行语句
        } else if lower.contains("intel") || lower.contains("i915") || lower.contains("xe") { // 否则若满足条件
            Self::Intel // 执行语句
        } else if lower.contains("apple") { // 否则若满足条件
            Self::Apple // 执行语句
        } else { // 否则分支
            Self::Other // 执行语句
        } // 结束代码块
    } // 结束代码块

    pub fn name(self) -> &'static str { // 定义公开函数 name
        match self { // 模式匹配分支
            Self::Amd => "AMD", // 匹配分支处理
            Self::Nvidia => "NVIDIA", // 匹配分支处理
            Self::Intel => "Intel", // 匹配分支处理
            Self::Apple => "Apple", // 匹配分支处理
            Self::Qualcomm => "Qualcomm", // 匹配分支处理
            Self::Arm => "ARM", // 匹配分支处理
            Self::Rockchip => "Rockchip", // 匹配分支处理
            Self::Amlogic => "Amlogic", // 匹配分支处理
            Self::Broadcom => "Broadcom", // 匹配分支处理
            Self::Allwinner => "Allwinner", // 匹配分支处理
            Self::MediaTek => "MediaTek", // 匹配分支处理
            Self::PowerVr => "PowerVR", // 匹配分支处理
            Self::Other => "Other", // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn is_embedded_soc(self) -> bool { // 定义公开函数 is_embedded_soc
        matches!( // 执行语句
            self, // 传入或列举 self
            Self::Rockchip // 执行语句
                | Self::Amlogic // 执行语句
                | Self::Broadcom // 执行语句
                | Self::Allwinner // 执行语句
                | Self::MediaTek // 执行语句
                | Self::Arm // 执行语句
                | Self::PowerVr // 执行语句
        ) // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] // 派生常用特征实现
pub enum GpuKind { // 定义枚举 GpuKind
    Discrete, // 构造或分支 Discrete
    Integrated, // 构造或分支 Integrated
    Embedded, // 构造或分支 Embedded
    Software, // 构造或分支 Software
    Unknown, // 构造或分支 Unknown
} // 结束代码块

impl GpuKind { // 实现方法或特征
    pub fn name(self) -> &'static str { // 定义公开函数 name
        match self { // 模式匹配分支
            Self::Discrete => "discrete", // 匹配分支处理
            Self::Integrated => "integrated", // 匹配分支处理
            Self::Embedded => "embedded", // 匹配分支处理
            Self::Software => "software", // 匹配分支处理
            Self::Unknown => "unknown", // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub struct Gpu { // 定义结构体 Gpu
    pub vendor: GpuVendor, // 字段/参数 vendor
    pub kind: GpuKind, // 字段/参数 kind
    pub name: String, // 字段/参数 name
    pub index: u32, // 字段/参数 index
    pub has_display: bool, // 字段/参数 has_display
    pub primary: bool, // 字段/参数 primary
} // 结束代码块

impl Gpu { // 实现方法或特征
    pub fn is_hardware(&self) -> bool { // 定义公开函数 is_hardware
        !matches!(self.kind, GpuKind::Software) // 执行语句
    } // 结束代码块
} // 结束代码块

impl std::fmt::Display for Gpu { // 实现方法或特征
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { // 定义函数 fmt
        let mut flags = vec![self.kind.name()]; // 声明可变变量 flags
        if self.has_display { // 条件判断
            flags.push("display"); // 执行语句
        } // 结束代码块
        if self.primary { // 条件判断
            flags.push("primary"); // 执行语句
        } // 结束代码块
        write!( // 执行语句
            formatter, // 传入或列举 formatter
            "{} {} (adapter {}, {})", // 执行语句
            self.vendor.name(), // 执行语句
            self.name, // 执行语句
            self.index, // 执行语句
            flags.join(", "), // 执行语句
        ) // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 原始像素格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)] // 派生常用特征实现
pub enum PixelFormat { // 定义枚举 PixelFormat
    #[default] // 标记默认枚举分支
    Rgba, // 构造或分支 Rgba
    Nv12, // 构造或分支 Nv12
} // 结束代码块

/// 经 GPU 适配排序后的硬件编码器后端描述。
#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub struct EncoderBackend { // 定义结构体 EncoderBackend
    pub codec_name: &'static str, // 字段/参数 codec_name
    pub options: &'static [&'static str], // 字段/参数 options
    pub device: Option<(&'static str, u32)>, // 字段/参数 device
} // 结束代码块

/// 硬件解码器调用模式。
#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub enum DecodeMode { // 定义枚举 DecodeMode
    HwAccel { // 构造或分支 HwAccel
        accel: &'static str, // 字段/参数 accel
        hw_format: &'static str, // 字段/参数 hw_format
        device: Option<u32>, // 字段/参数 device
    }, // 结束代码块
    Codec { // 构造或分支 Codec
        codec_name: &'static str, // 字段/参数 codec_name
    }, // 结束代码块
} // 结束代码块

/// 硬件解码器后端描述。
#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub struct DecodeBackend { // 定义结构体 DecodeBackend
    pub name: &'static str, // 字段/参数 name
    pub mode: DecodeMode, // 字段/参数 mode
} // 结束代码块

impl DecodeBackend { // 实现方法或特征
    pub fn hwaccel(name: &'static str, hw_format: &'static str, device: Option<u32>) -> Self { // 定义公开函数 hwaccel
        Self { // 构造或分支 Self
            name, // 传入或列举 name
            mode: DecodeMode::HwAccel { // 字段/参数 mode
                accel: name, // 字段/参数 accel
                hw_format, // 传入或列举 hw_format
                device, // 传入或列举 device
            }, // 结束代码块
        } // 结束代码块
    } // 结束代码块

    pub fn codec(codec_name: &'static str) -> Self { // 定义公开函数 codec
        Self { // 构造或分支 Self
            name: codec_name, // 字段/参数 name
            mode: DecodeMode::Codec { codec_name }, // 字段/参数 mode
        } // 结束代码块
    } // 结束代码块

    pub fn label(&self) -> String { // 定义公开函数 label
        match self.mode { // 模式匹配分支
            DecodeMode::HwAccel { // 执行语句
                accel, // 传入或列举 accel
                device: Some(index), // 字段/参数 device
                .. // 链式调用
            } => format!("{accel} (device {index})"), // 匹配分支处理
            DecodeMode::HwAccel { accel, .. } => accel.to_string(), // 匹配分支处理
            DecodeMode::Codec { codec_name } => codec_name.to_string(), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 单帧编码输出数据包。
#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub struct EncodedPacket { // 定义结构体 EncodedPacket
    pub data: Vec<u8>, // 字段/参数 data
    pub is_keyframe: bool, // 字段/参数 is_keyframe
} // 结束代码块
