//! Aurora Desk 被控端核心（仅桌面）：抓屏、安全桌面、键鼠注入、`HostSession` 与录屏。

pub mod host; // 声明子模块 host
pub mod system; // 声明子模块 system

pub use aurora_client_core::config::host_config::{HostConfig, HostStatus}; // 引入模块 aurora_client_core::config::host_conf...
pub use aurora_p2p::p2p::derive_p2p_endpoint; // 引入模块 aurora_p2p::p2p::derive_p2p_endpoint
pub use host::{host_runner, host_service, permission_service, HostSession}; // 引入模块 host::
pub use system::{capture, elevated_reexport, host_cursor, input_injector, platform, secure}; // 引入模块 system::
