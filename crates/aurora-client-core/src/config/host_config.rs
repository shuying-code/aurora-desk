//! 被控端运行配置与 P2P 端点推导（对应 Java 工程中的 `com.aurora.client.config` 包）。

//! 被控端配置层（对应 Java 工程中的 `config` 包）。

use std::{fmt, net::SocketAddr, path::PathBuf}; // 引入模块 std::

use anyhow::{anyhow, bail, Result}; // 引入模块 anyhow::
use aurora_proto::proto::{generate_password, generate_session_code, normalize_code, DEFAULT_PORT}; // 引入模块 aurora_proto::proto::

#[derive(Clone)] // 派生常用特征实现
pub struct HostConfig { // 定义结构体 HostConfig
    pub relay_url: String, // 字段/参数 relay_url
    pub code: Option<String>, // 字段/参数 code
    pub password: Option<String>, // 字段/参数 password
    pub device_name: String, // 字段/参数 device_name
    pub monitor_id: Option<u32>, // 字段/参数 monitor_id
    pub quality: u8, // 字段/参数 quality
    pub max_width: u32, // 字段/参数 max_width
    pub target_fps: u8, // 字段/参数 target_fps
    pub allow_input: bool, // 字段/参数 allow_input
    /// 允许被控端在程序启动时通过 Windows UAC 预启动提权输入助手，以便
    /// 远程键鼠能操作任务管理器等管理员窗口。`--no-elevate-input` 可关闭。
    pub elevate_input: bool, // 字段/参数 elevate_input
    pub allow_clipboard: bool, // 字段/参数 allow_clipboard
    /// 可选的本地 MJPEG 会话录像目录。JPEG 编解码会话会在此记录完整帧
    /// 并合成局部更新。
    pub record_dir: Option<PathBuf>, // 字段/参数 record_dir
    /// 写入控制端上传文件的目录。为 `None` 时禁用接收文件传输。
    pub file_receive_dir: Option<PathBuf>, // 字段/参数 file_receive_dir
    /// 向控制端提供其顶层常规文件的目录。为 `None` 时禁用发出文件传输。
    pub file_share_dir: Option<PathBuf>, // 字段/参数 file_share_dir
    /// `file_receive_dir` 允许存放常规文件的最大总字节数。
    /// 为 `None` 时禁用总配额（仍保留可用空间预留检查）。
    pub file_receive_quota_bytes: Option<u64>, // 字段/参数 file_receive_quota_bytes
    /// 可选的 UDP 打洞会合地址。为空或 `None` 时将从 `relay_url` 自动推导，
    /// 除非设置了 `AURORA_AUTO_P2P=0`。
    pub p2p_server: Option<String>, // 字段/参数 p2p_server
} // 结束代码块

impl fmt::Debug for HostConfig { // 实现方法或特征
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { // 定义函数 fmt
        f.debug_struct("HostConfig") // 执行语句
            .field("relay_url", &self.relay_url) // 调用方法 field
            .field("code", &self.code) // 调用方法 field
            .field("password", &self.password.as_ref().map(|_| "<redacted>")) // 调用方法 field
            .field("device_name", &self.device_name) // 调用方法 field
            .field("monitor_id", &self.monitor_id) // 调用方法 field
            .field("quality", &self.quality) // 调用方法 field
            .field("max_width", &self.max_width) // 调用方法 field
            .field("target_fps", &self.target_fps) // 调用方法 field
            .field("allow_input", &self.allow_input) // 调用方法 field
            .field("elevate_input", &self.elevate_input) // 调用方法 field
            .field("allow_clipboard", &self.allow_clipboard) // 调用方法 field
            .field("record_dir", &self.record_dir) // 调用方法 field
            .field("file_receive_dir", &self.file_receive_dir) // 调用方法 field
            .field("file_share_dir", &self.file_share_dir) // 调用方法 field
            .field("file_receive_quota_bytes", &self.file_receive_quota_bytes) // 调用方法 field
            .field("p2p_server", &self.p2p_server) // 调用方法 field
            .finish() // 调用方法 finish
    } // 结束代码块
} // 结束代码块

