//! Aurora Desk 纯线协议包门面（零 tokio / quinn，WASM 兼容）。

pub mod config;
pub mod model;
pub mod protocol;

/// 线协议统一门面（聚合配置常量、模型 DTO、编解码与加密握手）。
pub mod proto {
    pub use crate::config::protocol_config::*;
    pub use crate::model::error::ProtoError;
    pub use crate::model::protocol_dto::*;
    pub use crate::protocol::codec::*;
    pub use crate::protocol::crypto::*;
}

pub use proto::*;
