//! 被控端核心业务服务门面。

pub mod adaptive_video_service;
pub mod host_runner;
pub mod host_service;
pub mod lockout_service;
pub mod permission_service;
pub mod record_service;

pub use aurora_client_core::config::host_config::{HostConfig, HostStatus};
pub use aurora_p2p::p2p::derive_p2p_endpoint;
pub use crate::system::{
    capture, elevated_reexport, host_cursor, input_injector, platform, secure,
};
pub use host_runner as run;
pub use host_service::*;
