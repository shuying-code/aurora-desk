//! 本地配置、最近连接与凭据持久化仓储（对应 Java 工程中的 `com.aurora.client.repository` 包）。

use std::path::PathBuf; // 引入模块 std::path::PathBuf

use serde::{Deserialize, Serialize}; // 引入模块 serde::

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum UiMaterial { // 定义枚举 UiMaterial
    #[default] // 标记默认枚举分支
    StarMist, // 构造或分支 StarMist
    Mica, // 构造或分支 Mica
    Solid, // 构造或分支 Solid
} // 结束代码块

impl UiMaterial { // 实现方法或特征
    pub const ALL: [Self; 3] = [Self::StarMist, Self::Mica, Self::Solid]; // 定义常量 ALL

    pub fn label(self) -> &'static str { // 定义公开函数 label
        match self { // 模式匹配分支
            Self::StarMist => "星雾", // 匹配分支处理
            Self::Mica => "云母", // 匹配分支处理
            Self::Solid => "纯色", // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 客户端界面外框的视觉语言。它与窗口级材质相互独立，
/// 因此每套皮肤均可与 Mica 或 Solid 自由组合。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
pub enum UiSkin { // 定义枚举 UiSkin
    StarMist, // 构造或分支 StarMist
    #[default] // 标记默认枚举分支
    FrostGlass, // 构造或分支 FrostGlass
} // 结束代码块

impl UiSkin { // 实现方法或特征
    pub const ALL: [Self; 2] = [Self::StarMist, Self::FrostGlass]; // 定义常量 ALL

    pub fn label(self) -> &'static str { // 定义公开函数 label
        match self { // 模式匹配分支
            Self::StarMist => "星雾玻璃", // 匹配分支处理
            Self::FrostGlass => "霜镜科技", // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn short_label(self) -> &'static str { // 定义公开函数 short_label
        match self { // 模式匹配分支
            Self::StarMist => "星雾", // 匹配分支处理
            Self::FrostGlass => "霜镜", // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn detail(self) -> &'static str { // 定义公开函数 detail
        match self { // 模式匹配分支
            Self::StarMist => "深空星雾 · 极光柔光 · 圆润玻璃", // 匹配分支处理
            Self::FrostGlass => "透明磨砂 · 精密网格 · 冷冽科技", // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 全链路唯一的画面档位：原画质。
///
/// 客户端与服务端都不再提供清晰度/分辨率选项：画面始终按显示器原生
/// 分辨率传输，JPEG 压缩质量固定为最高档，只有帧率在
/// [`MIN_TARGET_FPS`]..=[`MAX_TARGET_FPS`] 之间可选。
pub const ORIGINAL_QUALITY: u8 = 95; // 定义常量 ORIGINAL_QUALITY
pub const ORIGINAL_MAX_WIDTH: u32 = 7680; // 定义常量 ORIGINAL_MAX_WIDTH
pub const MIN_TARGET_FPS: u8 = 30; // 定义常量 MIN_TARGET_FPS
pub const MAX_TARGET_FPS: u8 = 120; // 定义常量 MAX_TARGET_FPS

#[derive(Debug, Clone, Serialize, Deserialize)] // 派生常用特征实现
#[serde(default)] // 序列化/反序列化属性
pub struct Settings { // 定义结构体 Settings
    pub relay_url: String, // 字段/参数 relay_url
    /// 留空则禁用可选的 UDP P2P 数据面。
    pub p2p_server: String, // 字段/参数 p2p_server
    /// 在客户端重启后保留当前共享会话码与密码。
    #[serde(default)] // 序列化/反序列化属性
    pub keep_share_session: bool, // 字段/参数 keep_share_session
    /// 仅在启用 `keep_share_session` 时保存在本地。
    #[serde(default)] // 序列化/反序列化属性
    pub share_code: String, // 字段/参数 share_code
    /// 仅在启用 `keep_share_session` 时保存在本地。
    #[serde(default)] // 序列化/反序列化属性
    pub share_password: String, // 字段/参数 share_password
    pub display_name: String, // 字段/参数 display_name
    pub quality: u8, // 字段/参数 quality
    pub max_width: u32, // 字段/参数 max_width
    pub target_fps: u8, // 字段/参数 target_fps
    pub auto_reconnect: bool, // 字段/参数 auto_reconnect
    pub allow_input: bool, // 字段/参数 allow_input
    /// Windows：程序启动时请求一次 UAC，预启动管理员输入助手，以获得对
    /// 任务管理器等管理员窗口的键鼠控制。运行期间不再重复请求。
    #[serde(default = "default_true")] // 序列化/反序列化属性
    pub elevate_input: bool, // 字段/参数 elevate_input
    pub allow_clipboard_text: bool, // 字段/参数 allow_clipboard_text
    pub allow_clipboard_image: bool, // 字段/参数 allow_clipboard_image
    pub allow_file_transfer: bool, // 字段/参数 allow_file_transfer
    pub file_download_dir: String, // 字段/参数 file_download_dir
    pub file_share_dir: String, // 字段/参数 file_share_dir
    pub file_receive_quota_gb: u32, // 字段/参数 file_receive_quota_gb
    /// 客户端启动时即启动被控引擎（从而允许被控制）。默认开启。
    #[serde(default = "default_start_host_on_launch")] // 序列化/反序列化属性
    pub start_host_on_launch: bool, // 字段/参数 start_host_on_launch
    pub dark_theme: bool, // 字段/参数 dark_theme
    pub run_in_background: bool, // 字段/参数 run_in_background
    pub web_ui_enabled: bool, // 字段/参数 web_ui_enabled
    pub web_ui_port: u16, // 字段/参数 web_ui_port
    pub global_hotkey: String, // 字段/参数 global_hotkey
    /// 注册桌面应用在用户登录时自动启动（隐藏至托盘）。默认关闭。
    pub launch_at_login: bool, // 字段/参数 launch_at_login
    /// 显示包含显隐窗口、共享控制与退出操作的系统托盘图标。
    pub tray_enabled: bool, // 字段/参数 tray_enabled
    pub ui_material: UiMaterial, // 字段/参数 ui_material
    pub ui_skin: UiSkin, // 字段/参数 ui_skin
} // 结束代码块

impl Default for Settings { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            relay_url: String::new(), // 字段/参数 relay_url
            p2p_server: String::new(), // 字段/参数 p2p_server
            keep_share_session: false, // 字段/参数 keep_share_session
            share_code: String::new(), // 字段/参数 share_code
            share_password: String::new(), // 字段/参数 share_password
            display_name: default_device_name(), // 字段/参数 display_name
            quality: ORIGINAL_QUALITY, // 字段/参数 quality
            max_width: ORIGINAL_MAX_WIDTH, // 字段/参数 max_width
            target_fps: 60, // 字段/参数 target_fps
            auto_reconnect: true, // 字段/参数 auto_reconnect
            allow_input: true, // 字段/参数 allow_input
            elevate_input: true, // 字段/参数 elevate_input
            allow_clipboard_text: true, // 字段/参数 allow_clipboard_text
            allow_clipboard_image: true, // 字段/参数 allow_clipboard_image
            allow_file_transfer: true, // 字段/参数 allow_file_transfer
            file_download_dir: crate::contract::default_download_dir().display().to_string(), // 字段/参数 file_download_dir
            file_share_dir: String::new(), // 字段/参数 file_share_dir
            file_receive_quota_gb: 16, // 字段/参数 file_receive_quota_gb
            start_host_on_launch: true, // 字段/参数 start_host_on_launch
            dark_theme: true, // 字段/参数 dark_theme
            run_in_background: true, // 字段/参数 run_in_background
            web_ui_enabled: true, // 字段/参数 web_ui_enabled
            web_ui_port: crate::contract::DEFAULT_WEB_UI_PORT, // 字段/参数 web_ui_port
            global_hotkey: crate::contract::DEFAULT_GLOBAL_HOTKEY.into(), // 字段/参数 global_hotkey
            launch_at_login: false, // 字段/参数 launch_at_login
            tray_enabled: true, // 字段/参数 tray_enabled
            ui_material: UiMaterial::StarMist, // 字段/参数 ui_material
            ui_skin: UiSkin::FrostGlass, // 字段/参数 ui_skin
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl Settings { // 实现方法或特征
    pub fn load() -> Self { // 定义公开函数 load
        let Some(path) = settings_path() else { // 绑定变量 Some
            return Self::default(); // 返回结果
        }; // 结束代码块
        let mut settings = match std::fs::read(&path) { // 声明可变变量 settings
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|err| { // 返回成功结果
                log::warn!("settings ignored: {err}"); // 字段/参数 log
                Self::default() // 执行语句
            }), // 执行语句
            Err(_) => Self::default(), // 返回错误结果
        }; // 结束代码块
        settings.clamp(); // 执行语句
        settings.normalize_relay_host(); // 执行语句
        settings // 执行语句
    } // 结束代码块

    pub fn save(&self) { // 定义公开函数 save
        let Some(path) = settings_path() else { // 绑定变量 Some
            return; // 返回结果
        }; // 结束代码块
        if let Some(parent) = path.parent() { // 模式匹配条件分支
            let _ = std::fs::create_dir_all(parent); // 绑定变量 _
        } // 结束代码块
        match serde_json::to_vec_pretty(self) { // 模式匹配分支
            Ok(bytes) => { // 返回成功结果
                if let Err(err) = std::fs::write(&path, bytes) { // 模式匹配条件分支
                    log::warn!("could not save settings: {err}"); // 字段/参数 log
                } // 结束代码块
            } // 结束代码块
            Err(err) => log::warn!("could not encode settings: {err}"), // 返回错误结果
        } // 结束代码块
    } // 结束代码块

    pub fn clamp(&mut self) { // 定义公开函数 clamp
        self.quality = ORIGINAL_QUALITY; // 赋值 self.quality
        self.max_width = ORIGINAL_MAX_WIDTH; // 赋值 self.max_width
        self.target_fps = self.target_fps.clamp(MIN_TARGET_FPS, MAX_TARGET_FPS); // 赋值 self.target_fps
        // 共享选项不再提供 UI 开关：所有共享能力默认且强制开启。
        self.allow_input = true; // 赋值 self.allow_input
        self.elevate_input = true; // 赋值 self.elevate_input
        self.allow_clipboard_text = true; // 赋值 self.allow_clipboard_...
        self.allow_clipboard_image = true; // 赋值 self.allow_clipboard_...
        self.allow_file_transfer = true; // 赋值 self.allow_file_transfer
        self.relay_url = self.relay_url.trim().to_string(); // 赋值 self.relay_url
        if !self.keep_share_session { // 条件判断
            self.share_code.clear(); // 执行语句
            self.share_password.clear(); // 执行语句
        } // 结束代码块
        if self.display_name.trim().is_empty() { // 条件判断
            self.display_name = default_device_name(); // 赋值 self.display_name
        } // 结束代码块
        self.p2p_server = self.p2p_server.trim().to_string(); // 赋值 self.p2p_server
        self.file_download_dir = self.file_download_dir.trim().to_string(); // 赋值 self.file_download_dir
        if self.file_download_dir.is_empty() { // 条件判断
            self.file_download_dir = crate::contract::default_download_dir().display().to_string(); // 赋值 self.file_download_dir
        } // 结束代码块
        self.file_share_dir = self.file_share_dir.trim().to_string(); // 赋值 self.file_share_dir
        self.file_receive_quota_gb = self.file_receive_quota_gb.clamp(1, 1024); // 赋值 self.file_receive_quo...
        if self.web_ui_port != 0 { // 条件判断
            self.web_ui_port = self.web_ui_port.clamp(1024, 65535); // 赋值 self.web_ui_port
        } // 结束代码块
        self.global_hotkey = self.global_hotkey.trim().to_string(); // 赋值 self.global_hotkey
        if self.global_hotkey.is_empty() { // 条件判断
            self.global_hotkey = crate::contract::DEFAULT_GLOBAL_HOTKEY.into(); // 赋值 self.global_hotkey
        } // 结束代码块
    } // 结束代码块

    /// 仅存储中继服务器主机地址（IP 或域名）。
    ///
    /// 客户端仅向用户询问中继 IP；协议、端口及 `/ws` 路径由
    /// [`aurora_common::proto::DEFAULT_PORT`]（同时也是中继默认监听端口）推导。
    /// 加载时会规范化旧值，但会保留显式的 `wss://` 端点，避免 TLS 反向代理
    /// 部署被静默降级为明文。
    pub fn normalize_relay_host(&mut self) { // 定义公开函数 normalize_relay_host
        let trimmed = self.relay_url.trim(); // 绑定变量 trimmed
        if trimmed.is_empty() { // 条件判断
            self.relay_url.clear(); // 执行语句
            return; // 返回结果
        } // 结束代码块
        if trimmed.starts_with("wss://") || trimmed.starts_with("https://") { // 条件判断
            self.relay_url = trimmed.to_string(); // 赋值 self.relay_url
            return; // 返回结果
        } // 结束代码块
        self.relay_url = crate::contract::relay_host_only(trimmed); // 赋值 self.relay_url
    } // 结束代码块
} // 结束代码块

fn default_start_host_on_launch() -> bool { // 定义函数 default_start_host_on_launch
    true // 布尔常量值
} // 结束代码块

fn default_true() -> bool { // 定义函数 default_true
    true // 布尔常量值
} // 结束代码块

fn default_device_name() -> String { // 定义函数 default_device_name
    let host = std::env::var("COMPUTERNAME") // 绑定变量 host
        .or_else(|_| std::env::var("HOSTNAME")) // 调用方法 or_else
        .unwrap_or_else(|_| "Aurora Desk".into()); // 调用方法 unwrap_or_else
    format!("{host} · {}", std::env::consts::OS) // 格式化字符串
} // 结束代码块

fn settings_path() -> Option<PathBuf> { // 定义函数 settings_path
    #[cfg(target_os = "windows")] // 条件编译属性
    { // 开始代码块
        let base = std::env::var_os("APPDATA")?; // 绑定变量 base
        Some(PathBuf::from(base).join("AuroraDesk").join("settings.json")) // 构造有值选项
    } // 结束代码块
    #[cfg(target_os = "macos")] // 条件编译属性
    { // 开始代码块
        let home = std::env::var_os("HOME")?; // 绑定变量 home
        Some( // 构造有值选项
            PathBuf::from(home) // 执行语句
                .join("Library") // 调用方法 join
                .join("Application Support") // 调用方法 join
                .join("AuroraDesk") // 调用方法 join
                .join("settings.json"), // 调用方法 join
        ) // 结束代码块
    } // 结束代码块
    #[cfg(all(unix, not(target_os = "macos")))] // 条件编译属性
    { // 开始代码块
        let base = std::env::var_os("XDG_CONFIG_HOME") // 绑定变量 base
            .map(PathBuf::from) // 映射转换值
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?; // 调用方法 or_else
        Some(base.join("aurora-desk").join("settings.json")) // 构造有值选项
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn defaults_are_safe_and_valid() { // 定义函数 defaults_are_safe_and_valid
        let mut settings = Settings::default(); // 声明可变变量 settings
        settings.clamp(); // 执行语句
        assert_eq!(settings.quality, ORIGINAL_QUALITY); // 断言校验结果
        assert_eq!(settings.max_width, ORIGINAL_MAX_WIDTH); // 断言校验结果
        assert!(!settings.display_name.trim().is_empty()); // 断言校验结果
        assert!(settings.allow_input); // 断言校验结果
        assert!(settings.allow_clipboard_text); // 断言校验结果
        assert_eq!(settings.file_receive_quota_gb, 16); // 断言校验结果
        assert!(settings.run_in_background); // 断言校验结果
        assert!(settings.web_ui_enabled); // 断言校验结果
        assert_eq!(settings.web_ui_port, crate::contract::DEFAULT_WEB_UI_PORT); // 断言校验结果
        assert!(!settings.global_hotkey.trim().is_empty()); // 断言校验结果
        assert!(settings.allow_clipboard_image); // 断言校验结果
        assert!(settings.allow_file_transfer); // 断言校验结果
        assert!(settings.start_host_on_launch); // 断言校验结果
        assert!(!settings.launch_at_login); // 断言校验结果
        assert!(settings.tray_enabled); // 断言校验结果
        assert_eq!(settings.ui_material, UiMaterial::StarMist); // 断言校验结果
        assert_eq!(settings.ui_skin, UiSkin::FrostGlass); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn out_of_range_values_are_clamped() { // 定义函数 out_of_range_values_are_clamped
        let mut settings = Settings { // 声明可变变量 settings
            quality: 255, // 字段/参数 quality
            max_width: 800, // 字段/参数 max_width
            target_fps: 10, // 字段/参数 target_fps
            file_receive_quota_gb: 5000, // 字段/参数 file_receive_quota_gb
            relay_url: " ".into(), // 字段/参数 relay_url
            display_name: " ".into(), // 字段/参数 display_name
            web_ui_port: 80, // 字段/参数 web_ui_port
            global_hotkey: " ".into(), // 字段/参数 global_hotkey
            ..Settings::default() // 链式调用
        }; // 结束代码块
        settings.clamp(); // 执行语句
        assert_eq!(settings.quality, ORIGINAL_QUALITY); // 断言校验结果
        assert_eq!(settings.max_width, ORIGINAL_MAX_WIDTH); // 断言校验结果
        assert_eq!(settings.target_fps, MIN_TARGET_FPS); // 断言校验结果
        settings.target_fps = 240; // 赋值 settings.target_fps
        settings.clamp(); // 执行语句
        assert_eq!(settings.target_fps, MAX_TARGET_FPS); // 断言校验结果
        assert_eq!(settings.file_receive_quota_gb, 1024); // 断言校验结果
        assert_eq!(settings.web_ui_port, 1024); // 断言校验结果
        assert!(!settings.display_name.trim().is_empty()); // 断言校验结果
        assert_eq!( // 断言校验结果
            settings.global_hotkey, // 执行语句
            crate::contract::DEFAULT_GLOBAL_HOTKEY // 字段/参数 crate
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn legacy_clipboard_flag_is_ignored() { // 定义函数 legacy_clipboard_flag_is_ignored
        let settings: Settings = serde_json::from_str(r#"{"allow_clipboard":true}"#).unwrap(); // 绑定变量 settings
        // `allow_clipboard` 是已移除的配置键；改用分方向默认值。
        assert_eq!( // 断言校验结果
            settings.allow_clipboard_text, // 执行语句
            Settings::default().allow_clipboard_text // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn legacy_settings_default_to_frost_glass() { // 定义函数 legacy_settings_default_to_frost_glass
        let settings: Settings = serde_json::from_str(r#"{"quality":72}"#).unwrap(); // 绑定变量 settings
        assert_eq!(settings.ui_material, UiMaterial::StarMist); // 断言校验结果
        assert_eq!(settings.ui_skin, UiSkin::FrostGlass); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn material_serialization_is_stable() { // 定义函数 material_serialization_is_stable
        assert_eq!( // 断言校验结果
            serde_json::to_string(&UiMaterial::StarMist).unwrap(), // 字段/参数 serde_json
            r#""star_mist""# // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            serde_json::to_string(&UiMaterial::Mica).unwrap(), // 字段/参数 serde_json
            r#""mica""# // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            serde_json::to_string(&UiMaterial::Solid).unwrap(), // 字段/参数 serde_json
            r#""solid""# // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn relay_host_is_stored_without_scheme_or_port() { // 定义函数 relay_host_is_stored_without_scheme_or_port
        let mut settings = Settings { // 声明可变变量 settings
            relay_url: "ws://192.168.1.10:8765/ws".into(), // 字段/参数 relay_url
            ..Settings::default() // 链式调用
        }; // 结束代码块
        settings.clamp(); // 执行语句
        settings.normalize_relay_host(); // 执行语句
        assert_eq!(settings.relay_url, "192.168.1.10"); // 断言校验结果

        settings.relay_url = " 192.168.1.10:18765 ".into(); // 赋值 settings.relay_url
        settings.clamp(); // 执行语句
        settings.normalize_relay_host(); // 执行语句
        assert_eq!(settings.relay_url, "192.168.1.10"); // 断言校验结果

        // 保留显式的安全端点以兼容 TLS 反向代理。
        settings.relay_url = "wss://relay.example.com/ws".into(); // 赋值 settings.relay_url
        settings.normalize_relay_host(); // 执行语句
        assert_eq!(settings.relay_url, "wss://relay.example.com/ws"); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn skin_serialization_is_stable() { // 定义函数 skin_serialization_is_stable
        assert_eq!( // 断言校验结果
            serde_json::to_string(&UiSkin::StarMist).unwrap(), // 字段/参数 serde_json
            r#""star_mist""# // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            serde_json::to_string(&UiSkin::FrostGlass).unwrap(), // 字段/参数 serde_json
            r#""frost_glass""# // 执行语句
        ); // 执行语句
        let settings: Settings = serde_json::from_str(r#"{"ui_skin":"frost_glass"}"#).unwrap(); // 绑定变量 settings
        assert_eq!(settings.ui_skin, UiSkin::FrostGlass); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn default_video_settings_are_original_quality() { // 定义函数 default_video_settings_are_original_quality
        let settings = Settings::default(); // 绑定变量 settings
        assert_eq!(settings.quality, ORIGINAL_QUALITY); // 断言校验结果
        assert_eq!(settings.max_width, ORIGINAL_MAX_WIDTH); // 断言校验结果
        assert!((MIN_TARGET_FPS..=MAX_TARGET_FPS).contains(&settings.target_fps)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn persistent_share_session_defaults_off_and_roundtrips() { // 定义函数 persistent_share_session_defaults_off_and_roundtrips
        let settings = Settings::default(); // 绑定变量 settings
        assert!(!settings.keep_share_session); // 断言校验结果
        assert!(settings.share_code.is_empty()); // 断言校验结果
        assert!(settings.share_password.is_empty()); // 断言校验结果

        let settings: Settings = serde_json::from_str( // 绑定变量 settings
            r#"{"keep_share_session":true,"share_code":"ABC-DEF-GHJ","share_password":"Abcdef1234567890"}"#, // 执行语句
        ) // 结束代码块
        .unwrap(); // 提取结果值
        assert!(settings.keep_share_session); // 断言校验结果
        assert_eq!(settings.share_code, "ABC-DEF-GHJ"); // 断言校验结果
        assert_eq!(settings.share_password, "Abcdef1234567890"); // 断言校验结果

        let mut settings = settings; // 声明可变变量 settings
        settings.clamp(); // 执行语句
        assert_eq!(settings.share_code, "ABC-DEF-GHJ"); // 断言校验结果
        assert_eq!(settings.share_password, "Abcdef1234567890"); // 断言校验结果

        settings.keep_share_session = false; // 赋值 settings.keep_share_s...
        settings.clamp(); // 执行语句
        assert!(settings.share_code.is_empty()); // 断言校验结果
        assert!(settings.share_password.is_empty()); // 断言校验结果
    } // 结束代码块
} // 结束代码块
