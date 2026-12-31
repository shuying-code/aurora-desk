//! IPv4/IPv6 双栈测速与粘性选路传输组件（对应 Java 工程中的 `infrastructure.network` 层）。
//!
//! 评估 IPv6 与 IPv4 链路质量，并选择更流畅的一条。

use std::{ // 引入模块 std::
    collections::HashMap, // 字段/参数 collections
    net::{IpAddr, SocketAddr}, // 字段/参数 net
    sync::{Mutex, OnceLock}, // 字段/参数 sync
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use anyhow::{anyhow, bail, Context, Result}; // 引入模块 anyhow::
use futures_util::{SinkExt, StreamExt}; // 引入模块 futures_util::
use tokio::{net::TcpStream, time}; // 引入模块 tokio::
use tokio_tungstenite::{ // 引入模块 tokio_tungstenite::
    client_async_tls_with_config, // 传入或列举 client_async_tls_with_config
    tungstenite::{ // 字段/参数 tungstenite
        client::IntoClientRequest, handshake::client::Request, protocol::WebSocketConfig, Message, // 字段/参数 client
    }, // 结束代码块
    MaybeTlsStream, WebSocketStream, // 构造或分支 MaybeTlsStream
}; // 结束代码块

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>; // 定义类型别名 Ws

/// 双栈均已测得时，绝对 RTT 差值低于该阈值则视为平局。
const TIE_WINDOW_MS: u64 = 8; // 定义常量 TIE_WINDOW_MS
/// 继续沿用此前使用的协议族，除非另一协议族至少以该绝对优势胜出。
const STICKY_MARGIN_MS: u64 = 30; // 定义常量 STICKY_MARGIN_MS
/// ……并且至少达到该相对优势比例。
const STICKY_MARGIN_PCT: u64 = 35; // 定义常量 STICKY_MARGIN_PCT
/// 限制单次 TCP 连接尝试耗时，为其余候选地址预留时间。
const PER_ADDR_WINDOW: Duration = Duration::from_secs(2); // 定义常量 PER_ADDR_WINDOW
/// 等待 WebSocket pong 的最大超时时间。
const PING_BUDGET: Duration = Duration::from_millis(1_300); // 定义常量 PING_BUDGET
/// 已有已验证可用路径后，等待收集另一协议族 RTT 的时间。
const COMPARISON_WINDOW: Duration = Duration::from_secs(1); // 定义常量 COMPARISON_WINDOW
/// 测得的协议族偏好保持有效的时间。
const MEMO_TTL: Duration = Duration::from_secs(600); // 定义常量 MEMO_TTL
/// 两次偏好切换之间的最小间隔（防抖动冷却时间）。
const SWITCH_COOLDOWN: Duration = Duration::from_secs(120); // 定义常量 SWITCH_COOLDOWN

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] // 派生常用特征实现
pub enum IpFamily { // 定义枚举 IpFamily
    V4, // 构造或分支 V4
    V6, // 构造或分支 V6
} // 结束代码块

