//! 剪贴板数据模型定义（对应 Java 工程中的 `com.aurora.client.model` 包）。
//!
//! 统一导出跨平台剪贴板位图与事件 DTO，与业务层 `clipboard_service` 解耦。

pub use crate::service::clipboard_service::{ClipboardEvent, ClipboardImage};
