//! 控制端远程会话编排服务（对应 Java 工程中的 `com.aurora.client.service` 包）。

use std::{ // 引入模块 std::
    collections::HashMap, // 字段/参数 collections
    net::SocketAddr, // 字段/参数 net
    path::PathBuf, // 字段/参数 path
    sync::{ // 字段/参数 sync
        atomic::{AtomicBool, AtomicU64, Ordering}, // 字段/参数 atomic
        Arc, // 构造或分支 Arc
    }, // 结束代码块
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use anyhow::{anyhow, bail, Result}; // 引入模块 anyhow::
use crate::clipboard_service::{ClipboardBridge, ClipboardEvent, ClipboardImage}; // 引入模块 crate::clipboard_service::
use crate::file_service::{ // 引入模块 crate::file_service::
    FileOfferInfo, IncomingTransfer, OutgoingFile, TRANSFER_CHUNKS_PER_TICK, TRANSFER_TICK_INTERVAL, // 构造或分支 FileOfferInfo
}; // 结束代码块
use aurora_client_core::contract::{ // 引入模块 aurora_client_core::contract::
    ControllerCommand, ControllerConfig, ControllerEvent, ControllerStatus, CursorShapeInfo, // 构造或分支 ControllerCommand
    CursorState, FileDirection, RemoteFrame, RouteInfo, TransportStats, // 构造或分支 CursorState
}; // 结束代码块
use aurora_p2p::network::{relay_preferences, IpFamily, RelayChoice, RelayEndpoint}; // 引入模块 aurora_p2p::network::
use aurora_p2p::p2p::{connect_controller, P2pDataStats}; // 引入模块 aurora_p2p::p2p::
use aurora_proto::proto::{ // 引入模块 aurora_proto::proto::
    decode_host, derive_p2p_session_id, encode_control, image_chunks, normalize_code, now_ms, // 执行语句
    AssembledFrame, ClipboardImageAssembler, Codec, ControlMessage, FrameAssembler, FrameGate, // 构造或分支 AssembledFrame
    HostInfo, HostMessage, MouseButton, MouseEventKind, NoticeLevel, // 构造或分支 HostInfo
    ProtoError, QualityUpdate, RelayServerMessage, SecureSession, // 构造或分支 ProtoError
    FILE_DIGEST_PENDING, MAX_WS_MESSAGE, PROTOCOL_VERSION, // 构造或分支 FILE_DIGEST_PENDING
}; // 结束代码块
use bytes::Bytes; // 引入模块 bytes::Bytes
use futures_util::{SinkExt, StreamExt}; // 引入模块 futures_util::
use rand::Rng; // 引入模块 rand::Rng
use tokio::sync::mpsc; // 引入模块 tokio::sync::mpsc
use tokio_tungstenite::tungstenite::Message; // 引入模块 tokio_tungstenite::tungstenite::Message

use aurora_p2p::network::session_transport::{ // 引入模块 aurora_p2p::network::session_transport::
    connect_relay_with_preference, join_room, RelayWire, Ws, // 执行语句
}; // 结束代码块

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20); // 定义常量 HANDSHAKE_TIMEOUT
const COMMAND_QUEUE: usize = 64; // 定义常量 COMMAND_QUEUE
const EVENT_QUEUE: usize = 128; // 定义常量 EVENT_QUEUE
const FRAME_EVENT_QUEUE: usize = 3; // 定义常量 FRAME_EVENT_QUEUE
const FRAME_DECODE_QUEUE: usize = 3; // 定义常量 FRAME_DECODE_QUEUE
const RECONNECT_BASE: Duration = Duration::from_secs(1); // 定义常量 RECONNECT_BASE
const RECONNECT_MAX: Duration = Duration::from_secs(20); // 定义常量 RECONNECT_MAX
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(8); // 定义常量 HEARTBEAT_INTERVAL
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(30); // 定义常量 HEARTBEAT_TIMEOUT
const FRAME_REASSEMBLY_TIMEOUT_MS: u64 = 2_000; // 定义常量 FRAME_REASSEMBLY_TIMEOUT_MS
const P2P_SETUP_TIMEOUT: Duration = Duration::from_secs(12); // 定义常量 P2P_SETUP_TIMEOUT
const P2P_DATA_TIMEOUT: Duration = Duration::from_secs(5); // 定义常量 P2P_DATA_TIMEOUT
const P2P_STATS_INTERVAL: Duration = Duration::from_secs(2); // 定义常量 P2P_STATS_INTERVAL
const P2P_EVENT_QUEUE: usize = 64; // 定义常量 P2P_EVENT_QUEUE
const FILE_PROGRESS_INTERVAL: Duration = Duration::from_millis(100); // 定义常量 FILE_PROGRESS_INTERVAL
const FILE_UPLOAD_ACCEPT_TIMEOUT: Duration = Duration::from_secs(30); // 定义常量 FILE_UPLOAD_ACCEPT_TIMEOUT
const ROUTE_PROBE_INTERVAL: Duration = Duration::from_secs(45); // 定义常量 ROUTE_PROBE_INTERVAL
const ROUTE_PROBE_TIMEOUT: Duration = Duration::from_secs(4); // 定义常量 ROUTE_PROBE_TIMEOUT
const ROUTE_SWITCH_VOTES: u32 = 2; // 定义常量 ROUTE_SWITCH_VOTES
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1); // 定义静态变量 NEXT_SESSION_ID
/// 上传传输 ID 位于高半区，确保永远不会与被控端提供的下载 ID（从 1 开始）
/// 发生冲突。
const FILE_UPLOAD_ID_BASE: u32 = 0x8000_0000; // 定义常量 FILE_UPLOAD_ID_BASE

pub struct ControllerSession { // 定义结构体 ControllerSession
    pub commands: mpsc::Sender<ControllerCommand>, // 字段/参数 commands
    pub events: ControllerEvents, // 字段/参数 events
    native_cursor_active: Arc<AtomicBool>, // 字段/参数 native_cursor_active
    task: tokio::task::JoinHandle<()>, // 字段/参数 task
} // 结束代码块

pub struct ControllerEvents { // 定义结构体 ControllerEvents
    control: mpsc::Receiver<ControllerEvent>, // 字段/参数 control
    cursor: aurora_p2p::network::latest::Receiver<CursorState>, // 字段/参数 cursor
    frames: mpsc::Receiver<RemoteFrame>, // 字段/参数 frames
} // 结束代码块

impl ControllerEvents { // 实现方法或特征
    pub async fn recv(&mut self) -> Option<ControllerEvent> { // 定义公开异步函数 recv
        tokio::select! { // 字段/参数 tokio
            biased; // 执行语句
            Some(event) = self.control.recv() => Some(event), // 构造有值选项
            Some(cursor) = self.cursor.recv() => Some(ControllerEvent::Cursor(cursor)), // 构造有值选项
            Some(frame) = self.frames.recv() => Some(ControllerEvent::Frame(frame)), // 构造有值选项
            else => None, // 否则分支
        } // 结束代码块
    } // 结束代码块

