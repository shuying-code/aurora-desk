pub mod app;
#[cfg(not(target_os = "android"))]
pub mod autostart;
pub mod background;
pub mod gpu_video;
pub mod input;
#[cfg(not(target_os = "android"))]
pub mod logging;
pub(crate) mod native_cursor;
pub mod session;
pub mod settings;
pub mod theme;
pub mod transport;
#[cfg(not(target_os = "android"))]
pub mod tray;
pub mod ui;

pub use app::AuroraApp;
pub use session::{
    ControllerCommand, ControllerConfig, ControllerEvent, ControllerSession, ControllerStatus,
    FileDirection, RemoteFrame, TransportStats,
};

/// Android / 电视盒子（Android TV）入口。
///
/// `winit` 的 NativeActivity 胶水在 JVM 调起本 crate 的 cdylib 后调用
/// `android_main`，这里只负责对接 tokio 运行时与 egui 渲染循环，页面
/// 逻辑与桌面端共用同一套 [`AuroraApp`]。手机/TV 上仅保留"连接远程"与
/// "设置"页：屏幕采集与键鼠注入需要桌面操作系统的权限模型，被控端请
/// 运行桌面 host 或 relay 服务端。
#[cfg(target_os = "android")]
#[no_mangle]
pub fn android_main(app: winit::platform::android::activity::AndroidApp) {
    let _ = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("aurora_client_lib=info,warn"),
    )
    .try_init();

    for gpu in aurora_video::gpus() {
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
        Box::new(move |cc| Ok(Box::new(crate::AuroraApp::new(cc, handle, false)))),
    );
}
