//! 被控端核心业务服务门面（对应 Java 工程中的 `com.aurora.client.service.host` 包）。

pub mod adaptive_video_service;
pub mod host_runner;
pub mod host_service;
pub mod lockout_service;
pub mod permission_service;
pub mod record_service;

pub use crate::config::host_config::{derive_p2p_endpoint, HostConfig, HostStatus};
pub use crate::infrastructure::system::{
    capture, elevated_reexport, host_cursor, input_injector, platform, secure,
};
pub use host_runner as run;
pub use host_service::*;
