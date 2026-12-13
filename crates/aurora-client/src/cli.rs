use std::{net::SocketAddr, time::Duration};

use aurora_proto::Role;
use clap::Parser;

/// Dispatch the `aurora-desk host ...` subcommand.
pub fn run_host(args: Vec<String>) {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aurora_host=info,warn".into()),
        )
        .init();

    let host_args = match aurora_host::run::Args::try_parse_from(
        std::iter::once("aurora-desk host".to_string()).chain(args),
    ) {
        Ok(args) => args,
        Err(err) => {
            err.exit();
        }
    };

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    if let Err(err) = rt.block_on(aurora_host::run::run(host_args)) {
        eprintln!("aurora-desk host failed: {err}");
        std::process::exit(1);
    }
}

/// Dispatch the `aurora-desk probe ...` subcommand.
pub fn run_probe(args: Vec<String>) {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aurora_p2p=warn".into()),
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
                    "aurora-desk probe --server IP:PORT --code CODE --role host|controller \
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
    if let Err(err) = rt.block_on(aurora_p2p::run_probe(server, code, role, timeout)) {
        eprintln!("aurora-desk probe failed: {err}");
        std::process::exit(1);
    }
}
