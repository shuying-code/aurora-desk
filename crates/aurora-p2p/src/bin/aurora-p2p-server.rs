use std::{net::SocketAddr, process::ExitCode, time::Duration};

use aurora_p2p::{RendezvousServer, ServerConfig, DEFAULT_MAX_ROOMS, DEFAULT_P2P_PORT};

fn default_bind() -> String {
    format!("0.0.0.0:{DEFAULT_P2P_PORT}")
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aurora_p2p=info,warn".into()),
        )
        .init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("aurora-p2p-server failed: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let bind: SocketAddr = std::env::var("AURORA_P2P_BIND")
        .unwrap_or_else(|_| default_bind())
        .parse()
        .map_err(|_| "AURORA_P2P_BIND 必须是 IP:PORT".to_string())?;
    let max_rooms = std::env::var("AURORA_P2P_MAX_ROOMS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_MAX_ROOMS);
    let room_ttl = std::env::var("AURORA_P2P_ROOM_TTL_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .map(Duration::from_secs)
        .unwrap_or_else(|| Duration::from_secs(aurora_p2p::PROBE_TTL_SECS));
    let config = ServerConfig {
        max_rooms,
        room_ttl,
        ..ServerConfig::default()
    };
    if !bind.ip().is_loopback() {
        eprintln!(
            "warning: p2p rendezvous is listening on a non-loopback UDP address; \
             expose only this UDP port and apply firewall limits"
        );
    }
    let server = RendezvousServer::bind(bind, config)
        .await
        .map_err(|error| error.to_string())?;
    let local = server.local_addr().map_err(|error| error.to_string())?;
    println!("aurora-p2p-server listening on {local} (UDP)");
    println!("max rooms: {max_rooms}, room ttl: {}s", room_ttl.as_secs());
    tokio::select! {
        result = server.run() => result.map_err(|error| error.to_string()),
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}
