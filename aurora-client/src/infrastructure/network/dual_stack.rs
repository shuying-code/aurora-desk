//! IPv4/IPv6 双栈测速与粘性选路传输组件（对应 Java 工程中的 `infrastructure.network` 层）。
//!
//! 评估 IPv6 与 IPv4 链路质量，并选择更流畅的一条。

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use tokio::{net::TcpStream, time};
use tokio_tungstenite::{
    client_async_tls_with_config,
    tungstenite::{
        client::IntoClientRequest, handshake::client::Request, protocol::WebSocketConfig, Message,
    },
    MaybeTlsStream, WebSocketStream,
};

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// 双栈均已测得时，绝对 RTT 差值低于该阈值则视为平局。
const TIE_WINDOW_MS: u64 = 8;
/// 继续沿用此前使用的协议族，除非另一协议族至少以该绝对优势胜出。
const STICKY_MARGIN_MS: u64 = 30;
/// ……并且至少达到该相对优势比例。
const STICKY_MARGIN_PCT: u64 = 35;
/// 限制单次 TCP 连接尝试耗时，为其余候选地址预留时间。
const PER_ADDR_WINDOW: Duration = Duration::from_secs(2);
/// 等待 WebSocket pong 的最大超时时间。
const PING_BUDGET: Duration = Duration::from_millis(1_300);
/// 已有已验证可用路径后，等待收集另一协议族 RTT 的时间。
const COMPARISON_WINDOW: Duration = Duration::from_secs(1);
/// 测得的协议族偏好保持有效的时间。
const MEMO_TTL: Duration = Duration::from_secs(600);
/// 两次偏好切换之间的最小间隔（防抖动冷却时间）。
const SWITCH_COOLDOWN: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IpFamily {
    V4,
    V6,
}

impl IpFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V4 => "IPv4",
            Self::V6 => "IPv6",
        }
    }

    pub fn of(addr: SocketAddr) -> Self {
        match addr {
            SocketAddr::V4(_) => Self::V4,
            SocketAddr::V6(_) => Self::V6,
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::V4 => Self::V6,
            Self::V6 => Self::V4,
        }
    }
}

/// 单次中继连接的双栈评估结果。
#[derive(Debug, Clone)]
pub struct RelayChoice {
    pub family: IpFamily,
    pub remote: SocketAddr,
    pub rtt_ms: Option<u64>,
    pub alternative_rtt_ms: Option<u64>,
    pub reason: String,
}

impl RelayChoice {
    fn single(family: IpFamily, remote: SocketAddr, rtt_ms: Option<u64>, reason: String) -> Self {
        Self {
            family,
            remote,
            rtt_ms,
            alternative_rtt_ms: None,
            reason,
        }
    }
}

/// 解析后的中继端点；克隆后可用于后续重新探测备选协议族。
#[derive(Debug, Clone)]
pub struct RelayEndpoint {
    secure: bool,
    host: String,
    port: u16,
    path_query: String,
}

impl RelayEndpoint {
    pub fn from_url(url: &str) -> Result<(Request, Self)> {
        let request = url
            .into_client_request()
            .with_context(|| format!("无效的中继地址: {url}"))?;
        let uri = request.uri();
        let secure = match uri.scheme_str() {
            Some("wss") | Some("https") => true,
            Some("ws") | Some("http") => false,
            other => bail!("不支持的中继协议: {:?}", other.unwrap_or("")),
        };
        let raw_host = uri
            .host()
            .ok_or_else(|| anyhow!("中继地址缺少主机名"))?
            .to_owned();
        let host = raw_host
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(&raw_host)
            .to_owned();
        let port = uri
            .port_u16()
            .or(Some(if secure { 443 } else { 80 }))
            .expect("default port");
        let path_query = uri
            .path_and_query()
            .map(|path| path.as_str().to_string())
            .unwrap_or_else(|| "/".into());
        Ok((
            request,
            Self {
                secure,
                host,
                port,
                path_query,
            },
        ))
    }

    pub fn key(&self) -> String {
        format!("{}:{}", self.host.to_ascii_lowercase(), self.port)
    }

    /// 裸主机名（不含 `ws://` 协议头、端口或 `/ws` 路径）；供桌面客户端在设置中仅保存中继服务器 IP。
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn is_ip_literal(&self) -> bool {
        self.host.parse::<IpAddr>().is_ok()
    }

