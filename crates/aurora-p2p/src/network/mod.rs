//! 双栈网络传输与最新帧通道门面（对应 Java 工程中的 `infrastructure.network` 层）。

pub mod dual_stack; // 声明子模块 dual_stack
pub mod latest_channel; // 声明子模块 latest_channel
pub mod session_transport; // 声明子模块 session_transport

pub use dual_stack::{ // 引入模块 dual_stack::
    connect_evaluated, connect_with_preference, relay_preferences, IpFamily, RelayChoice, // 执行语句
    RelayEndpoint, StickyPreferences, // 构造或分支 RelayEndpoint
}; // 结束代码块
pub use latest_channel as latest; // 引入模块 latest_channel as latest
