//! 非 Windows 平台的安全桌面桥接空桩实现（对应 Java 工程中的 `infrastructure.system` 层）。

use anyhow::{bail, Result}; // 引入模块 anyhow::
use aurora_proto::proto::{KeyEvent, MouseButton, MouseEventKind}; // 引入模块 aurora_proto::proto::

#[derive(Debug, Clone, Copy)] // 派生常用特征实现
pub(crate) struct ScreenRect { // 定义结构体 ScreenRect
    pub left: i32, // 字段/参数 left
    pub top: i32, // 字段/参数 top
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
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

pub(crate) struct SecureBridge; // 定义结构体 SecureBridge

impl SecureBridge { // 实现方法或特征
    pub(crate) fn connect( // 定义公开函数 connect
        _rect: ScreenRect, // 字段/参数 _rect
        _fps: u8, // 字段/参数 _fps
        _events: tokio::sync::mpsc::Sender<SecureEvent>, // 字段/参数 _events
    ) -> Result<Self> { // 执行语句
        bail!("Windows secure desktop is unavailable on this platform") // 立即返回错误
    } // 结束代码块

    pub(crate) fn pointer(&self, _x: i32, _y: i32) -> bool { // 定义公开函数 pointer
        false // 布尔常量值
    } // 结束代码块

    pub(crate) fn button(&self, _button: MouseButton, _action: MouseEventKind) -> bool { // 定义公开函数 button
        false // 布尔常量值
    } // 结束代码块

    pub(crate) fn wheel(&self, _horizontal: i32, _vertical: i32) -> bool { // 定义公开函数 wheel
        false // 布尔常量值
    } // 结束代码块

    pub(crate) fn key(&self, _event: &KeyEvent) -> bool { // 定义公开函数 key
        false // 布尔常量值
    } // 结束代码块
} // 结束代码块

pub(crate) fn request_startup(_enabled: bool) {} // 定义公开函数 request_startup

pub(crate) fn install_if_missing() -> Result<()> { // 定义公开函数 install_if_missing
    Ok(()) // 返回成功结果
} // 结束代码块
