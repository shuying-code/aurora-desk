//! 服务端数据仓储层门面（对应 Java 工程中的 `com.aurora.server.repository` 包）。

pub mod room_repository; // 声明子模块 room_repository

pub use room_repository::*; // 引入模块 room_repository::*
