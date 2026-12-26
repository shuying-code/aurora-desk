//! Windows secure-desktop bridge.
//!
//! A LocalSystem service starts a short-lived helper on `winsta0\Winlogon`.
//! The helper captures the lock desktop with GDI and injects input with
//! `SendInput`; the normal user process never needs secure-desktop access. IPC
//! uses a per-install token, and the helper refuses to start unless the WTS
//! session is locked; it follows the current input desktop (Default/Winlogon).

use anyhow::{anyhow, bail, Context, Result};
use aurora_proto::{KeyEvent, MouseButton, MouseEventKind};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io::{Read, Write},
    mem::{size_of, zeroed},
    os::windows::io::{FromRawHandle, RawHandle},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex as StdMutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, LocalFree, SetLastError, ERROR_ACCESS_DENIED,
        ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
        ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST, GENERIC_ALL, HANDLE,
        INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
    },
    Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDCW, CreateDIBSection, DeleteDC, DeleteObject, GetDC,
        ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC,
    },
    Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    },
    Security::{
        AdjustTokenPrivileges, DuplicateTokenEx, GetTokenInformation, LookupPrivilegeValueW,
        SetFileSecurityW, SetTokenInformation, TokenPrimary, TokenSessionId, TokenUser,
        DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        SECURITY_ATTRIBUTES, SE_ASSIGNPRIMARYTOKEN_NAME, SE_INCREASE_QUOTA_NAME,
        SE_PRIVILEGE_ENABLED, SE_TCB_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_ASSIGN_PRIMARY,
        TOKEN_DUPLICATE, TOKEN_PRIVILEGES, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{
        CreateFileW, MoveFileExW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_SHARE_READ,
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
        PIPE_ACCESS_INBOUND, SYNCHRONIZE,
    },
    System::{
        Pipes::{ConnectNamedPipe, CreateNamedPipeW, PeekNamedPipe, WaitNamedPipeW},
        RemoteDesktop::WTSGetActiveConsoleSessionId,
        Services::{
            ChangeServiceConfigW, CloseServiceHandle, ControlService, CreateServiceW,
            DeleteService, OpenSCManagerW, OpenServiceW, QueryServiceConfigW, QueryServiceStatus,
            RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
            StartServiceW, QUERY_SERVICE_CONFIGW, SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE,
            SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS, SERVICE_AUTO_START, SERVICE_CONTROL_STOP,
            SERVICE_ERROR_NORMAL, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
            SERVICE_START, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STOPPED,
            SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
        },
        StationsAndDesktops::{
            CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
            SetThreadDesktop, HDESK, UOI_NAME,
        },
        Threading::{
            CreateProcessAsUserW, GetCurrentProcess, GetCurrentThreadId, OpenProcess,
            OpenProcessToken, TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW,
            CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW,
        },
    },
    UI::{
        Input::KeyboardAndMouse::{
            MapVirtualKeyW, SendInput, INPUT, INPUT_KEYBOARD, INPUT_MOUSE, KEYEVENTF_EXTENDEDKEY,
            KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
            MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
            MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
            MOUSEEVENTF_WHEEL,
        },
        WindowsAndMessaging::{
            DrawIconEx, GetCursorInfo, GetIconInfo, GetSystemMetrics, CURSORINFO, ICONINFO, SW_HIDE,
        },
    },
};

const SECURE_PROTOCOL_VERSION: u16 = 2;
pub const SECURE_SERVICE_FLAG: &str = "--secure-service";
const SERVICE_NAME: &str = "AuroraDeskSecure";
const SERVICE_DISPLAY_NAME: &str = "Aurora Desk Secure Desktop";
const BROKER_PIPE: &str = r"\\.\pipe\aurora-desk-secure-broker-v1";
const MAX_IPC_MESSAGE: usize = 48 * 1024 * 1024;
const MAX_SECURE_WIDTH: u32 = 1920;
const SECURE_JPEG_QUALITY: u8 = 82;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

const BROKER_PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;IU)";
const ERROR_NOT_ALL_ASSIGNED: u32 = 1300;
const ERROR_NO_DATA: u32 = 232;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
const SRCCOPY: u32 = 0x00CC_0020;
const CAPTUREBLT: u32 = 0x4000_0000;
const DI_NORMAL: u32 = 3;
const CURSOR_SHOWING: u32 = 1;
const SM_XVIRTUALSCREEN: i32 = 76;
const SM_YVIRTUALSCREEN: i32 = 77;
const SM_CXVIRTUALSCREEN: i32 = 78;
const SM_CYVIRTUALSCREEN: i32 = 79;
const BROKER_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const HELPER_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const HELPER_IDLE_POLL: Duration = Duration::from_millis(250);
const HELPER_MESSAGE_TIMEOUT: Duration = Duration::from_secs(2);
/// Winlogon is often completely static. Resend an unchanged frame at a low
/// cadence so the host can distinguish "screen is idle" from "capture thread
/// died" and keep the interactive input channel healthy.
const SECURE_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(2);
const SECURE_MIN_WAKE_INTERVAL: Duration = Duration::from_millis(16);
const SECURE_INPUT_QUEUE_CAPACITY: usize = 128;
const MAPVK_VK_TO_VSC: u32 = 0;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Serialize, Deserialize)]
enum BrokerRequest {
    Launch {
        token: String,
        protocol: u16,
        rect: ScreenRect,
        fps: u8,
    },
}

