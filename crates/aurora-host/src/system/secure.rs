//! Windows 安全桌面 LocalSystem 服务与 Winlogon 锁屏桥接（对应 Java 工程中的 `infrastructure.system` 层）。
//!
//! LocalSystem 服务会在 `winsta0\Winlogon` 上启动一个短生命周期助手进程。
//! 该助手通过 GDI 采集任意 Windows 安全桌面（Win+L 锁屏、UAC 确认弹窗、Ctrl+Alt+Del SAS），
//! 并通过 `SendInput` 注入输入；普通用户进程无需直接访问安全桌面。
//! IPC 使用每次安装生成的独立令牌，助手会持续跟随当前输入桌面（Default/Winlogon），直到被控端关闭通道。

use anyhow::{anyhow, bail, Context, Result}; // 引入模块 anyhow::
use aurora_proto::proto::{KeyEvent, MouseButton, MouseEventKind}; // 引入模块 aurora_proto::proto::
use serde::{de::DeserializeOwned, Deserialize, Serialize}; // 引入模块 serde::
use sha2::{Digest, Sha256}; // 引入模块 sha2::
use std::{ // 引入模块 std::
    ffi::c_void, // 字段/参数 ffi
    fs::{File, OpenOptions}, // 字段/参数 fs
    io::{Read, Write}, // 字段/参数 io
    mem::{size_of, zeroed}, // 字段/参数 mem
    os::windows::io::{FromRawHandle, RawHandle}, // 字段/参数 os
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt}, // 字段/参数 os
    path::{Path, PathBuf}, // 字段/参数 path
    ptr, // 传入或列举 ptr
    sync::{ // 字段/参数 sync
        atomic::{AtomicBool, Ordering}, // 字段/参数 atomic
        Arc, Mutex as StdMutex, // 构造或分支 Arc
    }, // 结束代码块
    thread, // 传入或列举 thread
    time::{Duration, Instant, SystemTime, UNIX_EPOCH}, // 字段/参数 time
}; // 结束代码块
use windows_sys::Win32::{ // 引入模块 windows_sys::Win32::
    Foundation::{ // 执行语句
        CloseHandle, GetLastError, LocalFree, SetLastError, ERROR_ACCESS_DENIED, // 构造或分支 CloseHandle
        ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, // 构造或分支 ERROR_ALREADY_EXISTS
        ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST, GENERIC_ALL, HANDLE, // 构造或分支 ERROR_SERVICE_ALREADY_RUNNING
        INVALID_HANDLE_VALUE, WAIT_TIMEOUT, // 构造或分支 INVALID_HANDLE_VALUE
    }, // 结束代码块
    Graphics::Gdi::{ // 执行语句
        BitBlt, CreateCompatibleDC, CreateDCW, CreateDIBSection, DeleteDC, DeleteObject, GetDC, // 构造或分支 BitBlt
        ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC, // 构造或分支 ReleaseDC
    }, // 结束代码块
    Security::Authorization::{ // 执行语句
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, // 构造或分支 ConvertSidToStringSidW
    }, // 结束代码块
    Security::{ // 执行语句
        AdjustTokenPrivileges, DuplicateTokenEx, GetTokenInformation, LookupPrivilegeValueW, // 构造或分支 AdjustTokenPrivileges
        SetFileSecurityW, SetTokenInformation, TokenPrimary, TokenSessionId, TokenUser, // 构造或分支 SetFileSecurityW
        DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, // 构造或分支 DACL_SECURITY_INFORMATION
        SECURITY_ATTRIBUTES, SE_ASSIGNPRIMARYTOKEN_NAME, SE_INCREASE_QUOTA_NAME, // 构造或分支 SECURITY_ATTRIBUTES
        SE_PRIVILEGE_ENABLED, SE_TCB_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_ASSIGN_PRIMARY, // 构造或分支 SE_PRIVILEGE_ENABLED
        TOKEN_DUPLICATE, TOKEN_PRIVILEGES, TOKEN_QUERY, TOKEN_USER, // 构造或分支 TOKEN_DUPLICATE
    }, // 结束代码块
    Storage::FileSystem::{ // 执行语句
        CreateFileW, MoveFileExW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_SHARE_READ, // 构造或分支 CreateFileW
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, // 构造或分支 MOVEFILE_REPLACE_EXISTING
        PIPE_ACCESS_INBOUND, SYNCHRONIZE, // 构造或分支 PIPE_ACCESS_INBOUND
    }, // 结束代码块
    System::{ // 执行语句
        Pipes::{ConnectNamedPipe, CreateNamedPipeW, PeekNamedPipe, WaitNamedPipeW}, // 执行语句
        Services::{ // 执行语句
            ChangeServiceConfigW, CloseServiceHandle, ControlService, CreateServiceW, // 构造或分支 ChangeServiceConfigW
            DeleteService, OpenSCManagerW, OpenServiceW, QueryServiceConfigW, QueryServiceStatus, // 构造或分支 DeleteService
            RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW, // 构造或分支 RegisterServiceCtrlHandlerExW
            StartServiceW, QUERY_SERVICE_CONFIGW, SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE, // 构造或分支 StartServiceW
            SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS, SERVICE_AUTO_START, SERVICE_CONTROL_STOP, // 构造或分支 SERVICE_ACCEPT_STOP
            SERVICE_ERROR_NORMAL, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING, // 构造或分支 SERVICE_ERROR_NORMAL
            SERVICE_START, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STOPPED, // 构造或分支 SERVICE_START
            SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, // 构造或分支 SERVICE_STOP_PENDING
        }, // 结束代码块
        StationsAndDesktops::{ // 执行语句
            CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop, // 构造或分支 CloseDesktop
            SetThreadDesktop, HDESK, UOI_NAME, // 构造或分支 SetThreadDesktop
        }, // 结束代码块
        Threading::{ // 执行语句
            CreateProcessAsUserW, GetCurrentProcess, GetCurrentThreadId, OpenProcess, // 构造或分支 CreateProcessAsUserW
            OpenProcessToken, TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW, // 构造或分支 OpenProcessToken
            CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW, // 构造或分支 CREATE_UNICODE_ENVIRONMENT
        }, // 结束代码块
    }, // 结束代码块
    UI::{ // 执行语句
        Input::KeyboardAndMouse::{ // 执行语句
            MapVirtualKeyW, SendInput, INPUT, INPUT_KEYBOARD, INPUT_MOUSE, KEYEVENTF_EXTENDEDKEY, // 构造或分支 MapVirtualKeyW
            KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, // 构造或分支 KEYEVENTF_KEYUP
            MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, // 构造或分支 MOUSEEVENTF_LEFTDOWN
            MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, // 构造或分支 MOUSEEVENTF_MOVE
            MOUSEEVENTF_WHEEL, // 构造或分支 MOUSEEVENTF_WHEEL
        }, // 结束代码块
        WindowsAndMessaging::{ // 执行语句
            DrawIconEx, GetCursorInfo, GetIconInfo, GetSystemMetrics, CURSORINFO, ICONINFO, SW_HIDE, // 构造或分支 DrawIconEx
        }, // 结束代码块
    }, // 结束代码块
}; // 结束代码块

const SECURE_PROTOCOL_VERSION: u16 = 3; // 定义常量 SECURE_PROTOCOL_VERSION
pub const SECURE_SERVICE_FLAG: &str = "--secure-service"; // 定义常量 SECURE_SERVICE_FLAG
const SERVICE_NAME: &str = "AuroraDeskSecure"; // 定义常量 SERVICE_NAME
const SERVICE_DISPLAY_NAME: &str = "Aurora Desk Secure Desktop"; // 定义常量 SERVICE_DISPLAY_NAME
const BROKER_PIPE: &str = r"\\.\pipe\aurora-desk-secure-broker-v1"; // 定义常量 BROKER_PIPE
const MAX_IPC_MESSAGE: usize = 48 * 1024 * 1024; // 定义常量 MAX_IPC_MESSAGE
const MAX_SECURE_WIDTH: u32 = 1920; // 定义常量 MAX_SECURE_WIDTH
const SECURE_JPEG_QUALITY: u8 = 72; // 定义常量 SECURE_JPEG_QUALITY
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15); // 定义常量 CONNECT_TIMEOUT

const BROKER_PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;IU)"; // 定义常量 BROKER_PIPE_SDDL
const ERROR_NOT_ALL_ASSIGNED: u32 = 1300; // 定义常量 ERROR_NOT_ALL_ASSIGNED
const ERROR_NO_DATA: u32 = 232; // 定义常量 ERROR_NO_DATA
const MAXIMUM_ALLOWED: u32 = 0x0200_0000; // 定义常量 MAXIMUM_ALLOWED
const SRCCOPY: u32 = 0x00CC_0020; // 定义常量 SRCCOPY
const CAPTUREBLT: u32 = 0x4000_0000; // 定义常量 CAPTUREBLT
const DI_NORMAL: u32 = 3; // 定义常量 DI_NORMAL
const CURSOR_SHOWING: u32 = 1; // 定义常量 CURSOR_SHOWING
const SM_XVIRTUALSCREEN: i32 = 76; // 定义常量 SM_XVIRTUALSCREEN
const SM_YVIRTUALSCREEN: i32 = 77; // 定义常量 SM_YVIRTUALSCREEN
const SM_CXVIRTUALSCREEN: i32 = 78; // 定义常量 SM_CXVIRTUALSCREEN
const SM_CYVIRTUALSCREEN: i32 = 79; // 定义常量 SM_CYVIRTUALSCREEN
const BROKER_REQUEST_TIMEOUT: Duration = Duration::from_secs(5); // 定义常量 BROKER_REQUEST_TIMEOUT
const HELPER_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15); // 定义常量 HELPER_HANDSHAKE_TIMEOUT
const HELPER_MESSAGE_TIMEOUT: Duration = Duration::from_secs(2); // 定义常量 HELPER_MESSAGE_TIMEOUT
/// Winlogon 画面通常完全静止。以较低频率重发未变化的帧，
/// 以便被控端区分“画面空闲”与“采集线程已退出”，并保持交互输入通道健康。
const SECURE_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(2); // 定义常量 SECURE_KEEPALIVE_INTERVAL
const SECURE_MIN_WAKE_INTERVAL: Duration = Duration::from_millis(33); // 定义常量 SECURE_MIN_WAKE_INTERVAL
const SECURE_DESKTOP_SYNC_INTERVAL: Duration = Duration::from_millis(150); // 定义常量 SECURE_DESKTOP_SYNC_INTERVAL
const SECURE_INPUT_QUEUE_CAPACITY: usize = 128; // 定义常量 SECURE_INPUT_QUEUE_CAPACITY
const MAPVK_VK_TO_VSC: u32 = 0; // 定义常量 MAPVK_VK_TO_VSC

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)] // 派生常用特征实现
pub(crate) struct ScreenRect { // 定义结构体 ScreenRect
    pub left: i32, // 字段/参数 left
    pub top: i32, // 字段/参数 top
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
} // 结束代码块

#[derive(Debug, Serialize, Deserialize)] // 派生常用特征实现
enum BrokerRequest { // 定义枚举 BrokerRequest
    Launch { // 构造或分支 Launch
        token: String, // 字段/参数 token
        protocol: u16, // 字段/参数 protocol
        rect: ScreenRect, // 字段/参数 rect
        fps: u8, // 字段/参数 fps
    }, // 结束代码块
} // 结束代码块

#[derive(Debug, Serialize, Deserialize)] // 派生常用特征实现
enum BrokerResponse { // 定义枚举 BrokerResponse
    Ready { // 构造或分支 Ready
        pipe: String, // 字段/参数 pipe
        input_pipe: String, // 字段/参数 input_pipe
        token: String, // 字段/参数 token
        pid: u32, // 字段/参数 pid
    }, // 结束代码块
    Error { // 构造或分支 Error
        message: String, // 字段/参数 message
    }, // 结束代码块
} // 结束代码块

#[derive(Debug, Serialize, Deserialize)] // 派生常用特征实现
enum HelperRequest { // 定义枚举 HelperRequest
    Hello { // 构造或分支 Hello
        token: String, // 字段/参数 token
        protocol: u16, // 字段/参数 protocol
        rect: ScreenRect, // 字段/参数 rect
        fps: u8, // 字段/参数 fps
    }, // 结束代码块
    Pointer { // 构造或分支 Pointer
        x: i32, // 字段/参数 x
        y: i32, // 字段/参数 y
    }, // 结束代码块
    Button { // 构造或分支 Button
        button: MouseButton, // 字段/参数 button
        action: MouseEventKind, // 字段/参数 action
    }, // 结束代码块
    Wheel { // 构造或分支 Wheel
        horizontal: i32, // 字段/参数 horizontal
        vertical: i32, // 字段/参数 vertical
    }, // 结束代码块
    Key(KeyEvent), // 调用 Key
    Stop, // 构造或分支 Stop
} // 结束代码块

#[derive(Debug, Serialize, Deserialize)] // 派生常用特征实现
enum HelperResponse { // 定义枚举 HelperResponse
    Ready { // 构造或分支 Ready
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
    }, // 结束代码块
    Frame { // 构造或分支 Frame
        timestamp_ms: u64, // 字段/参数 timestamp_ms
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        jpeg: Vec<u8>, // 字段/参数 jpeg
    }, // 结束代码块
    Cursor { // 构造或分支 Cursor
        x: i32, // 字段/参数 x
        y: i32, // 字段/参数 y
        visible: bool, // 字段/参数 visible
    }, // 结束代码块
    Error { // 构造或分支 Error
        message: String, // 字段/参数 message
    }, // 结束代码块
} // 结束代码块

pub(crate) enum SecureEvent { // 定义枚举 SecureEvent
    Frame { // 构造或分支 Frame
        timestamp_ms: u64, // 字段/参数 timestamp_ms
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        jpeg: Vec<u8>, // 字段/参数 jpeg
    }, // 结束代码块
    Cursor { // 构造或分支 Cursor
        x: i32, // 字段/参数 x
        y: i32, // 字段/参数 y
        visible: bool, // 字段/参数 visible
    }, // 结束代码块
    Error(String), // 调用 Error
} // 结束代码块

pub(crate) struct SecureBridge { // 定义结构体 SecureBridge
    input: std::sync::mpsc::SyncSender<HelperRequest>, // 字段/参数 input
    stop: Arc<AtomicBool>, // 字段/参数 stop
} // 结束代码块

impl SecureBridge { // 实现方法或特征
    pub(crate) fn connect( // 定义公开函数 connect
        rect: ScreenRect, // 字段/参数 rect
        fps: u8, // 字段/参数 fps
        events: tokio::sync::mpsc::Sender<SecureEvent>, // 字段/参数 events
    ) -> Result<Self> { // 执行语句
        let token = read_install_token().context("读取安全桌面凭据失败")?; // 绑定变量 token
        let mut broker = open_pipe(BROKER_PIPE, CONNECT_TIMEOUT) // 声明可变变量 broker
            .context("安全桌面服务未运行；请重启 Aurora Desk 完成兼容的权限安装")?; // 错误处理与转换
        write_message( // 调用 write_message
            &mut broker, // 执行语句
            &BrokerRequest::Launch { // 执行语句
                token: token.clone(), // 字段/参数 token
                protocol: SECURE_PROTOCOL_VERSION, // 字段/参数 protocol
                rect, // 传入或列举 rect
                fps, // 传入或列举 fps
            }, // 结束代码块
        )?; // 错误向上传播
        let response: BrokerResponse = read_message(&mut broker)?; // 绑定变量 response
        let (frames_pipe_name, input_pipe_name, helper_token) = match response { // 解构绑定变量
            BrokerResponse::Ready { // 执行语句
                pipe, // 传入或列举 pipe
                input_pipe, // 传入或列举 input_pipe
                token, // 传入或列举 token
                .. // 链式调用
            } => (pipe, input_pipe, token), // 匹配分支处理
            BrokerResponse::Error { message } => bail!("{message}"), // 匹配分支处理
        }; // 结束代码块
        let mut frames_pipe = // 声明可变变量 frames_pipe
            open_pipe(&frames_pipe_name, CONNECT_TIMEOUT).context("无法连接安全桌面画面管道")?; // 调用 open_pipe
        write_message( // 调用 write_message
            &mut frames_pipe, // 执行语句
            &HelperRequest::Hello { // 执行语句
                token: helper_token, // 字段/参数 token
                protocol: SECURE_PROTOCOL_VERSION, // 字段/参数 protocol
                rect, // 传入或列举 rect
                fps, // 传入或列举 fps
            }, // 结束代码块
        )?; // 错误向上传播
        match read_message::<HelperResponse>(&mut frames_pipe)? { // 模式匹配分支
            HelperResponse::Ready { .. } => {} // 匹配分支处理
            HelperResponse::Error { message } => bail!("{message}"), // 匹配分支处理
            HelperResponse::Frame { .. } | HelperResponse::Cursor { .. } => { // 匹配分支处理
                bail!("安全桌面助手握手顺序错误") // 立即返回错误
            } // 结束代码块
        } // 结束代码块
        // 使用独立的单向写入管道发送键鼠输入，避免与阻塞在 ReadFile 等帧的
        // 同步画面管道句柄发生 Windows 内核串行化死锁。
        let mut input_pipe = open_pipe_write(&input_pipe_name, CONNECT_TIMEOUT) // 声明可变变量 input_pipe
            .context("无法连接安全桌面输入管道")?; // 错误处理与转换

        let stop = Arc::new(AtomicBool::new(false)); // 绑定变量 stop
        let reader_stop = stop.clone(); // 绑定变量 reader_stop
        thread::Builder::new() // 字段/参数 thread
            .name("aurora-secure-reader".into()) // 调用方法 name
            .spawn(move || { // 调用方法 spawn
                while !reader_stop.load(Ordering::Acquire) { // 条件循环
                    let message = match read_message::<HelperResponse>(&mut frames_pipe) { // 绑定变量 message
                        Ok(message) => message, // 返回成功结果
                        Err(error) => { // 返回错误结果
                            if !reader_stop.load(Ordering::Acquire) { // 条件判断
                                let _ = events.blocking_send(SecureEvent::Error(format!( // 绑定变量 _
                                    "安全桌面画面通道已断开: {error}" // 执行语句
                                ))); // 执行语句
                            } // 结束代码块
                            return; // 返回结果
                        } // 结束代码块
                    }; // 结束代码块
                    match message { // 模式匹配分支
                        HelperResponse::Frame { // 执行语句
                            timestamp_ms, // 传入或列举 timestamp_ms
                            width, // 传入或列举 width
                            height, // 传入或列举 height
                            jpeg, // 传入或列举 jpeg
                        } => { // 匹配分支处理
                            if events // 条件判断
                                .blocking_send(SecureEvent::Frame { // 调用方法 blocking_send
                                    timestamp_ms, // 传入或列举 timestamp_ms
                                    width, // 传入或列举 width
                                    height, // 传入或列举 height
                                    jpeg, // 传入或列举 jpeg
                                }) // 结束代码块
                                .is_err() // 调用方法 is_err
                            { // 开始代码块
                                return; // 返回结果
                            } // 结束代码块
                        } // 结束代码块
                        HelperResponse::Cursor { x, y, visible } => { // 匹配分支处理
                            let _ = events.try_send(SecureEvent::Cursor { x, y, visible }); // 绑定变量 _
                        } // 结束代码块
                        HelperResponse::Error { message } => { // 匹配分支处理
                            let _ = events.blocking_send(SecureEvent::Error(message)); // 绑定变量 _
                            return; // 返回结果
                        } // 结束代码块
                        HelperResponse::Ready { .. } => {} // 匹配分支处理
                    } // 结束代码块
                } // 结束代码块
            }) // 结束代码块
            .context("创建安全桌面读取线程失败")?; // 错误处理与转换

        let (input_tx, input_rx) = // 解构绑定变量
            std::sync::mpsc::sync_channel::<HelperRequest>(SECURE_INPUT_QUEUE_CAPACITY); // 字段/参数 std
        let writer_stop = stop.clone(); // 绑定变量 writer_stop
        thread::Builder::new() // 字段/参数 thread
            .name("aurora-secure-writer".into()) // 调用方法 name
            .spawn(move || { // 调用方法 spawn
                let mut buffered: Option<HelperRequest> = None; // 声明可变变量 buffered
                loop { // 持续循环
                    let mut request = match buffered.take() { // 声明可变变量 request
                        Some(request) => request, // 构造有值选项
                        None => match input_rx.recv() { // 匹配分支处理
                            Ok(request) => request, // 返回成功结果
                            Err(_) => break, // 返回错误结果
                        }, // 结束代码块
                    }; // 结束代码块
                    // 合并队列中连续的 Pointer 移动，同时保持与按键/点击/滚轮/Stop 的顺序。
                    if matches!(request, HelperRequest::Pointer { .. }) { // 条件判断
                        while let Ok(next) = input_rx.try_recv() { // 模式匹配循环
                            if matches!(next, HelperRequest::Pointer { .. }) { // 条件判断
                                request = next; // 赋值 request
                            } else { // 否则分支
                                buffered = Some(next); // 赋值 buffered
                                break; // 跳出循环
                            } // 结束代码块
                        } // 结束代码块
                    } // 结束代码块
                    let stopping = matches!(request, HelperRequest::Stop); // 绑定变量 stopping
                    if write_message(&mut input_pipe, &request).is_err() || stopping { // 条件判断
                        break; // 跳出循环
                    } // 结束代码块
                } // 结束代码块
                writer_stop.store(true, Ordering::Release); // 执行语句
            }) // 结束代码块
            .context("创建安全桌面写入线程失败")?; // 错误处理与转换
        Ok(Self { // 返回成功结果
            input: input_tx, // 字段/参数 input
            stop, // 传入或列举 stop
        }) // 结束代码块
    } // 结束代码块

