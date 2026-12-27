//! 后台驻留、托盘、自启动与本地 Web 控制面控制器门面（对应 Java 工程中的 `com.aurora.client.controller.background` 包）。

#[cfg(not(target_os = "android"))]
pub mod autostart;
pub mod daemon_controller;
pub mod hotkey;
#[cfg(not(target_os = "android"))]
pub mod tray;
pub mod web_controller;

pub use daemon_controller::*;
