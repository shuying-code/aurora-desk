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

use anyhow::{bail, Context, Result};
use aurora_common::proto::{KeyEvent, MouseButton, MouseEventKind};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Write},
    net::{Shutdown, TcpListener, TcpStream},
    os::windows::ffi::OsStrExt,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, OnceLock,
    },
    time::{Duration, Instant},
};

const UAC_CONSENT_TIMEOUT: Duration = Duration::from_secs(120);
const ELEVATION_ATTEMPTED_ENV: &str = "AURORA_ELEVATION_ATTEMPTED";

/// 确保当前 Windows 进程以提权后的管理员令牌运行。
/// 若尚未提权，则保留原始命令行参数通过 UAC `runas` 重新启动：
/// 提权子进程启动成功后退出码为 `0`，用户拒绝/取消 UAC 时立即以 `1` 退出。
pub fn ensure_elevated_or_exit() {
    if crate::infrastructure::system::platform::is_elevated() {
        return;
    }
    if std::env::var_os(ELEVATION_ATTEMPTED_ENV).is_some_and(|value| value == "1") {
        std::process::exit(1);
    }
    std::env::set_var(ELEVATION_ATTEMPTED_ENV, "1");

    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

    let Ok(executable) = std::env::current_exe() else {
        std::process::exit(1);
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let hidden = args
        .iter()
        .any(|arg| arg == "--hidden" || arg == "--background");
    let parameters = args
        .iter()
        .map(|arg| quote_windows_arg(arg))
        .collect::<Vec<_>>()
        .join(" ");

    let executable: Vec<u16> = executable
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let parameters: Vec<u16> = parameters
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            executable.as_ptr(),
            parameters.as_ptr(),
            std::ptr::null(),
            if hidden { SW_HIDE } else { SW_SHOWNORMAL },
        )
    };
    if (result as isize) > 32 {
        std::process::exit(0);
    }
    std::process::exit(1);
}

fn quote_windows_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    quoted.push('\\');
                }
                quoted.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    quoted.push('\\');
                }
                backslashes = 0;
                quoted.push(ch);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        quoted.push('\\');
    }
    quoted.push('"');
    quoted
}

/// 从非提权被控端转发给提权助手的单条输入事件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum AdminEvent {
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
}

/// 指向启动阶段拉起的提权助手的进程级句柄。
#[derive(Clone)]
pub(crate) struct AdminBridge {
    state: Arc<Mutex<State>>,
}

enum State {
    /// 助手已启动，等待其回连并完成认证；在此之前事件仍由本进程本地注入。
    Pending {
        sender: mpsc::Sender<AdminEvent>,
        ready: Arc<AtomicBool>,
        alive: Arc<AtomicBool>,
    },
    /// 助手已连接并完成认证；后续所有事件均转发给助手。
    Ready { sender: mpsc::Sender<AdminEvent> },
    /// 提权被拒绝或助手已退出；后续永久回退为本地注入。
    Disabled,
}

enum ForwardAction {
    Wait,
    Send(mpsc::Sender<AdminEvent>),
    Disabled,
}

static ADMIN_BRIDGE: OnceLock<Option<AdminBridge>> = OnceLock::new();

/// 在进程启动时仅请求一次 UAC，并在整个进程生命周期内保持助手存活。
///
/// 刻意将 `ShellExecuteW("runas")` 放在工作线程中执行，避免用户在响应弹窗时阻塞启动流程。
pub(crate) fn request_startup() {
    let _ = ADMIN_BRIDGE.get_or_init(|| -> Option<AdminBridge> {
        if crate::infrastructure::system::platform::is_elevated() {
            // 进程本身已提权，注入可直接作用于管理员窗口，无需子进程。
            log::info!("管理员输入：当前进程已提权，无需 UAC");
            return None;
        }
        let (sender, ready, alive) = AdminBridge::start()?;
        log::info!("已请求管理员权限：UAC 授权助手在程序启动阶段启动");
        Some(AdminBridge {
            state: Arc::new(Mutex::new(State::Pending {
                sender,
                ready,
                alive,
            })),
        })
    });
}

