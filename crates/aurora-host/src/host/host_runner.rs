//! 被控端命令行参数与启动运行服务（对应 Java 工程中的 `com.aurora.client.service.host` 包）。

use crate::host::host_service::{HostConfig, HostSession, HostStatus}; // 引入模块 crate::host::host_service::
use aurora_proto::proto::DEFAULT_PORT; // 引入模块 aurora_proto::proto::DEFAULT_PORT
use clap::Parser; // 引入模块 clap::Parser
use std::io::BufRead; // 引入模块 std::io::BufRead

#[derive(Parser, Debug)] // 派生常用特征实现
#[command(name = "aurora-host", version, about = "Aurora Desk headless host")] // 命令行参数属性
pub struct Args { // 定义结构体 Args
    #[arg(long, default_value = "ws://127.0.0.1:8765")] // 命令行参数属性
    pub relay: String, // 字段/参数 relay
    #[arg(long)] // 命令行参数属性
    pub code: Option<String>, // 字段/参数 code
    #[arg(long, conflicts_with_all = ["password_stdin", "password_file"])] // 命令行参数属性
    pub password: Option<String>, // 字段/参数 password
    #[arg(long, conflicts_with_all = ["password", "password_file"])] // 命令行参数属性
    pub password_stdin: bool, // 字段/参数 password_stdin
    #[arg(long, value_name = "PATH", conflicts_with_all = ["password", "password_stdin"])] // 命令行参数属性
    pub password_file: Option<std::path::PathBuf>, // 字段/参数 password_file
    #[arg(long)] // 命令行参数属性
    pub name: Option<String>, // 字段/参数 name
    #[arg(long)] // 命令行参数属性
    pub monitor: Option<u32>, // 字段/参数 monitor
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u8).range(30..=120))] // 命令行参数属性
    pub fps: u8, // 字段/参数 fps
    #[arg(long)] // 命令行参数属性
    pub no_input: bool, // 字段/参数 no_input
    /// 不请求管理员权限：远程键鼠将无法控制任务管理器等管理员窗口
    #[arg(long)] // 命令行参数属性
    pub no_elevate_input: bool, // 字段/参数 no_elevate_input
    #[arg(long)] // 命令行参数属性
    pub clipboard: bool, // 字段/参数 clipboard
    #[arg(long, value_name = "DIR")] // 命令行参数属性
    pub record: Option<std::path::PathBuf>, // 字段/参数 record
    #[arg(long)] // 命令行参数属性
    pub p2p: Option<String>, // 字段/参数 p2p
    #[arg(long, value_name = "DIR")] // 命令行参数属性
    pub receive_dir: Option<std::path::PathBuf>, // 字段/参数 receive_dir
    #[arg(long, default_value_t = 16)] // 命令行参数属性
    pub receive_quota_gb: u64, // 字段/参数 receive_quota_gb
    #[arg(long, value_name = "DIR")] // 命令行参数属性
    pub share_dir: Option<std::path::PathBuf>, // 字段/参数 share_dir
    #[arg(long)] // 命令行参数属性
    pub show_password: bool, // 字段/参数 show_password
    #[arg(long)] // 命令行参数属性
    pub list_gpus: bool, // 字段/参数 list_gpus
    /// 内部参数：管理员输入助手的回环端口（由主进程自动传入）
    #[arg(long, hide = true)] // 命令行参数属性
    pub input_helper_port: Option<u16>, // 字段/参数 input_helper_port
    /// 内部参数：管理员输入助手的握手令牌（由主进程自动传入）
    #[arg(long, hide = true)] // 命令行参数属性
    pub input_helper_token: Option<String>, // 字段/参数 input_helper_token
    /// 内部参数：发起 UAC 的桌面用户 SID，用于授予安全桌面令牌读取权限
    #[arg(long, hide = true)] // 命令行参数属性
    pub input_helper_user_sid: Option<String>, // 字段/参数 input_helper_user_sid
} // 结束代码块

fn mask_password(password: &str) -> String { // 定义函数 mask_password
    let chars: Vec<char> = password.chars().collect(); // 绑定变量 chars
    if chars.len() < 8 { // 条件判断
        return "*".repeat(8); // 返回结果
    } // 结束代码块
    let mut masked = String::new(); // 声明可变变量 masked
    masked.extend(&chars[..2]); // 执行语句
    masked.push_str(&"*".repeat(chars.len() - 4)); // 执行语句
    masked.extend(&chars[chars.len() - 2..]); // 执行语句
    masked // 执行语句
} // 结束代码块

fn password_line(password: &str, show_password: bool) -> String { // 定义函数 password_line
    if password.is_empty() { // 条件判断
        "(未设置密码)".to_string() // 执行语句
    } else if show_password { // 否则若满足条件
        format!("password: {password}") // 格式化字符串
    } else { // 否则分支
        format!( // 格式化字符串
            "password: {} (masked; use --show-password to reveal)", // 执行语句
            mask_password(password) // 调用 mask_password
        ) // 结束代码块
    } // 结束代码块
} // 结束代码块

