//! 本地 Web 控制面板 HTTP 控制器（对应 Java 工程中的 `com.aurora.client.controller.background` 包），仅监听回环地址供浏览器 UI 访问。

use std::{ // 引入模块 std::
    collections::{HashMap, VecDeque}, // 字段/参数 collections
    net::Ipv4Addr, // 字段/参数 net
    sync::{ // 字段/参数 sync
        atomic::{AtomicU64, Ordering}, // 字段/参数 atomic
        Arc, Mutex, RwLock, // 构造或分支 Arc
    }, // 结束代码块
    time::Duration, // 字段/参数 time
}; // 结束代码块

use axum::{ // 引入模块 axum::
    body::Body, // 字段/参数 body
    extract::{Query, State}, // 字段/参数 extract
    http::{header, HeaderMap, HeaderValue, StatusCode}, // 字段/参数 http
    response::{Html, IntoResponse, Response}, // 字段/参数 response
    routing::{get, post}, // 字段/参数 routing
    Json, Router, // 构造或分支 Json
}; // 结束代码块
use serde::Deserialize; // 引入模块 serde::Deserialize
use tokio::sync::watch; // 引入模块 tokio::sync::watch

use aurora_client_core::contract::{FrameImage, FramePacket, UiCommand, UiSnapshot}; // 引入模块 aurora_client_core::contract::

const INDEX_HTML: &str = include_str!("assets/index.html"); // 定义常量 INDEX_HTML
const APP_CSS: &str = include_str!("assets/app.css"); // 定义常量 APP_CSS
const APP_JS: &str = include_str!("assets/app.js"); // 定义常量 APP_JS
const MAX_QUEUED_COMMANDS: usize = 256; // 定义常量 MAX_QUEUED_COMMANDS
const FRAME_WAIT: Duration = Duration::from_secs(1); // 定义常量 FRAME_WAIT

pub struct SharedState { // 定义结构体 SharedState
    snapshot: RwLock<UiSnapshot>, // 字段/参数 snapshot
    frame: watch::Sender<Option<FramePacket>>, // 字段/参数 frame
    jpeg_encoder: Arc<tokio::sync::Semaphore>, // 字段/参数 jpeg_encoder
    commands: Mutex<VecDeque<UiCommand>>, // 字段/参数 commands
    token: String, // 字段/参数 token
    repaint: Arc<dyn Fn() + Send + Sync>, // 字段/参数 repaint
    last_frame_poll_ms: AtomicU64, // 字段/参数 last_frame_poll_ms
} // 结束代码块

impl SharedState { // 实现方法或特征
    pub fn new(repaint: Arc<dyn Fn() + Send + Sync>) -> Self { // 定义公开函数 new
        Self { // 构造或分支 Self
            snapshot: RwLock::new(UiSnapshot::default()), // 字段/参数 snapshot
            frame: watch::channel(None).0, // 字段/参数 frame
            jpeg_encoder: Arc::new(tokio::sync::Semaphore::new(1)), // 字段/参数 jpeg_encoder
            commands: Mutex::new(VecDeque::new()), // 字段/参数 commands
            token: format!( // 字段/参数 token
                "{:016x}{:016x}", // 执行语句
                rand::random::<u64>(), // 字段/参数 rand
                rand::random::<u64>() // 字段/参数 rand
            ), // 结束代码块
            repaint, // 传入或列举 repaint
            last_frame_poll_ms: AtomicU64::new(0), // 字段/参数 last_frame_poll_ms
        } // 结束代码块
    } // 结束代码块

    pub fn has_active_viewer(&self) -> bool { // 定义公开函数 has_active_viewer
        let last = self.last_frame_poll_ms.load(Ordering::Relaxed); // 绑定变量 last
        last != 0 && aurora_proto::proto::now_ms().saturating_sub(last) <= 5_000 // 执行语句
    } // 结束代码块

    pub fn token(&self) -> &str { // 定义公开函数 token
        &self.token // 执行语句
    } // 结束代码块

