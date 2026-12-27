//! 配置层门面（对应 Java 工程中的 `com.aurora.common.config` 包）。
//!
//! 统一导出线协议常量配置；当启用 `p2p` 特性时，同时导出 P2P 配置与默认端口常量。

pub mod protocol_config;
#[cfg(feature = "p2p")]
pub mod p2p_config;

pub use protocol_config::*;
#[cfg(feature = "p2p")]
pub use p2p_config::*;