pub fn print_gpu_report() { // 定义公开函数 print_gpu_report
    let gpus = aurora_video::gpus(); // 绑定变量 gpus
    if gpus.is_empty() { // 条件判断
        println!("no GPUs detected (falling back to default backend probing)"); // 输出控制台信息
    } else { // 否则分支
        println!("{} GPU(s):", gpus.len()); // 输出控制台信息
        for gpu in gpus { // 遍历循环
            println!("  {gpu}"); // 输出控制台信息
        } // 结束代码块
    } // 结束代码块
    println!("H.264 encode plan:"); // 输出控制台信息
    for backend in aurora_video::encoder_backends(gpus) { // 遍历循环
        match backend.device { // 模式匹配分支
            Some((option, index)) => println!("  {} [-{option} {index}]", backend.codec_name), // 构造有值选项
            None => println!("  {}", backend.codec_name), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
    println!("H.264 decode plan:"); // 输出控制台信息
    for backend in aurora_video::decoder_backends(gpus) { // 遍历循环
        println!("  {}", backend.label()); // 输出控制台信息
    } // 结束代码块
} // 结束代码块

fn clean_password_input(raw: &str) -> String { // 定义函数 clean_password_input
    raw.trim_end_matches(['\r', '\n']).trim().to_string() // 执行语句
} // 结束代码块

fn read_password_stdin() -> anyhow::Result<String> { // 定义函数 read_password_stdin
    let mut line = String::new(); // 声明可变变量 line
    std::io::stdin() // 字段/参数 std
        .lock() // 调用方法 lock
        .read_line(&mut line) // 调用方法 read_line
        .map_err(|err| anyhow::anyhow!("无法从 stdin 读取密码: {err}"))?; // 错误处理与转换
    let password = clean_password_input(&line); // 绑定变量 password
    if password.is_empty() { // 条件判断
        anyhow::bail!("stdin 未提供密码"); // 立即返回错误
    } // 结束代码块
    Ok(password) // 返回成功结果
} // 结束代码块

fn read_password_file(path: &std::path::Path) -> anyhow::Result<String> { // 定义函数 read_password_file
    let raw = std::fs::read_to_string(path) // 绑定变量 raw
        .map_err(|err| anyhow::anyhow!("无法读取密码文件 {}: {err}", path.display()))?; // 错误处理与转换
    let password = clean_password_input(&raw); // 绑定变量 password
    if password.is_empty() { // 条件判断
        anyhow::bail!("密码文件为空: {}", path.display()); // 立即返回错误
    } // 结束代码块
    Ok(password) // 返回成功结果
} // 结束代码块

pub async fn run(args: Args) -> anyhow::Result<()> { // 定义公开异步函数 run
    #[cfg(windows)] // 条件编译属性
    if let Some(port) = args.input_helper_port { // 模式匹配条件分支
        return crate::system::elevated::run_input_helper( // 返回结果
            port, // 传入或列举 port
            args.input_helper_token.as_deref().unwrap_or_default(), // 执行语句
            args.input_helper_user_sid.as_deref(), // 执行语句
        ); // 执行语句
    } // 结束代码块
    #[cfg(not(windows))] // 条件编译属性
    let _ = ( // 绑定变量 _
        &args.input_helper_port, // 执行语句
        &args.input_helper_token, // 执行语句
        &args.input_helper_user_sid, // 执行语句
    ); // 执行语句
    #[cfg(windows)] // 条件编译属性
    crate::system::elevated::ensure_elevated_or_exit(); // 字段/参数 crate
    if args.list_gpus { // 条件判断
        print_gpu_report(); // 调用 print_gpu_report
        return Ok(()); // 返回结果
    } // 结束代码块
    // 独立被控端（以及 `aurora-client host`）在启动时统一申请所需操作系统权限，
    // 后续重连与远程输入仅查询权限状态。
    crate::host::permission_service::request_startup_permissions( // 字段/参数 crate
        true, // 布尔常量值
        !args.no_input, // 执行语句
        !args.no_input && !args.no_elevate_input, // 执行语句
    ); // 执行语句
    for gpu in aurora_video::gpus() { // 遍历循环
        tracing::info!("GPU: {gpu}"); // 记录运行日志
    } // 结束代码块
    let relay = args.relay.clone(); // 绑定变量 relay
    if args.password.is_some() { // 条件判断
        eprintln!( // 输出控制台信息
            "warning: --password is visible in the process list; prefer --password-stdin or --password-file" // 执行语句
        ); // 执行语句
    } // 结束代码块
    let password = if let Some(password) = args.password { // 绑定变量 password
        Some(password) // 构造有值选项
    } else if args.password_stdin { // 否则若满足条件
        Some(read_password_stdin()?) // 构造有值选项
    } else if let Some(path) = args.password_file.as_deref() { // 否则若满足条件
        Some(read_password_file(path)?) // 构造有值选项
    } else { // 否则分支
        None // 空选项值
    }; // 结束代码块
    let mut config = HostConfig { // 声明可变变量 config
        relay_url: relay.clone(), // 字段/参数 relay_url
        code: args.code, // 字段/参数 code
        password, // 传入或列举 password
        monitor_id: args.monitor, // 字段/参数 monitor_id
        quality: 95, // 字段/参数 quality
        max_width: 7680, // 字段/参数 max_width
        target_fps: args.fps, // 字段/参数 target_fps
        allow_input: !args.no_input, // 字段/参数 allow_input
        elevate_input: !args.no_elevate_input, // 字段/参数 elevate_input
        allow_clipboard: args.clipboard, // 字段/参数 allow_clipboard
        record_dir: args.record, // 字段/参数 record_dir
        file_receive_dir: args.receive_dir, // 字段/参数 file_receive_dir
        file_share_dir: args.share_dir, // 字段/参数 file_share_dir
        file_receive_quota_bytes: (args.receive_quota_gb > 0) // 字段/参数 file_receive_quota_bytes
            .then(|| args.receive_quota_gb.saturating_mul(1024 * 1024 * 1024)), // 调用方法 then
        p2p_server: args.p2p, // 字段/参数 p2p_server
        ..HostConfig::default() // 链式调用
    }; // 结束代码块
    if let Some(name) = args.name { // 模式匹配条件分支
        config.device_name = name; // 赋值 config.device_name
    } // 结束代码块
    let session = HostSession::start(config).await?; // 绑定变量 session
    println!("Aurora host started"); // 输出控制台信息
    println!("relay: {}", relay.trim_end_matches('/')); // 输出控制台信息
    println!("session code: {}", session.code()); // 输出控制台信息
    println!("{}", password_line(session.password(), args.show_password)); // 输出控制台信息
    println!("press Ctrl+C to stop"); // 输出控制台信息
    let mut status = session.status_rx(); // 声明可变变量 status
    loop { // 持续循环
        tokio::select! { // 字段/参数 tokio
            _ = tokio::signal::ctrl_c() => break, // 匹配分支处理
            changed = status.changed() => { // 匹配分支处理
                if changed.is_err() { // 条件判断
                    break; // 跳出循环
                } // 结束代码块
                let value = status.borrow().clone(); // 绑定变量 value
                println!("status: {value:?}"); // 输出控制台信息
                if matches!(value, HostStatus::Stopped) { // 条件判断
                    break; // 跳出循环
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    session.stop().await; // 执行语句
    println!("stopped (default relay port {DEFAULT_PORT})"); // 输出控制台信息
    Ok(()) // 返回成功结果
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn default_stdout_does_not_contain_full_password() { // 定义函数 default_stdout_does_not_contain_full_password
        let password = "correct horse battery"; // 绑定变量 password
        let line = password_line(password, false); // 绑定变量 line
        assert!(!line.contains(password)); // 断言校验结果
        assert!(!line.contains("horse")); // 断言校验结果
        assert!(line.contains("co")); // 断言校验结果
        assert!(line.contains("ry")); // 断言校验结果
        assert!(line.contains("masked")); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn explicit_show_password_reveals_exact_value() { // 定义函数 explicit_show_password_reveals_exact_value
        let password = "correct horse battery"; // 绑定变量 password
        assert_eq!( // 断言校验结果
            password_line(password, true), // 调用 password_line
            format!("password: {password}") // 格式化字符串
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn short_values_are_fully_masked() { // 定义函数 short_values_are_fully_masked
        assert_eq!(mask_password("abc"), "********"); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn password_input_trims_only_line_endings_and_surrounding_space() { // 定义函数 password_input_trims_only_line_endings_and_surrounding_space
        assert_eq!( // 断言校验结果
            clean_password_input("correct horse battery\r\n"), // 调用 clean_password_input
            "correct horse battery" // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            clean_password_input("  correct horse battery  \n"), // 调用 clean_password_input
            "correct horse battery" // 执行语句
        ); // 执行语句
        assert_eq!(clean_password_input("\n"), ""); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn password_sources_are_mutually_exclusive() { // 定义函数 password_sources_are_mutually_exclusive
        assert!( // 断言校验结果
            Args::try_parse_from(["aurora-host", "--password", "x", "--password-stdin",]).is_err() // 执行语句
        ); // 执行语句
        assert!(Args::try_parse_from([ // 断言校验结果
            "aurora-host", // 执行语句
            "--password", // 执行语句
            "x", // 执行语句
            "--password-file", // 执行语句
            "p.txt", // 执行语句
        ]) // 执行语句
        .is_err()); // 调用方法 is_err
        assert!(Args::try_parse_from([ // 断言校验结果
            "aurora-host", // 执行语句
            "--password-stdin", // 执行语句
            "--password-file", // 执行语句
            "p.txt", // 执行语句
        ]) // 执行语句
        .is_err()); // 调用方法 is_err
    } // 结束代码块
} // 结束代码块