    pub fn publish_snapshot(&self, snapshot: UiSnapshot) { // 定义公开函数 publish_snapshot
        *self.snapshot.write().expect("snapshot poisoned") = snapshot; // 赋值 *self.snapshot.write(...
    } // 结束代码块

    pub fn publish_frame(&self, frame: FramePacket) { // 定义公开函数 publish_frame
        self.frame.send_replace(Some(frame)); // 执行语句
    } // 结束代码块

    pub fn clear_frame(&self) { // 定义公开函数 clear_frame
        self.frame.send_replace(None); // 执行语句
    } // 结束代码块

    pub fn push_command(&self, command: UiCommand) { // 定义公开函数 push_command
        let mut commands = self.commands.lock().expect("commands poisoned"); // 声明可变变量 commands
        if matches!(command, UiCommand::PointerMove { .. }) // 条件判断
            && matches!(commands.back(), Some(UiCommand::PointerMove { .. })) // 执行语句
        { // 开始代码块
            commands.pop_back(); // 执行语句
        } // 结束代码块
        while commands.len() >= MAX_QUEUED_COMMANDS { // 条件循环
            if let Some(index) = commands // 模式匹配条件分支
                .iter() // 调用方法 iter
                .position(|cmd| matches!(cmd, UiCommand::PointerMove { .. })) // 调用方法 position
            { // 开始代码块
                commands.remove(index); // 执行语句
            } else if matches!(command, UiCommand::PointerMove { .. }) { // 否则若满足条件
                return; // 返回结果
            } else { // 否则分支
                commands.pop_front(); // 执行语句
            } // 结束代码块
        } // 结束代码块
        commands.push_back(command); // 执行语句
        drop(commands); // 调用 drop
        (self.repaint)(); // 执行语句
    } // 结束代码块

    pub fn request_repaint(&self) { // 定义公开函数 request_repaint
        (self.repaint)(); // 执行语句
    } // 结束代码块

    pub fn take_commands(&self) -> VecDeque<UiCommand> { // 定义公开函数 take_commands
        std::mem::take(&mut *self.commands.lock().expect("commands poisoned")) // 字段/参数 std
    } // 结束代码块

    fn snapshot_json(&self) -> String { // 定义函数 snapshot_json
        serde_json::to_string(&*self.snapshot.read().expect("snapshot poisoned")) // 字段/参数 serde_json
            .unwrap_or_else(|_| "{}".into()) // 调用方法 unwrap_or_else
    } // 结束代码块
} // 结束代码块

pub struct WebServer { // 定义结构体 WebServer
    url: String, // 字段/参数 url
    shutdown: Option<tokio::sync::oneshot::Sender<()>>, // 字段/参数 shutdown
    thread: Option<std::thread::JoinHandle<()>>, // 字段/参数 thread
} // 结束代码块