    /// 重新构建全新的握手请求并保留逻辑主机名，使即使直连另一协议族的裸 IP 时，
    /// TLS SNI、证书校验与 `Host` 请求头仍保持正确。
    fn request(&self, user_agent: Option<&str>) -> Result<Request> {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let scheme = if self.secure { "wss" } else { "ws" };
        let authority = if (self.secure && self.port == 443) || (!self.secure && self.port == 80) {
            host
        } else {
            format!("{host}:{}", self.port)
        };
        let url = format!("{scheme}://{authority}{}", self.path_query);
        let mut request = url
            .as_str()
            .into_client_request()
            .with_context(|| format!("无效的中继地址: {url}"))?;
        if let Some(agent) = user_agent {
            request.headers_mut().insert(
                "User-Agent",
                agent
                    .parse()
                    .map_err(|err| anyhow!("无效的 User-Agent: {err}"))?,
            );
        }
        Ok(request)
    }

    /// 向指定 `family` 打开临时探测连接，测量 WebSocket ping 往返时延后直接断开，不加入任何房间。
    pub async fn probe(
        &self,
        family: IpFamily,
        config: Option<WebSocketConfig>,
        budget: Duration,
    ) -> Option<u64> {
        let deadline = time::Instant::now() + budget;
        let addrs = time::timeout_at(deadline, tokio::net::lookup_host((&*self.host, self.port)))
            .await
            .ok()?
            .ok()?;
        let addrs = addrs.filter(|addr| IpFamily::of(*addr) == family);
        self.probe_addresses(addrs, config, deadline).await
    }

    /// 测量会话当前正在使用的精确中继地址的 RTT。
    pub async fn probe_address(&self, addr: SocketAddr, budget: Duration) -> Option<u64> {
        self.probe_addresses([addr], None, time::Instant::now() + budget)
            .await
    }

    async fn probe_addresses(
        &self,
        addrs: impl IntoIterator<Item = SocketAddr>,
        config: Option<WebSocketConfig>,
        deadline: time::Instant,
    ) -> Option<u64> {
        let request = self.request(None).ok()?;
        let mut connection = connect_family(config, request, addrs, deadline).await?;
        let _ = time::timeout_at(deadline, connection.ws.close(None)).await;
        connection.rtt_ms
    }
}

/// 进程级、按中继地址记录的更优协议族记忆。
/// 仅在成绩接近时起粘性作用，避免在相近的 IPv6/IPv4 路径间反复抖动，同时仍能跟随真实网络变化。
pub struct StickyPreferences {
    entries: Mutex<HashMap<String, Entry>>,
}

#[derive(Clone, Copy)]
struct Entry {
    family: IpFamily,
    measured_at: Instant,
    flipped_at: Option<Instant>,
}

impl StickyPreferences {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn peek(&self, key: &str) -> Option<IpFamily> {
        let lock = self.entries.lock().ok()?;
        let entry = lock.get(key)?;
        (entry.measured_at.elapsed() < MEMO_TTL).then_some(entry.family)
    }

    pub fn prefer(&self, key: &str, family: IpFamily) {
        if let Ok(mut lock) = self.entries.lock() {
            let now = Instant::now();
            lock.insert(
                key.to_string(),
                Entry {
                    family,
                    measured_at: now,
                    flipped_at: Some(now),
                },
            );
        }
    }

    /// 防抖门控：仅在冷却期结束后才允许再次翻转偏好，防止会话在双栈协议族间振荡。
    pub fn switches_allowed(&self, key: &str) -> bool {
        let Ok(lock) = self.entries.lock() else {
            return true;
        };
        let Some(entry) = lock.get(key) else {
            return true;
        };
        let Some(flipped_at) = entry.flipped_at else {
            return true;
        };
        flipped_at.elapsed() >= SWITCH_COOLDOWN
    }

    fn remember(&self, key: &str, family: IpFamily) {
        if let Ok(mut lock) = self.entries.lock() {
            let now = Instant::now();
            let flipped_at = match lock.get(key) {
                Some(entry) if entry.family == family => entry.flipped_at,
                Some(_) => Some(now),
                None => None,
            };
            lock.insert(
                key.to_string(),
                Entry {
                    family,
                    measured_at: now,
                    flipped_at,
                },
            );
        }
    }

