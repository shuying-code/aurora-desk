//! 本地 Web 控制面板 HTTP 控制器（对应 Java 工程中的 `com.aurora.client.controller.background` 包），仅监听回环地址供浏览器 UI 访问。

use std::{
    collections::{HashMap, VecDeque},
    net::Ipv4Addr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::Duration,
};

use axum::{
    body::Body,
    extract::{Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use tokio::sync::watch;

use crate::controller::background::daemon_controller::{FrameImage, FramePacket, UiCommand, UiSnapshot};

const INDEX_HTML: &str = include_str!("assets/index.html");
const APP_CSS: &str = include_str!("assets/app.css");
const APP_JS: &str = include_str!("assets/app.js");
const MAX_QUEUED_COMMANDS: usize = 256;
const FRAME_WAIT: Duration = Duration::from_secs(1);

pub struct SharedState {
    snapshot: RwLock<UiSnapshot>,
    frame: watch::Sender<Option<FramePacket>>,
    jpeg_encoder: Arc<tokio::sync::Semaphore>,
    commands: Mutex<VecDeque<UiCommand>>,
    token: String,
    repaint: Arc<dyn Fn() + Send + Sync>,
    last_frame_poll_ms: AtomicU64,
}

impl SharedState {
    pub fn new(repaint: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            snapshot: RwLock::new(UiSnapshot::default()),
            frame: watch::channel(None).0,
            jpeg_encoder: Arc::new(tokio::sync::Semaphore::new(1)),
            commands: Mutex::new(VecDeque::new()),
            token: format!(
                "{:016x}{:016x}",
                rand::random::<u64>(),
                rand::random::<u64>()
            ),
            repaint,
            last_frame_poll_ms: AtomicU64::new(0),
        }
    }

    pub fn has_active_viewer(&self) -> bool {
        let last = self.last_frame_poll_ms.load(Ordering::Relaxed);
        last != 0 && aurora_common::proto::now_ms().saturating_sub(last) <= 5_000
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn publish_snapshot(&self, snapshot: UiSnapshot) {
        *self.snapshot.write().expect("snapshot poisoned") = snapshot;
    }

    pub fn publish_frame(&self, frame: FramePacket) {
        self.frame.send_replace(Some(frame));
    }

    pub fn clear_frame(&self) {
        self.frame.send_replace(None);
    }

    pub fn push_command(&self, command: UiCommand) {
        let mut commands = self.commands.lock().expect("commands poisoned");
        if matches!(command, UiCommand::PointerMove { .. })
            && matches!(commands.back(), Some(UiCommand::PointerMove { .. }))
        {
            commands.pop_back();
        }
        while commands.len() >= MAX_QUEUED_COMMANDS {
            if let Some(index) = commands
                .iter()
                .position(|cmd| matches!(cmd, UiCommand::PointerMove { .. }))
            {
                commands.remove(index);
            } else if matches!(command, UiCommand::PointerMove { .. }) {
                return;
            } else {
                commands.pop_front();
            }
        }
        commands.push_back(command);
        drop(commands);
        (self.repaint)();
    }

    pub fn request_repaint(&self) {
        (self.repaint)();
    }

    pub fn take_commands(&self) -> VecDeque<UiCommand> {
        std::mem::take(&mut *self.commands.lock().expect("commands poisoned"))
    }

    fn snapshot_json(&self) -> String {
        serde_json::to_string(&*self.snapshot.read().expect("snapshot poisoned"))
            .unwrap_or_else(|_| "{}".into())
    }
}

pub struct WebServer {
    url: String,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl WebServer {
    pub fn start(port: u16, shared: Arc<SharedState>) -> Result<Self, String> {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .map_err(|err| format!("无法监听浏览器 UI 端口 {port}：{err}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|err| format!("浏览器 UI 端口配置失败：{err}"))?;
        let actual_port = listener
            .local_addr()
            .map_err(|err| format!("无法读取浏览器 UI 端口：{err}"))?
            .port();
        let url = format!("http://127.0.0.1:{actual_port}/?token={}", shared.token());
        let app = router(shared);
        let (shutdown, shutdown_rx) = tokio::sync::oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("aurora-web-ui".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(err) => {
                        log::warn!("browser UI runtime unavailable: {err}");
                        return;
                    }
                };
                runtime.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(listener) => listener,
                        Err(err) => {
                            log::warn!("browser UI listener unavailable: {err}");
                            return;
                        }
                    };
                    let server = Box::pin(async move {
                        if let Err(err) = axum::serve(listener, app).await {
                            log::warn!("browser UI server stopped: {err}");
                        }
                    });
                    tokio::select! {
                        _ = shutdown_rx => {}
                        _ = server => {}
                    }
                });
            })
            .map_err(|err| format!("无法启动浏览器 UI 线程：{err}"))?;
        Ok(Self {
            url,
            shutdown: Some(shutdown),
            thread: Some(thread),
        })
    }

    pub fn url(&self) -> String {
        self.url.clone()
    }
}

