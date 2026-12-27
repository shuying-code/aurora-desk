//! 操作系统底层采集、注入与安全桌面基础设施门面（对应 Java 工程中的 `infrastructure.system` 层）。

pub mod capture;
pub mod dirty_rect;
#[cfg(windows)]
pub mod elevated;
pub mod host_cursor;
pub mod input_injector;
pub mod platform;
#[cfg(windows)]
pub mod secure;
#[cfg(not(windows))]
#[path = "secure_stub.rs"]
pub mod secure;
#[cfg(windows)]
pub mod dxgi_capture;

#[cfg(windows)]
pub use elevated as elevated_reexport;
#[cfg(not(windows))]
pub mod elevated_reexport {}
