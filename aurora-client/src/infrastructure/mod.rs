//! 客户端基础设施层门面（对应 Java 工程中的 `com.aurora.client.infrastructure` 包）。

pub mod cursor;
pub mod network;
#[cfg(not(target_os = "android"))]
pub mod system;
pub mod video;
