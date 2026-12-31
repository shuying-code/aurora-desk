//! 中继领域模型与 DTO（对应 Java 工程中的 `model` 包）。

use std::{ // 引入模块 std::
    collections::VecDeque, // 字段/参数 collections
    net::IpAddr, // 字段/参数 net
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use aurora_proto::proto::{RelayHttpInfo, RelayServerMessage}; // 引入模块 aurora_proto::proto::
use bytes::Bytes; // 引入模块 bytes::Bytes
use serde::{Deserialize, Serialize}; // 引入模块 serde::
use tokio::sync::mpsc; // 引入模块 tokio::sync::mpsc

use crate::config::{IP_CREATE_WINDOW, IP_JOIN_WINDOW}; // 引入模块 crate::config::

#[derive(Debug, Clone)] // 派生常用特征实现
pub struct Room { // 定义结构体 Room
    pub shared: Option<SharedRoom>, // 字段/参数 shared
    pub host: Option<PeerHandle>, // 字段/参数 host
    pub controller: Option<PeerHandle>, // 字段/参数 controller
    pub created_at: Instant, // 字段/参数 created_at
    pub last_activity: Instant, // 字段/参数 last_activity
    pub join_attempts: VecDeque<Instant>, // 字段/参数 join_attempts
    pub creator_ip: IpAddr, // 字段/参数 creator_ip
} // 结束代码块

#[derive(Clone)] // 派生常用特征实现
pub struct SharedRoom { // 定义结构体 SharedRoom
    pub token: [u8; 32], // 字段/参数 token
    pub slots: [Option<HostSlot>; aurora_proto::proto::MAX_ROOM_CLIENTS], // 字段/参数 slots
} // 结束代码块

impl std::fmt::Debug for SharedRoom { // 实现方法或特征
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { // 定义函数 fmt
        formatter // 执行语句
            .debug_struct("SharedRoom") // 调用方法 debug_struct
            .field("slots", &self.slots) // 调用方法 field
            .finish_non_exhaustive() // 调用方法 finish_non_exhaustive
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub struct HostSlot { // 定义结构体 HostSlot
    pub host: PeerHandle, // 字段/参数 host
    pub controller: Option<PeerHandle>, // 字段/参数 controller
} // 结束代码块

impl Room { // 实现方法或特征
    pub fn controller_count(&self) -> usize { // 定义公开函数 controller_count
        match &self.shared { // 模式匹配分支
            Some(shared) => shared // 构造有值选项
                .slots // 调用方法 slots
                .iter() // 调用方法 iter
                .flatten() // 调用方法 flatten
                .filter(|slot| slot.controller.is_some()) // 按条件过滤
                .count(), // 调用方法 count
            None => usize::from(self.controller.is_some()), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn primary_controller(&self) -> Option<&PeerHandle> { // 定义公开函数 primary_controller
        match &self.shared { // 模式匹配分支
            Some(shared) => shared.slots[0].as_ref()?.controller.as_ref(), // 构造有值选项
            None => self.controller.as_ref(), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn can_control(&self) -> bool { // 定义公开函数 can_control
        match &self.shared { // 模式匹配分支
            Some(shared) => shared.slots[0] // 构造有值选项
                .as_ref() // 调用方法 as_ref
                .is_some_and(|slot| slot.controller.is_none()), // 调用方法 is_some_and
            None => self.host.is_some() && self.controller.is_none(), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Default)] // 派生常用特征实现
pub struct IpWindow { // 定义结构体 IpWindow
    pub create_attempts: VecDeque<Instant>, // 字段/参数 create_attempts
    pub join_attempts: VecDeque<Instant>, // 字段/参数 join_attempts
    pub active_rooms: usize, // 字段/参数 active_rooms
} // 结束代码块

impl IpWindow { // 实现方法或特征
    pub fn prune(&mut self, now: Instant) { // 定义公开函数 prune
        retain_recent(&mut self.create_attempts, now, IP_CREATE_WINDOW); // 调用 retain_recent
        retain_recent(&mut self.join_attempts, now, IP_JOIN_WINDOW); // 调用 retain_recent
    } // 结束代码块

    pub fn is_empty(&self) -> bool { // 定义公开函数 is_empty
        self.active_rooms == 0 && self.create_attempts.is_empty() && self.join_attempts.is_empty() // 执行语句
    } // 结束代码块
} // 结束代码块

pub fn retain_recent(attempts: &mut VecDeque<Instant>, now: Instant, window: Duration) { // 定义公开函数 retain_recent
    while let Some(attempt) = attempts.front() { // 模式匹配循环
        if now.duration_since(*attempt) >= window { // 条件判断
            attempts.pop_front(); // 执行语句
        } else { // 否则分支
            break; // 跳出循环
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub enum PeerOutbound { // 定义枚举 PeerOutbound
    Json(RelayServerMessage), // 调用 Json
    Payload(Bytes), // 调用 Payload
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub struct PeerHandle { // 定义结构体 PeerHandle
    pub id: u64, // 字段/参数 id
    pub tx: mpsc::Sender<PeerOutbound>, // 字段/参数 tx
    pub ip: IpAddr, // 字段/参数 ip
    pub connected_at: Instant, // 字段/参数 connected_at
} // 结束代码块

impl PeerHandle { // 实现方法或特征
    pub async fn send(&self, message: RelayServerMessage) -> anyhow::Result<()> { // 定义公开异步函数 send
        self.tx // 执行语句
            .send(PeerOutbound::Json(message)) // 调用方法 send
            .await // 等待异步操作完成
            .map_err(|_| anyhow::anyhow!("peer write queue closed")) // 错误处理与转换
    } // 结束代码块
} // 结束代码块

#[derive(Clone, Copy)] // 派生常用特征实现
pub enum Role { // 定义枚举 Role
    Host, // 构造或分支 Host
    Controller, // 构造或分支 Controller
} // 结束代码块

impl Role { // 实现方法或特征
    pub fn as_str(self) -> &'static str { // 定义公开函数 as_str
        match self { // 模式匹配分支
            Self::Host => "host", // 匹配分支处理
            Self::Controller => "controller", // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct RootInfo { // 定义结构体 RootInfo
    pub service: &'static str, // 字段/参数 service
    pub protocol: u16, // 字段/参数 protocol
    pub websocket: &'static str, // 字段/参数 websocket
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct StatusResponse { // 定义结构体 StatusResponse
    pub service: &'static str, // 字段/参数 service
    pub version: &'static str, // 字段/参数 version
    pub protocol: u16, // 字段/参数 protocol
    pub uptime_secs: u64, // 字段/参数 uptime_secs
    pub rooms: usize, // 字段/参数 rooms
    pub max_rooms: usize, // 字段/参数 max_rooms
    pub hosts: usize, // 字段/参数 hosts
    pub controllers: usize, // 字段/参数 controllers
    pub last_activity_secs: Option<u64>, // 字段/参数 last_activity_secs
    pub p2p: P2pStatusInfo, // 字段/参数 p2p
    pub sessions: Vec<SessionInfo>, // 字段/参数 sessions
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct SessionInfo { // 定义结构体 SessionInfo
    pub host_ip: Option<String>, // 字段/参数 host_ip
    pub controller_ip: Option<String>, // 字段/参数 controller_ip
    pub host_name: Option<String>, // 字段/参数 host_name
    pub controller_name: Option<String>, // 字段/参数 controller_name
    pub connected_secs: u64, // 字段/参数 connected_secs
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct P2pStatusInfo { // 定义结构体 P2pStatusInfo
    pub enabled: bool, // 字段/参数 enabled
    pub rooms: usize, // 字段/参数 rooms
    pub max_rooms: usize, // 字段/参数 max_rooms
    pub probes: u64, // 字段/参数 probes
    pub rejected: u64, // 字段/参数 rejected
    pub rate_limited: u64, // 字段/参数 rate_limited
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct AdminOverviewResponse { // 定义结构体 AdminOverviewResponse
    pub status: StatusResponse, // 字段/参数 status
    pub sessions: Vec<AdminSessionInfo>, // 字段/参数 sessions
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct AdminSessionInfo { // 定义结构体 AdminSessionInfo
    pub session_code: String, // 字段/参数 session_code
    pub phase: &'static str, // 字段/参数 phase
    pub can_control: bool, // 字段/参数 can_control
    pub clients: usize, // 字段/参数 clients
    pub created_secs_ago: u64, // 字段/参数 created_secs_ago
    pub idle_secs: u64, // 字段/参数 idle_secs
    pub host: Option<AdminPeerInfo>, // 字段/参数 host
    pub controller: Option<AdminPeerInfo>, // 字段/参数 controller
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct AdminPeerInfo { // 定义结构体 AdminPeerInfo
    pub ip: String, // 字段/参数 ip
    pub connected_secs: u64, // 字段/参数 connected_secs
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct AdminSessionResponse { // 定义结构体 AdminSessionResponse
    pub enabled: bool, // 字段/参数 enabled
    pub authenticated: bool, // 字段/参数 authenticated
    pub username: Option<String>, // 字段/参数 username
    pub idle_timeout_secs: u64, // 字段/参数 idle_timeout_secs
    pub password_change_required: bool, // 字段/参数 password_change_required
} // 结束代码块

#[derive(Deserialize)] // 派生常用特征实现
pub struct AdminLoginRequest { // 定义结构体 AdminLoginRequest
    pub username: String, // 字段/参数 username
    pub password: String, // 字段/参数 password
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct AdminLoginResponse { // 定义结构体 AdminLoginResponse
    pub authenticated: bool, // 字段/参数 authenticated
    pub username: String, // 字段/参数 username
    pub idle_timeout_secs: u64, // 字段/参数 idle_timeout_secs
    pub password_change_required: bool, // 字段/参数 password_change_required
} // 结束代码块

#[derive(Deserialize)] // 派生常用特征实现
pub struct AdminChangePasswordRequest { // 定义结构体 AdminChangePasswordRequest
    pub old_password: String, // 字段/参数 old_password
    pub new_password: String, // 字段/参数 new_password
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct HealthResponse { // 定义结构体 HealthResponse
    #[serde(flatten)] // 序列化/反序列化属性
    pub relay: RelayHttpInfo, // 字段/参数 relay
    #[serde(skip_serializing_if = "Option::is_none")] // 序列化/反序列化属性
    pub p2p: Option<P2pHealthInfo>, // 字段/参数 p2p
} // 结束代码块

#[derive(Serialize)] // 派生常用特征实现
pub struct P2pHealthInfo { // 定义结构体 P2pHealthInfo
    pub enabled: bool, // 字段/参数 enabled
    pub rooms: usize, // 字段/参数 rooms
    pub max_rooms: usize, // 字段/参数 max_rooms
    pub probes: u64, // 字段/参数 probes
    pub rejected: u64, // 字段/参数 rejected
    pub rate_limited: u64, // 字段/参数 rate_limited
} // 结束代码块