    #[cfg(test)]
    fn clear(&self) {
        if let Ok(mut lock) = self.entries.lock() {
            lock.clear();
        }
    }
}

impl Default for StickyPreferences {
    fn default() -> Self {
        Self::new()
    }
}

static GLOBAL_PREFERENCES: OnceLock<StickyPreferences> = OnceLock::new();

/// 由所有中继连接共享的进程级协议族偏好记忆。
pub fn relay_preferences() -> &'static StickyPreferences {
    GLOBAL_PREFERENCES.get_or_init(StickyPreferences::new)
}

/// 连接中继服务器，并在双栈均可用时比较 WebSocket ping RTT。
/// 若另一协议族超时，则保留已可用的连接。
pub async fn connect_evaluated(
    endpoint: &RelayEndpoint,
    config: Option<WebSocketConfig>,
    request: Request,
    budget: Duration,
    sticky: Option<&StickyPreferences>,
) -> Result<(Ws, RelayChoice)> {
    connect_with_preference(endpoint, config, request, budget, sticky, None).await
}

/// 重连时复查会话的偏好协议族；若其响应 WebSocket ping 则直接采用，否则使用探测中选出的最佳连接。
pub async fn connect_with_preference(
    endpoint: &RelayEndpoint,
    config: Option<WebSocketConfig>,
    request: Request,
    budget: Duration,
    sticky: Option<&StickyPreferences>,
    preferred: Option<IpFamily>,
) -> Result<(Ws, RelayChoice)> {
    let key = endpoint.key();
    let previous = sticky.and_then(|memo| memo.peek(&key));
    let deadline = time::Instant::now() + budget;

    if let Ok(ip) = endpoint.host.parse::<IpAddr>() {
        let addr = SocketAddr::new(ip, endpoint.port);
        let connection = connect_family(config, request, vec![addr], deadline)
            .await
            .ok_or_else(|| anyhow!("无法连接中继 {addr}"))?;
        let family = IpFamily::of(addr);
        return Ok((
            connection.ws,
            RelayChoice::single(
                family,
                addr,
                connection.rtt_ms,
                format!("{} 字面量地址", family.as_str()),
            ),
        ));
    }

    let addrs = time::timeout_at(
        deadline,
        tokio::net::lookup_host((&*endpoint.host, endpoint.port)),
    )
    .await
    .context("解析中继地址超时")?
    .with_context(|| format!("无法解析中继 {}", endpoint.host))?;
    let (v6, v4): (Vec<_>, Vec<_>) = addrs.partition(SocketAddr::is_ipv6);
    if v6.is_empty() && v4.is_empty() {
        bail!("中继 {} 解析不到任何地址", endpoint.host);
    }
    let dual_stack = !v6.is_empty() && !v4.is_empty();
    let v6 = connect_family(config, request.clone(), v6, deadline);
    let v4 = connect_family(config, request, v4, deadline);
    tokio::pin!(v6, v4);
    let (first_family, first, pending) = tokio::select! {
        first = &mut v6 => (IpFamily::V6, first, v4),
        first = &mut v4 => (IpFamily::V4, first, v6),
    };
    let second = if first.as_ref().is_some_and(|conn| conn.rtt_ms.is_some()) {
        let wait = if preferred == Some(first_family.other()) {
            PER_ADDR_WINDOW + PING_BUDGET
        } else {
            COMPARISON_WINDOW
        };
        time::timeout(wait, pending).await.ok().flatten()
    } else {
        pending.await
    };
    let (v6, v4) = match first_family {
        IpFamily::V6 => (first, second),
        IpFamily::V4 => (second, first),
    };
    let (family, rtt_ms, alternative_rtt_ms, reason) = match (&v6, &v4) {
        (Some(v6), Some(v4)) => pick_family(previous, v6.rtt_ms, v4.rtt_ms, preferred),
        (Some(v6), None) => (IpFamily::V6, v6.rtt_ms, None, "使用可用的 IPv6 线路".into()),
        (None, Some(v4)) => (IpFamily::V4, v4.rtt_ms, None, "使用可用的 IPv4 线路".into()),
        (None, None) => bail!("无法连接中继 {}", endpoint.host),
    };
    let winner = match family {
        IpFamily::V6 => v6,
        IpFamily::V4 => v4,
    };
    let winner = winner.expect("selected a connected family");

    if let Some(memo) = sticky.filter(|_| dual_stack && rtt_ms.is_some()) {
        memo.remember(&key, family);
    }
    Ok((
        winner.ws,
        RelayChoice {
            family,
            remote: winner.addr,
            rtt_ms,
            alternative_rtt_ms,
            reason,
        },
    ))
}