    pub(crate) fn pointer(&self, x: i32, y: i32) -> bool { // 定义公开函数 pointer
        self.send_coalesced(HelperRequest::Pointer { x, y }) // 调用 send_coalesced
    } // 结束代码块

    pub(crate) fn button(&self, button: MouseButton, action: MouseEventKind) -> bool { // 定义公开函数 button
        self.send(HelperRequest::Button { button, action }) // 调用 send
    } // 结束代码块

    pub(crate) fn wheel(&self, horizontal: i32, vertical: i32) -> bool { // 定义公开函数 wheel
        self.send(HelperRequest::Wheel { // 调用 send
            horizontal, // 传入或列举 horizontal
            vertical, // 传入或列举 vertical
        }) // 结束代码块
    } // 结束代码块

    pub(crate) fn key(&self, event: &KeyEvent) -> bool { // 定义公开函数 key
        self.send(HelperRequest::Key(event.clone())) // 调用 send
    } // 结束代码块

    fn send_coalesced(&self, request: HelperRequest) -> bool { // 定义函数 send_coalesced
        match self.input.try_send(request) { // 模式匹配分支
            Ok(()) => true, // 返回成功结果
            Err(std::sync::mpsc::TrySendError::Full(_)) => true, // 返回错误结果
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => false, // 返回错误结果
        } // 结束代码块
    } // 结束代码块

