//! 双栈网络传输与最新帧通道门面（对应 Java 工程中的 `infrastructure.network` 层）。

pub mod dual_stack;
pub mod latest_channel;
pub mod session_transport;

pub use dual_stack::{
    connect_evaluated, connect_with_preference, relay_preferences, IpFamily, RelayChoice,
    RelayEndpoint, StickyPreferences,
};
pub use latest_channel as latest;
