//! 客户端数据模型层门面（对应 Java 工程中的 `com.aurora.client.model` 包）。

pub mod clipboard_model; // 声明子模块 clipboard_model
pub mod video_model; // 声明子模块 video_model

pub use clipboard_model::*; // 引入模块 clipboard_model::*
pub use video_model::*; // 引入模块 video_model::*
