//! 后台驻留与本地 Web 控制面调度控制器（对应 Java 工程中的 `com.aurora.client.controller.background` 包）。
//!
//! 桌面客户端后台运行时：在原生窗口隐藏时保持进程存活，提供仅限本机回环的
//! 浏览器 UI，并管理全局显隐热键。刻意不依赖 `crate::app`，以便生命周期逻辑
//! 能独立于 egui UI 代码进行单元测试与评审。


use std::{ // 引入模块 std::
    collections::VecDeque, // 字段/参数 collections
    process::Command, // 字段/参数 process
    sync::{Arc, Mutex}, // 字段/参数 sync
}; // 结束代码块

pub use aurora_client_core::contract::{ // 引入模块 aurora_client_core::contract::
    BackgroundConfig, BackgroundStatus, FramePacket, UiCommand, UiRuntimeSnapshot, UiSnapshot, // 构造或分支 BackgroundConfig
}; // 结束代码块

struct RuntimeInner { // 定义结构体 RuntimeInner
    shared: Arc<crate::controller::background::web_controller::SharedState>, // 字段/参数 shared
    config: BackgroundConfig, // 字段/参数 config
    server: Option<crate::controller::background::web_controller::WebServer>, // 字段/参数 server
    hotkey: Option<crate::controller::background::hotkey::GlobalHotkey>, // 字段/参数 hotkey
    repaint: Arc<dyn Fn() + Send + Sync>, // 字段/参数 repaint
    web_error: Option<String>, // 字段/参数 web_error
} // 结束代码块

/// 持有本地浏览器 UI 服务器与全局热键线程。
///
/// 销毁该运行时会同时停止两者。egui 应用在启动时创建一个实例，并在每帧
/// 将 `take_commands()` 的结果转发至事件循环。
pub struct BackgroundRuntime { // 定义结构体 BackgroundRuntime
    inner: Mutex<RuntimeInner>, // 字段/参数 inner
} // 结束代码块

impl BackgroundRuntime { // 实现方法或特征
    pub fn start(config: BackgroundConfig, repaint: impl Fn() + Send + Sync + 'static) -> Self { // 定义公开函数 start
        let repaint = Arc::new(repaint); // 绑定变量 repaint
        let shared = Arc::new(crate::controller::background::web_controller::SharedState::new(repaint.clone())); // 绑定变量 shared
        let mut inner = RuntimeInner { // 声明可变变量 inner
            shared, // 传入或列举 shared
            config: BackgroundConfig::default(), // 字段/参数 config
            server: None, // 字段/参数 server
            hotkey: None, // 字段/参数 hotkey
            repaint, // 传入或列举 repaint
            web_error: None, // 字段/参数 web_error
        }; // 结束代码块
        Self::apply_inner(&mut inner, config); // 执行语句
        Self { // 构造或分支 Self
            inner: Mutex::new(inner), // 字段/参数 inner
        } // 结束代码块
    } // 结束代码块

    pub fn apply(&self, config: BackgroundConfig) { // 定义公开函数 apply
        let mut inner = self.inner.lock().expect("background runtime poisoned"); // 声明可变变量 inner
        Self::apply_inner(&mut inner, config); // 执行语句
    } // 结束代码块

