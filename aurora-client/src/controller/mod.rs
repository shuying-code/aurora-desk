//! 客户端控制接入层门面（桌面端）。

pub mod background;
#[cfg(not(target_os = "android"))]
pub mod cli_controller;
