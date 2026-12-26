pub mod admin_controller;
pub mod static_controller;

pub use admin_controller::{
    admin_change_password, admin_login, admin_logout, admin_overview, admin_session, health,
    resolve_client_ip, root, status,
};
pub use static_controller::{
    admin_page, asset, browser_app, favicon, icon, security_headers, service_worker, web_manifest,
};
