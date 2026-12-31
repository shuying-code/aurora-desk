//! 客户端日志与崩溃记录配置（对应 Java 工程中的 `com.aurora.client.config` 包）。

//! 客户端文件日志。
//!
//! 桌面客户端以 GUI 子系统运行，没有控制台窗口可以看日志，因此统一写到文件：
//!
//! - 默认目录：Windows `%APPDATA%\AuroraDesk\logs`，macOS `~/Library/Logs/AuroraDesk`，
//!   Linux `$XDG_STATE_HOME/aurora-desk/logs`（缺省 `~/.local/state/aurora-desk/logs`）；
//! - 文件名固定 `aurora-client.log`；启动时若已超过 [`MAX_LOG_BYTES`]，先轮转为
//!   `aurora-client.log.1`（只保留一份备份）再继续写；
//! - 指定位置：命令行 `--log-file <路径>` / `--log-dir <目录>` 优先，其次环境变量
//!   `AURORA_LOG_FILE` / `AURORA_LOG_DIR`；（中文说明：文件）
//! - 过滤规则沿用 `RUST_LOG`，默认 `aurora_client=info,warn`；
//! - 进程若附着在控制台（开发机从终端启动）则同时回显到 stderr。

use std::fs::{self, File, OpenOptions}; // 引入模块 std::fs::
use std::io::{self, Write}; // 引入模块 std::io::
use std::path::{Path, PathBuf}; // 引入模块 std::path::
use std::sync::Once; // 引入模块 std::sync::Once

/// 日志文件名；`--log-dir` / `AURORA_LOG_DIR` 只改目录，文件名保持固定。
pub const LOG_FILE_NAME: &str = "aurora-client.log"; // 定义常量 LOG_FILE_NAME

/// 崩溃报告单独存放，以免被常规日志轮转覆盖。
pub const CRASH_LOG_FILE_NAME: &str = "aurora-client-crash.log"; // 定义常量 CRASH_LOG_FILE_NAME

/// 单个日志文件的大小上限，超过后在下次启动时轮转。
const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024; // 定义常量 MAX_LOG_BYTES

const DEFAULT_FILTER: &str = "aurora_client_lib=info,aurora_client=info,warn"; // 定义常量 DEFAULT_FILTER

/// 初始化日志，返回实际写入的日志文件路径。
///
/// 日志文件不可创建（例如目录只读）时退回 stderr，不阻断客户端启动。
pub fn init() -> Option<PathBuf> { // 定义公开函数 init
    let path = resolve_log_path(); // 绑定变量 path
    let writer = path.as_deref().and_then(open_log_file); // 绑定变量 writer
    let mut builder = // 声明可变变量 builder
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(DEFAULT_FILTER)); // 字段/参数 env_logger
    match writer { // 模式匹配分支
        Some(writer) => { // 构造有值选项
            builder.target(env_logger::Target::Pipe(Box::new(writer))); // 执行语句
            builder.init(); // 执行语句
            path // 执行语句
        } // 结束代码块
        None => { // 匹配分支处理
            builder.init(); // 执行语句
            None // 空选项值
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 安装 panic 钩子，将 panic 载荷、位置、线程及回溯信息追加写入
/// [`CRASH_LOG_FILE_NAME`]。此处不使用常规日志器，因为 panic 可能发生在
/// 日志初始化之前或其内部。
pub fn install_panic_hook() { // 定义公开函数 install_panic_hook
    static INSTALLED: Once = Once::new(); // 定义静态变量 INSTALLED
    INSTALLED.call_once(|| { // 执行语句
        let previous = std::panic::take_hook(); // 绑定变量 previous
        std::panic::set_hook(Box::new(move |info| { // 字段/参数 std
            if let Some(path) = crash_log_path() { // 模式匹配条件分支
                if let Some(parent) = path.parent() { // 模式匹配条件分支
                    let _ = fs::create_dir_all(parent); // 绑定变量 _
                } // 结束代码块
                if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) { // 模式匹配条件分支
                    let _ = file.write_all(panic_report(info).as_bytes()); // 绑定变量 _
                    let _ = file.flush(); // 绑定变量 _
                } // 结束代码块
            } // 结束代码块
            previous(info); // 调用 previous
        })); // 执行语句
    }); // 结束代码块
} // 结束代码块

/// 独立崩溃日志的存放位置；遵循与常规客户端日志相同的目录覆盖规则。
pub fn crash_log_path() -> Option<PathBuf> { // 定义公开函数 crash_log_path
    let log = resolve_log_path()?; // 绑定变量 log
    Some( // 构造有值选项
        log.parent() // 执行语句
            .unwrap_or_else(|| Path::new(".")) // 调用方法 unwrap_or_else
            .join(CRASH_LOG_FILE_NAME), // 调用方法 join
    ) // 结束代码块
} // 结束代码块

fn panic_report(info: &std::panic::PanicHookInfo<'_>) -> String { // 定义函数 panic_report
    let thread = std::thread::current(); // 绑定变量 thread
    let thread = thread.name().unwrap_or("<unnamed>"); // 绑定变量 thread
    let message = info // 绑定变量 message
        .payload() // 调用方法 payload
        .downcast_ref::<&str>() // 调用方法 downcast_ref
        .copied() // 调用方法 copied
        .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str)) // 调用方法 or_else
        .unwrap_or("<non-string panic payload>"); // 调用方法 unwrap_or
    let location = info // 绑定变量 location
        .location() // 调用方法 location
        .map(|location| location.to_string()) // 映射转换值
        .unwrap_or_else(|| "<unknown>".to_owned()); // 调用方法 unwrap_or_else
    format!( // 格式化字符串
        "\n=== Aurora Desk panic ===\nthread: {thread}\nlocation: {location}\nmessage: {message}\nbacktrace:\n{}\n", // 执行语句
        std::backtrace::Backtrace::force_capture() // 字段/参数 std
    ) // 结束代码块
} // 结束代码块