    pub fn try_recv(&mut self) -> Result<ControllerEvent, mpsc::error::TryRecvError> { // 定义公开函数 try_recv
        match self.control.try_recv() { // 模式匹配分支
            Ok(event) => Ok(event), // 返回成功结果
            Err(control_state) => match self.cursor.try_recv() { // 返回错误结果
                Ok(cursor) => Ok(ControllerEvent::Cursor(cursor)), // 返回成功结果
                Err(_) => match self.frames.try_recv() { // 返回错误结果
                    Ok(frame) => Ok(ControllerEvent::Frame(frame)), // 返回成功结果
                    Err(mpsc::error::TryRecvError::Empty) => Err(mpsc::error::TryRecvError::Empty), // 返回错误结果
                    Err(mpsc::error::TryRecvError::Disconnected) => Err(control_state), // 返回错误结果
                }, // 结束代码块
            }, // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[derive(Clone)] // 派生常用特征实现
struct FrameOutput { // 定义结构体 FrameOutput
    tx: mpsc::Sender<RemoteFrame>, // 字段/参数 tx
    repaint: Arc<dyn Fn() + Send + Sync>, // 字段/参数 repaint
} // 结束代码块

impl ControllerSession { // 实现方法或特征
    pub fn connect(runtime: &tokio::runtime::Handle, config: ControllerConfig) -> Self { // 定义公开函数 connect
        Self::connect_with_repaint(runtime, config, || {}) // 执行语句
    } // 结束代码块

    pub fn connect_with_repaint( // 定义公开函数 connect_with_repaint
        runtime: &tokio::runtime::Handle, // 字段/参数 runtime
        config: ControllerConfig, // 字段/参数 config
        repaint: impl Fn() + Send + Sync + 'static, // 字段/参数 repaint
    ) -> Self { // 执行语句
        let (cmd_tx, cmd_rx) = mpsc::channel(COMMAND_QUEUE); // 解构绑定变量
        let (event_tx, event_rx) = mpsc::channel(EVENT_QUEUE); // 解构绑定变量
        let (cursor_tx, cursor_rx) = aurora_p2p::network::latest::channel(); // 解构绑定变量
        let (frame_tx, frame_rx) = mpsc::channel(FRAME_EVENT_QUEUE); // 解构绑定变量
        let native_cursor_active = Arc::new(AtomicBool::new(false)); // 绑定变量 native_cursor_active
        let task_native_cursor = native_cursor_active.clone(); // 绑定变量 task_native_cursor
        let output = FrameOutput { // 绑定变量 output
            tx: frame_tx, // 字段/参数 tx
            repaint: Arc::new(repaint), // 字段/参数 repaint
        }; // 结束代码块
        let task = runtime.spawn(async move { // 绑定变量 task
            run_controller( // 调用 run_controller
                config, // 传入或列举 config
                cmd_rx, // 传入或列举 cmd_rx
                event_tx, // 传入或列举 event_tx
                cursor_tx, // 传入或列举 cursor_tx
                output, // 传入或列举 output
                task_native_cursor, // 传入或列举 task_native_cursor
            ) // 结束代码块
            .await; // 等待异步操作完成
        }); // 结束代码块
        Self { // 构造或分支 Self
            commands: cmd_tx, // 字段/参数 commands
            events: ControllerEvents { // 字段/参数 events
                control: event_rx, // 字段/参数 control
                cursor: cursor_rx, // 字段/参数 cursor
                frames: frame_rx, // 字段/参数 frames
            }, // 结束代码块
            native_cursor_active, // 传入或列举 native_cursor_active
            task, // 传入或列举 task
        } // 结束代码块
    } // 结束代码块

    pub fn set_native_cursor_active(&self, active: bool) { // 定义公开函数 set_native_cursor_active
        self.native_cursor_active.store(active, Ordering::Relaxed); // 执行语句
    } // 结束代码块

    pub fn try_command(&self, command: ControllerCommand) -> bool { // 定义公开函数 try_command
        if matches!(command, ControllerCommand::PointerMove { .. }) && self.commands.capacity() <= 8 // 条件判断
        { // 开始代码块
            return false; // 返回结果
        } // 结束代码块
        self.commands.try_send(command).is_ok() // 执行语句
    } // 结束代码块

    pub fn stop(&mut self) { // 定义公开函数 stop
        let _ = self.commands.try_send(ControllerCommand::Stop); // 绑定变量 _
        self.task.abort(); // 执行语句
    } // 结束代码块
} // 结束代码块

impl Drop for ControllerSession { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        self.task.abort(); // 执行语句
    } // 结束代码块
} // 结束代码块

/// 新的被控端会话会将帧序号重置为 0，因此控制端在接受新帧前
/// 必须清除上一会话的高水位标记。


/// 解包一个被控端载荷。被控端发送 `PlainVideoEnabled` 后，每个载荷都携带
/// 一个 1 字节的线路标签：`WIRE_PLAIN_TAG` 标识明文 bincode 视频，
/// `WIRE_SEALED_TAG` 标识 Noise 密文。在此之前（或对接旧版被控端时），
/// 载荷为无标签密文并按密文解包；绝不将未知字节当作明文信任。
fn open_host_payload( // 定义函数 open_host_payload
    session: &mut SecureSession, // 字段/参数 session
    payload: &[u8], // 字段/参数 payload
    plain_video: bool, // 字段/参数 plain_video
) -> Result<HostMessage, ProtoError> { // 执行语句
    if plain_video { // 条件判断
        if let [aurora_proto::proto::WIRE_PLAIN_TAG, rest @ ..] = payload { // 模式匹配条件分支
            return decode_host(rest); // 返回结果
        } // 结束代码块
        if let [aurora_proto::proto::WIRE_SEALED_TAG, rest @ ..] = payload { // 模式匹配条件分支
            let opened = session // 绑定变量 opened
                .open(rest) // 调用方法 open
                .map_err(|_| ProtoError::Crypto("会话密文校验失败".into()))?; // 错误处理与转换
            return decode_host(&opened); // 返回结果
        } // 结束代码块
    } // 结束代码块
    let opened = session // 绑定变量 opened
        .open(payload) // 调用方法 open
        .map_err(|_| ProtoError::Crypto("会话密文校验失败".into()))?; // 错误处理与转换
    decode_host(&opened) // 调用 decode_host
} // 结束代码块

fn heartbeat_expired(last_inbound: Instant, now: Instant, timeout: Duration) -> bool { // 定义函数 heartbeat_expired
    now.saturating_duration_since(last_inbound) > timeout // 执行语句
} // 结束代码块

#[derive(Default)] // 派生常用特征实现
struct ReconnectState { // 定义结构体 ReconnectState
    attempt: u32, // 字段/参数 attempt
    preferred: Option<IpFamily>, // 字段/参数 preferred
} // 结束代码块

async fn run_controller( // 定义异步函数 run_controller
    mut config: ControllerConfig, // 执行语句
    mut commands: mpsc::Receiver<ControllerCommand>, // 执行语句
    events: mpsc::Sender<ControllerEvent>, // 字段/参数 events
    cursor_tx: aurora_p2p::network::latest::Sender<CursorState>, // 字段/参数 cursor_tx
    frames: FrameOutput, // 字段/参数 frames
    native_cursor_active: Arc<AtomicBool>, // 字段/参数 native_cursor_active
) { // 执行语句
    let mut reconnect = ReconnectState::default(); // 声明可变变量 reconnect
    loop { // 持续循环
        if reconnect.attempt == 0 { // 条件判断
            emit_status(&events, ControllerStatus::Connecting); // 调用 emit_status
        } // 结束代码块
        let reason = match connect_once( // 绑定变量 reason
            &config, // 执行语句
            &mut commands, // 执行语句
            &events, // 执行语句
            &cursor_tx, // 执行语句
            &frames, // 执行语句
            &native_cursor_active, // 执行语句
            &mut reconnect, // 执行语句
        ) // 结束代码块
        .await // 等待异步操作完成
        { // 开始代码块
                Ok(()) => { // 返回成功结果
                    emit_status(&events, ControllerStatus::Stopped("远程会话已结束".into())); // 调用 emit_status
                    return; // 返回结果
                } // 结束代码块
                Err(Failure::Auth(reason)) => { // 返回错误结果
                    emit_status(&events, ControllerStatus::AuthFailed(reason)); // 调用 emit_status
                    return; // 返回结果
                } // 结束代码块
                Err(Failure::Stopped) => { // 返回错误结果
                    emit_status(&events, ControllerStatus::Stopped("已断开远程会话".into())); // 调用 emit_status
                    return; // 返回结果
                } // 结束代码块
                Err(Failure::Network(reason)) => reason, // 返回错误结果
                Err(Failure::RouteSwitch { family, reason }) => { // 返回错误结果
                    reconnect.preferred = Some(family); // 赋值 reconnect.preferred
                    reason // 执行语句
                } // 结束代码块
            }; // 结束代码块
        if !config.auto_reconnect { // 条件判断
            emit_status(&events, ControllerStatus::Stopped(reason)); // 调用 emit_status
            return; // 返回结果
        } // 结束代码块
        reconnect.attempt = reconnect.attempt.saturating_add(1); // 赋值 reconnect.attempt
        let attempt = reconnect.attempt; // 绑定变量 attempt
        emit_status(&events, ControllerStatus::Reconnecting { attempt, reason }); // 调用 emit_status
        let delay = RECONNECT_BASE // 绑定变量 delay
            .saturating_mul(1 << attempt.min(4)) // 调用方法 saturating_mul
            .min(RECONNECT_MAX); // 调用方法 min
        tokio::time::sleep(delay).await; // 字段/参数 tokio
        while let Ok(command) = commands.try_recv() { // 模式匹配循环
            match command { // 模式匹配分支
                ControllerCommand::Stop => { // 匹配分支处理
                    emit_status(&events, ControllerStatus::Stopped("已断开远程会话".into())); // 调用 emit_status
                    return; // 返回结果
                } // 结束代码块
                ControllerCommand::SetQuality(update) => { // 匹配分支处理
                    config.quality = aurora_client_core::repository::settings_repository::ORIGINAL_QUALITY; // 赋值 config.quality
                    config.max_width = aurora_client_core::repository::settings_repository::ORIGINAL_MAX_WIDTH; // 赋值 config.max_width
                    config.target_fps = update.target_fps.clamp( // 赋值 config.target_fps
                        aurora_client_core::repository::settings_repository::MIN_TARGET_FPS, // 字段/参数 aurora_client_core
                        aurora_client_core::repository::settings_repository::MAX_TARGET_FPS, // 字段/参数 aurora_client_core
                    ); // 执行语句
                } // 结束代码块
                _ => {} // 匹配分支处理
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

enum Failure { // 定义枚举 Failure
    Network(String), // 调用 Network
    RouteSwitch { family: IpFamily, reason: String }, // 构造或分支 RouteSwitch
    Auth(String), // 调用 Auth
    Stopped, // 构造或分支 Stopped
} // 结束代码块

impl From<anyhow::Error> for Failure { // 实现方法或特征
    fn from(value: anyhow::Error) -> Self { // 定义函数 from
        Self::Network(value.to_string()) // 执行语句
    } // 结束代码块
} // 结束代码块

impl Failure { // 实现方法或特征
    fn on_relay_loss(fallback: Option<IpFamily>, reason: String) -> Self { // 定义函数 on_relay_loss
        match fallback { // 模式匹配分支
            Some(family) => Self::RouteSwitch { family, reason }, // 构造有值选项
            None => Self::Network(reason), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

async fn connect_once( // 定义异步函数 connect_once
    config: &ControllerConfig, // 字段/参数 config
    commands: &mut mpsc::Receiver<ControllerCommand>, // 字段/参数 commands
    events: &mpsc::Sender<ControllerEvent>, // 字段/参数 events
    cursor_tx: &aurora_p2p::network::latest::Sender<CursorState>, // 字段/参数 cursor_tx
    frames: &FrameOutput, // 字段/参数 frames
    native_cursor_active: &Arc<AtomicBool>, // 字段/参数 native_cursor_active
    reconnect: &mut ReconnectState, // 字段/参数 reconnect
) -> Result<(), Failure> { // 执行语句
    let code = // 绑定变量 code
        normalize_code(&config.code).map_err(|_| Failure::Auth("会话码格式不正确".into()))?; // 调用 normalize_code
    aurora_proto::proto::validate_password(&config.password) // 字段/参数 aurora_proto
        .map_err(|_| Failure::Auth("密码至少 12 位，且不能是纯数字".into()))?; // 错误处理与转换
    let p2p_server = aurora_p2p::p2p::derive_p2p_endpoint( // 绑定变量 p2p_server
        &config.relay_url, // 执行语句
        config.p2p_server.as_deref(), // 执行语句
    ) // 结束代码块
        .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换

    let (mut ws, route, endpoint) = // 解构绑定变量
        connect_relay_with_preference(&config.relay_url, reconnect.preferred).await?; // 调用 connect_relay_with_preference
    reconnect.preferred = reconnect.preferred.filter(|&family| family == route.family); // 赋值 reconnect.preferred
    let fallback = (!endpoint.is_ip_literal()).then_some(route.family.other()); // 绑定变量 fallback
    join_room(&mut ws, &code) // 调用 join_room
        .await // 等待异步操作完成
        .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
    emit_status(events, ControllerStatus::Authenticating); // 调用 emit_status
    let mut wire = RelayWire::new(ws); // 声明可变变量 wire
    let mut session = tokio::time::timeout( // 声明可变变量 session
        HANDSHAKE_TIMEOUT, // 构造或分支 HANDSHAKE_TIMEOUT
        aurora_proto::proto::handshake_initiator(&config.password, &code, &mut wire), // 字段/参数 aurora_proto
    ) // 结束代码块
    .await // 等待异步操作完成
    .map_err(|_| Failure::Auth("加密握手超时".into()))? // 错误处理与转换
    .map_err(|err| { // 错误处理与转换
        if wire.connection_failed() { // 条件判断
            Failure::on_relay_loss(fallback, err.to_string()) // 执行语句
        } else { // 否则分支
            Failure::Auth("密码错误或对端未响应".into()) // 执行语句
        } // 结束代码块
    })?; // 错误向上传播

    let ffmpeg = aurora_video::ffmpeg_path(); // 绑定变量 ffmpeg
    let mut client_os = std::env::consts::OS.to_string(); // 声明可变变量 client_os
    if ffmpeg.is_some() { // 条件判断
        client_os.push_str(aurora_proto::proto::H264_HELLO_SUFFIX); // 执行语句
    } // 结束代码块
    // 桌面控制端声明：接受明文画面（低延迟）与独立光标通道（被控端省资源）。
    client_os.push_str(aurora_proto::proto::PLAIN_VIDEO_HELLO_SUFFIX); // 执行语句
    client_os.push_str(aurora_proto::proto::CURSOR_META_HELLO_SUFFIX); // 执行语句
    let hello = ControlMessage::Hello { // 绑定变量 hello
        version: aurora_proto::proto::PROTOCOL_VERSION, // 字段/参数 version
        client_name: config.client_name.clone(), // 字段/参数 client_name
        client_os, // 传入或列举 client_os
        app_version: env!("CARGO_PKG_VERSION").into(), // 字段/参数 app_version
    }; // 结束代码块
    send_control(&mut session, &mut wire, &hello) // 调用 send_control
        .await // 等待异步操作完成
        .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换

    let (welcome_version, welcome, welcome_code) = wait_welcome(&mut session, &mut wire) // 解构绑定变量
        .await // 等待异步操作完成
        .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
    validate_welcome(welcome_version, &welcome.app_version, &welcome_code, &code) // 调用 validate_welcome
        .map_err(Failure::Auth)?; // 错误处理与转换
    if welcome.app_version != env!("CARGO_PKG_VERSION") { // 条件判断
        let _ = events // 绑定变量 _
            .send(ControllerEvent::Notice( // 调用方法 send
                NoticeLevel::Warning, // 执行语句
                format!( // 格式化字符串
                    "版本提示：被控端版本为 v{}，本机版本为 v{}，建议使用相同版本", // 执行语句
                    welcome.app_version, // 执行语句
                    env!("CARGO_PKG_VERSION") // 执行语句
                ), // 结束代码块
            )) // 执行语句
            .await; // 等待异步操作完成
    } // 结束代码块
    *reconnect = ReconnectState::default(); // 赋值 *reconnect
    let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed); // 绑定变量 session_id
    events // 执行语句
        .send(ControllerEvent::Status(ControllerStatus::Connected { // 调用方法 send
            session_id, // 传入或列举 session_id
            host: welcome.device_name.clone(), // 字段/参数 host
            os: welcome.os.clone(), // 字段/参数 os
            monitors: welcome.monitors.clone(), // 字段/参数 monitors
        })) // 执行语句
        .await // 等待异步操作完成
        .map_err(|_| Failure::Stopped)?; // 错误处理与转换

    let link = ControllerLink::new(wire, session); // 绑定变量 link
    let writer_failed = link.writer_failed.clone(); // 绑定变量 writer_failed
    match connected_loop( // 模式匹配分支
        config, // 传入或列举 config
        link, // 传入或列举 link
        commands, // 传入或列举 commands
        events, // 传入或列举 events
        cursor_tx, // 传入或列举 cursor_tx
        frames, // 传入或列举 frames
        native_cursor_active, // 传入或列举 native_cursor_active
        p2p_server, // 传入或列举 p2p_server
        &code, // 执行语句
        route, // 传入或列举 route
        endpoint, // 传入或列举 endpoint
        session_id, // 传入或列举 session_id
        ffmpeg, // 传入或列举 ffmpeg
    ) // 结束代码块
    .await // 等待异步操作完成
    { // 开始代码块
        Err(Failure::Network(reason)) if writer_failed.load(Ordering::Acquire) => { // 返回错误结果
            Err(Failure::on_relay_loss(fallback, reason)) // 返回错误结果
        } // 结束代码块
        result => result, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

fn validate_welcome( // 定义函数 validate_welcome
    version: u16, // 字段/参数 version
    host_version: &str, // 字段/参数 host_version
    session_code: &str, // 字段/参数 session_code
    expected_code: &str, // 字段/参数 expected_code
) -> std::result::Result<(), String> { // 执行语句
    if version != PROTOCOL_VERSION { // 条件判断
        return Err(format!( // 返回结果
            "协议版本不一致：被控端协议 v{}，当前客户端协议 v{}，请使用相同版本的 aurora-desk", // 执行语句
            version, PROTOCOL_VERSION // 执行语句
        )); // 执行语句
    } // 结束代码块
    if session_code != expected_code { // 条件判断
        return Err("被控端会话码不匹配".into()); // 返回结果
    } // 结束代码块
    if host_version != env!("CARGO_PKG_VERSION") { // 条件判断
        log::warn!( // 字段/参数 log
            "app version mismatch: host_version={host_version}, local_version={}", // 执行语句
            env!("CARGO_PKG_VERSION") // 执行语句
        ); // 执行语句
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

async fn wait_welcome( // 定义异步函数 wait_welcome
    session: &mut SecureSession, // 字段/参数 session
    wire: &mut RelayWire, // 字段/参数 wire
) -> Result<(u16, HostInfo, String)> { // 执行语句
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15); // 绑定变量 deadline
    loop { // 持续循环
        let payload = tokio::time::timeout_at(deadline, wire.recv_payload()) // 绑定变量 payload
            .await // 等待异步操作完成
            .map_err(|_| anyhow!("等待被控端信息超时"))??; // 错误处理与转换
        let message = open_host_payload(session, &payload, false)?; // 绑定变量 message
        match message { // 模式匹配分支
            HostMessage::Welcome { // 执行语句
                version, // 传入或列举 version
                host, // 传入或列举 host
                session_code, // 传入或列举 session_code
            } => return Ok((version, host, session_code)), // 匹配分支处理
            HostMessage::Notice { level, text } => { // 匹配分支处理
                if matches!(level, aurora_proto::proto::NoticeLevel::Error) { // 条件判断
                    bail!("被控端拒绝会话: {text}"); // 立即返回错误
                } // 结束代码块
                log::warn!("handshake notice: level={level:?}, text={text}"); // 字段/参数 log
            } // 结束代码块
            HostMessage::Bye { reason } => bail!("被控端关闭会话: {reason}"), // 匹配分支处理
            _ => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

enum P2pClientEvent { // 定义枚举 P2pClientEvent
    Ready { // 构造或分支 Ready
        generation: u32, // 字段/参数 generation
        local: SocketAddr, // 字段/参数 local
        remote: SocketAddr, // 字段/参数 remote
    }, // 结束代码块
    Frame { // 构造或分支 Frame
        generation: u32, // 字段/参数 generation
        message: HostMessage, // 字段/参数 message
    }, // 结束代码块
    Heartbeat { // 构造或分支 Heartbeat
        generation: u32, // 字段/参数 generation
        seq: u64, // 字段/参数 seq
    }, // 结束代码块
    Cursor(CursorState), // 调用 Cursor
    CursorShape(CursorShapeInfo), // 调用 CursorShape
    Stats(P2pDataStats), // 调用 Stats
    Failed(String), // 调用 Failed
} // 结束代码块

struct FrameDecodeJob { // 定义结构体 FrameDecodeJob
    frame: AssembledFrame, // 字段/参数 frame
    via_p2p: bool, // 字段/参数 via_p2p
    received_at: Instant, // 字段/参数 received_at
} // 结束代码块

fn emit_route(events: &mpsc::Sender<ControllerEvent>, route: &RelayChoice) { // 定义函数 emit_route
    let _ = events.try_send(ControllerEvent::Route(RouteInfo { // 绑定变量 _
        family: route.family.as_str().to_string(), // 字段/参数 family
        remote: route.remote.to_string(), // 字段/参数 remote
        rtt_ms: route.rtt_ms, // 字段/参数 rtt_ms
        alt_family: route.family.other().as_str().to_string(), // 字段/参数 alt_family
        alt_rtt_ms: route.alternative_rtt_ms, // 字段/参数 alt_rtt_ms
        reason: route.reason.clone(), // 字段/参数 reason
    })); // 执行语句
} // 结束代码块

fn route_improvement(active: Option<u64>, alternative: Option<u64>) -> Option<(u64, u64)> { // 定义函数 route_improvement
    let (active, alternative) = (active?, alternative?); // 解构绑定变量
    let improvement = active.saturating_sub(alternative); // 绑定变量 improvement
    (improvement >= 25 && improvement * 100 >= active * 30).then_some((active, alternative)) // 执行语句
} // 结束代码块

struct ClientP2p { // 定义结构体 ClientP2p
    attempted: bool, // 字段/参数 attempted
    requested_at: Option<Instant>, // 字段/参数 requested_at
    client_token: Option<[u8; 32]>, // 字段/参数 client_token
    events: Option<mpsc::Receiver<P2pClientEvent>>, // 字段/参数 events
    task: Option<tokio::task::JoinHandle<()>>, // 字段/参数 task
    active: bool, // 字段/参数 active
    generation: u32, // 字段/参数 generation
    last_activity: Instant, // 字段/参数 last_activity
    p2p_frames: u64, // 字段/参数 p2p_frames
    relay_frames: u64, // 字段/参数 relay_frames
    stats: P2pDataStats, // 字段/参数 stats
    fallback_reason: Option<String>, // 字段/参数 fallback_reason
} // 结束代码块

impl Default for ClientP2p { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            attempted: false, // 字段/参数 attempted
            requested_at: None, // 字段/参数 requested_at
            client_token: None, // 字段/参数 client_token
            events: None, // 字段/参数 events
            task: None, // 字段/参数 task
            active: false, // 字段/参数 active
            generation: 0, // 字段/参数 generation
            last_activity: Instant::now(), // 字段/参数 last_activity
            p2p_frames: 0, // 字段/参数 p2p_frames
            relay_frames: 0, // 字段/参数 relay_frames
            stats: P2pDataStats::default(), // 字段/参数 stats
            fallback_reason: None, // 字段/参数 fallback_reason
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl ClientP2p { // 实现方法或特征
    fn transport_stats(&self) -> TransportStats { // 定义函数 transport_stats
        TransportStats { // 构造或分支 TransportStats
            p2p_active: self.active, // 字段/参数 p2p_active
            generation: self.generation, // 字段/参数 generation
            p2p_frames: self.p2p_frames, // 字段/参数 p2p_frames
            relay_frames: self.relay_frames, // 字段/参数 relay_frames
            p2p_udp_datagrams_sent: self.stats.udp_datagrams_sent, // 字段/参数 p2p_udp_datagrams_sent
            p2p_udp_datagrams_received: self.stats.udp_datagrams_received, // 字段/参数 p2p_udp_datagrams_received
            p2p_bytes_received: self.stats.bytes_received, // 字段/参数 p2p_bytes_received
            fallback_reason: self.fallback_reason.clone(), // 字段/参数 fallback_reason
        } // 结束代码块
    } // 结束代码块

    fn deactivate(&mut self, reason: &str) { // 定义函数 deactivate
        if self.active { // 条件判断
            self.generation = self.generation.saturating_add(1); // 赋值 self.generation
        } // 结束代码块
        self.active = false; // 赋值 self.active
        if let Some(task) = self.task.take() { // 模式匹配条件分支
            task.abort(); // 执行语句
        } // 结束代码块
        self.events = None; // 赋值 self.events
        self.fallback_reason = Some(reason.to_string()); // 赋值 self.fallback_reason
    } // 结束代码块
} // 结束代码块

fn spawn_p2p_client( // 定义函数 spawn_p2p_client
    server: SocketAddr, // 字段/参数 server
    code: String, // 字段/参数 code
    password: String, // 字段/参数 password
    session_id: [u8; 32], // 字段/参数 session_id
    generation: u32, // 字段/参数 generation
    plain_video: Arc<AtomicBool>, // 字段/参数 plain_video
    events: mpsc::Sender<P2pClientEvent>, // 字段/参数 events
) -> tokio::task::JoinHandle<()> { // 执行语句
    tokio::spawn(async move { // 字段/参数 tokio
        let mut p2p = match connect_controller( // 声明可变变量 p2p
            server, // 传入或列举 server
            &code, // 执行语句
            &password, // 执行语句
            &session_id, // 执行语句
            generation, // 传入或列举 generation
            plain_video, // 传入或列举 plain_video
            P2P_SETUP_TIMEOUT, // 构造或分支 P2P_SETUP_TIMEOUT
        ) // 结束代码块
        .await // 等待异步操作完成
        { // 开始代码块
            Ok(p2p) => p2p, // 返回成功结果
            Err(error) => { // 返回错误结果
                let _ = events // 绑定变量 _
                    .send(P2pClientEvent::Failed(format!("{error:#}"))) // 调用方法 send
                    .await; // 等待异步操作完成
                return; // 返回结果
            } // 结束代码块
        }; // 结束代码块
        if events // 条件判断
            .send(P2pClientEvent::Ready { // 调用方法 send
                generation, // 传入或列举 generation
                local: p2p.local_addr(), // 字段/参数 local
                remote: p2p.remote_addr(), // 字段/参数 remote
            }) // 结束代码块
            .await // 等待异步操作完成
            .is_err() // 调用方法 is_err
        { // 开始代码块
            return; // 返回结果
        } // 结束代码块
        let mut received_since_stats = 0_u64; // 声明可变变量 received_since_stats
        loop { // 持续循环
            match p2p.recv_message().await { // 模式匹配分支
                Ok( // 返回成功结果
                    message @ (HostMessage::FrameChunk { generation, .. } // 执行语句
                    | HostMessage::FrameRect { generation, .. }), // 执行语句
                ) => { // 匹配分支处理
                    received_since_stats = received_since_stats.saturating_add(1); // 赋值 received_since_stats
                    if events // 条件判断
                        .send(P2pClientEvent::Frame { // 调用方法 send
                            generation, // 传入或列举 generation
                            message, // 传入或列举 message
                        }) // 结束代码块
                        .await // 等待异步操作完成
                        .is_err() // 调用方法 is_err
                    { // 开始代码块
                        return; // 返回结果
                    } // 结束代码块
                } // 结束代码块
                Ok(HostMessage::P2pHeartbeat { generation, seq }) => { // 返回成功结果
                    if events // 条件判断
                        .send(P2pClientEvent::Heartbeat { generation, seq }) // 调用方法 send
                        .await // 等待异步操作完成
                        .is_err() // 调用方法 is_err
                    { // 开始代码块
                        return; // 返回结果
                    } // 结束代码块
                    // 即使画面静止，心跳也是天然的 2 秒时钟；借此保持 UDP 计数器刷新。
                    if events // 条件判断
                        .send(P2pClientEvent::Stats(p2p.stats())) // 调用方法 send
                        .await // 等待异步操作完成
                        .is_err() // 调用方法 is_err
                    { // 开始代码块
                        return; // 返回结果
                    } // 结束代码块
                } // 结束代码块
                Ok(HostMessage::Bye { reason }) => { // 返回成功结果
                    let _ = events // 绑定变量 _
                        .send(P2pClientEvent::Failed(format!("被控端结束 P2P: {reason}"))) // 调用方法 send
                        .await; // 等待异步操作完成
                    return; // 返回结果
                } // 结束代码块
                Ok(HostMessage::CursorPos { // 返回成功结果
                    monitor_id, // 传入或列举 monitor_id
                    x, // 传入或列举 x
                    y, // 传入或列举 y
                    visible, // 传入或列举 visible
                    hash, // 传入或列举 hash
                }) => { // 匹配分支处理
                    if events // 条件判断
                        .send(P2pClientEvent::Cursor(CursorState { // 调用方法 send
                            monitor_id, // 传入或列举 monitor_id
                            x, // 传入或列举 x
                            y, // 传入或列举 y
                            visible, // 传入或列举 visible
                            hash, // 传入或列举 hash
                        })) // 执行语句
                        .await // 等待异步操作完成
                        .is_err() // 调用方法 is_err
                    { // 开始代码块
                        return; // 返回结果
                    } // 结束代码块
                } // 结束代码块
                Ok(HostMessage::CursorShape { // 返回成功结果
                    hash, // 传入或列举 hash
                    width, // 传入或列举 width
                    height, // 传入或列举 height
                    hotspot_x, // 传入或列举 hotspot_x
                    hotspot_y, // 传入或列举 hotspot_y
                    png, // 传入或列举 png
                }) => { // 匹配分支处理
                    if events // 条件判断
                        .send(P2pClientEvent::CursorShape(CursorShapeInfo { // 调用方法 send
                            hash, // 传入或列举 hash
                            width, // 传入或列举 width
                            height, // 传入或列举 height
                            hotspot_x, // 传入或列举 hotspot_x
                            hotspot_y, // 传入或列举 hotspot_y
                            png, // 传入或列举 png
                        })) // 执行语句
                        .await // 等待异步操作完成
                        .is_err() // 调用方法 is_err
                    { // 开始代码块
                        return; // 返回结果
                    } // 结束代码块
                } // 结束代码块
                Ok(_) => {} // 返回成功结果
                Err(error) => { // 返回错误结果
                    let _ = events // 绑定变量 _
                        .send(P2pClientEvent::Failed(format!("{error:#}"))) // 调用方法 send
                        .await; // 等待异步操作完成
                    return; // 返回结果
                } // 结束代码块
            } // 结束代码块
            if received_since_stats >= 20 { // 条件判断
                received_since_stats = 0; // 赋值 received_since_stats
                if events // 条件判断
                    .send(P2pClientEvent::Stats(p2p.stats())) // 调用方法 send
                    .await // 等待异步操作完成
                    .is_err() // 调用方法 is_err
                { // 开始代码块
                    return; // 返回结果
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    }) // 结束代码块
} // 结束代码块

type WsSink = futures_util::stream::SplitSink<Ws, Message>; // 定义类型别名 WsSink
type WsStream = futures_util::stream::SplitStream<Ws>; // 定义类型别名 WsStream

const CONTROLLER_CONTROL_QUEUE: usize = 64; // 定义常量 CONTROLLER_CONTROL_QUEUE

enum ControllerOutbound { // 定义枚举 ControllerOutbound
    Control(ControlMessage), // 调用 Control
    MouseButtonAt { // 构造或分支 MouseButtonAt
        monitor_id: u32, // 字段/参数 monitor_id
        x: f64, // 字段/参数 x
        y: f64, // 字段/参数 y
        button: MouseButton, // 字段/参数 button
        action: MouseEventKind, // 字段/参数 action
    }, // 结束代码块
    FlushPointerThen(ControlMessage), // 调用 FlushPointerThen
    Raw(Message), // 调用 Raw
} // 结束代码块

struct ControllerLink { // 定义结构体 ControllerLink
    session: Arc<parking_lot::Mutex<SecureSession>>, // 字段/参数 session
    control_tx: mpsc::Sender<ControllerOutbound>, // 字段/参数 control_tx
    pointer_tx: aurora_p2p::network::latest::Sender<(u32, f64, f64)>, // 字段/参数 pointer_tx
    incoming: WsStream, // 字段/参数 incoming
    writer_failed: Arc<AtomicBool>, // 字段/参数 writer_failed
    writer: tokio::task::JoinHandle<()>, // 字段/参数 writer
} // 结束代码块

impl ControllerLink { // 实现方法或特征
    fn new(wire: RelayWire, session: SecureSession) -> Self { // 定义函数 new
        let (sink, incoming) = wire.ws.split(); // 解构绑定变量
        let session = Arc::new(parking_lot::Mutex::new(session)); // 绑定变量 session
        let (control_tx, control_rx) = mpsc::channel(CONTROLLER_CONTROL_QUEUE); // 解构绑定变量
        let (pointer_tx, pointer_rx) = aurora_p2p::network::latest::channel(); // 解构绑定变量
        let writer_failed = Arc::new(AtomicBool::new(false)); // 绑定变量 writer_failed
        let writer = spawn_controller_writer( // 绑定变量 writer
            sink, // 传入或列举 sink
            session.clone(), // 执行语句
            control_rx, // 传入或列举 control_rx
            pointer_rx, // 传入或列举 pointer_rx
            writer_failed.clone(), // 执行语句
        ); // 执行语句
        Self { // 构造或分支 Self
            session, // 传入或列举 session
            control_tx, // 传入或列举 control_tx
            pointer_tx, // 传入或列举 pointer_tx
            incoming, // 传入或列举 incoming
            writer_failed, // 传入或列举 writer_failed
            writer, // 传入或列举 writer
        } // 结束代码块
    } // 结束代码块

    fn connection_failed(&self) -> bool { // 定义函数 connection_failed
        self.writer_failed.load(Ordering::Acquire) // 执行语句
    } // 结束代码块

    async fn send_control(&self, message: ControlMessage) -> Result<()> { // 定义异步函数 send_control
        self.control_tx // 执行语句
            .send(ControllerOutbound::Control(message)) // 调用方法 send
            .await // 等待异步操作完成
            .map_err(|_| anyhow!("中继写队列已关闭")) // 错误处理与转换
    } // 结束代码块

    async fn send_mouse_button_at( // 定义异步函数 send_mouse_button_at
        &self, // 执行语句
        monitor_id: u32, // 字段/参数 monitor_id
        x: f64, // 字段/参数 x
        y: f64, // 字段/参数 y
        button: MouseButton, // 字段/参数 button
        action: MouseEventKind, // 字段/参数 action
    ) -> Result<()> { // 执行语句
        self.control_tx // 执行语句
            .send(ControllerOutbound::MouseButtonAt { // 调用方法 send
                monitor_id, // 传入或列举 monitor_id
                x, // 传入或列举 x
                y, // 传入或列举 y
                button, // 传入或列举 button
                action, // 传入或列举 action
            }) // 结束代码块
            .await // 等待异步操作完成
            .map_err(|_| anyhow!("中继写队列已关闭")) // 错误处理与转换
    } // 结束代码块

    async fn send_flush_pointer_then(&self, message: ControlMessage) -> Result<()> { // 定义异步函数 send_flush_pointer_then
        self.control_tx // 执行语句
            .send(ControllerOutbound::FlushPointerThen(message)) // 调用方法 send
            .await // 等待异步操作完成
            .map_err(|_| anyhow!("中继写队列已关闭")) // 错误处理与转换
    } // 结束代码块

    fn queue_pointer(&self, monitor_id: u32, x: f64, y: f64) -> Result<()> { // 定义函数 queue_pointer
        self.pointer_tx // 执行语句
            .replace((monitor_id, x, y)) // 调用方法 replace
            .map(|_| ()) // 映射转换值
            .map_err(|_| anyhow!("中继指针写队列已关闭")) // 错误处理与转换
    } // 结束代码块

    async fn send_raw(&self, message: Message) -> Result<()> { // 定义异步函数 send_raw
        self.control_tx // 执行语句
            .send(ControllerOutbound::Raw(message)) // 调用方法 send
            .await // 等待异步操作完成
            .map_err(|_| anyhow!("中继写队列已关闭")) // 错误处理与转换
    } // 结束代码块

    async fn recv_payload(&mut self) -> Result<Vec<u8>> { // 定义异步函数 recv_payload
        loop { // 持续循环
            let message = self // 绑定变量 message
                .incoming // 调用方法 incoming
                .next() // 调用方法 next
                .await // 等待异步操作完成
                .ok_or_else(|| { // 错误处理与转换
                    self.writer_failed.store(true, Ordering::Release); // 执行语句
                    anyhow!("中继连接已关闭") // 执行语句
                })? // 错误向上传播
                .inspect_err(|_| { // 调用方法 inspect_err
                    self.writer_failed.store(true, Ordering::Release); // 执行语句
                })?; // 错误向上传播
            match message { // 模式匹配分支
                Message::Text(text) => { // 匹配分支处理
                    let parsed: RelayServerMessage = // 绑定变量 parsed
                        serde_json::from_str(text.as_str()).map_err(|err| { // 字段/参数 serde_json
                            anyhow!("中继消息格式错误: {err}") // 执行语句
                        })?; // 错误向上传播
                    match parsed { // 模式匹配分支
                        RelayServerMessage::Payload { data } => return Ok(data), // 匹配分支处理
                        RelayServerMessage::Error { error } => { // 匹配分支处理
                            bail!("中继拒绝: {error:?}"); // 立即返回错误
                        } // 结束代码块
                        RelayServerMessage::PeerLeft => { // 匹配分支处理
                            bail!("对端已离开房间"); // 立即返回错误
                        } // 结束代码块
                        RelayServerMessage::Pong => {} // 匹配分支处理
                        _ => {} // 匹配分支处理
                    } // 结束代码块
                } // 结束代码块
                Message::Binary(data) => { // 匹配分支处理
                    if data.len() > MAX_WS_MESSAGE { // 条件判断
                        bail!("中继消息过大"); // 立即返回错误
                    } // 结束代码块
                    return Ok(data.to_vec()); // 返回结果
                } // 结束代码块
                Message::Ping(data) => { // 匹配分支处理
                    self.send_raw(Message::Pong(data)).await?; // 调用 send_raw
                } // 结束代码块
                Message::Pong(_) | Message::Frame(_) => {} // 匹配分支处理
                Message::Close(frame) => { // 匹配分支处理
                    self.writer_failed.store(true, Ordering::Release); // 执行语句
                    let reason = frame // 绑定变量 reason
                        .map(|f| f.reason.to_string()) // 映射转换值
                        .unwrap_or_else(|| "对端关闭".into()); // 调用方法 unwrap_or_else
                    bail!("中继连接关闭: {reason}"); // 立即返回错误
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn open_host(&self, payload: &[u8], plain_video: bool) -> Result<HostMessage, ProtoError> { // 定义函数 open_host
        let mut guard = self.session.lock(); // 声明可变变量 guard
        open_host_payload(&mut guard, payload, plain_video) // 调用 open_host_payload
    } // 结束代码块
} // 结束代码块

impl Drop for ControllerLink { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        self.writer.abort(); // 执行语句
    } // 结束代码块
} // 结束代码块

fn spawn_controller_writer( // 定义函数 spawn_controller_writer
    mut sink: WsSink, // 执行语句
    session: Arc<parking_lot::Mutex<SecureSession>>, // 字段/参数 session
    mut control_rx: mpsc::Receiver<ControllerOutbound>, // 执行语句
    mut pointer_rx: aurora_p2p::network::latest::Receiver<(u32, f64, f64)>, // 执行语句
    writer_failed: Arc<AtomicBool>, // 字段/参数 writer_failed
) -> tokio::task::JoinHandle<()> { // 执行语句
    tokio::spawn(async move { // 字段/参数 tokio
        loop { // 持续循环
            tokio::select! { // 字段/参数 tokio
                biased; // 执行语句
                outbound = control_rx.recv() => { // 匹配分支处理
                    let Some(outbound) = outbound else { // 绑定变量 Some
                        return; // 返回结果
                    }; // 结束代码块
                    if feed_controller_outbound(&mut sink, &session, &mut pointer_rx, outbound) // 条件判断
                        .await // 等待异步操作完成
                        .is_err() // 调用方法 is_err
                    { // 开始代码块
                        writer_failed.store(true, Ordering::Release); // 执行语句
                        return; // 返回结果
                    } // 结束代码块
                    for _ in 0..15 { // 遍历循环
                        match control_rx.try_recv() { // 模式匹配分支
                            Ok(next) => { // 返回成功结果
                                if feed_controller_outbound(&mut sink, &session, &mut pointer_rx, next) // 条件判断
                                    .await // 等待异步操作完成
                                    .is_err() // 调用方法 is_err
                                { // 开始代码块
                                    writer_failed.store(true, Ordering::Release); // 执行语句
                                    return; // 返回结果
                                } // 结束代码块
                            } // 结束代码块
                            Err(_) => break, // 返回错误结果
                        } // 结束代码块
                    } // 结束代码块
                    if sink.flush().await.is_err() { // 条件判断
                        writer_failed.store(true, Ordering::Release); // 执行语句
                        return; // 返回结果
                    } // 结束代码块
                } // 结束代码块
                pos = pointer_rx.recv() => { // 匹配分支处理
                    let Some((monitor_id, x, y)) = pos else { // 绑定变量 Some
                        return; // 返回结果
                    }; // 结束代码块
                    if feed_control_msg( // 条件判断
                        &mut sink, // 执行语句
                        &session, // 执行语句
                        &ControlMessage::PointerMove { monitor_id, x, y }, // 执行语句
                    ) // 结束代码块
                    .await // 等待异步操作完成
                    .is_err() // 调用方法 is_err
                        || sink.flush().await.is_err() // 执行语句
                    { // 开始代码块
                        writer_failed.store(true, Ordering::Release); // 执行语句
                        return; // 返回结果
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    }) // 结束代码块
} // 结束代码块

async fn feed_controller_outbound( // 定义异步函数 feed_controller_outbound
    sink: &mut WsSink, // 字段/参数 sink
    session: &parking_lot::Mutex<SecureSession>, // 字段/参数 session
    pointer_rx: &mut aurora_p2p::network::latest::Receiver<(u32, f64, f64)>, // 字段/参数 pointer_rx
    outbound: ControllerOutbound, // 字段/参数 outbound
) -> Result<()> { // 执行语句
    match outbound { // 模式匹配分支
        ControllerOutbound::Control(message) => feed_control_msg(sink, session, &message).await, // 匹配分支处理
        ControllerOutbound::MouseButtonAt { // 执行语句
            monitor_id, // 传入或列举 monitor_id
            x, // 传入或列举 x
            y, // 传入或列举 y
            button, // 传入或列举 button
            action, // 传入或列举 action
        } => { // 匹配分支处理
            // 点击携带最新权威坐标，丢弃先前尚未发出的过期移动。
            while pointer_rx.try_recv().is_ok() {} // 条件循环
            feed_control_msg( // 调用 feed_control_msg
                sink, // 传入或列举 sink
                session, // 传入或列举 session
                &ControlMessage::PointerMove { monitor_id, x, y }, // 执行语句
            ) // 结束代码块
            .await?; // 等待异步操作完成
            feed_control_msg(sink, session, &ControlMessage::MouseButton { button, action }).await // 调用 feed_control_msg
        } // 结束代码块
        ControllerOutbound::FlushPointerThen(message) => { // 匹配分支处理
            if let Ok((monitor_id, x, y)) = pointer_rx.try_recv() { // 模式匹配条件分支
                feed_control_msg( // 调用 feed_control_msg
                    sink, // 传入或列举 sink
                    session, // 传入或列举 session
                    &ControlMessage::PointerMove { monitor_id, x, y }, // 执行语句
                ) // 结束代码块
                .await?; // 等待异步操作完成
            } // 结束代码块
            feed_control_msg(sink, session, &message).await // 调用 feed_control_msg
        } // 结束代码块
        ControllerOutbound::Raw(message) => { // 匹配分支处理
            sink.feed(message).await?; // 错误向上传播
            Ok(()) // 返回成功结果
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

async fn feed_control_msg( // 定义异步函数 feed_control_msg
    sink: &mut WsSink, // 字段/参数 sink
    session: &parking_lot::Mutex<SecureSession>, // 字段/参数 session
    message: &ControlMessage, // 字段/参数 message
) -> Result<()> { // 执行语句
    let plain = encode_control(message)?; // 绑定变量 plain
    // 在 await socket 之前释放锁，保证 Noise nonce 严格按实际发送顺序递增且不阻塞读解密。
    let sealed = session.lock().seal(&plain)?; // 绑定变量 sealed
    if sealed.len() > MAX_WS_MESSAGE { // 条件判断
        bail!("中继消息过大"); // 立即返回错误
    } // 结束代码块
    sink.feed(Message::Binary(Bytes::from(sealed))).await?; // 错误向上传播
    Ok(()) // 返回成功结果
} // 结束代码块

fn cursor_meta_changed(prev: Option<(u32, bool, u64)>, next: CursorState) -> bool { // 定义函数 cursor_meta_changed
    prev != Some((next.monitor_id, next.visible, next.hash)) // 执行语句
} // 结束代码块

async fn connected_loop( // 定义异步函数 connected_loop
    config: &ControllerConfig, // 字段/参数 config
    mut link: ControllerLink, // 执行语句
    commands: &mut mpsc::Receiver<ControllerCommand>, // 字段/参数 commands
    events: &mpsc::Sender<ControllerEvent>, // 字段/参数 events
    cursor_tx: &aurora_p2p::network::latest::Sender<CursorState>, // 字段/参数 cursor_tx
    frames: &FrameOutput, // 字段/参数 frames
    native_cursor_active: &Arc<AtomicBool>, // 字段/参数 native_cursor_active
    p2p_server: Option<SocketAddr>, // 字段/参数 p2p_server
    code: &str, // 字段/参数 code
    mut route: RelayChoice, // 执行语句
    endpoint: RelayEndpoint, // 字段/参数 endpoint
    session_id: u64, // 字段/参数 session_id
    ffmpeg: Option<std::path::PathBuf>, // 字段/参数 ffmpeg
) -> Result<(), Failure> { // 执行语句
    emit_route(events, &route); // 调用 emit_route
    let can_switch_family = !endpoint.is_ip_literal(); // 绑定变量 can_switch_family
    let alt_family = route.family.other(); // 绑定变量 alt_family
    let mut switch_votes = 0_u32; // 声明可变变量 switch_votes
    let relay_key = endpoint.key(); // 绑定变量 relay_key

    // 两个探测任务均测量客户端到中继的 RTT。该任务归会话所有，
    // 因此会话在探测或等待定时器期间被丢弃时也会随之停止。
    let (probe_tx, mut probe_rx) = mpsc::channel(1); // 解构绑定变量
    let mut route_monitor = tokio::task::JoinSet::new(); // 声明可变变量 route_monitor
    if can_switch_family { // 条件判断
        let active_addr = route.remote; // 绑定变量 active_addr
        route_monitor.spawn(async move { // 执行语句
            let mut ticker = tokio::time::interval(ROUTE_PROBE_INTERVAL); // 声明可变变量 ticker
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
            loop { // 持续循环
                ticker.tick().await; // 执行语句
                let measurements = tokio::join!( // 绑定变量 measurements
                    endpoint.probe_address(active_addr, ROUTE_PROBE_TIMEOUT), // 执行语句
                    endpoint.probe(alt_family, None, ROUTE_PROBE_TIMEOUT), // 执行语句
                ); // 执行语句
                if probe_tx.send(measurements).await.is_err() { // 条件判断
                    return; // 返回结果
                } // 结束代码块
            } // 结束代码块
        }); // 结束代码块
    } // 结束代码块

    let initial = QualityUpdate { // 绑定变量 initial
        quality: config.quality, // 字段/参数 quality
        max_width: config.max_width, // 字段/参数 max_width
        target_fps: config.target_fps, // 字段/参数 target_fps
        monitor_id: None, // 字段/参数 monitor_id
    }; // 结束代码块
    link.send_control(ControlMessage::SetQuality(initial)) // 执行语句
        .await // 等待异步操作完成
        .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
    link.send_control(ControlMessage::RequestKeyframe) // 执行语句
        .await // 等待异步操作完成
        .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
    // 解码器可用时主动请求 H.264：即使握手回落到 JPEG，也能在会话内
    // 恢复硬件编码，避免 4K 原画长期走 JPEG 拥塞链路。
    if ffmpeg.is_some() { // 条件判断
        link.send_control(ControlMessage::SetVideoCodec(Codec::H264)) // 执行语句
            .await // 等待异步操作完成
            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
    } // 结束代码块

    let (decode_tx, decode_rx) = mpsc::channel(FRAME_DECODE_QUEUE); // 解构绑定变量
    let (fallback_tx, mut fallback_rx) = tokio::sync::oneshot::channel(); // 解构绑定变量
    let frame_output_lagged = Arc::new(AtomicBool::new(false)); // 绑定变量 frame_output_lagged
    let mut decoder = tokio::task::JoinSet::new(); // 声明可变变量 decoder
    decoder.spawn(run_frame_decoder( // 执行语句
        decode_rx, // 传入或列举 decode_rx
        events.clone(), // 执行语句
        frames.clone(), // 执行语句
        frame_output_lagged.clone(), // 执行语句
        session_id, // 传入或列举 session_id
        NativeDecoder { // 构造或分支 NativeDecoder
            ffmpeg, // 传入或列举 ffmpeg
            h264: None, // 字段/参数 h264
            last_h264_seq: None, // 字段/参数 last_h264_seq
            fallback: Some(fallback_tx), // 字段/参数 fallback
            h264_retry_at: None, // 字段/参数 h264_retry_at
            prefer_nv12: config.prefer_nv12, // 字段/参数 prefer_nv12
        }, // 结束代码块
    )); // 执行语句
    let mut fallback_pending = true; // 声明可变变量 fallback_pending
    let mut assembler = FrameAssembler::new(); // 声明可变变量 assembler
    let mut gate = FrameGate::new(); // 声明可变变量 gate
    let mut p2p = ClientP2p::default(); // 声明可变变量 p2p
    if p2p_server.is_some() { // 条件判断
        let mut client_token = [0_u8; 32]; // 声明可变变量 client_token
        rand::thread_rng().fill(&mut client_token); // 字段/参数 rand
        p2p.attempted = true; // 赋值 p2p.attempted
        p2p.requested_at = Some(Instant::now()); // 赋值 p2p.requested_at
        p2p.client_token = Some(client_token); // 赋值 p2p.client_token
        link.send_control(ControlMessage::P2pRequest { client_token }) // 执行语句
            .await // 等待异步操作完成
            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
    } // 结束代码块
    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL); // 声明可变变量 heartbeat
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
    let mut sweep = tokio::time::interval(Duration::from_millis(100)); // 声明可变变量 sweep
    sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
    let mut p2p_watchdog = tokio::time::interval(Duration::from_secs(1)); // 声明可变变量 p2p_watchdog
    p2p_watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
    let mut transport_tick = tokio::time::interval(P2P_STATS_INTERVAL); // 声明可变变量 transport_tick
    transport_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
    let mut ping_seq = 0_u64; // 声明可变变量 ping_seq
    let mut last_ping: Option<(u64, Instant)> = None; // 声明可变变量 last_ping
    let mut last_p2p_ack: Option<Instant> = None; // 声明可变变量 last_p2p_ack
    let mut last_inbound = Instant::now(); // 声明可变变量 last_inbound
    let mut last_cursor_meta: Option<(u32, bool, u64)> = None; // 声明可变变量 last_cursor_meta
    let mut clipboard = // 声明可变变量 clipboard
        ClipboardBridge::start(config.allow_clipboard || config.allow_clipboard_image); // 执行语句
    let mut clipboard_images = ClipboardImageAssembler::new(); // 声明可变变量 clipboard_images
    let mut download_offers: HashMap<u32, FileOfferInfo> = HashMap::new(); // 声明可变变量 download_offers
    let mut incoming_download: Option<IncomingTransfer> = None; // 声明可变变量 incoming_download
    let mut pending_upload: Option<(OutgoingFile, Instant)> = None; // 声明可变变量 pending_upload
    let mut active_upload: Option<OutgoingFile> = None; // 声明可变变量 active_upload
    let mut upload_ack: Option<(FileOfferInfo, PathBuf)> = None; // 声明可变变量 upload_ack
    let mut next_upload_id = FILE_UPLOAD_ID_BASE; // 声明可变变量 next_upload_id
    let mut last_file_progress: Option<Instant> = None; // 声明可变变量 last_file_progress
    let mut file_tick = tokio::time::interval(TRANSFER_TICK_INTERVAL); // 声明可变变量 file_tick
    file_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
    // 明文视频标记用于切换被控端载荷的线路标签解析。
    let plain_video = Arc::new(AtomicBool::new(false)); // 绑定变量 plain_video
    // 一旦检测到补丁丢失便置位此标志；随后的扫描节拍会向被控端请求
    // 完整关键帧（限速），避免保留画布漂移出残影区域。
    let mut resync_due = false; // 声明可变变量 resync_due
    let mut last_resync_request: Option<Instant> = None; // 声明可变变量 last_resync_request

    loop { // 持续循环
        if link.connection_failed() { // 条件判断
            return Err(Failure::Network("中继连接已中断".into())); // 返回结果
        } // 结束代码块
        tokio::select! { // 字段/参数 tokio
            biased; // 执行语句
            fallback = &mut fallback_rx, if fallback_pending => { // 匹配分支处理
                fallback_pending = false; // 赋值 fallback_pending
                if fallback.is_ok() { // 条件判断
                    link.send_control(ControlMessage::SetVideoCodec(Codec::Jpeg)) // 执行语句
                        .await.map_err(|error| Failure::Network(error.to_string()))?; // 等待异步操作完成
                } // 结束代码块
            } // 结束代码块
            command = commands.recv() => { // 匹配分支处理
                let Some(command) = command else { // 绑定变量 Some
                    return Err(Failure::Stopped); // 返回结果
                }; // 结束代码块
                match command { // 模式匹配分支
                    ControllerCommand::Stop => { // 匹配分支处理
                        let _ = link.send_control(ControlMessage::Bye).await; // 绑定变量 _
                        let _ = aurora_proto::proto::RelayClientMessage::Leave; // 绑定变量 _
                        if let Some(task) = p2p.task.take() { // 模式匹配条件分支
                            task.abort(); // 执行语句
                        } // 结束代码块
                        return Err(Failure::Stopped); // 返回结果
                    } // 结束代码块
                    ControllerCommand::PointerMove { monitor_id, x, y } => { // 匹配分支处理
                        link.queue_pointer(monitor_id, x, y) // 执行语句
                            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                    } // 结束代码块
                    ControllerCommand::MouseButtonAt { monitor_id, x, y, button, action } => { // 匹配分支处理
                        link.send_mouse_button_at(monitor_id, x, y, button, action) // 执行语句
                            .await // 等待异步操作完成
                            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                    } // 结束代码块
                    ControllerCommand::MouseButton { button, action } => { // 匹配分支处理
                        link.send_control(ControlMessage::MouseButton { button, action }) // 执行语句
                            .await // 等待异步操作完成
                            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                    } // 结束代码块
                    ControllerCommand::Wheel { horizontal, vertical } => { // 匹配分支处理
                        link.send_flush_pointer_then(ControlMessage::Wheel { horizontal, vertical }) // 执行语句
                            .await // 等待异步操作完成
                            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                    } // 结束代码块
                    ControllerCommand::Key(key) => { // 匹配分支处理
                        link.send_flush_pointer_then(ControlMessage::Key(key)) // 执行语句
                            .await // 等待异步操作完成
                            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                    } // 结束代码块
                    ControllerCommand::SetQuality(update) => { // 匹配分支处理
                        link.send_control(ControlMessage::SetQuality(update)) // 执行语句
                            .await // 等待异步操作完成
                            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                    } // 结束代码块
                    ControllerCommand::RequestKeyframe => { // 匹配分支处理
                        link.send_control(ControlMessage::RequestKeyframe) // 执行语句
                            .await // 等待异步操作完成
                            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                    } // 结束代码块
                    ControllerCommand::RequestCursorShape { hash } => { // 匹配分支处理
                        link.send_control(ControlMessage::RequestCursorShape { hash }) // 执行语句
                            .await // 等待异步操作完成
                            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                    } // 结束代码块
                    ControllerCommand::ClipboardText(text) => { // 匹配分支处理
                        if text.len() <= aurora_proto::proto::MAX_TEXT_CLIPBOARD { // 条件判断
                            link.send_control(ControlMessage::ClipboardText { text }) // 执行语句
                                .await // 等待异步操作完成
                                .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                        } // 结束代码块
                    } // 结束代码块
                    ControllerCommand::FileUpload(path) => { // 匹配分支处理
                        if pending_upload.is_some() // 条件判断
                            || active_upload.is_some() // 执行语句
                            || upload_ack.is_some() // 执行语句
                        { // 开始代码块
                            let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                transfer_id: next_upload_id, // 字段/参数 transfer_id
                                direction: FileDirection::Upload, // 字段/参数 direction
                                name: path // 字段/参数 name
                                    .file_name() // 调用方法 file_name
                                    .map(|value| value.to_string_lossy().to_string()) // 映射转换值
                                    .unwrap_or_default(), // 调用方法 unwrap_or_default
                                error: "已有文件上传任务".into(), // 字段/参数 error
                            }); // 结束代码块
                        } else { // 否则分支
                            match OutgoingFile::open(next_upload_id, &path) { // 模式匹配分支
                                Ok(file) => { // 返回成功结果
                                    let offer = file.offer().clone(); // 绑定变量 offer
                                    let message = ControlMessage::FileOffer { // 绑定变量 message
                                        transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                                        name: offer.name.clone(), // 字段/参数 name
                                        size: offer.size, // 字段/参数 size
                                        sha256: offer.sha256.unwrap_or(FILE_DIGEST_PENDING), // 字段/参数 sha256
                                    }; // 结束代码块
                                    link.send_control(message) // 执行语句
                                        .await // 等待异步操作完成
                                        .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                                    let _ = events.try_send(ControllerEvent::FileProgress { // 绑定变量 _
                                        transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                                        direction: FileDirection::Upload, // 字段/参数 direction
                                        name: offer.name.clone(), // 字段/参数 name
                                        transferred: 0, // 字段/参数 transferred
                                        total: offer.size, // 字段/参数 total
                                    }); // 结束代码块
                                    pending_upload = Some((file, Instant::now())); // 赋值 pending_upload
                                    next_upload_id = next_upload_id.wrapping_add(1).max(1); // 赋值 next_upload_id
                                } // 结束代码块
                                Err(err) => { // 返回错误结果
                                    let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                        transfer_id: next_upload_id, // 字段/参数 transfer_id
                                        direction: FileDirection::Upload, // 字段/参数 direction
                                        name: path // 字段/参数 name
                                            .file_name() // 调用方法 file_name
                                            .map(|value| value.to_string_lossy().to_string()) // 映射转换值
                                            .unwrap_or_default(), // 调用方法 unwrap_or_default
                                        error: err.to_string(), // 字段/参数 error
                                    }); // 结束代码块
                                } // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    ControllerCommand::FileAccept { transfer_id } => { // 匹配分支处理
                        if incoming_download.is_some() { // 条件判断
                            let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                                NoticeLevel::Warning, // 执行语句
                                "已有文件下载任务".into(), // 执行语句
                            )); // 执行语句
                        } else if let Some(offer) = download_offers.remove(&transfer_id) { // 否则若满足条件
                            if config.download_dir.is_none() { // 条件判断
                                let _ = link // 绑定变量 _
                                    .send_control(ControlMessage::FileCancel { transfer_id }) // 调用方法 send_control
                                    .await; // 等待异步操作完成
                                let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                                    NoticeLevel::Warning, // 执行语句
                                    "未配置下载目录，已拒绝文件".into(), // 执行语句
                                )); // 执行语句
                            } else { // 否则分支
                                let dir = config.download_dir.as_deref().expect("checked above"); // 绑定变量 dir
                                match IncomingTransfer::begin( // 模式匹配分支
                                transfer_id, // 传入或列举 transfer_id
                                &offer.name, // 执行语句
                                offer.size, // 执行语句
                                offer.sha256.unwrap_or(FILE_DIGEST_PENDING), // 执行语句
                                dir, // 传入或列举 dir
                            ) { // 执行语句
                                Ok(transfer) => { // 返回成功结果
                                    link.send_control(ControlMessage::FileAccept { transfer_id }) // 执行语句
                                        .await // 等待异步操作完成
                                        .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                                    incoming_download = Some(transfer); // 赋值 incoming_download
                                    let _ = events.try_send(ControllerEvent::FileProgress { // 绑定变量 _
                                        transfer_id, // 传入或列举 transfer_id
                                        direction: FileDirection::Download, // 字段/参数 direction
                                        name: offer.name.clone(), // 字段/参数 name
                                        transferred: 0, // 字段/参数 transferred
                                        total: offer.size, // 字段/参数 total
                                    }); // 结束代码块
                                } // 结束代码块
                                Err(err) => { // 返回错误结果
                                    let _ = link // 绑定变量 _
                                        .send_control(ControlMessage::FileCancel { transfer_id }) // 调用方法 send_control
                                        .await; // 等待异步操作完成
                                    let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                        transfer_id, // 传入或列举 transfer_id
                                        direction: FileDirection::Download, // 字段/参数 direction
                                        name: offer.name.clone(), // 字段/参数 name
                                        error: err.to_string(), // 字段/参数 error
                                    }); // 结束代码块
                                } // 结束代码块
                            } // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    ControllerCommand::FileCancel { transfer_id } => { // 匹配分支处理
                        let mut handled = false; // 声明可变变量 handled
                        if incoming_download // 条件判断
                            .as_ref() // 调用方法 as_ref
                            .map(|transfer| transfer.transfer_id() == transfer_id) // 映射转换值
                            .unwrap_or(false) // 调用方法 unwrap_or
                        { // 开始代码块
                            let transfer = incoming_download.take().expect("checked above"); // 绑定变量 transfer
                            let name = transfer.name().to_string(); // 绑定变量 name
                            transfer.cancel(); // 执行语句
                            let _ = link // 绑定变量 _
                                .send_control(ControlMessage::FileCancel { transfer_id }) // 调用方法 send_control
                                .await; // 等待异步操作完成
                            let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                transfer_id, // 传入或列举 transfer_id
                                direction: FileDirection::Download, // 字段/参数 direction
                                name, // 传入或列举 name
                                error: "已取消".into(), // 字段/参数 error
                            }); // 结束代码块
                            handled = true; // 赋值 handled
                        } // 结束代码块
                        if let Some((file, _)) = pending_upload.as_ref() { // 模式匹配条件分支
                            if file.offer().transfer_id == transfer_id { // 条件判断
                                let name = file.offer().name.clone(); // 绑定变量 name
                                pending_upload = None; // 赋值 pending_upload
                                let _ = link // 绑定变量 _
                                    .send_control(ControlMessage::FileCancel { transfer_id }) // 调用方法 send_control
                                    .await; // 等待异步操作完成
                                let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                    transfer_id, // 传入或列举 transfer_id
                                    direction: FileDirection::Upload, // 字段/参数 direction
                                    name, // 传入或列举 name
                                    error: "已取消".into(), // 字段/参数 error
                                }); // 结束代码块
                                handled = true; // 赋值 handled
                            } // 结束代码块
                        } // 结束代码块
                        if active_upload // 条件判断
                            .as_ref() // 调用方法 as_ref
                            .map(|file| file.offer().transfer_id == transfer_id) // 映射转换值
                            .unwrap_or(false) // 调用方法 unwrap_or
                        { // 开始代码块
                            let file = active_upload.take().expect("checked above"); // 绑定变量 file
                            let name = file.offer().name.clone(); // 绑定变量 name
                            let _ = link // 绑定变量 _
                                .send_control(ControlMessage::FileCancel { transfer_id }) // 调用方法 send_control
                                .await; // 等待异步操作完成
                            let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                transfer_id, // 传入或列举 transfer_id
                                direction: FileDirection::Upload, // 字段/参数 direction
                                name, // 传入或列举 name
                                error: "已取消".into(), // 字段/参数 error
                            }); // 结束代码块
                            handled = true; // 赋值 handled
                        } // 结束代码块
                        if let Some((info, _)) = upload_ack.as_ref() { // 模式匹配条件分支
                            if info.transfer_id == transfer_id { // 条件判断
                                let info = info.clone(); // 绑定变量 info
                                upload_ack = None; // 赋值 upload_ack
                                let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                    transfer_id, // 传入或列举 transfer_id
                                    direction: FileDirection::Upload, // 字段/参数 direction
                                    name: info.name, // 字段/参数 name
                                    error: "被控端已取消".into(), // 字段/参数 error
                                }); // 结束代码块
                                handled = true; // 赋值 handled
                            } // 结束代码块
                        } // 结束代码块
                        if !handled { // 条件判断
                            let _ = link // 绑定变量 _
                                .send_control(ControlMessage::FileCancel { transfer_id }) // 调用方法 send_control
                                .await; // 等待异步操作完成
                        } // 结束代码块
                    } // 结束代码块
                    ControllerCommand::Ping => { // 匹配分支处理
                        ping_seq += 1; // 执行语句
                        last_ping = Some((ping_seq, Instant::now())); // 赋值 last_ping
                        link.send_control(ControlMessage::Ping { sequence: ping_seq }) // 执行语句
                            .await // 等待异步操作完成
                            .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            payload = link.recv_payload() => { // 匹配分支处理
                let payload = payload.map_err(|err| Failure::Network(err.to_string()))?; // 绑定变量 payload
                last_inbound = Instant::now(); // 赋值 last_inbound
                let message = link // 绑定变量 message
                    .open_host(&payload, plain_video.load(Ordering::Relaxed)) // 调用方法 open_host
                    .map_err(|err| Failure::Network(format!("被控端消息无效: {err}")))?; // 错误处理与转换
                match message { // 模式匹配分支
                    HostMessage::PlainVideoEnabled => { // 匹配分支处理
                        plain_video.store(true, Ordering::Relaxed); // 执行语句
                        let _ = events.try_send(ControllerEvent::PlainVideoEnabled); // 绑定变量 _
                    } // 结束代码块
                    message @ (HostMessage::FrameChunk { .. } | HostMessage::FrameRect { .. }) => { // 匹配分支处理
                        if let Some(frame) = accept_frame(&mut gate, &mut assembler, message)? { // 模式匹配条件分支
                            p2p.relay_frames = p2p.relay_frames.saturating_add(1); // 赋值 p2p.relay_frames
                            match decode_tx.try_send(FrameDecodeJob { // 模式匹配分支
                                    frame, // 传入或列举 frame
                                    via_p2p: false, // 字段/参数 via_p2p
                                    received_at: Instant::now(), // 字段/参数 received_at
                                }) { // 执行语句
                                Ok(()) => {} // 返回成功结果
                                Err(mpsc::error::TrySendError::Full(_)) => resync_due = true, // 返回错误结果
                                Err(mpsc::error::TrySendError::Closed(_)) => { // 返回错误结果
                                    return Err(Failure::Network("画面解码任务已结束".into())); // 返回结果
                                } // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                        if gate.take_missed() { // 条件判断
                            resync_due = true; // 赋值 resync_due
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::CursorPos { // 执行语句
                        monitor_id, // 传入或列举 monitor_id
                        x, // 传入或列举 x
                        y, // 传入或列举 y
                        visible, // 传入或列举 visible
                        hash, // 传入或列举 hash
                    } => { // 匹配分支处理
                        let cursor = CursorState { // 绑定变量 cursor
                            monitor_id, // 传入或列举 monitor_id
                            x, // 传入或列举 x
                            y, // 传入或列举 y
                            visible, // 传入或列举 visible
                            hash, // 传入或列举 hash
                        }; // 结束代码块
                        let meta_changed = cursor_meta_changed(last_cursor_meta, cursor); // 绑定变量 meta_changed
                        last_cursor_meta = Some((monitor_id, visible, hash)); // 赋值 last_cursor_meta
                        if cursor_tx.replace(cursor).is_ok() // 条件判断
                            && (meta_changed || !native_cursor_active.load(Ordering::Relaxed)) // 执行语句
                        { // 开始代码块
                            (frames.repaint)(); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::CursorShape { // 执行语句
                        hash, // 传入或列举 hash
                        width, // 传入或列举 width
                        height, // 传入或列举 height
                        hotspot_x, // 传入或列举 hotspot_x
                        hotspot_y, // 传入或列举 hotspot_y
                        png, // 传入或列举 png
                    } => { // 匹配分支处理
                        if events // 条件判断
                            .try_send(ControllerEvent::CursorShape(CursorShapeInfo { // 调用方法 try_send
                                hash, // 传入或列举 hash
                                width, // 传入或列举 width
                                height, // 传入或列举 height
                                hotspot_x, // 传入或列举 hotspot_x
                                hotspot_y, // 传入或列举 hotspot_y
                                png, // 传入或列举 png
                            })) // 执行语句
                            .is_ok() // 调用方法 is_ok
                        { // 开始代码块
                            (frames.repaint)(); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::P2pAccept { // 执行语句
                        generation, // 传入或列举 generation
                        host_token, // 传入或列举 host_token
                    } => { // 匹配分支处理
                        if let (Some(server), Some(client_token)) = // 模式匹配条件分支
                            (p2p_server, p2p.client_token) // 执行语句
                        { // 开始代码块
                            if p2p.task.is_none() { // 条件判断
                                match derive_p2p_session_id(code, &client_token, &host_token) { // 模式匹配分支
                                    Ok(session_id) => { // 返回成功结果
                                        let (event_tx, event_rx) = mpsc::channel(P2P_EVENT_QUEUE); // 解构绑定变量
                                        let task = spawn_p2p_client( // 绑定变量 task
                                            server, // 传入或列举 server
                                            code.to_string(), // 执行语句
                                            config.password.clone(), // 执行语句
                                            session_id, // 传入或列举 session_id
                                            generation, // 传入或列举 generation
                                            plain_video.clone(), // 执行语句
                                            event_tx, // 传入或列举 event_tx
                                        ); // 执行语句
                                        p2p.events = Some(event_rx); // 赋值 p2p.events
                                        p2p.task = Some(task); // 赋值 p2p.task
                                        p2p.requested_at = None; // 赋值 p2p.requested_at
                                        log::info!("P2P client setup started generation={generation}"); // 字段/参数 log
                                    } // 结束代码块
                                    Err(error) => { // 返回错误结果
                                        p2p.deactivate(&format!("P2P 会话绑定失败: {error}")); // 执行语句
                                        let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                                            NoticeLevel::Warning, // 执行语句
                                            "P2P 会话绑定失败，继续使用中继".into(), // 执行语句
                                        )); // 执行语句
                                    } // 结束代码块
                                } // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::P2pReject { reason } => { // 匹配分支处理
                        p2p.requested_at = None; // 赋值 p2p.requested_at
                        p2p.fallback_reason = Some(reason.clone()); // 赋值 p2p.fallback_reason
                        let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                            NoticeLevel::Info, // 执行语句
                            format!("P2P 不可用，继续使用中继: {reason}"), // 格式化字符串
                        )); // 执行语句
                        let _ = // 绑定变量 _
                            events.try_send(ControllerEvent::Transport(p2p.transport_stats())); // 执行语句
                    } // 结束代码块
                    HostMessage::P2pStatus { // 执行语句
                        generation, // 传入或列举 generation
                        active, // 传入或列举 active
                        reason, // 传入或列举 reason
                    } => { // 匹配分支处理
                        if active { // 条件判断
                            p2p.active = true; // 赋值 p2p.active
                            p2p.generation = generation; // 赋值 p2p.generation
                            p2p.last_activity = Instant::now(); // 赋值 p2p.last_activity
                            p2p.fallback_reason = None; // 赋值 p2p.fallback_reason
                        } else { // 否则分支
                            let was_active = p2p.active; // 绑定变量 was_active
                            p2p.deactivate(&reason); // 执行语句
                            p2p.generation = generation; // 赋值 p2p.generation
                            if was_active { // 条件判断
                                let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                                    NoticeLevel::Warning, // 执行语句
                                    format!("P2P 已回退中继: {reason}"), // 格式化字符串
                                )); // 执行语句
                            } // 结束代码块
                        } // 结束代码块
                        let _ = // 绑定变量 _
                            events.try_send(ControllerEvent::Transport(p2p.transport_stats())); // 执行语句
                    } // 结束代码块
                    HostMessage::Pong { sequence } => { // 匹配分支处理
                        if let Some((seq, started)) = last_ping { // 模式匹配条件分支
                            if seq == sequence { // 条件判断
                                let rtt_ms = started.elapsed().as_millis().min(u32::MAX as u128) as u32; // 绑定变量 rtt_ms
                                let _ = // 绑定变量 _
                                    events.try_send(ControllerEvent::Latency(rtt_ms)); // 执行语句
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::Notice { level, text } => { // 匹配分支处理
                        let _ = events.try_send(ControllerEvent::Notice(level, text)); // 绑定变量 _
                    } // 结束代码块
                    HostMessage::SecureDesktop { // 执行语句
                        active, // 传入或列举 active
                        interactive, // 传入或列举 interactive
                        reason, // 传入或列举 reason
                    } => { // 匹配分支处理
                        if events // 条件判断
                            .try_send(ControllerEvent::SecureDesktop { // 调用方法 try_send
                                active, // 传入或列举 active
                                interactive, // 传入或列举 interactive
                                reason, // 传入或列举 reason
                            }) // 结束代码块
                            .is_ok() // 调用方法 is_ok
                        { // 开始代码块
                            (frames.repaint)(); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::ClipboardText { text } => { // 匹配分支处理
                        if config.allow_clipboard && crate::clipboard_service::is_syncable(&text) { // 条件判断
                            clipboard.set_text(text.clone()); // 执行语句
                        } // 结束代码块
                        let _ = events.try_send(ControllerEvent::ClipboardText(text)); // 绑定变量 _
                    } // 结束代码块
                    HostMessage::ClipboardImage { // 执行语句
                        width, // 传入或列举 width
                        height, // 传入或列举 height
                        total_len, // 传入或列举 total_len
                        offset, // 传入或列举 offset
                        data, // 传入或列举 data
                    } => { // 匹配分支处理
                        if config.allow_clipboard_image { // 条件判断
                            match clipboard_images.push( // 模式匹配分支
                                width, // 传入或列举 width
                                height, // 传入或列举 height
                                total_len, // 传入或列举 total_len
                                offset, // 传入或列举 offset
                                data, // 传入或列举 data
                                now_ms(), // 调用 now_ms
                            ) { // 执行语句
                                Ok(Some(image)) => { // 返回成功结果
                                    clipboard.set_image(ClipboardImage { // 执行语句
                                        width: image.width, // 字段/参数 width
                                        height: image.height, // 字段/参数 height
                                        png: image.png.clone(), // 字段/参数 png
                                    }); // 结束代码块
                                    let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                                        NoticeLevel::Info, // 执行语句
                                        format!( // 格式化字符串
                                            "已读取远端剪贴板图片（{}×{}）", // 执行语句
                                            image.width, image.height // 执行语句
                                        ), // 结束代码块
                                    )); // 执行语句
                                } // 结束代码块
                                Ok(None) => {} // 返回成功结果
                                Err(error) => { // 返回错误结果
                                    log::warn!("clipboard image chunk rejected: {error}"); // 字段/参数 log
                                    clipboard_images.clear(); // 执行语句
                                } // 结束代码块
                            } // 结束代码块
                        } else { // 否则分支
                            clipboard_images.clear(); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::FileOffer { // 执行语句
                        transfer_id, // 传入或列举 transfer_id
                        name, // 传入或列举 name
                        size, // 传入或列举 size
                        sha256, // 传入或列举 sha256
                    } => { // 匹配分支处理
                        if download_offers.contains_key(&transfer_id) { // 条件判断
                            continue; // 跳过本轮继续循环
                        } // 结束代码块
                        download_offers.insert( // 执行语句
                            transfer_id, // 传入或列举 transfer_id
                            FileOfferInfo { // 构造或分支 FileOfferInfo
                                transfer_id, // 传入或列举 transfer_id
                                name: name.clone(), // 字段/参数 name
                                size, // 传入或列举 size
                                sha256: (sha256 != FILE_DIGEST_PENDING).then_some(sha256), // 字段/参数 sha256
                            }, // 结束代码块
                        ); // 执行语句
                        let _ = events.try_send(ControllerEvent::FileOffer { // 绑定变量 _
                            transfer_id, // 传入或列举 transfer_id
                            name: name.clone(), // 字段/参数 name
                            size, // 传入或列举 size
                            sha256: (sha256 != FILE_DIGEST_PENDING).then_some(sha256), // 字段/参数 sha256
                        }); // 结束代码块
                        if config.download_dir.is_none() { // 条件判断
                            let _ = link // 绑定变量 _
                                .send_control(ControlMessage::FileCancel { transfer_id }) // 调用方法 send_control
                                .await; // 等待异步操作完成
                            let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                                NoticeLevel::Info, // 执行语句
                                format!("收到文件提议 {name}，但未配置下载目录"), // 格式化字符串
                            )); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::FileAccept { transfer_id } => { // 匹配分支处理
                        if let Some((file, requested_at)) = pending_upload.take() { // 模式匹配条件分支
                            if file.offer().transfer_id == transfer_id { // 条件判断
                                log::info!( // 字段/参数 log
                                    "file upload accepted by host: transfer_id={} name={}", // 执行语句
                                    transfer_id, // 传入或列举 transfer_id
                                    file.offer().name // 执行语句
                                ); // 执行语句
                                active_upload = Some(file); // 赋值 active_upload
                            } else { // 否则分支
                                pending_upload = Some((file, requested_at)); // 赋值 pending_upload
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::FileChunk { // 执行语句
                        transfer_id, // 传入或列举 transfer_id
                        offset, // 传入或列举 offset
                        data, // 传入或列举 data
                    } => { // 匹配分支处理
                        let matches = incoming_download // 绑定变量 matches
                            .as_ref() // 调用方法 as_ref
                            .map(|transfer| transfer.transfer_id() == transfer_id) // 映射转换值
                            .unwrap_or(false); // 调用方法 unwrap_or
                        if matches { // 条件判断
                            let result = incoming_download // 绑定变量 result
                                .as_mut() // 调用方法 as_mut
                                .expect("checked above") // 提取结果值
                                .write_chunk(offset, &data); // 调用方法 write_chunk
                            match result { // 模式匹配分支
                                Ok(_) => { // 返回成功结果
                                    let transfer = // 绑定变量 transfer
                                        incoming_download.as_ref().expect("checked above"); // 执行语句
                                    let should_emit = last_file_progress // 绑定变量 should_emit
                                        .map(|at| at.elapsed() >= FILE_PROGRESS_INTERVAL) // 映射转换值
                                        .unwrap_or(true); // 调用方法 unwrap_or
                                    if should_emit { // 条件判断
                                        last_file_progress = Some(Instant::now()); // 赋值 last_file_progress
                                        let _ = events.try_send(ControllerEvent::FileProgress { // 绑定变量 _
                                            transfer_id, // 传入或列举 transfer_id
                                            direction: FileDirection::Download, // 字段/参数 direction
                                            name: transfer.name().to_string(), // 字段/参数 name
                                            transferred: transfer.received(), // 字段/参数 transferred
                                            total: transfer.size(), // 字段/参数 total
                                        }); // 结束代码块
                                    } // 结束代码块
                                } // 结束代码块
                                Err(err) => { // 返回错误结果
                                    let name = incoming_download // 绑定变量 name
                                        .as_ref() // 调用方法 as_ref
                                        .map(|transfer| transfer.name().to_string()) // 映射转换值
                                        .unwrap_or_else(|| "文件".into()); // 调用方法 unwrap_or_else
                                    incoming_download = None; // 赋值 incoming_download
                                    let _ = link // 绑定变量 _
                                        .send_control(ControlMessage::FileCancel { transfer_id }) // 调用方法 send_control
                                        .await; // 等待异步操作完成
                                    let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                        transfer_id, // 传入或列举 transfer_id
                                        direction: FileDirection::Download, // 字段/参数 direction
                                        name, // 传入或列举 name
                                        error: err.to_string(), // 字段/参数 error
                                    }); // 结束代码块
                                } // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::FileComplete { transfer_id } => { // 匹配分支处理
                        let matches_download = incoming_download // 绑定变量 matches_download
                            .as_ref() // 调用方法 as_ref
                            .map(|transfer| transfer.transfer_id() == transfer_id) // 映射转换值
                            .unwrap_or(false); // 调用方法 unwrap_or
                        if matches_download { // 条件判断
                            let transfer = incoming_download.take().expect("checked above"); // 绑定变量 transfer
                            let name = transfer.name().to_string(); // 绑定变量 name
                            let sha256 = transfer.sha256().unwrap_or(FILE_DIGEST_PENDING); // 绑定变量 sha256
                            match transfer.finish() { // 模式匹配分支
                                Ok(path) => { // 返回成功结果
                                    log::info!( // 字段/参数 log
                                        "file download saved: transfer_id={} path={}", // 执行语句
                                        transfer_id, // 传入或列举 transfer_id
                                        path.display() // 执行语句
                                    ); // 执行语句
                                    let _ = events.try_send(ControllerEvent::FileCompleted { // 绑定变量 _
                                        transfer_id, // 传入或列举 transfer_id
                                        direction: FileDirection::Download, // 字段/参数 direction
                                        name, // 传入或列举 name
                                        path, // 传入或列举 path
                                        sha256, // 传入或列举 sha256
                                    }); // 结束代码块
                                } // 结束代码块
                                Err(err) => { // 返回错误结果
                                    let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                        transfer_id, // 传入或列举 transfer_id
                                        direction: FileDirection::Download, // 字段/参数 direction
                                        name, // 传入或列举 name
                                        error: err.to_string(), // 字段/参数 error
                                    }); // 结束代码块
                                } // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                        if let Some((info, path)) = upload_ack.as_ref() { // 模式匹配条件分支
                            if info.transfer_id == transfer_id { // 条件判断
                                let info = info.clone(); // 绑定变量 info
                                let path = path.clone(); // 绑定变量 path
                                upload_ack = None; // 赋值 upload_ack
                                let _ = events.try_send(ControllerEvent::FileCompleted { // 绑定变量 _
                                    transfer_id, // 传入或列举 transfer_id
                                    direction: FileDirection::Upload, // 字段/参数 direction
                                    name: info.name, // 字段/参数 name
                                    path, // 传入或列举 path
                                    sha256: info.sha256.unwrap_or(FILE_DIGEST_PENDING), // 字段/参数 sha256
                                }); // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::FileDigest { // 执行语句
                        transfer_id, // 传入或列举 transfer_id
                        sha256, // 传入或列举 sha256
                    } => { // 匹配分支处理
                        let matches = incoming_download // 绑定变量 matches
                            .as_ref() // 调用方法 as_ref
                            .map(|transfer| transfer.transfer_id() == transfer_id) // 映射转换值
                            .unwrap_or(false); // 调用方法 unwrap_or
                        if matches { // 条件判断
                            let result = incoming_download // 绑定变量 result
                                .as_mut() // 调用方法 as_mut
                                .expect("checked above") // 提取结果值
                                .set_sha256(sha256); // 调用方法 set_sha256
                            if let Err(err) = result { // 模式匹配条件分支
                                let name = incoming_download // 绑定变量 name
                                    .as_ref() // 调用方法 as_ref
                                    .map(|transfer| transfer.name().to_string()) // 映射转换值
                                    .unwrap_or_else(|| "文件".into()); // 调用方法 unwrap_or_else
                                incoming_download = None; // 赋值 incoming_download
                                let _ = link // 绑定变量 _
                                    .send_control(ControlMessage::FileCancel { transfer_id }) // 调用方法 send_control
                                    .await; // 等待异步操作完成
                                let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                    transfer_id, // 传入或列举 transfer_id
                                    direction: FileDirection::Download, // 字段/参数 direction
                                    name, // 传入或列举 name
                                    error: format!("文件摘要无效: {err}"), // 字段/参数 error
                                }); // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::FileCancel { transfer_id } => { // 匹配分支处理
                        let matches = incoming_download // 绑定变量 matches
                            .as_ref() // 调用方法 as_ref
                            .map(|transfer| transfer.transfer_id() == transfer_id) // 映射转换值
                            .unwrap_or(false); // 调用方法 unwrap_or
                        if matches { // 条件判断
                            let transfer = incoming_download.take().expect("checked above"); // 绑定变量 transfer
                            let name = transfer.name().to_string(); // 绑定变量 name
                            transfer.cancel(); // 执行语句
                            let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                transfer_id, // 传入或列举 transfer_id
                                direction: FileDirection::Download, // 字段/参数 direction
                                name, // 传入或列举 name
                                error: "被控端已取消".into(), // 字段/参数 error
                            }); // 结束代码块
                        } // 结束代码块
                        if let Some((file, _)) = pending_upload.as_ref() { // 模式匹配条件分支
                            if file.offer().transfer_id == transfer_id { // 条件判断
                                let name = file.offer().name.clone(); // 绑定变量 name
                                pending_upload = None; // 赋值 pending_upload
                                let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                    transfer_id, // 传入或列举 transfer_id
                                    direction: FileDirection::Upload, // 字段/参数 direction
                                    name, // 传入或列举 name
                                    error: "被控端拒绝或取消".into(), // 字段/参数 error
                                }); // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                        if active_upload // 条件判断
                            .as_ref() // 调用方法 as_ref
                            .map(|file| file.offer().transfer_id == transfer_id) // 映射转换值
                            .unwrap_or(false) // 调用方法 unwrap_or
                        { // 开始代码块
                            let name = active_upload // 绑定变量 name
                                .take() // 调用方法 take
                                .expect("checked above") // 提取结果值
                                .offer() // 调用方法 offer
                                .name // 调用方法 name
                                .clone(); // 克隆数据
                            let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                transfer_id, // 传入或列举 transfer_id
                                direction: FileDirection::Upload, // 字段/参数 direction
                                name, // 传入或列举 name
                                error: "被控端已取消".into(), // 字段/参数 error
                            }); // 结束代码块
                        } // 结束代码块
                        if let Some((info, _)) = upload_ack.as_ref() { // 模式匹配条件分支
                            if info.transfer_id == transfer_id { // 条件判断
                                let name = info.name.clone(); // 绑定变量 name
                                upload_ack = None; // 赋值 upload_ack
                                let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                                    transfer_id, // 传入或列举 transfer_id
                                    direction: FileDirection::Upload, // 字段/参数 direction
                                    name, // 传入或列举 name
                                    error: "被控端校验失败".into(), // 字段/参数 error
                                }); // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    HostMessage::Bye { reason } => { // 匹配分支处理
                        return Err(Failure::Network(format!("被控端结束会话: {reason}"))); // 返回结果
                    } // 结束代码块
                    _ => {} // 匹配分支处理
                } // 结束代码块
            } // 结束代码块
            event = recv_p2p_client_event(&mut p2p.events) => { // 匹配分支处理
                match event { // 模式匹配分支
                    Some(P2pClientEvent::Ready { // 构造有值选项
                        generation, // 传入或列举 generation
                        local, // 传入或列举 local
                        remote, // 传入或列举 remote
                    }) => { // 匹配分支处理
                        p2p.active = true; // 赋值 p2p.active
                        p2p.generation = generation; // 赋值 p2p.generation
                        p2p.last_activity = Instant::now(); // 赋值 p2p.last_activity
                        p2p.fallback_reason = None; // 赋值 p2p.fallback_reason
                        log::info!( // 字段/参数 log
                            "P2P data path active generation={generation} local={local} remote={remote}" // 执行语句
                        ); // 执行语句
                        let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                            NoticeLevel::Info, // 执行语句
                            "P2P 直连已建立，屏幕数据走 UDP".into(), // 执行语句
                        )); // 执行语句
                        let _ = // 绑定变量 _
                            events.try_send(ControllerEvent::Transport(p2p.transport_stats())); // 执行语句
                    } // 结束代码块
                    Some(P2pClientEvent::Frame { // 构造有值选项
                        generation, // 传入或列举 generation
                        message, // 传入或列举 message
                    }) => { // 匹配分支处理
                        if p2p.active && generation >= p2p.generation { // 条件判断
                            p2p.last_activity = Instant::now(); // 赋值 p2p.last_activity
                            if let Some(frame) = // 模式匹配条件分支
                                accept_frame(&mut gate, &mut assembler, message)? // 调用 accept_frame
                            { // 开始代码块
                                let seq = frame.seq; // 绑定变量 seq
                                p2p.p2p_frames = p2p.p2p_frames.saturating_add(1); // 赋值 p2p.p2p_frames
                                match decode_tx.try_send(FrameDecodeJob { // 模式匹配分支
                                        frame, // 传入或列举 frame
                                        via_p2p: true, // 字段/参数 via_p2p
                                        received_at: Instant::now(), // 字段/参数 received_at
                                    }) { // 执行语句
                                    Ok(()) => {} // 返回成功结果
                                    Err(mpsc::error::TrySendError::Full(_)) => resync_due = true, // 返回错误结果
                                    Err(mpsc::error::TrySendError::Closed(_)) => { // 返回错误结果
                                        return Err(Failure::Network("画面解码任务已结束".into())); // 返回结果
                                    } // 结束代码块
                                } // 结束代码块
                                // 将逐帧 P2P ACK 节流至最多每 250ms 一次，同时在首帧 P2P 到达时
                                // 立即发送；画面静止时由心跳维持被控端看门狗活性。
                                if last_p2p_ack // 条件判断
                                    .is_none_or(|at| at.elapsed() >= Duration::from_millis(250)) // 调用方法 is_none_or
                                { // 开始代码块
                                    last_p2p_ack = Some(Instant::now()); // 赋值 last_p2p_ack
                                    let _ = link // 绑定变量 _
                                        .send_control(ControlMessage::P2pAck { generation, seq }) // 调用方法 send_control
                                        .await; // 等待异步操作完成
                                } // 结束代码块
                            } // 结束代码块
                            if gate.take_missed() { // 条件判断
                                resync_due = true; // 赋值 resync_due
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    Some(P2pClientEvent::Cursor(cursor)) => { // 构造有值选项
                        let meta_changed = cursor_meta_changed(last_cursor_meta, cursor); // 绑定变量 meta_changed
                        last_cursor_meta = Some((cursor.monitor_id, cursor.visible, cursor.hash)); // 赋值 last_cursor_meta
                        if cursor_tx.replace(cursor).is_ok() // 条件判断
                            && (meta_changed || !native_cursor_active.load(Ordering::Relaxed)) // 执行语句
                        { // 开始代码块
                            (frames.repaint)(); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    Some(P2pClientEvent::CursorShape(shape)) => { // 构造有值选项
                        if events // 条件判断
                            .try_send(ControllerEvent::CursorShape(shape)) // 调用方法 try_send
                            .is_ok() // 调用方法 is_ok
                        { // 开始代码块
                            (frames.repaint)(); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    Some(P2pClientEvent::Heartbeat { generation, seq }) => { // 构造有值选项
                        if p2p.active && generation >= p2p.generation { // 条件判断
                            p2p.last_activity = Instant::now(); // 赋值 p2p.last_activity
                            let _ = link // 绑定变量 _
                                .send_control(ControlMessage::P2pAck { generation, seq }) // 调用方法 send_control
                                .await; // 等待异步操作完成
                        } // 结束代码块
                    } // 结束代码块
                    Some(P2pClientEvent::Stats(stats)) => { // 构造有值选项
                        p2p.stats = stats; // 赋值 p2p.stats
                        let _ = // 绑定变量 _
                            events.try_send(ControllerEvent::Transport(p2p.transport_stats())); // 执行语句
                    } // 结束代码块
                    Some(P2pClientEvent::Failed(reason)) => { // 构造有值选项
                        let was_active = p2p.active; // 绑定变量 was_active
                        p2p.deactivate(&reason); // 执行语句
                        if was_active { // 条件判断
                            let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                                NoticeLevel::Warning, // 执行语句
                                format!("P2P 数据通道失败，已回退中继: {reason}"), // 格式化字符串
                            )); // 执行语句
                        } // 结束代码块
                        let _ = // 绑定变量 _
                            events.try_send(ControllerEvent::Transport(p2p.transport_stats())); // 执行语句
                    } // 结束代码块
                    None => { // 匹配分支处理
                        p2p.events = None; // 赋值 p2p.events
                        if p2p.active { // 条件判断
                            p2p.deactivate("P2P 事件通道关闭"); // 执行语句
                            let _ = events.try_send(ControllerEvent::Transport( // 绑定变量 _
                                p2p.transport_stats(), // 执行语句
                            )); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            Some((active, alternative)) = probe_rx.recv() => { // 构造有值选项
                route.rtt_ms = active; // 赋值 route.rtt_ms
                route.alternative_rtt_ms = alternative; // 赋值 route.alternative_rtt_ms
                emit_route(events, &route); // 调用 emit_route
                let transfers_idle = pending_upload.is_none() // 绑定变量 transfers_idle
                    && active_upload.is_none() // 执行语句
                    && upload_ack.is_none() // 执行语句
                    && incoming_download.is_none(); // 执行语句
                let Some((active, alternative)) = route_improvement(active, alternative) // 绑定变量 Some
                    .filter(|_| !p2p.active && transfers_idle) // 按条件过滤
                else { // 否则分支
                    switch_votes = 0; // 赋值 switch_votes
                    continue; // 跳过本轮继续循环
                }; // 结束代码块
                switch_votes = switch_votes.saturating_add(1); // 赋值 switch_votes
                if switch_votes >= ROUTE_SWITCH_VOTES && config.auto_reconnect // 条件判断
                    && relay_preferences().switches_allowed(&relay_key) // 执行语句
                { // 开始代码块
                    let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                        NoticeLevel::Info, // 执行语句
                        format!( // 格式化字符串
                            "检测到 {} 线路更流畅（{}ms vs {}ms），正在切换", // 执行语句
                            alt_family.as_str(), // 执行语句
                            alternative, // 传入或列举 alternative
                            active, // 传入或列举 active
                        ), // 结束代码块
                    )); // 执行语句
                    return Err(Failure::RouteSwitch { // 返回结果
                        family: alt_family, // 字段/参数 family
                        reason: format!("切换至更流畅的 {} 线路", alt_family.as_str()), // 字段/参数 reason
                    }); // 结束代码块
                } // 结束代码块
            } // 结束代码块
            _ = heartbeat.tick() => { // 匹配分支处理
                if heartbeat_expired(last_inbound, Instant::now(), HEARTBEAT_TIMEOUT) { // 条件判断
                    return Err(Failure::on_relay_loss( // 返回结果
                        can_switch_family.then_some(alt_family), // 执行语句
                        "心跳超时：30 秒未收到被控端消息".into(), // 执行语句
                    )); // 执行语句
                } // 结束代码块
                ping_seq += 1; // 执行语句
                last_ping = Some((ping_seq, Instant::now())); // 赋值 last_ping
                link.send_control(ControlMessage::Ping { sequence: ping_seq }) // 执行语句
                    .await // 等待异步操作完成
                    .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
            } // 结束代码块
            _ = sweep.tick() => { // 匹配分支处理
                if frame_output_lagged.swap(false, Ordering::Relaxed) { // 条件判断
                    resync_due = true; // 赋值 resync_due
                } // 结束代码块
                let swept = assembler.sweep(now_ms(), FRAME_REASSEMBLY_TIMEOUT_MS); // 绑定变量 swept
                if swept > 0 { // 条件判断
                    // 不完整帧已超时；这些像素永远不会进入保留画布。
                    resync_due = true; // 赋值 resync_due
                } // 结束代码块
                if resync_due // 条件判断
                    && last_resync_request // 执行语句
                        .map(|at| at.elapsed() >= Duration::from_millis(500)) // 映射转换值
                        .unwrap_or(true) // 调用方法 unwrap_or
                { // 开始代码块
                    resync_due = false; // 赋值 resync_due
                    last_resync_request = Some(Instant::now()); // 赋值 last_resync_request
                    link.send_control(ControlMessage::RequestKeyframe) // 执行语句
                        .await // 等待异步操作完成
                        .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                } // 结束代码块
                if let Some((file, requested_at)) = pending_upload.as_ref() { // 模式匹配条件分支
                    if requested_at.elapsed() > FILE_UPLOAD_ACCEPT_TIMEOUT { // 条件判断
                        let transfer_id = file.offer().transfer_id; // 绑定变量 transfer_id
                        let name = file.offer().name.clone(); // 绑定变量 name
                        pending_upload = None; // 赋值 pending_upload
                        let _ = link // 绑定变量 _
                            .send_control(ControlMessage::FileCancel { transfer_id }) // 调用方法 send_control
                            .await; // 等待异步操作完成
                        let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                            transfer_id, // 传入或列举 transfer_id
                            direction: FileDirection::Upload, // 字段/参数 direction
                            name, // 传入或列举 name
                            error: "等待被控端接受文件超时".into(), // 字段/参数 error
                        }); // 结束代码块
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            _ = p2p_watchdog.tick() => { // 匹配分支处理
                if let Some(requested_at) = p2p.requested_at { // 模式匹配条件分支
                    if requested_at.elapsed() > Duration::from_secs(6) { // 条件判断
                        p2p.requested_at = None; // 赋值 p2p.requested_at
                        p2p.fallback_reason = Some("P2P 协商超时".into()); // 赋值 p2p.fallback_reason
                        let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                            NoticeLevel::Info, // 执行语句
                            "P2P 协商超时，继续使用中继".into(), // 执行语句
                        )); // 执行语句
                        let _ = events.try_send(ControllerEvent::Transport( // 绑定变量 _
                            p2p.transport_stats(), // 执行语句
                        )); // 执行语句
                    } // 结束代码块
                } // 结束代码块
                if p2p.active && p2p_data_expired(p2p.last_activity, Instant::now()) { // 条件判断
                    p2p.deactivate("P2P 数据通道 5 秒无数据"); // 执行语句
                    let _ = events.try_send(ControllerEvent::Notice( // 绑定变量 _
                        NoticeLevel::Warning, // 执行语句
                        "P2P 数据通道 5 秒无数据，已回退中继".into(), // 执行语句
                    )); // 执行语句
                    let _ = events.try_send(ControllerEvent::Transport( // 绑定变量 _
                        p2p.transport_stats(), // 执行语句
                    )); // 执行语句
                } // 结束代码块
            } // 结束代码块
            _ = transport_tick.tick() => { // 匹配分支处理
                let _ = events.try_send(ControllerEvent::Transport(p2p.transport_stats())); // 绑定变量 _
            } // 结束代码块
            _ = file_tick.tick(), if active_upload.is_some() && commands.is_empty() => { // 匹配分支处理
                let mut file = active_upload.take().expect("guard checked"); // 声明可变变量 file
                let offer = file.offer().clone(); // 绑定变量 offer
                let mut finished = false; // 声明可变变量 finished
                let mut failed: Option<String> = None; // 声明可变变量 failed
                for _ in 0..TRANSFER_CHUNKS_PER_TICK { // 遍历循环
                    match file.next_chunk() { // 模式匹配分支
                        Ok(Some((offset, data))) => { // 返回成功结果
                            let transferred = offset.saturating_add(data.len() as u64); // 绑定变量 transferred
                            if let Err(err) = link // 模式匹配条件分支
                                .send_control(ControlMessage::FileChunk { // 调用方法 send_control
                                    transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                                    offset, // 传入或列举 offset
                                    data, // 传入或列举 data
                                }) // 结束代码块
                                .await // 等待异步操作完成
                            { // 开始代码块
                                failed = Some(err.to_string()); // 赋值 failed
                                break; // 跳出循环
                            } // 结束代码块
                            let should_emit = last_file_progress // 绑定变量 should_emit
                                .map(|at| at.elapsed() >= FILE_PROGRESS_INTERVAL) // 映射转换值
                                .unwrap_or(true); // 调用方法 unwrap_or
                            if should_emit { // 条件判断
                                last_file_progress = Some(Instant::now()); // 赋值 last_file_progress
                                let _ = events.try_send(ControllerEvent::FileProgress { // 绑定变量 _
                                    transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                                    direction: FileDirection::Upload, // 字段/参数 direction
                                    name: offer.name.clone(), // 字段/参数 name
                                    transferred, // 传入或列举 transferred
                                    total: offer.size, // 字段/参数 total
                                }); // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                        Ok(None) => { // 返回成功结果
                            let Some(digest) = file.digest() else { // 绑定变量 Some
                                failed = Some("文件摘要未能生成".into()); // 赋值 failed
                                break; // 跳出循环
                            }; // 结束代码块
                            if let Err(err) = link // 模式匹配条件分支
                                .send_control(ControlMessage::FileDigest { // 调用方法 send_control
                                    transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                                    sha256: digest, // 字段/参数 sha256
                                }) // 结束代码块
                                .await // 等待异步操作完成
                            { // 开始代码块
                                failed = Some(err.to_string()); // 赋值 failed
                                break; // 跳出循环
                            } // 结束代码块
                            match link // 模式匹配分支
                                .send_control(ControlMessage::FileComplete { // 调用方法 send_control
                                    transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                                }) // 结束代码块
                                .await // 等待异步操作完成
                            { // 开始代码块
                                Ok(()) => { // 返回成功结果
                                    let mut completed_offer = offer.clone(); // 声明可变变量 completed_offer
                                    completed_offer.sha256 = Some(digest); // 赋值 completed_offer.sha256
                                    upload_ack = // 赋值 upload_ack
                                        Some((completed_offer, file.path().to_path_buf())); // 构造有值选项
                                    finished = true; // 赋值 finished
                                } // 结束代码块
                                Err(err) => failed = Some(err.to_string()), // 返回错误结果
                            } // 结束代码块
                            break; // 跳出循环
                        } // 结束代码块
                        Err(err) => { // 返回错误结果
                            failed = Some(err.to_string()); // 赋值 failed
                            break; // 跳出循环
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
                if let Some(error) = failed { // 模式匹配条件分支
                    let _ = link // 绑定变量 _
                        .send_control(ControlMessage::FileCancel { // 调用方法 send_control
                            transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                        }) // 结束代码块
                        .await; // 等待异步操作完成
                    let _ = events.try_send(ControllerEvent::FileFailed { // 绑定变量 _
                        transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                        direction: FileDirection::Upload, // 字段/参数 direction
                        name: offer.name, // 字段/参数 name
                        error, // 传入或列举 error
                    }); // 结束代码块
                } else if !finished { // 否则若满足条件
                    active_upload = Some(file); // 赋值 active_upload
                } // 结束代码块
            } // 结束代码块
            clipboard_event = clipboard.recv(), if clipboard.is_enabled() => { // 匹配分支处理
                match clipboard_event { // 模式匹配分支
                    Some(ClipboardEvent::Text(text)) => { // 构造有值选项
                        if config.allow_clipboard { // 条件判断
                            link.send_control(ControlMessage::ClipboardText { text }) // 执行语句
                                .await // 等待异步操作完成
                                .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                        } // 结束代码块
                    } // 结束代码块
                    Some(ClipboardEvent::Image(image)) => { // 构造有值选项
                        if config.allow_clipboard_image { // 条件判断
                            match image_chunks(&image.png) { // 模式匹配分支
                                Ok(chunks) => { // 返回成功结果
                                    let total_len = image.png.len() as u32; // 绑定变量 total_len
                                    for (offset, data) in chunks { // 遍历循环
                                        link.send_control(ControlMessage::ClipboardImage { // 执行语句
                                            width: image.width, // 字段/参数 width
                                            height: image.height, // 字段/参数 height
                                            total_len, // 传入或列举 total_len
                                            offset, // 传入或列举 offset
                                            data, // 传入或列举 data
                                        }) // 结束代码块
                                        .await // 等待异步操作完成
                                        .map_err(|err| Failure::Network(err.to_string()))?; // 错误处理与转换
                                    } // 结束代码块
                                    log::info!( // 字段/参数 log
                                        "clipboard image sent: {}x{}", // 执行语句
                                        image.width, // 执行语句
                                        image.height // 执行语句
                                    ); // 执行语句
                                } // 结束代码块
                                Err(error) => { // 返回错误结果
                                    log::warn!("clipboard image skipped: {error}"); // 字段/参数 log
                                } // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    None => clipboard.shutdown(), // 匹配分支处理
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

async fn recv_p2p_client_event( // 定义异步函数 recv_p2p_client_event
    events: &mut Option<mpsc::Receiver<P2pClientEvent>>, // 字段/参数 events
) -> Option<P2pClientEvent> { // 执行语句
    match events { // 模式匹配分支
        Some(events) => events.recv().await, // 构造有值选项
        None => std::future::pending().await, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

fn accept_frame( // 定义函数 accept_frame
    gate: &mut FrameGate, // 字段/参数 gate
    assembler: &mut FrameAssembler, // 字段/参数 assembler
    message: HostMessage, // 字段/参数 message
) -> Result<Option<AssembledFrame>, Failure> { // 执行语句
    match &message { // 模式匹配分支
        HostMessage::FrameChunk { // 执行语句
            generation, // 传入或列举 generation
            seq, // 传入或列举 seq
            offset, // 传入或列举 offset
            total_len, // 传入或列举 total_len
            data, // 传入或列举 data
            .. // 链式调用
        } // 结束代码块
        | HostMessage::FrameRect { // 执行语句
            generation, // 传入或列举 generation
            seq, // 传入或列举 seq
            offset, // 传入或列举 offset
            total_len, // 传入或列举 total_len
            data, // 传入或列举 data
            .. // 链式调用
        } => { // 匹配分支处理
            if !gate.accepts(*generation, *seq, *offset, *total_len, data.len()) { // 条件判断
                return Ok(None); // 返回结果
            } // 结束代码块
        } // 结束代码块
        _ => {} // 匹配分支处理
    } // 结束代码块
    assembler // 执行语句
        .push(message, now_ms()) // 追加元素
        .map_err(|err| Failure::Network(format!("画面分片无效: {err}"))) // 错误处理与转换
} // 结束代码块

fn p2p_data_expired(last_activity: Instant, now: Instant) -> bool { // 定义函数 p2p_data_expired
    now.saturating_duration_since(last_activity) > P2P_DATA_TIMEOUT // 执行语句
} // 结束代码块

fn send_control<'a>( // 定义函数 send_control
    session: &'a mut SecureSession, // 字段/参数 session
    wire: &'a mut RelayWire, // 字段/参数 wire
    message: &'a ControlMessage, // 字段/参数 message
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> { // 赋值 ) -> std::pin::Pin<Bo...
    Box::pin(async move { // 执行语句
        let plain = encode_control(message)?; // 绑定变量 plain
        let sealed = session.seal(&plain)?; // 绑定变量 sealed
        wire.send_payload(sealed).await // 执行语句
    }) // 结束代码块
} // 结束代码块

/// 单帧解码任务的执行结果。
enum DecodeOutcome { // 定义枚举 DecodeOutcome
    Frame(RemoteFrame), // 调用 Frame
    /// 载荷无法解码。
    Skipped, // 构造或分支 Skipped
    /// 阻塞线程池任务本身失败；解码器无法继续工作。
    TaskFailed, // 构造或分支 TaskFailed
} // 结束代码块

async fn decode_job( // 定义异步函数 decode_job
    job: FrameDecodeJob, // 字段/参数 job
    session_id: u64, // 字段/参数 session_id
    events: &mpsc::Sender<ControllerEvent>, // 字段/参数 events
    output_lagged: &AtomicBool, // 字段/参数 output_lagged
    decoder: &Arc<std::sync::Mutex<NativeDecoder>>, // 字段/参数 decoder
) -> DecodeOutcome { // 执行语句
    let decoder = decoder.clone(); // 绑定变量 decoder
    match tokio::task::spawn_blocking(move || { // 模式匹配分支
        decoder // 执行语句
            .lock() // 调用方法 lock
            .expect("video decoder mutex") // 提取结果值
            .decode(job, session_id) // 调用方法 decode
    }) // 结束代码块
    .await // 等待异步操作完成
    { // 开始代码块
        Ok(Ok(frame)) => DecodeOutcome::Frame(frame), // 返回成功结果
        Ok(Err(error)) if error == "等待 H.264 关键帧" => { // 返回成功结果
            // 仅断帧等待下一个 IDR 时静默触发重同步，不弹警告干扰用户。
            output_lagged.store(true, Ordering::Relaxed); // 执行语句
            DecodeOutcome::Skipped // 执行语句
        } // 结束代码块
        Ok(Err(error)) => { // 返回成功结果
            let _ = events.try_send(ControllerEvent::FrameDecodeFailed(format!( // 绑定变量 _
                "画面解码失败，正在重建关键帧: {error}" // 执行语句
            ))); // 执行语句
            DecodeOutcome::Skipped // 执行语句
        } // 结束代码块
        Err(_) => DecodeOutcome::TaskFailed, // 返回错误结果
    } // 结束代码块
} // 结束代码块

/// 将解码后的帧发布给 UI 并请求重绘。
///
/// 当 UI 队列已满时丢弃此帧，而非永久阻塞解码器。
/// 调用方的重同步标志随后会请求关键帧以重建画布。
/// 仅当帧输出通道已关闭时返回 `false`。
fn show_frame(frames: &FrameOutput, frame: RemoteFrame, lagged: &AtomicBool) -> bool { // 定义函数 show_frame
    match frames.tx.try_send(frame) { // 模式匹配分支
        Ok(()) => (frames.repaint)(), // 返回成功结果
        Err(mpsc::error::TrySendError::Full(_)) => { // 返回错误结果
            lagged.store(true, Ordering::Relaxed); // 执行语句
        } // 结束代码块
        Err(mpsc::error::TrySendError::Closed(_)) => return false, // 返回错误结果
    } // 结束代码块
    true // 布尔常量值
} // 结束代码块

/// 按到达顺序解码并向 UI 发布每一帧。
/// 解码期间若多帧堆积，则直接跳至最新可独立解码的关键帧（JPEG 整帧或
/// H.264 IDR），并按精确顺序保留后续增量帧/P 帧，防止延迟累积。
async fn run_frame_decoder( // 定义异步函数 run_frame_decoder
    mut jobs: mpsc::Receiver<FrameDecodeJob>, // 执行语句
    events: mpsc::Sender<ControllerEvent>, // 字段/参数 events
    frames: FrameOutput, // 字段/参数 frames
    output_lagged: Arc<AtomicBool>, // 字段/参数 output_lagged
    session_id: u64, // 字段/参数 session_id
    decoder: NativeDecoder, // 字段/参数 decoder
) { // 执行语句
    let decoder = Arc::new(std::sync::Mutex::new(decoder)); // 绑定变量 decoder
    let mut pending = std::collections::VecDeque::new(); // 声明可变变量 pending
    loop { // 持续循环
        if pending.is_empty() { // 条件判断
            let Some(job) = jobs.recv().await else { // 绑定变量 Some
                return; // 返回结果
            }; // 结束代码块
            pending.push_back(job); // 执行语句
        } // 结束代码块
        while let Ok(job) = jobs.try_recv() { // 模式匹配循环
            pending.push_back(job); // 执行语句
        } // 结束代码块
        if pending.len() > 1 { // 条件判断
            if let Some(latest_kf) = pending.iter().rposition(|job| { // 模式匹配条件分支
                (job.frame.codec == Codec::Jpeg && job.frame.is_full_frame()) // 执行语句
                    || (job.frame.codec == Codec::H264 && job.frame.keyframe) // 执行语句
            }) { // 执行语句
                pending.drain(..latest_kf); // 执行语句
            } // 结束代码块
        } // 结束代码块
        let Some(job) = pending.pop_front() else { // 绑定变量 Some
            continue; // 跳过本轮继续循环
        }; // 结束代码块
        match decode_job(job, session_id, &events, &output_lagged, &decoder).await { // 模式匹配分支
            DecodeOutcome::Frame(frame) => { // 匹配分支处理
                if !show_frame(&frames, frame, &output_lagged) { // 条件判断
                    return; // 返回结果
                } // 结束代码块
            } // 结束代码块
            DecodeOutcome::Skipped => {} // 匹配分支处理
            DecodeOutcome::TaskFailed => return, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

struct NativeDecoder { // 定义结构体 NativeDecoder
    ffmpeg: Option<std::path::PathBuf>, // 字段/参数 ffmpeg
    h264: Option<aurora_video::Decoder>, // 字段/参数 h264
    last_h264_seq: Option<u64>, // 字段/参数 last_h264_seq
    fallback: Option<tokio::sync::oneshot::Sender<()>>, // 字段/参数 fallback
    h264_retry_at: Option<Instant>, // 字段/参数 h264_retry_at
    prefer_nv12: bool, // 字段/参数 prefer_nv12
} // 结束代码块

impl NativeDecoder { // 实现方法或特征
    fn decode(&mut self, job: FrameDecodeJob, session_id: u64) -> Result<RemoteFrame, String> { // 定义函数 decode
        let FrameDecodeJob { // 绑定变量 FrameDecodeJob
            mut frame, // 执行语句
            via_p2p, // 传入或列举 via_p2p
            received_at, // 传入或列举 received_at
        } = job; // 赋值 }
        if frame.width == 0 || frame.height == 0 || frame.data.len() > aurora_proto::proto::MAX_FRAME_BYTES // 条件判断
        { // 开始代码块
            return Err("被控端画面尺寸无效".into()); // 返回结果
        } // 结束代码块
        let jpeg_bytes = frame.data.len(); // 绑定变量 jpeg_bytes
        let (rgba, nv12, width, height) = match frame.codec { // 解构绑定变量
            Codec::Jpeg => { // 匹配分支处理
                self.h264.take(); // 执行语句
                self.last_h264_seq = None; // 赋值 self.last_h264_seq
                let (rgba, width, height) = decode_jpeg_rgba(&frame.data)?; // 解构绑定变量
                (rgba, None, width, height) // 执行语句
            } // 结束代码块
            Codec::H264 => { // 匹配分支处理
                // 解码后端故障后按 10 秒节流重试：被控端编码器自愈回到
                // H.264 时仍能恢复画面，而不是永远卡在 JPEG。
                if let Some(at) = self.h264_retry_at { // 模式匹配条件分支
                    if Instant::now() < at { // 条件判断
                        return Err("H.264 解码重试冷却中".into()); // 返回结果
                    } // 结束代码块
                } // 结束代码块
                let (width, height) = (frame.width, frame.height); // 解构绑定变量
                let decoder_ready = self // 绑定变量 decoder_ready
                    .h264 // 调用方法 h264
                    .as_ref() // 调用方法 as_ref
                    .is_some_and(|decoder| (decoder.width, decoder.height) == (width, height)); // 调用方法 is_some_and
                let seq_gap = self // 绑定变量 seq_gap
                    .last_h264_seq // 调用方法 last_h264_seq
                    .is_some_and(|prev| frame.seq != prev.saturating_add(1)); // 调用方法 is_some_and
                if !frame.keyframe && (!decoder_ready || seq_gap) { // 条件判断
                    // 分辨率未变仅发生断帧时保留已预热的 H.264 解码进程，等待下一个 IDR
                    // 即可毫秒级恢复（编码端带 dump_extra=freq=keyframe），避免杀进程重启卡顿。
                    if !decoder_ready { // 条件判断
                        self.h264.take(); // 执行语句
                    } // 结束代码块
                    self.last_h264_seq = None; // 赋值 self.last_h264_seq
                    return Err("等待 H.264 关键帧".into()); // 返回结果
                } // 结束代码块
                let packet = Arc::new(std::mem::take(&mut frame.data)); // 绑定变量 packet
                match self.decode_h264(width, height, packet) { // 模式匹配分支
                    Ok(decoded) => { // 返回成功结果
                        self.h264_retry_at = None; // 赋值 self.h264_retry_at
                        self.last_h264_seq = Some(frame.seq); // 赋值 self.last_h264_seq
                        if self.prefer_nv12 { // 条件判断
                            (Vec::new(), Some(Arc::new(decoded)), width, height) // 执行语句
                        } else { // 否则分支
                            (decoded, None, width, height) // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    Err(error) => { // 返回错误结果
                        self.h264.take(); // 执行语句
                        self.last_h264_seq = None; // 赋值 self.last_h264_seq
                        self.h264_retry_at = Some(Instant::now() + Duration::from_secs(10)); // 赋值 self.h264_retry_at
                        if let Some(fallback) = self.fallback.take() { // 模式匹配条件分支
                            let _ = fallback.send(()); // 绑定变量 _
                        } // 结束代码块
                        return Err(format!("H.264 硬件解码不可用: {error}")); // 返回结果
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        }; // 结束代码块
        let (frame_width, frame_height, x, y) = match frame.rect { // 解构绑定变量
            None => (width, height, 0, 0), // 匹配分支处理
            Some(rect) => { // 构造有值选项
                if width != rect.width || height != rect.height { // 条件判断
                    return Err("局部画面尺寸与声明矩形不一致".into()); // 返回结果
                } // 结束代码块
                (rect.frame_width, rect.frame_height, rect.x, rect.y) // 执行语句
            } // 结束代码块
        }; // 结束代码块
        Ok(RemoteFrame { // 返回成功结果
            session_id, // 传入或列举 session_id
            seq: frame.seq, // 字段/参数 seq
            timestamp_ms: frame.timestamp_ms, // 字段/参数 timestamp_ms
            monitor_id: frame.monitor_id, // 字段/参数 monitor_id
            frame_width, // 传入或列举 frame_width
            frame_height, // 传入或列举 frame_height
            x, // 传入或列举 x
            y, // 传入或列举 y
            width, // 传入或列举 width
            height, // 传入或列举 height
            rgba, // 传入或列举 rgba
            nv12, // 传入或列举 nv12
            codec: frame.codec, // 字段/参数 codec
            jpeg: frame.data, // 字段/参数 jpeg
            received_at, // 传入或列举 received_at
            jpeg_bytes, // 传入或列举 jpeg_bytes
            via_p2p, // 传入或列举 via_p2p
        }) // 结束代码块
    } // 结束代码块

    fn decode_h264( // 定义函数 decode_h264
        &mut self, // 执行语句
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        packet: Arc<Vec<u8>>, // 字段/参数 packet
    ) -> anyhow::Result<Vec<u8>> { // 执行语句
        if let Some(decoder) = self // 模式匹配条件分支
            .h264 // 调用方法 h264
            .as_mut() // 调用方法 as_mut
            .filter(|decoder| (decoder.width, decoder.height) == (width, height)) // 按条件过滤
        { // 开始代码块
            return decoder.decode(packet); // 返回结果
        } // 结束代码块
        self.h264.take(); // 执行语句
        let path = self // 绑定变量 path
            .ffmpeg // 调用方法 ffmpeg
            .as_deref() // 调用方法 as_deref
            .ok_or_else(|| anyhow::anyhow!("FFmpeg unavailable"))?; // 错误处理与转换
        let (decoder, pixels) = if self.prefer_nv12 { // 解构绑定变量
            aurora_video::Decoder::open_nv12(path, width, height, packet)? // 字段/参数 aurora_video
        } else { // 否则分支
            aurora_video::Decoder::open(path, width, height, packet)? // 字段/参数 aurora_video
        }; // 结束代码块
        self.h264 = Some(decoder); // 赋值 self.h264
        Ok(pixels) // 返回成功结果
    } // 结束代码块
} // 结束代码块

/// 将 JPEG 载荷直接解码为 RGBA8。`zune-jpeg` 直接写出 RGBA，省去独立的 RGB
/// 转换步骤，相比通用 `image` 解码器将解码延迟降低数倍，这对移动端和
/// 低端控制端的轮询帧路径尤为关键。
fn decode_jpeg_rgba(data: &[u8]) -> Result<(Vec<u8>, u32, u32), String> { // 定义函数 decode_jpeg_rgba
    if data.len() < 4 { // 条件判断
        return Err("JPEG 画面无效".into()); // 返回结果
    } // 结束代码块
    use zune_jpeg::zune_core::{colorspace::ColorSpace, options::DecoderOptions}; // 引入模块 zune_jpeg::zune_core::
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA); // 绑定变量 options
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(data, options); // 声明可变变量 decoder
    let rgba = decoder // 绑定变量 rgba
        .decode() // 调用方法 decode
        .map_err(|_| "JPEG 画面解码失败".to_string())?; // 错误处理与转换
    let (width, height) = decoder // 解构绑定变量
        .dimensions() // 调用方法 dimensions
        .ok_or_else(|| "JPEG 画面尺寸无效".to_string())?; // 错误处理与转换
    let rgba = match rgba.len() { // 绑定变量 rgba
        len if len == width * height * 4 => rgba, // 匹配分支处理
        // 对于灰度 JPEG，`zune-jpeg` 仅保留单通道输出。
        len if len == width * height => rgba.into_iter().flat_map(|v| [v, v, v, 255]).collect(), // 匹配分支处理
        _ => return Err("JPEG 画面颜色格式无效".into()), // 匹配分支处理
    }; // 结束代码块
    Ok((rgba, width as u32, height as u32)) // 返回成功结果
} // 结束代码块

fn emit_status(events: &mpsc::Sender<ControllerEvent>, status: ControllerStatus) { // 定义函数 emit_status
    if events.try_send(ControllerEvent::Status(status)).is_err() { // 条件判断
        log::debug!("controller event queue full; status dropped"); // 字段/参数 log
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use aurora_client_core::contract::{accepts_frame, partial_frame_is_contiguous}; // 引入模块 aurora_client_core::contract::

    fn test_frame(seq: u64) -> RemoteFrame { // 定义函数 test_frame
        RemoteFrame { // 构造或分支 RemoteFrame
            session_id: 1, // 字段/参数 session_id
            seq, // 传入或列举 seq
            timestamp_ms: seq, // 字段/参数 timestamp_ms
            monitor_id: 7, // 字段/参数 monitor_id
            frame_width: 1280, // 字段/参数 frame_width
            frame_height: 720, // 字段/参数 frame_height
            x: 0, // 字段/参数 x
            y: 0, // 字段/参数 y
            width: 1280, // 字段/参数 width
            height: 720, // 字段/参数 height
            rgba: vec![0; 64], // 字段/参数 rgba
            nv12: None, // 字段/参数 nv12
            jpeg: Vec::new(), // 字段/参数 jpeg
            received_at: Instant::now(), // 字段/参数 received_at
            codec: Codec::Jpeg, // 字段/参数 codec
            jpeg_bytes: 0, // 字段/参数 jpeg_bytes
            via_p2p: false, // 字段/参数 via_p2p
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn zune_decode_is_faithful_to_the_image_decoder() { // 定义函数 zune_decode_is_faithful_to_the_image_decoder
        let source = image::RgbaImage::from_fn(64, 48, |x, y| { // 绑定变量 source
            image::Rgba([(x * 4) as u8, (y * 5) as u8, ((x + y) * 2) as u8, 255]) // 字段/参数 image
        }); // 结束代码块
        let mut jpeg = Vec::new(); // 声明可变变量 jpeg
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 82); // 声明可变变量 encoder
        encoder.encode_image(&source).unwrap(); // 执行语句
        let (rgba, width, height) = decode_jpeg_rgba(&jpeg).unwrap(); // 解构绑定变量
        assert_eq!((width, height), (64, 48)); // 断言校验结果
        let reference = image::load_from_memory(&jpeg).unwrap().into_rgba8(); // 绑定变量 reference
        let mut max_diff = 0_u8; // 声明可变变量 max_diff
        for (actual, expected) in rgba.iter().zip(reference.as_raw()) { // 遍历循环
            max_diff = max_diff.max(actual.abs_diff(*expected)); // 赋值 max_diff
        } // 结束代码块
        assert!(max_diff <= 3, "最大通道差异 {max_diff} 超出容忍值"); // 断言校验结果
        assert!(decode_jpeg_rgba(b"not jpeg").is_err()); // 断言校验结果
        assert!(decode_jpeg_rgba(&[0xFF]).is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn remote_frame_classifies_full_payloads_and_partial_patches() { // 定义函数 remote_frame_classifies_full_payloads_and_partial_patches
        let frame = test_frame(3); // 绑定变量 frame
        assert!(frame.is_full()); // 断言校验结果
        let patch = RemoteFrame { // 绑定变量 patch
            x: 320, // 字段/参数 x
            y: 240, // 字段/参数 y
            width: 64, // 字段/参数 width
            height: 64, // 字段/参数 height
            ..frame // 链式调用
        }; // 结束代码块
        assert!(!patch.is_full()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn status_is_terminal_only_for_fatal_states() { // 定义函数 status_is_terminal_only_for_fatal_states
        assert!(!ControllerStatus::Connecting.is_terminal()); // 断言校验结果
        assert!(ControllerStatus::AuthFailed("x".into()).is_terminal()); // 断言校验结果
        assert!(ControllerStatus::Connected { // 断言校验结果
            session_id: 1, // 字段/参数 session_id
            host: "pc".into(), // 字段/参数 host
            os: "windows".into(), // 字段/参数 os
            monitors: Vec::new() // 字段/参数 monitors
        } // 结束代码块
        .is_live()); // 调用方法 is_live
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn reconnected_session_accepts_frame_sequence_restart() { // 定义函数 reconnected_session_accepts_frame_sequence_restart
        assert!(!accepts_frame(1200, 1)); // 断言校验结果
        assert!(accepts_frame(0, 1)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn partial_patches_require_an_exact_sequence_after_the_first_frame() { // 定义函数 partial_patches_require_an_exact_sequence_after_the_first_frame
        assert!(partial_frame_is_contiguous(0, 7)); // 断言校验结果
        assert!(partial_frame_is_contiguous(7, 8)); // 断言校验结果
        assert!(!partial_frame_is_contiguous(7, 9)); // 断言校验结果
        assert!(!partial_frame_is_contiguous(7, 7)); // 断言校验结果
        assert!(!partial_frame_is_contiguous(u64::MAX, 0)); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn controller_events_preserve_every_queued_frame_in_order() { // 定义异步函数 controller_events_preserve_every_queued_frame_in_order
        let (control_tx, control_rx) = mpsc::channel(1); // 解构绑定变量
        drop(control_tx); // 调用 drop
        let (cursor_tx, cursor_rx) = aurora_p2p::network::latest::channel(); // 解构绑定变量
        drop(cursor_tx); // 调用 drop
        let (frame_tx, frame_rx) = mpsc::channel(FRAME_EVENT_QUEUE); // 解构绑定变量
        let mut events = ControllerEvents { // 声明可变变量 events
            control: control_rx, // 字段/参数 control
            cursor: cursor_rx, // 字段/参数 cursor
            frames: frame_rx, // 字段/参数 frames
        }; // 结束代码块

        for seq in 1..=FRAME_EVENT_QUEUE as u64 { // 遍历循环
            frame_tx.send(test_frame(seq)).await.unwrap(); // 执行语句
        } // 结束代码块
        drop(frame_tx); // 调用 drop
        for seq in 1..=FRAME_EVENT_QUEUE as u64 { // 遍历循环
            let Some(ControllerEvent::Frame(frame)) = events.recv().await else { // 绑定变量 Some
                panic!("frame event queue closed early"); // 异常终止或未实现分支
            }; // 结束代码块
            assert_eq!(frame.seq, seq); // 断言校验结果
        } // 结束代码块
        assert!(events.recv().await.is_none()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn cursor_updates_coalesce_without_filling_control_event_queue() { // 定义函数 cursor_updates_coalesce_without_filling_control_event_queue
        let (control_tx, control_rx) = mpsc::channel(4); // 解构绑定变量
        let (cursor_tx, cursor_rx) = aurora_p2p::network::latest::channel(); // 解构绑定变量
        let (_frame_tx, frame_rx) = mpsc::channel(FRAME_EVENT_QUEUE); // 解构绑定变量
        let mut events = ControllerEvents { // 声明可变变量 events
            control: control_rx, // 字段/参数 control
            cursor: cursor_rx, // 字段/参数 cursor
            frames: frame_rx, // 字段/参数 frames
        }; // 结束代码块

        for i in 0..500_i32 { // 遍历循环
            assert!(cursor_tx // 断言校验结果
                .replace(CursorState { // 调用方法 replace
                    monitor_id: 1, // 字段/参数 monitor_id
                    x: i, // 字段/参数 x
                    y: i * 2, // 字段/参数 y
                    visible: true, // 字段/参数 visible
                    hash: 42, // 字段/参数 hash
                }) // 结束代码块
                .is_ok()); // 调用方法 is_ok
        } // 结束代码块
        control_tx // 执行语句
            .try_send(ControllerEvent::CursorShape(CursorShapeInfo { // 调用方法 try_send
                hash: 42, // 字段/参数 hash
                width: 16, // 字段/参数 width
                height: 16, // 字段/参数 height
                hotspot_x: 0, // 字段/参数 hotspot_x
                hotspot_y: 0, // 字段/参数 hotspot_y
                png: vec![1, 2, 3], // 字段/参数 png
            })) // 执行语句
            .expect("control queue must remain unaffected by cursor bursts"); // 提取结果值

        assert!(matches!( // 断言校验结果
            events.try_recv(), // 执行语句
            Ok(ControllerEvent::CursorShape(shape)) if shape.hash == 42 // 返回成功结果
        )); // 执行语句
        assert!(matches!( // 断言校验结果
            events.try_recv(), // 执行语句
            Ok(ControllerEvent::Cursor(cursor)) if cursor.x == 499 && cursor.y == 998 // 返回成功结果
        )); // 执行语句
        assert!(matches!( // 断言校验结果
            events.try_recv(), // 执行语句
            Err(mpsc::error::TryRecvError::Empty) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn route_switch_requires_a_clear_win_between_two_relay_measurements() { // 定义函数 route_switch_requires_a_clear_win_between_two_relay_measurements
        assert_eq!(route_improvement(Some(140), Some(55)), Some((140, 55))); // 断言校验结果
        assert_eq!(route_improvement(Some(140), Some(103)), None); // 断言校验结果
        assert_eq!(route_improvement(Some(30), Some(6)), None); // 断言校验结果
        assert_eq!(route_improvement(Some(55), Some(140)), None); // 断言校验结果
        assert_eq!(route_improvement(None, Some(10)), None); // 断言校验结果
        assert_eq!(route_improvement(Some(140), None), None); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn heartbeat_times_out_only_after_grace_period() { // 定义函数 heartbeat_times_out_only_after_grace_period
        let now = Instant::now(); // 绑定变量 now
        let last = now.checked_sub(Duration::from_secs(20)).unwrap(); // 绑定变量 last
        assert!(!heartbeat_expired(last, now, Duration::from_secs(30))); // 断言校验结果
        let stale = now.checked_sub(Duration::from_secs(31)).unwrap(); // 绑定变量 stale
        assert!(heartbeat_expired(stale, now, Duration::from_secs(30))); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn welcome_requires_matching_protocol_and_session_code() { // 定义函数 welcome_requires_matching_protocol_and_session_code
        assert!(validate_welcome( // 断言校验结果
            PROTOCOL_VERSION, // 构造或分支 PROTOCOL_VERSION
            env!("CARGO_PKG_VERSION"), // 执行语句
            "ABC-DEF-GHJ", // 执行语句
            "ABC-DEF-GHJ" // 执行语句
        ) // 结束代码块
        .is_ok()); // 调用方法 is_ok
        assert!( // 断言校验结果
            validate_welcome(PROTOCOL_VERSION + 1, "0.2.0", "ABC-DEF-GHJ", "ABC-DEF-GHJ").is_err() // 调用 validate_welcome
        ); // 执行语句
        assert!(validate_welcome( // 断言校验结果
            PROTOCOL_VERSION, // 构造或分支 PROTOCOL_VERSION
            env!("CARGO_PKG_VERSION"), // 执行语句
            "ABC-DEF-GHK", // 执行语句
            "ABC-DEF-GHJ" // 执行语句
        ) // 结束代码块
        .is_err()); // 调用方法 is_err
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn p2p_failure_keeps_relay_frames_flowing() { // 定义函数 p2p_failure_keeps_relay_frames_flowing
        let mut p2p = ClientP2p::default(); // 声明可变变量 p2p
        p2p.active = true; // 赋值 p2p.active
        p2p.generation = 4; // 赋值 p2p.generation
        p2p.deactivate("P2P 握手失败"); // 执行语句
        assert!(!p2p.active); // 断言校验结果
        assert_eq!(p2p.generation, 5); // 断言校验结果
        assert_eq!(p2p.fallback_reason.as_deref(), Some("P2P 握手失败")); // 断言校验结果

        // 中继帧使用新世代号，仍必须通过门控校验。
        let mut gate = FrameGate::new(); // 声明可变变量 gate
        assert!(gate.accepts(p2p.generation, 21, 0, 8, 4)); // 断言校验结果
        assert!(gate.accepts(p2p.generation, 21, 4, 8, 4)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn p2p_timeout_falls_back_to_relay_after_five_seconds() { // 定义函数 p2p_timeout_falls_back_to_relay_after_five_seconds
        let now = Instant::now(); // 绑定变量 now
        let fresh = now.checked_sub(Duration::from_secs(4)).unwrap(); // 绑定变量 fresh
        let stale = now.checked_sub(Duration::from_secs(6)).unwrap(); // 绑定变量 stale
        assert!(!p2p_data_expired(fresh, now)); // 断言校验结果
        assert!(p2p_data_expired(stale, now)); // 断言校验结果

        let mut p2p = ClientP2p::default(); // 声明可变变量 p2p
        p2p.active = true; // 赋值 p2p.active
        p2p.generation = 7; // 赋值 p2p.generation
        p2p.last_activity = stale; // 赋值 p2p.last_activity
        if p2p_data_expired(p2p.last_activity, now) { // 条件判断
            p2p.deactivate("P2P 数据通道 5 秒无数据"); // 执行语句
        } // 结束代码块
        assert!(!p2p.active); // 断言校验结果
        assert_eq!(p2p.generation, 8); // 断言校验结果
        assert_eq!( // 断言校验结果
            p2p.fallback_reason.as_deref(), // 执行语句
            Some("P2P 数据通道 5 秒无数据") // 构造有值选项
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn relay_and_p2p_duplicates_are_dropped_by_generation_gate() { // 定义函数 relay_and_p2p_duplicates_are_dropped_by_generation_gate
        let mut gate = FrameGate::new(); // 声明可变变量 gate
        // 第 2 世代的 P2P 帧应且仅应被接受一次。
        assert!(gate.accepts(2, 30, 0, 8, 4)); // 断言校验结果
        assert!(gate.accepts(2, 30, 4, 8, 4)); // 断言校验结果
        assert!(!gate.accepts(2, 30, 0, 8, 4)); // 断言校验结果
        // 来自上一世代的延迟中继副本已过期。
        assert!(!gate.accepts(0, 30, 0, 8, 4)); // 断言校验结果
        // 帧重组完成后到达的重复 P2P 分片同样应被拒绝。
        assert!(!gate.accepts(2, 30, 4, 8, 4)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn controller_config_debug_redacts_password() { // 定义函数 controller_config_debug_redacts_password
        let config = ControllerConfig { // 绑定变量 config
            password: "correct horse battery".into(), // 字段/参数 password
            ..ControllerConfig::default() // 链式调用
        }; // 结束代码块
        let output = format!("{config:?}"); // 绑定变量 output
        assert!(!output.contains("correct horse battery")); // 断言校验结果
        assert!(output.contains("<redacted>")); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn h264_p_frame_without_keyframe_waits_without_fallback_or_cooldown() { // 定义函数 h264_p_frame_without_keyframe_waits_without_fallback_or_cooldown
        let (fallback_tx, mut fallback_rx) = tokio::sync::oneshot::channel(); // 解构绑定变量
        let mut decoder = NativeDecoder { // 声明可变变量 decoder
            ffmpeg: None, // 字段/参数 ffmpeg
            h264: None, // 字段/参数 h264
            last_h264_seq: None, // 字段/参数 last_h264_seq
            fallback: Some(fallback_tx), // 字段/参数 fallback
            h264_retry_at: None, // 字段/参数 h264_retry_at
            prefer_nv12: false, // 字段/参数 prefer_nv12
        }; // 结束代码块
        let p_frame = FrameDecodeJob { // 绑定变量 p_frame
            frame: AssembledFrame { // 字段/参数 frame
                seq: 5, // 字段/参数 seq
                monitor_id: 1, // 字段/参数 monitor_id
                codec: Codec::H264, // 字段/参数 codec
                width: 1280, // 字段/参数 width
                height: 720, // 字段/参数 height
                timestamp_ms: 100, // 字段/参数 timestamp_ms
                keyframe: false, // 字段/参数 keyframe
                data: vec![0, 0, 0, 1, 0x41, 0x9a], // 字段/参数 data
                rect: None, // 字段/参数 rect
            }, // 结束代码块
            via_p2p: false, // 字段/参数 via_p2p
            received_at: Instant::now(), // 字段/参数 received_at
        }; // 结束代码块
        let err = decoder.decode(p_frame, 1).unwrap_err(); // 绑定变量 err
        assert_eq!(err, "等待 H.264 关键帧"); // 断言校验结果
        assert!(decoder.fallback.is_some()); // 断言校验结果
        assert!(decoder.h264_retry_at.is_none()); // 断言校验结果
        assert!(fallback_rx.try_recv().is_err()); // 断言校验结果

        // 模拟已有 H.264 历史序列号但发生断帧后的 P 帧，同样不能触发回退或冷却。
        decoder.last_h264_seq = Some(10); // 赋值 decoder.last_h264_seq
        let gapped_p = FrameDecodeJob { // 绑定变量 gapped_p
            frame: AssembledFrame { // 字段/参数 frame
                seq: 12, // 字段/参数 seq
                monitor_id: 1, // 字段/参数 monitor_id
                codec: Codec::H264, // 字段/参数 codec
                width: 1280, // 字段/参数 width
                height: 720, // 字段/参数 height
                timestamp_ms: 120, // 字段/参数 timestamp_ms
                keyframe: false, // 字段/参数 keyframe
                data: vec![0, 0, 0, 1, 0x41, 0x9a], // 字段/参数 data
                rect: None, // 字段/参数 rect
            }, // 结束代码块
            via_p2p: false, // 字段/参数 via_p2p
            received_at: Instant::now(), // 字段/参数 received_at
        }; // 结束代码块
        assert_eq!( // 断言校验结果
            decoder.decode(gapped_p, 1).unwrap_err(), // 执行语句
            "等待 H.264 关键帧" // 执行语句
        ); // 执行语句
        assert!(decoder.last_h264_seq.is_none()); // 断言校验结果
        assert!(decoder.fallback.is_some()); // 断言校验结果
        assert!(decoder.h264_retry_at.is_none()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn cursor_meta_change_ignores_pure_position_updates() { // 定义函数 cursor_meta_change_ignores_pure_position_updates
        let base = CursorState { // 绑定变量 base
            monitor_id: 1, // 字段/参数 monitor_id
            x: 100, // 字段/参数 x
            y: 200, // 字段/参数 y
            visible: true, // 字段/参数 visible
            hash: 99, // 字段/参数 hash
        }; // 结束代码块
        assert!(cursor_meta_changed(None, base)); // 断言校验结果
        let prev = Some((base.monitor_id, base.visible, base.hash)); // 绑定变量 prev
        let moved = CursorState { // 绑定变量 moved
            x: 500, // 字段/参数 x
            y: 600, // 字段/参数 y
            ..base // 链式调用
        }; // 结束代码块
        assert!(!cursor_meta_changed(prev, moved)); // 断言校验结果
        assert!(cursor_meta_changed( // 断言校验结果
            prev, // 传入或列举 prev
            CursorState { // 构造或分支 CursorState
                hash: 100, // 字段/参数 hash
                ..moved // 链式调用
            } // 结束代码块
        )); // 执行语句
        assert!(cursor_meta_changed( // 断言校验结果
            prev, // 传入或列举 prev
            CursorState { // 构造或分支 CursorState
                visible: false, // 字段/参数 visible
                ..moved // 链式调用
            } // 结束代码块
        )); // 执行语句
        assert!(cursor_meta_changed( // 断言校验结果
            prev, // 传入或列举 prev
            CursorState { // 构造或分支 CursorState
                monitor_id: 2, // 字段/参数 monitor_id
                ..moved // 链式调用
            } // 结束代码块
        )); // 执行语句
    } // 结束代码块
} // 结束代码块
