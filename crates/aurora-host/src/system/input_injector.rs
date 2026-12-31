//! 跨平台键鼠输入注入器（对应 Java 工程中的 `infrastructure.system` 层）。

use anyhow::{bail, Result}; // 引入模块 anyhow::
use aurora_proto::proto::{KeyEvent, MouseButton, MouseEventKind}; // 引入模块 aurora_proto::proto::
#[cfg(not(windows))] // 条件编译属性
use enigo::Coordinate; // 引入模块 enigo::Coordinate
use enigo::{Axis, Button, Direction, Enigo, Key, Keyboard, Mouse, Settings}; // 引入模块 enigo::

/// 控制端滚轮增量以滚动步长为单位；限制单次事件的最大处理量。
const MAX_WHEEL_DELTA: i32 = 2_400; // 定义常量 MAX_WHEEL_DELTA

pub struct InputInjector { // 定义结构体 InputInjector
    enigo: Enigo, // 字段/参数 enigo
    enabled: bool, // 字段/参数 enabled
    keys_down: Vec<String>, // 字段/参数 keys_down
    buttons_down: [bool; 3], // 字段/参数 buttons_down
    /// 在 Windows 上将事件转发给提权助手进程，使输入能够作用于管理员窗口（任务管理器、属性对话框等）。
    /// 当进程已提权、功能已禁用或当前平台不支持该桥接时为 `None`。
    #[cfg(windows)] // 条件编译属性
    admin: Option<crate::system::elevated::AdminBridge>, // 字段/参数 admin
} // 结束代码块

impl InputInjector { // 实现方法或特征
    /// `allow_admin` 用于挂接在进程启动阶段预先拉起的 UAC 助手，绝不会在运行期路径中发起提权请求。
    pub fn new(enabled: bool, allow_admin: bool) -> Result<Self> { // 定义公开函数 new
        crate::system::platform::become_dpi_aware(); // 字段/参数 crate
        #[cfg(not(windows))] // 条件编译属性
        let _ = allow_admin; // 绑定变量 _
        let enigo = Enigo::new(&Settings { // 绑定变量 enigo
            // macOS 权限授权已在启动阶段由 `permissions` 统一收集。
            // 设为 false 可确保应用运行期间被控端会话重连时不会再次弹窗。
            open_prompt_to_get_permissions: false, // 字段/参数 open_prompt_to_get_permissions
            ..Settings::default() // 链式调用
        }) // 结束代码块
        .map_err(|err| anyhow::anyhow!("无法初始化输入注入: {err:?}"))?; // 错误处理与转换
        Ok(Self { // 返回成功结果
            enigo, // 传入或列举 enigo
            enabled, // 传入或列举 enabled
            keys_down: Vec::new(), // 字段/参数 keys_down
            buttons_down: [false; 3], // 字段/参数 buttons_down
            #[cfg(windows)] // 条件编译属性
            admin: (enabled && allow_admin) // 字段/参数 admin
                .then(crate::system::elevated::AdminBridge::existing) // 调用方法 then
                .flatten(), // 调用方法 flatten
        }) // 结束代码块
    } // 结束代码块

    pub fn set_enabled(&mut self, enabled: bool) { // 定义公开函数 set_enabled
        if self.enabled && !enabled { // 条件判断
            self.release_all(); // 调用 release_all
        } // 结束代码块
        self.enabled = enabled; // 赋值 self.enabled
    } // 结束代码块

    /// Windows 下若无需转发到提权助手，则 `SetCursorPos` 为微秒级非阻塞调用，
    /// 可直接在异步任务上执行而无需 `block_in_place`。
    pub fn is_direct_pointer(&self) -> bool { // 定义公开函数 is_direct_pointer
        #[cfg(windows)] // 条件编译属性
        { // 开始代码块
            self.admin.is_none() // 执行语句
        } // 结束代码块
        #[cfg(not(windows))] // 条件编译属性
        { // 开始代码块
            false // 布尔常量值
        } // 结束代码块
    } // 结束代码块

