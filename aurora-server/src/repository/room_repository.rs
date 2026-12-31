//! 房间仓储层（对应 Java 工程中的 `repository` 包）。

use std::{ // 引入模块 std::
    collections::{HashMap, VecDeque}, // 字段/参数 collections
    net::IpAddr, // 字段/参数 net
    sync::{Arc, Mutex}, // 字段/参数 sync
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use aurora_proto::proto::{ // 引入模块 aurora_proto::proto::
    normalize_code, redact_code, RelayError, RelayServerMessage, ROOM_LIFETIME_SECS, // 执行语句
    SESSION_IDLE_SECS, // 构造或分支 SESSION_IDLE_SECS
}; // 结束代码块
use tokio::sync::mpsc; // 引入模块 tokio::sync::mpsc
use tracing::{debug, warn}; // 引入模块 tracing::

use crate::{ // 引入模块 crate::
    config::{ // 字段/参数 config
        IP_ACTIVE_ROOMS_LIMIT, IP_CREATE_LIMIT, IP_JOIN_LIMIT, JOIN_ATTEMPTS_LIMIT, // 构造或分支 IP_ACTIVE_ROOMS_LIMIT
        JOIN_ATTEMPTS_WINDOW, // 构造或分支 JOIN_ATTEMPTS_WINDOW
    }, // 结束代码块
    model::{retain_recent, HostSlot, IpWindow, PeerHandle, PeerOutbound, Role, Room, SharedRoom}, // 字段/参数 model
}; // 结束代码块

#[derive(Debug)] // 派生常用特征实现
pub struct RelayState { // 定义结构体 RelayState
    pub rooms: HashMap<String, Room>, // 字段/参数 rooms
    pub ip_windows: HashMap<IpAddr, IpWindow>, // 字段/参数 ip_windows
    pub next_peer: u64, // 字段/参数 next_peer
    pub max_rooms: usize, // 字段/参数 max_rooms
    pub started_at: Instant, // 字段/参数 started_at
} // 结束代码块

impl RelayState { // 实现方法或特征
    pub fn new(max_rooms: usize) -> Self { // 定义公开函数 new
        Self { // 构造或分支 Self
            rooms: HashMap::new(), // 字段/参数 rooms
            ip_windows: HashMap::new(), // 字段/参数 ip_windows
            next_peer: 1, // 字段/参数 next_peer
            max_rooms, // 传入或列举 max_rooms
            started_at: Instant::now(), // 字段/参数 started_at
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 线程安全的房间与限流窗口仓储。
#[derive(Clone)] // 派生常用特征实现
pub struct RoomStore { // 定义结构体 RoomStore
    pub inner: Arc<Mutex<RelayState>>, // 字段/参数 inner
} // 结束代码块

impl RoomStore { // 实现方法或特征
    pub fn new(max_rooms: usize) -> Self { // 定义公开函数 new
        Self { // 构造或分支 Self
            inner: Arc::new(Mutex::new(RelayState::new(max_rooms))), // 字段/参数 inner
        } // 结束代码块
    } // 结束代码块

    pub fn create_room( // 定义公开函数 create_room
        &self, // 执行语句
        code: &str, // 字段/参数 code
        tx: &mpsc::Sender<PeerOutbound>, // 字段/参数 tx
        peer_ip: IpAddr, // 字段/参数 peer_ip
        token: Option<[u8; 32]>, // 字段/参数 token
    ) -> Result<(String, PeerHandle), RelayError> { // 执行语句
        let mut guard = self.inner.lock().map_err(|_| RelayError::Conflict)?; // 声明可变变量 guard
        let now = Instant::now(); // 绑定变量 now
        let window = guard.ip_windows.entry(peer_ip).or_default(); // 绑定变量 window
        window.prune(now); // 执行语句
        if window.create_attempts.len() >= IP_CREATE_LIMIT // 条件判断
            || window.active_rooms >= IP_ACTIVE_ROOMS_LIMIT // 执行语句
        { // 开始代码块
            return Err(RelayError::RateLimited); // 返回结果
        } // 结束代码块
        window.create_attempts.push_back(now); // 执行语句

        let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?; // 绑定变量 code
        if guard.rooms.len() >= guard.max_rooms { // 条件判断
            return Err(RelayError::RateLimited); // 返回结果
        } // 结束代码块
        if guard.rooms.contains_key(&code) { // 条件判断
            return Err(RelayError::Conflict); // 返回结果
        } // 结束代码块
        let peer = PeerHandle { // 绑定变量 peer
            id: guard.next_peer, // 字段/参数 id
            tx: tx.clone(), // 字段/参数 tx
            ip: peer_ip, // 字段/参数 ip
            connected_at: now, // 字段/参数 connected_at
        }; // 结束代码块
        guard.next_peer = guard.next_peer.wrapping_add(1); // 赋值 guard.next_peer
        guard.rooms.insert( // 执行语句
            code.clone(), // 执行语句
            Room { // 构造或分支 Room
                shared: token.map(|token| SharedRoom { // 字段/参数 shared
                    token, // 传入或列举 token
                    slots: std::array::from_fn(|_| None), // 字段/参数 slots
                }), // 执行语句
                host: Some(peer.clone()), // 字段/参数 host
                controller: None, // 字段/参数 controller
                created_at: now, // 字段/参数 created_at
                last_activity: now, // 字段/参数 last_activity
                join_attempts: VecDeque::new(), // 字段/参数 join_attempts
                creator_ip: peer_ip, // 字段/参数 creator_ip
            }, // 结束代码块
        ); // 执行语句
        if let Some(window) = guard.ip_windows.get_mut(&peer_ip) { // 模式匹配条件分支
            window.active_rooms += 1; // 执行语句
        } // 结束代码块
        Ok((code, peer)) // 返回成功结果
    } // 结束代码块

    pub fn attach_host( // 定义公开函数 attach_host
        &self, // 执行语句
        code: &str, // 字段/参数 code
        tx: &mpsc::Sender<PeerOutbound>, // 字段/参数 tx
        peer_ip: IpAddr, // 字段/参数 peer_ip
        token: &[u8; 32], // 字段/参数 token
        slot_index: usize, // 字段/参数 slot_index
    ) -> Result<(String, PeerHandle), RelayError> { // 执行语句
        use subtle::ConstantTimeEq; // 引入模块 subtle::ConstantTimeEq

        let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?; // 绑定变量 code
        let mut guard = self.inner.lock().map_err(|_| RelayError::Conflict)?; // 声明可变变量 guard
        let peer_id = guard.next_peer; // 绑定变量 peer_id
        let room = guard.rooms.get_mut(&code).ok_or(RelayError::RoomMissing)?; // 绑定变量 room
        let shared = room.shared.as_mut().ok_or(RelayError::Unauthorized)?; // 绑定变量 shared
        if !bool::from(token.ct_eq(&shared.token)) { // 条件判断
            return Err(RelayError::Unauthorized); // 返回结果
        } // 结束代码块
        let slot = shared // 绑定变量 slot
            .slots // 调用方法 slots
            .get_mut(slot_index) // 调用方法 get_mut
            .ok_or(RelayError::RoomFull)?; // 错误处理与转换
        if slot.is_some() { // 条件判断
            return Err(RelayError::Conflict); // 返回结果
        } // 结束代码块
        let peer = PeerHandle { // 绑定变量 peer
            id: peer_id, // 字段/参数 id
            tx: tx.clone(), // 字段/参数 tx
            ip: peer_ip, // 字段/参数 ip
            connected_at: Instant::now(), // 字段/参数 connected_at
        }; // 结束代码块
        tx.try_send(PeerOutbound::Json(created(&code))) // 执行语句
            .map_err(|_| RelayError::Conflict)?; // 错误处理与转换
        *slot = Some(HostSlot { // 赋值 *slot
            host: peer.clone(), // 字段/参数 host
            controller: None, // 字段/参数 controller
        }); // 结束代码块
        guard.next_peer = peer_id.wrapping_add(1); // 赋值 guard.next_peer
        Ok((code, peer)) // 返回成功结果
    } // 结束代码块

    pub fn join_room( // 定义公开函数 join_room
        &self, // 执行语句
        code: &str, // 字段/参数 code
        tx: &mpsc::Sender<PeerOutbound>, // 字段/参数 tx
        peer_ip: IpAddr, // 字段/参数 peer_ip
    ) -> Result<(String, PeerHandle), RelayError> { // 执行语句
        let mut guard = self.inner.lock().map_err(|_| RelayError::Conflict)?; // 声明可变变量 guard
        let now = Instant::now(); // 绑定变量 now
        let window = guard.ip_windows.entry(peer_ip).or_default(); // 绑定变量 window
        window.prune(now); // 执行语句
        if window.join_attempts.len() >= IP_JOIN_LIMIT { // 条件判断
            return Err(RelayError::RateLimited); // 返回结果
        } // 结束代码块
        window.join_attempts.push_back(now); // 执行语句

        let code = normalize_code(code).map_err(|_| RelayError::InvalidCode)?; // 绑定变量 code
        let next_peer = guard.next_peer; // 绑定变量 next_peer
        let room = guard.rooms.get_mut(&code).ok_or(RelayError::RoomMissing)?; // 绑定变量 room
        let destination = match &mut room.shared { // 绑定变量 destination
            Some(shared) => shared // 构造有值选项
                .slots // 调用方法 slots
                .iter_mut() // 调用方法 iter_mut
                .flatten() // 调用方法 flatten
                .find(|slot| slot.controller.is_none()) // 调用方法 find
                .map(|slot| &mut slot.controller) // 映射转换值
                .ok_or(RelayError::RoomFull)?, // 错误处理与转换
            None if room.controller.is_none() => &mut room.controller, // 匹配分支处理
            None => return Err(RelayError::RoomFull), // 匹配分支处理
        }; // 结束代码块
        retain_recent(&mut room.join_attempts, now, JOIN_ATTEMPTS_WINDOW); // 调用 retain_recent
        if room.join_attempts.len() >= JOIN_ATTEMPTS_LIMIT { // 条件判断
            return Err(RelayError::RateLimited); // 返回结果
        } // 结束代码块
        room.join_attempts.push_back(now); // 执行语句
        let peer = PeerHandle { // 绑定变量 peer
            id: next_peer, // 字段/参数 id
            tx: tx.clone(), // 字段/参数 tx
            ip: peer_ip, // 字段/参数 ip
            connected_at: now, // 字段/参数 connected_at
        }; // 结束代码块
        *destination = Some(peer.clone()); // 赋值 *destination
        room.last_activity = now; // 赋值 room.last_activity
        guard.next_peer = next_peer.wrapping_add(1); // 赋值 guard.next_peer
        Ok((code, peer)) // 返回成功结果
    } // 结束代码块

    pub fn target_peer(&self, code: &str, role: Role, id: u64) -> Option<PeerHandle> { // 定义公开函数 target_peer
        let guard = self.inner.lock().ok()?; // 绑定变量 guard
        let room = guard.rooms.get(code)?; // 绑定变量 room
        if let Some(shared) = &room.shared { // 模式匹配条件分支
            return shared.slots.iter().flatten().find_map(|slot| match role { // 返回结果
                Role::Host if slot.host.id == id => slot.controller.clone(), // 匹配分支处理
                Role::Controller if slot.controller.as_ref().is_some_and(|peer| peer.id == id) => { // 匹配分支处理
                    Some(slot.host.clone()) // 构造有值选项
                } // 结束代码块
                _ => None, // 匹配分支处理
            }); // 结束代码块
        } // 结束代码块
        match role { // 模式匹配分支
            Role::Host if room.host.as_ref().is_some_and(|peer| peer.id == id) => { // 匹配分支处理
                room.controller.clone() // 执行语句
            } // 结束代码块
            Role::Controller if room.controller.as_ref().is_some_and(|peer| peer.id == id) => { // 匹配分支处理
                room.host.clone() // 执行语句
            } // 结束代码块
            _ => None, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn peer_is_present(&self, code: &str, role: Role, peer_id: u64) -> bool { // 定义公开函数 peer_is_present
        let Ok(guard) = self.inner.lock() else { // 绑定变量 Ok
            return false; // 返回结果
        }; // 结束代码块
        let Some(room) = guard.rooms.get(code) else { // 绑定变量 Some
            return false; // 返回结果
        }; // 结束代码块
        if let Some(shared) = &room.shared { // 模式匹配条件分支
            return match role { // 返回结果
                Role::Host => { // 匹配分支处理
                    room.host.as_ref().is_some_and(|host| host.id == peer_id) // 执行语句
                        || shared // 执行语句
                            .slots // 调用方法 slots
                            .iter() // 调用方法 iter
                            .flatten() // 调用方法 flatten
                            .any(|slot| slot.host.id == peer_id) // 调用方法 any
                } // 结束代码块
                Role::Controller => shared.slots.iter().flatten().any(|slot| { // 匹配分支处理
                    slot.controller // 执行语句
                        .as_ref() // 调用方法 as_ref
                        .is_some_and(|peer| peer.id == peer_id) // 调用方法 is_some_and
                }), // 执行语句
            }; // 结束代码块
        } // 结束代码块
        match role { // 模式匹配分支
            Role::Host => room.host.as_ref().map(|peer| peer.id) == Some(peer_id), // 匹配分支处理
            Role::Controller => room.controller.as_ref().map(|peer| peer.id) == Some(peer_id), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn touch_room(&self, code: &str) { // 定义公开函数 touch_room
        if let Ok(mut guard) = self.inner.lock() { // 模式匹配条件分支
            if let Some(room) = guard.rooms.get_mut(code) { // 模式匹配条件分支
                room.last_activity = Instant::now(); // 赋值 room.last_activity
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    pub fn leave_room(&self, code: &str, role: Role, peer_id: u64) { // 定义公开函数 leave_room
        let Ok(mut guard) = self.inner.lock() else { // 绑定变量 Ok
            return; // 返回结果
        }; // 结束代码块
        let Some(room) = guard.rooms.get_mut(code) else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        if let Some(shared) = &mut room.shared { // 模式匹配条件分支
            if matches!(role, Role::Host) // 条件判断
                && room.host.as_ref().is_some_and(|host| host.id == peer_id) // 执行语句
            { // 开始代码块
                for slot in shared.slots.iter().flatten() { // 遍历循环
                    notify_left(&slot.host); // 调用 notify_left
                    if let Some(controller) = &slot.controller { // 模式匹配条件分支
                        notify_left(controller); // 调用 notify_left
                    } // 结束代码块
                } // 结束代码块
                remove_room(&mut guard, code); // 调用 remove_room
                return; // 返回结果
            } // 结束代码块
            let matched = shared.slots.iter_mut().find(|slot| { // 绑定变量 matched
                slot.as_ref().is_some_and(|slot| match role { // 执行语句
                    Role::Host => slot.host.id == peer_id, // 匹配分支处理
                    Role::Controller => slot // 匹配分支处理
                        .controller // 调用方法 controller
                        .as_ref() // 调用方法 as_ref
                        .is_some_and(|peer| peer.id == peer_id), // 调用方法 is_some_and
                }) // 结束代码块
            }); // 结束代码块
            if let Some(slot) = matched.and_then(Option::take) { // 模式匹配条件分支
                match role { // 模式匹配分支
                    Role::Host => { // 匹配分支处理
                        if let Some(controller) = &slot.controller { // 模式匹配条件分支
                            notify_left(controller); // 调用 notify_left
                        } // 结束代码块
                    } // 结束代码块
                    Role::Controller => notify_left(&slot.host), // 匹配分支处理
                } // 结束代码块
            } // 结束代码块
            return; // 返回结果
        } // 结束代码块
        let was_current = match role { // 绑定变量 was_current
            Role::Host => room.host.as_ref().map(|peer| peer.id) == Some(peer_id), // 匹配分支处理
            Role::Controller => room.controller.as_ref().map(|peer| peer.id) == Some(peer_id), // 匹配分支处理
        }; // 结束代码块
        if !was_current { // 条件判断
            return; // 返回结果
        } // 结束代码块
        match role { // 模式匹配分支
            Role::Host => { // 匹配分支处理
                if let Some(controller) = room.controller.as_ref() { // 模式匹配条件分支
                    let _ = controller // 绑定变量 _
                        .tx // 调用方法 tx
                        .try_send(PeerOutbound::Json(RelayServerMessage::PeerLeft)); // 调用方法 try_send
                } // 结束代码块
            } // 结束代码块
            Role::Controller => { // 匹配分支处理
                room.controller = None; // 赋值 room.controller
                if let Some(host) = room.host.as_ref() { // 模式匹配条件分支
                    let _ = host // 绑定变量 _
                        .tx // 调用方法 tx
                        .try_send(PeerOutbound::Json(RelayServerMessage::PeerLeft)); // 调用方法 try_send
                } // 结束代码块
                return; // 返回结果
            } // 结束代码块
        } // 结束代码块
        remove_room(&mut guard, code); // 调用 remove_room
    } // 结束代码块

    pub fn spawn_janitor(&self) { // 定义公开函数 spawn_janitor
        let store = self.clone(); // 绑定变量 store
        tokio::spawn(async move { // 字段/参数 tokio
            let mut ticker = tokio::time::interval(Duration::from_secs(30)); // 声明可变变量 ticker
            loop { // 持续循环
                ticker.tick().await; // 执行语句
                let Ok(mut guard) = store.inner.lock() else { // 绑定变量 Ok
                    warn!("relay lock poisoned"); // 记录运行日志
                    return; // 返回结果
                }; // 结束代码块
                let now = Instant::now(); // 绑定变量 now
                let before = guard.rooms.len(); // 绑定变量 before
                let expired: Vec<String> = guard // 绑定变量 expired
                    .rooms // 调用方法 rooms
                    .iter() // 调用方法 iter
                    .filter(|(_, room)| { // 按条件过滤
                        now.duration_since(room.created_at).as_secs() >= ROOM_LIFETIME_SECS // 执行语句
                            || (room.controller_count() == 0 // 执行语句
                                && now.duration_since(room.last_activity).as_secs() // 执行语句
                                    >= SESSION_IDLE_SECS) // 执行语句
                    }) // 结束代码块
                    .map(|(code, _)| code.clone()) // 映射转换值
                    .collect(); // 收集为集合
                for code in expired { // 遍历循环
                    debug!(code = %redact_code(&code), "expiring room"); // 记录运行日志
                    remove_room(&mut guard, &code); // 调用 remove_room
                } // 结束代码块
                guard.ip_windows.retain(|_, window| { // 执行语句
                    window.prune(now); // 执行语句
                    !window.is_empty() // 执行语句
                }); // 结束代码块
                if guard.rooms.len() != before { // 条件判断
                    debug!(rooms = guard.rooms.len(), "janitor removed rooms"); // 记录运行日志
                } // 结束代码块
            } // 结束代码块
        }); // 结束代码块
    } // 结束代码块
} // 结束代码块

pub fn created(code: &str) -> RelayServerMessage { // 定义公开函数 created
    RelayServerMessage::Created { // 执行语句
        code: code.to_owned(), // 字段/参数 code
        expires_in_secs: ROOM_LIFETIME_SECS, // 字段/参数 expires_in_secs
    } // 结束代码块
} // 结束代码块

fn notify_left(peer: &PeerHandle) { // 定义函数 notify_left
    let _ = peer // 绑定变量 _
        .tx // 调用方法 tx
        .try_send(PeerOutbound::Json(RelayServerMessage::PeerLeft)); // 调用方法 try_send
} // 结束代码块

pub fn remove_room(state: &mut RelayState, code: &str) -> Option<Room> { // 定义公开函数 remove_room
    let room = state.rooms.remove(code)?; // 绑定变量 room
    if let Some(window) = state.ip_windows.get_mut(&room.creator_ip) { // 模式匹配条件分支
        window.active_rooms = window.active_rooms.saturating_sub(1); // 赋值 window.active_rooms
    } // 结束代码块
    Some(room) // 构造有值选项
} // 结束代码块
