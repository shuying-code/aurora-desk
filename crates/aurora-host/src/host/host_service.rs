//! 被控端核心会话编排服务（对应 Java 工程中的 `com.aurora.client.service.host` 包）。



pub use aurora_client_core::config::host_config::{HostConfig, HostStatus}; // 引入模块 aurora_client_core::config::host_conf...
use aurora_p2p::p2p::derive_p2p_endpoint; // 引入模块 aurora_p2p::p2p::derive_p2p_endpoint

use std::{ // 引入模块 std::
    collections::{HashMap, HashSet}, // 字段/参数 collections
    net::SocketAddr, // 字段/参数 net
    path::PathBuf, // 字段/参数 path
    sync::{ // 字段/参数 sync
        atomic::{AtomicBool, AtomicUsize, Ordering}, // 字段/参数 atomic
        Arc, // 构造或分支 Arc
    }, // 结束代码块
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块


use anyhow::{anyhow, bail, Context, Result}; // 引入模块 anyhow::
use aurora_viewer::clipboard_service::{ClipboardBridge, ClipboardEvent, ClipboardImage}; // 引入模块 aurora_viewer::clipboard_service::
use aurora_viewer::file_service::{ // 引入模块 aurora_viewer::file_service::
    list_shared_files, IncomingTransfer, OutgoingFile, ReceivePolicy, TRANSFER_CHUNKS_PER_TICK, // 执行语句
    TRANSFER_TICK_INTERVAL, // 构造或分支 TRANSFER_TICK_INTERVAL
}; // 结束代码块
use aurora_p2p::network::{connect_evaluated, latest, relay_preferences, RelayChoice, RelayEndpoint}; // 引入模块 aurora_p2p::network::
use aurora_p2p::p2p::{accept_host, P2pDataStats, P2P_ACK_TIMEOUT, P2P_KEEPALIVE_INTERVAL}; // 引入模块 aurora_p2p::p2p::
use aurora_proto::proto::{ // 引入模块 aurora_proto::proto::
    decode_control, derive_p2p_session_id, encode_host, image_chunks, redact_code, // 执行语句
    ClipboardImageAssembler, Codec, ControlMessage, FrameRectInfo, HostMessage, MessageWire, // 构造或分支 ClipboardImageAssembler
    ProtoError, QualityUpdate, RelayClientMessage, RelayError, RelayServerMessage, SecureSession, // 构造或分支 ProtoError
    FILE_DIGEST_PENDING, MAX_FRAME_CHUNK, MAX_PLAIN_FRAME_CHUNK, MAX_ROOM_CLIENTS, // 构造或分支 FILE_DIGEST_PENDING
    MAX_TEXT_CLIPBOARD, PROTOCOL_VERSION, ROOM_LIFETIME_SECS, // 构造或分支 MAX_TEXT_CLIPBOARD
}; // 结束代码块
use bytes::Bytes; // 引入模块 bytes::Bytes
use crate::system::capture::{ // 引入模块 crate::system::capture::
    delivery_size, downscale_region, encode_raw_jpeg, host_info, map_rect_to_delivery, // 执行语句
    map_to_screen, CaptureCache, CaptureTarget, CapturedImage, CapturedPixels, SharedCapture, // 执行语句
}; // 结束代码块
use crate::system::dirty_rect::{changed_region, rect_is_worth_encoding}; // 引入模块 crate::system::dirty_rect::
use futures_util::{SinkExt, StreamExt}; // 引入模块 futures_util::
use crate::system::input_injector::InputInjector; // 引入模块 crate::system::input_injector::InputI...
use crate::host::lockout_service::Lockout; // 引入模块 crate::host::lockout_service::Lockout
use parking_lot::Mutex; // 引入模块 parking_lot::Mutex
use rand::Rng; // 引入模块 rand::Rng
use crate::host::record_service::Recorder; // 引入模块 crate::host::record_service::Recorder
use crate::system::secure::{ScreenRect, SecureBridge, SecureEvent}; // 引入模块 crate::system::secure::
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore, TryAcquireError}; // 引入模块 tokio::sync::
use tokio_tungstenite::{tungstenite::Message, MaybeTlsStream, WebSocketStream}; // 引入模块 tokio_tungstenite::
use tracing::{debug, info, warn}; // 引入模块 tracing::
use zeroize::Zeroizing; // 引入模块 zeroize::Zeroizing

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15); // 定义常量 CONNECT_TIMEOUT
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20); // 定义常量 HANDSHAKE_TIMEOUT
pub const RECONNECT_BASE: Duration = Duration::from_secs(1); // 定义常量 RECONNECT_BASE
pub const RECONNECT_MAX: Duration = Duration::from_secs(30); // 定义常量 RECONNECT_MAX
const CONTROL_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(8); // 定义常量 CONTROL_HEARTBEAT_INTERVAL
const CONTROL_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(30); // 定义常量 CONTROL_HEARTBEAT_TIMEOUT
const RELAY_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15); // 定义常量 RELAY_HEARTBEAT_INTERVAL
const RELAY_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(35); // 定义常量 RELAY_HEARTBEAT_TIMEOUT
const P2P_SETUP_TIMEOUT: Duration = Duration::from_secs(12); // 定义常量 P2P_SETUP_TIMEOUT
const P2P_STATS_INTERVAL: Duration = Duration::from_secs(2); // 定义常量 P2P_STATS_INTERVAL
const HOST_CONTROL_QUEUE: usize = 32; // 定义常量 HOST_CONTROL_QUEUE
/// 在更早的帧仍在写入期间允许预先编码的帧数。
/// 使用有界 FIFO（而非旧版的单个“最新”槽位）可保持 JPEG 局部帧顺序完整，
/// 避免控制端的差分基线跳过更新。
const VIDEO_QUEUE_DEPTH: usize = 2; // 定义常量 VIDEO_QUEUE_DEPTH
/// Winlogon 辅助进程每两秒会重发一次未变化的帧。若被控端超过此时长未收到安全桌面帧，
/// 说明采集线程已退出或辅助进程卡死；此时拆除输入桥接，避免留下一个黑屏但看似可交互的锁屏界面。
const SECURE_FRAME_STALE: Duration = Duration::from_secs(6); // 定义常量 SECURE_FRAME_STALE
/// 被控端采集与推流帧率的硬上限。
const MAX_TARGET_FPS: u8 = 120; // 定义常量 MAX_TARGET_FPS
/// 由输入驱动的即时采集的最小间隔下限。高频事件流会限频到该节奏，
/// 避免上百 Hz 的鼠标事件打满单个 CPU 核心。
const INPUT_CAPTURE_MIN_INTERVAL: Duration = Duration::from_millis(2); // 定义常量 INPUT_CAPTURE_MIN_INTERVAL
/// 光标元数据体积极小且独立于屏幕编码。活跃期间高频轮询，静止 500 ms 后
/// 放宽至 20 Hz 以节省 CPU。
const CURSOR_ACTIVE_INTERVAL: Duration = Duration::from_millis(8); // 定义常量 CURSOR_ACTIVE_INTERVAL
const CURSOR_IDLE_INTERVAL: Duration = Duration::from_millis(50); // 定义常量 CURSOR_IDLE_INTERVAL
const CURSOR_IDLE_AFTER: Duration = Duration::from_millis(500); // 定义常量 CURSOR_IDLE_AFTER
/// 事件驱动的 DXGI 采集会在新帧到达时立即唤醒采集；该看门狗仅在桌面完全静止时
/// 检查停滞或遗漏的通知。
const CAPTURE_IDLE_WATCHDOG: Duration = Duration::from_millis(250); // 定义常量 CAPTURE_IDLE_WATCHDOG
/// 至少每隔这么多个局部更新发送一次完整关键帧。下方的有序投递已确保局部补丁完整，
/// 因此周期性重同步仅用于防备解码丢失或中途加入的对端。阈值过低会迫使 4K JPEG 会话
/// 每几百毫秒就执行一次昂贵的整帧编码。
const KEYFRAME_MAX_PARTIALS: u32 = 300; // 定义常量 KEYFRAME_MAX_PARTIALS
/// 若一整批帧的写入耗时占帧预算达到该比例，则说明传输缓慢而非桌面静止。
/// 如今写入器已异步运行，单个批次合理情况下可能占用约一个帧间隔；帧替换仍是主要的拥塞信号。
const DELIVERY_SLOW_BUDGET: u64 = 1800; // 定义常量 DELIVERY_SLOW_BUDGET
/// 在每个定时器 tick 上重新对静止屏幕做差分，以便立即捕获画面变化。
const IDLE_DIFF_EVERY_N: u32 = 1; // 定义常量 IDLE_DIFF_EVERY_N

pub struct HostSession { // 定义结构体 HostSession
    code: String, // 字段/参数 code
    password: Zeroizing<String>, // 字段/参数 password
    status: watch::Receiver<HostStatus>, // 字段/参数 status
    task: tokio::task::JoinHandle<()>, // 字段/参数 task
} // 结束代码块

impl HostSession { // 实现方法或特征
    pub async fn start(config: HostConfig) -> Result<Self> { // 定义公开异步函数 start
        Self::start_on(&tokio::runtime::Handle::current(), config) // 执行语句
    } // 结束代码块

    pub fn start_on(runtime: &tokio::runtime::Handle, config: HostConfig) -> Result<Self> { // 定义公开函数 start_on
        config.validate()?; // 错误向上传播
        // 启动阶段已请求过全部授权。重连时仅在此校验当前状态，绝不再弹出系统授权对话框。
        crate::system::platform::check_host_access(config.allow_input)?; // 字段/参数 crate
        let code = config.effective_code(); // 绑定变量 code
        let password = Zeroizing::new(config.effective_password()); // 绑定变量 password
        let (status_tx, status) = watch::channel(HostStatus::Starting); // 解构绑定变量
        let mut task_config = config.clone(); // 声明可变变量 task_config
        task_config.password = None; // 赋值 task_config.password
        let task_code = code.clone(); // 绑定变量 task_code
        let task_password = Zeroizing::new(password.to_string()); // 绑定变量 task_password
        let task = runtime.spawn(async move { // 绑定变量 task
            host_task(task_config, task_code, task_password, status_tx).await; // 调用 host_task
        }); // 结束代码块
        Ok(Self { // 返回成功结果
            code, // 传入或列举 code
            password, // 传入或列举 password
            status, // 传入或列举 status
            task, // 传入或列举 task
        }) // 结束代码块
    } // 结束代码块

    pub fn code(&self) -> &str { // 定义公开函数 code
        &self.code // 执行语句
    } // 结束代码块

    pub fn password(&self) -> &str { // 定义公开函数 password
        self.password.as_str() // 执行语句
    } // 结束代码块

    pub fn status_rx(&self) -> watch::Receiver<HostStatus> { // 定义公开函数 status_rx
        self.status.clone() // 执行语句
    } // 结束代码块

    pub fn abort(&self) { // 定义公开函数 abort
        self.task.abort(); // 执行语句
    } // 结束代码块

    pub async fn stop(self) { // 定义公开异步函数 stop
        self.task.abort(); // 执行语句
    } // 结束代码块
} // 结束代码块

impl Drop for HostSession { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        self.task.abort(); // 执行语句
    } // 结束代码块
} // 结束代码块

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>; // 定义类型别名 Ws
type WsSink = futures_util::stream::SplitSink<Ws, Message>; // 定义类型别名 WsSink
type WsStream = futures_util::stream::SplitStream<Ws>; // 定义类型别名 WsStream