impl AdminBridge {
    /// 返回启动阶段创建的进程级助手，本身绝不会新拉起助手。
    pub(crate) fn existing() -> Option<Self> {
        if crate::infrastructure::system::platform::is_elevated() {
            return None;
        }
        ADMIN_BRIDGE.get().and_then(|bridge| bridge.clone())
    }

    /// 若提权助手可用，则将 `event` 路由给助手。
    ///
    /// 返回 `true` 表示事件已交由助手处理；返回 `false` 时调用方回退到本地注入。
    pub(crate) fn forward(&self, event: &AdminEvent) -> bool {
        let action = {
            let mut state = self.state.lock();
            match &*state {
                State::Disabled => ForwardAction::Disabled,
                State::Ready { sender } => ForwardAction::Send(sender.clone()),
                State::Pending {
                    sender,
                    ready,
                    alive,
                } => {
                    if !alive.load(Ordering::Acquire) {
                        log::warn!("管理员输入助手未能建立通道，恢复本进程直接注入");
                        *state = State::Disabled;
                        ForwardAction::Disabled
                    } else if !ready.load(Ordering::Acquire) {
                        // 启动阶段 UAC 尚未答复：本事件先由本进程注入。
                        // 这里绝不重新发起授权，避免运行期再次弹窗。
                        ForwardAction::Wait
                    } else {
                        let sender = sender.clone();
                        *state = State::Ready {
                            sender: sender.clone(),
                        };
                        ForwardAction::Send(sender)
                    }
                }
            }
        };
        match action {
            ForwardAction::Wait | ForwardAction::Disabled => false,
            ForwardAction::Send(sender) => {
                if sender.send(event.clone()).is_ok() {
                    return true;
                }
                log::warn!("管理员输入助手已退出，恢复本进程直接注入");
                *self.state.lock() = State::Disabled;
                false
            }
        }
    }

    /// 绑定回环监听端口、拉起提权助手并启动转发写线程。
    /// 返回事件队列及与写线程共享的握手标志。
    fn start() -> Option<(mpsc::Sender<AdminEvent>, Arc<AtomicBool>, Arc<AtomicBool>)> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
        let port = listener.local_addr().ok()?.port();
        let token = format!("{:032x}", rand::random::<u128>());
        let user_sid = crate::infrastructure::system::secure::current_user_sid().ok();
        let (sender, receiver) = mpsc::channel::<AdminEvent>();
        let ready = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let (ready_clone, alive_clone) = (ready.clone(), alive.clone());
        std::thread::Builder::new()
            .name("aurora-admin-input".into())
            .spawn(move || {
                let _guard = AliveGuard(alive_clone);
                // ShellExecuteW("runas") 会阻塞到用户答复 UAC 弹窗，必须放在
                // 后台线程，避免拖住程序启动。
                if let Err(error) = Self::launch_helper(port, &token, user_sid.as_deref()) {
                    log::info!("管理员输入助手未启动: {error}");
                    return;
                }
                relay_writer(listener, token, receiver, ready_clone)
            })
            .ok()?;
        Some((sender, ready, alive))
    }

    /// 以 UAC `runas` 动词再次启动当前可执行文件。
    /// 提权实例会根据 `--input-helper-*` 参数进入内部输入助手模式并回连 `port`。
    fn launch_helper(port: u16, token: &str, user_sid: Option<&str>) -> Result<(), String> {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let executable: Vec<u16> = executable
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let verb: Vec<u16> = "runas\0".encode_utf16().collect();
        let sid_argument = user_sid
            .filter(|sid| crate::infrastructure::system::secure::valid_sid(sid))
            .map(|sid| format!(" --input-helper-user-sid {sid}"))
            .unwrap_or_default();
        let parameters =
            format!("--input-helper-port {port} --input-helper-token {token}{sid_argument}\0");
        let parameters: Vec<u16> = parameters.encode_utf16().collect();

        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                executable.as_ptr(),
                parameters.as_ptr(),
                std::ptr::null(),
                SW_HIDE,
            )
        };
        if (result as isize) <= 32 {
            return Err(format!("UAC 授权被取消（ShellExecuteW 返回 {result:?}）"));
        }
        Ok(())
    }
}

