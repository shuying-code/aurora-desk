//! 被控端命令行参数与启动运行服务（对应 Java 工程中的 `com.aurora.client.service.host` 包）。

use crate::service::host::host_service::{HostConfig, HostSession, HostStatus};
use aurora_common::proto::DEFAULT_PORT;
use clap::Parser;
use std::io::BufRead;

#[derive(Parser, Debug)]
#[command(name = "aurora-host", version, about = "Aurora Desk headless host")]
pub struct Args {
    #[arg(long, default_value = "ws://127.0.0.1:8765")]
    pub relay: String,
    #[arg(long)]
    pub code: Option<String>,
    #[arg(long, conflicts_with_all = ["password_stdin", "password_file"])]
    pub password: Option<String>,
    #[arg(long, conflicts_with_all = ["password", "password_file"])]
    pub password_stdin: bool,
    #[arg(long, value_name = "PATH", conflicts_with_all = ["password", "password_stdin"])]
    pub password_file: Option<std::path::PathBuf>,
    #[arg(long)]
    pub name: Option<String>,
    #[arg(long)]
    pub monitor: Option<u32>,
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u8).range(30..=120))]
    pub fps: u8,
    #[arg(long)]
    pub no_input: bool,
    /// 不请求管理员权限：远程键鼠将无法控制任务管理器等管理员窗口
    #[arg(long)]
    pub no_elevate_input: bool,
    #[arg(long)]
    pub clipboard: bool,
    #[arg(long, value_name = "DIR")]
    pub record: Option<std::path::PathBuf>,
    #[arg(long)]
    pub p2p: Option<String>,
    #[arg(long, value_name = "DIR")]
    pub receive_dir: Option<std::path::PathBuf>,
    #[arg(long, default_value_t = 16)]
    pub receive_quota_gb: u64,
    #[arg(long, value_name = "DIR")]
    pub share_dir: Option<std::path::PathBuf>,
    #[arg(long)]
    pub show_password: bool,
    #[arg(long)]
    pub list_gpus: bool,
    /// 内部参数：管理员输入助手的回环端口（由主进程自动传入）
    #[arg(long, hide = true)]
    pub input_helper_port: Option<u16>,
    /// 内部参数：管理员输入助手的握手令牌（由主进程自动传入）
    #[arg(long, hide = true)]
    pub input_helper_token: Option<String>,
    /// 内部参数：发起 UAC 的桌面用户 SID，用于授予安全桌面令牌读取权限
    #[arg(long, hide = true)]
    pub input_helper_user_sid: Option<String>,
}

fn mask_password(password: &str) -> String {
    let chars: Vec<char> = password.chars().collect();
    if chars.len() < 8 {
        return "*".repeat(8);
    }
    let mut masked = String::new();
    masked.extend(&chars[..2]);
    masked.push_str(&"*".repeat(chars.len() - 4));
    masked.extend(&chars[chars.len() - 2..]);
    masked
}

fn password_line(password: &str, show_password: bool) -> String {
    if password.is_empty() {
        "(未设置密码)".to_string()
    } else if show_password {
        format!("password: {password}")
    } else {
        format!(
            "password: {} (masked; use --show-password to reveal)",
            mask_password(password)
        )
    }
}

pub fn print_gpu_report() {
    let gpus = crate::infrastructure::video::gpus();
    if gpus.is_empty() {
        println!("no GPUs detected (falling back to default backend probing)");
    } else {
        println!("{} GPU(s):", gpus.len());
        for gpu in gpus {
            println!("  {gpu}");
        }
    }
    println!("H.264 encode plan:");
    for backend in crate::infrastructure::video::encoder_backends(gpus) {
        match backend.device {
            Some((option, index)) => println!("  {} [-{option} {index}]", backend.codec_name),
            None => println!("  {}", backend.codec_name),
        }
    }
    println!("H.264 decode plan:");
    for backend in crate::infrastructure::video::decoder_backends(gpus) {
        println!("  {}", backend.label());
    }
}

fn clean_password_input(raw: &str) -> String {
    raw.trim_end_matches(['\r', '\n']).trim().to_string()
}

fn read_password_stdin() -> anyhow::Result<String> {
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|err| anyhow::anyhow!("无法从 stdin 读取密码: {err}"))?;
    let password = clean_password_input(&line);
    if password.is_empty() {
        anyhow::bail!("stdin 未提供密码");
    }
    Ok(password)
}

fn read_password_file(path: &std::path::Path) -> anyhow::Result<String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|err| anyhow::anyhow!("无法读取密码文件 {}: {err}", path.display()))?;
    let password = clean_password_input(&raw);
    if password.is_empty() {
        anyhow::bail!("密码文件为空: {}", path.display());
    }
    Ok(password)
}

