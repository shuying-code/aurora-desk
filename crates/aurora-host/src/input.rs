use anyhow::{bail, Result};
use aurora_proto::{KeyEvent, MouseButton, MouseEventKind};
#[cfg(not(windows))]
use enigo::Coordinate;
use enigo::{Axis, Button, Direction, Enigo, Key, Keyboard, Mouse, Settings};

/// Controller wheel deltas are scroll steps. Bound the amount of work per event.
const MAX_WHEEL_DELTA: i32 = 2_400;

pub struct InputInjector {
    enigo: Enigo,
    enabled: bool,
    keys_down: Vec<String>,
    buttons_down: [bool; 3],
    /// On Windows, forwards events to an elevated helper process so input
    /// reaches administrator windows (Task Manager, property dialogs, …).
    /// `None` when the process is already elevated, the feature is disabled
    /// or the bridge is not supported on this platform.
    #[cfg(windows)]
    admin: Option<crate::elevated::AdminBridge>,
}

impl InputInjector {
    /// `allow_admin` attaches the UAC helper that was pre-started during
    /// process startup. It never requests elevation from the runtime path.
    pub fn new(enabled: bool, allow_admin: bool) -> Result<Self> {
        crate::platform::become_dpi_aware();
        #[cfg(not(windows))]
        let _ = allow_admin;
        let enigo = Enigo::new(&Settings {
            // macOS consent was collected by `permissions` during startup.
            // Setting this to false keeps input creation prompt-free even if
            // a host session reconnects while the app is running.
            open_prompt_to_get_permissions: false,
            ..Settings::default()
        })
        .map_err(|err| anyhow::anyhow!("无法初始化输入注入: {err:?}"))?;
        Ok(Self {
            enigo,
            enabled,
            keys_down: Vec::new(),
            buttons_down: [false; 3],
            #[cfg(windows)]
            admin: (enabled && allow_admin)
                .then(crate::elevated::AdminBridge::existing)
                .flatten(),
        })
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled && !enabled {
            self.release_all();
        }
        self.enabled = enabled;
    }

    pub fn pointer(&mut self, x: i32, y: i32) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(admin) = self.admin.as_mut() {
            if admin.forward(&crate::elevated::AdminEvent::Pointer { x, y }) {
                return Ok(());
            }
        }
        // enigo's absolute move normalizes the point against the primary
        // monitor only, so scaled or secondary monitors land at the wrong
        // place. SetCursorPos takes the physical virtual-desktop coordinate
        // produced by `map_to_screen` directly.
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::SetCursorPos;

