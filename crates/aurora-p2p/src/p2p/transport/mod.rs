//! P2P 网络传输层门面（对应 Java 工程中的 `com.aurora.common.p2p.transport` 包）。

pub mod quic_transport; // 声明子模块 quic_transport
pub mod rendezvous_client; // 声明子模块 rendezvous_client
pub mod rendezvous_server; // 声明子模块 rendezvous_server

pub use quic_transport::{accept_host, connect_controller, P2pSession}; // 引入模块 quic_transport::
pub use rendezvous_client::RendezvousClient; // 引入模块 rendezvous_client::RendezvousClient
pub use rendezvous_server::RendezvousServer; // 引入模块 rendezvous_server::RendezvousServer
