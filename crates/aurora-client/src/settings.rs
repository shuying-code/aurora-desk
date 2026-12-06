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
    #[default]
    StarMist,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub relay_url: String,
    /// Empty disables the optional UDP P2P data plane.
    pub p2p_server: String,
    pub display_name: String,
    pub quality: u8,
    pub max_width: u32,
    pub target_fps: u8,
    pub auto_reconnect: bool,
    pub allow_input: bool,
    pub allow_clipboard_text: bool,
    pub allow_file_transfer: bool,
    pub file_download_dir: String,
    pub file_share_dir: String,
    pub file_receive_quota_gb: u32,
    pub start_host_on_launch: bool,
    pub dark_theme: bool,
    pub run_in_background: bool,
    pub web_ui_enabled: bool,
    pub web_ui_port: u16,
    pub global_hotkey: String,
    pub ui_material: UiMaterial,
    pub ui_skin: UiSkin,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            relay_url: format!("ws://127.0.0.1:{}", aurora_proto::DEFAULT_PORT),
            p2p_server: String::new(),
            display_name: default_device_name(),
            quality: 72,
            max_width: 1600,
            target_fps: 20,
            auto_reconnect: true,
            allow_input: true,
            allow_clipboard_text: false,
            allow_file_transfer: false,
            file_download_dir: aurora_file::default_download_dir().display().to_string(),
            file_share_dir: String::new(),
            file_receive_quota_gb: 16,
            start_host_on_launch: false,
            dark_theme: true,
            run_in_background: true,
            web_ui_enabled: true,
            web_ui_port: crate::background::DEFAULT_WEB_UI_PORT,
            global_hotkey: crate::background::DEFAULT_GLOBAL_HOTKEY.into(),
            ui_material: UiMaterial::StarMist,
            ui_skin: UiSkin::StarMist,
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
        settings
    }

    pub fn save(&self) {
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
        self.quality = self.quality.clamp(20, 92);
        self.max_width = self.max_width.clamp(480, 3840);
        self.target_fps = self.target_fps.clamp(1, 30);
        if self.display_name.trim().is_empty() {
            self.display_name = default_device_name();
        }
        if self.relay_url.trim().is_empty() {
            self.relay_url = Self::default().relay_url;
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
        assert!(settings.quality >= 20 && settings.quality <= 92);
        assert!(settings.max_width >= 480);
        assert!(!settings.relay_url.trim().is_empty());
        assert!(!settings.display_name.trim().is_empty());
        assert!(!settings.allow_clipboard_text);
        assert_eq!(settings.file_receive_quota_gb, 16);
        assert!(settings.run_in_background);
        assert!(settings.web_ui_enabled);
        assert_eq!(settings.web_ui_port, crate::background::DEFAULT_WEB_UI_PORT);
        assert!(!settings.global_hotkey.trim().is_empty());
        assert_eq!(settings.ui_material, UiMaterial::StarMist);
        assert_eq!(settings.ui_skin, UiSkin::StarMist);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let mut settings = Settings {
            quality: 255,
            max_width: 10,
            target_fps: 0,
            file_receive_quota_gb: 5000,
            relay_url: " ".into(),
            display_name: " ".into(),
            web_ui_port: 80,
            global_hotkey: " ".into(),
            ..Settings::default()
        };
        settings.clamp();
        assert_eq!(settings.quality, 92);
        assert_eq!(settings.max_width, 480);
        assert_eq!(settings.target_fps, 1);
        assert_eq!(settings.file_receive_quota_gb, 1024);
        assert_eq!(settings.web_ui_port, 1024);
        assert!(!settings.relay_url.trim().is_empty());
        assert!(!settings.display_name.trim().is_empty());
        assert_eq!(
            settings.global_hotkey,
            crate::background::DEFAULT_GLOBAL_HOTKEY
        );
    }

    #[test]
    fn legacy_clipboard_flag_does_not_enable_text_sync() {
        let settings: Settings = serde_json::from_str(r#"{"allow_clipboard":true}"#).unwrap();
        assert!(!settings.allow_clipboard_text);
    }

    #[test]
    fn legacy_settings_default_to_star_mist() {
        let settings: Settings = serde_json::from_str(r#"{"quality":72}"#).unwrap();
        assert_eq!(settings.ui_material, UiMaterial::StarMist);
        assert_eq!(settings.ui_skin, UiSkin::StarMist);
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
}