async fn host_task( // 定义异步函数 host_task
    config: HostConfig, // 字段/参数 config
    code: String, // 字段/参数 code
    password: Zeroizing<String>, // 字段/参数 password
    status: watch::Sender<HostStatus>, // 字段/参数 status
) { // 执行语句
    let mut attempt = 0_u32; // 声明可变变量 attempt
    loop { // 持续循环
        if attempt == 0 { // 条件判断
            set_status(&status, HostStatus::Starting); // 调用 set_status
        } // 结束代码块
        match serve_once(&config, &code, password.as_str(), &status, &mut attempt).await { // 模式匹配分支
            Ok(()) => { // 返回成功结果
                set_status(&status, HostStatus::Stopped); // 调用 set_status
                return; // 返回结果
            } // 结束代码块
            Err(err) => { // 返回错误结果
                warn!(error = %err, "host session ended"); // 记录运行日志
                attempt = attempt.saturating_add(1); // 赋值 attempt
                set_status(&status, HostStatus::Error(err.to_string())); // 调用 set_status
                let delay = RECONNECT_BASE // 绑定变量 delay
                    .saturating_mul(1 << attempt.min(4)) // 调用方法 saturating_mul
                    .min(RECONNECT_MAX); // 调用方法 min
                tokio::time::sleep(delay).await; // 字段/参数 tokio
                if attempt >= 5 { // 条件判断
                    set_status(&status, HostStatus::Stopped); // 调用 set_status
                    return; // 返回结果
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

async fn serve_once( // 定义异步函数 serve_once
    config: &HostConfig, // 字段/参数 config
    code: &str, // 字段/参数 code
    password: &str, // 字段/参数 password
    status: &watch::Sender<HostStatus>, // 字段/参数 status
    attempt: &mut u32, // 字段/参数 attempt
) -> Result<()> { // 执行语句
    let (host_info, targets) = tokio::task::spawn_blocking({ // 解构绑定变量
        let device_name = config.device_name.clone(); // 绑定变量 device_name
        let allow_input = config.allow_input; // 绑定变量 allow_input
        let elevate_input = config.elevate_input; // 绑定变量 elevate_input
        move || -> Result<_> { // 执行语句
            let monitors = host_info(&device_name)?; // 绑定变量 monitors
            if allow_input { // 条件判断
                if let Err(error) = InputInjector::new(true, elevate_input) { // 模式匹配条件分支
                    warn!(%error, "input injection unavailable; continuing in view-only mode"); // 记录运行日志
                } // 结束代码块
            } // 结束代码块
            Ok(monitors) // 返回成功结果
        } // 结束代码块
    }) // 结束代码块
    .await // 等待异步操作完成
    .context("被控端初始化任务失败")??; // 错误处理与转换
    let room = Arc::new(RoomHost { // 绑定变量 room
        config: config.clone(), // 字段/参数 config
        code: code.to_owned(), // 字段/参数 code
        password: Zeroizing::new(password.to_owned()), // 字段/参数 password
        status: status.clone(), // 字段/参数 status
        targets, // 传入或列举 targets
        host_info, // 传入或列举 host_info
        capture: Arc::new(SharedCapture::default()), // 字段/参数 capture
        gpu: Arc::new(crate::host::adaptive_video_service::GpuEncoders::new()), // 字段/参数 gpu
        lockout: Mutex::new(Lockout::default()), // 字段/参数 lockout
        active_peers: AtomicUsize::new(0), // 字段/参数 active_peers
    }); // 结束代码块
    let mut token = [0; 32]; // 声明可变变量 token
    rand::thread_rng().fill(&mut token); // 字段/参数 rand
    let (mut ws, _) = connect(&config.relay_url).await?; // 解构绑定变量
    send_relay( // 调用 send_relay
        &mut ws, // 执行语句
        &RelayClientMessage::CreateShared { // 执行语句
            code: code.to_owned(), // 字段/参数 code
            token, // 传入或列举 token
        }, // 结束代码块
    ) // 结束代码块
    .await?; // 等待异步操作完成
    match wait_created(&mut ws).await? { // 模式匹配分支
        Ok(()) => { // 返回成功结果
            *attempt = 0; // 赋值 *attempt
            serve_shared(room, ws, token).await // 调用 serve_shared
        } // 结束代码块
        Err(RelayError::Protocol(_)) => { // 返回错误结果
            let (mut ws, _) = connect(&config.relay_url).await?; // 解构绑定变量
            send_relay( // 调用 send_relay
                &mut ws, // 执行语句
                &RelayClientMessage::Create { // 执行语句
                    code: code.to_owned(), // 字段/参数 code
                }, // 结束代码块
            ) // 结束代码块
            .await?; // 等待异步操作完成
            wait_created(&mut ws) // 调用 wait_created
                .await? // 等待异步操作完成
                .map_err(|error| anyhow!("创建房间失败: {error:?}"))?; // 错误处理与转换
            room.waiting(); // 执行语句
            *attempt = 0; // 赋值 *attempt
            serve_peer(&room, HostWire { ws }, true).await // 调用 serve_peer
        } // 结束代码块
        Err(error) => bail!("创建房间失败: {error:?}"), // 返回错误结果
    } // 结束代码块
} // 结束代码块

struct RoomHost { // 定义结构体 RoomHost
    config: HostConfig, // 字段/参数 config
    code: String, // 字段/参数 code
    password: Zeroizing<String>, // 字段/参数 password
    status: watch::Sender<HostStatus>, // 字段/参数 status
    targets: Vec<CaptureTarget>, // 字段/参数 targets
    host_info: aurora_proto::proto::HostInfo, // 字段/参数 host_info
    capture: Arc<SharedCapture>, // 字段/参数 capture
    gpu: Arc<crate::host::adaptive_video_service::GpuEncoders>, // 字段/参数 gpu
    /// 房间内所有席位共享的在线防爆破锁定状态。
    lockout: Mutex<Lockout>, // 字段/参数 lockout
    /// 当前已认证的活跃对端数量；降为 0 时立即释放空闲 GPU 编码器进程与采集缓存。
    active_peers: AtomicUsize, // 字段/参数 active_peers
} // 结束代码块

struct PeerIdleGuard<'a> { // 定义结构体 PeerIdleGuard
    room: &'a RoomHost, // 字段/参数 room
} // 结束代码块

impl<'a> PeerIdleGuard<'a> { // 实现方法或特征
    fn enter(room: &'a RoomHost) -> Self { // 定义函数 enter
        room.active_peers.fetch_add(1, Ordering::AcqRel); // 执行语句
        Self { room } // 构造或分支 Self
    } // 结束代码块
} // 结束代码块

impl Drop for PeerIdleGuard<'_> { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        if self.room.active_peers.fetch_sub(1, Ordering::AcqRel) == 1 { // 条件判断
            self.room.gpu.release_all(); // 执行语句
            self.room.capture.clear(); // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl RoomHost { // 实现方法或特征
    fn waiting(&self) { // 定义函数 waiting
        set_status( // 调用 set_status
            &self.status, // 执行语句
            HostStatus::WaitingPeer { // 执行语句
                code: self.code.clone(), // 字段/参数 code
            }, // 结束代码块
        ); // 执行语句
    } // 结束代码块
} // 结束代码块

async fn attach_slot(room: &RoomHost, token: [u8; 32], slot: usize) -> Result<HostWire> { // 定义异步函数 attach_slot
    let (mut ws, _) = connect(&room.config.relay_url).await?; // 解构绑定变量
    send_relay( // 调用 send_relay
        &mut ws, // 执行语句
        &RelayClientMessage::AttachHost { // 执行语句
            code: room.code.clone(), // 字段/参数 code
            token, // 传入或列举 token
            slot, // 传入或列举 slot
        }, // 结束代码块
    ) // 结束代码块
    .await?; // 等待异步操作完成
    wait_created(&mut ws) // 调用 wait_created
        .await? // 等待异步操作完成
        .map_err(|error| anyhow!("共享席位连接失败: {error:?}"))?; // 错误处理与转换
    Ok(HostWire { ws }) // 返回成功结果
} // 结束代码块

async fn serve_shared(room: Arc<RoomHost>, ws: Ws, token: [u8; 32]) -> Result<()> { // 定义异步函数 serve_shared
    let mut tasks = tokio::task::JoinSet::new(); // 声明可变变量 tasks
    let primary = attach_slot(&room, token, 0).await?; // 绑定变量 primary
    tasks.spawn(run_slot(room.clone(), token, 0, Some(primary))); // 执行语句
    for slot in 1..MAX_ROOM_CLIENTS { // 遍历循环
        tasks.spawn(run_slot(room.clone(), token, slot, None)); // 执行语句
    } // 结束代码块
    room.waiting(); // 执行语句
    let mut wire = HostWire { ws }; // 声明可变变量 wire
    wait_peer(&mut wire, true).await // 调用 wait_peer
} // 结束代码块

async fn run_slot(room: Arc<RoomHost>, token: [u8; 32], slot: usize, mut first: Option<HostWire>) { // 定义异步函数 run_slot
    let primary = slot == 0; // 绑定变量 primary
    loop { // 持续循环
        let attached = match first.take() { // 绑定变量 attached
            Some(wire) => Ok(wire), // 构造有值选项
            None => attach_slot(&room, token, slot).await, // 匹配分支处理
        }; // 结束代码块
        let delay = match attached { // 绑定变量 delay
            Ok(wire) => { // 返回成功结果
                if primary { // 条件判断
                    room.waiting(); // 执行语句
                } // 结束代码块
                if let Err(error) = serve_peer(&room, wire, primary).await { // 模式匹配条件分支
                    debug!(slot, %error, "host client session ended"); // 记录运行日志
                } // 结束代码块
                Duration::from_millis(150) // 执行语句
            } // 结束代码块
            Err(error) => { // 返回错误结果
                debug!(slot, %error, "host slot reconnecting"); // 记录运行日志
                RECONNECT_BASE // 执行语句
            } // 结束代码块
        }; // 结束代码块
        tokio::time::sleep(delay).await; // 字段/参数 tokio
    } // 结束代码块
} // 结束代码块

/// 通过 `Hello.client_os` 后缀通告的能力。后缀从后往前解析，因此无论组合顺序如何都能生效。
#[derive(Default)] // 派生常用特征实现
struct ClientCaps { // 定义结构体 ClientCaps
    h264: bool, // 字段/参数 h264
    plain_video: bool, // 字段/参数 plain_video
    cursor_meta: bool, // 字段/参数 cursor_meta
} // 结束代码块

fn client_caps(client_os: &str) -> ClientCaps { // 定义函数 client_caps
    let cursor_meta = client_os.ends_with(aurora_proto::proto::CURSOR_META_HELLO_SUFFIX); // 绑定变量 cursor_meta
    let without_cursor = cursor_meta // 绑定变量 without_cursor
        .then(|| client_os.strip_suffix(aurora_proto::proto::CURSOR_META_HELLO_SUFFIX)) // 调用方法 then
        .flatten() // 调用方法 flatten
        .unwrap_or(client_os); // 调用方法 unwrap_or
    let plain_video = without_cursor.ends_with(aurora_proto::proto::PLAIN_VIDEO_HELLO_SUFFIX); // 绑定变量 plain_video
    let without_plain = plain_video // 绑定变量 without_plain
        .then(|| without_cursor.strip_suffix(aurora_proto::proto::PLAIN_VIDEO_HELLO_SUFFIX)) // 调用方法 then
        .flatten() // 调用方法 flatten
        .unwrap_or(without_cursor); // 调用方法 unwrap_or
    let h264 = without_plain.ends_with(aurora_proto::proto::H264_HELLO_SUFFIX); // 绑定变量 h264
    ClientCaps { // 构造或分支 ClientCaps
        h264, // 传入或列举 h264
        plain_video, // 传入或列举 plain_video
        cursor_meta, // 传入或列举 cursor_meta
    } // 结束代码块
} // 结束代码块

fn secure_video_forced() -> bool { // 定义函数 secure_video_forced
    matches!( // 执行语句
        std::env::var("AURORA_SECURE_VIDEO") // 字段/参数 std
            .ok() // 调用方法 ok
            .as_deref() // 调用方法 as_deref
            .map(str::trim), // 映射转换值
        Some("1") | Some("true") | Some("on") // 构造有值选项
    ) // 结束代码块
} // 结束代码块

async fn serve_peer(room: &RoomHost, mut wire: HostWire, primary: bool) -> Result<()> { // 定义异步函数 serve_peer
    let code = room.code.as_str(); // 绑定变量 code
    let password = room.password.as_str(); // 绑定变量 password
    let config = &room.config; // 绑定变量 config
    let selected = config // 绑定变量 selected
        .monitor_id // 调用方法 monitor_id
        .and_then(|id| room.targets.iter().find(|target| target.monitor.id == id)) // 映射转换值
        .unwrap_or(&room.targets[0]) // 调用方法 unwrap_or
        .clone(); // 克隆数据
    wait_peer(&mut wire, false).await?; // 调用 wait_peer
    if let Some(remaining) = room.lockout.lock().locked_for(Instant::now()) { // 模式匹配条件分支
        let remaining_secs = remaining.as_secs().max(1); // 绑定变量 remaining_secs
        warn!( // 记录运行日志
            code = %redact_code(code), // 赋值 code
            remaining_secs, // 传入或列举 remaining_secs
            "room locked after repeated password failures" // 执行语句
        ); // 执行语句
        set_status(&room.status, HostStatus::Locked { remaining_secs }); // 调用 set_status
        bail!("房间已因多次密码错误暂时锁定，请在 {remaining_secs} 秒后重试"); // 立即返回错误
    } // 结束代码块
    let mut session = match tokio::time::timeout( // 声明可变变量 session
        HANDSHAKE_TIMEOUT, // 构造或分支 HANDSHAKE_TIMEOUT
        aurora_proto::proto::handshake_responder(password, code, &mut wire), // 字段/参数 aurora_proto
    ) // 结束代码块
    .await // 等待异步操作完成
    { // 开始代码块
        Err(_) => bail!("加密握手超时"), // 返回错误结果
        Ok(Err(ProtoError::AuthFailed)) => { // 返回成功结果
            match room.lockout.lock().record_failure(Instant::now()) { // 模式匹配分支
                Some(lock) => { // 构造有值选项
                    let seconds = lock.as_secs(); // 绑定变量 seconds
                    warn!( // 记录运行日志
                        code = %redact_code(code), // 赋值 code
                        seconds, // 传入或列举 seconds
                        "wrong-password failures crossed a threshold; room locked" // 执行语句
                    ); // 执行语句
                    set_status( // 调用 set_status
                        &room.status, // 执行语句
                        HostStatus::Locked { // 执行语句
                            remaining_secs: seconds, // 字段/参数 remaining_secs
                        }, // 结束代码块
                    ); // 执行语句
                } // 结束代码块
                None => warn!( // 匹配分支处理
                    code = %redact_code(code), // 赋值 code
                    "password authentication failed" // 执行语句
                ), // 结束代码块
            } // 结束代码块
            bail!("认证失败：密码错误或客户端不兼容"); // 立即返回错误
        } // 结束代码块
        Ok(Err(error)) => bail!("加密握手失败: {error}"), // 返回成功结果
        Ok(Ok(session)) => session, // 返回成功结果
    }; // 结束代码块

    let hello = tokio::time::timeout(HANDSHAKE_TIMEOUT, recv_control(&mut session, &mut wire)) // 绑定变量 hello
        .await // 等待异步操作完成
        .context("等待控制端 Hello 超时")??; // 错误处理与转换
    let ControlMessage::Hello { // 绑定变量 ControlMessage
        version, // 传入或列举 version
        client_name, // 传入或列举 client_name
        client_os, // 传入或列举 client_os
        app_version, // 传入或列举 app_version
    } = hello // 赋值 }
    else { // 否则分支
        bail!("客户端未发送 Hello"); // 立即返回错误
    }; // 结束代码块
    if version != PROTOCOL_VERSION { // 条件判断
        let msg = format!( // 绑定变量 msg
            "版本不一致，请使用 aurora-desk v{} 版本（协议 v{}），当前客户端协议版本为 v{}", // 执行语句
            env!("CARGO_PKG_VERSION"), // 执行语句
            PROTOCOL_VERSION, // 构造或分支 PROTOCOL_VERSION
            version // 执行语句
        ); // 执行语句
        let _ = send_host( // 绑定变量 _
            &mut session, // 执行语句
            &mut wire, // 执行语句
            &HostMessage::Bye { // 执行语句
                reason: msg.clone(), // 字段/参数 reason
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        bail!("{msg}"); // 立即返回错误
    } // 结束代码块
    if app_version != env!("CARGO_PKG_VERSION") { // 条件判断
        let _ = send_host( // 绑定变量 _
            &mut session, // 执行语句
            &mut wire, // 执行语句
            &HostMessage::Notice { // 执行语句
                level: aurora_proto::proto::NoticeLevel::Warning, // 字段/参数 level
                text: format!( // 字段/参数 text
                    "版本提示：控制端版本为 v{}，本机版本为 v{}，建议使用相同版本", // 执行语句
                    app_version, // 传入或列举 app_version
                    env!("CARGO_PKG_VERSION") // 执行语句
                ), // 结束代码块
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
    } // 结束代码块
    send_host( // 调用 send_host
        &mut session, // 执行语句
        &mut wire, // 执行语句
        &HostMessage::Welcome { // 执行语句
            version: PROTOCOL_VERSION, // 字段/参数 version
            host: room.host_info.clone(), // 字段/参数 host
            session_code: code.to_string(), // 字段/参数 session_code
        }, // 结束代码块
    ) // 结束代码块
    .await?; // 等待异步操作完成
    let caps = client_caps(&client_os); // 绑定变量 caps
    // `AURORA_SECURE_VIDEO=1` 会恢复全密文视频传输，适用于必须对中继与网络保密屏幕内容的部署。
    let plain_video = caps.plain_video && !secure_video_forced(); // 绑定变量 plain_video
    if primary { // 条件判断
        set_status( // 调用 set_status
            &room.status, // 执行语句
            HostStatus::Connected { // 执行语句
                peer: client_name.clone(), // 字段/参数 peer
            }, // 结束代码块
        ); // 执行语句
    } else { // 否则分支
        send_host( // 调用 send_host
            &mut session, // 执行语句
            &mut wire, // 执行语句
            &HostMessage::Notice { // 执行语句
                level: aurora_proto::proto::NoticeLevel::Info, // 字段/参数 level
                text: "当前为只读观看，主控制端可操作键鼠。".into(), // 字段/参数 text
            }, // 结束代码块
        ) // 结束代码块
        .await?; // 等待异步操作完成
    } // 结束代码块
    info!(code = %redact_code(code), peer = %client_name, primary, "controller authenticated"); // 记录运行日志
    let _peer_guard = PeerIdleGuard::enter(room); // 绑定变量 _peer_guard

    let client_h264 = caps.h264; // 绑定变量 client_h264
    let codec = if room.gpu.available() && client_h264 { // 绑定变量 codec
        Codec::H264 // 执行语句
    } else { // 否则分支
        Codec::Jpeg // 执行语句
    }; // 结束代码块
    let injector = if primary && config.allow_input { // 绑定变量 injector
        let elevate_input = config.elevate_input; // 绑定变量 elevate_input
        let built = // 绑定变量 built
            tokio::task::spawn_blocking(move || InputInjector::new(true, elevate_input)).await; // 字段/参数 tokio
        match built { // 模式匹配分支
            Ok(Ok(injector)) => Some(injector), // 返回成功结果
            Ok(Err(error)) => { // 返回成功结果
                warn!(%error, "input injection unavailable; controller input will be ignored"); // 记录运行日志
                None // 空选项值
            } // 结束代码块
            Err(error) => { // 返回错误结果
                warn!(%error, "input injector task failed; controller input will be ignored"); // 记录运行日志
                None // 空选项值
            } // 结束代码块
        } // 结束代码块
    } else { // 否则分支
        None // 空选项值
    }; // 结束代码块
    if primary && config.allow_input && injector.is_none() { // 条件判断
        send_host( // 调用 send_host
            &mut session, // 执行语句
            &mut wire, // 执行语句
            &HostMessage::Notice { // 执行语句
                level: aurora_proto::proto::NoticeLevel::Warning, // 字段/参数 level
                text: "输入注入不可用，本次会话为只读模式".into(), // 字段/参数 text
            }, // 结束代码块
        ) // 结束代码块
        .await?; // 等待异步操作完成
    } // 结束代码块
    let secure_target = room // 绑定变量 secure_target
        .targets // 调用方法 targets
        .iter() // 调用方法 iter
        .find(|target| target.primary) // 调用方法 find
        .cloned() // 调用方法 cloned
        .unwrap_or_else(|| selected.clone()); // 调用方法 unwrap_or_else
    let mut shared = SharedState { // 声明可变变量 shared
        targets: room.targets.clone(), // 字段/参数 targets
        target: selected, // 字段/参数 target
        secure_target, // 传入或列举 secure_target
        quality: QualityUpdate { // 字段/参数 quality
            quality: 95, // 字段/参数 quality
            max_width: 7680, // 字段/参数 max_width
            target_fps: config.target_fps.clamp(30, MAX_TARGET_FPS), // 字段/参数 target_fps
            monitor_id: None, // 字段/参数 monitor_id
        }, // 结束代码块
        secure_capture: primary, // 字段/参数 secure_capture
        secure_input: primary && config.allow_input, // 字段/参数 secure_input
        injector, // 传入或列举 injector
        allow_clipboard: primary && config.allow_clipboard, // 字段/参数 allow_clipboard
    }; // 结束代码块
    let p2p_server = if primary { // 绑定变量 p2p_server
        derive_p2p_endpoint(&config.relay_url, config.p2p_server.as_deref())? // 调用 derive_p2p_endpoint
    } else { // 否则分支
        None // 空选项值
    }; // 结束代码块
    if plain_video { // 条件判断
        // 在进入 HostLink 前立即发出，确保此后每条 host->controller 载荷都携带 1 字节线路标签。
        send_host(&mut session, &mut wire, &HostMessage::PlainVideoEnabled).await?; // 调用 send_host
    } // 结束代码块
    let mut link = HostLink::new(wire, session, plain_video); // 声明可变变量 link
    let mut recorder = primary // 声明可变变量 recorder
        .then(|| config.record_dir.as_deref()) // 调用方法 then
        .flatten() // 调用方法 flatten
        .and_then(|dir| match Recorder::new(dir) { // 映射转换值
            Ok(recorder) => { // 返回成功结果
                info!(dir = %dir.display(), "local session recording started"); // 记录运行日志
                Some(recorder) // 构造有值选项
            } // 结束代码块
            Err(error) => { // 返回错误结果
                warn!(dir = %dir.display(), %error, "session recording disabled"); // 记录运行日志
                None // 空选项值
            } // 结束代码块
        }); // 结束代码块
    stream_loop( // 调用 stream_loop
        &mut link, // 执行语句
        &mut shared, // 执行语句
        p2p_server, // 传入或列举 p2p_server
        code, // 传入或列举 code
        password, // 传入或列举 password
        primary.then(|| config.file_receive_dir.clone()).flatten(), // 执行语句
        primary.then(|| config.file_share_dir.clone()).flatten(), // 执行语句
        config.file_receive_quota_bytes, // 执行语句
        room.capture.clone(), // 执行语句
        room.gpu.clone(), // 执行语句
        codec, // 传入或列举 codec
        client_h264, // 传入或列举 client_h264
        plain_video, // 传入或列举 plain_video
        caps.cursor_meta, // 执行语句
        recorder.take(), // 执行语句
    ) // 结束代码块
    .await // 等待异步操作完成
} // 结束代码块

struct SharedState { // 定义结构体 SharedState
    targets: Vec<CaptureTarget>, // 字段/参数 targets
    target: CaptureTarget, // 字段/参数 target
    /// Winlogon 将登录界面渲染在主显示器上。固定使用该目标，避免选中副屏时
    /// 合法的背景采集反而遮住了 PIN 或密码输入框。
    secure_target: CaptureTarget, // 字段/参数 secure_target
    quality: QualityUpdate, // 字段/参数 quality
    injector: Option<InputInjector>, // 字段/参数 injector
    /// 仅主控制端接入单辅助进程的安全桌面服务，确保只读观看端不会干扰它。
    secure_capture: bool, // 字段/参数 secure_capture
    /// 仅开启远程输入的主控制端可将键鼠事件转发给安全桌面辅助进程。
    secure_input: bool, // 字段/参数 secure_input
    allow_clipboard: bool, // 字段/参数 allow_clipboard
} // 结束代码块

enum CaptureEvent { // 定义枚举 CaptureEvent
    Frame(CapturedFrame), // 调用 Frame
    Error(String), // 调用 Error
} // 结束代码块

enum CursorEvent { // 定义枚举 CursorEvent
    /// 光标位置或可见性变化；坐标为显示器本地物理像素。
    Pos(CursorPosUpdate), // 调用 Pos
    /// 光标形状变化并已渲染为 PNG。
    Shape(crate::system::host_cursor::CursorShapeData), // 调用 Shape
} // 结束代码块

struct CursorPosUpdate { // 定义结构体 CursorPosUpdate
    monitor_id: u32, // 字段/参数 monitor_id
    x: i32, // 字段/参数 x
    y: i32, // 字段/参数 y
    visible: bool, // 字段/参数 visible
    hash: u64, // 字段/参数 hash
} // 结束代码块

struct CapturedFrame { // 定义结构体 CapturedFrame
    monitor_id: u32, // 字段/参数 monitor_id
    timestamp_ms: u64, // 字段/参数 timestamp_ms
    width: u32, // 字段/参数 width
    height: u32, // 字段/参数 height
    data: Arc<Vec<u8>>, // 字段/参数 data
    codec: Codec, // 字段/参数 codec
    #[allow(dead_code)] // 忽略指定编译警告
    capture_ms: u64, // 字段/参数 capture_ms
    #[allow(dead_code)] // 忽略指定编译警告
    encode_ms: u64, // 字段/参数 encode_ms
    /// 该编码耗时是否代表稳态工作。首帧、关键帧重同步与编码切换属于一次性整帧编码，
    /// 不得驱动自适应控制器。
    #[allow(dead_code)] // 忽略指定编译警告
    produce_probe: bool, // 字段/参数 produce_probe
    /// `Some` 表示局部区域载荷，其 JPEG 恰好覆盖 `frame_width` x `frame_height` 画布中的
    /// 矩形区域；`None` 表示整帧载荷。
    rect: Option<FrameRectInfo>, // 字段/参数 rect
    /// 持续持有直到该帧全部分片写入所选传输通道。小型许可池允许采集与编码
    /// 与一两笔在途写入重叠，同时不打乱 JPEG 补丁顺序。
    delivery_permit: Option<OwnedSemaphorePermit>, // 字段/参数 delivery_permit
    /// Winlogon 安全桌面帧绝不得走协商后的明文视频通道。
    sensitive: bool, // 字段/参数 sensitive
    /// 该帧是否为自包含关键帧（H.264 为 IDR，JPEG 为整帧）时为 true。
    is_keyframe: bool, // 字段/参数 is_keyframe
} // 结束代码块

/// 从采集阶段移交给编码阶段的待处理帧。
struct PendingEncode { // 定义结构体 PendingEncode
    monitor_id: u32, // 字段/参数 monitor_id
    timestamp_ms: u64, // 字段/参数 timestamp_ms
    /// 投递分辨率画布（直接硬编 H.264 时为 NV12，JPEG / 局部差分 / 回退路径为 RGBA）。
    pixels: CapturedImage, // 字段/参数 pixels
    codec: Codec, // 字段/参数 codec
    quality: QualityUpdate, // 字段/参数 quality
    capture_ms: u64, // 字段/参数 capture_ms
    rect: Option<FrameRectInfo>, // 字段/参数 rect
    produce_probe: bool, // 字段/参数 produce_probe
    delivery_permit: Option<OwnedSemaphorePermit>, // 字段/参数 delivery_permit
    force_keyframe: bool, // 字段/参数 force_keyframe
    bypass_cache: bool, // 字段/参数 bypass_cache
} // 结束代码块

enum P2pHostEvent { // 定义枚举 P2pHostEvent
    Ready { // 构造或分支 Ready
        generation: u32, // 字段/参数 generation
        local: SocketAddr, // 字段/参数 local
        remote: SocketAddr, // 字段/参数 remote
    }, // 结束代码块
    Stats(P2pDataStats), // 调用 Stats
    Failed(String), // 调用 Failed
    Ended(String), // 调用 Ended
} // 结束代码块

struct P2pSender { // 定义结构体 P2pSender
    tx: mpsc::Sender<FrameBatch>, // 字段/参数 tx
    task: tokio::task::JoinHandle<()>, // 字段/参数 task
} // 结束代码块

/// 单个完整的视频帧及其在途采集许可。
struct FrameBatch { // 定义结构体 FrameBatch
    messages: Vec<HostMessage>, // 字段/参数 messages
    force_sealed: bool, // 字段/参数 force_sealed
    permit: Option<OwnedSemaphorePermit>, // 字段/参数 permit
} // 结束代码块

#[derive(Default)] // 派生常用特征实现
struct HostP2p { // 定义结构体 HostP2p
    sender: Option<P2pSender>, // 字段/参数 sender
    attempted: bool, // 字段/参数 attempted
    active: bool, // 字段/参数 active
    generation: u32, // 字段/参数 generation
    last_ack: Option<Instant>, // 字段/参数 last_ack
    stats: P2pDataStats, // 字段/参数 stats
    frames_sent: u64, // 字段/参数 frames_sent
    relay_frames_sent: u64, // 字段/参数 relay_frames_sent
    frames_dropped: u64, // 字段/参数 frames_dropped
    rect_frames_sent: u64, // 字段/参数 rect_frames_sent
} // 结束代码块

fn spawn_p2p_host( // 定义函数 spawn_p2p_host
    server: SocketAddr, // 字段/参数 server
    code: String, // 字段/参数 code
    password: String, // 字段/参数 password
    session_id: [u8; 32], // 字段/参数 session_id
    generation: u32, // 字段/参数 generation
    plain_video: bool, // 字段/参数 plain_video
    mut frames: mpsc::Receiver<FrameBatch>, // 执行语句
    events: mpsc::Sender<P2pHostEvent>, // 字段/参数 events
    delivery_stats: Arc<Mutex<DeliveryStats>>, // 字段/参数 delivery_stats
) -> tokio::task::JoinHandle<()> { // 执行语句
    tokio::spawn(async move { // 字段/参数 tokio
        let mut p2p = match accept_host( // 声明可变变量 p2p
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
                    .send(P2pHostEvent::Failed(format!("{error:#}"))) // 调用方法 send
                    .await; // 等待异步操作完成
                return; // 返回结果
            } // 结束代码块
        }; // 结束代码块
        if events // 条件判断
            .send(P2pHostEvent::Ready { // 调用方法 send
                generation, // 传入或列举 generation
                local: p2p.local_addr(), // 字段/参数 local
                remote: p2p.remote_addr(), // 字段/参数 remote
            }) // 结束代码块
            .await // 等待异步操作完成
            .is_err() // 调用方法 is_err
        { // 开始代码块
            return; // 返回结果
        } // 结束代码块
        let mut heartbeat = // 声明可变变量 heartbeat
            tokio::time::interval(P2P_KEEPALIVE_INTERVAL.max(Duration::from_secs(2))); // 字段/参数 tokio
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
        heartbeat.tick().await; // 执行语句
        let mut stats_tick = tokio::time::interval(P2P_STATS_INTERVAL); // 声明可变变量 stats_tick
        stats_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
        stats_tick.tick().await; // 执行语句
        let mut heartbeat_seq = 0_u64; // 声明可变变量 heartbeat_seq
        loop { // 持续循环
            tokio::select! { // 字段/参数 tokio
                batch = frames.recv() => { // 匹配分支处理
                    let Some(batch) = batch else { // 绑定变量 Some
                        p2p.close("host session ended"); // 执行语句
                        let _ = events // 绑定变量 _
                            .send(P2pHostEvent::Ended("host session ended".into())) // 调用方法 send
                            .await; // 等待异步操作完成
                        return; // 返回结果
                    }; // 结束代码块
                    let FrameBatch { // 绑定变量 FrameBatch
                        messages, // 传入或列举 messages
                        force_sealed: _, // 字段/参数 force_sealed
                        permit, // 传入或列举 permit
                    } = batch; // 赋值 }
                    let _permit = permit; // 绑定变量 _permit
                    let started = Instant::now(); // 绑定变量 started
                    for message in messages { // 遍历循环
                        if let Err(error) = p2p.send_message(&message).await { // 模式匹配条件分支
                            let _ = events.send(P2pHostEvent::Failed(format!("{error:#}"))).await; // 绑定变量 _
                            return; // 返回结果
                        } // 结束代码块
                    } // 结束代码块
                    delivery_stats.lock().record(started.elapsed()); // 执行语句
                } // 结束代码块
                _ = heartbeat.tick() => { // 匹配分支处理
                    heartbeat_seq = heartbeat_seq.wrapping_add(1); // 赋值 heartbeat_seq
                    let message = HostMessage::P2pHeartbeat { // 绑定变量 message
                        generation, // 传入或列举 generation
                        seq: heartbeat_seq, // 字段/参数 seq
                    }; // 结束代码块
                    if let Err(error) = p2p.send_message(&message).await { // 模式匹配条件分支
                        let _ = events.send(P2pHostEvent::Failed(format!("{error:#}"))).await; // 绑定变量 _
                        return; // 返回结果
                    } // 结束代码块
                } // 结束代码块
                _ = stats_tick.tick() => { // 匹配分支处理
                    if events.send(P2pHostEvent::Stats(p2p.stats())).await.is_err() { // 条件判断
                        return; // 返回结果
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    }) // 结束代码块
} // 结束代码块

async fn recv_p2p_event(events: &mut Option<mpsc::Receiver<P2pHostEvent>>) -> Option<P2pHostEvent> { // 定义异步函数 recv_p2p_event
    match events { // 模式匹配分支
        Some(events) => events.recv().await, // 构造有值选项
        None => std::future::pending().await, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

/// 在收到控制端输入事件后请求立即采集，并做限频处理，避免高频输入流卡死采集流水线。
fn nudge_capture(nudge: &watch::Sender<()>, last: &mut Option<Instant>) { // 定义函数 nudge_capture
    let now = Instant::now(); // 绑定变量 now
    if last.is_none_or(|at| now.saturating_duration_since(at) >= INPUT_CAPTURE_MIN_INTERVAL) { // 条件判断
        *last = Some(now); // 赋值 *last
        let _ = nudge.send_replace(()); // 绑定变量 _
    } // 结束代码块
} // 结束代码块

async fn fallback_host_p2p( // 定义异步函数 fallback_host_p2p
    link: &HostLink, // 字段/参数 link
    force_full: &watch::Sender<()>, // 字段/参数 force_full
    p2p: &mut HostP2p, // 字段/参数 p2p
    reason: &str, // 字段/参数 reason
) -> Result<()> { // 执行语句
    if let Some(sender) = p2p.sender.take() { // 模式匹配条件分支
        sender.task.abort(); // 执行语句
    } // 结束代码块
    p2p.last_ack = None; // 赋值 p2p.last_ack
    let was_active = p2p.active; // 绑定变量 was_active
    p2p.active = false; // 赋值 p2p.active
    if was_active { // 条件判断
        p2p.generation = p2p.generation.saturating_add(1); // 赋值 p2p.generation
    } // 结束代码块
    let status = HostMessage::P2pStatus { // 绑定变量 status
        generation: p2p.generation, // 字段/参数 generation
        active: false, // 字段/参数 active
        reason: reason.to_string(), // 字段/参数 reason
    }; // 结束代码块
    link.send_host(status).await?; // 错误向上传播
    // 路径切换瞬间可能有在途补丁丢失，要求采集阶段重新发送完整关键帧。
    let _ = force_full.send_replace(()); // 绑定变量 _
    warn!( // 记录运行日志
        generation = p2p.generation, // 赋值 generation
        reason, "P2P data path fell back to relay" // 执行语句
    ); // 执行语句
    Ok(()) // 返回成功结果
} // 结束代码块

struct SecureConnection { // 定义结构体 SecureConnection
    bridge: SecureBridge, // 字段/参数 bridge
    events: mpsc::Receiver<SecureEvent>, // 字段/参数 events
} // 结束代码块

fn spawn_secure_connection(rect: ScreenRect, fps: u8) -> mpsc::Receiver<Result<SecureConnection>> { // 定义函数 spawn_secure_connection
    let (result_tx, result_rx) = mpsc::channel(1); // 解构绑定变量
    drop(tokio::task::spawn_blocking(move || { // 调用 drop
        let (event_tx, event_rx) = mpsc::channel(4); // 解构绑定变量
        let result = SecureBridge::connect(rect, fps, event_tx).map(|bridge| SecureConnection { // 绑定变量 result
            bridge, // 传入或列举 bridge
            events: event_rx, // 字段/参数 events
        }); // 结束代码块
        let _ = result_tx.blocking_send(result); // 绑定变量 _
    })); // 执行语句
    result_rx // 执行语句
} // 结束代码块

async fn stream_loop( // 定义异步函数 stream_loop
    link: &mut HostLink, // 字段/参数 link
    state: &mut SharedState, // 字段/参数 state
    p2p_server: Option<SocketAddr>, // 字段/参数 p2p_server
    code: &str, // 字段/参数 code
    password: &str, // 字段/参数 password
    file_receive_dir: Option<PathBuf>, // 字段/参数 file_receive_dir
    file_share_dir: Option<PathBuf>, // 字段/参数 file_share_dir
    file_receive_quota_bytes: Option<u64>, // 字段/参数 file_receive_quota_bytes
    shared_capture: Arc<SharedCapture>, // 字段/参数 shared_capture
    gpu: Arc<crate::host::adaptive_video_service::GpuEncoders>, // 字段/参数 gpu
    initial_codec: Codec, // 字段/参数 initial_codec
    client_h264: bool, // 字段/参数 client_h264
    plain_video: bool, // 字段/参数 plain_video
    cursor_meta: bool, // 字段/参数 cursor_meta
    mut recorder: Option<Recorder>, // 执行语句
) -> Result<()> { // 执行语句
    // 桌面探测失败不得在会话仍处于 Winlogon 时重新启用普通输入注入。
    // Windows 上将未知状态视为已锁定，直到后续轮询证实并非安全桌面。
    #[cfg(windows)] // 条件编译属性
    let mut secure_active = crate::system::platform::secure_desktop_active().unwrap_or(true); // 声明可变变量 secure_active
    #[cfg(not(windows))] // 条件编译属性
    let mut secure_active = crate::system::platform::secure_desktop_active().unwrap_or(false); // 声明可变变量 secure_active
    if secure_active { // 条件判断
        if let Some(injector) = state.injector.as_mut() { // 模式匹配条件分支
            injector.set_enabled(false); // 执行语句
        } // 结束代码块
        let reason = if !state.secure_capture { // 绑定变量 reason
            "当前为只读观看，主控端正在处理安全桌面。" // 执行语句
        } else if state.secure_input { // 否则若满足条件
            "正在连接 Windows 安全桌面画面与键鼠通道…" // 执行语句
        } else { // 否则分支
            "正在连接 Windows 安全桌面画面通道…" // 执行语句
        }; // 结束代码块
        link.send_host(HostMessage::SecureDesktop { // 执行语句
            active: true, // 字段/参数 active
            interactive: false, // 字段/参数 interactive
            reason: reason.into(), // 字段/参数 reason
        }) // 结束代码块
        .await?; // 等待异步操作完成
    } // 结束代码块
    let (secure_tx, secure_rx) = watch::channel(secure_active); // 解构绑定变量
    let (capture_tx, mut capture_rx) = tokio::sync::mpsc::channel::<CaptureEvent>(1); // 解构绑定变量
    let (cursor_tx, mut cursor_rx) = tokio::sync::mpsc::channel::<CursorEvent>(32); // 解构绑定变量
    let (settings_tx, settings_rx) = watch::channel(state.quality.clone()); // 解构绑定变量
    let (nudge_tx, nudge_rx) = watch::channel(()); // 解构绑定变量
    let (force_tx, force_rx) = watch::channel(()); // 解构绑定变量
    let (codec_tx, codec_rx) = watch::channel(initial_codec); // 解构绑定变量
    let jpeg_requested = Arc::new(AtomicBool::new(false)); // 绑定变量 jpeg_requested
    let h264_in_flight = Arc::new(AtomicUsize::new(0)); // 绑定变量 h264_in_flight
    // 开启录屏时仍将光标合入像素，使保存的 MJPEG 与旧版会话一致，
    // 同时关闭独立光标元数据通道以避免出现双光标。
    let cursor_meta_active = cursor_meta && recorder.is_none(); // 绑定变量 cursor_meta_active
    let overlay_cursor = !cursor_meta_active; // 绑定变量 overlay_cursor
    let shapes = Arc::new(parking_lot::Mutex::new(HashMap::< // 绑定变量 shapes
        u64, // 传入或列举 u64
        crate::system::host_cursor::CursorShapeData, // 字段/参数 crate
    >::new())); // 执行语句
    let rendering_shapes: Arc<parking_lot::Mutex<HashSet<u64>>> = // 绑定变量 rendering_shapes
        Arc::new(parking_lot::Mutex::new(HashSet::new())); // 执行语句
    let mut adaptive = // 声明可变变量 adaptive
        crate::host::adaptive_video_service::AdaptiveVideo::new(Instant::now()); // 字段/参数 crate
    let capture_initial = state.target.monitor.id; // 绑定变量 capture_initial
    let (pending_tx, pending_rx) = mpsc::channel::<PendingEncode>(1); // 解构绑定变量
    let delivery_gate = Arc::new(Semaphore::new(VIDEO_QUEUE_DEPTH)); // 绑定变量 delivery_gate
    let encode_tx = capture_tx.clone(); // 绑定变量 encode_tx
    let capture_shapes = shapes.clone(); // 绑定变量 capture_shapes
    let capture_delivery_gate = delivery_gate.clone(); // 绑定变量 capture_delivery_gate
    let capture_in_flight = h264_in_flight.clone(); // 绑定变量 capture_in_flight
    let capture_shared = shared_capture.clone(); // 绑定变量 capture_shared
    let capture_task = tokio::task::spawn_blocking(move || { // 绑定变量 capture_task
        capture_stage( // 调用 capture_stage
            capture_initial, // 传入或列举 capture_initial
            capture_shared, // 传入或列举 capture_shared
            codec_rx, // 传入或列举 codec_rx
            settings_rx, // 传入或列举 settings_rx
            nudge_rx, // 传入或列举 nudge_rx
            force_rx, // 传入或列举 force_rx
            secure_rx, // 传入或列举 secure_rx
            capture_tx, // 传入或列举 capture_tx
            cursor_tx, // 传入或列举 cursor_tx
            pending_tx, // 传入或列举 pending_tx
            capture_delivery_gate, // 传入或列举 capture_delivery_gate
            overlay_cursor, // 传入或列举 overlay_cursor
            cursor_meta_active, // 传入或列举 cursor_meta_active
            capture_shapes, // 传入或列举 capture_shapes
            capture_in_flight, // 传入或列举 capture_in_flight
        ); // 执行语句
    }); // 结束代码块
    let encoder_codec = codec_tx.clone(); // 绑定变量 encoder_codec
    let encoder_gpu = gpu.clone(); // 绑定变量 encoder_gpu
    let encode_no_jpeg = jpeg_requested.clone(); // 绑定变量 encode_no_jpeg
    let encode_in_flight = h264_in_flight.clone(); // 绑定变量 encode_in_flight
    let encode_task = tokio::task::spawn_blocking(move || { // 绑定变量 encode_task
        encode_stage( // 调用 encode_stage
            pending_rx, // 传入或列举 pending_rx
            encode_tx, // 传入或列举 encode_tx
            &encoder_codec, // 执行语句
            &encoder_gpu, // 执行语句
            client_h264, // 传入或列举 client_h264
            &encode_no_jpeg, // 执行语句
            &encode_in_flight, // 执行语句
        ); // 执行语句
    }); // 结束代码块
    let mut seq = 0_u64; // 声明可变变量 seq
    let mut last_input_nudge: Option<Instant> = None; // 声明可变变量 last_input_nudge
    let mut last_capture_error: Option<Instant> = None; // 声明可变变量 last_capture_error
    // 对整帧重同步请求做限频，避免拥塞链路让采集/编码流水线以满采集帧率持续产出关键帧而活锁。
    let mut last_force_full: Option<Instant> = None; // 声明可变变量 last_force_full
    let mut pending_resync = false; // 声明可变变量 pending_resync
    let mut last_control = Instant::now(); // 声明可变变量 last_control
    let mut liveness = tokio::time::interval(CONTROL_HEARTBEAT_INTERVAL); // 声明可变变量 liveness
    liveness.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
    let mut lock_tick = tokio::time::interval(Duration::from_millis(100)); // 声明可变变量 lock_tick
    lock_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
    let mut inline_cursor_cache = crate::system::host_cursor::CursorGeometryCache::default(); // 声明可变变量 inline_cursor_cache
    let mut p2p = HostP2p::default(); // 声明可变变量 p2p
    let mut p2p_events: Option<mpsc::Receiver<P2pHostEvent>> = None; // 声明可变变量 p2p_events
    let mut p2p_watchdog = tokio::time::interval(Duration::from_secs(1)); // 声明可变变量 p2p_watchdog
    p2p_watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
    let mut clipboard = ClipboardBridge::start(state.allow_clipboard); // 声明可变变量 clipboard
    let mut clipboard_images = ClipboardImageAssembler::new(); // 声明可变变量 clipboard_images
    let mut incoming_upload: Option<IncomingTransfer> = None; // 声明可变变量 incoming_upload
    let mut offered_files: HashMap<u32, OutgoingFile> = HashMap::new(); // 声明可变变量 offered_files
    let mut active_download: Option<OutgoingFile> = None; // 声明可变变量 active_download
    let mut file_tick = tokio::time::interval(TRANSFER_TICK_INTERVAL); // 声明可变变量 file_tick
    file_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
    let mut secure_bridge: Option<SecureBridge> = None; // 声明可变变量 secure_bridge
    let mut secure_events: Option<mpsc::Receiver<SecureEvent>> = None; // 声明可变变量 secure_events
    let mut secure_connect: Option<mpsc::Receiver<Result<SecureConnection>>> = None; // 声明可变变量 secure_connect
    let mut secure_retry_at = Some(Instant::now()); // 声明可变变量 secure_retry_at
    let mut last_secure_frame: Option<Instant> = None; // 声明可变变量 last_secure_frame

    if let Some(share_dir) = file_share_dir.clone() { // 模式匹配条件分支
        let prepared = tokio::task::spawn_blocking(move || { // 绑定变量 prepared
            let paths = list_shared_files(&share_dir, 16).map_err(|err| err.to_string())?; // 绑定变量 paths
            let mut files = Vec::new(); // 声明可变变量 files
            for (index, path) in paths.into_iter().enumerate() { // 遍历循环
                let transfer_id = u32::try_from(index + 1).unwrap_or(u32::MAX); // 绑定变量 transfer_id
                match OutgoingFile::open(transfer_id, &path) { // 模式匹配分支
                    Ok(file) => files.push(file), // 返回成功结果
                    Err(err) => warn!(path = %path.display(), error = %err, "shared file skipped"), // 返回错误结果
                } // 结束代码块
            } // 结束代码块
            Ok::<_, String>(files) // 执行语句
        }) // 结束代码块
        .await; // 等待异步操作完成
        match prepared { // 模式匹配分支
            Ok(Ok(files)) => { // 返回成功结果
                for file in files { // 遍历循环
                    let offer = file.offer().clone(); // 绑定变量 offer
                    link.send_host(HostMessage::FileOffer { // 执行语句
                        transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                        name: offer.name.clone(), // 字段/参数 name
                        size: offer.size, // 字段/参数 size
                        sha256: offer.sha256.unwrap_or(FILE_DIGEST_PENDING), // 字段/参数 sha256
                    }) // 结束代码块
                    .await?; // 等待异步操作完成
                    offered_files.insert(offer.transfer_id, file); // 执行语句
                } // 结束代码块
                if !offered_files.is_empty() { // 条件判断
                    info!(count = offered_files.len(), "file offers announced"); // 记录运行日志
                } // 结束代码块
            } // 结束代码块
            Ok(Err(err)) => warn!(error = %err, "share directory scan failed"), // 返回成功结果
            Err(err) => warn!(error = %err, "share directory task failed"), // 返回错误结果
        } // 结束代码块
    } // 结束代码块

    if secure_active && state.secure_capture { // 条件判断
        let monitor = state.secure_target.monitor; // 绑定变量 monitor
        secure_connect = Some(spawn_secure_connection( // 赋值 secure_connect
            ScreenRect { // 构造或分支 ScreenRect
                left: monitor.x, // 字段/参数 left
                top: monitor.y, // 字段/参数 top
                width: monitor.width, // 字段/参数 width
                height: monitor.height, // 字段/参数 height
            }, // 结束代码块
            20, // 执行语句
        )); // 执行语句
    } // 结束代码块

    loop { // 持续循环
        tokio::select! { // 字段/参数 tokio
            _ = lock_tick.tick() => { // 匹配分支处理
                if !secure_active && pending_resync { // 条件判断
                    maybe_force_full(&force_tx, &mut last_force_full); // 调用 maybe_force_full
                } // 结束代码块
                let Some(active) = crate::system::platform::secure_desktop_active() else { // 绑定变量 Some
                    continue; // 跳过本轮继续循环
                }; // 结束代码块
                let now = Instant::now(); // 绑定变量 now
                if secure_bridge.is_some() // 条件判断
                    && last_secure_frame.is_some_and(|at| now.duration_since(at) > SECURE_FRAME_STALE) // 执行语句
                { // 开始代码块
                    warn!("Windows 安全桌面画面超时，关闭通道并重连"); // 记录运行日志
                    secure_bridge = None; // 赋值 secure_bridge
                    secure_events = None; // 赋值 secure_events
                    secure_connect = None; // 赋值 secure_connect
                    last_secure_frame = None; // 赋值 last_secure_frame
                    secure_retry_at = Some(now + Duration::from_secs(2)); // 赋值 secure_retry_at
                    let _ = link // 绑定变量 _
                        .send_host(HostMessage::SecureDesktop { // 调用方法 send_host
                            active: true, // 字段/参数 active
                            interactive: false, // 字段/参数 interactive
                            reason: "正在重新连接 Windows 安全桌面通道…".into(), // 字段/参数 reason
                        }) // 结束代码块
                        .await; // 等待异步操作完成
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                if active == secure_active { // 条件判断
                    if active // 条件判断
                        && state.secure_capture // 执行语句
                        && secure_bridge.is_none() // 执行语句
                        && secure_connect.is_none() // 执行语句
                        && secure_retry_at.is_none_or(|at| now >= at) // 执行语句
                    { // 开始代码块
                        let monitor = state.secure_target.monitor; // 绑定变量 monitor
                        secure_retry_at = None; // 赋值 secure_retry_at
                        secure_connect = Some(spawn_secure_connection( // 赋值 secure_connect
                            ScreenRect { // 构造或分支 ScreenRect
                                left: monitor.x, // 字段/参数 left
                                top: monitor.y, // 字段/参数 top
                                width: monitor.width, // 字段/参数 width
                                height: monitor.height, // 字段/参数 height
                            }, // 结束代码块
                            20, // 执行语句
                        )); // 执行语句
                    } // 结束代码块
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                secure_active = active; // 赋值 secure_active
                secure_tx.send_replace(active); // 执行语句
                if let Some(injector) = state.injector.as_mut() { // 模式匹配条件分支
                    injector.set_enabled(!active); // 执行语句
                } // 结束代码块
                secure_bridge = None; // 赋值 secure_bridge
                secure_events = None; // 赋值 secure_events
                secure_connect = None; // 赋值 secure_connect
                last_secure_frame = None; // 赋值 last_secure_frame
                if active { // 条件判断
                    let monitor = state.secure_target.monitor; // 绑定变量 monitor
                    let reason = if !state.secure_capture { // 绑定变量 reason
                        "当前为只读观看，主控端正在处理安全桌面。" // 执行语句
                    } else if state.secure_input { // 否则若满足条件
                        "正在切换至 Windows 安全桌面画面与键鼠通道…" // 执行语句
                    } else { // 否则分支
                        "正在切换至 Windows 安全桌面画面通道…" // 执行语句
                    }; // 结束代码块
                    link.send_host(HostMessage::SecureDesktop { // 执行语句
                        active: true, // 字段/参数 active
                        interactive: false, // 字段/参数 interactive
                        reason: reason.into(), // 字段/参数 reason
                    }) // 结束代码块
                    .await?; // 等待异步操作完成
                    if state.secure_capture { // 条件判断
                        secure_retry_at = None; // 赋值 secure_retry_at
                        secure_connect = Some(spawn_secure_connection( // 赋值 secure_connect
                            ScreenRect { // 构造或分支 ScreenRect
                                left: monitor.x, // 字段/参数 left
                                top: monitor.y, // 字段/参数 top
                                width: monitor.width, // 字段/参数 width
                                height: monitor.height, // 字段/参数 height
                            }, // 结束代码块
                            20, // 执行语句
                        )); // 执行语句
                    } else { // 否则分支
                        secure_retry_at = None; // 赋值 secure_retry_at
                    } // 结束代码块
                } else { // 否则分支
                    secure_retry_at = None; // 赋值 secure_retry_at
                    shared_capture.clear(); // 执行语句
                    link.send_host(HostMessage::SecureDesktop { // 执行语句
                        active: false, // 字段/参数 active
                        interactive: false, // 字段/参数 interactive
                        reason: String::new(), // 字段/参数 reason
                    }) // 结束代码块
                    .await?; // 等待异步操作完成
                    let _ = force_tx.send_replace(()); // 绑定变量 _
                    last_force_full = Some(Instant::now()); // 赋值 last_force_full
                } // 结束代码块
            } // 结束代码块
            connection = async { // 赋值 connection
                match secure_connect.as_mut() { // 模式匹配分支
                    Some(receiver) => { // 构造有值选项
                        tokio::time::timeout(Duration::from_secs(25), receiver.recv()) // 字段/参数 tokio
                            .await // 等待异步操作完成
                            .ok() // 调用方法 ok
                            .flatten() // 调用方法 flatten
                    } // 结束代码块
                    None => std::future::pending().await, // 匹配分支处理
                } // 结束代码块
            } => { // 匹配分支处理
                secure_connect = None; // 赋值 secure_connect
                if !secure_active { // 条件判断
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                let Some(result) = connection else { // 绑定变量 Some
                    secure_retry_at = Some(Instant::now() + Duration::from_secs(2)); // 赋值 secure_retry_at
                    continue; // 跳过本轮继续循环
                }; // 结束代码块
                match result { // 模式匹配分支
                    Ok(connection) => { // 返回成功结果
                        if !secure_active || !state.secure_capture { // 条件判断
                            secure_retry_at = Some(Instant::now() + Duration::from_secs(2)); // 赋值 secure_retry_at
                            continue; // 跳过本轮继续循环
                        } // 结束代码块
                        info!("Windows 安全桌面采集与输入通道已就绪"); // 记录运行日志
                        secure_bridge = Some(connection.bridge); // 赋值 secure_bridge
                        secure_events = Some(connection.events); // 赋值 secure_events
                        last_secure_frame = Some(Instant::now()); // 赋值 last_secure_frame
                        secure_retry_at = None; // 赋值 secure_retry_at
                        link.send_host(HostMessage::SecureDesktop { // 执行语句
                            active: true, // 字段/参数 active
                            interactive: state.secure_input, // 字段/参数 interactive
                            reason: if state.secure_input { // 字段/参数 reason
                                "Windows 安全桌面已就绪，画面与键鼠可正常操作。".into() // 执行语句
                            } else { // 否则分支
                                "Windows 安全桌面画面已就绪（只读模式）。".into() // 执行语句
                            }, // 结束代码块
                        }) // 结束代码块
                        .await?; // 等待异步操作完成
                    } // 结束代码块
                    Err(error) => { // 返回错误结果
                        warn!(%error, "Windows 安全桌面通道建立失败"); // 记录运行日志
                        last_secure_frame = None; // 赋值 last_secure_frame
                        secure_retry_at = Some(Instant::now() + Duration::from_secs(2)); // 赋值 secure_retry_at
                        let reason = format!("安全桌面服务通道不可用：{error}"); // 绑定变量 reason
                        let _ = link // 绑定变量 _
                            .send_host(HostMessage::SecureDesktop { // 调用方法 send_host
                                active: true, // 字段/参数 active
                                interactive: false, // 字段/参数 interactive
                                reason, // 传入或列举 reason
                            }) // 结束代码块
                            .await; // 等待异步操作完成
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            event = async { // 赋值 event
                match secure_events.as_mut() { // 模式匹配分支
                    Some(receiver) => receiver.recv().await, // 构造有值选项
                    None => std::future::pending().await, // 匹配分支处理
                } // 结束代码块
            } => { // 匹配分支处理
                let Some(event) = event else { // 绑定变量 Some
                    secure_events = None; // 赋值 secure_events
                    secure_bridge = None; // 赋值 secure_bridge
                    last_secure_frame = None; // 赋值 last_secure_frame
                    secure_retry_at = Some(Instant::now() + Duration::from_secs(2)); // 赋值 secure_retry_at
                    if secure_active && crate::system::platform::secure_desktop_active() != Some(false) { // 条件判断
                        let _ = link // 绑定变量 _
                            .send_host(HostMessage::SecureDesktop { // 调用方法 send_host
                                active: true, // 字段/参数 active
                                interactive: false, // 字段/参数 interactive
                                reason: "正在重新连接 Windows 安全桌面画面通道…".into(), // 字段/参数 reason
                            }) // 结束代码块
                            .await; // 等待异步操作完成
                    } // 结束代码块
                    continue; // 跳过本轮继续循环
                }; // 结束代码块
                if !secure_active || secure_bridge.is_none() { // 条件判断
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                match event { // 模式匹配分支
                    SecureEvent::Frame { // 执行语句
                        timestamp_ms, // 传入或列举 timestamp_ms
                        width, // 传入或列举 width
                        height, // 传入或列举 height
                        jpeg, // 传入或列举 jpeg
                    } => { // 匹配分支处理
                        let mut latest_frame = (timestamp_ms, width, height, jpeg); // 声明可变变量 latest_frame
                        let mut deferred_error: Option<String> = None; // 声明可变变量 deferred_error
                        if let Some(receiver) = secure_events.as_mut() { // 模式匹配条件分支
                            while let Ok(next) = receiver.try_recv() { // 模式匹配循环
                                match next { // 模式匹配分支
                                    SecureEvent::Frame { // 执行语句
                                        timestamp_ms, // 传入或列举 timestamp_ms
                                        width, // 传入或列举 width
                                        height, // 传入或列举 height
                                        jpeg, // 传入或列举 jpeg
                                    } => { // 匹配分支处理
                                        latest_frame = (timestamp_ms, width, height, jpeg); // 赋值 latest_frame
                                    } // 结束代码块
                                    SecureEvent::Cursor { x, y, visible } => { // 匹配分支处理
                                        if cursor_meta_active { // 条件判断
                                            let _ = link.queue_cursor(vec![HostMessage::CursorPos { // 绑定变量 _
                                                monitor_id: state.secure_target.monitor.id, // 字段/参数 monitor_id
                                                x, // 传入或列举 x
                                                y, // 传入或列举 y
                                                visible, // 传入或列举 visible
                                                hash: 0, // 字段/参数 hash
                                            }]); // 执行语句
                                        } // 结束代码块
                                    } // 结束代码块
                                    SecureEvent::Error(error) => { // 匹配分支处理
                                        deferred_error = Some(error); // 赋值 deferred_error
                                        break; // 跳出循环
                                    } // 结束代码块
                                } // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                        last_secure_frame = Some(Instant::now()); // 赋值 last_secure_frame
                        let (timestamp_ms, width, height, jpeg) = latest_frame; // 解构绑定变量
                        let next_seq = seq.wrapping_add(1); // 绑定变量 next_seq
                        let frame = CapturedFrame { // 绑定变量 frame
                            monitor_id: state.secure_target.monitor.id, // 字段/参数 monitor_id
                            timestamp_ms, // 传入或列举 timestamp_ms
                            width, // 传入或列举 width
                            height, // 传入或列举 height
                            data: Arc::new(jpeg), // 字段/参数 data
                            codec: Codec::Jpeg, // 字段/参数 codec
                            capture_ms: 0, // 字段/参数 capture_ms
                            encode_ms: 0, // 字段/参数 encode_ms
                            produce_probe: false, // 字段/参数 produce_probe
                            rect: None, // 字段/参数 rect
                            delivery_permit: None, // 字段/参数 delivery_permit
                            sensitive: true, // 字段/参数 sensitive
                            is_keyframe: true, // 字段/参数 is_keyframe
                        }; // 结束代码块
                        let replaced = // 绑定变量 replaced
                            send_frame(link, &force_tx, &mut p2p, next_seq, frame, plain_video) // 调用 send_frame
                                .await?; // 等待异步操作完成
                        if !replaced { // 条件判断
                            seq = next_seq; // 赋值 seq
                        } // 结束代码块
                        if let Some(error) = deferred_error { // 模式匹配条件分支
                            warn!(%error, "Windows 安全桌面画面通道失败"); // 记录运行日志
                            secure_events = None; // 赋值 secure_events
                            secure_bridge = None; // 赋值 secure_bridge
                            last_secure_frame = None; // 赋值 last_secure_frame
                            secure_retry_at = Some(Instant::now() + Duration::from_secs(2)); // 赋值 secure_retry_at
                            let _ = link // 绑定变量 _
                                .send_host(HostMessage::SecureDesktop { // 调用方法 send_host
                                    active: true, // 字段/参数 active
                                    interactive: false, // 字段/参数 interactive
                                    reason: format!("安全桌面画面通道失败：{error}"), // 字段/参数 reason
                                }) // 结束代码块
                                .await; // 等待异步操作完成
                        } // 结束代码块
                    } // 结束代码块
                    SecureEvent::Cursor { x, y, visible } => { // 匹配分支处理
                        if cursor_meta_active { // 条件判断
                            let _ = link.queue_cursor(vec![HostMessage::CursorPos { // 绑定变量 _
                                monitor_id: state.secure_target.monitor.id, // 字段/参数 monitor_id
                                x, // 传入或列举 x
                                y, // 传入或列举 y
                                visible, // 传入或列举 visible
                                hash: 0, // 字段/参数 hash
                            }]); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    SecureEvent::Error(error) => { // 匹配分支处理
                        warn!(%error, "Windows 安全桌面画面通道失败"); // 记录运行日志
                        secure_events = None; // 赋值 secure_events
                        secure_bridge = None; // 赋值 secure_bridge
                        last_secure_frame = None; // 赋值 last_secure_frame
                        secure_retry_at = Some(Instant::now() + Duration::from_secs(2)); // 赋值 secure_retry_at
                        let _ = link // 绑定变量 _
                            .send_host(HostMessage::SecureDesktop { // 调用方法 send_host
                                active: true, // 字段/参数 active
                                interactive: false, // 字段/参数 interactive
                                reason: format!("安全桌面画面通道失败：{error}"), // 字段/参数 reason
                            }) // 结束代码块
                            .await; // 等待异步操作完成
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            capture = capture_rx.recv() => { // 匹配分支处理
                match capture { // 模式匹配分支
                    Some(_) if secure_active => continue, // 构造有值选项
                    Some(CaptureEvent::Frame(frame)) => { // 构造有值选项
                        if frame.monitor_id != state.target.monitor.id { // 条件判断
                            continue; // 跳过本轮继续循环
                        } // 结束代码块
                        let frame_rect = frame.rect; // 绑定变量 frame_rect
                        let frame_is_full_keyframe = frame.rect.is_none() && frame.is_keyframe; // 绑定变量 frame_is_full_keyframe
                        let capture_ms = frame.capture_ms; // 绑定变量 capture_ms
                        let encode_ms = frame.encode_ms; // 绑定变量 encode_ms
                        let produce_probe = frame.produce_probe; // 绑定变量 produce_probe
                        if let Some(recorder) = recorder.as_mut() { // 模式匹配条件分支
                            recorder.push( // 执行语句
                                frame.codec, // 执行语句
                                frame.width, // 执行语句
                                frame.height, // 执行语句
                                &frame.data, // 执行语句
                                frame.rect, // 执行语句
                                frame.timestamp_ms, // 执行语句
                            ); // 执行语句
                        } // 结束代码块
                        let next_seq = seq.wrapping_add(1); // 绑定变量 next_seq
                        let replaced = // 绑定变量 replaced
                            send_frame(link, &force_tx, &mut p2p, next_seq, frame, plain_video) // 调用 send_frame
                                .await?; // 等待异步操作完成
                        if !replaced { // 条件判断
                            seq = next_seq; // 赋值 seq
                            if let Some(rect) = frame_rect { // 模式匹配条件分支
                                debug!( // 记录运行日志
                                    seq, // 传入或列举 seq
                                    x = rect.x, // 赋值 x
                                    y = rect.y, // 赋值 y
                                    width = rect.width, // 赋值 width
                                    height = rect.height, // 赋值 height
                                    "partial region frame sent" // 执行语句
                                ); // 执行语句
                            } // 结束代码块
                        } // 结束代码块
                        if update_resync_state(&mut pending_resync, replaced, frame_is_full_keyframe) // 条件判断
                        { // 开始代码块
                            // 无论是局部补丁、JPEG 整帧还是 H.264 帧被发送队列丢弃，
                            // capture_stage 的 prev_raw 均已推进；必须要求重发关键帧，
                            // 否则桌面转入静止后控制端会永久停在旧画面。
                            maybe_force_full(&force_tx, &mut last_force_full); // 调用 maybe_force_full
                        } // 结束代码块
                        let now = Instant::now(); // 绑定变量 now
                        let current_fps = // 绑定变量 current_fps
                            u32::from(effective_quality(&state.quality, &adaptive).target_fps.max(1)); // 字段/参数 u32
                        let slow_delivery = link.delivery_stats.lock().take_slow(now, current_fps); // 绑定变量 slow_delivery
                        let frame_budget_ms = 1000_u64 / u64::from(current_fps); // 绑定变量 frame_budget_ms
                        let produce_ms = capture_ms.saturating_add(encode_ms); // 绑定变量 produce_ms
                        let slow_encode = // 绑定变量 slow_encode
                            produce_probe && produce_ms >= frame_budget_ms.saturating_mul(85) / 100; // 执行语句
                        let fast_encode = produce_probe // 绑定变量 fast_encode
                            && !replaced // 执行语句
                            && !slow_delivery // 执行语句
                            && produce_ms <= frame_budget_ms.saturating_mul(55) / 100; // 执行语句
                        if !produce_probe { // 条件判断
                            adaptive.note_resync(); // 执行语句
                        } // 结束代码块
                        let mut changed = // 声明可变变量 changed
                            adaptive.observe_pressure(replaced, slow_encode, slow_delivery, now); // 执行语句
                        if !changed && !replaced && !slow_encode && !slow_delivery { // 条件判断
                            changed |= adaptive.recover(fast_encode, now); // 执行语句
                        } // 结束代码块
                        if changed { // 条件判断
                            let next_quality = effective_quality(&state.quality, &adaptive); // 绑定变量 next_quality
                            debug!( // 记录运行日志
                                max_width = next_quality.max_width, // 赋值 max_width
                                quality = next_quality.quality, // 赋值 quality
                                target_fps = next_quality.target_fps, // 赋值 target_fps
                                replaced, // 传入或列举 replaced
                                slow_encode, // 传入或列举 slow_encode
                                slow_delivery, // 传入或列举 slow_delivery
                                produce_ms, // 传入或列举 produce_ms
                                "adaptive video profile updated" // 执行语句
                            ); // 执行语句
                            settings_tx.send_if_modified(|current| { // 执行语句
                                let diff = *current != next_quality; // 绑定变量 diff
                                *current = next_quality; // 赋值 *current
                                diff // 执行语句
                            }); // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    Some(CaptureEvent::Error(err)) => { // 构造有值选项
                        // 采集/编码阶段可能已在未投递帧的情况下推进了差分基线；
                        // 从完整基线重建下一帧，避免后续局部补丁应用到控制端未见过的画布上。
                        let _ = force_tx.send_replace(()); // 绑定变量 _
                        if last_capture_error // 条件判断
                            .map(|at| at.elapsed() > Duration::from_secs(3)) // 映射转换值
                            .unwrap_or(true) // 调用方法 unwrap_or
                        { // 开始代码块
                            warn!(error = %err, "screen capture failed"); // 记录运行日志
                            last_capture_error = Some(Instant::now()); // 赋值 last_capture_error
                            let _ = link // 绑定变量 _
                                .send_host(HostMessage::Notice { // 调用方法 send_host
                                    level: aurora_proto::proto::NoticeLevel::Warning, // 字段/参数 level
                                    text: "屏幕采集暂时失败，正在重试".into(), // 字段/参数 text
                                }) // 结束代码块
                            .await; // 等待异步操作完成
                        } // 结束代码块
                    } // 结束代码块
                    None => { // 匹配分支处理
                        capture_task.abort(); // 执行语句
                        encode_task.abort(); // 执行语句
                        return Err(anyhow!("屏幕采集线程已退出")); // 返回结果
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            cursor_event = cursor_rx.recv(), if cursor_meta_active => { // 匹配分支处理
                match cursor_event { // 模式匹配分支
                    Some(CursorEvent::Pos(cursor)) => { // 构造有值选项
                        let replacement = link.queue_cursor(vec![HostMessage::CursorPos { // 绑定变量 replacement
                            monitor_id: cursor.monitor_id, // 字段/参数 monitor_id
                            x: cursor.x, // 字段/参数 x
                            y: cursor.y, // 字段/参数 y
                            visible: cursor.visible, // 字段/参数 visible
                            hash: cursor.hash, // 字段/参数 hash
                        }])?; // 错误向上传播
                        debug!(replaced = replacement, "cursor position queued"); // 记录运行日志
                    } // 结束代码块
                    Some(CursorEvent::Shape(shape)) => { // 构造有值选项
                        let _ = link // 绑定变量 _
                            .send_host(HostMessage::CursorShape { // 调用方法 send_host
                                hash: shape.hash, // 字段/参数 hash
                                width: shape.width, // 字段/参数 width
                                height: shape.height, // 字段/参数 height
                                hotspot_x: shape.hotspot_x, // 字段/参数 hotspot_x
                                hotspot_y: shape.hotspot_y, // 字段/参数 hotspot_y
                                png: shape.png, // 字段/参数 png
                            }) // 结束代码块
                            .await; // 等待异步操作完成
                    } // 结束代码块
                    None => {} // 匹配分支处理
                } // 结束代码块
            } // 结束代码块
            message = link.recv_control() => { // 匹配分支处理
                let message = message?; // 绑定变量 message
                last_control = Instant::now(); // 赋值 last_control
                match message { // 模式匹配分支
                    ControlMessage::P2pRequest { client_token } => { // 匹配分支处理
                        if p2p.attempted { // 条件判断
                            let _ = link // 绑定变量 _
                                .send_host(HostMessage::P2pReject { // 调用方法 send_host
                                    reason: "本次会话已尝试过 P2P".into(), // 字段/参数 reason
                                }) // 结束代码块
                            .await; // 等待异步操作完成
                        } else if let Some(server) = p2p_server { // 否则若满足条件
                            p2p.attempted = true; // 赋值 p2p.attempted
                            let mut host_token = [0_u8; 32]; // 声明可变变量 host_token
                            rand::thread_rng().fill(&mut host_token); // 字段/参数 rand
                            let session_id = // 绑定变量 session_id
                                derive_p2p_session_id(code, &client_token, &host_token)?; // 调用 derive_p2p_session_id
                            let generation = p2p.generation.saturating_add(1).max(1); // 绑定变量 generation
                            link.send_host(HostMessage::P2pAccept { // 执行语句
                                    generation, // 传入或列举 generation
                                    host_token, // 传入或列举 host_token
                                }) // 结束代码块
                            .await?; // 等待异步操作完成
                            let (frame_tx, frame_rx) = mpsc::channel(VIDEO_QUEUE_DEPTH); // 解构绑定变量
                            let (event_tx, event_rx) = mpsc::channel(16); // 解构绑定变量
                            let task = spawn_p2p_host( // 绑定变量 task
                                server, // 传入或列举 server
                                code.to_string(), // 执行语句
                                password.to_string(), // 执行语句
                                session_id, // 传入或列举 session_id
                                generation, // 传入或列举 generation
                                plain_video, // 传入或列举 plain_video
                                frame_rx, // 传入或列举 frame_rx
                                event_tx, // 传入或列举 event_tx
                                link.delivery_stats.clone(), // 执行语句
                            ); // 执行语句
                            p2p.sender = Some(P2pSender { // 赋值 p2p.sender
                                tx: frame_tx, // 字段/参数 tx
                                task, // 传入或列举 task
                            }); // 结束代码块
                            p2p_events = Some(event_rx); // 赋值 p2p_events
                            p2p.last_ack = None; // 赋值 p2p.last_ack
                            info!(generation, "P2P setup started"); // 记录运行日志
                        } else { // 否则分支
                            p2p.attempted = true; // 赋值 p2p.attempted
                            link.send_host(HostMessage::P2pReject { // 执行语句
                                    reason: "被控端未配置 P2P 服务".into(), // 字段/参数 reason
                                }) // 结束代码块
                            .await?; // 等待异步操作完成
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::P2pAck { generation, .. } => { // 匹配分支处理
                        if p2p.active && generation == p2p.generation { // 条件判断
                            p2p.last_ack = Some(Instant::now()); // 赋值 p2p.last_ack
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::SetVideoCodec(Codec::Jpeg) => { // 匹配分支处理
                        jpeg_requested.store(true, Ordering::Relaxed); // 执行语句
                        codec_tx.send_if_modified(|codec| { // 执行语句
                            let changed = *codec != Codec::Jpeg; // 绑定变量 changed
                            *codec = Codec::Jpeg; // 赋值 *codec
                            changed // 执行语句
                        }); // 结束代码块
                    } // 结束代码块
                    ControlMessage::SetVideoCodec(Codec::H264) => { // 匹配分支处理
                        // 会话中途升级请求：握手协商之外再补一条恢复路径。
                        if client_h264 && gpu.available() { // 条件判断
                            jpeg_requested.store(false, Ordering::Relaxed); // 执行语句
                            codec_tx.send_if_modified(|codec| { // 执行语句
                                let changed = *codec != Codec::H264; // 绑定变量 changed
                                *codec = Codec::H264; // 赋值 *codec
                                changed // 执行语句
                            }); // 结束代码块
                        } else { // 否则分支
                            let _ = link // 绑定变量 _
                                .send_host(HostMessage::Notice { // 调用方法 send_host
                                    level: aurora_proto::proto::NoticeLevel::Info, // 字段/参数 level
                                    text: "被控端未配置 FFmpeg，无法启用 H.264 硬件编码".into(), // 字段/参数 text
                                }) // 结束代码块
                                .await; // 等待异步操作完成
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::RequestKeyframe => { // 匹配分支处理
                        let _ = force_tx.send_replace(()); // 绑定变量 _
                    } // 结束代码块
                    ControlMessage::RequestCursorShape { hash } => { // 匹配分支处理
                        if hash == 0 { // 条件判断
                            continue; // 跳过本轮继续循环
                        } // 结束代码块
                        let cached = shapes.lock().get(&hash).cloned(); // 绑定变量 cached
                        if let Some(shape) = cached { // 模式匹配条件分支
                            let _ = link // 绑定变量 _
                                .send_host(HostMessage::CursorShape { // 调用方法 send_host
                                    hash: shape.hash, // 字段/参数 hash
                                    width: shape.width, // 字段/参数 width
                                    height: shape.height, // 字段/参数 height
                                    hotspot_x: shape.hotspot_x, // 字段/参数 hotspot_x
                                    hotspot_y: shape.hotspot_y, // 字段/参数 hotspot_y
                                    png: shape.png, // 字段/参数 png
                                }) // 结束代码块
                                .await; // 等待异步操作完成
                        } else { // 否则分支
                            // 形状尚未渲染：强制触发一轮采集，让采集阶段采样并渲染该光标。
                            let _ = force_tx.send_replace(()); // 绑定变量 _
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::SetQuality(update) => { // 匹配分支处理
                        apply_quality(state, update); // 调用 apply_quality
                        let quality = effective_quality(&state.quality, &adaptive); // 绑定变量 quality
                        settings_tx.send_if_modified(|current| { // 执行语句
                            let changed = *current != quality; // 绑定变量 changed
                            *current = quality; // 赋值 *current
                            changed // 执行语句
                        }); // 结束代码块
                    } // 结束代码块
                    ControlMessage::PointerMove { monitor_id, x, y } => { // 匹配分支处理
                        let target = if secure_active { // 绑定变量 target
                            Some(&state.secure_target) // 构造有值选项
                        } else { // 否则分支
                            state // 执行语句
                                .targets // 调用方法 targets
                                .iter() // 调用方法 iter
                                .find(|target| target.monitor.id == monitor_id) // 调用方法 find
                        }; // 结束代码块
                        if !x.is_finite() || !y.is_finite() { // 条件判断
                            warn!(monitor_id, "pointer rejected: non-finite coordinate"); // 记录运行日志
                        } else if let Some(target) = target { // 否则若满足条件
                            let (px, py) = map_to_screen(&target.monitor, 0, 0, x, y); // 解构绑定变量
                            if secure_active { // 条件判断
                                if state.secure_input { // 条件判断
                                    if let Some(bridge) = secure_bridge.as_ref() { // 模式匹配条件分支
                                        if bridge.pointer(px, py) { // 条件判断
                                            debug!( // 记录运行日志
                                                monitor_id, // 传入或列举 monitor_id
                                                x, // 传入或列举 x
                                                y, // 传入或列举 y
                                                px, // 传入或列举 px
                                                py, // 传入或列举 py
                                                "secure pointer injected" // 执行语句
                                            ); // 执行语句
                                        } else { // 否则分支
                                            warn!("安全桌面指针通道已关闭"); // 记录运行日志
                                        } // 结束代码块
                                    } else { // 否则分支
                                        debug!("secure pointer ignored: helper not ready"); // 记录运行日志
                                    } // 结束代码块
                                } // 结束代码块
                            } else if let Some(injector) = state.injector.as_mut() { // 否则若满足条件
                                let result = if injector.is_direct_pointer() { // 绑定变量 result
                                    injector.pointer(px, py) // 执行语句
                                } else { // 否则分支
                                    tokio::task::block_in_place(|| injector.pointer(px, py)) // 字段/参数 tokio
                                }; // 结束代码块
                                if let Err(err) = result { // 模式匹配条件分支
                                    warn!(error = %err, "pointer injection failed"); // 记录运行日志
                                } else { // 否则分支
                                    debug!(monitor_id, x, y, px, py, "pointer injected"); // 记录运行日志
                                    if cursor_meta_active { // 条件判断
                                        if let Some(cursor) = crate::system::host_cursor::sample( // 模式匹配条件分支
                                            target.monitor.x, // 执行语句
                                            target.monitor.y, // 执行语句
                                            &mut inline_cursor_cache, // 执行语句
                                        ) { // 执行语句
                                            let hash = cursor.hash(); // 绑定变量 hash
                                            if hash != 0 // 条件判断
                                                && !shapes.lock().contains_key(&hash) // 执行语句
                                                && rendering_shapes.lock().insert(hash) // 执行语句
                                            { // 开始代码块
                                                let shapes = shapes.clone(); // 绑定变量 shapes
                                                let rendering_shapes = rendering_shapes.clone(); // 绑定变量 rendering_shapes
                                                let control_tx = link.control_tx.clone(); // 绑定变量 control_tx
                                                tokio::task::spawn_blocking(move || { // 字段/参数 tokio
                                                    if let Some(shape) = // 模式匹配条件分支
                                                        crate::system::host_cursor::render(&cursor) // 字段/参数 crate
                                                    { // 开始代码块
                                                        shapes // 执行语句
                                                            .lock() // 调用方法 lock
                                                            .insert(shape.hash, shape.clone()); // 插入键值元素
                                                        let _ = control_tx.try_send( // 绑定变量 _
                                                            HostOutbound::Message( // 执行语句
                                                                HostMessage::CursorShape { // 执行语句
                                                                    hash: shape.hash, // 字段/参数 hash
                                                                    width: shape.width, // 字段/参数 width
                                                                    height: shape.height, // 字段/参数 height
                                                                    hotspot_x: shape.hotspot_x, // 字段/参数 hotspot_x
                                                                    hotspot_y: shape.hotspot_y, // 字段/参数 hotspot_y
                                                                    png: shape.png, // 字段/参数 png
                                                                }, // 结束代码块
                                                            ), // 结束代码块
                                                        ); // 执行语句
                                                    } // 结束代码块
                                                    rendering_shapes.lock().remove(&hash); // 执行语句
                                                }); // 结束代码块
                                            } // 结束代码块
                                            let _ = link.queue_cursor(vec![HostMessage::CursorPos { // 绑定变量 _
                                                monitor_id: target.monitor.id, // 字段/参数 monitor_id
                                                x: cursor.x, // 字段/参数 x
                                                y: cursor.y, // 字段/参数 y
                                                visible: cursor.visible, // 字段/参数 visible
                                                hash, // 传入或列举 hash
                                            }]); // 执行语句
                                        } // 结束代码块
                                    } // 结束代码块
                                    nudge_capture(&nudge_tx, &mut last_input_nudge); // 调用 nudge_capture
                                } // 结束代码块
                            } else { // 否则分支
                                debug!("pointer ignored: input disabled"); // 记录运行日志
                            } // 结束代码块
                        } else { // 否则分支
                            warn!(monitor_id, "pointer rejected: unknown monitor"); // 记录运行日志
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::MouseButton { button, action } => { // 匹配分支处理
                        if secure_active { // 条件判断
                            if state.secure_input { // 条件判断
                                if let Some(bridge) = secure_bridge.as_ref() { // 模式匹配条件分支
                                    if bridge.button(button, action) { // 条件判断
                                        info!(?button, ?action, "secure mouse button injected"); // 记录运行日志
                                    } else { // 否则分支
                                        warn!("安全桌面鼠标通道已关闭"); // 记录运行日志
                                    } // 结束代码块
                                } // 结束代码块
                            } // 结束代码块
                        } else if let Some(injector) = state.injector.as_mut() { // 否则若满足条件
                            let result = tokio::task::block_in_place(|| injector.button(button, action)); // 绑定变量 result
                            if let Err(err) = result { // 模式匹配条件分支
                                warn!(error = %err, "button injection failed"); // 记录运行日志
                            } else { // 否则分支
                                info!(?button, ?action, "mouse button injected"); // 记录运行日志
                                nudge_capture(&nudge_tx, &mut last_input_nudge); // 调用 nudge_capture
                            } // 结束代码块
                        } else { // 否则分支
                            debug!("mouse button ignored: input disabled"); // 记录运行日志
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::Wheel { horizontal, vertical } => { // 匹配分支处理
                        if secure_active { // 条件判断
                            if state.secure_input { // 条件判断
                                if let Some(bridge) = secure_bridge.as_ref() { // 模式匹配条件分支
                                    if bridge.wheel(horizontal, vertical) { // 条件判断
                                        info!(horizontal, vertical, "secure wheel injected"); // 记录运行日志
                                    } else { // 否则分支
                                        warn!("安全桌面滚轮通道已关闭"); // 记录运行日志
                                    } // 结束代码块
                                } // 结束代码块
                            } // 结束代码块
                        } else if let Some(injector) = state.injector.as_mut() { // 否则若满足条件
                            let result = tokio::task::block_in_place(|| injector.wheel(horizontal, vertical)); // 绑定变量 result
                            if let Err(err) = result { // 模式匹配条件分支
                                warn!(error = %err, "wheel injection failed"); // 记录运行日志
                            } else { // 否则分支
                                info!(horizontal, vertical, "wheel injected"); // 记录运行日志
                                nudge_capture(&nudge_tx, &mut last_input_nudge); // 调用 nudge_capture
                            } // 结束代码块
                        } else { // 否则分支
                            debug!("wheel ignored: input disabled"); // 记录运行日志
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::Key(event) => { // 匹配分支处理
                        if secure_active { // 条件判断
                            if state.secure_input { // 条件判断
                                if let Some(bridge) = secure_bridge.as_ref() { // 模式匹配条件分支
                                    if bridge.key(&event) { // 条件判断
                                        let (kind, chars) = key_event_log_fields(&event); // 解构绑定变量
                                        info!(kind, chars, "secure key injected"); // 记录运行日志
                                    } else { // 否则分支
                                        warn!("安全桌面键盘通道已关闭"); // 记录运行日志
                                    } // 结束代码块
                                } // 结束代码块
                            } // 结束代码块
                        } else if let Some(injector) = state.injector.as_mut() { // 否则若满足条件
                            let result = tokio::task::block_in_place(|| injector.key(&event)); // 绑定变量 result
                            if let Err(err) = result { // 模式匹配条件分支
                                warn!(error = %err, "key injection failed"); // 记录运行日志
                            } else { // 否则分支
                                let (kind, chars) = key_event_log_fields(&event); // 解构绑定变量
                                info!(kind, chars, "key injected"); // 记录运行日志
                                nudge_capture(&nudge_tx, &mut last_input_nudge); // 调用 nudge_capture
                            } // 结束代码块
                        } else { // 否则分支
                            debug!("key ignored: input disabled"); // 记录运行日志
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::ClipboardText { text } => { // 匹配分支处理
                        if state.allow_clipboard && text.len() <= MAX_TEXT_CLIPBOARD { // 条件判断
                            clipboard.set_text(text); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::ClipboardImage { // 执行语句
                        width, // 传入或列举 width
                        height, // 传入或列举 height
                        total_len, // 传入或列举 total_len
                        offset, // 传入或列举 offset
                        data, // 传入或列举 data
                    } => { // 匹配分支处理
                        if state.allow_clipboard { // 条件判断
                            match clipboard_images.push( // 模式匹配分支
                                width, // 传入或列举 width
                                height, // 传入或列举 height
                                total_len, // 传入或列举 total_len
                                offset, // 传入或列举 offset
                                data, // 传入或列举 data
                                aurora_proto::proto::now_ms(), // 字段/参数 aurora_proto
                            ) { // 执行语句
                                Ok(Some(image)) => clipboard.set_image(ClipboardImage { // 返回成功结果
                                    width: image.width, // 字段/参数 width
                                    height: image.height, // 字段/参数 height
                                    png: image.png, // 字段/参数 png
                                }), // 执行语句
                                Ok(None) => {} // 返回成功结果
                                Err(error) => { // 返回错误结果
                                    warn!(%error, "clipboard image chunk rejected"); // 记录运行日志
                                    clipboard_images.clear(); // 执行语句
                                } // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::FileOffer { // 执行语句
                        transfer_id, // 传入或列举 transfer_id
                        name, // 传入或列举 name
                        size, // 传入或列举 size
                        sha256, // 传入或列举 sha256
                    } => { // 匹配分支处理
                        if incoming_upload.is_some() { // 条件判断
                            let _ = link // 绑定变量 _
                                .send_host(HostMessage::FileCancel { transfer_id }) // 调用方法 send_host
                            .await; // 等待异步操作完成
                            let _ = link // 绑定变量 _
                                .send_host(HostMessage::Notice { // 调用方法 send_host
                                    level: aurora_proto::proto::NoticeLevel::Warning, // 字段/参数 level
                                    text: "已有文件上传任务，请等待完成".into(), // 字段/参数 text
                                }) // 结束代码块
                            .await; // 等待异步操作完成
                        } else if let Some(dir) = file_receive_dir.as_deref() { // 否则若满足条件
                            let policy = ReceivePolicy { // 绑定变量 policy
                                max_total_bytes: file_receive_quota_bytes, // 字段/参数 max_total_bytes
                                ..ReceivePolicy::default() // 链式调用
                            }; // 结束代码块
                            match IncomingTransfer::begin_with_policy( // 模式匹配分支
                                transfer_id, &name, size, sha256, dir, policy, // 执行语句
                            ) { // 执行语句
                                Ok(transfer) => { // 返回成功结果
                                    info!( // 记录运行日志
                                        transfer_id, // 传入或列举 transfer_id
                                        name = %transfer.name(), // 赋值 name
                                        size, // 传入或列举 size
                                        "file upload accepted" // 执行语句
                                    ); // 执行语句
                                    incoming_upload = Some(transfer); // 赋值 incoming_upload
                                    link.send_host(HostMessage::FileAccept { transfer_id }) // 执行语句
                                    .await?; // 等待异步操作完成
                                } // 结束代码块
                                Err(err) => { // 返回错误结果
                                    let _ = link // 绑定变量 _
                                        .send_host(HostMessage::FileCancel { transfer_id }) // 调用方法 send_host
                                    .await; // 等待异步操作完成
                                    let _ = link // 绑定变量 _
                                        .send_host(HostMessage::Notice { // 调用方法 send_host
                                            level: aurora_proto::proto::NoticeLevel::Warning, // 字段/参数 level
                                            text: format!("文件被拒绝: {err}"), // 字段/参数 text
                                        }) // 结束代码块
                                    .await; // 等待异步操作完成
                                } // 结束代码块
                            } // 结束代码块
                        } else { // 否则分支
                            let _ = link // 绑定变量 _
                                .send_host(HostMessage::FileCancel { transfer_id }) // 调用方法 send_host
                            .await; // 等待异步操作完成
                            let _ = link // 绑定变量 _
                                .send_host(HostMessage::Notice { // 调用方法 send_host
                                    level: aurora_proto::proto::NoticeLevel::Info, // 字段/参数 level
                                    text: "被控端未启用文件接收".into(), // 字段/参数 text
                                }) // 结束代码块
                            .await; // 等待异步操作完成
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::FileAccept { transfer_id } => { // 匹配分支处理
                        if let Some(file) = offered_files.remove(&transfer_id) { // 模式匹配条件分支
                            if active_download.is_some() { // 条件判断
                                let _ = link // 绑定变量 _
                                    .send_host(HostMessage::FileCancel { transfer_id }) // 调用方法 send_host
                                .await; // 等待异步操作完成
                                let _ = link // 绑定变量 _
                                    .send_host(HostMessage::Notice { // 调用方法 send_host
                                        level: aurora_proto::proto::NoticeLevel::Warning, // 字段/参数 level
                                        text: "已有文件下载任务，请等待完成".into(), // 字段/参数 text
                                    }) // 结束代码块
                                .await; // 等待异步操作完成
                            } else { // 否则分支
                                info!( // 记录运行日志
                                    transfer_id, // 传入或列举 transfer_id
                                    name = %file.offer().name, // 赋值 name
                                    size = file.offer().size, // 赋值 size
                                    "file download accepted" // 执行语句
                                ); // 执行语句
                                active_download = Some(file); // 赋值 active_download
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::FileChunk { // 执行语句
                        transfer_id, // 传入或列举 transfer_id
                        offset, // 传入或列举 offset
                        data, // 传入或列举 data
                    } => { // 匹配分支处理
                        let matches = incoming_upload // 绑定变量 matches
                            .as_ref() // 调用方法 as_ref
                            .map(|transfer| transfer.transfer_id() == transfer_id) // 映射转换值
                            .unwrap_or(false); // 调用方法 unwrap_or
                        if matches { // 条件判断
                            let result = incoming_upload // 绑定变量 result
                                .as_mut() // 调用方法 as_mut
                                .expect("checked above") // 提取结果值
                                .write_chunk(offset, &data); // 调用方法 write_chunk
                            if let Err(err) = result { // 模式匹配条件分支
                                let name = incoming_upload // 绑定变量 name
                                    .as_ref() // 调用方法 as_ref
                                    .map(|transfer| transfer.name().to_string()) // 映射转换值
                                    .unwrap_or_else(|| "文件".into()); // 调用方法 unwrap_or_else
                                incoming_upload = None; // 赋值 incoming_upload
                                let _ = link // 绑定变量 _
                                    .send_host(HostMessage::FileCancel { transfer_id }) // 调用方法 send_host
                                .await; // 等待异步操作完成
                                let _ = link // 绑定变量 _
                                    .send_host(HostMessage::Notice { // 调用方法 send_host
                                        level: aurora_proto::proto::NoticeLevel::Error, // 字段/参数 level
                                        text: format!("{name} 接收失败: {err}"), // 字段/参数 text
                                    }) // 结束代码块
                                .await; // 等待异步操作完成
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::FileComplete { transfer_id } => { // 匹配分支处理
                        let matches = incoming_upload // 绑定变量 matches
                            .as_ref() // 调用方法 as_ref
                            .map(|transfer| transfer.transfer_id() == transfer_id) // 映射转换值
                            .unwrap_or(false); // 调用方法 unwrap_or
                        if matches { // 条件判断
                            let transfer = incoming_upload.take().expect("checked above"); // 绑定变量 transfer
                            let name = transfer.name().to_string(); // 绑定变量 name
                            let size = transfer.size(); // 绑定变量 size
                            match transfer.finish() { // 模式匹配分支
                                Ok(path) => { // 返回成功结果
                                    info!( // 记录运行日志
                                        transfer_id, // 传入或列举 transfer_id
                                        path = %path.display(), // 赋值 path
                                        size, // 传入或列举 size
                                        "file upload saved" // 执行语句
                                    ); // 执行语句
                                    link.send_host(HostMessage::FileComplete { transfer_id }) // 执行语句
                                    .await?; // 等待异步操作完成
                                    let _ = link // 绑定变量 _
                                        .send_host(HostMessage::Notice { // 调用方法 send_host
                                            level: aurora_proto::proto::NoticeLevel::Info, // 字段/参数 level
                                            text: format!("已接收文件 {name}（{size} 字节）"), // 字段/参数 text
                                        }) // 结束代码块
                                    .await; // 等待异步操作完成
                                } // 结束代码块
                                Err(err) => { // 返回错误结果
                                    let _ = link // 绑定变量 _
                                        .send_host(HostMessage::FileCancel { transfer_id }) // 调用方法 send_host
                                    .await; // 等待异步操作完成
                                    let _ = link // 绑定变量 _
                                        .send_host(HostMessage::Notice { // 调用方法 send_host
                                            level: aurora_proto::proto::NoticeLevel::Error, // 字段/参数 level
                                            text: format!("{name} 校验失败: {err}"), // 字段/参数 text
                                        }) // 结束代码块
                                    .await; // 等待异步操作完成
                                } // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::FileDigest { // 执行语句
                        transfer_id, // 传入或列举 transfer_id
                        sha256, // 传入或列举 sha256
                    } => { // 匹配分支处理
                        let matches = incoming_upload // 绑定变量 matches
                            .as_ref() // 调用方法 as_ref
                            .map(|transfer| transfer.transfer_id() == transfer_id) // 映射转换值
                            .unwrap_or(false); // 调用方法 unwrap_or
                        if matches { // 条件判断
                            let result = incoming_upload // 绑定变量 result
                                .as_mut() // 调用方法 as_mut
                                .expect("checked above") // 提取结果值
                                .set_sha256(sha256); // 调用方法 set_sha256
                            if let Err(err) = result { // 模式匹配条件分支
                                let name = incoming_upload // 绑定变量 name
                                    .as_ref() // 调用方法 as_ref
                                    .map(|transfer| transfer.name().to_string()) // 映射转换值
                                    .unwrap_or_else(|| "文件".into()); // 调用方法 unwrap_or_else
                                incoming_upload = None; // 赋值 incoming_upload
                                let _ = link // 绑定变量 _
                                    .send_host(HostMessage::FileCancel { transfer_id }) // 调用方法 send_host
                                .await; // 等待异步操作完成
                                let _ = link // 绑定变量 _
                                    .send_host(HostMessage::Notice { // 调用方法 send_host
                                        level: aurora_proto::proto::NoticeLevel::Warning, // 字段/参数 level
                                        text: format!("{name} 摘要无效: {err}"), // 字段/参数 text
                                    }) // 结束代码块
                                .await; // 等待异步操作完成
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::FileCancel { transfer_id } => { // 匹配分支处理
                        let matches = incoming_upload // 绑定变量 matches
                            .as_ref() // 调用方法 as_ref
                            .map(|transfer| transfer.transfer_id() == transfer_id) // 映射转换值
                            .unwrap_or(false); // 调用方法 unwrap_or
                        if matches { // 条件判断
                            let transfer = incoming_upload.take().expect("checked above"); // 绑定变量 transfer
                            let name = transfer.name().to_string(); // 绑定变量 name
                            transfer.cancel(); // 执行语句
                            let _ = link // 绑定变量 _
                                .send_host(HostMessage::Notice { // 调用方法 send_host
                                    level: aurora_proto::proto::NoticeLevel::Info, // 字段/参数 level
                                    text: format!("文件上传已取消: {name}"), // 字段/参数 text
                                }) // 结束代码块
                            .await; // 等待异步操作完成
                        } // 结束代码块
                        if active_download // 条件判断
                            .as_ref() // 调用方法 as_ref
                            .map(|file| file.offer().transfer_id == transfer_id) // 映射转换值
                            .unwrap_or(false) // 调用方法 unwrap_or
                        { // 开始代码块
                            active_download = None; // 赋值 active_download
                            info!(transfer_id, "file download cancelled by controller"); // 记录运行日志
                        } // 结束代码块
                    } // 结束代码块
                    ControlMessage::Ping { sequence } => { // 匹配分支处理
                        link.send_host(HostMessage::Pong { sequence }).await?; // 错误向上传播
                    } // 结束代码块
                    ControlMessage::Bye => { // 匹配分支处理
                        let _ = link // 绑定变量 _
                            .send_host(HostMessage::Bye { // 调用方法 send_host
                                reason: "控制端已断开".into(), // 字段/参数 reason
                            }) // 结束代码块
                        .await; // 等待异步操作完成
                        return Ok(()); // 返回结果
                    } // 结束代码块
                    ControlMessage::Hello { .. } => {} // 匹配分支处理
                } // 结束代码块
            } // 结束代码块
            event = recv_p2p_event(&mut p2p_events) => { // 匹配分支处理
                match event { // 模式匹配分支
                    Some(P2pHostEvent::Ready { // 构造有值选项
                        generation, // 传入或列举 generation
                        local, // 传入或列举 local
                        remote, // 传入或列举 remote
                    }) => { // 匹配分支处理
                        p2p.active = true; // 赋值 p2p.active
                        p2p.generation = generation; // 赋值 p2p.generation
                        p2p.last_ack = Some(Instant::now()); // 赋值 p2p.last_ack
                        link.send_host(HostMessage::P2pStatus { // 执行语句
                                generation, // 传入或列举 generation
                                active: true, // 字段/参数 active
                                reason: String::new(), // 字段/参数 reason
                            }) // 结束代码块
                        .await?; // 等待异步操作完成
                        // 直连通道建立期间中继路径可能漏掉部分补丁；用完整关键帧重新同步控制端画布。
                        let _ = force_tx.send_replace(()); // 绑定变量 _
                        info!(generation, %local, %remote, "P2P data path active"); // 记录运行日志
                    } // 结束代码块
                    Some(P2pHostEvent::Stats(stats)) => { // 构造有值选项
                        p2p.stats = stats; // 赋值 p2p.stats
                        info!( // 记录运行日志
                            generation = p2p.generation, // 赋值 generation
                            p2p_frames_sent = p2p.frames_sent, // 赋值 p2p_frames_sent
                            p2p_frames_dropped = p2p.frames_dropped, // 赋值 p2p_frames_dropped
                            relay_frames_sent = p2p.relay_frames_sent, // 赋值 relay_frames_sent
                            rect_frames_sent = p2p.rect_frames_sent, // 赋值 rect_frames_sent
                            p2p_app_frames = stats.frames_sent, // 赋值 p2p_app_frames
                            p2p_app_bytes = stats.bytes_sent, // 赋值 p2p_app_bytes
                            p2p_udp_datagrams_sent = stats.udp_datagrams_sent, // 赋值 p2p_udp_datagrams_sent
                            p2p_udp_datagrams_received = stats.udp_datagrams_received, // 赋值 p2p_udp_datagrams_rec...
                            "P2P data stats" // 执行语句
                        ); // 执行语句
                    } // 结束代码块
                    Some(P2pHostEvent::Failed(reason)) => { // 构造有值选项
                        fallback_host_p2p(link, &force_tx, &mut p2p, &reason).await?; // 调用 fallback_host_p2p
                    } // 结束代码块
                    Some(P2pHostEvent::Ended(reason)) => { // 构造有值选项
                        fallback_host_p2p(link, &force_tx, &mut p2p, &reason).await?; // 调用 fallback_host_p2p
                    } // 结束代码块
                    None => { // 匹配分支处理
                        p2p_events = None; // 赋值 p2p_events
                        if p2p.active || p2p.sender.is_some() { // 条件判断
                            fallback_host_p2p(link, &force_tx, &mut p2p, "P2P 数据通道已关闭") // 调用 fallback_host_p2p
                                .await?; // 等待异步操作完成
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            _ = p2p_watchdog.tick() => { // 匹配分支处理
                if p2p.active && p2p_ack_expired(p2p.last_ack, Instant::now()) { // 条件判断
                    fallback_host_p2p(link, &force_tx, &mut p2p, "P2P 数据通道 4 秒无确认") // 调用 fallback_host_p2p
                        .await?; // 等待异步操作完成
                } // 结束代码块
            } // 结束代码块
            _ = file_tick.tick(), if active_download.is_some() // 赋值 _
                && link.control_tx.capacity() == HOST_CONTROL_QUEUE => { // 匹配分支处理
                let mut file = active_download.take().expect("guard checked"); // 声明可变变量 file
                let transfer_id = file.offer().transfer_id; // 绑定变量 transfer_id
                let mut finished = false; // 声明可变变量 finished
                let mut failed: Option<String> = None; // 声明可变变量 failed
                for _ in 0..TRANSFER_CHUNKS_PER_TICK { // 遍历循环
                    match file.next_chunk() { // 模式匹配分支
                        Ok(Some((offset, data))) => { // 返回成功结果
                            if let Err(err) = link // 模式匹配条件分支
                                .send_host(HostMessage::FileChunk { // 调用方法 send_host
                                    transfer_id, // 传入或列举 transfer_id
                                    offset, // 传入或列举 offset
                                    data, // 传入或列举 data
                                }) // 结束代码块
                            .await // 等待异步操作完成
                            { // 开始代码块
                                failed = Some(err.to_string()); // 赋值 failed
                                break; // 跳出循环
                            } // 结束代码块
                        } // 结束代码块
                        Ok(None) => { // 返回成功结果
                            let Some(digest) = file.digest() else { // 绑定变量 Some
                                failed = Some("文件摘要未能生成".into()); // 赋值 failed
                                break; // 跳出循环
                            }; // 结束代码块
                            if let Err(err) = link // 模式匹配条件分支
                                .send_host(HostMessage::FileDigest { // 调用方法 send_host
                                    transfer_id, // 传入或列举 transfer_id
                                    sha256: digest, // 字段/参数 sha256
                                }) // 结束代码块
                            .await // 等待异步操作完成
                            { // 开始代码块
                                failed = Some(err.to_string()); // 赋值 failed
                                break; // 跳出循环
                            } // 结束代码块
                            match link // 模式匹配分支
                                .send_host(HostMessage::FileComplete { transfer_id }) // 调用方法 send_host
                            .await // 等待异步操作完成
                            { // 开始代码块
                                Ok(()) => finished = true, // 返回成功结果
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
                    warn!(transfer_id, %error, "file download failed"); // 记录运行日志
                    let _ = link // 绑定变量 _
                        .send_host(HostMessage::FileCancel { transfer_id }) // 调用方法 send_host
                    .await; // 等待异步操作完成
                } else if finished { // 否则若满足条件
                    info!(transfer_id, "file download finished"); // 记录运行日志
                } else { // 否则分支
                    active_download = Some(file); // 赋值 active_download
                } // 结束代码块
            } // 结束代码块
            _ = liveness.tick() => { // 匹配分支处理
                if last_control.elapsed() > CONTROL_HEARTBEAT_TIMEOUT { // 条件判断
                    return Err(anyhow!("控制端心跳超时：30 秒未收到控制消息")); // 返回结果
                } // 结束代码块
            } // 结束代码块
            clipboard_event = clipboard.recv(), if clipboard.is_enabled() => { // 匹配分支处理
                match clipboard_event { // 模式匹配分支
                    Some(ClipboardEvent::Text(text)) => { // 构造有值选项
                        link.send_host(HostMessage::ClipboardText { text }).await?; // 错误向上传播
                    } // 结束代码块
                    Some(ClipboardEvent::Image(image)) => { // 构造有值选项
                        match image_chunks(&image.png) { // 模式匹配分支
                            Ok(chunks) => { // 返回成功结果
                                let total_len = image.png.len() as u32; // 绑定变量 total_len
                                for (offset, data) in chunks { // 遍历循环
                                    link.send_host(HostMessage::ClipboardImage { // 执行语句
                                        width: image.width, // 字段/参数 width
                                        height: image.height, // 字段/参数 height
                                        total_len, // 传入或列举 total_len
                                        offset, // 传入或列举 offset
                                        data, // 传入或列举 data
                                    }) // 结束代码块
                                    .await?; // 等待异步操作完成
                                } // 结束代码块
                                debug!( // 记录运行日志
                                    width = image.width, // 赋值 width
                                    height = image.height, // 赋值 height
                                    "clipboard image sent" // 执行语句
                                ); // 执行语句
                            } // 结束代码块
                            Err(error) => warn!(%error, "clipboard image skipped"), // 返回错误结果
                        } // 结束代码块
                    } // 结束代码块
                    None => clipboard.shutdown(), // 匹配分支处理
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn effective_quality( // 定义函数 effective_quality
    preferred: &QualityUpdate, // 字段/参数 preferred
    adaptive: &crate::host::adaptive_video_service::AdaptiveVideo, // 字段/参数 adaptive
) -> QualityUpdate { // 执行语句
    adaptive.settings(preferred) // 执行语句
} // 结束代码块

fn apply_quality(state: &mut SharedState, update: QualityUpdate) { // 定义函数 apply_quality
    // 忽略控制端下发的质量与分辨率：全链路固定原画质。
    state.quality.quality = 95; // 赋值 state.quality.quality
    state.quality.max_width = 7680; // 赋值 state.quality.max_width
    state.quality.target_fps = update.target_fps.clamp(30, MAX_TARGET_FPS); // 赋值 state.quality.target_fps
    if let Some(id) = update.monitor_id { // 模式匹配条件分支
        if let Some(target) = state.targets.iter().find(|target| target.monitor.id == id) { // 模式匹配条件分支
            state.target = target.clone(); // 赋值 state.target
            state.quality.monitor_id = Some(id); // 赋值 state.quality.monitor_id
        } else { // 否则分支
            warn!(monitor_id = id, "quality update rejected: unknown monitor"); // 记录运行日志
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 本轮采集节拍被唤醒的原因。
#[derive(Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
enum CaptureWake { // 定义枚举 CaptureWake
    Timer, // 构造或分支 Timer
    Input, // 构造或分支 Input
    Keyframe, // 构造或分支 Keyframe
    Settings, // 构造或分支 Settings
    Codec, // 构造或分支 Codec
    Cursor, // 构造或分支 Cursor
    SecureDesktop, // 构造或分支 SecureDesktop
} // 结束代码块

/// 采集阶段：按目标帧率节拍抓取显示器像素，并将有变化的帧交给编码阶段。
/// 单槽编码队列采用背压而非覆盖已有任务：编码器忙碌期间直接跳过采集节拍且不推进
/// 差分基线，因此所有脏区域都会合并进下一个编码补丁，既保证画布正确，又不会把每次
/// 丢弃都升级为整帧编码。
///
/// 像素完全相同的采集帧会直接跳过缩放与分块差分。有变化的帧仅缩放一次至投递尺寸，
/// 并与上一张已投递画布按分块网格差分：较小的脏矩形作为局部更新发送，其余区域保留
/// 在控制端的持久画布上。完整关键帧用于重新同步整张画布。
fn capture_stage( // 定义函数 capture_stage
    initial_monitor_id: u32, // 字段/参数 initial_monitor_id
    shared_capture: Arc<SharedCapture>, // 字段/参数 shared_capture
    mut codec: watch::Receiver<Codec>, // 执行语句
    mut settings: watch::Receiver<QualityUpdate>, // 执行语句
    mut nudge: watch::Receiver<()>, // 执行语句
    mut force_full: watch::Receiver<()>, // 执行语句
    mut secure: watch::Receiver<bool>, // 执行语句
    events: mpsc::Sender<CaptureEvent>, // 字段/参数 events
    cursor_events: mpsc::Sender<CursorEvent>, // 字段/参数 cursor_events
    pending: mpsc::Sender<PendingEncode>, // 字段/参数 pending
    delivery_gate: Arc<Semaphore>, // 字段/参数 delivery_gate
    overlay_cursor: bool, // 字段/参数 overlay_cursor
    cursor_meta: bool, // 字段/参数 cursor_meta
    shapes: Arc<parking_lot::Mutex<HashMap<u64, crate::system::host_cursor::CursorShapeData>>>, // 字段/参数 shapes
    h264_in_flight: Arc<AtomicUsize>, // 字段/参数 h264_in_flight
) { // 执行语句
    let mut source = match CaptureCache::new() { // 声明可变变量 source
        Ok(source) => source, // 返回成功结果
        Err(err) => { // 返回错误结果
            let _ = events.try_send(CaptureEvent::Error(err.to_string())); // 绑定变量 _
            return; // 返回结果
        } // 结束代码块
    }; // 结束代码块
    let frame_notify = Arc::new(tokio::sync::Notify::new()); // 绑定变量 frame_notify
    source.set_frame_notify(frame_notify.clone()); // 执行语句
    let runtime = tokio::runtime::Handle::current(); // 绑定变量 runtime
    let mut cursor_cache = crate::system::host_cursor::CursorGeometryCache::default(); // 声明可变变量 cursor_cache
    let mut last_shape_hash: Option<u64> = None; // 声明可变变量 last_shape_hash
    let mut last_cursor: Option<(i32, i32, bool, u64)> = None; // 声明可变变量 last_cursor
    let mut last_cursor_change = Instant::now(); // 声明可变变量 last_cursor_change
    let mut prev_raw: Option<Arc<CapturedPixels>> = None; // 声明可变变量 prev_raw
    let mut prev_delivery_size: Option<(u32, u32)> = None; // 声明可变变量 prev_delivery_size
    let mut last_codec: Option<Codec> = None; // 声明可变变量 last_codec
    let mut monitor_id = initial_monitor_id; // 声明可变变量 monitor_id
    let mut partials_since_full: u32 = 0; // 声明可变变量 partials_since_full
    let mut idle_ticks: u32 = 0; // 声明可变变量 idle_ticks
    let mut deferred_full = false; // 声明可变变量 deferred_full
    let mut was_secure = false; // 声明可变变量 was_secure
    let mut h264_flush_left: usize = 0; // 声明可变变量 h264_flush_left
    let mut last_capture_at: Option<tokio::time::Instant> = None; // 声明可变变量 last_capture_at
    let mut next_slot = Some(tokio::time::Instant::now()); // 声明可变变量 next_slot
    let mut next_cursor = cursor_meta.then(|| tokio::time::Instant::now() + CURSOR_ACTIVE_INTERVAL); // 声明可变变量 next_cursor
    loop { // 持续循环
        let wake = runtime.block_on(async { // 绑定变量 wake
            tokio::select! { // 字段/参数 tokio
                biased; // 执行语句
                changed = codec.changed() => changed.ok().map(|()| CaptureWake::Codec), // 匹配分支处理
                changed = settings.changed() => changed.ok().map(|()| CaptureWake::Settings), // 匹配分支处理
                changed = force_full.changed() => changed.ok().map(|()| CaptureWake::Keyframe), // 匹配分支处理
                changed = nudge.changed() => changed.ok().map(|()| CaptureWake::Input), // 匹配分支处理
                changed = secure.changed() => changed.ok().map(|()| CaptureWake::SecureDesktop), // 匹配分支处理
                _ = events.closed() => return None, // 匹配分支处理
                _ = frame_notify.notified() => Some(CaptureWake::Timer), // 匹配分支处理
                _ = async { // 赋值 _
                    match next_cursor { // 模式匹配分支
                        Some(at) => tokio::time::sleep_until(at).await, // 构造有值选项
                        None => std::future::pending().await, // 匹配分支处理
                    } // 结束代码块
                } => Some(CaptureWake::Cursor), // 匹配分支处理
                _ = async { // 赋值 _
                    match next_slot { // 模式匹配分支
                        Some(at) => tokio::time::sleep_until(at).await, // 构造有值选项
                        None => std::future::pending().await, // 匹配分支处理
                    } // 结束代码块
                } => Some(CaptureWake::Timer), // 匹配分支处理
            } // 结束代码块
        }); // 结束代码块
        let Some(wake) = wake else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        if *secure.borrow_and_update() { // 条件判断
            // 普通用户会话采集路径无法读取 Winlogon。此标志置位期间由 stream_loop
            // 的 LocalSystem 辅助进程负责画面与输入投递；同时释放持续采集器，以便解锁后
            // 重建干净的新会话而非停留在冻结画面。
            if !was_secure { // 条件判断
                was_secure = true; // 赋值 was_secure
                source.reset_recorder(); // 执行语句
            } // 结束代码块
            next_slot = Some(tokio::time::Instant::now() + Duration::from_millis(250)); // 赋值 next_slot
            if cursor_meta { // 条件判断
                next_cursor = Some(tokio::time::Instant::now() + Duration::from_millis(250)); // 赋值 next_cursor
            } // 结束代码块
            continue; // 跳过本轮继续循环
        } // 结束代码块
        if was_secure { // 条件判断
            was_secure = false; // 赋值 was_secure
            source.reset_recorder(); // 执行语句
            source.mark_desktop_transition(); // 执行语句
            shared_capture.clear(); // 执行语句
            prev_raw = None; // 赋值 prev_raw
            prev_delivery_size = None; // 赋值 prev_delivery_size
            partials_since_full = 0; // 赋值 partials_since_full
            idle_ticks = 0; // 赋值 idle_ticks
            deferred_full = true; // 赋值 deferred_full
            h264_flush_left = 0; // 赋值 h264_flush_left
            last_shape_hash = None; // 赋值 last_shape_hash
            last_cursor = None; // 赋值 last_cursor
        } // 结束代码块
        let codec = *codec.borrow_and_update(); // 绑定变量 codec
        let codec_changed = last_codec.replace(codec) != Some(codec); // 绑定变量 codec_changed
        if codec != Codec::H264 { // 条件判断
            h264_flush_left = 0; // 赋值 h264_flush_left
        } // 结束代码块
        let quality = settings.borrow_and_update().clone(); // 绑定变量 quality
        let requested = quality.monitor_id.unwrap_or(initial_monitor_id); // 绑定变量 requested
        if requested != monitor_id { // 条件判断
            monitor_id = requested; // 赋值 monitor_id
            prev_raw = None; // 赋值 prev_raw
            prev_delivery_size = None; // 赋值 prev_delivery_size
            partials_since_full = 0; // 赋值 partials_since_full
            idle_ticks = 0; // 赋值 idle_ticks
            h264_flush_left = 0; // 赋值 h264_flush_left
            last_shape_hash = None; // 赋值 last_shape_hash
            last_cursor = None; // 赋值 last_cursor
        } // 结束代码块
        let capped_fps = quality.target_fps.clamp(1, MAX_TARGET_FPS); // 绑定变量 capped_fps
        source.set_target_fps(capped_fps); // 执行语句
        let interval = Duration::from_secs_f64(1.0 / f64::from(capped_fps)); // 绑定变量 interval
        let now = tokio::time::Instant::now(); // 绑定变量 now
        // 事件驱动采集：新帧到达或输入唤醒时若已满足最小帧间隔则立即采集，
        // 否则把 `next_slot` 排到 `last_capture_at + interval`，避免超过目标帧率（上限 120 FPS）。
        if matches!(wake, CaptureWake::Timer | CaptureWake::Input) { // 条件判断
            if let Some(last) = last_capture_at { // 模式匹配条件分支
                let due = last + interval; // 绑定变量 due
                if now < due { // 条件判断
                    next_slot = Some(due); // 赋值 next_slot
                    continue; // 跳过本轮继续循环
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        // 始终按目标帧率节拍采样，不做空闲降频：画面动作与输入唤醒最多延迟
        // 一帧间隔即可被捕捉；静止画面仍由差分跳过编码，保持零视频流量。
        let paced = interval; // 绑定变量 paced
        let tick_start = now; // 绑定变量 tick_start
        let event_driven_idle = source.is_event_driven(monitor_id) // 绑定变量 event_driven_idle
            && prev_raw.is_some() // 执行语句
            && !deferred_full // 执行语句
            && h264_flush_left == 0 // 执行语句
            && !source.has_pending_frame(monitor_id); // 执行语句
        if !matches!(wake, CaptureWake::Cursor) { // 条件判断
            next_slot = Some( // 赋值 next_slot
                tick_start // 执行语句
                    + if event_driven_idle { // 执行语句
                        CAPTURE_IDLE_WATCHDOG // 执行语句
                    } else { // 否则分支
                        paced // 执行语句
                    }, // 结束代码块
            ); // 执行语句
        } // 结束代码块
        if matches!(wake, CaptureWake::Input) { // 条件判断
            last_cursor_change = Instant::now(); // 赋值 last_cursor_change
        } // 结束代码块
        if cursor_meta { // 条件判断
            let cursor_interval = if last_cursor_change.elapsed() >= CURSOR_IDLE_AFTER { // 绑定变量 cursor_interval
                CURSOR_IDLE_INTERVAL // 执行语句
            } else { // 否则分支
                CURSOR_ACTIVE_INTERVAL // 执行语句
            }; // 结束代码块
            next_cursor = Some(tokio::time::Instant::now() + cursor_interval); // 赋值 next_cursor
        } // 结束代码块
        if matches!(wake, CaptureWake::Cursor) { // 条件判断
            if let Some((origin_x, origin_y)) = source.origin(monitor_id) { // 模式匹配条件分支
                if let Some(cursor) = crate::system::host_cursor::sample(origin_x, origin_y, &mut cursor_cache) { // 模式匹配条件分支
                    if emit_cursor_update( // 条件判断
                        &cursor_events, // 执行语句
                        &shapes, // 执行语句
                        monitor_id, // 传入或列举 monitor_id
                        cursor, // 传入或列举 cursor
                        &mut last_shape_hash, // 执行语句
                        &mut last_cursor, // 执行语句
                    ) { // 执行语句
                        last_cursor_change = Instant::now(); // 赋值 last_cursor_change
                        next_cursor = Some(tokio::time::Instant::now() + CURSOR_ACTIVE_INTERVAL); // 赋值 next_cursor
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            continue; // 跳过本轮继续循环
        } // 结束代码块
        last_capture_at = Some(tick_start); // 赋值 last_capture_at
        let started = Instant::now(); // 绑定变量 started
        let prefer_nv12 = codec == Codec::H264 && !overlay_cursor; // 绑定变量 prefer_nv12
        let captured = shared_capture.sample_ex( // 绑定变量 captured
            &mut source, // 执行语句
            &mut cursor_cache, // 执行语句
            monitor_id, // 传入或列举 monitor_id
            overlay_cursor, // 传入或列举 overlay_cursor
            prefer_nv12, // 传入或列举 prefer_nv12
        ); // 执行语句
        let capture_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64; // 绑定变量 capture_ms
        let (sample, cursor) = match captured { // 解构绑定变量
            Ok(pair) => pair, // 返回成功结果
            Err(err) => { // 返回错误结果
                let _ = events.try_send(CaptureEvent::Error(err.to_string())); // 绑定变量 _
                continue; // 跳过本轮继续循环
            } // 结束代码块
        }; // 结束代码块
        if cursor_meta { // 条件判断
            if let Some(cursor) = cursor { // 模式匹配条件分支
                if emit_cursor_update( // 条件判断
                    &cursor_events, // 执行语句
                    &shapes, // 执行语句
                    monitor_id, // 传入或列举 monitor_id
                    cursor, // 传入或列举 cursor
                    &mut last_shape_hash, // 执行语句
                    &mut last_cursor, // 执行语句
                ) { // 执行语句
                    last_cursor_change = Instant::now(); // 赋值 last_cursor_change
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        // 只有编码切换与监控器切换需要整帧重同步；帧率档位调整不再触发。
        let keyframe_requested = partials_since_full >= KEYFRAME_MAX_PARTIALS // 绑定变量 keyframe_requested
            || deferred_full // 执行语句
            || codec_changed // 执行语句
            || matches!(wake, CaptureWake::Keyframe | CaptureWake::Codec); // 执行语句
        let (full_width, full_height) = sample.pixels.dimensions(); // 解构绑定变量
        let (delivery_width, delivery_height) = // 解构绑定变量
            delivery_size(full_width, full_height, quality.max_width); // 调用 delivery_size
        let canvas_changed = prev_delivery_size // 绑定变量 canvas_changed
            .is_none_or(|(width, height)| width != delivery_width || height != delivery_height); // 调用方法 is_none_or
        let full_frame = codec == Codec::H264 || keyframe_requested || canvas_changed; // 绑定变量 full_frame
        let produce_probe = !keyframe_requested && !canvas_changed; // 绑定变量 produce_probe
        let pixels_unchanged = prev_raw // 绑定变量 pixels_unchanged
            .as_ref() // 调用方法 as_ref
            .is_some_and(|previous| previous.pixels.ptr_eq(&sample.pixels)); // 调用方法 is_some_and
        let mut h264_flush = false; // 声明可变变量 h264_flush
        if codec == Codec::H264 && pixels_unchanged && !keyframe_requested && !canvas_changed { // 条件判断
            if h264_flush_left > 0 { // 条件判断
                h264_flush = true; // 赋值 h264_flush
            } else { // 否则分支
                continue; // 跳过本轮继续循环
            } // 结束代码块
        } // 结束代码块
        // 静止屏幕节拍：一旦某个 tick 未检测到变化，仅每 IDLE_DIFF_EVERY_N 个
        // 定时器 tick 执行一次差分。跳过期间不推进上一帧参考，因此期间发生的画面
        // 变动仍会在下一次差分时被捕获。
        let skip_diff = !full_frame // 绑定变量 skip_diff
            && idle_ticks > 0 // 执行语句
            && idle_ticks % IDLE_DIFF_EVERY_N != 0 // 执行语句
            && matches!(wake, CaptureWake::Timer); // 执行语句
        let previous = prev_raw.as_ref().cloned(); // 绑定变量 previous
        // H.264 无需包围盒坐标，直接短路比较原始字节即可在微秒级检测变化
        //（NV12 体积仅为 RGBA 的 37.5%，对比速度更快）。
        let mut h264_has_change = false; // 声明可变变量 h264_has_change
        let full_dirty = if skip_diff || h264_flush { // 绑定变量 full_dirty
            None // 空选项值
        } else if codec == Codec::H264 { // 否则若满足条件
            h264_has_change = match previous.as_ref() { // 赋值 h264_has_change
                Some(previous) if !previous.pixels.ptr_eq(&sample.pixels) => { // 构造有值选项
                    !previous.pixels.bytes_eq(&sample.pixels) // 执行语句
                } // 结束代码块
                _ => false, // 匹配分支处理
            }; // 结束代码块
            None // 空选项值
        } else { // 否则分支
            match ( // 模式匹配分支
                previous.as_ref().and_then(|p| p.pixels.as_rgba()), // 执行语句
                sample.pixels.as_rgba(), // 执行语句
            ) { // 执行语句
                (Some(prev_rgba), Some(curr_rgba)) if !Arc::ptr_eq(prev_rgba, curr_rgba) => { // 匹配分支处理
                    changed_region(Some(prev_rgba), curr_rgba) // 调用 changed_region
                } // 结束代码块
                _ => None, // 匹配分支处理
            } // 结束代码块
        }; // 结束代码块
        // H.264 无法携带 JPEG 式的局部矩形，但也无需为静止桌面发送新的 IDR。
        // 即便每个像素完全一致，采集后端也可能返回新的 Arc，因此仅靠上方指针比较不够；
        // 这里使用快速字节比较跳过静止帧。
        if codec == Codec::H264 // 条件判断
            && previous.is_some() // 执行语句
            && !keyframe_requested // 执行语句
            && !canvas_changed // 执行语句
            && !h264_has_change // 执行语句
        { // 开始代码块
            if h264_flush_left > 0 { // 条件判断
                h264_flush = true; // 赋值 h264_flush
            } else { // 否则分支
                continue; // 跳过本轮继续循环
            } // 结束代码块
        } // 结束代码块
        if full_dirty.is_some() || h264_has_change || !matches!(wake, CaptureWake::Timer) { // 条件判断
            idle_ticks = 0; // 赋值 idle_ticks
        } else if !full_frame { // 否则若满足条件
            idle_ticks = idle_ticks.saturating_add(1); // 赋值 idle_ticks
        } // 结束代码块
        let (delivery, rect) = if full_frame { // 解构绑定变量
            (sample.delivery(quality.max_width), None) // 执行语句
        } else { // 否则分支
            match full_dirty { // 模式匹配分支
                None => { // 匹配分支处理
                    let size_changed = previous.as_ref().is_some_and(|previous| { // 绑定变量 size_changed
                        previous.pixels.dimensions() != sample.pixels.dimensions() // 执行语句
                    }); // 结束代码块
                    if previous.is_none() || size_changed { // 条件判断
                        (sample.delivery(quality.max_width), None) // 执行语句
                    } else { // 否则分支
                        continue; // 跳过本轮继续循环
                    } // 结束代码块
                } // 结束代码块
                Some(full_rect) => { // 构造有值选项
                    let delivery_rect = map_rect_to_delivery( // 绑定变量 delivery_rect
                        full_rect, // 传入或列举 full_rect
                        full_width, // 传入或列举 full_width
                        full_height, // 传入或列举 full_height
                        delivery_width, // 传入或列举 delivery_width
                        delivery_height, // 传入或列举 delivery_height
                    ); // 执行语句
                    if !rect_is_worth_encoding(delivery_width, delivery_height, delivery_rect) { // 条件判断
                        (sample.delivery(quality.max_width), None) // 执行语句
                    } else if let Some(rgba) = sample.pixels.as_rgba() { // 否则若满足条件
                        let (patch, patch_rect) = downscale_region( // 解构绑定变量
                            rgba, // 传入或列举 rgba
                            full_rect, // 传入或列举 full_rect
                            delivery_width, // 传入或列举 delivery_width
                            delivery_height, // 传入或列举 delivery_height
                        ); // 执行语句
                        (CapturedImage::Rgba(Arc::new(patch)), Some(patch_rect)) // 执行语句
                    } else { // 否则分支
                        (sample.delivery(quality.max_width), None) // 执行语句
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        }; // 结束代码块
        // 两种编码如今在网络写入器中都使用有界 FIFO。限制可在写入器前方预先编码的帧数，
        // 避免慢链路下被控端把时间耗在注定被丢弃的 4K 关键帧上。JPEG 局部补丁还依赖
        // 有序投递来维护共享差分基线；许可会持有到对应批次完成写入。
        let delivery_permit = match delivery_gate.clone().try_acquire_owned() { // 绑定变量 delivery_permit
            Ok(permit) => Some(permit), // 返回成功结果
            Err(TryAcquireError::NoPermits) => { // 返回错误结果
                if matches!(wake, CaptureWake::Keyframe | CaptureWake::Codec) { // 条件判断
                    deferred_full = true; // 赋值 deferred_full
                } // 结束代码块
                continue; // 跳过本轮继续循环
            } // 结束代码块
            Err(TryAcquireError::Closed) => return, // 返回错误结果
        }; // 结束代码块
        let pending_permit = match pending.try_reserve() { // 绑定变量 pending_permit
            Ok(permit) => permit, // 返回成功结果
            Err(mpsc::error::TrySendError::Full(())) => { // 返回错误结果
                if matches!(wake, CaptureWake::Keyframe | CaptureWake::Codec) { // 条件判断
                    deferred_full = true; // 赋值 deferred_full
                } // 结束代码块
                continue; // 跳过本轮继续循环
            } // 结束代码块
            Err(mpsc::error::TrySendError::Closed(())) => return, // 返回错误结果
        }; // 结束代码块
        pending_permit.send(PendingEncode { // 执行语句
            monitor_id, // 传入或列举 monitor_id
            timestamp_ms: sample.timestamp_ms, // 字段/参数 timestamp_ms
            pixels: delivery.clone(), // 字段/参数 pixels
            codec, // 传入或列举 codec
            quality: quality.clone(), // 字段/参数 quality
            capture_ms, // 传入或列举 capture_ms
            rect, // 传入或列举 rect
            produce_probe: produce_probe && !h264_flush, // 字段/参数 produce_probe
            delivery_permit, // 传入或列举 delivery_permit
            force_keyframe: !h264_flush && (keyframe_requested || canvas_changed), // 字段/参数 force_keyframe
            bypass_cache: h264_flush, // 字段/参数 bypass_cache
        }); // 结束代码块
        if codec == Codec::H264 { // 条件判断
            if h264_flush { // 条件判断
                h264_flush_left = h264_flush_left.saturating_sub(1); // 赋值 h264_flush_left
            } else { // 否则分支
                h264_flush_left = h264_in_flight.load(Ordering::Relaxed); // 赋值 h264_flush_left
            } // 结束代码块
        } // 结束代码块
        prev_raw = Some(sample); // 赋值 prev_raw
        deferred_full = false; // 赋值 deferred_full
        prev_delivery_size = Some((delivery_width, delivery_height)); // 赋值 prev_delivery_size
        partials_since_full = if rect.is_some() { // 赋值 partials_since_full
            partials_since_full.saturating_add(1) // 执行语句
        } else { // 否则分支
            0 // 执行语句
        }; // 结束代码块
        // 超出时间槽的采集轮次否则会立即唤醒（`tick_start + paced` 已在过去）
        // 并忙等空转；这里为下一轮留出最小间隔。
        if next_slot.is_some_and(|at| at <= tokio::time::Instant::now()) { // 条件判断
            next_slot = Some(tokio::time::Instant::now() + Duration::from_millis(1)); // 赋值 next_slot
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn emit_cursor_update( // 定义函数 emit_cursor_update
    events: &mpsc::Sender<CursorEvent>, // 字段/参数 events
    shapes: &parking_lot::Mutex<HashMap<u64, crate::system::host_cursor::CursorShapeData>>, // 字段/参数 shapes
    monitor_id: u32, // 字段/参数 monitor_id
    cursor: crate::system::host_cursor::CursorSample, // 字段/参数 cursor
    last_shape_hash: &mut Option<u64>, // 字段/参数 last_shape_hash
    last_cursor: &mut Option<(i32, i32, bool, u64)>, // 字段/参数 last_cursor
) -> bool { // 执行语句
    let hash = cursor.hash(); // 绑定变量 hash
    let mut changed = false; // 声明可变变量 changed
    if *last_shape_hash != Some(hash) { // 条件判断
        if let Some(shape) = crate::system::host_cursor::render(&cursor) { // 模式匹配条件分支
            shapes.lock().insert(shape.hash, shape.clone()); // 执行语句
            let _ = events.try_send(CursorEvent::Shape(shape)); // 绑定变量 _
        } // 结束代码块
        *last_shape_hash = Some(hash); // 赋值 *last_shape_hash
        changed = true; // 赋值 changed
    } // 结束代码块
    let position = (cursor.x, cursor.y, cursor.visible, hash); // 绑定变量 position
    if *last_cursor != Some(position) // 条件判断
        && events // 执行语句
            .try_send(CursorEvent::Pos(CursorPosUpdate { // 调用方法 try_send
                monitor_id, // 传入或列举 monitor_id
                x: cursor.x, // 字段/参数 x
                y: cursor.y, // 字段/参数 y
                visible: cursor.visible, // 字段/参数 visible
                hash, // 传入或列举 hash
            })) // 执行语句
            .is_ok() // 调用方法 is_ok
    { // 开始代码块
        *last_cursor = Some(position); // 赋值 *last_cursor
        changed = true; // 赋值 changed
    } // 结束代码块
    changed // 执行语句
} // 结束代码块

/// 编码阶段：对下一帧待编码采集数据执行编码并遵守背压许可推入会话循环。
/// 采集阶段已将局部更新裁剪为目标矩形，因此编码器只需压缩控制端缺失的像素。
fn encode_stage( // 定义函数 encode_stage
    mut pending: mpsc::Receiver<PendingEncode>, // 执行语句
    events: mpsc::Sender<CaptureEvent>, // 字段/参数 events
    codec: &watch::Sender<Codec>, // 字段/参数 codec
    gpu: &crate::host::adaptive_video_service::GpuEncoders, // 字段/参数 gpu
    client_h264: bool, // 字段/参数 client_h264
    jpeg_requested: &AtomicBool, // 字段/参数 jpeg_requested
    h264_in_flight: &AtomicUsize, // 字段/参数 h264_in_flight
) { // 执行语句
    let runtime = tokio::runtime::Handle::current(); // 绑定变量 runtime
    while let Some(job) = runtime.block_on(pending.recv()) { // 模式匹配循环
        let outcome = encode_job(job, codec, gpu, client_h264, jpeg_requested, h264_in_flight) // 绑定变量 outcome
            .map_err(|error| error.to_string()); // 错误处理与转换
        match runtime.block_on(events.reserve()) { // 模式匹配分支
            Ok(permit) => match outcome { // 返回成功结果
                Ok(frame) => permit.send(CaptureEvent::Frame(frame)), // 返回成功结果
                Err(err) => permit.send(CaptureEvent::Error(err)), // 返回错误结果
            }, // 结束代码块
            Err(_) => return, // 返回错误结果
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn encode_job( // 定义函数 encode_job
    job: PendingEncode, // 字段/参数 job
    selected: &watch::Sender<Codec>, // 字段/参数 selected
    gpu: &crate::host::adaptive_video_service::GpuEncoders, // 字段/参数 gpu
    client_h264: bool, // 字段/参数 client_h264
    jpeg_requested: &AtomicBool, // 字段/参数 jpeg_requested
    h264_in_flight: &AtomicUsize, // 字段/参数 h264_in_flight
) -> Result<CapturedFrame> { // 执行语句
    let started = Instant::now(); // 绑定变量 started
    let rect = job.rect; // 绑定变量 rect
    let mut recovery_attempted = false; // 声明可变变量 recovery_attempted
    let mut hardware = if job.codec == Codec::H264 && *selected.borrow() == Codec::H264 { // 声明可变变量 hardware
        match gpu.encode( // 模式匹配分支
            job.pixels.clone(), // 执行语句
            job.quality.quality, // 执行语句
            job.force_keyframe, // 执行语句
            job.bypass_cache, // 执行语句
        ) { // 执行语句
            Ok(hardware) => Some(hardware), // 返回成功结果
            Err(error) => { // 返回错误结果
                tracing::warn!(%error, "hardware encoding unavailable; switching to JPEG"); // 记录运行日志
                h264_in_flight.store(0, Ordering::Relaxed); // 执行语句
                select_codec(selected, Codec::Jpeg); // 调用 select_codec
                None // 空选项值
            } // 结束代码块
        } // 结束代码块
    } else if client_h264 // 否则若满足条件
        && job.rect.is_none() // 执行语句
        && gpu.available() // 执行语句
        && !jpeg_requested.load(Ordering::Relaxed) // 执行语句
    { // 开始代码块
        recovery_attempted = true; // 赋值 recovery_attempted
        // 自愈探测：编码故障降级到 JPEG 后，用整帧重试同一硬件槽位
        //（槽位自带 15 秒重试间隔）。成功即切回 H.264，失败继续 JPEG。
        match gpu.encode(job.pixels.clone(), job.quality.quality, true, true) { // 模式匹配分支
            Ok(hardware) => Some(hardware), // 返回成功结果
            Err(_) => None, // 返回错误结果
        } // 结束代码块
    } else { // 否则分支
        None // 空选项值
    }; // 结束代码块
    // 阻塞硬件编码运行期间可能收到 JPEG 请求。控制端因无法解码 H.264 而显式
    // 要求切换为 JPEG，因此丢弃硬件编码结果并将编码保持为 JPEG。
    if hardware.is_some() && jpeg_requested.load(Ordering::Relaxed) { // 条件判断
        hardware = None; // 赋值 hardware
        h264_in_flight.store(0, Ordering::Relaxed); // 执行语句
        select_codec(selected, Codec::Jpeg); // 调用 select_codec
    } else if let Some(hw) = hardware.as_ref() { // 否则若满足条件
        h264_in_flight.store(hw.in_flight, Ordering::Relaxed); // 执行语句
        if recovery_attempted { // 条件判断
            tracing::info!("hardware encoder recovered; returning to H.264"); // 记录运行日志
        } // 结束代码块
        select_codec(selected, Codec::H264); // 调用 select_codec
    } else { // 否则分支
        h264_in_flight.store(0, Ordering::Relaxed); // 执行语句
    } // 结束代码块
    let steady_state = hardware.as_ref().is_none_or(|hw| !hw.fresh); // 绑定变量 steady_state
    let (codec, width, height, data, is_keyframe) = match hardware { // 解构绑定变量
        Some(hw) => (Codec::H264, hw.width, hw.height, hw.data, hw.is_keyframe), // 构造有值选项
        None => { // 匹配分支处理
            let rgba = job.pixels.to_rgba()?; // 绑定变量 rgba
            let data = Arc::new(encode_raw_jpeg(&rgba, job.quality.quality)?); // 绑定变量 data
            ( // 开始代码块
                Codec::Jpeg, // 执行语句
                rgba.width(), // 执行语句
                rgba.height(), // 执行语句
                data, // 传入或列举 data
                rect.is_none(), // 执行语句
            ) // 结束代码块
        } // 结束代码块
    }; // 结束代码块
    Ok(CapturedFrame { // 返回成功结果
        monitor_id: job.monitor_id, // 字段/参数 monitor_id
        timestamp_ms: job.timestamp_ms, // 字段/参数 timestamp_ms
        width, // 传入或列举 width
        height, // 传入或列举 height
        data, // 传入或列举 data
        codec, // 传入或列举 codec
        capture_ms: job.capture_ms, // 字段/参数 capture_ms
        encode_ms: if steady_state { // 字段/参数 encode_ms
            started.elapsed().as_millis().max(1) as u64 // 执行语句
        } else { // 否则分支
            0 // 执行语句
        }, // 结束代码块
        produce_probe: job.produce_probe && !recovery_attempted && codec == job.codec, // 字段/参数 produce_probe
        rect, // 传入或列举 rect
        delivery_permit: job.delivery_permit, // 字段/参数 delivery_permit
        sensitive: false, // 字段/参数 sensitive
        is_keyframe, // 传入或列举 is_keyframe
    }) // 结束代码块
} // 结束代码块

fn select_codec(selected: &watch::Sender<Codec>, codec: Codec) { // 定义函数 select_codec
    selected.send_if_modified(|current| { // 执行语句
        if *current == codec { // 条件判断
            false // 布尔常量值
        } else { // 否则分支
            *current = codec; // 赋值 *current
            true // 布尔常量值
        } // 结束代码块
    }); // 结束代码块
} // 结束代码块

async fn send_frame( // 定义异步函数 send_frame
    link: &HostLink, // 字段/参数 link
    force_full: &watch::Sender<()>, // 字段/参数 force_full
    p2p: &mut HostP2p, // 字段/参数 p2p
    seq: u64, // 字段/参数 seq
    mut frame: CapturedFrame, // 执行语句
    plain_video: bool, // 字段/参数 plain_video
) -> Result<bool> { // 执行语句
    if frame.sensitive { // 条件判断
        // 锁屏/UAC 像素可能包含密码字符，必须绕过明文视频优化及任何 P2P 视频队列；
        // 但仍走可丢弃的 frame_tx（标记 force_sealed=true），绝不塞满 control_tx 阻塞输入与退出通知。
        let batch = FrameBatch { // 绑定变量 batch
            messages: frame_chunks(seq, p2p.generation, &frame, false)?, // 字段/参数 messages
            force_sealed: true, // 字段/参数 force_sealed
            permit: None, // 字段/参数 permit
        }; // 结束代码块
        return link.queue_frame(batch); // 返回结果
    } // 结束代码块
    let is_rect = frame.rect.is_some(); // 绑定变量 is_rect
    let mut delivery_permit = frame.delivery_permit.take(); // 声明可变变量 delivery_permit
    if p2p.active { // 条件判断
        if let Some(sender) = p2p.sender.as_ref() { // 模式匹配条件分支
            let batch = FrameBatch { // 绑定变量 batch
                messages: frame_chunks(seq, p2p.generation, &frame, plain_video)?, // 字段/参数 messages
                force_sealed: false, // 字段/参数 force_sealed
                permit: delivery_permit.take(), // 字段/参数 permit
            }; // 结束代码块
            match sender.tx.try_send(batch) { // 模式匹配分支
                Ok(()) => { // 返回成功结果
                    p2p.frames_sent = p2p.frames_sent.saturating_add(1); // 赋值 p2p.frames_sent
                    p2p.rect_frames_sent = p2p.rect_frames_sent.saturating_add(u64::from(is_rect)); // 赋值 p2p.rect_frames_sent
                    return Ok(false); // 返回结果
                } // 结束代码块
                Err(mpsc::error::TrySendError::Full(batch)) => { // 返回错误结果
                    // 直接丢弃当前帧而非积压陈旧的有序队列。JPEG 局部帧会触发关键帧重同步。
                    drop(batch); // 调用 drop
                    p2p.frames_dropped = p2p.frames_dropped.saturating_add(1); // 赋值 p2p.frames_dropped
                    return Ok(true); // 返回结果
                } // 结束代码块
                Err(mpsc::error::TrySendError::Closed(batch)) => { // 返回错误结果
                    // P2P 接收端已关闭，队列中尚未发送的批次随任务一并丢失；回退关键帧会恢复画布。
                    drop(batch); // 调用 drop
                    fallback_host_p2p(link, force_full, p2p, "P2P 发送队列已关闭").await?; // 调用 fallback_host_p2p
                } // 结束代码块
            } // 结束代码块
        } else { // 否则分支
            fallback_host_p2p(link, force_full, p2p, "P2P 发送任务已结束").await?; // 调用 fallback_host_p2p
        } // 结束代码块
    } // 结束代码块
    let batch = FrameBatch { // 绑定变量 batch
        messages: frame_chunks(seq, p2p.generation, &frame, plain_video)?, // 字段/参数 messages
        force_sealed: false, // 字段/参数 force_sealed
        permit: delivery_permit, // 字段/参数 permit
    }; // 结束代码块
    let replaced = link.queue_frame(batch)?; // 绑定变量 replaced
    p2p.frames_dropped = p2p.frames_dropped.saturating_add(u64::from(replaced)); // 赋值 p2p.frames_dropped
    p2p.relay_frames_sent = p2p.relay_frames_sent.saturating_add(u64::from(!replaced)); // 赋值 p2p.relay_frames_sent
    p2p.rect_frames_sent = p2p // 赋值 p2p.rect_frames_sent
        .rect_frames_sent // 调用方法 rect_frames_sent
        .saturating_add(u64::from(is_rect && !replaced)); // 调用方法 saturating_add
    Ok(replaced) // 返回成功结果
} // 结束代码块

/// 更新丢帧重同步标志，返回本次是否需要立即触发 `maybe_force_full`。
fn update_resync_state(pending_resync: &mut bool, replaced: bool, full_keyframe: bool) -> bool { // 定义函数 update_resync_state
    if replaced { // 条件判断
        *pending_resync = true; // 赋值 *pending_resync
        true // 布尔常量值
    } else { // 否则分支
        if full_keyframe { // 条件判断
            *pending_resync = false; // 赋值 *pending_resync
        } // 结束代码块
        false // 布尔常量值
    } // 结束代码块
} // 结束代码块

/// 触发采集阶段进行一次完整关键帧重同步，并做限频，避免拥塞链路让每次采集都变成整帧编码。
fn maybe_force_full(force_full: &watch::Sender<()>, last: &mut Option<Instant>) { // 定义函数 maybe_force_full
    if last.is_none_or(|at| at.elapsed() >= Duration::from_millis(500)) { // 条件判断
        force_full.send_replace(()); // 执行语句
        *last = Some(Instant::now()); // 赋值 *last
    } // 结束代码块
} // 结束代码块

fn p2p_ack_expired(last_ack: Option<Instant>, now: Instant) -> bool { // 定义函数 p2p_ack_expired
    last_ack // 执行语句
        .map(|at| now.saturating_duration_since(at) > P2P_ACK_TIMEOUT) // 映射转换值
        .unwrap_or(true) // 调用方法 unwrap_or
} // 结束代码块

fn frame_chunks( // 定义函数 frame_chunks
    seq: u64, // 字段/参数 seq
    generation: u32, // 字段/参数 generation
    frame: &CapturedFrame, // 字段/参数 frame
    plain_video: bool, // 字段/参数 plain_video
) -> Result<Vec<HostMessage>> { // 执行语句
    let data = &frame.data; // 绑定变量 data
    let total = u32::try_from(data.len()).context("帧过大")?; // 绑定变量 total
    let chunk_size = if plain_video && !frame.sensitive { // 绑定变量 chunk_size
        MAX_PLAIN_FRAME_CHUNK // 执行语句
    } else { // 否则分支
        MAX_FRAME_CHUNK // 执行语句
    }; // 结束代码块
    let mut offset = 0_usize; // 声明可变变量 offset
    let mut chunks = Vec::new(); // 声明可变变量 chunks
    while offset < data.len() { // 条件循环
        let end = (offset + chunk_size).min(data.len()); // 绑定变量 end
        let data = data[offset..end].to_vec(); // 绑定变量 data
        chunks.push(match frame.rect { // 执行语句
            None => HostMessage::FrameChunk { // 匹配分支处理
                seq, // 传入或列举 seq
                generation, // 传入或列举 generation
                monitor_id: frame.monitor_id, // 字段/参数 monitor_id
                codec: frame.codec, // 字段/参数 codec
                width: frame.width, // 字段/参数 width
                height: frame.height, // 字段/参数 height
                timestamp_ms: frame.timestamp_ms, // 字段/参数 timestamp_ms
                keyframe: frame.is_keyframe, // 字段/参数 keyframe
                total_len: total, // 字段/参数 total_len
                offset: offset as u32, // 字段/参数 offset
                data, // 传入或列举 data
            }, // 结束代码块
            Some(rect) => HostMessage::FrameRect { // 构造有值选项
                seq, // 传入或列举 seq
                generation, // 传入或列举 generation
                monitor_id: frame.monitor_id, // 字段/参数 monitor_id
                codec: frame.codec, // 字段/参数 codec
                frame_width: rect.frame_width, // 字段/参数 frame_width
                frame_height: rect.frame_height, // 字段/参数 frame_height
                x: rect.x, // 字段/参数 x
                y: rect.y, // 字段/参数 y
                width: rect.width, // 字段/参数 width
                height: rect.height, // 字段/参数 height
                timestamp_ms: frame.timestamp_ms, // 字段/参数 timestamp_ms
                keyframe: false, // 字段/参数 keyframe
                total_len: total, // 字段/参数 total_len
                offset: offset as u32, // 字段/参数 offset
                data, // 传入或列举 data
            }, // 结束代码块
        }); // 结束代码块
        offset = end; // 赋值 offset
    } // 结束代码块
    Ok(chunks) // 返回成功结果
} // 结束代码块

async fn send_host( // 定义异步函数 send_host
    session: &mut SecureSession, // 字段/参数 session
    wire: &mut HostWire, // 字段/参数 wire
    message: &HostMessage, // 字段/参数 message
) -> Result<()> { // 执行语句
    let plain = encode_host(message)?; // 绑定变量 plain
    let sealed = session.seal(&plain)?; // 绑定变量 sealed
    wire.send_payload(sealed).await // 执行语句
} // 结束代码块

async fn recv_control(session: &mut SecureSession, wire: &mut HostWire) -> Result<ControlMessage> { // 定义异步函数 recv_control
    let payload = wire.recv_payload().await?; // 绑定变量 payload
    let plain = session // 绑定变量 plain
        .open(&payload) // 调用方法 open
        .map_err(|_| anyhow!("客户端消息解密失败"))?; // 错误处理与转换
    decode_control(&plain).map_err(Into::into) // 调用 decode_control
} // 结束代码块

async fn connect(url: &str) -> Result<(Ws, RelayChoice)> { // 定义异步函数 connect
    let ws_url = websocket_url(url)?; // 绑定变量 ws_url
    let (request, endpoint) = // 解构绑定变量
        RelayEndpoint::from_url(&ws_url).with_context(|| format!("无效的中继地址: {ws_url}"))?; // 错误向上传播
    let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default() // 绑定变量 config
        .max_message_size(Some(aurora_proto::proto::MAX_WS_MESSAGE)) // 调用方法 max_message_size
        .max_frame_size(Some(aurora_proto::proto::MAX_WS_MESSAGE)) // 调用方法 max_frame_size
        .read_buffer_size(1024 * 1024) // 调用方法 read_buffer_size
        .write_buffer_size(512 * 1024) // 调用方法 write_buffer_size
        .max_write_buffer_size(16 * 1024 * 1024); // 调用方法 max_write_buffer_size
    let (ws, choice) = connect_evaluated( // 解构绑定变量
        &endpoint, // 执行语句
        Some(config), // 构造有值选项
        request, // 传入或列举 request
        CONNECT_TIMEOUT, // 构造或分支 CONNECT_TIMEOUT
        Some(relay_preferences()), // 构造有值选项
    ) // 结束代码块
    .await?; // 等待异步操作完成
    let _ = ws.get_ref().get_ref().set_nodelay(true); // 绑定变量 _
    info!( // 记录运行日志
        family = %choice.family.as_str(), // 赋值 family
        remote = %choice.remote, // 赋值 remote
        rtt_ms = ?choice.rtt_ms, // 赋值 rtt_ms
        alt_rtt_ms = ?choice.alternative_rtt_ms, // 赋值 alt_rtt_ms
        reason = %choice.reason, // 赋值 reason
        "relay route chosen", // 执行语句
    ); // 执行语句
    Ok((ws, choice)) // 返回成功结果
} // 结束代码块

fn websocket_url(input: &str) -> Result<String> { // 定义函数 websocket_url
    let trimmed = input.trim(); // 绑定变量 trimmed
    if trimmed.is_empty() { // 条件判断
        bail!("中继地址不能为空"); // 立即返回错误
    } // 结束代码块
    let base = if let Some(rest) = trimmed.strip_prefix("https://") { // 绑定变量 base
        format!("wss://{rest}") // 格式化字符串
    } else if let Some(rest) = trimmed.strip_prefix("http://") { // 否则若满足条件
        format!("ws://{rest}") // 格式化字符串
    } else if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") { // 否则若满足条件
        trimmed.to_string() // 执行语句
    } else { // 否则分支
        // 裸地址：直接填服务端 IP/域名（可带端口），不带端口时补默认 8765。
        // 裸 IPv6 字面量（如 `::1`）需要补方括号才能成为合法 authority。
        let bare = if trimmed.starts_with('[') && trimmed.ends_with(']') { // 绑定变量 bare
            format!("{trimmed}:{}", aurora_proto::proto::DEFAULT_PORT) // 格式化字符串
        } else if trimmed.parse::<std::net::Ipv6Addr>().is_ok() { // 否则若满足条件
            format!("[{trimmed}]:{}", aurora_proto::proto::DEFAULT_PORT) // 格式化字符串
        } else if trimmed.contains(':') { // 否则若满足条件
            trimmed.to_string() // 执行语句
        } else { // 否则分支
            format!("{trimmed}:{}", aurora_proto::proto::DEFAULT_PORT) // 格式化字符串
        }; // 结束代码块
        format!("ws://{bare}") // 格式化字符串
    }; // 结束代码块
    let mut url = base.trim_end_matches('/').to_string(); // 声明可变变量 url
    if !url.contains("/ws") { // 条件判断
        url.push_str("/ws"); // 执行语句
    } // 结束代码块
    Ok(url) // 返回成功结果
} // 结束代码块

async fn send_relay(ws: &mut Ws, message: &RelayClientMessage) -> Result<()> { // 定义异步函数 send_relay
    ws.send(Message::text(serde_json::to_string(message)?)) // 执行语句
        .await?; // 等待异步操作完成
    Ok(()) // 返回成功结果
} // 结束代码块

async fn wait_created(ws: &mut Ws) -> Result<Result<(), RelayError>> { // 定义异步函数 wait_created
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10); // 绑定变量 deadline
    loop { // 持续循环
        let message = tokio::time::timeout_at(deadline, next_relay(ws)) // 绑定变量 message
            .await // 等待异步操作完成
            .map_err(|_| anyhow!("创建房间超时"))??; // 错误处理与转换
        match message { // 模式匹配分支
            RelayServerMessage::Created { .. } => return Ok(Ok(())), // 匹配分支处理
            RelayServerMessage::Error { error } => return Ok(Err(error)), // 匹配分支处理
            _ => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

async fn wait_peer(wire: &mut HostWire, supervisor: bool) -> Result<()> { // 定义异步函数 wait_peer
    let deadline = tokio::time::Instant::now() + Duration::from_secs(ROOM_LIFETIME_SECS); // 绑定变量 deadline
    let mut last_inbound = tokio::time::Instant::now(); // 声明可变变量 last_inbound
    let mut heartbeat = tokio::time::interval(RELAY_HEARTBEAT_INTERVAL); // 声明可变变量 heartbeat
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // 执行语句
    heartbeat.tick().await; // 执行语句
    loop { // 持续循环
        tokio::select! { // 字段/参数 tokio
            message = wire.recv_event() => { // 匹配分支处理
                last_inbound = tokio::time::Instant::now(); // 赋值 last_inbound
                match message? { // 模式匹配分支
                    RelayServerMessage::PeerJoined if !supervisor => return Ok(()), // 匹配分支处理
                    RelayServerMessage::PeerLeft => bail!("控制端已离开"), // 匹配分支处理
                    RelayServerMessage::Error { error } => bail!("中继错误: {error:?}"), // 匹配分支处理
                    _ => {} // 匹配分支处理
                } // 结束代码块
            } // 结束代码块
            _ = heartbeat.tick() => { // 匹配分支处理
                tokio::time::timeout(CONTROL_HEARTBEAT_INTERVAL, wire.send_ping()) // 字段/参数 tokio
                    .await.context("发送中继心跳超时")??; // 等待异步操作完成
            } // 结束代码块
            _ = tokio::time::sleep_until(last_inbound + RELAY_HEARTBEAT_TIMEOUT) => { // 匹配分支处理
                bail!("等待控制端时中继心跳超时"); // 立即返回错误
            } // 结束代码块
            _ = tokio::time::sleep_until(deadline) => { // 匹配分支处理
                bail!("等待控制端超时"); // 立即返回错误
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

async fn next_relay(ws: &mut Ws) -> Result<RelayServerMessage> { // 定义异步函数 next_relay
    loop { // 持续循环
        let message = ws.next().await.ok_or_else(|| anyhow!("中继连接已关闭"))??; // 绑定变量 message
        match message { // 模式匹配分支
            Message::Text(text) => { // 匹配分支处理
                return serde_json::from_str(text.as_str()).context("中继消息格式错误") // 返回结果
            } // 结束代码块
            Message::Binary(data) => { // 匹配分支处理
                if data.len() > aurora_proto::proto::MAX_WS_MESSAGE { // 条件判断
                    bail!("中继消息过大"); // 立即返回错误
                } // 结束代码块
                return Ok(RelayServerMessage::Payload { // 返回结果
                    data: data.to_vec(), // 字段/参数 data
                }); // 结束代码块
            } // 结束代码块
            Message::Ping(data) => { // 匹配分支处理
                ws.send(Message::Pong(data)).await?; // 错误向上传播
            } // 结束代码块
            Message::Pong(_) => {} // 匹配分支处理
            Message::Close(_) => bail!("中继连接关闭"), // 匹配分支处理
            Message::Frame(_) => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

struct HostWire { // 定义结构体 HostWire
    ws: Ws, // 字段/参数 ws
} // 结束代码块

impl HostWire { // 实现方法或特征
    async fn send_ping(&mut self) -> Result<()> { // 定义异步函数 send_ping
        let text = serde_json::to_string(&RelayClientMessage::Ping)?; // 绑定变量 text
        self.ws.send(Message::text(text)).await?; // 错误向上传播
        Ok(()) // 返回成功结果
    } // 结束代码块

    async fn send_payload(&mut self, data: Vec<u8>) -> Result<()> { // 定义异步函数 send_payload
        if data.len() > aurora_proto::proto::MAX_WS_MESSAGE { // 条件判断
            bail!("中继消息过大"); // 立即返回错误
        } // 结束代码块
        self.ws.send(Message::Binary(Bytes::from(data))).await?; // 错误向上传播
        Ok(()) // 返回成功结果
    } // 结束代码块

    async fn recv_event(&mut self) -> Result<RelayServerMessage> { // 定义异步函数 recv_event
        next_relay(&mut self.ws).await // 调用 next_relay
    } // 结束代码块

    async fn recv_payload(&mut self) -> Result<Vec<u8>> { // 定义异步函数 recv_payload
        loop { // 持续循环
            match next_relay(&mut self.ws).await? { // 模式匹配分支
                RelayServerMessage::Payload { data } => return Ok(data), // 匹配分支处理
                RelayServerMessage::PeerLeft => bail!("控制端已离开"), // 匹配分支处理
                RelayServerMessage::Error { error } => bail!("中继错误: {error:?}"), // 匹配分支处理
                _ => {} // 匹配分支处理
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

enum HostOutbound { // 定义枚举 HostOutbound
    Message(HostMessage), // 调用 Message
    /// 即使会话对普通帧协商了明文视频，也必须经由 Noise 加密的视频消息。
    SealedVideo(HostMessage), // 调用 SealedVideo
    Raw(Message), // 调用 Raw
} // 结束代码块

/// 握手后带有独立网络写入器的中继链路。
///
/// 控制消息、光标更新与帧批次共享同一 Noise 传输状态，但使用各自独立的队列。
/// 写入器按序封装消息并在 await 套接字前释放会话锁，因此输入处理绝不会等待整帧
/// 刷盘。协商启用明文视频时，视频类消息会完全绕过 Noise，且每条 host->controller
/// 载荷都会携带 1 字节线路标签。
struct HostLink { // 定义结构体 HostLink
    session: Arc<Mutex<SecureSession>>, // 字段/参数 session
    control_tx: mpsc::Sender<HostOutbound>, // 字段/参数 control_tx
    frame_tx: mpsc::Sender<FrameBatch>, // 字段/参数 frame_tx
    cursor_tx: latest::Sender<Vec<HostMessage>>, // 字段/参数 cursor_tx
    delivery_stats: Arc<Mutex<DeliveryStats>>, // 字段/参数 delivery_stats
    incoming: WsStream, // 字段/参数 incoming
    writer: tokio::task::JoinHandle<()>, // 字段/参数 writer
} // 结束代码块

/// 最近一次已完成的帧批次写入耗时。由产生帧的同一线程采样给自适应控制器，
/// 避免额外启动线程或任务。
#[derive(Default)] // 派生常用特征实现
struct DeliveryStats { // 定义结构体 DeliveryStats
    sequence: u64, // 字段/参数 sequence
    consumed_sequence: u64, // 字段/参数 consumed_sequence
    last: Option<(Instant, u64)>, // 字段/参数 last
} // 结束代码块

impl DeliveryStats { // 实现方法或特征
    fn record(&mut self, elapsed: Duration) { // 定义函数 record
        self.sequence = self.sequence.wrapping_add(1); // 赋值 self.sequence
        self.last = Some(( // 赋值 self.last
            Instant::now(), // 执行语句
            elapsed.as_millis().min(u64::MAX as u128) as u64, // 执行语句
        )); // 执行语句
    } // 结束代码块

    /// 每个已完成的批次最多消费一次。若在整个新鲜度窗口内反复保留同一条慢样本，
    /// 单次中继卡顿就会连续拉低多个自适应档位。
    fn take_slow(&mut self, now: Instant, frames_per_second: u32) -> bool { // 定义函数 take_slow
        if self.sequence == self.consumed_sequence { // 条件判断
            return false; // 返回结果
        } // 结束代码块
        self.consumed_sequence = self.sequence; // 赋值 self.consumed_sequence
        let Some((written_at, elapsed_ms)) = self.last else { // 绑定变量 Some
            return false; // 返回结果
        }; // 结束代码块
        now.duration_since(written_at) <= Duration::from_secs(2) // 执行语句
            && elapsed_ms.saturating_mul(u64::from(frames_per_second.max(1))) // 执行语句
                >= DELIVERY_SLOW_BUDGET // 执行语句
    } // 结束代码块
} // 结束代码块

impl HostLink { // 实现方法或特征
    fn new(wire: HostWire, session: SecureSession, plain_video: bool) -> Self { // 定义函数 new
        let (sink, incoming) = wire.ws.split(); // 解构绑定变量
        let session = Arc::new(Mutex::new(session)); // 绑定变量 session
        let (control_tx, control_rx) = mpsc::channel(HOST_CONTROL_QUEUE); // 解构绑定变量
        let (frame_tx, frame_rx) = mpsc::channel(VIDEO_QUEUE_DEPTH); // 解构绑定变量
        let (cursor_tx, cursor_rx) = latest::channel(); // 解构绑定变量
        let delivery_stats = Arc::new(Mutex::new(DeliveryStats::default())); // 绑定变量 delivery_stats
        let writer = spawn_host_writer( // 绑定变量 writer
            sink, // 传入或列举 sink
            session.clone(), // 执行语句
            control_rx, // 传入或列举 control_rx
            cursor_rx, // 传入或列举 cursor_rx
            frame_rx, // 传入或列举 frame_rx
            delivery_stats.clone(), // 执行语句
            plain_video, // 传入或列举 plain_video
        ); // 执行语句
        Self { // 构造或分支 Self
            session, // 传入或列举 session
            control_tx, // 传入或列举 control_tx
            frame_tx, // 传入或列举 frame_tx
            cursor_tx, // 传入或列举 cursor_tx
            delivery_stats, // 传入或列举 delivery_stats
            incoming, // 传入或列举 incoming
            writer, // 传入或列举 writer
        } // 结束代码块
    } // 结束代码块

    async fn send_host(&self, message: HostMessage) -> Result<()> { // 定义异步函数 send_host
        self.control_tx // 执行语句
            .send(HostOutbound::Message(message)) // 调用方法 send
            .await // 等待异步操作完成
            .map_err(|_| anyhow!("中继写队列已关闭")) // 错误处理与转换
    } // 结束代码块

    async fn send_raw(&self, message: Message) -> Result<()> { // 定义异步函数 send_raw
        self.control_tx // 执行语句
            .send(HostOutbound::Raw(message)) // 调用方法 send
            .await // 等待异步操作完成
            .map_err(|_| anyhow!("中继写队列已关闭")) // 错误处理与转换
    } // 结束代码块

    fn queue_frame(&self, batch: FrameBatch) -> Result<bool> { // 定义函数 queue_frame
        match self.frame_tx.try_send(batch) { // 模式匹配分支
            Ok(()) => Ok(false), // 返回成功结果
            Err(mpsc::error::TrySendError::Full(_)) => Ok(true), // 返回错误结果
            Err(mpsc::error::TrySendError::Closed(_)) => Err(anyhow!("中继帧写队列已关闭")), // 返回错误结果
        } // 结束代码块
    } // 结束代码块

    /// 光标位置按设计可丢弃：在写入器排空前已被新位置覆盖的旧位置不值得重发。
    fn queue_cursor(&self, messages: Vec<HostMessage>) -> Result<bool> { // 定义函数 queue_cursor
        self.cursor_tx // 执行语句
            .replace(messages) // 调用方法 replace
            .map_err(|_| anyhow!("中继光标队列已关闭")) // 错误处理与转换
    } // 结束代码块

    async fn recv_payload(&mut self) -> Result<Vec<u8>> { // 定义异步函数 recv_payload
        loop { // 持续循环
            let message = self // 绑定变量 message
                .incoming // 调用方法 incoming
                .next() // 调用方法 next
                .await // 等待异步操作完成
                .ok_or_else(|| anyhow!("中继连接已关闭"))??; // 错误处理与转换
            match message { // 模式匹配分支
                Message::Text(text) => { // 匹配分支处理
                    let parsed: RelayServerMessage = // 绑定变量 parsed
                        serde_json::from_str(text.as_str()).context("中继消息格式错误")?; // 字段/参数 serde_json
                    match parsed { // 模式匹配分支
                        RelayServerMessage::Payload { data } => return Ok(data), // 匹配分支处理
                        RelayServerMessage::PeerLeft => bail!("控制端已离开"), // 匹配分支处理
                        RelayServerMessage::Error { error } => bail!("中继错误: {error:?}"), // 匹配分支处理
                        _ => {} // 匹配分支处理
                    } // 结束代码块
                } // 结束代码块
                Message::Binary(data) => { // 匹配分支处理
                    if data.len() > aurora_proto::proto::MAX_WS_MESSAGE { // 条件判断
                        bail!("中继消息过大"); // 立即返回错误
                    } // 结束代码块
                    return Ok(data.to_vec()); // 返回结果
                } // 结束代码块
                Message::Ping(data) => self.send_raw(Message::Pong(data)).await?, // 匹配分支处理
                Message::Pong(_) | Message::Frame(_) => {} // 匹配分支处理
                Message::Close(_) => bail!("中继连接关闭"), // 匹配分支处理
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    async fn recv_control(&mut self) -> Result<ControlMessage> { // 定义异步函数 recv_control
        let payload = self.recv_payload().await?; // 绑定变量 payload
        let plain = self // 绑定变量 plain
            .session // 调用方法 session
            .lock() // 调用方法 lock
            .open(&payload) // 调用方法 open
            .map_err(|_| anyhow!("客户端消息解密失败"))?; // 错误处理与转换
        decode_control(&plain).map_err(Into::into) // 调用 decode_control
    } // 结束代码块
} // 结束代码块

impl Drop for HostLink { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        self.writer.abort(); // 执行语句
    } // 结束代码块
} // 结束代码块

fn spawn_host_writer( // 定义函数 spawn_host_writer
    mut sink: WsSink, // 执行语句
    session: Arc<Mutex<SecureSession>>, // 字段/参数 session
    mut control_rx: mpsc::Receiver<HostOutbound>, // 执行语句
    mut cursor_rx: latest::Receiver<Vec<HostMessage>>, // 执行语句
    mut frame_rx: mpsc::Receiver<FrameBatch>, // 执行语句
    delivery_stats: Arc<Mutex<DeliveryStats>>, // 字段/参数 delivery_stats
    plain_video: bool, // 字段/参数 plain_video
) -> tokio::task::JoinHandle<()> { // 执行语句
    tokio::spawn(async move { // 字段/参数 tokio
        loop { // 持续循环
            tokio::select! { // 字段/参数 tokio
                biased; // 执行语句
                outbound = control_rx.recv() => { // 匹配分支处理
                    let Some(outbound) = outbound else { // 绑定变量 Some
                        return; // 返回结果
                    }; // 结束代码块
                    if write_host_outbound(&mut sink, &session, outbound, plain_video) // 条件判断
                        .await // 等待异步操作完成
                        .is_err() // 调用方法 is_err
                    { // 开始代码块
                        return; // 返回结果
                    } // 结束代码块
                } // 结束代码块
                batch = cursor_rx.recv() => { // 匹配分支处理
                    let Some(batch) = batch else { // 绑定变量 Some
                        return; // 返回结果
                    }; // 结束代码块
                    for message in batch { // 遍历循环
                        if write_host_outbound( // 条件判断
                            &mut sink, // 执行语句
                            &session, // 执行语句
                            HostOutbound::Message(message), // 执行语句
                            plain_video, // 传入或列举 plain_video
                        ) // 结束代码块
                        .await // 等待异步操作完成
                        .is_err() // 调用方法 is_err
                        { // 开始代码块
                            return; // 返回结果
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
                batch = frame_rx.recv() => { // 匹配分支处理
                    let Some(batch) = batch else { // 绑定变量 Some
                        return; // 返回结果
                    }; // 结束代码块
                    let FrameBatch { // 绑定变量 FrameBatch
                        messages, // 传入或列举 messages
                        force_sealed, // 传入或列举 force_sealed
                        permit, // 传入或列举 permit
                    } = batch; // 赋值 }
                    let _permit = permit; // 绑定变量 _permit
                    let started = Instant::now(); // 绑定变量 started
                    for message in messages { // 遍历循环
                        // 必须在加密前确定顺序；Noise 要求严格按 nonce 顺序投递。
                        if let Ok(control) = control_rx.try_recv() { // 模式匹配条件分支
                            if feed_host_outbound(&mut sink, &session, control, plain_video) // 条件判断
                                .await // 等待异步操作完成
                                .is_err() // 调用方法 is_err
                            { // 开始代码块
                                return; // 返回结果
                            } // 结束代码块
                            if sink.flush().await.is_err() { // 条件判断
                                return; // 返回结果
                            } // 结束代码块
                        } // 结束代码块
                        if let Ok(cursor_batch) = cursor_rx.try_recv() { // 模式匹配条件分支
                            for cursor_msg in cursor_batch { // 遍历循环
                                if feed_host_outbound( // 条件判断
                                    &mut sink, // 执行语句
                                    &session, // 执行语句
                                    HostOutbound::Message(cursor_msg), // 执行语句
                                    plain_video, // 传入或列举 plain_video
                                ) // 结束代码块
                                .await // 等待异步操作完成
                                .is_err() // 调用方法 is_err
                                { // 开始代码块
                                    return; // 返回结果
                                } // 结束代码块
                            } // 结束代码块
                            if sink.flush().await.is_err() { // 条件判断
                                return; // 返回结果
                            } // 结束代码块
                        } // 结束代码块
                        let outbound = if force_sealed { // 绑定变量 outbound
                            HostOutbound::SealedVideo(message) // 执行语句
                        } else { // 否则分支
                            HostOutbound::Message(message) // 执行语句
                        }; // 结束代码块
                        if feed_host_outbound(&mut sink, &session, outbound, plain_video) // 条件判断
                            .await // 等待异步操作完成
                            .is_err() // 调用方法 is_err
                        { // 开始代码块
                            return; // 返回结果
                        } // 结束代码块
                    } // 结束代码块
                    if sink.flush().await.is_err() { // 条件判断
                        return; // 返回结果
                    } // 结束代码块
                    delivery_stats.lock().record(started.elapsed()); // 执行语句
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    }) // 结束代码块
} // 结束代码块

async fn feed_host_outbound( // 定义异步函数 feed_host_outbound
    sink: &mut WsSink, // 字段/参数 sink
    session: &Mutex<SecureSession>, // 字段/参数 session
    outbound: HostOutbound, // 字段/参数 outbound
    plain_video: bool, // 字段/参数 plain_video
) -> Result<()> { // 执行语句
    let (message, force_sealed) = match outbound { // 解构绑定变量
        HostOutbound::SealedVideo(message) => (message, true), // 匹配分支处理
        HostOutbound::Message(message) => (message, false), // 匹配分支处理
        HostOutbound::Raw(message) => { // 匹配分支处理
            sink.feed(message).await?; // 错误向上传播
            return Ok(()); // 返回结果
        } // 结束代码块
    }; // 结束代码块
    let plain = encode_host(&message)?; // 绑定变量 plain
    let wire = if plain_video { // 绑定变量 wire
        if message.is_video() && !force_sealed { // 条件判断
            tagged_payload(aurora_proto::proto::WIRE_PLAIN_TAG, &plain) // 调用 tagged_payload
        } else { // 否则分支
            tagged_payload(aurora_proto::proto::WIRE_SEALED_TAG, &session.lock().seal(&plain)?) // 调用 tagged_payload
        } // 结束代码块
    } else { // 否则分支
        // 旧版对端与之前一致，接收不带标签的密文。
        session.lock().seal(&plain)? // 错误向上传播
    }; // 结束代码块
    sink.feed(Message::Binary(Bytes::from(wire))).await?; // 错误向上传播
    Ok(()) // 返回成功结果
} // 结束代码块

async fn write_host_outbound( // 定义异步函数 write_host_outbound
    sink: &mut WsSink, // 字段/参数 sink
    session: &Mutex<SecureSession>, // 字段/参数 session
    outbound: HostOutbound, // 字段/参数 outbound
    plain_video: bool, // 字段/参数 plain_video
) -> Result<()> { // 执行语句
    feed_host_outbound(sink, session, outbound, plain_video).await?; // 调用 feed_host_outbound
    sink.flush().await?; // 错误向上传播
    Ok(()) // 返回成功结果
} // 结束代码块

fn tagged_payload(tag: u8, body: &[u8]) -> Vec<u8> { // 定义函数 tagged_payload
    let mut out = Vec::with_capacity(body.len() + 1); // 声明可变变量 out
    out.push(tag); // 执行语句
    out.extend_from_slice(body); // 执行语句
    out // 执行语句
} // 结束代码块

#[async_trait::async_trait] // 启用异步特征支持
impl MessageWire for HostWire { // 实现方法或特征
    async fn send(&mut self, data: Vec<u8>) -> std::result::Result<(), ProtoError> { // 定义异步函数 send
        self.send_payload(data) // 调用 send_payload
            .await // 等待异步操作完成
            .map_err(|err| ProtoError::Protocol(err.to_string())) // 错误处理与转换
    } // 结束代码块

    async fn recv(&mut self) -> std::result::Result<Vec<u8>, ProtoError> { // 定义异步函数 recv
        self.recv_payload() // 调用 recv_payload
            .await // 等待异步操作完成
            .map_err(|err| ProtoError::Protocol(err.to_string())) // 错误处理与转换
    } // 结束代码块
} // 结束代码块

fn set_status(sender: &watch::Sender<HostStatus>, status: HostStatus) { // 定义函数 set_status
    let _ = sender.send(status); // 绑定变量 _
} // 结束代码块

fn key_event_log_fields(event: &aurora_proto::proto::KeyEvent) -> (&'static str, usize) { // 定义函数 key_event_log_fields
    match event { // 模式匹配分支
        aurora_proto::proto::KeyEvent::Text { text } => ("text", text.chars().count()), // 匹配分支处理
        aurora_proto::proto::KeyEvent::Down { .. } => ("down", 0), // 匹配分支处理
        aurora_proto::proto::KeyEvent::Up { .. } => ("up", 0), // 匹配分支处理
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn websocket_urls_are_normalized() { // 定义函数 websocket_urls_are_normalized
        assert_eq!( // 断言校验结果
            websocket_url("127.0.0.1:8765").unwrap(), // 调用 websocket_url
            "ws://127.0.0.1:8765/ws" // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            websocket_url("192.168.1.10").unwrap(), // 调用 websocket_url
            "ws://192.168.1.10:8765/ws" // 执行语句
        ); // 执行语句
        assert_eq!(websocket_url("::1").unwrap(), "ws://[::1]:8765/ws"); // 断言校验结果
        assert_eq!( // 断言校验结果
            websocket_url("https://relay.example").unwrap(), // 调用 websocket_url
            "wss://relay.example/ws" // 执行语句
        ); // 执行语句
        assert!(websocket_url(" ").is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn config_validates_code_and_password() { // 定义函数 config_validates_code_and_password
        let mut config = HostConfig::default(); // 声明可变变量 config
        config.code = Some("123456789".into()); // 赋值 config.code
        config.password = Some("correct horse battery".into()); // 赋值 config.password
        assert!(config.validate().is_ok()); // 断言校验结果
        config.password = Some("123456789012".into()); // 赋值 config.password
        assert!(config.validate().is_ok()); // 断言校验结果
        config.password = Some("x".into()); // 赋值 config.password
        assert!(config.validate().is_ok()); // 断言校验结果
        config.password = Some("".into()); // 赋值 config.password
        assert!(config.validate().is_ok()); // 断言校验结果
        config.code = Some("bad".into()); // 赋值 config.code
        assert!(config.validate().is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn missing_credentials_are_generated() { // 定义函数 missing_credentials_are_generated
        let config = HostConfig::default(); // 绑定变量 config
        let code = config.effective_code(); // 绑定变量 code
        let password = config.effective_password(); // 绑定变量 password
        assert!(aurora_proto::proto::normalize_code(&code).is_ok()); // 断言校验结果
        assert!(aurora_proto::proto::validate_password(&password).is_ok()); // 断言校验结果
        assert_eq!(code.len(), aurora_proto::proto::SESSION_CODE_LEN); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn key_logs_never_include_text_contents() { // 定义函数 key_logs_never_include_text_contents
        let secret = aurora_proto::proto::KeyEvent::Text { // 绑定变量 secret
            text: "hunter2".into(), // 字段/参数 text
        }; // 结束代码块
        assert_eq!(key_event_log_fields(&secret), ("text", 7)); // 断言校验结果
        assert_eq!( // 断言校验结果
            key_event_log_fields(&aurora_proto::proto::KeyEvent::Down { key: "KeyA".into() }), // 调用 key_event_log_fields
            ("down", 0) // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn host_config_debug_redacts_password() { // 定义函数 host_config_debug_redacts_password
        let config = HostConfig { // 绑定变量 config
            password: Some("correct horse battery".into()), // 字段/参数 password
            ..HostConfig::default() // 链式调用
        }; // 结束代码块
        let output = format!("{config:?}"); // 绑定变量 output
        assert!(!output.contains("correct horse battery")); // 断言校验结果
        assert!(output.contains("<redacted>")); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn every_chunk_of_a_frame_shares_one_timestamp() { // 定义函数 every_chunk_of_a_frame_shares_one_timestamp
        let frame = CapturedFrame { // 绑定变量 frame
            monitor_id: 7, // 字段/参数 monitor_id
            timestamp_ms: 123_456, // 字段/参数 timestamp_ms
            width: 1280, // 字段/参数 width
            height: 720, // 字段/参数 height
            data: Arc::new(vec![0xAB; MAX_FRAME_CHUNK * 2 + 123]), // 字段/参数 data
            codec: Codec::Jpeg, // 字段/参数 codec
            capture_ms: 3, // 字段/参数 capture_ms
            encode_ms: 5, // 字段/参数 encode_ms
            produce_probe: true, // 字段/参数 produce_probe
            rect: None, // 字段/参数 rect
            delivery_permit: None, // 字段/参数 delivery_permit
            sensitive: false, // 字段/参数 sensitive
            is_keyframe: true, // 字段/参数 is_keyframe
        }; // 结束代码块
        let chunks = frame_chunks(42, 0, &frame, false).unwrap(); // 绑定变量 chunks
        assert_eq!(chunks.len(), 3); // 断言校验结果
        let mut assembler = aurora_proto::proto::FrameAssembler::new(); // 声明可变变量 assembler
        let mut assembled = None; // 声明可变变量 assembled
        for chunk in chunks { // 遍历循环
            if let HostMessage::FrameChunk { timestamp_ms, .. } = &chunk { // 模式匹配条件分支
                assert_eq!(*timestamp_ms, 123_456); // 断言校验结果
            } // 结束代码块
            if let Some(frame) = assembler.push(chunk, 0).unwrap() { // 模式匹配条件分支
                assembled = Some(frame); // 赋值 assembled
            } // 结束代码块
        } // 结束代码块
        assert_eq!(assembled.unwrap().data.as_slice(), frame.data.as_slice()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn partial_rect_frames_are_chunked_with_rect_metadata() { // 定义函数 partial_rect_frames_are_chunked_with_rect_metadata
        let rect = aurora_proto::proto::FrameRectInfo { // 绑定变量 rect
            frame_width: 1280, // 字段/参数 frame_width
            frame_height: 720, // 字段/参数 frame_height
            x: 320, // 字段/参数 x
            y: 256, // 字段/参数 y
            width: 128, // 字段/参数 width
            height: 128, // 字段/参数 height
        }; // 结束代码块
        let frame = CapturedFrame { // 绑定变量 frame
            monitor_id: 4, // 字段/参数 monitor_id
            timestamp_ms: 654_321, // 字段/参数 timestamp_ms
            width: 128, // 字段/参数 width
            height: 128, // 字段/参数 height
            data: Arc::new(vec![0xCD; MAX_FRAME_CHUNK + 7]), // 字段/参数 data
            codec: Codec::Jpeg, // 字段/参数 codec
            capture_ms: 2, // 字段/参数 capture_ms
            encode_ms: 1, // 字段/参数 encode_ms
            produce_probe: true, // 字段/参数 produce_probe
            rect: Some(rect), // 字段/参数 rect
            delivery_permit: None, // 字段/参数 delivery_permit
            sensitive: false, // 字段/参数 sensitive
            is_keyframe: false, // 字段/参数 is_keyframe
        }; // 结束代码块
        let chunks = frame_chunks(9, 2, &frame, false).unwrap(); // 绑定变量 chunks
        assert_eq!(chunks.len(), 2); // 断言校验结果
        let mut assembler = aurora_proto::proto::FrameAssembler::new(); // 声明可变变量 assembler
        let mut assembled = None; // 声明可变变量 assembled
        for chunk in chunks { // 遍历循环
            let HostMessage::FrameRect { // 绑定变量 HostMessage
                timestamp_ms, // 传入或列举 timestamp_ms
                keyframe, // 传入或列举 keyframe
                x, // 传入或列举 x
                y, // 传入或列举 y
                width, // 传入或列举 width
                height, // 传入或列举 height
                .. // 链式调用
            } = &chunk // 赋值 }
            else { // 否则分支
                panic!("partial update used the whole-frame variant"); // 异常终止或未实现分支
            }; // 结束代码块
            assert_eq!(*timestamp_ms, 654_321); // 断言校验结果
            assert!(!keyframe); // 断言校验结果
            assert_eq!((*x, *y, *width, *height), (320, 256, 128, 128)); // 断言校验结果
            if let Some(payload) = assembler.push(chunk, 0).unwrap() { // 模式匹配条件分支
                assembled = Some(payload); // 赋值 assembled
            } // 结束代码块
        } // 结束代码块
        let ready = assembled.unwrap(); // 绑定变量 ready
        assert_eq!(ready.data.as_slice(), frame.data.as_slice()); // 断言校验结果
        assert_eq!(ready.width, 128); // 断言校验结果
        assert_eq!(ready.height, 128); // 断言校验结果
        assert_eq!(ready.rect, Some(rect)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn plaintext_video_packs_large_frame_into_single_chunk() { // 定义函数 plaintext_video_packs_large_frame_into_single_chunk
        let frame = CapturedFrame { // 绑定变量 frame
            monitor_id: 1, // 字段/参数 monitor_id
            timestamp_ms: 99, // 字段/参数 timestamp_ms
            width: 1920, // 字段/参数 width
            height: 1080, // 字段/参数 height
            data: Arc::new(vec![0x77; 200 * 1024]), // 字段/参数 data
            codec: Codec::H264, // 字段/参数 codec
            capture_ms: 1, // 字段/参数 capture_ms
            encode_ms: 2, // 字段/参数 encode_ms
            produce_probe: false, // 字段/参数 produce_probe
            rect: None, // 字段/参数 rect
            delivery_permit: None, // 字段/参数 delivery_permit
            sensitive: false, // 字段/参数 sensitive
            is_keyframe: true, // 字段/参数 is_keyframe
        }; // 结束代码块
        let chunks = frame_chunks(1, 0, &frame, true).unwrap(); // 绑定变量 chunks
        assert_eq!(chunks.len(), 1); // 断言校验结果
        let mut assembler = aurora_proto::proto::FrameAssembler::new(); // 声明可变变量 assembler
        let assembled = assembler // 绑定变量 assembled
            .push(chunks.into_iter().next().unwrap(), 0) // 追加元素
            .unwrap() // 提取结果值
            .unwrap(); // 提取结果值
        assert_eq!(assembled.data.as_slice(), frame.data.as_slice()); // 断言校验结果

        // 敏感帧严格按 MAX_FRAME_CHUNK 分片以进行 Noise 加密封装。
        let sensitive = CapturedFrame { // 绑定变量 sensitive
            sensitive: true, // 字段/参数 sensitive
            ..frame // 链式调用
        }; // 结束代码块
        let sealed_chunks = frame_chunks(2, 0, &sensitive, true).unwrap(); // 绑定变量 sealed_chunks
        assert!(sealed_chunks.len() > 1); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn delivery_stats_consume_each_batch_once_and_ignore_stale_samples() { // 定义函数 delivery_stats_consume_each_batch_once_and_ignore_stale_samples
        let mut stats = DeliveryStats::default(); // 声明可变变量 stats
        let now = Instant::now(); // 绑定变量 now
        assert!(!stats.take_slow(now, 60)); // 断言校验结果

        stats.record(Duration::from_millis(11)); // 执行语句
        assert!(!stats.take_slow(Instant::now(), 60)); // 断言校验结果
        // 同一个已完成的批次不得再次压低自适应档位。
        assert!(!stats.take_slow(Instant::now(), 60)); // 断言校验结果

        stats.record(Duration::from_millis(31)); // 执行语句
        assert!(stats.take_slow(Instant::now(), 60)); // 断言校验结果
        assert!(!stats.take_slow(Instant::now(), 60)); // 断言校验结果

        let slow = Instant::now(); // 绑定变量 slow
        stats.record(Duration::from_millis(31)); // 执行语句
        assert!(!stats.take_slow(slow + Duration::from_secs(3), 60)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn p2p_ack_timeout_is_four_seconds() { // 定义函数 p2p_ack_timeout_is_four_seconds
        let now = Instant::now(); // 绑定变量 now
        let fresh = now.checked_sub(Duration::from_secs(3)).unwrap(); // 绑定变量 fresh
        let stale = now.checked_sub(Duration::from_secs(5)).unwrap(); // 绑定变量 stale
        assert!(!p2p_ack_expired(Some(fresh), now)); // 断言校验结果
        assert!(p2p_ack_expired(Some(stale), now)); // 断言校验结果
        assert!(p2p_ack_expired(None, now)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn dropped_full_frame_requests_resync_until_keyframe_is_queued() { // 定义函数 dropped_full_frame_requests_resync_until_keyframe_is_queued
        let mut pending_resync = false; // 声明可变变量 pending_resync
        // 整帧或局部帧被队列丢弃时都必须触发重同步。
        assert!(update_resync_state(&mut pending_resync, true, true)); // 断言校验结果
        assert!(pending_resync); // 断言校验结果
        // 后续局部帧或非关键帧成功入队不能清除重同步标记。
        assert!(!update_resync_state(&mut pending_resync, false, false)); // 断言校验结果
        assert!(pending_resync); // 断言校验结果
        // 完整关键帧成功入队后才清除重同步标记。
        assert!(!update_resync_state(&mut pending_resync, false, true)); // 断言校验结果
        assert!(!pending_resync); // 断言校验结果
        // 局部帧被丢弃同样触发重同步。
        assert!(update_resync_state(&mut pending_resync, true, false)); // 断言校验结果
        assert!(pending_resync); // 断言校验结果
    } // 结束代码块
} // 结束代码块
