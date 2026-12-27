//! 客户端配置层门面（对应 Java 工程中的 `com.aurora.client.config` 包）。

pub mod client_config;
#[cfg(not(target_os = "android"))]
pub mod host_config;
pub mod video_config;

pub use video_config::*;
