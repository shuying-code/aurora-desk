//! Aurora Desk 被控端核心（仅桌面）：抓屏、安全桌面、键鼠注入、`HostSession` 与录屏。

pub mod host;
pub mod system;

pub use aurora_client_core::config::host_config::{HostConfig, HostStatus};
pub use aurora_p2p::p2p::derive_p2p_endpoint;
pub use host::{host_runner, host_service, permission_service, HostSession};
pub use system::{capture, elevated_reexport, host_cursor, input_injector, platform, secure};