impl Default for HostConfig { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            relay_url: format!("ws://127.0.0.1:{DEFAULT_PORT}"), // 字段/参数 relay_url
            code: None, // 字段/参数 code
            password: None, // 字段/参数 password
            device_name: default_device_name(), // 字段/参数 device_name
            monitor_id: None, // 字段/参数 monitor_id
            quality: 95, // 字段/参数 quality
            max_width: 7680, // 字段/参数 max_width
            target_fps: 60, // 字段/参数 target_fps
            allow_input: true, // 字段/参数 allow_input
            elevate_input: true, // 字段/参数 elevate_input
            allow_clipboard: false, // 字段/参数 allow_clipboard
            record_dir: None, // 字段/参数 record_dir
            file_receive_dir: None, // 字段/参数 file_receive_dir
            file_share_dir: None, // 字段/参数 file_share_dir
            file_receive_quota_bytes: Some(16 * 1024 * 1024 * 1024), // 字段/参数 file_receive_quota_bytes
            p2p_server: None, // 字段/参数 p2p_server
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl HostConfig { // 实现方法或特征
    pub fn validate(&self) -> Result<()> { // 定义公开函数 validate
        if self.relay_url.trim().is_empty() { // 条件判断
            bail!("中继地址不能为空"); // 立即返回错误
        } // 结束代码块
        if let Some(code) = &self.code { // 模式匹配条件分支
            normalize_code(code).map_err(|_| anyhow!("会话码格式不正确"))?; // 调用 normalize_code
        } // 结束代码块
        if let Some(password) = &self.password { // 模式匹配条件分支
            aurora_proto::proto::validate_password(password) // 字段/参数 aurora_proto
                .map_err(|_| anyhow!("密码至少 12 位，且不能全是数字或重复字符"))?; // 错误处理与转换
        } // 结束代码块
        if let Some(server) = self.p2p_server.as_deref().map(str::trim) { // 模式匹配条件分支
            if !server.is_empty() { // 条件判断
                server // 执行语句
                    .parse::<SocketAddr>() // 调用方法 parse
                    .map_err(|_| anyhow!("P2P 服务地址必须是 IP:PORT"))?; // 错误处理与转换
            } // 结束代码块
        } // 结束代码块
        Ok(()) // 返回成功结果
    } // 结束代码块

    pub fn effective_code(&self) -> String { // 定义公开函数 effective_code
        self.code // 执行语句
            .as_deref() // 调用方法 as_deref
            .and_then(|code| normalize_code(code).ok()) // 映射转换值
            .unwrap_or_else(generate_session_code) // 调用方法 unwrap_or_else
    } // 结束代码块

    pub fn effective_password(&self) -> String { // 定义公开函数 effective_password
        self.password // 执行语句
            .clone() // 克隆数据
            .filter(|password| aurora_proto::proto::validate_password(password).is_ok()) // 按条件过滤
            .unwrap_or_else(generate_password) // 调用方法 unwrap_or_else
    } // 结束代码块
} // 结束代码块

#[derive(Debug, Clone)] // 派生常用特征实现
pub enum HostStatus { // 定义枚举 HostStatus
    Starting, // 构造或分支 Starting
    WaitingPeer { code: String }, // 构造或分支 WaitingPeer
    Connected { peer: String }, // 构造或分支 Connected
    Locked { remaining_secs: u64 }, // 构造或分支 Locked
    Error(String), // 调用 Error
    Stopped, // 构造或分支 Stopped
} // 结束代码块

pub fn default_device_name() -> String { // 定义公开函数 default_device_name
    std::env::var("COMPUTERNAME") // 字段/参数 std
        .or_else(|_| std::env::var("HOSTNAME")) // 调用方法 or_else
        .unwrap_or_else(|_| "Aurora Host".into()) // 调用方法 unwrap_or_else
} // 结束代码块
