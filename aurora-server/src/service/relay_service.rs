//! 中继业务服务层（对应 Java 工程中的 `service` 包）。

use std::time::Instant; // 引入模块 std::time::Instant

use aurora_p2p::p2p::RendezvousServer; // 引入模块 aurora_p2p::p2p::RendezvousServer
use aurora_proto::proto::{RelayServerMessage, PROTOCOL_VERSION}; // 引入模块 aurora_proto::proto::

use crate::{ // 引入模块 crate::
    model::{P2pStatusInfo, PeerHandle, Role, SessionInfo, StatusResponse}, // 字段/参数 model
    repository::RelayState, // 字段/参数 repository
}; // 结束代码块

pub fn build_status( // 定义公开函数 build_status
    p2p_server: Option<&RendezvousServer>, // 字段/参数 p2p_server
    guard: &RelayState, // 字段/参数 guard
    now: Instant, // 字段/参数 now
) -> StatusResponse { // 执行语句
    let hosts = guard // 绑定变量 hosts
        .rooms // 调用方法 rooms
        .values() // 调用方法 values
        .filter(|room| room.host.is_some()) // 按条件过滤
        .count(); // 调用方法 count
    let controllers = guard // 绑定变量 controllers
        .rooms // 调用方法 rooms
        .values() // 调用方法 values
        .map(|room| room.controller_count()) // 映射转换值
        .sum(); // 调用方法 sum
    let last_activity_secs = guard // 绑定变量 last_activity_secs
        .rooms // 调用方法 rooms
        .values() // 调用方法 values
        .map(|room| room.last_activity) // 映射转换值
        .max() // 调用方法 max
        .map(|last| now.saturating_duration_since(last).as_secs()); // 映射转换值
    let p2p = match p2p_server { // 绑定变量 p2p
        Some(server) => { // 构造有值选项
            let stats = server.stats(); // 绑定变量 stats
            P2pStatusInfo { // 构造或分支 P2pStatusInfo
                enabled: true, // 字段/参数 enabled
                rooms: stats.rooms, // 字段/参数 rooms
                max_rooms: stats.max_rooms, // 字段/参数 max_rooms
                probes: stats.probes, // 字段/参数 probes
                rejected: stats.rejected, // 字段/参数 rejected
                rate_limited: stats.rate_limited, // 字段/参数 rate_limited
            } // 结束代码块
        } // 结束代码块
        None => P2pStatusInfo { // 匹配分支处理
            enabled: false, // 字段/参数 enabled
            rooms: 0, // 字段/参数 rooms
            max_rooms: 0, // 字段/参数 max_rooms
            probes: 0, // 字段/参数 probes
            rejected: 0, // 字段/参数 rejected
            rate_limited: 0, // 字段/参数 rate_limited
        }, // 结束代码块
    }; // 结束代码块
    let sessions: Vec<SessionInfo> = guard // 绑定变量 sessions
        .rooms // 调用方法 rooms
        .values() // 调用方法 values
        .filter_map(|room| { // 调用方法 filter_map
            let host = room.host.as_ref()?; // 绑定变量 host
            Some(SessionInfo { // 构造有值选项
                host_ip: Some(host.ip.to_string()), // 字段/参数 host_ip
                controller_ip: room.controller.as_ref().map(|c| c.ip.to_string()), // 字段/参数 controller_ip
                host_name: None, // 字段/参数 host_name
                controller_name: None, // 字段/参数 controller_name
                connected_secs: now // 字段/参数 connected_secs
                    .saturating_duration_since(host.connected_at) // 调用方法 saturating_duration_since
                    .as_secs(), // 调用方法 as_secs
            }) // 结束代码块
        }) // 结束代码块
        .collect(); // 收集为集合
    StatusResponse { // 构造或分支 StatusResponse
        service: "aurora-server", // 字段/参数 service
        version: env!("CARGO_PKG_VERSION"), // 字段/参数 version
        protocol: PROTOCOL_VERSION, // 字段/参数 protocol
        uptime_secs: now.saturating_duration_since(guard.started_at).as_secs(), // 字段/参数 uptime_secs
        rooms: guard.rooms.len(), // 字段/参数 rooms
        max_rooms: guard.max_rooms, // 字段/参数 max_rooms
        hosts, // 传入或列举 hosts
        controllers, // 传入或列举 controllers
        last_activity_secs, // 传入或列举 last_activity_secs
        p2p, // 传入或列举 p2p
        sessions, // 传入或列举 sessions
    } // 结束代码块
} // 结束代码块

pub async fn notify_host_joined( // 定义公开异步函数 notify_host_joined
    store: &crate::repository::room_repository::RoomStore, // 字段/参数 store
    code: &str, // 字段/参数 code
    controller_id: u64, // 字段/参数 controller_id
) { // 执行语句
    if let Some(peer) = store.target_peer(code, Role::Controller, controller_id) { // 模式匹配条件分支
        let _ = peer.send(RelayServerMessage::PeerJoined).await; // 绑定变量 _
    } // 结束代码块
} // 结束代码块

pub fn refresh_target( // 定义公开函数 refresh_target
    store: &crate::repository::room_repository::RoomStore, // 字段/参数 store
    code: &str, // 字段/参数 code
    role: Role, // 字段/参数 role
    peer_id: u64, // 字段/参数 peer_id
) -> Option<PeerHandle> { // 执行语句
    store.target_peer(code, role, peer_id) // 执行语句
} // 结束代码块
