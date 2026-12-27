//! 全局召唤热键监听器（对应 Java 工程中的 `com.aurora.client.controller.background` 包）。
//!
//! 全局显隐热键：Windows 使用带 `RegisterHotKey` 的独立消息循环线程；
//! 其他平台保留相同 API，但会将快捷键报告为不可用。

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
};
#[cfg(target_os = "windows")]
use std::{sync::mpsc, time::Duration};

const HOTKEY_ID: i32 = 0x4155; // "AU"（Aurora 缩写）
const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const MOD_WIN: u32 = 0x0008;

pub struct GlobalHotkey {
    active: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl GlobalHotkey {
    pub fn start(spec: &str, callback: impl Fn() + Send + 'static) -> Self {
        let active = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        match parse_hotkey(spec) {
            Ok((modifiers, key)) => {
                #[cfg(target_os = "windows")]
                {
                    let (tx, rx) = mpsc::channel::<(u32, Option<String>)>();
                    let thread_active = active.clone();
                    let thread_error = error.clone();
                    let thread = std::thread::Builder::new()
                        .name("aurora-hotkey".into())
                        .spawn(move || {
                            run_windows_hotkey(
                                modifiers,
                                key,
                                callback,
                                thread_active,
                                thread_error,
                                tx,
                            );
                        });
                    match thread {
                        Ok(thread) => {
                            let (thread_id, start_error) = rx
                                .recv_timeout(Duration::from_secs(3))
                                .unwrap_or_else(|_| (0, Some("全局快捷键线程启动超时".into())));
                            if let Some(message) = start_error {
                                *error.lock().expect("hotkey error poisoned") = Some(message);
                            }
                            return Self {
                                active,
                                error,
                                thread_id,
                                thread: Some(thread),
                            };
                        }
                        Err(err) => {
                            *error.lock().expect("hotkey error poisoned") =
                                Some(format!("无法启动全局快捷键线程：{err}"));
                        }
                    }
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let _ = (modifiers, key, callback);
                    *error.lock().expect("hotkey error poisoned") =
                        Some("当前平台暂不支持全局快捷键".into());
                }
            }
            Err(message) => {
                *error.lock().expect("hotkey error poisoned") = Some(message);
            }
        }
        Self {
            active,
            error,
            thread_id: 0,
            thread: None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().expect("hotkey error poisoned").clone()
    }
}

impl Drop for GlobalHotkey {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Relaxed);
        #[cfg(target_os = "windows")]
        if self.thread_id != 0 {
            use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
            unsafe {
                PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(target_os = "windows")]
fn run_windows_hotkey(
    modifiers: u32,
    key: u32,
    callback: impl Fn() + Send + 'static,
    active: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    ready: mpsc::Sender<(u32, Option<String>)>,
) {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

    let thread_id = unsafe { GetCurrentThreadId() };
    let registered = unsafe { RegisterHotKey(std::ptr::null_mut(), HOTKEY_ID, modifiers, key) };
    if registered == 0 {
        let message = format!("快捷键注册失败：{}", std::io::Error::last_os_error());
        *error.lock().expect("hotkey error poisoned") = Some(message.clone());
        let _ = ready.send((thread_id, Some(message)));
        return;
    }
    active.store(true, Ordering::Relaxed);
    let _ = ready.send((thread_id, None));

    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
        if result <= 0 {
            break;
        }
        if message.message == WM_HOTKEY && message.wParam as i32 == HOTKEY_ID {
            callback();
        }
    }
    active.store(false, Ordering::Relaxed);
    unsafe {
        UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID);
    }
}

pub fn parse_hotkey(spec: &str) -> Result<(u32, u32), String> {
    let parts: Vec<&str> = spec
        .split('+')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() < 2 {
        return Err("全局快捷键格式应为 Ctrl+Alt+Shift+A".into());
    }
    let mut modifiers = 0_u32;
    for part in &parts[..parts.len() - 1] {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= MOD_CONTROL,
            "alt" => modifiers |= MOD_ALT,
            "shift" => modifiers |= MOD_SHIFT,
            "win" | "super" | "meta" | "cmd" => modifiers |= MOD_WIN,
            other => return Err(format!("不支持的修饰键：{other}")),
        }
    }
    if modifiers == 0 {
        return Err("全局快捷键至少需要一个修饰键（Ctrl / Alt / Shift / Win）".into());
    }
    let key = parse_key(parts[parts.len() - 1])?;
    Ok((modifiers, key))
}

fn parse_key(token: &str) -> Result<u32, String> {
    let upper = token.to_ascii_uppercase();
    let key = match upper.as_str() {
        "SPACE" => 0x20,
        "TAB" => 0x09,
        "ENTER" | "RETURN" => 0x0D,
        "ESC" | "ESCAPE" => 0x1B,
        "BACKSPACE" => 0x08,
        "DELETE" | "DEL" => 0x2E,
        "INSERT" | "INS" => 0x2D,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" | "PGUP" => 0x21,
        "PAGEDOWN" | "PGDN" => 0x22,
        "UP" | "ARROWUP" => 0x26,
        "DOWN" | "ARROWDOWN" => 0x28,
        "LEFT" | "ARROWLEFT" => 0x25,
        "RIGHT" | "ARROWRIGHT" => 0x27,
        "PRINTSCREEN" | "PRTSC" => 0x2C,
        "PAUSE" => 0x13,
        _ => {
            if upper.len() == 1 {
                let ch = upper.as_bytes()[0];
                if ch.is_ascii_alphabetic() || ch.is_ascii_digit() {
                    ch as u32
                } else {
                    return Err(format!("不支持的按键：{token}"));
                }
            } else if let Some(number) = upper.strip_prefix('F') {
                let number: u32 = number
                    .parse()
                    .map_err(|_| format!("不支持的按键：{token}"))?;
                if (1..=24).contains(&number) {
                    0x70 + number - 1
                } else {
                    return Err(format!("功能键超出范围：{token}"));
                }
            } else {
                return Err(format!("不支持的按键：{token}"));
            }
        }
    };
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_shortcut() {
        let (modifiers, key) = parse_hotkey("Ctrl+Alt+Shift+A").unwrap();
        assert_eq!(modifiers, MOD_CONTROL | MOD_ALT | MOD_SHIFT);
        assert_eq!(key, 0x41);
    }

    #[test]
    fn parses_function_keys_and_aliases() {
        let (modifiers, key) = parse_hotkey("Win+F12").unwrap();
        assert_eq!(modifiers, MOD_WIN);
        assert_eq!(key, 0x7B);
        assert!(parse_hotkey("A").is_err());
        assert!(parse_hotkey("Ctrl+Unknown").is_err());
    }
}
