//! 系统托盘菜单控制器（对应 Java 工程中的 `com.aurora.client.controller.background` 包）。
//!
//! 桌面客户端系统托盘图标：镜像核心生命周期操作（显隐窗口、共享控制、退出），
//! 使原生窗口隐藏到后台时应用仍可操控。

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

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

/// 对 [tray_icon] 的薄封装。菜单事件通过平台回调转发至进程本地通道，
/// 以便 egui 事件循环无需轮询全局菜单通道即可消费。[MenuEvent] 的处理函数
/// 是进程全局的，因此每个进程只应存在一个 [Tray] 实例。
pub struct Tray {
    _icon: Option<TrayIcon>,
    _menu: Option<Menu>,
    events: Receiver<TrayAction>,
}

impl Tray {
    pub fn create(repaint: impl Fn() + Send + Sync + 'static) -> Option<Self> {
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
        let show_id = show.id().clone();
        let hide_id = hide.id().clone();
        let share_id = share.id().clone();
        let share_new_id = share_new.id().clone();
        let quit_id = quit.id().clone();
        let (event_tx, event_rx) = mpsc::channel();
        let event_tx = Arc::new(Mutex::new(event_tx));
        let repaint = Arc::new(repaint);
        // 原生菜单运行自带的模态循环，结束后 winit 可能保持空闲。
        // 显式唤醒 egui，确保排队的托盘操作得到及时处理。
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            log::debug!("tray menu event: {}", event.id.0);
            let action = if event.id == show_id {
                Some(TrayAction::ShowWindow)
            } else if event.id == hide_id {
                Some(TrayAction::HideWindow)
            } else if event.id == share_id {
                Some(TrayAction::ShareStart)
            } else if event.id == share_new_id {
                Some(TrayAction::ShareRegenerate)
            } else if event.id == quit_id {
                Some(TrayAction::Quit)
            } else {
                None
            };
            if let Some(action) = action {
                if let Ok(tx) = event_tx.lock() {
                    let _ = tx.send(action);
                }
                repaint();
            }
        }));
        Some(Self {
            _icon: Some(tray),
            _menu: Some(menu),
            events: event_rx,
        })
    }

    /// 返回下一个待处理的托盘操作；队列为空时返回 `None`。
    pub fn try_recv(&self) -> Option<TrayAction> {
        self.events.try_recv().ok()
    }
}

/// 直接绘制到 RGBA 缓冲区的 32x32 径向“极光”渐变图标，无需额外的二进制
/// 图标资源文件。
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
