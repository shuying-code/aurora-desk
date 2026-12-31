//! Aurora Desk 纯图形界面库：主题、毛玻璃/星空背景、控件与主界面控制器。
//!
//! 仅依赖 `aurora-proto`、`aurora-client-core` 与 `eframe`/`egui`，通过 [`services::AuroraBackend`]
//! 依赖倒置接入平台运行时，实现与 `aurora-viewer`、`aurora-host`、`aurora-video`、`aurora-p2p` 的
//! 完全并行编译。

pub mod app_controller; // 声明子模块 app_controller
pub mod input_mapper; // 声明子模块 input_mapper
pub mod services; // 声明子模块 services
pub mod theme; // 声明子模块 theme
pub mod ui; // 声明子模块 ui

pub use app_controller::AuroraApp; // 引入模块 app_controller::AuroraApp
pub use services::{ // 引入模块 services::
    AuroraBackend, BackgroundHandle, ControllerHandle, HostHandle, NativeCursorHandle, // 构造或分支 AuroraBackend
    NoopBackground, NoopNativeCursor, TrayHandle, // 构造或分支 NoopBackground
}; // 结束代码块
