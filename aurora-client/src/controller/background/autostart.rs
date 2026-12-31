//! 开机自启动管理控制器（对应 Java 工程中的 `com.aurora.client.controller.background` 包）。
//!
//! 桌面客户端登录自启动注册：注册为在用户登录时以隐藏模式（`--hidden`）启动，
//! 直接驻留托盘并沿用已持久化的共享会话行为。

/// 根据 `enabled` 同步登录自启动注册状态。该操作幂等；失败会以错误返回，
/// 供 UI 提示用户而不会导致崩溃。
pub fn apply(enabled: bool) -> Result<(), String> { // 定义公开函数 apply
    #[cfg(target_os = "android")] // 条件编译属性
    { // 开始代码块
        let _ = enabled; // 绑定变量 _
        return Ok(()); // 返回结果
    } // 结束代码块
    #[cfg(not(target_os = "android"))] // 条件编译属性
    { // 开始代码块
        let executable = std::env::current_exe().map_err(|error| error.to_string())?; // 绑定变量 executable
        let mut builder = auto_launch::AutoLaunchBuilder::new(); // 声明可变变量 builder
        builder // 执行语句
            .set_app_name("Aurora Desk") // 调用方法 set_app_name
            .set_app_path(&executable.to_string_lossy()) // 调用方法 set_app_path
            .set_args(&["--hidden"]); // 调用方法 set_args
        let launcher = builder.build().map_err(|error| error.to_string())?; // 绑定变量 launcher
        let result = if enabled { // 绑定变量 result
            launcher.enable() // 执行语句
        } else { // 否则分支
            launcher.disable() // 执行语句
        }; // 结束代码块
        result.map_err(|error| error.to_string()) // 执行语句
    } // 结束代码块
} // 结束代码块