impl WebServer { // 实现方法或特征
    pub fn start(port: u16, shared: Arc<SharedState>) -> Result<Self, String> { // 定义公开函数 start
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)) // 绑定变量 listener
            .map_err(|err| format!("无法监听浏览器 UI 端口 {port}：{err}"))?; // 错误处理与转换
        listener // 执行语句
            .set_nonblocking(true) // 调用方法 set_nonblocking
            .map_err(|err| format!("浏览器 UI 端口配置失败：{err}"))?; // 错误处理与转换
        let actual_port = listener // 绑定变量 actual_port
            .local_addr() // 调用方法 local_addr
            .map_err(|err| format!("无法读取浏览器 UI 端口：{err}"))? // 错误处理与转换
            .port(); // 调用方法 port
        let url = format!("http://127.0.0.1:{actual_port}/?token={}", shared.token()); // 绑定变量 url
        let app = router(shared); // 绑定变量 app
        let (shutdown, shutdown_rx) = tokio::sync::oneshot::channel(); // 解构绑定变量
        let thread = std::thread::Builder::new() // 绑定变量 thread
            .name("aurora-web-ui".into()) // 调用方法 name
            .spawn(move || { // 调用方法 spawn
                let runtime = match tokio::runtime::Builder::new_current_thread() // 绑定变量 runtime
                    .enable_all() // 调用方法 enable_all
                    .build() // 调用方法 build
                { // 开始代码块
                    Ok(runtime) => runtime, // 返回成功结果
                    Err(err) => { // 返回错误结果
                        log::warn!("browser UI runtime unavailable: {err}"); // 字段/参数 log
                        return; // 返回结果
                    } // 结束代码块
                }; // 结束代码块
                runtime.block_on(async move { // 执行语句
                    let listener = match tokio::net::TcpListener::from_std(listener) { // 绑定变量 listener
                        Ok(listener) => listener, // 返回成功结果
                        Err(err) => { // 返回错误结果
                            log::warn!("browser UI listener unavailable: {err}"); // 字段/参数 log
                            return; // 返回结果
                        } // 结束代码块
                    }; // 结束代码块
                    let server = Box::pin(async move { // 绑定变量 server
                        if let Err(err) = axum::serve(listener, app).await { // 模式匹配条件分支
                            log::warn!("browser UI server stopped: {err}"); // 字段/参数 log
                        } // 结束代码块
                    }); // 结束代码块
                    tokio::select! { // 字段/参数 tokio
                        _ = shutdown_rx => {} // 匹配分支处理
                        _ = server => {} // 匹配分支处理
                    } // 结束代码块
                }); // 结束代码块
            }) // 结束代码块
            .map_err(|err| format!("无法启动浏览器 UI 线程：{err}"))?; // 错误处理与转换
        Ok(Self { // 返回成功结果
            url, // 传入或列举 url
            shutdown: Some(shutdown), // 字段/参数 shutdown
            thread: Some(thread), // 字段/参数 thread
        }) // 结束代码块
    } // 结束代码块

    pub fn url(&self) -> String { // 定义公开函数 url
        self.url.clone() // 执行语句
    } // 结束代码块
} // 结束代码块

