//! 客户端控制接入层门面（对应 Java 工程中的 `com.aurora.client.controller` 包）。

pub mod background;
#[cfg(not(target_os = "android"))]
pub mod cli_controller;
pub mod gui;
