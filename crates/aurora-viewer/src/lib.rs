//! Aurora Desk 控制端核心（桌面与 Android 共享）：
//! `ControllerSession`、文件传输、剪贴板与原生光标管理。

pub mod clipboard_service; // 声明子模块 clipboard_service
pub mod controller_service; // 声明子模块 controller_service
pub mod cursor; // 声明子模块 cursor
pub mod file_service; // 声明子模块 file_service

pub use aurora_client_core::contract::{ // 引入模块 aurora_client_core::contract::
    accepts_frame, partial_frame_is_contiguous, ControllerCommand, ControllerConfig, // 执行语句
    ControllerEvent, ControllerStatus, CursorShapeInfo, CursorState, FileDirection, RemoteFrame, // 构造或分支 ControllerEvent
    RouteInfo, TransportStats, // 构造或分支 RouteInfo
}; // 结束代码块
pub use aurora_p2p::network::session_transport::{connect_relay, relay_host, websocket_url}; // 引入模块 aurora_p2p::network::session_transport::
pub use aurora_video::{gpus, nv12_to_rgba}; // 引入模块 aurora_video::
pub use controller_service::ControllerSession; // 引入模块 controller_service::ControllerSession
pub use cursor::native_cursor::NativeCursorManager; // 引入模块 cursor::native_cursor::NativeCursorMa...
pub use file_service::default_download_dir; // 引入模块 file_service::default_download_dir
