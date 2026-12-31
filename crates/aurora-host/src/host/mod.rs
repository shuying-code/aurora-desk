//! 被控端核心业务服务门面。

pub mod adaptive_video_service; // 声明子模块 adaptive_video_service
pub mod host_runner; // 声明子模块 host_runner
pub mod host_service; // 声明子模块 host_service
pub mod lockout_service; // 声明子模块 lockout_service
pub mod permission_service; // 声明子模块 permission_service
pub mod record_service; // 声明子模块 record_service

pub use aurora_client_core::config::host_config::{HostConfig, HostStatus}; // 引入模块 aurora_client_core::config::host_conf...
pub use aurora_p2p::p2p::derive_p2p_endpoint; // 引入模块 aurora_p2p::p2p::derive_p2p_endpoint
pub use crate::system::{ // 引入模块 crate::system::
    capture, elevated_reexport, host_cursor, input_injector, platform, secure, // 执行语句
}; // 结束代码块
pub use host_runner as run; // 引入模块 host_runner as run
pub use host_service::*; // 引入模块 host_service::*
