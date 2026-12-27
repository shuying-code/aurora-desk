//! 中继领域模型与 DTO（对应 Java 工程中的 `model` 包）。

use std::{
    collections::VecDeque,
    net::IpAddr,
    time::{Duration, Instant},
};

use aurora_common::proto::{RelayHttpInfo, RelayServerMessage};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::config::{IP_CREATE_WINDOW, IP_JOIN_WINDOW};

#[derive(Debug, Clone)]
pub struct Room {
    pub shared: Option<SharedRoom>,
    pub host: Option<PeerHandle>,
    pub controller: Option<PeerHandle>,
    pub created_at: Instant,
    pub last_activity: Instant,
    pub join_attempts: VecDeque<Instant>,
    pub creator_ip: IpAddr,
}

#[derive(Clone)]
pub struct SharedRoom {
    pub token: [u8; 32],
    pub slots: [Option<HostSlot>; aurora_common::proto::MAX_ROOM_CLIENTS],
}

impl std::fmt::Debug for SharedRoom {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SharedRoom")
            .field("slots", &self.slots)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct HostSlot {
    pub host: PeerHandle,
    pub controller: Option<PeerHandle>,
}

impl Room {
    pub fn controller_count(&self) -> usize {
        match &self.shared {
            Some(shared) => shared
                .slots
                .iter()
                .flatten()
                .filter(|slot| slot.controller.is_some())
                .count(),
            None => usize::from(self.controller.is_some()),
        }
    }

    pub fn primary_controller(&self) -> Option<&PeerHandle> {
        match &self.shared {
            Some(shared) => shared.slots[0].as_ref()?.controller.as_ref(),
            None => self.controller.as_ref(),
        }
    }

    pub fn can_control(&self) -> bool {
        match &self.shared {
            Some(shared) => shared.slots[0]
                .as_ref()
                .is_some_and(|slot| slot.controller.is_none()),
            None => self.host.is_some() && self.controller.is_none(),
        }
    }
}

#[derive(Debug, Default)]
pub struct IpWindow {
    pub create_attempts: VecDeque<Instant>,
    pub join_attempts: VecDeque<Instant>,
    pub active_rooms: usize,
}

impl IpWindow {
    pub fn prune(&mut self, now: Instant) {
        retain_recent(&mut self.create_attempts, now, IP_CREATE_WINDOW);
        retain_recent(&mut self.join_attempts, now, IP_JOIN_WINDOW);
    }

    pub fn is_empty(&self) -> bool {
        self.active_rooms == 0 && self.create_attempts.is_empty() && self.join_attempts.is_empty()
    }
}

pub fn retain_recent(attempts: &mut VecDeque<Instant>, now: Instant, window: Duration) {
    while let Some(attempt) = attempts.front() {
        if now.duration_since(*attempt) >= window {
            attempts.pop_front();
        } else {
            break;
        }
    }
}

#[derive(Debug, Clone)]
pub enum PeerOutbound {
    Json(RelayServerMessage),
    Payload(Bytes),
}

#[derive(Debug, Clone)]
pub struct PeerHandle {
    pub id: u64,
    pub tx: mpsc::Sender<PeerOutbound>,
    pub ip: IpAddr,
    pub connected_at: Instant,
}

impl PeerHandle {
    pub async fn send(&self, message: RelayServerMessage) -> anyhow::Result<()> {
        self.tx
            .send(PeerOutbound::Json(message))
            .await
            .map_err(|_| anyhow::anyhow!("peer write queue closed"))
    }
}

#[derive(Clone, Copy)]
pub enum Role {
    Host,
    Controller,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Controller => "controller",
        }
    }
}

#[derive(Serialize)]
pub struct RootInfo {
    pub service: &'static str,
    pub protocol: u16,
    pub websocket: &'static str,
}

#[derive(Serialize)]
pub struct StatusResponse {
    pub service: &'static str,
    pub version: &'static str,
    pub protocol: u16,
    pub uptime_secs: u64,
    pub rooms: usize,
    pub max_rooms: usize,
    pub hosts: usize,
    pub controllers: usize,
    pub last_activity_secs: Option<u64>,
    pub p2p: P2pStatusInfo,
    pub sessions: Vec<SessionInfo>,
}

#[derive(Serialize)]
pub struct SessionInfo {
    pub host_ip: Option<String>,
    pub controller_ip: Option<String>,
    pub host_name: Option<String>,
    pub controller_name: Option<String>,
    pub connected_secs: u64,
}

#[derive(Serialize)]
pub struct P2pStatusInfo {
    pub enabled: bool,
    pub rooms: usize,
    pub max_rooms: usize,
    pub probes: u64,
    pub rejected: u64,
    pub rate_limited: u64,
}

#[derive(Serialize)]
pub struct AdminOverviewResponse {
    pub status: StatusResponse,
    pub sessions: Vec<AdminSessionInfo>,
}

#[derive(Serialize)]
pub struct AdminSessionInfo {
    pub session_code: String,
    pub phase: &'static str,
    pub can_control: bool,
    pub clients: usize,
    pub created_secs_ago: u64,
    pub idle_secs: u64,
    pub host: Option<AdminPeerInfo>,
    pub controller: Option<AdminPeerInfo>,
}

#[derive(Serialize)]
pub struct AdminPeerInfo {
    pub ip: String,
    pub connected_secs: u64,
}

#[derive(Serialize)]
pub struct AdminSessionResponse {
    pub enabled: bool,
    pub authenticated: bool,
    pub username: Option<String>,
    pub idle_timeout_secs: u64,
    pub password_change_required: bool,
}

#[derive(Deserialize)]
pub struct AdminLoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Serialize)]
pub struct AdminLoginResponse {
    pub authenticated: bool,
    pub username: String,
    pub idle_timeout_secs: u64,
    pub password_change_required: bool,
}

#[derive(Deserialize)]
pub struct AdminChangePasswordRequest {
    pub old_password: String,
    pub new_password: String,
}

#[derive(Serialize)]
pub struct HealthResponse {
    #[serde(flatten)]
    pub relay: RelayHttpInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub p2p: Option<P2pHealthInfo>,
}

#[derive(Serialize)]
pub struct P2pHealthInfo {
    pub enabled: bool,
    pub rooms: usize,
    pub max_rooms: usize,
    pub probes: u64,
    pub rejected: u64,
    pub rate_limited: u64,
}
