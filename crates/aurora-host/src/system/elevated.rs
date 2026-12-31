//! Windows UAC 提权与输入助手子进程调度（对应 Java 工程中的 `infrastructure.system` 层）。
//!
//! 仅限 Windows 的管理员窗口输入注入提权桥接。
//!
//! 任务管理器等以管理员权限运行的窗口受 UIPI 保护：普通权限进程注入的
//! 键鼠事件会被丢弃。本模块在被控端以普通权限运行时，在程序启动阶段
//! 通过 UAC 拉起一个隐藏的提权子进程，并把远程输入事件经 127.0.0.1
//! 回环转发给它，由子进程执行 `SendInput` / `SetCursorPos`，从而恢复对
//! 管理员窗口的控制。运行期间不会再请求 UAC。UAC 安全桌面与锁屏界面
//! 不在本文范围内。

use anyhow::{bail, Context, Result}; // 引入模块 anyhow::
use aurora_proto::proto::{KeyEvent, MouseButton, MouseEventKind}; // 引入模块 aurora_proto::proto::
use parking_lot::Mutex; // 引入模块 parking_lot::Mutex
use serde::{Deserialize, Serialize}; // 引入模块 serde::
use std::{ // 引入模块 std::
    io::{BufRead, BufReader, Write}, // 字段/参数 io
    net::{Shutdown, TcpListener, TcpStream}, // 字段/参数 net
    os::windows::ffi::OsStrExt, // 字段/参数 os
    sync::{ // 字段/参数 sync
        atomic::{AtomicBool, Ordering}, // 字段/参数 atomic
        mpsc, Arc, OnceLock, // 执行语句
    }, // 结束代码块
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

const UAC_CONSENT_TIMEOUT: Duration = Duration::from_secs(120); // 定义常量 UAC_CONSENT_TIMEOUT
const ELEVATION_ATTEMPTED_ENV: &str = "AURORA_ELEVATION_ATTEMPTED"; // 定义常量 ELEVATION_ATTEMPTED_ENV

/// 确保当前 Windows 进程以提权后的管理员令牌运行。
/// 若尚未提权，则保留原始命令行参数通过 UAC `runas` 重新启动：
/// 提权子进程启动成功后退出码为 `0`，用户拒绝/取消 UAC 时立即以 `1` 退出。
pub fn ensure_elevated_or_exit() { // 定义公开函数 ensure_elevated_or_exit
    if crate::system::platform::is_elevated() { // 条件判断
        return; // 返回结果
    } // 结束代码块
    if std::env::var_os(ELEVATION_ATTEMPTED_ENV).is_some_and(|value| value == "1") { // 条件判断
        std::process::exit(1); // 字段/参数 std
    } // 结束代码块
    std::env::set_var(ELEVATION_ATTEMPTED_ENV, "1"); // 字段/参数 std

    use windows_sys::Win32::UI::Shell::ShellExecuteW; // 引入模块 windows_sys::Win32::UI::Shell::ShellE...
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL}; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...

    let Ok(executable) = std::env::current_exe() else { // 绑定变量 Ok
        std::process::exit(1); // 字段/参数 std
    }; // 结束代码块
    let args: Vec<String> = std::env::args().skip(1).collect(); // 绑定变量 args
    let hidden = args // 绑定变量 hidden
        .iter() // 调用方法 iter
        .any(|arg| arg == "--hidden" || arg == "--background"); // 调用方法 any
    let parameters = args // 绑定变量 parameters
        .iter() // 调用方法 iter
        .map(|arg| quote_windows_arg(arg)) // 映射转换值
        .collect::<Vec<_>>() // 收集为集合
        .join(" "); // 调用方法 join

    let executable: Vec<u16> = executable // 绑定变量 executable
        .as_os_str() // 调用方法 as_os_str
        .encode_wide() // 调用方法 encode_wide
        .chain(std::iter::once(0)) // 调用方法 chain
        .collect(); // 收集为集合
    let verb: Vec<u16> = "runas\0".encode_utf16().collect(); // 绑定变量 verb
    let parameters: Vec<u16> = parameters // 绑定变量 parameters
        .encode_utf16() // 调用方法 encode_utf16
        .chain(std::iter::once(0)) // 调用方法 chain
        .collect(); // 收集为集合
    let result = unsafe { // 绑定变量 result
        ShellExecuteW( // 调用 ShellExecuteW
            std::ptr::null_mut(), // 字段/参数 std
            verb.as_ptr(), // 执行语句
            executable.as_ptr(), // 执行语句
            parameters.as_ptr(), // 执行语句
            std::ptr::null(), // 字段/参数 std
            if hidden { SW_HIDE } else { SW_SHOWNORMAL }, // 条件判断
        ) // 结束代码块
    }; // 结束代码块
    if (result as isize) > 32 { // 条件判断
        std::process::exit(0); // 字段/参数 std
    } // 结束代码块
    std::process::exit(1); // 字段/参数 std
} // 结束代码块

