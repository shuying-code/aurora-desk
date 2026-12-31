//! Aurora Desk 客户端纯契约底座（零 tokio / quinn / eframe / wgpu / xcap / enigo 依赖）。
//!
//! 聚合配置、Settings 持久化仓储、纯视频/剪贴板模型 DTO，以及 UI / 会话 / 后台控制面之间
//! 共享的纯消息契约，使 `aurora-ui`、`aurora-video`、`aurora-viewer`、`aurora-host` 可以
//! 在无循环依赖的 DAG 上最大程度并行编译。

pub mod config; // 声明子模块 config
pub mod contract; // 声明子模块 contract
pub mod model; // 声明子模块 model
pub mod repository; // 声明子模块 repository

pub use contract::*; // 引入模块 contract::*