#[derive(Debug, Serialize, Deserialize)]
enum BrokerResponse {
    Ready {
        pipe: String,
        input_pipe: String,
        token: String,
        pid: u32,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
enum HelperRequest {
    Hello {
        token: String,
        protocol: u16,
        rect: ScreenRect,
        fps: u8,
    },
    Pointer {
        x: i32,
        y: i32,
    },
    Button {
        button: MouseButton,
        action: MouseEventKind,
    },
    Wheel {
        horizontal: i32,
        vertical: i32,
    },
    Key(KeyEvent),
    Stop,
}

#[derive(Debug, Serialize, Deserialize)]
enum HelperResponse {
    Ready {
        width: u32,
        height: u32,
    },
    Frame {
        timestamp_ms: u64,
        width: u32,
        height: u32,
        jpeg: Vec<u8>,
    },
    Cursor {
        x: i32,
        y: i32,
        visible: bool,
    },
    Error {
        message: String,
    },
}

pub(crate) enum SecureEvent {
    Frame {
        timestamp_ms: u64,
        width: u32,
        height: u32,
        jpeg: Vec<u8>,
    },
    Cursor {
        x: i32,
        y: i32,
        visible: bool,
    },
    Error(String),
}

pub(crate) struct SecureBridge {
    input: std::sync::mpsc::SyncSender<HelperRequest>,
    stop: Arc<AtomicBool>,
}

impl SecureBridge {
    pub(crate) fn connect(
        rect: ScreenRect,
        fps: u8,
        events: tokio::sync::mpsc::Sender<SecureEvent>,
    ) -> Result<Self> {
        let token = read_install_token().context("读取安全桌面凭据失败")?;
        let mut broker = open_pipe(BROKER_PIPE, CONNECT_TIMEOUT)
            .context("安全桌面服务未运行；请重启 Aurora Desk 完成兼容的权限安装")?;
        write_message(
            &mut broker,
            &BrokerRequest::Launch {
                token: token.clone(),
                protocol: SECURE_PROTOCOL_VERSION,
                rect,
                fps,
            },
        )?;
        let response: BrokerResponse = read_message(&mut broker)?;
        let (frames_pipe_name, input_pipe_name, helper_token) = match response {
            BrokerResponse::Ready {
                pipe,
                input_pipe,
                token,
                ..
            } => (pipe, input_pipe, token),
            BrokerResponse::Error { message } => bail!("{message}"),
        };
        let mut frames_pipe =
            open_pipe(&frames_pipe_name, CONNECT_TIMEOUT).context("无法连接安全桌面画面管道")?;
        write_message(
            &mut frames_pipe,
            &HelperRequest::Hello {
                token: helper_token,
                protocol: SECURE_PROTOCOL_VERSION,
                rect,
                fps,
            },
        )?;
        match read_message::<HelperResponse>(&mut frames_pipe)? {
            HelperResponse::Ready { .. } => {}
            HelperResponse::Error { message } => bail!("{message}"),
            HelperResponse::Frame { .. } | HelperResponse::Cursor { .. } => {
                bail!("安全桌面助手握手顺序错误")
            }
        }
        // 使用独立的单向写入管道发送键鼠输入，避免与阻塞在 ReadFile 等帧的
        // 同步画面管道句柄发生 Windows 内核串行化死锁。
        let mut input_pipe = open_pipe_write(&input_pipe_name, CONNECT_TIMEOUT)
            .context("无法连接安全桌面输入管道")?;

        let stop = Arc::new(AtomicBool::new(false));
        let reader_stop = stop.clone();
        thread::Builder::new()
            .name("aurora-secure-reader".into())
            .spawn(move || {
                while !reader_stop.load(Ordering::Acquire) {
                    let message = match read_message::<HelperResponse>(&mut frames_pipe) {
                        Ok(message) => message,
                        Err(error) => {
                            if !reader_stop.load(Ordering::Acquire) {
                                let _ = events.blocking_send(SecureEvent::Error(format!(
                                    "安全桌面画面通道已断开: {error}"
                                )));
                            }
                            return;
                        }
                    };
                    match message {
                        HelperResponse::Frame {
                            timestamp_ms,
                            width,
                            height,
                            jpeg,
                        } => {
                            if events
                                .blocking_send(SecureEvent::Frame {
                                    timestamp_ms,
                                    width,
                                    height,
                                    jpeg,
                                })
                                .is_err()
                            {
                                return;
                            }
                        }
                        HelperResponse::Cursor { x, y, visible } => {
                            let _ = events.try_send(SecureEvent::Cursor { x, y, visible });
                        }
                        HelperResponse::Error { message } => {
                            let _ = events.blocking_send(SecureEvent::Error(message));
                            return;
                        }
                        HelperResponse::Ready { .. } => {}
                    }
                }
            })
            .context("创建安全桌面读取线程失败")?;

        let (input_tx, input_rx) =
            std::sync::mpsc::sync_channel::<HelperRequest>(SECURE_INPUT_QUEUE_CAPACITY);
        let writer_stop = stop.clone();
        thread::Builder::new()
            .name("aurora-secure-writer".into())
            .spawn(move || {
                let mut buffered: Option<HelperRequest> = None;
                loop {
                    let mut request = match buffered.take() {
                        Some(request) => request,
                        None => match input_rx.recv() {
                            Ok(request) => request,
                            Err(_) => break,
                        },
                    };
                    // 合并队列中连续的 Pointer 移动，同时保持与按键/点击/滚轮/Stop 的顺序。
                    if matches!(request, HelperRequest::Pointer { .. }) {
                        while let Ok(next) = input_rx.try_recv() {
                            if matches!(next, HelperRequest::Pointer { .. }) {
                                request = next;
                            } else {
                                buffered = Some(next);
                                break;
                            }
                        }
                    }
                    let stopping = matches!(request, HelperRequest::Stop);
                    if write_message(&mut input_pipe, &request).is_err() || stopping {
                        break;
                    }
                }
                writer_stop.store(true, Ordering::Release);
            })
            .context("创建安全桌面写入线程失败")?;
        Ok(Self {
            input: input_tx,
            stop,
        })
    }

    pub(crate) fn pointer(&self, x: i32, y: i32) -> bool {
        self.send_coalesced(HelperRequest::Pointer { x, y })
    }

    pub(crate) fn button(&self, button: MouseButton, action: MouseEventKind) -> bool {
        self.send(HelperRequest::Button { button, action })
    }

    pub(crate) fn wheel(&self, horizontal: i32, vertical: i32) -> bool {
        self.send(HelperRequest::Wheel {
            horizontal,
            vertical,
        })
    }

    pub(crate) fn key(&self, event: &KeyEvent) -> bool {
        self.send(HelperRequest::Key(event.clone()))
    }

    fn send_coalesced(&self, request: HelperRequest) -> bool {
        match self.input.try_send(request) {
            Ok(()) => true,
            Err(std::sync::mpsc::TrySendError::Full(_)) => true,
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => false,
        }
    }

    fn send(&self, request: HelperRequest) -> bool {
        match self.input.try_send(request) {
            Ok(()) => true,
            Err(std::sync::mpsc::TrySendError::Full(request)) => self.input.send(request).is_ok(),
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => false,
        }
    }
}

impl Drop for SecureBridge {
    fn drop(&mut self) {
        let _ = self.input.try_send(HelperRequest::Stop);
        self.stop.store(true, Ordering::Release);
    }
}

pub(crate) fn request_startup(enabled: bool) {
    if !enabled {
        return;
    }
    if service_is_current() {
        log::info!("Windows 安全桌面服务已安装，可在 Win+L/UAC 安全桌面远程输入");
        return;
    }
    if crate::platform::is_elevated() {
        thread::Builder::new()
            .name("aurora-secure-install".into())
            .spawn(|| {
                if let Err(error) = install_if_missing() {
                    log::warn!("Windows 安全桌面服务安装失败: {error:#}");
                }
            })
            .ok();
    } else {
        log::info!(
            "Windows 安全桌面服务尚未安装；将由启动阶段的 UAC 输入助手一并安装，避免额外弹窗"
        );
    }
}

pub(crate) fn install_if_missing() -> Result<()> {
    install_if_missing_for(None)
}

pub(crate) fn install_if_missing_for(extra_user_sid: Option<&str>) -> Result<()> {
    if service_is_current() {
        // A standard user may have approved UAC with a different administrator
        // account. Re-apply the token ACL for the desktop user without
        // restarting an already healthy service.
        if let Some(sid) = extra_user_sid {
            let _ = restrict_file_to_users(&token_path(), Some(sid));
        }
        return Ok(());
    }
    let source = resolve_service_source()?;
    install_service(&source, extra_user_sid)
}

fn resolve_service_source() -> Result<PathBuf> {
    let current = std::env::current_exe().context("读取当前程序路径失败")?;
    if let Some(sibling) = current
        .parent()
        .map(|parent| parent.join("aurora-secure-service.exe"))
        .filter(|path| path.is_file())
    {
        return Ok(sibling);
    }
    Ok(current)
}

fn service_command_line(destination: &Path) -> String {
    format!("\"{}\" {SECURE_SERVICE_FLAG}", destination.display())
}

pub fn service_cli() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    service_cli_with_args(&args)
}

pub fn service_cli_with_args(args: &[String]) -> i32 {
    let args = if args.first().map(String::as_str) == Some(SECURE_SERVICE_FLAG) {
        &args[1..]
    } else {
        args
    };
    let result = match args.first().map(String::as_str) {
        None => run_service_dispatcher(),
        Some("--install") => install_if_missing(),
        Some("--uninstall") => uninstall_service(),
        Some("--status") => {
            let installed = service_is_current();
            log_service(&format!("service current={installed}"));
            Ok(())
        }
        Some("--probe-lock") => run_lock_probe(&args[1..]),
        Some("--session-helper") => match parse_helper_args(&args[1..]) {
            Ok((pipe, input_pipe, token, parent)) => {
                run_session_helper(&pipe, &input_pipe, &token, parent)
            }
            Err(error) => Err(error),
        },
        Some(other) => Err(anyhow!("未知安全桌面服务参数: {other}")),
    };
    match result {
        Ok(()) => 0,
        Err(error) => {
            log_service(&format!("error: {error:#}"));
            1
        }
    }
}

fn parse_helper_args(args: &[String]) -> Result<(String, String, String, u32)> {
    let mut pipe = None;
    let mut input_pipe = None;
    let mut token = None;
    let mut parent = None;
    let mut index = 0;
    while index < args.len() {
        let value = args
            .get(index + 1)
            .ok_or_else(|| anyhow!("参数 {} 缺少值", args[index]))?;
        match args[index].as_str() {
            "--pipe" => pipe = Some(value.clone()),
            "--input-pipe" => input_pipe = Some(value.clone()),
            "--token" => token = Some(value.clone()),
            "--parent" => parent = Some(value.parse::<u32>().context("无效 parent PID")?),
            other => bail!("未知助手参数 {other}"),
        }
        index += 2;
    }
    Ok((
        pipe.ok_or_else(|| anyhow!("缺少 --pipe"))?,
        input_pipe.ok_or_else(|| anyhow!("缺少 --input-pipe"))?,
        token.ok_or_else(|| anyhow!("缺少 --token"))?,
        parent.ok_or_else(|| anyhow!("缺少 --parent"))?,
    ))
}

fn run_lock_probe(args: &[String]) -> Result<()> {
    const SM_CXSCREEN: i32 = 0;
    const SM_CYSCREEN: i32 = 1;

    let mut out_dir: Option<PathBuf> = None;
    let mut seconds: u64 = 20;
    let mut index = 0;
    while index < args.len() {
        let value = args
            .get(index + 1)
            .ok_or_else(|| anyhow!("参数 {} 缺少值", args[index]))?;
        match args[index].as_str() {
            "--out" => out_dir = Some(PathBuf::from(value)),
            "--seconds" => seconds = value.parse::<u64>().context("无效 --seconds")?,
            other => bail!("未知探针参数 {other}"),
        }
        index += 2;
    }
    let out_dir = out_dir.ok_or_else(|| anyhow!("缺少 --out"))?;
    std::fs::create_dir_all(&out_dir).context("创建探针输出目录失败")?;
    let log_file = out_dir.join("probe.log");
    let plog = |msg: &str| {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_file) {
            let _ = writeln!(file, "[{}] {msg}", now_ms());
            let _ = file.flush();
        }
    };

    crate::platform::become_dpi_aware();
    plog(&format!("probe started seconds={seconds} pid={}", std::process::id()));

    let wait_start = Instant::now();
    let mut last_state: Option<(Option<bool>, Option<bool>)> = None;
    loop {
        let active = crate::platform::secure_desktop_active();
        let locked = crate::platform::session_is_locked();
        let state = (active, locked);
        if last_state != Some(state) {
            plog(&format!("state active={active:?} locked={locked:?}"));
            last_state = Some(state);
        }
        if active == Some(true) && locked == Some(true) {
            break;
        }
        if wait_start.elapsed() >= Duration::from_secs(60) {
            plog("timeout waiting for active=Some(true) and locked=Some(true)");
            bail!("等待锁屏状态超时");
        }
        thread::sleep(Duration::from_millis(250));
    }

    thread::sleep(Duration::from_millis(1500));

    let rect = ScreenRect {
        left: 0,
        top: 0,
        width: unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(0) as u32,
        height: unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(0) as u32,
    };
    plog(&format!(
        "rect left={} top={} width={} height={}",
        rect.left, rect.top, rect.width, rect.height
    ));

    let (tx, mut rx) = tokio::sync::mpsc::channel::<SecureEvent>(4);
    let connect_start = Instant::now();
    let bridge = match SecureBridge::connect(rect, 20, tx) {
        Ok(bridge) => {
            plog(&format!("connect OK after {}ms", connect_start.elapsed().as_millis()));
            bridge
        }
        Err(error) => {
            plog(&format!(
                "connect FAILED after {}ms: {error:#}",
                connect_start.elapsed().as_millis()
            ));
            return Err(error);
        }
    };

    let run_start = Instant::now();
    let duration = Duration::from_secs(seconds);
    let mut frames: u64 = 0;
    let mut cursors: u64 = 0;
    let mut action_ptr1 = false;
    let mut action_space = false;
    let mut action_ptr2 = false;

    while run_start.elapsed() < duration {
        let elapsed = run_start.elapsed();
        if !action_ptr1 && elapsed >= Duration::from_secs(3) {
            action_ptr1 = true;
            let x = rect.width as i32 / 2;
            let y = rect.height as i32 / 2;
            let ok = bridge.pointer(x, y);
            plog(&format!("action +3s pointer({x},{y}) -> {ok}"));
        }
        if !action_space && elapsed >= Duration::from_secs(4) {
            action_space = true;
            let down = bridge.key(&KeyEvent::Down {
                key: "Space".into(),
            });
            let up = bridge.key(&KeyEvent::Up {
                key: "Space".into(),
            });
            plog(&format!("action +4s key Space down={down} up={up}"));
        }
        if !action_ptr2 && elapsed >= Duration::from_secs(8) {
            action_ptr2 = true;
            let x = rect.width as i32 / 3;
            let y = rect.height as i32 / 3;
            let ok = bridge.pointer(x, y);
            plog(&format!("action +8s pointer({x},{y}) -> {ok}"));
        }

        match rx.try_recv() {
            Ok(SecureEvent::Frame {
                width,
                height,
                jpeg,
                ..
            }) => {
                frames += 1;
                if frames == 1 {
                    let _ = std::fs::write(out_dir.join("first.jpg"), &jpeg);
                }
                let _ = std::fs::write(out_dir.join("last.jpg"), &jpeg);
                if frames <= 5 || frames % 20 == 0 {
                    plog(&format!(
                        "frame #{frames} {width}x{height} bytes={} elapsed={}ms",
                        jpeg.len(),
                        run_start.elapsed().as_millis()
                    ));
                }
            }
            Ok(SecureEvent::Cursor { x, y, visible }) => {
                cursors += 1;
                if cursors <= 30 {
                    plog(&format!("cursor #{cursors} ({x},{y}) visible={visible}"));
                }
            }
            Ok(SecureEvent::Error(message)) => {
                plog(&format!("EVENT ERROR: {message}"));
                break;
            }
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                plog("EVENT CHANNEL DISCONNECTED");
                break;
            }
        }
    }

    plog(&format!("summary frames={frames} cursors={cursors}"));
    drop(bridge);
    thread::sleep(Duration::from_millis(500));
    plog("probe done");
    Ok(())
}

fn run_service_dispatcher() -> Result<()> {
    let mut name = wide(SERVICE_NAME);
    let entries = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: ptr::null_mut(),
            lpServiceProc: None,
        },
    ];
    let ok = unsafe { StartServiceCtrlDispatcherW(entries.as_ptr()) };
    if ok == 0 {
        let error = unsafe { GetLastError() };
        log_service(&format!(
            "StartServiceCtrlDispatcherW failed ({error}); run with --install for setup"
        ));
        bail!("服务调度器启动失败: {error}");
    }
    Ok(())
}

static SERVICE_STATUS_HANDLE_VALUE: std::sync::atomic::AtomicPtr<c_void> =
    std::sync::atomic::AtomicPtr::new(ptr::null_mut());
