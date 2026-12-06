//! Evaluate IPv6 and IPv4 and pick whichever is smoother.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    client_async_tls_with_config,
    tungstenite::{
        client::IntoClientRequest,
        handshake::client::{Request, Response},
        protocol::WebSocketConfig,
        Message,
    },
    MaybeTlsStream, WebSocketStream,
};

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Absolute RTT difference (both families measured) counts as a tie below this.
const TIE_WINDOW_MS: u64 = 8;
/// Stick with the previously used family unless the other one beats it by at
/// least this absolute margin.
const STICKY_MARGIN_MS: u64 = 30;
/// ... and by at least this relative margin.
const STICKY_MARGIN_PCT: u64 = 35;
/// Per-attempt wall clock shared by one family's sequential candidates.
const PER_ADDR_WINDOW: Duration = Duration::from_secs(2);
/// Budget reserved for the two RTT pings after the connect race.
const PING_BUDGET: Duration = Duration::from_millis(1_300);
/// Race window for the two families inside the overall connect budget.
const RACE_BUDGET_CAP: Duration = Duration::from_secs(6);
/// How long a measured family preference stays valid.
const MEMO_TTL: Duration = Duration::from_secs(600);
/// Minimum time between two preference flips (anti-flap cooldown).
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

/// The evaluation result for one relay connection.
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

/// Parsed relay endpoint. Clone it to re-probe the alternative family later.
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

    pub fn is_ip_literal(&self) -> bool {
        self.host.parse::<IpAddr>().is_ok()
    }

    /// Rebuild a fresh handshake request, keeping the logical host name so
    /// TLS SNI, certificate validation and the `Host` header stay correct
    /// even when a raw IP from another family is dialed.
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

    /// Open a throwaway connection to `family`, measure the WebSocket ping
    /// round-trip, and drop the connection without joining any room.
    pub async fn probe(
        &self,
        family: IpFamily,
        config: Option<WebSocketConfig>,
        budget: Duration,
    ) -> Option<u64> {
        let request = self.request(None).ok()?;
        let addrs = resolve_family(&self.host, self.port, family).await?;
        for addr in addrs {
            if let Some((mut ws, _)) =
                connect_addr(request.clone(), config.clone(), addr, budget).await
            {
                if let Some(rtt) = measure_ping(&mut ws, budget).await {
                    let _ = ws.close(None).await;
                    return Some(rtt);
                }
            }
        }
        None
    }
}

#[inline]
async fn resolve_family(host: &str, port: u16, family: IpFamily) -> Option<Vec<SocketAddr>> {
    let mut found = Vec::new();
    for item in tokio::net::lookup_host((host, port)).await.ok()? {
        if IpFamily::of(item) == family {
            found.push(item);
        }
    }
    (!found.is_empty()).then_some(found)
}

/// Process-wide, per-relay memory of the family that measured smoother. It
/// only influences near-ties so flapping between equal IPv6/IPv4 paths is
/// avoided while real changes are still followed.
pub struct StickyPreferences {
    entries: Mutex<HashMap<String, Entry>>,
}

