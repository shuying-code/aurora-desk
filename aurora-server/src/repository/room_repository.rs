//! 房间仓储层（对应 Java 工程中的 `repository` 包）。

use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use aurora_common::proto::{
    normalize_code, redact_code, RelayError, RelayServerMessage, ROOM_LIFETIME_SECS,
    SESSION_IDLE_SECS,
};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::{
    config::{
        IP_ACTIVE_ROOMS_LIMIT, IP_CREATE_LIMIT, IP_JOIN_LIMIT, JOIN_ATTEMPTS_LIMIT,
        JOIN_ATTEMPTS_WINDOW,
    },
    model::{retain_recent, HostSlot, IpWindow, PeerHandle, PeerOutbound, Role, Room, SharedRoom},
};

#[derive(Debug)]
pub struct RelayState {
    pub rooms: HashMap<String, Room>,
    pub ip_windows: HashMap<IpAddr, IpWindow>,
    pub next_peer: u64,
    pub max_rooms: usize,
    pub started_at: Instant,
}

impl RelayState {
    pub fn new(max_rooms: usize) -> Self {
        Self {
            rooms: HashMap::new(),
            ip_windows: HashMap::new(),
            next_peer: 1,
            max_rooms,
            started_at: Instant::now(),
        }
    }
}

/// 线程安全的房间与限流窗口仓储。
#[derive(Clone)]
pub struct RoomStore {
    pub inner: Arc<Mutex<RelayState>>,
}

