//! 全局召唤热键监听器（对应 Java 工程中的 `com.aurora.client.controller.background` 包）。
//!
//! 全局显隐热键：Windows 使用带 `RegisterHotKey` 的独立消息循环线程；
//! 其他平台保留相同 API，但会将快捷键报告为不可用。

use std::{ // 引入模块 std::
    sync::{ // 字段/参数 sync
        atomic::{AtomicBool, Ordering}, // 字段/参数 atomic
        Arc, Mutex, // 构造或分支 Arc
    }, // 结束代码块
    thread::JoinHandle, // 字段/参数 thread
}; // 结束代码块
#[cfg(target_os = "windows")] // 条件编译属性
use std::{sync::mpsc, time::Duration}; // 引入模块 std::

const HOTKEY_ID: i32 = 0x4155; // "AU"（Aurora 缩写）
const MOD_ALT: u32 = 0x0001; // 定义常量 MOD_ALT
const MOD_CONTROL: u32 = 0x0002; // 定义常量 MOD_CONTROL
const MOD_SHIFT: u32 = 0x0004; // 定义常量 MOD_SHIFT
const MOD_WIN: u32 = 0x0008; // 定义常量 MOD_WIN

pub struct GlobalHotkey { // 定义结构体 GlobalHotkey
    active: Arc<AtomicBool>, // 字段/参数 active
    error: Arc<Mutex<Option<String>>>, // 字段/参数 error
    thread_id: u32, // 字段/参数 thread_id
    thread: Option<JoinHandle<()>>, // 字段/参数 thread
} // 结束代码块

impl GlobalHotkey { // 实现方法或特征
    pub fn start(spec: &str, callback: impl Fn() + Send + 'static) -> Self { // 定义公开函数 start
        let active = Arc::new(AtomicBool::new(false)); // 绑定变量 active
        let error = Arc::new(Mutex::new(None)); // 绑定变量 error
        match parse_hotkey(spec) { // 模式匹配分支
            Ok((modifiers, key)) => { // 返回成功结果
                #[cfg(target_os = "windows")] // 条件编译属性
                { // 开始代码块
                    let (tx, rx) = mpsc::channel::<(u32, Option<String>)>(); // 解构绑定变量
                    let thread_active = active.clone(); // 绑定变量 thread_active
                    let thread_error = error.clone(); // 绑定变量 thread_error
                    let thread = std::thread::Builder::new() // 绑定变量 thread
                        .name("aurora-hotkey".into()) // 调用方法 name
                        .spawn(move || { // 调用方法 spawn
                            run_windows_hotkey( // 调用 run_windows_hotkey
                                modifiers, // 传入或列举 modifiers
                                key, // 传入或列举 key
                                callback, // 传入或列举 callback
                                thread_active, // 传入或列举 thread_active
                                thread_error, // 传入或列举 thread_error
                                tx, // 传入或列举 tx
                            ); // 执行语句
                        }); // 结束代码块
                    match thread { // 模式匹配分支
                        Ok(thread) => { // 返回成功结果
                            let (thread_id, start_error) = rx // 解构绑定变量
                                .recv_timeout(Duration::from_secs(3)) // 调用方法 recv_timeout
                                .unwrap_or_else(|_| (0, Some("全局快捷键线程启动超时".into()))); // 调用方法 unwrap_or_else
                            if let Some(message) = start_error { // 模式匹配条件分支
                                *error.lock().expect("hotkey error poisoned") = Some(message); // 赋值 *error.lock().expect(...
                            } // 结束代码块
                            return Self { // 返回结果
                                active, // 传入或列举 active
                                error, // 传入或列举 error
                                thread_id, // 传入或列举 thread_id
                                thread: Some(thread), // 字段/参数 thread
                            }; // 结束代码块
                        } // 结束代码块
                        Err(err) => { // 返回错误结果
                            *error.lock().expect("hotkey error poisoned") = // 赋值 *error.lock().expect(...
                                Some(format!("无法启动全局快捷键线程：{err}")); // 构造有值选项
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
                #[cfg(not(target_os = "windows"))] // 条件编译属性
                { // 开始代码块
                    let _ = (modifiers, key, callback); // 绑定变量 _
                    *error.lock().expect("hotkey error poisoned") = // 赋值 *error.lock().expect(...
                        Some("当前平台暂不支持全局快捷键".into()); // 构造有值选项
                } // 结束代码块
            } // 结束代码块
            Err(message) => { // 返回错误结果
                *error.lock().expect("hotkey error poisoned") = Some(message); // 赋值 *error.lock().expect(...
            } // 结束代码块
        } // 结束代码块
        Self { // 构造或分支 Self
            active, // 传入或列举 active
            error, // 传入或列举 error
            thread_id: 0, // 字段/参数 thread_id
            thread: None, // 字段/参数 thread
        } // 结束代码块
    } // 结束代码块

    pub fn is_active(&self) -> bool { // 定义公开函数 is_active
        self.active.load(Ordering::Relaxed) // 执行语句
    } // 结束代码块

    pub fn error(&self) -> Option<String> { // 定义公开函数 error
        self.error.lock().expect("hotkey error poisoned").clone() // 执行语句
    } // 结束代码块
} // 结束代码块

impl Drop for GlobalHotkey { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        self.active.store(false, Ordering::Relaxed); // 执行语句
        #[cfg(target_os = "windows")] // 条件编译属性
        if self.thread_id != 0 { // 条件判断
            use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT}; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...
            unsafe { // 不安全代码块
                PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0); // 调用 PostThreadMessageW
            } // 结束代码块
        } // 结束代码块
        if let Some(thread) = self.thread.take() { // 模式匹配条件分支
            let _ = thread.join(); // 绑定变量 _
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(target_os = "windows")] // 条件编译属性
fn run_windows_hotkey( // 定义函数 run_windows_hotkey
    modifiers: u32, // 字段/参数 modifiers
    key: u32, // 字段/参数 key
    callback: impl Fn() + Send + 'static, // 字段/参数 callback
    active: Arc<AtomicBool>, // 字段/参数 active
    error: Arc<Mutex<Option<String>>>, // 字段/参数 error
    ready: mpsc::Sender<(u32, Option<String>)>, // 字段/参数 ready
) { // 执行语句
    use windows_sys::Win32::System::Threading::GetCurrentThreadId; // 引入模块 windows_sys::Win32::System::Threading...
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey}; // 引入模块 windows_sys::Win32::UI::Input::Keyboa...
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY}; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...