/// 当转发线程退出时将 `alive` 置回 `false`，使注入器不再向已失效的通道入队事件。
struct AliveGuard(Arc<AtomicBool>);

impl Drop for AliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// 将队列中连续的 `AdminEvent::Pointer` 事件合并为最新坐标，
/// 同时将随后的非指针事件（`Button`、`Wheel`、`Key`）暂存到下一轮，确保事件顺序严格准确。
fn coalesce_pointer(
    first: AdminEvent,
    mut next: impl FnMut() -> Option<AdminEvent>,
) -> (AdminEvent, Option<AdminEvent>) {
    if !matches!(first, AdminEvent::Pointer { .. }) {
        return (first, None);
    }
    let mut latest = first;
    while let Some(candidate) = next() {
        if matches!(candidate, AdminEvent::Pointer { .. }) {
            latest = candidate;
        } else {
            return (latest, Some(candidate));
        }
    }
    (latest, None)
}

/// 接受提权助手连接并校验令牌，随后持续推送队列中的所有事件，直到通道关闭。
fn relay_writer(
    listener: TcpListener,
    token: String,
    receiver: mpsc::Receiver<AdminEvent>,
    ready: Arc<AtomicBool>,
) {
    let Some(mut stream) = accept_with_timeout(&listener, UAC_CONSENT_TIMEOUT) else {
        log::warn!("等待管理员输入助手连接超时");
        return;
    };
    let _ = stream.set_nodelay(true);
    let mut reader = match stream.try_clone() {
        Ok(clone) => BufReader::new(clone),
        Err(_) => return,
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() || line.trim() != token {
        log::warn!("管理员输入助手令牌校验失败");
        return;
    }
    if let Err(error) = stream.write_all(b"ack\n") {
        log::warn!("管理员输入助手握手失败: {error}");
        return;
    }
    ready.store(true, Ordering::Release);
    log::info!("管理员输入助手已就绪，键鼠事件改由提权进程注入");
    let mut buffered: Option<AdminEvent> = None;
    loop {
        let first = match buffered.take() {
            Some(event) => event,
            None => match receiver.recv() {
                Ok(event) => event,
                Err(_) => break,
            },
        };
        let (event, pending) = coalesce_pointer(first, || receiver.try_recv().ok());
        buffered = pending;
        let Ok(mut payload) = serde_json::to_string(&event) else {
            continue;
        };
        payload.push('\n');
        if stream.write_all(payload.as_bytes()).is_err() {
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

/// 以非阻塞模式轮询 `listener`，直到助手回连或 UAC 授权等待窗口超时。
fn accept_with_timeout(listener: &TcpListener, timeout: Duration) -> Option<TcpStream> {
    listener.set_nonblocking(true).ok()?;
    let deadline = Instant::now() + timeout;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                return Some(stream);
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return None,
        }
    }
}

/// 提权助手进程入口。回连被控端、完成令牌认证并在本地执行收到的所有事件。
///
/// 注入器的 `allow_admin` 被强制设为 `false`，防止助手再递归拉起新的助手。
pub fn run_input_helper(port: u16, token: &str, user_sid: Option<&str>) -> Result<()> {
    // 借同一次 UAC 授权顺带安装/更新 LocalSystem 安全桌面服务，避免首次启动弹出两次提示。
    if let Err(error) = crate::infrastructure::system::secure::install_if_missing_for(user_sid) {
        log::warn!("安全桌面服务安装失败（管理员输入助手继续运行）: {error:#}");
    }
    let stream =
        TcpStream::connect(("127.0.0.1", port)).context("无法连接主进程的管理员输入通道")?;
    let _ = stream.set_nodelay(true);
    let mut stream = BufReader::new(stream);
    stream
        .get_mut()
        .set_write_timeout(Some(Duration::from_secs(10)))
        .ok();
    stream.get_mut().write_all(token.as_bytes())?;
    stream.get_mut().write_all(b"\n")?;
    stream.get_mut().flush()?;
    stream
        .get_mut()
        .set_read_timeout(Some(Duration::from_secs(15)))
        .ok();
    let mut acknowledgement = String::new();
    stream.read_line(&mut acknowledgement)?;
    if acknowledgement.trim() != "ack" {
        bail!("主进程未确认管理员输入通道");
    }
    // 后续只需读，不再依赖超时；空闲时阻塞在 read 上，主进程退出时收到 EOF。
    stream.get_mut().set_read_timeout(None).ok();
    let mut injector = crate::infrastructure::system::input_injector::InputInjector::new(true, false)?;
    let mut line = String::new();
    loop {
        line.clear();
        match stream.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(event) = serde_json::from_str::<AdminEvent>(line.trim()) else {
            // 事件可能包含主控端输入的文本，日志只记录数量，不落内容。
            log::warn!("忽略无法解析的管理员输入事件");
            continue;
        };
        if let Err(error) = apply(&mut injector, event) {
            log::warn!("管理员输入助手注入失败: {error}");
        }
    }
    Ok(())
}

fn apply(injector: &mut crate::infrastructure::system::input_injector::InputInjector, event: AdminEvent) -> Result<()> {
    match event {
        AdminEvent::Pointer { x, y } => injector.pointer(x, y),
        AdminEvent::Button { button, action } => injector.button(button, action),
        AdminEvent::Wheel {
            horizontal,
            vertical,
        } => injector.wheel(horizontal, vertical),
        AdminEvent::Key(event) => injector.key(&event),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesce_pointer_keeps_latest_move_and_preserves_button_order() {
        let mut queue = std::collections::VecDeque::from([
            AdminEvent::Pointer { x: 2, y: 2 },
            AdminEvent::Pointer { x: 3, y: 3 },
            AdminEvent::Button {
                button: MouseButton::Left,
                action: MouseEventKind::Down,
            },
            AdminEvent::Pointer { x: 4, y: 4 },
        ]);
        let (event, buffered) = coalesce_pointer(
            AdminEvent::Pointer { x: 1, y: 1 },
            || queue.pop_front(),
        );
        assert_eq!(event, AdminEvent::Pointer { x: 3, y: 3 });
        assert_eq!(
            buffered,
            Some(AdminEvent::Button {
                button: MouseButton::Left,
                action: MouseEventKind::Down,
            })
        );
        // 按键之后的剩余指针事件仍原样留在队列中。
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn admin_events_roundtrip_through_json() {
        let events = [
            AdminEvent::Pointer { x: -1, y: 2 },
            AdminEvent::Button {
                button: MouseButton::Right,
                action: MouseEventKind::Down,
            },
            AdminEvent::Wheel {
                horizontal: 3,
                vertical: -4,
            },
            AdminEvent::Key(KeyEvent::Down {
                key: "ControlLeft".into(),
            }),
            AdminEvent::Key(KeyEvent::Text {
                text: "你好 A1".into(),
            }),
        ];
        for event in events {
            let json = serde_json::to_string(&event).unwrap();
            let decoded: AdminEvent = serde_json::from_str(&json).unwrap();
            assert_eq!(format!("{event:?}"), format!("{decoded:?}"));
        }
    }

    #[test]
    fn quote_windows_arg_handles_spaces_quotes_and_backslashes() {
        assert_eq!(quote_windows_arg("--hidden"), "--hidden");
        assert_eq!(quote_windows_arg(""), "\"\"");
        assert_eq!(
            quote_windows_arg(r"C:\Program Files\Aurora Desk"),
            r#""C:\Program Files\Aurora Desk""#
        );
        assert_eq!(quote_windows_arg(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_windows_arg(r"dir with space\"), r#""dir with space\\""#);
        assert_eq!(quote_windows_arg(r#"a\"b"#), r#""a\\\"b""#);
    }
}
