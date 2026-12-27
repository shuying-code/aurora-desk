//! 开机自启动管理控制器（对应 Java 工程中的 `com.aurora.client.controller.background` 包）。
//!
//! 桌面客户端登录自启动注册：注册为在用户登录时以隐藏模式（`--hidden`）启动，
//! 直接驻留托盘并沿用已持久化的共享会话行为。

/// 根据 `enabled` 同步登录自启动注册状态。该操作幂等；失败会以错误返回，
/// 供 UI 提示用户而不会导致崩溃。
pub fn apply(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let _ = enabled;
        return Ok(());
    }
    #[cfg(not(target_os = "android"))]
    {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let mut builder = auto_launch::AutoLaunchBuilder::new();
        builder
            .set_app_name("Aurora Desk")
            .set_app_path(&executable.to_string_lossy())
            .set_args(&["--hidden"]);
        let launcher = builder.build().map_err(|error| error.to_string())?;
        let result = if enabled {
            launcher.enable()
        } else {
            launcher.disable()
        };
        result.map_err(|error| error.to_string())
    }
}