#[derive(Clone, Copy)]
struct Entry {
    family: IpFamily,
    measured_at: SystemTime,
    flipped_at: Option<SystemTime>,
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
        entry
            .measured_at
            .elapsed()
            .ok()
            .filter(|age| *age < MEMO_TTL)
            .map(|_| entry.family)
    }

    pub fn prefer(&self, key: &str, family: IpFamily) {
        if let Ok(mut lock) = self.entries.lock() {
            let now = SystemTime::now();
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

    /// Anti-flap gate: a preference flip is only honored again after the
    /// cooldown, so a session cannot oscillate between families.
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
        flipped_at
            .elapsed()
            .ok()
            .map(|age| age >= SWITCH_COOLDOWN)
            .unwrap_or(true)
    }

    fn remember(&self, key: &str, family: IpFamily) {
        if let Ok(mut lock) = self.entries.lock() {
            let now = SystemTime::now();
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

/// Process-wide preference memory shared by every relay connection.
pub fn relay_preferences() -> &'static StickyPreferences {
    GLOBAL_PREFERENCES.get_or_init(StickyPreferences::new)
}

/// Connect to the relay, racing both address families, then keep whichever
/// combination of connect time and application-level ping round-trip looks
/// smoother. Address literals and single-family hosts skip the race.
pub async fn connect_evaluated(
    endpoint: &RelayEndpoint,
    config: Option<WebSocketConfig>,
    request: Request,
    budget: Duration,
    sticky: Option<&StickyPreferences>,
) -> Result<(Ws, RelayChoice)> {
    let key = endpoint.key();
    let previous = sticky.and_then(|memo| memo.peek(&key));

    // A literal IP cannot switch families; connect it directly. Loopback
    // defaults such as ws://127.0.0.1 never pay evaluation overhead.
    if let Ok(ip) = endpoint.host.parse::<IpAddr>() {
        let addr = SocketAddr::new(ip, endpoint.port);
        let (mut ws, _) = connect_addr(request, config, addr, budget)
            .await
            .ok_or_else(|| anyhow!("无法连接中继 {addr}"))?;
        let rtt = measure_ping(&mut ws, budget).await;
        let family = IpFamily::of(addr);
        return Ok((
            ws,
            RelayChoice::single(family, addr, rtt, format!("{} 字面量地址", family.as_str())),
        ));
    }

    let (v6, v4) = tokio::join!(
        resolve_family(&endpoint.host, endpoint.port, IpFamily::V6),
        resolve_family(&endpoint.host, endpoint.port, IpFamily::V4),
    );

    // Only one family exists (or resolves): nothing to evaluate, just dial.
    let race_budget = budget.min(RACE_BUDGET_CAP);
    match (v6.is_none(), v4.is_none()) {
        (false, true) => {
            return connect_single(endpoint, config, request, IpFamily::V6, budget).await
        }
        (true, false) => {
            return connect_single(endpoint, config, request, IpFamily::V4, budget).await
        }
        (true, true) => bail!("中继 {} 解析不到任何地址", endpoint.host),
        (false, false) => {}
    }

    // Both families resolve: race them, then measure the ping on each side
    // that completes.
    let race = async {
        let v6_task = connect_family(
            config.clone(),
            request.clone(),
            v6.expect("v6"),
            race_budget,
        );
        let v4_task = connect_family(config, request, v4.expect("v4"), race_budget);
        tokio::join!(v6_task, v4_task)
    };

    let ((v6_conn, v6_rtt), (v4_conn, v4_rtt)) = tokio::time::timeout(race_budget, race)
        .await
        .map_err(|_| anyhow!("双栈连接评估超时"))?;

    let decided = pick_family(previous, v6_rtt, v4_rtt);
    let winner = match decided.0 {
        IpFamily::V6 => v6_conn,
        IpFamily::V4 => v4_conn,
    };
    let remote = match &winner {
        Some((_, addr)) => *addr,
        None => bail!(
            "无法连接中继 {}：IPv6({}) IPv4({})",
            endpoint.host,
            v6_rtt.map_or_else(|| "不可达".into(), |ms| format!("{ms}ms")),
            v4_rtt.map_or_else(|| "不可达".into(), |ms| format!("{ms}ms")),
        ),
    };

    if let Some(memo) = sticky {
        memo.remember(&key, decided.0);
    }
    let (family, rtt, alt_rtt, reason) = decided;
    let (ws, _) = winner.expect("winner checked");
    Ok((
        ws,
        RelayChoice {
            family,
            remote,
            rtt_ms: rtt,
            alternative_rtt_ms: alt_rtt,
            reason,
        },
    ))
}

async fn connect_single(
    endpoint: &RelayEndpoint,
    config: Option<WebSocketConfig>,
    request: Request,
    family: IpFamily,
    budget: Duration,
) -> Result<(Ws, RelayChoice)> {
    let addrs = resolve_family(&endpoint.host, endpoint.port, family)
        .await
        .ok_or_else(|| anyhow!("中继 {} 解析不到 {} 地址", endpoint.host, family.as_str()))?;
    let mut last_error = None;
    for addr in addrs {
        match connect_addr(request.clone(), config.clone(), addr, budget).await {
            Some((mut ws, _)) => {
                let rtt = measure_ping(&mut ws, budget).await;
                return Ok((
                    ws,
                    RelayChoice::single(
                        family,
                        addr,
                        rtt,
                        format!("仅 {} 地址可用", family.as_str()),
                    ),
                ));
            }
            None => last_error = Some(addr),
        }
    }
    bail!(
        "无法连接中继 {}（{}，最后尝试 {}）",
        endpoint.host,
        family.as_str(),
        last_error.map_or_else(|| "无地址".into(), |addr| addr.to_string())
    )
}

/// Try every address of one family, sequentially, until the WebSocket
/// handshake completes. Returns the stream and the measured ping RTT.
async fn connect_family(
    config: Option<WebSocketConfig>,
    request: Request,
    addrs: Vec<SocketAddr>,
    budget: Duration,
) -> (Option<(Ws, SocketAddr)>, Option<u64>) {
    for addr in addrs {
        let Some((mut ws, _)) = connect_addr(request.clone(), config.clone(), addr, budget).await
        else {
            continue;
        };
        let rtt = measure_ping(&mut ws, budget).await;
        return (Some((ws, addr)), rtt);
    }
    (None, None)
}

/// Dial one concrete address and finish TCP + TLS + WebSocket handshakes.
async fn connect_addr(
    request: Request,
    config: Option<WebSocketConfig>,
    addr: SocketAddr,
    budget: Duration,
) -> Option<(Ws, Response)> {
    let connect = async {
        let tcp = tokio::time::timeout(PER_ADDR_WINDOW, TcpStream::connect(addr))
            .await
            .ok()?
            .ok()?;
        tcp.set_nodelay(true).ok()?;
        client_async_tls_with_config(request, tcp, config, None)
            .await
            .ok()
    };
    tokio::time::timeout(budget, connect).await.ok().flatten()
}

/// Application-level RTT: one WebSocket ping round-trip answered by the peer
/// stack before any room join.
async fn measure_ping(ws: &mut Ws, budget: Duration) -> Option<u64> {
    let token = vec![0x4Au8];
    if ws.send(Message::Ping(token.clone().into())).await.is_err() {
        return None;
    }
    let started = Instant::now();
    let probe = async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Pong(payload))) if payload.as_ref() == token.as_slice() => {
                    return Some(started.elapsed().as_millis().min(u64::MAX as u128) as u64);
                }
                Some(Ok(Message::Ping(payload))) => {
                    let _ = ws.send(Message::Pong(payload)).await;
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return None,
                Some(Ok(_)) => {}
            }
        }
    };
    tokio::time::timeout(budget.min(PING_BUDGET), probe)
        .await
        .ok()
        .flatten()
}