impl Drop for WebServer {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::warn!("browser UI thread panicked while stopping");
            }
        }
    }
}

fn router(shared: Arc<SharedState>) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/assets/app.css", get(app_css))
        .route("/assets/app.js", get(app_js))
        .route("/api/snapshot", get(api_snapshot))
        .route("/api/frame", get(api_frame))
        .route("/api/command", post(api_command))
        .with_state(shared)
}

async fn index(State(state): State<Arc<SharedState>>, headers: HeaderMap) -> Response {
    if !loopback_host(&headers) {
        return forbidden("仅允许从本机访问 Aurora Desk 浏览器 UI");
    }
    let html = render_index(&state);
    let mut response = Html(html).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'self'; img-src 'self' blob: data:; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'",
        ),
    );
    response
}

fn render_index(state: &SharedState) -> String {
    INDEX_HTML.replace("__AURORA_TOKEN__", state.token())
}

async fn app_css(headers: HeaderMap) -> Response {
    if !loopback_host(&headers) {
        return forbidden("forbidden");
    }
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        APP_CSS,
    )
        .into_response()
}

async fn app_js(headers: HeaderMap) -> Response {
    if !loopback_host(&headers) {
        return forbidden("forbidden");
    }
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        APP_JS,
    )
        .into_response()
}

async fn api_snapshot(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !api_allowed(&state, &headers, &query) {
        return forbidden("访问令牌无效");
    }
    state.request_repaint();
    let mut response = state.snapshot_json().into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[derive(Deserialize)]
struct FrameQuery {
    session_id: Option<u64>,
    after: Option<u64>,
    #[serde(default)]
    wait: bool,
}

async fn api_frame(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
    Query(query): Query<FrameQuery>,
) -> Response {
    if !api_allowed(&state, &headers, &HashMap::new()) {
        return forbidden("访问令牌无效");
    }
    state
        .last_frame_poll_ms
        .store(aurora_common::proto::now_ms(), Ordering::Relaxed);
    let matches = |frame: &FramePacket| {
        query.session_id.is_none_or(|id| id == frame.session_id)
            && query.after.is_none_or(|after| frame.seq > after)
    };
    let frame = if query.wait && query.session_id.is_some() {
        let mut frames = state.frame.subscribe();
        let result = tokio::time::timeout(
            FRAME_WAIT,
            frames.wait_for(|frame| frame.as_ref().is_some_and(matches)),
        )
        .await;
        match result {
            Ok(Ok(frame)) => frame.clone(),
            _ => None,
        }
    } else {
        state
            .frame
            .borrow()
            .as_ref()
            .filter(|frame| matches(frame))
            .cloned()
    };
    let Some(frame) = frame else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let jpeg = match frame.image {
        FrameImage::Jpeg(data) => data,
        FrameImage::Rgba(rgba) => {
            let Ok(permit) = state.jpeg_encoder.clone().try_acquire_owned() else {
                return StatusCode::NO_CONTENT.into_response();
            };
            let (width, height) = (frame.width, frame.height);
            let encoded = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let mut data = Vec::new();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 72)
                    .encode(
                        rgba.as_slice(),
                        width,
                        height,
                        image::ExtendedColorType::Rgba8,
                    )
                    .map(|()| data)
            })
            .await;
            let Ok(Ok(data)) = encoded else {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            };
            data.into()
        }
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/jpeg")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-frame-session-id", frame.session_id.to_string())
        .header("x-frame-seq", frame.seq.to_string())
        .header("x-frame-width", frame.width.to_string())
        .header("x-frame-height", frame.height.to_string())
        .body(Body::from(jpeg))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn api_command(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
    Json(command): Json<UiCommand>,
) -> Response {
    if !api_allowed(&state, &headers, &HashMap::new()) || !same_origin(&headers) {
        return forbidden("访问令牌无效");
    }
    state.push_command(command);
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "ok": true })),
    )
        .into_response()
}

