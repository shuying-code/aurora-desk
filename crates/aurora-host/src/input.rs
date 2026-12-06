use anyhow::{bail, Result};
use aurora_proto::{KeyEvent, MouseButton, MouseEventKind};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};

/// Windows delivers wheel input in 120-unit notches. Trackpads and high
/// resolution wheels can legitimately send larger deltas, so allow a generous
/// range while rejecting values that would otherwise turn one event into
/// thousands of injected scroll steps.
const MAX_WHEEL_DELTA: i32 = 2_400;

pub struct InputInjector {
    enigo: Enigo,
    enabled: bool,
}

impl InputInjector {
    pub fn new(enabled: bool) -> Result<Self> {
        let enigo = Enigo::new(&Settings::default())
            .map_err(|err| anyhow::anyhow!("无法初始化输入注入: {err:?}"))?;
        Ok(Self { enigo, enabled })
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn pointer(&mut self, x: i32, y: i32) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        self.enigo
            .move_mouse(x, y, Coordinate::Abs)
            .map_err(|err| anyhow::anyhow!("鼠标移动失败: {err:?}"))?;
        Ok(())
    }

    pub fn button(&mut self, button: MouseButton, action: MouseEventKind) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let button = match button {
            MouseButton::Left => Button::Left,
            MouseButton::Right => Button::Right,
            MouseButton::Middle => Button::Middle,
        };
        let direction = match action {
            MouseEventKind::Down => Direction::Press,
            MouseEventKind::Up => Direction::Release,
        };
        self.enigo
            .button(button, direction)
            .map_err(|err| anyhow::anyhow!("鼠标按键失败: {err:?}"))?;
        Ok(())
    }

    pub fn wheel(&mut self, horizontal: i32, vertical: i32) -> Result<()> {
        if !self.enabled {
            return Ok(());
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
        match event {
            KeyEvent::Text { text } => {
                if text.len() > 4096 {
                    bail!("文本输入过长");
                }
                self.enigo
                    .text(text)
                    .map_err(|err| anyhow::anyhow!("文本输入失败: {err:?}"))?;
            }
            KeyEvent::Down { key } | KeyEvent::Up { key } => {
                let key = parse_key(key)?;
                let direction = if matches!(event, KeyEvent::Down { .. }) {
                    Direction::Press
                } else {
                    Direction::Release
                };
                self.enigo
                    .key(key, direction)
                    .map_err(|err| anyhow::anyhow!("按键注入失败: {err:?}"))?;
            }
        }
        Ok(())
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
        "Enter" => Key::Return,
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
        "Minus" => Key::Other(0xBD),
        "Equal" => Key::Other(0xBB),
        "BracketLeft" => Key::Other(0xDB),
        "BracketRight" => Key::Other(0xDD),
        "Backslash" => Key::Other(0xDC),
        "Semicolon" => Key::Other(0xBA),
        "Quote" => Key::Other(0xDE),
        "Comma" => Key::Other(0xBC),
        "Period" => Key::Other(0xBE),
        "Slash" => Key::Other(0xBF),
        "Backquote" => Key::Other(0xC0),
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
    fn oversized_wheel_deltas_are_rejected() {
        assert!(wheel_delta_allowed(120, -240));
        assert!(wheel_delta_allowed(MAX_WHEEL_DELTA, -MAX_WHEEL_DELTA));
        assert!(!wheel_delta_allowed(MAX_WHEEL_DELTA + 1, 0));
        assert!(!wheel_delta_allowed(0, MAX_WHEEL_DELTA + 1));
        assert!(!wheel_delta_allowed(i32::MIN, 0));
    }
}
