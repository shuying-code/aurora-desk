//! 客户端业务逻辑层门面（对应 Java 工程中的 `com.aurora.client.service` 包）。

pub mod clipboard_service;
pub mod controller_service;
pub mod file_service;
#[cfg(not(target_os = "android"))]
pub mod host;
pub mod video_probe_service;
