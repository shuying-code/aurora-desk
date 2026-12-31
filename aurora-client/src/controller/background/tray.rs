//! 系统托盘菜单控制器（对应 Java 工程中的 `com.aurora.client.controller.background` 包）。
//!
//! 桌面客户端系统托盘图标：镜像核心生命周期操作（显隐窗口、共享控制、退出），
//! 使原生窗口隐藏到后台时应用仍可操控。

use std::sync::mpsc::{self, Receiver}; // 引入模块 std::sync::mpsc::
use std::sync::{Arc, Mutex}; // 引入模块 std::sync::

use tray_icon::{ // 引入模块 tray_icon::
    menu::{Menu, MenuEvent, MenuItem}, // 字段/参数 menu
    Icon, TrayIcon, TrayIconBuilder, // 构造或分支 Icon
}; // 结束代码块

pub use aurora_client_core::contract::TrayAction; // 引入模块 aurora_client_core::contract::TrayAction

/// 对 [tray_icon] 的薄封装。菜单事件通过平台回调转发至进程本地通道，
/// 以便 egui 事件循环无需轮询全局菜单通道即可消费。[MenuEvent] 的处理函数
/// 是进程全局的，因此每个进程只应存在一个 [Tray] 实例。
pub struct Tray { // 定义结构体 Tray
    _icon: Option<TrayIcon>, // 字段/参数 _icon
    _menu: Option<Menu>, // 字段/参数 _menu
    events: Receiver<TrayAction>, // 字段/参数 events
} // 结束代码块

impl Tray { // 实现方法或特征
    pub fn create(repaint: impl Fn() + Send + Sync + 'static) -> Option<Self> { // 定义公开函数 create
        let menu = Menu::new(); // 绑定变量 menu
        let show = MenuItem::new("显示 Aurora Desk", true, None); // 绑定变量 show
        let hide = MenuItem::new("隐藏窗口", true, None); // 绑定变量 hide
        let share = MenuItem::new("查看被控状态", true, None); // 绑定变量 share
        let share_new = MenuItem::new("重新生成会话码", true, None); // 绑定变量 share_new
        let quit = MenuItem::new("彻底退出", true, None); // 绑定变量 quit
        menu.append_items(&[&show, &hide, &share, &share_new, &quit]) // 执行语句
            .ok()?; // 调用方法 ok

        let icon = build_icon(); // 绑定变量 icon
        let tray = TrayIconBuilder::new() // 绑定变量 tray
            .with_menu(Box::new(menu.clone())) // 调用方法 with_menu
            .with_tooltip("Aurora Desk") // 调用方法 with_tooltip
            .with_icon(icon) // 调用方法 with_icon
            .build() // 调用方法 build
            .ok()?; // 调用方法 ok
        let show_id = show.id().clone(); // 绑定变量 show_id
        let hide_id = hide.id().clone(); // 绑定变量 hide_id
        let share_id = share.id().clone(); // 绑定变量 share_id
        let share_new_id = share_new.id().clone(); // 绑定变量 share_new_id
        let quit_id = quit.id().clone(); // 绑定变量 quit_id
        let (event_tx, event_rx) = mpsc::channel(); // 解构绑定变量
        let event_tx = Arc::new(Mutex::new(event_tx)); // 绑定变量 event_tx
        let repaint = Arc::new(repaint); // 绑定变量 repaint
        // 原生菜单运行自带的模态循环，结束后 winit 可能保持空闲。
        // 显式唤醒 egui，确保排队的托盘操作得到及时处理。
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| { // 执行语句
            log::debug!("tray menu event: {}", event.id.0); // 字段/参数 log
            let action = if event.id == show_id { // 绑定变量 action
                Some(TrayAction::ShowWindow) // 构造有值选项
            } else if event.id == hide_id { // 否则若满足条件
                Some(TrayAction::HideWindow) // 构造有值选项
            } else if event.id == share_id { // 否则若满足条件
                Some(TrayAction::ShareStart) // 构造有值选项
            } else if event.id == share_new_id { // 否则若满足条件
                Some(TrayAction::ShareRegenerate) // 构造有值选项
            } else if event.id == quit_id { // 否则若满足条件
                Some(TrayAction::Quit) // 构造有值选项
            } else { // 否则分支
                None // 空选项值
            }; // 结束代码块
            if let Some(action) = action { // 模式匹配条件分支
                if let Ok(tx) = event_tx.lock() { // 模式匹配条件分支
                    let _ = tx.send(action); // 绑定变量 _
                } // 结束代码块
                repaint(); // 调用 repaint
            } // 结束代码块
        })); // 执行语句
        Some(Self { // 构造有值选项
            _icon: Some(tray), // 字段/参数 _icon
            _menu: Some(menu), // 字段/参数 _menu
            events: event_rx, // 字段/参数 events
        }) // 结束代码块
    } // 结束代码块

    /// 返回下一个待处理的托盘操作；队列为空时返回 `None`。
    pub fn try_recv(&self) -> Option<TrayAction> { // 定义公开函数 try_recv
        self.events.try_recv().ok() // 执行语句
    } // 结束代码块
} // 结束代码块

/// 直接绘制到 RGBA 缓冲区的 32x32 径向“极光”渐变图标，无需额外的二进制
/// 图标资源文件。
fn build_icon() -> Icon { // 定义函数 build_icon
    let size = 32_u32; // 绑定变量 size
    let mut rgba = Vec::with_capacity((size * size * 4) as usize); // 声明可变变量 rgba
    for y in 0..size { // 遍历循环
        for x in 0..size { // 遍历循环
            let dx = x as f32 - size as f32 / 2.0; // 绑定变量 dx
            let dy = y as f32 - size as f32 / 2.0; // 绑定变量 dy
            let distance = (dx * dx + dy * dy).sqrt() / (size as f32 / 2.0); // 绑定变量 distance
            let angle = dy.atan2(dx); // 绑定变量 angle
            let green = ((angle + std::f32::consts::PI) / (2.0 * std::f32::consts::PI) * 255.0) // 绑定变量 green
                .clamp(0.0, 255.0) as u8; // 调用方法 clamp
            let red = (160.0 * (1.0 - distance)).clamp(0.0, 255.0) as u8; // 绑定变量 red
            let alpha = ((1.0 - distance).clamp(0.15, 1.0) * 255.0) as u8; // 绑定变量 alpha
            rgba.extend_from_slice(&[red, green, (210.0 * (1.0 - distance)) as u8, alpha]); // 执行语句
        } // 结束代码块
    } // 结束代码块
    Icon::from_rgba(rgba, size, size).expect("icon buffer is well-formed") // 执行语句
} // 结束代码块
