//! 桌面与 Android 主界面控制器（AuroraApp）（对应 Java 工程中的 `com.aurora.client.controller.gui` 包）。

use std::{ // 引入模块 std::
    collections::{HashMap, HashSet}, // 字段/参数 collections
    sync::Arc, // 字段/参数 sync
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use aurora_client_core::{ // 引入模块 aurora_client_core::
    config::host_config::{HostConfig, HostStatus}, // 字段/参数 config
    contract::{ // 字段/参数 contract
        accepts_frame, partial_frame_is_contiguous, BackgroundConfig, ControllerCommand, // 执行语句
        ControllerConfig, ControllerEvent, ControllerSnapshot, ControllerStatus, CursorState, // 构造或分支 ControllerConfig
        FileDirection, FrameImage, FramePacket, MonitorSnapshot, NoticeSnapshot, RemoteFrame, // 构造或分支 FileDirection
        RouteInfo, ShareSnapshot, TransportStats, TrayAction, UiCommand, UiSnapshot, // 构造或分支 RouteInfo
    }, // 结束代码块
    repository::settings_repository::{Settings, UiMaterial, UiSkin}, // 字段/参数 repository
}; // 结束代码块
use aurora_proto::proto::{ // 引入模块 aurora_proto::proto::
    generate_password, generate_session_code, KeyEvent, MouseButton, MouseEventKind, QualityUpdate, // 执行语句
}; // 结束代码块
use bytes::Bytes; // 引入模块 bytes::Bytes
use eframe::egui::{ // 引入模块 eframe::egui::
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, NumExt, Rect, // 执行语句
    RichText, Sense, Stroke, Vec2, // 构造或分支 RichText
}; // 结束代码块
use zeroize::Zeroize; // 引入模块 zeroize::Zeroize

use crate::input_mapper::{key_event_from_key, modifier_events, shortcut_modifier_active}; // 引入模块 crate::input_mapper::
use crate::services::{ // 引入模块 crate::services::
    AuroraBackend, BackgroundHandle, ControllerHandle, HostHandle, NativeCursorHandle, TrayHandle, // 构造或分支 AuroraBackend
}; // 结束代码块
use crate::theme; // 引入模块 crate::theme
use crate::ui::{ // 引入模块 crate::ui::
    background::{FrostGlassBackground, StarMistBackground}, // 字段/参数 background
    glass, icons, widgets, // 执行语句
}; // 结束代码块

#[derive(Debug, Clone, PartialEq)] // 派生常用特征实现
enum RelayStatus { // 定义枚举 RelayStatus
    NotConfigured, // 构造或分支 NotConfigured
    Connected, // 构造或分支 Connected
    Disconnected(String), // 调用 Disconnected
    Checking, // 构造或分支 Checking
} // 结束代码块

impl std::fmt::Display for RelayStatus { // 实现方法或特征
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { // 定义函数 fmt
        match self { // 模式匹配分支
            Self::NotConfigured => write!(f, "未配置中继"), // 匹配分支处理
            Self::Connected => write!(f, "中继已连接"), // 匹配分支处理
            Self::Disconnected(reason) => write!(f, "{}", reason), // 匹配分支处理
            Self::Checking => write!(f, "正在检测中继…"), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

// 由 build.rs 生成：docs/USER_GUIDE.md 与 docs/DEPLOYMENT.md 的完整内容。
include!(concat!(env!("OUT_DIR"), "/embedded_docs.rs")); // 执行语句

#[derive(Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
enum Page { // 定义枚举 Page
    Connect, // 构造或分支 Connect
    Settings, // 构造或分支 Settings
    Help, // 构造或分支 Help
} // 结束代码块

struct RemoteNv12Frame { // 定义结构体 RemoteNv12Frame
    seq: u64, // 字段/参数 seq
    width: u32, // 字段/参数 width
    height: u32, // 字段/参数 height
    data: std::sync::Arc<Vec<u8>>, // 字段/参数 data
} // 结束代码块

struct RemoteView { // 定义结构体 RemoteView
    texture: Option<egui::TextureHandle>, // 字段/参数 texture
    nv12: Option<RemoteNv12Frame>, // 字段/参数 nv12
    size: [usize; 2], // 字段/参数 size
    /// 纹理镜像所对应的合成 RGBA 画布。局部更新会先写入此处，
    /// 再仅将变更区域重新上传至 GPU。
    canvas: Vec<u8>, // 字段/参数 canvas
    canvas_size: Option<[usize; 2]>, // 字段/参数 canvas_size
    last_seq: u64, // 字段/参数 last_seq
    last_frame_at: Option<Instant>, // 字段/参数 last_frame_at
    jpeg_bytes: usize, // 字段/参数 jpeg_bytes
    fps_estimate: f32, // 字段/参数 fps_estimate
    bandwidth_kbps: f32, // 字段/参数 bandwidth_kbps
    latency_ms: Option<u32>, // 字段/参数 latency_ms
    command_monitor: u32, // 字段/参数 command_monitor
    displayed_monitor: Option<u32>, // 字段/参数 displayed_monitor
    remote_monitors: Vec<aurora_proto::proto::MonitorInfo>, // 字段/参数 remote_monitors
    cursor: Option<CursorState>, // 字段/参数 cursor
    cursor_shapes: HashMap<u64, CursorSprite>, // 字段/参数 cursor_shapes
    last_cursor_shape_hash: Option<u64>, // 字段/参数 last_cursor_shape_hash
    cursor_shape_req: Option<(u64, Instant)>, // 字段/参数 cursor_shape_req
    resync_requested_at: Option<Instant>, // 字段/参数 resync_requested_at
    resync_due: bool, // 字段/参数 resync_due
    /// 被控端正处于 Windows Winlogon 安全桌面。除非受信任的服务助手处于
    /// 活跃状态，否则常规画面捕获与输入注入无法跨越该会话边界。
    secure_desktop: bool, // 字段/参数 secure_desktop
    secure_interactive: bool, // 字段/参数 secure_interactive
    secure_reason: String, // 字段/参数 secure_reason
    /// 局部补丁无法恢复因丢帧或解码失败而丢失的像素。
    /// 在下一个完整关键帧到达前，保持保留画布不变。
    awaiting_keyframe: bool, // 字段/参数 awaiting_keyframe
    /// 最近一次把合成画面同步给本机浏览器 UI 的时间。局部帧也同步，
    /// 但按节流上限合并，避免回环编码占用过多 CPU。
    last_browser_publish: Option<Instant>, // 字段/参数 last_browser_publish
} // 结束代码块

/// 已解码的光标字形及其（按需惰性上传的）GPU 纹理。
struct CursorSprite { // 定义结构体 CursorSprite
    width: u16, // 字段/参数 width
    height: u16, // 字段/参数 height
    hotspot_x: u16, // 字段/参数 hotspot_x
    hotspot_y: u16, // 字段/参数 hotspot_y
    rgba: Vec<u8>, // 字段/参数 rgba
    texture: Option<egui::TextureHandle>, // 字段/参数 texture
} // 结束代码块

#[derive(Clone)] // 派生常用特征实现
struct FileOfferView { // 定义结构体 FileOfferView
    transfer_id: u32, // 字段/参数 transfer_id
    name: String, // 字段/参数 name
    size: u64, // 字段/参数 size
} // 结束代码块

#[derive(Clone)] // 派生常用特征实现
struct FileTransferView { // 定义结构体 FileTransferView
    transfer_id: u32, // 字段/参数 transfer_id
    direction: FileDirection, // 字段/参数 direction
    name: String, // 字段/参数 name
    transferred: u64, // 字段/参数 transferred
    total: u64, // 字段/参数 total
    status: String, // 字段/参数 status
    path: Option<std::path::PathBuf>, // 字段/参数 path
} // 结束代码块

struct NoticeView { // 定义结构体 NoticeView
    id: u64, // 字段/参数 id
    at: Instant, // 字段/参数 at
    text: String, // 字段/参数 text
    color: Color32, // 字段/参数 color
} // 结束代码块

impl RemoteView { // 实现方法或特征
    fn has_picture(&self) -> bool { // 定义函数 has_picture
        self.nv12.is_some() || self.texture.is_some() // 执行语句
    } // 结束代码块

    fn picture_size(&self) -> Option<Vec2> { // 定义函数 picture_size
        if let Some(nv12) = &self.nv12 { // 模式匹配条件分支
            Some(Vec2::new(nv12.width as f32, nv12.height as f32)) // 构造有值选项
        } else { // 否则分支
            self.texture.as_ref().map(|texture| texture.size_vec2()) // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl Default for RemoteView { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            texture: None, // 字段/参数 texture
            nv12: None, // 字段/参数 nv12
            size: [0, 0], // 字段/参数 size
            canvas: Vec::new(), // 字段/参数 canvas
            canvas_size: None, // 字段/参数 canvas_size
            last_seq: 0, // 字段/参数 last_seq
            last_frame_at: None, // 字段/参数 last_frame_at
            jpeg_bytes: 0, // 字段/参数 jpeg_bytes
            fps_estimate: 0.0, // 字段/参数 fps_estimate
            bandwidth_kbps: 0.0, // 字段/参数 bandwidth_kbps
            latency_ms: None, // 字段/参数 latency_ms
            command_monitor: 0, // 字段/参数 command_monitor
            displayed_monitor: None, // 字段/参数 displayed_monitor
            remote_monitors: Vec::new(), // 字段/参数 remote_monitors
            cursor: None, // 字段/参数 cursor
            cursor_shapes: HashMap::new(), // 字段/参数 cursor_shapes
            last_cursor_shape_hash: None, // 字段/参数 last_cursor_shape_hash
            cursor_shape_req: None, // 字段/参数 cursor_shape_req
            resync_requested_at: None, // 字段/参数 resync_requested_at
            resync_due: false, // 字段/参数 resync_due
            secure_desktop: false, // 字段/参数 secure_desktop
            secure_interactive: false, // 字段/参数 secure_interactive
            secure_reason: String::new(), // 字段/参数 secure_reason
            awaiting_keyframe: true, // 字段/参数 awaiting_keyframe
            last_browser_publish: None, // 字段/参数 last_browser_publish
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 将已解码的局部补丁（RGBA8，patch_width x patch_height）复制到保留画布中
/// 对应的画布空间偏移处。越界或尺寸不足的补丁会被直接拒绝，避免污染画布。
fn blit_rgba( // 定义函数 blit_rgba
    canvas: &mut [u8], // 字段/参数 canvas
    canvas_size: [usize; 2], // 字段/参数 canvas_size
    x: u32, // 字段/参数 x
    y: u32, // 字段/参数 y
    patch_width: u32, // 字段/参数 patch_width
    patch_height: u32, // 字段/参数 patch_height
    patch: &[u8], // 字段/参数 patch
) -> bool { // 执行语句
    let [canvas_width, canvas_height] = canvas_size; // 解构绑定变量
    let (x, y) = (x as usize, y as usize); // 解构绑定变量
    let (patch_width, patch_height) = (patch_width as usize, patch_height as usize); // 解构绑定变量
    let row_bytes = patch_width.saturating_mul(4); // 绑定变量 row_bytes
    if patch_width == 0 // 条件判断
        || patch_height == 0 // 执行语句
        || patch.len() < row_bytes.saturating_mul(patch_height) // 执行语句
        || x.saturating_add(patch_width) > canvas_width // 执行语句
        || y.saturating_add(patch_height) > canvas_height // 执行语句
    { // 开始代码块
        log::warn!( // 字段/参数 log
            "remote patch out of canvas bounds; dropped \
             (canvas {}x{} patch at {x},{y} size {patch_width}x{patch_height})", // 执行语句
            canvas_width, // 传入或列举 canvas_width
            canvas_height, // 传入或列举 canvas_height
        ); // 执行语句
        return false; // 返回结果
    } // 结束代码块
    for row in 0..patch_height { // 遍历循环
        let source = row * row_bytes; // 绑定变量 source
        let target = (y + row) * canvas_width * 4 + x * 4; // 绑定变量 target
        canvas[target..target + row_bytes].copy_from_slice(&patch[source..source + row_bytes]); // 执行语句
    } // 结束代码块
    true // 布尔常量值
} // 结束代码块

/// 从一次事件排空批次里选最终要上屏的帧序列。
///
/// 中继与 P2P 两条路径的到达顺序不保证，关键帧重建整块画布、局部帧
/// 只补一个区域：以最新关键帧为基准，保留其后的全部局部帧并按序号
/// 排序。任一局部帧都不能丢，否则对应区域会一直保留陈旧像素直到下次
/// 关键帧。序号不大于关键帧的局部帧内容已被覆盖，不再上屏。
fn select_batch_frames( // 定义函数 select_batch_frames
    best_full: Option<RemoteFrame>, // 字段/参数 best_full
    mut partials: Vec<RemoteFrame>, // 执行语句
) -> Vec<RemoteFrame> { // 执行语句
    let base_seq = best_full.as_ref().map(|frame| frame.seq); // 绑定变量 base_seq
    partials.retain(|frame| base_seq.is_none_or(|seq| frame.seq > seq)); // 执行语句
    partials.sort_by_key(|frame| frame.seq); // 执行语句
    partials.dedup_by_key(|frame| frame.seq); // 执行语句

    let mut pending = Vec::with_capacity(partials.len() + usize::from(best_full.is_some())); // 声明可变变量 pending
    if let Some(frame) = best_full { // 模式匹配条件分支
        pending.push(frame); // 执行语句
    } // 结束代码块
    pending.extend(partials); // 执行语句
    pending // 执行语句
} // 结束代码块

/// 判断是否允许将局部帧合成到保留画布上。
///
/// 仅靠序号连续性并不足够：在发生队列溢出或解码失败后，客户端会刻意
/// 停止应用局部帧，直到完整的下一关键帧重建基准画布。
fn partial_patch_can_apply( // 定义函数 partial_patch_can_apply
    last_seq: u64, // 字段/参数 last_seq
    seq: u64, // 字段/参数 seq
    has_canvas: bool, // 字段/参数 has_canvas
    awaiting_keyframe: bool, // 字段/参数 awaiting_keyframe
) -> bool { // 执行语句
    has_canvas // 执行语句
        && !awaiting_keyframe // 执行语句
        && last_seq != 0 // 执行语句
        && partial_frame_is_contiguous(last_seq, seq) // 执行语句
} // 结束代码块

pub struct AuroraApp { // 定义结构体 AuroraApp
    backend: Arc<dyn AuroraBackend>, // 字段/参数 backend
    page: Page, // 字段/参数 page
    settings: Settings, // 字段/参数 settings
    settings_dirty_since: Option<Instant>, // 字段/参数 settings_dirty_since
    code_input: String, // 字段/参数 code_input
    password_input: String, // 字段/参数 password_input
    show_password: bool, // 字段/参数 show_password
    connect_error: Option<String>, // 字段/参数 connect_error
    connect_started_at: Option<Instant>, // 字段/参数 connect_started_at
    show_share_password: bool, // 字段/参数 show_share_password
    session: Option<Box<dyn ControllerHandle>>, // 字段/参数 session
    repaint_ctx: egui::Context, // 字段/参数 repaint_ctx
    status: ControllerStatus, // 字段/参数 status
    transport: Option<TransportStats>, // 字段/参数 transport
    route: Option<RouteInfo>, // 字段/参数 route
    remote: RemoteView, // 字段/参数 remote
    remote_fullscreen: bool, // 字段/参数 remote_fullscreen
    /// 最近一次记忆的当前显示器逻辑尺寸，用于跨显示器拖动时的窗口适配。
    monitor_size: Option<Vec2>, // 字段/参数 monitor_size
    /// 首个可见帧后完成一次窗口尺寸适配，避免与用户手动缩放打架。
    window_fit_done: bool, // 字段/参数 window_fit_done
    share_code: String, // 字段/参数 share_code
    share_password: String, // 字段/参数 share_password
    share_password_draft: String, // 字段/参数 share_password_draft
    share_running: bool, // 字段/参数 share_running
    share_message: String, // 字段/参数 share_message
    #[cfg(not(target_os = "android"))] // 条件编译属性
    host_session: Option<Box<dyn HostHandle>>, // 字段/参数 host_session
    #[cfg(not(target_os = "android"))] // 条件编译属性
    host_status: Option<HostStatus>, // 字段/参数 host_status
    mask_secrets: bool, // 字段/参数 mask_secrets
    notices: Vec<NoticeView>, // 字段/参数 notices
    notice_seq: u64, // 字段/参数 notice_seq
    last_modifiers: egui::Modifiers, // 字段/参数 last_modifiers
    last_pointer_sent: Option<(u32, f64, f64)>, // 字段/参数 last_pointer_sent
    last_pointer_sent_at: Option<Instant>, // 字段/参数 last_pointer_sent_at
    pending_pointer_move: Option<(u32, f64, f64)>, // 字段/参数 pending_pointer_move
    pressed_mouse: [bool; 3], // 字段/参数 pressed_mouse
    held_keys: HashSet<egui::Key>, // 字段/参数 held_keys
    file_window_open: bool, // 字段/参数 file_window_open
    file_upload_path: String, // 字段/参数 file_upload_path
    file_offers: Vec<FileOfferView>, // 字段/参数 file_offers
    file_transfers: Vec<FileTransferView>, // 字段/参数 file_transfers
    star_mist_background: StarMistBackground, // 字段/参数 star_mist_background
    frost_background: FrostGlassBackground, // 字段/参数 frost_background
    window_hwnd: Option<isize>, // 字段/参数 window_hwnd
    native_cursor: Box<dyn NativeCursorHandle>, // 字段/参数 native_cursor
    native_cursor_used_this_frame: bool, // 字段/参数 native_cursor_used_this_frame
    native_cursor_used_prev_frame: bool, // 字段/参数 native_cursor_used_prev_frame
    applied_material: UiMaterial, // 字段/参数 applied_material
    applied_skin: UiSkin, // 字段/参数 applied_skin
    background_runtime: Box<dyn BackgroundHandle>, // 字段/参数 background_runtime
    background_config: BackgroundConfig, // 字段/参数 background_config
    #[cfg(not(target_os = "android"))] // 条件编译属性
    tray: Option<Box<dyn TrayHandle>>, // 字段/参数 tray
    window_hidden: bool, // 字段/参数 window_hidden
    window_hidden_since: Option<Instant>, // 字段/参数 window_hidden_since
    quit_requested: bool, // 字段/参数 quit_requested
    quit_confirm_open: bool, // 字段/参数 quit_confirm_open
    last_snapshot_at: Instant, // 字段/参数 last_snapshot_at
    relay_setup_needed: bool, // 字段/参数 relay_setup_needed
    relay_setup_url: String, // 字段/参数 relay_setup_url
    relay_setup_testing: bool, // 字段/参数 relay_setup_testing
    relay_setup_error: Option<String>, // 字段/参数 relay_setup_error
    relay_test_rx: Option<std::sync::mpsc::Receiver<Result<(), String>>>, // 字段/参数 relay_test_rx
    relay_status: RelayStatus, // 字段/参数 relay_status
    relay_health_rx: Option<std::sync::mpsc::Receiver<Result<(), String>>>, // 字段/参数 relay_health_rx
    relay_health_retry_at: Option<Instant>, // 字段/参数 relay_health_retry_at
    relay_health_attempt: u32, // 字段/参数 relay_health_attempt
    #[cfg(not(target_os = "android"))] // 条件编译属性
    wgpu_nv12_enabled: bool, // 字段/参数 wgpu_nv12_enabled
    #[allow(dead_code)] // 忽略指定编译警告
    gpu_adapter_label: Option<String>, // 字段/参数 gpu_adapter_label
} // 结束代码块

impl AuroraApp { // 实现方法或特征
    pub fn new( // 定义公开函数 new
        cc: &eframe::CreationContext<'_>, // 字段/参数 cc
        backend: Arc<dyn AuroraBackend>, // 字段/参数 backend
        start_hidden: bool, // 字段/参数 start_hidden
    ) -> Self { // 执行语句
        let settings = Settings::load(); // 绑定变量 settings
        #[cfg(not(target_os = "android"))] // 条件编译属性
        backend.request_startup_permissions( // 执行语句
            true, // 布尔常量值
            settings.allow_input, // 执行语句
            settings.allow_input && settings.elevate_input, // 执行语句
        ); // 执行语句
        let relay_setup_needed = settings.relay_url.trim().is_empty(); // 绑定变量 relay_setup_needed
        theme::apply(&cc.egui_ctx, settings.ui_skin); // 字段/参数 theme
        let window_hwnd = theme::apply_window_material(cc, settings.ui_material, settings.ui_skin); // 绑定变量 window_hwnd
        let mut native_cursor = backend.create_native_cursor(); // 声明可变变量 native_cursor
        if let Some(hwnd) = window_hwnd { // 模式匹配条件分支
            native_cursor.attach(hwnd); // 执行语句
        } // 结束代码块
        let applied_material = settings.ui_material; // 绑定变量 applied_material
        let applied_skin = settings.ui_skin; // 绑定变量 applied_skin
        let background_config = BackgroundConfig::from_settings(&settings); // 绑定变量 background_config
        let repaint_ctx = cc.egui_ctx.clone(); // 绑定变量 repaint_ctx
        let background = backend.start_background( // 绑定变量 background
            background_config.clone(), // 执行语句
            Arc::new(move || repaint_ctx.request_repaint()), // 执行语句
        ); // 执行语句
        let share_code = if settings.keep_share_session && !settings.share_code.is_empty() { // 绑定变量 share_code
            settings.share_code.clone() // 执行语句
        } else { // 否则分支
            generate_session_code() // 调用 generate_session_code
        }; // 结束代码块
        let share_password = if settings.keep_share_session && !settings.share_code.is_empty() { // 绑定变量 share_password
            settings.share_password.clone() // 执行语句
        } else { // 否则分支
            generate_password() // 调用 generate_password
        }; // 结束代码块
        let share_password_draft = share_password.clone(); // 绑定变量 share_password_draft
        #[cfg(not(target_os = "android"))] // 条件编译属性
        let tray_repaint_ctx = cc.egui_ctx.clone(); // 绑定变量 tray_repaint_ctx
        #[cfg(not(target_os = "android"))] // 条件编译属性
        let tray = settings // 绑定变量 tray
            .tray_enabled // 调用方法 tray_enabled
            .then(|| backend.create_tray(Arc::new(move || tray_repaint_ctx.request_repaint()))) // 调用方法 then
            .flatten(); // 调用方法 flatten
        #[cfg(not(target_os = "android"))] // 条件编译属性
        let (wgpu_nv12_enabled, gpu_adapter_label) = backend.init_nv12_renderer(cc); // 解构绑定变量
        #[cfg(target_os = "android")] // 条件编译属性
        let gpu_adapter_label: Option<String> = None; // 绑定变量 gpu_adapter_label
        let mut app = Self { // 声明可变变量 app
            backend, // 传入或列举 backend
            page: initial_page(), // 字段/参数 page
            settings, // 传入或列举 settings
            settings_dirty_since: None, // 字段/参数 settings_dirty_since
            code_input: String::new(), // 字段/参数 code_input
            password_input: String::new(), // 字段/参数 password_input
            show_password: false, // 字段/参数 show_password
            connect_error: None, // 字段/参数 connect_error
            connect_started_at: None, // 字段/参数 connect_started_at
            show_share_password: false, // 字段/参数 show_share_password
            session: None, // 字段/参数 session
            repaint_ctx: cc.egui_ctx.clone(), // 字段/参数 repaint_ctx
            status: ControllerStatus::Stopped("尚未连接".into()), // 字段/参数 status
            transport: None, // 字段/参数 transport
            route: None, // 字段/参数 route
            remote: RemoteView::default(), // 字段/参数 remote
            remote_fullscreen: false, // 字段/参数 remote_fullscreen
            monitor_size: None, // 字段/参数 monitor_size
            window_fit_done: false, // 字段/参数 window_fit_done
            share_code, // 传入或列举 share_code
            share_password, // 传入或列举 share_password
            share_password_draft, // 传入或列举 share_password_draft
            share_running: false, // 字段/参数 share_running
            share_message: "被控端正在启动，启动完成后把会话码和密码发给对方。".into(), // 字段/参数 share_message
            #[cfg(not(target_os = "android"))] // 条件编译属性
            host_session: None, // 字段/参数 host_session
            #[cfg(not(target_os = "android"))] // 条件编译属性
            host_status: None, // 字段/参数 host_status
            mask_secrets: std::env::var_os("AURORA_MASK_SECRETS").is_some(), // 字段/参数 mask_secrets
            notices: Vec::new(), // 字段/参数 notices
            notice_seq: 0, // 字段/参数 notice_seq
            last_modifiers: egui::Modifiers::default(), // 字段/参数 last_modifiers
            last_pointer_sent: None, // 字段/参数 last_pointer_sent
            last_pointer_sent_at: None, // 字段/参数 last_pointer_sent_at
            pending_pointer_move: None, // 字段/参数 pending_pointer_move
            pressed_mouse: [false; 3], // 字段/参数 pressed_mouse
            held_keys: HashSet::new(), // 字段/参数 held_keys
            file_window_open: false, // 字段/参数 file_window_open
            file_upload_path: String::new(), // 字段/参数 file_upload_path
            file_offers: Vec::new(), // 字段/参数 file_offers
            file_transfers: Vec::new(), // 字段/参数 file_transfers
            star_mist_background: StarMistBackground::default(), // 字段/参数 star_mist_background
            frost_background: FrostGlassBackground::default(), // 字段/参数 frost_background
            window_hwnd, // 传入或列举 window_hwnd
            native_cursor, // 传入或列举 native_cursor
            native_cursor_used_this_frame: false, // 字段/参数 native_cursor_used_this_frame
            native_cursor_used_prev_frame: false, // 字段/参数 native_cursor_used_prev_frame
            applied_material, // 传入或列举 applied_material
            applied_skin, // 传入或列举 applied_skin
            background_runtime: background, // 字段/参数 background_runtime
            background_config, // 传入或列举 background_config
            #[cfg(not(target_os = "android"))] // 条件编译属性
            tray, // 传入或列举 tray
            window_hidden: start_hidden, // 字段/参数 window_hidden
            window_hidden_since: None, // 字段/参数 window_hidden_since
            quit_requested: false, // 字段/参数 quit_requested
            quit_confirm_open: false, // 字段/参数 quit_confirm_open
            last_snapshot_at: Instant::now() - Duration::from_secs(1), // 字段/参数 last_snapshot_at
            relay_setup_needed, // 传入或列举 relay_setup_needed
            relay_setup_url: String::new(), // 字段/参数 relay_setup_url
            relay_setup_testing: false, // 字段/参数 relay_setup_testing
            relay_setup_error: None, // 字段/参数 relay_setup_error
            relay_test_rx: None, // 字段/参数 relay_test_rx
            relay_status: RelayStatus::NotConfigured, // 字段/参数 relay_status
            relay_health_rx: None, // 字段/参数 relay_health_rx
            relay_health_retry_at: None, // 字段/参数 relay_health_retry_at
            relay_health_attempt: 0, // 字段/参数 relay_health_attempt
            #[cfg(not(target_os = "android"))] // 条件编译属性
            wgpu_nv12_enabled, // 传入或列举 wgpu_nv12_enabled
            gpu_adapter_label, // 传入或列举 gpu_adapter_label
        }; // 结束代码块
        if app.settings.keep_share_session && app.settings.share_code.is_empty() { // 条件判断
            app.settings.share_code = app.share_code.clone(); // 赋值 app.settings.share_code
            app.settings.share_password = app.share_password.clone(); // 赋值 app.settings.share_pa...
            app.schedule_save(); // 执行语句
        } // 结束代码块
        if start_hidden { // 条件判断
            // 以后台工作进程启动：最小化占用且不显示任务栏按钮。使用最小化
            // （而非 SW_HIDE）可保持 egui 的重绘循环存活，使热键和浏览器命令
            // 仍能正常送达应用。
            app.backend.set_native_taskbar_visibility(app.window_hwnd, false); // 执行语句
            cc.egui_ctx // 执行语句
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true)); // 调用方法 send_viewport_cmd
            app.window_hidden_since = Some(Instant::now()); // 赋值 app.window_hidden_since
        } // 结束代码块
        // "允许被控"默认开启：随客户端一同启动被控引擎，使本机在应用就绪后
        // 即可被连接。
        #[cfg(not(target_os = "android"))] // 条件编译属性
        app.start_host(); // 执行语句
        app // 执行语句
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn poll_host(&mut self) { // 定义函数 poll_host
        let Some(_session) = self.host_session.as_ref() else { // 绑定变量 Some
            // 被控端不再运行中，尝试自动重新启动
            if self.share_running && !self.quit_requested { // 条件判断
                self.start_host(); // 调用 start_host
            } // 结束代码块
            return; // 返回结果
        }; // 结束代码块
        let current = self.host_session.as_mut().and_then(|session| session.poll_status()); // 绑定变量 current
        if let Some(current) = current { // 模式匹配条件分支
            self.share_message = match &current { // 赋值 self.share_message
                HostStatus::Starting => "正在启动被控端…".into(), // 匹配分支处理
                HostStatus::WaitingPeer { .. } => "被控端已就绪，正在等待主控端连接。".into(), // 匹配分支处理
                HostStatus::Connected { peer } => { // 匹配分支处理
                    format!("主控端 {peer} 已连接，正在共享屏幕。") // 格式化字符串
                } // 结束代码块
                HostStatus::Locked { remaining_secs } => { // 匹配分支处理
                    format!("被控端已因多次密码错误锁定，{remaining_secs} 秒后重试。") // 格式化字符串
                } // 结束代码块
                HostStatus::Error(error) => format!("被控端错误：{error}"), // 匹配分支处理
                HostStatus::Stopped => { // 匹配分支处理
                    // 被控端意外停止，自动重新启动
                    if !self.quit_requested { // 条件判断
                        self.host_session = None; // 赋值 self.host_session
                        self.start_host(); // 调用 start_host
                    } // 结束代码块
                    return; // 返回结果
                } // 结束代码块
            }; // 结束代码块
            self.host_status = Some(current); // 赋值 self.host_status
        } // 结束代码块
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn start_host(&mut self) { // 定义函数 start_host
        if self.settings.relay_url.trim().is_empty() { // 条件判断
            self.relay_setup_needed = true; // 赋值 self.relay_setup_needed
            return; // 返回结果
        } // 结束代码块
        let config = HostConfig { // 绑定变量 config
            relay_url: self.settings.relay_url.clone(), // 字段/参数 relay_url
            code: Some(self.share_code.clone()), // 字段/参数 code
            password: Some(self.share_password.clone()), // 字段/参数 password
            device_name: self.settings.display_name.clone(), // 字段/参数 device_name
            monitor_id: None, // 字段/参数 monitor_id
            quality: self.settings.quality, // 字段/参数 quality
            max_width: self.settings.max_width, // 字段/参数 max_width
            target_fps: self.settings.target_fps, // 字段/参数 target_fps
            allow_input: self.settings.allow_input, // 字段/参数 allow_input
            elevate_input: self.settings.elevate_input, // 字段/参数 elevate_input
            allow_clipboard: self.settings.allow_clipboard_text // 字段/参数 allow_clipboard
                || self.settings.allow_clipboard_image, // 执行语句
            record_dir: None, // 字段/参数 record_dir
            file_receive_dir: self // 字段/参数 file_receive_dir
                .settings // 调用方法 settings
                .allow_file_transfer // 调用方法 allow_file_transfer
                .then(|| std::path::PathBuf::from(self.settings.file_download_dir.clone())), // 调用方法 then
            file_share_dir: self // 字段/参数 file_share_dir
                .settings // 调用方法 settings
                .allow_file_transfer // 调用方法 allow_file_transfer
                .then(|| std::path::PathBuf::from(self.settings.file_share_dir.clone())) // 调用方法 then
                .filter(|path| !path.as_os_str().is_empty()), // 按条件过滤
            // 接收文件不限总量。
            file_receive_quota_bytes: None, // 字段/参数 file_receive_quota_bytes
            p2p_server: self.derive_p2p(), // 字段/参数 p2p_server
        }; // 结束代码块
        match self.backend.start_host(config) { // 模式匹配分支
            Ok(session) => { // 返回成功结果
                self.share_code = session.code().to_string(); // 赋值 self.share_code
                replace_secret(&mut self.share_password, session.password().to_string()); // 调用 replace_secret
                replace_secret(&mut self.share_password_draft, self.share_password.clone()); // 调用 replace_secret
                self.host_status = Some(HostStatus::Starting); // 赋值 self.host_status
                self.share_running = true; // 赋值 self.share_running
                self.share_message = "被控引擎已启动，正在注册房间…".into(); // 赋值 self.share_message
                self.host_session = Some(session); // 赋值 self.host_session
            } // 结束代码块
            Err(error) => { // 返回错误结果
                self.share_running = false; // 赋值 self.share_running
                self.share_message = format!("无法启动被控端：{error}"); // 赋值 self.share_message
                self.host_status = Some(HostStatus::Error(error.to_string())); // 赋值 self.host_status
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn set_keep_share_session(&mut self, keep: bool) { // 定义函数 set_keep_share_session
        self.settings.keep_share_session = keep; // 赋值 self.settings.keep_sh...
        if keep { // 条件判断
            self.settings.share_code = self.share_code.clone(); // 赋值 self.settings.share_code
            self.settings.share_password = self.share_password.clone(); // 赋值 self.settings.share_p...
            self.push_notice("会话码和密码将长期保持不变".into(), theme::success()); // 调用 push_notice
        } else { // 否则分支
            self.settings.share_code.clear(); // 执行语句
            self.settings.share_password.clear(); // 执行语句
            self.push_notice( // 调用 push_notice
                "会话码和密码将在下次生成或重启后更新".into(), // 执行语句
                theme::text_low(), // 字段/参数 theme
            ); // 执行语句
        } // 结束代码块
        self.save_settings_now(); // 调用 save_settings_now
    } // 结束代码块

    fn apply_share_password(&mut self, new_password: String) { // 定义函数 apply_share_password
        replace_secret(&mut self.share_password, new_password); // 调用 replace_secret
        replace_secret(&mut self.share_password_draft, self.share_password.clone()); // 调用 replace_secret
        if self.settings.keep_share_session { // 条件判断
            self.settings.share_code = self.share_code.clone(); // 赋值 self.settings.share_code
            self.settings.share_password = self.share_password.clone(); // 赋值 self.settings.share_p...
            self.save_settings_now(); // 调用 save_settings_now
        } // 结束代码块
        #[cfg(not(target_os = "android"))] // 条件编译属性
        if self.host_session.is_some() || self.share_running { // 条件判断
            self.host_session = None; // 赋值 self.host_session
            self.start_host(); // 调用 start_host
        } // 结束代码块
        if self.share_password.is_empty() { // 条件判断
            self.push_notice("已清空被控端密码（当前为无密码模式）".into(), theme::success()); // 调用 push_notice
        } else { // 否则分支
            self.push_notice("被控端密码已修改并生效".into(), theme::success()); // 调用 push_notice
        } // 结束代码块
    } // 结束代码块

    fn regenerate_share_code(&mut self) -> bool { // 定义函数 regenerate_share_code
        if self.settings.keep_share_session { // 条件判断
            self.push_notice( // 调用 push_notice
                "已勾选长期不变，请先取消勾选再重新生成".into(), // 执行语句
                theme::warning(), // 字段/参数 theme
            ); // 执行语句
            return false; // 返回结果
        } // 结束代码块
        self.share_code = generate_session_code(); // 赋值 self.share_code
        replace_secret(&mut self.share_password, generate_password()); // 调用 replace_secret
        replace_secret(&mut self.share_password_draft, self.share_password.clone()); // 调用 replace_secret
        self.settings.share_code.clear(); // 执行语句
        self.settings.share_password.clear(); // 执行语句
        self.share_message = "已生成新会话码，被控端仍在运行。".into(); // 赋值 self.share_message
        #[cfg(not(target_os = "android"))] // 条件编译属性
        if self.host_session.is_some() || self.share_running { // 条件判断
            self.host_session = None; // 赋值 self.host_session
            self.start_host(); // 调用 start_host
        } // 结束代码块
        true // 布尔常量值
    } // 结束代码块

    fn share_password_row(&mut self, ui: &mut egui::Ui, show_keep_toggle: bool) { // 定义函数 share_password_row
        ui.horizontal(|ui| { // 执行语句
            ui.label(RichText::new("密码").size(11.5).color(theme::text_mid())); // 执行语句
            if show_keep_toggle { // 条件判断
                self.share_credentials_keep_toggle(ui); // 调用 share_credentials_keep_toggle
            } // 结束代码块
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                if widgets::icon_button(ui, icons::Icon::Copy, 28.0) // 条件判断
                    .on_hover_text("复制会话码与密码") // 调用方法 on_hover_text
                    .clicked() // 调用方法 clicked
                { // 开始代码块
                    self.copy_share_pair(ui.ctx()); // 调用 copy_share_pair
                } // 结束代码块
                if widgets::icon_button(ui, icons::Icon::Eye, 28.0) // 条件判断
                    .on_hover_text("显示 / 隐藏密码") // 调用方法 on_hover_text
                    .clicked() // 调用方法 clicked
                { // 开始代码块
                    self.show_share_password = !self.show_share_password; // 赋值 self.show_share_password
                } // 结束代码块
            }); // 结束代码块
        }); // 结束代码块
        ui.add_space(4.0); // 执行语句
        let masked = self.mask_secrets || !self.show_share_password; // 绑定变量 masked
        let dirty = self.share_password_draft != self.share_password; // 绑定变量 dirty
        let mut apply_now = false; // 声明可变变量 apply_now
        ui.horizontal(|ui| { // 执行语句
            let apply_w = 56.0; // 绑定变量 apply_w
            let input_w = (ui.available_width() - apply_w - ui.spacing().item_spacing.x).max(120.0); // 绑定变量 input_w
            let response = widgets::text_input( // 绑定变量 response
                ui, // 传入或列举 ui
                &mut self.share_password_draft, // 执行语句
                "留空表示无密码", // 执行语句
                input_w, // 传入或列举 input_w
                FontId::monospace(16.0), // 执行语句
                masked, // 传入或列举 masked
            ); // 执行语句
            if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { // 条件判断
                apply_now = true; // 赋值 apply_now
            } // 结束代码块
            if widgets::secondary_button_enabled(ui, "应用", apply_w, 34.0, dirty) // 条件判断
                .on_hover_text("修改并立即生效（支持任意字符或留空无密码）") // 调用方法 on_hover_text
                .clicked() // 调用方法 clicked
            { // 开始代码块
                apply_now = true; // 赋值 apply_now
            } // 结束代码块
        }); // 结束代码块
        if apply_now { // 条件判断
            let next = self.share_password_draft.clone(); // 绑定变量 next
            self.apply_share_password(next); // 调用 apply_share_password
        } // 结束代码块
    } // 结束代码块

    fn share_credentials_keep_toggle(&mut self, ui: &mut egui::Ui) { // 定义函数 share_credentials_keep_toggle
        let mut keep = self.settings.keep_share_session; // 声明可变变量 keep
        let response = ui // 绑定变量 response
            .add(egui::Checkbox::new( // 调用方法 add
                &mut keep, // 执行语句
                RichText::new("长期不变").size(9.5).color(theme::text_low()), // 执行语句
            )) // 执行语句
            .on_hover_text("勾选后会话码和密码保存在本机并保持不变，重新生成按钮将不可用"); // 调用方法 on_hover_text
        if response.changed() { // 条件判断
            self.set_keep_share_session(keep); // 调用 set_keep_share_session
        } // 结束代码块
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn stop_host(&mut self) { // 定义函数 stop_host
        if let Some(mut session) = self.host_session.take() { // 模式匹配条件分支
            session.stop(); // 执行语句
        } // 结束代码块
        // 被控端永远保持运行，只有彻底退出程序时才停止
        // self.share_running = false;（中文说明）
        // self.host_status = None;（中文说明）
        // self.share_message = "已停止共享。".into();
    } // 结束代码块

    fn copy_share_pair(&mut self, ctx: &egui::Context) { // 定义函数 copy_share_pair
        ctx.copy_text(combined_share_text(&self.share_code, &self.share_password)); // 执行语句
        self.push_notice("会话码与密码已复制".into(), theme::success()); // 调用 push_notice
    } // 结束代码块

    fn connect(&mut self) { // 定义函数 connect
        let code = self.code_input.clone(); // 绑定变量 code
        let password = self.password_input.clone(); // 绑定变量 password
        self.connect_with(&code, &password); // 调用 connect_with
    } // 结束代码块

    fn connect_with(&mut self, code_input: &str, password_input: &str) { // 定义函数 connect_with
        self.connect_error = None; // 赋值 self.connect_error
        if self.settings.relay_url.trim().is_empty() { // 条件判断
            self.relay_setup_needed = true; // 赋值 self.relay_setup_needed
            return; // 返回结果
        } // 结束代码块
        let mut code_input = code_input.trim().to_string(); // 声明可变变量 code_input
        let mut password_input = password_input.to_string(); // 声明可变变量 password_input
        // 允许直接把「会话码 + 密码」粘贴到会话码输入框。
        if password_input.trim().is_empty() { // 条件判断
            if let Some((code, password)) = parse_share_pair(&code_input) { // 模式匹配条件分支
                code_input = code; // 赋值 code_input
                password_input = password; // 赋值 password_input
                self.code_input = code_input.clone(); // 赋值 self.code_input
                replace_secret(&mut self.password_input, password_input.clone()); // 调用 replace_secret
            } // 结束代码块
        } // 结束代码块
        let code = aurora_proto::proto::normalize_code(&code_input); // 绑定变量 code
        if code.is_err() { // 条件判断
            self.connect_error = Some("会话码应为 9 位数字".into()); // 赋值 self.connect_error
            return; // 返回结果
        } // 结束代码块
        self.settings.clamp(); // 执行语句
        self.disconnect(); // 调用 disconnect
        let config = ControllerConfig { // 绑定变量 config
            relay_url: self.settings.relay_url.clone(), // 字段/参数 relay_url
            code: code.expect("validated"), // 字段/参数 code
            password: password_input, // 字段/参数 password
            client_name: self.settings.display_name.clone(), // 字段/参数 client_name
            quality: self.settings.quality, // 字段/参数 quality
            max_width: self.settings.max_width, // 字段/参数 max_width
            target_fps: self.settings.target_fps, // 字段/参数 target_fps
            input_enabled: true, // 字段/参数 input_enabled
            allow_clipboard: self.settings.allow_clipboard_text, // 字段/参数 allow_clipboard
            allow_clipboard_image: self.settings.allow_clipboard_image, // 字段/参数 allow_clipboard_image
            auto_reconnect: self.settings.auto_reconnect, // 字段/参数 auto_reconnect
            download_dir: self // 字段/参数 download_dir
                .settings // 调用方法 settings
                .allow_file_transfer // 调用方法 allow_file_transfer
                .then(|| std::path::PathBuf::from(self.settings.file_download_dir.clone())), // 调用方法 then
            p2p_server: self.derive_p2p(), // 字段/参数 p2p_server
            #[cfg(not(target_os = "android"))] // 条件编译属性
            prefer_nv12: self.wgpu_nv12_enabled, // 字段/参数 prefer_nv12
            #[cfg(target_os = "android")] // 条件编译属性
            prefer_nv12: false, // 字段/参数 prefer_nv12
        }; // 结束代码块
        let ctx = self.repaint_ctx.clone(); // 绑定变量 ctx
        self.session = Some(self.backend.connect_controller( // 赋值 self.session
            config, // 传入或列举 config
            Arc::new(move || { // 执行语句
                ctx.request_repaint(); // 执行语句
            }), // 执行语句
        )); // 执行语句
        self.status = ControllerStatus::Connecting; // 赋值 self.status
        self.connect_started_at = Some(Instant::now()); // 赋值 self.connect_started_at
        self.remote = RemoteView::default(); // 赋值 self.remote
    } // 结束代码块

    fn disconnect(&mut self) { // 定义函数 disconnect
        self.connect_started_at = None; // 赋值 self.connect_started_at
        if let Some(mut session) = self.session.take() { // 模式匹配条件分支
            session.stop(); // 执行语句
        } // 结束代码块
        self.background_runtime.clear_frame(); // 执行语句
        self.password_input.zeroize(); // 执行语句
        self.transport = None; // 赋值 self.transport
        self.route = None; // 赋值 self.route
        self.last_pointer_sent = None; // 赋值 self.last_pointer_sent
        self.last_pointer_sent_at = None; // 赋值 self.last_pointer_sen...
        self.pending_pointer_move = None; // 赋值 self.pending_pointer_...
        self.native_cursor.clear_cache(); // 执行语句
        self.native_cursor_used_this_frame = false; // 赋值 self.native_cursor_us...
        self.native_cursor_used_prev_frame = false; // 赋值 self.native_cursor_us...
        if !matches!(self.status, ControllerStatus::Stopped(_)) { // 条件判断
            self.status = ControllerStatus::Stopped("已断开远程会话".into()); // 赋值 self.status
        } // 结束代码块
    } // 结束代码块

    fn enforce_connect_timeout(&mut self) { // 定义函数 enforce_connect_timeout
        const CONNECT_TIMEOUT: Duration = Duration::from_secs(10); // 定义常量 CONNECT_TIMEOUT
        let busy = matches!( // 绑定变量 busy
            self.status, // 执行语句
            ControllerStatus::Connecting // 执行语句
                | ControllerStatus::WaitingPeer // 执行语句
                | ControllerStatus::Authenticating // 执行语句
                | ControllerStatus::Reconnecting { .. } // 执行语句
        ); // 执行语句
        if !busy { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let Some(started) = self.connect_started_at else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        if started.elapsed() < CONNECT_TIMEOUT { // 条件判断
            return; // 返回结果
        } // 结束代码块
        self.connect_started_at = None; // 赋值 self.connect_started_at
        self.disconnect(); // 调用 disconnect
        self.status = ControllerStatus::Stopped("连接超时，已断开远程会话".into()); // 赋值 self.status
        self.connect_error = Some("10 秒内未连接成功，已退出会话连接".into()); // 赋值 self.connect_error
        self.push_notice("连接超时，已退出会话连接".into(), theme::warning()); // 调用 push_notice
    } // 结束代码块

    fn drain_events(&mut self, ctx: &egui::Context) { // 定义函数 drain_events
        // 一个处理批次可能同时包含关键帧和局部帧（两条传输路径到达
        // 顺序不保证）。关键帧重建整块画布，局部帧只更新一个区域：
        // 先选最新关键帧，再按序叠加其后的全部局部帧；漏掉任何一个
        // 局部帧都会让对应区域一直缺块到下一次关键帧。
        let mut best_full: Option<RemoteFrame> = None; // 声明可变变量 best_full
        let mut partials = Vec::new(); // 声明可变变量 partials
        let mut notices = Vec::new(); // 声明可变变量 notices
        let mut clipboard_notice = None; // 声明可变变量 clipboard_notice
        let mut events = Vec::new(); // 声明可变变量 events
        if let Some(session) = self.session.as_mut() { // 模式匹配条件分支
            while let Some(event) = session.try_recv_event() { // 模式匹配循环
                events.push(event); // 执行语句
            } // 结束代码块
        } // 结束代码块
        for event in events { // 遍历循环
            match event { // 模式匹配分支
                ControllerEvent::Status(status) => { // 匹配分支处理
                    if status.session_id() != self.status.session_id() { // 条件判断
                        best_full = None; // 赋值 best_full
                        partials.clear(); // 执行语句
                        self.background_runtime.clear_frame(); // 执行语句
                    } // 结束代码块
                    if matches!( // 条件判断
                        &status, // 执行语句
                        ControllerStatus::Connected { .. } // 执行语句
                            | ControllerStatus::AuthFailed(_) // 执行语句
                            | ControllerStatus::Stopped(_) // 执行语句
                    ) { // 执行语句
                        self.connect_started_at = None; // 赋值 self.connect_started_at
                    } // 结束代码块
                    if let ControllerStatus::Connected { monitors, .. } = &status { // 模式匹配条件分支
                        self.remote = RemoteView::default(); // 赋值 self.remote
                        self.route = None; // 赋值 self.route
                        self.last_pointer_sent = None; // 赋值 self.last_pointer_sent
                        self.last_pointer_sent_at = None; // 赋值 self.last_pointer_sen...
                        self.pending_pointer_move = None; // 赋值 self.pending_pointer_...
                        self.native_cursor.clear_cache(); // 执行语句
                        self.native_cursor_used_this_frame = false; // 赋值 self.native_cursor_us...
                        self.native_cursor_used_prev_frame = false; // 赋值 self.native_cursor_us...
                        self.pressed_mouse = [false; 3]; // 赋值 self.pressed_mouse
                        self.held_keys.clear(); // 执行语句
                        self.last_modifiers = egui::Modifiers::default(); // 赋值 self.last_modifiers
                        self.remote.remote_monitors = monitors.clone(); // 赋值 self.remote.remote_mo...
                        if let Some(first) = monitors.first() { // 模式匹配条件分支
                            self.remote.command_monitor = first.id; // 赋值 self.remote.command_m...
                        } // 结束代码块
                    } // 结束代码块
                    self.status = status; // 赋值 self.status
                } // 结束代码块
                ControllerEvent::Frame(frame) => { // 匹配分支处理
                    if self.status.session_id() == Some(frame.session_id) { // 条件判断
                        if frame.is_full() { // 条件判断
                            if best_full // 条件判断
                                .as_ref() // 调用方法 as_ref
                                .is_none_or(|current| frame.seq > current.seq) // 调用方法 is_none_or
                            { // 开始代码块
                                best_full = Some(frame); // 赋值 best_full
                            } // 结束代码块
                        } else { // 否则分支
                            partials.push(frame); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
                ControllerEvent::FrameDecodeFailed(error) => { // 匹配分支处理
                    self.remote.awaiting_keyframe = true; // 赋值 self.remote.awaiting_...
                    self.remote.resync_due = true; // 赋值 self.remote.resync_due
                    notices.push((error, theme::warning())); // 执行语句
                    ctx.request_repaint(); // 执行语句
                } // 结束代码块
                ControllerEvent::Cursor(cursor) => { // 匹配分支处理
                    let prev = self.remote.cursor; // 绑定变量 prev
                    self.remote.cursor = Some(cursor); // 赋值 self.remote.cursor
                    let meta_changed = prev.is_none_or(|p| { // 绑定变量 meta_changed
                        p.hash != cursor.hash // 执行语句
                            || p.visible != cursor.visible // 执行语句
                            || p.monitor_id != cursor.monitor_id // 执行语句
                    }); // 结束代码块
                    if meta_changed || !self.native_cursor_used_prev_frame { // 条件判断
                        ctx.request_repaint(); // 执行语句
                    } // 结束代码块
                } // 结束代码块
                ControllerEvent::CursorShape(shape) => { // 匹配分支处理
                    self.remote.cursor_shape_req = None; // 赋值 self.remote.cursor_sh...
                    if !self.remote.cursor_shapes.contains_key(&shape.hash) { // 条件判断
                        if let Ok(dynamic) = image::load_from_memory(&shape.png) { // 模式匹配条件分支
                            let rgba = dynamic.to_rgba8(); // 绑定变量 rgba
                            self.remote.cursor_shapes.insert( // 执行语句
                                shape.hash, // 执行语句
                                CursorSprite { // 构造或分支 CursorSprite
                                    width: shape.width, // 字段/参数 width
                                    height: shape.height, // 字段/参数 height
                                    hotspot_x: shape.hotspot_x, // 字段/参数 hotspot_x
                                    hotspot_y: shape.hotspot_y, // 字段/参数 hotspot_y
                                    rgba: rgba.into_raw(), // 字段/参数 rgba
                                    texture: None, // 字段/参数 texture
                                }, // 结束代码块
                            ); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    ctx.request_repaint(); // 执行语句
                } // 结束代码块
                ControllerEvent::PlainVideoEnabled => {} // 匹配分支处理
                ControllerEvent::Latency(ms) => { // 匹配分支处理
                    self.remote.latency_ms = Some(ms); // 赋值 self.remote.latency_ms
                } // 结束代码块
                ControllerEvent::Notice(level, text) => { // 匹配分支处理
                    let color = match level { // 绑定变量 color
                        aurora_proto::proto::NoticeLevel::Info => theme::accent(), // 匹配分支处理
                        aurora_proto::proto::NoticeLevel::Warning => theme::warning(), // 匹配分支处理
                        aurora_proto::proto::NoticeLevel::Error => theme::danger(), // 匹配分支处理
                    }; // 结束代码块
                    notices.push((text, color)); // 执行语句
                } // 结束代码块
                ControllerEvent::SecureDesktop { // 执行语句
                    active, // 传入或列举 active
                    interactive, // 传入或列举 interactive
                    reason, // 传入或列举 reason
                } => { // 匹配分支处理
                    if active != self.remote.secure_desktop // 条件判断
                        || interactive != self.remote.secure_interactive // 执行语句
                    { // 开始代码块
                        if active && interactive { // 条件判断
                            notices.push(( // 执行语句
                                "已接入 Windows 安全桌面，画面与键鼠可正常操作。".into(), // 执行语句
                                theme::success(), // 字段/参数 theme
                            )); // 执行语句
                        } else if active { // 否则若满足条件
                            if !reason.is_empty() && !reason.starts_with("正在") { // 条件判断
                                notices.push((reason.clone(), theme::warning())); // 执行语句
                            } // 结束代码块
                        } else { // 否则分支
                            notices.push(( // 执行语句
                                "已返回常规桌面，正在恢复远程画面。".into(), // 执行语句
                                theme::success(), // 字段/参数 theme
                            )); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    self.remote.secure_desktop = active; // 赋值 self.remote.secure_de...
                    self.remote.secure_interactive = active && interactive; // 赋值 self.remote.secure_in...
                    self.remote.secure_reason = reason; // 赋值 self.remote.secure_re...
                    if active { // 条件判断
                        self.held_keys.clear(); // 执行语句
                        self.pressed_mouse = [false; 3]; // 赋值 self.pressed_mouse
                        self.last_pointer_sent = None; // 赋值 self.last_pointer_sent
                        self.last_pointer_sent_at = None; // 赋值 self.last_pointer_sen...
                        self.pending_pointer_move = None; // 赋值 self.pending_pointer_...
                        self.native_cursor.clear_active(); // 执行语句
                    } else { // 否则分支
                        // 清除安全桌面期间的 hash=0 光标占位，避免退出后误请求形态 0。
                        if self.remote.cursor.is_some_and(|c| c.hash == 0) { // 条件判断
                            self.remote.cursor = None; // 赋值 self.remote.cursor
                        } // 结束代码块
                        self.remote.awaiting_keyframe = true; // 赋值 self.remote.awaiting_...
                        self.remote.resync_due = true; // 赋值 self.remote.resync_due
                    } // 结束代码块
                    ctx.request_repaint(); // 执行语句
                } // 结束代码块
                ControllerEvent::ClipboardText(text) => { // 匹配分支处理
                    clipboard_notice = // 赋值 clipboard_notice
                        Some(format!("对端剪贴板更新（{} 字符）", text.chars().count())); // 构造有值选项
                } // 结束代码块
                ControllerEvent::Transport(stats) => { // 匹配分支处理
                    self.transport = Some(stats); // 赋值 self.transport
                } // 结束代码块
                ControllerEvent::Route(route) => { // 匹配分支处理
                    self.route = Some(route); // 赋值 self.route
                } // 结束代码块
                ControllerEvent::FileOffer { // 执行语句
                    transfer_id, // 传入或列举 transfer_id
                    name, // 传入或列举 name
                    size, // 传入或列举 size
                    .. // 链式调用
                } => { // 匹配分支处理
                    if !self // 条件判断
                        .file_offers // 调用方法 file_offers
                        .iter() // 调用方法 iter
                        .any(|offer| offer.transfer_id == transfer_id) // 调用方法 any
                    { // 开始代码块
                        self.file_offers.push(FileOfferView { // 执行语句
                            transfer_id, // 传入或列举 transfer_id
                            name, // 传入或列举 name
                            size, // 传入或列举 size
                        }); // 结束代码块
                    } // 结束代码块
                } // 结束代码块
                ControllerEvent::FileProgress { // 执行语句
                    transfer_id, // 传入或列举 transfer_id
                    direction, // 传入或列举 direction
                    name, // 传入或列举 name
                    transferred, // 传入或列举 transferred
                    total, // 传入或列举 total
                } => { // 匹配分支处理
                    self.upsert_file_transfer( // 调用 upsert_file_transfer
                        transfer_id, // 传入或列举 transfer_id
                        direction, // 传入或列举 direction
                        name, // 传入或列举 name
                        transferred, // 传入或列举 transferred
                        total, // 传入或列举 total
                        "传输中".into(), // 执行语句
                        None, // 空选项值
                    ); // 执行语句
                } // 结束代码块
                ControllerEvent::FileCompleted { // 执行语句
                    transfer_id, // 传入或列举 transfer_id
                    direction, // 传入或列举 direction
                    name, // 传入或列举 name
                    path, // 传入或列举 path
                    .. // 链式调用
                } => { // 匹配分支处理
                    self.upsert_file_transfer( // 调用 upsert_file_transfer
                        transfer_id, // 传入或列举 transfer_id
                        direction, // 传入或列举 direction
                        name.clone(), // 执行语句
                        1, // 执行语句
                        1, // 执行语句
                        "已完成".into(), // 执行语句
                        Some(path.clone()), // 构造有值选项
                    ); // 执行语句
                    self.file_offers // 执行语句
                        .retain(|offer| offer.transfer_id != transfer_id); // 调用方法 retain
                    self.push_notice( // 调用 push_notice
                        format!("文件传输完成: {name} → {}", path.display()), // 格式化字符串
                        theme::success(), // 字段/参数 theme
                    ); // 执行语句
                } // 结束代码块
                ControllerEvent::FileFailed { // 执行语句
                    transfer_id, // 传入或列举 transfer_id
                    direction, // 传入或列举 direction
                    name, // 传入或列举 name
                    error, // 传入或列举 error
                } => { // 匹配分支处理
                    self.upsert_file_transfer( // 调用 upsert_file_transfer
                        transfer_id, // 传入或列举 transfer_id
                        direction, // 传入或列举 direction
                        name.clone(), // 执行语句
                        0, // 执行语句
                        1, // 执行语句
                        format!("失败: {error}"), // 格式化字符串
                        None, // 空选项值
                    ); // 执行语句
                    self.file_offers // 执行语句
                        .retain(|offer| offer.transfer_id != transfer_id); // 调用方法 retain
                    self.push_notice(format!("文件传输失败: {name} · {error}"), theme::danger()); // 调用 push_notice
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        for (text, color) in notices { // 遍历循环
            self.push_notice(text, color); // 调用 push_notice
        } // 结束代码块
        if let Some(text) = clipboard_notice { // 模式匹配条件分支
            self.push_notice(text, theme::text_mid()); // 调用 push_notice
        } // 结束代码块
        let publish_web = // 绑定变量 publish_web
            self.background_config.web_ui_enabled && self.background_runtime.has_active_web_viewer(); // 执行语句
        for (batch_index, mut frame) in select_batch_frames(best_full, partials) // 遍历循环
            .into_iter() // 调用方法 into_iter
            .enumerate() // 调用方法 enumerate
        { // 开始代码块
            if accepts_frame(self.remote.last_seq, frame.seq) { // 条件判断
                let full = frame.is_full(); // 绑定变量 full
                let canvas_size = [frame.frame_width as usize, frame.frame_height as usize]; // 绑定变量 canvas_size
                let needs_base = self.remote.canvas_size != Some(canvas_size); // 绑定变量 needs_base
                if !full // 条件判断
                    && !partial_patch_can_apply( // 执行语句
                        self.remote.last_seq, // 执行语句
                        frame.seq, // 执行语句
                        !needs_base && self.remote.has_picture(), // 执行语句
                        self.remote.awaiting_keyframe, // 执行语句
                    ) // 结束代码块
                { // 开始代码块
                    // 缺失的局部帧会在完整关键帧重建保留画布前留下陈旧区域。
                    // 不要将此补丁应用到旧画布上：否则可能残留上一帧像素的残影，
                    // 并一直延续到后续每个补丁。
                    self.remote.awaiting_keyframe = true; // 赋值 self.remote.awaiting_...
                    self.remote.resync_due = true; // 赋值 self.remote.resync_due
                    self.remote.last_seq = frame.seq; // 赋值 self.remote.last_seq
                    self.remote.displayed_monitor = Some(frame.monitor_id); // 赋值 self.remote.displayed...
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                self.remote.awaiting_keyframe = false; // 赋值 self.remote.awaiting_...
                self.remote.last_seq = frame.seq; // 赋值 self.remote.last_seq
                self.remote.displayed_monitor = Some(frame.monitor_id); // 赋值 self.remote.displayed...
                self.remote.size = canvas_size; // 赋值 self.remote.size
                self.remote.jpeg_bytes = frame.jpeg_bytes; // 赋值 self.remote.jpeg_bytes
                if full { // 条件判断
                    if let Some(nv12_data) = frame.nv12.take() { // 模式匹配条件分支
                        // GPU 直通 NV12 路径：原样保留各平面并释放旧的 RGBA 纹理。
                        self.remote.texture = None; // 赋值 self.remote.texture
                        self.remote.canvas_size = Some(canvas_size); // 赋值 self.remote.canvas_size
                        self.remote.nv12 = Some(RemoteNv12Frame { // 赋值 self.remote.nv12
                            seq: frame.seq, // 字段/参数 seq
                            width: frame.frame_width, // 字段/参数 width
                            height: frame.frame_height, // 字段/参数 height
                            data: nv12_data.clone(), // 字段/参数 data
                        }); // 结束代码块
                        if publish_web { // 条件判断
                            if let Ok(rgba) = self.backend.nv12_to_rgba( // 模式匹配条件分支
                                &nv12_data, // 执行语句
                                frame.frame_width, // 执行语句
                                frame.frame_height, // 执行语句
                            ) { // 执行语句
                                self.remote.last_browser_publish = Some(Instant::now()); // 赋值 self.remote.last_brow...
                                self.background_runtime.publish_frame(FramePacket { // 执行语句
                                    session_id: frame.session_id, // 字段/参数 session_id
                                    seq: frame.seq, // 字段/参数 seq
                                    width: frame.frame_width, // 字段/参数 width
                                    height: frame.frame_height, // 字段/参数 height
                                    image: FrameImage::Rgba(std::sync::Arc::new(rgba)), // 字段/参数 image
                                }); // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } else { // 否则分支
                        self.remote.nv12 = None; // 赋值 self.remote.nv12
                        // H.264 整帧直接上传 GPU 纹理，避免 4K 每帧拷贝 33MB 到 retained canvas；
                        // 仅在启用且存在活跃本地 Web UI 查看者时发布帧副本。
                        let is_h264 = matches!(frame.codec, aurora_proto::proto::Codec::H264); // 绑定变量 is_h264
                        let image = if is_h264 { // 绑定变量 image
                            self.remote.canvas_size = Some(canvas_size); // 赋值 self.remote.canvas_size
                            egui::ColorImage::from_rgba_premultiplied(canvas_size, &frame.rgba) // 字段/参数 egui
                        } else { // 否则分支
                            self.remote.canvas = std::mem::take(&mut frame.rgba); // 赋值 self.remote.canvas
                            self.remote.canvas_size = Some(canvas_size); // 赋值 self.remote.canvas_size
                            egui::ColorImage::from_rgba_premultiplied( // 字段/参数 egui
                                canvas_size, // 传入或列举 canvas_size
                                &self.remote.canvas, // 执行语句
                            ) // 结束代码块
                        }; // 结束代码块
                        if let Some(texture) = self.remote.texture.as_mut() { // 模式匹配条件分支
                            texture.set(image, egui::TextureOptions::LINEAR); // 执行语句
                        } else { // 否则分支
                            self.remote.texture = Some(ctx.load_texture( // 赋值 self.remote.texture
                                "remote-frame", // 执行语句
                                image, // 传入或列举 image
                                egui::TextureOptions::LINEAR, // 字段/参数 egui
                            )); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                } else if let Some(texture) = self.remote.texture.as_mut() { // 否则若满足条件
                    let applied = blit_rgba( // 绑定变量 applied
                        &mut self.remote.canvas, // 执行语句
                        canvas_size, // 传入或列举 canvas_size
                        frame.x, // 执行语句
                        frame.y, // 执行语句
                        frame.width, // 执行语句
                        frame.height, // 执行语句
                        &frame.rgba, // 执行语句
                    ); // 执行语句
                    if !applied { // 条件判断
                        // 局部补丁与保留画布尺寸不匹配：
                        // 基准画布已失步，请求被控端重新同步。
                        self.remote.awaiting_keyframe = true; // 赋值 self.remote.awaiting_...
                        self.remote.resync_due = true; // 赋值 self.remote.resync_due
                    } else { // 否则分支
                        // JPEG 的 alpha 恒为 255；使用预乘模式可跳过逐像素除法。
                        let patch = egui::ColorImage::from_rgba_premultiplied( // 绑定变量 patch
                            [frame.width as usize, frame.height as usize], // 执行语句
                            &frame.rgba, // 执行语句
                        ); // 执行语句
                        texture.set_partial( // 执行语句
                            [frame.x as usize, frame.y as usize], // 执行语句
                            patch, // 传入或列举 patch
                            egui::TextureOptions::LINEAR, // 字段/参数 egui
                        ); // 执行语句
                        // 本机回环浏览器 UI 仅绘制完整帧，因此也需要将新合成的画布
                        // 同步过去（已节流：按需在每次轮询时重新编码）。
                        if publish_web { // 条件判断
                            let now = Instant::now(); // 绑定变量 now
                            let due = self // 绑定变量 due
                                .remote // 调用方法 remote
                                .last_browser_publish // 调用方法 last_browser_publish
                                .map(|at| now.duration_since(at) >= Duration::from_millis(40)) // 映射转换值
                                .unwrap_or(true) // 调用方法 unwrap_or
                                // 同批里的"关键帧后局部帧"必须立即同步，
                                // 否则浏览器画面会停在关键帧那一刻。
                                || batch_index > 0; // 执行语句
                            if due { // 条件判断
                                self.remote.last_browser_publish = Some(now); // 赋值 self.remote.last_brow...
                                self.background_runtime.publish_frame(FramePacket { // 执行语句
                                    session_id: frame.session_id, // 字段/参数 session_id
                                    seq: frame.seq, // 字段/参数 seq
                                    width: frame.frame_width, // 字段/参数 width
                                    height: frame.frame_height, // 字段/参数 height
                                    image: FrameImage::Rgba(std::sync::Arc::new( // 字段/参数 image
                                        self.remote.canvas.clone(), // 执行语句
                                    )), // 执行语句
                                }); // 结束代码块
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
                if let Some(previous) = self.remote.last_frame_at { // 模式匹配条件分支
                    let delta = frame.received_at.duration_since(previous).as_secs_f32(); // 绑定变量 delta
                    if delta > 0.001 { // 条件判断
                        let instant = 1.0 / delta; // 绑定变量 instant
                        self.remote.fps_estimate = self.remote.fps_estimate * 0.8 + instant * 0.2; // 赋值 self.remote.fps_estimate
                    } // 结束代码块
                } // 结束代码块
                self.remote.bandwidth_kbps = // 赋值 self.remote.bandwidth...
                    self.remote.jpeg_bytes as f32 * 8.0 * self.remote.fps_estimate / 1000.0; // 执行语句
                self.remote.last_frame_at = Some(frame.received_at); // 赋值 self.remote.last_fram...
                // 本轮纹理已更新：立即触发重绘，使最新画面无需等待周期性 HUD
                // 定时器即可上屏。
                ctx.request_repaint(); // 执行语句
                if full && publish_web && self.remote.nv12.is_none() { // 条件判断
                    self.remote.last_browser_publish = Some(Instant::now()); // 赋值 self.remote.last_brow...
                    self.background_runtime.publish_frame(FramePacket { // 执行语句
                        session_id: frame.session_id, // 字段/参数 session_id
                        seq: frame.seq, // 字段/参数 seq
                        width: frame.frame_width, // 字段/参数 width
                        height: frame.frame_height, // 字段/参数 height
                        image: match frame.codec { // 字段/参数 image
                            aurora_proto::proto::Codec::Jpeg => { // 匹配分支处理
                                FrameImage::Jpeg(Bytes::from(std::mem::take(&mut frame.jpeg))) // 执行语句
                            } // 结束代码块
                            aurora_proto::proto::Codec::H264 => FrameImage::Rgba(std::sync::Arc::new( // 匹配分支处理
                                std::mem::take(&mut frame.rgba), // 字段/参数 std
                            )), // 执行语句
                        }, // 结束代码块
                    }); // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        // 丢帧自愈：通过新关键帧请求（限速）修复保留画布，并拉取未知的
        // 光标字形。
        let now = Instant::now(); // 绑定变量 now
        if self.status.is_live() && !self.remote.secure_desktop { // 条件判断
            let need_initial = self.remote.resync_due // 绑定变量 need_initial
                && self // 执行语句
                    .remote // 调用方法 remote
                    .resync_requested_at // 调用方法 resync_requested_at
                    .map(|at| now.duration_since(at) >= Duration::from_secs(1)) // 映射转换值
                    .unwrap_or(true); // 调用方法 unwrap_or
            let need_retry = self.remote.awaiting_keyframe // 绑定变量 need_retry
                && self // 执行语句
                    .remote // 调用方法 remote
                    .resync_requested_at // 调用方法 resync_requested_at
                    .is_some_and(|at| now.duration_since(at) >= Duration::from_secs(2)); // 调用方法 is_some_and
            if (need_initial || need_retry) && self.command(ControllerCommand::RequestKeyframe) { // 条件判断
                self.remote.resync_requested_at = Some(now); // 赋值 self.remote.resync_re...
                self.remote.awaiting_keyframe = true; // 赋值 self.remote.awaiting_...
                self.remote.resync_due = false; // 赋值 self.remote.resync_due
            } // 结束代码块
        } // 结束代码块
        if let Some(cursor) = self.remote.cursor { // 模式匹配条件分支
            if cursor_shape_request_needed( // 条件判断
                cursor, // 传入或列举 cursor
                &self.remote.cursor_shapes, // 执行语句
                self.remote.cursor_shape_req, // 执行语句
                now, // 传入或列举 now
            ) && self.command(ControllerCommand::RequestCursorShape { hash: cursor.hash }) // 执行语句
            { // 开始代码块
                self.remote.cursor_shape_req = Some((cursor.hash, now)); // 赋值 self.remote.cursor_sh...
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    /// 解析当前最佳可用的光标形态哈希（优先精确匹配，其次回退到最近已知值）。
    fn choose_cursor_shape(&self, cursor: CursorState) -> (Option<u64>, bool) { // 定义函数 choose_cursor_shape
        let exact_hash = (cursor.hash != 0 && self.remote.cursor_shapes.contains_key(&cursor.hash)) // 绑定变量 exact_hash
            .then_some(cursor.hash); // 调用方法 then_some
        let fallback_hash = self // 绑定变量 fallback_hash
            .remote // 调用方法 remote
            .last_cursor_shape_hash // 调用方法 last_cursor_shape_hash
            .filter(|hash| self.remote.cursor_shapes.contains_key(hash)); // 按条件过滤
        (exact_hash.or(fallback_hash), exact_hash.is_some()) // 执行语句
    } // 结束代码块

    fn cursor_physical_size(&self, monitor_id: u32) -> (f32, f32) { // 定义函数 cursor_physical_size
        let [frame_w, frame_h] = self.remote.size; // 解构绑定变量
        let monitor = self // 绑定变量 monitor
            .remote // 调用方法 remote
            .remote_monitors // 调用方法 remote_monitors
            .iter() // 调用方法 iter
            .find(|monitor| monitor.id == monitor_id) // 调用方法 find
            .copied(); // 调用方法 copied
        match monitor { // 模式匹配分支
            Some(monitor) if monitor.width > 0 && monitor.height > 0 => { // 构造有值选项
                (monitor.width as f32, monitor.height as f32) // 执行语句
            } // 结束代码块
            _ => (frame_w as f32, frame_h as f32), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    fn paint_remote_picture(&self, ui: &egui::Ui, canvas: Rect, allow_upscale: bool) -> Option<Rect> { // 定义函数 paint_remote_picture
        let size = self.remote.picture_size()?; // 绑定变量 size
        if size.x <= 0.0 || size.y <= 0.0 { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        let fit = (canvas.width() / size.x).min(canvas.height() / size.y); // 绑定变量 fit
        let scale = if allow_upscale { fit } else { fit.min(1.0) }; // 绑定变量 scale
        let display = size * scale; // 绑定变量 display
        let rect = Rect::from_center_size(canvas.center(), display); // 绑定变量 rect
        #[cfg(not(target_os = "android"))] // 条件编译属性
        if self.wgpu_nv12_enabled { // 条件判断
            if let Some(nv12) = &self.remote.nv12 { // 模式匹配条件分支
                self.backend.paint_nv12( // 执行语句
                    ui, // 传入或列举 ui
                    rect, // 传入或列举 rect
                    nv12.seq, // 执行语句
                    nv12.width, // 执行语句
                    nv12.height, // 执行语句
                    nv12.data.clone(), // 执行语句
                ); // 执行语句
                return Some(rect); // 返回结果
            } // 结束代码块
        } // 结束代码块
        if let Some(texture) = &self.remote.texture { // 模式匹配条件分支
            ui.painter().image( // 执行语句
                texture.id(), // 执行语句
                rect, // 传入或列举 rect
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), // 执行语句
                Color32::WHITE, // 执行语句
            ); // 执行语句
            return Some(rect); // 返回结果
        } // 结束代码块
        None // 空选项值
    } // 结束代码块

    fn current_cursor_mode(&self, in_active_picture: bool) -> RemoteCursorMode { // 定义函数 current_cursor_mode
        let has_remote_cursor_meta = self.remote.cursor.is_some(); // 绑定变量 has_remote_cursor_meta
        let remote_cursor_visible = self.remote.cursor.is_some_and(|c| c.visible); // 绑定变量 remote_cursor_visible
        resolve_remote_cursor_mode( // 调用 resolve_remote_cursor_mode
            self.status.is_live(), // 执行语句
            self.remote.has_picture(), // 执行语句
            in_active_picture, // 传入或列举 in_active_picture
            self.remote.secure_desktop, // 执行语句
            self.remote.secure_interactive, // 执行语句
            has_remote_cursor_meta, // 传入或列举 has_remote_cursor_meta
            remote_cursor_visible, // 传入或列举 remote_cursor_visible
            self.native_cursor.is_supported(), // 执行语句
        ) // 结束代码块
    } // 结束代码块

    /// 在 HUD 控件后方绘制软件光标叠加层：
    /// - `LocalTrackedSprite`（非 Windows 回退）：在本地实时 `pointer_pos` 处绘制。
    /// - `PassiveRemote`：指针位于画面外时，在被控端最近上报的位置处绘制。
    /// - `NativeHardware` / `HiddenByHost` / `BurnedIn`：不绘制任何叠加光标。
    fn paint_remote_cursor_layer( // 定义函数 paint_remote_cursor_layer
        &mut self, // 执行语句
        ui: &egui::Ui, // 字段/参数 ui
        image_rect: Rect, // 字段/参数 image_rect
        pointer_pos: Option<egui::Pos2>, // 字段/参数 pointer_pos
        mode: RemoteCursorMode, // 字段/参数 mode
    ) { // 执行语句
        if self.remote.secure_desktop { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let [frame_w, frame_h] = self.remote.size; // 解构绑定变量
        if frame_w == 0 || frame_h == 0 || image_rect.width() <= 0.0 || image_rect.height() <= 0.0 { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let Some(cursor) = self.remote.cursor else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        match mode { // 模式匹配分支
            RemoteCursorMode::LocalTrackedSprite => { // 匹配分支处理
                if let Some(hotspot) = pointer_pos { // 模式匹配条件分支
                    self.paint_cursor_sprite_at(ui, cursor, image_rect, hotspot, true); // 调用 paint_cursor_sprite_at
                } // 结束代码块
            } // 结束代码块
            RemoteCursorMode::PassiveRemote => { // 匹配分支处理
                if !cursor.visible || self.remote.displayed_monitor != Some(cursor.monitor_id) { // 条件判断
                    return; // 返回结果
                } // 结束代码块
                let monitor = self // 绑定变量 monitor
                    .remote // 调用方法 remote
                    .remote_monitors // 调用方法 remote_monitors
                    .iter() // 调用方法 iter
                    .find(|monitor| monitor.id == cursor.monitor_id) // 调用方法 find
                    .copied(); // 调用方法 copied
                if let Some(hotspot) = // 模式匹配条件分支
                    remote_cursor_screen_pos(cursor, monitor, self.remote.size, image_rect) // 调用 remote_cursor_screen_pos
                { // 开始代码块
                    self.paint_cursor_sprite_at(ui, cursor, image_rect, hotspot, false); // 调用 paint_cursor_sprite_at
                } // 结束代码块
            } // 结束代码块
            RemoteCursorMode::NativeHardware // 执行语句
            | RemoteCursorMode::HiddenByHost // 执行语句
            | RemoteCursorMode::BurnedIn => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    fn paint_cursor_sprite_at( // 定义函数 paint_cursor_sprite_at
        &mut self, // 执行语句
        ui: &egui::Ui, // 字段/参数 ui
        cursor: CursorState, // 字段/参数 cursor
        image_rect: Rect, // 字段/参数 image_rect
        hotspot: egui::Pos2, // 字段/参数 hotspot
        show_fallback: bool, // 字段/参数 show_fallback
    ) { // 执行语句
        let (physical_w, physical_h) = self.cursor_physical_size(cursor.monitor_id); // 解构绑定变量
        let (chosen_hash, is_exact) = self.choose_cursor_shape(cursor); // 解构绑定变量
        if let Some(shape_hash) = chosen_hash { // 模式匹配条件分支
            if let Some(sprite) = self.remote.cursor_shapes.get_mut(&shape_hash) { // 模式匹配条件分支
                if sprite.texture.is_none() { // 条件判断
                    let image = egui::ColorImage::from_rgba_unmultiplied( // 绑定变量 image
                        [sprite.width as usize, sprite.height as usize], // 执行语句
                        &sprite.rgba, // 执行语句
                    ); // 执行语句
                    sprite.texture = Some(ui.ctx().load_texture( // 赋值 sprite.texture
                        format!("remote-cursor-{shape_hash}"), // 格式化字符串
                        image, // 传入或列举 image
                        egui::TextureOptions::LINEAR, // 字段/参数 egui
                    )); // 执行语句
                } // 结束代码块
                let sprite_rect = remote_cursor_sprite_rect( // 绑定变量 sprite_rect
                    hotspot, // 传入或列举 hotspot
                    sprite.width, // 执行语句
                    sprite.height, // 执行语句
                    sprite.hotspot_x, // 执行语句
                    sprite.hotspot_y, // 执行语句
                    physical_w, // 传入或列举 physical_w
                    physical_h, // 传入或列举 physical_h
                    image_rect, // 传入或列举 image_rect
                ); // 执行语句
                if let Some(texture) = &sprite.texture { // 模式匹配条件分支
                    ui.painter().image( // 执行语句
                        texture.id(), // 执行语句
                        sprite_rect, // 传入或列举 sprite_rect
                        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), // 执行语句
                        Color32::WHITE, // 执行语句
                    ); // 执行语句
                    if is_exact { // 条件判断
                        self.remote.last_cursor_shape_hash = Some(shape_hash); // 赋值 self.remote.last_curs...
                    } // 结束代码块
                    return; // 返回结果
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        if show_fallback { // 条件判断
            paint_fallback_cursor(ui.painter(), hotspot); // 调用 paint_fallback_cursor
        } // 结束代码块
    } // 结束代码块

    /// 在 HUD 控件有机会设置自身悬停光标（如 `PointingHand`）之后，
    /// 再应用系统硬件光标形态与 egui 光标图标。
    fn apply_remote_cursor_icon( // 定义函数 apply_remote_cursor_icon
        &mut self, // 执行语句
        ctx: &egui::Context, // 字段/参数 ctx
        image_rect: Rect, // 字段/参数 image_rect
        mode: RemoteCursorMode, // 字段/参数 mode
        canvas_hovered: bool, // 字段/参数 canvas_hovered
    ) { // 执行语句
        match mode { // 模式匹配分支
            RemoteCursorMode::NativeHardware => { // 匹配分支处理
                let applied = if let Some(cursor) = self.remote.cursor { // 绑定变量 applied
                    let (physical_w, physical_h) = self.cursor_physical_size(cursor.monitor_id); // 解构绑定变量
                    let ppp = ctx.pixels_per_point(); // 绑定变量 ppp
                    let scale_x = image_rect.width() * ppp / physical_w.max(1.0); // 绑定变量 scale_x
                    let scale_y = image_rect.height() * ppp / physical_h.max(1.0); // 绑定变量 scale_y
                    let (chosen_hash, is_exact) = self.choose_cursor_shape(cursor); // 解构绑定变量
                    if let Some(shape_hash) = chosen_hash { // 模式匹配条件分支
                        if let Some(sprite) = self.remote.cursor_shapes.get(&shape_hash) { // 模式匹配条件分支
                            let ok = self.native_cursor.set_shape( // 绑定变量 ok
                                shape_hash, // 传入或列举 shape_hash
                                &sprite.rgba, // 执行语句
                                sprite.width, // 执行语句
                                sprite.height, // 执行语句
                                sprite.hotspot_x, // 执行语句
                                sprite.hotspot_y, // 执行语句
                                scale_x, // 传入或列举 scale_x
                                scale_y, // 传入或列举 scale_y
                            ); // 执行语句
                            if ok && is_exact { // 条件判断
                                self.remote.last_cursor_shape_hash = Some(shape_hash); // 赋值 self.remote.last_curs...
                            } // 结束代码块
                            ok // 执行语句
                        } else { // 否则分支
                            false // 布尔常量值
                        } // 结束代码块
                    } else { // 否则分支
                        false // 布尔常量值
                    } // 结束代码块
                } else { // 否则分支
                    false // 布尔常量值
                }; // 结束代码块
                if applied { // 条件判断
                    self.native_cursor_used_this_frame = true; // 赋值 self.native_cursor_us...
                } else { // 否则分支
                    self.native_cursor.clear_active(); // 执行语句
                } // 结束代码块
                ctx.set_cursor_icon(egui::CursorIcon::Default); // 执行语句
            } // 结束代码块
            RemoteCursorMode::LocalTrackedSprite // 执行语句
            | RemoteCursorMode::HiddenByHost // 执行语句
            | RemoteCursorMode::BurnedIn => { // 匹配分支处理
                self.native_cursor.clear_active(); // 执行语句
                ctx.set_cursor_icon(egui::CursorIcon::None); // 执行语句
            } // 结束代码块
            RemoteCursorMode::PassiveRemote => { // 匹配分支处理
                self.native_cursor.clear_active(); // 执行语句
                if canvas_hovered { // 条件判断
                    ctx.set_cursor_icon(egui::CursorIcon::Default); // 执行语句
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn push_notice(&mut self, text: String, color: Color32) { // 定义函数 push_notice
        self.notice_seq = self.notice_seq.wrapping_add(1); // 赋值 self.notice_seq
        self.notices.push(NoticeView { // 执行语句
            id: self.notice_seq, // 字段/参数 id
            at: Instant::now(), // 字段/参数 at
            text, // 传入或列举 text
            color, // 传入或列举 color
        }); // 结束代码块
        if self.notices.len() > 6 { // 条件判断
            self.notices.remove(0); // 执行语句
        } // 结束代码块
    } // 结束代码块

    fn upsert_file_transfer( // 定义函数 upsert_file_transfer
        &mut self, // 执行语句
        transfer_id: u32, // 字段/参数 transfer_id
        direction: FileDirection, // 字段/参数 direction
        name: String, // 字段/参数 name
        transferred: u64, // 字段/参数 transferred
        total: u64, // 字段/参数 total
        status: String, // 字段/参数 status
        path: Option<std::path::PathBuf>, // 字段/参数 path
    ) { // 执行语句
        if let Some(existing) = self // 模式匹配条件分支
            .file_transfers // 调用方法 file_transfers
            .iter_mut() // 调用方法 iter_mut
            .find(|transfer| transfer.transfer_id == transfer_id && transfer.direction == direction) // 调用方法 find
        { // 开始代码块
            existing.transferred = transferred; // 赋值 existing.transferred
            existing.total = total; // 赋值 existing.total
            existing.status = status; // 赋值 existing.status
            if path.is_some() { // 条件判断
                existing.path = path; // 赋值 existing.path
            } // 结束代码块
        } else { // 否则分支
            self.file_transfers.push(FileTransferView { // 执行语句
                transfer_id, // 传入或列举 transfer_id
                direction, // 传入或列举 direction
                name, // 传入或列举 name
                transferred, // 传入或列举 transferred
                total, // 传入或列举 total
                status, // 传入或列举 status
                path, // 传入或列举 path
            }); // 结束代码块
        } // 结束代码块
        if self.file_transfers.len() > 12 { // 条件判断
            self.file_transfers.remove(0); // 执行语句
        } // 结束代码块
    } // 结束代码块

    fn current_monitor(&self) -> Option<aurora_proto::proto::MonitorInfo> { // 定义函数 current_monitor
        self.remote // 执行语句
            .remote_monitors // 调用方法 remote_monitors
            .iter() // 调用方法 iter
            .find(|monitor| monitor.id == self.remote.command_monitor) // 调用方法 find
            .copied() // 调用方法 copied
            .or_else(|| self.remote.remote_monitors.first().copied()) // 调用方法 or_else
    } // 结束代码块

    fn displayed_monitor(&self) -> Option<aurora_proto::proto::MonitorInfo> { // 定义函数 displayed_monitor
        self.remote // 执行语句
            .remote_monitors // 调用方法 remote_monitors
            .iter() // 调用方法 iter
            .find(|monitor| Some(monitor.id) == self.remote.displayed_monitor) // 调用方法 find
            .copied() // 调用方法 copied
    } // 结束代码块

    fn handle_input(&mut self, ctx: &egui::Context, image_rect: Rect, blocked: &[Rect]) { // 定义函数 handle_input
        if self.remote.secure_desktop && !self.remote.secure_interactive { // 条件判断
            return; // 返回结果
        } // 结束代码块
        if !self.status.is_live() { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let Some(monitor) = self.displayed_monitor() else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        let modifiers = ctx.input(|input| input.modifiers); // 绑定变量 modifiers
        let modifier_events = modifier_events(self.last_modifiers, modifiers); // 绑定变量 modifier_events
        // 本地文本框可能在修饰键按下与松开之间抢占键盘焦点；若丢弃
        // 该松开事件，会导致被控端的 Ctrl/Shift/Alt 卡死在按下状态。
        // 因此所有松开事件始终透传。
        let wants_local_keyboard = ctx.wants_keyboard_input(); // 绑定变量 wants_local_keyboard
        for event in modifier_events { // 遍历循环
            if !wants_local_keyboard || matches!(event, KeyEvent::Up { .. }) { // 条件判断
                self.send_key(event); // 调用 send_key
            } // 结束代码块
        } // 结束代码块
        self.last_modifiers = modifiers; // 赋值 self.last_modifiers

        let (pointer, scroll, mouse_events) = ctx.input(|input| { // 解构绑定变量
            let mouse_events = input // 绑定变量 mouse_events
                .events // 调用方法 events
                .iter() // 调用方法 iter
                .filter_map(|event| match event { // 调用方法 filter_map
                    egui::Event::PointerButton { // 字段/参数 egui
                        pos, // 传入或列举 pos
                        button, // 传入或列举 button
                        pressed, // 传入或列举 pressed
                        .. // 链式调用
                    } => Some((*pos, *button, *pressed)), // 匹配分支处理
                    _ => None, // 匹配分支处理
                }) // 结束代码块
                .collect::<Vec<_>>(); // 收集为集合
            ( // 开始代码块
                input.pointer.hover_pos(), // 执行语句
                input.smooth_scroll_delta, // 执行语句
                mouse_events, // 传入或列举 mouse_events
            ) // 结束代码块
        }); // 结束代码块
        let contains = // 绑定变量 contains
            |pos| image_rect.contains(pos) && !blocked.iter().any(|rect| rect.contains(pos)); // 执行语句
        let normalize = |pos: egui::Pos2| { // 绑定变量 normalize
            ( // 开始代码块
                ((pos.x - image_rect.left()) / image_rect.width()).clamp(0.0, 1.0) as f64, // 执行语句
                ((pos.y - image_rect.top()) / image_rect.height()).clamp(0.0, 1.0) as f64, // 执行语句
            ) // 结束代码块
        }; // 结束代码块
        let pointer_in_image = pointer.filter(|pos| image_rect.contains(*pos)); // 绑定变量 pointer_in_image
        let hovered = pointer.filter(|&pos| contains(pos)).map(normalize); // 绑定变量 hovered
        for (pos, button, pressed) in mouse_events { // 遍历循环
            let (index, button) = match button { // 解构绑定变量
                egui::PointerButton::Primary => (0, MouseButton::Left), // 匹配分支处理
                egui::PointerButton::Secondary => (1, MouseButton::Right), // 匹配分支处理
                egui::PointerButton::Middle => (2, MouseButton::Middle), // 匹配分支处理
                _ => continue, // 匹配分支处理
            }; // 结束代码块
            let action = match pressed { // 绑定变量 action
                true if contains(pos) => MouseEventKind::Down, // 匹配分支处理
                false if self.pressed_mouse[index] => MouseEventKind::Up, // 匹配分支处理
                _ => continue, // 匹配分支处理
            }; // 结束代码块
            if contains(pos) { // 条件判断
                let (x, y) = normalize(pos); // 解构绑定变量
                if self.try_command(ControllerCommand::MouseButtonAt { // 条件判断
                    monitor_id: monitor.id, // 字段/参数 monitor_id
                    x, // 传入或列举 x
                    y, // 传入或列举 y
                    button, // 传入或列举 button
                    action, // 传入或列举 action
                }) { // 执行语句
                    self.last_pointer_sent = Some((monitor.id, x, y)); // 赋值 self.last_pointer_sent
                    self.last_pointer_sent_at = Some(Instant::now()); // 赋值 self.last_pointer_sen...
                    self.pending_pointer_move = None; // 赋值 self.pending_pointer_...
                    self.pressed_mouse[index] = pressed; // 赋值 self.pressed_mouse[in...
                } // 结束代码块
            } else if !pressed { // 否则若满足条件
                // 画面外的鼠标释放不能把远端光标拉到画面边缘；改为原地释放。
                if self.try_command(ControllerCommand::MouseButton { button, action }) { // 条件判断
                    self.pressed_mouse[index] = false; // 赋值 self.pressed_mouse[in...
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        // 自愈机制：egui 维护权威的按键状态。指针捕获在窗口外结束时会发出
        // PointerGone 而没有释放事件，且命令队列可能丢弃单个事件；
        // 通过对账修正任意不一致，避免远端按键卡死。
        let (press_origin, buttons_down) = ctx.input(|input| { // 解构绑定变量
            ( // 开始代码块
                input.pointer.press_origin(), // 执行语句
                [ // 开始代码块
                    input.pointer.button_down(egui::PointerButton::Primary), // 执行语句
                    input.pointer.button_down(egui::PointerButton::Secondary), // 执行语句
                    input.pointer.button_down(egui::PointerButton::Middle), // 执行语句
                ], // 结束代码块
            ) // 结束代码块
        }); // 结束代码块
        for (index, down) in buttons_down.into_iter().enumerate() { // 遍历循环
            if down == self.pressed_mouse[index] { // 条件判断
                continue; // 跳过本轮继续循环
            } // 结束代码块
            let button = [MouseButton::Left, MouseButton::Right, MouseButton::Middle][index]; // 绑定变量 button
            let action = if down { // 绑定变量 action
                MouseEventKind::Down // 执行语句
            } else { // 否则分支
                MouseEventKind::Up // 执行语句
            }; // 结束代码块
            if down { // 条件判断
                // 仅补发确实起始于远端画面内的漏掉按下事件；从控件拖入不应触发点击。
                let Some((x, y)) = press_origin.filter(|pos| contains(*pos)).map(normalize) else { // 绑定变量 Some
                    continue; // 跳过本轮继续循环
                }; // 结束代码块
                if self.try_command(ControllerCommand::MouseButtonAt { // 条件判断
                    monitor_id: monitor.id, // 字段/参数 monitor_id
                    x, // 传入或列举 x
                    y, // 传入或列举 y
                    button, // 传入或列举 button
                    action, // 传入或列举 action
                }) { // 执行语句
                    self.last_pointer_sent = Some((monitor.id, x, y)); // 赋值 self.last_pointer_sent
                    self.last_pointer_sent_at = Some(Instant::now()); // 赋值 self.last_pointer_sen...
                    self.pending_pointer_move = None; // 赋值 self.pending_pointer_...
                    self.pressed_mouse[index] = true; // 赋值 self.pressed_mouse[in...
                } // 结束代码块
            } else if self.try_command(ControllerCommand::MouseButton { button, action }) { // 否则若满足条件
                self.pressed_mouse[index] = false; // 赋值 self.pressed_mouse[in...
            } // 结束代码块
        } // 结束代码块

        #[cfg(windows)] // 条件编译属性
        { // 开始代码块
            // egui 0.31 在 PointerGone 时会清空指针位置，但保留按键状态且不会
            // 合成释放事件，导致窗口外释放的按键可能永远卡在按下状态。向 Windows
            // 查询物理按键状态，并释放所有实际已松开的按键。
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState; // 引入模块 windows_sys::Win32::UI::Input::Keyboa...
            const BUTTONS: [(i32, usize); 3] = [(0x01, 0), (0x02, 1), (0x04, 2)]; // 左键 / 右键 / 中键（VK_LBUTTON / VK_RBUTTON / VK_MBUTTON）
            for (vk, index) in BUTTONS { // 遍历循环
                if !self.pressed_mouse[index] { // 条件判断
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                let physically_down = unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0; // 绑定变量 physically_down
                if physically_down { // 条件判断
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                if self.try_command(ControllerCommand::MouseButton { // 条件判断
                    button: [MouseButton::Left, MouseButton::Right, MouseButton::Middle][index], // 字段/参数 button
                    action: MouseEventKind::Up, // 字段/参数 action
                }) { // 执行语句
                    self.pressed_mouse[index] = false; // 赋值 self.pressed_mouse[in...
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        let now = Instant::now(); // 绑定变量 now
        if let Some((x, y)) = hovered { // 模式匹配条件分支
            if self.last_pointer_sent != Some((monitor.id, x, y)) { // 条件判断
                match pointer_move_wait(self.last_pointer_sent_at, now, POINTER_SEND_INTERVAL) { // 模式匹配分支
                    None => { // 匹配分支处理
                        if self.try_command(ControllerCommand::PointerMove { // 条件判断
                            monitor_id: monitor.id, // 字段/参数 monitor_id
                            x, // 传入或列举 x
                            y, // 传入或列举 y
                        }) { // 执行语句
                            self.last_pointer_sent = Some((monitor.id, x, y)); // 赋值 self.last_pointer_sent
                            self.last_pointer_sent_at = Some(now); // 赋值 self.last_pointer_sen...
                            self.pending_pointer_move = None; // 赋值 self.pending_pointer_...
                        } // 结束代码块
                    } // 结束代码块
                    Some(remaining) => { // 构造有值选项
                        self.pending_pointer_move = Some((monitor.id, x, y)); // 赋值 self.pending_pointer_...
                        ctx.request_repaint_after(remaining); // 执行语句
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        if let Some((pending_monitor, px, py)) = self.pending_pointer_move { // 模式匹配条件分支
            if self.last_pointer_sent == Some((pending_monitor, px, py)) { // 条件判断
                self.pending_pointer_move = None; // 赋值 self.pending_pointer_...
            } else { // 否则分支
                match pointer_move_wait(self.last_pointer_sent_at, now, POINTER_SEND_INTERVAL) { // 模式匹配分支
                    None => { // 匹配分支处理
                        if self.try_command(ControllerCommand::PointerMove { // 条件判断
                            monitor_id: pending_monitor, // 字段/参数 monitor_id
                            x: px, // 字段/参数 x
                            y: py, // 字段/参数 y
                        }) { // 执行语句
                            self.last_pointer_sent = Some((pending_monitor, px, py)); // 赋值 self.last_pointer_sent
                            self.last_pointer_sent_at = Some(now); // 赋值 self.last_pointer_sen...
                            self.pending_pointer_move = None; // 赋值 self.pending_pointer_...
                        } // 结束代码块
                    } // 结束代码块
                    Some(remaining) => { // 构造有值选项
                        ctx.request_repaint_after(remaining); // 执行语句
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块

        if hovered.is_some() && scroll != Vec2::ZERO { // 条件判断
            if let Some((pending_monitor, px, py)) = self.pending_pointer_move.take() { // 模式匹配条件分支
                if self.try_command(ControllerCommand::PointerMove { // 条件判断
                    monitor_id: pending_monitor, // 字段/参数 monitor_id
                    x: px, // 字段/参数 x
                    y: py, // 字段/参数 y
                }) { // 执行语句
                    self.last_pointer_sent = Some((pending_monitor, px, py)); // 赋值 self.last_pointer_sent
                    self.last_pointer_sent_at = Some(now); // 赋值 self.last_pointer_sen...
                } // 结束代码块
            } // 结束代码块
            let horizontal = (-scroll.x / 40.0).round() as i32; // 绑定变量 horizontal
            let vertical = (-scroll.y / 40.0).round() as i32; // 绑定变量 vertical
            if horizontal != 0 || vertical != 0 { // 条件判断
                self.command(ControllerCommand::Wheel { // 调用 command
                    horizontal, // 传入或列举 horizontal
                    vertical, // 传入或列举 vertical
                }); // 结束代码块
            } // 结束代码块
        } // 结束代码块

        let wants_remote_keys = pointer_in_image.is_some() && !ctx.wants_keyboard_input(); // 绑定变量 wants_remote_keys
        let mut key_events = Vec::new(); // 声明可变变量 key_events
        ctx.input(|input| { // 执行语句
            for event in &input.events { // 遍历循环
                match event { // 模式匹配分支
                    egui::Event::Text(text) // 字段/参数 egui
                        if !text.is_empty() && !shortcut_modifier_active(modifiers) => // 条件判断
                    { // 开始代码块
                        if wants_remote_keys { // 条件判断
                            key_events.push(KeyEvent::Text { text: text.clone() }); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    egui::Event::Key { // 字段/参数 egui
                        key, // 传入或列举 key
                        pressed, // 传入或列举 pressed
                        repeat, // 传入或列举 repeat
                        .. // 链式调用
                    } => { // 匹配分支处理
                        if *repeat { // 条件判断
                            continue; // 跳过本轮继续循环
                        } // 结束代码块
                        if let Some(event) = key_event_from_key(*key, *pressed, modifiers) { // 模式匹配条件分支
                            if *pressed { // 条件判断
                                if !wants_remote_keys { // 条件判断
                                    continue; // 跳过本轮继续循环
                                } // 结束代码块
                                self.held_keys.insert(*key); // 执行语句
                            } else if !self.held_keys.remove(key) { // 否则若满足条件
                                continue; // 跳过本轮继续循环
                            } // 结束代码块
                            key_events.push(event); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    _ => {} // 匹配分支处理
                } // 结束代码块
            } // 结束代码块
        }); // 结束代码块
        for event in key_events { // 遍历循环
            self.send_key(event); // 调用 send_key
        } // 结束代码块
    } // 结束代码块

    fn send_key(&mut self, event: aurora_proto::proto::KeyEvent) { // 定义函数 send_key
        self.command(ControllerCommand::Key(event)); // 调用 command
    } // 结束代码块

    fn command(&mut self, command: ControllerCommand) -> bool { // 定义函数 command
        if self // 条件判断
            .session // 调用方法 session
            .as_ref() // 调用方法 as_ref
            .is_some_and(|session| session.try_command(command)) // 调用方法 is_some_and
        { // 开始代码块
            true // 布尔常量值
        } else { // 否则分支
            log::debug!("controller command queue is full"); // 字段/参数 log
            false // 布尔常量值
        } // 结束代码块
    } // 结束代码块

    fn try_command(&self, command: ControllerCommand) -> bool { // 定义函数 try_command
        self.session // 执行语句
            .as_ref() // 调用方法 as_ref
            .is_some_and(|session| session.try_command(command)) // 调用方法 is_some_and
    } // 结束代码块

    fn schedule_save(&mut self) { // 定义函数 schedule_save
        self.settings_dirty_since = Some(Instant::now()); // 赋值 self.settings_dirty_s...
    } // 结束代码块

    fn sync_quality(&mut self) { // 定义函数 sync_quality
        self.settings.clamp(); // 执行语句
        self.command(ControllerCommand::SetQuality(aurora_proto::proto::QualityUpdate { // 调用 command
            quality: self.settings.quality, // 字段/参数 quality
            max_width: self.settings.max_width, // 字段/参数 max_width
            target_fps: self.settings.target_fps, // 字段/参数 target_fps
            monitor_id: self // 字段/参数 monitor_id
                .remote // 调用方法 remote
                .remote_monitors // 调用方法 remote_monitors
                .first() // 调用方法 first
                .map(|monitor| monitor.id), // 映射转换值
        })); // 执行语句
    } // 结束代码块

    fn sync_background_runtime(&mut self) { // 定义函数 sync_background_runtime
        let config = BackgroundConfig::from_settings(&self.settings); // 绑定变量 config
        if config != self.background_config { // 条件判断
            self.background_runtime.apply(config.clone()); // 执行语句
            self.background_config = config; // 赋值 self.background_config
        } // 结束代码块
    } // 结束代码块

    fn save_settings_now(&mut self) { // 定义函数 save_settings_now
        let old_relay = self.settings.relay_url.clone(); // 绑定变量 old_relay
        self.settings.clamp(); // 执行语句
        self.settings.normalize_relay_host(); // 执行语句
        self.settings.save(); // 执行语句
        #[cfg(not(target_os = "android"))] // 条件编译属性
        if let Err(error) = self.backend.apply_autostart(self.settings.launch_at_login) { // 模式匹配条件分支
            log::warn!("login auto-start registration failed: {error}"); // 字段/参数 log
        } // 结束代码块
        self.settings_dirty_since = None; // 赋值 self.settings_dirty_s...
        self.sync_background_runtime(); // 调用 sync_background_runtime
        if self.settings.relay_url != old_relay { // 条件判断
            self.restart_relay_health(); // 调用 restart_relay_health
        } // 结束代码块
    } // 结束代码块

    fn native_window_visible(&self) -> bool { // 定义函数 native_window_visible
        if self.window_hidden { // 条件判断
            false // 布尔常量值
        } else if self.window_hwnd.is_some() { // 否则若满足条件
            self.backend.is_native_window_visible(self.window_hwnd) // 执行语句
                && !self.backend.is_native_window_minimized(self.window_hwnd) // 执行语句
        } else { // 否则分支
            true // 布尔常量值
        } // 结束代码块
    } // 结束代码块

    /// 实时状态栏的紧凑路由摘要：当前活跃地址族及其 RTT，
    /// 若已探测到备选地址族则一并展示。
    fn route_label(&self) -> Option<String> { // 定义函数 route_label
        let route = self.route.as_ref()?; // 绑定变量 route
        match (route.rtt_ms, route.alt_rtt_ms) { // 模式匹配分支
            (Some(current), Some(alt)) => Some(format!( // 匹配分支处理
                "{} {current}ms · 备用 {} {alt}ms", // 执行语句
                route.family, route.alt_family // 执行语句
            )), // 执行语句
            (Some(current), None) => Some(format!("{} {current}ms", route.family)), // 匹配分支处理
            (None, Some(alt)) => Some(format!( // 匹配分支处理
                "{} · 备用 {} {alt}ms", // 执行语句
                route.family, route.alt_family // 执行语句
            )), // 执行语句
            (None, None) => Some(route.family.clone()), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    fn sync_window_state(&mut self) { // 定义函数 sync_window_state
        let Some(hidden_since) = self.window_hidden_since else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        if hidden_since.elapsed() < Duration::from_millis(400) { // 条件判断
            return; // 返回结果
        } // 结束代码块
        if self.window_hwnd.is_some() // 条件判断
            && self.backend.is_native_window_visible(self.window_hwnd) // 执行语句
            && !self.backend.is_native_window_minimized(self.window_hwnd) // 执行语句
        { // 开始代码块
            self.backend.set_native_taskbar_visibility(self.window_hwnd, true); // 执行语句
            self.window_hidden = false; // 赋值 self.window_hidden
            self.window_hidden_since = None; // 赋值 self.window_hidden_since
        } // 结束代码块
    } // 结束代码块

    /// 让窗口适配当前显示器：首帧与跨屏拖动时把初始尺寸和最小尺寸
    /// 同时收紧到显示器可用范围内，避免高 DPI 小屏上窗口超出屏幕。
    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn fit_window_to_monitor(&mut self, ctx: &egui::Context) { // 定义函数 fit_window_to_monitor
        if self.remote_fullscreen || self.quit_requested { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let Some(monitor) = ctx.input(|input| input.viewport().monitor_size) else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        if monitor.x < 120.0 || monitor.y < 120.0 { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let changed = self.monitor_size != Some(monitor); // 绑定变量 changed
        self.monitor_size = Some(monitor); // 赋值 self.monitor_size
        if self.window_fit_done && !changed { // 条件判断
            return; // 返回结果
        } // 结束代码块
        self.window_fit_done = true; // 赋值 self.window_fit_done
        // `monitor_size` 不含任务栏等系统占用，预留边距后作为可用工作区。
        let work = (monitor - Vec2::new(0.0, 48.0)).at_least(Vec2::new(480.0, 320.0)); // 绑定变量 work
        let min = Vec2::new(560.0, 420.0).min(work); // 绑定变量 min
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min)); // 执行语句
        // 只有当当前窗口确实超出该显示器工作区时才收缩；用户保存的
        // 窗口尺寸只要放得下就保留，不每次启动强制回默认尺寸。
        let overflows = ctx // 绑定变量 overflows
            .input(|input| input.viewport().inner_rect) // 调用方法 input
            .map(|rect| rect.width() > work.x || rect.height() > work.y) // 映射转换值
            .unwrap_or(true); // 调用方法 unwrap_or
        if changed && overflows { // 条件判断
            let target = Vec2::new(1100.0, 700.0).min(work); // 绑定变量 target
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target)); // 执行语句
        } // 结束代码块
    } // 结束代码块

    fn show_native_window(&mut self, ctx: &egui::Context) { // 定义函数 show_native_window
        self.backend.set_native_taskbar_visibility(self.window_hwnd, true); // 执行语句
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true)); // 执行语句
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false)); // 执行语句
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus); // 执行语句
        self.window_hidden = false; // 赋值 self.window_hidden
        self.window_hidden_since = None; // 赋值 self.window_hidden_since
        log::debug!("native window show requested"); // 字段/参数 log
    } // 结束代码块

    fn hide_native_window(&mut self, ctx: &egui::Context) { // 定义函数 hide_native_window
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)); // 执行语句
        self.backend.set_native_taskbar_visibility(self.window_hwnd, false); // 执行语句
        self.window_hidden = true; // 赋值 self.window_hidden
        self.window_hidden_since = Some(Instant::now()); // 赋值 self.window_hidden_since
        log::debug!("native window hide requested"); // 字段/参数 log
    } // 结束代码块

    fn toggle_native_window(&mut self, ctx: &egui::Context) { // 定义函数 toggle_native_window
        let actual_visible = if self.window_hwnd.is_some() { // 绑定变量 actual_visible
            self.backend.is_native_window_visible(self.window_hwnd) // 执行语句
                && !self.backend.is_native_window_minimized(self.window_hwnd) // 执行语句
        } else { // 否则分支
            !self.window_hidden // 执行语句
        }; // 结束代码块
        if actual_visible { // 条件判断
            self.hide_native_window(ctx); // 调用 hide_native_window
        } else { // 否则分支
            self.show_native_window(ctx); // 调用 show_native_window
        } // 结束代码块
    } // 结束代码块

    /// 进入或退出沉浸式远程控制。原生窗口将切换为真实全屏，并隐藏应用
    /// 外框，使远端画布占满屏幕的每一个像素。
    fn set_remote_fullscreen(&mut self, ctx: &egui::Context, enabled: bool) { // 定义函数 set_remote_fullscreen
        if self.remote_fullscreen == enabled { // 条件判断
            return; // 返回结果
        } // 结束代码块
        self.remote_fullscreen = enabled; // 赋值 self.remote_fullscreen
        if enabled && self.window_hidden { // 条件判断
            self.show_native_window(ctx); // 调用 show_native_window
        } // 结束代码块
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(enabled)); // 执行语句
        ctx.request_repaint(); // 执行语句
        log::debug!("remote fullscreen toggled: {enabled}"); // 字段/参数 log
    } // 结束代码块

    fn toggle_remote_fullscreen(&mut self, ctx: &egui::Context) { // 定义函数 toggle_remote_fullscreen
        self.set_remote_fullscreen(ctx, !self.remote_fullscreen); // 调用 set_remote_fullscreen
    } // 结束代码块

    fn handle_close_request(&mut self, ctx: &egui::Context) { // 定义函数 handle_close_request
        if self.quit_requested || !ctx.input(|input| input.viewport().close_requested()) { // 条件判断
            return; // 返回结果
        } // 结束代码块
        // 绝不允许关闭窗口时静默终止会话。启用后台模式时改为隐藏窗口；
        // 否则向用户弹出显式退出确认。关闭浏览器标签页与原生进程无关，
        // 完全由浏览器自行处理。
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose); // 执行语句
        if self.settings.run_in_background { // 条件判断
            self.hide_native_window(ctx); // 调用 hide_native_window
        } else { // 否则分支
            self.quit_confirm_open = true; // 赋值 self.quit_confirm_open
        } // 结束代码块
    } // 结束代码块

    fn request_quit(&mut self, ctx: &egui::Context) { // 定义函数 request_quit
        if self.quit_requested { // 条件判断
            return; // 返回结果
        } // 结束代码块
        log::info!("Aurora Desk explicit quit requested"); // 字段/参数 log
        self.quit_requested = true; // 赋值 self.quit_requested
        self.quit_confirm_open = false; // 赋值 self.quit_confirm_open
        self.settings.clamp(); // 执行语句
        self.settings.save(); // 执行语句
        self.disconnect(); // 调用 disconnect
        #[cfg(not(target_os = "android"))] // 条件编译属性
        self.stop_host(); // 调用 stop_host
        ctx.send_viewport_cmd(egui::ViewportCommand::Close); // 执行语句
    } // 结束代码块

    fn open_browser_ui(&mut self) { // 定义函数 open_browser_ui
        let status = self.background_runtime.status(); // 绑定变量 status
        if let Some(url) = status.web_ui_url { // 模式匹配条件分支
            if let Err(err) = self.backend.open_url(&url) { // 模式匹配条件分支
                self.push_notice(format!("无法打开浏览器 UI：{err}"), theme::danger()); // 调用 push_notice
            } // 结束代码块
            return; // 返回结果
        } // 结束代码块
        let reason = status // 绑定变量 reason
            .web_ui_error // 调用方法 web_ui_error
            .unwrap_or_else(|| "浏览器 UI 已关闭，请先在后台设置中启用。".into()); // 调用方法 unwrap_or_else
        self.push_notice(reason, theme::warning()); // 调用 push_notice
    } // 结束代码块

    fn apply_browser_settings(&mut self, value: serde_json::Value) { // 定义函数 apply_browser_settings
        let old_relay = self.settings.relay_url.clone(); // 绑定变量 old_relay
        match serde_json::from_value::<Settings>(value) { // 模式匹配分支
            Ok(mut settings) => { // 返回成功结果
                settings.clamp(); // 执行语句
                settings.normalize_relay_host(); // 执行语句
                self.settings = settings; // 赋值 self.settings
                self.settings_dirty_since = None; // 赋值 self.settings_dirty_s...
                self.settings.save(); // 执行语句
                self.sync_background_runtime(); // 调用 sync_background_runtime
                self.sync_quality(); // 调用 sync_quality
                self.push_notice("浏览器 UI 设置已保存并生效".into(), theme::success()); // 调用 push_notice
                if self.settings.relay_url != old_relay { // 条件判断
                    self.restart_relay_health(); // 调用 restart_relay_health
                } // 结束代码块
            } // 结束代码块
            Err(err) => { // 返回错误结果
                self.push_notice(format!("浏览器 UI 设置无效：{err}"), theme::danger()); // 调用 push_notice
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn drain_background_commands(&mut self, ctx: &egui::Context) { // 定义函数 drain_background_commands
        let commands = self.background_runtime.take_commands(); // 绑定变量 commands
        if commands.is_empty() { // 条件判断
            return; // 返回结果
        } // 结束代码块
        for command in commands { // 遍历循环
            log::debug!("background command: {}", ui_command_name(&command)); // 字段/参数 log
            self.handle_ui_command(ctx, command); // 调用 handle_ui_command
            if self.quit_requested { // 条件判断
                break; // 跳出循环
            } // 结束代码块
        } // 结束代码块
        if !self.quit_requested { // 条件判断
            self.publish_ui_snapshot(true); // 调用 publish_ui_snapshot
        } // 结束代码块
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn poll_tray_events(&mut self, ctx: &egui::Context) { // 定义函数 poll_tray_events
        let Some(tray) = self.tray.as_ref() else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        let mut actions = Vec::new(); // 声明可变变量 actions
        loop { // 持续循环
            match tray.try_recv() { // 模式匹配分支
                Some(action) => actions.push(action), // 构造有值选项
                None => break, // 匹配分支处理
            } // 结束代码块
        } // 结束代码块
        for action in actions { // 遍历循环
            self.handle_tray_action(ctx, action); // 调用 handle_tray_action
        } // 结束代码块
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn handle_tray_action(&mut self, ctx: &egui::Context, action: TrayAction) { // 定义函数 handle_tray_action
        match action { // 模式匹配分支
            TrayAction::ShowWindow => self.show_native_window(ctx), // 匹配分支处理
            TrayAction::HideWindow => self.hide_native_window(ctx), // 匹配分支处理
            TrayAction::ToggleWindow => self.toggle_native_window(ctx), // 匹配分支处理
            TrayAction::ShareStart => { // 匹配分支处理
                self.show_native_window(ctx); // 调用 show_native_window
                // 被控端始终运行，尝试重新启动（如果因权限等原因停止了）
                if !self.share_running { // 条件判断
                    self.start_host(); // 调用 start_host
                } // 结束代码块
                self.page = Page::Connect; // 赋值 self.page
            } // 结束代码块
            TrayAction::ShareStop => { // 匹配分支处理
                // 被控端始终运行，托盘停止操作无效
                self.push_notice( // 调用 push_notice
                    "被控端始终运行，关闭程序才会停止共享。".into(), // 执行语句
                    theme::warning(), // 字段/参数 theme
                ); // 执行语句
            } // 结束代码块
            TrayAction::ShareRegenerate => { // 匹配分支处理
                // 共享始终运行，重新生成会话码
                if self.regenerate_share_code() { // 条件判断
                    self.push_notice("托盘：已生成新会话码".into(), theme::accent()); // 调用 push_notice
                } // 结束代码块
            } // 结束代码块
            TrayAction::Quit => { // 匹配分支处理
                self.show_native_window(ctx); // 调用 show_native_window
                self.request_quit(ctx); // 调用 request_quit
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn handle_ui_command(&mut self, ctx: &egui::Context, command: UiCommand) { // 定义函数 handle_ui_command
        match command { // 模式匹配分支
            UiCommand::ShowWindow => self.show_native_window(ctx), // 匹配分支处理
            UiCommand::HideWindow => self.hide_native_window(ctx), // 匹配分支处理
            UiCommand::ToggleWindow => self.toggle_native_window(ctx), // 匹配分支处理
            UiCommand::Quit => self.request_quit(ctx), // 匹配分支处理
            UiCommand::SaveSettings { settings } => self.apply_browser_settings(settings), // 匹配分支处理
            UiCommand::ShareStart => // 匹配分支处理
            { // 开始代码块
                #[cfg(not(target_os = "android"))] // 条件编译属性
                if !self.share_running { // 条件判断
                    self.start_host(); // 调用 start_host
                } // 结束代码块
            } // 结束代码块
            UiCommand::ShareStop => { // 匹配分支处理
                // 被控端始终运行，浏览器界面停止操作无效
                self.push_notice( // 调用 push_notice
                    "被控端始终运行，关闭程序才会停止共享。".into(), // 执行语句
                    theme::warning(), // 字段/参数 theme
                ); // 执行语句
            } // 结束代码块
            UiCommand::ShareRegenerate => { // 匹配分支处理
                // 共享始终运行，重新生成会话码
                self.regenerate_share_code(); // 调用 regenerate_share_code
            } // 结束代码块
            UiCommand::Connect { code, password } => { // 匹配分支处理
                let code = code.trim().to_string(); // 绑定变量 code
                self.code_input = code.clone(); // 赋值 self.code_input
                replace_secret(&mut self.password_input, password.clone()); // 调用 replace_secret
                self.connect_with(&code, &password); // 调用 connect_with
            } // 结束代码块
            UiCommand::Disconnect => self.disconnect(), // 匹配分支处理
            UiCommand::SelectMonitor { id } => self.select_monitor(id), // 匹配分支处理
            UiCommand::RequestKeyframe => { // 匹配分支处理
                self.command(ControllerCommand::RequestKeyframe); // 调用 command
            } // 结束代码块
            UiCommand::PointerMove { x, y } => { // 匹配分支处理
                if let Some(monitor) = self.displayed_monitor() { // 模式匹配条件分支
                    self.command(ControllerCommand::PointerMove { // 调用 command
                        monitor_id: monitor.id, // 字段/参数 monitor_id
                        x: x.clamp(0.0, 1.0), // 字段/参数 x
                        y: y.clamp(0.0, 1.0), // 字段/参数 y
                    }); // 结束代码块
                } // 结束代码块
            } // 结束代码块
            UiCommand::MouseButton { // 执行语句
                button, // 传入或列举 button
                action, // 传入或列举 action
                x, // 传入或列举 x
                y, // 传入或列举 y
            } => { // 匹配分支处理
                if let (Some(button), Some(action)) = // 模式匹配条件分支
                    (parse_mouse_button(&button), parse_mouse_action(&action)) // 执行语句
                { // 开始代码块
                    if let (Some(monitor), Some(x), Some(y)) = (self.displayed_monitor(), x, y) { // 模式匹配条件分支
                        self.command(ControllerCommand::MouseButtonAt { // 调用 command
                            monitor_id: monitor.id, // 字段/参数 monitor_id
                            x: x.clamp(0.0, 1.0), // 字段/参数 x
                            y: y.clamp(0.0, 1.0), // 字段/参数 y
                            button, // 传入或列举 button
                            action, // 传入或列举 action
                        }); // 结束代码块
                    } else { // 否则分支
                        self.command(ControllerCommand::MouseButton { button, action }); // 调用 command
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
            UiCommand::Wheel { // 执行语句
                horizontal, // 传入或列举 horizontal
                vertical, // 传入或列举 vertical
            } => { // 匹配分支处理
                self.command(ControllerCommand::Wheel { // 调用 command
                    horizontal: horizontal.clamp(-20, 20), // 字段/参数 horizontal
                    vertical: vertical.clamp(-20, 20), // 字段/参数 vertical
                }); // 结束代码块
            } // 结束代码块
            UiCommand::Key { action, code } => { // 匹配分支处理
                if code.is_empty() || code.len() > 32 { // 条件判断
                    return; // 返回结果
                } // 结束代码块
                let event = match action.as_str() { // 绑定变量 event
                    "down" => KeyEvent::Down { key: code }, // 匹配分支处理
                    "up" => KeyEvent::Up { key: code }, // 匹配分支处理
                    _ => return, // 匹配分支处理
                }; // 结束代码块
                self.send_key(event); // 调用 send_key
            } // 结束代码块
            UiCommand::TextInput { text } => { // 匹配分支处理
                if !text.is_empty() && text.len() <= 64 * 1024 { // 条件判断
                    self.send_key(KeyEvent::Text { text }); // 调用 send_key
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn select_monitor(&mut self, monitor_id: u32) { // 定义函数 select_monitor
        if !self // 条件判断
            .remote // 调用方法 remote
            .remote_monitors // 调用方法 remote_monitors
            .iter() // 调用方法 iter
            .any(|monitor| monitor.id == monitor_id) // 调用方法 any
        { // 开始代码块
            return; // 返回结果
        } // 结束代码块
        self.remote.command_monitor = monitor_id; // 赋值 self.remote.command_m...
        self.command(ControllerCommand::SetQuality(QualityUpdate { // 调用 command
            quality: self.settings.quality, // 字段/参数 quality
            max_width: self.settings.max_width, // 字段/参数 max_width
            target_fps: self.settings.target_fps, // 字段/参数 target_fps
            monitor_id: Some(monitor_id), // 字段/参数 monitor_id
        })); // 执行语句
    } // 结束代码块

    fn build_ui_snapshot(&self) -> UiSnapshot { // 定义函数 build_ui_snapshot
        let (host, os, status_error) = match &self.status { // 解构绑定变量
            ControllerStatus::Connected { host, os, .. } => (host.clone(), os.clone(), None), // 匹配分支处理
            ControllerStatus::AuthFailed(reason) => { // 匹配分支处理
                (String::new(), String::new(), Some(reason.clone())) // 执行语句
            } // 结束代码块
            ControllerStatus::Stopped(reason) if reason != "尚未连接" => { // 匹配分支处理
                (String::new(), String::new(), Some(reason.clone())) // 执行语句
            } // 结束代码块
            _ => (String::new(), String::new(), None), // 匹配分支处理
        }; // 结束代码块
        #[cfg(not(target_os = "android"))] // 条件编译属性
        let (share_status, share_peer) = match &self.host_status { // 解构绑定变量
            Some(HostStatus::Starting) => ("starting", String::new()), // 构造有值选项
            Some(HostStatus::WaitingPeer { .. }) => ("waiting_peer", String::new()), // 构造有值选项
            Some(HostStatus::Connected { peer }) => ("connected", peer.clone()), // 构造有值选项
            Some(HostStatus::Locked { .. }) => ("locked", String::new()), // 构造有值选项
            Some(HostStatus::Error(_)) => ("error", String::new()), // 构造有值选项
            Some(HostStatus::Stopped) => ("stopped", String::new()), // 构造有值选项
            None if self.share_running => ("starting", String::new()), // 匹配分支处理
            None => ("stopped", String::new()), // 匹配分支处理
        }; // 结束代码块
        #[cfg(target_os = "android")] // 条件编译属性
        let (share_status, share_peer) = ("unsupported", String::new()); // 解构绑定变量
        let monitors = self // 绑定变量 monitors
            .remote // 调用方法 remote
            .remote_monitors // 调用方法 remote_monitors
            .iter() // 调用方法 iter
            .map(|monitor| MonitorSnapshot { // 映射转换值
                id: monitor.id, // 字段/参数 id
                width: monitor.width, // 字段/参数 width
                height: monitor.height, // 字段/参数 height
            }) // 结束代码块
            .collect(); // 收集为集合
        let selected_monitor = if self.remote.command_monitor != 0 { // 绑定变量 selected_monitor
            self.remote.command_monitor // 执行语句
        } else { // 否则分支
            self.remote // 执行语句
                .remote_monitors // 调用方法 remote_monitors
                .first() // 调用方法 first
                .map(|monitor| monitor.id) // 映射转换值
                .unwrap_or(0) // 调用方法 unwrap_or
        }; // 结束代码块
        let transport = self.transport.as_ref(); // 绑定变量 transport
        let route = self.route.as_ref(); // 绑定变量 route
        let controller = ControllerSnapshot { // 绑定变量 controller
            status: self.status.label(), // 字段/参数 status
            live: self.status.is_live(), // 字段/参数 live
            session_id: self.status.session_id(), // 字段/参数 session_id
            host, // 传入或列举 host
            os, // 传入或列举 os
            relay_family: route.map(|route| route.family.clone()), // 字段/参数 relay_family
            relay_remote: route.map(|route| route.remote.clone()), // 字段/参数 relay_remote
            relay_rtt_ms: route.and_then(|route| route.rtt_ms), // 字段/参数 relay_rtt_ms
            relay_alt_family: route.map(|route| route.alt_family.clone()), // 字段/参数 relay_alt_family
            relay_alt_rtt_ms: route.and_then(|route| route.alt_rtt_ms), // 字段/参数 relay_alt_rtt_ms
            fps: self.remote.fps_estimate, // 字段/参数 fps
            bandwidth_kbps: self.remote.bandwidth_kbps, // 字段/参数 bandwidth_kbps
            jpeg_bytes: self.remote.jpeg_bytes, // 字段/参数 jpeg_bytes
            latency_ms: self.remote.latency_ms, // 字段/参数 latency_ms
            monitors, // 传入或列举 monitors
            selected_monitor, // 传入或列举 selected_monitor
            frame_seq: self.remote.last_seq, // 字段/参数 frame_seq
            frame_width: self.remote.size[0] as u32, // 字段/参数 frame_width
            frame_height: self.remote.size[1] as u32, // 字段/参数 frame_height
            p2p_active: transport.map(|stats| stats.p2p_active).unwrap_or(false), // 字段/参数 p2p_active
            fallback_reason: transport.and_then(|stats| stats.fallback_reason.clone()), // 字段/参数 fallback_reason
            error: self.connect_error.clone().or(status_error), // 字段/参数 error
            relay_status: self.relay_status.to_string(), // 字段/参数 relay_status
        }; // 结束代码块
        let share = ShareSnapshot { // 绑定变量 share
            running: self.share_running, // 字段/参数 running
            code: self.share_code.clone(), // 字段/参数 code
            password: if self.mask_secrets { // 字段/参数 password
                "••••••••••••".into() // 执行语句
            } else { // 否则分支
                self.share_password.clone() // 执行语句
            }, // 结束代码块
            message: self.share_message.clone(), // 字段/参数 message
            status: share_status.into(), // 字段/参数 status
            peer: share_peer, // 字段/参数 peer
        }; // 结束代码块
        let notices = self // 绑定变量 notices
            .notices // 调用方法 notices
            .iter() // 调用方法 iter
            .map(|notice| NoticeSnapshot { // 映射转换值
                id: notice.id, // 字段/参数 id
                age_ms: notice.at.elapsed().as_millis() as u64, // 字段/参数 age_ms
                level: if notice.color == theme::danger() { // 字段/参数 level
                    "error".into() // 执行语句
                } else if notice.color == theme::warning() { // 否则若满足条件
                    "warning".into() // 执行语句
                } else if notice.color == theme::success() { // 否则若满足条件
                    "success".into() // 执行语句
                } else { // 否则分支
                    "info".into() // 执行语句
                }, // 结束代码块
                text: notice.text.clone(), // 字段/参数 text
            }) // 结束代码块
            .collect(); // 收集为集合
        UiSnapshot { // 构造或分支 UiSnapshot
            version: env!("CARGO_PKG_VERSION").into(), // 字段/参数 version
            protocol: aurora_proto::proto::PROTOCOL_VERSION, // 字段/参数 protocol
            settings: serde_json::to_value(&self.settings).unwrap_or(serde_json::Value::Null), // 字段/参数 settings
            share, // 传入或列举 share
            controller, // 传入或列举 controller
            notices, // 传入或列举 notices
            ui: Default::default(), // 字段/参数 ui
        } // 结束代码块
    } // 结束代码块

    fn publish_ui_snapshot(&mut self, force: bool) { // 定义函数 publish_ui_snapshot
        if !force && self.last_snapshot_at.elapsed() < Duration::from_millis(250) { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let snapshot = self.build_ui_snapshot(); // 绑定变量 snapshot
        let visible = self.native_window_visible(); // 绑定变量 visible
        self.background_runtime.publish(snapshot, visible); // 执行语句
        self.last_snapshot_at = Instant::now(); // 赋值 self.last_snapshot_at
    } // 结束代码块

    fn quit_dialog(&mut self, ctx: &egui::Context) { // 定义函数 quit_dialog
        if !self.quit_confirm_open { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let mut open = true; // 声明可变变量 open
        let mut quit = false; // 声明可变变量 quit
        let mut cancel = false; // 声明可变变量 cancel
        egui::Window::new("彻底退出 Aurora Desk") // 字段/参数 egui
            .open(&mut open) // 调用方法 open
            .collapsible(false) // 调用方法 collapsible
            .resizable(false) // 调用方法 resizable
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO) // 调用方法 anchor
            .show(ctx, |ui| { // 调用方法 show
                ui.set_width(380.0); // 执行语句
                ui.label( // 执行语句
                    RichText::new( // 执行语句
                        "远程会话、屏幕共享和本地浏览器 UI 都会停止。仅点击「彻底退出」才会结束后台进程。", // 执行语句
                    ) // 结束代码块
                    .size(13.0) // 调用方法 size
                    .color(theme::text_mid()), // 调用方法 color
                ); // 执行语句
                ui.add_space(14.0); // 执行语句
                ui.horizontal(|ui| { // 执行语句
                    if widgets::secondary_button(ui, "取消", 92.0, 34.0).clicked() { // 条件判断
                        cancel = true; // 赋值 cancel
                    } // 结束代码块
                    if widgets::danger_button(ui, "彻底退出", 108.0, 34.0).clicked() { // 条件判断
                        quit = true; // 赋值 quit
                    } // 结束代码块
                }); // 结束代码块
            }); // 结束代码块
        if quit { // 条件判断
            self.request_quit(ctx); // 调用 request_quit
        } else if cancel || !open { // 否则若满足条件
            self.quit_confirm_open = false; // 赋值 self.quit_confirm_open
        } // 结束代码块
    } // 结束代码块

    fn top_bar(&mut self, ui: &mut egui::Ui) { // 定义函数 top_bar
        let bar_rect = ui.max_rect(); // 绑定变量 bar_rect
        let compact = ui.available_width() < 900.0; // 绑定变量 compact
        ui.horizontal(|ui| { // 执行语句
            ui.add_space(2.0); // 执行语句
            let (logo_rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover()); // 解构绑定变量
            theme::paint_gradient_rounded_rect( // 字段/参数 theme
                ui.painter(), // 执行语句
                logo_rect, // 传入或列举 logo_rect
                11.0, // 执行语句
                Color32::from_rgba_unmultiplied( // 执行语句
                    theme::accent().r(), // 字段/参数 theme
                    theme::accent().g(), // 字段/参数 theme
                    theme::accent().b(), // 字段/参数 theme
                    42, // 执行语句
                ), // 结束代码块
                Color32::from_rgba_unmultiplied( // 执行语句
                    theme::accent_violet().r(), // 字段/参数 theme
                    theme::accent_violet().g(), // 字段/参数 theme
                    theme::accent_violet().b(), // 字段/参数 theme
                    32, // 执行语句
                ), // 结束代码块
            ); // 执行语句
            ui.painter().rect_stroke( // 执行语句
                logo_rect, // 传入或列举 logo_rect
                11.0, // 执行语句
                Stroke::new( // 执行语句
                    1.0_f32, // 执行语句
                    Color32::from_rgba_unmultiplied( // 执行语句
                        theme::accent_ice().r(), // 字段/参数 theme
                        theme::accent_ice().g(), // 字段/参数 theme
                        theme::accent_ice().b(), // 字段/参数 theme
                        38, // 执行语句
                    ), // 结束代码块
                ), // 结束代码块
                egui::StrokeKind::Inside, // 字段/参数 egui
            ); // 执行语句
            icons::paint_logo(ui, logo_rect); // 字段/参数 icons

            ui.add_space(2.0); // 执行语句
            ui.vertical(|ui| { // 执行语句
                ui.add_space(1.0); // 执行语句
                ui.label(RichText::new("Aurora Desk").size(16.5).strong()); // 执行语句
                ui.label( // 执行语句
                    RichText::new("端到端加密 · 远程桌面") // 执行语句
                        .size(10.0) // 调用方法 size
                        .color(theme::text_low()), // 调用方法 color
                ); // 执行语句
            }); // 结束代码块
            ui.add_space(22.0); // 执行语句
            ui.horizontal(|ui| { // 执行语句
                ui.spacing_mut().item_spacing.x = 4.0; // 赋值 ui.spacing_mut().item...
                for (page, icon, label) in [ // 遍历循环
                    (Page::Connect, icons::Icon::Link, "连接远程"), // 执行语句
                    (Page::Settings, icons::Icon::Sliders, "设置"), // 执行语句
                    (Page::Help, icons::Icon::Info, "帮助"), // 执行语句
                ] { // 执行语句
                    if widgets::nav_tab(ui, icon, label, self.page == page).clicked() { // 条件判断
                        self.page = page; // 赋值 self.page
                    } // 结束代码块
                } // 结束代码块
            }); // 结束代码块
            ui.add_space(6.0); // 执行语句
            if !compact { // 条件判断
                if widgets::skin_selector(ui, &mut self.settings.ui_skin, true) { // 条件判断
                    self.schedule_save(); // 调用 schedule_save
                } // 结束代码块
            } // 结束代码块
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                if !compact { // 条件判断
                    security_badge(ui); // 调用 security_badge
                } // 结束代码块
            }); // 结束代码块
        }); // 结束代码块
        ui.painter().line_segment( // 执行语句
            [ // 开始代码块
                egui::pos2(bar_rect.left(), bar_rect.bottom() - 0.5), // 字段/参数 egui
                egui::pos2(bar_rect.right(), bar_rect.bottom() - 0.5), // 字段/参数 egui
            ], // 结束代码块
            Stroke::new( // 执行语句
                1.0_f32, // 执行语句
                if self.settings.ui_skin == UiSkin::FrostGlass { // 条件判断
                    Color32::from_rgba_unmultiplied( // 执行语句
                        theme::accent().r(), // 字段/参数 theme
                        theme::accent().g(), // 字段/参数 theme
                        theme::accent().b(), // 字段/参数 theme
                        54, // 执行语句
                    ) // 结束代码块
                } else { // 否则分支
                    Color32::from_rgba_unmultiplied(210, 236, 255, 20) // 执行语句
                }, // 结束代码块
            ), // 结束代码块
        ); // 执行语句
    } // 结束代码块

    #[allow(dead_code)] // 忽略指定编译警告
    fn connect_page_legacy(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) { // 定义函数 connect_page_legacy
        if self.status.is_live() { // 条件判断
            self.remote_session_page(ui, ctx); // 调用 remote_session_page
            return; // 返回结果
        } // 结束代码块
        ui.add_space(12.0); // 执行语句
        ui.horizontal(|ui| { // 执行语句
            ui.vertical(|ui| { // 执行语句
                ui.label(RichText::new("连接远程设备").size(28.0).strong()); // 执行语句
                ui.add_space(4.0); // 执行语句
                ui.label( // 执行语句
                    RichText::new("输入对方屏幕上的会话码与密码，建立加密直连。") // 执行语句
                        .size(13.0) // 调用方法 size
                        .color(theme::text_mid()), // 调用方法 color
                ); // 执行语句
            }); // 结束代码块
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                ui.label( // 执行语句
                    RichText::new("Noise XX · ChaCha20-Poly1305") // 执行语句
                        .size(11.0) // 调用方法 size
                        .color(theme::success()), // 调用方法 color
                ); // 执行语句
            }); // 结束代码块
        }); // 结束代码块
        ui.add_space(22.0); // 执行语句
        ui.columns(2, |columns| { // 执行语句
            Frame::new() // 执行语句
                .fill(theme::panel()) // 调用方法 fill
                .stroke(Stroke::new(1.0_f32, theme::border())) // 调用方法 stroke
                .corner_radius(16) // 调用方法 corner_radius
                .inner_margin(24) // 调用方法 inner_margin
                .show(&mut columns[0], |ui| { // 调用方法 show
                    ui.label(RichText::new("会话码").size(12.0).color(theme::text_mid())); // 执行语句
                    ui.add_space(6.0); // 执行语句
                    ui.add( // 执行语句
                        egui::TextEdit::singleline(&mut self.code_input) // 字段/参数 egui
                            .hint_text("123456789") // 调用方法 hint_text
                            .font(FontId::monospace(23.0)) // 调用方法 font
                            .desired_width(f32::INFINITY), // 调用方法 desired_width
                    ); // 执行语句
                    ui.add_space(16.0); // 执行语句
                    ui.horizontal(|ui| { // 执行语句
                        ui.label(RichText::new("密码").size(12.0).color(theme::text_mid())); // 执行语句
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                            let label = if self.show_password { "隐藏" } else { "显示" }; // 绑定变量 label
                            if ui.small_button(label).clicked() { // 条件判断
                                self.show_password = !self.show_password; // 赋值 self.show_password
                            } // 结束代码块
                        }); // 结束代码块
                    }); // 结束代码块
                    ui.add_space(6.0); // 执行语句
                    ui.add( // 执行语句
                        egui::TextEdit::singleline(&mut self.password_input) // 字段/参数 egui
                            .hint_text("可留空（无密码）或输入对方密码") // 调用方法 hint_text
                            .password(!self.show_password) // 调用方法 password
                            .font(FontId::monospace(18.0)) // 调用方法 font
                            .desired_width(f32::INFINITY), // 调用方法 desired_width
                    ); // 执行语句
                    ui.add_space(20.0); // 执行语句
                    let button = egui::Button::new( // 绑定变量 button
                        RichText::new("连接").size(15.0).strong().color(Color32::WHITE), // 执行语句
                    ) // 结束代码块
                    .fill(theme::accent()) // 调用方法 fill
                    .corner_radius(10) // 调用方法 corner_radius
                    .min_size(Vec2::new(column_width(ui), 44.0)); // 调用方法 min_size
                    if ui.add(button).clicked() { // 条件判断
                        self.connect(); // 调用 connect
                    } // 结束代码块
                    if let Some(error) = &self.connect_error { // 模式匹配条件分支
                        ui.add_space(8.0); // 执行语句
                        ui.colored_label(theme::danger(), error); // 执行语句
                    } // 结束代码块
                    ui.add_space(10.0); // 执行语句
                    ui.label( // 执行语句
                        RichText::new("密码只用于本地派生密钥，绝不会发送到中继。") // 执行语句
                            .size(11.0) // 调用方法 size
                            .color(theme::text_mid()), // 调用方法 color
                    ); // 执行语句
                }); // 结束代码块
            let right = &mut columns[1]; // 绑定变量 right
            Frame::new() // 执行语句
                .fill(theme::panel()) // 调用方法 fill
                .stroke(Stroke::new(1.0_f32, theme::border())) // 调用方法 stroke
                .corner_radius(16) // 调用方法 corner_radius
                .inner_margin(22) // 调用方法 inner_margin
                .show(right, |ui| { // 调用方法 show
                    ui.label(RichText::new("连接状态").size(12.0).color(theme::text_mid())); // 执行语句
                    ui.add_space(10.0); // 执行语句
                    let (color, detail) = self.status_panel(); // 解构绑定变量
                    ui.horizontal(|ui| { // 执行语句
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover()); // 解构绑定变量
                        ui.painter().circle_filled(dot.center(), 5.0, color); // 执行语句
                        ui.label(RichText::new(self.status.label()).size(15.0).strong()); // 执行语句
                    }); // 结束代码块
                    ui.add_space(8.0); // 执行语句
                    ui.label(RichText::new(detail).size(12.0).color(theme::text_mid())); // 执行语句
                    ui.add_space(18.0); // 执行语句
                    for (label, value) in [ // 遍历循环
                        ("中继", self.settings.relay_url.clone()), // 执行语句
                        ("画质", "原画 · 原始分辨率".to_string()), // 执行语句
                        ("帧率", format!("目标 {} fps", self.settings.target_fps)), // 执行语句
                    ] { // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            ui.label(RichText::new(label).size(11.0).color(theme::text_mid())); // 执行语句
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                                ui.label(RichText::new(value).size(11.0)); // 执行语句
                            }); // 结束代码块
                        }); // 结束代码块
                        ui.add_space(3.0); // 执行语句
                    } // 结束代码块
                    ui.add_space(12.0); // 执行语句
                    ui.separator(); // 执行语句
                    ui.add_space(10.0); // 执行语句
                    ui.label( // 执行语句
                        RichText::new("连接建立后，鼠标与键盘将直接控制远端。按 Ctrl+Alt+Shift+Q 可快速断开。") // 执行语句
                            .size(11.0) // 调用方法 size
                            .color(theme::text_mid()), // 调用方法 color
                    ); // 执行语句
                }); // 结束代码块
            let _ = columns; // 绑定变量 _
        }); // 结束代码块
        ui.add_space(18.0); // 执行语句
        self.notice_list(ui); // 调用 notice_list
    } // 结束代码块

    fn status_panel(&self) -> (Color32, String) { // 定义函数 status_panel
        match &self.status { // 模式匹配分支
            ControllerStatus::Connecting => { // 匹配分支处理
                (theme::warning(), "正在通过 WebSocket 连接中继".into()) // 执行语句
            } // 结束代码块
            ControllerStatus::WaitingPeer => (theme::warning(), "被控端尚未加入房间".into()), // 匹配分支处理
            ControllerStatus::Authenticating => { // 匹配分支处理
                (theme::warning(), "正在进行 Noise 握手与密码校验".into()) // 执行语句
            } // 结束代码块
            ControllerStatus::Connected { .. } => (theme::success(), "端到端加密已建立".into()), // 匹配分支处理
            ControllerStatus::Reconnecting { attempt, .. } => { // 匹配分支处理
                (theme::warning(), format!("第 {attempt} 次自动重连")) // 执行语句
            } // 结束代码块
            ControllerStatus::AuthFailed(reason) => (theme::danger(), reason.clone()), // 匹配分支处理
            ControllerStatus::Stopped(reason) => ( // 匹配分支处理
                theme::text_mid(), // 字段/参数 theme
                if reason == "尚未连接" { // 条件判断
                    "输入会话码与密码，建立加密直连。".into() // 执行语句
                } else { // 否则分支
                    reason.clone() // 执行语句
                }, // 结束代码块
            ), // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn poll_relay_test(&mut self) { // 定义函数 poll_relay_test
        if let Some(rx) = &mut self.relay_test_rx { // 模式匹配条件分支
            if let Ok(result) = rx.try_recv() { // 模式匹配条件分支
                self.relay_setup_testing = false; // 赋值 self.relay_setup_testing
                match result { // 模式匹配分支
                    Ok(()) => { // 返回成功结果
                        self.settings.relay_url = self // 赋值 self.settings.relay_url
                            .backend // 调用方法 backend
                            .relay_host(&self.relay_setup_url) // 调用方法 relay_host
                            .unwrap_or_else(|_| self.relay_setup_url.trim().to_string()); // 调用方法 unwrap_or_else
                        self.settings.normalize_relay_host(); // 执行语句
                        self.settings.save(); // 执行语句
                        self.relay_setup_needed = false; // 赋值 self.relay_setup_needed
                        self.relay_setup_error = None; // 赋值 self.relay_setup_error
                        self.restart_relay_health(); // 调用 restart_relay_health
                        #[cfg(not(target_os = "android"))] // 条件编译属性
                        self.start_host(); // 调用 start_host
                    } // 结束代码块
                    Err(err) => { // 返回错误结果
                        self.relay_setup_error = Some(err); // 赋值 self.relay_setup_error
                    } // 结束代码块
                } // 结束代码块
                self.relay_test_rx = None; // 赋值 self.relay_test_rx
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn start_relay_test(&mut self) { // 定义函数 start_relay_test
        let url = self.relay_setup_url.trim().to_string(); // 绑定变量 url
        if url.is_empty() { // 条件判断
            self.relay_setup_error = Some("请输入中继服务器 IP".into()); // 赋值 self.relay_setup_error
            return; // 返回结果
        } // 结束代码块
        self.relay_setup_testing = true; // 赋值 self.relay_setup_testing
        self.relay_setup_error = None; // 赋值 self.relay_setup_error
        self.relay_test_rx = Some(self.backend.test_relay(url)); // 赋值 self.relay_test_rx
    } // 结束代码块

    fn start_relay_health_check(&mut self) { // 定义函数 start_relay_health_check
        if self.relay_health_rx.is_some() { // 条件判断
            return; // 已在检查中
        } // 结束代码块
        let url = self.settings.relay_url.trim().to_string(); // 绑定变量 url
        if url.is_empty() { // 条件判断
            self.relay_status = RelayStatus::NotConfigured; // 赋值 self.relay_status
            return; // 返回结果
        } // 结束代码块
        self.relay_status = RelayStatus::Checking; // 赋值 self.relay_status
        self.relay_health_rx = Some(self.backend.test_relay(url)); // 赋值 self.relay_health_rx
    } // 结束代码块

    fn poll_relay_health(&mut self) { // 定义函数 poll_relay_health
        if let Some(rx) = &mut self.relay_health_rx { // 模式匹配条件分支
            match rx.try_recv() { // 模式匹配分支
                Ok(result) => { // 返回成功结果
                    self.relay_health_rx = None; // 赋值 self.relay_health_rx
                    match result { // 模式匹配分支
                        Ok(()) => { // 返回成功结果
                            self.relay_health_attempt = 0; // 赋值 self.relay_health_att...
                            self.relay_status = RelayStatus::Connected; // 赋值 self.relay_status
                            // 安排 60 秒后进行下一次周期性检查
                            self.relay_health_retry_at = // 赋值 self.relay_health_ret...
                                Some(Instant::now() + Duration::from_secs(60)); // 构造有值选项
                        } // 结束代码块
                        Err(reason) => { // 返回错误结果
                            self.relay_health_attempt += 1; // 执行语句
                            self.relay_status = RelayStatus::Disconnected(reason); // 赋值 self.relay_status
                            let delay = Duration::from_secs( // 绑定变量 delay
                                2u64.saturating_pow(self.relay_health_attempt.min(4)), // 执行语句
                            ) // 结束代码块
                            .min(Duration::from_secs(30)); // 调用方法 min
                            self.relay_health_retry_at = Some(Instant::now() + delay); // 赋值 self.relay_health_ret...
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
                Err(std::sync::mpsc::TryRecvError::Disconnected) => { // 返回错误结果
                    // 任务发生 panic 或被丢弃，视为失败
                    self.relay_health_rx = None; // 赋值 self.relay_health_rx
                    self.relay_health_attempt += 1; // 执行语句
                    self.relay_status = RelayStatus::Disconnected("中继检测任务异常".into()); // 赋值 self.relay_status
                    let delay = // 绑定变量 delay
                        Duration::from_secs(2u64.saturating_pow(self.relay_health_attempt.min(4))) // 执行语句
                            .min(Duration::from_secs(30)); // 调用方法 min
                    self.relay_health_retry_at = Some(Instant::now() + delay); // 赋值 self.relay_health_ret...
                } // 结束代码块
                Err(std::sync::mpsc::TryRecvError::Empty) => { // 返回错误结果
                    // 仍在等待结果
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        // 若已到时间且当前未在检查中，则发起一次检查
        if self.relay_health_rx.is_none() && !self.settings.relay_url.trim().is_empty() { // 条件判断
            let should_check = match self.relay_health_retry_at { // 绑定变量 should_check
                Some(retry_at) => Instant::now() >= retry_at, // 构造有值选项
                None => { // 匹配分支处理
                    self.relay_health_attempt = 0; // 赋值 self.relay_health_att...
                    true // 布尔常量值
                } // 结束代码块
            }; // 结束代码块
            if should_check { // 条件判断
                self.start_relay_health_check(); // 调用 start_relay_health_check
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn restart_relay_health(&mut self) { // 定义函数 restart_relay_health
        self.relay_health_rx = None; // 赋值 self.relay_health_rx
        self.relay_health_retry_at = None; // 赋值 self.relay_health_ret...
        self.relay_health_attempt = 0; // 赋值 self.relay_health_att...
        self.relay_status = RelayStatus::NotConfigured; // 赋值 self.relay_status
        if !self.settings.relay_url.trim().is_empty() { // 条件判断
            self.start_relay_health_check(); // 调用 start_relay_health_check
        } // 结束代码块
    } // 结束代码块

    fn show_relay_setup_dialog(&mut self, ctx: &egui::Context) { // 定义函数 show_relay_setup_dialog
        // 首次运行阻塞门控：在中继握手成功前隐藏其余界面。将卡片在视口中居中，
        // 并按可用空间计算尺寸以适配任意窗口大小。
        let card_width = (ctx.screen_rect().width() - 48.0).clamp(260.0, 520.0); // 绑定变量 card_width
        let card_height = (ctx.screen_rect().height() - 64.0).clamp(340.0, 380.0); // 绑定变量 card_height
        let title_size = if card_width < 380.0 { 22.0 } else { 28.0 }; // 绑定变量 title_size

        egui::CentralPanel::default() // 字段/参数 egui
            .frame( // 调用方法 frame
                Frame::new() // 执行语句
                    .fill(Color32::TRANSPARENT) // 调用方法 fill
                    .inner_margin(Margin::same(0)), // 调用方法 inner_margin
            ) // 结束代码块
            .show(ctx, |ui| { // 调用方法 show
                let center = ui.max_rect().center(); // 绑定变量 center
                let card_rect = Rect::from_center_size(center, Vec2::new(card_width, card_height)); // 绑定变量 card_rect
                ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| { // 执行语句
                    // 允许卡片阴影延伸至卡片矩形之外。
                    ui.set_clip_rect(ui.ctx().screen_rect()); // 执行语句
                    glass::panel(ui, false, |ui| { // 字段/参数 glass
                        ui.set_min_height(ui.available_height()); // 执行语句
                        ui.vertical_centered(|ui| { // 执行语句
                            ui.label( // 执行语句
                                RichText::new("欢迎使用 Aurora Desk") // 执行语句
                                    .size(title_size) // 调用方法 size
                                    .strong() // 调用方法 strong
                                    .color(theme::text_hi()), // 调用方法 color
                            ); // 执行语句
                            ui.add_space(4.0); // 执行语句
                            ui.label( // 执行语句
                                RichText::new("端到端加密远程桌面 · 请先连接中继服务器") // 执行语句
                                    .size(12.0) // 调用方法 size
                                    .color(theme::text_low()), // 调用方法 color
                            ); // 执行语句
                        }); // 结束代码块
                        ui.add_space(16.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            icons::icon(ui, icons::Icon::Globe, 14.0, theme::accent()); // 字段/参数 icons
                            ui.label(RichText::new("中继服务器 IP").size(14.0).strong()); // 执行语句
                        }); // 结束代码块
                        ui.add_space(6.0); // 执行语句
                        widgets::divider(ui); // 字段/参数 widgets
                        ui.add_space(10.0); // 执行语句
                        ui.label( // 执行语句
                            RichText::new( // 执行语句
                                "只填中继服务器 IP，端口自动使用 8765（与服务端默认一致）。\n\
                                 例如: 192.168.1.10", // 执行语句
                            ) // 结束代码块
                            .size(10.5) // 调用方法 size
                            .color(theme::text_low()), // 调用方法 color
                        ); // 执行语句
                        ui.add_space(10.0); // 执行语句
                        widgets::text_input( // 字段/参数 widgets
                            ui, // 传入或列举 ui
                            &mut self.relay_setup_url, // 执行语句
                            "192.168.1.10", // 执行语句
                            ui.available_width(), // 执行语句
                            FontId::monospace(14.0), // 执行语句
                            false, // 布尔常量值
                        ); // 执行语句
                        ui.add_space(14.0); // 执行语句

                        let can_connect = // 绑定变量 can_connect
                            !self.relay_setup_testing && !self.relay_setup_url.trim().is_empty(); // 执行语句
                        let label = if self.relay_setup_testing { // 绑定变量 label
                            "正在连接…" // 执行语句
                        } else { // 否则分支
                            "连接" // 执行语句
                        }; // 结束代码块
                        let enter_pressed = ui.input(|input| input.key_pressed(egui::Key::Enter)); // 绑定变量 enter_pressed
                        let clicked = // 绑定变量 clicked
                            widgets::primary_button(ui, label, 0.0, 44.0, can_connect).clicked(); // 字段/参数 widgets
                        if clicked || (enter_pressed && can_connect) { // 条件判断
                            self.start_relay_test(); // 调用 start_relay_test
                        } // 结束代码块

                        if self.relay_setup_testing { // 条件判断
                            ui.add_space(8.0); // 执行语句
                            ui.horizontal(|ui| { // 执行语句
                                ui.add(egui::Spinner::new().size(16.0)); // 执行语句
                                ui.label( // 执行语句
                                    RichText::new("正在连接中继服务器…") // 执行语句
                                        .size(11.0) // 调用方法 size
                                        .color(theme::text_low()), // 调用方法 color
                                ); // 执行语句
                            }); // 结束代码块
                        } // 结束代码块

                        if let Some(error) = &self.relay_setup_error { // 模式匹配条件分支
                            ui.add_space(8.0); // 执行语句
                            ui.label(RichText::new(error).size(11.0).color(theme::danger())); // 执行语句
                        } // 结束代码块

                        // 将提示信息固定在居中卡片的底部边缘。
                        let footer_gap = ui.available_height() - 16.0; // 绑定变量 footer_gap
                        if footer_gap > 0.0 { // 条件判断
                            ui.add_space(footer_gap); // 执行语句
                        } // 结束代码块
                        ui.vertical_centered(|ui| { // 执行语句
                            ui.label( // 执行语句
                                RichText::new("连接成功后才能开始使用客户端") // 执行语句
                                    .size(10.5) // 调用方法 size
                                    .color(theme::text_low()), // 调用方法 color
                            ); // 执行语句
                        }); // 结束代码块
                    }); // 结束代码块
                }); // 结束代码块
            }); // 结束代码块
    } // 结束代码块

    fn derive_p2p(&self) -> Option<String> { // 定义函数 derive_p2p
        let relay = self.settings.relay_url.trim(); // 绑定变量 relay
        if relay.is_empty() { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        let ws_url = self.backend.websocket_url(relay).ok()?; // 绑定变量 ws_url
        let stripped = ws_url // 绑定变量 stripped
            .trim_start_matches("wss://") // 调用方法 trim_start_matches
            .trim_start_matches("ws://") // 调用方法 trim_start_matches
            .trim_end_matches("/ws") // 调用方法 trim_end_matches
            .trim_end_matches('/'); // 调用方法 trim_end_matches
        if stripped.is_empty() { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        if stripped.contains(':') { // 条件判断
            Some(stripped.to_string()) // 构造有值选项
        } else { // 否则分支
            Some(format!("{stripped}:{}", aurora_proto::proto::DEFAULT_PORT)) // 构造有值选项
        } // 结束代码块
    } // 结束代码块

    fn notice_list(&mut self, ui: &mut egui::Ui) { // 定义函数 notice_list
        self.notices // 执行语句
            .retain(|notice| notice.at.elapsed() < Duration::from_secs(12)); // 调用方法 retain
        for notice in &self.notices { // 遍历循环
            Frame::new() // 执行语句
                .fill(theme::card()) // 调用方法 fill
                .stroke(Stroke::new(1.0_f32, theme::border())) // 调用方法 stroke
                .corner_radius(8) // 调用方法 corner_radius
                .inner_margin(Margin::symmetric(12, 8)) // 调用方法 inner_margin
                .show(ui, |ui| { // 调用方法 show
                    ui.label(RichText::new(&notice.text).size(12.0).color(notice.color)); // 执行语句
                }); // 结束代码块
            ui.add_space(5.0); // 执行语句
        } // 结束代码块
    } // 结束代码块

    fn connect_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) { // 定义函数 connect_page
        if self.status.is_live() { // 条件判断
            self.remote_session_page(ui, ctx); // 调用 remote_session_page
            return; // 返回结果
        } // 结束代码块
        // 常规窗口使用一屏可见、四周留白的双栏布局；窄窗口/小屏退回
        // 单栏纵向布局（内容较多时允许整体滚动）。
        #[cfg(not(target_os = "android"))] // 条件编译属性
        { // 开始代码块
            if ui.available_width() >= 940.0 && ui.available_height() >= 580.0 { // 条件判断
                self.connect_page_wide(ui); // 调用 connect_page_wide
                return; // 返回结果
            } // 结束代码块
        } // 结束代码块
        self.connect_page_column(ui); // 调用 connect_page_column
    } // 结束代码块

    /// 窄窗口回退布局。卡片内容与双栏版 `connect_page_wide` 需要同步维护。
    fn connect_page_column(&mut self, ui: &mut egui::Ui) { // 定义函数 connect_page_column
        ui.add_space(2.0); // 执行语句
        widgets::section_label(ui, "SECURE ACCESS · 安全接入"); // 字段/参数 widgets
        ui.add_space(6.0); // 执行语句
        ui.horizontal(|ui| { // 执行语句
            ui.vertical(|ui| { // 执行语句
                ui.label( // 执行语句
                    RichText::new("连接远程设备") // 执行语句
                        .size(30.0) // 调用方法 size
                        .strong() // 调用方法 strong
                        .color(theme::text_hi()), // 调用方法 color
                ); // 执行语句
                ui.add_space(2.0); // 执行语句
                ui.label( // 执行语句
                    RichText::new("输入对方屏幕上的会话码与密码，建立端到端加密直连。") // 执行语句
                        .size(13.0) // 调用方法 size
                        .color(theme::text_low()), // 调用方法 color
                ); // 执行语句
            }); // 结束代码块
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                security_badge(ui); // 调用 security_badge
            }); // 结束代码块
        }); // 结束代码块
        ui.add_space(18.0); // 执行语句

        let busy = matches!( // 绑定变量 busy
            self.status, // 执行语句
            ControllerStatus::Connecting // 执行语句
                | ControllerStatus::WaitingPeer // 执行语句
                | ControllerStatus::Authenticating // 执行语句
                | ControllerStatus::Reconnecting { .. } // 执行语句
        ); // 执行语句
        ui.horizontal_top(|ui| { // 执行语句
            ui.allocate_ui_with_layout( // 执行语句
                Vec2::new(ui.available_width(), 0.0), // 执行语句
                Layout::top_down(Align::Min), // 执行语句
                |ui| { // 执行语句
                    ui.set_width(ui.available_width()); // 执行语句
                    glass::panel(ui, false, |ui| { // 字段/参数 glass
                        ui.set_min_height(338.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            widgets::step_badge(ui, "01"); // 字段/参数 widgets
                            ui.add_space(2.0); // 执行语句
                            ui.vertical(|ui| { // 执行语句
                                ui.label(RichText::new("会话接入").size(15.0).strong()); // 执行语句
                                ui.label( // 执行语句
                                    RichText::new("会话码由被控端生成，密码不经过中继") // 执行语句
                                        .size(10.5) // 调用方法 size
                                        .color(theme::text_low()), // 调用方法 color
                                ); // 执行语句
                            }); // 结束代码块
                        }); // 结束代码块
                        ui.add_space(18.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            ui.label(RichText::new("会话码").size(11.5).color(theme::text_mid())); // 执行语句
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                                ui.label( // 执行语句
                                    RichText::new("会话码 + 密码可直接粘贴 · Ctrl+V") // 执行语句
                                        .size(8.5) // 调用方法 size
                                        .color(theme::text_disabled()), // 调用方法 color
                                ); // 执行语句
                            }); // 结束代码块
                        }); // 结束代码块
                        ui.add_space(5.0); // 执行语句
                        let input_width = ui.available_width(); // 绑定变量 input_width
                        let code_response = widgets::text_input( // 绑定变量 code_response
                            ui, // 传入或列举 ui
                            &mut self.code_input, // 执行语句
                            "123456789", // 执行语句
                            input_width, // 传入或列举 input_width
                            FontId::monospace(21.0), // 执行语句
                            false, // 布尔常量值
                        ); // 执行语句
                        if code_response.changed() // 条件判断
                            && ui.input(|input| { // 执行语句
                                input // 执行语句
                                    .events // 调用方法 events
                                    .iter() // 调用方法 iter
                                    .any(|event| matches!(event, egui::Event::Paste(_))) // 调用方法 any
                            }) // 结束代码块
                        { // 开始代码块
                            if let Some((code, password)) = parse_share_pair(&self.code_input) { // 模式匹配条件分支
                                replace_secret(&mut self.password_input, password); // 调用 replace_secret
                                self.code_input = code; // 赋值 self.code_input
                                self.connect_error = None; // 赋值 self.connect_error
                                self.push_notice("已自动识别会话码与密码".into(), theme::success()); // 调用 push_notice
                            } // 结束代码块
                        } // 结束代码块
                        ui.add_space(13.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            ui.label(RichText::new("密码").size(11.5).color(theme::text_mid())); // 执行语句
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                                if ui // 条件判断
                                    .add( // 调用方法 add
                                        egui::Button::new( // 字段/参数 egui
                                            RichText::new(if self.show_password { // 执行语句
                                                "隐藏" // 执行语句
                                            } else { // 否则分支
                                                "显示" // 执行语句
                                            }) // 结束代码块
                                            .size(9.5) // 调用方法 size
                                            .color(theme::text_low()), // 调用方法 color
                                        ) // 结束代码块
                                        .frame(false), // 调用方法 frame
                                    ) // 结束代码块
                                    .clicked() // 调用方法 clicked
                                { // 开始代码块
                                    self.show_password = !self.show_password; // 赋值 self.show_password
                                } // 结束代码块
                                icons::icon(ui, icons::Icon::Eye, 13.0, theme::text_low()); // 字段/参数 icons
                            }); // 结束代码块
                        }); // 结束代码块
                        ui.add_space(5.0); // 执行语句
                        widgets::text_input( // 字段/参数 widgets
                            ui, // 传入或列举 ui
                            &mut self.password_input, // 执行语句
                            "可留空（无密码）或输入对方密码", // 执行语句
                            input_width, // 传入或列举 input_width
                            FontId::monospace(17.0), // 执行语句
                            !self.show_password, // 执行语句
                        ); // 执行语句
                        ui.add_space(18.0); // 执行语句
                        let can_connect = !busy; // 绑定变量 can_connect
                        let label = if busy { // 绑定变量 label
                            "正在建立安全连接…" // 执行语句
                        } else { // 否则分支
                            "建立安全连接" // 执行语句
                        }; // 结束代码块
                        let enter_pressed = ui.input(|input| input.key_pressed(egui::Key::Enter)); // 绑定变量 enter_pressed
                        if widgets::primary_button(ui, label, 0.0, 46.0, can_connect).clicked() // 条件判断
                            || (enter_pressed && can_connect) // 执行语句
                        { // 开始代码块
                            self.connect(); // 调用 connect
                        } // 结束代码块
                        if let Some(error) = &self.connect_error { // 模式匹配条件分支
                            ui.add_space(7.0); // 执行语句
                            ui.label(RichText::new(error).size(11.0).color(theme::danger())); // 执行语句
                        } // 结束代码块
                        if busy { // 条件判断
                            ui.add_space(7.0); // 执行语句
                            if widgets::danger_button(ui, "退出连接", ui.available_width(), 36.0) // 条件判断
                                .clicked() // 调用方法 clicked
                            { // 开始代码块
                                self.disconnect(); // 调用 disconnect
                            } // 结束代码块
                        } // 结束代码块
                        ui.add_space(11.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            icons::icon(ui, icons::Icon::Lock, 12.0, theme::success()); // 字段/参数 icons
                            ui.label( // 执行语句
                                RichText::new("密码仅用于本地密钥派生，不会发送到中继。") // 执行语句
                                    .size(10.0) // 调用方法 size
                                    .color(theme::text_low()), // 调用方法 color
                            ); // 执行语句
                        }); // 结束代码块
                        ui.add_space(8.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            for (index, text) in // 遍历循环
                                ["端到端加密", "P2P 优先", "多显示器"].iter().enumerate() // 执行语句
                            { // 开始代码块
                                if index > 0 { // 条件判断
                                    ui.label( // 执行语句
                                        RichText::new("·").size(9.0).color(theme::text_disabled()), // 执行语句
                                    ); // 执行语句
                                } // 结束代码块
                                ui.label( // 执行语句
                                    RichText::new(*text).size(9.0).color(theme::text_disabled()), // 执行语句
                                ); // 执行语句
                            } // 结束代码块
                        }); // 结束代码块
                    }); // 结束代码块
                }, // 结束代码块
            ); // 执行语句
        }); // 结束代码块
        ui.add_space(14.0); // 执行语句
        let chip_gap = 12.0; // 绑定变量 chip_gap
        let chip_width = ((ui.available_width() - chip_gap * 2.0) / 3.0).max(120.0); // 绑定变量 chip_width
        ui.horizontal(|ui| { // 执行语句
            ui.spacing_mut().item_spacing.x = chip_gap; // 赋值 ui.spacing_mut().item...
            widgets::capability_chip( // 字段/参数 widgets
                ui, // 传入或列举 ui
                icons::Icon::Lock, // 字段/参数 icons
                "端到端私密通道", // 执行语句
                "Noise XX · ChaCha20-Poly1305", // 执行语句
                chip_width, // 传入或列举 chip_width
            ); // 执行语句
            widgets::capability_chip( // 字段/参数 widgets
                ui, // 传入或列举 ui
                icons::Icon::Network, // 字段/参数 icons
                "直连优先", // 执行语句
                "P2P 可用时自动绕过中继", // 执行语句
                chip_width, // 传入或列举 chip_width
            ); // 执行语句
            widgets::capability_chip( // 字段/参数 widgets
                ui, // 传入或列举 ui
                icons::Icon::Spark, // 字段/参数 icons
                match self.settings.ui_skin { // 模式匹配分支
                    UiSkin::StarMist => "星雾玻璃界面", // 匹配分支处理
                    UiSkin::FrostGlass => "霜镜科技界面", // 匹配分支处理
                }, // 结束代码块
                match self.settings.ui_skin { // 模式匹配分支
                    UiSkin::StarMist => "可切换云母与纯色回退", // 匹配分支处理
                    UiSkin::FrostGlass => "透明磨砂 · 精密网格 · 可切回星雾", // 匹配分支处理
                }, // 结束代码块
                chip_width, // 传入或列举 chip_width
            ); // 执行语句
        }); // 结束代码块
        if !self.notices.is_empty() { // 条件判断
            ui.add_space(10.0); // 执行语句
            self.notice_list(ui); // 调用 notice_list
        } // 结束代码块

        // ── 本机共享（被控端） ──
        #[cfg(not(target_os = "android"))] // 条件编译属性
        { // 开始代码块
            ui.add_space(28.0); // 执行语句
            widgets::section_label(ui, "HOST SESSION · 本机共享"); // 字段/参数 widgets
            ui.add_space(6.0); // 执行语句
            ui.horizontal(|ui| { // 执行语句
                ui.vertical(|ui| { // 执行语句
                    ui.label( // 执行语句
                        RichText::new("共享本机屏幕") // 执行语句
                            .size(30.0) // 调用方法 size
                            .strong() // 调用方法 strong
                            .color(theme::text_hi()), // 调用方法 color
                    ); // 执行语句
                    ui.add_space(2.0); // 执行语句
                    ui.label( // 执行语句
                        RichText::new("Aurora Desk 启动后始终处于被控状态，关闭程序才会停止共享。") // 执行语句
                            .size(13.0) // 调用方法 size
                            .color(theme::text_low()), // 调用方法 color
                    ); // 执行语句
                }); // 结束代码块
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                    let (color, text) = { // 解构绑定变量
                        let connected = // 绑定变量 connected
                            matches!(self.host_status, Some(HostStatus::Connected { .. })); // 执行语句
                        if connected { // 条件判断
                            (theme::success(), "正在被控") // 执行语句
                        } else { // 否则分支
                            (theme::success(), "被控端运行中") // 执行语句
                        } // 结束代码块
                    }; // 结束代码块
                    widgets::pill(ui, text, color, true); // 字段/参数 widgets
                }); // 结束代码块
            }); // 结束代码块
            ui.add_space(18.0); // 执行语句

            ui.horizontal_top(|ui| { // 执行语句
                ui.allocate_ui_with_layout( // 执行语句
                    Vec2::new(ui.available_width(), 0.0), // 执行语句
                    Layout::top_down(Align::Min), // 执行语句
                    |ui| { // 执行语句
                        ui.set_width(ui.available_width()); // 执行语句
                        glass::panel(ui, false, |ui| { // 字段/参数 glass
                            ui.set_min_height(392.0); // 执行语句
                            ui.horizontal(|ui| { // 执行语句
                                widgets::step_badge(ui, "02"); // 字段/参数 widgets
                                ui.add_space(2.0); // 执行语句
                                ui.vertical(|ui| { // 执行语句
                                    ui.label(RichText::new("本次会话").size(15.0).strong()); // 执行语句
                                    let share_subtitle = if self.settings.keep_share_session { // 绑定变量 share_subtitle
                                        "会话码和密码长期保存，重新打开保持不变" // 执行语句
                                    } else { // 否则分支
                                        "会话码和密码只对本次共享有效" // 执行语句
                                    }; // 结束代码块
                                    ui.label( // 执行语句
                                        RichText::new(share_subtitle) // 执行语句
                                            .size(10.5) // 调用方法 size
                                            .color(theme::text_low()), // 调用方法 color
                                    ); // 执行语句
                                }); // 结束代码块
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                                    let (color, text) = { // 解构绑定变量
                                        let connected = matches!( // 绑定变量 connected
                                            self.host_status, // 执行语句
                                            Some(HostStatus::Connected { .. }) // 构造有值选项
                                        ); // 执行语句
                                        if connected { // 条件判断
                                            (theme::success(), "正在被控") // 执行语句
                                        } else { // 否则分支
                                            (theme::success(), "被控端运行中") // 执行语句
                                        } // 结束代码块
                                    }; // 结束代码块
                                    widgets::pill(ui, text, color, true); // 字段/参数 widgets
                                }); // 结束代码块
                            }); // 结束代码块
                            ui.add_space(18.0); // 执行语句
                            ui.horizontal(|ui| { // 执行语句
                                ui.label( // 执行语句
                                    RichText::new("会话码").size(11.5).color(theme::text_mid()), // 执行语句
                                ); // 执行语句
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                                    if widgets::icon_button(ui, icons::Icon::Copy, 28.0) // 条件判断
                                        .on_hover_text("复制会话码与密码") // 调用方法 on_hover_text
                                        .clicked() // 调用方法 clicked
                                    { // 开始代码块
                                        self.copy_share_pair(ui.ctx()); // 调用 copy_share_pair
                                    } // 结束代码块
                                    ui.label( // 执行语句
                                        RichText::new("SHARE THIS CODE") // 执行语句
                                            .size(8.5) // 调用方法 size
                                            .color(theme::text_disabled()), // 调用方法 color
                                    ); // 执行语句
                                }); // 结束代码块
                            }); // 结束代码块
                            ui.add_space(6.0); // 执行语句
                            let groups = code_groups(&self.share_code); // 绑定变量 groups
                            let code_gap = 10.0; // 绑定变量 code_gap
                            let block_w = ((ui.available_width() - code_gap * 2.0) / 3.0).max(80.0); // 绑定变量 block_w
                            ui.horizontal(|ui| { // 执行语句
                                ui.spacing_mut().item_spacing.x = code_gap; // 赋值 ui.spacing_mut().item...
                                for (index, group) in groups.iter().enumerate() { // 遍历循环
                                    let (rect, response) = ui.allocate_exact_size( // 解构绑定变量
                                        Vec2::new(block_w, 58.0), // 执行语句
                                        Sense::click(), // 执行语句
                                    ); // 执行语句
                                    if response.on_hover_text("点击复制会话码与密码").clicked() // 条件判断
                                    { // 开始代码块
                                        self.copy_share_pair(ui.ctx()); // 调用 copy_share_pair
                                    } // 结束代码块
                                    ui.painter().rect_filled(rect, 12.0, theme::input_fill()); // 执行语句
                                    ui.painter().rect_stroke( // 执行语句
                                        rect, // 传入或列举 rect
                                        12.0, // 执行语句
                                        Stroke::new( // 执行语句
                                            1.0_f32, // 执行语句
                                            Color32::from_rgba_unmultiplied( // 执行语句
                                                theme::success().r(), // 字段/参数 theme
                                                theme::success().g(), // 字段/参数 theme
                                                theme::success().b(), // 字段/参数 theme
                                                55, // 执行语句
                                            ), // 结束代码块
                                        ), // 结束代码块
                                        egui::StrokeKind::Inside, // 字段/参数 egui
                                    ); // 执行语句
                                    ui.painter().text( // 执行语句
                                        rect.center(), // 执行语句
                                        Align2::CENTER_CENTER, // 执行语句
                                        group, // 传入或列举 group
                                        FontId::monospace(21.0), // 执行语句
                                        theme::accent_ice(), // 字段/参数 theme
                                    ); // 执行语句
                                    if index + 1 < groups.len() { // 条件判断
                                        // 间距由控件项间距（item spacing）统一处理
                                    } // 结束代码块
                                } // 结束代码块
                            }); // 结束代码块
                            ui.add_space(13.0); // 执行语句
                            self.share_password_row(ui, true); // 调用 share_password_row
                            ui.add_space(18.0); // 执行语句
                            ui.horizontal(|ui| { // 执行语句
                                let available = ui.available_width(); // 绑定变量 available
                                let button_gap = 2.0; // 绑定变量 button_gap
                                ui.spacing_mut().item_spacing.x = button_gap; // 赋值 ui.spacing_mut().item...
                                let primary_width = (available - button_gap) * 0.62; // 绑定变量 primary_width
                                // 被控端始终运行，显示运行状态
                                let status_label = match &self.host_status { // 绑定变量 status_label
                                    Some(HostStatus::Connected { peer }) => { // 构造有值选项
                                        format!("主控端 {peer} 已连接") // 格式化字符串
                                    } // 结束代码块
                                    Some(HostStatus::Starting) => "被控端启动中…".into(), // 构造有值选项
                                    Some(HostStatus::WaitingPeer { .. }) => { // 构造有值选项
                                        "等待主控端连接…".into() // 执行语句
                                    } // 结束代码块
                                    _ => "被控端运行中".into(), // 匹配分支处理
                                }; // 结束代码块
                                widgets::primary_button( // 字段/参数 widgets
                                    ui, // 传入或列举 ui
                                    &status_label, // 执行语句
                                    primary_width, // 传入或列举 primary_width
                                    42.0, // 执行语句
                                    false, // 布尔常量值
                                ) // 结束代码块
                                .clicked(); // 调用方法 clicked
                                let secondary_width = // 绑定变量 secondary_width
                                    (available - primary_width - button_gap).max(80.0); // 执行语句
                                let can_regenerate = !self.settings.keep_share_session; // 绑定变量 can_regenerate
                                if widgets::secondary_button_enabled( // 条件判断
                                    ui, // 传入或列举 ui
                                    "重新生成", // 执行语句
                                    secondary_width, // 传入或列举 secondary_width
                                    42.0, // 执行语句
                                    can_regenerate, // 传入或列举 can_regenerate
                                ) // 结束代码块
                                .on_hover_text(if can_regenerate { // 调用方法 on_hover_text
                                    "生成一组新的会话码和密码" // 执行语句
                                } else { // 否则分支
                                    "已勾选长期不变，取消勾选后才能重新生成" // 执行语句
                                }) // 结束代码块
                                .clicked() // 调用方法 clicked
                                { // 开始代码块
                                    self.regenerate_share_code(); // 调用 regenerate_share_code
                                } // 结束代码块
                            }); // 结束代码块
                            ui.add_space(14.0); // 执行语句
                            paint_path_visual(ui, self.share_running); // 调用 paint_path_visual
                            ui.add_space(8.0); // 执行语句
                            let keep_hint = if self.settings.keep_share_session { // 绑定变量 keep_hint
                                "已启用长期不变；取消勾选后才能重新生成会话码和密码。" // 执行语句
                            } else { // 否则分支
                                "被控端始终运行。重新生成会话码后，已连接的主控端会被断开。" // 执行语句
                            }; // 结束代码块
                            ui.label( // 执行语句
                                RichText::new(keep_hint) // 执行语句
                                    .size(9.5) // 调用方法 size
                                    .color(theme::text_disabled()), // 调用方法 color
                            ); // 执行语句
                        }); // 结束代码块
                    }, // 结束代码块
                ); // 执行语句
            }); // 结束代码块
            ui.add_space(14.0); // 执行语句
            egui::Frame::new() // 字段/参数 egui
                .fill(Color32::from_rgba_unmultiplied( // 调用方法 fill
                    theme::warning().r(), // 字段/参数 theme
                    theme::warning().g(), // 字段/参数 theme
                    theme::warning().b(), // 字段/参数 theme
                    14, // 执行语句
                )) // 执行语句
                .stroke(Stroke::new( // 调用方法 stroke
                    1.0_f32, // 执行语句
                    Color32::from_rgba_unmultiplied( // 执行语句
                        theme::warning().r(), // 字段/参数 theme
                        theme::warning().g(), // 字段/参数 theme
                        theme::warning().b(), // 字段/参数 theme
                        34, // 执行语句
                    ), // 结束代码块
                )) // 执行语句
                .corner_radius(10) // 调用方法 corner_radius
                .inner_margin(Margin::symmetric(11, 9)) // 调用方法 inner_margin
                .show(ui, |ui| { // 调用方法 show
                    ui.horizontal_top(|ui| { // 执行语句
                        icons::icon(ui, icons::Icon::Info, 13.0, theme::warning()); // 字段/参数 icons
                        ui.add( // 执行语句
                            egui::Label::new( // 字段/参数 egui
                                RichText::new( // 执行语句
                                    "Aurora Desk 启动后始终处于被控状态，主控端可随时连接。任务栏与系统通知可能被对方看到，请先整理桌面。", // 执行语句
                                ) // 结束代码块
                                .size(9.5) // 调用方法 size
                                .color(theme::warning()), // 调用方法 color
                            ) // 结束代码块
                            .wrap(), // 调用方法 wrap
                        ); // 执行语句
                    }); // 结束代码块
                }); // 结束代码块
        } // 结束代码块
    } // 结束代码块

    /// 宽窗口「连接远程」双栏布局：左栏远程接入、右栏本机共享，一屏展示
    /// 且四周留白。内容与 `connect_page_column` 的对应卡片保持同步。
    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn connect_page_wide(&mut self, ui: &mut egui::Ui) { // 定义函数 connect_page_wide
        egui::Frame::new() // 字段/参数 egui
            .inner_margin(egui::Margin { // 调用方法 inner_margin
                left: 18, // 字段/参数 left
                right: 18, // 字段/参数 right
                top: 6, // 字段/参数 top
                bottom: 12, // 字段/参数 bottom
            }) // 结束代码块
            .show(ui, |ui| { // 调用方法 show
                ui.set_width(ui.available_width()); // 执行语句
                Self::connect_page_compact_header(ui); // 执行语句
                ui.add_space(12.0); // 执行语句
                let gap = 18.0; // 绑定变量 gap
                let total = (ui.available_width() - gap).max(0.0); // 绑定变量 total
                let left_w = (total * 0.555).max(430.0); // 绑定变量 left_w
                let right_w = (total - left_w).max(0.0); // 绑定变量 right_w
                ui.horizontal_top(|ui| { // 执行语句
                    ui.allocate_ui_with_layout( // 执行语句
                        Vec2::new(left_w, 452.0), // 执行语句
                        Layout::top_down(Align::Min), // 执行语句
                        |ui| { // 执行语句
                            ui.set_width(left_w); // 执行语句
                            self.connect_card_wide(ui); // 调用 connect_card_wide
                            ui.add_space(12.0); // 执行语句
                            self.connect_capability_chips_wide(ui); // 调用 connect_capability_chips_wide
                        }, // 结束代码块
                    ); // 执行语句
                    ui.add_space(gap); // 执行语句
                    ui.allocate_ui_with_layout( // 执行语句
                        Vec2::new(right_w, 452.0), // 执行语句
                        Layout::top_down(Align::Min), // 执行语句
                        |ui| { // 执行语句
                            ui.set_width(right_w); // 执行语句
                            self.share_card_wide(ui); // 调用 share_card_wide
                            ui.add_space(12.0); // 执行语句
                            Self::share_warning_box(ui); // 执行语句
                        }, // 结束代码块
                    ); // 执行语句
                }); // 结束代码块
                if !self.notices.is_empty() { // 条件判断
                    ui.add_space(10.0); // 执行语句
                    self.notice_list(ui); // 调用 notice_list
                } // 结束代码块
            }); // 结束代码块
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn connect_page_compact_header(ui: &mut egui::Ui) { // 定义函数 connect_page_compact_header
        widgets::section_label(ui, "AURORA ACCESS · 安全接入"); // 字段/参数 widgets
        ui.add_space(6.0); // 执行语句
        ui.horizontal(|ui| { // 执行语句
            ui.vertical(|ui| { // 执行语句
                ui.label( // 执行语句
                    RichText::new("连接远程") // 执行语句
                        .size(24.0) // 调用方法 size
                        .strong() // 调用方法 strong
                        .color(theme::text_hi()), // 调用方法 color
                ); // 执行语句
                ui.add_space(2.0); // 执行语句
                ui.label( // 执行语句
                    RichText::new("输入会话码与密码建立端到端加密直连，本机共享随时待命。") // 执行语句
                        .size(11.5) // 调用方法 size
                        .color(theme::text_low()), // 调用方法 color
                ); // 执行语句
            }); // 结束代码块
        }); // 结束代码块
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn connect_card_wide(&mut self, ui: &mut egui::Ui) { // 定义函数 connect_card_wide
        let busy = matches!( // 绑定变量 busy
            self.status, // 执行语句
            ControllerStatus::Connecting // 执行语句
                | ControllerStatus::WaitingPeer // 执行语句
                | ControllerStatus::Authenticating // 执行语句
                | ControllerStatus::Reconnecting { .. } // 执行语句
        ); // 执行语句
        glass::panel(ui, false, |ui| { // 字段/参数 glass
            ui.set_min_height(320.0); // 执行语句
            ui.horizontal(|ui| { // 执行语句
                widgets::step_badge(ui, "01"); // 字段/参数 widgets
                ui.add_space(2.0); // 执行语句
                ui.vertical(|ui| { // 执行语句
                    ui.label(RichText::new("会话接入").size(15.0).strong()); // 执行语句
                    ui.label( // 执行语句
                        RichText::new("会话码由被控端生成，密码不经过中继") // 执行语句
                            .size(10.5) // 调用方法 size
                            .color(theme::text_low()), // 调用方法 color
                    ); // 执行语句
                }); // 结束代码块
            }); // 结束代码块
            ui.add_space(14.0); // 执行语句
            ui.horizontal(|ui| { // 执行语句
                ui.label(RichText::new("会话码").size(11.5).color(theme::text_mid())); // 执行语句
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                    ui.label( // 执行语句
                        RichText::new("会话码 + 密码可直接粘贴 · Ctrl+V") // 执行语句
                            .size(8.5) // 调用方法 size
                            .color(theme::text_disabled()), // 调用方法 color
                    ); // 执行语句
                }); // 结束代码块
            }); // 结束代码块
            ui.add_space(5.0); // 执行语句
            let input_width = ui.available_width(); // 绑定变量 input_width
            let code_response = widgets::text_input( // 绑定变量 code_response
                ui, // 传入或列举 ui
                &mut self.code_input, // 执行语句
                "123456789", // 执行语句
                input_width, // 传入或列举 input_width
                FontId::monospace(21.0), // 执行语句
                false, // 布尔常量值
            ); // 执行语句
            if code_response.changed() // 条件判断
                && ui.input(|input| { // 执行语句
                    input // 执行语句
                        .events // 调用方法 events
                        .iter() // 调用方法 iter
                        .any(|event| matches!(event, egui::Event::Paste(_))) // 调用方法 any
                }) // 结束代码块
            { // 开始代码块
                if let Some((code, password)) = parse_share_pair(&self.code_input) { // 模式匹配条件分支
                    replace_secret(&mut self.password_input, password); // 调用 replace_secret
                    self.code_input = code; // 赋值 self.code_input
                    self.connect_error = None; // 赋值 self.connect_error
                    self.push_notice("已自动识别会话码与密码".into(), theme::success()); // 调用 push_notice
                } // 结束代码块
            } // 结束代码块
            ui.add_space(10.0); // 执行语句
            ui.horizontal(|ui| { // 执行语句
                ui.label(RichText::new("密码").size(11.5).color(theme::text_mid())); // 执行语句
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                    if ui // 条件判断
                        .add( // 调用方法 add
                            egui::Button::new( // 字段/参数 egui
                                RichText::new(if self.show_password { // 执行语句
                                    "隐藏" // 执行语句
                                } else { // 否则分支
                                    "显示" // 执行语句
                                }) // 结束代码块
                                .size(9.5) // 调用方法 size
                                .color(theme::text_low()), // 调用方法 color
                            ) // 结束代码块
                            .frame(false), // 调用方法 frame
                        ) // 结束代码块
                        .clicked() // 调用方法 clicked
                    { // 开始代码块
                        self.show_password = !self.show_password; // 赋值 self.show_password
                    } // 结束代码块
                    icons::icon(ui, icons::Icon::Eye, 13.0, theme::text_low()); // 字段/参数 icons
                }); // 结束代码块
            }); // 结束代码块
            ui.add_space(5.0); // 执行语句
            widgets::text_input( // 字段/参数 widgets
                ui, // 传入或列举 ui
                &mut self.password_input, // 执行语句
                "至少 12 位，由对方提供", // 执行语句
                input_width, // 传入或列举 input_width
                FontId::monospace(17.0), // 执行语句
                !self.show_password, // 执行语句
            ); // 执行语句
            ui.add_space(12.0); // 执行语句
            let can_connect = !busy; // 绑定变量 can_connect
            let label = if busy { // 绑定变量 label
                "正在建立安全连接…" // 执行语句
            } else { // 否则分支
                "建立安全连接" // 执行语句
            }; // 结束代码块
            let enter_pressed = ui.input(|input| input.key_pressed(egui::Key::Enter)); // 绑定变量 enter_pressed
            if widgets::primary_button(ui, label, 0.0, 42.0, can_connect).clicked() // 条件判断
                || (enter_pressed && can_connect) // 执行语句
            { // 开始代码块
                self.connect(); // 调用 connect
            } // 结束代码块
            if let Some(error) = &self.connect_error { // 模式匹配条件分支
                ui.add_space(6.0); // 执行语句
                ui.label(RichText::new(error).size(11.0).color(theme::danger())); // 执行语句
            } // 结束代码块
            if busy { // 条件判断
                ui.add_space(6.0); // 执行语句
                if widgets::danger_button(ui, "退出连接", ui.available_width(), 34.0).clicked() // 条件判断
                { // 开始代码块
                    self.disconnect(); // 调用 disconnect
                } // 结束代码块
            } // 结束代码块
            ui.add_space(8.0); // 执行语句
            ui.horizontal(|ui| { // 执行语句
                icons::icon(ui, icons::Icon::Lock, 12.0, theme::success()); // 字段/参数 icons
                ui.label( // 执行语句
                    RichText::new("密码仅用于本地密钥派生，不会发送到中继。") // 执行语句
                        .size(10.0) // 调用方法 size
                        .color(theme::text_low()), // 调用方法 color
                ); // 执行语句
            }); // 结束代码块
            ui.add_space(6.0); // 执行语句
            ui.horizontal(|ui| { // 执行语句
                for (index, text) in ["端到端加密", "P2P 优先", "多显示器"].iter().enumerate() // 遍历循环
                { // 开始代码块
                    if index > 0 { // 条件判断
                        ui.label(RichText::new("·").size(9.0).color(theme::text_disabled())); // 执行语句
                    } // 结束代码块
                    ui.label(RichText::new(*text).size(9.0).color(theme::text_disabled())); // 执行语句
                } // 结束代码块
            }); // 结束代码块
        }); // 结束代码块
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn connect_capability_chips_wide(&mut self, ui: &mut egui::Ui) { // 定义函数 connect_capability_chips_wide
        let chip_gap = 12.0; // 绑定变量 chip_gap
        let chip_width = ((ui.available_width() - chip_gap * 2.0) / 3.0).max(140.0); // 绑定变量 chip_width
        ui.horizontal(|ui| { // 执行语句
            ui.spacing_mut().item_spacing.x = chip_gap; // 赋值 ui.spacing_mut().item...
            widgets::capability_chip( // 字段/参数 widgets
                ui, // 传入或列举 ui
                icons::Icon::Lock, // 字段/参数 icons
                "端到端私密通道", // 执行语句
                "Noise XX · ChaCha20-Poly1305", // 执行语句
                chip_width, // 传入或列举 chip_width
            ); // 执行语句
            widgets::capability_chip( // 字段/参数 widgets
                ui, // 传入或列举 ui
                icons::Icon::Network, // 字段/参数 icons
                "直连优先", // 执行语句
                "P2P 可用时自动绕过中继", // 执行语句
                chip_width, // 传入或列举 chip_width
            ); // 执行语句
            widgets::capability_chip( // 字段/参数 widgets
                ui, // 传入或列举 ui
                icons::Icon::Spark, // 字段/参数 icons
                match self.settings.ui_skin { // 模式匹配分支
                    UiSkin::StarMist => "星雾玻璃界面", // 匹配分支处理
                    UiSkin::FrostGlass => "霜镜科技界面", // 匹配分支处理
                }, // 结束代码块
                match self.settings.ui_skin { // 模式匹配分支
                    UiSkin::StarMist => "可切换云母与纯色回退", // 匹配分支处理
                    UiSkin::FrostGlass => "透明磨砂 · 精密网格 · 可切回星雾", // 匹配分支处理
                }, // 结束代码块
                chip_width, // 传入或列举 chip_width
            ); // 执行语句
        }); // 结束代码块
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn share_card_wide(&mut self, ui: &mut egui::Ui) { // 定义函数 share_card_wide
        glass::panel(ui, false, |ui| { // 字段/参数 glass
            ui.set_min_height(340.0); // 执行语句
            ui.horizontal(|ui| { // 执行语句
                widgets::step_badge(ui, "02"); // 字段/参数 widgets
                ui.add_space(2.0); // 执行语句
                ui.vertical(|ui| { // 执行语句
                    ui.label(RichText::new("本次会话").size(15.0).strong()); // 执行语句
                    let share_subtitle = if self.settings.keep_share_session { // 绑定变量 share_subtitle
                        "会话码和密码长期保存，重新打开保持不变" // 执行语句
                    } else { // 否则分支
                        "会话码和密码只对本次共享有效" // 执行语句
                    }; // 结束代码块
                    ui.label( // 执行语句
                        RichText::new(share_subtitle) // 执行语句
                            .size(10.5) // 调用方法 size
                            .color(theme::text_low()), // 调用方法 color
                    ); // 执行语句
                }); // 结束代码块
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                    let (color, text) = { // 解构绑定变量
                        let connected = // 绑定变量 connected
                            matches!(self.host_status, Some(HostStatus::Connected { .. })); // 执行语句
                        if connected { // 条件判断
                            (theme::success(), "正在被控") // 执行语句
                        } else { // 否则分支
                            (theme::success(), "被控端运行中") // 执行语句
                        } // 结束代码块
                    }; // 结束代码块
                    widgets::pill(ui, text, color, true); // 字段/参数 widgets
                }); // 结束代码块
            }); // 结束代码块
            ui.add_space(14.0); // 执行语句
            ui.horizontal(|ui| { // 执行语句
                ui.label(RichText::new("会话码").size(11.5).color(theme::text_mid())); // 执行语句
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                    if widgets::icon_button(ui, icons::Icon::Copy, 28.0) // 条件判断
                        .on_hover_text("复制会话码与密码") // 调用方法 on_hover_text
                        .clicked() // 调用方法 clicked
                    { // 开始代码块
                        self.copy_share_pair(ui.ctx()); // 调用 copy_share_pair
                    } // 结束代码块
                    ui.label( // 执行语句
                        RichText::new("SHARE THIS CODE") // 执行语句
                            .size(8.5) // 调用方法 size
                            .color(theme::text_disabled()), // 调用方法 color
                    ); // 执行语句
                }); // 结束代码块
            }); // 结束代码块
            ui.add_space(5.0); // 执行语句
            let groups = code_groups(&self.share_code); // 绑定变量 groups
            let code_gap = 10.0; // 绑定变量 code_gap
            let block_w = ((ui.available_width() - code_gap * 2.0) / 3.0).max(80.0); // 绑定变量 block_w
            ui.horizontal(|ui| { // 执行语句
                ui.spacing_mut().item_spacing.x = code_gap; // 赋值 ui.spacing_mut().item...
                for group in groups.iter() { // 遍历循环
                    let (rect, response) = // 解构绑定变量
                        ui.allocate_exact_size(Vec2::new(block_w, 54.0), Sense::click()); // 执行语句
                    if response.on_hover_text("点击复制会话码与密码").clicked() { // 条件判断
                        self.copy_share_pair(ui.ctx()); // 调用 copy_share_pair
                    } // 结束代码块
                    ui.painter().rect_filled(rect, 12.0, theme::input_fill()); // 执行语句
                    ui.painter().rect_stroke( // 执行语句
                        rect, // 传入或列举 rect
                        12.0, // 执行语句
                        Stroke::new( // 执行语句
                            1.0_f32, // 执行语句
                            Color32::from_rgba_unmultiplied( // 执行语句
                                theme::success().r(), // 字段/参数 theme
                                theme::success().g(), // 字段/参数 theme
                                theme::success().b(), // 字段/参数 theme
                                55, // 执行语句
                            ), // 结束代码块
                        ), // 结束代码块
                        egui::StrokeKind::Inside, // 字段/参数 egui
                    ); // 执行语句
                    ui.painter().text( // 执行语句
                        rect.center(), // 执行语句
                        Align2::CENTER_CENTER, // 执行语句
                        group, // 传入或列举 group
                        FontId::monospace(21.0), // 执行语句
                        theme::accent_ice(), // 字段/参数 theme
                    ); // 执行语句
                } // 结束代码块
            }); // 结束代码块
            ui.add_space(10.0); // 执行语句
            self.share_password_row(ui, true); // 调用 share_password_row
            ui.add_space(12.0); // 执行语句
            ui.horizontal(|ui| { // 执行语句
                let available = ui.available_width(); // 绑定变量 available
                let button_gap = 2.0; // 绑定变量 button_gap
                ui.spacing_mut().item_spacing.x = button_gap; // 赋值 ui.spacing_mut().item...
                let primary_width = (available - button_gap) * 0.62; // 绑定变量 primary_width
                let status_label = match &self.host_status { // 绑定变量 status_label
                    Some(HostStatus::Connected { peer }) => format!("主控端 {peer} 已连接"), // 构造有值选项
                    Some(HostStatus::Starting) => "被控端启动中…".into(), // 构造有值选项
                    Some(HostStatus::WaitingPeer { .. }) => "等待主控端连接…".into(), // 构造有值选项
                    _ => "被控端运行中".into(), // 匹配分支处理
                }; // 结束代码块
                widgets::primary_button(ui, &status_label, primary_width, 42.0, false).clicked(); // 字段/参数 widgets
                let secondary_width = (available - primary_width - button_gap).max(80.0); // 绑定变量 secondary_width
                let can_regenerate = !self.settings.keep_share_session; // 绑定变量 can_regenerate
                if widgets::secondary_button_enabled( // 条件判断
                    ui, // 传入或列举 ui
                    "重新生成", // 执行语句
                    secondary_width, // 传入或列举 secondary_width
                    42.0, // 执行语句
                    can_regenerate, // 传入或列举 can_regenerate
                ) // 结束代码块
                .on_hover_text(if can_regenerate { // 调用方法 on_hover_text
                    "生成一组新的会话码和密码" // 执行语句
                } else { // 否则分支
                    "已勾选长期不变，取消勾选后才能重新生成" // 执行语句
                }) // 结束代码块
                .clicked() // 调用方法 clicked
                { // 开始代码块
                    self.regenerate_share_code(); // 调用 regenerate_share_code
                } // 结束代码块
            }); // 结束代码块
            ui.add_space(10.0); // 执行语句
            paint_path_visual(ui, self.share_running); // 调用 paint_path_visual
            ui.add_space(6.0); // 执行语句
            let keep_hint = if self.settings.keep_share_session { // 绑定变量 keep_hint
                "已启用长期不变；取消勾选后才能重新生成会话码和密码。" // 执行语句
            } else { // 否则分支
                "被控端始终运行。重新生成会话码后，已连接的主控端会被断开。" // 执行语句
            }; // 结束代码块
            ui.label( // 执行语句
                RichText::new(keep_hint) // 执行语句
                    .size(9.5) // 调用方法 size
                    .color(theme::text_disabled()), // 调用方法 color
            ); // 执行语句
        }); // 结束代码块
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn share_warning_box(ui: &mut egui::Ui) { // 定义函数 share_warning_box
        egui::Frame::new() // 字段/参数 egui
            .fill(Color32::from_rgba_unmultiplied( // 调用方法 fill
                theme::warning().r(), // 字段/参数 theme
                theme::warning().g(), // 字段/参数 theme
                theme::warning().b(), // 字段/参数 theme
                14, // 执行语句
            )) // 执行语句
            .stroke(Stroke::new( // 调用方法 stroke
                1.0_f32, // 执行语句
                Color32::from_rgba_unmultiplied( // 执行语句
                    theme::warning().r(), // 字段/参数 theme
                    theme::warning().g(), // 字段/参数 theme
                    theme::warning().b(), // 字段/参数 theme
                    34, // 执行语句
                ), // 结束代码块
            )) // 执行语句
            .corner_radius(10) // 调用方法 corner_radius
            .inner_margin(Margin::symmetric(11, 9)) // 调用方法 inner_margin
            .show(ui, |ui| { // 调用方法 show
                ui.horizontal_top(|ui| { // 执行语句
                    icons::icon(ui, icons::Icon::Info, 13.0, theme::warning()); // 字段/参数 icons
                    ui.add( // 执行语句
                        egui::Label::new( // 字段/参数 egui
                            RichText::new( // 执行语句
                                "Aurora Desk 启动后始终处于被控状态，主控端可随时连接。任务栏与系统通知可能被对方看到，请先整理桌面。", // 执行语句
                            ) // 结束代码块
                            .size(9.5) // 调用方法 size
                            .color(theme::warning()), // 调用方法 color
                        ) // 结束代码块
                        .wrap(), // 调用方法 wrap
                    ); // 执行语句
                }); // 结束代码块
            }); // 结束代码块
    } // 结束代码块

    #[allow(dead_code)] // 忽略指定编译警告
    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn share_page(&mut self, ui: &mut egui::Ui) { // 定义函数 share_page
        ui.add_space(2.0); // 执行语句
        widgets::section_label(ui, "HOST SESSION · 本机共享"); // 字段/参数 widgets
        ui.add_space(6.0); // 执行语句
        ui.horizontal(|ui| { // 执行语句
            ui.vertical(|ui| { // 执行语句
                ui.label( // 执行语句
                    RichText::new("共享本机屏幕") // 执行语句
                        .size(30.0) // 调用方法 size
                        .strong() // 调用方法 strong
                        .color(theme::text_hi()), // 调用方法 color
                ); // 执行语句
                ui.add_space(2.0); // 执行语句
                ui.label( // 执行语句
                    RichText::new("Aurora Desk 启动后始终处于被控状态，关闭程序才会停止共享。") // 执行语句
                        .size(13.0) // 调用方法 size
                        .color(theme::text_low()), // 调用方法 color
                ); // 执行语句
            }); // 结束代码块
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                let (color, text) = { // 解构绑定变量
                    let connected = matches!(self.host_status, Some(HostStatus::Connected { .. })); // 绑定变量 connected
                    if connected { // 条件判断
                        (theme::success(), "正在被控") // 执行语句
                    } else { // 否则分支
                        (theme::success(), "被控端运行中") // 执行语句
                    } // 结束代码块
                }; // 结束代码块
                widgets::pill(ui, text, color, true); // 字段/参数 widgets
            }); // 结束代码块
        }); // 结束代码块
        ui.add_space(18.0); // 执行语句

        let total = ui.available_width(); // 绑定变量 total
        let gap = 18.0; // 绑定变量 gap
        let left_w = ((total - gap) * 0.56).max(360.0); // 绑定变量 left_w
        let right_w = (total - gap - left_w).max(300.0); // 绑定变量 right_w
        ui.horizontal_top(|ui| { // 执行语句
            ui.spacing_mut().item_spacing.x = gap; // 赋值 ui.spacing_mut().item...
            ui.allocate_ui_with_layout( // 执行语句
                Vec2::new(left_w, 0.0), // 执行语句
                Layout::top_down(Align::Min), // 执行语句
                |ui| { // 执行语句
                    ui.set_width(left_w); // 执行语句
                    glass::panel(ui, false, |ui| { // 字段/参数 glass
                        ui.set_min_height(392.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            widgets::step_badge(ui, "01"); // 字段/参数 widgets
                            ui.add_space(2.0); // 执行语句
                            ui.vertical(|ui| { // 执行语句
                                ui.label(RichText::new("本次会话").size(15.0).strong()); // 执行语句
                                ui.label( // 执行语句
                                    RichText::new("会话码和密码只对本次共享有效") // 执行语句
                                        .size(10.5) // 调用方法 size
                                        .color(theme::text_low()), // 调用方法 color
                                ); // 执行语句
                            }); // 结束代码块
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                                let (color, text) = { // 解构绑定变量
                                    let connected = matches!(self.host_status, Some(HostStatus::Connected { .. })); // 绑定变量 connected
                                    if connected { // 条件判断
                                        (theme::success(), "正在被控") // 执行语句
                                    } else { // 否则分支
                                        (theme::success(), "被控端运行中") // 执行语句
                                    } // 结束代码块
                                }; // 结束代码块
                                widgets::pill(ui, text, color, true); // 字段/参数 widgets
                            }); // 结束代码块
                        }); // 结束代码块
                        ui.add_space(18.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            ui.label( // 执行语句
                                RichText::new("会话码").size(11.5).color(theme::text_mid()), // 执行语句
                            ); // 执行语句
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                                if widgets::icon_button(ui, icons::Icon::Copy, 28.0) // 条件判断
                                    .on_hover_text("复制会话码与密码") // 调用方法 on_hover_text
                                    .clicked() // 调用方法 clicked
                                { // 开始代码块
                                    self.copy_share_pair(ui.ctx()); // 调用 copy_share_pair
                                } // 结束代码块
                                ui.label( // 执行语句
                                    RichText::new("SHARE THIS CODE") // 执行语句
                                        .size(8.5) // 调用方法 size
                                        .color(theme::text_disabled()), // 调用方法 color
                                ); // 执行语句
                            }); // 结束代码块
                        }); // 结束代码块
                        ui.add_space(6.0); // 执行语句
                        let groups = code_groups(&self.share_code); // 绑定变量 groups
                        let code_gap = 10.0; // 绑定变量 code_gap
                        let block_w = // 绑定变量 block_w
                            ((ui.available_width() - code_gap * 2.0) / 3.0).max(80.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            ui.spacing_mut().item_spacing.x = code_gap; // 赋值 ui.spacing_mut().item...
                            for (index, group) in groups.iter().enumerate() { // 遍历循环
                                let (rect, response) = ui.allocate_exact_size( // 解构绑定变量
                                    Vec2::new(block_w, 58.0), // 执行语句
                                    Sense::click(), // 执行语句
                                ); // 执行语句
                                if response // 条件判断
                                    .on_hover_text("点击复制会话码与密码") // 调用方法 on_hover_text
                                    .clicked() // 调用方法 clicked
                                { // 开始代码块
                                    self.copy_share_pair(ui.ctx()); // 调用 copy_share_pair
                                } // 结束代码块
                                ui.painter().rect_filled( // 执行语句
                                    rect, // 传入或列举 rect
                                    12.0, // 执行语句
                                        theme::input_fill(), // 字段/参数 theme
                                ); // 执行语句
                                ui.painter().rect_stroke( // 执行语句
                                    rect, // 传入或列举 rect
                                    12.0, // 执行语句
                                    Stroke::new( // 执行语句
                                        1.0_f32, // 执行语句
                                        if self.share_running { // 条件判断
                                            Color32::from_rgba_unmultiplied( // 执行语句
                                                theme::success().r(), // 字段/参数 theme
                                                theme::success().g(), // 字段/参数 theme
                                                theme::success().b(), // 字段/参数 theme
                                                55, // 执行语句
                                            ) // 结束代码块
                                        } else { // 否则分支
                                            theme::glass_stroke() // 字段/参数 theme
                                        }, // 结束代码块
                                    ), // 结束代码块
                                    egui::StrokeKind::Inside, // 字段/参数 egui
                                ); // 执行语句
                                ui.painter().text( // 执行语句
                                    rect.center(), // 执行语句
                                    Align2::CENTER_CENTER, // 执行语句
                                    group, // 传入或列举 group
                                    FontId::monospace(21.0), // 执行语句
                                    theme::accent_ice(), // 字段/参数 theme
                                ); // 执行语句
                                if index + 1 < groups.len() { // 条件判断
                                    // 间距由控件项间距（item spacing）统一处理
                                } // 结束代码块
                            } // 结束代码块
                        }); // 结束代码块
                        ui.add_space(13.0); // 执行语句
                        self.share_password_row(ui, false); // 调用 share_password_row
                        ui.add_space(18.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            let available = ui.available_width(); // 绑定变量 available
                            let primary_width = available * 0.62; // 绑定变量 primary_width
                            // 被控端始终运行，显示运行状态
                            let status_label = match &self.host_status { // 绑定变量 status_label
                                Some(HostStatus::Connected { peer }) => format!("主控端 {peer} 已连接"), // 构造有值选项
                                Some(HostStatus::Starting) => "被控端启动中…".into(), // 构造有值选项
                                Some(HostStatus::WaitingPeer { .. }) => "等待主控端连接…".into(), // 构造有值选项
                                _ => "被控端运行中".into(), // 匹配分支处理
                            }; // 结束代码块
                            widgets::primary_button( // 字段/参数 widgets
                                ui, // 传入或列举 ui
                                &status_label, // 执行语句
                                primary_width, // 传入或列举 primary_width
                                42.0, // 执行语句
                                false, // 布尔常量值
                            ) // 结束代码块
                            .clicked(); // 调用方法 clicked
                            ui.add_space(2.0); // 执行语句
                            if widgets::secondary_button( // 条件判断
                                ui, // 传入或列举 ui
                                "重新生成", // 执行语句
                                ui.available_width(), // 执行语句
                                42.0, // 执行语句
                            ) // 结束代码块
                            .clicked() // 调用方法 clicked
                            { // 开始代码块
                                // 共享始终运行，重新生成只需更新会话码
                                self.regenerate_share_code(); // 调用 regenerate_share_code
                            } // 结束代码块
                        }); // 结束代码块
                        ui.add_space(14.0); // 执行语句
                        paint_path_visual(ui, self.share_running); // 调用 paint_path_visual
                        ui.add_space(8.0); // 执行语句
                        ui.label( // 执行语句
                            RichText::new( // 执行语句
                                "被控端始终运行。重新生成会话码后，已连接的主控端会被断开。", // 执行语句
                            ) // 结束代码块
                            .size(9.5) // 调用方法 size
                            .color(theme::text_disabled()), // 调用方法 color
                        ); // 执行语句
                    }); // 结束代码块
                }, // 结束代码块
            ); // 执行语句
            ui.allocate_ui_with_layout( // 执行语句
                Vec2::new(right_w, 0.0), // 执行语句
                Layout::top_down(Align::Min), // 执行语句
                |ui| { // 执行语句
                    ui.set_width(right_w); // 执行语句
                    glass::panel(ui, true, |ui| { // 字段/参数 glass
                        ui.set_min_height(392.0); // 执行语句
                        ui.horizontal(|ui| { // 执行语句
                            icons::icon( // 字段/参数 icons
                                ui, // 传入或列举 ui
                                icons::Icon::Sliders, // 字段/参数 icons
                                14.0, // 执行语句
                                theme::accent(), // 字段/参数 theme
                            ); // 执行语句
                            ui.label(RichText::new("共享选项").size(15.0).strong()); // 执行语句
                        }); // 结束代码块
                        ui.add_space(14.0); // 执行语句
                        if widgets::option_row( // 条件判断
                            ui, // 传入或列举 ui
                            "允许远程键鼠", // 执行语句
                            "对方可操作鼠标与键盘", // 执行语句
                            &mut self.settings.allow_input, // 执行语句
                        ) { // 执行语句
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.add_space(8.0); // 执行语句
                        if widgets::option_row( // 条件判断
                            ui, // 传入或列举 ui
                            "剪贴板文本同步", // 执行语句
                            "仅 UTF-8 文本，单次上限 12 KiB（默认开启）", // 执行语句
                            &mut self.settings.allow_clipboard_text, // 执行语句
                        ) { // 执行语句
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.add_space(8.0); // 执行语句
                        if widgets::option_row( // 条件判断
                            ui, // 传入或列举 ui
                            "剪贴板图片同步", // 执行语句
                            "PNG 编码、最高 4096×4096，压缩后上限 4 MiB（默认开启）", // 执行语句
                            &mut self.settings.allow_clipboard_image, // 执行语句
                        ) { // 执行语句
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.add_space(8.0); // 执行语句
                        if widgets::option_row( // 条件判断
                            ui, // 传入或列举 ui
                            "允许文件互传", // 执行语句
                            "仅在本次会话内生效（默认开启）", // 执行语句
                            &mut self.settings.allow_file_transfer, // 执行语句
                        ) { // 执行语句
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.add_space(8.0); // 执行语句
                    ui.add_space(8.0); // 执行语句
                        widgets::divider(ui); // 字段/参数 widgets
                        ui.add_space(10.0); // 执行语句
                        ui.label( // 执行语句
                            RichText::new("平台提示") // 执行语句
                                .size(9.5) // 调用方法 size
                                .color(theme::text_disabled()), // 调用方法 color
                        ); // 执行语句
                        for line in platform_notes() { // 遍历循环
                            ui.label( // 执行语句
                                RichText::new(format!("· {line}")) // 执行语句
                                    .size(9.5) // 调用方法 size
                                    .color(theme::text_low()), // 调用方法 color
                            ); // 执行语句
                        } // 结束代码块
                        ui.add_space(8.0); // 执行语句
                        let state_color = match self.host_status { // 绑定变量 state_color
                            Some(HostStatus::Connected { .. }) => theme::success(), // 构造有值选项
                            Some(HostStatus::Error(_)) => theme::danger(), // 构造有值选项
                            _ => theme::warning(), // 匹配分支处理
                        }; // 结束代码块
                        ui.label( // 执行语句
                            RichText::new(&self.share_message) // 执行语句
                                .size(10.0) // 调用方法 size
                                .color(state_color), // 调用方法 color
                        ); // 执行语句
                        ui.add_space(10.0); // 执行语句
                        egui::Frame::new() // 字段/参数 egui
                            .fill(Color32::from_rgba_unmultiplied( // 调用方法 fill
                                theme::warning().r(), // 字段/参数 theme
                                theme::warning().g(), // 字段/参数 theme
                                theme::warning().b(), // 字段/参数 theme
                                14, // 执行语句
                            )) // 执行语句
                            .stroke(Stroke::new( // 调用方法 stroke
                                1.0_f32, // 执行语句
                                Color32::from_rgba_unmultiplied( // 执行语句
                                    theme::warning().r(), // 字段/参数 theme
                                    theme::warning().g(), // 字段/参数 theme
                                    theme::warning().b(), // 字段/参数 theme
                                    34, // 执行语句
                                ), // 结束代码块
                            )) // 执行语句
                            .corner_radius(10) // 调用方法 corner_radius
                            .inner_margin(Margin::symmetric(11, 9)) // 调用方法 inner_margin
                            .show(ui, |ui| { // 调用方法 show
                                ui.horizontal_top(|ui| { // 执行语句
                                    icons::icon( // 字段/参数 icons
                                        ui, // 传入或列举 ui
                                        icons::Icon::Info, // 字段/参数 icons
                                        13.0, // 执行语句
                                        theme::warning(), // 字段/参数 theme
                                    ); // 执行语句
                                    ui.label( // 执行语句
                                        RichText::new( // 执行语句
                                            "Aurora Desk 启动后始终处于被控状态，主控端可随时连接。任务栏与系统通知可能被对方看到，请先整理桌面。", // 执行语句
                                        ) // 结束代码块
                                        .size(9.5) // 调用方法 size
                                        .color(theme::warning()), // 调用方法 color
                                    ); // 执行语句
                                }); // 结束代码块
                            }); // 结束代码块
                    }); // 结束代码块
                }, // 结束代码块
            ); // 执行语句
        }); // 结束代码块
        ui.add_space(14.0); // 执行语句
        egui::Frame::new() // 字段/参数 egui
            .fill(theme::glass_fill(false)) // 调用方法 fill
            .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft())) // 调用方法 stroke
            .corner_radius(12) // 调用方法 corner_radius
            .inner_margin(Margin::symmetric(14, 9)) // 调用方法 inner_margin
            .show(ui, |ui| { // 调用方法 show
                ui.horizontal(|ui| { // 执行语句
                    icons::icon(ui, icons::Icon::Shield, 14.0, theme::accent()); // 字段/参数 icons
                    ui.label( // 执行语句
                        RichText::new( // 执行语句
                            "共享默认全开启：键鼠、剪贴板与文件互传默认开启，可在上方逐项关闭；所有改动在下次启动共享时生效。", // 执行语句
                        ) // 结束代码块
                        .size(10.0) // 调用方法 size
                        .color(theme::text_low()), // 调用方法 color
                    ); // 执行语句
                }); // 结束代码块
            }); // 结束代码块
    } // 结束代码块

    fn settings_page(&mut self, ui: &mut egui::Ui) { // 定义函数 settings_page
        ui.add_space(2.0); // 执行语句
        ui.vertical(|ui| { // 执行语句
            ui.label( // 执行语句
                RichText::new("设置") // 执行语句
                    .size(30.0) // 调用方法 size
                    .strong() // 调用方法 strong
                    .color(theme::text_hi()), // 调用方法 color
            ); // 执行语句
            ui.add_space(2.0); // 执行语句
            ui.label( // 执行语句
                RichText::new("这些设置只保存在本机，不会上传。") // 执行语句
                    .size(13.0) // 调用方法 size
                    .color(theme::text_low()), // 调用方法 color
            ); // 执行语句
        }); // 结束代码块
        ui.add_space(14.0); // 执行语句
        let content_height = (ui.available_height() - 52.0).max(240.0); // 绑定变量 content_height
        egui::ScrollArea::vertical() // 字段/参数 egui
            .max_height(content_height) // 调用方法 max_height
            .auto_shrink([false, false]) // 调用方法 auto_shrink
            .show(ui, |ui| { // 调用方法 show
                let total = ui.available_width(); // 绑定变量 total
                let gap = 16.0; // 绑定变量 gap
                let left_w = ((total - gap) * 0.52).max(360.0); // 绑定变量 left_w
                let right_w = (total - gap - left_w).max(300.0); // 绑定变量 right_w
                ui.horizontal_top(|ui| { // 执行语句
                    ui.spacing_mut().item_spacing.x = gap; // 赋值 ui.spacing_mut().item...
                    ui.allocate_ui_with_layout( // 执行语句
                        Vec2::new(left_w, 0.0), // 执行语句
                        Layout::top_down(Align::Min), // 执行语句
                        |ui| { // 执行语句
                            ui.set_width(left_w); // 执行语句
                            settings_group(ui, "网络与中继", icons::Icon::Globe, |ui| { // 调用 settings_group
                                if settings_text_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "中继服务器 IP", // 执行语句
                                    "只填服务端 IP，端口默认 8765（与服务端同步）", // 执行语句
                                    &mut self.settings.relay_url, // 执行语句
                                    "192.168.1.10", // 执行语句
                                    232.0, // 执行语句
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                } // 结束代码块
                                if settings_text_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "设备名称", // 执行语句
                                    "显示给对方的名称", // 执行语句
                                    &mut self.settings.display_name, // 执行语句
                                    "DESKTOP-AURORA", // 执行语句
                                    232.0, // 执行语句
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                } // 结束代码块
                            }); // 结束代码块
                            ui.add_space(10.0); // 执行语句
                            settings_group(ui, "显示与性能", icons::Icon::Monitor, |ui| { // 调用 settings_group
                                settings_row(ui, "清晰度", "固定为原画质，无其他档位", |ui| { // 调用 settings_row
                                    ui.label( // 执行语句
                                        RichText::new("原画 · 原始分辨率") // 执行语句
                                            .color(theme::text_mid()), // 调用方法 color
                                    ); // 执行语句
                                    false // 布尔常量值
                                }); // 结束代码块
                                if settings_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "目标帧率", // 执行语句
                                    "远端画面的刷新上限", // 执行语句
                                    |ui| { // 执行语句
                                        ui.spacing_mut().slider_width = 138.0; // 赋值 ui.spacing_mut().slid...
                                        ui.add( // 执行语句
                                            egui::Slider::new( // 字段/参数 egui
                                                &mut self.settings.target_fps, // 执行语句
                                                aurora_client_core::repository::settings_repository::MIN_TARGET_FPS // 字段/参数 aurora_client_core
                                                    ..=aurora_client_core::repository::settings_repository::MAX_TARGET_FPS, // 链式调用
                                            ) // 结束代码块
                                            .suffix(" fps"), // 调用方法 suffix
                                        ) // 结束代码块
                                        .changed() // 调用方法 changed
                                    }, // 结束代码块
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                    self.sync_quality(); // 调用 sync_quality
                                } // 结束代码块
                            }); // 结束代码块
                        }, // 结束代码块
                    ); // 执行语句
                    ui.allocate_ui_with_layout( // 执行语句
                        Vec2::new(right_w, 0.0), // 执行语句
                        Layout::top_down(Align::Min), // 执行语句
                        |ui| { // 执行语句
                            ui.set_width(right_w); // 执行语句
                            settings_group(ui, "界面与系统", icons::Icon::Spark, |ui| { // 调用 settings_group
                                if settings_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "界面风格", // 执行语句
                                    "星雾玻璃 / 霜镜科技", // 执行语句
                                    |ui| { // 执行语句
                                        widgets::skin_selector( // 字段/参数 widgets
                                            ui, // 传入或列举 ui
                                            &mut self.settings.ui_skin, // 执行语句
                                            false, // 布尔常量值
                                        ) // 结束代码块
                                    }, // 结束代码块
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                } // 结束代码块
                                if settings_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "窗口材质", // 执行语句
                                    "星雾 / 云母 / 纯色", // 执行语句
                                    |ui| { // 执行语句
                                        widgets::material_selector( // 字段/参数 widgets
                                            ui, // 传入或列举 ui
                                            &mut self.settings.ui_material, // 执行语句
                                        ) // 结束代码块
                                    }, // 结束代码块
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                } // 结束代码块
                                if settings_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "断线重连", // 执行语句
                                    "连接中断后自动重试", // 执行语句
                                    |ui| { // 执行语句
                                        widgets::toggle(ui, &mut self.settings.auto_reconnect) // 字段/参数 widgets
                                            .changed() // 调用方法 changed
                                    }, // 结束代码块
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                } // 结束代码块
                            }); // 结束代码块
                            ui.add_space(10.0); // 执行语句
                            settings_group(ui, "后台与窗口", icons::Icon::Globe, |ui| { // 调用 settings_group
                                if settings_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "后台运行", // 执行语句
                                    "关闭窗口时隐藏到后台；关闭此选项则关闭窗口时先确认", // 执行语句
                                    |ui| { // 执行语句
                                        widgets::toggle(ui, &mut self.settings.run_in_background) // 字段/参数 widgets
                                            .changed() // 调用方法 changed
                                    }, // 结束代码块
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                    self.sync_background_runtime(); // 调用 sync_background_runtime
                                } // 结束代码块
                                if settings_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "浏览器 UI", // 执行语句
                                    "仅监听 127.0.0.1，可不用客户端窗口直接使用", // 执行语句
                                    |ui| { // 执行语句
                                        widgets::toggle(ui, &mut self.settings.web_ui_enabled) // 字段/参数 widgets
                                            .changed() // 调用方法 changed
                                    }, // 结束代码块
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                    self.sync_background_runtime(); // 调用 sync_background_runtime
                                } // 结束代码块
                                if settings_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "浏览器端口", // 执行语句
                                    "修改后自动重启本地浏览器服务", // 执行语句
                                    |ui| { // 执行语句
                                        ui.add( // 执行语句
                                            egui::DragValue::new(&mut self.settings.web_ui_port) // 字段/参数 egui
                                                .range(1024..=65535) // 调用方法 range
                                                .speed(1.0), // 调用方法 speed
                                        ) // 结束代码块
                                        .changed() // 调用方法 changed
                                    }, // 结束代码块
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                } // 结束代码块
                                if settings_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "系统托盘", // 执行语句
                                    "托盘图标：显示/隐藏窗口、查看被控状态、彻底退出", // 执行语句
                                    |ui| { // 执行语句
                                        widgets::toggle(ui, &mut self.settings.tray_enabled) // 字段/参数 widgets
                                            .changed() // 调用方法 changed
                                    }, // 结束代码块
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                } // 结束代码块
                                if settings_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "开机自启", // 执行语句
                                    "登录后以后台模式启动（静默进入托盘）", // 执行语句
                                    |ui| { // 执行语句
                                        widgets::toggle(ui, &mut self.settings.launch_at_login) // 字段/参数 widgets
                                            .changed() // 调用方法 changed
                                    }, // 结束代码块
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                    #[cfg(not(target_os = "android"))] // 条件编译属性
                                    match self.backend.apply_autostart(self.settings.launch_at_login) { // 模式匹配分支
                                        Ok(()) => {} // 返回成功结果
                                        Err(error) => self.push_notice( // 返回错误结果
                                            format!("开机自启设置失败：{error}"), // 格式化字符串
                                            theme::danger(), // 字段/参数 theme
                                        ), // 结束代码块
                                    } // 结束代码块
                                } // 结束代码块
                                if settings_text_row( // 条件判断
                                    ui, // 传入或列举 ui
                                    "召唤快捷键", // 执行语句
                                    "全局显示或隐藏客户端窗口", // 执行语句
                                    &mut self.settings.global_hotkey, // 执行语句
                                    "Ctrl+Alt+Shift+A", // 执行语句
                                    138.0, // 执行语句
                                ) { // 执行语句
                                    self.schedule_save(); // 调用 schedule_save
                                } // 结束代码块
                                let runtime = self.background_runtime.status(); // 绑定变量 runtime
                                ui.add_space(5.0); // 执行语句
                                let web_state = if let Some(url) = &runtime.web_ui_url { // 绑定变量 web_state
                                    format!("浏览器 UI 可用：{url}") // 格式化字符串
                                } else if let Some(error) = &runtime.web_ui_error { // 否则若满足条件
                                    format!("浏览器 UI 未启动：{error}") // 格式化字符串
                                } else { // 否则分支
                                    "浏览器 UI 已关闭".into() // 执行语句
                                }; // 结束代码块
                                ui.label( // 执行语句
                                    RichText::new(web_state) // 执行语句
                                        .size(9.0) // 调用方法 size
                                        .color(theme::text_low()), // 调用方法 color
                                ); // 执行语句
                                if let Some(error) = &runtime.hotkey_error { // 模式匹配条件分支
                                    ui.label( // 执行语句
                                        RichText::new(format!("快捷键：{error}")) // 执行语句
                                            .size(9.0) // 调用方法 size
                                            .color(theme::warning()), // 调用方法 color
                                    ); // 执行语句
                                } else { // 否则分支
                                    ui.label( // 执行语句
                                        RichText::new(format!( // 执行语句
                                            "快捷键已生效：{}", // 执行语句
                                            runtime.global_hotkey // 执行语句
                                        )) // 执行语句
                                        .size(9.0) // 调用方法 size
                                        .color(theme::text_low()), // 调用方法 color
                                    ); // 执行语句
                                } // 结束代码块
                                ui.add_space(4.0); // 执行语句
                                let button_width = // 绑定变量 button_width
                                    ((ui.available_width() - 8.0) / 2.0).max(96.0); // 执行语句
                                ui.horizontal(|ui| { // 执行语句
                                    if widgets::secondary_button( // 条件判断
                                        ui, // 传入或列举 ui
                                        "打开浏览器 UI", // 执行语句
                                        button_width, // 传入或列举 button_width
                                        32.0, // 执行语句
                                    ) // 结束代码块
                                    .clicked() // 调用方法 clicked
                                    { // 开始代码块
                                        self.open_browser_ui(); // 调用 open_browser_ui
                                    } // 结束代码块
                                    if widgets::secondary_button( // 条件判断
                                        ui, // 传入或列举 ui
                                        "隐藏到后台", // 执行语句
                                        button_width, // 传入或列举 button_width
                                        32.0, // 执行语句
                                    ) // 结束代码块
                                    .clicked() // 调用方法 clicked
                                    { // 开始代码块
                                        self.hide_native_window(ui.ctx()); // 调用 hide_native_window
                                    } // 结束代码块
                                }); // 结束代码块
                                ui.add_space(4.0); // 执行语句
                                if widgets::danger_button( // 条件判断
                                    ui, // 传入或列举 ui
                                    "彻底退出 Aurora Desk", // 执行语句
                                    0.0, // 执行语句
                                    32.0, // 执行语句
                                ) // 结束代码块
                                .clicked() // 调用方法 clicked
                                { // 开始代码块
                                    self.quit_confirm_open = true; // 赋值 self.quit_confirm_open
                                } // 结束代码块
                                ui.label( // 执行语句
                                    RichText::new( // 执行语句
                                        "关闭标签页或隐藏窗口都不会结束进程；只有这里的彻底退出或浏览器 UI 的彻底退出会结束进程。", // 执行语句
                                    ) // 结束代码块
                                    .size(8.5) // 调用方法 size
                                    .color(theme::text_disabled()), // 调用方法 color
                                ); // 执行语句
                            }); // 结束代码块
                        }, // 结束代码块
                    ); // 执行语句
                }); // 结束代码块
            }); // 结束代码块
        ui.add_space(6.0); // 执行语句
        egui::Frame::new() // 字段/参数 egui
            .fill(theme::top_bar_fill()) // 调用方法 fill
            .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft())) // 调用方法 stroke
            .corner_radius(11) // 调用方法 corner_radius
            .inner_margin(Margin::symmetric(14, 8)) // 调用方法 inner_margin
            .show(ui, |ui| { // 调用方法 show
                ui.horizontal(|ui| { // 执行语句
                    let (dot, text) = if self.settings_dirty_since.is_some() { // 解构绑定变量
                        (theme::warning(), "正在自动保存…") // 执行语句
                    } else { // 否则分支
                        (theme::success(), "所有更改已自动保存") // 执行语句
                    }; // 结束代码块
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover()); // 解构绑定变量
                    ui.painter().circle_filled(rect.center(), 3.0, dot); // 执行语句
                    ui.label(RichText::new(text).size(10.0).color(theme::text_low())); // 执行语句
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                        if widgets::primary_button(ui, "保存设置", 130.0, 36.0, true).clicked() // 条件判断
                        { // 开始代码块
                            self.save_settings_now(); // 调用 save_settings_now
                            self.push_notice("设置已保存".into(), theme::success()); // 调用 push_notice
                        } // 结束代码块
                        ui.label( // 执行语句
                            RichText::new(format!( // 执行语句
                                "设置仅保存在本机 · v{} · 协议 v{}", // 执行语句
                                env!("CARGO_PKG_VERSION"), // 执行语句
                                aurora_proto::proto::PROTOCOL_VERSION // 字段/参数 aurora_proto
                            )) // 执行语句
                            .size(9.0) // 调用方法 size
                            .color(theme::text_disabled()), // 调用方法 color
                        ); // 执行语句
                    }); // 结束代码块
                }); // 结束代码块
            }); // 结束代码块
    } // 结束代码块

    fn help_page(&mut self, ui: &mut egui::Ui) { // 定义函数 help_page
        ui.add_space(2.0); // 执行语句
        ui.label( // 执行语句
            RichText::new("帮助与文档") // 执行语句
                .size(30.0) // 调用方法 size
                .strong() // 调用方法 strong
                .color(theme::text_hi()), // 调用方法 color
        ); // 执行语句
        ui.add_space(2.0); // 执行语句
        ui.label( // 执行语句
            RichText::new( // 执行语句
                "用户操作手册与服务端部署文档已内嵌到客户端，完全离线可用；完整内容见下方折叠区。", // 执行语句
            ) // 结束代码块
            .size(12.5) // 调用方法 size
            .color(theme::text_low()), // 调用方法 color
        ); // 执行语句
        ui.add_space(16.0); // 执行语句

        // 三张快速上手卡片：被控 / 主控 / 服务端部署
        ui.horizontal_top(|ui| { // 执行语句
            ui.spacing_mut().item_spacing.x = 14.0; // 赋值 ui.spacing_mut().item...
            let card_w = ((ui.available_width() - 28.0) / 3.0).max(240.0); // 绑定变量 card_w
            glass::panel(ui, false, |ui| { // 字段/参数 glass
                ui.set_width(card_w); // 执行语句
                ui.label(RichText::new("被控端").size(14.0).strong()); // 执行语句
                ui.label( // 执行语句
                    RichText::new("让这台电脑被远程控制") // 执行语句
                        .size(10.5) // 调用方法 size
                        .color(theme::text_mid()), // 调用方法 color
                ); // 执行语句
                ui.add_space(6.0); // 执行语句
                for (index, step) in [ // 遍历循环
                    "「设置 → 网络与中继」填服务端 IP（公网可填 wss:// 域名）", // 执行语句
                    "「允许被控」查看会话码 — 启动后已自动共享", // 执行语句
                    "把会话码与密码通过可信渠道发给对方", // 执行语句
                ] // 结束代码块
                .iter() // 调用方法 iter
                .enumerate() // 调用方法 enumerate
                { // 开始代码块
                    ui.horizontal(|ui| { // 执行语句
                        ui.label( // 执行语句
                            RichText::new(format!("{} ", index + 1)) // 执行语句
                                .monospace() // 调用方法 monospace
                                .size(10.5) // 调用方法 size
                                .color(theme::accent()), // 调用方法 color
                        ); // 执行语句
                        ui.label(RichText::new(*step).size(11.0).color(theme::text_hi())); // 执行语句
                    }); // 结束代码块
                    ui.add_space(2.0); // 执行语句
                } // 结束代码块
            }); // 结束代码块
            glass::panel(ui, true, |ui| { // 字段/参数 glass
                ui.set_width(card_w); // 执行语句
                ui.label(RichText::new("控制端").size(14.0).strong()); // 执行语句
                ui.label( // 执行语句
                    RichText::new("远程操作对方电脑") // 执行语句
                        .size(10.5) // 调用方法 size
                        .color(theme::text_mid()), // 调用方法 color
                ); // 执行语句
                ui.add_space(6.0); // 执行语句
                for (index, step) in [ // 遍历循环
                    "「设置 → 网络与中继」填与对方一致的中继服务器 IP", // 执行语句
                    "「连接远程」填会话码与密码，回车建立安全连接", // 执行语句
                    "画面内直接键鼠操作；Ctrl+Alt+Shift+Q 快速断开", // 执行语句
                ] // 结束代码块
                .iter() // 调用方法 iter
                .enumerate() // 调用方法 enumerate
                { // 开始代码块
                    ui.horizontal(|ui| { // 执行语句
                        ui.label( // 执行语句
                            RichText::new(format!("{} ", index + 1)) // 执行语句
                                .monospace() // 调用方法 monospace
                                .size(10.5) // 调用方法 size
                                .color(theme::accent()), // 调用方法 color
                        ); // 执行语句
                        ui.label(RichText::new(*step).size(11.0).color(theme::text_hi())); // 执行语句
                    }); // 结束代码块
                    ui.add_space(2.0); // 执行语句
                } // 结束代码块
            }); // 结束代码块
            glass::panel(ui, false, |ui| { // 字段/参数 glass
                ui.set_width(card_w); // 执行语句
                ui.label(RichText::new("服务端").size(14.0).strong()); // 执行语句
                ui.label( // 执行语句
                    RichText::new("部署 relay + TLS 反向代理") // 执行语句
                        .size(10.5) // 调用方法 size
                        .color(theme::text_mid()), // 调用方法 color
                ); // 执行语句
                ui.add_space(6.0); // 执行语句
                for (index, step) in [ // 遍历循环
                    "取得 relay 产物（Docker 镜像 / Release 包 / 本地编译）", // 执行语句
                    "启动 relay（公网设 AURORA_BIND=127.0.0.1:8765）并配置 Caddy/Nginx 反代", // 执行语句
                    "放行 80/443 TCP；可选 UDP 8766 启用 P2P 打洞", // 执行语句
                ] // 结束代码块
                .iter() // 调用方法 iter
                .enumerate() // 调用方法 enumerate
                { // 开始代码块
                    ui.horizontal(|ui| { // 执行语句
                        ui.label( // 执行语句
                            RichText::new(format!("{} ", index + 1)) // 执行语句
                                .monospace() // 调用方法 monospace
                                .size(10.5) // 调用方法 size
                                .color(theme::accent()), // 调用方法 color
                        ); // 执行语句
                        ui.label(RichText::new(*step).size(11.0).color(theme::text_hi())); // 执行语句
                    }); // 结束代码块
                    ui.add_space(2.0); // 执行语句
                } // 结束代码块
                ui.add_space(6.0); // 执行语句
                for (label, url) in [ // 遍历循环
                    ( // 开始代码块
                        "打开部署文档", // 执行语句
                        "https://github.com/shuying-code/aurora-desk/blob/main/docs/DEPLOYMENT.md", // 执行语句
                    ), // 结束代码块
                    ( // 开始代码块
                        "打开操作手册", // 执行语句
                        "https://github.com/shuying-code/aurora-desk/blob/main/docs/USER_GUIDE.md", // 执行语句
                    ), // 结束代码块
                ] { // 执行语句
                    if widgets::secondary_button(ui, label, 148.0, 28.0).clicked() { // 条件判断
                        if let Err(error) = self.backend.open_url(url) { // 模式匹配条件分支
                            self.push_notice(format!("无法打开文档链接：{error}"), theme::danger()); // 调用 push_notice
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
            }); // 结束代码块
        }); // 结束代码块

        ui.add_space(14.0); // 执行语句
        egui::CollapsingHeader::new( // 字段/参数 egui
            RichText::new("用户操作手册 · 完整内容（客户端用法 / 文件 / 剪贴板 / 常见问题）") // 执行语句
                .size(14.0) // 调用方法 size
                .strong(), // 调用方法 strong
        ) // 结束代码块
        .default_open(false) // 调用方法 default_open
        .show(ui, |ui| { // 调用方法 show
            ui.add_space(4.0); // 执行语句
            md_view(ui, DOC_USER_GUIDE); // 调用 md_view
        }); // 结束代码块
        egui::CollapsingHeader::new( // 字段/参数 egui
            RichText::new("服务端部署文档 · 完整内容（拓扑 / Caddy / Nginx / Docker / 验收）") // 执行语句
                .size(14.0) // 调用方法 size
                .strong(), // 调用方法 strong
        ) // 结束代码块
        .default_open(false) // 调用方法 default_open
        .show(ui, |ui| { // 调用方法 show
            ui.add_space(4.0); // 执行语句
            md_view(ui, DOC_DEPLOYMENT); // 调用 md_view
        }); // 结束代码块
    } // 结束代码块

    fn remote_session_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) { // 定义函数 remote_session_page
        let immersive = self.remote_fullscreen; // 绑定变量 immersive
        if !immersive { // 条件判断
            ui.add_space(2.0); // 执行语句
        } // 结束代码块
        let (host, os) = match &self.status { // 解构绑定变量
            ControllerStatus::Connected { host, os, .. } => (host.clone(), os.clone()), // 匹配分支处理
            _ => ("远端设备".to_string(), String::new()), // 匹配分支处理
        }; // 结束代码块
        if !immersive { // 条件判断
            egui::Frame::new() // 字段/参数 egui
                .fill(theme::top_bar_fill()) // 调用方法 fill
                .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft())) // 调用方法 stroke
                .corner_radius(12) // 调用方法 corner_radius
                .inner_margin(Margin::symmetric(14, 7)) // 调用方法 inner_margin
                .show(ui, |ui| { // 调用方法 show
                    ui.horizontal(|ui| { // 执行语句
                        ui.set_height(30.0); // 执行语句
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover()); // 解构绑定变量
                        ui.painter() // 执行语句
                            .circle_filled(dot.center(), 4.0, theme::success()); // 调用方法 circle_filled
                        ui.label( // 执行语句
                            RichText::new("远端会话") // 执行语句
                                .size(12.5) // 调用方法 size
                                .strong() // 调用方法 strong
                                .color(theme::text_hi()), // 调用方法 color
                        ); // 执行语句
                        ui.label( // 执行语句
                            RichText::new(format!("{host} · {os}")) // 执行语句
                                .size(10.5) // 调用方法 size
                                .color(theme::text_low()), // 调用方法 color
                        ); // 执行语句
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                            if widgets::danger_button(ui, "退出连接", 92.0, 30.0).clicked() { // 条件判断
                                self.disconnect(); // 调用 disconnect
                            } // 结束代码块
                            ui.label( // 执行语句
                                RichText::new(format!( // 执行语句
                                    "{}×{} · {:.0} fps", // 执行语句
                                    self.remote.size[0], // 执行语句
                                    self.remote.size[1], // 执行语句
                                    self.remote.fps_estimate, // 执行语句
                                )) // 执行语句
                                .font(FontId::monospace(10.0)) // 调用方法 font
                                .color(theme::text_mid()), // 调用方法 color
                            ); // 执行语句
                            if !self.remote.remote_monitors.is_empty() { // 条件判断
                                let current = self // 绑定变量 current
                                    .current_monitor() // 调用方法 current_monitor
                                    .map(|monitor| format!("显示器 {}", monitor.id)) // 映射转换值
                                    .unwrap_or_else(|| "显示器".into()); // 调用方法 unwrap_or_else
                                egui::ComboBox::from_id_salt("top-monitor-picker") // 字段/参数 egui
                                    .selected_text(RichText::new(current).size(10.0)) // 调用方法 selected_text
                                    .width(94.0) // 调用方法 width
                                    .show_ui(ui, |ui| { // 调用方法 show_ui
                                        let monitors = self.remote.remote_monitors.clone(); // 绑定变量 monitors
                                        for monitor in monitors { // 遍历循环
                                            let label = format!( // 绑定变量 label
                                                "显示器 {} · {}×{}", // 执行语句
                                                monitor.id, monitor.width, monitor.height // 执行语句
                                            ); // 执行语句
                                            if ui // 条件判断
                                                .selectable_label( // 调用方法 selectable_label
                                                    self.remote.command_monitor == monitor.id, // 执行语句
                                                    label, // 传入或列举 label
                                                ) // 结束代码块
                                                .clicked() // 调用方法 clicked
                                            { // 开始代码块
                                                self.remote.command_monitor = monitor.id; // 赋值 self.remote.command_m...
                                                let update = aurora_proto::proto::QualityUpdate { // 绑定变量 update
                                                    quality: self.settings.quality, // 字段/参数 quality
                                                    max_width: self.settings.max_width, // 字段/参数 max_width
                                                    target_fps: self.settings.target_fps, // 字段/参数 target_fps
                                                    monitor_id: Some(monitor.id), // 字段/参数 monitor_id
                                                }; // 结束代码块
                                                self.command(ControllerCommand::SetQuality(update)); // 调用 command
                                            } // 结束代码块
                                        } // 结束代码块
                                    }); // 结束代码块
                            } // 结束代码块
                        }); // 结束代码块
                    }); // 结束代码块
                }); // 结束代码块
            ui.add_space(8.0); // 执行语句
        } // 结束代码块
        let (canvas, response) = if immersive { // 解构绑定变量
            let rect = ui.max_rect(); // 绑定变量 rect
            (rect, ui.allocate_rect(rect, Sense::click_and_drag())) // 执行语句
        } else { // 否则分支
            let available = ui.available_size(); // 绑定变量 available
            let canvas_size = Vec2::new(available.x, (available.y - 6.0).max(200.0)); // 绑定变量 canvas_size
            ui.allocate_exact_size(canvas_size, Sense::click_and_drag()) // 执行语句
        }; // 结束代码块
        let canvas_radius = if immersive { 0.0 } else { 14.0 }; // 绑定变量 canvas_radius
        ui.painter().rect_filled( // 执行语句
            canvas, // 传入或列举 canvas
            canvas_radius, // 传入或列举 canvas_radius
            if immersive { // 条件判断
                Color32::BLACK // 执行语句
            } else { // 否则分支
                theme::tokens().space_base // 字段/参数 theme
            }, // 结束代码块
        ); // 执行语句
        if !immersive { // 条件判断
            ui.painter().rect_stroke( // 执行语句
                canvas, // 传入或列举 canvas
                canvas_radius, // 传入或列举 canvas_radius
                Stroke::new( // 执行语句
                    1.0_f32, // 执行语句
                    Color32::from_rgba_unmultiplied( // 执行语句
                        theme::accent().r(), // 字段/参数 theme
                        theme::accent().g(), // 字段/参数 theme
                        theme::accent().b(), // 字段/参数 theme
                        26, // 执行语句
                    ), // 结束代码块
                ), // 结束代码块
                egui::StrokeKind::Inside, // 字段/参数 egui
            ); // 执行语句
        } // 结束代码块
        let image_rect = if let Some(rect) = self.paint_remote_picture(ui, canvas, immersive) { // 绑定变量 image_rect
            rect // 执行语句
        } else { // 否则分支
            let center = canvas.center(); // 绑定变量 center
            ui.painter() // 执行语句
                .circle_stroke(center, 32.0, Stroke::new(1.5_f32, theme::accent_dark())); // 调用方法 circle_stroke
            ui.painter().text( // 执行语句
                center, // 传入或列举 center
                Align2::CENTER_CENTER, // 执行语句
                "等待远端画面…", // 执行语句
                FontId::proportional(14.0), // 执行语句
                theme::text_low(), // 字段/参数 theme
            ); // 执行语句
            canvas // 执行语句
        }; // 结束代码块
        if self.remote.secure_desktop // 条件判断
            && !self.remote.secure_interactive // 执行语句
            && !self.remote.secure_reason.is_empty() // 执行语句
        { // 开始代码块
            let overlay = canvas.intersect(image_rect); // 绑定变量 overlay
            let pill_width = (overlay.width() - 32.0).clamp(240.0, 560.0); // 绑定变量 pill_width
            let banner = Rect::from_min_size( // 绑定变量 banner
                egui::pos2(overlay.center().x - pill_width * 0.5, overlay.top() + 12.0), // 字段/参数 egui
                Vec2::new(pill_width, 32.0), // 执行语句
            ); // 执行语句
            ui.painter().rect_filled( // 执行语句
                banner, // 传入或列举 banner
                9.0, // 执行语句
                Color32::from_rgba_unmultiplied(12, 16, 24, 210), // 执行语句
            ); // 执行语句
            ui.painter().text( // 执行语句
                banner.center(), // 执行语句
                Align2::CENTER_CENTER, // 执行语句
                self.remote.secure_reason.as_str(), // 执行语句
                FontId::proportional(11.0), // 执行语句
                theme::warning(), // 字段/参数 theme
            ); // 执行语句
        } // 结束代码块
        let hud_left = Rect::from_min_size( // 绑定变量 hud_left
            canvas.left_top() + Vec2::new(14.0, 14.0), // 执行语句
            Vec2::new(238.0, 52.0), // 执行语句
        ); // 执行语句
        let hud_center = (canvas.width() >= 620.0).then(|| { // 绑定变量 hud_center
            let hud_center_width = 120.0_f32; // 绑定变量 hud_center_width
            Rect::from_min_size( // 执行语句
                egui::pos2( // 字段/参数 egui
                    canvas.center().x - hud_center_width * 0.5, // 执行语句
                    canvas.top() + 14.0, // 执行语句
                ), // 结束代码块
                Vec2::new(hud_center_width, 52.0), // 执行语句
            ) // 结束代码块
        }); // 结束代码块
        let dock_width = (canvas.width() - 60.0).min(880.0); // 绑定变量 dock_width
        let dock = Rect::from_center_size( // 绑定变量 dock
            egui::pos2(canvas.center().x, canvas.bottom() - 34.0), // 字段/参数 egui
            Vec2::new(dock_width, 44.0), // 执行语句
        ); // 执行语句
        let mut blocked_rects = vec![hud_left]; // 声明可变变量 blocked_rects
        if let Some(hud_center) = hud_center { // 模式匹配条件分支
            blocked_rects.push(hud_center); // 执行语句
        } // 结束代码块
        blocked_rects.push(dock); // 执行语句
        let pointer_pos = // 绑定变量 pointer_pos
            ctx.input(|input| input.pointer.hover_pos().or_else(|| input.pointer.interact_pos())); // 执行语句
        let in_active_picture = (response.hovered() || response.dragged()) // 绑定变量 in_active_picture
            && self.remote.has_picture() // 执行语句
            && !ctx.memory(|memory| memory.any_popup_open()) // 执行语句
            && pointer_pos.is_some_and(|pos| { // 执行语句
                image_rect.contains(pos) && !blocked_rects.iter().any(|rect| rect.contains(pos)) // 执行语句
            }); // 结束代码块
        let cursor_mode = self.current_cursor_mode(in_active_picture); // 绑定变量 cursor_mode
        self.paint_remote_cursor_layer(ui, image_rect, pointer_pos, cursor_mode); // 调用 paint_remote_cursor_layer

        paint_hud_panel(ui, hud_left); // 调用 paint_hud_panel

        // 窄窗口时顶部中间 HUD 会和左侧状态 HUD 重叠，改为只靠底部
        // 工具栏里的全屏按钮。
        if let Some(hud_center) = hud_center { // 模式匹配条件分支
            paint_hud_panel(ui, hud_center); // 调用 paint_hud_panel
            ui.scope_builder( // 执行语句
                egui::UiBuilder::new() // 字段/参数 egui
                    .max_rect(hud_center.shrink2(Vec2::new(6.0, 8.0))) // 调用方法 max_rect
                    .layout(Layout::left_to_right(Align::Center)), // 调用方法 layout
                |ui| { // 执行语句
                    let (fullscreen_icon, fullscreen_label) = if immersive { // 解构绑定变量
                        (icons::Icon::FullscreenExit, "退出全屏") // 执行语句
                    } else { // 否则分支
                        (icons::Icon::Fullscreen, "全屏") // 执行语句
                    }; // 结束代码块
                    if widgets::icon_text_button(ui, fullscreen_icon, fullscreen_label, 30.0) // 条件判断
                        .clicked() // 调用方法 clicked
                    { // 开始代码块
                        self.toggle_remote_fullscreen(ctx); // 调用 toggle_remote_fullscreen
                    } // 结束代码块
                }, // 结束代码块
            ); // 执行语句
        } // 结束代码块

        icons::paint( // 字段/参数 icons
            ui.painter(), // 执行语句
            Rect::from_min_size( // 执行语句
                hud_left.left_top() + Vec2::new(12.0, 16.0), // 执行语句
                Vec2::splat(15.0), // 执行语句
            ), // 结束代码块
            icons::Icon::Keyboard, // 字段/参数 icons
            theme::accent(), // 字段/参数 theme
            1.4, // 执行语句
        ); // 执行语句
        ui.painter().text( // 执行语句
            hud_left.left_top() + Vec2::new(34.0, 11.0), // 执行语句
            Align2::LEFT_TOP, // 执行语句
            "键鼠已接管", // 执行语句
            FontId::proportional(11.0), // 执行语句
            theme::text_hi(), // 字段/参数 theme
        ); // 执行语句
        ui.painter().text( // 执行语句
            hud_left.left_top() + Vec2::new(34.0, 28.0), // 执行语句
            Align2::LEFT_TOP, // 执行语句
            if immersive { // 条件判断
                "Ctrl+Alt+Shift+F 退出全屏" // 执行语句
            } else { // 否则分支
                "Ctrl+Alt+Shift+Q 快速断开" // 执行语句
            }, // 结束代码块
            FontId::proportional(9.0), // 执行语句
            theme::text_low(), // 字段/参数 theme
        ); // 执行语句
        paint_hud_panel(ui, dock); // 调用 paint_hud_panel
        ui.scope_builder( // 执行语句
            egui::UiBuilder::new() // 字段/参数 egui
                .max_rect(dock.shrink2(Vec2::new(10.0, 6.0))) // 调用方法 max_rect
                .layout(Layout::left_to_right(Align::Center)), // 调用方法 layout
            |ui| { // 执行语句
                ui.spacing_mut().item_spacing.x = 1.0; // 赋值 ui.spacing_mut().item...
                if !self.remote.remote_monitors.is_empty() { // 条件判断
                    let current = self // 绑定变量 current
                        .current_monitor() // 调用方法 current_monitor
                        .map(|monitor| format!("显示器 {}", monitor.id)) // 映射转换值
                        .unwrap_or_else(|| "显示器".into()); // 调用方法 unwrap_or_else
                    egui::ComboBox::from_id_salt("dock-monitor-picker") // 字段/参数 egui
                        .selected_text(RichText::new(current).size(10.0)) // 调用方法 selected_text
                        .width(88.0) // 调用方法 width
                        .show_ui(ui, |ui| { // 调用方法 show_ui
                            let monitors = self.remote.remote_monitors.clone(); // 绑定变量 monitors
                            for monitor in monitors { // 遍历循环
                                let label = format!( // 绑定变量 label
                                    "显示器 {} · {}×{}", // 执行语句
                                    monitor.id, monitor.width, monitor.height // 执行语句
                                ); // 执行语句
                                if ui // 条件判断
                                    .selectable_label( // 调用方法 selectable_label
                                        self.remote.command_monitor == monitor.id, // 执行语句
                                        label, // 传入或列举 label
                                    ) // 结束代码块
                                    .clicked() // 调用方法 clicked
                                { // 开始代码块
                                    self.remote.command_monitor = monitor.id; // 赋值 self.remote.command_m...
                                    let update = aurora_proto::proto::QualityUpdate { // 绑定变量 update
                                        quality: self.settings.quality, // 字段/参数 quality
                                        max_width: self.settings.max_width, // 字段/参数 max_width
                                        target_fps: self.settings.target_fps, // 字段/参数 target_fps
                                        monitor_id: Some(monitor.id), // 字段/参数 monitor_id
                                    }; // 结束代码块
                                    self.command(ControllerCommand::SetQuality(update)); // 调用 command
                                } // 结束代码块
                            } // 结束代码块
                        }); // 结束代码块
                } // 结束代码块
                ui.label( // 执行语句
                    RichText::new("清晰度 · 原画") // 执行语句
                        .size(10.0) // 调用方法 size
                        .color(theme::text_mid()), // 调用方法 color
                ); // 执行语句
                if widgets::icon_text_button(ui, icons::Icon::Keyboard, "键鼠", 30.0).clicked() { // 条件判断
                    self.push_notice("键鼠已由当前窗口接管".into(), theme::success()); // 调用 push_notice
                } // 结束代码块
                if widgets::icon_text_button(ui, icons::Icon::Clipboard, "剪贴板", 30.0).clicked() // 条件判断
                { // 开始代码块
                    self.push_notice( // 调用 push_notice
                        if self.settings.allow_clipboard_text { // 条件判断
                            "剪贴板文本同步已开启".into() // 执行语句
                        } else { // 否则分支
                            "剪贴板同步已在设置中关闭".into() // 执行语句
                        }, // 结束代码块
                        if self.settings.allow_clipboard_text { // 条件判断
                            theme::success() // 字段/参数 theme
                        } else { // 否则分支
                            theme::warning() // 字段/参数 theme
                        }, // 结束代码块
                    ); // 执行语句
                } // 结束代码块
                if widgets::icon_text_button(ui, icons::Icon::File, "文件", 30.0).clicked() { // 条件判断
                    self.file_window_open = true; // 赋值 self.file_window_open
                } // 结束代码块
                if widgets::icon_text_button(ui, icons::Icon::Refresh, "关键帧", 30.0).clicked() // 条件判断
                { // 开始代码块
                    self.command(ControllerCommand::RequestKeyframe); // 调用 command
                } // 结束代码块
                let (fullscreen_icon, fullscreen_label) = if immersive { // 解构绑定变量
                    (icons::Icon::FullscreenExit, "退出全屏") // 执行语句
                } else { // 否则分支
                    (icons::Icon::Fullscreen, "全屏") // 执行语句
                }; // 结束代码块
                if widgets::icon_text_button(ui, fullscreen_icon, fullscreen_label, 30.0).clicked() // 条件判断
                { // 开始代码块
                    self.toggle_remote_fullscreen(ctx); // 调用 toggle_remote_fullscreen
                } // 结束代码块
                if widgets::icon_text_button(ui, icons::Icon::Sliders, "设置", 30.0).clicked() { // 条件判断
                    self.page = Page::Settings; // 赋值 self.page
                } // 结束代码块
            }, // 结束代码块
        ); // 执行语句
        let over_hud = pointer_pos.is_some_and(|pos| blocked_rects.iter().any(|rect| rect.contains(pos))); // 绑定变量 over_hud
        self.apply_remote_cursor_icon(ctx, image_rect, cursor_mode, response.hovered() && !over_hud); // 调用 apply_remote_cursor_icon
        self.handle_input(ctx, image_rect, &blocked_rects); // 调用 handle_input
    } // 结束代码块

    fn file_window(&mut self, ctx: &egui::Context) { // 定义函数 file_window
        if !self.status.is_live() { // 条件判断
            self.file_window_open = false; // 赋值 self.file_window_open
            return; // 返回结果
        } // 结束代码块
        let mut open = self.file_window_open; // 声明可变变量 open
        let frame = Frame::new() // 绑定变量 frame
            .fill(theme::modal_fill()) // 调用方法 fill
            .stroke(Stroke::new(1.0_f32, theme::glass_stroke())) // 调用方法 stroke
            .corner_radius(theme::radius_modal()) // 调用方法 corner_radius
            .inner_margin(Margin::same(18)) // 调用方法 inner_margin
            .shadow(egui::epaint::Shadow { // 调用方法 shadow
                offset: [0, 30], // 字段/参数 offset
                blur: 100, // 字段/参数 blur
                spread: 0, // 字段/参数 spread
                color: Color32::from_black_alpha(168), // 字段/参数 color
            }); // 结束代码块
        egui::Window::new("文件传输") // 字段/参数 egui
            .open(&mut open) // 调用方法 open
            .default_width(600.0) // 调用方法 default_width
            .min_width(520.0) // 调用方法 min_width
            .resizable(true) // 调用方法 resizable
            .frame(frame) // 调用方法 frame
            .show(ctx, |ui| { // 调用方法 show
                if !self.settings.allow_file_transfer { // 条件判断
                    ui.label( // 执行语句
                        RichText::new("文件传输已在「设置」中关闭；启用后重连生效。") // 执行语句
                            .size(11.0) // 调用方法 size
                            .color(theme::warning()), // 调用方法 color
                    ); // 执行语句
                    return; // 返回结果
                } // 结束代码块
                ui.horizontal(|ui| { // 执行语句
                    icons::icon(ui, icons::Icon::Lock, 13.0, theme::success()); // 字段/参数 icons
                    ui.label( // 执行语句
                        RichText::new( // 执行语句
                            "文件内容经当前 Noise 会话加密，单文件上限 4 GiB；被控端需启用接收或共享目录。", // 执行语句
                        ) // 结束代码块
                        .size(10.0) // 调用方法 size
                        .color(theme::text_low()), // 调用方法 color
                    ); // 执行语句
                }); // 结束代码块
                ui.add_space(12.0); // 执行语句
                ui.label(RichText::new("发送本机文件").size(13.0).strong()); // 执行语句
                ui.add_space(6.0); // 执行语句
                egui::Frame::new() // 字段/参数 egui
                    .fill(theme::input_fill()) // 调用方法 fill
                    .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft())) // 调用方法 stroke
                    .corner_radius(12) // 调用方法 corner_radius
                    .inner_margin(Margin::same(10)) // 调用方法 inner_margin
                    .show(ui, |ui| { // 调用方法 show
                        ui.horizontal(|ui| { // 执行语句
                            let width = (ui.available_width() - 94.0).max(240.0); // 绑定变量 width
                            widgets::text_input( // 字段/参数 widgets
                                ui, // 传入或列举 ui
                                &mut self.file_upload_path, // 执行语句
                                "本机文件完整路径", // 执行语句
                                width, // 传入或列举 width
                                FontId::proportional(11.5), // 执行语句
                                false, // 布尔常量值
                            ); // 执行语句
                            if widgets::primary_button( // 条件判断
                                ui, // 传入或列举 ui
                                "发送", // 执行语句
                                84.0, // 执行语句
                                36.0, // 执行语句
                                !self.file_upload_path.trim().is_empty(), // 执行语句
                            ) // 结束代码块
                            .clicked() // 调用方法 clicked
                            { // 开始代码块
                                self.command(ControllerCommand::FileUpload( // 调用 command
                                    std::path::PathBuf::from(self.file_upload_path.trim()), // 字段/参数 std
                                )); // 执行语句
                            } // 结束代码块
                        }); // 结束代码块
                    }); // 结束代码块
                ui.add_space(14.0); // 执行语句
                ui.label(RichText::new("来自被控端的文件").size(13.0).strong()); // 执行语句
                ui.add_space(4.0); // 执行语句
                if self.file_offers.is_empty() { // 条件判断
                    ui.label( // 执行语句
                        RichText::new( // 执行语句
                            "暂无文件提议。被控端以 --share-dir 启动后，文件会出现在这里。", // 执行语句
                        ) // 结束代码块
                        .size(10.0) // 调用方法 size
                        .color(theme::text_low()), // 调用方法 color
                    ); // 执行语句
                } else { // 否则分支
                    let offers = self.file_offers.clone(); // 绑定变量 offers
                    for offer in offers { // 遍历循环
                        egui::Frame::new() // 字段/参数 egui
                            .fill(theme::glass_fill(false)) // 调用方法 fill
                            .corner_radius(9) // 调用方法 corner_radius
                            .inner_margin(Margin::symmetric(10, 7)) // 调用方法 inner_margin
                            .show(ui, |ui| { // 调用方法 show
                                ui.horizontal(|ui| { // 执行语句
                                    icons::icon( // 字段/参数 icons
                                        ui, // 传入或列举 ui
                                        icons::Icon::File, // 字段/参数 icons
                                        13.0, // 执行语句
                                        theme::text_low(), // 字段/参数 theme
                                    ); // 执行语句
                                    ui.label( // 执行语句
                                        RichText::new(format!( // 执行语句
                                            "{} · {}", // 执行语句
                                            offer.name, // 执行语句
                                            human_size(offer.size) // 调用 human_size
                                        )) // 执行语句
                                        .size(11.0), // 调用方法 size
                                    ); // 执行语句
                                    ui.with_layout( // 执行语句
                                        Layout::right_to_left(Align::Center), // 执行语句
                                        |ui| { // 执行语句
                                            if widgets::secondary_button( // 条件判断
                                                ui, "拒绝", 54.0, 26.0, // 执行语句
                                            ) // 结束代码块
                                            .clicked() // 调用方法 clicked
                                            { // 开始代码块
                                                self.command( // 调用 command
                                                    ControllerCommand::FileCancel { // 执行语句
                                                        transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                                                    }, // 结束代码块
                                                ); // 执行语句
                                                self.file_offers.retain(|item| { // 执行语句
                                                    item.transfer_id != offer.transfer_id // 执行语句
                                                }); // 结束代码块
                                            } // 结束代码块
                                            if widgets::primary_button( // 条件判断
                                                ui, "接收", 64.0, 26.0, true, // 执行语句
                                            ) // 结束代码块
                                            .clicked() // 调用方法 clicked
                                            { // 开始代码块
                                                self.command( // 调用 command
                                                    ControllerCommand::FileAccept { // 执行语句
                                                        transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                                                    }, // 结束代码块
                                                ); // 执行语句
                                                self.file_offers.retain(|item| { // 执行语句
                                                    item.transfer_id != offer.transfer_id // 执行语句
                                                }); // 结束代码块
                                            } // 结束代码块
                                        }, // 结束代码块
                                    ); // 执行语句
                                }); // 结束代码块
                            }); // 结束代码块
                        ui.add_space(4.0); // 执行语句
                    } // 结束代码块
                } // 结束代码块
                ui.add_space(12.0); // 执行语句
                ui.label(RichText::new("传输记录").size(13.0).strong()); // 执行语句
                if self.file_transfers.is_empty() { // 条件判断
                    ui.label( // 执行语句
                        RichText::new("暂无传输") // 执行语句
                            .size(10.0) // 调用方法 size
                            .color(theme::text_low()), // 调用方法 color
                    ); // 执行语句
                } // 结束代码块
                for transfer in &self.file_transfers { // 遍历循环
                    let arrow = match transfer.direction { // 绑定变量 arrow
                        FileDirection::Upload => "↑ 发送", // 匹配分支处理
                        FileDirection::Download => "↓ 接收", // 匹配分支处理
                    }; // 结束代码块
                    ui.horizontal(|ui| { // 执行语句
                        ui.label( // 执行语句
                            RichText::new(format!("{} {}", arrow, transfer.name)) // 执行语句
                                .size(11.0), // 调用方法 size
                        ); // 执行语句
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                            let color = if transfer.status == "已完成" { // 绑定变量 color
                                theme::success() // 字段/参数 theme
                            } else if transfer.status.starts_with("失败") { // 否则若满足条件
                                theme::danger() // 字段/参数 theme
                            } else { // 否则分支
                                theme::text_mid() // 字段/参数 theme
                            }; // 结束代码块
                            ui.label( // 执行语句
                                RichText::new(&transfer.status).size(10.0).color(color), // 执行语句
                            ); // 执行语句
                        }); // 结束代码块
                    }); // 结束代码块
                    if transfer.total > 0 { // 条件判断
                        let fraction = // 绑定变量 fraction
                            (transfer.transferred as f32 / transfer.total as f32) // 执行语句
                                .clamp(0.0, 1.0); // 调用方法 clamp
                        let (rect, _) = ui.allocate_exact_size( // 解构绑定变量
                            Vec2::new(ui.available_width(), 14.0), // 执行语句
                            Sense::hover(), // 执行语句
                        ); // 执行语句
                        let bar = Rect::from_min_size( // 绑定变量 bar
                            egui::pos2(rect.left(), rect.center().y - 2.0), // 字段/参数 egui
                            Vec2::new(rect.width(), 4.0), // 执行语句
                        ); // 执行语句
                        ui.painter().rect_filled( // 执行语句
                            bar, // 传入或列举 bar
                            99.0, // 执行语句
                            theme::glass_fill(true), // 字段/参数 theme
                        ); // 执行语句
                        ui.painter().rect_filled( // 执行语句
                            Rect::from_min_size( // 执行语句
                                bar.left_top(), // 执行语句
                                Vec2::new(bar.width() * fraction, 4.0), // 执行语句
                            ), // 结束代码块
                            99.0, // 执行语句
                            theme::accent(), // 字段/参数 theme
                        ); // 执行语句
                        ui.label( // 执行语句
                            RichText::new(format!( // 执行语句
                                "{} / {}", // 执行语句
                                human_size(transfer.transferred), // 调用 human_size
                                human_size(transfer.total) // 调用 human_size
                            )) // 执行语句
                            .font(FontId::monospace(9.0)) // 调用方法 font
                            .color(theme::text_low()), // 调用方法 color
                        ); // 执行语句
                    } // 结束代码块
                } // 结束代码块
                ui.add_space(10.0); // 执行语句
                widgets::divider(ui); // 字段/参数 widgets
                ui.add_space(6.0); // 执行语句
                ui.label( // 执行语句
                    RichText::new("文件与剪贴板数据始终通过端到端加密通道传输。") // 执行语句
                        .size(9.0) // 调用方法 size
                        .color(theme::text_disabled()), // 调用方法 color
                ); // 执行语句
            }); // 结束代码块
        self.file_window_open = open; // 赋值 self.file_window_open
    } // 结束代码块

    #[allow(dead_code)] // 忽略指定编译警告
    fn remote_session_page_legacy(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) { // 定义函数 remote_session_page_legacy
        ui.add_space(6.0); // 执行语句
        ui.horizontal(|ui| { // 执行语句
            ui.label(RichText::new(self.status.label()).size(15.0).strong()); // 执行语句
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                let disconnect = // 绑定变量 disconnect
                    egui::Button::new(RichText::new("断开").size(13.0).color(theme::danger())) // 字段/参数 egui
                        .fill(Color32::from_rgb(42, 24, 30)) // 调用方法 fill
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(86, 44, 52))) // 调用方法 stroke
                        .corner_radius(8); // 调用方法 corner_radius
                if ui.add(disconnect).clicked() { // 条件判断
                    self.disconnect(); // 调用 disconnect
                } // 结束代码块
                if !self.remote.remote_monitors.is_empty() { // 条件判断
                    let current = self // 绑定变量 current
                        .current_monitor() // 调用方法 current_monitor
                        .map(|monitor| format!("显示器 {}", monitor.id)) // 映射转换值
                        .unwrap_or_else(|| "显示器".into()); // 调用方法 unwrap_or_else
                    egui::ComboBox::from_id_salt("monitor-picker") // 字段/参数 egui
                        .selected_text(current) // 调用方法 selected_text
                        .show_ui(ui, |ui| { // 调用方法 show_ui
                            let monitors = self.remote.remote_monitors.clone(); // 绑定变量 monitors
                            for monitor in monitors { // 遍历循环
                                let label = format!( // 绑定变量 label
                                    "显示器 {} · {}×{}", // 执行语句
                                    monitor.id, monitor.width, monitor.height // 执行语句
                                ); // 执行语句
                                if ui // 条件判断
                                    .selectable_label( // 调用方法 selectable_label
                                        self.remote.command_monitor == monitor.id, // 执行语句
                                        label, // 传入或列举 label
                                    ) // 结束代码块
                                    .clicked() // 调用方法 clicked
                                { // 开始代码块
                                    self.remote.command_monitor = monitor.id; // 赋值 self.remote.command_m...
                                    let update = aurora_proto::proto::QualityUpdate { // 绑定变量 update
                                        quality: self.settings.quality, // 字段/参数 quality
                                        max_width: self.settings.max_width, // 字段/参数 max_width
                                        target_fps: self.settings.target_fps, // 字段/参数 target_fps
                                        monitor_id: Some(monitor.id), // 字段/参数 monitor_id
                                    }; // 结束代码块
                                    self.command(ControllerCommand::SetQuality(update)); // 调用 command
                                } // 结束代码块
                            } // 结束代码块
                        }); // 结束代码块
                } // 结束代码块
                ui.label( // 执行语句
                    RichText::new(format!( // 执行语句
                        "{}×{} · {:.0} fps · {}", // 执行语句
                        self.remote.size[0], // 执行语句
                        self.remote.size[1], // 执行语句
                        self.remote.fps_estimate, // 执行语句
                        self.remote // 执行语句
                            .latency_ms // 调用方法 latency_ms
                            .map(|ms| { // 映射转换值
                                let mut text = format!("{ms} ms"); // 声明可变变量 text
                                if let Some(route) = self.route_label() { // 模式匹配条件分支
                                    text.push_str(" · "); // 执行语句
                                    text.push_str(&route); // 执行语句
                                } // 结束代码块
                                text // 执行语句
                            }) // 结束代码块
                            .unwrap_or_else(|| "-- ms".into()) // 调用方法 unwrap_or_else
                    )) // 执行语句
                    .size(11.0) // 调用方法 size
                    .color(theme::text_mid()), // 调用方法 color
                ); // 执行语句
            }); // 结束代码块
        }); // 结束代码块
        ui.add_space(8.0); // 执行语句
        let available = ui.available_size(); // 绑定变量 available
        let (canvas, response) = ui.allocate_exact_size( // 解构绑定变量
            Vec2::new(available.x, (available.y - 42.0).max(200.0)), // 执行语句
            Sense::click_and_drag(), // 执行语句
        ); // 执行语句
        ui.painter() // 执行语句
            .rect_filled(canvas, CornerRadius::same(12), Color32::from_rgb(6, 8, 12)); // 调用方法 rect_filled
        let image_rect = if let Some(rect) = self.paint_remote_picture(ui, canvas, false) { // 绑定变量 image_rect
            rect // 执行语句
        } else { // 否则分支
            let center = canvas.center(); // 绑定变量 center
            ui.painter() // 执行语句
                .circle_stroke(center, 30.0, Stroke::new(2.0_f32, theme::accent_dark())); // 调用方法 circle_stroke
            ui.painter().text( // 执行语句
                center, // 传入或列举 center
                Align2::CENTER_CENTER, // 执行语句
                "等待画面…", // 执行语句
                FontId::proportional(15.0), // 执行语句
                theme::text_mid(), // 字段/参数 theme
            ); // 执行语句
            canvas // 执行语句
        }; // 结束代码块
        let pointer_pos = // 绑定变量 pointer_pos
            ctx.input(|input| input.pointer.hover_pos().or_else(|| input.pointer.interact_pos())); // 执行语句
        let in_active_picture = (response.hovered() || response.dragged()) // 绑定变量 in_active_picture
            && self.remote.has_picture() // 执行语句
            && !ctx.memory(|memory| memory.any_popup_open()) // 执行语句
            && pointer_pos.is_some_and(|pos| image_rect.contains(pos)); // 执行语句
        let cursor_mode = self.current_cursor_mode(in_active_picture); // 绑定变量 cursor_mode
        self.paint_remote_cursor_layer(ui, image_rect, pointer_pos, cursor_mode); // 调用 paint_remote_cursor_layer
        self.apply_remote_cursor_icon(ctx, image_rect, cursor_mode, response.hovered()); // 调用 apply_remote_cursor_icon
        self.handle_input(ctx, image_rect, &[]); // 调用 handle_input
        ui.add_space(4.0); // 执行语句
        ui.horizontal(|ui| { // 执行语句
            ui.label( // 执行语句
                RichText::new(format!( // 执行语句
                    "JPEG {} KiB · {:.1} Mbps", // 执行语句
                    self.remote.jpeg_bytes / 1024, // 执行语句
                    self.remote.bandwidth_kbps / 1000.0 // 执行语句
                )) // 执行语句
                .size(11.0) // 调用方法 size
                .color(theme::text_mid()), // 调用方法 color
            ); // 执行语句
            ui.separator(); // 执行语句
            ui.label( // 执行语句
                RichText::new("鼠标/键盘已接管") // 执行语句
                    .size(11.0) // 调用方法 size
                    .color(theme::success()), // 调用方法 color
            ); // 执行语句
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                if ui.small_button("请求关键帧").clicked() { // 条件判断
                    self.command(ControllerCommand::RequestKeyframe); // 调用 command
                } // 结束代码块
                if ui.small_button("文件传输").clicked() { // 条件判断
                    self.file_window_open = true; // 赋值 self.file_window_open
                } // 结束代码块
            }); // 结束代码块
        }); // 结束代码块
    } // 结束代码块

    #[allow(dead_code)] // 忽略指定编译警告
    fn file_window_legacy(&mut self, ctx: &egui::Context) { // 定义函数 file_window_legacy
        if !self.status.is_live() { // 条件判断
            self.file_window_open = false; // 赋值 self.file_window_open
            return; // 返回结果
        } // 结束代码块
        let mut open = self.file_window_open; // 声明可变变量 open
        egui::Window::new("文件传输") // 字段/参数 egui
            .open(&mut open) // 调用方法 open
            .default_width(520.0) // 调用方法 default_width
            .resizable(true) // 调用方法 resizable
            .show(ctx, |ui| { // 调用方法 show
                if !self.settings.allow_file_transfer { // 条件判断
                    ui.label( // 执行语句
                        RichText::new("文件传输已在「设置」中关闭；启用后重连生效。") // 执行语句
                            .size(12.0) // 调用方法 size
                            .color(theme::warning()), // 调用方法 color
                    ); // 执行语句
                    return; // 返回结果
                } // 结束代码块
                ui.label( // 执行语句
                    RichText::new( // 执行语句
                        "文件内容经当前 Noise 会话加密，单文件上限 4 GiB；被控端需启用文件接收或共享目录。", // 执行语句
                    ) // 结束代码块
                    .size(11.0) // 调用方法 size
                    .color(theme::text_mid()), // 调用方法 color
                ); // 执行语句
                ui.add_space(8.0); // 执行语句
                ui.label(RichText::new("发送本机文件").size(13.0).strong()); // 执行语句
                ui.horizontal(|ui| { // 执行语句
                    ui.add( // 执行语句
                        egui::TextEdit::singleline(&mut self.file_upload_path) // 字段/参数 egui
                            .hint_text("本机文件完整路径") // 调用方法 hint_text
                            .desired_width(360.0), // 调用方法 desired_width
                    ); // 执行语句
                    let send = egui::Button::new("发送"); // 绑定变量 send
                    if ui // 条件判断
                        .add_enabled(!self.file_upload_path.trim().is_empty(), send) // 调用方法 add_enabled
                        .clicked() // 调用方法 clicked
                    { // 开始代码块
                        self.command(ControllerCommand::FileUpload(std::path::PathBuf::from( // 调用 command
                            self.file_upload_path.trim(), // 执行语句
                        ))); // 执行语句
                    } // 结束代码块
                }); // 结束代码块
                ui.add_space(10.0); // 执行语句
                ui.separator(); // 执行语句
                ui.label(RichText::new("来自被控端的文件").size(13.0).strong()); // 执行语句
                if self.file_offers.is_empty() { // 条件判断
                    ui.label( // 执行语句
                        RichText::new( // 执行语句
                            "暂无文件提议。被控端以 --share-dir 启动后，文件会出现在这里。", // 执行语句
                        ) // 结束代码块
                        .size(11.0) // 调用方法 size
                        .color(theme::text_mid()), // 调用方法 color
                    ); // 执行语句
                } else { // 否则分支
                    let offers = self.file_offers.clone(); // 绑定变量 offers
                    for offer in offers { // 遍历循环
                        ui.horizontal(|ui| { // 执行语句
                            ui.label(format!("{} · {}", offer.name, human_size(offer.size))); // 执行语句
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                                if ui.small_button("拒绝").clicked() { // 条件判断
                                    self.command(ControllerCommand::FileCancel { // 调用 command
                                        transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                                    }); // 结束代码块
                                    self.file_offers // 执行语句
                                        .retain(|item| item.transfer_id != offer.transfer_id); // 调用方法 retain
                                } // 结束代码块
                                if ui.small_button("接收").clicked() { // 条件判断
                                    self.command(ControllerCommand::FileAccept { // 调用 command
                                        transfer_id: offer.transfer_id, // 字段/参数 transfer_id
                                    }); // 结束代码块
                                    self.file_offers // 执行语句
                                        .retain(|item| item.transfer_id != offer.transfer_id); // 调用方法 retain
                                } // 结束代码块
                            }); // 结束代码块
                        }); // 结束代码块
                    } // 结束代码块
                } // 结束代码块
                ui.add_space(10.0); // 执行语句
                ui.separator(); // 执行语句
                ui.label(RichText::new("传输记录").size(13.0).strong()); // 执行语句
                if self.file_transfers.is_empty() { // 条件判断
                    ui.label(RichText::new("暂无传输").size(11.0).color(theme::text_mid())); // 执行语句
                } // 结束代码块
                for transfer in &self.file_transfers { // 遍历循环
                    let arrow = match transfer.direction { // 绑定变量 arrow
                        FileDirection::Upload => "↑ 发送", // 匹配分支处理
                        FileDirection::Download => "↓ 接收", // 匹配分支处理
                    }; // 结束代码块
                    ui.horizontal(|ui| { // 执行语句
                        ui.label(RichText::new(format!("{} {}", arrow, transfer.name)).size(12.0)); // 执行语句
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
                            let color = if transfer.status == "已完成" { // 绑定变量 color
                                theme::success() // 字段/参数 theme
                            } else if transfer.status.starts_with("失败") { // 否则若满足条件
                                theme::danger() // 字段/参数 theme
                            } else { // 否则分支
                                theme::text_mid() // 字段/参数 theme
                            }; // 结束代码块
                            ui.label(RichText::new(&transfer.status).size(11.0).color(color)); // 执行语句
                        }); // 结束代码块
                    }); // 结束代码块
                    if transfer.total > 0 { // 条件判断
                        let fraction = // 绑定变量 fraction
                            (transfer.transferred as f32 / transfer.total as f32).clamp(0.0, 1.0); // 执行语句
                        ui.add( // 执行语句
                            egui::ProgressBar::new(fraction) // 字段/参数 egui
                                .text(format!( // 调用方法 text
                                    "{} / {}", // 执行语句
                                    human_size(transfer.transferred), // 调用 human_size
                                    human_size(transfer.total) // 调用 human_size
                                )) // 执行语句
                                .desired_width(f32::INFINITY), // 调用方法 desired_width
                        ); // 执行语句
                    } // 结束代码块
                } // 结束代码块
            }); // 结束代码块
        self.file_window_open = open; // 赋值 self.file_window_open
    } // 结束代码块

    #[allow(dead_code)] // 忽略指定编译警告
    #[cfg(not(target_os = "android"))] // 条件编译属性
    fn share_page_legacy(&mut self, ui: &mut egui::Ui) { // 定义函数 share_page_legacy
        ui.add_space(12.0); // 执行语句
        ui.label(RichText::new("允许远程控制").size(28.0).strong()); // 执行语句
        ui.add_space(4.0); // 执行语句
        ui.label( // 执行语句
            RichText::new("启动后可让另一台设备通过会话码和密码查看并控制本机屏幕。") // 执行语句
                .size(13.0) // 调用方法 size
                .color(theme::text_mid()), // 调用方法 color
        ); // 执行语句
        ui.add_space(20.0); // 执行语句
        ui.columns(2, |columns| { // 执行语句
            Frame::new() // 执行语句
                .fill(theme::panel()) // 调用方法 fill
                .stroke(Stroke::new(1.0_f32, theme::border())) // 调用方法 stroke
                .corner_radius(16) // 调用方法 corner_radius
                .inner_margin(24) // 调用方法 inner_margin
                .show(&mut columns[0], |ui| { // 调用方法 show
                    ui.label( // 执行语句
                        RichText::new("本次会话") // 执行语句
                            .size(12.0) // 调用方法 size
                            .color(theme::text_mid()), // 调用方法 color
                    ); // 执行语句
                    ui.add_space(10.0); // 执行语句
                    ui.label(RichText::new("会话码").size(11.0).color(theme::text_mid())); // 执行语句
                    ui.label( // 执行语句
                        RichText::new(&self.share_code) // 执行语句
                            .font(FontId::monospace(30.0)) // 调用方法 font
                            .color(theme::text_hi()), // 调用方法 color
                    ); // 执行语句
                    ui.add_space(14.0); // 执行语句
                    ui.label(RichText::new("密码").size(11.0).color(theme::text_mid())); // 执行语句
                    let password_display = if self.mask_secrets { // 绑定变量 password_display
                        "••••••••••••".to_string() // 执行语句
                    } else { // 否则分支
                        self.share_password.clone() // 执行语句
                    }; // 结束代码块
                    ui.label( // 执行语句
                        RichText::new(password_display) // 执行语句
                            .font(FontId::monospace(22.0)) // 调用方法 font
                            .color(theme::success()), // 调用方法 color
                    ); // 执行语句
                    ui.add_space(18.0); // 执行语句
                    ui.horizontal(|ui| { // 执行语句
                        if ui.button("复制配对信息").clicked() { // 条件判断
                            let text = format!( // 绑定变量 text
                                "Aurora Desk\n会话码：{}\n密码：{}\n中继：{}", // 执行语句
                                self.share_code, self.share_password, self.settings.relay_url // 执行语句
                            ); // 执行语句
                            ui.ctx().copy_text(text); // 执行语句
                            self.push_notice("配对信息已复制".into(), theme::success()); // 调用 push_notice
                        } // 结束代码块
                        if ui.button("重新生成").clicked() { // 条件判断
                            // 共享始终运行，仅更新会话码
                            self.regenerate_share_code(); // 调用 regenerate_share_code
                        } // 结束代码块
                    }); // 结束代码块
                }); // 结束代码块
            Frame::new() // 执行语句
                .fill(theme::panel()) // 调用方法 fill
                .stroke(Stroke::new(1.0_f32, theme::border())) // 调用方法 stroke
                .corner_radius(16) // 调用方法 corner_radius
                .inner_margin(24) // 调用方法 inner_margin
                .show(&mut columns[1], |ui| { // 调用方法 show
                    ui.label( // 执行语句
                        RichText::new("共享选项") // 执行语句
                            .size(12.0) // 调用方法 size
                            .color(theme::text_mid()), // 调用方法 color
                    ); // 执行语句
                    ui.add_space(10.0); // 执行语句
                    if ui // 条件判断
                        .checkbox(&mut self.settings.allow_input, "允许远程键鼠") // 调用方法 checkbox
                        .changed() // 调用方法 changed
                    { // 开始代码块
                        self.schedule_save(); // 调用 schedule_save
                    } // 结束代码块
                    #[cfg(target_os = "windows")] // 条件编译属性
                    if ui // 条件判断
                        .add(egui::Checkbox::new( // 调用方法 add
                            &mut self.settings.elevate_input, // 执行语句
                            "控制锁屏与管理员窗口（启动 UAC）", // 执行语句
                        )) // 执行语句
                        .on_hover_text( // 调用方法 on_hover_text
                            "程序启动时请求一次 UAC 授权：安装 LocalSystem 安全桌面服务，\
                             并预启动管理员输入助手。授权后可完整显示并远程操作 Win+L 锁屏、\
                             UAC 安全桌面及任务管理器等管理员窗口。拒绝则保持普通权限", // 执行语句
                        ) // 结束代码块
                        .changed() // 调用方法 changed
                    { // 开始代码块
                        self.schedule_save(); // 调用 schedule_save
                    } // 结束代码块
                    if ui // 条件判断
                        .add(egui::Checkbox::new( // 调用方法 add
                            &mut self.settings.allow_clipboard_text, // 执行语句
                            "允许剪贴板文本同步（默认开启）", // 执行语句
                        )) // 执行语句
                        .on_hover_text("仅同步 UTF-8 文本，单次上限 12 KiB；图片剪贴板见下方开关") // 调用方法 on_hover_text
                        .changed() // 调用方法 changed
                    { // 开始代码块
                        self.schedule_save(); // 调用 schedule_save
                    } // 结束代码块
                    if ui // 条件判断
                        .add(egui::Checkbox::new( // 调用方法 add
                            &mut self.settings.allow_clipboard_image, // 执行语句
                            "允许剪贴板图片同步（默认开启）", // 执行语句
                        )) // 执行语句
                        .on_hover_text( // 调用方法 on_hover_text
                            "同步本机剪贴板图片（PNG，最高 4096×4096，压缩后上限 4 MiB）；双向生效", // 执行语句
                        ) // 结束代码块
                        .changed() // 调用方法 changed
                    { // 开始代码块
                        self.schedule_save(); // 调用 schedule_save
                    } // 结束代码块
                    ui.label( // 执行语句
                        RichText::new("剪贴板同步默认开启；重连生效，双向读写本机剪贴板。") // 执行语句
                            .size(11.0) // 调用方法 size
                            .color(theme::text_mid()), // 调用方法 color
                    ); // 执行语句
                    ui.add_space(12.0); // 执行语句
                    ui.label( // 执行语句
                        RichText::new("平台提示") // 执行语句
                            .size(11.0) // 调用方法 size
                            .color(theme::text_mid()), // 调用方法 color
                    ); // 执行语句
                    for line in platform_notes() { // 遍历循环
                        ui.label( // 执行语句
                            RichText::new(format!("· {line}")) // 执行语句
                                .size(11.0) // 调用方法 size
                                .color(theme::text_mid()), // 调用方法 color
                        ); // 执行语句
                    } // 结束代码块
                    ui.add_space(14.0); // 执行语句
                    let state_color = match self.host_status { // 绑定变量 state_color
                        Some(HostStatus::Connected { .. }) => theme::success(), // 构造有值选项
                        Some(HostStatus::Error(_)) => theme::danger(), // 构造有值选项
                        _ => theme::warning(), // 匹配分支处理
                    }; // 结束代码块
                    ui.label( // 执行语句
                        RichText::new(&self.share_message) // 执行语句
                            .size(11.0) // 调用方法 size
                            .color(state_color), // 调用方法 color
                    ); // 执行语句
                }); // 结束代码块
        }); // 结束代码块
        ui.add_space(16.0); // 执行语句
        // 被控端始终运行，显示运行状态
        let text = match &self.host_status { // 绑定变量 text
            Some(HostStatus::Connected { peer }) => format!("主控端 {peer} 已连接"), // 构造有值选项
            Some(HostStatus::Starting) => "被控端启动中…".into(), // 构造有值选项
            Some(HostStatus::WaitingPeer { .. }) => "等待主控端连接…".into(), // 构造有值选项
            _ => "被控端运行中".into(), // 匹配分支处理
        }; // 结束代码块
        let button = egui::Button::new(RichText::new(text).size(14.0).strong()) // 绑定变量 button
            .fill(theme::accent_dark()) // 调用方法 fill
            .corner_radius(10) // 调用方法 corner_radius
            .sense(Sense::hover()) // 调用方法 sense
            .min_size(Vec2::new(220.0, 42.0)); // 调用方法 min_size
        ui.add(button); // 执行语句
    } // 结束代码块

    #[allow(dead_code)] // 忽略指定编译警告
    fn settings_page_legacy(&mut self, ui: &mut egui::Ui) { // 定义函数 settings_page_legacy
        ui.add_space(12.0); // 执行语句
        ui.label(RichText::new("设置").size(28.0).strong()); // 执行语句
        ui.add_space(4.0); // 执行语句
        ui.label( // 执行语句
            RichText::new("这些设置只保存在本机，不会上传。") // 执行语句
                .size(13.0) // 调用方法 size
                .color(theme::text_mid()), // 调用方法 color
        ); // 执行语句
        ui.add_space(20.0); // 执行语句
        Frame::new() // 执行语句
            .fill(theme::panel()) // 调用方法 fill
            .stroke(Stroke::new(1.0_f32, theme::border())) // 调用方法 stroke
            .corner_radius(16) // 调用方法 corner_radius
            .inner_margin(24) // 调用方法 inner_margin
            .show(ui, |ui| { // 调用方法 show
                egui::Grid::new("settings-grid") // 字段/参数 egui
                    .num_columns(2) // 调用方法 num_columns
                    .spacing([28.0, 16.0]) // 调用方法 spacing
                    .show(ui, |ui| { // 调用方法 show
                        ui.label("中继服务器 IP"); // 执行语句
                        if ui // 条件判断
                            .add( // 调用方法 add
                                egui::TextEdit::singleline(&mut self.settings.relay_url) // 字段/参数 egui
                                    .desired_width(360.0), // 调用方法 desired_width
                            ) // 结束代码块
                            .changed() // 调用方法 changed
                        { // 开始代码块
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.end_row(); // 执行语句
                        ui.label("设备名称"); // 执行语句
                        if ui // 条件判断
                            .add( // 调用方法 add
                                egui::TextEdit::singleline(&mut self.settings.display_name) // 字段/参数 egui
                                    .desired_width(360.0), // 调用方法 desired_width
                            ) // 结束代码块
                            .changed() // 调用方法 changed
                        { // 开始代码块
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.end_row(); // 执行语句
                        ui.label("目标帧率"); // 执行语句
                        if ui // 条件判断
                            .add( // 调用方法 add
                                egui::Slider::new( // 字段/参数 egui
                                    &mut self.settings.target_fps, // 执行语句
                                    aurora_client_core::repository::settings_repository::MIN_TARGET_FPS // 字段/参数 aurora_client_core
                                        ..=aurora_client_core::repository::settings_repository::MAX_TARGET_FPS, // 链式调用
                                ) // 结束代码块
                                .suffix(" fps"), // 调用方法 suffix
                            ) // 结束代码块
                            .changed() // 调用方法 changed
                        { // 开始代码块
                            self.schedule_save(); // 调用 schedule_save
                            self.sync_quality(); // 调用 sync_quality
                        } // 结束代码块
                        ui.end_row(); // 执行语句
                        ui.label("断线重连"); // 执行语句
                        if ui // 条件判断
                            .checkbox(&mut self.settings.auto_reconnect, "连接中断后自动重试") // 调用方法 checkbox
                            .changed() // 调用方法 changed
                        { // 开始代码块
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.end_row(); // 执行语句
                        ui.label("文件传输"); // 执行语句
                        if ui // 条件判断
                            .checkbox( // 调用方法 checkbox
                                &mut self.settings.allow_file_transfer, // 执行语句
                                "允许与被控端互传文件（默认开启）", // 执行语句
                            ) // 结束代码块
                            .changed() // 调用方法 changed
                        { // 开始代码块
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.end_row(); // 执行语句
                        ui.label("文件目录"); // 执行语句
                        if ui // 条件判断
                            .add( // 调用方法 add
                                egui::TextEdit::singleline(&mut self.settings.file_download_dir) // 字段/参数 egui
                                    .hint_text("接收文件保存目录") // 调用方法 hint_text
                                    .desired_width(360.0), // 调用方法 desired_width
                            ) // 结束代码块
                            .changed() // 调用方法 changed
                        { // 开始代码块
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.end_row(); // 执行语句
                        ui.label("共享目录"); // 执行语句
                        if ui // 条件判断
                            .add( // 调用方法 add
                                egui::TextEdit::singleline(&mut self.settings.file_share_dir) // 字段/参数 egui
                                    .hint_text("被控时可被下载的目录，留空则不下发文件") // 调用方法 hint_text
                                    .desired_width(360.0), // 调用方法 desired_width
                            ) // 结束代码块
                            .changed() // 调用方法 changed
                        { // 开始代码块
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.end_row(); // 执行语句
                        ui.label("接收配额"); // 执行语句
                        if ui // 条件判断
                            .add( // 调用方法 add
                                egui::Slider::new( // 字段/参数 egui
                                    &mut self.settings.file_receive_quota_gb, // 执行语句
                                    1..=1024, // 执行语句
                                ) // 结束代码块
                                .suffix(" GB"), // 调用方法 suffix
                            ) // 结束代码块
                            .on_hover_text( // 调用方法 on_hover_text
                                "被控端接收文件目录的总量上限；同时始终保留至少 512 MiB 磁盘空间。", // 执行语句
                            ) // 结束代码块
                            .changed() // 调用方法 changed
                        { // 开始代码块
                            self.schedule_save(); // 调用 schedule_save
                        } // 结束代码块
                        ui.end_row(); // 执行语句
                    }); // 结束代码块
            }); // 结束代码块
        ui.add_space(14.0); // 执行语句
        ui.horizontal(|ui| { // 执行语句
            if widgets::primary_button(ui, "保存设置", 130.0, 36.0, true).clicked() { // 条件判断
                self.settings.clamp(); // 执行语句
                self.settings.save(); // 执行语句
                self.push_notice("设置已保存".into(), theme::success()); // 调用 push_notice
            } // 结束代码块
            ui.label( // 执行语句
                RichText::new(format!( // 执行语句
                    "版本 {} · 协议 v{}", // 执行语句
                    env!("CARGO_PKG_VERSION"), // 执行语句
                    aurora_proto::proto::PROTOCOL_VERSION // 字段/参数 aurora_proto
                )) // 执行语句
                .size(11.0) // 调用方法 size
                .color(theme::text_mid()), // 调用方法 color
            ); // 执行语句
        }); // 结束代码块
    } // 结束代码块
} // 结束代码块

impl eframe::App for AuroraApp { // 实现方法或特征
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { // 定义函数 clear_color
        if self.settings.ui_skin == UiSkin::FrostGlass { // 条件判断
            // 允许 Win11 Acrylic 背景材质透过磨砂纹理显现。
            [0.0, 0.0, 0.0, 0.0] // 执行语句
        } else { // 否则分支
            Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32() // 执行语句
        } // 结束代码块
    } // 结束代码块

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) { // 定义函数 update
        self.native_cursor_used_prev_frame = self.native_cursor_used_this_frame; // 赋值 self.native_cursor_us...
        self.native_cursor_used_this_frame = false; // 赋值 self.native_cursor_us...
        self.sync_window_state(); // 调用 sync_window_state
        #[cfg(not(target_os = "android"))] // 条件编译属性
        self.fit_window_to_monitor(ctx); // 调用 fit_window_to_monitor
        self.handle_close_request(ctx); // 调用 handle_close_request
        self.drain_background_commands(ctx); // 调用 drain_background_commands
        self.poll_relay_test(); // 调用 poll_relay_test
        self.poll_relay_health(); // 调用 poll_relay_health
        #[cfg(not(target_os = "android"))] // 条件编译属性
        self.poll_tray_events(ctx); // 调用 poll_tray_events
        if self.quit_requested { // 条件判断
            self.native_cursor.clear_active(); // 执行语句
            return; // 返回结果
        } // 结束代码块
        if self.relay_setup_needed { // 条件判断
            self.native_cursor.clear_active(); // 执行语句
            self.show_relay_setup_dialog(ctx); // 调用 show_relay_setup_dialog
            return; // 返回结果
        } // 结束代码块
        let mut appearance_changed = false; // 声明可变变量 appearance_changed
        if self.settings.ui_skin != self.applied_skin { // 条件判断
            self.applied_skin = self.settings.ui_skin; // 赋值 self.applied_skin
            theme::set_active_skin_and_refresh(ctx, self.applied_skin); // 字段/参数 theme
            self.schedule_save(); // 调用 schedule_save
            appearance_changed = true; // 赋值 appearance_changed
        } // 结束代码块
        if self.settings.ui_material != self.applied_material { // 条件判断
            self.applied_material = self.settings.ui_material; // 赋值 self.applied_material
            self.schedule_save(); // 调用 schedule_save
            appearance_changed = true; // 赋值 appearance_changed
        } // 结束代码块
        if appearance_changed { // 条件判断
            if let Some(hwnd) = self.window_hwnd { // 模式匹配条件分支
                theme::set_window_material(hwnd, self.applied_material, self.applied_skin); // 字段/参数 theme
            } // 结束代码块
        } // 结束代码块
        self.drain_events(ctx); // 调用 drain_events
        #[cfg(not(target_os = "android"))] // 条件编译属性
        self.poll_host(); // 调用 poll_host
        self.enforce_connect_timeout(); // 调用 enforce_connect_timeout
        if let Some(dirty) = self.settings_dirty_since { // 模式匹配条件分支
            if dirty.elapsed() > Duration::from_millis(700) { // 条件判断
                self.save_settings_now(); // 调用 save_settings_now
            } // 结束代码块
        } // 结束代码块
        if ctx.input(|input| { // 条件判断
            input.modifiers.ctrl // 执行语句
                && input.modifiers.alt // 执行语句
                && input.modifiers.shift // 执行语句
                && input.key_pressed(egui::Key::Q) // 执行语句
        }) { // 执行语句
            self.disconnect(); // 调用 disconnect
        } // 结束代码块

        let remote_live = self.page == Page::Connect && self.status.is_live(); // 绑定变量 remote_live
        // 会话结束（断开、远端关机、超时）时，绝不能让操作者滞留在无边框
        // 全屏窗口中。
        if self.remote_fullscreen && !remote_live { // 条件判断
            self.set_remote_fullscreen(ctx, false); // 调用 set_remote_fullscreen
        } // 结束代码块
        if remote_live // 条件判断
            && ctx.input(|input| { // 执行语句
                input.modifiers.ctrl // 执行语句
                    && input.modifiers.alt // 执行语句
                    && input.modifiers.shift // 执行语句
                    && input.key_pressed(egui::Key::F) // 执行语句
            }) // 结束代码块
        { // 开始代码块
            self.toggle_remote_fullscreen(ctx); // 调用 toggle_remote_fullscreen
        } // 结束代码块
        let immersive = self.remote_fullscreen && remote_live; // 绑定变量 immersive

        if !immersive { // 条件判断
            match self.settings.ui_skin { // 模式匹配分支
                UiSkin::StarMist => self // 匹配分支处理
                    .star_mist_background // 调用方法 star_mist_background
                    .paint(ctx, self.settings.ui_material), // 调用方法 paint
                UiSkin::FrostGlass => self.frost_background.paint(ctx, self.settings.ui_material), // 匹配分支处理
            } // 结束代码块
        } // 结束代码块

        if !immersive { // 条件判断
            egui::TopBottomPanel::top("top-bar") // 字段/参数 egui
                .exact_height(64.0) // 调用方法 exact_height
                .frame( // 调用方法 frame
                    Frame::new() // 执行语句
                        .fill(theme::top_bar_fill()) // 调用方法 fill
                        .inner_margin(Margin::symmetric(22, 10)), // 调用方法 inner_margin
                ) // 结束代码块
                .show(ctx, |ui| self.top_bar(ui)); // 调用方法 show
        } // 结束代码块
        egui::CentralPanel::default() // 字段/参数 egui
            .frame( // 调用方法 frame
                Frame::new() // 执行语句
                    .fill(if immersive { // 调用方法 fill
                        Color32::BLACK // 执行语句
                    } else { // 否则分支
                        Color32::TRANSPARENT // 执行语句
                    }) // 结束代码块
                    .inner_margin(if immersive { // 调用方法 inner_margin
                        Margin::ZERO // 执行语句
                    } else { // 否则分支
                        Margin { // 构造或分支 Margin
                            left: 30, // 字段/参数 left
                            right: 30, // 字段/参数 right
                            top: 10, // 字段/参数 top
                            bottom: 10, // 字段/参数 bottom
                        } // 结束代码块
                    }), // 执行语句
            ) // 结束代码块
            .show(ctx, |ui| { // 调用方法 show
                // 小窗/小屏时连接与帮助页整体滚动；设置页自身带滚动区，
                // 不套外层滚动，避免嵌套滚动冲突。
                let scrollable = // 绑定变量 scrollable
                    !remote_live && self.page != Page::Settings && ui.available_height() < 620.0; // 执行语句
                if scrollable { // 条件判断
                    egui::ScrollArea::vertical() // 字段/参数 egui
                        .auto_shrink([false, false]) // 调用方法 auto_shrink
                        .show(ui, |ui| match self.page { // 调用方法 show
                            Page::Connect => self.connect_page(ui, ctx), // 匹配分支处理
                            Page::Settings => self.settings_page(ui), // 匹配分支处理
                            Page::Help => self.help_page(ui), // 匹配分支处理
                        }); // 结束代码块
                } else { // 否则分支
                    match self.page { // 模式匹配分支
                        Page::Connect => self.connect_page(ui, ctx), // 匹配分支处理
                        Page::Settings => self.settings_page(ui), // 匹配分支处理
                        Page::Help => self.help_page(ui), // 匹配分支处理
                    } // 结束代码块
                } // 结束代码块
            }); // 结束代码块
        self.file_window(ctx); // 调用 file_window
        self.quit_dialog(ctx); // 调用 quit_dialog
        self.publish_ui_snapshot(false); // 调用 publish_ui_snapshot

        let hidden = !self.native_window_visible(); // 绑定变量 hidden
        let refresh_ms = if self.status.is_live() { // 绑定变量 refresh_ms
            // 解码后的帧本身已会请求重绘；周期性定时器仅在远端画面静止时刷新
            // 空闲 HUD 数值（帧率/延迟读数），因此实时会话不再按目标帧率
            // 空转重绘而白白消耗 CPU。
            if hidden { // 条件判断
                500 // 执行语句
            } else { // 否则分支
                250 // 执行语句
            } // 结束代码块
        } else if matches!( // 否则若满足条件
            self.status, // 执行语句
            ControllerStatus::Connecting // 执行语句
                | ControllerStatus::WaitingPeer // 执行语句
                | ControllerStatus::Authenticating // 执行语句
                | ControllerStatus::Reconnecting { .. } // 执行语句
        ) { // 执行语句
            120 // 执行语句
        } else if hidden || self.background_config.web_ui_enabled { // 否则若满足条件
            350 // 执行语句
        } else { // 否则分支
            1000 // 执行语句
        }; // 结束代码块
        if !self.native_cursor_used_this_frame { // 条件判断
            self.native_cursor.clear_active(); // 执行语句
        } // 结束代码块
        if let Some(session) = self.session.as_ref() { // 模式匹配条件分支
            session.set_native_cursor_active(self.native_cursor_used_this_frame); // 执行语句
        } // 结束代码块
        ctx.request_repaint_after(Duration::from_millis(refresh_ms)); // 执行语句
    } // 结束代码块

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) { // 定义函数 on_exit
        self.native_cursor.clear_cache(); // 执行语句
        self.disconnect(); // 调用 disconnect
        #[cfg(not(target_os = "android"))] // 条件编译属性
        self.stop_host(); // 调用 stop_host
        self.settings.save(); // 执行语句
    } // 结束代码块
} // 结束代码块

impl Drop for AuroraApp { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        self.password_input.zeroize(); // 执行语句
        self.share_password.zeroize(); // 执行语句
        self.share_password_draft.zeroize(); // 执行语句
    } // 结束代码块
} // 结束代码块

fn replace_secret(target: &mut String, next: String) { // 定义函数 replace_secret
    target.zeroize(); // 执行语句
    *target = next; // 赋值 *target
} // 结束代码块

fn parse_mouse_button(name: &str) -> Option<MouseButton> { // 定义函数 parse_mouse_button
    match name.to_ascii_lowercase().as_str() { // 模式匹配分支
        "left" => Some(MouseButton::Left), // 匹配分支处理
        "right" => Some(MouseButton::Right), // 匹配分支处理
        "middle" => Some(MouseButton::Middle), // 匹配分支处理
        _ => None, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

fn parse_mouse_action(name: &str) -> Option<MouseEventKind> { // 定义函数 parse_mouse_action
    match name.to_ascii_lowercase().as_str() { // 模式匹配分支
        "down" => Some(MouseEventKind::Down), // 匹配分支处理
        "up" => Some(MouseEventKind::Up), // 匹配分支处理
        _ => None, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

fn combined_share_text(code: &str, password: &str) -> String { // 定义函数 combined_share_text
    format!("会话码：{code}\n密码：{password}") // 格式化字符串
} // 结束代码块

/// 从粘贴的共享卡片文本中提取会话码与密码。支持 [`combined_share_text`] 生成
/// 的格式、旧版"配对信息"格式，以及纯 "CODE PASSWORD" 组合。
fn parse_share_pair(text: &str) -> Option<(String, String)> { // 定义函数 parse_share_pair
    let text = text.trim(); // 绑定变量 text
    if text.is_empty() { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let mut code = labeled_pair_value(text, &["会话码", "session code", "code"]) // 声明可变变量 code
        .and_then(|value| aurora_proto::proto::normalize_code(&value).ok()); // 映射转换值
    let mut password = labeled_pair_raw_value(text, &["密码", "password", "pass"]); // 声明可变变量 password
    if code.is_none() || password.is_none() { // 条件判断
        let tokens: Vec<&str> = text // 绑定变量 tokens
            .split(|c: char| { // 调用方法 split
                c.is_whitespace() // 执行语句
                    || matches!(c, '，' | ',' | '；' | ';' | '|' | '/' | '\\' | '：' | ':') // 执行语句
            }) // 结束代码块
            .filter(|token| !token.is_empty()) // 按条件过滤
            .collect(); // 收集为集合
        if code.is_none() { // 条件判断
            code = tokens // 赋值 code
                .iter() // 调用方法 iter
                .find_map(|token| aurora_proto::proto::normalize_code(token).ok()); // 调用方法 find_map
        } // 结束代码块
        if password.is_none() { // 条件判断
            if let Some(code_value) = code.as_deref() { // 模式匹配条件分支
                if let Some(idx) = tokens // 模式匹配条件分支
                    .iter() // 调用方法 iter
                    .position(|token| aurora_proto::proto::normalize_code(token).ok().as_deref() == Some(code_value)) // 调用方法 position
                { // 开始代码块
                    if idx + 1 < tokens.len() { // 条件判断
                        password = Some(tokens[idx + 1..].join(" ")); // 赋值 password
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    let code = code?; // 绑定变量 code
    let password = password?; // 绑定变量 password
    if aurora_proto::proto::normalize_code(&password).ok().as_deref() == Some(code.as_str()) // 条件判断
        && password.len() <= 16 // 执行语句
    { // 开始代码块
        return None; // 返回结果
    } // 结束代码块
    Some((code, password)) // 构造有值选项
} // 结束代码块

fn labeled_pair_raw_value(text: &str, labels: &[&str]) -> Option<String> { // 定义函数 labeled_pair_raw_value
    for line in text.lines() { // 遍历循环
        let lower = line.to_ascii_lowercase(); // 绑定变量 lower
        for label in labels { // 遍历循环
            let needle = label.to_ascii_lowercase(); // 绑定变量 needle
            let Some(index) = lower.find(&needle) else { // 绑定变量 Some
                continue; // 跳过本轮继续循环
            }; // 结束代码块
            let rest = &line[index + label.len()..]; // 绑定变量 rest
            let rest = rest.trim_start_matches(|c: char| { // 绑定变量 rest
                c.is_whitespace() || matches!(c, ':' | '：' | '=' | '＝') // 执行语句
            }); // 结束代码块
            return Some(rest.trim().to_string()); // 返回结果
        } // 结束代码块
    } // 结束代码块
    None // 空选项值
} // 结束代码块

fn labeled_pair_value(text: &str, labels: &[&str]) -> Option<String> { // 定义函数 labeled_pair_value
    for line in text.lines() { // 遍历循环
        let lower = line.to_ascii_lowercase(); // 绑定变量 lower
        for label in labels { // 遍历循环
            let needle = label.to_ascii_lowercase(); // 绑定变量 needle
            let Some(index) = lower.find(&needle) else { // 绑定变量 Some
                continue; // 跳过本轮继续循环
            }; // 结束代码块
            let rest = &line[index + label.len()..]; // 绑定变量 rest
            let rest = rest.trim_start_matches(|c: char| { // 绑定变量 rest
                c.is_whitespace() || matches!(c, ':' | '：' | '=' | '＝') // 执行语句
            }); // 结束代码块
            let value = rest // 绑定变量 value
                .split(|c: char| c.is_whitespace() || matches!(c, '，' | ',' | '；' | ';')) // 调用方法 split
                .next() // 调用方法 next
                .unwrap_or("") // 调用方法 unwrap_or
                .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-'); // 调用方法 trim_matches
            if !value.is_empty() { // 条件判断
                return Some(value.to_string()); // 返回结果
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    None // 空选项值
} // 结束代码块

fn ui_command_name(command: &UiCommand) -> &'static str { // 定义函数 ui_command_name
    match command { // 模式匹配分支
        UiCommand::ShowWindow => "show_window", // 匹配分支处理
        UiCommand::HideWindow => "hide_window", // 匹配分支处理
        UiCommand::ToggleWindow => "toggle_window", // 匹配分支处理
        UiCommand::Quit => "quit", // 匹配分支处理
        UiCommand::SaveSettings { .. } => "save_settings", // 匹配分支处理
        UiCommand::ShareStart => "share_start", // 匹配分支处理
        UiCommand::ShareStop => "share_stop", // 匹配分支处理
        UiCommand::ShareRegenerate => "share_regenerate", // 匹配分支处理
        UiCommand::Connect { .. } => "connect", // 匹配分支处理
        UiCommand::Disconnect => "disconnect", // 匹配分支处理
        UiCommand::SelectMonitor { .. } => "select_monitor", // 匹配分支处理
        UiCommand::RequestKeyframe => "request_keyframe", // 匹配分支处理
        UiCommand::PointerMove { .. } => "pointer_move", // 匹配分支处理
        UiCommand::MouseButton { .. } => "mouse_button", // 匹配分支处理
        UiCommand::Wheel { .. } => "wheel", // 匹配分支处理
        UiCommand::Key { .. } => "key", // 匹配分支处理
        UiCommand::TextInput { .. } => "text_input", // 匹配分支处理
    } // 结束代码块
} // 结束代码块

fn initial_page() -> Page { // 定义函数 initial_page
    match std::env::var("AURORA_START_PAGE").as_deref() { // 模式匹配分支
        Ok("settings") => Page::Settings, // 返回成功结果
        _ => Page::Connect, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

#[allow(dead_code)] // 忽略指定编译警告
fn column_width(ui: &egui::Ui) -> f32 { // 定义函数 column_width
    (ui.available_width() - 4.0).max(80.0) // 执行语句
} // 结束代码块

fn human_size(bytes: u64) -> String { // 定义函数 human_size
    const KIB: f64 = 1024.0; // 定义常量 KIB
    const MIB: f64 = KIB * 1024.0; // 定义常量 MIB
    const GIB: f64 = MIB * 1024.0; // 定义常量 GIB
    let value = bytes as f64; // 绑定变量 value
    if value >= GIB { // 条件判断
        format!("{:.2} GiB", value / GIB) // 格式化字符串
    } else if value >= MIB { // 否则若满足条件
        format!("{:.1} MiB", value / MIB) // 格式化字符串
    } else if value >= KIB { // 否则若满足条件
        format!("{:.1} KiB", value / KIB) // 格式化字符串
    } else { // 否则分支
        format!("{bytes} B") // 格式化字符串
    } // 结束代码块
} // 结束代码块

fn platform_notes() -> Vec<&'static str> { // 定义函数 platform_notes
    if cfg!(target_os = "windows") { // 条件判断
        vec![ // 执行语句
            "Windows 采集通常无需额外授权", // 执行语句
            "程序启动时通过 UAC 安装 LocalSystem 安全桌面服务", // 执行语句
            "Win+L 锁屏、UAC 安全桌面与管理员窗口均可完整显示和远程键鼠操作", // 执行语句
        ] // 结束代码块
    } else if cfg!(target_os = "macos") { // 否则若满足条件
        vec![ // 执行语句
            "程序启动时统一请求「屏幕录制」与「辅助功能」权限", // 执行语句
            "运行期间不会再次请求这两项授权；变更后请重启应用", // 执行语句
        ] // 结束代码块
    } else { // 否则分支
        vec![ // 执行语句
            "远程键鼠需要从图形桌面登录到 X11 会话", // 执行语句
            "Wayland 的屏幕采集取决于合成器", // 执行语句
        ] // 结束代码块
    } // 结束代码块
} // 结束代码块

fn security_badge(ui: &mut egui::Ui) { // 定义函数 security_badge
    let (rect, _) = ui.allocate_exact_size(Vec2::new(148.0, 32.0), Sense::hover()); // 解构绑定变量
    ui.painter() // 执行语句
        .rect_filled(rect, 99.0, theme::glass_fill(false)); // 调用方法 rect_filled
    ui.painter().rect_stroke( // 执行语句
        rect, // 传入或列举 rect
        99.0, // 执行语句
        Stroke::new(1.0_f32, theme::glass_stroke_soft()), // 执行语句
        egui::StrokeKind::Inside, // 字段/参数 egui
    ); // 执行语句
    icons::paint( // 字段/参数 icons
        ui.painter(), // 执行语句
        Rect::from_center_size( // 执行语句
            egui::pos2(rect.left() + 18.0, rect.center().y), // 字段/参数 egui
            Vec2::splat(13.0), // 执行语句
        ), // 结束代码块
        icons::Icon::Shield, // 字段/参数 icons
        theme::success(), // 字段/参数 theme
        1.4, // 执行语句
    ); // 执行语句
    ui.painter().text( // 执行语句
        egui::pos2(rect.left() + 31.0, rect.top() + 7.0), // 字段/参数 egui
        Align2::LEFT_TOP, // 执行语句
        "NOISE XX", // 执行语句
        FontId::proportional(8.5), // 执行语句
        theme::success(), // 字段/参数 theme
    ); // 执行语句
    ui.painter().text( // 执行语句
        egui::pos2(rect.left() + 31.0, rect.top() + 18.0), // 字段/参数 egui
        Align2::LEFT_TOP, // 执行语句
        "ChaCha20-Poly1305", // 执行语句
        FontId::proportional(8.0), // 执行语句
        theme::text_low(), // 字段/参数 theme
    ); // 执行语句
} // 结束代码块

/// 极简 Markdown 渲染：标题、列表、编号、代码块、表格行（等宽原文）与
/// 行内 `code` / **加粗**。仅服务于内嵌文档，不追求完整 Markdown 兼容。
fn md_view(ui: &mut egui::Ui, text: &str) { // 定义函数 md_view
    let mut fence: Option<String> = None; // 声明可变变量 fence
    for raw in text.lines() { // 遍历循环
        let line = raw.trim_end(); // 绑定变量 line
        if let Some(buffer) = &mut fence { // 模式匹配条件分支
            if line.trim() == "```" { // 条件判断
                let content = std::mem::take(buffer); // 绑定变量 content
                fence = None; // 赋值 fence
                md_code_block(ui, &content); // 调用 md_code_block
            } else { // 否则分支
                buffer.push('\n'); // 执行语句
                buffer.push_str(line); // 执行语句
            } // 结束代码块
            continue; // 跳过本轮继续循环
        } // 结束代码块
        if line.trim() == "```" { // 条件判断
            fence = Some(String::new()); // 赋值 fence
        } else if line.is_empty() { // 否则若满足条件
            ui.add_space(3.0); // 执行语句
        } else if let Some(heading) = line.strip_prefix("### ") { // 否则若满足条件
            ui.add_space(8.0); // 执行语句
            md_spans(ui, heading, 13.0, theme::text_hi(), true); // 调用 md_spans
        } else if let Some(heading) = line.strip_prefix("## ") { // 否则若满足条件
            ui.add_space(10.0); // 执行语句
            md_spans(ui, heading, 15.5, theme::text_hi(), true); // 调用 md_spans
        } else if let Some(heading) = line.strip_prefix("# ") { // 否则若满足条件
            ui.add_space(12.0); // 执行语句
            md_spans(ui, heading, 18.0, theme::accent_ice(), true); // 调用 md_spans
        } else if let Some(body) = line.strip_prefix("- ") { // 否则若满足条件
            ui.horizontal_wrapped(|ui| { // 执行语句
                ui.spacing_mut().item_spacing.x = 1.0; // 赋值 ui.spacing_mut().item...
                ui.label( // 执行语句
                    RichText::new("· ") // 执行语句
                        .size(11.5) // 调用方法 size
                        .strong() // 调用方法 strong
                        .color(theme::accent()), // 调用方法 color
                ); // 执行语句
                md_spans(ui, body, 11.5, theme::text_hi(), false); // 调用 md_spans
            }); // 结束代码块
        } else if line == "---" { // 否则若满足条件
            ui.add_space(2.0); // 执行语句
            ui.separator(); // 执行语句
            ui.add_space(2.0); // 执行语句
        } else if line.trim_start().starts_with('|') { // 否则若满足条件
            ui.horizontal_wrapped(|ui| { // 执行语句
                ui.label( // 执行语句
                    RichText::new(line) // 执行语句
                        .monospace() // 调用方法 monospace
                        .size(10.0) // 调用方法 size
                        .color(theme::text_mid()), // 调用方法 color
                ); // 执行语句
            }); // 结束代码块
        } else if let Some((number, rest)) = line.split_once(". ").filter(|(number, _)| { // 否则若满足条件
            !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit()) // 执行语句
        }) { // 执行语句
            ui.horizontal_wrapped(|ui| { // 执行语句
                ui.spacing_mut().item_spacing.x = 1.0; // 赋值 ui.spacing_mut().item...
                ui.label( // 执行语句
                    RichText::new(format!("{number} ")) // 执行语句
                        .monospace() // 调用方法 monospace
                        .size(11.0) // 调用方法 size
                        .color(theme::accent()), // 调用方法 color
                ); // 执行语句
                md_spans(ui, rest, 11.5, theme::text_hi(), false); // 调用 md_spans
            }); // 结束代码块
        } else { // 否则分支
            ui.horizontal_wrapped(|ui| { // 执行语句
                md_spans(ui, line, 11.5, theme::text_hi(), false); // 调用 md_spans
            }); // 结束代码块
        } // 结束代码块
    } // 结束代码块
    if let Some(content) = fence { // 模式匹配条件分支
        md_code_block(ui, &content); // 调用 md_code_block
    } // 结束代码块
} // 结束代码块

/// 在当前布局中逐段输出行内文本：`code`、**加粗** 与普通文本。
fn md_spans(ui: &mut egui::Ui, line: &str, size: f32, color: Color32, heading: bool) { // 定义函数 md_spans
    ui.spacing_mut().item_spacing.x = 0.0; // 赋值 ui.spacing_mut().item...
    for (index, segment) in line.split('`').enumerate() { // 遍历循环
        if index % 2 == 1 { // 条件判断
            ui.label( // 执行语句
                RichText::new(segment) // 执行语句
                    .monospace() // 调用方法 monospace
                    .size(size) // 调用方法 size
                    .color(theme::accent_ice()), // 调用方法 color
            ); // 执行语句
            continue; // 跳过本轮继续循环
        } // 结束代码块
        let mut rest = segment; // 声明可变变量 rest
        loop { // 持续循环
            let Some(start) = rest.find("**") else { // 绑定变量 Some
                if !rest.is_empty() { // 条件判断
                    let text = RichText::new(rest).size(size).color(color); // 绑定变量 text
                    ui.label(if heading { text.strong() } else { text }); // 执行语句
                } // 结束代码块
                break; // 跳出循环
            }; // 结束代码块
            if !rest[..start].is_empty() { // 条件判断
                let text = RichText::new(&rest[..start]).size(size).color(color); // 绑定变量 text
                ui.label(if heading { text.strong() } else { text }); // 执行语句
            } // 结束代码块
            rest = &rest[start + 2..]; // 赋值 rest
            match rest.find("**") { // 模式匹配分支
                Some(end) => { // 构造有值选项
                    ui.label( // 执行语句
                        RichText::new(&rest[..end]) // 执行语句
                            .size(size) // 调用方法 size
                            .strong() // 调用方法 strong
                            .color(theme::accent()), // 调用方法 color
                    ); // 执行语句
                    rest = &rest[end + 2..]; // 赋值 rest
                } // 结束代码块
                None => { // 匹配分支处理
                    let text = RichText::new(rest).size(size).color(color); // 绑定变量 text
                    ui.label(if heading { text.strong() } else { text }); // 执行语句
                    break; // 跳出循环
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn md_code_block(ui: &mut egui::Ui, content: &str) { // 定义函数 md_code_block
    Frame::new() // 执行语句
        .fill(theme::panel()) // 调用方法 fill
        .stroke(Stroke::new(1.0_f32, theme::border())) // 调用方法 stroke
        .corner_radius(8) // 调用方法 corner_radius
        .inner_margin(Margin::symmetric(10, 8)) // 调用方法 inner_margin
        .show(ui, |ui| { // 调用方法 show
            ui.label( // 执行语句
                RichText::new(content.trim_end()) // 执行语句
                    .monospace() // 调用方法 monospace
                    .size(10.0) // 调用方法 size
                    .color(theme::text_mid()), // 调用方法 color
            ); // 执行语句
        }); // 结束代码块
    ui.add_space(4.0); // 执行语句
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
fn code_groups(code: &str) -> Vec<String> { // 定义函数 code_groups
    let parts: Vec<&str> = code.split('-').filter(|part| !part.is_empty()).collect(); // 绑定变量 parts
    if parts.len() == 3 { // 条件判断
        return parts.into_iter().map(str::to_string).collect(); // 返回结果
    } // 结束代码块
    let clean: String = code // 绑定变量 clean
        .chars() // 调用方法 chars
        .filter(|ch| ch.is_ascii_alphanumeric()) // 按条件过滤
        .collect(); // 收集为集合
    let chunk = clean.len().div_ceil(3).max(1); // 绑定变量 chunk
    let mut groups = Vec::new(); // 声明可变变量 groups
    for piece in clean.as_bytes().chunks(chunk) { // 遍历循环
        groups.push(String::from_utf8_lossy(piece).to_string()); // 执行语句
    } // 结束代码块
    while groups.len() < 3 { // 条件循环
        groups.push("—".into()); // 执行语句
    } // 结束代码块
    groups.truncate(3); // 执行语句
    groups // 执行语句
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
fn paint_path_visual(ui: &mut egui::Ui, active: bool) { // 定义函数 paint_path_visual
    let width = ui.available_width(); // 绑定变量 width
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 46.0), Sense::hover()); // 解构绑定变量
    let y = rect.top() + 15.0; // 绑定变量 y
    let left = rect.left() + 34.0; // 绑定变量 left
    let mid = rect.center().x; // 绑定变量 mid
    let right = rect.right() - 34.0; // 绑定变量 right
    let line = if active { // 绑定变量 line
        Color32::from_rgba_unmultiplied( // 执行语句
            theme::success().r(), // 字段/参数 theme
            theme::success().g(), // 字段/参数 theme
            theme::success().b(), // 字段/参数 theme
            105, // 执行语句
        ) // 结束代码块
    } else { // 否则分支
        theme::glass_stroke() // 字段/参数 theme
    }; // 结束代码块
    ui.painter().line_segment( // 执行语句
        [egui::pos2(left, y), egui::pos2(right, y)], // 执行语句
        Stroke::new(1.0_f32, line), // 执行语句
    ); // 执行语句
    for (x, label) in [(left, "中继"), (mid, "Noise 加密"), (right, "本机屏幕")] { // 遍历循环
        ui.painter().circle_filled(egui::pos2(x, y), 3.5, line); // 执行语句
        ui.painter() // 执行语句
            .circle_stroke(egui::pos2(x, y), 6.0, Stroke::new(1.0_f32, line)); // 调用方法 circle_stroke
        ui.painter().text( // 执行语句
            egui::pos2(x, y + 22.0), // 字段/参数 egui
            Align2::CENTER_CENTER, // 执行语句
            label, // 传入或列举 label
            FontId::proportional(8.5), // 执行语句
            if active { // 条件判断
                theme::text_mid() // 字段/参数 theme
            } else { // 否则分支
                theme::text_disabled() // 字段/参数 theme
            }, // 结束代码块
        ); // 执行语句
    } // 结束代码块
} // 结束代码块

fn paint_hud_panel(ui: &egui::Ui, rect: Rect) { // 定义函数 paint_hud_panel
    ui.painter() // 执行语句
        .rect_filled(rect, 12.0, theme::tokens().top_bar_fill); // 调用方法 rect_filled
    ui.painter().rect_stroke( // 执行语句
        rect, // 传入或列举 rect
        12.0, // 执行语句
        Stroke::new(1.0_f32, theme::glass_stroke()), // 执行语句
        egui::StrokeKind::Inside, // 字段/参数 egui
    ); // 执行语句
} // 结束代码块

fn settings_group( // 定义函数 settings_group
    ui: &mut egui::Ui, // 字段/参数 ui
    title: &str, // 字段/参数 title
    icon: icons::Icon, // 字段/参数 icon
    add_contents: impl FnOnce(&mut egui::Ui), // 字段/参数 add_contents
) { // 执行语句
    glass::panel(ui, false, |ui| { // 字段/参数 glass
        ui.horizontal(|ui| { // 执行语句
            icons::icon(ui, icon, 14.0, theme::accent()); // 字段/参数 icons
            ui.label(RichText::new(title).size(14.0).strong()); // 执行语句
        }); // 结束代码块
        ui.add_space(6.0); // 执行语句
        widgets::divider(ui); // 字段/参数 widgets
        ui.add_space(6.0); // 执行语句
        add_contents(ui); // 调用 add_contents
    }); // 结束代码块
} // 结束代码块

fn settings_row( // 定义函数 settings_row
    ui: &mut egui::Ui, // 字段/参数 ui
    label: &str, // 字段/参数 label
    hint: &str, // 字段/参数 hint
    control: impl FnOnce(&mut egui::Ui) -> bool, // 字段/参数 control
) -> bool { // 执行语句
    let mut changed = false; // 声明可变变量 changed
    ui.horizontal(|ui| { // 执行语句
        ui.set_min_height(30.0); // 执行语句
        ui.vertical(|ui| { // 执行语句
            ui.label(RichText::new(label).size(11.5).color(theme::text_hi())); // 执行语句
            if !hint.is_empty() { // 条件判断
                ui.label(RichText::new(hint).size(9.0).color(theme::text_disabled())); // 执行语句
            } // 结束代码块
        }); // 结束代码块
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
            changed = control(ui); // 赋值 changed
        }); // 结束代码块
    }); // 结束代码块
    ui.add_space(2.0); // 执行语句
    changed // 执行语句
} // 结束代码块

fn settings_text_row( // 定义函数 settings_text_row
    ui: &mut egui::Ui, // 字段/参数 ui
    label: &str, // 字段/参数 label
    hint: &str, // 字段/参数 hint
    value: &mut String, // 字段/参数 value
    placeholder: &str, // 字段/参数 placeholder
    width: f32, // 字段/参数 width
) -> bool { // 执行语句
    settings_row(ui, label, hint, |ui| { // 调用 settings_row
        widgets::text_input( // 字段/参数 widgets
            ui, // 传入或列举 ui
            value, // 传入或列举 value
            placeholder, // 传入或列举 placeholder
            width, // 传入或列举 width
            FontId::proportional(11.0), // 执行语句
            false, // 布尔常量值
        ) // 结束代码块
        .changed() // 调用方法 changed
    }) // 结束代码块
} // 结束代码块

/// 将被控端物理像素光标热点坐标映射到控制端画面矩形 `image_rect`。
/// 使用 `map_to_screen` 的精确逆变换 `(physical - 1)`，避免边角 1px 累积偏差。
fn remote_cursor_screen_pos( // 定义函数 remote_cursor_screen_pos
    cursor: CursorState, // 字段/参数 cursor
    monitor: Option<aurora_proto::proto::MonitorInfo>, // 字段/参数 monitor
    frame_size: [usize; 2], // 字段/参数 frame_size
    image_rect: Rect, // 字段/参数 image_rect
) -> Option<egui::Pos2> { // 执行语句
    let [frame_w, frame_h] = frame_size; // 解构绑定变量
    if frame_w == 0 || frame_h == 0 || image_rect.width() <= 0.0 || image_rect.height() <= 0.0 { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let (physical_w, physical_h) = match monitor { // 解构绑定变量
        Some(monitor) if monitor.width > 0 && monitor.height > 0 => { // 构造有值选项
            (monitor.width as f32, monitor.height as f32) // 执行语句
        } // 结束代码块
        _ => (frame_w as f32, frame_h as f32), // 匹配分支处理
    }; // 结束代码块
    let denom_x = (physical_w - 1.0).max(1.0); // 绑定变量 denom_x
    let denom_y = (physical_h - 1.0).max(1.0); // 绑定变量 denom_y
    let norm_x = (cursor.x as f32 / denom_x).clamp(0.0, 1.0); // 绑定变量 norm_x
    let norm_y = (cursor.y as f32 / denom_y).clamp(0.0, 1.0); // 绑定变量 norm_y
    Some(egui::pos2( // 构造有值选项
        image_rect.left() + norm_x * image_rect.width(), // 执行语句
        image_rect.top() + norm_y * image_rect.height(), // 执行语句
    )) // 执行语句
} // 结束代码块

/// 按物理显示分辨率与 `image_rect` 的实际比例缩放光标精灵尺寸和热点偏移。
#[allow(clippy::too_many_arguments)] // 忽略指定编译警告
fn remote_cursor_sprite_rect( // 定义函数 remote_cursor_sprite_rect
    hotspot: egui::Pos2, // 字段/参数 hotspot
    width: u16, // 字段/参数 width
    height: u16, // 字段/参数 height
    hotspot_x: u16, // 字段/参数 hotspot_x
    hotspot_y: u16, // 字段/参数 hotspot_y
    physical_w: f32, // 字段/参数 physical_w
    physical_h: f32, // 字段/参数 physical_h
    image_rect: Rect, // 字段/参数 image_rect
) -> Rect { // 执行语句
    let scale_x = image_rect.width() / physical_w.max(1.0); // 绑定变量 scale_x
    let scale_y = image_rect.height() / physical_h.max(1.0); // 绑定变量 scale_y
    let top_left = egui::pos2( // 绑定变量 top_left
        hotspot.x - f32::from(hotspot_x) * scale_x, // 执行语句
        hotspot.y - f32::from(hotspot_y) * scale_y, // 执行语句
    ); // 执行语句
    let size = Vec2::new(f32::from(width) * scale_x, f32::from(height) * scale_y); // 绑定变量 size
    Rect::from_min_size(top_left, size) // 执行语句
} // 结束代码块

/// 远程光标呈现模式：优先使用本地硬件光标（零网络回显延迟）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
enum RemoteCursorMode { // 定义枚举 RemoteCursorMode
    /// Windows 系统硬件光标平面 + 远端光标形态同步（零延迟）。
    NativeHardware, // 构造或分支 NativeHardware
    /// 非 Windows 回退：隐藏本地系统光标，在本地实时 `pointer_pos` 处绘制远端形态精灵。
    LocalTrackedSprite, // 构造或分支 LocalTrackedSprite
    /// 被控端明确隐藏了光标（`visible == false`），指针在画面内时隐藏。
    HiddenByHost, // 构造或分支 HiddenByHost
    /// 画面内已烧录光标（安全桌面交互或被控端 `--record`）：仅隐藏本地光标。
    BurnedIn, // 构造或分支 BurnedIn
    /// 指针在画面外 / HUD / 弹窗上：正常显示本地 UI 光标，并在画面内被动显示远端光标位置。
    PassiveRemote, // 构造或分支 PassiveRemote
} // 结束代码块

const POINTER_SEND_INTERVAL: Duration = Duration::from_millis(8); // 定义常量 POINTER_SEND_INTERVAL

fn pointer_move_wait( // 定义函数 pointer_move_wait
    last_sent_at: Option<Instant>, // 字段/参数 last_sent_at
    now: Instant, // 字段/参数 now
    min_interval: Duration, // 字段/参数 min_interval
) -> Option<Duration> { // 执行语句
    let elapsed = now.saturating_duration_since(last_sent_at?); // 绑定变量 elapsed
    if elapsed >= min_interval { // 条件判断
        None // 空选项值
    } else { // 否则分支
        Some(min_interval - elapsed) // 构造有值选项
    } // 结束代码块
} // 结束代码块

fn cursor_shape_request_needed( // 定义函数 cursor_shape_request_needed
    cursor: CursorState, // 字段/参数 cursor
    shapes: &HashMap<u64, CursorSprite>, // 字段/参数 shapes
    last_req: Option<(u64, Instant)>, // 字段/参数 last_req
    now: Instant, // 字段/参数 now
) -> bool { // 执行语句
    if !cursor.visible || cursor.hash == 0 || shapes.contains_key(&cursor.hash) { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    last_req // 执行语句
        .map(|(hash, at)| hash != cursor.hash || now.duration_since(at) >= Duration::from_secs(1)) // 映射转换值
        .unwrap_or(true) // 调用方法 unwrap_or
} // 结束代码块

#[allow(clippy::too_many_arguments)] // 忽略指定编译警告
fn resolve_remote_cursor_mode( // 定义函数 resolve_remote_cursor_mode
    live: bool, // 字段/参数 live
    has_texture: bool, // 字段/参数 has_texture
    in_active_picture: bool, // 字段/参数 in_active_picture
    secure_desktop: bool, // 字段/参数 secure_desktop
    secure_interactive: bool, // 字段/参数 secure_interactive
    has_remote_cursor_meta: bool, // 字段/参数 has_remote_cursor_meta
    remote_cursor_visible: bool, // 字段/参数 remote_cursor_visible
    native_hardware_supported: bool, // 字段/参数 native_hardware_supported
) -> RemoteCursorMode { // 执行语句
    if !live || !has_texture || !in_active_picture || (secure_desktop && !secure_interactive) { // 条件判断
        return RemoteCursorMode::PassiveRemote; // 返回结果
    } // 结束代码块
    if secure_desktop || !has_remote_cursor_meta { // 条件判断
        return RemoteCursorMode::BurnedIn; // 返回结果
    } // 结束代码块
    if !remote_cursor_visible { // 条件判断
        return RemoteCursorMode::HiddenByHost; // 返回结果
    } // 结束代码块
    if native_hardware_supported { // 条件判断
        RemoteCursorMode::NativeHardware // 执行语句
    } else { // 否则分支
        RemoteCursorMode::LocalTrackedSprite // 执行语句
    } // 结束代码块
} // 结束代码块

/// 当远端光标形态 PNG 尚未到达时在热点处绘制清晰箭头兜底，避免隐藏本地光标后指针消失。
fn paint_fallback_cursor(painter: &egui::Painter, hotspot: egui::Pos2) { // 定义函数 paint_fallback_cursor
    let points = vec![ // 绑定变量 points
        hotspot, // 传入或列举 hotspot
        hotspot + Vec2::new(0.0, 16.0), // 执行语句
        hotspot + Vec2::new(4.2, 12.6), // 执行语句
        hotspot + Vec2::new(7.4, 18.8), // 执行语句
        hotspot + Vec2::new(9.8, 17.6), // 执行语句
        hotspot + Vec2::new(6.8, 11.4), // 执行语句
        hotspot + Vec2::new(11.6, 11.4), // 执行语句
    ]; // 执行语句
    painter.add(egui::Shape::convex_polygon( // 执行语句
        points, // 传入或列举 points
        Color32::WHITE, // 执行语句
        Stroke::new(1.2_f32, Color32::from_rgb(16, 20, 28)), // 执行语句
    )); // 执行语句
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn browser_pointer_names_are_strictly_validated() { // 定义函数 browser_pointer_names_are_strictly_validated
        assert_eq!(parse_mouse_button("left"), Some(MouseButton::Left)); // 断言校验结果
        assert_eq!(parse_mouse_button("Right"), Some(MouseButton::Right)); // 断言校验结果
        assert_eq!(parse_mouse_button("middle"), Some(MouseButton::Middle)); // 断言校验结果
        assert_eq!(parse_mouse_button("side"), None); // 断言校验结果
        assert_eq!(parse_mouse_action("down"), Some(MouseEventKind::Down)); // 断言校验结果
        assert_eq!(parse_mouse_action("UP"), Some(MouseEventKind::Up)); // 断言校验结果
        assert_eq!(parse_mouse_action("move"), None); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn share_pair_copy_can_be_pasted_into_the_code_field() { // 定义函数 share_pair_copy_can_be_pasted_into_the_code_field
        let expected = ("123456789".to_string(), "Abcdef1234567890".to_string()); // 绑定变量 expected
        assert_eq!( // 断言校验结果
            parse_share_pair(&combined_share_text("123456789", "Abcdef1234567890")), // 调用 parse_share_pair
            Some(expected.clone()) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            parse_share_pair("123456789\nAbcdef1234567890"), // 调用 parse_share_pair
            Some(expected.clone()) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            parse_share_pair( // 调用 parse_share_pair
                "Aurora Desk\n会话码：123456789\n密码：Abcdef1234567890\n中继：127.0.0.1:8765" // 执行语句
            ), // 结束代码块
            Some(expected) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            parse_share_pair("会话码：123456789\n密码："), // 调用 parse_share_pair
            Some(("123456789".to_string(), "".to_string())) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            parse_share_pair("会话码：123456789\n密码：123!@#"), // 调用 parse_share_pair
            Some(("123456789".to_string(), "123!@#".to_string())) // 构造有值选项
        ); // 执行语句
        assert_eq!(parse_share_pair("123456789"), None); // 断言校验结果
    } // 结束代码块

    fn frame(seq: u64, patch: bool) -> RemoteFrame { // 定义函数 frame
        RemoteFrame { // 构造或分支 RemoteFrame
            session_id: 1, // 字段/参数 session_id
            seq, // 传入或列举 seq
            timestamp_ms: seq, // 字段/参数 timestamp_ms
            monitor_id: 0, // 字段/参数 monitor_id
            frame_width: 8, // 字段/参数 frame_width
            frame_height: 8, // 字段/参数 frame_height
            x: if patch { 4 } else { 0 }, // 字段/参数 x
            y: if patch { 4 } else { 0 }, // 字段/参数 y
            width: if patch { 4 } else { 8 }, // 字段/参数 width
            height: if patch { 4 } else { 8 }, // 字段/参数 height
            rgba: vec![0; if patch { 4 * 4 * 4 } else { 8 * 8 * 4 }], // 字段/参数 rgba
            nv12: None, // 字段/参数 nv12
            codec: aurora_proto::proto::Codec::Jpeg, // 字段/参数 codec
            jpeg: Vec::new(), // 字段/参数 jpeg
            received_at: Instant::now(), // 字段/参数 received_at
            jpeg_bytes: 0, // 字段/参数 jpeg_bytes
            via_p2p: false, // 字段/参数 via_p2p
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn batch_selection_keeps_keyframe_and_all_newer_patches_in_order() { // 定义函数 batch_selection_keeps_keyframe_and_all_newer_patches_in_order
        // 关键帧后的每个局部帧都必须叠加，不能只留最后一个。
        let picked = select_batch_frames( // 绑定变量 picked
            Some(frame(10, false)), // 构造有值选项
            vec![frame(13, true), frame(11, true), frame(12, true)], // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            picked // 执行语句
                .iter() // 调用方法 iter
                .map(|frame| (frame.seq, frame.is_full())) // 映射转换值
                .collect::<Vec<_>>(), // 收集为集合
            vec![(10, true), (11, false), (12, false), (13, false)] // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn batch_selection_drops_patches_older_than_keyframe() { // 定义函数 batch_selection_drops_patches_older_than_keyframe
        let picked = select_batch_frames( // 绑定变量 picked
            Some(frame(10, false)), // 构造有值选项
            vec![frame(12, true), frame(9, true), frame(11, true)], // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            picked.iter().map(|frame| frame.seq).collect::<Vec<_>>(), // 执行语句
            vec![10, 11, 12] // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn batch_selection_without_keyframe_keeps_every_patch_in_order() { // 定义函数 batch_selection_without_keyframe_keeps_every_patch_in_order
        let picked = // 绑定变量 picked
            select_batch_frames(None, vec![frame(7, true), frame(5, true), frame(6, true)]); // 调用 select_batch_frames
        assert_eq!( // 断言校验结果
            picked.iter().map(|frame| frame.seq).collect::<Vec<_>>(), // 执行语句
            vec![5, 6, 7] // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn batch_selection_deduplicates_patches_from_both_paths() { // 定义函数 batch_selection_deduplicates_patches_from_both_paths
        let picked = select_batch_frames( // 绑定变量 picked
            Some(frame(10, false)), // 构造有值选项
            vec![frame(12, true), frame(11, true), frame(12, true)], // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            picked.iter().map(|frame| frame.seq).collect::<Vec<_>>(), // 执行语句
            vec![10, 11, 12] // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn batch_selection_empty_batch_is_empty() { // 定义函数 batch_selection_empty_batch_is_empty
        assert!(select_batch_frames(None, Vec::new()).is_empty()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn partial_patches_wait_for_a_keyframe_after_a_gap_or_decode_failure() { // 定义函数 partial_patches_wait_for_a_keyframe_after_a_gap_or_decode_failure
        assert!(!partial_patch_can_apply(10, 12, true, false)); // 断言校验结果
        assert!(!partial_patch_can_apply(10, 11, false, false)); // 断言校验结果
        assert!(!partial_patch_can_apply(10, 11, true, true)); // 断言校验结果
        assert!(!partial_patch_can_apply(0, 1, true, false)); // 断言校验结果
        assert!(partial_patch_can_apply(10, 11, true, false)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn remote_cursor_mapping_matches_physical_inverse_and_scales_sprite() { // 定义函数 remote_cursor_mapping_matches_physical_inverse_and_scales_sprite
        let monitor = aurora_proto::proto::MonitorInfo { // 绑定变量 monitor
            id: 1, // 字段/参数 id
            x: 0, // 字段/参数 x
            y: 0, // 字段/参数 y
            width: 3840, // 字段/参数 width
            height: 2160, // 字段/参数 height
            scale_factor: 1.5, // 字段/参数 scale_factor
        }; // 结束代码块
        let image_rect = Rect::from_min_size(egui::pos2(100.0, 50.0), Vec2::new(1920.0, 1080.0)); // 绑定变量 image_rect
        // 4K 边界热点精确落在画面矩形四角。
        let top_left = CursorState { // 绑定变量 top_left
            monitor_id: 1, // 字段/参数 monitor_id
            x: 0, // 字段/参数 x
            y: 0, // 字段/参数 y
            visible: true, // 字段/参数 visible
            hash: 1, // 字段/参数 hash
        }; // 结束代码块
        let bottom_right = CursorState { // 绑定变量 bottom_right
            monitor_id: 1, // 字段/参数 monitor_id
            x: 3839, // 字段/参数 x
            y: 2159, // 字段/参数 y
            visible: true, // 字段/参数 visible
            hash: 1, // 字段/参数 hash
        }; // 结束代码块
        assert_eq!( // 断言校验结果
            remote_cursor_screen_pos(top_left, Some(monitor), [1920, 1080], image_rect), // 调用 remote_cursor_screen_pos
            Some(egui::pos2(100.0, 50.0)) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            remote_cursor_screen_pos(bottom_right, Some(monitor), [1920, 1080], image_rect), // 调用 remote_cursor_screen_pos
            Some(egui::pos2(2020.0, 1130.0)) // 构造有值选项
        ); // 执行语句
        // 精灵按物理分辨率 3840x2160 -> 1920x1080 (0.5x) 缩放，而不是投递分辨率 1.0x。
        let hotspot = egui::pos2(500.0, 300.0); // 绑定变量 hotspot
        let sprite = remote_cursor_sprite_rect(hotspot, 32, 32, 10, 8, 3840.0, 2160.0, image_rect); // 绑定变量 sprite
        assert_eq!(sprite.min, egui::pos2(495.0, 296.0)); // 断言校验结果
        assert_eq!(sprite.size(), Vec2::new(16.0, 16.0)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn remote_cursor_sprite_scales_when_upscaled_in_fullscreen() { // 定义函数 remote_cursor_sprite_scales_when_upscaled_in_fullscreen
        let image_rect = Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(2560.0, 1440.0)); // 绑定变量 image_rect
        let hotspot = egui::pos2(1000.0, 500.0); // 绑定变量 hotspot
        let sprite = remote_cursor_sprite_rect(hotspot, 32, 32, 8, 8, 1280.0, 720.0, image_rect); // 绑定变量 sprite
        assert_eq!(sprite.min, egui::pos2(984.0, 484.0)); // 断言校验结果
        assert_eq!(sprite.size(), Vec2::new(64.0, 64.0)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn remote_cursor_mode_covers_all_states() { // 定义函数 remote_cursor_mode_covers_all_states
        // Windows 正常远控画面内：本地硬件光标 + 形态同步（保持 CursorIcon::Default）。
        assert_eq!( // 断言校验结果
            resolve_remote_cursor_mode(true, true, true, false, false, true, true, true), // 调用 resolve_remote_cursor_mode
            RemoteCursorMode::NativeHardware // 执行语句
        ); // 执行语句
        // 非 Windows 正常远控画面内：本地实时精灵（隐藏系统光标）。
        assert_eq!( // 断言校验结果
            resolve_remote_cursor_mode(true, true, true, false, false, true, true, false), // 调用 resolve_remote_cursor_mode
            RemoteCursorMode::LocalTrackedSprite // 执行语句
        ); // 执行语句
        // 被控端隐藏光标时（如全屏游戏/视频）。
        assert_eq!( // 断言校验结果
            resolve_remote_cursor_mode(true, true, true, false, false, true, false, true), // 调用 resolve_remote_cursor_mode
            RemoteCursorMode::HiddenByHost // 执行语句
        ); // 执行语句
        // 烧录光标路径（安全桌面交互或无光标元数据，如 --record）。
        assert_eq!( // 断言校验结果
            resolve_remote_cursor_mode(true, true, true, true, true, true, true, true), // 调用 resolve_remote_cursor_mode
            RemoteCursorMode::BurnedIn // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            resolve_remote_cursor_mode(true, true, true, false, false, false, true, true), // 调用 resolve_remote_cursor_mode
            RemoteCursorMode::BurnedIn // 执行语句
        ); // 执行语句
        // 画面外 / 断连 / 无纹理 / 不可交互安全桌面：被动远端模式，保留正常 UI 光标。
        assert_eq!( // 断言校验结果
            resolve_remote_cursor_mode(false, true, true, false, false, true, true, true), // 调用 resolve_remote_cursor_mode
            RemoteCursorMode::PassiveRemote // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            resolve_remote_cursor_mode(true, false, true, false, false, true, true, true), // 调用 resolve_remote_cursor_mode
            RemoteCursorMode::PassiveRemote // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            resolve_remote_cursor_mode(true, true, false, false, false, true, true, true), // 调用 resolve_remote_cursor_mode
            RemoteCursorMode::PassiveRemote // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            resolve_remote_cursor_mode(true, true, true, true, false, true, true, true), // 调用 resolve_remote_cursor_mode
            RemoteCursorMode::PassiveRemote // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn remote_canvas_keeps_os_cursor_in_native_mode_and_hides_in_fallback_mode() { // 定义函数 remote_canvas_keeps_os_cursor_in_native_mode_and_hides_in_fallback_mode
        let ctx = egui::Context::default(); // 绑定变量 ctx
        let texture = ctx.load_texture( // 绑定变量 texture
            "test-remote", // 执行语句
            egui::ColorImage::example(), // 字段/参数 egui
            egui::TextureOptions::LINEAR, // 字段/参数 egui
        ); // 执行语句
        let run_frame = // 绑定变量 run_frame
            |pos: Option<egui::Pos2>, native_supported: bool| -> (egui::CursorIcon, Rect, Rect) { // 执行语句
                let mut input = egui::RawInput { // 声明可变变量 input
                    screen_rect: Some(Rect::from_min_size( // 字段/参数 screen_rect
                        egui::pos2(0.0, 0.0), // 字段/参数 egui
                        Vec2::new(800.0, 600.0), // 执行语句
                    )), // 执行语句
                    ..Default::default() // 链式调用
                }; // 结束代码块
                if let Some(pos) = pos { // 模式匹配条件分支
                    input.events.push(egui::Event::PointerMoved(pos)); // 执行语句
                } // 结束代码块
                let mut image_rect = Rect::NOTHING; // 声明可变变量 image_rect
                let mut blocked = Rect::NOTHING; // 声明可变变量 blocked
                let output = ctx.run(input, |ctx| { // 绑定变量 output
                    egui::CentralPanel::default() // 字段/参数 egui
                        .frame(Frame::NONE) // 调用方法 frame
                        .show(ctx, |ui| { // 调用方法 show
                            let (canvas, response) = // 解构绑定变量
                                ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag()); // 执行语句
                            image_rect = // 赋值 image_rect
                                Rect::from_center_size(canvas.center(), Vec2::new(600.0, 400.0)); // 执行语句
                            blocked = Rect::from_min_size( // 赋值 blocked
                                image_rect.left_top() + Vec2::new(10.0, 10.0), // 执行语句
                                Vec2::new(120.0, 40.0), // 执行语句
                            ); // 执行语句
                            ui.painter().image( // 执行语句
                                texture.id(), // 执行语句
                                image_rect, // 传入或列举 image_rect
                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), // 执行语句
                                Color32::WHITE, // 执行语句
                            ); // 执行语句
                            let pointer_pos = ctx.input(|input| { // 绑定变量 pointer_pos
                                input // 执行语句
                                    .pointer // 调用方法 pointer
                                    .hover_pos() // 调用方法 hover_pos
                                    .or_else(|| input.pointer.interact_pos()) // 调用方法 or_else
                            }); // 结束代码块
                            let in_active_picture = (response.hovered() || response.dragged()) // 绑定变量 in_active_picture
                                && !ctx.memory(|memory| memory.any_popup_open()) // 执行语句
                                && pointer_pos.is_some_and(|p| { // 执行语句
                                    image_rect.contains(p) && !blocked.contains(p) // 执行语句
                                }); // 结束代码块
                            let mode = resolve_remote_cursor_mode( // 绑定变量 mode
                                true, // 布尔常量值
                                true, // 布尔常量值
                                in_active_picture, // 传入或列举 in_active_picture
                                false, // 布尔常量值
                                false, // 布尔常量值
                                true, // 布尔常量值
                                true, // 布尔常量值
                                native_supported, // 传入或列举 native_supported
                            ); // 执行语句
                            match mode { // 模式匹配分支
                                RemoteCursorMode::NativeHardware => { // 匹配分支处理
                                    ctx.set_cursor_icon(egui::CursorIcon::Default); // 执行语句
                                } // 结束代码块
                                RemoteCursorMode::LocalTrackedSprite // 执行语句
                                | RemoteCursorMode::HiddenByHost // 执行语句
                                | RemoteCursorMode::BurnedIn => { // 匹配分支处理
                                    ctx.set_cursor_icon(egui::CursorIcon::None); // 执行语句
                                } // 结束代码块
                                RemoteCursorMode::PassiveRemote => { // 匹配分支处理
                                    if response.hovered() // 条件判断
                                        && !pointer_pos.is_some_and(|p| blocked.contains(p)) // 执行语句
                                    { // 开始代码块
                                        ctx.set_cursor_icon(egui::CursorIcon::Default); // 执行语句
                                    } // 结束代码块
                                } // 结束代码块
                            } // 结束代码块
                        }); // 结束代码块
                }); // 结束代码块
                (output.platform_output.cursor_icon, image_rect, blocked) // 执行语句
            }; // 结束代码块

        let (_, image_rect, blocked) = run_frame(None, false); // 解构绑定变量
        let (inside_fallback, _, _) = run_frame(Some(image_rect.center()), false); // 解构绑定变量
        assert_eq!(inside_fallback, egui::CursorIcon::None); // 断言校验结果

        let (inside_native, _, _) = run_frame(Some(image_rect.center()), true); // 解构绑定变量
        assert_eq!(inside_native, egui::CursorIcon::Default); // 断言校验结果

        let (blocked_icon, _, _) = run_frame(Some(blocked.center()), false); // 解构绑定变量
        assert_eq!(blocked_icon, egui::CursorIcon::Default); // 断言校验结果

        let outside = egui::pos2(10.0, 10.0); // 绑定变量 outside
        assert!(!image_rect.contains(outside)); // 断言校验结果
        let (outside_icon, _, _) = run_frame(Some(outside), false); // 解构绑定变量
        assert_eq!(outside_icon, egui::CursorIcon::Default); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn pointer_move_throttle_returns_remaining_wait_until_interval_elapses() { // 定义函数 pointer_move_throttle_returns_remaining_wait_until_interval_elapses
        let now = Instant::now(); // 绑定变量 now
        assert_eq!(pointer_move_wait(None, now, POINTER_SEND_INTERVAL), None); // 断言校验结果
        assert_eq!( // 断言校验结果
            pointer_move_wait(Some(now), now + Duration::from_millis(3), POINTER_SEND_INTERVAL), // 调用 pointer_move_wait
            Some(Duration::from_millis(5)) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            pointer_move_wait(Some(now), now + POINTER_SEND_INTERVAL, POINTER_SEND_INTERVAL), // 调用 pointer_move_wait
            None // 空选项值
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn cursor_shape_request_ignores_zero_hash_from_secure_desktop() { // 定义函数 cursor_shape_request_ignores_zero_hash_from_secure_desktop
        let shapes = HashMap::new(); // 绑定变量 shapes
        let now = Instant::now(); // 绑定变量 now
        let zero = CursorState { // 绑定变量 zero
            monitor_id: 1, // 字段/参数 monitor_id
            x: 100, // 字段/参数 x
            y: 100, // 字段/参数 y
            visible: true, // 字段/参数 visible
            hash: 0, // 字段/参数 hash
        }; // 结束代码块
        assert!(!cursor_shape_request_needed(zero, &shapes, None, now)); // 断言校验结果

        let real = CursorState { hash: 42, ..zero }; // 绑定变量 real
        assert!(cursor_shape_request_needed(real, &shapes, None, now)); // 断言校验结果
        assert!(!cursor_shape_request_needed( // 断言校验结果
            real, // 传入或列举 real
            &shapes, // 执行语句
            Some((42, now)), // 构造有值选项
            now + Duration::from_millis(500) // 执行语句
        )); // 执行语句
        assert!(cursor_shape_request_needed( // 断言校验结果
            real, // 传入或列举 real
            &shapes, // 执行语句
            Some((42, now)), // 构造有值选项
            now + Duration::from_secs(1) // 执行语句
        )); // 执行语句
    } // 结束代码块
} // 结束代码块
