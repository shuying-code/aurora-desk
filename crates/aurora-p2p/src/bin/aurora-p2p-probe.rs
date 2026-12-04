use std::{net::SocketAddr, process::ExitCode, time::Duration};

use aurora_p2p::RendezvousClient;
use aurora_proto::Role;

fn usage() {
    println!(
        "aurora-p2p-probe --server IP:PORT --code CODE --role host|controller \
         [--timeout SECS]"
    );
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aurora_p2p=warn".into()),
        )
        .init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("aurora-p2p-probe failed: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let mut server = None;
    let mut code = None;
    let mut role = None;
    let mut timeout = Duration::from_secs(15);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} 缺少参数值"));
        match arg.as_str() {
            "--server" => server = Some(value("--server")?),
            "--code" => code = Some(value("--code")?),
            "--role" => {
                role = Some(match value("--role")?.as_str() {
                    "host" => Role::Host,
                    "controller" => Role::Controller,
                    other => return Err(format!("未知角色: {other}")),
                })
            }
            "--timeout" => {
                timeout = Duration::from_secs(
                    value("--timeout")?
                        .parse::<u64>()
                        .map_err(|_| "--timeout 必须是秒数".to_string())?
                        .max(1),
                )
            }
            "-h" | "--help" => {
                usage();
                return Ok(());
            }
            other => return Err(format!("未知参数: {other}")),
        }
    }
    let server: SocketAddr = server
        .ok_or_else(|| "缺少 --server".to_string())?
        .parse()
        .map_err(|_| "--server 必须为 IP:PORT".to_string())?;
    let code = code.ok_or_else(|| "缺少 --code".to_string())?;
    let role = role.ok_or_else(|| "缺少 --role".to_string())?;

    let client = RendezvousClient::bind(server)
        .await
        .map_err(|error| error.to_string())?;
    let peer = client
        .rendezvous(&code, role, timeout)
        .await
        .map_err(|error| error.to_string())?;
    println!(
        "local={} observed={} peer={}",
        peer.local, peer.observed, peer.peer
    );
    client
        .punch(peer.peer)
        .await
        .map_err(|error| error.to_string())?;
    let source = client
        .wait_punch(timeout)
        .await
        .map_err(|error| error.to_string())?;
    println!("punch_ok source={source}");
    Ok(())
}