    fn send(&self, request: HelperRequest) -> bool { // 定义函数 send
        match self.input.try_send(request) { // 模式匹配分支
            Ok(()) => true, // 返回成功结果
            Err(std::sync::mpsc::TrySendError::Full(request)) => self.input.send(request).is_ok(), // 返回错误结果
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => false, // 返回错误结果
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl Drop for SecureBridge { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        let _ = self.input.try_send(HelperRequest::Stop); // 绑定变量 _
        self.stop.store(true, Ordering::Release); // 执行语句
    } // 结束代码块
} // 结束代码块

pub(crate) fn request_startup(enabled: bool) { // 定义公开函数 request_startup
    if !enabled { // 条件判断
        return; // 返回结果
    } // 结束代码块
    if service_is_current() { // 条件判断
        log::info!("Windows 安全桌面服务已安装，可在 Win+L/UAC 安全桌面远程输入"); // 字段/参数 log
        return; // 返回结果
    } // 结束代码块
    if crate::system::platform::is_elevated() { // 条件判断
        thread::Builder::new() // 字段/参数 thread
            .name("aurora-secure-install".into()) // 调用方法 name
            .spawn(|| { // 调用方法 spawn
                if let Err(error) = install_if_missing() { // 模式匹配条件分支
                    log::warn!("Windows 安全桌面服务安装失败: {error:#}"); // 字段/参数 log
                } // 结束代码块
            }) // 结束代码块
            .ok(); // 调用方法 ok
    } else { // 否则分支
        log::info!( // 字段/参数 log
            "Windows 安全桌面服务尚未安装；将由启动阶段的 UAC 输入助手一并安装，避免额外弹窗" // 执行语句
        ); // 执行语句
    } // 结束代码块
} // 结束代码块

pub(crate) fn install_if_missing() -> Result<()> { // 定义公开函数 install_if_missing
    install_if_missing_for(None) // 调用 install_if_missing_for
} // 结束代码块

pub(crate) fn install_if_missing_for(extra_user_sid: Option<&str>) -> Result<()> { // 定义公开函数 install_if_missing_for
    if service_is_current() { // 条件判断
        // 普通用户可能使用另一个管理员账号批准了 UAC。
        // 在不重启已健康服务的前提下，为当前桌面用户重新应用令牌 ACL。
        if let Some(sid) = extra_user_sid { // 模式匹配条件分支
            let _ = restrict_file_to_users(&token_path(), Some(sid)); // 绑定变量 _
        } // 结束代码块
        return Ok(()); // 返回结果
    } // 结束代码块
    let source = resolve_service_source()?; // 绑定变量 source
    install_service(&source, extra_user_sid) // 调用 install_service
} // 结束代码块

fn resolve_service_source() -> Result<PathBuf> { // 定义函数 resolve_service_source
    let current = std::env::current_exe().context("读取当前程序路径失败")?; // 绑定变量 current
    if let Some(sibling) = current // 模式匹配条件分支
        .parent() // 调用方法 parent
        .map(|parent| parent.join("aurora-secure-service.exe")) // 映射转换值
        .filter(|path| path.is_file()) // 按条件过滤
    { // 开始代码块
        return Ok(sibling); // 返回结果
    } // 结束代码块
    Ok(current) // 返回成功结果
} // 结束代码块

fn service_command_line(destination: &Path) -> String { // 定义函数 service_command_line
    format!("\"{}\" {SECURE_SERVICE_FLAG}", destination.display()) // 格式化字符串
} // 结束代码块

pub fn service_cli() -> i32 { // 定义公开函数 service_cli
    let args: Vec<String> = std::env::args().skip(1).collect(); // 绑定变量 args
    service_cli_with_args(&args) // 调用 service_cli_with_args
} // 结束代码块

pub fn service_cli_with_args(args: &[String]) -> i32 { // 定义公开函数 service_cli_with_args
    let args = if args.first().map(String::as_str) == Some(SECURE_SERVICE_FLAG) { // 绑定变量 args
        &args[1..] // 执行语句
    } else { // 否则分支
        args // 执行语句
    }; // 结束代码块
    let result = match args.first().map(String::as_str) { // 绑定变量 result
        None => run_service_dispatcher(), // 匹配分支处理
        Some("--install") => install_if_missing(), // 构造有值选项
        Some("--uninstall") => uninstall_service(), // 构造有值选项
        Some("--status") => { // 构造有值选项
            let installed = service_is_current(); // 绑定变量 installed
            log_service(&format!("service current={installed}")); // 调用 log_service
            Ok(()) // 返回成功结果
        } // 结束代码块
        Some("--probe-lock") => run_lock_probe(&args[1..]), // 构造有值选项
        Some("--session-helper") => match parse_helper_args(&args[1..]) { // 构造有值选项
            Ok((pipe, input_pipe, token, parent)) => { // 返回成功结果
                run_session_helper(&pipe, &input_pipe, &token, parent) // 调用 run_session_helper
            } // 结束代码块
            Err(error) => Err(error), // 返回错误结果
        }, // 结束代码块
        Some(other) => Err(anyhow!("未知安全桌面服务参数: {other}")), // 构造有值选项
    }; // 结束代码块
    match result { // 模式匹配分支
        Ok(()) => 0, // 返回成功结果
        Err(error) => { // 返回错误结果
            log_service(&format!("error: {error:#}")); // 调用 log_service
            1 // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn parse_helper_args(args: &[String]) -> Result<(String, String, String, u32)> { // 定义函数 parse_helper_args
    let mut pipe = None; // 声明可变变量 pipe
    let mut input_pipe = None; // 声明可变变量 input_pipe
    let mut token = None; // 声明可变变量 token
    let mut parent = None; // 声明可变变量 parent
    let mut index = 0; // 声明可变变量 index
    while index < args.len() { // 条件循环
        let value = args // 绑定变量 value
            .get(index + 1) // 调用方法 get
            .ok_or_else(|| anyhow!("参数 {} 缺少值", args[index]))?; // 错误处理与转换
        match args[index].as_str() { // 模式匹配分支
            "--pipe" => pipe = Some(value.clone()), // 匹配分支处理
            "--input-pipe" => input_pipe = Some(value.clone()), // 匹配分支处理
            "--token" => token = Some(value.clone()), // 匹配分支处理
            "--parent" => parent = Some(value.parse::<u32>().context("无效 parent PID")?), // 匹配分支处理
            other => bail!("未知助手参数 {other}"), // 匹配分支处理
        } // 结束代码块
        index += 2; // 执行语句
    } // 结束代码块
    Ok(( // 返回成功结果
        pipe.ok_or_else(|| anyhow!("缺少 --pipe"))?, // 执行语句
        input_pipe.ok_or_else(|| anyhow!("缺少 --input-pipe"))?, // 执行语句
        token.ok_or_else(|| anyhow!("缺少 --token"))?, // 执行语句
        parent.ok_or_else(|| anyhow!("缺少 --parent"))?, // 执行语句
    )) // 执行语句
} // 结束代码块

fn run_lock_probe(args: &[String]) -> Result<()> { // 定义函数 run_lock_probe
    const SM_CXSCREEN: i32 = 0; // 定义常量 SM_CXSCREEN
    const SM_CYSCREEN: i32 = 1; // 定义常量 SM_CYSCREEN

    let mut out_dir: Option<PathBuf> = None; // 声明可变变量 out_dir
    let mut seconds: u64 = 20; // 声明可变变量 seconds
    let mut index = 0; // 声明可变变量 index
    while index < args.len() { // 条件循环
        let value = args // 绑定变量 value
            .get(index + 1) // 调用方法 get
            .ok_or_else(|| anyhow!("参数 {} 缺少值", args[index]))?; // 错误处理与转换
        match args[index].as_str() { // 模式匹配分支
            "--out" => out_dir = Some(PathBuf::from(value)), // 匹配分支处理
            "--seconds" => seconds = value.parse::<u64>().context("无效 --seconds")?, // 匹配分支处理
            other => bail!("未知探针参数 {other}"), // 匹配分支处理
        } // 结束代码块
        index += 2; // 执行语句
    } // 结束代码块
    let out_dir = out_dir.ok_or_else(|| anyhow!("缺少 --out"))?; // 绑定变量 out_dir
    std::fs::create_dir_all(&out_dir).context("创建探针输出目录失败")?; // 字段/参数 std
    let log_file = out_dir.join("probe.log"); // 绑定变量 log_file
    let plog = |msg: &str| { // 绑定变量 plog
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_file) { // 模式匹配条件分支
            let _ = writeln!(file, "[{}] {msg}", now_ms()); // 绑定变量 _
            let _ = file.flush(); // 绑定变量 _
        } // 结束代码块
    }; // 结束代码块

    crate::system::platform::become_dpi_aware(); // 字段/参数 crate
    plog(&format!("probe started seconds={seconds} pid={}", std::process::id())); // 调用 plog

    let wait_start = Instant::now(); // 绑定变量 wait_start
    let mut last_state: Option<(Option<bool>, Option<bool>)> = None; // 声明可变变量 last_state
    loop { // 持续循环
        let active = crate::system::platform::secure_desktop_active(); // 绑定变量 active
        let locked = crate::system::platform::session_is_locked(); // 绑定变量 locked
        let state = (active, locked); // 绑定变量 state
        if last_state != Some(state) { // 条件判断
            plog(&format!("state active={active:?} locked={locked:?}")); // 调用 plog
            last_state = Some(state); // 赋值 last_state
        } // 结束代码块
        if active == Some(true) { // 条件判断
            break; // 跳出循环
        } // 结束代码块
        if wait_start.elapsed() >= Duration::from_secs(60) { // 条件判断
            plog("timeout waiting for active=Some(true)"); // 调用 plog
            bail!("等待安全桌面状态超时"); // 立即返回错误
        } // 结束代码块
        thread::sleep(Duration::from_millis(250)); // 字段/参数 thread
    } // 结束代码块

    thread::sleep(Duration::from_millis(1500)); // 字段/参数 thread

    let rect = ScreenRect { // 绑定变量 rect
        left: 0, // 字段/参数 left
        top: 0, // 字段/参数 top
        width: unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(0) as u32, // 字段/参数 width
        height: unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(0) as u32, // 字段/参数 height
    }; // 结束代码块
    plog(&format!( // 调用 plog
        "rect left={} top={} width={} height={}", // 执行语句
        rect.left, rect.top, rect.width, rect.height // 执行语句
    )); // 执行语句

    let (tx, mut rx) = tokio::sync::mpsc::channel::<SecureEvent>(4); // 解构绑定变量
    let connect_start = Instant::now(); // 绑定变量 connect_start
    let bridge = match SecureBridge::connect(rect, 20, tx) { // 绑定变量 bridge
        Ok(bridge) => { // 返回成功结果
            plog(&format!("connect OK after {}ms", connect_start.elapsed().as_millis())); // 调用 plog
            bridge // 执行语句
        } // 结束代码块
        Err(error) => { // 返回错误结果
            plog(&format!( // 调用 plog
                "connect FAILED after {}ms: {error:#}", // 执行语句
                connect_start.elapsed().as_millis() // 执行语句
            )); // 执行语句
            return Err(error); // 返回结果
        } // 结束代码块
    }; // 结束代码块

    let run_start = Instant::now(); // 绑定变量 run_start
    let duration = Duration::from_secs(seconds); // 绑定变量 duration
    let mut frames: u64 = 0; // 声明可变变量 frames
    let mut cursors: u64 = 0; // 声明可变变量 cursors
    let mut action_ptr1 = false; // 声明可变变量 action_ptr1
    let mut action_space = false; // 声明可变变量 action_space
    let mut action_ptr2 = false; // 声明可变变量 action_ptr2

    while run_start.elapsed() < duration { // 条件循环
        let elapsed = run_start.elapsed(); // 绑定变量 elapsed
        if !action_ptr1 && elapsed >= Duration::from_secs(3) { // 条件判断
            action_ptr1 = true; // 赋值 action_ptr1
            let x = rect.width as i32 / 2; // 绑定变量 x
            let y = rect.height as i32 / 2; // 绑定变量 y
            let ok = bridge.pointer(x, y); // 绑定变量 ok
            plog(&format!("action +3s pointer({x},{y}) -> {ok}")); // 调用 plog
        } // 结束代码块
        if !action_space && elapsed >= Duration::from_secs(4) { // 条件判断
            action_space = true; // 赋值 action_space
            let down = bridge.key(&KeyEvent::Down { // 绑定变量 down
                key: "Space".into(), // 字段/参数 key
            }); // 结束代码块
            let up = bridge.key(&KeyEvent::Up { // 绑定变量 up
                key: "Space".into(), // 字段/参数 key
            }); // 结束代码块
            plog(&format!("action +4s key Space down={down} up={up}")); // 调用 plog
        } // 结束代码块
        if !action_ptr2 && elapsed >= Duration::from_secs(8) { // 条件判断
            action_ptr2 = true; // 赋值 action_ptr2
            let x = rect.width as i32 / 3; // 绑定变量 x
            let y = rect.height as i32 / 3; // 绑定变量 y
            let ok = bridge.pointer(x, y); // 绑定变量 ok
            plog(&format!("action +8s pointer({x},{y}) -> {ok}")); // 调用 plog
        } // 结束代码块

        match rx.try_recv() { // 模式匹配分支
            Ok(SecureEvent::Frame { // 返回成功结果
                width, // 传入或列举 width
                height, // 传入或列举 height
                jpeg, // 传入或列举 jpeg
                .. // 链式调用
            }) => { // 匹配分支处理
                frames += 1; // 执行语句
                if frames == 1 { // 条件判断
                    let _ = std::fs::write(out_dir.join("first.jpg"), &jpeg); // 绑定变量 _
                } // 结束代码块
                let _ = std::fs::write(out_dir.join("last.jpg"), &jpeg); // 绑定变量 _
                if frames <= 5 || frames % 20 == 0 { // 条件判断
                    plog(&format!( // 调用 plog
                        "frame #{frames} {width}x{height} bytes={} elapsed={}ms", // 执行语句
                        jpeg.len(), // 执行语句
                        run_start.elapsed().as_millis() // 执行语句
                    )); // 执行语句
                } // 结束代码块
            } // 结束代码块
            Ok(SecureEvent::Cursor { x, y, visible }) => { // 返回成功结果
                cursors += 1; // 执行语句
                if cursors <= 30 { // 条件判断
                    plog(&format!("cursor #{cursors} ({x},{y}) visible={visible}")); // 调用 plog
                } // 结束代码块
            } // 结束代码块
            Ok(SecureEvent::Error(message)) => { // 返回成功结果
                plog(&format!("EVENT ERROR: {message}")); // 调用 plog
                break; // 跳出循环
            } // 结束代码块
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => { // 返回错误结果
                thread::sleep(Duration::from_millis(20)); // 字段/参数 thread
            } // 结束代码块
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => { // 返回错误结果
                plog("EVENT CHANNEL DISCONNECTED"); // 调用 plog
                break; // 跳出循环
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    plog(&format!("summary frames={frames} cursors={cursors}")); // 调用 plog
    drop(bridge); // 调用 drop
    thread::sleep(Duration::from_millis(500)); // 字段/参数 thread
    plog("probe done"); // 调用 plog
    Ok(()) // 返回成功结果
} // 结束代码块

fn run_service_dispatcher() -> Result<()> { // 定义函数 run_service_dispatcher
    let mut name = wide(SERVICE_NAME); // 声明可变变量 name
    let entries = [ // 绑定变量 entries
        SERVICE_TABLE_ENTRYW { // 构造或分支 SERVICE_TABLE_ENTRYW
            lpServiceName: name.as_mut_ptr(), // 执行语句
            lpServiceProc: Some(service_main), // 执行语句
        }, // 结束代码块
        SERVICE_TABLE_ENTRYW { // 构造或分支 SERVICE_TABLE_ENTRYW
            lpServiceName: ptr::null_mut(), // 执行语句
            lpServiceProc: None, // 执行语句
        }, // 结束代码块
    ]; // 执行语句
    let ok = unsafe { StartServiceCtrlDispatcherW(entries.as_ptr()) }; // 绑定变量 ok
    if ok == 0 { // 条件判断
        let error = unsafe { GetLastError() }; // 绑定变量 error
        log_service(&format!( // 调用 log_service
            "StartServiceCtrlDispatcherW failed ({error}); run with --install for setup" // 执行语句
        )); // 执行语句
        bail!("服务调度器启动失败: {error}"); // 立即返回错误
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

static SERVICE_STATUS_HANDLE_VALUE: std::sync::atomic::AtomicPtr<c_void> = // 定义静态变量 SERVICE_STATUS_HANDLE_VALUE
    std::sync::atomic::AtomicPtr::new(ptr::null_mut()); // 字段/参数 std
static SERVICE_STOP_REQUESTED: AtomicBool = AtomicBool::new(false); // 定义静态变量 SERVICE_STOP_REQUESTED

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) { // 定义函数 service_main
    let name = wide(SERVICE_NAME); // 绑定变量 name
    let handle = RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(service_handler), ptr::null()); // 绑定变量 handle
    if handle.is_null() { // 条件判断
        return; // 返回结果
    } // 结束代码块
    SERVICE_STATUS_HANDLE_VALUE.store(handle, Ordering::Release); // 执行语句
    SERVICE_STOP_REQUESTED.store(false, Ordering::Release); // 执行语句
    set_service_status(SERVICE_START_PENDING, 0); // 调用 set_service_status
    set_service_status(SERVICE_RUNNING, SERVICE_ACCEPT_STOP); // 调用 set_service_status
    log_service("service started"); // 调用 log_service
    thread::Builder::new() // 字段/参数 thread
        .name("aurora-secure-broker".into()) // 调用方法 name
        .spawn(|| { // 调用方法 spawn
            while !SERVICE_STOP_REQUESTED.load(Ordering::Acquire) { // 条件循环
                if let Err(error) = broker_loop() { // 模式匹配条件分支
                    log_service(&format!("broker stopped: {error:#}")); // 调用 log_service
                    if SERVICE_STOP_REQUESTED.load(Ordering::Acquire) { // 条件判断
                        break; // 跳出循环
                    } // 结束代码块
                    thread::sleep(Duration::from_secs(1)); // 字段/参数 thread
                } // 结束代码块
            } // 结束代码块
            SERVICE_STOP_REQUESTED.store(true, Ordering::Release); // 执行语句
        }) // 结束代码块
        .ok(); // 调用方法 ok
    while !SERVICE_STOP_REQUESTED.load(Ordering::Acquire) { // 条件循环
        thread::sleep(Duration::from_millis(200)); // 字段/参数 thread
    } // 结束代码块
    set_service_status(SERVICE_STOPPED, 0); // 调用 set_service_status
    log_service("service stopped"); // 调用 log_service
} // 结束代码块

unsafe extern "system" fn service_handler( // 定义函数 service_handler
    control: u32, // 字段/参数 control
    _event_type: u32, // 字段/参数 _event_type
    _event_data: *mut c_void, // 字段/参数 _event_data
    _context: *mut c_void, // 字段/参数 _context
) -> u32 { // 执行语句
    if control == SERVICE_CONTROL_STOP { // 条件判断
        set_service_status(SERVICE_STOP_PENDING, 0); // 调用 set_service_status
        SERVICE_STOP_REQUESTED.store(true, Ordering::Release); // 执行语句
    } // 结束代码块
    0 // 执行语句
} // 结束代码块

fn set_service_status(state: u32, accepted: u32) { // 定义函数 set_service_status
    let handle = SERVICE_STATUS_HANDLE_VALUE.load(Ordering::Acquire); // 绑定变量 handle
    if handle.is_null() { // 条件判断
        return; // 返回结果
    } // 结束代码块
    let status = SERVICE_STATUS { // 绑定变量 status
        dwServiceType: SERVICE_WIN32_OWN_PROCESS, // 执行语句
        dwCurrentState: state, // 执行语句
        dwControlsAccepted: accepted, // 执行语句
        dwWin32ExitCode: 0, // 执行语句
        dwServiceSpecificExitCode: 0, // 执行语句
        dwCheckPoint: 0, // 执行语句
        dwWaitHint: 0, // 执行语句
    }; // 结束代码块
    unsafe { // 不安全代码块
        SetServiceStatus(handle, &status); // 调用 SetServiceStatus
    } // 结束代码块
} // 结束代码块

fn broker_loop() -> Result<()> { // 定义函数 broker_loop
    let descriptor = SecurityDescriptor::from_sddl(BROKER_PIPE_SDDL)?; // 绑定变量 descriptor
    let attributes = SECURITY_ATTRIBUTES { // 绑定变量 attributes
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, // 执行语句
        lpSecurityDescriptor: descriptor.0, // 执行语句
        bInheritHandle: 0, // 执行语句
    }; // 结束代码块
    let mut helper_process: Option<HANDLE> = None; // 声明可变变量 helper_process
    loop { // 持续循环
        let name = wide(BROKER_PIPE); // 绑定变量 name
        let pipe = unsafe { // 绑定变量 pipe
            CreateNamedPipeW( // 调用 CreateNamedPipeW
                name.as_ptr(), // 执行语句
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE, // 执行语句
                8, // 执行语句
                1, // 执行语句
                64 * 1024, // 执行语句
                64 * 1024, // 执行语句
                0, // 执行语句
                &attributes, // 执行语句
            ) // 结束代码块
        }; // 结束代码块
        if pipe == INVALID_HANDLE_VALUE { // 条件判断
            let error = unsafe { GetLastError() }; // 绑定变量 error
            if error == ERROR_ACCESS_DENIED || error == ERROR_ALREADY_EXISTS { // 条件判断
                thread::sleep(Duration::from_secs(1)); // 字段/参数 thread
                continue; // 跳过本轮继续循环
            } // 结束代码块
            bail!("创建安全桌面服务管道失败: {error}"); // 立即返回错误
        } // 结束代码块
        if !connect_client_blocking(pipe) { // 条件判断
            unsafe { // 不安全代码块
                CloseHandle(pipe); // 调用 CloseHandle
            } // 结束代码块
            continue; // 跳过本轮继续循环
        } // 结束代码块
        let mut pipe_file = unsafe { File::from_raw_handle(pipe as RawHandle) }; // 声明可变变量 pipe_file
        if let Err(error) = handle_broker_client(&mut pipe_file, &mut helper_process) { // 模式匹配条件分支
            log_service(&format!("broker client rejected: {error:#}")); // 调用 log_service
        } // 结束代码块
        drop(pipe_file); // 调用 drop
    } // 结束代码块
} // 结束代码块

fn handle_broker_client(pipe: &mut File, helper_process: &mut Option<HANDLE>) -> Result<()> { // 定义函数 handle_broker_client
    let raw = std::os::windows::io::AsRawHandle::as_raw_handle(pipe); // 绑定变量 raw
    let mut client_session = 0u32; // 声明可变变量 client_session
    if unsafe { // 条件判断
        windows_sys::Win32::System::Pipes::GetNamedPipeClientSessionId( // 字段/参数 windows_sys
            raw as HANDLE, // 执行语句
            &mut client_session, // 执行语句
        ) // 结束代码块
    } == 0 // 执行语句
    { // 开始代码块
        bail!("无法读取客户端会话"); // 立即返回错误
    } // 结束代码块
    if client_session == 0 || client_session == u32::MAX { // 条件判断
        bail!("安全桌面请求来自非交互式会话"); // 立即返回错误
    } // 结束代码块
    let BrokerRequest::Launch { // 绑定变量 BrokerRequest
        token, // 传入或列举 token
        protocol, // 传入或列举 protocol
        rect, // 传入或列举 rect
        fps: _, // 字段/参数 fps
    } = read_message_timeout(pipe, BROKER_REQUEST_TIMEOUT)?; // 赋值 }
    if protocol != SECURE_PROTOCOL_VERSION { // 条件判断
        let message = // 绑定变量 message
            format!("安全桌面服务版本不匹配（服务 {SECURE_PROTOCOL_VERSION}，程序 {protocol}）"); // 格式化字符串
        let _ = write_message( // 绑定变量 _
            pipe, // 传入或列举 pipe
            &BrokerResponse::Error { // 执行语句
                message: message.clone(), // 字段/参数 message
            }, // 结束代码块
        ); // 执行语句
        bail!("{message}"); // 立即返回错误
    } // 结束代码块
    let expected = read_install_token()?; // 绑定变量 expected
    if !constant_time_equal(token.as_bytes(), expected.as_bytes()) { // 条件判断
        let _ = write_message( // 绑定变量 _
            pipe, // 传入或列举 pipe
            &BrokerResponse::Error { // 执行语句
                message: "安全桌面服务认证失败".into(), // 字段/参数 message
            }, // 结束代码块
        ); // 执行语句
        bail!("安全桌面 token 校验失败"); // 立即返回错误
    } // 结束代码块
    if rect.width == 0 || rect.height == 0 || rect.width > 16_384 || rect.height > 16_384 { // 条件判断
        bail!("安全桌面尺寸无效"); // 立即返回错误
    } // 结束代码块
    if let Some(handle) = helper_process.take() { // 模式匹配条件分支
        let mut exited = unsafe { WaitForSingleObject(handle, 300) } != WAIT_TIMEOUT; // 声明可变变量 exited
        if !exited { // 条件判断
            log_service("terminating stale secure helper before relaunch"); // 调用 log_service
            unsafe { // 不安全代码块
                TerminateProcess(handle, 1); // 调用 TerminateProcess
            } // 结束代码块
            exited = unsafe { WaitForSingleObject(handle, 1000) } != WAIT_TIMEOUT; // 赋值 exited
            if !exited { // 条件判断
                log_service("stale secure helper did not exit after TerminateProcess"); // 调用 log_service
            } // 结束代码块
        } // 结束代码块
        unsafe { // 不安全代码块
            CloseHandle(handle); // 调用 CloseHandle
        } // 结束代码块
    } // 结束代码块
    let helper_token = random_token(); // 绑定变量 helper_token
    let suffix = format!("{}-{}", std::process::id(), &helper_token[..16]); // 绑定变量 suffix
    let pipe_name = format!(r"\\.\pipe\aurora-desk-secure-frames-{suffix}"); // 绑定变量 pipe_name
    let input_pipe_name = format!(r"\\.\pipe\aurora-desk-secure-input-{suffix}"); // 绑定变量 input_pipe_name
    let (pid, process) = // 解构绑定变量
        launch_session_helper(client_session, &pipe_name, &input_pipe_name, &helper_token)?; // 调用 launch_session_helper
    log_service(&format!( // 调用 log_service
        "launched secure helper pid={pid} rect={}x{}", // 执行语句
        rect.width, rect.height // 执行语句
    )); // 执行语句
    *helper_process = Some(process); // 赋值 *helper_process
    write_message( // 调用 write_message
        pipe, // 传入或列举 pipe
        &BrokerResponse::Ready { // 执行语句
            pipe: pipe_name, // 字段/参数 pipe
            input_pipe: input_pipe_name, // 字段/参数 input_pipe
            token: helper_token, // 字段/参数 token
            pid, // 传入或列举 pid
        }, // 结束代码块
    ) // 结束代码块
} // 结束代码块

fn launch_session_helper( // 定义函数 launch_session_helper
    session: u32, // 字段/参数 session
    pipe: &str, // 字段/参数 pipe
    input_pipe: &str, // 字段/参数 input_pipe
    token: &str, // 字段/参数 token
) -> Result<(u32, HANDLE)> { // 执行语句
    if session == 0 || session == u32::MAX { // 条件判断
        bail!("没有活动交互式会话"); // 立即返回错误
    } // 结束代码块
    enable_privilege(SE_ASSIGNPRIMARYTOKEN_NAME) // 调用 enable_privilege
        .context("LocalSystem 服务缺少 SeAssignPrimaryTokenPrivilege")?; // 错误处理与转换
    enable_privilege(SE_INCREASE_QUOTA_NAME) // 调用 enable_privilege
        .context("LocalSystem 服务缺少 SeIncreaseQuotaPrivilege")?; // 错误处理与转换
    enable_privilege(SE_TCB_NAME).context("LocalSystem 服务缺少 SeTcbPrivilege")?; // 调用 enable_privilege

    let mut process_token: HANDLE = ptr::null_mut(); // 声明可变变量 process_token
    if unsafe { // 条件判断
        OpenProcessToken( // 调用 OpenProcessToken
            GetCurrentProcess(), // 调用 GetCurrentProcess
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, // 执行语句
            &mut process_token, // 执行语句
        ) // 结束代码块
    } == 0 // 执行语句
    { // 开始代码块
        bail!("无法打开服务令牌: {}", unsafe { GetLastError() }); // 立即返回错误
    } // 结束代码块
    let mut session_token: HANDLE = ptr::null_mut(); // 声明可变变量 session_token
    let duplicated = unsafe { // 绑定变量 duplicated
        DuplicateTokenEx( // 调用 DuplicateTokenEx
            process_token, // 传入或列举 process_token
            MAXIMUM_ALLOWED, // 构造或分支 MAXIMUM_ALLOWED
            ptr::null(), // 字段/参数 ptr
            windows_sys::Win32::Security::SecurityImpersonation, // 字段/参数 windows_sys
            TokenPrimary, // 构造或分支 TokenPrimary
            &mut session_token, // 执行语句
        ) // 结束代码块
    }; // 结束代码块
    unsafe { // 不安全代码块
        CloseHandle(process_token); // 调用 CloseHandle
    } // 结束代码块
    if duplicated == 0 { // 条件判断
        bail!("无法复制服务令牌: {}", unsafe { GetLastError() }); // 立即返回错误
    } // 结束代码块
    let set_ok = unsafe { // 绑定变量 set_ok
        SetTokenInformation( // 调用 SetTokenInformation
            session_token, // 传入或列举 session_token
            TokenSessionId, // 构造或分支 TokenSessionId
            &session as *const u32 as *const c_void, // 执行语句
            size_of::<u32>() as u32, // 字段/参数 size_of
        ) // 结束代码块
    }; // 结束代码块
    if set_ok == 0 { // 条件判断
        let error = unsafe { GetLastError() }; // 绑定变量 error
        unsafe { // 不安全代码块
            CloseHandle(session_token); // 调用 CloseHandle
        } // 结束代码块
        bail!("无法把助手切换到控制台会话: {error}"); // 立即返回错误
    } // 结束代码块
    let executable = std::env::current_exe().context("读取安全桌面服务路径失败")?; // 绑定变量 executable
    let command = format!( // 绑定变量 command
        "\"{}\" {SECURE_SERVICE_FLAG} --session-helper --pipe \"{}\" --input-pipe \"{}\" --token {} --parent {}", // 执行语句
        executable.display(), // 执行语句
        pipe, // 传入或列举 pipe
        input_pipe, // 传入或列举 input_pipe
        token, // 传入或列举 token
        std::process::id() // 字段/参数 std
    ); // 执行语句
    let mut command: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect(); // 声明可变变量 command
    let mut desktop = wide(r"winsta0\Winlogon"); // 声明可变变量 desktop
    let mut startup: STARTUPINFOW = unsafe { zeroed() }; // 声明可变变量 startup
    startup.cb = size_of::<STARTUPINFOW>() as u32; // 赋值 startup.cb
    startup.lpDesktop = desktop.as_mut_ptr(); // 赋值 startup.lpDesktop
    startup.dwFlags = STARTF_USESHOWWINDOW; // 赋值 startup.dwFlags
    startup.wShowWindow = SW_HIDE as u16; // 赋值 startup.wShowWindow
    let mut info: PROCESS_INFORMATION = unsafe { zeroed() }; // 声明可变变量 info
    let created = unsafe { // 绑定变量 created
        CreateProcessAsUserW( // 调用 CreateProcessAsUserW
            session_token, // 传入或列举 session_token
            ptr::null(), // 字段/参数 ptr
            command.as_mut_ptr(), // 执行语句
            ptr::null(), // 字段/参数 ptr
            ptr::null(), // 字段/参数 ptr
            0, // 执行语句
            CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW, // 执行语句
            ptr::null(), // 字段/参数 ptr
            ptr::null(), // 字段/参数 ptr
            &startup, // 执行语句
            &mut info, // 执行语句
        ) // 结束代码块
    }; // 结束代码块
    unsafe { // 不安全代码块
        CloseHandle(session_token); // 调用 CloseHandle
    } // 结束代码块
    if created == 0 { // 条件判断
        bail!("无法启动安全桌面助手: {}", unsafe { // 立即返回错误
            GetLastError() // 调用 GetLastError
        }); // 结束代码块
    } // 结束代码块
    unsafe { // 不安全代码块
        CloseHandle(info.hThread); // 调用 CloseHandle
    } // 结束代码块
    Ok((info.dwProcessId, info.hProcess)) // 返回成功结果
} // 结束代码块

fn enable_privilege(name: windows_sys::core::PCWSTR) -> Result<()> { // 定义函数 enable_privilege
    unsafe { // 不安全代码块
        let mut token: HANDLE = ptr::null_mut(); // 声明可变变量 token
        if OpenProcessToken( // 条件判断
            GetCurrentProcess(), // 调用 GetCurrentProcess
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, // 执行语句
            &mut token, // 执行语句
        ) == 0 // 执行语句
        { // 开始代码块
            bail!("OpenProcessToken 失败: {}", GetLastError()); // 立即返回错误
        } // 结束代码块
        let mut luid = zeroed(); // 声明可变变量 luid
        if LookupPrivilegeValueW(ptr::null(), name, &mut luid) == 0 { // 条件判断
            let error = GetLastError(); // 绑定变量 error
            CloseHandle(token); // 调用 CloseHandle
            bail!("LookupPrivilegeValueW 失败: {error}"); // 立即返回错误
        } // 结束代码块
        let mut privileges: TOKEN_PRIVILEGES = zeroed(); // 声明可变变量 privileges
        privileges.PrivilegeCount = 1; // 赋值 privileges.PrivilegeC...
        privileges.Privileges[0].Luid = luid; // 赋值 privileges.Privileges...
        privileges.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED; // 赋值 privileges.Privileges...
        SetLastError(0); // 调用 SetLastError
        let adjusted = AdjustTokenPrivileges( // 绑定变量 adjusted
            token, // 传入或列举 token
            0, // 执行语句
            &privileges, // 执行语句
            size_of::<TOKEN_PRIVILEGES>() as u32, // 字段/参数 size_of
            ptr::null_mut(), // 字段/参数 ptr
            ptr::null_mut(), // 字段/参数 ptr
        ); // 执行语句
        let error = GetLastError(); // 绑定变量 error
        CloseHandle(token); // 调用 CloseHandle
        if adjusted == 0 { // 条件判断
            bail!("AdjustTokenPrivileges 失败: {error}"); // 立即返回错误
        } // 结束代码块
        if error == ERROR_NOT_ALL_ASSIGNED { // 条件判断
            bail!( // 立即返回错误
                "权限未授予: {}", // 执行语句
                String::from_utf16_lossy(&std::slice::from_raw_parts(name, wcs_len(name))) // 执行语句
            ); // 执行语句
        } // 结束代码块
        Ok(()) // 返回成功结果
    } // 结束代码块
} // 结束代码块

fn install_service(source: &Path, extra_user_sid: Option<&str>) -> Result<()> { // 定义函数 install_service
    // 先将状态标记置为无效：安装或启动失败时不能残留标记，
    // 否则下次启动会误以为服务处于健康状态。
    let _ = std::fs::remove_file(version_path()); // 绑定变量 _
    if !source.is_file() { // 条件判断
        bail!( // 立即返回错误
            "缺少安全桌面服务程序 {}，请使用完整发布包并重新解压所有文件", // 执行语句
            source.display() // 执行语句
        ); // 执行语句
    } // 结束代码块
    std::fs::create_dir_all(data_dir()).context("创建 Aurora Desk 数据目录失败")?; // 字段/参数 std
    stop_service_for_update()?; // 调用 stop_service_for_update
    let destination = service_executable_path(); // 绑定变量 destination
    if let Some(parent) = destination.parent() { // 模式匹配条件分支
        std::fs::create_dir_all(parent).context("创建 Aurora Desk 安装目录失败")?; // 字段/参数 std
    } // 结束代码块
    let binary_hash = if source == destination { // 绑定变量 binary_hash
        sha256_file(source)? // 调用 sha256_file
    } else { // 否则分支
        copy_service_binary(source, &destination)? // 调用 copy_service_binary
    }; // 结束代码块
    write_install_token(extra_user_sid)?; // 调用 write_install_token
    create_or_update_service(&destination)?; // 调用 create_or_update_service
    start_service()?; // 调用 start_service
    wait_service_running(Duration::from_secs(15))?; // 调用 wait_service_running
    write_version_marker(&binary_hash)?; // 调用 write_version_marker
    log_service(&format!( // 调用 log_service
        "installed secure service {} ({})", // 执行语句
        destination.display(), // 执行语句
        binary_hash // 执行语句
    )); // 执行语句
    Ok(()) // 返回成功结果
} // 结束代码块

fn copy_service_binary(source: &Path, destination: &Path) -> Result<String> { // 定义函数 copy_service_binary
    // 读取字节期间禁止写入共享，防止用户可写的源文件在校验哈希与安装之间被替换。
    // 目标文件位于 Program Files 下，并采用原子替换。
    let mut input = OpenOptions::new() // 声明可变变量 input
        .read(true) // 调用方法 read
        .share_mode(FILE_SHARE_READ) // 调用方法 share_mode
        .open(source) // 调用方法 open
        .with_context(|| format!("打开安全桌面服务程序 {} 失败", source.display()))?; // 错误处理与转换
    let mut data = Vec::new(); // 声明可变变量 data
    input // 执行语句
        .read_to_end(&mut data) // 调用方法 read_to_end
        .context("读取安全桌面服务程序失败")?; // 错误处理与转换
    if data.is_empty() { // 条件判断
        bail!("安全桌面服务程序为空"); // 立即返回错误
    } // 结束代码块
    let expected = sha256_bytes(&data); // 绑定变量 expected
    let temp = // 绑定变量 temp
        destination.with_file_name(format!(".aurora-secure-service-{}.new", std::process::id())); // 执行语句
    std::fs::write(&temp, &data) // 字段/参数 std
        .with_context(|| format!("写入临时服务程序 {} 失败", temp.display()))?; // 错误处理与转换
    let written = sha256_file(&temp)?; // 绑定变量 written
    if written != expected { // 条件判断
        let _ = std::fs::remove_file(&temp); // 绑定变量 _
        bail!("安全桌面服务程序复制校验失败"); // 立即返回错误
    } // 结束代码块
    let mut from: Vec<u16> = temp // 声明可变变量 from
        .as_os_str() // 调用方法 as_os_str
        .encode_wide() // 调用方法 encode_wide
        .chain(std::iter::once(0)) // 调用方法 chain
        .collect(); // 收集为集合
    let mut to: Vec<u16> = destination // 声明可变变量 to
        .as_os_str() // 调用方法 as_os_str
        .encode_wide() // 调用方法 encode_wide
        .chain(std::iter::once(0)) // 调用方法 chain
        .collect(); // 收集为集合
    let replaced = unsafe { // 绑定变量 replaced
        MoveFileExW( // 调用 MoveFileExW
            from.as_mut_ptr(), // 执行语句
            to.as_mut_ptr(), // 执行语句
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH, // 执行语句
        ) // 结束代码块
    }; // 结束代码块
    if replaced == 0 { // 条件判断
        let error = unsafe { GetLastError() }; // 绑定变量 error
        let _ = std::fs::remove_file(&temp); // 绑定变量 _
        bail!("替换安全桌面服务程序失败: {error}"); // 立即返回错误
    } // 结束代码块
    if sha256_file(destination)? != expected { // 条件判断
        bail!("安装后的安全桌面服务程序哈希不匹配"); // 立即返回错误
    } // 结束代码块
    Ok(expected) // 返回成功结果
} // 结束代码块

fn sha256_file(path: &Path) -> Result<String> { // 定义函数 sha256_file
    let mut file = File::open(path).with_context(|| format!("打开 {} 失败", path.display()))?; // 声明可变变量 file
    let mut hasher = Sha256::new(); // 声明可变变量 hasher
    let mut buffer = [0u8; 64 * 1024]; // 声明可变变量 buffer
    loop { // 持续循环
        let read = file.read(&mut buffer)?; // 绑定变量 read
        if read == 0 { // 条件判断
            break; // 跳出循环
        } // 结束代码块
        hasher.update(&buffer[..read]); // 执行语句
    } // 结束代码块
    Ok(format!("{:x}", hasher.finalize())) // 返回成功结果
} // 结束代码块

fn sha256_bytes(data: &[u8]) -> String { // 定义函数 sha256_bytes
    format!("{:x}", Sha256::digest(data)) // 格式化字符串
} // 结束代码块

fn stop_service_for_update() -> Result<()> { // 定义函数 stop_service_for_update
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) }; // 绑定变量 manager
    if manager.is_null() { // 条件判断
        bail!("无法打开服务管理器: {}", unsafe { GetLastError() }); // 立即返回错误
    } // 结束代码块
    let name = wide(SERVICE_NAME); // 绑定变量 name
    let service = unsafe { OpenServiceW(manager, name.as_ptr(), SERVICE_ALL_ACCESS) }; // 绑定变量 service
    if service.is_null() { // 条件判断
        let error = unsafe { GetLastError() }; // 绑定变量 error
        unsafe { // 不安全代码块
            CloseServiceHandle(manager); // 调用 CloseServiceHandle
        } // 结束代码块
        if error == ERROR_SERVICE_DOES_NOT_EXIST { // 条件判断
            return Ok(()); // 返回结果
        } // 结束代码块
        bail!("无法打开 Aurora 安全桌面服务: {error}"); // 立即返回错误
    } // 结束代码块
    let mut status: SERVICE_STATUS = unsafe { zeroed() }; // 声明可变变量 status
    unsafe { // 不安全代码块
        ControlService(service, SERVICE_CONTROL_STOP, &mut status); // 调用 ControlService
    } // 结束代码块
    let mut stopped = false; // 声明可变变量 stopped
    for _ in 0..100 { // 遍历循环
        let ok = unsafe { QueryServiceStatus(service, &mut status) }; // 绑定变量 ok
        if ok != 0 && status.dwCurrentState == SERVICE_STOPPED { // 条件判断
            stopped = true; // 赋值 stopped
            break; // 跳出循环
        } // 结束代码块
        thread::sleep(Duration::from_millis(100)); // 字段/参数 thread
    } // 结束代码块
    unsafe { // 不安全代码块
        CloseServiceHandle(service); // 调用 CloseServiceHandle
        CloseServiceHandle(manager); // 调用 CloseServiceHandle
    } // 结束代码块
    if !stopped { // 条件判断
        bail!("等待 Aurora 安全桌面服务停止超时"); // 立即返回错误
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn create_or_update_service(destination: &Path) -> Result<()> { // 定义函数 create_or_update_service
    let manager = unsafe { // 绑定变量 manager
        OpenSCManagerW( // 调用 OpenSCManagerW
            ptr::null(), // 字段/参数 ptr
            ptr::null(), // 字段/参数 ptr
            SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE, // 执行语句
        ) // 结束代码块
    }; // 结束代码块
    if manager.is_null() { // 条件判断
        bail!("无法打开服务管理器: {}", unsafe { GetLastError() }); // 立即返回错误
    } // 结束代码块
    let binary = service_command_line(destination); // 绑定变量 binary
    let binary: Vec<u16> = binary.encode_utf16().chain(std::iter::once(0)).collect(); // 绑定变量 binary
    let name = wide(SERVICE_NAME); // 绑定变量 name
    let display = wide(SERVICE_DISPLAY_NAME); // 绑定变量 display
    let service = unsafe { // 绑定变量 service
        CreateServiceW( // 调用 CreateServiceW
            manager, // 传入或列举 manager
            name.as_ptr(), // 执行语句
            display.as_ptr(), // 执行语句
            SERVICE_ALL_ACCESS, // 构造或分支 SERVICE_ALL_ACCESS
            SERVICE_WIN32_OWN_PROCESS, // 构造或分支 SERVICE_WIN32_OWN_PROCESS
            SERVICE_AUTO_START, // 构造或分支 SERVICE_AUTO_START
            SERVICE_ERROR_NORMAL, // 构造或分支 SERVICE_ERROR_NORMAL
            binary.as_ptr(), // 执行语句
            ptr::null(), // 字段/参数 ptr
            ptr::null_mut(), // 字段/参数 ptr
            ptr::null(), // 字段/参数 ptr
            ptr::null(), // 字段/参数 ptr
            ptr::null(), // 字段/参数 ptr
        ) // 结束代码块
    }; // 结束代码块
    if service.is_null() { // 条件判断
        let error = unsafe { GetLastError() }; // 绑定变量 error
        if error == 1073 { // 条件判断
            let existing = unsafe { OpenServiceW(manager, name.as_ptr(), SERVICE_ALL_ACCESS) }; // 绑定变量 existing
            if existing.is_null() { // 条件判断
                unsafe { // 不安全代码块
                    CloseServiceHandle(manager); // 调用 CloseServiceHandle
                } // 结束代码块
                bail!("打开已有安全桌面服务失败: {}", unsafe { // 立即返回错误
                    GetLastError() // 调用 GetLastError
                }); // 结束代码块
            } // 结束代码块
            let changed = unsafe { // 绑定变量 changed
                ChangeServiceConfigW( // 调用 ChangeServiceConfigW
                    existing, // 传入或列举 existing
                    SERVICE_WIN32_OWN_PROCESS, // 构造或分支 SERVICE_WIN32_OWN_PROCESS
                    SERVICE_AUTO_START, // 构造或分支 SERVICE_AUTO_START
                    SERVICE_ERROR_NORMAL, // 构造或分支 SERVICE_ERROR_NORMAL
                    binary.as_ptr(), // 执行语句
                    ptr::null(), // 字段/参数 ptr
                    ptr::null_mut(), // 字段/参数 ptr
                    ptr::null(), // 字段/参数 ptr
                    ptr::null(), // 字段/参数 ptr
                    ptr::null(), // 字段/参数 ptr
                    display.as_ptr(), // 执行语句
                ) // 结束代码块
            }; // 结束代码块
            let change_error = unsafe { GetLastError() }; // 绑定变量 change_error
            unsafe { // 不安全代码块
                CloseServiceHandle(existing); // 调用 CloseServiceHandle
                CloseServiceHandle(manager); // 调用 CloseServiceHandle
            } // 结束代码块
            if changed == 0 { // 条件判断
                bail!("更新安全桌面服务失败: {change_error}"); // 立即返回错误
            } // 结束代码块
            return Ok(()); // 返回结果
        } // 结束代码块
        unsafe { // 不安全代码块
            CloseServiceHandle(manager); // 调用 CloseServiceHandle
        } // 结束代码块
        bail!("创建安全桌面服务失败: {error}"); // 立即返回错误
    } // 结束代码块
    unsafe { // 不安全代码块
        CloseServiceHandle(service); // 调用 CloseServiceHandle
        CloseServiceHandle(manager); // 调用 CloseServiceHandle
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn start_service() -> Result<()> { // 定义函数 start_service
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) }; // 绑定变量 manager
    if manager.is_null() { // 条件判断
        bail!("无法打开服务管理器: {}", unsafe { GetLastError() }); // 立即返回错误
    } // 结束代码块
    let name = wide(SERVICE_NAME); // 绑定变量 name
    let service = // 绑定变量 service
        unsafe { OpenServiceW(manager, name.as_ptr(), SERVICE_START | SERVICE_QUERY_STATUS) }; // 不安全代码块
    if service.is_null() { // 条件判断
        unsafe { // 不安全代码块
            CloseServiceHandle(manager); // 调用 CloseServiceHandle
        } // 结束代码块
        bail!("无法打开安全桌面服务: {}", unsafe { // 立即返回错误
            GetLastError() // 调用 GetLastError
        }); // 结束代码块
    } // 结束代码块
    let started = unsafe { StartServiceW(service, 0, ptr::null()) }; // 绑定变量 started
    let error = unsafe { GetLastError() }; // 绑定变量 error
    unsafe { // 不安全代码块
        CloseServiceHandle(service); // 调用 CloseServiceHandle
        CloseServiceHandle(manager); // 调用 CloseServiceHandle
    } // 结束代码块
    if started == 0 && error != ERROR_SERVICE_ALREADY_RUNNING { // 条件判断
        bail!("启动安全桌面服务失败: {error}"); // 立即返回错误
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn wait_service_running(timeout: Duration) -> Result<()> { // 定义函数 wait_service_running
    let deadline = Instant::now() + timeout; // 绑定变量 deadline
    loop { // 持续循环
        if query_service_state().is_ok_and(|state| state.running) { // 条件判断
            return Ok(()); // 返回结果
        } // 结束代码块
        if Instant::now() >= deadline { // 条件判断
            bail!("安全桌面服务未能在限定时间内进入 RUNNING 状态"); // 立即返回错误
        } // 结束代码块
        thread::sleep(Duration::from_millis(150)); // 字段/参数 thread
    } // 结束代码块
} // 结束代码块

fn uninstall_service() -> Result<()> { // 定义函数 uninstall_service
    stop_service_for_update()?; // 调用 stop_service_for_update
    let manager = unsafe { // 绑定变量 manager
        OpenSCManagerW( // 调用 OpenSCManagerW
            ptr::null(), // 字段/参数 ptr
            ptr::null(), // 字段/参数 ptr
            SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE, // 执行语句
        ) // 结束代码块
    }; // 结束代码块
    if manager.is_null() { // 条件判断
        bail!("无法打开服务管理器: {}", unsafe { GetLastError() }); // 立即返回错误
    } // 结束代码块
    let name = wide(SERVICE_NAME); // 绑定变量 name
    let service = unsafe { OpenServiceW(manager, name.as_ptr(), SERVICE_ALL_ACCESS) }; // 绑定变量 service
    if service.is_null() { // 条件判断
        let error = unsafe { GetLastError() }; // 绑定变量 error
        unsafe { // 不安全代码块
            CloseServiceHandle(manager); // 调用 CloseServiceHandle
        } // 结束代码块
        if error == ERROR_SERVICE_DOES_NOT_EXIST { // 条件判断
            return Ok(()); // 返回结果
        } // 结束代码块
        bail!("无法打开安全桌面服务: {error}"); // 立即返回错误
    } // 结束代码块
    let deleted = unsafe { DeleteService(service) }; // 绑定变量 deleted
    unsafe { // 不安全代码块
        CloseServiceHandle(service); // 调用 CloseServiceHandle
        CloseServiceHandle(manager); // 调用 CloseServiceHandle
    } // 结束代码块
    if deleted == 0 { // 条件判断
        bail!("删除安全桌面服务失败: {}", unsafe { // 立即返回错误
            GetLastError() // 调用 GetLastError
        }); // 结束代码块
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn service_is_current() -> bool { // 定义函数 service_is_current
    let Ok(source) = resolve_service_source() else { // 绑定变量 Ok
        return false; // 返回结果
    }; // 结束代码块
    if !source.is_file() { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    let Ok(hash) = sha256_file(&source) else { // 绑定变量 Ok
        return false; // 返回结果
    }; // 结束代码块
    let marker_ok = std::fs::read_to_string(version_path()) // 绑定变量 marker_ok
        .ok() // 调用方法 ok
        .is_some_and(|value| value.trim() == expected_version_marker(&hash)); // 调用方法 is_some_and
    if !marker_ok || read_install_token().is_err() { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    // 标记记录的是已批准安装的源二进制。此处同时校验 Program Files 中的副本；
    // 否则被篡改或过期的服务可执行文件可能继续以 LocalSystem 运行，而本检查仍误判为最新。
    let installed = service_executable_path(); // 绑定变量 installed
    let Ok(installed_hash) = sha256_file(&installed) else { // 绑定变量 Ok
        return false; // 返回结果
    }; // 结束代码块
    if installed_hash != hash { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    query_service_state().is_ok_and(|state| { // 调用 query_service_state
        state.running // 执行语句
            && state.auto_start // 执行语句
            && service_account_is_system(&state.account) // 执行语句
            && service_binary_matches(&state.binary_path, &installed) // 执行语句
    }) // 结束代码块
} // 结束代码块

fn expected_version_marker(binary_hash: &str) -> String { // 定义函数 expected_version_marker
    format!( // 格式化字符串
        "{SECURE_PROTOCOL_VERSION};{};{binary_hash}", // 执行语句
        env!("CARGO_PKG_VERSION") // 执行语句
    ) // 结束代码块
} // 结束代码块

struct ServiceState { // 定义结构体 ServiceState
    running: bool, // 字段/参数 running
    auto_start: bool, // 字段/参数 auto_start
    binary_path: String, // 字段/参数 binary_path
    account: String, // 字段/参数 account
} // 结束代码块

fn query_service_state() -> Result<ServiceState> { // 定义函数 query_service_state
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) }; // 绑定变量 manager
    if manager.is_null() { // 条件判断
        bail!("无法打开服务管理器: {}", unsafe { GetLastError() }); // 立即返回错误
    } // 结束代码块
    let name = wide(SERVICE_NAME); // 绑定变量 name
    let service = unsafe { // 绑定变量 service
        OpenServiceW( // 调用 OpenServiceW
            manager, // 传入或列举 manager
            name.as_ptr(), // 执行语句
            SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG, // 执行语句
        ) // 结束代码块
    }; // 结束代码块
    if service.is_null() { // 条件判断
        let error = unsafe { GetLastError() }; // 绑定变量 error
        unsafe { // 不安全代码块
            CloseServiceHandle(manager); // 调用 CloseServiceHandle
        } // 结束代码块
        bail!("无法查询 Aurora 安全桌面服务: {error}"); // 立即返回错误
    } // 结束代码块
    let mut status: SERVICE_STATUS = unsafe { zeroed() }; // 声明可变变量 status
    let queried = unsafe { QueryServiceStatus(service, &mut status) }; // 绑定变量 queried
    if queried == 0 { // 条件判断
        let error = unsafe { GetLastError() }; // 绑定变量 error
        unsafe { // 不安全代码块
            CloseServiceHandle(service); // 调用 CloseServiceHandle
            CloseServiceHandle(manager); // 调用 CloseServiceHandle
        } // 结束代码块
        bail!("读取安全桌面服务状态失败: {error}"); // 立即返回错误
    } // 结束代码块
    let mut needed = 0u32; // 声明可变变量 needed
    unsafe { // 不安全代码块
        QueryServiceConfigW(service, ptr::null_mut(), 0, &mut needed); // 调用 QueryServiceConfigW
    } // 结束代码块
    if needed == 0 { // 条件判断
        let error = unsafe { GetLastError() }; // 绑定变量 error
        unsafe { // 不安全代码块
            CloseServiceHandle(service); // 调用 CloseServiceHandle
            CloseServiceHandle(manager); // 调用 CloseServiceHandle
        } // 结束代码块
        bail!("读取安全桌面服务配置长度失败: {error}"); // 立即返回错误
    } // 结束代码块
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8)]; // 声明可变变量 buffer
    let ok = unsafe { // 绑定变量 ok
        QueryServiceConfigW( // 调用 QueryServiceConfigW
            service, // 传入或列举 service
            buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>(), // 执行语句
            needed, // 传入或列举 needed
            &mut needed, // 执行语句
        ) // 结束代码块
    }; // 结束代码块
    let config_error = unsafe { GetLastError() }; // 绑定变量 config_error
    unsafe { // 不安全代码块
        CloseServiceHandle(service); // 调用 CloseServiceHandle
        CloseServiceHandle(manager); // 调用 CloseServiceHandle
    } // 结束代码块
    if ok == 0 { // 条件判断
        bail!("读取安全桌面服务配置失败: {config_error}"); // 立即返回错误
    } // 结束代码块
    let config = unsafe { &*(buffer.as_ptr().cast::<QUERY_SERVICE_CONFIGW>()) }; // 绑定变量 config
    Ok(ServiceState { // 返回成功结果
        running: status.dwCurrentState == SERVICE_RUNNING, // 字段/参数 running
        auto_start: config.dwStartType == SERVICE_AUTO_START, // 字段/参数 auto_start
        binary_path: wide_ptr_to_string(config.lpBinaryPathName), // 字段/参数 binary_path
        account: wide_ptr_to_string(config.lpServiceStartName), // 字段/参数 account
    }) // 结束代码块
} // 结束代码块

fn wide_ptr_to_string(value: windows_sys::core::PWSTR) -> String { // 定义函数 wide_ptr_to_string
    if value.is_null() { // 条件判断
        return String::new(); // 返回结果
    } // 结束代码块
    let mut length = 0; // 声明可变变量 length
    unsafe { // 不安全代码块
        while *value.add(length) != 0 { // 条件循环
            length += 1; // 执行语句
        } // 结束代码块
        String::from_utf16_lossy(std::slice::from_raw_parts(value, length)) // 执行语句
    } // 结束代码块
} // 结束代码块

fn service_account_is_system(account: &str) -> bool { // 定义函数 service_account_is_system
    account.is_empty() || account.eq_ignore_ascii_case("LocalSystem") // 执行语句
} // 结束代码块

fn service_binary_matches(actual: &str, expected: &Path) -> bool { // 定义函数 service_binary_matches
    let trimmed = actual.trim(); // 绑定变量 trimmed
    let (exe, rest) = if let Some(after_open) = trimmed.strip_prefix('"') { // 解构绑定变量
        let Some((exe, tail)) = after_open.split_once('"') else { // 绑定变量 Some
            return false; // 返回结果
        }; // 结束代码块
        (exe, tail.trim()) // 执行语句
    } else { // 否则分支
        let Some((exe, tail)) = trimmed.rsplit_once(char::is_whitespace) else { // 绑定变量 Some
            return false; // 返回结果
        }; // 结束代码块
        (exe.trim(), tail.trim()) // 执行语句
    }; // 结束代码块
    let expected = expected.to_string_lossy(); // 绑定变量 expected
    exe.eq_ignore_ascii_case(&expected) && rest == SECURE_SERVICE_FLAG // 执行语句
} // 结束代码块

fn run_session_helper( // 定义函数 run_session_helper
    pipe_name: &str, // 字段/参数 pipe_name
    input_pipe_name: &str, // 字段/参数 input_pipe_name
    token: &str, // 字段/参数 token
    parent_pid: u32, // 字段/参数 parent_pid
) -> Result<()> { // 执行语句
    // 被控端按显示器物理像素映射归一化输入。
    // 若未启用每显示器 DPI 感知，助手会收到缩放后的坐标，且在 125%/150% 缩放屏上 BitBlt 会截断区域。
    crate::system::platform::become_dpi_aware(); // 字段/参数 crate
    let desktop = // 绑定变量 desktop
        attach_to_input_desktop().context("安全桌面助手无法附加到当前输入桌面")?; // 调用 attach_to_input_desktop
    log_service(&format!( // 调用 log_service
        "secure helper attached to input desktop {desktop}" // 执行语句
    )); // 执行语句
    let service_down = Arc::new(AtomicBool::new(false)); // 绑定变量 service_down
    let parent = unsafe { OpenProcess(SYNCHRONIZE, 0, parent_pid) }; // 绑定变量 parent
    if parent.is_null() { // 条件判断
        bail!("安全桌面服务父进程已退出: {}", unsafe { // 立即返回错误
            GetLastError() // 调用 GetLastError
        }); // 结束代码块
    } // 结束代码块
    let parent = parent as usize; // 绑定变量 parent
    let service_down_thread = service_down.clone(); // 绑定变量 service_down_thread
    thread::Builder::new() // 字段/参数 thread
        .name("aurora-secure-parent".into()) // 调用方法 name
        .spawn(move || { // 调用方法 spawn
            let parent = parent as HANDLE; // 绑定变量 parent
            unsafe { // 不安全代码块
                WaitForSingleObject(parent, u32::MAX); // 调用 WaitForSingleObject
                service_down_thread.store(true, Ordering::Release); // 执行语句
                CloseHandle(parent); // 调用 CloseHandle
            } // 结束代码块
        }) // 结束代码块
        .context("创建安全桌面父进程监视线程失败")?; // 错误处理与转换
    let descriptor = SecurityDescriptor::from_sddl(BROKER_PIPE_SDDL)?; // 绑定变量 descriptor
    let attributes = SECURITY_ATTRIBUTES { // 绑定变量 attributes
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, // 执行语句
        lpSecurityDescriptor: descriptor.0, // 执行语句
        bInheritHandle: 0, // 执行语句
    }; // 结束代码块
    // 同时创建画面管道（握手后仅写入）与输入管道（仅读取），
    // 彻底避免同步句柄上的读写串行化死锁。
    let frames_name = wide(pipe_name); // 绑定变量 frames_name
    let frames_pipe = unsafe { // 绑定变量 frames_pipe
        CreateNamedPipeW( // 调用 CreateNamedPipeW
            frames_name.as_ptr(), // 执行语句
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE, // 执行语句
            8, // 执行语句
            1, // 执行语句
            8 * 1024 * 1024, // 执行语句
            64 * 1024, // 执行语句
            0, // 执行语句
            &attributes, // 执行语句
        ) // 结束代码块
    }; // 结束代码块
    if frames_pipe == INVALID_HANDLE_VALUE { // 条件判断
        bail!("创建安全桌面画面管道失败: {}", unsafe { // 立即返回错误
            GetLastError() // 调用 GetLastError
        }); // 结束代码块
    } // 结束代码块
    let input_name = wide(input_pipe_name); // 绑定变量 input_name
    let input_pipe = unsafe { // 绑定变量 input_pipe
        CreateNamedPipeW( // 调用 CreateNamedPipeW
            input_name.as_ptr(), // 执行语句
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, // 执行语句
            8, // 执行语句
            1, // 执行语句
            0, // 执行语句
            256 * 1024, // 执行语句
            0, // 执行语句
            &attributes, // 执行语句
        ) // 结束代码块
    }; // 结束代码块
    if input_pipe == INVALID_HANDLE_VALUE { // 条件判断
        let error = unsafe { GetLastError() }; // 绑定变量 error
        unsafe { // 不安全代码块
            CloseHandle(frames_pipe); // 调用 CloseHandle
        } // 结束代码块
        bail!("创建安全桌面输入管道失败: {error}"); // 立即返回错误
    } // 结束代码块
    if !wait_for_client(frames_pipe, Duration::from_secs(15)) { // 条件判断
        unsafe { // 不安全代码块
            CloseHandle(input_pipe); // 调用 CloseHandle
        } // 结束代码块
        bail!("等待安全桌面画面客户端连接超时"); // 立即返回错误
    } // 结束代码块
    let mut frames_pipe = unsafe { File::from_raw_handle(frames_pipe as RawHandle) }; // 声明可变变量 frames_pipe
    let hello: HelperRequest = // 绑定变量 hello
        match read_message_timeout(&mut frames_pipe, HELPER_HANDSHAKE_TIMEOUT) { // 模式匹配分支
            Ok(hello) => hello, // 返回成功结果
            Err(error) => { // 返回错误结果
                unsafe { // 不安全代码块
                    CloseHandle(input_pipe); // 调用 CloseHandle
                } // 结束代码块
                return Err(error); // 返回结果
            } // 结束代码块
        }; // 结束代码块
    let HelperRequest::Hello { // 绑定变量 HelperRequest
        token: received_token, // 字段/参数 token
        protocol, // 传入或列举 protocol
        rect: requested_rect, // 字段/参数 rect
        fps: requested_fps, // 字段/参数 fps
    } = hello // 赋值 }
    else { // 否则分支
        unsafe { // 不安全代码块
            CloseHandle(input_pipe); // 调用 CloseHandle
        } // 结束代码块
        bail!("安全桌面助手握手消息无效"); // 立即返回错误
    }; // 结束代码块
    if protocol != SECURE_PROTOCOL_VERSION { // 条件判断
        let _ = write_message( // 绑定变量 _
            &mut frames_pipe, // 执行语句
            &HelperResponse::Error { // 执行语句
                message: format!("安全桌面助手协议不匹配: {protocol}"), // 字段/参数 message
            }, // 结束代码块
        ); // 执行语句
        unsafe { // 不安全代码块
            CloseHandle(input_pipe); // 调用 CloseHandle
        } // 结束代码块
        bail!("安全桌面助手协议不匹配"); // 立即返回错误
    } // 结束代码块
    if !constant_time_equal(received_token.as_bytes(), token.as_bytes()) { // 条件判断
        let _ = write_message( // 绑定变量 _
            &mut frames_pipe, // 执行语句
            &HelperResponse::Error { // 执行语句
                message: "安全桌面助手认证失败".into(), // 字段/参数 message
            }, // 结束代码块
        ); // 执行语句
        unsafe { // 不安全代码块
            CloseHandle(input_pipe); // 调用 CloseHandle
        } // 结束代码块
        bail!("安全桌面助手 token 校验失败"); // 立即返回错误
    } // 结束代码块
    let rect = sanitize_rect(requested_rect); // 绑定变量 rect
    let fps = requested_fps.clamp(5, 30); // 绑定变量 fps
    if let Err(error) = write_message( // 模式匹配条件分支
        &mut frames_pipe, // 执行语句
        &HelperResponse::Ready { // 执行语句
            width: rect.width, // 字段/参数 width
            height: rect.height, // 字段/参数 height
        }, // 结束代码块
    ) { // 执行语句
        unsafe { // 不安全代码块
            CloseHandle(input_pipe); // 调用 CloseHandle
        } // 结束代码块
        return Err(error); // 返回结果
    } // 结束代码块
    if !wait_for_client(input_pipe, Duration::from_secs(15)) { // 条件判断
        bail!("等待安全桌面输入客户端连接超时"); // 立即返回错误
    } // 结束代码块
    let mut input_pipe = unsafe { File::from_raw_handle(input_pipe as RawHandle) }; // 声明可变变量 input_pipe
    let writer = Arc::new(StdMutex::new(frames_pipe)); // 绑定变量 writer
    let stop = Arc::new(AtomicBool::new(false)); // 绑定变量 stop
    let wake = Arc::new((StdMutex::new(false), std::sync::Condvar::new())); // 绑定变量 wake
    let capture_writer = writer.clone(); // 绑定变量 capture_writer
    let capture_stop = stop.clone(); // 绑定变量 capture_stop
    let capture_wake = wake.clone(); // 绑定变量 capture_wake
    thread::Builder::new() // 字段/参数 thread
        .name("aurora-winlogon-capture".into()) // 调用方法 name
        .spawn(move || capture_loop(capture_writer, rect, fps, capture_stop, capture_wake)) // 调用方法 spawn
        .context("创建 Winlogon 采集线程失败")?; // 错误处理与转换

    let mut held_keys: Vec<String> = Vec::new(); // 声明可变变量 held_keys
    let mut held_buttons = [false; 3]; // 声明可变变量 held_buttons
    let mut last_desktop_sync = Instant::now(); // 声明可变变量 last_desktop_sync
    loop { // 持续循环
        let request = // 绑定变量 request
            match read_message_while_active::<HelperRequest>(&mut input_pipe, &service_down) { // 模式匹配分支
                Ok(Some(request)) => request, // 返回成功结果
                Ok(None) | Err(_) => break, // 返回成功结果
            }; // 结束代码块
        // 在锁屏、UAC 确认弹窗与 SAS 界面间无缝跟随当前活动输入桌面（Winlogon <-> Default），
        // 节流避免每次鼠标移动都重复打开/查询桌面句柄；若注入失败则强制同步一次并重试。
        if last_desktop_sync.elapsed() >= SECURE_DESKTOP_SYNC_INTERVAL { // 条件判断
            last_desktop_sync = Instant::now(); // 赋值 last_desktop_sync
            if let Ok(Some(name)) = sync_input_desktop() { // 模式匹配条件分支
                log_service(&format!( // 调用 log_service
                    "secure helper input thread switched to desktop {name}" // 执行语句
                )); // 执行语句
            } // 结束代码块
        } // 结束代码块
        let mut try_resync_and_retry = |op: &mut dyn FnMut() -> Result<()>| -> Result<()> { // 声明可变变量 try_resync_and_retry
            match op() { // 模式匹配分支
                Ok(()) => Ok(()), // 返回成功结果
                Err(_) => { // 返回错误结果
                    last_desktop_sync = Instant::now(); // 赋值 last_desktop_sync
                    if let Ok(Some(name)) = sync_input_desktop() { // 模式匹配条件分支
                        log_service(&format!( // 调用 log_service
                            "secure helper input thread switched to desktop {name}" // 执行语句
                        )); // 执行语句
                    } // 结束代码块
                    op() // 调用 op
                } // 结束代码块
            } // 结束代码块
        }; // 结束代码块
        match request { // 模式匹配分支
            HelperRequest::Pointer { x, y } => { // 匹配分支处理
                if let Err(error) = try_resync_and_retry(&mut || inject_pointer(x, y)) { // 模式匹配条件分支
                    let _ = send_helper_error(&writer, &error.to_string()); // 绑定变量 _
                } else { // 否则分支
                    if let Some((cx, cy, visible)) = sample_winlogon_cursor(rect) { // 模式匹配条件分支
                        if let Ok(mut pipe) = writer.try_lock() { // 模式匹配条件分支
                            let _ = write_message( // 绑定变量 _
                                &mut *pipe, // 执行语句
                                &HelperResponse::Cursor { // 执行语句
                                    x: cx, // 字段/参数 x
                                    y: cy, // 字段/参数 y
                                    visible, // 传入或列举 visible
                                }, // 结束代码块
                            ); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    notify_capture_wake(&wake); // 调用 notify_capture_wake
                } // 结束代码块
            } // 结束代码块
            HelperRequest::Button { button, action } => { // 匹配分支处理
                if let Err(error) = try_resync_and_retry(&mut || inject_button(button, action)) { // 模式匹配条件分支
                    let _ = send_helper_error(&writer, &error.to_string()); // 绑定变量 _
                } else { // 否则分支
                    let index = match button { // 绑定变量 index
                        MouseButton::Left => 0, // 匹配分支处理
                        MouseButton::Right => 1, // 匹配分支处理
                        MouseButton::Middle => 2, // 匹配分支处理
                    }; // 结束代码块
                    held_buttons[index] = matches!(action, MouseEventKind::Down); // 赋值 held_buttons[index]
                    notify_capture_wake(&wake); // 调用 notify_capture_wake
                } // 结束代码块
            } // 结束代码块
            HelperRequest::Wheel { // 执行语句
                horizontal, // 传入或列举 horizontal
                vertical, // 传入或列举 vertical
            } => { // 匹配分支处理
                if let Err(error) = // 模式匹配条件分支
                    try_resync_and_retry(&mut || inject_wheel(horizontal, vertical)) // 调用 try_resync_and_retry
                { // 开始代码块
                    let _ = send_helper_error(&writer, &error.to_string()); // 绑定变量 _
                } else { // 否则分支
                    notify_capture_wake(&wake); // 调用 notify_capture_wake
                } // 结束代码块
            } // 结束代码块
            HelperRequest::Key(event) => { // 匹配分支处理
                if let Err(error) = try_resync_and_retry(&mut || inject_key(&event)) { // 模式匹配条件分支
                    let _ = send_helper_error(&writer, &error.to_string()); // 绑定变量 _
                } else { // 否则分支
                    notify_capture_wake(&wake); // 调用 notify_capture_wake
                } // 结束代码块
                match event { // 模式匹配分支
                    KeyEvent::Down { key } => { // 匹配分支处理
                        if !held_keys.iter().any(|held| held == &key) { // 条件判断
                            held_keys.push(key); // 执行语句
                        } // 结束代码块
                    } // 结束代码块
                    KeyEvent::Up { key } => held_keys.retain(|held| held != &key), // 匹配分支处理
                    KeyEvent::Text { .. } => {} // 匹配分支处理
                } // 结束代码块
            } // 结束代码块
            HelperRequest::Stop => break, // 匹配分支处理
            HelperRequest::Hello { .. } => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
    stop.store(true, Ordering::Release); // 执行语句
    notify_capture_wake(&wake); // 调用 notify_capture_wake
    for key in held_keys { // 遍历循环
        let _ = inject_key(&KeyEvent::Up { key }); // 绑定变量 _
    } // 结束代码块
    for (index, button) in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] // 遍历循环
        .into_iter() // 调用方法 into_iter
        .enumerate() // 调用方法 enumerate
    { // 开始代码块
        if held_buttons[index] { // 条件判断
            let _ = inject_button(button, MouseEventKind::Up); // 绑定变量 _
        } // 结束代码块
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn notify_capture_wake(wake: &(StdMutex<bool>, std::sync::Condvar)) { // 定义函数 notify_capture_wake
    let (lock, condvar) = wake; // 解构绑定变量
    if let Ok(mut pending) = lock.lock() { // 模式匹配条件分支
        *pending = true; // 赋值 *pending
        condvar.notify_one(); // 执行语句
    } // 结束代码块
} // 结束代码块

fn sanitize_rect(rect: ScreenRect) -> ScreenRect { // 定义函数 sanitize_rect
    let virtual_left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) }; // 绑定变量 virtual_left
    let virtual_top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) }; // 绑定变量 virtual_top
    let virtual_width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32; // 绑定变量 virtual_width
    let virtual_height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32; // 绑定变量 virtual_height
    let left = rect // 绑定变量 left
        .left // 调用方法 left
        .clamp(virtual_left, virtual_left + virtual_width as i32 - 1); // 调用方法 clamp
    let top = rect // 绑定变量 top
        .top // 调用方法 top
        .clamp(virtual_top, virtual_top + virtual_height as i32 - 1); // 调用方法 clamp
    let width = rect.width.min(virtual_width).max(1); // 绑定变量 width
    let height = rect.height.min(virtual_height).max(1); // 绑定变量 height
    ScreenRect { // 构造或分支 ScreenRect
        left, // 传入或列举 left
        top, // 传入或列举 top
        width, // 传入或列举 width
        height, // 传入或列举 height
    } // 结束代码块
} // 结束代码块

fn capture_loop( // 定义函数 capture_loop
    writer: Arc<StdMutex<File>>, // 字段/参数 writer
    rect: ScreenRect, // 字段/参数 rect
    fps: u8, // 字段/参数 fps
    stop: Arc<AtomicBool>, // 字段/参数 stop
    wake: Arc<(StdMutex<bool>, std::sync::Condvar)>, // 字段/参数 wake
) { // 执行语句
    if let Err(error) = attach_to_input_desktop() { // 模式匹配条件分支
        let _ = send_helper_error(&writer, &format!("采集线程无法附加到输入桌面: {error}")); // 绑定变量 _
        return; // 返回结果
    } // 结束代码块
    let interval = Duration::from_secs_f64(1.0 / f64::from(fps.max(1))); // 绑定变量 interval
    let mut previous: Option<Vec<u8>> = None; // 声明可变变量 previous
    let mut last_cursor: Option<(i32, i32, bool)> = None; // 声明可变变量 last_cursor
    let mut last_sent: Option<Instant> = None; // 声明可变变量 last_sent
    let mut consecutive_failures = 0u32; // 声明可变变量 consecutive_failures
    while !stop.load(Ordering::Acquire) { // 条件循环
        let started = Instant::now(); // 绑定变量 started
        match sync_input_desktop() { // 模式匹配分支
            Ok(Some(name)) => { // 返回成功结果
                log_service(&format!("secure capture switched to desktop {name}")); // 调用 log_service
                previous = None; // 赋值 previous
            } // 结束代码块
            Ok(None) => {} // 返回成功结果
            Err(error) => { // 返回错误结果
                consecutive_failures = consecutive_failures.saturating_add(1); // 赋值 consecutive_failures
                if consecutive_failures >= 20 { // 条件判断
                    let _ = send_helper_error(&writer, &format!("安全桌面切换失败: {error}")); // 绑定变量 _
                    stop.store(true, Ordering::Release); // 执行语句
                    break; // 跳出循环
                } // 结束代码块
                thread::sleep(Duration::from_millis(200)); // 字段/参数 thread
                continue; // 跳过本轮继续循环
            } // 结束代码块
        } // 结束代码块
        let rgba = match capture_rect(rect) { // 绑定变量 rgba
            Ok(rgba) => { // 返回成功结果
                consecutive_failures = 0; // 赋值 consecutive_failures
                rgba // 执行语句
            } // 结束代码块
            Err(error) => { // 返回错误结果
                consecutive_failures = consecutive_failures.saturating_add(1); // 赋值 consecutive_failures
                // 显示器电源切换或桌面切换可能导致 BitBlt 连续几帧失败。
                // 保持助手存活并重试；仅在持续失败时才上报给被控端。
                if consecutive_failures >= 20 { // 条件判断
                    let _ = send_helper_error(&writer, &format!("安全桌面采集持续失败: {error}")); // 绑定变量 _
                    stop.store(true, Ordering::Release); // 执行语句
                    break; // 跳出循环
                } // 结束代码块
                thread::sleep(Duration::from_millis(200)); // 字段/参数 thread
                continue; // 跳过本轮继续循环
            } // 结束代码块
        }; // 结束代码块
        if let Some(cursor) = sample_winlogon_cursor(rect) { // 模式匹配条件分支
            if last_cursor != Some(cursor) { // 条件判断
                last_cursor = Some(cursor); // 赋值 last_cursor
                if let Ok(mut pipe) = writer.lock() { // 模式匹配条件分支
                    if write_message( // 条件判断
                        &mut *pipe, // 执行语句
                        &HelperResponse::Cursor { // 执行语句
                            x: cursor.0, // 字段/参数 x
                            y: cursor.1, // 字段/参数 y
                            visible: cursor.2, // 字段/参数 visible
                        }, // 结束代码块
                    ) // 结束代码块
                    .is_err() // 调用方法 is_err
                    { // 开始代码块
                        stop.store(true, Ordering::Release); // 执行语句
                        break; // 跳出循环
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        let changed = previous.as_deref() != Some(rgba.as_raw().as_slice()); // 绑定变量 changed
        let keepalive_due = last_sent.is_none_or(|at| at.elapsed() >= SECURE_KEEPALIVE_INTERVAL); // 绑定变量 keepalive_due
        if changed || keepalive_due { // 条件判断
            let (scaled, width, height) = crate::system::capture::downscale(&rgba, MAX_SECURE_WIDTH); // 解构绑定变量
            match crate::system::capture::encode_raw_jpeg(&scaled, SECURE_JPEG_QUALITY) { // 模式匹配分支
                Ok(jpeg) => { // 返回成功结果
                    let message = HelperResponse::Frame { // 绑定变量 message
                        timestamp_ms: now_ms(), // 字段/参数 timestamp_ms
                        width, // 传入或列举 width
                        height, // 传入或列举 height
                        jpeg, // 传入或列举 jpeg
                    }; // 结束代码块
                    let Ok(mut pipe) = writer.lock() else { // 绑定变量 Ok
                        break; // 跳出循环
                    }; // 结束代码块
                    if write_message(&mut *pipe, &message).is_err() { // 条件判断
                        stop.store(true, Ordering::Release); // 执行语句
                        break; // 跳出循环
                    } // 结束代码块
                    last_sent = Some(Instant::now()); // 赋值 last_sent
                } // 结束代码块
                Err(error) => { // 返回错误结果
                    let _ = send_helper_error(&writer, &error.to_string()); // 绑定变量 _
                    stop.store(true, Ordering::Release); // 执行语句
                    break; // 跳出循环
                } // 结束代码块
            } // 结束代码块
            if changed { // 条件判断
                previous = Some(rgba.into_raw()); // 赋值 previous
            } // 结束代码块
        } // 结束代码块
        let elapsed = started.elapsed(); // 绑定变量 elapsed
        if elapsed < interval { // 条件判断
            let wait = interval - elapsed; // 绑定变量 wait
            let (lock, condvar) = &*wake; // 解构绑定变量
            if let Ok(mut pending) = lock.lock() { // 模式匹配条件分支
                if !*pending { // 条件判断
                    if let Ok((guard, _)) = condvar.wait_timeout(pending, wait) { // 模式匹配条件分支
                        pending = guard; // 赋值 pending
                    } else { // 否则分支
                        continue; // 跳过本轮继续循环
                    } // 结束代码块
                } // 结束代码块
                *pending = false; // 赋值 *pending
            } else { // 否则分支
                thread::sleep(wait); // 字段/参数 thread
            } // 结束代码块
            let min_wait = SECURE_MIN_WAKE_INTERVAL.saturating_sub(started.elapsed()); // 绑定变量 min_wait
            if !min_wait.is_zero() { // 条件判断
                thread::sleep(min_wait); // 字段/参数 thread
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn sample_winlogon_cursor(rect: ScreenRect) -> Option<(i32, i32, bool)> { // 定义函数 sample_winlogon_cursor
    unsafe { // 不安全代码块
        let mut cursor: CURSORINFO = zeroed(); // 声明可变变量 cursor
        cursor.cbSize = size_of::<CURSORINFO>() as u32; // 赋值 cursor.cbSize
        if GetCursorInfo(&mut cursor) == 0 { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        let visible = (cursor.flags & CURSOR_SHOWING) != 0 && !cursor.hCursor.is_null(); // 绑定变量 visible
        Some(( // 构造有值选项
            cursor.ptScreenPos.x - rect.left, // 执行语句
            cursor.ptScreenPos.y - rect.top, // 执行语句
            visible, // 传入或列举 visible
        )) // 执行语句
    } // 结束代码块
} // 结束代码块

fn send_helper_error(writer: &Arc<StdMutex<File>>, message: &str) -> Result<()> { // 定义函数 send_helper_error
    let Ok(mut pipe) = writer.lock() else { // 绑定变量 Ok
        bail!("安全桌面写入锁已损坏"); // 立即返回错误
    }; // 结束代码块
    write_message( // 调用 write_message
        &mut *pipe, // 执行语句
        &HelperResponse::Error { // 执行语句
            message: message.to_string(), // 字段/参数 message
        }, // 结束代码块
    ) // 结束代码块
} // 结束代码块

fn capture_rect(rect: ScreenRect) -> Result<image::RgbaImage> { // 定义函数 capture_rect
    if rect.width == 0 || rect.height == 0 { // 条件判断
        bail!("安全桌面采集尺寸为空"); // 立即返回错误
    } // 结束代码块
    let driver = wide("DISPLAY"); // 绑定变量 driver
    unsafe { // 不安全代码块
        // 优先使用当前 Winlogon 线程桌面 DC；不可用时回退 CreateDCW("DISPLAY")。
        let window_dc = GetDC(ptr::null_mut()); // 绑定变量 window_dc
        let (screen, use_release_dc) = if !window_dc.is_null() { // 解构绑定变量
            (window_dc, true) // 执行语句
        } else { // 否则分支
            let created = CreateDCW(driver.as_ptr(), ptr::null(), ptr::null(), ptr::null()); // 绑定变量 created
            if created.is_null() { // 条件判断
                bail!("无法创建安全桌面屏幕 DC"); // 立即返回错误
            } // 结束代码块
            (created, false) // 执行语句
        }; // 结束代码块
        let release_screen = |dc: HDC| { // 绑定变量 release_screen
            if use_release_dc { // 条件判断
                ReleaseDC(ptr::null_mut(), dc); // 调用 ReleaseDC
            } else { // 否则分支
                DeleteDC(dc); // 调用 DeleteDC
            } // 结束代码块
        }; // 结束代码块
        let memory = CreateCompatibleDC(screen); // 绑定变量 memory
        if memory.is_null() { // 条件判断
            release_screen(screen); // 调用 release_screen
            bail!("无法创建安全桌面内存 DC"); // 立即返回错误
        } // 结束代码块
        let mut info: BITMAPINFO = zeroed(); // 声明可变变量 info
        info.bmiHeader = BITMAPINFOHEADER { // 赋值 info.bmiHeader
            biSize: size_of::<BITMAPINFOHEADER>() as u32, // 执行语句
            biWidth: rect.width as i32, // 执行语句
            biHeight: -(rect.height as i32), // 执行语句
            biPlanes: 1, // 执行语句
            biBitCount: 32, // 执行语句
            biCompression: 0, // 执行语句
            biSizeImage: rect.width * rect.height * 4, // 执行语句
            biXPelsPerMeter: 0, // 执行语句
            biYPelsPerMeter: 0, // 执行语句
            biClrUsed: 0, // 执行语句
            biClrImportant: 0, // 执行语句
        }; // 结束代码块
        let mut bits: *mut c_void = ptr::null_mut(); // 声明可变变量 bits
        let bitmap = CreateDIBSection(memory, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0); // 绑定变量 bitmap
        if bitmap.is_null() || bits.is_null() { // 条件判断
            DeleteDC(memory); // 调用 DeleteDC
            release_screen(screen); // 调用 release_screen
            bail!("无法创建安全桌面位图"); // 立即返回错误
        } // 结束代码块
        let old = SelectObject(memory, bitmap); // 绑定变量 old
        let mut copied = 0; // 声明可变变量 copied
        for attempt in 0..3 { // 遍历循环
            copied = BitBlt( // 赋值 copied
                memory, // 传入或列举 memory
                0, // 执行语句
                0, // 执行语句
                rect.width as i32, // 执行语句
                rect.height as i32, // 执行语句
                screen, // 传入或列举 screen
                rect.left, // 执行语句
                rect.top, // 执行语句
                SRCCOPY | CAPTUREBLT, // 执行语句
            ); // 执行语句
            if copied != 0 { // 条件判断
                break; // 跳出循环
            } // 结束代码块
            if attempt < 2 { // 条件判断
                thread::sleep(Duration::from_millis(20)); // 字段/参数 thread
            } // 结束代码块
        } // 结束代码块
        if copied != 0 { // 条件判断
            draw_cursor(memory, rect); // 调用 draw_cursor
        } // 结束代码块
        SelectObject(memory, old); // 调用 SelectObject
        if copied == 0 { // 条件判断
            DeleteObject(bitmap); // 调用 DeleteObject
            DeleteDC(memory); // 调用 DeleteDC
            release_screen(screen); // 调用 release_screen
            bail!("BitBlt 无法读取 Winlogon 安全桌面"); // 立即返回错误
        } // 结束代码块
        let len = rect.width as usize * rect.height as usize * 4; // 绑定变量 len
        let source = std::slice::from_raw_parts(bits as *const u8, len); // 绑定变量 source
        let mut rgba = vec![0u8; len]; // 声明可变变量 rgba
        for (source, target) in source.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) { // 遍历循环
            target[0] = source[2]; // 赋值 target[0]
            target[1] = source[1]; // 赋值 target[1]
            target[2] = source[0]; // 赋值 target[2]
            target[3] = 255; // 赋值 target[3]
        } // 结束代码块
        DeleteObject(bitmap); // 调用 DeleteObject
        DeleteDC(memory); // 调用 DeleteDC
        release_screen(screen); // 调用 release_screen
        image::RgbaImage::from_raw(rect.width, rect.height, rgba) // 字段/参数 image
            .ok_or_else(|| anyhow!("安全桌面像素尺寸无效")) // 错误处理与转换
    } // 结束代码块
} // 结束代码块

unsafe fn draw_cursor(dc: HDC, rect: ScreenRect) { // 定义函数 draw_cursor
    let mut cursor: CURSORINFO = zeroed(); // 声明可变变量 cursor
    cursor.cbSize = size_of::<CURSORINFO>() as u32; // 赋值 cursor.cbSize
    if GetCursorInfo(&mut cursor) == 0 // 条件判断
        || cursor.flags & CURSOR_SHOWING == 0 // 执行语句
        || cursor.hCursor.is_null() // 执行语句
    { // 开始代码块
        return; // 返回结果
    } // 结束代码块
    let mut info: ICONINFO = zeroed(); // 声明可变变量 info
    let (hot_x, hot_y) = if GetIconInfo(cursor.hCursor, &mut info) != 0 { // 解构绑定变量
        if !info.hbmColor.is_null() { // 条件判断
            DeleteObject(info.hbmColor); // 调用 DeleteObject
        } // 结束代码块
        if !info.hbmMask.is_null() { // 条件判断
            DeleteObject(info.hbmMask); // 调用 DeleteObject
        } // 结束代码块
        (info.xHotspot as i32, info.yHotspot as i32) // 执行语句
    } else { // 否则分支
        (0, 0) // 执行语句
    }; // 结束代码块
    DrawIconEx( // 调用 DrawIconEx
        dc, // 传入或列举 dc
        cursor.ptScreenPos.x - rect.left - hot_x, // 执行语句
        cursor.ptScreenPos.y - rect.top - hot_y, // 执行语句
        cursor.hCursor, // 执行语句
        0, // 执行语句
        0, // 执行语句
        0, // 执行语句
        ptr::null_mut(), // 字段/参数 ptr
        DI_NORMAL, // 构造或分支 DI_NORMAL
    ); // 执行语句
} // 结束代码块

fn normalize_virtual_desktop_point( // 定义函数 normalize_virtual_desktop_point
    x: i32, // 字段/参数 x
    y: i32, // 字段/参数 y
    left: i32, // 字段/参数 left
    top: i32, // 字段/参数 top
    width: i32, // 字段/参数 width
    height: i32, // 字段/参数 height
) -> (i32, i32) { // 执行语句
    let w = i64::from(width.max(1)); // 绑定变量 w
    let h = i64::from(height.max(1)); // 绑定变量 h
    let normalized_x = (((i64::from(x) - i64::from(left)) * 65_536) + (w / 2)) // 绑定变量 normalized_x
        .div_euclid(w) // 调用方法 div_euclid
        .clamp(0, 65_535) as i32; // 调用方法 clamp
    let normalized_y = (((i64::from(y) - i64::from(top)) * 65_536) + (h / 2)) // 绑定变量 normalized_y
        .div_euclid(h) // 调用方法 div_euclid
        .clamp(0, 65_535) as i32; // 调用方法 clamp
    (normalized_x, normalized_y) // 执行语句
} // 结束代码块

fn inject_pointer(x: i32, y: i32) -> Result<()> { // 定义函数 inject_pointer
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) }; // 绑定变量 left
    let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) }; // 绑定变量 top
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1); // 绑定变量 width
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1); // 绑定变量 height
    let (normalized_x, normalized_y) = // 解构绑定变量
        normalize_virtual_desktop_point(x, y, left, top, width, height); // 调用 normalize_virtual_desktop_point
    let mut input: INPUT = unsafe { zeroed() }; // 声明可变变量 input
    input.r#type = INPUT_MOUSE; // 赋值 input.r#type
    input.Anonymous.mi = windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEINPUT { // 赋值 input.Anonymous.mi
        dx: normalized_x, // 字段/参数 dx
        dy: normalized_y, // 字段/参数 dy
        mouseData: 0, // 执行语句
        dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, // 执行语句
        time: 0, // 字段/参数 time
        dwExtraInfo: 0, // 执行语句
    }; // 结束代码块
    send_input(&input, "鼠标移动") // 调用 send_input
} // 结束代码块

fn inject_button(button: MouseButton, action: MouseEventKind) -> Result<()> { // 定义函数 inject_button
    let down = matches!(action, MouseEventKind::Down); // 绑定变量 down
    let flag = match (button, down) { // 绑定变量 flag
        (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN, // 匹配分支处理
        (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP, // 匹配分支处理
        (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN, // 匹配分支处理
        (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP, // 匹配分支处理
        (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN, // 匹配分支处理
        (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP, // 匹配分支处理
    }; // 结束代码块
    let mut input: INPUT = unsafe { zeroed() }; // 声明可变变量 input
    input.r#type = INPUT_MOUSE; // 赋值 input.r#type
    input.Anonymous.mi = windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEINPUT { // 赋值 input.Anonymous.mi
        dx: 0, // 字段/参数 dx
        dy: 0, // 字段/参数 dy
        mouseData: 0, // 执行语句
        dwFlags: flag, // 执行语句
        time: 0, // 字段/参数 time
        dwExtraInfo: 0, // 执行语句
    }; // 结束代码块
    send_input(&input, "鼠标按键") // 调用 send_input
} // 结束代码块

fn inject_wheel(horizontal: i32, vertical: i32) -> Result<()> { // 定义函数 inject_wheel
    if horizontal.unsigned_abs() > 2_400 || vertical.unsigned_abs() > 2_400 { // 条件判断
        bail!("安全桌面滚轮增量超出范围"); // 立即返回错误
    } // 结束代码块
    if vertical != 0 { // 条件判断
        let mut input: INPUT = unsafe { zeroed() }; // 声明可变变量 input
        input.r#type = INPUT_MOUSE; // 赋值 input.r#type
        input.Anonymous.mi = windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEINPUT { // 赋值 input.Anonymous.mi
            dx: 0, // 字段/参数 dx
            dy: 0, // 字段/参数 dy
            mouseData: vertical as u32, // 执行语句
            dwFlags: MOUSEEVENTF_WHEEL, // 执行语句
            time: 0, // 字段/参数 time
            dwExtraInfo: 0, // 执行语句
        }; // 结束代码块
        send_input(&input, "垂直滚轮")?; // 调用 send_input
    } // 结束代码块
    if horizontal != 0 { // 条件判断
        let mut input: INPUT = unsafe { zeroed() }; // 声明可变变量 input
        input.r#type = INPUT_MOUSE; // 赋值 input.r#type
        input.Anonymous.mi = windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEINPUT { // 赋值 input.Anonymous.mi
            dx: 0, // 字段/参数 dx
            dy: 0, // 字段/参数 dy
            mouseData: horizontal as u32, // 执行语句
            dwFlags: MOUSEEVENTF_HWHEEL, // 执行语句
            time: 0, // 字段/参数 time
            dwExtraInfo: 0, // 执行语句
        }; // 结束代码块
        send_input(&input, "水平滚轮")?; // 调用 send_input
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn inject_key(event: &KeyEvent) -> Result<()> { // 定义函数 inject_key
    match event { // 模式匹配分支
        KeyEvent::Text { text } => { // 匹配分支处理
            if text.len() > 4096 { // 条件判断
                bail!("安全桌面文本输入过长"); // 立即返回错误
            } // 结束代码块
            // Win10/11 LockApp 对真实 VK_SPACE 响应比 Unicode 空格更可靠。
            if text == " " { // 条件判断
                let scan = unsafe { MapVirtualKeyW(0x20, MAPVK_VK_TO_VSC) as u16 }; // 绑定变量 scan
                send_keyboard(0x20, scan, 0, "空格")?; // 调用 send_keyboard
                send_keyboard(0x20, scan, KEYEVENTF_KEYUP, "空格")?; // 调用 send_keyboard
                return Ok(()); // 返回结果
            } // 结束代码块
            for unit in text.encode_utf16() { // 遍历循环
                send_keyboard(0, unit, KEYEVENTF_UNICODE, "Unicode 文本")?; // 调用 send_keyboard
                send_keyboard(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP, "Unicode 文本")?; // 调用 send_keyboard
            } // 结束代码块
        } // 结束代码块
        KeyEvent::Down { key } => { // 匹配分支处理
            let (vk, extended) = key_code(key)?; // 解构绑定变量
            let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16 }; // 绑定变量 scan
            send_keyboard( // 调用 send_keyboard
                vk, // 传入或列举 vk
                scan, // 传入或列举 scan
                if extended { KEYEVENTF_EXTENDEDKEY } else { 0 }, // 条件判断
                "按键", // 执行语句
            )?; // 错误向上传播
        } // 结束代码块
        KeyEvent::Up { key } => { // 匹配分支处理
            let (vk, extended) = key_code(key)?; // 解构绑定变量
            let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16 }; // 绑定变量 scan
            send_keyboard( // 调用 send_keyboard
                vk, // 传入或列举 vk
                scan, // 传入或列举 scan
                KEYEVENTF_KEYUP | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 }, // 执行语句
                "按键", // 执行语句
            )?; // 错误向上传播
        } // 结束代码块
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn send_keyboard(vk: u16, scan: u16, flags: u32, operation: &str) -> Result<()> { // 定义函数 send_keyboard
    let mut input: INPUT = unsafe { zeroed() }; // 声明可变变量 input
    input.r#type = INPUT_KEYBOARD; // 赋值 input.r#type
    input.Anonymous.ki = windows_sys::Win32::UI::Input::KeyboardAndMouse::KEYBDINPUT { // 赋值 input.Anonymous.ki
        wVk: vk, // 执行语句
        wScan: scan, // 执行语句
        dwFlags: flags, // 执行语句
        time: 0, // 字段/参数 time
        dwExtraInfo: 0, // 执行语句
    }; // 结束代码块
    send_input(&input, operation) // 调用 send_input
} // 结束代码块

fn send_input(input: &INPUT, operation: &str) -> Result<()> { // 定义函数 send_input
    let sent = unsafe { SendInput(1, input, size_of::<INPUT>() as i32) }; // 绑定变量 sent
    if sent != 1 { // 条件判断
        bail!("安全桌面{operation}注入被 Windows 拒绝: {}", unsafe { // 立即返回错误
            GetLastError() // 调用 GetLastError
        }); // 结束代码块
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn key_code(code: &str) -> Result<(u16, bool)> { // 定义函数 key_code
    let simple = match code { // 绑定变量 simple
        "ArrowDown" => Some((0x28, true)), // 匹配分支处理
        "ArrowLeft" => Some((0x25, true)), // 匹配分支处理
        "ArrowRight" => Some((0x27, true)), // 匹配分支处理
        "ArrowUp" => Some((0x26, true)), // 匹配分支处理
        "Escape" => Some((0x1B, false)), // 匹配分支处理
        "Tab" => Some((0x09, false)), // 匹配分支处理
        "Backspace" => Some((0x08, false)), // 匹配分支处理
        "Enter" => Some((0x0D, false)), // 匹配分支处理
        "NumpadEnter" => Some((0x0D, true)), // 匹配分支处理
        "Insert" => Some((0x2D, true)), // 匹配分支处理
        "Delete" => Some((0x2E, true)), // 匹配分支处理
        "Home" => Some((0x24, true)), // 匹配分支处理
        "End" => Some((0x23, true)), // 匹配分支处理
        "PageUp" => Some((0x21, true)), // 匹配分支处理
        "PageDown" => Some((0x22, true)), // 匹配分支处理
        "Space" => Some((0x20, false)), // 匹配分支处理
        "Minus" => Some((0xBD, false)), // 匹配分支处理
        "Equal" => Some((0xBB, false)), // 匹配分支处理
        "BracketLeft" => Some((0xDB, false)), // 匹配分支处理
        "BracketRight" => Some((0xDD, false)), // 匹配分支处理
        "Backslash" => Some((0xDC, false)), // 匹配分支处理
        "Semicolon" => Some((0xBA, false)), // 匹配分支处理
        "Quote" => Some((0xDE, false)), // 匹配分支处理
        "Comma" => Some((0xBC, false)), // 匹配分支处理
        "Period" => Some((0xBE, false)), // 匹配分支处理
        "Slash" => Some((0xBF, false)), // 匹配分支处理
        "Backquote" => Some((0xC0, false)), // 匹配分支处理
        "ControlLeft" => Some((0xA2, false)), // 匹配分支处理
        "ControlRight" => Some((0xA3, true)), // 匹配分支处理
        "ShiftLeft" => Some((0xA0, false)), // 匹配分支处理
        "ShiftRight" => Some((0xA1, false)), // 匹配分支处理
        "AltLeft" => Some((0xA4, false)), // 匹配分支处理
        "AltRight" => Some((0xA5, true)), // 匹配分支处理
        "MetaLeft" => Some((0x5B, true)), // 匹配分支处理
        "MetaRight" => Some((0x5C, true)), // 匹配分支处理
        "CapsLock" => Some((0x14, false)), // 匹配分支处理
        "NumLock" => Some((0x90, true)), // 匹配分支处理
        "ScrollLock" => Some((0x91, false)), // 匹配分支处理
        "PrintScreen" => Some((0x2C, true)), // 匹配分支处理
        "Pause" => Some((0x13, false)), // 匹配分支处理
        "ContextMenu" => Some((0x5D, true)), // 匹配分支处理
        "NumpadAdd" => Some((0x6B, false)), // 匹配分支处理
        "NumpadSubtract" => Some((0x6D, false)), // 匹配分支处理
        "NumpadMultiply" => Some((0x6A, false)), // 匹配分支处理
        "NumpadDivide" => Some((0x6F, true)), // 匹配分支处理
        "NumpadDecimal" => Some((0x6E, false)), // 匹配分支处理
        _ => None, // 匹配分支处理
    }; // 结束代码块
    if let Some(value) = simple { // 模式匹配条件分支
        return Ok(value); // 返回结果
    } // 结束代码块
    if let Some(letter) = code.strip_prefix("Key") { // 模式匹配条件分支
        let bytes = letter.as_bytes(); // 绑定变量 bytes
        if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() { // 条件判断
            return Ok((bytes[0].to_ascii_uppercase() as u16, false)); // 返回结果
        } // 结束代码块
    } // 结束代码块
    if let Some(digit) = code.strip_prefix("Digit") { // 模式匹配条件分支
        let bytes = digit.as_bytes(); // 绑定变量 bytes
        if bytes.len() == 1 && bytes[0].is_ascii_digit() { // 条件判断
            return Ok((bytes[0] as u16, false)); // 返回结果
        } // 结束代码块
    } // 结束代码块
    if let Some(digit) = code.strip_prefix("Numpad") { // 模式匹配条件分支
        if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() { // 条件判断
            return Ok((0x60 + u16::from(digit.as_bytes()[0] - b'0'), false)); // 返回结果
        } // 结束代码块
    } // 结束代码块
    if let Some(number) = code.strip_prefix('F') { // 模式匹配条件分支
        if let Ok(number) = number.parse::<u8>() { // 模式匹配条件分支
            if (1..=24).contains(&number) { // 条件判断
                return Ok((0x70 + u16::from(number - 1), false)); // 返回结果
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    if let Some(hex) = code.strip_prefix("Virtual") { // 模式匹配条件分支
        let value = u16::from_str_radix(hex, 16).map_err(|_| anyhow!("无效虚拟键码"))?; // 绑定变量 value
        if value == 0 || value > 0xFF { // 条件判断
            bail!("虚拟键码超出范围"); // 立即返回错误
        } // 结束代码块
        return Ok((value, false)); // 返回结果
    } // 结束代码块
    bail!("未知按键 {code}") // 立即返回错误
} // 结束代码块

fn attach_to_input_desktop() -> Result<String> { // 定义函数 attach_to_input_desktop
    unsafe { // 不安全代码块
        let desktop = OpenInputDesktop(0, 0, GENERIC_ALL); // 绑定变量 desktop
        if desktop.is_null() { // 条件判断
            bail!("OpenInputDesktop 失败: {}", GetLastError()); // 立即返回错误
        } // 结束代码块
        let name = desktop_name(desktop)?; // 绑定变量 name
        if SetThreadDesktop(desktop) == 0 { // 条件判断
            let error = GetLastError(); // 绑定变量 error
            CloseDesktop(desktop); // 调用 CloseDesktop
            bail!("SetThreadDesktop 失败: {error}"); // 立即返回错误
        } // 结束代码块
        CloseDesktop(desktop); // 调用 CloseDesktop
        Ok(name) // 返回成功结果
    } // 结束代码块
} // 结束代码块

/// 当输入桌面发生变化（Default 上的 LockApp <-> Winlogon 上的 LogonUI）时重新附加调用线程。
/// 若发生切换则返回新的桌面名称。
fn sync_input_desktop() -> Result<Option<String>> { // 定义函数 sync_input_desktop
    unsafe { // 不安全代码块
        let desktop = OpenInputDesktop(0, 0, GENERIC_ALL); // 绑定变量 desktop
        if desktop.is_null() { // 条件判断
            bail!("OpenInputDesktop 失败: {}", GetLastError()); // 立即返回错误
        } // 结束代码块
        let input_name = match desktop_name(desktop) { // 绑定变量 input_name
            Ok(name) => name, // 返回成功结果
            Err(error) => { // 返回错误结果
                CloseDesktop(desktop); // 调用 CloseDesktop
                return Err(error); // 返回结果
            } // 结束代码块
        }; // 结束代码块
        let current = desktop_short_name().unwrap_or_default(); // 绑定变量 current
        if current.eq_ignore_ascii_case(&input_name) { // 条件判断
            CloseDesktop(desktop); // 调用 CloseDesktop
            return Ok(None); // 返回结果
        } // 结束代码块
        if SetThreadDesktop(desktop) == 0 { // 条件判断
            let error = GetLastError(); // 绑定变量 error
            CloseDesktop(desktop); // 调用 CloseDesktop
            bail!("SetThreadDesktop 失败: {error}"); // 立即返回错误
        } // 结束代码块
        Ok(Some(input_name)) // 保持句柄打开：它现在是当前线程桌面
    } // 结束代码块
} // 结束代码块

fn desktop_short_name() -> Result<String> { // 定义函数 desktop_short_name
    unsafe { // 不安全代码块
        // 采集线程本身已在 Winlogon 桌面上。直接查询该线程自己的桌面，
        // 避免每帧重复打开并关闭输入桌面句柄，减少句柄泄漏并防止与桌面切换竞态。
        let desktop = GetThreadDesktop(GetCurrentThreadId()); // 绑定变量 desktop
        if desktop.is_null() { // 条件判断
            bail!("GetThreadDesktop 失败: {}", GetLastError()); // 立即返回错误
        } // 结束代码块
        desktop_name(desktop) // 调用 desktop_name
    } // 结束代码块
} // 结束代码块

unsafe fn desktop_name(desktop: HDESK) -> Result<String> { // 定义函数 desktop_name
    let mut needed = 0u32; // 声明可变变量 needed
    GetUserObjectInformationW(desktop, UOI_NAME, ptr::null_mut(), 0, &mut needed); // 调用 GetUserObjectInformationW
    if needed == 0 { // 条件判断
        bail!("读取输入桌面名称长度失败: {}", GetLastError()); // 立即返回错误
    } // 结束代码块
    let mut buffer = vec![0u16; (needed as usize).div_ceil(2)]; // 声明可变变量 buffer
    if GetUserObjectInformationW( // 条件判断
        desktop, // 传入或列举 desktop
        UOI_NAME, // 构造或分支 UOI_NAME
        buffer.as_mut_ptr().cast(), // 执行语句
        needed, // 传入或列举 needed
        &mut needed, // 执行语句
    ) == 0 // 执行语句
    { // 开始代码块
        bail!("读取输入桌面名称失败: {}", GetLastError()); // 立即返回错误
    } // 结束代码块
    let len = buffer // 绑定变量 len
        .iter() // 调用方法 iter
        .position(|value| *value == 0) // 调用方法 position
        .unwrap_or(buffer.len()); // 调用方法 unwrap_or
    Ok(String::from_utf16_lossy(&buffer[..len])) // 返回成功结果
} // 结束代码块

fn open_pipe(name: &str, timeout: Duration) -> Result<File> { // 定义函数 open_pipe
    open_pipe_access( // 调用 open_pipe_access
        name, // 传入或列举 name
        timeout, // 传入或列举 timeout
        windows_sys::Win32::Foundation::GENERIC_READ // 字段/参数 windows_sys
            | windows_sys::Win32::Foundation::GENERIC_WRITE, // 执行语句
    ) // 结束代码块
} // 结束代码块

fn open_pipe_write(name: &str, timeout: Duration) -> Result<File> { // 定义函数 open_pipe_write
    open_pipe_access(name, timeout, windows_sys::Win32::Foundation::GENERIC_WRITE) // 调用 open_pipe_access
} // 结束代码块

fn open_pipe_access(name: &str, timeout: Duration, access: u32) -> Result<File> { // 定义函数 open_pipe_access
    let name = wide(name); // 绑定变量 name
    let deadline = Instant::now() + timeout; // 绑定变量 deadline
    loop { // 持续循环
        let handle = unsafe { // 绑定变量 handle
            CreateFileW( // 调用 CreateFileW
                name.as_ptr(), // 执行语句
                access, // 传入或列举 access
                0, // 执行语句
                ptr::null(), // 字段/参数 ptr
                OPEN_EXISTING, // 构造或分支 OPEN_EXISTING
                0, // 执行语句
                ptr::null_mut(), // 字段/参数 ptr
            ) // 结束代码块
        }; // 结束代码块
        if handle != INVALID_HANDLE_VALUE { // 条件判断
            return Ok(unsafe { File::from_raw_handle(handle as RawHandle) }); // 返回结果
        } // 结束代码块
        let error = unsafe { GetLastError() }; // 绑定变量 error
        if !matches!( // 条件判断
            error, // 传入或列举 error
            ERROR_FILE_NOT_FOUND | ERROR_PIPE_BUSY | ERROR_NO_DATA // 执行语句
        ) || Instant::now() >= deadline // 执行语句
        { // 开始代码块
            bail!("打开命名管道失败: {error}"); // 立即返回错误
        } // 结束代码块
        unsafe { // 不安全代码块
            WaitNamedPipeW(name.as_ptr(), 200); // 调用 WaitNamedPipeW
        } // 结束代码块
        thread::sleep(Duration::from_millis(50)); // 字段/参数 thread
    } // 结束代码块
} // 结束代码块

fn wait_for_client(pipe: HANDLE, timeout: Duration) -> bool { // 定义函数 wait_for_client
    // 助手管道以同步模式打开；在此类句柄上带 OVERLAPPED 调用 ConnectNamedPipe
    // 会忽略事件并可能永久阻塞。因此把阻塞连接放到工作线程执行，并在超时后关闭管道实例；
    // 助手进程随后会立即退出，故仍阻塞的工作线程不会越过本进程生命周期泄漏。
    let (tx, rx) = std::sync::mpsc::channel(); // 解构绑定变量
    let handle = pipe as usize; // 绑定变量 handle
    thread::spawn(move || { // 字段/参数 thread
        let _ = tx.send(connect_client_blocking(handle as HANDLE)); // 绑定变量 _
    }); // 结束代码块
    match rx.recv_timeout(timeout) { // 模式匹配分支
        Ok(true) => true, // 返回成功结果
        Ok(false) => { // 返回成功结果
            unsafe { // 不安全代码块
                CloseHandle(pipe); // 调用 CloseHandle
            } // 结束代码块
            false // 布尔常量值
        } // 结束代码块
        Err(_) => { // 返回错误结果
            unsafe { // 不安全代码块
                CloseHandle(pipe); // 调用 CloseHandle
            } // 结束代码块
            false // 布尔常量值
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn connect_client_blocking(pipe: HANDLE) -> bool { // 定义函数 connect_client_blocking
    unsafe { // 不安全代码块
        let connected = ConnectNamedPipe(pipe, ptr::null_mut()); // 绑定变量 connected
        let error = GetLastError(); // 绑定变量 error
        connected != 0 || error == ERROR_PIPE_CONNECTED // 执行语句
    } // 结束代码块
} // 结束代码块

fn read_message<T: DeserializeOwned>(reader: &mut File) -> Result<T> { // 定义函数 read_message
    let mut length = [0u8; 4]; // 声明可变变量 length
    reader // 执行语句
        .read_exact(&mut length) // 调用方法 read_exact
        .context("读取 IPC 长度失败")?; // 错误处理与转换
    let length = u32::from_le_bytes(length) as usize; // 绑定变量 length
    if length == 0 || length > MAX_IPC_MESSAGE { // 条件判断
        bail!("IPC 消息长度无效: {length}"); // 立即返回错误
    } // 结束代码块
    let mut data = vec![0u8; length]; // 声明可变变量 data
    reader.read_exact(&mut data).context("读取 IPC 消息失败")?; // 错误向上传播
    bincode::deserialize(&data).context("解析 IPC 消息失败") // 字段/参数 bincode
} // 结束代码块

fn read_message_timeout<T: DeserializeOwned>(reader: &mut File, timeout: Duration) -> Result<T> { // 定义函数 read_message_timeout
    let deadline = Instant::now() + timeout; // 绑定变量 deadline
    let mut length = [0u8; 4]; // 声明可变变量 length
    read_exact_until(reader, &mut length, deadline).context("读取 IPC 长度超时")?; // 调用 read_exact_until
    let length = u32::from_le_bytes(length) as usize; // 绑定变量 length
    if length == 0 || length > MAX_IPC_MESSAGE { // 条件判断
        bail!("IPC 消息长度无效: {length}"); // 立即返回错误
    } // 结束代码块
    let mut data = vec![0u8; length]; // 声明可变变量 data
    read_exact_until(reader, &mut data, deadline).context("读取 IPC 消息超时")?; // 调用 read_exact_until
    bincode::deserialize(&data).context("解析 IPC 消息失败") // 字段/参数 bincode
} // 结束代码块

/// 等待一条助手请求，直到服务关闭或管道断开。
/// 返回 `None` 表示通知助手退出。
fn read_message_while_active<T: DeserializeOwned>( // 定义函数 read_message_while_active
    reader: &mut File, // 字段/参数 reader
    service_down: &AtomicBool, // 字段/参数 service_down
) -> Result<Option<T>> { // 执行语句
    loop { // 持续循环
        if service_down.load(Ordering::Acquire) { // 条件判断
            return Ok(None); // 返回结果
        } // 结束代码块
        if pipe_available(reader)? == 0 { // 条件判断
            thread::sleep(Duration::from_millis(5)); // 字段/参数 thread
            continue; // 跳过本轮继续循环
        } // 结束代码块
        return read_message_timeout(reader, HELPER_MESSAGE_TIMEOUT).map(Some); // 返回结果
    } // 结束代码块
} // 结束代码块

fn read_exact_until(reader: &mut File, buffer: &mut [u8], deadline: Instant) -> Result<()> { // 定义函数 read_exact_until
    let mut offset = 0; // 声明可变变量 offset
    while offset < buffer.len() { // 条件循环
        if Instant::now() >= deadline { // 条件判断
            bail!("命名管道读取超时"); // 立即返回错误
        } // 结束代码块
        let available = pipe_available(reader)?; // 绑定变量 available
        if available == 0 { // 条件判断
            thread::sleep(Duration::from_millis(5)); // 字段/参数 thread
            continue; // 跳过本轮继续循环
        } // 结束代码块
        let take = (buffer.len() - offset).min(available as usize); // 绑定变量 take
        reader.read_exact(&mut buffer[offset..offset + take])?; // 错误向上传播
        offset += take; // 执行语句
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn pipe_available(pipe: &File) -> Result<u32> { // 定义函数 pipe_available
    let mut available = 0u32; // 声明可变变量 available
    let ok = unsafe { // 绑定变量 ok
        PeekNamedPipe( // 调用 PeekNamedPipe
            std::os::windows::io::AsRawHandle::as_raw_handle(pipe) as HANDLE, // 字段/参数 std
            ptr::null_mut(), // 字段/参数 ptr
            0, // 执行语句
            ptr::null_mut(), // 字段/参数 ptr
            &mut available, // 执行语句
            ptr::null_mut(), // 字段/参数 ptr
        ) // 结束代码块
    }; // 结束代码块
    if ok == 0 { // 条件判断
        return Err(std::io::Error::last_os_error()).context("读取命名管道可用字节失败"); // 返回结果
    } // 结束代码块
    Ok(available) // 返回成功结果
} // 结束代码块

fn write_message<T: Serialize>(writer: &mut File, message: &T) -> Result<()> { // 定义函数 write_message
    let data = bincode::serialize(message).context("序列化 IPC 消息失败")?; // 绑定变量 data
    if data.is_empty() || data.len() > MAX_IPC_MESSAGE { // 条件判断
        bail!("IPC 消息过大"); // 立即返回错误
    } // 结束代码块
    writer.write_all(&(data.len() as u32).to_le_bytes())?; // 错误向上传播
    writer.write_all(&data)?; // 错误向上传播
    writer.flush()?; // 错误向上传播
    Ok(()) // 返回成功结果
} // 结束代码块

struct SecurityDescriptor(PSECURITY_DESCRIPTOR); // 定义结构体 SecurityDescriptor

impl SecurityDescriptor { // 实现方法或特征
    fn from_sddl(sddl: &str) -> Result<Self> { // 定义函数 from_sddl
        let mut wide = wide(sddl); // 声明可变变量 wide
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut(); // 声明可变变量 descriptor
        let ok = unsafe { // 绑定变量 ok
            ConvertStringSecurityDescriptorToSecurityDescriptorW( // 调用 ConvertStringSecurityDescriptorToSecurityDescriptorW
                wide.as_mut_ptr(), // 执行语句
                1, // 执行语句
                &mut descriptor, // 执行语句
                ptr::null_mut(), // 字段/参数 ptr
            ) // 结束代码块
        }; // 结束代码块
        if ok == 0 || descriptor.is_null() { // 条件判断
            bail!("创建安全描述符失败: {}", unsafe { GetLastError() }); // 立即返回错误
        } // 结束代码块
        Ok(Self(descriptor)) // 返回成功结果
    } // 结束代码块
} // 结束代码块

impl Drop for SecurityDescriptor { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        if !self.0.is_null() { // 条件判断
            unsafe { // 不安全代码块
                LocalFree(self.0); // 调用 LocalFree
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn read_install_token() -> Result<String> { // 定义函数 read_install_token
    let token = std::fs::read_to_string(token_path()).context("读取安全桌面 token 失败")?; // 绑定变量 token
    let token = token.trim().to_string(); // 绑定变量 token
    if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) { // 条件判断
        bail!("安全桌面 token 格式无效"); // 立即返回错误
    } // 结束代码块
    Ok(token) // 返回成功结果
} // 结束代码块

fn write_install_token(extra_user_sid: Option<&str>) -> Result<()> { // 定义函数 write_install_token
    let token = if let Ok(token) = read_install_token() { // 绑定变量 token
        token // 执行语句
    } else { // 否则分支
        random_token() // 调用 random_token
    }; // 结束代码块
    std::fs::write(token_path(), token.as_bytes()).context("写入安全桌面 token 失败")?; // 字段/参数 std
    restrict_file_to_users(&token_path(), extra_user_sid)?; // 调用 restrict_file_to_users
    Ok(()) // 返回成功结果
} // 结束代码块

fn write_version_marker(binary_hash: &str) -> Result<()> { // 定义函数 write_version_marker
    std::fs::write(version_path(), expected_version_marker(binary_hash)) // 字段/参数 std
        .context("写入安全桌面服务版本失败")?; // 错误处理与转换
    Ok(()) // 返回成功结果
} // 结束代码块

fn restrict_file_to_users(path: &Path, extra_user_sid: Option<&str>) -> Result<()> { // 定义函数 restrict_file_to_users
    let sid = current_user_sid()?; // 绑定变量 sid
    let mut sddl = format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{sid})"); // 声明可变变量 sddl
    if let Some(extra) = extra_user_sid.filter(|extra| valid_sid(extra) && *extra != sid.as_str()) { // 模式匹配条件分支
        sddl.push_str(&format!("(A;;FA;;;{extra})")); // 执行语句
    } // 结束代码块
    let descriptor = SecurityDescriptor::from_sddl(&sddl)?; // 绑定变量 descriptor
    let mut path = wide(path.as_os_str()); // 声明可变变量 path
    let ok = unsafe { // 绑定变量 ok
        SetFileSecurityW( // 调用 SetFileSecurityW
            path.as_mut_ptr(), // 执行语句
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, // 执行语句
            descriptor.0, // 执行语句
        ) // 结束代码块
    }; // 结束代码块
    if ok == 0 { // 条件判断
        bail!("设置安全桌面 token 文件权限失败: {}", unsafe { // 立即返回错误
            GetLastError() // 调用 GetLastError
        }); // 结束代码块
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

pub(crate) fn valid_sid(sid: &str) -> bool { // 定义公开函数 valid_sid
    if sid.len() > 184 { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    let mut parts = sid.split('-'); // 声明可变变量 parts
    if parts.next() != Some("S") || parts.next() != Some("1") { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    let mut sub_authorities = 0usize; // 声明可变变量 sub_authorities
    for part in parts { // 遍历循环
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) { // 条件判断
            return false; // 返回结果
        } // 结束代码块
        sub_authorities += 1; // 执行语句
    } // 结束代码块
    sub_authorities > 0 // 执行语句
} // 结束代码块

pub(crate) fn current_user_sid() -> Result<String> { // 定义公开函数 current_user_sid
    unsafe { // 不安全代码块
        let mut token: HANDLE = ptr::null_mut(); // 声明可变变量 token
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { // 条件判断
            bail!("打开当前用户令牌失败: {}", GetLastError()); // 立即返回错误
        } // 结束代码块
        let mut needed = 0u32; // 声明可变变量 needed
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed); // 调用 GetTokenInformation
        if needed == 0 { // 条件判断
            CloseHandle(token); // 调用 CloseHandle
            bail!("读取用户 SID 长度失败: {}", GetLastError()); // 立即返回错误
        } // 结束代码块
        let mut buffer = vec![0u8; needed as usize]; // 声明可变变量 buffer
        let ok = GetTokenInformation( // 绑定变量 ok
            token, // 传入或列举 token
            TokenUser, // 构造或分支 TokenUser
            buffer.as_mut_ptr().cast(), // 执行语句
            needed, // 传入或列举 needed
            &mut needed, // 执行语句
        ); // 执行语句
        CloseHandle(token); // 调用 CloseHandle
        if ok == 0 { // 条件判断
            bail!("读取用户 SID 失败: {}", GetLastError()); // 立即返回错误
        } // 结束代码块
        let user = ptr::read_unaligned(buffer.as_ptr().cast::<TOKEN_USER>()); // 绑定变量 user
        let mut string_sid = ptr::null_mut(); // 声明可变变量 string_sid
        if ConvertSidToStringSidW(user.User.Sid, &mut string_sid) == 0 { // 条件判断
            bail!("转换用户 SID 失败: {}", GetLastError()); // 立即返回错误
        } // 结束代码块
        let length = wcs_len(string_sid); // 绑定变量 length
        let result = String::from_utf16_lossy(std::slice::from_raw_parts(string_sid, length)); // 绑定变量 result
        LocalFree(string_sid.cast()); // 调用 LocalFree
        Ok(result) // 返回成功结果
    } // 结束代码块
} // 结束代码块

fn random_token() -> String { // 定义函数 random_token
    format!( // 格式化字符串
        "{:032x}{:032x}", // 执行语句
        rand::random::<u128>(), // 字段/参数 rand
        rand::random::<u128>() // 字段/参数 rand
    ) // 结束代码块
} // 结束代码块

fn constant_time_equal(left: &[u8], right: &[u8]) -> bool { // 定义函数 constant_time_equal
    if left.len() != right.len() { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    let mut different = 0u8; // 声明可变变量 different
    for (left, right) in left.iter().zip(right) { // 遍历循环
        different |= left ^ right; // 执行语句
    } // 结束代码块
    different == 0 // 执行语句
} // 结束代码块

fn service_executable_path() -> PathBuf { // 定义函数 service_executable_path
    install_dir().join("aurora-secure-service.exe") // 调用 install_dir
} // 结束代码块

fn install_dir() -> PathBuf { // 定义函数 install_dir
    std::env::var_os("ProgramFiles") // 字段/参数 std
        .map(PathBuf::from) // 映射转换值
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files")) // 调用方法 unwrap_or_else
        .join("Aurora Desk") // 调用方法 join
} // 结束代码块

fn data_dir() -> PathBuf { // 定义函数 data_dir
    std::env::var_os("ProgramData") // 字段/参数 std
        .map(PathBuf::from) // 映射转换值
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData")) // 调用方法 unwrap_or_else
        .join("Aurora Desk") // 调用方法 join
} // 结束代码块

fn token_path() -> PathBuf { // 定义函数 token_path
    data_dir().join("secure-ipc.token") // 调用 data_dir
} // 结束代码块

fn version_path() -> PathBuf { // 定义函数 version_path
    data_dir().join("secure-service.version") // 调用 data_dir
} // 结束代码块

fn log_path() -> PathBuf { // 定义函数 log_path
    data_dir().join("secure-service.log") // 调用 data_dir
} // 结束代码块

fn log_service(message: &str) { // 定义函数 log_service
    let _ = std::fs::create_dir_all(data_dir()); // 绑定变量 _
    if let Ok(mut file) = OpenOptions::new() // 模式匹配条件分支
        .create(true) // 调用方法 create
        .append(true) // 调用方法 append
        .open(log_path()) // 调用方法 open
    { // 开始代码块
        let _ = writeln!( // 绑定变量 _
            file, // 传入或列举 file
            "[{}] {}", // 执行语句
            SystemTime::now() // 执行语句
                .duration_since(UNIX_EPOCH) // 调用方法 duration_since
                .map(|time| time.as_secs()) // 映射转换值
                .unwrap_or(0), // 调用方法 unwrap_or
            message // 执行语句
        ); // 执行语句
    } // 结束代码块
} // 结束代码块

fn wide<T: AsRef<std::ffi::OsStr>>(value: T) -> Vec<u16> { // 定义函数 wide
    value // 执行语句
        .as_ref() // 调用方法 as_ref
        .encode_wide() // 调用方法 encode_wide
        .chain(std::iter::once(0)) // 调用方法 chain
        .collect() // 收集为集合
} // 结束代码块

unsafe fn wcs_len(mut value: windows_sys::core::PCWSTR) -> usize { // 定义函数 wcs_len
    let mut length = 0; // 声明可变变量 length
    while !value.is_null() && *value != 0 { // 条件循环
        length += 1; // 执行语句
        value = value.add(1); // 赋值 value
    } // 结束代码块
    length // 执行语句
} // 结束代码块

fn now_ms() -> u64 { // 定义函数 now_ms
    SystemTime::now() // 执行语句
        .duration_since(UNIX_EPOCH) // 调用方法 duration_since
        .map(|time| time.as_millis().min(u128::from(u64::MAX)) as u64) // 映射转换值
        .unwrap_or(0) // 调用方法 unwrap_or
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn key_code_maps_letters_digits_and_symbols() { // 定义函数 key_code_maps_letters_digits_and_symbols
        assert_eq!(key_code("KeyA").unwrap(), (0x41, false)); // 断言校验结果
        assert_eq!(key_code("KeyZ").unwrap(), (0x5A, false)); // 断言校验结果
        assert_eq!(key_code("Digit0").unwrap(), (0x30, false)); // 断言校验结果
        assert_eq!(key_code("Digit9").unwrap(), (0x39, false)); // 断言校验结果
        assert_eq!(key_code("Minus").unwrap(), (0xBD, false)); // 断言校验结果
        assert_eq!(key_code("Equal").unwrap(), (0xBB, false)); // 断言校验结果
        assert_eq!(key_code("Backslash").unwrap(), (0xDC, false)); // 断言校验结果
        assert_eq!(key_code("Semicolon").unwrap(), (0xBA, false)); // 断言校验结果
        assert_eq!(key_code("Quote").unwrap(), (0xDE, false)); // 断言校验结果
        assert_eq!(key_code("Comma").unwrap(), (0xBC, false)); // 断言校验结果
        assert_eq!(key_code("Period").unwrap(), (0xBE, false)); // 断言校验结果
        assert_eq!(key_code("Slash").unwrap(), (0xBF, false)); // 断言校验结果
        assert_eq!(key_code("Backquote").unwrap(), (0xC0, false)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn key_code_maps_extended_and_numpad_keys() { // 定义函数 key_code_maps_extended_and_numpad_keys
        assert_eq!(key_code("ArrowLeft").unwrap(), (0x25, true)); // 断言校验结果
        assert_eq!(key_code("Delete").unwrap(), (0x2E, true)); // 断言校验结果
        assert_eq!(key_code("ControlRight").unwrap(), (0xA3, true)); // 断言校验结果
        assert_eq!(key_code("NumpadEnter").unwrap(), (0x0D, true)); // 断言校验结果
        assert_eq!(key_code("Numpad5").unwrap(), (0x65, false)); // 断言校验结果
        assert_eq!(key_code("Numpad0").unwrap(), (0x60, false)); // 断言校验结果
        assert_eq!(key_code("F1").unwrap(), (0x70, false)); // 断言校验结果
        assert_eq!(key_code("F24").unwrap(), (0x87, false)); // 断言校验结果
        assert_eq!(key_code("Virtual1B").unwrap(), (0x1B, false)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn key_code_rejects_malformed_names() { // 定义函数 key_code_rejects_malformed_names
        for name in [ // 遍历循环
            "", // 执行语句
            "Key", // 执行语句
            "KeyAB", // 执行语句
            "Digit", // 执行语句
            "DigitA", // 执行语句
            "F0", // 执行语句
            "F25", // 执行语句
            "Virtual0", // 执行语句
            "Virtual100", // 执行语句
            "Unknown", // 执行语句
        ] { // 执行语句
            assert!(key_code(name).is_err(), "{name} should be rejected"); // 断言校验结果
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn token_comparison_is_exact_and_length_safe() { // 定义函数 token_comparison_is_exact_and_length_safe
        assert!(constant_time_equal(b"abc", b"abc")); // 断言校验结果
        assert!(!constant_time_equal(b"abc", b"abd")); // 断言校验结果
        assert!(!constant_time_equal(b"abc", b"ab")); // 断言校验结果
        assert!(!constant_time_equal(b"", b"a")); // 断言校验结果
        assert!(constant_time_equal(b"", b"")); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn sid_validation_accepts_only_local_sid_shapes() { // 定义函数 sid_validation_accepts_only_local_sid_shapes
        assert!(valid_sid("S-1-5-21-1004336348-1177238915-682003330-1001")); // 断言校验结果
        assert!(!valid_sid("S-2-5-21-1")); // 断言校验结果
        assert!(!valid_sid("S-1-5-21-1;D:(A;;GA;;;WD)")); // 断言校验结果
        assert!(!valid_sid("user")); // 断言校验结果
        assert!(!valid_sid(&"S-1-5-21-".repeat(30))); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn service_binary_match_handles_quotes_and_case() { // 定义函数 service_binary_match_handles_quotes_and_case
        let expected = Path::new(r"C:\Program Files\Aurora Desk\aurora-secure-service.exe"); // 绑定变量 expected
        assert!(service_binary_matches( // 断言校验结果
            r#""C:\Program Files\Aurora Desk\aurora-secure-service.exe" --secure-service"#, // 执行语句
            expected // 执行语句
        )); // 执行语句
        assert!(service_binary_matches( // 断言校验结果
            r#"c:\program files\aurora desk\AURORA-SECURE-SERVICE.EXE --secure-service"#, // 执行语句
            expected // 执行语句
        )); // 执行语句
        assert!(service_binary_matches( // 断言校验结果
            r#""c:\program files\aurora desk\AURORA-SECURE-SERVICE.EXE" --secure-service"#, // 执行语句
            expected // 执行语句
        )); // 执行语句
        // 旧版未带 --secure-service 参数的已安装服务需被识别为过期并自动升级。
        assert!(!service_binary_matches( // 断言校验结果
            r#""C:\Program Files\Aurora Desk\aurora-secure-service.exe""#, // 执行语句
            expected // 执行语句
        )); // 执行语句
        assert!(!service_binary_matches( // 断言校验结果
            r#""C:\Temp\aurora-secure-service.exe" --secure-service"#, // 执行语句
            expected // 执行语句
        )); // 执行语句
        assert!(!service_binary_matches( // 断言校验结果
            r#""C:\Program Files\Aurora Desk\aurora-secure-service.exe" --secure-service --extra"#, // 执行语句
            expected // 执行语句
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn version_marker_binds_protocol_version_and_binary_hash() { // 定义函数 version_marker_binds_protocol_version_and_binary_hash
        let marker = expected_version_marker("abc123"); // 绑定变量 marker
        assert!(marker.starts_with(&format!("{SECURE_PROTOCOL_VERSION};"))); // 断言校验结果
        assert_eq!(SECURE_PROTOCOL_VERSION, 3); // 断言校验结果
        assert!(marker.contains(env!("CARGO_PKG_VERSION"))); // 断言校验结果
        assert!(marker.ends_with(";abc123")); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn parse_helper_args_reads_dual_pipes() { // 定义函数 parse_helper_args_reads_dual_pipes
        let args = vec![ // 绑定变量 args
            "--pipe".into(), // 执行语句
            r"\\.\pipe\frames".into(), // 执行语句
            "--input-pipe".into(), // 执行语句
            r"\\.\pipe\input".into(), // 执行语句
            "--token".into(), // 执行语句
            "deadbeef".into(), // 执行语句
            "--parent".into(), // 执行语句
            "4242".into(), // 执行语句
        ]; // 执行语句
        let (frames, input, token, parent) = parse_helper_args(&args).unwrap(); // 解构绑定变量
        assert_eq!(frames, r"\\.\pipe\frames"); // 断言校验结果
        assert_eq!(input, r"\\.\pipe\input"); // 断言校验结果
        assert_eq!(token, "deadbeef"); // 断言校验结果
        assert_eq!(parent, 4242); // 断言校验结果

        let missing_input = vec![ // 绑定变量 missing_input
            "--pipe".into(), // 执行语句
            r"\\.\pipe\frames".into(), // 执行语句
            "--token".into(), // 执行语句
            "deadbeef".into(), // 执行语句
            "--parent".into(), // 执行语句
            "4242".into(), // 执行语句
        ]; // 执行语句
        assert!(parse_helper_args(&missing_input).is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn virtual_desktop_normalization_handles_4k_and_negative_offsets() { // 定义函数 virtual_desktop_normalization_handles_4k_and_negative_offsets
        assert_eq!( // 断言校验结果
            normalize_virtual_desktop_point(0, 0, 0, 0, 3840, 2160), // 调用 normalize_virtual_desktop_point
            (0, 0) // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            normalize_virtual_desktop_point(3839, 2159, 0, 0, 3840, 2160), // 调用 normalize_virtual_desktop_point
            (65_519, 65_506) // 执行语句
        ); // 执行语句
        // 副屏负偏移：(-1920, 0) 左侧边缘映射到 0，(1919, 1079) 右下角接近 65535。
        let (left_x, left_y) = normalize_virtual_desktop_point(-1920, 0, -1920, 0, 3840, 1080); // 解构绑定变量
        let (right_x, right_y) = normalize_virtual_desktop_point(1919, 1079, -1920, 0, 3840, 1080); // 解构绑定变量
        assert_eq!((left_x, left_y), (0, 0)); // 断言校验结果
        assert!(right_x > 65_500 && right_y > 65_470); // 断言校验结果
        // 越界坐标会被钳制到 [0, 65535]。
        assert_eq!( // 断言校验结果
            normalize_virtual_desktop_point(-5000, 9999, 0, 0, 1920, 1080), // 调用 normalize_virtual_desktop_point
            (0, 65_535) // 执行语句
        ); // 执行语句
    } // 结束代码块
} // 结束代码块
