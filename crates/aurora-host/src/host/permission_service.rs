//! 远程会话权限策略与进程启动权限引导服务（对应 Java 工程中的 `com.aurora.client.service.host` 包）。
//!
//! 操作系统授权弹窗仅在进程启动时请求一次。运行时路径仅查询既有授权状态，
//! 因此被控端会话重连或收到首次远程输入时不会再次弹出提示。

use std::sync::Once; // 引入模块 std::sync::Once

/// 向操作系统请求本进程可能需要的全部权限。
///
/// 该调用在进程生命周期内是幂等的。`screen_capture` 与 `input_control` 对应
/// macOS 隐私授权；`elevated_input` 用于预启动 Windows UAC 输入辅助进程。
pub fn request_startup_permissions( // 定义公开函数 request_startup_permissions
    screen_capture: bool, // 字段/参数 screen_capture
    input_control: bool, // 字段/参数 input_control
    elevated_input: bool, // 字段/参数 elevated_input
) { // 执行语句
    static REQUESTED: Once = Once::new(); // 定义静态变量 REQUESTED
    REQUESTED.call_once(|| { // 执行语句
        crate::system::platform::request_startup_access(screen_capture, input_control); // 字段/参数 crate
        #[cfg(windows)] // 条件编译属性
        if elevated_input { // 条件判断
            crate::system::elevated::request_startup(); // 字段/参数 crate
            crate::system::secure::request_startup(true); // 字段/参数 crate
        } // 结束代码块
        #[cfg(not(windows))] // 条件编译属性
        let _ = elevated_input; // 绑定变量 _
    }); // 结束代码块
} // 结束代码块
