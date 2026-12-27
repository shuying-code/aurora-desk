//! 协议错误类型定义（对应 Java 工程中的 model.exception）。

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("invalid session code")]
    InvalidCode,
    #[error("invalid or weak password")]
    InvalidPassword,
    #[error("message too large")]
    TooLarge,
    #[error("frame codec error: {0}")]
    Codec(String),
    #[error("cryptographic error: {0}")]
    Crypto(String),
    #[error("protocol violation: {0}")]
    Protocol(String),
    #[error("password authentication failed")]
    AuthFailed,
    #[error("unsafe file path: {0}")]
    UnsafePath(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}