static SERVICE_STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    let name = wide(SERVICE_NAME);
    let handle = RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(service_handler), ptr::null());
    if handle.is_null() {
        return;
    }
    SERVICE_STATUS_HANDLE_VALUE.store(handle, Ordering::Release);
    SERVICE_STOP_REQUESTED.store(false, Ordering::Release);
    set_service_status(SERVICE_START_PENDING, 0);
    set_service_status(SERVICE_RUNNING, SERVICE_ACCEPT_STOP);
    log_service("service started");
    thread::Builder::new()
        .name("aurora-secure-broker".into())
        .spawn(|| {
            while !SERVICE_STOP_REQUESTED.load(Ordering::Acquire) {
                if let Err(error) = broker_loop() {
                    log_service(&format!("broker stopped: {error:#}"));
                    if SERVICE_STOP_REQUESTED.load(Ordering::Acquire) {
                        break;
                    }
                    thread::sleep(Duration::from_secs(1));
                }
            }
            SERVICE_STOP_REQUESTED.store(true, Ordering::Release);
        })
        .ok();
    while !SERVICE_STOP_REQUESTED.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(200));
    }
    set_service_status(SERVICE_STOPPED, 0);
    log_service("service stopped");
}

unsafe extern "system" fn service_handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut c_void,
    _context: *mut c_void,
) -> u32 {
    if control == SERVICE_CONTROL_STOP {
        set_service_status(SERVICE_STOP_PENDING, 0);
        SERVICE_STOP_REQUESTED.store(true, Ordering::Release);
    }
    0
}

fn set_service_status(state: u32, accepted: u32) {
    let handle = SERVICE_STATUS_HANDLE_VALUE.load(Ordering::Acquire);
    if handle.is_null() {
        return;
    }
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: accepted,
        dwWin32ExitCode: 0,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: 0,
    };
    unsafe {
        SetServiceStatus(handle, &status);
    }
}

fn broker_loop() -> Result<()> {
    let descriptor = SecurityDescriptor::from_sddl(BROKER_PIPE_SDDL)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let mut helper_process: Option<HANDLE> = None;
    loop {
        let name = wide(BROKER_PIPE);
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                8,
                1,
                64 * 1024,
                64 * 1024,
                0,
                &attributes,
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            let error = unsafe { GetLastError() };
            if error == ERROR_ACCESS_DENIED || error == ERROR_ALREADY_EXISTS {
                thread::sleep(Duration::from_secs(1));
                continue;
            }
            bail!("创建安全桌面服务管道失败: {error}");
        }
        if !connect_client_blocking(pipe) {
            unsafe {
                CloseHandle(pipe);
            }
            continue;
        }
        let mut pipe_file = unsafe { File::from_raw_handle(pipe as RawHandle) };
        if let Err(error) = handle_broker_client(&mut pipe_file, &mut helper_process) {
            log_service(&format!("broker client rejected: {error:#}"));
        }
        drop(pipe_file);
    }
}

fn handle_broker_client(pipe: &mut File, helper_process: &mut Option<HANDLE>) -> Result<()> {
    let raw = std::os::windows::io::AsRawHandle::as_raw_handle(pipe);
    let mut client_session = 0u32;
    if unsafe {
        windows_sys::Win32::System::Pipes::GetNamedPipeClientSessionId(
            raw as HANDLE,
            &mut client_session,
        )
    } == 0
    {
        bail!("无法读取客户端会话");
    }
    let active_session = unsafe { WTSGetActiveConsoleSessionId() };
    if client_session != active_session {
        bail!("安全桌面请求来自非当前控制台会话");
    }
    let BrokerRequest::Launch {
        token,
        protocol,
        rect,
        fps: _,
    } = read_message_timeout(pipe, BROKER_REQUEST_TIMEOUT)?;
    if protocol != SECURE_PROTOCOL_VERSION {
        let message =
            format!("安全桌面服务版本不匹配（服务 {SECURE_PROTOCOL_VERSION}，程序 {protocol}）");
        let _ = write_message(
            pipe,
            &BrokerResponse::Error {
                message: message.clone(),
            },
        );
        bail!("{message}");
    }
    let expected = read_install_token()?;
    if !constant_time_equal(token.as_bytes(), expected.as_bytes()) {
        let _ = write_message(
            pipe,
            &BrokerResponse::Error {
                message: "安全桌面服务认证失败".into(),
            },
        );
        bail!("安全桌面 token 校验失败");
    }
    if rect.width == 0 || rect.height == 0 || rect.width > 16_384 || rect.height > 16_384 {
        bail!("安全桌面尺寸无效");
    }
    if let Some(handle) = helper_process.take() {
        let mut exited = unsafe { WaitForSingleObject(handle, 300) } != WAIT_TIMEOUT;
        if !exited {
            log_service("terminating stale secure helper before relaunch");
            unsafe {
                TerminateProcess(handle, 1);
            }
            exited = unsafe { WaitForSingleObject(handle, 1000) } != WAIT_TIMEOUT;
            if !exited {
                log_service("stale secure helper did not exit after TerminateProcess");
            }
        }
        unsafe {
            CloseHandle(handle);
        }
    }
    let helper_token = random_token();
    let suffix = format!("{}-{}", std::process::id(), &helper_token[..16]);
    let pipe_name = format!(r"\\.\pipe\aurora-desk-secure-frames-{suffix}");
    let input_pipe_name = format!(r"\\.\pipe\aurora-desk-secure-input-{suffix}");
    let (pid, process) = launch_session_helper(&pipe_name, &input_pipe_name, &helper_token)?;
    log_service(&format!(
        "launched secure helper pid={pid} rect={}x{}",
        rect.width, rect.height
    ));
    *helper_process = Some(process);
    write_message(
        pipe,
        &BrokerResponse::Ready {
            pipe: pipe_name,
            input_pipe: input_pipe_name,
            token: helper_token,
            pid,
        },
    )
}

fn launch_session_helper(pipe: &str, input_pipe: &str, token: &str) -> Result<(u32, HANDLE)> {
    let session = unsafe { WTSGetActiveConsoleSessionId() };
    if session == u32::MAX {
        bail!("没有活动控制台会话");
    }
    enable_privilege(SE_ASSIGNPRIMARYTOKEN_NAME)
        .context("LocalSystem 服务缺少 SeAssignPrimaryTokenPrivilege")?;
    enable_privilege(SE_INCREASE_QUOTA_NAME)
        .context("LocalSystem 服务缺少 SeIncreaseQuotaPrivilege")?;
    enable_privilege(SE_TCB_NAME).context("LocalSystem 服务缺少 SeTcbPrivilege")?;

    let mut process_token: HANDLE = ptr::null_mut();
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY,
            &mut process_token,
        )
    } == 0
    {
        bail!("无法打开服务令牌: {}", unsafe { GetLastError() });
    }
    let mut session_token: HANDLE = ptr::null_mut();
    let duplicated = unsafe {
        DuplicateTokenEx(
            process_token,
            MAXIMUM_ALLOWED,
            ptr::null(),
            windows_sys::Win32::Security::SecurityImpersonation,
            TokenPrimary,
            &mut session_token,
        )
    };
    unsafe {
        CloseHandle(process_token);
    }
    if duplicated == 0 {
        bail!("无法复制服务令牌: {}", unsafe { GetLastError() });
    }
    let set_ok = unsafe {
        SetTokenInformation(
            session_token,
            TokenSessionId,
            &session as *const u32 as *const c_void,
            size_of::<u32>() as u32,
        )
    };
    if set_ok == 0 {
        let error = unsafe { GetLastError() };
        unsafe {
            CloseHandle(session_token);
        }
        bail!("无法把助手切换到控制台会话: {error}");
    }
    let executable = std::env::current_exe().context("读取安全桌面服务路径失败")?;
    let command = format!(
        "\"{}\" {SECURE_SERVICE_FLAG} --session-helper --pipe \"{}\" --input-pipe \"{}\" --token {} --parent {}",
        executable.display(),
        pipe,
        input_pipe,
        token,
        std::process::id()
    );
    let mut command: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
    let mut desktop = wide(r"winsta0\Winlogon");
    let mut startup: STARTUPINFOW = unsafe { zeroed() };
    startup.cb = size_of::<STARTUPINFOW>() as u32;
    startup.lpDesktop = desktop.as_mut_ptr();
    startup.dwFlags = STARTF_USESHOWWINDOW;
    startup.wShowWindow = SW_HIDE as u16;
    let mut info: PROCESS_INFORMATION = unsafe { zeroed() };
    let created = unsafe {
        CreateProcessAsUserW(
            session_token,
            ptr::null(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            ptr::null(),
            ptr::null(),
            &startup,
            &mut info,
        )
    };
    unsafe {
        CloseHandle(session_token);
    }
    if created == 0 {
        bail!("无法启动安全桌面助手: {}", unsafe {
            GetLastError()
        });
    }
    unsafe {
        CloseHandle(info.hThread);
    }
    Ok((info.dwProcessId, info.hProcess))
}

fn enable_privilege(name: windows_sys::core::PCWSTR) -> Result<()> {
    unsafe {
        let mut token: HANDLE = ptr::null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            bail!("OpenProcessToken 失败: {}", GetLastError());
        }
        let mut luid = zeroed();
        if LookupPrivilegeValueW(ptr::null(), name, &mut luid) == 0 {
            let error = GetLastError();
            CloseHandle(token);
            bail!("LookupPrivilegeValueW 失败: {error}");
        }
        let mut privileges: TOKEN_PRIVILEGES = zeroed();
        privileges.PrivilegeCount = 1;
        privileges.Privileges[0].Luid = luid;
        privileges.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        SetLastError(0);
        let adjusted = AdjustTokenPrivileges(
            token,
            0,
            &privileges,
            size_of::<TOKEN_PRIVILEGES>() as u32,
            ptr::null_mut(),
            ptr::null_mut(),
        );
        let error = GetLastError();
        CloseHandle(token);
        if adjusted == 0 {
            bail!("AdjustTokenPrivileges 失败: {error}");
        }
        if error == ERROR_NOT_ALL_ASSIGNED {
            bail!(
                "权限未授予: {}",
                String::from_utf16_lossy(&std::slice::from_raw_parts(name, wcs_len(name)))
            );
        }
        Ok(())
    }
}

fn install_service(source: &Path, extra_user_sid: Option<&str>) -> Result<()> {
    // Invalidate first: a failed install/start must not leave a marker that
    // makes the next launch believe the service is healthy.
    let _ = std::fs::remove_file(version_path());
    if !source.is_file() {
        bail!(
            "缺少安全桌面服务程序 {}，请使用完整发布包并重新解压所有文件",
            source.display()
        );
    }
    std::fs::create_dir_all(data_dir()).context("创建 Aurora Desk 数据目录失败")?;
    stop_service_for_update()?;
    let destination = service_executable_path();
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).context("创建 Aurora Desk 安装目录失败")?;
    }
    let binary_hash = if source == destination {
        sha256_file(source)?
    } else {
        copy_service_binary(source, &destination)?
    };
    write_install_token(extra_user_sid)?;
    create_or_update_service(&destination)?;
    start_service()?;
    wait_service_running(Duration::from_secs(15))?;
    write_version_marker(&binary_hash)?;
    log_service(&format!(
        "installed secure service {} ({})",
        destination.display(),
        binary_hash
    ));
    Ok(())
}

