//! Aurora Desk 纯图形界面库：主题、毛玻璃/星空背景、控件与主界面控制器。
//!
//! 仅依赖 `aurora-proto`、`aurora-client-core` 与 `eframe`/`egui`，通过 [`services::AuroraBackend`]
//! 依赖倒置接入平台运行时，实现与 `aurora-viewer`、`aurora-host`、`aurora-video`、`aurora-p2p` 的
//! 完全并行编译。

pub mod app_controller;
pub mod input_mapper;
pub mod services;
pub mod theme;
pub mod ui;

pub use app_controller::AuroraApp;
pub use services::{
    AuroraBackend, BackgroundHandle, ControllerHandle, HostHandle, NativeCursorHandle,
    NoopBackground, NoopNativeCursor, TrayHandle,
};
