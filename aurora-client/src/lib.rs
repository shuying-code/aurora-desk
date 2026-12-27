//! Aurora Desk 客户端库门面（对应 Java 工程中的核心组件装配入口）。
//!
//! 按 Java 三层架构 + 基础设施层组织：
//! - `config`: 日志、被控端与视频编解码配置
//! - `model`: GPU 与编解码模型 DTO
//! - `controller`: GUI 界面、后台驻留、托盘、自启动与 CLI 控制器
//! - `service`: 控制端会话、被控端会话、文件传输、剪贴板与编解码探测服务
//! - `repository`: 本地配置与最近连接持久化仓储
//! - `infrastructure`: 双栈网络、视频编解码/GPU 渲染、原生光标与系统底层驱动

pub mod config;
pub mod controller;
pub mod infrastructure;
pub mod model;
pub mod repository;
pub mod service;

pub use controller::gui::AuroraApp;
pub use service::controller_service::{
    ControllerCommand, ControllerConfig, ControllerEvent, ControllerSession, ControllerStatus,
    FileDirection, RemoteFrame, TransportStats,
};

/// Android / 电视盒子（Android TV）入口。
#[cfg(target_os = "android")]
#[no_mangle]
pub fn android_main(app: winit::platform::android::activity::AndroidApp) {
    let _ = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("aurora_client_lib=info,warn"),
    )
    .try_init();

    for gpu in infrastructure::video::gpus() {
        log::info!("GPU: {gpu}");
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let handle = runtime.handle().clone();

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        hardware_acceleration: eframe::HardwareAcceleration::Preferred,
        vsync: false,
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Aurora Desk")
            .with_app_id("aurora-desk"),
        android_app: Some(app),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Aurora Desk",
        options,
        Box::new(move |cc| Ok(Box::new(AuroraApp::new(cc, handle, false)))),
    );
}