    pub fn pointer(&mut self, x: i32, y: i32) -> Result<()> { // 定义公开函数 pointer
        if !self.enabled { // 条件判断
            return Ok(()); // 返回结果
        } // 结束代码块
        #[cfg(windows)] // 条件编译属性
        if let Some(admin) = self.admin.as_mut() { // 模式匹配条件分支
            if admin.forward(&crate::system::elevated::AdminEvent::Pointer { x, y }) { // 条件判断
                return Ok(()); // 返回结果
            } // 结束代码块
        } // 结束代码块
        // enigo 的绝对移动仅按主显示器归一化坐标，导致缩放屏或副屏落点错误。
        // SetCursorPos 可直接使用 `map_to_screen` 生成的虚拟桌面物理坐标。
        #[cfg(windows)] // 条件编译属性
        { // 开始代码块
            use windows_sys::Win32::UI::WindowsAndMessaging::SetCursorPos; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...

            if unsafe { SetCursorPos(x, y) } == 0 { // 条件判断
                bail!("鼠标移动失败: SetCursorPos({x}, {y})"); // 立即返回错误
            } // 结束代码块
            return Ok(()); // 返回结果
        } // 结束代码块
        #[cfg(not(windows))] // 条件编译属性
        { // 开始代码块
            self.enigo // 执行语句
                .move_mouse(x, y, Coordinate::Abs) // 调用方法 move_mouse
                .map_err(|err| anyhow::anyhow!("鼠标移动失败: {err:?}"))?; // 错误处理与转换
            Ok(()) // 返回成功结果
        } // 结束代码块
    } // 结束代码块

    pub fn button(&mut self, button: MouseButton, action: MouseEventKind) -> Result<()> { // 定义公开函数 button
        if !self.enabled { // 条件判断
            return Ok(()); // 返回结果
        } // 结束代码块
        #[cfg(windows)] // 条件编译属性
        if let Some(admin) = self.admin.as_mut() { // 模式匹配条件分支
            if admin.forward(&crate::system::elevated::AdminEvent::Button { button, action }) { // 条件判断
                return Ok(()); // 返回结果
            } // 结束代码块
        } // 结束代码块
        let index = match button { // 绑定变量 index
            MouseButton::Left => 0, // 匹配分支处理
            MouseButton::Right => 1, // 匹配分支处理
            MouseButton::Middle => 2, // 匹配分支处理
        }; // 结束代码块
        let button = match button { // 绑定变量 button
            MouseButton::Left => Button::Left, // 匹配分支处理
            MouseButton::Right => Button::Right, // 匹配分支处理
            MouseButton::Middle => Button::Middle, // 匹配分支处理
        }; // 结束代码块
        match action { // 模式匹配分支
            MouseEventKind::Down => { // 匹配分支处理
                if self.buttons_down[index] { // 条件判断
                    return Ok(()); // 返回结果
                } // 结束代码块
            } // 结束代码块
            MouseEventKind::Up => {} // 匹配分支处理
        } // 结束代码块
        let direction = match action { // 绑定变量 direction
            MouseEventKind::Down => Direction::Press, // 匹配分支处理
            MouseEventKind::Up => Direction::Release, // 匹配分支处理
        }; // 结束代码块
        self.enigo // 执行语句
            .button(button, direction) // 调用方法 button
            .map_err(|err| anyhow::anyhow!("鼠标按键失败: {err:?}"))?; // 错误处理与转换
        // 仅记录注入成功的事件，避免瞬时失败污染去重状态并吞掉后续所有事件。
        self.buttons_down[index] = matches!(action, MouseEventKind::Down); // 赋值 self.buttons_down[index]
        Ok(()) // 返回成功结果
    } // 结束代码块

    pub fn wheel(&mut self, horizontal: i32, vertical: i32) -> Result<()> { // 定义公开函数 wheel
        if !self.enabled { // 条件判断
            return Ok(()); // 返回结果
        } // 结束代码块
        #[cfg(windows)] // 条件编译属性
        if let Some(admin) = self.admin.as_mut() { // 模式匹配条件分支
            if admin.forward(&crate::system::elevated::AdminEvent::Wheel { // 条件判断
                horizontal, // 传入或列举 horizontal
                vertical, // 传入或列举 vertical
            }) { // 执行语句
                return Ok(()); // 返回结果
            } // 结束代码块
        } // 结束代码块
        if !wheel_delta_allowed(horizontal, vertical) { // 条件判断
            bail!("滚轮增量超出范围"); // 立即返回错误
        } // 结束代码块
        if vertical != 0 { // 条件判断
            self.enigo // 执行语句
                .scroll(vertical, Axis::Vertical) // 调用方法 scroll
                .map_err(|err| anyhow::anyhow!("滚轮失败: {err:?}"))?; // 错误处理与转换
        } // 结束代码块
        if horizontal != 0 { // 条件判断
            self.enigo // 执行语句
                .scroll(horizontal, Axis::Horizontal) // 调用方法 scroll
                .map_err(|err| anyhow::anyhow!("横向滚轮失败: {err:?}"))?; // 错误处理与转换
        } // 结束代码块
        Ok(()) // 返回成功结果
    } // 结束代码块