    let thread_id = unsafe { GetCurrentThreadId() }; // 绑定变量 thread_id
    let registered = unsafe { RegisterHotKey(std::ptr::null_mut(), HOTKEY_ID, modifiers, key) }; // 绑定变量 registered
    if registered == 0 { // 条件判断
        let message = format!("快捷键注册失败：{}", std::io::Error::last_os_error()); // 绑定变量 message
        *error.lock().expect("hotkey error poisoned") = Some(message.clone()); // 赋值 *error.lock().expect(...
        let _ = ready.send((thread_id, Some(message))); // 绑定变量 _
        return; // 返回结果
    } // 结束代码块
    active.store(true, Ordering::Relaxed); // 执行语句
    let _ = ready.send((thread_id, None)); // 绑定变量 _

    let mut message: MSG = unsafe { std::mem::zeroed() }; // 声明可变变量 message
    loop { // 持续循环
        let result = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) }; // 绑定变量 result
        if result <= 0 { // 条件判断
            break; // 跳出循环
        } // 结束代码块
        if message.message == WM_HOTKEY && message.wParam as i32 == HOTKEY_ID { // 条件判断
            callback(); // 调用 callback
        } // 结束代码块
    } // 结束代码块
    active.store(false, Ordering::Relaxed); // 执行语句
    unsafe { // 不安全代码块
        UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID); // 调用 UnregisterHotKey
    } // 结束代码块
} // 结束代码块

