//! Aurora Desk Android 控制端动态库入口（`aurora_client_lib`）。
//!
//! 仅依赖 `aurora-client-core`、`aurora-viewer` 与 `aurora-ui`——不含 Host、Axum 与托盘栈。

use std::sync::{mpsc, Arc}; // 引入模块 std::sync::

use aurora_client_core::contract::{ControllerCommand, ControllerConfig, ControllerEvent}; // 引入模块 aurora_client_core::contract::
use aurora_ui::{AuroraApp, AuroraBackend, ControllerHandle}; // 引入模块 aurora_ui::
use aurora_viewer::{connect_relay, gpus, relay_host, websocket_url, ControllerSession}; // 引入模块 aurora_viewer::

struct AndroidBackend { // 定义结构体 AndroidBackend
    runtime: tokio::runtime::Handle, // 字段/参数 runtime
} // 结束代码块

struct AndroidController(ControllerSession); // 定义结构体 AndroidController

impl ControllerHandle for AndroidController { // 实现方法或特征
    fn try_recv_event(&mut self) -> Option<ControllerEvent> { // 定义函数 try_recv_event
        self.0.events.try_recv().ok() // 执行语句
    } // 结束代码块

    fn try_command(&self, command: ControllerCommand) -> bool { // 定义函数 try_command
        self.0.try_command(command) // 执行语句
    } // 结束代码块

    fn set_native_cursor_active(&self, active: bool) { // 定义函数 set_native_cursor_active
        self.0.set_native_cursor_active(active); // 执行语句
    } // 结束代码块

    fn stop(&mut self) { // 定义函数 stop
        self.0.stop(); // 执行语句
    } // 结束代码块
} // 结束代码块

impl AuroraBackend for AndroidBackend { // 实现方法或特征
    fn connect_controller( // 定义函数 connect_controller
        &self, // 执行语句
        config: ControllerConfig, // 字段/参数 config
        repaint: Arc<dyn Fn() + Send + Sync>, // 字段/参数 repaint
    ) -> Box<dyn ControllerHandle> { // 执行语句
        Box::new(AndroidController(ControllerSession::connect_with_repaint( // 执行语句
            &self.runtime, // 执行语句
            config, // 传入或列举 config
            move || repaint(), // 执行语句
        ))) // 执行语句
    } // 结束代码块

    fn test_relay(&self, url: String) -> mpsc::Receiver<Result<(), String>> { // 定义函数 test_relay
        let (tx, rx) = mpsc::channel(); // 解构绑定变量
        self.runtime.spawn(async move { // 执行语句
            let result = match connect_relay(&url).await { // 绑定变量 result
                Ok((ws, choice, _endpoint)) => { // 返回成功结果
                    drop(ws); // 调用 drop
                    log::info!( // 字段/参数 log
                        "relay check OK: {} rtt={:?}", // 执行语句
                        choice.family.as_str(), // 执行语句
                        choice.rtt_ms // 执行语句
                    ); // 执行语句
                    Ok(()) // 返回成功结果
                } // 结束代码块
                Err(err) => Err(format!("连接失败: {err}")), // 返回错误结果
            }; // 结束代码块
            let _ = tx.send(result); // 绑定变量 _
        }); // 结束代码块
        rx // 执行语句
    } // 结束代码块

    fn relay_host(&self, input: &str) -> Result<String, String> { // 定义函数 relay_host
        relay_host(input).map_err(|e| e.to_string()) // 调用 relay_host
    } // 结束代码块

    fn websocket_url(&self, input: &str) -> Result<String, String> { // 定义函数 websocket_url
        websocket_url(input).map_err(|e| e.to_string()) // 调用 websocket_url
    } // 结束代码块
} // 结束代码块

/// Android / 电视盒子（Android TV）入口。
#[cfg(target_os = "android")] // 条件编译属性
#[no_mangle] // 保持原始导出符号名
pub fn android_main(app: winit::platform::android::activity::AndroidApp) { // 定义公开函数 android_main
    let _ = env_logger::Builder::from_env( // 绑定变量 _
        env_logger::Env::default().default_filter_or("aurora_client_lib=info,warn"), // 字段/参数 env_logger
    ) // 结束代码块
    .try_init(); // 调用方法 try_init

    for gpu in gpus() { // 遍历循环
        log::info!("GPU: {gpu}"); // 字段/参数 log
    } // 结束代码块

    let runtime = tokio::runtime::Builder::new_multi_thread() // 绑定变量 runtime
        .enable_all() // 调用方法 enable_all
        .build() // 调用方法 build
        .expect("tokio runtime"); // 提取结果值
    let backend = Arc::new(AndroidBackend { // 绑定变量 backend
        runtime: runtime.handle().clone(), // 字段/参数 runtime
    }); // 结束代码块

    let options = eframe::NativeOptions { // 绑定变量 options
        renderer: eframe::Renderer::Glow, // 字段/参数 renderer
        hardware_acceleration: eframe::HardwareAcceleration::Preferred, // 字段/参数 hardware_acceleration
        vsync: false, // 字段/参数 vsync
        viewport: eframe::egui::ViewportBuilder::default() // 字段/参数 viewport
            .with_title("Aurora Desk") // 调用方法 with_title
            .with_app_id("aurora-desk"), // 调用方法 with_app_id
        android_app: Some(app), // 字段/参数 android_app
        ..Default::default() // 链式调用
    }; // 结束代码块
    let _ = eframe::run_native( // 绑定变量 _
        "Aurora Desk", // 执行语句
        options, // 传入或列举 options
        Box::new(move |cc| Ok(Box::new(AuroraApp::new(cc, backend, false)))), // 执行语句
    ); // 执行语句
} // 结束代码块