fn api_allowed(state: &SharedState, headers: &HeaderMap, query: &HashMap<String, String>) -> bool {
    if !loopback_host(headers) {
        return false;
    }
    let header_token = headers
        .get("x-aurora-token")
        .and_then(|value| value.to_str().ok());
    let query_token = query.get("token").map(String::as_str);
    header_token == Some(state.token()) || query_token == Some(state.token())
}

fn loopback_host(headers: &HeaderMap) -> bool {
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let hostname = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    matches!(hostname, "127.0.0.1" | "localhost" | "::1")
}

fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        return true;
    };
    let origin = origin.to_ascii_lowercase();
    origin.starts_with("http://127.0.0.1:") || origin.starts_with("http://localhost:")
}

fn forbidden(message: &str) -> Response {
    (StatusCode::FORBIDDEN, message.to_string()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Arc<SharedState> {
        Arc::new(SharedState::new(Arc::new(|| {})))
    }

    #[test]
    fn command_queue_is_bounded() {
        let shared = state();
        for _ in 0..MAX_QUEUED_COMMANDS + 5 {
            shared.push_command(UiCommand::ShowWindow);
        }
        assert_eq!(shared.take_commands().len(), MAX_QUEUED_COMMANDS);
        assert!(shared.take_commands().is_empty());
    }

    #[test]
    fn pointer_moves_coalesce_between_button_events() {
        let shared = state();
        shared.push_command(UiCommand::PointerMove { x: 0.0, y: 0.0 });
        shared.push_command(UiCommand::PointerMove { x: 0.5, y: 0.5 });
        shared.push_command(UiCommand::MouseButton {
            button: "left".into(),
            action: "down".into(),
            x: Some(0.5),
            y: Some(0.5),
        });
        shared.push_command(UiCommand::PointerMove { x: 1.0, y: 1.0 });
        let commands = shared.take_commands().into_iter().collect::<Vec<_>>();
        assert!(matches!(
            commands.as_slice(),
            [
                UiCommand::PointerMove { x: 0.5, .. },
                UiCommand::MouseButton { .. },
                UiCommand::PointerMove { x: 1.0, .. },
            ]
        ));
    }

    #[test]
    fn token_is_random_and_non_empty() {
        let a = state();
        let b = state();
        assert_eq!(a.token().len(), 32);
        assert_ne!(a.token(), b.token());
    }

    #[test]
    fn browser_index_is_directly_openable_and_embeds_the_current_token() {
        let shared = state();
        let html = render_index(&shared);
        assert!(html.contains(&format!("content=\"{}\"", shared.token())));
        assert!(!html.contains("__AURORA_TOKEN__"));
    }

    #[tokio::test]
    async fn frame_requests_are_scoped_to_the_selected_session() {
        let shared = state();
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1"));
        headers.insert("x-aurora-token", shared.token().parse().unwrap());
        let fetch = |session_id, after| {
            api_frame(
                State(shared.clone()),
                headers.clone(),
                Query(FrameQuery {
                    session_id: Some(session_id),
                    after: Some(after),
                    wait: false,
                }),
            )
        };
        shared.publish_frame(FramePacket {
            session_id: 1,
            seq: 9_000,
            width: 1,
            height: 1,
            image: FrameImage::Jpeg("old".into()),
        });
        assert_eq!(fetch(2, 0).await.status(), StatusCode::NO_CONTENT);

        shared.clear_frame();
        assert_eq!(fetch(1, 0).await.status(), StatusCode::NO_CONTENT);
        shared.publish_frame(FramePacket {
            session_id: 2,
            seq: 2,
            width: 1,
            height: 1,
            image: FrameImage::Jpeg("new".into()),
        });
        assert_eq!(fetch(1, 9_000).await.status(), StatusCode::NO_CONTENT);
        let response = fetch(2, 0).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-frame-session-id"], "2");
        assert_eq!(response.headers()["x-frame-seq"], "2");
        assert_eq!(fetch(2, 2).await.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn waiting_frame_request_wakes_with_newer_frame() {
        let shared = state();
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1"));
        headers.insert("x-aurora-token", shared.token().parse().unwrap());
        let request = api_frame(
            State(shared.clone()),
            headers,
            Query(FrameQuery {
                session_id: Some(4),
                after: Some(9),
                wait: true,
            }),
        );
        let (response, ()) = tokio::join!(request, async {
            tokio::task::yield_now().await;
            shared.publish_frame(FramePacket {
                session_id: 4,
                seq: 10,
                width: 1,
                height: 1,
                image: FrameImage::Jpeg("frame".into()),
            });
        });
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-frame-seq"], "10");
    }
}
