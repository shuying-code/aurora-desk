//! 客户端文件日志。
//!
//! 桌面客户端以 GUI 子系统运行，没有控制台窗口可以看日志，因此统一写到文件：
//!
//! - 默认目录：Windows `%APPDATA%\AuroraDesk\logs`，macOS `~/Library/Logs/AuroraDesk`，
//!   Linux `$XDG_STATE_HOME/aurora-desk/logs`（缺省 `~/.local/state/aurora-desk/logs`）；
//! - 文件名固定 `aurora-client.log`；启动时若已超过 [`MAX_LOG_BYTES`]，先轮转为
//!   `aurora-client.log.1`（只保留一份备份）再继续写；
//! - 指定位置：命令行 `--log-file <路径>` / `--log-dir <目录>` 优先，其次环境变量
//!   `AURORA_LOG_FILE` / `AURORA_LOG_DIR`；
//! - 过滤规则沿用 `RUST_LOG`，默认 `aurora_client=info,warn`；
//! - 进程若附着在控制台（开发机从终端启动）则同时回显到 stderr。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Once;

/// 日志文件名；`--log-dir` / `AURORA_LOG_DIR` 只改目录，文件名保持固定。
pub const LOG_FILE_NAME: &str = "aurora-client.log";

/// Panic reports are kept separately so they survive normal log rotation.
pub const CRASH_LOG_FILE_NAME: &str = "aurora-client-crash.log";

/// 单个日志文件的大小上限，超过后在下次启动时轮转。
const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;

const DEFAULT_FILTER: &str = "aurora_client_lib=info,aurora_client=info,warn";

/// 初始化日志，返回实际写入的日志文件路径。
///
/// 日志文件不可创建（例如目录只读）时退回 stderr，不阻断客户端启动。
pub fn init() -> Option<PathBuf> {
    let path = resolve_log_path();
    let writer = path.as_deref().and_then(open_log_file);
    let mut builder =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(DEFAULT_FILTER));
    match writer {
        Some(writer) => {
            builder.target(env_logger::Target::Pipe(Box::new(writer)));
            builder.init();
            path
        }
        None => {
            builder.init();
            None
        }
    }
}

/// Installs a panic hook that appends the panic payload, location, thread and
/// backtrace to [`CRASH_LOG_FILE_NAME`]. The normal logger is not used here
/// because a panic may happen before logging is initialized or inside it.
pub fn install_panic_hook() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let Some(path) = crash_log_path() {
                if let Some(parent) = path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
                    let _ = file.write_all(panic_report(info).as_bytes());
                    let _ = file.flush();
                }
            }
            previous(info);
        }));
    });
}

/// Location of the crash-only log; follows the same directory overrides as
/// the regular client log.
pub fn crash_log_path() -> Option<PathBuf> {
    let log = resolve_log_path()?;
    Some(
        log.parent()
            .unwrap_or_else(|| Path::new("."))
            .join(CRASH_LOG_FILE_NAME),
    )
}

fn panic_report(info: &std::panic::PanicHookInfo<'_>) -> String {
    let thread = std::thread::current();
    let thread = thread.name().unwrap_or("<unnamed>");
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
        .unwrap_or("<non-string panic payload>");
    let location = info
        .location()
        .map(|location| location.to_string())
        .unwrap_or_else(|| "<unknown>".to_owned());
    format!(
        "\n=== Aurora Desk panic ===\nthread: {thread}\nlocation: {location}\nmessage: {message}\nbacktrace:\n{}\n",
        std::backtrace::Backtrace::force_capture()
    )
}

/// 解析日志文件路径：命令行 > 环境变量 > 平台默认目录。
pub fn resolve_log_path() -> Option<PathBuf> {
    let (cli_file, cli_dir) = parse_cli_overrides();
    if let Some(path) = cli_file.or_else(|| env_path("AURORA_LOG_FILE")) {
        return Some(path);
    }
    let dir = cli_dir
        .or_else(|| env_path("AURORA_LOG_DIR"))
        .or_else(default_log_dir)?;
    Some(dir.join(LOG_FILE_NAME))
}

fn parse_cli_overrides() -> (Option<PathBuf>, Option<PathBuf>) {
    let mut file = None;
    let mut dir = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--log-file") => file = args.next().map(PathBuf::from),
            Some("--log-dir") => dir = args.next().map(PathBuf::from),
            _ => {}
        }
    }
    (clean_path(file), clean_path(dir))
}

fn env_path(name: &str) -> Option<PathBuf> {
    clean_path(std::env::var_os(name).map(PathBuf::from))
}

/// 去掉用户手输路径时常见的首尾空白与成对引号，空路径视为未设置。
fn clean_path(path: Option<PathBuf>) -> Option<PathBuf> {
    let path = path?;
    let Some(text) = path.to_str() else {
        return Some(path);
    };
    let trimmed = text.trim();
    let trimmed = trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
        })
        .unwrap_or(trimmed)
        .trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

#[cfg(target_os = "windows")]
fn default_log_dir() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(base).join("AuroraDesk").join("logs"))
}

#[cfg(target_os = "macos")]
fn default_log_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Logs")
            .join("AuroraDesk"),
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
fn default_log_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("state"))
        })?;
    Some(base.join("aurora-desk").join("logs"))
}

fn open_log_file(path: &Path) -> Option<LogWriter> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ok()?;
    }
    rotate_if_needed(path);
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()?;
    Some(LogWriter {
        file,
        console: console_attached(),
    })
}

fn rotate_if_needed(path: &Path) {
    let oversized = fs::metadata(path)
        .map(|meta| meta.len() > MAX_LOG_BYTES)
        .unwrap_or(false);
    if !oversized {
        return;
    }
    let mut backup = path.as_os_str().to_os_string();
    backup.push(".1");
    let backup = PathBuf::from(backup);
    let _ = fs::remove_file(&backup);
    let _ = fs::rename(path, &backup);
}

/// 有控制台时双写 stderr，方便开发机终端直接看日志；双击启动没有控制台只写文件。
fn console_attached() -> bool {
    #[cfg(windows)]
    {
        unsafe { !windows_sys::Win32::System::Console::GetConsoleWindow().is_null() }
    }
    #[cfg(not(windows))]
    {
        true
    }
}

struct LogWriter {
    file: File,
    console: bool,
}

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.console {
            let _ = io::stderr().write_all(buf);
        }
        self.file.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.console {
            let _ = io::stderr().flush();
        }
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_file_name_is_stable() {
        assert_eq!(LOG_FILE_NAME, "aurora-client.log");
    }

    #[test]
    fn clean_path_trims_quotes_and_blank_values() {
        assert_eq!(
            clean_path(Some(PathBuf::from("  \"D:\\logs\\aurora\" "))),
            Some(PathBuf::from("D:\\logs\\aurora"))
        );
        assert_eq!(clean_path(Some(PathBuf::from("   "))), None);
        assert_eq!(clean_path(None), None);
    }
}