pub async fn run(args: Args) -> anyhow::Result<()> {
    #[cfg(windows)]
    if let Some(port) = args.input_helper_port {
        return crate::infrastructure::system::elevated::run_input_helper(
            port,
            args.input_helper_token.as_deref().unwrap_or_default(),
            args.input_helper_user_sid.as_deref(),
        );
    }
    #[cfg(not(windows))]
    let _ = (
        &args.input_helper_port,
        &args.input_helper_token,
        &args.input_helper_user_sid,
    );
    #[cfg(windows)]
    crate::infrastructure::system::elevated::ensure_elevated_or_exit();
    if args.list_gpus {
        print_gpu_report();
        return Ok(());
    }
    // 独立被控端（以及 `aurora-client host`）在启动时统一申请所需操作系统权限，
    // 后续重连与远程输入仅查询权限状态。
    crate::service::host::permission_service::request_startup_permissions(
        true,
        !args.no_input,
        !args.no_input && !args.no_elevate_input,
    );
    for gpu in crate::infrastructure::video::gpus() {
        tracing::info!("GPU: {gpu}");
    }
    let relay = args.relay.clone();
    if args.password.is_some() {
        eprintln!(
            "warning: --password is visible in the process list; prefer --password-stdin or --password-file"
        );
    }
    let password = if let Some(password) = args.password {
        Some(password)
    } else if args.password_stdin {
        Some(read_password_stdin()?)
    } else if let Some(path) = args.password_file.as_deref() {
        Some(read_password_file(path)?)
    } else {
        None
    };
    let mut config = HostConfig {
        relay_url: relay.clone(),
        code: args.code,
        password,
        monitor_id: args.monitor,
        quality: 95,
        max_width: 7680,
        target_fps: args.fps,
        allow_input: !args.no_input,
        elevate_input: !args.no_elevate_input,
        allow_clipboard: args.clipboard,
        record_dir: args.record,
        file_receive_dir: args.receive_dir,
        file_share_dir: args.share_dir,
        file_receive_quota_bytes: (args.receive_quota_gb > 0)
            .then(|| args.receive_quota_gb.saturating_mul(1024 * 1024 * 1024)),
        p2p_server: args.p2p,
        ..HostConfig::default()
    };
    if let Some(name) = args.name {
        config.device_name = name;
    }
    let session = HostSession::start(config).await?;
    println!("Aurora host started");
    println!("relay: {}", relay.trim_end_matches('/'));
    println!("session code: {}", session.code());
    println!("{}", password_line(session.password(), args.show_password));
    println!("press Ctrl+C to stop");
    let mut status = session.status_rx();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            changed = status.changed() => {
                if changed.is_err() {
                    break;
                }
                let value = status.borrow().clone();
                println!("status: {value:?}");
                if matches!(value, HostStatus::Stopped) {
                    break;
                }
            }
        }
    }
    session.stop().await;
    println!("stopped (default relay port {DEFAULT_PORT})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_stdout_does_not_contain_full_password() {
        let password = "correct horse battery";
        let line = password_line(password, false);
        assert!(!line.contains(password));
        assert!(!line.contains("horse"));
        assert!(line.contains("co"));
        assert!(line.contains("ry"));
        assert!(line.contains("masked"));
    }

    #[test]
    fn explicit_show_password_reveals_exact_value() {
        let password = "correct horse battery";
        assert_eq!(
            password_line(password, true),
            format!("password: {password}")
        );
    }

    #[test]
    fn short_values_are_fully_masked() {
        assert_eq!(mask_password("abc"), "********");
    }

    #[test]
    fn password_input_trims_only_line_endings_and_surrounding_space() {
        assert_eq!(
            clean_password_input("correct horse battery\r\n"),
            "correct horse battery"
        );
        assert_eq!(
            clean_password_input("  correct horse battery  \n"),
            "correct horse battery"
        );
        assert_eq!(clean_password_input("\n"), "");
    }

    #[test]
    fn password_sources_are_mutually_exclusive() {
        assert!(
            Args::try_parse_from(["aurora-host", "--password", "x", "--password-stdin",]).is_err()
        );
        assert!(Args::try_parse_from([
            "aurora-host",
            "--password",
            "x",
            "--password-file",
            "p.txt",
        ])
        .is_err());
        assert!(Args::try_parse_from([
            "aurora-host",
            "--password-stdin",
            "--password-file",
            "p.txt",
        ])
        .is_err());
    }
}