    fn apply_inner(inner: &mut RuntimeInner, config: BackgroundConfig) { // 定义函数 apply_inner
        let config = config.normalized(); // 绑定变量 config
        let web_changed = inner.server.is_none() // 绑定变量 web_changed
            || inner.config.web_ui_enabled != config.web_ui_enabled // 执行语句
            || inner.config.web_ui_port != config.web_ui_port; // 执行语句
        let hotkey_changed = // 绑定变量 hotkey_changed
            inner.hotkey.is_none() || inner.config.global_hotkey != config.global_hotkey; // 执行语句

        if web_changed { // 条件判断
            inner.server = None; // 赋值 inner.server
            inner.web_error = None; // 赋值 inner.web_error
            if config.web_ui_enabled { // 条件判断
                match crate::controller::background::web_controller::WebServer::start(config.web_ui_port, inner.shared.clone()) { // 模式匹配分支
                    Ok(server) => inner.server = Some(server), // 返回成功结果
                    Err(error) => inner.web_error = Some(error), // 返回错误结果
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块

        if hotkey_changed { // 条件判断
            inner.hotkey = None; // 赋值 inner.hotkey
            let repaint = inner.repaint.clone(); // 绑定变量 repaint
            let shared = inner.shared.clone(); // 绑定变量 shared
            inner.hotkey = Some(crate::controller::background::hotkey::GlobalHotkey::start( // 赋值 inner.hotkey
                &config.global_hotkey, // 执行语句
                move || { // 执行语句
                    shared.push_command(UiCommand::ToggleWindow); // 执行语句
                    repaint(); // 调用 repaint
                }, // 结束代码块
            )); // 执行语句
        } // 结束代码块

        inner.config = config; // 赋值 inner.config
    } // 结束代码块

    pub fn status(&self) -> BackgroundStatus { // 定义公开函数 status
        let inner = self.inner.lock().expect("background runtime poisoned"); // 绑定变量 inner
        let (hotkey_active, hotkey_error) = inner // 解构绑定变量
            .hotkey // 调用方法 hotkey
            .as_ref() // 调用方法 as_ref
            .map(|hotkey| (hotkey.is_active(), hotkey.error())) // 映射转换值
            .unwrap_or((false, Some("全局快捷键未启动".into()))); // 调用方法 unwrap_or
        BackgroundStatus { // 构造或分支 BackgroundStatus
            web_ui_url: inner.server.as_ref().map(crate::controller::background::web_controller::WebServer::url), // 字段/参数 web_ui_url
            web_ui_error: inner.web_error.clone(), // 字段/参数 web_ui_error
            global_hotkey: inner.config.global_hotkey.clone(), // 字段/参数 global_hotkey
            hotkey_active, // 传入或列举 hotkey_active
            hotkey_error, // 传入或列举 hotkey_error
        } // 结束代码块
    } // 结束代码块

    pub fn publish(&self, mut snapshot: UiSnapshot, window_visible: bool) { // 定义公开函数 publish
        let inner = self.inner.lock().expect("background runtime poisoned"); // 绑定变量 inner
        let (hotkey_active, hotkey_error) = inner // 解构绑定变量
            .hotkey // 调用方法 hotkey
            .as_ref() // 调用方法 as_ref
            .map(|hotkey| (hotkey.is_active(), hotkey.error())) // 映射转换值
            .unwrap_or((false, Some("全局快捷键未启动".into()))); // 调用方法 unwrap_or
        snapshot.ui = UiRuntimeSnapshot { // 赋值 snapshot.ui
            web_ui_url: inner.server.as_ref().map(crate::controller::background::web_controller::WebServer::url), // 字段/参数 web_ui_url
            web_ui_error: inner.web_error.clone(), // 字段/参数 web_ui_error
            web_ui_enabled: inner.config.web_ui_enabled, // 字段/参数 web_ui_enabled
            web_ui_port: inner.config.web_ui_port, // 字段/参数 web_ui_port
            global_hotkey: inner.config.global_hotkey.clone(), // 字段/参数 global_hotkey
            hotkey_active, // 传入或列举 hotkey_active
            hotkey_error, // 传入或列举 hotkey_error
            run_in_background: inner.config.run_in_background, // 字段/参数 run_in_background
            window_visible, // 传入或列举 window_visible
        }; // 结束代码块
        inner.shared.publish_snapshot(snapshot); // 执行语句
    } // 结束代码块

    pub fn publish_frame(&self, frame: FramePacket) { // 定义公开函数 publish_frame
        self.inner // 执行语句
            .lock() // 调用方法 lock
            .expect("background runtime poisoned") // 提取结果值
            .shared // 调用方法 shared
            .publish_frame(frame); // 调用方法 publish_frame
    } // 结束代码块

    pub fn has_active_web_viewer(&self) -> bool { // 定义公开函数 has_active_web_viewer
        self.inner // 执行语句
            .lock() // 调用方法 lock
            .expect("background runtime poisoned") // 提取结果值
            .shared // 调用方法 shared
            .has_active_viewer() // 调用方法 has_active_viewer
    } // 结束代码块

    pub fn clear_frame(&self) { // 定义公开函数 clear_frame
        self.inner // 执行语句
            .lock() // 调用方法 lock
            .expect("background runtime poisoned") // 提取结果值
            .shared // 调用方法 shared
            .clear_frame(); // 调用方法 clear_frame
    } // 结束代码块

    pub fn take_commands(&self) -> VecDeque<UiCommand> { // 定义公开函数 take_commands
        self.inner // 执行语句
            .lock() // 调用方法 lock
            .expect("background runtime poisoned") // 提取结果值
            .shared // 调用方法 shared
            .take_commands() // 调用方法 take_commands
    } // 结束代码块
} // 结束代码块

/// 在系统默认浏览器中打开 URL。供“打开浏览器 UI”按钮使用。
pub fn open_url(url: &str) -> std::io::Result<()> { // 定义公开函数 open_url
    #[cfg(target_os = "windows")] // 条件编译属性
    { // 开始代码块
        Command::new("cmd") // 执行语句
            .args(["/C", "start", "", url]) // 调用方法 args
            .spawn() // 调用方法 spawn
            .map(|_| ()) // 映射转换值
    } // 结束代码块
    #[cfg(target_os = "macos")] // 条件编译属性
    { // 开始代码块
        Command::new("open").arg(url).spawn().map(|_| ()) // 执行语句
    } // 结束代码块
    #[cfg(all(unix, not(target_os = "macos")))] // 条件编译属性
    { // 开始代码块
        Command::new("xdg-open").arg(url).spawn().map(|_| ()) // 执行语句
    } // 结束代码块
} // 结束代码块

pub fn is_native_window_minimized(hwnd: Option<isize>) -> bool { // 定义公开函数 is_native_window_minimized
    #[cfg(target_os = "windows")] // 条件编译属性
    { // 开始代码块
        use windows_sys::Win32::Foundation::HWND; // 引入模块 windows_sys::Win32::Foundation::HWND
        use windows_sys::Win32::UI::WindowsAndMessaging::IsIconic; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...
        let Some(hwnd) = hwnd else { // 绑定变量 Some
            return false; // 返回结果
        }; // 结束代码块
        unsafe { IsIconic(hwnd as HWND) != 0 } // 不安全代码块
    } // 结束代码块
    #[cfg(not(target_os = "windows"))] // 条件编译属性
    { // 开始代码块
        let _ = hwnd; // 绑定变量 _
        false // 布尔常量值
    } // 结束代码块
} // 结束代码块

pub fn is_native_window_visible(hwnd: Option<isize>) -> bool { // 定义公开函数 is_native_window_visible
    #[cfg(target_os = "windows")] // 条件编译属性
    { // 开始代码块
        use windows_sys::Win32::Foundation::HWND; // 引入模块 windows_sys::Win32::Foundation::HWND
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...
        let Some(hwnd) = hwnd else { // 绑定变量 Some
            return false; // 返回结果
        }; // 结束代码块
        unsafe { IsWindowVisible(hwnd as HWND) != 0 } // 不安全代码块
    } // 结束代码块
    #[cfg(not(target_os = "windows"))] // 条件编译属性
    { // 开始代码块
        let _ = hwnd; // 绑定变量 _
        false // 布尔常量值
    } // 结束代码块
} // 结束代码块

/// 将最小化窗口从任务栏和 Alt-Tab 中隐藏，同时保留 egui 的最小化重绘循环。
/// 使用 `SW_HIDE` 隐藏会中断重绘投递，从而导致浏览器命令也无法送达应用。
pub fn set_native_taskbar_visibility(hwnd: Option<isize>, visible: bool) { // 定义公开函数 set_native_taskbar_visibility
    #[cfg(target_os = "windows")] // 条件编译属性
    { // 开始代码块
        use windows_sys::Win32::Foundation::HWND; // 引入模块 windows_sys::Win32::Foundation::HWND
        use windows_sys::Win32::UI::WindowsAndMessaging::{ // 引入模块 windows_sys::Win32::UI::WindowsAndMes...
            GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED, // 构造或分支 GetWindowLongPtrW
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW, // 构造或分支 SWP_NOACTIVATE
            WS_EX_TOOLWINDOW, // 构造或分支 WS_EX_TOOLWINDOW
        }; // 结束代码块
        let Some(hwnd) = hwnd else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        unsafe { // 不安全代码块
            let hwnd = hwnd as HWND; // 绑定变量 hwnd
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32; // 绑定变量 style
            let style = if visible { // 绑定变量 style
                (style & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW // 执行语句
            } else { // 否则分支
                (style & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW // 执行语句
            }; // 结束代码块
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style as isize); // 调用 SetWindowLongPtrW
            SetWindowPos( // 调用 SetWindowPos
                hwnd, // 传入或列举 hwnd
                std::ptr::null_mut(), // 字段/参数 std
                0, // 执行语句
                0, // 执行语句
                0, // 执行语句
                0, // 执行语句
                SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER, // 执行语句
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块
    #[cfg(not(target_os = "windows"))] // 条件编译属性
    { // 开始代码块
        let _ = (hwnd, visible); // 绑定变量 _
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use aurora_client_core::contract::{DEFAULT_GLOBAL_HOTKEY, DEFAULT_WEB_UI_PORT}; // 引入模块 aurora_client_core::contract::

    #[test] // 单元测试用例标记
    fn background_default_keeps_process_alive_and_web_enabled() { // 定义函数 background_default_keeps_process_alive_and_web_enabled
        let config = BackgroundConfig::default(); // 绑定变量 config
        assert!(config.run_in_background); // 断言校验结果
        assert!(config.web_ui_enabled); // 断言校验结果
        assert_eq!(config.web_ui_port, DEFAULT_WEB_UI_PORT); // 断言校验结果
        assert_eq!(config.global_hotkey, DEFAULT_GLOBAL_HOTKEY); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn background_config_is_normalized() { // 定义函数 background_config_is_normalized
        let config = BackgroundConfig { // 绑定变量 config
            web_ui_port: 80, // 字段/参数 web_ui_port
            global_hotkey: "  ".into(), // 字段/参数 global_hotkey
            ..BackgroundConfig::default() // 链式调用
        } // 结束代码块
        .normalized(); // 调用方法 normalized
        assert_eq!(config.web_ui_port, 1024); // 断言校验结果
        assert_eq!(config.global_hotkey, DEFAULT_GLOBAL_HOTKEY); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn ui_commands_round_trip_through_json() { // 定义函数 ui_commands_round_trip_through_json
        let command = UiCommand::PointerMove { x: 0.25, y: 0.75 }; // 绑定变量 command
        let json = serde_json::to_string(&command).unwrap(); // 绑定变量 json
        assert!(json.contains("\"type\":\"pointer_move\"")); // 断言校验结果
        let back: UiCommand = serde_json::from_str(&json).unwrap(); // 绑定变量 back
        assert!(matches!( // 断言校验结果
            back, // 传入或列举 back
            UiCommand::PointerMove { x, y } if (x - 0.25).abs() < f64::EPSILON && (y - 0.75).abs() < f64::EPSILON // 执行语句
        )); // 执行语句
    } // 结束代码块
} // 结束代码块
