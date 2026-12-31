//! 客户端配置层门面。

pub mod client_config; // 声明子模块 client_config
pub mod host_config; // 声明子模块 host_config
pub mod video_config; // 声明子模块 video_config

pub use host_config::*; // 引入模块 host_config::*
pub use video_config::*; // 引入模块 video_config::*