/// 解析日志文件路径：命令行 > 环境变量 > 平台默认目录。
pub fn resolve_log_path() -> Option<PathBuf> { // 定义公开函数 resolve_log_path
    let (cli_file, cli_dir) = parse_cli_overrides(); // 解构绑定变量
    if let Some(path) = cli_file.or_else(|| env_path("AURORA_LOG_FILE")) { // 模式匹配条件分支
        return Some(path); // 返回结果
    } // 结束代码块
    let dir = cli_dir // 绑定变量 dir
        .or_else(|| env_path("AURORA_LOG_DIR")) // 调用方法 or_else
        .or_else(default_log_dir)?; // 调用方法 or_else
    Some(dir.join(LOG_FILE_NAME)) // 构造有值选项
} // 结束代码块

fn parse_cli_overrides() -> (Option<PathBuf>, Option<PathBuf>) { // 定义函数 parse_cli_overrides
    let mut file = None; // 声明可变变量 file
    let mut dir = None; // 声明可变变量 dir
    let mut args = std::env::args_os().skip(1); // 声明可变变量 args
    while let Some(arg) = args.next() { // 模式匹配循环
        match arg.to_str() { // 模式匹配分支
            Some("--log-file") => file = args.next().map(PathBuf::from), // 构造有值选项
            Some("--log-dir") => dir = args.next().map(PathBuf::from), // 构造有值选项
            _ => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
    (clean_path(file), clean_path(dir)) // 执行语句
} // 结束代码块

fn env_path(name: &str) -> Option<PathBuf> { // 定义函数 env_path
    clean_path(std::env::var_os(name).map(PathBuf::from)) // 调用 clean_path
} // 结束代码块

/// 去掉用户手输路径时常见的首尾空白与成对引号，空路径视为未设置。
fn clean_path(path: Option<PathBuf>) -> Option<PathBuf> { // 定义函数 clean_path
    let path = path?; // 绑定变量 path
    let Some(text) = path.to_str() else { // 绑定变量 Some
        return Some(path); // 返回结果
    }; // 结束代码块
    let trimmed = text.trim(); // 绑定变量 trimmed
    let trimmed = trimmed // 绑定变量 trimmed
        .strip_prefix('"') // 调用方法 strip_prefix
        .and_then(|rest| rest.strip_suffix('"')) // 映射转换值
        .or_else(|| { // 调用方法 or_else
            trimmed // 执行语句
                .strip_prefix('\'') // 调用方法 strip_prefix
                .and_then(|rest| rest.strip_suffix('\'')) // 映射转换值
        }) // 结束代码块
        .unwrap_or(trimmed) // 调用方法 unwrap_or
        .trim(); // 调用方法 trim
    if trimmed.is_empty() { // 条件判断
        None // 空选项值
    } else { // 否则分支
        Some(PathBuf::from(trimmed)) // 构造有值选项
    } // 结束代码块
} // 结束代码块

#[cfg(target_os = "windows")] // 条件编译属性
fn default_log_dir() -> Option<PathBuf> { // 定义函数 default_log_dir
    let base = std::env::var_os("APPDATA")?; // 绑定变量 base
    Some(PathBuf::from(base).join("AuroraDesk").join("logs")) // 构造有值选项
} // 结束代码块

#[cfg(target_os = "macos")] // 条件编译属性
fn default_log_dir() -> Option<PathBuf> { // 定义函数 default_log_dir
    let home = std::env::var_os("HOME")?; // 绑定变量 home
    Some( // 构造有值选项
        PathBuf::from(home) // 执行语句
            .join("Library") // 调用方法 join
            .join("Logs") // 调用方法 join
            .join("AuroraDesk"), // 调用方法 join
    ) // 结束代码块
} // 结束代码块

#[cfg(all(unix, not(target_os = "macos")))] // 条件编译属性
fn default_log_dir() -> Option<PathBuf> { // 定义函数 default_log_dir
    let base = std::env::var_os("XDG_STATE_HOME") // 绑定变量 base
        .map(PathBuf::from) // 映射转换值
        .or_else(|| { // 调用方法 or_else
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("state")) // 字段/参数 std
        })?; // 错误向上传播
    Some(base.join("aurora-desk").join("logs")) // 构造有值选项
} // 结束代码块

fn open_log_file(path: &Path) -> Option<LogWriter> { // 定义函数 open_log_file
    if let Some(parent) = path.parent() { // 模式匹配条件分支
        fs::create_dir_all(parent).ok()?; // 字段/参数 fs
    } // 结束代码块
    rotate_if_needed(path); // 调用 rotate_if_needed
    let file = OpenOptions::new() // 绑定变量 file
        .create(true) // 调用方法 create
        .append(true) // 调用方法 append
        .open(path) // 调用方法 open
        .ok()?; // 调用方法 ok
    Some(LogWriter { // 构造有值选项
        file, // 传入或列举 file
        console: console_attached(), // 字段/参数 console
    }) // 结束代码块
} // 结束代码块

fn rotate_if_needed(path: &Path) { // 定义函数 rotate_if_needed
    let oversized = fs::metadata(path) // 绑定变量 oversized
        .map(|meta| meta.len() > MAX_LOG_BYTES) // 映射转换值
        .unwrap_or(false); // 调用方法 unwrap_or
    if !oversized { // 条件判断
        return; // 返回结果
    } // 结束代码块
    let mut backup = path.as_os_str().to_os_string(); // 声明可变变量 backup
    backup.push(".1"); // 执行语句
    let backup = PathBuf::from(backup); // 绑定变量 backup
    let _ = fs::remove_file(&backup); // 绑定变量 _
    let _ = fs::rename(path, &backup); // 绑定变量 _
} // 结束代码块

/// 有控制台时双写 stderr，方便开发机终端直接看日志；双击启动没有控制台只写文件。
fn console_attached() -> bool { // 定义函数 console_attached
    #[cfg(windows)] // 条件编译属性
    { // 开始代码块
        unsafe { !windows_sys::Win32::System::Console::GetConsoleWindow().is_null() } // 不安全代码块
    } // 结束代码块
    #[cfg(not(windows))] // 条件编译属性
    { // 开始代码块
        true // 布尔常量值
    } // 结束代码块
} // 结束代码块

struct LogWriter { // 定义结构体 LogWriter
    file: File, // 字段/参数 file
    console: bool, // 字段/参数 console
} // 结束代码块

impl Write for LogWriter { // 实现方法或特征
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> { // 定义函数 write
        if self.console { // 条件判断
            let _ = io::stderr().write_all(buf); // 绑定变量 _
        } // 结束代码块
        self.file.write_all(buf)?; // 错误向上传播
        Ok(buf.len()) // 返回成功结果
    } // 结束代码块

    fn flush(&mut self) -> io::Result<()> { // 定义函数 flush
        if self.console { // 条件判断
            let _ = io::stderr().flush(); // 绑定变量 _
        } // 结束代码块
        self.file.flush() // 执行语句
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn log_file_name_is_stable() { // 定义函数 log_file_name_is_stable
        assert_eq!(LOG_FILE_NAME, "aurora-client.log"); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn clean_path_trims_quotes_and_blank_values() { // 定义函数 clean_path_trims_quotes_and_blank_values
        assert_eq!( // 断言校验结果
            clean_path(Some(PathBuf::from("  \"D:\\logs\\aurora\" "))), // 调用 clean_path
            Some(PathBuf::from("D:\\logs\\aurora")) // 构造有值选项
        ); // 执行语句
        assert_eq!(clean_path(Some(PathBuf::from("   "))), None); // 断言校验结果
        assert_eq!(clean_path(None), None); // 断言校验结果
    } // 结束代码块
} // 结束代码块
