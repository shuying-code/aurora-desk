//! Aurora Desk 公共基础包门面（对应 Java 工程中的 `aurora-common.jar`）。
//!
//! 统一按 Java 分层规范组织：
//! - `config`: 协议与 P2P 常量配置
//! - `model`: 领域模型、报文 DTO 与错误枚举
//! - `protocol`: 线协议编解码、分片重组与 Noise 加密握手
//! - `p2p`（`p2p` 特性开启时）: 会合信令、并发打洞服务与 QUIC 传输通道
//!
//! 同时保留 [`proto`] 与 [`p2p`] 两个兼容门面模块，便于客户端、服务端和
//! 浏览器 WASM 模块按域清晰引用。

pub mod config;
pub mod model;
#[cfg(feature = "p2p")]
pub mod p2p;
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