impl Drop for WebServer { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        if let Some(shutdown) = self.shutdown.take() { // 模式匹配条件分支
            let _ = shutdown.send(()); // 绑定变量 _
        } // 结束代码块
        if let Some(thread) = self.thread.take() { // 模式匹配条件分支
            if thread.join().is_err() { // 条件判断
                log::warn!("browser UI thread panicked while stopping"); // 字段/参数 log
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn router(shared: Arc<SharedState>) -> Router { // 定义函数 router
    Router::new() // 执行语句
        .route("/", get(index)) // 调用方法 route
        .route("/assets/app.css", get(app_css)) // 调用方法 route
        .route("/assets/app.js", get(app_js)) // 调用方法 route
        .route("/api/snapshot", get(api_snapshot)) // 调用方法 route
        .route("/api/frame", get(api_frame)) // 调用方法 route
        .route("/api/command", post(api_command)) // 调用方法 route
        .with_state(shared) // 调用方法 with_state
} // 结束代码块

async fn index(State(state): State<Arc<SharedState>>, headers: HeaderMap) -> Response { // 定义异步函数 index
    if !loopback_host(&headers) { // 条件判断
        return forbidden("仅允许从本机访问 Aurora Desk 浏览器 UI"); // 返回结果
    } // 结束代码块
    let html = render_index(&state); // 绑定变量 html
    let mut response = Html(html).into_response(); // 声明可变变量 response
    let headers = response.headers_mut(); // 绑定变量 headers
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store")); // 执行语句
    headers.insert("x-frame-options", HeaderValue::from_static("DENY")); // 执行语句
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer")); // 执行语句
    headers.insert( // 执行语句
        "content-security-policy", // 执行语句
        HeaderValue::from_static( // 执行语句
            "default-src 'self'; img-src 'self' blob: data:; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'", // 执行语句
        ), // 结束代码块
    ); // 执行语句
    response // 执行语句
} // 结束代码块

fn render_index(state: &SharedState) -> String { // 定义函数 render_index
    INDEX_HTML.replace("__AURORA_TOKEN__", state.token()) // 执行语句
} // 结束代码块

async fn app_css(headers: HeaderMap) -> Response { // 定义异步函数 app_css
    if !loopback_host(&headers) { // 条件判断
        return forbidden("forbidden"); // 返回结果
    } // 结束代码块
    ( // 开始代码块
        [ // 开始代码块
            (header::CONTENT_TYPE, "text/css; charset=utf-8"), // 执行语句
            (header::CACHE_CONTROL, "no-store"), // 执行语句
        ], // 结束代码块
        APP_CSS, // 构造或分支 APP_CSS
    ) // 结束代码块
        .into_response() // 调用方法 into_response
} // 结束代码块

async fn app_js(headers: HeaderMap) -> Response { // 定义异步函数 app_js
    if !loopback_host(&headers) { // 条件判断
        return forbidden("forbidden"); // 返回结果
    } // 结束代码块
    ( // 开始代码块
        [ // 开始代码块
            ( // 开始代码块
                header::CONTENT_TYPE, // 字段/参数 header
                "application/javascript; charset=utf-8", // 执行语句
            ), // 结束代码块
            (header::CACHE_CONTROL, "no-store"), // 执行语句
        ], // 结束代码块
        APP_JS, // 构造或分支 APP_JS
    ) // 结束代码块
        .into_response() // 调用方法 into_response
} // 结束代码块

async fn api_snapshot( // 定义异步函数 api_snapshot
    State(state): State<Arc<SharedState>>, // 调用 State
    headers: HeaderMap, // 字段/参数 headers
    Query(query): Query<HashMap<String, String>>, // 调用 Query
) -> Response { // 执行语句
    if !api_allowed(&state, &headers, &query) { // 条件判断
        return forbidden("访问令牌无效"); // 返回结果
    } // 结束代码块
    state.request_repaint(); // 执行语句
    let mut response = state.snapshot_json().into_response(); // 声明可变变量 response
    response.headers_mut().insert( // 执行语句
        header::CONTENT_TYPE, // 字段/参数 header
        HeaderValue::from_static("application/json; charset=utf-8"), // 执行语句
    ); // 执行语句
    response // 执行语句
        .headers_mut() // 调用方法 headers_mut
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store")); // 插入键值元素
    response // 执行语句
} // 结束代码块

#[derive(Deserialize)] // 派生常用特征实现
struct FrameQuery { // 定义结构体 FrameQuery
    session_id: Option<u64>, // 字段/参数 session_id
    after: Option<u64>, // 字段/参数 after
    #[serde(default)] // 序列化/反序列化属性
    wait: bool, // 字段/参数 wait
} // 结束代码块

async fn api_frame( // 定义异步函数 api_frame
    State(state): State<Arc<SharedState>>, // 调用 State
    headers: HeaderMap, // 字段/参数 headers
    Query(query): Query<FrameQuery>, // 调用 Query
) -> Response { // 执行语句
    if !api_allowed(&state, &headers, &HashMap::new()) { // 条件判断
        return forbidden("访问令牌无效"); // 返回结果
    } // 结束代码块
    state // 执行语句
        .last_frame_poll_ms // 调用方法 last_frame_poll_ms
        .store(aurora_proto::proto::now_ms(), Ordering::Relaxed); // 调用方法 store
    let matches = |frame: &FramePacket| { // 绑定变量 matches
        query.session_id.is_none_or(|id| id == frame.session_id) // 执行语句
            && query.after.is_none_or(|after| frame.seq > after) // 执行语句
    }; // 结束代码块
    let frame = if query.wait && query.session_id.is_some() { // 绑定变量 frame
        let mut frames = state.frame.subscribe(); // 声明可变变量 frames
        let result = tokio::time::timeout( // 绑定变量 result
            FRAME_WAIT, // 构造或分支 FRAME_WAIT
            frames.wait_for(|frame| frame.as_ref().is_some_and(matches)), // 执行语句
        ) // 结束代码块
        .await; // 等待异步操作完成
        match result { // 模式匹配分支
            Ok(Ok(frame)) => frame.clone(), // 返回成功结果
            _ => None, // 匹配分支处理
        } // 结束代码块
    } else { // 否则分支
        state // 执行语句
            .frame // 调用方法 frame
            .borrow() // 调用方法 borrow
            .as_ref() // 调用方法 as_ref
            .filter(|frame| matches(frame)) // 按条件过滤
            .cloned() // 调用方法 cloned
    }; // 结束代码块
    let Some(frame) = frame else { // 绑定变量 Some
        return StatusCode::NO_CONTENT.into_response(); // 返回结果
    }; // 结束代码块
    let jpeg = match frame.image { // 绑定变量 jpeg
        FrameImage::Jpeg(data) => data, // 匹配分支处理
        FrameImage::Rgba(rgba) => { // 匹配分支处理
            let Ok(permit) = state.jpeg_encoder.clone().try_acquire_owned() else { // 绑定变量 Ok
                return StatusCode::NO_CONTENT.into_response(); // 返回结果
            }; // 结束代码块
            let (width, height) = (frame.width, frame.height); // 解构绑定变量
            let encoded = tokio::task::spawn_blocking(move || { // 绑定变量 encoded
                let _permit = permit; // 绑定变量 _permit
                let mut data = Vec::new(); // 声明可变变量 data
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 72) // 字段/参数 image
                    .encode( // 调用方法 encode
                        rgba.as_slice(), // 执行语句
                        width, // 传入或列举 width
                        height, // 传入或列举 height
                        image::ExtendedColorType::Rgba8, // 字段/参数 image
                    ) // 结束代码块
                    .map(|()| data) // 映射转换值
            }) // 结束代码块
            .await; // 等待异步操作完成
            let Ok(Ok(data)) = encoded else { // 绑定变量 Ok
                return StatusCode::INTERNAL_SERVER_ERROR.into_response(); // 返回结果
            }; // 结束代码块
            data.into() // 执行语句
        } // 结束代码块
    }; // 结束代码块
    Response::builder() // 执行语句
        .status(StatusCode::OK) // 调用方法 status
        .header(header::CONTENT_TYPE, "image/jpeg") // 调用方法 header
        .header(header::CACHE_CONTROL, "no-store") // 调用方法 header
        .header("x-frame-session-id", frame.session_id.to_string()) // 调用方法 header
        .header("x-frame-seq", frame.seq.to_string()) // 调用方法 header
        .header("x-frame-width", frame.width.to_string()) // 调用方法 header
        .header("x-frame-height", frame.height.to_string()) // 调用方法 header
        .body(Body::from(jpeg)) // 调用方法 body
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()) // 调用方法 unwrap_or_else
} // 结束代码块

async fn api_command( // 定义异步函数 api_command
    State(state): State<Arc<SharedState>>, // 调用 State
    headers: HeaderMap, // 字段/参数 headers
    Json(command): Json<UiCommand>, // 调用 Json
) -> Response { // 执行语句
    if !api_allowed(&state, &headers, &HashMap::new()) || !same_origin(&headers) { // 条件判断
        return forbidden("访问令牌无效"); // 返回结果
    } // 结束代码块
    state.push_command(command); // 执行语句
    ( // 开始代码块
        StatusCode::ACCEPTED, // 执行语句
        Json(serde_json::json!({ "ok": true })), // 调用 Json
    ) // 结束代码块
        .into_response() // 调用方法 into_response
} // 结束代码块

fn api_allowed(state: &SharedState, headers: &HeaderMap, query: &HashMap<String, String>) -> bool { // 定义函数 api_allowed
    if !loopback_host(headers) { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    let header_token = headers // 绑定变量 header_token
        .get("x-aurora-token") // 调用方法 get
        .and_then(|value| value.to_str().ok()); // 映射转换值
    let query_token = query.get("token").map(String::as_str); // 绑定变量 query_token
    header_token == Some(state.token()) || query_token == Some(state.token()) // 执行语句
} // 结束代码块

fn loopback_host(headers: &HeaderMap) -> bool { // 定义函数 loopback_host
    let Some(host) = headers // 绑定变量 Some
        .get(header::HOST) // 调用方法 get
        .and_then(|value| value.to_str().ok()) // 映射转换值
    else { // 否则分支
        return false; // 返回结果
    }; // 结束代码块
    let hostname = if let Some(rest) = host.strip_prefix('[') { // 绑定变量 hostname
        rest.split(']').next().unwrap_or("") // 执行语句
    } else { // 否则分支
        host.split(':').next().unwrap_or("") // 执行语句
    }; // 结束代码块
    matches!(hostname, "127.0.0.1" | "localhost" | "::1") // 执行语句
} // 结束代码块

fn same_origin(headers: &HeaderMap) -> bool { // 定义函数 same_origin
    let Some(origin) = headers // 绑定变量 Some
        .get(header::ORIGIN) // 调用方法 get
        .and_then(|value| value.to_str().ok()) // 映射转换值
    else { // 否则分支
        return true; // 返回结果
    }; // 结束代码块
    let origin = origin.to_ascii_lowercase(); // 绑定变量 origin
    origin.starts_with("http://127.0.0.1:") || origin.starts_with("http://localhost:") // 执行语句
} // 结束代码块

fn forbidden(message: &str) -> Response { // 定义函数 forbidden
    (StatusCode::FORBIDDEN, message.to_string()).into_response() // 执行语句
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    fn state() -> Arc<SharedState> { // 定义函数 state
        Arc::new(SharedState::new(Arc::new(|| {}))) // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn command_queue_is_bounded() { // 定义函数 command_queue_is_bounded
        let shared = state(); // 绑定变量 shared
        for _ in 0..MAX_QUEUED_COMMANDS + 5 { // 遍历循环
            shared.push_command(UiCommand::ShowWindow); // 执行语句
        } // 结束代码块
        assert_eq!(shared.take_commands().len(), MAX_QUEUED_COMMANDS); // 断言校验结果
        assert!(shared.take_commands().is_empty()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn pointer_moves_coalesce_between_button_events() { // 定义函数 pointer_moves_coalesce_between_button_events
        let shared = state(); // 绑定变量 shared
        shared.push_command(UiCommand::PointerMove { x: 0.0, y: 0.0 }); // 执行语句
        shared.push_command(UiCommand::PointerMove { x: 0.5, y: 0.5 }); // 执行语句
        shared.push_command(UiCommand::MouseButton { // 执行语句
            button: "left".into(), // 字段/参数 button
            action: "down".into(), // 字段/参数 action
            x: Some(0.5), // 字段/参数 x
            y: Some(0.5), // 字段/参数 y
        }); // 结束代码块
        shared.push_command(UiCommand::PointerMove { x: 1.0, y: 1.0 }); // 执行语句
        let commands = shared.take_commands().into_iter().collect::<Vec<_>>(); // 绑定变量 commands
        assert!(matches!( // 断言校验结果
            commands.as_slice(), // 执行语句
            [ // 开始代码块
                UiCommand::PointerMove { x: 0.5, .. }, // 执行语句
                UiCommand::MouseButton { .. }, // 执行语句
                UiCommand::PointerMove { x: 1.0, .. }, // 执行语句
            ] // 结束代码块
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn token_is_random_and_non_empty() { // 定义函数 token_is_random_and_non_empty
        let a = state(); // 绑定变量 a
        let b = state(); // 绑定变量 b
        assert_eq!(a.token().len(), 32); // 断言校验结果
        assert_ne!(a.token(), b.token()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn browser_index_is_directly_openable_and_embeds_the_current_token() { // 定义函数 browser_index_is_directly_openable_and_embeds_the_current_token
        let shared = state(); // 绑定变量 shared
        let html = render_index(&shared); // 绑定变量 html
        assert!(html.contains(&format!("content=\"{}\"", shared.token()))); // 断言校验结果
        assert!(!html.contains("__AURORA_TOKEN__")); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn frame_requests_are_scoped_to_the_selected_session() { // 定义异步函数 frame_requests_are_scoped_to_the_selected_session
        let shared = state(); // 绑定变量 shared
        let mut headers = HeaderMap::new(); // 声明可变变量 headers
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1")); // 执行语句
        headers.insert("x-aurora-token", shared.token().parse().unwrap()); // 执行语句
        let fetch = |session_id, after| { // 绑定变量 fetch
            api_frame( // 调用 api_frame
                State(shared.clone()), // 调用 State
                headers.clone(), // 执行语句
                Query(FrameQuery { // 调用 Query
                    session_id: Some(session_id), // 字段/参数 session_id
                    after: Some(after), // 字段/参数 after
                    wait: false, // 字段/参数 wait
                }), // 执行语句
            ) // 结束代码块
        }; // 结束代码块
        shared.publish_frame(FramePacket { // 执行语句
            session_id: 1, // 字段/参数 session_id
            seq: 9_000, // 字段/参数 seq
            width: 1, // 字段/参数 width
            height: 1, // 字段/参数 height
            image: FrameImage::Jpeg("old".into()), // 字段/参数 image
        }); // 结束代码块
        assert_eq!(fetch(2, 0).await.status(), StatusCode::NO_CONTENT); // 断言校验结果

        shared.clear_frame(); // 执行语句
        assert_eq!(fetch(1, 0).await.status(), StatusCode::NO_CONTENT); // 断言校验结果
        shared.publish_frame(FramePacket { // 执行语句
            session_id: 2, // 字段/参数 session_id
            seq: 2, // 字段/参数 seq
            width: 1, // 字段/参数 width
            height: 1, // 字段/参数 height
            image: FrameImage::Jpeg("new".into()), // 字段/参数 image
        }); // 结束代码块
        assert_eq!(fetch(1, 9_000).await.status(), StatusCode::NO_CONTENT); // 断言校验结果
        let response = fetch(2, 0).await; // 绑定变量 response
        assert_eq!(response.status(), StatusCode::OK); // 断言校验结果
        assert_eq!(response.headers()["x-frame-session-id"], "2"); // 断言校验结果
        assert_eq!(response.headers()["x-frame-seq"], "2"); // 断言校验结果
        assert_eq!(fetch(2, 2).await.status(), StatusCode::NO_CONTENT); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn waiting_frame_request_wakes_with_newer_frame() { // 定义异步函数 waiting_frame_request_wakes_with_newer_frame
        let shared = state(); // 绑定变量 shared
        let mut headers = HeaderMap::new(); // 声明可变变量 headers
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1")); // 执行语句
        headers.insert("x-aurora-token", shared.token().parse().unwrap()); // 执行语句
        let request = api_frame( // 绑定变量 request
            State(shared.clone()), // 调用 State
            headers, // 传入或列举 headers
            Query(FrameQuery { // 调用 Query
                session_id: Some(4), // 字段/参数 session_id
                after: Some(9), // 字段/参数 after
                wait: true, // 字段/参数 wait
            }), // 执行语句
        ); // 执行语句
        let (response, ()) = tokio::join!(request, async { // 解构绑定变量
            tokio::task::yield_now().await; // 字段/参数 tokio
            shared.publish_frame(FramePacket { // 执行语句
                session_id: 4, // 字段/参数 session_id
                seq: 10, // 字段/参数 seq
                width: 1, // 字段/参数 width
                height: 1, // 字段/参数 height
                image: FrameImage::Jpeg("frame".into()), // 字段/参数 image
            }); // 结束代码块
        }); // 结束代码块
        assert_eq!(response.status(), StatusCode::OK); // 断言校验结果
        assert_eq!(response.headers()["x-frame-seq"], "10"); // 断言校验结果
    } // 结束代码块
} // 结束代码块
