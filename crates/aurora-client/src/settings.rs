use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UiMaterial {
    #[default]
    StarMist,
    Mica,
    Solid,
}

impl UiMaterial {
    pub const ALL: [Self; 3] = [Self::StarMist, Self::Mica, Self::Solid];

    pub fn label(self) -> &'static str {
        match self {
            Self::StarMist => "星雾",
            Self::Mica => "云母",
            Self::Solid => "纯色",
        }
    }
}

/// Visual language of the client chrome. This is independent from the
/// window-level material so every skin can be combined with Mica or Solid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UiSkin {
    StarMist,
    #[default]
    FrostGlass,
}

impl UiSkin {
    pub const ALL: [Self; 2] = [Self::StarMist, Self::FrostGlass];

    pub fn label(self) -> &'static str {
        match self {
            Self::StarMist => "星雾玻璃",
            Self::FrostGlass => "霜镜科技",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::StarMist => "星雾",
            Self::FrostGlass => "霜镜",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::StarMist => "深空星雾 · 极光柔光 · 圆润玻璃",
            Self::FrostGlass => "透明磨砂 · 精密网格 · 冷冽科技",
        }
    }
}

/// 全链路唯一的画面档位：原画质。
///
/// 客户端与服务端都不再提供清晰度/分辨率选项：画面始终按显示器原生
/// 分辨率传输，JPEG 压缩质量固定为最高档，只有帧率在
/// [`MIN_TARGET_FPS`]..=[`MAX_TARGET_FPS`] 之间可选。
pub const ORIGINAL_QUALITY: u8 = 95;
pub const ORIGINAL_MAX_WIDTH: u32 = 7680;
pub const MIN_TARGET_FPS: u8 = 30;
pub const MAX_TARGET_FPS: u8 = 120;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub relay_url: String,
    /// Empty disables the optional UDP P2P data plane.
    pub p2p_server: String,
    /// Keep the current share code and password across client restarts.
    #[serde(default)]
    pub keep_share_session: bool,
    /// Stored locally only while `keep_share_session` is enabled.
    #[serde(default)]
    pub share_code: String,
    /// Stored locally only while `keep_share_session` is enabled.
    #[serde(default)]
    pub share_password: String,
    pub display_name: String,
    pub quality: u8,
    pub max_width: u32,
    pub target_fps: u8,
    pub auto_reconnect: bool,
    pub allow_input: bool,
    /// Windows：程序启动时请求一次 UAC，预启动管理员输入助手，以获得对
    /// 任务管理器等管理员窗口的键鼠控制。运行期间不再重复请求。
    #[serde(default = "default_true")]
    pub elevate_input: bool,
    pub allow_clipboard_text: bool,
    pub allow_clipboard_image: bool,
    pub allow_file_transfer: bool,
    pub file_download_dir: String,
    pub file_share_dir: String,
    pub file_receive_quota_gb: u32,
    /// Start the host engine (and therefore allow being controlled) as soon
    /// as the client launches. On by default.
    #[serde(default = "default_start_host_on_launch")]
    pub start_host_on_launch: bool,
    pub dark_theme: bool,
    pub run_in_background: bool,
    pub web_ui_enabled: bool,
    pub web_ui_port: u16,
    pub global_hotkey: String,
    /// Register the desktop app to start when the user logs in (hidden into
    /// the tray). Off by default.
    pub launch_at_login: bool,
    /// Show a system tray icon with show/hide, share and quit actions.
    pub tray_enabled: bool,
    pub ui_material: UiMaterial,
    pub ui_skin: UiSkin,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            relay_url: String::new(),
            p2p_server: String::new(),
            keep_share_session: false,
            share_code: String::new(),
            share_password: String::new(),
            display_name: default_device_name(),
            quality: ORIGINAL_QUALITY,
            max_width: ORIGINAL_MAX_WIDTH,
            target_fps: 60,
            auto_reconnect: true,
            allow_input: true,
            elevate_input: true,
            allow_clipboard_text: true,
            allow_clipboard_image: true,
            allow_file_transfer: true,
            file_download_dir: aurora_file::default_download_dir().display().to_string(),
            file_share_dir: String::new(),
            file_receive_quota_gb: 16,
            start_host_on_launch: true,
            dark_theme: true,
            run_in_background: true,
            web_ui_enabled: true,
            web_ui_port: crate::background::DEFAULT_WEB_UI_PORT,
            global_hotkey: crate::background::DEFAULT_GLOBAL_HOTKEY.into(),
            launch_at_login: false,
            tray_enabled: true,
            ui_material: UiMaterial::StarMist,
            ui_skin: UiSkin::FrostGlass,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let Some(path) = settings_path() else {
            return Self::default();
        };
        let mut settings = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|err| {
                log::warn!("settings ignored: {err}");
                Self::default()
            }),
            Err(_) => Self::default(),
        };
        settings.clamp();
        settings.normalize_relay_host();
        settings
    }

    pub fn save(&self) {
        #[cfg(not(target_os = "android"))]
        match crate::autostart::apply(self.launch_at_login) {
            Ok(()) => {}
            Err(error) => log::warn!("login auto-start registration failed: {error}"),
        }
        let Some(path) = settings_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match serde_json::to_vec_pretty(self) {
            Ok(bytes) => {
                if let Err(err) = std::fs::write(&path, bytes) {
                    log::warn!("could not save settings: {err}");
                }
            }
            Err(err) => log::warn!("could not encode settings: {err}"),
        }
    }

    pub fn clamp(&mut self) {
        self.quality = ORIGINAL_QUALITY;
        self.max_width = ORIGINAL_MAX_WIDTH;
        self.target_fps = self.target_fps.clamp(MIN_TARGET_FPS, MAX_TARGET_FPS);
        // 共享选项不再提供 UI 开关：所有共享能力默认且强制开启。
        self.allow_input = true;
        self.elevate_input = true;
        self.allow_clipboard_text = true;
        self.allow_clipboard_image = true;
        self.allow_file_transfer = true;
        self.relay_url = self.relay_url.trim().to_string();
        if !self.keep_share_session {
            self.share_code.clear();
            self.share_password.clear();
        }
        if self.display_name.trim().is_empty() {
            self.display_name = default_device_name();
        }
        self.p2p_server = self.p2p_server.trim().to_string();
        self.file_download_dir = self.file_download_dir.trim().to_string();
        if self.file_download_dir.is_empty() {
            self.file_download_dir = aurora_file::default_download_dir().display().to_string();
        }
        self.file_share_dir = self.file_share_dir.trim().to_string();
        self.file_receive_quota_gb = self.file_receive_quota_gb.clamp(1, 1024);
        if self.web_ui_port != 0 {
            self.web_ui_port = self.web_ui_port.clamp(1024, 65535);
        }
        self.global_hotkey = self.global_hotkey.trim().to_string();
        if self.global_hotkey.is_empty() {
            self.global_hotkey = crate::background::DEFAULT_GLOBAL_HOTKEY.into();
        }
    }

    /// Store only the relay server host (IP or domain).
    ///
    /// The client asks the user for the relay IP; scheme, port and the `/ws`
    /// path are derived from [`aurora_proto::DEFAULT_PORT`], which the relay
    /// also uses as its default listen port. Legacy values are normalized on
    /// load, but explicit `wss://` endpoints are preserved so TLS reverse
    /// proxy deployments are not silently downgraded to plaintext.
    pub fn normalize_relay_host(&mut self) {
        let trimmed = self.relay_url.trim();
        if trimmed.is_empty() {
            self.relay_url.clear();
            return;
        }
        if trimmed.starts_with("wss://") || trimmed.starts_with("https://") {
            self.relay_url = trimmed.to_string();
            return;
        }
        self.relay_url =
            crate::transport::relay_host(trimmed).unwrap_or_else(|_| trimmed.to_string());
    }
}