struct FamilyConnection {
    ws: Ws,
    addr: SocketAddr,
    rtt_ms: Option<u64>,
}

async fn connect_family(
    config: Option<WebSocketConfig>,
    request: Request,
    addrs: impl IntoIterator<Item = SocketAddr>,
    deadline: time::Instant,
) -> Option<FamilyConnection> {
    let mut unmeasured = None;
    let mut addrs = addrs.into_iter().peekable();
    while let Some(addr) = addrs.next() {
        let addr_deadline = if addrs.peek().is_some() {
            deadline.min(time::Instant::now() + PER_ADDR_WINDOW)
        } else {
            deadline
        };
        let Some(mut ws) = connect_addr(request.clone(), config, addr, addr_deadline).await
        else {
            continue;
        };
        if let Ok(rtt_ms) = measure_ping(&mut ws, addr_deadline).await {
            let connection = FamilyConnection { ws, addr, rtt_ms };
            if rtt_ms.is_some() {
                return Some(connection);
            }
            unmeasured.get_or_insert(connection);
        }
    }
    unmeasured
}

/// 拨号一个具体地址并完成 TCP + TLS + WebSocket 握手。
async fn connect_addr(
    request: Request,
    config: Option<WebSocketConfig>,
    addr: SocketAddr,
    deadline: time::Instant,
) -> Option<Ws> {
    if time::Instant::now() >= deadline {
        return None;
    }
    let connect = async {
        let tcp = time::timeout(PER_ADDR_WINDOW, TcpStream::connect(addr))
            .await
            .ok()?
            .ok()?;
        tcp.set_nodelay(true).ok()?;
        client_async_tls_with_config(request, tcp, config, None)
            .await
            .ok()
            .map(|(ws, _)| ws)
    };
    time::timeout_at(deadline, connect).await.ok().flatten()
}

/// 应用层 RTT：在加入房间前由对端协议栈响应的一次 WebSocket ping 往返耗时。
async fn measure_ping(ws: &mut Ws, deadline: time::Instant) -> Result<Option<u64>> {
    let token = vec![0x4Au8];
    let deadline = deadline.min(time::Instant::now() + PING_BUDGET);
    let probe = async {
        let started = Instant::now();
        ws.send(Message::Ping(token.clone().into())).await?;
        loop {
            match ws.next().await {
                Some(Ok(Message::Pong(payload))) if payload.as_ref() == token.as_slice() => {
                    return Ok(Some(started.elapsed().as_millis() as u64));
                }
                Some(Ok(Message::Ping(payload))) => {
                    ws.send(Message::Pong(payload)).await?;
                }
                Some(Ok(Message::Close(_))) | None => {
                    bail!("中继在 Ping 返回前关闭连接");
                }
                Some(Err(error)) => return Err(error.into()),
                Some(Ok(_)) => {}
            }
        }
    };
    time::timeout_at(deadline, probe).await.unwrap_or(Ok(None))
}