impl RoomStore {
    pub fn new(max_rooms: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(RelayState::new(max_rooms))),
        }
    }

    pub fn create_room(
        &self,
        code: &str,
        tx: &mpsc::Sender<PeerOutbound>,
        peer_ip: IpAddr,
        token: Option<[u8; 32]>,
    ) -> Result<(String, PeerHandle), RelayError> {
        let mut guard = self.inner.lock().map_err(|_| RelayError::Conflict)?;
        let now = Instant::now();
        let window = guard.ip_windows.entry(peer_ip).or_default();
        window.prune(now);
        if window.create_attempts.len() >= IP_CREATE_LIMIT
            || window.active_rooms >= IP_ACTIVE_ROOMS_LIMIT
        {
            return Err(RelayError::RateLimited);
        }
        window.create_attempts.push_back(now);

        let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?;
        if guard.rooms.len() >= guard.max_rooms {
            return Err(RelayError::RateLimited);
        }
        if guard.rooms.contains_key(&code) {
            return Err(RelayError::Conflict);
        }
        let peer = PeerHandle {
            id: guard.next_peer,
            tx: tx.clone(),
            ip: peer_ip,
            connected_at: now,
        };
        guard.next_peer = guard.next_peer.wrapping_add(1);
        guard.rooms.insert(
            code.clone(),
            Room {
                shared: token.map(|token| SharedRoom {
                    token,
                    slots: std::array::from_fn(|_| None),
                }),
                host: Some(peer.clone()),
                controller: None,
                created_at: now,
                last_activity: now,
                join_attempts: VecDeque::new(),
                creator_ip: peer_ip,
            },
        );
        if let Some(window) = guard.ip_windows.get_mut(&peer_ip) {
            window.active_rooms += 1;
        }
        Ok((code, peer))
    }

    pub fn attach_host(
        &self,
        code: &str,
        tx: &mpsc::Sender<PeerOutbound>,
        peer_ip: IpAddr,
        token: &[u8; 32],
        slot_index: usize,
    ) -> Result<(String, PeerHandle), RelayError> {
        use subtle::ConstantTimeEq;

        let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?;
        let mut guard = self.inner.lock().map_err(|_| RelayError::Conflict)?;
        let peer_id = guard.next_peer;
        let room = guard.rooms.get_mut(&code).ok_or(RelayError::RoomMissing)?;
        let shared = room.shared.as_mut().ok_or(RelayError::Unauthorized)?;
        if !bool::from(token.ct_eq(&shared.token)) {
            return Err(RelayError::Unauthorized);
        }
        let slot = shared
            .slots
            .get_mut(slot_index)
            .ok_or(RelayError::RoomFull)?;
        if slot.is_some() {
            return Err(RelayError::Conflict);
        }
        let peer = PeerHandle {
            id: peer_id,
            tx: tx.clone(),
            ip: peer_ip,
            connected_at: Instant::now(),
        };
        tx.try_send(PeerOutbound::Json(created(&code)))
            .map_err(|_| RelayError::Conflict)?;
        *slot = Some(HostSlot {
            host: peer.clone(),
            controller: None,
        });
        guard.next_peer = peer_id.wrapping_add(1);
        Ok((code, peer))
    }

    pub fn join_room(
        &self,
        code: &str,
        tx: &mpsc::Sender<PeerOutbound>,
        peer_ip: IpAddr,
    ) -> Result<(String, PeerHandle), RelayError> {
        let mut guard = self.inner.lock().map_err(|_| RelayError::Conflict)?;
        let now = Instant::now();
        let window = guard.ip_windows.entry(peer_ip).or_default();
        window.prune(now);
        if window.join_attempts.len() >= IP_JOIN_LIMIT {
            return Err(RelayError::RateLimited);
        }
        window.join_attempts.push_back(now);

        let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?;
        let next_peer = guard.next_peer;
        let room = guard.rooms.get_mut(&code).ok_or(RelayError::RoomMissing)?;
        let destination = match &mut room.shared {
            Some(shared) => shared
                .slots
                .iter_mut()
                .flatten()
                .find(|slot| slot.controller.is_none())
                .map(|slot| &mut slot.controller)
                .ok_or(RelayError::RoomFull)?,
            None if room.controller.is_none() => &mut room.controller,
            None => return Err(RelayError::RoomFull),
        };
        retain_recent(&mut room.join_attempts, now, JOIN_ATTEMPTS_WINDOW);
        if room.join_attempts.len() >= JOIN_ATTEMPTS_LIMIT {
            return Err(RelayError::RateLimited);
        }
        room.join_attempts.push_back(now);
        let peer = PeerHandle {
            id: next_peer,
            tx: tx.clone(),
            ip: peer_ip,
            connected_at: now,
        };
        *destination = Some(peer.clone());
        room.last_activity = now;
        guard.next_peer = next_peer.wrapping_add(1);
        Ok((code, peer))
    }

    pub fn target_peer(&self, code: &str, role: Role, id: u64) -> Option<PeerHandle> {
        let guard = self.inner.lock().ok()?;
        let room = guard.rooms.get(code)?;
        if let Some(shared) = &room.shared {
            return shared.slots.iter().flatten().find_map(|slot| match role {
                Role::Host if slot.host.id == id => slot.controller.clone(),
                Role::Controller if slot.controller.as_ref().is_some_and(|peer| peer.id == id) => {
                    Some(slot.host.clone())
                }
                _ => None,
            });
        }
        match role {
            Role::Host if room.host.as_ref().is_some_and(|peer| peer.id == id) => {
                room.controller.clone()
            }
            Role::Controller if room.controller.as_ref().is_some_and(|peer| peer.id == id) => {
                room.host.clone()
            }
            _ => None,
        }
    }

    pub fn peer_is_present(&self, code: &str, role: Role, peer_id: u64) -> bool {
        let Ok(guard) = self.inner.lock() else {
            return false;
        };
        let Some(room) = guard.rooms.get(code) else {
            return false;
        };
        if let Some(shared) = &room.shared {
            return match role {
                Role::Host => {
                    room.host.as_ref().is_some_and(|host| host.id == peer_id)
                        || shared
                            .slots
                            .iter()
                            .flatten()
                            .any(|slot| slot.host.id == peer_id)
                }
                Role::Controller => shared.slots.iter().flatten().any(|slot| {
                    slot.controller
                        .as_ref()
                        .is_some_and(|peer| peer.id == peer_id)
                }),
            };
        }
        match role {
            Role::Host => room.host.as_ref().map(|peer| peer.id) == Some(peer_id),
            Role::Controller => room.controller.as_ref().map(|peer| peer.id) == Some(peer_id),
        }
    }

    pub fn touch_room(&self, code: &str) {
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(room) = guard.rooms.get_mut(code) {
                room.last_activity = Instant::now();
            }
        }
    }

    pub fn leave_room(&self, code: &str, role: Role, peer_id: u64) {
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };
        let Some(room) = guard.rooms.get_mut(code) else {
            return;
        };
        if let Some(shared) = &mut room.shared {
            if matches!(role, Role::Host)
                && room.host.as_ref().is_some_and(|host| host.id == peer_id)
            {
                for slot in shared.slots.iter().flatten() {
                    notify_left(&slot.host);
                    if let Some(controller) = &slot.controller {
                        notify_left(controller);
                    }
                }
                remove_room(&mut guard, code);
                return;
            }
            let matched = shared.slots.iter_mut().find(|slot| {
                slot.as_ref().is_some_and(|slot| match role {
                    Role::Host => slot.host.id == peer_id,
                    Role::Controller => slot
                        .controller
                        .as_ref()
                        .is_some_and(|peer| peer.id == peer_id),
                })
            });
            if let Some(slot) = matched.and_then(Option::take) {
                match role {
                    Role::Host => {
                        if let Some(controller) = &slot.controller {
                            notify_left(controller);
                        }
                    }
                    Role::Controller => notify_left(&slot.host),
                }
            }
            return;
        }
        let was_current = match role {
            Role::Host => room.host.as_ref().map(|peer| peer.id) == Some(peer_id),
            Role::Controller => room.controller.as_ref().map(|peer| peer.id) == Some(peer_id),
        };
        if !was_current {
            return;
        }
        match role {
            Role::Host => {
                if let Some(controller) = room.controller.as_ref() {
                    let _ = controller
                        .tx
                        .try_send(PeerOutbound::Json(RelayServerMessage::PeerLeft));
                }
            }
            Role::Controller => {
                room.controller = None;
                if let Some(host) = room.host.as_ref() {
                    let _ = host
                        .tx
                        .try_send(PeerOutbound::Json(RelayServerMessage::PeerLeft));
                }
                return;
            }
        }
        remove_room(&mut guard, code);
    }

    pub fn spawn_janitor(&self) {
        let store = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            loop {
                ticker.tick().await;
                let Ok(mut guard) = store.inner.lock() else {
                    warn!("relay lock poisoned");
                    return;
                };
                let now = Instant::now();
                let before = guard.rooms.len();
                let expired: Vec<String> = guard
                    .rooms
                    .iter()
                    .filter(|(_, room)| {
                        now.duration_since(room.created_at).as_secs() >= ROOM_LIFETIME_SECS
                            || (room.controller_count() == 0
                                && now.duration_since(room.last_activity).as_secs()
                                    >= SESSION_IDLE_SECS)
                    })
                    .map(|(code, _)| code.clone())
                    .collect();
                for code in expired {
                    debug!(code = %redact_code(&code), "expiring room");
                    remove_room(&mut guard, &code);
                }
                guard.ip_windows.retain(|_, window| {
                    window.prune(now);
                    !window.is_empty()
                });
                if guard.rooms.len() != before {
                    debug!(rooms = guard.rooms.len(), "janitor removed rooms");
                }
            }
        });
    }
}

pub fn created(code: &str) -> RelayServerMessage {
    RelayServerMessage::Created {
        code: code.to_owned(),
        expires_in_secs: ROOM_LIFETIME_SECS,
    }
}

fn notify_left(peer: &PeerHandle) {
    let _ = peer
        .tx
        .try_send(PeerOutbound::Json(RelayServerMessage::PeerLeft));
}

pub fn remove_room(state: &mut RelayState, code: &str) -> Option<Room> {
    let room = state.rooms.remove(code)?;
    if let Some(window) = state.ip_windows.get_mut(&room.creator_ip) {
        window.active_rooms = window.active_rooms.saturating_sub(1);
    }
    Some(room)
}
