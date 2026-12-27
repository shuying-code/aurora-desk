//! 服务端控制接入层门面（对应 Java 工程中的 `com.aurora.server.controller` 包）。
//!
//! 统一承载 HTTP 管理后台接口、静态/PWA 资源控制器以及 WebSocket 中继接入处理器。

pub mod admin_controller;
pub mod static_controller;
pub mod ws_controller;

pub use admin_controller::{
    admin_change_password, admin_login, admin_logout, admin_overview, admin_session, root, status,
};
pub use static_controller::{
    admin_page, asset, browser_app, favicon, icon, security_headers, service_worker, web_manifest,
};
pub use ws_controller::ws_handler;
