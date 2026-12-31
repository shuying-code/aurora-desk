//! Aurora Desk 纯线协议包门面（零 tokio / quinn，WASM 兼容）。

pub mod config; // 声明子模块 config
pub mod model; // 声明子模块 model
pub mod protocol; // 声明子模块 protocol

/// 线协议统一门面（聚合配置常量、模型 DTO、编解码与加密握手）。
pub mod proto { // 声明子模块 proto
    pub use crate::config::protocol_config::*; // 引入模块 crate::config::protocol_config::*
    pub use crate::model::error::ProtoError; // 引入模块 crate::model::error::ProtoError
    pub use crate::model::protocol_dto::*; // 引入模块 crate::model::protocol_dto::*
    pub use crate::protocol::codec::*; // 引入模块 crate::protocol::codec::*
    pub use crate::protocol::crypto::*; // 引入模块 crate::protocol::crypto::*
} // 结束代码块

pub use proto::*; // 引入模块 proto::*
