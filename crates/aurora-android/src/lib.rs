//! Aurora Desk Android 控制端动态库入口（`aurora_client_lib`）。
//!
//! 仅依赖 `aurora-client-core`、`aurora-viewer` 与 `aurora-ui`——不含 Host、Axum 与托盘栈。

use std::sync::{mpsc, Arc};

use aurora_client_core::contract::{ControllerCommand, ControllerConfig, ControllerEvent};
use aurora_ui::{AuroraApp, AuroraBackend, ControllerHandle};
use aurora_viewer::{connect_relay, gpus, relay_host, websocket_url, ControllerSession};

struct AndroidBackend {
    runtime: tokio::runtime::Handle,
}

struct AndroidController(ControllerSession);

impl ControllerHandle for AndroidController {
    fn try_recv_event(&mut self) -> Option<ControllerEvent> {
        self.0.events.try_recv().ok()
    }

    fn try_command(&self, command: ControllerCommand) -> bool {
        self.0.try_command(command)
    }

    fn set_native_cursor_active(&self, active: bool) {
        self.0.set_native_cursor_active(active);
    }

    fn stop(&mut self) {
        self.0.stop();
    }
}

impl AuroraBackend for AndroidBackend {
    fn connect_controller(
        &self,
        config: ControllerConfig,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Box<dyn ControllerHandle> {
        Box::new(AndroidController(ControllerSession::connect_with_repaint(
            &self.runtime,
            config,
            move || repaint(),
        )))
    }

    fn test_relay(&self, url: String) -> mpsc::Receiver<Result<(), String>> {
        let (tx, rx) = mpsc::channel();
        self.runtime.spawn(async move {
            let result = match connect_relay(&url).await {
                Ok((ws, choice, _endpoint)) => {
                    drop(ws);
                    log::info!(
                        "relay check OK: {} rtt={:?}",
                        choice.family.as_str(),
                        choice.rtt_ms
                    );
                    Ok(())
                }
                Err(err) => Err(format!("连接失败: {err}")),
            };
            let _ = tx.send(result);
        });
        rx
    }

    fn relay_host(&self, input: &str) -> Result<String, String> {
        relay_host(input).map_err(|e| e.to_string())
    }

    fn websocket_url(&self, input: &str) -> Result<String, String> {
        websocket_url(input).map_err(|e| e.to_string())
    }
}

/// Android / 电视盒子（Android TV）入口。
#[cfg(target_os = "android")]
#[no_mangle]
pub fn android_main(app: winit::platform::android::activity::AndroidApp) {
    let _ = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("aurora_client_lib=info,warn"),
    )
    .try_init();

    for gpu in gpus() {
        log::info!("GPU: {gpu}");
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let backend = Arc::new(AndroidBackend {
        runtime: runtime.handle().clone(),
    });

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
        Box::new(move |cc| Ok(Box::new(AuroraApp::new(cc, backend, false)))),
    );
}
