//! 非 Windows 平台的安全桌面桥接空桩实现（对应 Java 工程中的 `infrastructure.system` 层）。

use anyhow::{bail, Result};
use aurora_common::proto::{KeyEvent, MouseButton, MouseEventKind};

#[derive(Debug, Clone, Copy)]
pub(crate) struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

pub(crate) enum SecureEvent {
    Frame {
        timestamp_ms: u64,
        width: u32,
        height: u32,
        jpeg: Vec<u8>,
    },
    Cursor {
        x: i32,
        y: i32,
        visible: bool,
    },
    Error(String),
}

pub(crate) struct SecureBridge;

impl SecureBridge {
    pub(crate) fn connect(
        _rect: ScreenRect,
        _fps: u8,
        _events: tokio::sync::mpsc::Sender<SecureEvent>,
    ) -> Result<Self> {
        bail!("Windows secure desktop is unavailable on this platform")
    }

    pub(crate) fn pointer(&self, _x: i32, _y: i32) -> bool {
        false
    }

    pub(crate) fn button(&self, _button: MouseButton, _action: MouseEventKind) -> bool {
        false
    }

    pub(crate) fn wheel(&self, _horizontal: i32, _vertical: i32) -> bool {
        false
    }

    pub(crate) fn key(&self, _event: &KeyEvent) -> bool {
        false
    }
}

pub(crate) fn request_startup(_enabled: bool) {}

pub(crate) fn install_if_missing() -> Result<()> {
    Ok(())
}
