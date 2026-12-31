//! 协议错误类型定义（对应 Java 工程中的 model.exception）。

use thiserror::Error; // 引入模块 thiserror::Error

#[derive(Debug, Error)] // 派生常用特征实现
pub enum ProtoError { // 定义枚举 ProtoError
    #[error("invalid session code")] // 错误提示信息定义
    InvalidCode, // 构造或分支 InvalidCode
    #[error("invalid or weak password")] // 错误提示信息定义
    InvalidPassword, // 构造或分支 InvalidPassword
    #[error("message too large")] // 错误提示信息定义
    TooLarge, // 构造或分支 TooLarge
    #[error("frame codec error: {0}")] // 错误提示信息定义
    Codec(String), // 调用 Codec
    #[error("cryptographic error: {0}")] // 错误提示信息定义
    Crypto(String), // 调用 Crypto
    #[error("protocol violation: {0}")] // 错误提示信息定义
    Protocol(String), // 调用 Protocol
    #[error("password authentication failed")] // 错误提示信息定义
    AuthFailed, // 构造或分支 AuthFailed
    #[error("unsafe file path: {0}")] // 错误提示信息定义
    UnsafePath(String), // 调用 UnsafePath
    #[error("i/o error: {0}")] // 错误提示信息定义
    Io(#[from] std::io::Error), // 调用 Io
} // 结束代码块