fn default_start_host_on_launch() -> bool {
    true
}

fn default_true() -> bool {
    true
}

fn default_device_name() -> String {
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Aurora Desk".into());
    format!("{host} · {}", std::env::consts::OS)
}

fn settings_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("APPDATA")?;
        Some(PathBuf::from(base).join("AuroraDesk").join("settings.json"))
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("AuroraDesk")
                .join("settings.json"),
        )
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("aurora-desk").join("settings.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe_and_valid() {
        let mut settings = Settings::default();
        settings.clamp();
        assert_eq!(settings.quality, ORIGINAL_QUALITY);
        assert_eq!(settings.max_width, ORIGINAL_MAX_WIDTH);
        assert!(!settings.display_name.trim().is_empty());
        assert!(settings.allow_input);
        assert!(settings.allow_clipboard_text);
        assert_eq!(settings.file_receive_quota_gb, 16);
        assert!(settings.run_in_background);
        assert!(settings.web_ui_enabled);
        assert_eq!(settings.web_ui_port, crate::background::DEFAULT_WEB_UI_PORT);
        assert!(!settings.global_hotkey.trim().is_empty());
        assert!(settings.allow_clipboard_image);
        assert!(settings.allow_file_transfer);
        assert!(settings.start_host_on_launch);
        assert!(!settings.launch_at_login);
        assert!(settings.tray_enabled);
        assert_eq!(settings.ui_material, UiMaterial::StarMist);
        assert_eq!(settings.ui_skin, UiSkin::FrostGlass);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let mut settings = Settings {
            quality: 255,
            max_width: 800,
            target_fps: 10,
            file_receive_quota_gb: 5000,
            relay_url: " ".into(),
            display_name: " ".into(),
            web_ui_port: 80,
            global_hotkey: " ".into(),
            ..Settings::default()
        };
        settings.clamp();
        assert_eq!(settings.quality, ORIGINAL_QUALITY);
        assert_eq!(settings.max_width, ORIGINAL_MAX_WIDTH);
        assert_eq!(settings.target_fps, MIN_TARGET_FPS);
        settings.target_fps = 240;
        settings.clamp();
        assert_eq!(settings.target_fps, MAX_TARGET_FPS);
        assert_eq!(settings.file_receive_quota_gb, 1024);
        assert_eq!(settings.web_ui_port, 1024);
        assert!(!settings.display_name.trim().is_empty());
        assert_eq!(
            settings.global_hotkey,
            crate::background::DEFAULT_GLOBAL_HOTKEY
        );
    }

    #[test]
    fn legacy_clipboard_flag_is_ignored() {
        let settings: Settings = serde_json::from_str(r#"{"allow_clipboard":true}"#).unwrap();
        // `allow_clipboard` is a removed key; the per-direction default applies.
        assert_eq!(
            settings.allow_clipboard_text,
            Settings::default().allow_clipboard_text
        );
    }

    #[test]
    fn legacy_settings_default_to_frost_glass() {
        let settings: Settings = serde_json::from_str(r#"{"quality":72}"#).unwrap();
        assert_eq!(settings.ui_material, UiMaterial::StarMist);
        assert_eq!(settings.ui_skin, UiSkin::FrostGlass);
    }

    #[test]
    fn material_serialization_is_stable() {
        assert_eq!(
            serde_json::to_string(&UiMaterial::StarMist).unwrap(),
            r#""star_mist""#
        );
        assert_eq!(
            serde_json::to_string(&UiMaterial::Mica).unwrap(),
            r#""mica""#
        );
        assert_eq!(
            serde_json::to_string(&UiMaterial::Solid).unwrap(),
            r#""solid""#
        );
    }

    #[test]
    fn relay_host_is_stored_without_scheme_or_port() {
        let mut settings = Settings {
            relay_url: "ws://192.168.1.10:8765/ws".into(),
            ..Settings::default()
        };
        settings.clamp();
        settings.normalize_relay_host();
        assert_eq!(settings.relay_url, "192.168.1.10");

        settings.relay_url = " 192.168.1.10:18765 ".into();
        settings.clamp();
        settings.normalize_relay_host();
        assert_eq!(settings.relay_url, "192.168.1.10");

        // Explicit secure endpoints are preserved for TLS reverse proxies.
        settings.relay_url = "wss://relay.example.com/ws".into();
        settings.normalize_relay_host();
        assert_eq!(settings.relay_url, "wss://relay.example.com/ws");
    }

    #[test]
    fn skin_serialization_is_stable() {
        assert_eq!(
            serde_json::to_string(&UiSkin::StarMist).unwrap(),
            r#""star_mist""#
        );
        assert_eq!(
            serde_json::to_string(&UiSkin::FrostGlass).unwrap(),
            r#""frost_glass""#
        );
        let settings: Settings = serde_json::from_str(r#"{"ui_skin":"frost_glass"}"#).unwrap();
        assert_eq!(settings.ui_skin, UiSkin::FrostGlass);
    }

    #[test]
    fn default_video_settings_are_original_quality() {
        let settings = Settings::default();
        assert_eq!(settings.quality, ORIGINAL_QUALITY);
        assert_eq!(settings.max_width, ORIGINAL_MAX_WIDTH);
        assert!((MIN_TARGET_FPS..=MAX_TARGET_FPS).contains(&settings.target_fps));
    }

    #[test]
    fn persistent_share_session_defaults_off_and_roundtrips() {
        let settings = Settings::default();
        assert!(!settings.keep_share_session);
        assert!(settings.share_code.is_empty());
        assert!(settings.share_password.is_empty());

        let settings: Settings = serde_json::from_str(
            r#"{"keep_share_session":true,"share_code":"ABC-DEF-GHJ","share_password":"Abcdef1234567890"}"#,
        )
        .unwrap();
        assert!(settings.keep_share_session);
        assert_eq!(settings.share_code, "ABC-DEF-GHJ");
        assert_eq!(settings.share_password, "Abcdef1234567890");

        let mut settings = settings;
        settings.clamp();
        assert_eq!(settings.share_code, "ABC-DEF-GHJ");
        assert_eq!(settings.share_password, "Abcdef1234567890");

        settings.keep_share_session = false;
        settings.clamp();
        assert!(settings.share_code.is_empty());
        assert!(settings.share_password.is_empty());
    }
}