            if unsafe { SetCursorPos(x, y) } == 0 {
                bail!("鼠标移动失败: SetCursorPos({x}, {y})");
            }
            return Ok(());
        }
        #[cfg(not(windows))]
        {
            self.enigo
                .move_mouse(x, y, Coordinate::Abs)
                .map_err(|err| anyhow::anyhow!("鼠标移动失败: {err:?}"))?;
            Ok(())
        }
    }

    pub fn button(&mut self, button: MouseButton, action: MouseEventKind) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(admin) = self.admin.as_mut() {
            if admin.forward(&crate::elevated::AdminEvent::Button { button, action }) {
                return Ok(());
            }
        }
        let index = match button {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
        };
        let button = match button {
            MouseButton::Left => Button::Left,
            MouseButton::Right => Button::Right,
            MouseButton::Middle => Button::Middle,
        };
        match action {
            MouseEventKind::Down => {
                if self.buttons_down[index] {
                    return Ok(());
                }
            }
            MouseEventKind::Up => {}
        }
        let direction = match action {
            MouseEventKind::Down => Direction::Press,
            MouseEventKind::Up => Direction::Release,
        };
        self.enigo
            .button(button, direction)
            .map_err(|err| anyhow::anyhow!("鼠标按键失败: {err:?}"))?;
        // Track only successful injections so a transient failure cannot
        // poison the dedupe state and swallow every later event.
        self.buttons_down[index] = matches!(action, MouseEventKind::Down);
        Ok(())
    }

    pub fn wheel(&mut self, horizontal: i32, vertical: i32) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(admin) = self.admin.as_mut() {
            if admin.forward(&crate::elevated::AdminEvent::Wheel {
                horizontal,
                vertical,
            }) {
                return Ok(());
            }
        }
        if !wheel_delta_allowed(horizontal, vertical) {
            bail!("滚轮增量超出范围");
        }
        if vertical != 0 {
            self.enigo
                .scroll(vertical, Axis::Vertical)
                .map_err(|err| anyhow::anyhow!("滚轮失败: {err:?}"))?;
        }
        if horizontal != 0 {
            self.enigo
                .scroll(horizontal, Axis::Horizontal)
                .map_err(|err| anyhow::anyhow!("横向滚轮失败: {err:?}"))?;
        }
        Ok(())
    }

    pub fn key(&mut self, event: &KeyEvent) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(admin) = self.admin.as_mut() {
            if admin.forward(&crate::elevated::AdminEvent::Key(event.clone())) {
                return Ok(());
            }
        }
        match event {
            KeyEvent::Text { text } => {
                if text.len() > 4096 {
                    bail!("文本输入过长");
                }
                self.enigo
                    .text(text)
                    .map_err(|err| anyhow::anyhow!("文本输入失败: {err:?}"))?;
            }
            KeyEvent::Down { key } => match self.keys_down.iter().any(|held| held == key) {
                true => return Ok(()),
                false => {
                    let parsed = parse_key(key)?;
                    self.enigo
                        .key(parsed, Direction::Press)
                        .map_err(|err| anyhow::anyhow!("按键注入失败: {err:?}"))?;
                    self.keys_down.push(key.clone());
                }
            },
            KeyEvent::Up { key } => {
                let parsed = parse_key(key)?;
                self.enigo
                    .key(parsed, Direction::Release)
                    .map_err(|err| anyhow::anyhow!("按键注入失败: {err:?}"))?;
                self.keys_down.retain(|held| held != key);
            }
        }
        Ok(())
    }

    /// Releases every held key and button tracked by this injector.
    ///
    /// Called when input gets disabled or when the session ends, so a
    /// disconnect can never leave Ctrl held or a mouse button stuck on the
    /// host machine.
    fn release_all(&mut self) {
        let held: Vec<_> = self.keys_down.drain(..).collect();
        for key in held {
            let _ = self.key(&KeyEvent::Up { key });
        }
        for index in 0..self.buttons_down.len() {
            if !self.buttons_down[index] {
                continue;
            }
            let button = [MouseButton::Left, MouseButton::Right, MouseButton::Middle][index];
            if self.button(button, MouseEventKind::Up).is_ok() {
                self.buttons_down[index] = false;
            }
        }
    }
}

impl Drop for InputInjector {
    fn drop(&mut self) {
        if self.enabled {
            self.release_all();
        }
    }
}

fn wheel_delta_allowed(horizontal: i32, vertical: i32) -> bool {
    horizontal.unsigned_abs() <= MAX_WHEEL_DELTA as u32
        && vertical.unsigned_abs() <= MAX_WHEEL_DELTA as u32
}