/// Pure decision: which family wins, with the human-readable reason. Close
/// measurements prefer IPv6, then stick to the previously used family.
pub(crate) fn pick_family(
    previous: Option<IpFamily>,
    v6: Option<u64>,
    v4: Option<u64>,
) -> (IpFamily, Option<u64>, Option<u64>, String) {
    let (family, rtt, alt, reason) = match (v6, v4) {
        (Some(a), None) => (
            IpFamily::V6,
            Some(a),
            None,
            "IPv4 线路不可达，使用 IPv6".into(),
        ),
        (None, Some(b)) => (
            IpFamily::V4,
            Some(b),
            None,
            "IPv6 线路不可达，使用 IPv4".into(),
        ),
        (Some(a), Some(b)) => {
            let fast = if a <= b { IpFamily::V6 } else { IpFamily::V4 };
            let (fast_ms, slow_ms) = (a.min(b), a.max(b));
            let diff = slow_ms.saturating_sub(fast_ms);
            let rel = diff
                .saturating_mul(100)
                .checked_div(slow_ms.max(1))
                .unwrap_or(0);
            if let Some(previous) = previous {
                if previous != fast && diff < STICKY_MARGIN_MS && rel < STICKY_MARGIN_PCT {
                    let (r, alt) = if previous == IpFamily::V6 {
                        (Some(a), Some(b))
                    } else {
                        (Some(b), Some(a))
                    };
                    return (
                        previous,
                        r,
                        alt,
                        format!(
                            "与上次使用的 {} 差距不大（{}ms vs {}ms），保持不变",
                            previous.as_str(),
                            a,
                            b
                        ),
                    );
                }
            }
            if diff <= TIE_WINDOW_MS || rel <= 10 {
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
        (None, None) => (IpFamily::V6, None, None, "双栈均不可达".into()),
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
        let (family, _, _, _) = pick_family(None, Some(12), Some(13));
        assert_eq!(family, IpFamily::V6);
        let (family, _, _, _) = pick_family(None, Some(20), Some(19));
        assert_eq!(family, IpFamily::V6);
    }

    #[test]
    fn picks_the_clearly_faster_family() {
        let (family, rtt, alt, _) = pick_family(None, Some(80), Some(20));
        assert_eq!(family, IpFamily::V4);
        assert_eq!(rtt, Some(20));
        assert_eq!(alt, Some(80));
        let (family, _, _, _) = pick_family(None, Some(20), Some(95));
        assert_eq!(family, IpFamily::V6);
    }

    #[test]
    fn single_reachable_family_wins_immediately() {
        let (family, _, _, reason) = pick_family(None, None, Some(35));
        assert_eq!(family, IpFamily::V4);
        assert!(reason.contains("IPv6 线路不可达"));
        let (family, _, _, _) = pick_family(None, Some(35), None);
        assert_eq!(family, IpFamily::V6);
    }

    #[test]
    fn sticks_with_previous_family_within_margins() {
        let (family, _, _, _) = pick_family(Some(IpFamily::V4), Some(50), Some(60));
        assert_eq!(family, IpFamily::V4);
        let (family, _, _, _) = pick_family(Some(IpFamily::V6), Some(29), Some(50));
        assert_eq!(family, IpFamily::V6);
    }

    #[test]
    fn follows_a_large_improvement_in_the_other_family() {
        let (family, _, _, _) = pick_family(Some(IpFamily::V4), Some(30), Some(120));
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
        let (mut ws, choice) = connect_evaluated(
            &endpoint,
            None,
            request,
            Duration::from_secs(8),
            Some(&memo),
        )
        .await
        .unwrap();
        assert_eq!(choice.family, IpFamily::V4);
        assert!(choice.reason.contains('4'));
        let _ = ws.close(None).await;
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
        }
        assert_eq!(choice.remote.port(), server4.port);
        let _ = ws.close(None).await;
        server4.abort();
        server6.abort();
    }

    /// Minimal WebSocket server that echoes text and answers pings, standing
    /// in for the relay's pre-join behavior.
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
