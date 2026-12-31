//! 操作系统底层采集、注入与安全桌面基础设施门面（对应 Java 工程中的 `infrastructure.system` 层）。

pub mod capture; // 声明子模块 capture
pub mod dirty_rect; // 声明子模块 dirty_rect
#[cfg(windows)] // 条件编译属性
pub mod elevated; // 声明子模块 elevated
pub mod host_cursor; // 声明子模块 host_cursor
pub mod input_injector; // 声明子模块 input_injector
pub mod platform; // 声明子模块 platform
#[cfg(windows)] // 条件编译属性
pub mod secure; // 声明子模块 secure
#[cfg(not(windows))] // 条件编译属性
#[path = "secure_stub.rs"] // 编译属性配置
pub mod secure; // 声明子模块 secure
#[cfg(windows)] // 条件编译属性
pub mod dxgi_capture; // 声明子模块 dxgi_capture

#[cfg(windows)] // 条件编译属性
pub use elevated as elevated_reexport; // 引入模块 elevated as elevated_reexport
#[cfg(not(windows))] // 条件编译属性
pub mod elevated_reexport {} // 声明子模块 elevated_reexport
