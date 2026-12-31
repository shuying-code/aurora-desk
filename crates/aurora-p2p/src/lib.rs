//! Aurora Desk P2P 传输与双栈会话网络层。

pub mod config; // 声明子模块 config
pub mod model; // 声明子模块 model
pub mod network; // 声明子模块 network
pub mod p2p; // 声明子模块 p2p

pub use aurora_proto::proto; // 引入模块 aurora_proto::proto
pub use p2p::*; // 引入模块 p2p::*