pub fn parse_hotkey(spec: &str) -> Result<(u32, u32), String> { // 定义公开函数 parse_hotkey
    let parts: Vec<&str> = spec // 绑定变量 parts
        .split('+') // 调用方法 split
        .map(str::trim) // 映射转换值
        .filter(|p| !p.is_empty()) // 按条件过滤
        .collect(); // 收集为集合
    if parts.len() < 2 { // 条件判断
        return Err("全局快捷键格式应为 Ctrl+Alt+Shift+A".into()); // 返回结果
    } // 结束代码块
    let mut modifiers = 0_u32; // 声明可变变量 modifiers
    for part in &parts[..parts.len() - 1] { // 遍历循环
        match part.to_ascii_lowercase().as_str() { // 模式匹配分支
            "ctrl" | "control" => modifiers |= MOD_CONTROL, // 匹配分支处理
            "alt" => modifiers |= MOD_ALT, // 匹配分支处理
            "shift" => modifiers |= MOD_SHIFT, // 匹配分支处理
            "win" | "super" | "meta" | "cmd" => modifiers |= MOD_WIN, // 匹配分支处理
            other => return Err(format!("不支持的修饰键：{other}")), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
    if modifiers == 0 { // 条件判断
        return Err("全局快捷键至少需要一个修饰键（Ctrl / Alt / Shift / Win）".into()); // 返回结果
    } // 结束代码块
    let key = parse_key(parts[parts.len() - 1])?; // 绑定变量 key
    Ok((modifiers, key)) // 返回成功结果
} // 结束代码块

fn parse_key(token: &str) -> Result<u32, String> { // 定义函数 parse_key
    let upper = token.to_ascii_uppercase(); // 绑定变量 upper
    let key = match upper.as_str() { // 绑定变量 key
        "SPACE" => 0x20, // 匹配分支处理
        "TAB" => 0x09, // 匹配分支处理
        "ENTER" | "RETURN" => 0x0D, // 匹配分支处理
        "ESC" | "ESCAPE" => 0x1B, // 匹配分支处理
        "BACKSPACE" => 0x08, // 匹配分支处理
        "DELETE" | "DEL" => 0x2E, // 匹配分支处理
        "INSERT" | "INS" => 0x2D, // 匹配分支处理
        "HOME" => 0x24, // 匹配分支处理
        "END" => 0x23, // 匹配分支处理
        "PAGEUP" | "PGUP" => 0x21, // 匹配分支处理
        "PAGEDOWN" | "PGDN" => 0x22, // 匹配分支处理
        "UP" | "ARROWUP" => 0x26, // 匹配分支处理
        "DOWN" | "ARROWDOWN" => 0x28, // 匹配分支处理
        "LEFT" | "ARROWLEFT" => 0x25, // 匹配分支处理
        "RIGHT" | "ARROWRIGHT" => 0x27, // 匹配分支处理
        "PRINTSCREEN" | "PRTSC" => 0x2C, // 匹配分支处理
        "PAUSE" => 0x13, // 匹配分支处理
        _ => { // 匹配分支处理
            if upper.len() == 1 { // 条件判断
                let ch = upper.as_bytes()[0]; // 绑定变量 ch
                if ch.is_ascii_alphabetic() || ch.is_ascii_digit() { // 条件判断
                    ch as u32 // 执行语句
                } else { // 否则分支
                    return Err(format!("不支持的按键：{token}")); // 返回结果
                } // 结束代码块
            } else if let Some(number) = upper.strip_prefix('F') { // 否则若满足条件
                let number: u32 = number // 绑定变量 number
                    .parse() // 调用方法 parse
                    .map_err(|_| format!("不支持的按键：{token}"))?; // 错误处理与转换
                if (1..=24).contains(&number) { // 条件判断
                    0x70 + number - 1 // 执行语句
                } else { // 否则分支
                    return Err(format!("功能键超出范围：{token}")); // 返回结果
                } // 结束代码块
            } else { // 否则分支
                return Err(format!("不支持的按键：{token}")); // 返回结果
            } // 结束代码块
        } // 结束代码块
    }; // 结束代码块
    Ok(key) // 返回成功结果
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn parses_default_shortcut() { // 定义函数 parses_default_shortcut
        let (modifiers, key) = parse_hotkey("Ctrl+Alt+Shift+A").unwrap(); // 解构绑定变量
        assert_eq!(modifiers, MOD_CONTROL | MOD_ALT | MOD_SHIFT); // 断言校验结果
        assert_eq!(key, 0x41); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn parses_function_keys_and_aliases() { // 定义函数 parses_function_keys_and_aliases
        let (modifiers, key) = parse_hotkey("Win+F12").unwrap(); // 解构绑定变量
        assert_eq!(modifiers, MOD_WIN); // 断言校验结果
        assert_eq!(key, 0x7B); // 断言校验结果
        assert!(parse_hotkey("A").is_err()); // 断言校验结果
        assert!(parse_hotkey("Ctrl+Unknown").is_err()); // 断言校验结果
    } // 结束代码块
} // 结束代码块