/// 纯决策函数：优先已验证路径，尊重显式切换请求，在测量结果接近时保留先前协议族；首次平局时偏好 IPv6。
pub(crate) fn pick_family(
    previous: Option<IpFamily>,
    v6: Option<u64>,
    v4: Option<u64>,
    preferred: Option<IpFamily>,
) -> (IpFamily, Option<u64>, Option<u64>, String) {
    let (family, rtt, alt, reason) = match (v6, v4) {
        (Some(a), None) => (IpFamily::V6, Some(a), None, "仅 IPv6 测得延迟".into()),
        (None, Some(b)) => (IpFamily::V4, Some(b), None, "仅 IPv4 测得延迟".into()),
        (Some(a), Some(b)) => {
            let rtts = |family| match family {
                IpFamily::V6 => (Some(a), Some(b)),
                IpFamily::V4 => (Some(b), Some(a)),
            };
            if let Some(family) = preferred {
                let (rtt, alt) = rtts(family);
                return (
                    family,
                    rtt,
                    alt,
                    format!("重连时切换至 {}", family.as_str()),
                );
            }
            let fast = if a <= b { IpFamily::V6 } else { IpFamily::V4 };
            let (fast_ms, slow_ms) = (a.min(b), a.max(b));
            let diff = slow_ms.saturating_sub(fast_ms);
            let rel = diff
                .saturating_mul(100)
                .checked_div(slow_ms.max(1))
                .unwrap_or(0);
            let close = diff <= TIE_WINDOW_MS || rel <= 10;
            if let Some(previous) =
                previous.filter(|_| close || (diff < STICKY_MARGIN_MS && rel < STICKY_MARGIN_PCT))
            {
                let (rtt, alt) = rtts(previous);
                return (
                    previous,
                    rtt,
                    alt,
                    format!(
                        "双栈延迟接近（IPv6 {a}ms，IPv4 {b}ms），继续使用 {}",
                        previous.as_str()
                    ),
                );
            }
            if close {
                (
                    IpFamily::V6,
                    Some(a),
                    Some(b),
                    format!("双栈延迟接近（{a}ms vs {b}ms），优先 IPv6"),
                )
            } else {
                (
                    fast,
                    Some(fast_ms),
                    (if fast == IpFamily::V6 {
                        Some(b)
                    } else {
                        Some(a)
                    }),
                    format!("{} 更流畅（{}ms vs {}ms）", fast.as_str(), fast_ms, slow_ms),
                )
            }
        }
        (None, None) => (
            previous.unwrap_or(IpFamily::V6),
            None,
            None,
            "双栈已连接，未测得延迟".into(),
        ),
    };
    (family, rtt, alt, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ip_family_mapping_and_complement() {
        assert_eq!(IpFamily::of("1.2.3.4:1".parse().unwrap()), IpFamily::V4);
        assert_eq!(IpFamily::of("[::1]:1".parse().unwrap()), IpFamily::V6);
        assert_eq!(IpFamily::V4.other(), IpFamily::V6);
        assert_eq!(IpFamily::V6.other(), IpFamily::V4);
    }

    #[test]
    fn prefers_ipv6_when_both_families_are_close() {
        let (family, _, _, _) = pick_family(None, Some(12), Some(13), None);
        assert_eq!(family, IpFamily::V6);
        let (family, _, _, _) = pick_family(None, Some(20), Some(19), None);
        assert_eq!(family, IpFamily::V6);
    }

    #[test]
    fn picks_the_clearly_faster_family() {
        let (family, rtt, alt, _) = pick_family(None, Some(80), Some(20), None);
        assert_eq!(family, IpFamily::V4);
        assert_eq!(rtt, Some(20));
        assert_eq!(alt, Some(80));
        let (family, _, _, _) = pick_family(None, Some(20), Some(95), None);
        assert_eq!(family, IpFamily::V6);
    }

    #[test]
    fn single_reachable_family_wins_immediately() {
        let (family, _, _, reason) = pick_family(None, None, Some(35), Some(IpFamily::V6));
        assert_eq!(family, IpFamily::V4);
        assert_eq!(reason, "仅 IPv4 测得延迟");
        let (family, _, _, _) = pick_family(None, Some(35), None, Some(IpFamily::V4));
        assert_eq!(family, IpFamily::V6);
    }

    #[test]
    fn sticks_with_previous_family_within_margins() {
        let (family, _, _, _) = pick_family(Some(IpFamily::V4), Some(50), Some(60), None);
        assert_eq!(family, IpFamily::V4);
        let (family, _, _, _) = pick_family(Some(IpFamily::V6), Some(29), Some(50), None);
        assert_eq!(family, IpFamily::V6);
        let (family, _, _, _) = pick_family(Some(IpFamily::V4), Some(4), Some(2), None);
        assert_eq!(family, IpFamily::V4);
    }

    #[test]
    fn follows_a_large_improvement_in_the_other_family() {
        let (family, _, _, _) = pick_family(Some(IpFamily::V4), Some(30), Some(120), None);
        assert_eq!(family, IpFamily::V6);
    }

    #[test]
    fn end_point_url_parsing() {
        let (request, endpoint) =
            RelayEndpoint::from_url("wss://relay.example.com:8443/base/ws").unwrap();
        assert!(endpoint.secure);
        assert_eq!(endpoint.host, "relay.example.com");
        assert_eq!(endpoint.port, 8443);
        assert_eq!(endpoint.path_query, "/base/ws");
        assert_eq!(
            request.uri().to_string(),
            "wss://relay.example.com:8443/base/ws"
        );

        let (_, endpoint) = RelayEndpoint::from_url("ws://[::1]:8765/ws").unwrap();
        assert!(endpoint.is_ip_literal());
        assert_eq!(endpoint.port, 8765);
        assert_eq!(endpoint.host, "::1");
        assert_eq!(endpoint.key(), "::1:8765");

        let (_, endpoint) = RelayEndpoint::from_url("ws://example.com").unwrap();
        assert_eq!(endpoint.port, 80);
        assert_eq!(endpoint.path_query, "/");

        assert!(RelayEndpoint::from_url("ftp://example.com").is_err());
    }

    #[test]
    fn sticky_preferences_expire_and_gate_flips() {
        let memo = StickyPreferences::new();
        memo.clear();
        assert_eq!(memo.peek("relay:1"), None);
        memo.prefer("relay:1", IpFamily::V6);
        assert_eq!(memo.peek("relay:1"), Some(IpFamily::V6));
        assert!(!memo.switches_allowed("relay:1"));
        assert!(memo.switches_allowed("relay:2"));
    }

    #[tokio::test]
    async fn evaluated_connect_picks_v4_when_only_v4_is_listening() {
        let server = EchoServer::spawn("127.0.0.1".parse().unwrap(), 0).await;
        let url = format!("ws://localhost:{}/ws", server.port);
        let (request, endpoint) = RelayEndpoint::from_url(&url).unwrap();
        let memo = StickyPreferences::new();
        let (mut ws, choice) = connect_with_preference(
            &endpoint,
            None,
            request,
            Duration::from_secs(8),
            Some(&memo),
            Some(IpFamily::V6),
        )
        .await
        .unwrap();
        assert_eq!(choice.family, IpFamily::V4);
        assert!(choice.reason.contains('4'));
        let _ = ws.close(None).await;
        server.abort();
    }

    #[tokio::test]
    async fn evaluated_connect_keeps_v4_when_v6_does_not_answer_ping() {
        let server = EchoServer::spawn("127.0.0.1".parse().unwrap(), 0).await;
        let addrs = tokio::net::lookup_host(("localhost", server.port))
            .await
            .unwrap();
        let Some(v6_addr) = addrs.into_iter().find(SocketAddr::is_ipv6) else {
            server.abort();
            return;
        };
        let listener = tokio::net::TcpListener::bind(v6_addr).await.unwrap();
        let slow_server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let _ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            std::future::pending::<()>().await;
        });
        let url = format!("ws://localhost:{}/ws", server.port);
        let (request, endpoint) = RelayEndpoint::from_url(&url).unwrap();
        let (mut ws, choice) = time::timeout(
            COMPARISON_WINDOW + Duration::from_secs(1),
            connect_evaluated(&endpoint, None, request, Duration::from_secs(6), None),
        )
        .await
        .expect("a silent IPv6 route must not delay the verified IPv4 route")
        .unwrap();
        assert_eq!(choice.family, IpFamily::V4);
        assert!(choice.rtt_ms.is_some());
        assert_eq!(choice.alternative_rtt_ms, None);
        ws.send(Message::text("still connected")).await.unwrap();
        assert_eq!(
            ws.next().await.unwrap().unwrap().to_text().unwrap(),
            "still connected"
        );
        slow_server.abort();
        server.abort();
    }

    #[tokio::test]
    async fn evaluated_connect_does_not_wait_for_a_stalled_ipv6_upgrade() {
        let server = EchoServer::spawn("127.0.0.1".parse().unwrap(), 0).await;
        let addrs = tokio::net::lookup_host(("localhost", server.port))
            .await
            .unwrap();
        let Some(v6_addr) = addrs.into_iter().find(SocketAddr::is_ipv6) else {
            server.abort();
            return;
        };
        // 保持监听套接字打开，使 TCP 能建立连接但 WebSocket 升级保持挂起。
        let _stalled = tokio::net::TcpListener::bind(v6_addr).await.unwrap();
        let (request, endpoint) =
            RelayEndpoint::from_url(&format!("ws://localhost:{}/ws", server.port)).unwrap();

        let (_, choice) = time::timeout(
            COMPARISON_WINDOW + Duration::from_secs(1),
            connect_evaluated(&endpoint, None, request, Duration::from_secs(6), None),
        )
        .await
        .expect("the verified IPv4 route must be returned before the upgrade deadline")
        .unwrap();

        assert_eq!(choice.family, IpFamily::V4);
        assert!(choice.rtt_ms.is_some());
        server.abort();
    }

    #[tokio::test]
    async fn stalled_websocket_upgrade_leaves_time_for_the_next_address() {
        let stalled = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = EchoServer::spawn("127.0.0.1".parse().unwrap(), 0).await;
        let healthy = SocketAddr::from(([127, 0, 0, 1], server.port));
        let (request, _) = RelayEndpoint::from_url(&format!("ws://{healthy}/ws")).unwrap();
        let deadline = time::Instant::now() + PER_ADDR_WINDOW + Duration::from_secs(2);

        let connection = connect_family(
            None,
            request,
            [stalled.local_addr().unwrap(), healthy],
            deadline,
        )
        .await
        .unwrap();

        assert_eq!(connection.addr, healthy);
        assert!(connection.rtt_ms.is_some());
        server.abort();
    }

    #[tokio::test]
    async fn evaluated_connect_prefers_v6_on_dual_stack_tie() {
        let server4 = EchoServer::spawn("127.0.0.1".parse().unwrap(), 0).await;
        let server6 = EchoServer::spawn_reusing_port("::1".parse().unwrap(), server4.port).await;
        let url = format!("ws://localhost:{}/ws", server4.port);
        let (request, endpoint) = RelayEndpoint::from_url(&url).unwrap();
        let memo = StickyPreferences::new();
        let (mut ws, choice) = connect_evaluated(
            &endpoint,
            None,
            request,
            Duration::from_secs(8),
            Some(&memo),
        )
        .await
        .unwrap();
        let resolved = tokio::net::lookup_host(("localhost", server4.port))
            .await
            .unwrap();
        let resolved: Vec<_> = resolved.collect();
        let both = resolved
            .iter()
            .any(|addr| IpFamily::of(*addr) == IpFamily::V6)
            && resolved
                .iter()
                .any(|addr| IpFamily::of(*addr) == IpFamily::V4);
        if both {
            assert_eq!(
                choice.family,
                IpFamily::V6,
                "tie must prefer IPv6: {choice:?}"
            );
            let (request, _) = RelayEndpoint::from_url(&url).unwrap();
            let (mut preferred_ws, preferred_choice) = connect_with_preference(
                &endpoint,
                None,
                request,
                Duration::from_secs(8),
                Some(&memo),
                Some(IpFamily::V4),
            )
            .await
            .unwrap();
            assert_eq!(preferred_choice.family, IpFamily::V4);
            assert!(preferred_choice.rtt_ms.is_some());
            assert!(preferred_choice.alternative_rtt_ms.is_some());
            let _ = preferred_ws.close(None).await;
        }
        assert_eq!(choice.remote.port(), server4.port);
        let _ = ws.close(None).await;
        server4.abort();
        server6.abort();
    }

    /// 最小化的 WebSocket 测试服务器，回显文本并响应 ping，用于模拟中继在加入房间前的行为。
    struct EchoServer {
        port: u16,
        task: tokio::task::JoinHandle<()>,
    }

    impl EchoServer {
        async fn spawn(ip: IpAddr, port: u16) -> Self {
            let listener = tokio::net::TcpListener::bind((ip, port)).await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let task = tokio::spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                            return;
                        };
                        while let Some(Ok(message)) = ws.next().await {
                            match message {
                                Message::Ping(payload) => {
                                    let _ = ws.send(Message::Pong(payload)).await;
                                }
                                Message::Text(text) => {
                                    let _ = ws.send(Message::text(text.to_string())).await;
                                }
                                Message::Close(_) => break,
                                _ => {}
                            }
                        }
                    });
                }
            });
            Self { port, task }
        }

        async fn spawn_reusing_port(ip: IpAddr, port: u16) -> Self {
            Self::spawn(ip, port).await
        }

        fn abort(self) {
            self.task.abort();
        }
    }
}
