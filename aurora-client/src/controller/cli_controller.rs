//! 命令行子命令控制器（host / probe）（对应 Java 工程中的 `com.aurora.client.controller` 包）。

use std::{net::SocketAddr, time::Duration};

use aurora_common::proto::Role;
use clap::Parser;

/// 分发 `aurora-client host ...` 子命令。
pub fn run_host(args: Vec<String>) {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aurora_client_lib=info,warn".into()),
        )
        .init();

    let host_args = match crate::service::host::run::Args::try_parse_from(
        std::iter::once("aurora-client host".to_string()).chain(args),
    ) {
        Ok(args) => args,
        Err(err) => {
            err.exit();
        }
    };

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    if let Err(err) = rt.block_on(crate::service::host::run::run(host_args)) {
        eprintln!("aurora-client host failed: {err}");
        std::process::exit(1);
    }
}

/// 分发 `aurora-client probe ...` 子命令。
pub fn run_probe(args: Vec<String>) {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aurora_common=warn".into()),
        )
        .init();

    let mut server = None;
    let mut code = None;
    let mut role = None;
    let mut timeout = Duration::from_secs(15);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next().unwrap_or_else(|| {
                eprintln!("{name} 缺少参数值");
                std::process::exit(1);
            })
        };
        match arg.as_str() {
            "--server" => server = Some(value("--server")),
            "--code" => code = Some(value("--code")),
            "--role" => {
                role = Some(match value("--role").as_str() {
                    "host" => Role::Host,
                    "controller" => Role::Controller,
                    other => {
                        eprintln!("未知角色: {other}");
                        std::process::exit(1);
                    }
                })
            }
            "--timeout" => {
                timeout = Duration::from_secs(
                    value("--timeout")
                        .parse::<u64>()
                        .unwrap_or_else(|_| {
                            eprintln!("--timeout 必须是秒数");
                            std::process::exit(1);
                        })
                        .max(1),
                )
            }
            "-h" | "--help" => {
                println!(
                    "aurora-client probe --server IP:PORT --code CODE --role host|controller \
                     [--timeout SECS]"
                );
                return;
            }
            other => {
                eprintln!("未知参数: {other}");
                std::process::exit(1);
            }
        }
    }
    let server: SocketAddr = server
        .unwrap_or_else(|| {
            eprintln!("缺少 --server");
            std::process::exit(1);
        })
        .parse()
        .unwrap_or_else(|_| {
            eprintln!("--server 必须为 IP:PORT");
            std::process::exit(1);
        });
    let code = code.unwrap_or_else(|| {
        eprintln!("缺少 --code");
        std::process::exit(1);
    });
    let role = role.unwrap_or_else(|| {
        eprintln!("缺少 --role");
        std::process::exit(1);
    });

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    if let Err(err) = rt.block_on(aurora_common::p2p::run_probe(server, code, role, timeout)) {
        eprintln!("aurora-client probe failed: {err}");
        std::process::exit(1);
    }
}
