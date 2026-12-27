//! 数据模型层门面（对应 Java 工程中的 `com.aurora.common.model` 包）。
//!
//! 集中管理异常枚举、协议报文 DTO 以及 P2P 统计/探测 DTO。

pub mod error;
pub mod protocol_dto;
#[cfg(feature = "p2p")]
pub mod p2p_model;

pub use error::ProtoError;
pub use protocol_dto::*;
#[cfg(feature = "p2p")]
pub use p2p_model::*;
