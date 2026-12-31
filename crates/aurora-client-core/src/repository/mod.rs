//! 客户端数据持久化层门面（对应 Java 工程中的 `com.aurora.client.repository` 包）。

pub mod settings_repository;

pub use settings_repository::*;
