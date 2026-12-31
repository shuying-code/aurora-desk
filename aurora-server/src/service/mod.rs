//! 服务端业务逻辑层门面（对应 Java 工程中的 `com.aurora.server.service` 包）。

pub mod admin_auth_service; // 声明子模块 admin_auth_service
pub mod relay_service; // 声明子模块 relay_service

pub use relay_service::*; // 引入模块 relay_service::*
