//! 远程会话权限策略与进程启动权限引导服务（对应 Java 工程中的 `com.aurora.client.service.host` 包）。
//!
//! 操作系统授权弹窗仅在进程启动时请求一次。运行时路径仅查询既有授权状态，
//! 因此被控端会话重连或收到首次远程输入时不会再次弹出提示。

use std::sync::Once;

/// 向操作系统请求本进程可能需要的全部权限。
///
/// 该调用在进程生命周期内是幂等的。`screen_capture` 与 `input_control` 对应
/// macOS 隐私授权；`elevated_input` 用于预启动 Windows UAC 输入辅助进程。
pub fn request_startup_permissions(
    screen_capture: bool,
    input_control: bool,
    elevated_input: bool,
) {
    static REQUESTED: Once = Once::new();
    REQUESTED.call_once(|| {
        crate::infrastructure::system::platform::request_startup_access(screen_capture, input_control);
        #[cfg(windows)]
        if elevated_input {
            crate::infrastructure::system::elevated::request_startup();
            crate::infrastructure::system::secure::request_startup(true);
        }
        #[cfg(not(windows))]
        let _ = elevated_input;
    });
}
