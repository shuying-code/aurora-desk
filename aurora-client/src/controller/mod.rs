//! 客户端控制接入层门面（桌面端）。

pub mod background; // 声明子模块 background
#[cfg(not(target_os = "android"))] // 条件编译属性
pub mod cli_controller; // 声明子模块 cli_controller
