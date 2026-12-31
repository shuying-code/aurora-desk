//! 键鼠事件到远程协议事件的映射器（对应 Java 工程中的 `com.aurora.client.controller.gui` 包）。

use aurora_proto::proto::KeyEvent; // 引入模块 aurora_proto::proto::KeyEvent
use egui::{Key, Modifiers}; // 引入模块 egui::

pub fn key_code(key: Key) -> Option<&'static str> { // 定义公开函数 key_code
    Some(match key { // 构造有值选项
        Key::ArrowDown => "ArrowDown", // 匹配分支处理
        Key::ArrowLeft => "ArrowLeft", // 匹配分支处理
        Key::ArrowRight => "ArrowRight", // 匹配分支处理
        Key::ArrowUp => "ArrowUp", // 匹配分支处理
        Key::Escape => "Escape", // 匹配分支处理
        Key::Tab => "Tab", // 匹配分支处理
        Key::Backspace => "Backspace", // 匹配分支处理
        Key::Enter => "Enter", // 匹配分支处理
        Key::Insert => "Insert", // 匹配分支处理
        Key::Delete => "Delete", // 匹配分支处理
        Key::Home => "Home", // 匹配分支处理
        Key::End => "End", // 匹配分支处理
        Key::PageUp => "PageUp", // 匹配分支处理
        Key::PageDown => "PageDown", // 匹配分支处理
        Key::Space => "Space", // 匹配分支处理
        Key::Minus => "Minus", // 匹配分支处理
        Key::Plus | Key::Equals => "Equal", // 匹配分支处理
        Key::Semicolon => "Semicolon", // 匹配分支处理
        Key::Backslash => "Backslash", // 匹配分支处理
        Key::Slash => "Slash", // 匹配分支处理
        Key::OpenBracket => "BracketLeft", // 匹配分支处理
        Key::CloseBracket => "BracketRight", // 匹配分支处理
        Key::Quote => "Quote", // 匹配分支处理
        Key::Comma => "Comma", // 匹配分支处理
        Key::Period => "Period", // 匹配分支处理
        Key::Backtick => "Backquote", // 匹配分支处理
        Key::Num0 => "Digit0", // 匹配分支处理
        Key::Num1 => "Digit1", // 匹配分支处理
        Key::Num2 => "Digit2", // 匹配分支处理
        Key::Num3 => "Digit3", // 匹配分支处理
        Key::Num4 => "Digit4", // 匹配分支处理
        Key::Num5 => "Digit5", // 匹配分支处理
        Key::Num6 => "Digit6", // 匹配分支处理
        Key::Num7 => "Digit7", // 匹配分支处理
        Key::Num8 => "Digit8", // 匹配分支处理
        Key::Num9 => "Digit9", // 匹配分支处理
        Key::A => "KeyA", // 匹配分支处理
        Key::B => "KeyB", // 匹配分支处理
        Key::C => "KeyC", // 匹配分支处理
        Key::D => "KeyD", // 匹配分支处理
        Key::E => "KeyE", // 匹配分支处理
        Key::F => "KeyF", // 匹配分支处理
        Key::G => "KeyG", // 匹配分支处理
        Key::H => "KeyH", // 匹配分支处理
        Key::I => "KeyI", // 匹配分支处理
        Key::J => "KeyJ", // 匹配分支处理
        Key::K => "KeyK", // 匹配分支处理
        Key::L => "KeyL", // 匹配分支处理
        Key::M => "KeyM", // 匹配分支处理
        Key::N => "KeyN", // 匹配分支处理
        Key::O => "KeyO", // 匹配分支处理
        Key::P => "KeyP", // 匹配分支处理
        Key::Q => "KeyQ", // 匹配分支处理
        Key::R => "KeyR", // 匹配分支处理
        Key::S => "KeyS", // 匹配分支处理
        Key::T => "KeyT", // 匹配分支处理
        Key::U => "KeyU", // 匹配分支处理
        Key::V => "KeyV", // 匹配分支处理
        Key::W => "KeyW", // 匹配分支处理
        Key::X => "KeyX", // 匹配分支处理
        Key::Y => "KeyY", // 匹配分支处理
        Key::Z => "KeyZ", // 匹配分支处理
        Key::F1 => "F1", // 匹配分支处理
        Key::F2 => "F2", // 匹配分支处理
        Key::F3 => "F3", // 匹配分支处理
        Key::F4 => "F4", // 匹配分支处理
        Key::F5 => "F5", // 匹配分支处理
        Key::F6 => "F6", // 匹配分支处理
        Key::F7 => "F7", // 匹配分支处理
        Key::F8 => "F8", // 匹配分支处理
        Key::F9 => "F9", // 匹配分支处理
        Key::F10 => "F10", // 匹配分支处理
        Key::F11 => "F11", // 匹配分支处理
        Key::F12 => "F12", // 匹配分支处理
        _ => return None, // 匹配分支处理
    }) // 结束代码块
} // 结束代码块

