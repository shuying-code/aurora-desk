//! 被控端配置层（对应 Java 工程中的 `config` 包）。

use std::{
    fmt,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
};

use anyhow::{anyhow, bail, Result};
use aurora_proto::{generate_password, generate_session_code, normalize_code, DEFAULT_PORT};

#[derive(Clone)]
pub struct HostConfig {
    pub relay_url: String,
    pub code: Option<String>,
    pub password: Option<String>,
    pub device_name: String,
    pub monitor_id: Option<u32>,
    pub quality: u8,
    pub max_width: u32,
    pub target_fps: u8,
    pub allow_input: bool,
    /// 允许被控端在程序启动时通过 Windows UAC 预启动提权输入助手，以便
    /// 远程键鼠能操作任务管理器等管理员窗口。`--no-elevate-input` 可关闭。
    pub elevate_input: bool,
    pub allow_clipboard: bool,
    /// Optional directory for local MJPEG session recording. JPEG codec
    /// sessions record full frames and composite partial updates there.
    pub record_dir: Option<PathBuf>,
    /// Directory where controller-uploaded files are written. `None` disables
    /// incoming file transfer.
    pub file_receive_dir: Option<PathBuf>,
    /// Directory whose top-level regular files are offered to the controller.
    /// `None` disables outgoing file transfer.
    pub file_share_dir: Option<PathBuf>,
    /// Maximum total bytes of regular files allowed in `file_receive_dir`.
    /// `None` disables the total quota (the free-space reserve still applies).
    pub file_receive_quota_bytes: Option<u64>,
    /// Optional UDP rendezvous address. Empty/None triggers automatic derivation
    /// from `relay_url` unless `AURORA_AUTO_P2P=0`.
    pub p2p_server: Option<String>,
}

impl fmt::Debug for HostConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostConfig")
            .field("relay_url", &self.relay_url)
            .field("code", &self.code)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("device_name", &self.device_name)
            .field("monitor_id", &self.monitor_id)
            .field("quality", &self.quality)
            .field("max_width", &self.max_width)
            .field("target_fps", &self.target_fps)
            .field("allow_input", &self.allow_input)
            .field("elevate_input", &self.elevate_input)
            .field("allow_clipboard", &self.allow_clipboard)
            .field("record_dir", &self.record_dir)
            .field("file_receive_dir", &self.file_receive_dir)
            .field("file_share_dir", &self.file_share_dir)
            .field("file_receive_quota_bytes", &self.file_receive_quota_bytes)
            .field("p2p_server", &self.p2p_server)
            .finish()
    }
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            relay_url: format!("ws://127.0.0.1:{DEFAULT_PORT}"),
            code: None,
            password: None,
            device_name: default_device_name(),
            monitor_id: None,
            quality: 92,
            max_width: 3840,
            target_fps: 60,
            allow_input: true,
            elevate_input: true,
            allow_clipboard: false,
            record_dir: None,
            file_receive_dir: None,
            file_share_dir: None,
            file_receive_quota_bytes: Some(16 * 1024 * 1024 * 1024),
            p2p_server: None,
        }
    }
}

impl HostConfig {
    pub fn validate(&self) -> Result<()> {
        if self.relay_url.trim().is_empty() {
            bail!("中继地址不能为空");
        }
        if let Some(code) = &self.code {
            normalize_code(code).map_err(|_| anyhow!("会话码格式不正确"))?;
        }
        if let Some(password) = &self.password {
            aurora_proto::validate_password(password)
                .map_err(|_| anyhow!("密码至少 12 位，且不能全是数字或重复字符"))?;
        }
        if let Some(server) = self.p2p_server.as_deref().map(str::trim) {
            if !server.is_empty() {
                server
                    .parse::<SocketAddr>()
                    .map_err(|_| anyhow!("P2P 服务地址必须是 IP:PORT"))?;
            }
        }
        Ok(())
    }

    pub fn p2p_endpoint(&self) -> Result<Option<SocketAddr>> {
        derive_p2p_endpoint(&self.relay_url, self.p2p_server.as_deref())
    }

