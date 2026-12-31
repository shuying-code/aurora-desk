//! 剪贴板数据模型定义（纯 DTO，零剪贴板服务依赖）。

/// 平台无关格式的剪贴板位图：编码为 PNG 的 RGBA 像素。
#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub struct ClipboardImage { // 定义结构体 ClipboardImage
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
    pub png: Vec<u8>, // 字段/参数 png
} // 结束代码块

#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub enum ClipboardEvent { // 定义枚举 ClipboardEvent
    Text(String), // 调用 Text
    Image(ClipboardImage), // 调用 Image
} // 结束代码块
