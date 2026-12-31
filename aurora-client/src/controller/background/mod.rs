//! 后台驻留、托盘、自启动与本地 Web 控制面控制器门面（对应 Java 工程中的 `com.aurora.client.controller.background` 包）。

#[cfg(not(target_os = "android"))] // 条件编译属性
pub mod autostart; // 声明子模块 autostart
pub mod daemon_controller; // 声明子模块 daemon_controller
pub mod hotkey; // 声明子模块 hotkey
#[cfg(not(target_os = "android"))] // 条件编译属性
pub mod tray; // 声明子模块 tray
pub mod web_controller; // 声明子模块 web_controller

pub use daemon_controller::*; // 引入模块 daemon_controller::*
