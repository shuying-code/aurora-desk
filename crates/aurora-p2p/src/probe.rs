use std::{net::SocketAddr, time::Duration};

use aurora_proto::Role;

use crate::RendezvousClient;

pub async fn run(
    server: SocketAddr,
    code: String,
    role: Role,
    timeout: Duration,
) -> Result<(), String> {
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