pub fn is_text_key(key: Key) -> bool { // 定义公开函数 is_text_key
    matches!( // 执行语句
        key, // 传入或列举 key
        Key::Space // 执行语句
            | Key::Minus // 执行语句
            | Key::Plus // 执行语句
            | Key::Equals // 执行语句
            | Key::Colon // 执行语句
            | Key::Comma // 执行语句
            | Key::Period // 执行语句
            | Key::Slash // 执行语句
            | Key::Backslash // 执行语句
            | Key::Semicolon // 执行语句
            | Key::Quote // 执行语句
            | Key::OpenBracket // 执行语句
            | Key::CloseBracket // 执行语句
            | Key::Backtick // 执行语句
            | Key::Questionmark // 执行语句
            | Key::Exclamationmark // 执行语句
            | Key::Pipe // 执行语句
            | Key::OpenCurlyBracket // 执行语句
            | Key::CloseCurlyBracket // 执行语句
            | Key::Num0 // 执行语句
            | Key::Num1 // 执行语句
            | Key::Num2 // 执行语句
            | Key::Num3 // 执行语句
            | Key::Num4 // 执行语句
            | Key::Num5 // 执行语句
            | Key::Num6 // 执行语句
            | Key::Num7 // 执行语句
            | Key::Num8 // 执行语句
            | Key::Num9 // 执行语句
            | Key::A // 执行语句
            | Key::B // 执行语句
            | Key::C // 执行语句
            | Key::D // 执行语句
            | Key::E // 执行语句
            | Key::F // 执行语句
            | Key::G // 执行语句
            | Key::H // 执行语句
            | Key::I // 执行语句
            | Key::J // 执行语句
            | Key::K // 执行语句
            | Key::L // 执行语句
            | Key::M // 执行语句
            | Key::N // 执行语句
            | Key::O // 执行语句
            | Key::P // 执行语句
            | Key::Q // 执行语句
            | Key::R // 执行语句
            | Key::S // 执行语句
            | Key::T // 执行语句
            | Key::U // 执行语句
            | Key::V // 执行语句
            | Key::W // 执行语句
            | Key::X // 执行语句
            | Key::Y // 执行语句
            | Key::Z // 执行语句
    ) // 结束代码块
} // 结束代码块

/// 欧洲键盘布局常将 Ctrl+Alt 用作 AltGr，因此不将其视为快捷键；macOS 下包含 Cmd。
pub fn shortcut_modifier_active(modifiers: Modifiers) -> bool { // 定义公开函数 shortcut_modifier_active
    (modifiers.ctrl && !modifiers.alt) || modifiers.mac_cmd // 执行语句
} // 结束代码块

