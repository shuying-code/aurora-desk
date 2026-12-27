//! 中继业务服务层（对应 Java 工程中的 `service` 包）。

use std::time::Instant;

use aurora_common::p2p::RendezvousServer;
use aurora_common::proto::{RelayServerMessage, PROTOCOL_VERSION};

use crate::{
    model::{P2pStatusInfo, PeerHandle, Role, SessionInfo, StatusResponse},
    repository::RelayState,
};

pub fn build_status(
    p2p_server: Option<&RendezvousServer>,
    guard: &RelayState,
    now: Instant,
) -> StatusResponse {
    let hosts = guard
        .rooms
        .values()
        .filter(|room| room.host.is_some())
        .count();
    let controllers = guard
        .rooms
        .values()
        .map(|room| room.controller_count())
        .sum();
    let last_activity_secs = guard
        .rooms
        .values()
        .map(|room| room.last_activity)
        .max()
        .map(|last| now.saturating_duration_since(last).as_secs());
    let p2p = match p2p_server {
        Some(server) => {
            let stats = server.stats();
            P2pStatusInfo {
                enabled: true,
                rooms: stats.rooms,
                max_rooms: stats.max_rooms,
                probes: stats.probes,
                rejected: stats.rejected,
                rate_limited: stats.rate_limited,
            }
        }
        None => P2pStatusInfo {
            enabled: false,
            rooms: 0,
            max_rooms: 0,
            probes: 0,
            rejected: 0,
            rate_limited: 0,
        },
    };
    let sessions: Vec<SessionInfo> = guard
        .rooms
        .values()
        .filter_map(|room| {
            let host = room.host.as_ref()?;
            Some(SessionInfo {
                host_ip: Some(host.ip.to_string()),
                controller_ip: room.controller.as_ref().map(|c| c.ip.to_string()),
                host_name: None,
                controller_name: None,
                connected_secs: now
                    .saturating_duration_since(host.connected_at)
                    .as_secs(),
            })
        })
        .collect();
    StatusResponse {
        service: "aurora-server",
        version: env!("CARGO_PKG_VERSION"),
        protocol: PROTOCOL_VERSION,
        uptime_secs: now.saturating_duration_since(guard.started_at).as_secs(),
        rooms: guard.rooms.len(),
        max_rooms: guard.max_rooms,
        hosts,
        controllers,
        last_activity_secs,
        p2p,
        sessions,
    }
}

pub async fn notify_host_joined(
    store: &crate::repository::room_repository::RoomStore,
    code: &str,
    controller_id: u64,
) {
    if let Some(peer) = store.target_peer(code, Role::Controller, controller_id) {
        let _ = peer.send(RelayServerMessage::PeerJoined).await;
    }
}

pub fn refresh_target(
    store: &crate::repository::room_repository::RoomStore,
    code: &str,
    role: Role,
    peer_id: u64,
) -> Option<PeerHandle> {
    store.target_peer(code, role, peer_id)
}