    pub fn key(&mut self, event: &KeyEvent) -> Result<()> { // 定义公开函数 key
        if !self.enabled { // 条件判断
            return Ok(()); // 返回结果
        } // 结束代码块
        #[cfg(windows)] // 条件编译属性
        if let Some(admin) = self.admin.as_mut() { // 模式匹配条件分支
            if admin.forward(&crate::system::elevated::AdminEvent::Key(event.clone())) { // 条件判断
                return Ok(()); // 返回结果
            } // 结束代码块
        } // 结束代码块
        match event { // 模式匹配分支
            KeyEvent::Text { text } => { // 匹配分支处理
                if text.len() > 4096 { // 条件判断
                    bail!("文本输入过长"); // 立即返回错误
                } // 结束代码块
                self.enigo // 执行语句
                    .text(text) // 调用方法 text
                    .map_err(|err| anyhow::anyhow!("文本输入失败: {err:?}"))?; // 错误处理与转换
            } // 结束代码块
            KeyEvent::Down { key } => match self.keys_down.iter().any(|held| held == key) { // 匹配分支处理
                true => return Ok(()), // 匹配分支处理
                false => { // 匹配分支处理
                    let parsed = parse_key(key)?; // 绑定变量 parsed
                    self.enigo // 执行语句
                        .key(parsed, Direction::Press) // 调用方法 key
                        .map_err(|err| anyhow::anyhow!("按键注入失败: {err:?}"))?; // 错误处理与转换
                    self.keys_down.push(key.clone()); // 执行语句
                } // 结束代码块
            }, // 结束代码块
            KeyEvent::Up { key } => { // 匹配分支处理
                let parsed = parse_key(key)?; // 绑定变量 parsed
                self.enigo // 执行语句
                    .key(parsed, Direction::Release) // 调用方法 key
                    .map_err(|err| anyhow::anyhow!("按键注入失败: {err:?}"))?; // 错误处理与转换
                self.keys_down.retain(|held| held != key); // 执行语句
            } // 结束代码块
        } // 结束代码块
        Ok(()) // 返回成功结果
    } // 结束代码块