fn copy_service_binary(source: &Path, destination: &Path) -> Result<String> {
    // Deny writers while the bytes are read so a user-writable source cannot
    // be swapped between hashing and installation. The destination lives
    // under Program Files and is replaced atomically.
    let mut input = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(source)
        .with_context(|| format!("打开安全桌面服务程序 {} 失败", source.display()))?;
    let mut data = Vec::new();
    input
        .read_to_end(&mut data)
        .context("读取安全桌面服务程序失败")?;
    if data.is_empty() {
        bail!("安全桌面服务程序为空");
    }
    let expected = sha256_bytes(&data);
    let temp =
        destination.with_file_name(format!(".aurora-secure-service-{}.new", std::process::id()));
    std::fs::write(&temp, &data)
        .with_context(|| format!("写入临时服务程序 {} 失败", temp.display()))?;
    let written = sha256_file(&temp)?;
    if written != expected {
        let _ = std::fs::remove_file(&temp);
        bail!("安全桌面服务程序复制校验失败");
    }
    let mut from: Vec<u16> = temp
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut to: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let replaced = unsafe {
        MoveFileExW(
            from.as_mut_ptr(),
            to.as_mut_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if replaced == 0 {
        let error = unsafe { GetLastError() };
        let _ = std::fs::remove_file(&temp);
        bail!("替换安全桌面服务程序失败: {error}");
    }
    if sha256_file(destination)? != expected {
        bail!("安装后的安全桌面服务程序哈希不匹配");
    }
    Ok(expected)
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("打开 {} 失败", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn sha256_bytes(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn stop_service_for_update() -> Result<()> {
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        bail!("无法打开服务管理器: {}", unsafe { GetLastError() });
    }
    let name = wide(SERVICE_NAME);
    let service = unsafe { OpenServiceW(manager, name.as_ptr(), SERVICE_ALL_ACCESS) };
    if service.is_null() {
        let error = unsafe { GetLastError() };
        unsafe {
            CloseServiceHandle(manager);
        }
        if error == ERROR_SERVICE_DOES_NOT_EXIST {
            return Ok(());
        }
        bail!("无法打开 Aurora 安全桌面服务: {error}");
    }
    let mut status: SERVICE_STATUS = unsafe { zeroed() };
    unsafe {
        ControlService(service, SERVICE_CONTROL_STOP, &mut status);
    }
    let mut stopped = false;
    for _ in 0..100 {
        let ok = unsafe { QueryServiceStatus(service, &mut status) };
        if ok != 0 && status.dwCurrentState == SERVICE_STOPPED {
            stopped = true;
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    unsafe {
        CloseServiceHandle(service);
        CloseServiceHandle(manager);
    }
    if !stopped {
        bail!("等待 Aurora 安全桌面服务停止超时");
    }
    Ok(())
}

fn create_or_update_service(destination: &Path) -> Result<()> {
    let manager = unsafe {
        OpenSCManagerW(
            ptr::null(),
            ptr::null(),
            SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE,
        )
    };
    if manager.is_null() {
        bail!("无法打开服务管理器: {}", unsafe { GetLastError() });
    }
    let binary = service_command_line(destination);
    let binary: Vec<u16> = binary.encode_utf16().chain(std::iter::once(0)).collect();
    let name = wide(SERVICE_NAME);
    let display = wide(SERVICE_DISPLAY_NAME);
    let service = unsafe {
        CreateServiceW(
            manager,
            name.as_ptr(),
            display.as_ptr(),
            SERVICE_ALL_ACCESS,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            binary.as_ptr(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
        )
    };
    if service.is_null() {
        let error = unsafe { GetLastError() };
        if error == 1073 {
            let existing = unsafe { OpenServiceW(manager, name.as_ptr(), SERVICE_ALL_ACCESS) };
            if existing.is_null() {
                unsafe {
                    CloseServiceHandle(manager);
                }
                bail!("打开已有安全桌面服务失败: {}", unsafe {
                    GetLastError()
                });
            }
            let changed = unsafe {
                ChangeServiceConfigW(
                    existing,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    binary.as_ptr(),
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    display.as_ptr(),
                )
            };
            let change_error = unsafe { GetLastError() };
            unsafe {
                CloseServiceHandle(existing);
                CloseServiceHandle(manager);
            }
            if changed == 0 {
                bail!("更新安全桌面服务失败: {change_error}");
            }
            return Ok(());
        }
        unsafe {
            CloseServiceHandle(manager);
        }
        bail!("创建安全桌面服务失败: {error}");
    }
    unsafe {
        CloseServiceHandle(service);
        CloseServiceHandle(manager);
    }
    Ok(())
}

fn start_service() -> Result<()> {
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        bail!("无法打开服务管理器: {}", unsafe { GetLastError() });
    }
    let name = wide(SERVICE_NAME);
    let service =
        unsafe { OpenServiceW(manager, name.as_ptr(), SERVICE_START | SERVICE_QUERY_STATUS) };
    if service.is_null() {
        unsafe {
            CloseServiceHandle(manager);
        }
        bail!("无法打开安全桌面服务: {}", unsafe {
            GetLastError()
        });
    }
    let started = unsafe { StartServiceW(service, 0, ptr::null()) };
    let error = unsafe { GetLastError() };
    unsafe {
        CloseServiceHandle(service);
        CloseServiceHandle(manager);
    }
    if started == 0 && error != ERROR_SERVICE_ALREADY_RUNNING {
        bail!("启动安全桌面服务失败: {error}");
    }
    Ok(())
}

fn wait_service_running(timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        if query_service_state().is_ok_and(|state| state.running) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("安全桌面服务未能在限定时间内进入 RUNNING 状态");
        }
        thread::sleep(Duration::from_millis(150));
    }
}

fn uninstall_service() -> Result<()> {
    stop_service_for_update()?;
    let manager = unsafe {
        OpenSCManagerW(
            ptr::null(),
            ptr::null(),
            SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE,
        )
    };
    if manager.is_null() {
        bail!("无法打开服务管理器: {}", unsafe { GetLastError() });
    }
    let name = wide(SERVICE_NAME);
    let service = unsafe { OpenServiceW(manager, name.as_ptr(), SERVICE_ALL_ACCESS) };
    if service.is_null() {
        let error = unsafe { GetLastError() };
        unsafe {
            CloseServiceHandle(manager);
        }
        if error == ERROR_SERVICE_DOES_NOT_EXIST {
            return Ok(());
        }
        bail!("无法打开安全桌面服务: {error}");
    }
    let deleted = unsafe { DeleteService(service) };
    unsafe {
        CloseServiceHandle(service);
        CloseServiceHandle(manager);
    }
    if deleted == 0 {
        bail!("删除安全桌面服务失败: {}", unsafe {
            GetLastError()
        });
    }
    Ok(())
}

fn service_is_current() -> bool {
    let Ok(source) = resolve_service_source() else {
        return false;
    };
    if !source.is_file() {
        return false;
    }
    let Ok(hash) = sha256_file(&source) else {
        return false;
    };
    let marker_ok = std::fs::read_to_string(version_path())
        .ok()
        .is_some_and(|value| value.trim() == expected_version_marker(&hash));
    if !marker_ok || read_install_token().is_err() {
        return false;
    }
    // The marker describes the source binary approved for install. Verify
    // the Program Files copy too; otherwise a modified or stale service
    // executable could keep running as LocalSystem while this check still
    // reports the installation as current.
    let installed = service_executable_path();
    let Ok(installed_hash) = sha256_file(&installed) else {
        return false;
    };
    if installed_hash != hash {
        return false;
    }
    query_service_state().is_ok_and(|state| {
        state.running
            && state.auto_start
            && service_account_is_system(&state.account)
            && service_binary_matches(&state.binary_path, &installed)
    })
}

fn expected_version_marker(binary_hash: &str) -> String {
    format!(
        "{SECURE_PROTOCOL_VERSION};{};{binary_hash}",
        env!("CARGO_PKG_VERSION")
    )
}

struct ServiceState {
    running: bool,
    auto_start: bool,
    binary_path: String,
    account: String,
}

fn query_service_state() -> Result<ServiceState> {
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        bail!("无法打开服务管理器: {}", unsafe { GetLastError() });
    }
    let name = wide(SERVICE_NAME);
    let service = unsafe {
        OpenServiceW(
            manager,
            name.as_ptr(),
            SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG,
        )
    };
    if service.is_null() {
        let error = unsafe { GetLastError() };
        unsafe {
            CloseServiceHandle(manager);
        }
        bail!("无法查询 Aurora 安全桌面服务: {error}");
    }
    let mut status: SERVICE_STATUS = unsafe { zeroed() };
    let queried = unsafe { QueryServiceStatus(service, &mut status) };
    if queried == 0 {
        let error = unsafe { GetLastError() };
        unsafe {
            CloseServiceHandle(service);
            CloseServiceHandle(manager);
        }
        bail!("读取安全桌面服务状态失败: {error}");
    }
    let mut needed = 0u32;
    unsafe {
        QueryServiceConfigW(service, ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 {
        let error = unsafe { GetLastError() };
        unsafe {
            CloseServiceHandle(service);
            CloseServiceHandle(manager);
        }
        bail!("读取安全桌面服务配置长度失败: {error}");
    }
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
    let ok = unsafe {
        QueryServiceConfigW(
            service,
            buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>(),
            needed,
            &mut needed,
        )
    };
    let config_error = unsafe { GetLastError() };
    unsafe {
        CloseServiceHandle(service);
        CloseServiceHandle(manager);
    }
    if ok == 0 {
        bail!("读取安全桌面服务配置失败: {config_error}");
    }
    let config = unsafe { &*(buffer.as_ptr().cast::<QUERY_SERVICE_CONFIGW>()) };
    Ok(ServiceState {
        running: status.dwCurrentState == SERVICE_RUNNING,
        auto_start: config.dwStartType == SERVICE_AUTO_START,
        binary_path: wide_ptr_to_string(config.lpBinaryPathName),
        account: wide_ptr_to_string(config.lpServiceStartName),
    })
}

fn wide_ptr_to_string(value: windows_sys::core::PWSTR) -> String {
    if value.is_null() {
        return String::new();
    }
    let mut length = 0;
    unsafe {
        while *value.add(length) != 0 {
            length += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(value, length))
    }
}

fn service_account_is_system(account: &str) -> bool {
    account.is_empty() || account.eq_ignore_ascii_case("LocalSystem")
}

fn service_binary_matches(actual: &str, expected: &Path) -> bool {
    let trimmed = actual.trim();
    let (exe, rest) = if let Some(after_open) = trimmed.strip_prefix('"') {
        let Some((exe, tail)) = after_open.split_once('"') else {
            return false;
        };
        (exe, tail.trim())
    } else {
        let Some((exe, tail)) = trimmed.rsplit_once(char::is_whitespace) else {
            return false;
        };
        (exe.trim(), tail.trim())
    };
    let expected = expected.to_string_lossy();
    exe.eq_ignore_ascii_case(&expected) && rest == SECURE_SERVICE_FLAG
}

fn run_session_helper(
    pipe_name: &str,
    input_pipe_name: &str,
    token: &str,
    parent_pid: u32,
) -> Result<()> {
    // The host maps normalized input against physical monitor pixels.
    // Without per-monitor awareness the helper receives scaled coordinates
    // and BitBlt reads a truncated rectangle on 125%/150% displays.
    crate::platform::become_dpi_aware();
    let mut locked = crate::platform::session_is_locked();
    if locked.is_none() {
        for _ in 0..3 {
            thread::sleep(Duration::from_millis(100));
            locked = crate::platform::session_is_locked();
            if locked.is_some() {
                break;
            }
        }
    }
    if locked != Some(true) {
        bail!("当前不是 Windows 锁屏状态；UAC 安全桌面拒绝远程输入");
    }
    let desktop =
        attach_to_input_desktop().context("安全桌面助手无法附加到当前输入桌面")?;
    log_service(&format!(
        "secure helper attached to input desktop {desktop}"
    ));
    let service_down = Arc::new(AtomicBool::new(false));
    let parent = unsafe { OpenProcess(SYNCHRONIZE, 0, parent_pid) };
    if parent.is_null() {
        bail!("安全桌面服务父进程已退出: {}", unsafe {
            GetLastError()
        });
    }
    let parent = parent as usize;
    let service_down_thread = service_down.clone();
    thread::Builder::new()
        .name("aurora-secure-parent".into())
        .spawn(move || {
            let parent = parent as HANDLE;
            unsafe {
                WaitForSingleObject(parent, u32::MAX);
                service_down_thread.store(true, Ordering::Release);
                CloseHandle(parent);
            }
        })
        .context("创建安全桌面父进程监视线程失败")?;
    let descriptor = SecurityDescriptor::from_sddl(BROKER_PIPE_SDDL)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    // 同时创建画面管道（握手后仅写入）与输入管道（仅读取），
    // 彻底避免同步句柄上的读写串行化死锁。
    let frames_name = wide(pipe_name);
    let frames_pipe = unsafe {
        CreateNamedPipeW(
            frames_name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            8,
            1,
            8 * 1024 * 1024,
            64 * 1024,
            0,
            &attributes,
        )
    };
    if frames_pipe == INVALID_HANDLE_VALUE {
        bail!("创建安全桌面画面管道失败: {}", unsafe {
            GetLastError()
        });
    }
    let input_name = wide(input_pipe_name);
    let input_pipe = unsafe {
        CreateNamedPipeW(
            input_name.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            8,
            1,
            0,
            256 * 1024,
            0,
            &attributes,
        )
    };
    if input_pipe == INVALID_HANDLE_VALUE {
        let error = unsafe { GetLastError() };
        unsafe {
            CloseHandle(frames_pipe);
        }
        bail!("创建安全桌面输入管道失败: {error}");
    }
    if !wait_for_client(frames_pipe, Duration::from_secs(15)) {
        unsafe {
            CloseHandle(input_pipe);
        }
        bail!("等待安全桌面画面客户端连接超时");
    }
    let mut frames_pipe = unsafe { File::from_raw_handle(frames_pipe as RawHandle) };
    let hello: HelperRequest =
        match read_message_timeout(&mut frames_pipe, HELPER_HANDSHAKE_TIMEOUT) {
            Ok(hello) => hello,
            Err(error) => {
                unsafe {
                    CloseHandle(input_pipe);
                }
                return Err(error);
            }
        };
    let HelperRequest::Hello {
        token: received_token,
        protocol,
        rect: requested_rect,
        fps: requested_fps,
    } = hello
    else {
        unsafe {
            CloseHandle(input_pipe);
        }
        bail!("安全桌面助手握手消息无效");
    };
    if protocol != SECURE_PROTOCOL_VERSION {
        let _ = write_message(
            &mut frames_pipe,
            &HelperResponse::Error {
                message: format!("安全桌面助手协议不匹配: {protocol}"),
            },
        );
        unsafe {
            CloseHandle(input_pipe);
        }
        bail!("安全桌面助手协议不匹配");
    }
    if !constant_time_equal(received_token.as_bytes(), token.as_bytes()) {
        let _ = write_message(
            &mut frames_pipe,
            &HelperResponse::Error {
                message: "安全桌面助手认证失败".into(),
            },
        );
        unsafe {
            CloseHandle(input_pipe);
        }
        bail!("安全桌面助手 token 校验失败");
    }
    let rect = sanitize_rect(requested_rect);
    let fps = requested_fps.clamp(5, 30);
    if let Err(error) = write_message(
        &mut frames_pipe,
        &HelperResponse::Ready {
            width: rect.width,
            height: rect.height,
        },
    ) {
        unsafe {
            CloseHandle(input_pipe);
        }
        return Err(error);
    }
    if !wait_for_client(input_pipe, Duration::from_secs(15)) {
        bail!("等待安全桌面输入客户端连接超时");
    }
    let mut input_pipe = unsafe { File::from_raw_handle(input_pipe as RawHandle) };
    let writer = Arc::new(StdMutex::new(frames_pipe));
    let stop = Arc::new(AtomicBool::new(false));
    let wake = Arc::new((StdMutex::new(false), std::sync::Condvar::new()));
    let capture_writer = writer.clone();
    let capture_stop = stop.clone();
    let capture_wake = wake.clone();
    thread::Builder::new()
        .name("aurora-winlogon-capture".into())
        .spawn(move || capture_loop(capture_writer, rect, fps, capture_stop, capture_wake))
        .context("创建 Winlogon 采集线程失败")?;

    let mut held_keys: Vec<String> = Vec::new();
    let mut held_buttons = [false; 3];
    loop {
        let request =
            match read_message_while_locked::<HelperRequest>(&mut input_pipe, &service_down) {
                Ok(Some(request)) => request,
                Ok(None) | Err(_) => break,
            };
        // The thread desktop stays attached to the previous desktop after a
        // lock-screen switch (LockApp on Default <-> LogonUI on Winlogon).
        // Re-check the WTS lock state before every injection so a stale helper
        // can never keep typing after unlock, and follow the active input
        // desktop while locked.
        if crate::platform::session_is_locked() != Some(true) {
            break;
        }
        if let Ok(Some(name)) = sync_input_desktop() {
            log_service(&format!(
                "secure helper input thread switched to desktop {name}"
            ));
        }
        match request {
            HelperRequest::Pointer { x, y } => {
                if let Err(error) = inject_pointer(x, y) {
                    let _ = send_helper_error(&writer, &error.to_string());
                } else {
                    if let Some((cx, cy, visible)) = sample_winlogon_cursor(rect) {
                        if let Ok(mut pipe) = writer.lock() {
                            let _ = write_message(
                                &mut *pipe,
                                &HelperResponse::Cursor {
                                    x: cx,
                                    y: cy,
                                    visible,
                                },
                            );
                        }
                    }
                    notify_capture_wake(&wake);
                }
            }
            HelperRequest::Button { button, action } => {
                if let Err(error) = inject_button(button, action) {
                    let _ = send_helper_error(&writer, &error.to_string());
                } else {
                    let index = match button {
                        MouseButton::Left => 0,
                        MouseButton::Right => 1,
                        MouseButton::Middle => 2,
                    };
                    held_buttons[index] = matches!(action, MouseEventKind::Down);
                    notify_capture_wake(&wake);
                }
            }
            HelperRequest::Wheel {
                horizontal,
                vertical,
            } => {
                if let Err(error) = inject_wheel(horizontal, vertical) {
                    let _ = send_helper_error(&writer, &error.to_string());
                } else {
                    notify_capture_wake(&wake);
                }
            }
            HelperRequest::Key(event) => {
                if let Err(error) = inject_key(&event) {
                    let _ = send_helper_error(&writer, &error.to_string());
                } else {
                    notify_capture_wake(&wake);
                }
                match event {
                    KeyEvent::Down { key } => {
                        if !held_keys.iter().any(|held| held == &key) {
                            held_keys.push(key);
                        }
                    }
                    KeyEvent::Up { key } => held_keys.retain(|held| held != &key),
                    KeyEvent::Text { .. } => {}
                }
            }
            HelperRequest::Stop => break,
            HelperRequest::Hello { .. } => {}
        }
    }
    stop.store(true, Ordering::Release);
    notify_capture_wake(&wake);
    for key in held_keys {
        let _ = inject_key(&KeyEvent::Up { key });
    }
    for (index, button) in [MouseButton::Left, MouseButton::Right, MouseButton::Middle]
        .into_iter()
        .enumerate()
    {
        if held_buttons[index] {
            let _ = inject_button(button, MouseEventKind::Up);
        }
    }
    Ok(())
}

fn notify_capture_wake(wake: &(StdMutex<bool>, std::sync::Condvar)) {
    let (lock, condvar) = wake;
    if let Ok(mut pending) = lock.lock() {
        *pending = true;
        condvar.notify_one();
    }
}

fn sanitize_rect(rect: ScreenRect) -> ScreenRect {
    let virtual_left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let virtual_top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let virtual_width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
    let virtual_height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;
    let left = rect
        .left
        .clamp(virtual_left, virtual_left + virtual_width as i32 - 1);
    let top = rect
        .top
        .clamp(virtual_top, virtual_top + virtual_height as i32 - 1);
    let width = rect.width.min(virtual_width).max(1);
    let height = rect.height.min(virtual_height).max(1);
    ScreenRect {
        left,
        top,
        width,
        height,
    }
}

fn capture_loop(
    writer: Arc<StdMutex<File>>,
    rect: ScreenRect,
    fps: u8,
    stop: Arc<AtomicBool>,
    wake: Arc<(StdMutex<bool>, std::sync::Condvar)>,
) {
    if let Err(error) = attach_to_input_desktop() {
        let _ = send_helper_error(&writer, &format!("采集线程无法附加到输入桌面: {error}"));
        return;
    }
    let interval = Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
    let mut previous: Option<Vec<u8>> = None;
    let mut last_cursor: Option<(i32, i32, bool)> = None;
    let mut last_sent: Option<Instant> = None;
    let mut last_lock_check = Instant::now();
    let mut consecutive_failures = 0u32;
    while !stop.load(Ordering::Acquire) {
        let started = Instant::now();
        if last_lock_check.elapsed() >= HELPER_IDLE_POLL {
            if crate::platform::session_is_locked() != Some(true) {
                stop.store(true, Ordering::Release);
                break;
            }
            last_lock_check = Instant::now();
        }
        match sync_input_desktop() {
            Ok(Some(name)) => {
                log_service(&format!("secure capture switched to desktop {name}"));
                previous = None;
            }
            Ok(None) => {}
            Err(error) => {
                consecutive_failures = consecutive_failures.saturating_add(1);
                if consecutive_failures >= 20 {
                    let _ = send_helper_error(&writer, &format!("安全桌面切换失败: {error}"));
                    stop.store(true, Ordering::Release);
                    break;
                }
                thread::sleep(Duration::from_millis(200));
                continue;
            }
        }
        let rgba = match capture_rect(rect) {
            Ok(rgba) => {
                consecutive_failures = 0;
                rgba
            }
            Err(error) => {
                consecutive_failures = consecutive_failures.saturating_add(1);
                // A display power transition or a desktop switch can make
                // BitBlt fail for a few frames. Keep the helper alive and
                // retry; only surface a persistent failure to the host.
                if consecutive_failures >= 20 {
                    let _ = send_helper_error(&writer, &format!("安全桌面采集持续失败: {error}"));
                    stop.store(true, Ordering::Release);
                    break;
                }
                thread::sleep(Duration::from_millis(200));
                continue;
            }
        };
        if let Some(cursor) = sample_winlogon_cursor(rect) {
            if last_cursor != Some(cursor) {
                last_cursor = Some(cursor);
                if let Ok(mut pipe) = writer.lock() {
                    if write_message(
                        &mut *pipe,
                        &HelperResponse::Cursor {
                            x: cursor.0,
                            y: cursor.1,
                            visible: cursor.2,
                        },
                    )
                    .is_err()
                    {
                        stop.store(true, Ordering::Release);
                        break;
                    }
                }
            }
        }
        let changed = previous.as_deref() != Some(rgba.as_raw().as_slice());
        let keepalive_due = last_sent.is_none_or(|at| at.elapsed() >= SECURE_KEEPALIVE_INTERVAL);
        if changed || keepalive_due {
            let (scaled, width, height) = crate::capture::downscale(&rgba, MAX_SECURE_WIDTH);
            match crate::capture::encode_raw_jpeg(&scaled, SECURE_JPEG_QUALITY) {
                Ok(jpeg) => {
                    let message = HelperResponse::Frame {
                        timestamp_ms: now_ms(),
                        width,
                        height,
                        jpeg,
                    };
                    let Ok(mut pipe) = writer.lock() else {
                        break;
                    };
                    if write_message(&mut *pipe, &message).is_err() {
                        stop.store(true, Ordering::Release);
                        break;
                    }
                    last_sent = Some(Instant::now());
                }
                Err(error) => {
                    let _ = send_helper_error(&writer, &error.to_string());
                    stop.store(true, Ordering::Release);
                    break;
                }
            }
            if changed {
                previous = Some(rgba.into_raw());
            }
        }
        let elapsed = started.elapsed();
        if elapsed < interval {
            let wait = interval - elapsed;
            let (lock, condvar) = &*wake;
            if let Ok(mut pending) = lock.lock() {
                if !*pending {
                    if let Ok((guard, _)) = condvar.wait_timeout(pending, wait) {
                        pending = guard;
                    } else {
                        continue;
                    }
                }
                *pending = false;
            } else {
                thread::sleep(wait);
            }
            let min_wait = SECURE_MIN_WAKE_INTERVAL.saturating_sub(started.elapsed());
            if !min_wait.is_zero() {
                thread::sleep(min_wait);
            }
        }
    }
}

fn sample_winlogon_cursor(rect: ScreenRect) -> Option<(i32, i32, bool)> {
    unsafe {
        let mut cursor: CURSORINFO = zeroed();
        cursor.cbSize = size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut cursor) == 0 {
            return None;
        }
        let visible = (cursor.flags & CURSOR_SHOWING) != 0 && !cursor.hCursor.is_null();
        Some((
            cursor.ptScreenPos.x - rect.left,
            cursor.ptScreenPos.y - rect.top,
            visible,
        ))
    }
}

fn send_helper_error(writer: &Arc<StdMutex<File>>, message: &str) -> Result<()> {
    let Ok(mut pipe) = writer.lock() else {
        bail!("安全桌面写入锁已损坏");
    };
    write_message(
        &mut *pipe,
        &HelperResponse::Error {
            message: message.to_string(),
        },
    )
}

fn capture_rect(rect: ScreenRect) -> Result<image::RgbaImage> {
    if rect.width == 0 || rect.height == 0 {
        bail!("安全桌面采集尺寸为空");
    }
    let driver = wide("DISPLAY");
    unsafe {
        // 优先使用当前 Winlogon 线程桌面 DC；不可用时回退 CreateDCW("DISPLAY")。
        let window_dc = GetDC(ptr::null_mut());
        let (screen, use_release_dc) = if !window_dc.is_null() {
            (window_dc, true)
        } else {
            let created = CreateDCW(driver.as_ptr(), ptr::null(), ptr::null(), ptr::null());
            if created.is_null() {
                bail!("无法创建安全桌面屏幕 DC");
            }
            (created, false)
        };
        let release_screen = |dc: HDC| {
            if use_release_dc {
                ReleaseDC(ptr::null_mut(), dc);
            } else {
                DeleteDC(dc);
            }
        };
        let memory = CreateCompatibleDC(screen);
        if memory.is_null() {
            release_screen(screen);
            bail!("无法创建安全桌面内存 DC");
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: rect.width as i32,
            biHeight: -(rect.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0,
            biSizeImage: rect.width * rect.height * 4,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let mut bits: *mut c_void = ptr::null_mut();
        let bitmap = CreateDIBSection(memory, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(memory);
            release_screen(screen);
            bail!("无法创建安全桌面位图");
        }
        let old = SelectObject(memory, bitmap);
        let mut copied = 0;
        for attempt in 0..3 {
            copied = BitBlt(
                memory,
                0,
                0,
                rect.width as i32,
                rect.height as i32,
                screen,
                rect.left,
                rect.top,
                SRCCOPY | CAPTUREBLT,
            );
            if copied != 0 {
                break;
            }
            if attempt < 2 {
                thread::sleep(Duration::from_millis(20));
            }
        }
        if copied != 0 {
            draw_cursor(memory, rect);
        }
        SelectObject(memory, old);
        if copied == 0 {
            DeleteObject(bitmap);
            DeleteDC(memory);
            release_screen(screen);
            bail!("BitBlt 无法读取 Winlogon 安全桌面");
        }
        let len = rect.width as usize * rect.height as usize * 4;
        let source = std::slice::from_raw_parts(bits as *const u8, len);
        let mut rgba = vec![0u8; len];
        for (source, target) in source.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
            target[0] = source[2];
            target[1] = source[1];
            target[2] = source[0];
            target[3] = 255;
        }
        DeleteObject(bitmap);
        DeleteDC(memory);
        release_screen(screen);
        image::RgbaImage::from_raw(rect.width, rect.height, rgba)
            .ok_or_else(|| anyhow!("安全桌面像素尺寸无效"))
    }
}

unsafe fn draw_cursor(dc: HDC, rect: ScreenRect) {
    let mut cursor: CURSORINFO = zeroed();
    cursor.cbSize = size_of::<CURSORINFO>() as u32;
    if GetCursorInfo(&mut cursor) == 0
        || cursor.flags & CURSOR_SHOWING == 0
        || cursor.hCursor.is_null()
    {
        return;
    }
    let mut info: ICONINFO = zeroed();
    let (hot_x, hot_y) = if GetIconInfo(cursor.hCursor, &mut info) != 0 {
        if !info.hbmColor.is_null() {
            DeleteObject(info.hbmColor);
        }
        if !info.hbmMask.is_null() {
            DeleteObject(info.hbmMask);
        }
        (info.xHotspot as i32, info.yHotspot as i32)
    } else {
        (0, 0)
    };
    DrawIconEx(
        dc,
        cursor.ptScreenPos.x - rect.left - hot_x,
        cursor.ptScreenPos.y - rect.top - hot_y,
        cursor.hCursor,
        0,
        0,
        0,
        ptr::null_mut(),
        DI_NORMAL,
    );
}

fn normalize_virtual_desktop_point(
    x: i32,
    y: i32,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
) -> (i32, i32) {
    let w = i64::from(width.max(1));
    let h = i64::from(height.max(1));
    let normalized_x = (((i64::from(x) - i64::from(left)) * 65_536) + (w / 2))
        .div_euclid(w)
        .clamp(0, 65_535) as i32;
    let normalized_y = (((i64::from(y) - i64::from(top)) * 65_536) + (h / 2))
        .div_euclid(h)
        .clamp(0, 65_535) as i32;
    (normalized_x, normalized_y)
}

fn inject_pointer(x: i32, y: i32) -> Result<()> {
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);
    let (normalized_x, normalized_y) =
        normalize_virtual_desktop_point(x, y, left, top, width, height);
    let mut input: INPUT = unsafe { zeroed() };
    input.r#type = INPUT_MOUSE;
    input.Anonymous.mi = windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEINPUT {
        dx: normalized_x,
        dy: normalized_y,
        mouseData: 0,
        dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        time: 0,
        dwExtraInfo: 0,
    };
    send_input(&input, "鼠标移动")
}

fn inject_button(button: MouseButton, action: MouseEventKind) -> Result<()> {
    let down = matches!(action, MouseEventKind::Down);
    let flag = match (button, down) {
        (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
        (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
        (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
        (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
        (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
    };
    let mut input: INPUT = unsafe { zeroed() };
    input.r#type = INPUT_MOUSE;
    input.Anonymous.mi = windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEINPUT {
        dx: 0,
        dy: 0,
        mouseData: 0,
        dwFlags: flag,
        time: 0,
        dwExtraInfo: 0,
    };
    send_input(&input, "鼠标按键")
}

fn inject_wheel(horizontal: i32, vertical: i32) -> Result<()> {
    if horizontal.unsigned_abs() > 2_400 || vertical.unsigned_abs() > 2_400 {
        bail!("安全桌面滚轮增量超出范围");
    }
    if vertical != 0 {
        let mut input: INPUT = unsafe { zeroed() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi = windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEINPUT {
            dx: 0,
            dy: 0,
            mouseData: vertical as u32,
            dwFlags: MOUSEEVENTF_WHEEL,
            time: 0,
            dwExtraInfo: 0,
        };
        send_input(&input, "垂直滚轮")?;
    }
    if horizontal != 0 {
        let mut input: INPUT = unsafe { zeroed() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi = windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEINPUT {
            dx: 0,
            dy: 0,
            mouseData: horizontal as u32,
            dwFlags: MOUSEEVENTF_HWHEEL,
            time: 0,
            dwExtraInfo: 0,
        };
        send_input(&input, "水平滚轮")?;
    }
    Ok(())
}

fn inject_key(event: &KeyEvent) -> Result<()> {
    match event {
        KeyEvent::Text { text } => {
            if text.len() > 4096 {
                bail!("安全桌面文本输入过长");
            }
            // Win10/11 LockApp 对真实 VK_SPACE 响应比 Unicode 空格更可靠。
            if text == " " {
                let scan = unsafe { MapVirtualKeyW(0x20, MAPVK_VK_TO_VSC) as u16 };
                send_keyboard(0x20, scan, 0, "空格")?;
                send_keyboard(0x20, scan, KEYEVENTF_KEYUP, "空格")?;
                return Ok(());
            }
            for unit in text.encode_utf16() {
                send_keyboard(0, unit, KEYEVENTF_UNICODE, "Unicode 文本")?;
                send_keyboard(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP, "Unicode 文本")?;
            }
        }
        KeyEvent::Down { key } => {
            let (vk, extended) = key_code(key)?;
            let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16 };
            send_keyboard(
                vk,
                scan,
                if extended { KEYEVENTF_EXTENDEDKEY } else { 0 },
                "按键",
            )?;
        }
        KeyEvent::Up { key } => {
            let (vk, extended) = key_code(key)?;
            let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16 };
            send_keyboard(
                vk,
                scan,
                KEYEVENTF_KEYUP | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 },
                "按键",
            )?;
        }
    }
    Ok(())
}

fn send_keyboard(vk: u16, scan: u16, flags: u32, operation: &str) -> Result<()> {
    let mut input: INPUT = unsafe { zeroed() };
    input.r#type = INPUT_KEYBOARD;
    input.Anonymous.ki = windows_sys::Win32::UI::Input::KeyboardAndMouse::KEYBDINPUT {
        wVk: vk,
        wScan: scan,
        dwFlags: flags,
        time: 0,
        dwExtraInfo: 0,
    };
    send_input(&input, operation)
}

fn send_input(input: &INPUT, operation: &str) -> Result<()> {
    let sent = unsafe { SendInput(1, input, size_of::<INPUT>() as i32) };
    if sent != 1 {
        bail!("安全桌面{operation}注入被 Windows 拒绝: {}", unsafe {
            GetLastError()
        });
    }
    Ok(())
}

fn key_code(code: &str) -> Result<(u16, bool)> {
    let simple = match code {
        "ArrowDown" => Some((0x28, true)),
        "ArrowLeft" => Some((0x25, true)),
        "ArrowRight" => Some((0x27, true)),
        "ArrowUp" => Some((0x26, true)),
        "Escape" => Some((0x1B, false)),
        "Tab" => Some((0x09, false)),
        "Backspace" => Some((0x08, false)),
        "Enter" => Some((0x0D, false)),
        "NumpadEnter" => Some((0x0D, true)),
        "Insert" => Some((0x2D, true)),
        "Delete" => Some((0x2E, true)),
        "Home" => Some((0x24, true)),
        "End" => Some((0x23, true)),
        "PageUp" => Some((0x21, true)),
        "PageDown" => Some((0x22, true)),
        "Space" => Some((0x20, false)),
        "Minus" => Some((0xBD, false)),
        "Equal" => Some((0xBB, false)),
        "BracketLeft" => Some((0xDB, false)),
        "BracketRight" => Some((0xDD, false)),
        "Backslash" => Some((0xDC, false)),
        "Semicolon" => Some((0xBA, false)),
        "Quote" => Some((0xDE, false)),
        "Comma" => Some((0xBC, false)),
        "Period" => Some((0xBE, false)),
        "Slash" => Some((0xBF, false)),
        "Backquote" => Some((0xC0, false)),
        "ControlLeft" => Some((0xA2, false)),
        "ControlRight" => Some((0xA3, true)),
        "ShiftLeft" => Some((0xA0, false)),
        "ShiftRight" => Some((0xA1, false)),
        "AltLeft" => Some((0xA4, false)),
        "AltRight" => Some((0xA5, true)),
        "MetaLeft" => Some((0x5B, true)),
        "MetaRight" => Some((0x5C, true)),
        "CapsLock" => Some((0x14, false)),
        "NumLock" => Some((0x90, true)),
        "ScrollLock" => Some((0x91, false)),
        "PrintScreen" => Some((0x2C, true)),
        "Pause" => Some((0x13, false)),
        "ContextMenu" => Some((0x5D, true)),
        "NumpadAdd" => Some((0x6B, false)),
        "NumpadSubtract" => Some((0x6D, false)),
        "NumpadMultiply" => Some((0x6A, false)),
        "NumpadDivide" => Some((0x6F, true)),
        "NumpadDecimal" => Some((0x6E, false)),
        _ => None,
    };
    if let Some(value) = simple {
        return Ok(value);
    }
    if let Some(letter) = code.strip_prefix("Key") {
        let bytes = letter.as_bytes();
        if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() {
            return Ok((bytes[0].to_ascii_uppercase() as u16, false));
        }
    }
    if let Some(digit) = code.strip_prefix("Digit") {
        let bytes = digit.as_bytes();
        if bytes.len() == 1 && bytes[0].is_ascii_digit() {
            return Ok((bytes[0] as u16, false));
        }
    }
    if let Some(digit) = code.strip_prefix("Numpad") {
        if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() {
            return Ok((0x60 + u16::from(digit.as_bytes()[0] - b'0'), false));
        }
    }
    if let Some(number) = code.strip_prefix('F') {
        if let Ok(number) = number.parse::<u8>() {
            if (1..=24).contains(&number) {
                return Ok((0x70 + u16::from(number - 1), false));
            }
        }
    }
    if let Some(hex) = code.strip_prefix("Virtual") {
        let value = u16::from_str_radix(hex, 16).map_err(|_| anyhow!("无效虚拟键码"))?;
        if value == 0 || value > 0xFF {
            bail!("虚拟键码超出范围");
        }
        return Ok((value, false));
    }
    bail!("未知按键 {code}")
}

fn attach_to_input_desktop() -> Result<String> {
    unsafe {
        let desktop = OpenInputDesktop(0, 0, GENERIC_ALL);
        if desktop.is_null() {
            bail!("OpenInputDesktop 失败: {}", GetLastError());
        }
        let name = desktop_name(desktop)?;
        if SetThreadDesktop(desktop) == 0 {
            let error = GetLastError();
            CloseDesktop(desktop);
            bail!("SetThreadDesktop 失败: {error}");
        }
        CloseDesktop(desktop);
        Ok(name)
    }
}

/// Re-attaches the calling thread when the input desktop changed (LockApp on
/// Default <-> LogonUI on Winlogon). Returns the new name after a switch.
fn sync_input_desktop() -> Result<Option<String>> {
    unsafe {
        let desktop = OpenInputDesktop(0, 0, GENERIC_ALL);
        if desktop.is_null() {
            bail!("OpenInputDesktop 失败: {}", GetLastError());
        }
        let input_name = match desktop_name(desktop) {
            Ok(name) => name,
            Err(error) => {
                CloseDesktop(desktop);
                return Err(error);
            }
        };
        let current = desktop_short_name().unwrap_or_default();
        if current.eq_ignore_ascii_case(&input_name) {
            CloseDesktop(desktop);
            return Ok(None);
        }
        if SetThreadDesktop(desktop) == 0 {
            let error = GetLastError();
            CloseDesktop(desktop);
            bail!("SetThreadDesktop 失败: {error}");
        }
        Ok(Some(input_name)) // keep the handle open: it is now the thread desktop
    }
}

fn desktop_short_name() -> Result<String> {
    unsafe {
        // The capture thread already lives on Winlogon. Query that thread's
        // own desktop instead of opening (and closing) a new input-desktop
        // handle on every frame, which leaked handles and could race desktop
        // switches.
        let desktop = GetThreadDesktop(GetCurrentThreadId());
        if desktop.is_null() {
            bail!("GetThreadDesktop 失败: {}", GetLastError());
        }
        desktop_name(desktop)
    }
}

unsafe fn desktop_name(desktop: HDESK) -> Result<String> {
    let mut needed = 0u32;
    GetUserObjectInformationW(desktop, UOI_NAME, ptr::null_mut(), 0, &mut needed);
    if needed == 0 {
        bail!("读取输入桌面名称长度失败: {}", GetLastError());
    }
    let mut buffer = vec![0u16; (needed as usize).div_ceil(2)];
    if GetUserObjectInformationW(
        desktop,
        UOI_NAME,
        buffer.as_mut_ptr().cast(),
        needed,
        &mut needed,
    ) == 0
    {
        bail!("读取输入桌面名称失败: {}", GetLastError());
    }
    let len = buffer
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(buffer.len());
    Ok(String::from_utf16_lossy(&buffer[..len]))
}

fn open_pipe(name: &str, timeout: Duration) -> Result<File> {
    open_pipe_access(
        name,
        timeout,
        windows_sys::Win32::Foundation::GENERIC_READ
            | windows_sys::Win32::Foundation::GENERIC_WRITE,
    )
}

fn open_pipe_write(name: &str, timeout: Duration) -> Result<File> {
    open_pipe_access(name, timeout, windows_sys::Win32::Foundation::GENERIC_WRITE)
}

fn open_pipe_access(name: &str, timeout: Duration, access: u32) -> Result<File> {
    let name = wide(name);
    let deadline = Instant::now() + timeout;
    loop {
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                access,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            return Ok(unsafe { File::from_raw_handle(handle as RawHandle) });
        }
        let error = unsafe { GetLastError() };
        if !matches!(
            error,
            ERROR_FILE_NOT_FOUND | ERROR_PIPE_BUSY | ERROR_NO_DATA
        ) || Instant::now() >= deadline
        {
            bail!("打开命名管道失败: {error}");
        }
        unsafe {
            WaitNamedPipeW(name.as_ptr(), 200);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for_client(pipe: HANDLE, timeout: Duration) -> bool {
    // The helper pipe is opened in synchronous mode. ConnectNamedPipe with an
    // OVERLAPPED structure on such a handle ignores the event and can block
    // forever. Run the blocking connect on a worker and close the instance at
    // the deadline; the helper process exits immediately afterwards, so a
    // still-blocked worker cannot leak beyond this process.
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = pipe as usize;
    thread::spawn(move || {
        let _ = tx.send(connect_client_blocking(handle as HANDLE));
    });
    match rx.recv_timeout(timeout) {
        Ok(true) => true,
        Ok(false) => {
            unsafe {
                CloseHandle(pipe);
            }
            false
        }
        Err(_) => {
            unsafe {
                CloseHandle(pipe);
            }
            false
        }
    }
}

fn connect_client_blocking(pipe: HANDLE) -> bool {
    unsafe {
        let connected = ConnectNamedPipe(pipe, ptr::null_mut());
        let error = GetLastError();
        connected != 0 || error == ERROR_PIPE_CONNECTED
    }
}

fn read_message<T: DeserializeOwned>(reader: &mut File) -> Result<T> {
    let mut length = [0u8; 4];
    reader
        .read_exact(&mut length)
        .context("读取 IPC 长度失败")?;
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_IPC_MESSAGE {
        bail!("IPC 消息长度无效: {length}");
    }
    let mut data = vec![0u8; length];
    reader.read_exact(&mut data).context("读取 IPC 消息失败")?;
    bincode::deserialize(&data).context("解析 IPC 消息失败")
}

fn read_message_timeout<T: DeserializeOwned>(reader: &mut File, timeout: Duration) -> Result<T> {
    let deadline = Instant::now() + timeout;
    let mut length = [0u8; 4];
    read_exact_until(reader, &mut length, deadline).context("读取 IPC 长度超时")?;
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_IPC_MESSAGE {
        bail!("IPC 消息长度无效: {length}");
    }
    let mut data = vec![0u8; length];
    read_exact_until(reader, &mut data, deadline).context("读取 IPC 消息超时")?;
    bincode::deserialize(&data).context("解析 IPC 消息失败")
}

/// Waits for one helper request without ever blocking past a lock-state
/// change. Returning `None` tells the helper to shut down.
fn read_message_while_locked<T: DeserializeOwned>(
    reader: &mut File,
    service_down: &AtomicBool,
) -> Result<Option<T>> {
    let mut last_lock_check = Instant::now();
    loop {
        if service_down.load(Ordering::Acquire) {
            return Ok(None);
        }
        if last_lock_check.elapsed() >= HELPER_IDLE_POLL {
            if crate::platform::session_is_locked() != Some(true) {
                return Ok(None);
            }
            last_lock_check = Instant::now();
        }
        if pipe_available(reader)? == 0 {
            thread::sleep(Duration::from_millis(20));
            continue;
        }
        return read_message_timeout(reader, HELPER_MESSAGE_TIMEOUT).map(Some);
    }
}

fn read_exact_until(reader: &mut File, buffer: &mut [u8], deadline: Instant) -> Result<()> {
    let mut offset = 0;
    while offset < buffer.len() {
        if Instant::now() >= deadline {
            bail!("命名管道读取超时");
        }
        let available = pipe_available(reader)?;
        if available == 0 {
            thread::sleep(Duration::from_millis(5));
            continue;
        }
        let take = (buffer.len() - offset).min(available as usize);
        reader.read_exact(&mut buffer[offset..offset + take])?;
        offset += take;
    }
    Ok(())
}

fn pipe_available(pipe: &File) -> Result<u32> {
    let mut available = 0u32;
    let ok = unsafe {
        PeekNamedPipe(
            std::os::windows::io::AsRawHandle::as_raw_handle(pipe) as HANDLE,
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            &mut available,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error()).context("读取命名管道可用字节失败");
    }
    Ok(available)
}

fn write_message<T: Serialize>(writer: &mut File, message: &T) -> Result<()> {
    let data = bincode::serialize(message).context("序列化 IPC 消息失败")?;
    if data.is_empty() || data.len() > MAX_IPC_MESSAGE {
        bail!("IPC 消息过大");
    }
    writer.write_all(&(data.len() as u32).to_le_bytes())?;
    writer.write_all(&data)?;
    writer.flush()?;
    Ok(())
}

struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

impl SecurityDescriptor {
    fn from_sddl(sddl: &str) -> Result<Self> {
        let mut wide = wide(sddl);
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_mut_ptr(),
                1,
                &mut descriptor,
                ptr::null_mut(),
            )
        };
        if ok == 0 || descriptor.is_null() {
            bail!("创建安全描述符失败: {}", unsafe { GetLastError() });
        }
        Ok(Self(descriptor))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

fn read_install_token() -> Result<String> {
    let token = std::fs::read_to_string(token_path()).context("读取安全桌面 token 失败")?;
    let token = token.trim().to_string();
    if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("安全桌面 token 格式无效");
    }
    Ok(token)
}

fn write_install_token(extra_user_sid: Option<&str>) -> Result<()> {
    let token = if let Ok(token) = read_install_token() {
        token
    } else {
        random_token()
    };
    std::fs::write(token_path(), token.as_bytes()).context("写入安全桌面 token 失败")?;
    restrict_file_to_users(&token_path(), extra_user_sid)?;
    Ok(())
}

fn write_version_marker(binary_hash: &str) -> Result<()> {
    std::fs::write(version_path(), expected_version_marker(binary_hash))
        .context("写入安全桌面服务版本失败")?;
    Ok(())
}

fn restrict_file_to_users(path: &Path, extra_user_sid: Option<&str>) -> Result<()> {
    let sid = current_user_sid()?;
    let mut sddl = format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{sid})");
    if let Some(extra) = extra_user_sid.filter(|extra| valid_sid(extra) && *extra != sid.as_str()) {
        sddl.push_str(&format!("(A;;FA;;;{extra})"));
    }
    let descriptor = SecurityDescriptor::from_sddl(&sddl)?;
    let mut path = wide(path.as_os_str());
    let ok = unsafe {
        SetFileSecurityW(
            path.as_mut_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor.0,
        )
    };
    if ok == 0 {
        bail!("设置安全桌面 token 文件权限失败: {}", unsafe {
            GetLastError()
        });
    }
    Ok(())
}

pub(crate) fn valid_sid(sid: &str) -> bool {
    if sid.len() > 184 {
        return false;
    }
    let mut parts = sid.split('-');
    if parts.next() != Some("S") || parts.next() != Some("1") {
        return false;
    }
    let mut sub_authorities = 0usize;
    for part in parts {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        sub_authorities += 1;
    }
    sub_authorities > 0
}

pub(crate) fn current_user_sid() -> Result<String> {
    unsafe {
        let mut token: HANDLE = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            bail!("打开当前用户令牌失败: {}", GetLastError());
        }
        let mut needed = 0u32;
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            CloseHandle(token);
            bail!("读取用户 SID 长度失败: {}", GetLastError());
        }
        let mut buffer = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        );
        CloseHandle(token);
        if ok == 0 {
            bail!("读取用户 SID 失败: {}", GetLastError());
        }
        let user = ptr::read_unaligned(buffer.as_ptr().cast::<TOKEN_USER>());
        let mut string_sid = ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut string_sid) == 0 {
            bail!("转换用户 SID 失败: {}", GetLastError());
        }
        let length = wcs_len(string_sid);
        let result = String::from_utf16_lossy(std::slice::from_raw_parts(string_sid, length));
        LocalFree(string_sid.cast());
        Ok(result)
    }
}

fn random_token() -> String {
    format!(
        "{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    )
}

fn constant_time_equal(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut different = 0u8;
    for (left, right) in left.iter().zip(right) {
        different |= left ^ right;
    }
    different == 0
}

fn service_executable_path() -> PathBuf {
    install_dir().join("aurora-secure-service.exe")
}

fn install_dir() -> PathBuf {
    std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
        .join("Aurora Desk")
}

fn data_dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("Aurora Desk")
}

fn token_path() -> PathBuf {
    data_dir().join("secure-ipc.token")
}

fn version_path() -> PathBuf {
    data_dir().join("secure-service.version")
}

fn log_path() -> PathBuf {
    data_dir().join("secure-service.log")
}

fn log_service(message: &str) {
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        let _ = writeln!(
            file,
            "[{}] {}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|time| time.as_secs())
                .unwrap_or(0),
            message
        );
    }
}

fn wide<T: AsRef<std::ffi::OsStr>>(value: T) -> Vec<u16> {
    value
        .as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

unsafe fn wcs_len(mut value: windows_sys::core::PCWSTR) -> usize {
    let mut length = 0;
    while !value.is_null() && *value != 0 {
        length += 1;
        value = value.add(1);
    }
    length
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_code_maps_letters_digits_and_symbols() {
        assert_eq!(key_code("KeyA").unwrap(), (0x41, false));
        assert_eq!(key_code("KeyZ").unwrap(), (0x5A, false));
        assert_eq!(key_code("Digit0").unwrap(), (0x30, false));
        assert_eq!(key_code("Digit9").unwrap(), (0x39, false));
        assert_eq!(key_code("Minus").unwrap(), (0xBD, false));
        assert_eq!(key_code("Equal").unwrap(), (0xBB, false));
        assert_eq!(key_code("Backslash").unwrap(), (0xDC, false));
        assert_eq!(key_code("Semicolon").unwrap(), (0xBA, false));
        assert_eq!(key_code("Quote").unwrap(), (0xDE, false));
        assert_eq!(key_code("Comma").unwrap(), (0xBC, false));
        assert_eq!(key_code("Period").unwrap(), (0xBE, false));
        assert_eq!(key_code("Slash").unwrap(), (0xBF, false));
        assert_eq!(key_code("Backquote").unwrap(), (0xC0, false));
    }

    #[test]
    fn key_code_maps_extended_and_numpad_keys() {
        assert_eq!(key_code("ArrowLeft").unwrap(), (0x25, true));
        assert_eq!(key_code("Delete").unwrap(), (0x2E, true));
        assert_eq!(key_code("ControlRight").unwrap(), (0xA3, true));
        assert_eq!(key_code("NumpadEnter").unwrap(), (0x0D, true));
        assert_eq!(key_code("Numpad5").unwrap(), (0x65, false));
        assert_eq!(key_code("Numpad0").unwrap(), (0x60, false));
        assert_eq!(key_code("F1").unwrap(), (0x70, false));
        assert_eq!(key_code("F24").unwrap(), (0x87, false));
        assert_eq!(key_code("Virtual1B").unwrap(), (0x1B, false));
    }

    #[test]
    fn key_code_rejects_malformed_names() {
        for name in [
            "",
            "Key",
            "KeyAB",
            "Digit",
            "DigitA",
            "F0",
            "F25",
            "Virtual0",
            "Virtual100",
            "Unknown",
        ] {
            assert!(key_code(name).is_err(), "{name} should be rejected");
        }
    }

    #[test]
    fn token_comparison_is_exact_and_length_safe() {
        assert!(constant_time_equal(b"abc", b"abc"));
        assert!(!constant_time_equal(b"abc", b"abd"));
        assert!(!constant_time_equal(b"abc", b"ab"));
        assert!(!constant_time_equal(b"", b"a"));
        assert!(constant_time_equal(b"", b""));
    }

    #[test]
    fn sid_validation_accepts_only_local_sid_shapes() {
        assert!(valid_sid("S-1-5-21-1004336348-1177238915-682003330-1001"));
        assert!(!valid_sid("S-2-5-21-1"));
        assert!(!valid_sid("S-1-5-21-1;D:(A;;GA;;;WD)"));
        assert!(!valid_sid("user"));
        assert!(!valid_sid(&"S-1-5-21-".repeat(30)));
    }

    #[test]
    fn service_binary_match_handles_quotes_and_case() {
        let expected = Path::new(r"C:\Program Files\Aurora Desk\aurora-secure-service.exe");
        assert!(service_binary_matches(
            r#""C:\Program Files\Aurora Desk\aurora-secure-service.exe" --secure-service"#,
            expected
        ));
        assert!(service_binary_matches(
            r#"c:\program files\aurora desk\AURORA-SECURE-SERVICE.EXE --secure-service"#,
            expected
        ));
        assert!(service_binary_matches(
            r#""c:\program files\aurora desk\AURORA-SECURE-SERVICE.EXE" --secure-service"#,
            expected
        ));
        // 旧版未带 --secure-service 参数的已安装服务需被识别为过期并自动升级。
        assert!(!service_binary_matches(
            r#""C:\Program Files\Aurora Desk\aurora-secure-service.exe""#,
            expected
        ));
        assert!(!service_binary_matches(
            r#""C:\Temp\aurora-secure-service.exe" --secure-service"#,
            expected
        ));
        assert!(!service_binary_matches(
            r#""C:\Program Files\Aurora Desk\aurora-secure-service.exe" --secure-service --extra"#,
            expected
        ));
    }

    #[test]
    fn version_marker_binds_protocol_version_and_binary_hash() {
        let marker = expected_version_marker("abc123");
        assert!(marker.starts_with(&format!("{SECURE_PROTOCOL_VERSION};")));
        assert_eq!(SECURE_PROTOCOL_VERSION, 2);
        assert!(marker.contains(env!("CARGO_PKG_VERSION")));
        assert!(marker.ends_with(";abc123"));
    }

    #[test]
    fn parse_helper_args_reads_dual_pipes() {
        let args = vec![
            "--pipe".into(),
            r"\\.\pipe\frames".into(),
            "--input-pipe".into(),
            r"\\.\pipe\input".into(),
            "--token".into(),
            "deadbeef".into(),
            "--parent".into(),
            "4242".into(),
        ];
        let (frames, input, token, parent) = parse_helper_args(&args).unwrap();
        assert_eq!(frames, r"\\.\pipe\frames");
        assert_eq!(input, r"\\.\pipe\input");
        assert_eq!(token, "deadbeef");
        assert_eq!(parent, 4242);

        let missing_input = vec![
            "--pipe".into(),
            r"\\.\pipe\frames".into(),
            "--token".into(),
            "deadbeef".into(),
            "--parent".into(),
            "4242".into(),
        ];
        assert!(parse_helper_args(&missing_input).is_err());
    }

    #[test]
    fn virtual_desktop_normalization_handles_4k_and_negative_offsets() {
        assert_eq!(
            normalize_virtual_desktop_point(0, 0, 0, 0, 3840, 2160),
            (0, 0)
        );
        assert_eq!(
            normalize_virtual_desktop_point(3839, 2159, 0, 0, 3840, 2160),
            (65_519, 65_506)
        );
        // 副屏负偏移：(-1920, 0) 左侧边缘映射到 0，(1919, 1079) 右下角接近 65535。
        let (left_x, left_y) = normalize_virtual_desktop_point(-1920, 0, -1920, 0, 3840, 1080);
        let (right_x, right_y) = normalize_virtual_desktop_point(1919, 1079, -1920, 0, 3840, 1080);
        assert_eq!((left_x, left_y), (0, 0));
        assert!(right_x > 65_500 && right_y > 65_470);
        // 越界坐标会被钳制到 [0, 65535]。
        assert_eq!(
            normalize_virtual_desktop_point(-5000, 9999, 0, 0, 1920, 1080),
            (0, 65_535)
        );
    }
}