pub fn key_event_from_key(key: Key, pressed: bool, modifiers: Modifiers) -> Option<KeyEvent> { // 定义公开函数 key_event_from_key
    let code = key_code(key)?; // 绑定变量 code
    if is_text_key(key) && !shortcut_modifier_active(modifiers) { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    Some(if pressed { // 构造有值选项
        KeyEvent::Down { key: code.into() } // 执行语句
    } else { // 否则分支
        KeyEvent::Up { key: code.into() } // 执行语句
    }) // 结束代码块
} // 结束代码块

pub fn modifier_events(old: Modifiers, new: Modifiers) -> Vec<KeyEvent> { // 定义公开函数 modifier_events
    let mut events = Vec::new(); // 声明可变变量 events
    let pairs = [ // 绑定变量 pairs
        ("ControlLeft", old.ctrl, new.ctrl), // 执行语句
        ("ShiftLeft", old.shift, new.shift), // 执行语句
        ("AltLeft", old.alt, new.alt), // 执行语句
        ("MetaLeft", old.mac_cmd, new.mac_cmd), // 执行语句
    ]; // 执行语句
    for (code, was, now) in pairs { // 遍历循环
        if was != now { // 条件判断
            events.push(if now { // 执行语句
                KeyEvent::Down { key: code.into() } // 执行语句
            } else { // 否则分支
                KeyEvent::Up { key: code.into() } // 执行语句
            }); // 结束代码块
        } // 结束代码块
    } // 结束代码块
    events // 执行语句
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn shortcut_keys_are_mapped_to_w3c_codes() { // 定义函数 shortcut_keys_are_mapped_to_w3c_codes
        assert_eq!(key_code(Key::A), Some("KeyA")); // 断言校验结果
        assert_eq!(key_code(Key::Num7), Some("Digit7")); // 断言校验结果
        assert_eq!(key_code(Key::ArrowLeft), Some("ArrowLeft")); // 断言校验结果
        assert_eq!(key_code(Key::F12), Some("F12")); // 断言校验结果
        assert_eq!(key_code(Key::Copy), None); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn printable_shortcuts_emit_down_and_up() { // 定义函数 printable_shortcuts_emit_down_and_up
        let ctrl = Modifiers { // 绑定变量 ctrl
            ctrl: true, // 字段/参数 ctrl
            ..Modifiers::default() // 链式调用
        }; // 结束代码块
        assert_eq!( // 断言校验结果
            key_event_from_key(Key::C, true, ctrl), // 调用 key_event_from_key
            Some(KeyEvent::Down { key: "KeyC".into() }) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            key_event_from_key(Key::C, false, ctrl), // 调用 key_event_from_key
            Some(KeyEvent::Up { key: "KeyC".into() }) // 构造有值选项
        ); // 执行语句
        assert_eq!( // 断言校验结果
            key_event_from_key(Key::ArrowLeft, true, Modifiers::default()), // 调用 key_event_from_key
            Some(KeyEvent::Down { // 构造有值选项
                key: "ArrowLeft".into() // 字段/参数 key
            }) // 结束代码块
        ); // 执行语句
        assert_eq!(key_event_from_key(Key::C, true, Modifiers::default()), None); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn altgr_is_not_treated_as_a_shortcut() { // 定义函数 altgr_is_not_treated_as_a_shortcut
        let altgr = Modifiers { // 绑定变量 altgr
            ctrl: true, // 字段/参数 ctrl
            alt: true, // 字段/参数 alt
            ..Modifiers::default() // 链式调用
        }; // 结束代码块
        assert_eq!(key_event_from_key(Key::C, true, altgr), None); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn modifiers_emit_press_and_release() { // 定义函数 modifiers_emit_press_and_release
        let old = Modifiers::default(); // 绑定变量 old
        let new = Modifiers { // 绑定变量 new
            ctrl: true, // 字段/参数 ctrl
            ..Modifiers::default() // 链式调用
        }; // 结束代码块
        assert_eq!( // 断言校验结果
            modifier_events(old, new), // 调用 modifier_events
            vec![KeyEvent::Down { // 执行语句
                key: "ControlLeft".into() // 字段/参数 key
            }] // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            modifier_events(new, old), // 调用 modifier_events
            vec![KeyEvent::Up { // 执行语句
                key: "ControlLeft".into() // 字段/参数 key
            }] // 执行语句
        ); // 执行语句
    } // 结束代码块
} // 结束代码块
