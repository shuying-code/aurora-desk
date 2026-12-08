//! System tray icon for the desktop client.
//!
//! The tray mirrors the essential lifecycle actions (show/hide, share,
//! quit) so the app remains controllable while its native window is hidden
//! in the background.

use std::sync::mpsc::{Receiver, TryRecvError};

use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    Icon, TrayIcon, TrayIconBuilder,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    HideWindow,
    ToggleWindow,
    ShareStart,
    ShareStop,
    ShareRegenerate,
    Quit,
}

pub struct Tray {
    actions: Option<Receiver<TrayAction>>,
    _icon: Option<TrayIcon>,
    _menu: Option<Menu>,
}

impl Tray {
    pub fn create() -> Option<Self> {
        let (sender, actions) = std::sync::mpsc::channel();
        let menu = Menu::new();
        let show = MenuItem::new("显示 Aurora Desk", true, None);
        let hide = MenuItem::new("隐藏窗口", true, None);
        let share = MenuItem::new("开始共享", true, None);
        let share_stop = MenuItem::new("停止共享", true, None);
        let share_new = MenuItem::new("重新生成会话码", true, None);
        let quit = MenuItem::new("彻底退出", true, None);
        menu.append_items(&[&show, &hide, &share, &share_stop, &share_new, &quit])
            .ok()?;

        let show_id = show.id().clone();
        let hide_id = hide.id().clone();
        let share_id = share.id().clone();
        let share_stop_id = share_stop.id().clone();
        let share_new_id = share_new.id().clone();
        let quit_id = quit.id().clone();
        MenuEvent::set_event_handler(Some(Box::new(move |event: MenuEvent| {
            let action = if event.id() == &show_id {
                TrayAction::ShowWindow
            } else if event.id() == &hide_id {
                TrayAction::HideWindow
            } else if event.id() == &share_id {
                TrayAction::ShareStart
            } else if event.id() == &share_stop_id {
                TrayAction::ShareStop
            } else if event.id() == &share_new_id {
                TrayAction::ShareRegenerate
            } else if event.id() == &quit_id {
                TrayAction::Quit
            } else {
                TrayAction::ToggleWindow
            };
            let _ = sender.send(action);
        })));

        let icon = build_icon();
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_tooltip("Aurora Desk")
            .with_icon(icon)
            .build()
            .ok()?;
        Some(Self {
            actions: Some(actions),
            _icon: Some(tray),
            _menu: Some(menu),
        })
    }

    pub fn try_recv(&self) -> Result<TrayAction, TryRecvError> {
        match &self.actions {
            Some(actions) => actions.try_recv(),
            None => Err(TryRecvError::Disconnected),
        }
    }
}

/// A 32x32 radial "aurora" gradient drawn directly into an RGBA buffer so no
/// binary icon assets are needed.
fn build_icon() -> Icon {
    let size = 32_u32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - size as f32 / 2.0;
            let dy = y as f32 - size as f32 / 2.0;
            let distance = (dx * dx + dy * dy).sqrt() / (size as f32 / 2.0);
            let angle = dy.atan2(dx);
            let green = ((angle + std::f32::consts::PI) / (2.0 * std::f32::consts::PI) * 255.0)
                .clamp(0.0, 255.0) as u8;
            let red = (160.0 * (1.0 - distance)).clamp(0.0, 255.0) as u8;
            let alpha = ((1.0 - distance).clamp(0.15, 1.0) * 255.0) as u8;
            rgba.extend_from_slice(&[red, green, (210.0 * (1.0 - distance)) as u8, alpha]);
        }
    }
    Icon::from_rgba(rgba, size, size).expect("icon buffer is well-formed")
}