    /// 释放本注入器记录的所有处于按下状态的按键与鼠标按钮。
    ///
    /// 在禁用输入或会话结束时调用，确保断开连接后被控端不会残留按住的 Ctrl 或卡住的鼠标键。
    fn release_all(&mut self) { // 定义函数 release_all
        let held: Vec<_> = self.keys_down.drain(..).collect(); // 绑定变量 held
        for key in held { // 遍历循环
            let _ = self.key(&KeyEvent::Up { key }); // 绑定变量 _
        } // 结束代码块
        for index in 0..self.buttons_down.len() { // 遍历循环
            if !self.buttons_down[index] { // 条件判断
                continue; // 跳过本轮继续循环
            } // 结束代码块
            let button = [MouseButton::Left, MouseButton::Right, MouseButton::Middle][index]; // 绑定变量 button
            if self.button(button, MouseEventKind::Up).is_ok() { // 条件判断
                self.buttons_down[index] = false; // 赋值 self.buttons_down[index]
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl Drop for InputInjector { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        if self.enabled { // 条件判断
            self.release_all(); // 调用 release_all
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn wheel_delta_allowed(horizontal: i32, vertical: i32) -> bool { // 定义函数 wheel_delta_allowed
    horizontal.unsigned_abs() <= MAX_WHEEL_DELTA as u32 // 执行语句
        && vertical.unsigned_abs() <= MAX_WHEEL_DELTA as u32 // 执行语句
} // 结束代码块

fn parse_key(code: &str) -> Result<Key> { // 定义函数 parse_key
    let key = match code { // 绑定变量 key
        "ArrowDown" => Key::DownArrow, // 匹配分支处理
        "ArrowLeft" => Key::LeftArrow, // 匹配分支处理
        "ArrowRight" => Key::RightArrow, // 匹配分支处理
        "ArrowUp" => Key::UpArrow, // 匹配分支处理
        "Escape" => Key::Escape, // 匹配分支处理
        "Tab" => Key::Tab, // 匹配分支处理
        "Backspace" => Key::Backspace, // 匹配分支处理
        "Enter" | "NumpadEnter" => Key::Return, // 匹配分支处理
        "Insert" => { // 匹配分支处理
            #[cfg(target_os = "macos")] // 条件编译属性
            { // 开始代码块
                Key::Help // 执行语句
            } // 结束代码块
            #[cfg(not(target_os = "macos"))] // 条件编译属性
            { // 开始代码块
                Key::Insert // 执行语句
            } // 结束代码块
        } // 结束代码块
        "Delete" => Key::Delete, // 匹配分支处理
        "Home" => Key::Home, // 匹配分支处理
        "End" => Key::End, // 匹配分支处理
        "PageUp" => Key::PageUp, // 匹配分支处理
        "PageDown" => Key::PageDown, // 匹配分支处理
        "Space" => Key::Space, // 匹配分支处理
        "Minus" => punctuation_key('-', 0xBD, 0x1B), // 匹配分支处理
        "Equal" => punctuation_key('=', 0xBB, 0x18), // 匹配分支处理
        "BracketLeft" => punctuation_key('[', 0xDB, 0x21), // 匹配分支处理
        "BracketRight" => punctuation_key(']', 0xDD, 0x1E), // 匹配分支处理
        "Backslash" => punctuation_key('\\', 0xDC, 0x2A), // 匹配分支处理
        "Semicolon" => punctuation_key(';', 0xBA, 0x29), // 匹配分支处理
        "Quote" => punctuation_key('\'', 0xDE, 0x27), // 匹配分支处理
        "Comma" => punctuation_key(',', 0xBC, 0x2B), // 匹配分支处理
        "Period" => punctuation_key('.', 0xBE, 0x2F), // 匹配分支处理
        "Slash" => punctuation_key('/', 0xBF, 0x2C), // 匹配分支处理
        "Backquote" => punctuation_key('`', 0xC0, 0x32), // 匹配分支处理
        "ControlLeft" | "ControlRight" => Key::Control, // 匹配分支处理
        "ShiftLeft" | "ShiftRight" => Key::Shift, // 匹配分支处理
        "AltLeft" | "AltRight" => Key::Alt, // 匹配分支处理
        "MetaLeft" | "MetaRight" => Key::Meta, // 匹配分支处理
        "CapsLock" => Key::CapsLock, // 匹配分支处理
        _ => { // 匹配分支处理
            if let Some(letter) = code.strip_prefix("Key") { // 模式匹配条件分支
                let mut chars = letter.chars(); // 声明可变变量 chars
                let Some(ch) = chars.next() else { // 绑定变量 Some
                    bail!("无效字母键"); // 立即返回错误
                }; // 结束代码块
                if !ch.is_ascii_alphabetic() || chars.next().is_some() { // 条件判断
                    bail!("无效字母键"); // 立即返回错误
                } // 结束代码块
                Key::Unicode(ch.to_ascii_lowercase()) // 执行语句
            } else if let Some(digit) = code.strip_prefix("Digit") { // 否则若满足条件
                let mut chars = digit.chars(); // 声明可变变量 chars
                let Some(ch) = chars.next() else { // 绑定变量 Some
                    bail!("无效数字键"); // 立即返回错误
                }; // 结束代码块
                if !ch.is_ascii_digit() || chars.next().is_some() { // 条件判断
                    bail!("无效数字键"); // 立即返回错误
                } // 结束代码块
                Key::Unicode(ch) // 执行语句
            } else if code.starts_with('F') { // 否则若满足条件
                let n: u8 = code[1..] // 绑定变量 n
                    .parse() // 调用方法 parse
                    .map_err(|_| anyhow::anyhow!("无效功能键"))?; // 错误处理与转换
                match n { // 模式匹配分支
                    1 => Key::F1, // 匹配分支处理
                    2 => Key::F2, // 匹配分支处理
                    3 => Key::F3, // 匹配分支处理
                    4 => Key::F4, // 匹配分支处理
                    5 => Key::F5, // 匹配分支处理
                    6 => Key::F6, // 匹配分支处理
                    7 => Key::F7, // 匹配分支处理
                    8 => Key::F8, // 匹配分支处理
                    9 => Key::F9, // 匹配分支处理
                    10 => Key::F10, // 匹配分支处理
                    11 => Key::F11, // 匹配分支处理
                    12 => Key::F12, // 匹配分支处理
                    _ => bail!("不支持的功能键 {code}"), // 匹配分支处理
                } // 结束代码块
            } else if let Some(hex) = code.strip_prefix("Virtual") { // 否则若满足条件
                if !cfg!(windows) { // 条件判断
                    bail!("Virtual 键码仅用于 Windows 被控端"); // 立即返回错误
                } // 结束代码块
                let value = // 绑定变量 value
                    u16::from_str_radix(hex, 16).map_err(|_| anyhow::anyhow!("无效虚拟键码"))?; // 字段/参数 u16
                if value == 0 || value > 0xFF { // 条件判断
                    bail!("虚拟键码超出范围"); // 立即返回错误
                } // 结束代码块
                Key::Other(value as u32) // 执行语句
            } else { // 否则分支
                bail!("未知按键 {code}"); // 立即返回错误
            } // 结束代码块
        } // 结束代码块
    }; // 结束代码块
    Ok(key) // 返回成功结果
} // 结束代码块

fn punctuation_key(character: char, windows_vk: u32, macos_keycode: u32) -> Key { // 定义函数 punctuation_key
    match std::env::consts::OS { // 模式匹配分支
        "windows" => Key::Other(windows_vk), // 匹配分支处理
        "macos" => Key::Other(macos_keycode), // 匹配分支处理
        _ => Key::Unicode(character), // 匹配分支处理
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn keys_map_from_w3c_codes() { // 定义函数 keys_map_from_w3c_codes
        assert!(matches!(parse_key("KeyA").unwrap(), Key::Unicode('a'))); // 断言校验结果
        assert!(matches!(parse_key("Digit7").unwrap(), Key::Unicode('7'))); // 断言校验结果
        assert!(matches!(parse_key("F12").unwrap(), Key::F12)); // 断言校验结果
        assert!(matches!(parse_key("Enter").unwrap(), Key::Return)); // 断言校验结果
        assert!(parse_key("KeyAA").is_err()); // 断言校验结果
        assert!(parse_key("Key1").is_err()); // 断言校验结果
        assert!(parse_key("Digit77").is_err()); // 断言校验结果
        assert!(parse_key("DigitA").is_err()); // 断言校验结果
        assert!(parse_key("Copy").is_err()); // 断言校验结果
        assert!(parse_key("").is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn punctuation_uses_the_host_platform_key_codes() { // 定义函数 punctuation_uses_the_host_platform_key_codes
        let (slash, quote) = match std::env::consts::OS { // 解构绑定变量
            "windows" => (Key::Other(0xBF), Key::Other(0xDE)), // 匹配分支处理
            "macos" => (Key::Other(0x2C), Key::Other(0x27)), // 匹配分支处理
            _ => (Key::Unicode('/'), Key::Unicode('\'')), // 匹配分支处理
        }; // 结束代码块
        assert_eq!(parse_key("Slash").unwrap(), slash); // 断言校验结果
        assert_eq!(parse_key("Quote").unwrap(), quote); // 断言校验结果
        assert_eq!( // 断言校验结果
            parse_key("Virtual41").ok(), // 调用 parse_key
            cfg!(windows).then_some(Key::Other(0x41)) // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn oversized_wheel_deltas_are_rejected() { // 定义函数 oversized_wheel_deltas_are_rejected
        assert!(wheel_delta_allowed(120, -240)); // 断言校验结果
        assert!(wheel_delta_allowed(MAX_WHEEL_DELTA, -MAX_WHEEL_DELTA)); // 断言校验结果
        assert!(!wheel_delta_allowed(MAX_WHEEL_DELTA + 1, 0)); // 断言校验结果
        assert!(!wheel_delta_allowed(0, MAX_WHEEL_DELTA + 1)); // 断言校验结果
        assert!(!wheel_delta_allowed(i32::MIN, 0)); // 断言校验结果
    } // 结束代码块
} // 结束代码块