fn parse_key(code: &str) -> Result<Key> {
    let key = match code {
        "ArrowDown" => Key::DownArrow,
        "ArrowLeft" => Key::LeftArrow,
        "ArrowRight" => Key::RightArrow,
        "ArrowUp" => Key::UpArrow,
        "Escape" => Key::Escape,
        "Tab" => Key::Tab,
        "Backspace" => Key::Backspace,
        "Enter" | "NumpadEnter" => Key::Return,
        "Insert" => {
            #[cfg(target_os = "macos")]
            {
                Key::Help
            }
            #[cfg(not(target_os = "macos"))]
            {
                Key::Insert
            }
        }
        "Delete" => Key::Delete,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Space" => Key::Space,
        "Minus" => punctuation_key('-', 0xBD, 0x1B),
        "Equal" => punctuation_key('=', 0xBB, 0x18),
        "BracketLeft" => punctuation_key('[', 0xDB, 0x21),
        "BracketRight" => punctuation_key(']', 0xDD, 0x1E),
        "Backslash" => punctuation_key('\\', 0xDC, 0x2A),
        "Semicolon" => punctuation_key(';', 0xBA, 0x29),
        "Quote" => punctuation_key('\'', 0xDE, 0x27),
        "Comma" => punctuation_key(',', 0xBC, 0x2B),
        "Period" => punctuation_key('.', 0xBE, 0x2F),
        "Slash" => punctuation_key('/', 0xBF, 0x2C),
        "Backquote" => punctuation_key('`', 0xC0, 0x32),
        "ControlLeft" | "ControlRight" => Key::Control,
        "ShiftLeft" | "ShiftRight" => Key::Shift,
        "AltLeft" | "AltRight" => Key::Alt,
        "MetaLeft" | "MetaRight" => Key::Meta,
        "CapsLock" => Key::CapsLock,
        _ => {
            if let Some(letter) = code.strip_prefix("Key") {
                let mut chars = letter.chars();
                let Some(ch) = chars.next() else {
                    bail!("无效字母键");
                };
                if !ch.is_ascii_alphabetic() || chars.next().is_some() {
                    bail!("无效字母键");
                }
                Key::Unicode(ch.to_ascii_lowercase())
            } else if let Some(digit) = code.strip_prefix("Digit") {
                let mut chars = digit.chars();
                let Some(ch) = chars.next() else {
                    bail!("无效数字键");
                };
                if !ch.is_ascii_digit() || chars.next().is_some() {
                    bail!("无效数字键");
                }
                Key::Unicode(ch)
            } else if code.starts_with('F') {
                let n: u8 = code[1..]
                    .parse()
                    .map_err(|_| anyhow::anyhow!("无效功能键"))?;
                match n {
                    1 => Key::F1,
                    2 => Key::F2,
                    3 => Key::F3,
                    4 => Key::F4,
                    5 => Key::F5,
                    6 => Key::F6,
                    7 => Key::F7,
                    8 => Key::F8,
                    9 => Key::F9,
                    10 => Key::F10,
                    11 => Key::F11,
                    12 => Key::F12,
                    _ => bail!("不支持的功能键 {code}"),
                }
            } else if let Some(hex) = code.strip_prefix("Virtual") {
                if !cfg!(windows) {
                    bail!("Virtual 键码仅用于 Windows 被控端");
                }
                let value =
                    u16::from_str_radix(hex, 16).map_err(|_| anyhow::anyhow!("无效虚拟键码"))?;
                if value == 0 || value > 0xFF {
                    bail!("虚拟键码超出范围");
                }
                Key::Other(value as u32)
            } else {
                bail!("未知按键 {code}");
            }
        }
    };
    Ok(key)
}

fn punctuation_key(character: char, windows_vk: u32, macos_keycode: u32) -> Key {
    match std::env::consts::OS {
        "windows" => Key::Other(windows_vk),
        "macos" => Key::Other(macos_keycode),
        _ => Key::Unicode(character),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_from_w3c_codes() {
        assert!(matches!(parse_key("KeyA").unwrap(), Key::Unicode('a')));
        assert!(matches!(parse_key("Digit7").unwrap(), Key::Unicode('7')));
        assert!(matches!(parse_key("F12").unwrap(), Key::F12));
        assert!(matches!(parse_key("Enter").unwrap(), Key::Return));
        assert!(parse_key("KeyAA").is_err());
        assert!(parse_key("Key1").is_err());
        assert!(parse_key("Digit77").is_err());
        assert!(parse_key("DigitA").is_err());
        assert!(parse_key("Copy").is_err());
        assert!(parse_key("").is_err());
    }

    #[test]
    fn punctuation_uses_the_host_platform_key_codes() {
        let (slash, quote) = match std::env::consts::OS {
            "windows" => (Key::Other(0xBF), Key::Other(0xDE)),
            "macos" => (Key::Other(0x2C), Key::Other(0x27)),
            _ => (Key::Unicode('/'), Key::Unicode('\'')),
        };
        assert_eq!(parse_key("Slash").unwrap(), slash);
        assert_eq!(parse_key("Quote").unwrap(), quote);
        assert_eq!(
            parse_key("Virtual41").ok(),
            cfg!(windows).then_some(Key::Other(0x41))
        );
    }

    #[test]
    fn oversized_wheel_deltas_are_rejected() {
        assert!(wheel_delta_allowed(120, -240));
        assert!(wheel_delta_allowed(MAX_WHEEL_DELTA, -MAX_WHEEL_DELTA));
        assert!(!wheel_delta_allowed(MAX_WHEEL_DELTA + 1, 0));
        assert!(!wheel_delta_allowed(0, MAX_WHEEL_DELTA + 1));
        assert!(!wheel_delta_allowed(i32::MIN, 0));
    }
}
