//! UDP rendezvous 客户端与服务端包（对应 Java 工程中的 `rendezvous` 包）。

mod client;
mod server;

pub use client::RendezvousClient;
pub use server::RendezvousServer;