fn quote_windows_arg(arg: &str) -> String { // 定义函数 quote_windows_arg
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) { // 条件判断
        return arg.to_string(); // 返回结果
    } // 结束代码块
    let mut quoted = String::with_capacity(arg.len() + 2); // 声明可变变量 quoted
    quoted.push('"'); // 执行语句
    let mut backslashes = 0usize; // 声明可变变量 backslashes
    for ch in arg.chars() { // 遍历循环
        match ch { // 模式匹配分支
            '\\' => backslashes += 1, // 匹配分支处理
            '"' => { // 匹配分支处理
                for _ in 0..(backslashes * 2 + 1) { // 遍历循环
                    quoted.push('\\'); // 执行语句
                } // 结束代码块
                quoted.push('"'); // 执行语句
                backslashes = 0; // 赋值 backslashes
            } // 结束代码块
            _ => { // 匹配分支处理
                for _ in 0..backslashes { // 遍历循环
                    quoted.push('\\'); // 执行语句
                } // 结束代码块
                backslashes = 0; // 赋值 backslashes
                quoted.push(ch); // 执行语句
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    for _ in 0..(backslashes * 2) { // 遍历循环
        quoted.push('\\'); // 执行语句
    } // 结束代码块
    quoted.push('"'); // 执行语句
    quoted // 执行语句
} // 结束代码块

/// 从非提权被控端转发给提权助手的单条输入事件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] // 派生常用特征实现
pub(crate) enum AdminEvent { // 定义枚举 AdminEvent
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
} // 结束代码块

/// 指向启动阶段拉起的提权助手的进程级句柄。
#[derive(Clone)] // 派生常用特征实现
pub(crate) struct AdminBridge { // 定义结构体 AdminBridge
    state: Arc<Mutex<State>>, // 字段/参数 state
} // 结束代码块

enum State { // 定义枚举 State
    /// 助手已启动，等待其回连并完成认证；在此之前事件仍由本进程本地注入。
    Pending { // 构造或分支 Pending
        sender: mpsc::Sender<AdminEvent>, // 字段/参数 sender
        ready: Arc<AtomicBool>, // 字段/参数 ready
        alive: Arc<AtomicBool>, // 字段/参数 alive
    }, // 结束代码块
    /// 助手已连接并完成认证；后续所有事件均转发给助手。
    Ready { sender: mpsc::Sender<AdminEvent> }, // 构造或分支 Ready
    /// 提权被拒绝或助手已退出；后续永久回退为本地注入。
    Disabled, // 构造或分支 Disabled
} // 结束代码块

enum ForwardAction { // 定义枚举 ForwardAction
    Wait, // 构造或分支 Wait
    Send(mpsc::Sender<AdminEvent>), // 调用 Send
    Disabled, // 构造或分支 Disabled
} // 结束代码块

static ADMIN_BRIDGE: OnceLock<Option<AdminBridge>> = OnceLock::new(); // 定义静态变量 ADMIN_BRIDGE

/// 在进程启动时仅请求一次 UAC，并在整个进程生命周期内保持助手存活。
///
/// 刻意将 `ShellExecuteW("runas")` 放在工作线程中执行，避免用户在响应弹窗时阻塞启动流程。
pub(crate) fn request_startup() { // 定义公开函数 request_startup
    let _ = ADMIN_BRIDGE.get_or_init(|| -> Option<AdminBridge> { // 绑定变量 _
        if crate::system::platform::is_elevated() { // 条件判断
            // 进程本身已提权，注入可直接作用于管理员窗口，无需子进程。
            log::info!("管理员输入：当前进程已提权，无需 UAC"); // 字段/参数 log
            return None; // 返回结果
        } // 结束代码块
        let (sender, ready, alive) = AdminBridge::start()?; // 解构绑定变量
        log::info!("已请求管理员权限：UAC 授权助手在程序启动阶段启动"); // 字段/参数 log
        Some(AdminBridge { // 构造有值选项
            state: Arc::new(Mutex::new(State::Pending { // 字段/参数 state
                sender, // 传入或列举 sender
                ready, // 传入或列举 ready
                alive, // 传入或列举 alive
            })), // 执行语句
        }) // 结束代码块
    }); // 结束代码块
} // 结束代码块

impl AdminBridge { // 实现方法或特征
    /// 返回启动阶段创建的进程级助手，本身绝不会新拉起助手。
    pub(crate) fn existing() -> Option<Self> { // 定义公开函数 existing
        if crate::system::platform::is_elevated() { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        ADMIN_BRIDGE.get().and_then(|bridge| bridge.clone()) // 执行语句
    } // 结束代码块

    /// 若提权助手可用，则将 `event` 路由给助手。
    ///
    /// 返回 `true` 表示事件已交由助手处理；返回 `false` 时调用方回退到本地注入。
    pub(crate) fn forward(&self, event: &AdminEvent) -> bool { // 定义公开函数 forward
        let action = { // 绑定变量 action
            let mut state = self.state.lock(); // 声明可变变量 state
            match &*state { // 模式匹配分支
                State::Disabled => ForwardAction::Disabled, // 匹配分支处理
                State::Ready { sender } => ForwardAction::Send(sender.clone()), // 匹配分支处理
                State::Pending { // 执行语句
                    sender, // 传入或列举 sender
                    ready, // 传入或列举 ready
                    alive, // 传入或列举 alive
                } => { // 匹配分支处理
                    if !alive.load(Ordering::Acquire) { // 条件判断
                        log::warn!("管理员输入助手未能建立通道，恢复本进程直接注入"); // 字段/参数 log
                        *state = State::Disabled; // 赋值 *state
                        ForwardAction::Disabled // 执行语句
                    } else if !ready.load(Ordering::Acquire) { // 否则若满足条件
                        // 启动阶段 UAC 尚未答复：本事件先由本进程注入。
                        // 这里绝不重新发起授权，避免运行期再次弹窗。
                        ForwardAction::Wait // 执行语句
                    } else { // 否则分支
                        let sender = sender.clone(); // 绑定变量 sender
                        *state = State::Ready { // 赋值 *state
                            sender: sender.clone(), // 字段/参数 sender
                        }; // 结束代码块
                        ForwardAction::Send(sender) // 执行语句
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        }; // 结束代码块
        match action { // 模式匹配分支
            ForwardAction::Wait | ForwardAction::Disabled => false, // 匹配分支处理
            ForwardAction::Send(sender) => { // 匹配分支处理
                if sender.send(event.clone()).is_ok() { // 条件判断
                    return true; // 返回结果
                } // 结束代码块
                log::warn!("管理员输入助手已退出，恢复本进程直接注入"); // 字段/参数 log
                *self.state.lock() = State::Disabled; // 赋值 *self.state.lock()
                false // 布尔常量值
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    /// 绑定回环监听端口、拉起提权助手并启动转发写线程。
    /// 返回事件队列及与写线程共享的握手标志。
    fn start() -> Option<(mpsc::Sender<AdminEvent>, Arc<AtomicBool>, Arc<AtomicBool>)> { // 定义函数 start
        let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?; // 绑定变量 listener
        let port = listener.local_addr().ok()?.port(); // 绑定变量 port
        let token = format!("{:032x}", rand::random::<u128>()); // 绑定变量 token
        let user_sid = crate::system::secure::current_user_sid().ok(); // 绑定变量 user_sid
        let (sender, receiver) = mpsc::channel::<AdminEvent>(); // 解构绑定变量
        let ready = Arc::new(AtomicBool::new(false)); // 绑定变量 ready
        let alive = Arc::new(AtomicBool::new(true)); // 绑定变量 alive
        let (ready_clone, alive_clone) = (ready.clone(), alive.clone()); // 解构绑定变量
        std::thread::Builder::new() // 字段/参数 std
            .name("aurora-admin-input".into()) // 调用方法 name
            .spawn(move || { // 调用方法 spawn
                let _guard = AliveGuard(alive_clone); // 绑定变量 _guard
                // ShellExecuteW("runas") 会阻塞到用户答复 UAC 弹窗，必须放在
                // 后台线程，避免拖住程序启动。
                if let Err(error) = Self::launch_helper(port, &token, user_sid.as_deref()) { // 模式匹配条件分支
                    log::info!("管理员输入助手未启动: {error}"); // 字段/参数 log
                    return; // 返回结果
                } // 结束代码块
                relay_writer(listener, token, receiver, ready_clone) // 调用 relay_writer
            }) // 结束代码块
            .ok()?; // 调用方法 ok
        Some((sender, ready, alive)) // 构造有值选项
    } // 结束代码块

    /// 以 UAC `runas` 动词再次启动当前可执行文件。
    /// 提权实例会根据 `--input-helper-*` 参数进入内部输入助手模式并回连 `port`。
    fn launch_helper(port: u16, token: &str, user_sid: Option<&str>) -> Result<(), String> { // 定义函数 launch_helper
        use windows_sys::Win32::UI::Shell::ShellExecuteW; // 引入模块 windows_sys::Win32::UI::Shell::ShellE...
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...

        let executable = std::env::current_exe().map_err(|error| error.to_string())?; // 绑定变量 executable
        let executable: Vec<u16> = executable // 绑定变量 executable
            .as_os_str() // 调用方法 as_os_str
            .encode_wide() // 调用方法 encode_wide
            .chain(std::iter::once(0)) // 调用方法 chain
            .collect(); // 收集为集合
        let verb: Vec<u16> = "runas\0".encode_utf16().collect(); // 绑定变量 verb
        let sid_argument = user_sid // 绑定变量 sid_argument
            .filter(|sid| crate::system::secure::valid_sid(sid)) // 按条件过滤
            .map(|sid| format!(" --input-helper-user-sid {sid}")) // 映射转换值
            .unwrap_or_default(); // 调用方法 unwrap_or_default
        let parameters = // 绑定变量 parameters
            format!("--input-helper-port {port} --input-helper-token {token}{sid_argument}\0"); // 格式化字符串
        let parameters: Vec<u16> = parameters.encode_utf16().collect(); // 绑定变量 parameters

        let result = unsafe { // 绑定变量 result
            ShellExecuteW( // 调用 ShellExecuteW
                std::ptr::null_mut(), // 字段/参数 std
                verb.as_ptr(), // 执行语句
                executable.as_ptr(), // 执行语句
                parameters.as_ptr(), // 执行语句
                std::ptr::null(), // 字段/参数 std
                SW_HIDE, // 构造或分支 SW_HIDE
            ) // 结束代码块
        }; // 结束代码块
        if (result as isize) <= 32 { // 条件判断
            return Err(format!("UAC 授权被取消（ShellExecuteW 返回 {result:?}）")); // 返回结果
        } // 结束代码块
        Ok(()) // 返回成功结果
    } // 结束代码块
} // 结束代码块

/// 当转发线程退出时将 `alive` 置回 `false`，使注入器不再向已失效的通道入队事件。
struct AliveGuard(Arc<AtomicBool>); // 定义结构体 AliveGuard

impl Drop for AliveGuard { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        self.0.store(false, Ordering::Release); // 执行语句
    } // 结束代码块
} // 结束代码块

/// 将队列中连续的 `AdminEvent::Pointer` 事件合并为最新坐标，
/// 同时将随后的非指针事件（`Button`、`Wheel`、`Key`）暂存到下一轮，确保事件顺序严格准确。
fn coalesce_pointer( // 定义函数 coalesce_pointer
    first: AdminEvent, // 字段/参数 first
    mut next: impl FnMut() -> Option<AdminEvent>, // 执行语句
) -> (AdminEvent, Option<AdminEvent>) { // 执行语句
    if !matches!(first, AdminEvent::Pointer { .. }) { // 条件判断
        return (first, None); // 返回结果
    } // 结束代码块
    let mut latest = first; // 声明可变变量 latest
    while let Some(candidate) = next() { // 模式匹配循环
        if matches!(candidate, AdminEvent::Pointer { .. }) { // 条件判断
            latest = candidate; // 赋值 latest
        } else { // 否则分支
            return (latest, Some(candidate)); // 返回结果
        } // 结束代码块
    } // 结束代码块
    (latest, None) // 执行语句
} // 结束代码块

/// 接受提权助手连接并校验令牌，随后持续推送队列中的所有事件，直到通道关闭。
fn relay_writer( // 定义函数 relay_writer
    listener: TcpListener, // 字段/参数 listener
    token: String, // 字段/参数 token
    receiver: mpsc::Receiver<AdminEvent>, // 字段/参数 receiver
    ready: Arc<AtomicBool>, // 字段/参数 ready
) { // 执行语句
    let Some(mut stream) = accept_with_timeout(&listener, UAC_CONSENT_TIMEOUT) else { // 绑定变量 Some
        log::warn!("等待管理员输入助手连接超时"); // 字段/参数 log
        return; // 返回结果
    }; // 结束代码块
    let _ = stream.set_nodelay(true); // 绑定变量 _
    let mut reader = match stream.try_clone() { // 声明可变变量 reader
        Ok(clone) => BufReader::new(clone), // 返回成功结果
        Err(_) => return, // 返回错误结果
    }; // 结束代码块
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15))); // 绑定变量 _
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15))); // 绑定变量 _
    let mut line = String::new(); // 声明可变变量 line
    if reader.read_line(&mut line).is_err() || line.trim() != token { // 条件判断
        log::warn!("管理员输入助手令牌校验失败"); // 字段/参数 log
        return; // 返回结果
    } // 结束代码块
    if let Err(error) = stream.write_all(b"ack\n") { // 模式匹配条件分支
        log::warn!("管理员输入助手握手失败: {error}"); // 字段/参数 log
        return; // 返回结果
    } // 结束代码块
    ready.store(true, Ordering::Release); // 执行语句
    log::info!("管理员输入助手已就绪，键鼠事件改由提权进程注入"); // 字段/参数 log
    let mut buffered: Option<AdminEvent> = None; // 声明可变变量 buffered
    loop { // 持续循环
        let first = match buffered.take() { // 绑定变量 first
            Some(event) => event, // 构造有值选项
            None => match receiver.recv() { // 匹配分支处理
                Ok(event) => event, // 返回成功结果
                Err(_) => break, // 返回错误结果
            }, // 结束代码块
        }; // 结束代码块
        let (event, pending) = coalesce_pointer(first, || receiver.try_recv().ok()); // 解构绑定变量
        buffered = pending; // 赋值 buffered
        let Ok(mut payload) = serde_json::to_string(&event) else { // 绑定变量 Ok
            continue; // 跳过本轮继续循环
        }; // 结束代码块
        payload.push('\n'); // 执行语句
        if stream.write_all(payload.as_bytes()).is_err() { // 条件判断
            let _ = stream.shutdown(Shutdown::Both); // 绑定变量 _
            return; // 返回结果
        } // 结束代码块
    } // 结束代码块
    let _ = stream.shutdown(Shutdown::Both); // 绑定变量 _
} // 结束代码块

/// 以非阻塞模式轮询 `listener`，直到助手回连或 UAC 授权等待窗口超时。
fn accept_with_timeout(listener: &TcpListener, timeout: Duration) -> Option<TcpStream> { // 定义函数 accept_with_timeout
    listener.set_nonblocking(true).ok()?; // 错误向上传播
    let deadline = Instant::now() + timeout; // 绑定变量 deadline
    loop { // 持续循环
        match listener.accept() { // 模式匹配分支
            Ok((stream, _)) => { // 返回成功结果
                let _ = stream.set_nonblocking(false); // 绑定变量 _
                return Some(stream); // 返回结果
            } // 结束代码块
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => { // 返回错误结果
                if Instant::now() >= deadline { // 条件判断
                    return None; // 返回结果
                } // 结束代码块
                std::thread::sleep(Duration::from_millis(50)); // 字段/参数 std
            } // 结束代码块
            Err(_) => return None, // 返回错误结果
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 提权助手进程入口。回连被控端、完成令牌认证并在本地执行收到的所有事件。
///
/// 注入器的 `allow_admin` 被强制设为 `false`，防止助手再递归拉起新的助手。
pub fn run_input_helper(port: u16, token: &str, user_sid: Option<&str>) -> Result<()> { // 定义公开函数 run_input_helper
    // 借同一次 UAC 授权顺带安装/更新 LocalSystem 安全桌面服务，避免首次启动弹出两次提示。
    if let Err(error) = crate::system::secure::install_if_missing_for(user_sid) { // 模式匹配条件分支
        log::warn!("安全桌面服务安装失败（管理员输入助手继续运行）: {error:#}"); // 字段/参数 log
    } // 结束代码块
    let stream = // 绑定变量 stream
        TcpStream::connect(("127.0.0.1", port)).context("无法连接主进程的管理员输入通道")?; // 错误向上传播
    let _ = stream.set_nodelay(true); // 绑定变量 _
    let mut stream = BufReader::new(stream); // 声明可变变量 stream
    stream // 执行语句
        .get_mut() // 调用方法 get_mut
        .set_write_timeout(Some(Duration::from_secs(10))) // 调用方法 set_write_timeout
        .ok(); // 调用方法 ok
    stream.get_mut().write_all(token.as_bytes())?; // 错误向上传播
    stream.get_mut().write_all(b"\n")?; // 错误向上传播
    stream.get_mut().flush()?; // 错误向上传播
    stream // 执行语句
        .get_mut() // 调用方法 get_mut
        .set_read_timeout(Some(Duration::from_secs(15))) // 调用方法 set_read_timeout
        .ok(); // 调用方法 ok
    let mut acknowledgement = String::new(); // 声明可变变量 acknowledgement
    stream.read_line(&mut acknowledgement)?; // 错误向上传播
    if acknowledgement.trim() != "ack" { // 条件判断
        bail!("主进程未确认管理员输入通道"); // 立即返回错误
    } // 结束代码块
    // 后续只需读，不再依赖超时；空闲时阻塞在 read 上，主进程退出时收到 EOF。
    stream.get_mut().set_read_timeout(None).ok(); // 执行语句
    let mut injector = crate::system::input_injector::InputInjector::new(true, false)?; // 声明可变变量 injector
    let mut line = String::new(); // 声明可变变量 line
    loop { // 持续循环
        line.clear(); // 执行语句
        match stream.read_line(&mut line) { // 模式匹配分支
            Ok(0) | Err(_) => break, // 返回成功结果
            Ok(_) => {} // 返回成功结果
        } // 结束代码块
        let Ok(event) = serde_json::from_str::<AdminEvent>(line.trim()) else { // 绑定变量 Ok
            // 事件可能包含主控端输入的文本，日志只记录数量，不落内容。
            log::warn!("忽略无法解析的管理员输入事件"); // 字段/参数 log
            continue; // 跳过本轮继续循环
        }; // 结束代码块
        if let Err(error) = apply(&mut injector, event) { // 模式匹配条件分支
            log::warn!("管理员输入助手注入失败: {error}"); // 字段/参数 log
        } // 结束代码块
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn apply(injector: &mut crate::system::input_injector::InputInjector, event: AdminEvent) -> Result<()> { // 定义函数 apply
    match event { // 模式匹配分支
        AdminEvent::Pointer { x, y } => injector.pointer(x, y), // 匹配分支处理
        AdminEvent::Button { button, action } => injector.button(button, action), // 匹配分支处理
        AdminEvent::Wheel { // 执行语句
            horizontal, // 传入或列举 horizontal
            vertical, // 传入或列举 vertical
        } => injector.wheel(horizontal, vertical), // 匹配分支处理
        AdminEvent::Key(event) => injector.key(&event), // 匹配分支处理
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn coalesce_pointer_keeps_latest_move_and_preserves_button_order() { // 定义函数 coalesce_pointer_keeps_latest_move_and_preserves_button_order
        let mut queue = std::collections::VecDeque::from([ // 声明可变变量 queue
            AdminEvent::Pointer { x: 2, y: 2 }, // 执行语句
            AdminEvent::Pointer { x: 3, y: 3 }, // 执行语句
            AdminEvent::Button { // 执行语句
                button: MouseButton::Left, // 字段/参数 button
                action: MouseEventKind::Down, // 字段/参数 action
            }, // 结束代码块
            AdminEvent::Pointer { x: 4, y: 4 }, // 执行语句
        ]); // 执行语句
        let (event, buffered) = coalesce_pointer( // 解构绑定变量
            AdminEvent::Pointer { x: 1, y: 1 }, // 执行语句
            || queue.pop_front(), // 执行语句
        ); // 执行语句
        assert_eq!(event, AdminEvent::Pointer { x: 3, y: 3 }); // 断言校验结果
        assert_eq!( // 断言校验结果
            buffered, // 传入或列举 buffered
            Some(AdminEvent::Button { // 构造有值选项
                button: MouseButton::Left, // 字段/参数 button
                action: MouseEventKind::Down, // 字段/参数 action
            }) // 结束代码块
        ); // 执行语句
        // 按键之后的剩余指针事件仍原样留在队列中。
        assert_eq!(queue.len(), 1); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn admin_events_roundtrip_through_json() { // 定义函数 admin_events_roundtrip_through_json
        let events = [ // 绑定变量 events
            AdminEvent::Pointer { x: -1, y: 2 }, // 执行语句
            AdminEvent::Button { // 执行语句
                button: MouseButton::Right, // 字段/参数 button
                action: MouseEventKind::Down, // 字段/参数 action
            }, // 结束代码块
            AdminEvent::Wheel { // 执行语句
                horizontal: 3, // 字段/参数 horizontal
                vertical: -4, // 字段/参数 vertical
            }, // 结束代码块
            AdminEvent::Key(KeyEvent::Down { // 执行语句
                key: "ControlLeft".into(), // 字段/参数 key
            }), // 执行语句
            AdminEvent::Key(KeyEvent::Text { // 执行语句
                text: "你好 A1".into(), // 字段/参数 text
            }), // 执行语句
        ]; // 执行语句
        for event in events { // 遍历循环
            let json = serde_json::to_string(&event).unwrap(); // 绑定变量 json
            let decoded: AdminEvent = serde_json::from_str(&json).unwrap(); // 绑定变量 decoded
            assert_eq!(format!("{event:?}"), format!("{decoded:?}")); // 断言校验结果
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn quote_windows_arg_handles_spaces_quotes_and_backslashes() { // 定义函数 quote_windows_arg_handles_spaces_quotes_and_backslashes
        assert_eq!(quote_windows_arg("--hidden"), "--hidden"); // 断言校验结果
        assert_eq!(quote_windows_arg(""), "\"\""); // 断言校验结果
        assert_eq!( // 断言校验结果
            quote_windows_arg(r"C:\Program Files\Aurora Desk"), // 调用 quote_windows_arg
            r#""C:\Program Files\Aurora Desk""# // 执行语句
        ); // 执行语句
        assert_eq!(quote_windows_arg(r#"a"b"#), r#""a\"b""#); // 断言校验结果
        assert_eq!(quote_windows_arg(r"dir with space\"), r#""dir with space\\""#); // 断言校验结果
        assert_eq!(quote_windows_arg(r#"a\"b"#), r#""a\\\"b""#); // 断言校验结果
    } // 结束代码块
} // 结束代码块
