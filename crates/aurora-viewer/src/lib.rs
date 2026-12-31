//! Aurora Desk 控制端核心（桌面与 Android 共享）：
//! `ControllerSession`、文件传输、剪贴板与原生光标管理。

pub mod clipboard_service;
pub mod controller_service;
pub mod cursor;
pub mod file_service;

pub use aurora_client_core::contract::{
    accepts_frame, partial_frame_is_contiguous, ControllerCommand, ControllerConfig,
    ControllerEvent, ControllerStatus, CursorShapeInfo, CursorState, FileDirection, RemoteFrame,
    RouteInfo, TransportStats,
};
pub use aurora_p2p::network::session_transport::{connect_relay, relay_host, websocket_url};
pub use aurora_video::{gpus, nv12_to_rgba};
pub use controller_service::ControllerSession;
pub use cursor::native_cursor::NativeCursorManager;
pub use file_service::default_download_dir;
