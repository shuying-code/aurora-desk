//! 协议核心层门面（对应 Java 工程中的 `com.aurora.common.protocol` 包）。
//!
//! 包含消息编解码/分片重组 (`codec`) 与密钥派生/Noise 握手 (`crypto`)。

pub mod codec; // 声明子模块 codec
pub mod crypto; // 声明子模块 crypto

pub use codec::*; // 引入模块 codec::*
pub use crypto::*; // 引入模块 crypto::*
