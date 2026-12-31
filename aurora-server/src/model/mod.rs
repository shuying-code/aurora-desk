//! 服务端数据模型层门面（对应 Java 工程中的 `com.aurora.server.model` 包）。

pub mod relay_model; // 声明子模块 relay_model

pub use relay_model::*; // 引入模块 relay_model::*
