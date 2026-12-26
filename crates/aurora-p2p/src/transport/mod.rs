//! P2P 传输层包（对应 Java 工程中的 `transport` 包）。

mod quic;

pub use quic::{accept_host, connect_controller, P2pSession};
