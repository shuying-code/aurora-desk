//! System tray icon for the desktop client.
//!
//! The tray mirrors the essential lifecycle actions (show/hide, share,
//! quit) so the app remains controllable while its native window is hidden
//! in the background.

use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, MenuId},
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

/// Thin wrapper over [tray_icon] that polls [MenuEvent::receiver] directly
/// so every menu click is delivered without relying on the deprecated global
/// handler.
pub struct Tray {
    _icon: Option<TrayIcon>,
    _menu: Option<Menu>,
    show_id: MenuId,
    hide_id: MenuId,
    share_id: MenuId,
    share_new_id: MenuId,
    quit_id: MenuId,
}

impl Tray {
    pub fn create() -> Option<Self> {
        let menu = Menu::new();
        let show = MenuItem::new("显示 Aurora Desk", true, None);
        let hide = MenuItem::new("隐藏窗口", true, None);
        let share = MenuItem::new("查看被控状态", true, None);
        let share_new = MenuItem::new("重新生成会话码", true, None);
        let quit = MenuItem::new("彻底退出", true, None);
        menu.append_items(&[&show, &hide, &share, &share_new, &quit])
            .ok()?;

        let icon = build_icon();
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_tooltip("Aurora Desk")
            .with_icon(icon)
            .build()
            .ok()?;
        Some(Self {
            _icon: Some(tray),
            _menu: Some(menu),
            show_id: show.id().clone(),
            hide_id: hide.id().clone(),
            share_id: share.id().clone(),
            share_new_id: share_new.id().clone(),
            quit_id: quit.id().clone(),
        })
    }

    /// Drain all pending menu events and return the first recognised action,
    /// or `None` when the queue is empty.
    pub fn try_recv(&self) -> Option<TrayAction> {
        loop {
            match MenuEvent::receiver().try_recv() {
                Ok(event) => {
                    if event.id == self.show_id {
                        return Some(TrayAction::ShowWindow);
                    } else if event.id == self.hide_id {
                        return Some(TrayAction::HideWindow);
                    } else if event.id == self.share_id {
                        return Some(TrayAction::ShareStart);
                    } else if event.id == self.share_new_id {
                        return Some(TrayAction::ShareRegenerate);
                    } else if event.id == self.quit_id {
                        return Some(TrayAction::Quit);
                    }
                    // Unknown id — keep draining.
                }
                Err(_) => return None,
            }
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