    pub fn effective_code(&self) -> String {
        self.code
            .as_deref()
            .and_then(|code| normalize_code(code).ok())
            .unwrap_or_else(generate_session_code)
    }

    pub fn effective_password(&self) -> String {
        self.password
            .clone()
            .filter(|password| aurora_proto::validate_password(password).is_ok())
            .unwrap_or_else(generate_password)
    }
}

#[derive(Debug, Clone)]
pub enum HostStatus {
    Starting,
    WaitingPeer { code: String },
    Connected { peer: String },
    Locked { remaining_secs: u64 },
    Error(String),
    Stopped,
}

/// 推导 P2P rendezvous UDP 地址。
///
/// 规则：
/// 1. 显式配置了非空 `configured` 时严格按 `SocketAddr` 解析；
/// 2. 未配置且 `AURORA_AUTO_P2P` 未设为 `0`/`false`/`off` 时，从 `relay_url` 提取
///    host 与端口（支持 `ws://` / `wss://` / `http://` / `https://` / 裸 `ip:port`）；
///    仅当 host 是有效 IP 字面量且端口有效时返回同主机同端口（对应 `aurora-relay`
///    默认内嵌的 UDP 端口），域名或无法解析的 URL 返回 `Ok(None)` 并走中继回退。
pub fn derive_p2p_endpoint(relay_url: &str, configured: Option<&str>) -> Result<Option<SocketAddr>> {
    if let Some(server) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        return server
            .parse::<SocketAddr>()
            .map(Some)
            .map_err(|_| anyhow!("P2P 服务地址必须是 IP:PORT"));
    }
    if auto_p2p_disabled() {
        return Ok(None);
    }
    Ok(parse_ip_socket_from_relay_url(relay_url))
}

fn auto_p2p_disabled() -> bool {
    matches!(
        std::env::var("AURORA_AUTO_P2P")
            .ok()
            .as_deref()
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref(),
        Some("0") | Some("false") | Some("off")
    )
}

fn parse_ip_socket_from_relay_url(relay_url: &str) -> Option<SocketAddr> {
    let trimmed = relay_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (default_port, rest) = if let Some(r) = trimmed.strip_prefix("wss://") {
        (443_u16, r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        (443_u16, r)
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        (80_u16, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (80_u16, r)
    } else if trimmed.contains("://") {
        return None;
    } else {
        (DEFAULT_PORT, trimmed)
    };
    let authority = rest.split(['/', '?', '#']).next()?.trim();
    if authority.is_empty() {
        return None;
    }
    if let Ok(addr) = authority.parse::<SocketAddr>() {
        return Some(addr);
    }
    if let Some(inner) = authority.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let ip = inner.parse::<IpAddr>().ok()?;
        return Some(SocketAddr::new(ip, default_port));
    }
    if let Ok(ip) = authority.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, default_port));
    }
    None
}

pub fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Aurora Host".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_p2p_server_wins_and_validates() {
        assert_eq!(
            derive_p2p_endpoint("ws://10.0.0.1:8765/ws", Some("203.0.113.5:8766")).unwrap(),
            Some("203.0.113.5:8766".parse().unwrap())
        );
        assert!(derive_p2p_endpoint("ws://10.0.0.1:8765", Some("bad-addr")).is_err());
    }

    #[test]
    fn derives_ip_socket_from_relay_url_variants() {
        assert_eq!(
            derive_p2p_endpoint("ws://192.168.1.10:8765/ws", None).unwrap(),
            Some("192.168.1.10:8765".parse().unwrap())
        );
        assert_eq!(
            derive_p2p_endpoint("192.168.1.10:9000", None).unwrap(),
            Some("192.168.1.10:9000".parse().unwrap())
        );
        assert_eq!(
            derive_p2p_endpoint("192.168.1.10", None).unwrap(),
            Some("192.168.1.10:8765".parse().unwrap())
        );
        assert_eq!(
            derive_p2p_endpoint("wss://[::1]:8765/ws", None).unwrap(),
            Some("[::1]:8765".parse().unwrap())
        );
        assert_eq!(
            derive_p2p_endpoint("wss://relay.example.com/ws", None).unwrap(),
            None
        );
    }
}