impl IpFamily { // 实现方法或特征
    pub fn as_str(self) -> &'static str { // 定义公开函数 as_str
        match self { // 模式匹配分支
            Self::V4 => "IPv4", // 匹配分支处理
            Self::V6 => "IPv6", // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn of(addr: SocketAddr) -> Self { // 定义公开函数 of
        match addr { // 模式匹配分支
            SocketAddr::V4(_) => Self::V4, // 匹配分支处理
            SocketAddr::V6(_) => Self::V6, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn other(self) -> Self { // 定义公开函数 other
        match self { // 模式匹配分支
            Self::V4 => Self::V6, // 匹配分支处理
            Self::V6 => Self::V4, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 单次中继连接的双栈评估结果。
#[derive(Debug, Clone)] // 派生常用特征实现
pub struct RelayChoice { // 定义结构体 RelayChoice
    pub family: IpFamily, // 字段/参数 family
    pub remote: SocketAddr, // 字段/参数 remote
    pub rtt_ms: Option<u64>, // 字段/参数 rtt_ms
    pub alternative_rtt_ms: Option<u64>, // 字段/参数 alternative_rtt_ms
    pub reason: String, // 字段/参数 reason
} // 结束代码块

impl RelayChoice { // 实现方法或特征
    fn single(family: IpFamily, remote: SocketAddr, rtt_ms: Option<u64>, reason: String) -> Self { // 定义函数 single
        Self { // 构造或分支 Self
            family, // 传入或列举 family
            remote, // 传入或列举 remote
            rtt_ms, // 传入或列举 rtt_ms
            alternative_rtt_ms: None, // 字段/参数 alternative_rtt_ms
            reason, // 传入或列举 reason
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 解析后的中继端点；克隆后可用于后续重新探测备选协议族。
#[derive(Debug, Clone)] // 派生常用特征实现
pub struct RelayEndpoint { // 定义结构体 RelayEndpoint
    secure: bool, // 字段/参数 secure
    host: String, // 字段/参数 host
    port: u16, // 字段/参数 port
    path_query: String, // 字段/参数 path_query
} // 结束代码块

impl RelayEndpoint { // 实现方法或特征
    pub fn from_url(url: &str) -> Result<(Request, Self)> { // 定义公开函数 from_url
        let request = url // 绑定变量 request
            .into_client_request() // 调用方法 into_client_request
            .with_context(|| format!("无效的中继地址: {url}"))?; // 错误处理与转换
        let uri = request.uri(); // 绑定变量 uri
        let secure = match uri.scheme_str() { // 绑定变量 secure
            Some("wss") | Some("https") => true, // 构造有值选项
            Some("ws") | Some("http") => false, // 构造有值选项
            other => bail!("不支持的中继协议: {:?}", other.unwrap_or("")), // 匹配分支处理
        }; // 结束代码块
        let raw_host = uri // 绑定变量 raw_host
            .host() // 调用方法 host
            .ok_or_else(|| anyhow!("中继地址缺少主机名"))? // 错误处理与转换
            .to_owned(); // 类型/字符串转换
        let host = raw_host // 绑定变量 host
            .strip_prefix('[') // 调用方法 strip_prefix
            .and_then(|rest| rest.strip_suffix(']')) // 映射转换值
            .unwrap_or(&raw_host) // 调用方法 unwrap_or
            .to_owned(); // 类型/字符串转换
        let port = uri // 绑定变量 port
            .port_u16() // 调用方法 port_u16
            .or(Some(if secure { 443 } else { 80 })) // 调用方法 or
            .expect("default port"); // 提取结果值
        let path_query = uri // 绑定变量 path_query
            .path_and_query() // 调用方法 path_and_query
            .map(|path| path.as_str().to_string()) // 映射转换值
            .unwrap_or_else(|| "/".into()); // 调用方法 unwrap_or_else
        Ok(( // 返回成功结果
            request, // 传入或列举 request
            Self { // 构造或分支 Self
                secure, // 传入或列举 secure
                host, // 传入或列举 host
                port, // 传入或列举 port
                path_query, // 传入或列举 path_query
            }, // 结束代码块
        )) // 执行语句
    } // 结束代码块

    pub fn key(&self) -> String { // 定义公开函数 key
        format!("{}:{}", self.host.to_ascii_lowercase(), self.port) // 格式化字符串
    } // 结束代码块

    /// 裸主机名（不含 `ws://` 协议头、端口或 `/ws` 路径）；供桌面客户端在设置中仅保存中继服务器 IP。
    pub fn host(&self) -> &str { // 定义公开函数 host
        &self.host // 执行语句
    } // 结束代码块

    pub fn is_ip_literal(&self) -> bool { // 定义公开函数 is_ip_literal
        self.host.parse::<IpAddr>().is_ok() // 执行语句
    } // 结束代码块

    /// 重新构建全新的握手请求并保留逻辑主机名，使即使直连另一协议族的裸 IP 时，
    /// TLS SNI、证书校验与 `Host` 请求头仍保持正确。
    fn request(&self, user_agent: Option<&str>) -> Result<Request> { // 定义函数 request
        let host = if self.host.contains(':') { // 绑定变量 host
            format!("[{}]", self.host) // 格式化字符串
        } else { // 否则分支
            self.host.clone() // 执行语句
        }; // 结束代码块
        let scheme = if self.secure { "wss" } else { "ws" }; // 绑定变量 scheme
        let authority = if (self.secure && self.port == 443) || (!self.secure && self.port == 80) { // 绑定变量 authority
            host // 执行语句
        } else { // 否则分支
            format!("{host}:{}", self.port) // 格式化字符串
        }; // 结束代码块
        let url = format!("{scheme}://{authority}{}", self.path_query); // 绑定变量 url
        let mut request = url // 声明可变变量 request
            .as_str() // 调用方法 as_str
            .into_client_request() // 调用方法 into_client_request
            .with_context(|| format!("无效的中继地址: {url}"))?; // 错误处理与转换
        if let Some(agent) = user_agent { // 模式匹配条件分支
            request.headers_mut().insert( // 执行语句
                "User-Agent", // 执行语句
                agent // 执行语句
                    .parse() // 调用方法 parse
                    .map_err(|err| anyhow!("无效的 User-Agent: {err}"))?, // 错误处理与转换
            ); // 执行语句
        } // 结束代码块
        Ok(request) // 返回成功结果
    } // 结束代码块

    /// 向指定 `family` 打开临时探测连接，测量 WebSocket ping 往返时延后直接断开，不加入任何房间。
    pub async fn probe( // 定义公开异步函数 probe
        &self, // 执行语句
        family: IpFamily, // 字段/参数 family
        config: Option<WebSocketConfig>, // 字段/参数 config
        budget: Duration, // 字段/参数 budget
    ) -> Option<u64> { // 执行语句
        let deadline = time::Instant::now() + budget; // 绑定变量 deadline
        let addrs = time::timeout_at(deadline, tokio::net::lookup_host((&*self.host, self.port))) // 绑定变量 addrs
            .await // 等待异步操作完成
            .ok()? // 调用方法 ok
            .ok()?; // 调用方法 ok
        let addrs = addrs.filter(|addr| IpFamily::of(*addr) == family); // 绑定变量 addrs
        self.probe_addresses(addrs, config, deadline).await // 调用 probe_addresses
    } // 结束代码块

    /// 测量会话当前正在使用的精确中继地址的 RTT。
    pub async fn probe_address(&self, addr: SocketAddr, budget: Duration) -> Option<u64> { // 定义公开异步函数 probe_address
        self.probe_addresses([addr], None, time::Instant::now() + budget) // 调用 probe_addresses
            .await // 等待异步操作完成
    } // 结束代码块

    async fn probe_addresses( // 定义异步函数 probe_addresses
        &self, // 执行语句
        addrs: impl IntoIterator<Item = SocketAddr>, // 字段/参数 addrs
        config: Option<WebSocketConfig>, // 字段/参数 config
        deadline: time::Instant, // 字段/参数 deadline
    ) -> Option<u64> { // 执行语句
        let request = self.request(None).ok()?; // 绑定变量 request
        let mut connection = connect_family(config, request, addrs, deadline).await?; // 声明可变变量 connection
        let _ = time::timeout_at(deadline, connection.ws.close(None)).await; // 绑定变量 _
        connection.rtt_ms // 执行语句
    } // 结束代码块
} // 结束代码块

/// 进程级、按中继地址记录的更优协议族记忆。
/// 仅在成绩接近时起粘性作用，避免在相近的 IPv6/IPv4 路径间反复抖动，同时仍能跟随真实网络变化。
pub struct StickyPreferences { // 定义结构体 StickyPreferences
    entries: Mutex<HashMap<String, Entry>>, // 字段/参数 entries
} // 结束代码块

#[derive(Clone, Copy)] // 派生常用特征实现
struct Entry { // 定义结构体 Entry
    family: IpFamily, // 字段/参数 family
    measured_at: Instant, // 字段/参数 measured_at
    flipped_at: Option<Instant>, // 字段/参数 flipped_at
} // 结束代码块

impl StickyPreferences { // 实现方法或特征
    pub fn new() -> Self { // 定义公开函数 new
        Self { // 构造或分支 Self
            entries: Mutex::new(HashMap::new()), // 字段/参数 entries
        } // 结束代码块
    } // 结束代码块

    fn peek(&self, key: &str) -> Option<IpFamily> { // 定义函数 peek
        let lock = self.entries.lock().ok()?; // 绑定变量 lock
        let entry = lock.get(key)?; // 绑定变量 entry
        (entry.measured_at.elapsed() < MEMO_TTL).then_some(entry.family) // 执行语句
    } // 结束代码块

    pub fn prefer(&self, key: &str, family: IpFamily) { // 定义公开函数 prefer
        if let Ok(mut lock) = self.entries.lock() { // 模式匹配条件分支
            let now = Instant::now(); // 绑定变量 now
            lock.insert( // 执行语句
                key.to_string(), // 执行语句
                Entry { // 构造或分支 Entry
                    family, // 传入或列举 family
                    measured_at: now, // 字段/参数 measured_at
                    flipped_at: Some(now), // 字段/参数 flipped_at
                }, // 结束代码块
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块

    /// 防抖门控：仅在冷却期结束后才允许再次翻转偏好，防止会话在双栈协议族间振荡。
    pub fn switches_allowed(&self, key: &str) -> bool { // 定义公开函数 switches_allowed
        let Ok(lock) = self.entries.lock() else { // 绑定变量 Ok
            return true; // 返回结果
        }; // 结束代码块
        let Some(entry) = lock.get(key) else { // 绑定变量 Some
            return true; // 返回结果
        }; // 结束代码块
        let Some(flipped_at) = entry.flipped_at else { // 绑定变量 Some
            return true; // 返回结果
        }; // 结束代码块
        flipped_at.elapsed() >= SWITCH_COOLDOWN // 执行语句
    } // 结束代码块

    fn remember(&self, key: &str, family: IpFamily) { // 定义函数 remember
        if let Ok(mut lock) = self.entries.lock() { // 模式匹配条件分支
            let now = Instant::now(); // 绑定变量 now
            let flipped_at = match lock.get(key) { // 绑定变量 flipped_at
                Some(entry) if entry.family == family => entry.flipped_at, // 构造有值选项
                Some(_) => Some(now), // 构造有值选项
                None => None, // 匹配分支处理
            }; // 结束代码块
            lock.insert( // 执行语句
                key.to_string(), // 执行语句
                Entry { // 构造或分支 Entry
                    family, // 传入或列举 family
                    measured_at: now, // 字段/参数 measured_at
                    flipped_at, // 传入或列举 flipped_at
                }, // 结束代码块
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块

    #[cfg(test)] // 仅测试环境编译
    fn clear(&self) { // 定义函数 clear
        if let Ok(mut lock) = self.entries.lock() { // 模式匹配条件分支
            lock.clear(); // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl Default for StickyPreferences { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self::new() // 执行语句
    } // 结束代码块
} // 结束代码块

static GLOBAL_PREFERENCES: OnceLock<StickyPreferences> = OnceLock::new(); // 定义静态变量 GLOBAL_PREFERENCES

/// 由所有中继连接共享的进程级协议族偏好记忆。
pub fn relay_preferences() -> &'static StickyPreferences { // 定义公开函数 relay_preferences
    GLOBAL_PREFERENCES.get_or_init(StickyPreferences::new) // 执行语句
} // 结束代码块

/// 连接中继服务器，并在双栈均可用时比较 WebSocket ping RTT。
/// 若另一协议族超时，则保留已可用的连接。
pub async fn connect_evaluated( // 定义公开异步函数 connect_evaluated
    endpoint: &RelayEndpoint, // 字段/参数 endpoint
    config: Option<WebSocketConfig>, // 字段/参数 config
    request: Request, // 字段/参数 request
    budget: Duration, // 字段/参数 budget
    sticky: Option<&StickyPreferences>, // 字段/参数 sticky
) -> Result<(Ws, RelayChoice)> { // 执行语句
    connect_with_preference(endpoint, config, request, budget, sticky, None).await // 调用 connect_with_preference
} // 结束代码块

/// 重连时复查会话的偏好协议族；若其响应 WebSocket ping 则直接采用，否则使用探测中选出的最佳连接。
pub async fn connect_with_preference( // 定义公开异步函数 connect_with_preference
    endpoint: &RelayEndpoint, // 字段/参数 endpoint
    config: Option<WebSocketConfig>, // 字段/参数 config
    request: Request, // 字段/参数 request
    budget: Duration, // 字段/参数 budget
    sticky: Option<&StickyPreferences>, // 字段/参数 sticky
    preferred: Option<IpFamily>, // 字段/参数 preferred
) -> Result<(Ws, RelayChoice)> { // 执行语句
    let key = endpoint.key(); // 绑定变量 key
    let previous = sticky.and_then(|memo| memo.peek(&key)); // 绑定变量 previous
    let deadline = time::Instant::now() + budget; // 绑定变量 deadline

    if let Ok(ip) = endpoint.host.parse::<IpAddr>() { // 模式匹配条件分支
        let addr = SocketAddr::new(ip, endpoint.port); // 绑定变量 addr
        let connection = connect_family(config, request, vec![addr], deadline) // 绑定变量 connection
            .await // 等待异步操作完成
            .ok_or_else(|| anyhow!("无法连接中继 {addr}"))?; // 错误处理与转换
        let family = IpFamily::of(addr); // 绑定变量 family
        return Ok(( // 返回结果
            connection.ws, // 执行语句
            RelayChoice::single( // 执行语句
                family, // 传入或列举 family
                addr, // 传入或列举 addr
                connection.rtt_ms, // 执行语句
                format!("{} 字面量地址", family.as_str()), // 格式化字符串
            ), // 结束代码块
        )); // 执行语句
    } // 结束代码块

    let addrs = time::timeout_at( // 绑定变量 addrs
        deadline, // 传入或列举 deadline
        tokio::net::lookup_host((&*endpoint.host, endpoint.port)), // 字段/参数 tokio
    ) // 结束代码块
    .await // 等待异步操作完成
    .context("解析中继地址超时")? // 错误处理与转换
    .with_context(|| format!("无法解析中继 {}", endpoint.host))?; // 错误处理与转换
    let (v6, v4): (Vec<_>, Vec<_>) = addrs.partition(SocketAddr::is_ipv6); // 解构绑定变量
    if v6.is_empty() && v4.is_empty() { // 条件判断
        bail!("中继 {} 解析不到任何地址", endpoint.host); // 立即返回错误
    } // 结束代码块
    let dual_stack = !v6.is_empty() && !v4.is_empty(); // 绑定变量 dual_stack
    let v6 = connect_family(config, request.clone(), v6, deadline); // 绑定变量 v6
    let v4 = connect_family(config, request, v4, deadline); // 绑定变量 v4
    tokio::pin!(v6, v4); // 字段/参数 tokio
    let (first_family, first, pending) = tokio::select! { // 解构绑定变量
        first = &mut v6 => (IpFamily::V6, first, v4), // 匹配分支处理
        first = &mut v4 => (IpFamily::V4, first, v6), // 匹配分支处理
    }; // 结束代码块
    let second = if first.as_ref().is_some_and(|conn| conn.rtt_ms.is_some()) { // 绑定变量 second
        let wait = if preferred == Some(first_family.other()) { // 绑定变量 wait
            PER_ADDR_WINDOW + PING_BUDGET // 执行语句
        } else { // 否则分支
            COMPARISON_WINDOW // 执行语句
        }; // 结束代码块
        time::timeout(wait, pending).await.ok().flatten() // 字段/参数 time
    } else { // 否则分支
        pending.await // 执行语句
    }; // 结束代码块
    let (v6, v4) = match first_family { // 解构绑定变量
        IpFamily::V6 => (first, second), // 匹配分支处理
        IpFamily::V4 => (second, first), // 匹配分支处理
    }; // 结束代码块
    let (family, rtt_ms, alternative_rtt_ms, reason) = match (&v6, &v4) { // 解构绑定变量
        (Some(v6), Some(v4)) => pick_family(previous, v6.rtt_ms, v4.rtt_ms, preferred), // 匹配分支处理
        (Some(v6), None) => (IpFamily::V6, v6.rtt_ms, None, "使用可用的 IPv6 线路".into()), // 匹配分支处理
        (None, Some(v4)) => (IpFamily::V4, v4.rtt_ms, None, "使用可用的 IPv4 线路".into()), // 匹配分支处理
        (None, None) => bail!("无法连接中继 {}", endpoint.host), // 匹配分支处理
    }; // 结束代码块
    let winner = match family { // 绑定变量 winner
        IpFamily::V6 => v6, // 匹配分支处理
        IpFamily::V4 => v4, // 匹配分支处理
    }; // 结束代码块
    let winner = winner.expect("selected a connected family"); // 绑定变量 winner

    if let Some(memo) = sticky.filter(|_| dual_stack && rtt_ms.is_some()) { // 模式匹配条件分支
        memo.remember(&key, family); // 执行语句
    } // 结束代码块
    Ok(( // 返回成功结果
        winner.ws, // 执行语句
        RelayChoice { // 构造或分支 RelayChoice
            family, // 传入或列举 family
            remote: winner.addr, // 字段/参数 remote
            rtt_ms, // 传入或列举 rtt_ms
            alternative_rtt_ms, // 传入或列举 alternative_rtt_ms
            reason, // 传入或列举 reason
        }, // 结束代码块
    )) // 执行语句
} // 结束代码块

struct FamilyConnection { // 定义结构体 FamilyConnection
    ws: Ws, // 字段/参数 ws
    addr: SocketAddr, // 字段/参数 addr
    rtt_ms: Option<u64>, // 字段/参数 rtt_ms
} // 结束代码块

async fn connect_family( // 定义异步函数 connect_family
    config: Option<WebSocketConfig>, // 字段/参数 config
    request: Request, // 字段/参数 request
    addrs: impl IntoIterator<Item = SocketAddr>, // 字段/参数 addrs
    deadline: time::Instant, // 字段/参数 deadline
) -> Option<FamilyConnection> { // 执行语句
    let mut unmeasured = None; // 声明可变变量 unmeasured
    let mut addrs = addrs.into_iter().peekable(); // 声明可变变量 addrs
    while let Some(addr) = addrs.next() { // 模式匹配循环
        let addr_deadline = if addrs.peek().is_some() { // 绑定变量 addr_deadline
            deadline.min(time::Instant::now() + PER_ADDR_WINDOW) // 执行语句
        } else { // 否则分支
            deadline // 执行语句
        }; // 结束代码块
        let Some(mut ws) = connect_addr(request.clone(), config, addr, addr_deadline).await // 绑定变量 Some
        else { // 否则分支
            continue; // 跳过本轮继续循环
        }; // 结束代码块
        if let Ok(rtt_ms) = measure_ping(&mut ws, addr_deadline).await { // 模式匹配条件分支
            let connection = FamilyConnection { ws, addr, rtt_ms }; // 绑定变量 connection
            if rtt_ms.is_some() { // 条件判断
                return Some(connection); // 返回结果
            } // 结束代码块
            unmeasured.get_or_insert(connection); // 执行语句
        } // 结束代码块
    } // 结束代码块
    unmeasured // 执行语句
} // 结束代码块

/// 拨号一个具体地址并完成 TCP + TLS + WebSocket 握手。
async fn connect_addr( // 定义异步函数 connect_addr
    request: Request, // 字段/参数 request
    config: Option<WebSocketConfig>, // 字段/参数 config
    addr: SocketAddr, // 字段/参数 addr
    deadline: time::Instant, // 字段/参数 deadline
) -> Option<Ws> { // 执行语句
    if time::Instant::now() >= deadline { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let connect = async { // 绑定变量 connect
        let tcp = time::timeout(PER_ADDR_WINDOW, TcpStream::connect(addr)) // 绑定变量 tcp
            .await // 等待异步操作完成
            .ok()? // 调用方法 ok
            .ok()?; // 调用方法 ok
        tcp.set_nodelay(true).ok()?; // 错误向上传播
        client_async_tls_with_config(request, tcp, config, None) // 调用 client_async_tls_with_config
            .await // 等待异步操作完成
            .ok() // 调用方法 ok
            .map(|(ws, _)| ws) // 映射转换值
    }; // 结束代码块
    time::timeout_at(deadline, connect).await.ok().flatten() // 字段/参数 time
} // 结束代码块

/// 应用层 RTT：在加入房间前由对端协议栈响应的一次 WebSocket ping 往返耗时。
async fn measure_ping(ws: &mut Ws, deadline: time::Instant) -> Result<Option<u64>> { // 定义异步函数 measure_ping
    let token = vec![0x4Au8]; // 绑定变量 token
    let deadline = deadline.min(time::Instant::now() + PING_BUDGET); // 绑定变量 deadline
    let probe = async { // 绑定变量 probe
        let started = Instant::now(); // 绑定变量 started
        ws.send(Message::Ping(token.clone().into())).await?; // 错误向上传播
        loop { // 持续循环
            match ws.next().await { // 模式匹配分支
                Some(Ok(Message::Pong(payload))) if payload.as_ref() == token.as_slice() => { // 构造有值选项
                    return Ok(Some(started.elapsed().as_millis() as u64)); // 返回结果
                } // 结束代码块
                Some(Ok(Message::Ping(payload))) => { // 构造有值选项
                    ws.send(Message::Pong(payload)).await?; // 错误向上传播
                } // 结束代码块
                Some(Ok(Message::Close(_))) | None => { // 构造有值选项
                    bail!("中继在 Ping 返回前关闭连接"); // 立即返回错误
                } // 结束代码块
                Some(Err(error)) => return Err(error.into()), // 构造有值选项
                Some(Ok(_)) => {} // 构造有值选项
            } // 结束代码块
        } // 结束代码块
    }; // 结束代码块
    time::timeout_at(deadline, probe).await.unwrap_or(Ok(None)) // 字段/参数 time
} // 结束代码块

/// 纯决策函数：优先已验证路径，尊重显式切换请求，在测量结果接近时保留先前协议族；首次平局时偏好 IPv6。
pub(crate) fn pick_family( // 定义公开函数 pick_family
    previous: Option<IpFamily>, // 字段/参数 previous
    v6: Option<u64>, // 字段/参数 v6
    v4: Option<u64>, // 字段/参数 v4
    preferred: Option<IpFamily>, // 字段/参数 preferred
) -> (IpFamily, Option<u64>, Option<u64>, String) { // 执行语句
    let (family, rtt, alt, reason) = match (v6, v4) { // 解构绑定变量
        (Some(a), None) => (IpFamily::V6, Some(a), None, "仅 IPv6 测得延迟".into()), // 匹配分支处理
        (None, Some(b)) => (IpFamily::V4, Some(b), None, "仅 IPv4 测得延迟".into()), // 匹配分支处理
        (Some(a), Some(b)) => { // 匹配分支处理
            let rtts = |family| match family { // 绑定变量 rtts
                IpFamily::V6 => (Some(a), Some(b)), // 匹配分支处理
                IpFamily::V4 => (Some(b), Some(a)), // 匹配分支处理
            }; // 结束代码块
            if let Some(family) = preferred { // 模式匹配条件分支
                let (rtt, alt) = rtts(family); // 解构绑定变量
                return ( // 返回结果
                    family, // 传入或列举 family
                    rtt, // 传入或列举 rtt
                    alt, // 传入或列举 alt
                    format!("重连时切换至 {}", family.as_str()), // 格式化字符串
                ); // 执行语句
            } // 结束代码块
            let fast = if a <= b { IpFamily::V6 } else { IpFamily::V4 }; // 绑定变量 fast
            let (fast_ms, slow_ms) = (a.min(b), a.max(b)); // 解构绑定变量
            let diff = slow_ms.saturating_sub(fast_ms); // 绑定变量 diff
            let rel = diff // 绑定变量 rel
                .saturating_mul(100) // 调用方法 saturating_mul
                .checked_div(slow_ms.max(1)) // 调用方法 checked_div
                .unwrap_or(0); // 调用方法 unwrap_or
            let close = diff <= TIE_WINDOW_MS || rel <= 10; // 绑定变量 close
            if let Some(previous) = // 模式匹配条件分支
                previous.filter(|_| close || (diff < STICKY_MARGIN_MS && rel < STICKY_MARGIN_PCT)) // 执行语句
            { // 开始代码块
                let (rtt, alt) = rtts(previous); // 解构绑定变量
                return ( // 返回结果
                    previous, // 传入或列举 previous
                    rtt, // 传入或列举 rtt
                    alt, // 传入或列举 alt
                    format!( // 格式化字符串
                        "双栈延迟接近（IPv6 {a}ms，IPv4 {b}ms），继续使用 {}", // 执行语句
                        previous.as_str() // 执行语句
                    ), // 结束代码块
                ); // 执行语句
            } // 结束代码块
            if close { // 条件判断
                ( // 开始代码块
                    IpFamily::V6, // 执行语句
                    Some(a), // 构造有值选项
                    Some(b), // 构造有值选项
                    format!("双栈延迟接近（{a}ms vs {b}ms），优先 IPv6"), // 格式化字符串
                ) // 结束代码块
            } else { // 否则分支
                ( // 开始代码块
                    fast, // 传入或列举 fast
                    Some(fast_ms), // 构造有值选项
                    (if fast == IpFamily::V6 { // 执行语句
                        Some(b) // 构造有值选项
                    } else { // 否则分支
                        Some(a) // 构造有值选项
                    }), // 执行语句
                    format!("{} 更流畅（{}ms vs {}ms）", fast.as_str(), fast_ms, slow_ms), // 格式化字符串
                ) // 结束代码块
            } // 结束代码块
        } // 结束代码块
        (None, None) => ( // 匹配分支处理
            previous.unwrap_or(IpFamily::V6), // 执行语句
            None, // 空选项值
            None, // 空选项值
            "双栈已连接，未测得延迟".into(), // 执行语句
        ), // 结束代码块
    }; // 结束代码块
    (family, rtt, alt, reason) // 执行语句
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn ip_family_mapping_and_complement() { // 定义函数 ip_family_mapping_and_complement
        assert_eq!(IpFamily::of("1.2.3.4:1".parse().unwrap()), IpFamily::V4); // 断言校验结果
        assert_eq!(IpFamily::of("[::1]:1".parse().unwrap()), IpFamily::V6); // 断言校验结果
        assert_eq!(IpFamily::V4.other(), IpFamily::V6); // 断言校验结果
        assert_eq!(IpFamily::V6.other(), IpFamily::V4); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn prefers_ipv6_when_both_families_are_close() { // 定义函数 prefers_ipv6_when_both_families_are_close
        let (family, _, _, _) = pick_family(None, Some(12), Some(13), None); // 解构绑定变量
        assert_eq!(family, IpFamily::V6); // 断言校验结果
        let (family, _, _, _) = pick_family(None, Some(20), Some(19), None); // 解构绑定变量
        assert_eq!(family, IpFamily::V6); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn picks_the_clearly_faster_family() { // 定义函数 picks_the_clearly_faster_family
        let (family, rtt, alt, _) = pick_family(None, Some(80), Some(20), None); // 解构绑定变量
        assert_eq!(family, IpFamily::V4); // 断言校验结果
        assert_eq!(rtt, Some(20)); // 断言校验结果
        assert_eq!(alt, Some(80)); // 断言校验结果
        let (family, _, _, _) = pick_family(None, Some(20), Some(95), None); // 解构绑定变量
        assert_eq!(family, IpFamily::V6); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn single_reachable_family_wins_immediately() { // 定义函数 single_reachable_family_wins_immediately
        let (family, _, _, reason) = pick_family(None, None, Some(35), Some(IpFamily::V6)); // 解构绑定变量
        assert_eq!(family, IpFamily::V4); // 断言校验结果
        assert_eq!(reason, "仅 IPv4 测得延迟"); // 断言校验结果
        let (family, _, _, _) = pick_family(None, Some(35), None, Some(IpFamily::V4)); // 解构绑定变量
        assert_eq!(family, IpFamily::V6); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn sticks_with_previous_family_within_margins() { // 定义函数 sticks_with_previous_family_within_margins
        let (family, _, _, _) = pick_family(Some(IpFamily::V4), Some(50), Some(60), None); // 解构绑定变量
        assert_eq!(family, IpFamily::V4); // 断言校验结果
        let (family, _, _, _) = pick_family(Some(IpFamily::V6), Some(29), Some(50), None); // 解构绑定变量
        assert_eq!(family, IpFamily::V6); // 断言校验结果
        let (family, _, _, _) = pick_family(Some(IpFamily::V4), Some(4), Some(2), None); // 解构绑定变量
        assert_eq!(family, IpFamily::V4); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn follows_a_large_improvement_in_the_other_family() { // 定义函数 follows_a_large_improvement_in_the_other_family
        let (family, _, _, _) = pick_family(Some(IpFamily::V4), Some(30), Some(120), None); // 解构绑定变量
        assert_eq!(family, IpFamily::V6); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn end_point_url_parsing() { // 定义函数 end_point_url_parsing
        let (request, endpoint) = // 解构绑定变量
            RelayEndpoint::from_url("wss://relay.example.com:8443/base/ws").unwrap(); // 执行语句
        assert!(endpoint.secure); // 断言校验结果
        assert_eq!(endpoint.host, "relay.example.com"); // 断言校验结果
        assert_eq!(endpoint.port, 8443); // 断言校验结果
        assert_eq!(endpoint.path_query, "/base/ws"); // 断言校验结果
        assert_eq!( // 断言校验结果
            request.uri().to_string(), // 执行语句
            "wss://relay.example.com:8443/base/ws" // 执行语句
        ); // 执行语句

        let (_, endpoint) = RelayEndpoint::from_url("ws://[::1]:8765/ws").unwrap(); // 解构绑定变量
        assert!(endpoint.is_ip_literal()); // 断言校验结果
        assert_eq!(endpoint.port, 8765); // 断言校验结果
        assert_eq!(endpoint.host, "::1"); // 断言校验结果
        assert_eq!(endpoint.key(), "::1:8765"); // 断言校验结果

        let (_, endpoint) = RelayEndpoint::from_url("ws://example.com").unwrap(); // 解构绑定变量
        assert_eq!(endpoint.port, 80); // 断言校验结果
        assert_eq!(endpoint.path_query, "/"); // 断言校验结果

        assert!(RelayEndpoint::from_url("ftp://example.com").is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn sticky_preferences_expire_and_gate_flips() { // 定义函数 sticky_preferences_expire_and_gate_flips
        let memo = StickyPreferences::new(); // 绑定变量 memo
        memo.clear(); // 执行语句
        assert_eq!(memo.peek("relay:1"), None); // 断言校验结果
        memo.prefer("relay:1", IpFamily::V6); // 执行语句
        assert_eq!(memo.peek("relay:1"), Some(IpFamily::V6)); // 断言校验结果
        assert!(!memo.switches_allowed("relay:1")); // 断言校验结果
        assert!(memo.switches_allowed("relay:2")); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn evaluated_connect_picks_v4_when_only_v4_is_listening() { // 定义异步函数 evaluated_connect_picks_v4_when_only_v4_is_listening
        let server = EchoServer::spawn("127.0.0.1".parse().unwrap(), 0).await; // 绑定变量 server
        let url = format!("ws://localhost:{}/ws", server.port); // 绑定变量 url
        let (request, endpoint) = RelayEndpoint::from_url(&url).unwrap(); // 解构绑定变量
        let memo = StickyPreferences::new(); // 绑定变量 memo
        let (mut ws, choice) = connect_with_preference( // 解构绑定变量
            &endpoint, // 执行语句
            None, // 空选项值
            request, // 传入或列举 request
            Duration::from_secs(8), // 执行语句
            Some(&memo), // 构造有值选项
            Some(IpFamily::V6), // 构造有值选项
        ) // 结束代码块
        .await // 等待异步操作完成
        .unwrap(); // 提取结果值
        assert_eq!(choice.family, IpFamily::V4); // 断言校验结果
        assert!(choice.reason.contains('4')); // 断言校验结果
        let _ = ws.close(None).await; // 绑定变量 _
        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn evaluated_connect_keeps_v4_when_v6_does_not_answer_ping() { // 定义异步函数 evaluated_connect_keeps_v4_when_v6_does_not_answer_ping
        let server = EchoServer::spawn("127.0.0.1".parse().unwrap(), 0).await; // 绑定变量 server
        let addrs = tokio::net::lookup_host(("localhost", server.port)) // 绑定变量 addrs
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let Some(v6_addr) = addrs.into_iter().find(SocketAddr::is_ipv6) else { // 绑定变量 Some
            server.abort(); // 执行语句
            return; // 返回结果
        }; // 结束代码块
        let listener = tokio::net::TcpListener::bind(v6_addr).await.unwrap(); // 绑定变量 listener
        let slow_server = tokio::spawn(async move { // 绑定变量 slow_server
            let (stream, _) = listener.accept().await.unwrap(); // 解构绑定变量
            let _ws = tokio_tungstenite::accept_async(stream).await.unwrap(); // 绑定变量 _ws
            std::future::pending::<()>().await; // 字段/参数 std
        }); // 结束代码块
        let url = format!("ws://localhost:{}/ws", server.port); // 绑定变量 url
        let (request, endpoint) = RelayEndpoint::from_url(&url).unwrap(); // 解构绑定变量
        let (mut ws, choice) = time::timeout( // 解构绑定变量
            COMPARISON_WINDOW + Duration::from_secs(1), // 执行语句
            connect_evaluated(&endpoint, None, request, Duration::from_secs(6), None), // 调用 connect_evaluated
        ) // 结束代码块
        .await // 等待异步操作完成
        .expect("a silent IPv6 route must not delay the verified IPv4 route") // 提取结果值
        .unwrap(); // 提取结果值
        assert_eq!(choice.family, IpFamily::V4); // 断言校验结果
        assert!(choice.rtt_ms.is_some()); // 断言校验结果
        assert_eq!(choice.alternative_rtt_ms, None); // 断言校验结果
        ws.send(Message::text("still connected")).await.unwrap(); // 执行语句
        assert_eq!( // 断言校验结果
            ws.next().await.unwrap().unwrap().to_text().unwrap(), // 执行语句
            "still connected" // 执行语句
        ); // 执行语句
        slow_server.abort(); // 执行语句
        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn evaluated_connect_does_not_wait_for_a_stalled_ipv6_upgrade() { // 定义异步函数 evaluated_connect_does_not_wait_for_a_stalled_ipv6_upgrade
        let server = EchoServer::spawn("127.0.0.1".parse().unwrap(), 0).await; // 绑定变量 server
        let addrs = tokio::net::lookup_host(("localhost", server.port)) // 绑定变量 addrs
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let Some(v6_addr) = addrs.into_iter().find(SocketAddr::is_ipv6) else { // 绑定变量 Some
            server.abort(); // 执行语句
            return; // 返回结果
        }; // 结束代码块
        // 保持监听套接字打开，使 TCP 能建立连接但 WebSocket 升级保持挂起。
        let _stalled = tokio::net::TcpListener::bind(v6_addr).await.unwrap(); // 绑定变量 _stalled
        let (request, endpoint) = // 解构绑定变量
            RelayEndpoint::from_url(&format!("ws://localhost:{}/ws", server.port)).unwrap(); // 执行语句

        let (_, choice) = time::timeout( // 解构绑定变量
            COMPARISON_WINDOW + Duration::from_secs(1), // 执行语句
            connect_evaluated(&endpoint, None, request, Duration::from_secs(6), None), // 调用 connect_evaluated
        ) // 结束代码块
        .await // 等待异步操作完成
        .expect("the verified IPv4 route must be returned before the upgrade deadline") // 提取结果值
        .unwrap(); // 提取结果值

        assert_eq!(choice.family, IpFamily::V4); // 断言校验结果
        assert!(choice.rtt_ms.is_some()); // 断言校验结果
        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn stalled_websocket_upgrade_leaves_time_for_the_next_address() { // 定义异步函数 stalled_websocket_upgrade_leaves_time_for_the_next_address
        let stalled = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 stalled
        let server = EchoServer::spawn("127.0.0.1".parse().unwrap(), 0).await; // 绑定变量 server
        let healthy = SocketAddr::from(([127, 0, 0, 1], server.port)); // 绑定变量 healthy
        let (request, _) = RelayEndpoint::from_url(&format!("ws://{healthy}/ws")).unwrap(); // 解构绑定变量
        let deadline = time::Instant::now() + PER_ADDR_WINDOW + Duration::from_secs(2); // 绑定变量 deadline

        let connection = connect_family( // 绑定变量 connection
            None, // 空选项值
            request, // 传入或列举 request
            [stalled.local_addr().unwrap(), healthy], // 执行语句
            deadline, // 传入或列举 deadline
        ) // 结束代码块
        .await // 等待异步操作完成
        .unwrap(); // 提取结果值

        assert_eq!(connection.addr, healthy); // 断言校验结果
        assert!(connection.rtt_ms.is_some()); // 断言校验结果
        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn evaluated_connect_prefers_v6_on_dual_stack_tie() { // 定义异步函数 evaluated_connect_prefers_v6_on_dual_stack_tie
        let server4 = EchoServer::spawn("127.0.0.1".parse().unwrap(), 0).await; // 绑定变量 server4
        let server6 = EchoServer::spawn_reusing_port("::1".parse().unwrap(), server4.port).await; // 绑定变量 server6
        let url = format!("ws://localhost:{}/ws", server4.port); // 绑定变量 url
        let (request, endpoint) = RelayEndpoint::from_url(&url).unwrap(); // 解构绑定变量
        let memo = StickyPreferences::new(); // 绑定变量 memo
        let (mut ws, choice) = connect_evaluated( // 解构绑定变量
            &endpoint, // 执行语句
            None, // 空选项值
            request, // 传入或列举 request
            Duration::from_secs(8), // 执行语句
            Some(&memo), // 构造有值选项
        ) // 结束代码块
        .await // 等待异步操作完成
        .unwrap(); // 提取结果值
        let resolved = tokio::net::lookup_host(("localhost", server4.port)) // 绑定变量 resolved
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let resolved: Vec<_> = resolved.collect(); // 绑定变量 resolved
        let both = resolved // 绑定变量 both
            .iter() // 调用方法 iter
            .any(|addr| IpFamily::of(*addr) == IpFamily::V6) // 调用方法 any
            && resolved // 执行语句
                .iter() // 调用方法 iter
                .any(|addr| IpFamily::of(*addr) == IpFamily::V4); // 调用方法 any
        if both { // 条件判断
            assert_eq!( // 断言校验结果
                choice.family, // 执行语句
                IpFamily::V6, // 执行语句
                "tie must prefer IPv6: {choice:?}" // 执行语句
            ); // 执行语句
            let (request, _) = RelayEndpoint::from_url(&url).unwrap(); // 解构绑定变量
            let (mut preferred_ws, preferred_choice) = connect_with_preference( // 解构绑定变量
                &endpoint, // 执行语句
                None, // 空选项值
                request, // 传入或列举 request
                Duration::from_secs(8), // 执行语句
                Some(&memo), // 构造有值选项
                Some(IpFamily::V4), // 构造有值选项
            ) // 结束代码块
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
            assert_eq!(preferred_choice.family, IpFamily::V4); // 断言校验结果
            assert!(preferred_choice.rtt_ms.is_some()); // 断言校验结果
            assert!(preferred_choice.alternative_rtt_ms.is_some()); // 断言校验结果
            let _ = preferred_ws.close(None).await; // 绑定变量 _
        } // 结束代码块
        assert_eq!(choice.remote.port(), server4.port); // 断言校验结果
        let _ = ws.close(None).await; // 绑定变量 _
        server4.abort(); // 执行语句
        server6.abort(); // 执行语句
    } // 结束代码块

    /// 最小化的 WebSocket 测试服务器，回显文本并响应 ping，用于模拟中继在加入房间前的行为。
    struct EchoServer { // 定义结构体 EchoServer
        port: u16, // 字段/参数 port
        task: tokio::task::JoinHandle<()>, // 字段/参数 task
    } // 结束代码块

    impl EchoServer { // 实现方法或特征
        async fn spawn(ip: IpAddr, port: u16) -> Self { // 定义异步函数 spawn
            let listener = tokio::net::TcpListener::bind((ip, port)).await.unwrap(); // 绑定变量 listener
            let port = listener.local_addr().unwrap().port(); // 绑定变量 port
            let task = tokio::spawn(async move { // 绑定变量 task
                while let Ok((stream, _)) = listener.accept().await { // 模式匹配循环
                    tokio::spawn(async move { // 字段/参数 tokio
                        let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else { // 绑定变量 Ok
                            return; // 返回结果
                        }; // 结束代码块
                        while let Some(Ok(message)) = ws.next().await { // 模式匹配循环
                            match message { // 模式匹配分支
                                Message::Ping(payload) => { // 匹配分支处理
                                    let _ = ws.send(Message::Pong(payload)).await; // 绑定变量 _
                                } // 结束代码块
                                Message::Text(text) => { // 匹配分支处理
                                    let _ = ws.send(Message::text(text.to_string())).await; // 绑定变量 _
                                } // 结束代码块
                                Message::Close(_) => break, // 匹配分支处理
                                _ => {} // 匹配分支处理
                            } // 结束代码块
                        } // 结束代码块
                    }); // 结束代码块
                } // 结束代码块
            }); // 结束代码块
            Self { port, task } // 构造或分支 Self
        } // 结束代码块

        async fn spawn_reusing_port(ip: IpAddr, port: u16) -> Self { // 定义异步函数 spawn_reusing_port
            Self::spawn(ip, port).await // 执行语句
        } // 结束代码块

        fn abort(self) { // 定义函数 abort
            self.task.abort(); // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块
