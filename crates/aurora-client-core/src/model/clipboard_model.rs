//! 剪贴板数据模型定义（纯 DTO，零剪贴板服务依赖）。

/// 平台无关格式的剪贴板位图：编码为 PNG 的 RGBA 像素。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardImage {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardEvent {
    Text(String),
    Image(ClipboardImage),
}
